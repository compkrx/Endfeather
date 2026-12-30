using System;
using System.Buffers.Binary;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;

namespace Endfeather;

// Rich Presence for the web client, compatible with arRPC
// (https://github.com/OpenAsar/arrpc).
//
// Games and apps that show a Discord status talk to the desktop client over a
// named pipe, \\.\pipe\discord-ipc-N. The web client has no such pipe, so
// Endfeather serves one. Each activity a game sets is forwarded over a localhost
// WebSocket (port 1337) to Endcord's "WebRichPresence (arRPC)" plugin, which
// shows it as your status.
sealed class RpcBridge : IDisposable
{
    public const int WebSocketPort = 1337;

    // Pages allowed to receive activities. Anything else (another website open in a
    // browser, say) is refused, so it can't see what you're playing.
    static readonly string[] AllowedOrigins =
        { "https://discord.com", "https://ptb.discord.com", "https://canary.discord.com" };

    readonly CancellationTokenSource _cts = new();
    readonly ConcurrentDictionary<int, WsClient> _wsClients = new();
    readonly ConcurrentDictionary<string, string> _lastActivity = new(); // socketId -> last JSON sent
    TcpListener? _listener;
    int _nextId;

    public string? PipeName { get; private set; }
    public bool WebSocketRunning => _listener != null;

    public void Start()
    {
        StartWebSocket();
        StartPipes();
    }

    public void Dispose()
    {
        _cts.Cancel();
        try { _listener?.Stop(); } catch { }
        foreach (var c in _wsClients.Values) c.Dispose();
    }

    // ---------------- named pipe (game side) ----------------

    void StartPipes()
    {
        // The official client, if running, holds discord-ipc-0. Take the first free one.
        for (int i = 0; i < 10; i++)
        {
            var name = $"discord-ipc-{i}";
            NamedPipeServerStream first;
            try
            {
                first = new NamedPipeServerStream(name, PipeDirection.InOut,
                    NamedPipeServerStream.MaxAllowedServerInstances, PipeTransmissionMode.Byte,
                    PipeOptions.Asynchronous | PipeOptions.FirstPipeInstance);
            }
            catch (IOException) { continue; } // taken
            catch (UnauthorizedAccessException) { continue; }
            PipeName = name;
            _ = AcceptLoop(name, first);
            return;
        }
    }

    async Task AcceptLoop(string name, NamedPipeServerStream server)
    {
        while (!_cts.IsCancellationRequested)
        {
            try
            {
                await server.WaitForConnectionAsync(_cts.Token);
                var connected = server;
                _ = Task.Run(() => HandlePipeClient(connected));
                server = new NamedPipeServerStream(name, PipeDirection.InOut,
                    NamedPipeServerStream.MaxAllowedServerInstances, PipeTransmissionMode.Byte, PipeOptions.Asynchronous);
            }
            catch (OperationCanceledException) { server.Dispose(); return; }
            catch
            {
                server.Dispose();
                try
                {
                    await Task.Delay(1000, _cts.Token);
                    server = new NamedPipeServerStream(name, PipeDirection.InOut,
                        NamedPipeServerStream.MaxAllowedServerInstances, PipeTransmissionMode.Byte, PipeOptions.Asynchronous);
                }
                catch { return; }
            }
        }
    }

    enum Op { Handshake = 0, Frame = 1, Close = 2, Ping = 3, Pong = 4 }

