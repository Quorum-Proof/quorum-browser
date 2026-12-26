//! Flex, grid and table through the real engine, so the `Flow` seam is exercised end to end.
use super::*;

fn px(v: f32) -> Length { Length::Px(v) }

#[test]
fn flex_row_grows_and_measures_text() {
    let mut t = T::new();
    let f = t.el(t.html, "div", |s| { s.display = Display::Flex; s.width = px(400.0) });
    let a = t.el(f, "div", |s| s.flex_grow = 1.0);
    t.text(a, "aaaa");
    let b = t.el(f, "div", |_| {});
    let bt = t.text(b, "bbbbbb");
    let loose = t.text(f, "cc");
    let tr = t.run();
    eq(r(&tr, b).w, 48.0);
    eq(r(&tr, a).w, 400.0 - 48.0 - 16.0);
    eq(r(&tr, b).x, r(&tr, a).w);
    eq(r(&tr, bt).x, r(&tr, b).x);
    eq(r(&tr, loose).x, 400.0 - 16.0);
    eq(r(&tr, f).h, 16.0);
}

#[test]
fn flex_column_and_nested_block_content() {
    let mut t = T::new();
    let f = t.el(t.html, "div", |s| { s.display = Display::Flex; s.flex_direction = FlexDirection::Column; s.height = px(100.0) });
    let a = t.el(f, "div", |s| s.height = px(20.0));
    let b = t.el(f, "div", |s| s.flex_grow = 1.0);
    let inner = t.el(b, "p", |s| s.margin.top = px(5.0));
    t.text(inner, "x");
    let tr = t.run();
    eq(r(&tr, a).w, 800.0);
    eq(r(&tr, b).y, 20.0);
    eq(r(&tr, b).h, 80.0);
    eq(r(&tr, inner).y, 25.0);
}

#[test]
fn grid_two_columns() {
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| { s.display = Display::Grid; s.grid_columns = vec![GridTrack::One(Track::Px(100.0)), GridTrack::One(Track::Fr(1.0))]; s.column_gap = px(10.0) });
    let cells: Vec<NodeId> = (0..4).map(|i| { let c = t.el(g, "div", |s| s.height = px(10.0 + i as f32)); c }).collect();
    let tr = t.run();
    assert_eq!(r(&tr, cells[0]), Rect::new(0.0, 0.0, 100.0, 10.0));
    assert_eq!(r(&tr, cells[1]), Rect::new(110.0, 0.0, 690.0, 11.0));
    eq(r(&tr, cells[2]).y, 11.0);
}

#[test]
fn table_cells_size_and_vertical_align() {
    let mut t = T::new();
    let tb = t.el(t.html, "table", |s| s.display = Display::Table);
    let tbody = t.el(tb, "tbody", |s| s.display = Display::TableRowGroup);
    let tr1 = t.el(tbody, "tr", |s| s.display = Display::TableRow);
    let c1 = t.el(tr1, "td", |s| { s.display = Display::TableCell; s.vertical_align = VerticalAlign::Middle });
    let x = t.text(c1, "x");
    let c2 = t.el(tr1, "td", |s| s.display = Display::TableCell);
    let tall = t.el(c2, "div", |s| { s.height = px(48.0); s.width = px(30.0) });
    let tr2 = t.el(tbody, "tr", |s| s.display = Display::TableRow);
    let c3 = t.el(tr2, "td", |s| s.display = Display::TableCell);
    t.text(c3, "longer words");
    let tr = t.run();
    let (a, b, c) = (r(&tr, c1), r(&tr, c2), r(&tr, c3));
    eq(a.w, 96.0);
    eq(b.x, 96.0);
    eq(a.h, 48.0);
    eq(c.y, 48.0);
    eq(r(&tr, tall).x, 96.0);
    eq(r(&tr, x).y, 16.0); // middle of a 48px row
    eq(r(&tr, tb).w, 126.0);
    let _ = tr1;
}

#[test]
fn inline_flex_sits_in_a_line() {
    let mut t = T::new();
    let p = t.el(t.html, "p", |_| {});
    t.text(p, "ab ");
    let f = t.el(p, "span", |s| s.display = Display::InlineFlex);
    let i = t.el(f, "span", |_| {});
    t.text(i, "cd");
    let tr = t.run();
    eq(r(&tr, f).x, 24.0);
    eq(r(&tr, f).w, 16.0);
    eq(r(&tr, f).y, 0.0);
}

#[test]
fn grid_item_percent_width_does_not_inflate_fr_tracks() {
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.width = px(800.0);
        s.grid_columns = vec![GridTrack::One(Track::Fr(1.3)), GridTrack::One(Track::Fr(1.0))];
        s.column_gap = px(16.0);
    });
    let left = t.el(g, "div", |s| { s.width = Length::Percent(100.0); s.height = px(40.0) });
    let right = t.el(g, "div", |s| { s.width = Length::Percent(100.0); s.height = px(40.0) });
    let tr = t.run();
    let free = 800.0 - 16.0;
    eq(r(&tr, left).w, free * 1.3 / 2.3);
    eq(r(&tr, right).w, free * 1.0 / 2.3);
    eq(r(&tr, right).x, r(&tr, left).w + 16.0);
}

