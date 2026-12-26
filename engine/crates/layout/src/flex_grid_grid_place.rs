use crate::flex_grid::*;
use crate::flow::*;
use anvil_types::*;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) const MAX_GRID_TRACKS: usize = 4_096;
pub(crate) const MAX_GRID_SPAN: usize = 1_000;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ExpandedTrack {
    pub track: Track,
    pub is_auto_fit: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PlacedGridItem {
    pub id: ItemId,
    pub style: Arc<ComputedStyle>,
    pub r0: usize,
    pub r1: usize,
    pub c0: usize,
    pub c1: usize,
}

pub(crate) struct PlacementResult {
    pub items: Vec<PlacedGridItem>,
    pub col_tracks: Vec<ExpandedTrack>,
    pub row_tracks: Vec<ExpandedTrack>,
    pub explicit_columns: std::ops::Range<usize>,
    pub explicit_rows: std::ops::Range<usize>,
}

#[derive(Debug, Clone, Copy)]
enum LineSpec {
    Definite(isize, isize),
    Auto(usize),
}

type LineNameMap = HashMap<String, Vec<isize>>;
type AreaMap = HashMap<String, (isize, isize, isize, isize)>;

pub(crate) fn expand_template(
    template: &[GridTrack],
    avail: Option<f32>,
    min_avail: Option<f32>,
    max_avail: Option<f32>,
    gap: f32,
) -> Vec<ExpandedTrack> {
    let mut out = Vec::new();
    let mut non_auto_count = 0usize;
    let mut non_auto_size = 0.0_f32;

    for gt in template {
        let (GridRepeatCount::Exact(count), pattern) = gt.pattern() else { continue };
        if pattern.is_empty() { continue; }
        let add = (count as usize).saturating_mul(pattern.len()).min(MAX_GRID_TRACKS);
        non_auto_count = non_auto_count.saturating_add(add).min(MAX_GRID_TRACKS);
        let sum: f32 = pattern.iter().map(|t| fixed_track_size(*t, avail)).sum();
        non_auto_size += sum * (add / pattern.len()) as f32;
    }

    for gt in template {
        if out.len() >= MAX_GRID_TRACKS { break; }
        let (count, pattern) = gt.pattern();
        if pattern.is_empty() { continue; }
        let is_auto_fit = count == GridRepeatCount::AutoFit;
        let copies = match count {
            GridRepeatCount::Exact(n) => n as usize,
            _ => compute_auto_repeat_count(pattern, avail, min_avail, max_avail,
                non_auto_count, non_auto_size, gap, MAX_GRID_TRACKS - out.len()),
        };
        for _ in 0..copies {
            for &track in pattern {
                if out.len() == MAX_GRID_TRACKS { return out; }
                out.push(ExpandedTrack { track, is_auto_fit });
            }
        }
    }
    out
}

fn fixed_track_size(t: Track, avail: Option<f32>) -> f32 {
    match t {
        Track::Px(v) => sanitize_nonneg(v),
        Track::Percent(p) => avail.map(|a| sanitize_nonneg(a * sanitize_f32(p) / 100.0)).unwrap_or(0.0),
        Track::Calc(px, pct) => resolve_nonneg(Length::Calc(px, pct), avail).unwrap_or(0.0),
        Track::MinMax(lo, hi) => resolve_nonneg(lo, avail).unwrap_or(0.0)
            .max(resolve_nonneg(hi, avail).unwrap_or(0.0)),
        Track::MinMaxFlex(lo, _) | Track::FitContentLimit(lo) => resolve_nonneg(lo, avail).unwrap_or(0.0),
        Track::MinMaxPx(lo, hi) => sanitize_nonneg(hi).max(sanitize_nonneg(lo)),
        Track::MinMaxFr(lo, _) => sanitize_nonneg(lo),
        Track::FitContent(lim) => sanitize_nonneg(lim),
        Track::Fr(_) | Track::Auto | Track::MinContent | Track::MaxContent => 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_auto_repeat_count(
    pat: &[Track],
    avail: Option<f32>,
    min_avail: Option<f32>,
    max_avail: Option<f32>,
    other_count: usize,
    other_size: f32,
    gap: f32,
    remaining_cap: usize,
) -> usize {
    let k = pat.len();
    if k == 0 || remaining_cap == 0 {
        return 0;
    }
    let max_reps = (remaining_cap / k).max(1);
    let pat_size: f32 = pat.iter().map(|t| fixed_track_size(*t, avail.or(max_avail).or(min_avail))).sum();
    let unit = pat_size + k as f32 * gap;
    let denom = if unit > 1e-4 { unit } else { 1.0 };

    let target = avail.or(max_avail);
    let mut reps = if let Some(space) = target {
        let rem = space - other_size - (other_count as f32 - 1.0) * gap;
        if rem <= 0.0 {
            1
        } else {
            ((rem + 1e-4) / denom).floor().max(1.0) as usize
        }
    } else if let Some(min_space) = min_avail {
        let rem = min_space - other_size - (other_count as f32 - 1.0) * gap;
        if rem <= 0.0 {
            1
        } else {
            ((rem - 1e-4) / denom).ceil().max(1.0) as usize
        }
    } else {
        1
    };

    if let Some(min_space) = min_avail {
        if avail.is_none() && max_avail.is_none() {
            let rem = min_space - other_size - (other_count as f32 - 1.0) * gap;
            if rem > 0.0 {
                reps = reps.max(((rem - 1e-4) / denom).ceil().max(1.0) as usize);
            }
        }
    }
    reps.clamp(1, max_reps)
}

fn parse_named_lines(
    c_style: &ComputedStyle,
    expanded_columns: usize,
    expanded_rows: usize,
) -> (AreaMap, LineNameMap, LineNameMap, usize, usize) {
    let mut areas: AreaMap = HashMap::new();
    let mut row_lines: LineNameMap = HashMap::new();
    let mut col_lines: LineNameMap = HashMap::new();

    let mut area_rows = 0usize;
    let mut area_cols = 0usize;

    // Collect cell coordinates per named area to verify rectangularity.
    let mut area_cells: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (r, row) in c_style.grid_areas.iter().enumerate() {
        if r >= MAX_GRID_TRACKS {
            break;
        }
        area_rows = area_rows.max(r + 1);
        area_cols = area_cols.max(row.len().min(MAX_GRID_TRACKS));
        for (c, cell) in row.iter().enumerate() {
            if c >= MAX_GRID_TRACKS {
                break;
            }
            let name = cell.trim();
            if name.is_empty() || name.bytes().all(|b| b == b'.') {
                continue;
            }
            area_cells.entry(name.to_string()).or_default().push((r, c));
        }
    }

    for (name, cells) in area_cells {
        let mut r0 = usize::MAX;
        let mut r1 = 0usize;
        let mut c0 = usize::MAX;
        let mut c1 = 0usize;
        for &(r, c) in &cells {
            r0 = r0.min(r);
            r1 = r1.max(r + 1);
            c0 = c0.min(c);
            c1 = c1.max(c + 1);
        }
        // Only register valid rectangular areas per CSS Grid §7.3.
        if (r1 - r0).saturating_mul(c1 - c0) == cells.len() {
            let (r0i, r1i, c0i, c1i) = (r0 as isize, r1 as isize, c0 as isize, c1 as isize);
            areas.insert(name.clone(), (r0i, r1i, c0i, c1i));
            row_lines.entry(format!("{name}-start")).or_default().push(r0i);
            row_lines.entry(format!("{name}-end")).or_default().push(r1i);
            col_lines.entry(format!("{name}-start")).or_default().push(c0i);
            col_lines.entry(format!("{name}-end")).or_default().push(c1i);
        }
    }

    for (named, template, expanded, map) in [
        (&c_style.grid_column_lines, &c_style.grid_columns, expanded_columns, &mut col_lines),
        (&c_style.grid_row_lines, &c_style.grid_rows, expanded_rows, &mut row_lines),
    ] {
        for (line, name) in named.iter().filter(|(line, _)| *line > 0 && *line as usize <= MAX_GRID_TRACKS + 1) {
            map.entry(name.clone()).or_default().push(*line as isize - 1);
        }
        GridTrack::visit_repeat_lines(template, expanded, |line, name| {
            map.entry(name.to_owned()).or_default().push(line as isize - 1);
        });
    }

    for v in row_lines.values_mut() {
        v.sort_unstable();
        v.dedup();
    }
    for v in col_lines.values_mut() {
        v.sort_unstable();
        v.dedup();
    }

    (areas, row_lines, col_lines, area_rows, area_cols)
}

fn resolve_line_pair(
    pair: &(GridLine, GridLine),
    explicit_count: usize,
    lines: &LineNameMap,
    areas: &AreaMap,
) -> LineSpec {
    let clamp_coord = |v: isize| -> isize {
        let half = (MAX_GRID_TRACKS / 2) as isize;
        v.clamp(-half, MAX_GRID_TRACKS as isize)
    };
    let resolve_num = |n: i16| -> Option<isize> {
        if n > 0 {
            Some(clamp_coord(n as isize - 1))
        } else if n < 0 {
            Some(clamp_coord(explicit_count as isize + 1 + n as isize))
        } else {
            None
        }
    };
    // CSS Grid §8.3: `<custom-ident>` matches the earliest `<ident>-start` (start side)
    // or `<ident>-end` (end side) line if any exists (explicit or from `grid-template-areas`),
    // otherwise the earliest `<ident>` line, otherwise the first implicit line after the explicit grid.
    let resolve_named = |name: &str, is_end: bool| -> isize {
        let suffix = if is_end { "-end" } else { "-start" };
        let area_line = format!("{name}{suffix}");
        if let Some(v) = lines.get(&area_line).and_then(|v| v.first().copied()) {
            clamp_coord(v)
        } else if let Some(v) = lines.get(name).and_then(|v| v.first().copied()) {
            clamp_coord(v)
        } else {
            clamp_coord(explicit_count as isize + 1)
        }
    };

    // Compatibility for direct `ComputedStyle` callers passing `(Named(area), Auto)`.
    if let (GridLine::Named(s_name), GridLine::Auto) = (&pair.0, &pair.1) {
        if areas.contains_key(s_name.as_str()) {
            let mut s = resolve_named(s_name, false);
            let mut e = resolve_named(s_name, true);
            if s > e {
                std::mem::swap(&mut s, &mut e);
            }
            if s == e {
                e = s + 1;
            }
            if e - s > MAX_GRID_SPAN as isize {
                e = s + MAX_GRID_SPAN as isize;
            }
            return LineSpec::Definite(s, e);
        }
    }

    // Named line numbers count matches from the relevant explicit edge.
    // Once outside the explicit grid every implicit line counts as a match.
    let named_at = |name: &str, anchor: isize, count: usize, forward: bool| {
        let indices = lines.get(name).map(Vec::as_slice).unwrap_or_default();
        let edge = explicit_count as isize;
        let wanted = count.max(1);
        if forward {
            // Only implicit lines on the side being searched count as named.
            // A span starting before the grid skips any leading implicit lines.
            if anchor >= edge { return clamp_coord(anchor + wanted as isize); }
            let available = &indices[indices.partition_point(|&n| n <= anchor)..];
            clamp_coord(available.get(wanted - 1).copied()
                .unwrap_or(edge + wanted as isize - available.len() as isize))
        } else {
            if anchor <= 0 { return clamp_coord(anchor - wanted as isize); }
            let available = indices.partition_point(|&n| n < anchor);
            clamp_coord(if wanted <= available { indices[available - wanted] }
                else { available as isize - wanted as isize })
        }
    };

    enum Side {
        Def(isize),
        Span(usize),
        Auto,
    }

    let side = |line: &GridLine, is_end: bool| match line {
        GridLine::Auto => Side::Auto,
        GridLine::Line(n) => resolve_num(*n).map(Side::Def).unwrap_or(Side::Auto),
        GridLine::Span(s) => Side::Span((*s as usize).clamp(1, MAX_GRID_SPAN)),
        GridLine::Named(name) => Side::Def(resolve_named(name, is_end)),
        GridLine::NamedLine(n, name) => {
            let anchor = if *n > 0 { -1 } else { explicit_count as isize + 1 };
            Side::Def(named_at(name, anchor, n.unsigned_abs() as usize, *n > 0))
        }
        // With no definite opposite edge a named span is a single auto track.
        GridLine::NamedSpan(_, _) => Side::Span(1),
    };

    let mut start_side = side(&pair.0, false);
    let mut end_side = side(&pair.1, true);
    if let (GridLine::NamedSpan(n, name), Side::Def(end)) = (&pair.0, &end_side) {
        start_side = Side::Def(named_at(name, *end, *n as usize, false).max(*end - MAX_GRID_SPAN as isize));
    } else if let (GridLine::NamedSpan(n, name), Side::Def(start)) = (&pair.1, &start_side) {
        end_side = Side::Def(named_at(name, *start, *n as usize, true).min(*start + MAX_GRID_SPAN as isize));
    }

    match (start_side, end_side) {
        (Side::Def(mut s), Side::Def(mut e)) => {
            if s > e {
                std::mem::swap(&mut s, &mut e);
            }
            if s == e {
                e = s + 1;
            }
            if e - s > MAX_GRID_SPAN as isize {
                e = s + MAX_GRID_SPAN as isize;
            }
            LineSpec::Definite(s, e)
        }
        (Side::Def(s), Side::Span(sp)) => LineSpec::Definite(s, clamp_coord(s + sp as isize)),
        (Side::Span(sp), Side::Def(e)) => LineSpec::Definite(clamp_coord(e - sp as isize), e),
        (Side::Def(s), Side::Auto) => LineSpec::Definite(s, clamp_coord(s + 1)),
        (Side::Auto, Side::Def(e)) => LineSpec::Definite(clamp_coord(e - 1), e),
        (Side::Span(sp), _) | (_, Side::Span(sp)) => LineSpec::Auto(sp),
        (Side::Auto, Side::Auto) => LineSpec::Auto(1),
    }
}

/// Sparse interval-based occupancy map indexed by primary track.
/// Keeps memory O(items) and checks/advances in amortized O(1) even for 1,000+ items.
struct Occupancy {
    rows: HashMap<isize, Vec<(isize, isize)>>,
}

impl Occupancy {
    fn new() -> Self {
        Self { rows: HashMap::new() }
    }

    fn is_free(&self, p0: isize, p1: isize, s0: isize, s1: isize) -> bool {
        for p in p0..p1 {
            if let Some(ivs) = self.rows.get(&p) {
                // Binary search for first interval whose end > s0.
                let idx = ivs.partition_point(|&(_, end)| end <= s0);
                if idx < ivs.len() && ivs[idx].0 < s1 {
                    return false;
                }
            }
        }
        true
    }

    /// Finds the smallest `s >= start_s` such that `[s, s + span_s)` is free across all `p in p0..p1`,
    /// bounded by `s + span_s <= limit_s` (if `limit_s` is `Some`).
    fn find_free_sec(
        &self,
        p0: isize,
        p1: isize,
        start_s: isize,
        span_s: isize,
        limit_s: Option<isize>,
    ) -> Option<isize> {
        let mut s = start_s;
        loop {
            if let Some(lim) = limit_s {
                if s + span_s > lim {
                    return None;
                }
            }
            let mut blocked_until: Option<isize> = None;
            for p in p0..p1 {
                if let Some(ivs) = self.rows.get(&p) {
                    let idx = ivs.partition_point(|&(_, end)| end <= s);
                    if idx < ivs.len() && ivs[idx].0 < s + span_s {
                        blocked_until = Some(blocked_until.map_or(ivs[idx].1, |b| b.max(ivs[idx].1)));
                    }
                }
            }
            match blocked_until {
                None => return Some(s),
                Some(next_s) => s = next_s.max(s + 1),
            }
        }
    }

    /// Returns whether row `p` is completely filled across `[sec_start, sec_end)`.
    fn row_is_full(&self, p: isize, sec_start: isize, sec_end: isize) -> bool {
        let Some(ivs) = self.rows.get(&p) else { return false };
        let idx = ivs.partition_point(|&(_, end)| end <= sec_start);
        idx < ivs.len() && ivs[idx].0 <= sec_start && ivs[idx].1 >= sec_end
    }

    fn mark(&mut self, p0: isize, p1: isize, s0: isize, s1: isize) {
        if p0 >= p1 || s0 >= s1 {
            return;
        }
        for p in p0..p1 {
            let ivs = self.rows.entry(p).or_default();
            let pos = ivs.partition_point(|&(start, _)| start < s0);
            ivs.insert(pos, (s0, s1));
            // Coalesce overlapping/adjacent intervals around `pos`.
            let start_merge = pos.saturating_sub(1);
            let mut i = start_merge;
            while i + 1 < ivs.len() {
                if ivs[i].1 >= ivs[i + 1].0 {
                    ivs[i].1 = ivs[i].1.max(ivs[i + 1].1);
                    ivs.remove(i + 1);
                } else if i > pos {
                    break;
                } else {
                    i += 1;
                }
            }
        }
    }
}

pub(crate) fn place_grid_items(
    flow: &dyn Flow,
    container: ItemId,
    c_style: &ComputedStyle,
    avail_w: Option<f32>,
    avail_h: Option<f32>,
    col_gap: f32,
    row_gap: f32,
) -> PlacementResult {
    let c_edges = BoxEdges::from_style(c_style, avail_w);
    let c_min_w = resolve_nonneg(c_style.min_width, None)
        .map(|v| to_inner_size(v, c_edges.pb_h(), c_style.box_sizing));
    let c_max_w = c_style.max_width
        .and_then(|l| resolve_nonneg(l, None))
        .map(|v| to_inner_size(v, c_edges.pb_h(), c_style.box_sizing));
    let c_min_h = resolve_nonneg(c_style.min_height, None)
        .map(|v| to_inner_size(v, c_edges.pb_v(), c_style.box_sizing));
    let c_max_h = c_style.max_height
        .and_then(|l| resolve_nonneg(l, None))
        .map(|v| to_inner_size(v, c_edges.pb_v(), c_style.box_sizing));

    let exp_cols = expand_template(&c_style.grid_columns, avail_w, c_min_w, c_max_w, col_gap);
    let exp_rows = expand_template(&c_style.grid_rows, avail_h, c_min_h, c_max_h, row_gap);
    let (areas, row_lines, col_lines, area_rows, area_cols) =
        parse_named_lines(c_style, exp_cols.len(), exp_rows.len());

    // CSS Grid §7.3 & §7.6: `grid-template-areas` expands the explicit grid, while tracks
    // beyond `grid-template-columns`/`grid-template-rows` are sized by `grid-auto-*`.
    let explicit_cols = exp_cols.len().max(area_cols).min(MAX_GRID_TRACKS);
    let explicit_rows = exp_rows.len().max(area_rows).min(MAX_GRID_TRACKS);

    let raw_ids = collect_in_flow_items(flow, container);
    let mut raw_items: Vec<(ItemId, Arc<ComputedStyle>)> = raw_ids
        .into_iter()
        .map(|id| {
            let s = flow.style(id);
            (id, s)
        })
        .collect();
    raw_items.sort_by_key(|(_, s)| s.order);

    let col_major = c_style.grid_auto_flow_column;
    let dense = c_style.grid_auto_flow_dense;

    struct Pending {
        id: ItemId,
        style: Arc<ComputedStyle>,
        prim: LineSpec,
        sec: LineSpec,
        placed: Option<(isize, isize, isize, isize)>, // (p0, p1, s0, s1)
    }

    let mut pending: Vec<Pending> = raw_items
        .into_iter()
        .map(|(id, style)| {
            let r_spec = resolve_line_pair(&style.grid_row, explicit_rows, &row_lines, &areas);
            let c_spec = resolve_line_pair(&style.grid_column, explicit_cols, &col_lines, &areas);
            let (prim, sec) = if col_major { (c_spec, r_spec) } else { (r_spec, c_spec) };
            Pending { id, style, prim, sec, placed: None }
        })
        .collect();

    let mut occ = Occupancy::new();
    let explicit_prim = if col_major { explicit_cols } else { explicit_rows } as isize;
    let explicit_sec = if col_major { explicit_rows } else { explicit_cols } as isize;

    let mut min_p = 0isize;
    let mut max_p = explicit_prim;
    let mut min_s = 0isize;
    let mut max_s = explicit_sec;

    // Leading implicit tracks from negative definite lines establish the start of the
    // implicit grid before auto-placement begins (CSS Grid §8.5).
    for it in &pending {
        if let LineSpec::Definite(p0, _) = it.prim {
            min_p = min_p.min(p0);
        }
        if let LineSpec::Definite(s0, _) = it.sec {
            min_s = min_s.min(s0);
        }
    }

    // Step 1: Items with definite positions in both axes.
    for it in &mut pending {
        if let (LineSpec::Definite(p0, p1), LineSpec::Definite(s0, s1)) = (it.prim, it.sec) {
            it.placed = Some((p0, p1, s0, s1));
            occ.mark(p0, p1, s0, s1);
            min_p = min_p.min(p0);
            max_p = max_p.max(p1);
            min_s = min_s.min(s0);
            max_s = max_s.max(s1);
        }
    }

    // Step 2: Items locked to a definite primary axis (auto secondary).
    let mut sparse_sec_cursor: HashMap<isize, isize> = HashMap::new();
    for it in &mut pending {
        if it.placed.is_some() {
            continue;
        }
        if let (LineSpec::Definite(p0, p1), LineSpec::Auto(span_s)) = (it.prim, it.sec) {
            let start_s = if dense {
                min_s
            } else {
                sparse_sec_cursor.get(&p0).copied().unwrap_or(min_s)
            };
            let s0 = occ.find_free_sec(p0, p1, start_s, span_s as isize, None).unwrap_or(min_s);
            let s1 = s0 + span_s as isize;
            it.placed = Some((p0, p1, s0, s1));
            occ.mark(p0, p1, s0, s1);
            if !dense {
                sparse_sec_cursor.insert(p0, s1);
            }
            min_p = min_p.min(p0);
            max_p = max_p.max(p1);
            min_s = min_s.min(s0);
            max_s = max_s.max(s1);
        }
    }

    // Step 3: Determine secondary axis bounds `[sec_start, sec_end)` for remaining auto-placed items.
    let sec_start = min_s;
    let mut sec_end = explicit_sec.max(max_s);
    for it in &pending {
        if it.placed.is_some() {
            continue;
        }
        match it.sec {
            LineSpec::Definite(_, s1) => sec_end = sec_end.max(s1),
            LineSpec::Auto(sp) => sec_end = sec_end.max(sec_start + sp as isize),
        }
    }
    let sec_end = sec_end
        .max(sec_start + 1)
        .min(sec_start + MAX_GRID_TRACKS as isize);

    // Step 4: Place remaining items (definite secondary or fully auto).
    let mut cur_p = min_p;
    let mut cur_s = sec_start;
    let mut first_open_p = min_p;
    let max_iter = min_p + MAX_GRID_TRACKS as isize;

    for it in &mut pending {
        if it.placed.is_some() {
            continue;
        }
        match (it.prim, it.sec) {
            (LineSpec::Auto(span_p), LineSpec::Definite(s0, s1)) => {
                let sp = span_p as isize;
                let mut p = if dense {
                    min_p
                } else if s0 < cur_s {
                    cur_p + 1
                } else {
                    cur_p
                };
                while p < max_iter && !occ.is_free(p, p + sp, s0, s1) {
                    p += 1;
                }
                let p1 = p + sp;
                it.placed = Some((p, p1, s0, s1));
                occ.mark(p, p1, s0, s1);
                if !dense {
                    cur_p = p;
                    cur_s = s0;
                }
                min_p = min_p.min(p);
                max_p = max_p.max(p1);
                min_s = min_s.min(s0);
                max_s = max_s.max(s1);
            }
            (LineSpec::Auto(span_p), LineSpec::Auto(span_s)) => {
                let sp = span_p as isize;
                let ss = (span_s as isize).min((sec_end - sec_start).max(1));
                let (mut p, mut s) = if dense {
                    while first_open_p < max_iter && occ.row_is_full(first_open_p, sec_start, sec_end) {
                        first_open_p += 1;
                    }
                    (first_open_p, sec_start)
                } else {
                    (cur_p, cur_s)
                };

                let mut placed_at = (p, p + sp, sec_start, sec_start + ss);
                while p < max_iter {
                    if let Some(found_s) = occ.find_free_sec(p, p + sp, s, ss, Some(sec_end)) {
                        placed_at = (p, p + sp, found_s, found_s + ss);
                        break;
                    }
                    p += 1;
                    s = sec_start;
                }
                let (p0, p1, s0, s1) = placed_at;
                it.placed = Some((p0, p1, s0, s1));
                occ.mark(p0, p1, s0, s1);
                if !dense {
                    cur_p = p0;
                    cur_s = s1;
                }
                min_p = min_p.min(p0);
                max_p = max_p.max(p1);
                min_s = min_s.min(s0);
                max_s = max_s.max(s1);
            }
            _ => {}
        }
    }

    // Step 5: Normalize coordinates to 0-based indices and materialize full track lists.
    let (min_r, max_r, min_c, max_c) = if col_major {
        (min_s, max_s, min_p, max_p)
    } else {
        (min_p, max_p, min_s, max_s)
    };

    let num_rows = ((max_r - min_r).max(0) as usize).min(MAX_GRID_TRACKS);
    let num_cols = ((max_c - min_c).max(0) as usize).min(MAX_GRID_TRACKS);
    let row_origin = (-min_r).max(0) as usize;
    let col_origin = (-min_c).max(0) as usize;

    let auto_cols = if c_style.grid_auto_columns.is_empty() { &[Track::Auto][..] } else { &c_style.grid_auto_columns };
    let auto_rows = if c_style.grid_auto_rows.is_empty() { &[Track::Auto][..] } else { &c_style.grid_auto_rows };

    let col_tracks = build_final_tracks(num_cols, col_origin, &exp_cols, auto_cols);
    let row_tracks = build_final_tracks(num_rows, row_origin, &exp_rows, auto_rows);

    let mut placed_items = Vec::with_capacity(pending.len());
    for it in pending {
        let Some((p0, p1, s0, s1)) = it.placed else { continue };
        let (r0i, r1i, c0i, c1i) = if col_major { (s0, s1, p0, p1) } else { (p0, p1, s0, s1) };
        if num_rows == 0 || num_cols == 0 {
            continue;
        }
        let r0 = ((r0i - min_r).max(0) as usize).min(num_rows - 1);
        let r1 = ((r1i - min_r).max(0) as usize).clamp(r0 + 1, num_rows);
        let c0 = ((c0i - min_c).max(0) as usize).min(num_cols - 1);
        let c1 = ((c1i - min_c).max(0) as usize).clamp(c0 + 1, num_cols);
        placed_items.push(PlacedGridItem {
            id: it.id,
            style: it.style,
            r0,
            r1,
            c0,
            c1,
        });
    }

    PlacementResult {
        items: placed_items,
        col_tracks,
        row_tracks,
        explicit_columns: col_origin.min(num_cols)..(col_origin + explicit_cols).min(num_cols),
        explicit_rows: row_origin.min(num_rows)..(row_origin + explicit_rows).min(num_rows),
    }
}

fn build_final_tracks(
    total: usize,
    explicit_start: usize,
    explicit: &[ExpandedTrack],
    auto_pattern: &[Track],
) -> Vec<ExpandedTrack> {
    let mut out = Vec::with_capacity(total);
    let auto_len = auto_pattern.len().max(1) as isize;
    for i in 0..total {
        if i >= explicit_start && i - explicit_start < explicit.len() {
            out.push(explicit[i - explicit_start]);
        } else {
            let offset = if i < explicit_start {
                i as isize - explicit_start as isize
            } else {
                (i - explicit_start - explicit.len()) as isize
            };
            let idx = offset.rem_euclid(auto_len) as usize;
            out.push(ExpandedTrack { track: auto_pattern[idx], is_auto_fit: false });
        }
    }
    out
}
