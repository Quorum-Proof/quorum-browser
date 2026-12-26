use crate::context::PaintContext;
use crate::geometry::{
    border_ring_path, border_widths, inset_rect, is_axis_aligned, is_valid_rect, rounded_rect_path,
    to_skia_color, Radii,
};
use anvil_types::{Border, BorderStyle, Color, ComputedStyle, Rect, Sides};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Stroke, StrokeDash};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

pub(crate) fn paint_borders(ctx: &mut PaintContext<'_>, rect: Rect, style: &ComputedStyle) {
    if !is_valid_rect(rect) {
        return;
    }
    let bw = border_widths(style);
    if bw.top <= 0.0 && bw.right <= 0.0 && bw.bottom <= 0.0 && bw.left <= 0.0 {
        return;
    }

    let outer_r = Radii::resolve(&style.radius, rect.w, rect.h);
    let inner = inset_rect(rect, bw);
    let inner_r = outer_r.inset(bw.top, bw.right, bw.bottom, bw.left);

    let sides = [
        (Side::Top, style.border.top, bw.top),
        (Side::Right, style.border.right, bw.right),
        (Side::Bottom, style.border.bottom, bw.bottom),
        (Side::Left, style.border.left, bw.left),
    ];

    // Fast path 1: all active sides are Solid with the same color -> single EvenOdd ring, zero corner seam.
    let active: Vec<_> = sides.iter().copied().filter(|&(_, _, w)| w > 0.0).collect();
    if active.is_empty() {
        return;
    }
    let first_b = active[0].1;
    let all_same_solid = active
        .iter()
        .all(|&(_, b, _)| b.style == BorderStyle::Solid && b.color == first_b.color);
    if all_same_solid && first_b.color.a > 0 {
        if let Some(ring) = border_ring_path(rect, outer_r, inner, inner_r) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(first_b.color));
            paint.anti_alias = !outer_r.is_zero() || !is_axis_aligned(ctx.transform);
            ctx.target
                .fill_path(&ring, &paint, FillRule::EvenOdd, ctx.transform, ctx.mask.as_ref());
        }
        return;
    }

    // Fast path 2: all 4 sides present, same width/color, uniform Dashed or Dotted -> seamless continuous stroke.
    let all_four_same_stroke = active.len() == 4
        && matches!(first_b.style, BorderStyle::Dashed | BorderStyle::Dotted)
        && active
            .iter()
            .all(|&(_, b, w)| b.style == first_b.style && b.color == first_b.color && (w - bw.top).abs() < 0.01);
    if all_four_same_stroke && first_b.color.a > 0 {
        paint_uniform_stroked_border(ctx, rect, outer_r, bw.top, first_b.style, first_b.color);
        return;
    }

    // General path: mitered per-side rendering supporting any mix of styles, colors, widths, and corner radii.
    let wedges = miter_wedges(rect, bw, outer_r);
    for (idx, (side, border, width)) in sides.into_iter().enumerate() {
        if width <= 0.0 || border.color.a == 0 {
            continue;
        }
        let Some(wedge) = &wedges[idx] else {
            continue;
        };
        let adj_visible = match side {
            Side::Top | Side::Bottom => {
                (bw.left > 0.0 && style.border.left.color.a > 0)
                    || (bw.right > 0.0 && style.border.right.color.a > 0)
            }
            Side::Left | Side::Right => {
                (bw.top > 0.0 && style.border.top.color.a > 0)
                    || (bw.bottom > 0.0 && style.border.bottom.color.a > 0)
            }
        };
        paint_single_side(
            ctx,
            rect,
            outer_r,
            inner,
            inner_r,
            bw,
            side,
            border,
            width,
            wedge,
            adj_visible,
        );
    }
}

