use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Bounds, Context, Div, Entity,
    FocusHandle, Focusable as _, FontWeight, Global, IntoElement, ParentElement, Pixels, Render,
    SharedString, Stateful, Styled, Subscription, Window, canvas, div, prelude::*, px,
};
use hikari_ass::load_subtitle;
use hikari_document::{
    AutosaveRequest, DocumentId, RecoveryContent, RecoveryEntry, RecoveryStore, SubtitleDocument,
    start_background_autosave,
};
use hikari_editor::{AssTextInput, AssTextInputEvent};
use hikari_settings::{MemoryStorage, Settings, WindowId, ids};
use hikari_settings_import::SettingsImportStore;
use hikari_shell::{
    CommandError, CommandRegistry, PopupDropdownOutcome, PopupDropdownSpec, SettingsHandle,
    TaskPoolGlobal, ToastHandle, ToastLevel, WorkspaceHandle, open_popup_dropdown,
};
use hikari_subtitle::LineFields as _;
use hikari_task_pool::TaskPool;
use hikari_theme::ThemeMetrics;
use hikari_workspace::list_legacy_autosaves;
use serde_json::{Value, json};

use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, close_window, dialog_chrome, field_box, icon,
    open_dialog, over, palette, primary_button, tr, tr_args, tr_count,
};
use super::local_time::{local, short_date, short_time};

const DIALOG: &str = "autosaves";
const PRUNE_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const TICK: Duration = Duration::from_secs(1);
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
    written: HashMap<DocumentId, u64>,
    pool: Arc<TaskPool>,
}

impl Global for Autosave {}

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

