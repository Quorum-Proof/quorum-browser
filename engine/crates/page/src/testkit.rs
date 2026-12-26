//! Test doubles: an in-memory Fetcher, a tiny HTML parser (the real one is another crate) and a
//! scriptable stand-in for the script engine whose "scripts" are commands such as `nav:/next`.
use crate::{Page, PageConfig};
use anvil_dom::{Document, NodeData};
use anvil_types::*;
use anvil_webapi::{Host, Timer};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone)]
pub enum Reply { Page { status: u16, ct: &'static str, body: String, headers: Vec<(String, String)> }, Hang, Fail, Delay(u64, Box<Reply>) }
pub fn html(body: &str) -> Reply { Reply::Page { status: 200, ct: "text/html", body: body.into(), headers: vec![] } }
pub fn ok(ct: &'static str, body: &str) -> Reply { Reply::Page { status: 200, ct, body: body.into(), headers: vec![] } }
pub fn status(code: u16, body: &str) -> Reply { Reply::Page { status: code, ct: "text/html", body: body.into(), headers: vec![] } }
pub fn redirect(code: u16, to: &str) -> Reply { Reply::Page { status: code, ct: "text/plain", body: String::new(), headers: vec![("Location".into(), to.into())] } }
pub fn delay(ms: u64, r: Reply) -> Reply { Reply::Delay(ms, Box::new(r)) }

#[derive(Default)]
pub struct FakeFetcher { pub routes: Mutex<HashMap<String, Reply>>, pub log: Mutex<Vec<Request>>, held: Mutex<Vec<FetchCallback>> }
impl FakeFetcher {
    pub fn urls(&self) -> Vec<String> { self.log.lock().unwrap().iter().map(|r| format!("{} {}", r.method, r.url)).collect() }
}
fn answer(url: &str, r: Reply, done: FetchCallback, held: &Mutex<Vec<FetchCallback>>) {
    match r {
        Reply::Page { status, ct, body, mut headers } => {
            headers.push(("Content-Type".into(), ct.into()));
            done(Ok(Response { url: url.into(), status, headers, body: body.into_bytes() }))
        }
        Reply::Hang => held.lock().unwrap().push(done),
        Reply::Fail => done(Err(Error::new(ErrorKind::Connect, "refused"))),
        Reply::Delay(ms, r) => {
            let url = url.to_string();
            std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(ms)); answer(&url, *r, done, &Mutex::new(vec![])) });
        }
    }
}
impl Fetcher for FakeFetcher {
    fn fetch(&self, req: Request, done: FetchCallback) {
        let key = crate::urls::without_fragment(&req.url).to_string();
        self.log.lock().unwrap().push(req);
        let r = self.routes.lock().unwrap().get(&key).cloned().unwrap_or_else(|| status(404, "not found"));
        answer(&key, r, done, &self.held);
    }
}

const VOID: &[&str] = &["meta", "link", "img", "input", "br", "hr", "base", "source", "area"];
const RAW: &[&str] = &["script", "style", "textarea", "title"];

fn unescape(s: &str) -> String { s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&") }

/// Enough HTML for fixtures: tags, quoted attributes, void and raw-text elements, comments.
pub fn parse(src: &str) -> Document {
    let mut d = Document::new();
    let mut stack = vec![Document::ROOT];
    let lower = src.to_ascii_lowercase();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let top = *stack.last().unwrap();
        if src[i..].starts_with("<!--") {
            let end = src[i..].find("-->").map_or(b.len(), |e| i + e + 3);
            let c = d.create(NodeData::Comment(src[i + 4..end.saturating_sub(3).max(i + 4)].into()));
            d.append(top, c);
            i = end;
        } else if src[i..].starts_with("<!") {
            i = src[i..].find('>').map_or(b.len(), |e| i + e + 1);
        } else if src[i..].starts_with("</") {
            let end = src[i..].find('>').map_or(b.len(), |e| i + e);
            let name = lower[i + 2..end].trim().to_string();
            if let Some(p) = stack.iter().rposition(|&n| d.tag(n) == name) { if p > 0 { stack.truncate(p) } }
            i = end + 1;
        } else if b[i] == b'<' && i + 1 < b.len() && b[i + 1].is_ascii_alphabetic() {
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-') { j += 1 }
            let name = lower[i + 1..j].to_string();
            let el = d.create_element(&name);
            let mut self_close = false;
            loop {
                while j < b.len() && b[j].is_ascii_whitespace() { j += 1 }
                if j >= b.len() { break }
                if b[j] == b'>' { j += 1; break }
                if b[j] == b'/' { self_close = true; j += 1; continue }
                let ks = j;
                while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'=' && b[j] != b'>' && b[j] != b'/' { j += 1 }
                let key = lower[ks..j].to_string();
                let mut val = String::new();
                if j < b.len() && b[j] == b'=' {
                    j += 1;
                    if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                        let q = b[j];
                        let vs = j + 1;
                        j = vs;
                        while j < b.len() && b[j] != q { j += 1 }
                        val = unescape(&src[vs..j]);
                        j += 1;
                    } else {
                        let vs = j;
                        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' { j += 1 }
                        val = unescape(&src[vs..j]);
                    }
                }
                if !key.is_empty() { d.set_attr(el, &key, &val) }
            }
            d.append(top, el);
            i = j;
            if RAW.contains(&name.as_str()) {
                let close = format!("</{name}");
                let end = lower[i..].find(&close).map_or(b.len(), |e| i + e);
                if end > i { let t = d.create_text(&src[i..end]); d.append(el, t); }
                i = lower[end..].find('>').map_or(b.len(), |e| end + e + 1);
            } else if !self_close && !VOID.contains(&name.as_str()) {
                stack.push(el);
            }
        } else {
            let end = src[i + 1..].find('<').map_or(b.len(), |e| i + 1 + e);
            let t = d.create_text(&unescape(&src[i..end]));
            d.append(top, t);
            i = end;
        }
    }
    d
}

