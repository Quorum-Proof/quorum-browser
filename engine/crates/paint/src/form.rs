use crate::background;
use crate::context::PaintContext;
use crate::geometry::{
    border_widths, circle_path, is_valid_rect, rounded_rect_path, to_skia_color, Radii,
};
use crate::text;
use anvil_dom::Document;
use anvil_types::{Color, ComputedStyle, NodeId, Pseudo, Rect, Visibility};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Stroke};

const ACCENT_BLUE: Color = Color { r: 0, g: 117, b: 255, a: 255 };
const ACCENT_BLUE_DISABLED: Color = Color { r: 153, g: 194, b: 255, a: 255 };
const METER_GREEN: Color = Color { r: 22, g: 138, b: 56, a: 255 };
const METER_YELLOW: Color = Color { r: 217, g: 155, b: 12, a: 255 };
const METER_RED: Color = Color { r: 212, g: 47, b: 47, a: 255 };
const TRACK_BG: Color = Color { r: 239, g: 239, b: 239, a: 255 };
const TRACK_BORDER: Color = Color { r: 178, g: 178, b: 178, a: 255 };
const CONTROL_BORDER: Color = Color { r: 118, g: 118, b: 118, a: 255 };
const CONTROL_BORDER_DISABLED: Color = Color { r: 184, g: 184, b: 184, a: 255 };
const BUTTON_BG: Color = Color { r: 239, g: 239, b: 239, a: 255 };
const BUTTON_BG_DISABLED: Color = Color { r: 224, g: 224, b: 224, a: 255 };
const PLACEHOLDER_GRAY: Color = Color { r: 117, g: 117, b: 117, a: 255 };
const CHEVRON_DARK: Color = Color { r: 51, g: 51, b: 51, a: 255 };

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlKind {
    Checkbox,
    Radio,
    Button,
    Select,
    TextInput,
    Password,
    Textarea,
    Range,
    Progress,
    Meter,
    ColorInput,
    Hidden,
}

fn classify(doc: &Document, node: Option<NodeId>) -> Option<ControlKind> {
    let nid = node?;
    match doc.tag(nid) {
        "button" => Some(ControlKind::Button),
        "select" => Some(ControlKind::Select),
        "textarea" => Some(ControlKind::Textarea),
        "progress" => Some(ControlKind::Progress),
        "meter" => Some(ControlKind::Meter),
        "input" => {
            let ty = doc.attr(nid, "type").unwrap_or("text");
            if ty.eq_ignore_ascii_case("hidden") {
                Some(ControlKind::Hidden)
            } else if ty.eq_ignore_ascii_case("checkbox") {
                Some(ControlKind::Checkbox)
            } else if ty.eq_ignore_ascii_case("radio") {
                Some(ControlKind::Radio)
            } else if ty.eq_ignore_ascii_case("button")
                || ty.eq_ignore_ascii_case("submit")
                || ty.eq_ignore_ascii_case("reset")
            {
                Some(ControlKind::Button)
            } else if ty.eq_ignore_ascii_case("password") {
                Some(ControlKind::Password)
            } else if ty.eq_ignore_ascii_case("range") {
                Some(ControlKind::Range)
            } else if ty.eq_ignore_ascii_case("color") {
                Some(ControlKind::ColorInput)
            } else {
                Some(ControlKind::TextInput)
            }
        }
        _ => None,
    }
}

pub(crate) fn is_form_control(doc: &Document, node: Option<NodeId>) -> bool {
    classify(doc, node).is_some()
}

pub(crate) fn is_atomic_native_control(doc: &Document, node: Option<NodeId>) -> bool {
    matches!(
        classify(doc, node),
        Some(
            ControlKind::Checkbox
                | ControlKind::Radio
                | ControlKind::Range
                | ControlKind::Progress
                | ControlKind::Meter
                | ControlKind::Hidden
        )
    )
}

fn has_author_border(style: &ComputedStyle) -> bool {
    let bw = border_widths(style);
    bw.top > 0.0 || bw.right > 0.0 || bw.bottom > 0.0 || bw.left > 0.0
}

