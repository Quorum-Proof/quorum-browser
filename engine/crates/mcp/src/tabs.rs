//! Multi-tab manager. Each `PageApi` is not `Send`, so each tab owns its own dedicated thread.

use crate::text::{frame_untrusted, frame_untrusted_inline};
use crate::tools::{
    error_result, image_result, opt_bool, opt_f32, opt_str, opt_u64, opt_usize, parse_ref, req_str,
    text_result, DEFAULT_FIND_LIMIT, DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_OPEN_TIMEOUT_MS,
    DEFAULT_WAIT_TIMEOUT_MS, MAX_OUTPUT_BYTES_LIMIT, MAX_WAIT_TIMEOUT_MS,
};
use crate::HtmlExtractor;
use anvil_types::{Error, ErrorKind, NodeId, PageApi, PageFactory, Point, Rect, Result, Value as PageValue, WaitUntil};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct TabMeta {
    pub url: String,
    pub title: String,
}

pub struct TabHandle {
    tx: Sender<TabMsg>,
    join: Option<JoinHandle<()>>,
    meta: Arc<Mutex<TabMeta>>,
}

pub enum TabMsg {
    Run {
        tool: String,
        args: Value,
        cancel: Arc<AtomicBool>,
        reply: Box<dyn FnOnce(Option<Value>) + Send>,
    },
    Shutdown,
}

pub struct TabManager {
    pages: PageFactory,
    extractor: HtmlExtractor,
    next_id: u64,
    tabs: BTreeMap<String, TabHandle>,
}

impl TabManager {
    pub fn new(pages: PageFactory, extractor: HtmlExtractor) -> Self {
        Self { pages, extractor, next_id: 1, tabs: BTreeMap::new() }
    }

    /// Creates a new tab thread and returns its id.
    pub fn create_tab(&mut self) -> Result<String> {
        let id = format!("t{}", self.next_id);
        self.next_id += 1;

        let pages = Arc::clone(&self.pages);
        let extractor = Arc::clone(&self.extractor);
        let meta = Arc::new(Mutex::new(TabMeta::default()));
        let meta_thread = Arc::clone(&meta);
        let tab_id = id.clone();
        let (tx, rx) = mpsc::channel::<TabMsg>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);

        let join = thread::Builder::new()
            .name(format!("anvil-mcp-{tab_id}"))
            .spawn(move || tab_loop(tab_id, pages, extractor, meta_thread, rx, ready_tx))
            .map_err(|e| Error::new(ErrorKind::Io, format!("spawn tab thread failed: {e}")))?;

        match ready_rx.recv() {
            Ok(Ok(())) => {
                self.tabs.insert(id.clone(), TabHandle { tx, join: Some(join), meta });
                Ok(id)
            }
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(Error::new(ErrorKind::Other, "tab thread exited during startup"))
            }
        }
    }

    pub fn send(&self, tab_id: &str, msg: TabMsg) -> std::result::Result<(), String> {
        let handle = self.tabs.get(tab_id).ok_or_else(|| format!("NotFound: tab '{tab_id}' does not exist"))?;
        handle.tx.send(msg).map_err(|_| format!("Other: tab '{tab_id}' thread is no longer running"))
    }

    pub fn list_tabs_result(&self) -> Value {
        if self.tabs.is_empty() {
            return text_result("No open tabs.".to_string());
        }
        let mut lines = Vec::with_capacity(self.tabs.len());
        for (id, handle) in &self.tabs {
            let meta = handle.meta.lock().unwrap_or_else(|e| e.into_inner()).clone();
            lines.push(format!(
                "{id}: {} | {}",
                frame_untrusted_inline("url", &meta.url),
                frame_untrusted_inline("title", &meta.title)
            ));
        }
        text_result(lines.join("\n"))
    }

    pub fn close_tab(&mut self, tab_id: &str) -> std::result::Result<Value, String> {
        let mut handle = self.tabs.remove(tab_id).ok_or_else(|| format!("NotFound: tab '{tab_id}' does not exist"))?;
        let _ = handle.tx.send(TabMsg::Shutdown);
        if let Some(join) = handle.join.take() {
            let _ = join.join();
        }
        Ok(text_result(format!("Closed tab {tab_id}.")))
    }

    pub fn shutdown_all(&mut self) {
        let handles: Vec<TabHandle> = std::mem::take(&mut self.tabs).into_values().collect();
        for handle in &handles {
            let _ = handle.tx.send(TabMsg::Shutdown);
        }
        for mut handle in handles {
            if let Some(join) = handle.join.take() {
                let _ = join.join();
            }
        }
    }
}

