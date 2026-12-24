use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, BorrowAppContext as _, Bounds, Context, Entity,
    FocusHandle, Focusable as _, FontWeight, Global, IntoElement, ParentElement, Pixels, Render,
    ScrollHandle, SharedString, Styled, Subscription, Window, canvas, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::document_files::select_saved_active_line;
use hikari_document::{
    AutosaveRequest, AutosaveResult, AutosaveStatus, DocumentId, RecoveryContent, RecoveryEntry,
    RecoveryStore, SaveError, SubtitleDocument, start_background_autosave,
};
use hikari_settings::{MemoryStorage, Settings, WindowId, ids};
use hikari_settings_import::SettingsImportStore;
use hikari_shell::controls::{
    Button, ButtonKind, ComboBox, DatePicker, DatePickerEvent, DateShortcut, FooterRole, Popover,
    ScrollBar, TextField, ToolButton, local_today,
};
use hikari_shell::{
    CalendarDate, CommandError, CommandRegistry, DialogContent, DialogWindowSpec, I18nHandle,
    LocaleChanged, LogNoticeRequest, LogSeverity, SettingsChanged, SettingsHandle, ToastHandle,
    ToastLevel, WorkspaceChanged, WorkspaceHandle, commit_pending_edits, dialog_text_size,
    post_notice, show_status_message,
};
use hikari_subtitle::{FrameRate, LineFields as _, Provenance};
use hikari_task_pool::TaskPool;
use hikari_theme::UiFont;
use hikari_workspace::list_legacy_autosaves;
use serde_json::{Value, json};

use super::dialog_window::{
    accept, body_text, close, default_button, field_box, footer, hosted_view, open_hosted, palette,
    scroll_list, tr, tr_args, tr_count,
};
use crate::background_save::{Awaited, are_over, drain_to_quit, is_given_up};
use crate::panels::tab_layouts::layout_for_file;

use super::local_time::{local, short_date, short_time};

const DIALOG: &str = "autosaves";
const PRUNE_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const TICK: Duration = Duration::from_secs(1);
const STATUS_TIME: Duration = Duration::from_secs(5);
/// How long a close or an exit waits for autosaves; their folder may be on a drive that doesn't answer.
const PATIENCE: Duration = Duration::from_secs(5);
const LOOK_AGAIN: Duration = Duration::from_millis(50);
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Qt's `m_recovery` / `m_earlierSaves` pair plus the per-document autosave timers.
struct Autosave {
    root: PathBuf,
    dir: PathBuf,
    store: Arc<RecoveryStore>,
    saves: Arc<RecoveryStore>,
    session: String,
    lock: Option<(File, PathBuf)>,
    due: HashMap<DocumentId, Instant>,
    written: HashMap<DocumentId, Latest>,
    changing: HashMap<DocumentId, Change>,
    pool: Arc<TaskPool>,
    kept_at_quit: KeptAtQuit,
}

impl Global for Autosave {}

enum KeptAtQuit {
    AllUnsaved,
    Only(HashSet<DocumentId>),
}

/// The version of a document that was autosaved last, or is being.
#[derive(Clone, Copy)]
struct Latest {
    version: u64,
    failed: bool,
}

enum Change {
    Write(Receiver<AutosaveResult>),
    Discard(Receiver<()>),
}

impl Change {
    /// Whether it failed, or `None` when it isn't over after `patience`.
    fn has_failed(&self, patience: Duration) -> Option<bool> {
        match self {
            Self::Write(write) => match write.recv_timeout(patience) {
                Ok(result) => Some(matches!(result.status, AutosaveStatus::Failed(_))),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(true),
            },
            Self::Discard(discard) => match discard.recv_timeout(patience) {
                Err(RecvTimeoutError::Timeout) => None,
                _ => Some(false),
            },
        }
    }

    fn wait(self) {
        match self {
            Self::Write(write) => drop(write.recv()),
            Self::Discard(discard) => drop(discard.recv()),
        }
    }
}

impl Autosave {
    /// Qt's `finishWrites`.
    fn finish_changes(&mut self) {
        let deadline = Instant::now() + PATIENCE;
        let changing: Vec<DocumentId> = self.changing.keys().copied().collect();
        for id in changing {
            self.settle(id, deadline.saturating_duration_since(Instant::now()));
        }
    }

    /// Takes note of how the change under way ended; false when it isn't over after `patience`.
    fn settle(&mut self, id: DocumentId, patience: Duration) -> bool {
        let Some(change) = self.changing.get(&id) else {
            return true;
        };
        let Some(failed) = change.has_failed(patience) else {
            return false;
        };
        self.changing.remove(&id);
        if failed && let Some(latest) = self.written.get_mut(&id) {
            latest.failed = true;
        }
        true
    }

    /// The version of `id` that is kept, or about to be.
    fn kept_version(&self, id: DocumentId) -> Option<u64> {
        let latest = self.written.get(&id).filter(|latest| !latest.failed);
        latest.map(|latest| latest.version)
    }
}

fn setting(id: &str, cx: &App) -> i64 {
    cx.try_global::<SettingsHandle>()
        .map_or(0, |s| s.0.read(cx).integer(id, WindowId(0)))
}

fn new_session_id() -> String {
    let mut a = RandomState::new().build_hasher();
    a.write_u32(std::process::id());
    let mut b = RandomState::new().build_hasher();
    b.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    let (a, b) = (a.finish(), b.finish());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0x0fff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// `QLockFile` layout (pid, application, host), held with an OS lock for the whole run.
fn lock_session(dir: &Path, session: &str) -> Option<(File, PathBuf)> {
    let sessions = dir.join("sessions");
    std::fs::create_dir_all(&sessions).ok()?;
    let path = sessions.join(format!("{session}.lock"));
    let mut file = File::create(&path).ok()?;
    file.try_lock().ok()?;
    let _ = writeln!(file, "{}\nHikariSub\n", std::process::id());
    Some((file, path))
}

/// Qt's `sessionEnded`: a session whose lock nobody holds any more.
fn session_ended(dir: &Path, session: &str) -> bool {
    let path = dir.join("sessions").join(format!("{session}.lock"));
    let Ok(file) = File::open(&path) else {
        return !path.exists();
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            true
        }
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(_)) => true,
    }
}

