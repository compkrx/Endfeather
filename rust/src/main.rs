//! Endfeather, in Rust. A light Discord client for Windows on the WebView2 runtime
//! that ships with Windows, with the Endcord mod loaded as a browser extension.
//!
//! This is the start of the rewrite: window, Discord, Endcord and the tray. It shares
//! its data folder with the C# version, so either can be used on the same login.

#![windows_subsystem = "windows"]

mod endcord;
mod instance;
mod log;
mod paths;
mod settings;
mod util;
mod window_state;

use tao::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon, Theme, Window, WindowBuilder},
};
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use settings::Settings;
use window_state::WindowState;

const APP_NAME: &str = "Endfeather";
const ICON: &[u8] = include_bytes!("../../app.ico");

#[derive(Debug)]
enum UserEvent {
    /// Another launch asked this one to come forward.
    Show,
    Menu(MenuEvent),
    Tray(TrayIconEvent),
    Title(String),
    /// A newer Endcord was downloaded; register it and reload.
    EndcordUpdated,
}

fn main() {
    let start_parked = std::env::args().any(|a| a.eq_ignore_ascii_case("--tray"));
    log::info(format!("Starting{}", if start_parked { " (--tray)" } else { "" }));

    let Some(instance) = instance::acquire() else {
        return; // the running Endfeather (Rust or C#) was asked to show itself
    };

    let settings = Settings::load();
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    {
        let p = proxy.clone();
        instance.watch(move || {
            let _ = p.send_event(UserEvent::Show);
        });
        let p = proxy.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let _ = p.send_event(UserEvent::Menu(e));
        })));
        let p = proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            let _ = p.send_event(UserEvent::Tray(e));
        }));
    }

    let saved = WindowState::load();
    let window = WindowBuilder::new()
        .with_title(APP_NAME)
        .with_window_icon(load_icon(256).map(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok()).flatten())
        .with_theme(Some(Theme::Dark))
        .with_min_inner_size(PhysicalSize::new(560, 480))
        .with_inner_size(PhysicalSize::new(1100, 720))
        .with_visible(false)
        .build(&event_loop)
        .expect("couldn't create the window");
    restore_placement(&window, saved);

    let mut web_context = WebContext::new(Some(paths::data_dir()));
    let webview = build_webview(&window, &mut web_context, &settings, proxy.clone());

    // Register Endcord before the first page load, then go to Discord.
    if endcord::enabled() && endcord::current_tag().is_some() {
        if let Err(e) = endcord::sync(&webview.webview()) {
            log::error(format!("Endcord sync: {e}"));
        }
    }
    let _ = webview.zoom(settings.zoom);
    let _ = webview.load_url(settings.start_url());
    if endcord::enabled() && (endcord::current_tag().is_none() || endcord::due_for_check()) {
        check_endcord_in_background(proxy.clone());
    }

    if !start_parked {
        show(&window, saved.map_or(false, |s| s.maximized));
    }

    let menu = Menu::new();
    let open = MenuItem::new(format!("Open {APP_NAME}"), true, None);
    let load_endcord = CheckMenuItem::new("Load Endcord", true, endcord::enabled(), None);
    let quit = MenuItem::new("Quit", true, None);
    let _ = menu.append_items(&[&open, &PredefinedMenuItem::separator(), &load_endcord, &PredefinedMenuItem::separator(), &quit]);
    let tray: TrayIcon = TrayIconBuilder::new()
        .with_tooltip(APP_NAME)
        .with_icon(tray_icon_image())
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .expect("couldn't create the tray icon");

    let mut maximized = saved.map_or(false, |s| s.maximized);
    let mut restore_max = maximized;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _keep = (&tray, &web_context, &instance);

        match event {
            Event::NewEvents(StartCause::Init) => {}
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                save_placement(&window, maximized);
                if settings.close_to_tray {
                    window.set_visible(false);
                } else {
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                if !window.is_minimized() {
                    maximized = window.is_maximized();
                    restore_max = maximized;
                }
            }
            Event::UserEvent(UserEvent::Show) => show(&window, restore_max),
            Event::UserEvent(UserEvent::Title(t)) => {
                window.set_title(&if t.trim().is_empty() { APP_NAME.to_string() } else { format!("{t} — {APP_NAME}") });
            }
            Event::UserEvent(UserEvent::EndcordUpdated) => {
                if let Err(e) = endcord::sync(&webview.webview()) {
                    log::error(format!("Endcord sync: {e}"));
                }
                let _ = webview.reload();
            }
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            })) => {
                if window.is_visible() && !window.is_minimized() {
                    save_placement(&window, maximized);
                    window.set_visible(false);
                } else {
                    show(&window, restore_max);
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == open.id() {
                    show(&window, restore_max);
                } else if e.id == load_endcord.id() {
                    let on = load_endcord.is_checked();
                    endcord::set_enabled(on);
                    if on && endcord::current_tag().is_none() {
                        check_endcord_in_background(proxy.clone());
                    } else {
                        if let Err(e) = endcord::sync(&webview.webview()) {
                            log::error(format!("Endcord sync: {e}"));
                        }
                        let _ = webview.reload();
                    }
                } else if e.id == quit.id() {
                    if window.is_visible() {
                        save_placement(&window, maximized);
                    }
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}

fn build_webview(window: &Window, context: &mut WebContext, settings: &Settings, proxy: EventLoopProxy<UserEvent>) -> WebView {
    // autoplay: ringtones play before the window is focused. disk-cache-size: cap the
    // HTTP cache at 100 MB. The rest are wry's defaults (no mini menu, no SmartScreen).
    let mut args = String::from(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --autoplay-policy=no-user-gesture-required --disk-cache-size=104857600",
    );
    if let Some(p) = settings.safe_proxy() {
        args.push_str(&format!(" --proxy-server={p}"));
    }
    if !settings.hardware_acceleration {
        args.push_str(" --disable-gpu");
    }
    // Lets you add flags such as --remote-debugging-port=NNNN for debugging.
    if let Ok(extra) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
        if !extra.trim().is_empty() {
            args.push(' ');
            args.push_str(extra.trim());
        }
    }

    WebViewBuilder::new_with_web_context(context)
        .with_background_color((49, 51, 56, 255)) // Discord-ish grey, no white flash
        .with_devtools(settings.dev_tools)
        .with_autoplay(true)
        .with_additional_browser_args(args)
        .with_browser_extensions_enabled(true)
        .with_document_title_changed_handler(move |t| {
            let _ = proxy.send_event(UserEvent::Title(t));
        })
        .with_new_window_req_handler(|url, _| {
            if url.starts_with("about:") || util::is_discord_host(&url) {
                NewWindowResponse::Allow // a Discord pop-out
            } else {
                open_in_browser(&url); // a posted link
                NewWindowResponse::Deny
            }
        })
        .build(window)
        .expect("couldn't start WebView2 (is the WebView2 Runtime installed?)")
}

fn check_endcord_in_background(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || match endcord::update() {
        Ok(Some(tag)) => {
            log::info(format!("Endcord {tag} downloaded"));
            let _ = proxy.send_event(UserEvent::EndcordUpdated);
        }
        Ok(None) => {}
        Err(e) => log::error(format!("Endcord update: {e}")),
    });
}

