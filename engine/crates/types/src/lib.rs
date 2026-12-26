//! Shared contract. Owned by the lead. Every other crate builds against this.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
pub mod style;
pub use style::*;
pub mod fetch;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point { pub x: f32, pub y: f32 }
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Size { pub w: f32, pub h: f32 }
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self { Self { x, y, w, h } }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.x + self.w && p.y < self.y + self.h
    }
    pub fn center(&self) -> Point { Point { x: self.x + self.w / 2.0, y: self.y + self.h / 2.0 } }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Color { pub r: u8, pub g: u8, pub b: u8, pub a: u8 }
impl Color {
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Color = Color { r: 255, g: 255, b: 255, a: 255 };
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Viewport { pub width: f32, pub height: f32, pub scale: f32 }
impl Default for Viewport { fn default() -> Self { Self { width: 1280.0, height: 720.0, scale: 1.0 } } }

/// Index into `anvil_dom::Document`. 0 is always the document node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorKind { Dns, Connect, Tls, Timeout, Blocked, Http, Parse, Script, Memory, Unsupported, NotFound, Io, Other }
/// The one error type. Failures are always reported, never swallowed into an empty success.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Error { pub kind: ErrorKind, pub message: String }
impl Error { pub fn new(kind: ErrorKind, m: impl Into<String>) -> Self { Self { kind, message: m.into() } } }
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:?}: {}", self.kind, self.message) }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceKind { Document, Script, Stylesheet, Image, Font, Fetch, Other }
#[derive(Debug, Clone)]
pub struct Request {
    pub url: String, pub method: String, pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>, pub kind: ResourceKind, pub timeout_ms: u64,
    /// Present for script Fetch and XHR, including internal CORS preflights.
    pub fetch_policy: Option<fetch::FetchPolicy>,
}
impl Request {
    pub fn get(url: impl Into<String>, kind: ResourceKind) -> Self {
        Self { url: url.into(), method: "GET".into(), headers: vec![], body: None, kind, timeout_ms: 20_000, fetch_policy: None }
    }
}
#[derive(Debug, Clone, Default)]
pub struct Response { pub url: String, pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8> }
impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}
pub type FetchCallback = Box<dyn FnOnce(Result<Response>) + Send>;
/// Network access. `fetch` may run on any thread; the callback is called exactly once.
pub trait Fetcher: Send + Sync {
    fn fetch(&self, req: Request, done: FetchCallback);
    fn fetch_blocking(&self, req: Request) -> Result<Response> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.fetch(req, Box::new(move |r| { let _ = tx.send(r); }));
        rx.recv().unwrap_or_else(|_| Err(Error::new(ErrorKind::Other, "fetch dropped")))
    }
    /// `document.cookie` view for a URL (HttpOnly left out) and its setter.
    fn cookies_for_script(&self, _url: &str) -> String { String::new() }
    fn set_cookie_from_script(&self, _url: &str, _cookie: &str) {}
    /// Every cookie in the jar, HttpOnly ones too. For the client driving the browser, never for scripts.
    fn cookies(&self) -> Result<Vec<BrowserCookie>> { Err(Error::new(ErrorKind::Unsupported, "this fetcher keeps no cookie jar")) }
    /// Replaces the whole jar.
    fn set_cookies(&self, _all: Vec<BrowserCookie>) -> Result<()> { Err(Error::new(ErrorKind::Unsupported, "this fetcher keeps no cookie jar")) }
}

/// A cookie as the driving client sees it. `domain` starts with a dot unless the cookie is host-only.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BrowserCookie {
    pub name: String, pub value: String, pub domain: String, pub path: String,
    /// Seconds since 1970; None for a session cookie.
    pub expires: Option<i64>,
    pub http_only: bool, pub secure: bool,
    /// "Strict", "Lax" or "None".
    pub same_site: String,
}

