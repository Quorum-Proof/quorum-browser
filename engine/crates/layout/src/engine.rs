//! Engine state, box sizing, and the `Flow` seam that flex, grid and table call.
use crate::boxtree::{is_abs, Item, Kind};
use crate::floats::FloatCtx;
use crate::flow::*;
use crate::measure::TextMeasure;
use anvil_dom::Document;
use anvil_text::ShapedText;
use anvil_types::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) const INF: f32 = f32::INFINITY;
/// Keeps hostile numbers (1e30px, NaN) from poisoning arithmetic.
pub(crate) fn fin(v: f32) -> f32 { if v.is_nan() { 0.0 } else { v.clamp(-1e7, 1e7) } }

#[derive(Debug, Clone, Copy)]
pub(crate) struct Metrics { pub ascent: f32, pub descent: f32, pub line_height: f32, pub size: f32 }
impl Metrics { pub fn half_leading(&self) -> f32 { (self.line_height - self.ascent - self.descent) / 2.0 } }

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Margin { pub pos: f32, pub neg: f32 }
impl Margin {
    pub fn of(m: f32) -> Self { let mut s = Self::default(); s.add(m); s }
    pub fn add(&mut self, m: f32) { self.pos = self.pos.max(m); self.neg = self.neg.min(m) }
    pub fn join(&mut self, o: Margin) { self.add(o.pos); self.add(o.neg) }
    pub fn get(&self) -> f32 { self.pos + self.neg }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BoxOut { pub size: Size, pub top: Margin, pub bottom: Margin, pub through: bool }

/// Resolved box model numbers. Widths and heights are border-box.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dims { pub bp: Sides<f32>, pub m: Sides<Option<f32>>, pub w: Option<f32>, pub h: Option<f32>, pub min_w: f32, pub max_w: f32, pub min_h: f32, pub max_h: f32 }
impl Dims {
    pub fn bp_w(&self) -> f32 { self.bp.left + self.bp.right }
    pub fn bp_h(&self) -> f32 { self.bp.top + self.bp.bottom }
    pub fn clamp_w(&self, w: f32) -> f32 { fin(w).min(self.max_w).max(self.min_w) }
    pub fn clamp_h(&self, h: f32) -> f32 { fin(h).min(self.max_h).max(self.min_h) }
    pub fn ml(&self) -> f32 { self.m.left.unwrap_or(0.0) }
    pub fn mr(&self) -> f32 { self.m.right.unwrap_or(0.0) }
    pub fn mt(&self) -> f32 { self.m.top.unwrap_or(0.0) }
    pub fn mb(&self) -> f32 { self.m.bottom.unwrap_or(0.0) }
}

pub(crate) struct Engine<'a> {
    pub doc: &'a Document, pub styles: &'a StyleMap, pub m: &'a dyn TextMeasure,
    pub image_sizes: &'a HashMap<NodeId, Size>, pub form_values: &'a HashMap<NodeId, String>, pub view: Viewport,
    pub scroll: Point,
    pub multicol: &'a HashMap<NodeId, crate::multicol::MultiCol>,
    pub items: Vec<Item>, pub root: Option<ItemId>, pub abs: Vec<ItemId>,
    pub intrinsic: HashMap<ItemId, (f32, f32)>,
    pub measured: HashMap<(ItemId, [u32; 5]), Measured>,
    pub metrics_cache: HashMap<(u32, u16, bool, u32, u32, String), (u32, f32, f32, f32, f32)>,
    font_by_addr: HashMap<usize, (u32, f32, f32, f32, f32)>,
    shape_cache: Vec<HashMap<String, Arc<ShapedText>>>,
    shape_cache_entries: usize,
    pub ol_ordinals: HashMap<NodeId, HashMap<NodeId, i64>>,
    /// Flex, grid or table containers being laid out: (container, content width, content height).
    pub placing: Vec<(ItemId, f32, Option<f32>)>,
    pub grid_tracks: HashMap<NodeId, crate::GridTracks>,
    measuring: usize,
    pub prof_shape_ns: u64, pub prof_shapes: u64,
    /// Own time by part of layout, when ANVIL_PROFILE=2.
    pub prof: Option<Box<Prof>>,
    /// `collect` results of this pass by (container, basis bits).
    /// `layout_inline` results of this pass by (container, width, height), when floats played no part.
    pub(crate) inline_done: HashMap<(ItemId, u32, u32), std::rc::Rc<(crate::inline::Frags, Vec<(ItemId, Option<ItemId>, Point, Size)>, crate::inline::InlineOut)>>,
    /// Turns the caches above and `collected` off, for the checker to compare with.
    pub(crate) no_inline_cache: bool,
    pub(crate) collected: HashMap<(ItemId, u32), std::rc::Rc<(String, Vec<crate::inline::Unit>, Vec<(ItemId, Sides<f32>, Sides<f32>)>)>>,
    pub warnings: Vec<String>, warned: HashSet<String>,
}

