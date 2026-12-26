//! One tab: load, parse, style, run scripts, settle, act, draw.
//!
//! Coordinates: `click`, `bounds` and `PageApi::bounds` use viewport (client) coordinates, as
//! Playwright's `boundingBox` and `mouse.click` do; `scroll_to` takes the page point to put at
//! the viewport's top-left, as `window.scrollTo` does.
use anvil_dom::Document;
use anvil_js::Runtime;
use anvil_types::*;
use anvil_webapi::Host;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod control;
mod discover;
mod event_loop;
mod frame_policy;
pub mod forms;
mod input;
mod js;
mod loader;
mod nav;
mod render;
mod scripts;
pub mod urls;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;

pub use render::Geo;

#[derive(Clone)]
pub struct PageConfig { pub view: Viewport, pub fetcher: Arc<dyn Fetcher>, pub scripts: bool, pub images: bool }

/// Timers due within this window keep a page from counting as settled.
pub const SETTLE_WINDOW_MS: f64 = 500.0;
/// How long actions wait for a navigation they caused, and `set_content` for its load.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// Navigations one `goto` or action follows (redirect loops, refresh loops) before it stops.
pub const MAX_NAVIGATIONS: u32 = 20;
/// Report lists stop growing here so a chatty page can't eat memory.
const MAX_REPORT_ITEMS: usize = 500;

type Storage = HashMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Phase { Parsing, Deferred, Loading, Complete }

#[cfg(test)]
pub(crate) type FakeJs = Box<dyn FnMut(&Rc<Host>, &str, &[Value]) -> Result<Value>>;

pub struct Page {
    config: PageConfig,
    parent_origin: Option<String>,
    host: Rc<Host>,
    rt: Option<Runtime>,
    render: Rc<RefCell<render::Render>>,
    loader: loader::Loader,
    scripts: Vec<scripts::Script>,
    replay: Option<scripts::Replay>,
    blocked_on: Option<usize>,
    /// (document position, resource) of each parser-found stylesheet, so blocking scripts wait for earlier sheets.
    sheet_pos: Vec<(usize, usize)>,
    phase: Phase,
    seen: HashSet<NodeId>,
    img_src: HashMap<NodeId, String>,
    seen_version: Option<u64>,
    ready_now: Vec<usize>,
    report: LoadReport,
    status: u16,
    pending_nav: Option<Request>,
    pumping: bool,
    loading_document: Option<(loader::DocumentFetch, Option<usize>)>,
    /// From `<meta http-equiv=refresh>` or a Refresh header: (delay ms, URL), armed at load.
    refresh: Option<(f64, String)>,
    refresh_due: Option<(f64, String)>,
    navs: u32,
    /// Commits so far; tells callers a navigation happened.
    serial: u64,
    /// Per origin: (localStorage, sessionStorage).
    storage: HashMap<String, (Storage, Storage)>,
    last_frame: f64,
    last_layout: Option<Instant>,
    eval_seq: u64,
    eval_timeout: Duration,
    focus_value: Option<(NodeId, String)>,
    module_deadline: Rc<Cell<Instant>>,
    web_fonts_used: bool,
    warned: HashSet<&'static str>,
    parse: fn(&str) -> Document,
    dialog_handler: Option<DialogHandler>,
    downloads: Vec<Download>,
    hist: Vec<nav::HistEntry>,
    hist_index: usize,
    /// Set while a move through history loads its entry's URL again.
    traversal: Option<usize>,
    /// localStorage shared with the other tabs of this browser context, by origin.
    shared_local: Option<SharedLocalStorage>,
    #[cfg(test)]
    fake_js: Option<FakeJs>,
    #[cfg(test)] pub(crate) slow_picture: std::time::Duration,
}

/// localStorage of one browser context, by origin. Tabs read it when a document starts and write
/// it back when one ends, so two live tabs see each other's changes only after a navigation.
pub type SharedLocalStorage = Arc<std::sync::Mutex<HashMap<String, HashMap<String, String>>>>;

impl Page {
    pub fn new(config: PageConfig) -> Result<Self> {
        Self::build(config, true)
    }

    /// One-shot commands navigate immediately. Avoid starting and disposing
    /// an entire throwaway V8 runtime before the first document arrives.
    pub fn for_navigation(config: PageConfig) -> Result<Self> {
        Self::build(config, false)
    }

