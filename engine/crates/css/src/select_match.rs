use std::collections::{HashMap, HashSet};

use anvil_dom::{Document, Element, NodeData};
use anvil_types::{NodeId, Result};

use crate::InteractionState;

use super::ast::*;
use super::parse::{is_css_ws, is_plain_ascii_ident, parse_selector_list};

/// HTML Living Standard §4.16.2: attributes matched ASCII case-insensitively by default in HTML.
const HTML_CI_ATTRS: &[&str] = &[
    "accept", "accept-charset", "align", "alink", "axis", "bgcolor", "charset", "checked",
    "clear", "codetype", "color", "compact", "declare", "defer", "dir", "direction", "disabled",
    "enctype", "face", "frame", "hreflang", "http-equiv", "lang", "language", "link", "media",
    "method", "multiple", "nohref", "noresize", "noshade", "nowrap", "readonly", "rel", "rev",
    "rules", "scope", "scrolling", "selected", "shape", "target", "text", "type", "valign",
    "valuetype", "vlink",
];

#[derive(Debug, Clone, Copy)]
struct SiblingInfo {
    prev_elem: Option<NodeId>,
    next_elem: Option<NodeId>,
    /// 1-based index among element children of parent.
    index: usize,
    total: usize,
    /// 1-based index and total among element children with matching (ns, tag).
    type_index: usize,
    type_total: usize,
}

/// Keys are small numbers we made ourselves, so a quick mix beats the default hash's flood protection.
#[derive(Default, Clone, Copy)]
pub(crate) struct Mix(u64);
impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 { self.0 ^ (self.0 >> 29) }
    fn write(&mut self, bytes: &[u8]) { for b in bytes { self.write_u64(*b as u64) } }
    fn write_u32(&mut self, n: u32) { self.write_u64(n as u64) }
    fn write_usize(&mut self, n: usize) { self.write_u64(n as u64) }
    fn write_u64(&mut self, n: u64) { self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95) }
}
/// Keyed by the selector's address, not its parse-local `id`: one cache may serve every
/// sheet's selectors in a style pass, and addresses stay unique while those selectors live.
type Memo = HashMap<(usize, usize, NodeId), bool, std::hash::BuildHasherDefault<Mix>>;

#[inline]
fn sel_key(complex: &ComplexSelector) -> usize {
    complex as *const ComplexSelector as usize
}

/// Memo entries kept before the memos are dropped and rebuilt; about 40 bytes each.
const MEMO_CAP: usize = 2_000_000;

#[derive(Default)]
pub(crate) struct MatchCache {
    /// Lazily populated per parent so sibling lookups and :nth-child are O(1).
    indexed_parents: HashSet<NodeId>,
    siblings: HashMap<NodeId, SiblingInfo>,
    /// Memoized (complex_id, step_idx, node) -> matches prefix C_0..C_step.
    step_memo: Memo,
    /// Memoized (complex_id, step_idx, node) -> any strict ancestor matches prefix C_0..C_step.
    anc_memo: Memo,
    /// Memoized (complex_id, step_idx, node) -> any earlier element sibling matches prefix C_0..C_step.
    sib_memo: Memo,
    /// Precomputed set of anchor nodes matching a `:has` expression (populated once per query_all).
    has_sets: HashMap<usize, HashSet<NodeId>>,
    /// Per-anchor memo for `:has` when running single-node `matches`.
    has_single: HashMap<(usize, NodeId), bool>,
    /// Tree root for whole-tree `:has` backward DP in `query_all`.
    tree_root: Option<NodeId>,
    /// Cached all-elements list in `tree_root` for `:has` backward DP.
    all_elements: Option<Vec<NodeId>>,
    /// Whether we are running `query_all` (use backward DP) vs single `matches` (use forward DP).
    batch_mode: bool,
}

impl MatchCache {
    pub fn for_single() -> Self {
        Self::default()
    }

    pub fn for_query(doc: &Document, root: NodeId) -> Self {
        let mut tree_root = root;
        while let Some(p) = doc.parent(tree_root) {
            tree_root = p;
        }
        Self { tree_root: Some(tree_root), batch_mode: true, ..Default::default() }
    }

    /// Drops the memos once they grow past `MEMO_CAP`; they are only a cache.
    fn trim(&mut self) {
        if self.step_memo.len() + self.anc_memo.len() + self.sib_memo.len() + self.has_single.len() > MEMO_CAP {
            self.step_memo = Memo::default();
            self.anc_memo = Memo::default();
            self.sib_memo = Memo::default();
            self.has_single = HashMap::new();
        }
    }

    fn ensure_parent_indexed(&mut self, doc: &Document, parent: NodeId) {
        if !self.indexed_parents.insert(parent) {
            return;
        }
        let kids = doc.children(parent);
        let elems: Vec<NodeId> =
            kids.iter().copied().filter(|&c| doc.element(c).is_some()).collect();
        let total = elems.len();
        let mut type_totals: HashMap<(&str, &str), usize> = HashMap::new();
        for &id in &elems {
            if let Some(el) = doc.element(id) {
                *type_totals.entry((el.ns, el.tag.as_str())).or_insert(0) += 1;
            }
        }
        let mut type_seen: HashMap<(&str, &str), usize> = HashMap::new();
        for (i, &id) in elems.iter().enumerate() {
            let prev_elem = if i > 0 { Some(elems[i - 1]) } else { None };
            let next_elem = if i + 1 < total { Some(elems[i + 1]) } else { None };
            let (type_index, type_total) = if let Some(el) = doc.element(id) {
                let k = (el.ns, el.tag.as_str());
                let c = type_seen.entry(k).or_insert(0);
                *c += 1;
                (*c, type_totals[&k])
            } else {
                (0, 0)
            };
            self.siblings.insert(
                id,
                SiblingInfo { prev_elem, next_elem, index: i + 1, total, type_index, type_total },
            );
        }
    }

    fn sibling_info(&mut self, doc: &Document, node: NodeId) -> Option<SiblingInfo> {
        let parent = doc.parent(node)?;
        self.ensure_parent_indexed(doc, parent);
        self.siblings.get(&node).copied()
    }

    fn prev_elem_sibling(&mut self, doc: &Document, node: NodeId) -> Option<NodeId> {
        self.sibling_info(doc, node)?.prev_elem
    }

