//! SVG `<text>` and `<tspan>` rasterisation via `anvil-text`.

use anvil_text::{Fonts, GlyphImage};
use anvil_types::{Color, FontSpec};
use resvg::tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextAnchor {
    Start,
    Middle,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DominantBaseline {
    Auto,
    Middle,
    Central,
    Hanging,
    TextAfterEdge,
}

#[derive(Debug, Clone)]
struct TextStyle {
    color: Color,
    fill: Option<FillColor>,
    fill_opacity: f32,
    opacity: f32,
    font_families: Vec<String>,
    font_size: f32,
    font_weight: u16,
    font_italic: bool,
    letter_spacing: f32,
    text_anchor: TextAnchor,
    dominant_baseline: DominantBaseline,
    visible: bool,
    preserve_space: bool,
}

#[derive(Debug, Clone, Copy)]
enum FillColor {
    Rgba(Color),
    CurrentColor,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            fill: Some(FillColor::Rgba(Color::BLACK)),
            fill_opacity: 1.0,
            opacity: 1.0,
            font_families: vec!["sans-serif".into()],
            font_size: 16.0,
            font_weight: 400,
            font_italic: false,
            letter_spacing: 0.0,
            text_anchor: TextAnchor::Start,
            dominant_baseline: DominantBaseline::Auto,
            visible: true,
            preserve_space: false,
        }
    }
}

impl TextStyle {
    fn effective_fill(&self) -> Option<Color> {
        let base = match self.fill? {
            FillColor::Rgba(c) => c,
            FillColor::CurrentColor => self.color,
        };
        let alpha = (base.a as f32 / 255.0) * self.fill_opacity.clamp(0.0, 1.0) * self.opacity.clamp(0.0, 1.0);
        let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        if a == 0 {
            None
        } else {
            Some(Color {
                r: base.r,
                g: base.g,
                b: base.b,
                a,
            })
        }
    }

    fn font_spec(&self) -> FontSpec {
        FontSpec {
            families: self.font_families.clone(),
            size: self.font_size.clamp(0.5, 1024.0),
            weight: self.font_weight,
            italic: self.font_italic,
            letter_spacing: self.letter_spacing,
            word_spacing: 0.0,
        }
    }
}

struct TextRun {
    text: String,
    style: TextStyle,
    x: Option<f32>,
    y: Option<f32>,
    dx: f32,
    dy: f32,
}

pub(crate) fn render_svg_text(
    doc: &roxmltree::Document<'_>,
    tree_w: f32,
    tree_h: f32,
    render_ts: Transform,
    fonts: &Fonts,
    pixmap: &mut Pixmap,
) {
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return;
    }
    if !has_any_text_element(root) {
        return;
    }

    let vb_ts = root_viewbox_transform(root, tree_w, tree_h);
    let base_ts = render_ts.pre_concat(vb_ts);
    let mut base_style = TextStyle::default();
    apply_node_style(root, &mut base_style);

    walk_svg_for_text(root, base_ts, &base_style, fonts, pixmap, 0);
}

fn has_any_text_element(root: roxmltree::Node<'_, '_>) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let tag = node.tag_name().name();
        if tag == "text" {
            return true;
        }
        if is_non_rendering_container(tag) {
            continue;
        }
        for c in node.children().filter(|c| c.is_element()) {
            stack.push(c);
        }
    }
    false
}

fn is_non_rendering_container(tag: &str) -> bool {
    matches!(
        tag,
        "defs" | "clipPath" | "mask" | "pattern" | "symbol" | "filter" | "marker" | "title"
            | "desc" | "metadata" | "style" | "script"
    )
}

