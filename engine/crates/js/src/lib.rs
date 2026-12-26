//! Script engine (V8) behind a small wall: no V8 type leaves this crate.
use anvil_types::*;
use std::rc::Rc;
use std::sync::atomic::Ordering;

mod convert;
mod errors;
mod limits;
mod import_map;
mod modules;
mod state;

mod snapshot_meta {
    include!(concat!(env!("OUT_DIR"), "/webapi_snapshot_meta.rs"));
    pub static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/webapi_snapshot.bin"));
}

#[inline]
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

use convert::ConvError;
use errors::describe;
use limits::{HeapGuard, Watchdog};
use state::{OpEntry, State};
use std::sync::OnceLock;
use std::time::Instant;

#[inline]
fn profile_mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("ANVIL_PROFILE").ok().as_deref() {
        Some("2") | Some("timers") | Some("verbose") => 2,
        Some(v) if !v.is_empty() && v != "0" => 1,
        _ => 0,
    })
}

/// A native function scripts call as `__anvil.name(...)`. An `Err` is thrown as a JS Error.
pub type Op = Rc<dyn Fn(&[Value]) -> Result<Value>>;
/// Loads a module's source for `import`, given its absolute URL.
pub type ModuleLoader = Rc<dyn Fn(&str) -> Result<String>>;
#[derive(Debug, Clone)]
pub struct RuntimeConfig { pub max_heap_mb: usize, /** one script or callback may run this long */ pub max_task_ms: u64 }
impl Default for RuntimeConfig { fn default() -> Self { Self { max_heap_mb: 512, max_task_ms: 15_000 } } }

/// Pending sibling ES module URLs queued by `load_graph` so a concurrent loader can prefetch them.
pub fn take_module_prefetch_urls() -> Vec<String> {
    modules::take_prefetch_urls()
}

/// Starts V8 once per process. `Runtime::new` calls it; call it yourself before
/// spawning threads that will make runtimes (on CPUs with memory protection
/// keys, threads made before V8 starts cannot run scripts).
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        v8::V8::initialize_platform(v8::new_default_platform(0, false).make_shared());
        v8::V8::initialize();
    });
}

enum SnapState {
    /// Collecting prefix scripts that match `snapshot_meta::SNAP_SCRIPTS` before materializing
    /// either the prebuilt WebAPI context (if all match) or a bare context (if anything diverges).
    Pending(Vec<(String, String)>),
    Ready,
}

/// One isolate with one context. Not `Send`: it lives on the thread that made it.
/// Runtimes on one thread may be made and dropped in any order.
pub struct Runtime {
    context: Option<v8::Global<v8::Context>>,
    anvil: Option<v8::Global<v8::Object>>,
    ops_attached: usize,
    snap: SnapState,
    used_snapshot: bool,
    state: Rc<State>,
    isolate: v8::SharedIsolate,
    handle: v8::IsolateHandle,
    watchdog: Watchdog,
    /// Read by the near-heap-limit callback; must outlive the isolate.
    heap: Box<HeapGuard>,
    config: RuntimeConfig,
    depth: std::cell::Cell<u32>,
}

/// Locks the isolate and opens a handle scope inside the context.
macro_rules! enter {
    ($self:ident, $scope:ident) => {
        let mut locker = $self.isolate.lock();
        v8::scope!(let hs, &mut *locker);
        let ctx = v8::Local::new(hs, $self.context.as_ref().expect("context"));
        let $scope = &mut v8::ContextScope::new(hs, ctx);
    };
}

fn script_err(m: impl Into<String>) -> Error { Error::new(ErrorKind::Script, m) }

fn attach_pending_ops_in<'s>(state: &State, ops_attached: &mut usize, scope: &mut v8::PinScope<'s, '_>, anvil: v8::Local<'s, v8::Object>) {
    let ops = state.ops.borrow();
    let total = ops.len();
    if *ops_attached >= total { return; }
    for entry in &ops[*ops_attached..total] {
        let ptr = &**entry as *const OpEntry as *mut std::ffi::c_void;
        let ext = v8::External::new(scope, ptr);
        let Some(key) = v8::String::new(scope, &entry.name) else { continue };
        let Some(f) = v8::Function::builder(op_callback).data(ext.into()).build(scope) else { continue };
        f.set_name(key);
        anvil.set(scope, key.into(), f.into());
    }
    *ops_attached = total;
}