fn stores(dir: &Path, session: &str, cx: &App) -> (Arc<RecoveryStore>, Arc<RecoveryStore>) {
    let max_files = setting(ids::AUTOSAVE_MAX_FILES, cx).clamp(2, 1_000_000) as usize;
    let copies = setting(ids::AUTOSAVE_SAVED_COPIES, cx).clamp(0, 100) as usize;
    let store = RecoveryStore::new(dir.to_path_buf(), session.to_owned(), max_files);
    (Arc::new(store), Arc::new(earlier_saves(dir, copies)))
}

fn earlier_saves(dir: &Path, copies: usize) -> RecoveryStore {
    RecoveryStore::new(dir.join("saves"), "saves".into(), copies)
}

fn follow_limits(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
        let limits = [ids::AUTOSAVE_MAX_FILES, ids::AUTOSAVE_SAVED_COPIES];
        if !event.full_reload && !limits.iter().any(|id| event.changed_ids.contains(id)) {
            return;
        }
        let state = cx.global::<Autosave>();
        let (store, saves) = stores(&state.dir, &state.session, cx);
        let state = cx.global_mut::<Autosave>();
        state.store = store;
        state.saves = saves;
    })
    .detach();
}

pub(crate) fn install(user_folder: Option<&Path>, cx: &mut App) {
    let Some(root) = user_folder else {
        return;
    };
    let dir = root.join("recovery");
    let session = new_session_id();
    let lock = lock_session(&dir, &session);
    let (store, saves) = stores(&dir, &session, cx);
    store.prune(SystemTime::now(), PRUNE_AGE);
    cx.set_global(Autosave {
        root: root.to_path_buf(),
        dir,
        store,
        saves,
        session,
        lock,
        due: HashMap::new(),
        written: HashMap::new(),
        changing: HashMap::new(),
        pool: Arc::new(TaskPool::new(1)),
        kept_at_quit: KeptAtQuit::AllUnsaved,
    });
    register(cx);
    follow_limits(cx);
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&workspace, |_, event: &WorkspaceChanged, cx| {
            if let WorkspaceChanged::Closed(document) = event
                && !is_given_up(*document, cx)
            {
                discard(*document, cx);
            }
        })
        .detach();
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            cx.update(tick);
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        quit(cx);
        async {}
    })
    .detach();
}

fn key(session: &str, id: DocumentId) -> String {
    format!("{session}-{}", id.0)
}

/// Qt's `scheduleAutosave`: a dirty document is written once `autosave.intervalSeconds` after
/// its first unsaved change, then again after the next change.
fn tick(cx: &mut App) {
    if !cx.has_global::<Autosave>() {
        return;
    }
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let interval =
        Duration::from_secs(setting(ids::AUTOSAVE_INTERVAL_SECONDS, cx).clamp(5, 3600) as u64);
    let now = Instant::now();
    let open: Vec<DocumentId> = ws.read(cx).open_documents().to_vec();
    let mut ready = Vec::new();
    {
        let state = cx.global_mut::<Autosave>();
        for &id in &open {
            state.settle(id, Duration::ZERO);
        }
        let state = cx.global::<Autosave>();
        let mut due = state.due.clone();
        due.retain(|id, _| open.contains(id));
        let workspace = ws.read(cx);
        for &id in &open {
            let Some(session) = workspace.session(id, cx) else {
                continue;
            };
            let changed = state.kept_version(id) != Some(session.version());
            if !session.is_dirty() || session.is_read_only() || !changed {
                due.remove(&id);
                continue;
            }
            let at = *due.entry(id).or_insert(now + interval);
            if now >= at {
                due.remove(&id);
                ready.push(id);
            }
        }
        cx.global_mut::<Autosave>().due = due;
    }
    for id in ready {
        write_autosave(id, cx);
    }
}

/// Autosaves `id` now and gives the version that was kept, or `None` when it couldn't be in time.
pub(super) async fn keep(id: DocumentId, cx: &mut AsyncApp) -> Option<u64> {
    let mut tried = false;
    let mut waited = Duration::ZERO;
    while waited < PATIENCE {
        if let Some(kept) = cx.update(|cx| try_to_keep(id, &mut tried, cx)) {
            return kept;
        }
        cx.background_executor().timer(LOOK_AGAIN).await;
        waited += LOOK_AGAIN;
    }
    None
}

/// `None` while an autosave is under way.
fn try_to_keep(id: DocumentId, tried: &mut bool, cx: &mut App) -> Option<Option<u64>> {
    if !cx.has_global::<Autosave>() {
        return Some(None);
    }
    if !cx.global_mut::<Autosave>().settle(id, Duration::ZERO) {
        return None;
    }
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let version = workspace.and_then(|ws| Some(ws.session(id, cx)?.version()));
    let state = cx.global::<Autosave>();
    if version.is_some() && state.kept_version(id) == version {
        return Some(version);
    }
    if *tried && state.written.get(&id).is_none_or(|latest| latest.failed) {
        return Some(None);
    }
    *tried = true;
    write_autosave(id, cx);
    let started = cx.global::<Autosave>().changing.contains_key(&id);
    (!started).then_some(None)
}

/// Says that `id` stays open because its text couldn't be kept.
pub(super) fn tell_not_kept(id: DocumentId, cx: &mut App) {
    let file = [("file", super::saving::tab_title(id, cx))];
    let text = tr_args(cx, "documents-not-closed-because-not-autosaved", &file);
    let title = tr(cx, "documents-save-b54d7141");
    let mut notice = LogNoticeRequest::new(LogSeverity::Error, title, text);
    notice.window = crate::document_commands::window_of(id, cx);
    post_notice(cx, notice);
}

#[cfg(test)]
pub(crate) fn wait_for_autosaves(cx: &mut App) {
    cx.global_mut::<Autosave>().finish_changes();
}

