use anvil_dom::Document;
use anvil_image::Bitmap;
use anvil_layout::{BoxKind, LayoutBox, LayoutTree};
use anvil_paint::{
    paint, paint_strips, paint_with_glyphs, paint_with_options, GlyphProvider, PaintInput,
};
use anvil_text::{Fonts, Glyph, GlyphImage, ShapedText};
use anvil_types::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Test helpers: synthetic bitmap font + pixel assertions + PNG writer
// ---------------------------------------------------------------------------

const RED: Color = Color { r: 220, g: 30, b: 30, a: 255 };
const GREEN: Color = Color { r: 30, g: 180, b: 60, a: 255 };
const BLUE: Color = Color { r: 30, g: 90, b: 220, a: 255 };
const YELLOW: Color = Color { r: 240, g: 210, b: 30, a: 255 };
const PURPLE: Color = Color { r: 150, g: 40, b: 200, a: 255 };
const CYAN: Color = Color { r: 20, g: 190, b: 210, a: 255 };
const ORANGE: Color = Color { r: 240, g: 130, b: 20, a: 255 };
const MAGENTA: Color = Color { r: 220, g: 30, b: 160, a: 255 };
const DARK: Color = Color { r: 30, g: 35, b: 45, a: 255 };

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r, g, b, a }
}

fn pixel(bmp: &Bitmap, x: u32, y: u32) -> [u8; 4] {
    assert!(
        x < bmp.width && y < bmp.height,
        "pixel ({x},{y}) out of bounds {}x{}",
        bmp.width,
        bmp.height
    );
    let idx = ((y as usize) * (bmp.width as usize) + (x as usize)) * 4;
    [
        bmp.rgba[idx],
        bmp.rgba[idx + 1],
        bmp.rgba[idx + 2],
        bmp.rgba[idx + 3],
    ]
}

fn assert_pixel_near(bmp: &Bitmap, x: u32, y: u32, expected: Color, tol: u8, label: &str) {
    let p = pixel(bmp, x, y);
    let dr = (p[0] as i16 - expected.r as i16).abs();
    let dg = (p[1] as i16 - expected.g as i16).abs();
    let db = (p[2] as i16 - expected.b as i16).abs();
    let da = (p[3] as i16 - expected.a as i16).abs();
    assert!(
        dr <= tol as i16 && dg <= tol as i16 && db <= tol as i16 && da <= tol as i16,
        "{label} at ({x},{y}): got rgba({},{},{},{}), expected rgba({},{},{},{}) (tol {tol})",
        p[0],
        p[1],
        p[2],
        p[3],
        expected.r,
        expected.g,
        expected.b,
        expected.a
    );
}

fn count_pixels(
    bmp: &Bitmap,
    xs: std::ops::Range<u32>,
    ys: std::ops::Range<u32>,
    pred: impl Fn([u8; 4]) -> bool,
) -> usize {
    let mut n = 0;
    for y in ys {
        for x in xs.clone() {
            if pred(pixel(bmp, x, y)) {
                n += 1;
            }
        }
    }
    n
}

fn save_png(path: &std::path::Path, bmp: &Bitmap) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create sample dir");
    }
    let file = std::fs::File::create(path).expect("create png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), bmp.width, bmp.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("write png header");
    writer.write_image_data(&bmp.rgba).expect("write png data");
}

fn sample_dir() -> PathBuf {
    if let Ok(t) = std::env::var("CARGO_TARGET_DIR") {
        PathBuf::from(t).join("paint-samples")
    } else {
        PathBuf::from("target").join("paint-samples")
    }
}

/// 5x7 crisp bitmap font + color emoji glyph (id = 9999) with subpixel horizontal filtering.
struct MockFonts {
    calls: RefCell<Vec<(u16, f32, f32)>>,
}

impl MockFonts {
    fn new() -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
        }
    }

    fn glyph_5x7(ch: char) -> [u8; 7] {
        match ch.to_ascii_uppercase() {
            'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
            'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
            'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
            'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
            'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
            'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
            'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
            'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
            'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
            'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
            'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
            'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
            'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
            'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
            'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
            'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
            'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
            'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
            'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
            'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
            'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
            'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
            'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
            'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
            'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
            'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
            '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
            '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
            '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
            '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
            '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
            '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
            '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
            '•' => [0b00000, 0b01110, 0b11111, 0b11111, 0b11111, 0b01110, 0b00000],
            ' ' => [0; 7],
            '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
            _ => [0b11111, 0b10001, 0b10101, 0b10101, 0b10101, 0b10001, 0b11111],
        }
    }
}

impl GlyphProvider for MockFonts {
    fn shape(&self, text: &str, font: &FontSpec, _rtl: bool) -> ShapedText {
        let adv = (font.size * 0.62).max(5.0);
        let mut x = 0.0f32;
        let mut glyphs = Vec::new();
        for (byte_idx, ch) in text.char_indices() {
            let id = if ch == '★' { 9999 } else { ch as u32 as u16 };
            glyphs.push(Glyph {
                font: 1,
                id,
                x,
                y: 0.0,
                advance: adv,
                cluster: byte_idx as u32,
            });
            x += adv + font.letter_spacing;
        }
        ShapedText {
            glyphs,
            width: x,
            ascent: font.size * 0.8,
            descent: font.size * 0.2,
            line_gap: 0.0,
        }
    }

    fn glyph(&self, _font: u32, id: u16, size: f32, subpixel_x: f32) -> Option<Arc<GlyphImage>> {
        self.calls.borrow_mut().push((id, size, subpixel_x));
        if id == 9999 {
            // 8x8 color emoji: gold center with red border.
            let (w, h) = (8u32, 8u32);
            let mut data = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let off = ((y * w + x) * 4) as usize;
                    let border = x == 0 || y == 0 || x == w - 1 || y == h - 1;
                    if border {
                        data[off..off + 4].copy_from_slice(&[230, 40, 40, 255]);
                    } else {
                        data[off..off + 4].copy_from_slice(&[255, 210, 20, 255]);
                    }
                }
            }
            return Some(Arc::new(GlyphImage {
                left: 0,
                top: h as i32,
                width: w,
                height: h,
                color: true,
                data,
            }));
        }

        let ch = char::from_u32(id as u32).unwrap_or('?');
        let rows = Self::glyph_5x7(ch);
        let scale = ((size / 9.0).round() as u32).clamp(1, 8);
        let raw_w = 5 * scale;
        let raw_h = 7 * scale;
        // Add 1 extra pixel column to linearly shift coverage by subpixel_x!
        let out_w = raw_w + 1;
        let mut data = vec![0u8; (out_w * raw_h) as usize];
        let frac = subpixel_x.clamp(0.0, 1.0);

        for gy in 0..7u32 {
            let bits = rows[gy as usize];
            for gx in 0..5u32 {
                let on = ((bits >> (4 - gx)) & 1) != 0;
                if !on {
                    continue;
                }
                for sy in 0..scale {
                    let py = gy * scale + sy;
                    for sx in 0..scale {
                        let px = gx * scale + sx;
                        let c0 = ((1.0 - frac) * 255.0).round() as u16;
                        let c1 = (frac * 255.0).round() as u16;
                        let i0 = (py * out_w + px) as usize;
                        let i1 = (py * out_w + px + 1) as usize;
                        data[i0] = (data[i0] as u16 + c0).min(255) as u8;
                        data[i1] = (data[i1] as u16 + c1).min(255) as u8;
                    }
                }
            }
        }

        Some(Arc::new(GlyphImage {
            left: 0,
            top: raw_h as i32,
            width: out_w,
            height: raw_h,
            color: false,
            data,
        }))
    }
}

/// Convenient builder for hand-constructing Document + StyleMap + LayoutTree in tests.
struct Scene {
    doc: Document,
    styles: StyleMap,
    layout: LayoutTree,
    images: HashMap<String, Arc<Bitmap>>,
    node_images: HashMap<NodeId, String>,
    fonts: Fonts,
    view: Viewport,
    scroll: Point,
    transparent: bool,
}

impl Scene {
    fn new(w: f32, h: f32) -> Self {
        let mut doc = Document::new();
        let html = doc.create_element("html");
        doc.append(Document::ROOT, html);
        let mut styles = StyleMap::default();
        let mut html_style = ComputedStyle {
            display: Display::Block,
            ..Default::default()
        };
        html_style.font.size = 14.0;
        styles.nodes.insert(html, Arc::new(html_style));

        let root_box = LayoutBox {
            node: Some(html),
            pseudo: None,
            kind: BoxKind::Block,
            rect: Rect::new(0.0, 0.0, w, h),
            content: Rect::new(0.0, 0.0, w, h),
            children: Vec::new(),
            parent: None,
            fixed: false,
        };
        let layout = LayoutTree {
            boxes: vec![root_box],
            root: Some(0),
            page: Size { w, h },
            ..Default::default()
        };
        Self {
            doc,
            styles,
            layout,
            images: HashMap::new(),
            node_images: HashMap::new(),
            fonts: Fonts::default(),
            view: Viewport {
                width: w,
                height: h,
                scale: 1.0,
            },
            scroll: Point::default(),
            transparent: false,
        }
    }

    fn root_node(&self) -> NodeId {
        self.layout.boxes[0].node.unwrap()
    }

    fn set_style(&mut self, node: NodeId, style: ComputedStyle) {
        self.styles.nodes.insert(node, Arc::new(style));
    }

    fn add_box(
        &mut self,
        parent_box: usize,
        tag: &str,
        kind: BoxKind,
        rect: Rect,
        style: ComputedStyle,
    ) -> (NodeId, usize) {
        let parent_node = self.layout.boxes[parent_box].node.unwrap_or(self.root_node());
        let nid = self.doc.create_element(tag);
        self.doc.append(parent_node, nid);
        self.styles.nodes.insert(nid, Arc::new(style));
        let idx = self.layout.boxes.len();
        self.layout.boxes.push(LayoutBox {
            node: Some(nid),
            pseudo: None,
            kind,
            rect,
            content: rect,
            children: Vec::new(),
            parent: Some(parent_box),
            fixed: false,
        });
        self.layout.boxes[parent_box].children.push(idx);
        (nid, idx)
    }

    fn add_text_box(
        &mut self,
        parent_box: usize,
        text: &str,
        rect: Rect,
        baseline: f32,
        style: ComputedStyle,
        glyphs: &dyn GlyphProvider,
    ) -> (NodeId, usize) {
        let parent_node = self.layout.boxes[parent_box].node.unwrap_or(self.root_node());
        let nid = self.doc.create_text(text);
        self.doc.append(parent_node, nid);
        let shaped = glyphs.shape(text, &style.font, style.rtl);
        self.styles.nodes.insert(nid, Arc::new(style));
        let idx = self.layout.boxes.len();
        self.layout.boxes.push(LayoutBox {
            node: Some(nid),
            pseudo: None,
            kind: BoxKind::Text {
                text: text.to_string(),
                shaped,
                baseline,
            },
            rect,
            content: rect,
            children: Vec::new(),
            parent: Some(parent_box),
            fixed: false,
        });
        self.layout.boxes[parent_box].children.push(idx);
        (nid, idx)
    }

    fn render(&self, clip: Rect, glyphs: &dyn GlyphProvider) -> Result<Bitmap> {
        paint_with_glyphs(
            PaintInput {
                doc: &self.doc,
                styles: &self.styles,
                layout: &self.layout,
                fonts: &self.fonts,
                images: &self.images,
                node_images: &self.node_images,
                view: self.view,
                scroll: self.scroll,
                clip,
                transparent: self.transparent,
            },
            glyphs,
        )
    }
}

fn block_style(bg: Color) -> ComputedStyle {
    ComputedStyle {
        display: Display::Block,
        background_color: bg,
        ..Default::default()
    }
}

fn make_quadrant_bitmap(w: u32, h: u32) -> Arc<Bitmap> {
    let mut rgba_buf = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let c = match (x < w / 2, y < h / 2) {
                (true, true) => RED,
                (false, true) => GREEN,
                (true, false) => BLUE,
                (false, false) => YELLOW,
            };
            let off = ((y * w + x) * 4) as usize;
            rgba_buf[off..off + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }
    Arc::new(Bitmap {
        width: w,
        height: h,
        rgba: rgba_buf,
    })
}

// ---------------------------------------------------------------------------
// 1. CSS 2.1 Appendix E stacking order & stacking context isolation
// ---------------------------------------------------------------------------

#[test]
fn stacking_appendix_e_layers_and_isolation() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(140.0, 140.0);

    // Stacking context root container at (10,10,120,120) with gray background (step 1).
    let gray = rgba(120, 120, 120, 255);
    let mut root_sc_style = block_style(gray);
    root_sc_style.position = Position::Relative;
    root_sc_style.z_index = Some(0);
    let (_, container) = sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 120.0, 120.0), root_sc_style);

    // Step 2: negative z-index (-1) child (PURPLE) covers (20..110, 20..110) — ABOVE root gray bg, BELOW blocks!
    let mut neg_s = block_style(PURPLE);
    neg_s.position = Position::Absolute;
    neg_s.z_index = Some(-1);
    sc.add_box(container, "div", BoxKind::Block, Rect::new(20.0, 20.0, 90.0, 90.0), neg_s);

    // Step 3: Block 1 (BLUE) with an Inline child (YELLOW) that extends right into Block 2!
    let (_, b1) = sc.add_box(container, "div", BoxKind::Block, Rect::new(25.0, 25.0, 40.0, 40.0), block_style(BLUE));
    let inl_s = ComputedStyle {
        display: Display::Inline,
        background_color: YELLOW,
        ..Default::default()
    };
    sc.add_box(b1, "span", BoxKind::Inline, Rect::new(35.0, 35.0, 50.0, 20.0), inl_s);

    // Step 3: Block 2 (RED) overlaps Block 1 & its inline span — Block 2's bg MUST sit BELOW Block 1's yellow inline!
    sc.add_box(container, "div", BoxKind::Block, Rect::new(50.0, 25.0, 50.0, 50.0), block_style(RED));

    // Step 4: Float (GREEN) overlaps Block 2 (RED) and Inline (YELLOW) — ABOVE red block bg, BELOW yellow inline!
    let mut fl_s = block_style(GREEN);
    fl_s.float = Float::Left;
    sc.add_box(container, "div", BoxKind::Block, Rect::new(55.0, 30.0, 35.0, 40.0), fl_s);

    // Step 6: positioned z-index: auto (CYAN) overlaps inline — ABOVE yellow inline!
    let mut auto_z = block_style(CYAN);
    auto_z.position = Position::Relative;
    let (_, auto_z_box) = sc.add_box(container, "div", BoxKind::Block, Rect::new(75.0, 35.0, 30.0, 30.0), auto_z);

    // Child with z-index: 10 inside z-index: auto MUST ESCAPE (auto_z is NOT a stacking context)
    // and paint ABOVE sibling z-index: 2!
    let mut escaped = block_style(ORANGE);
    escaped.position = Position::Absolute;
    escaped.z_index = Some(10);
    sc.add_box(auto_z_box, "div", BoxKind::Block, Rect::new(30.0, 80.0, 25.0, 25.0), escaped);

    // Real stacking context with z-index: 1 trapping a z-index: 999 child (YELLOW)
    // so it stays BEHIND sibling z-index: 2 (MAGENTA)!
    let mut sc1 = block_style(DARK);
    sc1.position = Position::Absolute;
    sc1.z_index = Some(1);
    let (_, sc1_box) = sc.add_box(container, "div", BoxKind::Block, Rect::new(65.0, 80.0, 30.0, 30.0), sc1);
    let mut trapped = block_style(YELLOW);
    trapped.position = Position::Absolute;
    trapped.z_index = Some(999);
    sc.add_box(sc1_box, "div", BoxKind::Block, Rect::new(65.0, 80.0, 30.0, 30.0), trapped);

    // Sibling stacking context z-index: 2 (MAGENTA) covers BOTH (30,80) and (65,80).
    let mut sc2 = block_style(MAGENTA);
    sc2.position = Position::Absolute;
    sc2.z_index = Some(2);
    sc.add_box(container, "div", BoxKind::Block, Rect::new(25.0, 85.0, 80.0, 20.0), sc2);

    let bmp = sc.render(Rect::new(0.0, 0.0, 140.0, 140.0), &mf).unwrap();

    // Verify every single Appendix E step!
    assert_pixel_near(&bmp, 15, 15, gray, 0, "step 1 root SC background");
    assert_pixel_near(&bmp, 22, 22, PURPLE, 0, "step 2 z=-1 above root bg");
    assert_pixel_near(&bmp, 30, 30, BLUE, 0, "step 3 block 1 above z=-1");
    assert_pixel_near(&bmp, 52, 28, RED, 0, "step 3 block 2 above block 1 bg");
    assert_pixel_near(&bmp, 60, 62, GREEN, 0, "step 4 float above block 2 bg");
    assert_pixel_near(&bmp, 65, 45, YELLOW, 0, "step 5 inline from block 1 above float & block 2");
    assert_pixel_near(&bmp, 80, 45, CYAN, 0, "step 6 positioned z:auto above inline");
    assert_pixel_near(&bmp, 40, 92, ORANGE, 0, "z=10 inside z:auto escapes above z=2");
    assert_pixel_near(&bmp, 80, 92, MAGENTA, 0, "z=999 inside z=1 trapped behind z=2");
}

