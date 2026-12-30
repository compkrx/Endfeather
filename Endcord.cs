using System;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Web.WebView2.Core;

namespace Endfeather;

// Endcord (https://endcord.com) ships its browser build as a Chromium MV3
// extension, EndcordWeb.zip, on its GitHub releases. WebView2 can load
// unpacked extensions into a profile, so Endfeather downloads that zip, checks
// it against the release's SHA256SUMS, unpacks it under the data folder and
// registers it with the profile. Nothing of Endcord is bundled in this repo.
static class Endcord
{
    const string LatestReleaseApi = "https://api.github.com/repos/Endcord/Endcord/releases/latest";
    const string AssetName = "EndcordWeb.zip";
    const string SumsName = "SHA256SUMS";
    const string ExtensionName = "Endcord Web"; // "name" in the extension's manifest.json
    static readonly TimeSpan CheckInterval = TimeSpan.FromHours(24);

    static readonly HttpClient Http = CreateClient();

    static string Root => Path.Combine(MainForm.DataDir, "Endcord");
    static string CurrentFile => Path.Combine(Root, "current.txt"); // tag of the unpacked copy to use
    static string LoadedFile => Path.Combine(Root, "loaded.txt");   // "<tag>|<extension id>" in the profile
    static string CheckedFile => Path.Combine(Root, "checked.txt"); // last update check, UTC
    static string DisabledFile => Path.Combine(Root, "disabled");   // present = user turned Endcord off
    static string DirFor(string tag) => Path.Combine(Root, tag);

    static HttpClient CreateClient()
    {
        var h = new HttpClient { Timeout = TimeSpan.FromMinutes(2) };
        h.DefaultRequestHeaders.UserAgent.ParseAdd("Endfeather"); // GitHub's API rejects requests without one
        return h;
    }

    public static bool Enabled
    {
        get => !File.Exists(DisabledFile);
        set
        {
            Directory.CreateDirectory(Root);
            if (value) File.Delete(DisabledFile);
            else File.WriteAllText(DisabledFile, "");
        }
    }

    // The unpacked version in use, or null if none has been downloaded yet.
    public static string? CurrentTag
    {
        get
        {
            try
            {
                var tag = File.ReadAllText(CurrentFile).Trim();
                return IsSafeTag(tag) && File.Exists(Path.Combine(DirFor(tag), "manifest.json")) ? tag : null;
            }
            catch { return null; }
        }
    }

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

    // A tag becomes a folder name, so allow only plain characters.
    static bool IsSafeTag(string tag) =>
        tag.Length is > 0 and < 64 && Regex.IsMatch(tag, @"^[A-Za-z0-9._-]+$") && tag != "." && tag != "..";

    // Fetches the latest release if it is newer than the copy in use. Returns the new
    // tag, or null when already up to date. Throws on network or checksum failure.
    public static async Task<string?> UpdateAsync(CancellationToken ct = default)
    {
        Directory.CreateDirectory(Root);
        using var release = JsonDocument.Parse(await Http.GetStringAsync(LatestReleaseApi, ct));
        var tag = release.RootElement.GetProperty("tag_name").GetString() ?? "";
        if (!IsSafeTag(tag)) throw new InvalidDataException($"Unexpected release tag '{tag}'.");

        File.WriteAllText(CheckedFile, DateTime.UtcNow.ToString("o"));
        if (tag == CurrentTag) return null;

        string? zipUrl = null, sumsUrl = null;
        foreach (var a in release.RootElement.GetProperty("assets").EnumerateArray())
        {
            var name = a.GetProperty("name").GetString();
            var url = a.GetProperty("browser_download_url").GetString();
            if (name == AssetName) zipUrl = url;
            else if (name == SumsName) sumsUrl = url;
        }
        if (zipUrl == null || sumsUrl == null)
            throw new InvalidDataException($"Release {tag} has no {AssetName} or {SumsName}.");

        var zip = await Http.GetByteArrayAsync(zipUrl, ct);
        var sums = await Http.GetStringAsync(sumsUrl, ct);

        // SHA256SUMS lines look like "<hex>  EndcordWeb.zip" (or "<hex> *EndcordWeb.zip").
        var expected = sums.Split('\n')
            .Select(l => l.Trim().Split(' ', 2, StringSplitOptions.RemoveEmptyEntries))
            .Where(p => p.Length == 2 && p[1].TrimStart('*').Trim() == AssetName)
            .Select(p => p[0])
            .FirstOrDefault()
            ?? throw new InvalidDataException($"{SumsName} has no entry for {AssetName}.");
        var actual = Convert.ToHexString(SHA256.HashData(zip));
        if (!string.Equals(expected, actual, StringComparison.OrdinalIgnoreCase))
            throw new InvalidDataException($"{AssetName} checksum mismatch.");

        // Unpack beside the final folder, then swap in, so a half-written copy is never used.
        // ExtractToDirectory refuses entries that would land outside the target folder.
        var staging = DirFor(tag) + ".partial";
        if (Directory.Exists(staging)) Directory.Delete(staging, true);
        using (var ms = new MemoryStream(zip))
            ZipFile.ExtractToDirectory(ms, staging);
        if (!File.Exists(Path.Combine(staging, "manifest.json")))
            throw new InvalidDataException($"{AssetName} has no manifest.json.");

        var final = DirFor(tag);
        if (Directory.Exists(final)) Directory.Delete(final, true);
        Directory.Move(staging, final);
        File.WriteAllText(CurrentFile, tag);
        return tag;
    }

    // Leaves the profile holding exactly one Endcord extension, the current copy,
    // enabled or not per the toggle. Takes effect on the next navigation or reload.
    public static async Task SyncAsync(CoreWebView2Profile profile)
    {
        var tag = CurrentTag;
        string? loaded = null;
        try { loaded = File.ReadAllText(LoadedFile).Trim(); } catch { /* none registered yet */ }

        CoreWebView2BrowserExtension? ours = null;
        foreach (var ext in await profile.GetBrowserExtensionsAsync())
        {
            if (ext.Name != ExtensionName) continue;
            if (ours == null && tag != null && loaded == $"{tag}|{ext.Id}") { ours = ext; continue; }
            await ext.RemoveAsync(); // an older version, or a stray duplicate
        }

        if (ours == null && tag != null)
        {
            ours = await profile.AddBrowserExtensionAsync(DirFor(tag));
            File.WriteAllText(LoadedFile, $"{tag}|{ours.Id}");
        }

        if (ours != null && ours.IsEnabled != Enabled)
            await ours.EnableAsync(Enabled);

        // Old unpacked versions are no longer registered, so their folders can go.
        if (!Directory.Exists(Root)) return;
        foreach (var dir in Directory.GetDirectories(Root))
        {
            if (Path.GetFileName(dir) == tag) continue;
            try { Directory.Delete(dir, true); } catch { /* in use; retry next launch */ }
        }
    }
}
