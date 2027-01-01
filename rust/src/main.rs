//! Endfeather, in Rust. A light Discord client for Windows on the WebView2 runtime
//! that ships with Windows, with the Endcord mod loaded as a browser extension.
//!
//! It shares its data folder with the C# version, so either can be used on the same
//! login, and only one of them runs at a time.

#![windows_subsystem = "windows"]

mod browser;
mod endcord;
mod games;
mod hotkeys;
mod icons;
mod installer;
mod instance;
mod keys_window;
mod log;
mod paths;
mod rpc;
mod settings;
mod tray;
mod updater;
mod util;
mod win;
mod window_state;

use std::{rc::Rc, time::SystemTime};

use tao::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    platform::windows::WindowExtWindows,
    window::{Icon as WindowIcon, Theme, Window, WindowBuilder},
};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::Win32::Foundation::HWND;
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use browser::BrowserEvent;
use hotkeys::{Hotkey, Hotkeys, KeyWatcher};
use keys_window::{KeysMessage, KeysWindow};
use settings::Settings;
use tray::{BalloonIcon, Entry, Tray, TrayEvent};
use window_state::WindowState;

const APP_NAME: &str = "Endfeather";
const WEBSITE: &str = "https://upwraps.pages.dev/endfeather/";
const VERSION: &str = updater::VERSION;

#[derive(Debug)]
enum UserEvent {
    /// Another launch asked this one to come forward.
    Show,
    Tray(TrayEvent),
    Title(String),
    /// A background Endcord check finished. `manual` when you asked for it.
    EndcordChecked { result: Result<Option<String>, String>, manual: bool },
    Browser(BrowserEvent),
    Hotkey(i32),
    PushToTalk(bool),
    Keys(KeysMessage),
    /// An update check finished. `quiet` for the daily one.
    UpdateChecked { result: Result<Option<updater::Release>, String>, quiet: bool },
    /// The new exe is in place (Ok), or the update failed.
    UpdateInstalled(Result<std::path::PathBuf, String>),
}

impl From<BrowserEvent> for UserEvent {
    fn from(e: BrowserEvent) -> Self {
        UserEvent::Browser(e)
    }
}

// Tray menu commands.
mod cmd {
    pub const OPEN: u32 = 1;
    pub const LOAD_ENDCORD: u32 = 10;
    pub const UPDATE_ENDCORD: u32 = 11;
    pub const ENDCORD_SITE: u32 = 12;
    pub const REDUCE_MOTION: u32 = 20;
    pub const BLOCK_TELEMETRY: u32 = 21;
    pub const HIDE_QUESTS: u32 = 22;
    pub const FLASH_ON_PING: u32 = 23;
    pub const SYSTEM_NOTIFICATIONS: u32 = 24;
    pub const CLOSE_TO_TRAY: u32 = 25;
    pub const DEV_TOOLS: u32 = 26;
    pub const RICH_PRESENCE: u32 = 27;
    pub const DETECT_GAMES: u32 = 28;
    pub const CHECK_FOR_UPDATES: u32 = 29;
    pub const CHANNEL_STABLE: u32 = 30;
    pub const CHANNEL_PTB: u32 = 31;
    pub const CHANNEL_CANARY: u32 = 32;
    pub const EDIT_SETTINGS: u32 = 40;
    pub const DATA_FOLDER: u32 = 41;
    pub const KEYS: u32 = 42;
    pub const STARTUP: u32 = 50;
    pub const CLEAR_CACHE: u32 = 51;
    pub const INSTALL: u32 = 52;
    pub const UNINSTALL: u32 = 53;
    pub const UPDATE: u32 = 61;
    pub const ABOUT: u32 = 60;
    pub const RESTART: u32 = 70;
    pub const QUIT: u32 = 71;
}

// Registered hotkey ids.
const KEY_SHOW_HIDE: i32 = 1;
const KEY_MUTE: i32 = 2;
const KEY_DEAFEN: i32 = 3;

/// What the event loop should do after an event.
#[derive(PartialEq)]
enum Flow {
    Continue,
    Quit,
    OpenKeys,
}

/// What clicking the current tray balloon does.
enum BalloonAction {
    /// Bring the window up and tell Discord its notification was clicked.
    Chat,
    OpenUrl(String),
    InstallUpdate(updater::Release),
}

struct App {
    window: Window,
    webview: WebView,
    core: ICoreWebView2,
    settings: Settings,
    live: Rc<browser::Live>,
    tray: Tray,
    proxy: EventLoopProxy<UserEvent>,
    base_image: icons::Image,
    base_icon: icons::Icon,
    badge_icon: Option<icons::Icon>,
    overlay_icon: Option<icons::Icon>,
    badge_count: u32,
    maximized: bool,
    restore_max: bool,
    hide_quests_script: Option<String>,
    balloon: Option<BalloonAction>,
    first_load: bool,
    start_parked: bool,
    hotkeys: Hotkeys,
    ptt: Option<KeyWatcher>,
    ptt_sent_down: bool,
    keys_window: Option<KeysWindow>,
    rpc: Option<rpc::RpcBridge>,
    games: Option<games::GameDetector>,
    pending_release: Option<updater::Release>,
}

