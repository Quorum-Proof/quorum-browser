use crate::flex_grid::{
    border_width, clamp_css, collect_in_flow_items, resolve_nonneg, sanitize_nonneg,
    to_border_size, BoxEdges,
};
use crate::flow::*;
use anvil_types::*;
use std::collections::HashSet;
use std::sync::Arc;

pub(crate) const MAX_TABLE_COLS: usize = 1_000;
pub(crate) const MAX_TABLE_COLSPAN: usize = 1_000;
pub(crate) const MAX_TABLE_ROWSPAN: usize = 4_096;
pub(crate) const MAX_TABLE_ROWS: usize = 10_000;

#[derive(Clone)]
pub(crate) struct ColSpec {
    pub style: Arc<ComputedStyle>,
    pub group_style: Option<Arc<ComputedStyle>>,
}

pub(crate) struct TableCell {
    pub id: ItemId,
    pub style: Arc<ComputedStyle>,
    pub r0: usize,
    pub r1: usize,
    pub c0: usize,
    pub c1: usize,
    pub collapsed_bdr: [f32; 4], // top, right, bottom, left (half-widths)
    pub own_bdr_h: f32,
    pub own_bdr_v: f32,
    pub pad_h: f32,
    pub pad_v: f32,
    /// Natural content border-box height (before explicit `height` / `min-height`).
    pub content_h: f32,
    pub measured_h: f32,
    pub baseline: Option<f32>,
}

pub(crate) struct TableRow {
    pub id: Option<ItemId>,
    pub style: Option<Arc<ComputedStyle>>,
    pub collapsed: bool,
}

pub(crate) struct TableRowGroup {
    pub id: Option<ItemId>,
    pub style: Option<Arc<ComputedStyle>>,
    pub row_start: usize,
    pub row_end: usize,
    pub collapsed: bool,
}

pub(crate) struct TableGrid {
    pub top_captions: Vec<ItemId>,
    pub bottom_captions: Vec<ItemId>,
    pub col_specs: Vec<ColSpec>,
    pub col_collapsed: Vec<bool>,
    pub groups: Vec<TableRowGroup>,
    pub rows: Vec<TableRow>,
    pub cells: Vec<TableCell>,
    pub num_cols: usize,
    pub num_rows: usize,
    pub border_collapse: bool,
    pub h_spacing: f32,
    pub v_spacing: f32,
    /// Collapsed border full widths: `v_edges[r * (num_cols + 1) + c]` and `h_edges[r * num_cols + c]`.
    pub v_edges: Vec<f32>,
    pub h_edges: Vec<f32>,
}

fn parse_span_attr(raw: Option<String>, allow_zero: bool, max_val: usize) -> Option<usize> {
    let s = raw?;
    let trimmed = s.trim();
    let v = trimmed.parse::<usize>().ok()?;
    if v == 0 {
        if allow_zero { Some(0) } else { Some(1) }
    } else {
        Some(v.min(max_val))
    }
}

struct RawRow {
    id: Option<ItemId>,
    style: Option<Arc<ComputedStyle>>,
    cell_ids: Vec<ItemId>,
}

struct RawGroup {
    id: Option<ItemId>,
    style: Option<Arc<ComputedStyle>>,
    rows: Vec<RawRow>,
}

fn collect_rows_for_group(flow: &dyn Flow, children: Vec<ItemId>) -> Vec<RawRow> {
    let mut rows = Vec::new();
    let mut anon_cells: Vec<ItemId> = Vec::new();

    for id in children {
        let s = flow.style(id);
        if s.display == Display::TableRow {
            if !anon_cells.is_empty() {
                rows.push(RawRow { id: None, style: None, cell_ids: std::mem::take(&mut anon_cells) });
            }
            let cells = collect_in_flow_items(flow, id);
            rows.push(RawRow { id: Some(id), style: Some(s), cell_ids: cells });
        } else {
            anon_cells.push(id);
        }
    }
    if !anon_cells.is_empty() {
        rows.push(RawRow { id: None, style: None, cell_ids: anon_cells });
    }
    rows
}

