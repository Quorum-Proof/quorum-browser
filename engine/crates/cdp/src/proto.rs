//! Protocol plumbing: errors, ids and message shapes.
use serde_json::{json, Map, Value as J};
use std::sync::atomic::{AtomicU64, Ordering};

/// A protocol error as Chrome reports it: `{"code": .., "message": ..}`.
#[derive(Debug, Clone)]
pub struct CdpError { pub code: i64, pub message: String }
impl CdpError {
    pub fn server(m: impl Into<String>) -> Self { Self { code: -32000, message: m.into() } }
    pub fn invalid(m: impl Into<String>) -> Self { Self { code: -32602, message: m.into() } }
    pub fn not_found(method: &str) -> Self { Self { code: -32601, message: format!("'{method}' wasn't found") } }
    /// A known method asked for something Anvil cannot do. Never answered with an empty success.
    pub fn unsupported(what: impl std::fmt::Display) -> Self { Self::server(format!("Anvil does not support {what}")) }
}
impl From<anvil_types::Error> for CdpError {
    fn from(e: anvil_types::Error) -> Self { Self::server(e.to_string()) }
}
pub type Res = std::result::Result<J, CdpError>;

pub fn response(id: &J, session: Option<&str>, r: &Res) -> String {
    if trace() { if let Err(e) = r { eprintln!("anvil-cdp trace: error for id {id}: {}", e.message); } }
    let mut m = Map::new();
    m.insert("id".into(), id.clone());
    match r {
        Ok(v) => { m.insert("result".into(), v.clone()); }
        Err(e) => { m.insert("error".into(), json!({"code": e.code, "message": e.message})); }
    }
    if let Some(s) = session { m.insert("sessionId".into(), J::String(s.into())); }
    J::Object(m).to_string()
}

pub fn event(method: &str, params: J, session: Option<&str>) -> String {
    let mut m = Map::new();
    m.insert("method".into(), J::String(method.into()));
    m.insert("params".into(), params);
    if let Some(s) = session { m.insert("sessionId".into(), J::String(s.into())); }
    J::Object(m).to_string()
}

static COUNTER: AtomicU64 = AtomicU64::new(1);
/// A 32-hex-digit id in the style Chrome uses for targets, contexts and loaders.
pub fn new_id() -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut x = (t as u64) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (std::process::id() as u64).rotate_left(32);
    let mut out = String::with_capacity(32);
    for _ in 0..2 {
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        out.push_str(&format!("{:016X}", x.wrapping_add(n)));
    }
    out
}
pub fn next_int() -> u64 { COUNTER.fetch_add(1, Ordering::Relaxed) }

pub fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
/// Monotonic seconds, the clock Chrome uses for `timestamp` fields.
pub fn mono_secs() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() + 1.0
}

pub fn p_str<'a>(p: &'a J, k: &str) -> Option<&'a str> { p.get(k).and_then(J::as_str) }
pub fn p_bool(p: &J, k: &str) -> bool { p.get(k).and_then(J::as_bool).unwrap_or(false) }
pub fn p_f64(p: &J, k: &str) -> Option<f64> { p.get(k).and_then(J::as_f64) }
pub fn need_str<'a>(p: &'a J, k: &str) -> Result<&'a str, CdpError> {
    p_str(p, k).ok_or_else(|| CdpError::invalid(format!("Invalid parameters: {k}: string value expected")))
}

/// Methods that are accepted without effect because Anvil already behaves the way they ask
/// for, or has nothing they could change. Logged once each so nothing passes unseen.
pub fn note_no_effect(method: &str, why: &str) {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if g.get_or_insert_with(HashSet::new).insert(method.to_string()) {
        eprintln!("anvil-cdp: {method} accepted without effect: {why}");
    }
}

/// `ANVIL_CDP_TRACE=1` logs every message in and every error out.
pub fn trace() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("ANVIL_CDP_TRACE").map_or(false, |v| v != "0"))
}
pub fn trace_out() -> bool { trace() && std::env::var("ANVIL_CDP_TRACE").map_or(false, |v| v == "2") }
