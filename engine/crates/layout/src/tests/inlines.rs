use super::*;

fn px(v: f32) -> Length { Length::Px(v) }
fn para(t: &mut T, width: f32, f: impl FnOnce(&mut ComputedStyle)) -> NodeId { t.el(t.html, "p", |s| { s.width = px(width); f(s) }) }

#[test]
fn wraps_at_spaces_and_trims_trailing_space() {
    let mut t = T::new();
    let p = para(&mut t, 80.0, |_| {});
    t.text(p, "aaaa   bbbb\ncccc");
    let tr = t.run();
    let tx = texts(&tr);
    assert_eq!(tx.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["aaaa bbbb", "cccc"]);
    eq(tx[0].1.w, 72.0);
    eq(tx[1].1.y - tx[0].1.y, 16.0);
    eq(r(&tr, p).h, 32.0);
}

#[test]
fn text_align_center_right_justify() {
    let mut t = T::new();
    let c = para(&mut t, 100.0, |s| s.text_align = TextAlign::Center);
    let a = t.text(c, "ab");
    let rr = para(&mut t, 100.0, |s| s.text_align = TextAlign::Right);
    let b = t.text(rr, "ab");
    let j = para(&mut t, 100.0, |s| s.text_align = TextAlign::Justify);
    t.text(j, "aa bb cc dd ee ff");
    let tr = t.run();
    eq(r(&tr, a).x, 42.0);
    eq(r(&tr, b).x, 84.0);
    let tx = texts(&tr);
    let first = tx.iter().find(|x| x.0.starts_with("aa")).unwrap();
    eq(first.1.w, 100.0); // justified line fills the box
    let last = tx.iter().find(|x| x.0.ends_with("ff")).unwrap();
    assert!(last.1.w < 100.0, "last line is not justified");
}

#[test]
fn white_space_modes() {
    let mut t = T::new();
    let pre = para(&mut t, 40.0, |s| s.white_space = WhiteSpace::Pre);
    t.text(pre, "a  b\nccccccccc");
    let nw = para(&mut t, 40.0, |s| s.white_space = WhiteSpace::NoWrap);
    t.text(nw, "x y z w v u");
    let pl = para(&mut t, 400.0, |s| s.white_space = WhiteSpace::PreLine);
    t.text(pl, "p   q  \n r");
    let tr = t.run();
    let tx: Vec<String> = texts(&tr).into_iter().map(|x| x.0).collect();
    assert!(tx.contains(&"a  b".to_string()) && tx.contains(&"ccccccccc".to_string()));
    assert!(tx.contains(&"x y z w v u".to_string()));
    assert!(tx.contains(&"p q".to_string()) && tx.contains(&"r".to_string()), "{tx:?}");
    eq(r(&tr, pre).h, 32.0);
    eq(r(&tr, nw).h, 16.0);
}

#[test]
fn br_breaks_line_and_spans_fragment() {
    let mut t = T::new();
    let p = para(&mut t, 80.0, |_| {});
    t.text(p, "one");
    t.el(p, "br", |s| s.display = Display::Inline);
    t.text(p, "two ");
    let sp = t.span(p, |s| { s.padding.left = px(4.0); s.border.left = Border { width: 1.0, style: BorderStyle::Solid, color: Color::BLACK } });
    t.text(sp, "three four");
    let tr = t.run();
    let tx = texts(&tr);
    eq(tx[1].1.y, 16.0);
    let frags: Vec<Rect> = tr.boxes.iter().filter(|b| b.node == Some(sp)).map(|b| b.rect).collect();
    assert_eq!(frags.len(), 2, "span splits over two lines");
    eq(frags[0].x, 32.0); // after "two "; border+padding only on the first piece
    let three = tx.iter().find(|x| x.0 == "three").unwrap();
    eq(three.1.x, 37.0);
    let four = tx.iter().find(|x| x.0 == "four").unwrap();
    eq(four.1.x, 0.0);
    let u = r(&tr, sp);
    assert!(u.h > 16.0);
}

#[test]
fn inline_block_shrinks_and_sits_on_baseline() {
    let mut t = T::new();
    let p = para(&mut t, 400.0, |_| {});
    t.text(p, "x");
    let ib = t.el(p, "span", |s| { s.display = Display::InlineBlock; s.padding.bottom = px(10.0) });
    let it = t.text(ib, "hello");
    let tr = t.run();
    let b = r(&tr, ib);
    eq(b.w, 40.0);
    eq(b.x, 8.0);
    // inline-block baseline is its last line's baseline, so both texts share a baseline
    let x = texts(&tr)[0].1;
    eq(r(&tr, it).y, x.y);
}

