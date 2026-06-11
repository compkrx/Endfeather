using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace Feathercord;

// Feathercord — the absolute-lightest Discord client.
// It is a thin native window over the *shared* WebView2 runtime already on the
// machine (no bundled Chromium, unlike Electron/Vesktop). It just loads the real
// Discord web client, so chat / voice / video / screenshare / notifications all
// work for free. No Rich Presence, no push-to-talk — by design.
static class Program
{
    // Single-instance plumbing: the mutex marks "an instance is running"; the event is
    // how a second launch tells the first one "show yourself". Both are session-local.
    public const string ShowEventName = @"Local\Feathercord_ShowWindow";
    const string MutexName = @"Local\Feathercord_SingleInstance";

    [STAThread]
    static void Main(string[] args)
    {
        using var instanceLock = new Mutex(initiallyOwned: true, MutexName, out bool isFirstInstance);
        if (!isFirstInstance)
        {
            // Already running (likely parked in the tray). Don't cold-start a second
            // process against the same profile — poke the live one awake and bail.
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
        // --tray: start parked in the tray (used by the "Start with Windows" entry),
        // so boot-time launches load Discord in the background without opening a window.
        Application.Run(new MainForm(startInTray: Array.IndexOf(args, "--tray") >= 0));
    }
}

class MainForm : Form
{
    const string StartUrl = "https://discord.com/app";

    // Perf lever: emulate `prefers-reduced-motion: reduce` so Discord drops most of
    // its animations/transitions. On a weak/integrated GPU this noticeably smooths
    // scrolling and typing (less continuous compositing). Flip to false to restore
    // the full animated look.
    const bool ReduceMotion = true;

    // De-bloat (network): block Discord's telemetry (science/metrics/sentry) at the
    // HTTP layer — these requests never leave the machine. This is a privacy /
    // background-noise win more than a speed one: analytics are lazy / fire-and-forget,
    // so this stops chatter rather than making rendering faster. Robust — these
    // endpoint paths almost never change.
    const bool BlockBloat = true;

    // De-bloat (cosmetic): hide the Quests button in the UI via injected CSS.
    // Off by default — Quests work normally. Best-effort if enabled — it targets
    // stable `aria-label` hooks, not Discord's hashed class names, but a future
    // Discord redesign could still need this tweaked. This is the one part that
    // crosses from "vanilla wrapper" into Vencord-style territory.
    const bool HideQuests = false;

    // Telemetry / bloat endpoints answered locally with an empty 204 so they no-op.
    static readonly string[] BlockPatterns =
    {
        "*/api/*/science*",            // behavioural analytics firehose
        "*/api/*/metrics*",            // client perf-metrics reporting
        "*sentry*",                    // crash / error telemetry
        "*/api/*/outbound-promotions*",// Nitro / boost upsell promos
        "*/api/*/users/@me/contacts*", // contact-list upload ("find your friends")
        "*friend-finder*",             // contact-sync friend finder
        "*friend-suggestions*",        // suggested-friends feed
        // To also nuke Quests, add: "*/api/*/quests*" (and set HideQuests = true)
    };

    // Injected at document-create: hides Quests UI without touching Discord's code.
    const string HideBloatScript = @"
(function () {
  const css = `
    /* Feathercord de-bloat — hide Quests. Add more selectors below if wanted. */
    [aria-label*=""Quest"" i] { display: none !important; }
  `;
  const style = document.createElement('style');
  style.textContent = css;
  (document.head || document.documentElement).appendChild(style);
})();";

    // Persistent profile (login/session survives restarts) lives here.
    static readonly string DataDir = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Feathercord");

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
        // Kick off the slow part (spinning up the WebView2 browser environment) right
        // away so it runs concurrently with WinForms building the window, instead of
        // only starting once the form has already loaded.
        Directory.CreateDirectory(DataDir);
        _envTask = CreateEnvironmentAsync();

        // Second launches signal this event instead of starting a duplicate process.
        _showEvent = new EventWaitHandle(false, EventResetMode.AutoReset, Program.ShowEventName);

        Text = "Feathercord";
        Icon = MakeAppIcon();
        MinimumSize = new Size(560, 480);
        BackColor = Color.FromArgb(49, 51, 56); // Discord-ish grey so startup isn't a white flash
        StartPosition = FormStartPosition.Manual;
        Bounds = LoadBounds();
        if (_startInTray)
        {
            // Boot launch: come up minimized + off the taskbar (effectively invisible)
            // so WebView2 can initialise with a live window handle, then InitAsync
            // fully hides the form once the browser is up.
            WindowState = FormWindowState.Minimized;
            ShowInTaskbar = false;
        }
        Controls.Add(_web);
        SetupTray();
        Load += async (_, _) => await InitAsync();
        FormClosing += OnFormClosing;
    }

