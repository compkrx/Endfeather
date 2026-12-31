//! Rich Presence for the web client, compatible with arRPC
//! (https://github.com/OpenAsar/arrpc). Ported from RpcBridge.cs.
//!
//! Games and apps that show a Discord status talk to the desktop client over a named
//! pipe, \\.\pipe\discord-ipc-N. The web client has no such pipe, so Endfeather serves
//! one. Each activity a game sets is forwarded over a localhost WebSocket (port 1337)
//! to Endcord's "WebRichPresence (arRPC)" plugin, which shows it as your status.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    os::windows::io::FromRawHandle,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::ERROR_PIPE_CONNECTED,
        Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        },
    },
};

pub const WEBSOCKET_PORT: u16 = 1337;
pub const PLUGIN_NAME: &str = "WebRichPresence (arRPC)";

/// Pages allowed to receive activities. Anything else (another website open in a
/// browser, say) is refused, so it can't see what you're playing.
const ALLOWED_ORIGINS: &[&str] = &["https://discord.com", "https://ptb.discord.com", "https://canary.discord.com"];

pub fn is_allowed_origin(origin: Option<&str>) -> bool {
    origin.is_some_and(|o| ALLOWED_ORIGINS.iter().any(|a| a.eq_ignore_ascii_case(o.trim_end_matches('/'))))
}

#[derive(Default)]
struct Shared {
    clients: Mutex<HashMap<u64, TcpStream>>,
    /// socketId -> the last message sent for it, so a page that connects later catches up.
    last: Mutex<HashMap<String, String>>,
    next_id: AtomicU64,
    stop: AtomicBool,
}

impl Shared {
    fn broadcast(&self, socket_id: &str, activity: Option<&Value>, pid: Option<i64>) {
        let msg = json!({ "activity": activity, "pid": pid, "socketId": socket_id }).to_string();
        {
            let mut last = self.last.lock().unwrap();
            if activity.is_none() {
                last.remove(socket_id);
            } else {
                last.insert(socket_id.to_string(), msg.clone());
            }
        }
        let frame = ws_frame(0x1, msg.as_bytes());
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|_, s| s.write_all(&frame).is_ok());
    }
}

/// Reports activities found some other way (the game detector). Cheap to clone.
#[derive(Clone)]
pub struct Reporter(Arc<Shared>);

impl Reporter {
    pub fn report(&self, socket_id: &str, activity: Option<&Value>, pid: Option<i64>) {
        self.0.broadcast(socket_id, activity, pid);
    }
}

pub struct RpcBridge {
    shared: Arc<Shared>,
    pipe_name: Option<String>,
    websocket: bool,
}

impl RpcBridge {
    pub fn start() -> RpcBridge {
        let shared = Arc::new(Shared::default());
        let websocket = start_websocket(shared.clone());
        let pipe_name = start_pipes(shared.clone());
        crate::log::info(format!(
            "Rich Presence: pipe {}, WebSocket {}",
            pipe_name.as_deref().unwrap_or("none free"),
            if websocket { "on" } else { "port taken" }
        ));
        RpcBridge { shared, pipe_name, websocket }
    }

    #[cfg(test)]
    fn pipe_name(&self) -> Option<&str> {
        self.pipe_name.as_deref()
    }

    pub fn reporter(&self) -> Reporter {
        Reporter(self.shared.clone())
    }
}

impl Drop for RpcBridge {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Wake the blocking accepts so their threads see the stop flag.
        if self.websocket {
            let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], WEBSOCKET_PORT).into(), Duration::from_millis(300));
        }
        if let Some(name) = &self.pipe_name {
            let _ = File::open(format!(r"\\.\pipe\{name}"));
        }
        for (_, s) in self.shared.clients.lock().unwrap().drain() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

// ---------------- named pipe (game side) ----------------

