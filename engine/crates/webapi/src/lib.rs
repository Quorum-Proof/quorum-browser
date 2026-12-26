//! What a page's scripts see: `window`, `document`, events, fetch, storage.
//! JavaScript files in `js/` build the objects; Rust ops in `ops_*.rs` do the work. See docs/WEBAPI.md.
use anvil_dom::Document;
use anvil_js::Runtime;
use anvil_types::*;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{atomic::AtomicBool, mpsc, Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// Loaded in this order into every page.
pub const SCRIPTS: &[(&str, &str)] = &[
    ("core.js", include_str!("../js/core.js")),
    ("events.js", include_str!("../js/events.js")),
    ("dom.js", include_str!("../js/dom.js")),
    ("html.js", include_str!("../js/html.js")),
    ("cssom.js", include_str!("../js/cssom.js")),
    ("timers.js", include_str!("../js/timers.js")),
    ("url.js", include_str!("../js/url.js")),
    ("net.js", include_str!("../js/net.js")),
    ("storage.js", include_str!("../js/storage.js")),
    ("observers.js", include_str!("../js/observers.js")),
    ("misc.js", include_str!("../js/misc.js")),
    ("canvas.js", include_str!("../js/canvas.js")),
    ("window.js", include_str!("../js/window.js")),
];

/// Geometry questions scripts ask; `anvil-page` answers after bringing layout up to date.
pub trait Geometry {
    fn set_style_rules(&self, _node: NodeId, _text: String) -> bool { false }
    fn bounds(&self, n: NodeId) -> Option<Rect>;
    fn computed(&self, n: NodeId, prop: &str) -> Option<String>;
    fn page_size(&self) -> Size;
    fn element_from_point(&self, p: Point) -> Option<NodeId>;
}

pub struct Timer {
    pub id: u32,
    pub due_ms: f64,
    pub repeat_ms: Option<f64>,
}

pub enum HostEvent {
    FetchDone { id: u32, result: Result<Response> },
}

/// State shared by the ops and the page. One per page, single thread.
pub struct Host {
    pub doc: RefCell<Document>,
    pub url: RefCell<String>,
    pub header_referrer: Cell<&'static str>,
    meta_referrer: Cell<Option<(u64, &'static str)>>,
    pub view: Cell<Viewport>,
    pub scroll: Cell<Point>,
    pub fetcher: Arc<dyn Fetcher>,
    pub geometry: RefCell<Option<Rc<dyn Geometry>>>,
    pub timers: RefCell<Vec<Timer>>,
    pub events_tx: mpsc::Sender<HostEvent>,
    pub events_rx: mpsc::Receiver<HostEvent>,
    pub in_flight: Cell<u32>,
    pub console: RefCell<Vec<ConsoleMessage>>,
    /** URL a script asked to go to */
    pub navigate_to: RefCell<Option<String>>,
    pub focused: Cell<Option<NodeId>>,
    pub form_values: RefCell<HashMap<NodeId, String>>,
    pub local_storage: RefCell<HashMap<String, String>>,
    pub session_storage: RefCell<HashMap<String, String>>,
    /** (node, kind) changes for MutationObserver */
    pub mutations: RefCell<VecDeque<Value>>,
    pub started: std::time::Instant,
    pub(crate) observing_mutations: Cell<bool>,
    pub(crate) time_origin_ms: f64,
    pub(crate) fetches: Arc<Mutex<HashMap<u32, Arc<AtomicBool>>>>,
}

impl Host {
    pub fn new(doc: Document, url: &str, view: Viewport, fetcher: Arc<dyn Fetcher>) -> Rc<Self> {
        let (events_tx, events_rx) = mpsc::channel();
        let time_origin_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        Rc::new(Self {
            doc: RefCell::new(doc),
            url: RefCell::new(url.into()),
            header_referrer: Cell::new(""),
            meta_referrer: Cell::new(None),
            view: Cell::new(view),
            scroll: Cell::default(),
            fetcher,
            geometry: RefCell::default(),
            timers: RefCell::default(),
            events_tx,
            events_rx,
            in_flight: Cell::new(0),
            console: RefCell::default(),
            navigate_to: RefCell::default(),
            focused: Cell::new(None),
            form_values: RefCell::default(),
            local_storage: RefCell::default(),
            session_storage: RefCell::default(),
            mutations: RefCell::default(),
            started: std::time::Instant::now(),
            observing_mutations: Cell::new(false),
            time_origin_ms,
            fetches: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        ops_canvas::drop_host(self);
    }
}

mod cors;
mod dom_helpers;
mod encoding;
pub mod ops_canvas;
pub mod ops_dom;
pub mod ops_misc;
pub mod ops_net;
pub mod referrer;
mod url_ops;
mod util;

/// Registers every op, then runs `SCRIPTS`.
pub fn install(rt: &mut Runtime, host: Rc<Host>) -> Result<()> {
    ops_dom::register(rt, &host);
    ops_net::register(rt, &host);
    ops_misc::register(rt, &host);
    ops_canvas::register(rt, &host);
    for (name, src) in SCRIPTS {
        rt.eval(src, &format!("anvil:{name}"))?;
    }
    Ok(())
}
