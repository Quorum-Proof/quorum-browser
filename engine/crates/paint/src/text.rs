use crate::background;
use crate::context::{PaintContext, MAX_TEMP_BYTES};
use crate::geometry::{intersect_rect, is_axis_aligned, rect_path, to_skia_color, transform_rect_bounds};
use crate::shadow::{blit_tinted_alpha, gaussian_blur_alpha, MAX_SIGMA_PX};
use anvil_layout::BoxKind;
use anvil_text::{GlyphImage, ShapedText};
use anvil_types::{Color, ComputedStyle, Rect, Shadow, TextDecorationStyle, Visibility};
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    Stroke, StrokeDash,
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct TextDecorLine {
    pub color: Color,
    pub style: TextDecorationStyle,
    pub thickness: Option<f32>,
    pub underline_offset: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecorKind {
    Underline,
    Overline,
    LineThrough,
}

pub(crate) fn paint_text_box(
    ctx: &mut PaintContext<'_>,
    box_idx: usize,
    underline: Option<TextDecorLine>,
    overline: Option<TextDecorLine>,
    line_through: Option<TextDecorLine>,
    text_bg_box: Option<usize>,
) {
    let style = ctx.style_of(box_idx).clone();
    if style.visibility != Visibility::Visible {
        return;
    }
    let b = &ctx.layout.boxes[box_idx];
    let rect = b.rect;
    let (shaped, baseline) = match &b.kind {
        BoxKind::Text {
            shaped, baseline, ..
        } => (shaped.clone(), *baseline),
        _ => return,
    };
    ctx.stats.boxes_painted += 1;

    let baseline_y = rect.y + baseline;
    let run_width = if shaped.width > 0.0 {
        shaped.width
    } else {
        rect.w
    };

    // 1. Text shadows in reverse order (behind text and decorations).
    if !style.text_shadows.is_empty() {
        for s in style.text_shadows.iter().rev() {
            paint_one_text_shadow(
                ctx,
                rect,
                &shaped,
                baseline_y,
                run_width,
                &style,
                underline,
                overline,
                line_through,
                s,
            );
        }
    }

    // 2. Underline & overline (behind or aligned with glyphs).
    if let Some(u) = underline {
        paint_decoration_line(ctx, rect.x, run_width, baseline_y, &shaped, &style, u, DecorKind::Underline);
    }
    if let Some(o) = overline {
        paint_decoration_line(ctx, rect.x, run_width, baseline_y, &shaped, &style, o, DecorKind::Overline);
    }

    // 3. `background-clip: text` clipped to this run's glyph alpha mask.
    if let Some(owner_idx) = text_bg_box {
        paint_text_bg_mask(ctx, owner_idx, rect, baseline_y, run_width, &shaped, &style);
    }

    // 4. Glyphs (`-webkit-text-fill-color` overrides `color` when present).
    let fg_color = style.text_fill_color.unwrap_or(style.color);
    paint_shaped_glyphs(ctx, rect.x, baseline_y, &shaped, &style, fg_color);

    // 5. Line-through (above glyphs).
    if let Some(lt) = line_through {
        paint_decoration_line(ctx, rect.x, run_width, baseline_y, &shaped, &style, lt, DecorKind::LineThrough);
    }
}

fn paint_text_bg_mask(
    ctx: &mut PaintContext<'_>,
    owner_idx: usize,
    rect: Rect,
    baseline_y: f32,
    run_width: f32,
    shaped: &ShapedText,
    style: &ComputedStyle,
) {
    if shaped.glyphs.is_empty() {
        return;
    }
    let pad = (style.font.size * 0.5).max(4.0);
    let expanded = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.w.max(run_width) + pad * 2.0,
        rect.h.max(style.font.size * 1.5) + pad * 2.0,
    );
    let dev = transform_rect_bounds(expanded, ctx.transform);
    let Some(vis) = intersect_rect(dev, ctx.clip_dev_bounds) else {
        return;
    };
    let mask_x0 = vis.x.floor().max(0.0) as i32;
    let mask_y0 = vis.y.floor().max(0.0) as i32;
    let mask_x1 = (vis.x + vis.w).ceil().min(ctx.target.width() as f32) as i32;
    let mask_y1 = (vis.y + vis.h).ceil().min(ctx.target.height() as f32) as i32;
    if mask_x1 <= mask_x0 || mask_y1 <= mask_y0 {
        return;
    }
    let mask_w = (mask_x1 - mask_x0) as u32;
    let mask_h = (mask_y1 - mask_y0) as u32;
    let bytes = mask_w as u64 * mask_h as u64 * 4;
    if ctx.temp_bytes_used.saturating_add(bytes) > MAX_TEMP_BYTES {
        return;
    }
    let Some(tmp) = Pixmap::new(mask_w, mask_h) else {
        return;
    };

    ctx.temp_bytes_used += bytes;
    let saved_target = std::mem::replace(&mut ctx.target, tmp);
    let saved_ts = ctx.transform;
    let saved_mask = ctx.mask.take();
    let saved_clip = ctx.clip_dev_bounds;

    ctx.transform = ctx
        .transform
        .post_translate(-(mask_x0 as f32), -(mask_y0 as f32));
    ctx.clip_dev_bounds = Rect::new(0.0, 0.0, mask_w as f32, mask_h as f32);

    paint_shaped_glyphs(ctx, rect.x, baseline_y, shaped, style, Color::WHITE);

    let rendered = std::mem::replace(&mut ctx.target, saved_target);
    ctx.transform = saved_ts;
    ctx.mask = saved_mask;
    ctx.clip_dev_bounds = saved_clip;
    ctx.temp_bytes_used -= bytes;

    let glyph_alpha: Vec<u8> = rendered
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[3])
        .collect();
    if glyph_alpha.iter().all(|&a| a == 0) {
        return;
    }
    background::paint_text_clipped_background(
        ctx,
        owner_idx,
        &glyph_alpha,
        mask_x0,
        mask_y0,
        mask_w,
        mask_h,
    );
}

