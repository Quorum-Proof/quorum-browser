use crate::cors::is_same_origin;
use crate::encoding;
use crate::util::*;
use crate::{Host, Timer};
use anvil_js::Runtime;
use anvil_types::*;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use url::{Origin, Url};

pub const STORAGE_LIMIT_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_TIMERS: usize = 10_000;
pub const MAX_CONSOLE: usize = 10_000;
const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;

pub const OPS: &[(&str, OpFn)] = &[
    ("timer_start", timer_start),
    ("timer_stop", timer_stop),
    ("now", now),
    ("time_origin", time_origin),
    ("console", console),
    ("location", location),
    ("navigate", navigate),
    ("history_set", history_set),
    ("history_go", history_go),
    ("dialog", dialog),
    ("viewport", viewport),
    ("scroll", scroll),
    ("scroll_to", scroll_to),
    ("page_size", page_size),
    ("rect", rect),
    ("computed", computed),
    ("from_point", from_point),
    ("media", media),
    ("storage_get", storage_get),
    ("storage_set", storage_set),
    ("storage_remove", storage_remove),
    ("storage_clear", storage_clear),
    ("storage_keys", storage_keys),
    ("random_bytes", random_bytes),
    ("digest", digest),
    ("text_encode", text_encode),
    ("text_decode", text_decode),
    ("atob", atob),
    ("btoa", btoa),
];

pub fn register(rt: &mut Runtime, host: &Rc<Host>) {
    register_ops(rt, host, OPS);
}

pub fn timer_start(host: &Host, args: &[Value]) -> Result<Value> {
    let id = arg_u32(args, 0, "timer_start")?;
    let raw_ms = match arg(args, 1, "timer_start")? {
        Value::Num(n) => *n,
        _ => {
            return Err(Error::new(
                ErrorKind::Script,
                "timer_start: argument 1 must be a number",
            ));
        }
    };
    let delay_ms = if !raw_ms.is_finite() || raw_ms < 0.0 {
        0.0
    } else {
        raw_ms.min(MAX_TIMER_DELAY_MS)
    };
    let repeat = arg_bool(args, 2, "timer_start")?;
    let due_ms = host.now_ms() + delay_ms;
    let repeat_ms = if repeat { Some(delay_ms) } else { None };

    let mut timers = host.timers.borrow_mut();
    timers.retain(|t| t.id != id);
    if timers.len() >= MAX_TIMERS {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("timer_start: active timer limit ({MAX_TIMERS}) exceeded"),
        ));
    }
    timers.push(Timer {
        id,
        due_ms,
        repeat_ms,
    });
    Ok(Value::Undefined)
}

pub fn timer_stop(host: &Host, args: &[Value]) -> Result<Value> {
    let id = arg_u32(args, 0, "timer_stop")?;
    host.timers.borrow_mut().retain(|t| t.id != id);
    Ok(Value::Undefined)
}

pub fn now(host: &Host, _args: &[Value]) -> Result<Value> {
    Ok(Value::Num(host.now_ms()))
}

pub fn time_origin(host: &Host, _args: &[Value]) -> Result<Value> {
    Ok(Value::Num(host.time_origin_ms))
}

pub fn console(host: &Host, args: &[Value]) -> Result<Value> {
    let level = arg_str(args, 0, "console")?;
    let text = arg_str(args, 1, "console")?;
    let mut log = host.console.borrow_mut();
    if log.len() >= MAX_CONSOLE {
        log.drain(..MAX_CONSOLE / 10);
    }
    log.push(ConsoleMessage {
        level: level.to_string(),
        text: text.to_string(),
    });
    Ok(Value::Undefined)
}

pub fn location(host: &Host, _args: &[Value]) -> Result<Value> {
    Ok(Value::Str(host.url.borrow().clone()))
}

