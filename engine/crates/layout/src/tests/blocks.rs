use super::*;

fn px(v: f32) -> Length { Length::Px(v) }

#[test]
fn blocks_stack_and_stretch() {
    let mut t = T::new();
    let body = t.el(t.html, "body", |s| s.margin = Sides { top: px(8.0), right: px(8.0), bottom: px(8.0), left: px(8.0) });
    let a = t.el(body, "div", |s| s.height = px(50.0));
    let b = t.el(body, "div", |s| { s.height = px(20.0); s.padding.top = px(10.0); s.border.left = Border { width: 2.0, style: BorderStyle::Solid, color: Color::BLACK } });
    let tr = t.run();
    assert_eq!(r(&tr, a), Rect::new(8.0, 8.0, 784.0, 50.0));
    assert_eq!(r(&tr, b), Rect::new(8.0, 58.0, 784.0, 30.0));
    let bb = tr.boxes.iter().find(|x| x.node == Some(b)).unwrap();
    assert_eq!(bb.content, Rect::new(10.0, 68.0, 782.0, 20.0));
    eq(r(&tr, t.html).h, 96.0);
}

#[test]
fn sibling_and_parent_margins_collapse() {
    let mut t = T::new();
    let a = t.el(t.html, "div", |s| { s.height = px(10.0); s.margin.bottom = px(20.0) });
    let p = t.el(t.html, "div", |s| s.margin.top = px(30.0));
    let c = t.el(p, "div", |s| { s.height = px(10.0); s.margin.top = px(25.0) });
    let empty = t.el(t.html, "div", |s| { s.margin.top = px(40.0); s.margin.bottom = px(15.0) });
    let d = t.el(t.html, "div", |s| { s.height = px(10.0); s.margin.top = px(-5.0) });
    let _ = empty;
    let tr = t.run();
    eq(r(&tr, a).y, 0.0);
    // max(20, 30, 25) between a and p's child; parent and child share the top edge
    eq(r(&tr, p).y, 40.0);
    eq(r(&tr, c).y, 40.0);
    eq(r(&tr, p).h, 10.0);
    // empty block collapses through: max(40, 15) positive, -5 negative => 35 after p
    eq(r(&tr, d).y, 50.0 + 35.0);
}

#[test]
fn border_stops_parent_child_collapse() {
    let mut t = T::new();
    let p = t.el(t.html, "div", |s| s.padding.top = px(1.0));
    let c = t.el(p, "div", |s| { s.height = px(10.0); s.margin.top = px(25.0) });
    let tr = t.run();
    eq(r(&tr, p).y, 0.0);
    eq(r(&tr, c).y, 26.0);
    eq(r(&tr, p).h, 36.0);
}

#[test]
fn sizes_box_sizing_min_max() {
    let mut t = T::new();
    let pad = Sides { top: px(10.0), right: px(10.0), bottom: px(10.0), left: px(10.0) };
    let a = t.el(t.html, "div", |s| { s.width = px(100.0); s.height = px(40.0); s.padding = pad; s.box_sizing = BoxSizing::BorderBox });
    let b = t.el(t.html, "div", |s| { s.width = px(100.0); s.height = px(40.0); s.padding = pad });
    let c = t.el(t.html, "div", |s| { s.width = px(300.0); s.max_width = Some(px(50.0)); s.height = px(5.0) });
    let d = t.el(t.html, "div", |s| { s.max_width = Some(px(50.0)); s.min_width = px(70.0); s.min_height = px(33.0) });
    let tr = t.run();
    assert_eq!((r(&tr, a).w, r(&tr, a).h), (100.0, 40.0));
    assert_eq!((r(&tr, b).w, r(&tr, b).h), (120.0, 60.0));
    eq(r(&tr, c).w, 50.0);
    eq(r(&tr, d).w, 70.0);
    eq(r(&tr, d).h, 33.0);
}