    fn build(config: PageConfig, blank: bool) -> Result<Self> {
        let host = Host::new(Document::new(), "about:blank", config.view, config.fetcher.clone());
        let fonts = anvil_text::Fonts::new();
        let mut p = Self {
            loader: loader::Loader::new(config.fetcher.clone()),
            render: Rc::new(RefCell::new(render::Render::new(fonts))),
            config, host, parent_origin: None, rt: None, scripts: vec![], replay: None, blocked_on: None, sheet_pos: vec![], phase: Phase::Complete,
            seen: HashSet::new(), img_src: HashMap::new(), seen_version: None, ready_now: vec![], report: LoadReport::default(), status: 0,
            pending_nav: None, pumping: false, loading_document: None, refresh: None, refresh_due: None, navs: 0, serial: 0, storage: HashMap::new(), last_frame: 0.0, last_layout: None,
            eval_seq: 0, eval_timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS), focus_value: None, module_deadline: Rc::new(Cell::new(Instant::now())), web_fonts_used: false, warned: HashSet::new(),
            parse: anvil_html::parse_document,
            dialog_handler: None, downloads: Vec::new(), hist: Vec::new(), hist_index: 0, traversal: None, shared_local: None,
            #[cfg(test)]
            fake_js: None,
            #[cfg(test)] slow_picture: std::time::Duration::ZERO,
        };
        if !blank { return Ok(p); }
        // Start on about:blank with a script engine, so eval works before the first goto.
        let blank = Response { url: "about:blank".into(), status: 200, headers: vec![("content-type".into(), "text/html".into())], body: vec![] };
        let deadline = Self::deadline_in(5_000);
        p.commit(blank, deadline);
        p.record_entry(None);
        p.run_until(event_loop::Until::Load, deadline);
        p.report = LoadReport::default();
        Ok(p)
    }
    /// The report of the last `goto`/`set_content`, updated by navigations that actions cause.
    /// Reload is a new document even when the current address ends in a fragment.
    pub fn reload(&mut self, wait: WaitUntil, timeout_ms: u64) -> Result<LoadReport> {
        self.traversal = Some(self.hist_index);
        let result = self.goto(&self.url(), wait, timeout_ms);
        self.traversal = None;
        result
    }
    pub fn last_report(&self) -> &LoadReport { &self.report }
    /// Shared state the web API ops use; for the DevTools and MCP servers.
    pub fn host(&self) -> &Rc<Host> { &self.host }
    pub fn viewport(&self) -> Viewport { self.host.view.get() }
    pub fn scroll(&self) -> Point { self.host.scroll.get() }
    /// How long `eval` waits for a returned promise (default 30 s).
    pub fn set_eval_timeout(&mut self, ms: u64) { self.eval_timeout = Duration::from_millis(ms.max(1)) }
    /// Shares localStorage with the other tabs of one browser context. Call before the first `goto`.
    pub fn set_shared_local_storage(&mut self, shared: SharedLocalStorage) { self.shared_local = Some(shared) }
    /// How many times style and layout were recomputed on this document.
    pub fn layout_count(&self) -> u64 { self.render.borrow().computes }

    fn push_capped<T>(v: &mut Vec<T>, item: T) { if v.len() < MAX_REPORT_ITEMS { v.push(item) } }
    /// The same error again (a broken animation frame, say) is reported once.
    pub(crate) fn script_error(&mut self, m: impl Into<String>) {
        let m = m.into();
        if !self.report.script_errors.contains(&m) { Self::push_capped(&mut self.report.script_errors, m) }
    }
    pub(crate) fn failed(&mut self, m: impl Into<String>) { Self::push_capped(&mut self.report.failed_requests, m.into()) }
    pub(crate) fn console(&mut self, level: &str, text: impl Into<String>) {
        Self::push_capped(&mut self.report.console, ConsoleMessage { level: level.into(), text: text.into() })
    }
    /// Logs something unsupported once per document.
    pub(crate) fn warn_once(&mut self, key: &'static str, text: &str) {
        if self.warned.insert(key) { self.console("warning", format!("anvil: {text}")) }
    }
    pub(crate) fn drain_console(&mut self) {
        let msgs: Vec<_> = self.host.console.borrow_mut().drain(..).collect();
        for m in msgs {
            if m.level == anvil_webapi::ops_misc::HISTORY_LEVEL { self.history_note(&m.text); continue }
            Self::push_capped(&mut self.report.console, m)
        }
    }

    pub(crate) fn update_render(&mut self) -> Result<bool> {
        let host = self.host.clone();
        let r = self.render.borrow_mut().ensure(&host);
        if r.is_ok() { self.last_layout = Some(Instant::now()) }
        r
    }
    fn finish_report(&mut self, start: Instant) -> LoadReport {
        self.drain_console();
        self.report.url = self.url();
        self.report.status = self.status;
        self.report.settled = self.is_settled();
        self.report.elapsed_ms = start.elapsed().as_millis() as u64;
        self.report.clone()
    }
    fn deadline_in(ms: u64) -> Instant { Instant::now() + Duration::from_millis(ms.max(1)) }
}

