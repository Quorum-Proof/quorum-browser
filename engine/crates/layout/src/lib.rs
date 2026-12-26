//! Styles to boxes. All rects are absolute page coordinates in CSS pixels.
use anvil_dom::Document;
use anvil_text::{Fonts, ShapedText};
use anvil_types::*;
use std::collections::HashMap;
mod block;
mod boxtree;
mod emit;
mod engine;
pub(crate) mod flex_grid;
mod floats;
pub(crate) mod flow;
mod hit;
mod inline;
mod intrinsic;
mod lines;
mod measure;
mod multicol;
mod positioned;
pub(crate) mod table;
#[cfg(test)]
mod tests;
pub use measure::{FontsMeasure, MonoMeasure, TextMeasure};
pub use multicol::MultiCol;

#[derive(Debug, Clone)]
pub enum BoxKind { Block, Inline, /** `baseline` is measured down from `rect.y` */ Text { text: String, shaped: ShapedText, baseline: f32 }, Replaced, Marker { text: String } }
#[derive(Debug, Clone)]
pub struct LayoutBox { pub node: Option<NodeId>, pub pseudo: Option<Pseudo>, pub kind: BoxKind, /** border box */ pub rect: Rect, pub content: Rect, /** in paint order before z-index */ pub children: Vec<usize>, pub parent: Option<usize>, pub fixed: bool }
/// Final content-box track breadths in CSS pixels, excluding gutters. Collapsed
/// auto-fit tracks occupy a zero-sized slot. Line 1 follows the leading implicit tracks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GridAxis {
    pub sizes: Vec<f32>,
    pub implicit_before: usize,
    pub implicit_after: usize,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GridTracks { pub columns: GridAxis, pub rows: GridAxis }

#[derive(Debug, Clone, Default)]
pub struct LayoutTree {
    pub boxes: Vec<LayoutBox>, pub root: Option<usize>, pub page: Size,
    /// Shared on sticky-scroll clones. Partial layout must retain entries for kept subtrees.
    pub grid_tracks: std::sync::Arc<HashMap<NodeId, GridTracks>>,
}
pub struct LayoutInput<'a> { pub doc: &'a Document, pub styles: &'a StyleMap, pub fonts: &'a Fonts, pub image_sizes: &'a HashMap<NodeId, Size>, pub form_values: &'a HashMap<NodeId, String>, pub view: Viewport }

/// Elements without an entry in the style map are not rendered (like `display: none`).
/// Warnings about unsupported features go to stderr; use [`layout_with`] to get them.
pub fn layout(input: LayoutInput<'_>) -> LayoutTree {
    layout_at_scroll(input, Point::default())
}

/// Like [`layout`], positioning `position: sticky` elements for the given viewport `scroll` offset.
pub fn layout_at_scroll(input: LayoutInput<'_>, scroll: Point) -> LayoutTree {
    let fonts = input.fonts;
    let (tree, warnings) = layout_with_scroll(input, scroll, &FontsMeasure(fonts));
    for w in warnings { eprintln!("anvil-layout: {w}") }
    tree
}

/// Layout with a chosen text measurer. Returns the tree and warnings about what was approximated or skipped.
pub fn layout_with(input: LayoutInput<'_>, m: &dyn TextMeasure) -> (LayoutTree, Vec<String>) {
    layout_with_scroll(input, Point::default(), m)
}

/// Layout with a chosen text measurer and viewport `scroll` offset for sticky positioning.
pub fn layout_with_scroll(input: LayoutInput<'_>, scroll: Point, m: &dyn TextMeasure) -> (LayoutTree, Vec<String>) {
    let empty = HashMap::new();
    layout_with_options(input, scroll, &empty, m)
}

/// Layout with explicit scroll offset and per-node multi-column specifications.
pub fn layout_with_options(
    input: LayoutInput<'_>,
    scroll: Point,
    multicol: &HashMap<NodeId, MultiCol>,
    m: &dyn TextMeasure,
) -> (LayoutTree, Vec<String>) {
    let depth = dom_depth(input.doc);
    if depth < 400 { return run(&input, scroll, multicol, m) }
    // Layout recurses once per nesting level; give it a stack sized for the document instead of
    // flattening deep trees. Untouched stack pages cost no memory.
    let stack = (16usize << 20).saturating_add(depth.saturating_mul(64 << 10)).min(8usize << 30);
    let r = std::thread::scope(|s| {
        std::thread::Builder::new().name("anvil-layout".into()).stack_size(stack).spawn_scoped(s, || run(&input, scroll, multicol, m)).map(|h| h.join())
    });
    match r {
        Ok(Ok(v)) => v,
        Ok(Err(p)) => std::panic::resume_unwind(p),
        Err(e) => { let (t, mut w) = run_capped(&input, scroll, multicol, m); w.push(format!("could not start a layout thread with a {stack} byte stack ({e}); deep content was cut off")); (t, w) }
    }
}

