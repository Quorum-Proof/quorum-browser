//! HTML Canvas 2D rendering engine (`tiny-skia`) and thread-local per-document backing store.
//!
//! Pages that never call `getContext('2d')` allocate nothing and pay a single thread-local
//! counter check during paint.

pub mod color;
pub mod context;
pub mod path;
pub mod style;
pub mod text;

use crate::geometry::bitmap_to_pixmap;
use anvil_image::Bitmap;
use anvil_text::Fonts;
use anvil_types::{Error, ErrorKind, NodeId, Result};
use context::{Canvas2d, MAX_CANVAS_DIM, MAX_CANVAS_PIXELS};
use path::CanvasPath;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use style::{GradientDef, PatternDef};
use tiny_skia::Pixmap;

/// Hard ceiling on total allocated canvas pixels across a single document (256 MiB RGBA).
pub const MAX_DOC_CANVAS_PIXELS: u64 = 64_000_000;
const MAX_CACHED_IMAGES_PER_DOC: usize = 128;
const MAX_STORED_RESOURCES: usize = 8192;

#[derive(Clone)]
pub struct CachedCanvasImage {
    pub pixmap: Arc<Pixmap>,
    pub tainted: bool,
}

pub struct DocCanvasStore {
    pub canvases: HashMap<NodeId, Canvas2d>,
    pub gradients: HashMap<u32, GradientDef>,
    pub patterns: HashMap<u32, PatternDef>,
    pub paths: HashMap<u32, CanvasPath>,
    pub image_cache: HashMap<String, CachedCanvasImage>,
    pub web_fonts: Option<Arc<Fonts>>,
    pub loaded_font_urls: std::collections::HashSet<String>,
    pub total_pixels: u64,
    next_id: u32,
}

impl Default for DocCanvasStore {
    fn default() -> Self {
        Self {
            canvases: HashMap::new(),
            gradients: HashMap::new(),
            patterns: HashMap::new(),
            paths: HashMap::new(),
            image_cache: HashMap::new(),
            web_fonts: None,
            loaded_font_urls: std::collections::HashSet::new(),
            total_pixels: 0,
            next_id: 1,
        }
    }
}

impl DocCanvasStore {
    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    pub fn insert_gradient(&mut self, g: GradientDef) -> u32 {
        if self.gradients.len() >= MAX_STORED_RESOURCES {
            self.gradients.clear();
        }
        let id = self.alloc_id();
        self.gradients.insert(id, g);
        id
    }

    pub fn insert_pattern(&mut self, p: PatternDef) -> u32 {
        if self.patterns.len() >= MAX_STORED_RESOURCES {
            self.patterns.clear();
        }
        let id = self.alloc_id();
        self.patterns.insert(id, p);
        id
    }

    pub fn insert_path(&mut self, p: CanvasPath) -> u32 {
        if self.paths.len() >= MAX_STORED_RESOURCES {
            self.paths.clear();
        }
        let id = self.alloc_id();
        self.paths.insert(id, p);
        id
    }

    pub fn cache_image(&mut self, key: String, bmp: &Bitmap, tainted: bool) -> Option<CachedCanvasImage> {
        let pm = Arc::new(bitmap_to_pixmap(bmp)?);
        let entry = CachedCanvasImage { pixmap: pm, tainted };
        if self.image_cache.len() >= MAX_CACHED_IMAGES_PER_DOC {
            self.image_cache.clear();
        }
        self.image_cache.insert(key, entry.clone());
        Some(entry)
    }

