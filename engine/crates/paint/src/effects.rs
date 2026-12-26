//! Visual effects: `clip-path`, `filter`, `mix-blend-mode`, and `outline`.

use crate::context::PaintContext;
use crate::geometry::{
    border_ring_path, border_widths, circle_path, inset_rect, is_axis_aligned, is_valid_rect,
    padding_box, rounded_rect_path, to_skia_color, Radii,
};
use crate::shadow::{gaussian_blur_alpha, MAX_SIGMA_PX};
use anvil_layout::LayoutBox;
use anvil_types::{
    BlendMode, BorderStyle, ClipFillRule, ClipPath, Color, ComputedStyle, FilterOp, GeometryBox,
    Rect, ShapeRadius, Sides,
};
use tiny_skia::{
    BlendMode as SkBlendMode, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap,
    Stroke, StrokeDash,
};

const KAPPA: f32 = 0.552_284_8;

// ---------------------------------------------------------------------------
// mix-blend-mode
// ---------------------------------------------------------------------------

pub(crate) fn to_skia_blend_mode(mode: BlendMode) -> SkBlendMode {
    match mode {
        BlendMode::Normal => SkBlendMode::SourceOver,
        BlendMode::Multiply => SkBlendMode::Multiply,
        BlendMode::Screen => SkBlendMode::Screen,
        BlendMode::Overlay => SkBlendMode::Overlay,
        BlendMode::Darken => SkBlendMode::Darken,
        BlendMode::Lighten => SkBlendMode::Lighten,
        BlendMode::ColorDodge => SkBlendMode::ColorDodge,
        BlendMode::ColorBurn => SkBlendMode::ColorBurn,
        BlendMode::HardLight => SkBlendMode::HardLight,
        BlendMode::SoftLight => SkBlendMode::SoftLight,
        BlendMode::Difference => SkBlendMode::Difference,
        BlendMode::Exclusion => SkBlendMode::Exclusion,
        BlendMode::Hue => SkBlendMode::Hue,
        BlendMode::Saturation => SkBlendMode::Saturation,
        BlendMode::Color => SkBlendMode::Color,
        BlendMode::Luminosity => SkBlendMode::Luminosity,
    }
}

// ---------------------------------------------------------------------------
// clip-path
// ---------------------------------------------------------------------------

fn clip_reference_box(b: &LayoutBox, style: &ComputedStyle, gb: GeometryBox) -> Rect {
    match gb {
        GeometryBox::BorderBox | GeometryBox::FillBox | GeometryBox::StrokeBox | GeometryBox::ViewBox => b.rect,
        GeometryBox::PaddingBox => {
            let pb = padding_box(b.rect, style);
            if is_valid_rect(pb) { pb } else { b.rect }
        }
        GeometryBox::ContentBox => {
            if is_valid_rect(b.content) {
                b.content
            } else {
                let pb = padding_box(b.rect, style);
                if is_valid_rect(pb) { pb } else { b.rect }
            }
        }
        GeometryBox::MarginBox => {
            let mt = style.margin.top.resolve(b.rect.w).unwrap_or(0.0);
            let mr = style.margin.right.resolve(b.rect.w).unwrap_or(0.0);
            let mb = style.margin.bottom.resolve(b.rect.w).unwrap_or(0.0);
            let ml = style.margin.left.resolve(b.rect.w).unwrap_or(0.0);
            Rect::new(
                b.rect.x - ml,
                b.rect.y - mt,
                (b.rect.w + ml + mr).max(0.0),
                (b.rect.h + mt + mb).max(0.0),
            )
        }
    }
}

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    if !cx.is_finite() || !cy.is_finite() || !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    pb.close();
    pb.finish()
}

