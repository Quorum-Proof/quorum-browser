//! A small DevTools client for tests: raw HTTP plus a WebSocket that keeps events.
#![allow(dead_code)]
use anvil_cdp::{CdpConfig, CdpServer, StopHandle};
use anvil_types::PageFactory;
use serde_json::{json, Value as J};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

pub struct Server { pub port: u16, pub ws: String, stop: StopHandle }
impl Drop for Server { fn drop(&mut self) { self.stop.stop(); } }
impl Server { pub fn from_parts(port: u16, ws: String, stop: StopHandle) -> Self { Server { port, ws, stop } } }

pub fn start(factory: PageFactory, token: Option<&str>) -> Server {
    let s = CdpServer::bind(CdpConfig { port: 0, token: token.map(String::from), ..Default::default() }, factory).expect("bind");
    let port = s.local_addr().port();
    let ws = s.browser_ws_url();
    let stop = s.stop_handle();
    std::thread::spawn(move || s.run());
    Server { port, ws, stop }
}

/// Sends a raw HTTP request and returns (status, body).
pub fn http(port: u16, raw: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(raw.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = out.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (status, body)
}
pub fn get(port: u16, path: &str) -> (u16, String) {
    http(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"))
}

pub struct Client { ws: WebSocket<TcpStream>, next: u64, pub events: VecDeque<J> }

pub fn connect(url: &str, headers: &[(&str, &str)]) -> Result<Client, tungstenite::Error> {
    let mut req = url.into_client_request()?;
    for (k, v) in headers {
        req.headers_mut().insert(tungstenite::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
    }
    let host = req.uri().authority().unwrap().as_str().to_string();
    let stream = TcpStream::connect(host).map_err(tungstenite::Error::Io)?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let (ws, _) = tungstenite::client(req, stream).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(e) => e,
        tungstenite::HandshakeError::Interrupted(_) => tungstenite::Error::ConnectionClosed,
    })?;
    Ok(Client { ws, next: 1, events: VecDeque::new() })
}

impl Client {
    pub fn send_raw(&mut self, text: &str) { self.ws.send(Message::Text(text.into())).unwrap(); }
    pub fn read(&mut self) -> Option<J> {
        match self.ws.read() {
            Ok(Message::Text(t)) => serde_json::from_str(&t).ok(),
            Ok(_) => self.read(),
            Err(_) => None,
        }
    }
    /// Sends a command and returns the whole reply message; events seen on the way are kept.
    pub fn call(&mut self, method: &str, params: J, session: Option<&str>) -> J {
        let id = self.next;
        self.next += 1;
        let mut m = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session { m["sessionId"] = json!(s); }
        self.send_raw(&m.to_string());
        loop {
            let msg = self.read().unwrap_or_else(|| panic!("connection closed waiting for {method}"));
            if msg.get("id").and_then(J::as_u64) == Some(id) { return msg; }
            self.events.push_back(msg);
        }
    }
    pub fn ok(&mut self, method: &str, params: J, session: Option<&str>) -> J {
        let r = self.call(method, params, session);
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }
    pub fn err(&mut self, method: &str, params: J, session: Option<&str>) -> String {
        let r = self.call(method, params, session);
        assert!(r.get("result").is_none(), "{method} should fail but returned {r}");
        r["error"]["message"].as_str().unwrap_or("").to_string()
    }
    /// Waits for an event, looking first at the ones already kept.
    pub fn event(&mut self, method: &str) -> J {
        if let Some(i) = self.events.iter().position(|e| e["method"] == method) { return self.events.remove(i).unwrap(); }
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            let msg = self.read().unwrap_or_else(|| panic!("connection closed waiting for {method}"));
            if msg["method"] == method { return msg; }
            self.events.push_back(msg);
        }
        panic!("no {method} event");
    }
    pub fn take_events(&mut self) -> Vec<J> { self.events.drain(..).collect() }
}

/// Root connection with Playwright-style auto-attach and one page; returns (client, session).
pub fn page_session(srv: &Server) -> (Client, String) {
    let mut c = connect(&srv.ws, &[]).unwrap();
    c.ok("Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}), None);
    c.ok("Target.createTarget", json!({"url": "about:blank"}), None);
    let a = c.event("Target.attachedToTarget");
    let sid = a["params"]["sessionId"].as_str().unwrap().to_string();
    (c, sid)
}
