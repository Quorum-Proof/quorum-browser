//! Min-content and max-content widths (border box), memoized for one layout pass.
use crate::boxtree::{is_abs, Kind};
use crate::engine::{fin, Engine, INF};
use crate::flow::{Avail, ItemId};
use crate::inline::Unit;
use anvil_types::*;

impl Engine<'_> {
    fn margin_px(l: &Length) -> f32 { match l { Length::Px(p) => fin(*p), Length::Calc(p, _) => fin(*p), _ => 0.0 } }

    pub(crate) fn intrinsic_of(&mut self, id: ItemId) -> (f32, f32) {
        if let Some(v) = self.intrinsic.get(&id) { return *v }
        self.pin(4);
        let v = self.intrinsic_uncached(id);
        self.pout();
        v
    }

    fn intrinsic_uncached(&mut self, id: ItemId) -> (f32, f32) {
        self.intrinsic.insert(id, (0.0, 0.0)); // a cycle (width: min-content inside itself) reads zero
        let d = self.dims(id, INF, None);
        let content = match self.items[id].kind.clone() {
            Kind::Replaced(_) => {
                let w = self.replaced_width(id, &d) - d.bp_w();
                // A cyclic percentage on a replaced element can shrink to zero
                // for min-content. The natural size still informs max-content.
                let st = &self.items[id].style;
                let percent = |l: Length| matches!(l, Length::Percent(_))
                    || matches!(l, Length::Calc(_, p) if p != 0.);
                let can_shrink = percent(st.width) || st.max_width.is_some_and(percent);
                (if can_shrink { 0. } else { w }, w)
            }
            Kind::Flow if self.items[id].ifc => self.inline_intrinsic(id),
            Kind::Flow => {
                let (mut mn, mut mx) = (0.0f32, 0.0f32);
                for c in self.items[id].children.clone() {
                    let st = self.items[c].style.clone();
                    if is_abs(&st) || matches!(self.items[c].kind, Kind::Marker(_)) { continue }
                    let (a, b) = self.intrinsic_of(c);
                    let m = Self::margin_px(&st.margin.left) + Self::margin_px(&st.margin.right);
                    mn = mn.max(a + m); mx = mx.max(b + m);
                }
                (mn, mx)
            }
            Kind::Flex | Kind::Grid | Kind::Table => {
                let mut r = [0.0; 2];
                for (i, a) in [Avail::MinContent, Avail::MaxContent].into_iter().enumerate() {
                    self.placing.push((id, 0.0, None));
                    let s = if self.items[id].kind == Kind::Table { crate::table::layout(self, id, a, None) } else { crate::flex_grid::layout(self, id, a, None) };
                    self.placing.pop();
                    r[i] = fin(s.w).max(0.0);
                }
                self.items[id].key = None;
                (r[0], r[1].max(r[0]))
            }
            _ => (0.0, 0.0),
        };
        let spec = if matches!(self.items[id].style.width, Length::MinContent | Length::MaxContent | Length::FitContent) { None } else { d.w };
        let (mn, mx) = match spec { Some(w) => (w, w), None => (content.0 + d.bp_w(), content.1 + d.bp_w()) };
        let v = (d.clamp_w(mn), d.clamp_w(mx));
        self.intrinsic.insert(id, v);
        v
    }

    fn inline_intrinsic(&mut self, id: ItemId) -> (f32, f32) {
        let (_buf, units) = self.collect(id, 0.0);
        let indent = self.items[id].style.text_indent.resolve(0.0).map(fin).unwrap_or(0.0);
        let (mut mn, mut best, mut line, mut group, mut last_trail) = (0.0f32, 0.0f32, indent, indent, 0.0f32);
        for u in &units {
            match u {
                Unit::Text { w, trail, brk, forced, .. } => {
                    line += w; group += w; last_trail = *trail;
                    if *brk { mn = mn.max(group - trail); group = 0.0 }
                    if *forced { best = best.max(line - trail); line = 0.0; last_trail = 0.0 }
                }
                Unit::Open { w, .. } | Unit::Close { w, .. } => { line += w; group += w }
                Unit::Atomic { item, .. } | Unit::Float { item } => {
                    let (a, b) = self.intrinsic_of(*item);
                    let st = self.items[*item].style.clone();
                    let m = Self::margin_px(&st.margin.left) + Self::margin_px(&st.margin.right);
                    mn = mn.max(group).max(a + m); group = 0.0;
                    line += b + m; last_trail = 0.0;
                }
                Unit::Br { .. } => { best = best.max(line - last_trail); mn = mn.max(group); line = 0.0; group = 0.0; last_trail = 0.0 }
                Unit::Abs { .. } => {}
            }
        }
        mn = mn.max(group - last_trail);
        best = best.max(line - last_trail);
        (mn.max(0.0), best.max(mn).max(0.0))
    }
}