    /// Checks dimension/pixel caps and updates `total_pixels` when creating or resizing a canvas.
    pub fn ensure_canvas(&mut self, node: NodeId, width: u32, height: u32, force_reset: bool) -> Result<()> {
        let req_pixels = (width as u64).saturating_mul(height as u64);
        let over_limit = width > MAX_CANVAS_DIM
            || height > MAX_CANVAS_DIM
            || req_pixels > MAX_CANVAS_PIXELS;

        let prev_pixels = self
            .canvases
            .get(&node)
            .map_or(0, |c| c.allocated_pixels());
        let next_total = self.total_pixels.saturating_sub(prev_pixels).saturating_add(req_pixels);
        let doc_over = next_total > MAX_DOC_CANVAS_PIXELS;

        let allow = !over_limit && !doc_over;
        if let Some(existing) = self.canvases.get_mut(&node) {
            if force_reset || existing.width != width || existing.height != height {
                self.total_pixels = self.total_pixels.saturating_sub(existing.allocated_pixels());
                existing.reset_size(width, height, allow);
                self.total_pixels = self.total_pixels.saturating_add(existing.allocated_pixels());
            }
        } else {
            let c = Canvas2d::new(width, height, allow);
            self.total_pixels = self.total_pixels.saturating_add(c.allocated_pixels());
            self.canvases.insert(node, c);
        }

        if !allow {
            return Err(Error::new(
                ErrorKind::Memory,
                format!(
                    "canvas {width}x{height} exceeds limit (max side {MAX_CANVAS_DIM}, max pixels {MAX_CANVAS_PIXELS}, doc cap {MAX_DOC_CANVAS_PIXELS})"
                ),
            ));
        }
        Ok(())
    }

    pub fn fonts(&self) -> Arc<Fonts> {
        if let Some(ref wf) = self.web_fonts {
            wf.clone()
        } else {
            shared_system_fonts()
        }
    }

    pub fn add_web_font(&mut self, family: &str, weight: u16, italic: bool, data: Vec<u8>) {
        let fonts = self.web_fonts.get_or_insert_with(Fonts::new);
        let _ = fonts.add_web_font(family, weight, italic, data);
    }
}

pub use tiny_skia::{FillRule, FilterQuality, LineCap, LineJoin, Transform as SkTransform};

/// Decodes image bytes into an RGBA `Bitmap` for `drawImage` / `createPattern`.
pub fn decode_image_bytes(bytes: &[u8], content_type: Option<&str>) -> Result<Bitmap> {
    anvil_image::decode(bytes, content_type, None)
}

/// Process-wide lazily initialized system fonts so canvases without `@font-face` pay no discovery cost.
pub fn shared_system_fonts() -> Arc<Fonts> {
    static SYSTEM_FONTS: OnceLock<Arc<Fonts>> = OnceLock::new();
    SYSTEM_FONTS.get_or_init(Fonts::new).clone()
}

thread_local! {
    static ACTIVE_DOCS: Cell<usize> = const { Cell::new(0) };
    static STORES: RefCell<HashMap<usize, DocCanvasStore>> = RefCell::new(HashMap::new());
}

#[inline]
pub fn has_any_canvases() -> bool {
    ACTIVE_DOCS.with(|c| c.get() > 0)
}

/// Runs `f` with mutable access to the `DocCanvasStore` for `doc_ptr`, creating it lazily.
pub fn with_doc_store<R>(doc_ptr: usize, f: impl FnOnce(&mut DocCanvasStore) -> R) -> R {
    STORES.with(|cell| {
        let mut map = cell.borrow_mut();
        let inserted = !map.contains_key(&doc_ptr);
        let store = map.entry(doc_ptr).or_default();
        if inserted {
            ACTIVE_DOCS.with(|c| c.set(c.get() + 1));
        }
        f(store)
    })
}

/// Runs `f` with mutable access only if a `DocCanvasStore` already exists for `doc_ptr`.
pub fn with_existing_doc_store<R>(
    doc_ptr: usize,
    f: impl FnOnce(&mut DocCanvasStore) -> R,
) -> Option<R> {
    if !has_any_canvases() {
        return None;
    }
    STORES.with(|cell| {
        let mut map = cell.borrow_mut();
        map.get_mut(&doc_ptr).map(f)
    })
}

/// Removes all canvas backing stores for `doc_ptr` (called when `Host` is dropped).
pub fn drop_document(doc_ptr: usize) {
    if !has_any_canvases() {
        return;
    }
    STORES.with(|cell| {
        if cell.borrow_mut().remove(&doc_ptr).is_some() {
            ACTIVE_DOCS.with(|c| c.set(c.get().saturating_sub(1)));
        }
    });
}

/// Returns a snapshot `Arc<Pixmap>` for painting a `<canvas>` element during screenshots.
pub fn get_canvas_pixmap(doc_ptr: usize, node: NodeId) -> Option<Arc<Pixmap>> {
    if !has_any_canvases() {
        return None;
    }
    STORES.with(|cell| {
        let mut map = cell.borrow_mut();
        let store = map.get_mut(&doc_ptr)?;
        store.canvases.get_mut(&node)?.snapshot_pixmap()
    })
}
