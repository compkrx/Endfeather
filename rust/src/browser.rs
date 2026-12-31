//! Everything Endfeather does inside WebView2 beyond what wry offers: telemetry
//! blocking, permissions, notifications, crash recovery, zoom, reduced motion,
//! Hide Quests, the DevTools protocol and cache clearing. Ported from the C# app.

use std::{cell::Cell, cell::RefCell, rc::Rc, sync::mpsc};

use tao::event_loop::EventLoopProxy;
use webview2_com::{
    take_pwstr, wait_with_pump, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler, ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NotificationReceivedEventHandler, PermissionRequestedEventHandler,
    ProcessFailedEventHandler, WebResourceRequestedEventHandler, ZoomFactorChangedEventHandler,
};
use windows::{
    core::{Interface, BOOL, HSTRING, PWSTR},};

/// Answered locally with an empty 204 while BlockTelemetry is on. Same list as the C# app.
pub const BLOCK_PATTERNS: &[&str] = &[
    "*/api/*/science*",             // behavioural analytics firehose
    "*/api/*/metrics*",             // client perf-metrics reporting
    "*sentry*",                     // crash / error telemetry
    "*/api/*/outbound-promotions*", // Nitro / boost upsell promos
    "*/api/*/users/@me/contacts*",  // contact-list upload ("find your friends")
    "*friend-finder*",              // contact-sync friend finder
    "*friend-suggestions*",         // suggested-friends feed
];

/// Injected at document-create while HideQuests is on. Targets aria-label rather than
/// hashed class names, so a redesign could break it.
pub const HIDE_QUESTS_SCRIPT: &str = r#"(function () {
  // Runs before the page exists, so wait for its <head>.
  function add() {
    if (document.getElementById('endfeather-hide-quests')) return;
    const style = document.createElement('style');
    style.id = 'endfeather-hide-quests';
    style.textContent = '[aria-label*="Quest" i] { display: none !important; }';
    (document.head || document.documentElement).appendChild(style);
  }
  if (document.head) add();
  else document.addEventListener('DOMContentLoaded', add, { once: true });
})();"#;

#[derive(Debug, Clone)]
pub enum BrowserEvent {
    /// A Discord notification to show from the tray, while Endfeather isn't in front.
    Notification { title: String, body: String },
    /// The page finished loading.
    Loaded { success: bool },
    RendererFailed,
    BrowserExited,
    Zoom(f64),
}

/// Flags the handlers read on the spot. Same thread as the UI.
pub struct Live {
    pub block_telemetry: Cell<bool>,
    pub system_notifications: Cell<bool>,
    pub main_hwnd: Cell<isize>,
}

thread_local! {
    /// The notification shown in the tray balloon, to report a click or close to the page.
    static PENDING: RefCell<Option<ICoreWebView2Notification>> = const { RefCell::new(None) };
}