pub fn navigate(host: &Host, args: &[Value]) -> Result<Value> {
    let raw = arg_str(args, 0, "navigate")?;
    let cur = host.url.borrow().clone();
    let resolved = match Url::parse(&cur) {
        Ok(base) => base.join(raw),
        Err(_) => Url::parse(raw),
    }
    .map_err(|e| Error::new(ErrorKind::Parse, format!("navigate: invalid URL '{raw}': {e}")))?;

    if !matches!(resolved.scheme(), "http" | "https" | "about") {
        return Err(Error::new(
            ErrorKind::Blocked,
            format!("navigate: scheme '{}' is not allowed", resolved.scheme()),
        ));
    }
    *host.navigate_to.borrow_mut() = Some(resolved.to_string());
    Ok(Value::Undefined)
}

pub fn history_set(host: &Host, args: &[Value]) -> Result<Value> {
    let raw = arg_str(args, 0, "history_set")?;
    let cur = host.url.borrow().clone();
    let cur_url = Url::parse(&cur)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("history_set: invalid page URL: {e}")))?;
    let next_url = cur_url
        .join(raw)
        .map_err(|e| Error::new(ErrorKind::Parse, format!("history_set: invalid URL '{raw}': {e}")))?;

    let allowed = match cur_url.origin() {
        Origin::Tuple(..) => is_same_origin(&cur_url.origin(), &next_url.origin()),
        Origin::Opaque(_) => {
            cur_url.scheme() == next_url.scheme()
                && cur_url.path() == next_url.path()
                && cur_url.query() == next_url.query()
        }
    };
    if !allowed {
        return Err(Error::new(
            ErrorKind::Blocked,
            "SecurityError: history_set URL must be same-origin",
        ));
    }
    *host.url.borrow_mut() = next_url.to_string();
    // `history_set(url, "push"|"replace", index)` also tells the page's session history.
    if let Some(Value::Str(kind)) = args.get(1) {
        if kind == "push" || kind == "replace" {
            let index = args.get(2).and_then(|v| v.as_num()).filter(|n| n.is_finite() && *n >= 0.0).unwrap_or(0.0) as u64;
            note_history(host, format!("{kind} {index} {next_url}"));
        }
    }
    Ok(Value::Undefined)
}

/// Session-history notes travel to the page as console messages of this level; the page takes them out.
pub const HISTORY_LEVEL: &str = "anvil:history";

fn note_history(host: &Host, text: String) {
    let mut log = host.console.borrow_mut();
    if log.len() >= MAX_CONSOLE {
        log.drain(..MAX_CONSOLE / 10);
    }
    log.push(ConsoleMessage { level: HISTORY_LEVEL.into(), text });
}

/// `history.go(delta)`: the page moves through its session history on its next turn.
pub fn history_go(host: &Host, args: &[Value]) -> Result<Value> {
    let d = match arg(args, 0, "history_go")? {
        Value::Num(n) if n.is_finite() => n.trunc().clamp(-1e6, 1e6) as i64,
        _ => return Err(Error::new(ErrorKind::Script, "history_go: argument 0 must be a finite number")),
    };
    note_history(host, format!("go {d}"));
    Ok(Value::Undefined)
}

type DialogFn = Arc<dyn Fn(&Dialog) -> DialogAnswer + Send + Sync>;
thread_local! {
    /// Dialog handlers by `Host` address. Ops only see `&Host`, and a page lives on one thread.
    static DIALOGS: std::cell::RefCell<std::collections::HashMap<usize, DialogFn>> = Default::default();
}
fn host_key(host: &Host) -> usize { host as *const Host as usize }

/// Who answers this host's `alert`, `confirm` and `prompt`; None removes the handler.
pub fn set_dialog_handler(host: &Host, handler: Option<DialogHandler>) {
    DIALOGS.with(|d| {
        let mut d = d.borrow_mut();
        match handler { Some(h) => { d.insert(host_key(host), h); } None => { d.remove(&host_key(host)); } }
    });
}

