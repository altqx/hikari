use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_document::document_files::{DocumentFiles, DocumentStagedOpen, FileReadPort, ReadError};
use hikari_document::{
    DestinationKey, DocumentId, DocumentSession, FilePort, PermitId, Selection, WriteOutcome,
};
use hikari_settings::{
    Defaults, FileStore, ParseFailure, SettingValue, WindowId, check_file_version, convert_once,
    ids,
};
use hikari_subtitle::{LineId, SubtitleFormat};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::associated_files::saved_view;
use crate::recent_files::{OpenKind, RecentFiles, is_missing_local_file, open_kind_of};
use crate::session_file::{decode_session_bytes, parse_session};
use crate::side_bars::{SideBars, parse_side_bars, side_bars_json};
use crate::workspace::Workspace;

/// Supported schema version for `last-session.json` and `.hksession` files.
pub const SESSION_JSON_VERSION: i64 = 1;

/// Maximum byte size accepted when reading a session or subtitle file.
pub const MAX_SESSION_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Lock file name guarding legacy `LastSession.txt` conversion in a profile folder.
pub const LAST_SESSION_LOCK_NAME: &str = ".last-session.lock";

const MAX_TEMP_ATTEMPTS: u32 = 32;
const UNTITLED_TITLE: &str = "Untitled";
const DEFAULT_TAB_TEXT_MAX_CHARS: usize = 40;
const DUMMY_AUDIO_SAMPLE_RATE: i64 = 44_100;
const MAIN_WINDOW: WindowId = WindowId(0);
const DEFAULT_SESSION_PROGRAM: &str = "HikariSub 0.1.0";

static SESSION_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Window geometry persisted per window in a JSON session file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionGeometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// One window entry in a JSON session file, preserving unknown forward-compatible keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionWindow {
    pub geometry: Option<SessionGeometry>,
    pub maximized: bool,
    pub current_tab: Option<usize>,
    pub project: String,
    pub side_bars: Option<SideBars>,
    pub unknown: String,
}

/// One tab record in a JSON or legacy session document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTabRecord {
    pub video: String,
    pub position: i32,
    pub subtitles: String,
    pub active: i32,
    pub scroll: i32,
    pub audio: String,
    pub keyframes: String,
    pub timecodes: String,
    pub layout: String,
    pub window: usize,
}

/// Parsed JSON or legacy session file with multi-window metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDocument {
    pub header: String,
    pub closed: bool,
    pub tabs: Vec<SessionTabRecord>,
    pub active_tab: Option<usize>,
    pub windows: Vec<SessionWindow>,
}

/// Parsed `?dummy:...` synthetic video specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DummyVideoSpec {
    pub fps: f64,
    pub frames: i32,
    pub width: i32,
    pub height: i32,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub pattern: bool,
}

impl DummyVideoSpec {
    /// Returns the number of PCM frames of silence matching this dummy video at `sample_rate` Hz.
    pub fn audio_samples(&self, sample_rate: i64) -> u64 {
        if self.fps <= 0.0 || self.frames <= 0 || sample_rate <= 0 {
            return 0;
        }
        let duration_secs = f64::from(self.frames) / self.fps;
        let samples = (duration_secs * (sample_rate as f64)).round();
        if samples.is_finite() && samples >= 0.0 {
            samples as u64
        } else {
            0
        }
    }
}

/// Per-tab arrangement preset and optional serialized dock payload stored in sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabArrangement {
    pub preset: String,
    pub payload: String,
}

impl TabArrangement {
    pub fn new(preset: impl Into<String>) -> Self {
        Self {
            preset: preset.into(),
            payload: String::new(),
        }
    }

    pub fn serialise(&self) -> String {
        let mut map = JsonMap::new();
        map.insert(
            String::from("preset"),
            JsonValue::String(self.preset.clone()),
        );
        if !self.payload.is_empty() {
            map.insert(
                String::from("payload"),
                JsonValue::String(self.payload.clone()),
            );
        }
        serde_json::to_string(&JsonValue::Object(map)).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Option<Self> {
        let value: JsonValue = serde_json::from_str(text).ok()?;
        let obj = value.as_object()?;
        let preset = obj.get("preset")?.as_str()?.to_owned();
        if preset.is_empty() {
            return None;
        }
        let payload = obj
            .get("payload")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_owned();
        Some(Self { preset, payload })
    }
}

/// One tab row projected for the tab bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabBarRow {
    pub id: DocumentId,
    pub label: String,
    pub title: String,
    pub modified: bool,
    pub current: bool,
    pub reference: bool,
    pub tip: String,
    pub video: String,
}

/// Kind of missing file remembered during a partial session restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreKind {
    Subtitles,
    Video,
    Audio,
    Keyframes,
    Timecodes,
}

impl RestoreKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Subtitles => "subtitles",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Keyframes => "keyframes",
            Self::Timecodes => "timecodes",
        }
    }
}

/// One unresolved file entry surfaced after partial session restoration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedRestoreRow {
    pub row: usize,
    pub tab: Option<usize>,
    pub title: String,
    pub kind: RestoreKind,
    pub path: String,
}

/// Startup session recovery prompt mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupPrompt {
    Crash,
    Ask,
    Load,
}

impl StartupPrompt {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Crash => "crash",
            Self::Ask => "ask",
            Self::Load => "load",
        }
    }
}

/// Result of reviewing a session file prior to closing open tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionReviewResult {
    pub ok: bool,
    pub problem: Option<String>,
    pub network_hosts: Vec<String>,
    pub rows: Vec<SessionUnsavedRow>,
}

/// Result of saving an external session file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveSessionError {
    Exists,
    ReadOnly,
    Failed,
}

/// One unsaved document row returned by close or session review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUnsavedRow {
    pub id: DocumentId,
    pub title: String,
    pub untitled: bool,
}

/// User decision for one document in a close review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCloseChoice {
    pub id: DocumentId,
    pub save: bool,
    pub path: Option<PathBuf>,
}

impl SessionCloseChoice {
    pub const fn discard(id: DocumentId) -> Self {
        Self {
            id,
            save: false,
            path: None,
        }
    }
}

/// Action queued to execute once a close review finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionCloseThen {
    Close,
    Open,
    Session,
    Tab,
    All,
}

/// Recent-file row shown on the Home page, preserving missing entries and opened timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeRecentRow {
    pub path: PathBuf,
    pub name: String,
    pub folder: PathBuf,
    pub opened_ms: Option<i64>,
    pub missing: bool,
}

/// Recent-file row shown in the Recent Subtitles menu (existing local entries only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentMenuRow {
    pub path: PathBuf,
    pub label: String,
}

/// Classification result for dropped paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionDropKind {
    None,
    Subtitles,
    Video,
    Session,
    Files,
}

/// Result returned by [`SessionTabsController::open_dropped`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDropResult {
    pub kind: SessionDropKind,
    pub path: Option<PathBuf>,
}

/// Video session state tracked per window for restored seeks and frame reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoLoadState {
    Closed,
    Opening,
    Ready,
}

/// Active window video state snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveVideoState {
    pub state: VideoLoadState,
    pub path: String,
    pub dummy: bool,
    pub shown_frame: Option<i32>,
    pub timecodes_file: String,
    pub exact_timebase: bool,
    pub replaced_frame_times: bool,
    frame_times_ms: Vec<i32>,
    fps_num: i64,
    fps_den: i64,
}

impl Default for ActiveVideoState {
    fn default() -> Self {
        Self {
            state: VideoLoadState::Closed,
            path: String::new(),
            dummy: false,
            shown_frame: None,
            timecodes_file: String::new(),
            exact_timebase: false,
            replaced_frame_times: false,
            frame_times_ms: Vec::new(),
            fps_num: 25,
            fps_den: 1,
        }
    }
}

impl ActiveVideoState {
    pub fn has_video(&self) -> bool {
        self.state == VideoLoadState::Ready && !self.path.is_empty()
    }

    /// Returns the timestamp in milliseconds for `frame`.
    pub fn ms_at(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        if let Ok(idx) = usize::try_from(frame)
            && let Some(&ms) = self.frame_times_ms.get(idx)
        {
            return ms;
        }
        if self.fps_num <= 0 || self.fps_den <= 0 {
            return 0;
        }
        let ms = (i64::from(frame) * 1000 * self.fps_den) / self.fps_num;
        i32::try_from(ms).unwrap_or(0)
    }

    /// Returns the nearest frame index for timestamp `ms`.
    pub fn frame_at_ms(&self, ms: i32) -> i32 {
        if ms <= 0 {
            return 0;
        }
        if !self.frame_times_ms.is_empty() {
            let mut best = 0usize;
            let mut best_diff = i64::MAX;
            for (idx, &t) in self.frame_times_ms.iter().enumerate() {
                let diff = (i64::from(t) - i64::from(ms)).abs();
                if diff < best_diff {
                    best_diff = diff;
                    best = idx;
                }
            }
            return i32::try_from(best).unwrap_or(0);
        }
        if self.fps_num <= 0 || self.fps_den <= 0 {
            return 0;
        }
        let f = (i64::from(ms) * self.fps_num + 500 * self.fps_den) / (1000 * self.fps_den);
        i32::try_from(f.max(0)).unwrap_or(0)
    }
}

/// Active window audio state snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveAudioState {
    pub path: String,
    pub ready: bool,
    pub sample_count: u64,
}

impl ActiveAudioState {
    pub fn has_audio(&self) -> bool {
        !self.path.is_empty()
    }
}

/// Exclusive cooperative lock guarding legacy `LastSession.txt` migration.
pub struct LastSessionLock {
    _file: File,
}

impl LastSessionLock {
    /// Attempts a non-blocking exclusive lock on `<folder>/.last-session.lock`, refusing symlinks.
    pub fn try_lock(folder: &Path) -> io::Result<Option<Self>> {
        if !folder.as_os_str().is_empty() {
            fs::create_dir_all(folder)?;
        }
        let path = folder.join(LAST_SESSION_LOCK_NAME);
        if is_symlink(&path) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "lock path is a symlink",
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        if is_symlink(&path) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "lock path is a symlink",
            ));
        }
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err),
        }
    }
}

/// Returns whether `path` is a `?dummy...` synthetic video descriptor.
pub fn is_dummy_video(path: &str) -> bool {
    path.starts_with('?')
}

/// Returns whether `name` is a synthetic dummy audio descriptor.
pub fn is_dummy_audio_name(name: &str) -> bool {
    name.starts_with("dummy")
}

/// Builds the canonical dummy silence audio descriptor for `samples` PCM frames.
pub fn dummy_audio_name(samples: u64) -> String {
    format!("dummy-audio:silence?sr={DUMMY_AUDIO_SAMPLE_RATE}&bd=16&ch=1&ln={samples}")
}

/// Parses the sample length `ln=` parameter from a dummy audio descriptor.
pub fn parse_dummy_audio_samples(name: &str) -> Option<u64> {
    if !is_dummy_audio_name(name) {
        return None;
    }
    let query = name.split_once('?')?.1;
    for part in query.split('&') {
        if let Some(val) = part.strip_prefix("ln=") {
            return val.parse::<u64>().ok();
        }
    }
    None
}

/// Parses a legacy `?dummy:<fps>:<frames>:<w>:<h>:<r>:<g>:<b>:<c?>` video string.
pub fn parse_dummy_video(text: &str) -> Option<DummyVideoSpec> {
    let tokens: Vec<&str> = text.split(':').collect();
    if tokens.len() < 9 || tokens[0] != "?dummy" {
        return None;
    }
    let fps = parse_dummy_fps(tokens[1])?;
    let frames = parse_c_int(tokens[2]);
    if frames < 1 {
        return None;
    }
    let width = parse_c_int(tokens[3]);
    let height = parse_c_int(tokens[4]);
    if width <= 0 || height <= 0 {
        return None;
    }
    let red = (parse_c_int(tokens[5]) & 0xFF) as u8;
    let green = (parse_c_int(tokens[6]) & 0xFF) as u8;
    let blue = (parse_c_int(tokens[7]) & 0xFF) as u8;
    let pattern = tokens[8] == "c";
    Some(DummyVideoSpec {
        fps,
        frames,
        width,
        height,
        red,
        green,
        blue,
        pattern,
    })
}

