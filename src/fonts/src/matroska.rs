use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hikari_matroska::{
    AttachmentBlob, AttachmentReadLimits, AttachmentReader, EbmlAttachmentReader,
    MatroskaAttachment, MatroskaError,
};

use crate::collector::CollectorOutput;
use crate::service::FontAttachment;

/// Raw Matroska attachment metadata and payload handed in from L0 `hikari-matroska` / `hikari-media-helper`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatroskaAttachmentInput {
    pub track: i32,
    pub has_filename: bool,
    pub filename: Vec<u8>,
    pub mimetype: Vec<u8>,
    pub data: Arc<[u8]>,
}

impl From<&MatroskaAttachment> for MatroskaAttachmentInput {
    fn from(value: &MatroskaAttachment) -> Self {
        Self {
            track: value.track,
            has_filename: value.has_filename,
            filename: value.filename.clone(),
            mimetype: value.mimetype.clone(),
            data: Arc::clone(&value.data),
        }
    }
}

impl From<AttachmentBlob> for MatroskaAttachmentInput {
    fn from(value: AttachmentBlob) -> Self {
        Self {
            track: value.meta.track,
            has_filename: value.meta.has_filename,
            filename: value.meta.filename,
            mimetype: value.meta.mimetype,
            data: value.data,
        }
    }
}

/// Filtered and safely named font attachment extracted from an MKV container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatroskaFont {
    pub track: i32,
    pub name: String,
    pub data: Arc<[u8]>,
}

/// Discovery state of MKV font attachments for one open tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatroskaFontTabStatus {
    NotMkv,
    NoFonts,
    CannotOpen,
    Fonts,
}

/// Per-tab MKV font batch passed to [`save_matroska_fonts`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatroskaFontTab {
    pub video_path: String,
    pub status: MatroskaFontTabStatus,
    pub fonts: Vec<MatroskaFont>,
}

/// Per-tab result returned by [`save_matroska_fonts`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatroskaFontsSaved {
    pub saved: Vec<bool>,
    pub output_failed: bool,
    pub cannot_create_folder: bool,
    pub cancelled: bool,
}

/// Returns `true` for recognized MKV font MIME types (`#1660` adds `font/sfnt` and `font/collection`).
pub fn is_font_mimetype(mimetype: &[u8]) -> bool {
    matches!(
        mimetype,
        b"font/ttf"
            | b"font/otf"
            | b"font/sfnt"
            | b"font/collection"
            | b"application/font-sfnt"
            | b"application/x-font-otf"
            | b"application/x-font-ttf"
            | b"application/x-truetype-font"
            | b"application/vnd.ms-opentype"
    )
}

fn attachment_name(a: &MatroskaAttachmentInput) -> String {
    let mut name = if a.has_filename && !a.filename.is_empty() {
        match std::str::from_utf8(&a.filename) {
            Ok(valid) => valid.to_owned(),
            Err(_) => a.filename.iter().map(|&b| b as char).collect(),
        }
    } else {
        String::new()
    };
    name = name.replace('\\', "/");
    if let Some(slash) = name.rfind('/') {
        name = name[slash + 1..].to_owned();
    }
    if name == "." || name == ".." {
        name.clear();
    }
    if name.is_empty() {
        let ext = match a.mimetype.as_slice() {
            b"font/otf" | b"application/vnd.ms-opentype" => ".otf",
            b"font/collection" => ".ttc",
            _ => ".ttf",
        };
        name = format!("attachment_{}{}", a.track, ext);
    }
    name
}

/// Leaves out repeated fonts and gives another font with a used name its own: `Name (2).ttf`.
#[derive(Default)]
struct OwnNames {
    seen: HashSet<(String, Arc<[u8]>)>,
    taken: HashSet<String>,
}

impl OwnNames {
    fn give(&mut self, fonts: impl IntoIterator<Item = MatroskaFont>) -> Vec<MatroskaFont> {
        let mut own = Vec::new();
        for mut font in fonts {
            let known = (font.name.to_lowercase(), Arc::clone(&font.data));
            if !self.seen.insert(known) {
                continue;
            }
            let (stem, dot, extension) = match font.name.rfind('.') {
                Some(at) if at > 0 => (&font.name[..at], ".", &font.name[at + 1..]),
                _ => (font.name.as_str(), "", ""),
            };
            let numbered = (2..).map(|n| format!("{stem} ({n}){dot}{extension}"));
            let free = std::iter::once(font.name.clone())
                .chain(numbered)
                .find(|name| self.taken.insert(name.to_lowercase()));
            font.name = free.unwrap_or_default();
            own.push(font);
        }
        own
    }
}

/// Filters `attachments` to font payloads and sanitizes each attachment's basename.
pub fn matroska_fonts(attachments: &[MatroskaAttachmentInput]) -> Vec<MatroskaFont> {
    let fonts = attachments.iter().filter(|a| is_font_mimetype(&a.mimetype));
    OwnNames::default().give(fonts.map(|a| MatroskaFont {
        track: a.track,
        name: attachment_name(a),
        data: Arc::clone(&a.data),
    }))
}

/// Filters `hikari-matroska` attachments directly to sanitized [`MatroskaFont`] entries.
pub fn matroska_fonts_from_attachments(attachments: &[MatroskaAttachment]) -> Vec<MatroskaFont> {
    let inputs: Vec<_> = attachments
        .iter()
        .map(MatroskaAttachmentInput::from)
        .collect();
    matroska_fonts(&inputs)
}

