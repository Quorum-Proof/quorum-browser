//! Subresource fetching: every request the page itself makes (scripts, sheets, fonts, images).
//! Answers come back over a channel, so a request that never answers can't block anything.
use crate::urls;
use anvil_types::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub const MAX_REDIRECTS: u8 = 20;
/// Hostile pages can ask for endless resources; past this they are refused and logged.
pub const MAX_RESOURCES: usize = 4000;

#[derive(Debug, Clone, PartialEq)]
pub enum Purpose { Script, Sheet, Import, Font { family: String, weight: u16, italic: bool }, Image, Background }

#[derive(Debug, Clone)]
pub enum State { Pending, Done(Arc<Response>), Failed(String) }

pub struct Res { /** current URL, after redirects */ pub url: String, /** the URL first asked for */ pub requested: String, pub kind: ResourceKind, pub purpose: Purpose, pub state: State, pub delays_load: bool, pub nodes: Vec<NodeId>, hops: u8 }

type Msg = (usize, Result<Response>);
pub struct Loader {
    fetcher: Arc<dyn Fetcher>, tx: mpsc::Sender<Msg>, rx: mpsc::Receiver<Msg>, buffered: Vec<Msg>,
    pub items: Vec<Res>, by_key: HashMap<(String, String), usize>, pub refused: usize,
}

fn purpose_key(p: &Purpose) -> &'static str {
    match p { Purpose::Script => "script", Purpose::Sheet | Purpose::Import => "sheet", Purpose::Font { .. } => "font", Purpose::Image | Purpose::Background => "image" }
}

fn redirect_target(resp: &Response, from: &str) -> Option<String> {
    if !(300..400).contains(&resp.status) || resp.status == 304 { return None }
    urls::resolve(if resp.url.is_empty() { from } else { &resp.url }, resp.header("location")?)
}

