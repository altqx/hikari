use std::fmt;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::sfnt::has_glyph;
use crate::subset::SubsetNames;
use crate::text_outline::FaceBytes;

/// Error returned by a [`FontServicePort`] implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    RendererUnavailable,
    InvalidInput,
    Cancelled,
    Io(String),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RendererUnavailable => f.write_str("subtitle renderer is unavailable"),
            Self::InvalidInput => f.write_str("invalid font request input"),
            Self::Cancelled => f.write_str("font operation cancelled"),
            Self::Io(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for FontError {}

/// Stage at which the renderer selected a face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SelectionStage {
    #[default]
    Requested,
    DefaultFamily,
    Fallback,
    DefaultPath,
}

/// Which SFNT name record matched the requested family name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NameMatch {
    #[default]
    None,
    Family,
    TypographicFamily,
    FullName,
    PostScriptName,
}

/// A named font payload supplied from a document attachment, MKV attachment, or external folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontAttachment {
    pub name: String,
    pub bytes: Arc<[u8]>,
}

/// Resolution and collection environment supplied to [`FontServicePort`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontServiceEnvironment {
    pub generation: u64,
    pub system_fonts: bool,
    pub default_family: String,
    pub attachments: Vec<FontAttachment>,
    pub external_fonts: Vec<FontAttachment>,
}

impl Default for FontServiceEnvironment {
    fn default() -> Self {
        Self {
            generation: 0,
            system_fonts: true,
            default_family: String::new(),
            attachments: Vec::new(),
            external_fonts: Vec::new(),
        }
    }
}

/// Single font resolution probe request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontRequest {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub text: String,
}

/// Face selected by the renderer for a request or script.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedFace {
    pub stage: SelectionStage,
    pub requested_family: String,
    pub bold: i32,
    pub italic: i32,
    pub code: u32,
    pub embedded: bool,
    pub postscript_name: String,
    pub face_index: i64,
    pub face_count: i64,
    pub size: usize,
    pub sha256: String,
    pub family_names: Vec<String>,
    pub name_match: NameMatch,
    pub path: String,
    pub attachment: String,
    pub emboldened: bool,
    pub italicized: bool,
    pub missing_glyphs: Vec<u32>,
    pub coords: Vec<f64>,
}

/// Per-request resolution summary inside [`FontReport`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestReport {
    pub request: FontRequest,
    pub faces: Vec<usize>,
    pub requested_family_found: bool,
    pub substituted: bool,
    pub fallback_used: bool,
    pub missing_glyphs: Vec<u32>,
}

impl RequestReport {
    pub fn captured(&self) -> bool {
        self.requested_family_found
            && !self.substituted
            && !self.fallback_used
            && self.missing_glyphs.is_empty()
    }
}

/// Complete report returned by [`FontServicePort::resolve`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontReport {
    pub generation: u64,
    pub libass_version: String,
    pub provider: String,
    pub faces: Vec<ResolvedFace>,
    pub requests: Vec<RequestReport>,
}

impl FontReport {
    pub fn complete(&self) -> bool {
        self.requests.iter().all(RequestReport::captured)
    }
}

/// The faces that the renderer falls back to for each of `characters` when it draws `family`.
/// `read` loads the bytes of a face.
pub fn fallback_faces(
    service: &dyn FontServicePort,
    environment: &FontServiceEnvironment,
    (family, bold, italic): (&str, bool, bool),
    characters: &str,
    read: impl Fn(&ResolvedFace) -> Option<FaceBytes>,
) -> Vec<(char, FaceBytes)> {
    let request = FontRequest {
        family: family.to_owned(),
        bold,
        italic,
        text: characters.to_owned(),
    };
    let Ok(report) = service.resolve(environment, &[request]) else {
        return Vec::new();
    };
    let drawn = report.requests.first().map(|request| &request.faces);
    let drawn = drawn.into_iter().flatten();
    let faces: Vec<FaceBytes> = drawn
        .filter_map(|&at| report.faces.get(at))
        .filter(|face| face.code != 0)
        .filter_map(read)
        .collect();
    let first_with = |ch: char| faces.iter().find(|face| has_glyph(&face.0, face.1, ch));
    let characters = characters.chars();
    characters
        .filter_map(|ch| Some((ch, first_with(ch)?.clone())))
        .collect()
}

