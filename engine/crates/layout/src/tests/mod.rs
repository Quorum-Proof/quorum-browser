//! Tests use `MonoMeasure`: 16px text is 8px per character, ascent 12.8, descent 3.2, line height 16.
use crate::*;
use std::sync::Arc;
mod blocks;
mod containers;
mod hits;
mod inlines;
mod stress;

pub(crate) struct T { pub doc: Document, pub styles: StyleMap, pub imgs: HashMap<NodeId, Size>, pub forms: HashMap<NodeId, String>, pub view: Viewport, pub html: NodeId }
pub(crate) fn block() -> ComputedStyle { ComputedStyle { display: Display::Block, ..Default::default() } }
impl T {
    /// An `<html>` root, 800x600 viewport.
    pub fn new() -> Self {
        let mut doc = Document::new();
        let html = doc.create_element("html");
        doc.append(Document::ROOT, html);
        let mut styles = StyleMap::default();
        styles.nodes.insert(html, Arc::new(block()));
        Self { doc, styles, imgs: HashMap::new(), forms: HashMap::new(), view: Viewport { width: 800.0, height: 600.0, scale: 1.0 }, html }
    }
    pub fn style(&mut self, n: NodeId, f: impl FnOnce(&mut ComputedStyle)) {
        let mut s = self.styles.get(n).cloned().unwrap_or_else(block);
        f(&mut s);
        self.styles.nodes.insert(n, Arc::new(s));
    }
    pub fn el(&mut self, parent: NodeId, tag: &str, f: impl FnOnce(&mut ComputedStyle)) -> NodeId {
        let n = self.doc.create_element(tag);
        self.doc.append(parent, n);
        let mut s = block();
        f(&mut s);
        self.styles.nodes.insert(n, Arc::new(s));
        n
    }
    pub fn span(&mut self, parent: NodeId, f: impl FnOnce(&mut ComputedStyle)) -> NodeId {
        self.el(parent, "span", |s| { s.display = Display::Inline; f(s) })
    }
    pub fn text(&mut self, parent: NodeId, t: &str) -> NodeId { let n = self.doc.create_text(t); self.doc.append(parent, n); n }
    pub fn run(&self) -> LayoutTree { self.run_w().0 }
    pub fn run_w(&self) -> (LayoutTree, Vec<String>) {
        static STUB_FONTS: std::sync::OnceLock<Arc<Fonts>> = std::sync::OnceLock::new();
        let fonts = STUB_FONTS.get_or_init(Fonts::with_fallback_only);
        layout_with(LayoutInput { doc: &self.doc, styles: &self.styles, fonts, image_sizes: &self.imgs, form_values: &self.forms, view: self.view }, &MonoMeasure)
    }
}
pub(crate) fn r(t: &LayoutTree, n: NodeId) -> Rect { t.bounds(n).unwrap_or_else(|| panic!("no box for {n:?}")) }
/// Text fragments in tree order: (text, rect).
pub(crate) fn texts(t: &LayoutTree) -> Vec<(String, Rect)> {
    t.boxes.iter().filter_map(|b| match &b.kind { BoxKind::Text { text, .. } => Some((text.clone(), b.rect)), _ => None }).collect()
}
pub(crate) fn near(a: f32, b: f32) -> bool { (a - b).abs() < 0.05 }
#[track_caller]
pub(crate) fn eq(a: f32, b: f32) { assert!(near(a, b), "{a} != {b}") }
