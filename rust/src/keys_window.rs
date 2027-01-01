//! The Keys window: set Endfeather's global keys by pressing them. A small WebView2
//! page; Endfeather's own keys are switched off while it's open, so pressing one
//! here records it instead of triggering it.

use serde::Deserialize;
use tao::{
    dpi::LogicalSize,
    event_loop::{EventLoopProxy, EventLoopWindowTarget},
    window::{Icon, Theme, Window, WindowBuilder},
};
use wry::{WebContext, WebView, WebViewBuilder};

use crate::{hotkeys::Hotkey, settings::Settings};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    pub show_hide: String,
    pub mute: String,
    pub deafen: String,
    pub push_to_talk: String,
}

impl Chosen {
    /// Keeps only keys that read back the same from the settings file.
    pub fn cleaned(self) -> Chosen {
        let clean = |s: String| Hotkey::parse(&s).map(|k| k.to_string()).filter(|k| *k == s).unwrap_or_default();
        Chosen {
            show_hide: clean(self.show_hide),
            mute: clean(self.mute),
            deafen: clean(self.deafen),
            push_to_talk: clean(self.push_to_talk),
        }
    }
}

#[derive(Debug)]
pub enum KeysMessage {
    Save(Chosen),
    Cancel,
}

pub struct KeysWindow {
    pub window: Window,
    _webview: WebView,
    _context: WebContext,
}

fn normalised(text: &str) -> String {
    Hotkey::parse(text).map(|k| k.to_string()).unwrap_or_default()
}

pub fn open<T: 'static>(
    target: &EventLoopWindowTarget<T>,
    settings: &Settings,
    proxy: EventLoopProxy<T>,
    wrap: fn(KeysMessage) -> T,
) -> Option<KeysWindow> {
    let window = WindowBuilder::new()
        .with_title("Endfeather keys")
        .with_window_icon(crate::icons::app_icon(64).and_then(|i| Icon::from_rgba(i.rgba, i.width, i.height).ok()))
        .with_theme(Some(Theme::Dark))
        .with_inner_size(LogicalSize::new(520.0, 380.0))
        .with_resizable(false)
        .with_maximizable(false)
        .with_minimizable(false)
        .build(target)
        .ok()?;
    if let Some(m) = window.current_monitor() {
        let (ms, mp, ws) = (m.size(), m.position(), window.outer_size());
        window.set_outer_position(tao::dpi::PhysicalPosition::new(
            mp.x + (ms.width as i32 - ws.width as i32) / 2,
            mp.y + (ms.height as i32 - ws.height as i32) / 2,
        ));
    }

    let initial = serde_json::json!({
        "showHide": normalised(&settings.show_hide_hotkey),
        "mute": normalised(&settings.mute_hotkey),
        "deafen": normalised(&settings.deafen_hotkey),
        "pushToTalk": normalised(&settings.push_to_talk_key),
    });
    let html = PAGE.replace("/*INITIAL*/null", &initial.to_string());
    // Its own small profile: no Discord login or Endcord in here.
    let mut context = WebContext::new(Some(crate::paths::data_dir().join("KeysWindow")));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(html)
        .with_background_color((43, 45, 49, 255))
        .with_devtools(false)
        .with_ipc_handler(move |req| {
            let body = req.body();
            let msg = if body == "cancel" {
                Some(KeysMessage::Cancel)
            } else {
                serde_json::from_str::<Chosen>(body).ok().map(|c| KeysMessage::Save(c.cleaned()))
            };
            if let Some(m) = msg {
                let _ = proxy.send_event(wrap(m));
            }
        })
        .build(&window)
        .ok()?;
    Some(KeysWindow { window, _webview: webview, _context: context })
}

