//! One thread per page. `PageApi` is not `Send`, so the page is made, driven and dropped on
//! its own thread; everything else talks to it through `PageCmd`. While idle the thread
//! pumps the page and collects what the page did on its own (console, errors, bindings,
//! settled promises, navigations it started).
mod dom;
mod frames;
mod emu;
mod input;
mod nav;
mod runtime;
mod shot;

use crate::hub::{Hub, Out, OutTx};
use crate::proto::*;
use crate::script;
use anvil_types::{BrowserContext, Dialog, DialogAnswer, DialogHandler, PageApi, Value, Viewport, DIALOG_TIMEOUT_MS};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct PageInfo { pub url: String, pub title: String }

pub enum PageCmd {
    /// `wire` is the session id put on outgoing messages; None for a `/devtools/page` socket.
    Attach { session: String, out: OutTx, wire: Option<String> },
    Detach { session: String },
    Call { id: J, session: String, method: String, params: J },
    Navigate { url: String },
    Close,
}

/// Where a page's `alert`, `confirm` and `prompt` wait. The page thread is blocked inside the
/// script while a dialog is open, so the answer (`Page.handleJavaScriptDialog`) comes here
/// straight from the connection thread instead of through the page's command queue.
#[derive(Default)]
pub struct DialogBridge {
    /// Sessions with the Page domain enabled: (out, wire session id).
    listeners: Mutex<Vec<(OutTx, Option<String>)>>,
    waiting: Mutex<Option<Sender<DialogAnswer>>>,
}
impl DialogBridge {
    /// Answers the open dialog. False if none is open.
    pub fn answer(&self, a: DialogAnswer) -> bool {
        let tx = self.waiting.lock().unwrap_or_else(|e| e.into_inner()).take();
        tx.map_or(false, |tx| tx.send(a).is_ok())
    }
    fn handler(self: &Arc<Self>, frame: String) -> DialogHandler {
        let b = self.clone();
        Arc::new(move |d: &Dialog| {
            let listeners = b.listeners.lock().unwrap_or_else(|e| e.into_inner()).clone();
            // Nobody to ask: dismissed at once, as Playwright does for pages without a dialog listener.
            if listeners.is_empty() { return DialogAnswer::default(); }
            let (tx, rx) = channel();
            *b.waiting.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
            let open = json!({"url": d.url, "frameId": frame, "message": d.message, "type": d.kind.as_str(), "hasBrowserHandler": false, "defaultPrompt": d.default_prompt});
            for (out, wire) in &listeners { let _ = out.send(Out::Text(event("Page.javascriptDialogOpening", open.clone(), wire.as_deref()))); }
            let a = match rx.recv_timeout(Duration::from_millis(DIALOG_TIMEOUT_MS)) {
                Ok(a) => a,
                Err(_) => {
                    eprintln!("anvil-cdp: page {frame}: nobody answered the {} dialog within {DIALOG_TIMEOUT_MS} ms; dismissed it", d.kind.as_str());
                    DialogAnswer::default()
                }
            };
            b.waiting.lock().unwrap_or_else(|e| e.into_inner()).take();
            let closed = json!({"frameId": frame, "result": a.accept, "userInput": a.text.clone().unwrap_or_default()});
            for (out, wire) in &listeners { let _ = out.send(Out::Text(event("Page.javascriptDialogClosed", closed.clone(), wire.as_deref()))); }
            a
        })
    }
}

