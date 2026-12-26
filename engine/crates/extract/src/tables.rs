//! HTML table extraction with `colspan` and `rowspan` grid resolution.
use crate::util::{attr_ci, collapse_ws, is_non_content_tag, node_text_simple, sanitize_unicode, MAX_DEPTH};
use crate::visibility::VisState;
use anvil_dom::{Document, NodeData};
use anvil_types::{NodeId, StyleMap};
use serde_json::{json, Value};

const MAX_COLS: usize = 1024;
const MAX_ROWS: usize = 10_000;
const MAX_CELLS: usize = 100_000;

#[derive(Debug, Clone)]
pub(crate) struct TableGrid {
    pub id: NodeId,
    pub caption: Option<String>,
    pub headers: Vec<String>,
    pub body_rows: Vec<Vec<String>>,
    pub all_rows: Vec<Vec<String>>,
}

pub(crate) fn extract_tables(doc: &Document) -> Value {
    let mut out = Vec::new();
    let mut stack = vec![(Document::ROOT, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        let Some(node) = doc.get(id) else {
            continue;
        };
        if let NodeData::Element(e) = &node.data {
            if is_non_content_tag(&e.tag) {
                continue;
            }
            if e.tag == "table" {
                let grid = parse_table_with_vis(doc, id, None, false, VisState::default());
                out.push(json!({
                    "ref": format!("n{}", grid.id.0),
                    "caption": grid.caption,
                    "headers": grid.headers,
                    "rows": grid.body_rows,
                }));
            }
        }
        for &child in node.children.iter().rev() {
            stack.push((child, depth + 1));
        }
    }
    Value::Array(out)
}

#[derive(Clone)]
struct RawCell {
    text: String,
    colspan: usize,
    rowspan: usize,
    is_header: bool,
}

struct RowGroup {
    is_thead: bool,
    rows: Vec<Vec<RawCell>>,
}

pub(crate) fn parse_table_with_vis(
    doc: &Document,
    table_id: NodeId,
    styles: Option<&StyleMap>,
    visible_only: bool,
    table_vis: VisState,
) -> TableGrid {
    let mut caption = None;
    let mut thead_rows: Vec<Vec<RawCell>> = Vec::new();
    let mut body_groups: Vec<RowGroup> = Vec::new();
    let mut direct_rows: Vec<Vec<RawCell>> = Vec::new();
    let mut tfoot_rows: Vec<Vec<RawCell>> = Vec::new();

    for &child in doc.children(table_id) {
        let tag = doc.tag(child);
        if is_non_content_tag(tag) {
            continue;
        }
        let cvis = if visible_only {
            if let Some(st) = styles {
                let v = table_vis.child_for(doc, child, st);
                if v.hard_hidden {
                    continue;
                }
                v
            } else {
                table_vis
            }
        } else {
            table_vis
        };
        match tag {
            "caption" if caption.is_none() => {
                let text = cell_text(doc, child, styles, visible_only, cvis);
                if !text.is_empty() {
                    caption = Some(text);
                }
            }
            "thead" => {
                let rows = collect_tr_rows(doc, child, styles, visible_only, cvis);
                thead_rows.extend(rows);
            }
            "tbody" => {
                if !direct_rows.is_empty() {
                    body_groups.push(RowGroup {
                        is_thead: false,
                        rows: std::mem::take(&mut direct_rows),
                    });
                }
                let rows = collect_tr_rows(doc, child, styles, visible_only, cvis);
                if !rows.is_empty() {
                    body_groups.push(RowGroup { is_thead: false, rows });
                }
            }
            "tfoot" => {
                let rows = collect_tr_rows(doc, child, styles, visible_only, cvis);
                tfoot_rows.extend(rows);
            }
            "tr" => {
                direct_rows.push(collect_tr_cells(doc, child, styles, visible_only, cvis));
            }
            _ => {}
        }
    }
    if !direct_rows.is_empty() {
        body_groups.push(RowGroup {
            is_thead: false,
            rows: direct_rows,
        });
    }

    let mut groups: Vec<RowGroup> = Vec::new();
    if !thead_rows.is_empty() {
        groups.push(RowGroup { is_thead: true, rows: thead_rows });
    }
    groups.extend(body_groups);
    if !tfoot_rows.is_empty() {
        groups.push(RowGroup { is_thead: false, rows: tfoot_rows });
    }

    let mut all_rows: Vec<Vec<String>> = Vec::new();
    let mut header_row_flags: Vec<bool> = Vec::new();
    let mut total_cells = 0usize;
    let mut max_cols = 0usize;
    let mut header_rows_from_thead = 0usize;

    for group in groups {
        let group_len = group.rows.len().min(MAX_ROWS);
        if group_len == 0 {
            continue;
        }
        let mut grid: Vec<Vec<Option<String>>> = vec![Vec::new(); group_len];
        let mut all_th: Vec<bool> = vec![true; group_len];
        let mut has_cell: Vec<bool> = vec![false; group_len];

        for (r_idx, row) in group.rows.into_iter().take(group_len).enumerate() {
            let mut c = 0usize;
            for cell in row {
                has_cell[r_idx] = true;
                if !cell.is_header {
                    all_th[r_idx] = false;
                }
                while c < grid[r_idx].len() && grid[r_idx][c].is_some() {
                    c += 1;
                }
                if c >= MAX_COLS {
                    break;
                }
                let colspan = cell.colspan.clamp(1, MAX_COLS - c);
                let rowspan = if cell.rowspan == 0 {
                    group_len - r_idx
                } else {
                    cell.rowspan.min(group_len - r_idx)
                };
                for dr in 0..rowspan {
                    let rr = r_idx + dr;
                    let target = &mut grid[rr];
                    let need = c + colspan;
                    if target.len() < need {
                        target.resize(need, None);
                    }
                    for dc in 0..colspan {
                        let cc = c + dc;
                        if target[cc].is_none() && total_cells < MAX_CELLS {
                            target[cc] = Some(cell.text.clone());
                            total_cells += 1;
                        }
                    }
                    max_cols = max_cols.max(target.len());
                }
                c += colspan;
            }
        }

        for (r_idx, row) in grid.into_iter().enumerate() {
            let strings: Vec<String> = row.into_iter().map(|c| c.unwrap_or_default()).collect();
            if group.is_thead {
                header_rows_from_thead += 1;
            }
            header_row_flags.push(has_cell[r_idx] && all_th[r_idx]);
            all_rows.push(strings);
        }
    }

    for row in &mut all_rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }

    let (headers, body_rows) = if header_rows_from_thead > 0 {
        let hdrs = merge_header_rows(&all_rows[..header_rows_from_thead], max_cols);
        (hdrs, all_rows[header_rows_from_thead..].to_vec())
    } else if !all_rows.is_empty() && header_row_flags[0] {
        (all_rows[0].clone(), all_rows[1..].to_vec())
    } else {
        (Vec::new(), all_rows.clone())
    };

    TableGrid {
        id: table_id,
        caption,
        headers,
        body_rows,
        all_rows,
    }
}