pub(crate) fn build_table_grid(flow: &dyn Flow, table: ItemId, table_style: &ComputedStyle) -> TableGrid {
    let mut top_captions = Vec::new();
    let mut bottom_captions = Vec::new();
    let mut col_specs = Vec::new();

    let mut header_group: Option<RawGroup> = None;
    let mut footer_group: Option<RawGroup> = None;
    let mut body_groups: Vec<RawGroup> = Vec::new();
    let mut loose_items: Vec<ItemId> = Vec::new();

    let flush_loose = |flow: &dyn Flow, loose: &mut Vec<ItemId>, bodies: &mut Vec<RawGroup>| {
        if loose.is_empty() {
            return;
        }
        let items = std::mem::take(loose);
        let rows = collect_rows_for_group(flow, items);
        if !rows.is_empty() {
            bodies.push(RawGroup { id: None, style: None, rows });
        }
    };

    for child in collect_in_flow_items(flow, table) {
        let s = flow.style(child);
        match s.display {
            Display::TableCaption => {
                if s.caption_bottom {
                    bottom_captions.push(child);
                } else {
                    top_captions.push(child);
                }
            }
            Display::TableColumnGroup => {
                let col_children = collect_in_flow_items(flow, child);
                let mut found_col = false;
                for col_id in col_children {
                    let cs = flow.style(col_id);
                    if cs.display == Display::TableColumn {
                        found_col = true;
                        let span = parse_span_attr(flow.attr(col_id, "span"), false, MAX_TABLE_COLS).unwrap_or(1);
                        for _ in 0..span {
                            if col_specs.len() >= MAX_TABLE_COLS {
                                break;
                            }
                            col_specs.push(ColSpec { style: cs.clone(), group_style: Some(s.clone()) });
                        }
                    }
                }
                if !found_col {
                    let span = parse_span_attr(flow.attr(child, "span"), false, MAX_TABLE_COLS).unwrap_or(1);
                    for _ in 0..span {
                        if col_specs.len() >= MAX_TABLE_COLS {
                            break;
                        }
                        col_specs.push(ColSpec { style: s.clone(), group_style: Some(s.clone()) });
                    }
                }
            }
            Display::TableColumn => {
                let span = parse_span_attr(flow.attr(child, "span"), false, MAX_TABLE_COLS).unwrap_or(1);
                for _ in 0..span {
                    if col_specs.len() >= MAX_TABLE_COLS {
                        break;
                    }
                    col_specs.push(ColSpec { style: s.clone(), group_style: None });
                }
            }
            Display::TableHeaderGroup => {
                flush_loose(flow, &mut loose_items, &mut body_groups);
                let rg_rows = collect_rows_for_group(flow, collect_in_flow_items(flow, child));
                let rg = RawGroup { id: Some(child), style: Some(s), rows: rg_rows };
                if header_group.is_none() {
                    header_group = Some(rg);
                } else {
                    body_groups.push(rg);
                }
            }
            Display::TableFooterGroup => {
                flush_loose(flow, &mut loose_items, &mut body_groups);
                let rg_rows = collect_rows_for_group(flow, collect_in_flow_items(flow, child));
                let rg = RawGroup { id: Some(child), style: Some(s), rows: rg_rows };
                if footer_group.is_none() {
                    footer_group = Some(rg);
                } else {
                    body_groups.push(rg);
                }
            }
            Display::TableRowGroup => {
                flush_loose(flow, &mut loose_items, &mut body_groups);
                let rg_rows = collect_rows_for_group(flow, collect_in_flow_items(flow, child));
                body_groups.push(RawGroup { id: Some(child), style: Some(s), rows: rg_rows });
            }
            _ => {
                loose_items.push(child);
            }
        }
    }
    flush_loose(flow, &mut loose_items, &mut body_groups);

    // Assemble ordered row groups: thead -> tbody... -> tfoot.
    let mut ordered_groups = Vec::new();
    if let Some(hg) = header_group {
        ordered_groups.push(hg);
    }
    ordered_groups.extend(body_groups);
    if let Some(fg) = footer_group {
        ordered_groups.push(fg);
    }

    let mut groups = Vec::new();
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut num_cols = col_specs.len();

    for raw_g in ordered_groups {
        if rows.len() >= MAX_TABLE_ROWS {
            break;
        }
        let row_start = rows.len();
        let group_row_count = raw_g.rows.len().min(MAX_TABLE_ROWS - row_start);
        let mut occupied: HashSet<(usize, usize)> = HashSet::new();

        let group_collapsed = raw_g
            .style
            .as_ref()
            .is_some_and(|s| s.visibility == Visibility::Collapse);

        for (local_r, raw_r) in raw_g.rows.into_iter().take(group_row_count).enumerate() {
            let global_r = row_start + local_r;
            let row_collapsed = group_collapsed
                || raw_r
                    .style
                    .as_ref()
                    .is_some_and(|s| s.visibility == Visibility::Collapse);
            rows.push(TableRow {
                id: raw_r.id,
                style: raw_r.style,
                collapsed: row_collapsed,
            });

            let mut col = 0usize;
            for cell_id in raw_r.cell_ids {
                while occupied.contains(&(local_r, col)) && col < MAX_TABLE_COLS {
                    col += 1;
                }
                if col >= MAX_TABLE_COLS {
                    break;
                }
                let colspan = parse_span_attr(flow.attr(cell_id, "colspan"), false, MAX_TABLE_COLSPAN)
                    .unwrap_or(1)
                    .min(MAX_TABLE_COLS - col)
                    .max(1);
                let raw_rowspan = parse_span_attr(flow.attr(cell_id, "rowspan"), true, MAX_TABLE_ROWSPAN).unwrap_or(1);
                let rem_rows = group_row_count - local_r;
                let rowspan = if raw_rowspan == 0 {
                    rem_rows
                } else {
                    raw_rowspan.min(rem_rows).max(1)
                };

                for rr in local_r..(local_r + rowspan) {
                    for cc in col..(col + colspan) {
                        occupied.insert((rr, cc));
                    }
                }

                let style = flow.style(cell_id);
                let edges = BoxEdges::from_style(&style, None);
                cells.push(TableCell {
                    id: cell_id,
                    own_bdr_h: edges.bdr_l + edges.bdr_r,
                    own_bdr_v: edges.bdr_t + edges.bdr_b,
                    pad_h: edges.pad_l + edges.pad_r,
                    pad_v: edges.pad_t + edges.pad_b,
                    style,
                    r0: global_r,
                    r1: global_r + rowspan,
                    c0: col,
                    c1: col + colspan,
                    collapsed_bdr: [0.0; 4],
                    content_h: 0.0,
                    measured_h: 0.0,
                    baseline: None,
                });

                col += colspan;
                num_cols = num_cols.max(col);
            }
        }

        let row_end = rows.len();
        groups.push(TableRowGroup {
            id: raw_g.id,
            style: raw_g.style,
            row_start,
            row_end,
            collapsed: group_collapsed,
        });
    }

    let num_rows = rows.len();
    let border_collapse = table_style.border_collapse;
    let h_spacing = if border_collapse { 0.0 } else { sanitize_nonneg(table_style.border_spacing.0) };
    let v_spacing = if border_collapse { 0.0 } else { sanitize_nonneg(table_style.border_spacing.1) };

    let mut col_collapsed = vec![false; num_cols];
    for (c, spec) in col_specs.iter().enumerate().take(num_cols) {
        if spec.style.visibility == Visibility::Collapse
            || spec.group_style.as_ref().is_some_and(|g| g.visibility == Visibility::Collapse)
        {
            col_collapsed[c] = true;
        }
    }

    let mut grid = TableGrid {
        top_captions,
        bottom_captions,
        col_specs,
        col_collapsed,
        groups,
        rows,
        cells,
        num_cols,
        num_rows,
        border_collapse,
        h_spacing,
        v_spacing,
        v_edges: Vec::new(),
        h_edges: Vec::new(),
    };

    if border_collapse && num_rows > 0 && num_cols > 0 {
        resolve_collapsed_borders(&mut grid, table_style);
    }

    grid
}

