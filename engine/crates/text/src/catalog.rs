//! System font discovery (Linux & macOS), web font registry, generic & metric-compatible
//! family resolution, CSS Fonts Level 4 weight/italic/variable matching, and per-character fallback.

use crate::decode::{decode_web_font, sfnt_face_count};
use anvil_types::{Error, ErrorKind, FontSpec, Result};
use fontdb::{Database, Family, Source as DbSource, Style as DbStyle};
use harfrust::{Direction, Feature, Language, Script, ShapePlan};
use lru::LruCache;
use read_fonts::model::{variation::Variation, Font as ModelFont};
use read_fonts::tables::os2::SelectionFlags;
use read_fonts::types::Tag;
use read_fonts::{FontRef, TableProvider};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

/// Bundled openly licensed fallback font (DejaVu Sans, 742 KiB, Bitstream Vera / Public Domain).
const BUNDLED_FALLBACK_TTF: &[u8] = include_bytes!("../assets/DejaVuSans.ttf");

const MAX_LOADED_SYSTEM_FACES: usize = 128;
const MAX_LOADED_SYSTEM_BYTES: usize = 64 * 1024 * 1024;
const MAX_COVERAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_COVERAGE_RANGES: usize = 8192;
const MAX_FALLBACK_CHOICES: usize = 4096;

pub(crate) const TAG_WGHT: Tag = Tag::new(b"wght");
pub(crate) const TAG_ITAL: Tag = Tag::new(b"ital");
pub(crate) const TAG_SLNT: Tag = Tag::new(b"slnt");
pub(crate) const TAG_WDTH: Tag = Tag::new(b"wdth");
pub(crate) const TAG_OPSZ: Tag = Tag::new(b"opsz");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaceStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct AxisRange {
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FaceAxes {
    pub wght: Option<AxisRange>,
    pub ital: Option<AxisRange>,
    pub slnt: Option<AxisRange>,
    pub wdth: Option<AxisRange>,
    pub opsz: Option<AxisRange>,
}

impl FaceAxes {
    pub(crate) fn is_variable(&self) -> bool {
        self.wght.is_some()
            || self.ital.is_some()
            || self.slnt.is_some()
            || self.wdth.is_some()
            || self.opsz.is_some()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RawMetrics {
    pub upem: f32,
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

impl RawMetrics {
    pub(crate) fn scaled(self, size: f32) -> (f32, f32, f32) {
        let scale = if self.upem > 0.0 {
            size / self.upem
        } else {
            0.0
        };
        (
            (self.ascent * scale).max(0.0).round(),
            (self.descent * scale).max(0.0).round(),
            (self.line_gap * scale).max(0.0).round(),
        )
    }
}

pub(crate) struct LoadedFace {
    pub bytes: Arc<Vec<u8>>,
    pub face_index: u32,
    pub model: Arc<ModelFont>,
    pub axes: FaceAxes,
    pub metrics: RawMetrics,
    pub has_color: bool,
    ascii_cov: [u64; 2],
}

impl LoadedFace {
    pub(crate) fn from_bytes(bytes: Arc<Vec<u8>>, face_index: u32) -> Option<Self> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            let model = ModelFont::new(shared, face_index)?;
            let axes = extract_axes(&model);
            let (metrics, has_color) = extract_metrics_and_color(&bytes, face_index)?;
            let mut ascii_cov = [0u64; 2];
            let cmap = model.charmap();
            for b in 0u8..128 {
                if cmap.map_unicode(b as char).is_some_and(|gid| gid.to_u32() != 0) {
                    ascii_cov[(b >> 6) as usize] |= 1u64 << (b & 63);
                }
            }
            Some(Self {
                bytes,
                face_index,
                model: Arc::new(model),
                axes,
                metrics,
                has_color,
                ascii_cov,
            })
        }))
        .ok()
        .flatten()
    }

    #[inline]
    pub(crate) fn has_glyph(&self, ch: char) -> bool {
        let cp = ch as u32;
        if cp < 128 {
            return (self.ascii_cov[(cp >> 6) as usize] & (1u64 << (cp & 63))) != 0;
        }
        self.model
            .charmap()
            .map_unicode(ch)
            .is_some_and(|gid| gid.to_u32() != 0)
    }

    #[inline]
    pub(crate) fn covers_ascii_run(&self, text: &str) -> bool {
        for &b in text.as_bytes() {
            if b >= 0x20 && b < 0x7f && (self.ascii_cov[(b >> 6) as usize] & (1u64 << (b & 63))) == 0 {
                return false;
            }
        }
        true
    }
}

#[derive(Clone)]
enum FaceDataSource {
    Pinned(Arc<Vec<u8>>),
    SystemFile(PathBuf),
    SystemBinary(Arc<dyn AsRef<[u8]> + Send + Sync>),
}

#[derive(Clone)]
struct FaceRecord {
    id: u32,
    weight: u16,
    style: FaceStyle,
    stretch: u16,
    face_index: u32,
    source: FaceDataSource,
    is_web: bool,
    is_color_hint: bool,
    /// Hint that the filename or metadata suggests a variable font (checked eagerly if queried).
    maybe_variable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FontInstanceKey {
    face_id: u32,
    wght_q: i32,
    ital_q: i32,
    slnt_q: i32,
    opsz_q: i32,
    synth_bold: bool,
    synth_italic: bool,
}

#[derive(Clone)]
pub(crate) struct FontInstance {
    pub id: u32,
    pub face_id: u32,
    pub variations: Vec<(Tag, f32)>,
    pub synth_bold: bool,
    pub synth_italic: bool,
}

#[derive(Default)]
struct GenericDefaults {
    serif: Option<String>,
    sans_serif: Option<String>,
    monospace: Option<String>,
    cursive: Option<String>,
    fantasy: Option<String>,
}

struct CatalogState {
    faces: Vec<FaceRecord>,
    /// Lowercased normalized family name -> face IDs (web fonts appear before system fonts).
    family_index: HashMap<String, Vec<u32>>,
    generic_defaults: GenericDefaults,
    bundled_face_id: u32,
    emoji_faces: Vec<u32>,
    cjk_faces: Vec<u32>,
    arabic_faces: Vec<u32>,
    hebrew_faces: Vec<u32>,
    general_fallback_faces: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PrimaryChainKey {
    families: Vec<String>,
    weight: u16,
    italic: bool,
    size_bits: u32,
}

type ResolvedChain = Arc<Vec<(FontInstance, Arc<LoadedFace>)>>;

/// A compact rejection filter for system fonts. It does not pin font bytes,
/// shaping tables, or glyphs in memory. Positive hits still use the loaded face.
struct FaceCoverage {
    ranges: Box<[(u32, u32)]>,
    color: bool,
}

impl FaceCoverage {
    fn build(face: &LoadedFace) -> Option<Self> {
        let map = face.model.charmap();
        // Symbol maps can remap the low byte through the private-use area.
        // Fall back to the font itself where enumeration differs from lookup.
        if map.unicode_is_symbol() || map.unicode_is_mac_roman() { return None; }
        let mut ranges = Vec::<(u32, u32)>::new();
        for (cp, _) in map.unicodes() {
            if let Some((_, last)) = ranges.last_mut() {
                if cp < *last { return None; }
                if cp <= last.saturating_add(1) {
                    *last = cp;
                    continue;
                }
            }
            if ranges.len() == MAX_COVERAGE_RANGES { return None; }
            ranges.push((cp, cp));
        }
        Some(Self { ranges: ranges.into_boxed_slice(), color: face.has_color })
    }

