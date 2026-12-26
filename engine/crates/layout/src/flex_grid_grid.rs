use crate::flex_grid::grid_place::*;
use crate::flex_grid::*;
use crate::flow::*;
use anvil_types::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum TrackMin {
    Px(f32),
    MinContent,
    MaxContent,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TrackMax {
    Px(f32),
    Fr(f32),
    MinContent,
    MaxContent,
    Auto,
    FitContent(f32),
}

#[derive(Debug, Clone, Copy)]
struct TrackState {
    min_fn: TrackMin,
    max_fn: TrackMax,
    base_size: f32,
    growth_limit: f32,
    planned_increase: f32,
    item_incurred_increase: f32,
    collapsed: bool,
    pos: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizingMode {
    Definite,
    Indefinite,
    MinContent,
    MaxContent,
}

#[derive(Default)]
struct ItemMeasureCache {
    min_w: Option<f32>,
    max_w: Option<f32>,
    last_w_for_h: Option<f32>,
    cached_h: Option<Measured>,
}

struct GridItemInfo {
    placed: PlacedGridItem,
    edges: BoxEdges,
    cache: ItemMeasureCache,
    final_w: f32,
    final_h: f32,
    baseline: Option<f32>,
}

pub(crate) fn layout_grid(
    flow: &mut dyn Flow,
    container: ItemId,
    c_style: &ComputedStyle,
    width: Avail,
    height: Option<f32>,
) -> Size {
    let should_place = matches!(width, Avail::Px(_));
    let avail_w = match width {
        Avail::Px(w) => Some(sanitize_nonneg(w)),
        Avail::MinContent | Avail::MaxContent => None,
    };
    let avail_h = height.map(sanitize_nonneg);

    let col_gap = resolve_nonneg(c_style.column_gap, avail_w).unwrap_or(0.0);
    let row_gap = resolve_nonneg(c_style.row_gap, avail_h).unwrap_or(0.0);

    let placement = place_grid_items(flow, container, c_style, avail_w, avail_h, col_gap, row_gap);

    let num_cols = placement.col_tracks.len();
    let num_rows = placement.row_tracks.len();

    let mut col_occupied = vec![false; num_cols];
    let mut row_occupied = vec![false; num_rows];
    for it in &placement.items {
        col_occupied[it.c0..it.c1].fill(true);
        row_occupied[it.r0..it.r1].fill(true);
    }

    let mut cols: Vec<TrackState> = placement
        .col_tracks
        .iter()
        .enumerate()
        .map(|(i, et)| init_track(et.track, avail_w, et.is_auto_fit && !col_occupied[i]))
        .collect();
    let mut rows: Vec<TrackState> = placement
        .row_tracks
        .iter()
        .enumerate()
        .map(|(i, et)| init_track(et.track, avail_h, et.is_auto_fit && !row_occupied[i]))
        .collect();

    let mut items: Vec<GridItemInfo> = placement
        .items
        .into_iter()
        .map(|placed| {
            let edges = BoxEdges::from_style(&placed.style, avail_w);
            GridItemInfo {
                placed,
                edges,
                cache: ItemMeasureCache::default(),
                final_w: 0.0,
                final_h: 0.0,
                baseline: None,
            }
        })
        .collect();

    // 1. Resolve column track sizes.
    let col_mode = match width {
        Avail::Px(_) => SizingMode::Definite,
        Avail::MinContent => SizingMode::MinContent,
        Avail::MaxContent => SizingMode::MaxContent,
    };
    size_tracks(
        flow,
        &mut cols,
        &mut items,
        true,
        avail_w,
        col_gap,
        col_mode,
        c_style.justify_content,
        &[],
    );

    let col_active_gaps = count_active_gaps(&cols);
    let cols_content_w: f32 =
        cols.iter().map(|t| t.base_size).sum::<f32>() + col_gap * col_active_gaps as f32;
    let container_w = avail_w.unwrap_or(cols_content_w);

    // Position columns before measuring row heights so items spanning columns get exact area widths.
    position_tracks(&mut cols, container_w, col_gap, c_style.justify_content, c_style.rtl);

    // 2. Resolve row track sizes using resolved column area widths.
    let row_mode = if avail_h.is_some() { SizingMode::Definite } else { SizingMode::Indefinite };
    size_tracks(
        flow,
        &mut rows,
        &mut items,
        false,
        avail_h,
        row_gap,
        row_mode,
        c_style.align_content,
        &cols,
    );

    // Account for baseline alignment expanding intrinsic row heights when multiple items share a baseline row.
    if num_rows > 0 && !items.is_empty() {
        let mut bl_ascent = vec![0.0_f32; num_rows];
        let mut bl_descent = vec![0.0_f32; num_rows];
        let mut bl_count = vec![0usize; num_rows];
        for it in &mut items {
            if it.placed.r1 - it.placed.r0 != 1 {
                continue;
            }
            let r = it.placed.r0;
            if rows[r].collapsed || matches!(rows[r].min_fn, TrackMin::Px(_)) && matches!(rows[r].max_fn, TrackMax::Px(_)) {
                continue;
            }
            let s = it.placed.style.clone();
            let eff_a = if s.align_self == Align::Auto { c_style.align_items } else { s.align_self };
            if eff_a != Align::Baseline {
                continue;
            }
            let (_, area_w) = span_bounds(&cols, it.placed.c0, it.placed.c1);
            let edges = BoxEdges::from_style(&s, Some(area_w));
            if edges.mar_t_auto || edges.mar_b_auto {
                continue;
            }
            let pb_h = edges.pb_h();
            let pb_v = edges.pb_v();
            let item_w = resolve_nonneg(s.width, Some(area_w))
                .map(|v| to_border_size(v, pb_h, s.box_sizing))
                .unwrap_or((area_w - edges.mar_h()).max(pb_h));
            let def_h = resolve_nonneg(s.height, avail_h)
                .map(|v| to_border_size(v, pb_v, s.box_sizing));
            let m = measure_item_h_at(flow, it, item_w, def_h);
            let h = def_h.unwrap_or_else(|| sanitize_nonneg(m.size.h).max(pb_v));
            let ascent = edges.mar_t + m.baseline.unwrap_or(h + edges.mar_b);
            let descent = (edges.mar_t + h + edges.mar_b) - ascent;
            bl_ascent[r] = bl_ascent[r].max(ascent);
            bl_descent[r] = bl_descent[r].max(descent);
            bl_count[r] += 1;
        }
        for r in 0..num_rows {
            if bl_count[r] >= 2 && matches!(rows[r].max_fn, TrackMax::Auto | TrackMax::MinContent | TrackMax::MaxContent) {
                let needed = bl_ascent[r] + bl_descent[r];
                rows[r].base_size = rows[r].base_size.max(needed);
            }
        }
    }

    let row_active_gaps = count_active_gaps(&rows);
    let rows_content_h: f32 =
        rows.iter().map(|t| t.base_size).sum::<f32>() + row_gap * row_active_gaps as f32;

    let c_edges = BoxEdges::from_style(c_style, avail_w);
    let c_min_h = resolve_nonneg(c_style.min_height, None)
        .map(|v| to_inner_size(v, c_edges.pb_v(), c_style.box_sizing))
        .unwrap_or(0.0);
    let c_max_h = c_style.max_height
        .and_then(|l| resolve_nonneg(l, None))
        .map(|v| to_inner_size(v, c_edges.pb_v(), c_style.box_sizing))
        .unwrap_or(f32::INFINITY);
    let container_h = avail_h.unwrap_or_else(|| clamp_css(rows_content_h, c_min_h, c_max_h));

    if !should_place {
        return Size { w: container_w, h: container_h };
    }

    position_tracks(&mut rows, container_h, row_gap, c_style.align_content, false);
    flow.record_grid_tracks(container, &|| {
        let axis = |tracks: &[TrackState], explicit: &std::ops::Range<usize>| crate::GridAxis {
            sizes: tracks.iter().map(|t| if t.collapsed { 0.0 } else { sanitize_nonneg(t.base_size) }).collect(),
            implicit_before: explicit.start,
            implicit_after: tracks.len() - explicit.end,
        };
        crate::GridTracks {
            columns: axis(&cols, &placement.explicit_columns),
            rows: axis(&rows, &placement.explicit_rows),
        }
    });

    // 3. Determine each item's final width, height, and baseline within its grid area.
    let mut row_max_ascent = vec![0.0_f32; num_rows];
    let mut row_has_baseline = vec![false; num_rows];

    for it in &mut items {
        let (_, area_w) = span_bounds(&cols, it.placed.c0, it.placed.c1);
        let (_, area_h) = span_bounds(&rows, it.placed.r0, it.placed.r1);
        let s = it.placed.style.clone();
        let edges = BoxEdges::from_style(&s, Some(area_w));
        it.edges = edges;

        let eff_j = if s.justify_self == Align::Auto { c_style.justify_items } else { s.justify_self };
        let eff_a = if s.align_self == Align::Auto { c_style.align_items } else { s.align_self };

        let pb_h = edges.pb_h();
        let pb_v = edges.pb_v();
        let min_w = resolve_nonneg(s.min_width, Some(area_w))
            .map(|v| to_border_size(v, pb_h, s.box_sizing))
            .unwrap_or(pb_h);
        let max_w = s.max_width
            .and_then(|l| resolve_nonneg(l, Some(area_w)))
            .map(|v| to_border_size(v, pb_h, s.box_sizing))
            .unwrap_or(f32::INFINITY);
        let min_h = resolve_nonneg(s.min_height, Some(area_h))
            .map(|v| to_border_size(v, pb_v, s.box_sizing))
            .unwrap_or(pb_v);
        let max_h = s.max_height
            .and_then(|l| resolve_nonneg(l, Some(area_h)))
            .map(|v| to_border_size(v, pb_v, s.box_sizing))
            .unwrap_or(f32::INFINITY);

        let avail_item_w = (area_w - edges.mar_h()).max(0.0);
        let avail_item_h = (area_h - edges.mar_v()).max(0.0);

        let item_w = if let Some(w) = resolve_nonneg(s.width, Some(area_w)) {
            clamp_css(to_border_size(w, pb_h, s.box_sizing), min_w, max_w).max(pb_h)
        } else if matches!(s.width, Length::MinContent) {
            let mw = measure_item_w(flow, it, Avail::MinContent);
            clamp_css(mw.max(pb_h), min_w, max_w).max(pb_h)
        } else if matches!(s.width, Length::MaxContent) {
            let mw = measure_item_w(flow, it, Avail::MaxContent);
            clamp_css(mw.max(pb_h), min_w, max_w).max(pb_h)
        } else if matches!(eff_j, Align::Normal | Align::Stretch)
            && !edges.mar_l_auto
            && !edges.mar_r_auto
            && valid_aspect_ratio(s.aspect_ratio).is_none()
        {
            clamp_css(avail_item_w, min_w, max_w).max(pb_h)
        } else {
            let min_c = measure_item_w(flow, it, Avail::MinContent);
            let max_c = measure_item_w(flow, it, Avail::MaxContent);
            let fit = max_c.min(avail_item_w.max(min_c));
            clamp_css(fit.max(pb_h), min_w, max_w).max(pb_h)
        };

        let needs_baseline = eff_a == Align::Baseline && !edges.mar_t_auto && !edges.mar_b_auto;

        let item_h = if let Some(h) = resolve_nonneg(s.height, Some(area_h)) {
            let bh = clamp_css(to_border_size(h, pb_v, s.box_sizing), min_h, max_h).max(pb_v);
            if needs_baseline {
                let m = measure_item_h_at(flow, it, item_w, Some(bh));
                it.baseline = m.baseline;
            }
            bh
        } else if let Some(ar) = valid_aspect_ratio(s.aspect_ratio) {
            let bh = match s.box_sizing {
                BoxSizing::ContentBox => (item_w - pb_h).max(0.0) / ar + pb_v,
                BoxSizing::BorderBox => item_w / ar,
            };
            let bh = clamp_css(bh, min_h, max_h).max(pb_v);
            if needs_baseline {
                let m = measure_item_h_at(flow, it, item_w, Some(bh));
                it.baseline = m.baseline;
            }
            bh
        } else if matches!(eff_a, Align::Normal | Align::Stretch)
            && !edges.mar_t_auto
            && !edges.mar_b_auto
        {
            clamp_css(avail_item_h, min_h, max_h).max(pb_v)
        } else {
            let m = measure_item_h_at(flow, it, item_w, None);
            it.baseline = m.baseline;
            clamp_css(sanitize_nonneg(m.size.h).max(pb_v), min_h, max_h).max(pb_v)
        };

        it.final_w = item_w;
        it.final_h = item_h;

        if needs_baseline && it.placed.r0 < num_rows {
            let ascent = edges.mar_t + it.baseline.unwrap_or(item_h + edges.mar_b);
            row_max_ascent[it.placed.r0] = row_max_ascent[it.placed.r0].max(ascent);
            row_has_baseline[it.placed.r0] = true;
        }
    }

    // 4. Align and place each item within its grid area.
    for it in &items {
        let (area_x, area_w) = span_bounds(&cols, it.placed.c0, it.placed.c1);
        let (area_y, area_h) = span_bounds(&rows, it.placed.r0, it.placed.r1);
        let s = &it.placed.style;
        let edges = &it.edges;

        let eff_j = if s.justify_self == Align::Auto { c_style.justify_items } else { s.justify_self };
        let eff_a = if s.align_self == Align::Auto { c_style.align_items } else { s.align_self };

        let dx = align_in_area(
            area_w,
            it.final_w,
            edges.mar_l,
            edges.mar_r,
            edges.mar_l_auto,
            edges.mar_r_auto,
            eff_j,
            c_style.rtl,
        );

        let dy = if eff_a == Align::Baseline
            && !edges.mar_t_auto
            && !edges.mar_b_auto
            && it.placed.r0 < num_rows
            && row_has_baseline[it.placed.r0]
        {
            let bl = it.baseline.unwrap_or(it.final_h + edges.mar_b);
            row_max_ascent[it.placed.r0] - bl
        } else {
            align_in_area(
                area_h,
                it.final_h,
                edges.mar_t,
                edges.mar_b,
                edges.mar_t_auto,
                edges.mar_b_auto,
                eff_a,
                false,
            )
        };

        flow.place(it.placed.id, Rect::new(area_x + dx, area_y + dy, it.final_w, it.final_h));
    }

    Size { w: container_w, h: container_h }
}

#[allow(clippy::too_many_arguments)]
fn align_in_area(
    area_size: f32,
    item_size: f32,
    mar_start: f32,
    mar_end: f32,
    mar_start_auto: bool,
    mar_end_auto: bool,
    align: Align,
    rtl: bool,
) -> f32 {
    let free = area_size - item_size - mar_start - mar_end;
    if mar_start_auto || mar_end_auto {
        return match (mar_start_auto, mar_end_auto) {
            (true, true) => if free > 0.0 { free * 0.5 } else { 0.0 },
            (true, false) => free.max(0.0),
            (false, true) => mar_start,
            (false, false) => unreachable!(),
        };
    }
    let eff = if rtl {
        match align {
            Align::Start | Align::FlexStart => Align::End,
            Align::End | Align::FlexEnd => Align::Start,
            other => other,
        }
    } else {
        align
    };
    match eff {
        Align::End | Align::FlexEnd => mar_start + free,
        Align::Center => mar_start + free * 0.5,
        _ => mar_start,
    }
}

fn init_track(t: Track, avail: Option<f32>, collapsed: bool) -> TrackState {
    if collapsed {
        return TrackState {
            min_fn: TrackMin::Px(0.0),
            max_fn: TrackMax::Px(0.0),
            base_size: 0.0,
            growth_limit: 0.0,
            planned_increase: 0.0,
            item_incurred_increase: 0.0,
            collapsed: true,
            pos: 0.0,
        };
    }
    let minimum = |length| match length {
        Length::MinContent => TrackMin::MinContent,
        Length::MaxContent => TrackMin::MaxContent,
        _ => resolve_nonneg(length, avail).map_or(TrackMin::Auto, TrackMin::Px),
    };
    let maximum = |length| match length {
        Length::MinContent => TrackMax::MinContent,
        Length::MaxContent => TrackMax::MaxContent,
        _ => resolve_nonneg(length, avail).map_or(TrackMax::Auto, TrackMax::Px),
    };
    let (min_fn, max_fn) = match t {
        Track::Px(v) => {
            let v = sanitize_nonneg(v);
            (TrackMin::Px(v), TrackMax::Px(v))
        }
        Track::Percent(p) => {
            if let Some(a) = avail {
                let v = sanitize_nonneg(a * sanitize_f32(p) / 100.0);
                (TrackMin::Px(v), TrackMax::Px(v))
            } else {
                (TrackMin::Auto, TrackMax::Auto)
            }
        }
        Track::Fr(f) => (TrackMin::Auto, TrackMax::Fr(sanitize_nonneg(f))),
        Track::Auto => (TrackMin::Auto, TrackMax::Auto),
        Track::MinContent => (TrackMin::MinContent, TrackMax::MinContent),
        Track::MaxContent => (TrackMin::MaxContent, TrackMax::MaxContent),
        Track::MinMaxFr(lo, f) => (TrackMin::Px(sanitize_nonneg(lo)), TrackMax::Fr(sanitize_nonneg(f))),
        Track::MinMaxPx(lo, hi) => {
            let lo = sanitize_nonneg(lo);
            let hi = sanitize_nonneg(hi).max(lo);
            (TrackMin::Px(lo), TrackMax::Px(hi))
        }
        Track::FitContent(lim) => (TrackMin::Auto, TrackMax::FitContent(sanitize_nonneg(lim))),
        Track::FitContentLimit(limit) => (TrackMin::Auto,
            resolve_nonneg(limit, avail).map_or(TrackMax::MaxContent, TrackMax::FitContent)),
        Track::Calc(px, pct) => {
            let len = Length::Calc(px, pct);
            (minimum(len), maximum(len))
        }
        Track::MinMax(lo, hi) => (minimum(lo), maximum(hi)),
        Track::MinMaxFlex(lo, fr) => (minimum(lo), TrackMax::Fr(sanitize_nonneg(fr))),
    };

    let base_size = match min_fn {
        TrackMin::Px(v) => v,
        _ => 0.0,
    };
    let growth_limit = match max_fn {
        TrackMax::Px(v) => v.max(base_size),
        _ => f32::INFINITY,
    };
    TrackState {
        min_fn,
        max_fn,
        base_size,
        growth_limit,
        planned_increase: 0.0,
        item_incurred_increase: 0.0,
        collapsed: false,
        pos: 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn size_tracks(
    flow: &mut dyn Flow,
    tracks: &mut [TrackState],
    items: &mut [GridItemInfo],
    is_col: bool,
    avail: Option<f32>,
    gap: f32,
    mode: SizingMode,
    content_align: Align,
    resolved_cols: &[TrackState],
) {
    if tracks.is_empty() {
        return;
    }

    let has_intrinsic = tracks.iter().any(|t| {
        !t.collapsed
            && (!matches!(t.min_fn, TrackMin::Px(_))
                || matches!(
                    t.max_fn,
                    TrackMax::Auto | TrackMax::MinContent | TrackMax::MaxContent | TrackMax::FitContent(_)
                ))
    });
    let has_flex = tracks.iter().any(|t| !t.collapsed && matches!(t.max_fn, TrackMax::Fr(_)));

    // §12.5 Resolve Intrinsic Track Sizes.
    if has_intrinsic && !items.is_empty() {
        resolve_intrinsic_tracks(flow, tracks, items, is_col, avail, gap, mode, resolved_cols);
    } else {
        for t in tracks.iter_mut() {
            if t.growth_limit.is_infinite() {
                t.growth_limit = t.base_size;
            }
        }
    }

    let active_gaps = count_active_gaps(tracks);
    let total_gutters = gap * active_gaps as f32;

    // §12.6 Maximize Tracks.
    match mode {
        SizingMode::Definite => {
            if let Some(a) = avail {
                let used: f32 = tracks.iter().map(|t| t.base_size).sum::<f32>() + total_gutters;
                let free = a - used;
                if free > 0.0 {
                    distribute_to_growth_limits(tracks, free);
                }
            }
        }
        SizingMode::MaxContent | SizingMode::Indefinite => {
            // Maximize each track up to its finite growth limit (matches Chrome for minmax(50px, 100px) & fit-content).
            for t in tracks.iter_mut() {
                if !t.collapsed && t.growth_limit.is_finite() {
                    t.base_size = t.base_size.max(t.growth_limit);
                }
            }
        }
        SizingMode::MinContent => {
            // Under MinContent, tracks remain at their minimum base sizes.
        }
    }

    // §12.7 Expand Flexible Tracks.
    if has_flex {
        match mode {
            SizingMode::Definite => {
                if let Some(a) = avail {
                    expand_flex_tracks_definite(tracks, a, total_gutters);
                }
            }
            SizingMode::MaxContent | SizingMode::Indefinite => {
                expand_flex_tracks_indefinite(flow, tracks, items, is_col, avail, gap, resolved_cols);
            }
            SizingMode::MinContent => {}
        }
    }

    // §12.8 Stretch `auto` Tracks.
    if mode == SizingMode::Definite && matches!(content_align, Align::Normal | Align::Stretch) {
        if let Some(a) = avail {
            let used: f32 = tracks.iter().map(|t| t.base_size).sum::<f32>() + total_gutters;
            let free = a - used;
            if free > 1e-4 {
                let auto_count = tracks
                    .iter()
                    .filter(|t| !t.collapsed && matches!(t.max_fn, TrackMax::Auto))
                    .count();
                if auto_count > 0 {
                    let add = free / auto_count as f32;
                    for t in tracks.iter_mut() {
                        if !t.collapsed && matches!(t.max_fn, TrackMax::Auto) {
                            t.base_size += add;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ItemContrib {
    start: usize,
    end: usize,
    min_contrib: f32,
    min_content: f32,
    max_content: f32,
}

#[allow(clippy::too_many_arguments)]
fn resolve_intrinsic_tracks(
    flow: &mut dyn Flow,
    tracks: &mut [TrackState],
    items: &mut [GridItemInfo],
    is_col: bool,
    avail: Option<f32>,
    gap: f32,
    mode: SizingMode,
    resolved_cols: &[TrackState],
) {
    let mut non_spanning: Vec<ItemContrib> = Vec::new();
    let mut span_non_flex: Vec<ItemContrib> = Vec::new();
    let mut span_flex: Vec<ItemContrib> = Vec::new();

    for it in items.iter_mut() {
        let (start, end) = if is_col { (it.placed.c0, it.placed.c1) } else { (it.placed.r0, it.placed.r1) };
        if start >= end || end > tracks.len() {
            continue;
        }
        let span = end - start;
        let touches_intrinsic = tracks[start..end].iter().any(|t| {
            !t.collapsed
                && (!matches!(t.min_fn, TrackMin::Px(_))
                    || matches!(
                        t.max_fn,
                        TrackMax::Auto | TrackMax::MinContent | TrackMax::MaxContent | TrackMax::FitContent(_)
                    ))
        });
        if !touches_intrinsic {
            continue;
        }
        let crosses_flex = tracks[start..end]
            .iter()
            .any(|t| !t.collapsed && matches!(t.max_fn, TrackMax::Fr(_)));

        let needs_min_content = matches!(mode, SizingMode::MinContent | SizingMode::MaxContent)
            || tracks[start..end].iter().any(|t| {
                !t.collapsed
                    && (matches!(t.min_fn, TrackMin::MinContent)
                        || matches!(t.max_fn, TrackMax::MinContent)
                        || (span > 1 && matches!(t.max_fn, TrackMax::Auto | TrackMax::MaxContent | TrackMax::FitContent(_))))
            });
        let needs_max_content = tracks[start..end].iter().any(|t| {
            !t.collapsed
                && (matches!(t.min_fn, TrackMin::MaxContent)
                    || matches!(t.max_fn, TrackMax::Auto | TrackMax::MaxContent | TrackMax::FitContent(_)))
        });

        let (min_contrib, min_content, max_content) = compute_item_contributions(
            flow,
            it,
            is_col,
            avail,
            mode,
            resolved_cols,
            &tracks[start..end],
            gap,
            needs_min_content,
            needs_max_content,
        );
        let contrib = ItemContrib { start, end, min_contrib, min_content, max_content };
        if span == 1 {
            non_spanning.push(contrib);
        } else if crosses_flex {
            span_flex.push(contrib);
        } else {
            span_non_flex.push(contrib);
        }
    }

    // §12.5.2 Non-spanning items.
    for ic in &non_spanning {
        let t = &mut tracks[ic.start];
        if t.collapsed {
            continue;
        }
        match t.min_fn {
            TrackMin::Auto => {
                let v = if matches!(mode, SizingMode::MinContent | SizingMode::MaxContent) {
                    ic.min_content
                } else {
                    ic.min_contrib
                };
                t.base_size = t.base_size.max(v);
            }
            TrackMin::MinContent => t.base_size = t.base_size.max(ic.min_content),
            TrackMin::MaxContent => t.base_size = t.base_size.max(ic.max_content),
            TrackMin::Px(_) => {}
        }
        match t.max_fn {
            TrackMax::MinContent => t.growth_limit = finite_max(t.growth_limit, ic.min_content),
            TrackMax::MaxContent | TrackMax::Auto => {
                t.growth_limit = finite_max(t.growth_limit, ic.max_content);
            }
            TrackMax::FitContent(lim) => {
                t.growth_limit = finite_max(t.growth_limit, ic.max_content.min(lim));
            }
            TrackMax::Px(_) | TrackMax::Fr(_) => {}
        }
        if t.growth_limit < t.base_size {
            t.growth_limit = t.base_size;
        }
    }

    // §12.5.3 Spanning items not crossing flexible tracks, grouped by ascending span.
    if !span_non_flex.is_empty() {
        span_non_flex.sort_by_key(|ic| ic.end - ic.start);
        let mut idx = 0;
        while idx < span_non_flex.len() {
            let span = span_non_flex[idx].end - span_non_flex[idx].start;
            let mut end_idx = idx + 1;
            while end_idx < span_non_flex.len() && span_non_flex[end_idx].end - span_non_flex[end_idx].start == span {
                end_idx += 1;
            }
            let group = &span_non_flex[idx..end_idx];

            // 1. Intrinsic minimums -> base_size.
            distribute_span_group(tracks, group, gap, false, |ic| {
                if matches!(mode, SizingMode::MinContent | SizingMode::MaxContent) {
                    ic.min_content
                } else {
                    ic.min_contrib
                }
            }, |t| !t.collapsed && matches!(t.min_fn, TrackMin::Auto | TrackMin::MinContent | TrackMin::MaxContent));

            // 2. Content-based minimums -> base_size.
            distribute_span_group(tracks, group, gap, false, |ic| ic.min_content, |t| {
                !t.collapsed && matches!(t.min_fn, TrackMin::MinContent | TrackMin::MaxContent)
            });

            // 3. Max-content minimums -> base_size.
            distribute_span_group(tracks, group, gap, false, |ic| ic.max_content, |t| {
                !t.collapsed && matches!(t.min_fn, TrackMin::MaxContent)
            });

            // 4. Floor growth_limit by base_size.
            for t in tracks.iter_mut() {
                if t.growth_limit < t.base_size {
                    t.growth_limit = t.base_size;
                }
            }

            // 5. Intrinsic maximums -> growth_limit (min-content contribution).
            distribute_span_group(tracks, group, gap, true, |ic| ic.min_content, |t| {
                !t.collapsed
                    && matches!(
                        t.max_fn,
                        TrackMax::MinContent | TrackMax::MaxContent | TrackMax::Auto | TrackMax::FitContent(_)
                    )
            });

            // 6. Max-content maximums -> growth_limit (max-content contribution).
            distribute_span_group(tracks, group, gap, true, |ic| ic.max_content, |t| {
                !t.collapsed
                    && matches!(
                        t.max_fn,
                        TrackMax::MaxContent | TrackMax::Auto | TrackMax::FitContent(_)
                    )
            });

            idx = end_idx;
        }
    }

    // §12.5.4 Spanning items crossing flexible tracks: distribute min contribution to Fr tracks
    // proportionally to their flex factors (CSS Grid §12.5.4).
    if !span_flex.is_empty() {
        distribute_span_flex_group(tracks, &span_flex, gap, mode);
        for t in tracks.iter_mut() {
            if t.growth_limit < t.base_size {
                t.growth_limit = t.base_size;
            }
        }
    }

    // §12.5.5 Replace remaining infinite growth limits with base_size.
    for t in tracks.iter_mut() {
        if t.growth_limit.is_infinite() {
            t.growth_limit = t.base_size;
        }
    }
}

fn distribute_span_flex_group(
    tracks: &mut [TrackState],
    group: &[ItemContrib],
    gap: f32,
    mode: SizingMode,
) {
    for t in tracks.iter_mut() {
        t.planned_increase = 0.0;
    }
    for ic in group {
        let slice = &mut tracks[ic.start..ic.end];
        let spanned_gaps = count_active_gaps(slice) as f32 * gap;
        let current_sum: f32 = slice.iter().map(|t| t.base_size).sum();
        let target = if matches!(mode, SizingMode::MinContent | SizingMode::MaxContent) {
            ic.min_content
        } else {
            ic.min_contrib
        };
        if target - current_sum - spanned_gaps <= 1e-4 {
            continue;
        }
        let flex_indices: Vec<(usize, f32)> = slice
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match (t.collapsed, t.max_fn) {
                (false, TrackMax::Fr(f)) => Some((i, f)),
                _ => None,
            })
            .collect();
        if flex_indices.is_empty() {
            continue;
        }
        let total_fr: f32 = flex_indices.iter().map(|&(_, f)| f).sum();
        if total_fr <= 0.0 {
            let extra = target - current_sum - spanned_gaps;
            let share = extra / flex_indices.len() as f32;
            for &(i, _) in &flex_indices {
                slice[i].planned_increase = slice[i].planned_increase.max(share);
            }
            continue;
        }
        // Solve exact proportional `fr` targets accounting for existing track base sizes.
        let mut frozen = vec![false; slice.len()];
        let mut px_per_fr = 0.0_f32;
        for _ in 0..=(slice.len() + 2) {
            let mut leftover = target - spanned_gaps;
            let mut fr_sum = 0.0_f32;
            for (i, t) in slice.iter().enumerate() {
                if !t.collapsed && !frozen[i] {
                    if let TrackMax::Fr(f) = t.max_fn {
                        fr_sum += f;
                        continue;
                    }
                }
                leftover -= t.base_size;
            }
            leftover = leftover.max(0.0);
            if fr_sum <= 0.0 {
                px_per_fr = 0.0;
                break;
            }
            let hypo = leftover / fr_sum;
            let mut froze_any = false;
            for &(i, f) in &flex_indices {
                if !frozen[i] && hypo * f < slice[i].base_size - 1e-5 {
                    frozen[i] = true;
                    froze_any = true;
                }
            }
            if !froze_any {
                px_per_fr = hypo;
                break;
            }
        }
        for &(i, f) in &flex_indices {
            if !frozen[i] {
                let inc = (px_per_fr * f - slice[i].base_size).max(0.0);
                slice[i].planned_increase = slice[i].planned_increase.max(inc);
            }
        }
    }
    for t in tracks.iter_mut() {
        t.base_size += t.planned_increase;
    }
}

fn distribute_span_group<F, P>(
    tracks: &mut [TrackState],
    group: &[ItemContrib],
    gap: f32,
    to_growth_limit: bool,
    contrib_fn: F,
    affected_pred: P,
) where
    F: Fn(&ItemContrib) -> f32,
    P: Fn(&TrackState) -> bool,
{
    for t in tracks.iter_mut() {
        t.planned_increase = 0.0;
    }

    for ic in group {
        let slice = &mut tracks[ic.start..ic.end];
        let spanned_gaps = count_active_gaps(slice) as f32 * gap;
        let current_sum: f32 = slice
            .iter()
            .map(|t| {
                if to_growth_limit {
                    if t.growth_limit.is_finite() { t.growth_limit } else { t.base_size }
                } else {
                    t.base_size
                }
            })
            .sum();
        let mut extra = contrib_fn(ic) - current_sum - spanned_gaps;
        if extra <= 1e-4 {
            continue;
        }

        let affected_indices: Vec<usize> = slice
            .iter()
            .enumerate()
            .filter(|(_, t)| affected_pred(t))
            .map(|(i, _)| i)
            .collect();
        if affected_indices.is_empty() {
            continue;
        }

        for &i in &affected_indices {
            slice[i].item_incurred_increase = 0.0;
        }

        // Phase 1: Distribute up to each track's cap (`growth_limit` for base_size, or `fit-content` limit).
        let mut active: Vec<usize> = affected_indices.clone();
        while extra > 1e-4 && !active.is_empty() {
            let share = extra / active.len() as f32;
            let mut next_active = Vec::new();
            let mut distributed = 0.0_f32;
            for &i in &active {
                let t = &mut slice[i];
                let current = if to_growth_limit {
                    if t.growth_limit.is_finite() { t.growth_limit } else { t.base_size }
                } else {
                    t.base_size
                };
                let limit = if to_growth_limit {
                    match t.max_fn {
                        TrackMax::FitContent(lim) => lim,
                        _ => f32::INFINITY,
                    }
                } else {
                    match t.max_fn {
                        TrackMax::FitContent(lim) => t.growth_limit.min(lim),
                        _ => t.growth_limit,
                    }
                };
                let room = (limit - (current + t.item_incurred_increase)).max(0.0);
                if room <= share + 1e-5 {
                    t.item_incurred_increase += room;
                    distributed += room;
                } else {
                    t.item_incurred_increase += share;
                    distributed += share;
                    next_active.push(i);
                }
            }
            extra -= distributed;
            if distributed <= 1e-5 {
                break;
            }
            active = next_active;
        }

        // Phase 2: If extra space still remains, distribute beyond growth limits (respecting fit-content cap on growth_limit).
        if extra > 1e-4 {
            let mut growable: Vec<usize> = affected_indices
                .iter()
                .copied()
                .filter(|&i| {
                    if to_growth_limit {
                        !matches!(slice[i].max_fn, TrackMax::FitContent(_))
                    } else {
                        true
                    }
                })
                .collect();
            if growable.is_empty() && !to_growth_limit {
                growable = affected_indices.clone();
            }
            if !growable.is_empty() {
                let share = extra / growable.len() as f32;
                for &i in &growable {
                    slice[i].item_incurred_increase += share;
                }
            }
        }

        for &i in &affected_indices {
            slice[i].planned_increase = slice[i].planned_increase.max(slice[i].item_incurred_increase);
        }
    }

    for t in tracks.iter_mut() {
        if t.planned_increase > 0.0 {
            if to_growth_limit {
                let base = if t.growth_limit.is_finite() { t.growth_limit } else { t.base_size };
                let next = base + t.planned_increase;
                t.growth_limit = match t.max_fn {
                    TrackMax::FitContent(lim) => next.min(lim).max(t.base_size),
                    _ => next,
                };
            } else {
                t.base_size += t.planned_increase;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_item_contributions(
    flow: &mut dyn Flow,
    it: &mut GridItemInfo,
    is_col: bool,
    _avail: Option<f32>,
    _mode: SizingMode,
    resolved_cols: &[TrackState],
    spanned: &[TrackState],
    gap: f32,
    needs_min_content: bool,
    needs_max_content: bool,
) -> (f32, f32, f32) {
    let s = it.placed.style.clone();
    let edges = it.edges;
    // Per CSS Grid §6.6, an item spanning multiple tracks where at least one is flexible
    // has an automatic minimum size of 0 (explicit `min-width`/`min-height` still applies).
    let spans_multi_flex = spanned.len() > 1
        && spanned.iter().any(|t| !t.collapsed && matches!(t.max_fn, TrackMax::Fr(_)));

    // Upper limit if all spanned tracks have fixed max functions (CSS Grid §12.5.2 limited contribution).
    let fixed_upper = if spanned.iter().all(|t| matches!(t.max_fn, TrackMax::Px(_))) {
        let sum: f32 = spanned
            .iter()
            .map(|t| match t.max_fn {
                TrackMax::Px(v) => v,
                _ => 0.0,
            })
            .sum();
        Some(sum + count_active_gaps(spanned) as f32 * gap)
    } else {
        None
    };

    if is_col {
        let pb = edges.pb_h();
        let mar = edges.mar_h();
        // Percentage sizes resolve against the grid area, which is indefinite during track sizing.
        let min_b = resolve_nonneg(s.min_width, None)
            .map(|v| to_border_size(v, pb, s.box_sizing));
        let max_b = s.max_width
            .and_then(|l| resolve_nonneg(l, None))
            .map(|v| to_border_size(v, pb, s.box_sizing))
            .unwrap_or(f32::INFINITY);

        let def_w = resolve_nonneg(s.width, None).map(|v| to_border_size(v, pb, s.box_sizing));
        let needs_auto_min = min_b.is_none()
            && matches!(s.min_width, Length::Auto)
            && !spans_multi_flex
            && !matches!(s.overflow_x, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);

        let (min_c_b, max_c_b) = if let Some(dw) = def_w {
            let clamped = clamp_css(dw, min_b.unwrap_or(pb), max_b).max(pb);
            (clamped, clamped)
        } else {
            let min_c = if needs_min_content || needs_auto_min || needs_max_content {
                measure_item_w(flow, it, Avail::MinContent).max(pb)
            } else {
                pb
            };
            let max_c = if needs_max_content {
                measure_item_w(flow, it, Avail::MaxContent).max(min_c)
            } else {
                min_c
            };
            (
                clamp_css(min_c, min_b.unwrap_or(pb), max_b).max(pb),
                clamp_css(max_c, min_b.unwrap_or(pb), max_b).max(pb),
            )
        };

        // A definite preferred size contributes its clamped min-content
        // size. The automatic minimum applies to auto or relative sizing.
        let min_contrib_b = if def_w.is_some() {
            min_c_b
        } else if let Some(mb) = min_b {
            mb.max(pb)
        } else if needs_auto_min {
            let auto_min = min_c_b.min(max_b);
            if let Some(lim) = fixed_upper {
                auto_min.min((lim - mar).max(0.0))
            } else {
                auto_min
            }
        } else {
            pb
        };

        (
            (min_contrib_b + mar).max(0.0),
            (min_c_b + mar).max(0.0),
            (max_c_b + mar).max(0.0),
        )
    } else {
        let (_, area_w) = span_bounds(resolved_cols, it.placed.c0, it.placed.c1);
        let pb_h = edges.pb_h();
        let pb_v = edges.pb_v();
        let mar_v = edges.mar_v();

        let item_w = if let Some(w) = resolve_nonneg(s.width, Some(area_w)) {
            let min_w = resolve_nonneg(s.min_width, Some(area_w))
                .map(|v| to_border_size(v, pb_h, s.box_sizing))
                .unwrap_or(pb_h);
            let max_w = s.max_width
                .and_then(|l| resolve_nonneg(l, Some(area_w)))
                .map(|v| to_border_size(v, pb_h, s.box_sizing))
                .unwrap_or(f32::INFINITY);
            clamp_css(to_border_size(w, pb_h, s.box_sizing), min_w, max_w).max(pb_h)
        } else {
            (area_w - edges.mar_h()).max(pb_h)
        };

        let min_b = resolve_nonneg(s.min_height, None)
            .map(|v| to_border_size(v, pb_v, s.box_sizing));
        let max_b = s.max_height
            .and_then(|l| resolve_nonneg(l, None))
            .map(|v| to_border_size(v, pb_v, s.box_sizing))
            .unwrap_or(f32::INFINITY);
        let def_h = resolve_nonneg(s.height, None).map(|v| to_border_size(v, pb_v, s.box_sizing));
        let needs_auto_min = min_b.is_none()
            && matches!(s.min_height, Length::Auto)
            && !spans_multi_flex
            && !matches!(s.overflow_y, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);

        let (min_c_b, max_c_b) = if let Some(dh) = def_h {
            let clamped = clamp_css(dh, min_b.unwrap_or(pb_v), max_b).max(pb_v);
            (clamped, clamped)
        } else if let Some(ar) = valid_aspect_ratio(s.aspect_ratio) {
            let bh = match s.box_sizing {
                BoxSizing::ContentBox => (item_w - pb_h).max(0.0) / ar + pb_v,
                BoxSizing::BorderBox => item_w / ar,
            };
            let clamped = clamp_css(bh, min_b.unwrap_or(pb_v), max_b).max(pb_v);
            (clamped, clamped)
        } else if needs_min_content || needs_max_content || needs_auto_min {
            let m = measure_item_h_at(flow, it, item_w, None);
            let h = clamp_css(sanitize_nonneg(m.size.h).max(pb_v), min_b.unwrap_or(pb_v), max_b).max(pb_v);
            (h, h)
        } else {
            (pb_v, pb_v)
        };

        let min_contrib_b = if def_h.is_some() {
            min_c_b
        } else if let Some(mb) = min_b {
            mb.max(pb_v)
        } else if needs_auto_min {
            min_c_b.min(max_b)
        } else {
            pb_v
        };

        (
            (min_contrib_b + mar_v).max(0.0),
            (min_c_b + mar_v).max(0.0),
            (max_c_b + mar_v).max(0.0),
        )
    }
}

fn measure_item_w(flow: &mut dyn Flow, it: &mut GridItemInfo, mode: Avail) -> f32 {
    match mode {
        Avail::MinContent => {
            if let Some(v) = it.cache.min_w {
                return v;
            }
            let m = flow.measure(it.placed.id, Constraint {
                width: None,
                height: None,
                avail_width: Avail::MinContent,
                avail_height: Avail::MaxContent,
            });
            let v = sanitize_nonneg(m.size.w);
            it.cache.min_w = Some(v);
            v
        }
        Avail::MaxContent => {
            if let Some(v) = it.cache.max_w {
                return v;
            }
            let m = flow.measure(it.placed.id, Constraint {
                width: None,
                height: None,
                avail_width: Avail::MaxContent,
                avail_height: Avail::MaxContent,
            });
            let v = sanitize_nonneg(m.size.w);
            it.cache.max_w = Some(v);
            v
        }
        Avail::Px(w) => w,
    }
}

fn measure_item_h_at(
    flow: &mut dyn Flow,
    it: &mut GridItemInfo,
    width: f32,
    fixed_h: Option<f32>,
) -> Measured {
    if fixed_h.is_none() {
        if let (Some(lw), Some(ch)) = (it.cache.last_w_for_h, it.cache.cached_h) {
            if (lw - width).abs() <= 1e-3 {
                return ch;
            }
        }
    }
    let m = flow.measure(it.placed.id, Constraint {
        width: Some(width),
        height: fixed_h,
        avail_width: Avail::Px(width),
        avail_height: fixed_h.map(Avail::Px).unwrap_or(Avail::MaxContent),
    });
    if fixed_h.is_none() {
        it.cache.last_w_for_h = Some(width);
        it.cache.cached_h = Some(m);
    }
    m
}

fn distribute_to_growth_limits(tracks: &mut [TrackState], mut free: f32) {
    let mut active: Vec<usize> = tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.collapsed && t.growth_limit.is_finite() && t.base_size < t.growth_limit)
        .map(|(i, _)| i)
        .collect();
    while free > 1e-4 && !active.is_empty() {
        let share = free / active.len() as f32;
        let mut next = Vec::new();
        let mut used = 0.0_f32;
        for &i in &active {
            let room = (tracks[i].growth_limit - tracks[i].base_size).max(0.0);
            if room <= share + 1e-5 {
                tracks[i].base_size = tracks[i].growth_limit;
                used += room;
            } else {
                tracks[i].base_size += share;
                used += share;
                next.push(i);
            }
        }
        free -= used;
        if used <= 1e-5 {
            break;
        }
        active = next;
    }
}

/// CSS Grid §12.7.1 Find the Size of an `fr` (definite free space).
fn expand_flex_tracks_definite(tracks: &mut [TrackState], avail: f32, total_gutters: f32) {
    let n = tracks.len();
    let mut is_flex = vec![false; n];
    let mut fr_vals = vec![0.0_f32; n];
    for (i, t) in tracks.iter().enumerate() {
        if !t.collapsed {
            if let TrackMax::Fr(f) = t.max_fn {
                is_flex[i] = true;
                fr_vals[i] = f;
            }
        }
    }

    let mut frozen = vec![false; n];
    let mut px_per_fr = 0.0_f32;

    for _ in 0..=(n + 2) {
        let mut leftover = avail - total_gutters;
        let mut fr_sum = 0.0_f32;
        for i in 0..n {
            if is_flex[i] && !frozen[i] {
                fr_sum += fr_vals[i];
            } else {
                leftover -= tracks[i].base_size;
            }
        }
        leftover = leftover.max(0.0);
        if fr_sum <= 0.0 {
            px_per_fr = 0.0;
            break;
        }
        let hypo = leftover / fr_sum.max(1.0);
        let mut froze_any = false;
        for i in 0..n {
            if is_flex[i] && !frozen[i] && hypo * fr_vals[i] < tracks[i].base_size - 1e-5 {
                frozen[i] = true;
                froze_any = true;
            }
        }
        if !froze_any {
            px_per_fr = hypo;
            break;
        }
    }

    for i in 0..n {
        if is_flex[i] && !frozen[i] {
            let sz = px_per_fr * fr_vals[i];
            if sz > tracks[i].base_size {
                tracks[i].base_size = sz;
            }
        }
    }
}

/// CSS Grid §12.7 Expand Flexible Tracks when container size is indefinite (e.g. `MaxContent` or `height: auto`).
fn expand_flex_tracks_indefinite(
    flow: &mut dyn Flow,
    tracks: &mut [TrackState],
    items: &mut [GridItemInfo],
    is_col: bool,
    avail: Option<f32>,
    gap: f32,
    resolved_cols: &[TrackState],
) {
    let mut flex_fraction = 0.0_f32;

    // 1. From each flexible track's own base size.
    for t in tracks.iter() {
        if !t.collapsed {
            if let TrackMax::Fr(f) = t.max_fn {
                if f > 0.0 {
                    flex_fraction = flex_fraction.max(t.base_size / f);
                }
            }
        }
    }

    // 2. From items crossing flexible tracks (max-content contribution).
    for it in items.iter_mut() {
        let (start, end) = if is_col { (it.placed.c0, it.placed.c1) } else { (it.placed.r0, it.placed.r1) };
        if start >= end || end > tracks.len() {
            continue;
        }
        let mut fr_sum = 0.0_f32;
        let mut non_fr_sum = 0.0_f32;
        for t in &tracks[start..end] {
            if t.collapsed {
                continue;
            }
            if let TrackMax::Fr(f) = t.max_fn {
                fr_sum += f;
            } else {
                non_fr_sum += t.base_size;
            }
        }
        if fr_sum <= 0.0 {
            continue;
        }
        let (_, _, max_c) = compute_item_contributions(
            flow,
            it,
            is_col,
            avail,
            SizingMode::MaxContent,
            resolved_cols,
            &tracks[start..end],
            gap,
            false,
            true,
        );
        let spanned_gaps = count_active_gaps(&tracks[start..end]) as f32 * gap;
        let rem = (max_c - non_fr_sum - spanned_gaps).max(0.0);
        flex_fraction = flex_fraction.max(rem / fr_sum);
    }

    for t in tracks.iter_mut() {
        if !t.collapsed {
            if let TrackMax::Fr(f) = t.max_fn {
                t.base_size = t.base_size.max(flex_fraction * f);
            }
        }
    }
}

fn count_active_gaps(tracks: &[TrackState]) -> usize {
    let active = tracks.iter().filter(|t| !t.collapsed).count();
    active.saturating_sub(1)
}

fn finite_max(current: f32, val: f32) -> f32 {
    if current.is_infinite() { val } else { current.max(val) }
}

fn position_tracks(
    tracks: &mut [TrackState],
    container_size: f32,
    gap: f32,
    align: Align,
    rtl: bool,
) {
    if tracks.is_empty() {
        return;
    }
    let active_count = tracks.iter().filter(|t| !t.collapsed).count();
    let total_gutters = gap * active_count.saturating_sub(1) as f32;
    let total_tracks: f32 = tracks.iter().map(|t| t.base_size).sum();
    let free = container_size - (total_tracks + total_gutters);
    let (init_off, extra_gap) = distribute_content(align, free, active_count, false);

    let mut cursor = init_off;
    let mut seen_active = 0usize;
    for t in tracks.iter_mut() {
        if t.collapsed {
            t.pos = cursor;
            continue;
        }
        if seen_active > 0 {
            cursor += gap + extra_gap;
        }
        t.pos = cursor;
        cursor += t.base_size;
        seen_active += 1;
    }

    if rtl {
        for t in tracks.iter_mut() {
            t.pos = container_size - t.pos - t.base_size;
        }
    }
}

fn span_bounds(tracks: &[TrackState], start: usize, end: usize) -> (f32, f32) {
    if tracks.is_empty() || start >= end || end > tracks.len() {
        return (0.0, 0.0);
    }
    let first = &tracks[start];
    let last = &tracks[end - 1];
    let p0 = first.pos.min(last.pos);
    let p1 = (first.pos + first.base_size).max(last.pos + last.base_size);
    (p0, (p1 - p0).max(0.0))
}
