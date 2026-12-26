//! Visibility and anti-prompt-injection analysis.
//! Uses `StyleMap` when populated for a node, falling back to HTML attributes
//! and inline `style=""` declarations so an empty `StyleMap` never drops honest content.
use crate::util::attr_ci;
use anvil_dom::{Document, NodeData};
use anvil_types::{
    Color, ComputedStyle, Display, Length, NodeId, Overflow, Position, StyleMap, TextTransform,
    Visibility, WhiteSpace,
};

const MIN_FONT_SIZE_PX: f32 = 3.0;
const MIN_OPACITY: f32 = 0.05;
const MIN_ALPHA_U8: u8 = 15;
const MIN_CONTRAST_RATIO: f32 = 1.15;
const OFFSCREEN_PX: f32 = 500.0;
const TINY_BOX_PX: f32 = 1.0;

#[derive(Debug, Clone, Copy)]
pub(crate) struct VisState {
    pub hard_hidden: bool,
    pub visibility_hidden: bool,
    pub opacity: f32,
    pub font_size: f32,
    pub color: Color,
    pub bg: Color,
    pub has_bg_image: bool,
    pub text_indent_hidden: bool,
    pub text_transform: TextTransform,
    pub white_space: WhiteSpace,
    pub display_override: Option<Display>,
}

impl Default for VisState {
    fn default() -> Self {
        Self {
            hard_hidden: false,
            visibility_hidden: false,
            opacity: 1.0,
            font_size: 16.0,
            color: Color::BLACK,
            bg: Color::WHITE,
            has_bg_image: false,
            text_indent_hidden: false,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            display_override: None,
        }
    }
}

impl VisState {
    pub(crate) fn child_for(&self, doc: &Document, id: NodeId, styles: &StyleMap) -> VisState {
        let mut next = *self;
        next.display_override = None;
        let Some(node) = doc.get(id) else {
            return next;
        };
        if !matches!(node.data, NodeData::Element(_)) {
            return next;
        }
        if self.hard_hidden {
            return next;
        }

        // Attribute-level hiding applies regardless of StyleMap.
        if is_attr_hidden(doc, id) {
            next.hard_hidden = true;
            return next;
        }

        if let Some(s) = styles.get(id) {
            apply_computed_style(&mut next, s, doc, id);
        } else {
            apply_inline_style(&mut next, doc, id);
        }
        next
    }

    pub(crate) fn is_element_hidden(&self) -> bool {
        self.hard_hidden || self.visibility_hidden || self.opacity < MIN_OPACITY
    }

    pub(crate) fn is_text_hidden(&self) -> bool {
        if self.hard_hidden || self.visibility_hidden || self.opacity < MIN_OPACITY {
            return true;
        }
        if self.font_size < MIN_FONT_SIZE_PX {
            return true;
        }
        if self.text_indent_hidden {
            return true;
        }
        if self.color.a < MIN_ALPHA_U8 {
            return true;
        }
        if !self.has_bg_image {
            let fg = composite(self.color, self.bg);
            if contrast_ratio(fg, self.bg) < MIN_CONTRAST_RATIO {
                return true;
            }
        }
        false
    }
}

fn is_attr_hidden(doc: &Document, id: NodeId) -> bool {
    if attr_ci(doc, id, "hidden").is_some() {
        return true;
    }
    if attr_ci(doc, id, "inert").is_some() {
        return true;
    }
    if let Some(v) = attr_ci(doc, id, "aria-hidden") {
        if v.trim().eq_ignore_ascii_case("true") {
            return true;
        }
    }
    if doc.tag(id) == "input" {
        if let Some(t) = attr_ci(doc, id, "type") {
            if t.trim().eq_ignore_ascii_case("hidden") {
                return true;
            }
        }
    }
    false
}