/// Shared text drawing helper used by form controls and text list markers.
pub(crate) fn paint_shaped_run(
    ctx: &mut PaintContext<'_>,
    origin_x: f32,
    baseline_y: f32,
    shaped: &ShapedText,
    style: &ComputedStyle,
    color: Color,
) {
    if color.a == 0 || shaped.glyphs.is_empty() {
        return;
    }
    paint_shaped_glyphs(ctx, origin_x, baseline_y, shaped, style, color);
}

fn decoration_rect(
    origin_x: f32,
    run_width: f32,
    baseline_y: f32,
    shaped: &ShapedText,
    style: &ComputedStyle,
    decor: TextDecorLine,
    kind: DecorKind,
) -> Option<Rect> {
    if run_width <= 0.0 || !run_width.is_finite() {
        return None;
    }
    let thickness = decor
        .thickness
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or_else(|| (style.font.size / 14.0).clamp(1.0, 12.0))
        .clamp(0.5, 64.0);
    let asc = if shaped.ascent > 0.0 {
        shaped.ascent
    } else {
        style.font.size * 0.8
    };
    let y = match kind {
        DecorKind::Underline => {
            let default_off = (shaped.descent * 0.35).max(thickness * 1.2);
            let extra = decor.underline_offset.filter(|v| v.is_finite()).unwrap_or(0.0);
            baseline_y + default_off + extra
        }
        DecorKind::Overline => baseline_y - asc,
        DecorKind::LineThrough => baseline_y - asc * 0.35 - thickness * 0.5,
    };
    Some(Rect::new(origin_x, y, run_width, thickness))
}