fn create_pipe(name: &str, first: bool) -> Option<File> {
    let mut open = PIPE_ACCESS_DUPLEX;
    if first {
        open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    unsafe {
        let h = CreateNamedPipeW(
            &HSTRING::from(format!(r"\\.\pipe\{name}")),
            FILE_FLAGS_AND_ATTRIBUTES(open.0),
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            65536,
            65536,
            0,
            None,
        );
        if h.is_invalid() {
            None
        } else {
            Some(File::from_raw_handle(h.0 as _))
        }
    }
}

fn start_pipes(shared: Arc<Shared>) -> Option<String> {
    // The official client, if running, holds discord-ipc-0. Take the first free one.
    for i in 0..10 {
        let name = format!("discord-ipc-{i}");
        let Some(first) = create_pipe(&name, true) else { continue };
        let n = name.clone();
        std::thread::spawn(move || accept_loop(&n, first, shared));
        return Some(name);
    }
    None
}

fn accept_loop(name: &str, mut server: File, shared: Arc<Shared>) {
    use std::os::windows::io::AsRawHandle;
    loop {
        let handle = windows::Win32::Foundation::HANDLE(server.as_raw_handle() as _);
        let connected = unsafe { ConnectNamedPipe(handle, None) };
        let ok = connected.is_ok() || connected.as_ref().is_err_and(|e| e.code() == ERROR_PIPE_CONNECTED.to_hresult());
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        let next = loop {
            match create_pipe(name, false) {
                Some(p) => break p,
                None => {
                    std::thread::sleep(Duration::from_secs(1));
                    if shared.stop.load(Ordering::SeqCst) {
                        return;
                    }
                }
            }
        };
        let client = std::mem::replace(&mut server, next);
        if ok {
            let s = shared.clone();
            std::thread::spawn(move || handle_pipe_client(client, s));
        }
    }
}

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

fn handle_pipe_client(mut pipe: File, shared: Arc<Shared>) {
    let socket_id = (shared.next_id.fetch_add(1, Ordering::SeqCst) + 1).to_string();
    let mut client_id: Option<String> = None;
    let mut last_pid: Option<i64> = None;
    let mut sent = false;
    let _ = (|| -> std::io::Result<()> {
        while !shared.stop.load(Ordering::SeqCst) {
            let (op, body) = read_frame(&mut pipe)?;
            match op {
                OP_HANDSHAKE => {
                    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    client_id = v["client_id"].as_str().map(str::to_string);
                    write_frame(&mut pipe, OP_FRAME, &ready_payload())?;
                }
                OP_FRAME => {
                    let Ok(msg) = serde_json::from_str::<Value>(&body) else { continue };
                    let cmd = msg["cmd"].clone();
                    let nonce = msg["nonce"].clone();
                    let data = if cmd == "SET_ACTIVITY" {
                        let args = &msg["args"];
                        last_pid = args["pid"].as_i64();
                        let activity = build_activity(args.get("activity").filter(|a| a.is_object()), client_id.as_deref());
                        shared.broadcast(&socket_id, activity.as_ref(), last_pid);
                        sent = activity.is_some();
                        activity.unwrap_or(Value::Null)
                    } else {
                        Value::Null // SUBSCRIBE and friends: acknowledge, nothing to do.
                    };
                    let reply = json!({ "cmd": cmd, "data": data, "evt": null, "nonce": nonce });
                    write_frame(&mut pipe, OP_FRAME, &reply.to_string())?;
                }
                OP_PING => write_frame(&mut pipe, OP_PONG, &body)?,
                OP_CLOSE => return Ok(()),
                _ => {}
            }
        }
        Ok(())
    })();
    // The game closed: clear its status.
    if sent || shared.last.lock().unwrap().contains_key(&socket_id) {
        shared.broadcast(&socket_id, None, last_pid);
    }
}

fn read_frame(r: &mut impl Read) -> std::io::Result<(u32, String)> {
    let mut header = [0u8; 8];
    r.read_exact(&mut header)?;
    let op = u32::from_le_bytes(header[0..4].try_into().unwrap());
    let len = i32::from_le_bytes(header[4..8].try_into().unwrap());
    if !(0..=1 << 20).contains(&len) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut body = vec![0u8; len as usize];
    r.read_exact(&mut body)?;
    Ok((op, String::from_utf8_lossy(&body).into_owned()))
}

fn write_frame(w: &mut impl Write, op: u32, json: &str) -> std::io::Result<()> {
    let body = json.as_bytes();
    let mut buf = Vec::with_capacity(8 + body.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(body);
    w.write_all(&buf)?;
    w.flush()
}

/// What the desktop client answers a handshake with. SDKs only check it arrives; the
/// user is a placeholder, as in arRPC.
fn ready_payload() -> String {
    json!({
        "cmd": "DISPATCH",
        "evt": "READY",
        "nonce": null,
        "data": {
            "v": 1,
            "config": { "cdn_host": "cdn.discordapp.com", "api_endpoint": "//discord.com/api", "environment": "production" },
            "user": {
                "id": "1045800378228281345", "username": "endfeather", "discriminator": "0",
                "global_name": "Endfeather", "avatar": null, "bot": false, "flags": 0, "premium_type": 0
            }
        }
    })
    .to_string()
}

/// Turns an SDK SET_ACTIVITY into what Discord's client expects, the way arRPC does:
/// buttons become labels plus metadata.button_urls, second timestamps become ms.
pub fn build_activity(a: Option<&Value>, client_id: Option<&str>) -> Option<Value> {
    let mut act: Map<String, Value> = a?.as_object()?.clone();

    if let Some(Value::Object(ts)) = act.get_mut("timestamps") {
        for v in ts.values_mut() {
            if let Some(n) = v.as_f64() {
                if n > 0.0 && n < 1e11 {
                    *v = json!((n * 1000.0).floor() as i64); // seconds -> ms
                }
            }
        }
    }

    let mut meta = Map::new();
    if let Some(Value::Array(buttons)) = act.get("buttons").cloned() {
        let labels: Vec<Value> = buttons.iter().filter(|b| b.is_object()).map(|b| b["label"].clone()).collect();
        let urls: Vec<Value> = buttons.iter().filter(|b| b.is_object()).map(|b| b["url"].clone()).collect();
        act.insert("buttons".into(), Value::Array(labels));
        meta.insert("button_urls".into(), Value::Array(urls));
    }

    let instance = act.remove("instance").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut result = Map::new();
    result.insert("type".into(), json!(0));
    result.insert("metadata".into(), Value::Object(meta));
    result.insert("flags".into(), json!(if instance { 1 } else { 0 }));
    for (k, v) in act {
        result.insert(k, v);
    }
    result.insert("application_id".into(), json!(client_id)); // the SDK's own id wins
    Some(Value::Object(result))
}

// ---------------- WebSocket (page side) ----------------

fn start_websocket(shared: Arc<Shared>) -> bool {
    // Port taken: maybe a real arRPC, which serves the plugin then.
    let Ok(listener) = TcpListener::bind(("127.0.0.1", WEBSOCKET_PORT)) else { return false };
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if shared.stop.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(s) = stream {
                let sh = shared.clone();
                std::thread::spawn(move || handle_ws_client(s, sh));
            }
        }
    });
    true
}

