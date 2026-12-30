using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;

namespace Endfeather;

// Spots running games the way the desktop client does: by matching process exe
// paths against Discord's public list of detectable applications. A match is
// reported as a plain "Playing <game>" activity through the Rich Presence bridge.
// Only exe paths are read, nothing is sent anywhere, and the list is fetched
// from discord.com at most once a week.
sealed class GameDetector : IDisposable
{
    const string ListUrl = "https://discord.com/api/v9/applications/detectable";
    static readonly TimeSpan RefreshAfter = TimeSpan.FromDays(7);
    static readonly TimeSpan ScanEvery = TimeSpan.FromSeconds(15);

    public sealed record App(string Id, string Name);

    // Index: exe file name -> candidate (path suffix, app) pairs.
    public sealed class Index
    {
        public Dictionary<string, List<(string Suffix, App App)>> ByFile { get; } = new(StringComparer.Ordinal);
        public int AppCount { get; set; }
    }

    static string IndexFile => Path.Combine(MainForm.DataDir, "detectable-index.json");

    readonly Action<string, JsonObject?, int?> _report;
    readonly CancellationTokenSource _cts = new();
    readonly Dictionary<string, (int Pid, long StartMs)> _running = new();
    readonly object _gate = new(); // _running is touched by the scan loop and by Dispose
    Index? _index;

    public GameDetector(Action<string, JsonObject?, int?> report) => _report = report;

    public void Start() => _ = Task.Run(RunAsync);

    public void Dispose()
    {
        _cts.Cancel();
        lock (_gate)
        {
            foreach (var id in _running.Keys.ToList()) _report("detect-" + id, null, null);
            _running.Clear();
        }
    }

    async Task RunAsync()
    {
        try
        {
            _index = await LoadIndexAsync(_cts.Token);
            while (!_cts.IsCancellationRequested)
            {
                Scan();
                await Task.Delay(ScanEvery, _cts.Token);
            }
        }
        catch (OperationCanceledException) { }
        catch { /* no list (offline on first run): detection stays off until next launch */ }
    }

    void Scan()
    {
        if (_index == null) return;
        var seen = new Dictionary<string, (App App, int Pid)>();
        foreach (var p in Process.GetProcesses())
        {
            using (p)
            {
                if (p.Id <= 4) continue;
                var path = GetProcessPath(p.Id);
                if (path == null) continue;
                var app = Match(path, _index);
                if (app != null && !seen.ContainsKey(app.Id)) seen[app.Id] = (app, p.Id);
            }
        }

        lock (_gate)
        {
            if (_cts.IsCancellationRequested) return;
            foreach (var (id, hit) in seen)
            {
                if (_running.ContainsKey(id)) continue;
                var start = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
                _running[id] = (hit.Pid, start);
                _report("detect-" + id, new JsonObject
                {
                    ["application_id"] = id,
                    ["name"] = hit.App.Name,
                    ["type"] = 0,
                    ["timestamps"] = new JsonObject { ["start"] = start },
                    ["flags"] = 0,
                }, hit.Pid);
            }
            foreach (var id in _running.Keys.Where(k => !seen.ContainsKey(k)).ToList())
            {
                var pid = _running[id].Pid;
                _running.Remove(id);
                _report("detect-" + id, null, pid);
            }
        }
    }

    // ---- matching (pure, tested) ----

    public static string NormalisePath(string path) => path.Replace('\\', '/').ToLowerInvariant();

    public static App? Match(string exePath, Index index)
    {
        var norm = NormalisePath(exePath);
        var file = norm[(norm.LastIndexOf('/') + 1)..];
        if (!index.ByFile.TryGetValue(file, out var candidates)) return null;
        // Longest suffix first, so "_retail_/wow.exe" beats a bare "wow.exe".
        foreach (var (suffix, app) in candidates)
        {
            if (norm == suffix || norm.EndsWith("/" + suffix, StringComparison.Ordinal)) return app;
        }
        return null;
    }

