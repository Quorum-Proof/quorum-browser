use super::*;
use crate::flow::*;
use anvil_types::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone)]
enum ContentModel {
    /// Fixed content-box size with optional custom baseline (relative to content-box top).
    Fixed { w: f32, h: f32, baseline: Option<f32> },
    /// Word-wrapping content: list of word widths, word gap, line height, first-line ascent.
    Words { words: Vec<f32>, space: f32, line_h: f32, ascent: f32 },
    /// Nested flex/grid container whose children live in the same `FakeFlow`.
    Container,
}

struct FakeNode {
    style: Arc<ComputedStyle>,
    children: Vec<ItemId>,
    attrs: HashMap<String, String>,
    model: ContentModel,
}

struct FakeFlow {
    nodes: Vec<FakeNode>,
    placed: HashMap<ItemId, Rect>,
    measure_calls: usize,
}

impl FakeFlow {
    fn new() -> Self {
        Self { nodes: Vec::new(), placed: HashMap::new(), measure_calls: 0 }
    }

    fn add_container(&mut self, style: ComputedStyle) -> ItemId {
        let id = self.nodes.len();
        self.nodes.push(FakeNode {
            style: Arc::new(style),
            children: Vec::new(),
            attrs: HashMap::new(),
            model: ContentModel::Container,
        });
        id
    }

    fn add_fixed(&mut self, parent: ItemId, style: ComputedStyle, w: f32, h: f32) -> ItemId {
        self.add_fixed_bl(parent, style, w, h, None)
    }

    fn add_fixed_bl(
        &mut self,
        parent: ItemId,
        style: ComputedStyle,
        w: f32,
        h: f32,
        baseline: Option<f32>,
    ) -> ItemId {
        let id = self.nodes.len();
        self.nodes.push(FakeNode {
            style: Arc::new(style),
            children: Vec::new(),
            attrs: HashMap::new(),
            model: ContentModel::Fixed { w, h, baseline },
        });
        self.nodes[parent].children.push(id);
        id
    }

    fn add_words(
        &mut self,
        parent: ItemId,
        style: ComputedStyle,
        words: Vec<f32>,
        space: f32,
        line_h: f32,
        ascent: f32,
    ) -> ItemId {
        let id = self.nodes.len();
        self.nodes.push(FakeNode {
            style: Arc::new(style),
            children: Vec::new(),
            attrs: HashMap::new(),
            model: ContentModel::Words { words, space, line_h, ascent },
        });
        self.nodes[parent].children.push(id);
        id
    }

    fn attach(&mut self, parent: ItemId, child: ItemId) {
        self.nodes[parent].children.push(child);
    }

    fn rect(&self, id: ItemId) -> Rect {
        *self.placed.get(&id).unwrap_or_else(|| panic!("item {id} was not placed"))
    }
}

impl Flow for FakeFlow {
    fn style(&self, item: ItemId) -> Arc<ComputedStyle> {
        self.nodes[item].style.clone()
    }

    fn items(&self, container: ItemId) -> Vec<ItemId> {
        self.nodes[container].children.clone()
    }

    fn measure(&mut self, item: ItemId, c: Constraint) -> Measured {
        self.measure_calls += 1;
        let style = self.nodes[item].style.clone();
        let edges = BoxEdges::from_style(&style, None);
        let pb_h = edges.pb_h();
        let pb_v = edges.pb_v();
        let top_pb = edges.pad_t + edges.bdr_t;

        match self.nodes[item].model.clone() {
            ContentModel::Container => {
                let avail_w = if let Some(w) = c.width {
                    Avail::Px((w - pb_h).max(0.0))
                } else {
                    match c.avail_width {
                        Avail::Px(w) => Avail::Px((w - pb_h).max(0.0)),
                        other => other,
                    }
                };
                let inner_h = c.height.map(|h| (h - pb_v).max(0.0));
                let sz = if matches!(style.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid) {
                    // Use non-placing measurement for nested containers.
                    let saved = std::mem::take(&mut self.placed);
                    let res = layout(self, item, avail_w, inner_h);
                    self.placed = saved;
                    res
                } else {
                    Size::default()
                };
                let w = c.width.unwrap_or(sz.w + pb_h);
                let h = c.height.unwrap_or(sz.h + pb_v);
                Measured { size: Size { w, h }, baseline: None }
            }
            ContentModel::Fixed { w: cw, h: ch, baseline } => {
                let w = c.width.unwrap_or(cw + pb_h);
                let h = c.height.unwrap_or(ch + pb_v);
                let bl = baseline.map(|b| top_pb + b);
                Measured { size: Size { w, h }, baseline: bl }
            }
            ContentModel::Words { words, space, line_h, ascent } => {
                let min_word = words.iter().copied().fold(0.0_f32, f32::max);
                let max_line: f32 = words.iter().sum::<f32>() + space * words.len().saturating_sub(1) as f32;
                let content_w = if let Some(bw) = c.width {
                    (bw - pb_h).max(0.0)
                } else {
                    match c.avail_width {
                        Avail::MinContent => min_word,
                        Avail::MaxContent => max_line,
                        Avail::Px(aw) => max_line.min((aw - pb_h).max(min_word)),
                    }
                };
                let lines = wrap_lines(&words, space, content_w);
                let content_h = lines as f32 * line_h;
                let w = c.width.unwrap_or(content_w + pb_h);
                let h = c.height.unwrap_or(content_h + pb_v);
                Measured { size: Size { w, h }, baseline: Some(top_pb + ascent) }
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

fn wrap_lines(words: &[f32], space: f32, avail: f32) -> usize {
    if words.is_empty() {
        return 0;
    }
    let mut lines = 1usize;
    let mut cur = 0.0_f32;
    for (i, &w) in words.iter().enumerate() {
        if i == 0 {
            cur = w;
        } else if cur + space + w > avail + 1e-4 {
            lines += 1;
            cur = w;
        } else {
            cur += space + w;
        }
    }
    lines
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

fn flex_style() -> ComputedStyle {
    ComputedStyle { display: Display::Flex, ..Default::default() }
}

fn zero_sides() -> Sides<Length> {
    Sides { top: Length::Px(0.0), right: Length::Px(0.0), bottom: Length::Px(0.0), left: Length::Px(0.0) }
}

fn block_style() -> ComputedStyle {
    ComputedStyle { display: Display::Block, ..Default::default() }
}

fn solid(width: f32) -> Border {
    Border { width, style: BorderStyle::Solid, color: Color::BLACK }
}

// ========================== FLEXBOX TESTS ==========================

#[test]
fn flex_grow_with_min_max_clamping_and_fractional_sum() {
    let mut f = FakeFlow::new();
    let root = f.add_container(flex_style());
    // 3 items in 300px: grow 1, 1, 1, basis 0. Item A max-width 50px -> freezes at 50, B & C split remaining 250 -> 125 each.
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 1.0, flex_basis: Length::Px(0.0), max_width: Some(Length::Px(50.0)), ..Default::default()
    }, 10.0, 20.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 1.0, flex_basis: Length::Px(0.0), ..Default::default()
    }, 10.0, 20.0);
    let c = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 1.0, flex_basis: Length::Px(0.0), ..Default::default()
    }, 10.0, 20.0);