    fn includes(&self, ch: char) -> bool {
        let cp = ch as u32;
        let i = self.ranges.partition_point(|&(_, end)| end < cp);
        self.ranges.get(i).is_some_and(|&(start, _)| start <= cp)
    }
}

struct FaceCache {
    pinned: HashMap<u32, Arc<LoadedFace>>,
    system_lru: LruCache<u32, (Arc<LoadedFace>, usize)>,
    system_bytes: usize,
    axes_cache: HashMap<u32, FaceAxes>,
    /// Varied `ModelFont` cache keyed by `FontInstance.id` so variable font shaping reuses layout tables.
    varied_models: LruCache<u32, Arc<ModelFont>>,
    // Font coverage survives eviction from the much larger full-face LRU.
    coverage: HashMap<u32, Option<FaceCoverage>>,
    coverage_bytes: usize,
    // A miss for one character says nothing about its Unicode neighbors.
    fallback: LruCache<(char, bool), Option<u32>>,
    generation: u64,
}

struct InstanceTable {
    list: Vec<FontInstance>,
    map: HashMap<FontInstanceKey, u32>,
}

type ShapePlanKey = (u32, Direction, Option<Script>, Option<Language>, bool);

pub(crate) struct Catalog {
    state: RwLock<CatalogState>,
    face_cache: Mutex<FaceCache>,
    instances: RwLock<InstanceTable>,
    shape_plans: RwLock<HashMap<ShapePlanKey, Arc<ShapePlan>>>,
    primary_chains: RwLock<Vec<(PrimaryChainKey, ResolvedChain)>>,
}

impl Catalog {
    pub(crate) fn new(load_system: bool) -> Self {
        let mut state = CatalogState {
            faces: Vec::new(),
            family_index: HashMap::new(),
            generic_defaults: GenericDefaults::default(),
            bundled_face_id: 0,
            emoji_faces: Vec::new(),
            cjk_faces: Vec::new(),
            arabic_faces: Vec::new(),
            hebrew_faces: Vec::new(),
            general_fallback_faces: Vec::new(),
        };

        let mut pinned = HashMap::new();
        let mut axes_cache = HashMap::new();

        // Always register bundled fallback face at ID 0 so text can never disappear.
        let bundled_bytes = Arc::new(BUNDLED_FALLBACK_TTF.to_vec());
        let bundled_loaded = Arc::new(
            LoadedFace::from_bytes(bundled_bytes.clone(), 0)
                .expect("bundled DejaVuSans.ttf must parse"),
        );
        axes_cache.insert(0, bundled_loaded.axes);
        pinned.insert(0, bundled_loaded);
        state.faces.push(FaceRecord {
            id: 0,
            weight: 400,
            style: FaceStyle::Normal,
            stretch: 5,
            face_index: 0,
            source: FaceDataSource::Pinned(bundled_bytes),
            is_web: false,
            is_color_hint: false,
            maybe_variable: false,
        });
        state.bundled_face_id = 0;

        if load_system {
            discover_system_fonts(&mut state);
        }

        // Index bundled DejaVu Sans under its own name if system didn't already provide it,
        // and as a fallback entry if it did.
        state
            .family_index
            .entry("dejavu sans".into())
            .or_default()
            .push(0);

        build_fallback_lists(&mut state);

        Self {
            state: RwLock::new(state),
            face_cache: Mutex::new(FaceCache {
                pinned,
                system_lru: LruCache::new(NonZeroUsize::new(MAX_LOADED_SYSTEM_FACES).unwrap()),
                system_bytes: 0,
                axes_cache,
                varied_models: LruCache::new(NonZeroUsize::new(256).unwrap()),
                coverage: HashMap::new(),
                coverage_bytes: 0,
                fallback: LruCache::new(NonZeroUsize::new(MAX_FALLBACK_CHOICES).unwrap()),
                generation: 0,
            }),
            instances: RwLock::new(InstanceTable {
                list: Vec::new(),
                map: HashMap::new(),
            }),
            shape_plans: RwLock::new(HashMap::new()),
            primary_chains: RwLock::new(Vec::new()),
        }
    }

    pub(crate) fn add_web_font(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        data: Vec<u8>,
    ) -> Result<()> {
        let norm_family = normalize_family_name(family);
        if norm_family.is_empty() {
            return Err(Error::new(ErrorKind::Parse, "empty font family name"));
        }

        let sfnt = decode_web_font(data)?;
        let shared_bytes = Arc::new(sfnt);
        let face_count = sfnt_face_count(&shared_bytes);
        let loaded = Arc::new(
            LoadedFace::from_bytes(shared_bytes.clone(), 0)
                .ok_or_else(|| Error::new(ErrorKind::Parse, "failed to load decoded SFNT face"))?,
        );
        let axes = loaded.axes;
        let has_color = loaded.has_color;
        let style = if italic {
            FaceStyle::Italic
        } else {
            FaceStyle::Normal
        };
        let clamped_weight = weight.clamp(1, 1000);

        // Allocate face ID in state first, then pin its loaded data in face_cache (no nested locks!).
        let mut added_ids = Vec::with_capacity(face_count as usize);
        let mut extra_loaded: Vec<(u32, Arc<LoadedFace>)> = Vec::new();
        {
            let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
            let face_id = state.faces.len() as u32;
            state.faces.push(FaceRecord {
                id: face_id,
                weight: clamped_weight,
                style,
                stretch: 5,
                face_index: 0,
                source: FaceDataSource::Pinned(shared_bytes.clone()),
                is_web: true,
                is_color_hint: has_color,
                maybe_variable: axes.is_variable(),
            });
            // Prepend web fonts so they always take precedence over system fonts of the same family.
            let entry = state.family_index.entry(norm_family.clone()).or_default();
            entry.insert(0, face_id);
            if has_color {
                state.emoji_faces.insert(0, face_id);
            }
            added_ids.push((face_id, loaded));

            // For TTC/OTC collections with multiple faces, also load any extra valid faces.
            for idx in 1..face_count {
                if let Some(sub) = LoadedFace::from_bytes(shared_bytes.clone(), idx) {
                    let sub_id = state.faces.len() as u32;
                    let sub_color = sub.has_color;
                    let sub_var = sub.axes.is_variable();
                    state.faces.push(FaceRecord {
                        id: sub_id,
                        weight: clamped_weight,
                        style,
                        stretch: 5,
                        face_index: idx,
                        source: FaceDataSource::Pinned(shared_bytes.clone()),
                        is_web: true,
                        is_color_hint: sub_color,
                        maybe_variable: sub_var,
                    });
                    state
                        .family_index
                        .entry(norm_family.clone())
                        .or_default()
                        .insert(1, sub_id);
                    extra_loaded.push((sub_id, Arc::new(sub)));
                }
            }
        }

        {
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            for (id, lf) in added_ids.into_iter().chain(extra_loaded) {
                cache.axes_cache.insert(id, lf.axes);
                cache.pinned.insert(id, lf);
            }
            cache.fallback.clear();
            cache.generation = cache.generation.wrapping_add(1);
        }
        self.primary_chains.write().unwrap_or_else(|e| e.into_inner()).clear();

        Ok(())
    }