fn root_viewbox_transform(root: roxmltree::Node<'_, '_>, tree_w: f32, tree_h: f32) -> Transform {
    let Some(vb_raw) = root.attribute("viewBox") else {
        return Transform::identity();
    };
    let nums: Vec<f32> = vb_raw
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() != 4 || nums[2] <= 0.0 || nums[3] <= 0.0 || !nums.iter().all(|v| v.is_finite()) {
        return Transform::identity();
    }
    let (vx, vy, vw, vh) = (nums[0], nums[1], nums[2], nums[3]);
    let par = root
        .attribute("preserveAspectRatio")
        .unwrap_or("xMidYMid meet")
        .trim();
    let mut parts = par.split_ascii_whitespace();
    let mut align = parts.next().unwrap_or("xMidYMid");
    if align == "defer" {
        align = parts.next().unwrap_or("xMidYMid");
    }
    let meet_or_slice = parts.next().unwrap_or("meet");

    if align == "none" {
        let sx = tree_w / vw;
        let sy = tree_h / vh;
        return Transform::from_scale(sx, sy).pre_translate(-vx, -vy);
    }

    let sx = tree_w / vw;
    let sy = tree_h / vh;
    let s = if meet_or_slice == "slice" {
        sx.max(sy)
    } else {
        sx.min(sy)
    };
    let extra_x = tree_w - vw * s;
    let extra_y = tree_h - vh * s;
    let ox = if align.starts_with("xMin") {
        0.0
    } else if align.starts_with("xMax") {
        extra_x
    } else {
        extra_x * 0.5
    };
    let oy = if align.ends_with("YMin") {
        0.0
    } else if align.ends_with("YMax") {
        extra_y
    } else {
        extra_y * 0.5
    };

    Transform::from_translate(ox, oy)
        .pre_scale(s, s)
        .pre_translate(-vx, -vy)
}

fn walk_svg_for_text(
    node: roxmltree::Node<'_, '_>,
    parent_ts: Transform,
    parent_style: &TextStyle,
    fonts: &Fonts,
    pixmap: &mut Pixmap,
    depth: usize,
) {
    if depth > 128 {
        return;
    }
    for child in node.children().filter(|c| c.is_element()) {
        let tag = child.tag_name().name();
        if is_non_rendering_container(tag) {
            continue;
        }
        if is_display_none(child) {
            continue;
        }
        let mut style = parent_style.clone();
        apply_node_style(child, &mut style);
        let ts = if let Some(tr) = child.attribute("transform") {
            parent_ts.pre_concat(parse_svg_transform(tr))
        } else {
            parent_ts
        };

        if tag == "text" {
            if style.visible {
                draw_text_element(child, ts, &style, fonts, pixmap);
            }
        } else {
            walk_svg_for_text(child, ts, &style, fonts, pixmap, depth + 1);
        }
    }
}

fn draw_text_element(
    node: roxmltree::Node<'_, '_>,
    ts: Transform,
    style: &TextStyle,
    fonts: &Fonts,
    pixmap: &mut Pixmap,
) {
    let base_x = parse_first_coord(node.attribute("x")).unwrap_or(0.0);
    let base_y = parse_first_coord(node.attribute("y")).unwrap_or(0.0);
    let base_dx = parse_first_coord(node.attribute("dx")).unwrap_or(0.0);
    let base_dy = parse_first_coord(node.attribute("dy")).unwrap_or(0.0);

    let mut runs = Vec::new();
    collect_text_runs(node, style, true, &mut runs, 0);
    if runs.is_empty() {
        return;
    }
    // Apply root <text> x/y/dx/dy to the first run unless overridden.
    if runs[0].x.is_none() {
        runs[0].x = Some(base_x);
    }
    if runs[0].y.is_none() {
        runs[0].y = Some(base_y);
    }
    runs[0].dx += base_dx;
    runs[0].dy += base_dy;

    // Group runs into anchored chunks (each run with explicit x or y starts a new chunk).
    let mut pen_x = base_x;
    let mut pen_y = base_y;
    let mut i = 0;
    while i < runs.len() {
        if let Some(nx) = runs[i].x {
            pen_x = nx;
        }
        if let Some(ny) = runs[i].y {
            pen_y = ny;
        }
        let chunk_start = i;
        let anchor = runs[i].style.text_anchor;
        let mut chunk_end = i + 1;
        while chunk_end < runs.len() && runs[chunk_end].x.is_none() && runs[chunk_end].y.is_none() {
            chunk_end += 1;
        }

        // Shape all runs in the chunk to measure total advance for text-anchor alignment.
        let mut shaped_runs = Vec::with_capacity(chunk_end - chunk_start);
        let mut chunk_width = 0.0f32;
        for run in &runs[chunk_start..chunk_end] {
            let spec = run.style.font_spec();
            let shaped = fonts.shape(&run.text, &spec, false);
            chunk_width += run.dx + shaped.width;
            shaped_runs.push((run, spec, shaped));
        }

        let anchor_dx = match anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -chunk_width * 0.5,
            TextAnchor::End => -chunk_width,
        };

        let mut cur_x = pen_x + anchor_dx;
        let mut cur_y = pen_y;
        for (run, spec, shaped) in shaped_runs {
            cur_x += run.dx;
            cur_y += run.dy;
            if run.style.visible {
                if let Some(color) = run.style.effective_fill() {
                    let baseline_adj = match run.style.dominant_baseline {
                        DominantBaseline::Auto => 0.0,
                        DominantBaseline::Middle => shaped.ascent * 0.35,
                        DominantBaseline::Central => (shaped.ascent - shaped.descent) * 0.5,
                        DominantBaseline::Hanging => shaped.ascent,
                        DominantBaseline::TextAfterEdge => -shaped.descent,
                    };
                    blit_shaped_svg_run(
                        pixmap,
                        ts,
                        cur_x,
                        cur_y + baseline_adj,
                        &shaped,
                        &spec,
                        color,
                        fonts,
                    );
                }
            }
            cur_x += shaped.width;
        }
        pen_x = cur_x - anchor_dx;
        pen_y = cur_y;
        i = chunk_end;
    }
}

