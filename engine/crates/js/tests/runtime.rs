use anvil_js::*;
use anvil_types::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn rt() -> Runtime { Runtime::new(RuntimeConfig::default()).unwrap() }
fn s(x: &str) -> Value { Value::Str(x.into()) }

#[test]
fn eval_returns_values() {
    let mut r = rt();
    assert_eq!(r.eval("1 + 2", "t.js").unwrap(), Value::Num(3.0));
    assert_eq!(r.eval("'a' + 'b'", "t.js").unwrap(), s("ab"));
    assert_eq!(r.eval("null", "t.js").unwrap(), Value::Null);
    assert_eq!(r.eval("undefined", "t.js").unwrap(), Value::Undefined);
    assert_eq!(r.eval("true", "t.js").unwrap(), Value::Bool(true));
    let v = r.eval("({a: [1, 'x', {b: null}], c: new Uint8Array([1,2,3]), d: new Uint8Array([9,8,7,6]).subarray(1,3)})", "t.js").unwrap();
    let mut inner = BTreeMap::new();
    inner.insert("b".to_string(), Value::Null);
    let mut m = BTreeMap::new();
    m.insert("a".into(), Value::List(vec![Value::Num(1.0), s("x"), Value::Map(inner)]));
    m.insert("c".into(), Value::Bytes(Arc::new(vec![1, 2, 3])));
    m.insert("d".into(), Value::Bytes(Arc::new(vec![8, 7])));
    assert_eq!(v, Value::Map(m));
    // State persists between evals in one global.
    r.eval("var kept = 41", "t.js").unwrap();
    assert_eq!(r.eval("kept + 1", "t.js").unwrap(), Value::Num(42.0));
}

