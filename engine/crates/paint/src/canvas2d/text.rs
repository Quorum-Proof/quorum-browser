//! Canvas 2D font shorthand parsing, `measureText`, and `fillText`/`strokeText` shaping helpers.

use anvil_text::{Fonts, OutlineVerb, ShapedText};
use anvil_types::FontSpec;
use tiny_skia::{Path, PathBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    End,
    Left,
    Right,
    Center,
}

impl TextAlign {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "start" => Self::Start,
            "end" => Self::End,
            "left" => Self::Left,
            "right" => Self::Right,
            "center" => Self::Center,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Left => "left",
            Self::Right => "right",
            Self::Center => "center",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextBaseline {
    Top,
    Hanging,
    Middle,
    Alphabetic,
    Ideographic,
    Bottom,
}

impl TextBaseline {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "top" => Self::Top,
            "hanging" => Self::Hanging,
            "middle" => Self::Middle,
            "alphabetic" => Self::Alphabetic,
            "ideographic" => Self::Ideographic,
            "bottom" => Self::Bottom,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Hanging => "hanging",
            Self::Middle => "middle",
            Self::Alphabetic => "alphabetic",
            Self::Ideographic => "ideographic",
            Self::Bottom => "bottom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDirection {
    Ltr,
    Rtl,
    Inherit,
}

impl TextDirection {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ltr" => Self::Ltr,
            "rtl" => Self::Rtl,
            "inherit" => Self::Inherit,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
            Self::Inherit => "inherit",
        }
    }

    pub fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CanvasTextMetrics {
    pub width: f64,
    pub actual_bounding_box_left: f64,
    pub actual_bounding_box_right: f64,
    pub font_bounding_box_ascent: f64,
    pub font_bounding_box_descent: f64,
    pub actual_bounding_box_ascent: f64,
    pub actual_bounding_box_descent: f64,
    pub em_height_ascent: f64,
    pub em_height_descent: f64,
    pub hanging_baseline: f64,
    pub alphabetic_baseline: f64,
    pub ideographic_baseline: f64,
}

pub fn default_font_spec() -> FontSpec {
    FontSpec {
        families: vec!["sans-serif".into()],
        size: 10.0,
        weight: 400,
        italic: false,
        letter_spacing: 0.0,
        word_spacing: 0.0,
    }
}

/// Parses a CSS `font` shorthand string (as used by `ctx.font`), returning `(FontSpec, normalized_str)`.
pub fn parse_canvas_font(input: &str) -> Option<(FontSpec, String)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }

    // Tokenize up to the font-size token, keeping the remaining slice as the font-family list.
    let mut italic = false;
    let mut weight: u16 = 400;
    let mut seen_style = false;
    let mut seen_variant = false;
    let mut seen_weight = false;
    let mut seen_stretch = false;

    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    let mut parsed_size: Option<f32> = None;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let start = i;
        while i < len && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let tok = &s[start..i];
        let lower = tok.to_ascii_lowercase();

        // Check if token is `<size>` or `<size>/<line-height>`.
        let size_part = lower.split('/').next().unwrap_or("");
        if let Some(px) = parse_font_size_token(size_part) {
            parsed_size = Some(px);
            break;
        }

        if lower == "normal" {
            continue;
        }
        if !seen_style && (lower == "italic" || lower == "oblique") {
            italic = true;
            seen_style = true;
            continue;
        }
        if !seen_variant && lower == "small-caps" {
            seen_variant = true;
            continue;
        }
        if !seen_weight {
            if let Some(w) = parse_weight_token(&lower) {
                weight = w;
                seen_weight = true;
                continue;
            }
        }
        if !seen_stretch && is_stretch_keyword(&lower) {
            seen_stretch = true;
            continue;
        }
        return None;
    }

    let size = parsed_size?;
    if !size.is_finite() || size < 0.0 {
        return None;
    }

    // Skip optional `/ <line-height>` if separated by spaces (e.g. `16px / 1.5 sans-serif`).
    let mut rest = s[i..].trim_start();
    if let Some(after_slash) = rest.strip_prefix('/') {
        let after_slash = after_slash.trim_start();
        let end = after_slash
            .find(char::is_whitespace)
            .unwrap_or(after_slash.len());
        rest = after_slash[end..].trim_start();
    }

    let families = parse_font_family_list(rest)?;
    if families.is_empty() {
        return None;
    }

    let mut norm = String::new();
    if italic {
        norm.push_str("italic ");
    }
    if weight != 400 {
        norm.push_str(&format!("{weight} "));
    }
    if (size - size.round()).abs() < 1e-4 {
        norm.push_str(&format!("{}px ", size.round() as i32));
    } else {
        norm.push_str(&format!("{size}px "));
    }
    for (idx, fam) in families.iter().enumerate() {
        if idx > 0 {
            norm.push_str(", ");
        }
        if fam.contains(' ') {
            norm.push('"');
            norm.push_str(fam);
            norm.push('"');
        } else {
            norm.push_str(fam);
        }
    }

    Some((
        FontSpec {
            families,
            size,
            weight,
            italic,
            letter_spacing: 0.0,
            word_spacing: 0.0,
        },
        norm,
    ))
}