#[test]
fn table_baseline_alignment_and_explicit_height_cells() {
    let mut t = T::new();
    let tb = t.el(t.html, "table", |s| s.display = Display::Table);
    let tr1 = t.el(tb, "tr", |s| s.display = Display::TableRow);
    let c_small = t.el(tr1, "td", |s| { s.display = Display::TableCell; s.vertical_align = VerticalAlign::Baseline; s.font.size = 16.0 });
    let t_small = t.text(c_small, "aa");
    let c_big = t.el(tr1, "td", |s| { s.display = Display::TableCell; s.vertical_align = VerticalAlign::Baseline; s.font.size = 32.0 });
    let t_big = t.text(c_big, "BB");
    let c_mid = t.el(tr1, "td", |s| { s.display = Display::TableCell; s.vertical_align = VerticalAlign::Middle; s.height = px(80.0); s.font.size = 16.0 });
    let t_mid = t.text(c_mid, "mm");
    let c_bot = t.el(tr1, "td", |s| { s.display = Display::TableCell; s.vertical_align = VerticalAlign::Bottom; s.height = px(80.0); s.font.size = 16.0 });
    let t_bot = t.text(c_bot, "bb");
    let tr = t.run();
    // Baseline of small (y + 12.8) matches baseline of big (y + 25.6).
    let bl_small = r(&tr, t_small).y + 12.8;
    let bl_big = r(&tr, t_big).y + 25.6;
    eq(bl_small, bl_big);
    // Explicit 80px cell aligns middle and bottom properly.
    eq(r(&tr, t_mid).y, 32.0);
    eq(r(&tr, t_bot).y, 64.0);
}

#[test]
fn visibility_collapse_table_rows_cols_and_flex() {
    // 1. Collapsed table row preserves column width but collapses row height to 0.
    let mut t = T::new();
    let tb = t.el(t.html, "table", |s| s.display = Display::Table);
    let r1 = t.el(tb, "tr", |s| { s.display = Display::TableRow; s.visibility = Visibility::Collapse });
    let c1 = t.el(r1, "td", |s| s.display = Display::TableCell);
    t.el(c1, "div", |s| { s.width = px(150.0); s.height = px(40.0) });
    let r2 = t.el(tb, "tr", |s| s.display = Display::TableRow);
    let c2 = t.el(r2, "td", |s| s.display = Display::TableCell);
    t.el(c2, "div", |s| { s.width = px(50.0); s.height = px(20.0) });
    let tr = t.run();
    assert!(tr.bounds(r1).is_none(), "collapsed row is omitted");
    assert!(tr.bounds(c1).is_none(), "collapsed row cell is omitted");
    eq(r(&tr, c2).y, 0.0);
    eq(r(&tr, c2).w, 150.0); // column width preserved from collapsed row!
    eq(r(&tr, tb).h, 20.0);

    // 2. Collapsed table <col> collapses column width to 0 while keeping row height.
    let mut t2 = T::new();
    let tb2 = t2.el(t2.html, "table", |s| s.display = Display::Table);
    t2.el(tb2, "col", |s| { s.display = Display::TableColumn; s.visibility = Visibility::Collapse });
    t2.el(tb2, "col", |s| s.display = Display::TableColumn);
    let row = t2.el(tb2, "tr", |s| s.display = Display::TableRow);
    let cc1 = t2.el(row, "td", |s| s.display = Display::TableCell);
    t2.el(cc1, "div", |s| { s.width = px(80.0); s.height = px(60.0) });
    let cc2 = t2.el(row, "td", |s| s.display = Display::TableCell);
    t2.el(cc2, "div", |s| { s.width = px(40.0); s.height = px(20.0) });
    let tr2 = t2.run();
    assert!(tr2.bounds(cc1).is_none(), "cell in collapsed column omitted");
    eq(r(&tr2, cc2).x, 0.0);
    eq(r(&tr2, cc2).w, 40.0);
    eq(r(&tr2, cc2).h, 60.0); // row height preserved from collapsed column!

    // 3. Collapsed flex item reclaims main-axis space + gap while keeping cross-size strut.
    let mut t3 = T::new();
    let f = t3.el(t3.html, "div", |s| { s.display = Display::Flex; s.width = px(300.0); s.column_gap = px(10.0) });
    let fa = t3.el(f, "div", |s| { s.flex_grow = 1.0; s.height = px(20.0) });
    let fcol = t3.el(f, "div", |s| { s.width = px(100.0); s.height = px(70.0); s.visibility = Visibility::Collapse });
    let fb = t3.el(f, "div", |s| { s.flex_grow = 1.0; s.height = px(20.0) });
    let tr3 = t3.run();
    assert!(tr3.bounds(fcol).is_none(), "collapsed flex item omitted");
    eq(r(&tr3, fa).w, 145.0); // (300 - 10) / 2
    eq(r(&tr3, fb).x, 155.0);
    eq(r(&tr3, fb).w, 145.0);
    eq(r(&tr3, f).h, 70.0); // cross-size strut preserved!
}