    let sz = layout(&mut f, root, Avail::Px(300.0), None);
    assert!(approx(sz.w, 300.0) && approx(sz.h, 20.0));
    assert_rect(f.rect(a), 0.0, 0.0, 50.0, 20.0);
    assert_rect(f.rect(b), 50.0, 0.0, 125.0, 20.0);
    assert_rect(f.rect(c), 175.0, 0.0, 125.0, 20.0);

    // Fractional flex-grow sum < 1.0: single item with grow 0.25 in 200px, basis 100px -> gets 100 + 0.25*100 = 125px!
    let mut f2 = FakeFlow::new();
    let r2 = f2.add_container(flex_style());
    let x = f2.add_fixed(r2, ComputedStyle {
        display: Display::Block, flex_grow: 0.25, flex_basis: Length::Px(100.0), ..Default::default()
    }, 0.0, 10.0);
    layout(&mut f2, r2, Avail::Px(200.0), None);
    assert_rect(f2.rect(x), 0.0, 0.0, 125.0, 10.0);
}

#[test]
fn flex_shrink_scaled_by_inner_basis_and_border_box() {
    let mut f = FakeFlow::new();
    let root = f.add_container(flex_style());
    // Container 200px. Item A: border-box 150px with 50px horiz padding => inner basis = 100px, shrink 1 -> scaled = 100.
    // Item B: content-box 150px with 0 padding => inner basis = 150px, shrink 1 -> scaled = 150.
    // Total outer = 300px, overflow = -100px.
    // A loses 100 * (100/250) = 40px => inner 60px + 50px pad = 110px border-box!
    // B loses 100 * (150/250) = 60px => inner 90px = 90px border-box!
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        box_sizing: BoxSizing::BorderBox,
        width: Length::Px(150.0),
        min_width: Length::Px(0.0),
        padding: Sides { left: Length::Px(25.0), right: Length::Px(25.0), top: Length::Px(0.0), bottom: Length::Px(0.0) },
        flex_shrink: 1.0,
        ..Default::default()
    }, 0.0, 20.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(150.0),
        min_width: Length::Px(0.0),
        flex_shrink: 1.0,
        ..Default::default()
    }, 0.0, 20.0);

    layout(&mut f, root, Avail::Px(200.0), None);
    assert_rect(f.rect(a), 0.0, 0.0, 110.0, 20.0);
    assert_rect(f.rect(b), 110.0, 0.0, 90.0, 20.0);
}

#[test]
fn flex_auto_minimum_size_and_overflow_hidden() {
    let mut f = FakeFlow::new();
    let root = f.add_container(flex_style());
    // Item A has words [80, 40] -> min-content 80, max-content 130. overflow: visible -> auto min = 80!
    // Item B has words [80, 40] -> overflow: hidden -> auto min = 0!
    // Container 100px: A cannot shrink below 80, so A freezes at 80 and B shrinks to 20!
    let a = f.add_words(root, block_style(), vec![80.0, 40.0], 10.0, 20.0, 16.0);
    let b = f.add_words(root, ComputedStyle {
        display: Display::Block, overflow_x: Overflow::Hidden, ..Default::default()
    }, vec![80.0, 40.0], 10.0, 20.0, 16.0);

    layout(&mut f, root, Avail::Px(100.0), None);
    assert!(approx(f.rect(a).w, 80.0), "got {:?}", f.rect(a));
    assert!(approx(f.rect(b).w, 20.0), "got {:?}", f.rect(b));
}

#[test]
fn flex_wrap_align_content_and_gaps() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Length::Px(10.0),
        row_gap: Length::Px(20.0),
        align_content: Align::SpaceBetween,
        ..Default::default()
    });
    // Container 210x200. Items 100x30 each. Line 1 fits 2 items (100+10+100 = 210). Line 2 has 1 item (100x30).
    // Free cross = 200 - (30 + 20 + 30) = 120 -> SpaceBetween puts line 1 at y=0, line 2 at y=170!
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(f.add_fixed(root, ComputedStyle {
            display: Display::Block, width: Length::Px(100.0), height: Length::Px(30.0), ..Default::default()
        }, 0.0, 0.0));
    }
    let sz = layout(&mut f, root, Avail::Px(210.0), Some(200.0));
    assert!(approx(sz.w, 210.0) && approx(sz.h, 200.0));
    assert_rect(f.rect(ids[0]), 0.0, 0.0, 100.0, 30.0);
    assert_rect(f.rect(ids[1]), 110.0, 0.0, 100.0, 30.0);
    assert_rect(f.rect(ids[2]), 0.0, 170.0, 100.0, 30.0);
}

#[test]
fn flex_order_reverse_directions_and_start_vs_flex_start() {
    // Matches Chrome probe `t5`: flex-direction: row-reverse; justify-content: start; width: 300px
    // A (w=50, margin-left=10), B (w=80) => B at x=0, A at x=90!
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::RowReverse,
        justify_content: Align::Start,
        ..Default::default()
    });
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(50.0),
        height: Length::Px(10.0),
        margin: Sides { left: Length::Px(10.0), ..zero_sides() },
        order: 1,
        ..Default::default()
    }, 0.0, 0.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(80.0),
        height: Length::Px(10.0),
        order: 2,
        ..Default::default()
    }, 0.0, 0.0);
    // Add an item with lower order (-1) to verify stable `order` sorting puts it first in RowReverse (rightmost)!
    let c = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(20.0),
        height: Length::Px(10.0),
        order: -1,
        ..Default::default()
    }, 0.0, 0.0);

    layout(&mut f, root, Avail::Px(300.0), None);
    // In RowReverse with justify-content: start (left-packed): order is [c, a, b] from right to left =>
    // left-to-right physical: b (0..80), 10px margin-left of a, a (90..140), c (140..160)!
    assert_rect(f.rect(b), 0.0, 0.0, 80.0, 10.0);
    assert_rect(f.rect(a), 90.0, 0.0, 50.0, 10.0);
    assert_rect(f.rect(c), 140.0, 0.0, 20.0, 10.0);
}

#[test]
fn flex_baseline_alignment_and_line_height() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        align_items: Align::Baseline,
        ..Default::default()
    });
    // Item A: height 40, baseline 10 (ascent=10, descent=30).
    // Item B: height 45, baseline 35 (ascent=35, descent=10).
    // Max ascent = 35, max descent = 30 => line cross size = 65!
    // Item A placed at y = 35 - 10 = 25; Item B placed at y = 35 - 35 = 0!
    let a = f.add_fixed_bl(root, ComputedStyle {
        display: Display::Block, width: Length::Px(50.0), height: Length::Px(40.0), ..Default::default()
    }, 50.0, 40.0, Some(10.0));
    let b = f.add_fixed_bl(root, ComputedStyle {
        display: Display::Block, width: Length::Px(50.0), height: Length::Px(45.0), ..Default::default()
    }, 50.0, 45.0, Some(35.0));

    let sz = layout(&mut f, root, Avail::Px(200.0), None);
    assert!(approx(sz.h, 65.0), "expected 65, got {}", sz.h);
    assert_rect(f.rect(a), 0.0, 25.0, 50.0, 40.0);
    assert_rect(f.rect(b), 50.0, 0.0, 50.0, 45.0);
}

