use crate::flex_grid::*;
use crate::flow::*;
use anvil_types::*;
use std::sync::Arc;

fn basis(style: &ComputedStyle, main: Length) -> Length {
    match style.flex_basis_kind {
        FlexBasisKind::Content => Length::Auto,
        FlexBasisKind::Fit => Length::FitContent,
        FlexBasisKind::Normal if style.flex_basis == Length::Auto => main,
        _ => style.flex_basis,
    }
}

struct FlexItem {
    id: ItemId,
    style: Arc<ComputedStyle>,
    edges: BoxEdges,
    pb_main: f32,
    pb_cross: f32,
    /// Margins mapped to flex flow directions (main_start..main_end, cross_start..cross_end).
    mar_main_start: f32,
    mar_main_end: f32,
    mar_main_start_auto: bool,
    mar_main_end_auto: bool,
    mar_cross_start: f32,
    mar_cross_end: f32,
    mar_cross_start_auto: bool,
    mar_cross_end_auto: bool,
    /// Inner (content-box) main sizes used by CSS Flexbox §9.7.
    flex_base_inner: f32,
    min_main_inner: f32,
    max_main_inner: f32,
    hypo_main_inner: f32,
    used_main_inner: f32,
    /// Border-box cross sizes.
    min_cross_border: f32,
    max_cross_border: f32,
    hypo_cross_border: f32,
    used_cross_border: f32,
    /// Measured baseline relative to item's border-box top (if available).
    baseline: Option<f32>,
    flex_grow: f32,
    flex_shrink: f32,
    eff_align: Align,
    /// Whether the item's cross-axis size property is Auto (eligible for stretching).
    cross_size_is_auto: bool,
}

impl FlexItem {
    #[inline]
    fn used_main_border(&self) -> f32 {
        self.used_main_inner + self.pb_main
    }

    #[inline]
    fn outer_hypo_main(&self) -> f32 {
        self.hypo_main_inner + self.pb_main + self.mar_main_start + self.mar_main_end
    }

    #[inline]
    fn non_auto_mar_main(&self) -> f32 {
        self.mar_main_start + self.mar_main_end
    }

    #[inline]
    fn non_auto_mar_cross(&self) -> f32 {
        self.mar_cross_start + self.mar_cross_end
    }
}

struct FlexLine {
    range: std::ops::Range<usize>,
    cross_size: f32,
    cross_pos: f32,
    max_ascent: f32,
    has_baseline: bool,
}