    fn next_elem_sibling(&mut self, doc: &Document, node: NodeId) -> Option<NodeId> {
        self.sibling_info(doc, node)?.next_elem
    }

    fn all_elements(&mut self, doc: &Document) -> Vec<NodeId> {
        if let Some(ref cached) = self.all_elements {
            return cached.clone();
        }
        let root = self.tree_root.unwrap_or(Document::ROOT);
        let elems: Vec<NodeId> =
            doc.walk(root).into_iter().filter(|&n| doc.element(n).is_some()).collect();
        self.all_elements = Some(elems.clone());
        elems
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MatchCtx<'a> {
    pub doc: &'a Document,
    pub state: &'a InteractionState,
    /// Element matched by `:scope`.
    pub scope: Option<NodeId>,
}

fn scope_for_root(doc: &Document, root: NodeId) -> Option<NodeId> {
    match &doc.node(root).data {
        NodeData::Element(_) => Some(root),
        NodeData::Document => doc.children(root).iter().copied().find(|&c| doc.element(c).is_some()),
        _ => None,
    }
}

fn default_scope(doc: &Document) -> Option<NodeId> {
    doc.children(Document::ROOT).iter().copied().find(|&c| doc.element(c).is_some())
}

pub(crate) fn eq_id_or_class(doc: &Document, a: &str, b: &str) -> bool {
    if doc.quirks { a.eq_ignore_ascii_case(b) } else { a == b }
}

pub(crate) fn has_class(doc: &Document, el: &Element, target: &str) -> bool {
    let Some((_, val)) = el.attrs.iter().find(|(k, _)| k == "class") else {
        return false;
    };
    val.split(|c: char| c.is_ascii() && is_css_ws(c as u8))
        .any(|tok| !tok.is_empty() && eq_id_or_class(doc, tok, target))
}

pub(crate) fn has_id(doc: &Document, el: &Element, target: &str) -> bool {
    el.attrs
        .iter()
        .find(|(k, _)| k == "id")
        .is_some_and(|(_, v)| eq_id_or_class(doc, v, target))
}

pub(crate) fn matches_tag(el: &Element, target: &str) -> bool {
    if el.ns == "html" {
        el.tag.eq_ignore_ascii_case(target)
    } else {
        el.tag == target
    }
}

/// Fast path for simple `#id`, `.class`, or `tag` queries in `query_all`.
enum FastQuery<'a> {
    Id(&'a str),
    Class(&'a str),
    Tag(&'a str),
}

fn detect_raw_fast_query(selector: &str) -> Option<FastQuery<'_>> {
    let trimmed = selector.trim_matches(|c: char| c.is_ascii() && is_css_ws(c as u8));
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes[0] == b'#' {
        let rest = &trimmed[1..];
        if is_plain_ascii_ident(rest) {
            return Some(FastQuery::Id(rest));
        }
    } else if bytes[0] == b'.' {
        let rest = &trimmed[1..];
        if is_plain_ascii_ident(rest) {
            return Some(FastQuery::Class(rest));
        }
    } else if is_plain_ascii_ident(trimmed) {
        return Some(FastQuery::Tag(trimmed));
    }
    None
}

fn run_fast_query(doc: &Document, root: NodeId, q: FastQuery<'_>) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.children(root).iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        if let Some(el) = doc.element(n) {
            let hit = match q {
                FastQuery::Id(id) => has_id(doc, el, id),
                FastQuery::Class(cls) => has_class(doc, el, cls),
                FastQuery::Tag(tag) => matches_tag(el, tag),
            };
            if hit {
                out.push(n);
            }
        }
        let kids = doc.children(n);
        if !kids.is_empty() {
            stack.extend(kids.iter().rev().copied());
        }
    }
    out
}

pub(crate) fn query_all_impl(doc: &Document, root: NodeId, selector: &str) -> Result<Vec<NodeId>> {
    if doc.get(root).is_none() {
        // Still validate selector syntax before returning empty.
        let _ = parse_selector_list(selector)?;
        return Ok(Vec::new());
    }
    if let Some(fq) = detect_raw_fast_query(selector) {
        return Ok(run_fast_query(doc, root, fq));
    }
    let list = parse_selector_list(selector)?;
    // Post-parse fast path (e.g. escaped `#\31 23`, `.\31 23`, or `/* c */ div`).
    if list.items.len() == 1 {
        let sel = &list.items[0];
        if sel.pseudo.is_none()
            && sel.complex.parts.len() == 1
            && sel.complex.parts[0].simples.len() == 1
        {
            match &sel.complex.parts[0].simples[0] {
                SimpleSelector::Id(id) => return Ok(run_fast_query(doc, root, FastQuery::Id(id))),
                SimpleSelector::Class(c) => {
                    return Ok(run_fast_query(doc, root, FastQuery::Class(c)))
                }
                SimpleSelector::Type(NsMatch::Any, t) => {
                    return Ok(run_fast_query(doc, root, FastQuery::Tag(t)))
                }
                _ => {}
            }
        }
    }

    let state = InteractionState::default();
    let ctx = MatchCtx { doc, state: &state, scope: scope_for_root(doc, root) };
    let mut cache = MatchCache::for_query(doc, root);

    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.children(root).iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        if doc.element(n).is_some() {
            let matched = list
                .items
                .iter()
                .any(|s| s.pseudo.is_none() && matches_complex(&s.complex, n, ctx, &mut cache));
            if matched {
                out.push(n);
            }
        }
        let kids = doc.children(n);
        if !kids.is_empty() {
            stack.extend(kids.iter().rev().copied());
        }
    }
    Ok(out)
}

pub(crate) fn matches_str_impl(doc: &Document, node: NodeId, selector: &str) -> Result<bool> {
    let list = parse_selector_list(selector)?;
    if doc.get(node).and_then(|_| doc.element(node)).is_none() {
        return Ok(false);
    }
    let state = InteractionState::default();
    let ctx = MatchCtx { doc, state: &state, scope: Some(node) };
    let mut cache = MatchCache::for_single();
    Ok(list
        .items
        .iter()
        .any(|s| s.pseudo.is_none() && matches_complex(&s.complex, node, ctx, &mut cache)))
}