fn write_autosave(id: DocumentId, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = super::saving::tab_title(id, cx);
    if !cx.global_mut::<Autosave>().settle(id, Duration::ZERO) {
        return;
    }
    let state = cx.global::<Autosave>();
    if !state.store.enabled() {
        return;
    }
    let workspace = ws.read(cx);
    let Some(session) = workspace.session(id, cx) else {
        return;
    };
    let original = workspace
        .destination(id)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(mut request) = AutosaveRequest::capture(
        session,
        key(&state.session, id),
        title,
        original,
        workspace.save_options(),
        state.kept_version(id),
    ) else {
        return;
    };
    let destination = workspace.destination(id).unwrap_or(Path::new(""));
    request.project_garbage = workspace.project_garbage_to_save(id, destination, cx);
    request.layout = layout_for_file(id, cx);
    let version = request.version;
    let state = cx.global::<Autosave>();
    let write = start_background_autosave(&state.pool, Arc::clone(&state.store), request, None);
    let state = cx.global_mut::<Autosave>();
    state.changing.insert(id, Change::Write(write));
    let failed = false;
    state.written.insert(id, Latest { version, failed });
    show_status_message(tr(cx, "session-autosave"), STATUS_TIME, cx);
}

pub(crate) fn keeps_earlier_saves(cx: &App) -> bool {
    cx.try_global::<Autosave>()
        .is_some_and(|state| state.saves.enabled())
}

fn earlier_save_key(destination: &str) -> String {
    let digest = sha1_smol::Sha1::from(destination.as_bytes())
        .digest()
        .to_string();
    digest[..16].to_owned()
}

/// Where a file goes that is replaced without the user having asked for it: one copy at least, whatever
/// `autosave.savedCopies` says.
pub(super) fn replaced_files(cx: &App) -> Option<RecoveryStore> {
    let state = cx.try_global::<Autosave>()?;
    let copies = setting(ids::AUTOSAVE_SAVED_COPIES, cx).clamp(1, 100) as usize;
    Some(earlier_saves(&state.dir, copies))
}

pub(super) fn keep_replaced_file(
    store: &RecoveryStore,
    file: &Path,
    bytes: Vec<u8>,
) -> Result<u64, SaveError> {
    let original = file.to_string_lossy().into_owned();
    let content = RecoveryContent {
        extension: file
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
        title: file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        original_path: original.clone(),
        written_ms: now_ms() as u64,
        bytes,
        draft_row: None,
        draft: None,
        frame_rate: None,
        files: Vec::new(),
    };
    store.write(&earlier_save_key(&original), &content)
}

/// Qt's save completion: keep the replaced file as an earlier save, and drop the
/// document's autosaves once it is clean.
pub(crate) fn document_saved(
    id: DocumentId,
    destination: &Path,
    previous: Option<Vec<u8>>,
    cx: &mut App,
) {
    let Some(state) = cx.try_global::<Autosave>() else {
        return;
    };
    if let Some(bytes) = previous {
        let saves = Arc::clone(&state.saves);
        let destination = destination.to_path_buf();
        state.pool.submit(move || {
            let _ = keep_replaced_file(&saves, &destination, bytes);
        });
    }
    let clean = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).session(id, cx).map(|s| !s.is_dirty()))
        .unwrap_or(false);
    if clean {
        discard(id, cx);
    }
}

pub(super) fn discard(id: DocumentId, cx: &mut App) {
    if !cx.has_global::<Autosave>() {
        return;
    }
    let state = cx.global_mut::<Autosave>();
    state.due.remove(&id);
    if state.written.remove(&id).is_none() {
        return;
    }
    let earlier = state.changing.remove(&id);
    let (store, key) = (Arc::clone(&state.store), key(&state.session, id));
    let (done, discarded) = channel();
    state.pool.submit(move || {
        if let Some(earlier) = earlier {
            earlier.wait();
        }
        store.discard(&key);
        let _ = done.send(());
    });
    state.changing.insert(id, Change::Discard(discarded));
}

fn is_unsaved(id: DocumentId, cx: &App) -> bool {
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    workspace
        .and_then(|ws| ws.session(id, cx))
        .is_some_and(|session| session.is_dirty())
}

fn open_documents(cx: &App) -> Vec<DocumentId> {
    cx.try_global::<WorkspaceHandle>()
        .map(|ws| ws.0.read(cx).open_documents().to_vec())
        .unwrap_or_default()
}

/// Must be the first quit handler: at a log-out the system ends the app before slower ones are done.
pub(super) fn keep_unsaved_first(cx: &App) {
    cx.on_app_quit(|cx| {
        keep_unsaved(cx);
        async {}
    })
    .detach();
}

fn keep_unsaved(cx: &mut App) {
    if !cx.has_global::<Autosave>() {
        return;
    }
    let was_asked = crate::windows::is_quitting(cx);
    if !was_asked {
        commit_pending_edits(cx);
    }
    let mut unsaved = open_documents(cx);
    unsaved.retain(|&id| {
        let is_saving = !are_over(&Awaited::Of(vec![id]), cx);
        is_unsaved(id, cx) && (!was_asked || is_saving)
    });
    if unsaved.is_empty() {
        cx.global_mut::<Autosave>().kept_at_quit = KeptAtQuit::Only(HashSet::new());
        return;
    }
    cx.global_mut::<Autosave>().finish_changes();
    for &id in &unsaved {
        write_autosave(id, cx);
    }
    let state = cx.global_mut::<Autosave>();
    state.finish_changes();
    state.kept_at_quit = KeptAtQuit::Only(unsaved.into_iter().collect());
}

