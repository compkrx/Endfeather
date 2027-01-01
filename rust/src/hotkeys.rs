//! Global keys: show/hide, mute and deafen with RegisterHotKey, and push to talk
//! with a low-level keyboard hook that watches one key only. Key names are read and
//! written exactly as the C# app does, so settings.json works for both.

use std::cell::RefCell;

use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
                MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_MENU, VK_SHIFT,
            },
            WindowsAndMessaging::{
                CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, RegisterClassW,
                SetWindowLongPtrW, SetWindowsHookExW, UnhookWindowsHookEx, GWLP_USERDATA, HHOOK, HWND_MESSAGE,
                KBDLLHOOKSTRUCT, WH_KEYBOARD_LL, WINDOW_EX_STYLE, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
                WM_SYSKEYUP, WNDCLASSW, WS_OVERLAPPED,
            },
        },
    },
};

/// A key plus modifiers, from text such as "Ctrl+Alt+Shift+D" or "F13".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub vk: u16,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// WinForms `Keys` names for keyboard keys, as the C# app reads and writes them.
/// The first name for a code is the one written back.
const NAMES: &[(&str, u16)] = &[
    ("Back", 0x08), ("Tab", 0x09), ("Clear", 0x0C), ("Enter", 0x0D), ("Return", 0x0D), ("Pause", 0x13),
    ("CapsLock", 0x14), ("Capital", 0x14), ("Esc", 0x1B), ("Escape", 0x1B), ("Space", 0x20),
    ("PageUp", 0x21), ("Prior", 0x21), ("PageDown", 0x22), ("Next", 0x22), ("End", 0x23), ("Home", 0x24),
    ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28), ("Select", 0x29), ("Print", 0x2A),
    ("Execute", 0x2B), ("PrintScreen", 0x2C), ("Snapshot", 0x2C), ("Insert", 0x2D), ("Delete", 0x2E),
    ("Help", 0x2F), ("Apps", 0x5D), ("Sleep", 0x5F),
    ("NumPad0", 0x60), ("NumPad1", 0x61), ("NumPad2", 0x62), ("NumPad3", 0x63), ("NumPad4", 0x64),
    ("NumPad5", 0x65), ("NumPad6", 0x66), ("NumPad7", 0x67), ("NumPad8", 0x68), ("NumPad9", 0x69),
    ("Multiply", 0x6A), ("Add", 0x6B), ("Separator", 0x6C), ("Subtract", 0x6D), ("Decimal", 0x6E), ("Divide", 0x6F),
    ("NumLock", 0x90), ("Scroll", 0x91),
    ("BrowserBack", 0xA6), ("BrowserForward", 0xA7), ("BrowserRefresh", 0xA8), ("BrowserStop", 0xA9),
    ("BrowserSearch", 0xAA), ("BrowserFavorites", 0xAB), ("BrowserHome", 0xAC),
    ("VolumeMute", 0xAD), ("VolumeDown", 0xAE), ("VolumeUp", 0xAF),
    ("MediaNextTrack", 0xB0), ("MediaPreviousTrack", 0xB1), ("MediaStop", 0xB2), ("MediaPlayPause", 0xB3),
    ("LaunchMail", 0xB4), ("SelectMedia", 0xB5), ("LaunchApplication1", 0xB6), ("LaunchApplication2", 0xB7),
    // Punctuation: the symbol is written; the WinForms names are read too.
    (";", 0xBA), ("OemSemicolon", 0xBA), ("Oem1", 0xBA),
    ("=", 0xBB), ("Oemplus", 0xBB),
    (",", 0xBC), ("Oemcomma", 0xBC),
    ("-", 0xBD), ("OemMinus", 0xBD),
    (".", 0xBE), ("OemPeriod", 0xBE),
    ("/", 0xBF), ("OemQuestion", 0xBF), ("Oem2", 0xBF),
    ("`", 0xC0), ("~", 0xC0), ("Oemtilde", 0xC0), ("Oem3", 0xC0),
    ("[", 0xDB), ("OemOpenBrackets", 0xDB), ("Oem4", 0xDB),
    ("\\", 0xDC), ("OemPipe", 0xDC), ("Oem5", 0xDC),
    ("]", 0xDD), ("OemCloseBrackets", 0xDD), ("Oem6", 0xDD),
    ("'", 0xDE), ("OemQuotes", 0xDE), ("Oem7", 0xDE),
    ("Oem8", 0xDF), ("OemBackslash", 0xE2), ("Oem102", 0xE2),
];

