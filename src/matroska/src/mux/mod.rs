pub mod chapters;
pub mod identify;
pub mod recipes;
pub mod runner;
mod tool;

pub use tool::{is_same_file, read_chapters, read_source};

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Minimum MKVToolNix version supported by HikariSub per ADR 0037 / Q941.
pub const MIN_MKVTOOLNIX_VERSION: MkvToolNixVersion = MkvToolNixVersion {
    major: 54,
    minor: 0,
    patch: 0,
};

/// Minimum MKVToolNix version supporting legacy font MIME types (`--attachment-mime-type` behavior, Q941).
pub const LEGACY_FONT_TYPES_MIN_VERSION: MkvToolNixVersion = MkvToolNixVersion {
    major: 67,
    minor: 0,
    patch: 0,
};

/// Parsed MKVToolNix version (`major.minor.patch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MkvToolNixVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for MkvToolNixVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parses `mkvmerge --version` output such as `mkvmerge v104.0 ('...') 64-bit`.
pub fn parse_mkvmerge_version(output: &str) -> Option<MkvToolNixVersion> {
    let token = output.split_whitespace().find_map(|part| {
        let stripped = part.strip_prefix('v').unwrap_or(part);
        stripped
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
            .then_some(stripped)
    })?;
    let mut nums = token.split('.').map(|seg| {
        let digits: String = seg.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().ok()
    });
    let major = nums.next()??;
    let minor = nums.next()??;
    let patch = nums.next().flatten().unwrap_or(0);
    Some(MkvToolNixVersion {
        major,
        minor,
        patch,
    })
}

/// Resolved paths for MKVToolNix CLI tools (`mkvmerge`, `mkvextract`, `mkvpropedit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MkvToolNixTools {
    pub mkvmerge: PathBuf,
    pub mkvextract: PathBuf,
    pub mkvpropedit: PathBuf,
    pub version: Option<MkvToolNixVersion>,
    pub bundled: bool,
}

/// Discovers MKVToolNix programs without ever linking them (GPL-2 / GPL-3 boundary per ADR 0037).
///
/// Order: explicit custom folder, then system `PATH`, then optional bundled folder.
pub fn find_mkvtoolnix(
    configured_dir: Option<&Path>,
    bundled_dir: Option<&Path>,
) -> Option<MkvToolNixTools> {
    if let Some(dir) = configured_dir
        && !dir.as_os_str().is_empty()
        && let Some(tools) = tools_in_dir(dir, false)
    {
        return Some(tools);
    }
    if let Some(merge) = find_on_path("mkvmerge")
        && let Some(dir) = merge.parent()
        && let Some(tools) = tools_in_dir(dir, false)
    {
        return Some(tools);
    }
    if let Some(dir) = bundled_dir
        && let Some(tools) = tools_in_dir(dir, true)
    {
        return Some(tools);
    }
    None
}

fn tools_in_dir(dir: &Path, bundled: bool) -> Option<MkvToolNixTools> {
    let merge = find_binary_in_dir(dir, "mkvmerge")?;
    let extract =
        find_binary_in_dir(dir, "mkvextract").unwrap_or_else(|| dir.join(exe_name("mkvextract")));
    let propedit =
        find_binary_in_dir(dir, "mkvpropedit").unwrap_or_else(|| dir.join(exe_name("mkvpropedit")));
    Some(MkvToolNixTools {
        mkvmerge: merge,
        mkvextract: extract,
        mkvpropedit: propedit,
        version: None,
        bundled,
    })
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_owned()
    }
}

