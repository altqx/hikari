use std::ffi::OsString;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::AtomicBool;

use serde_json::{Map, Value};

use super::VideoHashCache;
use super::picks::{AttachmentPicks, MuxPicks, TrackPicks, free_name, mime_type_of};
use super::recipes::{REDUCE_TO_CORE, REMOVE_DIALOG_NORMALIZATION_GAIN, join_shell_options};
use super::{ChapterSourceChoice, MuxError, TrackType};

const NEWEST_VERSION: u64 = 3;
const BASE_GROUP: &str = "MKVToolNix GUI Settings";
const MOST_ENTRIES: u64 = 10_000;
const MOST_ATTACHMENTS: usize = 1_000;
const DEEPEST_KEY: usize = 32;

/// The settings of a MKVToolNix GUI `.mtxcfg` file as the choices for one mux.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportedMtxcfg {
    /// The source video, which `picks` names too when it can.
    pub video: Option<PathBuf>,
    pub picks: MuxPicks,
    pub not_imported: Vec<NotImported>,
}

/// A setting of the `.mtxcfg` file that isn't in the choices as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotImported {
    /// Files that are appended to another than the video, or parts of one.
    AppendedFiles,
    AudioEmphasis,
    /// Kept as additional options: the file is used as it is.
    ChapterFile,
    /// Kept as additional options.
    ChapterGeneration,
    /// A file that isn't there or can't be read, or that no relative path leads to.
    File(PathBuf),
    Playlist,
}

/// What the choices are written for.
#[derive(Clone, Copy)]
pub struct MtxcfgPlace<'a> {
    /// The subtitles that are muxed already, when there are some.
    pub this: Option<&'a Path>,
    /// Gives a file's path from the folder of the choices.
    pub relative: &'a dyn Fn(&Path) -> Option<String>,
    /// A file on a network share is only looked at when one of these is on that share.
    pub known: &'a [&'a Path],
    pub cancel: &'a AtomicBool,
}

/// The network share that a Windows path is on. `None` for a drive.
fn share_of(path: &Path) -> Option<[OsString; 2]> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) => None,
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            Some([server, share].map(|name| name.to_ascii_lowercase()))
        }
        _ => Some([prefix.as_os_str().to_owned(), OsString::new()]),
    }
}

fn bad(reason: impl std::fmt::Display) -> MuxError {
    MuxError::BadMtxcfg {
        reason: reason.to_string(),
    }
}

/// Reads a MKVToolNix GUI `.mtxcfg` file, written as JSON or in the older INI form.
pub fn import_mtxcfg(bytes: &[u8], place: MtxcfgPlace<'_>) -> Result<ImportedMtxcfg, MuxError> {
    let text = std::str::from_utf8(bytes).map_err(bad)?;
    let text = text.trim_start_matches('\u{FEFF}').trim_start();
    let settings = match text.as_bytes().first() {
        Some(b'{') => serde_json::from_str(text).map_err(bad)?,
        Some(b'[') => ini_groups(text),
        _ => return Err(bad("neither JSON nor INI")),
    };
    let settings = Group(&settings);
    let base = settings.group(BASE_GROUP);
    let version = base.number("version").unwrap_or(0);
    if version > NEWEST_VERSION {
        return Err(MuxError::UnsupportedMtxcfgVersion {
            version: u32::try_from(version).unwrap_or(u32::MAX),
        });
    }
    if !base.is_missing() && base.text("type").as_deref() != Some("MuxConfig") {
        return Err(bad("not the settings of one mux"));
    }
    let import = Import {
        version,
        place,
        hashes: VideoHashCache::default(),
        done: ImportedMtxcfg::default(),
    };
    Ok(import.run(settings))
}

/// A group of settings, with the keys that MKVToolNix 104 writes.
#[derive(Clone, Copy)]
struct Group<'a>(&'a Value);

impl<'a> Group<'a> {
    fn is_missing(self) -> bool {
        self.0.is_null()
    }

    fn group(self, key: &str) -> Self {
        Self(self.0.get(key).unwrap_or(&Value::Null))
    }

