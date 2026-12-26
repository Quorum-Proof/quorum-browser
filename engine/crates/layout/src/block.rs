//! Block formatting: margin collapsing, floats and clear, list markers.
use crate::boxtree::{is_abs, is_float, Kind};
use crate::engine::{fin, BoxOut, Dims, Engine, Margin};
use crate::floats::FloatCtx;
use crate::flow::ItemId;
use anvil_types::*;

impl Engine<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout_flow(&mut self, id: ItemId, cw: f32, ch: Option<f32>, d: &Dims, bfc: bool, auto_h: bool, fl: Option<(&mut FloatCtx, Point)>, out: &mut BoxOut) -> f32 {
        let ov = self.items[id].node.filter(|_| self.items[id].pseudo.is_none()).and_then(|n| self.multicol.get(&n).copied());
        if let Some(spec) = crate::multicol::spec_for(&self.items[id].style, ov, cw) {
            return self.layout_multicol(id, cw, ch, d, spec, out);
        }
        let mut own = FloatCtx::default();
        let (fl, origin): (&mut FloatCtx, Point) = match (bfc, fl) { (false, Some((f, o))) => (f, o), _ => (&mut own, Point::default()) };
        self.layout_flow_inner(id, cw, ch, d, bfc, auto_h, fl, origin, out)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout_flow_inner(&mut self, id: ItemId, cw: f32, ch: Option<f32>, d: &Dims, bfc: bool, auto_h: bool, fl: &mut FloatCtx, origin: Point, out: &mut BoxOut) -> f32 {
        let collapse_top = !bfc && d.bp.top == 0.0;
        let collapse_bottom = !bfc && d.bp.bottom == 0.0 && auto_h && d.min_h <= d.bp_h();
        let mut h = if self.items[id].ifc {
            let r = self.layout_inline(id, cw, ch, fl, origin);
            let top = d.bp.top;
            self.items[id].first_baseline = r.first_baseline.map(|b| b + top);
            self.items[id].last_baseline = r.last_baseline.map(|b| b + top);
            if r.empty && collapse_top && collapse_bottom { out.through = true }
            r.height
        } else {
            self.block_children(id, cw, ch, fl, origin, collapse_top, collapse_bottom, out)
        };
        if bfc && auto_h && !fl.is_empty() { h = h.max(fl.bottom() - origin.y) }
        self.place_markers(id, cw);
        h
    }

    #[allow(clippy::too_many_arguments)]
    fn block_children(&mut self, id: ItemId, cw: f32, ch: Option<f32>, fl: &mut FloatCtx, origin: Point, collapse_top: bool, collapse_bottom: bool, out: &mut BoxOut) -> f32 {
        let (mut y, mut pending, mut at_top) = (0.0f32, Margin::default(), true);
        let kid_len = self.items[id].children.len();
        let top_edge = self.items[id].bp.top;
        let (mut first_bl, mut last_bl) = (None, None);
        for kidx in 0..kid_len {
            let c = self.items[id].children[kidx];
            let st = self.items[c].style.clone();
            if matches!(self.items[c].kind, Kind::Marker(_)) { continue }
            if is_abs(&st) {
                let it = &mut self.items[c];
                it.cb = Some(id);
                it.offset = Point { x: 0.0, y: y + pending.get() };
                continue;
            }
            if is_float(&st) {
                self.place_float(c, id, cw, ch, fl, origin, y + pending.get());
                continue;
            }
            let d = self.dims(c, cw, ch);
            pending.add(d.mt());
            let mut cy = y + pending.get();
            let mut cleared = false;
            if st.clear != Clear::None {
                let cl = fl.clear_y(matches!(st.clear, Clear::Left | Clear::Both), matches!(st.clear, Clear::Right | Clear::Both)) - origin.y;
                if cl > cy { cy = cl; cleared = true }
            }
            // Boxes that make their own BFC sit beside floats instead of under them.
            let (mut x0, mut avail) = (0.0, cw);
            if !fl.is_empty() && self.bfc_root(c) {
                let (l, r) = fl.band(origin.y + cy, 1.0, origin.x, origin.x + cw);
                x0 = l - origin.x; avail = r - l;
            }
            let mut w = self.block_width(c, &d, avail - d.ml() - d.mr());
            let (mut ml, mr) = (d.m.left, d.m.right);
            let free = avail - w - ml.unwrap_or(0.0) - mr.unwrap_or(0.0);
            let rtl = self.items[id].style.rtl;
            let ml_v = match (ml, mr) {
                (None, None) => (free / 2.0).max(0.0),
                (None, Some(_)) => free.max(0.0),
                (Some(l), None) => l,
                (Some(l), Some(r)) => {
                    if free > 0.0 && !self.has_align_attr(c) {
                        match self.html_block_align(id) {
                            Some(TextAlign::Center) => l + free / 2.0,
                            Some(TextAlign::Right) => l + free,
                            Some(TextAlign::Left) => l,
                            _ => if rtl && self.items[c].style.width != Length::Auto { avail - w - r } else { l },
                        }
                    } else if rtl && self.items[c].style.width != Length::Auto {
                        avail - w - r
                    } else {
                        l
                    }
                }
            };
            if ml.is_none() || ml_v != ml.unwrap_or(0.0) { ml = Some(ml_v) }
            w = w.max(0.0);
            let x = x0 + ml.unwrap_or(0.0);
            let child_origin = Point { x: origin.x + x + d.bp.left, y: origin.y + cy + d.bp.top };
            let r = self.layout_box(c, w, None, cw, ch, Some((&mut *fl, child_origin)));
            self.items[c].margin.left = ml.unwrap_or(0.0);
            if !cleared { pending.join(r.top) }
            if r.through && !cleared {
                pending.add(d.mb());
                pending.join(r.bottom);
                let it = &mut self.items[c];
                it.cb = Some(id);
                it.offset = Point { x, y: y + pending.get() };
                continue;
            }
            let child_y = if cleared { cy } else if at_top && collapse_top { out.top = pending; y } else { y + pending.get() };
            at_top = false;
            let it = &mut self.items[c];
            it.cb = Some(id);
            it.offset = Point { x, y: child_y };
            if let Some(b) = it.first_baseline { if first_bl.is_none() { first_bl = Some(top_edge + child_y + b) } }
            if let Some(b) = it.last_baseline { last_bl = Some(top_edge + child_y + b) }
            y = child_y + r.size.h;
            pending = Margin::of(d.mb());
            pending.join(r.bottom);
        }
        self.items[id].first_baseline = first_bl;
        self.items[id].last_baseline = last_bl;
        if at_top {
            if collapse_top && collapse_bottom { out.through = true; out.top = pending; return 0.0 }
            if collapse_top { out.top = pending; return 0.0 }
        }
        if collapse_bottom { out.bottom = pending; y } else { y + pending.get() }
    }