fn parse_dummy_fps(text: &str) -> Option<f64> {
    if let Ok(v) = text.trim().parse::<f64>()
        && v.is_finite()
        && v > 0.0
    {
        return Some(v);
    }
    let (num_s, den_s) = text.split_once('/')?;
    let num: i32 = num_s.trim().parse().ok()?;
    let den: i32 = den_s.trim().parse().ok()?;
    if num <= 0 || den <= 0 {
        return None;
    }
    Some(f64::from(num) / f64::from(den))
}

fn parse_c_int(text: &str) -> i32 {
    let trimmed = text.trim_start();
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
        return 0;
    }
    trimmed[..i].parse::<i64>().unwrap_or(0) as i32
}

/// Parses a `# timecode format v2` file into millisecond frame timestamps.
pub fn parse_timecodes_v2(text: &str) -> Option<Vec<i32>> {
    let mut lines = text.lines();
    let header = lines.next()?.trim();
    if !header.starts_with("# timecode format v2") {
        return None;
    }
    let mut times = Vec::new();
    for raw in lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let val: f64 = trimmed.parse().ok()?;
        if !val.is_finite() {
            return None;
        }
        times.push(val.round() as i32);
    }
    (!times.is_empty()).then_some(times)
}

/// Returns the remote host or device target if `path` could reach another computer, or `None` for local paths.
pub fn network_target(path: &str) -> Option<String> {
    let chars: Vec<char> = path.chars().collect();
    let is_sep = |idx: usize| chars.get(idx).is_some_and(|&c| c == '\\' || c == '/');
    if !is_sep(0) || !is_sep(1) {
        return None;
    }
    let extract_host = |rest: &str| -> String {
        let end = rest.find(['\\', '/']).unwrap_or(rest.len());
        let name = &rest[..end];
        if name.is_empty() {
            path.to_owned()
        } else {
            name.to_owned()
        }
    };
    let device = chars.len() > 3 && matches!(chars[2], '?' | '.') && is_sep(3);
    if !device {
        let rest: String = chars[2..].iter().collect();
        return Some(extract_host(&rest));
    }
    let rest: String = chars[4..].iter().collect();
    let rest_bytes = rest.as_bytes();
    if rest_bytes.len() >= 2 && rest_bytes[0].is_ascii_alphabetic() && rest_bytes[1] == b':' {
        return None;
    }
    if rest.len() > 3
        && rest[..3].eq_ignore_ascii_case("UNC")
        && matches!(rest_bytes.get(3), Some(b'\\' | b'/'))
    {
        return Some(extract_host(&rest[4..]));
    }
    Some(path.to_owned())
}

/// Collects unique network hosts referenced by any tab in `session`, deduplicated case-insensitively.
pub fn network_hosts(session: &SessionDocument) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for tab in &session.tabs {
        for field in [
            &tab.subtitles,
            &tab.video,
            &tab.audio,
            &tab.keyframes,
            &tab.timecodes,
        ] {
            if let Some(target) = network_target(field)
                && !hosts.iter().any(|h| h.eq_ignore_ascii_case(&target))
            {
                hosts.push(target);
            }
        }
    }
    hosts
}

fn is_json_session(mut bytes: &[u8]) -> bool {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        bytes = rest;
    }
    bytes
        .iter()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        == Some(&b'{')
}

/// Parses either a JSON (`.hksession` / `last-session.json`) or legacy (`.kls` / `LastSession.txt`) session payload.
pub fn read_session(bytes: &[u8]) -> Result<SessionDocument, ParseFailure> {
    if is_json_session(bytes) {
        read_json_session(bytes)
    } else {
        read_legacy_session(bytes)
    }
}

fn read_legacy_session(bytes: &[u8]) -> Result<SessionDocument, ParseFailure> {
    let Some(text) = decode_session_bytes(bytes) else {
        return Err(ParseFailure {
            line: 0,
            column: 0,
            message: String::from("Session file is corrupt."),
        });
    };
    let Some(legacy) = parse_session(&text) else {
        return Err(ParseFailure {
            line: 0,
            column: 0,
            message: String::from("Session file is corrupt."),
        });
    };
    let tabs: Vec<SessionTabRecord> = legacy
        .tabs
        .into_iter()
        .map(|t| SessionTabRecord {
            video: t.video,
            position: t.position,
            subtitles: t.subtitles,
            active: t.active,
            scroll: t.scroll,
            audio: t.audio,
            keyframes: t.keyframes,
            timecodes: String::new(),
            layout: t.layout,
            window: 0,
        })
        .collect();
    let active_tab = (!tabs.is_empty()).then(|| tabs.len() - 1);
    Ok(SessionDocument {
        header: legacy.header,
        closed: legacy.closed,
        tabs,
        active_tab,
        windows: Vec::new(),
    })
}

fn json_i64_exact(value: &JsonValue) -> Option<i64> {
    if let Some(i) = value.as_i64() {
        return Some(i);
    }
    if let Some(u) = value.as_u64() {
        return i64::try_from(u).ok();
    }
    if let Some(f) = value.as_f64()
        && f.is_finite()
        && f.fract() == 0.0
        && f >= (i64::MIN as f64)
        && f <= (i64::MAX as f64)
    {
        return Some(f as i64);
    }
    None
}

fn json_i32_exact(value: &JsonValue) -> Option<i32> {
    json_i64_exact(value).and_then(|v| i32::try_from(v).ok())
}

fn read_tab_text(
    obj: &JsonMap<String, JsonValue>,
    key: &'static str,
    dst: &mut String,
    wrong: &mut Option<&'static str>,
) {
    if let Some(v) = obj.get(key) {
        if let Some(s) = v.as_str() {
            *dst = s.to_owned();
        } else if wrong.is_none() {
            *wrong = Some(key);
        }
    }
}

fn read_tab_int(
    obj: &JsonMap<String, JsonValue>,
    key: &'static str,
    dst: &mut i32,
    wrong: &mut Option<&'static str>,
) {
    if let Some(v) = obj.get(key) {
        if let Some(n) = json_i32_exact(v) {
            *dst = n;
        } else if wrong.is_none() {
            *wrong = Some(key);
        }
    }
}

fn read_json_session(mut bytes: &[u8]) -> Result<SessionDocument, ParseFailure> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        bytes = rest;
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ParseFailure {
        line: 1,
        column: 1,
        message: String::from("It is not valid JSON: invalid UTF-8."),
    })?;
    let doc: JsonValue = serde_json::from_str(text).map_err(|err| ParseFailure {
        line: err.line(),
        column: err.column(),
        message: format!("It is not valid JSON: {err}."),
    })?;
    let Some(obj) = doc.as_object() else {
        return Err(ParseFailure {
            line: 1,
            column: 1,
            message: String::from("It is not a session file."),
        });
    };
    let version = obj.get("version").and_then(json_i64_exact);
    if let Some(failure) = check_file_version(version, SESSION_JSON_VERSION) {
        return Err(failure);
    }
    let Some(tabs_array) = obj.get("tabs").and_then(JsonValue::as_array) else {
        return Err(ParseFailure {
            line: 0,
            column: 0,
            message: String::from("\u{201C}tabs\u{201D} is not a list."),
        });
    };

    let mut session = SessionDocument {
        header: obj
            .get("program")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_owned(),
        closed: true,
        tabs: Vec::new(),
        active_tab: None,
        windows: Vec::new(),
    };

    if let Some(closed_val) = obj.get("closed") {
        let Some(b) = closed_val.as_bool() else {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: String::from("\u{201C}closed\u{201D} is not true or false."),
            });
        };
        session.closed = b;
    }

    if let Some(windows_val) = obj.get("windows") {
        let Some(windows_array) = windows_val.as_array() else {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: String::from("\u{201C}windows\u{201D} is not a list."),
            });
        };
        for (idx, value) in windows_array.iter().enumerate() {
            let where_num = idx + 1;
            let Some(w) = value.as_object() else {
                return Err(ParseFailure {
                    line: 0,
                    column: 0,
                    message: format!("Window {where_num} is not an object."),
                });
            };
            let wrong_type = |key: &str| ParseFailure {
                line: 0,
                column: 0,
                message: format!("Window {where_num}: \u{201C}{key}\u{201D} has the wrong type."),
            };
            let mut window = SessionWindow::default();
            let mut gx = None;
            let mut gy = None;
            let mut gw = None;
            let mut gh = None;
            for (key, slot) in [
                ("x", &mut gx),
                ("y", &mut gy),
                ("width", &mut gw),
                ("height", &mut gh),
            ] {
                if let Some(v) = w.get(key) {
                    let Some(num) = json_i32_exact(v) else {
                        return Err(wrong_type(key));
                    };
                    *slot = Some(num);
                }
            }
            if let (Some(x), Some(y), Some(width), Some(height)) = (gx, gy, gw, gh) {
                window.geometry = Some(SessionGeometry {
                    x,
                    y,
                    width,
                    height,
                });
            }
            if let Some(v) = w.get("maximized") {
                let Some(b) = v.as_bool() else {
                    return Err(wrong_type("maximized"));
                };
                window.maximized = b;
            }
            if let Some(v) = w.get("project") {
                let Some(s) = v.as_str() else {
                    return Err(wrong_type("project"));
                };
                window.project = s.to_owned();
            }
            if let Some(v) = w.get("sideBars")
                && v.is_object()
                && let Ok(compact) = serde_json::to_string(v)
            {
                window.side_bars = parse_side_bars(&compact);
            }
            let mut unknown_map = JsonMap::new();
            for (k, v) in w {
                if !matches!(
                    k.as_str(),
                    "x" | "y" | "width" | "height" | "maximized" | "project" | "sideBars"
                ) {
                    unknown_map.insert(k.clone(), v.clone());
                }
            }
            if !unknown_map.is_empty() {
                window.unknown =
                    serde_json::to_string(&JsonValue::Object(unknown_map)).unwrap_or_default();
            }
            session.windows.push(window);
        }
    }

    for (i, value) in tabs_array.iter().enumerate() {
        let where_num = i + 1;
        let Some(t) = value.as_object() else {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: format!("Tab {where_num} is not an object."),
            });
        };
        let mut wrong: Option<&str> = None;
        let mut tab = SessionTabRecord::default();

        read_tab_text(t, "subtitles", &mut tab.subtitles, &mut wrong);
        read_tab_text(t, "video", &mut tab.video, &mut wrong);
        read_tab_int(t, "position", &mut tab.position, &mut wrong);
        read_tab_text(t, "audio", &mut tab.audio, &mut wrong);
        read_tab_text(t, "keyframes", &mut tab.keyframes, &mut wrong);
        read_tab_text(t, "timecodes", &mut tab.timecodes, &mut wrong);
        read_tab_int(t, "activeLine", &mut tab.active, &mut wrong);
        read_tab_int(t, "scroll", &mut tab.scroll, &mut wrong);

        if let Some(layout_val) = t.get("layout") {
            if layout_val.is_object() {
                tab.layout = serde_json::to_string(layout_val).unwrap_or_default();
            } else if wrong.is_none() {
                wrong = Some("layout");
            }
        }
        let active = match t.get("active") {
            None => false,
            Some(v) => match v.as_bool() {
                Some(b) => b,
                None => {
                    if wrong.is_none() {
                        wrong = Some("active");
                    }
                    false
                }
            },
        };
        let mut window_idx = 0i32;
        read_tab_int(t, "window", &mut window_idx, &mut wrong);
        if window_idx < 0 && wrong.is_none() {
            wrong = Some("window");
        }
        let current = match t.get("current") {
            None => false,
            Some(v) => match v.as_bool() {
                Some(b) => b,
                None => {
                    if wrong.is_none() {
                        wrong = Some("current");
                    }
                    false
                }
            },
        };
        if let Some(key) = wrong {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: format!("Tab {where_num}: \u{201C}{key}\u{201D} has the wrong type."),
            });
        }
        if active && session.active_tab.is_none() {
            session.active_tab = Some(i);
        }
        if let Ok(w_idx) = usize::try_from(window_idx)
            && w_idx < session.windows.len()
        {
            tab.window = w_idx;
            if current && session.windows[w_idx].current_tab.is_none() {
                session.windows[w_idx].current_tab = Some(i);
            }
        }
        session.tabs.push(tab);
    }

    Ok(session)
}

