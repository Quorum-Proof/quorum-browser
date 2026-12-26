//! Browser-wide state: contexts, targets, sessions and the Browser and Target domains.
//!
//! Every page has two targets, as in current Chrome: a `tab` and the `page` inside it.
//! Playwright attaches to pages (the default filter skips tabs); Puppeteer attaches to
//! tabs and then to the page through the tab's own `Target.setAutoAttach`.
use crate::page::{self, DialogBridge, PageCmd, PageInfo};
use crate::proto::*;
use crate::{cookies, download};
use anvil_types::{BrowserContext, ContextFactory, Download};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

pub enum Out { Text(String), Close }
pub type OutTx = Sender<Out>;

#[derive(Clone, Debug)]
struct Filter(Vec<(Option<String>, bool)>);
impl Filter {
    fn default_filter() -> Self {
        Filter(vec![(Some("browser".into()), true), (Some("tab".into()), true), (None, false)])
    }
    fn parse(p: &J) -> Result<Self, CdpError> {
        match p.get("filter") {
            None | Some(J::Null) => Ok(Self::default_filter()),
            Some(J::Array(a)) => {
                let mut v = Vec::new();
                for e in a {
                    let ty = e.get("type").and_then(J::as_str).map(String::from);
                    v.push((ty, p_bool(e, "exclude")));
                }
                Ok(Filter(v))
            }
            _ => Err(CdpError::invalid("Invalid parameters: filter: array expected")),
        }
    }
    fn allows(&self, ty: &str) -> bool {
        for (t, ex) in &self.0 {
            if t.as_deref().map_or(true, |t| t == ty) { return !ex; }
        }
        false
    }
}

struct Conn {
    out: OutTx,
    discover: Option<Filter>,
    auto_attach: Option<(Filter, bool)>,
}
struct Ctx {
    owner: Option<u64>,
    dispose_on_detach: bool,
    /// Its own cookie jar, cache and storage.
    browser: Arc<dyn BrowserContext>,
    downloads: Option<download::Policy>,
}
pub struct Target {
    pub tab_id: String,
    pub context: String,
    pub info: Arc<Mutex<PageInfo>>,
    pub tx: Sender<PageCmd>,
    pub dialog: Arc<DialogBridge>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Page, Tab, Browser }
#[derive(Clone)]
struct Sess {
    conn: u64,
    page_id: String,
    kind: Kind,
    /// Session the `attachedToTarget` event went out on; None for the root connection.
    parent: Option<String>,
    /// A `/devtools/page/<id>` connection talks to its page without session ids.
    implicit: bool,
}

#[derive(Default)]
struct State {
    conns: HashMap<u64, Conn>,
    contexts: BTreeMap<String, Ctx>,
    targets: BTreeMap<String, Target>,
    sessions: HashMap<String, Sess>,
}

pub struct Hub {
    pub port: u16,
    pub token: Option<String>,
    pub browser_id: String,
    pub default_context: String,
    factory: ContextFactory,
    download_root: Option<std::path::PathBuf>,
    st: Mutex<State>,
}

pub const PRODUCT: &str = concat!("Anvil/", env!("CARGO_PKG_VERSION"));
pub const USER_AGENT: &str = concat!("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessAnvil/", env!("CARGO_PKG_VERSION"));
pub const PROTOCOL_VERSION: &str = "1.3";

pub enum Route { Page(Sender<PageCmd>), Tab, Browser, Gone }

impl Hub {
    pub fn new(port: u16, token: Option<String>, factory: ContextFactory, download_root: Option<std::path::PathBuf>) -> anvil_types::Result<Arc<Self>> {
        let default_context = new_id();
        let mut st = State::default();
        let browser = factory()?;
        st.contexts.insert(default_context.clone(), Ctx { owner: None, dispose_on_detach: false, browser, downloads: None });
        Ok(Arc::new(Hub { port, token, browser_id: new_id(), default_context, factory, download_root, st: Mutex::new(st) }))
    }