#[test]
fn aspect_ratio_percent_height_and_auto_margins() {
    let mut t = T::new();
    t.style(t.html, |s| s.height = Length::Percent(100.0));
    let a = t.el(t.html, "div", |s| { s.width = px(200.0); s.aspect_ratio = Some(2.0) });
    let p = t.el(t.html, "div", |s| s.height = px(200.0));
    let c = t.el(p, "div", |s| s.height = Length::Percent(50.0));
    let q = t.el(t.html, "div", |_| {});
    let e = t.el(q, "div", |s| { s.height = Length::Percent(50.0); s.min_height = px(3.0) });
    let m = t.el(t.html, "div", |s| { s.width = px(100.0); s.height = px(1.0); s.margin.left = Length::Auto; s.margin.right = Length::Auto });
    let tr = t.run();
    eq(r(&tr, a).h, 100.0);
    eq(r(&tr, c).h, 100.0);
    eq(r(&tr, e).h, 3.0); // percent of an auto height is auto
    eq(r(&tr, m).x, 350.0);
    eq(r(&tr, t.html).h, 600.0);
}

#[test]
fn floats_and_clear() {
    let mut t = T::new();
    let f = t.el(t.html, "div", |s| { s.float = Float::Left; s.width = px(100.0); s.height = px(50.0) });
    let g = t.el(t.html, "div", |s| { s.float = Float::Right; s.width = px(60.0); s.height = px(20.0) });
    let p = t.el(t.html, "p", |_| {});
    let tx = t.text(p, "hello");
    let c = t.el(t.html, "div", |s| { s.clear = Clear::Both; s.height = px(5.0) });
    let tr = t.run();
    assert_eq!(r(&tr, f), Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(r(&tr, g), Rect::new(740.0, 0.0, 60.0, 20.0));
    eq(r(&tr, tx).x, 100.0);
    eq(r(&tr, c).y, 50.0);
}

#[test]
fn bfc_root_contains_floats_and_avoids_them() {
    let mut t = T::new();
    let box_ = t.el(t.html, "div", |s| s.overflow_x = Overflow::Hidden);
    t.el(box_, "div", |s| { s.float = Float::Left; s.width = px(30.0); s.height = px(70.0) });
    let side = t.el(t.html, "div", |s| { s.float = Float::Left; s.width = px(200.0); s.height = px(10.0) });
    let bfc = t.el(t.html, "div", |s| { s.overflow_y = Overflow::Hidden; s.height = px(5.0) });
    let tr = t.run();
    eq(r(&tr, box_).h, 70.0);
    eq(r(&tr, side).y, 70.0);
    eq(r(&tr, bfc).x, 200.0);
    eq(r(&tr, bfc).w, 600.0);
}

#[test]
fn display_none_contents_and_pseudo() {
    let mut t = T::new();
    let hidden = t.el(t.html, "div", |s| { s.display = Display::None; s.height = px(100.0) });
    let wrap = t.el(t.html, "div", |s| s.display = Display::Contents);
    let inner = t.el(wrap, "div", |s| s.height = px(10.0));
    let after = t.el(t.html, "div", |_| {});
    t.styles.pseudo.insert((after, Pseudo::Before), Arc::new(ComputedStyle { display: Display::Block, height: px(7.0), content: Some(String::new()), ..Default::default() }));
    let tr = t.run();
    assert!(tr.bounds(hidden).is_none());
    assert!(tr.bounds(wrap).is_none());
    eq(r(&tr, inner).y, 0.0);
    eq(r(&tr, after).h, 7.0);
    eq(r(&tr, after).y, 10.0);
    assert!(tr.boxes.iter().any(|b| b.pseudo == Some(Pseudo::Before) && b.node == Some(after) && near(b.rect.h, 7.0)));
}

#[test]
fn anonymous_block_wraps_text_beside_blocks() {
    let mut t = T::new();
    let d = t.el(t.html, "div", |_| {});
    let tx = t.text(d, "hi");
    let inner = t.el(d, "div", |s| s.height = px(10.0));
    let tr = t.run();
    eq(r(&tr, tx).y, 0.0);
    eq(r(&tr, inner).y, 16.0);
    let tb = tr.boxes.iter().position(|b| b.node == Some(tx)).unwrap();
    let anon = tr.boxes[tb].parent.unwrap();
    assert!(tr.boxes[anon].node.is_none() && matches!(tr.boxes[anon].kind, BoxKind::Block));
}

#[test]
fn list_markers_number_and_hang_outside() {
    let mut t = T::new();
    let ol = t.el(t.html, "ol", |s| s.padding.left = px(40.0));
    t.doc.set_attr(ol, "start", "3");
    let li1 = t.el(ol, "li", |s| { s.display = Display::ListItem; s.list_style = "decimal".into() });
    t.text(li1, "a");
    let li2 = t.el(ol, "li", |s| { s.display = Display::ListItem; s.list_style = "decimal".into() });
    t.text(li2, "b");
    let tr = t.run();
    let marks: Vec<(String, Rect)> = tr.boxes.iter().filter_map(|b| match &b.kind { BoxKind::Marker { text } => Some((text.clone(), b.rect)), _ => None }).collect();
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[0].0, "3. ");
    assert_eq!(marks[1].0, "4. ");
    eq(marks[0].1.x + marks[0].1.w, 40.0);
    eq(marks[1].1.y, 16.0);
}