pub(crate) fn layout_flex(
    flow: &mut dyn Flow,
    container: ItemId,
    c_style: &ComputedStyle,
    width: Avail,
    height: Option<f32>,
) -> Size {
    let is_row = matches!(c_style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
    let is_wrap = matches!(c_style.flex_wrap, FlexWrap::Wrap | FlexWrap::WrapReverse);
    let height = height.map(sanitize_nonneg);

    match width {
        Avail::Px(w) => layout_flex_definite_w(flow, container, c_style, sanitize_nonneg(w), height, true),
        Avail::MinContent | Avail::MaxContent => {
            let intrinsic_w = compute_flex_intrinsic_width(
                flow,
                container,
                c_style,
                is_row,
                is_wrap,
                width,
                height,
            );
            // Compute resulting height at the resolved intrinsic width without calling `place`.
            let sized = layout_flex_definite_w(flow, container, c_style, intrinsic_w, height, false);
            Size { w: intrinsic_w, h: sized.h }
        }
    }
}

fn compute_flex_intrinsic_width(
    flow: &mut dyn Flow,
    container: ItemId,
    c_style: &ComputedStyle,
    is_row: bool,
    is_wrap: bool,
    mode: Avail,
    height: Option<f32>,
) -> f32 {
    let raw_ids = collect_in_flow_items(flow, container);
    if raw_ids.is_empty() {
        return 0.0;
    }
    let mut ordered: Vec<(ItemId, Arc<ComputedStyle>)> = raw_ids
        .into_iter()
        .map(|id| {
            let s = flow.style(id);
            (id, s)
        })
        .collect();
    ordered.sort_by_key(|(_, s)| s.order);

    let col_gap = resolve_nonneg(c_style.column_gap, None).unwrap_or(0.0);
    let row_gap = resolve_nonneg(c_style.row_gap, height).unwrap_or(0.0);

    if is_row {
        let mut total = 0.0_f32;
        let mut max_item = 0.0_f32;
        let mut n = 0usize;
        for (id, s) in &ordered {
            if s.visibility == Visibility::Collapse {
                continue;
            }
            n += 1;
            let edges = BoxEdges::from_style(s, None);
            let pb_h = edges.pb_h();
            let pb_v = edges.pb_v();
            let (min_w_inner, max_w_inner) = resolve_row_intrinsic_bounds(flow, *id, s, pb_h, pb_v, height);
            let used_basis = basis(s, s.width);
            let definite_basis = resolve_nonneg(used_basis, None).map(|v| to_inner_size(v, pb_h, s.box_sizing));
            let flex_grow = sanitize_nonneg(s.flex_grow);
            let flex_shrink = sanitize_nonneg(s.flex_shrink);

            let inner = match mode {
                Avail::MaxContent => {
                    let max_c = measure_width_inner(flow, *id, s, pb_h, pb_v, Avail::MaxContent, height);
                    let base = match definite_basis {
                        Some(b) => {
                            if flex_grow > 0.0 { b.max(max_c) } else { b }
                        }
                        None => match used_basis {
                            Length::MinContent => measure_width_inner(flow, *id, s, pb_h, pb_v, Avail::MinContent, height),
                            _ => max_c,
                        },
                    };
                    clamp_css(base, min_w_inner, max_w_inner)
                }
                Avail::MinContent => {
                    let base = match definite_basis {
                        Some(b) if flex_shrink == 0.0 => clamp_css(b, min_w_inner, max_w_inner),
                        _ => min_w_inner,
                    };
                    base.max(0.0)
                }
                Avail::Px(_) => unreachable!(),
            };
            let outer = (inner + pb_h + edges.mar_h()).max(0.0);
            total += outer;
            max_item = max_item.max(outer);
        }
        if mode == Avail::MinContent && is_wrap {
            max_item
        } else {
            total + col_gap * n.saturating_sub(1) as f32
        }
    } else {
        // Column direction: single-line or indefinite height -> max item width.
        // Multi-line with definite height -> wrap into columns and sum column widths + column_gap.
        let mut col_items: Vec<(f32, f32)> = Vec::with_capacity(ordered.len());
        for (id, s) in &ordered {
            let edges = BoxEdges::from_style(s, None);
            let pb_h = edges.pb_h();
            let pb_v = edges.pb_v();
            let min_w_b = resolve_nonneg(s.min_width, None)
                .map(|v| to_border_size(v, pb_h, s.box_sizing))
                .unwrap_or(pb_h);
            let max_w_b = s.max_width
                .and_then(|l| resolve_nonneg(l, None))
                .map(|v| to_border_size(v, pb_h, s.box_sizing))
                .unwrap_or(f32::INFINITY);
            let item_w_b = if let Some(w) = resolve_nonneg(s.width, None) {
                clamp_css(to_border_size(w, pb_h, s.box_sizing), min_w_b, max_w_b)
            } else {
                let m = flow.measure(*id, Constraint {
                    width: None,
                    height: resolve_nonneg(s.height, height).map(|v| to_border_size(v, pb_v, s.box_sizing)),
                    avail_width: mode,
                    avail_height: height.map(Avail::Px).unwrap_or(Avail::MaxContent),
                });
                clamp_css(sanitize_nonneg(m.size.w).max(pb_h), min_w_b, max_w_b)
            };
            let outer_w = (item_w_b + edges.mar_h()).max(0.0);

            let outer_h = if is_wrap && height.is_some() {
                let used_basis = basis(s, s.height);
                let item_h_b = if let Some(h) = resolve_nonneg(used_basis, height) {
                    to_border_size(h, pb_v, s.box_sizing)
                } else {
                    let m = flow.measure(*id, Constraint {
                        width: Some(item_w_b),
                        height: None,
                        avail_width: Avail::Px(item_w_b),
                        avail_height: height.map(Avail::Px).unwrap_or(Avail::MaxContent),
                    });
                    sanitize_nonneg(m.size.h).max(pb_v)
                };
                let min_h_b = resolve_nonneg(s.min_height, height)
                    .map(|v| to_border_size(v, pb_v, s.box_sizing))
                    .unwrap_or(pb_v);
                let max_h_b = s.max_height
                    .and_then(|l| resolve_nonneg(l, height))
                    .map(|v| to_border_size(v, pb_v, s.box_sizing))
                    .unwrap_or(f32::INFINITY);
                (clamp_css(item_h_b, min_h_b, max_h_b) + edges.mar_v()).max(0.0)
            } else {
                0.0
            };
            col_items.push((outer_w, outer_h));
        }

        if let Some(avail_h) = height.filter(|_| is_wrap) {
            let mut total_w = 0.0_f32;
            let mut line_count = 0usize;
            let mut cur_h = 0.0_f32;
            let mut cur_w = 0.0_f32;
            let mut in_line = 0usize;
            for (ow, oh) in col_items {
                let add_h = if in_line == 0 { oh } else { row_gap + oh };
                if in_line > 0 && cur_h + add_h > avail_h + 1e-4 {
                    total_w += cur_w;
                    line_count += 1;
                    cur_h = oh;
                    cur_w = ow;
                    in_line = 1;
                } else {
                    cur_h += add_h;
                    cur_w = cur_w.max(ow);
                    in_line += 1;
                }
            }
            if in_line > 0 {
                total_w += cur_w;
                line_count += 1;
            }
            total_w + col_gap * line_count.saturating_sub(1) as f32
        } else {
            col_items.into_iter().map(|(ow, _)| ow).fold(0.0_f32, f32::max)
        }
    }
}

fn measure_width_inner(
    flow: &mut dyn Flow,
    id: ItemId,
    s: &ComputedStyle,
    pb_h: f32,
    pb_v: f32,
    avail_w: Avail,
    container_h: Option<f32>,
) -> f32 {
    let def_h = resolve_nonneg(s.height, container_h).map(|v| to_border_size(v, pb_v, s.box_sizing));
    let m = flow.measure(id, Constraint {
        width: None,
        height: def_h,
        avail_width: avail_w,
        avail_height: container_h.map(Avail::Px).unwrap_or(Avail::MaxContent),
    });
    (sanitize_nonneg(m.size.w) - pb_h).max(0.0)
}

fn resolve_row_intrinsic_bounds(
    flow: &mut dyn Flow,
    id: ItemId,
    s: &ComputedStyle,
    pb_h: f32,
    pb_v: f32,
    container_h: Option<f32>,
) -> (f32, f32) {
    let max_w = s.max_width
        .and_then(|l| resolve_nonneg(l, None))
        .map(|v| to_inner_size(v, pb_h, s.box_sizing))
        .unwrap_or(f32::INFINITY);
    let min_w = match s.min_width {
        Length::Auto => {
            if matches!(s.overflow_x, Overflow::Hidden | Overflow::Scroll | Overflow::Auto) {
                0.0
            } else {
                let content = measure_width_inner(flow, id, s, pb_h, pb_v, Avail::MinContent, container_h);
                let specified = resolve_nonneg(s.width, None).map(|v| to_inner_size(v, pb_h, s.box_sizing));
                let auto_min = match specified {
                    Some(sp) => content.min(sp),
                    None => {
                        if let (Some(ar), Some(h)) = (valid_aspect_ratio(s.aspect_ratio), resolve_nonneg(s.height, container_h)) {
                            let transferred = to_inner_size(h, pb_v, s.box_sizing) * ar;
                            content.min(transferred)
                        } else {
                            content
                        }
                    }
                };
                auto_min.min(max_w).max(0.0)
            }
        }
        Length::MinContent => measure_width_inner(flow, id, s, pb_h, pb_v, Avail::MinContent, container_h),
        Length::MaxContent => measure_width_inner(flow, id, s, pb_h, pb_v, Avail::MaxContent, container_h),
        other => resolve_nonneg(other, None)
            .map(|v| to_inner_size(v, pb_h, s.box_sizing))
            .unwrap_or(0.0),
    };
    (min_w, max_w)
}

fn layout_flex_definite_w(
    flow: &mut dyn Flow,
    container: ItemId,
    c_style: &ComputedStyle,
    avail_w: f32,
    height: Option<f32>,
    should_place: bool,
) -> Size {
    let is_row = matches!(c_style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
    let is_dir_reverse = matches!(c_style.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
    let is_wrap = matches!(c_style.flex_wrap, FlexWrap::Wrap | FlexWrap::WrapReverse);
    let is_wrap_reverse = matches!(c_style.flex_wrap, FlexWrap::WrapReverse);
    let rtl = c_style.rtl;

    // Physical reversal along main & cross axes:
    // Row in LTR: left->right; RowReverse in LTR: right->left; RTL flips horizontal.
    let phys_main_reverse = if is_row { is_dir_reverse ^ rtl } else { is_dir_reverse };
    let phys_cross_reverse = if is_row { is_wrap_reverse } else { is_wrap_reverse ^ rtl };
    // Whether CSS Box Alignment `start` maps to flex-end along main / cross axes:
    let main_start_is_flex_end = is_dir_reverse;
    let cross_start_is_flex_end = is_wrap_reverse;

    let container_main: Option<f32> = if is_row { Some(avail_w) } else { height };
    let container_cross: Option<f32> = if is_row { height } else { Some(avail_w) };

    let c_pb_v = BoxEdges::from_style(c_style, Some(avail_w)).pb_v();
    let c_min_h_inner = resolve_nonneg(c_style.min_height, None)
        .map(|v| to_inner_size(v, c_pb_v, c_style.box_sizing))
        .unwrap_or(0.0);
    let c_max_h_inner = c_style.max_height
        .and_then(|l| resolve_nonneg(l, None))
        .map(|v| to_inner_size(v, c_pb_v, c_style.box_sizing))
        .unwrap_or(f32::INFINITY);

    let main_gap = resolve_nonneg(if is_row { c_style.column_gap } else { c_style.row_gap }, container_main).unwrap_or(0.0);
    let cross_gap = resolve_nonneg(if is_row { c_style.row_gap } else { c_style.column_gap }, container_cross).unwrap_or(0.0);

    let raw_ids = collect_in_flow_items(flow, container);
    if raw_ids.is_empty() {
        let out_h = height.unwrap_or_else(|| clamp_css(0.0, c_min_h_inner, c_max_h_inner));
        return Size { w: avail_w, h: out_h };
    }

    // Step 1: Collect items and stably sort by `order`.
    let mut items: Vec<FlexItem> = Vec::with_capacity(raw_ids.len());
    for id in raw_ids {
        let style = flow.style(id);
        let edges = BoxEdges::from_style(&style, Some(avail_w));
        let (pb_main, pb_cross) = if is_row { (edges.pb_h(), edges.pb_v()) } else { (edges.pb_v(), edges.pb_h()) };

        let (mar_main_start, mar_main_end, mar_main_start_auto, mar_main_end_auto) = if is_row {
            if phys_main_reverse {
                (edges.mar_r, edges.mar_l, edges.mar_r_auto, edges.mar_l_auto)
            } else {
                (edges.mar_l, edges.mar_r, edges.mar_l_auto, edges.mar_r_auto)
            }
        } else if phys_main_reverse {
            (edges.mar_b, edges.mar_t, edges.mar_b_auto, edges.mar_t_auto)
        } else {
            (edges.mar_t, edges.mar_b, edges.mar_t_auto, edges.mar_b_auto)
        };

        let (mar_cross_start, mar_cross_end, mar_cross_start_auto, mar_cross_end_auto) = if is_row {
            if phys_cross_reverse {
                (edges.mar_b, edges.mar_t, edges.mar_b_auto, edges.mar_t_auto)
            } else {
                (edges.mar_t, edges.mar_b, edges.mar_t_auto, edges.mar_b_auto)
            }
        } else if phys_cross_reverse {
            (edges.mar_r, edges.mar_l, edges.mar_r_auto, edges.mar_l_auto)
        } else {
            (edges.mar_l, edges.mar_r, edges.mar_l_auto, edges.mar_r_auto)
        };

        let eff_align = if style.align_self == Align::Auto { c_style.align_items } else { style.align_self };
        let cross_prop = if is_row { style.height } else { style.width };
        let cross_size_is_auto = matches!(cross_prop, Length::Auto)
            || (matches!(cross_prop, Length::Percent(_)) && container_cross.is_none());

        // Cross-axis min/max in border-box.
        let (min_cross_prop, max_cross_prop) = if is_row {
            (style.min_height, style.max_height)
        } else {
            (style.min_width, style.max_width)
        };
        let min_cross_border = resolve_nonneg(min_cross_prop, container_cross)
            .map(|v| to_border_size(v, pb_cross, style.box_sizing))
            .unwrap_or(pb_cross);
        let max_cross_border = max_cross_prop
            .and_then(|l| resolve_nonneg(l, container_cross))
            .map(|v| to_border_size(v, pb_cross, style.box_sizing))
            .unwrap_or(f32::INFINITY);

        items.push(FlexItem {
            id,
            flex_grow: sanitize_nonneg(style.flex_grow),
            flex_shrink: sanitize_nonneg(style.flex_shrink),
            style,
            edges,
            pb_main,
            pb_cross,
            mar_main_start,
            mar_main_end,
            mar_main_start_auto,
            mar_main_end_auto,
            mar_cross_start,
            mar_cross_end,
            mar_cross_start_auto,
            mar_cross_end_auto,
            flex_base_inner: 0.0,
            min_main_inner: 0.0,
            max_main_inner: f32::INFINITY,
            hypo_main_inner: 0.0,
            used_main_inner: 0.0,
            min_cross_border,
            max_cross_border,
            hypo_cross_border: pb_cross,
            used_cross_border: pb_cross,
            baseline: None,
            eff_align,
            cross_size_is_auto,
        });
    }
    items.sort_by_key(|it| it.style.order);

    // Step 2: Determine flex base size, min/max main sizes, and hypothetical main size (§9.2).
    for item in &mut items {
        compute_item_main_sizes(flow, item, is_row, is_wrap, container_main, container_cross);
    }

    // Determine effective line-breaking main size (handles column flex with indefinite height + max-height).
    let line_break_main = if let Some(cm) = container_main {
        Some(cm)
    } else if !is_row && c_max_h_inner.is_finite() {
        Some(c_max_h_inner)
    } else {
        None
    };

    // Step 3: Collect items into flex lines (§9.3).
    let mut lines: Vec<FlexLine> = Vec::new();
    if let Some(limit) = line_break_main.filter(|_| is_wrap) {
        let mut start = 0usize;
        let mut line_sum = 0.0_f32;
        for (i, item) in items.iter().enumerate() {
            let outer = item.outer_hypo_main();
            if i > start && line_sum + main_gap + outer > limit + 1e-4 {
                lines.push(FlexLine {
                    range: start..i,
                    cross_size: 0.0,
                    cross_pos: 0.0,
                    max_ascent: 0.0,
                    has_baseline: false,
                });
                start = i;
                line_sum = outer;
            } else {
                if i > start {
                    line_sum += main_gap;
                }
                line_sum += outer;
            }
        }
        lines.push(FlexLine {
            range: start..items.len(),
            cross_size: 0.0,
            cross_pos: 0.0,
            max_ascent: 0.0,
            has_baseline: false,
        });
    } else {
        lines.push(FlexLine {
            range: 0..items.len(),
            cross_size: 0.0,
            cross_pos: 0.0,
            max_ascent: 0.0,
            has_baseline: false,
        });
    }

    // Determine container main size used for resolving flexible lengths.
    let container_resolved_main = if let Some(cm) = container_main {
        cm
    } else {
        let max_line = lines
            .iter()
            .map(|l| {
                let sum: f32 = items[l.range.clone()].iter().map(|it| it.outer_hypo_main()).sum();
                sum + main_gap * l.range.len().saturating_sub(1) as f32
            })
            .fold(0.0_f32, f32::max);
        if !is_row {
            clamp_css(max_line, c_min_h_inner, c_max_h_inner)
        } else {
            max_line
        }
    };

    // Step 4: Resolve flexible lengths per line (§9.7).
    for line in &lines {
        resolve_flexible_lengths(&mut items[line.range.clone()], container_resolved_main, main_gap);
    }

    // Recompute final container main size if indefinite (column with auto height).
    let container_final_main = if let Some(cm) = container_main {
        cm
    } else {
        let max_line = lines
            .iter()
            .map(|l| {
                let sum: f32 = items[l.range.clone()]
                    .iter()
                    .map(|it| it.used_main_border() + it.non_auto_mar_main())
                    .sum();
                sum + main_gap * l.range.len().saturating_sub(1) as f32
            })
            .fold(0.0_f32, f32::max);
        if !is_row {
            clamp_css(max_line, c_min_h_inner, c_max_h_inner)
        } else {
            max_line
        }
    };

    // Step 5: Determine hypothetical cross size of each item (§9.4.7).
    for item in &mut items {
        compute_item_hypo_cross(flow, item, is_row, container_cross);
    }

    // CSS Flexbox §4.4: `visibility: collapse` items contribute their cross-size strut to their
    // line, then collapse to 0 main size and are removed from main-axis resolution & gaps.
    let has_collapsed = items.iter().any(|it| it.style.visibility == Visibility::Collapse);
    let mut line_struts = vec![0.0_f32; lines.len()];
    if has_collapsed {
        for (li, line) in lines.iter().enumerate() {
            let mut strut = 0.0_f32;
            for it in &items[line.range.clone()] {
                if it.style.visibility == Visibility::Collapse {
                    strut = strut.max(it.hypo_cross_border + it.non_auto_mar_cross());
                    if should_place {
                        flow.set_collapsed(it.id, true);
                        flow.place(it.id, Rect::default());
                    }
                }
            }
            line_struts[li] = strut;
        }
        // Re-resolve flexible lengths and hypothetical cross sizes for remaining visible items on each line.
        for line in &lines {
            let mut vis_indices: Vec<usize> = line
                .range
                .clone()
                .filter(|&i| items[i].style.visibility != Visibility::Collapse)
                .collect();
            if !vis_indices.is_empty() {
                resolve_flexible_lengths_indexed(&mut items, &vis_indices, container_resolved_main, main_gap);
                for &idx in &vis_indices {
                    compute_item_hypo_cross(flow, &mut items[idx], is_row, container_cross);
                }
            }
            vis_indices.clear();
        }
    }

    let container_final_main = if has_collapsed && container_main.is_none() {
        let max_line = lines
            .iter()
            .map(|l| {
                let mut sum = 0.0_f32;
                let mut cnt = 0usize;
                for it in &items[l.range.clone()] {
                    if it.style.visibility != Visibility::Collapse {
                        sum += it.used_main_border() + it.non_auto_mar_main();
                        cnt += 1;
                    }
                }
                sum + main_gap * cnt.saturating_sub(1) as f32
            })
            .fold(0.0_f32, f32::max);
        if !is_row {
            clamp_css(max_line, c_min_h_inner, c_max_h_inner)
        } else {
            max_line
        }
    } else {
        container_final_main
    };

    // Step 6: Calculate cross size of each flex line (§9.4.8).
    let is_single_line = !is_wrap;
    for (li, line) in lines.iter_mut().enumerate() {
        if is_single_line {
            if let Some(cc) = container_cross {
                line.cross_size = cc;
                compute_line_baseline(&items[line.range.clone()], is_row, line);
                continue;
            }
        }
        let mut max_ascent = 0.0_f32;
        let mut max_descent = 0.0_f32;
        let mut has_baseline = false;
        let mut max_outer_cross = line_struts[li];
        for it in &items[line.range.clone()] {
            if it.style.visibility == Visibility::Collapse {
                continue;
            }
            if is_row
                && it.eff_align == Align::Baseline
                && !it.edges.mar_t_auto
                && !it.edges.mar_b_auto
            {
                let ascent = it.edges.mar_t
                    + it.baseline.unwrap_or(it.hypo_cross_border + it.edges.mar_b);
                let total = it.edges.mar_t + it.hypo_cross_border + it.edges.mar_b;
                let descent = total - ascent;
                max_ascent = max_ascent.max(ascent);
                max_descent = max_descent.max(descent);
                has_baseline = true;
            } else {
                let outer = it.hypo_cross_border + it.non_auto_mar_cross();
                max_outer_cross = max_outer_cross.max(outer);
            }
        }
        let bl_height = if has_baseline { max_ascent + max_descent } else { 0.0 };
        line.max_ascent = max_ascent;
        line.has_baseline = has_baseline;
        line.cross_size = max_outer_cross.max(bl_height).max(0.0);
        if is_single_line && is_row {
            line.cross_size = clamp_css(line.cross_size, c_min_h_inner, c_max_h_inner);
        }
    }

    // Step 7: Handle `align-content` for multi-line containers (§9.4.9).
    let total_cross_gaps = cross_gap * lines.len().saturating_sub(1) as f32;
    let sum_lines_cross: f32 = lines.iter().map(|l| l.cross_size).sum();
    let container_final_cross = if let Some(cc) = container_cross {
        cc
    } else if is_row {
        clamp_css(sum_lines_cross + total_cross_gaps, c_min_h_inner, c_max_h_inner)
    } else {
        sum_lines_cross + total_cross_gaps
    };

    if is_wrap {
        let free_cross = container_final_cross - (sum_lines_cross + total_cross_gaps);
        let align_c = c_style.align_content;
        if matches!(align_c, Align::Normal | Align::Stretch) && free_cross > 0.0 && !lines.is_empty() {
            let add = free_cross / lines.len() as f32;
            for line in &mut lines {
                line.cross_size += add;
            }
        }
        let sum_after: f32 = lines.iter().map(|l| l.cross_size).sum();
        let rem_cross = container_final_cross - (sum_after + total_cross_gaps);
        let (init_off, extra_gap) =
            distribute_content(align_c, rem_cross, lines.len(), cross_start_is_flex_end);
        let mut cursor = init_off;
        for line in &mut lines {
            line.cross_pos = cursor;
            cursor += line.cross_size + cross_gap + extra_gap;
        }
    } else if let Some(line) = lines.first_mut() {
        line.cross_pos = 0.0;
    }

    // Step 8: Determine used cross size of each item (§9.4.11).
    for line in &lines {
        for it in &mut items[line.range.clone()] {
            let can_stretch = matches!(it.eff_align, Align::Normal | Align::Stretch)
                && it.cross_size_is_auto
                && !it.mar_cross_start_auto
                && !it.mar_cross_end_auto;
            if can_stretch {
                let target = (line.cross_size - it.non_auto_mar_cross()).max(0.0);
                it.used_cross_border = clamp_css(target, it.min_cross_border, it.max_cross_border)
                    .max(it.pb_cross);
            } else {
                it.used_cross_border = it.hypo_cross_border;
            }
        }
    }

    // Step 9 & 10: Main-axis and cross-axis alignment & placement (§9.5, §9.6).
    if should_place {
        for line in &lines {
            let line_items: Vec<&FlexItem> = items[line.range.clone()]
                .iter()
                .filter(|it| it.style.visibility != Visibility::Collapse)
                .collect();
            let n = line_items.len();
            if n == 0 {
                continue;
            }
            let line_gaps = main_gap * n.saturating_sub(1) as f32;
            let used_main: f32 = line_items
                .iter()
                .map(|it| it.used_main_border() + it.non_auto_mar_main())
                .sum();
            let mut free_main = container_final_main - (used_main + line_gaps);
            let auto_count: usize = line_items
                .iter()
                .map(|it| usize::from(it.mar_main_start_auto) + usize::from(it.mar_main_end_auto))
                .sum();
            let auto_mar_val = if free_main > 0.0 && auto_count > 0 {
                let v = free_main / auto_count as f32;
                free_main = 0.0;
                v
            } else {
                0.0
            };

            let (init_main, extra_main) = if auto_count > 0 && auto_mar_val > 0.0 {
                (0.0, 0.0)
            } else {
                distribute_content(c_style.justify_content, free_main, n, main_start_is_flex_end)
            };

            let mut main_cursor = init_main;
            for &it in &line_items {
                let ms = if it.mar_main_start_auto { auto_mar_val } else { it.mar_main_start };
                let me = if it.mar_main_end_auto { auto_mar_val } else { it.mar_main_end };
                let main_pos_from_start = main_cursor + ms;
                let item_main_b = it.used_main_border();
                main_cursor += ms + item_main_b + me + main_gap + extra_main;

                let phys_main = if phys_main_reverse {
                    container_final_main - main_pos_from_start - item_main_b
                } else {
                    main_pos_from_start
                };

                let item_cross_b = it.used_cross_border;
                let phys_cross = compute_item_phys_cross(
                    it,
                    line,
                    is_row,
                    phys_cross_reverse,
                    cross_start_is_flex_end,
                    container_final_cross,
                );

                let rect = if is_row {
                    Rect::new(phys_main, phys_cross, item_main_b, item_cross_b)
                } else {
                    Rect::new(phys_cross, phys_main, item_cross_b, item_main_b)
                };
                flow.place(it.id, rect);
            }
        }
    }

    if is_row {
        Size { w: container_final_main, h: container_final_cross }
    } else {
        Size { w: container_final_cross, h: container_final_main }
    }
}

fn compute_line_baseline(line_items: &[FlexItem], is_row: bool, line: &mut FlexLine) {
    if !is_row {
        return;
    }
    let mut max_ascent = 0.0_f32;
    let mut has_baseline = false;
    for it in line_items {
        if it.eff_align == Align::Baseline && !it.edges.mar_t_auto && !it.edges.mar_b_auto {
            let ascent = it.edges.mar_t
                + it.baseline.unwrap_or(it.hypo_cross_border + it.edges.mar_b);
            max_ascent = max_ascent.max(ascent);
            has_baseline = true;
        }
    }
    line.max_ascent = max_ascent;
    line.has_baseline = has_baseline;
}

fn compute_item_phys_cross(
    it: &FlexItem,
    line: &FlexLine,
    is_row: bool,
    phys_cross_reverse: bool,
    cross_start_is_flex_end: bool,
    container_final_cross: f32,
) -> f32 {
    let item_cross_b = it.used_cross_border;
    let free = line.cross_size - item_cross_b - it.non_auto_mar_cross();

    if it.mar_cross_start_auto || it.mar_cross_end_auto {
        let pos_in_line = match (it.mar_cross_start_auto, it.mar_cross_end_auto) {
            (true, true) => {
                if free > 0.0 { free * 0.5 } else { 0.0 }
            }
            (true, false) => free.max(0.0),
            (false, true) => it.mar_cross_start,
            (false, false) => unreachable!(),
        };
        let from_cross_start = line.cross_pos + pos_in_line;
        return if phys_cross_reverse {
            container_final_cross - from_cross_start - item_cross_b
        } else {
            from_cross_start
        };
    }

    if is_row && it.eff_align == Align::Baseline && line.has_baseline {
        let bl = it.baseline.unwrap_or(item_cross_b + it.edges.mar_b);
        let phys_line_top = if phys_cross_reverse {
            container_final_cross - line.cross_pos - line.cross_size
        } else {
            line.cross_pos
        };
        return phys_line_top + line.max_ascent - bl;
    }

    let resolved = match it.eff_align {
        Align::Start => if cross_start_is_flex_end { Align::FlexEnd } else { Align::FlexStart },
        Align::End => if cross_start_is_flex_end { Align::FlexStart } else { Align::FlexEnd },
        other => other,
    };
    let pos_in_line = match resolved {
        Align::FlexEnd => it.mar_cross_start + free,
        Align::Center => it.mar_cross_start + free * 0.5,
        _ => it.mar_cross_start,
    };
    let from_cross_start = line.cross_pos + pos_in_line;
    if phys_cross_reverse {
        container_final_cross - from_cross_start - item_cross_b
    } else {
        from_cross_start
    }
}

fn compute_item_main_sizes(
    flow: &mut dyn Flow,
    item: &mut FlexItem,
    is_row: bool,
    is_wrap: bool,
    container_main: Option<f32>,
    container_cross: Option<f32>,
) {
    let s = &item.style;
    let (main_prop, cross_prop, min_main_prop, max_main_prop, overflow_main) = if is_row {
        (s.width, s.height, s.min_width, s.max_width, s.overflow_x)
    } else {
        (s.height, s.width, s.min_height, s.max_height, s.overflow_y)
    };
    let used_basis = basis(s, main_prop);

    // Determine item's cross size constraint when measuring content in the main axis.
    let def_cross_border = resolve_nonneg(cross_prop, container_cross).map(|v| {
        clamp_css(
            to_border_size(v, item.pb_cross, s.box_sizing),
            item.min_cross_border,
            item.max_cross_border,
        )
    });
    // In a single-line column flex container, stretched items know their width before height measurement.
    let measure_cross_border = if let Some(dc) = def_cross_border {
        Some(dc)
    } else if !is_row
        && !is_wrap
        && matches!(item.eff_align, Align::Normal | Align::Stretch)
        && item.cross_size_is_auto
        && !item.mar_cross_start_auto
        && !item.mar_cross_end_auto
    {
        container_cross.map(|cc| {
            let target = (cc - item.non_auto_mar_cross()).max(0.0);
            clamp_css(target, item.min_cross_border, item.max_cross_border).max(item.pb_cross)
        })
    } else {
        None
    };

    let item_id = item.id;
    let pb_main = item.pb_main;
    let pb_cross = item.pb_cross;
    let non_auto_mar_main = item.non_auto_mar_main();
    let non_auto_mar_cross = item.non_auto_mar_cross();
    let min_cross_border = item.min_cross_border;
    let max_cross_border = item.max_cross_border;
    let box_sizing = s.box_sizing;

    let measure_main = |flow: &mut dyn Flow, avail_main: Avail| -> f32 {
        let c = if is_row {
            Constraint {
                width: None,
                height: measure_cross_border,
                avail_width: avail_main,
                avail_height: container_cross.map(Avail::Px).unwrap_or(Avail::MaxContent),
            }
        } else {
            let avail_w = if let Some(w) = measure_cross_border {
                Avail::Px(w)
            } else if let Some(cc) = container_cross {
                Avail::Px((cc - non_auto_mar_cross).max(0.0))
            } else {
                Avail::MaxContent
            };
            Constraint {
                width: measure_cross_border,
                height: None,
                avail_width: avail_w,
                avail_height: avail_main,
            }
        };
        let m = flow.measure(item_id, c);
        let border = if is_row { sanitize_nonneg(m.size.w) } else { sanitize_nonneg(m.size.h) };
        (border - pb_main).max(0.0)
    };

    let ar = valid_aspect_ratio(s.aspect_ratio);
    let transferred_from_cross = |cross_border: f32| -> Option<f32> {
        let r = ar?;
        match box_sizing {
            BoxSizing::ContentBox => {
                let inner_c = (cross_border - pb_cross).max(0.0);
                Some(if is_row { inner_c * r } else { inner_c / r })
            }
            BoxSizing::BorderBox => {
                let border_m = if is_row { cross_border * r } else { cross_border / r };
                Some((border_m - pb_main).max(0.0))
            }
        }
    };

    // Flex base size (§9.2.3).
    let flex_base_inner = if let Some(resolved) = resolve_nonneg(used_basis, container_main) {
        if s.flex_basis_kind == FlexBasisKind::Stretch {
            (resolved - pb_main - non_auto_mar_main).max(0.0)
        } else {
            to_inner_size(resolved, pb_main, box_sizing)
        }
    } else {
        match used_basis {
            Length::MinContent => measure_main(flow, Avail::MinContent),
            Length::MaxContent => measure_main(flow, Avail::MaxContent),
            Length::FitContent => {
                let min_c = measure_main(flow, Avail::MinContent);
                let max_c = measure_main(flow, Avail::MaxContent);
                if s.flex_basis_kind == FlexBasisKind::Fit {
                    let limit = resolve_nonneg(s.flex_basis,container_main)
                        .map(|v| to_inner_size(v, pb_main, box_sizing)).unwrap_or(max_c);
                    max_c.min(limit.max(min_c))
                } else if let Some(cm) = container_main {
                    let avail_inner = (cm - pb_main - non_auto_mar_main).max(0.0);
                    max_c.min(avail_inner.max(min_c))
                } else {
                    max_c
                }
            }
            // Auto / Content (or unresolved % with indefinite container_main).
            _ => {
                if let Some(transferred) = def_cross_border.and_then(transferred_from_cross) {
                    transferred
                } else {
                    measure_main(flow, Avail::MaxContent)
                }
            }
        }
    };

    // Max main size.
    let max_main_inner = match max_main_prop {
        None => f32::INFINITY,
        Some(Length::MinContent) => measure_main(flow, Avail::MinContent),
        Some(Length::MaxContent) => measure_main(flow, Avail::MaxContent),
        Some(other) => resolve_nonneg(other, container_main)
            .map(|v| to_inner_size(v, pb_main, box_sizing))
            .unwrap_or(f32::INFINITY),
    };

    // Min main size including Automatic Minimum Size (§4.5).
    let min_main_inner = match min_main_prop {
        Length::Auto => {
            if matches!(overflow_main, Overflow::Hidden | Overflow::Scroll | Overflow::Auto) {
                0.0
            } else {
                let mut content = measure_main(flow, Avail::MinContent);
                if ar.is_some() {
                    let max_from_cross = if max_cross_border.is_finite() {
                        transferred_from_cross(max_cross_border).unwrap_or(f32::INFINITY)
                    } else {
                        f32::INFINITY
                    };
                    let min_from_cross = transferred_from_cross(min_cross_border).unwrap_or(0.0);
                    content = clamp_css(content, min_from_cross, max_from_cross);
                }
                let specified = resolve_nonneg(main_prop, container_main)
                    .map(|v| to_inner_size(v, pb_main, box_sizing));
                let auto_min = if let Some(sp) = specified {
                    content.min(sp)
                } else if let Some(tr) = def_cross_border.and_then(transferred_from_cross) {
                    content.min(tr)
                } else {
                    content
                };
                auto_min.min(max_main_inner).max(0.0)
            }
        }
        Length::MinContent => measure_main(flow, Avail::MinContent),
        Length::MaxContent => measure_main(flow, Avail::MaxContent),
        other => resolve_nonneg(other, container_main)
            .map(|v| to_inner_size(v, pb_main, box_sizing))
            .unwrap_or(0.0),
    };

    item.flex_base_inner = flex_base_inner;
    item.max_main_inner = max_main_inner;
    item.min_main_inner = min_main_inner;
    item.hypo_main_inner = clamp_css(flex_base_inner, min_main_inner, max_main_inner).max(0.0);
    item.used_main_inner = item.hypo_main_inner;
}

/// CSS Flexbox Level 1 §9.7 Resolving Flexible Lengths.
fn resolve_flexible_lengths(line: &mut [FlexItem], avail_main: f32, main_gap: f32) {
    let n = line.len();
    if n == 0 {
        return;
    }
    let total_gaps = main_gap * (n - 1) as f32;
    let sum_hypo: f32 = line.iter().map(|it| it.outer_hypo_main()).sum();
    let growing = (sum_hypo + total_gaps) < avail_main;

    let mut frozen = vec![false; n];
    let mut target = vec![0.0_f32; n];
    let mut violations = vec![0.0_f32; n];

    for i in 0..n {
        let it = &line[i];
        let inflexible = if growing {
            it.flex_grow == 0.0 || it.flex_base_inner > it.hypo_main_inner
        } else {
            it.flex_shrink == 0.0 || it.flex_base_inner < it.hypo_main_inner
        };
        if inflexible {
            frozen[i] = true;
            target[i] = it.hypo_main_inner;
        } else {
            target[i] = it.flex_base_inner;
        }
    }

    let calc_free_space = |frozen: &[bool], target: &[f32], line: &[FlexItem]| -> f32 {
        let used: f32 = (0..n)
            .map(|i| {
                let inner = if frozen[i] { target[i] } else { line[i].flex_base_inner };
                inner + line[i].pb_main + line[i].non_auto_mar_main()
            })
            .sum();
        avail_main - total_gaps - used
    };

    let initial_free_space = calc_free_space(&frozen, &target, line);

    for _ in 0..=(n + 2) {
        if frozen.iter().all(|&f| f) {
            break;
        }
        let mut remaining = calc_free_space(&frozen, &target, line);
        let flex_sum: f32 = (0..n)
            .filter(|&i| !frozen[i])
            .map(|i| if growing { line[i].flex_grow } else { line[i].flex_shrink })
            .sum();
        if flex_sum < 1.0 {
            let scaled = initial_free_space * flex_sum;
            if scaled.abs() < remaining.abs() {
                remaining = scaled;
            }
        }

        if remaining != 0.0 {
            if growing {
                if flex_sum > 0.0 {
                    for i in 0..n {
                        if !frozen[i] {
                            target[i] = line[i].flex_base_inner + remaining * (line[i].flex_grow / flex_sum);
                        }
                    }
                }
            } else {
                let scaled_shrink_sum: f32 = (0..n)
                    .filter(|&i| !frozen[i])
                    .map(|i| line[i].flex_shrink * line[i].flex_base_inner)
                    .sum();
                if scaled_shrink_sum > 0.0 {
                    for i in 0..n {
                        if !frozen[i] {
                            let ratio = (line[i].flex_shrink * line[i].flex_base_inner) / scaled_shrink_sum;
                            target[i] = line[i].flex_base_inner + remaining * ratio;
                        }
                    }
                } else {
                    for i in 0..n {
                        if !frozen[i] {
                            target[i] = line[i].flex_base_inner;
                        }
                    }
                }
            }
        } else {
            for i in 0..n {
                if !frozen[i] {
                    target[i] = line[i].flex_base_inner;
                }
            }
        }

        let mut total_violation = 0.0_f32;
        for i in 0..n {
            if !frozen[i] {
                let unclamped = target[i];
                let clamped = clamp_css(unclamped, line[i].min_main_inner, line[i].max_main_inner).max(0.0);
                let v = clamped - unclamped;
                target[i] = clamped;
                violations[i] = v;
                total_violation += v;
            } else {
                violations[i] = 0.0;
            }
        }

        if total_violation.abs() <= 1e-4 {
            frozen.fill(true);
            break;
        }
        let mut froze_any = false;
        for i in 0..n {
            if !frozen[i]
                && ((total_violation > 0.0 && violations[i] > 0.0)
                    || (total_violation < 0.0 && violations[i] < 0.0))
            {
                frozen[i] = true;
                froze_any = true;
            }
        }
        if !froze_any {
            break;
        }
    }

    for i in 0..n {
        line[i].used_main_inner = target[i].max(0.0);
    }
}

/// Same as `resolve_flexible_lengths`, over a subset of item indices (used after `visibility: collapse`).
fn resolve_flexible_lengths_indexed(items: &mut [FlexItem], indices: &[usize], avail_main: f32, main_gap: f32) {
    let n = indices.len();
    if n == 0 {
        return;
    }
    let total_gaps = main_gap * (n - 1) as f32;
    let sum_hypo: f32 = indices.iter().map(|&idx| items[idx].outer_hypo_main()).sum();
    let growing = (sum_hypo + total_gaps) < avail_main;

    let mut frozen = vec![false; n];
    let mut target = vec![0.0_f32; n];
    let mut violations = vec![0.0_f32; n];

    for (i, &idx) in indices.iter().enumerate() {
        let it = &items[idx];
        let inflexible = if growing {
            it.flex_grow == 0.0 || it.flex_base_inner > it.hypo_main_inner
        } else {
            it.flex_shrink == 0.0 || it.flex_base_inner < it.hypo_main_inner
        };
        if inflexible {
            frozen[i] = true;
            target[i] = it.hypo_main_inner;
        } else {
            target[i] = it.flex_base_inner;
        }
    }

    let calc_free_space = |frozen: &[bool], target: &[f32], items: &[FlexItem]| -> f32 {
        let used: f32 = (0..n)
            .map(|i| {
                let it = &items[indices[i]];
                let inner = if frozen[i] { target[i] } else { it.flex_base_inner };
                inner + it.pb_main + it.non_auto_mar_main()
            })
            .sum();
        avail_main - total_gaps - used
    };

    let initial_free_space = calc_free_space(&frozen, &target, items);

    for _ in 0..=(n + 2) {
        if frozen.iter().all(|&f| f) {
            break;
        }
        let mut remaining = calc_free_space(&frozen, &target, items);
        let flex_sum: f32 = (0..n)
            .filter(|&i| !frozen[i])
            .map(|i| if growing { items[indices[i]].flex_grow } else { items[indices[i]].flex_shrink })
            .sum();
        if flex_sum < 1.0 {
            let scaled = initial_free_space * flex_sum;
            if scaled.abs() < remaining.abs() {
                remaining = scaled;
            }
        }
        if remaining != 0.0 {
            if growing {
                if flex_sum > 0.0 {
                    for i in 0..n {
                        if !frozen[i] {
                            let it = &items[indices[i]];
                            target[i] = it.flex_base_inner + remaining * (it.flex_grow / flex_sum);
                        }
                    }
                }
            } else {
                let scaled_shrink_sum: f32 = (0..n)
                    .filter(|&i| !frozen[i])
                    .map(|i| items[indices[i]].flex_shrink * items[indices[i]].flex_base_inner)
                    .sum();
                if scaled_shrink_sum > 0.0 {
                    for i in 0..n {
                        if !frozen[i] {
                            let it = &items[indices[i]];
                            let ratio = (it.flex_shrink * it.flex_base_inner) / scaled_shrink_sum;
                            target[i] = it.flex_base_inner + remaining * ratio;
                        }
                    }
                } else {
                    for i in 0..n {
                        if !frozen[i] {
                            target[i] = items[indices[i]].flex_base_inner;
                        }
                    }
                }
            }
        } else {
            for i in 0..n {
                if !frozen[i] {
                    target[i] = items[indices[i]].flex_base_inner;
                }
            }
        }
        let mut total_violation = 0.0_f32;
        for i in 0..n {
            if !frozen[i] {
                let it = &items[indices[i]];
                let unclamped = target[i];
                let clamped = clamp_css(unclamped, it.min_main_inner, it.max_main_inner).max(0.0);
                let v = clamped - unclamped;
                target[i] = clamped;
                violations[i] = v;
                total_violation += v;
            } else {
                violations[i] = 0.0;
            }
        }
        if total_violation.abs() <= 1e-4 {
            frozen.fill(true);
            break;
        }
        let mut froze_any = false;
        for i in 0..n {
            if !frozen[i]
                && ((total_violation > 0.0 && violations[i] > 0.0)
                    || (total_violation < 0.0 && violations[i] < 0.0))
            {
                frozen[i] = true;
                froze_any = true;
            }
        }
        if !froze_any {
            break;
        }
    }

    for (i, &idx) in indices.iter().enumerate() {
        items[idx].used_main_inner = target[i].max(0.0);
    }
}

fn compute_item_hypo_cross(
    flow: &mut dyn Flow,
    item: &mut FlexItem,
    is_row: bool,
    container_cross: Option<f32>,
) {
    let s = &item.style;
    let cross_prop = if is_row { s.height } else { s.width };
    let used_main_b = item.used_main_border();
    let needs_baseline = is_row && item.eff_align == Align::Baseline;

    if let Some(resolved) = resolve_nonneg(cross_prop, container_cross) {
        let border = to_border_size(resolved, item.pb_cross, s.box_sizing);
        item.hypo_cross_border = clamp_css(border, item.min_cross_border, item.max_cross_border).max(item.pb_cross);
        if needs_baseline {
            let m = flow.measure(item.id, Constraint {
                width: Some(used_main_b),
                height: Some(item.hypo_cross_border),
                avail_width: Avail::Px(used_main_b),
                avail_height: Avail::Px(item.hypo_cross_border),
            });
            item.baseline = m.baseline;
        }
        return;
    }

    // Aspect ratio transfer when cross size is Auto.
    if matches!(cross_prop, Length::Auto) {
        if let Some(r) = valid_aspect_ratio(s.aspect_ratio) {
            let border = match s.box_sizing {
                BoxSizing::ContentBox => {
                    let inner_c = if is_row { item.used_main_inner / r } else { item.used_main_inner * r };
                    inner_c + item.pb_cross
                }
                BoxSizing::BorderBox => {
                    if is_row { used_main_b / r } else { used_main_b * r }
                }
            };
            item.hypo_cross_border = clamp_css(border, item.min_cross_border, item.max_cross_border).max(item.pb_cross);
            if needs_baseline {
                let m = flow.measure(item.id, Constraint {
                    width: Some(used_main_b),
                    height: Some(item.hypo_cross_border),
                    avail_width: Avail::Px(used_main_b),
                    avail_height: Avail::Px(item.hypo_cross_border),
                });
                item.baseline = m.baseline;
            }
            return;
        }
    }

    let avail_cross = match cross_prop {
        Length::MinContent => Avail::MinContent,
        Length::MaxContent => Avail::MaxContent,
        _ => container_cross.map(Avail::Px).unwrap_or(Avail::MaxContent),
    };
    let c = if is_row {
        Constraint {
            width: Some(used_main_b),
            height: None,
            avail_width: Avail::Px(used_main_b),
            avail_height: avail_cross,
        }
    } else {
        Constraint {
            width: None,
            height: Some(used_main_b),
            avail_width: avail_cross,
            avail_height: Avail::Px(used_main_b),
        }
    };
    let m = flow.measure(item.id, c);
    let raw = if is_row { sanitize_nonneg(m.size.h) } else { sanitize_nonneg(m.size.w) };
    item.hypo_cross_border = clamp_css(raw.max(item.pb_cross), item.min_cross_border, item.max_cross_border).max(item.pb_cross);
    item.baseline = m.baseline;
}
