#[cfg(feature = "vcpkg")]
mod ass_ffi;
#[cfg(all(feature = "vcpkg", windows))]
mod dwrite;
#[cfg(feature = "vcpkg")]
mod engine;
#[cfg(all(feature = "vcpkg", not(windows)))]
mod fontconfig;
#[cfg(feature = "vcpkg")]
mod subset;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Mutex};

use hikari_fonts::subset::SubsetNames;
use hikari_fonts::{
    CachedTextMeasurePort, FaceListProgress, FontCollection, FontError, FontReport, FontRequest,
    FontServiceEnvironment, FontServicePort, ReimportCheck, SfntGlyphOutlinePort, SystemFace,
    face_covers_all, fallback_faces, read_font_file, reload_subtitle_fonts,
    subtitle_fonts_generation,
};
use hikari_seams::{FontFaceInfo, FontQuery, FontResolver, GlyphStyle, TextMeasureStyle};

/// Returns `true` when `hikari-font-sys` was compiled with vcpkg libass + platform font provider support.
pub const fn is_vcpkg_enabled() -> bool {
    cfg!(feature = "vcpkg")
}

/// L1 font resolution, enumeration, and renderer-verified collection service backed by libass and the OS font provider.
#[derive(Clone, Copy, Debug, Default)]
pub struct LibassFontService;

type CachedFaceLookup = Option<(Arc<[u8]>, u32)>;
type FaceLookupCache = HashMap<(String, bool, bool), CachedFaceLookup>;

const MAX_CACHED_FACES: usize = 1024;
const MAX_CACHED_FILES: usize = 256;

struct VersionedFaceCache {
    generation: u64,
    faces: FaceLookupCache,
    files: HashMap<PathBuf, Arc<[u8]>>,
}

impl VersionedFaceCache {
    fn new() -> Self {
        Self {
            generation: subtitle_fonts_generation(),
            faces: HashMap::new(),
            files: HashMap::new(),
        }
    }

    fn advance_to(&mut self, generation: u64) {
        if generation > self.generation {
            self.faces.clear();
            self.files.clear();
            self.generation = generation;
        }
    }
}

impl LibassFontService {
    pub const fn new() -> Self {
        Self
    }

    fn resolve_face_file(&self, family: &str, bold: bool, italic: bool) -> Option<(PathBuf, u32)> {
        let query = FontQuery {
            family: family.to_owned(),
            weight: if bold { 700 } else { 400 },
            italic,
        };
        if let Some(info) = FontResolver::resolve(self, &query)
            && let Some(path) = info.path
        {
            return Some((path, info.face_index));
        }
        #[cfg(all(feature = "vcpkg", not(windows)))]
        {
            fontconfig::match_face(family, bold, italic)
        }
        #[cfg(not(all(feature = "vcpkg", not(windows))))]
        {
            self.system_faces()
                .into_iter()
                .find(|face| !face.path.is_empty())
                .map(|face| (PathBuf::from(face.path), face.index.max(0) as u32))
        }
    }

    fn load_cached_face(
        &self,
        cache: &Mutex<VersionedFaceCache>,
        family: &str,
        bold: bool,
        italic: bool,
    ) -> CachedFaceLookup {
        let generation = subtitle_fonts_generation();
        let key = (family.to_owned(), bold, italic);
        if let Ok(mut guard) = cache.lock() {
            guard.advance_to(generation);
            if let Some(cached) = guard.faces.get(&key) {
                return cached.clone();
            }
        }
        let resolved = self
            .resolve_face_file(family, bold, italic)
            .and_then(|(path, index)| Some((Self::load_cached_file(cache, path)?, index)));
        if subtitle_fonts_generation() == generation
            && let Ok(mut guard) = cache.lock()
        {
            guard.advance_to(generation);
            if guard.generation == generation {
                if guard.faces.len() >= MAX_CACHED_FACES {
                    guard.faces.clear();
                }
                guard.faces.insert(key, resolved.clone());
            }
        }
        resolved
    }

    fn load_cached_file(cache: &Mutex<VersionedFaceCache>, path: PathBuf) -> Option<Arc<[u8]>> {
        let generation = subtitle_fonts_generation();
        if let Ok(mut guard) = cache.lock() {
            guard.advance_to(generation);
            if let Some(known) = guard.files.get(&path) {
                return Some(Arc::clone(known));
            }
        }
        let bytes: Arc<[u8]> = read_font_file(&path)?.into();
        if let Ok(mut guard) = cache.lock() {
            guard.advance_to(subtitle_fonts_generation());
            if guard.generation == generation {
                if guard.files.len() >= MAX_CACHED_FILES {
                    guard.files.clear();
                }
                guard.files.insert(path, Arc::clone(&bytes));
            }
        }
        Some(bytes)
    }

