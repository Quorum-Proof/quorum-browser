use crate::context::PaintContext;
use crate::geometry::{
    border_widths, intersect_rect, is_axis_aligned, is_valid_rect, padding_box, rect_path,
    rounded_rect_path, to_skia_color, transform_rect_bounds, Radii,
};
use anvil_dom::Document;
use anvil_layout::LayoutTree;
use anvil_types::{
    BackgroundAttachment, BackgroundBox, BackgroundImage, BackgroundLayer, BgSize, Color,
    ColorStop, ComputedStyle, Display, Length, LinearDirection, NodeId, RadialExtent, RadialSize,
    Rect, StyleMap,
};
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Pattern, Pixmap, Point as SkPoint,
    RadialGradient, SpreadMode, Transform as SkTransform,
};

const MAX_REPEAT_TILES: i32 = 2048;

#[derive(Debug, Clone)]
pub(crate) struct CanvasBackground {
    pub source_node: NodeId,
    pub color: Color,
    pub layers: Vec<BackgroundLayer>,
    pub positioning_area: Option<Rect>,
}

/// Resolves CSS canvas background propagation (CSS Backgrounds 3 §2.11.2):
/// use `<html>`'s background if non-empty, otherwise fall back to its HTML `<body>` child.
pub(crate) fn find_canvas_background(
    doc: &Document,
    styles: &StyleMap,
    layout: &LayoutTree,
) -> Option<CanvasBackground> {
    let html_node = doc
        .children(Document::ROOT)
        .iter()
        .copied()
        .find(|&n| doc.element(n).is_some())
        .or_else(|| doc.find_tag("html"))?;

    let html_style = styles.get(html_node);
    if html_style.is_some_and(|s| s.display == Display::None) {
        return None;
    }

    let root_pos_area = layout.root.and_then(|ridx| {
        let rb = layout.boxes.get(ridx)?;
        if is_valid_rect(rb.rect) {
            Some(rb.rect)
        } else {
            None
        }
    });

    if let Some(hs) = html_style {
        if hs.background_color.a > 0 || !hs.background.is_empty() {
            return Some(CanvasBackground {
                source_node: html_node,
                color: hs.background_color,
                layers: hs.background.clone(),
                positioning_area: root_pos_area,
            });
        }
    }

    // Only propagate from <body> when root is an HTML <html> element.
    let is_html_root = doc
        .element(html_node)
        .is_some_and(|e| e.ns == "html" && e.tag == "html");
    if !is_html_root {
        return None;
    }

    let body_node = doc.children(html_node).iter().copied().find(|&n| {
        doc.element(n)
            .is_some_and(|e| e.ns == "html" && e.tag == "body")
    })?;
    let body_style = styles.get(body_node)?;
    if body_style.display == Display::None {
        return None;
    }
    if body_style.background_color.a > 0 || !body_style.background.is_empty() {
        return Some(CanvasBackground {
            source_node: body_node,
            color: body_style.background_color,
            layers: body_style.background.clone(),
            positioning_area: root_pos_area,
        });
    }
    None
}

pub(crate) fn paint_canvas_background(ctx: &mut PaintContext<'_>, bg: &CanvasBackground) {
    let paint_area = ctx.strip_clip_css;
    if bg.color.a > 0 {
        if let Some(path) = rect_path(paint_area) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(bg.color));
            paint.anti_alias = false;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
    }
    if !bg.layers.is_empty() {
        let pos_area = bg.positioning_area.unwrap_or_else(|| {
            Rect::new(0.0, 0.0, ctx.view.width.max(1.0), ctx.view.height.max(1.0))
        });
        for layer in bg.layers.iter().rev() {
            let layer_pos = if layer.attachment == BackgroundAttachment::Fixed {
                Rect::new(
                    ctx.scroll.x,
                    ctx.scroll.y,
                    ctx.view.width.max(1.0),
                    ctx.view.height.max(1.0),
                )
            } else {
                pos_area
            };
            paint_layer(ctx, paint_area, layer_pos, layer);
        }
    }
}

pub(crate) fn has_text_clipped_background(style: &ComputedStyle) -> bool {
    (style.background_color.a > 0 && style.background_clip == BackgroundBox::Text)
        || style.background.iter().any(|l| l.clip == BackgroundBox::Text)
}

