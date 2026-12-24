use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use hikari_seams::{
    GlyphOutlinePort, GlyphStyle, TextExtents, TextMeasurePort, TextMeasureStyle, TextOutline,
};

use crate::sfnt::{face_covers_all, has_glyph, has_symbol_cmap, measure_face_extents};
use crate::text_outline::{FaceBytes, missing_characters, outline_face_text};

/// Preview descriptor for displaying a family in the font list in its own face.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontFacePreview {
    pub family: String,
    pub sample: String,
}

/// Source providing font face bytes and optional script sample strings to [`FontFaces`].
pub trait FontPreviewSource {
    /// Returns `(bytes, face_index)` for `family` if the family is available.
    fn lookup_face(&self, family: &str) -> Option<(Arc<[u8]>, u32)>;

    /// Returns a non-Latin sample string if the font advertises a non-Latin writing system.
    fn non_latin_sample(&self, _family: &str) -> Option<String> {
        None
    }

    /// Returns `true` when the font declares Symbol as its only writing system.
    fn is_symbol_only(&self, _family: &str) -> bool {
        false
    }
}

/// Cached resolver deciding whether each font family renders its own name, a sample, or falls back to the UI font.
pub struct FontFaces {
    cache: HashMap<String, FontFacePreview>,
    revision: u64,
}

impl Default for FontFaces {
    fn default() -> Self {
        Self::new()
    }
}

impl FontFaces {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
            revision: 0,
        }
    }

    pub fn lookups(&self) -> usize {
        self.cache.len()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Clears all cached preview lookups and advances `revision`.
    pub fn forget(&mut self) {
        self.cache.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Returns the cached [`FontFacePreview`] for `family`, inspecting its cmap on cache miss.
    pub fn face(&mut self, family: &str, source: &dyn FontPreviewSource) -> FontFacePreview {
        if let Some(found) = self.cache.get(family) {
            return found.clone();
        }
        let mut out = FontFacePreview::default();
        if !family.is_empty()
            && let Some((bytes, index)) = source.lookup_face(family)
        {
            let symbol = has_symbol_cmap(&bytes, index) || source.is_symbol_only(family);
            let draws_name = !symbol && family.chars().all(|ch| has_glyph(&bytes, index, ch));
            if symbol {
                if has_glyph(&bytes, index, 'A') {
                    out.sample = "AaBbYyZz".to_owned();
                }
            } else if !draws_name && let Some(sample) = source.non_latin_sample(family) {
                out.sample = sample;
            }
            if draws_name || !out.sample.is_empty() {
                out.family = family.to_owned();
            }
        }
        self.cache.insert(family.to_owned(), out.clone());
        out
    }
}

static SUBTITLE_FONTS_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Advances the global subtitle font generation, invalidating shared text measurement caches.
pub fn reload_subtitle_fonts() -> u64 {
    SUBTITLE_FONTS_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
}

/// Returns the current global subtitle font generation.
pub fn subtitle_fonts_generation() -> u64 {
    SUBTITLE_FONTS_GENERATION.load(Ordering::Acquire)
}

struct FnvHasher(u64);

impl Default for FnvHasher {
    #[inline]
    fn default() -> Self {
        Self(0xcbf29ce484222325)
    }
}

impl Hasher for FnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut hash = self.0;
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        self.0 = hash;
    }
}

type FastTextMap = HashMap<String, Option<UnscaledExtents>, BuildHasherDefault<FnvHasher>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct UnscaledStyleKey {
    family: String,
    font_size_bits: u64,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
    spacing_bits: u64,
    encoding: i32,
}

impl UnscaledStyleKey {
    fn from_style(style: &TextMeasureStyle) -> Self {
        Self {
            family: style.font_family.clone(),
            font_size_bits: style.font_size.to_bits(),
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strikeout: style.strikeout,
            spacing_bits: style.spacing.to_bits(),
            encoding: style.encoding,
        }
    }