fn collect_text_runs(
    node: roxmltree::Node<'_, '_>,
    style: &TextStyle,
    is_root_text: bool,
    out: &mut Vec<TextRun>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    let mut first_child = true;
    for child in node.children() {
        if child.is_text() {
            let raw = child.text().unwrap_or("");
            let text = if style.preserve_space {
                raw.replace(['\r', '\n', '\t'], " ")
            } else {
                collapse_svg_whitespace(raw)
            };
            if text.is_empty() {
                continue;
            }
            let (x, y, dx, dy) = if !is_root_text && first_child {
                (
                    parse_first_coord(node.attribute("x")),
                    parse_first_coord(node.attribute("y")),
                    parse_first_coord(node.attribute("dx")).unwrap_or(0.0),
                    parse_first_coord(node.attribute("dy")).unwrap_or(0.0),
                )
            } else {
                (None, None, 0.0, 0.0)
            };
            first_child = false;
            out.push(TextRun {
                text,
                style: style.clone(),
                x,
                y,
                dx,
                dy,
            });
        } else if child.is_element() && child.tag_name().name() == "tspan" {
            if is_display_none(child) {
                continue;
            }
            let mut sub_style = style.clone();
            apply_node_style(child, &mut sub_style);
            collect_text_runs(child, &sub_style, false, out, depth + 1);
            first_child = false;
        }
    }
}

fn collapse_svg_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_ascii_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

