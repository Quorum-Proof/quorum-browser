use anvil_mcp::{serve_io, serve_io_with_extractor, PROTOCOL_VERSION};
use anvil_types::{
    Error, ErrorKind, LoadReport, NodeId, PageApi, PageFactory, Point, Rect, Result, Value as PageValue,
    Viewport, WaitUntil,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

/// In-memory blocking byte pipe for testing stdio transport without OS pipe limits.
struct MemPipe;

struct PipeState {
    buf: VecDeque<u8>,
    closed: bool,
}

impl MemPipe {
    fn pair() -> (PipeWriter, PipeReader) {
        let inner = Arc::new((Mutex::new(PipeState { buf: VecDeque::new(), closed: false }), Condvar::new()));
        (PipeWriter { inner: Arc::clone(&inner) }, PipeReader { inner })
    }
}

struct PipeWriter {
    inner: Arc<(Mutex<PipeState>, Condvar)>,
}

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (lock, cvar) = &*self.inner;
        let mut st = lock.lock().unwrap();
        if st.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"));
        }
        st.buf.extend(buf);
        cvar.notify_all();
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.inner;
        let mut st = lock.lock().unwrap();
        st.closed = true;
        cvar.notify_all();
    }
}

struct PipeReader {
    inner: Arc<(Mutex<PipeState>, Condvar)>,
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let (lock, cvar) = &*self.inner;
        let mut st = lock.lock().unwrap();
        while st.buf.is_empty() && !st.closed {
            st = cvar.wait(st).unwrap();
        }
        let mut n = 0;
        while n < out.len() {
            match st.buf.pop_front() {
                Some(b) => {
                    out[n] = b;
                    n += 1;
                }
                None => break,
            }
        }
        Ok(n)
    }
}

struct FakePage {
    _not_send: PhantomData<Rc<()>>,
    url: String,
    title: String,
    html: String,
    nodes: HashMap<String, Vec<NodeId>>,
    bounds: HashMap<NodeId, Rect>,
    log: Arc<Mutex<Vec<String>>>,
    error_mode: bool,
    wait_block: Option<Arc<AtomicBool>>,
    pump_count: usize,
    eval_result: PageValue,
}

impl FakePage {
    fn new(log: Arc<Mutex<Vec<String>>>) -> Self {
        let mut nodes = HashMap::new();
        nodes.insert("button.go".to_string(), vec![NodeId(12)]);
        nodes.insert("input#name".to_string(), vec![NodeId(7)]);
        nodes.insert(".item".to_string(), vec![NodeId(1), NodeId(2), NodeId(3)]);
        let mut bounds = HashMap::new();
        bounds.insert(NodeId(12), Rect::new(10.0, 20.0, 100.0, 40.0));
        bounds.insert(NodeId(7), Rect::new(0.0, 0.0, 200.0, 30.0));
        bounds.insert(NodeId(1), Rect::new(0.0, 0.0, 10.0, 10.0));
        bounds.insert(NodeId(2), Rect::new(0.0, 12.0, 10.0, 10.0));
        bounds.insert(NodeId(3), Rect::new(0.0, 24.0, 10.0, 10.0));
        Self {
            _not_send: PhantomData,
            url: "about:blank".to_string(),
            title: String::new(),
            html: String::new(),
            nodes,
            bounds,
            log,
            error_mode: false,
            wait_block: None,
            pump_count: 0,
            eval_result: PageValue::Num(42.0),
        }
    }
}

