#[path = "flex_grid_flex.rs"]
mod flex;
#[path = "flex_grid_grid.rs"]
mod grid;
#[path = "flex_grid_grid_place.rs"]
mod grid_place;
#[cfg(test)]
#[path = "flex_grid_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "flex_grid_placement_tests.rs"]
mod placement_tests;

use crate::flow::*;
use anvil_types::*;

pub(crate) const MAX_COORD: f32 = 1.0e7;
pub(crate) const MAX_CONTENTS_DEPTH: usize = 32;

/// Lays out a flex or grid container's items and returns its content size.
pub(crate) fn layout(
    flow: &mut dyn Flow,
    container: ItemId,
    width: Avail,
    height: Option<f32>,
) -> Size {
    let style = flow.style(container);
    match style.display {
        Display::Grid | Display::InlineGrid => grid::layout_grid(flow, container, &style, width, height),
        _ => flex::layout_flex(flow, container, &style, width, height),
    }
}

#[inline]
pub(crate) fn sanitize_f32(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-MAX_COORD, MAX_COORD) } else { 0.0 }
}

#[inline]
pub(crate) fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, MAX_COORD) } else { 0.0 }
}

#[inline]
pub(crate) fn border_width(b: Border) -> f32 {
    if matches!(b.style, BorderStyle::None | BorderStyle::Hidden) {
        0.0
    } else {
        sanitize_nonneg(b.width)
    }
}

#[inline]
pub(crate) fn resolve_length(len: Length, basis: Option<f32>) -> Option<f32> {
    match len {
        Length::Px(p) => Some(sanitize_f32(p)),
        Length::Percent(p) => basis.map(|b| sanitize_f32(b * sanitize_f32(p) / 100.0)),
        Length::Calc(p, c) => {
            let p = sanitize_f32(p);
            let c = sanitize_f32(c);
            if c == 0.0 {
                Some(p)
            } else {
                basis.map(|b| sanitize_f32(p + b * c / 100.0))
            }
        }
        _ => None,
    }
}