#[allow(clippy::too_many_arguments)]
fn blit_shaped_svg_run(
    pixmap: &mut Pixmap,
    ts: Transform,
    origin_x: f32,
    baseline_y: f32,
    shaped: &anvil_text::ShapedText,
    spec: &FontSpec,
    color: Color,
    fonts: &Fonts,
) {
    if shaped.glyphs.is_empty() || color.a == 0 {
        return;
    }
    let axis_aligned = ts.kx.abs() < 1e-4 && ts.ky.abs() < 1e-4 && ts.sx > 0.0 && ts.sy > 0.0 && (ts.sx - ts.sy).abs() < 1e-3;
    if axis_aligned {
        let scale = ts.sx;
        let font_px = (spec.size * scale).clamp(0.5, 1024.0);
        for g in &shaped.glyphs {
            if !g.x.is_finite() || !g.y.is_finite() {
                continue;
            }
            let gx = origin_x + g.x;
            let gy = baseline_y + g.y;
            let dev_x = ts.sx * gx + ts.tx;
            let dev_y = ts.sy * gy + ts.ty;
            let px_x = dev_x.floor() as i32;
            let subpixel_x = (dev_x - dev_x.floor()).clamp(0.0, 0.9999);
            let px_y = dev_y.round() as i32;
            let Some(img) = fonts.glyph(g.font, g.id, font_px, subpixel_x) else {
                continue;
            };
            blit_glyph_onto_pixmap(pixmap, &img, px_x + img.left, px_y - img.top, color);
        }
    } else {
        let sx = ts.sx.hypot(ts.ky);
        let sy = ts.kx.hypot(ts.sy);
        let eff_scale = sx.max(sy).clamp(0.1, 64.0);
        let font_px = (spec.size * eff_scale).clamp(0.5, 1024.0);
        let inv_scale = 1.0 / eff_scale;
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        };
        for g in &shaped.glyphs {
            if !g.x.is_finite() || !g.y.is_finite() {
                continue;
            }
            let Some(img) = fonts.glyph(g.font, g.id, font_px, 0.0) else {
                continue;
            };
            let Some(pm) = glyph_image_to_pixmap(&img, color) else {
                continue;
            };
            let gx = origin_x + g.x;
            let gy = baseline_y + g.y;
            let g_ts = ts
                .pre_translate(gx, gy)
                .pre_scale(inv_scale, inv_scale)
                .pre_translate(img.left as f32, -(img.top as f32));
            pixmap.draw_pixmap(0, 0, pm.as_ref(), &paint, g_ts, None);
        }
    }
}

fn glyph_image_to_pixmap(img: &GlyphImage, color: Color) -> Option<Pixmap> {
    if img.width == 0 || img.height == 0 {
        return None;
    }
    let pixels = (img.width as usize).checked_mul(img.height as usize)?;
    let mut pm = Pixmap::new(img.width, img.height)?;
    let dst = pm.data_mut();
    if img.color {
        let expected = pixels.checked_mul(4)?;
        if img.data.len() < expected {
            return None;
        }
        for (s, d) in img.data[..expected]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = s[3] as u32;
            d[0] = ((s[0] as u32 * a + 127) / 255) as u8;
            d[1] = ((s[1] as u32 * a + 127) / 255) as u8;
            d[2] = ((s[2] as u32 * a + 127) / 255) as u8;
            d[3] = a as u8;
        }
    } else {
        if img.data.len() < pixels {
            return None;
        }
        let (sr, sg, sb, sa) = (color.r as u32, color.g as u32, color.b as u32, color.a as u32);
        for (&cov, d) in img.data[..pixels]
            .iter()
            .zip(dst.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = (sa * cov as u32 + 127) / 255;
            d[0] = ((sr * a + 127) / 255) as u8;
            d[1] = ((sg * a + 127) / 255) as u8;
            d[2] = ((sb * a + 127) / 255) as u8;
            d[3] = a as u8;
        }
    }
    Some(pm)
}

fn blit_glyph_onto_pixmap(
    pixmap: &mut Pixmap,
    img: &GlyphImage,
    dst_x: i32,
    dst_y: i32,
    color: Color,
) {
    if img.width == 0 || img.height == 0 {
        return;
    }
    let gw = img.width as usize;
    let gh = img.height as usize;
    let tw = pixmap.width() as i32;
    let th = pixmap.height() as i32;
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + img.width as i32).min(tw);
    let y1 = (dst_y + img.height as i32).min(th);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let dst_w = tw as usize;
    let dst = pixmap.data_mut();
    if img.color {
        if img.data.len() < gw * gh * 4 {
            return;
        }
        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            let dst_row = py as usize * dst_w;
            let src_row = sy * gw;
            for px in x0..x1 {
                let sx = (px - dst_x) as usize;
                let soff = (src_row + sx) * 4;
                let sa = img.data[soff + 3] as u32;
                if sa == 0 {
                    continue;
                }
                let pr = (img.data[soff] as u32 * sa + 127) / 255;
                let pg = (img.data[soff + 1] as u32 * sa + 127) / 255;
                let pb = (img.data[soff + 2] as u32 * sa + 127) / 255;
                blend_premul(dst, (dst_row + px as usize) * 4, pr, pg, pb, sa);
            }
        }
    } else {
        if img.data.len() < gw * gh {
            return;
        }
        let (sr, sg, sb, base_a) = (color.r as u32, color.g as u32, color.b as u32, color.a as u32);
        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            let dst_row = py as usize * dst_w;
            let src_row = sy * gw;
            for px in x0..x1 {
                let sx = (px - dst_x) as usize;
                let cov = img.data[src_row + sx] as u32;
                if cov == 0 {
                    continue;
                }
                let sa = (base_a * cov + 127) / 255;
                if sa == 0 {
                    continue;
                }
                let pr = (sr * sa + 127) / 255;
                let pg = (sg * sa + 127) / 255;
                let pb = (sb * sa + 127) / 255;
                blend_premul(dst, (dst_row + px as usize) * 4, pr, pg, pb, sa);
            }
        }
    }
}