fn name_of(vk: u16) -> String {
    match vk {
        0x30..=0x39 => ((b'0' + (vk - 0x30) as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => NAMES.iter().find(|(_, v)| *v == vk).map_or_else(|| format!("0x{vk:02X}"), |(n, _)| n.to_string()),
    }
}

fn parse_key(p: &str) -> Option<u16> {
    let b = p.as_bytes();
    if b.len() == 1 && b[0].is_ascii_digit() {
        return Some(0x30 + (b[0] - b'0') as u16);
    }
    if b.len() == 1 && b[0].is_ascii_alphabetic() {
        return Some(b[0].to_ascii_uppercase() as u16);
    }
    // D0..D9, as WinForms names the number row.
    if b.len() == 2 && (b[0] == b'D' || b[0] == b'd') && b[1].is_ascii_digit() {
        return Some(0x30 + (b[1] - b'0') as u16);
    }
    if (p.starts_with('F') || p.starts_with('f')) && p.len() <= 3 {
        if let Ok(n) = p[1..].parse::<u16>() {
            if (1..=24).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }
    NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(p)).map(|(_, v)| *v)
}

impl Hotkey {
    pub fn parse(text: &str) -> Option<Hotkey> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        // Split on '+', but let a trailing '+' be the key itself ("Ctrl++").
        let owned;
        let parts: Vec<&str> = if t.ends_with("++") {
            owned = format!("{}+=", &t[..t.len() - 2]);
            owned.split('+').collect()
        } else {
            t.split('+').collect()
        };
        let mut k = Hotkey { vk: 0, ctrl: false, alt: false, shift: false, win: false };
        for raw in parts {
            let p = raw.trim();
            if p.is_empty() {
                return None;
            }
            match p.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => k.ctrl = true,
                "alt" => k.alt = true,
                "shift" => k.shift = true,
                "win" | "windows" | "meta" => k.win = true,
                _ => {
                    if k.vk != 0 {
                        return None; // two non-modifier keys
                    }
                    k.vk = parse_key(p)?;
                }
            }
        }
        (k.vk != 0).then_some(k)
    }

    /// The DOM KeyboardEvent "key" and "code", for keys replayed into the page.
    pub fn dom_names(&self) -> (String, String) {
        let vk = self.vk;
        match vk {
            0x41..=0x5A => {
                let c = (vk as u8 as char).to_ascii_lowercase();
                (c.to_string(), format!("Key{}", c.to_ascii_uppercase()))
            }
            0x30..=0x39 => {
                let d = (b'0' + (vk - 0x30) as u8) as char;
                (d.to_string(), format!("Digit{d}"))
            }
            0x70..=0x87 => {
                let f = format!("F{}", vk - 0x6F);
                (f.clone(), f)
            }
            0x60..=0x69 => {
                let n = (b'0' + (vk - 0x60) as u8) as char;
                (n.to_string(), format!("Numpad{n}"))
            }
            _ => {
                let (k, c) = match vk {
                    0xC0 => ("`", "Backquote"),
                    0xBD => ("-", "Minus"),
                    0xBB => ("=", "Equal"),
                    0xDB => ("[", "BracketLeft"),
                    0xDD => ("]", "BracketRight"),
                    0xBA => (";", "Semicolon"),
                    0xDE => ("'", "Quote"),
                    0xBC => (",", "Comma"),
                    0xBE => (".", "Period"),
                    0xBF => ("/", "Slash"),
                    0xDC | 0xE2 => ("\\", "Backslash"),
                    0x20 => (" ", "Space"),
                    0x14 => ("CapsLock", "CapsLock"),
                    0x09 => ("Tab", "Tab"),
                    0x2D => ("Insert", "Insert"),
                    0x2E => ("Delete", "Delete"),
                    0x24 => ("Home", "Home"),
                    0x23 => ("End", "End"),
                    0x21 => ("PageUp", "PageUp"),
                    0x22 => ("PageDown", "PageDown"),
                    0x13 => ("Pause", "Pause"),
                    0x91 => ("ScrollLock", "ScrollLock"),
                    _ => ("Unidentified", ""),
                };
                (k.to_string(), c.to_string())
            }
        }
    }

    /// DevTools protocol modifier bits.
    pub fn cdp_modifiers(&self) -> u8 {
        (self.alt as u8) | (self.ctrl as u8) << 1 | (self.win as u8) << 2 | (self.shift as u8) << 3
    }

    /// The JSON for one Input.dispatchKeyEvent.
    pub fn key_event_json(&self, down: bool, shifted_key: bool) -> String {
        let (key, code) = self.dom_names();
        let key = if shifted_key && self.shift { key.to_uppercase() } else { key };
        serde_json::json!({
            "type": if down { "rawKeyDown" } else { "keyUp" },
            "key": key,
            "code": code,
            "windowsVirtualKeyCode": self.vk,
            "nativeVirtualKeyCode": self.vk,
            "modifiers": self.cdp_modifiers(),
        })
        .to_string()
    }
}

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.win {
            f.write_str("Win+")?;
        }
        f.write_str(&name_of(self.vk))
    }
}