fn find_binary_in_dir(dir: &Path, base: &str) -> Option<PathBuf> {
    let candidates: Vec<String> = if cfg!(windows) {
        vec![
            format!("{base}.exe"),
            format!("{base}.cmd"),
            base.to_owned(),
        ]
    } else {
        vec![base.to_owned()]
    };
    for name in candidates {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_on_path(base: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if let Some(found) = find_binary_in_dir(&dir, base) {
            return Some(found);
        }
    }
    None
}

/// Categorized muxing / MKVToolNix failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MuxProblem {
    MissingTool,
    ToolTooOld,
    OutputReplacesInput,
    OutputExists,
    HssForbidden,
    UnknownNameToken,
    UnsupportedMtxcfgVersion,
    InvalidInput,
    Cancelled,
    ProcessFailed,
    VerificationFailed,
}

/// Structured error returned by MKV mux operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxError {
    pub problem: MuxProblem,
    pub message: String,
}

impl MuxError {
    pub fn new(problem: MuxProblem, message: impl Into<String>) -> Self {
        Self {
            problem,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for MuxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MuxError {}

/// Matroska track media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackType {
    Video,
    Audio,
    Subtitles,
    Buttons,
}

/// All eight Matroska track flags supported by MKVToolNix (Q921/Q932).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrackFlags {
    pub default: Option<bool>,
    pub enabled: Option<bool>,
    pub forced: Option<bool>,
    pub hearing_impaired: Option<bool>,
    pub visual_impaired: Option<bool>,
    pub text_descriptions: Option<bool>,
    pub original: Option<bool>,
    pub commentary: Option<bool>,
}

/// One track identified by `mkvmerge -J`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceTrack {
    pub id: u64,
    pub track_type: TrackType,
    pub codec: String,
    pub name: Option<String>,
    pub language_bcp47: Option<String>,
    pub language_legacy: Option<String>,
    pub flags: TrackFlags,
    pub pixel_width: Option<u32>,
    pub pixel_height: Option<u32>,
    pub from_earlier_hikarisub_mux: bool,
}

impl SourceTrack {
    /// Returns the preferred BCP 47 language, falling back to legacy ISO 639-2 or `"und"`.
    pub fn effective_language(&self) -> &str {
        self.language_bcp47
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.language_legacy.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or("und")
    }
}

/// One attachment identified by `mkvmerge -J`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAttachment {
    pub id: u64,
    pub file_name: String,
    pub content_type: String,
    pub description: Option<String>,
    pub size: u64,
    pub uid: Option<u64>,
}

/// Parsed container inspection from `mkvmerge -J` (MKVToolNix 54.0–104.0+).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxSource {
    pub file_name: String,
    /// Whether mkvmerge can take this file as an input.
    pub supported: bool,
    pub container_type: String,
    pub title: Option<String>,
    pub duration_ns: Option<u64>,
    pub tracks: Vec<SourceTrack>,
    pub attachments: Vec<SourceAttachment>,
    pub chapter_count: usize,
    pub global_tags_count: usize,
    pub hikarisub_mux_input_hash: Option<String>,
}

impl MuxSource {
    pub fn has_video(&self) -> bool {
        self.tracks.iter().any(|t| t.track_type == TrackType::Video)
    }

    pub fn video_height(&self) -> Option<u32> {
        self.tracks
            .iter()
            .find(|t| t.track_type == TrackType::Video)
            .and_then(|t| t.pixel_height)
    }
}

/// Which chapter source a mux plan uses (Q931).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChapterSourceChoice {
    Hss,
    #[default]
    Video,
    None,
}

/// Planned track entry inside a [`MuxPlan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxTrackPlan {
    pub source_file: PathBuf,
    pub source_track_id: u64,
    pub track_type: TrackType,
    pub codec: String,
    pub keep: bool,
    pub from_source: bool,
    pub name: Option<String>,
    pub language: Option<String>,
    pub flags: TrackFlags,
    pub delay_ms: Option<i64>,
    pub stretch_by: Option<String>,
    pub default_duration: Option<String>,
    pub timestamps_file: Option<PathBuf>,
    pub charset: Option<String>,
    pub cues: Option<String>,
    pub compression: Option<String>,
    pub additional_options: Vec<String>,
}

