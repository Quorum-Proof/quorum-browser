//! Runtime, DOM, Page and screenshot tests against the Node + jsdom fake page.
mod support;
#[path = "support/client.rs"]
mod client;

use client::*;
use serde_json::{json, Value as J};

fn node_page() -> (Server, Client, String) {
    assert!(support::node_available(), "these tests need node and jsdom; set ANVIL_NODE_MODULES to a node_modules with jsdom");
    let srv = start(support::node_factory(), None);
    let (mut c, sid) = page_session(&srv);
    c.ok("Page.enable", json!({}), Some(&sid));
    c.ok("Page.setLifecycleEventsEnabled", json!({"enabled": true}), Some(&sid));
    c.ok("Runtime.enable", json!({}), Some(&sid));
    (srv, c, sid)
}

fn goto(c: &mut Client, sid: &str, url: &str) {
    let r = c.ok("Page.navigate", json!({"url": url}), Some(sid));
    assert!(r.get("errorText").is_none(), "{r}");
}

fn main_ctx(c: &mut Client) -> i64 {
    loop {
        let e = c.event("Runtime.executionContextCreated");
        if e["params"]["context"]["auxData"]["isDefault"] == true { return e["params"]["context"]["id"].as_i64().unwrap(); }
    }
}

fn eval(c: &mut Client, sid: &str, expr: &str, extra: J) -> J {
    let mut p = json!({"expression": expr});
    for (k, v) in extra.as_object().unwrap() { p[k] = v.clone(); }
    c.ok("Runtime.evaluate", p, Some(sid))
}

#[test]
fn evaluate_and_remote_objects() {
    let (_s, mut c, sid) = node_page();
    goto(&mut c, &sid, "http://anvil.test/form.html");
    assert_eq!(eval(&mut c, &sid, "1+1", json!({}))["result"], json!({"type": "number", "value": 2, "description": "2"}));
    assert_eq!(eval(&mut c, &sid, "0/0", json!({}))["result"]["unserializableValue"], "NaN");
    assert_eq!(eval(&mut c, &sid, "({a: [1, 'x']})", json!({"returnByValue": true}))["result"]["value"], json!({"a": [1, "x"]}));
    let h = eval(&mut c, &sid, "({a: 1, b: {c: 2}})", json!({}))["result"].clone();
    assert_eq!(h["type"], "object");
    let oid = h["objectId"].as_str().unwrap().to_string();
    let props = c.ok("Runtime.getProperties", json!({"objectId": oid, "ownProperties": true}), Some(&sid));
    let names: Vec<&str> = props["result"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["a", "b"]);
    let r = c.ok("Runtime.callFunctionOn", json!({"functionDeclaration": "function(k, n) { return this[k] + n; }", "objectId": oid,
        "arguments": [{"value": "a"}, {"value": 41}], "returnByValue": true}), Some(&sid));
    assert_eq!(r["result"]["value"], 42);
    let ctx = c_ctx(&mut c, &sid);
    let r = c.ok("Runtime.callFunctionOn", json!({"functionDeclaration": "(o) => o.b.c", "executionContextId": ctx,
        "arguments": [{"objectId": oid}], "returnByValue": true}), Some(&sid));
    assert_eq!(r["result"]["value"], 2);
    let r = eval(&mut c, &sid, "new Promise(r => setTimeout(() => r('late'), 50))", json!({"awaitPromise": true}));
    assert_eq!(r["result"]["value"], "late");
    let r = eval(&mut c, &sid, "Promise.reject(new TypeError('nope'))", json!({"awaitPromise": true}));
    assert!(r["exceptionDetails"]["exception"]["description"].as_str().unwrap().contains("TypeError: nope"), "{r}");
    let r = eval(&mut c, &sid, "throw new Error('boom')", json!({}));
    assert!(r["exceptionDetails"]["exception"]["description"].as_str().unwrap().starts_with("Error: boom"), "{r}");
    assert_eq!(r["exceptionDetails"]["text"], "Uncaught");
    let r = eval(&mut c, &sid, "document.querySelector('#go')", json!({}));
    assert_eq!(r["result"]["subtype"], "node");
    assert_eq!(r["result"]["description"], "button#go");
    c.ok("Runtime.releaseObject", json!({"objectId": oid}), Some(&sid));
    let m = c.err("Runtime.getProperties", json!({"objectId": oid}), Some(&sid));
    assert!(m.contains("Could not find object"), "{m}");
    assert!(c.err("Runtime.evaluate", json!({"expression": "1", "contextId": 987654}), Some(&sid)).contains("Cannot find context"));
    assert!(c.err("Runtime.callFunctionOn", json!({"functionDeclaration": "() => 1"}), Some(&sid)).contains("executionContextId"));
}