// ---- registered hotkeys, on a message-only window of their own ----

struct HotkeyState {
    on_hotkey: Box<dyn Fn(i32)>,
}

/// Owns the window the hotkeys are registered on. Unregisters them on drop.
pub struct Hotkeys {
    hwnd: HWND,
    ids: Vec<i32>,
    _state: Box<HotkeyState>,
}

impl Hotkeys {
    pub fn new(on_hotkey: impl Fn(i32) + 'static) -> windows::core::Result<Hotkeys> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = w!("EndfeatherHotkeys");
            let wc = WNDCLASSW { lpfnWndProc: Some(hotkey_wndproc), hInstance: instance.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0), class, w!("Endfeather hotkeys"), WS_OVERLAPPED, 0, 0, 0, 0, Some(HWND_MESSAGE), None,
                Some(instance.into()), None,
            )?;
            let state = Box::new(HotkeyState { on_hotkey: Box::new(on_hotkey) });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const HotkeyState as isize);
            Ok(Hotkeys { hwnd, ids: Vec::new(), _state: state })
        }
    }

    /// Registers `key` under `id`. False if another app already has it.
    pub fn register(&mut self, id: i32, key: Hotkey) -> bool {
        let mut mods = MOD_NOREPEAT;
        if key.ctrl {
            mods |= MOD_CONTROL;
        }
        if key.alt {
            mods |= MOD_ALT;
        }
        if key.shift {
            mods |= MOD_SHIFT;
        }
        if key.win {
            mods |= MOD_WIN;
        }
        let ok = unsafe { RegisterHotKey(Some(self.hwnd), id, HOT_KEY_MODIFIERS(mods.0), key.vk as u32).is_ok() };
        if ok {
            self.ids.push(id);
        }
        ok
    }

    pub fn clear(&mut self) {
        for id in self.ids.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.clear();
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn hotkey_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_HOTKEY {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const HotkeyState;
            if let Some(state) = ptr.as_ref() {
                (state.on_hotkey)(wparam.0 as i32);
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

// ---- push to talk: watches one key system-wide ----

struct Watch {
    key: Hotkey,
    down: bool,
    on_change: Box<dyn Fn(bool)>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    static HOOK: RefCell<Option<HHOOK>> = const { RefCell::new(None) };
}

/// Reports press (true) and release (false) of one key, from anywhere. It never
/// swallows the key, and ignores every other key: it does not record typing.
pub struct KeyWatcher;

impl KeyWatcher {
    pub fn start(key: Hotkey, on_change: impl Fn(bool) + 'static) -> Option<KeyWatcher> {
        WATCH.with(|w| *w.borrow_mut() = Some(Watch { key, down: false, on_change: Box::new(on_change) }));
        let instance = unsafe { GetModuleHandleW(None).ok()? };
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), Some(instance.into()), 0).ok()? };
        HOOK.with(|h| *h.borrow_mut() = Some(hook));
        Some(KeyWatcher)
    }
}

