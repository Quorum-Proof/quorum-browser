use super::*;
use crate::flex_grid::BoxEdges;
use crate::flow::*;
use anvil_types::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
enum CellModel {
    Empty,
    Fixed { w: f32, h: f32, baseline: Option<f32> },
    Words { words: Vec<f32>, space: f32, line_h: f32, ascent: f32 },
}

struct Node {
    style: Arc<ComputedStyle>,
    children: Vec<ItemId>,
    attrs: HashMap<String, String>,
    model: CellModel,
}

struct TableFlow {
    nodes: Vec<Node>,
    placed: HashMap<ItemId, Rect>,
}

impl TableFlow {
    fn new() -> Self {
        Self { nodes: Vec::new(), placed: HashMap::new() }
    }

    fn add_node(&mut self, parent: Option<ItemId>, style: ComputedStyle, model: CellModel) -> ItemId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            style: Arc::new(style),
            children: Vec::new(),
            attrs: HashMap::new(),
            model,
        });
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
        }
        id
    }

    fn set_attr(&mut self, id: ItemId, k: &str, v: &str) {
        self.nodes[id].attrs.insert(k.to_string(), v.to_string());
    }

    fn rect(&self, id: ItemId) -> Rect {
        *self.placed.get(&id).unwrap_or_else(|| panic!("item {id} was not placed"))
    }
}

impl Flow for TableFlow {
    fn style(&self, item: ItemId) -> Arc<ComputedStyle> {
        self.nodes[item].style.clone()
    }

    fn items(&self, container: ItemId) -> Vec<ItemId> {
        self.nodes[container].children.clone()
    }

    fn measure(&mut self, item: ItemId, c: Constraint) -> Measured {
        let style = self.nodes[item].style.clone();
        let edges = BoxEdges::from_style(&style, None);
        let pb_h = edges.pb_h();
        let pb_v = edges.pb_v();
        let top_pb = edges.pad_t + edges.bdr_t;

        match self.nodes[item].model.clone() {
            CellModel::Empty => Measured {
                size: Size { w: c.width.unwrap_or(pb_h), h: c.height.unwrap_or(pb_v) },
                baseline: None,
            },
            CellModel::Fixed { w: cw, h: ch, baseline } => Measured {
                size: Size { w: c.width.unwrap_or(cw + pb_h), h: c.height.unwrap_or(ch + pb_v) },
                baseline: baseline.map(|b| top_pb + b),
            },
            CellModel::Words { words, space, line_h, ascent } => {
                let min_w = words.iter().copied().fold(0.0_f32, f32::max);
                let max_w: f32 = words.iter().sum::<f32>() + space * words.len().saturating_sub(1) as f32;
                let content_w = if let Some(bw) = c.width {
                    (bw - pb_h).max(0.0)
                } else {
                    match c.avail_width {
                        Avail::MinContent => min_w,
                        Avail::MaxContent => max_w,
                        Avail::Px(aw) => max_w.min((aw - pb_h).max(min_w)),
                    }
                };
                let mut lines = 1usize;
                let mut cur = 0.0_f32;
                for (i, &w) in words.iter().enumerate() {
                    if i == 0 {
                        cur = w;
                    } else if cur + space + w > content_w + 1e-4 {
                        lines += 1;
                        cur = w;
                    } else {
                        cur += space + w;
                    }
                }
                let content_h = if words.is_empty() { 0.0 } else { lines as f32 * line_h };
                Measured {
                    size: Size { w: c.width.unwrap_or(content_w + pb_h), h: c.height.unwrap_or(content_h + pb_v) },
                    baseline: Some(top_pb + ascent),
                }
            }
        }
    }

    fn place(&mut self, item: ItemId, rect: Rect) {
        self.placed.insert(item, rect);
    }

    fn attr(&self, item: ItemId, name: &str) -> Option<String> {
        self.nodes[item].attrs.get(name).cloned()
    }
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.05
}

fn assert_rect(got: Rect, x: f32, y: f32, w: f32, h: f32) {
    assert!(
        approx(got.x, x) && approx(got.y, y) && approx(got.w, w) && approx(got.h, h),
        "expected Rect({x}, {y}, {w}, {h}), got Rect({}, {}, {}, {})",
        got.x, got.y, got.w, got.h
    );
}