fn c_ctx(c: &mut Client, sid: &str) -> i64 {
    let r = c.ok("Runtime.evaluate", json!({"expression": "1"}), Some(sid));
    let _ = r;
    // The main context is the one announced as default after the last navigation.
    let created: Vec<J> = c.events.iter().filter(|e| e["method"] == "Runtime.executionContextCreated" && e["params"]["context"]["auxData"]["isDefault"] == true).cloned().collect();
    created.last().map(|e| e["params"]["context"]["id"].as_i64().unwrap()).unwrap_or_else(|| main_ctx(c))
}

#[test]
fn console_bindings_and_errors_arrive_as_events() {
    let (_s, mut c, sid) = node_page();
    goto(&mut c, &sid, "http://anvil.test/form.html");
    let load_log = c.event("Runtime.consoleAPICalled");
    assert_eq!(load_log["params"]["args"][0]["value"], "form loaded 42", "console during load comes from the LoadReport");
    c.ok("Runtime.addBinding", json!({"name": "tellServer"}), Some(&sid));
    eval(&mut c, &sid, "tellServer('ping'); console.warn('careful', {n: 1}); setTimeout(() => { throw new Error('async fail') }, 0)", json!({}));
    let b = c.event("Runtime.bindingCalled");
    assert_eq!(b["params"]["name"], "tellServer");
    assert_eq!(b["params"]["payload"], "ping");
    let w = c.event("Runtime.consoleAPICalled");
    assert_eq!(w["params"]["type"], "warning");
    assert_eq!(w["params"]["args"][0]["value"], "careful");
    assert!(w["params"]["args"][1]["objectId"].is_string());
    let e = c.event("Runtime.exceptionThrown");
    assert!(e["params"]["exceptionDetails"]["exception"]["description"].as_str().unwrap().contains("async fail"), "{e}");
    // Bindings survive navigation.
    goto(&mut c, &sid, "http://anvil.test/second.html");
    eval(&mut c, &sid, "tellServer('again')", json!({}));
    assert_eq!(c.event("Runtime.bindingCalled")["params"]["payload"], "again");
}

#[test]
fn navigation_replaces_contexts_and_fails_pending_awaits() {
    let (_s, mut c, sid) = node_page();
    goto(&mut c, &sid, "http://anvil.test/form.html");
    let old = c_ctx(&mut c, &sid);
    let frame = c.ok("Page.getFrameTree", json!({}), Some(&sid))["frameTree"]["frame"]["id"].clone();
    let world = c.ok("Page.createIsolatedWorld", json!({"frameId": frame, "worldName": "util"}), Some(&sid))["executionContextId"].as_i64().unwrap();
    assert_eq!(eval(&mut c, &sid, "document.title", json!({"contextId": world, "returnByValue": true}))["result"]["value"], "Anvil form");
    c.send_raw(&json!({"id": 5000, "method": "Runtime.evaluate", "params": {"expression": "new Promise(() => {})", "awaitPromise": true}, "sessionId": sid}).to_string());
    c.take_events();
    goto(&mut c, &sid, "http://anvil.test/second.html");
    let pending = c.events.iter().find(|e| e["id"] == 5000).cloned().expect("pending await answered");
    assert_eq!(pending["error"]["message"], "Execution context was destroyed.");
    assert!(c.events.iter().any(|e| e["method"] == "Runtime.executionContextsCleared"));
    let m = c.err("Runtime.evaluate", json!({"expression": "1", "contextId": old}), Some(&sid));
    assert!(m.contains("Cannot find context"));
    // A link click is a navigation the page starts itself.
    goto(&mut c, &sid, "http://anvil.test/form.html");
    c.take_events();
    let link = eval(&mut c, &sid, "document.querySelector('#next')", json!({}))["result"]["objectId"].clone();
    let q = c.ok("DOM.getContentQuads", json!({"objectId": link}), Some(&sid));
    let quad = q["quads"][0].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    let (x, y) = ((quad[0] + quad[2]) / 2.0, (quad[1] + quad[5]) / 2.0);
    for t in ["mousePressed", "mouseReleased"] {
        c.ok("Input.dispatchMouseEvent", json!({"type": t, "x": x, "y": y, "button": "left", "clickCount": 1}), Some(&sid));
    }
    let nav = c.event("Page.frameNavigated");
    assert_eq!(nav["params"]["frame"]["url"], "http://anvil.test/second.html");
}

