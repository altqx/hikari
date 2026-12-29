use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    App, BorrowAppContext as _, Bounds, Context, Global, SharedString, Subscription, WindowBounds,
    point, px, size,
};
use hikari_audio_core::audio_box::AudioBox;
use hikari_dock::ScreenRect;
use hikari_document::{DocumentId, LoadError, ReloadTarget, Selection};
use hikari_hss::HssId;
use hikari_panel_grid::{grid_scroll_position, record_grid_scroll_position};
use hikari_settings::{
    ParseFailure, WindowId, check_file_version, convert_once, ids, load_owned_file,
};
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    GeneratedLinesStore, LastDirMemory, OpenFileRequest, SaveFileRequest, SettingsHandle,
    ToastHandle, ToastLevel, UnseenSources, WorkspaceHandle, audio_filters, keyframes_filters,
    post_notice, remembered_unseen_sources, session_load_filters, session_save_filters,
    shows_generated_lines, timecodes_filters, video_filters, window_project,
};
use hikari_vcs_panel::RowMarksHandle;
use hikari_video::sources::{is_dummy_video, parse_dummy_video};
use hikari_workspace::{OpenEntryPoint, decode_session_bytes, parse_session};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::dialog_window::{tr, tr_args, tr_count};
use super::message_box::{DefaultButton, Message, Severity, ask};
use super::saving::{read_only, tab_title};
use crate::automation_plugins::formats::import_candidates;
use crate::background_open::{LoadedFile, load_for_tab, open_subtitles_filters};
use crate::document_commands::save_failed_notice;
use crate::media_tabs::reopen_tab_media;
use crate::panels::tab_layouts::{set_tab_layout, tab_layout};
use crate::tab_media::{MediaFile, TabMedia, shown_video_position, tab_media, update_tab_media};
use crate::windows::{self, WindowPlace};

pub(crate) mod project_tabs;

const LAST_SESSION: &str = "last-session.json";
const SESSION_QUESTION: &str = "sessionMessages";
const LEGACY_LAST_SESSION: &str = "LastSession.txt";
const FORMAT_VERSION: i64 = 1;
const NOTICE_TTL: Duration = Duration::from_secs(8);

fn is_false(value: &bool) -> bool {
    !*value
}

/// One tab of qt-final's session JSON (`session_json.cpp`), in its key order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TabJson {
    #[serde(default, skip_serializing_if = "is_false")]
    active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    current: bool,
    #[serde(default)]
    subtitles: String,
    #[serde(default)]
    video: String,
    #[serde(default)]
    position: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keyframes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timecodes: Option<String>,
    #[serde(default)]
    active_line: i64,
    #[serde(default)]
    scroll: i64,
    /// What the Grid marks changed rows against, when that isn't the last commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    marks_since: Option<String>,
    /// The tab shows the Lines that generated ones are made from.
    #[serde(default, skip_serializing_if = "is_false")]
    source_lines: bool,
    /// The sources whose generated Lines the tab leaves out of the picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unseen_sources: Vec<String>,
    /// The one source whose generated Lines the tab has in the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct SessionJson {
    version: i64,
    #[serde(default)]
    program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    closed: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    windows: Vec<Value>,
    #[serde(default)]
    tabs: Vec<TabJson>,
}

impl SessionJson {
    fn names(&self) -> Vec<String> {
        self.tabs
            .iter()
            .map(|t| match t.subtitles.as_str() {
                "" if is_dummy_video(&t.video) => "",
                "" => &t.video,
                subtitles => subtitles,
            })
            .filter(|file| !file.is_empty())
            .map(file_name)
            .collect()
    }
}

type Say<'a> = dyn Fn(&'static str, &[String]) -> String + 'a;
type KeyCheck = (&'static str, fn(&Value) -> bool);

fn say(cx: &App) -> impl Fn(&'static str, &[String]) -> String + '_ {
    move |id, args| {
        let named: Vec<_> = ["arg1", "arg2"]
            .into_iter()
            .zip(args.iter().cloned())
            .collect();
        tr_args(cx, id, &named).to_string()
    }
}

fn is_int(value: &Value) -> bool {
    value.as_i64().is_some_and(|v| i32::try_from(v).is_ok())
}

fn is_index(value: &Value) -> bool {
    is_int(value) && value.as_u64().is_some()
}

const WINDOW_KEYS: [KeyCheck; 6] = [
    ("x", is_int),
    ("y", is_int),
    ("width", is_int),
    ("height", is_int),
    ("maximized", Value::is_boolean),
    ("project", Value::is_string),
];

const TAB_KEYS: [KeyCheck; 13] = [
    ("subtitles", Value::is_string),
    ("video", Value::is_string),
    ("position", is_int),
    ("audio", Value::is_string),
    ("keyframes", Value::is_string),
    ("timecodes", Value::is_string),
    ("activeLine", is_int),
    ("scroll", is_int),
    ("marksSince", Value::is_string),
    ("layout", Value::is_object),
    ("active", Value::is_boolean),
    ("window", is_index),
    ("current", Value::is_boolean),
];

fn whole_file(message: String) -> ParseFailure {
    ParseFailure {
        line: 0,
        column: 0,
        message,
    }
}

fn check_records(
    records: &[Value],
    keys: &[KeyCheck],
    not_an_object: &'static str,
    wrong_type: &'static str,
    say: &Say,
) -> Result<(), ParseFailure> {
    for (i, record) in records.iter().enumerate() {
        let at = (i + 1).to_string();
        if !record.is_object() {
            return Err(whole_file(say(not_an_object, &[at])));
        }
        let wrong = keys
            .iter()
            .find(|(key, fits)| record.get(key).is_some_and(|value| !fits(value)));
        if let Some((key, _)) = wrong {
            return Err(whole_file(say(wrong_type, &[at, (*key).to_owned()])));
        }
    }
    Ok(())
}

fn read_json_session(text: &[u8], say: &Say) -> Result<SessionJson, ParseFailure> {
    let value: Value = serde_json::from_slice(text).map_err(|err| {
        let (line, column) = (err.line(), err.column());
        let why = err.to_string();
        let place = format!(" at line {line} column {column}");
        let why = why.strip_suffix(&place).unwrap_or(&why).to_owned();
        ParseFailure {
            line,
            column,
            message: say("session-it-is-not-valid-json", &[why]),
        }
    })?;
    let fail = |id| Err(whole_file(say(id, &[])));
    let version = value.get("version").and_then(Value::as_i64);
    if let Some(failure) = check_file_version(version, FORMAT_VERSION) {
        return Err(failure);
    }
    let Some(tabs) = value.get("tabs").and_then(Value::as_array) else {
        return fail("session-tabs-is-not-a-list");
    };
    if value.get("closed").is_some_and(|v| !v.is_boolean()) {
        return fail("session-closed-is-not-true-or");
    }
    if let Some(windows) = value.get("windows") {
        let Some(windows) = windows.as_array() else {
            return fail("session-windows-is-not-a-list");
        };
        check_records(
            windows,
            &WINDOW_KEYS,
            "session-window-is-not-an-object",
            "session-window-has-the-wrong-type",
            say,
        )?;
    }
    check_records(
        tabs,
        &TAB_KEYS,
        "session-tab-is-not-an-object",
        "session-tab-has-the-wrong-type",
        say,
    )?;
    serde_json::from_value(value).or_else(|_| fail("session-it-is-not-a-session"))
}

/// Reads a JSON session, or a legacy `.kls` / `LastSession.txt` one whose last tab is the active one.
fn read_session(bytes: &[u8], say: &Say) -> Result<SessionJson, ParseFailure> {
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if text.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        return read_json_session(text, say);
    }
    let legacy = decode_session_bytes(bytes)
        .and_then(|text| parse_session(&text))
        .ok_or_else(|| whole_file(say("session-session-file-is-corrupt", &[])))?;
    let last = legacy.tabs.len().saturating_sub(1);
    Ok(SessionJson {
        version: FORMAT_VERSION,
        program: legacy.header,
        closed: Some(legacy.closed),
        windows: Vec::new(),
        tabs: legacy
            .tabs
            .into_iter()
            .enumerate()
            .map(|(i, tab)| TabJson {
                active: i == last,
                subtitles: tab.subtitles,
                video: tab.video,
                position: i64::from(tab.position),
                audio: Some(tab.audio).filter(|a| !a.is_empty()),
                keyframes: Some(tab.keyframes).filter(|k| !k.is_empty()),
                active_line: i64::from(tab.active),
                scroll: i64::from(tab.scroll),
                ..TabJson::default()
            })
            .collect(),
    })
}

fn read_session_at(path: &Path, cx: &App) -> Option<SessionJson> {
    read_session(&std::fs::read(path).ok()?, &say(cx)).ok()
}

fn problem_text(path: &Path, failure: &ParseFailure, cx: &App) -> String {
    let (file, why) = (file_name(path), failure.message.clone());
    if failure.line > 0 {
        let args = [
            ("arg1", file),
            ("arg2", failure.line.to_string()),
            ("arg3", why),
        ];
        tr_args(cx, "session-line", &args).to_string()
    } else {
        tr_args(cx, "session-text", &[("arg1", file), ("arg2", why)]).to_string()
    }
}

fn notice(level: ToastLevel, title: &str, text: &str, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let message = SharedString::from(format!("{}\n{text}", tr(cx, title)));
    toasts.update(cx, |host, cx| {
        let fades = level == ToastLevel::Info;
        host.push(level, message, fades.then_some(NOTICE_TTL), cx);
    });
}

/// Qt's `convertLastSession`: a legacy `LastSession.txt` becomes last-session.json once.
fn convert_last_session(target: &Path, cx: &mut App) {
    let legacy = target.with_file_name(LEGACY_LAST_SESSION);
    let mut unreadable = None;
    convert_once(target, &legacy, || {
        let Ok(bytes) = std::fs::read(&legacy) else {
            return false;
        };
        match read_session(&bytes, &say(cx)) {
            Ok(session) => write_session(target, &session),
            Err(failure) => {
                unreadable = Some(failure);
                true
            }
        }
    });
    if let Some(failure) = unreadable {
        let kept = [
            ("arg1", problem_text(&legacy, &failure, cx)),
            ("arg2", format!("{LEGACY_LAST_SESSION}.old")),
        ];
        let text = tr_args(cx, "session-it-was-kept-as", &kept);
        notice(
            ToastLevel::Warning,
            "main-window-load-last-session",
            &text,
            cx,
        );
    }
}

struct LastSession {
    session: Option<SessionJson>,
    writable: bool,
}

/// Qt's `loadLastSession`: a file that can't be read is kept aside, or never written over.
fn read_last_session(path: &Path, cx: &mut App) -> LastSession {
    let mut session = None;
    let load = load_owned_file(path, |text| {
        session = Some(read_session(text.as_bytes(), &say(cx))?);
        Ok(())
    });
    let Some(problem) = load.problem else {
        return LastSession {
            session,
            writable: true,
        };
    };
    let what = problem_text(&problem.file, &problem.failure, cx);
    let text = match &problem.kept_as {
        Some(kept) => tr_args(
            cx,
            "session-it-was-kept-as-no",
            &[("arg1", what), ("arg2", file_name(kept))],
        ),
        None => tr_args(cx, "session-no-tabs-were-restored-and", &[("arg1", what)]),
    };
    notice(
        ToastLevel::Error,
        "main-window-load-last-session",
        &text,
        cx,
    );
    LastSession {
        session: None,
        writable: problem.kept_as.is_some(),
    }
}

fn write_session(path: &Path, session: &SessionJson) -> bool {
    let Ok(mut bytes) = serde_json::to_vec_pretty(session) else {
        return false;
    };
    bytes.push(b'\n');
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let link_target = path
        .is_symlink()
        .then(|| path.canonicalize().ok())
        .flatten();
    let target = link_target.as_deref().unwrap_or(path);
    hikari_document::atomic_write(target, &bytes, None).is_ok()
}

/// Saves of the last session that run off the UI thread. One that a newer save follows is skipped.
#[derive(Default)]
struct SessionSaves {
    newest: AtomicU64,
    writing: Mutex<()>,
}

impl SessionSaves {
    fn save(self: &Arc<Self>, path: PathBuf, session: Arc<SessionJson>) {
        let saves = Arc::clone(self);
        let number = saves.newest.fetch_add(1, Ordering::AcqRel) + 1;
        crate::background_writes::write(move || {
            let _writing = saves.writing.lock().unwrap_or_else(PoisonError::into_inner);
            if saves.newest.load(Ordering::Acquire) == number {
                write_session(&path, &session);
            }
        });
    }
}

struct SessionState {
    last_session: Option<PathBuf>,
    saves: Arc<SessionSaves>,
    saved: Option<Arc<SessionJson>>,
    writable: bool,
    program: String,
    start: Option<SessionJson>,
    started_with_paths: bool,
    had_tabs: bool,
    offer: Option<Offer>,
    carried: HashMap<PathBuf, TabJson>,
    pending: Option<SessionJson>,
    windows: Vec<Value>,
    unresolved: Vec<Unresolved>,
}

/// Qt's `UnresolvedRestore`: a file the restored session named that wasn't there.
#[derive(Clone)]
struct Unresolved {
    document: DocumentId,
    kind: &'static str,
    path: String,
    active_line: i64,
    position: i64,
    /// The file is being read, so nothing is asked about it yet.
    is_opening: bool,
}

impl Global for SessionState {}

#[derive(Clone, Copy, PartialEq)]
enum OfferKind {
    Ask,
    Crash,
    /// Autosaves are left although the last session closed properly.
    Copies,
}

impl OfferKind {
    fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Crash => "crash",
            Self::Copies => "copies",
        }
    }
}