pub fn spawn(hub: Arc<Hub>, context: Arc<dyn BrowserContext>, id: String, info: Arc<Mutex<PageInfo>>, dialog: Arc<DialogBridge>) -> Result<Sender<PageCmd>, CdpError> {
    let (tx, rx) = channel();
    let (ready_tx, ready_rx) = channel::<Result<(), CdpError>>();
    std::thread::Builder::new().name("anvil-cdp-page".into()).spawn(move || {
        let page = match catch_unwind(AssertUnwindSafe(|| context.new_page())) {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => { let _ = ready_tx.send(Err(CdpError::server(format!("Could not create page: {e}")))); return; }
            Err(_) => { let _ = ready_tx.send(Err(CdpError::server("Could not create page: the page factory panicked"))); return; }
        };
        let _ = ready_tx.send(Ok(()));
        let mut t = PageThread::new(page, hub.clone(), id.clone(), info, dialog, context);
        let r = catch_unwind(AssertUnwindSafe(|| t.run(rx)));
        if r.is_err() { eprintln!("anvil-cdp: page {id} panicked; reporting it as crashed"); }
        drop(catch_unwind(AssertUnwindSafe(move || drop(t))));
        hub.page_gone(&id, r.is_err());
    }).map_err(|e| CdpError::server(format!("Could not start page thread: {e}")))?;
    ready_rx.recv().map_err(|_| CdpError::server("Page thread ended during start"))??;
    Ok(tx)
}

#[derive(Default, Clone)]
struct Sess {
    out: Option<OutTx>,
    wire: Option<String>,
    page: bool,
    runtime: bool,
    network: bool,
    log: bool,
    lifecycle: bool,
}

#[derive(Clone, Copy)]
enum Flag { Page, Runtime, Network, Log, Lifecycle }

#[derive(Clone, Debug)]
pub(crate) struct ExecCtx { id: i64, name: String, default: bool, unique: String }

struct Pending { id: J, session: String }

#[derive(Clone)]
pub(crate) struct InitScript { id: String, source: String, world: String }
#[derive(Clone)]
pub(crate) struct Binding { name: String, ctx_name: Option<String>, ctx_id: Option<i64> }

pub(crate) enum Reply { Now(Res), Later }
impl From<Res> for Reply { fn from(r: Res) -> Self { Reply::Now(r) } }

pub(crate) struct PageThread {
    page: Box<dyn PageApi>,
    hub: Arc<Hub>,
    id: String,
    info: Arc<Mutex<PageInfo>>,
    sessions: BTreeMap<String, Sess>,
    buffering: bool,
    buf: Vec<(OutTx, String)>,
    loader: String,
    token: String,
    url: String,
    contexts: Vec<ExecCtx>,
    init_scripts: Vec<InitScript>,
    bindings: Vec<Binding>,
    pending: HashMap<u64, Pending>,
    viewport: Viewport,
    mouse: input::Mouse,
    idle_watch: Option<(Instant, Instant)>,
    last_tick: Instant,
    last_pump: Instant,
    warned: std::collections::HashSet<&'static str>,
    cur_id: J,
    context: Arc<dyn BrowserContext>,
    frames: frames::Frames,
    dialog: Arc<DialogBridge>,
}

const NAV_TIMEOUT_MS: u64 = 30_000;

impl PageThread {
    fn new(mut page: Box<dyn PageApi>, hub: Arc<Hub>, id: String, info: Arc<Mutex<PageInfo>>, dialog: Arc<DialogBridge>, context: Arc<dyn BrowserContext>) -> Self {
        if let Err(e) = page.set_dialog_handler(Some(dialog.handler(id.clone()))) {
            eprintln!("anvil-cdp: page {id}: dialogs will be dismissed without asking the client: {e}");
        }
        PageThread {
            page, hub, id, info, context, frames: Default::default(), sessions: BTreeMap::new(), buffering: false, buf: Vec::new(), loader: new_id(),
            token: String::new(), url: "about:blank".into(), contexts: Vec::new(), init_scripts: Vec::new(),
            bindings: Vec::new(), pending: HashMap::new(), viewport: Viewport::default(), mouse: Default::default(),
            idle_watch: None, last_tick: Instant::now(), last_pump: Instant::now(), warned: Default::default(), cur_id: J::Null,
            dialog,
        }
    }

    fn warn_once(&mut self, key: &'static str, msg: impl std::fmt::Display) {
        if self.warned.insert(key) { eprintln!("anvil-cdp: page {}: {msg}", self.id); }
    }

