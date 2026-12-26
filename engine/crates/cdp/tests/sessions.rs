//! Browser contexts, cookies, dialogs, downloads and history over the protocol, with fake pages.
#[path = "support/client.rs"]
mod client;

use anvil_cdp::{CdpConfig, CdpServer};
use anvil_types::*;
use client::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// A jar per context. `goto` to a URL with `login=<name>` sets an HttpOnly session cookie.
#[derive(Default)]
struct Jar(Mutex<Vec<BrowserCookie>>);
struct FakeContext { jar: Arc<Jar>, answers: Arc<Mutex<Vec<String>>> }
impl BrowserContext for FakeContext {
    fn new_page(&self) -> Result<Box<dyn PageApi>> {
        Ok(Box::new(FakePage { jar: self.jar.clone(), answers: self.answers.clone(), dialogs: None, downloads: vec![],
            hist: vec!["about:blank".into()], at: 0, popstates: 0 }))
    }
    fn cookies(&self) -> Result<Vec<BrowserCookie>> { Ok(self.jar.0.lock().unwrap().clone()) }
    fn set_cookies(&self, all: Vec<BrowserCookie>) -> Result<()> { *self.jar.0.lock().unwrap() = all; Ok(()) }
}

struct FakePage { jar: Arc<Jar>, answers: Arc<Mutex<Vec<String>>>, dialogs: Option<DialogHandler>, downloads: Vec<Download>, hist: Vec<String>, at: usize, popstates: u32 }
impl PageApi for FakePage {
    fn goto(&mut self, url: &str, _w: WaitUntil, _t: u64) -> Result<LoadReport> {
        if let Some(name) = url.split("login=").nth(1) {
            self.jar.0.lock().unwrap().push(BrowserCookie { name: "sid".into(), value: name.into(), domain: "127.0.0.1".into(), path: "/".into(), http_only: true, same_site: "Lax".into(), ..Default::default() });
        }
        if url.ends_with(".csv") {
            self.downloads.push(Download { url: url.into(), suggested_name: safe_file_name("../export.csv"), mime: "text/csv".into(), body: Arc::new(b"a,b\n1,2\n".to_vec()) });
            return Ok(LoadReport { url: self.url(), status: 200, settled: true, ..Default::default() });
        }
        self.hist.truncate(self.at + 1);
        self.hist.push(url.into());
        self.at = self.hist.len() - 1;
        Ok(LoadReport { url: url.into(), status: 200, settled: true, ..Default::default() })
    }
    fn set_content(&mut self, _h: &str, base: &str) -> Result<LoadReport> { Ok(LoadReport { url: base.into(), settled: true, ..Default::default() }) }
    fn url(&self) -> String { self.hist[self.at].clone() }
    fn title(&self) -> String { String::new() }
    fn html(&self) -> String { String::new() }
    fn eval(&mut self, _s: &str) -> Result<Value> { Err(Error::new(ErrorKind::Unsupported, "no JavaScript")) }
    fn pump(&mut self, _m: u64) -> Result<bool> { Ok(false) }
    fn query(&self, _s: &str) -> Result<Vec<NodeId>> { Ok(vec![]) }
    fn bounds(&mut self, _n: NodeId) -> Result<Option<Rect>> { Ok(None) }
    /// A click opens a prompt and waits for the answer, as `prompt()` in a click handler does.
    fn click(&mut self, _at: Point) -> Result<()> {
        let d = Dialog { kind: DialogKind::Prompt, message: "Name?".into(), default_prompt: "def".into(), url: self.url() };
        let a = match &self.dialogs { Some(h) => h(&d), None => DialogAnswer::default() };
        self.answers.lock().unwrap().push(format!("{}:{}", a.accept, a.text.unwrap_or_default()));
        Ok(())
    }
    fn type_text(&mut self, _t: &str) -> Result<()> { Ok(()) }
    fn press(&mut self, _k: &str) -> Result<()> { Ok(()) }
    fn scroll_to(&mut self, _at: Point) -> Result<()> { Ok(()) }
    fn set_viewport(&mut self, _v: Viewport) -> Result<()> { Ok(()) }
    fn screenshot_png(&mut self, _f: bool) -> Result<Vec<u8>> { Err(Error::new(ErrorKind::Unsupported, "no pixels")) }
    fn set_dialog_handler(&mut self, h: Option<DialogHandler>) -> Result<()> { self.dialogs = h; Ok(()) }
    fn take_downloads(&mut self) -> Vec<Download> { std::mem::take(&mut self.downloads) }
    fn history(&self) -> Result<(usize, Vec<HistoryEntry>)> {
        Ok((self.at, self.hist.iter().map(|u| HistoryEntry { url: u.clone(), title: String::new() }).collect()))
    }
    fn go_history(&mut self, index: usize, _t: u64) -> Result<Option<LoadReport>> {
        if index >= self.hist.len() { return Err(Error::new(ErrorKind::NotFound, "no entry")); }
        self.at = index;
        self.popstates += 1;
        // Entries under /spa/ belong to one document; the rest load again.
        if self.hist[index].contains("/spa") { Ok(None) } else { Ok(Some(LoadReport { url: self.url(), status: 200, settled: true, ..Default::default() })) }
    }
}

