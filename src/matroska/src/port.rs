use std::path::Path;
use std::sync::Arc;

use hikari_subtitle::SubtitleFormat;

use crate::codec::utf8_or_empty;

/// One track reported by a Matroska source (raw container bytes, undecoded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatroskaTrack {
    pub track: i32,
    pub name: Vec<u8>,
    pub language: Vec<u8>,
    pub codec: Vec<u8>,
}

/// One raw subtitle packet extracted from a Matroska track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatroskaPacket {
    pub start: i64,
    pub duration: i64,
    pub line: Vec<u8>,
}

/// Extracted subtitle stream payload (`CodecPrivate` + packets in stream order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatroskaSubtitles {
    pub codec_private: Vec<u8>,
    pub packets: Vec<MatroskaPacket>,
}

/// Header-only metadata for one Matroska attachment, without payload bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentMeta {
    pub track: i32,
    pub uid: Option<u64>,
    pub has_filename: bool,
    pub filename: Vec<u8>,
    pub mimetype: Vec<u8>,
    pub size: u64,
    pub description: Option<String>,
}

/// One Matroska attachment payload paired with its metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentBlob {
    pub meta: AttachmentMeta,
    pub data: Arc<[u8]>,
}

/// One Matroska attachment returned by [`MatroskaPort::attachments`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatroskaAttachment {
    pub track: i32,
    pub uid: Option<u64>,
    pub has_filename: bool,
    pub filename: Vec<u8>,
    pub mimetype: Vec<u8>,
    pub description: Option<String>,
    pub data: Arc<[u8]>,
}

/// Safety caps for reading Matroska attachments off the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachmentReadLimits {
    pub max_attachment_bytes: usize,
    pub max_total_bytes: usize,
    pub max_attachments: usize,
}

impl Default for AttachmentReadLimits {
    fn default() -> Self {
        Self {
            max_attachment_bytes: 64 << 20,
            max_total_bytes: 256 << 20,
            max_attachments: 2_048,
        }
    }
}

/// Failure kind returned by Matroska readers and loaders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatroskaFailure {
    CannotOpen,
    Cancelled,
    HelperLost,
    LimitExceeded,
    NotFound,
    Failed,
}

/// Structured error returned by [`MatroskaPort`] and [`AttachmentReader`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatroskaError {
    pub failure: MatroskaFailure,
    pub text: String,
}

impl MatroskaError {
    pub fn new(failure: MatroskaFailure, text: impl Into<String>) -> Self {
        Self {
            failure,
            text: text.into(),
        }
    }
}

/// Lists and lazily reads Matroska attachments for B7 font loading and B9 mux inspection.
pub trait AttachmentReader: Send + Sync {
    fn list(&self, path: &Path) -> Result<Vec<AttachmentMeta>, MatroskaError>;

    fn read_attachment(
        &self,
        path: &Path,
        uid: u64,
        limits: AttachmentReadLimits,
    ) -> Result<AttachmentBlob, MatroskaError>;
}

pub type TracksCallback = Box<dyn FnOnce(Result<Vec<MatroskaTrack>, MatroskaError>)>;
pub type ProgressCallback = Box<dyn FnMut(i64, i64)>;
pub type SubtitlesCallback = Box<dyn FnOnce(Result<MatroskaSubtitles, MatroskaError>)>;
pub type AttachmentsCallback = Box<dyn FnOnce(Result<Vec<MatroskaAttachment>, MatroskaError>)>;

/// Async-friendly Matroska source interface; one active request runs at a time.
pub trait MatroskaPort {
    fn subtitle_tracks(&self, path: &str, done: TracksCallback);
    fn subtitles(
        &self,
        path: &str,
        track: i32,
        progress: ProgressCallback,
        done: SubtitlesCallback,
    );
    fn attachments(&self, path: &str, limits: AttachmentReadLimits, done: AttachmentsCallback);
    fn cancel(&self);
}

/// Text subtitle track offered in the Matroska track picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedTrack {
    pub track: i32,
    pub label: Vec<u8>,
    pub codec: Vec<u8>,
}

/// Filters text subtitle tracks (`ass`, `ssa`, `subrip`, `srt`, `text`) and builds picker labels.
pub fn offered_tracks(tracks: &[MatroskaTrack]) -> Vec<OfferedTrack> {
    let mut out = Vec::new();
    for t in tracks {
        let codec = utf8_or_empty(&t.codec);
        if !matches!(
            codec.as_slice(),
            b"ass" | b"ssa" | b"subrip" | b"srt" | b"text"
        ) {
            continue;
        }
        let mut label = t.track.to_string().into_bytes();
        label.push(b' ');
        label.extend_from_slice(&utf8_or_empty(&t.name));
        label.extend_from_slice(b" (");
        label.extend_from_slice(&utf8_or_empty(&t.language));
        label.extend_from_slice(b", ");
        label.extend_from_slice(&codec);
        label.push(b')');
        out.push(OfferedTrack {
            track: t.track,
            label,
            codec,
        });
    }
    out
}

/// Derives the default subtitle path beside `mkv_path` (`.srt` for SRT, `.ass` otherwise).
pub fn matroska_subtitle_path(mkv_path: &str, format: SubtitleFormat) -> String {
    let base = match mkv_path.rfind('.') {
        Some(dot) => &mkv_path[..dot],
        None => "",
    };
    let ext = if format == SubtitleFormat::Srt {
        ".srt"
    } else {
        ".ass"
    };
    let mut out = String::with_capacity(base.len() + ext.len());
    out.push_str(base);
    out.push_str(ext);
    out
}

/// True when `video_name` ends with `.mkv` or `.ogm` (ASCII case-insensitive).
pub fn subtitles_from_mkv_enabled(video_name: &str) -> bool {
    let lower = video_name.to_ascii_lowercase();
    lower.ends_with(".mkv") || lower.ends_with(".ogm")
}

/// True when `video_path` ends with `.mkv` (ASCII case-insensitive).
pub fn fonts_from_mkv_enabled(video_path: &str) -> bool {
    video_path.to_ascii_lowercase().ends_with(".mkv")
}

/// True when the extension after the last `.` (or whole string without `.`) is `mkv`.
pub fn is_mkv_extension(video_path: &str) -> bool {
    let ext = match video_path.rfind('.') {
        Some(dot) => &video_path[dot + 1..],
        None => video_path,
    };
    ext.eq_ignore_ascii_case("mkv")
}