/// Qt's `StartupOffer` state, and whether the session can still be restored.
#[derive(Clone, Copy)]
struct Offer {
    kind: OfferKind,
    restorable: bool,
    keep_with_documents: bool,
}

const PLACE_KEYS: [&str; 4] = ["x", "y", "width", "height"];

/// Qt's `SessionWindow` with the window's current place: the last normal geometry and the
/// maximised flag, over the keys the window was restored with.
fn with_place(record: &Value, place: &WindowPlace) -> Value {
    let mut fields = record.as_object().cloned().unwrap_or_default();
    for key in PLACE_KEYS {
        fields.remove(key);
    }
    if let Some(g) = place.geometry {
        for (key, value) in PLACE_KEYS.into_iter().zip([g.x, g.y, g.width, g.height]) {
            fields.insert(key.into(), value.into());
        }
    }
    fields.insert("maximized".into(), place.maximized.into());
    Value::Object(fields)
}

fn with_project(mut record: Value, root: Option<PathBuf>) -> Value {
    if let Some(fields) = record.as_object_mut() {
        match root {
            Some(root) => fields.insert("project".into(), root.to_string_lossy().into()),
            None => fields.remove("project"),
        };
    }
    record
}

fn place_of(record: &Value) -> WindowPlace {
    let int = |key: &str| {
        record
            .get(key)
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok())
    };
    let geometry = match (int("x"), int("y"), int("width"), int("height")) {
        (Some(x), Some(y), Some(w), Some(h)) if w > 0 && h > 0 => Some(ScreenRect::new(x, y, w, h)),
        _ => None,
    };
    WindowPlace {
        geometry,
        maximized: record.get("maximized").and_then(Value::as_bool) == Some(true),
    }
}

/// Every shell window in Qt's `sessionWindows` order, each keeping the keys it was restored with.
fn window_records(cx: &App) -> Vec<Value> {
    let carried = cx
        .try_global::<SessionState>()
        .map(|s| s.windows.clone())
        .unwrap_or_default();
    let places = windows::places(cx);
    if places.is_empty() {
        return carried;
    }
    let shells = windows::shells(cx);
    places
        .iter()
        .enumerate()
        .map(|(k, place)| {
            let record = with_place(carried.get(k).unwrap_or(&Value::Null), place);
            let project = shells.get(k).and_then(|&shell| window_project(shell, cx));
            with_project(record, project.map(|p| p.root))
        })
        .collect()
}

/// Qt's `keepStoredDocuments` for windows: the stored windows take the current places.
fn keep_stored_windows(current: &[Value], stored: Vec<Value>) -> Vec<Value> {
    let mut windows = stored;
    if windows.is_empty() {
        windows.push(json!({}));
    }
    for (k, record) in current.iter().enumerate() {
        match windows.get_mut(k) {
            Some(kept) => *kept = with_place(kept, &place_of(record)),
            None => windows.push(record.clone()),
        }
    }
    windows
}

/// Qt drops a lone window that has nothing to restore.
fn without_empty_window(mut windows: Vec<Value>) -> Vec<Value> {
    let empty = |record: &Value| {
        record.as_object().is_none_or(|fields| {
            fields
                .iter()
                .all(|(key, value)| key == "maximized" && value == &Value::Bool(false))
        })
    };
    if windows.len() == 1 && empty(&windows[0]) {
        windows.clear();
    }
    windows
}

/// Keeps each tab in the window it was saved in, with the record of any such window that isn't open.
fn keep_arrangement(session: &mut SessionJson, restored: &[Value]) {
    let window_of = |tab: &TabJson| tab.window.unwrap_or(0);
    let shown = session.tabs.iter().find(|t| t.active).map(window_of);
    for tab in &mut session.tabs {
        if shown == Some(window_of(tab)) {
            tab.current = tab.active;
        }
    }
    let used = session.tabs.iter().map(window_of).max().unwrap_or(0) as usize + 1;
    let open = session.windows.len();
    session
        .windows
        .extend(restored.iter().take(used).skip(open).cloned());
}

/// Whether the window `tab` was saved in isn't open, so that the tab shows in another one for now.
fn waits_for_its_window(tab: &TabJson, open_windows: usize) -> bool {
    tab.window
        .is_some_and(|window| window >= open_windows.max(1) as u64)
}

fn forget_arrangement(tab: &mut TabJson) {
    tab.window = None;
    tab.current = false;
}

/// The media `document` is saved with: its own, or the file the restored session named and that is
/// still missing.
fn save_media(document: DocumentId, tab: &mut TabJson, unresolved: &[Unresolved], cx: &App) {
    let media = tab_media(document, cx).cloned().unwrap_or_default();
    let or_missing = |own: &str, kind: &str| {
        let missing = unresolved
            .iter()
            .find(|u| own.is_empty() && u.document == document && u.kind == kind);
        missing.map_or_else(
            || (own.to_owned(), None),
            |u| (u.path.clone(), Some(u.position)),
        )
    };
    let (video, missing_position) = or_missing(&media.video, "video");
    tab.position = missing_position
        .or_else(|| shown_video_position(document, cx))
        .unwrap_or(media.position_ms);
    tab.audio = Some(or_missing(&media.audio, "audio").0).filter(|a| !a.is_empty() && *a != video);
    tab.keyframes = Some(or_missing(&media.keyframes, "keyframes").0).filter(|k| !k.is_empty());
    tab.timecodes = Some(or_missing(&media.timecodes, "timecodes").0).filter(|t| !t.is_empty());
    tab.video = video;
}

fn active_row(document: DocumentId, cx: &App) -> Option<usize> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session(document, cx)?;
    let active = session.selection().active?;
    session.document().lines().position(|l| l.id == active)
}

/// The tab of a missing file, as long as nothing else is in it.
fn reload_target(document: DocumentId, cx: &App) -> Option<ReloadTarget> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = ws.session(document, cx)?;
    let is_empty = !session.is_dirty() && ws.destination(document).is_none();
    is_empty.then(|| ReloadTarget {
        document,
        expected_generation: ws.generation(document),
        expected_revision: session.revision(),
    })
}

pub(crate) fn select_row(document: DocumentId, row: i64, cx: &mut App) {
    let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).session_entity(document))
    else {
        return;
    };
    session.update(cx, |session, cx| {
        let line = usize::try_from(row)
            .ok()
            .and_then(|row| session.document().lines().nth(row))
            .map(|line| line.id);
        if let Some(line) = line {
            session.set_selection(Selection::single(line), cx);
        }
    });
}

/// The documents whose tabs the session lists, in its order. A tab whose file is only being opened
/// isn't among them.
fn session_documents(cx: &App) -> Vec<DocumentId> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return Vec::new();
    };
    let shells = windows::shells(cx);
    let mut documents: Vec<_> = if shells.len() > 1 {
        let in_windows = shells.iter().flat_map(|&shell| ws.documents_in(shell));
        in_windows.collect()
    } else {
        ws.open_documents().to_vec()
    };
    let restored = cx.try_global::<SessionState>().map(|s| &s.unresolved);
    let is_restored = |id| restored.is_some_and(|files| files.iter().any(|u| u.document == id));
    documents.retain(|&id| !ws.is_loading(id) || is_restored(id));
    documents
}

