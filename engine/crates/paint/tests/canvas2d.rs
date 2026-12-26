use anvil_dom::Document;
use anvil_image::Bitmap;
use anvil_layout::{BoxKind, LayoutBox, LayoutTree};
use anvil_paint::canvas2d::color::parse_css_color;
use anvil_paint::canvas2d::context::{Canvas2d, MAX_CANVAS_DIM};
use anvil_paint::canvas2d::path::CanvasPath;
use anvil_paint::canvas2d::style::{
    CompositeOp, GradientDef, GradientKind, PaintStyle, PatternDef, RepeatMode,
};
use anvil_paint::canvas2d::text::{TextAlign, TextBaseline};
use anvil_paint::canvas2d::{
    drop_document, shared_system_fonts, with_doc_store, FillRule, LineCap, LineJoin, SkTransform,
};
use anvil_paint::{paint, PaintInput};
use anvil_text::Fonts;
use anvil_types::*;
use std::collections::HashMap;
use std::sync::Arc;

fn px(c: &Canvas2d, x: u32, y: u32) -> [u8; 4] {
    let (_, _, data) = c.get_image_data(x as i32, y as i32, 1, 1).unwrap();
    [data[0], data[1], data[2], data[3]]
}

fn bmp_px(bmp: &Bitmap, x: u32, y: u32) -> [u8; 4] {
    let off = ((y as usize) * (bmp.width as usize) + (x as usize)) * 4;
    [bmp.rgba[off], bmp.rgba[off + 1], bmp.rgba[off + 2], bmp.rgba[off + 3]]
}

#[test]
fn canvas_state_transforms_clip_and_clear() {
    let mut c = Canvas2d::new(100, 100, true);
    let grads = HashMap::new();
    let pats = HashMap::new();

    // Translate + save + clip + draw + restore
    c.translate(10.0, 20.0);
    c.state.fill_style = PaintStyle::Color(parse_css_color("#ff0000").unwrap());
    c.save();
    c.path.clear();
    c.path.rect(0.0, 0.0, 20.0, 20.0);
    c.clip(None, FillRule::Winding);
    c.fill_rect(0.0, 0.0, 50.0, 50.0, &grads, &pats);
    c.restore();

    // Inside clip (15, 25) is red; outside clip (40, 25) is transparent.
    assert_eq!(px(&c, 15, 25), [255, 0, 0, 255]);
    assert_eq!(px(&c, 40, 25), [0, 0, 0, 0]);

    // After restore, clip is gone so drawing at x=35 works.
    c.state.fill_style = PaintStyle::Color(parse_css_color("#00ff00").unwrap());
    c.fill_rect(30.0, 0.0, 20.0, 20.0, &grads, &pats);
    assert_eq!(px(&c, 45, 25), [0, 255, 0, 255]);

    // clearRect clears part of the red rect
    c.clear_rect(0.0, 0.0, 10.0, 10.0);
    assert_eq!(px(&c, 12, 22), [0, 0, 0, 0]);
    assert_eq!(px(&c, 25, 35), [255, 0, 0, 255]);
}