fn parse_font_size_token(tok: &str) -> Option<f32> {
    if tok.is_empty() {
        return None;
    }
    if let Some(n) = tok.strip_suffix("px") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v);
    }
    if let Some(n) = tok.strip_suffix("pt") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * (96.0 / 72.0));
    }
    if let Some(n) = tok.strip_suffix("rem") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * 16.0);
    }
    if let Some(n) = tok.strip_suffix("em") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * 10.0);
    }
    if let Some(n) = tok.strip_suffix('%') {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * 0.1);
    }
    if let Some(n) = tok.strip_suffix("pc") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * 16.0);
    }
    if let Some(n) = tok.strip_suffix("in") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * 96.0);
    }
    if let Some(n) = tok.strip_suffix("cm") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * (96.0 / 2.54));
    }
    if let Some(n) = tok.strip_suffix("mm") {
        let v = n.parse::<f32>().ok()?;
        return (v.is_finite() && v >= 0.0).then_some(v * (96.0 / 25.4));
    }
    match tok {
        "xx-small" => Some(9.0),
        "x-small" => Some(10.0),
        "small" => Some(13.0),
        "medium" => Some(16.0),
        "large" => Some(18.0),
        "x-large" => Some(24.0),
        "xx-large" => Some(32.0),
        _ => None,
    }
}

fn parse_weight_token(tok: &str) -> Option<u16> {
    match tok {
        "bold" | "bolder" => Some(700),
        "lighter" => Some(300),
        _ => {
            let n = tok.parse::<f32>().ok()?;
            if n.is_finite() && (1.0..=1000.0).contains(&n) {
                Some(n.round() as u16)
            } else {
                None
            }
        }
    }
}

fn is_stretch_keyword(tok: &str) -> bool {
    matches!(
        tok,
        "ultra-condensed"
            | "extra-condensed"
            | "condensed"
            | "semi-condensed"
            | "semi-expanded"
            | "expanded"
            | "extra-expanded"
            | "ultra-expanded"
    )
}