/// Matches one rule's selector. Inside a style pass (`begin_pass`) it shares that pass's
/// cache and ancestor filter; outside one it starts a cache of its own.
pub(crate) fn matches_selector_impl(
    complex: &ComplexSelector,
    anc: &[u32],
    doc: &Document,
    node: NodeId,
    state: &InteractionState,
) -> bool {
    if doc.get(node).and_then(|_| doc.element(node)).is_none() {
        return false;
    }
    let in_pass = PASS.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else { return None };
        let pass = slot.as_mut().filter(|p| p.serves(doc, state))?;
        if !anc.is_empty() && pass.filter.rejects(doc, node, anc) {
            return Some(false);
        }
        let ctx = MatchCtx { doc, state, scope: pass.scope };
        let hit = matches_complex(complex, node, ctx, &mut pass.cache);
        pass.cache.trim();
        Some(hit)
    });
    if let Some(hit) = in_pass {
        return hit;
    }
    let ctx = MatchCtx { doc, state, scope: default_scope(doc) };
    let mut cache = MatchCache::for_single();
    matches_complex(complex, node, ctx, &mut cache)
}

/// One style pass over one document: a match cache shared by every rule and element, and a
/// filter of the walk's ancestors that rejects descendant selectors without walking up.
struct Pass {
    doc: *const Document,
    state: (Option<NodeId>, Option<NodeId>, Option<NodeId>),
    scope: Option<NodeId>,
    cache: MatchCache,
    filter: AncestorFilter,
}

impl Pass {
    fn serves(&self, doc: &Document, s: &InteractionState) -> bool {
        std::ptr::eq(self.doc, doc) && self.state == (s.hovered, s.focused, s.active)
    }
}

thread_local! {
    static PASS: std::cell::RefCell<Option<Pass>> = const { std::cell::RefCell::new(None) };
}

/// A style pass in progress on this thread; dropping it puts back any pass it replaced.
pub(crate) struct PassGuard {
    prev: Option<Pass>,
}

impl PassGuard {
    /// `whole_tree` works `:has` out once for every element, which pays off only when the
    /// pass styles the whole tree; a pass for a few elements asks per element instead.
    pub(crate) fn begin(doc: &Document, state: &InteractionState, whole_tree: bool) -> Self {
        let pass = Pass {
            doc,
            state: (state.hovered, state.focused, state.active),
            scope: default_scope(doc),
            cache: if whole_tree { MatchCache::for_query(doc, Document::ROOT) } else { MatchCache::for_single() },
            filter: AncestorFilter::default(),
        };
        Self { prev: PASS.with(|c| c.borrow_mut().replace(pass)) }
    }
}

impl Drop for PassGuard {
    fn drop(&mut self) {
        let prev = self.prev.take();
        PASS.with(|c| *c.borrow_mut() = prev);
    }
}

/// The walk entered `node`: its descendants come next.
pub(crate) fn pass_enter(doc: &Document, node: NodeId) {
    PASS.with(|c| {
        if let Ok(mut slot) = c.try_borrow_mut() {
            if let Some(p) = slot.as_mut().filter(|p| std::ptr::eq(p.doc, doc)) {
                p.filter.enter(doc, node);
            }
        }
    });
}

/// The walk left the element entered last.
pub(crate) fn pass_leave() {
    PASS.with(|c| {
        if let Ok(mut slot) = c.try_borrow_mut() {
            if let Some(p) = slot.as_mut() {
                p.filter.leave();
            }
        }
    });
}

const FILTER_BITS: usize = 4096;

/// Counts of the tags, ids and classes of the elements the walk is inside, by hash.
/// A zero count proves a required ancestor is missing; a non-zero one proves nothing.
struct AncestorFilter {
    counts: Box<[u32; FILTER_BITS]>,
    hashes: Vec<u32>,
    marks: Vec<(usize, NodeId)>,
}

impl Default for AncestorFilter {
    fn default() -> Self {
        Self { counts: Box::new([0; FILTER_BITS]), hashes: Vec::new(), marks: Vec::new() }
    }
}

impl AncestorFilter {
    fn enter(&mut self, doc: &Document, node: NodeId) {
        let Some(el) = doc.element(node) else { return };
        self.marks.push((self.hashes.len(), node));
        let add = |h: u32, f: &mut Self| {
            f.counts[h as usize % FILTER_BITS] += 1;
            f.hashes.push(h);
        };
        add(feature_hash(b't', &el.tag), self);
        if let Some((_, v)) = el.attrs.iter().find(|(k, _)| k == "id") {
            add(feature_hash(b'#', v), self);
        }
        if let Some((_, v)) = el.attrs.iter().find(|(k, _)| k == "class") {
            for tok in v.split(|c: char| c.is_ascii() && is_css_ws(c as u8)).filter(|t| !t.is_empty()) {
                add(feature_hash(b'.', tok), self);
            }
        }
    }

    fn leave(&mut self) {
        let Some((mark, _)) = self.marks.pop() else { return };
        for h in self.hashes.drain(mark..) {
            self.counts[h as usize % FILTER_BITS] -= 1;
        }
    }

    /// True only when `node` sits right below the walk's position and some required
    /// ancestor feature is absent there.
    fn rejects(&self, doc: &Document, node: NodeId, anc: &[u32]) -> bool {
        let mut parent = doc.parent(node);
        while let Some(p) = parent {
            if doc.element(p).is_some() {
                break;
            }
            parent = doc.parent(p);
        }
        let top = self.marks.last().map(|m| m.1);
        if parent != top {
            return false;
        }
        anc.iter().any(|&h| self.counts[h as usize % FILTER_BITS] == 0)
    }
}