    /// The browser context a page belongs to.
    pub fn context_of(&self, page_id: &str) -> Option<Arc<dyn BrowserContext>> {
        let st = self.lock();
        let t = st.targets.get(page_id)?;
        st.contexts.get(&t.context).map(|c| c.browser.clone())
    }
    fn context_by_param(&self, p: &J) -> Result<Arc<dyn BrowserContext>, CdpError> {
        let id = p_str(p, "browserContextId").unwrap_or(&self.default_context);
        self.lock().contexts.get(id).map(|c| c.browser.clone())
            .ok_or_else(|| CdpError::server(format!("Failed to find browser context for id {id}")))
    }
    /// The dialog waiting on a session's page, if that session belongs to a page.
    pub fn dialog_bridge(&self, session: &str) -> Option<Arc<DialogBridge>> {
        let st = self.lock();
        let s = st.sessions.get(session).filter(|s| s.kind == Kind::Page)?;
        st.targets.get(&s.page_id).map(|t| t.dialog.clone())
    }

    /// Saves a page's download where its context's client asked, and tells that client.
    pub fn deliver_download(&self, page_id: &str, d: Download) {
        let (policy, out) = {
            let st = self.lock();
            let Some(t) = st.targets.get(page_id) else { return };
            let policy = st.contexts.get(&t.context).and_then(|c| c.downloads.clone());
            let out = policy.as_ref().and_then(|p| p.events_conn).and_then(|c| st.conns.get(&c)).map(|c| c.out.clone());
            (policy, out)
        };
        let Some(policy) = policy else {
            eprintln!("anvil-cdp: page {page_id}: download of {} dropped: downloads are denied (Browser.setDownloadBehavior was not called with allow)", d.url);
            return;
        };
        let guid = new_id();
        match download::save(&policy, &guid, &d) {
            Ok(path) => {
                if let Some(out) = out {
                    let _ = out.send(Out::Text(event("Browser.downloadWillBegin",
                        json!({"frameId": page_id, "guid": guid, "url": d.url, "suggestedFilename": d.suggested_name}), None)));
                    let n = d.body.len();
                    let _ = out.send(Out::Text(event("Browser.downloadProgress",
                        json!({"guid": guid, "totalBytes": n, "receivedBytes": n, "state": "completed", "filePath": path}), None)));
                }
            }
            Err(e) => eprintln!("anvil-cdp: page {page_id}: download of {} not saved: {e}", d.url),
        }
    }
    fn lock(&self) -> MutexGuard<'_, State> { self.st.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn version_json(&self) -> J {
        json!({"protocolVersion": PROTOCOL_VERSION, "product": PRODUCT, "revision": "anvil", "userAgent": USER_AGENT, "jsVersion": "V8"})
    }
    pub fn ws_url(&self, path: &str) -> String {
        let mut u = format!("ws://127.0.0.1:{}{}", self.port, path);
        if let Some(t) = &self.token { u.push_str("?token="); u.push_str(&crate::http::url_encode(t)); }
        u
    }

    pub fn add_conn(&self, id: u64, out: OutTx) {
        self.lock().conns.insert(id, Conn { out, discover: None, auto_attach: None });
    }

    /// Opens an implicit session for a `/devtools/page/<id>` connection.
    pub fn attach_implicit(&self, conn: u64, page_id: &str) -> Result<String, CdpError> {
        let mut st = self.lock();
        let (tx, out) = match (st.targets.get(page_id), st.conns.get(&conn)) {
            (Some(t), Some(c)) => (t.tx.clone(), c.out.clone()),
            _ => return Err(CdpError::server(format!("No such target id: {page_id}"))),
        };
        let sid = new_id();
        st.sessions.insert(sid.clone(), Sess { conn, page_id: page_id.into(), kind: Kind::Page, parent: None, implicit: true });
        let _ = tx.send(PageCmd::Attach { session: sid.clone(), out, wire: None });
        Ok(sid)
    }

    pub fn route(&self, session: &str) -> Route {
        let st = self.lock();
        match st.sessions.get(session) {
            Some(s) if s.kind == Kind::Tab => Route::Tab,
            Some(s) if s.kind == Kind::Browser => Route::Browser,
            Some(s) => match st.targets.get(&s.page_id) {
                Some(t) => Route::Page(t.tx.clone()),
                None => Route::Gone,
            },
            None => Route::Gone,
        }
    }
    pub fn session_belongs(&self, conn: u64, session: &str) -> bool {
        self.lock().sessions.get(session).map_or(false, |s| s.conn == conn)
    }
    pub fn wire_session(&self, session: &str) -> Option<String> {
        let st = self.lock();
        st.sessions.get(session).and_then(|s| if s.implicit { None } else { Some(session.to_string()) })
    }

    pub fn conn_closed(&self, conn: u64) {
        let mut doomed = Vec::new();
        {
            let mut st = self.lock();
            st.conns.remove(&conn);
            let sids: Vec<String> = st.sessions.iter().filter(|(_, s)| s.conn == conn).map(|(k, _)| k.clone()).collect();
            for sid in sids {
                if let Some(s) = st.sessions.remove(&sid) {
                    if let Some(t) = st.targets.get(&s.page_id) { let _ = t.tx.send(PageCmd::Detach { session: sid }); }
                }
            }
            let ctxs: Vec<String> = st.contexts.iter().filter(|(_, c)| c.owner == Some(conn) && c.dispose_on_detach).map(|(k, _)| k.clone()).collect();
            for c in ctxs {
                st.contexts.remove(&c);
                doomed.extend(st.targets.iter().filter(|(_, t)| t.context == c).map(|(k, _)| k.clone()));
            }
        }
        for id in doomed { self.close_target(&id); }
    }

    fn page_info_json(&self, id: &str, t: &Target, st: &State, ty: &str) -> J {
        let info = t.info.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let tid = if ty == "tab" { t.tab_id.clone() } else { id.to_string() };
        let attached = st.sessions.values().any(|s| s.page_id == id && (s.kind == Kind::Tab) == (ty == "tab"));
        let mut j = json!({"targetId": tid, "type": ty, "title": info.title, "url": info.url, "attached": attached,
            "canAccessOpener": false, "browserContextId": t.context});
        if ty == "page" { j["parentId"] = J::String(t.tab_id.clone()); }
        j
    }
    fn browser_info_json(&self) -> J {
        json!({"targetId": self.browser_id, "type": "browser", "title": "", "url": "", "attached": true, "canAccessOpener": false})
    }
    fn all_infos(&self, st: &State) -> Vec<J> {
        let mut v = vec![self.browser_info_json()];
        for (id, t) in &st.targets {
            v.push(self.page_info_json(id, t, st, "tab"));
            v.push(self.page_info_json(id, t, st, "page"));
        }
        v
    }

    /// Targets for `/json/list`.
    pub fn list_pages(&self) -> Vec<J> {
        let st = self.lock();
        st.targets.iter().map(|(id, t)| {
            let info = t.info.lock().unwrap_or_else(|e| e.into_inner()).clone();
            json!({"description": "", "id": id, "title": info.title, "type": "page", "url": info.url,
                "webSocketDebuggerUrl": self.ws_url(&format!("/devtools/page/{id}"))})
        }).collect()
    }

    /// Starts a page thread and announces it. Events go out before this returns, as in Chrome,
    /// because Playwright looks the page up as soon as `Target.createTarget` answers.
    pub fn create_target(self: &Arc<Self>, context: &str, url: &str) -> Result<String, CdpError> {
        if !self.lock().contexts.contains_key(context) {
            return Err(CdpError::server(format!("Failed to find browser context with id {context}")));
        }
        let page_id = new_id();
        let tab_id = new_id();
        let info = Arc::new(Mutex::new(PageInfo { url: "about:blank".into(), title: String::new() }));
        let browser = self.lock().contexts.get(context).map(|c| c.browser.clone())
            .ok_or_else(|| CdpError::server(format!("Failed to find browser context with id {context}")))?;
        let dialog = Arc::new(DialogBridge::default());
        let tx = page::spawn(self.clone(), browser, page_id.clone(), info.clone(), dialog.clone())?;
        {
            let mut st = self.lock();
            if !st.contexts.contains_key(context) {
                let _ = tx.send(PageCmd::Close);
                return Err(CdpError::server(format!("Failed to find browser context with id {context}")));
            }
            st.targets.insert(page_id.clone(), Target { tab_id, context: context.into(), info, tx: tx.clone(), dialog });
            self.announce_created(&mut st, &page_id);
        }
        if url != "about:blank" && !url.is_empty() {
            let _ = tx.send(PageCmd::Navigate { url: url.into() });
        }
        Ok(page_id)
    }

    fn announce_created(&self, st: &mut State, page_id: &str) {
        let Some(t) = st.targets.get(page_id) else { return };
        let tab = self.page_info_json(page_id, t, st, "tab");
        let page = self.page_info_json(page_id, t, st, "page");
        for c in st.conns.values() {
            if let Some(f) = &c.discover {
                for info in [&tab, &page] {
                    if f.allows(info["type"].as_str().unwrap_or("")) {
                        let _ = c.out.send(Out::Text(event("Target.targetCreated", json!({"targetInfo": info}), None)));
                    }
                }
            }
        }
        let auto: Vec<(u64, Filter, bool)> = st.conns.iter()
            .filter_map(|(id, c)| c.auto_attach.clone().map(|(f, w)| (*id, f, w))).collect();
        for (conn, f, wait) in auto {
            for kind in [Kind::Tab, Kind::Page] {
                let ty = if kind == Kind::Tab { "tab" } else { "page" };
                if f.allows(ty) { self.attach(st, conn, page_id, kind, None, wait); }
            }
        }
    }

    /// Creates a session and sends `Target.attachedToTarget` on `parent` (None = root).
    fn attach(&self, st: &mut State, conn: u64, page_id: &str, kind: Kind, parent: Option<String>, wait: bool) -> Option<String> {
        let out = st.conns.get(&conn)?.out.clone();
        let tx = st.targets.get(page_id)?.tx.clone();
        let sid = new_id();
        st.sessions.insert(sid.clone(), Sess { conn, page_id: page_id.into(), kind, parent: parent.clone(), implicit: false });
        if kind == Kind::Page {
            let _ = tx.send(PageCmd::Attach { session: sid.clone(), out: out.clone(), wire: Some(sid.clone()) });
        }
        let t = st.targets.get(page_id)?;
        let info = self.page_info_json(page_id, t, st, if kind == Kind::Tab { "tab" } else { "page" });
        let wire_parent = parent.as_ref().and_then(|p| st.sessions.get(p).map(|s| (p.clone(), s.implicit)))
            .and_then(|(p, imp)| if imp { None } else { Some(p) });
        let _ = out.send(Out::Text(event("Target.attachedToTarget",
            json!({"sessionId": sid, "targetInfo": info, "waitingForDebugger": wait}), wire_parent.as_deref())));
        self.info_changed_locked(st, page_id);
        Some(sid)
    }

    fn detach_session(&self, st: &mut State, sid: &str) {
        let Some(s) = st.sessions.remove(sid) else { return };
        let target_id = match (s.kind, st.targets.get(&s.page_id)) {
            (Kind::Tab, Some(t)) => t.tab_id.clone(),
            _ => s.page_id.clone(),
        };
        if let Some(t) = st.targets.get(&s.page_id) { let _ = t.tx.send(PageCmd::Detach { session: sid.into() }); }
        // Children attached through this session go with it.
        let kids: Vec<String> = st.sessions.iter().filter(|(_, c)| c.parent.as_deref() == Some(sid)).map(|(k, _)| k.clone()).collect();
        for k in kids { self.detach_session(st, &k); }
        if let Some(c) = st.conns.get(&s.conn) {
            let wire_parent = s.parent.as_ref().filter(|p| st.sessions.get(*p).map_or(false, |x| !x.implicit));
            let _ = c.out.send(Out::Text(event("Target.detachedFromTarget", json!({"sessionId": sid, "targetId": target_id}), wire_parent.map(|s| s.as_str()))));
        }
        self.info_changed_locked(st, &s.page_id);
    }

    pub fn close_target(&self, id: &str) -> bool {
        let mut st = self.lock();
        let page_id = if st.targets.contains_key(id) { id.to_string() } else {
            match st.targets.iter().find(|(_, t)| t.tab_id == id) { Some((k, _)) => k.clone(), None => return false }
        };
        let sids: Vec<String> = st.sessions.iter().filter(|(_, s)| s.page_id == page_id && s.kind == Kind::Page).map(|(k, _)| k.clone()).collect();
        for s in sids { self.detach_session(&mut st, &s); }
        let sids: Vec<String> = st.sessions.iter().filter(|(_, s)| s.page_id == page_id).map(|(k, _)| k.clone()).collect();
        for s in sids { self.detach_session(&mut st, &s); }
        let Some(t) = st.targets.remove(&page_id) else { return false };
        let _ = t.tx.send(PageCmd::Close);
        for c in st.conns.values() {
            if let Some(f) = &c.discover {
                if f.allows("page") { let _ = c.out.send(Out::Text(event("Target.targetDestroyed", json!({"targetId": page_id}), None))); }
                if f.allows("tab") { let _ = c.out.send(Out::Text(event("Target.targetDestroyed", json!({"targetId": t.tab_id}), None))); }
            }
        }
        true
    }

    /// Called by a page thread after its url or title changed.
    pub fn info_changed(&self, page_id: &str) {
        let st = self.lock();
        self.info_changed_locked(&st, page_id);
    }
    fn info_changed_locked(&self, st: &State, page_id: &str) {
        let Some(t) = st.targets.get(page_id) else { return };
        let tab = self.page_info_json(page_id, t, st, "tab");
        let page = self.page_info_json(page_id, t, st, "page");
        for c in st.conns.values() {
            if let Some(f) = &c.discover {
                for info in [&tab, &page] {
                    if f.allows(info["type"].as_str().unwrap_or("")) {
                        let _ = c.out.send(Out::Text(event("Target.targetInfoChanged", json!({"targetInfo": info}), None)));
                    }
                }
            }
        }
    }

    /// A page thread ended on its own (its page failed or panicked).
    pub fn page_gone(&self, page_id: &str, crashed: bool) {
        if crashed {
            let st = self.lock();
            for (sid, s) in st.sessions.iter().filter(|(_, s)| s.page_id == page_id && s.kind == Kind::Page) {
                if let Some(c) = st.conns.get(&s.conn) {
                    let wire = if s.implicit { None } else { Some(sid.as_str()) };
                    let _ = c.out.send(Out::Text(event("Inspector.targetCrashed", json!({}), wire)));
                }
            }
        }
        self.close_target(page_id);
    }

    /// Browser and Target domain calls, from the root or from a session.
    pub fn handle(self: &Arc<Self>, conn: u64, session: Option<&str>, method: &str, p: &J) -> Res {
        match method {
            "Browser.getVersion" => Ok(self.version_json()),
            "Browser.close" => {
                let ids: Vec<String> = self.lock().targets.keys().cloned().collect();
                for id in ids { self.close_target(&id); }
                if let Some(c) = self.lock().conns.get(&conn) { let _ = c.out.send(Out::Close); }
                Ok(json!({}))
            }
            "Browser.getWindowForTarget" | "Browser.getWindowBounds" | "Browser.setWindowBounds" | "Browser.setContentsSize" =>
                Err(CdpError::server("Browser window not found: Anvil is headless and has no windows")),
            "Browser.setDownloadBehavior" => {
                let policy = match p_str(p, "behavior") {
                    Some("deny") | Some("default") => None,
                    Some(b @ ("allow" | "allowAndName")) => {
                        let dir = need_str(p, "downloadPath").map_err(|_| CdpError::invalid("Invalid parameters: downloadPath is required to allow downloads"))?;
                        let dir = std::path::PathBuf::from(dir);
                        if !dir.is_absolute() { return Err(CdpError::invalid("Invalid parameters: downloadPath must be an absolute path")); }
                        // Playwright asks for downloads while it connects, whether or not a script wants any. An error
                        // here would end the connection, so the answer is yes and each download is refused, out loud.
                        let refused = match &self.download_root {
                            None => Some("downloads are off: start with `anvil serve --downloads DIR` to allow them".to_string()),
                            Some(root) if !download::within(root, &dir) => Some(format!("downloads into {} are refused: only {} is open", dir.display(), root.display())),
                            Some(_) => None,
                        };
                        if let Some(why) = refused {
                            static SAID: std::sync::Once = std::sync::Once::new();
                            SAID.call_once(|| eprintln!("anvil-cdp: {why}"));
                            None
                        } else {
                                                Some(download::Policy { dir, by_guid: b == "allowAndName", events_conn: if p_bool(p, "eventsEnabled") { Some(conn) } else { None } })
                        }
                    }
                    _ => return Err(CdpError::invalid("Invalid parameters: behavior")),
                };
                let id = p_str(p, "browserContextId").unwrap_or(&self.default_context).to_string();
                let mut st = self.lock();
                let c = st.contexts.get_mut(&id).ok_or_else(|| CdpError::server(format!("Failed to find browser context for id {id}")))?;
                c.downloads = policy;
                Ok(json!({}))
            }
            "Storage.getCookies" => {
                let ctx = self.context_by_param(p)?;
                let v: Vec<J> = ctx.cookies()?.iter().map(cookies::to_cdp).collect();
                Ok(json!({"cookies": v}))
            }
            "Storage.setCookies" => {
                let ctx = self.context_by_param(p)?;
                cookies::merge(&*ctx, p.get("cookies").unwrap_or(&J::Null))?;
                Ok(json!({}))
            }
            "Storage.clearCookies" => {
                self.context_by_param(p)?.set_cookies(Vec::new())?;
                Ok(json!({}))
            }
            "Browser.resetPermissions" => Ok(json!({})),
            "Browser.grantPermissions" | "Browser.setPermission" => Err(CdpError::unsupported("permission overrides")),
            "Target.setDiscoverTargets" => {
                let discover = p_bool(p, "discover");
                let f = Filter::parse(p)?;
                let mut st = self.lock();
                let infos = self.all_infos(&st);
                let Some(c) = st.conns.get_mut(&conn) else { return Err(CdpError::server("connection closed")) };
                if discover {
                    let first = c.discover.is_none();
                    c.discover = Some(f.clone());
                    if first {
                        for i in infos.iter().filter(|i| f.allows(i["type"].as_str().unwrap_or(""))) {
                            let _ = c.out.send(Out::Text(event("Target.targetCreated", json!({"targetInfo": i}), None)));
                        }
                    }
                } else {
                    c.discover = None;
                }
                Ok(json!({}))
            }
            "Target.setAutoAttach" => self.set_auto_attach(conn, session, p),
            "Target.getTargets" => {
                let f = Filter::parse(p)?;
                let st = self.lock();
                let v: Vec<J> = self.all_infos(&st).into_iter().filter(|i| f.allows(i["type"].as_str().unwrap_or(""))).collect();
                Ok(json!({"targetInfos": v}))
            }
            "Target.getTargetInfo" => {
                let st = self.lock();
                let id = match p_str(p, "targetId") {
                    Some(id) => id.to_string(),
                    None => match session.and_then(|s| st.sessions.get(s)) {
                        Some(s) => match s.kind {
                            Kind::Page | Kind::Browser => s.page_id.clone(),
                            Kind::Tab => st.targets.get(&s.page_id).map(|t| t.tab_id.clone()).unwrap_or_default(),
                        },
                        None => return Ok(json!({"targetInfo": self.browser_info_json()})),
                    },
                };
                self.all_infos(&st).into_iter().find(|i| i["targetId"] == id.as_str())
                    .map(|i| json!({"targetInfo": i}))
                    .ok_or_else(|| CdpError::invalid("No target with given id found"))
            }
            "Target.getBrowserContexts" => {
                let st = self.lock();
                let ids: Vec<&String> = st.contexts.keys().filter(|k| **k != self.default_context).collect();
                Ok(json!({"browserContextIds": ids, "defaultBrowserContextId": self.default_context}))
            }
            "Target.createBrowserContext" => {
                if p.get("proxyServer").map_or(false, |v| !v.is_null()) {
                    return Err(CdpError::unsupported("per-context proxies"));
                }
                let browser = (self.factory)().map_err(|e| CdpError::server(format!("Could not create a browser context: {e}")))?;
                let id = new_id();
                self.lock().contexts.insert(id.clone(), Ctx { owner: Some(conn), dispose_on_detach: p_bool(p, "disposeOnDetach"), browser, downloads: None });
                Ok(json!({"browserContextId": id}))
            }
            "Target.disposeBrowserContext" => {
                let id = need_str(p, "browserContextId")?;
                if id == self.default_context { return Err(CdpError::server("Cannot dispose the default browser context")); }
                let doomed: Vec<String> = {
                    let mut st = self.lock();
                    if st.contexts.remove(id).is_none() { return Err(CdpError::server(format!("Failed to find context with id {id}"))); }
                    st.targets.iter().filter(|(_, t)| t.context == id).map(|(k, _)| k.clone()).collect()
                };
                for t in doomed { self.close_target(&t); }
                Ok(json!({}))
            }
            "Target.createTarget" => {
                if p_bool(p, "enableBeginFrameControl") { return Err(CdpError::unsupported("BeginFrame control")); }
                let ctx = p_str(p, "browserContextId").unwrap_or(&self.default_context).to_string();
                let url = p_str(p, "url").unwrap_or("about:blank").to_string();
                let id = self.create_target(&ctx, &url)?;
                Ok(json!({"targetId": id}))
            }
            "Target.closeTarget" => {
                let id = need_str(p, "targetId")?;
                if self.close_target(id) { Ok(json!({"success": true})) } else { Err(CdpError::invalid("No target with given id found")) }
            }
            "Target.activateTarget" => {
                let id = need_str(p, "targetId")?;
                let st = self.lock();
                if st.targets.contains_key(id) || st.targets.values().any(|t| t.tab_id == id) { Ok(json!({})) }
                else { Err(CdpError::invalid("No target with given id found")) }
            }
            "Target.attachToTarget" => {
                let id = need_str(p, "targetId")?;
                if p.get("flatten").and_then(J::as_bool) == Some(false) || p.get("flatten").is_none() {
                    return Err(CdpError::unsupported("non-flat sessions; pass flatten: true"));
                }
                let mut st = self.lock();
                let (page_id, kind) = if st.targets.contains_key(id) { (id.to_string(), Kind::Page) } else {
                    match st.targets.iter().find(|(_, t)| t.tab_id == id) { Some((k, _)) => (k.clone(), Kind::Tab), None => return Err(CdpError::invalid("No target with given id found")) }
                };
                let sid = self.attach(&mut st, conn, &page_id, kind, session.map(String::from), false)
                    .ok_or_else(|| CdpError::server("attach failed"))?;
                Ok(json!({"sessionId": sid}))
            }
            "Target.detachFromTarget" => {
                let mut st = self.lock();
                let sid = match (p_str(p, "sessionId"), p_str(p, "targetId")) {
                    (Some(s), _) => s.to_string(),
                    (None, Some(t)) => st.sessions.iter().find(|(_, s)| s.conn == conn && s.page_id == t).map(|(k, _)| k.clone())
                        .ok_or_else(|| CdpError::invalid("No session for given target id found"))?,
                    _ => return Err(CdpError::invalid("Invalid parameters: sessionId or targetId expected")),
                };
                if st.sessions.get(&sid).map_or(true, |s| s.conn != conn) { return Err(CdpError::invalid("No session with given id")); }
                self.detach_session(&mut st, &sid);
                Ok(json!({}))
            }
            "Target.sendMessageToTarget" => Err(CdpError::unsupported("non-flat sessions (Target.sendMessageToTarget)")),
            "Target.attachToBrowserTarget" => {
                // Playwright opens a flat browser session to attach an additional
                // CDP client to a page without changing its automation session.
                if session.is_some() { return Err(CdpError::unsupported("nested browser sessions")); }
                let mut st = self.lock();
                let out = st.conns.get(&conn).ok_or_else(|| CdpError::server("Connection closed"))?.out.clone();
                let sid = new_id();
                st.sessions.insert(sid.clone(), Sess { conn, page_id: self.browser_id.clone(), kind: Kind::Browser, parent: None, implicit: false });
                let _ = out.send(Out::Text(event("Target.attachedToTarget", json!({
                    "sessionId":sid, "targetInfo":self.browser_info_json(), "waitingForDebugger":false
                }), None)));
                Ok(json!({"sessionId":sid}))
            }
            _ => Err(CdpError::not_found(method)),
        }
    }

    fn set_auto_attach(self: &Arc<Self>, conn: u64, session: Option<&str>, p: &J) -> Res {
        let auto = p_bool(p, "autoAttach");
        if auto && !p_bool(p, "flatten") { return Err(CdpError::unsupported("non-flat auto-attach; pass flatten: true")); }
        let wait = p_bool(p, "waitForDebuggerOnStart");
        let f = Filter::parse(p)?;
        let mut st = self.lock();
        match session {
            None => {
                let Some(c) = st.conns.get_mut(&conn) else { return Err(CdpError::server("connection closed")) };
                if !auto { c.auto_attach = None; return Ok(json!({})); }
                c.auto_attach = Some((f.clone(), wait));
                let ids: Vec<String> = st.targets.keys().cloned().collect();
                for id in ids {
                    for kind in [Kind::Tab, Kind::Page] {
                        let ty = if kind == Kind::Tab { "tab" } else { "page" };
                        let already = st.sessions.values().any(|s| s.conn == conn && s.page_id == id && s.kind == kind && s.parent.is_none());
                        if f.allows(ty) && !already { self.attach(&mut st, conn, &id, kind, None, wait); }
                    }
                }
                Ok(json!({}))
            }
            Some(sid) => {
                let Some(s) = st.sessions.get(sid).cloned() else { return Err(CdpError::server("Session closed")) };
                // A page has no child targets: iframes and workers run inside it.
                if s.kind == Kind::Tab && auto && f.allows("page") {
                    let already = st.sessions.values().any(|c| c.parent.as_deref() == Some(sid));
                    if !already { self.attach(&mut st, conn, &s.page_id, Kind::Page, Some(sid.to_string()), wait); }
                }
                Ok(json!({}))
            }
        }
    }
}