    #[inline]
    fn matches(&self, style: &TextMeasureStyle) -> bool {
        self.font_size_bits == style.font_size.to_bits()
            && self.bold == style.bold
            && self.italic == style.italic
            && self.underline == style.underline
            && self.strikeout == style.strikeout
            && self.spacing_bits == style.spacing.to_bits()
            && self.encoding == style.encoding
            && self.family == style.font_family
    }
}

struct StyleCacheBucket {
    key: UnscaledStyleKey,
    texts: FastTextMap,
}

#[derive(Clone, Copy, Debug)]
struct UnscaledExtents {
    width: f64,
    height: f64,
    descent: f64,
    ext_lead: f64,
}

#[inline]
fn scale_extents(base: UnscaledExtents, sx: f32, sy: f32) -> TextExtents {
    TextExtents {
        width: (sx * (base.width as f32)) as f64,
        height: (sy * (base.height as f32)) as f64,
        descent: (sy * (base.descent as f32)) as f64,
        ext_lead: (sy * (base.ext_lead as f32)) as f64,
    }
}

/// Face lookup callback resolving a [`GlyphStyle`] to SFNT bytes and face index.
pub type GlyphFaceLookup = Arc<dyn Fn(&GlyphStyle) -> Option<FaceBytes> + Send + Sync>;

/// Finds the faces that the renderer draws characters with that the style's own face lacks.
pub type FallbackFaceLookup =
    Arc<dyn Fn(&GlyphStyle, &str) -> Vec<(char, FaceBytes)> + Send + Sync>;

const MAX_OPEN_OUTLINE_FACES: usize = 32;

type OutlineKey = (String, bool, bool);

#[derive(Clone)]
struct OutlineFaces {
    base: FaceBytes,
    fallback: Arc<HashMap<char, Option<FaceBytes>>>,
}

struct OutlineFaceCache {
    generation: u64,
    lru: Vec<(OutlineKey, OutlineFaces)>,
}

impl OutlineFaceCache {
    fn advance_to(&mut self, generation: u64) {
        if self.generation < generation {
            self.lru.clear();
            self.generation = generation;
        }
    }
}

/// Pure-Rust SFNT text outliner implementing [`hikari_seams::GlyphOutlinePort`].
///
/// Holds a bounded LRU cache of at most 32 open faces, cleared automatically when
/// [`reload_subtitle_fonts`] advances or [`Self::fonts_changed`] is called.
pub struct SfntGlyphOutlinePort {
    lookup: GlyphFaceLookup,
    fallback: Option<FallbackFaceLookup>,
    cache: Mutex<OutlineFaceCache>,
}

impl SfntGlyphOutlinePort {
    pub fn new(lookup: impl Fn(&GlyphStyle) -> Option<FaceBytes> + Send + Sync + 'static) -> Self {
        Self {
            lookup: Arc::new(lookup),
            fallback: None,
            cache: Mutex::new(OutlineFaceCache {
                generation: subtitle_fonts_generation(),
                lru: Vec::new(),
            }),
        }
    }

    pub fn with_fallback(
        mut self,
        fallback: impl Fn(&GlyphStyle, &str) -> Vec<(char, FaceBytes)> + Send + Sync + 'static,
    ) -> Self {
        self.fallback = Some(Arc::new(fallback));
        self
    }

    pub fn open_faces(&self) -> usize {
        self.cache.lock().map(|g| g.lru.len()).unwrap_or(0)
    }

