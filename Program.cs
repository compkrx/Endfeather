using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace Endfeather;

// Endfeather. A Discord client for Windows over the shared WebView2 runtime
// already on the machine, with the Endcord client mod (https://endcord.com)
// loaded as a browser extension. No bundled Chromium. Based on Feathercord.
static class Program
{
    // Single instance: the mutex marks that one is running, the event tells it to
    // show itself. Both session-local.
    const string MutexName = @"Local\Endfeather_SingleInstance";
    public const string ShowEventName = @"Local\Endfeather_Show";

    [STAThread]
    static void Main(string[] args)
    {
        bool HasArg(string a) => args.Any(x => string.Equals(x, a, StringComparison.OrdinalIgnoreCase));

        using var instanceLock = new Mutex(initiallyOwned: true, MutexName, out bool isFirstInstance);

        if (HasArg("--uninstall"))
        {
            Application.EnableVisualStyles();
            Installer.Uninstall(otherInstanceRunning: !isFirstInstance, quiet: HasArg("--quiet"), purge: HasArg("--purge"));
            return;
        }

        // --install: copy to %LocalAppData%\Programs, add the Start menu entry, start it.
        if (HasArg("--install"))
        {
            Application.EnableVisualStyles();
            if (!isFirstInstance)
                MessageBox.Show("Quit Endfeather from its tray icon first, then install again.", "Install Endfeather");
            else if (!AppUpdater.CanSelfUpdate)
                MessageBox.Show("Only the single-file release exe can be installed.", "Install Endfeather");
            else
            {
                try { if (!Installer.Install()) Process.Start(Installer.InstalledExe); }
                catch (Exception ex) { MessageBox.Show($"Install failed. {ex.Message}", "Install Endfeather"); }
            }
            return;
        }

        // --update: install the latest release, if newer, then start it. Handy for scripts.
        if (HasArg("--update"))
        {
            Application.EnableVisualStyles();
            RunCommandLineUpdate(otherInstanceRunning: !isFirstInstance);
            return;
        }

        if (!isFirstInstance)
        {
            // Already running, probably parked in the tray. Signal it and exit rather than
            // starting a second process against the same profile.
            try
            {
                using var show = EventWaitHandle.OpenExisting(ShowEventName);
                show.Set();
            }
            catch { /* race: first instance just exited; nothing to wake */ }
            return;
        }

        AppUpdater.CleanUpOldExe();
        Installer.RefreshVersion();

        // Log anything unexpected instead of dying with a crash dialog.
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);
        Application.ThreadException += (_, e) => Log.Error("UI thread", e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, e) =>
            Log.Error("Unhandled", e.ExceptionObject as Exception ?? new Exception(e.ExceptionObject?.ToString()));
        TaskScheduler.UnobservedTaskException += (_, e) => { Log.Error("Background task", e.Exception); e.SetObserved(); };
        Log.Info($"Starting ({string.Join(' ', args)})");

        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        // --tray starts parked. Used by the Start with Windows entry so a boot launch
        // loads Discord without opening a window.
        Application.Run(new MainForm(HasArg("--tray")));
    }

    static void RunCommandLineUpdate(bool otherInstanceRunning)
    {
        const string title = "Update Endfeather";
        if (otherInstanceRunning)
        {
            MessageBox.Show("Endfeather is running. Use Check for Endfeather updates in its tray menu instead.",
                title, MessageBoxButtons.OK, MessageBoxIcon.Information);
            return;
        }
        try
        {
            var release = AppUpdater.CheckAsync().GetAwaiter().GetResult();
            if (release == null)
            {
                MessageBox.Show($"Endfeather {AppUpdater.CurrentVersionText} is the latest version.",
                    title, MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            if (!AppUpdater.CanSelfUpdate)
            {
                AppUpdater.OpenReleasesPage(release.PageUrl);
                return;
            }
            AppUpdater.InstallAndRestartAsync(release, startInTray: false).GetAwaiter().GetResult();
        }
        catch (Exception ex)
        {
            MessageBox.Show($"Update failed. {ex.Message}", title, MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }
    }
}

class MainForm : Form
{
    public const string AppName = "Endfeather";
    public const string Website = "https://upwrapss.github.io/Endfeather/";
    // Global hotkeys. Windows ties them to a window handle, and WinForms recreates the
    // handle when ShowInTaskbar changes, so they are re-registered on every new handle.
    readonly List<(string Setting, Hotkey Key, Action Action)> _hotkeySpecs = new();
    readonly Dictionary<int, Action> _hotkeys = new();

    // Answered locally with an empty 204 while BlockTelemetry is on.
    static readonly string[] BlockPatterns =
    {
        "*/api/*/science*",            // behavioural analytics firehose
        "*/api/*/metrics*",            // client perf-metrics reporting
        "*sentry*",                    // crash / error telemetry
        "*/api/*/outbound-promotions*",// Nitro / boost upsell promos
        "*/api/*/users/@me/contacts*", // contact-list upload ("find your friends")
        "*friend-finder*",             // contact-sync friend finder
        "*friend-suggestions*",        // suggested-friends feed
    };

    // Injected at document-create, before page scripts, while HideQuests is on.
    // Targets aria-label rather than hashed class names, so a redesign could break it.
    const string HideQuestsScript = @"
(function () {
  const css = `[aria-label*=""Quest"" i] { display: none !important; }`;
  const style = document.createElement('style');
  style.textContent = css;
  (document.head || document.documentElement).appendChild(style);
})();";

    // Persistent profile. Login survives restarts. Endcord's unpacked copy lives here too.
    public static readonly string DataDir = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), AppName);

    readonly Settings _settings = Settings.Load();
    readonly WebView2 _web = new() { Dock = DockStyle.Fill };
    readonly Task<CoreWebView2Environment> _envTask;
    readonly EventWaitHandle _showEvent;
    CoreWebView2Environment? _env;
    NotifyIcon? _tray;
    ToolStripMenuItem? _updateItem;
    RegisteredWaitHandle? _showWait;
    string? _hideQuestsScriptId;
    Native.KeyWatcher? _ptt;
    RpcBridge? _rpc;
    GameDetector? _games;
    bool _pttSentDown;
    AppUpdater.Release? _pendingRelease;
    bool _reallyClose;
    readonly bool _startInTray;

    public MainForm(bool startInTray)
    {
        _startInTray = startInTray;
        // Start the WebView2 environment here so it warms up while WinForms builds the
        // window, rather than after the form has loaded.
        _envTask = CreateEnvironmentAsync(_settings);

        // Second launches signal this instead of starting a process.
        _showEvent = new EventWaitHandle(false, EventResetMode.AutoReset, Program.ShowEventName);

        Text = AppName;
        Icon = MakeAppIcon();
        MinimumSize = new Size(560, 480);
        BackColor = Color.FromArgb(49, 51, 56); // Discord-ish grey so startup isn't a white flash
        StartPosition = FormStartPosition.Manual;
        (var bounds, _restoreMaximized) = LoadBounds();
        Bounds = bounds;
        if (!_startInTray && _restoreMaximized) WindowState = FormWindowState.Maximized;
        // Remember how the window was last shown, so un-parking brings it back that way.
        Resize += (_, _) =>
        {
            if (WindowState != FormWindowState.Minimized) _restoreMaximized = WindowState == FormWindowState.Maximized;
        };
        if (_startInTray)
        {
            // Boot launch: minimized and off the taskbar so WebView2 initialises with a live
            // window handle. InitAsync hides the form once the browser is up.
            ShowInTaskbar = false;
            WindowState = FormWindowState.Minimized;
        }
        Controls.Add(_web);
        SetupTray();
        Load += async (_, _) => await InitAsync();
        Shown += (_, _) => AnnounceUpdate();
        FormClosing += OnFormClosing;
    }

    static Task<CoreWebView2Environment> CreateEnvironmentAsync(Settings settings)
    {
        // autoplay: ringtones and notification sounds play before the window is focused.
        // disk-cache-size: cap the HTTP cache at 100 MB so the profile self-evicts
        // instead of growing without bound. Cookies and IndexedDB are untouched.
        const long cacheCapBytes = 100L * 1024 * 1024;
        var browserArgs = string.Join(" ",
            "--autoplay-policy=no-user-gesture-required",
            $"--disk-cache-size={cacheCapBytes}");
        if (Settings.IsSafeProxy(settings.Proxy)) browserArgs += $" --proxy-server={settings.Proxy}";
        if (!settings.HardwareAcceleration) browserArgs += " --disable-gpu";
        // WebView2 drops this variable when the app passes its own arguments, so append
        // it: lets you add flags such as --remote-debugging-port=NNNN for debugging.
        var extra = Environment.GetEnvironmentVariable("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
        if (!string.IsNullOrWhiteSpace(extra)) browserArgs += " " + extra;
        // Extensions must be allowed when the environment is created; Endcord is one.
        var opts = new CoreWebView2EnvironmentOptions(browserArgs) { AreBrowserExtensionsEnabled = true };
        return CoreWebView2Environment.CreateAsync(null, DataDir, opts);
    }

    // Closing parks in the tray instead of quitting, so the page stays warm and
    // pings still arrive. Quit from the tray menu to free the renderer.
    void OnFormClosing(object? sender, FormClosingEventArgs e)
    {
        if (!_reallyClose && e.CloseReason == CloseReason.UserClosing && _settings.CloseToTray)
        {
            e.Cancel = true;
            Park();
            return;
        }
        SaveBounds();
        foreach (var id in _hotkeys.Keys) Native.UnregisterHotkey(Handle, id);
        _ptt?.Dispose();
        _games?.Dispose();
        _rpc?.Dispose();
        _showWait?.Unregister(null);
        _showEvent.Dispose();
        _tray?.Dispose();
    }

    void Park()
    {
        SaveBounds();
        // Hiding recreates the window handle, which can report a Normal resize; keep the real state.
        var max = _restoreMaximized;
        Hide();
        ShowInTaskbar = false;
        _restoreMaximized = max;
        // Parked: trim Chromium's heaps. The page and gateway socket stay alive.
        if (_web.CoreWebView2 is { } core)
            core.MemoryUsageTargetLevel = CoreWebView2MemoryUsageTargetLevel.Low;
    }

    bool _restoreMaximized;

    void Quit() { _reallyClose = true; Close(); }

    void RestoreFromTray()
    {
        if (_web.CoreWebView2 is { } core)
            core.MemoryUsageTargetLevel = CoreWebView2MemoryUsageTargetLevel.Normal;
        var max = _restoreMaximized;
        Show();
        ShowInTaskbar = true;
        // The handle was rebuilt while parked and comes back Normal, so put maximized back.
        if (max) WindowState = FormWindowState.Maximized;
        else if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
        _restoreMaximized = max;
        Activate();
        BringToFront();
    }

    // After an update (by the app itself, Scoop or a manual download), say so once,
    // and link to what changed. Silent on a first install.
    void AnnounceUpdate()
    {
        var file = Path.Combine(DataDir, "last-version.txt");
        var now = AppUpdater.CurrentVersionText;
        string? before = null;
        try { if (File.Exists(file)) before = File.ReadAllText(file).Trim(); } catch { }
        try { Directory.CreateDirectory(DataDir); File.WriteAllText(file, now); } catch { }
        if (Util.ParseVersion(before) is not { } was || !Util.IsNewer(now, was)) return;
        Log.Info($"Updated from {before} to {now}");
        Notify($"Updated from {before} to {now}. Click to see what's new.", ToolTipIcon.Info,
            onClick: () => OpenUrl($"https://github.com/{AppUpdater.Repo}/releases/tag/v{now}"));
    }

    // ---- tray menu ----

    void SetupTray()
    {
        var menu = new ContextMenuStrip();
        menu.Items.Add($"Open {AppName}", null, (_, _) => RestoreFromTray());
        menu.Items.Add(new ToolStripSeparator());

        // Endcord
        var endcord = new ToolStripMenuItem("Endcord");
        var loadEndcord = new ToolStripMenuItem("Load Endcord") { Checked = Endcord.Enabled, CheckOnClick = true };
        loadEndcord.CheckedChanged += async (_, _) => await SetEndcordEnabledAsync(loadEndcord.Checked);
        endcord.DropDownItems.Add(loadEndcord);
        endcord.DropDownItems.Add("Update Endcord now", null, async (_, _) => await UpdateEndcordNowAsync());
        endcord.DropDownItems.Add("Endcord website", null, (_, _) => OpenUrl("https://endcord.com"));
        menu.Items.Add(endcord);

        // Settings
        var settings = new ToolStripMenuItem("Settings");
        settings.DropDownItems.Add(Toggle("Reduce motion", _settings.ReduceMotion, async on =>
        {
            _settings.ReduceMotion = on;
            if (_web.CoreWebView2 is { } c) await ApplyReducedMotion(c, on);
        }));
        settings.DropDownItems.Add(Toggle("Block Discord telemetry", _settings.BlockTelemetry, on =>
        {
            _settings.BlockTelemetry = on; // read per request, takes effect at once
            return Task.CompletedTask;
        }));
        settings.DropDownItems.Add(Toggle("Hide Quests", _settings.HideQuests, async on =>
        {
            _settings.HideQuests = on;
            if (_web.CoreWebView2 is { } c) { await ApplyHideQuests(c); c.Reload(); }
        }));
        settings.DropDownItems.Add(Toggle("Show game activity (Rich Presence)", _settings.RichPresence, async on =>
        {
            _settings.RichPresence = on;
            SetRichPresenceBridge(on);
            // A fresh bridge needs the plugin to reconnect.
            if (_web.CoreWebView2 is { } c) await SyncRichPresencePlugin(c, reconnect: on);
        }));
        settings.DropDownItems.Add(Toggle("Detect games automatically", _settings.DetectGames, on =>
        {
            _settings.DetectGames = on;
            SetGameDetection(on && _settings.RichPresence);
            return Task.CompletedTask;
        }));
        settings.DropDownItems.Add(Toggle("Flash taskbar on new pings", _settings.FlashOnPing, on =>
        {
            _settings.FlashOnPing = on;
            return Task.CompletedTask;
        }));
        settings.DropDownItems.Add(Toggle("Check for Endfeather updates", _settings.CheckForUpdates, on =>
        {
            _settings.CheckForUpdates = on;
            return Task.CompletedTask;
        }));

        var channel = new ToolStripMenuItem("Discord build");
        foreach (var (id, label) in new[] { ("stable", "Stable"), ("ptb", "PTB (public test)"), ("canary", "Canary (alpha)") })
        {
            var item = new ToolStripMenuItem(label) { Checked = _settings.Channel == id, Tag = id };
            item.Click += (_, _) =>
            {
                foreach (ToolStripMenuItem other in channel.DropDownItems) other.Checked = other == item;
                _settings.Channel = id;
                _settings.Save();
                _web.CoreWebView2?.Navigate(_settings.StartUrl);
            };
            channel.DropDownItems.Add(item);
        }
        settings.DropDownItems.Add(channel);
        settings.DropDownItems.Add(Toggle("Use Windows notifications", _settings.SystemNotifications, on =>
        {
            _settings.SystemNotifications = on;
            return Task.CompletedTask;
        }));
        settings.DropDownItems.Add(Toggle("Close button keeps Endfeather in the tray", _settings.CloseToTray, on =>
        {
            _settings.CloseToTray = on;
            return Task.CompletedTask;
        }));
        settings.DropDownItems.Add(Toggle("Developer tools (F12)", _settings.DevTools, on =>
        {
            _settings.DevTools = on;
            if (_web.CoreWebView2 is { } c) ApplyDevTools(c);
            return Task.CompletedTask;
        }));
        settings.DropDownItems.Add(new ToolStripSeparator());
        settings.DropDownItems.Add("Keys (show/hide, mute, deafen, push to talk)…", null, (_, _) => EditKeys());
        settings.DropDownItems.Add("Edit settings file (proxy and more)…", null, (_, _) => EditSettingsFile());
        settings.DropDownItems.Add("Open data folder", null, (_, _) => OpenUrl(DataDir));
        menu.Items.Add(settings);

        var startup = new ToolStripMenuItem("Start with Windows (parked in tray)")
        {
            Checked = IsStartupEnabled(),
            CheckOnClick = true,
        };
        startup.CheckedChanged += (_, _) => SetStartup(startup.Checked);
        menu.Items.Add(startup);
        // HTTP and CacheStorage caches only. Cookies, localStorage and IndexedDB, where
        // the login lives, are left alone.
        menu.Items.Add("Clear cache (stay signed in)", null, async (_, _) => await ClearCacheAsync());
        menu.Items.Add(new ToolStripSeparator());

        if (AppUpdater.CanSelfUpdate && !Installer.RunningInstalledCopy)
            menu.Items.Add("Install to Start menu", null, (_, _) => InstallToStartMenu());
        if (Installer.RunningInstalledCopy)
            menu.Items.Add("Uninstall…", null, (_, _) =>
            {
                AppUpdater.RelaunchAfterExit(Installer.InstalledExe, "--uninstall");
                Quit();
            });
        _updateItem = new ToolStripMenuItem("Check for Endfeather updates", null, async (_, _) => await OnUpdateItemAsync());
        menu.Items.Add(_updateItem);
        menu.Items.Add($"About Endfeather {AppUpdater.CurrentVersionText}", null, (_, _) => OpenUrl(Website));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Restart", null, (_, _) => Restart());
        menu.Items.Add("Quit", null, (_, _) => Quit());

        _tray = new NotifyIcon { Icon = Icon, Text = AppName, Visible = true, ContextMenuStrip = menu };
        _tray.DoubleClick += (_, _) => RestoreFromTray();
        // Each balloon can carry its own click action (install an update, open a chat).
        _tray.BalloonTipClicked += (_, _) => { var a = _balloonClick; _balloonClick = null; a?.Invoke(); };
        // No BalloonTipClosed handling: Windows reports a toast closed when it moves to the
        // notification centre, where it can still be clicked. A newer balloon replaces it.
    }

    // A checkable item that saves settings after its handler runs.
    ToolStripMenuItem Toggle(string text, bool initial, Func<bool, Task> onChange)
    {
        var item = new ToolStripMenuItem(text) { Checked = initial, CheckOnClick = true };
        item.CheckedChanged += async (_, _) =>
        {
            try { await onChange(item.Checked); }
            catch (Exception ex) { Notify(ex.Message, ToolTipIcon.Warning); }
            _settings.Save();
        };
        return item;
    }

    bool _keysOpen;

    void EditKeys()
    {
        if (_keysOpen || _web.CoreWebView2 is not { } c) return;
        _keysOpen = true;
        // Let the dialog hear Endfeather's own keys instead of triggering them.
        ClearHotkeys();
        try
        {
            using var form = new KeysForm(_settings);
            if (form.ShowDialog() == DialogResult.OK)
            {
                _settings.ShowHideHotkey = form.ShowHide;
                _settings.MuteHotkey = form.Mute;
                _settings.DeafenHotkey = form.Deafen;
                _settings.PushToTalkKey = form.PushToTalk;
                _settings.Save();
            }
        }
        finally
        {
            _keysOpen = false;
            SetupHotkeys(c);
        }
    }

    void EditSettingsFile()
    {
        _settings.Save(); // make sure the file exists with every key
        try { Process.Start(new ProcessStartInfo("notepad.exe", $"\"{Settings.FilePath}\"") { UseShellExecute = true }); }
        catch { OpenUrl(Settings.FilePath); }
        Notify("Save the file, then choose Restart from the tray menu to apply it.", ToolTipIcon.Info);
    }

    void Restart()
    {
        if (Environment.ProcessPath is { } exe)
            AppUpdater.RelaunchAfterExit(exe, Visible ? "" : "--tray");
        Quit();
    }

    static void OpenUrl(string url)
    {
        try { Process.Start(new ProcessStartInfo(url) { UseShellExecute = true }); } catch { /* ignore */ }
    }

    // ---- startup ----

    async Task InitAsync()
    {
        // Started warming in the constructor, so this await is usually a no-op.
        _env = await _envTask;
        await _web.EnsureCoreWebView2Async(_env);

        // Listen for the signal a second launch sends.
        _showWait = ThreadPool.RegisterWaitForSingleObject(
            _showEvent,
            (_, _) => BeginInvoke(RestoreFromTray),
            null, Timeout.Infinite, executeOnlyOnce: false);

        var c = _web.CoreWebView2;
        ApplyDevTools(c);
        c.Settings.IsStatusBarEnabled = false;
        c.Settings.IsSwipeNavigationEnabled = false; // touchpad back-swipe would nuke the loaded app
        c.Profile.PreferredColorScheme = CoreWebView2PreferredColorScheme.Dark; // no white flash on transient pages

        // Telemetry, at the network layer. Filters stay registered; the handler checks
        // the setting so the tray toggle applies without a restart.
        foreach (var pat in BlockPatterns)
            c.AddWebResourceRequestedFilter(pat, CoreWebView2WebResourceContext.All);
        c.WebResourceRequested += (_, e) =>
        {
            if (_settings.BlockTelemetry)
                e.Response = _env!.CreateWebResourceResponse(null, 204, "No Content", "");
        };

        await ApplyHideQuests(c);

        // Endcord, registered before the first navigation so it is there from the start.
        await PrepareEndcordAsync(c);

        // Rich Presence: serve the game-side pipe before Discord loads, and keep
        // Endcord's plugin switched to match after every load.
        SetRichPresenceBridge(_settings.RichPresence);
        c.NavigationCompleted += async (_, e) => { if (e.IsSuccess) await SyncRichPresencePlugin(c); };

        // A renderer that dies or hangs gets reloaded. If the browser process exits the
        // CoreWebView2 is unrecoverable, so relaunch.
        c.ProcessFailed += (_, e) =>
        {
            switch (e.ProcessFailedKind)
            {
                case CoreWebView2ProcessFailedKind.RenderProcessExited:
                case CoreWebView2ProcessFailedKind.RenderProcessUnresponsive:
                    try { c.Reload(); } catch { /* browser may be going down too */ }
                    break;
                case CoreWebView2ProcessFailedKind.BrowserProcessExited:
                    Log.Info("WebView2 browser process exited");
                    if (CrashGuard.RecordAndCheck(Path.Combine(DataDir, "browser-crashes.txt"), DateTime.UtcNow))
                        Restart(); // comes back in the state it died in
                    else
                    {
                        // Keeps dying: relaunching again would just loop. Leave it to the user.
                        Notify("Discord's browser keeps crashing. Try turning off hardware acceleration in the settings file, then choose Restart.",
                            ToolTipIcon.Error);
                        RestoreFromTray();
                    }
                    break;
            }
        };

        c.PermissionRequested += GrantMediaPermissions;
        c.NewWindowRequested += OnNewWindow;
        c.NotificationReceived += OnNotification;
        c.DocumentTitleChanged += (_, _) =>
        {
            Text = string.IsNullOrWhiteSpace(c.DocumentTitle) ? AppName : $"{c.DocumentTitle} — {AppName}";
            UpdateBadges(c.DocumentTitle);
        };

        // Zoom (Ctrl + plus/minus/0) persists.
        _web.ZoomFactor = _settings.Zoom;
        _web.ZoomFactorChanged += (_, _) =>
        {
            _settings.Zoom = Math.Round(_web.ZoomFactor, 2);
            _settings.Save();
        };

        if (_settings.ReduceMotion) await ApplyReducedMotion(c, true);
        // Re-assert after navigation in case the emulated media resets.
        c.NavigationCompleted += async (_, _) => { if (_settings.ReduceMotion) await ApplyReducedMotion(c, true); };

        c.Navigate(_settings.StartUrl);

        SetupHotkeys(c);

        if (_startInTray)
        {
            Hide(); // browser is up, disappear into the tray
            // Discord has loaded and the socket is up, so trim the renderer as when parked.
            void OnFirstLoad(object? s, CoreWebView2NavigationCompletedEventArgs e)
            {
                c.NavigationCompleted -= OnFirstLoad;
                if (!Visible) c.MemoryUsageTargetLevel = CoreWebView2MemoryUsageTargetLevel.Low;
            }
            c.NavigationCompleted += OnFirstLoad;
        }

        if (_settings.CheckForUpdates && AppUpdater.DueForCheck)
            _ = CheckForAppUpdateAsync(quiet: true);
    }

    async Task ApplyHideQuests(CoreWebView2 c)
    {
        if (_settings.HideQuests && _hideQuestsScriptId == null)
            _hideQuestsScriptId = await c.AddScriptToExecuteOnDocumentCreatedAsync(HideQuestsScript);
        else if (!_settings.HideQuests && _hideQuestsScriptId != null)
        {
            c.RemoveScriptToExecuteOnDocumentCreated(_hideQuestsScriptId);
            _hideQuestsScriptId = null;
        }
    }

    void ApplyDevTools(CoreWebView2 c)
    {
        c.Settings.AreDevToolsEnabled = _settings.DevTools;
        // Discord has its own right-click menus; the browser one is only useful for Inspect.
        c.Settings.AreDefaultContextMenusEnabled = _settings.DevTools;
    }

    // ---- notifications ----

    // Shows Discord's notification from the tray icon, so clicking it can bring the
    // (possibly parked) window up. Discord then opens the chat, as in a browser.
    void OnNotification(object? sender, CoreWebView2NotificationReceivedEventArgs e)
    {
        if (!_settings.SystemNotifications) return; // WebView2 shows its own
        // Nothing to add while you're looking at it: Discord already shows the message.
        if (Visible && Native.GetForegroundWindow() == Handle) { e.Handled = true; return; }

        var n = e.Notification;
        e.Handled = true;
        var title = string.IsNullOrWhiteSpace(n.Title) ? AppName : n.Title;
        var body = string.IsNullOrWhiteSpace(n.Body) ? " " : n.Body;
        if (body.Length > 240) body = body[..237] + "…";
        Notify(body, ToolTipIcon.None, title: title,
            onClick: () =>
            {
                RestoreFromTray();
                try { n.ReportClicked(); } catch { /* page reloaded since */ }
            },
            onClosed: () => { try { n.ReportClosed(); } catch { } });
        try { n.ReportShown(); } catch { }
    }

    // Dark title bar to match Discord (Windows 10 20H1 and later).
    [DllImport("dwmapi.dll")]
    static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        if (_hotkeySpecs.Count > 0) RegisterHotkeysWithWindows(reportFailures: false);
        int dark = 1;
        try { DwmSetWindowAttribute(Handle, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, ref dark, sizeof(int)); }
        catch { /* older Windows: light title bar */ }
    }

    // ---- Rich Presence ----

    const string RpcPluginName = "WebRichPresence (arRPC)";

    void SetRichPresenceBridge(bool on)
    {
        if (on && _rpc == null)
        {
            _rpc = new RpcBridge();
            _rpc.Start();
        }
        else if (!on && _rpc != null)
        {
            _games?.Dispose();
            _games = null;
            _rpc.Dispose();
            _rpc = null;
        }
        SetGameDetection(on && _settings.DetectGames);
    }

    void SetGameDetection(bool on)
    {
        if (on && _games == null && _rpc != null)
        {
            var bridge = _rpc;
            _games = new GameDetector(bridge.Report);
            _games.Start();
        }
        else if (!on && _games != null)
        {
            _games.Dispose();
            _games = null;
        }
    }

    // Turns Endcord's arRPC plugin on or off to match the setting, once Discord's
    // modules have loaded. Does nothing when Endcord isn't loaded.
    async Task SyncRichPresencePlugin(CoreWebView2 c, bool reconnect = false)
    {
        if (!Endcord.Enabled) return;
        var want = _settings.RichPresence ? "true" : "false";
        var restart = reconnect ? "true" : "false";
        var script = $$"""
            (async () => {
              const name = {{JsonSerializer.Serialize(RpcPluginName)}};
              for (let i = 0; i < 120 && !window.Endcord?.Webpack?.Common?.FluxDispatcher; i++)
                await new Promise(r => setTimeout(r, 500));
              const P = window.Endcord?.Plugins;
              if (!P?.plugins?.[name]) return;
              // isPluginEnabled is gated on other state; the stored setting is what counts.
              if (!!window.Endcord.Settings.plugins[name]?.enabled !== {{want}}) P.setPluginEnabled(name, {{want}});
              // Enabled but not running yet (Endcord defers some plugins): start it now.
              else if ({{want}} && !P.plugins[name].started) P.startPlugin(P.plugins[name]);
              // Already running but connected to a bridge that's gone: reconnect.
              else if ({{want}} && {{restart}}) { P.stopPlugin(P.plugins[name]); P.startPlugin(P.plugins[name]); }
            })();
            """;
        try { await c.ExecuteScriptAsync(script); } catch { /* page navigating away */ }
    }

    // ---- hotkeys ----

    void ClearHotkeys()
    {
        if (IsHandleCreated)
            foreach (var id in _hotkeys.Keys) Native.UnregisterHotkey(Handle, id);
        _hotkeys.Clear();
        _hotkeySpecs.Clear();
        _ptt?.Dispose();
        _ptt = null;
        _pttSentDown = false;
    }

    // Safe to call again after the keys change: it starts from nothing each time.
    void SetupHotkeys(CoreWebView2 c)
    {
        ClearHotkeys();
        RegisterHotkey("ShowHideHotkey", _settings.ShowHideHotkey, () =>
        {
            if (Visible && Native.GetForegroundWindow() == Handle) Park();
            else RestoreFromTray();
        });
        // Discord's own shortcuts, replayed into the page so they work from anywhere.
        RegisterHotkey("MuteHotkey", _settings.MuteHotkey,
            () => SendDiscordShortcut(c, new Hotkey(Keys.M, Ctrl: true, Alt: false, Shift: true, Win: false)));
        RegisterHotkey("DeafenHotkey", _settings.DeafenHotkey,
            () => SendDiscordShortcut(c, new Hotkey(Keys.D, Ctrl: true, Alt: false, Shift: true, Win: false)));

        if (Hotkey.TryParse(_settings.PushToTalkKey, out var ptt))
        {
            _ptt = new Native.KeyWatcher(ptt, pressed => SendPushToTalk(c, ptt, pressed));
            if (!_ptt.IsActive) Notify("Couldn't watch the push-to-talk key.", ToolTipIcon.Warning);
        }
        else if (!string.IsNullOrWhiteSpace(_settings.PushToTalkKey))
            Notify($"Push to talk: \"{_settings.PushToTalkKey}\" isn't a key name Endfeather knows.", ToolTipIcon.Warning);
    }

    // Discord's web app only hears push-to-talk while it has focus. When it doesn't,
    // replay the key into the page through the DevTools protocol so it still works.
    // When Endfeather is focused the page gets the real key and this stays out of the way.
    void SendPushToTalk(CoreWebView2 c, Hotkey key, bool pressed)
    {
        if (pressed)
        {
            if (Native.GetForegroundWindow() == Handle) return;
            _pttSentDown = true;
        }
        else
        {
            if (!_pttSentDown) return;
            _pttSentDown = false;
        }

        var (domKey, code) = key.DomNames();
        int mods = (key.Alt ? 1 : 0) | (key.Ctrl ? 2 : 0) | (key.Win ? 4 : 0) | (key.Shift ? 8 : 0);
        var json = JsonSerializer.Serialize(new
        {
            type = pressed ? "rawKeyDown" : "keyUp",
            key = domKey,
            code,
            windowsVirtualKeyCode = (int)key.Key,
            nativeVirtualKeyCode = (int)key.Key,
            modifiers = mods,
        });
        _ = c.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent", json);
    }

    void RegisterHotkey(string settingName, string text, Action action)
    {
        if (string.IsNullOrWhiteSpace(text)) return;
        if (!Hotkey.TryParse(text, out var key))
        {
            Notify($"{settingName}: \"{text}\" isn't a key Endfeather knows.", ToolTipIcon.Warning);
            return;
        }
        _hotkeySpecs.Add((settingName, key, action));
        if (IsHandleCreated) RegisterHotkeysWithWindows(reportFailures: true);
    }

    void RegisterHotkeysWithWindows(bool reportFailures)
    {
        foreach (var id in _hotkeys.Keys) Native.UnregisterHotkey(Handle, id);
        _hotkeys.Clear();
        for (int i = 0; i < _hotkeySpecs.Count; i++)
        {
            var (setting, key, action) = _hotkeySpecs[i];
            int id = i + 1;
            if (Native.TryRegisterHotkey(Handle, id, key)) _hotkeys[id] = action;
            else if (reportFailures)
                Notify($"{key} is taken by another app. Change {setting} in the settings file.", ToolTipIcon.Warning);
        }
    }

    // Presses and releases a key combination inside Discord's page.
    static void SendDiscordShortcut(CoreWebView2 c, Hotkey key)
    {
        var (domKey, code) = key.DomNames();
        int mods = (key.Alt ? 1 : 0) | (key.Ctrl ? 2 : 0) | (key.Win ? 4 : 0) | (key.Shift ? 8 : 0);
        foreach (var type in new[] { "rawKeyDown", "keyUp" })
        {
            var json = JsonSerializer.Serialize(new
            {
                type,
                key = key.Shift ? domKey.ToUpperInvariant() : domKey,
                code,
                windowsVirtualKeyCode = (int)key.Key,
                nativeVirtualKeyCode = (int)key.Key,
                modifiers = mods,
            });
            _ = c.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent", json);
        }
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == Native.WM_HOTKEY && _hotkeys.TryGetValue((int)m.WParam, out var action))
        {
            action();
            return;
        }
        base.WndProc(ref m);
    }

    // ---- Endfeather updates ----

    async Task CheckForAppUpdateAsync(bool quiet)
    {
        try
        {
            var release = await AppUpdater.CheckAsync();
            if (release == null)
            {
                if (!quiet) Notify($"Endfeather {AppUpdater.CurrentVersionText} is the latest version.", ToolTipIcon.Info);
                return;
            }
            _pendingRelease = release;
            if (_updateItem != null) _updateItem.Text = $"Install Endfeather {release.Tag.TrimStart('v')}";
            Notify($"Endfeather {release.Tag.TrimStart('v')} is available. Click here to install it.", ToolTipIcon.Info,
                onClick: () => _ = InstallUpdateAsync(release));
        }
        catch (Exception ex)
        {
            if (!quiet) Notify($"Couldn't check for updates. {ex.Message}", ToolTipIcon.Warning);
        }
    }

    async Task OnUpdateItemAsync()
    {
        if (_pendingRelease != null) await InstallUpdateAsync(_pendingRelease);
        else await CheckForAppUpdateAsync(quiet: false);
    }

    async Task InstallUpdateAsync(AppUpdater.Release release)
    {
        if (AppUpdater.IsScoopInstall)
        {
            Notify("Installed with Scoop: run \"scoop update endfeather\" to update.", ToolTipIcon.Info);
            return;
        }
        if (!AppUpdater.CanSelfUpdate)
        {
            AppUpdater.OpenReleasesPage(release.PageUrl);
            return;
        }
        try
        {
            Notify($"Downloading Endfeather {release.Tag.TrimStart('v')}…", ToolTipIcon.Info);
            await AppUpdater.InstallAndRestartAsync(release, startInTray: !Visible);
            Quit();
        }
        catch (Exception ex)
        {
            Notify($"Update failed. {ex.Message}", ToolTipIcon.Warning);
        }
    }

    void InstallToStartMenu()
    {
        try
        {
            if (Installer.Install())
            {
                Notify("Installed. Endfeather is restarting from the Start menu copy.", ToolTipIcon.Info);
                Quit();
            }
        }
        catch (Exception ex) { Notify($"Install failed. {ex.Message}", ToolTipIcon.Warning); }
    }

    // ---- Endcord ----

    // First run downloads Endcord before Discord loads, so it is there on first sight.
    // After that the cached copy loads at once and a daily check in the background
    // stages any newer release for the next launch.
    async Task PrepareEndcordAsync(CoreWebView2 c)
    {
        if (Endcord.Enabled && Endcord.CurrentTag == null)
        {
            Text = $"{AppName} — downloading Endcord…";
            try
            {
                using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(45));
                await Endcord.UpdateAsync(cts.Token);
            }
            catch (Exception ex)
            {
                Notify($"Couldn't download Endcord, loading plain Discord. {ex.Message}", ToolTipIcon.Warning);
            }
            Text = AppName;
        }

        try { await Endcord.SyncAsync(c.Profile); }
        catch (Exception ex) { Notify($"Couldn't load Endcord. {ex.Message}", ToolTipIcon.Warning); }

        if (Endcord.Enabled && Endcord.DueForCheck)
        {
            // Fire and forget: staged on disk, picked up by SyncAsync on the next launch.
            _ = Task.Run(async () => { try { await Endcord.UpdateAsync(); } catch { /* try again tomorrow */ } });
        }
    }

    async Task SetEndcordEnabledAsync(bool on)
    {
        Endcord.Enabled = on;
        if (_web.CoreWebView2 is not { } c) return;
        try
        {
            if (on && Endcord.CurrentTag == null) await Endcord.UpdateAsync();
            await Endcord.SyncAsync(c.Profile);
            c.Reload();
        }
        catch (Exception ex) { Notify($"Couldn't switch Endcord. {ex.Message}", ToolTipIcon.Warning); }
    }

    async Task UpdateEndcordNowAsync()
    {
        if (_web.CoreWebView2 is not { } c) return;
        try
        {
            var tag = await Endcord.UpdateAsync();
            if (tag == null && Endcord.CurrentTag is { } current)
            {
                Notify($"Endcord {current} is the latest version.", ToolTipIcon.Info);
                // A newer copy may have been staged in the background already; register it.
                await Endcord.SyncAsync(c.Profile);
                return;
            }
            await Endcord.SyncAsync(c.Profile);
            c.Reload();
            Notify($"Endcord updated to {tag}.", ToolTipIcon.Info);
        }
        catch (Exception ex) { Notify($"Endcord update failed. {ex.Message}", ToolTipIcon.Warning); }
    }

    Action? _balloonClick, _balloonClosed;

    void Notify(string message, ToolTipIcon icon, Action? onClick = null, string? title = null, Action? onClosed = null)
    {
        if (icon == ToolTipIcon.Warning) Log.Info("Warning shown: " + message);
        if (_tray == null) return;
        _balloonClosed?.Invoke(); // the previous balloon is being replaced
        _balloonClick = onClick;
        _balloonClosed = onClosed;
        _tray.ShowBalloonTip(5000, title ?? AppName, message, icon);
    }

    // ---- permissions and pop-outs ----

    // Granted up front so no permission prompt appears.
    static void GrantMediaPermissions(object? sender, CoreWebView2PermissionRequestedEventArgs e)
    {
        switch (e.PermissionKind)
        {
            case CoreWebView2PermissionKind.Microphone:
            case CoreWebView2PermissionKind.Camera:
            case CoreWebView2PermissionKind.Notifications:
            case CoreWebView2PermissionKind.ClipboardRead:
                e.State = CoreWebView2PermissionState.Allow;
                break;
        }
    }

    void OnNewWindow(object? sender, CoreWebView2NewWindowRequestedEventArgs e)
    {
        var uri = e.Uri ?? "";
        bool internalPopout = uri.StartsWith("about:") || IsDiscordHost(uri);

        if (!internalPopout)
        {
            // A posted link. Open it in the real browser.
            e.Handled = true;
            OpenUrl(uri);
            return;
        }

        // A Discord pop-out. Small in-app window, same session.
        var deferral = e.GetDeferral();
        var popup = new PopupForm(_env!, completed =>
        {
            e.NewWindow = completed; // WebView2 navigates this for us
            deferral.Complete();
        });
        popup.Show();
    }

    public static bool IsDiscordHost(string uri)
    {
        if (!Uri.TryCreate(uri, UriKind.Absolute, out var u)) return false;
        var h = u.Host;
        return h == "discord.com" || h.EndsWith(".discord.com")
            || h == "discordapp.com" || h.EndsWith(".discordapp.com");
    }

    // ---- unread badges + cache clearing ----

    Icon? _badgeIcon, _overlayIcon;
    int _badgeCount;

    // Discord's page title carries the ping count, "(3) Discord | ...", and keeps
    // updating while parked, so the badges mirror the title.
    void UpdateBadges(string? title)
    {
        int count = PingCount(title);
        if (_tray == null || count == _badgeCount) return;
        bool more = count > _badgeCount;
        _badgeCount = count;

        var oldTray = _badgeIcon;
        _badgeIcon = count == 0 ? null : MakeBadgeIcon(Icon!, count);
        _tray.Icon = _badgeIcon ?? Icon;
        _tray.Text = count == 0 ? AppName : $"{AppName} — {count} ping{(count == 1 ? "" : "s")}";
        oldTray?.Dispose();

        var oldOverlay = _overlayIcon;
        _overlayIcon = count == 0 ? null : MakeOverlayIcon(count);
        Native.SetOverlay(Handle, _overlayIcon, count == 0 ? null : $"{count} unread");
        oldOverlay?.Dispose();

        if (more && _settings.FlashOnPing && Visible && Native.GetForegroundWindow() != Handle)
            Native.FlashTaskbar(Handle);
    }

    public static int PingCount(string? title)
    {
        var m = Regex.Match(title ?? "", @"^\((\d+)\)");
        return m.Success && int.TryParse(m.Groups[1].Value, out var n) ? n : 0;
    }

    async Task ClearCacheAsync()
    {
        if (_web.CoreWebView2 is not { } c) return;
        await c.Profile.ClearBrowsingDataAsync(
            CoreWebView2BrowsingDataKinds.DiskCache | CoreWebView2BrowsingDataKinds.CacheStorage);
        c.Reload();
    }

    [DllImport("user32.dll")]
    static extern bool DestroyIcon(IntPtr handle);

    static Icon MakeBadgeIcon(Icon baseIcon, int count)
    {
        using var bmp = new Bitmap(32, 32);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
            g.DrawIcon(baseIcon, new Rectangle(0, 0, 32, 32));
            DrawCount(g, new Rectangle(13, 13, 19, 19), count, count > 9 ? 10f : 13f);
        }
        return IconFromBitmap(bmp);
    }

    // The taskbar draws overlays at 16x16 in the button's corner.
    static Icon MakeOverlayIcon(int count)
    {
        using var bmp = new Bitmap(16, 16);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
            DrawCount(g, new Rectangle(0, 0, 16, 16), count, count > 9 ? 8f : 10.5f);
        }
        return IconFromBitmap(bmp);
    }

    static void DrawCount(Graphics g, Rectangle r, int count, float fontPx)
    {
        using var red = new SolidBrush(Color.FromArgb(237, 66, 69)); // ping red
        g.FillEllipse(red, r);
        var label = count > 9 ? "9+" : count.ToString();
        using var f = new Font("Segoe UI", fontPx, FontStyle.Bold, GraphicsUnit.Pixel);
        using var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center };
        g.DrawString(label, f, Brushes.White, new RectangleF(r.X, r.Y, r.Width, r.Height), sf);
    }

    // GetHicon leaks a GDI handle unless destroyed. Clone gives an independent Icon
    // so the handle can be freed immediately; the badges redraw often.
    static Icon IconFromBitmap(Bitmap bmp)
    {
        IntPtr h = bmp.GetHicon();
        try { using var tmp = Icon.FromHandle(h); return (Icon)tmp.Clone(); }
        finally { DestroyIcon(h); }
    }

    // ---- start with Windows (HKCU Run key, per-user, no admin) ----
    const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";

    static bool IsStartupEnabled()
    {
        try
        {
            using var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKeyPath);
            return k?.GetValue(AppName) != null;
        }
        catch { return false; }
    }

    static void SetStartup(bool on)
    {
        try
        {
            using var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(RunKeyPath);
            if (on) k.SetValue(AppName, $"\"{Application.ExecutablePath}\" --tray");
            else k.DeleteValue(AppName, throwOnMissingValue: false);
        }
        catch { /* registry write denied, the toggle will not stick */ }
    }

    // ---- window bounds persistence ----

    // window.txt: "x,y,width,height" plus ",max" when it was maximized.
    static (Rectangle Bounds, bool Maximized) LoadBounds()
    {
        try
        {
            var p = Path.Combine(DataDir, "window.txt");
            if (File.Exists(p))
            {
                var s = File.ReadAllText(p).Trim().Split(',');
                var r = new Rectangle(int.Parse(s[0]), int.Parse(s[1]), int.Parse(s[2]), int.Parse(s[3]));
                if (IsOnScreen(r)) return (r, s.Length > 4 && s[4] == "max");
            }
        }
        catch { /* fall through to default */ }

        const int w = 1100, h = 720;
        var wa = Screen.PrimaryScreen!.WorkingArea;
        return (new Rectangle(wa.X + (wa.Width - w) / 2, wa.Y + (wa.Height - h) / 2, w, h), false);
    }

    static bool IsOnScreen(Rectangle r)
    {
        foreach (var sc in Screen.AllScreens)
            if (sc.WorkingArea.IntersectsWith(r)) return true;
        return false;
    }

    void SaveBounds()
    {
        try
        {
            var b = WindowState == FormWindowState.Normal ? Bounds : RestoreBounds;
            if (b.Width <= 0 || b.Height <= 0) return;
            Directory.CreateDirectory(DataDir);
            var max = WindowState == FormWindowState.Maximized
                      || (WindowState == FormWindowState.Minimized && _restoreMaximized) || (!Visible && _restoreMaximized);
            File.WriteAllText(Path.Combine(DataDir, "window.txt"),
                $"{b.X},{b.Y},{b.Width},{b.Height}" + (max ? ",max" : ""));
        }
        catch { /* not worth crashing over */ }
    }

    // ---- reduced-motion + app icon ----

    static async Task ApplyReducedMotion(CoreWebView2 c, bool on)
    {
        try
        {
            await c.CallDevToolsProtocolMethodAsync(
                "Emulation.setEmulatedMedia",
                on ? "{\"features\":[{\"name\":\"prefers-reduced-motion\",\"value\":\"reduce\"}]}"
                   : "{\"features\":[]}");
        }
        catch { /* non-fatal: just means animations stay as they were */ }
    }

    static Icon MakeAppIcon()
    {
        // Prefer the shipped app.ico next to the exe, else the one embedded in the exe.
        try
        {
            var ico = Path.Combine(AppContext.BaseDirectory, "app.ico");
            if (File.Exists(ico)) return new Icon(ico, 256, 256);
            if (Icon.ExtractAssociatedIcon(Application.ExecutablePath) is { } embedded) return embedded;
        }
        catch { /* fall through to drawn icon */ }

        using var bmp = new Bitmap(32, 32);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            using var bg = new SolidBrush(Color.FromArgb(91, 58, 142)); // feather plum
            using var path = RoundedRect(new Rectangle(1, 1, 30, 30), 7);
            g.FillPath(bg, path);
            using var f = new Font("Segoe UI", 19, FontStyle.Bold, GraphicsUnit.Pixel);
            using var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center };
            g.DrawString("E", f, Brushes.White, new RectangleF(0, -1, 32, 32), sf);
        }
        return IconFromBitmap(bmp);
    }

    static GraphicsPath RoundedRect(Rectangle r, int radius)
    {
        int d = radius * 2;
        var p = new GraphicsPath();
        p.AddArc(r.X, r.Y, d, d, 180, 90);
        p.AddArc(r.Right - d, r.Y, d, d, 270, 90);
        p.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
        p.AddArc(r.X, r.Bottom - d, d, d, 90, 90);
        p.CloseFigure();
        return p;
    }
}