/// Serializes `session` to indented JSON (`.hksession` / `last-session.json` schema v1).
pub fn write_session_json(session: &SessionDocument, closed: Option<bool>) -> String {
    let mut root = JsonMap::new();
    root.insert(
        String::from("version"),
        JsonValue::Number(SESSION_JSON_VERSION.into()),
    );
    root.insert(
        String::from("program"),
        JsonValue::String(session.header.clone()),
    );
    if let Some(c) = closed {
        root.insert(String::from("closed"), JsonValue::Bool(c));
    }
    if !session.windows.is_empty() {
        let mut windows = Vec::with_capacity(session.windows.len());
        for window in &session.windows {
            let mut w = serde_json::from_str::<JsonValue>(&window.unknown)
                .ok()
                .and_then(|v| match v {
                    JsonValue::Object(map) => Some(map),
                    _ => None,
                })
                .unwrap_or_default();
            if let Some(g) = window.geometry {
                w.insert(String::from("x"), JsonValue::Number(g.x.into()));
                w.insert(String::from("y"), JsonValue::Number(g.y.into()));
                w.insert(String::from("width"), JsonValue::Number(g.width.into()));
                w.insert(String::from("height"), JsonValue::Number(g.height.into()));
            }
            w.insert(String::from("maximized"), JsonValue::Bool(window.maximized));
            if !window.project.is_empty() {
                w.insert(
                    String::from("project"),
                    JsonValue::String(window.project.clone()),
                );
            }
            if let Some(ref bars) = window.side_bars
                && let Ok(JsonValue::Object(obj)) =
                    serde_json::from_str::<JsonValue>(&side_bars_json(bars))
            {
                w.insert(String::from("sideBars"), JsonValue::Object(obj));
            }
            windows.push(JsonValue::Object(w));
        }
        root.insert(String::from("windows"), JsonValue::Array(windows));
    }
    let mut tabs = Vec::with_capacity(session.tabs.len());
    for (i, tab) in session.tabs.iter().enumerate() {
        let mut t = JsonMap::new();
        if session.active_tab == Some(i) {
            t.insert(String::from("active"), JsonValue::Bool(true));
        }
        if tab.window > 0 {
            t.insert(String::from("window"), JsonValue::Number(tab.window.into()));
        }
        if session.windows.iter().any(|w| w.current_tab == Some(i)) {
            t.insert(String::from("current"), JsonValue::Bool(true));
        }
        t.insert(
            String::from("subtitles"),
            JsonValue::String(tab.subtitles.clone()),
        );
        t.insert(String::from("video"), JsonValue::String(tab.video.clone()));
        t.insert(
            String::from("position"),
            JsonValue::Number(tab.position.into()),
        );
        if !tab.audio.is_empty() && tab.audio != tab.video {
            t.insert(String::from("audio"), JsonValue::String(tab.audio.clone()));
        }
        if !tab.keyframes.is_empty() {
            t.insert(
                String::from("keyframes"),
                JsonValue::String(tab.keyframes.clone()),
            );
        }
        if !tab.timecodes.is_empty() {
            t.insert(
                String::from("timecodes"),
                JsonValue::String(tab.timecodes.clone()),
            );
        }
        t.insert(
            String::from("activeLine"),
            JsonValue::Number(tab.active.into()),
        );
        t.insert(String::from("scroll"), JsonValue::Number(tab.scroll.into()));
        if !tab.layout.is_empty()
            && let Ok(JsonValue::Object(layout_obj)) =
                serde_json::from_str::<JsonValue>(&tab.layout)
        {
            t.insert(String::from("layout"), JsonValue::Object(layout_obj));
        }
        tabs.push(JsonValue::Object(t));
    }
    root.insert(String::from("tabs"), JsonValue::Array(tabs));
    serde_json::to_string_pretty(&JsonValue::Object(root)).unwrap_or_default()
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| !m.file_type().is_symlink() && m.is_file())
        .unwrap_or(false)
}

fn read_regular_bytes_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, ReadError> {
    let meta = fs::symlink_metadata(path).map_err(map_io_read_error)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(ReadError::AccessDenied);
    }
    let file = File::open(path).map_err(map_io_read_error)?;
    let opened = file.metadata().map_err(map_io_read_error)?;
    if !opened.is_file() {
        return Err(ReadError::AccessDenied);
    }
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut buf = Vec::new();
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(map_io_read_error)?;
    if buf.len() > max_bytes {
        return Err(ReadError::Failed);
    }
    Ok(buf)
}

fn map_io_read_error(err: io::Error) -> ReadError {
    match err.kind() {
        ErrorKind::NotFound => ReadError::NotFound,
        ErrorKind::PermissionDenied => ReadError::AccessDenied,
        _ => ReadError::Failed,
    }
}

fn temp_path_for(path: &Path, tag: &str) -> PathBuf {
    let seq = SESSION_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut name = OsString::from(".");
    if let Some(file_name) = path.file_name() {
        name.push(file_name);
    } else {
        name.push("hikari");
    }
    name.push(format!(".{tag}-{pid}-{seq}"));
    path.with_file_name(name)
}

fn create_temp_file(path: &Path) -> io::Result<(PathBuf, File)> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let candidate = temp_path_for(path, "hikari-tmp");
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file",
    ))
}

#[cfg(windows)]
fn replace_file_safely(temp_path: &Path, target: &Path) -> io::Result<()> {
    match fs::rename(temp_path, target) {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::AlreadyExists | ErrorKind::PermissionDenied
            ) =>
        {
            let existing = fs::symlink_metadata(target)?;
            if existing.file_type().is_symlink() || !existing.is_file() {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    "refused to overwrite non-regular target",
                ));
            }
            let backup = temp_path_for(target, "hikari-bak");
            fs::rename(target, &backup)?;
            match fs::rename(temp_path, target) {
                Ok(()) => {
                    let _ = fs::remove_file(&backup);
                    Ok(())
                }
                Err(rename_err) => {
                    let _ = fs::rename(&backup, target);
                    Err(rename_err)
                }
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(not(windows))]
fn replace_file_safely(temp_path: &Path, target: &Path) -> io::Result<()> {
    fs::rename(temp_path, target)
}