pub struct Rig { pub page: Page, pub fetcher: Arc<FakeFetcher>, pub log: Rc<RefCell<Vec<String>>>, pub cancel: Rc<RefCell<HashSet<String>>> }

/// The fake engine's "language": each script's source is one command.
fn run_command(host: &Rc<Host>, src: &str, log: &mut Vec<String>) {
    let src = src.trim();
    let (cmd, arg) = src.split_once(':').unwrap_or((src, ""));
    let now = host.now_ms();
    let timer = |ms: f64, repeat: bool| { let mut t = host.timers.borrow_mut(); let id = 1000 + t.len() as u32; t.push(Timer { id, due_ms: now + ms, repeat_ms: repeat.then_some(ms) }) };
    match cmd {
        "nav" => *host.navigate_to.borrow_mut() = Some(arg.into()),
        "interval" => timer(arg.parse().unwrap(), true),
        "timeout" => timer(arg.parse().unwrap(), false),
        "fetch" => host.in_flight.set(host.in_flight.get() + 1),
        "mutate" => host.mutations.borrow_mut().push_back(Value::Str("childList".into())),
        "has" => { let d = host.doc.borrow(); log.push(format!("has {arg}={}", d.find_tag(arg).is_some())) }
        "append" => { let mut d = host.doc.borrow_mut(); let body = d.find_tag("body").unwrap(); let (tag, attr) = arg.split_once(' ').unwrap_or((arg, "")); let el = d.create_element(tag); if let Some((k, v)) = attr.split_once('=') { d.set_attr(el, k, v) } d.append(body, el); }
        "throw" => {}
        _ => {}
    }
}

pub fn rig(routes: Vec<(&str, Reply)>) -> Rig {
    let fetcher = Arc::new(FakeFetcher::default());
    for (u, r) in routes { fetcher.routes.lock().unwrap().insert(u.into(), r); }
    let mut page = Page::new(PageConfig { view: Viewport::default(), fetcher: fetcher.clone(), scripts: true, images: true }).unwrap();
    page.parse = parse;
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let cancel: Rc<RefCell<HashSet<String>>> = Rc::default();
    let (l, c) = (log.clone(), cancel.clone());
    page.fake_js = Some(Box::new(move |host, kind, args| {
        let s = |i: usize| match args.get(i) { Some(Value::Str(s)) => s.clone(), Some(Value::Num(n)) => n.to_string(), Some(Value::Null) => "null".into(), Some(v) => format!("{v:?}"), None => String::new() };
        let entry = match kind {
            "@classic" | "@module" => {
                let src = s(1);
                run_command(host, &src, &mut l.borrow_mut());
                if src.trim() == "throw" { return Err(Error::new(ErrorKind::Script, "Error: thrown")) }
                format!("{} {}", &kind[1..], src.trim())
            }
            "@eval" => format!("eval {}", s(0)),
            "@event" => format!("event {} {}", s(1), s(0)),
            "frame" | "layout" => return Ok(Value::Bool(true)),
            "mutations" => { host.mutations.borrow_mut().clear(); "mutations".into() }
            "lifecycle" => s(0),
            "timer" => format!("timer {}", s(0)),
            "resource" => format!("resource {} {}", s(0), s(1)),
            "mouse" => format!("mouse {} {}", s(0), s(1)),
            "key" => format!("key {} {} {}", s(0), s(2), s(4)),
            "input" => format!("input {} {} {}", s(0), s(1), s(2)),
            "focus" => format!("focus {}", s(0)),
            k => k.to_string(),
        };
        let cancelled = c.borrow().contains(&entry);
        l.borrow_mut().push(entry);
        Ok(Value::Bool(!cancelled))
    }));
    Rig { page, fetcher, log, cancel }
}

impl Rig {
    pub fn take_log(&self) -> Vec<String> { std::mem::take(&mut *self.log.borrow_mut()) }
    /// Log lines that start with one of `prefixes`.
    pub fn log_of(&self, prefixes: &[&str]) -> Vec<String> { self.log.borrow().iter().filter(|l| prefixes.iter().any(|p| l.starts_with(p))).cloned().collect() }
    pub fn node(&self, tag: &str, nth: usize) -> NodeId {
        let d = self.page.host.doc.borrow();
        d.walk(Document::ROOT).into_iter().filter(|&n| d.tag(n) == tag).nth(nth).unwrap_or_else(|| panic!("no {tag} #{nth}"))
    }
    pub fn by_id(&self, id: &str) -> NodeId {
        let d = self.page.host.doc.borrow();
        d.walk(Document::ROOT).into_iter().find(|&n| d.attr(n, "id") == Some(id)).unwrap_or_else(|| panic!("no #{id}"))
    }
}
