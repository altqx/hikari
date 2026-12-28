pub mod chapters;
mod check;
pub mod cli;
mod error;
pub mod export;
mod find;
pub mod identify;
pub mod in_place;
mod input_hash;
pub mod languages;
pub mod mtxcfg;
mod output;
pub mod picks;
pub mod presets;
pub mod queue;
pub mod recipes;
pub mod runner;
pub mod split;
mod tool;
pub mod track_fields;

pub use check::verify_muxed_output;
pub use error::{MuxError, MuxMismatch, TrackFlag, TrackMismatch};
pub use find::{find_mkvtoolnix, mkvmerge_version};
pub use input_hash::{VideoHashCache, compute_mux_input_hash, read_input_hashes};
pub use output::{
    AgreedFile, FileStamp, MayReplace, OutputPlaces, output_place, refuse_subtitles_as_output,
    resolved,
};
pub use tool::{MatroskaPart, extract_to_files, is_same_file, read_chapters, read_source};

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The oldest MKVToolNix HikariSub muxes with (ADR 0037, Q941).
pub const MIN_MKVTOOLNIX_VERSION: MkvToolNixVersion = MkvToolNixVersion::new(54, 0);
/// The first version with `--track-enabled-flag`.
pub const ENABLED_FLAG_MIN_VERSION: MkvToolNixVersion = MkvToolNixVersion::new(65, 0);
/// The first version with `--enable-legacy-font-mime-types` (Q955).
pub const LEGACY_FONT_TYPES_MIN_VERSION: MkvToolNixVersion = MkvToolNixVersion::new(67, 0);
/// The first version that takes `EditionDisplay` in a chapter file.
pub const EDITION_NAMES_MIN_VERSION: MkvToolNixVersion = MkvToolNixVersion::new(71, 0);
/// The first version with `--stop-after-video-ends`.
pub const STOP_AFTER_VIDEO_MIN_VERSION: MkvToolNixVersion = MkvToolNixVersion::new(76, 0);

/// Parsed MKVToolNix version (`major.minor.patch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MkvToolNixVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl MkvToolNixVersion {
    pub const fn new(major: u32, minor: u32) -> Self {
        Self {
            major,
            minor,
            patch: 0,
        }
    }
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
    pub mkvpropedit: Option<PathBuf>,
    pub version: MkvToolNixVersion,
    pub bundled: bool,
}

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
    /// The track's size, when the file says it.
    pub bytes: Option<u64>,
    #[serde(default)]
    pub minimum_timestamp_ns: Option<u64>,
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
}

impl MuxSource {
    pub fn has_video(&self) -> bool {
        self.tracks.iter().any(|t| t.track_type == TrackType::Video)
    }

    pub fn video_height(&self) -> Option<u32> {
        self.video_track()?.pixel_height
    }

    pub fn video_size(&self) -> Option<(u32, u32)> {
        let track = self.video_track()?;
        Some((track.pixel_width?, track.pixel_height?))
    }

    fn video_track(&self) -> Option<&SourceTrack> {
        let mut tracks = self.tracks.iter();
        tracks.find(|track| track.track_type == TrackType::Video)
    }
}

/// A file whose tracks a mux adds to the ones of the video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedFile {
    /// The file that was chosen.
    pub file: PathBuf,
    /// What mkvmerge gets: the same file, or the ASS made of a `.hss`.
    pub muxed: PathBuf,
    pub source: MuxSource,
    /// The language of its tracks that say none.
    pub language: Option<String>,
}

