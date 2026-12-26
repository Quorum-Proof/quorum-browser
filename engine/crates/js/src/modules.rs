//! ES modules: resolution, the module map, static graph loading, `import()`
//! and `import.meta`.
use crate::errors::describe;
use crate::state::State;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

thread_local! {
    static PREFETCH_URLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn take_prefetch_urls() -> Vec<String> {
    PREFETCH_URLS.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

struct PrefetchGuard;
impl Drop for PrefetchGuard {
    fn drop(&mut self) {
        PREFETCH_URLS.with(|q| q.borrow_mut().clear());
    }
}

pub fn resolve_in(state: &State, base: &str, spec: &str) -> Result<String, String> {
    match state.import_map.borrow().lookup(base, spec) {
        Some(Some(url)) => Ok(url),
        Some(None) => Err(format!("Failed to resolve module specifier \"{spec}\": the import map gives it no usable URL")),
        None => resolve(base, spec),
    }
}

pub fn resolve(base: &str, spec: &str) -> Result<String, String> {
    if let Ok(u) = url::Url::parse(spec) { return Ok(u.into()); }
    if spec.starts_with('/') || spec.starts_with("./") || spec.starts_with("../") {
        let b = url::Url::parse(base).map_err(|_| format!("cannot resolve \"{spec}\" against \"{base}\""))?;
        return b.join(spec).map(String::from).map_err(|e| format!("cannot resolve \"{spec}\": {e}"));
    }
    Err(format!(
        "Failed to resolve module specifier \"{spec}\": relative references must start with \"/\", \"./\" or \"../\""
    ))
}

pub fn state(scope: &v8::PinScope) -> Option<Rc<State>> { scope.get_slot::<Rc<State>>().cloned() }

pub fn url_of<'s>(scope: &v8::PinScope<'s, '_>, state: &State, m: v8::Local<'s, v8::Module>) -> Option<String> {
    let urls = state.module_urls.borrow();
    let list = urls.get(&m.get_identity_hash().get())?;
    list.iter().find(|(g, _)| v8::Local::new(scope, g) == m).map(|(_, u)| u.clone())
}

pub fn origin<'s>(scope: &v8::PinScope<'s, '_>, url: &str, is_module: bool) -> Option<v8::ScriptOrigin<'s>> {
    origin_at(scope, url, is_module, 0)
}

pub fn origin_at<'s>(scope: &v8::PinScope<'s, '_>, url: &str, is_module: bool, line: i32) -> Option<v8::ScriptOrigin<'s>> {
    let name = v8::String::new(scope, url)?;
    Some(v8::ScriptOrigin::new(scope, name.into(), line, 0, false, 0, None, false, false, is_module, None))
}

/// Compiles a module and records its URL. `canonical` also puts it in the URL map.
pub fn compile<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state: &State,
    source: &str,
    url: &str,
    canonical: bool,
) -> Result<v8::Local<'s, v8::Module>, String> {
    let m = {
        v8::tc_scope!(let tc, scope);
        let code = v8::String::new(tc, source).ok_or("module source too long")?;
        let origin = origin(tc, url, true).ok_or("bad module URL")?;
        let mut src = v8::script_compiler::Source::new(code, Some(&origin));
        match v8::script_compiler::compile_module(tc, &mut src) {
            Some(m) => v8::Global::new(tc, m),
            None => return Err(caught(tc)),
        }
    };
    let m = v8::Local::new(scope, &m);
    let g = v8::Global::new(scope, m);
    state.module_urls.borrow_mut().entry(m.get_identity_hash().get()).or_default().push((g.clone(), url.to_string()));
    if canonical { state.modules.borrow_mut().entry(url.to_string()).or_insert(g); }
    Ok(m)
}

fn caught(tc: &mut v8::PinnedRef<v8::TryCatch<v8::HandleScope>>) -> String {
    if tc.has_terminated() { return "terminated".into(); }
    let exc = tc.exception();
    let msg = tc.message();
    match exc {
        Some(e) => describe(tc, e, msg),
        None => "unknown error".into(),
    }
}