fn border_style_rank(s: BorderStyle) -> u8 {
    match s {
        BorderStyle::Hidden => 255,
        BorderStyle::Double => 8,
        BorderStyle::Solid => 7,
        BorderStyle::Dashed => 6,
        BorderStyle::Dotted => 5,
        BorderStyle::Ridge => 4,
        BorderStyle::Outset => 3,
        BorderStyle::Groove => 2,
        BorderStyle::Inset => 1,
        BorderStyle::None => 0,
    }
}

/// CSS 2.2 §17.6.2.1 border conflict resolution.
/// `prio`: higher wins on exact tie (Cell=6, Row=5, RowGroup=4, Col=3, ColGroup=2, Table=1).
fn pick_winning_border(a: (Border, u8), b: (Border, u8)) -> (Border, u8) {
    if a.0.style == BorderStyle::Hidden {
        return a;
    }
    if b.0.style == BorderStyle::Hidden {
        return b;
    }
    if a.0.style == BorderStyle::None {
        return b;
    }
    if b.0.style == BorderStyle::None {
        return a;
    }
    let aw = sanitize_nonneg(a.0.width);
    let bw = sanitize_nonneg(b.0.width);
    if (aw - bw).abs() > 1e-4 {
        return if aw > bw { a } else { b };
    }
    let ar = border_style_rank(a.0.style);
    let br = border_style_rank(b.0.style);
    if ar != br {
        return if ar > br { a } else { b };
    }
    if a.1 >= b.1 { a } else { b }
}

