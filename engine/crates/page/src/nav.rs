//! Navigations: fetching a document, committing it, fragments, `javascript:` URLs and refresh.
use crate::render::{Geo, Render};
use crate::scripts::{Mode, Replay};
use crate::{loader, urls, Page, Phase};
use anvil_dom::Document;
use anvil_types::*;
use anvil_webapi::Host;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

/// Internal URL scheme for moves through session history; never fetched.
pub(crate) const HISTORY_SCHEME: &str = "anvil-history:";
/// Session history entries kept per tab.
const MAX_HISTORY: usize = 200;

#[derive(Debug, Clone)]
pub(crate) struct HistEntry { pub url: String, /** `Page::serial` of the document it belongs to */ pub doc: u64, /** index in that document's script-side stack */ pub js: u64 }

/// `Some(file name)` if this response is a download: `Content-Disposition: attachment`, or a type
/// a browser never shows (`application/octet-stream`, archives).
pub fn download_name(resp: &Response) -> Option<String> {
    let cd = resp.header("content-disposition").unwrap_or("");
    let attachment = cd.split(';').next().is_some_and(|t| t.trim().eq_ignore_ascii_case("attachment"));
    let mime = resp.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let binary = matches!(mime.as_str(), "application/octet-stream" | "application/zip" | "application/gzip" | "application/x-gzip" | "application/x-tar" | "application/x-7z-compressed");
    if !attachment && !binary { return None }
    let from_header = disposition_filename(cd);
    let from_url = url::Url::parse(&resp.url).ok()
        .and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(String::from)))
        .map(|s| String::from_utf8_lossy(&urls::percent_decode(&s)).into_owned())
        .filter(|s| !s.is_empty());
    Some(safe_file_name(&from_header.or(from_url).unwrap_or_else(|| "download".into())))
}

/// `filename*=UTF-8''...` wins over `filename=`, as RFC 6266 says.
fn disposition_filename(cd: &str) -> Option<String> {
    let mut plain = None;
    for part in cd.split(';').skip(1) {
        let Some((k, v)) = part.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "filename*" {
            let mut it = v.splitn(3, '\'');
            let (charset, _lang, value) = (it.next().unwrap_or(""), it.next(), it.next());
            if let Some(value) = value {
                let bytes = urls::percent_decode(value);
                if charset.eq_ignore_ascii_case("utf-8") { return Some(String::from_utf8_lossy(&bytes).into_owned()) }
                return Some(bytes.iter().map(|&b| b as char).collect());
            }
        } else if k == "filename" && plain.is_none() {
            let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
            plain = Some(v.replace("\\\"", "\"").replace("\\\\", "\\"));
        }
    }
    plain.filter(|s| !s.is_empty())
}

fn escape_html(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

/// `5; url=next.html` -> (5000 ms, "next.html"). The URL is empty for "reload this page".
pub fn parse_refresh(content: &str) -> Option<(f64, String)> {
    let c = content.trim_start();
    let digits: String = c.chars().take_while(|ch| ch.is_ascii_digit() || *ch == '.').collect();
    if digits.is_empty() || digits.len() > 12 { return None }
    let secs: f64 = digits.trim_end_matches('.').parse().unwrap_or(0.0);
    let mut rest = c[digits.len()..].trim_start_matches(|ch: char| ch.is_ascii_whitespace() || ch == ';' || ch == ',');
    if rest.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("url")) {
        let after = rest[3..].trim_start();
        if let Some(a) = after.strip_prefix('=') { rest = a.trim_start() }
    }
    let url = rest.trim().trim_matches(|ch| ch == '\'' || ch == '"').to_string();
    Some((secs * 1000.0, url))
}