    pub fn fonts_changed(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            guard.lru.clear();
            guard.generation = subtitle_fonts_generation();
        }
    }

    fn known(&self, key: &OutlineKey, generation: u64) -> Option<OutlineFaces> {
        let mut cache = self.cache.lock().ok()?;
        cache.advance_to(generation);
        let known = cache.lru.iter().find(|(known, _)| known == key);
        known.map(|(_, faces)| faces.clone())
    }

    fn remember(&self, key: OutlineKey, generation: u64, faces: OutlineFaces) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        cache.advance_to(subtitle_fonts_generation());
        if cache.generation != generation {
            return;
        }
        cache.lru.retain(|(known, _)| *known != key);
        if cache.lru.len() >= MAX_OPEN_OUTLINE_FACES {
            cache.lru.remove(0);
        }
        cache.lru.push((key, faces));
    }

    fn add_fallbacks(&self, faces: &mut OutlineFaces, style: &GlyphStyle, text: &str) {
        let Some(lookup) = &self.fallback else {
            return;
        };
        let mut missing = missing_characters(&faces.base, text);
        missing.retain(|ch| !faces.fallback.contains_key(&ch));
        if missing.is_empty() {
            return;
        }
        let known = Arc::make_mut(&mut faces.fallback);
        known.extend(missing.chars().map(|ch| (ch, None)));
        let found = lookup(style, &missing);
        known.extend(found.into_iter().map(|(ch, face)| (ch, Some(face))));
    }
}

impl GlyphOutlinePort for SfntGlyphOutlinePort {
    fn outline(&self, style: &GlyphStyle, utf8: &str) -> Option<TextOutline> {
        let key = (style.family.to_lowercase(), style.bold, style.italic);
        let generation = subtitle_fonts_generation();
        let mut faces = match self.known(&key, generation) {
            Some(faces) => faces,
            None => OutlineFaces {
                base: (self.lookup)(style)?,
                fallback: Arc::default(),
            },
        };
        self.add_fallbacks(&mut faces, style, utf8);
        self.remember(key, generation, faces.clone());
        outline_face_text(&faces.base, &faces.fallback, style, utf8)
    }
}

/// Unscaled text shaping callback backing [`CachedTextMeasurePort`].
pub type TextShaper = Arc<dyn Fn(&TextMeasureStyle, &str) -> Option<TextExtents> + Send + Sync>;

type TextCoverage = Arc<dyn Fn(&TextMeasureStyle, &str) -> bool + Send + Sync>;

/// Shared cross-port text measurement cache implementing [`hikari_seams::TextMeasurePort`].
///
/// Caches unscaled metrics keyed by `(subtitle_fonts_generation, font properties, spacing, text)`
/// so changing `scale_x`/`scale_y` reuses the cached measurement without reshaping, and calling
/// [`reload_subtitle_fonts`] invalidates all ports immediately.
pub struct CachedTextMeasurePort {
    shaper: TextShaper,
    coverage: Option<TextCoverage>,
    cache: Arc<Mutex<MeasureCacheState>>,
}

struct MeasureCacheState {
    generation: u64,
    buckets: Vec<StyleCacheBucket>,
    total_entries: usize,
    shaped_calls: u64,
}

const MAX_MEASURE_CACHE_ENTRIES: usize = 8192;
const MAX_STYLE_BUCKETS: usize = 128;

impl MeasureCacheState {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            buckets: Vec::new(),
            total_entries: 0,
            shaped_calls: 0,
        }
    }

    fn clear_entries(&mut self, generation: u64) {
        self.buckets.clear();
        self.total_entries = 0;
        self.generation = generation;
    }

    #[inline]
    fn find_bucket_mut(&mut self, style: &TextMeasureStyle) -> Option<&mut StyleCacheBucket> {
        let idx = self.buckets.iter().position(|b| b.key.matches(style))?;
        if idx != 0 {
            self.buckets.swap(0, idx);
        }
        self.buckets.first_mut()
    }

    fn get_or_create_bucket_mut(&mut self, style: &TextMeasureStyle) -> &mut StyleCacheBucket {
        if let Some(idx) = self.buckets.iter().position(|b| b.key.matches(style)) {
            if idx != 0 {
                self.buckets.swap(0, idx);
            }
            return &mut self.buckets[0];
        }
        if self.buckets.len() >= MAX_STYLE_BUCKETS {
            self.buckets.clear();
            self.total_entries = 0;
        }
        self.buckets.push(StyleCacheBucket {
            key: UnscaledStyleKey::from_style(style),
            texts: HashMap::default(),
        });
        let last = self.buckets.len() - 1;
        if last != 0 {
            self.buckets.swap(0, last);
        }
        &mut self.buckets[0]
    }
}