    pub(crate) fn get_or_build_shape_plan(
        &self,
        instance_id: u32,
        model: &ModelFont,
        direction: Direction,
        script: Option<Script>,
        language: Option<&Language>,
        features: &[Feature],
        no_liga: bool,
    ) -> Arc<ShapePlan> {
        let key = (instance_id, direction, script, language.cloned(), no_liga);
        {
            let plans = self.shape_plans.read().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = plans.get(&key) {
                return p.clone();
            }
        }
        let plan = Arc::new(ShapePlan::new(model, direction, script, language, features));
        {
            let mut plans = self.shape_plans.write().unwrap_or_else(|e| e.into_inner());
            if plans.len() >= 1024 {
                plans.clear();
            }
            plans.insert(key, plan.clone());
        }
        plan
    }

    pub(crate) fn get_instance(&self, instance_id: u32) -> Option<FontInstance> {
        let table = self.instances.read().unwrap_or_else(|e| e.into_inner());
        table.list.get(instance_id as usize).cloned()
    }

    pub(crate) fn load_face(&self, face_id: u32) -> Option<Arc<LoadedFace>> {
        {
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(f) = cache.pinned.get(&face_id) {
                return Some(f.clone());
            }
            if let Some((f, _)) = cache.system_lru.get(&face_id) {
                return Some(f.clone());
            }
        }

        let (source, face_index) = {
            let state = self.state.read().unwrap_or_else(|e| e.into_inner());
            let rec = state.faces.get(face_id as usize)?;
            (rec.source.clone(), rec.face_index)
        };

        let bytes = match source {
            FaceDataSource::Pinned(b) => b,
            FaceDataSource::SystemFile(path) => {
                let raw = std::fs::read(&path).ok()?;
                if raw.len() > crate::decode::MAX_RAW_FONT_BYTES {
                    return None;
                }
                Arc::new(raw)
            }
            FaceDataSource::SystemBinary(bin) => Arc::new((*bin).as_ref().to_vec()),
        };

        let byte_len = bytes.len();
        let loaded = Arc::new(LoadedFace::from_bytes(bytes, face_index)?);

        let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
        // Another shaping thread may have loaded this same face while we
        // were outside the lock. Do not count its bytes a second time.
        if let Some(existing) = cache.pinned.get(&face_id) { return Some(existing.clone()); }
        if let Some((existing, _)) = cache.system_lru.get(&face_id) { return Some(existing.clone()); }
        cache.axes_cache.insert(face_id, loaded.axes);
        while cache.system_bytes + byte_len > MAX_LOADED_SYSTEM_BYTES
            || cache.system_lru.len() >= MAX_LOADED_SYSTEM_FACES
        {
            if let Some((_, (_, evicted))) = cache.system_lru.pop_lru() {
                cache.system_bytes = cache.system_bytes.saturating_sub(evicted);
            } else {
                break;
            }
        }
        cache.system_bytes += byte_len;
        cache.system_lru.put(face_id, (loaded.clone(), byte_len));
        Some(loaded)
    }

    /// Returns a `ModelFont` configured with the instance's variation coordinates (cached).
    pub(crate) fn model_for_instance(&self, instance: &FontInstance) -> Option<(Arc<LoadedFace>, Arc<ModelFont>)> {
        let loaded = self.load_face(instance.face_id)?;
        if instance.variations.is_empty() {
            let model = loaded.model.clone();
            return Some((loaded, model));
        }
        {
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(m) = cache.varied_models.get(&instance.id) {
                return Some((loaded, m.clone()));
            }
        }
        let vars: Vec<Variation> = instance
            .variations
            .iter()
            .map(|(tag, val)| Variation::new(*tag, *val))
            .collect();
        let varied = Arc::new(loaded.model.instance_builder().variations(vars).build());
        {
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.varied_models.put(instance.id, varied.clone());
        }
        Some((loaded, varied))
    }

    /// Resolves the ordered chain of `(FontInstance, LoadedFace)` for a `FontSpec` (cached, zero-alloc on hit).
    pub(crate) fn resolve_primary_chain(&self, spec: &FontSpec) -> ResolvedChain {
        let size_bits = if spec.size.is_finite() && spec.size > 0.0 {
            spec.size.to_bits()
        } else {
            0
        };
        {
            let chains = self.primary_chains.read().unwrap_or_else(|e| e.into_inner());
            for (k, v) in chains.iter() {
                if k.weight == spec.weight
                    && k.italic == spec.italic
                    && k.size_bits == size_bits
                    && k.families == spec.families
                {
                    return v.clone();
                }
            }
        }
        let key = PrimaryChainKey {
            families: spec.families.clone(),
            weight: spec.weight,
            italic: spec.italic,
            size_bits,
        };

        let mut out = Vec::new();
        let mut seen_faces = HashSet::new();

        for raw_fam in &spec.families {
            let norm = normalize_family_name(raw_fam);
            if norm.is_empty() {
                continue;
            }
            if let Some(inst) = self.match_family_name(&norm, spec) {
                if seen_faces.insert(inst.face_id) {
                    if let Some(loaded) = self.load_face(inst.face_id) {
                        out.push((inst, loaded));
                    }
                }
            }
        }

        // If nothing in `spec.families` matched (or list was empty), try sans-serif / serif, then bundled fallback.
        if out.is_empty() {
            for generic in ["serif", "sans-serif"] {
                if let Some(inst) = self.match_family_name(generic, spec) {
                    if seen_faces.insert(inst.face_id) {
                        if let Some(loaded) = self.load_face(inst.face_id) {
                            out.push((inst, loaded));
                            break;
                        }
                    }
                }
            }
        }

        if out.is_empty() {
            let bundled_id = self.state.read().unwrap_or_else(|e| e.into_inner()).bundled_face_id;
            if let Some(inst) = self.instantiate_face(bundled_id, spec) {
                if let Some(loaded) = self.load_face(inst.face_id) {
                    out.push((inst, loaded));
                }
            }
        }

        let arc = Arc::new(out);
        {
            let mut chains = self.primary_chains.write().unwrap_or_else(|e| e.into_inner());
            if chains.len() >= 128 {
                chains.remove(0);
            }
            chains.push((key, arc.clone()));
        }
        arc
    }

