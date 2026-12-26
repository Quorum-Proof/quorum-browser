use super::*;
use std::time::Instant;

fn px(v: f32) -> Length { Length::Px(v) }

#[test]
fn ten_thousand_levels_do_not_overflow_the_stack() {
    let mut t = T::new();
    let mut p = t.html;
    for i in 0..10_000 {
        p = t.el(p, if i % 3 == 0 { "span" } else { "div" }, |s| { if i % 3 == 0 { s.display = Display::Inline } else { s.padding.left = px(0.01) } });
    }
    let leaf = t.text(p, "deep");
    // run on a small thread stack, as test threads and embedders do
    let tr = std::thread::Builder::new().stack_size(1 << 20).spawn(move || { let tr = t.run(); (tr, t) }).unwrap().join().unwrap();
    let (tr, t) = tr;
    let b = r(&tr, leaf);
    assert!(b.x > 60.0 && b.x < 70.0, "{b:?}");
    let _ = (tr.hit_test(&t.styles, Point { x: b.x + 1.0, y: b.y + 1.0 }), t);
}

#[test]
fn deep_flex_and_abs_nesting_finishes() {
    let mut t = T::new();
    let mut p = t.html;
    for i in 0..3_000 {
        p = t.el(p, "div", |s| { if i % 2 == 0 { s.display = Display::Flex } else { s.position = Position::Absolute } });
    }
    t.text(p, "x");
    let tr = std::thread::Builder::new().stack_size(1 << 20).spawn(move || t.run()).unwrap().join().unwrap();
    assert!(tr.boxes.len() > 3_000);
}

#[test]
fn hostile_numbers_do_not_poison_layout() {
    let mut t = T::new();
    let a = t.el(t.html, "div", |s| { s.width = px(1e30); s.height = px(f32::NAN); s.margin.left = px(-1e38); s.padding.top = px(f32::INFINITY) });
    let b = t.el(t.html, "div", |s| { s.width = Length::Percent(1e20); s.min_height = px(-5.0); s.font.size = 1e9; s.font.letter_spacing = f32::NAN });
    t.text(b, "big text");
    let c = t.el(t.html, "div", |s| { s.aspect_ratio = Some(0.0); s.line_height = Some(f32::INFINITY) });
    t.text(c, "x");
    let tr = t.run();
    for b in &tr.boxes { assert!(b.rect.x.is_finite() && b.rect.y.is_finite() && b.rect.w.is_finite() && b.rect.h.is_finite(), "{b:?}") }
    let _ = (r(&tr, a), r(&tr, b));
}

#[test]
fn empty_and_odd_documents() {
    let t = T { doc: Document::new(), ..T::new() };
    let tr = t.run();
    assert!(tr.boxes.is_empty());
    assert!(tr.hit_test(&t.styles, Point::default()).is_none());
    let mut t = T::new();
    t.styles.nodes.clear();
    assert!(t.run().boxes.is_empty());
    let mut t = T::new();
    let tb = t.el(t.html, "td", |s| s.display = Display::TableCell);
    t.text(tb, "orphan cell");
    let (tr, _) = t.run_w();
    assert!(tr.bounds(tb).is_some());
}

fn page(n: usize) -> T {
    let mut t = T::new();
    let body = t.el(t.html, "body", |s| s.margin.left = px(8.0));
    let mut count = 0;
    while count < n {
        let sec = t.el(body, "section", |s| { s.padding.top = px(4.0); s.margin.bottom = px(10.0) });
        let h = t.el(sec, "h2", |s| s.font.size = 24.0);
        t.text(h, "Section heading text");
        let ul = t.el(sec, "ul", |s| s.padding.left = px(40.0));
        for i in 0..8 {
            let li = t.el(ul, "li", |s| { s.display = Display::ListItem; s.list_style = "disc".into() });
            let a = t.span(li, |s| s.underline = true);
            t.text(a, "a link with some words");
            t.text(li, &format!(" and trailing words number {i} to wrap around the line"));
            count += 3;
        }
        let p = t.el(sec, "p", |s| s.text_align = TextAlign::Justify);
        t.text(p, &"Lorem ipsum dolor sit amet consectetur adipiscing elit. ".repeat(6));
        let fl = t.el(sec, "div", |s| { s.float = Float::Right; s.width = px(120.0); s.height = px(40.0) });
        let _ = fl;
        let ib = t.el(sec, "span", |s| { s.display = Display::InlineBlock; s.padding.left = px(3.0) });
        t.text(ib, "inline block");
        count += 8;
    }
    t
}