fn atomic_write_preserving_permissions(
    path: &Path,
    bytes: &[u8],
    permissions_of: Option<&Path>,
) -> io::Result<WriteOutcome> {
    let existing_permissions = match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(io::Error::new(
                    ErrorKind::PermissionDenied,
                    "refused to write through symlink or non-regular file",
                ));
            }
            Some(meta.permissions())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => permissions_of
            .and_then(|src| fs::symlink_metadata(src).ok())
            .filter(|m| !m.file_type().is_symlink() && m.is_file())
            .map(|m| m.permissions()),
        Err(err) => return Err(err),
    };

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let (temp_path, mut file) = create_temp_file(path)?;
    let write_result = (|| -> io::Result<bool> {
        if let Some(permissions) = existing_permissions {
            let _ = fs::set_permissions(&temp_path, permissions);
        }
        file.write_all(bytes)?;
        let synced = file.sync_all().is_ok();
        Ok(synced)
    })();
    drop(file);

    let synced = match write_result {
        Ok(synced) => synced,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }
    };

    if let Err(err) = replace_file_safely(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    Ok(if synced {
        WriteOutcome::Written
    } else {
        WriteOutcome::DurabilityUncertain
    })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn broken_backup_path(path: &Path) -> PathBuf {
    let mut candidate = with_suffix(path, ".broken");
    let mut n = 2u32;
    while candidate.exists() {
        candidate = with_suffix(path, &format!(".broken-{n}"));
        n += 1;
    }
    candidate
}

fn session_problem_text(file_name: &str, failure: &ParseFailure) -> String {
    if failure.line > 0 {
        format!("{file_name}, line {}: {}", failure.line, failure.message)
    } else {
        format!("{file_name}: {}", failure.message)
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct SessionFileReader;

impl FileReadPort for SessionFileReader {
    fn read(&self, destination: &DestinationKey) -> Result<Vec<u8>, ReadError> {
        read_regular_bytes_bounded(Path::new(&destination.0), MAX_SESSION_FILE_BYTES)
    }
}

#[derive(Debug, Default)]
struct SessionFilePort {
    completions: Vec<(PermitId, WriteOutcome)>,
}

impl SessionFilePort {
    fn take_completions(&mut self) -> Vec<(PermitId, WriteOutcome)> {
        std::mem::take(&mut self.completions)
    }
}

impl FilePort for SessionFilePort {
    fn start_write(&mut self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
        let outcome =
            match atomic_write_preserving_permissions(Path::new(&destination.0), &bytes, None) {
                Ok(outcome) => outcome,
                Err(_) => WriteOutcome::Failed,
            };
        self.completions.push((permit, outcome));
    }

    fn request_cancel(&mut self, _permit: PermitId) {}
}

#[derive(Debug, Clone, Default)]
struct TabMedia {
    video: String,
    position: i32,
    audio: String,
    keyframes: String,
    timecodes: String,
    timecodes_ms: Vec<i32>,
    scroll: i32,
}

#[derive(Debug, Clone, Default)]
struct WindowPlace {
    geometry: Option<SessionGeometry>,
    maximized: bool,
    side_bars: Option<SideBars>,
    unknown: String,
    project: String,
}

#[derive(Debug, Clone)]
struct UnresolvedRestore {
    document: DocumentId,
    kind: RestoreKind,
    path: String,
    active: i32,
    position: i32,
    has_layout: bool,
}

struct PendingSession {
    tabs: Vec<SessionTabRecord>,
    staged: Vec<Option<DocumentStagedOpen>>,
    stamps: Vec<Option<(SystemTime, u64)>>,
    active_tab: Option<usize>,
    windows: Vec<SessionWindow>,
}

struct ClosingItem {
    document: DocumentId,
    save: bool,
    revision: u64,
}

/// L0 workspace coordinator for multi-tab navigation, legacy & JSON session persistence,
/// partial restore & relinking, per-tab media/scroll/arrangement tracking, side-bar persistence,
/// startup prompts, and recent-file timestamps.
pub struct SessionTabsController {
    workspace: Workspace,
    files: DocumentFiles<SessionFileReader, SessionFilePort>,
    recent: RecentFiles,
    settings: Option<FileStore>,
    profile_folder: Option<PathBuf>,
    last_session_writable: bool,
    session_had_tabs: bool,
    started_with_paths: bool,
    start_session: Option<SessionDocument>,
    session_restore_mode: i64,
    tab_text_max_chars: usize,
    tab_media: BTreeMap<DocumentId, TabMedia>,
    tab_arrangements: BTreeMap<DocumentId, TabArrangement>,
    window_places: BTreeMap<i32, WindowPlace>,
    default_side_bars_json: String,
    unresolved: Vec<UnresolvedRestore>,
    active_video: ActiveVideoState,
    active_audio: ActiveAudioState,
    pending_tab_seek: Option<(String, i32)>,
    scroll_restoring: bool,
    tab_shown_events: Vec<i32>,
    session_restored_events: Vec<usize>,
    recent_change_count: usize,
    log_entries: Vec<String>,
    layout_notice: String,
    close_then: Option<SessionCloseThen>,
    close_target: Option<DocumentId>,
    closing: Vec<ClosingItem>,
    closing_tabs: Vec<DocumentId>,
    pending_open: Option<(DocumentStagedOpen, PathBuf)>,
    pending_session: Option<PendingSession>,
}

impl Default for SessionTabsController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SessionTabsController {
    fn drop(&mut self) {
        self.end_session();
    }
}

impl SessionTabsController {
    /// Creates an in-memory session controller starting at the empty Home state.
    pub fn new() -> Self {
        Self::build(None, None)
    }

    /// Creates a session controller backed by `profile_folder` (`settings.toml`, `state.json`, `last-session.json`).
    pub fn with_profile_folder(profile_folder: impl AsRef<Path>) -> Self {
        let folder = profile_folder.as_ref().to_path_buf();
        let store = FileStore::open(&folder, Defaults::default());
        Self::build(Some(folder), Some(store))
    }

    fn build(profile_folder: Option<PathBuf>, settings: Option<FileStore>) -> Self {
        let files = DocumentFiles::new(SessionFileReader, SessionFilePort::default());
        let mut recent = RecentFiles::new();
        let mut session_restore_mode = 0i64;
        let mut tab_text_max_chars = DEFAULT_TAB_TEXT_MAX_CHARS;
        let mut default_side_bars_json = String::new();

        if let Some(ref store) = settings {
            recent.set(store.list(ids::RECENT_SUBTITLES, MAIN_WINDOW));
            let opened = store.list(ids::RECENT_SUBTITLES_OPENED, MAIN_WINDOW);
            recent.set_opened_records(&opened);
            session_restore_mode = store.integer(ids::SESSION_RESTORE, MAIN_WINDOW);
            let chars = store.integer(ids::PROGRAM_TAB_TEXT_MAX_CHARS, MAIN_WINDOW);
            if chars > 19 {
                tab_text_max_chars = usize::try_from(chars).unwrap_or(DEFAULT_TAB_TEXT_MAX_CHARS);
            }
            default_side_bars_json = store.text(ids::WORKSPACE_SIDE_BARS, MAIN_WINDOW);
        }

        let mut controller = Self {
            workspace: Workspace::new(),
            files,
            recent,
            settings,
            profile_folder,
            last_session_writable: true,
            session_had_tabs: false,
            started_with_paths: false,
            start_session: None,
            session_restore_mode,
            tab_text_max_chars,
            tab_media: BTreeMap::new(),
            tab_arrangements: BTreeMap::new(),
            window_places: BTreeMap::new(),
            default_side_bars_json,
            unresolved: Vec::new(),
            active_video: ActiveVideoState::default(),
            active_audio: ActiveAudioState::default(),
            pending_tab_seek: None,
            scroll_restoring: false,
            tab_shown_events: Vec::new(),
            session_restored_events: Vec::new(),
            recent_change_count: 0,
            log_entries: Vec::new(),
            layout_notice: String::new(),
            close_then: None,
            close_target: None,
            closing: Vec::new(),
            closing_tabs: Vec::new(),
            pending_open: None,
            pending_session: None,
        };
        controller.convert_last_session();
        controller.start_session = controller.load_last_session();
        controller
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// Switches the active window to `window`.
    pub fn activate_window(&mut self, window: i32) -> bool {
        self.workspace.activate_window(window)
    }

    pub fn target_id(&self) -> Option<DocumentId> {
        self.workspace.editing_target()
    }

    pub fn target_session(&self) -> Option<&DocumentSession> {
        let id = self.workspace.editing_target()?;
        self.files.session(id)
    }

    pub fn target_session_mut(&mut self) -> Option<&mut DocumentSession> {
        let id = self.workspace.editing_target()?;
        self.files.session_mut(id)
    }

    pub fn target_title(&self) -> Option<&str> {
        let id = self.workspace.editing_target()?;
        self.workspace.title(id)
    }

    pub fn target_untitled(&self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return true;
        };
        self.files
            .destination(id)
            .is_none_or(|dest| dest.0.is_empty())
    }

    /// Returns whether the active window is on the empty Home page (no tabs and no reference).
    pub fn home(&self) -> bool {
        let win = self.workspace.active_window();
        let has_ref = self
            .workspace
            .reference()
            .is_some_and(|r| self.workspace.window(r) == Some(win));
        self.workspace.tabs_in(win).is_empty() && !has_ref
    }

    pub fn tab_shown_events(&self) -> &[i32] {
        &self.tab_shown_events
    }

    pub fn session_restored_events(&self) -> &[usize] {
        &self.session_restored_events
    }

    pub fn recent_change_count(&self) -> usize {
        self.recent_change_count
    }

    pub fn log_history(&self) -> String {
        self.log_entries.join("\n")
    }

    pub fn layout_notice(&self) -> &str {
        &self.layout_notice
    }

    pub fn video(&self) -> &ActiveVideoState {
        &self.active_video
    }

    pub fn audio(&self) -> &ActiveAudioState {
        &self.active_audio
    }

    pub fn timecodes_file(&self) -> &str {
        &self.active_video.timecodes_file
    }

    pub fn exact_timebase(&self) -> bool {
        self.active_video.exact_timebase
    }

    pub fn last_session_path(&self) -> Option<PathBuf> {
        self.profile_folder
            .as_ref()
            .map(|dir| dir.join("last-session.json"))
    }

    pub fn session_restore(&self) -> i64 {
        self.session_restore_mode
    }

    pub fn set_session_restore(&mut self, mode: i64) {
        if self.session_restore_mode == mode {
            return;
        }
        self.session_restore_mode = mode;
        if let Some(ref mut store) = self.settings {
            let _ = store.set(ids::SESSION_RESTORE, SettingValue::Int(mode));
            let _ = store.flush();
        }
    }

    pub fn set_started_with_paths(&mut self, started: bool) {
        self.started_with_paths = started;
    }

    /// Returns the persisted side-bars JSON for `window`, falling back to `workspace.sideBars`.
    pub fn side_bars(&self, window: i32) -> String {
        if let Some(place) = self.window_places.get(&window)
            && let Some(ref bars) = place.side_bars
        {
            return side_bars_json(bars);
        }
        self.default_side_bars_json.clone()
    }

    /// Validates and applies `json` to `window` and persists `workspace.sideBars` immediately.
    pub fn set_side_bars(&mut self, window: i32, json: &str) -> bool {
        let Some(parsed) = parse_side_bars(json) else {
            return false;
        };
        let canonical = side_bars_json(&parsed);
        self.window_places.entry(window).or_default().side_bars = Some(parsed);
        self.default_side_bars_json = canonical.clone();
        if let Some(ref mut store) = self.settings {
            let _ = store.set(ids::WORKSPACE_SIDE_BARS, SettingValue::Text(canonical));
            let _ = store.flush();
        }
        true
    }

    pub fn settings_text(&self, id: &str) -> String {
        self.settings
            .as_ref()
            .map(|s| s.text(id, MAIN_WINDOW))
            .unwrap_or_default()
    }

    /// Returns tab bar rows for the active window following legacy label truncation and dirty prefixes.
    pub fn tabs(&self) -> Vec<TabBarRow> {
        let win = self.workspace.active_window();
        let target = self.workspace.current_tab(win);
        let mut rows = Vec::new();
        for id in self.workspace.tabs_in(win) {
            let title = self.workspace.title(id).unwrap_or_default().to_owned();
            let session = self.files.session(id);
            let modified = session.is_some_and(DocumentSession::is_dirty);
            let mut label = if modified {
                let cursor = session.map_or(0, DocumentSession::history_cursor);
                format!("{cursor}*{title}")
            } else {
                title.clone()
            };
            truncate_chars_in_place(&mut label, self.tab_text_max_chars);
            let video = self
                .tab_media
                .get(&id)
                .filter(|m| !m.video.is_empty())
                .map(|m| file_name_of(&m.video))
                .unwrap_or_default();
            let tip = format!("{title}\n{video}");
            rows.push(TabBarRow {
                id,
                label,
                title,
                modified,
                current: target == Some(id),
                reference: self.workspace.reference() == Some(id),
                tip,
                video,
            });
        }
        rows
    }

    pub fn tab_titles(&self) -> Vec<String> {
        self.tabs().into_iter().map(|r| r.title).collect()
    }

    pub fn current_tab(&self) -> Option<usize> {
        let target = self.workspace.editing_target()?;
        self.workspace.tabs().iter().position(|&id| id == target)
    }

    /// Returns the 0-based active line row in the editing target, or `None`.
    pub fn active_row(&self) -> Option<usize> {
        let session = self.target_session()?;
        let active = session.selection().active?;
        session
            .document()
            .lines()
            .position(|line| line.id == active)
    }

    /// Selects `line_id` as the active line of the editing target.
    pub fn select_line(&mut self, line_id: LineId) -> bool {
        let Some(session) = self.target_session_mut() else {
            return false;
        };
        session.set_selection(Selection::single(line_id))
    }

    /// Moves to the next (`step >= 0`) or previous (`step < 0`) tab, wrapping and skipping hidden references.
    pub fn change_tab(&mut self, step: i32) {
        let tabs = self.workspace.tabs();
        if tabs.len() < 2 {
            return;
        }
        let current = self.current_tab().unwrap_or(0);
        let len = tabs.len();
        let next = if step < 0 {
            if current == 0 { len - 1 } else { current - 1 }
        } else {
            (current + 1) % len
        };
        self.select_tab(next);
    }

    /// Switches editing focus to tab `index`, preserving outgoing media/position and restoring incoming tab state.
    pub fn select_tab(&mut self, index: usize) {
        let tabs = self.workspace.tabs();
        if index >= tabs.len() || self.current_tab() == Some(index) {
            return;
        }
        let previous = self.workspace.editing_target();
        self.leave_tab_media(previous);
        let next = tabs[index];
        if !self.workspace.set_editing_target(next) {
            return;
        }
        self.enter_tab_media(previous, Some(next));
    }

    /// Appends a new untitled tab and switches to it; persists `last-session.json` when `from_tab_bar` is `true`.
    pub fn add_page(&mut self, from_tab_bar: bool) -> DocumentId {
        let previous = self.workspace.editing_target();
        self.leave_tab_media(previous);
        let id = self.files.create_new();
        self.workspace.add_with_id(id, UNTITLED_TITLE, false);
        self.workspace.set_editing_target(id);
        self.tab_media.entry(id).or_default();
        self.enter_tab_media(previous, Some(id));
        if from_tab_bar {
            self.save_last_session(false);
        }
        id
    }

    /// Opens `path` as a subtitle tab, replacing an untouched untitled target or appending without stealing focus.
    pub fn open_file(&mut self, path: &Path) -> bool {
        let empty_tab = self.target_untouched_untitled();
        let Some(id) = self.open_internal(path, false) else {
            return false;
        };
        if empty_tab {
            self.replace_target(id);
        }
        self.save_last_session(false);
        true
    }

    /// Opens `path` as a hidden comparison reference document.
    pub fn open_reference(&mut self, path: &Path) -> bool {
        self.open_internal(path, true).is_some()
    }

    /// Stages opening `path` and returns any unsaved rows for target replacement.
    pub fn review_open(&mut self, path: &Path) -> SessionReviewResult {
        let abs = absolute_path(path);
        let Ok(staged) = self
            .files
            .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
        else {
            return SessionReviewResult {
                ok: false,
                problem: Some(format!("Could not open {}.", file_name_of_path(path))),
                network_hosts: Vec::new(),
                rows: Vec::new(),
            };
        };
        let rows = self.review_close(SessionCloseThen::Open);
        self.pending_open = Some((staged, abs));
        SessionReviewResult {
            ok: true,
            problem: None,
            network_hosts: Vec::new(),
            rows,
        }
    }

    /// Reviews closing a single tab at `index`.
    pub fn review_close_tab(&mut self, index: usize) -> Vec<SessionUnsavedRow> {
        let tabs = self.workspace.tabs();
        let Some(&id) = tabs.get(index) else {
            return Vec::new();
        };
        self.closing_tabs = vec![id];
        self.review_close(SessionCloseThen::Tab)
    }

    /// Reviews closing all tabs across windows.
    pub fn review_close_all(&mut self) -> Vec<SessionUnsavedRow> {
        self.review_close(SessionCloseThen::All)
    }

    /// Reviews unsaved work in scope for `then`.
    pub fn review_close(&mut self, then: SessionCloseThen) -> Vec<SessionUnsavedRow> {
        self.close_then = Some(then);
        self.closing.clear();
        if then != SessionCloseThen::Open {
            self.pending_open = None;
        }
        if then != SessionCloseThen::Session {
            self.pending_session = None;
        }
        if then != SessionCloseThen::Tab {
            self.closing_tabs.clear();
        }
        self.close_target = self.workspace.editing_target();

        let scope: Vec<DocumentId> = match then {
            SessionCloseThen::Session => self.workspace.documents(),
            SessionCloseThen::Tab => self.closing_tabs.clone(),
            SessionCloseThen::All => self.workspace.all_tabs(),
            SessionCloseThen::Close | SessionCloseThen::Open => {
                self.workspace.editing_target().into_iter().collect()
            }
        };

        let mut rows = Vec::new();
        for id in scope {
            let Some(session) = self.files.session(id) else {
                continue;
            };
            if !session.is_dirty() {
                continue;
            }
            let title = self.workspace.title(id).unwrap_or_default().to_owned();
            let untitled = self.files.destination(id).is_none_or(|d| d.0.is_empty());
            rows.push(SessionUnsavedRow {
                id,
                title,
                untitled,
            });
        }
        rows
    }

    /// Resolves a pending close review with discard or save choices and completes the transition.
    pub fn resolve_close(&mut self, choices: &[SessionCloseChoice]) -> bool {
        self.closing.clear();
        for choice in choices {
            let Some(session) = self.files.session(choice.id) else {
                continue;
            };
            let revision = session.revision();
            if choice.save {
                let save_as = choice
                    .path
                    .as_deref()
                    .map(|p| DestinationKey::new(absolute_path(p).to_string_lossy().into_owned()));
                let Ok(plan) = self.files.prepare_save(choice.id, save_as) else {
                    self.closing.clear();
                    return false;
                };
                if self.files.start_save(plan, false).is_err() {
                    self.closing.clear();
                    return false;
                }
                self.drain_writes();
            }
            self.closing.push(ClosingItem {
                document: choice.id,
                save: choice.save,
                revision,
            });
        }
        self.finish_close()
    }

    /// Completes the pending close, open-replacement, tab-close, close-all, or session-load action.
    pub fn finish_close(&mut self) -> bool {
        for item in &self.closing {
            let Some(session) = self.files.session(item.document) else {
                continue;
            };
            let ok = if item.save {
                self.files
                    .last_save(item.document)
                    .is_some_and(|s| s.outcome == Some(WriteOutcome::Written))
                    && !session.is_dirty()
            } else {
                session.revision() == item.revision && session.draft_line().is_none()
            };
            if !ok {
                return false;
            }
        }
        let then = self.close_then.take();
        self.close_target = None;
        self.closing.clear();

        match then {
            Some(SessionCloseThen::Open) => {
                if let Some((staged, path)) = self.pending_open.take() {
                    if let Some(id) = self.publish(staged, &path, false) {
                        self.replace_target(id);
                    } else {
                        self.close_editing_target();
                    }
                    self.save_last_session(false);
                }
            }
            Some(SessionCloseThen::Session) => {
                self.apply_session();
            }
            Some(SessionCloseThen::Tab) => {
                let closing = std::mem::take(&mut self.closing_tabs);
                for id in closing {
                    self.close_document(id);
                }
            }
            Some(SessionCloseThen::All) => {
                self.close_all_tabs();
            }
            Some(SessionCloseThen::Close) => {
                self.close_editing_target();
            }
            None => {}
        }
        true
    }

    /// Cancels any pending close, open, or session review.
    pub fn cancel_close(&mut self) {
        self.closing.clear();
        self.close_then = None;
        self.close_target = None;
        self.closing_tabs.clear();
        self.pending_open = None;
        self.pending_session = None;
    }

    /// Closes the current editing target, passing focus to the next or last remaining tab.
    pub fn close_editing_target(&mut self) -> bool {
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        self.close_document(target);
        true
    }

    /// Marks the grid scroll restoration handshake complete so subsequent scroll updates are recorded.
    pub fn scroll_restored(&mut self) {
        self.scroll_restoring = false;
    }

    /// Records the grid's current scroll row for the active tab (ignored while restoring after a tab switch).
    pub fn set_target_scroll(&mut self, row: i32) {
        if self.scroll_restoring {
            return;
        }
        if let Some(target) = self.workspace.editing_target() {
            self.tab_media.entry(target).or_default().scroll = row.max(0);
        }
    }

    /// Opens a video path (real file or `?dummy:...`) for the active tab; creates an untitled tab when on Home.
    pub fn open_video(&mut self, path: &str) -> bool {
        if self.workspace.editing_target().is_none() {
            if !self.home() {
                return false;
            }
            self.add_page(false);
        }
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        let dummy_spec = if is_dummy_video(path) {
            let Some(spec) = parse_dummy_video(path) else {
                return false;
            };
            Some(spec)
        } else {
            if !is_regular_file(Path::new(path)) {
                return false;
            }
            None
        };
        self.pending_tab_seek = None;
        self.active_video.state = VideoLoadState::Ready;
        self.active_video.path = path.to_owned();
        self.active_video.dummy = dummy_spec.is_some();
        self.active_video.shown_frame = Some(0);
        if let Some(spec) = dummy_spec {
            self.active_video.fps_num = (spec.fps * 1000.0).round() as i64;
            self.active_video.fps_den = 1000;
            let samples = spec.audio_samples(DUMMY_AUDIO_SAMPLE_RATE);
            let silence = dummy_audio_name(samples);
            self.active_audio = ActiveAudioState {
                path: silence,
                ready: true,
                sample_count: samples,
            };
        } else {
            self.active_video.fps_num = 24000;
            self.active_video.fps_den = 1001;
        }
        let media = self.tab_media.entry(target).or_default();
        media.video = path.to_owned();
        media.position = 0;
        if dummy_spec.is_some() {
            media.audio.clear();
        }
        true
    }

    /// Opens dummy silence audio; creates an untitled tab when on Home.
    pub fn open_dummy_audio(&mut self) -> bool {
        if self.workspace.editing_target().is_none() {
            if !self.home() {
                return false;
            }
            self.add_page(false);
        }
        let samples = 44_100 * 60;
        let name = dummy_audio_name(samples);
        self.active_audio = ActiveAudioState {
            path: name.clone(),
            ready: true,
            sample_count: samples,
        };
        if let Some(target) = self.workspace.editing_target() {
            self.tab_media.entry(target).or_default().audio = name;
        }
        true
    }

    /// Seeks the active video to `frame`, clearing any pending restored seek.
    pub fn show_frame_at(&mut self, frame: i32) -> bool {
        if !self.active_video.has_video() || frame < 0 {
            return false;
        }
        self.active_video.shown_frame = Some(frame);
        self.pending_tab_seek = None;
        if let Some(target) = self.workspace.editing_target() {
            let ms = self.active_video.ms_at(frame);
            self.tab_media.entry(target).or_default().position = ms;
        }
        true
    }

    /// Completes a deferred video open/seek started by session restore, moving video from `Opening` to `Ready`.
    pub fn finish_pending_video_open(&mut self) -> bool {
        if self.active_video.state != VideoLoadState::Opening {
            return false;
        }
        self.active_video.state = VideoLoadState::Ready;
        let seek_ms = self
            .pending_tab_seek
            .take()
            .filter(|(p, _)| p == &self.active_video.path)
            .map(|(_, ms)| ms)
            .unwrap_or(0);
        let frame = self.active_video.frame_at_ms(seek_ms);
        self.active_video.shown_frame = Some(frame);
        true
    }

    /// Loads a timecodes v2 file for the active tab.
    pub fn open_timecodes_file(&mut self, path: &Path) -> Result<(), String> {
        let Some(target) = self.workspace.editing_target() else {
            return Err(String::from("No active document."));
        };
        let bytes = read_regular_bytes_bounded(path, MAX_SESSION_FILE_BYTES)
            .map_err(|_| String::from("Could not read timecodes file."))?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| String::from("Timecodes file is not UTF-8."))?;
        let times =
            parse_timecodes_v2(text).ok_or_else(|| String::from("Invalid timecodes v2 file."))?;
        let path_str = path.to_string_lossy().into_owned();
        let media = self.tab_media.entry(target).or_default();
        media.timecodes = path_str.clone();
        media.timecodes_ms = times.clone();
        self.active_video.timecodes_file = path_str;
        self.active_video.frame_times_ms = times;
        self.active_video.exact_timebase = true;
        self.active_video.replaced_frame_times = true;
        Ok(())
    }

    /// Saves the active target to `path`, preserving existing recent opened timestamp when overwriting the same path.
    pub fn save_as(&mut self, path: &Path) -> bool {
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        let abs = absolute_path(path);
        let dest = DestinationKey::new(abs.to_string_lossy().into_owned());
        let Ok(plan) = self.files.prepare_save(target, Some(dest)) else {
            return false;
        };
        let overwrite = self
            .files
            .destination(target)
            .is_some_and(|d| d.0 == abs.to_string_lossy());
        if self.files.start_save(plan, overwrite).is_err() {
            return false;
        }
        self.drain_writes();
        let saved = self
            .files
            .last_save(target)
            .and_then(|s| s.outcome)
            .is_some_and(WriteOutcome::published);
        if saved {
            self.workspace.set_title(target, file_name_of_path(&abs));
            self.remember_recent(&abs, false);
        }
        saved
    }

    /// Returns all recent files (including missing ones) with path, name, folder, and opened timestamp.
    pub fn home_recent(&self) -> Vec<HomeRecentRow> {
        self.recent
            .entries()
            .iter()
            .map(|entry| {
                let path = PathBuf::from(entry);
                let name = file_name_of_path(&path);
                let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
                HomeRecentRow {
                    path,
                    name,
                    folder,
                    opened_ms: self.recent.opened(entry),
                    missing: recent_path_missing(entry),
                }
            })
            .collect()
    }

    /// Returns existing recent subtitles numbered `1 <name>`, `2 <name>`, ...
    pub fn recent_subtitles(&self) -> Vec<RecentMenuRow> {
        let mut rows = Vec::new();
        let mut n = 0usize;
        for entry in self.recent.entries() {
            if recent_path_missing(entry) {
                continue;
            }
            n += 1;
            let path = PathBuf::from(entry);
            rows.push(RecentMenuRow {
                label: format!("{n} {}", file_name_of_path(&path)),
                path,
            });
        }
        rows
    }

    /// Removes a specific recent file entry by path and persists the updated list.
    pub fn remove_recent(&mut self, path: &Path) -> bool {
        let target = path.to_string_lossy();
        let matched = self
            .recent
            .entries()
            .iter()
            .find(|e| e.as_str() == target)
            .cloned();
        if let Some(entry) = matched
            && self.recent.remove(&entry)
        {
            self.store_recent();
            return true;
        }
        false
    }

    /// Removes all missing local entries from the recent list and persists if any changed.
    pub fn remove_missing_recent(&mut self) -> bool {
        if self.recent.prune(recent_path_missing) {
            self.store_recent();
            true
        } else {
            false
        }
    }

    /// Handles single or multi-file drops respecting `.kls`/`.hksession` rules.
    pub fn open_dropped(&mut self, paths: &[PathBuf]) -> SessionDropResult {
        if paths.is_empty() {
            return SessionDropResult {
                kind: SessionDropKind::None,
                path: None,
            };
        }
        if paths.len() == 1 {
            let file = &paths[0];
            let kind = match open_kind_of(&file.to_string_lossy(), true, &[]) {
                OpenKind::Subtitles => SessionDropKind::Subtitles,
                OpenKind::Video => SessionDropKind::Video,
                OpenKind::Session => SessionDropKind::Session,
                _ => SessionDropKind::None,
            };
            return SessionDropResult {
                kind,
                path: (kind != SessionDropKind::None).then(|| file.clone()),
            };
        }
        for file in paths {
            if open_kind_of(&file.to_string_lossy(), false, &[]) == OpenKind::Subtitles {
                let _ = self.open_file(file);
            }
        }
        SessionDropResult {
            kind: SessionDropKind::Files,
            path: None,
        }
    }

    /// Returns whether the stored `last-session.json` was not cleanly closed.
    pub fn last_session_crashed(&self) -> bool {
        self.read_last_session_quiet()
            .is_some_and(|session| !session.closed)
    }

    /// Returns file names summarizing the stored `last-session.json` for the Home page.
    pub fn last_session_summary_names(&self) -> Vec<String> {
        session_summary_names(self.read_last_session_quiet().as_ref())
    }

    /// Returns the startup prompt (`Crash`, `Ask`, or `Load`) following legacy precedence.
    pub fn startup_session(&self) -> Option<StartupPrompt> {
        if self.started_with_paths || self.last_session_path().is_none() {
            return None;
        }
        match self.session_restore_mode {
            2 => Some(StartupPrompt::Load),
            1 => Some(StartupPrompt::Ask),
            _ => self.last_session_crashed().then_some(StartupPrompt::Crash),
        }
    }

    /// Returns the startup offer prompt computed from the initial session loaded at startup.
    pub fn startup_offer(&self) -> Option<StartupPrompt> {
        if self.start_session.as_ref().is_some_and(|s| !s.closed) {
            return Some(StartupPrompt::Crash);
        }
        if self.start_session.is_some() && self.session_restore_mode == 1 {
            return Some(StartupPrompt::Ask);
        }
        None
    }

    /// Returns the document names offered in the startup restore prompt.
    pub fn startup_offer_names(&self) -> Vec<String> {
        session_summary_names(self.start_session.as_ref())
    }

    /// Saves the current session to `last-session.json` (preserving stored tabs when called from Home).
    pub fn save_last_session(&mut self, closing: bool) -> bool {
        let Some(path) = self.last_session_path() else {
            return false;
        };
        if !self.last_session_writable {
            return false;
        }
        let mut session = self.build_session_document();
        if !session.tabs.is_empty() {
            self.session_had_tabs = true;
        } else if !self.session_had_tabs
            && let Some(stored) = self.read_last_session_quiet()
            && !stored.tabs.is_empty()
        {
            keep_stored_documents(&mut session, &stored);
        }
        strip_default_single_window(&mut session);
        let json = write_session_json(&session, Some(closing));
        atomic_write_preserving_permissions(&path, json.as_bytes(), None).is_ok()
    }

    /// Marks the session cleanly closed in `last-session.json`.
    pub fn end_session(&mut self) {
        let _ = self.save_last_session(true);
    }

    /// Saves an external `.hksession` file, converting `.kls` extensions to `.hksession` and checking overwrite.
    pub fn save_session_to(&mut self, path: &Path, replace: bool) -> Result<(), SaveSessionError> {
        if path.as_os_str().is_empty() {
            return Err(SaveSessionError::Failed);
        }
        let target = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("kls"))
        {
            let hks = path.with_extension("hksession");
            if !replace && hks.exists() {
                return Err(SaveSessionError::Exists);
            }
            hks
        } else {
            path.to_path_buf()
        };
        if let Ok(meta) = fs::symlink_metadata(&target)
            && (meta.file_type().is_symlink() || !meta.is_file() || meta.permissions().readonly())
        {
            return Err(SaveSessionError::ReadOnly);
        }
        let mut session = self.build_session_document();
        strip_default_single_window(&mut session);
        let json = write_session_json(&session, None);
        atomic_write_preserving_permissions(&target, json.as_bytes(), None)
            .map(|_| ())
            .map_err(|_| SaveSessionError::Failed)
    }

    /// Reviews loading either `last-session.json` (`path == None`) or an external session file, gating network hosts.
    pub fn review_session(
        &mut self,
        path: Option<&Path>,
        allowed_hosts: &[String],
    ) -> SessionReviewResult {
        let session = match path {
            None => self.load_last_session(),
            Some(file) => {
                let bytes = match read_regular_bytes_bounded(file, MAX_SESSION_FILE_BYTES) {
                    Ok(bytes) => bytes,
                    Err(ReadError::NotFound) => {
                        return SessionReviewResult {
                            ok: false,
                            problem: None,
                            network_hosts: Vec::new(),
                            rows: Vec::new(),
                        };
                    }
                    Err(_) => {
                        let problem = format!("{}: It could not be read.", file_name_of_path(file));
                        self.log_entries.push(problem.clone());
                        return SessionReviewResult {
                            ok: false,
                            problem: Some(problem),
                            network_hosts: Vec::new(),
                            rows: Vec::new(),
                        };
                    }
                };
                match read_session(&bytes) {
                    Ok(session) => Some(session),
                    Err(failure) => {
                        let problem = session_problem_text(&file_name_of_path(file), &failure);
                        self.log_entries.push(problem.clone());
                        return SessionReviewResult {
                            ok: false,
                            problem: Some(problem),
                            network_hosts: Vec::new(),
                            rows: Vec::new(),
                        };
                    }
                }
            }
        };
        let Some(session) = session else {
            return SessionReviewResult {
                ok: false,
                problem: None,
                network_hosts: Vec::new(),
                rows: Vec::new(),
            };
        };
        if path.is_some() {
            let hosts = network_hosts(&session);
            let all_allowed = hosts
                .iter()
                .all(|h| allowed_hosts.iter().any(|a| a.eq_ignore_ascii_case(h)));
            if !all_allowed {
                return SessionReviewResult {
                    ok: false,
                    problem: None,
                    network_hosts: hosts,
                    rows: Vec::new(),
                };
            }
        }
        let pending = self.stage_session(session);
        let rows = self.review_close(SessionCloseThen::Session);
        self.pending_session = Some(pending);
        SessionReviewResult {
            ok: true,
            problem: None,
            network_hosts: Vec::new(),
            rows,
        }
    }

    /// Returns all currently unresolved restore entries with tab indices in the active window.
    pub fn unresolved_restores(&self) -> Vec<UnresolvedRestoreRow> {
        let tabs = self.workspace.tabs();
        self.unresolved
            .iter()
            .enumerate()
            .map(|(row, u)| UnresolvedRestoreRow {
                row,
                tab: tabs.iter().position(|&id| id == u.document),
                title: self
                    .workspace
                    .title(u.document)
                    .unwrap_or_default()
                    .to_owned(),
                kind: u.kind,
                path: u.path.clone(),
            })
            .collect()
    }

    /// Retries loading unresolved restore entry `row` from its recorded path.
    pub fn retry_restore(&mut self, row: usize) -> bool {
        let Some(entry) = self.unresolved.get(row).cloned() else {
            return false;
        };
        let is_target = self.workspace.editing_target() == Some(entry.document);
        let dummy_audio = entry.kind == RestoreKind::Audio && is_dummy_audio_name(&entry.path);
        let dummy_video = entry.kind == RestoreKind::Video
            && is_dummy_video(&entry.path)
            && parse_dummy_video(&entry.path).is_some();
        if !is_regular_file(Path::new(&entry.path)) && !dummy_audio && !dummy_video {
            return false;
        }
        if entry.kind == RestoreKind::Subtitles {
            let Some(placeholder) = self.files.session(entry.document) else {
                return false;
            };
            let has_dest = self
                .files
                .destination(entry.document)
                .is_some_and(|d| !d.0.is_empty());
            if placeholder.is_dirty() || has_dest {
                return false;
            }
            let abs = absolute_path(Path::new(&entry.path));
            let Ok(staged) = self
                .files
                .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
            else {
                return false;
            };
            self.unresolved.remove(row);
            let Some(id) = self.publish(staged, &abs, false) else {
                return false;
            };
            self.select_row(id, entry.active);
            let kept_media = self.tab_media.remove(&entry.document).unwrap_or_default();
            let kept_arrangement = self.tab_arrangements.remove(&entry.document);
            self.files.close(entry.document);
            self.workspace.replace(entry.document, id);
            self.tab_media.insert(id, kept_media);
            if entry.has_layout
                && let Some(arr) = kept_arrangement
            {
                self.tab_arrangements.insert(id, arr);
            }
            for u in &mut self.unresolved {
                if u.document == entry.document {
                    u.document = id;
                }
            }
            if is_target {
                self.workspace.set_editing_target(id);
            }
        } else {
            self.unresolved.remove(row);
            let media = self.tab_media.entry(entry.document).or_default();
            match entry.kind {
                RestoreKind::Video => {
                    media.video = entry.path.clone();
                    media.position = entry.position;
                    if is_target {
                        let _ = self.open_video(&entry.path);
                    }
                }
                RestoreKind::Audio => {
                    media.audio = entry.path.clone();
                    if is_target {
                        self.load_active_audio(&entry.path);
                    }
                }
                RestoreKind::Keyframes => {
                    media.keyframes = entry.path.clone();
                }
                RestoreKind::Timecodes => {
                    let path = PathBuf::from(&entry.path);
                    if let Ok(bytes) = read_regular_bytes_bounded(&path, MAX_SESSION_FILE_BYTES)
                        && let Ok(text) = std::str::from_utf8(&bytes)
                        && let Some(times) = parse_timecodes_v2(text)
                    {
                        media.timecodes = entry.path.clone();
                        media.timecodes_ms = times.clone();
                        if is_target {
                            self.active_video.timecodes_file = entry.path.clone();
                            self.active_video.frame_times_ms = times;
                            self.active_video.exact_timebase = true;
                            self.active_video.replaced_frame_times = true;
                        }
                    } else {
                        return false;
                    }
                }
                RestoreKind::Subtitles => {}
            }
        }
        self.save_last_session(false);
        true
    }

    /// Relinks unresolved entry `row` to `new_path` and retries loading it.
    pub fn relink_restore(&mut self, row: usize, new_path: &Path) -> bool {
        if new_path.as_os_str().is_empty() {
            return false;
        }
        let Some(entry) = self.unresolved.get_mut(row) else {
            return false;
        };
        entry.path = new_path.to_string_lossy().into_owned();
        self.retry_restore(row)
    }

    /// Removes unresolved restore entry `row` and updates `last-session.json` while keeping its tab.
    pub fn remove_restore(&mut self, row: usize) -> bool {
        if row >= self.unresolved.len() {
            return false;
        }
        self.unresolved.remove(row);
        self.save_last_session(false);
        true
    }

    fn convert_last_session(&mut self) {
        let Some(ref folder) = self.profile_folder else {
            return;
        };
        let target = folder.join("last-session.json");
        let legacy = folder.join("LastSession.txt");
        if !legacy.exists() || target.exists() {
            return;
        }
        let Ok(Some(_lock)) = LastSessionLock::try_lock(folder) else {
            return;
        };
        let mut warning = None;
        let _ = convert_once(&target, &legacy, || {
            let Ok(bytes) = read_regular_bytes_bounded(&legacy, MAX_SESSION_FILE_BYTES) else {
                return false;
            };
            match read_session(&bytes) {
                Ok(session) => {
                    let json = write_session_json(&session, Some(session.closed));
                    atomic_write_preserving_permissions(&target, json.as_bytes(), Some(&legacy))
                        .is_ok()
                }
                Err(failure) => {
                    warning = Some(format!(
                        "{} It was kept as LastSession.txt.old.",
                        session_problem_text("LastSession.txt", &failure)
                    ));
                    true
                }
            }
        });
        if let Some(msg) = warning {
            self.log_entries.push(msg);
        }
    }

    fn load_last_session(&mut self) -> Option<SessionDocument> {
        let path = self.last_session_path()?;
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                self.last_session_writable = true;
                return None;
            }
            Err(_) => {
                self.last_session_writable = false;
                self.log_entries.push(format!(
                    "{}: It could not be read. No tabs were restored, and HikariSub will not write over it.",
                    file_name_of_path(&path)
                ));
                return None;
            }
        };

        let file_name = file_name_of_path(&path);
        if meta.file_type().is_symlink() || !meta.is_file() {
            self.last_session_writable = false;
            self.log_entries.push(format!(
                "{file_name}: It could not be read. No tabs were restored, and HikariSub will not write over it."
            ));
            return None;
        }

        let bytes = match read_regular_bytes_bounded(&path, MAX_SESSION_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(_) => {
                self.last_session_writable = false;
                self.log_entries.push(format!(
                    "{file_name}: It could not be read. No tabs were restored, and HikariSub will not write over it."
                ));
                return None;
            }
        };

        match read_session(&bytes) {
            Ok(session) => {
                self.last_session_writable = true;
                Some(session)
            }
            Err(failure) => {
                let kept = broken_backup_path(&path);
                let moved = fs::rename(&path, &kept).is_ok();
                self.last_session_writable = moved;
                let problem = session_problem_text(&file_name, &failure);
                if moved {
                    self.log_entries.push(format!(
                        "{problem} It was kept as {}; no tabs were restored.",
                        file_name_of_path(&kept)
                    ));
                } else {
                    self.log_entries.push(format!(
                        "{problem} No tabs were restored, and HikariSub will not write over it."
                    ));
                }
                None
            }
        }
    }

    fn read_last_session_quiet(&self) -> Option<SessionDocument> {
        let path = self.last_session_path()?;
        let bytes = read_regular_bytes_bounded(&path, MAX_SESSION_FILE_BYTES).ok()?;
        read_session(&bytes).ok()
    }

    fn build_session_document(&self) -> SessionDocument {
        let target = self.workspace.editing_target();
        let mut session = SessionDocument {
            header: String::from(DEFAULT_SESSION_PROGRAM),
            closed: false,
            tabs: Vec::new(),
            active_tab: None,
            windows: Vec::new(),
        };

        let mut window_ids = BTreeSet::new();
        window_ids.insert(0);
        for &w in self.window_places.keys() {
            window_ids.insert(w);
        }
        for id in self.workspace.all_tabs() {
            if let Some(w) = self.workspace.window(id) {
                window_ids.insert(w);
            }
        }

        for (w_idx, &win_id) in window_ids.iter().enumerate() {
            let place = self.window_places.get(&win_id);
            let mut window = SessionWindow {
                geometry: place.and_then(|p| p.geometry),
                maximized: place.is_some_and(|p| p.maximized),
                current_tab: None,
                project: place.map(|p| p.project.clone()).unwrap_or_default(),
                side_bars: place.and_then(|p| p.side_bars.clone()),
                unknown: place.map(|p| p.unknown.clone()).unwrap_or_default(),
            };
            let win_current = self.workspace.current_tab(win_id);
            for id in self.workspace.tabs_in(win_id) {
                if Some(id) == target {
                    session.active_tab = Some(session.tabs.len());
                }
                if Some(id) == win_current {
                    window.current_tab = Some(session.tabs.len());
                }
                let media = self.tab_media.get(&id).cloned().unwrap_or_default();
                let unresolved_of = |kind: RestoreKind| {
                    self.unresolved
                        .iter()
                        .find(|u| u.document == id && u.kind == kind)
                };

                let mut tab = SessionTabRecord {
                    video: media.video.clone(),
                    position: media.position,
                    scroll: media.scroll,
                    audio: media.audio.clone(),
                    keyframes: media.keyframes.clone(),
                    timecodes: media.timecodes.clone(),
                    window: w_idx,
                    ..SessionTabRecord::default()
                };

                if Some(id) == target
                    && !media.video.is_empty()
                    && self.pending_tab_seek.is_none()
                    && self.active_video.state == VideoLoadState::Ready
                    && self.active_video.path == media.video
                    && let Some(frame) = self.active_video.shown_frame
                {
                    tab.position = self.active_video.ms_at(frame);
                }

                if tab.video.is_empty()
                    && let Some(u) = unresolved_of(RestoreKind::Video)
                {
                    tab.video = u.path.clone();
                    tab.position = u.position;
                }
                if let Some(dest) = self.files.destination(id).filter(|d| !d.0.is_empty()) {
                    tab.subtitles = dest.0.clone();
                } else if let Some(u) = unresolved_of(RestoreKind::Subtitles) {
                    tab.subtitles = u.path.clone();
                }
                if let Some(doc_session) = self.files.session(id)
                    && let Some(active) = doc_session.selection().active
                    && let Some(row) = doc_session
                        .document()
                        .lines()
                        .position(|line| line.id == active)
                {
                    tab.active = i32::try_from(row).unwrap_or(0);
                }
                if tab.audio.is_empty()
                    && let Some(u) = unresolved_of(RestoreKind::Audio)
                {
                    tab.audio = u.path.clone();
                }
                if tab.keyframes.is_empty()
                    && let Some(u) = unresolved_of(RestoreKind::Keyframes)
                {
                    tab.keyframes = u.path.clone();
                }
                if tab.timecodes.is_empty()
                    && let Some(u) = unresolved_of(RestoreKind::Timecodes)
                {
                    tab.timecodes = u.path.clone();
                }
                if let Some(arr) = self.tab_arrangements.get(&id) {
                    tab.layout = arr.serialise();
                }
                session.tabs.push(tab);
            }
            session.windows.push(window);
        }
        session
    }

    fn stage_session(&self, session: SessionDocument) -> PendingSession {
        let mut staged = Vec::with_capacity(session.tabs.len());
        let mut stamps = Vec::with_capacity(session.tabs.len());
        for tab in &session.tabs {
            let path = Path::new(&tab.subtitles);
            if !tab.subtitles.is_empty()
                && let Ok(meta) = fs::symlink_metadata(path)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                let abs = absolute_path(path);
                let opened = self
                    .files
                    .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
                    .ok();
                let stamp = opened
                    .as_ref()
                    .and_then(|_| meta.modified().ok().map(|m| (m, meta.len())));
                staged.push(opened);
                stamps.push(stamp);
            } else {
                staged.push(None);
                stamps.push(None);
            }
        }
        PendingSession {
            tabs: session.tabs,
            staged,
            stamps,
            active_tab: session.active_tab,
            windows: session.windows,
        }
    }

    fn apply_session(&mut self) {
        let Some(mut pending) = self.pending_session.take() else {
            return;
        };
        for id in self.workspace.documents() {
            self.files.close(id);
            self.workspace.remove(id);
        }
        self.tab_media.clear();
        self.tab_arrangements.clear();
        self.window_places.clear();
        self.unresolved.clear();
        self.layout_notice.clear();
        self.active_video = ActiveVideoState::default();
        self.active_audio = ActiveAudioState::default();
        self.pending_tab_seek = None;

        let window_count = pending.windows.len().max(1);
        for w in 0..window_count {
            let win_id = i32::try_from(w).unwrap_or(0);
            if let Some(saved) = pending.windows.get(w) {
                self.window_places.insert(
                    win_id,
                    WindowPlace {
                        geometry: saved.geometry,
                        maximized: saved.maximized,
                        side_bars: saved.side_bars.clone(),
                        unknown: saved.unknown.clone(),
                        project: saved.project.clone(),
                    },
                );
            }
        }

        let mut opened = Vec::with_capacity(pending.tabs.len());
        let mut last = None;
        let mut active = None;
        let staged_items: Vec<Option<DocumentStagedOpen>> = std::mem::take(&mut pending.staged);

        for (i, (tab, mut maybe_staged)) in pending.tabs.into_iter().zip(staged_items).enumerate() {
            let win_id = if tab.window < window_count {
                i32::try_from(tab.window).unwrap_or(0)
            } else {
                0
            };
            self.workspace.activate_window(win_id);

            if maybe_staged.is_some() {
                let path = Path::new(&tab.subtitles);
                match fs::symlink_metadata(path) {
                    Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {
                        let current_stamp = meta.modified().ok().map(|m| (m, meta.len()));
                        if current_stamp != pending.stamps.get(i).copied().flatten() {
                            let abs = absolute_path(path);
                            maybe_staged = self
                                .files
                                .stage_open(&DestinationKey::new(
                                    abs.to_string_lossy().into_owned(),
                                ))
                                .ok();
                        }
                    }
                    _ => {
                        maybe_staged = None;
                    }
                }
            }

            let id = if let Some(staged) = maybe_staged
                && let Some(id) =
                    self.publish(staged, &absolute_path(Path::new(&tab.subtitles)), false)
            {
                self.select_row(id, tab.active);
                id
            } else {
                let id = self.files.create_new();
                self.workspace.add_with_id(id, UNTITLED_TITLE, false);
                if !tab.subtitles.is_empty() {
                    self.unresolved.push(UnresolvedRestore {
                        document: id,
                        kind: RestoreKind::Subtitles,
                        path: tab.subtitles.clone(),
                        active: tab.active,
                        position: 0,
                        has_layout: !tab.layout.is_empty(),
                    });
                }
                id
            };

            let mut media = TabMedia {
                scroll: tab.scroll,
                ..TabMedia::default()
            };

            if !tab.keyframes.is_empty() {
                if is_regular_file(Path::new(&tab.keyframes)) {
                    media.keyframes = tab.keyframes.clone();
                } else {
                    self.unresolved.push(UnresolvedRestore {
                        document: id,
                        kind: RestoreKind::Keyframes,
                        path: tab.keyframes.clone(),
                        active: 0,
                        position: 0,
                        has_layout: false,
                    });
                }
            }

            if !tab.timecodes.is_empty() {
                let tc_path = Path::new(&tab.timecodes);
                if !is_regular_file(tc_path) {
                    self.unresolved.push(UnresolvedRestore {
                        document: id,
                        kind: RestoreKind::Timecodes,
                        path: tab.timecodes.clone(),
                        active: 0,
                        position: 0,
                        has_layout: false,
                    });
                } else if let Ok(bytes) =
                    read_regular_bytes_bounded(tc_path, MAX_SESSION_FILE_BYTES)
                    && let Ok(text) = std::str::from_utf8(&bytes)
                    && let Some(times) = parse_timecodes_v2(text)
                {
                    media.timecodes = tab.timecodes.clone();
                    media.timecodes_ms = times;
                }
            }

            if !tab.video.is_empty() {
                let valid_dummy =
                    is_dummy_video(&tab.video) && parse_dummy_video(&tab.video).is_some();
                if is_regular_file(Path::new(&tab.video)) || valid_dummy {
                    media.video = tab.video.clone();
                    media.position = tab.position;
                } else {
                    self.unresolved.push(UnresolvedRestore {
                        document: id,
                        kind: RestoreKind::Video,
                        path: tab.video.clone(),
                        active: 0,
                        position: tab.position,
                        has_layout: false,
                    });
                }
            }

            if !tab.audio.is_empty() {
                let blank = is_dummy_audio_name(&tab.audio);
                if is_regular_file(Path::new(&tab.audio)) || blank {
                    media.audio = tab.audio.clone();
                } else {
                    self.unresolved.push(UnresolvedRestore {
                        document: id,
                        kind: RestoreKind::Audio,
                        path: tab.audio.clone(),
                        active: 0,
                        position: 0,
                        has_layout: false,
                    });
                }
            }

            self.tab_media.insert(id, media);

            if !tab.layout.is_empty() {
                if let Some(arr) = TabArrangement::parse(&tab.layout) {
                    self.tab_arrangements.insert(id, arr);
                } else {
                    let title = self.workspace.title(id).unwrap_or_default().to_owned();
                    self.layout_notice = format!("Invalid layout for {title}; reset to Editing.");
                    self.tab_arrangements
                        .insert(id, TabArrangement::new("Editing"));
                }
            }

            opened.push(id);
            last = Some(id);
            if pending.active_tab == Some(i) {
                active = Some(id);
            }
        }

        if let Some(chosen) = active.or(last) {
            self.workspace.set_editing_target(chosen);
            self.enter_tab_media(None, Some(chosen));
        } else {
            let id = self.files.create_new();
            self.workspace.add_with_id(id, UNTITLED_TITLE, false);
            self.workspace.set_editing_target(id);
            self.tab_media.entry(id).or_default();
        }

        self.save_last_session(false);
        self.session_restored_events.push(self.unresolved.len());
    }

    fn open_internal(&mut self, path: &Path, as_reference: bool) -> Option<DocumentId> {
        let abs = absolute_path(path);
        let staged = self
            .files
            .stage_open(&DestinationKey::new(abs.to_string_lossy().into_owned()))
            .ok()?;
        self.publish(staged, &abs, as_reference)
    }

    fn publish(
        &mut self,
        staged: DocumentStagedOpen,
        path: &Path,
        as_reference: bool,
    ) -> Option<DocumentId> {
        let id = self.files.activate(staged).ok()?;
        if let Some(session) = self.files.session_mut(id) {
            if session.selection().active.is_none() {
                select_legacy_active_line(session);
            }
            if !as_reference && is_translation_mode(session) {
                self.tab_arrangements
                    .insert(id, TabArrangement::new("Translation"));
            }
        }
        self.workspace
            .add_with_id(id, file_name_of_path(path), as_reference);
        if !as_reference {
            self.tab_media.entry(id).or_default();
            self.remember_recent(path, true);
        }
        Some(id)
    }

    fn replace_target(&mut self, replacement: DocumentId) {
        if let Some(old) = self.workspace.editing_target()
            && old != replacement
        {
            self.files.close(old);
            self.workspace.replace(old, replacement);
            self.forget_tab(old);
        }
        self.workspace.set_editing_target(replacement);
    }

    fn close_document(&mut self, document: DocumentId) {
        let previous = self.workspace.editing_target();
        self.files.close(document);
        self.workspace.remove(document);
        self.forget_tab(document);
        let next = self.workspace.editing_target();
        if previous == Some(document) {
            self.enter_tab_media(previous, next);
        }
        self.save_last_session(false);
    }

    fn close_all_tabs(&mut self) {
        for id in self.workspace.all_tabs() {
            self.files.close(id);
            self.workspace.remove(id);
            self.forget_tab(id);
        }
        self.active_video = ActiveVideoState::default();
        self.active_audio = ActiveAudioState::default();
        self.pending_tab_seek = None;
    }

    fn forget_tab(&mut self, id: DocumentId) {
        self.tab_media.remove(&id);
        self.tab_arrangements.remove(&id);
        self.unresolved.retain(|u| u.document != id);
    }

    fn target_untouched_untitled(&self) -> bool {
        let Some(session) = self.target_session() else {
            return false;
        };
        self.target_untitled() && !session.is_dirty() && session.history_size() == 1
    }

    fn leave_tab_media(&mut self, document: Option<DocumentId>) {
        let Some(doc) = document else {
            return;
        };
        let Some(media) = self.tab_media.get_mut(&doc) else {
            return;
        };
        if self.pending_tab_seek.is_none()
            && !media.video.is_empty()
            && self.active_video.state == VideoLoadState::Ready
            && self.active_video.path == media.video
            && let Some(frame) = self.active_video.shown_frame
        {
            media.position = self.active_video.ms_at(frame);
        }
    }

    fn enter_tab_media(&mut self, _previous: Option<DocumentId>, document: Option<DocumentId>) {
        self.pending_tab_seek = None;
        self.scroll_restoring = true;
        let Some(doc) = document else {
            self.active_video = ActiveVideoState::default();
            self.active_audio = ActiveAudioState::default();
            self.tab_shown_events.push(0);
            return;
        };
        let media = self.tab_media.get(&doc).cloned().unwrap_or_default();

        if !media.video.is_empty() {
            if let Some(spec) = is_dummy_video(&media.video)
                .then(|| parse_dummy_video(&media.video))
                .flatten()
            {
                let samples = spec.audio_samples(DUMMY_AUDIO_SAMPLE_RATE);
                self.active_video = ActiveVideoState {
                    state: VideoLoadState::Ready,
                    path: media.video.clone(),
                    dummy: true,
                    shown_frame: Some(0),
                    timecodes_file: media.timecodes.clone(),
                    exact_timebase: !media.timecodes_ms.is_empty(),
                    replaced_frame_times: !media.timecodes_ms.is_empty(),
                    frame_times_ms: media.timecodes_ms.clone(),
                    fps_num: (spec.fps * 1000.0).round() as i64,
                    fps_den: 1000,
                };
                if media.audio.is_empty() {
                    self.active_audio = ActiveAudioState {
                        path: dummy_audio_name(samples),
                        ready: true,
                        sample_count: samples,
                    };
                }
            } else {
                self.active_video = ActiveVideoState {
                    state: VideoLoadState::Opening,
                    path: media.video.clone(),
                    dummy: false,
                    shown_frame: None,
                    timecodes_file: media.timecodes.clone(),
                    exact_timebase: !media.timecodes_ms.is_empty(),
                    replaced_frame_times: !media.timecodes_ms.is_empty(),
                    frame_times_ms: media.timecodes_ms.clone(),
                    fps_num: 24000,
                    fps_den: 1001,
                };
                self.pending_tab_seek = Some((media.video.clone(), media.position));
            }
        } else {
            self.active_video = ActiveVideoState {
                timecodes_file: media.timecodes.clone(),
                exact_timebase: !media.timecodes_ms.is_empty(),
                replaced_frame_times: !media.timecodes_ms.is_empty(),
                frame_times_ms: media.timecodes_ms.clone(),
                ..ActiveVideoState::default()
            };
        }

        if !media.audio.is_empty() {
            self.load_active_audio(&media.audio);
        } else if !self.active_video.dummy {
            self.active_audio = ActiveAudioState::default();
        }

        self.tab_shown_events.push(media.scroll);
    }

    fn load_active_audio(&mut self, path: &str) {
        if is_dummy_audio_name(path) {
            let samples = parse_dummy_audio_samples(path).unwrap_or(0);
            self.active_audio = ActiveAudioState {
                path: path.to_owned(),
                ready: true,
                sample_count: samples,
            };
        } else if is_regular_file(Path::new(path)) {
            self.active_audio = ActiveAudioState {
                path: path.to_owned(),
                ready: true,
                sample_count: 0,
            };
        } else {
            self.active_audio = ActiveAudioState::default();
        }
    }

    fn select_row(&mut self, document: DocumentId, row: i32) {
        let Ok(idx) = usize::try_from(row) else {
            return;
        };
        let Some(session) = self.files.session_mut(document) else {
            return;
        };
        let line_id = session.document().lines().nth(idx).map(|line| line.id);
        if let Some(id) = line_id {
            session.set_selection(Selection::single(id));
        }
    }

    fn drain_writes(&mut self) {
        let completions = self.files.port_mut().take_completions();
        for (permit, outcome) in completions {
            self.files.complete_write(permit, outcome);
        }
    }

    fn remember_recent(&mut self, path: &Path, opened: bool) {
        let entry = path.to_string_lossy().into_owned();
        let kept = (!opened).then(|| self.recent.opened(&entry)).flatten();
        let ms = kept.unwrap_or_else(now_epoch_ms);
        self.recent.add(entry, Some(ms));
        self.store_recent();
    }

    fn store_recent(&mut self) {
        let entries = self.recent.entries().to_vec();
        let records = self.recent.opened_records();
        if let Some(ref mut store) = self.settings {
            let _ = store.set(ids::RECENT_SUBTITLES, SettingValue::List(entries));
            let _ = store.set(ids::RECENT_SUBTITLES_OPENED, SettingValue::List(records));
            let _ = store.flush();
        }
        self.recent_change_count += 1;
    }
}