/// `alert`, `confirm`, `prompt` and `beforeunload`, waiting on whoever drives the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DialogKind { Alert, Confirm, Prompt, BeforeUnload }
impl DialogKind {
    pub fn as_str(self) -> &'static str {
        match self { DialogKind::Alert => "alert", DialogKind::Confirm => "confirm", DialogKind::Prompt => "prompt", DialogKind::BeforeUnload => "beforeunload" }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dialog { pub kind: DialogKind, pub message: String, pub default_prompt: String, pub url: String }
/// `text` is what a prompt returns when accepted; None means its default.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DialogAnswer { pub accept: bool, pub text: Option<String> }
/// Called on the page's own thread while the script that opened the dialog waits. The page can't
/// interrupt it, so a handler must give up and dismiss after `DIALOG_TIMEOUT_MS` by itself.
pub type DialogHandler = Arc<dyn Fn(&Dialog) -> DialogAnswer + Send + Sync>;
/// Longest a handler should keep a script waiting before it dismisses the dialog itself.
pub const DIALOG_TIMEOUT_MS: u64 = 5_000;

/// A response the page turned into a download instead of a document (`Content-Disposition: attachment`).
#[derive(Debug, Clone, Default)]
pub struct Download { pub url: String, /** already passed through `safe_file_name` */ pub suggested_name: String, pub mime: String, pub body: Arc<Vec<u8>> }
/// Downloads larger than this are refused, whatever the network limit.
pub const MAX_DOWNLOAD_BYTES: usize = 50 << 20;
/// Downloads a page holds for its driver before the oldest is dropped.
pub const MAX_PENDING_DOWNLOADS: usize = 8;

/// A file name that can't leave its folder or upset a file system: no separators, no control
/// characters, no leading dots, no reserved Windows names, at most 120 characters.
pub fn safe_file_name(name: &str) -> String {
    let mut s: String = name.chars().map(|c| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
        c if c.is_control() => '_',
        c => c,
    }).collect();
    s = s.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > 120 {
        let ext: String = s.rsplit_once('.').map(|(_, e)| e).filter(|e| e.len() <= 10 && !e.is_empty()).map(|e| format!(".{e}")).unwrap_or_default();
        s = s.chars().take(120 - ext.chars().count()).collect::<String>() + &ext;
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if s.is_empty() || reserved { s = format!("download{}", if s.is_empty() { String::new() } else { format!("-{s}") }) }
    s
}

/// One entry of a tab's session history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry { pub url: String, pub title: String }

/// Values crossing between scripts and native code. Nodes cross as `Num(node_id)`.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value { #[default] Undefined, Null, Bool(bool), Num(f64), Str(String), Bytes(Arc<Vec<u8>>), List(Vec<Value>), Map(BTreeMap<String, Value>) }
impl Value {
    pub fn as_str(&self) -> Option<&str> { if let Value::Str(s) = self { Some(s) } else { None } }
    pub fn as_num(&self) -> Option<f64> { if let Value::Num(n) = self { Some(*n) } else { None } }
    pub fn as_node(&self) -> Option<NodeId> { self.as_num().filter(|n| *n >= 0.0).map(|n| NodeId(n as u32)) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitUntil { DomContentLoaded, Load, Settled }
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsoleMessage { pub level: String, pub text: String }
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoadReport {
    pub url: String, pub status: u16, pub settled: bool, pub script_errors: Vec<String>,
    pub failed_requests: Vec<String>, pub console: Vec<ConsoleMessage>, pub elapsed_ms: u64,
}
/// Readings of the live document, after scripts ran, with its real styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reading { Text, Markdown, Links, Tables, Snapshot }
/// Native iframe attributes. Script-side overrides of getAttribute or querySelectorAll
/// must not turn a sandboxed frame into a normal one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameSource { pub owner: NodeId, pub src: String, pub name: String, pub scripts_disabled: bool }

/// What the DevTools server, the MCP server and the command line drive. `anvil-page` implements it.
/// Not `Send`: a page lives on the thread that made it.
pub trait PageApi {
    fn goto(&mut self, url: &str, wait: WaitUntil, timeout_ms: u64) -> Result<LoadReport>;
    fn set_content(&mut self, html: &str, base_url: &str) -> Result<LoadReport>;
    fn url(&self) -> String;
    fn title(&self) -> String;
    fn html(&self) -> String;
    fn eval(&mut self, source: &str) -> Result<Value>;
    /// Runs one or more turns. True means the page has settled.
    fn pump(&mut self, max_ms: u64) -> Result<bool>;
    fn query(&self, selector: &str) -> Result<Vec<NodeId>>;
    /// New document versions invalidate the frame owner list. Pages without
    /// subframe support can leave both defaults in place.
    /// Stable until navigation replaces the document. None for adapters without document identity.
    fn navigation_id(&self) -> Option<u64> { None }
    fn drive_control(&mut self, _target: NodeId, _operation: &str, _text: &str) -> Result<Point> {
        Err(Error::new(ErrorKind::Unsupported, "control action unavailable"))
    }
    fn document_version(&self) -> Option<u64> { None }
    fn frame_sources(&self, _limit: usize) -> Vec<FrameSource> { Vec::new() }
    /// Metadata is only sent to the owner after same-origin checks have succeeded.
    fn frame_document_info(&self) -> (bool, &'static str, bool) { (false, "UTF-8", false) }
    fn disable_frame_scripts(&mut self) -> Result<()> {
        Err(Error::new(ErrorKind::Unsupported, "this adapter cannot disable frame scripts"))
    }
    /// Require the same origin and check response embedding policy before running child scripts.
    fn restrict_to_parent(&mut self, _parent: &str) -> Result<()> {
        Err(Error::new(ErrorKind::Unsupported, "this adapter has no frame policy"))
    }
    /// Topmost hit, including stacking and pointer-events. Frame routing must
    /// not send a click through an overlay to the document behind it.
    fn hit_test(&mut self, _at: Point) -> Result<Option<NodeId>> { Ok(None) }
    fn bounds(&mut self, node: NodeId) -> Result<Option<Rect>>;
    fn click(&mut self, at: Point) -> Result<()>;
    fn hover(&mut self, _at: Point) -> Result<()> { Err(Error::new(ErrorKind::Unsupported, "no pointer hover")) }
    fn type_text(&mut self, text: &str) -> Result<()>;
    fn press(&mut self, key: &str) -> Result<()>;
    fn scroll_to(&mut self, at: Point) -> Result<()>;
    fn set_viewport(&mut self, v: Viewport) -> Result<()>;
    fn screenshot_png(&mut self, full_page: bool) -> Result<Vec<u8>>;
    /// Child viewport PNGs keyed by native iframe owner. The renderer clips
    /// and stacks them with the rest of the document.
    fn screenshot_with_frames(&mut self, full_page: bool, frames: &[(NodeId, Vec<u8>)]) -> Result<Vec<u8>> {
        if frames.is_empty() { return self.screenshot_png(full_page); }
        Err(Error::new(ErrorKind::Unsupported, "this page cannot composite subframes"))
    }
    /// Links and tables come back as JSON text. Text a person can't see is left out.
    fn read(&mut self, _what: Reading, _main_only: bool) -> Result<String> { Err(Error::new(ErrorKind::Unsupported, "this page can't be read as text")) }
    /// Who answers `alert`, `confirm` and `prompt`. Without a handler they are dismissed at once.
    fn set_dialog_handler(&mut self, _handler: Option<DialogHandler>) -> Result<()> { Err(Error::new(ErrorKind::Unsupported, "this page can't hand dialogs to a driver")) }
    /// Downloads started since the last call. A page that never downloads has none.
    fn take_downloads(&mut self) -> Vec<Download> { Vec::new() }
    /// The session history and the index of the current entry.
    fn history(&self) -> Result<(usize, Vec<HistoryEntry>)> { Err(Error::new(ErrorKind::Unsupported, "this page keeps no session history")) }
    /// Moves to history entry `index`, as Back and Forward do. Some(report) if a new document loaded,
    /// None if the move stayed inside the current document (scripts got `popstate`).
    fn go_history(&mut self, _index: usize, _timeout_ms: u64) -> Result<Option<LoadReport>> { Err(Error::new(ErrorKind::Unsupported, "this page keeps no session history")) }
}
/// Makes pages that all share one cookie jar, cache and storage. See `BrowserContext` for separate ones.
pub type PageFactory = Arc<dyn Fn() -> Result<Box<dyn PageApi>> + Send + Sync>;

/// One browser context: a cookie jar, an HTTP cache and storage that no other context sees.
/// Pages made by one context share them.
pub trait BrowserContext: Send + Sync {
    fn new_page(&self) -> Result<Box<dyn PageApi>>;
    /// Every cookie of this context, HttpOnly ones too.
    fn cookies(&self) -> Result<Vec<BrowserCookie>> { Err(Error::new(ErrorKind::Unsupported, "this context exposes no cookie jar")) }
    /// Replaces every cookie of this context.
    fn set_cookies(&self, _all: Vec<BrowserCookie>) -> Result<()> { Err(Error::new(ErrorKind::Unsupported, "this context exposes no cookie jar")) }
}
/// Makes a new, empty browser context each call.
pub type ContextFactory = Arc<dyn Fn() -> Result<Arc<dyn BrowserContext>> + Send + Sync>;

/// Wraps a `PageFactory` as contexts that all share its one jar. Honest only where isolation doesn't matter (tests, one-tab tools).
pub fn shared_contexts(pages: PageFactory) -> ContextFactory {
    struct Shared(PageFactory);
    impl BrowserContext for Shared { fn new_page(&self) -> Result<Box<dyn PageApi>> { (self.0)() } }
    Arc::new(move || Ok(Arc::new(Shared(pages.clone())) as Arc<dyn BrowserContext>))
}
