//! The document tree: a flat arena, so node handles are plain numbers that scripts can hold.
use anvil_types::NodeId;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum NodeData {
    Document,
    Doctype { name: String, public_id: String, system_id: String },
    Element(Element),
    Text(String),
    Comment(String),
    /// DocumentFragment, `<template>` contents and shadow roots.
    Fragment,
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    /// Lowercase for HTML elements. `ns` is "html", "svg" or "mathml".
    pub tag: String, pub ns: &'static str, pub attrs: Vec<(String, String)>,
    pub template: Option<NodeId>, pub shadow_root: Option<NodeId>,
    /// Checkbox or radio as the user or a script left it. None: still as the `checked` attribute says.
    pub checked: Option<bool>,
    /// Scripts parsed as inert and clones of already-started scripts must not run again.
    pub script_started: bool,
}
#[derive(Debug, Clone)]
pub struct Node { pub parent: Option<NodeId>, pub children: Vec<NodeId>, pub data: NodeData }

/// A connected DOM mutation recorded so style invalidation can restyle only the affected
/// subtree (or skip restyling altogether) instead of recomputing the entire document.
#[derive(Debug, Clone)]
pub enum StyleChange {
    Attr {
        node: NodeId,
        attr: String,
        old_val: Option<String>,
        new_val: Option<String>,
    },
    /// Element inserted into `parent` (if `at_end`, appended after all prior children).
    Insert {
        parent: NodeId,
        child: NodeId,
        at_end: bool,
    },
    /// Connected non-comment structural change inside `parent`.
    Subtree {
        parent: NodeId,
    },
    /// Full invalidation (e.g. root `<html>` mutated).
    Full,
}

const MAX_STYLE_LOG: usize = 256;