#[test]
fn dom_round_trip() {
    let (_s, mut c, sid) = node_page();
    goto(&mut c, &sid, "http://anvil.test/form.html");
    let oid = eval(&mut c, &sid, "document.querySelector('#name')", json!({}))["result"]["objectId"].as_str().unwrap().to_string();
    let d = c.ok("DOM.describeNode", json!({"objectId": oid}), Some(&sid));
    assert_eq!(d["node"]["nodeName"], "INPUT");
    let backend = d["node"]["backendNodeId"].as_u64().unwrap();
    assert!(backend > 0);
    let attrs = d["node"]["attributes"].as_array().unwrap();
    assert!(attrs.windows(2).any(|w| w[0] == "id" && w[1] == "name"));
    let obj = c.ok("DOM.resolveNode", json!({"backendNodeId": backend}), Some(&sid))["object"].clone();
    let r = c.ok("Runtime.callFunctionOn", json!({"functionDeclaration": "function() { return this.placeholder }", "objectId": obj["objectId"], "returnByValue": true}), Some(&sid));
    assert_eq!(r["result"]["value"], "Your name");
    let doc = c.ok("DOM.getDocument", json!({"depth": 2}), Some(&sid));
    assert_eq!(doc["root"]["nodeName"], "#document");
    assert!(doc["root"]["children"][1]["backendNodeId"].as_u64().unwrap() > 0, "{doc}");
    let quads = c.ok("DOM.getContentQuads", json!({"backendNodeId": backend}), Some(&sid));
    assert_eq!(quads["quads"][0].as_array().unwrap().len(), 8);
    let bm = c.ok("DOM.getBoxModel", json!({"objectId": oid}), Some(&sid));
    assert_eq!(bm["model"]["border"].as_array().unwrap().len(), 8);
    c.ok("DOM.scrollIntoViewIfNeeded", json!({"objectId": oid}), Some(&sid));
    let gone = eval(&mut c, &sid, "(() => { const e = document.createElement('div'); return e })()", json!({}))["result"]["objectId"].as_str().unwrap().to_string();
    assert_eq!(c.err("DOM.scrollIntoViewIfNeeded", json!({"objectId": gone}), Some(&sid)), "Node is detached from document");
    assert_eq!(c.err("DOM.getContentQuads", json!({"objectId": gone}), Some(&sid)), "Could not compute content quads.");
    let found = c.ok("DOM.querySelector", json!({"nodeId": 1, "selector": "#name"}), Some(&sid));
    assert_eq!(found["nodeId"].as_u64(), Some(backend), "native query and script handles agree on ids");
    let ax = c.ok("Accessibility.getFullAXTree", json!({}), Some(&sid));
    assert!(ax["nodes"].as_array().unwrap().iter().any(|n| n["role"]["value"] == "heading" && n["name"]["value"] == "Sign up"));
}

#[test]
fn set_content_and_document_reopen_fire_load() {
    let (_s, mut c, sid) = node_page();
    goto(&mut c, &sid, "http://anvil.test/form.html");
    c.take_events();
    let frame = c.ok("Page.getFrameTree", json!({}), Some(&sid))["frameTree"]["frame"]["id"].clone();
    c.take_events();
    let r = c.call("Page.setDocumentContent", json!({"frameId": frame, "html": "<title>New</title><p>x</p>"}), Some(&sid));
    assert!(r["error"].is_null(), "{r}");
    assert!(c.events.iter().any(|e| e["method"] == "Page.lifecycleEvent" && e["params"]["name"] == "load"), "load comes before the reply");
    assert_eq!(eval(&mut c, &sid, "document.title", json!({"returnByValue": true}))["result"]["value"], "New");
    c.take_events();
    eval(&mut c, &sid, "document.open(); document.write('<title>W</title>'); document.close()", json!({}));
    let mut names = vec![];
    while names.last().map(String::as_str) != Some("load") {
        let e = c.event("Page.lifecycleEvent");
        names.push(e["params"]["name"].as_str().unwrap().to_string());
    }
    assert_eq!(names, vec!["init", "DOMContentLoaded", "load"]);
}

#[test]
fn screenshots_and_clips() {
    let (_s, mut c, sid) = node_page();
    goto(&mut c, &sid, "http://anvil.test/form.html");
    c.ok("Emulation.setDeviceMetricsOverride", json!({"width": 200, "height": 100, "deviceScaleFactor": 1, "mobile": false}), Some(&sid));
    let dims = |b64: &str| {
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let d = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        (d.info().width, d.info().height)
    };
    let full = c.ok("Page.captureScreenshot", json!({"format": "png"}), Some(&sid));
    assert_eq!(dims(full["data"].as_str().unwrap()), (200, 100));
    let clip = c.ok("Page.captureScreenshot", json!({"clip": {"x": 10, "y": 5, "width": 50, "height": 20, "scale": 1}}), Some(&sid));
    assert_eq!(dims(clip["data"].as_str().unwrap()), (50, 20));
    let below = c.ok("Page.captureScreenshot", json!({"clip": {"x": 0, "y": 150, "width": 40, "height": 30, "scale": 1}, "captureBeyondViewport": true}), Some(&sid));
    assert_eq!(dims(below["data"].as_str().unwrap()), (40, 30), "clip below the fold uses a full-page shot");
    assert!(c.err("Page.captureScreenshot", json!({"clip": {"x": 0, "y": 0, "width": 10, "height": 10, "scale": 2}}), Some(&sid)).contains("scaled"));
    assert!(c.err("Page.captureScreenshot", json!({"clip": {"x": 0, "y": 0, "width": -1, "height": 10}}), Some(&sid)).contains("clip"));
    let m = c.ok("Page.getLayoutMetrics", json!({}), Some(&sid));
    assert_eq!(m["cssLayoutViewport"]["clientWidth"], 200);
}