pub(crate) fn install(user_folder: Option<&Path>, cx: &mut App) {
    let Some(root) = user_folder else {
        return;
    };
    let dir = root.join("recovery");
    let session = new_session_id();
    let lock = lock_session(&dir, &session);
    let max_files = setting(ids::AUTOSAVE_MAX_FILES, cx).clamp(2, 1_000_000) as usize;
    let copies = setting(ids::AUTOSAVE_SAVED_COPIES, cx).clamp(0, 100) as usize;
    let store = Arc::new(RecoveryStore::new(dir.clone(), session.clone(), max_files));
    store.prune(SystemTime::now(), PRUNE_AGE);
    let saves = Arc::new(RecoveryStore::new(
        dir.join("saves"),
        "saves".into(),
        copies,
    ));
    let pool = cx
        .try_global::<TaskPoolGlobal>()
        .map_or_else(|| Arc::new(TaskPool::new(1)), |p| Arc::clone(&p.0));
    cx.set_global(Autosave {
        root: root.to_path_buf(),
        dir,
        store,
        saves,
        session,
        lock,
        due: HashMap::new(),
        written: HashMap::new(),
        pool,
    });
    register(cx);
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

fn document_title(id: DocumentId, cx: &App) -> String {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| {
            let ws = h.0.read(cx);
            match ws.destination(id) {
                Some(path) => Some(path.file_name()?.to_string_lossy().into_owned()),
                None => ws.title(id).map(str::to_owned),
            }
        })
        .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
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
        let state = cx.global::<Autosave>();
        let mut due = state.due.clone();
        due.retain(|id, _| open.contains(id));
        let workspace = ws.read(cx);
        for &id in &open {
            let Some(session) = workspace.session(id, cx) else {
                continue;
            };
            let changed = state.written.get(&id) != Some(&session.version());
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

fn write_autosave(id: DocumentId, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = document_title(id, cx);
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
    let Some(request) = AutosaveRequest::capture(
        session,
        key(&state.session, id),
        title,
        original,
        workspace.save_options(),
        state.written.get(&id).copied(),
    ) else {
        return;
    };
    let version = request.version;
    let (pool, store) = (Arc::clone(&state.pool), Arc::clone(&state.store));
    drop(start_background_autosave(&pool, store, request, None));
    cx.global_mut::<Autosave>().written.insert(id, version);
}

/// The file as it was before a save replaced it, when `autosave.savedCopies` keeps any.
pub(crate) fn earlier_save_source(destination: &Path, cx: &App) -> Option<Vec<u8>> {
    let state = cx.try_global::<Autosave>()?;
    if !state.saves.enabled() {
        return None;
    }
    std::fs::read(destination).ok()
}

fn earlier_save_key(destination: &str) -> String {
    let digest = sha1_smol::Sha1::from(destination.as_bytes())
        .digest()
        .to_string();
    digest[..16].to_owned()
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
        let original = destination.to_string_lossy().into_owned();
        let content = RecoveryContent {
            extension: destination
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
            title: destination
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            original_path: original.clone(),
            written_ms: now_ms() as u64,
            bytes,
            draft_row: None,
            draft: None,
            frame_rate: None,
        };
        let saves = Arc::clone(&state.saves);
        let key = earlier_save_key(&original);
        state.pool.submit(move || {
            let _ = saves.write(&key, &content);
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

fn discard(id: DocumentId, cx: &mut App) {
    let state = cx.global_mut::<Autosave>();
    state.due.remove(&id);
    state.written.remove(&id);
    state.store.discard(&key(&state.session, id));
}

fn quit(cx: &mut App) {
    if !cx.has_global::<Autosave>() {
        return;
    }
    let open: Vec<DocumentId> = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.read(cx).open_documents().to_vec())
        .unwrap_or_default();
    for id in open {
        discard(id, cx);
    }
    if let Some((file, path)) = cx.global_mut::<Autosave>().lock.take() {
        let _ = file.unlock();
        drop(file);
        let _ = std::fs::remove_file(path);
    }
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
fn open_recovered(content: &RecoveryContent, title: String, cx: &mut App) -> bool {
    let Some(loaded) = load_subtitle(&content.bytes, &content.extension) else {
        return false;
    };
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let document = SubtitleDocument::new(loaded.document);
    let draft = content.draft_row.and_then(|row| {
        let line = document.lines().nth(row)?.id();
        Some((line, content.draft.clone()?))
    });
    let id = ws.update(cx, |ws, cx| {
        let id = ws.create_unsaved(document, cx);
        ws.set_title(id, title, cx);
        id
    });
    if let Some((line, change)) = draft
        && let Some(entity) = ws.read(cx).session_entity(id)
    {
        entity.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                session.navigate_to(line);
                session.edit_draft(line, &change);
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
    let Ok(bytes) = std::fs::read(file) else {
        return false;
    };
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
    };
    let title = tr_args(cx, "session-recovered", &[("arg1", name)]).to_string();
    open_recovered(&content, title, cx)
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

fn day_start_of(ms: i64) -> i64 {
    day_start_ms(0, ms)
}

/// Midnight of the same day one calendar month back, the day clamped to that month's end.
fn month_ago_ms(now: i64) -> i64 {
    let t = local(now);
    let (year, month) = if t.month == 1 {
        (t.year - 1, 12)
    } else {
        (t.year, t.month - 1)
    };
    let next = if month == 12 {
        days_from_civil(year + 1, 1, 1)
    } else {
        days_from_civil(year, month + 1, 1)
    };
    let last = (next - days_from_civil(year, month, 1)) as u8;
    let back = local_day(now) - days_from_civil(year, month, t.day.min(last));
    day_start_ms(back, now)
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

fn chevron(cx: &App) -> AnyElement {
    let colour = palette(cx).muted;
    div()
        .w(px(10.0))
        .h(px(5.0))
        .flex_none()
        .ml(px(8.0))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let at = |x: f32, y: f32| bounds.origin + gpui::point(px(x), px(y));
                    let mut path = gpui::PathBuilder::stroke(px(1.5));
                    path.move_to(at(0.0, 0.0));
                    path.line_to(at(5.0, 5.0));
                    path.line_to(at(10.0, 0.0));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn combo_box(id: impl Into<gpui::ElementId>, width: f32, open: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let hover = p.text;
    div()
        .id(id)
        .relative()
        .w(px(width))
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .pl(px(8.0))
        .pr(px(8.0))
        .flex()
        .items_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(p.raised)
        .border_1()
        .border_color(if open { p.accent } else { p.control })
        .cursor_pointer()
        .when(!open, |s| s.hover(move |s| s.border_color(hover)))
}

const RANGES: [&str; 5] = [
    "session-any-time",
    "session-today-29ebed93",
    "session-last-7-days",
    "session-last-30-days",
    "session-before-a-date",
];
const BEFORE: usize = 4;
const OLDER: [&str; 3] = [
    "session-a-week-ago",
    "session-a-month-ago",
    "session-everything",
];

struct AutosavesWindow {
    focus: FocusHandle,
    search: Entity<AssTextInput>,
    entries: Vec<Row>,
    version: HashMap<String, usize>,
    range: usize,
    before: i64,
    older: Option<usize>,
    now: i64,
    anchors: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    open: Option<String>,
    _subscription: Subscription,
}

// MUST KILL: qt-final's window took the unwrapped width of its wrapping help label.
fn help_width(cx: &App) -> f32 {
    let help = tr(cx, "session-each-opens-as-a-new-4d25337b");
    let run = gpui::TextStyle::default().to_run(help.len());
    let shaping = gpui::WindowTextSystem::new(cx.text_system().clone());
    let width = shaping
        .layout_line(help.as_ref(), px(BODY_TEXT_PX), &[run], None)
        .width;
    (f32::from(width) + 48.0).ceil().max(768.0)
}

impl AutosavesWindow {
    fn open(deleting: bool, cx: &mut App) {
        if let Some(handle) =
            super::dialog_window::handle(DIALOG, cx).and_then(|h| h.downcast::<AutosavesWindow>())
        {
            let _ = handle.update(cx, |this, window, cx| {
                this.older = deleting.then_some(1);
                window.set_window_title(&tr(
                    cx,
                    if deleting {
                        "session-delete-old-autosaves"
                    } else {
                        "session-autosaves-44870b76"
                    },
                ));
                window.activate_window();
                this.reload(cx);
            });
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
        let spec = DialogSpec {
            id: DIALOG,
            title,
            width: help_width(cx),
            height: if entries.is_empty() { 240.0 } else { 432.0 },
            resizable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            let placeholder = tr(cx, "session-search-autosaves");
            let search = cx.new(|cx| AssTextInput::new(placeholder.clone(), placeholder, cx));
            let subscription = cx.subscribe_in(
                &search,
                window,
                |_: &mut AutosavesWindow, _, event, window, cx| match event {
                    AssTextInputEvent::Changed { .. } => cx.notify(),
                    AssTextInputEvent::Escape => close_window(window),
                    _ => {}
                },
            );
            let handle = search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            notify_open_autosave(notice, cx);
            let now = now_ms();
            Self {
                focus: cx.focus_handle(),
                search,
                entries,
                version: HashMap::new(),
                range: 0,
                before: month_ago_ms(now),
                older: deleting.then_some(1),
                now,
                anchors: Rc::default(),
                open: None,
                _subscription: subscription,
            }
        });
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let (entries, notice) = all_rows(cx);
        self.entries = entries;
        self.now = now_ms();
        notify_open_autosave(notice, cx);
        cx.notify();
    }

    /// Opens the shared drop-down under the control drawn at `anchor`.
    fn choose(
        &mut self,
        anchor: &str,
        items: Vec<String>,
        selected: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_pick: impl FnOnce(&mut Self, usize, &mut Context<Self>) + 'static,
    ) {
        let Some(local) = self.anchors.borrow().get(anchor).copied() else {
            return;
        };
        let origin = window.bounds().origin;
        let anchor_screen = Bounds::new(origin + local.origin, local.size);
        let screen = window
            .display(cx)
            .map_or_else(|| window.bounds(), |d| d.bounds());
        let label = tr(cx, "session-saved");
        let spec = PopupDropdownSpec::new(items, Some(selected), anchor_screen, screen, label);
        let weak = cx.entity().downgrade();
        self.open = Some(anchor.to_owned());
        cx.notify();
        open_popup_dropdown(
            spec,
            move |outcome, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.open = None;
                    if let PopupDropdownOutcome::Selected(index) = outcome {
                        on_pick(this, index, cx);
                    }
                    cx.notify();
                });
            },
            cx,
        )
        .detach();
    }

    fn anchor(&self, key: String) -> impl IntoElement {
        let anchors = Rc::clone(&self.anchors);
        canvas(
            move |bounds, _, _| {
                anchors.borrow_mut().insert(key, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    fn shown(&self, cx: &App) -> Vec<Row> {
        let query = self.search.read(cx).content().to_lowercase();
        let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
        let from = match self.range {
            1 => Some(day_start_ms(0, self.now)),
            2 => Some(day_start_ms(6, self.now)),
            3 => Some(day_start_ms(29, self.now)),
            _ => None,
        };
        let before = day_start_of(self.before);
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

    fn older_cutoff(&self) -> Option<i64> {
        Some(match self.older? {
            0 => day_start_ms(7, self.now),
            1 => month_ago_ms(self.now),
            _ => i64::MAX,
        })
    }

    fn older_count(&self) -> usize {
        let Some(cutoff) = self.older_cutoff() else {
            return 0;
        };
        self.entries
            .iter()
            .filter(|e| e.kind == Kind::Bundle && e.when_ms < cutoff)
            .count()
    }

    fn delete_older(&mut self, cx: &mut Context<Self>) {
        let Some(cutoff) = self.older_cutoff() else {
            return;
        };
        if let Some(state) = cx.try_global::<Autosave>() {
            for e in &self.entries {
                if e.kind == Kind::Bundle && e.when_ms < cutoff {
                    state.store.discard(&e.key);
                }
            }
        }
        self.reload(cx);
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
    }

    fn open_copy(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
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
            open_recovered(&content, title, cx)
        };
        if opened {
            close_window(window);
        }
    }

    fn row(&self, index: usize, row: &Row, cx: &mut Context<Self>, window: &Window) -> AnyElement {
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
        let version_label = row
            .versions
            .get(chosen)
            .map_or_else(SharedString::default, |&(_, ms)| {
                when_text(ms, self.now, cx)
            });
        let weak = cx.entity().downgrade();
        let (cycle, open, delete) = (row.clone(), row.clone(), row.clone());
        let anchor_key = format!("version:{}", row.key);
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
                    .text_size(px(11.0))
                    .text_color(p.muted)
                    .child(tag),
            );
        }
        let w = weak.clone();
        let labels: Vec<String> = row
            .versions
            .iter()
            .map(|&(_, ms)| when_text(ms, self.now, cx).to_string())
            .collect();
        let version_open = self.open.as_deref() == Some(anchor_key.as_str());
        let version = combo_box(("autosave-version", index), 116.0, version_open, cx)
            .child(self.anchor(anchor_key.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(version_label),
            )
            .child(chevron(cx))
            .on_click(move |_, window, cx| {
                let _ = w.update(cx, |this, cx| {
                    let key = cycle.key.clone();
                    let selected = this.version.get(&key).copied().unwrap_or(0);
                    this.choose(
                        &anchor_key,
                        labels.clone(),
                        selected,
                        window,
                        cx,
                        move |this, i, _| {
                            this.version.insert(key, i);
                        },
                    );
                });
            });
        let w = weak.clone();
        let raised_hover = over(p.raised, p.hover);
        let open_button = div()
            .id(("autosave-open", index))
            .min_w(px(80.0))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(p.raised)
            .border_1()
            .border_color(p.control)
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_pointer()
            .hover(move |s| s.bg(raised_hover))
            .child(tr(cx, "session-open-copy"))
            .on_click(move |_, window, cx| {
                let _ = w.update(cx, |this, cx| this.open_copy(&open, window, cx));
            });
        let mut delete_button = div()
            .id(("autosave-delete", index))
            .size(px(ThemeMetrics::CONTROL_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ThemeMetrics::RADIUS));
        if !legacy {
            delete_button = delete_button
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.remove(&delete, cx));
                });
        }
        let glyph_colour = if legacy { p.raw_muted } else { p.raw_text };
        if let Some(glyph) = icon("delete", 16.0, glyph_colour, p.raw_accent, window, cx) {
            delete_button = delete_button.child(glyph);
        }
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
                            .text_size(px(12.0))
                            .text_color(p.muted)
                            .text_ellipsis_middle()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(never, |s| s.italic())
                            .child(path),
                    ),
            )
            .child(
                div()
                    .w(px(110.0))
                    .child(when_text(row.when_ms, self.now, cx)),
            )
            .child(version)
            .child(open_button)
            .child(delete_button)
            .into_any_element()
    }

    fn table(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
            .text_size(px(12.0))
            .text_color(p.muted)
            .child(div().flex_1().child(tr(cx, "session-document")))
            .child(div().w(px(110.0)).child(tr(cx, "session-saved")))
            .child(div().w(px(236.0)).child(tr(cx, "session-version")));
        let mut list = div()
            .id("autosaves-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        if shown.is_empty() {
            let empty = if self.entries.is_empty() {
                "session-there-are-no-autosaves"
            } else {
                "session-no-matching-autosaves"
            };
            list = list
                .items_center()
                .justify_center()
                .child(div().text_color(p.muted).child(tr(cx, empty)));
        }
        for (index, row) in shown.iter().enumerate() {
            list = list.child(self.row(index, row, cx, window));
        }
        field_box(cx)
            .flex_1()
            .min_h(px(if self.entries.is_empty() { 76.0 } else { 160.0 }))
            .flex()
            .flex_col()
            .child(header)
            .child(list)
            .into_any_element()
    }

    fn controls(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let weak = cx.entity().downgrade();
        let items: Vec<String> = RANGES.iter().map(|id| tr(cx, id).to_string()).collect();
        let open = self.open.as_deref() == Some("range");
        let range = combo_box("autosaves-range", 150.0, open, cx)
            .child(self.anchor("range".into()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(tr(cx, RANGES[self.range])),
            )
            .child(chevron(cx))
            .on_click(move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let selected = this.range;
                    this.choose(
                        "range",
                        items.clone(),
                        selected,
                        window,
                        cx,
                        |this, i, _| {
                            this.range = i;
                        },
                    );
                });
            });
        let before = (self.range == BEFORE).then(|| {
            div()
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .min_w(px(112.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .border_1()
                .border_color(p.line)
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(p.field)
                .child(short_date(&local(self.before)))
        });
        div()
            .mt(px(4.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(300.0))
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .child(self.search.clone()),
            )
            .child(div().ml(px(8.0)).child(tr(cx, "session-saved")))
            .child(range)
            .children(before)
            .into_any_element()
    }

    fn delete_older_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chosen = self.older?;
        let p = palette(cx);
        let count = self.older_count();
        let mut presets = div().flex().items_center().gap(px(6.0));
        for (index, label) in OLDER.iter().enumerate() {
            let weak = cx.entity().downgrade();
            let on = index == chosen;
            presets = presets.child(
                div()
                    .id(("autosaves-older", index))
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(if on { p.accent } else { p.line })
                    .rounded(px(ThemeMetrics::RADIUS))
                    .when(on, |s| s.bg(p.accent.opacity(0.3)))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(tr(cx, label))
                    .on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.older = Some(index);
                            cx.notify();
                        });
                    }),
            );
        }
        let label = if count == 1 {
            tr(cx, "session-delete-1-autosave")
        } else {
            tr_count(cx, "session-delete-autosaves", count as i64, &[])
        };
        let weak = cx.entity().downgrade();
        let danger = p.danger;
        let mut delete = div()
            .id("autosaves-delete-older-now")
            .min_w(px(80.0))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1();
        delete = if count > 0 {
            delete
                .border_color(danger)
                .text_color(danger)
                .bg(p.raised)
                .cursor_pointer()
                .hover(move |s| s.bg(danger.opacity(0.12)))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.delete_older(cx));
                })
        } else {
            delete.border_color(p.line).text_color(p.disabled)
        };
        Some(
            div()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .border_1()
                .border_color(p.line)
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(p.raised)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr(cx, "session-delete-autosaves-saved-before")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(presets)
                        .child(div().flex_1())
                        .child(delete.child(label)),
                )
                .into_any_element(),
        )
    }
}