    static Task<CoreWebView2Environment> CreateEnvironmentAsync()
    {
        // Browser-engine flags:
        //  - autoplay: let call ringtones / notification sounds play before you click in.
        //  - disk-cache-size: HARD CAP the HTTP cache (~100 MB) so the profile can never
        //    balloon into the multi-GB cruft that bogs down a long-lived profile. The cache
        //    still works (fast loads) — it just self-evicts once it hits the ceiling, so it
        //    never accumulates without bound. Login/settings (cookies/IndexedDB) are untouched.
        const long cacheCapBytes = 100L * 1024 * 1024; // 100 MB
        var browserArgs = string.Join(" ",
            "--autoplay-policy=no-user-gesture-required",
            $"--disk-cache-size={cacheCapBytes}");
        var opts = new CoreWebView2EnvironmentOptions(browserArgs);
        return CoreWebView2Environment.CreateAsync(null, DataDir, opts);
    }

    // Closing the window parks Feathercord in the tray instead of quitting, so the
    // Discord web app stays warm in memory and reopening is *instant* — no reload,
    // no cold start. Pings still arrive while it's parked. Quit fully from the tray
    // menu (that frees the renderer's RAM).
    void OnFormClosing(object? sender, FormClosingEventArgs e)
    {
        if (!_reallyClose && e.CloseReason == CloseReason.UserClosing)
        {
            e.Cancel = true;
            SaveBounds();
            Hide();
            ShowInTaskbar = false;
            // Parked: tell Chromium to trim its heaps. The page (and the gateway
            // websocket, so pings still arrive) stays alive — this just gives most of
            // the renderer's RAM back while nobody is looking at it.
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
        menu.Items.Add("Open Feathercord", null, (_, _) => RestoreFromTray());
        menu.Items.Add(new ToolStripSeparator());
        var startup = new ToolStripMenuItem("Start with Windows (parked in tray)")
        {
            Checked = IsStartupEnabled(),
            CheckOnClick = true,
        };
        startup.CheckedChanged += (_, _) => SetStartup(startup.Checked);
        menu.Items.Add(startup);
        // Wipes the HTTP/CacheStorage caches only — cookies/localStorage/IndexedDB
        // (where the Discord login lives) are untouched, then the page reloads fresh.
        menu.Items.Add("Clear cache (keeps login)", null, async (_, _) => await ClearCacheAsync());
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("Quit", null, (_, _) => { _reallyClose = true; Close(); });
        _tray = new NotifyIcon { Icon = Icon, Text = "Feathercord", Visible = true, ContextMenuStrip = menu };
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
        // While the form was being built, the environment was already warming up
        // (started in the constructor) — by now this await is usually a no-op.
        _env = await _envTask;
        await _web.EnsureCoreWebView2Async(_env);

        // Now that the window exists, listen for "show yourself" pokes from second
        // launches of the exe (single-instance: they signal this event and exit).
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

        // De-bloat: kill telemetry + Quests at the network layer.
        if (BlockBloat)
        {
            foreach (var pat in BlockPatterns)
                c.AddWebResourceRequestedFilter(pat, CoreWebView2WebResourceContext.All);
            c.WebResourceRequested += (_, e) =>
                // Only filtered (bloat) URLs reach this handler — no-op them all.
                e.Response = _env!.CreateWebResourceResponse(null, 204, "No Content", "");
        }

        // De-bloat: hide the Quests button (cosmetic, runs before page scripts).
        if (HideQuests)
            await c.AddScriptToExecuteOnDocumentCreatedAsync(HideBloatScript);

        // Crash recovery: a renderer that dies or hangs (OOM, GPU hiccup — most likely
        // while parked in the tray for days) gets reloaded instead of leaving a dead
        // grey pane. If the whole browser process exits, this CoreWebView2 is
        // unrecoverable — relaunch the app (delayed so the mutex is free by then).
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
                    catch { /* can't relaunch — just exit cleanly below */ }
                    _reallyClose = true;
                    Close();
                    break;
            }
        };