/// FNV-1a over the ASCII-lowercased name, so quirks-mode and HTML case rules only add matches.
pub(crate) fn feature_hash(kind: u8, name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5 ^ kind as u32;
    h = h.wrapping_mul(0x0100_0193);
    for b in name.bytes() {
        h ^= b.to_ascii_lowercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Hashes of the features an element's ancestors must have for `complex` to match it:
/// every compound left of a child or descendant combinator is an ancestor (and so is
/// anything above a sibling of the subject, as siblings share a parent).
pub(crate) fn ancestor_hashes(complex: &ComplexSelector) -> Box<[u32]> {
    let mut out: Vec<u32> = Vec::new();
    for (i, comb) in complex.combinators.iter().enumerate() {
        if !matches!(comb, Combinator::Child | Combinator::Descendant) {
            continue;
        }
        for simple in &complex.parts[i].simples {
            let h = match simple {
                SimpleSelector::Id(v) => feature_hash(b'#', v),
                SimpleSelector::Class(v) => feature_hash(b'.', v),
                SimpleSelector::Type(NsMatch::Any, v) => feature_hash(b't', v),
                _ => continue,
            };
            if !out.contains(&h) && out.len() < 8 {
                out.push(h);
            }
        }
    }
    out.into_boxed_slice()
}

/// Evaluates whether `node` matches `complex` using memoized DP (non-exponential on deep trees).
pub(crate) fn matches_complex(
    complex: &ComplexSelector,
    node: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    if complex.parts.is_empty() {
        return false;
    }
    let last = complex.parts.len() - 1;
    matches_step(complex, last, node, ctx, cache)
}

fn matches_step(
    complex: &ComplexSelector,
    step: usize,
    node: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    // The first part, and any selector of up to two parts, can't backtrack: remembering costs more than asking.
    if step == 0 || complex.parts.len() <= 2 {
        return matches_compound(&complex.parts[step], node, ctx, cache) && (step == 0 || match complex.combinators[step - 1] {
            Combinator::Child => ctx.doc.parent(node).is_some_and(|p| ctx.doc.element(p).is_some() && matches_step(complex, 0, p, ctx, cache)),
            Combinator::Descendant => {
                let mut up = ctx.doc.parent(node);
                loop {
                    match up {
                        Some(p) if ctx.doc.element(p).is_some() => {
                            if matches_step(complex, 0, p, ctx, cache) { break true }
                            up = ctx.doc.parent(p);
                        }
                        _ => break false,
                    }
                }
            }
            Combinator::NextSibling => cache.prev_elem_sibling(ctx.doc, node).is_some_and(|p| matches_step(complex, 0, p, ctx, cache)),
            Combinator::SubsequentSibling => matches_any_prev_sibling(complex, 0, node, ctx, cache),
        });
    }
    let key = (sel_key(complex), step, node);
    if let Some(&cached) = cache.step_memo.get(&key) {
        return cached;
    }
    if !matches_compound(&complex.parts[step], node, ctx, cache) {
        cache.step_memo.insert(key, false);
        return false;
    }
    let res = if step == 0 {
        true
    } else {
        match complex.combinators[step - 1] {
            Combinator::Child => match ctx.doc.parent(node) {
                Some(p) if ctx.doc.element(p).is_some() => {
                    matches_step(complex, step - 1, p, ctx, cache)
                }
                _ => false,
            },
            Combinator::Descendant => matches_any_ancestor(complex, step - 1, node, ctx, cache),
            Combinator::NextSibling => match cache.prev_elem_sibling(ctx.doc, node) {
                Some(prev) => matches_step(complex, step - 1, prev, ctx, cache),
                None => false,
            },
            Combinator::SubsequentSibling => {
                matches_any_prev_sibling(complex, step - 1, node, ctx, cache)
            }
        }
    };
    cache.step_memo.insert(key, res);
    res
}

/// Iterative memoized ancestor check: avoids both exponential backtracking and call-stack overflow.
fn matches_any_ancestor(
    complex: &ComplexSelector,
    step: usize,
    start: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    let mut chain = Vec::new();
    let mut cur = start;
    let found = loop {
        let key = (sel_key(complex), step, cur);
        if let Some(&cached) = cache.anc_memo.get(&key) {
            break cached;
        }
        chain.push(cur);
        let Some(p) = ctx.doc.parent(cur) else {
            break false;
        };
        if ctx.doc.element(p).is_none() {
            break false;
        }
        if matches_step(complex, step, p, ctx, cache) {
            break true;
        }
        cur = p;
    };
    for n in chain {
        cache.anc_memo.insert((sel_key(complex), step, n), found);
    }
    found
}

/// Iterative memoized previous-sibling check.
fn matches_any_prev_sibling(
    complex: &ComplexSelector,
    step: usize,
    start: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    let mut chain = Vec::new();
    let mut cur = start;
    let found = loop {
        let key = (sel_key(complex), step, cur);
        if let Some(&cached) = cache.sib_memo.get(&key) {
            break cached;
        }
        chain.push(cur);
        let Some(prev) = cache.prev_elem_sibling(ctx.doc, cur) else {
            break false;
        };
        if matches_step(complex, step, prev, ctx, cache) {
            break true;
        }
        cur = prev;
    };
    for n in chain {
        cache.sib_memo.insert((sel_key(complex), step, n), found);
    }
    found
}

fn matches_compound(
    comp: &CompoundSelector,
    node: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    let Some(el) = ctx.doc.element(node) else {
        return false;
    };
    for simple in &comp.simples {
        if !matches_simple(simple, node, el, ctx, cache) {
            return false;
        }
    }
    true
}

fn matches_simple(
    simple: &SimpleSelector,
    node: NodeId,
    el: &Element,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    match simple {
        SimpleSelector::Universal(ns) => matches_ns(el, ns),
        SimpleSelector::Type(ns, tag) => matches_ns(el, ns) && matches_tag(el, tag),
        SimpleSelector::Id(id) => has_id(ctx.doc, el, id),
        SimpleSelector::Class(cls) => has_class(ctx.doc, el, cls),
        SimpleSelector::Attr(attr) => matches_attr(el, attr),
        SimpleSelector::PseudoClass(pc) => matches_pseudo(pc, node, el, ctx, cache),
    }
}

fn matches_ns(el: &Element, ns: &NsMatch) -> bool {
    match ns {
        NsMatch::Any => true,
        NsMatch::None => el.ns.is_empty(),
    }
}

fn matches_attr(el: &Element, attr: &AttrSelector) -> bool {
    let is_html = el.ns == "html";
    let found = el.attrs.iter().find(|(k, _)| {
        if is_html { k.eq_ignore_ascii_case(&attr.name) } else { k == &attr.name }
    });
    let Some((_, val)) = found else {
        return false;
    };
    if attr.op == AttrOp::Exists {
        return true;
    }
    let ci = match attr.case {
        CaseFlag::Insensitive => true,
        CaseFlag::Sensitive => false,
        CaseFlag::Default => {
            is_html && HTML_CI_ATTRS.binary_search(&attr.name.to_ascii_lowercase().as_str()).is_ok()
        }
    };
    let needle = attr.value.as_str();
    match attr.op {
        AttrOp::Exists => true,
        AttrOp::Equals => cmp_str(val, needle, ci),
        AttrOp::Includes => {
            if needle.is_empty() || needle.bytes().any(is_css_ws) {
                return false;
            }
            val.split(|c: char| c.is_ascii() && is_css_ws(c as u8))
                .any(|w| !w.is_empty() && cmp_str(w, needle, ci))
        }
        AttrOp::DashMatch => {
            if cmp_str(val, needle, ci) {
                return true;
            }
            if val.len() > needle.len() && val.is_char_boundary(needle.len()) {
                let (prefix, rest) = val.split_at(needle.len());
                rest.starts_with('-') && cmp_str(prefix, needle, ci)
            } else {
                false
            }
        }
        AttrOp::Prefix => {
            if needle.is_empty() {
                return false;
            }
            if ci {
                starts_with_ascii_ci(val, needle)
            } else {
                val.starts_with(needle)
            }
        }
        AttrOp::Suffix => {
            if needle.is_empty() {
                return false;
            }
            if ci {
                ends_with_ascii_ci(val, needle)
            } else {
                val.ends_with(needle)
            }
        }
        AttrOp::Substring => {
            if needle.is_empty() {
                return false;
            }
            if ci {
                contains_ascii_ci(val, needle)
            } else {
                val.contains(needle)
            }
        }
    }
}

fn cmp_str(a: &str, b: &str, ci: bool) -> bool {
    if ci { a.eq_ignore_ascii_case(b) } else { a == b }
}

fn starts_with_ascii_ci(hay: &str, needle: &str) -> bool {
    hay.len() >= needle.len()
        && hay.is_char_boundary(needle.len())
        && hay[..needle.len()].eq_ignore_ascii_case(needle)
}

fn ends_with_ascii_ci(hay: &str, needle: &str) -> bool {
    hay.len() >= needle.len()
        && hay.is_char_boundary(hay.len() - needle.len())
        && hay[hay.len() - needle.len()..].eq_ignore_ascii_case(needle)
}

fn contains_ascii_ci(hay: &str, needle: &str) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    let hb = hay.as_bytes();
    let nb = needle.as_bytes();
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

fn matches_pseudo(
    pc: &PseudoClass,
    node: NodeId,
    el: &Element,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    match pc {
        PseudoClass::Is(list) | PseudoClass::Where(list) => {
            list.iter().any(|s| matches_complex(s, node, ctx, cache))
        }
        PseudoClass::Not(list) => !list.iter().any(|s| matches_complex(s, node, ctx, cache)),
        PseudoClass::Has { items, .. } => matches_has(items as *const Vec<RelativeSelector> as usize, items, node, ctx, cache),
        PseudoClass::Root => matches!(
            ctx.doc.parent(node).map(|p| &ctx.doc.node(p).data),
            Some(NodeData::Document)
        ),
        PseudoClass::Empty => ctx.doc.children(node).iter().all(|&c| match &ctx.doc.node(c).data {
            NodeData::Comment(_) => true,
            NodeData::Text(t) => t.is_empty(),
            _ => false,
        }),
        PseudoClass::FirstChild => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| s.index == 1)
        }
        PseudoClass::LastChild => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| s.index == s.total)
        }
        PseudoClass::OnlyChild => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| s.total == 1)
        }
        PseudoClass::FirstOfType => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| s.type_index == 1)
        }
        PseudoClass::LastOfType => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| s.type_index == s.type_total)
        }
        PseudoClass::OnlyOfType => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| s.type_total == 1)
        }
        PseudoClass::NthChild(anb, None) => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| anb.matches(s.index))
        }
        PseudoClass::NthLastChild(anb, None) => cache
            .sibling_info(ctx.doc, node)
            .is_some_and(|s| anb.matches(s.total - s.index + 1)),
        PseudoClass::NthChild(anb, Some(of)) => {
            nth_child_of(ctx, cache, node, *anb, of, false)
        }
        PseudoClass::NthLastChild(anb, Some(of)) => {
            nth_child_of(ctx, cache, node, *anb, of, true)
        }
        PseudoClass::NthOfType(anb) => {
            cache.sibling_info(ctx.doc, node).is_some_and(|s| anb.matches(s.type_index))
        }
        PseudoClass::NthLastOfType(anb) => cache
            .sibling_info(ctx.doc, node)
            .is_some_and(|s| anb.matches(s.type_total - s.type_index + 1)),
        PseudoClass::Checked => is_checked(el),
        PseudoClass::Disabled => is_disabled(ctx.doc, node, el),
        PseudoClass::Enabled => is_disableable(el) && !is_disabled(ctx.doc, node, el),
        PseudoClass::Required => is_required(el),
        PseudoClass::Optional => is_optional(el),
        PseudoClass::ReadWrite => is_read_write(ctx.doc, node, el),
        PseudoClass::ReadOnly => !is_read_write(ctx.doc, node, el),
        PseudoClass::PlaceholderShown => is_placeholder_shown(ctx.doc, node, el),
        PseudoClass::Link | PseudoClass::AnyLink => is_link(el),
        PseudoClass::Visited => false,
        PseudoClass::Hover => {
            ctx.state.hovered.is_some_and(|h| ctx.doc.is_ancestor(node, h))
        }
        PseudoClass::Active => {
            ctx.state.active.is_some_and(|a| ctx.doc.is_ancestor(node, a))
        }
        PseudoClass::Focus | PseudoClass::FocusVisible => ctx.state.focused == Some(node),
        PseudoClass::FocusWithin => {
            ctx.state.focused.is_some_and(|f| ctx.doc.is_ancestor(node, f))
        }
        PseudoClass::Target => false,
        PseudoClass::Lang(ranges) => matches_lang(ctx.doc, node, ranges),
        PseudoClass::Open => el.ns=="html" && matches!(el.tag.as_str(), "details" | "dialog") && has_attr_ci(el, "open"),
        PseudoClass::Heading(mask) => {
            el.ns=="html" && matches!(el.tag.as_bytes(), [b'h', b'1'..=b'6']) &&
                mask & (1 << (el.tag.as_bytes()[1] - b'0')) != 0
        }
        PseudoClass::Dir(dir) => matches_dir(ctx.doc, node, dir),
        PseudoClass::Defined => el.ns != "html" || !el.tag.contains('-'),
        PseudoClass::Scope => ctx.scope == Some(node),
        PseudoClass::Host(inner) => {
            if el.shadow_root.is_none() {
                return false;
            }
            match inner {
                None => true,
                Some(comp) => matches_compound(comp, node, ctx, cache),
            }
        }
    }
}