fn solid(width: f32) -> Border {
    Border { width, style: BorderStyle::Solid, color: Color::BLACK }
}

fn cell_style() -> ComputedStyle {
    ComputedStyle { display: Display::TableCell, ..Default::default() }
}

fn row_style() -> ComputedStyle {
    ComputedStyle { display: Display::TableRow, ..Default::default() }
}

#[test]
fn table_auto_column_widths_and_border_spacing() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table,
        border_spacing: (10.0, 6.0),
        ..Default::default()
    }, CellModel::Empty);
    let r0 = f.add_node(Some(table), row_style(), CellModel::Empty);
    let c0 = f.add_node(Some(r0), cell_style(), CellModel::Words {
        words: vec![40.0, 50.0], space: 10.0, line_h: 20.0, ascent: 16.0, // min=50, max=100
    });
    let c1 = f.add_node(Some(r0), cell_style(), CellModel::Words {
        words: vec![80.0, 60.0], space: 10.0, line_h: 20.0, ascent: 16.0, // min=80, max=150
    });

    // Intrinsic: 3 horizontal spacings = 30. MinContent = 50+80+30 = 160; MaxContent = 100+150+30 = 280.
    assert!(approx(layout(&mut f, table, Avail::MinContent, None).w, 160.0));
    assert!(approx(layout(&mut f, table, Avail::MaxContent, None).w, 280.0));
    assert!(f.placed.is_empty());

    // Shrink-to-fit in 500px container -> table width = 280px, cell0 at x=10 w=100, cell1 at x=120 w=150.
    // Vertical: 2 vertical spacings = 12, row height 20 => total h = 32.
    let sz = layout(&mut f, table, Avail::Px(500.0), None);
    assert!(approx(sz.w, 280.0) && approx(sz.h, 32.0), "got {:?}", sz);
    assert_rect(f.rect(c0), 10.0, 6.0, 100.0, 20.0);
    assert_rect(f.rect(c1), 120.0, 6.0, 150.0, 20.0);
}

#[test]
fn table_fixed_layout_with_col_and_first_row() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table,
        width: Length::Px(400.0),
        table_fixed: true,
        ..Default::default()
    }, CellModel::Empty);

    // <col width="100px">, <col width="auto">, <col width="auto">
    f.add_node(Some(table), ComputedStyle {
        display: Display::TableColumn, width: Length::Px(100.0), ..Default::default()
    }, CellModel::Empty);
    let col2 = f.add_node(Some(table), ComputedStyle {
        display: Display::TableColumn, ..Default::default()
    }, CellModel::Empty);
    f.set_attr(col2, "span", "2");

    let r0 = f.add_node(Some(table), row_style(), CellModel::Empty);
    let a = f.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 300.0, h: 20.0, baseline: None });
    let b = f.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 10.0, h: 20.0, baseline: None });
    let c = f.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 10.0, h: 20.0, baseline: None });

    // Even though cell `a` has content width 300px, fixed layout locks col 0 to 100px and splits 300px -> 150, 150!
    let sz = layout(&mut f, table, Avail::Px(400.0), None);
    assert!(approx(sz.w, 400.0));
    assert_rect(f.rect(a), 0.0, 0.0, 100.0, 20.0);
    assert_rect(f.rect(b), 100.0, 0.0, 150.0, 20.0);
    assert_rect(f.rect(c), 250.0, 0.0, 150.0, 20.0);
}