fn quit(cx: &mut App) {
    let not_saved = drain_to_quit(cx);
    if !cx.has_global::<Autosave>() {
        return;
    }
    for id in open_documents(cx) {
        let is_chosen = match &cx.global::<Autosave>().kept_at_quit {
            KeptAtQuit::AllUnsaved => true,
            KeptAtQuit::Only(documents) => documents.contains(&id),
        };
        let is_kept =
            is_given_up(id, cx) || not_saved.contains(&id) || (is_chosen && is_unsaved(id, cx));
        if !is_kept {
            discard(id, cx);
        }
    }
    let state = cx.global_mut::<Autosave>();
    let (pool, lock) = (Arc::clone(&state.pool), state.lock.take());
    crate::background_writes::write(move || {
        pool.wait_idle();
        if let Some((file, path)) = lock {
            let _ = file.unlock();
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    });
}

/// Qt's `recoveryBundles`: autosaves left by sessions that have ended.
pub(crate) fn leftovers(cx: &App) -> Vec<RecoveryEntry> {
    let Some(state) = cx.try_global::<Autosave>() else {
        return Vec::new();
    };
    let dir = state.dir.clone();
    state.store.leftovers(|s| session_ended(&dir, s))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Qt's `openRecovered`: the copy opens as a new unsaved tab named `title`, its uncommitted
/// edit restored.
fn open_recovered(kind: Kind, content: &RecoveryContent, title: String, cx: &mut App) -> bool {
    let Some(loaded) = super::hss::load_recovered(content) else {
        return false;
    };
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let mut document = SubtitleDocument::new(loaded.document);
    if let Some((numerator, denominator)) = content.frame_rate
        && let Ok(rate) = FrameRate::make(numerator, denominator, Provenance::Exact)
    {
        document.set_frame_rate(Some(rate));
    }
    let draft = content.draft_row.and_then(|row| {
        let line = document.lines().nth(row)?.id();
        Some((line, content.draft.clone()?))
    });
    let id = ws.update(cx, |ws, cx| {
        let id = ws.create_unsaved(document, cx);
        ws.set_title(id, title, cx);
        if kind == Kind::Save {
            ws.set_known_bytes(id, content.bytes.clone());
        }
        id
    });
    if let Some(entity) = ws.read(cx).session_entity(id) {
        entity.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                select_saved_active_line(session);
                if let Some((line, change)) = draft {
                    session.navigate_to(line);
                    session.edit_draft(line, &change);
                }
            })
        });
    }
    true
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bundle,
    Save,
    Legacy,
}

#[derive(Clone)]
struct Row {
    kind: Kind,
    key: String,
    name: String,
    path: String,
    when_ms: i64,
    versions: Vec<(u64, i64)>,
    files: Vec<PathBuf>,
}

fn rows(entries: Vec<RecoveryEntry>, store: &RecoveryStore, kind: Kind) -> Vec<Row> {
    entries
        .into_iter()
        .map(|entry| {
            let versions = entry
                .generations
                .iter()
                .rev()
                .filter_map(|&g| store.read(&entry.key, g).map(|c| (g, c.written_ms as i64)))
                .collect();
            Row {
                kind,
                key: entry.key,
                name: entry.latest.title,
                path: entry.latest.original_path,
                when_ms: entry.latest.written_ms as i64,
                versions,
                files: Vec::new(),
            }
        })
        .collect()
}

/// Qt's `legacyAutosaves` folder: `Subs` in the imported settings root, else in the first
/// Aegisub or older HikariSub folder that has one.
fn legacy_folder(root: &Path) -> Option<PathBuf> {
    type Store = SettingsImportStore<Settings<MemoryStorage>>;
    let store = Store::new(Settings::new(MemoryStorage::default()), root, "default");
    let mut roots: Vec<PathBuf> = store
        .active_receipt()
        .filter(|r| !r.root.is_empty())
        .map(|r| PathBuf::from(r.root))
        .into_iter()
        .collect();
    let app_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    roots.extend(
        Store::discover_roots(&Store::default_candidates(&app_dir))
            .into_iter()
            .map(|r| r.path),
    );
    roots
        .into_iter()
        .map(|r| r.join("Subs"))
        .find(|subs| subs.is_dir())
}

fn modified_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// The legacy rows, or the notice Qt logged when the folder had none.
fn legacy_rows(root: &Path, cx: &App) -> (Vec<Row>, Option<SharedString>) {
    let Some(folder) = legacy_folder(root) else {
        return (Vec::new(), None);
    };
    let files = list_legacy_autosaves(&folder, &tr(cx, "documents-untitled"));
    if files.is_empty() {
        let unreadable =
            !cfg!(windows) && std::fs::read_dir(&folder).map_or(true, |mut d| d.next().is_none());
        let id = if unreadable {
            "session-the-autosave-folder-cannot-be"
        } else {
            "session-the-autosave-folder-is-empty"
        };
        return (Vec::new(), Some(tr(cx, id)));
    }
    let rows = files
        .into_iter()
        .filter(|f| !f.versions.is_empty())
        .map(|f| {
            let times: Vec<i64> = f.versions.iter().map(|v| modified_ms(&v.file)).collect();
            Row {
                kind: Kind::Legacy,
                key: format!("legacy:{}", f.name),
                name: f.name,
                path: String::new(),
                when_ms: times[0],
                versions: times
                    .iter()
                    .enumerate()
                    .map(|(i, &t)| (i as u64, t))
                    .collect(),
                files: f.versions.into_iter().map(|v| v.file).collect(),
            }
        })
        .collect();
    (rows, None)
}

fn all_rows(cx: &App) -> (Vec<Row>, Option<SharedString>) {
    let Some(state) = cx.try_global::<Autosave>() else {
        return (Vec::new(), None);
    };
    let mut out = rows(leftovers(cx), &state.store, Kind::Bundle);
    out.extend(rows(state.saves.bundles(), &state.saves, Kind::Save));
    let (legacy, notice) = legacy_rows(&state.root, cx);
    out.extend(legacy);
    out.sort_by_key(|row| std::cmp::Reverse(row.when_ms));
    (out, notice)
}

fn notify_open_autosave(notice: Option<SharedString>, cx: &mut App) {
    let Some(text) = notice else {
        return;
    };
    let title = tr(cx, "session-open-autosave");
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |t, cx| {
            t.push(ToastLevel::Info, format!("{title}: {text}"), None, cx);
        });
    }
}

/// Qt's `openLegacyAutosave`: the file opens as a new unsaved "name (recovered)" tab.
fn open_legacy(file: &Path, cx: &mut App) -> bool {
    let opened = std::fs::read(file).is_ok_and(|bytes| open_legacy_bytes(file, bytes, cx));
    if !opened {
        let title = tr(cx, "session-open-autosave");
        let text = tr(cx, "session-failed-to-load-autosave");
        post_notice(cx, LogNoticeRequest::new(LogSeverity::Error, title, text));
    }
    opened
}

fn open_legacy_bytes(file: &Path, bytes: Vec<u8>, cx: &mut App) -> bool {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let content = RecoveryContent {
        extension: file
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| "ass".into()),
        title: name.clone(),
        original_path: String::new(),
        written_ms: 0,
        bytes,
        draft_row: None,
        draft: None,
        frame_rate: None,
        files: Vec::new(),
    };
    let title = tr_args(cx, "session-recovered", &[("arg1", name)]).to_string();
    open_recovered(Kind::Legacy, &content, title, cx)
}