impl Loader {
    pub fn new(fetcher: Arc<dyn Fetcher>) -> Self {
        let fk = fetcher_key(&*fetcher);
        PREFETCHED.with(|cell| cell.borrow_mut().retain(|(k, _), _| *k != fk));
        urls::clear_modulepreloads();
        let (tx, rx) = mpsc::channel();
        Self { fetcher, tx, rx, buffered: vec![], items: vec![], by_key: HashMap::new(), refused: 0 }
    }
    /// Starts a request, or joins one already made for the same URL.
    /// Returns the id and whether it was already finished (the caller then handles `node` itself).
    pub fn request(&mut self, url: &str, kind: ResourceKind, purpose: Purpose, delays_load: bool, node: Option<NodeId>) -> Option<(usize, bool)> {
        // One font file may be loaded under several family names; each is registered on its own.
        let kind_key = match &purpose { Purpose::Font { family, weight, italic } => format!("font {family} {weight} {italic}"), p => purpose_key(p).to_string() };
        let key = (kind_key, url.to_string());
        if let Some(&id) = self.by_key.get(&key) {
            let r = &mut self.items[id];
            if let Some(n) = node { if !r.nodes.contains(&n) { r.nodes.push(n) } }
            return Some((id, !matches!(r.state, State::Pending)));
        }
        if self.items.len() >= MAX_RESOURCES { self.refused += 1; return None }
        let id = self.items.len();
        let is_script = purpose == Purpose::Script;
        self.items.push(Res { url: url.into(), requested: url.into(), kind, purpose, state: State::Pending, delays_load, nodes: node.into_iter().collect(), hops: 0 });
        self.by_key.insert(key, id);
        self.start(id);
        if is_script {
            let preloads = urls::take_modulepreloads();
            if !preloads.is_empty() {
                let filtered: Vec<String> = preloads
                    .into_iter()
                    .filter(|u| !self.by_key.contains_key(&("script".to_string(), u.clone())))
                    .collect();
                enqueue_prefetches(&*self.fetcher, filtered, 15_000);
            }
        }
        Some((id, false))
    }
    fn start(&self, id: usize) {
        let r = &self.items[id];
        let tx = self.tx.clone();
        if urls::is_data(&r.url) { let _ = tx.send((id, urls::data_url(&r.url))); return }
        self.fetcher.fetch(Request::get(r.url.clone(), r.kind), Box::new(move |res| { let _ = tx.send((id, res)); }));
    }
    /// Waits up to `wait` for the first answer, then takes every answer that is ready.
    /// Returns the ids that finished; redirects the fetcher left to us are followed here.
    pub fn poll(&mut self, wait: Duration) -> Vec<usize> {
        let mut msgs = std::mem::take(&mut self.buffered);
        if msgs.is_empty() && !wait.is_zero() { if let Ok(m) = self.rx.recv_timeout(wait) { msgs.push(m) } }
        msgs.extend(self.rx.try_iter());
        let mut done = vec![];
        for (id, res) in msgs {
            let Some(r) = self.items.get_mut(id) else { continue };
            if !matches!(r.state, State::Pending) { continue }
            match res {
                Ok(resp) => {
                    if let Some(next) = redirect_target(&resp, &r.url) {
                        if r.hops < MAX_REDIRECTS { r.hops += 1; r.url = next; self.start(id); continue }
                        r.state = State::Failed("too many redirects".into());
                    } else {
                        let mut resp = resp;
                        if resp.url.is_empty() { resp.url = r.url.clone() }
                        r.state = State::Done(Arc::new(resp));
                    }
                }
                Err(e) => r.state = State::Failed(e.to_string()),
            }
            done.push(id);
        }
        done
    }
    pub fn pending(&self) -> usize { self.items.iter().filter(|r| matches!(r.state, State::Pending)).count() }
    pub fn pending_for_load(&self) -> usize { self.items.iter().filter(|r| r.delays_load && matches!(r.state, State::Pending)).count() }
    pub fn is_done(&self, id: usize) -> bool { !matches!(self.items[id].state, State::Pending) }
    /// The body if it arrived with a 2xx/3xx status.
    pub fn ok_response(&self, id: usize) -> Option<Arc<Response>> {
        match &self.items[id].state { State::Done(r) if r.status < 400 => Some(r.clone()), _ => None }
    }
    /// Why a finished request can't be used, for `failed_requests`.
    pub fn failure(&self, id: usize) -> Option<String> {
        let r = &self.items[id];
        match &r.state { State::Failed(m) => Some(format!("{}: {m}", r.url)), State::Done(x) if x.status >= 400 => Some(format!("{}: HTTP {}", r.url, x.status)), _ => None }
    }
}

thread_local! {
    /// Parallel prefetches kicked off for a wave of ES module imports, keyed by (fetcher ptr, url).
    static PREFETCHED: RefCell<HashMap<(usize, String), mpsc::Receiver<Result<Response>>>> = RefCell::new(HashMap::new());
}

fn fetcher_key(fetcher: &dyn Fetcher) -> usize {
    fetcher as *const dyn Fetcher as *const () as usize
}

fn enqueue_prefetches(fetcher: &dyn Fetcher, urls: Vec<String>, timeout_ms: u64) {
    if urls.is_empty() { return; }
    let fk = fetcher_key(fetcher);
    PREFETCHED.with(|cell| {
        let mut map = cell.borrow_mut();
        for u in urls.into_iter().take(1024) {
            if map.len() >= 2048 { break; }
            if urls::is_data(&u) { continue; }
            let key = (fk, u.clone());
            if map.contains_key(&key) { continue; }
            let (tx, rx) = mpsc::channel();
            let mut r = Request::get(u, ResourceKind::Script);
            r.timeout_ms = timeout_ms;
            fetcher.fetch(r, Box::new(move |res| { let _ = tx.send(res); }));
            map.insert(key, rx);
        }
    });
}