#[test]
fn eval_errors_have_stack_and_line() {
    let mut r = rt();
    let e = r.eval("\n\nfunction f() { null.x }\nf()", "http://a.test/page.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Script);
    assert!(e.message.contains("TypeError"), "{}", e.message);
    assert!(e.message.contains("http://a.test/page.js:3"), "{}", e.message);
    let e = r.eval("1 +", "http://a.test/bad.js").unwrap_err();
    assert!(e.message.contains("SyntaxError") && e.message.contains("bad.js:1"), "{}", e.message);
    let e = r.eval("throw 'plain'", "x.js").unwrap_err();
    assert!(e.message.contains("plain") && e.message.contains("x.js:1"), "{}", e.message);
    // Results follow JSON: functions become undefined or are left out.
    let mut m = BTreeMap::new();
    m.insert("n".to_string(), Value::Num(1.0));
    assert_eq!(r.eval("({n: 1, f() {}, s: Symbol()})", "x.js").unwrap(), Value::Map(m));
    assert_eq!(r.eval("(function(){})", "x.js").unwrap(), Value::Undefined);
}

#[test]
fn ops_get_and_return_values() {
    let mut r = rt();
    r.register_op("echo", Rc::new(|a: &[Value]| Ok(Value::List(a.to_vec()))));
    r.register_op("bytes", Rc::new(|_: &[Value]| Ok(Value::Bytes(Arc::new(vec![5, 6])))));
    r.register_op("fail", Rc::new(|_: &[Value]| Err(Error::new(ErrorKind::NotFound, "no such node"))));
    r.register_op("boom", Rc::new(|_: &[Value]| panic!("op bug")));
    let v = r.eval("__anvil.echo(1, 'two', null, undefined, [true, {k: new Uint8Array([7])}])", "t.js").unwrap();
    let mut k = BTreeMap::new();
    k.insert("k".to_string(), Value::Bytes(Arc::new(vec![7])));
    assert_eq!(v, Value::List(vec![Value::Num(1.0), s("two"), Value::Null, Value::Undefined,
        Value::List(vec![Value::Bool(true), Value::Map(k)])]));
    assert_eq!(r.eval("const b = __anvil.bytes(); b instanceof Uint8Array && b[1]", "t.js").unwrap(), Value::Num(6.0));
    assert_eq!(r.eval("try { __anvil.fail() } catch (e) { e instanceof Error && e.message }", "t.js").unwrap(), s("no such node"));
    assert_eq!(r.eval("try { __anvil.echo(() => 1) } catch (e) { e instanceof TypeError }", "t.js").unwrap(), Value::Bool(true));
    assert_eq!(r.eval("try { __anvil.boom() } catch (e) { e.message }", "t.js").unwrap(), s("native op panicked"));
    assert_eq!(r.eval("__anvil.echo.name", "t.js").unwrap(), s("echo"));
    // A getter that throws while converting an argument propagates its own error.
    assert_eq!(r.eval("try { __anvil.echo({get x() { throw new RangeError('g') }}) } catch (e) { e.message }", "t.js").unwrap(), s("g"));
}

#[test]
fn ops_reenter_from_nested_js() {
    // Ops run inside eval, microtasks, dispatch handlers and modules, and call each other's JS.
    let mut r = rt();
    let log = Rc::new(RefCell::new(Vec::new()));
    let l2 = log.clone();
    r.register_op("log", Rc::new(move |a: &[Value]| { l2.borrow_mut().push(a[0].clone()); Ok(Value::Undefined) }));
    r.register_op("twice", Rc::new(|a: &[Value]| Ok(Value::Num(a[0].as_num().unwrap() * 2.0))));
    r.eval("globalThis.__anvil_dispatch = (k, x) => { Promise.resolve().then(() => __anvil.log('micro ' + x)); return __anvil.twice(x) }", "d.js").unwrap();
    assert_eq!(r.dispatch("timer", &[Value::Num(4.0)]).unwrap(), Value::Num(8.0));
    r.eval("[1,2].map(x => __anvil.twice(__anvil.twice(x))).forEach(x => __anvil.log(x))", "t.js").unwrap();
    r.set_module_loader(Rc::new(|_: &str| Ok("__anvil.log('module ' + __anvil.twice(5))".to_string())));
    r.eval_module("import './m.js'", "http://a.test/main.js").unwrap();
    assert_eq!(*log.borrow(), vec![s("micro 4"), Value::Num(4.0), Value::Num(8.0), s("module 10")]);
}

#[test]
fn conversion_limits_hold_on_hostile_values() {
    let mut r = rt();
    let t = Instant::now();
    let e = r.eval("let a = []; for (let i = 0; i < 100; i++) a = [a]; a", "t.js").unwrap_err();
    assert!(e.message.contains("deeper than 64"), "{}", e.message);
    let e = r.eval("const o = {}; o.self = o; o", "t.js").unwrap_err();
    assert!(e.message.contains("deeper than 64"), "{}", e.message);
    let e = r.eval("const sp = []; sp[4294967294] = 1; sp", "t.js").unwrap_err();
    assert!(e.message.contains("elements"), "{}", e.message);
    // 64 levels is allowed.
    assert!(r.eval("let ok = 0; for (let i = 0; i < 60; i++) ok = [ok]; ok", "t.js").is_ok());
    // A deep Value from native code becomes a thrown error, not a crash.
    let mut deep = Value::Num(1.0);
    for _ in 0..1_000 { deep = Value::List(vec![deep]); }
    let deep = Rc::new(deep);
    r.register_op("deep", Rc::new(move |_: &[Value]| Ok((*deep).clone())));
    assert_eq!(r.eval("try { __anvil.deep(); 'no' } catch (e) { 'threw' }", "t.js").unwrap(), s("threw"));
    // Same for argument conversion inside an op call.
    r.register_op("id", Rc::new(|a: &[Value]| Ok(a.first().cloned().unwrap_or_default())));
    assert_eq!(r.eval("try { __anvil.id(a); 'no' } catch (e) { e instanceof TypeError }", "t.js").unwrap(), Value::Bool(true));
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn dispatch_calls_the_hook() {
    let mut r = rt();
    let e = r.dispatch("timer", &[]).unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotFound);
    r.eval("globalThis.__anvil_dispatch = (kind, ...a) => kind + ':' + JSON.stringify(a)", "c.js").unwrap();
    let v = r.dispatch("mouse", &[s("click"), Value::Num(3.0), Value::List(vec![Value::Null])]).unwrap();
    assert_eq!(v, s("mouse:[\"click\",3,[null]]"));
    r.eval("globalThis.__anvil_dispatch = () => { throw new Error('handler broke') }", "c.js").unwrap();
    let e = r.dispatch("x", &[]).unwrap_err();
    assert!(e.message.contains("handler broke") && e.message.contains("c.js:1"), "{}", e.message);
}

#[test]
fn microtasks_are_drained_after_each_task() {
    let mut r = rt();
    r.eval("globalThis.out = []; Promise.resolve().then(() => out.push('a')).then(() => out.push('b')); Promise.resolve().then(() => out.push('q'))", "t.js").unwrap();
    assert_eq!(r.eval("out.join()", "t.js").unwrap(), s("a,q,b"));
}

#[test]
fn take_errors_reports_unhandled_rejections() {
    let mut r = rt();
    r.eval("\nPromise.reject(new TypeError('nobody caught me'))", "http://a.test/rej.js").unwrap();
    r.eval("const late = Promise.reject(new Error('handled later')); late.catch(() => {})", "t.js").unwrap();
    let errs = r.take_errors();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs.iter().any(|e| e.contains("Uncaught (in promise) TypeError: nobody caught me") && e.contains("rej.js:2")), "{errs:?}");
    assert!(r.take_errors().is_empty());
}