fn merge_header_rows(hdr_rows: &[Vec<String>], ncols: usize) -> Vec<String> {
    if hdr_rows.len() == 1 {
        return hdr_rows[0].clone();
    }
    let mut out = Vec::with_capacity(ncols);
    for c in 0..ncols {
        let mut parts: Vec<&str> = Vec::new();
        for row in hdr_rows {
            let val = row.get(c).map(|s| s.as_str()).unwrap_or("").trim();
            if !val.is_empty() && parts.last().copied() != Some(val) {
                parts.push(val);
            }
        }
        out.push(parts.join(" / "));
    }
    out
}

fn collect_tr_rows(
    doc: &Document,
    section_id: NodeId,
    styles: Option<&StyleMap>,
    visible_only: bool,
    section_vis: VisState,
) -> Vec<Vec<RawCell>> {
    let mut rows = Vec::new();
    for &child in doc.children(section_id) {
        if doc.tag(child) == "tr" {
            let rvis = if visible_only {
                if let Some(st) = styles {
                    let v = section_vis.child_for(doc, child, st);
                    if v.hard_hidden {
                        continue;
                    }
                    v
                } else {
                    section_vis
                }
            } else {
                section_vis
            };
            rows.push(collect_tr_cells(doc, child, styles, visible_only, rvis));
        }
    }
    rows
}

fn collect_tr_cells(
    doc: &Document,
    tr_id: NodeId,
    styles: Option<&StyleMap>,
    visible_only: bool,
    row_vis: VisState,
) -> Vec<RawCell> {
    let mut cells = Vec::new();
    for &child in doc.children(tr_id) {
        let tag = doc.tag(child);
        if tag != "td" && tag != "th" {
            continue;
        }
        let cvis = if visible_only {
            if let Some(st) = styles {
                let v = row_vis.child_for(doc, child, st);
                if v.hard_hidden {
                    continue;
                }
                v
            } else {
                row_vis
            }
        } else {
            row_vis
        };
        let colspan = attr_ci(doc, child, "colspan")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map(|n| if n == 0 { 1 } else { n.min(MAX_COLS) })
            .unwrap_or(1);
        let rowspan = attr_ci(doc, child, "rowspan")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map(|n| n.min(MAX_ROWS))
            .unwrap_or(1);
        cells.push(RawCell {
            text: cell_text(doc, child, styles, visible_only, cvis),
            colspan,
            rowspan,
            is_header: tag == "th",
        });
    }
    cells
}

fn cell_text(
    doc: &Document,
    cell_id: NodeId,
    styles: Option<&StyleMap>,
    visible_only: bool,
    cell_vis: VisState,
) -> String {
    if !visible_only {
        return node_text_simple(doc, cell_id, false);
    }
    let Some(st) = styles else {
        return node_text_simple(doc, cell_id, true);
    };
    let mut out = String::new();
    let mut stack = vec![(cell_id, cell_vis, 0usize, false)];
    while let Some((id, vis, depth, is_child)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        let Some(node) = doc.get(id) else {
            continue;
        };
        match &node.data {
            NodeData::Text(t) => {
                if vis.is_text_hidden() {
                    continue;
                }
                out.push_str(&sanitize_unicode(t));
            }
            NodeData::Element(e) => {
                if is_non_content_tag(&e.tag) {
                    continue;
                }
                let next_vis = if is_child { vis.child_for(doc, id, st) } else { vis };
                if next_vis.hard_hidden {
                    continue;
                }
                if e.tag == "br" {
                    out.push(' ');
                    continue;
                }
                for &c in node.children.iter().rev() {
                    stack.push((c, next_vis, depth + 1, true));
                }
            }
            NodeData::Document | NodeData::Fragment => {
                for &c in node.children.iter().rev() {
                    stack.push((c, vis, depth + 1, true));
                }
            }
            NodeData::Doctype { .. } | NodeData::Comment(_) => {}
        }
    }
    collapse_ws(&out).trim().to_string()
}