fn resolve_collapsed_borders(grid: &mut TableGrid, table_style: &ComputedStyle) {
    let nr = grid.num_rows;
    let nc = grid.num_cols;
    // Cap collapsed border matrix allocation defensively.
    if nr.saturating_mul(nc) > 250_000 {
        return;
    }
    let none = (Border::default(), 0u8);
    let mut v_win = vec![none; nr * (nc + 1)];
    let mut h_win = vec![none; (nr + 1) * nc];

    // Table outer edges (prio 1).
    for r in 0..nr {
        v_win[r * (nc + 1)] = pick_winning_border(v_win[r * (nc + 1)], (table_style.border.left, 1));
        v_win[r * (nc + 1) + nc] = pick_winning_border(v_win[r * (nc + 1) + nc], (table_style.border.right, 1));
    }
    for c in 0..nc {
        h_win[c] = pick_winning_border(h_win[c], (table_style.border.top, 1));
        h_win[nr * nc + c] = pick_winning_border(h_win[nr * nc + c], (table_style.border.bottom, 1));
    }

    // Column & colgroup edges (prio 2..3).
    for (c, spec) in grid.col_specs.iter().enumerate().take(nc) {
        if let Some(ref cgs) = spec.group_style {
            for r in 0..nr {
                v_win[r * (nc + 1) + c] = pick_winning_border(v_win[r * (nc + 1) + c], (cgs.border.left, 2));
                v_win[r * (nc + 1) + c + 1] = pick_winning_border(v_win[r * (nc + 1) + c + 1], (cgs.border.right, 2));
            }
            h_win[c] = pick_winning_border(h_win[c], (cgs.border.top, 2));
            h_win[nr * nc + c] = pick_winning_border(h_win[nr * nc + c], (cgs.border.bottom, 2));
        }
        for r in 0..nr {
            v_win[r * (nc + 1) + c] = pick_winning_border(v_win[r * (nc + 1) + c], (spec.style.border.left, 3));
            v_win[r * (nc + 1) + c + 1] = pick_winning_border(v_win[r * (nc + 1) + c + 1], (spec.style.border.right, 3));
        }
        h_win[c] = pick_winning_border(h_win[c], (spec.style.border.top, 3));
        h_win[nr * nc + c] = pick_winning_border(h_win[nr * nc + c], (spec.style.border.bottom, 3));
    }

    // Row group edges (prio 4).
    for g in &grid.groups {
        if let Some(ref gs) = g.style {
            if g.row_start < g.row_end {
                for c in 0..nc {
                    h_win[g.row_start * nc + c] = pick_winning_border(h_win[g.row_start * nc + c], (gs.border.top, 4));
                    h_win[g.row_end * nc + c] = pick_winning_border(h_win[g.row_end * nc + c], (gs.border.bottom, 4));
                }
                for r in g.row_start..g.row_end {
                    v_win[r * (nc + 1)] = pick_winning_border(v_win[r * (nc + 1)], (gs.border.left, 4));
                    v_win[r * (nc + 1) + nc] = pick_winning_border(v_win[r * (nc + 1) + nc], (gs.border.right, 4));
                }
            }
        }
    }

    // Row edges (prio 5).
    for (r, row) in grid.rows.iter().enumerate() {
        if let Some(ref rs) = row.style {
            for c in 0..nc {
                h_win[r * nc + c] = pick_winning_border(h_win[r * nc + c], (rs.border.top, 5));
                h_win[(r + 1) * nc + c] = pick_winning_border(h_win[(r + 1) * nc + c], (rs.border.bottom, 5));
            }
            v_win[r * (nc + 1)] = pick_winning_border(v_win[r * (nc + 1)], (rs.border.left, 5));
            v_win[r * (nc + 1) + nc] = pick_winning_border(v_win[r * (nc + 1) + nc], (rs.border.right, 5));
        }
    }

    // Cell edges (prio 6).
    for cell in &grid.cells {
        for r in cell.r0..cell.r1 {
            let li = r * (nc + 1) + cell.c0;
            let ri = r * (nc + 1) + cell.c1;
            v_win[li] = pick_winning_border(v_win[li], (cell.style.border.left, 6));
            v_win[ri] = pick_winning_border(v_win[ri], (cell.style.border.right, 6));
        }
        for c in cell.c0..cell.c1 {
            let ti = cell.r0 * nc + c;
            let bi = cell.r1 * nc + c;
            h_win[ti] = pick_winning_border(h_win[ti], (cell.style.border.top, 6));
            h_win[bi] = pick_winning_border(h_win[bi], (cell.style.border.bottom, 6));
        }
    }

    grid.v_edges = v_win.iter().map(|(b, _)| border_width(*b)).collect();
    grid.h_edges = h_win.iter().map(|(b, _)| border_width(*b)).collect();

    for cell in &mut grid.cells {
        let mut t_max = 0.0_f32;
        let mut b_max = 0.0_f32;
        for c in cell.c0..cell.c1 {
            t_max = t_max.max(grid.h_edges[cell.r0 * nc + c]);
            b_max = b_max.max(grid.h_edges[cell.r1 * nc + c]);
        }
        let mut l_max = 0.0_f32;
        let mut r_max = 0.0_f32;
        for r in cell.r0..cell.r1 {
            l_max = l_max.max(grid.v_edges[r * (nc + 1) + cell.c0]);
            r_max = r_max.max(grid.v_edges[r * (nc + 1) + cell.c1]);
        }
        cell.collapsed_bdr = [t_max * 0.5, r_max * 0.5, b_max * 0.5, l_max * 0.5];
    }
}

pub(crate) fn cell_effective_bdr_h(cell: &TableCell, border_collapse: bool) -> f32 {
    if border_collapse { cell.collapsed_bdr[1] + cell.collapsed_bdr[3] } else { cell.own_bdr_h }
}

pub(crate) fn cell_effective_bdr_v(cell: &TableCell, border_collapse: bool) -> f32 {
    if border_collapse { cell.collapsed_bdr[0] + cell.collapsed_bdr[2] } else { cell.own_bdr_v }
}

/// Converts a cell's measured border-box width to the effective table grid width
/// (swapping own borders for half collapsed borders in border-collapse mode).
fn adjust_cell_w(measured_border_w: f32, cell: &TableCell, border_collapse: bool) -> f32 {
    if border_collapse {
        let eff_b = cell_effective_bdr_h(cell, true);
        (measured_border_w - cell.own_bdr_h + eff_b).max(cell.pad_h + eff_b)
    } else {
        measured_border_w.max(cell.pad_h + cell.own_bdr_h)
    }
}

pub(crate) fn adjust_cell_h(measured_border_h: f32, cell: &TableCell, border_collapse: bool) -> f32 {
    if border_collapse {
        let eff_b = cell_effective_bdr_v(cell, true);
        (measured_border_h - cell.own_bdr_v + eff_b).max(cell.pad_v + eff_b)
    } else {
        measured_border_h.max(cell.pad_v + cell.own_bdr_v)
    }
}

pub(crate) struct ColSizingInfo {
    pub min_w: Vec<f32>,
    pub max_w: Vec<f32>,
    pub pct: Vec<f32>,
    pub is_fixed: Vec<bool>,
    pub grid_min_w: f32,
    pub grid_max_w: f32,
}