#[test]
fn replaced_and_form_controls() {
    let mut t = T::new();
    let img = t.el(t.html, "img", |s| s.display = Display::Inline);
    t.imgs.insert(img, Size { w: 40.0, h: 20.0 });
    let img2 = t.el(t.html, "img", |s| { s.display = Display::Block; s.width = px(80.0) });
    t.imgs.insert(img2, Size { w: 40.0, h: 20.0 });
    let input = t.el(t.html, "input", |s| s.display = Display::InlineBlock);
    let cb = t.el(t.html, "input", |s| s.display = Display::InlineBlock);
    t.doc.set_attr(cb, "type", "checkbox");
    let hid = t.el(t.html, "input", |s| s.display = Display::InlineBlock);
    t.doc.set_attr(hid, "type", "hidden");
    let btn = t.el(t.html, "input", |s| s.display = Display::InlineBlock);
    t.doc.set_attr(btn, "type", "submit");
    let canvas = t.el(t.html, "canvas", |_| {});
    let tr = t.run();
    assert_eq!((r(&tr, img).w, r(&tr, img).h), (40.0, 20.0));
    assert_eq!((r(&tr, img2).w, r(&tr, img2).h), (80.0, 40.0));
    eq(r(&tr, input).w, 160.0); // 20 chars of 8px
    eq(r(&tr, input).h, 16.0);
    assert_eq!((r(&tr, cb).w, r(&tr, cb).h), (13.0, 13.0));
    assert!(tr.bounds(hid).is_none());
    eq(r(&tr, btn).w, 48.0); // "Submit"
    assert_eq!((r(&tr, canvas).w, r(&tr, canvas).h), (300.0, 150.0));
    assert!(matches!(tr.boxes.iter().find(|b| b.node == Some(img)).unwrap().kind, BoxKind::Replaced));
}

#[test]
fn details_hides_all_but_summary_until_open() {
    let mut t = T::new();
    let det = t.el(t.html, "details", |_| {});
    let sum = t.el(det, "summary", |_| {});
    t.text(sum, "more");
    let body = t.el(det, "div", |s| s.height = px(50.0));
    let tr = t.run();
    assert!(tr.bounds(body).is_none());
    eq(r(&tr, det).h, 16.0);
    t.doc.set_attr(det, "open", "");
    let tr = t.run();
    eq(r(&tr, body).h, 50.0);
}