impl Drop for Page {
    fn drop(&mut self) { anvil_webapi::ops_misc::set_dialog_handler(&self.host, None) }
}

impl PageApi for Page {
    fn goto(&mut self, url: &str, wait: WaitUntil, timeout_ms: u64) -> Result<LoadReport> {
        let start = Instant::now();
        let deadline = Self::deadline_in(timeout_ms);
        self.report = LoadReport::default();
        self.navs = 0;
        let abs = urls::resolve(&self.url(), url).ok_or_else(|| Error::new(ErrorKind::Parse, format!("not a URL: {url:?}")))?;
        self.navigate(Request::get(abs, ResourceKind::Document), deadline)?;
        let reached = self.wait_for(wait, deadline);
        let mut report = self.finish_report(start);
        // Preparing the picture takes time after the page went quiet, and a timer may come
        // within the settle window meanwhile. That must not turn the answer into "not settled".
        if reached && wait == WaitUntil::Settled {
            self.report.settled = true;
            report.settled = true;
        }
        Ok(report)
    }
    fn set_content(&mut self, html: &str, base_url: &str) -> Result<LoadReport> {
        let start = Instant::now();
        let deadline = Self::deadline_in(DEFAULT_TIMEOUT_MS);
        self.report = LoadReport::default();
        self.navs = 0;
        let url = if base_url.is_empty() { "about:blank".to_string() } else {
            url::Url::parse(base_url).map(String::from).map_err(|e| Error::new(ErrorKind::Parse, format!("bad base URL {base_url:?}: {e}")))?
        };
        self.leave();
        let resp = Response { url, status: 200, headers: vec![("content-type".into(), "text/html; charset=utf-8".into())], body: html.as_bytes().to_vec() };
        self.commit(resp, deadline);
        // New content takes over the current entry; it adds none.
        self.record_entry(Some(self.hist_index));
        self.wait_for(WaitUntil::Load, deadline);
        Ok(self.finish_report(start))
    }
    fn url(&self) -> String { self.host.url.borrow().clone() }
    fn title(&self) -> String {
        let doc = self.host.doc.borrow();
        let t = doc.walk(Document::ROOT).into_iter().find(|&n| doc.tag(n) == "title" && doc.element(n).is_some_and(|e| e.ns == "html"));
        t.map(|t| doc.text_content(t).split_ascii_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
    }
    fn html(&self) -> String { anvil_html::serialize_with_scripting(&self.host.doc.borrow(), Document::ROOT, false, self.config.scripts) }
    fn eval(&mut self, source: &str) -> Result<Value> { self.eval_source(source) }
    fn pump(&mut self, max_ms: u64) -> Result<bool> {
        let deadline = Self::deadline_in(max_ms);
        self.pumping = true;
        let settled = self.run_until(event_loop::Until::Settled, deadline);
        self.pumping = false;
        Ok(settled)
    }
    fn query(&self, selector: &str) -> Result<Vec<NodeId>> { anvil_css::query_all(&self.host.doc.borrow(), Document::ROOT, selector) }
    fn restrict_to_parent(&mut self, parent: &str) -> Result<()> {
        if self.parent_origin.is_some() || !url::Url::parse(parent).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return Err(Error::new(ErrorKind::Blocked, "invalid enclosing origin"));
        }
        self.parent_origin = Some(urls::origin(parent));
        Ok(())
    }
    fn navigation_id(&self) -> Option<u64> { Some(self.serial) }
    fn drive_control(&mut self, target: NodeId, operation: &str, text: &str) -> Result<Point> {
        control::drive(self, target, operation, text).map_err(|e| Error::new(ErrorKind::Other, e))
    }
    fn document_version(&self) -> Option<u64> { Some(self.host.doc.borrow().version()) }
    fn frame_document_info(&self) -> (bool, &'static str, bool) {
        let doc = self.host.doc.borrow();
        (doc.quirks, doc.charset, self.config.scripts)
    }
    fn disable_frame_scripts(&mut self) -> Result<()> {
        self.config.scripts = false;
        self.parse = |html| anvil_html::parse_document_with_scripting(html, false);
        Ok(())
    }
    fn frame_sources(&self, limit: usize) -> Vec<FrameSource> {
        let doc = self.host.doc.borrow();
        let mut base = None;
        doc.walk(Document::ROOT).into_iter().filter_map(|owner| {
            if doc.tag(owner) != "iframe" || doc.attr(owner, "credentialless").is_some() ||
                doc.attr(owner, "srcdoc").is_some() { return None }
            let sandbox = doc.attr(owner, "sandbox");
            if sandbox.is_some_and(|s| !s.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("allow-same-origin"))) {
                return None;
            }
            // Keep sandboxed documents inert, including their descendants.
            let scripts_disabled = sandbox.is_some() || !self.config.scripts;
            let raw = doc.attr(owner, "src")?.trim();
            if raw.is_empty() { return None }
            let base = base.get_or_insert_with(|| urls::base_url(&doc, &self.url()));
            let src = urls::resolve(base, raw)?;
            Some(FrameSource { owner, src, name: doc.attr(owner, "name").unwrap_or("").to_string(), scripts_disabled })
        }).take(limit).collect()
    }
    fn hit_test(&mut self, at: Point) -> Result<Option<NodeId>> { self.hit(at) }
    fn bounds(&mut self, node: NodeId) -> Result<Option<Rect>> {
        self.update_render()?;
        let s = self.host.scroll.get();
        Ok(self.render.borrow().layout.bounds(node).map(|r| Rect { x: r.x - s.x, y: r.y - s.y, ..r }))
    }
    fn hover(&mut self, at: Point) -> Result<()> { Page::hover(self, at) }
    fn click(&mut self, at: Point) -> Result<()> { self.click_at(at) }
    fn type_text(&mut self, text: &str) -> Result<()> { self.type_chars(text) }
    fn press(&mut self, key: &str) -> Result<()> { self.press_combo(key) }
    fn scroll_to(&mut self, at: Point) -> Result<()> {
        if !at.x.is_finite() || !at.y.is_finite() { return Err(Error::new(ErrorKind::Parse, "scroll point is not finite")) }
        self.scroll_page(at);
        Ok(())
    }
    fn screenshot_with_frames(&mut self, full_page: bool, frames: &[(NodeId, Vec<u8>)]) -> Result<Vec<u8>> {
        self.screenshot(full_page, frames)
    }
    fn set_viewport(&mut self, v: Viewport) -> Result<()> {
        let ok = |x: f32, lo: f32, hi: f32| x.is_finite() && x >= lo && x <= hi;
        if !ok(v.width, 1.0, 16384.0) || !ok(v.height, 1.0, 16384.0) || !ok(v.scale, 0.1, 8.0) {
            return Err(Error::new(ErrorKind::Parse, format!("viewport out of range: {v:?}")));
        }
        self.config.view = v;
        self.host.view.set(v);
        self.js_dispatch("resize", &[]);
        let s = self.host.scroll.get();
        self.scroll_page(s);
        Ok(())
    }
    fn screenshot_png(&mut self, full_page: bool) -> Result<Vec<u8>> { self.screenshot_with_frames(full_page, &[]) }
    fn set_dialog_handler(&mut self, handler: Option<DialogHandler>) -> Result<()> {
        anvil_webapi::ops_misc::set_dialog_handler(&self.host, handler.clone());
        self.dialog_handler = handler;
        Ok(())
    }
    fn take_downloads(&mut self) -> Vec<Download> { std::mem::take(&mut self.downloads) }
    fn history(&self) -> Result<(usize, Vec<HistoryEntry>)> {
        let title = self.title();
        let v = self.hist.iter().enumerate()
            .map(|(i, e)| HistoryEntry { url: e.url.clone(), title: if i == self.hist_index { title.clone() } else { String::new() } })
            .collect();
        Ok((self.hist_index, v))
    }
    fn go_history(&mut self, index: usize, timeout_ms: u64) -> Result<Option<LoadReport>> {
        let start = Instant::now();
        let deadline = Self::deadline_in(timeout_ms);
        if index == self.hist_index && index < self.hist.len() { return Ok(None) }
        let serial = self.serial;
        self.report = LoadReport::default();
        self.navs = 0;
        self.traverse(index, deadline)?;
        if self.serial == serial {
            self.drain_console();
            return Ok(None);
        }
        self.wait_for(WaitUntil::Load, deadline);
        Ok(Some(self.finish_report(start)))
    }
    fn read(&mut self, what: Reading, main_only: bool) -> Result<String> {
        let doc = self.host.doc.borrow();
        if what == Reading::Tables { return Ok(anvil_extract::tables(&doc).to_string()); }
        let base = urls::base_url(&doc, &self.host.url.borrow());
        if what == Reading::Links { return Ok(anvil_extract::links(&doc, &base).to_string()); }
        let mut render = self.render.borrow_mut();
        let styles = render.read_styles(&doc, &self.host)?;
        let o = anvil_extract::Options { main_only, base_url: base, visible_only: true };
        Ok(match what {
            Reading::Text => anvil_extract::text(&doc, styles, &o),
            Reading::Markdown => anvil_extract::markdown(&doc, styles, &o),
            Reading::Snapshot => anvil_extract::snapshot(&doc, styles),
            Reading::Links | Reading::Tables => unreachable!(),
        })
    }
}
