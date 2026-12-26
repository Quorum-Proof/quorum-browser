#[path = "table_sizing.rs"]
mod sizing;
#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;

use crate::flex_grid::{clamp_css, resolve_nonneg, sanitize_nonneg, to_inner_size, BoxEdges};
use crate::flow::*;
use anvil_types::*;
use sizing::*;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(crate) struct CellLayoutDetail {
    pub id: ItemId,
    pub rect: Rect,
    /// Vertical offset for cell inner content (`top` = 0, `middle`, `bottom`, or `baseline`).
    pub content_y_offset: f32,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(crate) struct TableLayoutDetail {
    pub size: Size,
    pub col_widths: Vec<f32>,
    pub row_heights: Vec<f32>,
    pub row_baselines: Vec<f32>,
    pub cells: Vec<CellLayoutDetail>,
}

/// Lays out a table wrapper's rows and cells and returns its content size.
pub(crate) fn layout(flow: &mut dyn Flow, table: ItemId, width: Avail, height: Option<f32>) -> Size {
    layout_detailed(flow, table, width, height).size
}

/// Full table layout returning cell vertical-alignment offsets and track geometry alongside placement.
pub(crate) fn layout_detailed(
    flow: &mut dyn Flow,
    table: ItemId,
    width: Avail,
    height: Option<f32>,
) -> TableLayoutDetail {
    let should_place = matches!(width, Avail::Px(_));
    let table_style = flow.style(table);
    let mut grid = build_table_grid(flow, table, &table_style);
    let height = height.map(sanitize_nonneg);

    // Measure captions' min-content widths (a table wrapper is at least as wide as its widest caption's min-content).
    let mut max_cap_min_w = 0.0_f32;
    for &cap_id in grid.top_captions.iter().chain(grid.bottom_captions.iter()) {
        let cs = flow.style(cap_id);
        let ce = BoxEdges::from_style(&cs, None);
        let m = flow.measure(cap_id, Constraint {
            width: None,
            height: None,
            avail_width: Avail::MinContent,
            avail_height: Avail::MaxContent,
        });
        max_cap_min_w = max_cap_min_w.max(sanitize_nonneg(m.size.w) + ce.mar_h());
    }

    let nc = grid.num_cols;
    let total_h_spacing = if nc > 0 { grid.h_spacing * (nc + 1) as f32 } else { 0.0 };

    let definite_table_w = matches!(width, Avail::Px(_))
        && !matches!(
            table_style.width,
            Length::Auto | Length::MinContent | Length::MaxContent | Length::FitContent
        );
    let use_fixed = table_style.table_fixed && definite_table_w;

    let (table_w, col_widths) = if use_fixed {
        let Avail::Px(w_px) = width else { unreachable!() };
        let w_px = sanitize_nonneg(w_px);
        let cw = compute_fixed_columns(&grid, w_px);
        let sum_cols: f32 = cw.iter().sum::<f32>() + total_h_spacing;
        let final_w = w_px.max(sum_cols).max(max_cap_min_w);
        (final_w, cw)
    } else {
        let info = measure_auto_columns(flow, &grid);
        let t_edges = BoxEdges::from_style(&table_style, match width { Avail::Px(w) => Some(w), _ => None });
        let min_tw = resolve_nonneg(table_style.min_width, None)
            .map(|v| to_inner_size(v, t_edges.pb_h(), table_style.box_sizing))
            .unwrap_or(0.0);
        let max_tw = table_style.max_width
            .and_then(|l| resolve_nonneg(l, None))
            .map(|v| to_inner_size(v, t_edges.pb_h(), table_style.box_sizing))
            .unwrap_or(f32::INFINITY);

        let floor_w = info.grid_min_w.max(max_cap_min_w);
        let target_w = match width {
            Avail::MinContent => floor_w,
            Avail::MaxContent => info.grid_max_w.max(floor_w),
            Avail::Px(avail_w) => {
                let avail_w = sanitize_nonneg(avail_w);
                if matches!(table_style.width, Length::Auto | Length::FitContent) {
                    // Auto-width tables shrink-to-fit within available width.
                    let clamped_pref = clamp_css(info.grid_max_w, min_tw, max_tw);
                    avail_w.min(clamped_pref).max(floor_w)
                } else {
                    avail_w.max(floor_w)
                }
            }
        };
        let target_cols_w = (target_w - total_h_spacing).max(0.0);
        let cw = distribute_auto_columns(&info, target_cols_w);
        let actual_w = (cw.iter().sum::<f32>() + total_h_spacing).max(target_w);
        (actual_w, cw)
    };

    // Measure captions at final table width.
    let measure_captions = |flow: &mut dyn Flow, caps: &[ItemId], table_w: f32| -> Vec<(ItemId, BoxEdges, f32, f32)> {
        let mut out = Vec::with_capacity(caps.len());
        for &cap_id in caps {
            let cs = flow.style(cap_id);
            let ce = BoxEdges::from_style(&cs, Some(table_w));
            let cap_w = (table_w - ce.mar_h()).max(ce.pb_h());
            let m = flow.measure(cap_id, Constraint {
                width: Some(cap_w),
                height: None,
                avail_width: Avail::Px(cap_w),
                avail_height: Avail::MaxContent,
            });
            let cap_h = sanitize_nonneg(m.size.h).max(ce.pb_v());
            out.push((cap_id, ce, cap_w, cap_h));
        }
        out
    };

    let top_caps = measure_captions(flow, &grid.top_captions, table_w);
    let bottom_caps = measure_captions(flow, &grid.bottom_captions, table_w);

    let top_caps_h: f32 = top_caps.iter().map(|(_, ce, _, h)| ce.mar_t + h + ce.mar_b).sum();
    let bottom_caps_h: f32 = bottom_caps.iter().map(|(_, ce, _, h)| ce.mar_t + h + ce.mar_b).sum();

    let target_grid_h = height.map(|h| (h - top_caps_h - bottom_caps_h).max(0.0));
    let (mut row_heights, row_baselines) = compute_row_heights(flow, &mut grid, &col_widths, target_grid_h);
    let mut col_widths = col_widths;

    // Apply `visibility: collapse` AFTER sizing columns and rows (CSS 2.2 §17.5.5):
    // collapsed rows still hold column widths, and collapsed columns still hold row heights.
    let any_col_collapsed = grid.col_collapsed.iter().any(|&c| c);
    let any_row_collapsed = grid.rows.iter().any(|r| r.collapsed);

    let nr = grid.num_rows;
    let mut col_x = vec![0.0_f32; nc];
    let mut cx = grid.h_spacing;
    let mut vis_cols = 0usize;
    for c in 0..nc {
        col_x[c] = cx;
        if grid.col_collapsed.get(c).copied().unwrap_or(false) {
            col_widths[c] = 0.0;
        } else {
            vis_cols += 1;
            cx += col_widths[c] + grid.h_spacing;
        }
    }
    let table_w = if any_col_collapsed {
        let collapsed_w = if vis_cols == 0 { 0.0 } else { cx };
        collapsed_w.max(max_cap_min_w)
    } else {
        table_w
    };
    if table_style.rtl {
        for c in 0..nc {
            col_x[c] = table_w - col_x[c] - col_widths[c];
        }
    }

    let mut row_y = vec![0.0_f32; nr];
    let mut ry = top_caps_h + grid.v_spacing;
    let mut vis_rows = 0usize;
    for r in 0..nr {
        row_y[r] = ry;
        if grid.rows[r].collapsed {
            row_heights[r] = 0.0;
        } else {
            vis_rows += 1;
            ry += row_heights[r] + grid.v_spacing;
        }
    }
    let grid_h = if any_row_collapsed {
        if vis_rows == 0 { 0.0 } else { (ry - top_caps_h).max(0.0) }
    } else {
        let total_v_spacing = if nr > 0 { grid.v_spacing * (nr + 1) as f32 } else { 0.0 };
        row_heights.iter().sum::<f32>() + total_v_spacing
    };
    let total_h = top_caps_h + grid_h + bottom_caps_h;

    // Place top captions, row groups, rows, cells, and bottom captions.
    let mut y_cursor = 0.0_f32;
    if should_place {
        for &(cap_id, ce, cap_w, cap_h) in &top_caps {
            flow.place(cap_id, Rect::new(ce.mar_l, y_cursor + ce.mar_t, cap_w, cap_h));
            y_cursor += ce.mar_t + cap_h + ce.mar_b;
        }
    }

    if should_place {
        for g in &grid.groups {
            if let Some(gid) = g.id {
                if g.collapsed {
                    flow.set_collapsed(gid, true);
                    flow.place(gid, Rect::new(0.0, top_caps_h, 0.0, 0.0));
                } else if g.row_start < g.row_end {
                    let vis_range = (g.row_start..g.row_end).filter(|&r| !grid.rows[r].collapsed);
                    let first_v = vis_range.clone().next();
                    let last_v = vis_range.last();
                    if let (Some(fr), Some(lr)) = (first_v, last_v) {
                        let gy = row_y[fr];
                        let g_end_y = row_y[lr] + row_heights[lr];
                        flow.place(gid, Rect::new(0.0, gy, table_w, (g_end_y - gy).max(0.0)));
                    } else {
                        flow.place(gid, Rect::new(0.0, top_caps_h, table_w, 0.0));
                    }
                } else {
                    flow.place(gid, Rect::new(0.0, top_caps_h, table_w, 0.0));
                }
            }
        }
        for (r, row) in grid.rows.iter().enumerate() {
            if let Some(rid) = row.id {
                if row.collapsed {
                    flow.set_collapsed(rid, true);
                    flow.place(rid, Rect::new(0.0, row_y[r], 0.0, 0.0));
                } else {
                    flow.place(rid, Rect::new(0.0, row_y[r], table_w, row_heights[r]));
                }
            }
        }
    }

    let mut cell_details = Vec::with_capacity(grid.cells.len());
    for cell in &grid.cells {
        let vis_span_c = (cell.c0..cell.c1)
            .filter(|&c| !grid.col_collapsed.get(c).copied().unwrap_or(false))
            .count();
        let vis_span_r = (cell.r0..cell.r1)
            .filter(|&r| !grid.rows[r].collapsed)
            .count();
        let cell_collapsed = vis_span_c == 0 || vis_span_r == 0;

        let cell_w: f32 = if cell_collapsed {
            0.0
        } else {
            col_widths[cell.c0..cell.c1].iter().sum::<f32>()
                + grid.h_spacing * vis_span_c.saturating_sub(1) as f32
        };
        let cell_h: f32 = if cell_collapsed {
            0.0
        } else {
            row_heights[cell.r0..cell.r1].iter().sum::<f32>()
                + grid.v_spacing * vis_span_r.saturating_sub(1) as f32
        };

        let first_vis_c = (cell.c0..cell.c1)
            .find(|&c| !grid.col_collapsed.get(c).copied().unwrap_or(false))
            .unwrap_or(cell.c0);
        let last_vis_c = (cell.c0..cell.c1)
            .rev()
            .find(|&c| !grid.col_collapsed.get(c).copied().unwrap_or(false))
            .unwrap_or(cell.c1 - 1);
        let first_vis_r = (cell.r0..cell.r1)
            .find(|&r| !grid.rows[r].collapsed)
            .unwrap_or(cell.r0);

        let cell_x = if table_style.rtl { col_x[last_vis_c] } else { col_x[first_vis_c] };
        let cell_y = row_y[first_vis_r];
        let rect = Rect::new(cell_x, cell_y, cell_w, cell_h);

        let extra_v = (cell_h - cell.content_h).max(0.0);
        let content_y_offset = if cell_collapsed {
            0.0
        } else {
            match cell.style.vertical_align {
                VerticalAlign::Top | VerticalAlign::TextTop => 0.0,
                VerticalAlign::Middle => extra_v * 0.5,
                VerticalAlign::Bottom | VerticalAlign::TextBottom => extra_v,
                VerticalAlign::Baseline => {
                    if cell.r1 - cell.r0 == 1 {
                        let cb = cell_baseline_val(cell, grid.border_collapse);
                        (row_baselines[cell.r0] - cb).max(0.0).min(extra_v)
                    } else if let Some(cb) = cell.baseline {
                        (row_baselines[cell.r0] - cb).max(0.0).min(extra_v)
                    } else {
                        0.0
                    }
                }
                VerticalAlign::Sub | VerticalAlign::Super | VerticalAlign::Px(_) => 0.0,
            }
        };

        if should_place {
            if cell_collapsed {
                flow.set_collapsed(cell.id, true);
                flow.place(cell.id, rect);
            } else {
                flow.place(cell.id, rect);
                if content_y_offset > 0.0 {
                    flow.shift_content(cell.id, content_y_offset);
                }
            }
        }
        cell_details.push(CellLayoutDetail {
            id: cell.id,
            rect,
            content_y_offset,
        });
    }

    if should_place {
        let mut by = top_caps_h + grid_h;
        for &(cap_id, ce, cap_w, cap_h) in &bottom_caps {
            flow.place(cap_id, Rect::new(ce.mar_l, by + ce.mar_t, cap_w, cap_h));
            by += ce.mar_t + cap_h + ce.mar_b;
        }
    }

    TableLayoutDetail {
        size: Size { w: table_w, h: total_h },
        col_widths,
        row_heights,
        row_baselines,
        cells: cell_details,
    }
}