        c.PermissionRequested += GrantMediaPermissions;
        c.NewWindowRequested += OnNewWindow;
        c.DocumentTitleChanged += (_, _) =>
        {
            Text = string.IsNullOrWhiteSpace(c.DocumentTitle) ? "Feathercord" : $"{c.DocumentTitle} — Feathercord";
            UpdateTrayBadge(c.DocumentTitle);
        };

        if (ReduceMotion)
        {
            await ApplyReducedMotion(c);
            // Re-assert after each navigation in case the emulated media gets reset.
            c.NavigationCompleted += async (_, _) => await ApplyReducedMotion(c);
        }

        c.Navigate(StartUrl);

        if (_startInTray)
        {
            Hide(); // browser is up — disappear into the tray like a normal close-to-tray
            // Once Discord has loaded (websocket connected, pings flowing), trim the
            // renderer's RAM, same as parking via the close button.
            void OnFirstLoad(object? s, CoreWebView2NavigationCompletedEventArgs a)
            {
                c.NavigationCompleted -= OnFirstLoad;
                if (!Visible) c.MemoryUsageTargetLevel = CoreWebView2MemoryUsageTargetLevel.Low;
            }
            c.NavigationCompleted += OnFirstLoad;
        }
    }

    // Auto-allow the things a Discord client needs so you never see a permission popup.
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
                              || uri.Contains("discord.com")
                              || uri.Contains("discordapp.com");

        if (!internalPopout)
        {
            // A link someone posted -> open it in the real browser, not in here.
            e.Handled = true;
            try { Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true }); } catch { /* ignore */ }
            return;
        }

        // A Discord popout (e.g. voice/video pop-out) -> small in-app window, same session.
        var deferral = e.GetDeferral();
        var popup = new PopupForm(_env!, completed =>
        {
            e.NewWindow = completed; // WebView2 navigates this for us
            deferral.Complete();
        });
        popup.Show();
    }

    // ---- unread-ping tray badge + cache clearing ----

    Icon? _badgeIcon;
    int _badgeCount;

    // Discord's web title carries the ping count — "(3) Discord | ..." — and keeps
    // updating while parked (the page is alive), so the tray badge needs no API
    // tricks: just mirror the title. Vanilla-safe.
    void UpdateTrayBadge(string? title)
    {
        var m = Regex.Match(title ?? "", @"^\((\d+)\)");
        int count = m.Success ? int.Parse(m.Groups[1].Value) : 0;
        if (_tray == null || count == _badgeCount) return;
        _badgeCount = count;

        var old = _badgeIcon;
        _badgeIcon = count == 0 ? null : MakeBadgeIcon(Icon, count);
        _tray.Icon = _badgeIcon ?? Icon;
        _tray.Text = count == 0 ? "Feathercord" : $"Feathercord — {count} ping{(count == 1 ? "" : "s")}";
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
        // GetHicon leaks a GDI handle unless explicitly destroyed; Clone() gives us an
        // independent Icon so we can free the handle immediately (badge redraws often).
        var h = bmp.GetHicon();
        try { using var tmp = Icon.FromHandle(h); return (Icon)tmp.Clone(); }
        finally { DestroyIcon(h); }
    }

    // ---- start with Windows (HKCU Run key — per-user, no admin needed) ----

    const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";

    static bool IsStartupEnabled()
    {
        try
        {
            using var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKeyPath);
            return k?.GetValue("Feathercord") != null;
        }
        catch { return false; }
    }

    static void SetStartup(bool on)
    {
        try
        {
            using var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(RunKeyPath);
            if (on) k.SetValue("Feathercord", $"\"{Application.ExecutablePath}\" --tray");
            else k.DeleteValue("Feathercord", throwOnMissingValue: false);
        }
        catch { /* registry write denied — toggle just won't stick */ }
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
        // Prefer the shipped app.ico (next to the exe); fall back to a drawn glyph.
        try
        {
            var ico = Path.Combine(AppContext.BaseDirectory, "app.ico");
            if (File.Exists(ico)) return new Icon(ico, 256, 256);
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
            g.DrawString("F", f, Brushes.White, new RectangleF(0, -1, 32, 32), sf);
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

// Minimal child window used only for Discord's own pop-outs. Shares the parent's
// WebView2 environment so you stay logged in.
class PopupForm : Form
{
    readonly WebView2 _web = new() { Dock = DockStyle.Fill };

    public PopupForm(CoreWebView2Environment env, Action<CoreWebView2> ready)
    {
        Text = "Feathercord";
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
                Text = string.IsNullOrWhiteSpace(c.DocumentTitle) ? "Feathercord" : c.DocumentTitle;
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