impl PageApi for FakePage {
    fn goto(&mut self, url: &str, _wait: WaitUntil, _timeout_ms: u64) -> Result<LoadReport> {
        self.log.lock().unwrap().push(format!("goto:{url}:{:?}", thread::current().id()));
        if url.contains("fail.example") || self.error_mode {
            return Err(Error::new(ErrorKind::Http, "HTTP 503 upstream overloaded"));
        }
        if url.contains("slow.example") {
            if let Some(flag) = &self.wait_block {
                flag.store(true, Ordering::Release);
            }
            self.url = url.to_string();
            self.title = "Slow".to_string();
            self.html = "<p>slow</p>".to_string();
            return Ok(LoadReport { url: self.url.clone(), status: 200, settled: false, ..Default::default() });
        }
        if url.contains("big.example") {
            let chunk = "Hello world é🚀 line!\n";
            let repeated = chunk.repeat(4000); // ~96 KiB (> 32 KiB default)
            self.url = url.to_string();
            self.title = "Big Page".to_string();
            self.html = format!("<html><body><p>{repeated}</p></body></html>");
            return Ok(LoadReport { url: self.url.clone(), status: 200, settled: true, ..Default::default() });
        }
        self.url = url.to_string();
        self.title = "Example Title".to_string();
        self.html = r#"<html><head><title>Example Title</title></head><body><script>evil()</script><div style="display:none">hidden injection</div><main><h1>Hello Anvil</h1><p>Welcome &amp; enjoy.</p></main></body></html>"#.to_string();
        Ok(LoadReport { url: self.url.clone(), status: 200, settled: true, ..Default::default() })
    }
    fn set_content(&mut self, html: &str, base_url: &str) -> Result<LoadReport> {
        self.url = base_url.to_string();
        self.html = html.to_string();
        Ok(LoadReport { url: self.url.clone(), status: 200, settled: true, ..Default::default() })
    }
    fn url(&self) -> String { self.url.clone() }
    fn title(&self) -> String { self.title.clone() }
    fn html(&self) -> String { self.html.clone() }
    fn eval(&mut self, source: &str) -> Result<PageValue> {
        if source.contains("throw") {
            return Err(Error::new(ErrorKind::Script, "ReferenceError: boom is not defined"));
        }
        self.log.lock().unwrap().push(format!("eval:{source}"));
        Ok(self.eval_result.clone())
    }
    fn pump(&mut self, _max_ms: u64) -> Result<bool> {
        self.pump_count += 1;
        if self.url.contains("slow.example") {
            thread::sleep(Duration::from_millis(15));
            return Ok(false);
        }
        Ok(true)
    }
    fn query(&self, selector: &str) -> Result<Vec<NodeId>> {
        if selector == "???" {
            return Err(Error::new(ErrorKind::Parse, "invalid CSS selector '???'"));
        }
        Ok(self.nodes.get(selector).cloned().unwrap_or_default())
    }
    fn bounds(&mut self, node: NodeId) -> Result<Option<Rect>> {
        Ok(self.bounds.get(&node).copied())
    }
    fn click(&mut self, at: Point) -> Result<()> {
        self.log.lock().unwrap().push(format!("click:{:.0},{:.0}", at.x, at.y));
        Ok(())
    }
    fn type_text(&mut self, text: &str) -> Result<()> {
        self.log.lock().unwrap().push(format!("type:{text}"));
        Ok(())
    }
    fn press(&mut self, key: &str) -> Result<()> {
        self.log.lock().unwrap().push(format!("press:{key}"));
        Ok(())
    }
    fn scroll_to(&mut self, at: Point) -> Result<()> {
        self.log.lock().unwrap().push(format!("scroll:{:.0},{:.0}", at.x, at.y));
        Ok(())
    }
    fn set_viewport(&mut self, _v: Viewport) -> Result<()> { Ok(()) }
    fn screenshot_png(&mut self, full_page: bool) -> Result<Vec<u8>> {
        self.log.lock().unwrap().push(format!("screenshot:{full_page}"));
        Ok(vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    }
}

struct Harness {
    tx: Option<PipeWriter>,
    rx: BufReader<PipeReader>,
    server: Option<thread::JoinHandle<Result<()>>>,
}

impl Harness {
    fn start(factory: PageFactory) -> Self {
        let (in_w, in_r) = MemPipe::pair();
        let (out_w, out_r) = MemPipe::pair();
        let server = thread::spawn(move || serve_io(BufReader::new(in_r), out_w, factory));
        Self { tx: Some(in_w), rx: BufReader::new(out_r), server: Some(server) }
    }

    fn start_with_extractor(factory: PageFactory, ext: anvil_mcp::HtmlExtractor) -> Self {
        let (in_w, in_r) = MemPipe::pair();
        let (out_w, out_r) = MemPipe::pair();
        let server = thread::spawn(move || serve_io_with_extractor(BufReader::new(in_r), out_w, factory, ext));
        Self { tx: Some(in_w), rx: BufReader::new(out_r), server: Some(server) }
    }