fn start_contexts() -> (Server, Arc<Mutex<Vec<String>>>) {
    let answers = Arc::new(Mutex::new(Vec::new()));
    let a2 = answers.clone();
    let f: ContextFactory = Arc::new(move || Ok(Arc::new(FakeContext { jar: Arc::new(Jar::default()), answers: a2.clone() }) as Arc<dyn BrowserContext>));
    let s = CdpServer::bind_contexts(CdpConfig { port: 0, token: None, download_root: Some(std::env::temp_dir()) }, f).expect("bind");
    let port = s.local_addr().port();
    let ws = s.browser_ws_url();
    let srv = Server::from_parts(port, ws, s.stop_handle());
    std::thread::spawn(move || s.run());
    (srv, answers)
}

fn new_page(c: &mut Client, ctx: Option<&str>) -> (String, String) {
    let mut p = json!({"url": "about:blank"});
    if let Some(ctx) = ctx { p["browserContextId"] = json!(ctx); }
    let id = c.ok("Target.createTarget", p, None)["targetId"].as_str().unwrap().to_string();
    let sid = c.ok("Target.attachToTarget", json!({"targetId": id, "flatten": true}), None)["sessionId"].as_str().unwrap().to_string();
    (id, sid)
}

#[test]
fn contexts_keep_cookies_apart_and_show_httponly_only_to_the_driver() {
    let (srv, _) = start_contexts();
    let mut c = connect(&srv.ws, &[]).unwrap();
    let a = c.ok("Target.createBrowserContext", json!({}), None)["browserContextId"].as_str().unwrap().to_string();
    let b = c.ok("Target.createBrowserContext", json!({}), None)["browserContextId"].as_str().unwrap().to_string();
    let (_, sa) = new_page(&mut c, Some(&a));
    let (_, sb) = new_page(&mut c, Some(&b));
    c.ok("Page.navigate", json!({"url": "http://127.0.0.1/x?login=alice"}), Some(&sa));
    c.ok("Page.navigate", json!({"url": "http://127.0.0.1/x?login=bob"}), Some(&sb));

    let ca = c.ok("Storage.getCookies", json!({"browserContextId": a}), None)["cookies"].clone();
    let cb = c.ok("Storage.getCookies", json!({"browserContextId": b}), None)["cookies"].clone();
    assert_eq!(ca.as_array().unwrap().len(), 1, "{ca}");
    assert_eq!(ca[0]["value"], "alice");
    assert_eq!(ca[0]["httpOnly"], true);
    assert_eq!(ca[0]["session"], true);
    assert_eq!(cb[0]["value"], "bob");
    // The default context saw neither login.
    assert_eq!(c.ok("Storage.getCookies", json!({}), None)["cookies"], json!([]));
    // A page session sees its own context's cookies for its URL.
    let pc = c.ok("Network.getCookies", json!({}), Some(&sb))["cookies"].clone();
    assert_eq!(pc.as_array().unwrap().len(), 1);
    assert_eq!(pc[0]["value"], "bob");

    // Setting and clearing touch one context only.
    c.ok("Storage.setCookies", json!({"browserContextId": a, "cookies": [{"name": "t", "value": "1", "url": "http://127.0.0.1/"}]}), None);
    assert_eq!(c.ok("Storage.getCookies", json!({"browserContextId": a}), None)["cookies"].as_array().unwrap().len(), 2);
    c.ok("Storage.clearCookies", json!({"browserContextId": a}), None);
    assert_eq!(c.ok("Storage.getCookies", json!({"browserContextId": a}), None)["cookies"], json!([]));
    assert_eq!(c.ok("Storage.getCookies", json!({"browserContextId": b}), None)["cookies"][0]["value"], "bob");
    assert!(c.err("Storage.getCookies", json!({"browserContextId": "nope"}), None).contains("browser context"));
    // A disposed context's jar is gone with it.
    c.ok("Target.disposeBrowserContext", json!({"browserContextId": b}), None);
    assert!(c.err("Storage.getCookies", json!({"browserContextId": b}), None).contains("browser context"));
}