/// `dialog(kind, message, default)`: waits for the handler. Without one, alert returns, confirm is
/// false and prompt is null, as if dismissed. Returns a bool, or for prompt a string or null.
pub fn dialog(host: &Host, args: &[Value]) -> Result<Value> {
    let kind = match arg_str(args, 0, "dialog")? {
        "alert" => DialogKind::Alert,
        "confirm" => DialogKind::Confirm,
        "prompt" => DialogKind::Prompt,
        "beforeunload" => DialogKind::BeforeUnload,
        other => return Err(Error::new(ErrorKind::Script, format!("dialog: unknown kind {other:?}"))),
    };
    let cap = |s: &str| s.chars().take(10_000).collect::<String>();
    let d = Dialog {
        kind,
        message: cap(args.get(1).and_then(|v| v.as_str()).unwrap_or("")),
        default_prompt: cap(args.get(2).and_then(|v| v.as_str()).unwrap_or("")),
        url: host.url.borrow().clone(),
    };
    let handler = DIALOGS.with(|m| m.borrow().get(&host_key(host)).cloned());
    let answer = match handler {
        Some(h) => h(&d),
        None => DialogAnswer { accept: kind == DialogKind::Alert, text: None },
    };
    Ok(match kind {
        DialogKind::Prompt if answer.accept => Value::Str(answer.text.unwrap_or(d.default_prompt)),
        DialogKind::Prompt => Value::Null,
        _ => Value::Bool(answer.accept),
    })
}

pub fn viewport(host: &Host, _args: &[Value]) -> Result<Value> {
    let v = host.view.get();
    let mut m = BTreeMap::new();
    m.insert("width".into(), Value::Num(v.width as f64));
    m.insert("height".into(), Value::Num(v.height as f64));
    m.insert("scale".into(), Value::Num(v.scale as f64));
    Ok(Value::Map(m))
}

pub fn scroll(host: &Host, _args: &[Value]) -> Result<Value> {
    let p = host.scroll.get();
    let mut m = BTreeMap::new();
    m.insert("x".into(), Value::Num(p.x as f64));
    m.insert("y".into(), Value::Num(p.y as f64));
    Ok(Value::Map(m))
}

pub fn scroll_to(host: &Host, args: &[Value]) -> Result<Value> {
    let mut x = arg_f64(args, 0, "scroll_to")?.max(0.0);
    let mut y = arg_f64(args, 1, "scroll_to")?.max(0.0);
    // Clone geometry handle and drop RefCell borrow before invoking trait method.
    let geom = host.geometry.borrow().clone();
    if let Some(g) = geom {
        let size = g.page_size();
        let view = host.view.get();
        let max_x = ((size.w - view.width).max(0.0)) as f64;
        let max_y = ((size.h - view.height).max(0.0)) as f64;
        x = x.min(max_x);
        y = y.min(max_y);
    }
    host.scroll.set(Point {
        x: x as f32,
        y: y as f32,
    });
    Ok(Value::Undefined)
}

pub fn page_size(host: &Host, _args: &[Value]) -> Result<Value> {
    let geom = host.geometry.borrow().clone();
    let s = geom.map(|g| g.page_size()).unwrap_or_default();
    let mut m = BTreeMap::new();
    m.insert("w".into(), Value::Num(s.w as f64));
    m.insert("h".into(), Value::Num(s.h as f64));
    Ok(Value::Map(m))
}

pub fn rect(host: &Host, args: &[Value]) -> Result<Value> {
    let id = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "rect")?
    };
    let geom = host.geometry.borrow().clone();
    let Some(r) = geom.and_then(|g| g.bounds(id)) else {
        return Ok(Value::Null);
    };
    let mut m = BTreeMap::new();
    m.insert("x".into(), Value::Num(r.x as f64));
    m.insert("y".into(), Value::Num(r.y as f64));
    m.insert("w".into(), Value::Num(r.w as f64));
    m.insert("h".into(), Value::Num(r.h as f64));
    Ok(Value::Map(m))
}

pub fn computed(host: &Host, args: &[Value]) -> Result<Value> {
    let prop = arg_str(args, 1, "computed")?;
    let id = {
        let doc = host.doc.borrow();
        arg_node(&doc, args, 0, "computed")?
    };
    let geom = host.geometry.borrow().clone();
    Ok(geom
        .and_then(|g| g.computed(id, prop))
        .map(Value::Str)
        .unwrap_or(Value::Null))
}