fn add_blank_window<'s>(scope: &mut v8::PinScope<'s, '_>, anvil: v8::Local<'s, v8::Object>) {
    let Some(key) = v8::String::new(scope, "blank_window") else { return };
    if let Some(create) = v8::Function::new(scope, blank_window) { anvil.set(scope, key.into(), create.into()); }
}

impl Runtime {
    pub fn new(config: RuntimeConfig) -> Result<Self> {
        init();
        let max = config.max_heap_mb.max(8) << 20;
        let mut params = v8::CreateParams::default().heap_limits(0, max);
        let has_snap = snapshot_meta::HAS_SNAPSHOT && !snapshot_meta::BLOB.is_empty();
        if has_snap {
            params = params.snapshot_blob(v8::StartupData::from(snapshot_meta::BLOB));
        }
        let mut isolate = v8::Isolate::new(params);
        let handle = isolate.thread_safe_handle();
        let heap = Box::new(HeapGuard { handle: handle.clone(), hit: Default::default() });
        isolate.add_near_heap_limit_callback(limits::near_heap_limit, &*heap as *const HeapGuard as *mut _);
        isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
        isolate.set_promise_reject_callback(promise_reject_cb);
        isolate.add_message_listener(message_cb);
        isolate.set_capture_stack_trace_for_uncaught_exceptions(true, 16);
        isolate.set_host_import_module_dynamically_callback(modules::dynamic_import);
        isolate.set_host_initialize_import_meta_object_callback(modules::import_meta);
        let state = Rc::new(State::default());
        isolate.set_slot(state.clone());
        let isolate = match unsafe { isolate.try_into_shared() } {
            Ok(i) => i,
            Err(e) => {
                let kind = e.kind();
                let _ = e.into_isolate();
                return Err(Error::new(ErrorKind::Other, format!("cannot share isolate: {kind}")));
            }
        };
        let watchdog = Watchdog::new(handle.clone());
        if !watchdog.running() { return Err(Error::new(ErrorKind::Other, "could not start the watchdog thread")); }
        Ok(Self {
            context: None,
            anvil: None,
            ops_attached: 0,
            snap: if has_snap && !snapshot_meta::SNAP_SCRIPTS.is_empty() {
                SnapState::Pending(Vec::new())
            } else {
                SnapState::Ready
            },
            used_snapshot: false,
            state,
            isolate,
            handle,
            watchdog,
            heap,
            config,
            depth: Default::default(),
        })
    }

    #[doc(hidden)]
    pub fn used_snapshot(&self) -> bool { self.used_snapshot }

    fn materialize_webapi_snapshot(&mut self) -> Result<()> {
        let (context, anvil) = {
            let mut locker = self.isolate.lock();
            v8::scope!(let hs, &mut *locker);
            let ctx = v8::Context::from_snapshot(hs, snapshot_meta::WEBAPI_CTX_INDEX, Default::default())
                .ok_or_else(|| Error::new(ErrorKind::Other, "failed to deserialize WebAPI V8 snapshot"))?;
            let scope = &mut v8::ContextScope::new(hs, ctx);
            let key = v8::String::new(scope, "__anvil").unwrap();
            let anvil = ctx
                .global(scope)
                .get(scope, key.into())
                .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
                .unwrap_or_else(|| {
                    let obj = v8::Object::new(scope);
                    ctx.global(scope).set(scope, key.into(), obj.into());
                    obj
                });
            add_blank_window(scope, anvil);
            attach_pending_ops_in(&self.state, &mut self.ops_attached, scope, anvil);
            (v8::Global::new(scope, ctx), v8::Global::new(scope, anvil))
        };
        self.context = Some(context);
        self.anvil = Some(anvil);
        self.used_snapshot = true;
        Ok(())
    }