#[allow(clippy::too_many_arguments)]
fn paint_decoration_line(
    ctx: &mut PaintContext<'_>,
    origin_x: f32,
    run_width: f32,
    baseline_y: f32,
    shaped: &ShapedText,
    style: &ComputedStyle,
    decor: TextDecorLine,
    kind: DecorKind,
) {
    if decor.color.a == 0 {
        return;
    }
    let Some(r) = decoration_rect(origin_x, run_width, baseline_y, shaped, style, decor, kind) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_skia_color(decor.color));

    match decor.style {
        TextDecorationStyle::Solid => {
            if let Some(path) = rect_path(r) {
                paint.anti_alias = !is_axis_aligned(ctx.transform);
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
            }
        }
        TextDecorationStyle::Double => {
            let gap = r.h.max(1.0);
            let (y1, y2) = match kind {
                DecorKind::Underline => (r.y, r.y + r.h + gap),
                DecorKind::Overline => (r.y - r.h - gap, r.y),
                DecorKind::LineThrough => (r.y - (r.h + gap) * 0.5, r.y + (r.h + gap) * 0.5),
            };
            paint.anti_alias = !is_axis_aligned(ctx.transform);
            for yy in [y1, y2] {
                if let Some(path) = rect_path(Rect::new(r.x, yy, r.w, r.h)) {
                    ctx.target.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        ctx.transform,
                        ctx.mask.as_ref(),
                    );
                }
            }
        }
        TextDecorationStyle::Dotted | TextDecorationStyle::Dashed => {
            let cy = r.y + r.h * 0.5;
            let mut pb = PathBuilder::new();
            pb.move_to(r.x, cy);
            pb.line_to(r.x + r.w, cy);
            let Some(path) = pb.finish() else {
                return;
            };
            paint.anti_alias = true;
            let stroke = if decor.style == TextDecorationStyle::Dashed {
                Stroke {
                    width: r.h,
                    line_cap: LineCap::Butt,
                    line_join: LineJoin::Miter,
                    dash: StrokeDash::new(vec![(r.h * 3.0).max(3.0), (r.h * 2.0).max(2.0)], 0.0),
                    ..Stroke::default()
                }
            } else {
                Stroke {
                    width: r.h.max(1.2),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    dash: StrokeDash::new(vec![0.05, (r.h * 2.2).max(2.5)], 0.0),
                    ..Stroke::default()
                }
            };
            ctx.target
                .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
        TextDecorationStyle::Wavy => {
            let cy = r.y + r.h * 0.5;
            let amp = (r.h * 1.35).max(1.8);
            let hw = (r.h * 2.4).max(3.0);
            let mut pb = PathBuilder::new();
            pb.move_to(r.x, cy);
            let end_x = r.x + r.w;
            let mut x = r.x;
            let mut up = true;
            let mut segs = 0usize;
            while x < end_x && segs < 2048 {
                let next_x = (x + hw).min(end_x);
                let mid_x = (x + next_x) * 0.5;
                let frac = (next_x - x) / hw;
                let ctrl_y = if up { cy - amp * frac } else { cy + amp * frac };
                pb.quad_to(mid_x, ctrl_y, next_x, cy);
                x = next_x;
                up = !up;
                segs += 1;
            }
            let Some(path) = pb.finish() else {
                return;
            };
            paint.anti_alias = true;
            let stroke = Stroke {
                width: r.h.max(1.0),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            ctx.target
                .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
    }
}

fn paint_shaped_glyphs(
    ctx: &mut PaintContext<'_>,
    origin_x: f32,
    baseline_y: f32,
    shaped: &ShapedText,
    style: &ComputedStyle,
    color: Color,
) {
    if color.a == 0 || shaped.glyphs.is_empty() {
        return;
    }
    let ts = ctx.transform;
    let axis_aligned = is_axis_aligned(ts) && (ts.sx - ts.sy).abs() < 1e-4;

    if axis_aligned {
        let scale = ts.sx;
        let font_px = (style.font.size * scale).clamp(0.5, 1024.0);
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

            let Some(img) = ctx.glyphs.glyph(g.font, g.id, font_px, subpixel_x) else {
                continue;
            };
            blit_glyph_axis_aligned(ctx, &img, px_x + img.left, px_y - img.top, color);
        }
    } else {
        let sx = ts.sx.hypot(ts.ky);
        let sy = ts.kx.hypot(ts.sy);
        let eff_scale = sx.max(sy).clamp(0.1, 64.0);
        let font_px = (style.font.size * eff_scale).clamp(0.5, 1024.0);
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
            let Some(img) = ctx.glyphs.glyph(g.font, g.id, font_px, 0.0) else {
                continue;
            };
            let Some(pm) = glyph_to_pixmap(&img, color) else {
                continue;
            };
            let gx = origin_x + g.x;
            let gy = baseline_y + g.y;
            let g_ts = ts
                .pre_translate(gx, gy)
                .pre_scale(inv_scale, inv_scale)
                .pre_translate(img.left as f32, -(img.top as f32));
            ctx.target
                .draw_pixmap(0, 0, pm.as_ref(), &paint, g_ts, ctx.mask.as_ref());
        }
    }
}