#[test]
fn table_colspan_rowspan_and_row_groups_ordering() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table,
        border_spacing: (4.0, 4.0),
        ..Default::default()
    }, CellModel::Empty);

    // Put tfoot BEFORE tbody and thead LAST in DOM — visual order MUST be thead, tbody, tfoot!
    let tfoot = f.add_node(Some(table), ComputedStyle { display: Display::TableFooterGroup, ..Default::default() }, CellModel::Empty);
    let fr = f.add_node(Some(tfoot), row_style(), CellModel::Empty);
    let fcell = f.add_node(Some(fr), cell_style(), CellModel::Fixed { w: 124.0, h: 20.0, baseline: None });
    f.set_attr(fcell, "colspan", "2");

    let tbody = f.add_node(Some(table), ComputedStyle { display: Display::TableRowGroup, ..Default::default() }, CellModel::Empty);
    let br0 = f.add_node(Some(tbody), row_style(), CellModel::Empty);
    let span_cell = f.add_node(Some(br0), cell_style(), CellModel::Fixed { w: 40.0, h: 74.0, baseline: None });
    f.set_attr(span_cell, "rowspan", "2");
    let b01 = f.add_node(Some(br0), cell_style(), CellModel::Fixed { w: 60.0, h: 20.0, baseline: None });

    let br1 = f.add_node(Some(tbody), row_style(), CellModel::Empty);
    // Col 0 is occupied by `span_cell`, so `b11` MUST land in col 1!
    let b11 = f.add_node(Some(br1), cell_style(), CellModel::Fixed { w: 60.0, h: 20.0, baseline: None });

    let thead = f.add_node(Some(table), ComputedStyle { display: Display::TableHeaderGroup, ..Default::default() }, CellModel::Empty);
    let hr = f.add_node(Some(thead), row_style(), CellModel::Empty);
    let hcell = f.add_node(Some(hr), cell_style(), CellModel::Fixed { w: 100.0, h: 30.0, baseline: None });
    f.set_attr(hcell, "colspan", "2");

    let sz = layout(&mut f, table, Avail::Px(500.0), None);
    // Cols: min/max from single cells: col0=40, col1=60 (sum 100). Footer colspan=2 needs 124 - 4 = 120 (+20 split proportionally: 8 & 12 => col0=48, col1=72).
    // Total w = 4 + 48 + 4 + 72 + 4 = 132.
    assert!(approx(sz.w, 132.0), "got w={}", sz.w);
    // Row 0 (thead): y=4, h=30.
    // Row 1 & 2 (tbody): single heights 20 & 20 (+ 4 gap = 44); rowspan=2 needs 74 => deficit 30 split equally (+15 each => 35 & 35)!
    // Row 1: y = 4+30+4 = 38, h=35. Row 2: y = 38+35+4 = 77, h=35.
    // Row 3 (tfoot): y = 77+35+4 = 116, h=20. Total h = 116 + 20 + 4 = 140!
    assert!(approx(sz.h, 140.0), "got h={}", sz.h);
    assert_rect(f.rect(hcell), 4.0, 4.0, 124.0, 30.0);
    assert_rect(f.rect(span_cell), 4.0, 38.0, 48.0, 74.0);
    assert_rect(f.rect(b01), 56.0, 38.0, 72.0, 35.0);
    assert_rect(f.rect(b11), 56.0, 77.0, 72.0, 35.0);
    assert_rect(f.rect(fcell), 4.0, 116.0, 124.0, 20.0);
}

#[test]
fn table_border_collapse_matches_chrome_and_conflict_rules() {
    // Matches Chrome probe `t4`: two 100x20 cells with 4px solid border, border-collapse: collapse.
    // Each cell border-box = 104x24, table content box = 208x24!
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table,
        border_collapse: true,
        border_spacing: (20.0, 20.0), // Must be ignored when border_collapse is true!
        ..Default::default()
    }, CellModel::Empty);
    let r = f.add_node(Some(table), row_style(), CellModel::Empty);
    let b4 = Sides { top: solid(4.0), right: solid(4.0), bottom: solid(4.0), left: solid(4.0) };
    let a = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, border: b4, ..Default::default()
    }, CellModel::Fixed { w: 100.0, h: 20.0, baseline: None });
    let b = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, border: b4, ..Default::default()
    }, CellModel::Fixed { w: 100.0, h: 20.0, baseline: None });

    let sz = layout(&mut f, table, Avail::Px(500.0), None);
    assert!(approx(sz.w, 208.0) && approx(sz.h, 24.0), "got {:?}", sz);
    assert_rect(f.rect(a), 0.0, 0.0, 104.0, 24.0);
    assert_rect(f.rect(b), 104.0, 0.0, 104.0, 24.0);

    // BorderStyle::Hidden suppresses a thick border on the shared edge!
    let mut f2 = TableFlow::new();
    let t2 = f2.add_node(None, ComputedStyle {
        display: Display::Table, border_collapse: true, ..Default::default()
    }, CellModel::Empty);
    let r2 = f2.add_node(Some(t2), row_style(), CellModel::Empty);
    let c0 = f2.add_node(Some(r2), ComputedStyle {
        display: Display::TableCell,
        border: Sides { right: Border { width: 10.0, style: BorderStyle::Hidden, color: Color::BLACK }, ..Default::default() },
        ..Default::default()
    }, CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });
    let c1 = f2.add_node(Some(r2), ComputedStyle {
        display: Display::TableCell,
        border: Sides { left: solid(10.0), ..Default::default() },
        ..Default::default()
    }, CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });
    let sz2 = layout(&mut f2, t2, Avail::Px(500.0), None);
    assert!(approx(sz2.w, 100.0), "Hidden border must suppress 10px solid border, got {}", sz2.w);
    assert_rect(f2.rect(c0), 0.0, 0.0, 50.0, 20.0);
    assert_rect(f2.rect(c1), 50.0, 0.0, 50.0, 20.0);
}