fn handle_ws_client(mut tcp: TcpStream, shared: Arc<Shared>) {
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
    let Some(headers) = read_http_request(&mut tcp) else { return };
    let key = headers.get("sec-websocket-key");
    if key.is_none() || !is_allowed_origin(headers.get("origin").map(String::as_str)) {
        let _ = tcp.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let accept = websocket_accept(key.unwrap());
    let ok = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if tcp.write_all(ok.as_bytes()).is_err() {
        return;
    }
    let _ = tcp.set_read_timeout(None);

    let id = shared.next_id.fetch_add(1, Ordering::SeqCst) + 1;
    let Ok(mut writer) = tcp.try_clone() else { return };
    let _ = writer.set_write_timeout(Some(Duration::from_secs(2))); // a stuck page can't stall the others
    // Catch up on what's already playing, then register for new activities.
    {
        let last = shared.last.lock().unwrap();
        for msg in last.values() {
            let _ = writer.write_all(&ws_frame(0x1, msg.as_bytes()));
        }
    }
    shared.clients.lock().unwrap().insert(id, writer);
    let _ = read_until_closed(&mut tcp, &shared, id);
    if let Some(s) = shared.clients.lock().unwrap().remove(&id) {
        let _ = s.shutdown(Shutdown::Both);
    }
}

fn read_http_request(s: &mut TcpStream) -> Option<HashMap<String, String>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while buf.len() < 8192 {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        let Some(end) = text.find("\r\n\r\n") else { continue };
        let mut lines = text[..end].split("\r\n");
        if !lines.next()?.starts_with("GET ") {
            return None;
        }
        return Some(
            lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                .collect(),
        );
    }
    None
}