#[test]
fn relative_absolute_fixed_sticky() {
    let mut t = T::new();
    let rel = t.el(t.html, "div", |s| { s.position = Position::Relative; s.inset.left = px(10.0); s.inset.top = px(5.0); s.height = px(100.0); s.width = px(300.0); s.margin.top = px(20.0) });
    let abs = t.el(rel, "div", |s| { s.position = Position::Absolute; s.inset.right = px(0.0); s.inset.bottom = px(0.0); s.width = px(50.0); s.height = px(30.0) });
    let stretch = t.el(rel, "div", |s| { s.position = Position::Absolute; s.inset = Sides { top: px(10.0), right: px(10.0), bottom: px(10.0), left: px(10.0) } });
    let fixed = t.el(rel, "div", |s| { s.position = Position::Fixed; s.inset.left = px(1.0); s.inset.bottom = px(2.0); s.width = px(5.0); s.height = px(6.0) });
    let stat = t.el(rel, "div", |s| { s.position = Position::Absolute; s.width = px(5.0); s.height = px(5.0) });
    let tr = t.run();
    assert_eq!(r(&tr, rel), Rect::new(10.0, 25.0, 300.0, 100.0));
    assert_eq!(r(&tr, abs), Rect::new(260.0, 95.0, 50.0, 30.0));
    assert_eq!(r(&tr, stretch), Rect::new(20.0, 35.0, 280.0, 80.0));
    assert_eq!(r(&tr, fixed), Rect::new(1.0, 592.0, 5.0, 6.0));
    assert!(tr.boxes.iter().find(|b| b.node == Some(fixed)).unwrap().fixed);
    assert_eq!((r(&tr, stat).x, r(&tr, stat).y), (10.0, 25.0));
}

/// quorumproof.com: `main { overflow: clip }` 83 px down the page holds a `sticky; top: 83px` stage. It must not move.
#[test]
fn overflow_clip_does_not_hold_sticky_boxes() {
    for (overflow, want) in [(Overflow::Clip, 83.0), (Overflow::Visible, 83.0), (Overflow::Hidden, 166.0)] {
        let mut t = T::new();
        t.el(t.html, "div", |s| s.height = px(83.0));
        let main = t.el(t.html, "div", |s| { s.height = px(900.0); s.overflow_x = overflow; s.overflow_y = overflow });
        let stage = t.el(main, "div", |s| { s.height = px(10.0); s.position = Position::Sticky; s.inset.top = px(83.0) });
        let tree = t.run();
        assert_eq!(tree.bounds(stage).unwrap().y, want, "{overflow:?}");
    }
}

#[test]
fn sticky_stays_within_parent_at_scroll_zero() {
    let mut t = T::new();
    let p = t.el(t.html, "div", |s| s.height = px(300.0));
    let st = t.el(p, "div", |s| { s.position = Position::Sticky; s.inset.top = px(10.0); s.height = px(20.0) });
    let tr = t.run();
    eq(r(&tr, st).y, 10.0);
}

#[test]
fn html_position_relative_is_containing_block_for_abs_footer() {
    let mut t = T::new();
    t.style(t.html, |s| { s.position = Position::Relative; s.min_height = Length::Percent(100.0); s.padding.bottom = px(80.0) });
    let body = t.el(t.html, "body", |_| {});
    t.el(body, "div", |s| s.height = px(900.0));
    let footer = t.el(body, "footer", |s| { s.position = Position::Absolute; s.inset.bottom = px(0.0); s.inset.left = px(0.0); s.width = Length::Percent(100.0); s.height = px(60.0) });
    let tr = t.run();
    eq(r(&tr, t.html).h, 980.0);
    // Footer must sit at bottom of html (980 - 60 = 920), NOT bottom of 600px viewport (540).
    eq(r(&tr, footer).y, 920.0);
}

#[test]
fn cleared_empty_block_and_table_after_clearfix_expand_parent() {
    let mut t = T::new();
    let row1 = t.el(t.html, "div", |_| {});
    t.el(row1, "div", |s| { s.float = Float::Left; s.width = px(200.0); s.height = px(120.0) });
    t.el(row1, "div", |s| s.clear = Clear::Both);

    let row2 = t.el(t.html, "div", |_| {});
    t.el(row2, "div", |s| { s.float = Float::Left; s.width = px(200.0); s.height = px(90.0) });
    t.styles.pseudo.insert((row2, Pseudo::After), Arc::new(ComputedStyle {
        display: Display::Table,
        clear: Clear::Both,
        content: Some(" ".into()),
        ..Default::default()
    }));

    let tr = t.run();
    eq(r(&tr, row1).h, 120.0);
    eq(r(&tr, row2).y, 120.0);
    eq(r(&tr, row2).h, 90.0);
}