    // Builds the index from the detectable list's JSON. Keeps Windows, non-launcher
    // exes; drops a bare exe name that more than one app claims (game.exe and the like).
    public static Index BuildIndex(JsonElement list)
    {
        var entries = new List<(string Suffix, App App)>();
        var bareOwners = new Dictionary<string, HashSet<string>>(StringComparer.Ordinal);
        int apps = 0;

        foreach (var a in list.EnumerateArray())
        {
            if (!a.TryGetProperty("executables", out var exes) || exes.ValueKind != JsonValueKind.Array) continue;
            var id = a.TryGetProperty("id", out var idEl) ? idEl.GetString() : null;
            var name = a.TryGetProperty("name", out var nEl) ? nEl.GetString() : null;
            if (id == null || name == null) continue;
            var app = new App(id, name);
            bool any = false;
            foreach (var e in exes.EnumerateArray())
            {
                if (e.TryGetProperty("os", out var os) && os.GetString() != "win32") continue;
                if (e.TryGetProperty("is_launcher", out var l) && l.ValueKind == JsonValueKind.True) continue;
                var exe = e.TryGetProperty("name", out var en) ? en.GetString() : null;
                if (string.IsNullOrWhiteSpace(exe) || exe.StartsWith('>')) continue;
                var suffix = NormalisePath(exe.Trim()).TrimStart('/');
                if (!suffix.EndsWith(".exe", StringComparison.Ordinal)) continue;
                entries.Add((suffix, app));
                if (!suffix.Contains('/'))
                {
                    if (!bareOwners.TryGetValue(suffix, out var set)) bareOwners[suffix] = set = new();
                    set.Add(id);
                }
                any = true;
            }
            if (any) apps++;
        }

        var index = new Index { AppCount = apps };
        foreach (var (suffix, app) in entries)
        {
            if (!suffix.Contains('/') && bareOwners[suffix].Count > 1) continue; // ambiguous
            var file = suffix[(suffix.LastIndexOf('/') + 1)..];
            if (!index.ByFile.TryGetValue(file, out var list2)) index.ByFile[file] = list2 = new();
            if (!list2.Any(x => x.Suffix == suffix && x.App.Id == app.Id)) list2.Add((suffix, app));
        }
        foreach (var l in index.ByFile.Values) l.Sort((x, y) => y.Suffix.Length.CompareTo(x.Suffix.Length));
        return index;
    }

    // ---- list download and cache ----

    static async Task<Index> LoadIndexAsync(CancellationToken ct)
    {
        var fresh = File.Exists(IndexFile) && DateTime.UtcNow - File.GetLastWriteTimeUtc(IndexFile) < RefreshAfter;
        if (!fresh)
        {
            try
            {
                using var stream = await Util.Http.GetStreamAsync(ListUrl, ct);
                using var doc = await JsonDocument.ParseAsync(stream, cancellationToken: ct);
                var built = BuildIndex(doc.RootElement);
                SaveIndex(built);
                return built;
            }
            catch when (File.Exists(IndexFile)) { /* offline: use the stale copy */ }
        }
        return ReadIndex();
    }

    // On disk: { "file.exe": [["suffix", "id", "name"], ...], ... }
    static void SaveIndex(Index index)
    {
        var root = new JsonObject();
        foreach (var (file, list) in index.ByFile)
            root[file] = new JsonArray(list.Select(x => (JsonNode)new JsonArray(x.Suffix, x.App.Id, x.App.Name)).ToArray());
        Directory.CreateDirectory(MainForm.DataDir);
        var tmp = IndexFile + ".tmp";
        File.WriteAllText(tmp, root.ToJsonString());
        File.Move(tmp, IndexFile, overwrite: true);
    }

    static Index ReadIndex()
    {
        using var doc = JsonDocument.Parse(File.ReadAllText(IndexFile));
        var index = new Index();
        var ids = new HashSet<string>();
        foreach (var f in doc.RootElement.EnumerateObject())
        {
            var list = new List<(string, App)>();
            foreach (var e in f.Value.EnumerateArray())
            {
                var app = new App(e[1].GetString()!, e[2].GetString()!);
                ids.Add(app.Id);
                list.Add((e[0].GetString()!, app));
            }
            index.ByFile[f.Name] = list;
        }
        index.AppCount = ids.Count;
        return index;
    }

    // ---- process paths without opening full handles ----

    const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, int pid);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool QueryFullProcessImageName(IntPtr h, uint flags, StringBuilder name, ref uint size);

    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr h);

    static string? GetProcessPath(int pid)
    {
        var h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if (h == IntPtr.Zero) return null;
        try
        {
            var sb = new StringBuilder(1024);
            uint size = (uint)sb.Capacity;
            return QueryFullProcessImageName(h, 0, sb, ref size) ? sb.ToString() : null;
        }
        finally { CloseHandle(h); }
    }
}
