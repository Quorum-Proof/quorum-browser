use crate::context::{PaintContext, MAX_TEMP_BYTES};
use crate::geometry::{
    border_widths, intersect_rect, is_valid_rect, padding_box, rounded_rect_path, to_skia_color,
    transform_rect_bounds, union_rect, Radii,
};
use anvil_types::{Color, ComputedStyle, Rect, Shadow};
use tiny_skia::{FillRule, Mask, Paint, Transform as SkTransform};

/// Cap Gaussian sigma in device pixels so hostile `blur: 1e7` never explodes memory or time.
pub(crate) const MAX_SIGMA_PX: f32 = 128.0;

pub(crate) fn outer_shadow_bounds(rect: Rect, shadows: &[Shadow]) -> Option<Rect> {
    if !is_valid_rect(rect) || shadows.is_empty() {
        return None;
    }
    let mut out: Option<Rect> = None;
    for s in shadows {
        if s.inset || s.color.a == 0 {
            continue;
        }
        if !s.dx.is_finite() || !s.dy.is_finite() || !s.blur.is_finite() || !s.spread.is_finite() {
            continue;
        }
        let blur_pad = (s.blur.max(0.0) * 1.5).min(MAX_SIGMA_PX * 3.0);
        let spread = s.spread.clamp(-10_000.0, 10_000.0);
        let sw = (rect.w + 2.0 * spread).max(0.0);
        let sh = (rect.h + 2.0 * spread).max(0.0);
        if sw <= 0.0 || sh <= 0.0 {
            continue;
        }
        let r = Rect::new(
            rect.x + s.dx - spread - blur_pad,
            rect.y + s.dy - spread - blur_pad,
            sw + 2.0 * blur_pad,
            sh + 2.0 * blur_pad,
        );
        out = union_rect(out, Some(r));
    }
    out
}

pub(crate) fn text_shadow_bounds(rect: Rect, shadows: &[Shadow]) -> Option<Rect> {
    if !is_valid_rect(rect) || shadows.is_empty() {
        return None;
    }
    let mut out: Option<Rect> = None;
    for s in shadows {
        if s.color.a == 0 || !s.dx.is_finite() || !s.dy.is_finite() || !s.blur.is_finite() {
            continue;
        }
        let blur_pad = (s.blur.max(0.0) * 1.5).min(MAX_SIGMA_PX * 3.0);
        let r = Rect::new(
            rect.x + s.dx - blur_pad,
            rect.y + s.dy - blur_pad,
            rect.w + 2.0 * blur_pad,
            rect.h + 2.0 * blur_pad,
        );
        out = union_rect(out, Some(r));
    }
    out
}

pub(crate) fn paint_outer_box_shadows(ctx: &mut PaintContext<'_>, rect: Rect, style: &ComputedStyle) {
    if style.shadows.is_empty() || !is_valid_rect(rect) {
        return;
    }
    let outer_r = Radii::resolve(&style.radius, rect.w, rect.h);
    // CSS Paints shadows back-to-front (last shadow in list at bottom, first on top).
    for s in style.shadows.iter().rev() {
        if s.inset || s.color.a == 0 {
            continue;
        }
        if !s.dx.is_finite() || !s.dy.is_finite() || !s.blur.is_finite() || !s.spread.is_finite() {
            continue;
        }
        paint_one_outer_shadow(ctx, rect, outer_r, s);
    }
}

pub(crate) fn paint_inset_box_shadows(ctx: &mut PaintContext<'_>, rect: Rect, style: &ComputedStyle) {
    if style.shadows.is_empty() || !is_valid_rect(rect) {
        return;
    }
    let pad = padding_box(rect, style);
    if !is_valid_rect(pad) {
        return;
    }
    let outer_r = Radii::resolve(&style.radius, rect.w, rect.h);
    let bw = border_widths(style);
    let inner_r = outer_r.inset(bw.top, bw.right, bw.bottom, bw.left);

    for s in style.shadows.iter().rev() {
        if !s.inset || s.color.a == 0 {
            continue;
        }
        if !s.dx.is_finite() || !s.dy.is_finite() || !s.blur.is_finite() || !s.spread.is_finite() {
            continue;
        }
        paint_one_inset_shadow(ctx, pad, inner_r, s);
    }
}

fn effective_scale(ts: SkTransform) -> f32 {
    let sx = ts.sx.hypot(ts.ky);
    let sy = ts.kx.hypot(ts.sy);
    sx.max(sy).max(0.01)
}