#[test]
fn flex_auto_margins_main_and_cross() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        justify_content: Align::FlexEnd, // Must be overridden by auto main margins!
        ..Default::default()
    });
    // Item A: 50x20, margin-right: auto, margin-top: auto, margin-bottom: auto.
    // Item B: 50x20, no auto margins.
    // Container 300x100 => A at (0, 40), B pushed to right edge (250, 0) (stretched to h=100? B has fixed h=20 so y=0).
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(50.0),
        height: Length::Px(20.0),
        margin: Sides { right: Length::Auto, top: Length::Auto, bottom: Length::Auto, left: Length::Px(0.0) },
        ..Default::default()
    }, 0.0, 0.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(50.0),
        height: Length::Px(20.0),
        ..Default::default()
    }, 0.0, 0.0);

    layout(&mut f, root, Avail::Px(300.0), Some(100.0));
    assert_rect(f.rect(a), 0.0, 40.0, 50.0, 20.0);
    assert_rect(f.rect(b), 250.0, 0.0, 50.0, 20.0);
}

#[test]
fn flex_column_definite_and_indefinite_height_and_percent_basis() {
    // Definite height column with percent basis + flex-grow.
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        row_gap: Length::Px(10.0),
        ..Default::default()
    });
    // 25% of 200 = 50px; B grows to fill remaining 200 - 50 - 10 = 140px.
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_basis: Length::Percent(25.0), ..Default::default()
    }, 40.0, 10.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 1.0, flex_basis: Length::Px(0.0), ..Default::default()
    }, 40.0, 10.0);

    let sz = layout(&mut f, root, Avail::Px(150.0), Some(200.0));
    assert!(approx(sz.w, 150.0) && approx(sz.h, 200.0));
    // Both stretch cross-axis (width) to 150px.
    assert_rect(f.rect(a), 0.0, 0.0, 150.0, 50.0);
    assert_rect(f.rect(b), 0.0, 60.0, 150.0, 140.0);

    // Indefinite height column: text wraps at stretched container width (100px)!
    // Words [60, 60, 60] with space 10, line_h 20 -> in 100px width wraps to 3 lines = 60px tall!
    let mut f2 = FakeFlow::new();
    let r2 = f2.add_container(ComputedStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        ..Default::default()
    });
    let w_item = f2.add_words(r2, block_style(), vec![60.0, 60.0, 60.0], 10.0, 20.0, 16.0);
    let sz2 = layout(&mut f2, r2, Avail::Px(100.0), None);
    assert!(approx(sz2.h, 60.0), "got {:?}", sz2);
    assert_rect(f2.rect(w_item), 0.0, 0.0, 100.0, 60.0);
}

#[test]
fn flex_intrinsic_sizing_min_and_max_content() {
    // Matches Chrome probe `t1` + wrapping min-content vs nowrap min-content.
    let mut f = FakeFlow::new();
    let nowrap = f.add_container(ComputedStyle {
        display: Display::InlineFlex,
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    f.add_words(nowrap, block_style(), vec![40.0, 50.0], 10.0, 20.0, 16.0); // min=50, max=100
    f.add_words(nowrap, block_style(), vec![60.0, 30.0], 10.0, 20.0, 16.0); // min=60, max=100

    let min_sz = layout(&mut f, nowrap, Avail::MinContent, None);
    let max_sz = layout(&mut f, nowrap, Avail::MaxContent, None);
    assert!(approx(min_sz.w, 120.0), "nowrap min_w = 50+60+10 = 120, got {}", min_sz.w);
    assert!(approx(max_sz.w, 210.0), "nowrap max_w = 100+100+10 = 210, got {}", max_sz.w);
    // Intrinsic queries must NOT call flow.place!
    assert!(f.placed.is_empty());

    // Wrap row flex: MinContent is max item min-content (60), MaxContent is still sum + gap (210)!
    let mut f2 = FakeFlow::new();
    let wrap = f2.add_container(ComputedStyle {
        display: Display::InlineFlex,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    f2.add_words(wrap, block_style(), vec![40.0, 50.0], 10.0, 20.0, 16.0);
    f2.add_words(wrap, block_style(), vec![60.0, 30.0], 10.0, 20.0, 16.0);
    assert!(approx(layout(&mut f2, wrap, Avail::MinContent, None).w, 60.0));
    assert!(approx(layout(&mut f2, wrap, Avail::MaxContent, None).w, 210.0));

    // Chrome probe `t1`: two flex:1 0 0px items of 50px and 100px => MaxContent = 150px.
    let mut f3 = FakeFlow::new();
    let t1 = f3.add_container(ComputedStyle { display: Display::InlineFlex, ..Default::default() });
    f3.add_fixed(t1, ComputedStyle {
        display: Display::Block, flex_grow: 1.0, flex_shrink: 0.0, flex_basis: Length::Px(0.0), ..Default::default()
    }, 50.0, 10.0);
    f3.add_fixed(t1, ComputedStyle {
        display: Display::Block, flex_grow: 1.0, flex_shrink: 0.0, flex_basis: Length::Px(0.0), ..Default::default()
    }, 100.0, 10.0);
    assert!(approx(layout(&mut f3, t1, Avail::MaxContent, None).w, 150.0));
}

#[test]
fn flex_wrap_reverse_and_column_reverse() {
    // Container 200x100. Two 60x60 items wrap into 2 columns (since 60+60 > 100).
    // ColumnReverse: starts at bottom (y = 100 - 60 = 40).
    // WrapReverse on Column with align-content: FlexStart: cross-start is RIGHT (col 0 at x = 140, col 1 at x = 80).
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::ColumnReverse,
        flex_wrap: FlexWrap::WrapReverse,
        align_content: Align::FlexStart,
        ..Default::default()
    });
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, width: Length::Px(60.0), height: Length::Px(60.0), ..Default::default()
    }, 0.0, 0.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block, width: Length::Px(60.0), height: Length::Px(60.0), ..Default::default()
    }, 0.0, 0.0);
    layout(&mut f, root, Avail::Px(200.0), Some(100.0));
    assert_rect(f.rect(a), 140.0, 40.0, 60.0, 60.0);
    assert_rect(f.rect(b), 80.0, 40.0, 60.0, 60.0);
}

// ========================== GRID TESTS ==========================

#[test]
fn grid_fr_minmax_and_indefinite_row_height() {
    // Matches Chrome probe `t2`: grid-template-rows: minmax(50px, 100px) with auto height => 100px!
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Fr(1.0)),
            GridTrack::One(Track::Fr(2.0)),
        ],
        grid_rows: vec![GridTrack::One(Track::MinMaxPx(50.0, 100.0))],
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    // Width 420, 2 gaps of 10 = 20, col0 = 100 => 300px split 1fr : 2fr = 100px, 200px!
    let a = f.add_fixed(root, ComputedStyle { display: Display::Block, height: Length::Px(20.0), ..Default::default() }, 0.0, 0.0);
    let b = f.add_fixed(root, ComputedStyle { display: Display::Block, height: Length::Px(20.0), ..Default::default() }, 0.0, 0.0);
    let c = f.add_fixed(root, ComputedStyle { display: Display::Block, height: Length::Px(20.0), ..Default::default() }, 0.0, 0.0);

    let sz = layout(&mut f, root, Avail::Px(420.0), None);
    assert!(approx(sz.h, 100.0), "minmax(50,100) row should maximize to 100, got {}", sz.h);
    assert_rect(f.rect(a), 0.0, 0.0, 100.0, 20.0);
    assert_rect(f.rect(b), 110.0, 0.0, 100.0, 20.0);
    assert_rect(f.rect(c), 220.0, 0.0, 200.0, 20.0);
}