impl Render for AutosavesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut body = vec![self.controls(window, cx), self.table(window, cx)];
        body.push(
            div()
                .text_color(p.muted)
                .child(tr(cx, "session-each-opens-as-a-new-4d25337b"))
                .into_any_element(),
        );
        if let Some(panel) = self.delete_older_panel(cx) {
            body.push(panel);
        }
        let weak = cx.entity().downgrade();
        let showing = self.older.is_some();
        let older_label = tr(cx, "session-delete-older-than");
        let mut older = super::dialog_window::icon_text_button(
            "autosaves-delete-older",
            "delete",
            older_label,
            true,
            window,
            cx,
            move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.older = if this.older.is_some() { None } else { Some(1) };
                    cx.notify();
                });
            },
        );
        if showing {
            older = older.bg(p.accent.opacity(0.3));
        }
        let close_label = tr(cx, "session-close");
        let chrome = DialogChrome {
            body,
            leading: vec![older.into_any_element()],
            buttons: vec![
                primary_button("autosaves-close", close_label, true, cx, |_, window, _| {
                    close_window(window)
                })
                .into_any_element(),
            ],
            flush: false,
        };
        dialog_chrome(
            chrome,
            &self.focus,
            cx,
            |window, _| close_window(window),
            |window, _| close_window(window),
        )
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
mod tests {
    use super::*;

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