/// Evaluates `:has(R1, R2, ...)` without exponential blowup:
/// - In `query_all` (`batch_mode`): runs O(m * N) backward DP once per `:has` expr, then O(1) lookup.
/// - In single-node `matches`: runs O(m * |reachable|) forward DP from `anchor`, memoized.
fn matches_has(
    has_id: usize,
    items: &[RelativeSelector],
    anchor: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    let hit = matches_has_inner(has_id, items, anchor, ctx, cache);
    record_has(has_id, items, anchor, hit);
    hit
}

fn matches_has_inner(
    has_id: usize,
    items: &[RelativeSelector],
    anchor: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    if cache.batch_mode {
        if !cache.has_sets.contains_key(&has_id) {
            let mut matched_anchors = HashSet::new();
            for rel in items {
                compute_has_backward(rel, ctx, cache, &mut matched_anchors);
            }
            cache.has_sets.insert(has_id, matched_anchors);
        }
        return cache.has_sets.get(&has_id).is_some_and(|set| set.contains(&anchor));
    }

    let key = (has_id, anchor);
    if let Some(&cached) = cache.has_single.get(&key) {
        return cached;
    }
    let hit = items.iter().any(|rel| eval_has_forward(rel, anchor, ctx, cache));
    cache.has_single.insert(key, hit);
    hit
}