pub const MAX_FONT_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Reads a regular font file, unless it is larger than any font the renderer is given.
pub fn read_font_file(path: &Path) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(MAX_FONT_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_FONT_FILE_BYTES).then_some(bytes)
}

/// Face discovered from the host font provider or an external font file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemFace {
    pub families: Vec<String>,
    pub listed_family: String,
    pub style: String,
    pub postscript_name: String,
    pub path: String,
    pub external_file: String,
    pub index: i32,
    pub weight: i32,
    /// Percent of the family's normal width.
    pub width: i32,
    pub italic: bool,
}

/// Deduplicated font binary collected while rendering a script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectedFont {
    pub sha256: String,
    pub bytes: Option<Arc<[u8]>>,
    pub name: String,
    pub path: String,
    pub attachment: String,
    pub roles: Vec<String>,
    pub faces: Vec<i64>,
}

/// Renderer-backed collection result for one script.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontCollection {
    pub generation: u64,
    pub provider: String,
    pub fonts: Vec<CollectedFont>,
    pub selections: Vec<ResolvedFace>,
    pub missing_families: Vec<String>,
    pub substituted_families: Vec<String>,
    pub missing_glyphs: Vec<u32>,
    pub fallback_glyphs: Vec<u32>,
    pub frame_times_ms: Vec<i64>,
    pub frame_hashes: Vec<String>,
}

impl FontCollection {
    pub fn complete(&self) -> bool {
        self.missing_families.is_empty()
            && self.substituted_families.is_empty()
            && self.missing_glyphs.is_empty()
            && self.fallback_glyphs.is_empty()
    }
}

/// Result of re-rendering a script using only the collected fonts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReimportCheck {
    pub identical: bool,
    pub differing_frames: Vec<usize>,
}

/// Progress callback invoked during system face listing; return `false` to stop early.
pub type FaceListProgress<'a> = &'a mut dyn FnMut(usize, i32) -> bool;

/// L0 port implemented by L1 `hikari-font-sys` (libass + fontconfig / DirectWrite) or test fakes.
pub trait FontServicePort: Send + Sync {
    fn resolve(
        &self,
        environment: &FontServiceEnvironment,
        requests: &[FontRequest],
    ) -> Result<FontReport, FontError>;

    fn system_faces(&self) -> Vec<SystemFace>;

    fn list_system_faces(&self, _progress: Option<FaceListProgress<'_>>) -> Vec<SystemFace> {
        self.system_faces()
    }

    fn picker_faces(&self, environment: &FontServiceEnvironment) -> Vec<SystemFace> {
        let mut out = if environment.system_fonts {
            self.system_faces()
        } else {
            Vec::new()
        };
        for font in &environment.external_fonts {
            out.extend(crate::sfnt::external_faces(font));
        }
        out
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
                out[idx] =
                    crate::sfnt::face_covers_all(&ext.bytes, face.index.max(0) as u32, characters);
            }
        }
        out
    }

    fn collect(
        &self,
        script: &[u8],
        environment: &FontServiceEnvironment,
        cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError>;

    fn verify_reimport(
        &self,
        script: &[u8],
        collection: &FontCollection,
        default_family: &str,
    ) -> Result<ReimportCheck, FontError>;

    /// The face with only what draws `text`, under other names. `None` when that isn't possible.
    fn subset_face(
        &self,
        _font: &[u8],
        _index: u32,
        _text: &str,
        _names: &SubsetNames,
    ) -> Option<Vec<u8>> {
        None
    }

    fn refresh(&self) {}

    fn font_directories(&self) -> Vec<String> {
        Vec::new()
    }
}