/// The open tabs, each starting from the record it was loaded with.
fn current_session(cx: &mut App) -> SessionJson {
    let windows = window_records(cx);
    let (program, carried, restored, unresolved) = cx
        .try_global::<SessionState>()
        .map(|s| {
            (
                s.program.clone(),
                s.carried.clone(),
                s.windows.clone(),
                s.unresolved.clone(),
            )
        })
        .unwrap_or_default();
    let mut session = SessionJson {
        version: FORMAT_VERSION,
        program,
        windows,
        ..SessionJson::default()
    };
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return session;
    };
    let active = ws.last_document_in(ws.active_window());
    let shells = windows::shells(cx);
    let missing_subtitles = |id: DocumentId| {
        unresolved
            .iter()
            .find(|u| u.document == id && u.kind == "subtitles")
    };
    let path_of = |id: DocumentId| {
        ws.destination(id)
            .map(Path::to_path_buf)
            .or_else(|| missing_subtitles(id).map(|u| PathBuf::from(&u.path)))
            .unwrap_or_default()
    };
    let record = |id: DocumentId| carried.get(&path_of(id)).cloned().unwrap_or_default();
    let documents = session_documents(cx);
    session.tabs = documents
        .iter()
        .map(|&id| {
            let missing = missing_subtitles(id);
            let path = path_of(id);
            let mut tab = record(id);
            let shell = ws.window_of(id);
            let shown = shell.and_then(|shell| ws.last_document_in(shell));
            if !waits_for_its_window(&tab, shells.len()) {
                let k = shells.iter().position(|&open| Some(open) == shell);
                tab.window = k.filter(|&k| k > 0).map(|k| k as u64);
                if shown.is_some_and(|shown| !waits_for_its_window(&record(shown), shells.len())) {
                    tab.current = shown == Some(id);
                }
            }
            save_media(id, &mut tab, &unresolved, cx);
            tab.active = Some(id) == active;
            tab.active_line = match missing {
                Some(missing) => missing.active_line,
                None => active_row(id, cx).unwrap_or(0) as i64,
            };
            tab.scroll = grid_scroll_position(id, cx).unwrap_or(0) as i64;
            tab.marks_since = cx
                .try_global::<RowMarksHandle>()
                .and_then(|marks| marks.0.read(cx).since(id))
                .map(str::to_owned);
            tab.source_lines = !shows_generated_lines(id, cx);
            match remembered_unseen_sources(id, cx) {
                UnseenSources::These(sources) => {
                    tab.unseen_sources = sources.iter().map(HssId::to_string).collect();
                }
                UnseenSources::AllBut(only) => tab.only_source = Some(only.to_string()),
            }
            tab.subtitles = path.to_string_lossy().into_owned();
            tab
        })
        .collect();
    for (tab, document) in session.tabs.iter_mut().zip(documents) {
        if let Some(layout) = tab_layout(document, cx) {
            tab.layout = Some(layout);
        }
    }
    keep_arrangement(&mut session, &restored);
    session
}

/// Qt's `saveLastSession`: an empty session from a run that never had tabs keeps the stored tabs.
fn save_last_session(closing: bool, cx: &mut App) {
    if !cx.has_global::<SessionState>() {
        return;
    }
    let mut session = current_session(cx);
    let Some(state) = cx.try_global::<SessionState>() else {
        return;
    };
    let Some(path) = state.last_session.clone().filter(|_| state.writable) else {
        return;
    };
    let had_tabs = state.had_tabs || !session.tabs.is_empty();
    if !had_tabs && let Some(stored) = stored_session(cx).filter(|s| !s.tabs.is_empty()) {
        let stored = Arc::unwrap_or_clone(stored);
        session.tabs = stored.tabs;
        session.windows = keep_stored_windows(&session.windows, stored.windows);
    }
    session.windows = without_empty_window(std::mem::take(&mut session.windows));
    session.closed = Some(closing);
    let session = Arc::new(session);
    let state = cx.global_mut::<SessionState>();
    state.had_tabs = had_tabs;
    state.writable = !closing;
    state.saved = Some(Arc::clone(&session));
    state.saves.save(path, session);
}

/// What the last-session file holds, or is about to.
fn stored_session(cx: &App) -> Option<Arc<SessionJson>> {
    let state = cx.try_global::<SessionState>()?;
    let path = state.last_session.as_deref()?;
    let saved = state.saved.clone();
    saved.or_else(|| read_session_at(path, cx).map(Arc::new))
}

/// Saves the session once the current update is over: it reads the panels, which may run this.
pub(crate) fn save_last_session_soon(cx: &mut App) {
    cx.defer(|cx| save_last_session(false, cx));
}

/// Qt's `lastSessionSummary().names`: what the last-session file holds right now.
pub(crate) fn last_session_names(cx: &App) -> Vec<String> {
    stored_session(cx).map(|s| s.names()).unwrap_or_default()
}

/// Qt's `StartupOffer.onHomeChanged`: leaving Home ends an offer that doesn't keep with documents.
fn end_offer_off_home(has_documents: bool, cx: &mut App) {
    if !has_documents || !cx.has_global::<SessionState>() {
        return;
    }
    let state = cx.global_mut::<SessionState>();
    if state.offer.is_some_and(|o| !o.keep_with_documents) {
        state.offer = None;
        crate::banners::changed(cx);
    }
}

/// Qt's `reviewSession`: asks about unsaved documents, then the session replaces the open tabs.
fn load(session: SessionJson, cx: &mut App) -> Value {
    let tabs = session.tabs.len();
    if cx.has_global::<SessionState>() {
        let autosaves = super::autosave::leftovers(cx).len();
        let state = cx.global_mut::<SessionState>();
        state.pending = Some(session);
        state.offer = state
            .offer
            .filter(|o| o.kind != OfferKind::Ask && autosaves > 0)
            .map(|o| Offer {
                restorable: false,
                keep_with_documents: true,
                ..o
            });
        crate::banners::changed(cx);
    }
    super::file_menu::review_then_load_session(cx);
    json!({ "tabs": tabs })
}

/// Runs once the unsaved-changes review let the pending session through.
pub(super) fn apply_pending(cx: &mut App) {
    if !cx.has_global::<SessionState>() {
        return;
    }
    let Some(session) = cx.global_mut::<SessionState>().pending.take() else {
        return;
    };
    let open_windows = windows::shells(cx).len().max(1);
    let opening: Vec<_> = session
        .windows
        .iter()
        .skip(open_windows)
        .map(|record| windows::open_placed(place_of(record), cx))
        .collect();
    if opening.is_empty() {
        replace_tabs(session, open_windows, cx);
        return;
    }
    let given_up = super::file_menu::documents_with_unsaved_work(cx);
    cx.spawn(async move |cx| {
        for window in opening {
            window.await.ok();
        }
        cx.update(|cx| {
            let unsaved = super::file_menu::documents_with_unsaved_work(cx);
            if unsaved.iter().all(|id| given_up.contains(id)) {
                replace_tabs(session, open_windows, cx);
            } else {
                cx.global_mut::<SessionState>().pending = Some(session);
                super::file_menu::review_then_load_session(cx);
            }
        });
    })
    .detach();
}

/// Closes every tab and opens the session's, each in its own window if that is open. The first
/// `to_place` windows were open before and move to their saved places.
fn replace_tabs(session: SessionJson, to_place: usize, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let open = ws.read(cx).tabs().to_vec();
    ws.update(cx, |ws, cx| {
        for tab in open {
            ws.close_tab(tab, cx);
        }
    });
    let mut shells = windows::shells(cx);
    let surplus = shells.split_off(session.windows.len().max(1).min(shells.len()));
    for &shell in &surplus {
        crate::projects::forget_window(shell, cx);
    }
    cx.defer(move |cx| {
        for shell in surplus {
            windows::remove(shell, cx);
        }
    });
    let state = cx.global_mut::<SessionState>();
    state.unresolved.clear();
    state.carried.values_mut().for_each(forget_arrangement);
    state.windows.clone_from(&session.windows);
    let (mut active, mut current, mut last) = (None, Vec::new(), None);
    let mut loading = Vec::new();
    for mut tab in session.tabs {
        if tab
            .window
            .is_some_and(|k| k >= session.windows.len() as u64)
        {
            forget_arrangement(&mut tab);
        }
        let own_window = shells.get(tab.window.unwrap_or(0) as usize);
        if let Some(&shell) = own_window.or(shells.first()) {
            ws.update(cx, |ws, cx| ws.activate_window(shell, cx));
        }
        let id = open_saved_tab(&tab, &mut loading, cx);
        if tab.current && own_window.is_some() {
            current.push(id);
        }
        if tab.active {
            active = Some(id);
        }
        last = Some(id);
        if own_window.is_some() {
            forget_arrangement(&mut tab);
        }
        carry(tab, cx);
    }
    for (k, &shell) in shells.iter().enumerate() {
        let project = session.windows.get(k).and_then(|w| w["project"].as_str());
        crate::projects::restore_project(shell, project.unwrap_or_default(), cx);
    }
    loading.sort_by_key(|id| (Some(*id) != active.or(last), !current.contains(id)));
    ws.update(cx, |ws, cx| {
        for id in current {
            if let Some(shell) = ws.window_of(id) {
                ws.set_active_in(shell, id, cx);
            }
        }
        match active.or(last) {
            Some(id) => {
                ws.set_active(id, cx);
            }
            None => {
                if let Some(&first) = shells.first() {
                    ws.activate_window(first, cx);
                }
                ws.create_new(cx);
            }
        }
    });
    for (k, record) in session.windows.iter().enumerate().take(to_place) {
        windows::place_window(k, place_of(record), cx);
    }
    for document in loading {
        load_subtitles(document, Asked::WithTheSession, cx);
    }
    crate::banners::changed(cx);
    if shells.len() > 1
        && let Some(front) = windows::handle_of(ws.read(cx).active_window(), cx)
    {
        cx.defer(move |cx| {
            let _ = front.update(cx, |_, window, _| window.activate_window());
        });
    }
    save_last_session_soon(cx);
}

/// Opens `tab` in the active window with its media and layout. A tab whose file is there is added
/// to `loading`, for [`load_subtitles`] to fill.
fn open_saved_tab(tab: &TabJson, loading: &mut Vec<DocumentId>, cx: &mut App) -> DocumentId {
    let path = Path::new(&tab.subtitles);
    let is_there = !tab.subtitles.is_empty() && path.is_file();
    let ws = cx.global::<WorkspaceHandle>().0.clone();
    let id = ws.update(cx, |ws, cx| {
        if is_there {
            ws.open_loading_in(ws.active_window(), path, cx)
        } else {
            ws.create_new(cx)
        }
    });
    if !tab.subtitles.is_empty() {
        unresolve(id, "subtitles", &tab.subtitles, tab, cx);
    }
    if is_there {
        loading.push(id);
    }
    restore_media(id, tab, cx);
    if let Some(layout) = &tab.layout {
        let title = tab_title(id, cx);
        set_tab_layout(id, layout, Some(&title), cx);
    }
    id
}

/// Keeps the parts of `tab`'s record this version doesn't use, for when its file is saved again.
fn carry(tab: TabJson, cx: &mut App) {
    if !tab.subtitles.is_empty() {
        let path = PathBuf::from(&tab.subtitles);
        cx.global_mut::<SessionState>().carried.insert(path, tab);
    }
}

fn media_exists(kind: &str, path: &str) -> bool {
    match kind {
        "video" if is_dummy_video(path) => parse_dummy_video(path).is_some(),
        "audio" if AudioBox::is_dummy_name(path) => true,
        _ => Path::new(path).is_file(),
    }
}

