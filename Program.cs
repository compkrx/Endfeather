using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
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
        using var instanceLock = new Mutex(initiallyOwned: true, MutexName, out bool isFirstInstance);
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

        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        // --tray starts parked. Used by the Start with Windows entry so a boot launch
        // loads Discord without opening a window.
        bool startInTray = args.Any(a => string.Equals(a, "--tray", StringComparison.OrdinalIgnoreCase));
        Application.Run(new MainForm(startInTray));
    }
}

class MainForm : Form
{
    public const string AppName = "Endfeather";
    const string StartUrl = "https://discord.com/app";

    // Emulate prefers-reduced-motion so Discord drops most of its animation. Less
    // compositing, which matters on an integrated GPU. Set false to keep it.
    const bool ReduceMotion = true;

    // Block Discord telemetry at the HTTP layer. These calls are fire-and-forget,
    // so this is a privacy change rather than a speed one.
    const bool BlockBloat = true;

    // Hide the Quests button with injected CSS. Off by default. Targets aria-label
    // rather than hashed class names, so a redesign could break it.
    const bool HideQuests = false;

    // Answered locally with an empty 204.
    static readonly string[] BlockPatterns =
    {
        "*/api/*/science*",            // behavioural analytics firehose
        "*/api/*/metrics*",            // client perf-metrics reporting
        "*sentry*",                    // crash / error telemetry
        "*/api/*/outbound-promotions*",// Nitro / boost upsell promos
        "*/api/*/users/@me/contacts*", // contact-list upload ("find your friends")
        "*friend-finder*",             // contact-sync friend finder
        "*friend-suggestions*",        // suggested-friends feed
        // For Quests too, add "*/api/*/quests*" and set HideQuests = true.
    };

    // Injected at document-create, before page scripts.
    const string HideBloatScript = @"
(function () {
  const css = `
    /* Hide Quests. Add selectors below if wanted. */
    [aria-label*=""Quest"" i] { display: none !important; }
  `;
  const style = document.createElement('style');
  style.textContent = css;
  (document.head || document.documentElement).appendChild(style);
})();";