impl Page {
    /// Loads a request into this tab by `deadline`. A fragment change on the same document scrolls
    /// instead of loading. If the fetch fails the current document stays.
    pub(crate) fn navigate(&mut self, req: Request, deadline: Instant) -> Result<()> {
        self.loading_document = None;
        let cur = self.url();
        if req.url.get(..11).is_some_and(|p| p.eq_ignore_ascii_case("javascript:")) {
            if !self.config.scripts {
                return Err(Error::new(ErrorKind::Blocked, "script navigation is disabled for this document"));
            }
            let code = String::from_utf8_lossy(&urls::percent_decode(&req.url[11..])).into_owned();
            self.js("@classic", &[Value::Str("javascript:".into()), Value::Str(code)]);
            return Ok(());
        }
        if self.traversal.is_none() && req.method == "GET" && self.serial > 0 && req.url.contains('#') && urls::without_fragment(&req.url) == urls::without_fragment(&cur) {
            self.fragment_navigation(&req.url);
            return Ok(());
        }
        if let Some(index) = req.url.strip_prefix(HISTORY_SCHEME).and_then(|i| i.parse::<usize>().ok()) {
            return self.traverse(index, deadline).map(|_| ());
        }
        if self.parent_origin.as_ref().is_some_and(|p| urls::origin(&req.url) != *p) {
            return Err(Error::new(ErrorKind::Blocked, "cross-origin frame navigation"));
        }
        let traversal = self.traversal.take();
        let resp = if req.url == "about:blank" {
            Response { url: req.url.clone(), status: 200, headers: vec![("content-type".into(), "text/html".into())], body: vec![] }
        } else if self.pumping {
            // The poll budget is not a network timeout. Keep the same request
            // across turns, including non-idempotent form submissions.
            let until = Self::deadline_in(req.timeout_ms.min(crate::DEFAULT_TIMEOUT_MS));
            self.loading_document = Some((loader::DocumentFetch::start(&*self.config.fetcher, req, until)?, traversal));
            return Ok(());
        } else {
            loader::fetch_wait(&*self.config.fetcher, req, deadline)?
        };
        self.commit_response(resp, deadline, traversal)
    }

    pub(crate) fn commit_response(&mut self, resp: Response, deadline: Instant, traversal: Option<usize>) -> Result<()> {
        if let Some(parent) = &self.parent_origin { crate::frame_policy::check(parent, &resp)?; }
        if let Some(name) = download_name(&resp) {
            self.queue_download(resp, name);
            return Ok(());
        }
        self.leave();
        self.commit(resp, deadline);
        self.record_entry(traversal);
        Ok(())
    }

    /// Keeps a download for the driver. The current document stays, as in a browser.
    fn queue_download(&mut self, resp: Response, name: String) {
        if resp.body.len() > MAX_DOWNLOAD_BYTES {
            self.failed(format!("{}: download of {} bytes refused, the limit is {MAX_DOWNLOAD_BYTES}", resp.url, resp.body.len()));
            return;
        }
        if self.downloads.len() >= MAX_PENDING_DOWNLOADS {
            let old = self.downloads.remove(0);
            self.warn_once("downloads-dropped", &format!("nobody collected downloads; dropped {}", old.url));
        }
        let mime = resp.header("content-type").unwrap_or("application/octet-stream").split(';').next().unwrap_or("").trim().to_string();
        self.downloads.push(Download { url: resp.url, suggested_name: name, mime, body: std::sync::Arc::new(resp.body) });
    }

    /// The entry for the document just committed. A move through history overwrites its own entry,
    /// loading the URL of the current entry again replaces it (a reload), anything else adds one
    /// and cuts the entries ahead.
    pub(crate) fn record_entry(&mut self, traversal: Option<usize>) {
        let e = HistEntry { url: self.url(), doc: self.serial, js: 0 };
        if let Some(i) = traversal.filter(|i| *i < self.hist.len()) {
            self.hist[i] = e;
            self.hist_index = i;
            return;
        }
        let replace = match self.hist.get(self.hist_index) {
            None => false,
            Some(cur) => cur.url == e.url || (self.hist.len() == 1 && cur.url == "about:blank"),
        };
        if replace { self.hist[self.hist_index] = e; return }
        self.hist.truncate(self.hist_index + 1);
        self.hist.push(e);
        if self.hist.len() > MAX_HISTORY { self.hist.remove(0); }
        self.hist_index = self.hist.len() - 1;
    }