#[test]
fn grid_repeat_auto_fill_and_auto_fit_gap_collapse() {
    // Matches Chrome probes `t3` & `t3_gap`: repeat(auto-fit, 100px), column-gap: 10px, width 450px.
    // Item 1 at col 1, Item 2 at col 3 (col 2 collapsed) => col 3 starts at x=110 (single collapsed gap)!
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::AutoFit(vec![Track::Px(100.0)])],
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, grid_column: (GridLine::Line(1), GridLine::Auto), ..Default::default()
    }, 0.0, 20.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block, grid_column: (GridLine::Line(3), GridLine::Auto), ..Default::default()
    }, 0.0, 20.0);

    layout(&mut f, root, Avail::Px(450.0), None);
    assert_rect(f.rect(a), 0.0, 0.0, 100.0, 20.0);
    assert_rect(f.rect(b), 110.0, 0.0, 100.0, 20.0);

    // Same setup with AutoFill: empty col 2 does NOT collapse, so col 3 starts at x = 100+10+100+10 = 220!
    let mut f2 = FakeFlow::new();
    let r2 = f2.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::AutoFill(vec![Track::Px(100.0)])],
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    let a2 = f2.add_fixed(r2, ComputedStyle {
        display: Display::Block, grid_column: (GridLine::Line(1), GridLine::Auto), ..Default::default()
    }, 0.0, 20.0);
    let b2 = f2.add_fixed(r2, ComputedStyle {
        display: Display::Block, grid_column: (GridLine::Line(3), GridLine::Auto), ..Default::default()
    }, 0.0, 20.0);
    layout(&mut f2, r2, Avail::Px(450.0), None);
    assert_rect(f2.rect(a2), 0.0, 0.0, 100.0, 20.0);
    assert_rect(f2.rect(b2), 220.0, 0.0, 100.0, 20.0);
}

#[test]
fn grid_fit_content_matches_chrome() {
    // Matches Chrome probe `t6`: fit-content(150px) x 3 with [min=120,max=200], [min=80,max=120], [min=180,max=180].
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::InlineGrid,
        grid_columns: vec![
            GridTrack::One(Track::FitContent(150.0)),
            GridTrack::One(Track::FitContent(150.0)),
            GridTrack::One(Track::FitContent(150.0)),
        ],
        ..Default::default()
    });
    let a = f.add_words(root, block_style(), vec![80.0, 120.0], 0.0, 10.0, 8.0);
    let b = f.add_words(root, block_style(), vec![80.0, 40.0], 0.0, 10.0, 8.0);
    let c = f.add_words(root, block_style(), vec![180.0], 0.0, 10.0, 8.0);

    let max_sz = layout(&mut f, root, Avail::MaxContent, None);
    assert!(approx(max_sz.w, 450.0), "expected 150+120+180 = 450, got {}", max_sz.w);
    let min_sz = layout(&mut f, root, Avail::MinContent, None);
    assert!(approx(min_sz.w, 380.0), "expected 120+80+180 = 380, got {}", min_sz.w);

    layout(&mut f, root, Avail::Px(450.0), None);
    assert!(approx(f.rect(a).w, 150.0));
    assert!(approx(f.rect(b).w, 120.0));
    assert!(approx(f.rect(c).w, 180.0));
}

#[test]
fn grid_named_areas_and_explicit_named_lines() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Px(100.0)), GridTrack::One(Track::Px(200.0))],
        grid_rows: vec![GridTrack::One(Track::Px(40.0)), GridTrack::One(Track::Px(60.0))],
        grid_areas: vec![
            vec!["header".into(), "header".into()],
            vec!["nav".into(), "main".into()],
        ],
        grid_column_lines: vec![(1, "left-edge".into()), (2, "split".into()), (3, "right-edge".into())],
        ..Default::default()
    });
    let header = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        grid_row: (GridLine::Named("header".into()), GridLine::Auto),
        grid_column: (GridLine::Named("header".into()), GridLine::Auto),
        ..Default::default()
    }, 0.0, 0.0);
    let nav = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        grid_row: (GridLine::Named("nav-start".into()), GridLine::Named("nav-end".into())),
        grid_column: (GridLine::Named("left-edge".into()), GridLine::Named("split".into())),
        ..Default::default()
    }, 0.0, 0.0);
    let main = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        grid_row: (GridLine::Named("main".into()), GridLine::Named("main".into())),
        grid_column: (GridLine::Named("split".into()), GridLine::Named("right-edge".into())),
        ..Default::default()
    }, 0.0, 0.0);

    layout(&mut f, root, Avail::Px(300.0), None);
    assert_rect(f.rect(header), 0.0, 0.0, 300.0, 40.0);
    assert_rect(f.rect(nav), 0.0, 40.0, 100.0, 60.0);
    assert_rect(f.rect(main), 100.0, 40.0, 200.0, 60.0);
}

#[test]
fn grid_sparse_vs_dense_and_column_flow() {
    // 3 columns of 100px. Item 1: span 1 (at 0,0). Item 2: span 3 (wraps to row 1!). Item 3: span 1.
    // Sparse: Item 3 goes to (2, 0). Dense: Item 3 backfills (0, 1)!
    for dense in [false, true] {
        let mut f = FakeFlow::new();
        let root = f.add_container(ComputedStyle {
            display: Display::Grid,
            grid_columns: vec![GridTrack::Repeat(3, vec![Track::Px(100.0)])],
            grid_auto_rows: vec![Track::Px(50.0)],
            grid_auto_flow_dense: dense,
            ..Default::default()
        });
        let i1 = f.add_fixed(root, block_style(), 0.0, 0.0);
        let i2 = f.add_fixed(root, ComputedStyle {
            display: Display::Block, grid_column: (GridLine::Auto, GridLine::Span(3)), ..Default::default()
        }, 0.0, 0.0);
        let i3 = f.add_fixed(root, block_style(), 0.0, 0.0);

        layout(&mut f, root, Avail::Px(300.0), None);
        assert_rect(f.rect(i1), 0.0, 0.0, 100.0, 50.0);
        assert_rect(f.rect(i2), 0.0, 50.0, 300.0, 50.0);
        if dense {
            assert_rect(f.rect(i3), 100.0, 0.0, 100.0, 50.0);
        } else {
            assert_rect(f.rect(i3), 0.0, 100.0, 100.0, 50.0);
        }
    }

    // Column auto-flow: 2 explicit rows of 40px, implicit auto-columns cycle [60px, 80px].
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_rows: vec![GridTrack::Repeat(2, vec![Track::Px(40.0)])],
        grid_auto_columns: vec![Track::Px(60.0), Track::Px(80.0)],
        grid_auto_flow_column: true,
        ..Default::default()
    });
    let a = f.add_fixed(root, block_style(), 0.0, 0.0); // (r=0, c=0)
    let b = f.add_fixed(root, block_style(), 0.0, 0.0); // (r=1, c=0)
    let c = f.add_fixed(root, block_style(), 0.0, 0.0); // (r=0, c=1)
    layout(&mut f, root, Avail::Px(200.0), Some(80.0));
    assert_rect(f.rect(a), 0.0, 0.0, 60.0, 40.0);
    assert_rect(f.rect(b), 0.0, 40.0, 60.0, 40.0);
    assert_rect(f.rect(c), 60.0, 0.0, 80.0, 40.0);
}