/// The `:has()` answers style passes relied on, by (selector address, anchor element), so a
/// later DOM change can find which of them flipped instead of restyling the whole page.
#[derive(Default)]
pub(crate) struct HasRecord {
    pub(crate) results: HashMap<(usize, NodeId), bool>,
    pub(crate) sels: HashMap<usize, std::sync::Arc<Vec<RelativeSelector>>>,
}

thread_local! {
    static HAS_REC: std::cell::RefCell<Option<HasRecord>> = const { std::cell::RefCell::new(None) };
}

fn record_has(has_id: usize, items: &[RelativeSelector], anchor: NodeId, hit: bool) {
    HAS_REC.with(|c| {
        if let Ok(mut slot) = c.try_borrow_mut() {
            if let Some(rec) = slot.as_mut() {
                rec.results.insert((has_id, anchor), hit);
                rec.sels.entry(has_id).or_insert_with(|| std::sync::Arc::new(items.to_vec()));
            }
        }
    });
}

/// Starts recording `:has()` answers on this thread into `rec`; `has_record_end` gives it back.
pub(crate) fn has_record_begin(rec: HasRecord) {
    HAS_REC.with(|c| *c.borrow_mut() = Some(rec));
}

pub(crate) fn has_record_end() -> HasRecord {
    HAS_REC.with(|c| c.borrow_mut().take()).unwrap_or_default()
}

/// Asks each recorded `:has()` again on the live document; returns the anchors whose answer changed.
pub(crate) fn has_flipped(
    doc: &Document,
    state: &InteractionState,
    rec: &HasRecord,
    anchors: &HashSet<NodeId>,
) -> Vec<NodeId> {
    let ctx = MatchCtx { doc, state, scope: default_scope(doc) };
    let mut cache = MatchCache::for_single();
    let mut out: Vec<NodeId> = Vec::new();
    let mut flipped: HashSet<NodeId> = HashSet::new();
    for (&(has_id, anchor), &was) in &rec.results {
        if !anchors.contains(&anchor) || flipped.contains(&anchor) || doc.element(anchor).is_none() {
            continue;
        }
        let Some(items) = rec.sels.get(&has_id) else {
            out.push(anchor);
            flipped.insert(anchor);
            continue;
        };
        let id = std::sync::Arc::as_ptr(items) as usize;
        let now = matches_has_inner(id, items, anchor, ctx, &mut cache);
        if now != was {
            out.push(anchor);
            flipped.insert(anchor);
        }
    }
    out.sort_unstable();
    out
}

/// Backward DP for `query_all`: computes all anchor nodes matching `rel` in O(m * N).
fn compute_has_backward(
    rel: &RelativeSelector,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
    out_anchors: &mut HashSet<NodeId>,
) {
    let parts = &rel.selector.parts;
    if parts.is_empty() {
        return;
    }
    let all = cache.all_elements(ctx.doc);
    let mut valid: Vec<NodeId> = all
        .into_iter()
        .filter(|&n| matches_compound(&parts[parts.len() - 1], n, ctx, cache))
        .collect();

    for i in (0..parts.len()).rev() {
        if valid.is_empty() {
            return;
        }
        let comb = if i == 0 { rel.combinator } else { rel.selector.combinators[i - 1] };
        let reached = inverse_combinator(comb, &valid, ctx.doc, cache);
        if i == 0 {
            out_anchors.extend(reached);
            return;
        }
        valid = reached
            .into_iter()
            .filter(|&n| matches_compound(&parts[i - 1], n, ctx, cache))
            .collect();
    }
}

fn inverse_combinator(
    comb: Combinator,
    nodes: &[NodeId],
    doc: &Document,
    cache: &mut MatchCache,
) -> Vec<NodeId> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    match comb {
        Combinator::Child => {
            for &n in nodes {
                if let Some(p) = doc.parent(n) {
                    if doc.element(p).is_some() && seen.insert(p) {
                        out.push(p);
                    }
                }
            }
        }
        Combinator::Descendant => {
            for &n in nodes {
                let mut cur = doc.parent(n);
                while let Some(p) = cur {
                    if doc.element(p).is_none() {
                        break;
                    }
                    if !seen.insert(p) {
                        // All ancestors above `p` were already collected.
                        break;
                    }
                    out.push(p);
                    cur = doc.parent(p);
                }
            }
        }
        Combinator::NextSibling => {
            for &n in nodes {
                if let Some(prev) = cache.prev_elem_sibling(doc, n) {
                    if seen.insert(prev) {
                        out.push(prev);
                    }
                }
            }
        }
        Combinator::SubsequentSibling => {
            for &n in nodes {
                let mut cur = cache.prev_elem_sibling(doc, n);
                while let Some(prev) = cur {
                    if !seen.insert(prev) {
                        break;
                    }
                    out.push(prev);
                    cur = cache.prev_elem_sibling(doc, prev);
                }
            }
        }
    }
    out
}