    fn materialize_bare(&mut self) {
        if self.context.is_some() { return; }
        let (context, anvil) = {
            let mut locker = self.isolate.lock();
            v8::scope!(let hs, &mut *locker);
            let ctx = v8::Context::new(hs, Default::default());
            let scope = &mut v8::ContextScope::new(hs, ctx);
            let anvil = v8::Object::new(scope);
            let key = v8::String::new(scope, "__anvil").unwrap();
            ctx.global(scope).set(scope, key.into(), anvil.into());
            add_blank_window(scope, anvil);
            attach_pending_ops_in(&self.state, &mut self.ops_attached, scope, anvil);
            (v8::Global::new(scope, ctx), v8::Global::new(scope, anvil))
        };
        self.context = Some(context);
        self.anvil = Some(anvil);
    }

    fn ensure_context(&mut self) -> Result<()> {
        if self.context.is_some() {
            if self.ops_attached < self.state.ops.borrow().len() {
                let mut locker = self.isolate.lock();
                v8::scope!(let hs, &mut *locker);
                let ctx = v8::Local::new(hs, self.context.as_ref().expect("context"));
                let scope = &mut v8::ContextScope::new(hs, ctx);
                let anvil = v8::Local::new(scope, self.anvil.as_ref().expect("anvil"));
                attach_pending_ops_in(&self.state, &mut self.ops_attached, scope, anvil);
            }
            return Ok(());
        }
        let replay = match std::mem::replace(&mut self.snap, SnapState::Ready) {
            SnapState::Pending(buf) => buf,
            SnapState::Ready => Vec::new(),
        };
        self.materialize_bare();
        for (url, src) in replay {
            self.eval_live(&src, &url)?;
        }
        Ok(())
    }

    pub fn register_op(&mut self, name: &str, op: Op) {
        {
            let mut ops = self.state.ops.borrow_mut();
            ops.push(Box::new(OpEntry {
                name: name.into(),
                op,
                calls: Default::default(),
                ns: Default::default(),
                max_ns: Default::default(),
            }));
        }
        if self.context.is_some() {
            let mut locker = self.isolate.lock();
            v8::scope!(let hs, &mut *locker);
            let ctx = v8::Local::new(hs, self.context.as_ref().expect("context"));
            let scope = &mut v8::ContextScope::new(hs, ctx);
            let anvil = v8::Local::new(scope, self.anvil.as_ref().expect("anvil"));
            attach_pending_ops_in(&self.state, &mut self.ops_attached, scope, anvil);
        }
    }

    pub fn set_module_loader(&mut self, loader: ModuleLoader) { *self.state.loader.borrow_mut() = Some(loader); }

    /// Adds a `<script type="importmap">`. Names already mapped keep their first meaning.
    pub fn add_import_map(&mut self, json: &str, base_url: &str) -> Result<()> {
        self.state.import_map.borrow_mut().add(json, base_url).map_err(|m| Error::new(ErrorKind::Script, m))
    }

    /// Classic script. The value of the last expression comes back; promises are not awaited.
    /// Results convert like JSON: a function or symbol becomes `Undefined` or is left out.
    pub fn eval(&mut self, source: &str, url: &str) -> Result<Value> {
        let snap_hit = match &self.snap {
            SnapState::Pending(buf) => {
                let idx = buf.len();
                idx < snapshot_meta::SNAP_SCRIPTS.len()
                    && url == snapshot_meta::SNAP_SCRIPTS[idx].0
                    && fnv1a64(source.as_bytes()) == snapshot_meta::SNAP_SCRIPTS[idx].1
            }
            SnapState::Ready => false,
        };
        if snap_hit {
            let t0 = (profile_mode() > 0).then(Instant::now);
            self.set_base(url);
            let complete = match &mut self.snap {
                SnapState::Pending(buf) => {
                    if buf.len() + 1 == snapshot_meta::SNAP_SCRIPTS.len() {
                        buf.clear();
                        true
                    } else {
                        buf.push((url.to_string(), source.to_string()));
                        false
                    }
                }
                SnapState::Ready => false,
            };
            if complete {
                self.snap = SnapState::Ready;
                self.materialize_webapi_snapshot()?;
            }
            if let Some(t0) = t0 {
                let dt = t0.elapsed().as_nanos() as u64;
                self.state.eval_calls.set(self.state.eval_calls.get() + 1);
                self.state.eval_ns.set(self.state.eval_ns.get() + dt);
            }
            return Ok(Value::Undefined);
        }
        self.ensure_context()?;
        self.eval_live(source, url)
    }