    fn list(self, key: &str) -> impl Iterator<Item = Self> + 'a {
        let list = self.group(key);
        let count = list.number("numberOfEntries").unwrap_or(0);
        let entries = (0..count.min(MOST_ENTRIES)).map(move |at| list.group(&at.to_string()));
        entries.filter(|entry| !entry.is_missing())
    }

    /// `None` when it isn't set or empty.
    fn text(self, key: &str) -> Option<String> {
        let text = match self.0.get(key)? {
            Value::String(text) => text.trim().to_owned(),
            Value::Number(number) => number.to_string(),
            Value::Bool(yes) => u8::from(*yes).to_string(),
            _ => return None,
        };
        (!text.is_empty()).then_some(text)
    }

    fn number(self, key: &str) -> Option<u64> {
        self.text(key)?.parse().ok()
    }

    fn is_on(self, key: &str) -> bool {
        let text = self.text(key).unwrap_or_default();
        !matches!(text.as_str(), "" | "0" | "false")
    }

    fn numbers(self, key: &str) -> Vec<u64> {
        let one = |value: &Value| match value {
            Value::Number(number) => number.as_u64(),
            Value::String(text) => text.trim().parse().ok(),
            _ => None,
        };
        match self.0.get(key) {
            Some(Value::Array(all)) => all.iter().filter_map(one).collect(),
            Some(value) => one(value).into_iter().collect(),
            None => Vec::new(),
        }
    }
}

/// The settings of a track that are options of the same kind, the source's own value for each, and
/// how older versions called them.
const PROPERTIES: [(&str, &str, &str, &str); 17] = [
    ("cropping", "cropping", "cropping", ""),
    (
        "colorMatrixCoefficients",
        "colour-matrix-coefficients",
        "color_matrix_coefficients",
        "colourMatrixCoefficients",
    ),
    (
        "bitsPerColorChannel",
        "colour-bits-per-channel",
        "color_bits_per_channel",
        "bitsPerColourChannel",
    ),
    (
        "chromaSubsampling",
        "chroma-subsample",
        "chroma_subsample",
        "",
    ),
    ("cbSubsampling", "cb-subsample", "cb_subsample", ""),
    ("chromaSiting", "chroma-siting", "chroma_siting", ""),
    ("colorRange", "colour-range", "color_range", "colourRange"),
    (
        "transferCharacteristics",
        "colour-transfer-characteristics",
        "color_transfer_characteristics",
        "",
    ),
    (
        "colorPrimaries",
        "colour-primaries",
        "color_primaries",
        "colourPrimaries",
    ),
    (
        "maximumContentLight",
        "max-content-light",
        "max_content_light",
        "",
    ),
    (
        "maximumFrameLight",
        "max-frame-light",
        "max_frame_light",
        "",
    ),
    (
        "chromaticityCoordinates",
        "chromaticity-coordinates",
        "chromaticity_coordinates",
        "",
    ),
    (
        "whiteColorCoordinates",
        "white-colour-coordinates",
        "white_color_coordinates",
        "whiteColourCoordinates",
    ),
    ("maximumLuminance", "max-luminance", "max_luminance", ""),
    ("minimumLuminance", "min-luminance", "min_luminance", ""),
    ("projectionType", "projection-type", "projection_type", ""),
    (
        "projectionSpecificData",
        "projection-private",
        "projection_private",
        "",
    ),
];

const ROTATIONS: [(&str, &str, &str); 3] = [
    ("yawRotation", "projection-pose-yaw", "projection_pose_yaw"),
    (
        "pitchRotation",
        "projection-pose-pitch",
        "projection_pose_pitch",
    ),
    (
        "rollRotation",
        "projection-pose-roll",
        "projection_pose_roll",
    ),
];

struct Import<'a> {
    version: u64,
    place: MtxcfgPlace<'a>,
    hashes: VideoHashCache,
    done: ImportedMtxcfg,
}

