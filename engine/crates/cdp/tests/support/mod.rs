//! Fake pages for testing the DevTools server without the real engine.
//! `NodePage` runs page scripts in a Node child with jsdom (fake_page.js);
//! `ScriptedPage` has no JavaScript at all and records what it was asked to do.
#![allow(dead_code)]
use anvil_types::*;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

pub fn crate_dir() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")) }
pub fn node_modules() -> PathBuf {
    std::env::var_os("ANVIL_NODE_MODULES").map(PathBuf::from).unwrap_or_else(|| crate_dir().join("../../../node/node_modules"))
}
pub fn node_available() -> bool {
    node_modules().join("jsdom").exists() && Command::new("node").arg("--version").output().map_or(false, |o| o.status.success())
}

struct Pipes { child: Child, stdin: ChildStdin, stdout: BufReader<ChildStdout> }
pub struct NodePage { io: std::cell::RefCell<Pipes>, view: Viewport }
impl NodePage {
    pub fn spawn() -> Result<Self> {
        let mut child = Command::new("node")
            .arg(crate_dir().join("tests/support/fake_page.js"))
            .arg(crate_dir().join("tests/fixtures"))
            .env("NODE_PATH", node_modules())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit())
            .spawn().map_err(|e| Error::new(ErrorKind::Io, format!("node: {e}")))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Ok(NodePage { io: std::cell::RefCell::new(Pipes { child, stdin, stdout }), view: Viewport::default() })
    }
    fn op(&self, msg: J) -> Result<J> {
        let line = msg.to_string() + "\n";
        let mut io = self.io.borrow_mut();
        io.stdin.write_all(line.as_bytes()).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
        let mut out = String::new();
        io.stdout.read_line(&mut out).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
        let j: J = serde_json::from_str(&out).map_err(|e| Error::new(ErrorKind::Parse, format!("fake page reply: {e}: {out}")))?;
        if let Some(e) = j.get("err") {
            let kind = match j["kind"].as_str() { Some("Blocked") => ErrorKind::Blocked, Some("Parse") => ErrorKind::Parse, _ => ErrorKind::Script };
            return Err(Error::new(kind, e.as_str().unwrap_or("error")));
        }
        Ok(j["ok"].clone())
    }
}
impl Drop for NodePage { fn drop(&mut self) { let io = self.io.get_mut(); let _ = io.child.kill(); let _ = io.child.wait(); } }

fn to_value(j: &J) -> Value {
    match j["t"].as_str() {
        Some("u") => Value::Undefined,
        Some("n") => Value::Null,
        Some("b") => Value::Bool(j["v"].as_bool().unwrap_or(false)),
        Some("num") => j["v"].as_f64().map(Value::Num).unwrap_or(Value::Num(f64::NAN)),
        Some("s") => Value::Str(j["v"].as_str().unwrap_or("").into()),
        Some("node") => Value::Num(j["id"].as_f64().unwrap_or(-1.0)),
        Some("l") => Value::List(j["v"].as_array().map(|a| a.iter().map(to_value).collect()).unwrap_or_default()),
        Some("m") => Value::Map(j["v"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), to_value(v))).collect::<BTreeMap<_, _>>()).unwrap_or_default()),
        _ => Value::Undefined,
    }
}
fn to_report(j: J) -> LoadReport {
    LoadReport {
        url: j["url"].as_str().unwrap_or("").into(),
        status: j["status"].as_u64().unwrap_or(0) as u16,
        settled: j["settled"].as_bool().unwrap_or(true),
        script_errors: j["script_errors"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        failed_requests: vec![],
        console: j["console"].as_array().map(|a| a.iter().map(|c| ConsoleMessage { level: c["level"].as_str().unwrap_or("log").into(), text: c["text"].as_str().unwrap_or("").into() }).collect()).unwrap_or_default(),
        elapsed_ms: 1,
    }
}

/// A flat PNG; the fake has no painter.
pub fn solid_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h { for x in 0..w { data.extend_from_slice(&[rgba[0], rgba[1] ^ (y as u8), rgba[2] ^ (x as u8), rgba[3]]); } }
        wr.write_image_data(&data).unwrap();
    }
    out
}