    /// Return early on a known coverage miss, even when the full font has
    /// left the LRU. Never hold the mutex across font I/O or cmap enumeration.
    fn fallback_covers(&self, face_id: u32, ch: char, color: Option<bool>) -> bool {
        let build_index = {
            let cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(face) = cache.pinned.get(&face_id) {
                return color.is_none_or(|want| want == face.has_color) && face.has_glyph(ch);
            }
            match cache.coverage.get(&face_id) {
                Some(Some(index)) => {
                    if color.is_some_and(|want| want != index.color) || !index.includes(ch) {
                        return false;
                    }
                    false
                }
                Some(None) => false,
                None => cache.coverage_bytes < MAX_COVERAGE_BYTES,
            }
        };
        let Some(face) = self.load_face(face_id) else { return false };
        if build_index {
            let index = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| FaceCoverage::build(&face)))
                .ok().flatten();
            let cost = index.as_ref().map_or(0, |idx| std::mem::size_of_val(&*idx.ranges)) + 64;
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            if !cache.coverage.contains_key(&face_id) {
                if cache.coverage_bytes + cost <= MAX_COVERAGE_BYTES {
                    cache.coverage_bytes += cost;
                    cache.coverage.insert(face_id, index);
                } else {
                    // Avoid rebuilding an index on every miss once the budget is exhausted.
                    cache.coverage_bytes = MAX_COVERAGE_BYTES;
                }
            }
        }
        color.is_none_or(|want| want == face.has_color) && face.has_glyph(ch)
    }

    /// Resolves a single `FontInstance` for a character, trying `primary_chain` first,
    /// then script/emoji/general fallbacks, then bundled DejaVu Sans, then `primary_chain[0]`.
    pub(crate) fn resolve_for_char(
        &self,
        ch: char,
        prefer_emoji: bool,
        prefer_text: bool,
        spec: &FontSpec,
        primary_chain: &[(FontInstance, Arc<LoadedFace>)],
    ) -> FontInstance {
        if prefer_emoji {
            let emoji_candidates = {
                let state = self.state.read().unwrap_or_else(|e| e.into_inner());
                state.emoji_faces.clone()
            };
            for fid in emoji_candidates {
                if self.fallback_covers(fid, ch, Some(true)) {
                    if let Some(inst) = self.instantiate_face(fid, spec) { return inst; }
                }
            }
        }

        // 1. Check requested FontSpec families in order (already loaded, no lock needed).
        for (inst, loaded) in primary_chain {
            if prefer_text && loaded.has_color {
                continue;
            }
            if loaded.has_glyph(ch) {
                return inst.clone();
            }
        }

        // 2. Script-targeted fallback families.
        let script_candidates = self.script_candidates_for_char(ch);
        if let Some(inst) = self.pick_first_covering_face(&script_candidates, ch, prefer_text, spec)
        {
            return inst;
        }

        // 3. Curated general fallback families (matching requested weight/italic where possible).
        let general_candidates = {
            let state = self.state.read().unwrap_or_else(|e| e.into_inner());
            state.general_fallback_faces.clone()
        };
        if let Some(inst) =
            self.pick_first_covering_face(&general_candidates, ch, prefer_text, spec)
        {
            return inst;
        }

        // 4. Remaining families. Keep both hits and misses per code point.
        let key = (ch, prefer_text);
        let (generation, cached) = {
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            (cache.generation, cache.fallback.get(&key).copied())
        };
        let found = cached.unwrap_or_else(|| {
            let face = self.scan_remaining_faces_for_char(ch, prefer_text);
            let mut cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            if generation == cache.generation { cache.fallback.put(key, face); }
            face
        });
        if let Some(fid) = found {
            if let Some(inst) = self.instantiate_face(fid, spec) { return inst; }
        }

        // 5. Bundled fallback DejaVu Sans.
        let bundled_id = self.state.read().unwrap_or_else(|e| e.into_inner()).bundled_face_id;
        if let Some(loaded) = self.load_face(bundled_id) {
            if loaded.has_glyph(ch) {
                if let Some(inst) = self.instantiate_face(bundled_id, spec) {
                    return inst;
                }
            }
        }

        // 6. Ultimate fallback: primary font (emits .notdef cleanly).
        primary_chain
            .first()
            .map(|(inst, _)| inst.clone())
            .or_else(|| self.instantiate_face(bundled_id, spec))
            .expect("bundled fallback face is always available")
    }

    fn script_candidates_for_char(&self, ch: char) -> Vec<u32> {
        let cp = ch as u32;
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        if is_cjk(cp) {
            state.cjk_faces.clone()
        } else if is_arabic(cp) {
            state.arabic_faces.clone()
        } else if is_hebrew(cp) {
            state.hebrew_faces.clone()
        } else if is_emoji_codepoint(cp) {
            state.emoji_faces.clone()
        } else {
            Vec::new()
        }
    }

    fn pick_first_covering_face(
        &self,
        candidates: &[u32],
        ch: char,
        prefer_text: bool,
        spec: &FontSpec,
    ) -> Option<FontInstance> {
        for &fid in candidates {
            if self.fallback_covers(fid, ch, prefer_text.then_some(false)) {
                return self.instantiate_face(fid, spec);
            }
        }
        None
    }

    fn scan_remaining_faces_for_char(&self, ch: char, prefer_text: bool) -> Option<u32> {
        let candidate_ids: Vec<u32> = {
            let state = self.state.read().unwrap_or_else(|e| e.into_inner());
            // Pick one regular-ish representative per family to keep scanning fast.
            let mut seen_fams = Vec::new();
            for ids in state.family_index.values() {
                if let Some(&first) = ids.first() {
                    seen_fams.push(first);
                }
            }
            // A face can be registered under several names. Preserve the
            // catalog's discovery order instead of the random hash-map order.
            seen_fams.sort_unstable();
            seen_fams.dedup();
            seen_fams
        };

        for fid in candidate_ids {
            if self.fallback_covers(fid, ch, prefer_text.then_some(false)) {
                return Some(fid);
            }
        }
        None
    }

    fn match_family_name(&self, norm_name: &str, spec: &FontSpec) -> Option<FontInstance> {
        // 1. Generic CSS families.
        if let Some(generic_list) = self.expand_generic_family(norm_name) {
            for candidate in generic_list {
                if let Some(inst) = self.match_exact_family(&candidate, spec) {
                    return Some(inst);
                }
            }
            return None;
        }

        // 2. Exact match (web fonts take precedence over system fonts inside match_exact_family).
        if let Some(inst) = self.match_exact_family(norm_name, spec) {
            return Some(inst);
        }

        // 3. Metric-compatible aliases when exact family is missing.
        if let Some(aliases) = metric_compatible_aliases(norm_name) {
            for alias in aliases {
                let alias_norm = normalize_family_name(alias);
                if let Some(inst) = self.match_exact_family(&alias_norm, spec) {
                    return Some(inst);
                }
            }
        }

        None
    }

