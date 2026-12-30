using System;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Endfeather;

// User settings, kept in %LocalAppData%\Endfeather\settings.json. Most are
// toggled from the tray menu; the file can also be edited by hand while the app
// is closed. Unknown or missing keys fall back to the defaults below.
sealed class Settings
{
    // Emulate prefers-reduced-motion so Discord drops most of its animation.
    public bool ReduceMotion { get; set; } = true;

    // Answer Discord's analytics, crash-report and promo calls locally with a 204.
    public bool BlockTelemetry { get; set; } = true;

    // Hide the Quests button with injected CSS.
    public bool HideQuests { get; set; }

    // Which Discord build to load: "stable", "ptb" or "canary".
    public string Channel { get; set; } = "stable";

    // Page zoom, kept between launches. Ctrl + plus/minus/0 change it.
    public double Zoom { get; set; } = 1.0;

    // Show or hide the window from anywhere. Empty to turn off.
    public string ShowHideHotkey { get; set; } = "Ctrl+Alt+Shift+D";

    // Toggle mute / deafen from anywhere, even in a game. Empty to turn off.
    // Examples: "Ctrl+Alt+M", "F14".
    public string MuteHotkey { get; set; } = "";
    public string DeafenHotkey { get; set; } = "";

    // Experimental: hold this key anywhere in Windows to talk, even when Endfeather
    // isn't focused. Set the same key as Push to Talk in Discord's voice settings.
    // Empty to turn off. Examples: "F13", "CapsLock", "Ctrl+`".
    public string PushToTalkKey { get; set; } = "";

    // Show the game or app you're using as your Discord status (Rich Presence).
    // Endfeather serves the desktop client's IPC pipe and hands activities to
    // Endcord's WebRichPresence (arRPC) plugin, which it switches on to match.
    public bool RichPresence { get; set; } = true;

    // With RichPresence on, also show games that don't talk to Discord themselves,
    // recognised from Discord's public list of game executables.
    public bool DetectGames { get; set; } = true;

    // Look for new Endfeather releases once a day.
    public bool CheckForUpdates { get; set; } = true;

    // Flash the taskbar button when a new ping arrives and the window isn't focused.
    public bool FlashOnPing { get; set; } = true;

    // Show Discord's notifications as Windows notifications from the tray icon.
    // Clicking one brings Endfeather up at that chat, even when it's parked.
    public bool SystemNotifications { get; set; } = true;

    // The close button parks Endfeather in the tray. Off: it quits.
    public bool CloseToTray { get; set; } = true;

    // Allow F12 / right-click Inspect, for plugin and theme authors.
    public bool DevTools { get; set; }

    // Route Discord through a proxy, e.g. "socks5://127.0.0.1:1080" or
    // "http://proxy:8080". Empty for a direct connection. Applies on restart.
    public string Proxy { get; set; } = "";

    // Turn off to work around GPU driver glitches. Applies on restart.
    public bool HardwareAcceleration { get; set; } = true;

    // ---- persistence ----

    [JsonIgnore] public static string FilePath => Path.Combine(MainForm.DataDir, "settings.json");

    static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    public static Settings Load()
    {
        try
        {
            if (File.Exists(FilePath))
                return Normalise(JsonSerializer.Deserialize<Settings>(File.ReadAllText(FilePath), JsonOpts) ?? new());
        }
        catch { /* corrupt file: start from defaults, it is rewritten on the next save */ }
        return new Settings();
    }

    public void Save()
    {
        try
        {
            Directory.CreateDirectory(MainForm.DataDir);
            var tmp = FilePath + ".tmp";
            File.WriteAllText(tmp, JsonSerializer.Serialize(this, JsonOpts));
            File.Move(tmp, FilePath, overwrite: true);
        }
        catch { /* not worth crashing over */ }
    }

    static Settings Normalise(Settings s)
    {
        s.Channel = s.Channel?.Trim().ToLowerInvariant() switch
        {
            "ptb" => "ptb",
            "canary" => "canary",
            _ => "stable",
        };
        if (double.IsNaN(s.Zoom) || s.Zoom < 0.25 || s.Zoom > 5) s.Zoom = 1.0;
        s.ShowHideHotkey ??= "";
        s.PushToTalkKey ??= "";
        s.MuteHotkey ??= "";
        s.DeafenHotkey ??= "";
        s.Proxy = IsSafeProxy(s.Proxy) ? s.Proxy.Trim() : "";
        return s;
    }

    // The proxy ends up on Chromium's command line: allow only URL-ish characters.
    public static bool IsSafeProxy(string? proxy) =>
        !string.IsNullOrWhiteSpace(proxy)
        && System.Text.RegularExpressions.Regex.IsMatch(proxy.Trim(), @"^(https?|socks4|socks5)://[A-Za-z0-9.\-_:\[\]]+$");

    [JsonIgnore]
    public string StartUrl => Channel switch
    {
        "ptb" => "https://ptb.discord.com/app",
        "canary" => "https://canary.discord.com/app",
        _ => "https://discord.com/app",
    };
}