/// Gives a restored tab its media, to open when the tab is shown, and lists the files that are gone.
fn restore_media(document: DocumentId, tab: &TabJson, cx: &mut App) {
    record_grid_scroll_position(document, usize::try_from(tab.scroll).unwrap_or(0), cx);
    let only = tab.only_source.as_ref();
    let unseen = match only.and_then(|id| HssId::parse(id).ok()) {
        Some(only) => UnseenSources::AllBut(only),
        None => {
            let sources = tab.unseen_sources.iter();
            UnseenSources::These(sources.filter_map(|id| HssId::parse(id).ok()).collect())
        }
    };
    if tab.source_lines || unseen != UnseenSources::default() {
        GeneratedLinesStore::global(cx).update(cx, |store, cx| {
            store.set_shown(document, !tab.source_lines, cx);
            store.set_unseen(document, unseen, cx);
        });
    }
    if let (Some(since), Some(marks)) = (&tab.marks_since, cx.try_global::<RowMarksHandle>()) {
        let marks = marks.0.clone();
        marks.update(cx, |marks, cx| {
            marks.set_since(document, Some(since.clone()), cx);
        });
    }
    let mut found = |kind: &'static str, path: &str| {
        if path.is_empty() || media_exists(kind, path) {
            return path.to_owned();
        }
        unresolve(document, kind, path, tab, cx);
        String::new()
    };
    let keyframes = found("keyframes", tab.keyframes.as_deref().unwrap_or_default());
    let timecodes = found("timecodes", tab.timecodes.as_deref().unwrap_or_default());
    let video = found("video", &tab.video);
    let audio = found("audio", tab.audio.as_deref().unwrap_or_default());
    let position_ms = if video.is_empty() { 0 } else { tab.position };
    update_tab_media(document, cx, |media| {
        *media = TabMedia {
            video,
            position_ms,
            audio,
            keyframes,
            timecodes,
            ..TabMedia::default()
        };
    });
}

fn unresolve(document: DocumentId, kind: &'static str, path: &str, tab: &TabJson, cx: &mut App) {
    cx.global_mut::<SessionState>().unresolved.push(Unresolved {
        document,
        kind,
        path: path.to_owned(),
        active_line: tab.active_line,
        position: tab.position,
        is_opening: false,
    });
}

fn unresolved_subtitles(document: DocumentId, cx: &mut App) -> Option<(usize, &mut Unresolved)> {
    let unresolved = &cx.try_global::<SessionState>()?.unresolved;
    let row = unresolved
        .iter()
        .position(|u| u.document == document && u.kind == "subtitles")?;
    Some((row, &mut cx.global_mut::<SessionState>().unresolved[row]))
}

#[derive(Clone, Copy, PartialEq)]
enum Asked {
    WithTheSession,
    ForThisFile,
}

/// Loads the file of a loading tab in the background.
fn load_subtitles(document: DocumentId, asked: Asked, cx: &mut App) {
    let Some(target) = reload_target(document, cx) else {
        return;
    };
    let Some((_, entry)) = unresolved_subtitles(document, cx) else {
        return;
    };
    entry.is_opening = true;
    let path = PathBuf::from(&entry.path);
    let done = move |file: LoadedFile, cx: &mut App| subtitles_loaded(document, asked, file, cx);
    load_for_tab(path, OpenEntryPoint::SessionFile, target, done, cx);
    crate::banners::changed(cx);
}

fn subtitles_loaded(document: DocumentId, asked: Asked, file: LoadedFile, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some((row, entry)) = unresolved_subtitles(document, cx) else {
        return;
    };
    entry.is_opening = false;
    let entry = entry.clone();
    match file {
        LoadedFile::Staged(staged) => {
            let path = staged.path.clone();
            let shown = ws.update(cx, |ws, cx| {
                ws.finish_loading(document, *staged, cx)?;
                ws.set_destination(document, Some(path), cx);
                Ok::<_, LoadError>(())
            });
            if shown.is_ok() {
                cx.global_mut::<SessionState>().unresolved.remove(row);
                select_row(document, entry.active_line, cx);
                save_last_session_soon(cx);
            } else {
                ws.update(cx, |ws, cx| ws.stop_loading(document, cx));
            }
        }
        LoadedFile::Failed(problem) => {
            ws.update(cx, |ws, cx| ws.stop_loading(document, cx));
            if !import_candidates(Path::new(&entry.path), cx).is_empty() {
                restore_notice(problem.into(), cx);
            } else if asked == Asked::ForThisFile {
                let file = [("arg1", file_name(&entry.path))];
                let text = tr_args(cx, "session-could-not-open-nothing-was", &file);
                restore_notice(text, cx);
            }
        }
        LoadedFile::Cancelled if asked == Asked::WithTheSession => {
            ws.update(cx, |ws, cx| ws.close(document, cx));
        }
        LoadedFile::Cancelled => ws.update(cx, |ws, cx| ws.stop_loading(document, cx)),
    }
    crate::banners::changed(cx);
}

fn restore_notice(text: SharedString, cx: &mut App) {
    let title = tr(cx, "session-restore-session");
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |t, cx| {
            t.push(ToastLevel::Warning, format!("{title}: {text}"), None, cx);
        });
    }
}

fn file_name(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Qt's `retryRestore`.
fn retry_restore(row: usize, cx: &mut App) -> bool {
    let Some(entry) = cx
        .try_global::<SessionState>()
        .and_then(|s| s.unresolved.get(row).cloned())
    else {
        return false;
    };
    if !media_exists(entry.kind, &entry.path) {
        let text = tr_args(
            cx,
            "session-could-not-find",
            &[("arg1", entry.path.clone())],
        );
        restore_notice(text, cx);
        return false;
    }
    if entry.kind == "subtitles" {
        if reload_target(entry.document, cx).is_none() {
            let text = tr_args(
                cx,
                "session-the-tab-of-has-other",
                &[("arg1", file_name(&entry.path))],
            );
            restore_notice(text, cx);
            return false;
        }
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            let path = Path::new(&entry.path);
            ws.update(cx, |ws, cx| ws.start_loading(entry.document, path, cx));
        }
        load_subtitles(entry.document, Asked::ForThisFile, cx);
        return true;
    }
    let file = update_tab_media(entry.document, cx, |media| {
        let path = entry.path.clone();
        match entry.kind {
            "video" => {
                media.set_video(path);
                media.position_ms = entry.position;
                MediaFile::Video
            }
            "audio" => {
                media.audio = path;
                MediaFile::Audio
            }
            "keyframes" => {
                media.keyframes = path;
                MediaFile::Keyframes
            }
            _ => {
                media.timecodes = path;
                MediaFile::Timecodes
            }
        }
    });
    reopen_tab_media(entry.document, file, cx);
    cx.global_mut::<SessionState>().unresolved.remove(row);
    save_last_session_soon(cx);
    crate::banners::changed(cx);
    true
}

/// Qt's `relinkRestore`: the user finds the file, then it is retried from there.
fn relink_restore(row: usize, cx: &mut App) -> Result<Value, CommandError> {
    let entry = cx
        .try_global::<SessionState>()
        .and_then(|s| s.unresolved.get(row).cloned())
        .ok_or_else(|| CommandError::Execution("no such unresolved restore".into()))?;
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("no file dialog".into()))?;
    let (role, filters) = match entry.kind {
        "subtitles" => (FileDialogRole::Subtitles, open_subtitles_filters(cx)),
        "video" => (FileDialogRole::Video, video_filters()),
        "audio" => (FileDialogRole::Audio, audio_filters()),
        "keyframes" => (FileDialogRole::Keyframes, keyframes_filters()),
        _ => (FileDialogRole::Timecodes, timecodes_filters()),
    };
    let missing = Path::new(&entry.path).parent().map(Path::to_path_buf);
    let folder = missing
        .filter(|f| f.is_dir())
        .or_else(|| {
            cx.try_global::<LastDirMemory>()
                .and_then(|m| m.directory_for(role).map(PathBuf::from))
        })
        .unwrap_or_default();
    let request = OpenFileRequest {
        role,
        prompt_ftl: Cow::Borrowed("session-find"),
        filters,
        multiple: false,
        initial_dir: None,
    };
    let title = tr_args(cx, "session-find", &[("arg1", file_name(&entry.path))]);
    backend.open_files(
        request,
        folder,
        title,
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            let Some(state) = cx.try_global::<SessionState>() else {
                return;
            };
            let Some(row) = state
                .unresolved
                .iter()
                .position(|u| u.document == entry.document && u.kind == entry.kind)
            else {
                return;
            };
            cx.global_mut::<SessionState>().unresolved[row].path =
                chosen.to_string_lossy().into_owned();
            retry_restore(row, cx);
        }),
    );
    Ok(json!({ "picker": true }))
}

/// Qt's `unresolvedBars`: one warning bar per missing file of the current tab, not closable.
pub(crate) fn unresolved_bars(cx: &App) -> Value {
    let Some(state) = cx.try_global::<SessionState>() else {
        return json!([]);
    };
    let current = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_document());
    let bars: Vec<Value> = state
        .unresolved
        .iter()
        .enumerate()
        .filter(|(_, u)| Some(u.document) == current && !u.is_opening)
        .map(|(row, u)| {
            let text_id = match u.kind {
                "subtitles" => "session-this-tab-s-subtitles-was",
                "video" => "session-this-tab-s-video-was",
                "audio" => "session-this-tab-s-audio-was",
                "keyframes" => "session-this-tab-s-keyframes-was",
                "timecodes" => "session-this-tab-s-timecodes-file",
                _ => "session-was-not-found",
            };
            let args = json!({ "row": row });
            json!({
                "key": format!("unresolved-{row}"),
                "severity": "warning",
                "text": tr_args(cx, text_id, &[("arg1", file_name(&u.path))]).to_string(),
                "closable": false,
                "actions": [
                    { "icon_role": "refresh", "label": tr(cx, "session-retry").to_string(),
                      "command": "session.restore.retry", "args": args },
                    { "icon_role": "folder-open", "label": tr(cx, "session-relink").to_string(),
                      "command": "session.restore.relink", "args": args },
                    { "icon_role": "remove", "label": tr(cx, "session-remove").to_string(),
                      "command": "session.restore.remove", "args": args },
                ],
            })
        })
        .collect();
    Value::Array(bars)
}

fn row_arg(args: &Value) -> Result<usize, CommandError> {
    args.get("row")
        .and_then(Value::as_u64)
        .map(|r| r as usize)
        .ok_or_else(|| CommandError::Execution("missing \"row\"".into()))
}

fn load_last_session(cx: &mut App) -> Result<Value, CommandError> {
    let path = cx
        .try_global::<SessionState>()
        .and_then(|s| s.last_session.clone())
        .ok_or_else(|| CommandError::Execution("no user folder for the last session".into()))?;
    crate::background_writes::finish();
    let last = read_last_session(&path, cx);
    cx.global_mut::<SessionState>().writable = last.writable;
    Ok(last.session.map_or(Value::Null, |s| load(s, cx)))
}