pub(crate) const PROF_PARTS: [&str; 7] = ["flow", "inline", "flex/grid", "table", "intrinsic", "collect", "replaced"];

#[derive(Default)]
pub(crate) struct Prof { stack: Vec<(usize, std::time::Instant, std::time::Duration)>, pub own: [std::time::Duration; 7], pub calls: [u64; 7] }

impl Engine<'_> {
    #[inline]
    pub(crate) fn pin(&mut self, part: usize) {
        if let Some(p) = self.prof.as_mut() { p.stack.push((part, std::time::Instant::now(), std::time::Duration::ZERO)); p.calls[part] += 1 }
    }
    #[inline]
    pub(crate) fn pout(&mut self) {
        if let Some(p) = self.prof.as_mut() {
            if let Some((part, t0, child)) = p.stack.pop() {
                let all = t0.elapsed();
                p.own[part] += all.saturating_sub(child);
                if let Some(up) = p.stack.last_mut() { up.2 += all }
            }
        }
    }
}

fn side_border(b: &Border) -> f32 { if matches!(b.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { fin(b.width).max(0.0) } }

impl<'a> Engine<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn with_options(doc: &'a Document, styles: &'a StyleMap, m: &'a dyn TextMeasure, image_sizes: &'a HashMap<NodeId, Size>, form_values: &'a HashMap<NodeId, String>, view: Viewport, scroll: Point, multicol: &'a HashMap<NodeId, crate::multicol::MultiCol>) -> Self {
        Self { doc, styles, m, image_sizes, form_values, view, scroll, multicol, items: Vec::with_capacity(doc.len() + 16), root: None, abs: vec![], intrinsic: HashMap::new(), measured: HashMap::new(),
            grid_tracks: HashMap::new(), measuring: 0, prof_shape_ns: 0, prof_shapes: 0, prof: crate::profile_on().then(Box::default), collected: HashMap::new(), inline_done: HashMap::new(), no_inline_cache: false,
            metrics_cache: HashMap::new(), font_by_addr: HashMap::new(), shape_cache: Vec::new(), shape_cache_entries: 0, ol_ordinals: HashMap::new(), placing: vec![], warnings: vec![], warned: HashSet::new() }
    }
    pub fn warn(&mut self, w: String) { if self.warned.insert(w.clone()) { self.warnings.push(w) } }

    // ---------- text ----------
    pub fn shape_text(&mut self, text: &str, st: &ComputedStyle) -> ShapedText {
        (*self.shape_text_arc(text, st, st.rtl)).clone()
    }
    pub fn shape_text_arc(&mut self, text: &str, st: &ComputedStyle, rtl: bool) -> Arc<ShapedText> {
        let font_id = self.font_metrics(st).0 as usize;
        let slot = font_id * 2 + usize::from(rtl);
        if slot < self.shape_cache.len() {
            if let Some(hit) = self.shape_cache[slot].get(text) {
                return hit.clone();
            }
        }
        let f = &st.font;
        let (ls, ws) = (fin(f.letter_spacing), fin(f.word_spacing));
        let t0 = std::time::Instant::now();
        let shaped = if ls == 0.0 && ws == 0.0 {
            self.m.shape(text, f, rtl)
        } else {
            let mut f2 = f.clone();
            f2.letter_spacing = 0.0; f2.word_spacing = 0.0;
            let mut s = self.m.shape(text, &f2, rtl);
            let mut acc = 0.0;
            for g in &mut s.glyphs {
                let add = ls + if text[g.cluster as usize..].starts_with(' ') { ws } else { 0.0 };
                g.x += acc; g.advance += add; acc += add;
            }
            s.width += acc;
            s
        };
        self.prof_shape_ns += t0.elapsed().as_nanos() as u64;
        self.prof_shapes += 1;
        let arc = Arc::new(shaped);
        if text.len() <= 512 && self.shape_cache_entries < 16_384 {
            if self.shape_cache.len() <= slot {
                self.shape_cache.resize_with(slot + 2, HashMap::new);
            }
            self.shape_cache[slot].insert(text.to_owned(), arc.clone());
            self.shape_cache_entries += 1;
        }
        arc
    }
    fn font_metrics(&mut self, st: &ComputedStyle) -> (u32, f32, f32, f32, f32) {
        let f = &st.font;
        // Styles live in Arcs for the whole pass, so the address is a cheap first-level key.
        let addr = f as *const FontSpec as usize;
        if let Some(m) = self.font_by_addr.get(&addr) { return *m }
        let (ls, ws) = (fin(f.letter_spacing), fin(f.word_spacing));
        let key = (fin(f.size).to_bits(), f.weight, f.italic, ls.to_bits(), ws.to_bits(), f.families.join(","));
        if let Some(m) = self.metrics_cache.get(&key) { self.font_by_addr.insert(addr, *m); return *m }
        let x = self.m.shape("x", f, false);
        let zero = self.m.shape("0", f, false);
        let size = fin(f.size).max(0.0);
        let (a, d, g) = if x.ascent + x.descent > 0.0 { (x.ascent, x.descent, x.line_gap.max(0.0)) } else {
            if size > 0.0 { self.warn("font has no metrics; using 0.8em ascent and 0.2em descent".into()) }
            (size * 0.8, size * 0.2, 0.0)
        };
        let cw = if zero.width > 0.0 { zero.width } else { size * 0.5 };
        let id = self.metrics_cache.len() as u32;
        let v = (id, a, d, g, cw);
        self.metrics_cache.insert(key, v);
        self.font_by_addr.insert(addr, v);
        v
    }
    pub fn metrics(&mut self, st: &ComputedStyle) -> Metrics {
        let (_, a, d, g, _) = self.font_metrics(st);
        Metrics { ascent: a, descent: d, line_height: st.line_height.map(fin).unwrap_or_else(|| (a + d + g).round()), size: fin(st.font.size) }
    }
    pub fn char_width(&mut self, st: &ComputedStyle) -> f32 { self.font_metrics(st).4 }

    // ---------- sizing ----------
    pub fn dims(&mut self, id: ItemId, cbw: f32, cbh: Option<f32>) -> Dims {
        let st = self.items[id].style.clone();
        let basis = if cbw.is_finite() { cbw } else { 0.0 };
        let pad = |l: &Length| fin(l.resolve(basis).unwrap_or(0.0)).max(0.0);
        let text = matches!(self.items[id].kind, Kind::Text(_) | Kind::Br);
        let bp = if text { Sides::default() } else { Sides {
            top: side_border(&st.border.top) + pad(&st.padding.top), right: side_border(&st.border.right) + pad(&st.padding.right),
            bottom: side_border(&st.border.bottom) + pad(&st.padding.bottom), left: side_border(&st.border.left) + pad(&st.padding.left),
        } };
        let mar = |l: &Length| match l { Length::Auto => None, l => Some(fin(l.resolve(basis).unwrap_or(0.0))) };
        let m = if text { Sides { top: Some(0.0), right: Some(0.0), bottom: Some(0.0), left: Some(0.0) } } else {
            Sides { top: mar(&st.margin.top), right: mar(&st.margin.right), bottom: mar(&st.margin.bottom), left: mar(&st.margin.left) } };
        let border_box = st.box_sizing == BoxSizing::BorderBox;
        let (bw, bh) = (bp.left + bp.right, bp.top + bp.bottom);
        let to_w = |v: f32| fin(if border_box { v.max(bw) } else { v.max(0.0) + bw });
        let to_h = |v: f32| fin(if border_box { v.max(bh) } else { v.max(0.0) + bh });
        let pct_ok_w = cbw.is_finite();
        let rw = |l: &Length| -> Option<f32> { if !pct_ok_w && matches!(l, Length::Percent(_) | Length::Calc(..)) { None } else { l.resolve(basis) } };
        let rh = |l: &Length| -> Option<f32> { match (l, cbh) { (Length::Percent(_) | Length::Calc(..), None) => None, _ => l.resolve(cbh.unwrap_or(0.0)) } };
        let w = match st.width {
            Length::MinContent => Some(self.intrinsic_of(id).0),
            Length::MaxContent => Some(self.intrinsic_of(id).1),
            Length::FitContent => { let (a, b) = self.intrinsic_of(id); Some(b.min(basis.max(a))) }
            l => rw(&l).map(to_w),
        };
        let h = rh(&st.height).map(to_h);
        Dims {
            bp, m, w, h,
            min_w: rw(&st.min_width).map(to_w).unwrap_or(bw).max(bw),
            max_w: st.max_width.as_ref().and_then(rw).map(to_w).unwrap_or(INF),
            min_h: rh(&st.min_height).map(to_h).unwrap_or(bh).max(bh),
            max_h: st.max_height.as_ref().and_then(rh).map(to_h).unwrap_or(INF),
        }
    }

    pub fn is_replaced(&self, id: ItemId) -> bool { matches!(self.items[id].kind, Kind::Replaced(_)) }

    /// Replaced element width from attributes, image size, ratio and CSS.
    pub fn replaced_width(&self, id: ItemId, d: &Dims) -> f32 {
        let Kind::Replaced(i) = self.items[id].kind else { return d.clamp_w(d.w.unwrap_or(d.bp_w())) };
        if let Some(w) = d.w { return d.clamp_w(w) }
        let ratio = self.items[id].style.aspect_ratio.filter(|r| *r > 0.0 && r.is_finite()).or(i.ratio);
        let cw = match (d.h, ratio) {
            (Some(h), Some(r)) => (h - d.bp_h()).max(0.0) * r,
            _ => i.w.unwrap_or(300.0),
        };
        d.clamp_w(cw + d.bp_w())
    }

    /// Reserve lines for a missing image's alternative text, including
    /// the first-line icon used by the painter. Keep hostile alt text bounded.
    fn alt_height(&self, id: ItemId, width: f32, st: &ComputedStyle) -> Option<f32> {
        let node = self.items[id].node?;
        if self.doc.tag(node) != "img" || width <= 0.0 { return None; }
        let alt = self.doc.attr(node, "alt")?.trim();
        if alt.is_empty() || alt.len() > 16384 { return None; }
        let line = st.line_height.unwrap_or(st.font.size * 1.25).max(st.font.size);
        let space = self.m.shape(" ", &st.font, st.rtl).width.max(3.0);
        let mut x = if width >= 24. { 16. } else { 0. };
        let mut height = line;
        for (i, word) in alt.split_whitespace().enumerate() {
            let w = self.m.shape(word, &st.font, st.rtl).width;
            if i > 0 && x + w > width {
                height += line;
                x = 0.;
            }
            x += w + space;
        }
        Some(height)
    }

    /// Shrink-to-fit inside `avail` (border-box space after margins).
    pub fn fit_width(&mut self, id: ItemId, d: &Dims, avail: f32) -> f32 {
        if self.is_replaced(id) { return self.replaced_width(id, d) }
        if let Some(w) = d.w { return d.clamp_w(w) }
        let (mn, mx) = self.intrinsic_of(id);
        d.clamp_w(mx.min(avail.max(mn)))
    }

    /// Block-level width in normal flow: stretch unless replaced or a table.
    pub fn block_width(&mut self, id: ItemId, d: &Dims, avail: f32) -> f32 {
        if self.is_replaced(id) { return self.replaced_width(id, d) }
        if let Some(w) = d.w { return d.clamp_w(w) }
        if self.items[id].kind == Kind::Table { return self.fit_width(id, d, avail) }
        if d.h.is_some() { if let Some(r) = self.items[id].style.aspect_ratio.filter(|r| *r > 0.0) {
            let h = d.h.unwrap();
            let w = if self.items[id].style.box_sizing == BoxSizing::BorderBox { h * r } else { (h - d.bp_h()) * r + d.bp_w() };
            return d.clamp_w(w);
        } }
        d.clamp_w(avail)
    }

    pub fn bfc_root(&self, id: ItemId) -> bool {
        let it = &self.items[id];
        let s = &it.style;
        Some(id) == self.root || it.inline_level || is_abs(s) || s.float != Float::None || s.overflow_x.scrolls() || s.overflow_y.scrolls()
            || matches!(s.display, Display::FlowRoot | Display::TableCell | Display::TableCaption | Display::InlineBlock)
            || it.parent.is_some_and(|p| matches!(self.items[p].kind, Kind::Flex | Kind::Grid | Kind::Table | Kind::TablePart))
            || !matches!(it.kind, Kind::Flow)
    }

    /// Lays out the inside of `id` for border-box width `w`; returns its border-box size and collapsible margins.
    pub fn layout_box(&mut self, id: ItemId, w: f32, force_h: Option<f32>, cbw: f32, cbh: Option<f32>, fl: Option<(&mut FloatCtx, Point)>) -> BoxOut {
        let w = fin(w).max(0.0);
        let bfc = self.bfc_root(id) || fl.is_none();
        let key = [w.to_bits(), force_h.map_or(u32::MAX, f32::to_bits), cbh.map_or(u32::MAX, f32::to_bits), cbw.to_bits()];
        if bfc && self.items[id].key == Some(key) { return BoxOut { size: self.items[id].size, ..Default::default() } }
        let d = self.dims(id, cbw, cbh);
        let st = self.items[id].style.clone();
        let cw = (w - d.bp_w()).max(0.0);
        let ratio = st.aspect_ratio.filter(|r| *r > 0.0 && r.is_finite());
        let is_cell_measure = st.display == Display::TableCell && force_h.is_none();
        let spec_h = if is_cell_measure {
            None
        } else {
            force_h.map(|h| fin(h).max(0.0)).or(d.h.map(|h| d.clamp_h(h))).or_else(|| ratio.filter(|_| !self.is_replaced(id)).map(|r| {
                d.clamp_h(if st.box_sizing == BoxSizing::BorderBox { w / r } else { cw / r + d.bp_h() })
            }))
        };
        let ch = spec_h.or_else(|| is_cell_measure.then(|| d.h.map(|h| d.clamp_h(h))).flatten()).map(|h| (h - d.bp_h()).max(0.0));
        {
            let it = &mut self.items[id];
            it.bp = d.bp;
            it.margin = Sides { top: d.mt(), right: d.mr(), bottom: d.mb(), left: d.ml() };
            it.first_baseline = None; it.last_baseline = None;
        }
        let mut out = BoxOut::default();
        let content_h = match self.items[id].kind.clone() {
            Kind::Flow => { self.pin(0); let h = self.layout_flow(id, cw, ch, &d, bfc, spec_h.is_none(), fl, &mut out); self.pout(); h }
            Kind::Flex | Kind::Grid | Kind::Table => {
                self.pin(if self.items[id].kind == Kind::Table { 3 } else { 2 });
                self.placing.push((id, cw, ch));
                let parts: Vec<ItemId> = if self.items[id].kind == Kind::Table { self.table_parts(id) } else { vec![] };
                for p in &parts { self.items[*p].placed = false }
                let s = match self.items[id].kind {
                    Kind::Table => crate::table::layout_detailed(self, id, Avail::Px(cw), ch).size,
                    _ => crate::flex_grid::layout(self, id, Avail::Px(cw), ch),
                };
                self.placing.pop();
                for p in parts.iter().rev() { self.fallback_part_rect(*p) }
                self.child_baselines(id);
                self.pout();
                fin(s.h).max(0.0)
            }
            Kind::Replaced(i) => {
                // Text controls and meters have a preferred width and height,
                // but no intrinsic ratio. A wider field still has one line.
                let media = self.items[id].node.is_some_and(|n| matches!(self.doc.tag(n), "canvas" | "video" | "svg"));
                let r = st.aspect_ratio.or(i.ratio).or_else(|| match (i.w, i.h) {
                    (Some(w), Some(h)) if media && h > 0.0 => Some(w / h),
                    _ => None,
                }).filter(|r| *r > 0.0 && r.is_finite());
                match (r, i.h) {
                    (Some(r), _) => cw / r,
                    (None, Some(h)) => h,
                    _ => self.alt_height(id, cw, &st).unwrap_or(150.0),
                }
            }
            _ => 0.0,
        };
        let h = if is_cell_measure {
            fin(content_h + d.bp_h()).max(d.bp_h())
        } else {
            spec_h.unwrap_or_else(|| d.clamp_h(content_h + d.bp_h()))
        };
        // Atomic inlines without a usable last line sit on their bottom edge.
        if self.items[id].inline_level && (self.is_replaced(id) || st.overflow_x.scrolls() || self.items[id].last_baseline.is_none()) {
            self.items[id].last_baseline = Some(h);
        }
        let it = &mut self.items[id];
        it.size = Size { w, h };
        it.key = bfc.then_some(key);
        it.rel = relative_offset(&st, cbw, cbh);
        if out.through && h > 0.0 { out.through = false }
        out.size = it.size;
        out
    }

    /// Moves a box's in-flow content down, for table cell vertical-align.
    fn shift_content(&mut self, id: ItemId, dy: f32) {
        for f in &mut self.items[id].frags { f.rect.y += dy }
        for c in self.items[id].children.clone() {
            let it = &mut self.items[c];
            if it.cb == Some(id) && !is_abs(&it.style) && !matches!(it.kind, Kind::Inline | Kind::Text(_) | Kind::Br) { it.offset.y += dy }
        }
        let nested: Vec<ItemId> = self.items[id].frags.iter().filter(|f| matches!(f.kind, crate::inline::FragKind::Atomic)).map(|f| f.item).collect();
        for c in nested { if self.items[c].parent != Some(id) && self.items[c].cb == Some(id) { self.items[c].offset.y += dy } }
        if let Some(b) = &mut self.items[id].first_baseline { *b += dy }
        if let Some(b) = &mut self.items[id].last_baseline { *b += dy }
        self.items[id].key = None;
    }
    fn table_parts(&self, t: ItemId) -> Vec<ItemId> {
        let mut v = vec![];
        for c in &self.items[t].children {
            if self.items[*c].kind == Kind::TablePart { v.push(*c); for g in &self.items[*c].children { if self.items[*g].kind == Kind::TablePart { v.push(*g) } } }
        }
        v
    }
    /// Rows and groups the table code did not place get the union of their placed children.
    fn fallback_part_rect(&mut self, p: ItemId) {
        if self.items[p].placed { return }
        let (mut x0, mut y0, mut x1, mut y1) = (INF, INF, -INF, -INF);
        for c in self.items[p].children.clone() {
            let c = &self.items[c];
            if c.size.w == 0.0 && c.size.h == 0.0 && c.offset == Point::default() { continue }
            x0 = x0.min(c.offset.x); y0 = y0.min(c.offset.y); x1 = x1.max(c.offset.x + c.size.w); y1 = y1.max(c.offset.y + c.size.h);
        }
        let cb = self.placing.last().map(|p| p.0).or(self.items[p].parent);
        let it = &mut self.items[p];
        if x0 <= x1 { it.offset = Point { x: x0, y: y0 }; it.size = Size { w: x1 - x0, h: y1 - y0 } }
        it.cb = cb;
        for c in it.children.clone() { if self.items[c].cb == Some(p) { self.items[c].cb = cb } }
        self.items[p].bp = Sides::default();
    }
    fn child_baselines(&mut self, id: ItemId) {
        let kids = self.items[id].children.clone();
        let pick = |s: &Self, c: &ItemId| { let c = &s.items[*c]; c.first_baseline.map(|b| c.offset.y + b) };
        let top = self.items[id].bp.top;
        self.items[id].first_baseline = kids.iter().find_map(|c| pick(self, c)).map(|b| b + top);
        self.items[id].last_baseline = kids.iter().rev().find_map(|c| pick(self, c)).map(|b| b + top);
    }
}

