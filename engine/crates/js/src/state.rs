//! Per-isolate state, kept in an isolate slot. Never hold a borrow of these
//! cells while V8 runs script, an op or the module loader: they may re-enter.
use crate::{ModuleLoader, Op};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

type Pending = Vec<(v8::Global<v8::Promise>, v8::Global<v8::Value>)>;
type UrlIndex = HashMap<i32, Vec<(v8::Global<v8::Module>, String)>>;

pub struct OpEntry {
    pub name: Box<str>,
    pub op: Op,
    pub calls: Cell<u64>,
    pub ns: Cell<u64>,
    pub max_ns: Cell<u64>,
}

#[derive(Default)]
pub struct State {
    /// Boxed so each `OpEntry` keeps its address; JS functions hold a thin pointer to it.
    #[allow(clippy::vec_box)]
    pub ops: RefCell<Vec<Box<OpEntry>>>,
    pub eval_calls: Cell<u64>,
    pub eval_ns: Cell<u64>,
    pub module_calls: Cell<u64>,
    pub module_ns: Cell<u64>,
    pub module_fetch_calls: Cell<u64>,
    pub module_fetch_ns: Cell<u64>,
    pub dispatch_calls: Cell<u64>,
    pub dispatch_ns: Cell<u64>,
    pub errors: RefCell<Vec<String>>,
    /// Rejected promises with no handler yet, with their reasons.
    pub rejections: RefCell<Pending>,
    /// Module map by absolute URL: each URL is fetched and evaluated once.
    pub modules: RefCell<HashMap<String, v8::Global<v8::Module>>>,
    /// Identity hash -> (module, its URL), for referrers and import.meta.
    pub module_urls: RefCell<UrlIndex>,
    pub loader: RefCell<Option<ModuleLoader>>,
    pub import_map: RefCell<crate::import_map::ImportMap>,
    /// Base URL for `import()` from scripts with no URL of their own.
    pub default_base: RefCell<String>,
    /// `import()` calls of the running task, settled together when it ends so their
    /// fetches overlap: (promise resolver, absolute module URL).
    pub pending_imports: RefCell<Vec<(v8::Global<v8::PromiseResolver>, String)>>,
}

impl State {
    pub fn clear_handles(&self) {
        self.rejections.borrow_mut().clear();
        self.modules.borrow_mut().clear();
        self.module_urls.borrow_mut().clear();
        self.pending_imports.borrow_mut().clear();
    }
}
