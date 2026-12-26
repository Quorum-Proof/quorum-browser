//! CSS Multi-column Layout Level 1: column count/width resolution, balanced fragmentation across
//! columns, and line-level splitting of flow children.
use crate::boxtree::{is_abs, is_float, Kind};
use crate::engine::{fin, BoxOut, Dims, Engine};
use crate::floats::FloatCtx;
use crate::flow::ItemId;
use crate::inline::FragKind;
use anvil_types::*;

/// Multi-column configuration for a block container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultiCol {
    pub count: Option<u32>,
    pub width: Option<f32>,
    /// Explicit column gap in px; `None` uses the element's `column-gap` or `1em` default.
    pub gap: Option<f32>,
}

/// Resolves `(used_column_count, used_column_width)` per CSS Multi-column Layout Level 1 §3.4.
pub(crate) fn resolve_columns(avail_w: f32, count: Option<u32>, width: Option<f32>, gap: f32) -> (usize, f32) {
    let avail_w = fin(avail_w).max(0.0);
    let gap = fin(gap).max(0.0);
    let count = count.filter(|&c| c > 0);
    let width = width.filter(|&w| w.is_finite() && w > 0.0);
    if avail_w <= 0.0 {
        return (1, 0.0);
    }
    let n = match (count, width) {
        (None, None) => return (1, avail_w),
        (Some(c), None) => c as usize,
        (None, Some(w)) => (((avail_w + gap) / (w + gap)).floor() as usize).max(1),
        (Some(c), Some(w)) => (c as usize).min((((avail_w + gap) / (w + gap)).floor() as usize).max(1)),
    };
    let n = n.clamp(1, 1024);
    let col_w = ((avail_w - gap * (n - 1) as f32) / n as f32).max(0.0);
    (n, col_w)
}

/// Extracts a `MultiCol` spec from explicit overrides or `--column-count` / `--column-width` custom properties.
pub(crate) fn spec_for(st: &ComputedStyle, override_spec: Option<MultiCol>, cw: f32) -> Option<MultiCol> {
    let base = if let Some(ov) = override_spec {
        ov
    } else if !st.custom.is_empty() {
        let count = st
            .custom
            .get("--column-count")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|&c| c > 0);
        let width = st
            .custom
            .get("--column-width")
            .and_then(|v| parse_px_hint(v, st.font.size))
            .filter(|&w| w > 0.0);
        if count.is_none() && width.is_none() {
            return None;
        }
        MultiCol { count, width, gap: None }
    } else {
        return None;
    };
    if base.count.is_none() && base.width.is_none() {
        return None;
    }
    let gap = base.gap.unwrap_or_else(|| {
        let g = st.column_gap.resolve(cw).map(fin).unwrap_or(0.0);
        if g > 0.0 { g } else { fin(st.font.size).max(0.0) }
    });
    Some(MultiCol { count: base.count, width: base.width, gap: Some(gap.max(0.0)) })
}

fn parse_px_hint(raw: &str, font_size: f32) -> Option<f32> {
    let s = raw.trim();
    if let Some(n) = s.strip_suffix("px") {
        n.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
    } else if let Some(n) = s.strip_suffix("em") {
        n.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0).map(|v| v * font_size)
    } else {
        s.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
    }
}

enum SliceTarget {
    /// Whole block child of the multicol container.
    Block(ItemId),
    /// A single visual line band of `item`'s fragments (`frag_indices` into `items[item].frags`).
    Line { item: ItemId, frag_indices: Vec<usize>, atomic_items: Vec<ItemId> },
}

struct Slice {
    y0: f32,
    h: f32,
    gap_before: f32,
    target: SliceTarget,
}

/// Groups an IFC's fragments into vertical line bands so lines move together across column breaks.
fn group_line_bands(frags: &[crate::inline::Frag]) -> Vec<(f32, f32, Vec<usize>)> {
    let mut order: Vec<usize> = (0..frags.len()).collect();
    order.sort_by(|&a, &b| frags[a].rect.y.total_cmp(&frags[b].rect.y));
    let mut bands: Vec<(f32, f32, Vec<usize>)> = Vec::new();
    for idx in order {
        let r = frags[idx].rect;
        let y0 = r.y;
        let y1 = r.y + r.h.max(0.0);
        if let Some(last) = bands.last_mut() {
            // Overlap vertically -> belongs to the same visual line box.
            if y0 < last.1 - 0.5 || (r.h <= 0.01 && (y0 - last.0).abs() < 1.0) {
                last.0 = last.0.min(y0);
                last.1 = last.1.max(y1);
                last.2.push(idx);
                continue;
            }
        }
        bands.push((y0, y1, vec![idx]));
    }
    bands
}

fn pack_columns(slices: &[Slice], limit_h: f32, max_cols: Option<usize>) -> Option<(Vec<(usize, f32)>, f32)> {
    let mut out = Vec::with_capacity(slices.len());
    let mut col = 0usize;
    let mut cur_y = 0.0_f32;
    let mut max_h = 0.0_f32;

    for s in slices {
        let gap = if cur_y > 0.0 { s.gap_before } else { 0.0 };
        if cur_y > 0.0 && cur_y + gap + s.h > limit_h + 0.05 {
            col += 1;
            if let Some(mc) = max_cols {
                if col >= mc {
                    return None;
                }
            }
            cur_y = 0.0;
        }
        let y = if cur_y > 0.0 { cur_y + gap } else { 0.0 };
        out.push((col, y));
        cur_y = y + s.h;
        max_h = max_h.max(cur_y);
    }
    Some((out, max_h))
}