#[test]
fn eval_await_waits_for_promises() {
    let mut r = rt();
    assert_eq!(r.eval_await("Promise.resolve(1).then(x => x + 1)", &mut || false).unwrap(), Value::Num(2.0));
    assert_eq!(r.eval_await("await 5", &mut || false).unwrap(), Value::Num(5.0));
    assert_eq!(r.eval_await("const x = await 3; return x * 2", &mut || false).unwrap(), Value::Num(6.0));
    let e = r.eval_await("new Promise(() => {})", &mut || false).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);
    let e = r.eval_await("Promise.reject(new Error('nope'))", &mut || false).unwrap_err();
    assert!(e.message.contains("nope"), "{}", e.message);
    r.eval("0", "http://a.test/base.js").unwrap();
    let e = r.eval_await("1;\nawait null; null.boom", &mut || false).unwrap_err();
    assert!(e.message.contains("TypeError") && e.message.contains("http://a.test/base.js:2"), "line numbers match the source: {}", e.message);
    assert!(r.take_errors().is_empty(), "our own rejection is not unhandled");
    // The pump drives a timer through dispatch until the promise settles.
    r.eval("globalThis.waiters = []; globalThis.__anvil_dispatch = (k) => waiters.shift()?.('fired')", "t.js").unwrap();
    let mut pumps = 0;
    let v = r.eval_await_with("new Promise(res => waiters.push(res))", &mut |rt: &mut Runtime| {
        pumps += 1;
        rt.dispatch("timer", &[]).unwrap();
        true
    }).unwrap();
    assert_eq!(v, s("fired"));
    assert_eq!(pumps, 1);
    let calls = Cell::new(0);
    let e = r.eval_await("new Promise(() => {})", &mut || { calls.set(calls.get() + 1); calls.get() < 3 }).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);
    assert_eq!(calls.get(), 3);
}

fn site(files: &[(&'static str, &'static str)]) -> (ModuleLoader, Rc<RefCell<HashMap<String, usize>>>) {
    let files: HashMap<String, String> = files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let hits = Rc::new(RefCell::new(HashMap::new()));
    let h = hits.clone();
    let loader: ModuleLoader = Rc::new(move |url: &str| {
        *h.borrow_mut().entry(url.to_string()).or_insert(0) += 1;
        files.get(url).cloned().ok_or_else(|| Error::new(ErrorKind::NotFound, format!("404 {url}")))
    });
    (loader, hits)
}

