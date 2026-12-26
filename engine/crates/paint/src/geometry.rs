use anvil_image::Bitmap;
use anvil_types::{BorderStyle, Color, ComputedStyle, Length, Rect, Sides, Transform};
use tiny_skia::{Path, PathBuilder, Pixmap, Transform as SkTransform};

/// Cubic Bezier control-point factor for a quarter-ellipse: 4/3 * (sqrt(2) - 1).
const KAPPA: f32 = 0.552_284_8;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Radii {
    pub tl: (f32, f32),
    pub tr: (f32, f32),
    pub br: (f32, f32),
    pub bl: (f32, f32),
}

impl Radii {
    pub const ZERO: Self = Self {
        tl: (0.0, 0.0),
        tr: (0.0, 0.0),
        br: (0.0, 0.0),
        bl: (0.0, 0.0),
    };

    pub fn is_zero(&self) -> bool {
        self.tl.0 <= 0.0
            && self.tl.1 <= 0.0
            && self.tr.0 <= 0.0
            && self.tr.1 <= 0.0
            && self.br.0 <= 0.0
            && self.br.1 <= 0.0
            && self.bl.0 <= 0.0
            && self.bl.1 <= 0.0
    }

    /// Resolves CSS border-radius lengths against box `(w, h)` and scales down proportionally
    /// per CSS Backgrounds 3 §5.5 so adjacent corner curves never overlap.
    pub fn resolve(raw: &[Length; 4], w: f32, h: f32) -> Self {
        if w <= 0.0 || h <= 0.0 || !w.is_finite() || !h.is_finite() {
            return Self::ZERO;
        }
        let mut rx = [0.0f32; 4];
        let mut ry = [0.0f32; 4];
        for i in 0..4 {
            let x = raw[i].resolve(w).unwrap_or(0.0);
            let y = raw[i].resolve(h).unwrap_or(0.0);
            rx[i] = if x.is_finite() { x.max(0.0) } else { 0.0 };
            ry[i] = if y.is_finite() { y.max(0.0) } else { 0.0 };
        }
        let mut f = 1.0f32;
        let top = rx[0] + rx[1];
        if top > w && top > 0.0 {
            f = f.min(w / top);
        }
        let bottom = rx[3] + rx[2];
        if bottom > w && bottom > 0.0 {
            f = f.min(w / bottom);
        }
        let left = ry[0] + ry[3];
        if left > h && left > 0.0 {
            f = f.min(h / left);
        }
        let right = ry[1] + ry[2];
        if right > h && right > 0.0 {
            f = f.min(h / right);
        }
        if f < 1.0 {
            for i in 0..4 {
                rx[i] *= f;
                ry[i] *= f;
            }
        }
        Self {
            tl: (rx[0], ry[0]),
            tr: (rx[1], ry[1]),
            br: (rx[2], ry[2]),
            bl: (rx[3], ry[3]),
        }
    }

    pub fn uniform(r: f32, w: f32, h: f32) -> Self {
        let l = Length::Px(r);
        Self::resolve(&[l, l, l, l], w, h)
    }