#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    connected: Vec<bool>,
    version: u64,
    render_version: u64,
    style_version: u64,
    style_log: Vec<(u64, StyleChange)>,
    sheet_version: u64,
    has_base: bool,
    has_modulepreload: bool,
    // Only misnested HTML forms need these. Keep normal controls and cloneNode
    // free of parser-specific state. A move invalidates both endpoints lazily.
    parser_forms: HashMap<NodeId, (NodeId, u64)>,
    form_detachments: HashMap<NodeId, u64>,
    // Qualified names are already stored on the element. Only attributes with
    // a namespace need additional data, so ordinary HTML allocates no entries.
    attr_namespaces: HashMap<NodeId, HashMap<String, String>>,
    // Processing instructions and comments share non-rendering character
    // data storage. A separate target identifies DOM type 7 unambiguously.
    instruction_targets: HashMap<NodeId, String>,
    pub quirks: bool,
    pub charset: &'static str,
    pub scripting: bool,
}
impl Default for Document { fn default() -> Self { Self::new() } }
impl Document {
    pub const ROOT: NodeId = NodeId(0);
    pub fn new() -> Self {
        Self {
            nodes: vec![Node { parent: None, children: vec![], data: NodeData::Document }],
            connected: vec![true],
            version: 0,
            render_version: 0,
            style_version: 0,
            style_log: Vec::new(),
            sheet_version: 0,
            has_base: false,
            has_modulepreload: false,
            parser_forms: HashMap::new(),
            form_detachments: HashMap::new(),
            attr_namespaces: HashMap::new(),
            instruction_targets: HashMap::new(),
            quirks: false,
            charset: "UTF-8",
            scripting: true,
        }
    }
    /// Goes up on every change, so style and layout know when they are stale.
    pub fn version(&self) -> u64 { self.version }
    /// Goes up only when connected nodes change in ways that may affect layout or style.
    pub fn render_version(&self) -> u64 { self.render_version }
    /// Goes up only when connected nodes change in ways that may affect CSS computed styles.
    pub fn style_version(&self) -> u64 { self.style_version }
    /// Changes since `since_ver`, or `None` if the log rolled past `since_ver` and a full restyle is required.
    pub fn style_changes_since(&self, since_ver: u64) -> Option<&[(u64, StyleChange)]> {
        if self.style_version == since_ver {
            return Some(&[]);
        }
        let first = self.style_log.first()?;
        if first.0 > since_ver + 1 {
            return None;
        }
        let start = self.style_log.partition_point(|(v, _)| *v <= since_ver);
        Some(&self.style_log[start..])
    }
    fn record_style_change(&mut self, change: StyleChange) {
        self.style_version += 1;
        let v = self.style_version;
        if self.style_log.len() >= MAX_STYLE_LOG {
            self.style_log.drain(..MAX_STYLE_LOG / 2);
        }
        self.style_log.push((v, change));
    }
    /// Goes up only when connected `<style>`, `<link>`, or `<base>` nodes change.
    pub fn sheet_version(&self) -> u64 { self.sheet_version }
    pub fn has_base(&self) -> bool { self.has_base }
    pub fn has_modulepreload(&self) -> bool { self.has_modulepreload }
    #[inline]
    pub fn is_connected(&self, id: NodeId) -> bool { self.connected.get(id.0 as usize).copied().unwrap_or(false) }
    pub fn len(&self) -> usize { self.nodes.len() }
    pub fn is_empty(&self) -> bool { self.nodes.len() <= 1 }
    pub fn node(&self, id: NodeId) -> &Node { &self.nodes[id.0 as usize] }
    pub fn get(&self, id: NodeId) -> Option<&Node> { self.nodes.get(id.0 as usize) }
    pub fn create(&mut self, data: NodeData) -> NodeId {
        if let NodeData::Element(e) = &data {
            if e.tag == "base" { self.has_base = true; }
            else if is_modulepreload_link(e) { self.has_modulepreload = true; }
        }
        self.nodes.push(Node { parent: None, children: vec![], data });
        self.connected.push(false);
        NodeId(self.nodes.len() as u32 - 1)
    }
    pub fn create_element(&mut self, tag: &str) -> NodeId {
        self.create(NodeData::Element(Element { tag: tag.to_ascii_lowercase(), ns: "html", ..Default::default() }))
    }
    pub fn create_text(&mut self, text: &str) -> NodeId { self.create(NodeData::Text(text.to_string())) }
    pub fn create_instruction(&mut self, target: &str, data: &str) -> NodeId {
        let id = self.create(NodeData::Comment(data.to_owned()));
        self.instruction_targets.insert(id, target.to_owned());
        id
    }
    pub fn instruction_target(&self, id: NodeId) -> Option<&str> {
        self.instruction_targets.get(&id).map(String::as_str)
    }
    pub fn element(&self, id: NodeId) -> Option<&Element> { match &self.node(id).data { NodeData::Element(e) => Some(e), _ => None } }
    /// Parser bookkeeping never affects style or the value of :checked.
    pub fn mark_script_started(&mut self, id: NodeId) {
        if let NodeData::Element(el) = &mut self.nodes[id.0 as usize].data {
            if el.tag == "script" { el.script_started = true; }
        }
    }
    /// Called after document parsing has finished linking the tree. The usual
    /// form ancestor needs no extra record. Fragments never set this override.
    pub fn set_parser_form_owner(&mut self, id: NodeId, form: NodeId) {
        if self.attr(id, "form").is_none() && self.tag(form) == "form" && !self.is_ancestor(form, id) {
            self.parser_forms.insert(id, (form, self.version));
        }
    }
    pub fn parser_form_owner(&self, id: NodeId) -> Option<NodeId> {
        let &(form, assigned) = self.parser_forms.get(&id)?;
        if self.attr(id, "form").is_some() { return None; }
        // A removed subtree can be reinserted before .form is first read.
        // Check its removal generation, including on detached document trees.
        if !self.form_detachments.is_empty() {
            for start in [id, form] {
                let mut cur = Some(start);
                while let Some(n) = cur {
                    if self.form_detachments.get(&n).is_some_and(|v| *v > assigned) { return None; }
                    cur = self.parent(n);
                }
            }
        }
        Some(form)
    }
    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        self.version += 1;
        let conn = self.connected[id.0 as usize];
        if conn {
            self.render_version += 1;
            self.record_style_change(StyleChange::Subtree { parent: id });
        }
        match &mut self.nodes[id.0 as usize].data {
            NodeData::Element(e) => {
                if conn && matches!(e.tag.as_str(), "style" | "link" | "base") {
                    self.sheet_version += 1;
                }
                if e.tag == "base" { self.has_base = true; }
                else if e.tag == "link" { self.has_modulepreload = true; }
                Some(e)
            }
            _ => None,
        }
    }
    pub fn tag(&self, id: NodeId) -> &str { self.element(id).map(|e| e.tag.as_str()).unwrap_or("") }
    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> { self.element(id)?.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()) }
    pub fn attr_namespace(&self, id: NodeId, name: &str) -> Option<&str> {
        self.attr_namespaces.get(&id)?.get(name).map(String::as_str)
    }
    pub fn set_attr_namespace(&mut self, id: NodeId, name: &str, namespace: &str) {
        if self.attr_namespace(id, name).unwrap_or("") == namespace { return; }
        if namespace.is_empty() {
            if let Some(attrs) = self.attr_namespaces.get_mut(&id) { attrs.remove(name); }
        } else {
            self.attr_namespaces.entry(id).or_default().insert(name.into(), namespace.into());
        }
        if self.is_connected(id) {
            self.version += 1;
            self.render_version += 1;
            self.record_style_change(StyleChange::Subtree { parent: id });
        }
    }
    pub fn clone_node_metadata(&mut self, from: NodeId, to: NodeId) {
        if let Some(target) = self.instruction_targets.get(&from).cloned() {
            self.instruction_targets.insert(to, target);
        }
        if let Some(attrs) = self.attr_namespaces.get(&from).cloned() {
            self.attr_namespaces.insert(to, attrs);
        }
    }
    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        self.version += 1;
        if name == "form" { self.parser_forms.remove(&id); }
        let conn = self.connected[id.0 as usize];
        let mut recorded: Option<(Option<String>, bool)> = None;
        if let NodeData::Element(e) = &mut self.nodes[id.0 as usize].data {
            if e.tag == "link" && name == "rel" && value.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("modulepreload")) {
                self.has_modulepreload = true;
            }
            let changed = match e.attrs.iter_mut().find(|(k, _)| k == name) {
                Some(a) => if a.1 == value {
                    None
                } else {
                    let prev = if conn { Some(a.1.clone()) } else { None };
                    a.1.clear();
                    a.1.push_str(value);
                    Some(prev)
                },
                None => {
                    e.attrs.push((name.into(), value.into()));
                    Some(None)
                }
            };
            if let Some(prev) = changed {
                if conn {
                    let is_sheet_tag = matches!(e.tag.as_str(), "style" | "link" | "base");
                    recorded = Some((prev, is_sheet_tag));
                }
            }
        }
        if let Some((old_val, is_sheet_tag)) = recorded {
            self.render_version += 1;
            if is_sheet_tag {
                self.sheet_version += 1;
            }
            self.record_style_change(StyleChange::Attr {
                node: id,
                attr: name.to_ascii_lowercase(),
                old_val,
                new_val: Some(value.to_string()),
            });
        }
    }
    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        self.version += 1;
        let conn = self.connected[id.0 as usize];
        let mut recorded: Option<(Option<String>, bool)> = None;
        if let NodeData::Element(e) = &mut self.nodes[id.0 as usize].data {
            if let Some(pos) = e.attrs.iter().position(|(k, _)| k == name) {
                let (_, prev) = e.attrs.remove(pos);
                if let Some(attrs) = self.attr_namespaces.get_mut(&id) { attrs.remove(name); }
                if conn {
                    let is_sheet_tag = matches!(e.tag.as_str(), "style" | "link" | "base");
                    recorded = Some((Some(prev), is_sheet_tag));
                }
            }
        }
        if let Some((old_val, is_sheet_tag)) = recorded {
            self.render_version += 1;
            if is_sheet_tag {
                self.sheet_version += 1;
            }
            self.record_style_change(StyleChange::Attr {
                node: id,
                attr: name.to_ascii_lowercase(),
                old_val,
                new_val: None,
            });
        }
    }
    pub fn is_checked(&self, id: NodeId) -> bool { self.element(id).is_some_and(|e| e.checked.unwrap_or_else(|| e.attrs.iter().any(|(k, _)| k == "checked"))) }
    pub fn set_checked(&mut self, id: NodeId, on: Option<bool>) {
        self.version += 1;
        let conn = self.connected[id.0 as usize];
        let mut changed = false;
        if let NodeData::Element(e) = &mut self.nodes[id.0 as usize].data {
            if e.checked != on {
                e.checked = on;
                changed = true;
            }
        }
        if changed && conn {
            self.render_version += 1;
            self.record_style_change(StyleChange::Attr {
                node: id,
                attr: "checked".to_string(),
                old_val: None,
                new_val: None,
            });
        }
    }
    pub fn parent(&self, id: NodeId) -> Option<NodeId> { self.node(id).parent }
    pub fn children(&self, id: NodeId) -> &[NodeId] { &self.node(id).children }
    pub fn is_ancestor(&self, a: NodeId, mut n: NodeId) -> bool { loop { if a == n { return true } match self.parent(n) { Some(p) => n = p, None => return false } } }
    fn propagate_connected(&mut self, root: NodeId, on: bool) {
        if self.connected[root.0 as usize] == on { return; }
        let mut stack = vec![root];
        let mut touched_sheet = false;
        while let Some(n) = stack.pop() {
            let idx = n.0 as usize;
            if self.connected[idx] == on { continue; }
            self.connected[idx] = on;
            if !touched_sheet {
                if let NodeData::Element(e) = &self.nodes[idx].data {
                    if matches!(e.tag.as_str(), "style" | "link" | "base") {
                        touched_sheet = true;
                    }
                }
            }
            stack.extend_from_slice(&self.nodes[idx].children);
        }
        if touched_sheet {
            self.sheet_version += 1;
        }
    }
    pub fn detach(&mut self, id: NodeId) {
        self.detach_node(id, false);
    }
    /// Hiding future nodes during parser replay is not a removal made by
    /// author script. Preserve only parser associations for this internal step.
    pub fn detach_for_replay(&mut self, id: NodeId) {
        self.detach_node(id, true);
    }
    fn detach_node(&mut self, id: NodeId, replay: bool) {
        if let Some(p) = self.nodes[id.0 as usize].parent.take() {
            let kids = &mut self.nodes[p.0 as usize].children;
            if kids.last() == Some(&id) {
                kids.pop();
            } else if let Some(pos) = kids.iter().rposition(|c| *c == id) {
                kids.remove(pos);
            }
            self.version += 1;
            if !replay && !self.parser_forms.is_empty() {
                self.parser_forms.remove(&id);
                self.form_detachments.insert(id, self.version);
            }
            if self.connected[p.0 as usize] {
                if !matches!(self.nodes[id.0 as usize].data, NodeData::Comment(_)) {
                    self.render_version += 1;
                    self.record_style_change(if p == Self::ROOT {
                        StyleChange::Full
                    } else {
                        StyleChange::Subtree { parent: p }
                    });
                }
                if self.tag(p) == "style" {
                    self.sheet_version += 1;
                }
                self.propagate_connected(id, false);
            }
        }
    }
    /// Inserts before `before`, or at the end. A fragment is replaced by its children. False if it would make a loop.
    pub fn insert(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>) -> bool {
        if child == parent || (!self.nodes[child.0 as usize].children.is_empty() && self.is_ancestor(child, parent)) {
            return false;
        }
        if matches!(self.node(child).data, NodeData::Fragment) {
            let moved = std::mem::take(&mut self.nodes[child.0 as usize].children);
            if moved.is_empty() { return true; }
            for &c in &moved {
                if c == parent || (!self.nodes[c.0 as usize].children.is_empty() && self.is_ancestor(c, parent)) {
                    // Put remaining back on failure (should not happen for well-formed fragments).
                    self.nodes[child.0 as usize].children = moved;
                    return false;
                }
            }
            let parent_conn = self.connected[parent.0 as usize];
            let mut affects_render = false;
            for &c in &moved {
                self.nodes[c.0 as usize].parent = Some(parent);
                if !matches!(self.nodes[c.0 as usize].data, NodeData::Comment(_)) {
                    affects_render = true;
                }
            }
            let kids = &mut self.nodes[parent.0 as usize].children;
            let at = before.and_then(|b| kids.iter().position(|c| *c == b)).unwrap_or(kids.len());
            if at == kids.len() {
                kids.extend_from_slice(&moved);
            } else {
                kids.splice(at..at, moved.iter().copied());
            }
            self.version += 1;
            if parent_conn {
                if affects_render {
                    self.render_version += 1;
                    self.record_style_change(if parent == Self::ROOT {
                        StyleChange::Full
                    } else {
                        StyleChange::Subtree { parent }
                    });
                }
                if self.tag(parent) == "style" { self.sheet_version += 1; }
                for c in moved { self.propagate_connected(c, true); }
            }
            return true;
        }
        if before == Some(child) { return true }
        self.detach(child);
        let kids = &mut self.nodes[parent.0 as usize].children;
        let at = before.and_then(|b| kids.iter().position(|c| *c == b)).unwrap_or(kids.len());
        let at_end = at == kids.len();
        kids.insert(at, child);
        self.nodes[child.0 as usize].parent = Some(parent);
        self.version += 1;
        if self.connected[parent.0 as usize] {
            if !matches!(self.nodes[child.0 as usize].data, NodeData::Comment(_)) {
                self.render_version += 1;
                self.record_style_change(if parent == Self::ROOT {
                    StyleChange::Full
                } else {
                    StyleChange::Insert { parent, child, at_end }
                });
            }
            if self.tag(parent) == "style" { self.sheet_version += 1; }
            self.propagate_connected(child, true);
        }
        true
    }
    pub fn append(&mut self, parent: NodeId, child: NodeId) -> bool { self.insert(parent, child, None) }
    pub fn set_text(&mut self, id: NodeId, text: &str) {
        self.version += 1;
        let conn = self.connected[id.0 as usize];
        let parent = self.nodes[id.0 as usize].parent;
        let (skip_render, is_style_parent) = if conn {
            match parent.map(|p| self.tag(p)) {
                Some("script" | "title") => (true, false),
                Some("style") => (false, true),
                _ => (false, false),
            }
        } else {
            (false, false)
        };
        let is_comment = matches!(self.nodes[id.0 as usize].data, NodeData::Comment(_));
        let mut changed_empty_state = false;
        let mut changed = false;
        if let NodeData::Text(t) | NodeData::Comment(t) = &mut self.nodes[id.0 as usize].data {
            if t != text {
                changed_empty_state = t.is_empty() != text.is_empty();
                t.clear();
                t.push_str(text);
                changed = true;
            }
        }
        if changed && conn && !is_comment {
            if !skip_render {
                self.render_version += 1;
                // Non-empty text changes affect layout width/lines, never CSS selector matching.
                // Only empty <-> non-empty transitions can flip `:empty` on the parent.
                if changed_empty_state {
                    if let Some(p) = parent {
                        self.record_style_change(StyleChange::Subtree { parent: p });
                    }
                }
            }
            if is_style_parent {
                self.sheet_version += 1;
            }
        }
    }
    /// Every node below `root` in document order, `root` first. Not into templates or shadow roots.
    pub fn walk(&self, root: NodeId) -> Vec<NodeId> {
        let cap = if root == Self::ROOT { self.nodes.len() } else { 16 };
        let (mut out, mut stack) = (Vec::with_capacity(cap), vec![root]);
        while let Some(n) = stack.pop() { out.push(n); stack.extend(self.children(n).iter().rev()) }
        out
    }
    /// Every node below `root` in document order, optionally entering shadow roots (children first, then shadow root).
    pub fn walk_with_shadow(&self, root: NodeId, include_shadow: bool) -> Vec<NodeId> {
        if !include_shadow { return self.walk(root); }
        let cap = if root == Self::ROOT { self.nodes.len() } else { 16 };
        let (mut out, mut stack) = (Vec::with_capacity(cap), vec![root]);
        while let Some(n) = stack.pop() {
            out.push(n);
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if let Some(sr) = e.shadow_root { stack.push(sr); }
            }
            stack.extend(self.children(n).iter().rev());
        }
        out
    }
    pub fn text_content(&self, root: NodeId) -> String {
        let mut out = String::new();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            match &self.nodes[n.0 as usize].data {
                NodeData::Text(t) => out.push_str(t),
                NodeData::Element(_) | NodeData::Fragment | NodeData::Document => {
                    stack.extend(self.children(n).iter().rev());
                }
                _ => {}
            }
        }
        out
    }
    pub fn find_tag(&self, tag: &str) -> Option<NodeId> {
        if tag == "base" && !self.has_base { return None; }
        let mut stack = vec![Self::ROOT];
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if e.tag == tag { return Some(n); }
            }
            stack.extend(self.children(n).iter().rev());
        }
        None
    }
    pub fn first_base_href(&self, root: NodeId) -> Option<&str> {
        if !self.has_base { return None; }
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if e.tag == "base" {
                    if let Some((_, v)) = e.attrs.iter().find(|(k, _)| k == "href") {
                        return Some(v.as_str());
                    }
                }
            }
            stack.extend(self.children(n).iter().rev());
        }
        None
    }
    pub fn modulepreload_hrefs(&self, root: NodeId) -> Vec<&str> {
        if !self.has_modulepreload { return Vec::new(); }
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if is_modulepreload_link(e) {
                    if let Some((_, v)) = e.attrs.iter().find(|(k, _)| k == "href") {
                        if !v.trim().is_empty() {
                            out.push(v.as_str());
                        }
                    }
                }
            }
            stack.extend(self.children(n).iter().rev());
        }
        out
    }
    pub fn find_by_id(&self, root: NodeId, target: &str) -> Option<NodeId> {
        let mut stack: Vec<NodeId> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if e.attrs.iter().any(|(k, v)| k == "id" && v == target) {
                    return Some(n);
                }
            }
            let kids = self.children(n);
            if !kids.is_empty() {
                stack.extend(kids.iter().rev().copied());
            }
        }
        None
    }
    pub fn find_by_tag(&self, root: NodeId, tag: &str, html_doc: bool) -> Vec<NodeId> {
        let wildcard = tag == "*";
        let lower = if html_doc && !wildcard { tag.to_ascii_lowercase() } else { String::new() };
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                let hit = if wildcard {
                    true
                } else if html_doc && e.ns == "html" {
                    e.tag == lower
                } else {
                    e.tag == tag
                };
                if hit { out.push(n); }
            }
            let kids = self.children(n);
            if !kids.is_empty() {
                stack.extend(kids.iter().rev().copied());
            }
        }
        out
    }
    pub fn find_by_class(&self, root: NodeId, class_names: &str) -> Vec<NodeId> {
        let tokens: Vec<&str> = class_names
            .split(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'))
            .filter(|s| !s.is_empty())
            .collect();
        if tokens.is_empty() { return Vec::new(); }
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if let Some((_, cls)) = e.attrs.iter().find(|(k, _)| k == "class") {
                    let ok = tokens.iter().all(|tok| {
                        cls.split(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'))
                            .any(|part| part == *tok)
                    });
                    if ok { out.push(n); }
                }
            }
            let kids = self.children(n);
            if !kids.is_empty() {
                stack.extend(kids.iter().rev().copied());
            }
        }
        out
    }
    pub fn find_by_name(&self, root: NodeId, target: &str) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if e.attrs.iter().any(|(k, v)| k == "name" && v == target) {
                    out.push(n);
                }
            }
            let kids = self.children(n);
            if !kids.is_empty() {
                stack.extend(kids.iter().rev().copied());
            }
        }
        out
    }
    pub fn find_links(&self, root: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if e.ns == "html" && matches!(e.tag.as_str(), "a" | "area") && e.attrs.iter().any(|(k, _)| k == "href") {
                    out.push(n);
                }
            }
            let kids = self.children(n);
            if !kids.is_empty() {
                stack.extend(kids.iter().rev().copied());
            }
        }
        out
    }
    pub fn find_anchors(&self, root: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if let NodeData::Element(e) = &self.nodes[n.0 as usize].data {
                if e.ns == "html" && e.tag == "a" && e.attrs.iter().any(|(k, _)| k == "name") {
                    out.push(n);
                }
            }
            let kids = self.children(n);
            if !kids.is_empty() {
                stack.extend(kids.iter().rev().copied());
            }
        }
        out
    }
    pub fn element_children(&self, id: NodeId) -> Vec<NodeId> {
        self.children(id).iter().copied().filter(|&c| self.element(c).is_some()).collect()
    }
}
fn is_modulepreload_link(e: &Element) -> bool {
    e.tag == "link"
        && e.attrs.iter().any(|(k, v)| {
            k == "rel"
                && v.split_ascii_whitespace()
                    .any(|t| t.eq_ignore_ascii_case("modulepreload"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn tree_moves_and_refuses_loops() {
        let mut d = Document::new();
        let (a, b, t) = (d.create_element("DIV"), d.create_element("p"), d.create_text("hi"));
        assert!(d.append(Document::ROOT, a) && d.append(a, b) && d.append(b, t));
        assert!(!d.append(b, a));
        assert_eq!((d.text_content(Document::ROOT).as_str(), d.tag(a)), ("hi", "div"));
        d.detach(b); assert_eq!(d.text_content(Document::ROOT), "");
    }
    #[test] fn connected_render_and_sheet_versions_track_real_changes() {
        let mut d = Document::new();
        let div = d.create_element("div");
        let p = d.create_element("p");
        let rv0 = d.render_version();
        let sv0 = d.sheet_version();
        d.set_attr(p, "class", "a b");
        d.append(div, p);
        assert!(!d.is_connected(div) && !d.is_connected(p));
        assert_eq!(d.render_version(), rv0, "detached changes do not bump render_version");
        d.append(Document::ROOT, div);
        assert!(d.is_connected(div) && d.is_connected(p));
        assert!(d.render_version() > rv0);
        assert_eq!(d.sheet_version(), sv0);
        let rv1 = d.render_version();
        d.set_attr(p, "class", "a b");
        assert_eq!(d.render_version(), rv1, "no-op set_attr does not bump render_version");
        let st = d.create_element("style");
        let tx = d.create_text("p{color:red}");
        d.append(st, tx);
        d.append(div, st);
        assert!(d.sheet_version() > sv0);
        let sv1 = d.sheet_version();
        d.set_text(tx, "p{color:blue}");
        assert!(d.sheet_version() > sv1);
        assert_eq!(d.find_by_class(Document::ROOT, "b a"), vec![p]);
        assert_eq!(d.find_by_tag(Document::ROOT, "P", true), vec![p]);
        d.set_attr(p, "id", "hero");
        assert_eq!(d.find_by_id(Document::ROOT, "hero"), Some(p));
        let rv2 = d.render_version();
        let cmt = d.create(NodeData::Comment("hydration".into()));
        d.append(div, cmt);
        d.set_text(cmt, "updated");
        d.detach(cmt);
        assert_eq!(d.render_version(), rv2, "comment mutations do not bump render_version");
        let link = d.create_element("link");
        d.set_attr(link, "rel", "modulepreload");
        d.set_attr(link, "href", "/chunks/app.js");
        d.append(div, link);
        assert!(d.has_modulepreload());
        assert_eq!(d.modulepreload_hrefs(Document::ROOT), vec!["/chunks/app.js"]);
        d.detach(div);
        assert!(!d.is_connected(p));
    }
}