    /// A note from `history.pushState`/`replaceState`/`go` (see `anvil_webapi::ops_misc::HISTORY_LEVEL`).
    pub(crate) fn history_note(&mut self, note: &str) {
        let mut parts = note.splitn(3, ' ');
        let (kind, a, b) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        match kind {
            "push" | "replace" => {
                let e = HistEntry { url: b.to_string(), doc: self.serial, js: a.parse().unwrap_or(0) };
                if kind == "replace" || self.hist.is_empty() {
                    if self.hist.is_empty() { self.hist.push(e) } else { self.hist[self.hist_index] = e }
                    return;
                }
                self.hist.truncate(self.hist_index + 1);
                self.hist.push(e);
                if self.hist.len() > MAX_HISTORY { self.hist.remove(0); }
                self.hist_index = self.hist.len() - 1;
            }
            "go" => {
                let Ok(d) = a.parse::<i64>() else { return };
                let target = self.hist_index as i64 + d;
                if d == 0 || target < 0 || target >= self.hist.len() as i64 || self.pending_nav.is_some() { return }
                // Run on the loop's next turn, as browsers do, through the navigation path.
                self.pending_nav = Some(Request::get(format!("{HISTORY_SCHEME}{target}"), ResourceKind::Document));
            }
            _ => {}
        }
    }

    /// Moves to entry `index`. Inside the current document only the URL changes and scripts get
    /// `popstate`; otherwise the entry's URL loads again. Returns true if a new document loaded.
    pub(crate) fn traverse(&mut self, index: usize, deadline: Instant) -> Result<bool> {
        let Some(e) = self.hist.get(index).cloned() else {
            return Err(Error::new(ErrorKind::NotFound, format!("no history entry {index}; there are {}", self.hist.len())));
        };
        if e.doc == self.serial {
            let old = self.url();
            *self.host.url.borrow_mut() = e.url.clone();
            self.hist_index = index;
            self.js_dispatch("history", &[Value::Num(e.js as f64), Value::Str(old)]);
            return Ok(false);
        }
        self.traversal = Some(index);
        let r = self.navigate(Request::get(e.url, ResourceKind::Document), deadline);
        self.traversal = None;
        r.map(|_| true)
    }

    fn fragment_navigation(&mut self, url: &str) {
        let old = self.url();
        *self.host.url.borrow_mut() = url.to_string();
        if old != url {
            // A fragment link is a same-document visit. Retain the previous
            // entry, including its pushState data, for Back and Forward.
            let js = self.hist.get(self.hist_index).map_or(0, |e| e.js.saturating_add(1));
            self.hist.truncate(self.hist_index + 1);
            self.hist.push(HistEntry { url: url.to_string(), doc: self.serial, js });
            if self.hist.len() > MAX_HISTORY { self.hist.remove(0); }
            self.hist_index = self.hist.len() - 1;
            self.js_dispatch("fragment_entry", &[Value::Num(js as f64)]);
        }
        let frag = String::from_utf8_lossy(&urls::percent_decode(urls::fragment(url).unwrap_or(""))).into_owned();
        self.scroll_to_fragment(&frag);
        if old != url { self.fire_event(None, "hashchange", false, false); }
    }

    pub(crate) fn scroll_to_fragment(&mut self, frag: &str) {
        if frag.is_empty() || frag.eq_ignore_ascii_case("top") {
            if frag.eq_ignore_ascii_case("top") { self.scroll_page(Point::default()) }
            return;
        }
        let target = {
            let doc = self.host.doc.borrow();
            let all = doc.walk(Document::ROOT);
            all.iter().copied().find(|&n| doc.attr(n, "id") == Some(frag))
                .or_else(|| all.iter().copied().find(|&n| doc.tag(n) == "a" && doc.attr(n, "name") == Some(frag)))
        };
        let Some(t) = target else { return };
        if self.update_render().is_err() { return }
        let r = self.render.borrow().layout.bounds(t);
        match r {
            Some(r) => { let x = self.host.scroll.get().x; self.scroll_page(Point { x, y: r.y }) }
            None => self.warn_once("fragment-no-box", "the fragment target has no box, so the page did not scroll"),
        }
    }

    /// Before a document goes: `beforeunload`, keep its storage.
    pub(crate) fn leave(&mut self) {
        if self.serial > 0 { self.lifecycle("beforeunload") }
        self.drain_console();
        self.save_storage();
    }
    fn save_storage(&mut self) {
        let o = urls::origin(&self.url());
        if o == "null" { return }
        let local = self.host.local_storage.borrow().clone();
        let session = self.host.session_storage.borrow().clone();
        if let Some(shared) = &self.shared_local {
            shared.lock().unwrap_or_else(|e| e.into_inner()).insert(o.clone(), local.clone());
        }
        self.storage.insert(o, (local, session));
    }