#[test]
fn vertical_align_middle_and_top() {
    let mut t = T::new();
    let p = para(&mut t, 400.0, |_| {});
    t.text(p, "x");
    let a = t.el(p, "img", |s| { s.display = Display::Inline; s.vertical_align = VerticalAlign::Top });
    t.imgs.insert(a, Size { w: 10.0, h: 40.0 });
    let b = t.el(p, "img", |s| { s.display = Display::Inline; s.vertical_align = VerticalAlign::Middle });
    t.imgs.insert(b, Size { w: 10.0, h: 10.0 });
    let tr = t.run();
    eq(r(&tr, a).y, 0.0);
    eq(r(&tr, p).h, 40.0);
    // middle: centre at baseline - 0.25em = 12.8 - 4
    let base = texts(&tr)[0].1.y + 12.8;
    eq(r(&tr, b).y + 5.0, base - 4.0);
}

#[test]
fn letter_spacing_and_ellipsis() {
    let mut t = T::new();
    let p = para(&mut t, 400.0, |_| {});
    let sp = t.span(p, |s| s.font.letter_spacing = 2.0);
    let tx = t.text(sp, "abcd");
    let e = para(&mut t, 50.0, |s| { s.white_space = WhiteSpace::NoWrap; s.overflow_x = Overflow::Hidden; s.text_overflow_ellipsis = true });
    t.text(e, "abcdefghijkl");
    let tr = t.run();
    eq(r(&tr, tx).w, 40.0);
    let all = texts(&tr);
    let cut = all.iter().find(|x| x.0.starts_with("abcd") && x.0 != "abcd").unwrap();
    assert_eq!(cut.0, "abcde");
    let ell = all.iter().find(|x| x.0 == "\u{2026}").unwrap();
    eq(ell.1.x, 40.0);
    assert!(ell.1.x + ell.1.w <= 50.01);
}

#[test]
fn rtl_paragraph_starts_on_the_right() {
    // Pure RTL (Arabic) words flow right-to-left starting at the right edge.
    let mut t = T::new();
    let p = para(&mut t, 100.0, |s| s.rtl = true);
    t.text(p, "اب جد");
    let tr = t.run();
    let tx = texts(&tr);
    eq(tx[0].1.x + tx[0].1.w, 100.0);
    assert!(tx[1].1.x < tx[0].1.x, "later RTL words go left: {tx:?}");

    // Mixed RTL with LTR words: LTR run keeps left-to-right visual order, right-aligned.
    let mut t2 = T::new();
    let p2 = para(&mut t2, 100.0, |s| s.rtl = true);
    t2.text(p2, "ab ");
    let s2 = t2.span(p2, |_| {});
    let second = t2.text(s2, "cd");
    let tr2 = t2.run();
    let tx2 = texts(&tr2);
    assert!(r(&tr2, second).x > tx2[0].1.x, "LTR words stay left-to-right inside RTL: {tx2:?}");
    eq(r(&tr2, second).x + r(&tr2, second).w, 100.0);
}

#[test]
fn overflow_wrap_anywhere_and_break_all() {
    let mut t = T::new();
    let p = para(&mut t, 40.0, |s| s.overflow_wrap_anywhere = true);
    t.text(p, "abcdefghij");
    let q = para(&mut t, 40.0, |s| s.word_break_all = true);
    t.text(q, "abcdefghij");
    let n = para(&mut t, 40.0, |_| {});
    t.text(n, "abcdefghij");
    let tr = t.run();
    eq(r(&tr, p).h, 32.0);
    eq(r(&tr, q).h, 32.0);
    eq(r(&tr, n).h, 16.0);
}

#[test]
fn floats_inside_text_push_lines() {
    let mut t = T::new();
    let p = para(&mut t, 200.0, |_| {});
    let f = t.el(p, "span", |s| { s.float = Float::Right; s.width = px(50.0); s.height = px(40.0) });
    let tx = t.text(p, "aaaa bbbb cccc dddd");
    let tr = t.run();
    eq(r(&tr, f).x, 150.0);
    assert!(texts(&tr).iter().all(|x| x.1.x + x.1.w <= 150.01));
    let _ = tx;
}