/// Measures all cells and computes per-column min/max/percent constraints for automatic table layout.
pub(crate) fn measure_auto_columns(flow: &mut dyn Flow, grid: &TableGrid) -> ColSizingInfo {
    let nc = grid.num_cols;
    let mut min_w = vec![0.0_f32; nc];
    let mut max_w = vec![0.0_f32; nc];
    let mut pct = vec![0.0_f32; nc];
    let mut is_fixed = vec![false; nc];

    if nc == 0 {
        return ColSizingInfo {
            min_w, max_w, pct, is_fixed, grid_min_w: 0.0, grid_max_w: 0.0,
        };
    }

    // 1. Incorporate `<col>` / `<colgroup>` explicit widths.
    for (c, spec) in grid.col_specs.iter().enumerate().take(nc) {
        match spec.style.width {
            Length::Px(p) => {
                let v = sanitize_nonneg(p);
                max_w[c] = max_w[c].max(v);
                is_fixed[c] = true;
            }
            Length::Percent(p) => {
                let p = sanitize_nonneg(p).min(100.0);
                pct[c] = pct[c].max(p);
            }
            _ => {}
        }
    }

    // Measure every cell's min-content and max-content widths.
    struct CellWidths {
        c0: usize,
        c1: usize,
        min_w: f32,
        max_w: f32,
        pct: Option<f32>,
        fixed_px: bool,
    }

    let mut single_cells = Vec::new();
    let mut span_cells = Vec::new();

    for cell in &grid.cells {
        let s = &cell.style;
        let eff_pb_h = cell.pad_h + cell_effective_bdr_h(cell, grid.border_collapse);
        let m_min = flow.measure(cell.id, Constraint {
            width: None,
            height: None,
            avail_width: Avail::MinContent,
            avail_height: Avail::MaxContent,
        });
        let m_max = flow.measure(cell.id, Constraint {
            width: None,
            height: None,
            avail_width: Avail::MaxContent,
            avail_height: Avail::MaxContent,
        });
        let content_min = adjust_cell_w(sanitize_nonneg(m_min.size.w), cell, grid.border_collapse);
        let content_max = adjust_cell_w(sanitize_nonneg(m_max.size.w), cell, grid.border_collapse).max(content_min);

        let min_style = resolve_nonneg(s.min_width, None)
            .map(|v| to_border_size(v, eff_pb_h, s.box_sizing))
            .unwrap_or(0.0);
        let max_style = s.max_width
            .and_then(|l| resolve_nonneg(l, None))
            .map(|v| to_border_size(v, eff_pb_h, s.box_sizing))
            .unwrap_or(f32::INFINITY);

        let mut c_min = content_min.max(min_style);
        let mut c_max = clamp_css(content_max, c_min, max_style).max(c_min);
        let mut c_pct = None;
        let mut fixed_px = false;

        match s.width {
            Length::Px(p) => {
                let target = clamp_css(
                    to_border_size(sanitize_nonneg(p), eff_pb_h, s.box_sizing),
                    min_style,
                    max_style,
                );
                c_min = c_min.max(0.0);
                c_max = target.max(c_min);
                fixed_px = true;
            }
            Length::Percent(p) => {
                c_pct = Some(sanitize_nonneg(p).min(100.0));
            }
            Length::Calc(p, 0.0) => {
                let target = clamp_css(
                    to_border_size(sanitize_nonneg(p), eff_pb_h, s.box_sizing),
                    min_style,
                    max_style,
                );
                c_max = target.max(c_min);
                fixed_px = true;
            }
            _ => {}
        }

        let cw = CellWidths {
            c0: cell.c0,
            c1: cell.c1,
            min_w: c_min,
            max_w: c_max,
            pct: c_pct,
            fixed_px,
        };
        if cell.c1 - cell.c0 == 1 {
            single_cells.push(cw);
        } else {
            span_cells.push(cw);
        }
    }

    // 2. Single-column cells.
    for cw in single_cells {
        let c = cw.c0;
        min_w[c] = min_w[c].max(cw.min_w);
        max_w[c] = max_w[c].max(cw.max_w).max(min_w[c]);
        if let Some(p) = cw.pct {
            pct[c] = pct[c].max(p);
        }
        if cw.fixed_px {
            is_fixed[c] = true;
        }
    }

    // 3. Spanning cells sorted by ascending colspan.
    span_cells.sort_by_key(|cw| cw.c1 - cw.c0);
    for cw in span_cells {
        let span = cw.c1 - cw.c0;
        let span_gap = grid.h_spacing * (span - 1) as f32;
        let need_min = (cw.min_w - span_gap).max(0.0);
        let need_max = (cw.max_w - span_gap).max(0.0);

        let cur_min: f32 = min_w[cw.c0..cw.c1].iter().sum();
        if need_min > cur_min + 1e-4 {
            let mut deficit = need_min - cur_min;
            // First grow columns toward their max_w.
            let room_sum: f32 = (cw.c0..cw.c1).map(|c| (max_w[c] - min_w[c]).max(0.0)).sum();
            if room_sum > 1e-4 {
                let take = deficit.min(room_sum);
                for c in cw.c0..cw.c1 {
                    let room = (max_w[c] - min_w[c]).max(0.0);
                    min_w[c] += take * (room / room_sum);
                }
                deficit -= take;
            }
            if deficit > 1e-4 {
                let max_sum: f32 = max_w[cw.c0..cw.c1].iter().sum();
                let min_sum: f32 = min_w[cw.c0..cw.c1].iter().sum();
                if max_sum > 1e-4 {
                    for c in cw.c0..cw.c1 {
                        min_w[c] += deficit * (max_w[c] / max_sum);
                    }
                } else if min_sum > 1e-4 {
                    for m in &mut min_w[cw.c0..cw.c1] {
                        *m += deficit * (*m / min_sum);
                    }
                } else {
                    let add = deficit / span as f32;
                    for m in &mut min_w[cw.c0..cw.c1] {
                        *m += add;
                    }
                }
            }
        }

        for c in cw.c0..cw.c1 {
            max_w[c] = max_w[c].max(min_w[c]);
        }

        let cur_max: f32 = max_w[cw.c0..cw.c1].iter().sum();
        if need_max > cur_max + 1e-4 {
            let deficit = need_max - cur_max;
            let auto_cols: Vec<usize> = (cw.c0..cw.c1)
                .filter(|&c| !is_fixed[c] && pct[c] == 0.0)
                .collect();
            let targets: Vec<usize> = if !auto_cols.is_empty() {
                auto_cols
            } else {
                (cw.c0..cw.c1).collect()
            };
            let w_sum: f32 = targets.iter().map(|&c| max_w[c]).sum();
            if w_sum > 1e-4 {
                for c in targets {
                    max_w[c] += deficit * (max_w[c] / w_sum);
                }
            } else {
                let add = deficit / targets.len() as f32;
                for c in targets {
                    max_w[c] += add;
                }
            }
        }

        if let Some(p) = cw.pct {
            let existing_pct: f32 = pct[cw.c0..cw.c1].iter().sum();
            if p > existing_pct {
                let non_pct: Vec<usize> = (cw.c0..cw.c1).filter(|&c| pct[c] == 0.0).collect();
                if !non_pct.is_empty() {
                    let share = (p - existing_pct) / non_pct.len() as f32;
                    for c in non_pct {
                        pct[c] = share;
                    }
                }
            }
        }
    }

    // Normalize percentage sum to <= 100%.
    let mut pct_used = 0.0_f32;
    for p in &mut pct {
        if *p > 0.0 {
            let allowed = (100.0 - pct_used).max(0.0);
            *p = (*p).min(allowed);
            pct_used += *p;
        }
    }

    let total_h_spacing = grid.h_spacing * (nc + 1) as f32;
    let sum_min: f32 = min_w.iter().sum();
    let sum_max: f32 = max_w.iter().sum();
    let grid_min_w = sum_min + total_h_spacing;

    // Intrinsic preferred width accounts for percentage columns (CSS Tables 3 §4.2).
    let mut pref_cols = sum_max;
    if pct_used > 0.0 {
        for c in 0..nc {
            if pct[c] > 0.01 && max_w[c] > 0.0 {
                let implied = (max_w[c] / (pct[c] / 100.0)).min(1.0e6);
                pref_cols = pref_cols.max(implied);
            }
        }
        let non_pct_max: f32 = (0..nc).filter(|&c| pct[c] == 0.0).map(|c| max_w[c]).sum();
        let rem_pct = 100.0 - pct_used;
        if non_pct_max > 0.0 && rem_pct > 0.01 {
            let implied = (non_pct_max / (rem_pct / 100.0)).min(1.0e6);
            pref_cols = pref_cols.max(implied);
        }
    }
    let grid_max_w = pref_cols.max(sum_min) + total_h_spacing;

    ColSizingInfo {
        min_w,
        max_w,
        pct,
        is_fixed,
        grid_min_w,
        grid_max_w,
    }
}

