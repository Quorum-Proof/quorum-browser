//! Stylesheets, selectors and the cascade.

use anvil_dom::Document;
use anvil_types::*;

mod calc;
mod cascade;
mod color;
mod computed;
mod media;
mod parser;
mod pres_hints;
mod property;
mod select;
mod selector_bridge;
mod values;
mod values_complex;
mod values_effects;
mod vars;

#[cfg(test)]
mod tests;

/// Inherited SVG properties a stylesheet may set. Their values sit in `ComputedStyle::custom` under
/// `svg_property_key`; the SVG painter hands them to its renderer.
pub const SVG_PROPERTIES: &[&str] = &[
    "fill", "fill-opacity", "fill-rule", "stroke", "stroke-width", "stroke-opacity", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray", "stroke-dashoffset", "clip-rule",
];
pub fn svg_property_key(name: &str) -> String { format!("--svg:{name}") }
pub use computed::computed_value;
pub use media::media_matches;
pub use select::{matches, query_all};

const UA_CSS: &str = include_str!("ua.css");

/// What a style pass found out about `:has()`, so a later DOM change restyles only where an answer
/// flipped. Belongs to one [`StyleEngine`] and its current sheets.
#[derive(Default)]
pub struct HasLog {
    generation: u64,
    rec: select::HasRecord,
}

impl HasLog {
    /// How many answers are kept.
    pub fn len(&self) -> usize { self.rec.results.len() }
    pub fn is_empty(&self) -> bool { self.rec.results.is_empty() }
}

pub struct StyleEngine {
    /// Bumped whenever the rules change, so a [`HasLog`] from older rules is never trusted.
    generation: u64,
    ua_index: cascade::RuleIndex,
    author_index: cascade::RuleIndex,
    layers: parser::LayerTree,
    font_faces: Vec<(String, String, u16, bool)>,
    next_order: u32,
    default_base_url: String,
}

impl Default for StyleEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Default)]
pub struct InteractionState {
    pub hovered: Option<NodeId>,
    pub focused: Option<NodeId>,
    pub active: Option<NodeId>,
}

impl StyleEngine {
    /// Includes the built-in user agent sheet.
    pub fn new() -> Self {
        let mut ua_index = cascade::RuleIndex::default();
        let mut ua_layers = parser::LayerTree::default();
        let mut ua_order = 0u32;
        let parsed = parser::parse_stylesheet(UA_CSS, "", None, &mut ua_layers, &mut ua_order);
        ua_index.add_rules(parsed.rules, cascade::Origin::Ua);

        Self {
            generation: 1,
            ua_index,
            author_index: cascade::RuleIndex::default(),
            layers: parser::LayerTree::default(),
            font_faces: Vec::new(),
            next_order: 0,
            default_base_url: String::new(),
        }
    }

    /// Author sheet in document order. `url()` values are made absolute with `base_url`.
    /// Returns `@import` URLs to load.
    pub fn add_sheet(&mut self, css: &str, base_url: &str, media: Option<&str>) -> Vec<String> {
        self.generation += 1;
        if self.default_base_url.is_empty() && !base_url.is_empty() {
            self.default_base_url = base_url.to_string();
        }
        let parsed = parser::parse_stylesheet(
            css,
            base_url,
            media,
            &mut self.layers,
            &mut self.next_order,
        );
        self.author_index
            .add_rules(parsed.rules, cascade::Origin::Author);
        self.font_faces.extend(parsed.font_faces);
        parsed.imports
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.author_index.clear();
        self.layers.clear();
        self.font_faces.clear();
        self.next_order = 0;
        self.default_base_url.clear();
    }

    /// `@font-face` rules as (family, url, weight, italic).
    pub fn font_faces(&self) -> Vec<(String, String, u16, bool)> {
        self.font_faces.clone()
    }

    pub fn compute(&self, doc: &Document, view: Viewport, state: &InteractionState) -> StyleMap {
        cascade::compute_styles(
            &self.ua_index,
            &self.author_index,
            &self.layers,
            &self.default_base_url,
            doc,
            view,
            state,
            None,
            None,
        )
    }

    /// Like [`StyleEngine::compute`], and starts `log` afresh with the `:has()` answers it used.
    pub fn compute_logged(&self, doc: &Document, view: Viewport, state: &InteractionState, log: &mut HasLog) -> StyleMap {
        select::has_record_begin(select::HasRecord::default());
        let out = self.compute(doc, view, state);
        log.rec = select::has_record_end();
        log.generation = self.generation;
        out
    }

    /// Restyles the `dirty` elements in one walk, with their ancestors for context, after a DOM
    /// change. `prev` holds the styles from before it. A child of an element whose style came out
    /// different is restyled too, so inherited values never go stale. The caller lays the result,
    /// pseudo-elements included, over `prev`; elements the walk did not reach keep their style.
    /// `dirty` must hold every element whose matching rules may have changed.
    pub fn compute_some(&self, doc: &Document, view: Viewport, state: &InteractionState, prev: &StyleMap, dirty: &[NodeId], log: &mut HasLog) -> StyleMap {
        let mut only: std::collections::HashSet<NodeId> = std::collections::HashSet::with_capacity(dirty.len() * 2);
        for &n in dirty {
            let mut cur = n;
            while only.insert(cur) {
                match doc.parent(cur) {
                    Some(p) => cur = p,
                    None => break,
                }
            }
        }
        let logging = log.generation == self.generation;
        select::has_record_begin(if logging { std::mem::take(&mut log.rec) } else { select::HasRecord::default() });
        let out = cascade::compute_styles(&self.ua_index, &self.author_index, &self.layers, &self.default_base_url, doc, view, state, Some(&only), Some(prev));
        let rec = select::has_record_end();
        if logging { log.rec = rec } else { log.rec = select::HasRecord::default(); log.generation = 0 }
        out
    }

    /// The elements near the given changed ones (see [`StyleEngine::has_scope`]) whose recorded
    /// `:has()` answer is now different. None when `log` can't be trusted: start over with a full pass.
    pub fn has_flips(&self, doc: &Document, state: &InteractionState, log: &HasLog, anchors: &std::collections::HashSet<NodeId>) -> Option<Vec<NodeId>> {
        if log.generation != self.generation { return None }
        Some(select::has_flipped(doc, state, &log.rec, anchors))
    }

    /// Every element whose `:has()` could see a change at `node`: itself, its ancestors, and the
    /// siblings of each (a `:has(~ x)` looks forward through siblings and their descendants).
    pub fn has_scope(doc: &Document, node: NodeId, out: &mut std::collections::HashSet<NodeId>) {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if !out.insert(n) { break }
            if let Some(p) = doc.parent(n) {
                for &s in doc.children(p) {
                    if doc.element(s).is_some() { out.insert(s); }
                }
            }
            cur = doc.parent(n);
        }
    }
    /// One element's style without the rest of the page. None if it isn't in the document.
    pub fn compute_one(&self, doc: &Document, view: Viewport, state: &InteractionState, node: NodeId) -> Option<std::sync::Arc<ComputedStyle>> {
        let mut chain = std::collections::HashSet::from([node]);
        let mut top = node;
        while let Some(p) = doc.parent(top) {
            chain.insert(p);
            top = p;
        }
        if top != Document::ROOT { return None }
        cascade::compute_styles(&self.ua_index, &self.author_index, &self.layers, &self.default_base_url, doc, view, state, Some(&chain), None).nodes.remove(&node)
    }
}