    /// Makes `resp` the current document and starts loading it.
    pub(crate) fn commit(&mut self, resp: Response, deadline: Instant) {
        self.loading_document = None;
        let ct = resp.header("content-type").unwrap_or("").to_ascii_lowercase();
        let (text, encoding) = anvil_html::decode_with_encoding(&resp.body, resp.header("content-type"));
        let mime = ct.split(';').next().unwrap_or("").trim().to_string();
        let html = if mime.is_empty() || mime.contains("html") || mime.ends_with("xml") || mime.ends_with("+xml") {
            text
        } else if mime.starts_with("image/") {
            format!("<!DOCTYPE html><html><body style=\"margin:0\"><img src=\"{}\"></body></html>", escape_html(&resp.url))
        } else {
            format!("<!DOCTYPE html><html><body><pre>{}</pre></body></html>", escape_html(&text))
        };
        let mut doc = if mime == "application/xhtml+xml" {
            anvil_html::parse_xhtml(&html).unwrap_or_else(|| {
                anvil_html::parse_document("<!doctype html><title>XML parsing error</title><p>Invalid or unsupported XHTML document.</p>")
            })
        } else {
            (self.parse)(&html)
        };
        doc.charset = encoding;
        doc.scripting = self.config.scripts;
        let host = Host::new(doc, &resp.url, self.config.view, self.config.fetcher.clone());
        host.header_referrer.set(anvil_webapi::referrer::from_response(&resp));
        let origin = urls::origin(&resp.url);
        if let Some((l, s)) = self.storage.get(&origin) {
            *host.local_storage.borrow_mut() = l.clone();
            *host.session_storage.borrow_mut() = s.clone();
        }
        // localStorage belongs to the browser context, so other tabs' saved changes win.
        if let Some(shared) = &self.shared_local {
            if let Some(l) = shared.lock().unwrap_or_else(|e| e.into_inner()).get(&origin) { *host.local_storage.borrow_mut() = l.clone() }
        }
        anvil_webapi::ops_misc::set_dialog_handler(&self.host, None);
        if let Some(h) = &self.dialog_handler { anvil_webapi::ops_misc::set_dialog_handler(&host, Some(h.clone())) }
        let fonts = if self.web_fonts_used { anvil_text::Fonts::new() } else { self.render.borrow().fonts.clone() };
        self.web_fonts_used = false;
        self.render = Rc::new(RefCell::new(Render::new(fonts)));
        *host.geometry.borrow_mut() = Some(Rc::new(Geo { host: Rc::downgrade(&host), render: self.render.clone() }));
        self.host = host;
        self.loader = loader::Loader::new(self.config.fetcher.clone());
        self.scripts.clear();
        self.replay = None;
        self.blocked_on = None;
        self.sheet_pos.clear();
        self.phase = Phase::Parsing;
        self.seen = HashSet::new();
        self.img_src = HashMap::new();
        self.seen_version = None;
        self.ready_now.clear();
        self.pending_nav = None;
        self.refresh = resp.header("refresh").and_then(parse_refresh);
        self.refresh_due = None;
        self.focus_value = None;
        self.warned.clear();
        self.last_frame = 0.0;
        self.last_layout = None;
        self.status = resp.status;
        self.serial += 1;
        self.rt = None;
        self.rt = self.make_runtime(deadline);
        self.start_parse();
    }

