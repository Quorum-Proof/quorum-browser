//! Glyph rasterization via `swash`: 8-bit coverage with subpixel x, color emoji,
//! variable fonts, synthetic bold, and synthetic slant.

use crate::{GlyphImage, OutlineVerb};
use read_fonts::types::Tag;
use std::panic::{self, AssertUnwindSafe};
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Command, Format, PathData, Transform, Vector};

pub(crate) const MAX_RASTER_SIZE: f32 = 1024.0;
const MAX_GLYPH_DIM: u32 = 2048;

/// Quantizes `subpixel_x` into 4 quarter-pixel bins: 0.0, 0.25, 0.5, 0.75.
pub(crate) fn quantize_subpixel_x(subpixel_x: f32) -> (u8, f32) {
    if !subpixel_x.is_finite() {
        return (0, 0.0);
    }
    let frac = subpixel_x.rem_euclid(1.0);
    let bin = ((frac * 4.0).floor() as u8) & 3;
    (bin, bin as f32 * 0.25)
}

/// Quantizes font size to 1/64 px for cache keys; returns `None` for invalid/out-of-range sizes.
pub(crate) fn quantize_size(size: f32) -> Option<(u32, f32)> {
    if !size.is_finite() || size <= 0.0 || size > MAX_RASTER_SIZE {
        return None;
    }
    let q = (size * 64.0).round().max(1.0) as u32;
    Some((q, q as f32 / 64.0))
}

/// Rasterizes a single glyph into 8-bit coverage or RGBA color pixels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rasterize_glyph(
    ctx: &mut ScaleContext,
    font_bytes: &[u8],
    face_index: u32,
    variations: &[(Tag, f32)],
    synth_bold: bool,
    synth_italic: bool,
    glyph_id: u16,
    size: f32,
    subpixel_x: f32,
) -> Option<GlyphImage> {
    if !size.is_finite() || size <= 0.0 || size > MAX_RASTER_SIZE {
        return None;
    }

    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        let font = swash::FontRef::from_index(font_bytes, face_index as usize)?;

        // Clear ScaleContext's reused variation coordinates before applying this glyph's
        // settings: swash's ScalerBuilder::new leaves prior coordinates intact and
        // variations() resizes without zeroing existing entries.
        let mut builder = ctx
            .builder(font)
            .size(size)
            .hint(false)
            .normalized_coords(std::iter::empty::<swash::NormalizedCoord>());
        if !variations.is_empty() {
            let swash_vars: Vec<(swash::Tag, f32)> = variations
                .iter()
                .map(|(tag, val)| (swash::Tag::from_be_bytes(tag.to_be_bytes()), *val))
                .collect();
            builder = builder.variations(swash_vars);
        }
        let mut scaler = builder.build();

        let sources = [
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
            Source::Bitmap(StrikeWith::BestFit),
        ];

        let mut render = Render::new(&sources);
        render
            .format(Format::Alpha)
            .offset(Vector::new(subpixel_x, 0.0))
            .default_color([0, 0, 0, 255]);

        if synth_bold {
            // Subtle Skia/FreeType-like emboldening proportional to pixel size.
            let strength = (size / 24.0).clamp(0.35, 32.0);
            render.embolden(strength);
        }

        if synth_italic {
            // In swash's Y-up outline space, x' = x + 0.25 * y tilts the top of glyphs right (~14 deg).
            // zeno::Transform::new(xx, yx, xy, yy, x, y) maps (px, py) -> (px*xx + py*xy + x, px*yx + py*yy + y).
            render.transform(Some(Transform::new(1.0, 0.0, 0.25, 1.0, 0.0, 0.0)));
        }

        let image = render.render(&mut scaler, glyph_id)?;
        let w = image.placement.width;
        let h = image.placement.height;
        if w == 0 || h == 0 || w > MAX_GLYPH_DIM || h > MAX_GLYPH_DIM {
            return None;
        }

        let color = matches!(image.content, Content::Color);
        let bpp = if color { 4usize } else { 1usize };
        let expected_len = (w as usize).checked_mul(h as usize)?.checked_mul(bpp)?;
        if image.data.len() != expected_len {
            return None;
        }

        Some(GlyphImage {
            left: image.placement.left,
            top: image.placement.top,
            width: w,
            height: h,
            color,
            data: image.data,
        })
    }));

    result.ok().flatten()
}

/// Scales a glyph's vector outline in Y-down CSS pixels relative to `(0, baseline)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn glyph_outline(
    ctx: &mut ScaleContext,
    font_bytes: &[u8],
    face_index: u32,
    variations: &[(Tag, f32)],
    synth_bold: bool,
    synth_italic: bool,
    glyph_id: u16,
    size: f32,
) -> Option<Vec<OutlineVerb>> {
    if !size.is_finite() || size <= 0.0 || size > MAX_RASTER_SIZE {
        return None;
    }

    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        let font = swash::FontRef::from_index(font_bytes, face_index as usize)?;
        let mut builder = ctx
            .builder(font)
            .size(size)
            .hint(false)
            .normalized_coords(std::iter::empty::<swash::NormalizedCoord>());
        if !variations.is_empty() {
            let swash_vars: Vec<(swash::Tag, f32)> = variations
                .iter()
                .map(|(tag, val)| (swash::Tag::from_be_bytes(tag.to_be_bytes()), *val))
                .collect();
            builder = builder.variations(swash_vars);
        }
        let mut scaler = builder.build();
        let mut outline = scaler.scale_outline(glyph_id)?;
        if synth_bold {
            let strength = (size / 24.0).clamp(0.35, 32.0);
            outline.embolden(strength, strength);
        }
        if synth_italic {
            outline.transform(&Transform::new(1.0, 0.0, 0.25, 1.0, 0.0, 0.0));
        }

        let mut verbs = Vec::with_capacity(outline.verbs().len());
        for cmd in outline.path().commands() {
            match cmd {
                Command::MoveTo(p) => verbs.push(OutlineVerb::MoveTo(p.x, -p.y)),
                Command::LineTo(p) => verbs.push(OutlineVerb::LineTo(p.x, -p.y)),
                Command::QuadTo(c, p) => verbs.push(OutlineVerb::QuadTo(c.x, -c.y, p.x, -p.y)),
                Command::CurveTo(c1, c2, p) => {
                    verbs.push(OutlineVerb::CurveTo(c1.x, -c1.y, c2.x, -c2.y, p.x, -p.y))
                }
                Command::Close => verbs.push(OutlineVerb::Close),
            }
        }
        Some(verbs)
    }));

    result.ok().flatten()
}
