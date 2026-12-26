//! The page's side of the script engine: making it, running scripts, dispatching, evaluating.
//! Evaluating caller-supplied JavaScript in the page is the purpose of `PageApi::eval`.
use crate::{loader, Page};
use anvil_js::{Runtime, RuntimeConfig};
use anvil_types::*;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A JavaScript string literal for `s`.
pub fn js_string(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"),
            '\u{2028}' => o.push_str("\\u2028"), '\u{2029}' => o.push_str("\\u2029"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}


impl Page {
    /// A fresh engine for a new document, with the web API installed. None (and a reported error) if that fails.
    pub(crate) fn make_runtime(&mut self, deadline: Instant) -> Option<Runtime> {
        #[cfg(test)]
        if self.fake_js.is_some() { return None }
        let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
        // The driver's evaluation budget must also cover synchronous scripts.
        // A promise timeout alone cannot interrupt a busy JavaScript turn.
        let task_ms = left.clamp(1_000, 15_000).min(self.eval_timeout.as_millis() as u64);
        let mut rt = match Runtime::new(RuntimeConfig { max_task_ms: task_ms, ..Default::default() }) {
            Ok(rt) => rt,
            Err(e) => { self.script_error(format!("script engine could not start: {e}")); return None }
        };
        let fetcher = self.config.fetcher.clone();
        let dl = self.module_deadline.clone();
        rt.set_module_loader(Rc::new(move |url: &str| {
            let resp = loader::fetch_wait(&*fetcher, Request::get(url, ResourceKind::Script), dl.get())?;
            if resp.status >= 400 { return Err(Error::new(ErrorKind::Http, format!("{url}: HTTP {}", resp.status))) }
            Ok(anvil_html::decode(&resp.body, resp.header("content-type")))
        }));
        if let Err(e) = anvil_webapi::install(&mut rt, self.host.clone()) {
            self.script_error(format!("web API could not be installed, scripts will not run: {e}"));
            return None;
        }
        Some(rt)
    }

    /// Import maps count from the first module on. Adding one again changes nothing.
    fn add_import_maps(&mut self) {
        let (maps, base) = {
            let doc = self.host.doc.borrow();
            let is_map = |n: &NodeId| doc.tag(*n) == "script" && doc.attr(*n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"));
            let maps: Vec<String> = doc.walk(anvil_dom::Document::ROOT).into_iter().filter(is_map).map(|n| doc.text_content(n)).collect();
            (maps, crate::urls::base_url(&doc, &self.host.url.borrow()))
        };
        for map in maps {
            let Some(rt) = self.rt.as_mut() else { return };
            if let Err(e) = rt.add_import_map(&map, &base) {
                if !self.report.script_errors.contains(&e.message) { self.script_error(e.message) }
            }
        }
    }

    /// Runs one engine call. Kinds starting with `@` are the page's own: `@classic`/`@module`
    /// (url, source), `@eval` (source) and `@event` (node|null, type, bubbles, cancelable); the rest are dispatch kinds.
    pub(crate) fn js(&mut self, kind: &str, args: &[Value]) -> Option<Value> {
        #[cfg(test)]
        if let Some(f) = self.fake_js.as_mut() {
            let r = f(&self.host, kind, args);
            return self.js_result(r);
        }
        let s = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();
        if kind == "@module" { self.add_import_maps() }
        let rt = self.rt.as_mut()?;
        let r = match kind {
            "@classic" => rt.eval(&s(1), &s(0)),
            "@module" => rt.eval_module(&s(1), &s(0)).map(|_| Value::Undefined),
            "@eval" => rt.eval(&s(0), "anvil:eval"),
            "@event" => {
                let target = args.first().and_then(|v| v.as_node()).map(|n| format!("i.wrap({})", n.0)).unwrap_or_else(|| "globalThis".into());
                let flag = |i: usize| matches!(args.get(i), Some(Value::Bool(true)));
                let ty = s(1);
                let ctor = if ty == "submit" { "(globalThis.SubmitEvent || Event)" } else { "Event" };
                let src = format!(
                    "(() => {{ const i = globalThis.__anvil_i; const t = i ? {target} : null; if (!t || !t.dispatchEvent) return true; \
                     return t.dispatchEvent(new {ctor}({}, {{ bubbles: {}, cancelable: {} }})); }})()",
                    js_string(&ty), flag(2), flag(3));
                rt.eval(&src, "anvil:event")
            }
            _ => rt.dispatch(kind, args),
        };
        let errs = rt.take_errors();
        for e in errs { self.script_error(e) }
        self.js_result(r)
    }
    fn js_result(&mut self, r: Result<Value>) -> Option<Value> {
        match r { Ok(v) => Some(v), Err(e) => { self.script_error(e.message); None } }
    }
    pub(crate) fn js_dispatch(&mut self, kind: &str, args: &[Value]) -> Option<Value> { self.js(kind, args) }
    /// For events that can be cancelled: false only if a handler called `preventDefault()`.
    pub(crate) fn dispatch_ok(&mut self, kind: &str, args: &[Value]) -> bool { !matches!(self.js(kind, args), Some(Value::Bool(false))) }
    pub(crate) fn fire_event(&mut self, node: Option<NodeId>, ty: &str, bubbles: bool, cancelable: bool) -> bool {
        let target = node.map(|n| Value::Num(n.0 as f64)).unwrap_or(Value::Null);
        self.dispatch_ok("@event", &[target, Value::Str(ty.into()), Value::Bool(bubbles), Value::Bool(cancelable)])
    }
    pub(crate) fn lifecycle(&mut self, what: &str) { self.js_dispatch("lifecycle", &[Value::Str(what.into()), Value::Bool(self.config.scripts)]); }

    /// Evaluates statements or an expression; a returned promise is awaited while the page keeps running.
    pub(crate) fn eval_source(&mut self, source: &str) -> Result<Value> {
        #[cfg(test)]
        if let Some(f) = self.fake_js.as_mut() { return f(&self.host, "@eval", &[Value::Str(source.into())]) }
        if self.rt.is_none() { return Err(Error::new(ErrorKind::Unsupported, "this page has no script engine")) }
        self.eval_seq += 1;
        let n = self.eval_seq;
        let wrapper = format!(
            r#"(() => {{ const src = {src}; const box = (globalThis.__anvil_evals ||= {{}}); const fail = e => {{ box[{n}] = [false, String(e && e.stack || e)]; }};
let v;
try {{
  try {{ v = (0, eval)(src); }}
  catch (e) {{
    if (!(e instanceof SyntaxError) || !/\bawait\b/.test(src)) throw e;
    try {{ v = (0, eval)("(async () => (" + src + "\n))()"); }}
    catch (e2) {{ if (!(e2 instanceof SyntaxError)) throw e2; v = (0, eval)("(async () => {{" + src + "\n}})()"); }}
  }}
}} catch (e) {{ fail(e); return; }}
if (v && typeof v.then === "function") {{ box[{n}] = null; Promise.resolve(v).then(r => {{ box[{n}] = [true, r]; }}, fail); }}
else box[{n}] = [true, v];
}})()"#,
            src = js_string(source));
        let probe = format!("(() => {{ const b = globalThis.__anvil_evals, r = b && b[{n}]; if (r == null) return null; delete b[{n}]; return r; }})()");
        let serial = self.serial;
        self.rt.as_mut().expect("checked").eval(&wrapper, "anvil:eval")?;
        let deadline = Instant::now() + self.eval_timeout;
        loop {
            if self.serial != serial { return Err(Error::new(ErrorKind::Other, "the page navigated before the result was ready")) }
            let rt = self.rt.as_mut().ok_or_else(|| Error::new(ErrorKind::Other, "script engine went away"))?;
            if let Value::List(l) = rt.eval(&probe, "anvil:eval")? {
                return match (l.first(), l.get(1)) {
                    (Some(Value::Bool(true)), v) => Ok(v.cloned().unwrap_or_default()),
                    (_, v) => Err(Error::new(ErrorKind::Script, v.and_then(|v| v.as_str()).unwrap_or("error").to_string())),
                };
            }
            if Instant::now() >= deadline { return Err(Error::new(ErrorKind::Timeout, format!("the promise was still pending after {} ms", self.eval_timeout.as_millis()))) }
            self.step(Duration::from_millis(2), deadline);
        }
    }
}