pub fn from_point(host: &Host, args: &[Value]) -> Result<Value> {
    let x = arg_f64(args, 0, "from_point")? as f32;
    let y = arg_f64(args, 1, "from_point")? as f32;
    let geom = host.geometry.borrow().clone();
    Ok(opt_node_val(
        geom.and_then(|g| g.element_from_point(Point { x, y })),
    ))
}

pub fn media(host: &Host, args: &[Value]) -> Result<Value> {
    let q = arg_str(args, 0, "media")?;
    Ok(Value::Bool(anvil_css::media_matches(q, host.view.get())))
}

fn storage_area<'a>(
    host: &'a Host,
    args: &[Value],
    op: &str,
) -> Result<&'a std::cell::RefCell<std::collections::HashMap<String, String>>> {
    match arg_str(args, 0, op)? {
        "local" => Ok(&host.local_storage),
        "session" => Ok(&host.session_storage),
        other => Err(Error::new(
            ErrorKind::Script,
            format!("{op}: invalid storage area '{other}' (expected 'local' or 'session')"),
        )),
    }
}

pub fn storage_get(host: &Host, args: &[Value]) -> Result<Value> {
    let area = storage_area(host, args, "storage_get")?;
    let key = arg_str(args, 1, "storage_get")?;
    Ok(area
        .borrow()
        .get(key)
        .map(|v| Value::Str(v.clone()))
        .unwrap_or(Value::Null))
}

pub fn storage_set(host: &Host, args: &[Value]) -> Result<Value> {
    let area = storage_area(host, args, "storage_set")?;
    let key = arg_str(args, 1, "storage_set")?;
    let value = arg_str(args, 2, "storage_set")?;
    let mut map = area.borrow_mut();

    let current: usize = map
        .iter()
        .fold(0usize, |acc, (k, v)| acc.saturating_add(k.len()).saturating_add(v.len()));
    let old_entry = map
        .get(key)
        .map(|v| key.len().saturating_add(v.len()))
        .unwrap_or(0);
    let new_entry = key.len().saturating_add(value.len());
    let next_total = current.saturating_sub(old_entry).saturating_add(new_entry);
    if next_total > STORAGE_LIMIT_BYTES {
        return Err(Error::new(
            ErrorKind::Memory,
            "QuotaExceededError: storage quota exceeded (5 MB limit)",
        ));
    }
    map.insert(key.to_string(), value.to_string());
    Ok(Value::Undefined)
}

pub fn storage_remove(host: &Host, args: &[Value]) -> Result<Value> {
    let area = storage_area(host, args, "storage_remove")?;
    let key = arg_str(args, 1, "storage_remove")?;
    area.borrow_mut().remove(key);
    Ok(Value::Undefined)
}

pub fn storage_clear(host: &Host, args: &[Value]) -> Result<Value> {
    let area = storage_area(host, args, "storage_clear")?;
    area.borrow_mut().clear();
    Ok(Value::Undefined)
}

pub fn storage_keys(host: &Host, args: &[Value]) -> Result<Value> {
    let area = storage_area(host, args, "storage_keys")?;
    let mut keys: Vec<String> = area.borrow().keys().cloned().collect();
    keys.sort();
    Ok(Value::List(keys.into_iter().map(Value::Str).collect()))
}

pub fn random_bytes(_host: &Host, args: &[Value]) -> Result<Value> {
    let n = arg_u32(args, 0, "random_bytes")? as usize;
    let buf = encoding::random_bytes(n)?;
    Ok(Value::Bytes(Arc::new(buf)))
}

pub fn digest(_host: &Host, args: &[Value]) -> Result<Value> {
    let alg = arg_str(args, 0, "digest")?;
    let bytes = arg_bytes(args, 1, "digest")?;
    let out = encoding::digest(alg, &bytes)?;
    Ok(Value::Bytes(Arc::new(out)))
}

pub fn text_encode(_host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "text_encode")?;
    Ok(Value::Bytes(Arc::new(s.as_bytes().to_vec())))
}