impl AddedFile {
    /// Its tracks as a mux without choices has them: left out.
    pub fn tracks(&self) -> impl Iterator<Item = MuxTrackPlan> + '_ {
        self.source.tracks.iter().map(|from| {
            let mut track = recipes::track_from_source(&self.muxed, from);
            track.from_source = false;
            track.keep = false;
            if track.language.as_deref() == Some("und") && self.language.is_some() {
                track.language.clone_from(&self.language);
            }
            track
        })
    }

    /// Its attachments, left out too: the fonts among them go in again when a track needs them.
    pub fn attachments(&self) -> impl Iterator<Item = SourceAttachmentPlan> + '_ {
        let attachments = self.source.attachments.iter();
        attachments.map(|attachment| SourceAttachmentPlan {
            source_file: self.muxed.clone(),
            id: attachment.id,
            name: attachment.file_name.clone(),
            size: attachment.size,
            keep: false,
        })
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

impl ChapterSourceChoice {
    /// `wanted` when the inputs have it, else the `.hss` chapters, the video's, or none (Q931).
    pub fn first_available(wanted: Option<Self>, hss: bool, video: bool) -> Self {
        let available = |choice: &Self| match choice {
            Self::Hss => hss,
            Self::Video => video,
            Self::None => true,
        };
        wanted
            .into_iter()
            .chain([Self::Hss, Self::Video])
            .find(available)
            .unwrap_or(Self::None)
    }
}

/// Planned track entry inside a [`MuxPlan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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
    pub tags_file: Option<PathBuf>,
    /// Video and audio properties by name, each one of [`recipes::TRACK_PROPERTIES`].
    pub properties: Vec<(String, String)>,
    pub additional_options: Vec<String>,
    /// The track's size in its source file, when that file says it.
    pub source_bytes: Option<u64>,
}

impl Default for MuxTrackPlan {
    fn default() -> Self {
        Self::new(PathBuf::new(), 0, TrackType::Video, "")
    }
}

impl MuxTrackPlan {
    /// A track that is kept and has nothing of its own set.
    pub fn new(
        source_file: impl Into<PathBuf>,
        source_track_id: u64,
        track_type: TrackType,
        codec: impl Into<String>,
    ) -> Self {
        Self {
            source_file: source_file.into(),
            source_track_id,
            track_type,
            codec: codec.into(),
            keep: true,
            from_source: false,
            name: None,
            language: None,
            flags: TrackFlags::default(),
            delay_ms: None,
            stretch_by: None,
            default_duration: None,
            timestamps_file: None,
            charset: None,
            cues: None,
            compression: None,
            tags_file: None,
            properties: Vec::new(),
            additional_options: Vec::new(),
            source_bytes: None,
        }
    }
}

/// An attachment that an input file already has. One the plan doesn't list is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAttachmentPlan {
    pub source_file: PathBuf,
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub keep: bool,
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
#[serde(default)]
pub struct MuxPlan {
    pub output_path: PathBuf,
    pub title: Option<String>,
    pub deterministic_seed: Option<u64>,
    pub tracks: Vec<MuxTrackPlan>,
    /// The files that go on where the video ends, in their order. Each track goes on with the one
    /// that has its number there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub appended: Vec<PathBuf>,
    pub source_attachments: Vec<SourceAttachmentPlan>,
    pub attachments: Vec<MuxAttachmentPlan>,
    pub chapters_choice: ChapterSourceChoice,
    pub chapters_file: Option<PathBuf>,
    pub global_tags_file: Option<PathBuf>,
    pub segment_info_file: Option<PathBuf>,
    pub legacy_font_types: bool,
    pub subset_fonts: bool,
    pub webm_mode: bool,
    pub stop_after_video_ends: bool,
    /// Where the output is split, as mkvmerge's `--split` takes it: `size:4G`.
    pub split: Option<String>,
    pub additional_options: Vec<String>,
    /// Written into the file, so a later run can tell that its inputs didn't change (Q950).
    pub input_hash: Option<String>,
}

impl MuxPlan {
    /// Returns the split expression configured on `self`, whether via `split` or `--split` in `additional_options`.
    pub fn split_expression(&self) -> Option<&str> {
        let options = &self.additional_options;
        let at = options.iter().position(|option| option == "--split");
        let option = at.and_then(|at| options.get(at + 1));
        self.split.as_ref().or(option).map(String::as_str)
    }