/// The canonical module for a URL, loading and compiling it the first time.
pub fn get_or_load<'s>(scope: &mut v8::PinScope<'s, '_>, state: &State, url: &str) -> Result<v8::Local<'s, v8::Module>, String> {
    if let Some(g) = state.modules.borrow().get(url) { return Ok(v8::Local::new(scope, g)); }
    let loader = state.loader.borrow().clone().ok_or_else(|| format!("no module loader to fetch {url}"))?;
    let t0 = Instant::now();
    let source = loader(url).map_err(|e| format!("failed to load module {url}: {}", e.message))?;
    state.module_fetch_calls.set(state.module_fetch_calls.get() + 1);
    state.module_fetch_ns.set(state.module_fetch_ns.get() + t0.elapsed().as_nanos() as u64);
    // The loader may have re-entered and compiled it.
    if let Some(g) = state.modules.borrow().get(url) { return Ok(v8::Local::new(scope, g)); }
    compile(scope, state, &source, url, true)
}

/// Fetches every module the graph under `root` needs, each URL once, streaming newly discovered
/// transitive imports into `PREFETCH_URLS` as soon as each module compiles so sibling and child
/// fetches overlap concurrently.
pub fn load_graph<'s>(scope: &mut v8::PinScope<'s, '_>, state: &State, root: v8::Local<'s, v8::Module>, root_url: &str) -> Result<(), String> {
    let _guard = PrefetchGuard;
    let mut queue = std::collections::VecDeque::new();
    let mut seen = std::collections::HashSet::new();
    seen.insert(root_url.to_string());

    let collect_deps = |scope: &mut v8::PinScope<'s, '_>,
                        m: v8::Local<'s, v8::Module>,
                        url: &str,
                        seen: &mut std::collections::HashSet<String>,
                        queue: &mut std::collections::VecDeque<String>,
                        skip_first_prefetch: bool| -> Result<(), String> {
        let reqs = m.get_module_requests();
        let mut added = Vec::new();
        for i in 0..reqs.length() {
            let Some(d) = reqs.get(scope, i) else { continue };
            let Ok(req) = v8::Local::<v8::ModuleRequest>::try_from(d) else { continue };
            let spec = req.get_specifier().to_rust_string_lossy(scope);
            let dep_url = resolve_in(state, url, &spec).map_err(|e| format!("{e} (imported from {url})"))?;
            if !seen.insert(dep_url.clone()) { continue; }
            queue.push_back(dep_url.clone());
            added.push(dep_url);
        }
        if !added.is_empty() {
            let mods = state.modules.borrow();
            let mut uncached = added.into_iter().filter(|u| !mods.contains_key(u));
            if skip_first_prefetch {
                let _ = uncached.next();
            }
            PREFETCH_URLS.with(|q| q.borrow_mut().extend(uncached));
        }
        Ok(())
    };

    collect_deps(scope, root, root_url, &mut seen, &mut queue, true)?;
    while let Some(dep_url) = queue.pop_front() {
        let dep = get_or_load(scope, state, &dep_url)?;
        if dep.get_status() == v8::ModuleStatus::Uninstantiated {
            collect_deps(scope, dep, &dep_url, &mut seen, &mut queue, false)?;
        }
    }
    Ok(())
}

pub fn resolve_callback<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    _attrs: v8::Local<'s, v8::FixedArray>,
    referrer: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    let state = state(scope)?;
    let spec = specifier.to_rust_string_lossy(scope);
    let base = url_of(scope, &state, referrer).unwrap_or_default();
    let found = resolve_in(&state, &base, &spec).and_then(|u| {
        state.modules.borrow().get(&u).map(|g| v8::Local::new(scope, g)).ok_or(format!("module {u} was not loaded"))
    });
    match found {
        Ok(m) => Some(m),
        Err(e) => {
            let msg = v8::String::new(scope, &e)?;
            let exc = v8::Exception::type_error(scope, msg);
            scope.throw_exception(exc);
            None
        }
    }
}

pub unsafe extern "C" fn import_meta(context: v8::Local<v8::Context>, module: v8::Local<v8::Module>, meta: v8::Local<v8::Object>) {
    v8::callback_scope!(unsafe scope, context);
    v8::scope!(let scope, scope);
    let Some(state) = state(scope) else { return };
    let url = url_of(scope, &state, module).unwrap_or_default();
    if let (Some(k), Some(v)) = (v8::String::new(scope, "url"), v8::String::new(scope, &url)) {
        meta.create_data_property(scope, k.into(), v.into());
    }
}