#[test]
fn grid_intrinsic_track_sizing_with_spanning_items() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::InlineGrid,
        grid_columns: vec![GridTrack::One(Track::Auto), GridTrack::One(Track::Auto)],
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    // Row 0: col 0 has 30px item, col 1 has 50px item.
    // Row 1: spanning item across col 0..2 has min=max=150px.
    // Spanned gap = 10 -> needed col sum = 140. Existing sum = 30+50 = 80 -> deficit 60 split equally (+30 each) => 60, 80!
    let a = f.add_fixed(root, block_style(), 30.0, 20.0);
    let b = f.add_fixed(root, block_style(), 50.0, 20.0);
    let span = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        grid_column: (GridLine::Line(1), GridLine::Span(2)),
        ..Default::default()
    }, 150.0, 20.0);

    let max_sz = layout(&mut f, root, Avail::MaxContent, None);
    assert!(approx(max_sz.w, 150.0), "got {}", max_sz.w);
    layout(&mut f, root, Avail::Px(150.0), None);
    assert_rect(f.rect(a), 0.0, 0.0, 60.0, 20.0);
    assert_rect(f.rect(b), 70.0, 0.0, 80.0, 20.0);
    assert_rect(f.rect(span), 0.0, 20.0, 150.0, 20.0);
}

#[test]
fn grid_alignment_and_auto_margins() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Px(100.0)), GridTrack::One(Track::Px(100.0))],
        grid_rows: vec![GridTrack::One(Track::Px(80.0))],
        justify_content: Align::Center,
        align_content: Align::End,
        justify_items: Align::Center,
        align_items: Align::End,
        ..Default::default()
    });
    // Container 400x200 => tracks horizontally at x=[100..300], vertically at y=[120..200].
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, width: Length::Px(40.0), height: Length::Px(20.0), ..Default::default()
    }, 0.0, 0.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        width: Length::Px(40.0),
        height: Length::Px(20.0),
        justify_self: Align::Start,
        margin: Sides { left: Length::Auto, right: Length::Px(0.0), top: Length::Auto, bottom: Length::Auto },
        ..Default::default()
    }, 0.0, 0.0);

    layout(&mut f, root, Avail::Px(400.0), Some(200.0));
    // a in area (100, 120, 100, 80) centered horizontally (+30 => 130), end vertically (+60 => 180).
    assert_rect(f.rect(a), 130.0, 180.0, 40.0, 20.0);
    // b in area (200, 120, 100, 80): margin-left: auto pushes to right (+60 => 260); margin-top/bottom auto centers (+30 => 150).
    assert_rect(f.rect(b), 260.0, 150.0, 40.0, 20.0);
}

#[test]
fn grid_1000_items_fast_and_accurate() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::Repeat(10, vec![Track::Fr(1.0)])],
        grid_auto_rows: vec![Track::Px(24.0)],
        column_gap: Length::Px(4.0),
        row_gap: Length::Px(4.0),
        ..Default::default()
    });
    let mut ids = Vec::with_capacity(1000);
    for _ in 0..1000 {
        ids.push(f.add_fixed(root, ComputedStyle {
            display: Display::Block,
            min_width: Length::Px(0.0),
            ..Default::default()
        }, 0.0, 24.0));
    }

    let t0 = Instant::now();
    // 10 cols + 9*4 = 36 gaps => 1036px => each col = 100px!
    let sz = layout(&mut f, root, Avail::Px(1036.0), None);
    let elapsed = t0.elapsed();

    // 100 rows * 24 + 99 * 4 = 2400 + 396 = 2796px!
    assert!(approx(sz.w, 1036.0) && approx(sz.h, 2796.0), "got {:?}", sz);
    assert_rect(f.rect(ids[0]), 0.0, 0.0, 100.0, 24.0);
    assert_rect(f.rect(ids[9]), 936.0, 0.0, 100.0, 24.0);
    assert_rect(f.rect(ids[999]), 936.0, 99.0 * 28.0, 100.0, 24.0);
    eprintln!("1000 sparse grid items: {:?}", elapsed);
    #[cfg(not(debug_assertions))]
    assert!(elapsed.as_millis() < 15, "1000 grid items took {:?} in release", elapsed);
    #[cfg(debug_assertions)]
    assert!(elapsed.as_millis() < 500, "1000 grid items took {:?} in debug", elapsed);
}

#[test]
fn hostile_inputs_flex_and_grid_do_not_panic_or_blow_memory() {
    // Hostile Grid: Repeat(65535), AutoFill(Px(0)), Span(65535), Line(32000), Line(-32000), NaN/Inf.
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![
            GridTrack::Repeat(u16::MAX, vec![Track::Px(10.0)]),
            GridTrack::AutoFill(vec![Track::Px(0.0)]),
        ],
        column_gap: Length::Px(f32::NAN),
        row_gap: Length::Px(f32::INFINITY),
        ..Default::default()
    });
    f.add_fixed(root, ComputedStyle {
        display: Display::Block,
        grid_column: (GridLine::Line(i16::MAX), GridLine::Span(u16::MAX)),
        grid_row: (GridLine::Line(i16::MIN), GridLine::Line(0)),
        width: Length::Px(f32::NAN),
        ..Default::default()
    }, f32::INFINITY, f32::NAN);

    let sz = layout(&mut f, root, Avail::Px(1000.0), None);
    assert!(sz.w.is_finite() && sz.h.is_finite());

    // Hostile Flex: NaN/Inf grow, shrink, basis, margins, negative sizes.
    let mut f2 = FakeFlow::new();
    let flex = f2.add_container(ComputedStyle {
        display: Display::Flex,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Length::Px(-50.0),
        ..Default::default()
    });
    let bad = f2.add_fixed(flex, ComputedStyle {
        display: Display::Block,
        flex_grow: f32::NAN,
        flex_shrink: f32::INFINITY,
        flex_basis: Length::Px(f32::NEG_INFINITY),
        margin: Sides { left: Length::Px(f32::NAN), right: Length::Px(f32::INFINITY), top: Length::Px(-1e30), bottom: Length::Px(0.0) },
        border: Sides { left: solid(f32::NAN), right: solid(-10.0), top: solid(0.0), bottom: solid(0.0) },
        ..Default::default()
    }, f32::NAN, f32::INFINITY);
    let sz2 = layout(&mut f2, flex, Avail::Px(f32::NAN), Some(f32::INFINITY));
    assert!(sz2.w.is_finite() && sz2.h.is_finite());
    let r = f2.rect(bad);
    assert!(r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite());
}