impl PageApi for NodePage {
    fn goto(&mut self, url: &str, _w: WaitUntil, _t: u64) -> Result<LoadReport> { self.op(json!({"op": "goto", "url": url})).map(to_report) }
    fn set_content(&mut self, html: &str, base: &str) -> Result<LoadReport> { self.op(json!({"op": "set_content", "html": html, "base": base})).map(to_report) }
    fn url(&self) -> String { self.op(json!({"op": "url"})).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default() }
    fn title(&self) -> String { self.op(json!({"op": "title"})).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default() }
    fn html(&self) -> String { self.op(json!({"op": "html"})).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default() }
    fn eval(&mut self, source: &str) -> Result<Value> { self.op(json!({"op": "eval", "src": source})).map(|v| to_value(&v)) }
    fn pump(&mut self, max_ms: u64) -> Result<bool> { self.op(json!({"op": "pump", "ms": max_ms})).map(|v| v.as_bool().unwrap_or(false)) }
    fn query(&self, selector: &str) -> Result<Vec<NodeId>> {
        self.op(json!({"op": "query", "sel": selector})).map(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).map(|x| NodeId(x as u32)).collect()).unwrap_or_default())
    }
    fn bounds(&mut self, node: NodeId) -> Result<Option<Rect>> {
        let v = self.op(json!({"op": "bounds", "id": node.0}))?;
        Ok(if v.is_null() { None } else { Some(Rect::new(v["x"].as_f64().unwrap_or(0.0) as f32, v["y"].as_f64().unwrap_or(0.0) as f32, v["w"].as_f64().unwrap_or(0.0) as f32, v["h"].as_f64().unwrap_or(0.0) as f32)) })
    }
    fn click(&mut self, at: Point) -> Result<()> { self.op(json!({"op": "click", "x": at.x, "y": at.y})).map(|_| ()) }
    fn type_text(&mut self, text: &str) -> Result<()> { self.op(json!({"op": "type", "text": text})).map(|_| ()) }
    fn press(&mut self, key: &str) -> Result<()> { self.op(json!({"op": "press", "key": key})).map(|_| ()) }
    fn scroll_to(&mut self, at: Point) -> Result<()> { self.op(json!({"op": "scroll", "x": at.x, "y": at.y})).map(|_| ()) }
    fn set_viewport(&mut self, v: Viewport) -> Result<()> { self.view = v; self.op(json!({"op": "viewport", "w": v.width, "h": v.height, "s": v.scale})).map(|_| ()) }
    fn screenshot_png(&mut self, full_page: bool) -> Result<Vec<u8>> {
        let s = self.op(json!({"op": "size", "full": full_page}))?;
        let k = s["s"].as_f64().unwrap_or(1.0);
        let w = (s["w"].as_f64().unwrap_or(1.0) * k).round().max(1.0) as u32;
        let h = (s["h"].as_f64().unwrap_or(1.0) * k).round().max(1.0) as u32;
        Ok(solid_png(w, h, [240, 240, 240, 255]))
    }
}

pub fn node_factory() -> PageFactory { Arc::new(|| Ok(Box::new(NodePage::spawn()?) as Box<dyn PageApi>)) }

/// No JavaScript: eval fails. Records calls so tests can check what reached the page.
#[derive(Default)]
pub struct Log { pub calls: Vec<String> }
pub struct ScriptedPage { pub log: Arc<Mutex<Log>>, url: String, view: Viewport }
impl ScriptedPage {
    fn rec(&self, s: String) { self.log.lock().unwrap().calls.push(s); }
}
impl PageApi for ScriptedPage {
    fn goto(&mut self, url: &str, _w: WaitUntil, _t: u64) -> Result<LoadReport> {
        self.rec(format!("goto {url}"));
        if url.contains("unreachable") { return Err(Error::new(ErrorKind::Dns, "no such host")); }
        self.url = url.into();
        Ok(LoadReport { url: url.into(), status: 200, settled: true, console: vec![ConsoleMessage { level: "warn".into(), text: "from load".into() }], ..Default::default() })
    }
    fn set_content(&mut self, _h: &str, base: &str) -> Result<LoadReport> { self.rec("set_content".into()); Ok(LoadReport { url: base.into(), settled: true, ..Default::default() }) }
    fn url(&self) -> String { self.url.clone() }
    fn title(&self) -> String { "Scripted".into() }
    fn html(&self) -> String { String::new() }
    fn eval(&mut self, _s: &str) -> Result<Value> { Err(Error::new(ErrorKind::Unsupported, "scripted page runs no JavaScript")) }
    fn pump(&mut self, _m: u64) -> Result<bool> { Ok(true) }
    fn query(&self, _s: &str) -> Result<Vec<NodeId>> { Ok(vec![NodeId(3)]) }
    fn bounds(&mut self, _n: NodeId) -> Result<Option<Rect>> { Ok(None) }
    fn click(&mut self, at: Point) -> Result<()> { self.rec(format!("click {} {}", at.x, at.y)); Ok(()) }
    fn type_text(&mut self, t: &str) -> Result<()> { self.rec(format!("type {t}")); Ok(()) }
    fn press(&mut self, k: &str) -> Result<()> { self.rec(format!("press {k}")); Ok(()) }
    fn scroll_to(&mut self, at: Point) -> Result<()> { self.rec(format!("scroll {} {}", at.x, at.y)); Ok(()) }
    fn set_viewport(&mut self, v: Viewport) -> Result<()> { self.view = v; self.rec(format!("viewport {} {} {}", v.width, v.height, v.scale)); Ok(()) }
    fn screenshot_png(&mut self, full: bool) -> Result<Vec<u8>> { self.rec(format!("screenshot {full}")); Ok(solid_png(self.view.width as u32, self.view.height as u32, [10, 20, 30, 255])) }
}
pub fn scripted_factory(log: Arc<Mutex<Log>>) -> PageFactory {
    Arc::new(move || Ok(Box::new(ScriptedPage { log: log.clone(), url: "about:blank".into(), view: Viewport::default() }) as Box<dyn PageApi>))
}