fn session_folder(cx: &App) -> PathBuf {
    cx.try_global::<LastDirMemory>()
        .and_then(|m| m.directory_for(FileDialogRole::Session).map(PathBuf::from))
        .or_else(|| {
            cx.try_global::<SessionState>()
                .and_then(|s| s.last_session.as_ref()?.parent().map(PathBuf::from))
        })
        .unwrap_or_default()
}

fn remember_folder(path: &Path, cx: &mut App) {
    if cx.has_global::<LastDirMemory>() {
        cx.update_global::<LastDirMemory, _>(|m, _| {
            m.remember_chosen(FileDialogRole::Session, path, false)
        });
    }
}

/// The other computer a UNC or device path reaches, or the whole path when it names none.
/// `\\?\C:\` is a local drive.
fn network_target(path: &str) -> Option<&str> {
    const SEPARATORS: [char; 2] = ['\\', '/'];
    let rest = path
        .strip_prefix(SEPARATORS)
        .and_then(|rest| rest.strip_prefix(SEPARATORS))?;
    let device = rest
        .strip_prefix(['?', '.'])
        .and_then(|rest| rest.strip_prefix(SEPARATORS));
    let share = match device.map(|device| (device, device.as_bytes())) {
        None => rest,
        Some((_, [drive, b':', ..])) if drive.is_ascii_alphabetic() => return None,
        Some((device, [b'U' | b'u', b'N' | b'n', b'C' | b'c', b'\\' | b'/', ..])) => &device[4..],
        Some(_) => return Some(path),
    };
    share
        .split(SEPARATORS)
        .next()
        .filter(|host| !host.is_empty())
        .or(Some(path))
}

fn network_hosts(session: &SessionJson) -> Vec<String> {
    let files = session.tabs.iter().flat_map(|tab| {
        let optional = [&tab.audio, &tab.keyframes, &tab.timecodes];
        [&tab.subtitles, &tab.video]
            .into_iter()
            .chain(optional.into_iter().flatten())
            .map(String::as_str)
    });
    let projects = session.windows.iter().filter_map(|w| w["project"].as_str());
    let mut hosts: Vec<String> = Vec::new();
    for host in files.chain(projects).filter_map(network_target) {
        if !hosts
            .iter()
            .any(|h| h.to_lowercase() == host.to_lowercase())
        {
            hosts.push(host.to_owned());
        }
    }
    hosts
}

/// Looking up a file on another computer already connects to it, and Windows signs in there.
fn ask_network(path: &Path, hosts: &[String], session: SessionJson, cx: &mut App) {
    let names = [("arg1", file_name(path)), ("arg2", hosts.join(", "))];
    let question = Message {
        id: SESSION_QUESTION,
        severity: Severity::Warning,
        title: tr(cx, "session-load-session"),
        text: tr(cx, "session-this-session-opens-files-on"),
        detail: vec![tr_args(cx, "session-names-files-on-opening-it", &names)],
        accept: tr(cx, "session-open"),
        reject: Some(tr(cx, "session-cancel")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    ask(
        question,
        Box::new(move |open, cx| {
            if open {
                load(session, cx);
            }
        }),
        cx,
    );
}

fn load_session_file(path: &Path, cx: &mut App) {
    let read = match std::fs::read(path) {
        Ok(bytes) => read_session(&bytes, &say(cx)),
        Err(_) if !path.exists() => return,
        Err(_) => Err(whole_file(
            tr(cx, "session-it-could-not-be-read").to_string(),
        )),
    };
    match read {
        Ok(session) => match network_hosts(&session) {
            hosts if hosts.is_empty() => {
                load(session, cx);
            }
            hosts => ask_network(path, &hosts, session, cx),
        },
        Err(failure) => {
            let text = problem_text(path, &failure, cx);
            notice(
                ToastLevel::Error,
                "main-window-load-session-from-file-1a6254a5",
                &text,
                cx,
            );
        }
    }
}

fn load_session_from_file(cx: &mut App) -> Result<Value, CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("no file dialog".into()))?;
    let request = OpenFileRequest {
        role: FileDialogRole::Session,
        prompt_ftl: Cow::Borrowed("session-load-session"),
        filters: session_load_filters(),
        multiple: false,
        initial_dir: None,
    };
    let folder = session_folder(cx);
    let title = tr(cx, "session-load-session");
    backend.open_files(
        request,
        folder,
        title,
        cx,
        Box::new(|outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            remember_folder(&path, cx);
            load_session_file(&path, cx);
        }),
    );
    Ok(json!({ "picker": true }))
}

fn save_session_to_file(cx: &mut App) -> Result<Value, CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("no file dialog".into()))?;
    let request = SaveFileRequest {
        role: FileDialogRole::Session,
        prompt_ftl: Cow::Borrowed("session-save-session"),
        filters: session_save_filters(),
        suggested_name: None,
        default_extension: Some("hksession".to_owned()),
        initial_dir: None,
    };
    let folder = session_folder(cx);
    let title = tr(cx, "session-save-session");
    backend.save_file(
        request,
        folder,
        title,
        cx,
        Box::new(|outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            remember_folder(&path, cx);
            save_session_to(&path, cx);
        }),
    );
    Ok(json!({ "picker": true }))
}

/// What saving a session to a chosen file runs into before it writes.
#[derive(Debug, PartialEq)]
enum SessionTarget {
    Write(PathBuf),
    /// The chooser asked about another name than this one, and this one exists.
    AskReplace(PathBuf),
    ReadOnly,
}

fn session_target(chosen: &Path, cx: &mut App) -> SessionTarget {
    let extension = chosen.extension().map(|e| e.to_ascii_lowercase());
    if extension.as_ref().is_none_or(|e| e == "kls") {
        let path = chosen.with_extension("hksession");
        return match path.exists() {
            true => SessionTarget::AskReplace(path),
            false => SessionTarget::Write(path),
        };
    }
    if read_only(chosen, cx) {
        return SessionTarget::ReadOnly;
    }
    SessionTarget::Write(chosen.to_path_buf())
}

fn save_session_to(chosen: &Path, cx: &mut App) {
    match session_target(chosen, cx) {
        SessionTarget::Write(path) => write_session_or_tell(&path, cx),
        SessionTarget::AskReplace(path) => {
            let question = Message {
                id: SESSION_QUESTION,
                severity: Severity::Warning,
                title: tr(cx, "session-save-session"),
                text: tr_args(cx, "session-already-exists", &[("arg1", file_name(&path))]),
                detail: vec![tr(cx, "session-sessions-are-saved-as-hksession")],
                accept: tr(cx, "session-replace"),
                reject: Some(tr(cx, "session-cancel")),
                default: DefaultButton::Reject,
                destructive: false,
            };
            ask(
                question,
                Box::new(move |replace, cx| {
                    if replace && read_only(&path, cx) {
                        warn_session_read_only(&path, cx);
                    } else if replace {
                        write_session_or_tell(&path, cx);
                    }
                }),
                cx,
            );
        }
        SessionTarget::ReadOnly => warn_session_read_only(chosen, cx),
    }
}

fn write_session_or_tell(path: &Path, cx: &mut App) {
    let session = current_session(cx);
    if !write_session(path, &session) {
        let notice = save_failed_notice(&file_name(path), cx).details(path.display().to_string());
        post_notice(cx, notice);
    }
}

fn warn_session_read_only(path: &Path, cx: &mut App) {
    let question = Message {
        id: SESSION_QUESTION,
        severity: Severity::Warning,
        title: tr(cx, "session-save-session"),
        text: tr_args(cx, "session-is-read-only", &[("arg1", file_name(path))]),
        detail: vec![tr(cx, "session-save-the-session-under-another")],
        accept: tr(cx, "session-save-as"),
        reject: Some(tr(cx, "session-cancel")),
        default: DefaultButton::Accept,
        destructive: false,
    };
    ask(
        question,
        Box::new(|save_as, cx| {
            if save_as {
                let _ = save_session_to_file(cx);
            }
        }),
        cx,
    );
}

pub(super) fn observe_startup_offer<V: 'static>(
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global::<SessionState>(on_change)
}