fn glyph_to_pixmap(img: &GlyphImage, color: Color) -> Option<Pixmap> {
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
        let sr = color.r as u32;
        let sg = color.g as u32;
        let sb = color.b as u32;
        let sa = color.a as u32;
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

fn blit_glyph_axis_aligned(
    ctx: &mut PaintContext<'_>,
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
    let expected = if img.color {
        match gw.checked_mul(gh).and_then(|n| n.checked_mul(4)) {
            Some(v) => v,
            None => return,
        }
    } else {
        match gw.checked_mul(gh) {
            Some(v) => v,
            None => return,
        }
    };
    if img.data.len() < expected {
        return;
    }

    let tw = ctx.target.width() as i32;
    let th = ctx.target.height() as i32;
    let clip_x0 = ctx.clip_dev_bounds.x.floor().max(0.0) as i32;
    let clip_y0 = ctx.clip_dev_bounds.y.floor().max(0.0) as i32;
    let clip_x1 = (ctx.clip_dev_bounds.x + ctx.clip_dev_bounds.w)
        .ceil()
        .min(tw as f32) as i32;
    let clip_y1 = (ctx.clip_dev_bounds.y + ctx.clip_dev_bounds.h)
        .ceil()
        .min(th as f32) as i32;

    let x0 = dst_x.max(clip_x0);
    let y0 = dst_y.max(clip_y0);
    let x1 = (dst_x + img.width as i32).min(clip_x1);
    let y1 = (dst_y + img.height as i32).min(clip_y1);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let dst_w = tw as usize;
    let dst = ctx.target.data_mut();
    let mask_data = ctx.mask.as_ref().map(|m| m.data());

    if img.color {
        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            let dst_row = py as usize * dst_w;
            let src_row = sy * gw;
            for px in x0..x1 {
                let sx = (px - dst_x) as usize;
                let soff = (src_row + sx) * 4;
                let mut sa = img.data[soff + 3] as u32;
                if sa == 0 {
                    continue;
                }
                let pix_idx = dst_row + px as usize;
                if let Some(md) = mask_data {
                    let mc = md[pix_idx] as u32;
                    if mc == 0 {
                        continue;
                    }
                    if mc < 255 {
                        sa = (sa * mc + 127) / 255;
                    }
                }
                if sa == 0 {
                    continue;
                }
                let pr = (img.data[soff] as u32 * sa + 127) / 255;
                let pg = (img.data[soff + 1] as u32 * sa + 127) / 255;
                let pb = (img.data[soff + 2] as u32 * sa + 127) / 255;
                blend_premul_pixel(dst, pix_idx * 4, pr, pg, pb, sa);
            }
        }
    } else {
        let sr = color.r as u32;
        let sg = color.g as u32;
        let sb = color.b as u32;
        let base_a = color.a as u32;
        for py in y0..y1 {
            let sy = (py - dst_y) as usize;
            let dst_row = py as usize * dst_w;
            let src_row = sy * gw;
            for px in x0..x1 {
                let sx = (px - dst_x) as usize;
                let mut cov = img.data[src_row + sx] as u32;
                if cov == 0 {
                    continue;
                }
                let pix_idx = dst_row + px as usize;
                if let Some(md) = mask_data {
                    let mc = md[pix_idx] as u32;
                    if mc == 0 {
                        continue;
                    }
                    if mc < 255 {
                        cov = (cov * mc + 127) / 255;
                    }
                }
                let sa = (base_a * cov + 127) / 255;
                if sa == 0 {
                    continue;
                }
                let pr = (sr * sa + 127) / 255;
                let pg = (sg * sa + 127) / 255;
                let pb = (sb * sa + 127) / 255;
                blend_premul_pixel(dst, pix_idx * 4, pr, pg, pb, sa);
            }
        }
    }
}