    fn send(&mut self, line: &str) {
        let tx = self.tx.as_mut().expect("input already closed");
        writeln!(tx, "{line}").unwrap();
        tx.flush().unwrap();
    }

    fn send_json(&mut self, v: &Value) {
        self.send(&serde_json::to_string(v).unwrap());
    }

    fn recv(&mut self) -> Value {
        let mut line = String::new();
        let n = self.rx.read_line(&mut line).unwrap();
        assert!(n > 0, "unexpected EOF waiting for server response");
        serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("invalid JSON from server: {e}: {line}"))
    }

    fn finish(mut self) {
        self.tx.take();
        if let Some(h) = self.server.take() {
            h.join().unwrap().unwrap();
        }
    }

    fn finish_and_read_rest(mut self) -> String {
        self.tx.take();
        if let Some(h) = self.server.take() {
            h.join().unwrap().unwrap();
        }
        let mut rest = String::new();
        self.rx.read_to_string(&mut rest).unwrap();
        rest
    }
}

fn make_factory(log: Arc<Mutex<Vec<String>>>) -> PageFactory {
    Arc::new(move || Ok(Box::new(FakePage::new(Arc::clone(&log)))))
}

#[test]
fn handshake_2025_and_stateless_discover_2026() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut h = Harness::start(make_factory(Arc::clone(&log)));

    // Legacy 2025-11-25 initialize handshake + initialized notification.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1.0" }
        }
    }));
    let r = h.recv();
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(r["result"]["serverInfo"]["name"], "anvil-mcp");
    h.send_json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    // 2026-07-28 stateless discovery.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "server/discover",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": PROTOCOL_VERSION } }
    }));
    let d = h.recv();
    assert_eq!(d["id"], 2);
    assert_eq!(d["result"]["resultType"], "complete");
    assert!(d["result"]["supportedVersions"].as_array().unwrap().contains(&json!("2026-07-28")));

    // Tool list keeps the original order and appends the nine driver tools.
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }));
    let tools = h.recv();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["open", "read", "find", "click", "type", "press", "scroll", "screenshot", "evaluate", "wait_for", "tabs", "close", "hover", "focus", "fill", "select", "check", "resize", "history", "dialog", "downloads"]
    );
    h.finish();
}

#[test]
fn version_mismatch_bad_json_and_unknown_tool() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut h = Harness::start(make_factory(Arc::clone(&log)));

    // Version mismatch on initialize.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "1999-01-01", "capabilities": {}, "clientInfo": { "name": "old", "version": "0" } }
    }));
    let r = h.recv();
    assert_eq!(r["error"]["code"], -32022);
    assert!(r["error"]["data"]["supported"].as_array().unwrap().contains(&json!(PROTOCOL_VERSION)));
    assert_eq!(r["error"]["data"]["requested"], "1999-01-01");

    // Version mismatch on 2026-07-28 per-request _meta.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-12-31" } }
    }));
    let r2 = h.recv();
    assert_eq!(r2["error"]["code"], -32022);
    assert_eq!(r2["error"]["data"]["requested"], "2099-12-31");

    // Bad JSON.
    h.send("{not valid json");
    let bad = h.recv();
    assert_eq!(bad["error"]["code"], -32700);
    assert!(bad["id"].is_null());

    // Invalid JSON-RPC envelope (batch array rejected).
    h.send("[]");
    let batch = h.recv();
    assert_eq!(batch["error"]["code"], -32600);

    // Unknown method.
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "nope/method" }));
    assert_eq!(h.recv()["error"]["code"], -32601);

    // Unknown tool.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": { "name": "teleport", "arguments": {} }
    }));
    let unk = h.recv();
    assert_eq!(unk["error"]["code"], -32602);
    assert!(unk["error"]["message"].as_str().unwrap().contains("unknown tool"));

    h.finish();
}

