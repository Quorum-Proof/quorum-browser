//! Boxes to pixels: CPU rasteriser on `tiny-skia`.
use anvil_dom::Document;
use anvil_image::Bitmap;
use anvil_layout::LayoutTree;
use anvil_text::{Fonts, GlyphImage, ShapedText};
use anvil_types::*;
use std::{collections::HashMap, sync::Arc};
use tiny_skia::{Color as SkColor, Pixmap};

mod background;
mod border;
pub mod canvas2d;
mod context;
mod effects;
mod form;
mod geometry;
mod inline_svg;
mod marker;
mod replaced;
mod shadow;
mod stacking;
mod text;

/// Default device-pixel height of each rasterisation strip when rendering tall pages.
/// Kept well below tiny-skia's internal rasteriser limits (~16,384–32,767 px).
pub const DEFAULT_STRIP_HEIGHT: u32 = 4096;
/// Hard ceiling on output width in device pixels.
pub const MAX_OUTPUT_WIDTH: u32 = 16_384;
/// Hard ceiling on output height in device pixels for single-Bitmap `paint()`.
pub const MAX_OUTPUT_HEIGHT: u32 = 65_536;
/// Hard ceiling on uncompressed RGBA output bytes allocated by `paint()` (256 MiB).
pub const MAX_OUTPUT_BYTES: u64 = 256 * 1024 * 1024;

pub struct PaintInput<'a> {
    pub doc: &'a Document,
    pub styles: &'a StyleMap,
    pub layout: &'a LayoutTree,
    pub fonts: &'a Fonts,
    /// Keyed by absolute URL: `<img>`, CSS backgrounds, SVG.
    pub images: &'a HashMap<String, Arc<Bitmap>>,
    /** element to image URL */
    pub node_images: &'a HashMap<NodeId, String>,
    pub view: Viewport,
    pub scroll: Point,
    /** part of the page to draw */
    pub clip: Rect,
    pub transparent: bool,
}

/// Diagnostic counters from a paint pass (useful for culling and strip verification).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaintStats {
    pub boxes_painted: usize,
    pub boxes_culled: usize,
    pub strips_rendered: usize,
}

/// Abstraction over `anvil_text::Fonts` so tests can supply synthetic glyph bitmaps
/// while `anvil-text` is stubbed or during deterministic pixel verification.
pub trait GlyphProvider {
    fn shape(&self, text: &str, font: &FontSpec, rtl: bool) -> ShapedText;
    fn glyph(&self, font: u32, id: u16, size: f32, subpixel_x: f32) -> Option<Arc<GlyphImage>>;
}

impl GlyphProvider for Fonts {
    fn shape(&self, text: &str, font: &FontSpec, rtl: bool) -> ShapedText {
        Fonts::shape(self, text, font, rtl)
    }

    fn glyph(&self, font: u32, id: u16, size: f32, subpixel_x: f32) -> Option<Arc<GlyphImage>> {
        Fonts::glyph(self, font, id, size, subpixel_x)
    }
}

pub fn paint(input: PaintInput<'_>) -> Result<Bitmap> {
    let fonts = input.fonts;
    paint_with_glyphs(input, fonts)
}

/// Draw live field edits without exposing them through the document attributes.
pub fn paint_form_state(input: PaintInput<'_>, values: &HashMap<NodeId, String>) -> Result<Bitmap> {
    let fonts = input.fonts;
    paint_internal(input, fonts, DEFAULT_STRIP_HEIGHT, Some(values)).map(|(bmp, _)| bmp)
}

/// Paints using an explicit `GlyphProvider` (identical to `paint()`, used for deterministic tests).
pub fn paint_with_glyphs(input: PaintInput<'_>, glyphs: &dyn GlyphProvider) -> Result<Bitmap> {
    let (bmp, _stats) = paint_internal(input, glyphs, DEFAULT_STRIP_HEIGHT, None)?;
    Ok(bmp)
}