/// Reads the fonts of every tab's video. A font that several videos hold is listed once, and names
/// are unique across all of them. `None` when `cancel` was set.
pub fn read_matroska_font_tabs(
    reader: &dyn AttachmentReader,
    videos: &[PathBuf],
    limits: AttachmentReadLimits,
    cancel: &AtomicBool,
) -> Option<Vec<MatroskaFontTab>> {
    let mut names = OwnNames::default();
    let mut tabs = Vec::with_capacity(videos.len());
    for video in videos {
        let video_path = video.to_string_lossy().into_owned();
        let (status, fonts) = if !is_mkv_extension(&video_path) {
            (MatroskaFontTabStatus::NotMkv, Vec::new())
        } else {
            match read_fonts(reader, video, limits, false) {
                Err(_) => (MatroskaFontTabStatus::CannotOpen, Vec::new()),
                Ok(fonts) if fonts.is_empty() => (MatroskaFontTabStatus::NoFonts, fonts),
                Ok(fonts) => (MatroskaFontTabStatus::Fonts, names.give(fonts)),
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        tabs.push(MatroskaFontTab {
            video_path,
            status,
            fonts,
        });
    }
    Some(tabs)
}

/// Reads the fonts attached to one video, without those that are too large or can't be read.
pub fn usable_matroska_fonts(
    reader: &dyn AttachmentReader,
    path: &Path,
    limits: AttachmentReadLimits,
) -> Result<Vec<MatroskaFont>, MatroskaError> {
    let fonts = read_fonts(reader, path, limits, true)?;
    Ok(OwnNames::default().give(fonts))
}

/// The fonts attached to `video`, none when it isn't an MKV. `None` when it can't be read.
pub fn fonts_of_video(video: &Path) -> Option<Vec<FontAttachment>> {
    if !is_mkv_extension(&video.to_string_lossy()) {
        return Some(Vec::new());
    }
    let limits = AttachmentReadLimits::default();
    let fonts = usable_matroska_fonts(&EbmlAttachmentReader, video, limits).ok()?;
    let fonts = fonts.into_iter().map(|font| FontAttachment {
        name: font.name,
        bytes: font.data,
    });
    Some(fonts.collect())
}

fn read_fonts(
    reader: &dyn AttachmentReader,
    path: &Path,
    limits: AttachmentReadLimits,
    skip_unreadable: bool,
) -> Result<Vec<MatroskaFont>, MatroskaError> {
    let metas = reader.list(path)?;
    let mut fonts = Vec::new();
    let mut remaining_bytes = limits.max_total_bytes;
    for meta in metas {
        if !is_font_mimetype(&meta.mimetype) {
            continue;
        }
        let Some(uid) = meta.uid else {
            continue;
        };
        if fonts.len() >= limits.max_attachments {
            break;
        }
        let item_limits = AttachmentReadLimits {
            max_attachment_bytes: limits.max_attachment_bytes.min(remaining_bytes),
            max_total_bytes: remaining_bytes,
            max_attachments: 1,
        };
        let blob = match reader.read_attachment(path, uid, item_limits) {
            Err(_) if skip_unreadable => continue,
            read => read?,
        };
        remaining_bytes = remaining_bytes.saturating_sub(blob.data.len());
        let input = MatroskaAttachmentInput::from(blob);
        fonts.push(MatroskaFont {
            track: input.track,
            name: attachment_name(&input),
            data: input.data,
        });
    }
    Ok(fonts)
}

/// Returns `true` if `video_path` has a `.mkv` extension (ASCII case-insensitive).
pub fn fonts_from_mkv_enabled(video_path: &str) -> bool {
    video_path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("mkv"))
}

/// Returns `true` if `video_path` ends with `.mkv` or equals `mkv` (ASCII case-insensitive).
pub fn is_mkv_extension(video_path: &str) -> bool {
    let ext = video_path
        .rsplit_once('.')
        .map_or(video_path, |(_, ext)| ext);
    ext.eq_ignore_ascii_case("mkv")
}

/// Writes MKV fonts from all tabs into a single [`CollectorOutput`], opening lazily and discarding on cancel.
pub fn save_matroska_fonts(
    tabs: &[MatroskaFontTab],
    output: &mut dyn CollectorOutput,
    cancel: Option<&AtomicBool>,
) -> Vec<MatroskaFontsSaved> {
    let mut out = vec![MatroskaFontsSaved::default(); tabs.len()];
    let mut opened = false;
    for (t, tab) in tabs.iter().enumerate() {
        if tab.status != MatroskaFontTabStatus::Fonts || tab.fonts.is_empty() {
            continue;
        }
        if !opened {
            if !output.open() {
                out[t].output_failed = true;
                out[t].cannot_create_folder = output.folder_failed();
                continue;
            }
            opened = true;
        }
        for font in &tab.fonts {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                out[t].cancelled = true;
                output.discard();
                return out;
            }
            let ok = !font.data.is_empty() && output.put(&font.name, &font.data);
            out[t].saved.push(ok);
        }
    }
    if opened && !output.commit() {
        for tab in &mut out {
            tab.saved.fill(false);
        }
    }
    out
}