#[test]
fn cancelled_request_stops_and_sends_no_response() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut h = Harness::start(make_factory(Arc::clone(&log)));

    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "open", "arguments": { "url": "https://slow.example" } }
    }));
    let open_res = h.recv();
    assert_eq!(open_res["id"], 1);
    assert!(open_res["result"]["content"][0]["text"].as_str().unwrap().contains("t1"));

    // Start a long wait_for on t1, then cancel it while in-flight.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "tools/call",
        "params": { "name": "wait_for", "arguments": { "tab": "t1", "settled": true, "timeout_ms": 15000 } }
    }));
    // Open a second tab while t1 is busy — must respond immediately without waiting for t1.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 100,
        "method": "tools/call",
        "params": { "name": "open", "arguments": { "url": "https://example.com" } }
    }));
    let t2_res = h.recv();
    assert_eq!(t2_res["id"], 100);
    assert!(t2_res["result"]["content"][0]["text"].as_str().unwrap().contains("t2"));

    // Now cancel request 99 and send ping 101. We must see 101, never 99.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": 99, "reason": "user aborted" }
    }));
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 101, "method": "ping" }));
    let ping_res = h.recv();
    assert_eq!(ping_res["id"], 101);

    let leftover = h.finish_and_read_rest();
    assert!(leftover.is_empty(), "cancelled request 99 unexpectedly emitted: {leftover}");
    let recorded = log.lock().unwrap();
    let t1_thread = recorded.iter().find(|s| s.starts_with("goto:https://slow.example:")).unwrap();
    let t2_thread = recorded.iter().find(|s| s.starts_with("goto:https://example.com:")).unwrap();
    assert_ne!(
        t1_thread.rsplit(':').next().unwrap(),
        t2_thread.rsplit(':').next().unwrap(),
        "tabs must run on separate threads"
    );
}

#[test]
fn page_errors_become_tool_errors_with_real_reason() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut h = Harness::start(make_factory(Arc::clone(&log)));

    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "open", "arguments": { "url": "https://fail.example" } }
    }));
    let r = h.recv();
    assert_eq!(r["result"]["isError"], true);
    let txt = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt.contains("Http") && txt.contains("HTTP 503 upstream overloaded"), "got: {txt}");

    // Open a good page, then trigger script error and bad selector error.
    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "open", "arguments": { "url": "https://example.com" } }
    }));
    let _ = h.recv();

    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": { "name": "evaluate", "arguments": { "tab": "t2", "script": "throw new Error()" } }
    }));
    let er = h.recv();
    assert_eq!(er["result"]["isError"], true);
    assert!(er["result"]["content"][0]["text"].as_str().unwrap().contains("ReferenceError: boom is not defined"));

    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": { "name": "find", "arguments": { "tab": "t2", "selector": "???" } }
    }));
    let fr = h.recv();
    assert_eq!(fr["result"]["isError"], true);
    assert!(fr["result"]["content"][0]["text"].as_str().unwrap().contains("invalid CSS selector"));

    h.finish();
}

#[test]
fn large_page_truncates_and_paginates_cleanly_across_utf8() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut h = Harness::start(make_factory(Arc::clone(&log)));

    h.send_json(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "open", "arguments": { "url": "https://big.example" } }
    }));
    let _ = h.recv();

    let mut offset = 0usize;
    let mut chunks = 0usize;
    let mut seen_body = String::new();
    loop {
        h.send_json(&json!({
            "jsonrpc": "2.0",
            "id": 10 + chunks,
            "method": "tools/call",
            "params": { "name": "read", "arguments": { "tab": "t1", "offset": offset } }
        }));
        let r = h.recv();
        assert_ne!(r["result"]["isError"], true);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("<untrusted-content "));
        assert!(text.contains("</untrusted-content "));
        let start = text.find('\n').unwrap() + 1;
        let end = text.rfind("\n</untrusted-content ").unwrap();
        seen_body.push_str(&text[start..end]);
        chunks += 1;
        if let Some(pos) = text.find("offset=") {
            let tail = &text[text.rfind("offset=").unwrap() + 7..];
            if text.contains("truncated: showing bytes") {
                let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
                let next: usize = digits.parse().unwrap();
                assert!(next > offset, "pagination must advance");
                offset = next;
                assert!(chunks < 20, "pagination loop ran too long");
                continue;
            }
            let _ = pos;
        }
        assert!(text.contains("complete:"));
        break;
    }
    assert!(chunks >= 3, "expected >=3 chunks for ~96 KiB page, got {chunks}");
    let normalized = seen_body.replace('\n', "");
    assert_eq!(
        normalized.matches("Hello world é🚀 line!").count(),
        4000,
        "pagination must preserve every byte across UTF-8 boundaries"
    );
    h.finish();
}