#[test]
fn canvas_gradients_and_patterns() {
    let mut c = Canvas2d::new(120, 60, true);
    let mut grads = HashMap::new();
    let mut pats = HashMap::new();

    // Linear gradient red -> blue across x=0..60
    let mut lg = GradientDef {
        kind: GradientKind::Linear { x0: 0.0, y0: 0.0, x1: 60.0, y1: 0.0 },
        stops: vec![],
    };
    lg.add_stop(0.0, parse_css_color("#ff0000").unwrap());
    lg.add_stop(1.0, parse_css_color("#0000ff").unwrap());
    grads.insert(1, lg);
    c.state.fill_style = PaintStyle::Gradient(1);
    c.fill_rect(0.0, 0.0, 60.0, 30.0, &grads, &pats);
    let left = px(&c, 2, 15);
    let mid = px(&c, 30, 15);
    let right = px(&c, 58, 15);
    assert!(left[0] > 230 && left[2] < 25, "left={left:?}");
    assert!(mid[0] > 100 && mid[2] > 100, "mid={mid:?}");
    assert!(right[2] > 230 && right[0] < 25, "right={right:?}");

    // Radial gradient yellow center -> green edge
    let mut rg = GradientDef {
        kind: GradientKind::Radial { x0: 90.0, y0: 15.0, r0: 0.0, x1: 90.0, y1: 15.0, r1: 15.0 },
        stops: vec![],
    };
    rg.add_stop(0.0, parse_css_color("#ffff00").unwrap());
    rg.add_stop(1.0, parse_css_color("#008000").unwrap());
    grads.insert(2, rg);
    c.state.fill_style = PaintStyle::Gradient(2);
    c.fill_rect(60.0, 0.0, 60.0, 30.0, &grads, &pats);
    let center = px(&c, 90, 15);
    let edge = px(&c, 108, 15);
    assert!(center[0] > 230 && center[1] > 230 && center[2] < 20, "center={center:?}");
    assert!(edge[0] < 20 && edge[1] > 100 && edge[2] < 20, "edge={edge:?}");

    // Conic gradient
    let mut cg = GradientDef {
        kind: GradientKind::Conic { start_angle: 0.0, x: 30.0, y: 45.0 },
        stops: vec![],
    };
    cg.add_stop(0.0, parse_css_color("#ff0000").unwrap());
    cg.add_stop(0.5, parse_css_color("#0000ff").unwrap());
    cg.add_stop(1.0, parse_css_color("#ff0000").unwrap());
    grads.insert(3, cg);
    c.state.fill_style = PaintStyle::Gradient(3);
    c.fill_rect(0.0, 30.0, 60.0, 30.0, &grads, &pats);
    assert!(px(&c, 45, 45)[0] > 200);
    assert!(px(&c, 15, 45)[2] > 200);

    // Pattern repeat-x from 4x4 tile
    let mut tile = Canvas2d::new(4, 4, true);
    tile.state.fill_style = PaintStyle::Color(parse_css_color("#ff00ff").unwrap());
    tile.fill_rect(0.0, 0.0, 4.0, 4.0, &grads, &pats);
    let pm = tile.snapshot_pixmap().unwrap();
    pats.insert(
        1,
        PatternDef {
            pixmap: pm,
            repeat: RepeatMode::RepeatX,
            transform: SkTransform::from_translate(60.0, 30.0),
            tainted: false,
        },
    );
    c.state.fill_style = PaintStyle::Pattern(1);
    c.fill_rect(60.0, 30.0, 60.0, 30.0, &grads, &pats);
    assert_eq!(px(&c, 75, 31), [255, 0, 255, 255]);
    assert_eq!(px(&c, 75, 45), [0, 0, 0, 0]);
}