    /// Finds every resource in the parsed tree (as a preload scanner would) and sets up the replay
    /// that lets blocking scripts see only what precedes them.
    fn start_parse(&mut self) {
        let host = self.host.clone();
        let replay = {
            let doc = host.doc.borrow();
            let base = urls::base_url(&doc, &self.url());
            for (pos, n) in doc.walk(Document::ROOT).into_iter().enumerate() { self.discover_node(&doc, n, Some(pos), &base) }
            self.seen_version = Some(doc.version());
            if self.refresh.is_none() {
                self.refresh = doc.walk(Document::ROOT).into_iter()
                    .find(|&n| doc.tag(n) == "meta" && doc.attr(n, "http-equiv").is_some_and(|h| h.trim().eq_ignore_ascii_case("refresh")))
                    .and_then(|n| doc.attr(n, "content").and_then(parse_refresh));
            }
            if !self.scripts.iter().any(|s| s.mode == Mode::Blocking) { return }
            Replay::new(&doc)
        };
        if !replay.affordable() {
            self.console("warning", "anvil: document too deep to replay parsing; blocking scripts see the whole tree");
            return;
        }
        replay.detach_all(&mut host.doc.borrow_mut());
        self.seen_version = None;
        self.replay = Some(replay);
    }
}

#[cfg(test)]
mod tests {
    use super::{download_name, parse_refresh};
    use anvil_types::Response;
    fn resp(url: &str, headers: &[(&str, &str)]) -> Response {
        Response { url: url.into(), status: 200, headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: vec![] }
    }
    #[test] fn downloads_are_recognised_and_named_safely() {
        assert_eq!(download_name(&resp("http://a/x/report.txt", &[("Content-Disposition", "attachment; filename=\"anvil-report.txt\"")])), Some("anvil-report.txt".into()));
        assert_eq!(download_name(&resp("http://a/e.csv?tag=1", &[("content-disposition", "Attachment; filename=\"export-b.csv\"; filename*=UTF-8''r%C3%A9sum%C3%A9.csv")])), Some("résumé.csv".into()));
        assert_eq!(download_name(&resp("http://a/dir/file.bin", &[("content-type", "application/octet-stream")])), Some("file.bin".into()));
        assert_eq!(download_name(&resp("http://a/", &[("content-disposition", "attachment")])), Some("download".into()));
        // Paths, dots and reserved names can't escape the download folder.
        assert_eq!(download_name(&resp("http://a/", &[("content-disposition", "attachment; filename=\"../../etc/passwd\"")])), Some("_.._etc_passwd".into()));
        assert_eq!(download_name(&resp("http://a/", &[("content-disposition", "attachment; filename=\"..\\\\win.ini\"")])), Some("_win.ini".into()));
        assert_eq!(download_name(&resp("http://a/", &[("content-disposition", "attachment; filename=CON.txt")])), Some("download-CON.txt".into()));
        assert_eq!(download_name(&resp("http://a/", &[("content-disposition", "attachment; filename*=UTF-8''%2E%2E%2Fx%00y")])), Some("_x_y".into()));
        let long = format!("attachment; filename=\"{}.txt\"", "a".repeat(5000));
        let n = download_name(&resp("http://a/", &[("content-disposition", &long)])).unwrap();
        assert!(n.chars().count() <= 120 && n.ends_with(".txt"), "{n}");
        // Ordinary pages are not downloads.
        assert_eq!(download_name(&resp("http://a/", &[("content-type", "text/html")])), None);
        assert_eq!(download_name(&resp("http://a/", &[("content-disposition", "inline; filename=a.pdf")])), None);
    }
    #[test] fn refresh_content() {
        assert_eq!(parse_refresh("0; url=/next"), Some((0.0, "/next".into())));
        assert_eq!(parse_refresh("5;URL='a b.html'"), Some((5000.0, "a b.html".into())));
        assert_eq!(parse_refresh("3"), Some((3000.0, "".into())));
        assert_eq!(parse_refresh("x"), None);
        assert_eq!(parse_refresh("99999999999999999999; url=x"), None);
    }
}

#[cfg(test)]
mod session_tests {
    use crate::testkit::{html, FakeFetcher, Reply};
    use crate::{Page, PageConfig, SharedLocalStorage};
    use anvil_types::*;
    use std::sync::{Arc, Mutex};

    fn page(routes: Vec<(&str, Reply)>, f: Option<Arc<FakeFetcher>>) -> (Page, Arc<FakeFetcher>) {
        let f = f.unwrap_or_default();
        for (u, r) in routes { f.routes.lock().unwrap().insert(u.into(), r); }
        (Page::new(PageConfig { view: Viewport::default(), fetcher: f.clone(), scripts: true, images: true }).unwrap(), f)
    }
    fn s(v: &str) -> Value { Value::Str(v.into()) }