impl Drop for TabManager {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

fn tab_loop(
    tab_id: String,
    pages: PageFactory,
    extractor: HtmlExtractor,
    meta: Arc<Mutex<TabMeta>>,
    rx: Receiver<TabMsg>,
    ready_tx: mpsc::SyncSender<Result<()>>,
) {
    let mut page = match pages() {
        Ok(p) => {
            update_meta(&meta, p.as_ref());
            let _ = ready_tx.send(Ok(()));
            p
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };

    let mut refs=crate::refs::References::default();
    let mismatch=Arc::new(AtomicBool::new(false));
    while let Ok(msg) = rx.recv() {
        match msg {
            TabMsg::Shutdown => break,
            TabMsg::Run { tool, args, cancel, reply } => {
                if cancel.load(Ordering::Acquire) {
                    reply(None);
                    continue;
                }
                refs.sync(page.as_ref());
                let mut args=args;
                let field=if tool=="wait_for"{"selector"}else{"target"};
                if let Some(t)=args.get(field).and_then(Value::as_str){
                    match refs.native(t){
                        Ok(target)=>args[field]=Value::String(target),
                        Err(e)=>{reply(Some(error_result(e)));continue;}
                    }
                }
                let navigation=page.navigation_id();
                let mut outcome = execute_on_tab(&tab_id, page.as_mut(), &extractor, &tool, &args, &cancel,&mut refs,&mismatch);
                if mismatch.swap(false, Ordering::Relaxed) {
                    outcome=Some(error_result("Unexpected dialog dismissed. The action ran. Read the page before doing anything else.".into()));
                }
                if page.navigation_id()!=navigation {let _=page.set_dialog_handler(None);}
                update_meta(&meta, page.as_ref());
                if cancel.load(Ordering::Acquire) {
                    reply(None);
                } else {
                    reply(outcome);
                }
            }
        }
    }
}

fn update_meta(meta: &Arc<Mutex<TabMeta>>, page: &dyn PageApi) {
    let mut guard = meta.lock().unwrap_or_else(|e| e.into_inner());
    guard.url = page.url();
    guard.title = page.title();
}

/// Executes a tool call on the tab's owning thread. Returns `None` if cancelled before completion.
fn execute_on_tab(
    tab_id: &str,
    page: &mut dyn PageApi,
    extractor: &HtmlExtractor,
    tool: &str,
    args: &Value,
    cancel: &AtomicBool,
    refs:&mut crate::refs::References,
    mismatch:&Arc<AtomicBool>,
) -> Option<Value> {
    let res = match tool {
        "open" => do_open(tab_id, page, args),
        "read" => do_read(tab_id, page, extractor, args,refs),
        "find" => do_find(page, args,refs),
        "click" => do_click(page, args),
        "type" => do_type(page, args),
        "press" => do_press(page, args),
        "scroll" => do_scroll(page, args),
        "screenshot" => do_screenshot(page, args),
        "evaluate" => do_evaluate(tab_id, page, args),
        "wait_for" => return do_wait_for(page, args, cancel),
        op if crate::extra::EXTRA.contains(&op)=>crate::extra::perform(tab_id,page,op,args,mismatch),
        _ => Err(format!("Unsupported: tool '{tool}' cannot run on a tab")),
    };
    Some(match res {
        Ok(v) => v,
        Err(reason) => error_result(reason),
    })
}

fn do_open(tab_id: &str, page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    let url = req_str(args, "url")?;
    let wait = match opt_str(args, "wait")? {
        None | Some("load") => WaitUntil::Load,
        Some("domcontentloaded") => WaitUntil::DomContentLoaded,
        Some("settled") => WaitUntil::Settled,
        Some(other) => return Err(format!("invalid wait mode '{other}'")),
    };
    let timeout_ms = opt_u64(args, "timeout_ms", DEFAULT_OPEN_TIMEOUT_MS)?.max(1);
    let report = page.goto(url, wait, timeout_ms).map_err(|e| e.to_string())?;
    let title = page.title();
    let mut msg = format!(
        "tab: {tab_id} | status: {} | settled: {} | elapsed_ms: {}\nurl: {}\ntitle: {}",
        report.status,
        report.settled,
        report.elapsed_ms,
        frame_untrusted_inline("url", &report.url),
        frame_untrusted_inline("title", &title)
    );
    if !report.script_errors.is_empty() {
        msg.push_str(&format!("\nscript_errors: {}", report.script_errors.len()));
    }
    if !report.failed_requests.is_empty() {
        msg.push_str(&format!("\nfailed_requests: {}", report.failed_requests.len()));
    }
    Ok(text_result(msg))
}

fn do_read(
    tab_id: &str,
    page: &mut dyn PageApi,
    extractor: &HtmlExtractor,
    args: &Value,
    refs:&mut crate::refs::References,
) -> std::result::Result<Value, String> {
    let offset = opt_usize(args, "offset", 0)?;
    let max_bytes = opt_usize(args, "max_bytes", DEFAULT_MAX_OUTPUT_BYTES)?.clamp(1, MAX_OUTPUT_BYTES_LIMIT);
    let main_only = opt_bool(args, "main_only", false)?;
    let format = opt_str(args, "format")?.unwrap_or("text");
    let url = page.url();
    use anvil_types::Reading;
    let body = if format == "html" {
        page.html()
    } else {
        let reading = match format {
            "text" => Reading::Text,
            "markdown" => Reading::Markdown,
            "links" => Reading::Links,
            "tables" => Reading::Tables,
            "snapshot" => Reading::Snapshot,
            other => return Err(format!("invalid format '{other}'")),
        };
        match page.read(reading, main_only) {
            Ok(s) => s,
            Err(e) if e.kind == ErrorKind::Unsupported && reading == Reading::Text =>
                extractor(&page.html(), &url, main_only),
            Err(e) => return Err(e.to_string()),
        }
    };
    let body=if format=="snapshot"{refs.snapshot(&body)}else{body};
    Ok(text_result(frame_untrusted("read", tab_id, &url, &body, offset, max_bytes)))
}

fn do_find(page: &mut dyn PageApi, args: &Value,refs:&mut crate::refs::References) -> std::result::Result<Value, String> {
    let selector = req_str(args, "selector")?;
    let offset = opt_usize(args, "offset", 0)?;
    let limit = opt_usize(args, "limit", DEFAULT_FIND_LIMIT)?.clamp(1, 500);
    let nodes = page.query(selector).map_err(|e| e.to_string())?;
    let total = nodes.len();
    if total == 0 {
        return Ok(text_result("0 matches.".to_string()));
    }
    let slice_start = offset.min(total);
    let slice_end = slice_start.saturating_add(limit).min(total);
    let mut out = format!("{total} matches (showing {slice_start}..{slice_end}):\n");
    let mut used = slice_start;
    for node in &nodes[slice_start..slice_end] {
        let label=refs.name(*node);
        let line = match page.bounds(*node).map_err(|e| e.to_string())? {
            Some(r) => format!("{label} (x={:.0}, y={:.0}, w={:.0}, h={:.0})\n", r.x, r.y, r.w, r.h),
            None => format!("{label} (no bounds)\n"),
        };
        if out.len() + line.len() > DEFAULT_MAX_OUTPUT_BYTES && used > slice_start {
            break;
        }
        out.push_str(&line);
        used += 1;
    }
    if used < total {
        out.push_str(&format!("truncated: call find with offset={used} to continue."));
    }
    Ok(text_result(out.trim_end().to_string()))
}

pub(crate) fn resolve_target_rect(page: &mut dyn PageApi, target: &str) -> std::result::Result<(NodeId, Rect), String> {
    let node = match parse_ref(target)? {
        Some(id) => id,
        None => {
            let nodes = page.query(target).map_err(|e| e.to_string())?;
            if nodes.len()>1 {return Err("Ambiguous target. Use a single ref.".into())}
            *nodes.first().ok_or_else(|| format!("NotFound: no element matched '{target}'"))?
        }
    };
    let rect = page
        .bounds(node)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("NotFound: element n{} has no layout bounds", node.0))?;
    Ok((node, rect))
}

fn do_click(page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    if let Some(target) = opt_str(args, "target")? {
        let (node, rect) = resolve_target_rect(page, target)?;
        if page.navigation_id().is_some(){
            let pt=page.drive_control(node,"click","").map_err(|e|e.to_string())?;
            return Ok(text_result(format!("Clicked at ({:.0}, {:.0}).",pt.x,pt.y)));
        }
        let center = rect.center();
        page.click(center).map_err(|e| e.to_string())?;
        Ok(text_result(format!("Clicked n{} at ({:.0}, {:.0}).", node.0, center.x, center.y)))
    } else {
        let x = opt_f32(args, "x")?.ok_or_else(|| "provide either 'target' or both 'x' and 'y'".to_string())?;
        let y = opt_f32(args, "y")?.ok_or_else(|| "provide either 'target' or both 'x' and 'y'".to_string())?;
        page.click(Point { x, y }).map_err(|e| e.to_string())?;
        Ok(text_result(format!("Clicked ({x:.0}, {y:.0}).")))
    }
}

fn do_type(page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    let text = req_str(args, "text")?;
    if let Some(target) = opt_str(args, "target")? {
        let (node, rect) = resolve_target_rect(page, target)?;
        if page.navigation_id().is_some(){
            page.drive_control(node,"type",text).map_err(|e|e.to_string())?;
            return Ok(text_result(format!("Typed {} bytes.", text.len())));
        }
        page.click(rect.center()).map_err(|e| e.to_string())?;
    }
    page.type_text(text).map_err(|e| e.to_string())?;
    Ok(text_result(format!("Typed {} bytes.", text.len())))
}

fn do_press(page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    let key = req_str(args, "key")?;
    page.press(key).map_err(|e| e.to_string())?;
    Ok(text_result(format!("Pressed {key}.")))
}

fn do_scroll(page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    let pt = if let Some(target) = opt_str(args, "target")? {
        let (n, rect) = resolve_target_rect(page, target)?;
        if page.navigation_id().is_some(){
            let pt=page.drive_control(n,"scroll_into_view","").map_err(|e|e.to_string())?;
            return Ok(text_result(format!("Scrolled to ({:.0}, {:.0}).",pt.x,pt.y)));
        }
        Point { x: rect.x, y: rect.y }
    } else {
        Point { x: opt_f32(args, "x")?.unwrap_or(0.0), y: opt_f32(args, "y")?.unwrap_or(0.0) }
    };
    page.scroll_to(pt).map_err(|e| e.to_string())?;
    Ok(text_result(format!("Scrolled to ({:.0}, {:.0}).", pt.x, pt.y)))
}

fn do_screenshot(page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    let full_page = opt_bool(args, "full_page", false)?;
    let png = page.screenshot_png(full_page).map_err(|e| e.to_string())?;
    Ok(image_result(&png))
}

fn do_evaluate(tab_id: &str, page: &mut dyn PageApi, args: &Value) -> std::result::Result<Value, String> {
    let script = req_str(args, "script")?;
    let offset = opt_usize(args, "offset", 0)?;
    let max_bytes = opt_usize(args, "max_bytes", DEFAULT_MAX_OUTPUT_BYTES)?.clamp(1, MAX_OUTPUT_BYTES_LIMIT);
    let val = page.eval(script).map_err(|e| e.to_string())?;
    let text = format_page_value(&val);
    let url = page.url();
    Ok(text_result(frame_untrusted("evaluate", tab_id, &url, &text, offset, max_bytes)))
}

fn do_wait_for(page: &mut dyn PageApi, args: &Value, cancel: &AtomicBool) -> Option<Value> {
    let selector = match opt_str(args, "selector") {
        Ok(s) => s,
        Err(e) => return Some(error_result(e)),
    };
    let settled = match opt_bool(args, "settled", false) {
        Ok(b) => b,
        Err(e) => return Some(error_result(e)),
    };
    let timeout_ms = match opt_u64(args, "timeout_ms", DEFAULT_WAIT_TIMEOUT_MS) {
        Ok(ms) => ms.clamp(1, MAX_WAIT_TIMEOUT_MS),
        Err(e) => return Some(error_result(e)),
    };

    let nav=page.navigation_id();
    let is_ref=selector.and_then(|s|parse_ref(s).ok().flatten()).is_some();
    let want_settled = settled || selector.is_none();
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);