// Child window for Discord's pop-outs. Shares the parent's WebView2 environment,
// so Endcord's extension runs there too.
class PopupForm : Form
{
    readonly WebView2 _web = new() { Dock = DockStyle.Fill };

    public PopupForm(CoreWebView2Environment env, Action<CoreWebView2> ready)
    {
        Text = MainForm.AppName;
        StartPosition = FormStartPosition.CenterScreen;
        ClientSize = new Size(900, 600);
        BackColor = Color.FromArgb(49, 51, 56);
        Controls.Add(_web);

        Load += async (_, _) =>
        {
            await _web.EnsureCoreWebView2Async(env);
            var c = _web.CoreWebView2;
            c.Settings.AreDefaultContextMenusEnabled = false;
            c.Settings.AreDevToolsEnabled = false;
            c.Settings.IsStatusBarEnabled = false;
            c.Settings.IsSwipeNavigationEnabled = false;
            c.PermissionRequested += GrantPermissions;
            c.WindowCloseRequested += (_, _) => Close();
            c.DocumentTitleChanged += (_, _) =>
                Text = string.IsNullOrWhiteSpace(c.DocumentTitle) ? MainForm.AppName : c.DocumentTitle;
            ready(c); // hand the live CoreWebView2 back to the opener
        };
    }

    static void GrantPermissions(object? sender, CoreWebView2PermissionRequestedEventArgs e)
    {
        if (e.PermissionKind is CoreWebView2PermissionKind.Microphone
            or CoreWebView2PermissionKind.Camera
            or CoreWebView2PermissionKind.Notifications)
            e.State = CoreWebView2PermissionState.Allow;
    }
}