fn paint_uniform_stroked_border(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    outer_r: Radii,
    width: f32,
    style: BorderStyle,
    color: Color,
) {
    let half = width * 0.5;
    let mid_rect = inset_rect(
        rect,
        Sides {
            top: half,
            right: half,
            bottom: half,
            left: half,
        },
    );
    if !is_valid_rect(mid_rect) {
        return;
    }
    let mid_r = outer_r.inset(half, half, half, half);
    let Some(path) = rounded_rect_path(mid_rect, mid_r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_skia_color(color));
    paint.anti_alias = true;

    let stroke = make_dashed_or_dotted_stroke(width, style);
    ctx.target
        .stroke_path(&path, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
}

fn make_dashed_or_dotted_stroke(width: f32, style: BorderStyle) -> Stroke {
    match style {
        BorderStyle::Dashed => {
            let dash = (width * 2.0).max(2.0);
            let gap = width.max(2.0);
            Stroke {
                width,
                line_cap: LineCap::Butt,
                line_join: LineJoin::Miter,
                dash: StrokeDash::new(vec![dash, gap], 0.0),
                ..Stroke::default()
            }
        }
        BorderStyle::Dotted => {
            let gap = (width * 2.0).max(2.0);
            let dot_len = (width * 0.05).max(0.05);
            Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                dash: StrokeDash::new(vec![dot_len, gap], 0.0),
                ..Stroke::default()
            }
        }
        _ => Stroke {
            width,
            ..Stroke::default()
        },
    }
}

/// Computes the 4 mitered corner-split polygons `[Top, Right, Bottom, Left]`.
/// Each polygon extends inward along the true `(left/right, top/bottom)` corner miter lines
/// far enough to cover any rounded corner arc belonging to that side.
fn miter_wedges(rect: Rect, bw: Sides<f32>, outer_r: Radii) -> [Option<Path>; 4] {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.w;
    let y1 = rect.y + rect.h;

    // Inner miter apexes handle overlapping thick borders (including 0x0 CSS triangles).
    let (ix0, ix1) = if bw.left + bw.right > rect.w && bw.left + bw.right > 0.0 {
        let split = x0 + rect.w * (bw.left / (bw.left + bw.right));
        (split, split)
    } else {
        (x0 + bw.left, x1 - bw.right)
    };
    let (iy0, iy1) = if bw.top + bw.bottom > rect.h && bw.top + bw.bottom > 0.0 {
        let split = y0 + rect.h * (bw.top / (bw.top + bw.bottom));
        (split, split)
    } else {
        (y0 + bw.top, y1 - bw.bottom)
    };

    // Extend miter endpoints when border-radius exceeds border width so rounded arcs stay intact.
    let tl = extend_corner(x0, y0, ix0, iy0, outer_r.tl.0, outer_r.tl.1);
    let tr = extend_corner(x1, y0, ix1, iy0, -outer_r.tr.0, outer_r.tr.1);
    let br = extend_corner(x1, y1, ix1, iy1, -outer_r.br.0, -outer_r.br.1);
    let bl = extend_corner(x0, y1, ix0, iy1, outer_r.bl.0, -outer_r.bl.1);

    let quad = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| -> Option<Path> {
        let mut pb = PathBuilder::new();
        pb.move_to(a.0, a.1);
        pb.line_to(b.0, b.1);
        pb.line_to(c.0, c.1);
        pb.line_to(d.0, d.1);
        pb.close();
        pb.finish()
    };

    [
        quad((x0, y0), (x1, y0), tr, tl), // Top
        quad((x1, y0), (x1, y1), br, tr), // Right
        quad((x1, y1), (x0, y1), bl, br), // Bottom
        quad((x0, y1), (x0, y0), tl, bl), // Left
    ]
}

fn extend_corner(ox: f32, oy: f32, ix: f32, iy: f32, rx: f32, ry: f32) -> (f32, f32) {
    let dx = ix - ox;
    let dy = iy - oy;
    if dx.abs() < 1e-4 || dy.abs() < 1e-4 {
        return (ix, iy);
    }
    let sx = if rx.abs() > dx.abs() { rx.abs() / dx.abs() } else { 1.0 };
    let sy = if ry.abs() > dy.abs() { ry.abs() / dy.abs() } else { 1.0 };
    let t = sx.max(sy);
    (ox + dx * t, oy + dy * t)
}

