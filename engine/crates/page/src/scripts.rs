//! Which scripts run, and when, following the HTML standard's order:
//! parser-blocking classic scripts in document order while parsing, then `defer` and module
//! scripts in document order before DOMContentLoaded, and `async` ones as soon as they arrive.
use anvil_dom::{Document, NodeData};
use anvil_types::NodeId;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode { Blocking, Defer, Async }

#[derive(Debug, Clone)]
pub struct Script {
    pub node: NodeId, pub module: bool, pub mode: Mode,
    /// Absolute URL for external scripts. `Some("")` means a `src` that could not be resolved.
    pub src: Option<String>, pub inline: String,
    pub res: Option<usize>, pub done: bool,
    /// Position in the parsed document's order; None for scripts added later by scripts.
    pub pos: Option<usize>,
}

const JS_TYPES: &[&str] = &[
    "text/javascript", "application/javascript", "application/ecmascript", "application/x-ecmascript", "application/x-javascript",
    "text/ecmascript", "text/javascript1.0", "text/javascript1.1", "text/javascript1.2", "text/javascript1.3", "text/javascript1.4",
    "text/javascript1.5", "text/jscript", "text/livescript", "text/x-ecmascript", "text/x-javascript",
];

/// (module, mode) for a script element, or None for data blocks such as JSON-LD and templates.
pub fn classify(doc: &Document, n: NodeId, parser_inserted: bool) -> Option<(bool, Mode)> {
    let ty = doc.attr(n, "type").map(|t| t.trim().to_ascii_lowercase());
    let module = match ty.as_deref() {
        None | Some("") => false,
        Some("module") => true,
        Some(t) if JS_TYPES.contains(&t.split(';').next().unwrap_or("").trim()) => false,
        _ => return None,
    };
    if !module && doc.attr(n, "nomodule").is_some() { return None }
    let external = doc.attr(n, "src").is_some();
    let is_async = doc.attr(n, "async").is_some();
    let mode = if module {
        if is_async { Mode::Async } else { Mode::Defer }
    } else if !parser_inserted || (external && is_async) {
        Mode::Async
    } else if external && doc.attr(n, "defer").is_some() {
        Mode::Defer
    } else {
        Mode::Blocking
    };
    Some((module, mode))
}

/// Replays parsing on an already parsed tree: every node is detached, then attached again in
/// document order, pausing after each parser-blocking script. A blocking script therefore sees
/// only what precedes it, as it would in a streaming parser.
pub struct Replay { order: Vec<(NodeId, Option<NodeId>)>, end: Vec<usize>, pos: usize, cost: u64 }

/// Re-attaching a node walks its ancestors, so the work is the sum of all depths. Past this a
/// hostile tree would take seconds, and the page runs scripts against the whole tree instead.
pub const MAX_REPLAY_COST: u64 = 20_000_000;