#[test]
fn all_tools_and_selector_or_ref_and_multi_tab_and_extractor_hook() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&hits);
    let custom_ext: anvil_mcp::HtmlExtractor = Arc::new(move |html, _url, main_only| {
        hits_c.fetch_add(1, Ordering::Relaxed);
        format!("[custom main={main_only}] len={}", html.len())
    });

    let mut h = Harness::start_with_extractor(make_factory(Arc::clone(&log)), custom_ext);

    h.send_json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "open", "arguments": { "url": "https://example.com" } } }));
    assert!(h.recv()["result"]["content"][0]["text"].as_str().unwrap().contains("t1"));

    // Custom extractor hook invoked on read.
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "read", "arguments": { "tab": "t1", "main_only": true } } }));
    let read_txt = h.recv()["result"]["content"][0]["text"].as_str().unwrap().to_string();
    assert!(read_txt.contains("[custom main=true]"));
    assert_eq!(hits.load(Ordering::Relaxed), 1);

    // Find returns ref n12.
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "find", "arguments": { "tab": "t1", "selector": "button.go" } } }));
    assert!(h.recv()["result"]["content"][0]["text"].as_str().unwrap().contains("n12"));

    // Click by ref n12 hits center (60, 40).
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "click", "arguments": { "tab": "t1", "target": "n12" } } }));
    assert!(h.recv()["result"]["content"][0]["text"].as_str().unwrap().contains("(60, 40)"));

    // Type by CSS selector clicks center (100, 15) then types.
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "type", "arguments": { "tab": "t1", "target": "input#name", "text": "hello" } } }));
    assert_eq!(h.recv()["result"]["isError"], Value::Null);

    // Press, scroll, screenshot (image content), evaluate, wait_for, tabs, close.
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "press", "arguments": { "tab": "t1", "key": "Enter" } } }));
    let _ = h.recv();
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "scroll", "arguments": { "tab": "t1", "target": "n12" } } }));
    let _ = h.recv();
    h.send_json(&json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": { "name": "screenshot", "arguments": { "tab": "t1", "full_page": true } } }));
    let ss = h.recv();
    assert_eq!(ss["result"]["content"][0]["type"], "image");
    assert_eq!(ss["result"]["content"][0]["mimeType"], "image/png");
    assert_eq!(ss["result"]["content"][0]["data"], "iVBORw0KGgo=");

    h.send_json(&json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "evaluate", "arguments": { "tab": "t1", "script": "21 * 2" } } }));
    let ev = h.recv();
    let ev_txt = ev["result"]["content"][0]["text"].as_str().unwrap();
    assert!(ev_txt.contains("42") && ev_txt.contains("<untrusted-content "));

    h.send_json(&json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": { "name": "wait_for", "arguments": { "tab": "t1", "selector": "button.go" } } }));
    assert!(h.recv()["result"]["content"][0]["text"].as_str().unwrap().contains("n12"));

    h.send_json(&json!({ "jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": { "name": "tabs", "arguments": {} } }));
    let tabs_txt = h.recv()["result"]["content"][0]["text"].as_str().unwrap().to_string();
    assert!(tabs_txt.contains("t1:") && tabs_txt.contains("untrusted-url") && tabs_txt.contains("untrusted-title"));

    h.send_json(&json!({ "jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": { "name": "close", "arguments": { "tab": "t1" } } }));
    assert!(h.recv()["result"]["content"][0]["text"].as_str().unwrap().contains("Closed tab t1"));

    h.send_json(&json!({ "jsonrpc": "2.0", "id": 13, "method": "tools/call", "params": { "name": "tabs", "arguments": {} } }));
    assert!(h.recv()["result"]["content"][0]["text"].as_str().unwrap().contains("No open tabs"));

    let recorded = log.lock().unwrap();
    assert!(recorded.iter().any(|s| s == "click:60,40"));
    assert!(recorded.iter().any(|s| s == "click:100,15"));
    assert!(recorded.iter().any(|s| s == "type:hello"));
    assert!(recorded.iter().any(|s| s == "press:Enter"));
    assert!(recorded.iter().any(|s| s == "scroll:10,20"));
    assert!(recorded.iter().any(|s| s == "screenshot:true"));

    h.finish();
}