fn has_author_bg(style: &ComputedStyle) -> bool {
    style.background_color.a > 0 || !style.background.is_empty()
}

/// Draws background & default plain border chrome for text inputs, selects, buttons, and textareas.
pub(crate) fn paint_form_chrome(ctx: &mut PaintContext<'_>, box_idx: usize, style: &ComputedStyle) {
    let b = &ctx.layout.boxes[box_idx];
    let Some(kind) = classify(ctx.doc, b.node) else {
        return;
    };
    if matches!(
        kind,
        ControlKind::Checkbox
            | ControlKind::Radio
            | ControlKind::Hidden
            | ControlKind::Range
            | ControlKind::Progress
            | ControlKind::Meter
    ) {
        return;
    }
    let rect = b.rect;
    if !is_valid_rect(rect) {
        return;
    }
    let disabled = b.node.is_some_and(|n| ctx.doc.attr(n, "disabled").is_some());

    if has_author_bg(style) {
        background::paint_box_background(ctx, rect, b.content, style);
    } else {
        let bg = match kind {
            ControlKind::Button => {
                if disabled { BUTTON_BG_DISABLED } else { BUTTON_BG }
            }
            ControlKind::Select => {
                if disabled { BUTTON_BG_DISABLED } else { Color::WHITE }
            }
            ControlKind::TextInput
            | ControlKind::Password
            | ControlKind::Textarea
            | ControlKind::ColorInput => {
                if disabled { BUTTON_BG } else { Color::WHITE }
            }
            _ => Color::WHITE,
        };
        let default_r = match kind {
            ControlKind::Button | ControlKind::Select => 3.0,
            _ => 2.0,
        };
        let mut radii = Radii::resolve(&style.radius, rect.w, rect.h);
        if radii.is_zero() {
            radii = Radii::uniform(default_r, rect.w, rect.h);
        }
        if let Some(path) = rounded_rect_path(rect, radii) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(bg));
            paint.anti_alias = true;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
    }

    if !has_author_border(style) {
        let default_r = match kind {
            ControlKind::Button | ControlKind::Select => 3.0,
            _ => 2.0,
        };
        let mut radii = Radii::resolve(&style.radius, rect.w, rect.h);
        if radii.is_zero() {
            radii = Radii::uniform(default_r, rect.w, rect.h);
        }
        let stroke_rect = Rect::new(rect.x + 0.5, rect.y + 0.5, (rect.w - 1.0).max(0.0), (rect.h - 1.0).max(0.0));
        if let Some(path) = rounded_rect_path(stroke_rect, radii.inset(0.5, 0.5, 0.5, 0.5)) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(if disabled {
                CONTROL_BORDER_DISABLED
            } else {
                CONTROL_BORDER
            }));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 1.0,
                ..Stroke::default()
            };
            ctx.target
                .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
    }
}