#[test]
fn modules_static_graph_cycles_and_meta() {
    let mut r = rt();
    let (loader, hits) = site(&[
        ("http://a.test/lib/b.js", "import { c } from './c.js'; import { a } from '../app/main.js'; export const b = 'b' + c; export const meta = import.meta.url;"),
        ("http://a.test/lib/c.js", "import { b } from './b.js'; export const c = 'c'; export function late() { return b }"),
        ("http://a.test/abs.js", "export default 'abs'"),
    ]);
    r.set_module_loader(loader);
    r.eval_module(
        "import { b, meta } from '../lib/b.js'; import { late } from '/lib/c.js'; import abs from 'http://a.test/abs.js';\n\
         export const a = 1; globalThis.res = [b, meta, late(), abs, import.meta.url];",
        "http://a.test/app/main.js",
    ).unwrap();
    assert_eq!(r.eval("res", "t.js").unwrap(), Value::List(vec![s("bc"), s("http://a.test/lib/b.js"), s("bc"), s("abs"), s("http://a.test/app/main.js")]));
    let h = hits.borrow();
    assert_eq!(h.len(), 3, "{h:?}");
    assert!(h.values().all(|n| *n == 1), "each module fetched once: {h:?}");
    assert!(!h.contains_key("http://a.test/app/main.js"));
}

#[test]
fn modules_dynamic_import_shares_instances() {
    let mut r = rt();
    let (loader, hits) = site(&[
        ("http://a.test/count.js", "globalThis.runs = (globalThis.runs || 0) + 1; export const n = 7;"),
        ("http://a.test/tla.js", "await Promise.resolve(); export const t = 'tla';"),
        ("http://a.test/broken.js", "export const = ;"),
    ]);
    r.set_module_loader(loader);
    r.eval_module("import { n } from './count.js'; globalThis.first = n;", "http://a.test/index.html").unwrap();
    let v = r.eval_await("(async () => { const m = await import('./count.js'); const t = await import('./tla.js'); return [m.n, t.t, runs] })()", &mut || false).unwrap();
    assert_eq!(v, Value::List(vec![Value::Num(7.0), s("tla"), Value::Num(1.0)]));
    assert_eq!(hits.borrow()["http://a.test/count.js"], 1);
    // import() from a classic script resolves against that script's URL.
    r.eval("import('../count.js').then(m => { globalThis.fromClassic = m.n }); 0", "http://a.test/sub/x.js").unwrap();
    assert_eq!(r.eval("fromClassic", "t.js").unwrap(), Value::Num(7.0));
    let e = r.eval_await("import('/nope.js')", &mut || false).unwrap_err();
    assert!(e.message.contains("404"), "{}", e.message);
    let e = r.eval_await("import('bare-name')", &mut || false).unwrap_err();
    assert!(e.message.contains("Failed to resolve module specifier"), "{}", e.message);
    let e = r.eval_await("import('/broken.js')", &mut || false).unwrap_err();
    assert!(e.message.contains("SyntaxError"), "{}", e.message);
    r.eval_module_url("http://a.test/count.js").unwrap();
    assert_eq!(r.eval("runs", "t.js").unwrap(), Value::Num(1.0), "eval_module_url reuses the instance");
    let e = r.eval_module("import './missing.js'", "http://a.test/m2.js").unwrap_err();
    assert!(e.message.contains("404 http://a.test/missing.js"), "{}", e.message);
    let e = r.eval_module("throw new Error('top level')", "http://a.test/m3.js").unwrap_err();
    assert!(e.message.contains("top level") && e.message.contains("m3.js:1"), "{}", e.message);
}

