//! HTTP side: discovery endpoints, the WebSocket upgrade, and the checks that keep a web
//! page (or anyone without the token) from driving the browser.
use crate::hub::Hub;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

const MAX_HEAD: usize = 16 * 1024;

pub struct Head {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub rest: Vec<u8>,
}
impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn q(&self, name: &str) -> Option<&str> { self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()) }
}

pub enum HeadError { Closed, TooLarge, Bad }

pub fn read_head(s: &mut TcpStream) -> Result<Head, HeadError> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let end = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") { break i; }
        if buf.len() > MAX_HEAD { return Err(HeadError::TooLarge); }
        match s.read(&mut chunk) {
            Ok(0) => return Err(if buf.is_empty() { HeadError::Closed } else { HeadError::Bad }),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return Err(HeadError::Closed),
        }
    };
    let text = std::str::from_utf8(&buf[..end]).map_err(|_| HeadError::Bad)?;
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or(HeadError::Bad)?;
    let mut parts = first.split(' ');
    let method = parts.next().ok_or(HeadError::Bad)?.to_string();
    let target = parts.next().ok_or(HeadError::Bad)?;
    if !parts.next().map_or(false, |v| v.starts_with("HTTP/1.")) { return Err(HeadError::Bad); }
    let (path, qs) = target.split_once('?').unwrap_or((target, ""));
    let query = qs.split('&').filter(|s| !s.is_empty()).map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (url_decode(k), url_decode(v))
    }).collect();
    let mut headers = Vec::new();
    for l in lines {
        let (k, v) = l.split_once(':').ok_or(HeadError::Bad)?;
        headers.push((k.trim().to_string(), v.trim().to_string()));
        if headers.len() > 100 { return Err(HeadError::TooLarge); }
    }
    Ok(Head { method, path: url_decode(path), query, headers, rest: buf[end + 4..].to_vec() })
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> { h.windows(n.len()).position(|w| w == n) }

pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => { out.push(v); i += 3; continue; }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
pub fn url_encode(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}

fn eq_ct(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() { return false; }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Rejects requests a web page could make, requests by a foreign Host name (DNS rebinding),
/// and requests without the token when one is set.
pub fn check(h: &Head, hub: &Hub) -> Result<(), (u16, String)> {
    let host = h.header("host").ok_or((400, "Missing Host header".to_string()))?;
    let name = if let Some(rest) = host.strip_prefix('[') { rest.split(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    if !matches!(name.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1") {
        return Err((403, "Host header is specified and is not 127.0.0.1 or localhost.".into()));
    }
    if let Some(o) = h.header("origin") {
        return Err((403, format!("Rejected an incoming connection from the {o} origin. Anvil accepts no browser origins.")));
    }
    if let Some(site) = h.header("sec-fetch-site") {
        if site != "none" { return Err((403, "Rejected a request made by a web page.".into())); }
    }
    if let Some(t) = &hub.token {
        let given = h.q("token").map(String::from).or_else(|| {
            h.header("authorization").and_then(|a| a.strip_prefix("Bearer ").map(|s| s.trim().to_string()))
        });
        if !given.map_or(false, |g| eq_ct(g.as_bytes(), t.as_bytes())) {
            return Err((401, "Missing or wrong token.".into()));
        }
    }
    Ok(())
}

pub fn respond(s: &mut TcpStream, status: u16, ctype: &str, body: &str) {
    let reason = match status { 200 => "OK", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found",
        405 => "Method Not Allowed", 431 => "Request Header Fields Too Large", 500 => "Internal Server Error", 503 => "Service Unavailable", _ => "Error" };
    let msg = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = s.write_all(msg.as_bytes());
    let _ = s.flush();
}

pub fn handle(mut s: TcpStream, hub: Arc<Hub>, conn: u64) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    let head = match read_head(&mut s) {
        Ok(h) => h,
        Err(HeadError::TooLarge) => return respond(&mut s, 431, "text/plain", "Request head too large"),
        Err(HeadError::Bad) => return respond(&mut s, 400, "text/plain", "Bad request"),
        Err(HeadError::Closed) => return,
    };
    if let Err((code, msg)) = check(&head, &hub) { return respond(&mut s, code, "text/plain", &msg); }
    let upgrade = head.header("upgrade").map_or(false, |u| u.eq_ignore_ascii_case("websocket"));
    if upgrade {
        let page = if head.path == format!("/devtools/browser/{}", hub.browser_id) { None }
            else if let Some(id) = head.path.strip_prefix("/devtools/page/") { Some(id.to_string()) }
            else { return respond(&mut s, 404, "text/plain", "No such WebSocket endpoint"); };
        let Some(key) = head.header("sec-websocket-key").map(String::from) else { return respond(&mut s, 400, "text/plain", "Missing Sec-WebSocket-Key") };
        if head.header("sec-websocket-version") != Some("13") { return respond(&mut s, 400, "text/plain", "Unsupported WebSocket version"); }
        return crate::ws::serve(s, head.rest, &key, hub, conn, page);
    }
    let path = head.path.trim_end_matches('/');
    let json = |s: &mut TcpStream, v: serde_json::Value| respond(s, 200, "application/json; charset=UTF-8", &serde_json::to_string_pretty(&v).unwrap_or_default());
    match path {
        "/json/version" => {
            let v = hub.version_json();
            json(&mut s, json!({"Browser": v["product"], "Protocol-Version": v["protocolVersion"], "User-Agent": v["userAgent"],
                "V8-Version": "", "WebKit-Version": "", "webSocketDebuggerUrl": hub.ws_url(&format!("/devtools/browser/{}", hub.browser_id))}));
        }
        "/json" | "/json/list" => json(&mut s, serde_json::Value::Array(hub.list_pages())),
        "/json/new" => {
            if head.method != "PUT" {
                return respond(&mut s, 405, "text/plain", "Using unsafe HTTP verb GET to invoke /json/new. This action supports only PUT verb.");
            }
            // Chrome takes the url as the whole query string: /json/new?http://example.com
            let url = head.query.first().map(|(k, v)| if v.is_empty() { k.clone() } else if k == "url" { v.clone() } else { format!("{k}={v}") })
                .filter(|u| !u.starts_with("token=") && u != "token").unwrap_or_else(|| "about:blank".into());
            let ctx = hub.default_context.clone();
            match hub.create_target(&ctx, &url) {
                Ok(id) => {
                    let page = hub.list_pages().into_iter().find(|p| p["id"] == id.as_str()).unwrap_or(json!({"id": id}));
                    json(&mut s, page)
                }
                Err(e) => respond(&mut s, 500, "text/plain", &e.message),
            }
        }
        p if p.starts_with("/json/close/") => {
            if hub.close_target(&p["/json/close/".len()..]) { respond(&mut s, 200, "text/plain", "Target is closing") }
            else { respond(&mut s, 404, "text/plain", "No such target id") }
        }
        p if p.starts_with("/json/activate/") => {
            let id = &p["/json/activate/".len()..];
            if hub.list_pages().iter().any(|x| x["id"] == id) { respond(&mut s, 200, "text/plain", "Target activated") }
            else { respond(&mut s, 404, "text/plain", "No such target id") }
        }
        "/json/protocol" => respond(&mut s, 404, "text/plain", "Anvil does not serve the protocol schema"),
        _ => respond(&mut s, 404, "text/plain", "Not found"),
    }
}
