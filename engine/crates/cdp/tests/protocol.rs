//! Protocol tests against a page with no JavaScript (ScriptedPage).
mod support;
#[path = "support/client.rs"]
mod client;

use anvil_cdp::{CdpConfig, CdpServer};
use anvil_types::*;
use client::*;
use serde_json::{json, Value as J};
use std::io::Write;
use std::sync::{Arc, Mutex};
use support::{scripted_factory, Log};

fn scripted() -> (Server, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    (start(scripted_factory(log.clone()), None), log)
}

#[test]
fn refuses_port_9222() {
    let e = CdpServer::bind(CdpConfig { port: 9222, token: None, ..Default::default() }, scripted_factory(Default::default())).err().expect("must refuse");
    assert!(e.message.contains("9222"));
    assert!(CdpServer::bind(CdpConfig { port: 0, token: Some(String::new()), ..Default::default() }, scripted_factory(Default::default())).is_err(), "empty token refused");
}

#[test]
fn discovery_endpoints() {
    let (srv, _) = scripted();
    let (st, body) = get(srv.port, "/json/version");
    assert_eq!(st, 200);
    let v: J = serde_json::from_str(&body).unwrap();
    assert_eq!(v["webSocketDebuggerUrl"], srv.ws.as_str());
    assert!(v["Browser"].as_str().unwrap().starts_with("Anvil/"));
    assert_eq!(get(srv.port, "/json/version/").0, 200, "Playwright asks with a trailing slash");
    assert_eq!(get(srv.port, "/json/new").0, 405, "GET /json/new must be refused, as in Chrome");
    let (st, body) = http(srv.port, &format!("PUT /json/new?about:blank HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", srv.port));
    assert_eq!(st, 200);
    let id = serde_json::from_str::<J>(&body).unwrap()["id"].as_str().unwrap().to_string();
    let list: J = serde_json::from_str(&get(srv.port, "/json/list").1).unwrap();
    assert!(list.as_array().unwrap().iter().any(|p| p["id"] == id.as_str() && p["webSocketDebuggerUrl"].as_str().unwrap().contains("/devtools/page/")));
    assert_eq!(get(srv.port, &format!("/json/close/{id}")).0, 200);
    let list: J = serde_json::from_str(&get(srv.port, "/json/list").1).unwrap();
    assert!(list.as_array().unwrap().is_empty());
    assert_eq!(get(srv.port, "/nope").0, 404);
}

#[test]
fn web_pages_cannot_reach_it() {
    let (srv, _) = scripted();
    let p = srv.port;
    let (st, _) = http(p, &format!("GET /json/version HTTP/1.1\r\nHost: evil.example:{p}\r\n\r\n"));
    assert_eq!(st, 403, "foreign Host (DNS rebinding) refused");
    let (st, _) = http(p, &format!("GET /json/version HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nOrigin: https://evil.example\r\n\r\n"));
    assert_eq!(st, 403, "browser Origin refused");
    let (st, _) = http(p, &format!("GET /json/list HTTP/1.1\r\nHost: localhost:{p}\r\nSec-Fetch-Site: cross-site\r\n\r\n"));
    assert_eq!(st, 403, "request made by a page refused");
    assert_eq!(http(p, "GET /json/version HTTP/1.1\r\n\r\n").0, 400, "missing Host refused");
    let e = connect(&srv.ws, &[("Origin", "https://evil.example")]).err().expect("WebSocket with Origin refused");
    assert!(matches!(e, tungstenite::Error::Http(ref r) if r.status() == 403), "{e:?}");
    assert!(connect(&srv.ws, &[]).is_ok());
}