// ---------------------------------------------------------------------------
// 2. Canvas background propagation (html & body) + transparent page
// ---------------------------------------------------------------------------

#[test]
fn canvas_background_propagation_and_transparency() {
    let mf = MockFonts::new();

    // Case A: transparent html, semi-transparent body propagates once to whole canvas over white.
    let mut sc = Scene::new(100.0, 100.0);
    let body_bg = rgba(255, 0, 0, 128);
    sc.add_box(0, "body", BoxKind::Block, Rect::new(20.0, 20.0, 60.0, 60.0), block_style(body_bg));
    let bmp = sc.render(Rect::new(0.0, 0.0, 100.0, 100.0), &mf).unwrap();
    // 50% red over opaque white => rgb(255, 127, 127), identical outside AND inside body box (no double blend!).
    assert_pixel_near(&bmp, 5, 5, rgba(255, 127, 127, 255), 2, "propagated outside body");
    assert_pixel_near(&bmp, 50, 50, rgba(255, 127, 127, 255), 2, "not double-painted inside body");

    // Case B: transparent: true -> preserves alpha=128 over transparent backdrop!
    sc.transparent = true;
    let bmp_t = sc.render(Rect::new(0.0, 0.0, 100.0, 100.0), &mf).unwrap();
    assert_pixel_near(&bmp_t, 5, 5, rgba(255, 0, 0, 128), 2, "transparent canvas with body bg");
    assert_pixel_near(&bmp_t, 50, 50, rgba(255, 0, 0, 128), 2, "transparent canvas no double blend");

    // Case C: html has green bg AND body has blue bg -> html propagates to canvas, body paints its own box.
    let mut sc2 = Scene::new(100.0, 100.0);
    sc2.set_style(sc2.root_node(), block_style(GREEN));
    sc2.add_box(0, "body", BoxKind::Block, Rect::new(20.0, 20.0, 60.0, 60.0), block_style(BLUE));
    let bmp2 = sc2.render(Rect::new(0.0, 0.0, 100.0, 100.0), &mf).unwrap();
    assert_pixel_near(&bmp2, 5, 5, GREEN, 0, "html bg propagated");
    assert_pixel_near(&bmp2, 50, 50, BLUE, 0, "body paints own box when html propagated");

    // Case D: transparent: true with no backgrounds -> pure transparent (0,0,0,0).
    let mut sc3 = Scene::new(40.0, 40.0);
    sc3.transparent = true;
    let bmp3 = sc3.render(Rect::new(0.0, 0.0, 40.0, 40.0), &mf).unwrap();
    assert_pixel_near(&bmp3, 10, 10, Color::TRANSPARENT, 0, "pure transparent page");
}

// ---------------------------------------------------------------------------
// 3. Background images (size, position, repeat) & gradients (linear, radial, repeating)
// ---------------------------------------------------------------------------

fn stop_pct(color: Color, pct: f32) -> ColorStop {
    ColorStop {
        color,
        pos: Some(Length::Percent(pct)),
    }
}

fn bg_layer(image: BackgroundImage) -> BackgroundLayer {
    BackgroundLayer {
        image,
        size: BgSize::Auto,
        pos: (Length::Px(0.0), Length::Px(0.0)),
        repeat: (false, false),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
    }
}

#[test]
fn background_images_size_position_and_repeat() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(220.0, 120.0);
    sc.images.insert("https://ex/quad.png".into(), make_quadrant_bitmap(8, 8));

    // Box 1: no-repeat, centered 50% 50%, Fixed(20px, 20px) on 60x60 box -> lands at (20..40, 20..40).
    let mut s1 = block_style(Color::WHITE);
    s1.background.push(BackgroundLayer {
        image: BackgroundImage::Url("https://ex/quad.png".into()),
        size: BgSize::Fixed(Length::Px(20.0), Length::Px(20.0)),
        pos: (Length::Percent(50.0), Length::Percent(50.0)),
        repeat: (false, false),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 60.0, 60.0), s1);

    // Box 2: repeat-x only at top (8x8 tile across 64px width).
    let mut s2 = block_style(Color::WHITE);
    s2.background.push(BackgroundLayer {
        image: BackgroundImage::Url("https://ex/quad.png".into()),
        size: BgSize::Auto,
        pos: (Length::Px(0.0), Length::Px(0.0)),
        repeat: (true, false),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(80.0, 10.0, 64.0, 40.0), s2);

    // Box 3: repeat both axes (8x8 tile across 40x40).
    let mut s3 = block_style(Color::WHITE);
    s3.background.push(BackgroundLayer {
        image: BackgroundImage::Url("https://ex/quad.png".into()),
        size: BgSize::Auto,
        pos: (Length::Px(0.0), Length::Px(0.0)),
        repeat: (true, true),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(160.0, 10.0, 40.0, 40.0), s3);

    let bmp = sc.render(Rect::new(0.0, 0.0, 220.0, 120.0), &mf).unwrap();

    // Box 1: (10,10) + (20,20) = (30,30)..=(50,50)
    assert_pixel_near(&bmp, 15, 15, Color::WHITE, 0, "no-repeat outside centered tile");
    assert_pixel_near(&bmp, 33, 33, RED, 5, "centered tile TL red");
    assert_pixel_near(&bmp, 46, 33, GREEN, 5, "centered tile TR green");
    assert_pixel_near(&bmp, 33, 46, BLUE, 5, "centered tile BL blue");
    assert_pixel_near(&bmp, 46, 46, YELLOW, 5, "centered tile BR yellow");

    // Box 2: repeat-x at y=10..18, white below y=18.
    assert_pixel_near(&bmp, 81, 11, RED, 5, "repeat-x tile 0 TL");
    assert_pixel_near(&bmp, 89, 11, RED, 5, "repeat-x tile 1 TL");
    assert_pixel_near(&bmp, 97, 11, RED, 5, "repeat-x tile 2 TL");
    assert_pixel_near(&bmp, 81, 25, Color::WHITE, 0, "repeat-x does not repeat vertically");

    // Box 3: repeat-x & repeat-y at (160 + 2*8 + 1, 10 + 3*8 + 1) = (177, 35) -> TL of tile (2,3) = RED!
    assert_pixel_near(&bmp, 177, 35, RED, 5, "repeat-xy tile (2,3) TL red");
    assert_pixel_near(&bmp, 181, 39, YELLOW, 5, "repeat-xy tile (2,3) BR yellow");

    // Box 4: BgSize::Cover & BgSize::Contain + layer order (layer 0 paints ON TOP of layer 1)
    let mut sc2 = Scene::new(140.0, 70.0);
    sc2.images.insert("https://ex/quad.png".into(), make_quadrant_bitmap(8, 8));
    let mut s_cov = block_style(Color::WHITE);
    // Layer 0 (top): small blue linear fill? No, quadrant scaled Cover over 100x40 -> 100x100 centered
    s_cov.background.push(BackgroundLayer {
        image: BackgroundImage::Url("https://ex/quad.png".into()),
        size: BgSize::Cover,
        pos: (Length::Percent(50.0), Length::Percent(50.0)),
        repeat: (false, false),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
    });
    // Layer 1 (bottom): solid purple linear gradient — must be occluded by layer 0!
    s_cov.background.push(bg_layer(BackgroundImage::Linear {
        dir: LinearDirection::Angle(90.0),
        stops: vec![stop_pct(PURPLE, 0.0), stop_pct(PURPLE, 100.0)],
        repeating: false,
    }));
    sc2.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 100.0, 40.0), s_cov);
    let bmp2 = sc2.render(Rect::new(0.0, 0.0, 140.0, 70.0), &mf).unwrap();
    // 100x100 image centered in 100x40 -> y spans -30..70, so box y=10..50 sees top half (y=0..20 of box) RED/GREEN and bottom half BLUE/YELLOW!
    assert_pixel_near(&bmp2, 25, 15, RED, 5, "BgSize::Cover layer 0 occludes layer 1 (TL red)");
    assert_pixel_near(&bmp2, 95, 45, YELLOW, 5, "BgSize::Cover layer 0 (BR yellow)");
}