fn spawn_module_prefetches(fetcher: &dyn Fetcher, deadline: Instant) {
    let mut urls = anvil_js::take_module_prefetch_urls();
    let preloads = urls::take_modulepreloads();
    if !preloads.is_empty() {
        urls.extend(preloads);
    }
    if urls.is_empty() { return; }
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() { return; }
    let timeout_ms = (left.as_millis() as u64).clamp(1, 20_000);
    enqueue_prefetches(fetcher, urls, timeout_ms);
}

fn plain_script(req: &Request) -> bool { req.kind == ResourceKind::Script && req.method == "GET" && req.body.is_none() && req.headers.is_empty() }
/// The answer to a module import that was already asked for with its siblings.
fn prefetched(fetcher: &dyn Fetcher, req: &Request) -> Option<mpsc::Receiver<Result<Response>>> {
    if !plain_script(req) { return None }
    PREFETCHED.with(|cell| cell.borrow_mut().remove(&(fetcher_key(fetcher), req.url.clone())))
}

/// One outstanding document request. The network deadline is independent of
/// how much time the caller can give us in any particular event loop turn.
pub(crate) struct DocumentFetch {
    req: Request,
    rx: mpsc::Receiver<Result<Response>>,
    pub deadline: Instant,
    redirects: u8,
}

impl DocumentFetch {
    pub fn start(fetcher: &dyn Fetcher, req: Request, deadline: Instant) -> Result<Self> {
        let (_, rx) = mpsc::channel();
        let mut load = Self { req, deadline, redirects: 0, rx };
        load.send(fetcher)?;
        Ok(load)
    }

    fn send(&mut self, fetcher: &dyn Fetcher) -> Result<()> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        let req = &mut self.req;
        if left.is_zero() { return Err(Error::new(ErrorKind::Timeout, format!("{}: deadline passed before it answered", req.url))) }
        req.timeout_ms = req.timeout_ms.min(left.as_millis() as u64).max(1);
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        if urls::is_data(&req.url) {
            let _ = tx.send(urls::data_url(&req.url));
        } else if let Some(early) = prefetched(fetcher, req) {
            self.rx = early;
        } else {
            fetcher.fetch(req.clone(), Box::new(move |r| { let _ = tx.send(r); }));
        }
        Ok(())
    }

    pub fn poll(&mut self, fetcher: &dyn Fetcher, wait: Duration) -> Option<Result<Response>> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        let mut resp = match self.rx.recv_timeout(left.min(wait)) {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Some(Err(e)),
            Err(mpsc::RecvTimeoutError::Timeout) if wait < left => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => return Some(Err(Error::new(ErrorKind::Timeout, format!("{}: no answer before the deadline", self.req.url)))),
            Err(_) => return Some(Err(Error::new(ErrorKind::Other, format!("{}: fetch dropped", self.req.url)))),
        };
        let req = &mut self.req;
        if resp.url.is_empty() { resp.url = req.url.clone() }
        let Some(next) = redirect_target(&resp, &req.url) else { return Some(Ok(resp)) };
        if self.redirects >= MAX_REDIRECTS {
            return Some(Err(Error::new(ErrorKind::Http, format!("{}: too many redirects", req.url))));
        }
        self.redirects += 1;
        if resp.status == 303 || (matches!(resp.status, 301 | 302) && req.method == "POST") {
            req.method = "GET".into();
            req.body = None;
            req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
        }
        req.url = next;
        self.send(fetcher).err().map(Err)
    }
}

/// Explicit navigations and module imports wait for the same redirect machine.
pub fn fetch_wait(fetcher: &dyn Fetcher, req: Request, deadline: Instant) -> Result<Response> {
    if plain_script(&req) { spawn_module_prefetches(fetcher, deadline) }
    let mut load = DocumentFetch::start(fetcher, req, deadline)?;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Some(result) = load.poll(fetcher, left) { return result; }
    }
}