fn main() {
    // Log what went wrong instead of vanishing without a trace.
    std::panic::set_hook(Box::new(|info| log::error(format!("Crashed: {info}"))));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x.eq_ignore_ascii_case(a));
    if has("--uninstall") || has("--install") || has("--update") {
        command_line(&has);
        return;
    }
    let start_parked = has("--tray");
    log::info(format!("Starting{}", if start_parked { " (--tray)" } else { "" }));

    let Some(instance) = instance::acquire() else {
        return; // the running Endfeather (Rust or C#) was asked to show itself
    };
    updater::clean_up_old_exe();
    installer::refresh_version();

    let settings = Settings::load();
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    {
        let p = proxy.clone();
        instance.watch(move || {
            let _ = p.send_event(UserEvent::Show);
        });
    }

    let saved = WindowState::load();
    let window = WindowBuilder::new()
        .with_title(APP_NAME)
        .with_window_icon(icons::app_icon(256).and_then(|i| WindowIcon::from_rgba(i.rgba, i.width, i.height).ok()))
        .with_theme(Some(Theme::Dark))
        .with_min_inner_size(PhysicalSize::new(560, 480))
        .with_inner_size(PhysicalSize::new(1100, 720))
        .with_visible(false)
        .build(&event_loop)
        .expect("couldn't create the window");
    restore_placement(&window, saved);

    let mut web_context = WebContext::new(Some(paths::data_dir()));
    let webview = match build_webview(&window, &mut web_context, &settings, proxy.clone()) {
        Ok(w) => w,
        Err(e) => {
            log::error(format!("WebView2 didn't start: {e}"));
            let missing = wry::webview_version().is_err();
            let text = if missing {
                "Endfeather needs the Microsoft Edge WebView2 Runtime, which isn't installed.\n\nOpen the download page?"
            } else {
                "Discord's browser (WebView2) didn't start. Restarting Windows usually fixes this.\n\nOpen the WebView2 download page to repair it?"
            };
            if win::yes_no_box(APP_NAME, text) {
                win::open_url("https://developer.microsoft.com/microsoft-edge/webview2/");
            }
            return;
        }
    };
    let core = webview.webview();

    let live = Rc::new(browser::Live {
        block_telemetry: settings.block_telemetry.into(),
        system_notifications: settings.system_notifications.into(),
        main_hwnd: (window.hwnd() as isize).into(),
    });
    if let Err(e) = browser::hook(&core, &webview.controller(), &webview.environment(), live.clone(), proxy.clone()) {
        log::error(format!("WebView2 hooks: {e}"));
    }
    browser::set_dev_tools(&core, settings.dev_tools);

    let base_image = icons::app_icon(32).expect("app.ico has no 32 px image");
    let base_icon = icons::Icon::from_image(&base_image).expect("couldn't make the tray icon");
    let tray = {
        let p = proxy.clone();
        Tray::new(base_icon.0, APP_NAME, move |e| {
            let _ = p.send_event(UserEvent::Tray(e));
        })
        .expect("couldn't create the tray icon")
    };

    let hotkeys = {
        let p = proxy.clone();
        Hotkeys::new(move |id| {
            let _ = p.send_event(UserEvent::Hotkey(id));
        })
        .expect("couldn't create the hotkey window")
    };

    let maximized = saved.is_some_and(|s| s.maximized);
    let mut app = App {
        window,
        webview,
        core,
        settings,
        live,
        tray,
        proxy: proxy.clone(),
        base_image,
        base_icon,
        badge_icon: None,
        overlay_icon: None,
        badge_count: 0,
        maximized,
        restore_max: maximized,
        hide_quests_script: None,
        balloon: None,
        first_load: true,
        start_parked,
        hotkeys,
        ptt: None,
        ptt_sent_down: false,
        keys_window: None,
        rpc: None,
        games: None,
        pending_release: None,
    };
    app.refresh_menu();
    app.setup_hotkeys(true);
    // Serve the game-side pipe before Discord loads.
    app.set_rich_presence(app.settings.rich_presence);
    app.apply_hide_quests();

    // Register Endcord before the first page load, then go to Discord.
    if endcord::enabled() && endcord::current_tag().is_some() {
        if let Err(e) = endcord::sync(&app.core) {
            log::error(format!("Endcord sync: {e}"));
        }
    }
    let _ = app.webview.zoom(app.settings.zoom);
    if app.settings.reduce_motion {
        browser::set_reduced_motion(&app.core, true);
    }
    let _ = app.webview.load_url(app.settings.start_url());
    if endcord::enabled() && (endcord::current_tag().is_none() || endcord::due_for_check()) {
        check_endcord(proxy.clone(), false);
    }

    if start_parked {
        // Load Discord without drawing it, as the C# app does when started in the tray.
        let _ = app.webview.set_visible(false);
    } else {
        app.show();
    }
    if let Some(before) = updater::take_updated_from().filter(|_| !updater::is_dev_build()) {
        log::info(format!("Updated from {before} to {VERSION}"));
        app.notify(
            APP_NAME,
            &format!("Updated from {before} to {VERSION}. Click to see what's new."),
            BalloonIcon::Info,
            Some(BalloonAction::OpenUrl(format!("https://github.com/{}/releases/tag/v{VERSION}", updater::REPO))),
        );
    }
    if app.settings.check_for_updates && updater::due_for_check() {
        check_update(proxy.clone(), true);
    }

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _keep = (&web_context, &instance);
        match event {
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. }
                if app.keys_window.as_ref().is_some_and(|k| k.window.id() == window_id) =>
            {
                app.close_keys(None);
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                if app.settings.close_to_tray {
                    app.park();
                } else {
                    app.save_placement();
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                if !app.window.is_minimized() {
                    app.maximized = app.window.is_maximized();
                    app.restore_max = app.maximized;
                }
            }
            Event::UserEvent(e) => match app.handle(e) {
                Flow::Quit => *control_flow = ControlFlow::Exit,
                Flow::OpenKeys => app.open_keys(target),
                Flow::Continue => {}
            },
            _ => {}
        }
    });
}