#[test]
fn multicol_layout_balances_blocks_and_splits_paragraphs() {
    // 1. Balanced 3-column layout of 6 equal blocks.
    let mut t = T::new();
    let mc = t.el(t.html, "div", |s| s.width = px(620.0));
    let mut kids = vec![];
    for _ in 0..6 {
        kids.push(t.el(mc, "div", |s| s.height = px(25.0)));
    }
    let mut specs = HashMap::new();
    specs.insert(mc, MultiCol { count: Some(3), width: None, gap: Some(20.0) });
    let (tr, _) = layout_with_options(
        LayoutInput { doc: &t.doc, styles: &t.styles, fonts: &Fonts::with_fallback_only(), image_sizes: &t.imgs, form_values: &t.forms, view: t.view },
        Point::default(),
        &specs,
        &MonoMeasure,
    );
    eq(r(&tr, mc).h, 50.0);
    eq(r(&tr, kids[0]).x, 0.0);
    eq(r(&tr, kids[0]).w, 193.333);
    eq(r(&tr, kids[2]).x, 213.333);
    eq(r(&tr, kids[2]).y, 0.0);
    eq(r(&tr, kids[4]).x, 426.667);
    eq(r(&tr, kids[4]).y, 0.0);

    // 2. Single multi-line paragraph splits across 3 columns.
    let mut t2 = T::new();
    let mc2 = t2.el(t2.html, "div", |s| s.width = px(280.0));
    let p = t2.el(mc2, "p", |_| {});
    // Each word is 8*8 = 64px; column width = (280 - 40)/3 = 80px -> 1 word per line, 9 lines -> 3 lines/col = 48px.
    t2.text(p, "aaaaaaaa bbbbbbbb cccccccc dddddddd eeeeeeee ffffffff gggggggg hhhhhhhh iiiiiiii");
    let mut specs2 = HashMap::new();
    specs2.insert(mc2, MultiCol { count: Some(3), width: None, gap: Some(20.0) });
    let (tr2, _) = layout_with_options(
        LayoutInput { doc: &t2.doc, styles: &t2.styles, fonts: &Fonts::with_fallback_only(), image_sizes: &t2.imgs, form_values: &t2.forms, view: t2.view },
        Point::default(),
        &specs2,
        &MonoMeasure,
    );
    eq(r(&tr2, mc2).h, 48.0);
    let tx = texts(&tr2);
    let col0_x = tx.iter().find(|(s, _)| s.contains("aaaaaaaa")).unwrap().1.x;
    let col1_x = tx.iter().find(|(s, _)| s.contains("dddddddd")).unwrap().1.x;
    let col2_x = tx.iter().find(|(s, _)| s.contains("gggggggg")).unwrap().1.x;
    eq(col0_x, 0.0);
    eq(col1_x, 100.0);
    eq(col2_x, 200.0);
}

#[test]
fn responsive_images_do_not_force_fractional_tracks_to_natural_width() {
    let mut t = T::new();
    let g = t.el(t.html, "div", |s| {
        s.display = Display::Grid;
        s.width = px(420.);
        s.column_gap = px(20.);
        s.grid_columns = vec![GridTrack::One(Track::Fr(1.)); 2];
    });
    let mut imgs = Vec::new();
    for w in [640., 900.] {
        let cell = t.el(g, "div", |_| {});
        let img = t.el(cell, "img", |s| s.width = Length::Percent(100.));
        t.imgs.insert(img, Size{w, h:320.});
        imgs.push(img);
    }
    let tr = t.run();
    eq(r(&tr, imgs[0]).w, 200.);
    eq(r(&tr, imgs[1]).w, 200.);
    eq(r(&tr, imgs[1]).x - r(&tr, imgs[0]).x, 220.);
}

#[test]
fn unavailable_image_with_alt_text_takes_the_wrapped_label_height() {
    let mut t = T::new();
    let img = t.el(t.html, "img", |s| {s.width = px(112.); s.line_height = Some(20.);});
    t.doc.set_attr(img, "alt", "missing image caption");
    eq(r(&t.run(), img).h, 40.);
}

#[test]
fn a_wide_input_does_not_scale_like_an_image() {
    let mut t = T::new();
    let narrow = t.el(t.html, "input", |s| s.width = px(150.));
    let wide = t.el(t.html, "input", |s| s.width = px(600.));
    let ratio = t.el(t.html, "input", |s| {s.width = px(120.); s.aspect_ratio = Some(4.);});
    let tr = t.run();
    eq(r(&tr, narrow).h, r(&tr, wide).h);
    eq(r(&tr, wide).h, 16.);
    eq(r(&tr, ratio).h, 30.);
}