fn show(window: &Window, maximized: bool) {
    window.set_visible(true);
    if window.is_minimized() {
        window.set_minimized(false);
    }
    if maximized {
        window.set_maximized(true);
    }
    window.set_focus();
}

/// Puts the window where window.txt says, if that's still on a screen. window.txt
/// stores the outer bounds (as the C# version does), so take the frame off.
fn restore_placement(window: &Window, saved: Option<WindowState>) {
    let Some(s) = saved else {
        if let Some(m) = window.current_monitor() {
            let (ms, mp, ws) = (m.size(), m.position(), window.outer_size());
            window.set_outer_position(PhysicalPosition::new(
                mp.x + (ms.width as i32 - ws.width as i32) / 2,
                mp.y + (ms.height as i32 - ws.height as i32) / 2,
            ));
        }
        return;
    };
    let on_screen = window.available_monitors().any(|m| {
        let (p, z) = (m.position(), m.size());
        s.x < p.x + z.width as i32 && s.x + s.width as i32 > p.x && s.y < p.y + z.height as i32 && s.y + s.height as i32 > p.y
    });
    if !on_screen {
        return;
    }
    let (outer, inner) = (window.outer_size(), window.inner_size());
    let (fw, fh) = (outer.width.saturating_sub(inner.width), outer.height.saturating_sub(inner.height));
    window.set_inner_size(PhysicalSize::new(s.width.saturating_sub(fw).max(560), s.height.saturating_sub(fh).max(480)));
    window.set_outer_position(PhysicalPosition::new(s.x, s.y));
}

fn save_placement(window: &Window, maximized: bool) {
    if window.is_minimized() || maximized {
        // Keep the last normal bounds; only record that it was maximized.
        if let Some(mut s) = WindowState::load() {
            s.maximized = maximized;
            s.save();
        }
        return;
    }
    let (Ok(p), z) = (window.outer_position(), window.outer_size()) else { return };
    WindowState { x: p.x, y: p.y, width: z.width, height: z.height, maximized: false }.save();
}

fn open_in_browser(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    use windows::{core::HSTRING, Win32::UI::Shell::ShellExecuteW, Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL};
    unsafe {
        ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
    }
}

/// The largest image in app.ico at or under `max` pixels, as RGBA.
fn load_icon(max: u32) -> Option<(Vec<u8>, u32, u32)> {
    let dir = ico::IconDir::read(std::io::Cursor::new(ICON)).ok()?;
    let entry = dir
        .entries()
        .iter()
        .filter(|e| e.width() <= max)
        .max_by_key(|e| e.width())?;
    let img = entry.decode().ok()?;
    Some((img.rgba_data().to_vec(), img.width(), img.height()))
}

fn tray_icon_image() -> tray_icon::Icon {
    let (rgba, w, h) = load_icon(32).expect("app.ico has no icon");
    tray_icon::Icon::from_rgba(rgba, w, h).expect("bad tray icon")
}