#[inline]
fn blend_premul(dst: &mut [u8], off: usize, pr: u32, pg: u32, pb: u32, sa: u32) {
    if sa == 255 {
        dst[off] = pr as u8;
        dst[off + 1] = pg as u8;
        dst[off + 2] = pb as u8;
        dst[off + 3] = 255;
    } else {
        let inv = 255 - sa;
        dst[off] = (pr + (dst[off] as u32 * inv + 127) / 255).min(255) as u8;
        dst[off + 1] = (pg + (dst[off + 1] as u32 * inv + 127) / 255).min(255) as u8;
        dst[off + 2] = (pb + (dst[off + 2] as u32 * inv + 127) / 255).min(255) as u8;
        dst[off + 3] = (sa + (dst[off + 3] as u32 * inv + 127) / 255).min(255) as u8;
    }
}

// ---------------------------------------------------------------------------
// SVG attribute & inline style parsing
// ---------------------------------------------------------------------------

fn is_display_none(node: roxmltree::Node<'_, '_>) -> bool {
    if let Some(d) = node.attribute("display") {
        if d.trim().eq_ignore_ascii_case("none") {
            return true;
        }
    }
    if let Some(st) = node.attribute("style") {
        for decl in st.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                if k.trim().eq_ignore_ascii_case("display")
                    && v.trim().eq_ignore_ascii_case("none")
                {
                    return true;
                }
            }
        }
    }
    false
}

fn apply_node_style(node: roxmltree::Node<'_, '_>, style: &mut TextStyle) {
    // Presentation attributes first, then inline `style="..."` (higher priority).
    for attr in node.attributes() {
        apply_kv(attr.name(), attr.value(), style);
    }
    if let Some(space) = node.attribute(("http://www.w3.org/XML/1998/namespace", "space")) {
        style.preserve_space = space.trim().eq_ignore_ascii_case("preserve");
    }
    if let Some(st) = node.attribute("style") {
        for decl in st.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                apply_kv(k.trim(), v.trim(), style);
            }
        }
    }
}