#[test]
fn gradients_linear_radial_and_repeating() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(260.0, 220.0);

    // 1. Linear 90deg (left red -> right blue)
    let mut g1 = block_style(Color::TRANSPARENT);
    g1.background.push(bg_layer(BackgroundImage::Linear {
        dir: LinearDirection::Angle(90.0),
        stops: vec![stop_pct(RED, 0.0), stop_pct(BLUE, 100.0)],
        repeating: false,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 100.0, 40.0), g1);

    // 2. Repeating linear 90deg every 25% (hard stripes: 0..12.5% red, 12.5%..25% blue)
    let mut g2 = block_style(Color::TRANSPARENT);
    g2.background.push(bg_layer(BackgroundImage::Linear {
        dir: LinearDirection::Angle(90.0),
        stops: vec![
            stop_pct(RED, 0.0),
            stop_pct(RED, 12.5),
            stop_pct(BLUE, 12.5),
            stop_pct(BLUE, 25.0),
        ],
        repeating: true,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 60.0, 100.0, 40.0), g2);

    // 3. Radial circle (center red -> corner blue)
    let mut g3 = block_style(Color::TRANSPARENT);
    g3.background.push(bg_layer(BackgroundImage::Radial {
        stops: vec![stop_pct(RED, 0.0), stop_pct(BLUE, 100.0)],
        circle: true,
        size: RadialSize::Extent(RadialExtent::FarthestCorner),
        center: (Length::Percent(50.0), Length::Percent(50.0)),
        repeating: false,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(130.0, 10.0, 100.0, 100.0), g3);

    // 4. Radial ellipse on wide 200x60 box
    let mut g4 = block_style(Color::TRANSPARENT);
    g4.background.push(bg_layer(BackgroundImage::Radial {
        stops: vec![stop_pct(YELLOW, 0.0), stop_pct(PURPLE, 100.0)],
        circle: false,
        size: RadialSize::Extent(RadialExtent::FarthestCorner),
        center: (Length::Percent(50.0), Length::Percent(50.0)),
        repeating: false,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 130.0, 200.0, 60.0), g4);

    let bmp = sc.render(Rect::new(0.0, 0.0, 260.0, 220.0), &mf).unwrap();

    // Linear 90deg checks
    assert_pixel_near(&bmp, 11, 30, RED, 10, "linear 90deg left red");
    assert_pixel_near(&bmp, 108, 30, BLUE, 10, "linear 90deg right blue");
    let mid = pixel(&bmp, 60, 30);
    assert!(
        (mid[0] as i16 - 125).abs() < 20 && (mid[2] as i16 - 125).abs() < 20,
        "linear midpoint expected purple blend, got {:?}",
        mid
    );

    // Repeating linear checks (25px period: 0..12 red, 13..24 blue, 25..37 red, 38..49 blue, ...)
    assert_pixel_near(&bmp, 10 + 5, 80, RED, 5, "repeating stripe 0 red");
    assert_pixel_near(&bmp, 10 + 18, 80, BLUE, 5, "repeating stripe 0 blue");
    assert_pixel_near(&bmp, 10 + 30, 80, RED, 5, "repeating stripe 1 red");
    assert_pixel_near(&bmp, 10 + 44, 80, BLUE, 5, "repeating stripe 1 blue");
    assert_pixel_near(&bmp, 10 + 80, 80, RED, 5, "repeating stripe 3 red");

    // Radial circle checks: center red, equidistant points (+30,0) and (0,+30) match!
    assert_pixel_near(&bmp, 180, 60, RED, 8, "radial circle center red");
    let px_right = pixel(&bmp, 210, 60);
    let px_down = pixel(&bmp, 180, 90);
    assert!((px_right[0] as i16 - px_down[0] as i16).abs() <= 4, "radial circle symmetry");
    assert_pixel_near(&bmp, 131, 11, BLUE, 12, "radial circle corner blue");

    // Radial ellipse checks on 200x60 (center = (110, 160)):
    // (110 + 25, 160) has normalized radius 25 / (100*sqrt(2)) = 0.177 (mostly yellow),
    // whereas (110, 160 + 25) has normalized radius 25 / (30*sqrt(2)) = 0.589 (much more purple)!
    let horiz = pixel(&bmp, 135, 160);
    let vert = pixel(&bmp, 110, 185);
    assert!(
        horiz[1] > vert[1] + 40,
        "ellipse must stretch wider horizontally than vertically: horiz={horiz:?} vert={vert:?}"
    );
}

// ---------------------------------------------------------------------------
// 4. Borders: all 10 styles, mitred corners, CSS triangle, border-radius
// ---------------------------------------------------------------------------

#[test]
fn borders_all_styles_miters_and_radii() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(340.0, 220.0);

    // 1. Mitred 4-color solid border at (10,10,60,60) width 16px
    let mut miter = block_style(Color::WHITE);
    miter.border = Sides {
        top: Border { width: 16.0, style: BorderStyle::Solid, color: RED },
        right: Border { width: 16.0, style: BorderStyle::Solid, color: GREEN },
        bottom: Border { width: 16.0, style: BorderStyle::Solid, color: BLUE },
        left: Border { width: 16.0, style: BorderStyle::Solid, color: YELLOW },
    };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 60.0, 60.0), miter);

    // 2. Double border 9px at (80,10,60,60)
    let mut dbl = block_style(Color::WHITE);
    let bd = Border { width: 9.0, style: BorderStyle::Double, color: BLUE };
    dbl.border = Sides { top: bd, right: bd, bottom: bd, left: bd };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(80.0, 10.0, 60.0, 60.0), dbl);

    // 3. Dashed border 4px at (150,10,80,60)
    let mut dsh = block_style(Color::WHITE);
    let bdash = Border { width: 4.0, style: BorderStyle::Dashed, color: RED };
    dsh.border = Sides { top: bdash, right: bdash, bottom: bdash, left: bdash };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(150.0, 10.0, 80.0, 60.0), dsh);

    // 4. Dotted border 6px at (240,10,80,60)
    let mut dot = block_style(Color::WHITE);
    let bdot = Border { width: 6.0, style: BorderStyle::Dotted, color: GREEN };
    dot.border = Sides { top: bdot, right: bdot, bottom: bdot, left: bdot };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(240.0, 10.0, 80.0, 60.0), dot);

    // 5. Outset, Inset, Ridge, Groove (10px gray) at y=90
    let base_gray = rgba(140, 140, 140, 255);
    for (i, st) in [
        BorderStyle::Outset,
        BorderStyle::Inset,
        BorderStyle::Ridge,
        BorderStyle::Groove,
    ]
    .into_iter()
    .enumerate()
    {
        let mut s = block_style(Color::WHITE);
        let b = Border { width: 12.0, style: st, color: base_gray };
        s.border = Sides { top: b, right: b, bottom: b, left: b };
        sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0 + i as f32 * 70.0, 90.0, 60.0, 60.0), s);
    }

    // 6. Rounded solid border at (290, 90, 40, 40) radius 16px, border 6px
    let mut rnd = block_style(YELLOW);
    let br = Border { width: 6.0, style: BorderStyle::Solid, color: PURPLE };
    rnd.border = Sides { top: br, right: br, bottom: br, left: br };
    rnd.radius = [Length::Px(16.0); 4];
    sc.add_box(0, "div", BoxKind::Block, Rect::new(290.0, 90.0, 40.0, 40.0), rnd);

    // 7. Hidden & None borders must NOT paint at (10, 165, 50, 40)
    let mut none_s = block_style(Color::WHITE);
    none_s.border = Sides {
        top: Border { width: 10.0, style: BorderStyle::None, color: RED },
        right: Border { width: 10.0, style: BorderStyle::Hidden, color: RED },
        bottom: Border { width: 10.0, style: BorderStyle::None, color: RED },
        left: Border { width: 10.0, style: BorderStyle::Hidden, color: RED },
    };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 165.0, 50.0, 40.0), none_s);

    // 8. CSS 0x0 triangle (bottom border red, left/right transparent) at (80, 165, 40, 40)
    let mut tri = block_style(Color::TRANSPARENT);
    tri.border = Sides {
        top: Border::default(),
        right: Border { width: 20.0, style: BorderStyle::Solid, color: Color::TRANSPARENT },
        bottom: Border { width: 40.0, style: BorderStyle::Solid, color: RED },
        left: Border { width: 20.0, style: BorderStyle::Solid, color: Color::TRANSPARENT },
    };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(80.0, 165.0, 40.0, 40.0), tri);

    let bmp = sc.render(Rect::new(0.0, 0.0, 340.0, 220.0), &mf).unwrap();

    // Mitred corner checks around top-left (10,10): diagonal is dx == dy, ZERO white AA seam on diagonal!
    assert_pixel_near(&bmp, 10 + 12, 10 + 4, RED, 2, "top miter above diagonal");
    assert_pixel_near(&bmp, 10 + 4, 10 + 12, YELLOW, 2, "left miter below diagonal");
    let diag = pixel(&bmp, 10 + 8, 10 + 8);
    assert!(
        diag[2] < 60,
        "miter diagonal must not bleed white background seam: got {diag:?}"
    );
    assert_pixel_near(&bmp, 10 + 55, 10 + 30, GREEN, 2, "right solid border");
    assert_pixel_near(&bmp, 10 + 30, 10 + 55, BLUE, 2, "bottom solid border");

    // Double border: outer stripe (y=11), gap (y=14), inner stripe (y=17)
    assert_pixel_near(&bmp, 110, 11, BLUE, 5, "double outer stripe");
    assert_pixel_near(&bmp, 110, 14, Color::WHITE, 5, "double middle gap");
    assert_pixel_near(&bmp, 110, 17, BLUE, 5, "double inner stripe");

    // Dashed border: scan top edge (y=12, x=155..225) for both colored and white pixels
    let dash_colored = (155..225).filter(|&x| pixel(&bmp, x, 12)[0] > 180 && pixel(&bmp, x, 12)[1] < 80).count();
    let dash_gaps = (155..225).filter(|&x| pixel(&bmp, x, 12)[1] > 200).count();
    assert!(dash_colored > 15 && dash_gaps > 10, "dashed border needs runs & gaps: {dash_colored} / {dash_gaps}");

    // Dotted border: scan top edge (y=13, x=245..315) for both green dots and white gaps
    let dot_colored = (245..315).filter(|&x| pixel(&bmp, x, 13)[1] > 150 && pixel(&bmp, x, 13)[0] < 100).count();
    let dot_gaps = (245..315).filter(|&x| pixel(&bmp, x, 13)[0] > 200 && pixel(&bmp, x, 13)[2] > 200).count();
    assert!(dot_colored > 10 && dot_gaps > 15, "dotted border needs dots & gaps: {dot_colored} / {dot_gaps}");

    // Outset (x=10): top lighter than bottom; Inset (x=80): top darker than bottom
    assert!(pixel(&bmp, 40, 95)[0] > pixel(&bmp, 40, 145)[0] + 40, "outset top > bottom");
    assert!(pixel(&bmp, 110, 95)[0] + 40 < pixel(&bmp, 110, 145)[0], "inset top < bottom");
    // Ridge (x=150): outer top (y=92) > inner top (y=99); Groove (x=220): outer top < inner top
    assert!(pixel(&bmp, 180, 92)[0] > pixel(&bmp, 180, 99)[0] + 40, "ridge outer > inner");
    assert!(pixel(&bmp, 250, 92)[0] + 40 < pixel(&bmp, 250, 99)[0], "groove outer < inner");

    // Rounded border: sharp corner (290,90) clipped to white, top border purple, center yellow
    assert_pixel_near(&bmp, 290, 90, Color::WHITE, 2, "rounded outer corner white");
    assert_pixel_near(&bmp, 310, 92, PURPLE, 5, "rounded top border purple");
    assert_pixel_near(&bmp, 310, 110, YELLOW, 2, "rounded center yellow");

    // None & Hidden border: stays white
    assert_pixel_near(&bmp, 35, 168, Color::WHITE, 0, "border-style: none draws nothing");
    assert_pixel_near(&bmp, 57, 185, Color::WHITE, 0, "border-style: hidden draws nothing");

    // CSS triangle: top-left outside triangle is white, bottom center inside triangle is red
    assert_pixel_near(&bmp, 84, 170, Color::WHITE, 0, "outside CSS triangle");
    assert_pixel_near(&bmp, 100, 198, RED, 2, "inside CSS triangle");
}

// ---------------------------------------------------------------------------
// 5. Box shadows (outer, inset, blur, spread)
// ---------------------------------------------------------------------------