/// Paints with a caller-specified strip height and returns both the `Bitmap` and `PaintStats`.
pub fn paint_with_options(
    input: PaintInput<'_>,
    glyphs: &dyn GlyphProvider,
    strip_height: u32,
) -> Result<(Bitmap, PaintStats)> {
    paint_internal(input, glyphs, strip_height.clamp(1, DEFAULT_STRIP_HEIGHT), None)
}

/// Renders the requested page region strip by strip without holding the whole uncompressed
/// image in memory at once. Calls `on_strip(y_offset_px, strip_bitmap)` for every horizontal band.
pub fn paint_strips<F>(
    input: PaintInput<'_>,
    glyphs: &dyn GlyphProvider,
    strip_height: u32,
    mut on_strip: F,
) -> Result<(u32, u32, PaintStats)>
where
    F: FnMut(u32, &Bitmap) -> Result<()>,
{
    let (out_w, out_h, scale) = validate_dimensions(&input, false)?;
    let strip_h_max = strip_height.clamp(1, DEFAULT_STRIP_HEIGHT);
    let propagated = background::find_canvas_background(input.doc, input.styles, input.layout);
    let sc_tree = stacking::build_stacking_tree(input.doc, input.styles, input.layout, input.scroll);

    let mut total_stats = PaintStats::default();
    let mut y_px = 0u32;
    while y_px < out_h {
        let sh = (out_h - y_px).min(strip_h_max);
        let strip_pixmap = render_strip(
            &input,
            glyphs,
            None,
            sc_tree.as_ref(),
            propagated.as_ref(),
            out_w,
            sh,
            y_px,
            scale,
            &mut total_stats,
        )?;
        let mut strip_rgba = vec![0u8; (out_w as usize) * (sh as usize) * 4];
        geometry::unpremultiply_pixmap_into(&strip_pixmap, &mut strip_rgba, 0);
        let strip_bmp = Bitmap {
            width: out_w,
            height: sh,
            rgba: strip_rgba,
        };
        on_strip(y_px, &strip_bmp)?;
        y_px += sh;
    }
    Ok((out_w, out_h, total_stats))
}

fn paint_internal(
    input: PaintInput<'_>,
    glyphs: &dyn GlyphProvider,
    strip_height: u32,
    values: Option<&HashMap<NodeId, String>>,
) -> Result<(Bitmap, PaintStats)> {
    let (out_w, out_h, scale) = validate_dimensions(&input, true)?;
    let total_bytes = (out_w as usize)
        .checked_mul(out_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::new(ErrorKind::Memory, "output bitmap size overflow"))?;

    let mut out_rgba = Vec::new();
    out_rgba
        .try_reserve_exact(total_bytes)
        .map_err(|_| Error::new(ErrorKind::Memory, format!("cannot allocate {total_bytes} bytes for bitmap")))?;
    out_rgba.resize(total_bytes, 0);

    let strip_h_max = strip_height.clamp(1, DEFAULT_STRIP_HEIGHT);
    let propagated = background::find_canvas_background(input.doc, input.styles, input.layout);
    let sc_tree = stacking::build_stacking_tree(input.doc, input.styles, input.layout, input.scroll);

    let mut total_stats = PaintStats::default();
    let mut y_px = 0u32;
    while y_px < out_h {
        let sh = (out_h - y_px).min(strip_h_max);
        let strip_pixmap = render_strip(
            &input,
            glyphs,
            values,
            sc_tree.as_ref(),
            propagated.as_ref(),
            out_w,
            sh,
            y_px,
            scale,
            &mut total_stats,
        )?;
        let row_offset = (y_px as usize) * (out_w as usize) * 4;
        geometry::unpremultiply_pixmap_into(&strip_pixmap, &mut out_rgba, row_offset);
        y_px += sh;
    }

    Ok((
        Bitmap {
            width: out_w,
            height: out_h,
            rgba: out_rgba,
        },
        total_stats,
    ))
}