    async Task HandlePipeClient(NamedPipeServerStream pipe)
    {
        var socketId = Interlocked.Increment(ref _nextId).ToString();
        string? clientId = null;
        int? lastPid = null;
        try
        {
            using (pipe)
            {
                while (!_cts.IsCancellationRequested && pipe.IsConnected)
                {
                    var (op, body) = await ReadFrame(pipe, _cts.Token);
                    switch (op)
                    {
                        case Op.Handshake:
                            clientId = JsonNode.Parse(body)?["client_id"]?.GetValue<string>();
                            await WriteFrame(pipe, Op.Frame, ReadyPayload(), _cts.Token);
                            break;

                        case Op.Frame:
                            var msg = JsonNode.Parse(body) as JsonObject;
                            if (msg == null) break;
                            var cmd = msg["cmd"]?.GetValue<string>();
                            var nonce = msg["nonce"]?.DeepClone();
                            if (cmd == "SET_ACTIVITY")
                            {
                                var args = msg["args"] as JsonObject;
                                lastPid = args?["pid"]?.GetValue<int>();
                                var activity = BuildActivity(args?["activity"] as JsonObject, clientId);
                                Broadcast(socketId, activity, lastPid);
                                var reply = new JsonObject
                                {
                                    ["cmd"] = cmd,
                                    ["data"] = activity?.DeepClone(),
                                    ["evt"] = null,
                                    ["nonce"] = nonce,
                                };
                                await WriteFrame(pipe, Op.Frame, reply.ToJsonString(), _cts.Token);
                            }
                            else
                            {
                                // SUBSCRIBE and friends: acknowledge, nothing to do.
                                var reply = new JsonObject { ["cmd"] = cmd, ["data"] = null, ["evt"] = null, ["nonce"] = nonce };
                                await WriteFrame(pipe, Op.Frame, reply.ToJsonString(), _cts.Token);
                            }
                            break;

                        case Op.Ping:
                            await WriteFrame(pipe, Op.Pong, body, _cts.Token);
                            break;

                        case Op.Close:
                            return;
                    }
                }
            }
        }
        catch { /* client went away or sent garbage */ }
        finally
        {
            // The game closed: clear its status.
            if (_lastActivity.ContainsKey(socketId)) Broadcast(socketId, null, lastPid);
        }
    }

    static async Task<(Op op, string body)> ReadFrame(Stream s, CancellationToken ct)
    {
        var header = new byte[8];
        await s.ReadExactlyAsync(header, ct);
        var op = (Op)BinaryPrimitives.ReadInt32LittleEndian(header.AsSpan(0, 4));
        var len = BinaryPrimitives.ReadInt32LittleEndian(header.AsSpan(4, 4));
        if (len is < 0 or > 1 << 20) throw new InvalidDataException("Frame too large.");
        var body = new byte[len];
        await s.ReadExactlyAsync(body, ct);
        return (op, Encoding.UTF8.GetString(body));
    }

    static async Task WriteFrame(Stream s, Op op, string json, CancellationToken ct)
    {
        var body = Encoding.UTF8.GetBytes(json);
        var buf = new byte[8 + body.Length];
        BinaryPrimitives.WriteInt32LittleEndian(buf.AsSpan(0, 4), (int)op);
        BinaryPrimitives.WriteInt32LittleEndian(buf.AsSpan(4, 4), body.Length);
        body.CopyTo(buf, 8);
        await s.WriteAsync(buf, ct);
        await s.FlushAsync(ct);
    }

    // What the desktop client answers a handshake with. SDKs only check it arrives;
    // the user here is a placeholder, as in arRPC.
    static string ReadyPayload() => new JsonObject
    {
        ["cmd"] = "DISPATCH",
        ["evt"] = "READY",
        ["nonce"] = null,
        ["data"] = new JsonObject
        {
            ["v"] = 1,
            ["config"] = new JsonObject
            {
                ["cdn_host"] = "cdn.discordapp.com",
                ["api_endpoint"] = "//discord.com/api",
                ["environment"] = "production",
            },
            ["user"] = new JsonObject
            {
                ["id"] = "1045800378228281345",
                ["username"] = "endfeather",
                ["discriminator"] = "0",
                ["global_name"] = "Endfeather",
                ["avatar"] = null,
                ["bot"] = false,
                ["flags"] = 0,
                ["premium_type"] = 0,
            },
        },
    }.ToJsonString();

