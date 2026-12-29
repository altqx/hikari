use hikari_subtitle::{Document, LinePayload};
use std::path::{Path, PathBuf};

pub const AUDIO_TRACK_KEY: &[u8] = b"Audio Track";
pub const KEYFRAMES_FILE_KEY: &[u8] = b"Keyframes File";
pub const TIMECODES_FILE_KEY: &[u8] = b"Timecodes File";

/// Video extensions recognized by HikariSub in open-dialog order.
pub const VIDEO_EXTENSIONS: [&str; 18] = [
    "mkv", "mp4", "avi", "mov", "webm", "ts", "m2ts", "wmv", "y4m", "m4v", "flv", "ogm", "asf",
    "rmvb", "rm", "3gp", "mpg", "mpeg",
];

const SOURCE_EXTENSION: &str = "hss";
const SUBTITLE_EXTENSIONS: [&str; 6] = [SOURCE_EXTENSION, "ass", "txt", "sub", "srt", "ssa"];

pub fn is_video_extension(extension: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&extension)
}

/// Searches beside `file` for `<stem>.*` (no subfolders, no hidden files), returning the first matching
/// video or subtitle file in OS directory order, or `None` when fewer than two entries match.
/// `<stem>.hss` comes before the subtitles exported from it.
pub fn find_same_named_file(file: &Path, video: bool) -> Option<PathBuf> {
    let parent = file.parent()?;
    let file_name = file.file_name()?.to_str()?;
    let stem = file_name.rfind('.').map_or("", |dot| &file_name[..dot]);
    let prefix = format!("{stem}.");

    let read_dir = std::fs::read_dir(parent).ok()?;
    let mut matches = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if name.starts_with(&prefix) {
            matches.push(path);
        }
    }
    if matches.len() < 2 {
        return None;
    }
    if !video {
        let source = parent.join(format!("{prefix}{SOURCE_EXTENSION}"));
        if matches.contains(&source) {
            return Some(source);
        }
    }
    matches.into_iter().find(|found| {
        let name = found.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ext = name.rfind('.').map_or(name, |dot| &name[dot + 1..]);
        if video {
            is_video_extension(ext)
        } else {
            SUBTITLE_EXTENSIONS.contains(&ext)
        }
    })
}

/// Authored media property and its resolved filesystem path (when found).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaReference {
    pub authored: String,
    pub resolved: Option<String>,
}

/// Media paths authored in `[Aegisub Project Garbage]` / `[Script Info]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaAssociations {
    pub video: Option<MediaReference>,
    pub audio: Option<MediaReference>,
    pub keyframes: Option<MediaReference>,
    pub timecodes: Option<MediaReference>,
}

impl MediaAssociations {
    pub fn offers_anything(&self) -> bool {
        self.video.as_ref().is_some_and(|r| r.resolved.is_some())
            || self.audio.as_ref().is_some_and(|r| r.resolved.is_some())
            || self
                .keyframes
                .as_ref()
                .is_some_and(|r| r.resolved.is_some())
            || self
                .timecodes
                .as_ref()
                .is_some_and(|r| r.resolved.is_some())
    }
}

/// Saved view fields persisted in `[Aegisub Project Garbage]` / `[Script Info]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SavedView {
    pub active_line: Option<i32>,
    pub scroll_position: Option<i32>,
    pub video_position: Option<i32>,
    pub aspect: Option<f64>,
    pub audio_track: Option<i32>,
}

/// Reads a property preferring `[Aegisub Project Garbage]`, falling back to `[Script Info]`.
pub fn project_value<L: LinePayload>(document: &Document<L>, key: &[u8]) -> Option<String> {
    if let Some(bytes) = document.project_garbage(key) {
        return Some(String::from_utf8_lossy(&bytes).into_owned());
    }
    document
        .script_info(key)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
}

fn int_value<L: LinePayload>(document: &Document<L>, key: &[u8]) -> Option<i32> {
    let value = project_value(document, key)?;
    let trimmed = value.trim_start();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return Some(0);
    }
    Some(trimmed[..i].parse::<i64>().unwrap_or(0) as i32)
}