fn background_box_area(
    rect: Rect,
    content: Rect,
    style: &ComputedStyle,
    bg_box: BackgroundBox,
) -> (Rect, Radii) {
    let outer_r = Radii::resolve(&style.radius, rect.w, rect.h);
    let bw = border_widths(style);
    match bg_box {
        BackgroundBox::BorderBox | BackgroundBox::Text => (rect, outer_r),
        BackgroundBox::PaddingBox => {
            let pb = padding_box(rect, style);
            let inner_r = outer_r.inset(bw.top, bw.right, bw.bottom, bw.left);
            if is_valid_rect(pb) {
                (pb, inner_r)
            } else {
                (rect, outer_r)
            }
        }
        BackgroundBox::ContentBox => {
            let cb = if is_valid_rect(content) {
                content
            } else {
                let pb = padding_box(rect, style);
                let pt = style.padding.top.resolve(rect.w).unwrap_or(0.0).max(0.0);
                let pr = style.padding.right.resolve(rect.w).unwrap_or(0.0).max(0.0);
                let pbot = style.padding.bottom.resolve(rect.w).unwrap_or(0.0).max(0.0);
                let pl = style.padding.left.resolve(rect.w).unwrap_or(0.0).max(0.0);
                Rect::new(
                    pb.x + pl,
                    pb.y + pt,
                    (pb.w - pl - pr).max(0.0),
                    (pb.h - pt - pbot).max(0.0),
                )
            };
            let il = (cb.x - rect.x).max(bw.left);
            let it = (cb.y - rect.y).max(bw.top);
            let ir = ((rect.x + rect.w) - (cb.x + cb.w)).max(bw.right);
            let ib = ((rect.y + rect.h) - (cb.y + cb.h)).max(bw.bottom);
            (cb, outer_r.inset(it, ir, ib, il))
        }
    }
}

pub(crate) fn paint_box_background(
    ctx: &mut PaintContext<'_>,
    rect: Rect,
    content: Rect,
    style: &ComputedStyle,
) {
    if !is_valid_rect(rect) {
        return;
    }
    if style.background_color.a == 0 && style.background.is_empty() {
        return;
    }

    if style.background_color.a > 0 && style.background_clip != BackgroundBox::Text {
        let (clip_rect, clip_r) = background_box_area(rect, content, style, style.background_clip);
        if is_valid_rect(clip_rect) {
            let aa = !clip_r.is_zero() || !is_axis_aligned(ctx.transform);
            if let Some(path) = rounded_rect_path(clip_rect, clip_r) {
                let mut paint = Paint::default();
                paint.set_color(to_skia_color(style.background_color));
                paint.anti_alias = aa;
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
            }
        }
    }

    if !style.background.is_empty() {
        for layer in style.background.iter().rev() {
            if layer.clip == BackgroundBox::Text {
                continue;
            }
            let (clip_area, clip_r) = background_box_area(rect, content, style, layer.clip);
            if !is_valid_rect(clip_area) {
                continue;
            }
            let pos_area = if layer.attachment == BackgroundAttachment::Fixed {
                Rect::new(
                    ctx.scroll.x,
                    ctx.scroll.y,
                    ctx.view.width.max(1.0),
                    ctx.view.height.max(1.0),
                )
            } else {
                let (pa, _) = background_box_area(rect, content, style, layer.origin);
                if is_valid_rect(pa) { pa } else { rect }
            };
            let saved = ctx.save_state();
            ctx.push_clip_rect(clip_area, clip_r);
            if is_valid_rect(ctx.clip_dev_bounds) {
                paint_layer(ctx, clip_area, pos_area, layer);
            }
            ctx.restore_state(saved);
        }
    }
}