    fn eval_live(&mut self, source: &str, url: &str) -> Result<Value> {
        let t0 = (profile_mode() > 0).then(Instant::now);
        self.set_base(url);
        enter!(self, scope);
        self.begin();
        let r = {
            v8::tc_scope!(let tc, scope);
            let run = compile_script(tc, source, url, 0).and_then(|s| s.run(tc));
            match run {
                Some(v) => self.convert_result(tc, v),
                None => Err(self.caught(tc)),
            }
        };
        let out = self.finish(scope, r);
        if let Some(t0) = t0 {
            let dt = t0.elapsed().as_nanos() as u64;
            self.state.eval_calls.set(self.state.eval_calls.get() + 1);
            self.state.eval_ns.set(self.state.eval_ns.get() + dt);
            if dt >= 20_000_000 {
                eprintln!("[anvil-profile] eval {url} ({} bytes): {:.1}ms", source.len(), dt as f64 / 1e6);
            }
        }
        out
    }

    /// Runs as an async expression and pumps microtasks; pending promises return `Err(Timeout)`.
    /// The pump cannot reach this runtime; use `eval_await_with` to dispatch while waiting.
    pub fn eval_await(&mut self, source: &str, pump: &mut dyn FnMut() -> bool) -> Result<Value> {
        self.eval_await_with(source, &mut |_| pump())
    }

    /// Like `eval_await`, but the pump gets the runtime, so it can `dispatch`
    /// timers and fetch results while the promise is pending. A pump returns
    /// false when nothing more can happen.
    /// The source is an expression; if it does not parse as one, it runs as an
    /// async function body (use `return` for a value).
    pub fn eval_await_with(&mut self, source: &str, pump: &mut dyn FnMut(&mut Runtime) -> bool) -> Result<Value> {
        self.ensure_context()?;
        let base = self.state.default_base.borrow().clone();
        let promise = {
            enter!(self, scope);
            self.begin();
            let r = {
                v8::tc_scope!(let tc, scope);
                let mut script = compile_script(tc, &format!("(async () => (\n{source}\n))()"), &base, -1);
                let mut first_err = None;
                if script.is_none() && !tc.has_terminated() {
                    first_err = Some(self.caught(tc));
                    tc.reset();
                    script = compile_script(tc, &format!("(async () => {{\n{source}\n}})()"), &base, -1);
                }
                match script.and_then(|s| s.run(tc)) {
                    Some(v) => match v8::Local::<v8::Promise>::try_from(v) {
                        Ok(p) => { p.mark_as_handled(); Ok(v8::Global::new(tc, p)) }
                        Err(_) => Err(script_err("async wrapper did not return a promise")),
                    },
                    None if first_err.is_some() && !tc.has_terminated() => Err(first_err.unwrap()),
                    None => Err(self.caught(tc)),
                }
            };
            let done = self.finish(scope, r.as_ref().map(|_| Value::Undefined).map_err(Clone::clone));
            match (r, done) {
                (Ok(p), Ok(_)) => p,
                (Err(e), _) | (_, Err(e)) => return Err(e),
            }
        };
        loop {
            let settled = {
                enter!(self, scope);
                let p = v8::Local::new(scope, &promise);
                match p.state() {
                    v8::PromiseState::Pending => None,
                    v8::PromiseState::Fulfilled => {
                        let v = p.result(scope);
                        v8::tc_scope!(let tc, scope);
                        Some(self.convert_result(tc, v))
                    }
                    v8::PromiseState::Rejected => {
                        let v = p.result(scope);
                        Some(Err(script_err(describe(scope, v, None))))
                    }
                }
            };
            if let Some(r) = settled { return r; }
            if !pump(self) {
                return Err(Error::new(ErrorKind::Timeout, "promise still pending and nothing left to run"));
            }
            // The pump may not have run any script; drain in case it queued work.
            enter!(self, scope);
            self.begin();
            let _ = self.finish(scope, Ok(Value::Undefined));
        }
    }