impl Engine<'_> {
    pub(crate) fn layout_multicol(
        &mut self,
        id: ItemId,
        cw: f32,
        ch: Option<f32>,
        d: &Dims,
        spec: MultiCol,
        out: &mut BoxOut,
    ) -> f32 {
        let gap = spec.gap.unwrap_or_else(|| fin(self.items[id].style.font.size).max(0.0));
        let (col_count, col_w) = resolve_columns(cw, spec.count, spec.width, gap);
        if col_count <= 1 || col_w <= 0.0 {
            let mut own = FloatCtx::default();
            return self.layout_flow_inner(id, cw, ch, d, true, ch.is_none(), &mut own, Point::default(), out);
        }

        // Lay out content into a single vertical strip at `col_w` (establishing an independent BFC).
        let mut own = FloatCtx::default();
        let strip_h = self.layout_flow_inner(id, col_w, None, d, true, true, &mut own, Point::default(), out);

        let mut slices: Vec<Slice> = Vec::new();
        if self.items[id].ifc {
            let bands = group_line_bands(&self.items[id].frags);
            for (y0, y1, indices) in bands {
                let atomics: Vec<ItemId> = indices
                    .iter()
                    .filter_map(|&fi| {
                        let f = &self.items[id].frags[fi];
                        matches!(f.kind, FragKind::Atomic).then_some(f.item)
                    })
                    .collect();
                slices.push(Slice {
                    y0,
                    h: (y1 - y0).max(0.0),
                    gap_before: 0.0,
                    target: SliceTarget::Line { item: id, frag_indices: indices, atomic_items: atomics },
                });
            }
        } else {
            let kids = self.items[id].children.clone();
            for c in kids {
                let it = &self.items[c];
                if is_abs(&it.style) || is_float(&it.style) || matches!(it.kind, Kind::Marker(_)) {
                    continue;
                }
                let cy = it.offset.y;
                let ch_box = it.size.h;
                // Plain IFC paragraphs without top/bottom borders/padding split line-by-line across columns.
                if it.ifc
                    && !it.frags.is_empty()
                    && it.bp.top == 0.0
                    && it.bp.bottom == 0.0
                    && it.style.background_color.a == 0
                    && it.style.background.is_empty()
                {
                    let bands = group_line_bands(&it.frags);
                    if bands.len() > 1 {
                        for (ly0, ly1, indices) in bands {
                            let atomics: Vec<ItemId> = indices
                                .iter()
                                .filter_map(|&fi| {
                                    let f = &self.items[c].frags[fi];
                                    matches!(f.kind, FragKind::Atomic).then_some(f.item)
                                })
                                .collect();
                            slices.push(Slice {
                                y0: cy + ly0,
                                h: (ly1 - ly0).max(0.0),
                                gap_before: 0.0,
                                target: SliceTarget::Line { item: c, frag_indices: indices, atomic_items: atomics },
                            });
                        }
                        continue;
                    }
                }
                slices.push(Slice {
                    y0: cy,
                    h: ch_box.max(0.0),
                    gap_before: 0.0,
                    target: SliceTarget::Block(c),
                });
            }
        }

        if slices.is_empty() {
            return strip_h;
        }
        slices.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        for i in 1..slices.len() {
            let prev_end = slices[i - 1].y0 + slices[i - 1].h;
            slices[i].gap_before = (slices[i].y0 - prev_end).max(0.0);
        }

        let (placements, balanced_h) = if let Some(fixed_h) = ch {
            pack_columns(&slices, fixed_h.max(0.0), None).unwrap()
        } else {
            let mut lo = slices.iter().map(|s| s.h).fold(0.0_f32, f32::max);
            let mut hi = strip_h.max(lo);
            for _ in 0..32 {
                let mid = (lo + hi) * 0.5;
                if pack_columns(&slices, mid, Some(col_count)).is_some() {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            pack_columns(&slices, hi + 0.05, Some(col_count))
                .unwrap_or_else(|| pack_columns(&slices, strip_h + 1.0, None).unwrap())
        };

        let rtl = self.items[id].style.rtl;
        let col_x = |c: usize| -> f32 {
            let idx = if rtl && c < col_count { col_count - 1 - c } else { c };
            idx as f32 * (col_w + gap)
        };

        // Apply column offsets to every slice.
        for (slice, (col, target_y)) in slices.into_iter().zip(placements) {
            let dx = col_x(col);
            match slice.target {
                SliceTarget::Block(c) => {
                    let it = &mut self.items[c];
                    it.offset.x += dx;
                    it.offset.y = target_y;
                }
                SliceTarget::Line { item, frag_indices, atomic_items } => {
                    let dy = target_y - slice.y0;
                    for fi in frag_indices {
                        let f = &mut self.items[item].frags[fi];
                        f.rect.x += dx;
                        f.rect.y += dy;
                    }
                    for ai in atomic_items {
                        let a = &mut self.items[ai];
                        a.offset.x += dx;
                        a.offset.y += dy;
                    }
                }
            }
        }

        // Recompute bounding boxes of any split IFC child paragraphs to enclose their moved fragments.
        if !self.items[id].ifc {
            for c in self.items[id].children.clone() {
                if self.items[c].ifc && !self.items[c].frags.is_empty() {
                    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
                    for f in &self.items[c].frags {
                        min_y = min_y.min(f.rect.y);
                        max_y = max_y.max(f.rect.y + f.rect.h);
                    }
                    if min_y.is_finite() && max_y >= min_y {
                        self.items[c].size.h = max_y.max(0.0);
                    }
                }
            }
        }

        balanced_h
    }
}