    pub fn inset(&self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            tl: ((self.tl.0 - left).max(0.0), (self.tl.1 - top).max(0.0)),
            tr: ((self.tr.0 - right).max(0.0), (self.tr.1 - top).max(0.0)),
            br: ((self.br.0 - right).max(0.0), (self.br.1 - bottom).max(0.0)),
            bl: ((self.bl.0 - left).max(0.0), (self.bl.1 - bottom).max(0.0)),
        }
    }

    /// Adjusts corner radii by a box-shadow spread distance per CSS Backgrounds 3 §7.1.1.
    pub fn spread(&self, spread: f32, new_w: f32, new_h: f32) -> Self {
        let adj = |r: f32| -> f32 {
            if spread >= 0.0 {
                if r > 0.0 {
                    r + spread
                } else {
                    0.0
                }
            } else if r <= 0.0 {
                0.0
            } else if r >= -spread {
                r + spread
            } else {
                let ratio = r / (-spread);
                let factor = 1.0 + (ratio - 1.0).powi(3);
                (r + spread * factor).max(0.0)
            }
        };
        let mut out = Self {
            tl: (adj(self.tl.0), adj(self.tl.1)),
            tr: (adj(self.tr.0), adj(self.tr.1)),
            br: (adj(self.br.0), adj(self.br.1)),
            bl: (adj(self.bl.0), adj(self.bl.1)),
        };
        if new_w <= 0.0 || new_h <= 0.0 {
            return Self::ZERO;
        }
        let mut f = 1.0f32;
        let top = out.tl.0 + out.tr.0;
        if top > new_w && top > 0.0 {
            f = f.min(new_w / top);
        }
        let bottom = out.bl.0 + out.br.0;
        if bottom > new_w && bottom > 0.0 {
            f = f.min(new_w / bottom);
        }
        let left = out.tl.1 + out.bl.1;
        if left > new_h && left > 0.0 {
            f = f.min(new_h / left);
        }
        let right = out.tr.1 + out.br.1;
        if right > new_h && right > 0.0 {
            f = f.min(new_h / right);
        }
        if f < 1.0 {
            out.tl = (out.tl.0 * f, out.tl.1 * f);
            out.tr = (out.tr.0 * f, out.tr.1 * f);
            out.br = (out.br.0 * f, out.br.1 * f);
            out.bl = (out.bl.0 * f, out.bl.1 * f);
        }
        out
    }
}

pub(crate) fn effective_border_width(width: f32, style: BorderStyle) -> f32 {
    if matches!(style, BorderStyle::None | BorderStyle::Hidden) || !width.is_finite() || width <= 0.0 {
        0.0
    } else {
        width
    }
}

pub(crate) fn border_widths(style: &ComputedStyle) -> Sides<f32> {
    Sides {
        top: effective_border_width(style.border.top.width, style.border.top.style),
        right: effective_border_width(style.border.right.width, style.border.right.style),
        bottom: effective_border_width(style.border.bottom.width, style.border.bottom.style),
        left: effective_border_width(style.border.left.width, style.border.left.style),
    }
}

pub(crate) fn inset_rect(r: Rect, s: Sides<f32>) -> Rect {
    let x = r.x + s.left;
    let y = r.y + s.top;
    let w = (r.w - s.left - s.right).max(0.0);
    let h = (r.h - s.top - s.bottom).max(0.0);
    Rect::new(x, y, w, h)
}

pub(crate) fn padding_box(rect: Rect, style: &ComputedStyle) -> Rect {
    inset_rect(rect, border_widths(style))
}

pub(crate) fn is_valid_rect(r: Rect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite() && r.w > 0.0 && r.h > 0.0
}

pub(crate) fn rect_path(rect: Rect) -> Option<Path> {
    if !is_valid_rect(rect) {
        return None;
    }
    let sk_rect = tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.w, rect.h)?;
    Some(PathBuilder::from_rect(sk_rect))
}