/// Paints `background-clip: text` color and layers from `owner_box_idx`, masked by `glyph_alpha`
/// covering device-pixel rectangle `(mask_x0, mask_y0, mask_w, mask_h)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_text_clipped_background(
    ctx: &mut PaintContext<'_>,
    owner_box_idx: usize,
    glyph_alpha: &[u8],
    mask_x0: i32,
    mask_y0: i32,
    mask_w: u32,
    mask_h: u32,
) {
    if mask_w == 0 || mask_h == 0 || glyph_alpha.len() < (mask_w as usize * mask_h as usize) {
        return;
    }
    let owner_box = &ctx.layout.boxes[owner_box_idx];
    let owner_rect = owner_box.rect;
    let owner_content = owner_box.content;
    if !is_valid_rect(owner_rect) {
        return;
    }
    let style = ctx.style_of(owner_box_idx).clone();
    if !has_text_clipped_background(&style) {
        return;
    }

    let bytes = mask_w as u64 * mask_h as u64 * 4;
    if ctx.temp_bytes_used.saturating_add(bytes) > crate::context::MAX_TEMP_BYTES {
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

    if style.background_color.a > 0 && style.background_clip == BackgroundBox::Text {
        if let Some(path) = rect_path(owner_rect) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(style.background_color));
            paint.anti_alias = false;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, None);
        }
    }
    for layer in style.background.iter().rev() {
        if layer.clip != BackgroundBox::Text {
            continue;
        }
        let pos_area = if layer.attachment == BackgroundAttachment::Fixed {
            Rect::new(
                ctx.scroll.x,
                ctx.scroll.y,
                ctx.view.width.max(1.0),
                ctx.view.height.max(1.0),
            )
        } else {
            let (pa, _) = background_box_area(owner_rect, owner_content, &style, layer.origin);
            if is_valid_rect(pa) { pa } else { owner_rect }
        };
        paint_layer(ctx, owner_rect, pos_area, layer);
    }

    let bg_pix = std::mem::replace(&mut ctx.target, saved_target);
    ctx.transform = saved_ts;
    ctx.mask = saved_mask;
    ctx.clip_dev_bounds = saved_clip;
    ctx.temp_bytes_used -= bytes;

    // Composite `bg_pix` masked by `glyph_alpha` (and active `ctx.mask`) onto `ctx.target`.
    let tw = ctx.target.width() as i32;
    let th = ctx.target.height() as i32;
    let x0 = mask_x0.max(0);
    let y0 = mask_y0.max(0);
    let x1 = (mask_x0 + mask_w as i32).min(tw);
    let y1 = (mask_y0 + mask_h as i32).min(th);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let src = bg_pix.data();
    let dst = ctx.target.data_mut();
    let active_mask = ctx.mask.as_ref().map(|m| m.data());
    let mw = mask_w as usize;
    let dw = tw as usize;

    for dy in y0..y1 {
        let sy = (dy - mask_y0) as usize;
        let dst_row = dy as usize * dw;
        let src_row = sy * mw;
        for dx in x0..x1 {
            let sx = (dx - mask_x0) as usize;
            let mut cov = glyph_alpha[src_row + sx] as u32;
            if cov == 0 {
                continue;
            }
            let d_idx = dst_row + dx as usize;
            if let Some(md) = active_mask {
                let mc = md[d_idx] as u32;
                if mc == 0 {
                    continue;
                }
                if mc < 255 {
                    cov = (cov * mc + 127) / 255;
                }
            }
            if cov == 0 {
                continue;
            }
            let soff = (src_row + sx) * 4;
            let sa_raw = src[soff + 3] as u32;
            if sa_raw == 0 {
                continue;
            }
            let pr = (src[soff] as u32 * cov + 127) / 255;
            let pg = (src[soff + 1] as u32 * cov + 127) / 255;
            let pb = (src[soff + 2] as u32 * cov + 127) / 255;
            let sa = (sa_raw * cov + 127) / 255;
            let doff = d_idx * 4;
            if sa == 255 {
                dst[doff] = pr as u8;
                dst[doff + 1] = pg as u8;
                dst[doff + 2] = pb as u8;
                dst[doff + 3] = 255;
            } else {
                let inv = 255 - sa;
                dst[doff] = (pr + (dst[doff] as u32 * inv + 127) / 255).min(255) as u8;
                dst[doff + 1] = (pg + (dst[doff + 1] as u32 * inv + 127) / 255).min(255) as u8;
                dst[doff + 2] = (pb + (dst[doff + 2] as u32 * inv + 127) / 255).min(255) as u8;
                dst[doff + 3] = (sa + (dst[doff + 3] as u32 * inv + 127) / 255).min(255) as u8;
            }
        }
    }
}

fn paint_layer(
    ctx: &mut PaintContext<'_>,
    paint_area: Rect,
    pos_area: Rect,
    layer: &BackgroundLayer,
) {
    match &layer.image {
        BackgroundImage::Url(url) => paint_image_layer(ctx, paint_area, pos_area, url, layer),
        BackgroundImage::Linear {
            dir,
            stops,
            repeating,
        } => paint_gradient_layer(
            ctx,
            paint_area,
            pos_area,
            layer,
            GradientKind::Linear {
                dir: *dir,
                stops,
                repeating: *repeating,
            },
        ),
        BackgroundImage::Radial {
            stops,
            circle,
            size,
            center,
            repeating,
        } => paint_gradient_layer(
            ctx,
            paint_area,
            pos_area,
            layer,
            GradientKind::Radial {
                stops,
                circle: *circle,
                size: *size,
                center: *center,
                repeating: *repeating,
            },
        ),
        BackgroundImage::Conic {
            from_angle,
            center,
            stops,
            repeating,
        } => paint_gradient_layer(
            ctx,
            paint_area,
            pos_area,
            layer,
            GradientKind::Conic {
                from_angle: *from_angle,
                center: *center,
                stops,
                repeating: *repeating,
            },
        ),
    }
}