    /// Clears any configured split expression from `self.split` and `self.additional_options`.
    pub fn clear_split(&mut self) {
        self.split = None;
        let mut cleaned = Vec::with_capacity(self.additional_options.len());
        let mut iter = std::mem::take(&mut self.additional_options).into_iter();
        while let Some(arg) = iter.next() {
            if arg == "--split" {
                let _ = iter.next();
            } else {
                cleaned.push(arg);
            }
        }
        self.additional_options = cleaned;
    }

    fn split_or_option(&self) -> Option<&str> {
        self.split_expression()
    }

    /// Whether the output leaves out or divides what the video has.
    pub(crate) fn is_cut(&self) -> bool {
        self.split_or_option().is_some()
    }

    /// Whether mkvmerge numbers the files that it makes.
    pub fn has_numbered_parts(&self) -> bool {
        let split = self.split_or_option();
        split.is_some_and(|split| !split::makes_one_file(split))
    }

    /// The first file that the mux makes.
    pub fn first_output(&self) -> PathBuf {
        match self.has_numbered_parts() {
            true => output::numbered(&self.output_path, 1),
            false => self.output_path.clone(),
        }
    }

    /// Everything in the places that the mux may write.
    pub fn existing_outputs(&self) -> Vec<PathBuf> {
        if self.has_numbered_parts() {
            let has_checksum = self
                .output_path
                .to_string_lossy()
                .contains(output::CRC_TOKEN);
            let parts = self.earlier_parts().into_iter();
            return parts
                .filter(|_| !has_checksum)
                .map(|(_, part)| part)
                .collect();
        }
        let output = Some(self.output_path.clone());
        let there = output.filter(|output| output.symlink_metadata().is_ok());
        there.into_iter().collect()
    }

    /// The numbered parts in the output's folder, also ones whose name has another checksum.
    pub fn earlier_parts(&self) -> Vec<(usize, PathBuf)> {
        match self.has_numbered_parts() {
            true => output::likely_parts(&self.output_path),
            false => Vec::new(),
        }
    }

    /// Refuses a split output when a link would lead one of its parts somewhere else.
    pub fn refuse_linked_parts(&self) -> Result<(), MuxError> {
        let mut parts = self.earlier_parts().into_iter();
        match parts.find(|(_, part)| part.is_symlink()) {
            Some((_, file)) => Err(MuxError::PartIsLink { file }),
            None => Ok(()),
        }
    }

    /// The additional options as a user types them.
    pub fn additional_options_text(&self) -> String {
        recipes::join_shell_options(&self.additional_options)
    }

    /// Answers `false` and changes nothing when an option isn't allowed.
    #[must_use]
    pub fn set_additional_options(&mut self, text: &str) -> bool {
        let options = recipes::split_shell_options(text);
        let allowed = error::refuse_redirected_messages(&options).is_ok();
        if allowed {
            self.additional_options = options;
        }
        allowed
    }

    /// The source video, wherever its tracks are in the order.
    pub fn video_file(&self) -> Option<&Path> {
        self.tracks
            .iter()
            .find(|track| track.from_source)
            .or_else(|| {
                self.tracks
                    .iter()
                    .find(|track| track.track_type == TrackType::Video)
            })
            .map(|track| track.source_file.as_path())
    }

    /// The files that aren't the video or `this`.
    pub fn added_files(&self, this: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for track in &self.tracks {
            let file = &track.source_file;
            if !track.from_source && file != this && !files.contains(file) {
                files.push(file.clone());
            }
        }
        files
    }