pub(crate) fn push_rounded_rect(pb: &mut PathBuilder, rect: Rect, radii: Radii) {
    if !is_valid_rect(rect) {
        return;
    }
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.w;
    let y1 = rect.y + rect.h;

    if radii.is_zero() {
        pb.move_to(x0, y0);
        pb.line_to(x1, y0);
        pb.line_to(x1, y1);
        pb.line_to(x0, y1);
        pb.close();
        return;
    }

    let (tlx, tly) = radii.tl;
    let (trx, try_) = radii.tr;
    let (brx, bry) = radii.br;
    let (blx, bly) = radii.bl;

    pb.move_to(x0 + tlx, y0);
    pb.line_to(x1 - trx, y0);
    if trx > 0.0 && try_ > 0.0 {
        pb.cubic_to(
            x1 - trx + trx * KAPPA,
            y0,
            x1,
            y0 + try_ - try_ * KAPPA,
            x1,
            y0 + try_,
        );
    } else {
        pb.line_to(x1, y0);
    }

    pb.line_to(x1, y1 - bry);
    if brx > 0.0 && bry > 0.0 {
        pb.cubic_to(
            x1,
            y1 - bry + bry * KAPPA,
            x1 - brx + brx * KAPPA,
            y1,
            x1 - brx,
            y1,
        );
    } else {
        pb.line_to(x1, y1);
    }

    pb.line_to(x0 + blx, y1);
    if blx > 0.0 && bly > 0.0 {
        pb.cubic_to(
            x0 + blx - blx * KAPPA,
            y1,
            x0,
            y1 - bly + bly * KAPPA,
            x0,
            y1 - bly,
        );
    } else {
        pb.line_to(x0, y1);
    }

    pb.line_to(x0, y0 + tly);
    if tlx > 0.0 && tly > 0.0 {
        pb.cubic_to(
            x0,
            y0 + tly - tly * KAPPA,
            x0 + tlx - tlx * KAPPA,
            y0,
            x0 + tlx,
            y0,
        );
    } else {
        pb.line_to(x0, y0);
    }

    pb.close();
}

pub(crate) fn rounded_rect_path(rect: Rect, radii: Radii) -> Option<Path> {
    if !is_valid_rect(rect) {
        return None;
    }
    if radii.is_zero() {
        return rect_path(rect);
    }
    let mut pb = PathBuilder::new();
    push_rounded_rect(&mut pb, rect, radii);
    pb.finish()
}

/// Outer rounded rect + inner rounded rect in one path; fill with `FillRule::EvenOdd`
/// to produce the border ring with zero diagonal seam.
pub(crate) fn border_ring_path(outer: Rect, outer_r: Radii, inner: Rect, inner_r: Radii) -> Option<Path> {
    if !is_valid_rect(outer) {
        return None;
    }
    let mut pb = PathBuilder::new();
    push_rounded_rect(&mut pb, outer, outer_r);
    if is_valid_rect(inner) {
        push_rounded_rect(&mut pb, inner, inner_r);
    }
    pb.finish()
}

pub(crate) fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    if !cx.is_finite() || !cy.is_finite() || !r.is_finite() || r <= 0.0 {
        return None;
    }
    PathBuilder::from_circle(cx, cy, r)
}

pub(crate) fn transform_rect_bounds(rect: Rect, ts: SkTransform) -> Rect {
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.w, rect.y),
        (rect.x + rect.w, rect.y + rect.h),
        (rect.x, rect.y + rect.h),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (x, y) in corners {
        let tx = ts.sx * x + ts.kx * y + ts.tx;
        let ty = ts.ky * x + ts.sy * y + ts.ty;
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return Rect::default();
    }
    Rect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
}

pub(crate) fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.w > 0.0
        && a.h > 0.0
        && b.w > 0.0
        && b.h > 0.0
        && a.x < b.x + b.w
        && a.x + a.w > b.x
        && a.y < b.y + b.h
        && a.y + a.h > b.y
}

pub(crate) fn intersect_rect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    if x1 > x0 && y1 > y0 {
        Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

pub(crate) fn union_rect(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(a), Some(b)) => {
            if a.w <= 0.0 || a.h <= 0.0 {
                return Some(b);
            }
            if b.w <= 0.0 || b.h <= 0.0 {
                return Some(a);
            }
            let x0 = a.x.min(b.x);
            let y0 = a.y.min(b.y);
            let x1 = (a.x + a.w).max(b.x + b.w);
            let y1 = (a.y + a.h).max(b.y + b.h);
            Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
        }
    }
}

