//! Items and fragments to the public `LayoutTree`, in absolute page coordinates.
use crate::boxtree::Kind;
use crate::engine::{fin, Engine};
use crate::flow::ItemId;
use crate::inline::FragKind;
use crate::{BoxKind, LayoutBox, LayoutTree};
use anvil_types::*;

impl Engine<'_> {
    pub(crate) fn emit(&mut self) -> LayoutTree {
        let mut t = LayoutTree { grid_tracks: std::mem::take(&mut self.grid_tracks).into(), ..Default::default() };
        let Some(root) = self.root else { t.page = Size { w: self.view.width, h: self.view.height }; return t };
        let mut origin = vec![Point::default(); self.items.len()];
        let (mut maxx, mut maxy) = (self.view.width, self.view.height);
        let mut stack: Vec<(ItemId, Option<usize>)> = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            if self.items[id].collapsed
                || matches!(self.items[id].style.display, Display::TableColumn | Display::TableColumnGroup)
            {
                continue;
            }
            self.sticky(id, &origin);
            let it = &self.items[id];
            let base = it.cb.map(|c| origin[c]).unwrap_or_default();
            let tl = Point { x: base.x + it.offset.x + it.rel.x, y: base.y + it.offset.y + it.rel.y };
            origin[id] = Point { x: tl.x + it.bp.left, y: tl.y + it.bp.top };
            let rect = Rect::new(tl.x, tl.y, it.size.w, it.size.h);
            let content = Rect::new(origin[id].x, origin[id].y, (it.size.w - it.bp.left - it.bp.right).max(0.0), (it.size.h - it.bp.top - it.bp.bottom).max(0.0));
            let kind = match &it.kind {
                Kind::Replaced(_) => BoxKind::Replaced,
                Kind::Marker(t) => BoxKind::Marker { text: t.clone() },
                Kind::Inline => BoxKind::Inline,
                _ => BoxKind::Block,
            };
            let fixed = it.style.position == Position::Fixed;
            let me = t.boxes.len();
            t.boxes.push(LayoutBox { node: it.node, pseudo: it.pseudo, kind, rect, content, children: vec![], parent, fixed });
            if let Some(p) = parent { t.boxes[p].children.push(me) }
            if !fixed { maxx = maxx.max(fin(rect.x + rect.w)); maxy = maxy.max(fin(rect.y + rect.h)) }
            let mark = stack.len();
            if it.ifc {
                for c in &it.children { if matches!(self.items[*c].kind, Kind::Marker(_)) { stack.push((*c, Some(me))) } }
                let mut fbox: Vec<usize> = Vec::with_capacity(it.frags.len());
                let o = origin[id];
                for f in &it.frags {
                    let par = f.parent.map(|p| fbox[p]).unwrap_or(me);
                    match &f.kind {
                        FragKind::Atomic => { stack.push((f.item, Some(par))); fbox.push(par) }
                        k => {
                            let fi = &self.items[f.item];
                            let r = Rect::new(o.x + f.rect.x, o.y + f.rect.y, f.rect.w, f.rect.h);
                            let kind = match k { FragKind::Text { text, shaped, baseline } => BoxKind::Text { text: text.clone(), shaped: shaped.clone(), baseline: *baseline }, _ => BoxKind::Inline };
                            let content = if matches!(kind, BoxKind::Inline) {
                                Rect::new(r.x + fi.bp.left, r.y + fi.bp.top, (r.w - fi.bp.left - fi.bp.right).max(0.0), (r.h - fi.bp.top - fi.bp.bottom).max(0.0))
                            } else { r };
                            let b = t.boxes.len();
                            t.boxes.push(LayoutBox { node: fi.node, pseudo: fi.pseudo, kind, rect: r, content, children: vec![], parent: Some(par), fixed: false });
                            t.boxes[par].children.push(b);
                            fbox.push(b);
                            maxx = maxx.max(fin(r.x + r.w)); maxy = maxy.max(fin(r.y + r.h));
                        }
                    }
                }
            } else {
                for c in &it.children {
                    if matches!(self.items[*c].kind, Kind::Text(_) | Kind::Br) { continue }
                    stack.push((*c, Some(me)));
                }
            }
            stack[mark..].reverse();
        }
        t.root = Some(0);
        t.page = Size { w: maxx, h: maxy };
        t
    }

    /// Sticky positioning relative to the scrollport (viewport shifted by `self.scroll`, or nearest
    /// scroll container ancestor), clamped within the containing block.
    fn sticky(&mut self, id: ItemId, origin: &[Point]) {
        let st = self.items[id].style.clone();
        if st.position != Position::Sticky { return }
        let mut p_opt = self.items[id].parent;
        while let Some(cand) = p_opt {
            if self.items[cand].kind != Kind::Inline { break }
            p_opt = self.items[cand].parent;
        }
        let Some(p) = p_opt else { return };
        let it = &self.items[id];
        let base = it.cb.map(|c| origin[c]).unwrap_or_default();
        let (x, y) = (base.x + it.offset.x, base.y + it.offset.y);
        let pp = &self.items[p];
        let (pleft, ptop) = (origin[p].x, origin[p].y);
        let pbottom = ptop + (pp.size.h - pp.bp.top - pp.bp.bottom).max(0.0);
        let pright = pleft + (pp.size.w - pp.bp.left - pp.bp.right).max(0.0);

        // Nearest scrollport: an ancestor with non-visible overflow (excluding root/body which scroll the viewport).
        let (mut sx, mut sy, mut sw, mut sh) = (fin(self.scroll.x), fin(self.scroll.y), fin(self.view.width), fin(self.view.height));
        let mut anc = Some(p);
        while let Some(a) = anc {
            let ait = &self.items[a];
            let is_doc_scroll = Some(a) == self.root || ait.node.is_some_and(|n| self.doc.tag(n) == "body");
            if !is_doc_scroll && (ait.style.overflow_x.scrolls() || ait.style.overflow_y.scrolls()) {
                let bw_l = if matches!(ait.style.border.left.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { fin(ait.style.border.left.width).max(0.0) };
                let bw_r = if matches!(ait.style.border.right.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { fin(ait.style.border.right.width).max(0.0) };
                let bw_t = if matches!(ait.style.border.top.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { fin(ait.style.border.top.width).max(0.0) };
                let bw_b = if matches!(ait.style.border.bottom.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { fin(ait.style.border.bottom.width).max(0.0) };
                let pad_l = ait.bp.left - bw_l;
                let pad_t = ait.bp.top - bw_t;
                sx = origin[a].x - pad_l;
                sy = origin[a].y - pad_t;
                sw = (ait.size.w - bw_l - bw_r).max(0.0);
                sh = (ait.size.h - bw_t - bw_b).max(0.0);
                break;
            }
            anc = ait.parent;
        }

        let mut d = Point::default();
        if let Some(t) = st.inset.top.resolve(sh).map(fin) {
            let want = sy + t;
            if y < want {
                let max_y = (pbottom - it.size.h).max(ptop);
                d.y = (want.min(max_y) - y).max(0.0);
            }
        } else if let Some(b) = st.inset.bottom.resolve(sh).map(fin) {
            let lim = sy + sh - b;
            if y + it.size.h > lim {
                let target = (lim - it.size.h).max(ptop);
                d.y = (target - y).min(0.0);
            }
        }
        if let Some(l) = st.inset.left.resolve(sw).map(fin) {
            let want = sx + l;
            if x < want {
                let max_x = (pright - it.size.w).max(pleft);
                d.x = (want.min(max_x) - x).max(0.0);
            }
        } else if let Some(r) = st.inset.right.resolve(sw).map(fin) {
            let lim = sx + sw - r;
            if x + it.size.w > lim {
                let target = (lim - it.size.w).max(pleft);
                d.x = (target - x).min(0.0);
            }
        }
        self.items[id].rel = d;
    }
}