fn paint_one_outer_shadow(ctx: &mut PaintContext<'_>, rect: Rect, outer_r: Radii, s: &Shadow) {
    let spread = s.spread.clamp(-10_000.0, 10_000.0);
    let sw = rect.w + 2.0 * spread;
    let sh = rect.h + 2.0 * spread;
    if sw <= 0.0 || sh <= 0.0 {
        return;
    }
    let srect = Rect::new(rect.x + s.dx - spread, rect.y + s.dy - spread, sw, sh);
    let sradii = outer_r.spread(spread, sw, sh);
    let Some(shadow_path) = rounded_rect_path(srect, sradii) else {
        return;
    };
    let Some(box_path) = rounded_rect_path(rect, outer_r) else {
        return;
    };

    let eff_scale = effective_scale(ctx.transform);
    let sigma_px = (s.blur.max(0.0) * 0.5 * eff_scale).min(MAX_SIGMA_PX);
    let blur_pad = if sigma_px > 0.25 {
        (sigma_px * 3.0).ceil() as i32
    } else {
        0
    };

    // Tight visible device bounds for the shadow, intersected with active clip.
    let shadow_dev = transform_rect_bounds(srect, ctx.transform);
    let expanded_shadow = Rect::new(
        shadow_dev.x - blur_pad as f32,
        shadow_dev.y - blur_pad as f32,
        shadow_dev.w + (blur_pad * 2) as f32,
        shadow_dev.h + (blur_pad * 2) as f32,
    );
    let Some(vis) = intersect_rect(expanded_shadow, ctx.clip_dev_bounds) else {
        return;
    };

    // Pad working buffer by `blur_pad` on all sides so strip boundaries blur identically.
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
    let bytes = buf_w as u64 * buf_h as u64 * 2;
    if ctx.temp_bytes_used.saturating_add(bytes) > MAX_TEMP_BYTES {
        return;
    }

    let Some(mut alpha_mask) = Mask::new(buf_w, buf_h) else {
        return;
    };
    let local_ts = ctx
        .transform
        .post_translate(-(buf_x0 as f32), -(buf_y0 as f32));
    alpha_mask.fill_path(&shadow_path, FillRule::Winding, true, local_ts);

    let mut alpha = alpha_mask.take();
    if sigma_px > 0.25 {
        gaussian_blur_alpha(&mut alpha, buf_w as usize, buf_h as usize, sigma_px);
    }

    // Per CSS Backgrounds 3 §7.1, outer shadows are never painted inside the element's border box.
    if let Some(mut cutout) = Mask::new(buf_w, buf_h) {
        cutout.fill_path(&box_path, FillRule::Winding, true, local_ts);
        let cut = cutout.data();
        for (a, &c) in alpha.iter_mut().zip(cut.iter()) {
            if c == 255 {
                *a = 0;
            } else if c > 0 {
                *a = ((*a as u32 * (255 - c as u32) + 127) / 255) as u8;
            }
        }
    }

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

fn paint_one_inset_shadow(ctx: &mut PaintContext<'_>, pad: Rect, inner_r: Radii, s: &Shadow) {
    let spread = s.spread.clamp(-10_000.0, 10_000.0);
    let hw = pad.w - 2.0 * spread;
    let hh = pad.h - 2.0 * spread;

    let Some(pad_path) = rounded_rect_path(pad, inner_r) else {
        return;
    };

    // If spread collapses the hole completely, the whole padding box is filled with the shadow color.
    if hw <= 0.0 || hh <= 0.0 {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(s.color));
        paint.anti_alias = true;
        ctx.target
            .fill_path(&pad_path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        return;
    }

    let hole_rect = Rect::new(pad.x + s.dx + spread, pad.y + s.dy + spread, hw, hh);
    let hole_r = inner_r.spread(-spread, hw, hh);
    let Some(hole_path) = rounded_rect_path(hole_rect, hole_r) else {
        return;
    };

    let eff_scale = effective_scale(ctx.transform);
    let sigma_px = (s.blur.max(0.0) * 0.5 * eff_scale).min(MAX_SIGMA_PX);
    let blur_pad = if sigma_px > 0.25 {
        (sigma_px * 3.0).ceil() as i32
    } else {
        0
    };

    let pad_dev = transform_rect_bounds(pad, ctx.transform);
    let Some(vis) = intersect_rect(pad_dev, ctx.clip_dev_bounds) else {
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
    let bytes = buf_w as u64 * buf_h as u64 * 2;
    if ctx.temp_bytes_used.saturating_add(bytes) > MAX_TEMP_BYTES {
        return;
    }

    let Some(mut hole_mask) = Mask::new(buf_w, buf_h) else {
        return;
    };
    let local_ts = ctx
        .transform
        .post_translate(-(buf_x0 as f32), -(buf_y0 as f32));
    hole_mask.fill_path(&hole_path, FillRule::Winding, true, local_ts);
    hole_mask.invert();

    let mut alpha = hole_mask.take();
    if sigma_px > 0.25 {
        gaussian_blur_alpha(&mut alpha, buf_w as usize, buf_h as usize, sigma_px);
    }

    // Clip inset shadow strictly to the padding-box rounded rect.
    if let Some(mut clip_pad) = Mask::new(buf_w, buf_h) {
        clip_pad.fill_path(&pad_path, FillRule::Winding, true, local_ts);
        let cp = clip_pad.data();
        for (a, &c) in alpha.iter_mut().zip(cp.iter()) {
            *a = ((*a as u32 * c as u32 + 127) / 255) as u8;
        }
    }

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

/// Composites an 8-bit alpha buffer tinted with `color` (source-over premultiplied) onto `ctx.target`,
/// honoring `ctx.mask` and `ctx.clip_dev_bounds`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_tinted_alpha(
    ctx: &mut PaintContext<'_>,
    alpha: &[u8],
    buf_w: usize,
    buf_h: usize,
    buf_x0: i32,
    buf_y0: i32,
    vis_x0: i32,
    vis_y0: i32,
    vis_x1: i32,
    vis_y1: i32,
    color: Color,
) {
    if color.a == 0 || buf_w == 0 || buf_h == 0 {
        return;
    }
    let tw = ctx.target.width() as i32;
    let th = ctx.target.height() as i32;
    let x0 = vis_x0.max(0).max(buf_x0);
    let y0 = vis_y0.max(0).max(buf_y0);
    let x1 = vis_x1.min(tw).min(buf_x0 + buf_w as i32);
    let y1 = vis_y1.min(th).min(buf_y0 + buf_h as i32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let sr = color.r as u32;
    let sg = color.g as u32;
    let sb = color.b as u32;
    let sa = color.a as u32;
    let dst_w = tw as usize;
    let dst = ctx.target.data_mut();
    let mask_data = ctx.mask.as_ref().map(|m| m.data());

    for dy in y0..y1 {
        let sy = (dy - buf_y0) as usize;
        let dst_row = dy as usize * dst_w;
        let src_row = sy * buf_w;
        for dx in x0..x1 {
            let sx = (dx - buf_x0) as usize;
            let mut cov = alpha[src_row + sx] as u32;
            if cov == 0 {
                continue;
            }
            let pix_idx = dst_row + dx as usize;
            if let Some(md) = mask_data {
                let mc = md[pix_idx] as u32;
                if mc == 0 {
                    continue;
                }
                if mc < 255 {
                    cov = (cov * mc + 127) / 255;
                }
            }
            let a = (sa * cov + 127) / 255;
            if a == 0 {
                continue;
            }
            let pr = (sr * a + 127) / 255;
            let pg = (sg * a + 127) / 255;
            let pb = (sb * a + 127) / 255;
            let off = pix_idx * 4;
            if a == 255 {
                dst[off] = pr as u8;
                dst[off + 1] = pg as u8;
                dst[off + 2] = pb as u8;
                dst[off + 3] = 255;
            } else {
                let inv = 255 - a;
                dst[off] = (pr + (dst[off] as u32 * inv + 127) / 255).min(255) as u8;
                dst[off + 1] = (pg + (dst[off + 1] as u32 * inv + 127) / 255).min(255) as u8;
                dst[off + 2] = (pb + (dst[off + 2] as u32 * inv + 127) / 255).min(255) as u8;
                dst[off + 3] = (a + (dst[off + 3] as u32 * inv + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// Fast O(W*H) Gaussian blur approximation via 3 separable box-blur passes (W3C SVG/CSS standard).
pub(crate) fn gaussian_blur_alpha(buf: &mut [u8], w: usize, h: usize, sigma: f32) {
    if w == 0 || h == 0 || sigma <= 0.25 || buf.len() < w * h {
        return;
    }
    let boxes = boxes_for_gauss(sigma);
    let mut tmp = vec![0u8; w * h];
    for radius in boxes {
        if radius == 0 {
            continue;
        }
        box_blur_h(buf, &mut tmp, w, h, radius);
        box_blur_v(&tmp, buf, w, h, radius);
    }
}

fn boxes_for_gauss(sigma: f32) -> [usize; 3] {
    let w_ideal = ((12.0 * sigma * sigma / 3.0) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - (3 * wl * wl) as f32 - (12 * wl) as f32 - 9.0)
        / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, 3.0) as usize;
    let mut radii = [0usize; 3];
    for (i, r) in radii.iter_mut().enumerate() {
        let width = if i < m { wl } else { wu };
        *r = (width - 1) / 2;
    }
    radii
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    let half = div / 2;

    for y in 0..h {
        let row = y * w;
        let first = src[row] as u32;
        let last = src[row + w - 1] as u32;
        let mut acc: u32 = first * r as u32;
        for k in 0..=r {
            acc += src[row + k.min(w - 1)] as u32;
        }
        for x in 0..w {
            if x > 0 {
                let add_v = if x + r < w { src[row + x + r] as u32 } else { last };
                let sub_v = if x > r { src[row + x - r - 1] as u32 } else { first };
                acc = acc + add_v - sub_v;
            }
            dst[row + x] = ((acc + half) / div).min(255) as u8;
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    let half = div / 2;

    for x in 0..w {
        let first = src[x] as u32;
        let last = src[(h - 1) * w + x] as u32;
        let mut acc: u32 = first * r as u32;
        for k in 0..=r {
            acc += src[k.min(h - 1) * w + x] as u32;
        }
        for y in 0..h {
            if y > 0 {
                let add_v = if y + r < h {
                    src[(y + r) * w + x] as u32
                } else {
                    last
                };
                let sub_v = if y > r {
                    src[(y - r - 1) * w + x] as u32
                } else {
                    first
                };
                acc = acc + add_v - sub_v;
            }
            dst[y * w + x] = ((acc + half) / div).min(255) as u8;
        }
    }
}