#[test]
fn shrink_to_fit_float_uses_intrinsic_widths() {
    let mut t = T::new();
    let f = t.el(t.html, "div", |s| s.float = Float::Left);
    t.text(f, "aaa bb");
    let g = t.el(t.html, "div", |s| { s.float = Float::Left; s.clear = Clear::Left; s.width = Length::MinContent });
    t.text(g, "aaa bb");
    let tr = t.run();
    eq(r(&tr, f).w, 48.0);
    eq(r(&tr, g).w, 24.0);
    eq(r(&tr, g).h, 32.0);
}

#[test]
fn bidi_reorders_rtl_and_ltr_isolates_on_line() {
    // RTL paragraph with <bdi dir="ltr">Harbor North-4</bdi> between Arabic words.
    let mut t = T::new();
    let p = para(&mut t, 400.0, |s| s.rtl = true);
    let a1 = t.text(p, "مرحبا ");
    let bdi = t.el(p, "bdi", |s| { s.display = Display::Inline; s.rtl = false });
    t.doc.set_attr(bdi, "dir", "ltr");
    t.text(bdi, "Harbor North-4");
    let a2 = t.text(p, " داخل");
    let tr = t.run();
    let tx = texts(&tr);
    let find_x = |needle: &str| tx.iter().find(|(s, _)| s.contains(needle)).unwrap_or_else(|| panic!("missing {needle} in {tx:?}")).1.x;
    let x_a1 = find_x("مرحبا");
    let x_harbor = find_x("Harbor");
    let x_north = find_x("North-4");
    let x_a2 = find_x("داخل");
    assert!(x_a2 < x_harbor && x_harbor < x_north && x_north < x_a1, "visual RTL+bdi order wrong: {tx:?}");
    let _ = (a1, a2);

    // LTR paragraph with embedded RTL words reverses RTL words while keeping LTR order.
    let mut t2 = T::new();
    let p2 = para(&mut t2, 400.0, |_| {});
    t2.text(p2, "Start مرحبا عالم End");
    let tr2 = t2.run();
    let tx2 = texts(&tr2);
    let find_x2 = |needle: &str| tx2.iter().find(|(s, _)| s.contains(needle)).unwrap_or_else(|| panic!("missing {needle} in {tx2:?}")).1.x;
    assert!(find_x2("Start") < find_x2("عالم") && find_x2("عالم") < find_x2("مرحبا") && find_x2("مرحبا") < find_x2("End"), "LTR+RTL order wrong: {tx2:?}");
}

#[test]
fn block_inside_inline_splits_inline_preserving_edges() {
    let mut t = T::new();
    let p = para(&mut t, 400.0, |_| {});
    let sp = t.span(p, |s| { s.padding.left = px(10.0); s.padding.right = px(12.0) });
    let before = t.text(sp, "before");
    let mid = t.el(sp, "div", |s| s.height = px(30.0));
    let after = t.text(sp, "after");
    let (tr, warnings) = t.run_w();
    assert!(!warnings.iter().any(|w| w.contains("block inside inline")), "{warnings:?}");
    eq(r(&tr, before).x, 10.0);
    eq(r(&tr, before).y, 0.0);
    eq(r(&tr, mid).x, 0.0);
    eq(r(&tr, mid).y, 16.0);
    eq(r(&tr, mid).h, 30.0);
    eq(r(&tr, after).x, 0.0);
    eq(r(&tr, after).y, 46.0);
    let sp_boxes: Vec<Rect> = tr.boxes.iter().filter(|b| b.node == Some(sp) && matches!(b.kind, BoxKind::Inline)).map(|b| b.rect).collect();
    assert_eq!(sp_boxes.len(), 2, "inline split into 2 pieces: {sp_boxes:?}");
    // First piece has left padding only (48 + 10 = 58); second piece has right padding only (40 + 12 = 52).
    eq(sp_boxes[0].w, 58.0);
    eq(sp_boxes[1].w, 52.0);

    // HN votearrow pattern: <a><div class="votearrow"></div></a>
    let mut t2 = T::new();
    let cen = t2.el(t2.html, "center", |s| s.text_align = TextAlign::Center);
    let a = t2.el(cen, "a", |s| s.display = Display::Inline);
    let arrow = t2.el(a, "div", |s| { s.width = px(10.0); s.height = px(10.0) });
    let (tr2, w2) = t2.run_w();
    assert!(w2.is_empty(), "{w2:?}");
    eq(r(&tr2, arrow).w, 10.0);
    eq(r(&tr2, arrow).h, 10.0);
}