    // Turns an SDK SET_ACTIVITY into what Discord's client expects, the way arRPC does:
    // buttons become labels plus metadata.button_urls, second timestamps become ms.
    public static JsonObject? BuildActivity(JsonObject? a, string? clientId)
    {
        if (a == null) return null;
        var act = (JsonObject)a.DeepClone();

        if (act["timestamps"] is JsonObject ts)
        {
            foreach (var key in ts.Select(kv => kv.Key).ToList())
            {
                if (ts[key] is JsonValue v && v.TryGetValue<double>(out var n) && n > 0 && n < 1e11)
                    ts[key] = (long)Math.Floor(n * 1000); // seconds -> ms
            }
        }

        var meta = new JsonObject();
        if (act["buttons"] is JsonArray buttons)
        {
            var labels = new JsonArray();
            var urls = new JsonArray();
            foreach (var b in buttons.OfType<JsonObject>())
            {
                labels.Add(b["label"]?.GetValue<string>());
                urls.Add(b["url"]?.GetValue<string>());
            }
            act["buttons"] = labels;
            meta["button_urls"] = urls;
        }

        bool instance = act["instance"] is JsonValue iv && iv.TryGetValue<bool>(out var ib) && ib;
        act.Remove("instance");

        var result = new JsonObject
        {
            ["application_id"] = clientId,
            ["type"] = 0,
            ["metadata"] = meta,
            ["flags"] = instance ? 1 : 0,
        };
        foreach (var kv in act) result[kv.Key] = kv.Value?.DeepClone();
        result["application_id"] = clientId; // the SDK's own id wins
        return result;
    }

    // For activities found some other way (the game detector).
    public void Report(string socketId, JsonObject? activity, int? pid) => Broadcast(socketId, activity, pid);

    void Broadcast(string socketId, JsonObject? activity, int? pid)
    {
        var msg = new JsonObject
        {
            ["activity"] = activity?.DeepClone(),
            ["pid"] = pid,
            ["socketId"] = socketId,
        }.ToJsonString();
        if (activity == null) _lastActivity.TryRemove(socketId, out _);
        else _lastActivity[socketId] = msg;
        foreach (var c in _wsClients.Values) c.TrySend(msg);
    }

    // ---------------- WebSocket (page side) ----------------

    void StartWebSocket()
    {
        try
        {
            var l = new TcpListener(IPAddress.Loopback, WebSocketPort);
            l.Start();
            _listener = l;
            _ = Task.Run(WsAcceptLoop);
        }
        catch (SocketException) { /* port taken, maybe by a real arRPC; it serves the plugin then */ }
    }

    async Task WsAcceptLoop()
    {
        while (!_cts.IsCancellationRequested)
        {
            TcpClient tcp;
            try { tcp = await _listener!.AcceptTcpClientAsync(_cts.Token); }
            catch { return; }
            _ = Task.Run(() => HandleWsClient(tcp));
        }
    }