/// Qt's `StartupOffer` text as JSON for the inline bar strip and Home card, or `null`.
pub(crate) fn startup_offer(cx: &App) -> Value {
    let Some(state) = cx.try_global::<SessionState>() else {
        return Value::Null;
    };
    let Some(offer) = state.offer else {
        return Value::Null;
    };
    let names = state
        .start
        .as_ref()
        .map(SessionJson::names)
        .unwrap_or_default();
    let n = names.len();
    let count = i64::try_from(n).unwrap_or(i64::MAX);
    let autosaves = super::autosave::leftovers(cx).len();
    let (title, detail, bar) = if offer.kind != OfferKind::Ask {
        let session_text = if !offer.restorable || n == 0 {
            None
        } else if n == 1 {
            Some(tr_args(
                cx,
                "session-the-last-session-had-1",
                &[("arg1", names[0].clone())],
            ))
        } else {
            Some(tr_count(
                cx,
                "session-the-last-session-had-documents",
                count,
                &[("arg1", names.join(", "))],
            ))
        };
        let autosave_text = match autosaves {
            0 => None,
            1 => Some(tr(cx, "session-unsaved-work-in-1-document")),
            k => Some(tr_count(
                cx,
                "session-unsaved-work-in-documents-was",
                k as i64,
                &[],
            )),
        };
        let detail = [session_text, autosave_text]
            .into_iter()
            .flatten()
            .map(|t| t.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let (title, sentence) = match offer.kind {
            OfferKind::Copies => ("session-unsaved-copies", "session-unsaved-copies-bar"),
            _ => (
                "session-hikarisub-did-not-close-properly-fb8c89fd",
                "session-hikarisub-did-not-close-properly-07ca92df",
            ),
        };
        let bar = format!("{} {detail}", tr(cx, sentence));
        (tr(cx, title), detail, bar)
    } else {
        let documents = if n == 1 {
            tr(cx, "session-1-document")
        } else {
            tr_count(cx, "session-documents", count, &[])
        };
        let bar = if n == 1 {
            tr(cx, "session-restore-the-last-session-1")
        } else {
            tr_count(cx, "session-restore-the-last-session-documents", count, &[])
        };
        (
            tr(cx, "session-restore-the-last-session"),
            format!("{documents} · {}", names.join(", ")),
            bar.to_string(),
        )
    };
    json!({
        "kind": offer.kind.name(),
        "severity": if offer.kind == OfferKind::Crash { "warning" } else { "info" },
        "title": title.to_string(),
        "detail": detail,
        "bar_text": bar,
        "names": names,
        "restorable": offer.restorable,
        "autosave_count": autosaves,
        "keep_with_documents": offer.keep_with_documents,
        "restore_label": tr(cx, if offer.kind != OfferKind::Ask { "session-restore-session" } else { "session-restore" }).to_string(),
        "restore_command": "app.startup_offer.restore",
        "autosaves_label": tr(cx, "session-autosaves-924803ce").to_string(),
        "autosaves_command": "GLOBAL_OPEN_AUTO_SAVE",
        "dismiss_command": "app.startup_offer.dismiss",
        "always_command": "app.startup_offer.always",
    })
}

fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_LOAD_LAST_SESSION", |_, _, cx| load_last_session(cx));
        reg.register_handler("GLOBAL_LOAD_EXTERNAL_SESSION", |args, _, cx| {
            match args.get("file").and_then(Value::as_str) {
                Some(file) if !file.is_empty() => {
                    load_session_file(Path::new(file), cx);
                    Ok(json!({ "file": file }))
                }
                _ => load_session_from_file(cx),
            }
        });
        reg.register_handler("GLOBAL_SAVE_EXTERNAL_SESSION", |_, _, cx| {
            save_session_to_file(cx)
        });
        reg.register_handler("app.startup_offer", |_, _, cx| Ok(startup_offer(cx)));
        reg.register_handler("app.startup_offer.restore", |_, _, cx| {
            let start = cx
                .try_global::<SessionState>()
                .and_then(|s| s.start.clone());
            Ok(start.map_or(Value::Null, |s| load(s, cx)))
        });
        reg.register_handler("app.startup_offer.dismiss", |_, _, cx| {
            if cx.has_global::<SessionState>() {
                cx.global_mut::<SessionState>().offer = None;
                crate::banners::changed(cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler("app.startup_offer.always", |args, _, cx| {
            let mode: i64 = if args.get("on").and_then(Value::as_bool) == Some(false) {
                1
            } else {
                2
            };
            let settings = cx
                .try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .ok_or_else(|| CommandError::Execution("settings are not installed".into()))?;
            settings
                .update(cx, |s, cx| s.set(ids::SESSION_RESTORE, mode, cx))
                .map_err(|e| CommandError::Execution(format!("{e:?}")))?;
            Ok(json!({ "session_restore": mode }))
        });
        reg.register_handler("app.unresolved_restores", |_, _, cx| {
            Ok(unresolved_bars(cx))
        });
        reg.register_handler("session.restore.retry", |args, _, cx| {
            Ok(json!({ "restored": retry_restore(row_arg(args)?, cx) }))
        });
        reg.register_handler("session.restore.relink", |args, _, cx| {
            relink_restore(row_arg(args)?, cx)
        });
        reg.register_handler("session.restore.remove", |args, _, cx| {
            let row = row_arg(args)?;
            if cx
                .try_global::<SessionState>()
                .is_some_and(|s| row < s.unresolved.len())
            {
                cx.global_mut::<SessionState>().unresolved.remove(row);
                crate::banners::changed(cx);
                save_last_session_soon(cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler("app.last_session", |_, _, cx| {
            Ok(json!({ "names": last_session_names(cx) }))
        });
    });
}

pub(crate) fn install(
    user_folder: Option<&Path>,
    version: &str,
    started_with_paths: bool,
    cx: &mut App,
) {
    let last_session = user_folder.map(|f| f.join(LAST_SESSION));
    let LastSession {
        session: start,
        writable,
    } = match last_session.as_deref() {
        Some(path) => {
            convert_last_session(path, cx);
            read_last_session(path, cx)
        }
        None => LastSession {
            session: None,
            writable: false,
        },
    };
    let carried = start
        .iter()
        .flat_map(|s| &s.tabs)
        .filter(|t| !t.subtitles.is_empty())
        .map(|t| {
            let mut tab = t.clone();
            forget_arrangement(&mut tab);
            (PathBuf::from(&t.subtitles), tab)
        })
        .collect();
    let windows = start
        .as_ref()
        .map(|s| s.windows.clone())
        .unwrap_or_default();
    cx.set_global(SessionState {
        last_session,
        saves: Arc::default(),
        saved: None,
        writable,
        program: format!("HikariSub v{version}"),
        start,
        started_with_paths,
        had_tabs: false,
        offer: None,
        carried,
        pending: None,
        windows,
        unresolved: Vec::new(),
    });
    register(cx);
    crate::tab_media::install(cx);
    if cx
        .try_global::<SessionState>()
        .is_some_and(|s| s.last_session.is_some())
    {
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            cx.observe(&ws, |ws, cx| {
                let open = ws.read(cx).open_documents().to_vec();
                let unresolved = &mut cx.global_mut::<SessionState>().unresolved;
                let before = unresolved.len();
                unresolved.retain(|u| open.contains(&u.document));
                if unresolved.len() != before {
                    crate::banners::changed(cx);
                }
                let first_window_has_tabs = ws.read(cx).tabs_in(WindowId(0)).next().is_some();
                end_offer_off_home(first_window_has_tabs, cx);
                if ws.read(cx).tabs().is_empty() && !cx.global::<SessionState>().had_tabs {
                    return;
                }
                save_last_session(false, cx);
            })
            .detach();
        }
        cx.on_app_quit(|cx| {
            crate::projects::keep_open_tabs(cx);
            save_last_session(true, cx);
            async {}
        })
        .detach();
    }
}

/// The main window's saved place. `windows::open` brings it back onto a screen.
pub(crate) fn main_window_bounds(cx: &App) -> Option<WindowBounds> {
    let record = cx.try_global::<SessionState>()?.windows.first()?;
    let num = |key: &str| record.get(key).and_then(Value::as_f64).map(|v| v as f32);
    let (width, height) = (num("width")?, num("height")?);
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let normal = Bounds::new(
        point(px(num("x").unwrap_or(0.0)), px(num("y").unwrap_or(0.0))),
        size(px(width), px(height)),
    );
    Some(
        if record.get("maximized").and_then(Value::as_bool) == Some(true) {
            WindowBounds::Maximized(normal)
        } else {
            WindowBounds::Windowed(normal)
        },
    )
}

/// Qt's `startupSession` (load when "always restore") and `StartupOffer.begin`.
pub(crate) fn started(cx: &mut App) {
    let Some(state) = cx.try_global::<SessionState>() else {
        return;
    };
    if state.last_session.is_none() {
        return;
    }
    let start = state.start.clone();
    let with_paths = state.started_with_paths;
    let names = start.as_ref().map(SessionJson::names).unwrap_or_default();
    let mode = cx.try_global::<SettingsHandle>().map_or(0, |s| {
        s.0.read(cx).integer(ids::SESSION_RESTORE, WindowId(0))
    });
    let loaded = !with_paths && mode == 2 && !names.is_empty();
    let crashed = start.as_ref().is_some_and(|s| s.closed == Some(false));
    let has_autosaves = !super::autosave::leftovers(cx).is_empty();
    let restorable = !loaded && !names.is_empty();
    let kind = if crashed && (restorable || has_autosaves) {
        Some(OfferKind::Crash)
    } else if has_autosaves {
        Some(OfferKind::Copies)
    } else {
        (!crashed && mode == 1 && restorable).then_some(OfferKind::Ask)
    };
    cx.global_mut::<SessionState>().offer = kind.map(|kind| Offer {
        kind,
        restorable,
        keep_with_documents: with_paths,
    });
    crate::banners::changed(cx);
    if loaded && let Some(start) = start {
        load(start, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_open::BackgroundOpenHandle;
    use crate::background_open::tests::{load_in_background, take_loaded_files, wait_for_files};
    use crate::panels::ShellPanels;
    use crate::tab_media::tab_media_paths;
    use crate::windows::tests::shell_window;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::{BackgroundLoadOptions, RecoveryContent, RecoveryStore};
    use hikari_panel_home::ContinueShows;
    use hikari_shell::{
        I18nEntity, I18nHandle, ProjectsEntity, ProjectsHandle, WorkspaceEntity,
        install_shell_globals,
    };

    fn ids_only(id: &'static str, args: &[String]) -> String {
        format!("{id} {}", args.join(" "))
    }

    #[cfg(unix)]
    #[test]
    fn a_session_is_written_through_a_link_and_leaves_its_neighbours_alone() {
        let folder = user_folder("session-link");
        let (link, target) = (folder.join("ep.json"), folder.join("kept/ep.json"));
        let neighbour = folder.join("ep.tmp");
        std::fs::create_dir(folder.join("kept")).expect("folder");
        std::fs::write(&target, "{}").expect("target");
        std::fs::write(&neighbour, "mine").expect("neighbour");
        std::os::unix::fs::symlink(&target, &link).expect("link");

        assert!(write_session(&link, &SessionJson::default()));

        assert!(link.is_symlink());
        assert_ne!(std::fs::read(&target).expect("target"), b"{}");
        assert_eq!(std::fs::read(&neighbour).expect("neighbour"), b"mine");
        clean_up(&folder);
    }

    #[test]
    fn a_session_with_a_wrong_value_is_refused_like_qt() {
        for (json, line, message) in [
            (
                "{\"version\":1,\n\"tabs\":[",
                2,
                "session-it-is-not-valid-json",
            ),
            (r#"{"tabs":[]}"#, 0, "It has no version number."),
            (r#"{"version":2,"tabs":[]}"#, 0, "It is version 2, newer"),
            (r#"{"version":1}"#, 0, "session-tabs-is-not-a-list"),
            (
                r#"{"version":1,"tabs":[],"windows":[{"x":1.5}]}"#,
                0,
                "session-window-has-the-wrong-type 1 x",
            ),
            (
                r#"{"version":1,"tabs":[{},{"window":-1}]}"#,
                0,
                "session-tab-has-the-wrong-type 2 window",
            ),
        ] {
            let failure = read_session(json.as_bytes(), &ids_only).expect_err(json);
            assert_eq!(failure.line, line, "{json}");
            assert!(failure.message.starts_with(message), "{json}: {failure:?}");
        }
    }

    fn saved_session(file: &Path, cx: &App) -> Option<SessionJson> {
        crate::background_writes::finish();
        read_session_at(file, cx)
    }

    fn clean_up(folder: &Path) {
        crate::background_writes::finish();
        std::fs::remove_dir_all(folder).expect("clean up");
    }

    fn user_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("hikari-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        folder
    }

    #[gpui::test]
    fn a_two_window_session_keeps_a_tab_whose_file_is_gone(cx: &mut TestAppContext) {
        let folder = user_folder("two-window-session");
        let paths = ["one.ass", "two.ass", "unplugged.ass"].map(|name| folder.join(name));
        for path in &paths[..2] {
            std::fs::write(path, "[Script Info]\nTitle: Tab\n").expect("subtitles");
        }
        let windows = json!([{ "x": 1, "maximized": false }, { "x": 2, "maximized": false }]);
        let stored = json!({ "version": 1, "windows": windows, "tabs": [
            { "subtitles": &paths[0], "active": true, "current": true },
            { "subtitles": &paths[1], "window": 1, "current": true },
            { "subtitles": &paths[2], "window": 1 },
        ]});
        let file = folder.join(LAST_SESSION);
        std::fs::write(&file, stored.to_string()).expect("session");

        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            workspace
        });
        for _ in 0..2 {
            crate::windows::tests::shell_window(cx);
        }
        cx.update(|cx| {
            install(Some(&folder), "test", false, cx);
            load_in_background(2, cx);
            load_last_session(cx).expect("load");
        });
        wait_for_files(cx);

        let saved = cx.update(|cx| {
            assert_eq!(workspace.read(cx).open_documents().len(), paths.len());
            saved_session(&file, cx).expect("saved session")
        });
        let tabs: Vec<_> = saved
            .tabs
            .iter()
            .map(|t| (PathBuf::from(&t.subtitles), t.window, t.active))
            .collect();
        let [one, two, unplugged] = paths;
        assert_eq!(
            tabs,
            [
                (one, None, true),
                (two, Some(1), false),
                (unplugged, Some(1), false)
            ]
        );
        clean_up(&folder);
    }

    #[gpui::test]
    fn tabs_keep_their_order_and_their_place_in_the_session_while_their_files_load(
        cx: &mut TestAppContext,
    ) {
        let folder = user_folder("loading-tabs");
        let paths = ["slow.ass", "shown.ass", "closed.ass", "last.ass"].map(|n| folder.join(n));
        let subtitles = "[Script Info]\nTitle: Tab\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n";
        for path in &paths {
            std::fs::write(path, subtitles).expect("subtitles");
        }
        let [slow, shown, closed, last] = paths.each_ref().map(|path| {
            json!({ "subtitles": path, "activeLine": 1, "scroll": 1, "active": path == &paths[1],
                "current": path == &paths[1] })
        });
        let tabs = |tabs: &[&Value]| -> Vec<TabJson> {
            let stored = json!({ "version": 1, "tabs": tabs });
            let session = read_json_session(stored.to_string().as_bytes(), &ids_only);
            session.expect("session").tabs
        };
        let file = folder.join(LAST_SESSION);
        let stored = json!({ "version": 1, "tabs": [&slow, &shown, &closed, &last] });
        std::fs::write(&file, stored.to_string()).expect("session");
        let saved = |cx: &mut App| {
            save_last_session(false, cx);
            saved_session(&file, cx).expect("saved session").tabs
        };

        let (reached, slow_reached) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = std::sync::Mutex::new(released);
        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(Some(&folder), "test", false, cx);
            load_in_background(1, cx);
            let service = cx.global::<BackgroundOpenHandle>().0.clone();
            service.update(cx, |service, _| {
                service.set_load_options(BackgroundLoadOptions {
                    import_hook: Some(Arc::new(move |_, _, path| {
                        if path.ends_with("slow.ass") {
                            let _ = reached.send(());
                            let _ = released.lock().map(|released| released.recv());
                        }
                        None
                    })),
                    ..BackgroundLoadOptions::default()
                });
            });
            load_last_session(cx).expect("load");
            workspace
        });
        cx.run_until_parked();
        slow_reached
            .recv_timeout(Duration::from_secs(30))
            .expect("the slow file begins to load after the shown tab's");
        take_loaded_files(cx);

        cx.update(|cx| {
            let ws = workspace.read(cx);
            let open = ws.open_documents().to_vec();
            let is_loading: Vec<_> = open.iter().map(|&id| ws.is_loading(id)).collect();
            assert_eq!(is_loading, [true, false, true, true]);
            assert_eq!(ws.active_document(), Some(open[1]));
            assert_eq!(saved(cx), tabs(&[&slow, &shown, &closed, &last]));
            workspace.update(cx, |ws, cx| {
                assert!(
                    ws.prepare_save(open[0], Some(folder.join("copy.ass")), None, cx)
                        .is_err()
                );
                ws.close(open[2], cx);
            });
        });
        release.send(()).expect("loads");
        wait_for_files(cx);

        cx.update(|cx| {
            let ws = workspace.read(cx);
            let open = ws.open_documents().to_vec();
            let files: Vec<_> = open.iter().filter_map(|&id| ws.destination(id)).collect();
            assert_eq!(files, [&paths[0], &paths[1], &paths[3]]);
            assert_eq!(ws.active_document(), Some(open[1]));
            assert_eq!(saved(cx), tabs(&[&slow, &shown, &last]));
        });
        clean_up(&folder);
    }

    #[gpui::test]
    fn each_tab_comes_back_in_its_own_window(cx: &mut TestAppContext) {
        let folder = user_folder("tabs-in-windows");
        let paths = ["a.ass", "b.ass", "c.ass", "d.ass"].map(|name| folder.join(name));
        for path in &paths {
            std::fs::write(path, "[Script Info]\nTitle: Tab\n").expect("subtitles");
        }
        let project = folder.join("project");
        std::fs::create_dir(&project).expect("project");
        let project = std::fs::canonicalize(project).expect("project");
        let project = project.to_string_lossy().replacen(r"\\?\", "", 1);
        let gone = folder.join("gone");
        let windows = json!([{ "x": 1, "project": gone }, { "x": 2, "project": project }]);
        let stored = json!({ "version": 1, "windows": windows, "tabs": [
            { "subtitles": &paths[0], "current": true },
            { "subtitles": &paths[1] },
            { "subtitles": &paths[2], "window": 1, "active": true, "current": true },
            { "subtitles": &paths[3], "window": 1 },
        ]});
        let file = folder.join(LAST_SESSION);
        std::fs::write(&file, stored.to_string()).expect("session");
        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            workspace
        });
        for _ in 0..2 {
            crate::windows::tests::shell_window(cx);
        }
        cx.update(|cx| {
            let projects = cx.new(|_| ProjectsEntity::new());
            cx.set_global(ProjectsHandle(projects));
            crate::projects::install(None, cx);
            install(Some(&folder), "test", false, cx);
            load_in_background(2, cx);
            load_last_session(cx).expect("load");
        });
        wait_for_files(cx);

        cx.update(|cx| {
            let ws = workspace.read(cx);
            let [first, second] = windows::shells(cx)[..] else {
                panic!("two windows")
            };
            let names = |shell| -> Vec<_> {
                ws.documents_in(shell)
                    .filter_map(|id| ws.destination(id).map(Path::to_path_buf))
                    .collect()
            };
            assert_eq!(names(first), paths[..2]);
            assert_eq!(names(second), paths[2..]);
            let shown = |shell| ws.active_in(shell).and_then(|id| ws.destination(id));
            assert_eq!(shown(first), Some(paths[0].as_path()));
            assert_eq!(shown(second), Some(paths[2].as_path()));
            assert_eq!(ws.active_window(), second);

            let [_, b] = ws.documents_in(first).collect::<Vec<_>>()[..] else {
                panic!("two tabs")
            };
            workspace.update(cx, |ws, cx| ws.move_document(b, second, cx));
            save_last_session(false, cx);
            let saved = saved_session(&file, cx).expect("saved session");
            let projects: Vec<_> = saved.windows.iter().map(|w| w.get("project")).collect();
            assert_eq!(projects, [None, Some(&json!(project))]);
            let tabs: Vec<_> = saved
                .tabs
                .iter()
                .map(|t| (Path::new(&t.subtitles), t.window, t.active, t.current))
                .collect();
            let [a, b, c, d] = paths.each_ref().map(PathBuf::as_path);
            assert_eq!(
                tabs,
                [
                    (a, None, false, true),
                    (c, Some(1), false, false),
                    (d, Some(1), false, false),
                    (b, Some(1), true, true),
                ]
            );
        });
        cx.update(|cx| {
            let [first, second] = windows::shells(cx)[..] else {
                panic!("two windows")
            };
            workspace.update(cx, |ws, cx| {
                for id in ws.documents_in(first).collect::<Vec<_>>() {
                    ws.move_document(id, second, cx);
                }
            });
            windows::remove(first, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            save_last_session(false, cx);
            let saved = saved_session(&file, cx).expect("saved session");
            assert_eq!(saved.windows.len(), 1, "a window that closed stays closed");
            assert_eq!(saved.tabs.len(), paths.len());
            assert!(saved.tabs.iter().all(|tab| tab.window.is_none()));
        });
        for shell in cx.update(|cx| windows::shells(cx)) {
            cx.update(|cx| windows::remove(shell, cx));
            cx.run_until_parked();
        }
        cx.update(|cx| {
            save_last_session(true, cx);
            save_last_session(false, cx);
        });
        let closed = cx.update(|cx| saved_session(&file, cx)).expect("saved");
        assert_eq!(closed.windows[0]["project"], json!(project));
        assert_eq!(closed.closed, Some(true), "nothing is saved after it");
        clean_up(&folder);
    }

    #[gpui::test]
    fn each_tab_keeps_its_own_media_and_layout_and_a_missing_file_keeps_its_place(
        cx: &mut TestAppContext,
    ) {
        let folder = user_folder("tab-media-session");
        let file = |name: &str| folder.join(name).to_string_lossy().into_owned();
        let subtitles = "[Script Info]\nTitle: Tab\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n";
        for name in ["one.ass", "two.ass"] {
            std::fs::write(folder.join(name), subtitles).expect("subtitles");
        }
        for name in ["one.mkv", "one.flac", "one.key", "two.txt"] {
            std::fs::write(folder.join(name), "").expect("media");
        }
        let stored = json!({ "version": 1, "tabs": [
            { "subtitles": file("one.ass"), "active": true, "current": true, "activeLine": 1,
              "video": file("one.mkv"), "position": 1500, "audio": file("one.flac"),
              "keyframes": file("one.key"), "scroll": 1,
              "layout": { "schema": 1, "preset": "Timing" } },
            { "subtitles": file("two.ass"), "video": file("gone.mkv"), "position": 4200,
              "timecodes": file("two.txt") },
            { "subtitles": "" },
        ]});
        let session = folder.join(LAST_SESSION);
        std::fs::write(&session, stored.to_string()).expect("session");

        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(Some(&folder), "test", false, cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(ShellPanels::new(i18n, None));
            load_in_background(2, cx);
            load_last_session(cx).expect("load");
            workspace
        });
        wait_for_files(cx);

        cx.update(|cx| {
            let [one, two, _untitled] = workspace.read(cx).open_documents()[..] else {
                panic!("three tabs")
            };
            assert_eq!(tab_media(one, cx).expect("media").position_ms, 1500);
            let paths = tab_media_paths(one, cx);
            assert_eq!(
                [paths.video, paths.audio, paths.keyframes],
                ["one.mkv", "one.flac", "one.key"].map(file)
            );
            let paths = tab_media_paths(two, cx);
            assert_eq!(
                [paths.video, paths.timecodes],
                [String::new(), file("two.txt")]
            );
            let missing = &cx.global::<SessionState>().unresolved;
            assert_eq!(missing.len(), 1);
            assert_eq!((missing[0].document, missing[0].kind), (two, "video"));

            save_last_session(false, cx);
            let expected = read_json_session(stored.to_string().as_bytes(), &ids_only);
            let saved = saved_session(&session, cx).expect("saved session");
            assert_eq!(saved.tabs, expected.expect("stored session").tabs);

            let layouts = [one, two].map(|tab| tab_layout(tab, cx));
            let timing = json!({ "schema": 1, "preset": "Timing" });
            assert_eq!(
                layouts,
                [Some(timing), None],
                "each tab gets its layout back"
            );
            let karaoke = json!({ "schema": 1, "preset": "Karaoke" });
            set_tab_layout(one, &karaoke, None, cx);
            save_last_session(false, cx);
            let saved = saved_session(&session, cx).expect("saved session");
            assert_eq!(saved.tabs[0].layout, Some(karaoke));

            std::fs::write(folder.join("gone.mkv"), "").expect("the video comes back");
            assert!(retry_restore(0, cx));
            let media = tab_media(two, cx).expect("media");
            assert_eq!(
                (media.video.clone(), media.position_ms),
                (file("gone.mkv"), 4200)
            );
        });
        clean_up(&folder);
    }

    #[test]
    fn only_paths_to_another_computer_are_asked_about() {
        for (path, target) in [
            (r"\\server\share\a.ass", Some("server")),
            ("//server/share/a.ass", Some("server")),
            (r"\\?\UNC\server\share\a.ass", Some("server")),
            (r"\\.\pipe\a", Some(r"\\.\pipe\a")),
            (r"\\?\C:\a.ass", None),
            (r"C:\a.ass", None),
            ("/home/a.ass", None),
        ] {
            assert_eq!(network_target(path), target, "{path}");
        }
        let tab = |video: &str, audio: &str| TabJson {
            video: video.into(),
            audio: Some(audio.into()),
            ..TabJson::default()
        };
        let session = SessionJson {
            windows: vec![json!({ "project": r"\\attacker\share" }), json!({})],
            tabs: vec![tab(r"\\NAS\a.mkv", ""), tab("/a.mkv", r"\\nas\a.flac")],
            ..SessionJson::default()
        };
        assert_eq!(network_hosts(&session), ["NAS", "attacker"]);
    }

    #[gpui::test]
    fn a_session_name_the_chooser_did_not_ask_about_is_asked_before_replacing(
        cx: &mut TestAppContext,
    ) {
        let folder = user_folder("session-target");
        let named = |name: &str| folder.join(name);
        std::fs::write(named("kept.hksession"), "").expect("session");
        for (chosen, target) in [
            (
                "kept.KLS",
                SessionTarget::AskReplace(named("kept.hksession")),
            ),
            ("new.kls", SessionTarget::Write(named("new.hksession"))),
            (
                "kept.hksession",
                SessionTarget::Write(named("kept.hksession")),
            ),
        ] {
            let settled = cx.update(|cx| session_target(&named(chosen), cx));
            assert_eq!(settled, target, "{chosen}");
        }
        clean_up(&folder);
    }

    #[gpui::test]
    fn a_window_opened_before_the_session_is_restored_stays_out_of_it(cx: &mut TestAppContext) {
        let folder = user_folder("unanswered-session");
        let file = folder.join(LAST_SESSION);
        let stored = r#"{"version":1,"windows":[{}],"tabs":[{"subtitles":"/s/kept.ass"}]}"#;
        std::fs::write(&file, stored).expect("session");
        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(Some(&folder), "test", false, cx);
            workspace
        });
        let read = || {
            crate::background_writes::finish();
            std::fs::read_to_string(&file).expect("session")
        };
        for _ in 0..2 {
            crate::windows::tests::shell_window(cx);
        }
        cx.update(|cx| {
            let second = windows::shells(cx)[1];
            workspace.update(cx, |ws, cx| {
                ws.activate_window(second, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert_eq!(read(), stored);

        cx.update(|cx| workspace.update(cx, |ws, cx| ws.create_new(cx)));
        cx.run_until_parked();
        assert!(
            !read().contains("kept.ass"),
            "a new tab starts a new session"
        );
        clean_up(&folder);
    }

    #[gpui::test]
    fn home_tells_an_old_autosave_from_a_crash_as_soon_as_the_app_started(cx: &mut TestAppContext) {
        let folder = user_folder("old-autosave");
        let content = RecoveryContent {
            extension: "ass".into(),
            title: "episode".into(),
            original_path: String::new(),
            written_ms: u64::MAX,
            bytes: b"[Script Info]\n".to_vec(),
            draft_row: None,
            draft: None,
            frame_rate: None,
            files: Vec::new(),
        };
        RecoveryStore::new(folder.join("recovery"), "earlier".into(), 3)
            .write("earlier-1", &content)
            .expect("autosave");
        cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            install_shell_globals(cx);
        });
        let window = shell_window(cx);
        cx.update(crate::banners::install);
        let on_home = |cx: &mut TestAppContext| {
            let card = window.update(cx, |_, window, cx| {
                crate::banners::refresh_startup_offer(window, cx);
                crate::banners::home_continue(window, cx)
            });
            card.expect("open").map(|card| card.shows)
        };
        assert_eq!(on_home(cx), None);
        for (closed, shows) in [(true, ContinueShows::Copies), (false, ContinueShows::Crash)] {
            let session = json!({ "version": 1, "closed": closed, "tabs": [] });
            std::fs::write(folder.join(LAST_SESSION), session.to_string()).expect("session");
            cx.update(|cx| {
                install(Some(&folder), "test", false, cx);
                super::super::autosave::install(Some(&folder), cx);
                started(cx);
            });
            assert_eq!(on_home(cx), Some(shows));
        }
        clean_up(&folder);
    }

    #[gpui::test]
    fn an_unreadable_last_session_is_never_written_over(cx: &mut TestAppContext) {
        let folder = user_folder("unreadable-session");
        let file = folder.join(LAST_SESSION);
        let newer = r#"{"version":99,"tabs":[{"subtitles":"/s/kept.ass"}]}"#;
        std::fs::write(&file, newer).expect("newer session");
        cx.update(|cx| {
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(Some(&folder), "test", false, cx);
            save_last_session(false, cx);
            assert!(saved_session(&file, cx).is_some());

            cx.global_mut::<SessionState>().writable = false;
            std::fs::write(&file, newer).expect("newer session");
            save_last_session(false, cx);
        });
        let kept = std::fs::read_to_string(folder.join("last-session.json.broken"));
        assert_eq!(kept.expect("kept aside"), newer);
        assert_eq!(std::fs::read_to_string(&file).expect("untouched"), newer);
        clean_up(&folder);
    }

    #[test]
    fn window_records_keep_their_keys_and_merge_like_keep_stored_documents() {
        let restored = json!({ "x": 1, "y": 2, "width": 3, "height": 4, "project": "/p", "sideBars": {"left": 1} });
        let normal = WindowPlace {
            geometry: Some(ScreenRect::new(301, 172, 1100, 700)),
            maximized: false,
        };
        let maximized_unplaced = WindowPlace {
            geometry: None,
            maximized: true,
        };
        assert_eq!(
            with_place(&restored, &normal),
            json!({ "x": 301, "y": 172, "width": 1100, "height": 700, "maximized": false,
                    "project": "/p", "sideBars": {"left": 1} })
        );
        assert_eq!(
            with_place(&restored, &maximized_unplaced),
            json!({ "maximized": true, "project": "/p", "sideBars": {"left": 1} })
        );
        assert_eq!(place_of(&with_place(&Value::Null, &normal)), normal);

        let current = [
            with_place(&Value::Null, &normal),
            json!({ "maximized": true }),
        ];
        let kept = keep_stored_windows(&current, vec![restored.clone()]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0]["project"], "/p");
        assert_eq!(kept[0]["x"], 301);
        assert_eq!(kept[1], json!({ "maximized": true }));
        assert_eq!(keep_stored_windows(&[], Vec::new()), [json!({})]);

        assert!(without_empty_window(vec![json!({ "maximized": false })]).is_empty());
        assert_eq!(
            without_empty_window(vec![json!({ "maximized": true })]).len(),
            1
        );
        assert_eq!(without_empty_window(vec![json!({}), json!({})]).len(), 2);
    }

    #[test]
    fn one_open_window_keeps_the_stored_window_of_every_tab() {
        let tab = |subtitles: &str, window, current| TabJson {
            subtitles: subtitles.into(),
            window,
            current,
            ..TabJson::default()
        };
        let restored = [
            json!({ "x": 1 }),
            json!({ "x": 2, "project": "/p" }),
            json!({ "x": 3 }),
        ];
        let mut session = SessionJson {
            windows: vec![json!({ "x": 9 })],
            tabs: vec![
                tab("/s/a.ass", None, true),
                TabJson {
                    active: true,
                    ..tab("/s/new.ass", None, false)
                },
                tab("/s/b.ass", Some(1), true),
            ],
            ..SessionJson::default()
        };
        keep_arrangement(&mut session, &restored);
        assert_eq!(
            session.windows,
            [json!({ "x": 9 }), restored[1].clone()],
            "a window none of the open tabs belongs to is dropped"
        );
        let kept: Vec<_> = session.tabs.iter().map(|t| (t.window, t.current)).collect();
        assert_eq!(kept, [(None, false), (None, true), (Some(1), true)]);
    }

    #[test]
    fn qt_session_json_and_legacy_sessions_read_back() {
        let qt = br#"{
    "version": 1,
    "program": "[HikariSub v0.1.0-beta.6]",
    "closed": true,
    "windows": [{ "x": 10, "y": 20, "width": 1280, "height": 800, "maximized": false }],
    "tabs": [
        { "subtitles": "/s/one.ass", "video": "/v/one.mkv", "position": 1200, "activeLine": 3, "scroll": 1 },
        { "active": true, "subtitles": "/s/two.ass", "video": "", "position": 0, "activeLine": 0, "scroll": 0,
          "layout": { "preset": "typesetting" } }
    ]
}"#;
        let session = read_session(qt, &ids_only).expect("qt json");
        assert_eq!(session.names(), ["one.ass", "two.ass"]);
        assert_eq!(session.tabs[0].active_line, 3);
        assert!(session.tabs[1].active);

        let written = serde_json::to_value(&session).expect("write");
        assert_eq!(written["windows"][0]["width"], 1280);
        assert_eq!(written["tabs"][0]["activeLine"], 3);
        assert_eq!(written["tabs"][1]["layout"]["preset"], "typesetting");
        assert!(written["tabs"][0].get("active").is_none());
        assert_eq!(
            read_session(&serde_json::to_vec(&session).expect("bytes"), &ids_only),
            Ok(session)
        );

        let legacy = hikari_workspace::write_legacy_session(
            "HikariSub v0.1.0-beta.7",
            false,
            &[hikari_workspace::SessionTab {
                subtitles: "C:/subs/a.ass".into(),
                ..Default::default()
            }],
        );
        let session = read_session(legacy.as_bytes(), &ids_only).expect("legacy");
        assert_eq!(session.closed, Some(false));
        assert_eq!(session.names(), ["a.ass"]);
        assert!(session.tabs[0].active);
    }
}