/// Distributes `target_cols_w` across columns for automatic table layout (CSS Tables 3 §4.4).
pub(crate) fn distribute_auto_columns(info: &ColSizingInfo, target_cols_w: f32) -> Vec<f32> {
    let nc = info.min_w.len();
    if nc == 0 {
        return Vec::new();
    }
    let mut w = info.min_w.clone();
    let sum_min: f32 = w.iter().sum();
    let mut extra = target_cols_w - sum_min;
    if extra <= 1e-4 {
        return w;
    }

    // Step 1: Grow percentage columns toward their target `(pct / 100) * target_cols_w`.
    let pct_demands: Vec<f32> = (0..nc)
        .map(|c| {
            if info.pct[c] > 0.0 {
                ((info.pct[c] / 100.0) * target_cols_w - w[c]).max(0.0)
            } else {
                0.0
            }
        })
        .collect();
    let total_pct_demand: f32 = pct_demands.iter().sum();
    if total_pct_demand > 1e-4 {
        let take = extra.min(total_pct_demand);
        let ratio = take / total_pct_demand;
        for (c, col_w) in w.iter_mut().enumerate().take(nc) {
            *col_w += pct_demands[c] * ratio;
        }
        extra -= take;
    }
    if extra <= 1e-4 {
        return w;
    }

    // Step 2: Grow non-percentage columns up to their `max_w` (fixed-width columns first, then auto).
    for want_fixed in [true, false] {
        if extra <= 1e-4 {
            break;
        }
        let room_sum: f32 = (0..nc)
            .filter(|&c| info.pct[c] == 0.0 && info.is_fixed[c] == want_fixed)
            .map(|c| (info.max_w[c] - w[c]).max(0.0))
            .sum();
        if room_sum > 1e-4 {
            let take = extra.min(room_sum);
            let ratio = take / room_sum;
            for (c, col_w) in w.iter_mut().enumerate().take(nc) {
                if info.pct[c] == 0.0 && info.is_fixed[c] == want_fixed {
                    *col_w += (info.max_w[c] - *col_w).max(0.0) * ratio;
                }
            }
            extra -= take;
        }
    }
    if extra <= 1e-4 {
        return w;
    }

    // Step 3: Extra space beyond all preferred widths.
    // Priority: auto non-pct cols -> fixed non-pct cols -> pct cols -> all cols.
    let auto_cols: Vec<usize> = (0..nc).filter(|&c| info.pct[c] == 0.0 && !info.is_fixed[c]).collect();
    let fixed_cols: Vec<usize> = (0..nc).filter(|&c| info.pct[c] == 0.0 && info.is_fixed[c]).collect();
    let pct_cols: Vec<usize> = (0..nc).filter(|&c| info.pct[c] > 0.0).collect();

    let chosen = if !auto_cols.is_empty() {
        auto_cols
    } else if !fixed_cols.is_empty() {
        fixed_cols
    } else if !pct_cols.is_empty() {
        pct_cols
    } else {
        (0..nc).collect()
    };

    let weight_sum: f32 = chosen.iter().map(|&c| info.max_w[c]).sum();
    if weight_sum > 1e-4 {
        for c in chosen {
            w[c] += extra * (info.max_w[c] / weight_sum);
        }
    } else {
        let share = extra / chosen.len() as f32;
        for c in chosen {
            w[c] += share;
        }
    }
    w
}