/// Paints form control foregrounds: checkbox/radio shapes, select chevron, slider track,
/// color swatch, and control text when no child layout boxes already paint it.
pub(crate) fn paint_form_foreground(ctx: &mut PaintContext<'_>, box_idx: usize) {
    let style = ctx.style_of(box_idx).clone();
    if style.visibility != Visibility::Visible {
        return;
    }
    let b = &ctx.layout.boxes[box_idx];
    let Some(nid) = b.node else {
        return;
    };
    let Some(kind) = classify(ctx.doc, Some(nid)) else {
        return;
    };
    if kind == ControlKind::Hidden {
        return;
    }
    let rect = b.rect;
    if !is_valid_rect(rect) {
        return;
    }
    let has_children = !b.children.is_empty();
    let content = if is_valid_rect(b.content) { b.content } else { rect };
    let disabled = ctx.doc.attr(nid, "disabled").is_some();
    ctx.stats.boxes_painted += 1;

    match kind {
        ControlKind::Checkbox => paint_checkbox(ctx, rect, ctx.doc.is_checked(nid), disabled, &style),
        ControlKind::Radio => paint_radio(ctx, rect, ctx.doc.is_checked(nid), disabled, &style),
        ControlKind::Range => paint_range(ctx, rect, nid, disabled),
        ControlKind::Progress => paint_progress(ctx, rect, nid),
        ControlKind::Meter => paint_meter(ctx, rect, nid),
        ControlKind::ColorInput => paint_color_swatch(ctx, rect, nid),
        ControlKind::Select => {
            paint_select_chevron(ctx, rect, disabled);
            if !has_children {
                if let Some(label) = selected_option_text(ctx.doc, nid, ctx.form_values.and_then(|m| m.get(&nid)).map(String::as_str)) {
                    let pad = 6.0;
                    let chev_w = rect.h.min(20.0);
                    let text_area = Rect::new(
                        content.x + pad,
                        content.y,
                        (content.w - pad - chev_w).max(0.0),
                        content.h,
                    );
                    paint_control_label(ctx, text_area, &label, &style, style.color, false, true);
                }
            }
        }
        ControlKind::Button => {
            if !has_children {
                let label = button_label(ctx.doc, nid);
                if !label.is_empty() {
                    let color = if disabled { PLACEHOLDER_GRAY } else { style.color };
                    paint_control_label(ctx, content, &label, &style, color, true, true);
                }
            }
        }
        ControlKind::TextInput | ControlKind::Password => {
            if !has_children {
                let val = ctx.form_values.and_then(|m| m.get(&nid)).map(String::as_str)
                    .or_else(|| ctx.doc.attr(nid, "value")).unwrap_or("");
                let (text_str, is_placeholder) = if !val.is_empty() {
                    if kind == ControlKind::Password {
                        ("•".repeat(val.chars().count()), false)
                    } else {
                        (val.to_string(), false)
                    }
                } else if let Some(ph) = ctx.doc.attr(nid, "placeholder") {
                    (ph.to_string(), true)
                } else {
                    (String::new(), false)
                };
                if !text_str.is_empty() {
                    let color = if is_placeholder {
                        ctx.styles
                            .pseudo
                            .get(&(nid, Pseudo::Placeholder))
                            .map(|s| s.color)
                            .unwrap_or(PLACEHOLDER_GRAY)
                    } else if disabled {
                        PLACEHOLDER_GRAY
                    } else {
                        style.color
                    };
                    let pad = if content == rect { 6.0 } else { 0.0 };
                    let text_area = Rect::new(
                        content.x + pad,
                        content.y,
                        (content.w - pad * 2.0).max(0.0),
                        content.h,
                    );
                    paint_control_label(ctx, text_area, &text_str, &style, color, false, true);
                }
            }
        }
        ControlKind::Textarea => {
            if !has_children {
                let val = ctx.form_values.and_then(|m| m.get(&nid)).cloned().unwrap_or_else(|| ctx.doc.text_content(nid));
                let (text_str, is_placeholder) = if !val.is_empty() {
                    (val, false)
                } else if let Some(ph) = ctx.doc.attr(nid, "placeholder") {
                    (ph.to_string(), true)
                } else {
                    (String::new(), false)
                };
                if !text_str.is_empty() {
                    let color = if is_placeholder || disabled {
                        PLACEHOLDER_GRAY
                    } else {
                        style.color
                    };
                    let pad = if content == rect { 4.0 } else { 0.0 };
                    let text_area = Rect::new(
                        content.x + pad,
                        content.y + pad,
                        (content.w - pad * 2.0).max(0.0),
                        (content.h - pad * 2.0).max(0.0),
                    );
                    paint_control_label(ctx, text_area, &text_str, &style, color, false, false);
                }
            }
        }
        ControlKind::Hidden => {}
    }
}