#[test]
fn box_shadows_outer_inset_blur_spread() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(260.0, 140.0);

    // 1. Outer sharp shadow on TRANSPARENT box -> proves cutout inside box!
    let mut s1 = block_style(Color::TRANSPARENT);
    s1.shadows.push(Shadow {
        dx: 10.0,
        dy: 10.0,
        blur: 0.0,
        spread: 0.0,
        color: RED,
        inset: false,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(20.0, 20.0, 40.0, 40.0), s1);

    // 2. Outer blurred + spread shadow on white box
    let mut s2 = block_style(Color::WHITE);
    s2.shadows.push(Shadow {
        dx: 0.0,
        dy: 0.0,
        blur: 14.0,
        spread: 4.0,
        color: Color::BLACK,
        inset: false,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(100.0, 30.0, 50.0, 50.0), s2);

    // 3. Inset shadow (sharp offset + blurred)
    let mut s3 = block_style(Color::WHITE);
    s3.shadows.push(Shadow {
        dx: 8.0,
        dy: 8.0,
        blur: 6.0,
        spread: 0.0,
        color: BLUE,
        inset: true,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(180.0, 30.0, 60.0, 60.0), s3);

    let bmp = sc.render(Rect::new(0.0, 0.0, 260.0, 140.0), &mf).unwrap();

    // Box 1: interior (40,40) MUST stay white (transparent box cutouts outer shadow!), offset (65,45) is RED!
    assert_pixel_near(&bmp, 40, 40, Color::WHITE, 0, "outer shadow never draws inside element");
    assert_pixel_near(&bmp, 65, 45, RED, 2, "outer shadow right overhang");
    assert_pixel_near(&bmp, 45, 65, RED, 2, "outer shadow bottom overhang");

    // Box 2: blurred shadow fades monotonically outward past spread (+4px -> x=154, +8px -> x=158, +14px -> x=164)
    let p_near = pixel(&bmp, 152, 55)[0];
    let p_mid = pixel(&bmp, 157, 55)[0];
    let p_far = pixel(&bmp, 165, 55)[0];
    assert!(
        p_near < p_mid && p_mid < p_far,
        "blurred outer shadow should fade smoothly: near={p_near} mid={p_mid} far={p_far}"
    );

    // Box 3: inset shadow darkens/blues top-left interior (182,32), leaves center (210,60) white,
    // and NEVER leaks outside at (177, 55)!
    assert_pixel_near(&bmp, 177, 55, Color::WHITE, 0, "inset shadow does not leak outside");
    assert_pixel_near(&bmp, 225, 75, Color::WHITE, 5, "inset shadow away from offset edge stays white");
    let inset_px = pixel(&bmp, 182, 32);
    assert!(
        inset_px[2] > 180 && inset_px[0] < 120,
        "inset shadow top-left interior should be tinted blue, got {inset_px:?}"
    );
}

// ---------------------------------------------------------------------------
// 6. Text: subpixel placement, color, emoji, underline, line-through, text-shadow
// ---------------------------------------------------------------------------

#[test]
fn text_subpixel_color_emoji_decorations_and_shadow() {
    let mf = MockFonts::new();

    // Part A: subpixel x=10.0 vs x=10.5 changes both subpixel_x call arg AND pixel center-of-mass!
    let measure_com = |x_pos: f32| -> (f32, f32) {
        let m = MockFonts::new();
        let mut sc = Scene::new(50.0, 30.0);
        let mut st = ComputedStyle::default();
        st.font.size = 18.0;
        st.color = Color::BLACK;
        sc.add_text_box(0, "|", Rect::new(x_pos, 4.0, 20.0, 20.0), 16.0, st, &m);
        let bmp = sc.render(Rect::new(0.0, 0.0, 50.0, 30.0), &m).unwrap();
        let mut w_sum = 0.0f32;
        let mut x_sum = 0.0f32;
        for y in 0..bmp.height {
            for x in 0..bmp.width {
                let darkness = (255 - pixel(&bmp, x, y)[0]) as f32;
                w_sum += darkness;
                x_sum += darkness * x as f32;
            }
        }
        assert!(w_sum > 100.0, "glyph produced no pixels");
        let sub_arg = m.calls.borrow().first().unwrap().2;
        (x_sum / w_sum, sub_arg)
    };
    let (com0, sub0) = measure_com(10.0);
    let (com5, sub5) = measure_com(10.5);
    assert!(sub0.abs() < 0.01 && (sub5 - 0.5).abs() < 0.01, "subpixel args: {sub0}, {sub5}");
    assert!(
        ((com5 - com0) - 0.5).abs() < 0.1,
        "center of mass must shift by +0.5px: com0={com0}, com5={com5}"
    );

    // Part B: color, emoji, underline, line-through, text-shadow
    let mut sc = Scene::new(220.0, 120.0);

    // Colored text + underline + line-through + text shadow
    let mut ts = ComputedStyle::default();
    ts.font.size = 18.0;
    ts.color = RED;
    ts.underline = true;
    ts.line_through = true;
    ts.text_shadows.push(Shadow {
        dx: 4.0,
        dy: 4.0,
        blur: 0.0,
        spread: 0.0,
        color: BLUE,
        inset: false,
    });
    sc.add_text_box(0, "HI", Rect::new(15.0, 15.0, 80.0, 28.0), 20.0, ts, &mf);

    // Color emoji '★' with text color BLUE must still paint gold/red emoji pixels!
    let mut es = ComputedStyle::default();
    es.font.size = 18.0;
    es.color = BLUE;
    sc.add_text_box(0, "★", Rect::new(120.0, 15.0, 30.0, 28.0), 20.0, es, &mf);

    // Blurred text shadow
    let mut bs = ComputedStyle::default();
    bs.font.size = 18.0;
    bs.color = Color::BLACK;
    bs.text_shadows.push(Shadow {
        dx: 0.0,
        dy: 10.0,
        blur: 6.0,
        spread: 0.0,
        color: GREEN,
        inset: false,
    });
    sc.add_text_box(0, "HI", Rect::new(15.0, 60.0, 80.0, 28.0), 20.0, bs, &mf);

    let bmp = sc.render(Rect::new(0.0, 0.0, 220.0, 120.0), &mf).unwrap();

    // Count red glyph pixels, blue sharp shadow pixels, underline below baseline (y=36..40),
    // and line-through across middle (y=28..32).
    let has_red = (15..70).any(|x| (20..36).any(|y| pixel(&bmp, x, y)[0] > 200 && pixel(&bmp, x, y)[2] < 60));
    let has_blue_shadow = (15..75).any(|x| (24..44).any(|y| pixel(&bmp, x, y)[2] > 180 && pixel(&bmp, x, y)[0] < 60));
    assert!(has_red, "red text glyphs missing");
    assert!(has_blue_shadow, "blue text shadow missing");

    // Underline below baseline (baseline_y = 15 + 20 = 35, underline ~ y=36..38)
    let underline_red = (15..37).filter(|&x| pixel(&bmp, x, 37)[0] > 200 && pixel(&bmp, x, 37)[2] < 60).count();
    assert!(underline_red >= 15, "underline line missing at y=37 (got {underline_red} red px)");

    // Line-through across glyph middle (baseline_y - 14.4*0.35 ≈ 30)
    let strike_red = (15..37).filter(|&x| pixel(&bmp, x, 30)[0] > 200 && pixel(&bmp, x, 30)[2] < 60).count();
    assert!(strike_red >= 15, "line-through missing at y=30 (got {strike_red} red px)");

    // Color emoji at (120, 35 - 8 = 27) -> center (124, 31) MUST be gold (255, 210, 20), NOT blue!
    assert_pixel_near(&bmp, 124, 31, rgba(255, 210, 20, 255), 5, "color emoji center gold");
    assert_pixel_near(&bmp, 120, 27, rgba(230, 40, 40, 255), 5, "color emoji border red");

    // Blurred green text shadow below y=80
    let green_halo = count_pixels(&bmp, 15..60, 84..96, |p| {
        (p[1] as i16) > (p[0] as i16) + 10 && (p[1] as i16) > (p[2] as i16) + 10
    }) > 0;
    assert!(green_halo, "blurred green text shadow halo missing");
}

// ---------------------------------------------------------------------------
// 7. Replaced images with all 5 ObjectFit modes
// ---------------------------------------------------------------------------

#[test]
fn replaced_images_all_object_fit_modes() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(320.0, 80.0);
    // 20x10 wide image: left 5px RED, middle 10px GREEN, right 5px BLUE
    let mut raw = vec![0u8; 20 * 10 * 4];
    for y in 0..10 {
        for x in 0..20 {
            let c = if x < 5 { RED } else if x < 15 { GREEN } else { BLUE };
            let off = (y * 20 + x) * 4;
            raw[off..off + 4].copy_from_slice(&[c.r, c.g, c.b, 255]);
        }
    }
    sc.images.insert(
        "https://ex/wide.png".into(),
        Arc::new(Bitmap {
            width: 20,
            height: 10,
            rgba: raw,
        }),
    );

    let modes = [
        (ObjectFit::Fill, 10.0, 40.0),
        (ObjectFit::Contain, 60.0, 40.0),
        (ObjectFit::Cover, 110.0, 40.0),
        (ObjectFit::None, 160.0, 40.0),
        (ObjectFit::ScaleDown, 210.0, 40.0),
        (ObjectFit::ScaleDown, 260.0, 10.0), // smaller than 20x10 -> shrinks to 10x5
    ];
    for (fit, x, sz) in modes {
        let mut st = block_style(YELLOW);
        st.object_fit = fit;
        let (nid, _) = sc.add_box(0, "img", BoxKind::Replaced, Rect::new(x, 10.0, sz, sz), st);
        sc.node_images.insert(nid, "https://ex/wide.png".into());
    }

    let bmp = sc.render(Rect::new(0.0, 0.0, 320.0, 80.0), &mf).unwrap();

    // Fill (10..50, 10..50): stretches full height, left is red, center green, right blue.
    assert_pixel_near(&bmp, 12, 12, RED, 5, "Fill top-left red");
    assert_pixel_near(&bmp, 30, 48, GREEN, 5, "Fill bottom-center green");
    assert_pixel_near(&bmp, 48, 30, BLUE, 5, "Fill right blue");

    // Contain (60..100, 10..50): 40x20 centered -> y=20..40; y=12 and y=48 are yellow letterbox!
    assert_pixel_near(&bmp, 80, 12, YELLOW, 2, "Contain top letterbox");
    assert_pixel_near(&bmp, 80, 30, GREEN, 5, "Contain center green");
    assert_pixel_near(&bmp, 80, 48, YELLOW, 2, "Contain bottom letterbox");

    // Cover (110..150, 10..50): scales 20x10 -> 80x40 centered, clipped to middle 40px -> GREEN across box!
    assert_pixel_near(&bmp, 114, 30, GREEN, 5, "Cover left cropped to middle green");
    assert_pixel_near(&bmp, 146, 30, GREEN, 5, "Cover right cropped to middle green");

    // None (160..200, 10..50): 20x10 centered -> x=170..190, y=25..35
    assert_pixel_near(&bmp, 165, 30, YELLOW, 2, "None outside left");
    assert_pixel_near(&bmp, 180, 30, GREEN, 5, "None center green");
    assert_pixel_near(&bmp, 180, 15, YELLOW, 2, "None outside top");

    // ScaleDown in 40x40 (210..250): does NOT upscale -> stays 20x10 centered like None
    assert_pixel_near(&bmp, 215, 30, YELLOW, 2, "ScaleDown does not upscale");
    assert_pixel_near(&bmp, 230, 30, GREEN, 5, "ScaleDown 40x40 center green");

    // ScaleDown in 10x10 (260..270, 10..20): shrinks to 10x5 centered (y=12..17)
    assert_pixel_near(&bmp, 265, 11, YELLOW, 2, "ScaleDown 10x10 top letterbox");
    assert_pixel_near(&bmp, 265, 15, GREEN, 5, "ScaleDown 10x10 center green");
}

// ---------------------------------------------------------------------------
// 8. Form controls & list markers
// ---------------------------------------------------------------------------

#[test]
fn form_controls_and_list_markers() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(260.0, 180.0);

    // Checked & unchecked checkbox
    let (cb1, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(10.0, 10.0, 20.0, 20.0), ComputedStyle::default());
    sc.doc.set_attr(cb1, "type", "checkbox");
    let (cb2, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(40.0, 10.0, 20.0, 20.0), ComputedStyle::default());
    sc.doc.set_attr(cb2, "type", "checkbox");
    sc.doc.set_attr(cb2, "checked", "");

    // Unchecked & checked radio
    let (r1, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(70.0, 10.0, 20.0, 20.0), ComputedStyle::default());
    sc.doc.set_attr(r1, "type", "radio");
    let (r2, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(100.0, 10.0, 20.0, 20.0), ComputedStyle::default());
    sc.doc.set_attr(r2, "type", "radio");
    sc.doc.set_attr(r2, "checked", "");

    // Text input with value
    let (ti, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(10.0, 45.0, 110.0, 26.0), ComputedStyle::default());
    sc.doc.set_attr(ti, "type", "text");
    sc.doc.set_attr(ti, "value", "HI");

    // Select with selected option
    let (sel, _) = sc.add_box(0, "select", BoxKind::Replaced, Rect::new(130.0, 45.0, 110.0, 26.0), ComputedStyle::default());
    let opt = sc.doc.create_element("option");
    sc.doc.set_attr(opt, "selected", "");
    let ot = sc.doc.create_text("OPT");
    sc.doc.append(opt, ot);
    sc.doc.append(sel, opt);

    // Button
    let (btn, _) = sc.add_box(0, "button", BoxKind::Block, Rect::new(10.0, 85.0, 80.0, 28.0), ComputedStyle::default());
    let bt = sc.doc.create_text("OK");
    sc.doc.append(btn, bt);

    // Hidden input must paint nothing
    let (hid, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(100.0, 85.0, 40.0, 28.0), ComputedStyle::default());
    sc.doc.set_attr(hid, "type", "hidden");

    // List markers: disc, circle, square, and text "1."
    let mut m_disc = ComputedStyle { color: RED, ..Default::default() };
    m_disc.font.size = 20.0;
    sc.add_box(0, "li", BoxKind::Marker { text: "•".into() }, Rect::new(10.0, 130.0, 20.0, 20.0), m_disc);

    let mut m_circ = ComputedStyle { color: BLUE, ..Default::default() };
    m_circ.font.size = 20.0;
    sc.add_box(0, "li", BoxKind::Marker { text: "◦".into() }, Rect::new(40.0, 130.0, 20.0, 20.0), m_circ);

    let mut m_sq = ComputedStyle { color: GREEN, ..Default::default() };
    m_sq.font.size = 20.0;
    sc.add_box(0, "li", BoxKind::Marker { text: "▪".into() }, Rect::new(70.0, 130.0, 20.0, 20.0), m_sq);

    let mut m_txt = ComputedStyle { color: Color::BLACK, ..Default::default() };
    m_txt.font.size = 16.0;
    sc.add_box(0, "li", BoxKind::Marker { text: "1.".into() }, Rect::new(100.0, 130.0, 30.0, 20.0), m_txt);

    let bmp = sc.render(Rect::new(0.0, 0.0, 260.0, 180.0), &mf).unwrap();

    // Unchecked checkbox: white center; Checked checkbox: blue background + white checkmark pixels!
    assert_pixel_near(&bmp, 20, 20, Color::WHITE, 2, "unchecked checkbox center white");
    let cb_blue = count_pixels(&bmp, 42..58, 12..28, |p| p[2] > 200 && p[0] < 50);
    let cb_tick = count_pixels(&bmp, 42..58, 12..28, |p| p[0] > 220 && p[1] > 220 && p[2] > 220);
    assert!(cb_blue > 80 && cb_tick > 10, "checked checkbox needs blue fill ({cb_blue}) and white tick ({cb_tick})");

    // Radio unchecked (center white) vs checked (center blue dot)
    assert_pixel_near(&bmp, 80, 20, Color::WHITE, 2, "unchecked radio center white");
    assert_pixel_near(&bmp, 110, 20, rgba(0, 117, 255, 255), 5, "checked radio center blue dot");

    // Text input: has border + dark text pixels inside
    let input_dark = count_pixels(&bmp, 12..50, 48..68, |p| p[0] < 80);
    assert!(input_dark > 10, "text input value pixels missing");

    // Select: chevron pixels on right side (x=220..238, y=50..66)
    let chev_dark = count_pixels(&bmp, 220..238, 50..66, |p| p[0] < 100);
    assert!(chev_dark >= 5, "select dropdown chevron missing");

    // Button: gray background at (15, 90) + dark label text near center
    assert_pixel_near(&bmp, 15, 90, rgba(239, 239, 239, 255), 5, "button default gray fill");
    let btn_text = count_pixels(&bmp, 30..70, 90..108, |p| p[0] < 80);
    assert!(btn_text > 10, "button label text missing");

    // Hidden input: pure white
    assert_pixel_near(&bmp, 120, 99, Color::WHITE, 0, "hidden input draws nothing");

    // List markers:
    // Disc centered at (20, 140) -> center RED
    assert_pixel_near(&bmp, 20, 140, RED, 5, "disc marker center red");
    // Circle centered at (50, 140) -> center WHITE (hollow!), ring has BLUE
    assert_pixel_near(&bmp, 50, 140, Color::WHITE, 5, "circle marker hollow center");
    let ring_blue = count_pixels(&bmp, 44..57, 134..147, |p| p[2] > 150 && p[0] < 100);
    assert!(ring_blue >= 8, "circle marker ring pixels missing");
    // Square centered at (80, 140) -> center AND corner green
    assert_pixel_near(&bmp, 80, 140, GREEN, 5, "square marker center green");
    assert_pixel_near(&bmp, 78, 138, GREEN, 10, "square marker corner green");
    // Text marker "1." at (100..125, 130..150)
    let txt_dark = count_pixels(&bmp, 100..125, 130..150, |p| p[0] < 80);
    assert!(txt_dark >= 8, "text marker '1.' pixels missing");

    // Fallback Display::ListItem bullet (no explicit BoxKind::Marker child)
    let mut sc_li = Scene::new(100.0, 40.0);
    let mut li_s = ComputedStyle {
        display: Display::ListItem,
        color: PURPLE,
        list_style: "disc".into(),
        ..Default::default()
    };
    li_s.font.size = 16.0;
    sc_li.add_box(0, "li", BoxKind::Block, Rect::new(30.0, 10.0, 60.0, 20.0), li_s);
    let bmp_li = sc_li.render(Rect::new(0.0, 0.0, 100.0, 40.0), &mf).unwrap();
    let bullet_px = count_pixels(&bmp_li, 12..28, 12..28, |p| p[0] > 120 && p[2] > 160 && p[1] < 80);
    assert!(bullet_px >= 8, "fallback Display::ListItem disc bullet missing (got {bullet_px} px)");
}

// ---------------------------------------------------------------------------
// 9. Overflow clipping with rounded corners, opacity groups, 2D transforms, visibility
// ---------------------------------------------------------------------------

#[test]
fn overflow_clip_opacity_transform_and_visibility() {
    let mf = MockFonts::new();

    // A. Overflow hidden + border-radius clips overflowing child cleanly at curved corners
    let mut sc = Scene::new(140.0, 140.0);
    let mut clip_s = block_style(Color::WHITE);
    clip_s.overflow_x = Overflow::Hidden;
    clip_s.overflow_y = Overflow::Hidden;
    clip_s.radius = [Length::Px(30.0); 4];
    let (_, clipper) = sc.add_box(0, "div", BoxKind::Block, Rect::new(20.0, 20.0, 100.0, 100.0), clip_s);
    sc.add_box(clipper, "div", BoxKind::Block, Rect::new(0.0, 0.0, 140.0, 140.0), block_style(RED));
    let bmp = sc.render(Rect::new(0.0, 0.0, 140.0, 140.0), &mf).unwrap();
    assert_pixel_near(&bmp, 10, 70, Color::WHITE, 0, "outside overflow clip");
    assert_pixel_near(&bmp, 22, 22, Color::WHITE, 2, "rounded overflow corner clipped");
    assert_pixel_near(&bmp, 70, 70, RED, 0, "inside rounded overflow clip");

    // B. Atomic opacity group: overlapping opaque RED + opaque BLUE at group opacity 0.5
    let mut sc2 = Scene::new(100.0, 60.0);
    let mut op_s = block_style(Color::TRANSPARENT);
    op_s.opacity = 0.5;
    let (_, group) = sc2.add_box(0, "div", BoxKind::Block, Rect::new(0.0, 0.0, 100.0, 60.0), op_s);
    sc2.add_box(group, "div", BoxKind::Block, Rect::new(10.0, 10.0, 50.0, 40.0), block_style(rgba(255, 0, 0, 255)));
    sc2.add_box(group, "div", BoxKind::Block, Rect::new(35.0, 10.0, 50.0, 40.0), block_style(rgba(0, 0, 255, 255)));
    let bmp2 = sc2.render(Rect::new(0.0, 0.0, 100.0, 60.0), &mf).unwrap();
    // Red only: 50% red over white = (255, 128, 128)
    assert_pixel_near(&bmp2, 20, 30, rgba(255, 128, 128, 255), 3, "opacity group red only");
    // Overlap: opaque blue occludes red INSIDE the group, then composites 50% over white = (128, 128, 255)!
    assert_pixel_near(&bmp2, 45, 30, rgba(128, 128, 255, 255), 3, "opacity group atomic overlap");

    // C. 2D transforms: translate + translate_percent + 90deg rotate around top-left origin
    let mut sc3 = Scene::new(140.0, 140.0);
    let mut tr1 = block_style(GREEN);
    tr1.transform = Some(Transform {
        m: [1.0, 0.0, 0.0, 1.0, 10.0, 20.0],
        translate_percent: (50.0, 0.0), // +20px on 40px wide box -> total dx=30, dy=20
    });
    sc3.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 40.0, 20.0), tr1);

    // 90deg clockwise rotation around (0,0) origin: horizontal (80,20,40,10) -> vertical (70..80, 20..60)
    let mut tr2 = block_style(BLUE);
    tr2.transform_origin = (Length::Px(0.0), Length::Px(0.0));
    tr2.transform = Some(Transform {
        m: [0.0, 1.0, -1.0, 0.0, 0.0, 0.0],
        translate_percent: (0.0, 0.0),
    });
    sc3.add_box(0, "div", BoxKind::Block, Rect::new(80.0, 20.0, 40.0, 10.0), tr2);
    let bmp3 = sc3.render(Rect::new(0.0, 0.0, 140.0, 140.0), &mf).unwrap();
    assert_pixel_near(&bmp3, 15, 15, Color::WHITE, 0, "pre-translate pos empty");
    assert_pixel_near(&bmp3, 55, 40, GREEN, 2, "translated + translate_percent box");
    assert_pixel_near(&bmp3, 110, 25, Color::WHITE, 0, "pre-rotate pos empty");
    assert_pixel_near(&bmp3, 75, 50, BLUE, 2, "rotated 90deg box");

    // D. Visibility: hidden parent with visible child
    let mut sc4 = Scene::new(100.0, 100.0);
    let mut hid_s = block_style(RED);
    hid_s.visibility = Visibility::Hidden;
    let (_, hp) = sc4.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 80.0, 80.0), hid_s);
    let mut vis_s = block_style(GREEN);
    vis_s.visibility = Visibility::Visible;
    sc4.add_box(hp, "div", BoxKind::Block, Rect::new(30.0, 30.0, 40.0, 40.0), vis_s);
    let bmp4 = sc4.render(Rect::new(0.0, 0.0, 100.0, 100.0), &mf).unwrap();
    assert_pixel_near(&bmp4, 20, 20, Color::WHITE, 0, "visibility: hidden parent not painted");
    assert_pixel_near(&bmp4, 50, 50, GREEN, 0, "visibility: visible child painted");
}

