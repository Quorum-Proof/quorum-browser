//! Thread-safe bounded LRU caches for shaped runs and rasterized glyphs.

use crate::{GlyphImage, ShapedText};
use anvil_types::FontSpec;
use lru::LruCache;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

pub(crate) const DEFAULT_SHAPE_CACHE_ENTRIES: usize = 4096;
pub(crate) const DEFAULT_SHAPE_CACHE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const DEFAULT_GLYPH_CACHE_ENTRIES: usize = 8192;
pub(crate) const DEFAULT_GLYPH_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// Skip caching very long strings so a single huge paragraph doesn't evict the whole cache.
const MAX_CACHED_TEXT_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    pub shape_entries: usize,
    pub shape_bytes: usize,
    pub glyph_entries: usize,
    pub glyph_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ShapeKey {
    text: String,
    families: Vec<String>,
    size_bits: u32,
    weight: u16,
    italic: bool,
    letter_spacing_bits: u32,
    word_spacing_bits: u32,
    rtl: bool,
}

impl ShapeKey {
    pub(crate) fn new(text: &str, font: &FontSpec, rtl: bool) -> Option<Self> {
        if text.len() > MAX_CACHED_TEXT_BYTES {
            return None;
        }
        Some(Self {
            text: text.to_owned(),
            families: font.families.clone(),
            size_bits: normalize_f32(font.size).to_bits(),
            weight: font.weight,
            italic: font.italic,
            letter_spacing_bits: normalize_f32(font.letter_spacing).to_bits(),
            word_spacing_bits: normalize_f32(font.word_spacing).to_bits(),
            rtl,
        })
    }
}

fn normalize_f32(v: f32) -> f32 {
    if !v.is_finite() || v == 0.0 {
        0.0
    } else {
        v
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct GlyphKey {
    pub font: u32,
    pub id: u16,
    pub size_q: u32,
    pub subpixel_bin: u8,
}

struct ShapeCacheInner {
    generation: u64,
    lru: LruCache<ShapeKey, (ShapedText, usize)>,
    bytes: usize,
    max_bytes: usize,
}

pub(crate) struct ShapeCache {
    inner: Mutex<ShapeCacheInner>,
}

impl ShapeCache {
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        let cap = NonZeroUsize::new(max_entries.max(1)).unwrap();
        Self {
            inner: Mutex::new(ShapeCacheInner {
                generation: 0,
                lru: LruCache::new(cap),
                bytes: 0,
                max_bytes: max_bytes.max(1024),
            }),
        }
    }

    pub(crate) fn get(&self, generation: u64, key: &ShapeKey) -> Option<ShapedText> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation {
            guard.lru.clear();
            guard.bytes = 0;
            guard.generation = generation;
            return None;
        }
        guard.lru.get(key).map(|(v, _)| v.clone())
    }

    pub(crate) fn insert(&self, generation: u64, key: ShapeKey, value: ShapedText) {
        let entry_bytes = key.text.len()
            + key.families.iter().map(|s| s.len() + 24).sum::<usize>()
            + value.glyphs.len() * std::mem::size_of::<crate::Glyph>()
            + 128;

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.generation != generation {
            guard.lru.clear();
            guard.bytes = 0;
            guard.generation = generation;
        }
        if entry_bytes > guard.max_bytes {
            return;
        }
        if let Some((_, old_bytes)) = guard.lru.pop(&key) {
            guard.bytes = guard.bytes.saturating_sub(old_bytes);
        }
        while guard.bytes + entry_bytes > guard.max_bytes || guard.lru.len() >= guard.lru.cap().get()
        {
            if let Some((_, (_, evicted_bytes))) = guard.lru.pop_lru() {
                guard.bytes = guard.bytes.saturating_sub(evicted_bytes);
            } else {
                break;
            }
        }
        guard.bytes += entry_bytes;
        guard.lru.put(key, (value, entry_bytes));
    }

    pub(crate) fn clear(&self, new_generation: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.lru.clear();
        guard.bytes = 0;
        guard.generation = new_generation;
    }

    pub(crate) fn stats(&self) -> (usize, usize) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (guard.lru.len(), guard.bytes)
    }
}

struct GlyphCacheInner {
    lru: LruCache<GlyphKey, (Option<Arc<GlyphImage>>, usize)>,
    bytes: usize,
    max_bytes: usize,
}

pub(crate) struct GlyphCache {
    inner: Mutex<GlyphCacheInner>,
}

impl GlyphCache {
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        let cap = NonZeroUsize::new(max_entries.max(1)).unwrap();
        Self {
            inner: Mutex::new(GlyphCacheInner {
                lru: LruCache::new(cap),
                bytes: 0,
                max_bytes: max_bytes.max(1024),
            }),
        }
    }

    pub(crate) fn get(&self, key: &GlyphKey) -> Option<Option<Arc<GlyphImage>>> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.lru.get(key).map(|(img, _)| img.clone())
    }

    pub(crate) fn insert(&self, key: GlyphKey, value: Option<Arc<GlyphImage>>) {
        let entry_bytes = value.as_ref().map_or(64, |img| img.data.len() + 64);

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if entry_bytes > guard.max_bytes {
            return;
        }
        if let Some((_, old_bytes)) = guard.lru.pop(&key) {
            guard.bytes = guard.bytes.saturating_sub(old_bytes);
        }
        while guard.bytes + entry_bytes > guard.max_bytes || guard.lru.len() >= guard.lru.cap().get()
        {
            if let Some((_, (_, evicted_bytes))) = guard.lru.pop_lru() {
                guard.bytes = guard.bytes.saturating_sub(evicted_bytes);
            } else {
                break;
            }
        }
        guard.bytes += entry_bytes;
        guard.lru.put(key, (value, entry_bytes));
    }

    pub(crate) fn stats(&self) -> (usize, usize) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (guard.lru.len(), guard.bytes)
    }
}