impl App {
    fn hwnd(&self) -> HWND {
        HWND(self.window.hwnd() as *mut _)
    }

    /// Handles one event.
    fn handle(&mut self, event: UserEvent) -> Flow {
        match event {
            UserEvent::Show => self.show(),
            UserEvent::Title(t) => {
                self.window.set_title(&if t.trim().is_empty() { APP_NAME.to_string() } else { format!("{t} â€” {APP_NAME}") });
                self.update_badges(util::ping_count(&t));
            }
            UserEvent::Tray(TrayEvent::LeftClick) => {
                if self.window.is_visible() && !self.window.is_minimized() {
                    self.park();
                } else {
                    self.show();
                }
            }
            UserEvent::Tray(TrayEvent::BalloonClicked) => match self.balloon.take() {
                Some(BalloonAction::Chat) => {
                    self.show();
                    browser::notification_clicked();
                }
                Some(BalloonAction::OpenUrl(u)) => win::open_url(&u),
                Some(BalloonAction::InstallUpdate(r)) => self.install_update(r),
                None => {}
            },
            // Windows reports a balloon gone when it moves to the notification centre,
            // where it can still be clicked, so keep its action until a newer one.
            UserEvent::Tray(TrayEvent::BalloonGone) => {}
            UserEvent::Tray(TrayEvent::Command(c)) => return self.command(c),
            UserEvent::EndcordChecked { result, manual } => match result {
                Ok(Some(tag)) => {
                    log::info(format!("Endcord {tag} downloaded"));
                    self.sync_endcord_and_reload();
                    if manual {
                        self.notify_info(&format!("Endcord updated to {tag}."));
                    }
                }
                Ok(None) => {
                    if manual {
                        self.notify_info("Endcord is up to date.");
                    }
                }
                Err(e) => {
                    log::error(format!("Endcord update: {e}"));
                    if manual {
                        self.notify(APP_NAME, &format!("Couldn't update Endcord: {e}"), BalloonIcon::Warning, None);
                    }
                }
            },
            UserEvent::Browser(e) => self.browser_event(e),
            UserEvent::Hotkey(id) => self.hotkey(id),
            UserEvent::PushToTalk(pressed) => self.push_to_talk(pressed),
            UserEvent::Keys(KeysMessage::Save(chosen)) => self.close_keys(Some(chosen)),
            UserEvent::Keys(KeysMessage::Cancel) => self.close_keys(None),
            UserEvent::UpdateChecked { result, quiet } => self.update_checked(result, quiet),
            UserEvent::UpdateInstalled(Ok(exe)) => {
                updater::relaunch_after_exit(&exe, if self.window.is_visible() { "" } else { "--tray" });
                if self.window.is_visible() {
                    self.save_placement();
                }
                return Flow::Quit;
            }
            UserEvent::UpdateInstalled(Err(e)) => {
                log::error(format!("Update failed: {e}"));
                self.notify(APP_NAME, &format!("Update failed. {e}"), BalloonIcon::Warning, None);
            }
        }
        Flow::Continue
    }