fn dom_depth(doc: &Document) -> usize {
    let mut best = 0;
    let mut stack = vec![(Document::ROOT, 0usize)];
    while let Some((n, d)) = stack.pop() {
        best = best.max(d);
        for c in doc.children(n) { stack.push((*c, d + 1)) }
        if let Some(sr) = doc.element(n).and_then(|e| e.shadow_root) { stack.push((sr, d + 1)) }
    }
    best
}

/// The same layout with every shortcut inside a pass turned off, for checking them.
/// None for documents nested too deep to lay out on this thread's stack.
pub fn layout_reference(input: LayoutInput<'_>) -> Option<LayoutTree> {
    if dom_depth(input.doc) >= 400 { return None }
    let fonts = input.fonts;
    let m = FontsMeasure(fonts);
    let empty = HashMap::new();
    let mut e = engine::Engine::with_options(input.doc, input.styles, &m, input.image_sizes, input.form_values, input.view, Point::default(), &empty);
    e.no_inline_cache = true;
    e.build();
    e.layout_root();
    Some(e.emit())
}

/// Every difference between two layouts of the same page, for the checkers: boxes in the same
/// order with the same node, kind, text, rects (to 0.01 px), parent and children.
pub fn tree_differences(have: &LayoutTree, want: &LayoutTree) -> Vec<String> {
    let mut out = Vec::new();
    if have.boxes.len() != want.boxes.len() { out.push(format!("{} boxes, want {}", have.boxes.len(), want.boxes.len())) }
    if (have.page.w - want.page.w).abs() > 0.01 || (have.page.h - want.page.h).abs() > 0.01 { out.push(format!("page {:?}, want {:?}", have.page, want.page)) }
    let near = |a: Rect, b: Rect| (a.x - b.x).abs() <= 0.01 && (a.y - b.y).abs() <= 0.01 && (a.w - b.w).abs() <= 0.01 && (a.h - b.h).abs() <= 0.01;
    for (i, (a, b)) in have.boxes.iter().zip(&want.boxes).enumerate() {
        let kind = |k: &BoxKind| match k { BoxKind::Text { text, .. } => format!("text {text:?}"), BoxKind::Marker { text } => format!("marker {text:?}"), k => format!("{k:?}") };
        let what = if a.node != b.node || a.pseudo != b.pseudo { "node" }
            else if kind(&a.kind) != kind(&b.kind) { "kind" }
            else if !near(a.rect, b.rect) { "rect" }
            else if !near(a.content, b.content) { "content" }
            else if a.parent != b.parent || a.children != b.children { "tree" }
            else if a.fixed != b.fixed { "fixed" }
            else { continue };
        out.push(format!("box {i} (node {:?}) {what}: {:?} want {:?}", b.node.map(|n| n.0), a.rect, b.rect));
        if out.len() > 50 { break }
    }
    if have.grid_tracks != want.grid_tracks { out.push("grid tracks differ".into()) }
    out
}

fn run(input: &LayoutInput<'_>, scroll: Point, multicol: &HashMap<NodeId, MultiCol>, m: &dyn TextMeasure) -> (LayoutTree, Vec<String>) {
    let prof = profile_on().then(std::time::Instant::now);
    let mut e = engine::Engine::with_options(input.doc, input.styles, m, input.image_sizes, input.form_values, input.view, scroll, multicol);
    e.build();
    let t1 = prof.map(|t| t.elapsed());
    e.layout_root();
    let t2 = prof.map(|t| t.elapsed());
    let t = e.emit();
    if let (Some(t0), Some(t1), Some(t2)) = (prof, t1, t2) {
        let all = t0.elapsed();
        eprintln!("[anvil-profile] layout: build {:.1}ms, place {:.1}ms (shaping {:.1}ms in {} runs, {} measures), emit {:.1}ms; {} items, {} boxes",
            t1.as_secs_f64() * 1e3, (t2 - t1).as_secs_f64() * 1e3, e.prof_shape_ns as f64 / 1e6, e.prof_shapes, e.measured.len(),
            (all - t2).as_secs_f64() * 1e3, e.items.len(), t.boxes.len());
        if let Some(p) = &e.prof {
            let parts: Vec<String> = engine::PROF_PARTS.iter().enumerate().filter(|(i, _)| p.calls[*i] > 0)
                .map(|(i, n)| format!("{n} {:.1}ms/{}", p.own[i].as_secs_f64() * 1e3, p.calls[i])).collect();
            eprintln!("[anvil-profile] layout parts (own time/calls): {}", parts.join(", "));
        }
    }
    (t, e.warnings)
}

fn profile_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("ANVIL_PROFILE").is_ok_and(|v| v == "2" || v == "verbose"))
}