    #[test] fn attachments_become_downloads_and_the_page_stays() {
        let att = Reply::Page { status: 200, ct: "text/plain", body: "A,B\n".into(), headers: vec![("Content-Disposition".into(), "attachment; filename=\"../r.csv\"".into())] };
        let (mut p, _) = page(vec![("https://site.test/", html("<title>home</title>")), ("https://site.test/r", att)], None);
        p.goto("https://site.test/", WaitUntil::Load, 5_000).unwrap();
        p.eval("location.href = '/r'").unwrap();
        p.pump(500).unwrap();
        let d = p.take_downloads();
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].suggested_name.as_str(), d[0].body.as_slice(), d[0].url.as_str()), ("_r.csv", &b"A,B\n"[..], "https://site.test/r"));
        assert_eq!(p.url(), "https://site.test/");
        assert_eq!(p.title(), "home");
        assert!(p.take_downloads().is_empty());
    }

    #[test] fn back_and_forward_fire_popstate_or_load_again() {
        let script = "<script>window.pops=[];addEventListener('popstate',e=>pops.push(location.pathname+':'+JSON.stringify(e.state)));window.boot=Math.random()</script>";
        let (mut p, _) = page(vec![("https://site.test/a", html(script)), ("https://site.test/a/1", html(script)), ("https://site.test/b", html("b"))], None);
        p.goto("https://site.test/a", WaitUntil::Load, 5_000).unwrap();
        p.goto("https://site.test/a", WaitUntil::Load, 5_000).unwrap();
        assert_eq!(p.history().unwrap().1.len(), 1, "loading the same URL again replaces its entry");
        let boot = p.eval("boot").unwrap();
        p.eval("history.pushState({n:1}, '', '/a/1')").unwrap();
        p.pump(50).unwrap();
        let (cur, h) = p.history().unwrap();
        assert_eq!((cur, h.iter().map(|e| e.url.as_str()).collect::<Vec<_>>()), (1, vec!["https://site.test/a", "https://site.test/a/1"]));
        assert_eq!(p.go_history(0, 5_000).unwrap().map(|r| r.url), None);
        assert_eq!(p.url(), "https://site.test/a");
        assert_eq!(p.go_history(1, 5_000).unwrap().map(|r| r.url), None);
        assert_eq!(p.eval("pops.join(' ')").unwrap(), s("/a:null /a/1:{\"n\":1}"));
        assert_eq!(p.eval("boot").unwrap(), boot, "same document");
        // A new document, then Back into the old document's entry loads that URL again.
        p.goto("https://site.test/b", WaitUntil::Load, 5_000).unwrap();
        assert_eq!(p.history().unwrap(), (2, vec![
            HistoryEntry { url: "https://site.test/a".into(), title: String::new() },
            HistoryEntry { url: "https://site.test/a/1".into(), title: String::new() },
            HistoryEntry { url: "https://site.test/b".into(), title: String::new() }]));
        let r = p.go_history(1, 5_000).unwrap().expect("a new document");
        assert_eq!(r.url, "https://site.test/a/1");
        assert_eq!(p.history().unwrap().0, 1);
        // Scripts go back through the same history, on the loop's next turn.
        p.eval("history.back()").unwrap();
        p.pump(500).unwrap();
        assert_eq!(p.url(), "https://site.test/a");
        assert_eq!(p.history().unwrap().1.len(), 3, "moving through history keeps the entries ahead");
        assert!(p.go_history(9, 1_000).is_err());
    }

    #[test] fn dialogs_go_to_the_handler_and_scripts_wait_for_the_answer() {
        let (mut p, _) = page(vec![], None);
        p.set_content("", "https://x.test/").unwrap();
        assert_eq!(p.eval("confirm('sure?')").unwrap(), Value::Bool(false), "no handler: dismissed");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        p.set_dialog_handler(Some(Arc::new(move |d: &Dialog| {
            log.lock().unwrap().push(format!("{}:{}:{}", d.kind.as_str(), d.message, d.default_prompt));
            std::thread::sleep(std::time::Duration::from_millis(30));
            DialogAnswer { accept: true, text: Some("Project-Anvil".into()) }
        }))).unwrap();
        assert_eq!(p.eval("const v = prompt('Name?', 'default'); 'got ' + v").unwrap(), s("got Project-Anvil"));
        assert_eq!(p.eval("confirm('Proceed?')").unwrap(), Value::Bool(true));
        assert_eq!(p.eval("alert('hi'); 'after'").unwrap(), s("after"));
        // The handler follows the page to its next document.
        p.set_content("<p>2</p>", "https://x.test/2").unwrap();
        assert_eq!(p.eval("confirm('again?')").unwrap(), Value::Bool(true));
        assert_eq!(*seen.lock().unwrap(), vec!["prompt:Name?:default", "confirm:Proceed?:", "alert:hi:", "confirm:again?:"]);
        p.set_dialog_handler(None).unwrap();
        assert_eq!(p.eval("prompt('x')").unwrap(), Value::Null);
    }

    #[test] fn a_script_navigation_survives_short_pumps_and_a_slow_server() {
        use crate::testkit::delay;
        let (mut p, _) = page(vec![("https://site.test/", html("<title>a</title>")), ("https://site.test/next", delay(120, html("<title>next</title><script>window.t=Date.now()</script>")))], None);
        p.goto("https://site.test/", WaitUntil::Load, 5_000).unwrap();
        p.eval("location.href = '/next'").unwrap();
        // Drivers pump in short slices; the navigation must not inherit a 5 ms deadline.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while p.url() != "https://site.test/next" && std::time::Instant::now() < end { p.pump(5).unwrap(); }
        assert_eq!(p.url(), "https://site.test/next", "failed: {:?}", p.last_report().failed_requests);
        // The new document's scripts got a normal task limit, not one derived from the 5 ms slice.
        assert_eq!(p.eval("const s = Date.now(); while (Date.now() - s < 1200) {} 'ran'").unwrap(), s("ran"));
    }

    #[test] fn submitting_a_dialog_form_closes_the_dialog_with_the_button_value() {
        let (mut p, _) = page(vec![("https://site.test/", html("<dialog id=d><form method=dialog id=f><input id=i><button id=save value=saved>Save</button></form></dialog><p id=out></p><script>const d = document.getElementById('d'); d.addEventListener('close', () => document.getElementById('out').textContent = d.returnValue)</script>"))], None);
        p.goto("https://site.test/", WaitUntil::Load, 5_000).unwrap();
        p.eval("document.getElementById('d').showModal()").unwrap();
        assert_eq!(p.eval("document.getElementById('d').open").unwrap(), Value::Bool(true));
        let form = p.query("#f").unwrap()[0];
        p.submit(form).unwrap();
        p.pump(200).unwrap();
        assert_eq!(p.eval("document.getElementById('d').open").unwrap(), Value::Bool(false));
        assert_eq!(p.eval("document.getElementById('out').textContent").unwrap(), s("saved"));
        assert_eq!(p.url(), "https://site.test/", "a dialog form does not navigate");
        assert!(p.last_report().script_errors.is_empty(), "{:?}", p.last_report().script_errors);
    }

    #[test] fn local_storage_is_shared_within_a_context_only() {
        let routes = || vec![("https://site.test/", html("x")), ("https://other.test/", html("y"))];
        let shared = SharedLocalStorage::default();
        let (mut a, f) = page(routes(), None);
        a.set_shared_local_storage(shared.clone());
        a.goto("https://site.test/", WaitUntil::Load, 5_000).unwrap();
        a.eval("localStorage.setItem('k', 'alpha')").unwrap();
        a.goto("https://other.test/", WaitUntil::Load, 5_000).unwrap();
        let (mut b, _) = page(vec![], Some(f.clone()));
        b.set_shared_local_storage(shared);
        b.goto("https://site.test/", WaitUntil::Load, 5_000).unwrap();
        assert_eq!(b.eval("localStorage.getItem('k')").unwrap(), s("alpha"));
        assert_eq!(b.eval("sessionStorage.length").unwrap(), Value::Num(0.0));
        let (mut c, _) = page(vec![], Some(f));
        c.set_shared_local_storage(SharedLocalStorage::default());
        c.goto("https://site.test/", WaitUntil::Load, 5_000).unwrap();
        assert_eq!(c.eval("localStorage.getItem('k')").unwrap(), Value::Null, "another context's storage leaked");
    }
}