pub fn saved_view<L: LinePayload>(document: &Document<L>) -> SavedView {
    let aspect = match int_value(document, b"Video AR Mode").unwrap_or(0) {
        1 => Some(4.0 / 3.0),
        2 => Some(16.0 / 9.0),
        3 => Some(2.35),
        4 => project_value(document, b"Video AR Value")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|&v| v > 0.0),
        _ => None,
    };
    let audio_track = project_value(document, AUDIO_TRACK_KEY)
        .and_then(|value| value.trim().parse::<i32>().ok())
        .filter(|&track| track >= 0);
    SavedView {
        active_line: int_value(document, b"Active Line"),
        scroll_position: int_value(document, b"Scroll Position"),
        video_position: int_value(document, b"Video Position"),
        aspect,
        audio_track,
    }
}

fn is_absolute_path(path: &str, windows: bool) -> bool {
    if windows {
        path.as_bytes().get(1) == Some(&b':') || path.starts_with("//") || path.starts_with(r"\\")
    } else {
        path.starts_with('/')
    }
}

fn directory_of(path: &str, windows: bool) -> &str {
    let pos = if windows {
        path.rfind(['\\', '/'])
    } else {
        path.rfind('/')
    };
    pos.map_or("", |at| &path[..=at])
}

fn resolve_ref<L: LinePayload>(
    document: &Document<L>,
    key: &[u8],
    subtitle_dir: &str,
    exists: &dyn Fn(&str) -> bool,
    windows: bool,
) -> Option<MediaReference> {
    let value = project_value(document, key)?;
    if value.is_empty() {
        return None;
    }
    if key == b"Video File" && value.starts_with("?dummy") {
        return Some(MediaReference {
            resolved: Some(value.clone()),
            authored: value,
        });
    }
    let resolved = if is_absolute_path(&value, windows) {
        exists(&value).then(|| value.clone())
    } else if !subtitle_dir.is_empty() {
        let joined = format!("{subtitle_dir}{value}");
        exists(&joined).then_some(joined)
    } else {
        None
    };
    Some(MediaReference {
        authored: value,
        resolved,
    })
}

