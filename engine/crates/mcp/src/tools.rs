//! MCP tool definitions (short descriptions to save agent tokens) and target parsing.

use anvil_types::NodeId;
use serde_json::{json, Value};

pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 32 * 1024;
pub const MAX_OUTPUT_BYTES_LIMIT: usize = 1024 * 1024;
pub const DEFAULT_OPEN_TIMEOUT_MS: u64 = 20_000;
pub const DEFAULT_WAIT_TIMEOUT_MS: u64 = 5_000;
pub const MAX_WAIT_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_FIND_LIMIT: usize = 50;

pub fn tool_definitions() -> Value {
    let mut list=json!([
        {
            "name": "open",
            "description": "Open a URL in a new or existing tab.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "tab": { "type": "string" },
                    "wait": { "type": "string", "enum": ["domcontentloaded", "load", "settled"] },
                    "timeout_ms": { "type": "integer", "minimum": 1 }
                },
                "required": ["url"],
                "additionalProperties": false
            }
        },
        {
            "name": "read",
            "description": "Read live text, HTML, Markdown, links, tables or an accessibility snapshot with action refs (paginated, untrusted).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "max_bytes": { "type": "integer", "minimum": 1 },
                    "format": { "type": "string", "enum": ["text", "html", "markdown", "links", "tables", "snapshot"] },
                    "main_only": { "type": "boolean" }
                },
                "required": ["tab"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "find",
            "description": "Find elements by CSS selector and return refs (e.g. n12) with bounds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "selector": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1 }
                },
                "required": ["tab", "selector"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "click",
            "description": "Click an element (selector or ref like n12) or coordinates.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "target": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                },
                "required": ["tab"],
                "additionalProperties": false
            }
        },
        {
            "name": "type",
            "description": "Type text, optionally clicking target (selector or ref) first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "text": { "type": "string" },
                    "target": { "type": "string" }
                },
                "required": ["tab", "text"],
                "additionalProperties": false
            }
        },
        {
            "name": "press",
            "description": "Press a key on the active tab.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "key": { "type": "string" }
                },
                "required": ["tab", "key"],
                "additionalProperties": false
            }
        },
        {
            "name": "scroll",
            "description": "Scroll to coordinates or to an element (selector or ref).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "target": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                },
                "required": ["tab"],
                "additionalProperties": false
            }
        },
        {
            "name": "screenshot",
            "description": "Capture a PNG screenshot of a tab.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "full_page": { "type": "boolean" }
                },
                "required": ["tab"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "evaluate",
            "description": "Run JavaScript in a tab (paginated, untrusted output).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "script": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "max_bytes": { "type": "integer", "minimum": 1 }
                },
                "required": ["tab", "script"],
                "additionalProperties": false
            }
        },
        {
            "name": "wait_for",
            "description": "Wait for a selector/ref or page settle.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" },
                    "selector": { "type": "string" },
                    "settled": { "type": "boolean" },
                    "timeout_ms": { "type": "integer", "minimum": 1 }
                },
                "required": ["tab"],
                "additionalProperties": false
            }
        },
        {
            "name": "tabs",
            "description": "List open tabs with id, url, and title.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "close",
            "description": "Close a tab by id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": { "type": "string" }
                },
                "required": ["tab"],
                "additionalProperties": false
            }
        }
    ]);
    list.as_array_mut().unwrap().extend(crate::extra::definitions());
    list
}

pub fn is_known_tool(name: &str) -> bool {
    crate::extra::EXTRA.contains(&name) || matches!(
        name,
        "open" | "read" | "find" | "click" | "type" | "press" | "scroll"
            | "screenshot" | "evaluate" | "wait_for" | "tabs" | "close"
    )
}

/// Parses an element ref like `n12` into `NodeId(12)`. Returns `None` for CSS selectors.
pub fn parse_ref(target: &str) -> std::result::Result<Option<NodeId>, String> {
    if let Some(rest) = target.strip_prefix('n') {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return rest
                .parse::<u32>()
                .map(|id| Some(NodeId(id)))
                .map_err(|_| format!("Invalid ref: {target}"));
        }
    }
    Ok(None)
}

pub fn req_str<'a>(args: &'a Value, key: &str) -> std::result::Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing or invalid string argument '{key}'"))
}

pub fn opt_str<'a>(args: &'a Value, key: &str) -> std::result::Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| format!("invalid string argument '{key}'")),
    }
}

pub fn opt_usize(args: &Value, key: &str, default: usize) -> std::result::Result<usize, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("invalid non-negative integer argument '{key}'")),
    }
}

pub fn opt_u64(args: &Value, key: &str, default: u64) -> std::result::Result<u64, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_u64().ok_or_else(|| format!("invalid non-negative integer argument '{key}'")),
    }
}

pub fn opt_bool(args: &Value, key: &str, default: bool) -> std::result::Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| format!("invalid boolean argument '{key}'")),
    }
}

pub fn opt_f32(args: &Value, key: &str) -> std::result::Result<Option<f32>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(|n| Some(n as f32))
            .ok_or_else(|| format!("invalid finite number argument '{key}'")),
    }
}

pub fn text_result(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }]
    })
}

pub fn error_result(reason: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": reason }],
        "isError": true
    })
}

pub fn image_result(png_bytes: &[u8]) -> Value {
    json!({
        "content": [{
            "type": "image",
            "data": crate::base64::encode(png_bytes),
            "mimeType": "image/png"
        }]
    })
}
