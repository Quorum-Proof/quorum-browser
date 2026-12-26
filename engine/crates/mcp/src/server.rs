//! JSON-RPC 2.0 loop over stdio implementing MCP 2026-07-28 (with 2025-11-25 initialize compat).

use crate::tabs::{TabManager, TabMsg};
use crate::tools::{is_known_tool, opt_str, tool_definitions};
use crate::{HtmlExtractor, PROTOCOL_VERSION, SUPPORTED_VERSIONS};
use anvil_types::{Error, ErrorKind, PageFactory, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
const ERR_PARSE: i64 = -32700;
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_METHOD_NOT_FOUND: i64 = -32601;
const ERR_INVALID_PARAMS: i64 = -32602;
const ERR_INTERNAL: i64 = -32603;
const ERR_UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

type InFlight = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

struct Writer<W: Write + Send + 'static> {
    out: Arc<Mutex<W>>,
    broken: Arc<AtomicBool>,
}

impl<W: Write + Send + 'static> Clone for Writer<W> {
    fn clone(&self) -> Self {
        Self { out: Arc::clone(&self.out), broken: Arc::clone(&self.broken) }
    }
}

impl<W: Write + Send + 'static> Writer<W> {
    fn send(&self, msg: &Value) {
        if self.broken.load(Ordering::Relaxed) {
            return;
        }
        let mut line = match serde_json::to_vec(msg) {
            Ok(v) => v,
            Err(_) => return,
        };
        line.push(b'\n');
        let mut guard = self.out.lock().unwrap_or_else(|e| e.into_inner());
        if guard.write_all(&line).is_err() || guard.flush().is_err() {
            self.broken.store(true, Ordering::Release);
        }
    }

    fn send_result(&self, id: &Value, result: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn send_error(&self, id: &Value, code: i64, message: impl Into<String>, data: Option<Value>) {
        let mut err = json!({ "code": code, "message": message.into() });
        if let Some(d) = data {
            err["data"] = d;
        }
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "error": err }));
    }
}

fn id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_default()
}

fn is_valid_id(id: &Value) -> bool {
    matches!(id, Value::String(_) | Value::Number(_))
}

fn is_supported_version(v: &str) -> bool {
    SUPPORTED_VERSIONS.contains(&v)
}

fn unsupported_version_data(requested: &str) -> Value {
    json!({
        "supported": SUPPORTED_VERSIONS,
        "requested": requested
    })
}

fn server_info() -> Value {
    json!({
        "name": "anvil-mcp",
        "version": env!("CARGO_PKG_VERSION")
    })
}

/// Runs the MCP server reading JSON-RPC lines from `input` and writing only protocol lines to `output`.
pub fn serve_io<R: BufRead, W: Write + Send + 'static>(
    mut input: R,
    output: W,
    pages: PageFactory,
    extractor: HtmlExtractor,
) -> Result<()> {
    let writer = Writer { out: Arc::new(Mutex::new(output)), broken: Arc::new(AtomicBool::new(false)) };
    let in_flight: InFlight = Arc::new(Mutex::new(HashMap::new()));
    let mut tabs = TabManager::new(pages, extractor);
    let mut buf = Vec::new();

    loop {
        if writer.broken.load(Ordering::Acquire) {
            break;
        }
        buf.clear();
        let n = read_bounded_line(&mut input, &mut buf, MAX_LINE_BYTES)
            .map_err(|e| Error::new(ErrorKind::Io, format!("stdin read failed: {e}")))?;
        if n == 0 {
            break;
        }
        if n > MAX_LINE_BYTES {
            writer.send_error(&Value::Null, ERR_INVALID_REQUEST, "message exceeds maximum size", None);
            continue;
        }
        let line = match std::str::from_utf8(&buf) {
            Ok(s) => s.trim(),
            Err(_) => {
                writer.send_error(&Value::Null, ERR_PARSE, "invalid UTF-8", None);
                continue;
            }
        };
        if line.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                writer.send_error(&Value::Null, ERR_PARSE, format!("parse error: {e}"), None);
                continue;
            }
        };
        handle_message(msg, &mut tabs, &in_flight, &writer);
    }

    tabs.shutdown_all();
    Ok(())
}

