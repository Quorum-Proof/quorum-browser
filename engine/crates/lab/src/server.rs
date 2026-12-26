//! Local HTTP/1.1 fixture server bound to 127.0.0.1 for visual lab tests.

use anvil_types::{Error, ErrorKind, Result};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_REQUEST_LINE: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_SLOW_MS: u64 = 10_000;
const MAX_REDIRECT_HOPS: u32 = 10;

pub struct FixtureServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FixtureServer {
    pub fn start(root: impl AsRef<Path>) -> Result<Self> {
        Self::start_on_port(root, 0)
    }

    pub fn start_on_port(root: impl AsRef<Path>, port: u16) -> Result<Self> {
        let canonical_root = std::fs::canonicalize(root.as_ref()).map_err(|e| {
            Error::new(
                ErrorKind::Io,
                format!("fixture root '{}': {e}", root.as_ref().display()),
            )
        })?;
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| Error::new(ErrorKind::Io, format!("bind 127.0.0.1:{port}: {e}")))?;
        let addr = listener
            .local_addr()
            .map_err(|e| Error::new(ErrorKind::Io, format!("local_addr: {e}")))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("anvil-lab-server".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let root_clone = canonical_root.clone();
                    let _ = thread::Builder::new()
                        .name("anvil-lab-conn".into())
                        .spawn(move || {
                            let _ = handle_connection(stream, &root_clone);
                        });
                }
            })
            .map_err(|e| Error::new(ErrorKind::Io, format!("spawn server thread: {e}")))?;

        Ok(Self {
            addr,
            stop,
            handle: Some(handle),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct ParsedRequest {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: Vec<(String, String)>,
}

impl ParsedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(qs: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn read_line_bounded(reader: &mut BufReader<&TcpStream>, max_len: usize) -> Option<String> {
    let mut buf = Vec::new();
    let mut total = 0usize;
    loop {
        let avail = reader.fill_buf().ok()?;
        if avail.is_empty() {
            return if total == 0 {
                None
            } else {
                Some(String::from_utf8_lossy(&buf).into_owned())
            };
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total + take > max_len {
                return None;
            }
            buf.extend_from_slice(&avail[..take]);
            reader.consume(take);
            return Some(String::from_utf8_lossy(&buf).into_owned());
        }
        let len = avail.len();
        if total + len > max_len {
            return None;
        }
        buf.extend_from_slice(avail);
        total += len;
        reader.consume(len);
    }
}

fn read_request(stream: &TcpStream) -> Option<ParsedRequest> {
    let mut reader = BufReader::new(stream);
    let line = read_line_bounded(&mut reader, MAX_REQUEST_LINE)?;
    let line = line.trim_end_matches(&['\r', '\n'][..]);
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?;
    let _version = parts.next()?;

    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    let path = percent_decode(raw_path);
    let query = parse_query(raw_query);

    let mut headers = Vec::new();
    let mut header_bytes = 0usize;
    for _ in 0..MAX_HEADERS {
        let hline = read_line_bounded(&mut reader, MAX_REQUEST_LINE)?;
        header_bytes += hline.len();
        if header_bytes > MAX_HEADER_BYTES {
            return None;
        }
        let trimmed = hline.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    Some(ParsedRequest {
        method,
        path,
        query,
        headers,
    })
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        418 => "I'm a Teapot",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nConnection: close\r\nCache-Control: no-store\r\n",
        reason_phrase(status)
    );
    let no_body = status == 204 || status == 304 || (100..200).contains(&status);
    if !no_body {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in extra_headers {
        if !k.contains('\r') && !k.contains('\n') && !v.contains('\r') && !v.contains('\n') {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if !head_only && !no_body {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn sanitize_cookie_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

fn safe_redirect_target(to: &str) -> Option<String> {
    if !to.starts_with('/') || to.starts_with("//") || to.contains('\r') || to.contains('\n') {
        return None;
    }
    if to.contains('\\') || to.contains('\0') {
        return None;
    }
    Some(to.to_string())
}

fn json_payload(query: &BTreeMap<String, String>) -> String {
    if query.get("mode").map(String::as_str) == Some("items") {
        let items = serde_json::json!([
            { "id": 1, "name": "Brass Lantern", "zone": "North Pier", "qty": 4, "note": "Fresh wick installed" },
            { "id": 2, "name": "Cedar Oar Pair", "zone": "Boathouse", "qty": 6, "note": "Varnish cured" },
            { "id": 3, "name": "Depth Lead Line", "zone": "South Jetty", "qty": 3, "note": "Marked every meter" },
            { "id": 4, "name": "Canvas Sail Bag", "zone": "Supply Shed", "qty": 8, "note": "Dry storage" },
            { "id": 5, "name": "Barometer Coil", "zone": "Watch Tower", "qty": 2, "note": "Calibrated at 1016 hPa" },
            { "id": 6, "name": "Signal Whistle", "zone": "East Slip", "qty": 5, "note": "Lanyard attached" }
        ]);
        serde_json::json!({ "ok": true, "mode": "items", "items": items }).to_string()
    } else {
        serde_json::json!({
            "ok": true,
            "server": "anvil-lab",
            "query": query,
        })
        .to_string()
    }
}

fn handle_static(stream: &mut TcpStream, root: &Path, req_path: &str, head_only: bool) -> std::io::Result<()> {
    if req_path.contains('\0') || req_path.contains('\\') {
        return write_response(stream, 400, "text/plain; charset=utf-8", &[], b"bad path", head_only);
    }
    let rel = req_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let candidate = PathBuf::from(rel);
    if candidate.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_))) {
        return write_response(stream, 403, "text/plain; charset=utf-8", &[], b"forbidden", head_only);
    }
    let joined = root.join(candidate);
    if req_path == "/" && !joined.exists() {
        let mut entries: Vec<String> = std::fs::read_dir(root)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("html"))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        entries.sort();
        let mut html = String::from("<!doctype html><html><head><meta charset='utf-8'><title>Anvil Lab Pages</title></head><body><h1>Anvil Lab Fixture Pages</h1><ul>");
        for name in entries {
            html.push_str(&format!("<li><a href='/{name}'>{name}</a></li>"));
        }
        html.push_str("</ul></body></html>");
        return write_response(stream, 200, "text/html; charset=utf-8", &[], html.as_bytes(), head_only);
    }

    let Ok(canonical) = std::fs::canonicalize(&joined) else {
        return write_response(stream, 404, "text/plain; charset=utf-8", &[], b"not found", head_only);
    };
    if !canonical.starts_with(root) || !canonical.is_file() {
        return write_response(stream, 403, "text/plain; charset=utf-8", &[], b"forbidden", head_only);
    }
    match std::fs::read(&canonical) {
        Ok(bytes) => write_response(stream, 200, mime_type(&canonical), &[], &bytes, head_only),
        Err(_) => write_response(stream, 500, "text/plain; charset=utf-8", &[], b"read error", head_only),
    }
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Some(req) = read_request(&stream) else {
        return write_response(&mut stream, 400, "text/plain; charset=utf-8", &[], b"bad request", false);
    };
    let head_only = req.method.eq_ignore_ascii_case("HEAD");
    if !req.method.eq_ignore_ascii_case("GET") && !head_only {
        return write_response(&mut stream, 405, "text/plain; charset=utf-8", &[], b"method not allowed", head_only);
    }

    if req.path == "/slow" {
        let ms = req
            .query
            .get("ms")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(300)
            .min(MAX_SLOW_MS);
        thread::sleep(Duration::from_millis(ms));
        let body = serde_json::json!({ "ok": true, "slept_ms": ms }).to_string();
        return write_response(&mut stream, 200, "application/json; charset=utf-8", &[], body.as_bytes(), head_only);
    }

    if let Some(code_str) = req.path.strip_prefix("/status/") {
        let Ok(code) = code_str.parse::<u16>() else {
            return write_response(&mut stream, 400, "text/plain; charset=utf-8", &[], b"invalid status", head_only);
        };
        if !(100..=599).contains(&code) {
            return write_response(&mut stream, 400, "text/plain; charset=utf-8", &[], b"status out of range", head_only);
        }
        let body = serde_json::json!({ "status": code, "reason": reason_phrase(code) }).to_string();
        return write_response(&mut stream, code, "application/json; charset=utf-8", &[], body.as_bytes(), head_only);
    }

    if req.path == "/redirect" {
        let code = req
            .query
            .get("code")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(302);
        if !matches!(code, 301 | 302 | 303 | 307 | 308) {
            return write_response(&mut stream, 400, "text/plain; charset=utf-8", &[], b"invalid redirect code", head_only);
        }
        let hops = req
            .query
            .get("hops")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
            .min(MAX_REDIRECT_HOPS);
        let to = req.query.get("to").map(String::as_str).unwrap_or("/json");
        let Some(safe_to) = safe_redirect_target(to) else {
            return write_response(&mut stream, 400, "text/plain; charset=utf-8", &[], b"invalid redirect target", head_only);
        };
        let location = if hops > 1 {
            format!("/redirect?hops={}&code={code}&to={safe_to}", hops - 1)
        } else {
            safe_to
        };
        return write_response(
            &mut stream,
            code,
            "text/plain; charset=utf-8",
            &[("Location", &location)],
            format!("redirecting to {location}").as_bytes(),
            head_only,
        );
    }

    if req.path == "/json" {
        let body = json_payload(&req.query);
        return write_response(&mut stream, 200, "application/json; charset=utf-8", &[], body.as_bytes(), head_only);
    }

    if req.path == "/cookie" {
        let received = req.header("cookie").unwrap_or("").to_string();
        let mut set_header: Option<String> = None;
        if let (Some(name), Some(value)) = (req.query.get("name"), req.query.get("value")) {
            if !sanitize_cookie_token(name) || !sanitize_cookie_token(value) {
                return write_response(&mut stream, 400, "text/plain; charset=utf-8", &[], b"invalid cookie name or value", head_only);
            }
            set_header = Some(format!("{name}={value}; Path=/; SameSite=Lax"));
        } else if req.query.contains_key("set") {
            set_header = Some("anvil_lab=ok; Path=/; SameSite=Lax".to_string());
        }
        let body = serde_json::json!({
            "received_cookie": received,
            "set_cookie": set_header,
        })
        .to_string();
        if let Some(ref sc) = set_header {
            return write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                &[("Set-Cookie", sc.as_str())],
                body.as_bytes(),
                head_only,
            );
        }
        return write_response(&mut stream, 200, "application/json; charset=utf-8", &[], body.as_bytes(), head_only);
    }

    handle_static(&mut stream, root, &req.path, head_only)
}