#[test]
fn nested_flex_inside_grid_intrinsic_sizing() {
    let mut f = FakeFlow::new();
    let grid = f.add_container(ComputedStyle {
        display: Display::InlineGrid,
        grid_columns: vec![GridTrack::One(Track::Auto), GridTrack::One(Track::Auto)],
        column_gap: Length::Px(10.0),
        ..Default::default()
    });
    let inner_flex = f.add_container(ComputedStyle {
        display: Display::Flex,
        column_gap: Length::Px(5.0),
        ..Default::default()
    });
    f.attach(grid, inner_flex);
    f.add_words(inner_flex, block_style(), vec![30.0, 40.0], 10.0, 20.0, 16.0); // min=40, max=80
    f.add_words(inner_flex, block_style(), vec![20.0, 25.0], 10.0, 20.0, 16.0); // min=25, max=55
    // inner_flex min_w = 40+25+5 = 70, max_w = 80+55+5 = 140.
    f.add_fixed(grid, block_style(), 60.0, 20.0);

    let min_sz = layout(&mut f, grid, Avail::MinContent, None);
    let max_sz = layout(&mut f, grid, Avail::MaxContent, None);
    assert!(approx(min_sz.w, 140.0), "70 + 10 + 60 = 140, got {}", min_sz.w);
    assert!(approx(max_sz.w, 210.0), "140 + 10 + 60 = 210, got {}", max_sz.w);
}

#[test]
fn flex_shrink_multi_round_freeze_matches_chrome() {
    // Matches Chrome probe `fl1`: width 200, A(0 1 150px, min 120), B(0 2 100px), C(0 1 100px)
    // => A=120, B=20, C=60!
    let mut f = FakeFlow::new();
    let root = f.add_container(flex_style());
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 0.0, flex_shrink: 1.0, flex_basis: Length::Px(150.0), min_width: Length::Px(120.0), ..Default::default()
    }, 0.0, 10.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 0.0, flex_shrink: 2.0, flex_basis: Length::Px(100.0), min_width: Length::Px(0.0), ..Default::default()
    }, 0.0, 10.0);
    let c = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_grow: 0.0, flex_shrink: 1.0, flex_basis: Length::Px(100.0), min_width: Length::Px(0.0), ..Default::default()
    }, 0.0, 10.0);

    layout(&mut f, root, Avail::Px(200.0), None);
    assert_rect(f.rect(a), 0.0, 0.0, 120.0, 10.0);
    assert_rect(f.rect(b), 120.0, 0.0, 20.0, 10.0);
    assert_rect(f.rect(c), 140.0, 0.0, 60.0, 10.0);
}

#[test]
fn flex_column_wrap_space_around_matches_chrome() {
    // Matches Chrome probe `fl2`: 300x100 column wrap, align-content: space-around, two 50x60 items
    // => a at (50, 0), b at (200, 0)!
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        flex_wrap: FlexWrap::Wrap,
        align_content: Align::SpaceAround,
        ..Default::default()
    });
    let a = f.add_fixed(root, ComputedStyle {
        display: Display::Block, width: Length::Px(50.0), height: Length::Px(60.0), ..Default::default()
    }, 0.0, 0.0);
    let b = f.add_fixed(root, ComputedStyle {
        display: Display::Block, width: Length::Px(50.0), height: Length::Px(60.0), ..Default::default()
    }, 0.0, 0.0);

    let sz = layout(&mut f, root, Avail::Px(300.0), Some(100.0));
    assert!(approx(sz.w, 300.0) && approx(sz.h, 100.0));
    assert_rect(f.rect(a), 50.0, 0.0, 50.0, 60.0);
    assert_rect(f.rect(b), 200.0, 0.0, 50.0, 60.0);
}

#[test]
fn flex_justify_content_all_modes_and_overflow_fallback() {
    let cases = [
        (Align::FlexStart, 0.0, 50.0),
        (Align::FlexEnd, 200.0, 250.0),
        (Align::Center, 100.0, 150.0),
        (Align::SpaceBetween, 0.0, 250.0),
        (Align::SpaceAround, 50.0, 200.0),
        (Align::SpaceEvenly, 200.0 / 3.0, 50.0 + 400.0 / 3.0),
    ];
    for (jc, exp_a, exp_b) in cases {
        let mut f = FakeFlow::new();
        let root = f.add_container(ComputedStyle {
            display: Display::Flex, justify_content: jc, ..Default::default()
        });
        let a = f.add_fixed(root, ComputedStyle { display: Display::Block, width: Length::Px(50.0), height: Length::Px(10.0), ..Default::default() }, 0.0, 0.0);
        let b = f.add_fixed(root, ComputedStyle { display: Display::Block, width: Length::Px(50.0), height: Length::Px(10.0), ..Default::default() }, 0.0, 0.0);
        layout(&mut f, root, Avail::Px(300.0), None);
        assert!(approx(f.rect(a).x, exp_a), "{jc:?}: a.x got {}, exp {exp_a}", f.rect(a).x);
        assert!(approx(f.rect(b).x, exp_b), "{jc:?}: b.x got {}, exp {exp_b}", f.rect(b).x);
    }

    // Negative free space with flex-shrink: 0: SpaceAround & SpaceEvenly fall back to Center (-25), SpaceBetween to FlexStart (0).
    for (jc, exp_a) in [(Align::SpaceBetween, 0.0), (Align::SpaceAround, -25.0), (Align::SpaceEvenly, -25.0)] {
        let mut f = FakeFlow::new();
        let root = f.add_container(ComputedStyle {
            display: Display::Flex, justify_content: jc, ..Default::default()
        });
        let a = f.add_fixed(root, ComputedStyle {
            display: Display::Block, width: Length::Px(150.0), height: Length::Px(10.0), flex_shrink: 0.0, ..Default::default()
        }, 0.0, 0.0);
        layout(&mut f, root, Avail::Px(100.0), None);
        assert!(approx(f.rect(a).x, exp_a), "overflow {jc:?}: got {}, exp {exp_a}", f.rect(a).x);
    }
}

#[test]
fn flex_content_basis_calc_aspect_ratio_and_column_min_height() {
    // Flex-basis: MinContent, MaxContent, Calc(20px + 25%), and aspect_ratio transferred auto min size.
    let mut f = FakeFlow::new();
    let root = f.add_container(flex_style());
    let a = f.add_words(root, ComputedStyle {
        display: Display::Block, flex_basis: Length::MinContent, flex_shrink: 0.0, ..Default::default()
    }, vec![30.0, 50.0], 10.0, 20.0, 16.0); // min=50
    let b = f.add_words(root, ComputedStyle {
        display: Display::Block, flex_basis: Length::MaxContent, flex_shrink: 0.0, ..Default::default()
    }, vec![30.0, 50.0], 10.0, 20.0, 16.0); // max=90
    let c = f.add_fixed(root, ComputedStyle {
        display: Display::Block, flex_basis: Length::Calc(20.0, 25.0), flex_shrink: 0.0, ..Default::default()
    }, 0.0, 20.0); // 20 + 0.25*400 = 120

    layout(&mut f, root, Avail::Px(400.0), None);
    assert!(approx(f.rect(a).w, 50.0));
    assert!(approx(f.rect(b).w, 90.0));
    assert!(approx(f.rect(c).w, 120.0));

    // Indefinite column flex with min-height: 200px causes flex-grow item to fill 200px!
    let mut f2 = FakeFlow::new();
    let col = f2.add_container(ComputedStyle {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        min_height: Length::Px(200.0),
        ..Default::default()
    });
    let top = f2.add_fixed(col, ComputedStyle { display: Display::Block, height: Length::Px(40.0), ..Default::default() }, 0.0, 0.0);
    let fill = f2.add_fixed(col, ComputedStyle { display: Display::Block, flex_grow: 1.0, flex_basis: Length::Px(0.0), ..Default::default() }, 0.0, 0.0);
    let sz = layout(&mut f2, col, Avail::Px(100.0), None);
    assert!(approx(sz.h, 200.0), "got {}", sz.h);
    assert_rect(f2.rect(top), 0.0, 0.0, 100.0, 40.0);
    assert_rect(f2.rect(fill), 0.0, 40.0, 100.0, 160.0);
}