// ---------------------------------------------------------------------------
// 10. Device scale, clip, scroll, fixed boxes & clip culling
// ---------------------------------------------------------------------------

#[test]
fn device_scale_clip_scroll_fixed_and_culling() {
    let mf = MockFonts::new();

    // Scale = 2.0, scroll = (0, 200), viewport clip = (10, 200, 100, 80) -> 200x160 output!
    let mut sc = Scene::new(200.0, 600.0);
    sc.view.scale = 2.0;
    sc.scroll = Point { x: 0.0, y: 200.0 };

    // Normal box at page (20, 240, 30, 20) -> relative to clip (10, 200) = (10, 40) -> dev (20..80, 80..120)
    sc.add_box(0, "div", BoxKind::Block, Rect::new(20.0, 240.0, 30.0, 20.0), block_style(BLUE));

    // Fixed header laid out at viewport (10, 0, 100, 15) -> shifted by +scroll(0,200) -> page (10, 200) -> dev (0..200, 0..30)
    let mut fix_s = block_style(RED);
    fix_s.position = Position::Fixed;
    let (_, fidx) = sc.add_box(0, "header", BoxKind::Block, Rect::new(10.0, 0.0, 100.0, 15.0), fix_s);
    sc.layout.boxes[fidx].fixed = true;

    let bmp = sc.render(Rect::new(10.0, 200.0, 100.0, 80.0), &mf).unwrap();
    assert_eq!((bmp.width, bmp.height), (200, 160));
    assert_pixel_near(&bmp, 50, 15, RED, 0, "fixed header pinned at top of scrolled viewport (2x)");
    assert_pixel_near(&bmp, 50, 100, BLUE, 0, "normal scrolled box at 2x device pixels");
    assert_pixel_near(&bmp, 50, 50, Color::WHITE, 0, "gap between fixed header and normal box");

    // Culling test: 2,000 boxes across y=0..200_000, paint only a 100x100 clip at y=50_000
    let mut big = Scene::new(100.0, 200_000.0);
    for i in 0..2000 {
        let y = i as f32 * 100.0;
        let c = if i == 500 { GREEN } else { RED };
        big.add_box(0, "div", BoxKind::Block, Rect::new(10.0, y + 10.0, 80.0, 80.0), block_style(c));
    }
    let (culled_bmp, stats) = paint_with_options(
        PaintInput {
            doc: &big.doc,
            styles: &big.styles,
            layout: &big.layout,
            fonts: &big.fonts,
            images: &big.images,
            node_images: &big.node_images,
            view: Viewport { width: 100.0, height: 100.0, scale: 1.0 },
            scroll: Point::default(),
            clip: Rect::new(0.0, 50_000.0, 100.0, 100.0),
            transparent: false,
        },
        &mf,
        4096,
    )
    .unwrap();
    assert_pixel_near(&culled_bmp, 50, 50, GREEN, 0, "visible box at y=50_000 painted");
    assert!(
        stats.boxes_culled >= 1990 && stats.boxes_painted <= 5,
        "culling must skip off-clip boxes: {stats:?}"
    );
}

// ---------------------------------------------------------------------------
// 11. Strip rendering > 16,384 px, zero-seam boundary check, and memory caps
// ---------------------------------------------------------------------------

#[test]
fn tall_page_strips_seam_and_memory_limits() {
    let mf = MockFonts::new();

    // A. >16,384 px tall full-page image (64 x 20,000) renders cleanly in 5 strips!
    let mut tall = Scene::new(64.0, 20_000.0);
    tall.add_box(0, "div", BoxKind::Block, Rect::new(8.0, 40.0, 48.0, 40.0), block_style(RED));
    // Straddles the 4096 strip boundary!
    tall.add_box(0, "div", BoxKind::Block, Rect::new(8.0, 4086.0, 48.0, 24.0), block_style(GREEN));
    tall.add_box(0, "div", BoxKind::Block, Rect::new(8.0, 16_500.0, 48.0, 40.0), block_style(BLUE));
    tall.add_box(0, "div", BoxKind::Block, Rect::new(8.0, 19_920.0, 48.0, 40.0), block_style(PURPLE));

    let (bmp, stats) = paint_with_options(
        PaintInput {
            doc: &tall.doc,
            styles: &tall.styles,
            layout: &tall.layout,
            fonts: &tall.fonts,
            images: &tall.images,
            node_images: &tall.node_images,
            view: Viewport { width: 64.0, height: 800.0, scale: 1.0 },
            scroll: Point::default(),
            clip: Rect::new(0.0, 0.0, 64.0, 20_000.0),
            transparent: false,
        },
        &mf,
        4096,
    )
    .unwrap();
    assert_eq!((bmp.width, bmp.height), (64, 20_000));
    assert_eq!(stats.strips_rendered, 5);
    assert_pixel_near(&bmp, 32, 60, RED, 0, "top box y=60");
    assert_pixel_near(&bmp, 32, 4095, GREEN, 0, "strip boundary y=4095");
    assert_pixel_near(&bmp, 32, 4096, GREEN, 0, "strip boundary y=4096");
    assert_pixel_near(&bmp, 32, 16_520, BLUE, 0, "past 16384px box y=16520");
    assert_pixel_near(&bmp, 32, 19_940, PURPLE, 0, "bottom box y=19940");

    // B. Pixel-for-pixel seam equivalence: complex rounded card + blurred shadow + opacity
    // straddling strip boundary y=64 rendered with strip_height=64 vs single strip=160!
    let mut seam_sc = Scene::new(140.0, 160.0);
    let mut card = block_style(Color::WHITE);
    card.radius = [Length::Px(14.0); 4];
    card.opacity = 0.85;
    card.background.push(bg_layer(BackgroundImage::Linear {
        dir: LinearDirection::Angle(180.0),
        stops: vec![stop_pct(ORANGE, 0.0), stop_pct(PURPLE, 100.0)],
        repeating: false,
    }));
    let b = Border { width: 4.0, style: BorderStyle::Solid, color: DARK };
    card.border = Sides { top: b, right: b, bottom: b, left: b };
    card.shadows.push(Shadow {
        dx: 0.0,
        dy: 4.0,
        blur: 14.0,
        spread: 2.0,
        color: rgba(0, 0, 0, 140),
        inset: false,
    });
    seam_sc.add_box(0, "div", BoxKind::Block, Rect::new(20.0, 30.0, 100.0, 80.0), card);

    let make_in = || PaintInput {
        doc: &seam_sc.doc,
        styles: &seam_sc.styles,
        layout: &seam_sc.layout,
        fonts: &seam_sc.fonts,
        images: &seam_sc.images,
        node_images: &seam_sc.node_images,
        view: seam_sc.view,
        scroll: Point::default(),
        clip: Rect::new(0.0, 0.0, 140.0, 160.0),
        transparent: false,
    };
    let (single, _) = paint_with_options(make_in(), &mf, 160).unwrap();
    let (striped, st) = paint_with_options(make_in(), &mf, 64).unwrap();
    assert_eq!(st.strips_rendered, 3);
    let max_diff = single
        .rgba
        .iter()
        .zip(striped.rgba.iter())
        .map(|(&a, &b)| (a as i16 - b as i16).abs())
        .max()
        .unwrap_or(0);
    assert!(max_diff <= 1, "strip seam mismatch: max channel diff = {max_diff}");

    // C. Streaming `paint_strips` works even above single-Bitmap height limit (>65,536px)!
    let mut ultra = Scene::new(16.0, 70_000.0);
    ultra.add_box(0, "div", BoxKind::Block, Rect::new(2.0, 69_900.0, 12.0, 20.0), block_style(ORANGE));
    let mut saw_bottom_orange = false;
    let (uw, uh, _) = paint_strips(
        PaintInput {
            doc: &ultra.doc,
            styles: &ultra.styles,
            layout: &ultra.layout,
            fonts: &ultra.fonts,
            images: &ultra.images,
            node_images: &ultra.node_images,
            view: Viewport { width: 16.0, height: 800.0, scale: 1.0 },
            scroll: Point::default(),
            clip: Rect::new(0.0, 0.0, 16.0, 70_000.0),
            transparent: false,
        },
        &mf,
        4096,
        |y_off, strip| {
            if y_off <= 69_910 && y_off + strip.height > 69_910 {
                let p = pixel(strip, 8, 69_910 - y_off);
                if p == [ORANGE.r, ORANGE.g, ORANGE.b, 255] {
                    saw_bottom_orange = true;
                }
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!((uw, uh), (16, 70_000));
    assert!(saw_bottom_orange, "streaming strip at y=69_910 did not paint orange box");

    // D. Unbounded memory requests return clear ErrorKind::Memory!
    let huge = Scene::new(100.0, 100.0);
    for bad_clip in [
        Rect::new(0.0, 0.0, 20_000.0, 20_000.0),
        Rect::new(0.0, 0.0, 100.0, 100_000.0),
        Rect::new(0.0, 0.0, 1e12, 1e12),
    ] {
        let err = paint(PaintInput {
            doc: &huge.doc,
            styles: &huge.styles,
            layout: &huge.layout,
            fonts: &huge.fonts,
            images: &huge.images,
            node_images: &huge.node_images,
            view: huge.view,
            scroll: Point::default(),
            clip: bad_clip,
            transparent: false,
        })
        .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Memory, "expected Memory error for {bad_clip:?}, got {err}");
    }
}

// ---------------------------------------------------------------------------
// 12. Hostile inputs: cycles, OOB indices, deep nesting, NaN/Inf, truncated buffers
// ---------------------------------------------------------------------------

#[test]
fn hostile_inputs_never_panic_hang_or_oom() {
    let mf = MockFonts::new();

    // A. Invalid PaintInput parameters -> clear Err, no panic
    let sc = Scene::new(100.0, 100.0);
    assert!(paint(PaintInput {
        doc: &sc.doc,
        styles: &sc.styles,
        layout: &sc.layout,
        fonts: &sc.fonts,
        images: &sc.images,
        node_images: &sc.node_images,
        view: Viewport { width: 100.0, height: 100.0, scale: 0.0 },
        scroll: Point::default(),
        clip: Rect::new(0.0, 0.0, 100.0, 100.0),
        transparent: false,
    })
    .is_err());
    assert!(paint(PaintInput {
        doc: &sc.doc,
        styles: &sc.styles,
        layout: &sc.layout,
        fonts: &sc.fonts,
        images: &sc.images,
        node_images: &sc.node_images,
        view: sc.view,
        scroll: Point { x: f32::NAN, y: 0.0 },
        clip: Rect::new(0.0, 0.0, 100.0, 100.0),
        transparent: false,
    })
    .is_err());
    assert!(paint(PaintInput {
        doc: &sc.doc,
        styles: &sc.styles,
        layout: &sc.layout,
        fonts: &sc.fonts,
        images: &sc.images,
        node_images: &sc.node_images,
        view: sc.view,
        scroll: Point::default(),
        clip: Rect::new(0.0, 0.0, 0.0, 100.0),
        transparent: false,
    })
    .is_err());

    // B. Cycles + OOB children + NaN/Inf styles + huge blur + truncated images
    let mut bad = Scene::new(100.0, 100.0);
    bad.images.insert(
        "https://ex/trunc.png".into(),
        Arc::new(Bitmap {
            width: 500,
            height: 500,
            rgba: vec![255; 7], // cut-off buffer!
        }),
    );

    let mut weird = block_style(RED);
    weird.radius = [Length::Px(f32::NAN), Length::Px(1e20), Length::Px(-50.0), Length::Px(f32::INFINITY)];
    weird.border.top = Border { width: f32::INFINITY, style: BorderStyle::Solid, color: BLUE };
    weird.shadows.push(Shadow {
        dx: 0.0,
        dy: 0.0,
        blur: 1e9,
        spread: 1e9,
        color: Color::BLACK,
        inset: false,
    });
    weird.background.push(BackgroundLayer {
        image: BackgroundImage::Url("https://ex/trunc.png".into()),
        size: BgSize::Fixed(Length::Px(0.0001), Length::Px(0.0001)),
        pos: (Length::Px(f32::NAN), Length::Px(f32::INFINITY)),
        repeat: (true, true),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
    });
    weird.background.push(bg_layer(BackgroundImage::Linear {
        dir: LinearDirection::Angle(f32::NAN),
        stops: vec![
            stop_pct(RED, f32::NAN),
            stop_pct(BLUE, 50.0),
            stop_pct(GREEN, 50.0),
        ],
        repeating: true,
    }));
    let (_, b1) = bad.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 60.0, 60.0), weird);
    // Cycle back to root (0) AND out-of-bounds child index!
    bad.layout.boxes[b1].children.push(0);
    bad.layout.boxes[b1].children.push(999_999);

    // Singular / NaN transforms
    let mut sing = block_style(GREEN);
    sing.transform = Some(Transform { m: [0.0; 6], translate_percent: (0.0, 0.0) });
    bad.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 30.0, 30.0), sing);

    // Deep nesting: 700 nested boxes with opacity & overflow!
    let mut cur = 0usize;
    for _ in 0..700 {
        let mut s = block_style(Color::TRANSPARENT);
        s.opacity = 0.99;
        s.overflow_x = Overflow::Hidden;
        s.overflow_y = Overflow::Hidden;
        let (_, next) = bad.add_box(cur, "div", BoxKind::Block, Rect::new(5.0, 5.0, 80.0, 80.0), s);
        cur = next;
    }

    let bmp = bad.render(Rect::new(0.0, 0.0, 100.0, 100.0), &mf).unwrap();
    assert_eq!((bmp.width, bmp.height), (100, 100));
}

// ---------------------------------------------------------------------------
// 13. Visual sample PNG generator (saved to target/paint-samples/ on PC)
// ---------------------------------------------------------------------------