fn parse_font_family_list(raw: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in raw.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == ',' {
            let name = cur.trim();
            if !name.is_empty() {
                out.push(name.to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if quote.is_some() {
        return None;
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Computes horizontal offset from anchor `x` for `textAlign` + `direction`.
pub fn text_align_offset(width: f32, align: TextAlign, rtl: bool) -> f32 {
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Right => -width,
        TextAlign::Center => -width * 0.5,
        TextAlign::Start => if rtl { -width } else { 0.0 },
        TextAlign::End => if rtl { 0.0 } else { -width },
    }
}

/// Computes vertical offset from anchor `y` to the alphabetic baseline for `textBaseline`.
/// Per HTML Canvas 2D / Blink, `top`, `bottom`, and `middle` anchor to the font's em box
/// (`em_ascent = size * ascent / (ascent + descent)`).
pub fn text_baseline_offset(shaped: &ShapedText, font_size: f32, baseline: TextBaseline) -> f32 {
    let total = shaped.ascent + shaped.descent;
    let (em_asc, em_desc) = if total > 0.0 && font_size > 0.0 {
        let a = font_size * (shaped.ascent / total);
        (a, font_size - a)
    } else {
        (shaped.ascent, shaped.descent)
    };
    match baseline {
        TextBaseline::Alphabetic => 0.0,
        TextBaseline::Top => em_asc,
        TextBaseline::Hanging => em_asc * 0.8,
        TextBaseline::Middle => (em_asc - em_desc) * 0.5,
        TextBaseline::Ideographic => -em_desc,
        TextBaseline::Bottom => -em_desc,
    }
}

/// Measures a text run for `ctx.measureText(text)`.
pub fn measure_text(
    fonts: &Fonts,
    text: &str,
    font: &FontSpec,
    align: TextAlign,
    baseline: TextBaseline,
    direction: TextDirection,
) -> CanvasTextMetrics {
    let rtl = direction.is_rtl();
    let shaped = fonts.shape(text, font, rtl);
    let align_off = text_align_offset(shaped.width, align, rtl);
    let base_off = text_baseline_offset(&shaped, font.size, baseline);

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_asc = 0.0f32;
    let mut max_desc = 0.0f32;

    for g in &shaped.glyphs {
        if let Some(img) = fonts.glyph(g.font, g.id, font.size, 0.0) {
            let gx0 = align_off + g.x + img.left as f32;
            let gx1 = gx0 + img.width as f32;
            let g_asc = img.top as f32 - g.y;
            let g_desc = (img.height as f32 - img.top as f32) + g.y;
            min_x = min_x.min(gx0);
            max_x = max_x.max(gx1);
            max_asc = max_asc.max(g_asc);
            max_desc = max_desc.max(g_desc);
        }
    }

    let (actual_left, actual_right) = if min_x.is_finite() && max_x.is_finite() {
        ((-min_x).max(0.0) as f64, max_x.max(0.0) as f64)
    } else {
        ((-align_off).max(0.0) as f64, (align_off + shaped.width).max(0.0) as f64)
    };

    let font_asc = (shaped.ascent - base_off) as f64;
    let font_desc = (shaped.descent + base_off) as f64;
    let act_asc = if max_asc > 0.0 {
        (max_asc - base_off) as f64
    } else {
        font_asc
    };
    let act_desc = if max_desc > 0.0 {
        (max_desc + base_off) as f64
    } else {
        font_desc
    };

    let total = shaped.ascent + shaped.descent;
    let (em_asc, em_desc) = if total > 0.0 && font.size > 0.0 {
        let a = font.size * (shaped.ascent / total);
        (a, font.size - a)
    } else {
        (shaped.ascent, shaped.descent)
    };

    CanvasTextMetrics {
        width: shaped.width as f64,
        actual_bounding_box_left: actual_left,
        actual_bounding_box_right: actual_right,
        font_bounding_box_ascent: font_asc,
        font_bounding_box_descent: font_desc,
        actual_bounding_box_ascent: act_asc,
        actual_bounding_box_descent: act_desc,
        em_height_ascent: (em_asc - base_off) as f64,
        em_height_descent: (em_desc + base_off) as f64,
        hanging_baseline: (em_asc * 0.8 - base_off) as f64,
        alphabetic_baseline: (-base_off) as f64,
        ideographic_baseline: (-em_desc - base_off) as f64,
    }
}

/// Builds a combined vector `tiny_skia::Path` for `strokeText` (and transformed/gradient `fillText`).
pub fn shaped_text_path(
    fonts: &Fonts,
    shaped: &ShapedText,
    size: f32,
    origin_x: f32,
    baseline_y: f32,
    scale_x: f32,
) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut has_verbs = false;
    for g in &shaped.glyphs {
        let Some(verbs) = fonts.glyph_outline(g.font, g.id, size) else {
            continue;
        };
        let gx = origin_x + g.x * scale_x;
        let gy = baseline_y + g.y;
        for v in verbs {
            has_verbs = true;
            match v {
                OutlineVerb::MoveTo(x, y) => pb.move_to(gx + x * scale_x, gy + y),
                OutlineVerb::LineTo(x, y) => pb.line_to(gx + x * scale_x, gy + y),
                OutlineVerb::QuadTo(cx, cy, x, y) => {
                    pb.quad_to(gx + cx * scale_x, gy + cy, gx + x * scale_x, gy + y)
                }
                OutlineVerb::CurveTo(c1x, c1y, c2x, c2y, x, y) => pb.cubic_to(
                    gx + c1x * scale_x,
                    gy + c1y,
                    gx + c2x * scale_x,
                    gy + c2y,
                    gx + x * scale_x,
                    gy + y,
                ),
                OutlineVerb::Close => pb.close(),
            }
        }
    }
    if has_verbs {
        pb.finish()
    } else {
        None
    }
}