impl Import<'_> {
    fn run(mut self, settings: Group<'_>) -> ImportedMtxcfg {
        let input = settings.group("input");
        let order = input.numbers("trackOrder");
        let mut tracks: Vec<(usize, TrackPicks)> = Vec::new();
        let mut may_have_title = false;
        for file in input.list("files") {
            if file.is_on("isPlaylist") {
                self.leave_out(NotImported::Playlist);
                continue;
            }
            if file.list("additionalParts").next().is_some() {
                self.leave_out(NotImported::AppendedFiles);
            }
            let title = file.group("properties").text("title");
            may_have_title |= title.is_some();
            let had_video = self.done.video.is_some();
            let of_file = self.tracks_of(file);
            for appended in file.list("appendedFiles") {
                if had_video || self.done.video.is_none() {
                    self.leave_out(NotImported::AppendedFiles);
                } else if let Some(name) = self.input(appended.text("fileName")) {
                    self.done.picks.append.push(name);
                }
            }
            for (id, track) in of_file {
                let at = order.iter().position(|other| Some(*other) == id);
                tracks.push((at.unwrap_or(usize::MAX), track));
            }
            for attached in file.list("attachedFiles") {
                self.leave_attachment(attached);
            }
        }
        tracks.sort_by_key(|(at, _)| *at);
        self.done.picks.track = tracks.into_iter().map(|(_, track)| track).collect();
        for attachment in input.list("attachments").take(MOST_ATTACHMENTS) {
            self.attach(attachment);
        }
        self.output(settings.group("global"), may_have_title);
        self.done
    }

    fn leave_out(&mut self, what: NotImported) {
        if !self.done.not_imported.contains(&what) {
            self.done.not_imported.push(what);
        }
    }

    fn may_look_at(&self, file: &Path) -> bool {
        let share = share_of(file);
        let mut known = self.place.known.iter().map(|known| share_of(known));
        share.is_none() || known.any(|known| known == share)
    }

    fn named(&mut self, file: Option<String>) -> Option<String> {
        let file = PathBuf::from(file?);
        let named = self
            .may_look_at(&file)
            .then(|| (self.place.relative)(&file));
        let named = named.flatten();
        if named.is_none() {
            self.leave_out(NotImported::File(file));
        }
        named
    }

    fn input(&mut self, file: Option<String>) -> Option<String> {
        let path = PathBuf::from(file.as_ref()?);
        let named = self.named(file)?;
        if path.is_file() {
            return Some(named);
        }
        self.leave_out(NotImported::File(path));
        None
    }

    /// Each track of `file` with its object id, as MKVToolNix lists them.
    fn tracks_of(&mut self, file: Group<'_>) -> Vec<(Option<u64>, TrackPicks)> {
        let Some(path) = file.text("fileName").map(PathBuf::from) else {
            return Vec::new();
        };
        let of_type = |track: Group<'_>| match track.number("type")? {
            0 => Some(TrackType::Audio),
            1 => Some(TrackType::Video),
            2 => Some(TrackType::Subtitles),
            3 => Some(TrackType::Buttons),
            _ => None,
        };
        let tracks: Vec<(TrackType, Group<'_>)> = file
            .list("tracks")
            .filter_map(|track| Some((of_type(track)?, track)))
            .collect();
        let has_video = tracks.iter().any(|(kind, _)| *kind == TrackType::Video);
        let is_video = has_video && self.done.video.is_none();
        let is_this = self.place.this == Some(path.as_path());
        let name = if is_video {
            self.done.video = Some(path.clone()).filter(|path| self.may_look_at(path));
            self.done.picks.source = self.input(file.text("fileName"));
            String::new()
        } else if is_this {
            String::new()
        } else {
            match self.input(file.text("fileName")) {
                Some(name) => name,
                None => return Vec::new(),
            }
        };
        let mut numbers = [0; 4];
        let mut picks = Vec::with_capacity(tracks.len());
        for (at, (kind, track)) in tracks.iter().enumerate() {
            let number = &mut numbers[*kind as usize];
            *number += 1;
            let kind_name = match kind {
                TrackType::Video => "video",
                TrackType::Audio => "audio",
                TrackType::Subtitles => "subtitles",
                TrackType::Buttons => continue,
            };
            let is_kept = track.is_on("muxThis");
            let key = match (is_video, is_this, *number) {
                (true, _, 1) => format!("source {kind_name}"),
                (true, _, number) => format!("source {kind_name} {number}"),
                (_, true, _) => "this".to_owned(),
                _ if tracks.len() > 1 || name.contains('#') => format!("{name}#{}", at + 1),
                _ => name.clone(),
            };
            if !is_kept && !is_video && !is_this {
                continue;
            }
            let id = track.number("objectID");
            picks.push((id, self.track(key, *kind, *track)));
        }
        picks
    }

    fn track(&mut self, key: String, kind: TrackType, track: Group<'_>) -> TrackPicks {
        if !track.is_on("muxThis") {
            return TrackPicks {
                key,
                drop: true,
                ..TrackPicks::default()
            };
        }
        let source = track.group("properties");
        let name = track.text("name");
        let language = track.text("language");
        let own_language = source.text("language_ietf").or(source.text("language"));
        let mut picks = TrackPicks {
            key,
            name: (name != source.text("track_name")).then(|| name.unwrap_or_default()),
            language: language.filter(|now| *now != own_language.as_deref().unwrap_or("und")),
            default: self.default_flag(track),
            delay_ms: track.text("delay").and_then(|delay| delay.parse().ok()),
            stretch: track.text("stretchBy").map(as_ratio),
            default_duration: track.text("defaultDuration").map(|duration| {
                let is_rate = duration.ends_with(|c: char| c.is_ascii_digit());
                duration + if is_rate { "fps" } else { "" }
            }),
            timestamps: self.input(track.text("timestamps").or(track.text("timecodes"))),
            tags: self.input(track.text("tags")),
            cues: match track.number("cues").unwrap_or(0) {
                0 => None,
                1 => Some("iframes".to_owned()),
                2 => Some("all".to_owned()),
                _ => Some("none".to_owned()),
            },
            compression: match track.number("compression") {
                Some(1) => Some("none".to_owned()),
                Some(2) => Some("zlib".to_owned()),
                _ => None,
            },
            ..TrackPicks::default()
        };
        for (flag, name) in [
            (&mut picks.forced, "forcedTrackFlag"),
            (&mut picks.enabled, "trackEnabledFlag"),
            (&mut picks.hearing_impaired, "hearingImpairedFlag"),
            (&mut picks.visual_impaired, "visualImpairedFlag"),
            (&mut picks.text_descriptions, "textDescriptionsFlag"),
            (&mut picks.original, "originalFlag"),
            (&mut picks.commentary, "commentaryFlag"),
        ] {
            *flag = changed_flag(track.is_on(name), track.is_on(&format!("{name}WasSet")));
        }
        if let Some(options) = track.text("additionalOptions") {
            let id = track.text("id").unwrap_or_default();
            let options = options.replace("<TID>", &id);
            let options: Vec<String> = options.split_whitespace().map(str::to_owned).collect();
            picks.options = Some(join_shell_options(&options));
        }
        if track.number("audioEmphasis").is_some() {
            self.leave_out(NotImported::AudioEmphasis);
        }
        if kind == TrackType::Subtitles {
            let own = source.text("encoding");
            picks.character_set = track.text("characterSet").filter(|_| own.is_none());
        }
        picks.properties = properties(kind, track, source).into_iter().collect();
        picks
    }

    /// Before version 3 the flag was 0 for automatic, 1 for yes and 2 for no.
    fn default_flag(&self, track: Group<'_>) -> Option<bool> {
        const NAME: &str = "defaultTrackFlag";
        let was_set = track.is_on("defaultTrackFlagWasSet");
        if self.version >= 3 {
            return changed_flag(track.is_on(NAME), was_set);
        }
        let is_on = track.number(NAME).unwrap_or(0) < 2;
        let was_present = track.is_on("defaultTrackFlagWasPresent");
        changed_flag(is_on, !was_present || was_set)
    }

    fn leave_attachment(&mut self, attached: Group<'_>) {
        if attached.is_on("muxThis") {
            return;
        }
        if let Some(name) = attached.text("name") {
            self.done.picks.attachment.push(AttachmentPicks {
                name,
                drop: true,
                ..AttachmentPicks::default()
            });
        }
    }

    fn attach(&mut self, attachment: Group<'_>) {
        let Some(path) = attachment.text("fileName").map(PathBuf::from) else {
            return;
        };
        let of_file = path.file_name().unwrap_or_default().to_string_lossy();
        let name = attachment.text("name");
        let name = name.unwrap_or_else(|| of_file.into_owned());
        let attached = self.done.picks.attachment.iter();
        let attached = attached.filter(|other| other.file.is_some());
        let name = free_name(
            &name,
            &attached.map(|other| other.name.to_lowercase()).collect(),
        );
        let Some(file) = self.input(attachment.text("fileName")) else {
            return;
        };
        let Ok(sha256) = self.hashes.hash_file(&path, Some(self.place.cancel)) else {
            return self.leave_out(NotImported::File(path));
        };
        self.done.picks.attachment.push(AttachmentPicks {
            drop: false,
            file: Some(file),
            sha256: Some(sha256),
            mime: attachment
                .text("MIMEType")
                .filter(|mime| mime != mime_type_of(&name)),
            description: attachment.text("description"),
            name,
        });
    }

    fn output(&mut self, global: Group<'_>, may_have_title: bool) {
        let output = self.named(global.text("destination"));
        let global_tags = self.input(global.text("globalTags"));
        let segment_info = self.input(global.text("segmentInfo"));
        let picks = &mut self.done.picks;
        picks.output = output;
        picks.global_tags = global_tags;
        picks.segment_info = segment_info;
        let title = global.text("title");
        picks.title = title.or_else(|| may_have_title.then(String::new));

        let mut options: Vec<String> = Vec::new();
        for (key, option) in [
            ("webmMode", "--webm"),
            ("stopAfterVideoEnds", "--stop-after-video-ends"),
        ] {
            options.extend(global.is_on(key).then(|| option.to_owned()));
        }
        for (key, option) in [
            ("segmentUIDs", "--segment-uid"),
            ("previousSegmentUID", "--link-to-previous"),
            ("nextSegmentUID", "--link-to-next"),
        ] {
            let value = global.text(key);
            options.extend(
                value
                    .into_iter()
                    .flat_map(|value| [option.to_owned(), value]),
            );
        }
        let mode = match global.number("splitMode").unwrap_or(0) {
            1 => Some("size"),
            2 => Some("duration"),
            3 => Some("timestamps"),
            4 => Some("parts"),
            5 => Some("parts-frames"),
            6 => Some("frames"),
            7 => Some("chapters"),
            _ => None,
        };
        if let Some((mode, places)) = mode.zip(global.text("splitOptions")) {
            picks.split = Some(format!("{mode}:{places}"));
            if let Some(most) = global.number("splitMaxFiles").filter(|most| *most > 1) {
                options.extend(["--split-max-files".to_owned(), most.to_string()]);
            }
            options.extend(global.is_on("linkFiles").then(|| "--link".to_owned()));
        }
        self.chapters(global, &mut options);
        let more = global.text("additionalOptions");
        let more = more.filter(|options| !options.is_empty());
        let options = [Some(join_shell_options(&options)), more];
        let options: Vec<String> = options.into_iter().flatten().collect();
        let options = options.join(" ").trim().to_owned();
        self.done.picks.options = Some(options).filter(|options| !options.is_empty());
    }

    fn chapters(&mut self, global: Group<'_>, options: &mut Vec<String>) {
        let mut add = |option: &str, value: Option<String>| {
            options.extend(value.into_iter().flat_map(|v| [option.to_owned(), v]));
        };
        let file = global.text("chapters");
        let generation = match global.number("chapterGenerationMode").unwrap_or(0) {
            1 => Some("when-appending".to_owned()),
            2 => global
                .text("chapterGenerationInterval")
                .map(|every| format!("interval:{every}")),
            _ => None,
        };
        if file.is_some() || generation.is_some() {
            add("--chapter-language", global.text("chapterLanguage"));
        }
        if file.is_some() {
            add("--chapter-charset", global.text("chapterCharacterSet"));
            let format = global.text("chapterCueNameFormat");
            add("--cue-chapter-name-format", format);
            let (delay, stretch) = (global.text("chapterDelay"), global.text("chapterStretchBy"));
            if delay.is_some() || stretch.is_some() {
                let mut sync = delay.unwrap_or_else(|| "0".to_owned());
                if let Some(stretch) = stretch {
                    sync = format!("{sync},{}", as_ratio(stretch));
                }
                add("--chapter-sync", Some(sync));
            }
            add("--chapters", file.clone());
        }
        if generation.is_some() {
            let template = global.text("chapterGenerationNameTemplate");
            let old = (self.version < 2).then(|| "Chapter <NUM:2>".to_owned());
            let template = template.or(old).unwrap_or_default();
            add("--generate-chapters-name-template", Some(template));
            add("--generate-chapters", generation.clone());
        }
        if file.is_some() {
            self.done.picks.chapters = Some(ChapterSourceChoice::None);
            self.leave_out(NotImported::ChapterFile);
        }
        if generation.is_some() {
            self.leave_out(NotImported::ChapterGeneration);
        }
    }
}

