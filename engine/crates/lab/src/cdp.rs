//! Fresh-profile headless Chrome driver speaking CDP over localhost WebSocket (never port 9222).

use crate::base64;
use crate::sha1;
use anvil_types::{Error, ErrorKind, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_WS_FRAME_BYTES: usize = 32 * 1024 * 1024;
static PROFILE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct CaptureResult {
    pub png: Vec<u8>,
    pub visible_text: String,
}

#[derive(Debug, Clone)]
pub struct ChromeOptions {
    pub binary: String,
    pub width: u32,
    pub height: u32,
    pub timeout_ms: u64,
    pub settle_ms: u64,
}

impl Default for ChromeOptions {
    fn default() -> Self {
        Self {
            binary: find_chrome_binary(),
            width: 1280,
            height: 720,
            timeout_ms: 30_000,
            settle_ms: 250,
        }
    }
}

pub fn find_chrome_binary() -> String {
    for candidate in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"] {
        if Command::new("which")
            .arg(candidate)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return candidate.to_string();
        }
    }
    "google-chrome".to_string()
}

pub struct TempProfile {
    path: PathBuf,
}

impl TempProfile {
    pub fn new(prefix: &str) -> Result<Self> {
        let seq = PROFILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("{prefix}-{pid}-{ts}-{seq}"));
        std::fs::create_dir_all(&path)
            .map_err(|e| Error::new(ErrorKind::Io, format!("create temp dir: {e}")))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct WsClient {
    stream: TcpStream,
    next_id: u64,
    mask_seed: u64,
}

impl WsClient {
    fn connect(ws_url: &str, timeout: Duration) -> Result<Self> {
        let rest = ws_url
            .strip_prefix("ws://")
            .ok_or_else(|| Error::new(ErrorKind::Parse, format!("expected ws:// URL, got {ws_url}")))?;
        let (host_port, path) = match rest.split_once('/') {
            Some((hp, p)) => (hp, format!("/{p}")),
            None => (rest, "/".to_string()),
        };
        let addr: SocketAddr = host_port
            .parse()
            .map_err(|e| Error::new(ErrorKind::Parse, format!("bad ws addr {host_port}: {e}")))?;
        if addr.port() == 9222 {
            return Err(Error::new(
                ErrorKind::Blocked,
                "refusing to connect to port 9222",
            ));
        }
        let mut stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| Error::new(ErrorKind::Connect, format!("ws connect {addr}: {e}")))?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let _ = stream.set_nodelay(true);