pub fn hook<E: From<BrowserEvent> + 'static>(
    core: &ICoreWebView2,
    controller: &ICoreWebView2Controller,
    env: &ICoreWebView2Environment,
    live: Rc<Live>,
    proxy: EventLoopProxy<E>,
) -> windows::core::Result<()> {
    unsafe {
        let mut token = 0i64;

        // Telemetry, at the network layer. Filters stay registered; the handler checks
        // the flag so the tray toggle applies without a restart.
        for pattern in BLOCK_PATTERNS {
            core.AddWebResourceRequestedFilter(&HSTRING::from(*pattern), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        }
        {
            let (live, env) = (live.clone(), env.clone());
            core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let (true, Some(args)) = (live.block_telemetry.get(), args) {
                        let response = env.CreateWebResourceResponse(None, 204, &HSTRING::from("No Content"), &HSTRING::new())?;
                        args.SetResponse(&response)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        // Granted up front so no permission prompt appears.
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    args.PermissionKind(&mut kind)?;
                    if [
                        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
                        COREWEBVIEW2_PERMISSION_KIND_CAMERA,
                        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
                        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
                    ]
                    .contains(&kind)
                    {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Notifications come from the tray icon, so clicking one brings the window up.
        if let Ok(core24) = core.cast::<ICoreWebView2_24>() {
            let (live, proxy) = (live.clone(), proxy.clone());
            core24.add_NotificationReceived(
                &NotificationReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    if !live.system_notifications.get() {
                        return Ok(()); // WebView2 shows its own
                    }
                    args.SetHandled(true)?;
                    // Nothing to add while you're looking at it: Discord already shows the message.
                    if crate::win::foreground().0 as isize == live.main_hwnd.get() {
                        return Ok(());
                    }
                    let n = args.Notification()?;
                    let mut p = PWSTR::null();
                    n.Title(&mut p)?;
                    let title = take_pwstr(p);
                    let mut p = PWSTR::null();
                    n.Body(&mut p)?;
                    let mut body = take_pwstr(p);
                    if body.chars().count() > 240 {
                        body = body.chars().take(237).collect::<String>() + "â€¦";
                    }
                    let _ = n.ReportShown();
                    PENDING.with(|slot| {
                        if let Some(old) = slot.borrow_mut().replace(n) {
                            let _ = old.ReportClosed();
                        }
                    });
                    let _ = proxy.send_event(BrowserEvent::Notification { title, body }.into());
                    Ok(())
                })),
                &mut token,
            )?;
        }

        {
            let proxy = proxy.clone();
            core.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    let event = if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                        Some(BrowserEvent::BrowserExited)
                    } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                        || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
                    {
                        Some(BrowserEvent::RendererFailed)
                    } else {
                        None
                    };
                    if let Some(e) = event {
                        let _ = proxy.send_event(e.into());
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        {
            let proxy = proxy.clone();
            core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    let mut ok = BOOL::default();
                    if let Some(args) = args {
                        args.IsSuccess(&mut ok)?;
                    }
                    let _ = proxy.send_event(BrowserEvent::Loaded { success: ok.as_bool() }.into());
                    Ok(())
                })),
                &mut token,
            )?;
        }

        // Zoom (Ctrl + plus/minus/0) persists.
        {
            let proxy = proxy.clone();
            controller.add_ZoomFactorChanged(
                &ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(c) = sender {
                        let mut z = 1.0;
                        c.ZoomFactor(&mut z)?;
                        let _ = proxy.send_event(BrowserEvent::Zoom((z * 100.0).round() / 100.0).into());
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        // No status bar, no back-swipe (it would unload the app), dark transient pages.
        let settings = core.Settings()?;
        settings.SetIsStatusBarEnabled(false)?;
        if let Ok(s6) = settings.cast::<ICoreWebView2Settings6>() {
            s6.SetIsSwipeNavigationEnabled(false)?;
        }
        if let Ok(profile) = core.cast::<ICoreWebView2_13>().and_then(|c| c.Profile()) {
            let _ = profile.SetPreferredColorScheme(COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK);
        }
        Ok(())
    }
}

/// F12 and right-click Inspect. Discord has its own right-click menus otherwise.
pub fn set_dev_tools(core: &ICoreWebView2, on: bool) {
    unsafe {
        if let Ok(s) = core.Settings() {
            let _ = s.SetAreDevToolsEnabled(on);
            let _ = s.SetAreDefaultContextMenusEnabled(on);
        }
    }
}

/// Calls a DevTools protocol method without waiting for the answer.
pub fn devtools(core: &ICoreWebView2, method: &str, params_json: &str) {
    unsafe {
        let _ = core.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(params_json),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
    }
}

/// Runs a script in the page without waiting for its result.
pub fn execute_script(core: &ICoreWebView2, js: &str) {
    unsafe {
        let _ = core.ExecuteScript(&HSTRING::from(js), &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))));
    }
}

pub fn set_reduced_motion(core: &ICoreWebView2, on: bool) {
    let params = if on {
        r#"{"features":[{"name":"prefers-reduced-motion","value":"reduce"}]}"#
    } else {
        r#"{"features":[]}"#
    };
    devtools(core, "Emulation.setEmulatedMedia", params);
}

/// Adds a script that runs before every page's own scripts. Returns its id.
pub fn add_startup_script(core: &ICoreWebView2, js: &str) -> Option<String> {
    unsafe {
        let (tx, rx) = mpsc::channel();
        core.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(js),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |r, id| {
                let _ = tx.send(r.map(|_| id));
                Ok(())
            })),
        )
        .ok()?;
        wait_with_pump(rx).ok()?.ok()
    }
}

pub fn remove_startup_script(core: &ICoreWebView2, id: &str) {
    unsafe {
        let _ = core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(id));
    }
}

/// Low while parked: Chromium trims its heaps. The page and socket stay alive.
pub fn set_memory_low(core: &ICoreWebView2, low: bool) {
    unsafe {
        if let Ok(c) = core.cast::<ICoreWebView2_19>() {
            let _ = c.SetMemoryUsageTargetLevel(if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            });
        }
    }
}

/// Clears the HTTP and Cache Storage caches (not the login), then reloads.
pub fn clear_cache_and_reload(core: &ICoreWebView2) {
    unsafe {
        let Ok(profile) = core.cast::<ICoreWebView2_13>().and_then(|c| c.Profile()).and_then(|p| p.cast::<ICoreWebView2Profile2>())
        else {
            return;
        };
        let reload = core.clone();
        let _ = profile.ClearBrowsingData(
            COREWEBVIEW2_BROWSING_DATA_KINDS(
                COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE.0,
            ),
            &ClearBrowsingDataCompletedHandler::create(Box::new(move |_| {
                let _ = reload.Reload();
                Ok(())
            })),
        );
    }
}

/// Tells the page its notification was clicked (Discord then opens that chat).
pub fn notification_clicked() {
    PENDING.with(|slot| {
        if let Some(n) = slot.borrow_mut().take() {
            unsafe {
                let _ = n.ReportClicked();
            }
        }
    });
}