pub fn websocket_accept(key: &str) -> String {
    let digest = Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    base64(&digest)
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A server-to-client frame: unmasked, final.
fn ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0x80 | opcode];
    let len = payload.len();
    if len < 126 {
        f.push(len as u8);
    } else if len <= u16::MAX as usize {
        f.push(126);
        f.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        f.push(127);
        f.extend_from_slice(&(len as u64).to_be_bytes());
    }
    f.extend_from_slice(payload);
    f
}

/// Reads frames only to answer pings and notice the close.
fn read_until_closed(s: &mut TcpStream, shared: &Shared, id: u64) -> std::io::Result<()> {
    loop {
        let mut head = [0u8; 2];
        s.read_exact(&mut head)?;
        let opcode = head[0] & 0x0F;
        let masked = head[1] & 0x80 != 0;
        let mut len = (head[1] & 0x7F) as u64;
        if len == 126 {
            let mut b = [0u8; 2];
            s.read_exact(&mut b)?;
            len = u16::from_be_bytes(b) as u64;
        } else if len == 127 {
            let mut b = [0u8; 8];
            s.read_exact(&mut b)?;
            len = u64::from_be_bytes(b);
        }
        if len > 1 << 20 {
            return Ok(());
        }
        let mut mask = [0u8; 4];
        if masked {
            s.read_exact(&mut mask)?;
        }
        let mut payload = vec![0u8; len as usize];
        s.read_exact(&mut payload)?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        let reply = match opcode {
            0x8 => Some(ws_frame(0x8, &[])), // close
            0x9 => Some(ws_frame(0xA, &payload)), // ping -> pong
            _ => None,
        };
        if let Some(r) = reply {
            if let Some(w) = shared.clients.lock().unwrap().get_mut(&id) {
                let _ = w.write_all(&r);
            }
        }
        if opcode == 0x8 {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_buttons_and_second_timestamps() {
        let input: Value = serde_json::from_str(
            r#"{"details":"d","timestamps":{"start":1700000000},"instance":true,
                "buttons":[{"label":"Site","url":"https://example.com"}]}"#,
        )
        .unwrap();
        let a = build_activity(Some(&input), Some("123")).unwrap();
        assert_eq!(a["application_id"], "123");
        assert_eq!(a["timestamps"]["start"], 1_700_000_000_000i64);
        assert_eq!(a["buttons"][0], "Site");
        assert_eq!(a["metadata"]["button_urls"][0], "https://example.com");
        assert_eq!(a["flags"], 1);
        assert!(a.get("instance").is_none());
    }

    #[test]
    fn keeps_millisecond_timestamps() {
        let input: Value = serde_json::from_str(r#"{"timestamps":{"end":1700000000123}}"#).unwrap();
        let a = build_activity(Some(&input), Some("1")).unwrap();
        assert_eq!(a["timestamps"]["end"], 1_700_000_000_123i64);
    }

    #[test]
    fn null_clears() {
        assert!(build_activity(None, Some("1")).is_none());
    }

    #[test]
    fn origins() {
        assert!(is_allowed_origin(Some("https://discord.com")));
        assert!(is_allowed_origin(Some("https://canary.discord.com/")));
        assert!(!is_allowed_origin(Some("https://evil.example")));
        assert!(!is_allowed_origin(Some("https://discord.com.evil.example")));
        assert!(!is_allowed_origin(Some("null")));
        assert!(!is_allowed_origin(None));
    }

    #[test]
    fn websocket_accept_matches_rfc6455() {
        // The example in RFC 6455 section 1.3.
        assert_eq!(websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    /// Reads one server frame's text from a WebSocket.
    fn read_ws_text(s: &mut TcpStream) -> String {
        let mut head = [0u8; 2];
        s.read_exact(&mut head).unwrap();
        let mut len = (head[1] & 0x7F) as usize;
        if len == 126 {
            let mut b = [0u8; 2];
            s.read_exact(&mut b).unwrap();
            len = u16::from_be_bytes(b) as usize;
        }
        let mut body = vec![0u8; len];
        s.read_exact(&mut body).unwrap();
        String::from_utf8(body).unwrap()
    }

    fn ws_connect(origin: &str) -> (TcpStream, String) {
        let mut s = TcpStream::connect(("127.0.0.1", WEBSOCKET_PORT)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            s,
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:1337\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nOrigin: {origin}\r\n\r\n"
        )
        .unwrap();
        let mut resp = Vec::new();
        let mut b = [0u8; 1];
        while !resp.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
            resp.push(b[0]);
        }
        (s, String::from_utf8_lossy(&resp).into_owned())
    }

    /// A game sets an activity over the pipe; the page gets it over the WebSocket,
    /// and it's cleared when the game goes away. Skipped if Endfeather is running
    /// (it holds port 1337).
    #[test]
    fn game_to_page_end_to_end() {
        if TcpListener::bind(("127.0.0.1", WEBSOCKET_PORT)).is_err() {
            eprintln!("port 1337 in use; skipping");
            return;
        }
        let bridge = RpcBridge::start();
        let pipe_name = bridge.pipe_name().expect("a free discord-ipc pipe").to_string();

        let (_evil, resp) = ws_connect("https://evil.example");
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");

        let (mut page, resp) = ws_connect("https://discord.com");
        assert!(resp.starts_with("HTTP/1.1 101"), "{resp}");
        assert!(resp.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        let mut game = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\{pipe_name}")).unwrap();
        write_frame(&mut game, OP_HANDSHAKE, r#"{"v":1,"client_id":"42"}"#).unwrap();
        let (op, ready) = read_frame(&mut game).unwrap();
        assert_eq!(op, OP_FRAME);
        assert!(ready.contains("\"READY\""));

        write_frame(
            &mut game,
            OP_FRAME,
            r#"{"cmd":"SET_ACTIVITY","nonce":"n1","args":{"pid":1234,"activity":{"details":"Testing","timestamps":{"start":1700000000}}}}"#,
        )
        .unwrap();
        let (_, reply) = read_frame(&mut game).unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["nonce"], "n1");
        assert_eq!(reply["data"]["application_id"], "42");

        let msg: Value = serde_json::from_str(&read_ws_text(&mut page)).unwrap();
        assert_eq!(msg["activity"]["details"], "Testing");
        assert_eq!(msg["activity"]["timestamps"]["start"], 1_700_000_000_000i64);
        assert_eq!(msg["pid"], 1234);

        // A page that connects now catches up on what's playing.
        let (mut late, _) = ws_connect("https://ptb.discord.com");
        let caught: Value = serde_json::from_str(&read_ws_text(&mut late)).unwrap();
        assert_eq!(caught["activity"]["details"], "Testing");

        drop(game);
        let cleared: Value = serde_json::from_str(&read_ws_text(&mut page)).unwrap();
        assert!(cleared["activity"].is_null());
        assert_eq!(cleared["socketId"], msg["socketId"]);

        drop(bridge);
        // Port 1337 is free again once the bridge is off.
        std::thread::sleep(Duration::from_millis(300));
        assert!(TcpListener::bind(("127.0.0.1", WEBSOCKET_PORT)).is_ok());
    }

    #[test]
    fn frames() {
        assert_eq!(ws_frame(1, b"hi"), vec![0x81, 2, b'h', b'i']);
        assert_eq!(&ws_frame(1, &[0; 200])[..4], &[0x81, 126, 0, 200]);
        let mut buf = Vec::new();
        write_frame(&mut buf, OP_FRAME, "{}").unwrap();
        assert_eq!(read_frame(&mut buf.as_slice()).unwrap(), (OP_FRAME, "{}".to_string()));
    }
}