#[inline]
pub(crate) fn resolve_nonneg(len: Length, basis: Option<f32>) -> Option<f32> {
    resolve_length(len, basis).map(|v| v.max(0.0))
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BoxEdges {
    pub pad_l: f32,
    pub pad_r: f32,
    pub pad_t: f32,
    pub pad_b: f32,
    pub bdr_l: f32,
    pub bdr_r: f32,
    pub bdr_t: f32,
    pub bdr_b: f32,
    pub mar_l: f32,
    pub mar_r: f32,
    pub mar_t: f32,
    pub mar_b: f32,
    pub mar_l_auto: bool,
    pub mar_r_auto: bool,
    pub mar_t_auto: bool,
    pub mar_b_auto: bool,
}

impl BoxEdges {
    /// Percentage padding and margins resolve against the containing block's inline size (width).
    pub(crate) fn from_style(s: &ComputedStyle, pct_basis: Option<f32>) -> Self {
        let pad_l = resolve_nonneg(s.padding.left, pct_basis).unwrap_or(0.0);
        let pad_r = resolve_nonneg(s.padding.right, pct_basis).unwrap_or(0.0);
        let pad_t = resolve_nonneg(s.padding.top, pct_basis).unwrap_or(0.0);
        let pad_b = resolve_nonneg(s.padding.bottom, pct_basis).unwrap_or(0.0);
        let bdr_l = border_width(s.border.left);
        let bdr_r = border_width(s.border.right);
        let bdr_t = border_width(s.border.top);
        let bdr_b = border_width(s.border.bottom);
        let mar_l_auto = matches!(s.margin.left, Length::Auto);
        let mar_r_auto = matches!(s.margin.right, Length::Auto);
        let mar_t_auto = matches!(s.margin.top, Length::Auto);
        let mar_b_auto = matches!(s.margin.bottom, Length::Auto);
        let mar_l = if mar_l_auto { 0.0 } else { resolve_length(s.margin.left, pct_basis).unwrap_or(0.0) };
        let mar_r = if mar_r_auto { 0.0 } else { resolve_length(s.margin.right, pct_basis).unwrap_or(0.0) };
        let mar_t = if mar_t_auto { 0.0 } else { resolve_length(s.margin.top, pct_basis).unwrap_or(0.0) };
        let mar_b = if mar_b_auto { 0.0 } else { resolve_length(s.margin.bottom, pct_basis).unwrap_or(0.0) };
        Self {
            pad_l, pad_r, pad_t, pad_b,
            bdr_l, bdr_r, bdr_t, bdr_b,
            mar_l, mar_r, mar_t, mar_b,
            mar_l_auto, mar_r_auto, mar_t_auto, mar_b_auto,
        }
    }

    #[inline] pub(crate) fn pb_h(&self) -> f32 { self.pad_l + self.pad_r + self.bdr_l + self.bdr_r }
    #[inline] pub(crate) fn pb_v(&self) -> f32 { self.pad_t + self.pad_b + self.bdr_t + self.bdr_b }
    #[inline] pub(crate) fn mar_h(&self) -> f32 { self.mar_l + self.mar_r }
    #[inline] pub(crate) fn mar_v(&self) -> f32 { self.mar_t + self.mar_b }
}

/// Converts a resolved CSS length into an inner (content-box) size according to `box-sizing`.
#[inline]
pub(crate) fn to_inner_size(resolved: f32, pb: f32, box_sizing: BoxSizing) -> f32 {
    match box_sizing {
        BoxSizing::ContentBox => resolved.max(0.0),
        BoxSizing::BorderBox => (resolved - pb).max(0.0),
    }
}

/// Converts a resolved CSS length into a border-box size according to `box-sizing`.
#[inline]
pub(crate) fn to_border_size(resolved: f32, pb: f32, box_sizing: BoxSizing) -> f32 {
    match box_sizing {
        BoxSizing::ContentBox => resolved.max(0.0) + pb,
        BoxSizing::BorderBox => resolved.max(pb),
    }
}

/// Clamps `val` to `[min_v, max_v]` where `min_v` wins over `max_v` per CSS Sizing.
#[inline]
pub(crate) fn clamp_css(val: f32, min_v: f32, max_v: f32) -> f32 {
    val.min(max_v).max(min_v)
}

#[inline]
pub(crate) fn valid_aspect_ratio(ar: Option<f32>) -> Option<f32> {
    ar.filter(|&r| r.is_finite() && r > 1e-6 && r < 1e6)
}

/// Collects in-flow items for a flex/grid container, flattening `display: contents`
/// and defensively filtering out `display: none` and out-of-flow (`absolute`/`fixed`) boxes.
pub(crate) fn collect_in_flow_items(flow: &dyn Flow, container: ItemId) -> Vec<ItemId> {
    let mut out = Vec::new();
    collect_recursive(flow, container, 0, &mut out);
    out
}

fn collect_recursive(flow: &dyn Flow, container: ItemId, depth: usize, out: &mut Vec<ItemId>) {
    if depth >= MAX_CONTENTS_DEPTH {
        return;
    }
    for id in flow.items(container) {
        let s = flow.style(id);
        if s.display == Display::None || matches!(s.position, Position::Absolute | Position::Fixed) {
            continue;
        }
        if s.display == Display::Contents {
            collect_recursive(flow, id, depth + 1, out);
        } else {
            out.push(id);
        }
    }
}

/// Computes `(initial_offset, extra_between_gap)` for content distribution along an axis.
/// `is_reversed` flips `Start`/`End` relative to `FlexStart`/`FlexEnd` (for `row-reverse`, `column-reverse`, `wrap-reverse`).
pub(crate) fn distribute_content(
    align: Align,
    free_space: f32,
    count: usize,
    start_maps_to_end: bool,
) -> (f32, f32) {
    let resolved = match align {
        Align::Start => if start_maps_to_end { Align::FlexEnd } else { Align::FlexStart },
        Align::End => if start_maps_to_end { Align::FlexStart } else { Align::FlexEnd },
        other => other,
    };
    match resolved {
        Align::FlexEnd => (free_space, 0.0),
        Align::Center => (free_space * 0.5, 0.0),
        Align::SpaceBetween => {
            if count > 1 && free_space > 0.0 {
                (0.0, free_space / (count - 1) as f32)
            } else {
                (0.0, 0.0)
            }
        }
        Align::SpaceAround => {
            if count > 0 && free_space > 0.0 {
                let step = free_space / count as f32;
                (step * 0.5, step)
            } else {
                (free_space * 0.5, 0.0)
            }
        }
        Align::SpaceEvenly => {
            if count > 0 && free_space > 0.0 {
                let step = free_space / (count + 1) as f32;
                (step, step)
            } else {
                (free_space * 0.5, 0.0)
            }
        }
        Align::Normal | Align::Auto | Align::FlexStart | Align::Baseline | Align::Stretch => (0.0, 0.0),
        Align::Start | Align::End => unreachable!(),
    }
}