pub(crate) fn build_clip_path(
    b: &LayoutBox,
    style: &ComputedStyle,
    cp: &ClipPath,
) -> Option<(Path, FillRule, Rect)> {
    match cp {
        ClipPath::BoxOnly(gb) => {
            let r = clip_reference_box(b, style, *gb);
            let outer_r = Radii::resolve(&style.radius, b.rect.w, b.rect.h);
            let radii = match gb {
                GeometryBox::PaddingBox => {
                    let bw = border_widths(style);
                    outer_r.inset(bw.top, bw.right, bw.bottom, bw.left)
                }
                GeometryBox::ContentBox => {
                    let bw = border_widths(style);
                    let il = (r.x - b.rect.x).max(bw.left);
                    let it = (r.y - b.rect.y).max(bw.top);
                    let ir = ((b.rect.x + b.rect.w) - (r.x + r.w)).max(bw.right);
                    let ib = ((b.rect.y + b.rect.h) - (r.y + r.h)).max(bw.bottom);
                    outer_r.inset(it, ir, ib, il)
                }
                _ => outer_r,
            };
            let path = rounded_rect_path(r, radii)?;
            Some((path, FillRule::Winding, r))
        }
        ClipPath::Inset {
            top,
            right,
            bottom,
            left,
            radius,
            box_,
        } => {
            let ref_box = clip_reference_box(b, style, *box_);
            if !is_valid_rect(ref_box) {
                return None;
            }
            let t = top.resolve(ref_box.h).unwrap_or(0.0);
            let r = right.resolve(ref_box.w).unwrap_or(0.0);
            let bot = bottom.resolve(ref_box.h).unwrap_or(0.0);
            let l = left.resolve(ref_box.w).unwrap_or(0.0);
            let w = (ref_box.w - l - r).max(0.0);
            let h = (ref_box.h - t - bot).max(0.0);
            let inset_r = Rect::new(ref_box.x + l, ref_box.y + t, w, h);
            let radii = Radii::resolve(radius, w, h);
            let path = rounded_rect_path(inset_r, radii)?;
            Some((path, FillRule::Winding, inset_r))
        }
        ClipPath::Circle {
            radius,
            center,
            box_,
        } => {
            let ref_box = clip_reference_box(b, style, *box_);
            if !is_valid_rect(ref_box) {
                return None;
            }
            let cx = ref_box.x + center.0.resolve(ref_box.w).unwrap_or(ref_box.w * 0.5);
            let cy = ref_box.y + center.1.resolve(ref_box.h).unwrap_or(ref_box.h * 0.5);
            let dx_l = (cx - ref_box.x).abs();
            let dx_r = (ref_box.x + ref_box.w - cx).abs();
            let dy_t = (cy - ref_box.y).abs();
            let dy_b = (ref_box.y + ref_box.h - cy).abs();
            let r = match *radius {
                ShapeRadius::ClosestSide => dx_l.min(dx_r).min(dy_t.min(dy_b)),
                ShapeRadius::FarthestSide => dx_l.max(dx_r).max(dy_t.max(dy_b)),
                ShapeRadius::Length(l) => {
                    // CSS Shapes 1: percentage radius of circle() resolves against sqrt(w^2 + h^2) / sqrt(2).
                    let norm_diag = ref_box.w.hypot(ref_box.h) / std::f32::consts::SQRT_2;
                    l.resolve(norm_diag).unwrap_or(0.0).max(0.0)
                }
            };
            let path = circle_path(cx, cy, r)?;
            let bounds = Rect::new(cx - r, cy - r, r * 2.0, r * 2.0);
            Some((path, FillRule::Winding, bounds))
        }
        ClipPath::Ellipse {
            rx,
            ry,
            center,
            box_,
        } => {
            let ref_box = clip_reference_box(b, style, *box_);
            if !is_valid_rect(ref_box) {
                return None;
            }
            let cx = ref_box.x + center.0.resolve(ref_box.w).unwrap_or(ref_box.w * 0.5);
            let cy = ref_box.y + center.1.resolve(ref_box.h).unwrap_or(ref_box.h * 0.5);
            let dx_l = (cx - ref_box.x).abs();
            let dx_r = (ref_box.x + ref_box.w - cx).abs();
            let dy_t = (cy - ref_box.y).abs();
            let dy_b = (ref_box.y + ref_box.h - cy).abs();
            let rx_px = match *rx {
                ShapeRadius::ClosestSide => dx_l.min(dx_r),
                ShapeRadius::FarthestSide => dx_l.max(dx_r),
                ShapeRadius::Length(l) => l.resolve(ref_box.w).unwrap_or(0.0).max(0.0),
            };
            let ry_px = match *ry {
                ShapeRadius::ClosestSide => dy_t.min(dy_b),
                ShapeRadius::FarthestSide => dy_t.max(dy_b),
                ShapeRadius::Length(l) => l.resolve(ref_box.h).unwrap_or(0.0).max(0.0),
            };
            let path = ellipse_path(cx, cy, rx_px, ry_px)?;
            let bounds = Rect::new(cx - rx_px, cy - ry_px, rx_px * 2.0, ry_px * 2.0);
            Some((path, FillRule::Winding, bounds))
        }
        ClipPath::Polygon {
            fill_rule,
            points,
            box_,
        } => {
            if points.len() < 3 {
                return None;
            }
            let ref_box = clip_reference_box(b, style, *box_);
            if !is_valid_rect(ref_box) {
                return None;
            }
            let mut pb = PathBuilder::new();
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for (idx, (lx, ly)) in points.iter().enumerate() {
                let x = ref_box.x + lx.resolve(ref_box.w).unwrap_or(0.0);
                let y = ref_box.y + ly.resolve(ref_box.h).unwrap_or(0.0);
                if !x.is_finite() || !y.is_finite() {
                    return None;
                }
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                if idx == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
            pb.close();
            let path = pb.finish()?;
            let rule = match fill_rule {
                ClipFillRule::NonZero => FillRule::Winding,
                ClipFillRule::EvenOdd => FillRule::EvenOdd,
            };
            let bounds = Rect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0));
            Some((path, rule, bounds))
        }
    }
}