    /// Positions a float at or below `y` (container content coordinates) and records it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn place_float(&mut self, c: ItemId, container: ItemId, cw: f32, ch: Option<f32>, fl: &mut FloatCtx, origin: Point, y: f32) -> Rect {
        let st = self.items[c].style.clone();
        let d = self.dims(c, cw, ch);
        let w = self.fit_width(c, &d, cw - d.ml() - d.mr());
        let r = self.layout_box(c, w, None, cw, ch, None);
        let (mw, mh) = (w + d.ml() + d.mr(), (r.size.h + d.mt() + d.mb()).max(0.0));
        let mut ymin = origin.y + y;
        if st.clear != Clear::None { ymin = ymin.max(fl.clear_y(matches!(st.clear, Clear::Left | Clear::Both), matches!(st.clear, Clear::Right | Clear::Both))) }
        let (fx, fy) = fl.place(mw, mh, ymin, origin.x, origin.x + cw, st.float == Float::Left);
        let it = &mut self.items[c];
        it.cb = Some(container);
        it.offset = Point { x: fin(fx - origin.x + d.ml()), y: fin(fy - origin.y + d.mt()) };
        Rect::new(fx - origin.x, fy - origin.y, mw, mh)
    }

    /// Outside list markers hang left of the content box (right in RTL), on the first baseline.
    fn place_markers(&mut self, id: ItemId, cw: f32) {
        if !self.items[id].children.iter().any(|c| matches!(self.items[*c].kind, Kind::Marker(_))) {
            return;
        }
        let markers: Vec<ItemId> = self.items[id].children.iter().copied().filter(|c| matches!(self.items[*c].kind, Kind::Marker(_))).collect();
        for m in markers {
            let Kind::Marker(text) = self.items[m].kind.clone() else { continue };
            let st = self.items[m].style.clone();
            let w = self.shape_text(&text, &st).width;
            let met = self.metrics(&st);
            let base = self.items[id].first_baseline.map(|b| b - self.items[id].bp.top).unwrap_or(met.half_leading() + met.ascent);
            let rtl = self.items[id].style.rtl;
            let it = &mut self.items[m];
            it.cb = Some(id);
            it.size = Size { w, h: met.line_height };
            it.offset = Point { x: if rtl { cw } else { -w }, y: base - met.half_leading() - met.ascent };
        }
    }

    fn has_align_attr(&self, id: ItemId) -> bool {
        let Some(n) = self.items[id].node else { return false };
        if self.items[id].pseudo.is_some() { return false }
        self.doc.attr(n, "align").is_some()
    }

    /// HTML Living Standard §15.3.2: `<center>` and `align` attributes align over-constrained block descendants.
    fn html_block_align(&self, container: ItemId) -> Option<TextAlign> {
        let cur_ta = self.items[container].style.text_align;
        let mut cur = Some(container);
        let mut hops = 0usize;
        while let Some(id) = cur {
            if hops > 512 { break }
            hops += 1;
            let it = &self.items[id];
            if it.pseudo.is_none() {
                if let Some(n) = it.node {
                    let tag = self.doc.tag(n);
                    if tag == "table" {
                        return None;
                    }
                    if tag == "center" {
                        return (cur_ta == TextAlign::Center).then_some(TextAlign::Center);
                    }
                    if matches!(tag, "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "td" | "th" | "tr" | "tbody" | "thead" | "tfoot" | "caption") {
                        if let Some(a) = self.doc.attr(n, "align") {
                            let want = match a.trim().to_ascii_lowercase().as_str() {
                                "center" | "middle" => Some(TextAlign::Center),
                                "right" => Some(TextAlign::Right),
                                "left" => Some(TextAlign::Left),
                                _ => None,
                            };
                            if let Some(w) = want {
                                return (cur_ta == w).then_some(w);
                            }
                        }
                    }
                }
            }
            cur = it.parent;
        }
        None
    }
}