fn days_from_civil(y: i32, m: u8, d: u8) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn local_day(ms: i64) -> i64 {
    let t = local(ms);
    days_from_civil(t.year, t.month, t.day)
}

/// Midnight (local) that starts the day `days` before today.
fn day_start_ms(days_back: i64, now: i64) -> i64 {
    let today = local(now);
    let since_midnight = i64::from(today.hour) * 3_600_000
        + i64::from(today.minute) * 60_000
        + i64::from(today.second) * 1000
        + now.rem_euclid(1000);
    now - since_midnight - days_back * DAY_MS
}

/// Qt's `whenText`: "Today <short time>", "Yesterday <short time>", else the short date.
fn when_text(ms: i64, now: i64, cx: &App) -> SharedString {
    let t = local(ms);
    match local_day(now) - local_day(ms) {
        0 => tr_args(cx, "session-today-88e88c5f", &[("arg1", short_time(&t))]),
        1 => tr_args(cx, "session-yesterday", &[("arg1", short_time(&t))]),
        _ => short_date(&t).into(),
    }
}

const RANGES: [&str; 5] = [
    "session-any-time",
    "session-today-29ebed93",
    "session-last-7-days",
    "session-last-30-days",
    "session-before-a-date",
];
const BEFORE: usize = 4;

struct AutosavesWindow {
    default: FocusHandle,
    scroll: ScrollHandle,
    search: Entity<InputState>,
    entries: Vec<Row>,
    version: HashMap<String, usize>,
    range: usize,
    before: Entity<DatePicker>,
    older: Entity<DatePicker>,
    deleting: bool,
    older_open: bool,
    older_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    now: i64,
    _subscriptions: Vec<Subscription>,
}

// MUST KILL: qt-final's window took the unwrapped width of its wrapping help label.
fn help_width(cx: &App) -> f32 {
    let help = tr(cx, "session-each-opens-as-a-new-4d25337b");
    let font = UiFont::current(cx);
    let run = gpui::TextStyle {
        font_family: font.family,
        ..Default::default()
    }
    .to_run(help.len());
    let shaping = gpui::WindowTextSystem::new(cx.text_system().clone());
    let width = shaping
        .layout_line(help.as_ref(), font.size, &[run], None)
        .width;
    (f32::from(width) + 48.0).ceil().max(768.0)
}

fn month_ago() -> CalendarDate {
    local_today().back_months(1)
}

fn date_start_ms(date: CalendarDate, now: i64) -> i64 {
    day_start_ms(
        local_day(now) - days_from_civil(date.year, date.month, date.day),
        now,
    )
}

fn date_picker(window: &mut Window, cx: &mut App) -> Entity<DatePicker> {
    let i18n = cx.global::<I18nHandle>().0.clone();
    cx.new(|cx| DatePicker::new(i18n, month_ago(), window, cx))
}