#[test]
fn center_and_align_attr_center_overconstrained_blocks_only() {
    let mut t = T::new();
    let cen = t.el(t.html, "center", |s| s.text_align = TextAlign::Center);
    let tbl = t.el(cen, "table", |s| { s.display = Display::Table; s.width = px(400.0) });
    let tr_el = t.el(tbl, "tr", |s| s.display = Display::TableRow);
    let td = t.el(tr_el, "td", |s| s.display = Display::TableCell);
    let inner_in_td = t.el(td, "div", |s| { s.width = px(100.0); s.height = px(10.0) });

    let aligned = t.el(t.html, "div", |s| s.text_align = TextAlign::Center);
    t.doc.set_attr(aligned, "align", "center");
    let aligned_child = t.el(aligned, "div", |s| { s.width = px(200.0); s.height = px(10.0) });

    let css_only = t.el(t.html, "div", |s| s.text_align = TextAlign::Center);
    let css_child = t.el(css_only, "div", |s| { s.width = px(200.0); s.height = px(10.0) });

    let tr = t.run();
    eq(r(&tr, tbl).x, 200.0);
    // Inside table, HTML center alignment does not propagate to descendants.
    eq(r(&tr, inner_in_td).x, 200.0);
    eq(r(&tr, aligned_child).x, 300.0);
    // Plain CSS text-align: center does NOT center block boxes.
    eq(r(&tr, css_child).x, 0.0);
}

#[test]
fn abs_and_fixed_direct_text_children_are_measured_and_emitted() {
    let mut t = T::new();
    let a = t.el(t.html, "div", |s| { s.position = Position::Absolute; s.inset.top = px(20.0); s.inset.left = px(30.0) });
    let at = t.text(a, "Hello");
    let f = t.el(t.html, "div", |s| { s.position = Position::Fixed; s.inset.top = px(10.0); s.inset.right = px(10.0) });
    let ft = t.text(f, "Badge");
    let tr = t.run();
    assert_eq!(r(&tr, a), Rect::new(30.0, 20.0, 40.0, 16.0));
    assert_eq!(r(&tr, at), Rect::new(30.0, 20.0, 40.0, 16.0));
    assert_eq!(r(&tr, f), Rect::new(750.0, 10.0, 40.0, 16.0));
    assert_eq!(r(&tr, ft), Rect::new(750.0, 10.0, 40.0, 16.0));
}

#[test]
fn sticky_follows_scroll_offset_and_clamps_to_parent() {
    let mut t = T::new();
    t.el(t.html, "div", |s| s.height = px(100.0));
    let track = t.el(t.html, "div", |s| s.height = px(400.0));
    let st = t.el(track, "div", |s| { s.position = Position::Sticky; s.inset.top = px(20.0); s.height = px(30.0) });
    t.el(t.html, "div", |s| s.height = px(600.0));

    let fonts = Fonts::with_fallback_only();
    let inp = || LayoutInput { doc: &t.doc, styles: &t.styles, fonts: &fonts, image_sizes: &t.imgs, form_values: &t.forms, view: t.view };
    let (tr0, _) = layout_with_scroll(inp(), Point { x: 0.0, y: 0.0 }, &MonoMeasure);
    let (tr150, _) = layout_with_scroll(inp(), Point { x: 0.0, y: 150.0 }, &MonoMeasure);
    let (tr600, _) = layout_with_scroll(inp(), Point { x: 0.0, y: 600.0 }, &MonoMeasure);

    eq(r(&tr0, st).y, 100.0);
    eq(r(&tr150, st).y, 170.0); // scroll 150 + top 20
    eq(r(&tr600, st).y, 470.0); // clamped at track bottom (100 + 400 - 30)

    // Post-layout helper matches layout_with_scroll.
    let shifted150 = tr0.with_sticky_scroll(&t.styles, t.view, Point { x: 0.0, y: 150.0 });
    let shifted600 = tr0.with_sticky_scroll(&t.styles, t.view, Point { x: 0.0, y: 600.0 });
    eq(r(&shifted150, st).y, 170.0);
    eq(r(&shifted600, st).y, 470.0);
}