#[test]
fn table_captions_top_and_bottom_and_percent_widths() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table,
        width: Length::Px(400.0),
        ..Default::default()
    }, CellModel::Empty);

    let top_cap = f.add_node(Some(table), ComputedStyle {
        display: Display::TableCaption, ..Default::default()
    }, CellModel::Fixed { w: 120.0, h: 25.0, baseline: None });

    let bot_cap = f.add_node(Some(table), ComputedStyle {
        display: Display::TableCaption, caption_bottom: true, ..Default::default()
    }, CellModel::Fixed { w: 120.0, h: 15.0, baseline: None });

    let r = f.add_node(Some(table), row_style(), CellModel::Empty);
    let c0 = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, width: Length::Percent(25.0), ..Default::default()
    }, CellModel::Fixed { w: 20.0, h: 40.0, baseline: None });
    let c1 = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, width: Length::Percent(75.0), ..Default::default()
    }, CellModel::Fixed { w: 20.0, h: 40.0, baseline: None });

    let sz = layout(&mut f, table, Avail::Px(400.0), None);
    assert!(approx(sz.w, 400.0) && approx(sz.h, 80.0), "25+40+15=80, got {:?}", sz);
    assert_rect(f.rect(top_cap), 0.0, 0.0, 400.0, 25.0);
    assert_rect(f.rect(c0), 0.0, 25.0, 100.0, 40.0);
    assert_rect(f.rect(c1), 100.0, 25.0, 300.0, 40.0);
    assert_rect(f.rect(bot_cap), 0.0, 65.0, 400.0, 15.0);
}

#[test]
fn table_vertical_alignment_baseline_middle_bottom_top() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle { display: Display::Table, ..Default::default() }, CellModel::Empty);
    let r = f.add_node(Some(table), row_style(), CellModel::Empty);

    // Baseline cell A: h=40, baseline=10 (ascent 10, descent 30).
    // Baseline cell B: h=45, baseline=35 (ascent 35, descent 10).
    // => row baseline = 35, row height = 35 + 30 = 65!
    // Cell C: h=15, vertical-align: middle => content_y_offset = (65 - 15) / 2 = 25!
    // Cell D: h=20, vertical-align: bottom => content_y_offset = 65 - 20 = 45!
    // Cell E: h=20, vertical-align: top => content_y_offset = 0!
    let a = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, vertical_align: VerticalAlign::Baseline, ..Default::default()
    }, CellModel::Fixed { w: 40.0, h: 40.0, baseline: Some(10.0) });
    let b = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, vertical_align: VerticalAlign::Baseline, ..Default::default()
    }, CellModel::Fixed { w: 40.0, h: 45.0, baseline: Some(35.0) });
    let c = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, vertical_align: VerticalAlign::Middle, ..Default::default()
    }, CellModel::Fixed { w: 40.0, h: 15.0, baseline: None });
    let d = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, vertical_align: VerticalAlign::Bottom, ..Default::default()
    }, CellModel::Fixed { w: 40.0, h: 20.0, baseline: None });
    let e = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, vertical_align: VerticalAlign::Top, ..Default::default()
    }, CellModel::Fixed { w: 40.0, h: 20.0, baseline: None });

    let detail = layout_detailed(&mut f, table, Avail::Px(500.0), None);
    assert!(approx(detail.size.h, 65.0), "got h={}", detail.size.h);
    assert!(approx(detail.row_baselines[0], 35.0));

    let offset_of = |id: ItemId| detail.cells.iter().find(|x| x.id == id).unwrap().content_y_offset;
    assert!(approx(offset_of(a), 25.0), "a offset {}", offset_of(a));
    assert!(approx(offset_of(b), 0.0), "b offset {}", offset_of(b));
    assert!(approx(offset_of(c), 25.0), "c offset {}", offset_of(c));
    assert!(approx(offset_of(d), 45.0), "d offset {}", offset_of(d));
    assert!(approx(offset_of(e), 0.0), "e offset {}", offset_of(e));
}

