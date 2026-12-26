use crate::context::PaintContext;
use crate::geometry::{circle_path, is_valid_rect, rect_path, to_skia_color};
use crate::text;
use anvil_layout::BoxKind;
use anvil_types::{Color, ComputedStyle, Rect, Visibility};
use tiny_skia::{FillRule, Paint, PathBuilder, Stroke};

pub(crate) fn paint_marker(ctx: &mut PaintContext<'_>, box_idx: usize, fallback_bullet: bool) {
    let style = ctx.style_of(box_idx).clone();
    if style.visibility != Visibility::Visible || style.color.a == 0 {
        return;
    }
    let b = &ctx.layout.boxes[box_idx];
    let rect = b.rect;

    if fallback_bullet {
        if !is_valid_rect(rect) {
            return;
        }
        let bullet_size = (style.font.size * 0.34).clamp(3.0, 12.0);
        let cx = rect.x - style.font.size * 0.65;
        let cy = rect.y + style.font.size * 0.58;
        ctx.stats.boxes_painted += 1;
        paint_symbol_bullet(ctx, &style.list_style, cx, cy, bullet_size, style.color, &style);
        return;
    }

    let marker_text = match &b.kind {
        BoxKind::Marker { text } => text.clone(),
        _ => return,
    };
    if !is_valid_rect(rect) {
        return;
    }
    if style.list_style == "none" && marker_text.is_empty() {
        return;
    }
    ctx.stats.boxes_painted += 1;

    let bullet_size = (style.font.size * 0.34).clamp(3.0, 12.0);
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;

    match marker_text.trim() {
        "•" => paint_symbol_bullet(ctx, "disc", cx, cy, bullet_size, style.color, &style),
        "◦" => paint_symbol_bullet(ctx, "circle", cx, cy, bullet_size, style.color, &style),
        "▪" | "■" => {
            paint_symbol_bullet(ctx, "square", cx, cy, bullet_size, style.color, &style)
        }
        "▸" => paint_disclosure(ctx, cx, cy, bullet_size * 1.4, false, style.color),
        "▾" => paint_disclosure(ctx, cx, cy, bullet_size * 1.4, true, style.color),
        "" => paint_symbol_bullet(ctx, &style.list_style, cx, cy, bullet_size, style.color, &style),
        other => {
            let shaped = ctx.glyphs.shape(other, &style.font, style.rtl);
            if !shaped.glyphs.is_empty() {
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
                let baseline_y = rect.y + (rect.h + asc - desc) * 0.5;
                text::paint_shaped_run(ctx, rect.x, baseline_y, &shaped, &style, style.color);
            }
        }
    }
}

fn paint_symbol_bullet(
    ctx: &mut PaintContext<'_>,
    list_style: &str,
    cx: f32,
    cy: f32,
    diameter: f32,
    color: Color,
    style: &ComputedStyle,
) {
    let r = diameter * 0.5;
    match list_style {
        "none" => {}
        "circle" => {
            if let Some(path) = circle_path(cx, cy, r) {
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(color));
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: (style.font.size / 14.0).clamp(1.0, 2.5),
                    ..Stroke::default()
                };
                ctx.target
                    .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
            }
        }
        "square" => {
            let sq = Rect::new(cx - r, cy - r, diameter, diameter);
            if let Some(path) = rect_path(sq) {
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(color));
                paint.anti_alias = true;
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
            }
        }
        "disclosure-closed" => paint_disclosure(ctx, cx, cy, diameter * 1.4, false, color),
        "disclosure-open" => paint_disclosure(ctx, cx, cy, diameter * 1.4, true, color),
        _ => {
            // Default disc bullet.
            if let Some(path) = circle_path(cx, cy, r) {
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(color));
                paint.anti_alias = true;
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
            }
        }
    }
}

fn paint_disclosure(ctx: &mut PaintContext<'_>, cx: f32, cy: f32, size: f32, open: bool, color: Color) {
    let half = size * 0.5;
    let mut pb = PathBuilder::new();
    if open {
        pb.move_to(cx - half, cy - half * 0.5);
        pb.line_to(cx + half, cy - half * 0.5);
        pb.line_to(cx, cy + half * 0.65);
    } else {
        pb.move_to(cx - half * 0.5, cy - half);
        pb.line_to(cx + half * 0.65, cy);
        pb.line_to(cx - half * 0.5, cy + half);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(color));
        paint.anti_alias = true;
        ctx.target
            .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
    }
}