fn global_measure_cache() -> &'static Arc<Mutex<MeasureCacheState>> {
    static CACHE: OnceLock<Arc<Mutex<MeasureCacheState>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Arc::new(Mutex::new(MeasureCacheState::new(
            subtitle_fonts_generation(),
        )))
    })
}

impl CachedTextMeasurePort {
    /// Creates a port sharing the process-wide text measurement cache, backed by an SFNT lookup callback.
    pub fn shared_with_faces(
        lookup: impl Fn(&TextMeasureStyle) -> Option<(Arc<[u8]>, u32)> + Send + Sync + 'static,
    ) -> Self {
        Self::with_faces(Arc::clone(global_measure_cache()), lookup)
    }

    /// As [`Self::shared_with_faces`], with a cache of its own, for faces that only this port has.
    pub fn isolated_with_faces(
        lookup: impl Fn(&TextMeasureStyle) -> Option<(Arc<[u8]>, u32)> + Send + Sync + 'static,
    ) -> Self {
        let generation = subtitle_fonts_generation();
        Self::with_faces(
            Arc::new(Mutex::new(MeasureCacheState::new(generation))),
            lookup,
        )
    }

    fn with_faces(
        cache: Arc<Mutex<MeasureCacheState>>,
        lookup: impl Fn(&TextMeasureStyle) -> Option<(Arc<[u8]>, u32)> + Send + Sync + 'static,
    ) -> Self {
        let lookup = Arc::new(lookup);
        let covered = Arc::clone(&lookup);
        let mut port = Self::with_cache(
            cache,
            Arc::new(move |style, text| {
                let (bytes, index) = lookup(style)?;
                measure_face_extents(&bytes, index, style, text)
            }),
        );
        port.coverage = Some(Arc::new(move |style, text| {
            let characters: Vec<char> = text.chars().collect();
            covered(style).is_some_and(|(bytes, index)| face_covers_all(&bytes, index, &characters))
        }));
        port
    }

    /// Creates a port backed by a custom unscaled shaper and an explicit cache instance.
    pub fn with_shaper(shaper: TextShaper) -> Self {
        Self::with_cache(Arc::clone(global_measure_cache()), shaper)
    }

    /// Creates a port with an isolated cache (useful for deterministic concurrent tests).
    pub fn isolated(shaper: TextShaper) -> Self {
        let cache = Arc::new(Mutex::new(MeasureCacheState::new(
            subtitle_fonts_generation(),
        )));
        Self::with_cache(cache, shaper)
    }

    fn with_cache(cache: Arc<Mutex<MeasureCacheState>>, shaper: TextShaper) -> Self {
        Self {
            shaper,
            coverage: None,
            cache,
        }
    }

    /// Clears the process-wide shared measurement cache and resets its shaped-call counter.
    pub fn clear_shared_cache() {
        if let Ok(mut guard) = global_measure_cache().lock() {
            guard.clear_entries(subtitle_fonts_generation());
            guard.shaped_calls = 0;
        }
    }

    /// Number of uncached shaping invocations recorded by this port's backing cache.
    pub fn shaped_calls(&self) -> u64 {
        self.cache.lock().map_or(0, |guard| guard.shaped_calls)
    }

    fn measure_unscaled(&self, style: &TextMeasureStyle, text: &str) -> Option<UnscaledExtents> {
        let generation = subtitle_fonts_generation();
        if let Ok(mut guard) = self.cache.lock() {
            if guard.generation != generation {
                guard.clear_entries(generation);
            }
            if let Some(bucket) = guard.find_bucket_mut(style)
                && let Some(hit) = bucket.texts.get(text)
            {
                return *hit;
            }
        }

        let mut unscaled_style = style.clone();
        unscaled_style.scale_x = 100.0;
        unscaled_style.scale_y = 100.0;
        let measured = (self.shaper)(&unscaled_style, text).map(|e| UnscaledExtents {
            width: e.width,
            height: e.height,
            descent: e.descent,
            ext_lead: e.ext_lead,
        });

        if let Ok(mut guard) = self.cache.lock() {
            if guard.generation != generation {
                guard.clear_entries(generation);
            }
            if guard.total_entries >= MAX_MEASURE_CACHE_ENTRIES {
                guard.clear_entries(generation);
            }
            let bucket = guard.get_or_create_bucket_mut(style);
            if let Some(hit) = bucket.texts.get(text) {
                return *hit;
            }
            bucket.texts.insert(text.to_owned(), measured);
            guard.total_entries += 1;
            guard.shaped_calls += 1;
        }

        measured
    }
}