    /// Creates a [`CachedTextMeasurePort`] resolving system fonts through this service and caching file bytes per face.
    pub fn text_measure_port(&self) -> CachedTextMeasurePort {
        let service = *self;
        let cache = Mutex::new(VersionedFaceCache::new());
        CachedTextMeasurePort::shared_with_faces(move |style: &TextMeasureStyle| {
            service.load_cached_face(&cache, &style.font_family, style.bold, style.italic)
        })
    }

    /// Creates an [`SfntGlyphOutlinePort`] resolving system fonts through this service and caching file bytes per face.
    pub fn glyph_outline_port(&self) -> SfntGlyphOutlinePort {
        let service = *self;
        let cache = Arc::new(Mutex::new(VersionedFaceCache::new()));
        let files = Arc::clone(&cache);
        SfntGlyphOutlinePort::new(move |style: &GlyphStyle| {
            service.load_cached_face(&cache, &style.family, style.bold, style.italic)
        })
        .with_fallback(move |style, characters| {
            fallback_faces(
                &service,
                &FontServiceEnvironment::default(),
                (&style.family, style.bold, style.italic),
                characters,
                |face| {
                    let bytes = Self::load_cached_file(&files, PathBuf::from(&face.path))?;
                    Some((bytes, u32::try_from(face.face_index).ok()?))
                },
            )
        })
    }
}

impl FontServicePort for LibassFontService {
    fn resolve(
        &self,
        environment: &FontServiceEnvironment,
        requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        #[cfg(feature = "vcpkg")]
        {
            engine::resolve(environment, requests)
        }
        #[cfg(not(feature = "vcpkg"))]
        {
            let _ = (environment, requests);
            Err(FontError::RendererUnavailable)
        }
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        self.list_system_faces(None)
    }

    fn list_system_faces(&self, progress: Option<FaceListProgress<'_>>) -> Vec<SystemFace> {
        #[cfg(all(feature = "vcpkg", not(windows)))]
        {
            fontconfig::list_system_faces(progress)
        }
        #[cfg(all(feature = "vcpkg", windows))]
        {
            dwrite::list_system_faces(progress)
        }
        #[cfg(not(feature = "vcpkg"))]
        {
            let _ = progress;
            Vec::new()
        }
    }

    fn faces_cover(
        &self,
        faces: &[SystemFace],
        environment: &FontServiceEnvironment,
        characters: &[char],
    ) -> Vec<bool> {
        let mut out = vec![false; faces.len()];
        for (idx, face) in faces.iter().enumerate() {
            if !face.external_file.is_empty()
                && let Some(ext) = environment
                    .external_fonts
                    .iter()
                    .find(|f| f.name == face.external_file)
            {
                out[idx] = face_covers_all(&ext.bytes, face.index.max(0) as u32, characters);
            }
        }
        #[cfg(all(feature = "vcpkg", not(windows)))]
        {
            fontconfig::fill_system_coverage(faces, characters, &mut out);
        }
        #[cfg(all(feature = "vcpkg", windows))]
        {
            dwrite::fill_system_coverage(faces, characters, &mut out);
        }
        out
    }

    fn collect(
        &self,
        script: &[u8],
        environment: &FontServiceEnvironment,
        cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        #[cfg(feature = "vcpkg")]
        {
            engine::collect(script, environment, cancel)
        }
        #[cfg(not(feature = "vcpkg"))]
        {
            let _ = (script, environment, cancel);
            Err(FontError::RendererUnavailable)
        }
    }

    fn verify_reimport(
        &self,
        script: &[u8],
        collection: &FontCollection,
        default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        #[cfg(feature = "vcpkg")]
        {
            engine::verify_reimport(script, collection, default_family)
        }
        #[cfg(not(feature = "vcpkg"))]
        {
            let _ = (script, collection, default_family);
            Err(FontError::RendererUnavailable)
        }
    }

    fn subset_face(
        &self,
        font: &[u8],
        index: u32,
        text: &str,
        names: &SubsetNames,
    ) -> Option<Vec<u8>> {
        #[cfg(feature = "vcpkg")]
        {
            subset::subset_face(font, index, text, names)
        }
        #[cfg(not(feature = "vcpkg"))]
        {
            let _ = (font, index, text, names);
            None
        }
    }