#[test]
fn generate_sample_pngs() {
    let mf = MockFonts::new();
    let dir = sample_dir();

    // Sample 1: Layout, stacking contexts, shadows, gradients, rounded overflow clip, opacity, transform, text
    {
        let mut sc = Scene::new(360.0, 240.0);
        // Propagated body gradient background!
        let mut body_s = block_style(rgba(240, 244, 250, 255));
        body_s.background.push(bg_layer(BackgroundImage::Linear {
            dir: LinearDirection::Angle(135.0),
            stops: vec![
                stop_pct(rgba(235, 242, 255, 255), 0.0),
                stop_pct(rgba(248, 238, 252, 255), 100.0),
            ],
            repeating: false,
        }));
        let (_, body) = sc.add_box(0, "body", BoxKind::Block, Rect::new(0.0, 0.0, 360.0, 240.0), body_s);

        // Main white card with drop shadow + subtle inset highlight + rounded corners
        let mut card_s = block_style(Color::WHITE);
        card_s.radius = [Length::Px(14.0); 4];
        card_s.border = {
            let b = Border { width: 1.0, style: BorderStyle::Solid, color: rgba(210, 216, 228, 255) };
            Sides { top: b, right: b, bottom: b, left: b }
        };
        card_s.shadows.push(Shadow {
            dx: 0.0,
            dy: 8.0,
            blur: 18.0,
            spread: -2.0,
            color: rgba(20, 30, 60, 75),
            inset: false,
        });
        card_s.shadows.push(Shadow {
            dx: 0.0,
            dy: 2.0,
            blur: 6.0,
            spread: 0.0,
            color: rgba(120, 150, 220, 45),
            inset: true,
        });
        let (_, card) = sc.add_box(body, "div", BoxKind::Block, Rect::new(18.0, 18.0, 210.0, 204.0), card_s);

        // Rounded overflow-clipped banner image (`object-fit: cover`) inside card
        sc.images.insert("https://ex/banner.png".into(), make_quadrant_bitmap(32, 32));
        let mut clip_s = block_style(DARK);
        clip_s.overflow_x = Overflow::Hidden;
        clip_s.overflow_y = Overflow::Hidden;
        clip_s.radius = [Length::Px(10.0); 4];
        let (_, clip_box) = sc.add_box(card, "div", BoxKind::Block, Rect::new(30.0, 30.0, 186.0, 56.0), clip_s);
        let mut img_s = block_style(Color::TRANSPARENT);
        img_s.object_fit = ObjectFit::Cover;
        let (img_nid, _) = sc.add_box(clip_box, "img", BoxKind::Replaced, Rect::new(30.0, 30.0, 186.0, 56.0), img_s);
        sc.node_images.insert(img_nid, "https://ex/banner.png".into());

        // Heading text with shadow + emoji
        let mut h_s = ComputedStyle::default();
        h_s.font.size = 18.0;
        h_s.color = DARK;
        h_s.text_shadows.push(Shadow {
            dx: 1.0,
            dy: 2.0,
            blur: 3.0,
            spread: 0.0,
            color: rgba(0, 0, 0, 80),
            inset: false,
        });
        sc.add_text_box(card, "ANVIL ★", Rect::new(32.0, 98.0, 180.0, 26.0), 20.0, h_s, &mf);

        // Underlined link text + struck-through text
        let mut u_s = ComputedStyle::default();
        u_s.font.size = 14.0;
        u_s.color = BLUE;
        u_s.underline = true;
        sc.add_text_box(card, "UNDERLINE", Rect::new(32.0, 130.0, 160.0, 20.0), 15.0, u_s, &mf);

        let mut st_s = ComputedStyle::default();
        st_s.font.size = 14.0;
        st_s.color = RED;
        st_s.line_through = true;
        sc.add_text_box(card, "STRIKE", Rect::new(32.0, 156.0, 120.0, 20.0), 15.0, st_s, &mf);

        // Atomic opacity group (0.65) with overlapping cyan & orange discs
        let mut op_s = block_style(Color::TRANSPARENT);
        op_s.opacity = 0.65;
        let (_, og) = sc.add_box(card, "div", BoxKind::Block, Rect::new(30.0, 180.0, 120.0, 32.0), op_s);
        let mut d1 = block_style(CYAN);
        d1.radius = [Length::Percent(50.0); 4];
        sc.add_box(og, "div", BoxKind::Block, Rect::new(32.0, 182.0, 28.0, 28.0), d1);
        let mut d2 = block_style(ORANGE);
        d2.radius = [Length::Percent(50.0); 4];
        sc.add_box(og, "div", BoxKind::Block, Rect::new(48.0, 182.0, 28.0, 28.0), d2);

        // Right column: stacking contexts (z=1 purple, z=3 rotated badge, z=2 teal)
        let mut z1 = block_style(PURPLE);
        z1.position = Position::Absolute;
        z1.z_index = Some(1);
        z1.radius = [Length::Px(10.0); 4];
        sc.add_box(body, "div", BoxKind::Block, Rect::new(248.0, 32.0, 86.0, 86.0), z1);

        let mut z2 = block_style(CYAN);
        z2.position = Position::Absolute;
        z2.z_index = Some(2);
        z2.radius = [Length::Px(10.0); 4];
        sc.add_box(body, "div", BoxKind::Block, Rect::new(266.0, 74.0, 76.0, 76.0), z2);

        let mut badge = block_style(ORANGE);
        badge.position = Position::Absolute;
        badge.z_index = Some(3);
        badge.radius = [Length::Px(8.0); 4];
        let a = (-12.0f32).to_radians();
        badge.transform = Some(Transform {
            m: [a.cos(), a.sin(), -a.sin(), a.cos(), 0.0, 0.0],
            translate_percent: (0.0, 0.0),
        });
        badge.shadows.push(Shadow {
            dx: 0.0,
            dy: 4.0,
            blur: 8.0,
            spread: 0.0,
            color: rgba(0, 0, 0, 90),
            inset: false,
        });
        let (_, b_box) = sc.add_box(body, "div", BoxKind::Block, Rect::new(252.0, 156.0, 90.0, 34.0), badge);
        let mut b_txt = ComputedStyle::default();
        b_txt.font.size = 13.0;
        b_txt.color = Color::WHITE;
        sc.add_text_box(b_box, "Z-TOP", Rect::new(266.0, 162.0, 62.0, 20.0), 15.0, b_txt, &mf);

        let bmp = sc.render(Rect::new(0.0, 0.0, 360.0, 240.0), &mf).unwrap();
        save_png(&dir.join("showcase_layout_stacking.png"), &bmp);
    }

    // Sample 2: All border styles, mitred corners, radii & gradients
    {
        let mut sc = Scene::new(360.0, 240.0);
        sc.set_style(sc.root_node(), block_style(rgba(248, 249, 252, 255)));

        let styles = [
            (BorderStyle::Solid, BLUE),
            (BorderStyle::Dashed, RED),
            (BorderStyle::Dotted, GREEN),
            (BorderStyle::Double, PURPLE),
            (BorderStyle::Groove, rgba(130, 140, 160, 255)),
            (BorderStyle::Ridge, rgba(130, 140, 160, 255)),
            (BorderStyle::Inset, rgba(130, 140, 160, 255)),
            (BorderStyle::Outset, rgba(130, 140, 160, 255)),
        ];
        for (i, (st, col)) in styles.into_iter().enumerate() {
            let col_i = (i % 4) as f32;
            let row_i = (i / 4) as f32;
            let mut bs = block_style(Color::WHITE);
            let b = Border { width: 8.0, style: st, color: col };
            bs.border = Sides { top: b, right: b, bottom: b, left: b };
            if i % 2 == 1 {
                bs.radius = [Length::Px(10.0); 4];
            }
            sc.add_box(
                0,
                "div",
                BoxKind::Block,
                Rect::new(14.0 + col_i * 86.0, 14.0 + row_i * 70.0, 74.0, 56.0),
                bs,
            );
        }

        // Bottom row: mitred 4-color box, repeating linear stripes, radial circle, radial ellipse
        let mut miter = block_style(Color::WHITE);
        miter.border = Sides {
            top: Border { width: 12.0, style: BorderStyle::Solid, color: RED },
            right: Border { width: 12.0, style: BorderStyle::Solid, color: GREEN },
            bottom: Border { width: 12.0, style: BorderStyle::Solid, color: BLUE },
            left: Border { width: 12.0, style: BorderStyle::Solid, color: YELLOW },
        };
        sc.add_box(0, "div", BoxKind::Block, Rect::new(14.0, 158.0, 68.0, 68.0), miter);

        let mut rep_lin = block_style(Color::TRANSPARENT);
        rep_lin.radius = [Length::Px(8.0); 4];
        rep_lin.background.push(bg_layer(BackgroundImage::Linear {
            dir: LinearDirection::Angle(45.0),
            stops: vec![
                stop_pct(ORANGE, 0.0),
                stop_pct(ORANGE, 12.0),
                stop_pct(DARK, 12.0),
                stop_pct(DARK, 24.0),
            ],
            repeating: true,
        }));
        sc.add_box(0, "div", BoxKind::Block, Rect::new(96.0, 158.0, 78.0, 68.0), rep_lin);

        let mut rad_c = block_style(Color::TRANSPARENT);
        rad_c.radius = [Length::Px(8.0); 4];
        rad_c.background.push(bg_layer(BackgroundImage::Radial {
            stops: vec![
                stop_pct(YELLOW, 0.0),
                stop_pct(RED, 55.0),
                stop_pct(PURPLE, 100.0),
            ],
            circle: true,
            size: RadialSize::Extent(RadialExtent::FarthestCorner),
            center: (Length::Percent(50.0), Length::Percent(50.0)),
            repeating: false,
        }));
        sc.add_box(0, "div", BoxKind::Block, Rect::new(186.0, 158.0, 68.0, 68.0), rad_c);

        let mut rad_e = block_style(Color::TRANSPARENT);
        rad_e.radius = [Length::Px(8.0); 4];
        rad_e.background.push(bg_layer(BackgroundImage::Radial {
            stops: vec![
                stop_pct(CYAN, 0.0),
                stop_pct(BLUE, 60.0),
                stop_pct(DARK, 100.0),
            ],
            circle: false,
            size: RadialSize::Extent(RadialExtent::FarthestCorner),
            center: (Length::Percent(50.0), Length::Percent(50.0)),
            repeating: false,
        }));
        sc.add_box(0, "div", BoxKind::Block, Rect::new(266.0, 158.0, 80.0, 68.0), rad_e);

        let bmp = sc.render(Rect::new(0.0, 0.0, 360.0, 240.0), &mf).unwrap();
        save_png(&dir.join("showcase_borders_gradients.png"), &bmp);
    }

    // Sample 3: Plain form controls & list markers
    {
        let mut sc = Scene::new(360.0, 220.0);
        sc.set_style(sc.root_node(), block_style(rgba(250, 250, 252, 255)));

        let (ti, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(16.0, 16.0, 160.0, 28.0), ComputedStyle::default());
        sc.doc.set_attr(ti, "type", "text");
        sc.doc.set_attr(ti, "value", "HELLO ANVIL");

        let (ph, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(16.0, 54.0, 160.0, 28.0), ComputedStyle::default());
        sc.doc.set_attr(ph, "type", "text");
        sc.doc.set_attr(ph, "placeholder", "SEARCH...");

        let (pw, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(16.0, 92.0, 160.0, 28.0), ComputedStyle::default());
        sc.doc.set_attr(pw, "type", "password");
        sc.doc.set_attr(pw, "value", "secret");

        let (sel, _) = sc.add_box(0, "select", BoxKind::Replaced, Rect::new(16.0, 130.0, 160.0, 28.0), ComputedStyle::default());
        let opt = sc.doc.create_element("option");
        sc.doc.set_attr(opt, "selected", "");
        let ot = sc.doc.create_text("OPTION 2");
        sc.doc.append(opt, ot);
        sc.doc.append(sel, opt);

        let (btn, _) = sc.add_box(0, "button", BoxKind::Block, Rect::new(16.0, 170.0, 88.0, 30.0), ComputedStyle::default());
        let bt = sc.doc.create_text("SUBMIT");
        sc.doc.append(btn, bt);

        let (rng, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(116.0, 174.0, 80.0, 22.0), ComputedStyle::default());
        sc.doc.set_attr(rng, "type", "range");
        sc.doc.set_attr(rng, "value", "65");

        // Checkboxes & radios on right
        let (cb1, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(204.0, 20.0, 20.0, 20.0), ComputedStyle::default());
        sc.doc.set_attr(cb1, "type", "checkbox");
        let (cb2, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(236.0, 20.0, 20.0, 20.0), ComputedStyle::default());
        sc.doc.set_attr(cb2, "type", "checkbox");
        sc.doc.set_attr(cb2, "checked", "");

        let (r1, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(272.0, 20.0, 20.0, 20.0), ComputedStyle::default());
        sc.doc.set_attr(r1, "type", "radio");
        let (r2, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(304.0, 20.0, 20.0, 20.0), ComputedStyle::default());
        sc.doc.set_attr(r2, "type", "radio");
        sc.doc.set_attr(r2, "checked", "");

        // List markers
        let markers = [("•", "DISC", RED), ("◦", "CIRCLE", BLUE), ("▪", "SQUARE", GREEN), ("1.", "DECIMAL", DARK)];
        for (i, (sym, label, col)) in markers.into_iter().enumerate() {
            let y = 68.0 + i as f32 * 34.0;
            let mut ms = ComputedStyle { color: col, ..Default::default() };
            ms.font.size = 16.0;
            sc.add_box(0, "li", BoxKind::Marker { text: sym.into() }, Rect::new(204.0, y, 24.0, 22.0), ms);
            let mut ls = ComputedStyle { color: DARK, ..Default::default() };
            ls.font.size = 14.0;
            sc.add_text_box(0, label, Rect::new(234.0, y, 100.0, 22.0), 16.0, ls, &mf);
        }

        let bmp = sc.render(Rect::new(0.0, 0.0, 360.0, 220.0), &mf).unwrap();
        save_png(&dir.join("showcase_forms_lists.png"), &bmp);
    }
}

// ---------------------------------------------------------------------------
// 14. Visual-parity pixel tests for backgrounds, gradients, effects, text, SVG
// ---------------------------------------------------------------------------