/// Reads up to `limit + 1` bytes through the next `\n`. If the line exceeds `limit`, drains to `\n` and returns `limit + 1`.
fn read_bounded_line<R: BufRead>(reader: &mut R, out: &mut Vec<u8>, limit: usize) -> std::io::Result<usize> {
    let mut total = 0usize;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if total <= limit {
                let keep = (limit + 1 - total).min(take);
                out.extend_from_slice(&avail[..keep]);
            }
            reader.consume(take);
            total = total.saturating_add(take);
            return Ok(total);
        }
        let take = avail.len();
        if total <= limit {
            let keep = (limit + 1 - total).min(take);
            out.extend_from_slice(&avail[..keep]);
        }
        reader.consume(take);
        total = total.saturating_add(take);
    }
}

fn handle_message<W: Write + Send + 'static>(
    msg: Value,
    tabs: &mut TabManager,
    in_flight: &InFlight,
    writer: &Writer<W>,
) {
    let Some(obj) = msg.as_object() else {
        writer.send_error(&Value::Null, ERR_INVALID_REQUEST, "request must be a JSON object", None);
        return;
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        let id = obj.get("id").filter(|v| is_valid_id(v)).unwrap_or(&Value::Null);
        writer.send_error(id, ERR_INVALID_REQUEST, "jsonrpc must be '2.0'", None);
        return;
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        let id = obj.get("id").filter(|v| is_valid_id(v)).unwrap_or(&Value::Null);
        writer.send_error(id, ERR_INVALID_REQUEST, "missing method", None);
        return;
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    let Some(id) = obj.get("id").cloned() else {
        handle_notification(method, &params, in_flight);
        return;
    };
    if !is_valid_id(&id) {
        writer.send_error(&Value::Null, ERR_INVALID_REQUEST, "invalid request id", None);
        return;
    }

    // 2026-07-28 per-request version check via params._meta.
    if let Some(requested) = params
        .get("_meta")
        .and_then(|m| m.get(META_PROTOCOL_VERSION))
        .and_then(Value::as_str)
    {
        if !is_supported_version(requested) {
            writer.send_error(
                &id,
                ERR_UNSUPPORTED_PROTOCOL_VERSION,
                "Unsupported protocol version",
                Some(unsupported_version_data(requested)),
            );
            return;
        }
    }

    match method {
        "server/discover" => {
            writer.send_result(
                &id,
                json!({
                    "resultType": "complete",
                    "supportedVersions": SUPPORTED_VERSIONS,
                    "capabilities": { "tools": {} },
                    "_meta": { META_SERVER_INFO: server_info() },
                    "ttlMs": 3_600_000,
                    "cacheScope": "public"
                }),
            );
        }
        "initialize" => handle_initialize(&id, &params, writer),
        "ping" => writer.send_result(&id, json!({})),
        "tools/list" => {
            writer.send_result(
                &id,
                json!({
                    "tools": tool_definitions(),
                    "ttlMs": 3_600_000,
                    "cacheScope": "public"
                }),
            );
        }
        "tools/call" => handle_tool_call(id, &params, tabs, in_flight, writer),
        _ => writer.send_error(&id, ERR_METHOD_NOT_FOUND, format!("unknown method '{method}'"), None),
    }
}

fn handle_notification(method: &str, params: &Value, in_flight: &InFlight) {
    if method == "notifications/cancelled" {
        if let Some(req_id) = params.get("requestId").filter(|v| is_valid_id(v)) {
            let key = id_key(req_id);
            if let Some(flag) = in_flight.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
                flag.store(true, Ordering::Release);
            }
        }
    }
}

fn handle_initialize<W: Write + Send + 'static>(id: &Value, params: &Value, writer: &Writer<W>) {
    let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
        writer.send_error(id, ERR_INVALID_PARAMS, "missing protocolVersion", None);
        return;
    };
    if !is_supported_version(requested) {
        writer.send_error(
            id,
            ERR_UNSUPPORTED_PROTOCOL_VERSION,
            "Unsupported protocol version",
            Some(unsupported_version_data(requested)),
        );
        return;
    }
    let negotiated = if requested == PROTOCOL_VERSION { "2025-11-25" } else { requested };
    writer.send_result(
        id,
        json!({
            "protocolVersion": negotiated,
            "capabilities": { "tools": {} },
            "serverInfo": server_info()
        }),
    );
}

