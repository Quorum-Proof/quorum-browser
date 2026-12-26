//! Numeric references name a node in one tab and one document. A new document may
//! reuse its DOM numbers, so those numbers alone are never capabilities.
use anvil_types::{NodeId, PageApi};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(1);
#[derive(Default)]
pub struct References {
    document: Option<u64>,
    native: BTreeMap<u64, NodeId>,
    public: BTreeMap<NodeId, u64>,
}
impl References {
    pub fn sync(&mut self, page: &dyn PageApi) {
        let id = page.navigation_id();
        if self.document != id {
            self.native.clear();
            self.public.clear();
            self.document = id;
        }
    }
    pub fn name(&mut self, id: NodeId) -> String {
        if self.document.is_none() {
            return format!("n{}", id.0);
        }
        let key = *self
            .public
            .entry(id)
            .or_insert_with(|| NEXT.fetch_add(1, Ordering::Relaxed));
        self.native.insert(key, id);
        format!("n{key}")
    }
    pub fn native(&self, target: &str) -> Result<String, String> {
        if self.document.is_some() {
            if let Some(key) = target
                .strip_prefix('n')
                .filter(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
            {
                return key
                    .parse()
                    .ok()
                    .and_then(|k| self.native.get(&k))
                    .map(|n| format!("n{}", n.0))
                    .ok_or_else(|| "Stale or unknown reference. Read a fresh snapshot in this tab.".into());
            }
        }
        Ok(target.to_string())
    }
    pub fn snapshot(&mut self, body: &str) -> String {
        body.split('\n')
            .map(|line| {
                if let Some((prefix, n)) = line.strip_suffix(']').and_then(|l| l.rsplit_once(" [ref=n")) {
                    if let Ok(id) = n.parse::<u32>() {
                        return format!("{prefix} [ref={}]", self.name(NodeId(id)));
                    }
                }
                line.to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