pub(crate) fn relative_offset(st: &ComputedStyle, cbw: f32, cbh: Option<f32>) -> Point {
    if st.position != Position::Relative { return Point::default() }
    let w = if cbw.is_finite() { cbw } else { 0.0 };
    let r = |l: &Length, b: f32| l.resolve(b).map(fin);
    let x = r(&st.inset.left, w).or(r(&st.inset.right, w).map(|v| -v)).unwrap_or(0.0);
    let hb = cbh.unwrap_or(0.0);
    let ok = |l: &Length| cbh.is_some() || !matches!(l, Length::Percent(_) | Length::Calc(..));
    let y = (if ok(&st.inset.top) { r(&st.inset.top, hb) } else { None })
        .or((if ok(&st.inset.bottom) { r(&st.inset.bottom, hb) } else { None }).map(|v| -v)).unwrap_or(0.0);
    Point { x, y }
}

fn bits(o: Option<f32>) -> u32 { o.map_or(u32::MAX, f32::to_bits) }
fn avail_bits(a: Avail) -> u32 { match a { Avail::Px(p) => fin(p).to_bits(), Avail::MinContent => u32::MAX - 1, Avail::MaxContent => u32::MAX - 2 } }

impl Flow for Engine<'_> {
    fn style(&self, item: ItemId) -> Arc<ComputedStyle> { self.items[item].style.clone() }
    fn items(&self, container: ItemId) -> Vec<ItemId> {
        self.items[container].children.iter().copied().filter(|c| !is_abs(&self.items[*c].style) && !matches!(self.items[*c].kind, Kind::Marker(_))).collect()
    }
    fn measure(&mut self, item: ItemId, c: Constraint) -> Measured {
        let key = (item, [bits(c.width), bits(c.height), avail_bits(c.avail_width), avail_bits(c.avail_height), 0]);
        if let Some(m) = self.measured.get(&key) { return *m }
        // A measurement may recursively place nested grids at a provisional width.
        self.measuring += 1;
        let cbw = match c.avail_width { Avail::Px(p) => fin(p).max(0.0), _ => INF };
        let cbh = match c.avail_height { Avail::Px(p) => Some(fin(p).max(0.0)), _ => None };
        let d = self.dims(item, cbw, cbh);
        let w = match c.width {
            Some(w) => fin(w).max(0.0),
            None => match c.avail_width {
                Avail::Px(p) => self.fit_width(item, &d, fin(p) - d.ml() - d.mr()),
                Avail::MinContent => if self.is_replaced(item) { self.replaced_width(item, &d) } else { d.w.map(|w| d.clamp_w(w)).unwrap_or_else(|| d.clamp_w(self.intrinsic_of(item).0)) },
                Avail::MaxContent => if self.is_replaced(item) { self.replaced_width(item, &d) } else { d.w.map(|w| d.clamp_w(w)).unwrap_or_else(|| d.clamp_w(self.intrinsic_of(item).1)) },
            },
        };
        let out = self.layout_box(item, w, c.height, if cbw.is_finite() { cbw } else { w }, cbh, None);
        let m = Measured { size: out.size, baseline: self.items[item].first_baseline };
        self.measuring -= 1;
        self.measured.insert(key, m);
        m
    }
    fn record_grid_tracks(&mut self, item: ItemId, make: &dyn Fn() -> crate::GridTracks) {
        let it = &self.items[item];
        if self.measuring != 0 || it.pseudo.is_some() { return; }
        if let Some(node) = it.node { self.grid_tracks.insert(node, make()); }
    }
    fn place(&mut self, item: ItemId, rect: Rect) {
        let (container, cw, ch) = self.placing.last().copied().unwrap_or((self.items[item].parent.unwrap_or(item), rect.w, None));
        let (w, h) = (fin(rect.w).max(0.0), fin(rect.h).max(0.0));
        if !self.items[item].collapsed {
            self.layout_box(item, w, Some(h), cw, ch, None);
        } else {
            self.items[item].size = Size { w, h };
        }
        let it = &mut self.items[item];
        it.cb = Some(container);
        it.offset = Point { x: fin(rect.x), y: fin(rect.y) };
        it.placed = true;
    }
    fn shift_content(&mut self, item: ItemId, dy: f32) {
        let dy = fin(dy);
        if dy != 0.0 {
            Engine::shift_content(self, item, dy);
        }
    }
    fn set_collapsed(&mut self, item: ItemId, collapsed: bool) {
        self.items[item].collapsed = collapsed;
    }
    fn attr(&self, item: ItemId, name: &str) -> Option<String> {
        let it = &self.items[item];
        if it.pseudo.is_some() { return None }
        self.doc.attr(it.node?, name).map(str::to_string)
    }
}