    // Persistent profile. Login survives restarts. Endcord's unpacked copy lives here too.
    public static readonly string DataDir = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), AppName);

    readonly WebView2 _web = new() { Dock = DockStyle.Fill };
    readonly Task<CoreWebView2Environment> _envTask;
    readonly EventWaitHandle _showEvent;
    CoreWebView2Environment? _env;
    NotifyIcon? _tray;
    RegisteredWaitHandle? _showWait;
    bool _reallyClose;
    readonly bool _startInTray;

    public MainForm(bool startInTray)
    {
        _startInTray = startInTray;
        // Start the WebView2 environment here so it warms up while WinForms builds the
        // window, rather than after the form has loaded.
        _envTask = CreateEnvironmentAsync();

        // Second launches signal this instead of starting a process.
        _showEvent = new EventWaitHandle(false, EventResetMode.AutoReset, Program.ShowEventName);

        Text = AppName;
        Icon = MakeAppIcon();
        MinimumSize = new Size(560, 480);
        BackColor = Color.FromArgb(49, 51, 56); // Discord-ish grey so startup isn't a white flash
        StartPosition = FormStartPosition.Manual;
        Bounds = LoadBounds();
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
        FormClosing += OnFormClosing;
    }

    static Task<CoreWebView2Environment> CreateEnvironmentAsync()
    {
        // autoplay: ringtones and notification sounds play before the window is focused.
        // disk-cache-size: cap the HTTP cache at 100 MB so the profile self-evicts
        // instead of growing without bound. Cookies and IndexedDB are untouched.
        const long cacheCapBytes = 100L * 1024 * 1024;
        var browserArgs = string.Join(" ",
            "--autoplay-policy=no-user-gesture-required",
            $"--disk-cache-size={cacheCapBytes}");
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
        if (!_reallyClose && e.CloseReason == CloseReason.UserClosing)
        {
            e.Cancel = true;
            SaveBounds();
            Hide();
            ShowInTaskbar = false;
            // Parked: trim Chromium's heaps. The page and gateway socket stay alive.
            if (_web.CoreWebView2 is { } core)
                core.MemoryUsageTargetLevel = CoreWebView2MemoryUsageTargetLevel.Low;
            return;
        }
        SaveBounds();
        _showWait?.Unregister(null);
        _showEvent.Dispose();
        _tray?.Dispose();
    }

    void SetupTray()
    {
        var menu = new ContextMenuStrip();
        menu.Items.Add($"Open {AppName}", null, (_, _) => RestoreFromTray());
        menu.Items.Add(new ToolStripSeparator());
        var endcordItem = new ToolStripMenuItem("Load Endcord") { Checked = Endcord.Enabled, CheckOnClick = true };
        endcordItem.CheckedChanged += async (_, _) => await SetEndcordEnabledAsync(endcordItem.Checked);
        menu.Items.Add(endcordItem);
        menu.Items.Add("Update Endcord now", null, async (_, _) => await UpdateEndcordNowAsync());
        menu.Items.Add(new ToolStripSeparator());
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
        menu.Items.Add("Quit", null, (_, _) => { _reallyClose = true; Close(); });
        _tray = new NotifyIcon { Icon = Icon, Text = AppName, Visible = true, ContextMenuStrip = menu };
        _tray.DoubleClick += (_, _) => RestoreFromTray();
    }

    void RestoreFromTray()
    {
        if (_web.CoreWebView2 is { } core)
            core.MemoryUsageTargetLevel = CoreWebView2MemoryUsageTargetLevel.Normal;
        Show();
        ShowInTaskbar = true;
        if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
        Activate();
        BringToFront();
    }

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
        c.Settings.AreDefaultContextMenusEnabled = false; // use Discord's own right-click menus
        c.Settings.AreDevToolsEnabled = false;
        c.Settings.IsStatusBarEnabled = false;
        c.Settings.IsSwipeNavigationEnabled = false; // touchpad back-swipe would nuke the loaded app
        c.Profile.PreferredColorScheme = CoreWebView2PreferredColorScheme.Dark; // no white flash on transient pages

        // Telemetry and Quests, at the network layer.
        if (BlockBloat)
        {
            foreach (var pat in BlockPatterns)
                c.AddWebResourceRequestedFilter(pat, CoreWebView2WebResourceContext.All);
            c.WebResourceRequested += (_, e) =>
                // Only filtered URLs reach this handler.
                e.Response = _env!.CreateWebResourceResponse(null, 204, "No Content", "");
        }

        // Hide the Quests button, before page scripts run.
        if (HideQuests)
            await c.AddScriptToExecuteOnDocumentCreatedAsync(HideBloatScript);

        // Endcord, registered before the first navigation so it is there from the start.
        await PrepareEndcordAsync(c);

        // A renderer that dies or hangs gets reloaded. If the browser process exits the
        // CoreWebView2 is unrecoverable, so relaunch, delayed so the mutex is free.
        c.ProcessFailed += (_, e) =>
        {
            switch (e.ProcessFailedKind)
            {
                case CoreWebView2ProcessFailedKind.RenderProcessExited:
                case CoreWebView2ProcessFailedKind.RenderProcessUnresponsive:
                    try { c.Reload(); } catch { /* browser may be going down too */ }
                    break;
                case CoreWebView2ProcessFailedKind.BrowserProcessExited:
                    var trayArg = Visible ? "" : " --tray"; // come back in the state we died in
                    try
                    {
                        Process.Start(new ProcessStartInfo("cmd.exe",
                            $"/c timeout /t 2 /nobreak >nul & start \"\" \"{Application.ExecutablePath}\"{trayArg}")
                        { CreateNoWindow = true, UseShellExecute = false });
                    }
                    catch { /* cannot relaunch, exit cleanly below */ }
                    _reallyClose = true;
                    Close();
                    break;
            }
        };

        c.PermissionRequested += GrantMediaPermissions;
        c.NewWindowRequested += OnNewWindow;
        c.DocumentTitleChanged += (_, _) =>
        {
            Text = string.IsNullOrWhiteSpace(c.DocumentTitle) ? AppName : $"{c.DocumentTitle} — {AppName}";
            UpdateTrayBadge(c.DocumentTitle);
        };

        if (ReduceMotion)
        {
            await ApplyReducedMotion(c);
            // Re-assert after navigation in case the emulated media resets.
            c.NavigationCompleted += async (_, _) => await ApplyReducedMotion(c);
        }

        c.Navigate(StartUrl);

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

    void Notify(string message, ToolTipIcon icon) =>
        _tray?.ShowBalloonTip(5000, AppName, message, icon);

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
        bool internalPopout = uri.StartsWith("about:")
                              || IsDiscordHost(uri);

        if (!internalPopout)
        {
            // A posted link. Open it in the real browser.
            e.Handled = true;
            try { Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true }); } catch { /* ignore */ }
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

    static bool IsDiscordHost(string uri)
    {
        if (!Uri.TryCreate(uri, UriKind.Absolute, out var u)) return false;
        var h = u.Host;
        return h == "discord.com" || h.EndsWith(".discord.com")
            || h == "discordapp.com" || h.EndsWith(".discordapp.com");
    }

    // ---- unread-ping tray badge + cache clearing ----

    Icon? _badgeIcon;
    int _badgeCount;

    // Discord's page title carries the ping count, "(3) Discord | ...", and keeps
    // updating while parked, so the badge mirrors the title.
    void UpdateTrayBadge(string? title)
    {
        var m = Regex.Match(title ?? "", @"^\((\d+)\)");
        int count = m.Success ? int.Parse(m.Groups[1].Value) : 0;
        if (_tray == null || count == _badgeCount) return;
        _badgeCount = count;

        var old = _badgeIcon;
        _badgeIcon = count == 0 ? null : MakeBadgeIcon(Icon!, count);
        _tray.Icon = _badgeIcon ?? Icon;
        _tray.Text = count == 0 ? AppName : $"{AppName} — {count} ping{(count == 1 ? "" : "s")}";
        old?.Dispose();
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
            var r = new Rectangle(13, 13, 19, 19); // bottom-right corner
            using var red = new SolidBrush(Color.FromArgb(237, 66, 69)); // Discord ping red
            g.FillEllipse(red, r);
            var label = count > 9 ? "9+" : count.ToString();
            using var f = new Font("Segoe UI", count > 9 ? 10f : 13f, FontStyle.Bold, GraphicsUnit.Pixel);
            using var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center };
            g.DrawString(label, f, Brushes.White, new RectangleF(r.X, r.Y, r.Width, r.Height), sf);
        }
        // GetHicon leaks a GDI handle unless destroyed. Clone gives an independent Icon
        // so the handle can be freed immediately; the badge redraws often.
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

    static Rectangle LoadBounds()
    {
        try
        {
            var p = Path.Combine(DataDir, "window.txt");
            if (File.Exists(p))
            {
                var s = File.ReadAllText(p).Split(',');
                var r = new Rectangle(int.Parse(s[0]), int.Parse(s[1]), int.Parse(s[2]), int.Parse(s[3]));
                if (IsOnScreen(r)) return r;
            }
        }
        catch { /* fall through to default */ }

        const int w = 1100, h = 720;
        var wa = Screen.PrimaryScreen!.WorkingArea;
        return new Rectangle(wa.X + (wa.Width - w) / 2, wa.Y + (wa.Height - h) / 2, w, h);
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
            File.WriteAllText(Path.Combine(DataDir, "window.txt"), $"{b.X},{b.Y},{b.Width},{b.Height}");
        }
        catch { /* not worth crashing over */ }
    }

    // ---- reduced-motion + app icon ----

    static async Task ApplyReducedMotion(CoreWebView2 c)
    {
        try
        {
            await c.CallDevToolsProtocolMethodAsync(
                "Emulation.setEmulatedMedia",
                "{\"features\":[{\"name\":\"prefers-reduced-motion\",\"value\":\"reduce\"}]}");
        }
        catch { /* non-fatal: just means animations stay on */ }
    }

    static Icon MakeAppIcon()
    {
        // Prefer the shipped app.ico next to the exe, else draw a glyph.
        try
        {
            var ico = Path.Combine(AppContext.BaseDirectory, "app.ico");
            if (File.Exists(ico)) return new Icon(ico, 256, 256);
            // Single-file release: the icon is embedded in the exe itself.
            if (Icon.ExtractAssociatedIcon(Application.ExecutablePath) is { } embedded) return embedded;
        }
        catch { /* fall through to drawn icon */ }

        using var bmp = new Bitmap(32, 32);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
            using var bg = new SolidBrush(Color.FromArgb(88, 101, 242)); // Discord blurple
            using var path = RoundedRect(new Rectangle(1, 1, 30, 30), 7);
            g.FillPath(bg, path);
            using var f = new Font("Segoe UI", 19, FontStyle.Bold, GraphicsUnit.Pixel);
            using var sf = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center };
            g.DrawString("E", f, Brushes.White, new RectangleF(0, -1, 32, 32), sf);
        }
        return Icon.FromHandle(bmp.GetHicon());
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
            c.PermissionRequested += MainForm_GrantProxy;
            c.WindowCloseRequested += (_, _) => Close();
            c.DocumentTitleChanged += (_, _) =>
                Text = string.IsNullOrWhiteSpace(c.DocumentTitle) ? MainForm.AppName : c.DocumentTitle;
            ready(c); // hand the live CoreWebView2 back to the opener
        };
    }

    static void MainForm_GrantProxy(object? sender, CoreWebView2PermissionRequestedEventArgs e)
    {
        if (e.PermissionKind is CoreWebView2PermissionKind.Microphone
            or CoreWebView2PermissionKind.Camera
            or CoreWebView2PermissionKind.Notifications)
            e.State = CoreWebView2PermissionState.Allow;
    }
}