#[test]
fn canvas_paths_hit_testing_curves_and_dashes() {
    let mut c = Canvas2d::new(100, 100, true);
    let grads = HashMap::new();
    let pats = HashMap::new();

    // Path2D with SVG d string (square with inner hole for evenodd test)
    let mut outer = CanvasPath::from_svg_d("M 10 10 H 90 V 90 H 10 Z");
    let inner = CanvasPath::from_svg_d("M 30 30 H 70 V 70 H 30 Z");
    outer.add_path(&inner, None);

    assert!(c.is_point_in_path(Some(&outer), 50.0, 50.0, FillRule::Winding));
    assert!(!c.is_point_in_path(Some(&outer), 50.0, 50.0, FillRule::EvenOdd));
    assert!(c.is_point_in_path(Some(&outer), 20.0, 20.0, FillRule::EvenOdd));

    c.state.line_width = 6.0;
    c.state.line_cap = LineCap::Round;
    c.state.line_join = LineJoin::Round;
    assert!(c.is_point_in_stroke(Some(&outer), 10.0, 50.0));
    assert!(!c.is_point_in_stroke(Some(&outer), 50.0, 50.0));

    // Fill with evenodd -> center (50, 50) stays empty while border (20, 20) is filled
    c.state.fill_style = PaintStyle::Color(parse_css_color("#00aaff").unwrap());
    c.fill(Some(&outer), FillRule::EvenOdd, &grads, &pats);
    assert_eq!(px(&c, 20, 20), [0, 170, 255, 255]);
    assert_eq!(px(&c, 50, 50), [0, 0, 0, 0]);

    // Dashed stroke across middle
    c.path.clear();
    c.path.move_to(0.0, 50.0);
    c.path.line_to(100.0, 50.0);
    c.state.stroke_style = PaintStyle::Color(parse_css_color("#ffaa00").unwrap());
    c.state.line_width = 4.0;
    c.state.line_cap = LineCap::Butt;
    c.state.line_dash = vec![10.0, 10.0];
    c.stroke(None, &grads, &pats);
    assert_eq!(px(&c, 45, 50), [255, 170, 0, 255]);
    assert_eq!(px(&c, 55, 50), [0, 0, 0, 0]);

    // roundRect corner clipping check
    let mut p2 = CanvasPath::new();
    p2.round_rect(0.0, 0.0, 40.0, 40.0, [(10.0, 10.0); 4]);
    assert!(c.is_point_in_path(Some(&p2), 20.0, 20.0, FillRule::Winding));
    assert!(!c.is_point_in_path(Some(&p2), 1.0, 1.0, FillRule::Winding));
}

#[test]
fn canvas_text_measure_fill_and_stroke() {
    let fonts = shared_system_fonts();
    let mut c = Canvas2d::new(260, 100, true);
    let grads = HashMap::new();
    let pats = HashMap::new();

    assert!(c.set_font("bold 24px sans-serif"));
    let m = c.measure_text(&fonts, "Hello");
    assert!(m.width > 30.0 && m.width < 150.0, "unexpected width {}", m.width);
    assert!(m.font_bounding_box_ascent > 10.0);

    c.state.fill_style = PaintStyle::Color(parse_css_color("#ffffff").unwrap());
    c.state.text_align = TextAlign::Left;
    c.state.text_baseline = TextBaseline::Top;
    c.fill_text(&fonts, "Hello", 10.0, 10.0, None, &grads, &pats);

    let (_, _, bytes) = c.get_image_data(10, 10, 120, 35).unwrap();
    let ink: usize = bytes.chunks_exact(4).filter(|p| p[3] > 32).count();
    assert!(ink > 100, "fillText should draw visible ink, got {ink}");

    // strokeText in lower band
    c.state.stroke_style = PaintStyle::Color(parse_css_color("#38bdf8").unwrap());
    c.state.line_width = 2.0;
    c.stroke_text(&fonts, "HI", 10.0, 52.0, None, &grads, &pats);
    let (_, _, stroke_bytes) = c.get_image_data(10, 50, 80, 40).unwrap();
    let stroke_ink: usize = stroke_bytes.chunks_exact(4).filter(|p| p[3] > 32 && p[2] > 150).count();
    assert!(stroke_ink > 40, "strokeText should draw visible cyan outline, got {stroke_ink}");
}