pub fn dynamic_import<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _options: v8::Local<'s, v8::Data>,
    resource_name: v8::Local<'s, v8::Value>,
    specifier: v8::Local<'s, v8::String>,
    _attrs: v8::Local<'s, v8::FixedArray>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let resolver = v8::PromiseResolver::new(scope)?;
    let promise = resolver.get_promise(scope);
    let Some(state) = state(scope) else { return Some(promise) };
    let spec = specifier.to_rust_string_lossy(scope);
    let mut base = if resource_name.is_string() { resource_name.to_rust_string_lossy(scope) } else { String::new() };
    if url::Url::parse(&base).is_err() { base = state.default_base.borrow().clone(); }

    let url = match resolve_in(&state, &base, &spec) {
        Ok(u) => u,
        Err(e) => {
            let msg = v8::String::new(scope, &e)?;
            let exc = v8::Exception::type_error(scope, msg);
            resolver.reject(scope, exc);
            return Some(promise);
        }
    };
    // Settled when the running task ends (`settle_imports`), as the spec allows: the imports
    // a task starts are then fetched side by side instead of one after another.
    if !state.modules.borrow().contains_key(&url) {
        PREFETCH_URLS.with(|q| q.borrow_mut().push(url.clone()));
    }
    state.pending_imports.borrow_mut().push((v8::Global::new(scope, resolver), url));
    Some(promise)
}

/// Loads, links and runs the modules of queued `import()` calls and settles their promises.
/// False if script execution was terminated meanwhile.
pub fn settle_imports(scope: &mut v8::PinScope<'_, '_>, state: &State) -> bool {
    let batch = std::mem::take(&mut *state.pending_imports.borrow_mut());
    for (resolver, url) in batch {
        v8::scope!(let scope, scope);
        let resolver = v8::Local::new(scope, &resolver);
        if !settle_one(scope, state, resolver, &url) {
            return false;
        }
    }
    true
}

fn settle_one<'s>(scope: &mut v8::PinScope<'s, '_>, state: &State, resolver: v8::Local<'s, v8::PromiseResolver>, url: &str) -> bool {
    let outcome: Result<v8::Local<v8::Module>, String> = (|| {
        let m = get_or_load(scope, state, url)?;
        if m.get_status() == v8::ModuleStatus::Uninstantiated {
            load_graph(scope, state, m, url)?;
        }
        Ok(m)
    })();
    let m = match outcome {
        Ok(m) => m,
        Err(e) => {
            if let Some(msg) = v8::String::new(scope, &e) {
                let exc = v8::Exception::type_error(scope, msg);
                resolver.reject(scope, exc);
            }
            return true;
        }
    };
    v8::tc_scope!(let tc, scope);
    if m.get_status() == v8::ModuleStatus::Uninstantiated && m.instantiate_module(tc, resolve_callback).is_none() {
        if tc.has_terminated() { return false; }
        let exc = tc.exception().unwrap_or_else(|| v8::undefined(tc).into());
        tc.reset();
        resolver.reject(tc, exc);
        return true;
    }
    if m.get_status() == v8::ModuleStatus::Errored {
        let exc = m.get_exception();
        resolver.reject(tc, exc);
        return true;
    }
    let Some(done) = m.evaluate(tc) else {
        if tc.has_terminated() { return false; }
        let exc = tc.exception().unwrap_or_else(|| v8::undefined(tc).into());
        tc.reset();
        resolver.reject(tc, exc);
        return true;
    };
    let ns = m.get_module_namespace();
    match v8::Local::<v8::Promise>::try_from(done) {
        Ok(p) => match p.state() {
            v8::PromiseState::Fulfilled => { resolver.resolve(tc, ns); }
            v8::PromiseState::Rejected => { p.mark_as_handled(); let r = p.result(tc); resolver.reject(tc, r); }
            v8::PromiseState::Pending => {
                // Top-level await: resolve with the namespace once evaluation settles.
                let f = v8::Function::builder(|_: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>| {
                    rv.set(args.data());
                })
                .data(ns)
                .build(tc);
                match f.and_then(|f| p.then(tc, f)) {
                    Some(chained) => { resolver.resolve(tc, chained.into()); }
                    None => return !tc.has_terminated(),
                }
            }
        },
        Err(_) => { resolver.resolve(tc, ns); }
    }
    true
}