fn keep_stored_documents(session: &mut SessionDocument, stored: &SessionDocument) {
    session.tabs = stored.tabs.clone();
    session.active_tab = stored.active_tab;
    let mut windows = stored.windows.clone();
    if windows.is_empty() {
        windows.push(SessionWindow::default());
    }
    for (w, existing) in windows.iter_mut().enumerate() {
        if let Some(cur) = session.windows.get(w) {
            if cur.geometry.is_some() {
                existing.geometry = cur.geometry;
            }
            if cur.maximized {
                existing.maximized = true;
            }
        }
    }
    for extra in session.windows.iter().skip(windows.len()) {
        windows.push(extra.clone());
    }
    session.windows = windows;
}

fn strip_default_single_window(session: &mut SessionDocument) {
    if session.windows.len() == 1 {
        let only = &session.windows[0];
        if only.geometry.is_none()
            && !only.maximized
            && only.unknown.is_empty()
            && only.project.is_empty()
            && only.side_bars.is_none()
        {
            session.windows.clear();
        }
    }
}

fn session_summary_names(session: Option<&SessionDocument>) -> Vec<String> {
    let mut names = Vec::new();
    let Some(session) = session else {
        return names;
    };
    for tab in &session.tabs {
        let dummy = tab.subtitles.is_empty() && tab.video.starts_with("?dummy");
        let chosen = if !tab.subtitles.is_empty() {
            tab.subtitles.as_str()
        } else if dummy {
            ""
        } else {
            tab.video.as_str()
        };
        if !chosen.is_empty() {
            names.push(file_name_of(chosen));
        }
    }
    names
}

fn is_translation_mode(session: &DocumentSession) -> bool {
    session
        .document()
        .script_info(b"TLMode")
        .is_some_and(|val| val.eq_ignore_ascii_case(b"yes"))
}

fn select_legacy_active_line(session: &mut DocumentSession) {
    let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    if lines.is_empty() {
        return;
    }
    let mut active = 0usize;
    if session.document().parts().format == SubtitleFormat::Ass
        && let Some(row) = saved_view(session.document()).active_line
        && row > 0
        && let Ok(idx) = usize::try_from(row)
        && idx < lines.len()
    {
        active = idx;
    }
    session.set_selection(Selection::single(lines[active]));
}

fn truncate_chars_in_place(text: &mut String, max_chars: usize) {
    if let Some((idx, _)) = text.char_indices().nth(max_chars) {
        text.truncate(idx);
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn recent_path_missing(path: &str) -> bool {
    is_missing_local_file(path, |p| Path::new(p).exists(), |_| false)
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn file_name_of_path(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_name_of(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}