const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>Endfeather keys</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; }
  body { margin: 0; padding: 18px 20px; background: #2b2d31; color: #dbdee1;
         font: 14px/1.45 "Segoe UI", system-ui, sans-serif; user-select: none; }
  p { margin: 0 0 14px; }
  .note { color: #949ba4; font-size: 13px; margin: 12px 0 16px; }
  .row { display: grid; grid-template-columns: 170px 1fr auto; gap: 10px; align-items: center; margin-bottom: 8px; }
  .key { background: #1e1f22; border: 1px solid #1e1f22; border-radius: 4px; padding: 7px 10px; cursor: pointer;
         min-height: 34px; outline: none; font-variant-numeric: tabular-nums; }
  .key:focus { border-color: #949cf7; }
  .key.none { color: #80848e; }
  button { font: inherit; border: 0; border-radius: 4px; padding: 7px 14px; cursor: pointer; color: #fff; background: #4e5058; }
  button:hover { background: #6d6f78; }
  button:focus-visible { outline: 2px solid #949cf7; outline-offset: 2px; }
  button.primary { background: #5865f2; }
  button.primary:hover { background: #4752c4; }
  .buttons { display: flex; justify-content: flex-end; gap: 8px; }
</style></head>
<body>
<p>Click a box and press the key or combination you want. These work from anywhere, even in a game.</p>
<div class="row"><span>Show or hide Endfeather</span><div class="key" tabindex="0" data-k="showHide"></div><button data-clear="showHide">Clear</button></div>
<div class="row"><span>Mute</span><div class="key" tabindex="0" data-k="mute"></div><button data-clear="mute">Clear</button></div>
<div class="row"><span>Deafen</span><div class="key" tabindex="0" data-k="deafen"></div><button data-clear="deafen">Clear</button></div>
<div class="row"><span>Push to talk (hold)</span><div class="key" tabindex="0" data-k="pushToTalk"></div><button data-clear="pushToTalk">Clear</button></div>
<p class="note">For push to talk, also pick "Push to Talk" in Discord's Voice settings and give it the same key.</p>
<div class="buttons"><button class="primary" id="save">Save</button><button id="cancel">Cancel</button></div>
<script>
const values = /*INITIAL*/null;
const boxes = [...document.querySelectorAll('.key')];

// The settings-file name for a DOM key code, as Endfeather writes it.
function keyName(code) {
  let m;
  if ((m = /^Key([A-Z])$/.exec(code))) return m[1];
  if ((m = /^Digit(\d)$/.exec(code))) return m[1];
  if ((m = /^F(\d{1,2})$/.exec(code)) && +m[1] >= 1 && +m[1] <= 24) return code;
  if ((m = /^Numpad(\d)$/.exec(code))) return 'NumPad' + m[1];
  return ({
    Backquote: '`', Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']', Semicolon: ';', Quote: "'",
    Comma: ',', Period: '.', Slash: '/', Backslash: '\\', IntlBackslash: 'OemBackslash', Space: 'Space',
    Enter: 'Enter', NumpadEnter: 'Enter', Insert: 'Insert', Delete: 'Delete', Home: 'Home', End: 'End',
    PageUp: 'PageUp', PageDown: 'PageDown', ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ArrowDown: 'Down',
    Pause: 'Pause', ScrollLock: 'Scroll', CapsLock: 'CapsLock', PrintScreen: 'PrintScreen', ContextMenu: 'Apps',
    NumpadMultiply: 'Multiply', NumpadAdd: 'Add', NumpadSubtract: 'Subtract', NumpadDecimal: 'Decimal',
    NumpadDivide: 'Divide', NumLock: 'NumLock', Backspace: 'Back',
  })[code] || null;
}

function show(box, text) {
  const v = text ?? values[box.dataset.k];
  box.textContent = v || (document.activeElement === box ? 'Press a key…' : 'None');
  box.classList.toggle('none', !v);
}
boxes.forEach(b => {
  show(b);
  b.addEventListener('focus', () => show(b));
  b.addEventListener('blur', () => show(b));
  b.addEventListener('keydown', e => {
    // Tab moves on; Escape leaves the box.
    if (e.key === 'Tab') return;
    e.preventDefault();
    if (e.key === 'Escape') { b.blur(); return; }
    const mods = (e.ctrlKey ? 'Ctrl+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey ? 'Shift+' : '');
    if ((e.code === 'Backspace' || e.code === 'Delete') && !mods) { values[b.dataset.k] = ''; show(b); return; }
    const name = keyName(e.code);
    if (!name) { show(b, mods ? mods + '…' : undefined); return; } // only modifiers so far
    values[b.dataset.k] = mods + name;
    show(b);
  });
  b.addEventListener('keyup', () => { if (document.activeElement === b) show(b); });
});
document.querySelectorAll('[data-clear]').forEach(btn => btn.addEventListener('click', () => {
  values[btn.dataset.clear] = '';
  boxes.forEach(b => show(b));
}));
document.getElementById('save').addEventListener('click', () => window.ipc.postMessage(JSON.stringify(values)));
document.getElementById('cancel').addEventListener('click', () => window.ipc.postMessage('cancel'));
document.addEventListener('keydown', e => {
  if (e.target.classList && e.target.classList.contains('key')) return;
  if (e.key === 'Escape') window.ipc.postMessage('cancel');
});
document.getElementById('save').focus();
</script>
</body></html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaned_keeps_only_keys_that_read_back() {
        let c = Chosen {
            show_hide: "Ctrl+Alt+Shift+D".into(),
            mute: "Ctrl+Alt+".into(),
            deafen: "".into(),
            push_to_talk: "NumPad5".into(),
        }
        .cleaned();
        assert_eq!(c.show_hide, "Ctrl+Alt+Shift+D");
        assert_eq!(c.mute, "");
        assert_eq!(c.deafen, "");
        assert_eq!(c.push_to_talk, "NumPad5");
    }

    #[test]
    fn page_names_parse() {
        // Every name the page can produce is one Hotkey reads back unchanged.
        for name in [
            "A", "Z", "0", "9", "F1", "F24", "NumPad0", "`", "-", "=", "[", "]", ";", "'", ",", ".", "/", "\\",
            "OemBackslash", "Space", "Enter", "Insert", "Delete", "Home", "End", "PageUp", "PageDown", "Left",
            "Right", "Up", "Down", "Pause", "Scroll", "CapsLock", "PrintScreen", "Apps", "Multiply", "Add",
            "Subtract", "Decimal", "Divide", "NumLock", "Back",
        ] {
            let text = format!("Ctrl+Alt+Shift+{name}");
            assert_eq!(Hotkey::parse(&text).map(|k| k.to_string()), Some(text.clone()), "{name}");
        }
    }
}