#[test]
fn grid_fr_indefinite_and_spanning_flex_matches_chrome() {
    // Chrome probe `g1`: inline-grid 1fr 2fr, 60px & 80px => 180px (60 + 120).
    let mut f = FakeFlow::new();
    let g1 = f.add_container(ComputedStyle {
        display: Display::InlineGrid,
        grid_columns: vec![GridTrack::One(Track::Fr(1.0)), GridTrack::One(Track::Fr(2.0))],
        ..Default::default()
    });
    f.add_fixed(g1, block_style(), 60.0, 10.0);
    f.add_fixed(g1, block_style(), 80.0, 10.0);
    assert!(approx(layout(&mut f, g1, Avail::MaxContent, None).w, 180.0));

    // Chrome probe `g3`: 300px grid, `100px 1fr 1fr`, spanning item col 1..3 with min-width:auto and 220px content
    // => automatic min size is 0 for multi-track flex span => col widths 100, 100, 100 (g3_s = 200, g3_b = 100)!
    let mut f2 = FakeFlow::new();
    let g3 = f2.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Fr(1.0)),
            GridTrack::One(Track::Fr(1.0)),
        ],
        ..Default::default()
    });
    let g3_s = f2.add_fixed(g3, ComputedStyle {
        display: Display::Block, grid_column: (GridLine::Line(1), GridLine::Span(2)), ..Default::default()
    }, 220.0, 10.0);
    let g3_b = f2.add_fixed(g3, block_style(), 10.0, 10.0);
    layout(&mut f2, g3, Avail::Px(300.0), None);
    assert_rect(f2.rect(g3_s), 0.0, 0.0, 200.0, 10.0);
    assert_rect(f2.rect(g3_b), 200.0, 0.0, 100.0, 10.0);

    // Chrome probe `g3a`: same with EXPLICIT min-width: 220px => g3a_s = 220, g3a_b = 80!
    let mut f3 = FakeFlow::new();
    let g3a = f3.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![
            GridTrack::One(Track::Px(100.0)),
            GridTrack::One(Track::Fr(1.0)),
            GridTrack::One(Track::Fr(1.0)),
        ],
        ..Default::default()
    });
    let g3a_s = f3.add_fixed(g3a, ComputedStyle {
        display: Display::Block,
        grid_column: (GridLine::Line(1), GridLine::Span(2)),
        min_width: Length::Px(220.0),
        ..Default::default()
    }, 0.0, 10.0);
    let g3a_b = f3.add_fixed(g3a, block_style(), 10.0, 10.0);
    layout(&mut f3, g3a, Avail::Px(300.0), None);
    assert_rect(f3.rect(g3a_s), 0.0, 0.0, 220.0, 10.0);
    assert_rect(f3.rect(g3a_b), 220.0, 0.0, 80.0, 10.0);

    // Chrome probe `g3b`: single 1fr track with 220px content in 300px => 220 & 80!
    let mut f4 = FakeFlow::new();
    let g3b = f4.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Fr(1.0)), GridTrack::One(Track::Fr(1.0))],
        ..Default::default()
    });
    let g3b_a = f4.add_fixed(g3b, block_style(), 220.0, 10.0);
    let g3b_b = f4.add_fixed(g3b, block_style(), 10.0, 10.0);
    layout(&mut f4, g3b, Avail::Px(300.0), None);
    assert_rect(f4.rect(g3b_a), 0.0, 0.0, 220.0, 10.0);
    assert_rect(f4.rect(g3b_b), 220.0, 0.0, 80.0, 10.0);

    // Chrome probe `g3c`: inline-grid 1fr 2fr with 300px spanning item => 100 & 200 (total 300)!
    let mut f5 = FakeFlow::new();
    let g3c = f5.add_container(ComputedStyle {
        display: Display::InlineGrid,
        grid_columns: vec![GridTrack::One(Track::Fr(1.0)), GridTrack::One(Track::Fr(2.0))],
        ..Default::default()
    });
    let g3c_s = f5.add_fixed(g3c, ComputedStyle {
        display: Display::Block, grid_column: (GridLine::Line(1), GridLine::Span(2)), ..Default::default()
    }, 300.0, 10.0);
    let g3c_a = f5.add_fixed(g3c, block_style(), 40.0, 10.0);
    let g3c_b = f5.add_fixed(g3c, block_style(), 40.0, 10.0);
    assert!(approx(layout(&mut f5, g3c, Avail::MaxContent, None).w, 300.0));
    layout(&mut f5, g3c, Avail::Px(300.0), None);
    assert_rect(f5.rect(g3c_s), 0.0, 0.0, 300.0, 10.0);
    assert_rect(f5.rect(g3c_a), 0.0, 10.0, 100.0, 10.0);
    assert_rect(f5.rect(g3c_b), 100.0, 10.0, 200.0, 10.0);
}