    pub fn eval_module(&mut self, source: &str, url: &str) -> Result<()> {
        self.ensure_context()?;
        let t0 = (profile_mode() > 0).then(Instant::now);
        self.set_base(url);
        let state = self.state.clone();
        enter!(self, scope);
        let m = modules::compile(scope, &state, source, url, true).map_err(script_err)?;
        let out = self.run_module(scope, &state, m, url);
        if let Some(t0) = t0 {
            let dt = t0.elapsed().as_nanos() as u64;
            state.module_calls.set(state.module_calls.get() + 1);
            state.module_ns.set(state.module_ns.get() + dt);
            if dt >= 20_000_000 {
                eprintln!("[anvil-profile] eval_module {url} ({} bytes): {:.1}ms", source.len(), dt as f64 / 1e6);
            }
        }
        out
    }

    /// Evaluates the module at `url` through the module map: fetched with the
    /// loader and run only the first time any script asks for it.
    pub fn eval_module_url(&mut self, url: &str) -> Result<()> {
        self.ensure_context()?;
        let state = self.state.clone();
        enter!(self, scope);
        let m = modules::get_or_load(scope, &state, url).map_err(script_err)?;
        self.run_module(scope, &state, m, url)
    }

    fn run_module<'s>(&self, scope: &mut v8::PinScope<'s, '_>, state: &State, m: v8::Local<'s, v8::Module>, url: &str) -> Result<()> {
        if m.get_status() == v8::ModuleStatus::Uninstantiated {
            modules::load_graph(scope, state, m, url).map_err(script_err)?;
        }
        self.begin();
        let r = {
            v8::tc_scope!(let tc, scope);
            if m.get_status() == v8::ModuleStatus::Uninstantiated && m.instantiate_module(tc, modules::resolve_callback).is_none() {
                Err(self.caught(tc))
            } else if m.get_status() == v8::ModuleStatus::Errored {
                let e = m.get_exception();
                Err(script_err(describe(tc, e, None)))
            } else {
                match m.evaluate(tc) {
                    Some(v) => {
                        // A rejection here comes back as our Err, not as an unhandled one.
                        if let Ok(p) = v8::Local::<v8::Promise>::try_from(v) { p.mark_as_handled(); }
                        Ok(v8::Global::new(tc, v))
                    }
                    None => Err(self.caught(tc)),
                }
            }
        };
        let done = self.finish(scope, r.as_ref().map(|_| Value::Undefined).map_err(Clone::clone));
        let v = match (r, done) { (Ok(v), Ok(_)) => v, (Err(e), _) | (_, Err(e)) => return Err(e) };
        let v = v8::Local::new(scope, &v);
        if let Ok(p) = v8::Local::<v8::Promise>::try_from(v) {
            if p.state() == v8::PromiseState::Rejected {
                let r = p.result(scope);
                return Err(script_err(describe(scope, r, None)));
            }
        }
        Ok(())
    }

    /// Calls `globalThis.__anvil_dispatch(kind, ...args)`, then drains microtasks.
    /// An exception thrown by the handler comes back as `Err`.
    pub fn dispatch(&mut self, kind: &str, args: &[Value]) -> Result<Value> {
        self.ensure_context()?;
        let t0 = (profile_mode() > 0).then(Instant::now);
        enter!(self, scope);
        let global = scope.get_current_context().global(scope);
        let key = v8::String::new(scope, "__anvil_dispatch").unwrap();
        let f = global.get(scope, key.into()).and_then(|f| v8::Local::<v8::Function>::try_from(f).ok());
        let Some(f) = f else { return Err(Error::new(ErrorKind::NotFound, "globalThis.__anvil_dispatch is not a function")) };
        let mut argv = Vec::with_capacity(args.len() + 1);
        argv.push(v8::String::new(scope, kind).ok_or_else(|| script_err("kind too long"))?.into());
        for a in args { argv.push(convert::to_v8(scope, a).map_err(script_err)?); }
        self.begin();
        let r = {
            v8::tc_scope!(let tc, scope);
            let recv = v8::undefined(tc).into();
            match f.call(tc, recv, &argv) {
                Some(v) => self.convert_result(tc, v),
                None => Err(self.caught(tc)),
            }
        };
        let out = self.finish(scope, r);
        if let Some(t0) = t0 {
            let dt = t0.elapsed().as_nanos() as u64;
            self.state.dispatch_calls.set(self.state.dispatch_calls.get() + 1);
            self.state.dispatch_ns.set(self.state.dispatch_ns.get() + dt);
            if dt >= 20_000_000 {
                eprintln!("[anvil-profile] dispatch({kind}): {:.1}ms", dt as f64 / 1e6);
            }
        }
        out
    }

    /// Uncaught errors and rejected promises since the last call.
    pub fn take_errors(&mut self) -> Vec<String> { std::mem::take(&mut *self.state.errors.borrow_mut()) }

    fn set_base(&self, url: &str) {
        if url::Url::parse(url).is_ok() { *self.state.default_base.borrow_mut() = url.to_string(); }
    }

    fn begin(&self) {
        if self.depth.get() == 0 {
            self.heap.hit.store(false, Ordering::SeqCst);
            self.watchdog.start(self.config.max_task_ms);
        }
        self.depth.set(self.depth.get() + 1);
    }

    /// Drains microtasks, closes the task window, reports unhandled rejections.
    fn finish(&self, scope: &mut v8::PinScope, r: Result<Value>) -> Result<Value> {
        let mut killed = scope.is_execution_terminating();
        if !killed {
            scope.perform_microtask_checkpoint();
            killed = scope.is_execution_terminating();
        }
        // The task's `import()` calls, and those their modules and microtasks make in turn.
        while !killed && self.depth.get() == 1 && !self.state.pending_imports.borrow().is_empty() {
            killed = !modules::settle_imports(scope, &self.state) || scope.is_execution_terminating();
            if !killed {
                scope.perform_microtask_checkpoint();
                killed = scope.is_execution_terminating();
            }
        }
        self.depth.set(self.depth.get() - 1);
        if self.depth.get() > 0 { return r; }
        let timed = self.watchdog.end();
        let oom = self.heap.hit.swap(false, Ordering::SeqCst);
        if timed || oom || killed { self.handle.cancel_terminate_execution(); }
        if oom {
            // Give back the headroom the callback lent, once garbage is gone.
            scope.low_memory_notification();
            let ptr = &*self.heap as *const HeapGuard as *mut _;
            scope.remove_near_heap_limit_callback(limits::near_heap_limit, self.config.max_heap_mb.max(8) << 20);
            scope.add_near_heap_limit_callback(limits::near_heap_limit, ptr);
        }
        self.flush_rejections(scope);
        if oom {
            return Err(Error::new(ErrorKind::Memory, format!("script reached the {} MB heap limit and was stopped", self.config.max_heap_mb)));
        }
        if killed || matches!(&r, Err(e) if e.kind == ErrorKind::Timeout) {
            return Err(Error::new(ErrorKind::Timeout, format!("script ran longer than {} ms and was stopped", self.config.max_task_ms)));
        }
        r
    }

    fn flush_rejections(&self, scope: &mut v8::PinScope) {
        let pending = std::mem::take(&mut *self.state.rejections.borrow_mut());
        for (_, reason) in pending {
            let reason = v8::Local::new(scope, &reason);
            let text = describe(scope, reason, None);
            self.state.errors.borrow_mut().push(format!("Uncaught (in promise) {text}"));
        }
    }

    fn caught(&self, tc: &mut v8::PinnedRef<v8::TryCatch<v8::HandleScope>>) -> Error {
        if tc.has_terminated() {
            return Error::new(ErrorKind::Timeout, "terminated");
        }
        match tc.exception() {
            Some(e) => {
                let msg = tc.message();
                let text = describe(tc, e, msg);
                script_err(text)
            }
            None => script_err("script failed with no exception"),
        }
    }

    fn convert_result<'s>(&self, tc: &mut v8::PinnedRef<'s, v8::TryCatch<'_, '_, v8::HandleScope<'_>>>, v: v8::Local<'s, v8::Value>) -> Result<Value> {
        match convert::from_v8_result(tc, v) {
            Ok(v) => Ok(v),
            Err(ConvError::Msg(m)) => Err(script_err(format!("result cannot be returned: {m}"))),
            Err(ConvError::Thrown) => Err(self.caught(tc)),
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if profile_mode() > 0 {
            let ops = self.state.ops.borrow();
            let mut rows: Vec<(&str, u64, u64, u64)> = ops
                .iter()
                .filter_map(|e| {
                    let c = e.calls.get();
                    (c > 0).then(|| (&*e.name, c, e.ns.get(), e.max_ns.get()))
                })
                .collect();
            rows.sort_by(|a, b| b.2.cmp(&a.2));
            let total_op_ns: u64 = rows.iter().map(|r| r.2).sum();
            let total_calls: u64 = rows.iter().map(|r| r.1).sum();
            eprintln!(
                "[anvil-profile] runtime drop: eval={} ({:.1}ms) module={} ({:.1}ms, fetch={} {:.1}ms) dispatch={} ({:.1}ms) ops={} ({:.1}ms)",
                self.state.eval_calls.get(),
                self.state.eval_ns.get() as f64 / 1e6,
                self.state.module_calls.get(),
                self.state.module_ns.get() as f64 / 1e6,
                self.state.module_fetch_calls.get(),
                self.state.module_fetch_ns.get() as f64 / 1e6,
                self.state.dispatch_calls.get(),
                self.state.dispatch_ns.get() as f64 / 1e6,
                total_calls,
                total_op_ns as f64 / 1e6
            );
            for (name, calls, ns, max_ns) in rows.into_iter().take(25) {
                eprintln!(
                    "[anvil-profile]   op {:20} calls={:8} total={:8.2}ms max={:7.2}ms",
                    name,
                    calls,
                    ns as f64 / 1e6,
                    max_ns as f64 / 1e6
                );
            }
        }
        let mut locker = self.isolate.lock();
        {
            v8::scope!(let _hs, &mut *locker);
            self.state.clear_handles();
            self.context = None;
            self.anvil = None;
        }
        locker.remove_slot::<Rc<State>>();
    }
}