#[test]
fn background_clip_origin_attachment_and_text_clip() {
    let mf = MockFonts::new();

    // 1. background-clip: content-box & padding-box vs border-box
    let mut sc = Scene::new(220.0, 120.0);
    let dashed_b = Border {
        width: 8.0,
        style: BorderStyle::Dashed,
        color: rgba(0, 0, 0, 0),
    };
    let mut s_content = block_style(RED);
    s_content.border = Sides {
        top: dashed_b,
        right: dashed_b,
        bottom: dashed_b,
        left: dashed_b,
    };
    s_content.padding = Sides {
        top: Length::Px(10.0),
        right: Length::Px(10.0),
        bottom: Length::Px(10.0),
        left: Length::Px(10.0),
    };
    s_content.background_clip = BackgroundBox::ContentBox;
    let (_, b1) = sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 80.0, 80.0), s_content);
    sc.layout.boxes[b1].content = Rect::new(28.0, 28.0, 44.0, 44.0);

    // 2. background-origin: content-box shifts tile start to content rect
    sc.images.insert("https://ex/dot.png".into(), make_quadrant_bitmap(10, 10));
    let mut s_origin = block_style(Color::WHITE);
    s_origin.padding = Sides {
        top: Length::Px(15.0),
        right: Length::Px(15.0),
        bottom: Length::Px(15.0),
        left: Length::Px(15.0),
    };
    s_origin.background.push(BackgroundLayer {
        image: BackgroundImage::Url("https://ex/dot.png".into()),
        size: BgSize::Fixed(Length::Px(10.0), Length::Px(10.0)),
        pos: (Length::Px(0.0), Length::Px(0.0)),
        repeat: (false, false),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::ContentBox,
        attachment: BackgroundAttachment::Scroll,
    });
    let (_, b2) = sc.add_box(0, "div", BoxKind::Block, Rect::new(110.0, 10.0, 80.0, 80.0), s_origin);
    sc.layout.boxes[b2].content = Rect::new(125.0, 25.0, 50.0, 50.0);

    let bmp = sc.render(Rect::new(0.0, 0.0, 220.0, 120.0), &mf).unwrap();
    // Inside padding ring of box 1 must stay WHITE; inside content rect must be RED.
    assert_pixel_near(&bmp, 22, 22, Color::WHITE, 0, "background-clip: content-box excludes padding");
    assert_pixel_near(&bmp, 45, 45, RED, 0, "background-clip: content-box fills content");
    // Box 2 tile must start at (125, 25), not (110, 10).
    assert_pixel_near(&bmp, 114, 14, Color::WHITE, 0, "background-origin: content-box leaves padding white");
    assert_pixel_near(&bmp, 127, 27, RED, 5, "background-origin: content-box places tile at content TL");

    // 3. background-attachment: fixed aligns to viewport (scrolled by y=40)
    let mut sc_fix = Scene::new(100.0, 100.0);
    sc_fix.scroll = Point { x: 0.0, y: 40.0 };
    let mut s_fix = block_style(Color::WHITE);
    s_fix.background.push(BackgroundLayer {
        image: BackgroundImage::Linear {
            dir: LinearDirection::Angle(180.0),
            stops: vec![stop_pct(RED, 0.0), stop_pct(BLUE, 100.0)],
            repeating: false,
        },
        size: BgSize::Auto,
        pos: (Length::Px(0.0), Length::Px(0.0)),
        repeat: (false, false),
        clip: BackgroundBox::BorderBox,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Fixed,
    });
    sc_fix.add_box(0, "div", BoxKind::Block, Rect::new(0.0, 40.0, 100.0, 20.0), s_fix);
    let bmp_fix = sc_fix.render(Rect::new(0.0, 40.0, 100.0, 100.0), &mf).unwrap();
    // Fixed gradient spans viewport y=40..140, so at y=58 (18% down viewport) it's still mostly RED, not BLUE!
    let p_fix = pixel(&bmp_fix, 50, 18);
    assert!(p_fix[0] > 160 && p_fix[2] < 90, "background-attachment: fixed should anchor to viewport, got {:?}", p_fix);

    // 4. background-clip: text with transparent text MUST NOT draw a solid rectangle!
    let mut sc_txt = Scene::new(160.0, 60.0);
    let mut s_txt = block_style(Color::TRANSPARENT);
    s_txt.color = Color::TRANSPARENT;
    s_txt.font.size = 28.0;
    s_txt.background_clip = BackgroundBox::Text;
    s_txt.background.push(BackgroundLayer {
        image: BackgroundImage::Linear {
            dir: LinearDirection::Angle(90.0),
            stops: vec![stop_pct(RED, 0.0), stop_pct(BLUE, 100.0)],
            repeating: false,
        },
        size: BgSize::Auto,
        pos: (Length::Px(0.0), Length::Px(0.0)),
        repeat: (false, false),
        clip: BackgroundBox::Text,
        origin: BackgroundBox::BorderBox,
        attachment: BackgroundAttachment::Scroll,
    });
    let (_, h1_idx) = sc_txt.add_box(0, "h1", BoxKind::Block, Rect::new(10.0, 10.0, 140.0, 40.0), s_txt.clone());
    sc_txt.add_text_box(h1_idx, "AAAA", Rect::new(10.0, 10.0, 140.0, 40.0), 32.0, s_txt, &mf);
    let bmp_txt = sc_txt.render(Rect::new(0.0, 0.0, 160.0, 60.0), &mf).unwrap();
    // Corners of the h1 box (no glyph pixels) MUST stay pure white (not solid gradient block!)
    assert_pixel_near(&bmp_txt, 11, 11, Color::WHITE, 0, "background-clip: text leaves non-glyph box area white");
    assert_pixel_near(&bmp_txt, 145, 48, Color::WHITE, 0, "background-clip: text leaves bottom-right white");
    // Glyph strokes on left half must have reddish pixels; on right half must have bluish/purple pixels!
    let red_glyph_px = count_pixels(&bmp_txt, 10..60, 10..50, |p| p[0] > 140 && p[2] < 120 && p[1] < 120);
    let blue_glyph_px = count_pixels(&bmp_txt, 60..145, 10..50, |p| p[2] > 100 && p[1] < 120);
    assert!(red_glyph_px > 20, "expected red gradient glyph pixels on left, got {red_glyph_px}");
    assert!(blue_glyph_px > 20, "expected bluish gradient glyph pixels on right, got {blue_glyph_px}");
}

#[test]
fn gradients_positions_sizes_px_stops_and_conic() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(340.0, 120.0);

    // 1. Repeating linear with px stops (0..10px RED, 10..20px BLUE)
    let mut s1 = block_style(Color::TRANSPARENT);
    s1.background.push(bg_layer(BackgroundImage::Linear {
        dir: LinearDirection::Angle(90.0),
        stops: vec![
            ColorStop { color: RED, pos: Some(Length::Px(0.0)) },
            ColorStop { color: RED, pos: Some(Length::Px(10.0)) },
            ColorStop { color: BLUE, pos: Some(Length::Px(10.0)) },
            ColorStop { color: BLUE, pos: Some(Length::Px(20.0)) },
        ],
        repeating: true,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 100.0, 100.0), s1);

    // 2. Radial gradient positioned at (25%, 25%) with explicit 20px circle radius
    let mut s2 = block_style(Color::TRANSPARENT);
    s2.background.push(bg_layer(BackgroundImage::Radial {
        stops: vec![stop_pct(YELLOW, 0.0), stop_pct(PURPLE, 100.0)],
        circle: true,
        size: RadialSize::CircleRadius(Length::Px(20.0)),
        center: (Length::Percent(25.0), Length::Percent(25.0)),
        repeating: false,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(120.0, 10.0, 100.0, 100.0), s2);

    // 3. Conic gradient: 0..90deg RED, 90..180deg GREEN, 180..270deg BLUE, 270..360deg YELLOW
    let mut s3 = block_style(Color::TRANSPARENT);
    s3.background.push(bg_layer(BackgroundImage::Conic {
        from_angle: 0.0,
        center: (Length::Percent(50.0), Length::Percent(50.0)),
        stops: vec![
            stop_pct(RED, 0.0),
            stop_pct(RED, 25.0),
            stop_pct(GREEN, 25.0),
            stop_pct(GREEN, 50.0),
            stop_pct(BLUE, 50.0),
            stop_pct(BLUE, 75.0),
            stop_pct(YELLOW, 75.0),
            stop_pct(YELLOW, 100.0),
        ],
        repeating: false,
    }));
    sc.add_box(0, "div", BoxKind::Block, Rect::new(230.0, 10.0, 100.0, 100.0), s3);

    let bmp = sc.render(Rect::new(0.0, 0.0, 340.0, 120.0), &mf).unwrap();

    // Box 1: px stripes every 20px (x=10+5 RED, x=10+15 BLUE, x=10+25 RED, x=10+35 BLUE)
    assert_pixel_near(&bmp, 15, 60, RED, 5, "px-stop stripe 0 red");
    assert_pixel_near(&bmp, 25, 60, BLUE, 5, "px-stop stripe 0 blue");
    assert_pixel_near(&bmp, 35, 60, RED, 5, "px-stop stripe 1 red");
    assert_pixel_near(&bmp, 45, 60, BLUE, 5, "px-stop stripe 1 blue");

    // Box 2: center at (145, 35) is YELLOW; past 20px radius at (190, 80) is pure PURPLE
    assert_pixel_near(&bmp, 145, 35, YELLOW, 10, "radial at 25% 25% center yellow");
    assert_pixel_near(&bmp, 190, 80, PURPLE, 5, "radial outside 20px radius purple");

    // Box 3: conic quadrants around (280, 60): top-right=RED, bottom-right=GREEN, bottom-left=BLUE, top-left=YELLOW
    assert_pixel_near(&bmp, 305, 35, RED, 5, "conic 0..90deg TR red");
    assert_pixel_near(&bmp, 305, 85, GREEN, 5, "conic 90..180deg BR green");
    assert_pixel_near(&bmp, 255, 85, BLUE, 5, "conic 180..270deg BL blue");
    assert_pixel_near(&bmp, 255, 35, YELLOW, 5, "conic 270..360deg TL yellow");
}

#[test]
fn clip_path_basic_shapes() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(340.0, 120.0);

    // 1. circle(40% at 50% 50%)
    let mut s1 = block_style(RED);
    s1.clip_path = Some(ClipPath::Circle {
        radius: ShapeRadius::Length(Length::Percent(40.0)),
        center: (Length::Percent(50.0), Length::Percent(50.0)),
        box_: GeometryBox::BorderBox,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 100.0, 100.0), s1);

    // 2. inset(15px round 10px)
    let mut s2 = block_style(GREEN);
    s2.clip_path = Some(ClipPath::Inset {
        top: Length::Px(15.0),
        right: Length::Px(15.0),
        bottom: Length::Px(15.0),
        left: Length::Px(15.0),
        radius: [Length::Px(10.0); 4],
        box_: GeometryBox::BorderBox,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(120.0, 10.0, 100.0, 100.0), s2);

    // 3. polygon(evenodd, outer square + inner square hole)
    let mut s3 = block_style(BLUE);
    s3.clip_path = Some(ClipPath::Polygon {
        fill_rule: ClipFillRule::EvenOdd,
        points: vec![
            (Length::Percent(0.0), Length::Percent(0.0)),
            (Length::Percent(100.0), Length::Percent(0.0)),
            (Length::Percent(100.0), Length::Percent(100.0)),
            (Length::Percent(0.0), Length::Percent(100.0)),
            (Length::Percent(0.0), Length::Percent(0.0)),
            (Length::Percent(30.0), Length::Percent(30.0)),
            (Length::Percent(70.0), Length::Percent(30.0)),
            (Length::Percent(70.0), Length::Percent(70.0)),
            (Length::Percent(30.0), Length::Percent(70.0)),
            (Length::Percent(30.0), Length::Percent(30.0)),
        ],
        box_: GeometryBox::BorderBox,
    });
    sc.add_box(0, "div", BoxKind::Block, Rect::new(230.0, 10.0, 100.0, 100.0), s3);

    let bmp = sc.render(Rect::new(0.0, 0.0, 340.0, 120.0), &mf).unwrap();
    // Circle: center RED, corner WHITE
    assert_pixel_near(&bmp, 60, 60, RED, 0, "clip-path circle center red");
    assert_pixel_near(&bmp, 14, 14, Color::WHITE, 0, "clip-path circle corner clipped");
    // Inset: outside inset WHITE, center GREEN
    assert_pixel_near(&bmp, 125, 15, Color::WHITE, 0, "clip-path inset outer margin clipped");
    assert_pixel_near(&bmp, 170, 60, GREEN, 0, "clip-path inset center green");
    // EvenOdd polygon: rim BLUE, center hole WHITE
    assert_pixel_near(&bmp, 240, 20, BLUE, 0, "clip-path polygon rim blue");
    assert_pixel_near(&bmp, 280, 60, Color::WHITE, 0, "clip-path evenodd center hole white");
}

#[test]
fn filter_operations_and_drop_shadow() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(360.0, 100.0);

    // 1. grayscale(1) on RED -> neutral gray (r == g == b)
    let mut s1 = block_style(RED);
    s1.filter = vec![FilterOp::Grayscale(1.0)];
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 20.0, 50.0, 50.0), s1);

    // 2. invert(1) on Color(20, 200, 100) -> (235, 55, 155)
    let mut s2 = block_style(rgba(20, 200, 100, 255));
    s2.filter = vec![FilterOp::Invert(1.0)];
    sc.add_box(0, "div", BoxKind::Block, Rect::new(70.0, 20.0, 50.0, 50.0), s2);

    // 3. brightness(0.5) on Color(200, 100, 60) -> (100, 50, 30)
    let mut s3 = block_style(rgba(200, 100, 60, 255));
    s3.filter = vec![FilterOp::Brightness(0.5)];
    sc.add_box(0, "div", BoxKind::Block, Rect::new(130.0, 20.0, 50.0, 50.0), s3);

    // 4. blur(4px) bleeds color outside the box edges!
    let mut s4 = block_style(BLUE);
    s4.filter = vec![FilterOp::Blur(4.0)];
    sc.add_box(0, "div", BoxKind::Block, Rect::new(200.0, 20.0, 50.0, 50.0), s4);

    // 5. drop-shadow(8px 8px 1px black) casts dark shadow outside box while interior stays RED
    let mut s5 = block_style(RED);
    s5.filter = vec![FilterOp::DropShadow {
        dx: 8.0,
        dy: 8.0,
        blur: 1.0,
        color: Color::BLACK,
    }];
    sc.add_box(0, "div", BoxKind::Block, Rect::new(280.0, 20.0, 50.0, 50.0), s5);

    let bmp = sc.render(Rect::new(0.0, 0.0, 360.0, 100.0), &mf).unwrap();

    let g = pixel(&bmp, 35, 45);
    assert!((g[0] as i16 - g[1] as i16).abs() <= 2 && (g[1] as i16 - g[2] as i16).abs() <= 2,
        "grayscale(1) should produce neutral gray, got {:?}", g);
    assert_pixel_near(&bmp, 95, 45, rgba(235, 55, 155, 255), 3, "invert(1)");
    assert_pixel_near(&bmp, 155, 45, rgba(100, 50, 30, 255), 3, "brightness(0.5)");
    // Blur bleed 2px outside left edge (x=198) must no longer be pure white!
    let bl = pixel(&bmp, 198, 45);
    assert!(bl[0] < 245 && bl[2] > bl[0], "blur(4px) should bleed blue outside box edge, got {:?}", bl);
    // Drop-shadow: interior RED, shadow at (334, 74) dark!
    assert_pixel_near(&bmp, 305, 45, RED, 0, "drop-shadow keeps interior red");
    let ds = pixel(&bmp, 334, 74);
    assert!(ds[0] < 80 && ds[1] < 80 && ds[2] < 80, "drop-shadow should darken (334,74), got {:?}", ds);
}

#[test]
fn mix_blend_mode_and_outline() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(260.0, 100.0);

    // 1. Backdrop CYAN (20, 190, 210) with overlapping YELLOW (240, 210, 30) in mix-blend-mode: multiply -> greenish!
    sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 80.0, 80.0), block_style(CYAN));
    let mut mul = block_style(YELLOW);
    mul.mix_blend_mode = BlendMode::Multiply;
    sc.add_box(0, "div", BoxKind::Block, Rect::new(30.0, 30.0, 60.0, 60.0), mul);

    // 2. Outline with offset=4px, width=4px, solid RED around GREEN box -> outer ring RED, gap WHITE, box GREEN
    let mut out_s = block_style(GREEN);
    out_s.outline = Outline {
        width: 4.0,
        style: BorderStyle::Solid,
        color: RED,
        offset: 4.0,
        auto: false,
    };
    sc.add_box(0, "div", BoxKind::Block, Rect::new(140.0, 25.0, 50.0, 50.0), out_s);

    let bmp = sc.render(Rect::new(0.0, 0.0, 260.0, 100.0), &mf).unwrap();
    // Multiply(CYAN(20,190,210), YELLOW(240,210,30)) ~= (19, 156, 25)
    assert_pixel_near(&bmp, 50, 50, rgba(19, 156, 25, 255), 8, "mix-blend-mode: multiply");
    // Outline checks around box (140..190, 25..75): gap at x=138 WHITE, outline ring at x=134 RED, interior at x=165 GREEN
    assert_pixel_near(&bmp, 165, 50, GREEN, 0, "outline interior green");
    assert_pixel_near(&bmp, 138, 50, Color::WHITE, 0, "outline offset gap white");
    assert_pixel_near(&bmp, 134, 50, RED, 0, "outline ring red");
}