fn resolve_tile_size(
    size: BgSize,
    pos_area: Rect,
    intrinsic: Option<(f32, f32)>,
) -> Option<(f32, f32)> {
    let (pw, ph) = (pos_area.w, pos_area.h);
    if pw <= 0.0 || ph <= 0.0 || !pw.is_finite() || !ph.is_finite() {
        return None;
    }
    let (tw, th) = match size {
        BgSize::Auto => intrinsic.unwrap_or((pw, ph)),
        BgSize::Cover => match intrinsic {
            Some((iw, ih)) if iw > 0.0 && ih > 0.0 => {
                let s = (pw / iw).max(ph / ih);
                (iw * s, ih * s)
            }
            _ => (pw, ph),
        },
        BgSize::Contain => match intrinsic {
            Some((iw, ih)) if iw > 0.0 && ih > 0.0 => {
                let s = (pw / iw).min(ph / ih);
                (iw * s, ih * s)
            }
            _ => (pw, ph),
        },
        BgSize::Fixed(lw, lh) => {
            let rw = lw.resolve(pw);
            let rh = lh.resolve(ph);
            match (rw, rh, intrinsic) {
                (Some(w), Some(h), _) => (w, h),
                (Some(w), None, Some((iw, ih))) if iw > 0.0 => (w, w * (ih / iw)),
                (None, Some(h), Some((iw, ih))) if ih > 0.0 => (h * (iw / ih), h),
                (Some(w), None, None) => (w, ph),
                (None, Some(h), None) => (pw, h),
                (None, None, Some(i)) => i,
                (None, None, None) => (pw, ph),
                _ => (pw, ph),
            }
        }
    };
    if !tw.is_finite() || !th.is_finite() || tw <= 0.0 || th <= 0.0 {
        return None;
    }
    Some((tw, th))
}

fn resolve_tile_origin(pos_area: Rect, layer: &BackgroundLayer, tw: f32, th: f32) -> (f32, f32) {
    let px = layer.pos.0.resolve(pos_area.w - tw).unwrap_or(0.0);
    let py = layer.pos.1.resolve(pos_area.h - th).unwrap_or(0.0);
    let px = if px.is_finite() { px } else { 0.0 };
    let py = if py.is_finite() { py } else { 0.0 };
    (pos_area.x + px, pos_area.y + py)
}

fn tile_range(area_start: f32, area_len: f32, anchor: f32, step: f32, repeat: bool) -> (i32, i32) {
    if !repeat {
        return (0, 0);
    }
    if step < 0.5 || !step.is_finite() {
        return (0, 0);
    }
    let min_i = ((area_start - anchor) / step).floor();
    let max_i = ((area_start + area_len - anchor) / step).ceil() - 1.0;
    let lo = min_i.clamp(-1_000_000.0, 1_000_000.0) as i32;
    let hi = max_i.clamp(-1_000_000.0, 1_000_000.0) as i32;
    if hi < lo {
        return (0, -1);
    }
    if hi - lo > MAX_REPEAT_TILES {
        (lo, lo + MAX_REPEAT_TILES)
    } else {
        (lo, hi)
    }
}

