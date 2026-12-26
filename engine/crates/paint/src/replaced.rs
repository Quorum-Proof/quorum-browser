use crate::context::PaintContext;
use crate::geometry::{
    border_widths, is_axis_aligned, is_valid_rect, padding_box, rect_path, to_skia_color, Radii,
};
use crate::{inline_svg, text};
use anvil_types::{Color, ComputedStyle, ObjectFit, Rect, Visibility};
use tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pattern, SpreadMode, Stroke,
    Transform as SkTransform,
};

pub(crate) fn paint_replaced(ctx: &mut PaintContext<'_>, box_idx: usize) {
    let style = ctx.style_of(box_idx).clone();
    if style.visibility != Visibility::Visible {
        return;
    }
    let b = &ctx.layout.boxes[box_idx];
    let Some(nid) = b.node else {
        return;
    };

    if inline_svg::is_inline_svg(ctx.doc, nid) {
        inline_svg::paint_inline_svg(ctx, box_idx);
        return;
    }

    let dest = if is_valid_rect(b.content) {
        b.content
    } else {
        padding_box(b.rect, &style)
    };
    if !is_valid_rect(dest) {
        return;
    }

    let is_canvas = ctx
        .doc
        .element(nid)
        .is_some_and(|e| e.ns == "html" && e.tag == "canvas");

    let pixmap = if is_canvas {
        crate::canvas2d::get_canvas_pixmap(ctx.doc as *const anvil_dom::Document as usize, nid)
    } else {
        let url = ctx
            .node_images
            .get(&nid)
            .map(|s| s.as_str())
            .or_else(|| ctx.doc.attr(nid, "src"))
            .map(|s| s.to_string());
        url.as_deref().and_then(|u| ctx.image_pixmap(u))
    };
    let Some(pixmap) = pixmap else {
        if !is_canvas {
            if let Some(alt) = ctx.doc.attr(nid, "alt") {
                let trimmed = alt.trim();
                if !trimmed.is_empty() {
                    paint_broken_image_fallback(ctx, dest, trimmed, &style);
                }
            }
        }
        return;
    };

    let iw = pixmap.width() as f32;
    let ih = pixmap.height() as f32;
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    ctx.stats.boxes_painted += 1;

    let (dw, dh) = match style.object_fit {
        ObjectFit::Fill => (dest.w, dest.h),
        ObjectFit::Contain => {
            let s = (dest.w / iw).min(dest.h / ih);
            (iw * s, ih * s)
        }
        ObjectFit::Cover => {
            let s = (dest.w / iw).max(dest.h / ih);
            (iw * s, ih * s)
        }
        ObjectFit::None => (iw, ih),
        ObjectFit::ScaleDown => {
            let s = (dest.w / iw).min(dest.h / ih).min(1.0);
            (iw * s, ih * s)
        }
    };
    if dw <= 0.0 || dh <= 0.0 || !dw.is_finite() || !dh.is_finite() {
        return;
    }

    let ox = style
        .object_position
        .0
        .resolve(dest.w - dw)
        .unwrap_or((dest.w - dw) * 0.5);
    let oy = style
        .object_position
        .1
        .resolve(dest.h - dh)
        .unwrap_or((dest.h - dh) * 0.5);
    let dx = dest.x + if ox.is_finite() { ox } else { (dest.w - dw) * 0.5 };
    let dy = dest.y + if oy.is_finite() { oy } else { (dest.h - dh) * 0.5 };

    // Clip replaced content to content box (and inner content radii when border-radius is set).
    let outer_r = Radii::resolve(&style.radius, b.rect.w, b.rect.h);
    let bw = border_widths(&style);
    let inset_left = (dest.x - b.rect.x).max(bw.left);
    let inset_top = (dest.y - b.rect.y).max(bw.top);
    let inset_right = ((b.rect.x + b.rect.w) - (dest.x + dest.w)).max(bw.right);
    let inset_bottom = ((b.rect.y + b.rect.h) - (dest.y + dest.h)).max(bw.bottom);
    let content_r = outer_r.inset(inset_top, inset_right, inset_bottom, inset_left);

    let saved = ctx.save_state();
    ctx.push_clip_rect(dest, content_r);
    if is_valid_rect(ctx.clip_dev_bounds) {
        let draw_rect = Rect::new(dx, dy, dw, dh);
        if let Some(path) = rect_path(draw_rect) {
            let pat_ts = SkTransform::from_scale(dw / iw, dh / ih).post_translate(dx, dy);
            let paint = Paint {
                shader: Pattern::new(
                    (*pixmap).as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.0,
                    pat_ts,
                ),
                anti_alias: !is_axis_aligned(ctx.transform),
                ..Default::default()
            };
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
    }
    ctx.restore_state(saved);
}

fn paint_broken_image_fallback(
    ctx: &mut PaintContext<'_>,
    dest: Rect,
    alt: &str,
    style: &ComputedStyle,
) {
    ctx.stats.boxes_painted += 1;
    let saved = ctx.save_state();
    ctx.push_clip_rect(dest, Radii::ZERO);
    if !is_valid_rect(ctx.clip_dev_bounds) {
        ctx.restore_state(saved);
        return;
    }

    // Small broken-image frame icon on top-left when space allows.
    let icon_size = 14.0f32.min(dest.w).min(dest.h);
    let mut text_x = dest.x;
    if icon_size >= 10.0 && dest.w >= 24.0 {
        let icon_r = Rect::new(dest.x + 1.0, dest.y + 2.0, icon_size - 2.0, icon_size - 2.0);
        if let Some(p) = rect_path(icon_r) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(Color { r: 148, g: 163, b: 184, a: 255 }));
            let stroke = Stroke { width: 1.0, ..Stroke::default() };
            ctx.target
                .stroke_path(&p, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
        let mut pb = PathBuilder::new();
        pb.move_to(icon_r.x + 2.0, icon_r.y + icon_r.h - 2.0);
        pb.line_to(icon_r.x + icon_r.w * 0.4, icon_r.y + icon_r.h * 0.45);
        pb.line_to(icon_r.x + icon_r.w - 2.0, icon_r.y + icon_r.h - 2.0);
        if let Some(mtn) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(Color { r: 100, g: 116, b: 139, a: 255 }));
            let stroke = Stroke { width: 1.0, ..Stroke::default() };
            ctx.target
                .stroke_path(&mtn, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
        text_x += icon_size + 4.0;
    }

    // Simple word-wrapped alt text.
    let line_h = style.line_height.unwrap_or(style.font.size * 1.25).max(style.font.size);
    let mut x = text_x;
    let mut y = dest.y;
    let max_x = dest.x + dest.w;
    let space_w = ctx.glyphs.shape(" ", &style.font, style.rtl).width.max(3.0);
    for (i, word) in alt.split_whitespace().enumerate() {
        let shaped = ctx.glyphs.shape(word, &style.font, style.rtl);
        if i > 0 && x + shaped.width > max_x && x > dest.x {
            x = dest.x;
            y += line_h;
        }
        if y >= dest.y + dest.h {
            break;
        }
        let asc = if shaped.ascent > 0.0 {
            shaped.ascent
        } else {
            style.font.size * 0.8
        };
        text::paint_shaped_run(ctx, x, y + asc, &shaped, style, style.color);
        x += shaped.width + space_w;
    }

    ctx.restore_state(saved);
}