pub fn text_decode(_host: &Host, args: &[Value]) -> Result<Value> {
    let bytes = arg_bytes(args, 0, "text_decode")?;
    let label = arg_opt_str(args, 1, "text_decode")?.unwrap_or("utf-8");
    let fatal = arg_opt_bool(args, 2, false, "text_decode")?;
    let ignore_bom = arg_opt_bool(args, 3, false, "text_decode")?;
    Ok(Value::Str(encoding::text_decode(
        &bytes, label, fatal, ignore_bom,
    )?))
}

pub fn atob(_host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "atob")?;
    Ok(Value::Str(encoding::atob(s)?))
}

pub fn btoa(_host: &Host, args: &[Value]) -> Result<Value> {
    let s = arg_str(args, 0, "btoa")?;
    Ok(Value::Str(encoding::btoa(s)?))
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use anvil_dom::Document;

    struct NoFetch;
    impl Fetcher for NoFetch {
        fn fetch(&self, _req: Request, done: FetchCallback) { done(Err(Error::new(ErrorKind::Unsupported, "none"))) }
    }
    fn host() -> Rc<Host> { Host::new(Document::new(), "https://a.test/start", Viewport::default(), Arc::new(NoFetch)) }
    fn s(v: &str) -> Value { Value::Str(v.into()) }

    #[test]
    fn dialogs_without_a_handler_are_dismissed() {
        let h = host();
        assert_eq!(dialog(&h, &[s("alert"), s("hi")]).unwrap(), Value::Bool(true));
        assert_eq!(dialog(&h, &[s("confirm"), s("ok?")]).unwrap(), Value::Bool(false));
        assert_eq!(dialog(&h, &[s("prompt"), s("name?"), s("x")]).unwrap(), Value::Null);
        assert!(dialog(&h, &[s("bogus")]).is_err());
    }

    #[test]
    fn dialogs_wait_for_the_handler_of_their_own_host() {
        let a = host();
        let b = host();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        set_dialog_handler(&a, Some(Arc::new(move |d: &Dialog| {
            log.lock().unwrap().push((d.kind, d.message.clone(), d.default_prompt.clone(), d.url.clone()));
            DialogAnswer { accept: true, text: if d.kind == DialogKind::Prompt { Some("typed".into()) } else { None } }
        })));
        assert_eq!(dialog(&a, &[s("confirm"), s("sure?")]).unwrap(), Value::Bool(true));
        assert_eq!(dialog(&a, &[s("prompt"), s("name?"), s("def")]).unwrap(), s("typed"));
        // Another page on the same thread is not answered by a's handler.
        assert_eq!(dialog(&b, &[s("confirm"), s("other")]).unwrap(), Value::Bool(false));
        let got = seen.lock().unwrap().clone();
        assert_eq!(got.len(), 2);
        assert_eq!(got[1], (DialogKind::Prompt, "name?".into(), "def".into(), "https://a.test/start".into()));
        // Accepting a prompt without text gives its default.
        set_dialog_handler(&a, Some(Arc::new(|_: &Dialog| DialogAnswer { accept: true, text: None })));
        assert_eq!(dialog(&a, &[s("prompt"), s("q"), s("def")]).unwrap(), s("def"));
        set_dialog_handler(&a, None);
        assert_eq!(dialog(&a, &[s("confirm"), s("gone")]).unwrap(), Value::Bool(false));
    }

    #[test]
    fn history_notes_reach_the_page() {
        let h = host();
        history_set(&h, &[s("/two"), s("push"), Value::Num(1.0)]).unwrap();
        history_set(&h, &[s("/three"), s("replace"), Value::Num(1.0)]).unwrap();
        history_set(&h, &[s("/plain")]).unwrap();
        history_go(&h, &[Value::Num(-1.0)]).unwrap();
        assert!(history_go(&h, &[Value::Num(f64::NAN)]).is_err());
        let notes: Vec<String> = h.console.borrow().iter().filter(|m| m.level == HISTORY_LEVEL).map(|m| m.text.clone()).collect();
        assert_eq!(notes, vec!["push 1 https://a.test/two", "replace 1 https://a.test/three", "go -1"]);
        assert_eq!(*h.url.borrow(), "https://a.test/plain");
    }
}