fn paint_checkbox(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    checked: bool,
    disabled: bool,
    style: &ComputedStyle,
) {
    let side = rect.w.min(rect.h);
    if side < 2.0 {
        return;
    }
    let bx = rect.x + (rect.w - side) * 0.5;
    let by = rect.y + (rect.h - side) * 0.5;
    let sq = Rect::new(bx, by, side, side);
    let r = (side * 0.18).clamp(1.5, 4.0);
    let radii = Radii::uniform(r, side, side);

    if checked {
        let fill = if disabled { ACCENT_BLUE_DISABLED } else { ACCENT_BLUE };
        if let Some(path) = rounded_rect_path(sq, radii) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(fill));
            paint.anti_alias = true;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
        // Crisp white checkmark.
        let mut pb = PathBuilder::new();
        pb.move_to(bx + side * 0.22, by + side * 0.52);
        pb.line_to(bx + side * 0.42, by + side * 0.72);
        pb.line_to(bx + side * 0.78, by + side * 0.28);
        if let Some(tick) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(Color::WHITE));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: (side * 0.14).max(1.25),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            ctx.target
                .stroke_path(&tick, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
    } else {
        let bg = if style.background_color.a > 0 {
            style.background_color
        } else if disabled {
            BUTTON_BG
        } else {
            Color::WHITE
        };
        if let Some(path) = rounded_rect_path(sq, radii) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(bg));
            paint.anti_alias = true;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
        let inset = 0.6;
        let br = Rect::new(bx + inset, by + inset, (side - inset * 2.0).max(0.0), (side - inset * 2.0).max(0.0));
        if let Some(path) = rounded_rect_path(br, radii.inset(inset, inset, inset, inset)) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(if disabled {
                CONTROL_BORDER_DISABLED
            } else {
                CONTROL_BORDER
            }));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 1.25,
                ..Stroke::default()
            };
            ctx.target
                .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
    }
}

fn paint_radio(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    checked: bool,
    disabled: bool,
    style: &ComputedStyle,
) {
    let side = rect.w.min(rect.h);
    if side < 2.0 {
        return;
    }
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let outer_r = (side * 0.5 - 0.75).max(0.5);

    let bg = if style.background_color.a > 0 {
        style.background_color
    } else if disabled {
        BUTTON_BG
    } else {
        Color::WHITE
    };
    if let Some(circle) = circle_path(cx, cy, outer_r) {
        let mut fill_paint = Paint::default();
        fill_paint.set_color(to_skia_color(bg));
        fill_paint.anti_alias = true;
        ctx.target
            .fill_path(&circle, &fill_paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());

        let ring_color = if checked {
            if disabled { ACCENT_BLUE_DISABLED } else { ACCENT_BLUE }
        } else if disabled {
            CONTROL_BORDER_DISABLED
        } else {
            CONTROL_BORDER
        };
        let mut stroke_paint = Paint::default();
        stroke_paint.set_color(to_skia_color(ring_color));
        stroke_paint.anti_alias = true;
        let stroke = Stroke {
            width: if checked { 1.5 } else { 1.25 },
            ..Stroke::default()
        };
        ctx.target
            .stroke_path(&circle, &stroke_paint, &stroke, ctx.transform, ctx.mask.as_ref());
    }

    if checked {
        let dot_r = (side * 0.25).max(1.5);
        if let Some(dot) = circle_path(cx, cy, dot_r) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(if disabled {
                ACCENT_BLUE_DISABLED
            } else {
                ACCENT_BLUE
            }));
            paint.anti_alias = true;
            ctx.target
                .fill_path(&dot, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
    }
}

fn paint_select_chevron(ctx: &mut PaintContext<'_>, rect: Rect, disabled: bool) {
    let chev_zone = rect.h.clamp(10.0, 20.0);
    let cx = rect.x + rect.w - chev_zone * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let half_w = (chev_zone * 0.22).clamp(2.5, 5.0);
    let half_h = half_w * 0.55;

    let mut pb = PathBuilder::new();
    pb.move_to(cx - half_w, cy - half_h);
    pb.line_to(cx, cy + half_h);
    pb.line_to(cx + half_w, cy - half_h);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(if disabled {
            CONTROL_BORDER_DISABLED
        } else {
            CHEVRON_DARK
        }));
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.5,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        ctx.target
            .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
    }
}