#[test]
fn token_is_required_when_set() {
    let srv = start(scripted_factory(Default::default()), Some("tok-123"));
    let p = srv.port;
    assert_eq!(get(p, "/json/version").0, 401);
    assert_eq!(get(p, "/json/version?token=wrong").0, 401);
    assert_eq!(get(p, "/json/version?token=tok-123").0, 200);
    let (st, _) = http(p, &format!("GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nAuthorization: Bearer tok-123\r\n\r\n"));
    assert_eq!(st, 200);
    assert!(srv.ws.contains("token=tok-123"));
    let bare = srv.ws.split('?').next().unwrap().to_string();
    assert!(connect(&bare, &[]).is_err(), "WebSocket without token refused");
    assert!(connect(&bare, &[("Authorization", "Bearer tok-123")]).is_ok());
    assert!(connect(&srv.ws, &[]).is_ok());
}

#[test]
fn unknown_and_unsupported_methods_are_errors() {
    let (srv, _) = scripted();
    let (mut c, sid) = page_session(&srv);
    let r = c.call("Foo.bar", json!({}), None);
    assert_eq!(r["error"]["code"], -32601);
    let r = c.call("Page.navigate", json!({"url": "about:blank"}), None);
    assert!(r["error"]["message"].as_str().unwrap().contains("wasn't found"), "page methods need a session: {r}");
    assert_eq!(c.call("Nope.method", json!({}), Some(&sid))["error"]["code"], -32601);
    assert!(c.err("Page.printToPDF", json!({}), Some(&sid)).contains("does not support"));
    assert!(c.err("Emulation.setTouchEmulationEnabled", json!({"enabled": true}), Some(&sid)).contains("touch"));
    c.ok("Emulation.setTouchEmulationEnabled", json!({"enabled": false}), Some(&sid));
    assert!(c.err("Emulation.setEmulatedMedia", json!({"media": "print"}), Some(&sid)).contains("print"));
    c.ok("Emulation.setEmulatedMedia", json!({"media": "", "features": [{"name": "prefers-color-scheme", "value": "light"}]}), Some(&sid));
    // No JavaScript on this page: evaluation must fail loudly, never return an empty result.
    let m = c.err("Runtime.evaluate", json!({"expression": "1+1"}), Some(&sid));
    assert!(m.contains("no JavaScript"), "{m}");
    assert!(c.err("Page.captureScreenshot", json!({"format": "jpeg"}), Some(&sid)).contains("jpeg"));
    assert!(c.call("Page.enable", json!({}), Some("not-a-session"))["error"]["message"].as_str().unwrap().contains("Session"));
    assert!(c.err("Target.attachToTarget", json!({"targetId": "x", "flatten": false}), None).contains("flat"));
}