impl Drop for KeyWatcher {
    fn drop(&mut self) {
        if let Some(h) = HOOK.with(|h| h.borrow_mut().take()) {
            unsafe {
                let _ = UnhookWindowsHookEx(h);
            }
        }
        WATCH.with(|w| *w.borrow_mut() = None);
    }
}

fn held(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let msg = wparam.0 as u32;
            // Work out the change while borrowed, run the callback after.
            let change = WATCH.with(|w| {
                let mut w = w.try_borrow_mut().ok()?;
                let watch = w.as_mut()?;
                if info.vkCode != watch.key.vk as u32 {
                    return None;
                }
                let k = watch.key;
                let mods = (!k.ctrl || held(VK_CONTROL)) && (!k.alt || held(VK_MENU)) && (!k.shift || held(VK_SHIFT));
                if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && !watch.down && mods {
                    watch.down = true;
                    Some(true)
                } else if (msg == WM_KEYUP || msg == WM_SYSKEYUP) && watch.down {
                    watch.down = false;
                    Some(false)
                } else {
                    None
                }
            });
            if let Some(pressed) = change {
                WATCH.with(|w| {
                    if let Ok(w) = w.try_borrow() {
                        if let Some(watch) = w.as_ref() {
                            (watch.on_change)(pressed);
                        }
                    }
                });
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(text: &str) -> String {
        Hotkey::parse(text).map(|k| k.to_string()).unwrap_or_else(|| "none".into())
    }

    #[test]
    fn parses_like_the_csharp_app() {
        assert_eq!(round("Ctrl+Alt+Shift+D"), "Ctrl+Alt+Shift+D");
        assert_eq!(round("shift+ctrl+d"), "Ctrl+Shift+D"); // modifiers in a fixed order
        assert_eq!(round("F13"), "F13");
        assert_eq!(round("f24"), "F24");
        assert_eq!(round("Ctrl+`"), "Ctrl+`");
        assert_eq!(round("Ctrl+Oemtilde"), "Ctrl+`");
        assert_eq!(round("Alt+Oem3"), "Alt+`");
        assert_eq!(round("Ctrl++"), "Ctrl+=");
        assert_eq!(round("Ctrl+5"), "Ctrl+5");
        assert_eq!(round("Ctrl+D5"), "Ctrl+5");
        assert_eq!(round("Win+Space"), "Win+Space");
        assert_eq!(round("Esc"), "Esc");
        assert_eq!(round("Escape"), "Esc");
        assert_eq!(round("Next"), "PageDown");
        assert_eq!(round("Capital"), "CapsLock");
        assert_eq!(round("NumPad5"), "NumPad5");
        assert_eq!(round("XButton1"), "none"); // mouse buttons aren't keys
        assert_eq!(round("Ctrl"), "none");
        assert_eq!(round("Ctrl+A+B"), "none");
        assert_eq!(round(""), "none");
        assert_eq!(round("Ctrl+"), "none");
        assert_eq!(round("F25"), "none");
    }

    #[test]
    fn dom_names() {
        assert_eq!(Hotkey::parse("M").unwrap().dom_names(), ("m".into(), "KeyM".into()));
        assert_eq!(Hotkey::parse("`").unwrap().dom_names(), ("`".into(), "Backquote".into()));
        assert_eq!(Hotkey::parse("F13").unwrap().dom_names(), ("F13".into(), "F13".into()));
        assert_eq!(Hotkey::parse("NumPad3").unwrap().dom_names(), ("3".into(), "Numpad3".into()));
    }

    #[test]
    fn key_events() {
        // Discord's mute shortcut, Ctrl+Shift+M.
        let k = Hotkey::parse("Ctrl+Shift+M").unwrap();
        let v: serde_json::Value = serde_json::from_str(&k.key_event_json(true, true)).unwrap();
        assert_eq!(v["type"], "rawKeyDown");
        assert_eq!(v["key"], "M");
        assert_eq!(v["code"], "KeyM");
        assert_eq!(v["windowsVirtualKeyCode"], 0x4D);
        assert_eq!(v["modifiers"], 2 | 8);
        let up: serde_json::Value = serde_json::from_str(&k.key_event_json(false, false)).unwrap();
        assert_eq!(up["type"], "keyUp");
        assert_eq!(up["key"], "m");
    }
}