/// CSS 2.2 §17.5.2.1 Fixed Table Layout column widths.
pub(crate) fn compute_fixed_columns(grid: &TableGrid, table_content_w: f32) -> Vec<f32> {
    let nc = grid.num_cols;
    if nc == 0 {
        return Vec::new();
    }
    let total_h_spacing = grid.h_spacing * (nc + 1) as f32;
    let avail_cols_w = (table_content_w - total_h_spacing).max(0.0);

    let mut widths: Vec<Option<f32>> = vec![None; nc];

    // 1. `<col>` / `<colgroup>` widths.
    for (c, spec) in grid.col_specs.iter().enumerate().take(nc) {
        if let Some(v) = resolve_nonneg(spec.style.width, Some(avail_cols_w)) {
            widths[c] = Some(v);
        }
    }

    // 2. First row cells fill any columns still unspecified.
    for cell in &grid.cells {
        if cell.r0 != 0 {
            continue;
        }
        let span = cell.c1 - cell.c0;
        let eff_pb_h = cell.pad_h + cell_effective_bdr_h(cell, grid.border_collapse);
        if let Some(raw) = resolve_nonneg(cell.style.width, Some(avail_cols_w)) {
            let border_w = to_border_size(raw, eff_pb_h, cell.style.box_sizing);
            let span_gap = grid.h_spacing * span.saturating_sub(1) as f32;
            let per_col = ((border_w - span_gap).max(0.0)) / span as f32;
            for slot in &mut widths[cell.c0..cell.c1] {
                if slot.is_none() {
                    *slot = Some(per_col);
                }
            }
        }
    }

    let specified_sum: f32 = widths.iter().flatten().sum();
    let auto_count = widths.iter().filter(|w| w.is_none()).count();
    let rem = (avail_cols_w - specified_sum).max(0.0);

    let mut out: Vec<f32> = if auto_count > 0 {
        let share = rem / auto_count as f32;
        widths.into_iter().map(|w| w.unwrap_or(share)).collect()
    } else {
        let mut v: Vec<f32> = widths.into_iter().map(|w| w.unwrap_or(0.0)).collect();
        if rem > 1e-4 {
            if specified_sum > 1e-4 {
                for x in &mut v {
                    *x += rem * (*x / specified_sum);
                }
            } else {
                let share = rem / nc as f32;
                for x in &mut v {
                    *x += share;
                }
            }
        }
        v
    };

    for x in &mut out {
        *x = sanitize_nonneg(*x);
    }
    out
}

pub(crate) fn cell_baseline_val(cell: &TableCell, border_collapse: bool) -> f32 {
    cell.baseline.unwrap_or_else(|| {
        let bot_pb = if border_collapse {
            cell.collapsed_bdr[2]
        } else {
            border_width(cell.style.border.bottom)
        } + resolve_nonneg(cell.style.padding.bottom, None).unwrap_or(0.0);
        (cell.content_h - bot_pb).max(0.0)
    })
}