#[inline]
fn blend_premul_pixel(dst: &mut [u8], off: usize, pr: u32, pg: u32, pb: u32, sa: u32) {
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

#[allow(clippy::too_many_arguments)]
fn paint_one_text_shadow(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    shaped: &ShapedText,
    baseline_y: f32,
    run_width: f32,
    style: &ComputedStyle,
    underline: Option<TextDecorLine>,
    overline: Option<TextDecorLine>,
    line_through: Option<TextDecorLine>,
    s: &Shadow,
) {
    if s.color.a == 0 || !s.dx.is_finite() || !s.dy.is_finite() || !s.blur.is_finite() {
        return;
    }
    let sx = ctx.transform.sx.hypot(ctx.transform.ky);
    let sy = ctx.transform.kx.hypot(ctx.transform.sy);
    let eff_scale = sx.max(sy).max(0.01);
    let sigma_px = (s.blur.max(0.0) * 0.5 * eff_scale).min(MAX_SIGMA_PX);

    let recolor = |d: TextDecorLine, c: Color| TextDecorLine { color: c, ..d };

    // Unblurred text shadow: direct shifted glyph + decoration draw.
    if sigma_px <= 0.25 {
        let ox = rect.x + s.dx;
        let by = baseline_y + s.dy;
        if let Some(u) = underline {
            paint_decoration_line(ctx, ox, run_width, by, shaped, style, recolor(u, s.color), DecorKind::Underline);
        }
        if let Some(o) = overline {
            paint_decoration_line(ctx, ox, run_width, by, shaped, style, recolor(o, s.color), DecorKind::Overline);
        }
        paint_shaped_glyphs(ctx, ox, by, shaped, style, s.color);
        if let Some(lt) = line_through {
            paint_decoration_line(ctx, ox, run_width, by, shaped, style, recolor(lt, s.color), DecorKind::LineThrough);
        }
        return;
    }

    // Blurred text shadow: rasterise shifted text + decorations into tight alpha buffer, blur, tint-blit.
    let blur_pad = (sigma_px * 3.0).ceil() as i32;
    let shifted_rect = Rect::new(
        rect.x + s.dx - style.font.size,
        rect.y + s.dy - style.font.size,
        rect.w.max(run_width) + style.font.size * 2.0,
        rect.h.max(style.font.size * 1.5) + style.font.size * 2.0,
    );
    let dev = transform_rect_bounds(shifted_rect, ctx.transform);
    let expanded = Rect::new(
        dev.x - blur_pad as f32,
        dev.y - blur_pad as f32,
        dev.w + (blur_pad * 2) as f32,
        dev.h + (blur_pad * 2) as f32,
    );
    let Some(vis) = intersect_rect(expanded, ctx.clip_dev_bounds) else {
        return;
    };
    let vis_x0 = vis.x.floor() as i32;
    let vis_y0 = vis.y.floor() as i32;
    let vis_x1 = (vis.x + vis.w).ceil() as i32;
    let vis_y1 = (vis.y + vis.h).ceil() as i32;
    let buf_x0 = vis_x0 - blur_pad;
    let buf_y0 = vis_y0 - blur_pad;
    let buf_w = (vis_x1 - vis_x0 + blur_pad * 2).max(0) as u32;
    let buf_h = (vis_y1 - vis_y0 + blur_pad * 2).max(0) as u32;
    if buf_w == 0 || buf_h == 0 {
        return;
    }
    let bytes = buf_w as u64 * buf_h as u64 * 5;
    if ctx.temp_bytes_used.saturating_add(bytes) > MAX_TEMP_BYTES {
        return;
    }
    let Some(tmp_pixmap) = Pixmap::new(buf_w, buf_h) else {
        return;
    };

    ctx.temp_bytes_used += bytes;
    let saved_target = std::mem::replace(&mut ctx.target, tmp_pixmap);
    let saved_ts = ctx.transform;
    let saved_mask = ctx.mask.take();
    let saved_clip = ctx.clip_dev_bounds;

    ctx.transform = ctx
        .transform
        .post_translate(-(buf_x0 as f32), -(buf_y0 as f32));
    ctx.clip_dev_bounds = Rect::new(0.0, 0.0, buf_w as f32, buf_h as f32);

    let ox = rect.x + s.dx;
    let by = baseline_y + s.dy;
    if let Some(u) = underline {
        paint_decoration_line(ctx, ox, run_width, by, shaped, style, recolor(u, Color::WHITE), DecorKind::Underline);
    }
    if let Some(o) = overline {
        paint_decoration_line(ctx, ox, run_width, by, shaped, style, recolor(o, Color::WHITE), DecorKind::Overline);
    }
    paint_shaped_glyphs(ctx, ox, by, shaped, style, Color::WHITE);
    if let Some(lt) = line_through {
        paint_decoration_line(ctx, ox, run_width, by, shaped, style, recolor(lt, Color::WHITE), DecorKind::LineThrough);
    }

    let rendered = std::mem::replace(&mut ctx.target, saved_target);
    ctx.transform = saved_ts;
    ctx.mask = saved_mask;
    ctx.clip_dev_bounds = saved_clip;
    ctx.temp_bytes_used -= bytes;

    let mut alpha: Vec<u8> = rendered
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[3])
        .collect();
    gaussian_blur_alpha(&mut alpha, buf_w as usize, buf_h as usize, sigma_px);
    blit_tinted_alpha(
        ctx,
        &alpha,
        buf_w as usize,
        buf_h as usize,
        buf_x0,
        buf_y0,
        vis_x0,
        vis_y0,
        vis_x1,
        vis_y1,
        s.color,
    );
}