fn apply_kv(k: &str, v: &str, style: &mut TextStyle) {
    let val = v.trim();
    if val.is_empty() || val.eq_ignore_ascii_case("inherit") {
        return;
    }
    match k.to_ascii_lowercase().as_str() {
        "color" => {
            if let Some(c) = parse_svg_color(val) {
                style.color = c;
            }
        }
        "fill" => {
            if val.eq_ignore_ascii_case("none") {
                style.fill = None;
            } else if val.eq_ignore_ascii_case("currentcolor") {
                style.fill = Some(FillColor::CurrentColor);
            } else if let Some(c) = parse_svg_color(val) {
                style.fill = Some(FillColor::Rgba(c));
            }
        }
        "fill-opacity" => {
            if let Ok(n) = val.parse::<f32>() {
                if n.is_finite() {
                    style.fill_opacity = n.clamp(0.0, 1.0);
                }
            }
        }
        "opacity" => {
            if let Ok(n) = val.parse::<f32>() {
                if n.is_finite() {
                    style.opacity *= n.clamp(0.0, 1.0);
                }
            }
        }
        "font-family" => {
            let fams: Vec<String> = val
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !fams.is_empty() {
                style.font_families = fams;
            }
        }
        "font-size" => {
            if let Some(px) = parse_svg_font_size(val, style.font_size) {
                style.font_size = px;
            }
        }
        "font-weight" => {
            if val.eq_ignore_ascii_case("bold") || val.eq_ignore_ascii_case("bolder") {
                style.font_weight = 700;
            } else if val.eq_ignore_ascii_case("normal") {
                style.font_weight = 400;
            } else if val.eq_ignore_ascii_case("lighter") {
                style.font_weight = 300;
            } else if let Ok(w) = val.parse::<f32>() {
                if w.is_finite() {
                    style.font_weight = w.round().clamp(1.0, 1000.0) as u16;
                }
            }
        }
        "font-style" => {
            if val.eq_ignore_ascii_case("italic") || val.eq_ignore_ascii_case("oblique") {
                style.font_italic = true;
            } else if val.eq_ignore_ascii_case("normal") {
                style.font_italic = false;
            }
        }
        "letter-spacing" => {
            if val.eq_ignore_ascii_case("normal") {
                style.letter_spacing = 0.0;
            } else if let Some(px) = parse_svg_font_size(val, style.font_size) {
                style.letter_spacing = px;
            }
        }
        "text-anchor" => match val.to_ascii_lowercase().as_str() {
            "start" => style.text_anchor = TextAnchor::Start,
            "middle" => style.text_anchor = TextAnchor::Middle,
            "end" => style.text_anchor = TextAnchor::End,
            _ => {}
        },
        "dominant-baseline" | "alignment-baseline" => match val.to_ascii_lowercase().as_str() {
            "auto" | "alphabetic" | "baseline" => style.dominant_baseline = DominantBaseline::Auto,
            "middle" => style.dominant_baseline = DominantBaseline::Middle,
            "central" => style.dominant_baseline = DominantBaseline::Central,
            "hanging" | "text-before-edge" | "before-edge" => {
                style.dominant_baseline = DominantBaseline::Hanging
            }
            "text-after-edge" | "after-edge" => {
                style.dominant_baseline = DominantBaseline::TextAfterEdge
            }
            _ => {}
        },
        "visibility" => {
            style.visible = val.eq_ignore_ascii_case("visible");
        }
        _ => {}
    }
}

fn parse_first_coord(raw: Option<&str>) -> Option<f32> {
    let tok = raw?
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .find(|s| !s.is_empty())?;
    parse_signed_svg_length(tok)
}

fn parse_signed_svg_length(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() || s.ends_with('%') {
        return None;
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '+' || c == '-' || c == 'e' || c == 'E'))
        .unwrap_or(s.len());
    let num = s[..split].parse::<f32>().ok()?;
    if !num.is_finite() {
        return None;
    }
    let scale = match s[split..].trim() {
        "" | "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        _ => return None,
    };
    Some(num * scale)
}

fn parse_svg_font_size(raw: &str, parent_px: f32) -> Option<f32> {
    let s = raw.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok()?;
        return (v.is_finite() && v > 0.0).then_some(parent_px * v / 100.0);
    }
    if let Some(em) = s.strip_suffix("em").or_else(|| s.strip_suffix("rem")) {
        let v = em.trim().parse::<f32>().ok()?;
        return (v.is_finite() && v > 0.0).then_some(parent_px * v);
    }
    let v = parse_signed_svg_length(s)?;
    (v > 0.0).then_some(v)
}

