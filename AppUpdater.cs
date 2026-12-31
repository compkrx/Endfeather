using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace Endfeather;

// Keeps Endfeather itself up to date from its GitHub releases. The release
// publishes a single Endfeather.exe and a SHA256SUMS file. Windows lets a
// running exe be renamed, so an update renames the current exe aside, puts the
// verified new one in its place and restarts.
static class AppUpdater
{
    public const string Repo = "upwrapss/Endfeather";
    const string LatestReleaseApi = $"https://api.github.com/repos/{Repo}/releases/latest";
    public const string ReleasesPage = $"https://github.com/{Repo}/releases/latest";
    const string ExeName = "Endfeather.exe";
    static readonly TimeSpan CheckInterval = TimeSpan.FromHours(24);

    static string CheckedFile => Path.Combine(MainForm.DataDir, "app-update-checked.txt");

    public static Version CurrentVersion =>
        Assembly.GetExecutingAssembly().GetName().Version ?? new Version(0, 0, 0);

    public static string CurrentVersionText => $"{CurrentVersion.Major}.{CurrentVersion.Minor}.{Math.Max(CurrentVersion.Build, 0)}";

    // A single-file release can replace itself. A dev build (exe plus dlls) can't
    // swap just the exe, so it sends you to the releases page instead.
    public static bool CanSelfUpdate =>
        Environment.ProcessPath is { } exe
        && !File.Exists(Path.Combine(Path.GetDirectoryName(exe)!, "Endfeather.dll"))
        && !IsScoopInstall;

    // Scoop owns its copy and updates it with "scoop update endfeather".
    public static bool IsScoopInstall =>
        Environment.ProcessPath?.Replace('/', '\\').Contains(@"\scoop\apps\", StringComparison.OrdinalIgnoreCase) == true;

    public sealed record Release(string Tag, string ExeUrl, string SumsUrl, string PageUrl);

    public static bool DueForCheck
    {
        get
        {
            try
            {
                var last = DateTime.Parse(File.ReadAllText(CheckedFile).Trim(), null,
                    System.Globalization.DateTimeStyles.RoundtripKind);
                return DateTime.UtcNow - last > CheckInterval;
            }
            catch { return true; }
        }
    }

    // Returns the latest release if it is newer than this build, else null.
    public static async Task<Release?> CheckAsync(CancellationToken ct = default)
    {
        using var doc = JsonDocument.Parse(await Util.Http.GetStringAsync(LatestReleaseApi, ct));
        var root = doc.RootElement;
        try
        {
            Directory.CreateDirectory(MainForm.DataDir);
            File.WriteAllText(CheckedFile, DateTime.UtcNow.ToString("o"));
        }
        catch { /* only throttling is lost */ }

        var tag = root.GetProperty("tag_name").GetString();
        if (!Util.IsSafeTag(tag) || !Util.IsNewer(tag, CurrentVersion)) return null;

        string? exe = null, sums = null;
        foreach (var a in root.GetProperty("assets").EnumerateArray())
        {
            var name = a.GetProperty("name").GetString();
            var url = a.GetProperty("browser_download_url").GetString();
            if (name == ExeName) exe = url;
            else if (name == "SHA256SUMS") sums = url;
        }
        if (exe == null || sums == null) return null;
        return new Release(tag!, exe, sums, root.GetProperty("html_url").GetString() ?? ReleasesPage);
    }

    // Downloads and verifies the new exe, swaps it in and starts it. The caller
    // quits right after. Throws if anything fails; the running exe is untouched then.
    public static async Task InstallAndRestartAsync(Release release, bool startInTray, CancellationToken ct = default)
    {
        var current = Environment.ProcessPath ?? throw new InvalidOperationException("Unknown exe path.");
        var dir = Path.GetDirectoryName(current)!;
        var bytes = await Util.Http.GetByteArrayAsync(release.ExeUrl, ct);
        var sums = await Util.Http.GetStringAsync(release.SumsUrl, ct);
        var expected = Util.FindSha256(sums, ExeName)
            ?? throw new InvalidDataException("SHA256SUMS has no entry for Endfeather.exe.");
        if (Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant() != expected)
            throw new InvalidDataException("Downloaded update failed its checksum.");

        var incoming = Path.Combine(dir, $".Endfeather-{release.Tag}.new");
        var old = current + ".old";
        await File.WriteAllBytesAsync(incoming, bytes, ct);
        try
        {
            if (File.Exists(old)) File.Delete(old);
            File.Move(current, old);       // allowed while running
            File.Move(incoming, current);
        }
        catch
        {
            // Put things back as they were.
            if (!File.Exists(current) && File.Exists(old)) File.Move(old, current);
            if (File.Exists(incoming)) File.Delete(incoming);
            throw;
        }

        RelaunchAfterExit(current, startInTray ? "--tray" : "");
    }

    // Starts the exe again a moment after this process exits, so the single-instance
    // mutex is free by then.
    public static void RelaunchAfterExit(string exe, string args)
    {
        var suffix = string.IsNullOrEmpty(args) ? "" : " " + args;
        Process.Start(new ProcessStartInfo("cmd.exe",
            $"/c timeout /t 2 /nobreak >nul & start \"\" \"{exe}\"{suffix}")
        { CreateNoWindow = true, UseShellExecute = false });
    }

    // Leftover from the previous update; the old exe can be deleted once it isn't running.
    public static void CleanUpOldExe()
    {
        try
        {
            if (Environment.ProcessPath is { } p && File.Exists(p + ".old")) File.Delete(p + ".old");
        }
        catch { /* still locked; next launch */ }
    }

    public static void OpenReleasesPage(string? url = null)
    {
        try { Process.Start(new ProcessStartInfo(url ?? ReleasesPage) { UseShellExecute = true }); } catch { }
    }
}