fn paint_range(ctx: &mut PaintContext<'_>, rect: Rect, nid: NodeId, disabled: bool) {
    let min: f32 = ctx.doc.attr(nid, "min").and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let max: f32 = ctx.doc.attr(nid, "max").and_then(|s| s.parse().ok()).unwrap_or(100.0);
    let val: f32 = ctx
        .doc
        .attr(nid, "value")
        .and_then(|s| s.parse().ok())
        .unwrap_or((min + max) * 0.5);
    let t = if (max - min).abs() > 1e-6 {
        ((val - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let thumb_r = (rect.h * 0.35).clamp(4.0, 8.0);
    let track_h = 4.0f32.min(rect.h * 0.3).max(2.0);
    let track_x = rect.x + thumb_r;
    let track_w = (rect.w - thumb_r * 2.0).max(1.0);
    let cy = rect.y + rect.h * 0.5;
    let track = Rect::new(track_x, cy - track_h * 0.5, track_w, track_h);
    if let Some(path) = rounded_rect_path(track, Radii::uniform(track_h * 0.5, track.w, track.h)) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(BUTTON_BG_DISABLED));
        paint.anti_alias = true;
        ctx.target
            .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
    }
    let filled = Rect::new(track_x, cy - track_h * 0.5, track_w * t, track_h);
    if filled.w > 0.5 {
        if let Some(path) = rounded_rect_path(filled, Radii::uniform(track_h * 0.5, filled.w, filled.h)) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(if disabled {
                ACCENT_BLUE_DISABLED
            } else {
                ACCENT_BLUE
            }));
            paint.anti_alias = true;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
    }
    let thumb_x = track_x + track_w * t;
    if let Some(circle) = circle_path(thumb_x, cy, thumb_r) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(if disabled {
            ACCENT_BLUE_DISABLED
        } else {
            ACCENT_BLUE
        }));
        paint.anti_alias = true;
        ctx.target
            .fill_path(&circle, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
    }
}

fn paint_bar_control(ctx: &mut PaintContext<'_>, rect: Rect, fraction: f32, fill_color: Color) {
    let bar_h = rect.h.clamp(4.0, 10.0);
    let by = rect.y + (rect.h - bar_h) * 0.5;
    let bar = Rect::new(rect.x, by, rect.w, bar_h);
    let r = Radii::uniform(bar_h * 0.5, bar.w, bar.h);

    if let Some(path) = rounded_rect_path(bar, r) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(TRACK_BG));
        paint.anti_alias = true;
        ctx.target
            .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());

        let mut stroke_paint = Paint::default();
        stroke_paint.set_color(to_skia_color(TRACK_BORDER));
        stroke_paint.anti_alias = true;
        let stroke = Stroke { width: 0.75, ..Stroke::default() };
        ctx.target
            .stroke_path(&path, &stroke_paint, &stroke, ctx.transform, ctx.mask.as_ref());
    }

    let fw = (bar.w * fraction.clamp(0.0, 1.0)).max(0.0);
    if fw > 0.5 {
        let saved = ctx.save_state();
        ctx.push_clip_rect(bar, r);
        if is_valid_rect(ctx.clip_dev_bounds) {
            let filled = Rect::new(bar.x, bar.y, fw, bar.h);
            if let Some(path) = rounded_rect_path(filled, Radii::ZERO) {
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(fill_color));
                paint.anti_alias = true;
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
            }
        }
        ctx.restore_state(saved);
    }
}

fn paint_progress(ctx: &mut PaintContext<'_>, rect: Rect, nid: NodeId) {
    let max: f32 = ctx
        .doc
        .attr(nid, "max")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(1.0);
    let frac = match ctx.doc.attr(nid, "value").and_then(|s| s.parse::<f32>().ok()) {
        Some(v) if v.is_finite() => (v / max).clamp(0.0, 1.0),
        _ => 0.0,
    };
    paint_bar_control(ctx, rect, frac, ACCENT_BLUE);
}