fn parse_svg_color(raw: &str) -> Option<Color> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                Some(Color { r, g, b, a: 255 })
            }
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()? * 17;
                Some(Color { r, g, b, a })
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Color { r, g, b, a: 255 })
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Color { r, g, b, a })
            }
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|x| x.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner
            .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .collect();
        if parts.len() == 3 || parts.len() == 4 {
            let chan = |t: &str| -> Option<u8> {
                if let Some(p) = t.strip_suffix('%') {
                    let v = p.parse::<f32>().ok()?;
                    Some((v * 2.55).round().clamp(0.0, 255.0) as u8)
                } else {
                    Some(t.parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8)
                }
            };
            let a = if parts.len() == 4 {
                let t = parts[3];
                if let Some(p) = t.strip_suffix('%') {
                    (p.parse::<f32>().ok()? * 2.55).round().clamp(0.0, 255.0) as u8
                } else {
                    (t.parse::<f32>().ok()? * 255.0).round().clamp(0.0, 255.0) as u8
                }
            } else {
                255
            };
            return Some(Color {
                r: chan(parts[0])?,
                g: chan(parts[1])?,
                b: chan(parts[2])?,
                a,
            });
        }
    }
    match lower.as_str() {
        "transparent" => Some(Color::TRANSPARENT),
        "black" => Some(Color { r: 0, g: 0, b: 0, a: 255 }),
        "white" => Some(Color { r: 255, g: 255, b: 255, a: 255 }),
        "red" => Some(Color { r: 255, g: 0, b: 0, a: 255 }),
        "green" => Some(Color { r: 0, g: 128, b: 0, a: 255 }),
        "lime" => Some(Color { r: 0, g: 255, b: 0, a: 255 }),
        "blue" => Some(Color { r: 0, g: 0, b: 255, a: 255 }),
        "yellow" => Some(Color { r: 255, g: 255, b: 0, a: 255 }),
        "cyan" | "aqua" => Some(Color { r: 0, g: 255, b: 255, a: 255 }),
        "magenta" | "fuchsia" => Some(Color { r: 255, g: 0, b: 255, a: 255 }),
        "gray" | "grey" => Some(Color { r: 128, g: 128, b: 128, a: 255 }),
        "silver" => Some(Color { r: 192, g: 192, b: 192, a: 255 }),
        "navy" => Some(Color { r: 0, g: 0, b: 128, a: 255 }),
        "teal" => Some(Color { r: 0, g: 128, b: 128, a: 255 }),
        "orange" => Some(Color { r: 255, g: 165, b: 0, a: 255 }),
        "purple" => Some(Color { r: 128, g: 0, b: 128, a: 255 }),
        "maroon" => Some(Color { r: 128, g: 0, b: 0, a: 255 }),
        "olive" => Some(Color { r: 128, g: 128, b: 0, a: 255 }),
        _ => None,
    }
}

fn parse_svg_transform(raw: &str) -> Transform {
    let mut ts = Transform::identity();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        let Some(lp) = rest.find('(') else { break };
        let name = rest[..lp].trim().trim_start_matches(',').trim();
        let after = &rest[lp + 1..];
        let Some(rp) = after.find(')') else { break };
        let args: Vec<f32> = after[..rp]
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .collect();
        let op = match name {
            "translate" => match args.as_slice() {
                [x] => Transform::from_translate(*x, 0.0),
                [x, y, ..] => Transform::from_translate(*x, *y),
                _ => Transform::identity(),
            },
            "scale" => match args.as_slice() {
                [s] => Transform::from_scale(*s, *s),
                [sx, sy, ..] => Transform::from_scale(*sx, *sy),
                _ => Transform::identity(),
            },
            "rotate" => match args.as_slice() {
                [deg] => Transform::from_rotate(*deg),
                [deg, cx, cy, ..] => Transform::from_rotate_at(*deg, *cx, *cy),
                _ => Transform::identity(),
            },
            "skewX" => match args.as_slice() {
                [deg, ..] => Transform::from_skew(deg.to_radians().tan(), 0.0),
                _ => Transform::identity(),
            },
            "skewY" => match args.as_slice() {
                [deg, ..] => Transform::from_skew(0.0, deg.to_radians().tan()),
                _ => Transform::identity(),
            },
            "matrix" => match args.as_slice() {
                [a, b, c, d, e, f, ..] => Transform::from_row(*a, *b, *c, *d, *e, *f),
                _ => Transform::identity(),
            },
            _ => Transform::identity(),
        };
        ts = ts.pre_concat(op);
        rest = after[rp + 1..].trim();
    }
    ts
}