pub fn resolve_media_associations<L: LinePayload>(
    document: &Document<L>,
    subtitle_path: &str,
    exists: impl Fn(&str) -> bool,
    windows: bool,
) -> MediaAssociations {
    let dir = directory_of(subtitle_path, windows);
    MediaAssociations {
        video: resolve_ref(document, b"Video File", dir, &exists, windows),
        audio: resolve_ref(document, b"Audio File", dir, &exists, windows),
        keyframes: resolve_ref(document, KEYFRAMES_FILE_KEY, dir, &exists, windows),
        timecodes: resolve_ref(document, TIMECODES_FILE_KEY, dir, &exists, windows),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabMediaPaths {
    pub video: String,
    pub audio: String,
    pub keyframes: String,
    pub timecodes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
    Keyframes,
    Timecodes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingMedia {
    pub kind: MediaKind,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssociationOffer {
    pub video: String,
    pub audio: String,
    pub keyframes: String,
    pub timecodes: String,
    pub audio_is_video: bool,
    pub directory_video: String,
    pub missing: Vec<MissingMedia>,
}

impl AssociationOffer {
    pub fn associated(&self) -> bool {
        !self.video.is_empty()
            || !self.audio.is_empty()
            || !self.keyframes.is_empty()
            || !self.timecodes.is_empty()
    }

    pub fn loads(&self) -> bool {
        self.associated() || !self.directory_video.is_empty()
    }

    pub fn asks(&self) -> bool {
        self.loads() || !self.missing.is_empty()
    }
}

pub fn association_offer(
    associations: &MediaAssociations,
    directory_video: &str,
    tab: &TabMediaPaths,
) -> AssociationOffer {
    let mut offer = AssociationOffer::default();
    let video = associations
        .video
        .as_ref()
        .and_then(|r| r.resolved.as_deref())
        .unwrap_or("");
    let mut audio = associations
        .audio
        .as_ref()
        .and_then(|r| r.resolved.as_deref())
        .unwrap_or("");
    if let Some(a) = &associations.audio
        && a.authored.starts_with("dummy")
    {
        audio = &a.authored;
    }
    let keyframes = associations
        .keyframes
        .as_ref()
        .and_then(|r| r.resolved.as_deref())
        .unwrap_or("");
    let timecodes = associations
        .timecodes
        .as_ref()
        .and_then(|r| r.resolved.as_deref())
        .unwrap_or("");

    offer.audio_is_video = !audio.is_empty() && audio == video;
    if !video.is_empty() && tab.video != video {
        offer.video = video.to_owned();
    }
    if !audio.is_empty() && tab.audio != audio {
        offer.audio = audio.to_owned();
    }
    if !keyframes.is_empty() && tab.keyframes != keyframes {
        offer.keyframes = keyframes.to_owned();
    }
    if !timecodes.is_empty() && tab.timecodes != timecodes {
        offer.timecodes = timecodes.to_owned();
    }

    let is_missing = |r: &Option<MediaReference>| -> bool {
        r.as_ref()
            .is_some_and(|m| m.resolved.is_none() && !m.authored.starts_with("dummy"))
    };
    if is_missing(&associations.video) && tab.video.is_empty() {
        offer.missing.push(MissingMedia {
            kind: MediaKind::Video,
            path: associations.video.as_ref().unwrap().authored.clone(),
        });
    }
    if is_missing(&associations.audio)
        && tab.audio.is_empty()
        && !(is_missing(&associations.video)
            && associations.audio.as_ref().unwrap().authored
                == associations.video.as_ref().unwrap().authored)
    {
        offer.missing.push(MissingMedia {
            kind: MediaKind::Audio,
            path: associations.audio.as_ref().unwrap().authored.clone(),
        });
    }
    if is_missing(&associations.keyframes) && tab.keyframes.is_empty() {
        offer.missing.push(MissingMedia {
            kind: MediaKind::Keyframes,
            path: associations.keyframes.as_ref().unwrap().authored.clone(),
        });
    }
    if is_missing(&associations.timecodes) && tab.timecodes.is_empty() {
        offer.missing.push(MissingMedia {
            kind: MediaKind::Timecodes,
            path: associations.timecodes.as_ref().unwrap().authored.clone(),
        });
    }

    if !directory_video.is_empty() {
        if tab.video == directory_video {
            return AssociationOffer::default();
        }
        offer.directory_video = directory_video.to_owned();
    }
    offer
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssociationAnswer {
    LoadAssociated,
    LoadFromDirectory,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociationLoad {
    pub video: String,
    pub video_audio: bool,
    pub audio: String,
    pub keyframes: String,
    pub timecodes: String,
}

impl Default for AssociationLoad {
    fn default() -> Self {
        Self {
            video: String::new(),
            video_audio: true,
            audio: String::new(),
            keyframes: String::new(),
            timecodes: String::new(),
        }
    }
}

impl AssociationLoad {
    pub fn loads_anything(&self) -> bool {
        !self.video.is_empty()
            || !self.audio.is_empty()
            || !self.keyframes.is_empty()
            || !self.timecodes.is_empty()
    }
}

pub fn association_load(offer: &AssociationOffer, answer: AssociationAnswer) -> AssociationLoad {
    let mut load = AssociationLoad::default();
    if !offer.loads() || answer == AssociationAnswer::No {
        return load;
    }
    if answer == AssociationAnswer::LoadFromDirectory {
        load.video = offer.directory_video.clone();
        return load;
    }
    load.video = if !offer.video.is_empty() {
        offer.video.clone()
    } else {
        offer.directory_video.clone()
    };
    let own_audio = !offer.audio.is_empty() && !offer.audio_is_video;
    if own_audio {
        load.audio = offer.audio.clone();
    }
    load.video_audio = !own_audio;
    load.keyframes = offer.keyframes.clone();
    load.timecodes = offer.timecodes.clone();
    load
}