#[allow(clippy::too_many_arguments)]
fn paint_single_side(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    outer_r: Radii,
    inner: Rect,
    inner_r: Radii,
    bw: Sides<f32>,
    side: Side,
    border: Border,
    width: f32,
    wedge: &Path,
    adjacent_visible: bool,
) {
    match border.style {
        BorderStyle::None | BorderStyle::Hidden => {}
        BorderStyle::Solid => {
            if outer_r.is_zero() && !adjacent_visible {
                // Standalone sloped edge (e.g. CSS border triangle against transparent sides): smooth AA.
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(border.color));
                paint.anti_alias = true;
                ctx.target
                    .fill_path(wedge, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
            } else {
                fill_clipped_ring(ctx, rect, outer_r, inner, inner_r, wedge, border.color);
            }
        }
        BorderStyle::Double => {
            if width < 3.0 {
                fill_clipped_ring(ctx, rect, outer_r, inner, inner_r, wedge, border.color);
            } else {
                let b1 = Sides {
                    top: bw.top / 3.0,
                    right: bw.right / 3.0,
                    bottom: bw.bottom / 3.0,
                    left: bw.left / 3.0,
                };
                let b2 = Sides {
                    top: bw.top * 2.0 / 3.0,
                    right: bw.right * 2.0 / 3.0,
                    bottom: bw.bottom * 2.0 / 3.0,
                    left: bw.left * 2.0 / 3.0,
                };
                let r1_in = inset_rect(rect, b1);
                let r1_in_r = outer_r.inset(b1.top, b1.right, b1.bottom, b1.left);
                fill_clipped_ring(ctx, rect, outer_r, r1_in, r1_in_r, wedge, border.color);

                let r2_out = inset_rect(rect, b2);
                let r2_out_r = outer_r.inset(b2.top, b2.right, b2.bottom, b2.left);
                fill_clipped_ring(ctx, r2_out, r2_out_r, inner, inner_r, wedge, border.color);
            }
        }
        BorderStyle::Outset => {
            let (light, dark) = bevel_colors(border.color);
            let c = if matches!(side, Side::Top | Side::Left) { light } else { dark };
            fill_clipped_ring(ctx, rect, outer_r, inner, inner_r, wedge, c);
        }
        BorderStyle::Inset => {
            let (light, dark) = bevel_colors(border.color);
            let c = if matches!(side, Side::Top | Side::Left) { dark } else { light };
            fill_clipped_ring(ctx, rect, outer_r, inner, inner_r, wedge, c);
        }
        BorderStyle::Ridge | BorderStyle::Groove => {
            let (light, dark) = bevel_colors(border.color);
            let top_or_left = matches!(side, Side::Top | Side::Left);
            let (outer_c, inner_c) = if border.style == BorderStyle::Ridge {
                if top_or_left { (light, dark) } else { (dark, light) }
            } else if top_or_left {
                (dark, light)
            } else {
                (light, dark)
            };
            let half = Sides {
                top: bw.top * 0.5,
                right: bw.right * 0.5,
                bottom: bw.bottom * 0.5,
                left: bw.left * 0.5,
            };
            let mid = inset_rect(rect, half);
            let mid_r = outer_r.inset(half.top, half.right, half.bottom, half.left);
            fill_clipped_ring(ctx, rect, outer_r, mid, mid_r, wedge, outer_c);
            fill_clipped_ring(ctx, mid, mid_r, inner, inner_r, wedge, inner_c);
        }
        BorderStyle::Dashed | BorderStyle::Dotted => {
            let saved = ctx.save_state();
            ctx.push_clip_path(wedge, rect, false);
            if is_valid_rect(ctx.clip_dev_bounds) {
                let half = Sides {
                    top: bw.top * 0.5,
                    right: bw.right * 0.5,
                    bottom: bw.bottom * 0.5,
                    left: bw.left * 0.5,
                };
                let mid = inset_rect(rect, half);
                let mid_r = outer_r.inset(half.top, half.right, half.bottom, half.left);
                let path = if outer_r.is_zero() {
                    side_centerline_segment(rect, bw, side)
                } else {
                    rounded_rect_path(mid, mid_r)
                };
                if let Some(p) = path {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(border.color));
                    paint.anti_alias = true;
                    let stroke = make_dashed_or_dotted_stroke(width, border.style);
                    ctx.target
                        .stroke_path(&p, &paint, &stroke, ctx.transform, ctx.mask.as_ref());
                }
            }
            ctx.restore_state(saved);
        }
    }
}