/// Measures all cells at their final column widths and resolves row heights and row baselines.
pub(crate) fn compute_row_heights(
    flow: &mut dyn Flow,
    grid: &mut TableGrid,
    col_widths: &[f32],
    target_grid_h: Option<f32>,
) -> (Vec<f32>, Vec<f32>) {
    let nr = grid.num_rows;
    let mut row_h = vec![0.0_f32; nr];
    let mut row_fixed = vec![false; nr];
    let mut row_baseline = vec![0.0_f32; nr];

    if nr == 0 {
        return (row_h, row_baseline);
    }

    // Explicit row heights from `<tr>`.
    for (r, row) in grid.rows.iter().enumerate() {
        if let Some(ref rs) = row.style {
            if let Some(h) = resolve_nonneg(rs.height, target_grid_h) {
                row_h[r] = row_h[r].max(h);
                row_fixed[r] = true;
            }
        }
    }

    // Measure every cell at its spanned column width.
    let mut row_max_ascent = vec![0.0_f32; nr];
    let mut row_max_descent = vec![0.0_f32; nr];
    let mut row_has_baseline = vec![false; nr];

    for cell in &mut grid.cells {
        let span_c = cell.c1 - cell.c0;
        let cell_w: f32 = col_widths[cell.c0..cell.c1].iter().sum::<f32>()
            + grid.h_spacing * span_c.saturating_sub(1) as f32;

        // Pass width adjusted back to own border box if border-collapse changed border widths.
        let measure_w = if grid.border_collapse {
            let eff_b = cell_effective_bdr_h(cell, true);
            (cell_w - eff_b + cell.own_bdr_h).max(cell.pad_h + cell.own_bdr_h)
        } else {
            cell_w
        };

        let m = flow.measure(cell.id, Constraint {
            width: Some(measure_w),
            height: None,
            avail_width: Avail::Px(measure_w),
            avail_height: Avail::MaxContent,
        });
        let content_h = adjust_cell_h(sanitize_nonneg(m.size.h), cell, grid.border_collapse);
        let eff_pb_v = cell.pad_v + cell_effective_bdr_v(cell, grid.border_collapse);
        let min_h = resolve_nonneg(cell.style.min_height, target_grid_h)
            .map(|v| to_border_size(v, eff_pb_v, cell.style.box_sizing))
            .unwrap_or(0.0);
        let explicit_h = resolve_nonneg(cell.style.height, target_grid_h)
            .map(|v| to_border_size(v, eff_pb_v, cell.style.box_sizing))
            .unwrap_or(0.0);

        cell.content_h = content_h;
        cell.measured_h = content_h.max(min_h).max(explicit_h);
        // Adjust baseline relative to cell's effective top border.
        let top_bdr_delta = if grid.border_collapse {
            cell.collapsed_bdr[0] - border_width(cell.style.border.top)
        } else {
            0.0
        };
        cell.baseline = m.baseline.map(|b| (sanitize_nonneg(b) + top_bdr_delta).max(0.0));

        if cell.r1 - cell.r0 == 1 {
            let r = cell.r0;
            if cell.style.vertical_align == VerticalAlign::Baseline {
                let ascent = cell_baseline_val(cell, grid.border_collapse);
                let descent = (cell.content_h - ascent).max(0.0);
                row_max_ascent[r] = row_max_ascent[r].max(ascent);
                row_max_descent[r] = row_max_descent[r].max(descent);
                row_has_baseline[r] = true;
                row_h[r] = row_h[r].max(cell.measured_h);
            } else {
                row_h[r] = row_h[r].max(cell.measured_h);
            }
        } else if cell.style.vertical_align == VerticalAlign::Baseline {
            // CSS 2.2 §17.5.3: spanning baseline-aligned cells with a line-box baseline align to row `r0`.
            if let Some(ascent) = cell.baseline {
                let r = cell.r0;
                row_max_ascent[r] = row_max_ascent[r].max(ascent);
                row_has_baseline[r] = true;
            }
        }
    }

    for r in 0..nr {
        if row_has_baseline[r] {
            row_baseline[r] = row_max_ascent[r];
            row_h[r] = row_h[r].max(row_max_ascent[r] + row_max_descent[r]);
        }
    }

    // Distribute multi-row cells (`rowspan > 1`) sorted by ascending rowspan.
    let mut span_indices: Vec<usize> = grid
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.r1 - c.r0 > 1)
        .map(|(i, _)| i)
        .collect();
    span_indices.sort_by_key(|&i| grid.cells[i].r1 - grid.cells[i].r0);

    for i in span_indices {
        let cell = &grid.cells[i];
        let span_r = cell.r1 - cell.r0;
        let span_v_gap = grid.v_spacing * (span_r - 1) as f32;
        let current_h: f32 = row_h[cell.r0..cell.r1].iter().sum::<f32>() + span_v_gap;
        let bl_shift = if cell.style.vertical_align == VerticalAlign::Baseline {
            (row_baseline[cell.r0] - cell_baseline_val(cell, grid.border_collapse)).max(0.0)
        } else {
            0.0
        };
        let need_h = cell.measured_h.max(cell.content_h + bl_shift);
        if need_h > current_h + 1e-4 {
            let deficit = need_h - current_h;
            let auto_rows: Vec<usize> = (cell.r0..cell.r1).filter(|&r| !row_fixed[r]).collect();
            let targets: Vec<usize> = if !auto_rows.is_empty() {
                auto_rows
            } else {
                (cell.r0..cell.r1).collect()
            };
            let h_sum: f32 = targets.iter().map(|&r| row_h[r]).sum();
            if h_sum > 1e-4 {
                for r in targets {
                    row_h[r] += deficit * (row_h[r] / h_sum);
                }
            } else {
                let share = deficit / targets.len() as f32;
                for r in targets {
                    row_h[r] += share;
                }
            }
        }
    }

    // If table has a definite height larger than sum of rows + spacing, distribute extra height.
    if let Some(target_h) = target_grid_h {
        let total_v_spacing = grid.v_spacing * (nr + 1) as f32;
        let avail_rows_h = (target_h - total_v_spacing).max(0.0);
        let cur_sum: f32 = row_h.iter().sum();
        if avail_rows_h > cur_sum + 1e-4 {
            let extra = avail_rows_h - cur_sum;
            let auto_rows: Vec<usize> = (0..nr).filter(|&r| !row_fixed[r]).collect();
            let targets: Vec<usize> = if !auto_rows.is_empty() { auto_rows } else { (0..nr).collect() };
            let h_sum: f32 = targets.iter().map(|&r| row_h[r]).sum();
            if h_sum > 1e-4 {
                for r in targets {
                    row_h[r] += extra * (row_h[r] / h_sum);
                }
            } else {
                let share = extra / targets.len() as f32;
                for r in targets {
                    row_h[r] += share;
                }
            }
        }
    }

    (row_h, row_baseline)
}