    fn browser_event(&mut self, event: BrowserEvent) {
        match event {
            BrowserEvent::Notification { title, body } => {
                let title = if title.trim().is_empty() { APP_NAME.to_string() } else { title };
                log::info("Notification shown from the tray"); // never the text
                self.notify(&title, &body, BalloonIcon::None, Some(BalloonAction::Chat));
            }
            BrowserEvent::Loaded { success } => {
                // Re-assert after navigation in case the emulated media resets.
                if self.settings.reduce_motion {
                    browser::set_reduced_motion(&self.core, true);
                }
                if success {
                    self.sync_rpc_plugin(false);
                }
                if success && self.first_load {
                    self.first_load = false;
                    // Started in the tray: Discord is up, so trim the renderer as when parked.
                    if self.start_parked && !self.window.is_visible() {
                        let _ = self.webview.set_visible(false);
                        browser::set_memory_low(&self.core, true);
                    }
                }
            }
            BrowserEvent::RendererFailed => {
                log::info("Renderer failed; reloading");
                let _ = self.webview.reload();
            }
            BrowserEvent::BrowserExited => {
                log::info("WebView2 browser process exited");
                if util::record_crash(&paths::file("browser-crashes.txt"), util::dotnet_ticks(SystemTime::now())) {
                    self.restart();
                } else {
                    // Keeps dying: relaunching again would just loop. Leave it to the user.
                    self.notify(
                        APP_NAME,
                        "Discord's browser keeps crashing. Try turning off hardware acceleration in the settings file, then choose Restart.",
                        BalloonIcon::Warning,
                        None,
                    );
                    self.show();
                }
            }
            BrowserEvent::Zoom(z) => {
                if (z - self.settings.zoom).abs() > f64::EPSILON {
                    self.settings.zoom = z;
                    self.settings.save();
                }
            }
        }
    }

    /// Runs a tray menu command.
    fn command(&mut self, c: u32) -> Flow {
        let s = &mut self.settings;
        match c {
            cmd::OPEN => self.show(),
            cmd::LOAD_ENDCORD => {
                let on = !endcord::enabled();
                endcord::set_enabled(on);
                if on && endcord::current_tag().is_none() {
                    check_endcord(self.proxy.clone(), true);
                } else {
                    self.sync_endcord_and_reload();
                }
            }
            cmd::UPDATE_ENDCORD => check_endcord(self.proxy.clone(), true),
            cmd::ENDCORD_SITE => win::open_url("https://endcord.com"),
            cmd::REDUCE_MOTION => {
                s.reduce_motion = !s.reduce_motion;
                browser::set_reduced_motion(&self.core, s.reduce_motion);
            }
            cmd::BLOCK_TELEMETRY => {
                s.block_telemetry = !s.block_telemetry;
                self.live.block_telemetry.set(s.block_telemetry); // read per request
            }
            cmd::HIDE_QUESTS => {
                s.hide_quests = !s.hide_quests;
                self.apply_hide_quests();
                let _ = self.webview.reload();
            }
            cmd::FLASH_ON_PING => s.flash_on_ping = !s.flash_on_ping,
            cmd::RICH_PRESENCE => {
                s.rich_presence = !s.rich_presence;
                let on = s.rich_presence;
                self.set_rich_presence(on);
                // A fresh bridge needs the plugin to reconnect.
                self.sync_rpc_plugin(on);
            }
            cmd::DETECT_GAMES => {
                s.detect_games = !s.detect_games;
                let on = s.detect_games && s.rich_presence;
                self.set_game_detection(on);
            }
            cmd::SYSTEM_NOTIFICATIONS => {
                s.system_notifications = !s.system_notifications;
                self.live.system_notifications.set(s.system_notifications);
            }
            cmd::CLOSE_TO_TRAY => s.close_to_tray = !s.close_to_tray,
            cmd::CHECK_FOR_UPDATES => s.check_for_updates = !s.check_for_updates,
            cmd::DEV_TOOLS => {
                s.dev_tools = !s.dev_tools;
                browser::set_dev_tools(&self.core, s.dev_tools);
            }
            cmd::CHANNEL_STABLE | cmd::CHANNEL_PTB | cmd::CHANNEL_CANARY => {
                s.channel = match c {
                    cmd::CHANNEL_PTB => "ptb",
                    cmd::CHANNEL_CANARY => "canary",
                    _ => "stable",
                }
                .into();
                let _ = self.webview.load_url(s.start_url());
            }
            cmd::EDIT_SETTINGS => {
                s.save(); // make sure the file exists with every key
                win::shell_open(&paths::file("settings.json").display().to_string(), Some("notepad.exe"));
                self.notify_info("Save the file, then choose Restart from the tray menu to apply it.");
            }
            cmd::DATA_FOLDER => win::shell_open(&paths::data_dir().display().to_string(), None),
            cmd::KEYS => return Flow::OpenKeys,
            cmd::STARTUP => win::set_startup(win::startup_command().is_none()),
            // HTTP and Cache Storage only. Cookies, localStorage and IndexedDB, where the
            // login lives, are left alone.
            cmd::CLEAR_CACHE => browser::clear_cache_and_reload(&self.core),
            cmd::ABOUT => win::open_url(WEBSITE),
            cmd::INSTALL => match installer::install() {
                Ok(true) => {
                    self.notify_info("Installed. Endfeather is restarting from the Start menu copy.");
                    if self.window.is_visible() {
                        self.save_placement();
                    }
                    return Flow::Quit;
                }
                Ok(false) => self.notify_info("Endfeather is in the Start menu."),
                Err(e) => self.notify(APP_NAME, &format!("Install failed. {e}"), BalloonIcon::Warning, None),
            },
            cmd::UNINSTALL => {
                updater::relaunch_after_exit(&installer::installed_exe(), "--uninstall");
                return Flow::Quit;
            }
            cmd::UPDATE => match self.pending_release.clone() {
                Some(r) => self.install_update(r),
                None => check_update(self.proxy.clone(), false),
            },
            cmd::RESTART => self.restart(),
            cmd::QUIT => {
                if self.window.is_visible() {
                    self.save_placement();
                }
                return Flow::Quit;
            }
            _ => return Flow::Continue,
        }
        if (cmd::REDUCE_MOTION..=cmd::CHANNEL_CANARY).contains(&c) || c == cmd::CHECK_FOR_UPDATES {
            self.settings.save();
        }
        self.refresh_menu();
        Flow::Continue
    }