impl TextMeasurePort for CachedTextMeasurePort {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let base = self.measure_unscaled(style, text)?;
        let sx = (style.scale_x / 100.0) as f32;
        let sy = (style.scale_y / 100.0) as f32;
        Some(scale_extents(base, sx, sy))
    }

    fn covers(&self, style: &TextMeasureStyle, text: &str) -> bool {
        self.coverage
            .as_ref()
            .is_none_or(|coverage| coverage(style, text))
    }

    fn measure_many(
        &self,
        style: &TextMeasureStyle,
        texts: &[&str],
        out: &mut Vec<Option<TextExtents>>,
    ) {
        out.clear();
        out.reserve(texts.len());
        if texts.is_empty() {
            return;
        }

        let sx = (style.scale_x / 100.0) as f32;
        let sy = (style.scale_y / 100.0) as f32;
        let generation = subtitle_fonts_generation();
        let mut misses: Vec<(usize, &str)> = Vec::new();

        if let Ok(mut guard) = self.cache.lock() {
            if guard.generation != generation {
                guard.clear_entries(generation);
            }
            if let Some(bucket) = guard.find_bucket_mut(style) {
                for (index, &text) in texts.iter().enumerate() {
                    if let Some(hit) = bucket.texts.get(text) {
                        out.push(hit.map(|base| scale_extents(base, sx, sy)));
                    } else {
                        out.push(None);
                        misses.push((index, text));
                    }
                }
            } else {
                out.resize(texts.len(), None);
                misses.extend(texts.iter().copied().enumerate());
            }
        } else {
            out.resize(texts.len(), None);
            misses.extend(texts.iter().copied().enumerate());
        }

        if misses.is_empty() {
            return;
        }

        let mut unscaled_style = style.clone();
        unscaled_style.scale_x = 100.0;
        unscaled_style.scale_y = 100.0;

        let mut computed: Vec<(usize, &str, Option<UnscaledExtents>)> =
            Vec::with_capacity(misses.len());
        let mut batch_seen: FastTextMap = HashMap::default();
        for (index, text) in misses {
            let measured = if let Some(cached) = batch_seen.get(text) {
                *cached
            } else {
                let value = (self.shaper)(&unscaled_style, text).map(|e| UnscaledExtents {
                    width: e.width,
                    height: e.height,
                    descent: e.descent,
                    ext_lead: e.ext_lead,
                });
                batch_seen.insert(text.to_owned(), value);
                value
            };
            out[index] = measured.map(|base| scale_extents(base, sx, sy));
            computed.push((index, text, measured));
        }

        if let Ok(mut guard) = self.cache.lock() {
            if guard.generation != generation {
                guard.clear_entries(generation);
            }
            if guard.total_entries.saturating_add(computed.len()) >= MAX_MEASURE_CACHE_ENTRIES {
                guard.clear_entries(generation);
            }
            let mut inserted = 0usize;
            {
                let bucket = guard.get_or_create_bucket_mut(style);
                for (index, text, measured) in computed {
                    if let Some(hit) = bucket.texts.get(text) {
                        out[index] = hit.map(|base| scale_extents(base, sx, sy));
                    } else {
                        bucket.texts.insert(text.to_owned(), measured);
                        inserted += 1;
                    }
                }
            }
            guard.total_entries += inserted;
            guard.shaped_calls += inserted as u64;
        }
    }
}