#[test]
fn twenty_thousand_elements_lay_out_fast() {
    let t = page(20_000);
    let start = Instant::now();
    let tr = t.run();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let hit_start = Instant::now();
    let _ = tr.hit_test(&t.styles, Point { x: 100.0, y: 500.0 });
    let hit_ms = hit_start.elapsed().as_secs_f64() * 1000.0;
    println!("20k elements: {} nodes, {} boxes, layout {ms:.1} ms, hit test {hit_ms:.1} ms", t.doc.len(), tr.boxes.len());
    assert!(t.doc.len() > 20_000);
    if !cfg!(debug_assertions) { assert!(ms < 500.0, "layout took {ms} ms") }
}

#[test]
fn public_layout_with_stub_fonts_and_warnings() {
    let mut t = T::new();
    let p = t.el(t.html, "p", |s| s.height = Length::Px(30.0));
    let a = t.span(p, |_| {});
    t.el(a, "div", |s| s.height = Length::Px(5.0));
    let li = t.el(t.html, "li", |s| { s.display = Display::ListItem; s.list_style = "klingon".into() });
    t.text(li, "x");
    let tree = layout(LayoutInput { doc: &t.doc, styles: &t.styles, fonts: &Fonts::default(), image_sizes: &t.imgs, form_values: &t.forms, view: t.view });
    assert_eq!(r(&tree, p).h, 30.0);
    let (_, w) = t.run_w();
    assert!(!w.iter().any(|w| w.contains("block inside inline")), "block-in-inline should split cleanly: {w:?}");
    assert!(w.iter().any(|w| w.contains("klingon")), "{w:?}");
}

#[test]
fn twenty_five_thousand_nodes_with_real_fonts() {
    let t = page(20_000);
    let fonts = Fonts::new();
    let start = Instant::now();
    let tr = layout(LayoutInput { doc: &t.doc, styles: &t.styles, fonts: &fonts, image_sizes: &t.imgs, form_values: &t.forms, view: t.view });
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("25k real-fonts (repeated): {} nodes, {} boxes, layout {ms:.1} ms", t.doc.len(), tr.boxes.len());
    assert!(t.doc.len() > 25_000);
    assert!(tr.boxes.len() > 20_000);
}

#[test]
fn twenty_five_thousand_nodes_unique_words_real_fonts() {
    let mut t = T::new();
    let body = t.el(t.html, "body", |s| s.margin.left = px(8.0));
    let mut count = 0usize;
    let mut w = 0usize;
    while count < 25_000 {
        let sec = t.el(body, "section", |s| s.margin.bottom = px(6.0));
        let h = t.el(sec, "h2", |s| s.font.size = 20.0);
        t.text(h, &format!("Heading alpha{w} beta{}", w + 1));
        w += 2;
        for _ in 0..10 {
            let p = t.el(sec, "p", |_| {});
            t.text(p, &format!("word{w} item{} token{} record{} value{} entry{}", w + 1, w + 2, w + 3, w + 4, w + 5));
            w += 6;
            count += 2;
        }
        count += 3;
    }
    let fonts = Fonts::new();
    let start = Instant::now();
    let tr = layout(LayoutInput { doc: &t.doc, styles: &t.styles, fonts: &fonts, image_sizes: &t.imgs, form_values: &t.forms, view: t.view });
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("25k real-fonts (unique): {} nodes, {} boxes, layout {ms:.1} ms", t.doc.len(), tr.boxes.len());
    assert!(t.doc.len() >= 25_000);
    assert!(tr.boxes.len() > 15_000);
}