    async Task HandleWsClient(TcpClient tcp)
    {
        int id = Interlocked.Increment(ref _nextId);
        WsClient? client = null;
        try
        {
            tcp.NoDelay = true;
            var stream = tcp.GetStream();
            var request = await ReadHttpRequest(stream, _cts.Token);
            if (request == null) { tcp.Dispose(); return; }

            var key = request.GetValueOrDefault("sec-websocket-key");
            var origin = request.GetValueOrDefault("origin");
            if (key == null || !IsAllowedOrigin(origin))
            {
                var deny = Encoding.ASCII.GetBytes("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                await stream.WriteAsync(deny, _cts.Token);
                tcp.Dispose();
                return;
            }

            var accept = Convert.ToBase64String(SHA1.HashData(
                Encoding.ASCII.GetBytes(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")));
            var ok = Encoding.ASCII.GetBytes(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
                $"Sec-WebSocket-Accept: {accept}\r\n\r\n");
            await stream.WriteAsync(ok, _cts.Token);

            client = new WsClient(tcp);
            _wsClients[id] = client;
            foreach (var msg in _lastActivity.Values) client.TrySend(msg); // catch up

            await client.ReadUntilClosed(_cts.Token);
        }
        catch { }
        finally
        {
            _wsClients.TryRemove(id, out _);
            client?.Dispose();
            tcp.Dispose();
        }
    }

    public static bool IsAllowedOrigin(string? origin) =>
        origin != null && AllowedOrigins.Contains(origin.TrimEnd('/'), StringComparer.OrdinalIgnoreCase);

    static async Task<Dictionary<string, string>?> ReadHttpRequest(NetworkStream s, CancellationToken ct)
    {
        var buf = new byte[8192];
        int total = 0;
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(5));
        while (total < buf.Length)
        {
            int n = await s.ReadAsync(buf.AsMemory(total), timeout.Token);
            if (n == 0) return null;
            total += n;
            var text = Encoding.ASCII.GetString(buf, 0, total);
            int end = text.IndexOf("\r\n\r\n", StringComparison.Ordinal);
            if (end < 0) continue;
            var lines = text[..end].Split("\r\n");
            if (!lines[0].StartsWith("GET ", StringComparison.Ordinal)) return null;
            var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var line in lines.Skip(1))
            {
                int colon = line.IndexOf(':');
                if (colon > 0) headers[line[..colon].Trim().ToLowerInvariant()] = line[(colon + 1)..].Trim();
            }
            return headers;
        }
        return null;
    }

    // One page connection. Sends text frames; reads only to answer pings and notice close.
    sealed class WsClient : IDisposable
    {
        readonly TcpClient _tcp;
        readonly NetworkStream _s;
        readonly SemaphoreSlim _writeLock = new(1, 1);

        public WsClient(TcpClient tcp) { _tcp = tcp; _s = tcp.GetStream(); }

        public void TrySend(string text) => _ = SendFrame(0x1, Encoding.UTF8.GetBytes(text));

        async Task SendFrame(byte opcode, byte[] payload)
        {
            await _writeLock.WaitAsync();
            try
            {
                var header = new List<byte> { (byte)(0x80 | opcode) };
                if (payload.Length < 126) header.Add((byte)payload.Length);
                else if (payload.Length <= ushort.MaxValue)
                {
                    header.Add(126);
                    header.Add((byte)(payload.Length >> 8));
                    header.Add((byte)payload.Length);
                }
                else
                {
                    header.Add(127);
                    for (int i = 7; i >= 0; i--) header.Add((byte)((long)payload.Length >> (8 * i)));
                }
                await _s.WriteAsync(header.ToArray());
                await _s.WriteAsync(payload);
            }
            catch { /* connection gone; the read loop cleans up */ }
            finally { _writeLock.Release(); }
        }

        public async Task ReadUntilClosed(CancellationToken ct)
        {
            var head = new byte[2];
            while (!ct.IsCancellationRequested)
            {
                await _s.ReadExactlyAsync(head, ct);
                int opcode = head[0] & 0x0F;
                bool masked = (head[1] & 0x80) != 0;
                long len = head[1] & 0x7F;
                if (len == 126) { var b = new byte[2]; await _s.ReadExactlyAsync(b, ct); len = (b[0] << 8) | b[1]; }
                else if (len == 127) { var b = new byte[8]; await _s.ReadExactlyAsync(b, ct); len = (long)BinaryPrimitives.ReadUInt64BigEndian(b); }
                if (len > 1 << 20) return;
                var mask = new byte[4];
                if (masked) await _s.ReadExactlyAsync(mask, ct);
                var payload = new byte[len];
                await _s.ReadExactlyAsync(payload, ct);
                if (masked) for (int i = 0; i < payload.Length; i++) payload[i] ^= mask[i % 4];

                if (opcode == 0x8) { await SendFrame(0x8, Array.Empty<byte>()); return; } // close
                if (opcode == 0x9) await SendFrame(0xA, payload);                            // ping -> pong
            }
        }

        public void Dispose()
        {
            try { _tcp.Dispose(); } catch { }
        }
    }
}