#[test]
fn table_hostile_spans_and_nan_inputs() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table,
        border_spacing: (f32::NAN, f32::INFINITY),
        ..Default::default()
    }, CellModel::Empty);
    let r = f.add_node(Some(table), row_style(), CellModel::Empty);
    let c = f.add_node(Some(r), cell_style(), CellModel::Fixed { w: f32::NAN, h: f32::INFINITY, baseline: None });
    f.set_attr(c, "colspan", "999999");
    f.set_attr(c, "rowspan", "999999");

    let sz = layout(&mut f, table, Avail::Px(800.0), None);
    assert!(sz.w.is_finite() && sz.h.is_finite());
}

#[test]
fn table_percent_auto_and_fixed_colspan_match_chrome() {
    // Matches Chrome probe `tb2`: width 400px, 25% + auto + 25% => 100, 200, 100!
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table, width: Length::Px(400.0), ..Default::default()
    }, CellModel::Empty);
    let r = f.add_node(Some(table), row_style(), CellModel::Empty);
    let c0 = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, width: Length::Percent(25.0), ..Default::default()
    }, CellModel::Fixed { w: 20.0, h: 10.0, baseline: None });
    let c1 = f.add_node(Some(r), cell_style(), CellModel::Fixed { w: 20.0, h: 10.0, baseline: None });
    let c2 = f.add_node(Some(r), ComputedStyle {
        display: Display::TableCell, width: Length::Percent(25.0), ..Default::default()
    }, CellModel::Fixed { w: 20.0, h: 10.0, baseline: None });

    let sz = layout(&mut f, table, Avail::Px(400.0), None);
    assert!(approx(sz.w, 400.0));
    assert_rect(f.rect(c0), 0.0, 0.0, 100.0, 10.0);
    assert_rect(f.rect(c1), 100.0, 0.0, 200.0, 10.0);
    assert_rect(f.rect(c2), 300.0, 0.0, 100.0, 10.0);

    // Matches Chrome probe `tb3`: table-layout: fixed, width 400px, row 0 has colspan=2 (200px) + auto => 100, 100, 200!
    let mut f2 = TableFlow::new();
    let t2 = f2.add_node(None, ComputedStyle {
        display: Display::Table, width: Length::Px(400.0), table_fixed: true, ..Default::default()
    }, CellModel::Empty);
    let r0 = f2.add_node(Some(t2), row_style(), CellModel::Empty);
    let s0 = f2.add_node(Some(r0), ComputedStyle {
        display: Display::TableCell, width: Length::Px(200.0), ..Default::default()
    }, CellModel::Fixed { w: 10.0, h: 10.0, baseline: None });
    f2.set_attr(s0, "colspan", "2");
    let s1 = f2.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 10.0, h: 10.0, baseline: None });

    let r1 = f2.add_node(Some(t2), row_style(), CellModel::Empty);
    let a = f2.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 10.0, h: 10.0, baseline: None });
    let b = f2.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 10.0, h: 10.0, baseline: None });
    let c = f2.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 10.0, h: 10.0, baseline: None });

    layout(&mut f2, t2, Avail::Px(400.0), None);
    assert_rect(f2.rect(s0), 0.0, 0.0, 200.0, 10.0);
    assert_rect(f2.rect(s1), 200.0, 0.0, 200.0, 10.0);
    assert_rect(f2.rect(a), 0.0, 10.0, 100.0, 10.0);
    assert_rect(f2.rect(b), 100.0, 10.0, 100.0, 10.0);
    assert_rect(f2.rect(c), 200.0, 10.0, 200.0, 10.0);
}