#[test]
fn long_tasks_are_stopped_and_runtime_survives() {
    let mut r = Runtime::new(RuntimeConfig { max_heap_mb: 256, max_task_ms: 200 }).unwrap();
    let t = Instant::now();
    let e = r.eval("while (true) {}", "loop.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout, "{e}");
    assert!(t.elapsed() < Duration::from_secs(3));
    assert_eq!(r.eval("1 + 1", "t.js").unwrap(), Value::Num(2.0));
    // A runaway microtask is stopped too.
    let e = r.eval("Promise.resolve().then(() => { for (;;) {} }); 'queued'", "t.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout, "{e}");
    r.eval("globalThis.__anvil_dispatch = () => { for (;;) {} }", "t.js").unwrap();
    assert_eq!(r.dispatch("timer", &[]).unwrap_err().kind, ErrorKind::Timeout);
    let e = r.eval_await("(async () => { await 1; for (;;) {} })()", &mut || false).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);
    // Short tasks in a row are not cut off by an earlier deadline.
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(r.eval("{ let z = 0; for (let i = 0; i < 1e5; i++) z += i; z > 0 }", "t.js").unwrap(), Value::Bool(true));
    }
    assert_eq!(r.eval("'still alive'", "t.js").unwrap(), s("still alive"));
}

