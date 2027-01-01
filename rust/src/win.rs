//! Small Windows helpers: the taskbar badge and flash, opening links and files,
//! the Start with Windows entry, and message boxes.

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            Registry::{
                RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
            },
        },
        UI::{
            Shell::{ITaskbarList3, ShellExecuteW, TaskbarList},
            WindowsAndMessaging::{
                FlashWindowEx, GetForegroundWindow, MessageBoxW, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY, HICON,
                MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO, MB_ICONQUESTION, IDYES, SW_SHOWNORMAL,
            },
        },
    },
};

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// Opens a web link in the default browser. Only http and https.
pub fn open_url(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        shell_open(url, None);
    }
}

/// Opens a file or folder with its default program, or with `program`.
pub fn shell_open(target: &str, program: Option<&str>) {
    unsafe {
        let (file, params) = match program {
            Some(p) => (HSTRING::from(p), HSTRING::from(format!("\"{target}\""))),
            None => (HSTRING::from(target), HSTRING::new()),
        };
        let params = if params.is_empty() { PCWSTR::null() } else { PCWSTR(params.as_ptr()) };
        ShellExecuteW(None, &HSTRING::from("open"), &file, params, None, SW_SHOWNORMAL);
    }
}

pub fn info_box(title: &str, text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONINFORMATION);
    }
}

pub fn warning_box(title: &str, text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONWARNING);
    }
}

pub fn yes_no_box(title: &str, text: &str) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// Flashes the taskbar button until the window is focused.
pub fn flash_taskbar(hwnd: HWND) {
    unsafe {
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 3,
            dwTimeout: 0,
        };
        let _ = FlashWindowEx(&info);
    }
}

/// Sets (or clears, with None) the small badge on the taskbar button.
pub fn set_overlay(hwnd: HWND, icon: Option<HICON>, description: &str) {
    unsafe {
        let Ok(list) = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) else { return };
        if list.HrInit().is_err() {
            return;
        }
        let _ = list.SetOverlayIcon(hwnd, icon.unwrap_or_default(), &HSTRING::from(description));
    }
}

// ---- Start with Windows: HKCU Run key, per user, no admin ----

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Endfeather";

pub fn startup_command() -> Option<String> {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(RUN_VALUE),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

pub fn set_startup(on: bool) {
    if on {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        set_startup_command(&format!("\"{exe}\" --tray"));
    } else {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from(RUN_VALUE));
        }
    }
}

pub fn set_startup_command(command: &str) {
    unsafe {
        {
            let value: Vec<u16> = command.encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(RUN_KEY),
                &HSTRING::from(RUN_VALUE),
                REG_SZ.0,
                Some(value.as_ptr() as *const _),
                (value.len() * 2) as u32,
            );
        }
    }
}