fn handle_tool_call<W: Write + Send + 'static>(
    id: Value,
    params: &Value,
    tabs: &mut TabManager,
    in_flight: &InFlight,
    writer: &Writer<W>,
) {
    let Some(tool) = params.get("name").and_then(Value::as_str) else {
        writer.send_error(&id, ERR_INVALID_PARAMS, "missing tool name", None);
        return;
    };
    if !is_known_tool(tool) {
        writer.send_error(&id, ERR_INVALID_PARAMS, format!("unknown tool '{tool}'"), None);
        return;
    }
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            writer.send_error(&id, ERR_INVALID_PARAMS, "tool arguments must be an object", None);
            return;
        }
    };

    if tool == "tabs" {
        writer.send_result(&id, tabs.list_tabs_result());
        return;
    }
    if tool == "close" {
        let tab_id = match args.get("tab").and_then(Value::as_str) {
            Some(t) => t,
            None => {
                writer.send_error(&id, ERR_INVALID_PARAMS, "missing string argument 'tab'", None);
                return;
            }
        };
        match tabs.close_tab(tab_id) {
            Ok(v) => writer.send_result(&id, v),
            Err(e) => writer.send_result(&id, crate::tools::error_result(e)),
        }
        return;
    }

    let tab_id = if tool == "open" {
        match opt_str(&args, "tab") {
            Ok(Some(existing)) => existing.to_string(),
            Ok(None) => match tabs.create_tab() {
                Ok(new_id) => new_id,
                Err(e) => {
                    writer.send_result(&id, crate::tools::error_result(e.to_string()));
                    return;
                }
            },
            Err(e) => {
                writer.send_error(&id, ERR_INVALID_PARAMS, e, None);
                return;
            }
        }
    } else {
        match args.get("tab").and_then(Value::as_str) {
            Some(t) => t.to_string(),
            None => {
                writer.send_error(&id, ERR_INVALID_PARAMS, "missing string argument 'tab'", None);
                return;
            }
        }
    };

    let key = id_key(&id);
    let cancel = Arc::new(AtomicBool::new(false));
    in_flight.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), Arc::clone(&cancel));

    let in_flight_cb = Arc::clone(in_flight);
    let writer_cb = writer.clone();
    let cancel_cb = Arc::clone(&cancel);
    let reply_id = id.clone();
    let key_cb = key.clone();

    let msg = TabMsg::Run {
        tool: tool.to_string(),
        args,
        cancel,
        reply: Box::new(move |outcome| {
            in_flight_cb.lock().unwrap_or_else(|e| e.into_inner()).remove(&key_cb);
            if cancel_cb.load(Ordering::Acquire) {
                return;
            }
            if let Some(result) = outcome {
                writer_cb.send_result(&reply_id, result);
            }
        }),
    };

    if let Err(err) = tabs.send(&tab_id, msg) {
        in_flight.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
        if err.starts_with("Other:") {
            writer.send_error(&id, ERR_INTERNAL, err, None);
        } else {
            writer.send_result(&id, crate::tools::error_result(err));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::read_bounded_line;
    use std::io::Cursor;

    #[test]
    fn bounded_line_drains_oversized_input_and_recovers() {
        let input = b"0123456789abcdef\n{\"ok\":true}\n";
        let mut cursor = Cursor::new(&input[..]);
        let mut buf = Vec::new();
        let n = read_bounded_line(&mut cursor, &mut buf, 8).unwrap();
        assert!(n > 8);
        assert!(buf.len() <= 9);
        buf.clear();
        let n2 = read_bounded_line(&mut cursor, &mut buf, 32).unwrap();
        assert_eq!(n2, 12);
        assert_eq!(std::str::from_utf8(&buf).unwrap(), "{\"ok\":true}\n");
    }
}