#[test]
fn playwright_style_attach_and_navigate() {
    let (srv, log) = scripted();
    let mut c = connect(&srv.ws, &[]).unwrap();
    let v = c.ok("Browser.getVersion", json!({}), None);
    assert!(v["userAgent"].as_str().unwrap().contains("Headless"), "Playwright treats Headless user agents as headless");
    c.ok("Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}), None);
    let r = c.call("Target.createTarget", json!({"url": "about:blank"}), None);
    let att = c.events.iter().find(|e| e["method"] == "Target.attachedToTarget").cloned().expect("attachedToTarget must come before the createTarget reply");
    let page_id = r["result"]["targetId"].as_str().unwrap();
    assert_eq!(att["params"]["targetInfo"]["targetId"], page_id);
    assert_eq!(att["params"]["targetInfo"]["type"], "page");
    assert!(att["params"]["targetInfo"]["browserContextId"].is_string());
    let sid = att["params"]["sessionId"].as_str().unwrap().to_string();
    c.take_events();
    c.ok("Page.enable", json!({}), Some(&sid));
    c.ok("Page.setLifecycleEventsEnabled", json!({"enabled": true}), Some(&sid));
    c.ok("Network.enable", json!({}), Some(&sid));
    let tree = c.ok("Page.getFrameTree", json!({}), Some(&sid));
    assert_eq!(tree["frameTree"]["frame"]["id"], page_id);
    assert_eq!(tree["frameTree"]["frame"]["url"], "about:blank");
    let r = c.ok("Page.navigate", json!({"url": "http://anvil.test/x.html"}), Some(&sid));
    let names: Vec<String> = c.take_events().iter().filter(|e| e["sessionId"] == sid.as_str())
        .map(|e| if e["method"] == "Page.lifecycleEvent" { format!("lifecycle:{}", e["params"]["name"].as_str().unwrap()) } else { e["method"].as_str().unwrap().to_string() }).collect();
    let pos = |n: &str| names.iter().position(|x| x == n).unwrap_or_else(|| panic!("missing {n} in {names:?}"));
    assert!(pos("Network.requestWillBeSent") < pos("Page.frameNavigated"));
    assert!(pos("lifecycle:init") < pos("Page.frameNavigated"));
    assert!(pos("Page.frameNavigated") < pos("lifecycle:DOMContentLoaded"));
    assert!(pos("lifecycle:DOMContentLoaded") < pos("lifecycle:load"));
    assert!(pos("lifecycle:load") < pos("Page.frameStoppedLoading"));
    assert!(r["loaderId"].is_string() && r.get("errorText").is_none(), "{r}");
    assert!(log.lock().unwrap().calls.contains(&"goto http://anvil.test/x.html".to_string()));
    let r = c.ok("Page.navigate", json!({"url": "http://unreachable.test/"}), Some(&sid));
    assert!(r["errorText"].as_str().unwrap().starts_with("net::ERR_NAME_NOT_RESOLVED"), "{r}");
    c.ok("Target.closeTarget", json!({"targetId": page_id}), None);
    let d = c.event("Target.detachedFromTarget");
    assert_eq!(d["params"]["sessionId"], sid.as_str());
    assert!(c.call("Page.enable", json!({}), Some(&sid))["error"].is_object(), "closed session must error");
}

#[test]
fn puppeteer_style_tab_targets() {
    let (srv, _) = scripted();
    let mut c = connect(&srv.ws, &[]).unwrap();
    c.ok("Target.setDiscoverTargets", json!({"discover": true, "filter": [{}]}), None);
    c.ok("Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{"type": "page", "exclude": true}, {}]}), None);
    let ctx = c.ok("Target.createBrowserContext", json!({"disposeOnDetach": true}), None)["browserContextId"].as_str().unwrap().to_string();
    let ids = c.ok("Target.getBrowserContexts", json!({}), None);
    assert!(ids["browserContextIds"].as_array().unwrap().iter().any(|x| x == ctx.as_str()));
    let page_id = c.ok("Target.createTarget", json!({"url": "about:blank", "browserContextId": ctx}), None)["targetId"].as_str().unwrap().to_string();
    let created: Vec<J> = c.events.iter().filter(|e| e["method"] == "Target.targetCreated" && e["params"]["targetInfo"]["type"] != "browser").cloned().collect();
    assert_eq!(created.len(), 2, "tab and page announced: {created:?}");
    let atts: Vec<J> = c.events.iter().filter(|e| e["method"] == "Target.attachedToTarget").cloned().collect();
    assert_eq!(atts.len(), 1, "only the tab auto-attaches with this filter");
    assert_eq!(atts[0]["params"]["targetInfo"]["type"], "tab");
    let tab_sid = atts[0]["params"]["sessionId"].as_str().unwrap().to_string();
    c.take_events();
    c.ok("Runtime.runIfWaitingForDebugger", json!({}), Some(&tab_sid));
    c.ok("Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{}]}), Some(&tab_sid));
    let a = c.events.iter().find(|e| e["method"] == "Target.attachedToTarget").cloned().expect("page attaches through the tab");
    assert_eq!(a["sessionId"], tab_sid.as_str(), "event goes out on the tab session");
    assert_eq!(a["params"]["targetInfo"]["targetId"], page_id.as_str());
    let page_sid = a["params"]["sessionId"].as_str().unwrap().to_string();
    c.ok("Page.enable", json!({}), Some(&page_sid));
    assert_eq!(c.call("Page.enable", json!({}), Some(&tab_sid))["error"]["code"], -32601, "a tab session has no Page domain");
    c.ok("Target.disposeBrowserContext", json!({"browserContextId": ctx}), None);
    c.event("Target.targetDestroyed");
    let t = c.ok("Target.getTargets", json!({}), None);
    assert!(t["targetInfos"].as_array().unwrap().iter().all(|i| i["targetId"] != page_id.as_str()));
}

#[test]
fn disconnect_disposes_its_contexts() {
    let (srv, _) = scripted();
    let mut c = connect(&srv.ws, &[]).unwrap();
    let ctx = c.ok("Target.createBrowserContext", json!({"disposeOnDetach": true}), None)["browserContextId"].as_str().unwrap().to_string();
    c.ok("Target.createTarget", json!({"url": "about:blank", "browserContextId": ctx}), None);
    let keep = c.ok("Target.createTarget", json!({"url": "about:blank"}), None)["targetId"].as_str().unwrap().to_string();
    drop(c);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let list: J = serde_json::from_str(&get(srv.port, "/json/list").1).unwrap();
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec![keep.as_str()], "only the default-context page survives");
}

#[test]
fn input_maps_to_page_actions() {
    let (srv, log) = scripted();
    let (mut c, sid) = page_session(&srv);
    let m = |t: &str, b: &str| json!({"type": t, "x": 10.5, "y": 20, "button": b, "clickCount": 1});
    c.ok("Input.dispatchMouseEvent", m("mouseMoved", "none"), Some(&sid));
    c.ok("Input.dispatchMouseEvent", m("mousePressed", "left"), Some(&sid));
    c.ok("Input.dispatchMouseEvent", m("mouseReleased", "left"), Some(&sid));
    assert!(c.err("Input.dispatchMouseEvent", m("mousePressed", "right"), Some(&sid)).contains("right"));
    c.ok("Input.dispatchKeyEvent", json!({"type": "keyDown", "key": "a", "text": "a"}), Some(&sid));
    c.ok("Input.dispatchKeyEvent", json!({"type": "keyUp", "key": "a"}), Some(&sid));
    c.ok("Input.dispatchKeyEvent", json!({"type": "keyDown", "key": "Enter", "text": "\r"}), Some(&sid));
    c.ok("Input.dispatchKeyEvent", json!({"type": "rawKeyDown", "key": "a", "modifiers": 2}), Some(&sid));
    c.ok("Input.insertText", json!({"text": "héllo"}), Some(&sid));
    c.ok("Emulation.setDeviceMetricsOverride", json!({"width": 800, "height": 600, "deviceScaleFactor": 2, "mobile": false}), Some(&sid));
    let calls = log.lock().unwrap().calls.clone();
    assert_eq!(calls, vec!["click 10.5 20", "type a", "press Enter", "press Control+a", "type héllo", "viewport 800 600 2"], "{calls:?}");
}

#[test]
fn page_socket_talks_without_session_ids() {
    let (srv, log) = scripted();
    let (st, body) = http(srv.port, &format!("PUT /json/new HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", srv.port));
    assert_eq!(st, 200);
    let ws = serde_json::from_str::<J>(&body).unwrap()["webSocketDebuggerUrl"].as_str().unwrap().to_string();
    let mut c = connect(&ws, &[]).unwrap();
    let r = c.call("Page.navigate", json!({"url": "http://anvil.test/a"}), None);
    assert!(r.get("sessionId").is_none() && r["result"]["frameId"].is_string(), "{r}");
    assert!(log.lock().unwrap().calls.contains(&"goto http://anvil.test/a".to_string()));
    assert!(connect(&format!("ws://127.0.0.1:{}/devtools/page/NOPE", srv.port), &[]).map(|mut c| c.read().is_none()).unwrap_or(true));
}

#[test]
fn hostile_input_does_not_break_the_server() {
    let (srv, _) = scripted();
    let mut c = connect(&srv.ws, &[]).unwrap();
    c.send_raw(&"[".repeat(200_000));
    assert_eq!(c.read().unwrap()["error"]["code"], -32700);
    c.send_raw("{\"id\": 1.5, \"method\": \"Browser.getVersion\"}");
    assert_eq!(c.read().unwrap()["error"]["code"], -32600);
    c.send_raw("{\"id\": 7, \"method\": \"Browser.getVersion\", \"params\": 3}");
    assert_eq!(c.read().unwrap()["error"]["code"], -32602);
    c.send_raw(&format!("{{\"id\": 9, \"method\": \"Target.createTarget\", \"params\": {{\"url\": \"{}\"}}}}", "a".repeat(1 << 20)));
    assert!(c.read().is_some());
    assert!(c.ok("Browser.getVersion", json!({}), None)["product"].is_string(), "still serving after bad input");
    // A message over the 64 MiB cap closes that connection only.
    let mut big = connect(&srv.ws, &[]).unwrap();
    let blob = "x".repeat(65 << 20);
    let _ = big.ws_send_raw_ignore(&blob);
    assert!(big.read().is_none());
    drop(blob);
    // Cut-off and garbage HTTP heads.
    let mut s = std::net::TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    s.write_all(b"GET /json/vers").unwrap();
    drop(s);
    assert_eq!(http(srv.port, "\u{1}\u{2} garbage\r\n\r\n").0, 400);
    assert_eq!(http(srv.port, &format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "y".repeat(40_000))).0, 431);
    assert_eq!(get(srv.port, "/json/version").0, 200);
}

#[test]
fn factory_failure_is_reported() {
    let f: PageFactory = Arc::new(|| Err(Error::new(ErrorKind::Memory, "no room")));
    let srv = start(f, None);
    let mut c = connect(&srv.ws, &[]).unwrap();
    let m = c.err("Target.createTarget", json!({"url": "about:blank"}), None);
    assert!(m.contains("no room"), "{m}");
}

struct Panicky;
impl PageApi for Panicky {
    fn goto(&mut self, _u: &str, _w: WaitUntil, _t: u64) -> Result<LoadReport> { panic!("engine bug") }
    fn set_content(&mut self, _h: &str, _b: &str) -> Result<LoadReport> { Ok(Default::default()) }
    fn url(&self) -> String { "about:blank".into() }
    fn title(&self) -> String { String::new() }
    fn html(&self) -> String { String::new() }
    fn eval(&mut self, _s: &str) -> Result<Value> { Err(Error::new(ErrorKind::Unsupported, "none")) }
    fn pump(&mut self, _m: u64) -> Result<bool> { Ok(false) }
    fn query(&self, _s: &str) -> Result<Vec<NodeId>> { Ok(vec![]) }
    fn bounds(&mut self, _n: NodeId) -> Result<Option<Rect>> { Ok(None) }
    fn click(&mut self, _p: Point) -> Result<()> { Ok(()) }
    fn type_text(&mut self, _t: &str) -> Result<()> { Ok(()) }
    fn press(&mut self, _k: &str) -> Result<()> { Ok(()) }
    fn scroll_to(&mut self, _p: Point) -> Result<()> { Ok(()) }
    fn set_viewport(&mut self, _v: Viewport) -> Result<()> { Ok(()) }
    fn screenshot_png(&mut self, _f: bool) -> Result<Vec<u8>> { Ok(vec![]) }
}

#[test]
fn page_panic_is_reported_as_a_crash() {
    let srv = start(Arc::new(|| Ok(Box::new(Panicky) as Box<dyn PageApi>)), None);
    let (mut c, sid) = page_session(&srv);
    c.ok("Inspector.enable", json!({}), Some(&sid));
    let id = 999;
    c.send_raw(&json!({"id": id, "method": "Page.navigate", "params": {"url": "http://anvil.test/"}, "sessionId": sid}).to_string());
    let crash = c.event("Inspector.targetCrashed");
    assert_eq!(crash["sessionId"], sid.as_str());
    c.event("Target.detachedFromTarget");
    assert!(c.ok("Browser.getVersion", json!({}), None)["product"].is_string(), "server survives a page panic");
}

trait RawSend { fn ws_send_raw_ignore(&mut self, s: &str) -> std::result::Result<(), ()>; }
impl RawSend for Client {
    fn ws_send_raw_ignore(&mut self, s: &str) -> std::result::Result<(), ()> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.send_raw(s))).map_err(|_| ())
    }
}