    fn refresh(&self) {
        #[cfg(all(feature = "vcpkg", not(windows)))]
        {
            fontconfig::refresh();
        }
        if let Ok(mut cache) = RESOLVED_FAMILIES.lock() {
            cache.clear();
        }
        reload_subtitle_fonts();
    }

    fn font_directories(&self) -> Vec<String> {
        #[cfg(all(feature = "vcpkg", not(windows)))]
        {
            fontconfig::font_directories()
        }
        #[cfg(all(feature = "vcpkg", windows))]
        {
            dwrite::font_directories()
        }
        #[cfg(not(feature = "vcpkg"))]
        {
            Vec::new()
        }
    }
}

impl FontResolver for LibassFontService {
    fn list_faces(&self) -> Vec<FontFaceInfo> {
        self.system_faces()
            .into_iter()
            .map(|face| FontFaceInfo {
                family: if !face.listed_family.is_empty() {
                    face.listed_family
                } else {
                    face.families.into_iter().next().unwrap_or_default()
                },
                style: face.style,
                weight: face.weight.clamp(0, u16::MAX as i32) as u16,
                italic: face.italic,
                path: (!face.path.is_empty()).then(|| PathBuf::from(face.path)),
                face_index: face.index.max(0) as u32,
            })
            .collect()
    }

    fn resolve(&self, query: &FontQuery) -> Option<FontFaceInfo> {
        let want = query.family.to_lowercase();
        let faces = self.system_faces();
        let best = faces
            .into_iter()
            .filter(|f| f.families.iter().any(|n| n.to_lowercase() == want))
            .min_by_key(|f| {
                let italic_penalty = if f.italic == query.italic { 0 } else { 1000 };
                let weight_diff = (f.weight - query.weight as i32).abs();
                (italic_penalty + weight_diff, (f.width - 100).abs())
            })?;
        Some(FontFaceInfo {
            family: if !best.listed_family.is_empty() {
                best.listed_family
            } else {
                best.families.into_iter().next().unwrap_or_default()
            },
            style: best.style,
            weight: best.weight.clamp(0, u16::MAX as i32) as u16,
            italic: best.italic,
            path: (!best.path.is_empty()).then(|| PathBuf::from(best.path)),
            face_index: best.index.max(0) as u32,
        })
    }
}

static RESOLVED_FAMILIES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

/// The family the platform font provider draws for `family`, as Qt resolves it: Fontconfig's
/// best match on Linux, the name unchanged where the provider matches families by name.
/// Results are cached until the font provider refreshes.
pub fn platform_ui_family(family: &str) -> String {
    if let Some(hit) = RESOLVED_FAMILIES
        .lock()
        .ok()
        .and_then(|cache| cache.get(family).cloned())
    {
        return hit;
    }
    let resolved = resolve_platform_family(family);
    if let Ok(mut cache) = RESOLVED_FAMILIES.lock() {
        cache.insert(family.to_owned(), resolved.clone());
    }
    resolved
}

fn resolve_platform_family(family: &str) -> String {
    if family.eq_ignore_ascii_case("Noto Sans") {
        return "Noto Sans".to_owned();
    }
    if family.eq_ignore_ascii_case("Noto Sans Mono") || family.eq_ignore_ascii_case("monospace") {
        return "Noto Sans Mono".to_owned();
    }
    if family.eq_ignore_ascii_case("Noto Sans Thai Looped") {
        return "Noto Sans Thai Looped".to_owned();
    }
    #[cfg(all(feature = "vcpkg", not(windows)))]
    if let Some(matched) = fontconfig::match_family(family) {
        return matched;
    }
    family.to_owned()
}

/// Returns the linked Fontconfig version number (`major*10000 + minor*100 + rev`) on Linux with `vcpkg`.
#[cfg(all(feature = "vcpkg", not(windows)))]
pub fn fontconfig_version() -> i32 {
    fontconfig::version()
}

/// Looks up a named `FC_GENERIC_FAMILY` constant in the linked Fontconfig library.
#[cfg(all(feature = "vcpkg", not(windows)))]
pub fn fontconfig_generic_family_constant(name: &str) -> Option<i32> {
    fontconfig::generic_family_constant(name)
}

/// Evaluates an XML `<fontconfig>` match rule against a `genericfamily` constant and returns the first resulting family.
#[cfg(all(feature = "vcpkg", not(windows)))]
pub fn fontconfig_test_generic_rule(xml: &str, generic_family: &str) -> Option<String> {
    fontconfig::test_generic_rule(xml, generic_family)
}