#[test]
fn table_rowspan_zero_clamped_to_row_group_and_caption_min_width() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle { display: Display::Table, ..Default::default() }, CellModel::Empty);

    // Wide unbreakable caption (min-content = 240px) floors table width!
    let cap = f.add_node(Some(table), ComputedStyle {
        display: Display::TableCaption, ..Default::default()
    }, CellModel::Words { words: vec![240.0], space: 0.0, line_h: 20.0, ascent: 16.0 });

    let tbody = f.add_node(Some(table), ComputedStyle { display: Display::TableRowGroup, ..Default::default() }, CellModel::Empty);
    let r0 = f.add_node(Some(tbody), row_style(), CellModel::Empty);
    let span0 = f.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });
    f.set_attr(span0, "rowspan", "0"); // Spans rows 0 and 1 of tbody, MUST NOT leak into tfoot!
    f.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });

    let r1 = f.add_node(Some(tbody), row_style(), CellModel::Empty);
    let b11 = f.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 50.0, h: 30.0, baseline: None });

    let tfoot = f.add_node(Some(table), ComputedStyle { display: Display::TableFooterGroup, ..Default::default() }, CellModel::Empty);
    let fr = f.add_node(Some(tfoot), row_style(), CellModel::Empty);
    let fc0 = f.add_node(Some(fr), cell_style(), CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });

    let sz = layout(&mut f, table, Avail::Px(500.0), None);
    assert!(approx(sz.w, 240.0), "caption min-content floors table width to 240, got {}", sz.w);
    assert_rect(f.rect(cap), 0.0, 0.0, 240.0, 20.0);
    // span0 spans both tbody rows: h = 20 + 30 = 50!
    assert_rect(f.rect(span0), 0.0, 20.0, 120.0, 50.0);
    // b11 is pushed to col 1 by span0.
    assert_rect(f.rect(b11), 120.0, 40.0, 120.0, 30.0);
    // fc0 in tfoot lands in col 0 (NOT pushed to col 1 by tbody's rowspan="0"!).
    assert_rect(f.rect(fc0), 0.0, 70.0, 120.0, 20.0);
}

#[test]
fn table_anonymous_rows_and_definite_height() {
    // Direct TableCell children without a TableRow + definite table height distributes extra height.
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table, width: Length::Px(200.0), ..Default::default()
    }, CellModel::Empty);
    let c0 = f.add_node(Some(table), cell_style(), CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });
    let c1 = f.add_node(Some(table), cell_style(), CellModel::Fixed { w: 50.0, h: 20.0, baseline: None });

    let sz = layout(&mut f, table, Avail::Px(200.0), Some(100.0));
    assert!(approx(sz.w, 200.0) && approx(sz.h, 100.0));
    assert_rect(f.rect(c0), 0.0, 0.0, 100.0, 100.0);
    assert_rect(f.rect(c1), 100.0, 0.0, 100.0, 100.0);
}

#[test]
fn table_border_box_colspan_percent_and_rtl() {
    let mut f = TableFlow::new();
    let table = f.add_node(None, ComputedStyle {
        display: Display::Table, width: Length::Px(400.0), rtl: true, ..Default::default()
    }, CellModel::Empty);
    let r0 = f.add_node(Some(table), row_style(), CellModel::Empty);
    let span_pct = f.add_node(Some(r0), ComputedStyle {
        display: Display::TableCell, width: Length::Percent(60.0), ..Default::default()
    }, CellModel::Fixed { w: 20.0, h: 20.0, baseline: None });
    f.set_attr(span_pct, "colspan", "2");
    let c2 = f.add_node(Some(r0), cell_style(), CellModel::Fixed { w: 20.0, h: 20.0, baseline: None });

    let r1 = f.add_node(Some(table), row_style(), CellModel::Empty);
    let a = f.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 20.0, h: 20.0, baseline: None });
    let b = f.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 20.0, h: 20.0, baseline: None });
    let c = f.add_node(Some(r1), cell_style(), CellModel::Fixed { w: 20.0, h: 20.0, baseline: None });

    layout(&mut f, table, Avail::Px(400.0), None);
    // Cols 0 & 1 split 60% => 30% each = 120px each; col 2 gets remaining 160px.
    // In RTL: col 0 is rightmost [280..400], col 1 is [160..280], col 2 is [0..160]!
    assert_rect(f.rect(a), 280.0, 20.0, 120.0, 20.0);
    assert_rect(f.rect(b), 160.0, 20.0, 120.0, 20.0);
    assert_rect(f.rect(c), 0.0, 20.0, 160.0, 20.0);
    assert_rect(f.rect(span_pct), 160.0, 0.0, 240.0, 20.0);
    assert_rect(f.rect(c2), 0.0, 0.0, 160.0, 20.0);
}