// ---------------------------------------------------------------------------
// filter
// ---------------------------------------------------------------------------

/// CSS-pixel bounds expansion `(left, top, right, bottom)` required by blur / drop-shadow filters.
pub(crate) fn filter_bounds_expansion(ops: &[FilterOp]) -> (f32, f32, f32, f32) {
    let (mut l, mut t, mut r, mut b) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for op in ops {
        match *op {
            FilterOp::Blur(radius) if radius.is_finite() && radius > 0.0 => {
                let pad = (radius * 3.0).min(MAX_SIGMA_PX * 3.0);
                l += pad;
                t += pad;
                r += pad;
                b += pad;
            }
            FilterOp::DropShadow { dx, dy, blur, color } if color.a > 0 => {
                if dx.is_finite() && dy.is_finite() && blur.is_finite() {
                    let pad = (blur.max(0.0) * 3.0).min(MAX_SIGMA_PX * 3.0);
                    l = l.max((pad - dx).max(0.0));
                    r = r.max((pad + dx).max(0.0));
                    t = t.max((pad - dy).max(0.0));
                    b = b.max((pad + dy).max(0.0));
                }
            }
            _ => {}
        }
    }
    (l, t, r, b)
}

pub(crate) fn expand_rect_by_filter(rect: Rect, ops: &[FilterOp]) -> Rect {
    if ops.is_empty() {
        return rect;
    }
    let (l, t, r, b) = filter_bounds_expansion(ops);
    if l == 0.0 && t == 0.0 && r == 0.0 && b == 0.0 {
        return rect;
    }
    Rect::new(rect.x - l, rect.y - t, rect.w + l + r, rect.h + t + b)
}