/// Fallback when no big stack is available: lay out only what fits a normal stack.
fn run_capped(input: &LayoutInput<'_>, scroll: Point, multicol: &HashMap<NodeId, MultiCol>, m: &dyn TextMeasure) -> (LayoutTree, Vec<String>) {
    let mut e = engine::Engine::with_options(input.doc, input.styles, m, input.image_sizes, input.form_values, input.view, scroll, multicol);
    e.build();
    e.cap_depth(300);
    e.layout_root();
    let t = e.emit();
    (t, e.warnings)
}

impl LayoutTree {
    /// Returns a copy of this tree with viewport-sticky boxes adjusted for `scroll` (assuming this tree was laid out at scroll 0).
    pub fn with_sticky_scroll(&self, styles: &StyleMap, view: Viewport, scroll: Point) -> LayoutTree {
        let mut out = self.clone();
        if scroll.x == 0.0 && scroll.y == 0.0 {
            return out;
        }
        let n = out.boxes.len();
        let mut sticky_deltas: Vec<Point> = vec![Point::default(); n];
        for i in 0..n {
            let b = &self.boxes[i];
            let Some(nid) = b.node else { continue };
            if b.pseudo.is_some() || matches!(b.kind, BoxKind::Text { .. } | BoxKind::Marker { .. }) {
                continue;
            }
            let Some(st) = styles.get(nid) else { continue };
            if st.position != Position::Sticky {
                continue;
            }
            let Some(pidx) = b.parent else { continue };
            let pb = &self.boxes[pidx].content;
            // Undo any scroll-0 sticky shift by reconstructing natural sticky delta vs scroll delta:
            // compute target for `scroll` relative to scroll 0's placement.
            let (sx0, sy0, sw, sh) = (0.0, 0.0, view.width, view.height);
            let (sx, sy) = (scroll.x, scroll.y);
            let calc_d = |ox: f32, oy: f32, vx: f32, vy: f32| -> Point {
                let mut d = Point::default();
                if let Some(t) = st.inset.top.resolve(sh) {
                    let want = vy + t;
                    if oy < want {
                        let max_y = (pb.y + pb.h - b.rect.h).max(pb.y);
                        d.y = (want.min(max_y) - oy).max(0.0);
                    }
                } else if let Some(bt) = st.inset.bottom.resolve(sh) {
                    let lim = vy + sh - bt;
                    if oy + b.rect.h > lim {
                        let target = (lim - b.rect.h).max(pb.y);
                        d.y = (target - oy).min(0.0);
                    }
                }
                if let Some(l) = st.inset.left.resolve(sw) {
                    let want = vx + l;
                    if ox < want {
                        let max_x = (pb.x + pb.w - b.rect.w).max(pb.x);
                        d.x = (want.min(max_x) - ox).max(0.0);
                    }
                } else if let Some(rt) = st.inset.right.resolve(sw) {
                    let lim = vx + sw - rt;
                    if ox + b.rect.w > lim {
                        let target = (lim - b.rect.w).max(pb.x);
                        d.x = (target - ox).min(0.0);
                    }
                }
                d
            };
            let d0 = calc_d(b.rect.x, b.rect.y, sx0, sy0);
            let d1 = calc_d(b.rect.x - d0.x, b.rect.y - d0.y, sx, sy);
            sticky_deltas[i] = Point { x: d1.x - d0.x, y: d1.y - d0.y };
        }
        // Propagate deltas down each sticky box's subtree.
        let mut accum = vec![Point::default(); n];
        for i in 0..n {
            let parent_d = out.boxes[i].parent.filter(|&p| p < i).map_or(Point::default(), |p| accum[p]);
            let d = if out.boxes[i].fixed {
                Point::default()
            } else {
                Point { x: parent_d.x + sticky_deltas[i].x, y: parent_d.y + sticky_deltas[i].y }
            };
            accum[i] = d;
            if d.x != 0.0 || d.y != 0.0 {
                out.boxes[i].rect.x += d.x;
                out.boxes[i].rect.y += d.y;
                out.boxes[i].content.x += d.x;
                out.boxes[i].content.y += d.y;
            }
        }
        out
    }
    /// Union of the node's boxes, as `getBoundingClientRect` before scrolling (transforms not applied;
    /// see [`LayoutTree::bounds_transformed`]).
    pub fn bounds(&self, node: NodeId) -> Option<Rect> {
        let mut u: Option<(f32, f32, f32, f32)> = None;
        for b in self.boxes.iter().filter(|b| b.node == Some(node) && b.pseudo.is_none()) {
            let r = b.rect;
            u = Some(match u { None => (r.x, r.y, r.x + r.w, r.y + r.h), Some((a, c, d, e)) => (a.min(r.x), c.min(r.y), d.max(r.x + r.w), e.max(r.y + r.h)) });
        }
        u.map(|(a, b, c, d)| Rect::new(a, b, c - a, d - b))
    }
    /// Top-most node at a point, respecting z-index, clipping, visibility and pointer-events.
    pub fn hit_test(&self, styles: &StyleMap, at: Point) -> Option<NodeId> { self.hit(styles, at) }
}