    fn refresh_menu(&self) {
        let s = &self.settings;
        let ch = s.channel.as_str();
        let mut menu = vec![
            Entry::item(cmd::OPEN, format!("Open {APP_NAME}")),
            Entry::Separator,
            Entry::sub(
                "Endcord",
                vec![
                    Entry::check(cmd::LOAD_ENDCORD, "Load Endcord", endcord::enabled()),
                    Entry::item(cmd::UPDATE_ENDCORD, "Update Endcord now"),
                    Entry::item(cmd::ENDCORD_SITE, "Endcord website"),
                ],
            ),
            Entry::sub(
                "Settings",
                vec![
                    Entry::check(cmd::REDUCE_MOTION, "Reduce motion", s.reduce_motion),
                    Entry::check(cmd::BLOCK_TELEMETRY, "Block Discord telemetry", s.block_telemetry),
                    Entry::check(cmd::HIDE_QUESTS, "Hide Quests", s.hide_quests),
                    Entry::check(cmd::RICH_PRESENCE, "Show game activity (Rich Presence)", s.rich_presence),
                    Entry::check(cmd::DETECT_GAMES, "Detect games automatically", s.detect_games),
                    Entry::check(cmd::FLASH_ON_PING, "Flash taskbar on new pings", s.flash_on_ping),
                    Entry::check(cmd::CHECK_FOR_UPDATES, "Check for Endfeather updates", s.check_for_updates),
                    Entry::sub(
                        "Discord build",
                        vec![
                            Entry::check(cmd::CHANNEL_STABLE, "Stable", ch != "ptb" && ch != "canary"),
                            Entry::check(cmd::CHANNEL_PTB, "PTB (public test)", ch == "ptb"),
                            Entry::check(cmd::CHANNEL_CANARY, "Canary (alpha)", ch == "canary"),
                        ],
                    ),
                    Entry::check(cmd::SYSTEM_NOTIFICATIONS, "Use Windows notifications", s.system_notifications),
                    Entry::check(cmd::CLOSE_TO_TRAY, "Close button keeps Endfeather in the tray", s.close_to_tray),
                    Entry::check(cmd::DEV_TOOLS, "Developer tools (F12)", s.dev_tools),
                    Entry::Separator,
                    Entry::item(cmd::KEYS, "Keys (show/hide, mute, deafen, push to talk)…"),
                    Entry::item(cmd::EDIT_SETTINGS, "Edit settings file (proxy and more)â€¦"),
                    Entry::item(cmd::DATA_FOLDER, "Open data folder"),
                ],
            ),
            Entry::check(cmd::STARTUP, "Start with Windows (parked in tray)", win::startup_command().is_some()),
            Entry::item(cmd::CLEAR_CACHE, "Clear cache (stay signed in)"),
            Entry::Separator,
        ];
        if updater::can_self_update() && !installer::running_installed_copy() {
            menu.push(Entry::item(cmd::INSTALL, "Install to Start menu"));
        }
        if installer::running_installed_copy() {
            menu.push(Entry::item(cmd::UNINSTALL, "Uninstall…"));
        }
        menu.extend([
            Entry::item(
                cmd::UPDATE,
                match &self.pending_release {
                    Some(r) => format!("Install Endfeather {}", r.version()),
                    None => "Check for Endfeather updates".into(),
                },
            ),
            Entry::item(cmd::ABOUT, format!("About Endfeather {VERSION}")),
            Entry::Separator,
            Entry::item(cmd::RESTART, "Restart"),
            Entry::item(cmd::QUIT, "Quit"),
        ]);
        self.tray.set_menu(menu);
    }

