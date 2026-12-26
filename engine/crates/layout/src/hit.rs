//! Paint order, hit testing and transformed bounds over a finished `LayoutTree`. All iterative.
use crate::{BoxKind, LayoutTree};
use anvil_types::*;

pub(crate) type M = [f32; 6];
fn mul(a: &M, b: &M) -> M {
    [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]]
}
fn inv(m: &M) -> Option<M> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-9 || !det.is_finite() { return None }
    Some([m[3] / det, -m[1] / det, -m[2] / det, m[0] / det, (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det])
}
fn apply(m: &M, p: Point) -> Point { Point { x: m[0] * p.x + m[2] * p.y + m[4], y: m[1] * p.x + m[3] * p.y + m[5] } }
fn intersect(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

pub(crate) struct Info<'s> { pub style: Vec<Option<&'s ComputedStyle>>, pub owner: Vec<Option<NodeId>>, pub m: Vec<Option<M>>, pub clip: Vec<Option<Rect>> }

impl LayoutTree {
    /// Styles, owning elements, transforms and clips per box. Boxes are stored parents first.
    pub(crate) fn info<'s>(&self, styles: &'s StyleMap) -> Info<'s> {
        let n = self.boxes.len();
        let mut inf = Info { style: vec![None; n], owner: vec![None; n], m: vec![None; n], clip: vec![None; n] };
        for (i, b) in self.boxes.iter().enumerate() {
            let parent = b.parent.filter(|p| *p < i);
            let own = match (b.node, b.pseudo) {
                (Some(nd), Some(ps)) => styles.pseudo.get(&(nd, ps)).map(|a| &**a).or_else(|| styles.get(nd)).map(|s| (s, nd)),
                (Some(nd), None) => styles.get(nd).map(|s| (s, nd)),
                _ => None,
            };
            let inherit_owner = parent.and_then(|p| inf.owner[p]);
            match own {
                Some((s, nd)) if !matches!(b.kind, BoxKind::Text { .. }) || b.pseudo.is_some() => { inf.style[i] = Some(s); inf.owner[i] = Some(nd) }
                _ => { inf.style[i] = parent.and_then(|p| inf.style[p]); inf.owner[i] = inherit_owner }
            }
            let pm = parent.and_then(|p| inf.m[p]);
            let local = inf.style[i].filter(|_| own.is_some() && matches!(b.kind, BoxKind::Block | BoxKind::Replaced)).and_then(|s| s.transform).map(|t| {
                let r = b.rect;
                let ox = r.x + s_len(&inf.style[i].unwrap().transform_origin.0, r.w);
                let oy = r.y + s_len(&inf.style[i].unwrap().transform_origin.1, r.h);
                let mut m = t.m;
                m[4] += t.translate_percent.0 * r.w / 100.0;
                m[5] += t.translate_percent.1 * r.h / 100.0;
                mul(&mul(&[1.0, 0.0, 0.0, 1.0, ox, oy], &m), &[1.0, 0.0, 0.0, 1.0, -ox, -oy])
            });
            inf.m[i] = match (pm, local) { (Some(a), Some(l)) => Some(mul(&a, &l)), (a, l) => a.or(l) };
            inf.clip[i] = if b.fixed { None } else {
                parent.and_then(|p| {
                    let pc = inf.clip[p];
                    let ps = inf.style[p].filter(|_| inf.owner[p].is_some() && matches!(self.boxes[p].kind, BoxKind::Block | BoxKind::Replaced));
                    let clips = ps.is_some_and(|s| s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible);
                    if clips {
                        let pb = &self.boxes[p];
                        let s = ps.unwrap();
                        let bw = |b: &Border| if matches!(b.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { b.width };
                        let mut pad = Rect::new(pb.rect.x + bw(&s.border.left), pb.rect.y + bw(&s.border.top), pb.rect.w - bw(&s.border.left) - bw(&s.border.right), pb.rect.h - bw(&s.border.top) - bw(&s.border.bottom));
                        if s.overflow_x == Overflow::Visible { pad.x = -1e9; pad.w = 2e9 }
                        if s.overflow_y == Overflow::Visible { pad.y = -1e9; pad.h = 2e9 }
                        Some(pc.map_or(pad, |c| intersect(c, pad)))
                    } else { pc }
                })
            };
        }
        inf
    }

    /// Boxes in painting order: stacking contexts by z-index, positioned boxes above flow.
    pub(crate) fn paint_order(&self, inf: &Info) -> Vec<usize> {
        let Some(root) = self.root else { return vec![] };
        let positioned = |b: usize| inf.owner[b].is_some() && !matches!(self.boxes[b].kind, BoxKind::Text { .. }) && inf.style[b].is_some_and(|s| s.position != Position::Static);
        let ctx = |b: usize| -> Option<i32> {
            if matches!(self.boxes[b].kind, BoxKind::Text { .. }) { return None }
            let s = inf.style[b]?;
            let flex_item = self.boxes[b].parent.and_then(|p| inf.style[p]).is_some_and(|p| matches!(p.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid));
            let z = s.z_index;
            if (s.position != Position::Static && z.is_some()) || (flex_item && z.is_some()) || s.stacks_alone() || matches!(s.position, Position::Fixed | Position::Sticky) {
                Some(z.unwrap_or(0))
            } else { None }
        };
        enum T { Ctx(usize), Emit(usize) }
        let mut out = Vec::with_capacity(self.boxes.len());
        let mut tasks = vec![T::Ctx(root)];
        while let Some(t) = tasks.pop() {
            let r = match t { T::Emit(b) => { out.push(b); continue } T::Ctx(r) => r };
            let (mut neg, mut flow, mut zero, mut pos) = (vec![], vec![], vec![], vec![]);
            let mut walk: Vec<usize> = self.boxes[r].children.iter().rev().copied().collect();
            while let Some(c) = walk.pop() {
                if let Some(z) = ctx(c) { if z < 0 { neg.push((z, c)) } else if z == 0 { zero.push(c) } else { pos.push((z, c)) } continue }
                if positioned(c) { zero.push(c); continue }
                flow.push(c);
                walk.extend(self.boxes[c].children.iter().rev().copied());
            }
            neg.sort_by_key(|p| p.0); pos.sort_by_key(|p| p.0);
            let mut order: Vec<T> = vec![T::Emit(r)];
            order.extend(neg.into_iter().map(|p| T::Ctx(p.1)));
            order.extend(flow.into_iter().map(T::Emit));
            order.extend(zero.into_iter().map(T::Ctx));
            order.extend(pos.into_iter().map(|p| T::Ctx(p.1)));
            tasks.extend(order.into_iter().rev());
        }
        out
    }

    pub(crate) fn hit(&self, styles: &StyleMap, at: Point) -> Option<NodeId> {
        let inf = self.info(styles);
        for b in self.paint_order(&inf).into_iter().rev() {
            let Some(s) = inf.style[b] else { continue };
            if s.visibility != Visibility::Visible || s.pointer_events_none { continue }
            let p = match inf.m[b] { Some(m) => match inv(&m) { Some(i) => apply(&i, at), None => continue }, None => at };
            if !self.boxes[b].rect.contains(p) { continue }
            if let Some(c) = inf.clip[b] { if !c.contains(p) { continue } }
            if let Some(o) = inf.owner[b] { return Some(o) }
        }
        None
    }

    /// Like `bounds`, but with CSS transforms applied, as `getBoundingClientRect` does.
    pub fn bounds_transformed(&self, styles: &StyleMap, node: NodeId) -> Option<Rect> {
        let inf = self.info(styles);
        let mut u: Option<(f32, f32, f32, f32)> = None;
        for (i, b) in self.boxes.iter().enumerate() {
            if b.node != Some(node) || b.pseudo.is_some() { continue }
            let r = b.rect;
            let pts = [Point { x: r.x, y: r.y }, Point { x: r.x + r.w, y: r.y }, Point { x: r.x, y: r.y + r.h }, Point { x: r.x + r.w, y: r.y + r.h }];
            for p in pts {
                let q = inf.m[i].map_or(p, |m| apply(&m, p));
                u = Some(match u { None => (q.x, q.y, q.x, q.y), Some((a, b, c, d)) => (a.min(q.x), b.min(q.y), c.max(q.x), d.max(q.y)) });
            }
        }
        u.map(|(a, b, c, d)| Rect::new(a, b, c - a, d - b))
    }
}
fn s_len(l: &Length, basis: f32) -> f32 { l.resolve(basis).unwrap_or(basis / 2.0) }