/// Planned attachment to add to the output MKV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxAttachmentPlan {
    pub path: PathBuf,
    pub name: String,
    pub mime_type: String,
    pub description: Option<String>,
    pub keep: bool,
    pub is_font: bool,
}

impl MuxAttachmentPlan {
    pub fn written_mime_type(&self, legacy_font_types: bool) -> &str {
        if self.is_font {
            font_mime_type(&self.name, legacy_font_types)
        } else {
            &self.mime_type
        }
    }
}

/// Complete mux plan shared by the Mux window, the Queue, and `hikarisub mux` CLI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxPlan {
    pub output_path: PathBuf,
    pub title: Option<String>,
    pub deterministic_seed: Option<u64>,
    pub tracks: Vec<MuxTrackPlan>,
    pub keep_source_attachments: bool,
    pub attachments: Vec<MuxAttachmentPlan>,
    pub chapters_choice: ChapterSourceChoice,
    pub chapters_file: Option<PathBuf>,
    pub global_tags_file: Option<PathBuf>,
    pub legacy_font_types: bool,
    pub webm_mode: bool,
    pub stop_after_video_ends: bool,
    pub split_args: Vec<String>,
    pub additional_options: Vec<String>,
    pub input_hash: Option<String>,
}

/// Tokens available for output file name patterns (Q927/Q949).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputTokens {
    pub video: String,
    pub hss: String,
    pub episode: String,
    pub title: String,
    pub lang: String,
    pub height: String,
    pub crc32: Option<String>,
}

/// Expands output path tokens (`{video}`, `{hss}`, `{episode}`, `{title}`, `{lang}`, `{height}`, `{crc32}`).
///
/// Leaves `{crc32}` literal when `tokens.crc32` is `None` (filled in by rename after verification).
/// Returns [`MuxProblem::UnknownNameToken`] on any unrecognized `{token}`.
pub fn expand_output_pattern(pattern: &str, tokens: &OutputTokens) -> Result<String, MuxError> {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut key = String::new();
            let mut closed = false;
            for c in chars.by_ref() {
                if c == '}' {
                    closed = true;
                    break;
                }
                key.push(c);
            }
            if !closed {
                return Err(MuxError::new(
                    MuxProblem::UnknownNameToken,
                    format!("Unclosed name part {{{key}"),
                ));
            }
            match key.as_str() {
                "video" => out.push_str(&tokens.video),
                "hss" => out.push_str(&tokens.hss),
                "episode" => out.push_str(&tokens.episode),
                "title" => out.push_str(&tokens.title),
                "lang" => out.push_str(&tokens.lang),
                "height" => out.push_str(&tokens.height),
                "crc32" => match &tokens.crc32 {
                    Some(hex) => out.push_str(hex),
                    None => out.push_str("{crc32}"),
                },
                other => {
                    return Err(MuxError::new(
                        MuxProblem::UnknownNameToken,
                        format!("Unknown name part {{{other}}}"),
                    ));
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

/// Computes the deterministic mkvmerge seed per Q945 (first 8 bytes of SHA-256 of `seed\0episode`).
pub fn deterministic_seed(seed_key: &str, episode: &str) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(seed_key.as_bytes());
    hasher.update([0u8]);
    hasher.update(episode.as_bytes());
    let digest = hasher.finalize();
    u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ])
}

/// Returns the MIME type for a font attachment, honoring `legacy_font_types` (Q935).
pub fn font_mime_type(file_name: &str, legacy_font_types: bool) -> &'static str {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match (ext.as_str(), legacy_font_types) {
        ("ttf", false) => "font/ttf",
        ("ttf", true) => "application/x-truetype-font",
        ("otf", false) => "font/otf",
        ("otf", true) => "application/vnd.ms-opentype",
        ("ttc" | "otc", false) => "font/collection",
        ("ttc" | "otc", true) => "application/x-truetype-font",
        ("woff", _) => "font/woff",
        ("woff2", _) => "font/woff2",
        _ => "font/sfnt",
    }
}