/// `line` shifts reported line numbers, for source we wrapped.
fn compile_script<'s>(scope: &v8::PinScope<'s, '_>, source: &str, url: &str, line: i32) -> Option<v8::Local<'s, v8::Script>> {
    let code = v8::String::new(scope, source)?;
    let origin = modules::origin_at(scope, url, false, line)?;
    v8::Script::compile(scope, code, Some(&origin))
}

fn throw(scope: &mut v8::PinScope, msg: &str, type_error: bool) {
    let Some(m) = v8::String::new(scope, msg) else { return };
    let e = if type_error { v8::Exception::type_error(scope, m) } else { v8::Exception::error(scope, m) };
    scope.throw_exception(e);
}

/// A new realm for an initial empty document. It belongs to its creator's
/// origin, shares that isolate's heap and watchdog, and gets fresh builtins.
/// No host ops or state from unrelated documents are copied into the child.
fn blank_window<'s>(scope: &mut v8::PinScope<'s, '_>, _args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue<v8::Value>) {
    let parent = scope.get_current_context();
    let token = parent.get_security_token(scope);
    let child = v8::Context::new(scope, Default::default());
    child.set_security_token(token);
    let global = child.global(scope);
    rv.set(global.into());
}

fn op_callback<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue<v8::Value>) {
    let Ok(ext) = v8::Local::<v8::External>::try_from(args.data()) else { return };
    // SAFETY: points at a boxed OpEntry the State keeps until the isolate is gone.
    let entry = unsafe { &*(ext.value() as *const OpEntry) };
    let prof = profile_mode();
    let t0 = (prof > 0).then(Instant::now);
    let n = args.length().max(0) as usize;
    let mut stack_buf: [Value; 4] = Default::default();
    let mut heap_buf = Vec::new();
    let vals: &[Value] = if n <= 4 {
        for i in 0..n {
            match convert::from_v8_arg(scope, args.get(i as i32)) {
                Ok(v) => stack_buf[i] = v,
                Err(ConvError::Thrown) => return,
                Err(ConvError::Msg(m)) => return throw(scope, &format!("argument {i}: {m}"), true),
            }
        }
        &stack_buf[..n]
    } else {
        heap_buf.reserve(n);
        for i in 0..n {
            match convert::from_v8_arg(scope, args.get(i as i32)) {
                Ok(v) => heap_buf.push(v),
                Err(ConvError::Thrown) => return,
                Err(ConvError::Msg(m)) => return throw(scope, &format!("argument {i}: {m}"), true),
            }
        }
        &heap_buf
    };
    if prof >= 2 && matches!(&*entry.name, "timer_start" | "timer_stop" | "fetch" | "fetch_abort") {
        eprintln!("[anvil-profile] call {} {:?}", &*entry.name, vals);
    }
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (entry.op)(vals)));
    match out {
        Ok(Ok(v)) => match &v {
            Value::Undefined => {}
            Value::Num(n) => {
                let i = *n as i32;
                if i as f64 == *n && (i != 0 || !n.is_sign_negative()) {
                    rv.set_int32(i);
                } else {
                    rv.set_double(*n);
                }
            }
            Value::Bool(b) => rv.set_bool(*b),
            Value::Null => rv.set_null(),
            _ => match convert::to_v8(scope, &v) {
                Ok(l) => rv.set(l),
                Err(m) => throw(scope, &m, false),
            },
        },
        Ok(Err(e)) => throw(scope, &e.message, false),
        Err(_) => throw(scope, "native op panicked", false),
    }
    if let Some(t0) = t0 {
        let dt = t0.elapsed().as_nanos() as u64;
        entry.calls.set(entry.calls.get() + 1);
        entry.ns.set(entry.ns.get() + dt);
        if dt > entry.max_ns.get() {
            entry.max_ns.set(dt);
        }
    }
}

unsafe extern "C" fn promise_reject_cb(msg: v8::PromiseRejectMessage) {
    v8::callback_scope!(unsafe scope, &msg);
    v8::scope!(let scope, scope);
    let Some(state) = modules::state(scope) else { return };
    let promise = msg.get_promise();
    match msg.get_event() {
        v8::PromiseRejectEvent::PromiseRejectWithNoHandler => {
            let reason = msg.get_value().unwrap_or_else(|| v8::undefined(scope).into());
            let entry = (v8::Global::new(scope, promise), v8::Global::new(scope, reason));
            state.rejections.borrow_mut().push(entry);
        }
        v8::PromiseRejectEvent::PromiseHandlerAddedAfterReject => {
            state.rejections.borrow_mut().retain(|(g, _)| v8::Local::new(scope, g) != promise);
        }
        _ => {}
    }
}

unsafe extern "C" fn message_cb(message: v8::Local<v8::Message>, exception: v8::Local<v8::Value>) {
    v8::callback_scope!(unsafe scope, message);
    v8::scope!(let scope, scope);
    let Some(state) = modules::state(scope) else { return };
    let text = describe(scope, exception, Some(message));
    state.errors.borrow_mut().push(format!("Uncaught {text}"));
}