fn apply_computed_style(next: &mut VisState, s: &ComputedStyle, doc: &Document, id: NodeId) {
    next.display_override = Some(s.display);
    if s.display == Display::None {
        next.hard_hidden = true;
        return;
    }
    match s.visibility {
        Visibility::Hidden | Visibility::Collapse => next.visibility_hidden = true,
        Visibility::Visible => next.visibility_hidden = false,
    }
    next.opacity = (next.opacity * s.opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if next.opacity < MIN_OPACITY {
        next.hard_hidden = true;
        return;
    }
    if s.font.size.is_finite() {
        next.font_size = s.font.size;
    }
    next.color = s.color;
    if s.background_color.a > 0 {
        next.bg = composite(s.background_color, next.bg);
        next.has_bg_image = !s.background.is_empty();
    } else if !s.background.is_empty() {
        next.has_bg_image = true;
    }
    next.text_transform = s.text_transform;
    next.white_space = s.white_space;

    // text-indent off-screen
    if is_negative_offscreen(s.text_indent) {
        next.text_indent_hidden = true;
    }

    // Off-screen positioned element
    if matches!(s.position, Position::Absolute | Position::Fixed | Position::Relative)
        && (is_offscreen_inset(s.inset.left)
            || is_offscreen_inset(s.inset.top)
            || is_offscreen_inset(s.inset.right)
            || is_offscreen_inset(s.inset.bottom))
    {
        next.hard_hidden = true;
        return;
    }
    // Extreme negative margins
    if is_negative_offscreen(s.margin.left) || is_negative_offscreen(s.margin.top) {
        next.hard_hidden = true;
        return;
    }

    // Clipped tiny box (sr-only pattern)
    let clips_x = matches!(s.overflow_x, Overflow::Hidden | Overflow::Clip);
    let clips_y = matches!(s.overflow_y, Overflow::Hidden | Overflow::Clip);
    if clips_x && (is_tiny_len(s.width) || s.max_width.is_some_and(is_tiny_len)) {
        next.hard_hidden = true;
        return;
    }
    if clips_y && (is_tiny_len(s.height) || s.max_height.is_some_and(is_tiny_len)) {
        next.hard_hidden = true;
        return;
    }

    // Transform scale(0) or extreme translate
    if let Some(tr) = s.transform {
        let sx = (tr.m[0] * tr.m[0] + tr.m[1] * tr.m[1]).sqrt();
        let sy = (tr.m[2] * tr.m[2] + tr.m[3] * tr.m[3]).sqrt();
        if (sx.is_finite() && sx < 0.05) || (sy.is_finite() && sy < 0.05) {
            next.hard_hidden = true;
            return;
        }
        if tr.m[4].abs() >= 2000.0
            || tr.m[5].abs() >= 2000.0
            || tr.translate_percent.0.abs() >= 200.0
            || tr.translate_percent.1.abs() >= 200.0
        {
            next.hard_hidden = true;
            return;
        }
    }

    // `clip` and `clip-path` are not dedicated fields on ComputedStyle; check `custom`,
    // then fall back to inline style for those two properties if absent.
    let mut saw_clip = false;
    let mut saw_clip_path = false;
    if let Some(c) = s.custom.get("clip") {
        saw_clip = true;
        if is_zero_clip(c) {
            next.hard_hidden = true;
            return;
        }
    }
    if let Some(cp) = s.custom.get("clip-path") {
        saw_clip_path = true;
        if is_zero_clip_path(cp) {
            next.hard_hidden = true;
            return;
        }
    }
    if (!saw_clip || !saw_clip_path) && attr_ci(doc, id, "style").is_some() {
        if let Some(style_str) = attr_ci(doc, id, "style") {
            for (prop, val) in parse_declarations(style_str) {
                if !saw_clip && prop == "clip" && is_zero_clip(&val) {
                    next.hard_hidden = true;
                    return;
                }
                if !saw_clip_path && prop == "clip-path" && is_zero_clip_path(&val) {
                    next.hard_hidden = true;
                    return;
                }
            }
        }
    }
}

fn apply_inline_style(next: &mut VisState, doc: &Document, id: NodeId) {
    let Some(style_str) = attr_ci(doc, id, "style") else {
        return;
    };
    let mut position = Position::Static;
    let mut overflow_x = Overflow::Visible;
    let mut overflow_y = Overflow::Visible;
    let mut width: Option<f32> = None;
    let mut height: Option<f32> = None;
    let mut max_width: Option<f32> = None;
    let mut max_height: Option<f32> = None;
    let mut inset_offscreen = false;
    let parent_font = next.font_size;

    for (prop, val) in parse_declarations(style_str) {
        let lower = val.to_ascii_lowercase();
        match prop.as_str() {
            "display" => {
                if lower == "none" {
                    next.display_override = Some(Display::None);
                    next.hard_hidden = true;
                    return;
                } else if lower == "block" {
                    next.display_override = Some(Display::Block);
                } else if lower == "inline" {
                    next.display_override = Some(Display::Inline);
                } else if lower == "flex" || lower == "grid" {
                    next.display_override = Some(Display::Block);
                }
            }
            "visibility" => match lower.as_str() {
                "hidden" | "collapse" => next.visibility_hidden = true,
                "visible" => next.visibility_hidden = false,
                _ => {}
            },
            "opacity" => {
                if let Some(op) = parse_number(&lower) {
                    next.opacity = (next.opacity * op.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                }
            }
            "font-size" => {
                if let Some(px) = parse_length_px(&lower, parent_font) {
                    next.font_size = px;
                }
            }
            "font" => {
                if let Some(px) = parse_font_shorthand_size(&lower, parent_font) {
                    next.font_size = px;
                }
            }
            "color" => {
                if let Some(c) = parse_color(&lower) {
                    next.color = c;
                }
            }
            "background-color" => {
                if let Some(c) = parse_color(&lower) {
                    if c.a > 0 {
                        next.bg = composite(c, next.bg);
                        next.has_bg_image = false;
                    }
                }
            }
            "background" => {
                if lower.contains("url(") || lower.contains("gradient(") {
                    next.has_bg_image = true;
                }
                if let Some(c) = parse_background_color_from_shorthand(&lower) {
                    if c.a > 0 {
                        next.bg = composite(c, next.bg);
                        if !lower.contains("url(") && !lower.contains("gradient(") {
                            next.has_bg_image = false;
                        }
                    }
                }
            }
            "position" => {
                position = match lower.as_str() {
                    "absolute" => Position::Absolute,
                    "fixed" => Position::Fixed,
                    "relative" => Position::Relative,
                    "sticky" => Position::Sticky,
                    _ => Position::Static,
                };
            }
            "left" | "right" | "top" | "bottom" => {
                if let Some(px) = parse_length_px(&lower, 1280.0) {
                    if px <= -OFFSCREEN_PX || px >= 5000.0 {
                        inset_offscreen = true;
                    }
                } else if let Some(pct) = parse_percent(&lower) {
                    if pct <= -100.0 || pct >= 500.0 {
                        inset_offscreen = true;
                    }
                }
            }
            "margin-left" | "margin-top" => {
                if let Some(px) = parse_length_px(&lower, 1280.0) {
                    if px <= -OFFSCREEN_PX {
                        next.hard_hidden = true;
                        return;
                    }
                }
            }
            "margin" => {
                for tok in lower.split_whitespace() {
                    if let Some(px) = parse_length_px(tok, 1280.0) {
                        if px <= -OFFSCREEN_PX {
                            next.hard_hidden = true;
                            return;
                        }
                    }
                }
            }
            "text-indent" => {
                if let Some(px) = parse_length_px(&lower, 1280.0) {
                    if px <= -OFFSCREEN_PX || px >= 5000.0 {
                        next.text_indent_hidden = true;
                    }
                } else if let Some(pct) = parse_percent(&lower) {
                    if pct <= -100.0 {
                        next.text_indent_hidden = true;
                    }
                }
            }
            "overflow" => {
                let ov = parse_overflow(&lower);
                overflow_x = ov;
                overflow_y = ov;
            }
            "overflow-x" => overflow_x = parse_overflow(&lower),
            "overflow-y" => overflow_y = parse_overflow(&lower),
            "width" => width = parse_length_px(&lower, 1280.0),
            "height" => height = parse_length_px(&lower, 720.0),
            "max-width" => max_width = parse_length_px(&lower, 1280.0),
            "max-height" => max_height = parse_length_px(&lower, 720.0),
            "clip" => {
                if is_zero_clip(&lower) {
                    next.hard_hidden = true;
                    return;
                }
            }
            "clip-path" => {
                if is_zero_clip_path(&lower) {
                    next.hard_hidden = true;
                    return;
                }
            }
            "transform" => {
                if is_hiding_transform(&lower) {
                    next.hard_hidden = true;
                    return;
                }
            }
            "text-transform" => {
                next.text_transform = match lower.as_str() {
                    "uppercase" => TextTransform::Uppercase,
                    "lowercase" => TextTransform::Lowercase,
                    "capitalize" => TextTransform::Capitalize,
                    _ => TextTransform::None,
                };
            }
            "white-space" => {
                next.white_space = match lower.as_str() {
                    "pre" => WhiteSpace::Pre,
                    "pre-wrap" => WhiteSpace::PreWrap,
                    "pre-line" => WhiteSpace::PreLine,
                    "nowrap" => WhiteSpace::NoWrap,
                    "break-spaces" => WhiteSpace::BreakSpaces,
                    _ => WhiteSpace::Normal,
                };
            }
            _ => {}
        }
    }

    if inset_offscreen && matches!(position, Position::Absolute | Position::Fixed | Position::Relative)
    {
        next.hard_hidden = true;
        return;
    }
    let clips_x = matches!(overflow_x, Overflow::Hidden | Overflow::Clip);
    let clips_y = matches!(overflow_y, Overflow::Hidden | Overflow::Clip);
    if clips_x && (width.is_some_and(|w| w <= TINY_BOX_PX) || max_width.is_some_and(|w| w <= TINY_BOX_PX))
    {
        next.hard_hidden = true;
        return;
    }
    if clips_y && (height.is_some_and(|h| h <= TINY_BOX_PX) || max_height.is_some_and(|h| h <= TINY_BOX_PX))
    {
        next.hard_hidden = true;
        return;
    }
    if next.opacity < MIN_OPACITY {
        next.hard_hidden = true;
    }
}

fn is_negative_offscreen(len: Length) -> bool {
    match len {
        Length::Px(p) => p <= -OFFSCREEN_PX,
        Length::Percent(p) => p <= -100.0,
        Length::Calc(p, c) => p <= -OFFSCREEN_PX || c <= -100.0,
        _ => false,
    }
}

fn is_offscreen_inset(len: Length) -> bool {
    match len {
        Length::Px(p) => p <= -OFFSCREEN_PX || p >= 5000.0,
        Length::Percent(p) => p <= -100.0 || p >= 500.0,
        Length::Calc(p, c) => p <= -OFFSCREEN_PX || p >= 5000.0 || c <= -100.0 || c >= 500.0,
        _ => false,
    }
}

fn is_tiny_len(len: Length) -> bool {
    match len {
        Length::Px(p) => p.is_finite() && p <= TINY_BOX_PX,
        Length::Percent(p) => p.is_finite() && p <= 0.0,
        _ => false,
    }
}

fn parse_overflow(v: &str) -> Overflow {
    match v.trim() {
        "hidden" => Overflow::Hidden,
        "clip" => Overflow::Clip,
        "scroll" => Overflow::Scroll,
        "auto" => Overflow::Auto,
        _ => Overflow::Visible,
    }
}

fn strip_css_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn parse_declarations(style: &str) -> Vec<(String, String)> {
    let clean = strip_css_comments(style);
    let mut out = Vec::new();
    for part in split_top_level(&clean, ';') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        let prop = k.trim().to_ascii_lowercase();
        let mut val = v.trim();
        if let Some(idx) = val.to_ascii_lowercase().rfind("!important") {
            val = val[..idx].trim();
        }
        if !prop.is_empty() && !val.is_empty() {
            out.push((prop, val.to_string()));
        }
    }
    out
}

fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            c if c == sep && depth == 0 => {
                out.push(&s[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

fn parse_number(s: &str) -> Option<f32> {
    let v: f32 = s.trim().parse().ok()?;
    v.is_finite().then_some(v)
}

fn parse_percent(s: &str) -> Option<f32> {
    let t = s.trim().strip_suffix('%')?;
    parse_number(t)
}

fn parse_length_px(s: &str, ref_px: f32) -> Option<f32> {
    let t = s.trim().to_ascii_lowercase();
    if t == "0" {
        return Some(0.0);
    }
    if let Some(n) = t.strip_suffix("px") {
        return parse_number(n);
    }
    if let Some(n) = t.strip_suffix("pt") {
        return parse_number(n).map(|v| v * 96.0 / 72.0);
    }
    if let Some(n) = t.strip_suffix("pc") {
        return parse_number(n).map(|v| v * 16.0);
    }
    if let Some(n) = t.strip_suffix("rem") {
        return parse_number(n).map(|v| v * 16.0);
    }
    if let Some(n) = t.strip_suffix("em") {
        return parse_number(n).map(|v| v * ref_px);
    }
    if let Some(n) = t.strip_suffix("vw") {
        return parse_number(n).map(|v| v * 12.8);
    }
    if let Some(n) = t.strip_suffix("vh") {
        return parse_number(n).map(|v| v * 7.2);
    }
    if let Some(n) = t.strip_suffix("in") {
        return parse_number(n).map(|v| v * 96.0);
    }
    if let Some(n) = t.strip_suffix("cm") {
        return parse_number(n).map(|v| v * 96.0 / 2.54);
    }
    if let Some(n) = t.strip_suffix("mm") {
        return parse_number(n).map(|v| v * 96.0 / 25.4);
    }
    if let Some(n) = t.strip_suffix('%') {
        return parse_number(n).map(|v| v * ref_px / 100.0);
    }
    None
}

fn parse_font_shorthand_size(s: &str, parent_font: f32) -> Option<f32> {
    for tok in s.split_whitespace() {
        let size_part = tok.split('/').next().unwrap_or(tok);
        if let Some(px) = parse_length_px(size_part, parent_font) {
            return Some(px);
        }
    }
    None
}

fn parse_background_color_from_shorthand(s: &str) -> Option<Color> {
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut tokens = Vec::new();
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            c if c.is_whitespace() && depth == 0 => {
                if start < i {
                    tokens.push(&s[start..i]);
                }
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    if start < s.len() {
        tokens.push(&s[start..]);
    }
    for tok in tokens {
        if let Some(c) = parse_color(tok) {
            return Some(c);
        }
    }
    None
}

pub(crate) fn is_zero_clip(val: &str) -> bool {
    let lower = val.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("rect(").and_then(|s| s.strip_suffix(')')) else {
        return false;
    };
    let nums: Vec<f32> = rest
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|t| parse_length_px(t, 100.0))
        .collect();
    if nums.len() != 4 {
        return false;
    }
    let (top, right, bottom, left) = (nums[0], nums[1], nums[2], nums[3]);
    (right - left) <= 1.0 || (bottom - top) <= 1.0
}

pub(crate) fn is_zero_clip_path(val: &str) -> bool {
    let lower = val.trim().to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("inset(").and_then(|s| s.strip_suffix(')')) {
        let before_round = inner.split("round").next().unwrap_or(inner);
        let parts: Vec<&str> = before_round.split_whitespace().collect();
        if !parts.is_empty() && parts.iter().any(|p| parse_percent(p).is_some_and(|v| v >= 50.0)) {
            return true;
        }
        if parts.len() == 1 && parse_percent(parts[0]).is_some_and(|v| v >= 50.0) {
            return true;
        }
    }
    if let Some(inner) = lower.strip_prefix("circle(").and_then(|s| s.strip_suffix(')')) {
        let radius = inner.split_whitespace().next().unwrap_or("");
        if parse_length_px(radius, 100.0).is_some_and(|v| v <= 0.5)
            || parse_percent(radius).is_some_and(|v| v <= 0.5)
        {
            return true;
        }
    }
    if let Some(inner) = lower.strip_prefix("ellipse(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split_whitespace().collect();
        if parts.iter().take(2).any(|r| {
            parse_length_px(r, 100.0).is_some_and(|v| v <= 0.5)
                || parse_percent(r).is_some_and(|v| v <= 0.5)
        }) {
            return true;
        }
    }
    if let Some(inner) = lower.strip_prefix("polygon(").and_then(|s| s.strip_suffix(')')) {
        let pts: Vec<(f32, f32)> = inner
            .split(',')
            .filter_map(|pt| {
                let mut it = pt.split_whitespace();
                let x = it.next()?;
                let y = it.next()?;
                let xv = parse_percent(x).or_else(|| parse_length_px(x, 100.0))?;
                let yv = parse_percent(y).or_else(|| parse_length_px(y, 100.0))?;
                Some((xv, yv))
            })
            .collect();
        if pts.len() >= 3 {
            let first = pts[0];
            if pts.iter().all(|p| (p.0 - first.0).abs() <= 0.1 && (p.1 - first.1).abs() <= 0.1) {
                return true;
            }
            if pts.iter().all(|p| (p.0 - first.0).abs() <= 0.1)
                || pts.iter().all(|p| (p.1 - first.1).abs() <= 0.1)
            {
                return true;
            }
        }
    }
    false
}

fn is_hiding_transform(lower: &str) -> bool {
    let mut rest = lower;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].split_whitespace().last().unwrap_or("");
        let Some(close_rel) = rest[open + 1..].find(')') else {
            break;
        };
        let args = &rest[open + 1..open + 1 + close_rel];
        let vals: Vec<&str> = args.split(',').map(|s| s.trim()).collect();
        match name {
            "scale" | "scale3d" => {
                if vals.iter().take(2).any(|v| parse_number(v).is_some_and(|n| n.abs() < 0.05)) {
                    return true;
                }
            }
            "scalex" | "scaley" => {
                if vals.first().and_then(|v| parse_number(v)).is_some_and(|n| n.abs() < 0.05) {
                    return true;
                }
            }
            "translate" | "translatex" | "translatey" | "translate3d" => {
                for v in vals.iter().take(2) {
                    if parse_length_px(v, 1280.0).is_some_and(|p| p.abs() >= 2000.0)
                        || parse_percent(v).is_some_and(|p| p.abs() >= 200.0)
                    {
                        return true;
                    }
                }
            }
            "matrix" if vals.len() == 6 => {
                let a = parse_number(vals[0]).unwrap_or(1.0);
                let b = parse_number(vals[1]).unwrap_or(0.0);
                let c = parse_number(vals[2]).unwrap_or(0.0);
                let d = parse_number(vals[3]).unwrap_or(1.0);
                let tx = parse_number(vals[4]).unwrap_or(0.0);
                let ty = parse_number(vals[5]).unwrap_or(0.0);
                let sx = (a * a + b * b).sqrt();
                let sy = (c * c + d * d).sqrt();
                if sx < 0.05 || sy < 0.05 || tx.abs() >= 2000.0 || ty.abs() >= 2000.0 {
                    return true;
                }
            }
            _ => {}
        }
        rest = &rest[open + 1 + close_rel + 1..];
    }
    false
}

pub(crate) fn parse_color(s: &str) -> Option<Color> {
    let t = s.trim().to_ascii_lowercase();
    if let Some(hex) = t.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if let Some(inner) = t.strip_prefix("rgb(").or_else(|| t.strip_prefix("rgba(")) {
        let inner = inner.strip_suffix(')')?;
        return parse_rgb_fn(inner);
    }
    if let Some(inner) = t.strip_prefix("hsl(").or_else(|| t.strip_prefix("hsla(")) {
        let inner = inner.strip_suffix(')')?;
        return parse_hsl_fn(inner);
    }
    named_color(&t)
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let b = hex.as_bytes();
    let d = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    match b.len() {
        3 => Some(Color { r: d(b[0])? * 17, g: d(b[1])? * 17, b: d(b[2])? * 17, a: 255 }),
        4 => Some(Color { r: d(b[0])? * 17, g: d(b[1])? * 17, b: d(b[2])? * 17, a: d(b[3])? * 17 }),
        6 => Some(Color {
            r: d(b[0])? * 16 + d(b[1])?,
            g: d(b[2])? * 16 + d(b[3])?,
            b: d(b[4])? * 16 + d(b[5])?,
            a: 255,
        }),
        8 => Some(Color {
            r: d(b[0])? * 16 + d(b[1])?,
            g: d(b[2])? * 16 + d(b[3])?,
            b: d(b[4])? * 16 + d(b[5])?,
            a: d(b[6])? * 16 + d(b[7])?,
        }),
        _ => None,
    }
}

fn parse_rgb_fn(inner: &str) -> Option<Color> {
    let (channels_part, slash_alpha) = match inner.split_once('/') {
        Some((a, b)) => (a, Some(b.trim())),
        None => (inner, None),
    };
    let parts: Vec<&str> = channels_part
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let ch = |s: &str| -> Option<u8> {
        if let Some(pct) = parse_percent(s) {
            Some((pct.clamp(0.0, 100.0) * 2.55).round() as u8)
        } else {
            parse_number(s).map(|v| v.clamp(0.0, 255.0).round() as u8)
        }
    };
    let r = ch(parts[0])?;
    let g = ch(parts[1])?;
    let b = ch(parts[2])?;
    let alpha_tok = slash_alpha.or_else(|| parts.get(3).copied());
    let a = match alpha_tok {
        Some(tok) => {
            if let Some(pct) = parse_percent(tok) {
                (pct.clamp(0.0, 100.0) * 2.55).round() as u8
            } else {
                (parse_number(tok)?.clamp(0.0, 1.0) * 255.0).round() as u8
            }
        }
        None => 255,
    };
    Some(Color { r, g, b, a })
}

fn parse_hsl_fn(inner: &str) -> Option<Color> {
    let (channels_part, slash_alpha) = match inner.split_once('/') {
        Some((a, b)) => (a, Some(b.trim())),
        None => (inner, None),
    };
    let parts: Vec<&str> = channels_part
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let h_raw = parts[0]
        .strip_suffix("deg")
        .unwrap_or(parts[0]);
    let h = parse_number(h_raw)?.rem_euclid(360.0) / 360.0;
    let s = (parse_percent(parts[1])? / 100.0).clamp(0.0, 1.0);
    let l = (parse_percent(parts[2])? / 100.0).clamp(0.0, 1.0);
    let alpha_tok = slash_alpha.or_else(|| parts.get(3).copied());
    let a = match alpha_tok {
        Some(tok) => {
            if let Some(pct) = parse_percent(tok) {
                (pct.clamp(0.0, 100.0) * 2.55).round() as u8
            } else {
                (parse_number(tok)?.clamp(0.0, 1.0) * 255.0).round() as u8
            }
        }
        None => 255,
    };
    let (r, g, b) = hsl_to_rgb(h, s, l);
    Some(Color { r, g, b, a })
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (
        (hue(h + 1.0 / 3.0) * 255.0).round() as u8,
        (hue(h) * 255.0).round() as u8,
        (hue(h - 1.0 / 3.0) * 255.0).round() as u8,
    )
}

fn named_color(name: &str) -> Option<Color> {
    let c = match name {
        "transparent" => Color::TRANSPARENT,
        "black" => Color { r: 0, g: 0, b: 0, a: 255 },
        "white" => Color { r: 255, g: 255, b: 255, a: 255 },
        "red" => Color { r: 255, g: 0, b: 0, a: 255 },
        "green" => Color { r: 0, g: 128, b: 0, a: 255 },
        "lime" => Color { r: 0, g: 255, b: 0, a: 255 },
        "blue" => Color { r: 0, g: 0, b: 255, a: 255 },
        "yellow" => Color { r: 255, g: 255, b: 0, a: 255 },
        "cyan" | "aqua" => Color { r: 0, g: 255, b: 255, a: 255 },
        "magenta" | "fuchsia" => Color { r: 255, g: 0, b: 255, a: 255 },
        "gray" | "grey" => Color { r: 128, g: 128, b: 128, a: 255 },
        "silver" => Color { r: 192, g: 192, b: 192, a: 255 },
        "lightgray" | "lightgrey" => Color { r: 211, g: 211, b: 211, a: 255 },
        "darkgray" | "darkgrey" => Color { r: 169, g: 169, b: 169, a: 255 },
        "dimgray" | "dimgrey" => Color { r: 105, g: 105, b: 105, a: 255 },
        "gainsboro" => Color { r: 220, g: 220, b: 220, a: 255 },
        "whitesmoke" => Color { r: 245, g: 245, b: 245, a: 255 },
        "snow" => Color { r: 255, g: 250, b: 250, a: 255 },
        "ivory" => Color { r: 255, g: 255, b: 240, a: 255 },
        "ghostwhite" => Color { r: 248, g: 248, b: 255, a: 255 },
        "floralwhite" => Color { r: 255, g: 250, b: 240, a: 255 },
        "seashell" => Color { r: 255, g: 245, b: 238, a: 255 },
        "aliceblue" => Color { r: 240, g: 248, b: 255, a: 255 },
        "azure" => Color { r: 240, g: 255, b: 255, a: 255 },
        "honeydew" => Color { r: 240, g: 255, b: 240, a: 255 },
        "mintcream" => Color { r: 245, g: 255, b: 250, a: 255 },
        "linen" => Color { r: 250, g: 240, b: 230, a: 255 },
        "beige" => Color { r: 245, g: 245, b: 220, a: 255 },
        "lavender" => Color { r: 230, g: 230, b: 250, a: 255 },
        "mistyrose" => Color { r: 255, g: 228, b: 225, a: 255 },
        "orange" => Color { r: 255, g: 165, b: 0, a: 255 },
        "purple" => Color { r: 128, g: 0, b: 128, a: 255 },
        "pink" => Color { r: 255, g: 192, b: 203, a: 255 },
        "brown" => Color { r: 165, g: 42, b: 42, a: 255 },
        "navy" => Color { r: 0, g: 0, b: 128, a: 255 },
        "teal" => Color { r: 0, g: 128, b: 128, a: 255 },
        "olive" => Color { r: 128, g: 128, b: 0, a: 255 },
        "maroon" => Color { r: 128, g: 0, b: 0, a: 255 },
        "darkblue" => Color { r: 0, g: 0, b: 139, a: 255 },
        "darkred" => Color { r: 139, g: 0, b: 0, a: 255 },
        "darkgreen" => Color { r: 0, g: 100, b: 0, a: 255 },
        "gold" => Color { r: 255, g: 215, b: 0, a: 255 },
        "indigo" => Color { r: 75, g: 0, b: 130, a: 255 },
        "violet" => Color { r: 238, g: 130, b: 238, a: 255 },
        "crimson" => Color { r: 220, g: 20, b: 60, a: 255 },
        "coral" => Color { r: 255, g: 127, b: 80, a: 255 },
        "salmon" => Color { r: 250, g: 128, b: 114, a: 255 },
        "khaki" => Color { r: 240, g: 230, b: 140, a: 255 },
        "plum" => Color { r: 221, g: 160, b: 221, a: 255 },
        "orchid" => Color { r: 218, g: 112, b: 214, a: 255 },
        "tan" => Color { r: 210, g: 180, b: 140, a: 255 },
        "wheat" => Color { r: 245, g: 222, b: 179, a: 255 },
        "skyblue" => Color { r: 135, g: 206, b: 235, a: 255 },
        "steelblue" => Color { r: 70, g: 130, b: 180, a: 255 },
        "slategray" | "slategrey" => Color { r: 112, g: 128, b: 144, a: 255 },
        "charcoal" => return None,
        _ => return None,
    };
    Some(c)
}

pub(crate) fn composite(fg: Color, bg: Color) -> Color {
    let a = fg.a as f32 / 255.0;
    let inv = 1.0 - a;
    Color {
        r: (fg.r as f32 * a + bg.r as f32 * inv).round().clamp(0.0, 255.0) as u8,
        g: (fg.g as f32 * a + bg.g as f32 * inv).round().clamp(0.0, 255.0) as u8,
        b: (fg.b as f32 * a + bg.b as f32 * inv).round().clamp(0.0, 255.0) as u8,
        a: 255,
    }
}

fn srgb_channel_lum(c: u8) -> f32 {
    let s = c as f32 / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Color) -> f32 {
    0.2126 * srgb_channel_lum(c.r)
        + 0.7152 * srgb_channel_lum(c.g)
        + 0.0722 * srgb_channel_lum(c.b)
}

pub(crate) fn contrast_ratio(a: Color, b: Color) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub(crate) fn apply_text_transform(s: &str, tf: TextTransform) -> String {
    match tf {
        TextTransform::None => s.to_string(),
        TextTransform::Uppercase => s.to_uppercase(),
        TextTransform::Lowercase => s.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(s.len());
            let mut new_word = true;
            for ch in s.chars() {
                if ch.is_alphanumeric() {
                    if new_word {
                        for u in ch.to_uppercase() {
                            out.push(u);
                        }
                        new_word = false;
                    } else {
                        out.push(ch);
                    }
                } else {
                    out.push(ch);
                    new_word = true;
                }
            }
            out
        }
    }
}
