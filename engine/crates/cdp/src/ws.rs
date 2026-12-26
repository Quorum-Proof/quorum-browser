//! One WebSocket connection: reads commands, routes them, writes replies and events.
use crate::hub::{Hub, Out, Route};
use crate::page::PageCmd;
use crate::proto::*;
use serde_json::{json, Value as J};
use std::io::{ErrorKind, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, TryRecvError};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Message, WebSocket};

const MAX_MESSAGE: usize = 64 << 20;

pub fn serve(mut s: TcpStream, rest: Vec<u8>, key: &str, hub: Arc<Hub>, conn: u64, page: Option<String>) {
    let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
    let head = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
    if s.write_all(head.as_bytes()).is_err() { return; }
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(Duration::from_millis(3)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(MAX_MESSAGE);
    cfg.max_frame_size = Some(MAX_MESSAGE);
    let mut ws = WebSocket::from_partially_read(s, rest, Role::Server, Some(cfg));

    let (tx, rx) = channel::<Out>();
    hub.add_conn(conn, tx.clone());
    let implicit = match &page {
        Some(id) => match hub.attach_implicit(conn, id) {
            Ok(sid) => Some(sid),
            Err(e) => {
                let _ = ws.close(Some(tungstenite::protocol::CloseFrame { code: tungstenite::protocol::frame::coding::CloseCode::Policy, reason: e.message.into() }));
                let _ = ws.flush();
                hub.conn_closed(conn);
                return;
            }
        },
        None => None,
    };
    'outer: loop {
        match ws.read() {
            Ok(Message::Text(t)) => on_message(&hub, conn, implicit.as_deref(), &t, &tx),
            Ok(Message::Binary(b)) => match String::from_utf8(b.to_vec()) {
                Ok(t) => on_message(&hub, conn, implicit.as_deref(), &t, &tx),
                Err(_) => { let _ = tx.send(Out::Text(json!({"error": {"code": -32700, "message": "Message must be valid UTF-8"}}).to_string())); }
            },
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        let mut wrote = false;
        loop {
            match rx.try_recv() {
                Ok(Out::Text(m)) => {
                    if trace_out() { eprintln!("anvil-cdp trace: -> {}", &m[..m.len().min(400)]); }
                    if ws.write(Message::Text(m.into())).is_err() { break 'outer; }
                    wrote = true;
                }
                Ok(Out::Close) => { let _ = ws.close(None); let _ = ws.flush(); break 'outer; }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'outer,
            }
        }
        if wrote {
            match ws.flush() {
                Ok(()) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock) => {}
                Err(_) => break,
            }
        }
    }
    hub.conn_closed(conn);
}

fn on_message(hub: &Arc<Hub>, conn: u64, implicit: Option<&str>, text: &str, tx: &std::sync::mpsc::Sender<Out>) {
    let send = |m: String| { let _ = tx.send(Out::Text(m)); };
    let msg: J = match serde_json::from_str(text) {
        Ok(m) => m,
        Err(_) => return send(json!({"error": {"code": -32700, "message": "Message must be a valid JSON"}}).to_string()),
    };
    let Some(id) = msg.get("id").filter(|v| v.is_u64() || v.is_i64()).cloned() else {
        return send(json!({"error": {"code": -32600, "message": "Message must have integer 'id' property"}}).to_string());
    };
    let wire = msg.get("sessionId").and_then(J::as_str);
    let Some(method) = msg.get("method").and_then(J::as_str) else {
        return send(response(&id, wire, &Err(CdpError { code: -32600, message: "Message must have string 'method' property".into() })));
    };
    if trace() { eprintln!("anvil-cdp trace: <- {id} {method} {}", wire.unwrap_or("")); }
    let params = match msg.get("params") {
        None | Some(J::Null) => json!({}),
        Some(p) if p.is_object() => p.clone(),
        Some(_) => return send(response(&id, wire, &Err(CdpError::invalid("Invalid parameters: params must be an object")))),
    };
    let session = match wire {
        Some(s) => {
            if !hub.session_belongs(conn, s) {
                return send(response(&id, wire, &Err(CdpError::server("Session with given id not found."))));
            }
            Some(s)
        }
        None => implicit,
    };
    // The reply carries the session id the client used (none on a /devtools/page socket).
    let reply_wire = session.and_then(|s| hub.wire_session(s));
    if method.starts_with("Target.") || method.starts_with("Browser.") {
        let r = hub.handle(conn, session, method, &params);
        return send(response(&id, reply_wire.as_deref(), &r));
    }
    if session.is_none() && method.starts_with("Storage.") {
        let r = hub.handle(conn, None, method, &params);
        return send(response(&id, None, &r));
    }
    let Some(sid) = session else { return send(response(&id, None, &Err(CdpError::not_found(method)))) };
    // The page thread is stuck inside the script that opened the dialog; answer it from here.
    if method == "Page.handleJavaScriptDialog" {
        if let Some(b) = hub.dialog_bridge(sid) {
            let a = anvil_types::DialogAnswer { accept: p_bool(&params, "accept"), text: p_str(&params, "promptText").map(String::from) };
            let r = if b.answer(a) { Ok(json!({})) } else { Err(CdpError::server("No dialog is showing")) };
            return send(response(&id, reply_wire.as_deref(), &r));
        }
    }
    match hub.route(sid) {
        Route::Page(ptx) => {
            if ptx.send(PageCmd::Call { id: id.clone(), session: sid.to_string(), method: method.to_string(), params }).is_err() {
                send(response(&id, reply_wire.as_deref(), &Err(CdpError::server("Target closed"))));
            }
        }
        Route::Browser => {
            let r = hub.handle(conn, Some(sid), method, &params);
            send(response(&id, reply_wire.as_deref(), &r));
        }
        Route::Tab => {
            let r = match method {
                "Runtime.runIfWaitingForDebugger" => Ok(json!({})),
                _ => Err(CdpError::not_found(method)),
            };
            send(response(&id, reply_wire.as_deref(), &r));
        }
        Route::Gone => send(response(&id, reply_wire.as_deref(), &Err(CdpError::server("Target closed")))),
    }
}
