//! The JavaScript half and the Rust half of the web APIs were each tested with a stand-in for the other.
//! Here they meet, on the real engine.
use anvil_js::{Runtime, RuntimeConfig};
use anvil_types::*;
use anvil_webapi::{install, Host, HostEvent};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

struct Echo;
impl Fetcher for Echo {
    fn fetch(&self, req: Request, done: FetchCallback) {
        let body = format!(r#"{{"method":"{}","path":"{}","sent":"{}"}}"#, req.method, req.url, String::from_utf8_lossy(&req.body.unwrap_or_default()));
        done(Ok(Response { url: req.url, status: 200, headers: vec![("content-type".into(), "application/json".into())], body: body.into_bytes() }));
    }
}
fn pump(rt: &mut Runtime, host: &Host) -> bool {
    let mut did = false;
    while let Ok(HostEvent::FetchDone { id, result }) = host.events_rx.try_recv() {
        host.in_flight.set(host.in_flight.get().saturating_sub(1));
        let (ok, v) = match result {
            Ok(r) => (true, Value::Map(BTreeMap::from([
                ("url".into(), Value::Str(r.url)), ("status".into(), Value::Num(r.status as f64)), ("body".into(), Value::Bytes(Arc::new(r.body))),
                ("headers".into(), Value::List(r.headers.into_iter().map(|(k, v)| Value::List(vec![Value::Str(k), Value::Str(v)])).collect())),
            ]))),
            Err(e) => (false, Value::Str(e.message)),
        };
        rt.dispatch("fetch", &[Value::Num(id as f64), Value::Bool(ok), v]).unwrap();
        did = true;
    }
    let now = host.now_ms();
    let due: Vec<u32> = host.timers.borrow().iter().filter(|t| t.due_ms <= now).map(|t| t.id).collect();
    for id in due {
        host.timers.borrow_mut().retain(|t| t.id != id || t.repeat_ms.is_some());
        rt.dispatch("timer", &[Value::Num(id as f64)]).unwrap();
        did = true;
    }
    if !host.mutations.borrow().is_empty() { rt.dispatch("mutations", &[]).unwrap(); did = true }
    if !did { std::thread::sleep(std::time::Duration::from_millis(1)) }
    host.now_ms() < 5000.0
}

#[test]
fn script_apis_work_on_the_real_engine_and_ops() {
    let mut doc = anvil_dom::Document::new();
    let html = doc.create_element("html");
    doc.append(anvil_dom::Document::ROOT, html);
    for tag in ["head", "body"] { let n = doc.create_element(tag); doc.append(html, n); }
    let host = Host::new(doc, "https://shop.test/a/b?x=1", Viewport::default(), Arc::new(Echo));
    let mut rt = Runtime::new(RuntimeConfig::default()).unwrap();
    install(&mut rt, host.clone()).unwrap();
    let mut failed = vec![];
    for (js, want) in [
        ("new URL('../c?q=ü#h', location.href).href", "https://shop.test/c?q=%C3%BC#h"),
        ("(() => { const u = new URL('https://a.test/?a=1'); u.searchParams.append('b', '2 3'); return u.search })()", "?a=1&b=2+3"),
        ("new TextDecoder().decode(new TextEncoder().encode('héllo €'))", "héllo €"),
        ("btoa('anvil') + atob('YW52aWw=')", "YW52aWw=anvil"),
        ("crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc')).then(b => [...new Uint8Array(b)].slice(0, 4).join())", "186,120,22,191"),
        ("/^[0-9a-f]{8}-[0-9a-f]{4}-4/.test(crypto.randomUUID()) + ''", "true"),
        ("(localStorage.setItem('k', 'v'), localStorage.k + localStorage.length)", "v1"),
        ("new Promise(r => setTimeout(() => r('late'), 5))", "late"),
        ("new Promise(r => { let n = 0; const t = setInterval(() => { if (++n == 3) { clearInterval(t); r('ticks ' + n) } }, 2) })", "ticks 3"),
        ("fetch('/api', { method: 'POST', body: 'hi' }).then(r => r.json()).then(j => j.method + j.path + j.sent)", "POSThttps://shop.test/apihi"),
        ("new Promise(r => { const x = new XMLHttpRequest(); x.open('GET', '/x'); x.onload = () => r(x.status + JSON.parse(x.responseText).path); x.send() })", "200https://shop.test/x"),
        ("matchMedia('(min-width: 600px)').matches + ' ' + innerWidth", "true 1280"),
        ("navigator.webdriver + ' ' + /Anvil/.test(navigator.userAgent)", "true true"),
        ("(history.pushState({}, '', '/new'), location.pathname)", "/new"),
        ("(document.cookie, typeof structuredClone(new Map([[1, 2]])).get)", "function"),
        ("(() => { const d = document.createElement('div'); d.id = 'a'; d.className = 'x y'; d.append('hi ', document.createElement('b')); document.body.append(d); return document.getElementById('a').outerHTML === undefined ? 'none' : d.childNodes.length + d.classList.value + document.querySelector('div.y > b').tagName })()", "2x yB"),
        ("(() => { const log = []; const b = document.querySelector('b'); for (const [n, c] of [[document, true], [document.body, false], [b, false]]) n.addEventListener('click', e => log.push(e.eventPhase + String(e.target === b)), c); b.click(); return log.join() })()", "1true,2true,3true"),
        ("new Promise(r => { new MutationObserver(m => r(m.map(x => x.type + (x.addedNodes.length || x.attributeName)).join())).observe(document.body, { childList: true, subtree: true, attributes: true }); document.body.append(document.createElement('i')); document.querySelector('i').title = 't' })", "childList1,attributestitle"),
        ("(() => { let log = ''; customElements.define('x-a', class extends HTMLElement { connectedCallback() { log += 'in' } disconnectedCallback() { log += 'out' } }); const e = document.createElement('x-a'); document.body.append(e); e.remove(); return log })()", "inout"),
        ("(() => { const f = document.createElement('form'), i = document.createElement('input'); i.name = 'q'; i.value = 'tea'; f.append(i); document.body.append(f); return new URLSearchParams(new FormData(f)).toString() })()", "q=tea"),
        ("(() => { const e = document.createElement('p'); e.style.backgroundColor = 'red'; e.dataset.userId = '7'; return e.getAttribute('style') + e.getAttribute('data-user-id') })()", "background-color: red;7"),
        ("(() => { let n = 0; addEventListener('scroll', () => n++); __anvil_dispatch('scroll'); return 'scrolls ' + n })()", "scrolls 1"),
        ("(() => { const i = document.createElement('input'), log = []; i.value = 'old'; i.maxLength = 6; document.body.append(i); const n = __anvil_i.id(i); i.addEventListener('input', e => log.push(i.value)); i.select(); __anvil_dispatch('edit', n, 'SAVE', 'insertText'); i.setSelectionRange(1, 3); __anvil_dispatch('edit', n, 'xyzzy', 'insertText'); __anvil_dispatch('edit', n, null, 'deleteContentBackward'); return log.join() })()", "SAVE,SxyzzE,SxyzE"),
        ("[typeof Element.prototype.checkVisibility, document.createElement('p').checkVisibility()].join()", "function,false"),
        ("(__anvil_dispatch('lifecycle', 'load'), performance.measure('m', 'navigationStart').startTime + String(performance.timing.loadEventEnd >= performance.timing.navigationStart))", "0true"),
    ] {
        let h: Rc<Host> = host.clone();
        match rt.eval_await_with(js, &mut |rt| pump(rt, &h)) {
            Ok(Value::Str(s)) if s == want => {}
            other => failed.push(format!("{js}\n     want {want:?}\n     got  {other:?}")),
        }
    }
    let errors = rt.take_errors();
    assert!(failed.is_empty() && errors.is_empty(), "{} failed:\n{}\nerrors: {errors:#?}", failed.len(), failed.join("\n"));
}
