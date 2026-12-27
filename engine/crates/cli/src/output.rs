use anvil_types::{Error, ErrorKind, LoadReport, Value};
use serde_json::{json, Map, Value as JsonValue};
use std::io::Write;
use std::path::Path;

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_INCOMPLETE: i32 = 3;

#[derive(Debug, Clone, Copy)]
pub struct Timings {
    pub load_ms: u64,
    pub extract_ms: u64,
    pub total_ms: u64,
}

/// Decides the CLI exit code from a completed load report.
/// HTTP 4xx/5xx counts as a failed page (1), an unsettled load as incomplete (3).
/// Script errors and missing files don't change the code: most real pages have some. They are reported.
pub fn exit_code_for_report(report: &LoadReport) -> i32 {
    if report.status >= 400 {
        EXIT_FAILED
    } else if !report.settled {
        EXIT_INCOMPLETE
    } else {
        EXIT_OK
    }
}

pub fn incomplete_summary(report: &LoadReport) -> Option<String> {
    if report.status >= 400 {
        return Some(format!(
            "Page returned HTTP status {}. Check the URL or response body.",
            report.status
        ));
    }
    let mut parts = Vec::new();
    if !report.settled {
        parts.push("did not settle before timeout".to_string());
    }
    if !report.script_errors.is_empty() {
        let n = report.script_errors.len();
        parts.push(format!("{n} script {}", if n == 1 { "error" } else { "errors" }));
    }
    if !report.failed_requests.is_empty() {
        let n = report.failed_requests.len();
        parts.push(format!(
            "{n} failed {}",
            if n == 1 { "request" } else { "requests" }
        ));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!(
            "Page loaded with issues ({}). Re-run with --json to inspect details.",
            parts.join(", ")
        ))
    }
}

pub fn format_error(err: &Error) -> String {
    let next_step = match err.kind {
        ErrorKind::Dns => "Check the domain name and your DNS or network connection.",
        ErrorKind::Connect => "Check that the server is running and reachable from this machine.",
        ErrorKind::Tls => "Check system TLS certificates with `anvil doctor` and verify the site's certificate.",
        ErrorKind::Timeout => "Try a longer `--timeout` (for example `--timeout 60s`) or `--wait domcontentloaded`.",
        ErrorKind::Blocked => "To open one private host by name, pass `--allow-host HOST[:PORT]`. To open every local and LAN address, pass `--allow-private`.",
        ErrorKind::Http => "Verify the URL and inspect the response with `--json`.",
        ErrorKind::Parse => "Check that the page or input data is valid.",
        ErrorKind::Script => "Inspect script output with `--json`, or re-run with `--no-scripts`.",
        ErrorKind::Memory => "Try a smaller viewport or `--no-scripts` to lower memory use.",
        ErrorKind::Unsupported => "This part of Anvil is not built yet. Run `anvil doctor` to see what is available.",
        ErrorKind::NotFound => "Check the path or URL and try again.",
        ErrorKind::Io => "Check that the file path exists and is writable.",
        ErrorKind::Other => "Run `anvil doctor` or retry with `--json` for more detail.",
    };
    format!("Error: {}\nNext step: {next_step}", err.message)
}

pub fn build_report_json(
    report: &LoadReport,
    title: &str,
    timings: Timings,
    output_file: Option<&Path>,
    payload: ReportPayload<'_>,
) -> JsonValue {
    let mut obj = Map::new();
    obj.insert("url".into(), json!(report.url));
    obj.insert("title".into(), json!(title));
    obj.insert("status".into(), json!(report.status));
    obj.insert("settled".into(), json!(report.settled));
    obj.insert("elapsed_ms".into(), json!(report.elapsed_ms));
    obj.insert(
        "timings".into(),
        json!({
            "load_ms": timings.load_ms,
            "extract_ms": timings.extract_ms,
            "total_ms": timings.total_ms,
        }),
    );
    obj.insert("script_errors".into(), json!(report.script_errors));
    obj.insert("failed_requests".into(), json!(report.failed_requests));
    obj.insert("console".into(), json!(report.console));
    if let Some(p) = output_file {
        obj.insert("output_file".into(), json!(p.to_string_lossy()));
    }
    match payload {
        ReportPayload::Text(s) => {
            if output_file.is_none() {
                obj.insert("content".into(), json!(s));
            }
            obj.insert("bytes".into(), json!(s.len()));
        }
        ReportPayload::Data(v) => {
            if output_file.is_none() {
                obj.insert("data".into(), v.clone());
            }
        }
        ReportPayload::Png(bytes) => {
            obj.insert("content_type".into(), json!("image/png"));
            obj.insert("bytes".into(), json!(bytes.len()));
            if output_file.is_none() {
                obj.insert("content_base64".into(), json!(base64_encode(bytes)));
            }
        }
    }
    JsonValue::Object(obj)
}

pub enum ReportPayload<'a> {
    Text(&'a str),
    Data(&'a JsonValue),
    Png(&'a [u8]),
}

pub fn value_to_json(v: &Value) -> JsonValue {
    match v {
        Value::Undefined | Value::Null => JsonValue::Null,
        Value::Bool(b) => JsonValue::Bool(*b),
        Value::Num(n) => serde_json::Number::from_f64(*n)
            .map(JsonValue::Number)
            .unwrap_or(JsonValue::Null),
        Value::Str(s) => JsonValue::String(s.clone()),
        Value::Bytes(b) => json!({
            "type": "bytes",
            "len": b.len(),
            "base64": base64_encode(b),
        }),
        Value::List(items) => JsonValue::Array(items.iter().map(value_to_json).collect()),
        Value::Map(map) => {
            let mut out = Map::new();
            for (k, val) in map {
                out.insert(k.clone(), value_to_json(val));
            }
            JsonValue::Object(out)
        }
    }
}

pub fn value_to_plain(v: &Value) -> String {
    match v {
        Value::Undefined => "undefined".to_string(),
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => n.to_string(),
        Value::Str(s) => s.clone(),
        Value::Bytes(b) => format!("<bytes: {}>", b.len()),
        Value::List(_) | Value::Map(_) => {
            serde_json::to_string_pretty(&value_to_json(v)).unwrap_or_else(|_| "null".into())
        }
    }
}

pub fn write_bytes(
    dest: Option<&Path>,
    bytes: &[u8],
    stdout: &mut dyn Write,
) -> Result<(), Error> {
    match dest {
        Some(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                if !parent.exists() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        Error::new(
                            ErrorKind::Io,
                            format!("Could not create folder {}: {e}", parent.display()),
                        )
                    })?;
                }
            }
            std::fs::write(path, bytes).map_err(|e| {
                Error::new(
                    ErrorKind::Io,
                    format!("Could not write output file {}: {e}", path.display()),
                )
            })
        }
        None => stdout
            .write_all(bytes)
            .and_then(|()| stdout.flush())
            .map_err(|e| Error::new(ErrorKind::Io, format!("Could not write to stdout: {e}"))),
    }
}

pub fn write_text_stdout(text: &str, stdout: &mut dyn Write) -> Result<(), Error> {
    stdout
        .write_all(text.as_bytes())
        .and_then(|()| {
            if !text.ends_with('\n') {
                stdout.write_all(b"\n")?;
            }
            stdout.flush()
        })
        .map_err(|e| Error::new(ErrorKind::Io, format!("Could not write to stdout: {e}")))
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}