/// MKVToolNix sets a flag only when it isn't what the source has.
fn changed_flag(now: bool, was_set: bool) -> Option<bool> {
    (now != was_set).then_some(now)
}

fn as_ratio(stretch: String) -> String {
    if stretch.contains('/') {
        stretch
    } else {
        stretch + "/1"
    }
}

fn properties(kind: TrackType, track: Group<'_>, source: Group<'_>) -> Vec<(String, String)> {
    let mut all: Vec<(&str, String)> = Vec::new();
    let is_new = |value: &String, own: &str| Some(value) != source.text(own).as_ref();
    if kind == TrackType::Video {
        for (key, option, own, old_key) in PROPERTIES {
            let value = track.text(key).or_else(|| track.text(old_key));
            let value = value.filter(|value| is_new(value, own));
            all.extend(value.map(|value| (option, value)));
        }
        for (key, option, own) in ROTATIONS {
            let value = track.text(key).filter(|value| is_new(value, own));
            all.extend(value.map(|value| (option, value)));
        }
        let size = track.text("displayWidth").zip(track.text("displayHeight"));
        let size = size.map(|(width, height)| format!("{width}x{height}"));
        if track.is_on("setAspectRatio") {
            all.extend(track.text("aspectRatio").map(|v| ("aspect-ratio", v)));
        } else if let Some(size) = size.filter(|size| is_new(size, "display_dimensions")) {
            all.push(("display-dimensions", size));
        }
        if let Some(mode) = track.number("stereoscopy").filter(|mode| *mode > 0) {
            let mode = (mode - 1).to_string();
            if is_new(&mode, "stereo_mode") {
                all.push(("stereo-mode", mode));
            }
        }
    }
    if kind == TrackType::Audio {
        match track.number("aacIsSBR").unwrap_or(0) {
            0 if !track.is_on("aacSbrWasDetected") => {}
            0 | 1 => all.push(("aac-is-sbr", "1".to_owned())),
            _ => all.push(("aac-is-sbr", "0".to_owned())),
        }
        for (key, option) in [
            ("reduceAudioToCore", REDUCE_TO_CORE),
            (
                "removeDialogNormalizationGain",
                REMOVE_DIALOG_NORMALIZATION_GAIN,
            ),
        ] {
            all.extend(track.is_on(key).then(|| (option, "yes".to_owned())));
        }
    }
    if track.is_on("fixBitstreamTimingInfo") {
        all.push(("fix-bitstream-timing-information", "1".to_owned()));
    }
    let all = all.into_iter();
    all.map(|(option, value)| (option.to_owned(), value))
        .collect()
}