impl AutosavesWindow {
    fn open(deleting: bool, cx: &mut App) {
        if let Some(view) = hosted_view::<AutosavesWindow>(DIALOG, cx) {
            if let Some(window) = super::dialog_window::handle(DIALOG, cx) {
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |this, cx| {
                        if deleting {
                            this.open_delete_older(window, cx);
                        }
                        this.deleting = deleting;
                        window.set_window_title(&this.title(cx));
                        this.reload(cx);
                    });
                    window.activate_window();
                });
            } else {
                view.update(cx, |this, cx| {
                    this.deleting = deleting;
                    this.reload(cx);
                });
            }
            return;
        }
        let title = tr(
            cx,
            if deleting {
                "session-delete-old-autosaves"
            } else {
                "session-autosaves-44870b76"
            },
        );
        let (entries, notice) = all_rows(cx);
        let smallest_width = help_width(cx);
        let shrink = if entries.is_empty() { 0.0 } else { 108.0 };
        open_hosted(DIALOG, cx, move |window, cx| {
            let search = cx.new(|cx| InputState::new(window, cx));
            let before = date_picker(window, cx);
            let older = date_picker(window, cx);
            let initial = search.read(cx).focus_handle(cx);
            let i18n = cx.global::<I18nHandle>().0.clone();
            notify_open_autosave(notice, cx);
            let view = cx.new(|cx: &mut Context<Self>| {
                let subscriptions = vec![
                    cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    }),
                    cx.subscribe(&before, |_, _, _: &DatePickerEvent, cx| cx.notify()),
                    cx.subscribe(&older, |_, _, _: &DatePickerEvent, cx| cx.notify()),
                    cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                        this.translate_fields(window, cx);
                        window.set_window_title(&this.title(cx));
                        cx.notify();
                    }),
                ];
                let mut this = Self {
                    default: cx.focus_handle().tab_stop(true),
                    scroll: ScrollHandle::new(),
                    search,
                    entries,
                    version: HashMap::new(),
                    range: 0,
                    before,
                    older,
                    deleting,
                    older_open: false,
                    older_anchor: Rc::default(),
                    now: now_ms(),
                    _subscriptions: subscriptions,
                };
                this.translate_fields(window, cx);
                if deleting {
                    this.open_delete_older(window, cx);
                }
                this
            });
            let default = view.read(cx).default.clone();
            let mut spec = DialogWindowSpec::new(DIALOG, title);
            spec.resizable = true;
            spec.smallest_width = Some(px(smallest_width));
            spec.shrink.height = px(shrink);
            spec.initial_focus = Some(initial);
            spec.default_button = Some(default);
            spec.on_enter = Some(Rc::new(|_, cx| close(DIALOG, cx)));
            (view, spec)
        });
    }

    fn translate_fields(&self, window: &mut Window, cx: &mut Context<Self>) {
        let search = tr(cx, "session-search-autosaves");
        let before = tr(cx, "session-saved-before");
        let older = tr(cx, "session-delete-autosaves-saved-before");
        let shortcuts = vec![
            DateShortcut::days(tr(cx, "session-a-week-ago"), 7),
            DateShortcut::months(tr(cx, "session-a-month-ago"), 1),
            // MUST KILL: days: -1 (tomorrow) is the "Everything" shortcut, as in qt-final.
            DateShortcut::days(tr(cx, "session-everything"), -1),
        ];
        self.search
            .update(cx, |field, cx| field.set_placeholder(search, window, cx));
        self.before
            .update(cx, |picker, _| picker.set_accessible_name(before));
        self.older.update(cx, |picker, _| {
            picker.set_accessible_name(older);
            picker.set_shortcuts(shortcuts);
        });
    }

    fn title(&self, cx: &App) -> SharedString {
        tr(
            cx,
            if self.deleting {
                "session-delete-old-autosaves"
            } else {
                "session-autosaves-44870b76"
            },
        )
    }

    fn open_delete_older(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.older
            .update(cx, |picker, cx| picker.set_date(month_ago(), window, cx));
        self.older_open = true;
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let (entries, notice) = all_rows(cx);
        self.entries = entries;
        self.now = now_ms();
        notify_open_autosave(notice, cx);
        cx.notify();
    }

    fn shown(&self, cx: &App) -> Vec<Row> {
        let query = self.search.read(cx).value().to_lowercase();
        let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
        let from = match self.range {
            1 => Some(day_start_ms(0, self.now)),
            2 => Some(day_start_ms(6, self.now)),
            3 => Some(day_start_ms(29, self.now)),
            _ => None,
        };
        let before = date_start_ms(self.before.read(cx).date(), self.now);
        self.entries
            .iter()
            .filter(|e| {
                let files = e.files.iter().map(|f| f.to_string_lossy().into_owned());
                let hay = std::iter::once(e.name.clone())
                    .chain(std::iter::once(e.path.clone()))
                    .chain(files)
                    .collect::<Vec<_>>()
                    .join("\n")
                    .to_lowercase();
                words.iter().all(|w| hay.contains(w))
                    && if self.range == BEFORE {
                        e.when_ms < before
                    } else {
                        from.is_none_or(|f| e.when_ms >= f)
                    }
            })
            .cloned()
            .collect()
    }

    fn older_cutoff(&self, cx: &App) -> i64 {
        date_start_ms(self.older.read(cx).date(), self.now)
    }

    fn older_count(&self, cx: &App) -> usize {
        let cutoff = self.older_cutoff(cx);
        self.entries
            .iter()
            .filter(|e| e.kind == Kind::Bundle && e.when_ms < cutoff)
            .count()
    }

    fn delete_older(&mut self, cx: &mut Context<Self>) {
        let cutoff = self.older_cutoff(cx);
        if let Some(state) = cx.try_global::<Autosave>() {
            for e in &self.entries {
                if e.kind == Kind::Bundle && e.when_ms < cutoff {
                    state.store.discard(&e.key);
                }
            }
        }
        self.deleting = false;
        self.older_open = false;
        self.reload(cx);
        crate::banners::changed(cx);
    }

    fn remove(&mut self, row: &Row, cx: &mut Context<Self>) {
        if let Some(state) = cx.try_global::<Autosave>() {
            match row.kind {
                Kind::Bundle => state.store.discard(&row.key),
                Kind::Save => state.saves.discard(&row.key),
                Kind::Legacy => return,
            }
        }
        self.reload(cx);
        crate::banners::changed(cx);
    }

    fn open_copy(&mut self, row: &Row, cx: &mut Context<Self>) {
        let index = self.version.get(&row.key).copied().unwrap_or(0);
        let opened = if row.kind == Kind::Legacy {
            row.files
                .get(index)
                .is_some_and(|file| open_legacy(file, cx))
        } else {
            let Some(&(generation, _)) = row.versions.get(index) else {
                return;
            };
            let Some(state) = cx.try_global::<Autosave>() else {
                return;
            };
            let (store, format) = if row.kind == Kind::Save {
                (&state.saves, "session-earlier-save-c180196f")
            } else {
                (&state.store, "session-recovered")
            };
            let Some(content) = store.read(&row.key, generation) else {
                return;
            };
            let title = tr_args(cx, format, &[("arg1", content.title.clone())]).to_string();
            open_recovered(row.kind, &content, title, cx)
        };
        if opened {
            accept(DIALOG, cx);
        }
    }

    fn row(&self, index: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let legacy = row.kind == Kind::Legacy;
        let tag = match row.kind {
            Kind::Save => Some(tr(cx, "session-earlier-save-ffc25c40")),
            Kind::Legacy => Some(tr(cx, "session-previous-version")),
            Kind::Bundle => None,
        };
        let never = !legacy && row.path.is_empty();
        let path: SharedString = if legacy {
            tr(cx, "session-autosave-of-the-previous-version")
        } else if never {
            tr(cx, "session-never-saved")
        } else {
            row.path.clone().into()
        };
        let chosen = self.version.get(&row.key).copied().unwrap_or(0);
        let weak = cx.entity().downgrade();
        let (key, open, delete) = (row.key.clone(), row.clone(), row.clone());
        let mut name = div().flex().items_center().gap(px(8.0)).min_w_0().child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(SharedString::from(row.name.clone())),
        );
        if let Some(tag) = tag {
            name = name.child(
                div()
                    .px(px(5.0))
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(3.0))
                    .text_size(dialog_text_size(11.0, cx))
                    .text_color(p.muted)
                    .child(tag),
            );
        }
        let labels: Vec<SharedString> = row
            .versions
            .iter()
            .map(|&(_, ms)| when_text(ms, self.now, cx))
            .collect();
        let w = weak.clone();
        let version = div().w(px(116.0)).flex_none().child(
            ComboBox::new(("autosave-version", index), labels, Some(chosen))
                .min_width(116.0)
                .aria_label(tr_args(
                    cx,
                    "session-version-of",
                    &[("arg1", row.name.clone())],
                ))
                .on_select(move |i, _, cx| {
                    let _ = w.update(cx, |this, cx| {
                        this.version.insert(key.clone(), i);
                        cx.notify();
                    });
                }),
        );
        let w = weak.clone();
        let open_button = Button::new(("autosave-open", index), tr(cx, "session-open-copy"))
            .aria_description(tr(cx, "session-opens-it-as-a-new"))
            .on_click(move |_, _, cx| {
                let _ = w.update(cx, |this, cx| this.open_copy(&open, cx));
            });
        let delete_label = tr(
            cx,
            if legacy {
                "session-read-only"
            } else {
                "session-delete"
            },
        );
        let delete_button = ToolButton::new(("autosave-delete", index), "delete", delete_label)
            .disabled(legacy)
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| this.remove(&delete, cx));
            });
        div()
            .h(px(48.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(10.0))
            .when(index > 0, |s| s.border_t_1().border_color(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(name)
                    .child(
                        div()
                            .text_size(dialog_text_size(12.0, cx))
                            .text_color(p.muted)
                            .text_ellipsis_middle()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(never, |s| s.italic())
                            .child(path),
                    ),
            )
            .child(div().w(px(110.0)).whitespace_nowrap().child(when_text(
                row.when_ms,
                self.now,
                cx,
            )))
            .child(version)
            .child(open_button)
            .child(delete_button)
            .into_any_element()
    }

    fn table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let shown = self.shown(cx);
        let header = div()
            .h(px(26.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .pl(px(10.0))
            .pr(px(14.0))
            .bg(p.raised)
            .border_b_1()
            .border_color(p.line)
            .text_size(dialog_text_size(12.0, cx))
            .text_color(p.muted)
            .child(div().flex_1().child(tr(cx, "session-document")))
            .child(div().w(px(110.0)).child(tr(cx, "session-saved")))
            .child(div().w(px(236.0)).child(tr(cx, "session-version")));
        let empty = shown.is_empty().then(|| {
            let text = if self.entries.is_empty() {
                "session-there-are-no-autosaves"
            } else {
                "session-no-matching-autosaves"
            };
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.muted)
                .child(tr(cx, text))
        });
        let mut rows = Vec::with_capacity(shown.len());
        for (index, row) in shown.iter().enumerate() {
            rows.push(self.row(index, row, cx));
        }
        let list = scroll_list(
            div().flex_1().min_h_0(),
            "autosaves-list",
            &self.scroll,
            ScrollBar::vertical("autosaves-list-scroll-bar", &self.scroll),
            0.0,
            rows,
        );
        let (preferred, minimum) = if self.entries.is_empty() {
            (76.0, 76.0)
        } else {
            (268.0, 160.0)
        };
        field_box(cx)
            .flex_grow(1.0)
            .flex_shrink(1.0)
            .flex_basis(px(preferred))
            .min_h(px(minimum))
            .relative()
            .flex()
            .flex_col()
            .child(header)
            .child(list)
            .children(empty)
            .into_any_element()
    }

    fn controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let items: Vec<SharedString> = RANGES.iter().map(|id| tr(cx, id)).collect();
        let saved = tr(cx, "session-saved");
        let range = div().w(px(150.0)).flex_none().child(
            ComboBox::new("autosaves-range", items, Some(self.range))
                .aria_label(saved.clone())
                .on_select(move |i, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.range = i;
                        cx.notify();
                    });
                }),
        );
        let search_label = tr(cx, "session-search-autosaves");
        div()
            .mt(px(4.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div().w(px(300.0)).flex_none().child(
                    TextField::new("autosaves-search", &self.search).aria_label(search_label),
                ),
            )
            .child(div().ml(px(8.0)).child(saved))
            .child(range)
            .when(self.range == BEFORE, |row| row.child(self.before.clone()))
            .into_any_element()
    }

    fn delete_older_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.older_open {
            return None;
        }
        let count = self.older_count(cx);
        let label = if count == 1 {
            tr(cx, "session-delete-1-autosave")
        } else {
            tr_count(cx, "session-delete-autosaves", count as i64, &[])
        };
        let weak = cx.entity().downgrade();
        let delete = div().flex().justify_end().child(
            Button::new("autosaves-delete-older-now", label)
                .danger()
                .disabled(count == 0)
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.delete_older(cx));
                }),
        );
        let (keep, revert) = (cx.entity().downgrade(), cx.entity().downgrade());
        let field = self.older.read(cx).field().read(cx).focus_handle(cx);
        Some(
            Popover::new(
                "autosaves-delete-older-popover",
                self.older_anchor.get(),
                tr(cx, "session-delete-autosaves-saved-before"),
            )
            .show_title(true)
            .initial_focus(&field)
            .on_keep(move |_, cx| {
                let _ = keep.update(cx, |this, cx| {
                    this.older_open = false;
                    cx.notify();
                });
            })
            .on_revert(move |_, cx| {
                let deleting = revert
                    .update(cx, |this, cx| {
                        this.older_open = false;
                        cx.notify();
                        this.deleting
                    })
                    .unwrap_or(false);
                if deleting {
                    close(DIALOG, cx);
                }
            })
            .child(self.older.clone())
            .child(delete)
            .into_any_element(),
        )
    }
}