/// Applies CSS Filter Effects Level 1 operations in order onto a premultiplied RGBA `Pixmap`.
pub(crate) fn apply_filters(pixmap: &mut Pixmap, ops: &[FilterOp], eff_scale: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w == 0 || h == 0 || ops.is_empty() {
        return;
    }
    for op in ops {
        match *op {
            FilterOp::Blur(radius) => {
                let sigma = (radius.max(0.0) * eff_scale).min(MAX_SIGMA_PX);
                if sigma > 0.25 {
                    blur_premultiplied_rgba(pixmap.data_mut(), w, h, sigma);
                }
            }
            FilterOp::DropShadow {
                dx,
                dy,
                blur,
                color,
            } => {
                if color.a > 0 && dx.is_finite() && dy.is_finite() && blur.is_finite() {
                    apply_drop_shadow(
                        pixmap.data_mut(),
                        w,
                        h,
                        (dx * eff_scale).round() as i32,
                        (dy * eff_scale).round() as i32,
                        (blur.max(0.0) * eff_scale).min(MAX_SIGMA_PX),
                        color,
                    );
                }
            }
            FilterOp::Grayscale(amount) => {
                let a = 1.0 - amount.clamp(0.0, 1.0);
                let m = [
                    0.2126 + 0.7874 * a, 0.7152 - 0.7152 * a, 0.0722 - 0.0722 * a,
                    0.2126 - 0.2126 * a, 0.7152 + 0.2848 * a, 0.0722 - 0.0722 * a,
                    0.2126 - 0.2126 * a, 0.7152 - 0.7152 * a, 0.0722 + 0.9278 * a,
                ];
                apply_color_matrix(pixmap.data_mut(), m);
            }
            FilterOp::Sepia(amount) => {
                let a = 1.0 - amount.clamp(0.0, 1.0);
                let m = [
                    0.393 + 0.607 * a, 0.769 - 0.769 * a, 0.189 - 0.189 * a,
                    0.349 - 0.349 * a, 0.686 + 0.314 * a, 0.168 - 0.168 * a,
                    0.272 - 0.272 * a, 0.534 - 0.534 * a, 0.131 + 0.869 * a,
                ];
                apply_color_matrix(pixmap.data_mut(), m);
            }
            FilterOp::Saturate(s) => {
                let s = s.max(0.0);
                let m = [
                    0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s,
                    0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s,
                    0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s,
                ];
                apply_color_matrix(pixmap.data_mut(), m);
            }
            FilterOp::HueRotate(deg) => {
                let rad = deg.to_radians();
                let (s, c) = rad.sin_cos();
                let m = [
                    0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928,
                    0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283,
                    0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072,
                ];
                apply_color_matrix(pixmap.data_mut(), m);
            }
            FilterOp::Brightness(b) => {
                let b = b.max(0.0);
                apply_rgb_transfer(pixmap.data_mut(), |r, g, bl| (r * b, g * b, bl * b));
            }
            FilterOp::Contrast(k) => {
                let k = k.max(0.0);
                let off = 0.5 * (1.0 - k);
                apply_rgb_transfer(pixmap.data_mut(), |r, g, bl| (r * k + off, g * k + off, bl * k + off));
            }
            FilterOp::Invert(p) => {
                let p = p.clamp(0.0, 1.0);
                let s = 1.0 - 2.0 * p;
                apply_rgb_transfer(pixmap.data_mut(), |r, g, bl| (p + r * s, p + g * s, p + bl * s));
            }
            FilterOp::Opacity(p) => {
                let p = p.clamp(0.0, 1.0);
                if p < 1.0 {
                    for px in pixmap.data_mut().as_chunks_mut::<4>().0 {
                        px[0] = (px[0] as f32 * p).round().clamp(0.0, 255.0) as u8;
                        px[1] = (px[1] as f32 * p).round().clamp(0.0, 255.0) as u8;
                        px[2] = (px[2] as f32 * p).round().clamp(0.0, 255.0) as u8;
                        px[3] = (px[3] as f32 * p).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
}

fn apply_color_matrix(data: &mut [u8], m: [f32; 9]) {
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            continue;
        }
        let af = a as f32 / 255.0;
        let inv_a = 1.0 / af;
        let r = (px[0] as f32 / 255.0) * inv_a;
        let g = (px[1] as f32 / 255.0) * inv_a;
        let b = (px[2] as f32 / 255.0) * inv_a;

        let nr = (m[0] * r + m[1] * g + m[2] * b).clamp(0.0, 1.0);
        let ng = (m[3] * r + m[4] * g + m[5] * b).clamp(0.0, 1.0);
        let nb = (m[6] * r + m[7] * g + m[8] * b).clamp(0.0, 1.0);

        px[0] = (nr * af * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = (ng * af * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = (nb * af * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

fn apply_rgb_transfer(data: &mut [u8], f: impl Fn(f32, f32, f32) -> (f32, f32, f32)) {
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            continue;
        }
        let af = a as f32 / 255.0;
        let inv_a = 1.0 / af;
        let r = (px[0] as f32 / 255.0) * inv_a;
        let g = (px[1] as f32 / 255.0) * inv_a;
        let b = (px[2] as f32 / 255.0) * inv_a;

        let (nr, ng, nb) = f(r, g, b);
        px[0] = (nr.clamp(0.0, 1.0) * af * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = (ng.clamp(0.0, 1.0) * af * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = (nb.clamp(0.0, 1.0) * af * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

fn blur_premultiplied_rgba(data: &mut [u8], w: usize, h: usize, sigma: f32) {
    let n = w * h;
    let mut plane = vec![0u8; n];
    for ch in 0..4 {
        for (i, dst) in plane.iter_mut().enumerate() {
            *dst = data[i * 4 + ch];
        }
        gaussian_blur_alpha(&mut plane, w, h, sigma);
        for (i, &v) in plane.iter().enumerate() {
            data[i * 4 + ch] = v;
        }
    }
}

fn apply_drop_shadow(
    data: &mut [u8],
    w: usize,
    h: usize,
    dx: i32,
    dy: i32,
    sigma: f32,
    color: Color,
) {
    let n = w * h;
    let mut shadow_alpha = vec![0u8; n];
    for y in 0..h {
        let sy = y as i32 - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        let dst_row = y * w;
        let src_row = sy as usize * w;
        for x in 0..w {
            let sx = x as i32 - dx;
            if sx < 0 || sx >= w as i32 {
                continue;
            }
            shadow_alpha[dst_row + x] = data[(src_row + sx as usize) * 4 + 3];
        }
    }
    if sigma > 0.25 {
        gaussian_blur_alpha(&mut shadow_alpha, w, h, sigma);
    }

    let sr = color.r as u32;
    let sg = color.g as u32;
    let sb = color.b as u32;
    let sa_base = color.a as u32;

    // Composite original source OVER blurred shadow: out = src + shadow * (1 - src_a).
    for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let cov = shadow_alpha[i] as u32;
        if cov == 0 {
            continue;
        }
        let sh_a = (sa_base * cov + 127) / 255;
        if sh_a == 0 {
            continue;
        }
        let src_a = px[3] as u32;
        if src_a == 255 {
            continue;
        }
        let inv_src = 255 - src_a;
        let sh_pr = (sr * sh_a + 127) / 255;
        let sh_pg = (sg * sh_a + 127) / 255;
        let sh_pb = (sb * sh_a + 127) / 255;

        px[0] = (px[0] as u32 + (sh_pr * inv_src + 127) / 255).min(255) as u8;
        px[1] = (px[1] as u32 + (sh_pg * inv_src + 127) / 255).min(255) as u8;
        px[2] = (px[2] as u32 + (sh_pb * inv_src + 127) / 255).min(255) as u8;
        px[3] = (src_a + (sh_a * inv_src + 127) / 255).min(255) as u8;
    }
}

// ---------------------------------------------------------------------------
// outline
// ---------------------------------------------------------------------------

pub(crate) fn outline_bounds(rect: Rect, style: &ComputedStyle) -> Option<Rect> {
    let o = &style.outline;
    if (o.style == BorderStyle::None && !o.auto)
        || !o.width.is_finite()
        || o.width <= 0.0
        || o.color.a == 0
        || !is_valid_rect(rect)
    {
        return None;
    }
    let off = if o.offset.is_finite() { o.offset } else { 0.0 };
    let expand = (off + o.width).max(0.0);
    Some(Rect::new(
        rect.x - expand,
        rect.y - expand,
        rect.w + 2.0 * expand,
        rect.h + 2.0 * expand,
    ))
}

pub(crate) fn paint_outline(ctx: &mut PaintContext<'_>, rect: Rect, style: &ComputedStyle) {
    let o = &style.outline;
    if (o.style == BorderStyle::None && !o.auto)
        || !o.width.is_finite()
        || o.width <= 0.0
        || o.color.a == 0
        || !is_valid_rect(rect)
    {
        return;
    }
    let w = o.width;
    let off = if o.offset.is_finite() { o.offset } else { 0.0 };
    let inner_w = (rect.w + 2.0 * off).max(0.0);
    let inner_h = (rect.h + 2.0 * off).max(0.0);
    let inner = Rect::new(rect.x - off, rect.y - off, inner_w, inner_h);
    let outer_w = (inner_w + 2.0 * w).max(0.0);
    let outer_h = (inner_h + 2.0 * w).max(0.0);
    let outer = Rect::new(inner.x - w, inner.y - w, outer_w, outer_h);
    if !is_valid_rect(outer) {
        return;
    }

    let box_r = Radii::resolve(&style.radius, rect.w, rect.h);
    let inner_r = box_r.spread(off, inner_w, inner_h);
    let outer_r = box_r.spread(off + w, outer_w, outer_h);
    let effective_style = if o.auto { BorderStyle::Solid } else { o.style };

    match effective_style {
        BorderStyle::None | BorderStyle::Hidden => {}
        BorderStyle::Solid | BorderStyle::Outset | BorderStyle::Inset | BorderStyle::Groove | BorderStyle::Ridge => {
            if let Some(ring) = border_ring_path(outer, outer_r, inner, inner_r) {
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(o.color));
                paint.anti_alias = !outer_r.is_zero() || !is_axis_aligned(ctx.transform);
                ctx.target
                    .fill_path(&ring, &paint, FillRule::EvenOdd, ctx.transform, ctx.mask.as_ref());
            }
        }
        BorderStyle::Double => {
            if w < 3.0 {
                if let Some(ring) = border_ring_path(outer, outer_r, inner, inner_r) {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(o.color));
                    paint.anti_alias = !outer_r.is_zero() || !is_axis_aligned(ctx.transform);
                    ctx.target
                        .fill_path(&ring, &paint, FillRule::EvenOdd, ctx.transform, ctx.mask.as_ref());
                }
            } else {
                let s1 = Sides { top: w / 3.0, right: w / 3.0, bottom: w / 3.0, left: w / 3.0 };
                let s2 = Sides { top: w * 2.0 / 3.0, right: w * 2.0 / 3.0, bottom: w * 2.0 / 3.0, left: w * 2.0 / 3.0 };
                let r1_in = inset_rect(outer, s1);
                let r1_in_r = outer_r.inset(s1.top, s1.right, s1.bottom, s1.left);
                let r2_out = inset_rect(outer, s2);
                let r2_out_r = outer_r.inset(s2.top, s2.right, s2.bottom, s2.left);
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(o.color));
                paint.anti_alias = !outer_r.is_zero() || !is_axis_aligned(ctx.transform);
                if let Some(ring1) = border_ring_path(outer, outer_r, r1_in, r1_in_r) {
                    ctx.target
                        .fill_path(&ring1, &paint, FillRule::EvenOdd, ctx.transform, ctx.mask.as_ref());
                }
                if let Some(ring2) = border_ring_path(r2_out, r2_out_r, inner, inner_r) {
                    ctx.target
                        .fill_path(&ring2, &paint, FillRule::EvenOdd, ctx.transform, ctx.mask.as_ref());
                }
            }
        }
        BorderStyle::Dashed | BorderStyle::Dotted => {
            let half = w * 0.5;
            let mid = inset_rect(outer, Sides { top: half, right: half, bottom: half, left: half });
            if !is_valid_rect(mid) {
                return;
            }
            let mid_r = outer_r.inset(half, half, half, half);
            let Some(path) = rounded_rect_path(mid, mid_r) else {
                return;
            };
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(o.color));
            paint.anti_alias = true;
            let stroke = if effective_style == BorderStyle::Dashed {
                Stroke {
                    width: w,
                    line_cap: LineCap::Butt,
                    line_join: LineJoin::Miter,
                    dash: StrokeDash::new(vec![(w * 3.0).max(3.0), (w * 2.0).max(2.0)], 0.0),
                    ..Stroke::default()
                }
            } else {
                Stroke {
                    width: w,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    dash: StrokeDash::new(vec![(w * 0.05).max(0.05), (w * 2.0).max(2.0)], 0.0),
                    ..Stroke::default()
                }
            };
            ctx.target
                .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
        }
    }
}