        let key_raw = format!(
            "anvil-lab-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let key = base64::encode(&key_raw.as_bytes()[..16]);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| Error::new(ErrorKind::Io, format!("ws handshake send: {e}")))?;
        stream
            .flush()
            .map_err(|e| Error::new(ErrorKind::Io, format!("ws handshake flush: {e}")))?;

        let mut reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|e| Error::new(ErrorKind::Io, format!("ws clone: {e}")))?,
        );
        let mut status_line = String::new();
        reader
            .read_line(&mut status_line)
            .map_err(|e| Error::new(ErrorKind::Io, format!("ws handshake read: {e}")))?;
        if !status_line.contains(" 101 ") {
            return Err(Error::new(
                ErrorKind::Connect,
                format!("ws handshake failed: {}", status_line.trim()),
            ));
        }
        let expected_accept = base64::encode(&sha1::digest(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ));
        let mut accept_ok = false;
        loop {
            let mut line = String::new();
            let n = reader
                .read_line(&mut line)
                .map_err(|e| Error::new(ErrorKind::Io, format!("ws header read: {e}")))?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == expected_accept {
                    accept_ok = true;
                }
            }
        }
        if !accept_ok {
            return Err(Error::new(
                ErrorKind::Connect,
                "ws Sec-WebSocket-Accept mismatch",
            ));
        }
        // Keep the buffered stream wrapper? Only unconsumed bytes can follow; re-read from reader via raw?
        // CDP sends nothing before our first command, so using stream directly is clean.
        Ok(Self {
            stream,
            next_id: 1,
            mask_seed: 0x9E37_79B9_7F4A_7C15,
        })
    }

    fn next_mask(&mut self) -> [u8; 4] {
        self.mask_seed = self
            .mask_seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.mask_seed >> 32).to_le_bytes()[..4].try_into().unwrap()
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = self.next_mask();
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        self.stream
            .write_all(&frame)
            .map_err(|e| Error::new(ErrorKind::Io, format!("ws write: {e}")))?;
        self.stream
            .flush()
            .map_err(|e| Error::new(ErrorKind::Io, format!("ws flush: {e}")))
    }

    fn read_exact_bytes(&mut self, buf: &mut [u8]) -> Result<()> {
        self.stream
            .read_exact(buf)
            .map_err(|e| Error::new(ErrorKind::Timeout, format!("ws read: {e}")))
    }

    fn read_text_message(&mut self) -> Result<String> {
        let mut message = Vec::new();
        let mut started = false;
        loop {
            let mut hdr = [0u8; 2];
            self.read_exact_bytes(&mut hdr)?;
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0F;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7F) as u64;
            if len == 126 {
                let mut ext = [0u8; 2];
                self.read_exact_bytes(&mut ext)?;
                len = u16::from_be_bytes(ext) as u64;
            } else if len == 127 {
                let mut ext = [0u8; 8];
                self.read_exact_bytes(&mut ext)?;
                len = u64::from_be_bytes(ext);
            }
            if len as usize > MAX_WS_FRAME_BYTES || message.len().saturating_add(len as usize) > MAX_WS_FRAME_BYTES {
                return Err(Error::new(ErrorKind::Memory, "ws frame exceeds limit"));
            }
            let mask = if masked {
                let mut m = [0u8; 4];
                self.read_exact_bytes(&mut m)?;
                Some(m)
            } else {
                None
            };
            let mut payload = vec![0u8; len as usize];
            if len > 0 {
                self.read_exact_bytes(&mut payload)?;
            }
            if let Some(m) = mask {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i & 3];
                }
            }
            match opcode {
                0x08 => {
                    return Err(Error::new(ErrorKind::Connect, "ws closed by Chrome"));
                }
                0x09 => {
                    // Ping -> reply with Pong
                    self.write_frame(0x0A, &payload)?;
                    continue;
                }
                0x0A => continue,
                0x01 | 0x02 => {
                    started = true;
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|e| Error::new(ErrorKind::Parse, format!("ws utf8: {e}")));
                    }
                }
                0x00 if started => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|e| Error::new(ErrorKind::Parse, format!("ws utf8: {e}")));
                    }
                }
                _ => {
                    return Err(Error::new(
                        ErrorKind::Parse,
                        format!("unexpected ws opcode {opcode}"),
                    ));
                }
            }
        }
    }

    fn call(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({ "id": id, "method": method, "params": params }).to_string();
        self.write_frame(0x01, payload.as_bytes())?;
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(Error::new(
                    ErrorKind::Timeout,
                    format!("CDP call {method} timed out"),
                ));
            }
            let _ = self.stream.set_read_timeout(Some(rem));
            let text = self.read_text_message()?;
            let v: Value = serde_json::from_str(&text)
                .map_err(|e| Error::new(ErrorKind::Parse, format!("CDP json: {e}")))?;
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(Error::new(
                        ErrorKind::Other,
                        format!("CDP {method} error: {err}"),
                    ));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn wait_event(&mut self, name: &str, deadline: Instant) -> Result<Value> {
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(Error::new(
                    ErrorKind::Timeout,
                    format!("waiting for CDP event {name} timed out"),
                ));
            }
            let _ = self.stream.set_read_timeout(Some(rem));
            let text = self.read_text_message()?;
            let v: Value = serde_json::from_str(&text)
                .map_err(|e| Error::new(ErrorKind::Parse, format!("CDP json: {e}")))?;
            if v.get("method").and_then(Value::as_str) == Some(name) {
                return Ok(v.get("params").cloned().unwrap_or(Value::Null));
            }
        }
    }
}