#[test]
fn heap_limit_is_an_error_not_an_abort() {
    let mut r = Runtime::new(RuntimeConfig { max_heap_mb: 64, max_task_ms: 20_000 }).unwrap();
    let e = r.eval("globalThis.hog = []; for (;;) hog.push(new Array(10000).fill(1.5))", "hog.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Memory, "{e}");
    r.eval("hog = null", "t.js").unwrap();
    assert_eq!(r.eval("[1,2,3].length", "t.js").unwrap(), Value::Num(3.0));
    // A second time, after the limit was restored.
    let e = r.eval("let h2 = []; for (;;) h2.push('x'.repeat(1000) + Math.random())", "hog2.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Memory, "{e}");
    assert_eq!(r.eval("'ok'", "t.js").unwrap(), s("ok"));
}

#[test]
fn runtimes_on_many_threads() {
    let handles: Vec<_> = (0..4).map(|i| std::thread::spawn(move || {
        let mut r = rt();
        r.register_op("id", Rc::new(move |_: &[Value]| Ok(Value::Num(i as f64))));
        let mut sum = 0.0;
        for _ in 0..200 { sum += r.eval("__anvil.id() + 1", "t.js").unwrap().as_num().unwrap(); }
        sum
    })).collect();
    let sums: Vec<f64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(sums, vec![200.0, 400.0, 600.0, 800.0]);
}

#[test]
fn runtimes_on_one_thread_drop_in_any_order() {
    let mut a = rt();
    let mut b = rt();
    a.eval("var who = 'a'", "a.js").unwrap();
    b.eval("var who = 'b'", "b.js").unwrap();
    assert_eq!(a.eval("who", "a.js").unwrap(), s("a"));
    drop(a);
    assert_eq!(b.eval("who", "b.js").unwrap(), s("b"));
    let mut c = rt();
    assert_eq!(c.eval("typeof who", "c.js").unwrap(), s("undefined"));
    drop(b);
    drop(c);
}

#[test]
fn op_call_overhead() {
    let mut r = rt();
    let n = Rc::new(Cell::new(0u64));
    let n2 = n.clone();
    r.register_op("tick", Rc::new(move |a: &[Value]| { n2.set(n2.get() + 1); Ok(a.first().cloned().unwrap_or_default()) }));
    r.register_op("nop", Rc::new(|_: &[Value]| Ok(Value::Undefined)));
    let t = Instant::now();
    r.eval("for (let i = 0; i < 1000000; i++) __anvil.nop()", "bench.js").unwrap();
    let nop = t.elapsed();
    let t = Instant::now();
    r.eval("let acc = 0; for (let i = 0; i < 1000000; i++) acc += __anvil.tick(i); acc", "bench.js").unwrap();
    let tick = t.elapsed();
    assert_eq!(n.get(), 1_000_000);
    eprintln!("OPCALL 1,000,000 no-arg op calls: {nop:?}; with one number arg and return: {tick:?}");
    assert!(tick < Duration::from_secs(10));
}

#[test]
fn module_load_graph_queues_prefetch_urls() {
    let mut r = rt();
    let seen_prefetches = Rc::new(RefCell::new(Vec::<String>::new()));
    let sp = seen_prefetches.clone();
    let files: HashMap<String, String> = [
        ("http://a.test/a.js".into(), "import './c.js'; export const a = 1;".into()),
        ("http://a.test/b.js".into(), "export const b = 2;".into()),
        ("http://a.test/c.js".into(), "export const c = 3;".into()),
    ]
    .into_iter()
    .collect();
    r.set_module_loader(Rc::new(move |url: &str| {
        sp.borrow_mut().extend(anvil_js::take_module_prefetch_urls());
        files.get(url).cloned().ok_or_else(|| Error::new(ErrorKind::NotFound, format!("404 {url}")))
    }));
    r.eval_module("import { a } from './a.js'; import { b } from './b.js'; globalThis.sum = a + b;", "http://a.test/entry.js").unwrap();
    assert_eq!(r.eval("sum", "t.js").unwrap(), Value::Num(3.0));
    let queued = seen_prefetches.borrow();
    assert!(queued.contains(&"http://a.test/b.js".to_string()), "sibling prefetched: {queued:?}");
    assert!(queued.contains(&"http://a.test/c.js".to_string()), "transitive dep prefetched: {queued:?}");
}

#[test]
fn webapi_snapshot_hits_on_matching_scripts_and_falls_back_on_mismatch() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let js_dir = manifest.join("../webapi/js");
    let names = [
        "core.js", "events.js", "dom.js", "html.js", "cssom.js",
        "timers.js", "url.js", "net.js", "storage.js", "observers.js", "misc.js",
    ];
    let scripts: Vec<(String, String)> = names
        .iter()
        .map(|n| (format!("anvil:{n}"), std::fs::read_to_string(js_dir.join(n)).unwrap()))
        .collect();

    // Exact match uses the prebuilt snapshot and attaches registered ops onto __anvil.
    let mut r = rt();
    r.register_op("ping", Rc::new(|_: &[Value]| Ok(Value::Num(42.0))));
    for (url, src) in &scripts {
        r.eval(src, url).unwrap();
    }
    assert!(r.used_snapshot(), "matching WebAPI scripts should deserialize from snapshot");
    assert_eq!(r.eval("__anvil.ping()", "t.js").unwrap(), Value::Num(42.0));
    assert_eq!(r.eval("typeof document.createElement", "t.js").unwrap(), s("function"));
    assert_eq!(r.eval("typeof Element.prototype.animate", "t.js").unwrap(), s("function"));

    // Mid-sequence mismatch falls back cleanly to live replay without using the snapshot.
    let mut r2 = rt();
    r2.register_op("scroll", Rc::new(|_: &[Value]| Ok(Value::Null)));
    r2.eval(&scripts[0].1, &scripts[0].0).unwrap();
    r2.eval("globalThis.__customFallback = 99;", "anvil:events.js").unwrap();
    assert!(!r2.used_snapshot(), "modified script must fall back to live execution");
    assert_eq!(r2.eval("typeof window === 'object' && __customFallback === 99", "t.js").unwrap(), Value::Bool(true));
}

#[test]
fn dynamic_imports_of_one_task_are_fetched_side_by_side() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let mut r = rt();
    let announced: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let seen = announced.clone();
    r.set_module_loader(Rc::new(move |url: &str| {
        // What the page could fetch in parallel at the moment this module is asked for.
        seen.borrow_mut().push(anvil_js::take_module_prefetch_urls());
        let n = url.rsplit('/').next().unwrap().trim_end_matches(".js").to_string();
        Ok(format!("export const name = '{n}';"))
    }));
    r.eval("Promise.all([import('./a.js'), import('./b.js'), import('./c.js')]).then(ms => { globalThis.names = ms.map(m => m.name).join() }); globalThis.sync = typeof names", "http://a.test/x.js").unwrap();
    assert_eq!(r.eval("sync", "t.js").unwrap(), Value::Str("undefined".into()), "import() never settles inside the call");
    assert_eq!(r.eval("names", "t.js").unwrap(), Value::Str("a,b,c".into()), "all settle before the task ends");
    let a = announced.borrow();
    assert_eq!(a[0], ["http://a.test/a.js", "http://a.test/b.js", "http://a.test/c.js"], "all three were announced before the first fetch: {a:?}");
}
