//! One Endfeather at a time. Uses the same names as the C# version, so the two never
//! run together on the same Discord profile, and a second launch of either brings the
//! running one to the front.

use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE},
        System::Threading::{
            CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
            INFINITE,
        },
    },
};

const MUTEX: &str = r"Local\Endfeather_SingleInstance";
const SHOW_EVENT: &str = r"Local\Endfeather_Show";

pub struct Instance {
    _mutex: HANDLE,
    show_event: HANDLE,
}

// The handles are plain kernel handles, usable from any thread.
unsafe impl Send for Instance {}

/// The lock if this is the first Endfeather, or None after asking the running one to show.
pub fn acquire() -> Option<Instance> {
    let lock = try_lock();
    if lock.is_none() {
        signal_show();
    }
    lock
}

/// The lock if no other Endfeather (Rust or C#) is running, without signalling it.
pub fn try_lock() -> Option<Instance> {
    unsafe {
        let mutex = CreateMutexW(None, true, &HSTRING::from(MUTEX)).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return None;
        }
        let show_event = CreateEventW(None, false, false, &HSTRING::from(SHOW_EVENT)).ok()?;
        let _ = w!(""); // keep the macro import used on every configuration
        Some(Instance { _mutex: mutex, show_event })
    }
}

/// Asks the running Endfeather to come to the front.
fn signal_show() {
    unsafe {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(SHOW_EVENT)) {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
}

impl Instance {
    /// Calls `on_show` (from a background thread) each time another launch asks to show.
    pub fn watch(&self, on_show: impl Fn() + Send + 'static) {
        let ev = self.show_event.0 as usize;
        std::thread::spawn(move || loop {
            let r = unsafe { WaitForSingleObject(HANDLE(ev as *mut _), INFINITE) };
            if r.0 != 0 {
                break;
            }
            on_show();
        });
    }
}