    fn run(&mut self, rx: Receiver<PageCmd>) {
        self.initial_document();
        loop {
            let watching = !self.sessions.is_empty() || !self.pending.is_empty();
            let wait = Duration::from_millis(if watching { 4 } else { 25 });
            match rx.recv_timeout(wait) {
                Ok(cmd) => {
                    if !self.command(cmd) { return; }
                    while let Ok(cmd) = rx.try_recv() { if !self.command(cmd) { return; } }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if self.last_pump.elapsed() >= Duration::from_millis(8) { self.idle(); }
        }
    }

    fn command(&mut self, cmd: PageCmd) -> bool {
        let r = self.command_inner(cmd);
        self.sync_dialog_listeners();
        self.collect_downloads();
        r
    }
    fn sync_dialog_listeners(&mut self) {
        let v: Vec<(OutTx, Option<String>)> = self.sessions.values().filter(|s| s.page).filter_map(|s| s.out.clone().map(|o| (o, s.wire.clone()))).collect();
        *self.dialog.listeners.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }
    fn collect_downloads(&mut self) {
        for d in self.page.take_downloads() { self.hub.deliver_download(&self.id, d); }
    }
    fn command_inner(&mut self, cmd: PageCmd) -> bool {
        match cmd {
            PageCmd::Attach { session, out, wire } => {
                self.sessions.insert(session, Sess { out: Some(out), wire, ..Default::default() });
            }
            PageCmd::Detach { session } => {
                self.sessions.remove(&session);
                self.pending.retain(|_, p| p.session != session);
            }
            PageCmd::Call { id, session, method, params } => self.call(id, session, method, params),
            PageCmd::Navigate { url } => {
                let r = self.navigate(&url);
                self.flush();
                if let Err(e) = r { eprintln!("anvil-cdp: initial navigation to {url} failed: {}", e.message); }
            }
            PageCmd::Close => return false,
        }
        true
    }

    fn call(&mut self, id: J, session: String, method: String, params: J) {
        if !self.sessions.contains_key(&session) { return; }
        self.buffering = true;
        self.cur_id = id.clone();
        let reply = self.dispatch(&session, &method, &params);
        self.relay_messages();
        if let Reply::Now(r) = reply { self.respond(&session, &id, &r); }
        self.buffering = false;
        self.flush();
    }

    fn dispatch(&mut self, sid: &str, method: &str, p: &J) -> Reply {
        if let Some(reply) = self.route_frame(sid, method, p) { return reply; }
        let domain = method.split('.').next().unwrap_or("");
        match domain {
            "Page" => self.page_call(sid, method, p),
            "Runtime" => self.runtime_call(sid, method, p),
            "DOM" => self.dom_call(method, p).into(),
            "Input" => self.input_call(method, p).into(),
            "Emulation" | "Network" | "Log" | "Performance" | "Accessibility" | "Security" | "Inspector" | "Fetch" | "Console" | "Storage" | "Audits" =>
                self.misc_call(sid, method, p).into(),
            _ => Reply::Now(Err(CdpError::not_found(method))),
        }
    }

    fn respond(&mut self, session: &str, id: &J, r: &Res) {
        let Some(s) = self.sessions.get(session) else { return };
        let Some(out) = s.out.clone() else { return };
        let msg = response(id, s.wire.as_deref(), r);
        // As in Chrome, events a call caused go out before its reply.
        if self.buffering { self.buf.push((out, msg)); return; }
        let _ = out.send(Out::Text(msg));
    }

    fn flush(&mut self) {
        for (out, msg) in self.buf.drain(..) { let _ = out.send(Out::Text(msg)); }
    }

    fn wants(s: &Sess, f: Flag) -> bool {
        match f { Flag::Page => s.page, Flag::Runtime => s.runtime, Flag::Network => s.network, Flag::Log => s.log, Flag::Lifecycle => s.page && s.lifecycle }
    }

    fn emit(&mut self, f: Flag, method: &str, params: J) {
        let targets: Vec<(OutTx, String)> = self.sessions.values().filter(|s| Self::wants(s, f))
            .filter_map(|s| s.out.clone().map(|o| (o, event(method, params.clone(), s.wire.as_deref())))).collect();
        for (out, msg) in targets {
            if self.buffering { self.buf.push((out, msg)); } else { let _ = out.send(Out::Text(msg)); }
        }
    }
    fn emit_to(&mut self, sid: &str, method: &str, params: J) {
        let Some(s) = self.sessions.get(sid) else { return };
        let Some(out) = s.out.clone() else { return };
        let msg = event(method, params, s.wire.as_deref());
        if self.buffering { self.buf.push((out, msg)); } else { let _ = out.send(Out::Text(msg)); }
    }

    /// Runs page work while no command is waiting and gathers what the page did by itself.
    fn idle(&mut self) {
        let busy = match self.page.pump(10) {
            Ok(settled) => !settled,
            Err(e) => { self.warn_once("pump", format!("pump failed: {e}")); true }
        };
        self.last_pump = Instant::now();
        self.collect_downloads();
        if let Some((since, quiet)) = self.idle_watch {
            if busy { self.idle_watch = Some((since, Instant::now())); }
            else if quiet.elapsed() >= Duration::from_millis(500) {
                self.idle_watch = None;
                self.lifecycle("networkAlmostIdle");
                self.lifecycle("networkIdle");
            }
        }
        let watching = !self.sessions.is_empty() || !self.pending.is_empty();
        if watching && self.last_tick.elapsed() >= Duration::from_millis(15) { self.tick(); }
        if self.page.url() == self.url { self.pump_children(); }
    }

    // ---- evaluation helpers ----

    fn eval_str(&mut self, src: &str) -> Result<String, CdpError> {
        match self.page.eval(src)? {
            Value::Str(s) => Ok(s),
            other => Err(CdpError::server(format!("Anvil page returned {} where a string was expected", kind_of(&other)))),
        }
    }
    fn eval_json(&mut self, src: &str) -> Result<J, CdpError> {
        let s = self.eval_str(src)?;
        serde_json::from_str(&s).map_err(|e| CdpError::server(format!("bad helper reply: {e}")))
    }
    /// Calls a helper method and unwraps `{ok}` / `{perr}`.
    pub(crate) fn helper(&mut self, method: &str, args: &[String]) -> Result<J, CdpError> {
        let j = self.eval_json(&script::helper_call(method, args))?;
        if let Some(e) = j.get("perr").and_then(J::as_str) { return Err(CdpError::server(e.to_string())); }
        Ok(j.get("ok").cloned().unwrap_or(J::Null))
    }
    fn helper_json(&mut self, method: &str, args: &[String]) -> Result<J, CdpError> {
        match self.helper(method, args)? {
            J::String(s) => serde_json::from_str(&s).map_err(|e| CdpError::server(format!("bad helper reply: {e}"))),
            other => Ok(other),
        }
    }

    pub(crate) fn main_ctx(&self) -> i64 { self.contexts.iter().find(|c| c.default).map_or(0, |c| c.id) }

    fn ctx_json(&self, c: &ExecCtx) -> J {
        json!({"id": c.id, "origin": origin_of(&self.url), "name": c.name, "uniqueId": c.unique,
            "auxData": {"isDefault": c.default, "type": if c.default { "default" } else { "isolated" }, "frameId": self.id}})
    }

    /// Polls the page: settled promises, queued events, and whether the document changed.
    pub(crate) fn tick(&mut self) {
        self.last_tick = Instant::now();
        let raw = match self.page.eval(script::TICK) {
            Ok(Value::Str(s)) => s,
            Ok(_) => { self.warn_once("tick", "page returned a non-string from the idle poll"); return; }
            Err(e) => { self.warn_once("tick", format!("idle poll failed: {e}")); return; }
        };
        if raw.is_empty() {
            if !self.token.is_empty() { self.page_navigated(); } else { self.install(); }
            return;
        }
        let Ok(j) = serde_json::from_str::<J>(&raw) else { self.warn_once("tickjson", "idle poll returned bad JSON"); return };
        let t = j["t"].as_str().unwrap_or("");
        if t != self.token {
            if self.token.is_empty() { self.token = t.to_string(); } else { self.page_navigated(); return; }
        }
        if let Some(n) = j.get("dropped").and_then(J::as_u64) {
            eprintln!("anvil-cdp: page {}: {n} console/error/binding events dropped (queue full)", self.id);
        }
        for s in j["s"].as_array().cloned().unwrap_or_default() {
            let Some(pid) = s["p"].as_u64() else { continue };
            if let Some(p) = self.pending.remove(&pid) {
                let mut r = s.clone();
                if let Some(o) = r.as_object_mut() { o.remove("p"); }
                self.respond(&p.session, &p.id, &Ok(r));
            }
        }
        for e in j["q"].as_array().cloned().unwrap_or_default() { self.page_event(e); }
        self.same_document_check();
    }

    fn page_event(&mut self, e: J) {
        let ts = e["ts"].as_f64().unwrap_or(0.0);
        match e["k"].as_str() {
            Some("console") => {
                let ctx = self.main_ctx();
                self.emit(Flag::Runtime, "Runtime.consoleAPICalled", json!({"type": e["type"], "args": e["args"], "executionContextId": ctx, "timestamp": ts}));
            }
            Some("exception") => {
                let mut d = e["details"].clone();
                d["executionContextId"] = json!(self.main_ctx());
                self.emit(Flag::Runtime, "Runtime.exceptionThrown", json!({"timestamp": ts, "exceptionDetails": d}));
            }
            Some("binding") => {
                let name = e["name"].as_str().unwrap_or("").to_string();
                let ctx = self.binding_ctx(&name);
                self.emit(Flag::Runtime, "Runtime.bindingCalled", json!({"name": name, "payload": e["payload"], "executionContextId": ctx}));
            }
            Some("docopen") => self.lifecycle("init"),
            Some("docclose") => {
                self.lifecycle("DOMContentLoaded");
                self.emit(Flag::Page, "Page.domContentEventFired", json!({"timestamp": mono_secs()}));
                self.lifecycle("load");
                self.emit(Flag::Page, "Page.loadEventFired", json!({"timestamp": mono_secs()}));
                self.idle_watch = Some((Instant::now(), Instant::now()));
                self.set_info();
            }
            _ => {}
        }
    }

    fn binding_ctx(&self, name: &str) -> i64 {
        let Some(b) = self.bindings.iter().find(|b| b.name == name) else { return self.main_ctx() };
        if let Some(n) = &b.ctx_name {
            if let Some(c) = self.contexts.iter().rev().find(|c| &c.name == n) { return c.id; }
        }
        if let Some(id) = b.ctx_id { if self.contexts.iter().any(|c| c.id == id) { return id; } }
        self.main_ctx()
    }

    fn set_info(&mut self) {
        if self.frames.parent.is_some() { return; }
        let title = self.page.title();
        {
            let mut i = self.info.lock().unwrap_or_else(|e| e.into_inner());
            if i.url == self.url && i.title == title { return; }
            i.url = self.url.clone();
            i.title = title;
        }
        self.hub.info_changed(&self.id);
    }
}

fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Undefined => "undefined", Value::Null => "null", Value::Bool(_) => "a boolean", Value::Num(_) => "a number",
        Value::Str(_) => "a string", Value::Bytes(_) => "bytes", Value::List(_) => "a list", Value::Map(_) => "a map",
    }
}

pub(crate) fn origin_of(u: &str) -> String {
    match url::Url::parse(u) {
        Ok(p) => match p.origin() { url::Origin::Tuple(..) => p.origin().ascii_serialization(), url::Origin::Opaque(_) => "://".into() },
        Err(_) => "://".into(),
    }
}