impl Render for AutosavesWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        body_text(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .flex_1()
                .min_h_0()
                .child(self.controls(cx))
                .child(self.table(cx))
                .child(
                    div()
                        .text_color(p.muted)
                        .child(tr(cx, "session-each-opens-as-a-new-4d25337b")),
                ),
        )
    }
}

impl DialogContent for AutosavesWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let weak = cx.entity().downgrade();
        let anchor = Rc::clone(&self.older_anchor);
        let older = div()
            .relative()
            .child(
                Button::new(
                    "autosaves-delete-older",
                    tr(cx, "session-delete-older-than"),
                )
                .icon("delete")
                .min_width(0.0)
                .kind(if self.older_open {
                    ButtonKind::Highlighted
                } else {
                    ButtonKind::Normal
                })
                .on_click(move |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.open_delete_older(window, cx));
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| anchor.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .children(self.delete_older_popover(cx));
        vec![older.into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let close_button = default_button(
            "autosaves-close",
            tr(cx, "session-close"),
            &self.default,
            |_, _, cx| close(DIALOG, cx),
        );
        footer(vec![(FooterRole::Reject, close_button.into_any_element())])
    }
}

fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_OPEN_AUTO_SAVE", |_, _, cx| {
            AutosavesWindow::open(false, cx);
            Ok(json!({ "opened": DIALOG }))
        });
        reg.register_handler("GLOBAL_DELETE_TEMPORARY_FILES", |_, _, cx| {
            AutosavesWindow::open(true, cx);
            Ok(json!({ "opened": DIALOG, "deleting": true }))
        });
        reg.register_handler("app.autosaves", |_, _, cx| {
            let rows: Vec<Value> = all_rows(cx)
                .0
                .into_iter()
                .map(|r| {
                    json!({
                        "kind": if r.kind == Kind::Bundle { "bundle" } else { "save" },
                        "key": r.key,
                        "name": r.name,
                        "path": r.path,
                        "written_ms": r.when_ms,
                        "generations": r.versions.iter().map(|v| v.0).collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(json!({ "rows": rows }))
        });
        reg.register_handler("app.autosaves.now", |_, _, cx| {
            let target = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|h| h.0.read(cx).active_document())
                .ok_or_else(|| CommandError::Execution("no document".into()))?;
            if cx.has_global::<Autosave>() {
                write_autosave(target, cx);
            }
            Ok(json!({ "document": target.0 }))
        });
    });
}