fn paint_meter(ctx: &mut PaintContext<'_>, rect: Rect, nid: NodeId) {
    let min: f32 = ctx
        .doc
        .attr(nid, "min")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let max: f32 = ctx
        .doc
        .attr(nid, "max")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > min)
        .unwrap_or((min + 1.0).max(1.0));
    let val: f32 = ctx
        .doc
        .attr(nid, "value")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(min)
        .clamp(min, max);
    let low = ctx
        .doc
        .attr(nid, "low")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(min, max));
    let high = ctx
        .doc
        .attr(nid, "high")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(low.unwrap_or(min), max));
    let optimum = ctx
        .doc
        .attr(nid, "optimum")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or((min + max) * 0.5)
        .clamp(min, max);

    let region = |x: f32| -> i32 {
        if let Some(lo) = low {
            if x < lo {
                return 0;
            }
        }
        if let Some(hi) = high {
            if x > hi {
                return 2;
            }
        }
        1
    };
    let diff = (region(val) - region(optimum)).abs();
    let color = match diff {
        0 => METER_GREEN,
        1 => METER_YELLOW,
        _ => METER_RED,
    };
    let frac = if (max - min) > 1e-6 {
        ((val - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    paint_bar_control(ctx, rect, frac, color);
}

fn paint_color_swatch(ctx: &mut PaintContext<'_>, rect: Rect, nid: NodeId) {
    let swatch_color = ctx
        .doc
        .attr(nid, "value")
        .and_then(parse_hex_color)
        .unwrap_or(Color::BLACK);
    let pad = 3.0;
    let inner = Rect::new(
        rect.x + pad,
        rect.y + pad,
        (rect.w - pad * 2.0).max(0.0),
        (rect.h - pad * 2.0).max(0.0),
    );
    if let Some(path) = rounded_rect_path(inner, Radii::ZERO) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(swatch_color));
        paint.anti_alias = false;
        ctx.target
            .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
    }
}

fn parse_hex_color(s: &str) -> Option<Color> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Color { r, g, b, a: 255 })
    } else {
        None
    }
}

fn button_label(doc: &Document, nid: NodeId) -> String {
    if doc.tag(nid) == "button" {
        return doc.text_content(nid);
    }
    if let Some(v) = doc.attr(nid, "value") {
        return v.to_string();
    }
    match doc.attr(nid, "type").unwrap_or("") {
        t if t.eq_ignore_ascii_case("submit") => "Submit".to_string(),
        t if t.eq_ignore_ascii_case("reset") => "Reset".to_string(),
        _ => String::new(),
    }
}

fn selected_option_text(doc: &Document, select_nid: NodeId, current: Option<&str>) -> Option<String> {
    // A user's selection changes the live value, not the markup's default.
    let mut first = None;
    for n in doc.walk(select_nid) {
        if doc.tag(n) != "option" { continue; }
        let label = doc.text_content(n).split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        let display = doc.attr(n, "label").filter(|v| !v.is_empty()).unwrap_or(&label);
        if let Some(value) = current {
            if doc.attr(n, "value").unwrap_or(&label) == value { return Some(display.into()); }
        } else {
            if doc.attr(n, "selected").is_some() { return Some(display.into()); }
            if first.is_none() { first = Some(display.to_string()); }
        }
    }
    first
}

fn paint_control_label(
    ctx: &mut PaintContext<'_>,
    area: Rect,
    label: &str,
    style: &ComputedStyle,
    color: Color,
    center_h: bool,
    center_v: bool,
) {
    if !is_valid_rect(area) || label.is_empty() {
        return;
    }
    let shaped = ctx.glyphs.shape(label, &style.font, style.rtl);
    if shaped.glyphs.is_empty() {
        return;
    }
    let asc = if shaped.ascent > 0.0 {
        shaped.ascent
    } else {
        style.font.size * 0.8
    };
    let desc = if shaped.descent > 0.0 {
        shaped.descent
    } else {
        style.font.size * 0.2
    };
    let origin_x = if center_h {
        area.x + (area.w - shaped.width) * 0.5
    } else {
        area.x
    };
    let baseline_y = if center_v {
        area.y + (area.h + asc - desc) * 0.5
    } else {
        area.y + asc
    };

    let saved = ctx.save_state();
    ctx.push_clip_rect(area, Radii::ZERO);
    if is_valid_rect(ctx.clip_dev_bounds) {
        text::paint_shaped_run(ctx, origin_x, baseline_y, &shaped, style, color);
    }
    ctx.restore_state(saved);
}