#[test]
fn a_dialog_waits_for_the_client_answer() {
    let (srv, answers) = start_contexts();
    let mut c = connect(&srv.ws, &[]).unwrap();
    let (_, s) = new_page(&mut c, None);
    // No Page domain enabled: nobody to ask, so it is dismissed at once.
    c.ok("Input.dispatchMouseEvent", json!({"type": "mousePressed", "x": 1, "y": 1, "button": "left", "clickCount": 1}), Some(&s));
    c.ok("Input.dispatchMouseEvent", json!({"type": "mouseReleased", "x": 1, "y": 1, "button": "left", "clickCount": 1}), Some(&s));
    assert_eq!(answers.lock().unwrap().last().cloned(), Some("false:".into()));
    assert!(c.err("Page.handleJavaScriptDialog", json!({"accept": true}), Some(&s)).contains("No dialog"));

    c.ok("Page.enable", json!({}), Some(&s));
    // Send the click without waiting: its reply comes only after the dialog is answered.
    c.send_raw(&json!({"id": 9001, "method": "Input.dispatchMouseEvent", "sessionId": s, "params": {"type": "mousePressed", "x": 1, "y": 1, "button": "left", "clickCount": 1}}).to_string());
    c.send_raw(&json!({"id": 9002, "method": "Input.dispatchMouseEvent", "sessionId": s, "params": {"type": "mouseReleased", "x": 1, "y": 1, "button": "left", "clickCount": 1}}).to_string());
    let open = c.event("Page.javascriptDialogOpening");
    assert_eq!(open["params"]["type"], "prompt");
    assert_eq!(open["params"]["message"], "Name?");
    assert_eq!(open["params"]["defaultPrompt"], "def");
    c.ok("Page.handleJavaScriptDialog", json!({"accept": true, "promptText": "Project-Anvil"}), Some(&s));
    let closed = c.event("Page.javascriptDialogClosed");
    assert_eq!(closed["params"]["result"], true);
    assert_eq!(closed["params"]["userInput"], "Project-Anvil");
    assert_eq!(answers.lock().unwrap().last().cloned(), Some("true:Project-Anvil".into()));
}

#[test]
fn downloads_land_only_in_the_named_folder() {
    let (srv, _) = start_contexts();
    let mut c = connect(&srv.ws, &[]).unwrap();
    let ctx = c.ok("Target.createBrowserContext", json!({}), None)["browserContextId"].as_str().unwrap().to_string();
    let dir = std::env::temp_dir().join(format!("anvil-cdp-dl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(c.err("Browser.setDownloadBehavior", json!({"behavior": "allow", "downloadPath": "relative/dir"}), None).contains("absolute"));
    assert!(c.err("Browser.setDownloadBehavior", json!({"behavior": "allow"}), None).contains("downloadPath"));
    // Outside the open folder: accepted, because Playwright asks while it connects and an error would end
    // that, but the default context (used below) saves nothing.
    let outside = std::env::current_dir().unwrap().join(format!("outside-{}", std::process::id()));
    std::fs::create_dir(&outside).unwrap();
    c.ok("Browser.setDownloadBehavior", json!({"behavior": "allow", "downloadPath": outside.to_str().unwrap(), "eventsEnabled": true}), None);
    c.ok("Browser.setDownloadBehavior", json!({"behavior": "allowAndName", "browserContextId": ctx, "downloadPath": dir.to_str().unwrap(), "eventsEnabled": true}), None);
    let (id, s) = new_page(&mut c, Some(&ctx));
    c.ok("Page.navigate", json!({"url": "http://127.0.0.1/export.csv"}), Some(&s));
    let begin = c.event("Browser.downloadWillBegin");
    assert_eq!(begin["params"]["frameId"], id.as_str());
    assert_eq!(begin["params"]["suggestedFilename"], "_export.csv");
    let guid = begin["params"]["guid"].as_str().unwrap().to_string();
    let done = c.event("Browser.downloadProgress");
    assert_eq!(done["params"]["state"], "completed");
    assert_eq!(done["params"]["totalBytes"], 8);
    assert_eq!(std::fs::read(dir.join(&guid)).unwrap(), b"a,b\n1,2\n");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing else written");

    // The default context still denies: no file, no event.
    let (_, s2) = new_page(&mut c, None);
    c.ok("Page.navigate", json!({"url": "http://127.0.0.1/other.csv"}), Some(&s2));
    c.ok("Target.getTargets", json!({}), None);
    assert!(!c.take_events().iter().any(|e| e["method"] == "Browser.downloadWillBegin"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "a file landed outside the open folder");
    std::fs::remove_dir(&outside).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn back_and_forward_use_the_page_history() {
    let (srv, _) = start_contexts();
    let mut c = connect(&srv.ws, &[]).unwrap();
    let (_, s) = new_page(&mut c, None);
    c.ok("Page.enable", json!({}), Some(&s));
    c.ok("Page.navigate", json!({"url": "http://127.0.0.1/a"}), Some(&s));
    c.ok("Page.navigate", json!({"url": "http://127.0.0.1/spa/b"}), Some(&s));
    let h = c.ok("Page.getNavigationHistory", json!({}), Some(&s));
    assert_eq!(h["currentIndex"], 2);
    assert_eq!(h["entries"].as_array().unwrap().len(), 3);
    assert_eq!(h["entries"][1]["url"], "http://127.0.0.1/a");
    c.take_events();
    // Back to /a loads a document again.
    c.ok("Page.navigateToHistoryEntry", json!({"entryId": 1}), Some(&s));
    let nav = c.event("Page.frameNavigated");
    assert_eq!(nav["params"]["frame"]["url"], "http://127.0.0.1/a");
    assert_eq!(c.ok("Page.getNavigationHistory", json!({}), Some(&s))["currentIndex"], 1);
    assert!(c.err("Page.navigateToHistoryEntry", json!({"entryId": 7}), Some(&s)).contains("No entry"));
}