fn side_centerline_segment(rect: Rect, bw: Sides<f32>, side: Side) -> Option<Path> {
    let mut pb = PathBuilder::new();
    match side {
        Side::Top => {
            let y = rect.y + bw.top * 0.5;
            pb.move_to(rect.x, y);
            pb.line_to(rect.x + rect.w, y);
        }
        Side::Right => {
            let x = rect.x + rect.w - bw.right * 0.5;
            pb.move_to(x, rect.y);
            pb.line_to(x, rect.y + rect.h);
        }
        Side::Bottom => {
            let y = rect.y + rect.h - bw.bottom * 0.5;
            pb.move_to(rect.x + rect.w, y);
            pb.line_to(rect.x, y);
        }
        Side::Left => {
            let x = rect.x + bw.left * 0.5;
            pb.move_to(x, rect.y + rect.h);
            pb.line_to(x, rect.y);
        }
    }
    pb.finish()
}

fn fill_clipped_ring(
    ctx: &mut PaintContext<'_>,
    outer: Rect,
    outer_r: Radii,
    inner: Rect,
    inner_r: Radii,
    wedge: &Path,
    color: Color,
) {
    let Some(ring) = border_ring_path(outer, outer_r, inner, inner_r) else {
        return;
    };
    let saved = ctx.save_state();
    // Anti-aliasing disabled on the miter clip avoids translucent diagonal seams between touching sides.
    ctx.push_clip_path(wedge, outer, false);
    if is_valid_rect(ctx.clip_dev_bounds) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(color));
        paint.anti_alias = !outer_r.is_zero() || !is_axis_aligned(ctx.transform);
        ctx.target
            .fill_path(&ring, &paint, FillRule::EvenOdd, ctx.transform, ctx.mask.as_ref());
    }
    ctx.restore_state(saved);
}

fn bevel_colors(base: Color) -> (Color, Color) {
    // Matches Blink's Color::Light() / Color::Dark() used for groove/ridge/inset/outset borders.
    const LIGHTNESS_FACTOR: f32 = 1.0 / 3.0;
    let max_c = base.r.max(base.g).max(base.b) as f32 / 255.0;
    let dark = if max_c <= 0.0 {
        base
    } else {
        let v = (max_c - LIGHTNESS_FACTOR).max(0.0);
        let mult = v / max_c;
        Color {
            r: (base.r as f32 * mult).round().clamp(0.0, 255.0) as u8,
            g: (base.g as f32 * mult).round().clamp(0.0, 255.0) as u8,
            b: (base.b as f32 * mult).round().clamp(0.0, 255.0) as u8,
            a: base.a,
        }
    };
    let light = if max_c <= 0.0 {
        Color { r: 84, g: 84, b: 84, a: base.a }
    } else if max_c + LIGHTNESS_FACTOR <= 1.0 {
        let mult = (max_c + LIGHTNESS_FACTOR) / max_c;
        Color {
            r: (base.r as f32 * mult).round().clamp(0.0, 255.0) as u8,
            g: (base.g as f32 * mult).round().clamp(0.0, 255.0) as u8,
            b: (base.b as f32 * mult).round().clamp(0.0, 255.0) as u8,
            a: base.a,
        }
    } else {
        let excess = (max_c + LIGHTNESS_FACTOR) - 1.0;
        let scale = 1.0 / max_c;
        let sr = (base.r as f32 * scale).min(255.0);
        let sg = (base.g as f32 * scale).min(255.0);
        let sb = (base.b as f32 * scale).min(255.0);
        Color {
            r: (sr + (255.0 - sr) * excess).round().clamp(0.0, 255.0) as u8,
            g: (sg + (255.0 - sg) * excess).round().clamp(0.0, 255.0) as u8,
            b: (sb + (255.0 - sb) * excess).round().clamp(0.0, 255.0) as u8,
            a: base.a,
        }
    };
    (light, dark)
}