impl Replay {
    pub fn new(doc: &Document) -> Self {
        let walk = doc.walk(Document::ROOT);
        let order: Vec<_> = walk.iter().map(|&n| (n, doc.parent(n))).collect();
        let index: HashMap<NodeId, usize> = walk.iter().enumerate().map(|(i, &n)| (n, i)).collect();
        // end[i]: index just past node i's subtree. A node's subtree is contiguous in walk order.
        let mut end = vec![order.len(); order.len()];
        let mut stack: Vec<usize> = vec![];
        for (i, &(_, parent)) in order.iter().enumerate() {
            while let Some(&top) = stack.last() {
                if Some(order[top].0) == parent { break }
                end[top] = i;
                stack.pop();
            }
            stack.push(i);
        }
        let mut depth = vec![0u64; order.len()];
        for i in 1..order.len() { depth[i] = order[i].1.and_then(|p| index.get(&p)).map_or(0, |&p| depth[p] + 1) }
        let cost = depth.iter().sum();
        Self { order, end, pos: 1, cost }
    }
    pub fn affordable(&self) -> bool { self.cost <= MAX_REPLAY_COST }
    #[cfg(test)]
    fn position(&self, n: NodeId) -> Option<usize> { self.order.iter().position(|o| o.0 == n) }
    /// Detaches every node but the document itself, deepest last-first so each parent's list shrinks from its end.
    pub fn detach_all(&self, doc: &mut Document) {
        for &(n, _) in self.order.iter().skip(1).rev() { doc.detach_for_replay(n) }
    }
    /// Attaches nodes until it has attached the node at `stop` and its subtree (or reaches the end).
    pub fn attach_through(&mut self, doc: &mut Document, stop: Option<usize>) {
        let target = stop.map(|s| self.end[s]).unwrap_or(self.order.len()).min(self.order.len());
        while self.pos < target {
            let (n, parent) = self.order[self.pos];
            if let Some(p) = parent {
                if !matches!(doc.node(n).data, NodeData::Document) { doc.append(p, n); }
            }
            self.pos += 1;
        }
    }
    #[cfg(test)]
    fn finished(&self) -> bool { self.pos >= self.order.len() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(d: &mut Document, p: NodeId, tag: &str, attrs: &[(&str, &str)]) -> NodeId {
        let n = d.create_element(tag);
        for (k, v) in attrs { d.set_attr(n, k, v) }
        d.append(p, n);
        n
    }
    #[test] fn classifies_like_the_standard() {
        let mut d = Document::new();
        let r = Document::ROOT;
        let cases = [
            (el(&mut d, r, "script", &[]), Some((false, Mode::Blocking))),
            (el(&mut d, r, "script", &[("src", "a.js")]), Some((false, Mode::Blocking))),
            (el(&mut d, r, "script", &[("src", "a.js"), ("defer", "")]), Some((false, Mode::Defer))),
            (el(&mut d, r, "script", &[("defer", "")]), Some((false, Mode::Blocking))),
            (el(&mut d, r, "script", &[("src", "a.js"), ("async", ""), ("defer", "")]), Some((false, Mode::Async))),
            (el(&mut d, r, "script", &[("type", "module")]), Some((true, Mode::Defer))),
            (el(&mut d, r, "script", &[("type", " Module "), ("async", "")]), Some((true, Mode::Async))),
            (el(&mut d, r, "script", &[("type", "application/ld+json")]), None),
            (el(&mut d, r, "script", &[("nomodule", "")]), None),
            (el(&mut d, r, "script", &[("type", "text/javascript; charset=utf-8")]), Some((false, Mode::Blocking))),
        ];
        for (n, want) in cases { assert_eq!(classify(&d, n, true), want, "{:?}", d.element(n).unwrap().attrs) }
        assert_eq!(classify(&d, cases_first(&d), false), Some((false, Mode::Async)));
    }
    fn cases_first(d: &Document) -> NodeId { d.children(Document::ROOT)[0] }

    #[test] fn replay_preserves_parser_form_associations_but_script_removals_break_them() {
        let mut doc = anvil_html::parse_document("<div><form id=f></div><script></script><input id=i></form>");
        let form = doc.find_tag("form").unwrap();
        let input = doc.find_tag("input").unwrap();
        let script = doc.find_tag("script").unwrap();
        assert_eq!(doc.parser_form_owner(input), Some(form));
        let mut replay = Replay::new(&doc);
        replay.detach_all(&mut doc);
        replay.attach_through(&mut doc, replay.position(script));
        assert!(doc.is_connected(form) && !doc.is_connected(input));
        replay.attach_through(&mut doc, None);
        assert_eq!(crate::forms::form_owner(&doc, input), Some(form));
        let parent = doc.parent(form).unwrap();
        doc.detach(form);
        doc.append(parent, form);
        assert_eq!(crate::forms::form_owner(&doc, input), None);
    }

    #[test] fn replay_reveals_in_order_and_survives_deep_trees() {
        let mut d = Document::new();
        let html = el(&mut d, Document::ROOT, "html", &[]);
        let head = el(&mut d, html, "head", &[]);
        let s = el(&mut d, head, "script", &[]);
        let t = d.create_text("x()");
        d.append(s, t);
        let body = el(&mut d, html, "body", &[]);
        let mut deep = body;
        for _ in 0..2_000 { deep = el(&mut d, deep, "div", &[]) }
        let before = d.walk(Document::ROOT);
        let mut r = Replay::new(&d);
        assert!(r.affordable());
        r.detach_all(&mut d);
        assert!(d.children(Document::ROOT).is_empty());
        let at = r.position(s).unwrap();
        r.attach_through(&mut d, Some(at));
        assert_eq!(d.text_content(s), "x()");
        assert!(d.find_tag("body").is_none());
        r.attach_through(&mut d, None);
        assert!(r.finished());
        assert_eq!(d.walk(Document::ROOT), before);
        for _ in 0..10_000 { deep = el(&mut d, deep, "div", &[]) }
        assert!(!Replay::new(&d).affordable(), "a 12k-deep tree must not be replayed");
    }
}