    fn expand_generic_family(&self, norm_name: &str) -> Option<Vec<String>> {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        let gd = &state.generic_defaults;
        let mut out: Vec<String> = Vec::new();
        let mut push = |name: &str| {
            let n = normalize_family_name(name);
            if !n.is_empty() && !out.contains(&n) {
                out.push(n);
            }
        };

        match norm_name {
            "serif" => {
                #[cfg(target_os = "macos")]
                {
                    for f in ["times", "times new roman", "georgia", "liberation serif", "noto serif", "dejavu serif"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["times new roman", "liberation serif", "tinos", "noto serif", "dejavu serif", "freeserif"] {
                        push(f);
                    }
                }
                if let Some(ref fc) = gd.serif {
                    push(fc);
                }
                Some(out)
            }
            "sans-serif" => {
                #[cfg(target_os = "macos")]
                {
                    for f in ["helvetica", "helvetica neue", "arial", "liberation sans", "noto sans", "dejavu sans"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["arial", "liberation sans", "arimo", "noto sans", "dejavu sans", "freesans"] {
                        push(f);
                    }
                }
                if let Some(ref fc) = gd.sans_serif {
                    push(fc);
                }
                Some(out)
            }
            "monospace" => {
                #[cfg(target_os = "macos")]
                {
                    for f in ["menlo", "monaco", "courier", "courier new", "dejavu sans mono", "liberation mono"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["dejavu sans mono", "liberation mono", "noto sans mono", "ubuntu sans mono", "freemono"] {
                        push(f);
                    }
                    if let Some(ref fc) = gd.monospace {
                        push(fc);
                    }
                }
                Some(out)
            }
            "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => {
                #[cfg(target_os = "macos")]
                {
                    for f in [".sf ns", "system font", "sf pro text", "sf pro", "helvetica neue", "helvetica", "arial", "dejavu sans"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["noto sans", "ubuntu sans", "ubuntu", "cantarell", "dejavu sans", "liberation sans"] {
                        push(f);
                    }
                    if let Some(ref fc) = gd.sans_serif {
                        push(fc);
                    }
                }
                Some(out)
            }
            "ui-serif" => {
                #[cfg(target_os = "macos")]
                {
                    for f in [".new york", "new york", "times", "georgia", "noto serif"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["noto serif", "dejavu serif", "liberation serif", "freeserif"] {
                        push(f);
                    }
                    if let Some(ref fc) = gd.serif {
                        push(fc);
                    }
                }
                Some(out)
            }
            "ui-monospace" => {
                #[cfg(target_os = "macos")]
                {
                    for f in [".sf ns mono", "sf mono", "menlo", "monaco", "courier"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["dejavu sans mono", "ubuntu sans mono", "noto sans mono", "liberation mono"] {
                        push(f);
                    }
                    if let Some(ref fc) = gd.monospace {
                        push(fc);
                    }
                }
                Some(out)
            }
            "ui-rounded" => {
                #[cfg(target_os = "macos")]
                {
                    for f in [".sf ns rounded", "sf pro rounded", ".sf ns", "helvetica neue"] {
                        push(f);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    for f in ["ubuntu sans", "ubuntu", "noto sans", "dejavu sans", "liberation sans"] {
                        push(f);
                    }
                }
                Some(out)
            }
            "cursive" => {
                if let Some(ref fc) = gd.cursive {
                    push(fc);
                }
                for f in ["apple chancery", "comic sans ms", "z003", "urw chancery l", "dejavu serif"] {
                    push(f);
                }
                Some(out)
            }
            "fantasy" => {
                if let Some(ref fc) = gd.fantasy {
                    push(fc);
                }
                for f in ["papyrus", "impact", "noto sans", "dejavu sans"] {
                    push(f);
                }
                Some(out)
            }
            "emoji" => {
                for f in ["noto color emoji", "apple color emoji", "segoe ui emoji", "twemoji mozilla", "dejavu sans"] {
                    push(f);
                }
                Some(out)
            }
            "math" => {
                for f in ["noto sans math", "stix two math", "cambria math", "apple symbols", "dejavu sans"] {
                    push(f);
                }
                Some(out)
            }
            _ => None,
        }
    }

    fn match_exact_family(&self, norm_name: &str, spec: &FontSpec) -> Option<FontInstance> {
        let candidates: Vec<FaceRecord> = {
            let state = self.state.read().unwrap_or_else(|e| e.into_inner());
            let ids = state.family_index.get(norm_name)?;
            ids.iter()
                .filter_map(|&id| state.faces.get(id as usize).cloned())
                .collect()
        };
        if candidates.is_empty() {
            return None;
        }

        // If any web font exists for this family, match among web fonts first (CSS @font-face priority).
        let has_web = candidates.iter().any(|c| c.is_web);
        let pool: Vec<&FaceRecord> = if has_web {
            candidates.iter().filter(|c| c.is_web).collect()
        } else {
            candidates.iter().collect()
        };

        let req_weight = spec.weight.clamp(1, 1000);
        let mut best: Option<(Score, &FaceRecord, FaceAxes)> = None;

        for rec in pool {
            let axes = self.axes_for_record(rec);
            let score = score_face(rec, &axes, req_weight, spec.italic);
            if best.as_ref().is_none_or(|(b, _, _)| score < *b) {
                best = Some((score, rec, axes));
            }
        }

        let (_, chosen, axes) = best?;
        self.instantiate_face_with_axes(chosen, &axes, spec)
    }

    fn axes_for_record(&self, rec: &FaceRecord) -> FaceAxes {
        {
            let cache = self.face_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(&axes) = cache.axes_cache.get(&rec.id) {
                return axes;
            }
        }
        // Only load from disk during family scoring if the face might be variable
        // (filename has '[' or is a web font or macOS .SF NS / NewYork variable font).
        if rec.maybe_variable || rec.is_web {
            if let Some(loaded) = self.load_face(rec.id) {
                return loaded.axes;
            }
        }
        FaceAxes::default()
    }

    fn instantiate_face(&self, face_id: u32, spec: &FontSpec) -> Option<FontInstance> {
        let rec = {
            let state = self.state.read().unwrap_or_else(|e| e.into_inner());
            state.faces.get(face_id as usize)?.clone()
        };
        let axes = self.axes_for_record(&rec);
        self.instantiate_face_with_axes(&rec, &axes, spec)
    }

    fn instantiate_face_with_axes(
        &self,
        rec: &FaceRecord,
        axes: &FaceAxes,
        spec: &FontSpec,
    ) -> Option<FontInstance> {
        let req_weight = spec.weight.clamp(1, 1000) as f32;
        let size = if spec.size.is_finite() && spec.size > 0.0 {
            spec.size.clamp(0.5, 4096.0)
        } else {
            16.0
        };

        let mut variations: Vec<(Tag, f32)> = Vec::new();
        let mut wght_q = i32::MIN;
        let mut ital_q = i32::MIN;
        let mut slnt_q = i32::MIN;
        let mut opsz_q = i32::MIN;

        let effective_weight = if let Some(w) = axes.wght {
            let target = req_weight.clamp(w.min, w.max);
            if (target - w.default).abs() > 0.01 {
                variations.push((TAG_WGHT, target));
                wght_q = (target * 16.0).round() as i32;
            }
            target
        } else {
            rec.weight as f32
        };

        let mut has_italic_variation = false;
        if let Some(ital) = axes.ital {
            let target = (if spec.italic { 1.0_f32 } else { 0.0_f32 }).clamp(ital.min, ital.max);
            if (target - ital.default).abs() > 0.01 {
                variations.push((TAG_ITAL, target));
                ital_q = (target * 16.0).round() as i32;
            }
            if spec.italic && target >= 0.5 {
                has_italic_variation = true;
            }
        }
        if let Some(slnt) = axes.slnt {
            let target = if spec.italic && !has_italic_variation {
                (-12.0_f32).clamp(slnt.min, slnt.max)
            } else {
                0.0_f32.clamp(slnt.min, slnt.max)
            };
            if (target - slnt.default).abs() > 0.01 {
                variations.push((TAG_SLNT, target));
                slnt_q = (target * 16.0).round() as i32;
            }
            if spec.italic && target.abs() >= 1.0 {
                has_italic_variation = true;
            }
        }
        if let Some(opsz) = axes.opsz {
            let target = size.clamp(opsz.min, opsz.max);
            if (target - opsz.default).abs() > 0.05 {
                variations.push((TAG_OPSZ, target));
                opsz_q = (target * 4.0).round() as i32;
            }
        }

        let is_color = rec.is_color_hint;
        let synth_bold = !is_color
            && spec.weight >= 600
            && effective_weight <= 500.0
            && (req_weight - effective_weight) >= 150.0;
        let synth_italic =
            !is_color && spec.italic && rec.style == FaceStyle::Normal && !has_italic_variation;

        let key = FontInstanceKey {
            face_id: rec.id,
            wght_q,
            ital_q,
            slnt_q,
            opsz_q,
            synth_bold,
            synth_italic,
        };

        {
            let table = self.instances.read().unwrap_or_else(|e| e.into_inner());
            if let Some(&id) = table.map.get(&key) {
                return table.list.get(id as usize).cloned();
            }
        }

        let mut table = self.instances.write().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = table.map.get(&key) {
            return table.list.get(id as usize).cloned();
        }
        let id = table.list.len() as u32;
        let inst = FontInstance {
            id,
            face_id: rec.id,
            variations,
            synth_bold,
            synth_italic,
        };
        table.list.push(inst.clone());
        table.map.insert(key, id);
        Some(inst)
    }

    pub(crate) fn face_count(&self) -> usize {
        self.state.read().unwrap_or_else(|e| e.into_inner()).faces.len()
    }

    pub(crate) fn has_exact_family(&self, family: &str) -> bool {
        let norm = normalize_family_name(family);
        if norm.is_empty() {
            return false;
        }
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        state.family_index.contains_key(&norm)
    }
}

/// Lower tuples sort better (CSS Fonts Level 4 Section 5.2 style -> stretch -> weight).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Score {
    style_rank: u8,
    stretch_dist: u16,
    weight_rank: u8,
    weight_dist: u16,
}

fn score_face(rec: &FaceRecord, axes: &FaceAxes, req_weight: u16, req_italic: bool) -> Score {
    let has_ital_axis = axes.ital.is_some_and(|a| a.max >= 0.5)
        || axes.slnt.is_some_and(|a| a.min <= -1.0 || a.max >= 1.0);

    let style_rank = if req_italic {
        match rec.style {
            FaceStyle::Italic => 0,
            FaceStyle::Oblique => 1,
            FaceStyle::Normal if has_ital_axis => 1,
            FaceStyle::Normal => 2,
        }
    } else {
        match rec.style {
            FaceStyle::Normal => 0,
            FaceStyle::Oblique => 1,
            FaceStyle::Italic => 2,
        }
    };

    let stretch_dist = rec.stretch.abs_diff(5);

    // Variable wght axis covering requested weight achieves exact weight match.
    if let Some(w) = axes.wght {
        let req = req_weight as f32;
        if req >= w.min && req <= w.max {
            return Score {
                style_rank,
                stretch_dist,
                weight_rank: 0,
                weight_dist: 0,
            };
        }
        let clamped = req.clamp(w.min, w.max).round() as u16;
        let (wr, wd) = css4_weight_score(clamped, req_weight);
        return Score {
            style_rank,
            stretch_dist,
            weight_rank: wr,
            weight_dist: wd,
        };
    }

    let (weight_rank, weight_dist) = css4_weight_score(rec.weight, req_weight);
    Score {
        style_rank,
        stretch_dist,
        weight_rank,
        weight_dist,
    }
}

/// Exact CSS Fonts Level 4 weight matching preference order.
fn css4_weight_score(cand: u16, req: u16) -> (u8, u16) {
    if cand == req {
        return (0, 0);
    }
    if (400..=500).contains(&req) {
        if cand >= req && cand <= 500 {
            (1, cand - req)
        } else if cand < req {
            (2, req - cand)
        } else {
            (3, cand - req)
        }
    } else if req < 400 {
        if cand <= req {
            (1, req - cand)
        } else {
            (2, cand - req)
        }
    } else if cand >= req {
        (1, cand - req)
    } else {
        (2, req - cand)
    }
}

fn discover_system_fonts(state: &mut CatalogState) {
    let mut db = Database::new();
    db.load_system_fonts();

    #[cfg(target_os = "macos")]
    {
        let supplemental = std::path::Path::new("/System/Library/Fonts/Supplemental");
        if supplemental.exists() {
            db.load_fonts_dir(supplemental);
        }
    }

    // Read Fontconfig / platform generic defaults discovered by fontdb.
    let grab = |fam: Family<'_>| -> Option<String> {
        let s = db.family_name(&fam);
        if s.is_empty() {
            None
        } else {
            Some(s.to_owned())
        }
    };
    state.generic_defaults = GenericDefaults {
        serif: grab(Family::Serif),
        sans_serif: grab(Family::SansSerif),
        monospace: grab(Family::Monospace),
        cursive: grab(Family::Cursive),
        fantasy: grab(Family::Fantasy),
    };

    let mut seen_file_index: HashSet<(PathBuf, u32)> = HashSet::new();

    for face in db.faces() {
        let (source, path_hint) = match &face.source {
            DbSource::File(p) => {
                if !seen_file_index.insert((p.clone(), face.index)) {
                    continue;
                }
                (FaceDataSource::SystemFile(p.clone()), Some(p.as_path()))
            }
            DbSource::Binary(b) => (FaceDataSource::SystemBinary(b.clone()), None),
            DbSource::SharedFile(p, b) => {
                if !seen_file_index.insert((p.clone(), face.index)) {
                    continue;
                }
                (FaceDataSource::SystemBinary(b.clone()), Some(p.as_path()))
            }
        };

        let style = match face.style {
            DbStyle::Normal => FaceStyle::Normal,
            DbStyle::Italic => FaceStyle::Italic,
            DbStyle::Oblique => FaceStyle::Oblique,
        };

        let fam_names: Vec<String> = face
            .families
            .iter()
            .map(|(name, _)| normalize_family_name(name))
            .filter(|n| !n.is_empty())
            .collect();
        if fam_names.is_empty() {
            continue;
        }

        let is_color_hint = fam_names
            .iter()
            .any(|f| f.contains("emoji") || f.contains("moji") || f.contains("color"));

        let maybe_variable = path_hint.is_some_and(|p| {
            let s = p.to_string_lossy();
            s.contains('[')
                || s.contains("Variable")
                || s.contains("VF")
                || s.ends_with("SFNS.ttf")
                || s.ends_with("SFNSItalic.ttf")
                || s.ends_with("SFNSMono.ttf")
                || s.ends_with("SFNSRounded.ttf")
                || s.ends_with("NewYork.ttf")
                || s.ends_with("NewYorkItalic.ttf")
        });

        let face_id = state.faces.len() as u32;
        state.faces.push(FaceRecord {
            id: face_id,
            weight: face.weight.0,
            style,
            stretch: face.stretch.to_number(),
            face_index: face.index,
            source,
            is_web: false,
            is_color_hint,
            maybe_variable,
        });

        let mut dedup = HashSet::new();
        for fam in fam_names {
            if dedup.insert(fam.clone()) {
                state.family_index.entry(fam).or_default().push(face_id);
            }
        }
    }
}

fn build_fallback_lists(state: &mut CatalogState) {
    let pick_family_faces = |state: &CatalogState, names: &[&str]| -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for name in names {
            let norm = normalize_family_name(name);
            if let Some(ids) = state.family_index.get(&norm) {
                // Prefer Regular/Normal faces first in fallback lists.
                let mut sorted = ids.clone();
                sorted.sort_by_key(|&id| {
                    let r = &state.faces[id as usize];
                    (
                        if r.style == FaceStyle::Normal { 0 } else { 1 },
                        r.weight.abs_diff(400),
                    )
                });
                for id in sorted {
                    if seen.insert(id) {
                        out.push(id);
                    }
                }
            }
        }
        out
    };

    state.emoji_faces = pick_family_faces(
        state,
        &[
            "noto color emoji",
            "apple color emoji",
            "segoe ui emoji",
            "twemoji mozilla",
            "openmoji",
            "noto emoji",
        ],
    );
    // Also add any other discovered face hinted as color emoji.
    for rec in &state.faces {
        if rec.is_color_hint && !state.emoji_faces.contains(&rec.id) {
            state.emoji_faces.push(rec.id);
        }
    }

    state.cjk_faces = pick_family_faces(
        state,
        &[
            "wenquanyi zen hei",
            "noto sans cjk jp",
            "noto sans cjk sc",
            "noto sans cjk tc",
            "noto sans cjk kr",
            "hiragino sans",
            "hiragino kaku gothic pron",
            "pingfang sc",
            "pingfang tc",
            "apple sd gothic neo",
            "ipapgothic",
            "ipagothic",
            "droid sans fallback",
            "arial unicode ms",
        ],
    );

    state.arabic_faces = pick_family_faces(
        state,
        &[
            "dejavu sans",
            "noto naskh arabic",
            "noto sans arabic",
            "geeza pro",
            "sf arabic",
            "freesans",
        ],
    );

    state.hebrew_faces = pick_family_faces(
        state,
        &[
            "liberation serif",
            "liberation sans",
            "noto sans hebrew",
            "noto serif hebrew",
            "dejavu sans",
            "arial hebrew",
            "sf hebrew",
        ],
    );

    state.general_fallback_faces = pick_family_faces(
        state,
        &[
            "noto sans",
            "dejavu sans",
            "liberation sans",
            "freesans",
            "noto sans symbols 2",
            "noto sans symbols",
            "noto sans math",
            "apple symbols",
            "droid sans fallback",
            "arial unicode ms",
        ],
    );
    if !state.general_fallback_faces.contains(&state.bundled_face_id) {
        state.general_fallback_faces.push(state.bundled_face_id);
    }
}

fn extract_axes(model: &ModelFont) -> FaceAxes {
    let mut axes = FaceAxes::default();
    for axis in model.axes().iter() {
        let range = AxisRange {
            min: axis.min_value(),
            default: axis.default_value(),
            max: axis.max_value(),
        };
        if range.max <= range.min {
            continue;
        }
        match axis.tag() {
            TAG_WGHT => axes.wght = Some(range),
            TAG_ITAL => axes.ital = Some(range),
            TAG_SLNT => axes.slnt = Some(range),
            TAG_WDTH => axes.wdth = Some(range),
            TAG_OPSZ => axes.opsz = Some(range),
            _ => {}
        }
    }
    axes
}

/// Extracts line metrics matching Blink/Chrome on Linux & macOS:
/// OS/2 Typo metrics when `USE_TYPO_METRICS` (bit 7) is set, otherwise `hhea`, otherwise OS/2 Win.
fn extract_metrics_and_color(bytes: &[u8], face_index: u32) -> Option<(RawMetrics, bool)> {
    let font = FontRef::from_index(bytes, face_index).ok()?;
    let upem = font.head().ok()?.units_per_em() as f32;
    if upem <= 0.0 {
        return None;
    }

    let has_color = font.colr().is_ok() || font.cbdt().is_ok() || font.sbix().is_ok();

    if let Ok(os2) = font.os2() {
        let use_typo = os2.fs_selection().contains(SelectionFlags::USE_TYPO_METRICS);
        let typo_asc = os2.s_typo_ascender() as f32;
        let typo_desc = -(os2.s_typo_descender() as f32);
        let typo_gap = (os2.s_typo_line_gap() as f32).max(0.0);
        if use_typo && (typo_asc + typo_desc) > 0.0 {
            return Some((
                RawMetrics {
                    upem,
                    ascent: typo_asc,
                    descent: typo_desc,
                    line_gap: typo_gap,
                },
                has_color,
            ));
        }
    }

    if let Ok(hhea) = font.hhea() {
        let asc = hhea.ascender().to_i16() as f32;
        let desc = -(hhea.descender().to_i16() as f32);
        let gap = (hhea.line_gap().to_i16() as f32).max(0.0);
        if asc != 0.0 || desc != 0.0 {
            return Some((
                RawMetrics {
                    upem,
                    ascent: asc,
                    descent: desc,
                    line_gap: gap,
                },
                has_color,
            ));
        }
    }

    if let Ok(os2) = font.os2() {
        let win_asc = os2.us_win_ascent() as f32;
        let win_desc = os2.us_win_descent() as f32;
        if win_asc > 0.0 || win_desc > 0.0 {
            return Some((
                RawMetrics {
                    upem,
                    ascent: win_asc,
                    descent: win_desc,
                    line_gap: 0.0,
                },
                has_color,
            ));
        }
    }

    Some((
        RawMetrics {
            upem,
            ascent: upem * 0.8,
            descent: upem * 0.2,
            line_gap: 0.0,
        },
        has_color,
    ))
}

pub(crate) fn normalize_family_name(name: &str) -> String {
    let trimmed = name.trim();
    let unquoted = if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    unquoted.trim().to_ascii_lowercase()
}

fn metric_compatible_aliases(norm_name: &str) -> Option<&'static [&'static str]> {
    let list: &'static [&'static str] = match norm_name {
        "arial" => &[
            "Liberation Sans",
            "Arimo",
            "Nimbus Sans",
            "Helvetica Neue",
            "Helvetica",
            "FreeSans",
            "Noto Sans",
            "DejaVu Sans",
        ],
        "arial narrow" => &["Liberation Sans Narrow", "Liberation Sans", "Arimo"],
        "helvetica" => &[
            "Liberation Sans",
            "Arimo",
            "Nimbus Sans",
            "Helvetica Neue",
            "FreeSans",
            "Noto Sans",
        ],
        "helvetica neue" => &[
            "Helvetica",
            "Liberation Sans",
            "Arimo",
            "Nimbus Sans",
            "Noto Sans",
        ],
        "times new roman" => &[
            "Liberation Serif",
            "Tinos",
            "Nimbus Roman",
            "Times",
            "FreeSerif",
            "Noto Serif",
            "DejaVu Serif",
        ],
        "times" => &[
            "Liberation Serif",
            "Tinos",
            "Nimbus Roman",
            "Times New Roman",
            "FreeSerif",
            "Noto Serif",
        ],
        "courier new" => &[
            "Liberation Mono",
            "Cousine",
            "Nimbus Mono PS",
            "Courier",
            "FreeMono",
            "DejaVu Sans Mono",
        ],
        "courier" => &[
            "Liberation Mono",
            "Cousine",
            "Nimbus Mono PS",
            "Courier New",
            "FreeMono",
            "DejaVu Sans Mono",
        ],
        "georgia" => &["Gelasio", "Liberation Serif", "Noto Serif", "DejaVu Serif"],
        "verdana" => &["DejaVu Sans", "Liberation Sans", "Noto Sans"],
        "tahoma" => &["DejaVu Sans", "Liberation Sans", "Noto Sans"],
        "trebuchet ms" => &["Fira Sans", "Liberation Sans", "Noto Sans", "DejaVu Sans"],
        "calibri" => &["Carlito", "Liberation Sans", "Noto Sans"],
        "cambria" => &["Caladea", "Liberation Serif", "Noto Serif"],
        "consolas" => &["Inconsolata", "Liberation Mono", "DejaVu Sans Mono"],
        "palatino" | "palatino linotype" | "book antiqua" => &[
            "P052",
            "URW Palladio L",
            "TeX Gyre Pagella",
            "Liberation Serif",
            "Noto Serif",
        ],
        "century schoolbook" => &["C059", "Liberation Serif", "Noto Serif"],
        "bookman" | "bookman old style" => &["URW Bookman", "Liberation Serif", "Noto Serif"],
        "garamond" => &["EB Garamond", "Liberation Serif", "Noto Serif"],
        "menlo" | "monaco" | "sf mono" | "sfmono-regular" => &[
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Noto Sans Mono",
            "Ubuntu Sans Mono",
        ],
        "segoe ui" | "roboto" | "inter" | "san francisco" | "sf pro" | "sf pro text"
        | "sf pro display" => &[
            "Noto Sans",
            "Ubuntu Sans",
            "Ubuntu",
            "Liberation Sans",
            "DejaVu Sans",
        ],
        "comic sans ms" => &["Comic Neue", "Z003", "DejaVu Sans"],
        "impact" => &["Anton", "Oswald", "Liberation Sans", "Noto Sans"],
        "symbol" => &["Standard Symbols PS", "Noto Sans Symbols", "DejaVu Sans"],
        "apple color emoji" | "segoe ui emoji" | "twemoji mozilla" => &[
            "Noto Color Emoji",
            "Apple Color Emoji",
            "Segoe UI Emoji",
        ],
        _ => return None,
    };
    Some(list)
}

fn is_cjk(cp: u32) -> bool {
    matches!(
        cp,
        0x2E80..=0x2FFF
            | 0x3000..=0x30FF
            | 0x3130..=0x318F
            | 0x31F0..=0x31FF
            | 0x3200..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x2FA1F
    )
}

fn is_arabic(cp: u32) -> bool {
    matches!(
        cp,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
    )
}

fn is_hebrew(cp: u32) -> bool {
    matches!(cp, 0x0590..=0x05FF | 0xFB1D..=0xFB4F)
}

pub(crate) fn is_emoji_codepoint(cp: u32) -> bool {
    matches!(
        cp,
        0x1F300..=0x1F5FF
            | 0x1F600..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F700..=0x1F77F
            | 0x1F780..=0x1F7FF
            | 0x1F800..=0x1F8FF
            | 0x1F900..=0x1F9FF
            | 0x1FA00..=0x1FAFF
            | 0x1F1E6..=0x1F1FF
            | 0x231A..=0x231B
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
    )
}

pub(crate) fn is_default_emoji_presentation(cp: u32) -> bool {
    matches!(
        cp,
        0x1F300..=0x1F5FF
            | 0x1F600..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1F9FF
            | 0x1FA00..=0x1FAFF
            | 0x1F1E6..=0x1F1FF
            | 0x231A..=0x231B
            | 0x23E9..=0x23EC
            | 0x23F0
            | 0x23F3
            | 0x25FD..=0x25FE
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267F
            | 0x2693
            | 0x26A1
            | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE
            | 0x26C4..=0x26C5
            | 0x26CE
            | 0x26D4
            | 0x26EA
            | 0x26F2..=0x26F3
            | 0x26F5
            | 0x26FA
            | 0x26FD
            | 0x2705
            | 0x270A..=0x270B
            | 0x2728
            | 0x274C
            | 0x274E
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27B0
            | 0x27BF
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
    )
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    #[test]
    fn coverage_matches_the_real_charmap_including_range_edges() {
        let catalog = Catalog::new(false);
        let face = catalog.load_face(0).unwrap();
        let coverage = FaceCoverage::build(&face).unwrap();
        assert!(!coverage.ranges.is_empty());
        for (cp, _) in face.model.charmap().unicodes() {
            if let Some(ch) = char::from_u32(cp) {
                assert!(coverage.includes(ch), "missing U+{cp:04X}");
            }
        }
        for &(first, last) in coverage.ranges.iter() {
            for cp in [first.saturating_sub(1), first, last, last + 1] {
                if let Some(ch) = char::from_u32(cp) {
                    assert_eq!(coverage.includes(ch), face.has_glyph(ch), "wrong U+{cp:04X}");
                }
            }
        }
    }

    #[test]
    fn known_misses_do_not_reload_evicted_fonts_and_hits_still_check_the_face() {
        let catalog = Catalog::new(false);
        // Let the bundled test font exercise the evictable system-font path.
        catalog.face_cache.lock().unwrap().pinned.remove(&0);
        let missing = char::MAX;
        assert!(!catalog.fallback_covers(0, missing, None));
        {
            let mut cache = catalog.face_cache.lock().unwrap();
            assert!(cache.coverage[&0].is_some());
            assert!(cache.coverage_bytes <= MAX_COVERAGE_BYTES);
            cache.system_lru.clear();
            cache.system_bytes = 0;
        }
        assert!(!catalog.fallback_covers(0, missing, None));
        assert!(!catalog.fallback_covers(0, 'A', Some(true)));
        assert!(catalog.face_cache.lock().unwrap().system_lru.is_empty());
        assert!(catalog.fallback_covers(0, 'A', Some(false)));
        assert_eq!(catalog.face_cache.lock().unwrap().system_lru.len(), 1);
    }

    #[test]
    fn a_missing_codepoint_does_not_exclude_its_neighbor_and_registration_invalidates_choices() {
        let catalog = Catalog::new(false);
        {
            let mut cache = catalog.face_cache.lock().unwrap();
            cache.fallback.put(('a', false), None);
            assert!(cache.fallback.get(&('b', false)).is_none());
            assert!(cache.fallback.get(&('a', true)).is_none());
        }
        catalog.add_web_font("New Family", 400, false, BUNDLED_FALLBACK_TTF.to_vec()).unwrap();
        let cache = catalog.face_cache.lock().unwrap();
        assert!(cache.fallback.is_empty());
        assert!(cache.generation > 0);
    }
}
