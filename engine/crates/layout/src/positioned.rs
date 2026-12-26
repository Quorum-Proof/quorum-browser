//! Absolute and fixed positioning, after normal flow is done.
use crate::boxtree::Kind;
use crate::engine::{fin, Engine};
use crate::flow::ItemId;
use anvil_types::*;

impl Engine<'_> {
    /// Page position of an item's content box origin, following containing blocks.
    pub(crate) fn content_origin(&self, mut id: Option<ItemId>) -> Point {
        let mut p = Point::default();
        let mut guard = 0usize;
        while let Some(i) = id {
            let it = &self.items[i];
            p.x += it.offset.x + it.rel.x + it.bp.left;
            p.y += it.offset.y + it.rel.y + it.bp.top;
            id = it.cb;
            guard += 1;
            if guard > self.items.len() { break }
        }
        p
    }

    fn containing_block(&self, id: ItemId) -> Option<ItemId> {
        if self.items[id].style.position == Position::Fixed {
            let mut p = self.items[id].parent;
            while let Some(i) = p { if self.items[i].style.transform.is_some() { return Some(i) } p = self.items[i].parent }
            return None;
        }
        let mut p = self.items[id].parent;
        while let Some(i) = p {
            let it = &self.items[i];
            if (it.style.position != Position::Static || it.style.transform.is_some()) && it.kind != Kind::Inline { return Some(i) }
            p = it.parent;
        }
        None
    }

    pub(crate) fn layout_abs(&mut self) {
        let mut i = 0;
        while i < self.abs.len() {
            let id = self.abs[i];
            i += 1;
            self.place_abs(id);
        }
    }

    fn place_abs(&mut self, id: ItemId) {
        let st = self.items[id].style.clone();
        let cb = self.containing_block(id);
        let (cx, cy, cw, ch) = match cb {
            None => (0.0, 0.0, self.view.width, self.view.height),
            Some(c) => {
                let o = self.content_origin(Some(c));
                let it = &self.items[c];
                let pad = |side: f32, bw: f32| side - bw;
                let bl = pad(it.bp.left, border(&it.style.border.left));
                let bt = pad(it.bp.top, border(&it.style.border.top));
                let br = pad(it.bp.right, border(&it.style.border.right));
                let bb = pad(it.bp.bottom, border(&it.style.border.bottom));
                let w = it.size.w - it.bp.left - it.bp.right + bl + br;
                let h = it.size.h - it.bp.top - it.bp.bottom + bt + bb;
                (o.x - bl, o.y - bt, w.max(0.0), h.max(0.0))
            }
        };
        let stat = { let o = self.content_origin(self.items[id].cb); let off = self.items[id].offset; Point { x: o.x + off.x, y: o.y + off.y } };
        let d = self.dims(id, cw, Some(ch));
        let ins = |l: &Length, b: f32| l.resolve(b).map(fin);
        let (left, right) = (ins(&st.inset.left, cw), ins(&st.inset.right, cw));
        let (top, bottom) = (ins(&st.inset.top, ch), ins(&st.inset.bottom, ch));
        let avail = cw - left.unwrap_or(0.0) - right.unwrap_or(0.0) - d.ml() - d.mr();
        let w = if self.is_replaced(id) { self.replaced_width(id, &d) }
            else if let Some(w) = d.w { d.clamp_w(w) }
            else if left.is_some() && right.is_some() { d.clamp_w(avail) }
            else { self.fit_width(id, &d, avail) };
        let force_h = if d.h.is_none() && top.is_some() && bottom.is_some() && st.aspect_ratio.is_none() && !self.is_replaced(id) {
            Some(d.clamp_h(ch - top.unwrap() - bottom.unwrap() - d.mt() - d.mb()))
        } else { None };
        let out = self.layout_box(id, w, force_h, cw, Some(ch), None);
        let h = out.size.h;
        let (mut ml, mut mr) = (d.ml(), d.mr());
        if let (Some(l), Some(r)) = (left, right) {
            let free = cw - l - r - w - ml - mr;
            match (d.m.left, d.m.right) { (None, None) if free >= 0.0 => { ml = free / 2.0; mr = ml } (None, Some(_)) => ml = free, (Some(_), None) => mr = free, _ => {} }
        }
        let (mut mt, mut mb) = (d.mt(), d.mb());
        if let (Some(t), Some(b)) = (top, bottom) {
            let free = ch - t - b - h - mt - mb;
            match (d.m.top, d.m.bottom) { (None, None) if free >= 0.0 => { mt = free / 2.0; mb = mt } (None, Some(_)) => mt = free, (Some(_), None) => mb = free, _ => {} }
        }
        let x = match (left, right) { (Some(l), _) => cx + l + ml, (None, Some(r)) => cx + cw - r - mr - w, _ => stat.x + ml };
        let y = match (top, bottom) { (Some(t), _) => cy + t + mt, (None, Some(b)) => cy + ch - b - mb - h, _ => stat.y + mt };
        let o = self.content_origin(cb);
        let it = &mut self.items[id];
        it.margin = Sides { top: mt, right: mr, bottom: mb, left: ml };
        it.cb = cb;
        it.rel = Point::default();
        it.offset = Point { x: fin(x - o.x), y: fin(y - o.y) };
    }
}

fn border(b: &Border) -> f32 { if matches!(b.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { fin(b.width).max(0.0) } }

impl Engine<'_> {
    pub(crate) fn layout_root(&mut self) {
        let Some(root) = self.root else { return };
        let (vw, vh) = (fin(self.view.width).max(0.0), fin(self.view.height).max(0.0));
        let d = self.dims(root, vw, Some(vh));
        let w = self.block_width(root, &d, vw - d.ml() - d.mr());
        self.layout_box(root, w, None, vw, Some(vh), None);
        let it = &mut self.items[root];
        it.cb = None;
        it.offset = Point { x: d.ml(), y: d.mt() };
        self.layout_abs();
    }

    /// Drops everything nested deeper than `max` levels.
    pub(crate) fn cap_depth(&mut self, max: usize) {
        let Some(root) = self.root else { return };
        let mut keep = vec![false; self.items.len()];
        let mut stack = vec![(root, 0usize)];
        let mut cut = false;
        while let Some((i, d)) = stack.pop() {
            keep[i] = true;
            if d >= max { cut |= !self.items[i].children.is_empty(); self.items[i].children.clear(); continue }
            for c in &self.items[i].children { stack.push((*c, d + 1)) }
        }
        self.abs.retain(|a| keep[*a]);
        if cut { self.warn(format!("content nested deeper than {max} levels was not laid out")) }
    }
}