/// The INI form as the same groups as the JSON form. Its keys and values are written as Qt's
/// `QSettings` does: `files\0\fileName="…"`.
fn ini_groups(text: &str) -> Value {
    let mut root = Map::new();
    let mut section: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = without_percents(name);
            section = match name.as_str() {
                "General" => Vec::new(),
                _ => vec![name],
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| !line.starts_with(';')) else {
            continue;
        };
        let mut path = section.clone();
        path.extend(key.split('\\').map(without_percents));
        if path.len() <= DEEPEST_KEY {
            put(&mut root, &path, ini_value(value));
        }
    }
    Value::Object(root)
}

fn put(group: &mut Map<String, Value>, path: &[String], value: Value) {
    let [name, inside @ ..] = path else { return };
    if inside.is_empty() {
        group.insert(name.clone(), value);
        return;
    }
    let inner = group.entry(name.clone()).or_insert(Value::Null);
    if !inner.is_object() {
        *inner = Value::Object(Map::new());
    }
    if let Value::Object(inner) = inner {
        put(inner, inside, value);
    }
}

fn without_percents(name: &str) -> String {
    let mut bytes = Vec::with_capacity(name.len());
    let mut rest = name.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let hex = after
            .get(..2)
            .filter(|hex| *first == b'%' && hex.iter().all(u8::is_ascii_hexdigit));
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn ini_value(value: &str) -> Value {
    let mut all = vec![String::new()];
    let mut is_quoted = false;
    let mut chars = value.trim().chars().peekable();
    while let Some(c) = chars.next() {
        let at = all.len() - 1;
        match c {
            '"' => is_quoted = !is_quoted,
            ',' if !is_quoted => {
                all.push(String::new());
                while chars.next_if(|c| *c == ' ').is_some() {}
            }
            '\\' => match chars.next() {
                Some('n') => all[at].push('\n'),
                Some('r') => all[at].push('\r'),
                Some('t') => all[at].push('\t'),
                Some('x') => {
                    let mut code = 0;
                    while let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) {
                        code = (code << 4 | digit) & 0xF_FFFF;
                        chars.next();
                    }
                    all[at].extend(char::from_u32(code));
                }
                Some(other) => all[at].push(other),
                None => {}
            },
            c => all[at].push(c),
        }
    }
    if all.len() == 1 && all[0] != "@Invalid()" {
        return Value::String(all.remove(0));
    }
    let all = all.into_iter().filter(|text| text != "@Invalid()");
    Value::Array(all.map(Value::String).collect())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const INI: &str = r#"[MKVToolNix%20GUI%20Settings]
type=MuxConfig
version=2

[global]
destination=/show/mux/ep04 v2.mkv
title=
splitMode=1
splitOptions=4G
chapters=/show/ep04.txt
chapterLanguage=pl
additionalOptions=--no-date
webmMode=false

[input]
trackOrder=30, 12, 11
files\numberOfEntries=2
files\0\objectID=1
files\0\fileName=/show/raws/ep04.mkv
files\0\properties\title=Encoded by me
files\0\tracks\numberOfEntries=3
files\0\tracks\0\objectID=11
files\0\tracks\0\type=1
files\0\tracks\0\id=0
files\0\tracks\0\muxThis=true
files\0\tracks\0\defaultTrackFlag=2
files\0\tracks\0\colourRange=2
files\0\tracks\0\colorPrimaries=1
files\0\tracks\0\properties\color_primaries=1
files\0\tracks\0\audioEmphasis=-1
files\0\tracks\1\objectID=12
files\0\tracks\1\type=0
files\0\tracks\1\muxThis=true
files\0\tracks\1\name="Komentarz, re\x17cyserski"
files\0\tracks\1\delay=-40
files\0\tracks\1\defaultDuration=24000/1001
files\0\tracks\1\additionalOptions=--no-track-tags --x <TID>:1
files\0\tracks\1\id=7
files\0\tracks\2\objectID=13
files\0\tracks\2\type=0
files\0\tracks\2\muxThis=false
files\0\appendedFiles\numberOfEntries=1
files\0\appendedFiles\0\objectID=6
files\0\appendedFiles\0\fileName=/show/raws/ep04b.mkv
files\0\attachedFiles\numberOfEntries=1
files\0\attachedFiles\0\type=7
files\0\attachedFiles\0\name=old.ttf
files\0\attachedFiles\0\muxThis=false
files\1\objectID=2
files\1\fileName=/show/ep04.ass
files\1\appendedFiles\numberOfEntries=1
files\1\appendedFiles\0\objectID=5
files\1\tracks\numberOfEntries=1
files\1\tracks\0\objectID=30
files\1\tracks\0\type=2
files\1\tracks\0\muxThis=true
files\1\tracks\0\language=pl
files\1\tracks\0\forcedTrackFlag=1
attachments\numberOfEntries=2
attachments\0\fileName=/show/art/cover.jpg
attachments\0\MIMEType=image/jpeg
attachments\1\fileName=/gone.pdf
"#;

    #[test]
    fn both_forms_of_a_settings_file_give_the_same_choices() {
        let folder = std::env::temp_dir().join(format!("hikari-mtxcfg-{}", std::process::id()));
        for file in [
            "raws/ep04.mkv",
            "raws/ep04b.mkv",
            "ep04.ass",
            "art/cover.jpg",
        ] {
            let file = folder.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        let shown = folder.to_string_lossy().replace('\\', "/");
        let ini = INI.replace("/show", &shown);
        let import = |text: &str, this: Option<&Path>| {
            let relative = |file: &Path| {
                let file = file.strip_prefix(&folder).ok()?;
                Some(file.to_string_lossy().into_owned())
            };
            let place = MtxcfgPlace {
                this,
                relative: &relative,
                known: &[],
                cancel: &AtomicBool::new(false),
            };
            import_mtxcfg(text.as_bytes(), place)
        };

        let imported = import(&ini, None).unwrap();
        assert_eq!(imported.video, Some(folder.join("raws/ep04.mkv")));
        let left_out = [
            NotImported::AppendedFiles,
            NotImported::File("/gone.pdf".into()),
            NotImported::ChapterFile,
        ];
        assert_eq!(imported.not_imported, left_out);
        let picks = &imported.picks;
        assert_eq!(picks.source.as_deref(), Some("raws/ep04.mkv"));
        assert_eq!(picks.append, ["raws/ep04b.mkv"]);
        assert_eq!(picks.output.as_deref(), Some("mux/ep04 v2.mkv"));
        assert_eq!(picks.title.as_deref(), Some(""));
        assert_eq!(picks.split.as_deref(), Some("size:4G"));
        let options = format!("--chapter-language pl --chapters {shown}/ep04.txt --no-date");
        assert_eq!(picks.options, Some(options));
        let attached: Vec<_> = picks
            .attachment
            .iter()
            .map(|a| (&*a.name, a.drop))
            .collect();
        assert_eq!(attached, [("old.ttf", true), ("cover.jpg", false)]);

        let [subtitles, audio, video, dropped] = &picks.track[..] else {
            panic!("{:?}", picks.track);
        };
        assert_eq!(subtitles.key, "ep04.ass");
        assert_eq!(subtitles.language.as_deref(), Some("pl"));
        assert_eq!((subtitles.forced, subtitles.default), (Some(true), None));
        assert_eq!(audio.key, "source audio");
        assert_eq!(audio.name.as_deref(), Some("Komentarz, reżyserski"));
        assert_eq!(audio.delay_ms, Some(-40));
        assert_eq!(audio.default_duration.as_deref(), Some("24000/1001fps"));
        assert_eq!(audio.options.as_deref(), Some("--no-track-tags --x 7:1"));
        assert_eq!(
            (video.key.as_str(), video.default),
            ("source video", Some(false))
        );
        let properties: Vec<_> = video.properties.iter().collect();
        assert_eq!(properties, [(&"colour-range".to_owned(), &"2".to_owned())]);
        assert!(dropped.drop && dropped.key == "source audio 2");

        let json = serde_json::to_string(&ini_groups(&ini)).unwrap();
        assert_eq!(import(&json, None).unwrap(), imported);
        let this = import(&ini, Some(&folder.join("ep04.ass"))).unwrap();
        assert_eq!(this.picks.track[0].key, "this");
        let newer = ini.replace("version=2", "version=4");
        let refused = MuxError::UnsupportedMtxcfgVersion { version: 4 };
        assert_eq!(import(&newer, None), Err(refused));
        let with_emphasis = ini.replace("audioEmphasis=-1", "audioEmphasis=1");
        assert!(
            import(&with_emphasis, None)
                .unwrap()
                .not_imported
                .contains(&NotImported::AudioEmphasis)
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
