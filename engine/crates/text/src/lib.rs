//! Fonts, shaping, line break points and glyph pictures.

mod cache;
mod catalog;
mod decode;
mod linebreak;
mod raster;
mod shape;

use anvil_types::{FontSpec, Result};
pub use cache::CacheStats;
use cache::{
    GlyphCache, GlyphKey, ShapeCache, ShapeKey, DEFAULT_GLYPH_CACHE_BYTES,
    DEFAULT_GLYPH_CACHE_ENTRIES, DEFAULT_SHAPE_CACHE_BYTES, DEFAULT_SHAPE_CACHE_ENTRIES,
};
use catalog::Catalog;
pub use linebreak::break_points;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use swash::scale::ScaleContext;
use unicode_bidi::{BidiInfo, Level};

/// Computes UAX #9 resolved bidi embedding levels for each byte of `text`.
/// Even levels are left-to-right; odd levels are right-to-left.
pub fn bidi_levels(text: &str, rtl: bool) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    if !rtl && text.is_ascii() {
        return vec![0; text.len()];
    }
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let bidi = BidiInfo::new(text, Some(base));
    bidi.levels.into_iter().map(|l| l.number()).collect()
}

/// Reorders logical item indices into visual left-to-right order using UAX #9 Rule L2.
pub fn reorder_visual_levels(levels: &[u8]) -> Vec<usize> {
    let n = levels.len();
    let mut order: Vec<usize> = (0..n).collect();
    let max_level = levels.iter().copied().max().unwrap_or(0);
    if max_level == 0 || n <= 1 {
        return order;
    }
    for lvl in (1..=max_level).rev() {
        let mut i = 0;
        while i < n {
            if levels[order[i]] >= lvl {
                let start = i;
                while i < n && levels[order[i]] >= lvl {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
    }
    order
}

/// A shaped glyph positioned in CSS pixels relative to the run's origin `(0, baseline)`.
/// `y` is in Y-down screen coordinates (`y < 0` shifts above the baseline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub font: u32,
    pub id: u16,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    /** byte offset in the text */
    pub cluster: u32,
}

/// Shaped run and positive line metrics (`ascent + descent + line_gap` = normal line height).
#[derive(Debug, Clone, Default)]
pub struct ShapedText {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

/// 8-bit coverage, or RGBA when `color` is set (emoji).
/// `left` is horizontal offset from pen x; `top` is upward offset from baseline (`draw_y = baseline - top`).
#[derive(Debug, Clone, Default)]
pub struct GlyphImage {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub color: bool,
    pub data: Vec<u8>,
}

/// Vector outline command in Y-down CSS pixels relative to `(0, baseline)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutlineVerb {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CurveTo(f32, f32, f32, f32, f32, f32),
    Close,
}

pub struct Fonts {
    // HTML extraction may never ask for font metrics. Each document still
    // owns its web fonts and caches when the first text operation occurs.
    catalog: std::sync::LazyLock<Catalog>,
    generation: AtomicU64,
    shape_cache: ShapeCache,
    glyph_cache: GlyphCache,
    scale_ctx: Mutex<ScaleContext>,
}

impl Default for Fonts {
    fn default() -> Self {
        Self::create(
            true,
            DEFAULT_SHAPE_CACHE_ENTRIES,
            DEFAULT_SHAPE_CACHE_BYTES,
            DEFAULT_GLYPH_CACHE_ENTRIES,
            DEFAULT_GLYPH_CACHE_BYTES,
        )
    }
}

impl Fonts {
    fn create(
        load_system: bool,
        shape_entries: usize,
        shape_bytes: usize,
        glyph_entries: usize,
        glyph_bytes: usize,
    ) -> Self {
        Self {
            catalog: std::sync::LazyLock::new(if load_system {
                || Catalog::new(true)
            } else {
                || Catalog::new(false)
            }),
            generation: AtomicU64::new(0),
            shape_cache: ShapeCache::new(shape_entries, shape_bytes),
            glyph_cache: GlyphCache::new(glyph_entries, glyph_bytes),
            scale_ctx: Mutex::new(ScaleContext::new()),
        }
    }

    /// System fonts plus a small bundled fallback, so text never vanishes on a bare server.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Constructs a `Fonts` instance containing only the bundled fallback font (no system fonts).
    /// Useful on bare environments or deterministic tests.
    pub fn with_fallback_only() -> Arc<Self> {
        Arc::new(Self::create(
            false,
            DEFAULT_SHAPE_CACHE_ENTRIES,
            DEFAULT_SHAPE_CACHE_BYTES,
            DEFAULT_GLYPH_CACHE_ENTRIES,
            DEFAULT_GLYPH_CACHE_BYTES,
        ))
    }

    /// Constructs a `Fonts` instance with custom cache limits (in entries and bytes).
    pub fn with_cache_limits(
        load_system: bool,
        shape_entries: usize,
        shape_bytes: usize,
        glyph_entries: usize,
        glyph_bytes: usize,
    ) -> Arc<Self> {
        Arc::new(Self::create(
            load_system,
            shape_entries,
            shape_bytes,
            glyph_entries,
            glyph_bytes,
        ))
    }

    /// Registers a web font (TTF, OTF, TTC/OTC, WOFF, or WOFF2) and returns a detailed error on failure.
    pub fn add_web_font_checked(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        data: Vec<u8>,
    ) -> Result<()> {
        self.catalog.add_web_font(family, weight, italic, data)?;
        let gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.shape_cache.clear(gen);
        Ok(())
    }

    pub fn add_web_font(&self, family: &str, weight: u16, italic: bool, data: Vec<u8>) -> bool {
        self.add_web_font_checked(family, weight, italic, data)
            .is_ok()
    }

    pub fn shape(&self, text: &str, font: &FontSpec, rtl: bool) -> ShapedText {
        let gen = self.generation.load(Ordering::Acquire);
        let cache_key = ShapeKey::new(text, font, rtl);
        if let Some(ref key) = cache_key {
            if let Some(hit) = self.shape_cache.get(gen, key) {
                return hit;
            }
        }

        let shaped = shape::shape_text(&self.catalog, text, font, rtl);
        if let Some(key) = cache_key {
            self.shape_cache.insert(gen, key, shaped.clone());
        }
        shaped
    }

    pub fn glyph(&self, font: u32, id: u16, size: f32, subpixel_x: f32) -> Option<Arc<GlyphImage>> {
        let (size_q, snapped_size) = raster::quantize_size(size)?;
        let (subpixel_bin, snapped_subpixel_x) = raster::quantize_subpixel_x(subpixel_x);
        let key = GlyphKey {
            font,
            id,
            size_q,
            subpixel_bin,
        };

        if let Some(hit) = self.glyph_cache.get(&key) {
            return hit;
        }

        let inst = self.catalog.get_instance(font)?;
        let loaded = self.catalog.load_face(inst.face_id)?;

        let img = {
            let mut ctx = self.scale_ctx.lock().unwrap_or_else(|e| e.into_inner());
            raster::rasterize_glyph(
                &mut ctx,
                &loaded.bytes,
                loaded.face_index,
                &inst.variations,
                inst.synth_bold,
                inst.synth_italic,
                id,
                snapped_size,
                snapped_subpixel_x,
            )
        }
        .map(Arc::new);

        self.glyph_cache.insert(key, img.clone());
        img
    }

    /// Returns current entry counts and byte sizes of the bounded shape and glyph caches.
    pub fn cache_stats(&self) -> CacheStats {
        let (shape_entries, shape_bytes) = self.shape_cache.stats();
        let (glyph_entries, glyph_bytes) = self.glyph_cache.stats();
        CacheStats {
            shape_entries,
            shape_bytes,
            glyph_entries,
            glyph_bytes,
        }
    }

    /// Returns the vector outline of a glyph in Y-down CSS pixels relative to `(0, baseline)`.
    pub fn glyph_outline(&self, font: u32, id: u16, size: f32) -> Option<Vec<OutlineVerb>> {
        let (_, snapped_size) = raster::quantize_size(size)?;
        let inst = self.catalog.get_instance(font)?;
        let loaded = self.catalog.load_face(inst.face_id)?;
        let mut ctx = self.scale_ctx.lock().unwrap_or_else(|e| e.into_inner());
        raster::glyph_outline(
            &mut ctx,
            &loaded.bytes,
            loaded.face_index,
            &inst.variations,
            inst.synth_bold,
            inst.synth_italic,
            id,
            snapped_size,
        )
    }

    /// True if `family` is directly registered as a system or web font family.
    pub fn has_exact_family(&self, family: &str) -> bool {
        self.catalog.has_exact_family(family)
    }

    /// Number of discovered/registered font faces (always >= 1 due to the bundled fallback).
    pub fn face_count(&self) -> usize {
        self.catalog.face_count()
    }
}