fn paint_image_layer(
    ctx: &mut PaintContext<'_>,
    paint_area: Rect,
    pos_area: Rect,
    url: &str,
    layer: &BackgroundLayer,
) {
    let Some(pixmap) = ctx.image_pixmap(url) else {
        return;
    };
    let iw = pixmap.width() as f32;
    let ih = pixmap.height() as f32;
    let Some((tw, th)) = resolve_tile_size(layer.size, pos_area, Some((iw, ih))) else {
        return;
    };
    let (ax, ay) = resolve_tile_origin(pos_area, layer, tw, th);
    let (repeat_x, repeat_y) = layer.repeat;

    // Fast path for full 2D tiling using tiny-skia Pattern::Repeat.
    if repeat_x && repeat_y && tw >= 1.0 && th >= 1.0 {
        let Some(path) = rect_path(paint_area) else {
            return;
        };
        let pat_ts = SkTransform::from_scale(tw / iw, th / ih).post_translate(ax, ay);
        let paint = Paint {
            shader: Pattern::new(
                (*pixmap).as_ref(),
                SpreadMode::Repeat,
                FilterQuality::Bilinear,
                1.0,
                pat_ts,
            ),
            anti_alias: false,
            ..Default::default()
        };
        ctx.target
            .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        return;
    }

    let (ix0, ix1) = tile_range(paint_area.x, paint_area.w, ax, tw, repeat_x);
    let (iy0, iy1) = tile_range(paint_area.y, paint_area.h, ay, th, repeat_y);
    let sx = tw / iw;
    let sy = th / ih;

    for iy in iy0..=iy1 {
        let ty = ay + iy as f32 * th;
        for ix in ix0..=ix1 {
            let tx = ax + ix as f32 * tw;
            let tile_rect = Rect::new(tx, ty, tw, th);
            if ctx.is_culled(tile_rect) {
                continue;
            }
            let Some(path) = rect_path(tile_rect) else {
                continue;
            };
            let pat_ts = SkTransform::from_scale(sx, sy).post_translate(tx, ty);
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
}

enum GradientKind<'a> {
    Linear {
        dir: LinearDirection,
        stops: &'a [ColorStop],
        repeating: bool,
    },
    Radial {
        stops: &'a [ColorStop],
        circle: bool,
        size: RadialSize,
        center: (Length, Length),
        repeating: bool,
    },
    Conic {
        from_angle: f32,
        center: (Length, Length),
        stops: &'a [ColorStop],
        repeating: bool,
    },
}

fn paint_gradient_layer(
    ctx: &mut PaintContext<'_>,
    paint_area: Rect,
    pos_area: Rect,
    layer: &BackgroundLayer,
    kind: GradientKind<'_>,
) {
    let Some((tw, th)) = resolve_tile_size(layer.size, pos_area, None) else {
        return;
    };
    let (ax, ay) = resolve_tile_origin(pos_area, layer, tw, th);
    let (repeat_x, repeat_y) = layer.repeat;

    let single_full = (ax - paint_area.x).abs() < 0.01
        && (ay - paint_area.y).abs() < 0.01
        && (tw - paint_area.w).abs() < 0.01
        && (th - paint_area.h).abs() < 0.01;
    if single_full {
        draw_single_gradient(ctx, paint_area, Rect::new(ax, ay, tw, th), &kind);
        return;
    }

    let (ix0, ix1) = tile_range(paint_area.x, paint_area.w, ax, tw, repeat_x);
    let (iy0, iy1) = tile_range(paint_area.y, paint_area.h, ay, th, repeat_y);
    for iy in iy0..=iy1 {
        let ty = ay + iy as f32 * th;
        for ix in ix0..=ix1 {
            let tx = ax + ix as f32 * tw;
            let tile_rect = Rect::new(tx, ty, tw, th);
            if ctx.is_culled(tile_rect) {
                continue;
            }
            draw_single_gradient(ctx, tile_rect, tile_rect, &kind);
        }
    }
}

/// Resolves `ColorStop`s along a gradient line of length `axis_len` into normalized `(Color, t)`
/// where `t = 0.0` is 0% and `t = 1.0` is 100% (`axis_len` px). Preserves values < 0 and > 1.
fn resolve_stops_along_axis(stops: &[ColorStop], axis_len: f32) -> Vec<(Color, f32)> {
    let n = stops.len();
    if n == 0 {
        return Vec::new();
    }
    let inv = if axis_len > 1e-5 && axis_len.is_finite() {
        1.0 / axis_len
    } else {
        0.0
    };
    let mut pos: Vec<Option<f32>> = stops
        .iter()
        .map(|s| {
            s.pos.and_then(|l| match l {
                Length::Px(px) if px.is_finite() => Some(px * inv),
                Length::Percent(p) if p.is_finite() => Some(p / 100.0),
                Length::Calc(px, p) if px.is_finite() && p.is_finite() => {
                    Some(px * inv + p / 100.0)
                }
                _ => None,
            })
        })
        .collect();

    if pos[0].is_none() {
        pos[0] = Some(0.0);
    }
    if pos[n - 1].is_none() {
        pos[n - 1] = Some(1.0);
    }

    // CSS Images 3 §3.4.3 step 2: explicit stop positions must be non-decreasing.
    let mut max_so_far = pos[0].unwrap_or(0.0);
    for p in pos.iter_mut().flatten() {
        if *p < max_so_far {
            *p = max_so_far;
        } else {
            max_so_far = *p;
        }
    }

    // Step 3: evenly distribute any remaining `None` stops between neighboring resolved stops.
    let mut i = 0;
    while i < n {
        if let Some(start) = pos[i] {
            let mut j = i + 1;
            while j < n && pos[j].is_none() {
                j += 1;
            }
            if j < n && j > i + 1 {
                let end = pos[j].unwrap();
                let steps = (j - i) as f32;
                for (k, slot) in pos.iter_mut().enumerate().take(j).skip(i + 1) {
                    *slot = Some(start + (end - start) * ((k - i) as f32 / steps));
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }

    stops
        .iter()
        .zip(pos)
        .filter_map(|(s, p)| {
            let t = p?;
            t.is_finite().then_some((s.color, t))
        })
        .collect()
}

fn average_stop_color(stops: &[(Color, f32)]) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    let n = stops.len() as u32;
    let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
    for (c, _) in stops {
        r += c.r as u32;
        g += c.g as u32;
        b += c.b as u32;
        a += c.a as u32;
    }
    Color {
        r: (r / n) as u8,
        g: (g / n) as u8,
        b: (b / n) as u8,
        a: (a / n) as u8,
    }
}

fn draw_single_gradient(
    ctx: &mut PaintContext<'_>,
    fill_rect: Rect,
    grad_box: Rect,
    kind: &GradientKind<'_>,
) {
    let Some(path) = rect_path(fill_rect) else {
        return;
    };
    let mut paint = Paint {
        anti_alias: !is_axis_aligned(ctx.transform),
        ..Default::default()
    };

    match kind {
        GradientKind::Linear {
            dir,
            stops,
            repeating,
        } => {
            if stops.is_empty() {
                return;
            }
            if stops.len() == 1 {
                paint.set_color(to_skia_color(stops[0].color));
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
                return;
            }
            let (dx, dy) = match *dir {
                LinearDirection::Angle(angle) => {
                    let ang = if angle.is_finite() { angle } else { 180.0 };
                    let rad = ang.to_radians();
                    (rad.sin(), -rad.cos())
                }
                LinearDirection::Corner {
                    to_right,
                    to_bottom,
                } => {
                    // CSS Images 3 §3.2.1: perpendicular to the box diagonal connecting adjacent corners.
                    let vx = if to_right { grad_box.h } else { -grad_box.h };
                    let vy = if to_bottom { grad_box.w } else { -grad_box.w };
                    let len = vx.hypot(vy);
                    if len > 1e-5 { (vx / len, vy / len) } else { (0.0, 1.0) }
                }
            };
            let line_len = grad_box.w * dx.abs() + grad_box.h * dy.abs();
            if line_len <= 1e-5 {
                paint.set_color(to_skia_color(stops.last().unwrap().color));
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
                return;
            }
            let norm = resolve_stops_along_axis(stops, line_len);
            if norm.is_empty() {
                return;
            }

            let cx = grad_box.x + grad_box.w * 0.5;
            let cy = grad_box.y + grad_box.h * 0.5;
            let half = line_len * 0.5;
            let sx = cx - dx * half;
            let sy = cy - dy * half;
            let ex = cx + dx * half;
            let ey = cy + dy * half;

            let first = norm[0].1;
            let last = norm.last().unwrap().1;
            let span = last - first;

            let (p0, p1, sk_stops, mode) = if *repeating {
                if span <= 1e-5 {
                    paint.set_color(to_skia_color(average_stop_color(&norm)));
                    ctx.target
                        .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
                    return;
                }
                let p0 = SkPoint::from_xy(sx + (ex - sx) * first, sy + (ey - sy) * first);
                let p1 = SkPoint::from_xy(sx + (ex - sx) * last, sy + (ey - sy) * last);
                let ss = norm
                    .iter()
                    .map(|&(c, p)| GradientStop::new(((p - first) / span).clamp(0.0, 1.0), to_skia_color(c)))
                    .collect();
                (p0, p1, ss, SpreadMode::Repeat)
            } else if (first < 0.0 || last > 1.0) && span > 1e-5 {
                let p0 = SkPoint::from_xy(sx + (ex - sx) * first, sy + (ey - sy) * first);
                let p1 = SkPoint::from_xy(sx + (ex - sx) * last, sy + (ey - sy) * last);
                let ss = norm
                    .iter()
                    .map(|&(c, p)| GradientStop::new(((p - first) / span).clamp(0.0, 1.0), to_skia_color(c)))
                    .collect();
                (p0, p1, ss, SpreadMode::Pad)
            } else {
                let p0 = SkPoint::from_xy(sx, sy);
                let p1 = SkPoint::from_xy(ex, ey);
                let ss = norm
                    .iter()
                    .map(|&(c, p)| GradientStop::new(p.clamp(0.0, 1.0), to_skia_color(c)))
                    .collect();
                (p0, p1, ss, SpreadMode::Pad)
            };

            let Some(shader) = LinearGradient::new(p0, p1, sk_stops, mode, SkTransform::identity()) else {
                return;
            };
            paint.shader = shader;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
        GradientKind::Radial {
            stops,
            circle,
            size,
            center,
            repeating,
        } => {
            if stops.is_empty() {
                return;
            }
            if stops.len() == 1 {
                paint.set_color(to_skia_color(stops[0].color));
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
                return;
            }
            let cx = grad_box.x + center.0.resolve(grad_box.w).unwrap_or(grad_box.w * 0.5);
            let cy = grad_box.y + center.1.resolve(grad_box.h).unwrap_or(grad_box.h * 0.5);
            let (rx, ry) = resolve_radial_radii(grad_box, cx, cy, *circle, *size);
            if rx <= 1e-5 || ry <= 1e-5 || !rx.is_finite() || !ry.is_finite() {
                paint.set_color(to_skia_color(stops.last().unwrap().color));
                ctx.target
                    .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
                return;
            }

            let norm = resolve_stops_along_axis(stops, rx);
            if norm.is_empty() {
                return;
            }

            let first = norm[0].1;
            let last = norm.last().unwrap().1;
            let span = last - first;

            let (r0, r1, sk_stops, mode) = if *repeating {
                if span <= 1e-5 {
                    paint.set_color(to_skia_color(average_stop_color(&norm)));
                    ctx.target
                        .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
                    return;
                }
                let ss = norm
                    .iter()
                    .map(|&(c, p)| GradientStop::new(((p - first) / span).clamp(0.0, 1.0), to_skia_color(c)))
                    .collect();
                (first.max(0.0), last.max(1e-5), ss, SpreadMode::Repeat)
            } else if (first < 0.0 || last > 1.0) && span > 1e-5 {
                let eff_first = first.max(0.0);
                let eff_last = last.max(eff_first + 1e-5);
                let eff_span = eff_last - eff_first;
                let ss = norm
                    .iter()
                    .map(|&(c, p)| GradientStop::new(((p - eff_first) / eff_span).clamp(0.0, 1.0), to_skia_color(c)))
                    .collect();
                (eff_first, eff_last, ss, SpreadMode::Pad)
            } else {
                let ss = norm
                    .iter()
                    .map(|&(c, p)| GradientStop::new(p.clamp(0.0, 1.0), to_skia_color(c)))
                    .collect();
                (0.0, 1.0, ss, SpreadMode::Pad)
            };

            let shader_ts = SkTransform::from_scale(rx, ry).post_translate(cx, cy);
            let origin = SkPoint::from_xy(0.0, 0.0);
            let Some(shader) = RadialGradient::new(origin, r0, origin, r1, sk_stops, mode, shader_ts) else {
                return;
            };
            paint.shader = shader;
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
        GradientKind::Conic {
            from_angle,
            center,
            stops,
            repeating,
        } => {
            draw_conic_gradient(ctx, fill_rect, grad_box, *from_angle, *center, stops, *repeating);
        }
    }
}

fn resolve_radial_radii(
    grad_box: Rect,
    cx: f32,
    cy: f32,
    circle: bool,
    size: RadialSize,
) -> (f32, f32) {
    match size {
        RadialSize::CircleRadius(l) => {
            let r = l.resolve(grad_box.w).unwrap_or(0.0).max(0.0);
            (r, r)
        }
        RadialSize::EllipseRadii(lx, ly) => {
            let rx = lx.resolve(grad_box.w).unwrap_or(0.0).max(0.0);
            let ry = ly.resolve(grad_box.h).unwrap_or(0.0).max(0.0);
            (rx, ry)
        }
        RadialSize::Extent(ext) => {
            let dx_l = (cx - grad_box.x).abs();
            let dx_r = (grad_box.x + grad_box.w - cx).abs();
            let dy_t = (cy - grad_box.y).abs();
            let dy_b = (grad_box.y + grad_box.h - cy).abs();
            let dx_min = dx_l.min(dx_r);
            let dx_max = dx_l.max(dx_r);
            let dy_min = dy_t.min(dy_b);
            let dy_max = dy_t.max(dy_b);

            if circle {
                let r = match ext {
                    RadialExtent::ClosestSide => dx_min.min(dy_min),
                    RadialExtent::FarthestSide => dx_max.max(dy_max),
                    RadialExtent::ClosestCorner => dx_min.hypot(dy_min),
                    RadialExtent::FarthestCorner => dx_max.hypot(dy_max),
                };
                (r, r)
            } else {
                match ext {
                    RadialExtent::ClosestSide => (dx_min, dy_min),
                    RadialExtent::FarthestSide => (dx_max, dy_max),
                    RadialExtent::ClosestCorner => {
                        (dx_min * std::f32::consts::SQRT_2, dy_min * std::f32::consts::SQRT_2)
                    }
                    RadialExtent::FarthestCorner => {
                        (dx_max * std::f32::consts::SQRT_2, dy_max * std::f32::consts::SQRT_2)
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_conic_gradient(
    ctx: &mut PaintContext<'_>,
    fill_rect: Rect,
    grad_box: Rect,
    from_angle: f32,
    center: (Length, Length),
    stops: &[ColorStop],
    repeating: bool,
) {
    if stops.is_empty() {
        return;
    }
    let norm = resolve_stops_along_axis(stops, 1.0);
    if norm.is_empty() {
        return;
    }
    if norm.len() == 1 {
        if let Some(path) = rect_path(fill_rect) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(norm[0].0));
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
        return;
    }

    let first = norm[0].1;
    let last = norm.last().unwrap().1;
    let span = last - first;
    if repeating && span <= 1e-5 {
        if let Some(path) = rect_path(fill_rect) {
            let mut paint = Paint::default();
            paint.set_color(to_skia_color(average_stop_color(&norm)));
            ctx.target
                .fill_path(&path, &paint, FillRule::Winding, ctx.transform, ctx.mask.as_ref());
        }
        return;
    }

    let Some(inv_ts) = ctx.transform.invert() else {
        return;
    };
    let dev = transform_rect_bounds(fill_rect, ctx.transform);
    let Some(vis) = intersect_rect(dev, ctx.clip_dev_bounds) else {
        return;
    };
    let tw = ctx.target.width() as i32;
    let th = ctx.target.height() as i32;
    let x0 = vis.x.floor().max(0.0) as i32;
    let y0 = vis.y.floor().max(0.0) as i32;
    let x1 = (vis.x + vis.w).ceil().min(tw as f32) as i32;
    let y1 = (vis.y + vis.h).ceil().min(th as f32) as i32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let cx = grad_box.x + center.0.resolve(grad_box.w).unwrap_or(grad_box.w * 0.5);
    let cy = grad_box.y + center.1.resolve(grad_box.h).unwrap_or(grad_box.h * 0.5);
    let from_deg = if from_angle.is_finite() { from_angle } else { 0.0 };

    // Precompute premultiplied float stops for smooth sRGBA interpolation.
    let premul_stops: Vec<([f32; 4], f32)> = norm
        .iter()
        .map(|&(c, p)| {
            let a = c.a as f32 / 255.0;
            (
                [
                    (c.r as f32 / 255.0) * a,
                    (c.g as f32 / 255.0) * a,
                    (c.b as f32 / 255.0) * a,
                    a,
                ],
                p,
            )
        })
        .collect();

    let fx0 = fill_rect.x;
    let fy0 = fill_rect.y;
    let fx1 = fill_rect.x + fill_rect.w;
    let fy1 = fill_rect.y + fill_rect.h;
    let dst_w = tw as usize;
    let dst = ctx.target.data_mut();
    let mask_data = ctx.mask.as_ref().map(|m| m.data());

    for py in y0..y1 {
        let dy = py as f32 + 0.5;
        let row = py as usize * dst_w;
        for px in x0..x1 {
            let pix_idx = row + px as usize;
            let mc = if let Some(md) = mask_data {
                let m = md[pix_idx] as u32;
                if m == 0 {
                    continue;
                }
                m
            } else {
                255
            };
            let dx_dev = px as f32 + 0.5;
            let x = inv_ts.sx * dx_dev + inv_ts.kx * dy + inv_ts.tx;
            let y = inv_ts.ky * dx_dev + inv_ts.sy * dy + inv_ts.ty;
            if x < fx0 || x > fx1 || y < fy0 || y > fy1 {
                continue;
            }
            // Clockwise angle from 12 o'clock (0 deg = up, 90 deg = right).
            let deg = (x - cx).atan2(-(y - cy)).to_degrees().rem_euclid(360.0);
            let mut t = (deg - from_deg).rem_euclid(360.0) / 360.0;
            if repeating {
                t = first + (t - first).rem_euclid(span);
            }
            let rgba = sample_premul_stops(&premul_stops, t);
            let mut pr = (rgba[0] * 255.0).round().clamp(0.0, 255.0) as u32;
            let mut pg = (rgba[1] * 255.0).round().clamp(0.0, 255.0) as u32;
            let mut pb = (rgba[2] * 255.0).round().clamp(0.0, 255.0) as u32;
            let mut sa = (rgba[3] * 255.0).round().clamp(0.0, 255.0) as u32;
            if mc < 255 {
                pr = (pr * mc + 127) / 255;
                pg = (pg * mc + 127) / 255;
                pb = (pb * mc + 127) / 255;
                sa = (sa * mc + 127) / 255;
            }
            if sa == 0 {
                continue;
            }
            let off = pix_idx * 4;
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
    }
}

#[inline]
fn sample_premul_stops(stops: &[([f32; 4], f32)], t: f32) -> [f32; 4] {
    if t <= stops[0].1 {
        return stops[0].0;
    }
    let last = stops.len() - 1;
    if t >= stops[last].1 {
        return stops[last].0;
    }
    for w in stops.windows(2) {
        let (c0, p0) = w[0];
        let (c1, p1) = w[1];
        if t >= p0 && t <= p1 {
            let d = p1 - p0;
            if d <= 1e-6 {
                return c1;
            }
            let f = ((t - p0) / d).clamp(0.0, 1.0);
            let inv = 1.0 - f;
            return [
                c0[0] * inv + c1[0] * f,
                c0[1] * inv + c1[1] * f,
                c0[2] * inv + c1[2] * f,
                c0[3] * inv + c1[3] * f,
            ];
        }
    }
    stops[last].0
}
