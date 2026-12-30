using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Text.RegularExpressions;

namespace Endfeather;

// Small pure helpers shared by the Endcord and Endfeather updaters. Kept free of
// UI and IO so the tests can cover them.
static class Util
{
    public static readonly HttpClient Http = CreateClient();

    static HttpClient CreateClient()
    {
        var h = new HttpClient { Timeout = TimeSpan.FromMinutes(2) };
        h.DefaultRequestHeaders.UserAgent.ParseAdd("Endfeather"); // GitHub's API rejects requests without one
        return h;
    }

    // Finds the hash for one file in a SHA256SUMS file. Lines look like
    // "<hex>  name" (text mode) or "<hex> *name" (binary mode).
    public static string? FindSha256(string sums, string fileName)
    {
        foreach (var line in sums.Split('\n'))
        {
            var parts = line.Trim().Split((char[]?)null, 2, StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length != 2) continue;
            var name = parts[1].Trim().TrimStart('*');
            if (name == fileName && Regex.IsMatch(parts[0], "^[0-9a-fA-F]{64}$")) return parts[0].ToLowerInvariant();
        }
        return null;
    }

    // A release tag becomes a folder name, so allow only plain characters.
    public static bool IsSafeTag(string? tag) =>
        tag is { Length: > 0 and < 64 } && Regex.IsMatch(tag, @"^[A-Za-z0-9._-]+$") && tag != "." && tag != "..";

    // "v1.2.3" or "1.2" or "1.2.3-beta" to a Version (pre-release suffix ignored).
    public static Version? ParseVersion(string? tag)
    {
        if (string.IsNullOrWhiteSpace(tag)) return null;
        var core = tag.Trim().TrimStart('v', 'V').Split('-', '+')[0];
        var nums = core.Split('.');
        if (nums.Length is < 1 or > 4 || nums.Any(n => !int.TryParse(n, out var i) || i < 0)) return null;
        while (nums.Length < 3) nums = nums.Append("0").ToArray();
        return Version.Parse(string.Join('.', nums));
    }

    public static bool IsNewer(string? remoteTag, Version current)
    {
        var remote = ParseVersion(remoteTag);
        return remote != null && Normalise(remote) > Normalise(current);
    }

    // Version treats an absent build/revision as -1; compare on three parts.
    static Version Normalise(Version v) => new(v.Major, v.Minor, Math.Max(v.Build, 0));
}

// Decides whether to relaunch after a browser crash: yes, unless it has already
// happened MaxCrashes times inside Window, which means relaunching would just loop.
static class CrashGuard
{
    public const int MaxCrashes = 3;
    public static readonly TimeSpan Window = TimeSpan.FromMinutes(5);

    public static bool ShouldRestart(IEnumerable<DateTime> earlierCrashes, DateTime now) =>
        earlierCrashes.Count(t => now - t < Window && t <= now) < MaxCrashes;

    // Reads the earlier crash times from the file, records this one, and answers.
    public static bool RecordAndCheck(string file, DateTime now)
    {
        var earlier = new List<DateTime>();
        try
        {
            if (File.Exists(file))
                foreach (var line in File.ReadAllLines(file))
                    if (long.TryParse(line, out var ticks)) earlier.Add(new DateTime(ticks, DateTimeKind.Utc));
        }
        catch { /* unreadable: treat as no history */ }

        var restart = ShouldRestart(earlier, now);
        try
        {
            var keep = earlier.Where(t => now - t < Window).Append(now).Select(t => t.Ticks.ToString());
            File.WriteAllLines(file, keep);
        }
        catch { /* best effort */ }
        return restart;
    }
}