/// Converts a CSS 2D `Transform` + `transform_origin` around `rect` into a `tiny_skia::Transform`.
/// Returns `None` if the matrix is non-finite or singular (CSS spec: element does not render).
pub(crate) fn css_transform(
    tr: &Transform,
    rect: Rect,
    origin: (Length, Length),
) -> Option<SkTransform> {
    if !tr.m.iter().all(|v| v.is_finite())
        || !tr.translate_percent.0.is_finite()
        || !tr.translate_percent.1.is_finite()
    {
        return None;
    }
    let det = tr.m[0] as f64 * tr.m[3] as f64 - tr.m[1] as f64 * tr.m[2] as f64;
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let ox = rect.x + origin.0.resolve(rect.w).unwrap_or(rect.w * 0.5);
    let oy = rect.y + origin.1.resolve(rect.h).unwrap_or(rect.h * 0.5);
    if !ox.is_finite() || !oy.is_finite() {
        return None;
    }
    let tx_pct = rect.w * tr.translate_percent.0 / 100.0;
    let ty_pct = rect.h * tr.translate_percent.1 / 100.0;
    let mat = SkTransform::from_row(
        tr.m[0],
        tr.m[1],
        tr.m[2],
        tr.m[3],
        tr.m[4] + tx_pct,
        tr.m[5] + ty_pct,
    );
    let combined = SkTransform::from_translate(ox, oy)
        .pre_concat(mat)
        .pre_concat(SkTransform::from_translate(-ox, -oy));
    Some(combined)
}

pub(crate) fn is_axis_aligned(ts: SkTransform) -> bool {
    ts.kx.abs() < 1e-5 && ts.ky.abs() < 1e-5 && ts.sx > 0.0 && ts.sy > 0.0
}

pub(crate) fn to_skia_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

/// Converts an unpremultiplied RGBA `Bitmap` into a premultiplied `tiny_skia::Pixmap`.
pub(crate) fn bitmap_to_pixmap(bmp: &Bitmap) -> Option<Pixmap> {
    if bmp.width == 0 || bmp.height == 0 {
        return None;
    }
    let expected = (bmp.width as usize)
        .checked_mul(bmp.height as usize)?
        .checked_mul(4)?;
    if bmp.rgba.len() < expected {
        return None;
    }
    let mut pixmap = Pixmap::new(bmp.width, bmp.height)?;
    let dst = pixmap.data_mut();
    for (s, d) in bmp.rgba[..expected]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 0 {
            d[0] = 0;
            d[1] = 0;
            d[2] = 0;
            d[3] = 0;
        } else if a == 255 {
            d[0] = s[0];
            d[1] = s[1];
            d[2] = s[2];
            d[3] = 255;
        } else {
            let a32 = a as u32;
            d[0] = ((s[0] as u32 * a32 + 127) / 255) as u8;
            d[1] = ((s[1] as u32 * a32 + 127) / 255) as u8;
            d[2] = ((s[2] as u32 * a32 + 127) / 255) as u8;
            d[3] = a;
        }
    }
    Some(pixmap)
}

/// Unpremultiplies `src` premultiplied RGBA pixels into `dst_rgba` starting at byte offset `dst_byte_offset`.
pub(crate) fn unpremultiply_pixmap_into(src: &Pixmap, dst_rgba: &mut [u8], dst_byte_offset: usize) {
    let sdata = src.data();
    let end = dst_byte_offset.saturating_add(sdata.len()).min(dst_rgba.len());
    let dst_slice = &mut dst_rgba[dst_byte_offset..end];
    for (s, d) in sdata
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst_slice.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 0 {
            d[0] = 0;
            d[1] = 0;
            d[2] = 0;
            d[3] = 0;
        } else if a == 255 {
            d[0] = s[0];
            d[1] = s[1];
            d[2] = s[2];
            d[3] = 255;
        } else {
            let a32 = a as u32;
            let half = a32 / 2;
            d[0] = ((s[0] as u32 * 255 + half) / a32).min(255) as u8;
            d[1] = ((s[1] as u32 * 255 + half) / a32).min(255) as u8;
            d[2] = ((s[2] as u32 * 255 + half) / a32).min(255) as u8;
            d[3] = a;
        }
    }
}