    loop {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        // When both are requested, check the selector after the turn
        // that settled the page. A navigation can remove an earlier match.
        let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
        let quiet = match page.pump(left.clamp(1, 25)) {
            Ok(q) => q,
            Err(e) => return Some(error_result(e.to_string())),
        };
        if is_ref && page.navigation_id()!=nav {return Some(error_result("Stale reference after navigation".into()))}
        if !want_settled || quiet {
            let Some(sel) = selector else { return Some(text_result("Page settled.".to_string())) };
            match parse_ref(sel) {
                Ok(Some(id)) => match page.bounds(id) {
                    Ok(Some(_)) => return Some(text_result(format!("Ready: n{}.", id.0))),
                    Ok(None) => {}
                    Err(e) => return Some(error_result(e.to_string())),
                },
                Ok(None) => match page.query(sel) {
                    Ok(nodes) if !nodes.is_empty() => {
                        return Some(text_result(format!("Found {} match(es); first n{}.", nodes.len(), nodes[0].0)));
                    }
                    Ok(_) => {}
                    Err(e) => return Some(error_result(e.to_string())),
                },
                Err(e) => return Some(error_result(e)),
            }
        }
        if Instant::now() >= deadline {
            let reason = match selector {
                Some(sel) => format!("Timeout: timed out after {timeout_ms}ms waiting for '{sel}'"),
                None => format!("Timeout: timed out after {timeout_ms}ms waiting for page settle"),
            };
            return Some(error_result(reason));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn page_value_to_json(v: &PageValue) -> Value {
    match v {
        PageValue::Undefined => Value::String("undefined".to_string()),
        PageValue::Null => Value::Null,
        PageValue::Bool(b) => Value::Bool(*b),
        PageValue::Num(n) => serde_json::Number::from_f64(*n)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(n.to_string())),
        PageValue::Str(s) => Value::String(s.clone()),
        PageValue::Bytes(b) => Value::String(format!("<{} bytes>", b.len())),
        PageValue::List(items) => Value::Array(items.iter().map(page_value_to_json).collect()),
        PageValue::Map(map) => {
            let mut m = Map::new();
            for (k, val) in map {
                m.insert(k.clone(), page_value_to_json(val));
            }
            Value::Object(m)
        }
    }
}

fn format_page_value(v: &PageValue) -> String {
    match v {
        PageValue::Undefined => "undefined".to_string(),
        PageValue::Null => "null".to_string(),
        PageValue::Str(s) => s.clone(),
        _ => serde_json::to_string_pretty(&page_value_to_json(v)).unwrap_or_default(),
    }
}