#[test]
fn canvas_composite_shadow_image_data_taint_and_limits() {
    let mut c = Canvas2d::new(100, 100, true);
    let grads = HashMap::new();
    let pats = HashMap::new();

    // Shadow casts dark pixels offset by (+8, +8)
    c.state.shadow_color = parse_css_color("rgba(0, 0, 0, 1)").unwrap();
    c.state.shadow_blur = 4.0;
    c.state.shadow_offset_x = 8.0;
    c.state.shadow_offset_y = 8.0;
    c.state.fill_style = PaintStyle::Color(parse_css_color("#ff0000").unwrap());
    c.fill_rect(10.0, 10.0, 20.0, 20.0, &grads, &pats);
    assert_eq!(px(&c, 20, 20), [255, 0, 0, 255]);
    assert!(px(&c, 34, 34)[3] > 100, "shadow should appear offset at (34, 34)");

    // Unbounded composite mode `copy` clears everything outside new shape
    c.state.shadow_blur = 0.0;
    c.state.shadow_color = Color::TRANSPARENT;
    c.state.composite_op = CompositeOp::Copy;
    c.state.fill_style = PaintStyle::Color(parse_css_color("#0000ff").unwrap());
    c.fill_rect(60.0, 60.0, 20.0, 20.0, &grads, &pats);
    assert_eq!(px(&c, 20, 20), [0, 0, 0, 0]);
    assert_eq!(px(&c, 70, 70), [0, 0, 255, 255]);

    // putImageData + getImageData round-trip
    let patch = vec![10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255];
    c.put_image_data(&patch, 2, 2, 5, 5, 0, 0, 2, 2);
    let (_, _, readback) = c.get_image_data(5, 5, 2, 2).unwrap();
    assert_eq!(readback, patch);

    // Tainting via tainted drawImage refuses getImageData & encode
    let mut src = Canvas2d::new(10, 10, true);
    src.state.fill_style = PaintStyle::Color(parse_css_color("#00ff00").unwrap());
    src.fill_rect(0.0, 0.0, 10.0, 10.0, &grads, &pats);
    let src_pm = src.snapshot_pixmap().unwrap();
    c.state.composite_op = CompositeOp::SourceOver;
    c.draw_image_pixmap(&src_pm, 0.0, 0.0, 10.0, 10.0, 0.0, 0.0, 10.0, 10.0, true);
    assert!(!c.origin_clean);
    let err = c.get_image_data(0, 0, 1, 1).unwrap_err();
    assert!(err.message.starts_with("SecurityError:"), "got {}", err.message);
    let enc_err = c.encode("image/png", None).unwrap_err();
    assert!(enc_err.message.starts_with("SecurityError:"), "got {}", enc_err.message);

    // Oversized canvas hits store size limit gracefully
    let key = 0xDEAD_BEEF_usize;
    with_doc_store(key, |store| {
        assert!(store.ensure_canvas(NodeId(1), MAX_CANVAS_DIM + 1, 10, true).is_err());
        assert!(store.ensure_canvas(NodeId(2), 5000, 5000, true).is_err());
    });
    drop_document(key);
}