#[test]
fn grid_baseline_negative_lines_and_1000_dense_items() {
    // Baseline alignment expanding an auto row.
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Px(100.0)), GridTrack::One(Track::Px(100.0))],
        align_items: Align::Baseline,
        ..Default::default()
    });
    // a: h=40, bl=14 (descent=26); b: h=50, bl=40 (descent=10) => row h = 40+26 = 66; a.y = 26, b.y = 0!
    let a = f.add_fixed_bl(root, ComputedStyle {
        display: Display::Block, height: Length::Px(40.0), ..Default::default()
    }, 50.0, 40.0, Some(14.0));
    let b = f.add_fixed_bl(root, ComputedStyle {
        display: Display::Block, height: Length::Px(50.0), ..Default::default()
    }, 50.0, 50.0, Some(40.0));
    let sz = layout(&mut f, root, Avail::Px(200.0), None);
    assert!(approx(sz.h, 66.0), "got {}", sz.h);
    assert_rect(f.rect(a), 0.0, 26.0, 100.0, 40.0);
    assert_rect(f.rect(b), 100.0, 0.0, 100.0, 50.0);

    // Negative explicit lines (`-1` = end of explicit grid, `-4` = implicit column BEFORE line 1).
    let mut f2 = FakeFlow::new();
    let r2 = f2.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Px(100.0)), GridTrack::One(Track::Px(100.0))],
        grid_auto_columns: vec![Track::Px(50.0)],
        grid_auto_rows: vec![Track::Px(30.0)],
        ..Default::default()
    });
    // Explicit lines: 1, 2, 3 (indices 0, 1, 2). Line(-4) = 2 + 1 - 4 = -1 (one implicit 50px col before col 0)!
    // Line(1) / Line(-1) spans both explicit 100px columns (x = 50..250).
    let pre = f2.add_fixed(r2, ComputedStyle {
        display: Display::Block,
        grid_row: (GridLine::Line(1), GridLine::Auto),
        grid_column: (GridLine::Line(-4), GridLine::Line(1)),
        ..Default::default()
    }, 0.0, 0.0);
    let full = f2.add_fixed(r2, ComputedStyle {
        display: Display::Block,
        grid_row: (GridLine::Line(1), GridLine::Auto),
        grid_column: (GridLine::Line(1), GridLine::Line(-1)),
        ..Default::default()
    }, 0.0, 0.0);
    layout(&mut f2, r2, Avail::Px(250.0), None);
    assert_rect(f2.rect(pre), 0.0, 0.0, 50.0, 30.0);
    assert_rect(f2.rect(full), 50.0, 0.0, 200.0, 30.0);

    // 1,000 dense auto-placed items with mixed spans must finish quickly and pack tightly!
    let mut f3 = FakeFlow::new();
    let r3 = f3.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::Repeat(8, vec![Track::Fr(1.0)])],
        grid_auto_rows: vec![Track::Px(20.0)],
        grid_auto_flow_dense: true,
        ..Default::default()
    });
    for i in 0..1000 {
        let span = if i % 5 == 0 { 2 } else { 1 };
        f3.add_fixed(r3, ComputedStyle {
            display: Display::Block,
            min_width: Length::Px(0.0),
            grid_column: (GridLine::Auto, GridLine::Span(span)),
            ..Default::default()
        }, 0.0, 20.0);
    }
    let t0 = Instant::now();
    let sz3 = layout(&mut f3, r3, Avail::Px(800.0), None);
    let dt = t0.elapsed();
    // 200 items of span 2 (=400 cells) + 800 items of span 1 (=800 cells) = 1200 cells / 8 cols = 150 rows = 3000px!
    assert!(approx(sz3.h, 3000.0), "dense packing should fill 150 rows (3000px), got {}", sz3.h);
    eprintln!("1000 dense grid items: {:?}", dt);
    #[cfg(not(debug_assertions))]
    assert!(dt.as_millis() < 15, "1000 dense items took {:?} in release", dt);
    #[cfg(debug_assertions)]
    assert!(dt.as_millis() < 500, "1000 dense items took {:?} in debug", dt);
}

#[test]
fn grid_auto_track_stretch_and_rtl() {
    // Auto tracks stretch under Normal/Stretch, stay at content size under Start.
    let mut f = FakeFlow::new();
    let stretched = f.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Auto), GridTrack::One(Track::Auto)],
        justify_content: Align::Stretch,
        ..Default::default()
    });
    let a = f.add_fixed(stretched, block_style(), 40.0, 20.0);
    let b = f.add_fixed(stretched, block_style(), 60.0, 20.0);
    // Free = 300 - 100 = 200 -> +100 each => 140 & 160!
    layout(&mut f, stretched, Avail::Px(300.0), None);
    assert_rect(f.rect(a), 0.0, 0.0, 140.0, 20.0);
    assert_rect(f.rect(b), 140.0, 0.0, 160.0, 20.0);

    // RTL grid places column 0 on the right edge!
    let mut f2 = FakeFlow::new();
    let rtl = f2.add_container(ComputedStyle {
        display: Display::Grid,
        grid_columns: vec![GridTrack::One(Track::Px(100.0)), GridTrack::One(Track::Px(50.0))],
        rtl: true,
        ..Default::default()
    });
    let c0 = f2.add_fixed(rtl, block_style(), 0.0, 20.0);
    let c1 = f2.add_fixed(rtl, block_style(), 0.0, 20.0);
    layout(&mut f2, rtl, Avail::Px(200.0), None);
    assert_rect(f2.rect(c0), 100.0, 0.0, 100.0, 20.0);
    assert_rect(f2.rect(c1), 50.0, 0.0, 50.0, 20.0);
}

#[test]
fn flex_rtl_and_display_contents_flattening() {
    let mut f = FakeFlow::new();
    let root = f.add_container(ComputedStyle {
        display: Display::Flex,
        rtl: true,
        ..Default::default()
    });
    let wrapper = f.add_container(ComputedStyle { display: Display::Contents, ..Default::default() });
    f.attach(root, wrapper);
    let a = f.add_fixed(wrapper, ComputedStyle { display: Display::Block, width: Length::Px(60.0), height: Length::Px(20.0), ..Default::default() }, 0.0, 0.0);
    let b = f.add_fixed(wrapper, ComputedStyle { display: Display::Block, width: Length::Px(40.0), height: Length::Px(20.0), ..Default::default() }, 0.0, 0.0);
    // Ignored out-of-flow and display:none children.
    f.add_fixed(root, ComputedStyle { display: Display::None, width: Length::Px(500.0), ..Default::default() }, 0.0, 0.0);
    f.add_fixed(root, ComputedStyle { display: Display::Block, position: Position::Absolute, width: Length::Px(500.0), ..Default::default() }, 0.0, 0.0);

    layout(&mut f, root, Avail::Px(200.0), None);
    // RTL row: item `a` at right edge (140..200), item `b` to its left (100..140).
    assert_rect(f.rect(a), 140.0, 0.0, 60.0, 20.0);
    assert_rect(f.rect(b), 100.0, 0.0, 40.0, 20.0);
}

#[test]
fn used_grid_tracks_keep_implicit_edges_and_collapsed_slots() {
    let mut t = crate::tests::T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.width = Length::Px(120.0);
        s.grid_columns = vec![GridTrack::One(Track::Px(40.0)); 2];
        s.grid_auto_columns = vec![Track::Px(10.0)];
        s.grid_rows = vec![GridTrack::One(Track::Px(25.0))];
    });
    for start in [-4, 3] {
        t.el(g, "div", |s| {
            s.grid_column = (GridLine::Line(start), GridLine::Auto);
            s.grid_row = (GridLine::Line(1), GridLine::Auto);
        });
    }
    let tr = t.run();
    let used = &tr.grid_tracks[&g];
    assert_eq!(used.columns.sizes, [10.0, 40.0, 40.0, 10.0]);
    assert_eq!((used.columns.implicit_before, used.columns.implicit_after), (1, 1));
    assert_eq!(used.rows.sizes, [25.0]);
    let scrolled = tr.with_sticky_scroll(&t.styles, t.view, Point { x: 0.0, y: 10.0 });
    assert!(Arc::ptr_eq(&scrolled.grid_tracks, &tr.grid_tracks));
    t.style(g, |s| s.grid_columns = vec![GridTrack::AutoFit(vec![Track::Px(40.0)])]);
    assert_eq!(t.run().grid_tracks[&g].columns.sizes, [40.0, 0.0, 40.0]);
    t.style(g, |s| s.display = Display::Block);
    assert!(!t.run().grid_tracks.contains_key(&g));
}