    /// Every file that the plan reads or writes.
    pub fn named_files(&self) -> impl Iterator<Item = &Path> {
        let of_tracks = self.tracks.iter().flat_map(|track| {
            let named = [&track.timestamps_file, &track.tags_file];
            std::iter::once(&track.source_file).chain(named.into_iter().flatten())
        });
        let named = [
            &self.chapters_file,
            &self.global_tags_file,
            &self.segment_info_file,
        ];
        std::iter::once(&self.output_path)
            .chain(of_tracks)
            .chain(named.into_iter().flatten())
            .chain(&self.appended)
            .chain(self.source_attachments.iter().map(|a| &a.source_file))
            .chain(self.attachments.iter().map(|a| &a.path))
            .map(PathBuf::as_path)
    }

    /// The files whose tracks go to mkvmerge, in its order. One without a kept track counts only
    /// when it is the source video, for its chapters, tags and attachments.
    pub fn track_files(&self) -> Vec<&Path> {
        let video = self.video_file();
        let mut files: Vec<&Path> = Vec::new();
        for track in &self.tracks {
            let file = track.source_file.as_path();
            if (track.keep || Some(file) == video) && !files.contains(&file) {
                files.push(file);
            }
        }
        files
    }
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

/// Fills in the name parts of an output path.
///
/// `{crc32}` stays when its value isn't known yet. A value can't add a folder to the path.
pub fn expand_output_pattern(pattern: &str, tokens: &OutputTokens) -> Result<String, MuxError> {
    expand(pattern, |part| {
        if part == "crc32" && tokens.crc32.is_none() {
            return Some("{crc32}".to_owned());
        }
        tokens.value(part).map(as_part_of_a_file_name)
    })
}

/// Fills in the name parts of a title. `{crc32}` isn't one: the title is written before it is known.
pub fn expand_title(pattern: &str, tokens: &OutputTokens) -> Result<String, MuxError> {
    let title = expand(pattern, |part| {
        tokens
            .value(part)
            .filter(|_| part != "crc32")
            .map(str::to_owned)
    })?;
    Ok(title.trim().to_owned())
}

/// A name with the parts that the user typed into `shown` filled in. Braces that `shown` had already,
/// from the name of a file or a folder, are text.
#[derive(Debug, Clone, Copy)]
pub struct TypedName<'a> {
    pub typed: &'a str,
    pub shown: &'a str,
}

impl TypedName<'_> {
    pub fn output(self, tokens: &OutputTokens) -> Result<String, MuxError> {
        self.expand(tokens, expand_output_pattern)
    }

    pub fn title(self, tokens: &OutputTokens) -> Result<String, MuxError> {
        self.expand(tokens, expand_title)
    }

    fn expand(
        self,
        tokens: &OutputTokens,
        fill: fn(&str, &OutputTokens) -> Result<String, MuxError>,
    ) -> Result<String, MuxError> {
        if self.typed == self.shown {
            return Ok(self.typed.to_owned());
        }
        expand(self.typed, |part| {
            let whole = format!("{{{part}}}");
            match self.shown.contains(&whole) {
                true => Some(whole),
                false => fill(&whole, tokens).ok(),
            }
        })
    }
}

impl OutputTokens {
    fn value(&self, part: &str) -> Option<&str> {
        Some(match part {
            "video" => &self.video,
            "hss" => &self.hss,
            "episode" => &self.episode,
            "title" => &self.title,
            "lang" => &self.lang,
            "height" => &self.height,
            "crc32" => self.crc32.as_deref()?,
            _ => return None,
        })
    }
}

fn expand(pattern: &str, value: impl Fn(&str) -> Option<String>) -> Result<String, MuxError> {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some((before, after)) = rest.split_once('{') {
        let unknown = |part: &str| MuxError::UnknownNamePart {
            part: part.to_owned(),
        };
        let (part, after) = after.split_once('}').ok_or_else(|| unknown(after))?;
        out.push_str(before);
        out.push_str(&value(part).ok_or_else(|| unknown(part))?);
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

fn as_part_of_a_file_name(value: &str) -> String {
    if !value.is_empty() && value.chars().all(|c| c == '.') {
        return "_".repeat(value.len());
    }
    value
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect()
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