fn http_get_localhost(port: u16, path: &str, timeout: Duration) -> Result<String> {
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| Error::new(ErrorKind::Connect, format!("http connect {addr}: {e}")))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| Error::new(ErrorKind::Io, format!("http write: {e}")))?;

    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = stream
            .read(&mut buf)
            .map_err(|e| Error::new(ErrorKind::Io, format!("http read: {e}")))?;
        if n == 0 {
            return Err(Error::new(ErrorKind::Parse, "unexpected EOF reading Chrome HTTP header"));
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 64 * 1024 {
            return Err(Error::new(ErrorKind::Memory, "Chrome HTTP header too large"));
        }
    };
    let head = String::from_utf8_lossy(&raw[..header_end - 4]);
    let content_len = head.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        if k.trim().eq_ignore_ascii_case("content-length") {
            v.trim().parse::<usize>().ok()
        } else {
            None
        }
    });
    let mut body = raw[header_end..].to_vec();
    if let Some(len) = content_len {
        while body.len() < len {
            let n = stream
                .read(&mut buf)
                .map_err(|e| Error::new(ErrorKind::Io, format!("http body read: {e}")))?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n]);
        }
        body.truncate(len);
    } else {
        let _ = stream.read_to_end(&mut body);
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn wait_for_page_ws(port: u16, deadline: Instant) -> Result<String> {
    if port == 9222 {
        return Err(Error::new(
            ErrorKind::Blocked,
            "refusing to use Chrome debugging port 9222",
        ));
    }
    loop {
        if Instant::now() >= deadline {
            return Err(Error::new(
                ErrorKind::Timeout,
                "timed out finding Chrome page target",
            ));
        }
        if let Ok(body) = http_get_localhost(port, "/json/list", Duration::from_secs(2)) {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&body) {
                for item in items {
                    if item.get("type").and_then(Value::as_str) == Some("page") {
                        if let Some(ws) = item.get("webSocketDebuggerUrl").and_then(Value::as_str) {
                            return Ok(ws.to_string());
                        }
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn capture_page(url: &str, opts: &ChromeOptions) -> Result<CaptureResult> {
    let profile = TempProfile::new("anvil-lab-chrome")?;
    let deadline = Instant::now() + Duration::from_millis(opts.timeout_ms);

    let mut cmd = Command::new(&opts.binary);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--disable-dev-shm-usage",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-sync",
        "--mute-audio",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-default-apps",
        "--hide-scrollbars",
        "--force-device-scale-factor=1",
        "--force-color-profile=srgb",
        "--remote-debugging-port=0",
    ])
    .arg(format!("--user-data-dir={}", profile.path().display()))
    .arg(format!("--window-size={},{}", opts.width, opts.height))
    .arg("about:blank")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| Error::new(ErrorKind::Io, format!("spawn '{}': {e}", opts.binary)))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| Error::new(ErrorKind::Io, "missing Chrome stderr"))?;
    let _guard = ChildGuard(child);

    let (tx, rx) = mpsc::channel::<Result<u16>>();
    thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(|l| l.ok()) {
            if let Some(pos) = line.find("ws://127.0.0.1:") {
                let tail = &line[pos + "ws://127.0.0.1:".len()..];
                let port_str: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(port) = port_str.parse::<u16>() {
                    let _ = tx.send(Ok(port));
                    return;
                }
            }
        }
        let _ = tx.send(Err(Error::new(
            ErrorKind::Connect,
            "Chrome exited before printing DevTools URL",
        )));
    });

    let wait = deadline.saturating_duration_since(Instant::now());
    let port = rx
        .recv_timeout(wait)
        .map_err(|_| Error::new(ErrorKind::Timeout, "timed out waiting for Chrome DevTools port"))??;

    let ws_url = wait_for_page_ws(port, deadline)?;
    let mut ws = WsClient::connect(&ws_url, deadline.saturating_duration_since(Instant::now()))?;

    ws.call("Page.enable", json!({}), deadline)?;
    ws.call("Runtime.enable", json!({}), deadline)?;
    ws.call(
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": opts.width,
            "height": opts.height,
            "deviceScaleFactor": 1,
            "mobile": false,
        }),
        deadline,
    )?;

    ws.call("Page.navigate", json!({ "url": url }), deadline)?;
    ws.wait_event("Page.loadEventFired", deadline)?;

    // Wait for fonts and microtasks/fetches to settle before capturing.
    let settle_js = format!(
        "(async () => {{ try {{ await Promise.race([document.fonts.ready, new Promise(r => setTimeout(r, 2000))]); }} catch (_) {{}} await new Promise(r => setTimeout(r, {})); await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))); return true; }})()",
        opts.settle_ms
    );
    let _ = ws.call(
        "Runtime.evaluate",
        json!({
            "expression": settle_js,
            "awaitPromise": true,
            "returnByValue": true,
        }),
        deadline,
    );

    let shot = ws.call(
        "Page.captureScreenshot",
        json!({
            "format": "png",
            "fromSurface": true,
        }),
        deadline,
    )?;
    let b64 = shot
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new(ErrorKind::Parse, "CDP screenshot missing base64 data"))?;
    let png = base64::decode(b64)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("screenshot base64: {e}")))?;

    let text_res = ws.call(
        "Runtime.evaluate",
        json!({
            "expression": "document.body ? (document.body.innerText || '') : ''",
            "returnByValue": true,
        }),
        deadline,
    )?;
    let visible_text = text_res
        .get("result")
        .and_then(|r| r.get("value"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    Ok(CaptureResult { png, visible_text })
}