    // ---- Endfeather updates ----

    fn update_checked(&mut self, result: Result<Option<updater::Release>, String>, quiet: bool) {
        match result {
            Ok(None) => {
                if !quiet {
                    self.notify_info(&format!("Endfeather {VERSION} is the latest version."));
                }
            }
            Ok(Some(r)) => {
                let text = format!("Endfeather {} is available. Click here to install it.", r.version());
                self.pending_release = Some(r.clone());
                self.refresh_menu();
                self.notify(APP_NAME, &text, BalloonIcon::Info, Some(BalloonAction::InstallUpdate(r)));
            }
            Err(e) => {
                log::error(format!("Update check: {e}"));
                if !quiet {
                    self.notify(APP_NAME, &format!("Couldn't check for updates. {e}"), BalloonIcon::Warning, None);
                }
            }
        }
    }

    fn install_update(&mut self, release: updater::Release) {
        if updater::is_scoop_install() {
            self.notify_info("Installed with Scoop: run \"scoop update endfeather\" to update.");
            return;
        }
        if !updater::can_self_update() {
            win::open_url(&release.page_url);
            return;
        }
        self.notify_info(&format!("Downloading Endfeather {}…", release.version()));
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(UserEvent::UpdateInstalled(updater::install(&release)));
        });
    }

    // ---- global keys ----

    /// Registers the keys from settings. `report` says which ones failed and why.
    fn setup_hotkeys(&mut self, report: bool) {
        self.hotkeys.clear();
        self.ptt = None;
        self.ptt_sent_down = false;
        let specs = [
            (KEY_SHOW_HIDE, "ShowHideHotkey", self.settings.show_hide_hotkey.clone()),
            (KEY_MUTE, "MuteHotkey", self.settings.mute_hotkey.clone()),
            (KEY_DEAFEN, "DeafenHotkey", self.settings.deafen_hotkey.clone()),
        ];
        let mut problems = Vec::new();
        for (id, setting, text) in specs {
            if text.trim().is_empty() {
                continue;
            }
            match Hotkey::parse(&text) {
                Some(key) if self.hotkeys.register(id, key) => {}
                Some(key) => problems.push(format!("{key} is taken by another app. Change {setting} in the settings file.")),
                None => problems.push(format!("{setting}: \"{text}\" isn't a key Endfeather knows.")),
            }
        }
        let ptt_text = self.settings.push_to_talk_key.clone();
        if let Some(key) = Hotkey::parse(&ptt_text) {
            let p = self.proxy.clone();
            self.ptt = KeyWatcher::start(key, move |pressed| {
                let _ = p.send_event(UserEvent::PushToTalk(pressed));
            });
            if self.ptt.is_none() {
                problems.push("Couldn't watch the push-to-talk key.".into());
            }
        } else if !ptt_text.trim().is_empty() {
            problems.push(format!("Push to talk: \"{ptt_text}\" isn't a key name Endfeather knows."));
        }
        if report && !problems.is_empty() {
            for p in &problems {
                log::error(p);
            }
            self.notify(APP_NAME, &problems.join("\n"), BalloonIcon::Warning, None);
        }
    }

    fn hotkey(&mut self, id: i32) {
        match id {
            KEY_SHOW_HIDE => {
                if self.window.is_visible() && win::foreground() == self.hwnd() {
                    self.park();
                } else {
                    self.show();
                }
            }
            // Discord's own shortcuts, replayed into the page so they work from anywhere.
            KEY_MUTE => self.send_discord_shortcut("Ctrl+Shift+M"),
            KEY_DEAFEN => self.send_discord_shortcut("Ctrl+Shift+D"),
            _ => {}
        }
    }

    fn send_discord_shortcut(&self, keys: &str) {
        if let Some(k) = Hotkey::parse(keys) {
            for down in [true, false] {
                browser::devtools(&self.core, "Input.dispatchKeyEvent", &k.key_event_json(down, true));
            }
        }
    }

    /// Discord's web app only hears push to talk while it has focus. When it doesn't,
    /// replay the key into the page. When Endfeather is focused the page gets the real
    /// key and this stays out of the way.
    fn push_to_talk(&mut self, pressed: bool) {
        let Some(key) = Hotkey::parse(&self.settings.push_to_talk_key) else { return };
        if pressed {
            if win::foreground() == self.hwnd() {
                return;
            }
            self.ptt_sent_down = true;
        } else {
            if !self.ptt_sent_down {
                return;
            }
            self.ptt_sent_down = false;
        }
        browser::devtools(&self.core, "Input.dispatchKeyEvent", &key.key_event_json(pressed, false));
    }

    fn open_keys(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        if let Some(k) = &self.keys_window {
            k.window.set_focus();
            return;
        }
        // Let the window hear Endfeather's own keys instead of triggering them.
        self.hotkeys.clear();
        self.ptt = None;
        self.keys_window = keys_window::open(target, &self.settings, self.proxy.clone(), UserEvent::Keys);
        log::info(if self.keys_window.is_some() { "Keys window opened" } else { "Keys window failed to open" });
        if self.keys_window.is_none() {
            self.setup_hotkeys(false);
        }
    }

    fn close_keys(&mut self, chosen: Option<keys_window::Chosen>) {
        if self.keys_window.take().is_none() {
            return;
        }
        log::info(if chosen.is_some() { "Keys window saved" } else { "Keys window closed" });
        if let Some(c) = chosen {
            self.settings.show_hide_hotkey = c.show_hide;
            self.settings.mute_hotkey = c.mute;
            self.settings.deafen_hotkey = c.deafen;
            self.settings.push_to_talk_key = c.push_to_talk;
            self.settings.save();
        }
        self.setup_hotkeys(true);
    }

    // ---- Rich Presence ----

    fn set_rich_presence(&mut self, on: bool) {
        if on && self.rpc.is_none() {
            self.rpc = Some(rpc::RpcBridge::start());
        } else if !on {
            self.games = None; // clears detected games while the bridge is still up
            self.rpc = None;
        }
        self.set_game_detection(on && self.settings.detect_games);
    }

    fn set_game_detection(&mut self, on: bool) {
        if on && self.games.is_none() {
            if let Some(r) = &self.rpc {
                self.games = Some(games::GameDetector::start(r.reporter()));
            }
        } else if !on {
            self.games = None;
        }
    }

    /// Turns Endcord's arRPC plugin on or off to match the setting, once Discord's
    /// modules have loaded. Does nothing when Endcord isn't loaded.
    fn sync_rpc_plugin(&self, reconnect: bool) {
        if !endcord::enabled() {
            return;
        }
        let want = self.settings.rich_presence;
        let script = format!(
            r#"(async () => {{
  const name = {name};
  for (let i = 0; i < 120 && !window.Endcord?.Webpack?.Common?.FluxDispatcher; i++)
    await new Promise(r => setTimeout(r, 500));
  const P = window.Endcord?.Plugins;
  if (!P?.plugins?.[name]) return;
  // isPluginEnabled is gated on other state; the stored setting is what counts.
  if (!!window.Endcord.Settings.plugins[name]?.enabled !== {want}) P.setPluginEnabled(name, {want});
  // Enabled but not running yet (Endcord defers some plugins): start it now.
  else if ({want} && !P.plugins[name].started) P.startPlugin(P.plugins[name]);
  // Already running but connected to a bridge that's gone: reconnect.
  else if ({want} && {reconnect}) {{ P.stopPlugin(P.plugins[name]); P.startPlugin(P.plugins[name]); }}
}})();"#,
            name = serde_json::to_string(rpc::PLUGIN_NAME).unwrap(),
        );
        browser::execute_script(&self.core, &script);
    }

    fn apply_hide_quests(&mut self) {
        if self.settings.hide_quests && self.hide_quests_script.is_none() {
            self.hide_quests_script = browser::add_startup_script(&self.core, browser::HIDE_QUESTS_SCRIPT);
            if self.hide_quests_script.is_none() {
                log::error("Couldn't add the Hide Quests script");
            }
        } else if !self.settings.hide_quests {
            if let Some(id) = self.hide_quests_script.take() {
                browser::remove_startup_script(&self.core, &id);
            }
        }
    }

    fn sync_endcord_and_reload(&self) {
        if let Err(e) = endcord::sync(&self.core) {
            log::error(format!("Endcord sync: {e}"));
        }
        let _ = self.webview.reload();
    }

    fn notify_info(&mut self, text: &str) {
        self.notify(APP_NAME, text, BalloonIcon::Info, None);
    }

    fn notify(&mut self, title: &str, text: &str, icon: BalloonIcon, action: Option<BalloonAction>) {
        self.balloon = action;
        self.tray.notify(title, text, icon);
    }

    // ---- unread badges ----

    /// Discord's title carries the ping count and keeps updating while parked, so the
    /// tray icon, taskbar overlay and tooltip mirror it.
    fn update_badges(&mut self, count: u32) {
        if count == self.badge_count {
            return;
        }
        let more = count > self.badge_count;
        self.badge_count = count;

        // Swap the shown icons before dropping (destroying) the old ones.
        let tray_icon = (count > 0).then(|| icons::Icon::from_image(&icons::tray_badge(&self.base_image, count))).flatten();
        self.tray.set_icon(tray_icon.as_ref().map_or(self.base_icon.0, |i| i.0));
        self.badge_icon = tray_icon;
        self.tray.set_tip(&if count == 0 {
            APP_NAME.to_string()
        } else {
            format!("{APP_NAME} â€” {count} ping{}", if count == 1 { "" } else { "s" })
        });

        let overlay = (count > 0).then(|| icons::Icon::from_image(&icons::overlay_badge(count))).flatten();
        win::set_overlay(self.hwnd(), overlay.as_ref().map(|i| i.0), &if count == 0 { String::new() } else { format!("{count} unread") });
        self.overlay_icon = overlay;

        if more && self.settings.flash_on_ping && self.window.is_visible() && win::foreground() != self.hwnd() {
            win::flash_taskbar(self.hwnd());
        }
    }

    // ---- window ----

    fn show(&mut self) {
        // WebView2 only draws again, and goes back to normal memory, once told it's shown.
        let _ = self.webview.set_visible(true);
        browser::set_memory_low(&self.core, false);
        self.window.set_visible(true);
        if self.window.is_minimized() {
            self.window.set_minimized(false);
        }
        if self.restore_max {
            self.window.set_maximized(true);
        }
        self.window.set_focus();
    }

    /// Hides to the tray. Discord keeps running, and Chromium trims its memory.
    fn park(&mut self) {
        self.save_placement();
        self.window.set_visible(false);
        // Hiding the window alone leaves WebView2 rendering and at full memory.
        let _ = self.webview.set_visible(false);
        browser::set_memory_low(&self.core, true);
    }

    fn save_placement(&self) {
        let w = &self.window;
        if w.is_minimized() || self.maximized {
            // Keep the last normal bounds; only record that it was maximized.
            if let Some(mut s) = WindowState::load() {
                s.maximized = self.maximized;
                s.save();
            }
            return;
        }
        let (Ok(p), z) = (w.outer_position(), w.outer_size()) else { return };
        WindowState { x: p.x, y: p.y, width: z.width, height: z.height, maximized: false }.save();
    }

    /// Starts a new copy once this one has exited, in the same state.
    fn restart(&mut self) {
        let parked = !self.window.is_visible();
        if !parked {
            self.save_placement();
        }
        if let Ok(exe) = std::env::current_exe() {
            updater::relaunch_after_exit(&exe, if parked { "--tray" } else { "" });
        }
        std::process::exit(0);
    }
}