/// Forward DP for single-node `matches`: O(m * |reachable(anchor)|), never exponential.
fn eval_has_forward(
    rel: &RelativeSelector,
    anchor: NodeId,
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
) -> bool {
    let parts = &rel.selector.parts;
    if parts.is_empty() {
        return false;
    }
    let mut frontier = vec![anchor];
    for i in 0..parts.len() {
        let comb = if i == 0 { rel.combinator } else { rel.selector.combinators[i - 1] };
        let cands = forward_combinator(comb, &frontier, ctx.doc, cache);
        if i == parts.len() - 1 {
            return cands.into_iter().any(|n| matches_compound(&parts[i], n, ctx, cache));
        }
        frontier = cands
            .into_iter()
            .filter(|&n| matches_compound(&parts[i], n, ctx, cache))
            .collect();
        if frontier.is_empty() {
            return false;
        }
    }
    false
}

fn forward_combinator(
    comb: Combinator,
    nodes: &[NodeId],
    doc: &Document,
    cache: &mut MatchCache,
) -> Vec<NodeId> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    match comb {
        Combinator::Child => {
            for &n in nodes {
                for &c in doc.children(n) {
                    if doc.element(c).is_some() && seen.insert(c) {
                        out.push(c);
                    }
                }
            }
        }
        Combinator::Descendant => {
            let mut stack: Vec<NodeId> = Vec::new();
            for &n in nodes {
                for &c in doc.children(n) {
                    if seen.insert(c) {
                        stack.push(c);
                    }
                }
            }
            while let Some(c) = stack.pop() {
                if doc.element(c).is_some() {
                    out.push(c);
                }
                for &gc in doc.children(c) {
                    if seen.insert(gc) {
                        stack.push(gc);
                    }
                }
            }
        }
        Combinator::NextSibling => {
            for &n in nodes {
                if let Some(next) = cache.next_elem_sibling(doc, n) {
                    if seen.insert(next) {
                        out.push(next);
                    }
                }
            }
        }
        Combinator::SubsequentSibling => {
            for &n in nodes {
                let mut cur = cache.next_elem_sibling(doc, n);
                while let Some(next) = cur {
                    if !seen.insert(next) {
                        break;
                    }
                    out.push(next);
                    cur = cache.next_elem_sibling(doc, next);
                }
            }
        }
    }
    out
}

fn nth_child_of(
    ctx: MatchCtx<'_>,
    cache: &mut MatchCache,
    node: NodeId,
    anb: AnPlusB,
    of: &[ComplexSelector],
    from_end: bool,
) -> bool {
    let Some(parent) = ctx.doc.parent(node) else {
        return false;
    };
    if !of.iter().any(|s| matches_complex(s, node, ctx, cache)) {
        return false;
    }
    let kids = ctx.doc.children(parent);
    let mut count = 0usize;
    if from_end {
        for &c in kids.iter().rev() {
            if ctx.doc.element(c).is_some() && of.iter().any(|s| matches_complex(s, c, ctx, cache))
            {
                count += 1;
                if c == node {
                    return anb.matches(count);
                }
            }
        }
    } else {
        for &c in kids {
            if ctx.doc.element(c).is_some() && of.iter().any(|s| matches_complex(s, c, ctx, cache))
            {
                count += 1;
                if c == node {
                    return anb.matches(count);
                }
            }
        }
    }
    false
}

fn has_attr_ci(el: &Element, name: &str) -> bool {
    el.attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
}

fn get_attr_ci<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn is_checked(el: &Element) -> bool {
    if el.ns != "html" {
        return false;
    }
    match el.tag.as_str() {
        "input" => {
            let ty = get_attr_ci(el, "type").unwrap_or("text");
            (ty.eq_ignore_ascii_case("checkbox") || ty.eq_ignore_ascii_case("radio"))
                && el.checked.unwrap_or_else(|| has_attr_ci(el, "checked"))
        }
        "option" => has_attr_ci(el, "selected"),
        _ => false,
    }
}

fn is_disableable(el: &Element) -> bool {
    el.ns == "html"
        && matches!(
            el.tag.as_str(),
            "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
        )
}

fn is_disabled(doc: &Document, node: NodeId, el: &Element) -> bool {
    if !is_disableable(el) {
        return false;
    }
    if has_attr_ci(el, "disabled") {
        return true;
    }
    if el.tag == "option" {
        if let Some(p) = doc.parent(node) {
            if let Some(pe) = doc.element(p) {
                if pe.ns == "html" && pe.tag == "optgroup" && has_attr_ci(pe, "disabled") {
                    return true;
                }
            }
        }
    }
    if matches!(el.tag.as_str(), "button" | "input" | "select" | "textarea") {
        let mut child = node;
        let mut cur = doc.parent(node);
        while let Some(anc) = cur {
            if let Some(ae) = doc.element(anc) {
                if ae.ns == "html" && ae.tag == "fieldset" && has_attr_ci(ae, "disabled") {
                    let first_legend = doc.children(anc).iter().copied().find(|&c| {
                        doc.element(c).is_some_and(|ce| ce.ns == "html" && ce.tag == "legend")
                    });
                    let inside_first_legend =
                        first_legend.is_some_and(|leg| doc.is_ancestor(leg, child));
                    if !inside_first_legend {
                        return true;
                    }
                }
            }
            child = anc;
            cur = doc.parent(anc);
        }
    }
    false
}

fn input_supports_required(el: &Element) -> bool {
    let ty = get_attr_ci(el, "type").unwrap_or("text");
    !matches!(
        ty.to_ascii_lowercase().as_str(),
        "hidden" | "range" | "color" | "button" | "submit" | "reset" | "image"
    )
}

fn is_required(el: &Element) -> bool {
    if el.ns != "html" {
        return false;
    }
    match el.tag.as_str() {
        "input" => input_supports_required(el) && has_attr_ci(el, "required"),
        "select" | "textarea" => has_attr_ci(el, "required"),
        _ => false,
    }
}

fn is_optional(el: &Element) -> bool {
    if el.ns != "html" {
        return false;
    }
    matches!(el.tag.as_str(), "input" | "select" | "textarea") && !is_required(el)
}

fn input_is_editable_type(el: &Element) -> bool {
    let ty = get_attr_ci(el, "type").unwrap_or("text");
    !matches!(
        ty.to_ascii_lowercase().as_str(),
        "hidden"
            | "range"
            | "color"
            | "checkbox"
            | "radio"
            | "file"
            | "submit"
            | "image"
            | "reset"
            | "button"
    )
}

