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
        return s;
    }

    [JsonIgnore]
    public string StartUrl => Channel switch
    {
        "ptb" => "https://ptb.discord.com/app",
        "canary" => "https://canary.discord.com/app",
        _ => "https://discord.com/app",
    };
}