#[test]
fn canvas_paints_into_page_with_object_fit() {
    let mut doc = Document::new();
    let html = doc.create_element("html");
    doc.append(Document::ROOT, html);
    let body = doc.create_element("body");
    doc.append(html, body);
    let c_fill = doc.create_element("canvas");
    doc.set_attr(c_fill, "width", "40");
    doc.set_attr(c_fill, "height", "20");
    doc.append(body, c_fill);
    let c_contain = doc.create_element("canvas");
    doc.set_attr(c_contain, "width", "40");
    doc.set_attr(c_contain, "height", "20");
    doc.append(body, c_contain);
    let c_cover = doc.create_element("canvas");
    doc.set_attr(c_cover, "width", "40");
    doc.set_attr(c_cover, "height", "20");
    doc.append(body, c_cover);

    let doc_key = &doc as *const Document as usize;
    let grads = HashMap::new();
    let pats = HashMap::new();
    // Paint identical 40x20 pattern on all 3 canvases: left 10px red, middle 20px green, right 10px blue
    with_doc_store(doc_key, |store| {
        for nid in [c_fill, c_contain, c_cover] {
            store.ensure_canvas(nid, 40, 20, true).unwrap();
            let c = store.canvases.get_mut(&nid).unwrap();
            c.state.fill_style = PaintStyle::Color(parse_css_color("#dc1e1e").unwrap());
            c.fill_rect(0.0, 0.0, 10.0, 20.0, &grads, &pats);
            c.state.fill_style = PaintStyle::Color(parse_css_color("#1eb43c").unwrap());
            c.fill_rect(10.0, 0.0, 20.0, 20.0, &grads, &pats);
            c.state.fill_style = PaintStyle::Color(parse_css_color("#1e5adc").unwrap());
            c.fill_rect(30.0, 0.0, 10.0, 20.0, &grads, &pats);
        }
    });

    let mut styles = StyleMap::default();
    let mut bg = ComputedStyle {
        display: Display::Block,
        ..Default::default()
    };
    bg.background_color = Color::WHITE;
    styles.nodes.insert(body, Arc::new(bg));

    let make_canvas_style = |fit: ObjectFit| {
        let mut s = ComputedStyle {
            display: Display::Block,
            ..Default::default()
        };
        s.background_color = Color { r: 240, g: 210, b: 30, a: 255 }; // yellow letterbox
        s.object_fit = fit;
        Arc::new(s)
    };
    styles.nodes.insert(c_fill, make_canvas_style(ObjectFit::Fill));
    styles.nodes.insert(c_contain, make_canvas_style(ObjectFit::Contain));
    styles.nodes.insert(c_cover, make_canvas_style(ObjectFit::Cover));

    let boxes = vec![
        LayoutBox {
            node: Some(body),
            pseudo: None,
            kind: BoxKind::Block,
            rect: Rect::new(0.0, 0.0, 180.0, 60.0),
            content: Rect::new(0.0, 0.0, 180.0, 60.0),
            children: vec![1, 2, 3],
            parent: None,
            fixed: false,
        },
        LayoutBox {
            node: Some(c_fill),
            pseudo: None,
            kind: BoxKind::Replaced,
            rect: Rect::new(10.0, 10.0, 40.0, 40.0),
            content: Rect::new(10.0, 10.0, 40.0, 40.0),
            children: Vec::new(),
            parent: Some(0),
            fixed: false,
        },
        LayoutBox {
            node: Some(c_contain),
            pseudo: None,
            kind: BoxKind::Replaced,
            rect: Rect::new(60.0, 10.0, 40.0, 40.0),
            content: Rect::new(60.0, 10.0, 40.0, 40.0),
            children: Vec::new(),
            parent: Some(0),
            fixed: false,
        },
        LayoutBox {
            node: Some(c_cover),
            pseudo: None,
            kind: BoxKind::Replaced,
            rect: Rect::new(110.0, 10.0, 40.0, 40.0),
            content: Rect::new(110.0, 10.0, 40.0, 40.0),
            children: Vec::new(),
            parent: Some(0),
            fixed: false,
        },
    ];
    let layout = LayoutTree {
        boxes,
        root: Some(0),
        page: Size { w: 180.0, h: 60.0 },
        ..Default::default()
    };
    let fonts = Fonts::default();
    let images = HashMap::new();
    let node_images = HashMap::new();
    let input = PaintInput {
        doc: &doc,
        styles: &styles,
        layout: &layout,
        fonts: &fonts,
        images: &images,
        node_images: &node_images,
        view: Viewport { width: 180.0, height: 60.0, scale: 1.0 },
        scroll: Point::default(),
        clip: Rect::new(0.0, 0.0, 180.0, 60.0),
        transparent: false,
    };
    let bmp = paint(input).unwrap();

    // Fill (10..50, 10..50): stretched full height -> top-left red, bottom-center green
    assert!(bmp_px(&bmp, 14, 12)[0] > 200 && bmp_px(&bmp, 14, 12)[1] < 50);
    assert!(bmp_px(&bmp, 30, 48)[1] > 150 && bmp_px(&bmp, 30, 48)[0] < 50);

    // Contain (60..100, 10..50): 40x20 centered at y=20..40 -> y=12 yellow letterbox, y=30 green
    assert!(bmp_px(&bmp, 80, 12)[0] > 220 && bmp_px(&bmp, 80, 12)[1] > 190);
    assert!(bmp_px(&bmp, 80, 30)[1] > 150 && bmp_px(&bmp, 80, 30)[0] < 50);

    // Cover (110..150, 10..50): 80x40 centered, clipped to middle 40px -> green at left & right edges!
    assert!(bmp_px(&bmp, 114, 30)[1] > 150 && bmp_px(&bmp, 114, 30)[0] < 50);
    assert!(bmp_px(&bmp, 146, 30)[1] > 150 && bmp_px(&bmp, 146, 30)[0] < 50);

    drop_document(doc_key);
}