fn is_contenteditable(doc: &Document, node: NodeId) -> bool {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if let Some(e) = doc.element(n) {
            if e.ns == "html" {
                if let Some(v) = get_attr_ci(e, "contenteditable") {
                    if v.is_empty()
                        || v.eq_ignore_ascii_case("true")
                        || v.eq_ignore_ascii_case("plaintext-only")
                    {
                        return true;
                    }
                    if v.eq_ignore_ascii_case("false") {
                        return false;
                    }
                }
            }
        }
        cur = doc.parent(n);
    }
    false
}

fn is_read_write(doc: &Document, node: NodeId, el: &Element) -> bool {
    if el.ns != "html" {
        return false;
    }
    match el.tag.as_str() {
        "input" => {
            input_is_editable_type(el)
                && !has_attr_ci(el, "readonly")
                && !is_disabled(doc, node, el)
        }
        "textarea" => !has_attr_ci(el, "readonly") && !is_disabled(doc, node, el),
        _ => is_contenteditable(doc, node),
    }
}

fn is_placeholder_shown(doc: &Document, node: NodeId, el: &Element) -> bool {
    if el.ns != "html" {
        return false;
    }
    let Some(ph) = get_attr_ci(el, "placeholder") else {
        return false;
    };
    if ph.is_empty() {
        return false;
    }
    match el.tag.as_str() {
        "input" => {
            let ty = get_attr_ci(el, "type").unwrap_or("text");
            let supports = !matches!(
                ty.to_ascii_lowercase().as_str(),
                "hidden"
                    | "range"
                    | "color"
                    | "checkbox"
                    | "radio"
                    | "file"
                    | "submit"
                    | "image"
                    | "reset"
                    | "button"
                    | "date"
                    | "month"
                    | "week"
                    | "time"
                    | "datetime-local"
            );
            supports && get_attr_ci(el, "value").unwrap_or("").is_empty()
        }
        "textarea" => {
            get_attr_ci(el, "value").unwrap_or("").is_empty() && doc.text_content(node).is_empty()
        }
        _ => false,
    }
}

fn is_link(el: &Element) -> bool {
    el.ns == "html" && matches!(el.tag.as_str(), "a" | "area") && has_attr_ci(el, "href")
}

fn element_lang<'a>(doc: &'a Document, node: NodeId) -> Option<&'a str> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if let Some(el) = doc.element(n) {
            if let Some(lang) = get_attr_ci(el, "lang").or_else(|| get_attr_ci(el, "xml:lang")) {
                return if lang.is_empty() { None } else { Some(lang) };
            }
        }
        cur = doc.parent(n);
    }
    None
}

/// RFC 4647 extended language range matching (Selectors Level 4 §8.2).
fn matches_lang(doc: &Document, node: NodeId, ranges: &[String]) -> bool {
    let Some(lang) = element_lang(doc, node) else {
        return false;
    };
    let lang_tags: Vec<&str> = lang.split('-').collect();
    if lang_tags.iter().any(|t| t.is_empty() || t.len()>8 || !t.bytes().all(|c| c.is_ascii_alphanumeric())) {
        return false;
    }
    for range in ranges {
        if lang_range_matches(&lang_tags, range) {
            return true;
        }
    }
    false
}

fn lang_range_matches(lang_tags: &[&str], range: &str) -> bool {
    let range_tags: Vec<&str> = range.split('-').collect();
    if range_tags.is_empty() || lang_tags.is_empty() {
        return false;
    }
    if range_tags[0] != "*" && !range_tags[0].eq_ignore_ascii_case(lang_tags[0]) {
        return false;
    }
    let mut ri = 1;
    let mut li = 1;
    while ri < range_tags.len() {
        let rt = range_tags[ri];
        if rt == "*" {
            ri += 1;
            continue;
        }
        if li >= lang_tags.len() {
            return false;
        }
        let lt = lang_tags[li];
        if rt.eq_ignore_ascii_case(lt) {
            ri += 1;
            li += 1;
        } else if lt.len() == 1 {
            // RFC 4647: wildcard cannot skip over singleton subtags (like -x- or -u-).
            return false;
        } else {
            li += 1;
        }
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextDir {
    Ltr,
    Rtl,
}

fn first_strong_dir(doc: &Document, node: NodeId) -> TextDir {
    for n in doc.walk(node) {
        if let NodeData::Text(t) = &doc.node(n).data {
            for ch in t.chars() {
                if is_strong_rtl(ch) {
                    return TextDir::Rtl;
                }
                if is_strong_ltr(ch) {
                    return TextDir::Ltr;
                }
            }
        }
    }
    TextDir::Ltr
}

fn is_strong_rtl(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x0590..=0x05FF // Hebrew
        | 0x0600..=0x06FF // Arabic
        | 0x0700..=0x074F // Syriac
        | 0x0750..=0x077F // Arabic Supplement
        | 0x0780..=0x07BF // Thaana
        | 0x07C0..=0x07FF // NKo
        | 0x08A0..=0x08FF // Arabic Extended-A
        | 0xFB1D..=0xFDFF // Hebrew/Arabic Presentation Forms-A
        | 0xFE70..=0xFEFF // Arabic Presentation Forms-B
        | 0x200F // RLM
    )
}

fn is_strong_ltr(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(ch as u32, 0x00C0..=0x02AF | 0x0370..=0x052F | 0x200E)
}

fn element_dir(doc: &Document, node: NodeId) -> TextDir {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if let Some(el) = doc.element(n) {
            if el.ns == "html" {
                if let Some(dir) = get_attr_ci(el, "dir") {
                    if dir.eq_ignore_ascii_case("ltr") {
                        return TextDir::Ltr;
                    }
                    if dir.eq_ignore_ascii_case("rtl") {
                        return TextDir::Rtl;
                    }
                    if dir.eq_ignore_ascii_case("auto") {
                        return first_strong_dir(doc, n);
                    }
                }
                if el.tag == "bdi" {
                    return first_strong_dir(doc, n);
                }
            }
        }
        cur = doc.parent(n);
    }
    TextDir::Ltr
}

fn matches_dir(doc: &Document, node: NodeId, want: &str) -> bool {
    match want {
        "ltr" => element_dir(doc, node) == TextDir::Ltr,
        "rtl" => element_dir(doc, node) == TextDir::Rtl,
        _ => false,
    }
}