fn validate_dimensions(input: &PaintInput<'_>, enforce_full_bitmap_cap: bool) -> Result<(u32, u32, f32)> {
    let scale = input.view.scale;
    if !scale.is_finite() || scale <= 0.0 || scale > 16.0 {
        return Err(Error::new(
            ErrorKind::Other,
            format!("invalid viewport scale: {scale}"),
        ));
    }
    if !input.scroll.x.is_finite() || !input.scroll.y.is_finite() {
        return Err(Error::new(ErrorKind::Other, "non-finite scroll offset"));
    }
    let c = input.clip;
    if !c.x.is_finite() || !c.y.is_finite() || !c.w.is_finite() || !c.h.is_finite() {
        return Err(Error::new(ErrorKind::Other, "non-finite clip rect"));
    }
    if c.w <= 0.0 || c.h <= 0.0 {
        return Err(Error::new(
            ErrorKind::Other,
            format!("empty clip rect: {}x{}", c.w, c.h),
        ));
    }

    let raw_w = ((c.w as f64 * scale as f64) - 1e-4).ceil().max(1.0);
    let raw_h = ((c.h as f64 * scale as f64) - 1e-4).ceil().max(1.0);
    if !raw_w.is_finite() || !raw_h.is_finite() || raw_w > u32::MAX as f64 || raw_h > u32::MAX as f64 {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("requested output {raw_w:.0}x{raw_h:.0} exceeds maximum dimensions"),
        ));
    }
    let out_w = raw_w as u32;
    let out_h = raw_h as u32;

    if out_w > MAX_OUTPUT_WIDTH {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("output width {out_w}px exceeds limit {MAX_OUTPUT_WIDTH}px"),
        ));
    }
    if enforce_full_bitmap_cap {
        if out_h > MAX_OUTPUT_HEIGHT {
            return Err(Error::new(
                ErrorKind::Memory,
                format!(
                    "output height {out_h}px exceeds single-bitmap limit {MAX_OUTPUT_HEIGHT}px (use paint_strips)"
                ),
            ));
        }
        let bytes = (out_w as u64).saturating_mul(out_h as u64).saturating_mul(4);
        if bytes > MAX_OUTPUT_BYTES {
            return Err(Error::new(
                ErrorKind::Memory,
                format!(
                    "output bitmap {out_w}x{out_h} ({bytes} bytes) exceeds limit {MAX_OUTPUT_BYTES} bytes"
                ),
            ));
        }
    }
    Ok((out_w, out_h, scale))
}

#[allow(clippy::too_many_arguments)]
fn render_strip(
    input: &PaintInput<'_>,
    glyphs: &dyn GlyphProvider,
    values: Option<&HashMap<NodeId, String>>,
    sc_tree: Option<&stacking::StackingContext>,
    propagated: Option<&background::CanvasBackground>,
    out_w: u32,
    strip_h: u32,
    y_px: u32,
    scale: f32,
    total_stats: &mut PaintStats,
) -> Result<Pixmap> {
    let mut pixmap = Pixmap::new(out_w, strip_h).ok_or_else(|| {
        Error::new(
            ErrorKind::Memory,
            format!("failed to allocate strip pixmap {out_w}x{strip_h}"),
        )
    })?;

    if !input.transparent {
        pixmap.fill(SkColor::WHITE);
    }

    let strip_clip_css = Rect::new(
        input.clip.x,
        input.clip.y + (y_px as f32) / scale,
        (out_w as f32) / scale,
        (strip_h as f32) / scale,
    );

    let propagated_node = propagated.map(|p| p.source_node);
    let mut ctx = context::PaintContext::new(
        input.doc,
        input.styles,
        input.layout,
        input.fonts,
        glyphs,
        input.images,
        input.node_images,
        values,
        input.view,
        input.scroll,
        scale,
        strip_clip_css,
        propagated_node,
        pixmap,
    );

    if let Some(bg) = propagated {
        background::paint_canvas_background(&mut ctx, bg);
    }

    if let Some(root_sc) = sc_tree {
        stacking::paint_stacking_context(&mut ctx, root_sc);
    }

    total_stats.boxes_painted += ctx.stats.boxes_painted;
    total_stats.boxes_culled += ctx.stats.boxes_culled;
    total_stats.strips_rendered += 1;

    Ok(ctx.target)
}