/// --install, --uninstall [--quiet] [--purge] and --update, run without the window.
fn command_line(has: &dyn Fn(&str) -> bool) {
    let lock = instance::try_lock();
    let others = lock.is_none();
    if has("--uninstall") {
        installer::uninstall(others, has("--quiet"), has("--purge"));
    } else if has("--install") {
        const TITLE: &str = "Install Endfeather";
        if others {
            win::info_box(TITLE, "Quit Endfeather from its tray icon first, then install again.");
        } else if !updater::can_self_update() {
            win::info_box(TITLE, "Only the release exe can be installed.");
        } else {
            match installer::install() {
                Ok(true) => {}
                Ok(false) => {
                    let _ = std::process::Command::new(installer::installed_exe()).spawn();
                }
                Err(e) => win::warning_box(TITLE, &format!("Install failed. {e}")),
            }
        }
    } else if has("--update") {
        const TITLE: &str = "Update Endfeather";
        if others {
            win::info_box(TITLE, "Endfeather is running. Use Check for Endfeather updates in its tray menu instead.");
            return;
        }
        match updater::check() {
            Ok(None) => win::info_box(TITLE, &format!("Endfeather {VERSION} is the latest version.")),
            Ok(Some(r)) if !updater::can_self_update() => win::open_url(&r.page_url),
            Ok(Some(r)) => match updater::install(&r) {
                Ok(exe) => {
                    drop(lock);
                    updater::relaunch_after_exit(&exe, "");
                }
                Err(e) => win::warning_box(TITLE, &format!("Update failed. {e}")),
            },
            Err(e) => win::warning_box(TITLE, &format!("Update failed. {e}")),
        }
    }
}

fn check_update(proxy: EventLoopProxy<UserEvent>, quiet: bool) {
    std::thread::spawn(move || {
        let _ = proxy.send_event(UserEvent::UpdateChecked { result: updater::check(), quiet });
    });
}

fn build_webview(
    window: &Window,
    context: &mut WebContext,
    settings: &Settings,
    proxy: EventLoopProxy<UserEvent>,
) -> wry::Result<WebView> {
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
        .with_devtools(true) // switched per setting after start, so the toggle needs no restart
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
                win::open_url(&url); // a posted link
                NewWindowResponse::Deny
            }
        })
        .build(window)
}

fn check_endcord(proxy: EventLoopProxy<UserEvent>, manual: bool) {
    std::thread::spawn(move || {
        let result = endcord::update();
        let _ = proxy.send_event(UserEvent::EndcordChecked { result, manual });
    });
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