#[cfg(test)]
pub(crate) fn autosaved_texts(cx: &mut App) -> Vec<String> {
    let state = cx.global_mut::<Autosave>();
    state.finish_changes();
    let kept = state.store.bundles().into_iter();
    kept.map(|kept| String::from_utf8_lossy(&kept.latest.bytes).into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::tests::shell_window;
    use gpui::TestAppContext;
    use hikari_document::DraftChange;
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, WorkspaceEntity};

    #[gpui::test]
    fn closing_a_tab_drops_its_autosave_and_keeps_the_others(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hk-autosave-close-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(Some(&folder), cx);
        });
        let [closed, kept] = cx.update(|cx| {
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            [(); 2].map(|()| {
                let id = workspace.update(cx, |ws, cx| ws.create_new(cx));
                write_autosave(id, cx);
                id
            })
        });
        cx.update(|cx| {
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            workspace.update(cx, |ws, cx| ws.close(closed, cx));
        });
        cx.update(|cx| {
            let state = cx.global_mut::<Autosave>();
            state.finish_changes();
            let left: Vec<_> = state.store.list().into_iter().map(|b| b.key).collect();
            assert_eq!(left, [key(&state.session, kept)]);
        });
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn text_still_being_typed_at_a_log_out_is_kept_before_the_other_quit_handlers(
        cx: &mut TestAppContext,
    ) {
        let folder = std::env::temp_dir().join(format!("hk-autosave-end-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let dir = folder.join("recovery");
        let typed_texts = move || -> Vec<Option<Vec<u8>>> {
            let store = RecoveryStore::new(dir.clone(), "next-start".into(), 3);
            let kept = store.bundles().into_iter();
            kept.map(|kept| kept.latest.draft.and_then(|draft| draft.text))
                .collect()
        };
        let seen = Rc::new(Cell::new(Vec::new()));
        cx.update(|cx| {
            keep_unsaved_first(cx);
            let (seen, typed_texts) = (Rc::clone(&seen), typed_texts.clone());
            cx.on_app_quit(move |_| {
                seen.set(typed_texts());
                async {}
            })
            .detach();
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace));
            cx.set_global(CommandRegistry::with_builtin_actions());
        });
        shell_window(cx);
        cx.update(|cx| {
            install(Some(&folder), cx);
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            let id = workspace.update(cx, |ws, cx| ws.create_new(cx));
            write_autosave(id, cx);
            let session = workspace.read(cx).session_entity(id).expect("session");
            session.update(cx, |session, cx| {
                let line = session.document().lines().next().expect("a line").id;
                let change = DraftChange {
                    text: Some(b"Typed".to_vec()),
                    ..DraftChange::default()
                };
                assert!(session.edit_draft(line, &change, cx));
            });
        });

        cx.quit();

        let typed = [Some(b"Typed".to_vec())];
        assert_eq!(seen.take(), typed);
        assert_eq!(typed_texts(), typed);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn earlier_copies_that_still_wait_when_the_app_quits_are_written(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hk-autosave-quit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let (release, released) = channel::<()>();
        cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            install(Some(&folder), cx);
            cx.global::<Autosave>().pool.submit(move || {
                let _ = released.recv();
            });
            for name in ["one.ass", "two.ass"] {
                let id = workspace.update(cx, |ws, cx| ws.create_new(cx));
                document_saved(id, &folder.join(name), Some(name.into()), cx);
            }
            quit(cx);
            cx.remove_global::<Autosave>();
        });
        drop(release);
        crate::background_writes::finish();

        let kept = earlier_saves(&folder.join("recovery"), 1).bundles();
        let mut kept: Vec<_> = kept.into_iter().map(|kept| kept.latest.bytes).collect();
        kept.sort();
        assert_eq!(kept, [b"one.ass", b"two.ass"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn new_limits_count_from_the_next_autosave(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hk-autosave-max-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.update(|cx| {
            cx.set_global(SettingsHandle(settings.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(Some(&folder), cx);
        });
        let kept_after_five_writes = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let store = &cx.global::<Autosave>().store;
                for text in ["1", "2", "3", "4", "5"] {
                    let content = RecoveryContent {
                        extension: "ass".into(),
                        title: "episode".into(),
                        original_path: String::new(),
                        written_ms: 1,
                        bytes: text.into(),
                        draft_row: None,
                        draft: None,
                        frame_rate: None,
                        files: Vec::new(),
                    };
                    store.write("episode", &content).expect("written");
                }
                store.bundles()[0].generations.len()
            })
        };
        assert_eq!(kept_after_five_writes(cx), 3);
        assert!(cx.read(|cx| cx.global::<Autosave>().saves.enabled()));

        settings.update(cx, |settings, cx| {
            settings
                .set(ids::AUTOSAVE_MAX_FILES, 2_i64, cx)
                .expect("set");
            settings
                .set(ids::AUTOSAVE_SAVED_COPIES, 0_i64, cx)
                .expect("set");
        });
        assert_eq!(kept_after_five_writes(cx), 2);
        assert!(!cx.read(|cx| cx.global::<Autosave>().saves.enabled()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn session_lock_marks_the_session_live_until_released() {
        let dir = std::env::temp_dir().join(format!("hk-autosave-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, path) = lock_session(&dir, "live").expect("lock");
        assert!(!session_ended(&dir, "live"));
        assert!(session_ended(&dir, "never-started"));
        file.unlock().expect("unlock");
        assert!(session_ended(&dir, "live"));
        drop(file);
        std::fs::remove_file(path).expect("remove");
        assert!(session_ended(&dir, "live"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