#[test]
fn object_position_and_broken_image_alt() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(200.0, 100.0);
    sc.images.insert("https://ex/quad.png".into(), make_quadrant_bitmap(20, 20));

    // object-fit: none + object-position: 100% 0% places 20x20 image at top-right of 80x80 box (70..90, 10..30)
    let mut s_img = block_style(Color::WHITE);
    s_img.object_fit = ObjectFit::None;
    s_img.object_position = (Length::Percent(100.0), Length::Percent(0.0));
    let (img_nid, _) = sc.add_box(0, "img", BoxKind::Replaced, Rect::new(10.0, 10.0, 80.0, 80.0), s_img);
    sc.node_images.insert(img_nid, "https://ex/quad.png".into());

    // Broken image with alt text draws fallback icon/text instead of blank space
    let (broken_nid, _) = sc.add_box(0, "img", BoxKind::Replaced, Rect::new(110.0, 10.0, 80.0, 60.0), block_style(Color::TRANSPARENT));
    sc.doc.set_attr(broken_nid, "src", "https://ex/missing.png");
    sc.doc.set_attr(broken_nid, "alt", "IMG");

    let bmp = sc.render(Rect::new(0.0, 0.0, 200.0, 100.0), &mf).unwrap();
    assert_pixel_near(&bmp, 20, 20, Color::WHITE, 0, "object-position 100% 0% leaves TL white");
    assert_pixel_near(&bmp, 75, 15, RED, 5, "object-position 100% 0% places image TL red at (75,15)");
    assert_pixel_near(&bmp, 85, 25, YELLOW, 5, "object-position 100% 0% places image BR yellow at (85,25)");
    let broken_ink = count_pixels(&bmp, 110..190, 10..70, |p| p[0] < 245 || p[1] < 245 || p[2] < 245);
    assert!(broken_ink > 20, "broken image with alt should render fallback pixels, got {broken_ink}");
}

#[test]
fn text_decoration_color_style_overline_and_offset() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(260.0, 120.0);

    // Row 1: black text with RED underline + offset=8px and BLUE overline
    let mut s1 = ComputedStyle {
        color: Color::BLACK,
        underline: true,
        overline: true,
        text_decoration_color: Some(RED),
        text_decoration_style: TextDecorationStyle::Wavy,
        text_underline_offset: Some(Length::Px(8.0)),
        ..Default::default()
    };
    s1.font.size = 16.0;
    sc.add_text_box(0, "HELLO", Rect::new(10.0, 20.0, 140.0, 30.0), 22.0, s1, &mf);

    // Row 2: double GREEN line-through
    let mut s2 = ComputedStyle {
        color: Color::BLACK,
        line_through: true,
        text_decoration_color: Some(GREEN),
        text_decoration_style: TextDecorationStyle::Double,
        ..Default::default()
    };
    s2.font.size = 16.0;
    sc.add_text_box(0, "WORLD", Rect::new(10.0, 70.0, 140.0, 30.0), 22.0, s2, &mf);

    let bmp = sc.render(Rect::new(0.0, 0.0, 260.0, 120.0), &mf).unwrap();
    // Red overline above baseline (y=20..32) and red wavy underline below baseline+8 (y=46..58)
    let red_over = count_pixels(&bmp, 10..140, 24..34, |p| p[0] > 180 && p[1] < 80 && p[2] < 80);
    let red_under = count_pixels(&bmp, 10..140, 46..58, |p| p[0] > 180 && p[1] < 80 && p[2] < 80);
    assert!(red_over > 20, "expected red overline pixels, got {red_over}");
    assert!(red_under > 20, "expected red offset wavy underline pixels, got {red_under}");
    // Green double line-through across row 2
    let green_lt = count_pixels(&bmp, 10..140, 80..95, |p| p[1] > 140 && p[0] < 80);
    assert!(green_lt > 30, "expected green double line-through pixels, got {green_lt}");
}

#[test]
fn inline_svg_current_color_use_sprite_viewbox_and_text() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(220.0, 80.0);

    // Hidden sprite <svg><defs><symbol id="sq" viewBox="0 0 10 10"><rect width="10" height="10" fill="currentColor"/></symbol></defs></svg>
    let sprite_svg = sc.doc.create_element("svg");
    sc.doc.append(sc.root_node(), sprite_svg);
    let defs = sc.doc.create_element("defs");
    sc.doc.append(sprite_svg, defs);
    let sym = sc.doc.create_element("symbol");
    sc.doc.set_attr(sym, "id", "sq");
    sc.doc.set_attr(sym, "viewBox", "0 0 10 10");
    sc.doc.append(defs, sym);
    let sym_rect = sc.doc.create_element("rect");
    sc.doc.set_attr(sym_rect, "width", "10");
    sc.doc.set_attr(sym_rect, "height", "10");
    sc.doc.set_attr(sym_rect, "fill", "currentColor");
    sc.doc.append(sym, sym_rect);
    // Give the hidden sprite symbol + rect a different cascaded color (BLACK) to verify
    // `<use>` inherits `currentColor` from the referencing `<svg>` (BLUE), not the sprite host.
    let black_st = ComputedStyle {
        color: Color::BLACK,
        ..Default::default()
    };
    sc.styles.nodes.insert(sym, Arc::new(black_st.clone()));
    sc.styles.nodes.insert(sym_rect, Arc::new(black_st));

    // 1. Inline <svg viewBox="0 0 24 24"> (no width/height attrs) with fill="currentColor" & CSS color RED
    let svg1 = sc.doc.create_element("svg");
    sc.doc.set_attr(svg1, "viewBox", "0 0 24 24");
    sc.doc.append(sc.root_node(), svg1);
    let r1 = sc.doc.create_element("rect");
    sc.doc.set_attr(r1, "x", "2");
    sc.doc.set_attr(r1, "y", "2");
    sc.doc.set_attr(r1, "width", "20");
    sc.doc.set_attr(r1, "height", "20");
    sc.doc.set_attr(r1, "fill", "currentColor");
    sc.doc.append(svg1, r1);
    let mut st1 = block_style(Color::TRANSPARENT);
    st1.color = RED;
    sc.styles.nodes.insert(svg1, Arc::new(st1));
    let idx1 = sc.layout.boxes.len();
    sc.layout.boxes.push(LayoutBox {
        node: Some(svg1),
        pseudo: None,
        kind: BoxKind::Replaced,
        rect: Rect::new(10.0, 10.0, 48.0, 48.0),
        content: Rect::new(10.0, 10.0, 48.0, 48.0),
        children: Vec::new(),
        parent: Some(0),
        fixed: false,
    });
    sc.layout.boxes[0].children.push(idx1);

    // 2. Inline <svg><use href="#sq"/></svg> referencing cross-document sprite with CSS color BLUE
    let svg2 = sc.doc.create_element("svg");
    sc.doc.set_attr(svg2, "viewBox", "0 0 10 10");
    sc.doc.append(sc.root_node(), svg2);
    let use_el = sc.doc.create_element("use");
    sc.doc.set_attr(use_el, "href", "#sq");
    sc.doc.append(svg2, use_el);
    let mut st2 = block_style(Color::TRANSPARENT);
    st2.color = BLUE;
    sc.styles.nodes.insert(svg2, Arc::new(st2));
    let idx2 = sc.layout.boxes.len();
    sc.layout.boxes.push(LayoutBox {
        node: Some(svg2),
        pseudo: None,
        kind: BoxKind::Replaced,
        rect: Rect::new(70.0, 10.0, 48.0, 48.0),
        content: Rect::new(70.0, 10.0, 48.0, 48.0),
        children: Vec::new(),
        parent: Some(0),
        fixed: false,
    });
    sc.layout.boxes[0].children.push(idx2);

    // 3. Inline <svg> with <text> rendered via anvil-text
    let svg3 = sc.doc.create_element("svg");
    sc.doc.set_attr(svg3, "viewBox", "0 0 80 48");
    sc.doc.append(sc.root_node(), svg3);
    let txt_el = sc.doc.create_element("text");
    sc.doc.set_attr(txt_el, "x", "4");
    sc.doc.set_attr(txt_el, "y", "32");
    sc.doc.set_attr(txt_el, "font-size", "22");
    sc.doc.set_attr(txt_el, "fill", "#111111");
    let txt_node = sc.doc.create_text("SVG");
    sc.doc.append(txt_el, txt_node);
    sc.doc.append(svg3, txt_el);
    sc.styles.nodes.insert(svg3, Arc::new(block_style(Color::TRANSPARENT)));
    let idx3 = sc.layout.boxes.len();
    sc.layout.boxes.push(LayoutBox {
        node: Some(svg3),
        pseudo: None,
        kind: BoxKind::Replaced,
        rect: Rect::new(130.0, 10.0, 80.0, 48.0),
        content: Rect::new(130.0, 10.0, 80.0, 48.0),
        children: Vec::new(),
        parent: Some(0),
        fixed: false,
    });
    sc.layout.boxes[0].children.push(idx3);

    let bmp = sc.render(Rect::new(0.0, 0.0, 220.0, 80.0), &mf).unwrap();
    assert_pixel_near(&bmp, 34, 34, RED, 5, "inline svg currentColor fills red");
    assert_pixel_near(&bmp, 94, 34, BLUE, 5, "inline svg cross-doc <use> fills blue");
    let svg_text_ink = count_pixels(&bmp, 130..210, 10..58, |p| p[0] < 120 && p[1] < 120 && p[2] < 120);
    assert!(svg_text_ink > 20, "inline svg <text> should render via anvil-text, got {svg_text_ink}");
}

#[test]
fn form_controls_progress_meter_and_range_no_outer_border() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(220.0, 110.0);

    let (prog, _) = sc.add_box(0, "progress", BoxKind::Replaced, Rect::new(10.0, 10.0, 120.0, 16.0), ComputedStyle::default());
    sc.doc.set_attr(prog, "value", "50");
    sc.doc.set_attr(prog, "max", "100");

    let (met, _) = sc.add_box(0, "meter", BoxKind::Replaced, Rect::new(10.0, 40.0, 120.0, 16.0), ComputedStyle::default());
    sc.doc.set_attr(met, "value", "0.8");
    sc.doc.set_attr(met, "min", "0");
    sc.doc.set_attr(met, "max", "1");

    let mut rng_s = ComputedStyle::default();
    let red_b = Border { width: 2.0, style: BorderStyle::Solid, color: RED };
    rng_s.border = Sides { top: red_b, right: red_b, bottom: red_b, left: red_b };
    let (rng, _) = sc.add_box(0, "input", BoxKind::Replaced, Rect::new(10.0, 70.0, 120.0, 24.0), rng_s);
    sc.doc.set_attr(rng, "type", "range");
    sc.doc.set_attr(rng, "value", "50");

    let bmp = sc.render(Rect::new(0.0, 0.0, 220.0, 110.0), &mf).unwrap();
    // Progress left half filled accent blue, right half light gray track
    let pl = pixel(&bmp, 35, 18);
    let pr = pixel(&bmp, 105, 18);
    assert!(pl[2] > 180 && pl[0] < 80, "progress left half should be blue, got {:?}", pl);
    assert!(pr[0] > 210 && pr[1] > 210 && pr[2] > 210, "progress right half should be track gray, got {:?}", pr);
    // Meter filled green on left
    let ml = pixel(&bmp, 40, 48);
    assert!(ml[1] > 110 && ml[0] < 80, "meter filled portion should be green, got {:?}", ml);
    // Range corner (10, 70) must NOT have the outer RED border box!
    assert_pixel_near(&bmp, 10, 70, Color::WHITE, 0, "range input should not paint outer box border");
}

#[test]
fn anonymous_and_text_boxes_do_not_double_paint_parent_chrome_or_opacity() {
    let mf = MockFonts::new();
    let mut sc = Scene::new(160.0, 100.0);

    // Parent: position: absolute, opacity: 0.5, semi-transparent black bg + red border
    let mut ps = block_style(rgba(0, 0, 0, 128));
    ps.position = Position::Absolute;
    ps.opacity = 0.5;
    let b = Border { width: 2.0, style: BorderStyle::Solid, color: RED };
    ps.border = Sides { top: b, right: b, bottom: b, left: b };
    ps.color = Color::BLACK;
    ps.font.size = 18.0;
    let (_, pidx) = sc.add_box(0, "div", BoxKind::Block, Rect::new(10.0, 10.0, 120.0, 70.0), ps.clone());

    // Anonymous block child (node: None) inside parent — must NOT repaint bg or border!
    let anon_idx = sc.layout.boxes.len();
    sc.layout.boxes.push(LayoutBox {
        node: None,
        pseudo: None,
        kind: BoxKind::Block,
        rect: Rect::new(25.0, 25.0, 90.0, 40.0),
        content: Rect::new(25.0, 25.0, 90.0, 40.0),
        children: Vec::new(),
        parent: Some(pidx),
        fixed: false,
    });
    sc.layout.boxes[pidx].children.push(anon_idx);

    // Text inside anonymous box (text inherits parent's style via resolve_style!)
    let shaped = mf.shape("AAA", &ps.font, false);
    let txt_idx = sc.layout.boxes.len();
    sc.layout.boxes.push(LayoutBox {
        node: None,
        pseudo: None,
        kind: BoxKind::Text {
            shaped,
            baseline: 20.0,
            text: "AAA".into(),
        },
        rect: Rect::new(35.0, 30.0, 70.0, 26.0),
        content: Rect::new(35.0, 30.0, 70.0, 26.0),
        children: Vec::new(),
        parent: Some(anon_idx),
        fixed: false,
    });
    sc.layout.boxes[anon_idx].children.push(txt_idx);

    let bmp = sc.render(Rect::new(0.0, 0.0, 160.0, 100.0), &mf).unwrap();

    // Outside anon box (18, 18) and inside anon box (28, 28) MUST have identical background shade!
    let bg_outer = pixel(&bmp, 18, 18);
    let bg_inner = pixel(&bmp, 28, 28);
    assert_eq!(bg_outer, bg_inner, "anonymous child must not double-paint parent background");
    // Top-left of anon box (25, 25) must NOT have a second red border!
    assert_eq!(pixel(&bmp, 25, 25), bg_outer, "anonymous child must not repaint parent border");
    // Text pixels inside abspos + opacity: 0.5 parent must be visible and darker than bg (~128 vs ~191)
    let dark_text_px = count_pixels(&bmp, 35..105, 30..56, |p| p[0] < 145 && p[1] < 145 && p[2] < 145);
    assert!(dark_text_px > 15, "text inside abspos opacity:0.5 parent must not double-apply opacity or vanish, got {dark_text_px}");
}
