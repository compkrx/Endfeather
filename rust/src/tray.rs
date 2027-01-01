//! The tray icon, on the Windows API directly. Unlike the tray-icon crate this can
//! show balloon notifications and report clicks on them, which is how a Discord
//! notification brings a parked window back.

use std::{cell::RefCell, rc::Rc};

use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_NONE, NIIF_WARNING,
                NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
                GetCursorPos, GetWindowLongPtrW, PostMessageW, RegisterClassW, RegisterWindowMessageW,
                SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu, GWLP_USERDATA, HICON, HMENU,
                MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
                WS_OVERLAPPED,
            },
        },
    },
};

const CALLBACK_MSG: u32 = WM_APP + 1;
const NIN_BALLOONSHOW: u32 = 0x0402;
const NIN_BALLOONHIDE: u32 = 0x0403;
const NIN_BALLOONTIMEOUT: u32 = 0x0404;
const NIN_BALLOONUSERCLICK: u32 = 0x0405;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrayEvent {
    LeftClick,
    Command(u32),
    BalloonClicked,
    BalloonGone,
}

#[derive(Debug, Clone)]
pub enum Entry {
    Item { id: u32, text: String, checked: bool, enabled: bool },
    Separator,
    Sub { text: String, items: Vec<Entry> },
}

impl Entry {
    pub fn item(id: u32, text: impl Into<String>) -> Self {
        Entry::Item { id, text: text.into(), checked: false, enabled: true }
    }
    pub fn check(id: u32, text: impl Into<String>, checked: bool) -> Self {
        Entry::Item { id, text: text.into(), checked, enabled: true }
    }
    pub fn sub(text: impl Into<String>, items: Vec<Entry>) -> Self {
        Entry::Sub { text: text.into(), items }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BalloonIcon {
    None,
    Info,
    Warning,
}

struct Inner {
    on_event: Box<dyn Fn(TrayEvent)>,
    menu: Vec<Entry>,
    icon: HICON,
    tip: String,
    taskbar_created: u32,
}

pub struct Tray {
    hwnd: HWND,
    inner: Rc<RefCell<Inner>>,
}

impl Tray {
    pub fn new(icon: HICON, tip: &str, on_event: impl Fn(TrayEvent) + 'static) -> windows::core::Result<Tray> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = w!("EndfeatherTray");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc); // fails harmlessly if already registered
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0), class, w!("Endfeather tray"), WS_OVERLAPPED, 0, 0, 0, 0, None, None,
                Some(instance.into()), None,
            )?;
            let inner = Rc::new(RefCell::new(Inner {
                on_event: Box::new(on_event),
                menu: Vec::new(),
                icon,
                tip: tip.to_string(),
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            }));
            // The window procedure finds the state through this pointer; Tray keeps it alive.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&inner) as isize);
            let tray = Tray { hwnd, inner };
            tray.add();
            Ok(tray)
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let inner = self.inner.borrow();
        let mut d = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK_MSG,
            hIcon: inner.icon,
            ..Default::default()
        };
        copy_into(&mut d.szTip, &inner.tip);
        d
    }

    fn add(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data());
        }
    }

    pub fn set_menu(&self, menu: Vec<Entry>) {
        self.inner.borrow_mut().menu = menu;
    }

    /// Changes the icon. The caller keeps the handle alive while it's shown.
    pub fn set_icon(&self, icon: HICON) {
        self.inner.borrow_mut().icon = icon;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data());
        }
    }

    pub fn set_tip(&self, tip: &str) {
        self.inner.borrow_mut().tip = tip.to_string();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data());
        }
    }

    /// A balloon from the tray icon (a notification on Windows 10 and 11).
    pub fn notify(&self, title: &str, message: &str, icon: BalloonIcon) {
        let mut d = self.data();
        d.uFlags |= NIF_INFO;
        copy_into(&mut d.szInfoTitle, title);
        copy_into(&mut d.szInfo, if message.is_empty() { " " } else { message });
        d.dwInfoFlags = match icon {
            BalloonIcon::None => NIIF_NONE,
            BalloonIcon::Info => NIIF_INFO,
            BalloonIcon::Warning => NIIF_WARNING,
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Copies text into a fixed UTF-16 buffer, cutting it to fit with a terminator.
fn copy_into(buf: &mut [u16], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(buf.len() - 1).collect();
    buf[..units.len()].copy_from_slice(&units);
    buf[units.len()] = 0;
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Inner>;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let cell = &*ptr;

        if msg == CALLBACK_MSG {
            let event = match lparam.0 as u32 {
                WM_LBUTTONUP => Some(TrayEvent::LeftClick),
                WM_RBUTTONUP => show_menu(hwnd, cell).map(TrayEvent::Command),
                NIN_BALLOONUSERCLICK => Some(TrayEvent::BalloonClicked),
                NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE => Some(TrayEvent::BalloonGone),
                NIN_BALLOONSHOW => None,
                _ => None,
            };
            if let Some(e) = event {
                // Copy the callback out so it can't hold a borrow while running.
                let inner = cell.borrow();
                (inner.on_event)(e);
            }
            return LRESULT(0);
        }

        let taskbar_created = cell.try_borrow().map(|i| i.taskbar_created).unwrap_or(0);
        if msg == taskbar_created && taskbar_created != 0 {
            // Explorer restarted and forgot the icon: add it again.
            if let Ok(inner) = cell.try_borrow() {
                let mut d = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                    uCallbackMessage: CALLBACK_MSG,
                    hIcon: inner.icon,
                    ..Default::default()
                };
                copy_into(&mut d.szTip, &inner.tip);
                let _ = Shell_NotifyIconW(NIM_ADD, &d);
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

/// Shows the menu at the cursor and returns the chosen command, if any.
unsafe fn show_menu(hwnd: HWND, cell: &RefCell<Inner>) -> Option<u32> {
    unsafe {
        let entries = cell.borrow().menu.clone();
        if entries.is_empty() {
            return None;
        }
        let menu = CreatePopupMenu().ok()?;
        build(menu, &entries);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Without this the menu doesn't close when you click elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, Some(0), hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu); // also destroys the submenus
        (cmd.0 != 0).then_some(cmd.0 as u32)
    }
}

unsafe fn build(menu: HMENU, entries: &[Entry]) {
    unsafe {
        for e in entries {
            match e {
                Entry::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                Entry::Item { id, text, checked, enabled } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    let _ = AppendMenuW(menu, flags, *id as usize, &HSTRING::from(text.as_str()));
                }
                Entry::Sub { text, items } => {
                    if let Ok(sub) = CreatePopupMenu() {
                        build(sub, items);
                        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &HSTRING::from(text.as_str()));
                    }
                }
            }
        }
    }
}
