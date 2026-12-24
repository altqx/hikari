use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Window};
use hikari_document::{
    DocumentId, Line, LoadError, ReloadTarget, StagedOpen, load_subtitle_file_sync,
    parse_subtitle_file,
};
use hikari_hss_session::HssBinding;
use hikari_i18n::FluentArgs;
use hikari_panel_tabs::DocumentTabBar;
use hikari_settings::WindowId;
use hikari_shell::{
    BarCommand, CommandError, CommandRegistry, I18nHandle, InlineBarAction, InlineBarSeverity,
    InlineBarSpec, PushButtonKind, ToastHandle, ToastLevel, WorkspaceChanged, WorkspaceHandle,
    active_shell_window, command_dialog_host, command_window, has_unapplied_work, inline_bar_order,
    register_inline_bar_source,
};
use hikari_text_encoding::{encoding_label, reopen_encodings, suggested_encoding, utf8_from};
use hikari_workspace::OpenEntryPoint;
use serde_json::{Value, json};

use crate::background_open::{LoadedFile, load_for_tab, load_options};
use crate::background_save::{
    is_writing, once_written, target_of, was_written_since, writes_so_far,
};
use crate::drive::{ask_drive, ask_drive_for};

mod chooser;

use crate::automation_plugins::formats::{document_format, import_candidates, import_file};
use chooser::{Choice, ChoiceRow};

const RELOAD: &str = "app.file_bars.reload";
const KEEP_MINE: &str = "app.file_bars.keep_mine";
const REOPEN_ENCODING: &str = "app.file_bars.reopen_encoding";
const CHOOSE_ENCODING: &str = "app.file_bars.choose_encoding";
const DISMISS_ENCODING: &str = "app.file_bars.dismiss_encoding";
const CHANGED_ON_DISK: &str = "documents.changed_on_disk";
const RELOAD_TITLE: &str = "documents-reload-subtitles";
const COULD_NOT_RELOAD: &str = "documents-could-not-reload-the-subtitles";
const ACCEPT_PATIENCE: Duration = Duration::from_secs(5);
const ACCEPT_FILE_ON_DISK: &str = "documents.accept_file_on_disk";

/// qt-final's disk-change and encoding bars over the real workspace: the file each tab was
/// read from, whether another program changed it since, and a non-UTF-8 encoding it looks like.
#[derive(Default)]
struct FileBars {
    read_at: HashMap<DocumentId, Option<SystemTime>>,
    changed: BTreeSet<DocumentId>,
    removed: BTreeSet<DocumentId>,
    /// Tabs whose file Git removed, with the revision that was saved in it.
    removed_by_git: HashMap<DocumentId, u64>,
    encodings: HashMap<DocumentId, String>,
    /// Tabs whose file is being read again, each with the read that waits for it.
    reading: HashMap<DocumentId, Option<WaitingRead>>,
}

impl Global for FileBars {}

impl FileBars {
    fn shown(&self) -> (BTreeSet<DocumentId>, HashMap<DocumentId, String>) {
        (self.changed.clone(), self.encodings.clone())
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn tr_args(id: &str, args: &[(&str, &str)], cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, *value);
    }
    cx.global::<I18nHandle>().0.read(cx).format(id, &fluent)
}

fn warn(title: &str, body: &str, cx: &mut App) {
    let message = format!("{}\n{}", tr(title, cx), tr(body, cx));
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |t, cx| t.push(ToastLevel::Warning, message, None, cx));
    }
}

fn shown_in(window: WindowId, cx: &App) -> Option<(DocumentId, PathBuf)> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let id = ws.active_in(window)?;
    Some((id, ws.destination(id)?.to_path_buf()))
}

fn target(window: Option<&Window>, cx: &mut App) -> Option<(DocumentId, PathBuf)> {
    shown_in(command_window(window, cx)?, cx)
}

fn is_dirty(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session(id, cx).map(|s| s.is_dirty()))
        .unwrap_or(false)
}

fn file_title(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn update_bars<R>(cx: &mut App, change: impl FnOnce(&mut FileBars) -> R) -> R {
    let bars = cx.global_mut::<FileBars>();
    let before = bars.shown();
    let result = change(bars);
    if bars.shown() != before {
        crate::banners::changed(cx);
    }
    result
}

fn record_file_time(id: DocumentId, path: &Path, cx: &mut App) {
    target_of(path, cx);
    let time = ask_drive(path, mtime, cx).flatten();
    record_time(id, time, cx);
}

fn record_time(id: DocumentId, mtime: Option<SystemTime>, cx: &mut App) {
    update_bars(cx, |bars| {
        bars.read_at.insert(id, mtime);
        bars.changed.remove(&id);
        bars.removed.remove(&id);
        bars.removed_by_git.remove(&id);
    });
}

fn remember(id: DocumentId, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let ws = ws.read(cx);
    let (Some(bytes), Some(path)) = (ws.known_bytes(id), ws.destination(id)) else {
        return;
    };
    let path = path.to_path_buf();
    let always_utf8 = ws
        .session(id, cx)
        .is_some_and(|session| session.document().parts().native.is_some());
    let is_text = document_format(id, cx).is_none();
    let suggestion = suggested_encoding(bytes).filter(|_| is_text && !always_utf8);
    update_bars(cx, |bars| match suggestion {
        Some(name) => bars.encodings.insert(id, name),
        None => bars.encodings.remove(&id),
    });
    record_file_time(id, &path, cx);
}

fn on_workspace(change: &WorkspaceChanged, cx: &mut App) {
    match change {
        WorkspaceChanged::Opened(id) => remember(*id, cx),
        WorkspaceChanged::Closed(id) => update_bars(cx, |bars| {
            bars.read_at.remove(id);
            bars.changed.remove(id);
            bars.removed.remove(id);
            bars.removed_by_git.remove(id);
            bars.encodings.remove(id);
            bars.reading.remove(id);
        }),
        WorkspaceChanged::Reference(Some(id)) => {
            if !cx.global::<FileBars>().read_at.contains_key(id) {
                remember(*id, cx);
            }
        }
        WorkspaceChanged::Activated(_) => check_external_change(cx),
        WorkspaceChanged::Reference(None)
        | WorkspaceChanged::Saved(_)
        | WorkspaceChanged::Replaced { .. }
        | WorkspaceChanged::TabLabelsChanged => {}
    }
}

fn mark_unsaved(id: DocumentId, cx: &mut App) {
    if let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id))
    {
        session.update(cx, |doc, cx| doc.update_session(cx, |s| s.mark_unsaved()));
    }
}

/// Qt's `checkExternalChange`: run when the window becomes active and when a tab is shown.
pub fn check_external_change(cx: &mut App) {
    if !cx.has_global::<FileBars>() {
        return;
    }
    let Some((id, path)) = shown_in(active_shell_window(cx), cx) else {
        return;
    };
    crate::lifecycle::hss_bars::check_changed_includes(id, cx);
    let Some(&known) = cx.global::<FileBars>().read_at.get(&id) else {
        return;
    };
    if is_writing(&path, cx) {
        return;
    }
    let look = move |path: &Path| {
        let time = mtime(path);
        let bytes = (time != known).then(|| fs::read(path).ok()).flatten();
        (path.exists(), time, bytes)
    };
    let Some((exists, time, bytes)) = ask_drive(&path, look, cx) else {
        return;
    };
    if !exists {
        if update_bars(cx, |bars| bars.removed.insert(id)) {
            mark_unsaved(id, cx);
        }
        return;
    }
    update_bars(cx, |bars| bars.removed.remove(&id));
    if is_only_removed_by_git(id, cx) {
        reload_changed(vec![id], cx);
        return;
    }
    let Some(bytes) = bytes else {
        return;
    };
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    if ws.known_bytes(id) == Some(bytes.as_slice()) {
        record_time(id, time, cx);
    } else if update_bars(cx, |bars| bars.changed.insert(id))
        && is_read_only_hss(id, cx)
        && !has_unsaved_work(id, cx)
    {
        reload_changed(vec![id], cx);
    }
}

/// Whether the tab holds a `.hss` that is read-only, so that only another program can repair it.
fn is_read_only_hss(id: DocumentId, cx: &App) -> bool {
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    let hss = ws.session(id, cx).map(|session| session.document());
    hss.and_then(HssBinding::of)
        .is_some_and(|hss| !hss.read_only().is_empty())
}

fn severity(dirty: bool) -> InlineBarSeverity {
    if dirty {
        InlineBarSeverity::Warning
    } else {
        InlineBarSeverity::Info
    }
}

fn disk_change_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some((id, path)) = shown_in(window, cx) else {
        return Vec::new();
    };
    if !changed_on_disk(id, cx) {
        return Vec::new();
    }
    let dirty = is_dirty(id, cx);
    let text = tr_args(
        if dirty {
            "documents-was-changed-by-another-program-e08f708e"
        } else {
            "documents-was-changed-by-another-program-99e9c497"
        },
        &[("arg1", &file_title(&path))],
        cx,
    );
    let reload = InlineBarAction {
        icon_role: Some("refresh".into()),
        label: tr("documents-reload", cx),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(RELOAD),
    };
    let compare = InlineBarAction {
        icon_role: Some("compare".into()),
        label: tr("documents-compare", cx),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(crate::comparison::COMPARE_WITH_FILE_ON_DISK),
    };
    let keep_mine = InlineBarAction {
        icon_role: None,
        label: tr("documents-keep-mine", cx),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(KEEP_MINE),
    };
    let is_text = document_format(id, cx).is_none();
    let actions = [Some(reload), is_text.then_some(compare), Some(keep_mine)];
    vec![InlineBarSpec {
        key: "disk-change-bar".into(),
        severity: severity(dirty),
        icon_role: None,
        text,
        progress: None,
        actions: actions.into_iter().flatten().collect(),
        close: None,
    }]
}

fn encoding_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    if !DocumentTabBar::shown(window, cx) {
        return Vec::new();
    }
    let Some((id, path)) = shown_in(window, cx) else {
        return Vec::new();
    };
    let Some(name) = cx.global::<FileBars>().encodings.get(&id) else {
        return Vec::new();
    };
    let label = encoding_label(name);
    let dirty = is_dirty(id, cx);
    let text = tr_args(
        if dirty {
            "documents-looks-like-not-utf-8-75dc42f0"
        } else {
            "documents-looks-like-not-utf-8-92d3c14c"
        },
        &[("arg1", &file_title(&path)), ("arg2", &label)],
        cx,
    );
    vec![InlineBarSpec {
        key: "encoding-bar".into(),
        severity: severity(dirty),
        icon_role: None,
        text,
        progress: None,
        actions: vec![
            InlineBarAction {
                icon_role: Some("refresh".into()),
                label: tr_args("documents-reopen-as", &[("arg1", &label)], cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::with_args(REOPEN_ENCODING, json!({ "encoding": name })),
            },
            InlineBarAction {
                icon_role: None,
                label: tr("documents-other-encoding", cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::new(CHOOSE_ENCODING),
            },
        ],
        close: Some(BarCommand::new(DISMISS_ENCODING)),
    }]
}

fn reload_target(id: DocumentId, cx: &App) -> Option<ReloadTarget> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    Some(ReloadTarget {
        document: id,
        expected_generation: ws.generation(id),
        expected_revision: ws.session(id, cx)?.revision(),
    })
}

fn reload(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    if let Some((id, _)) = target(window, cx) {
        read_again(id, ReadAs::Before, cx);
    }
    Ok(Value::Null)
}

enum ReadAs {
    Before,
    Encoding(String),
}

struct WaitingRead {
    read_as: ReadAs,
    before: BeforeReading,
}

/// What a tab held when its file was asked to be read again.
struct BeforeReading {
    id: DocumentId,
    target: ReloadTarget,
    draft: Option<Line>,
    has_unapplied_work: bool,
    writes: u64,
}

impl BeforeReading {
    fn of(id: DocumentId, cx: &App) -> Option<Self> {
        Some(Self {
            id,
            target: reload_target(id, cx)?,
            draft: draft_record(id, cx),
            has_unapplied_work: has_unapplied_work(id, cx),
            writes: writes_so_far(cx),
        })
    }

    fn was_edited_or_saved(&self, cx: &mut App) -> bool {
        reload_target(self.id, cx) != Some(self.target)
            || draft_record(self.id, cx) != self.draft
            || has_unapplied_work(self.id, cx) != self.has_unapplied_work
            || was_saved_since(self.id, self.writes, cx)
    }
}

fn draft_record(id: DocumentId, cx: &App) -> Option<Line> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    ws.session(id, cx)?.draft_record()
}

/// Reads the tab's file again in the background. While one read of it runs, the last one asked for waits.
fn read_again(id: DocumentId, read_as: ReadAs, cx: &mut App) {
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    let path = ws.destination(id).map(Path::to_path_buf);
    let (Some(path), Some(mut before)) = (path, BeforeReading::of(id, cx)) else {
        return;
    };
    let from = path.clone();
    let read = move |cx: &mut App| {
        before.writes = writes_so_far(cx);
        let reading = &mut cx.global_mut::<FileBars>().reading;
        if let Some(waiting) = reading.get_mut(&id) {
            *waiting = Some(WaitingRead { read_as, before });
            return;
        }
        reading.insert(id, None);
        match read_as {
            ReadAs::Before => read_as_before(path, before, cx),
            ReadAs::Encoding(encoding) => read_with_encoding(encoding, path, before, cx),
        }
    };
    once_written(&from, read, cx);
}

/// Starts the read that waits, unless the tab changed since that was asked for. Runs before the
/// ended read is shown. Gives false for a tab that closed meanwhile.
fn end_reading(id: DocumentId, cx: &mut App) -> bool {
    let waiting = cx.global_mut::<FileBars>().reading.remove(&id).flatten();
    if let Some(WaitingRead { read_as, before }) = waiting
        && !before.was_edited_or_saved(cx)
    {
        cx.defer(move |cx| read_again(id, read_as, cx));
    }
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    ws.session(id, cx).is_some()
}

fn read_as_before(path: PathBuf, before: BeforeReading, cx: &mut App) {
    let target = before.target;
    let show = move |file: LoadedFile, cx: &mut App| {
        if matches!(file, LoadedFile::Cancelled) {
            cx.global_mut::<FileBars>().reading.remove(&before.id);
        }
        if !end_reading(before.id, cx) {
            return;
        }
        match file {
            LoadedFile::Staged(staged) => {
                let replaces = Some(target);
                show_read(
                    StagedOpen {
                        replaces,
                        ..*staged
                    },
                    &before,
                    RELOAD_TITLE,
                    cx,
                );
            }
            LoadedFile::Failed(_) => warn(RELOAD_TITLE, COULD_NOT_RELOAD, cx),
            LoadedFile::Cancelled => {}
        }
    };
    if document_format(target.document, cx).is_some() {
        let candidates = import_candidates(&path, cx);
        let show = move |file: Result<_, _>, cx: &mut App| show(file.into(), cx);
        import_file(path, candidates, None, Box::new(show), cx);
    } else {
        load_for_tab(path, OpenEntryPoint::ChangedOnDiskReload, target, show, cx);
    }
}

/// Puts the file in its tab, unless that changed while the file was read. Gives false when it didn't.
fn show_read(staged: StagedOpen, before: &BeforeReading, title: &str, cx: &mut App) -> bool {
    let shown = if before.was_edited_or_saved(cx) {
        Err(LoadError::StaleTarget)
    } else {
        show_in_its_tab(staged, cx)
    };
    match shown {
        Ok(id) => {
            remember(id, cx);
            return true;
        }
        Err(LoadError::StaleTarget) => {
            warn(title, "documents-the-subtitles-changed-while-reloading", cx)
        }
        Err(_) => warn(title, COULD_NOT_RELOAD, cx),
    }
    false
}

/// Leaves the tab its window shows in front, if the user went to another one meanwhile.
fn show_in_its_tab(staged: StagedOpen, cx: &mut App) -> Result<DocumentId, LoadError> {
    let ws = cx.global::<WorkspaceHandle>().0.clone();
    ws.update(cx, |ws, cx| {
        let id = staged.replaces.map(|target| target.document);
        if id.is_some() && id == ws.active_document() {
            ws.activate_staged(staged, cx)
        } else {
            ws.reload_in_place(staged, cx)
        }
    })
}

/// Whether the tab has changes that are nowhere else. A tab whose file Git removed has none.
pub fn has_unsaved_work(id: DocumentId, cx: &App) -> bool {
    has_unapplied_work(id, cx) || (is_dirty(id, cx) && !is_only_removed_by_git(id, cx))
}

fn is_only_removed_by_git(id: DocumentId, cx: &App) -> bool {
    let bars = cx.try_global::<FileBars>();
    let Some(saved) = bars.and_then(|bars| bars.removed_by_git.get(&id)) else {
        return false;
    };
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    ws.session(id, cx)
        .is_some_and(|session| session.revision() == *saved && session.draft_line().is_none())
}

/// Takes note that Git removed the files of `documents`, for example because another branch
/// doesn't have them.
pub fn note_removed_by_git(documents: Vec<DocumentId>, cx: &mut App) {
    for id in documents {
        let ws = cx.global::<WorkspaceHandle>().0.read(cx);
        let Some(revision) = ws.session(id, cx).map(|session| session.revision()) else {
            continue;
        };
        if has_unsaved_work(id, cx) {
            continue;
        }
        update_bars(cx, |bars| {
            bars.removed.insert(id);
            bars.removed_by_git.insert(id, revision);
        });
        mark_unsaved(id, cx);
    }
}

fn was_saved_since(id: DocumentId, writes: u64, cx: &mut App) -> bool {
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    let file = ws.destination(id).map(Path::to_path_buf);
    file.is_some_and(|file| was_written_since(&file, writes, cx))
}

/// Reads `documents` again in the background if their files changed, without asking. One with
/// unsaved changes keeps them and gets the disk-change bar when it is shown.
pub fn reload_changed(documents: Vec<DocumentId>, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let reads: Vec<(PathBuf, Option<Vec<u8>>, ReloadTarget)> = documents
        .iter()
        .copied()
        .filter(|&id| !has_unsaved_work(id, cx))
        .filter_map(|id| {
            let read = ws.read(cx);
            let path = read.destination(id)?.to_path_buf();
            let known = read.known_bytes(id)?.to_vec();
            let known = (!is_only_removed_by_git(id, cx)).then_some(known);
            Some((path, known, reload_target(id, cx)?))
        })
        .collect();
    let writes = writes_so_far(cx);
    let load = cx.background_spawn(async move {
        let changed = reads.into_iter().filter(|(path, known, _)| {
            fs::read(path).is_ok_and(|now| known.as_ref() != Some(&now))
        });
        let load = |(path, _, target): (PathBuf, _, _)| {
            load_subtitle_file_sync(&path, Some(target), &load_options()).ok()
        };
        changed.filter_map(load).collect::<Vec<StagedOpen>>()
    });
    cx.spawn(async move |cx| {
        let loaded = load.await;
        cx.update(|cx| {
            for staged in loaded {
                let document = staged.replaces.map(|target| target.document);
                if document
                    .is_none_or(|id| has_unsaved_work(id, cx) || was_saved_since(id, writes, cx))
                {
                    continue;
                }
                if let Ok(id) = ws.update(cx, |ws, cx| ws.reload_in_place(staged, cx)) {
                    remember(id, cx);
                }
            }
            for id in documents {
                forget_what_came_back(id, cx);
            }
            check_external_change(cx);
        });
    })
    .detach();
}

/// Leaves a tab unsaved whose file is there again but couldn't be read.
fn forget_what_came_back(id: DocumentId, cx: &mut App) {
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    let file = ws.destination(id).map(Path::to_path_buf);
    if file.is_some_and(|file| ask_drive(&file, Path::exists, cx) == Some(true)) {
        update_bars(cx, |bars| bars.removed_by_git.remove(&id));
    }
}

/// Compares the tab's file with what the tab read or saved last, and shows the disk-change bar when it differs. A missing
/// file differs too, without the bar. While the drive doesn't answer, what was seen last counts.
pub fn differs_on_disk(id: DocumentId, cx: &mut App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return false;
    };
    let Some(path) = ws.destination(id).map(Path::to_path_buf) else {
        return false;
    };
    if is_writing(&path, cx) {
        return false;
    }
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    if ws.known_bytes(id).is_none() {
        return false;
    }
    let Some(on_disk) = ask_drive(&path, |path| fs::read(path).ok(), cx) else {
        return changed_on_disk(id, cx);
    };
    let ws = cx.global::<WorkspaceHandle>().0.read(cx);
    let differs = on_disk.as_deref() != ws.known_bytes(id);
    if differs && on_disk.is_some() {
        found_changed(id, cx);
    }
    differs
}

/// Shows the disk-change bar for the tab's file.
pub fn found_changed(id: DocumentId, cx: &mut App) {
    if cx.has_global::<FileBars>() {
        update_bars(cx, |bars| bars.changed.insert(id));
    }
}

/// `written_at` is the file's time right after the save wrote it.
pub fn saved(id: DocumentId, written_at: Option<SystemTime>, cx: &mut App) {
    if cx.has_global::<FileBars>() {
        record_time(id, written_at, cx);
    }
    crate::lifecycle::hss_bars::refresh_includes_after_save(id, cx);
}

/// Qt's `changedOnDisk[id]`: another program changed the file since the tab read or saved it.
pub fn changed_on_disk(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<FileBars>()
        .is_some_and(|bars| bars.changed.contains(&id))
}

/// Qt's `acceptFileOnDisk` + `endDiskChange`: takes the file as it is now as the tab's baseline,
/// so the next save writes over it. Returns `false` when the file can't be read.
pub fn accept_file_on_disk(id: DocumentId, cx: &mut App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let Some(path) = ws.read(cx).destination(id).map(Path::to_path_buf) else {
        return false;
    };
    let Some(Ok(bytes)) = ask_drive_for(ACCEPT_PATIENCE, &path, |path| fs::read(path), cx) else {
        return false;
    };
    ws.update(cx, |ws, _| ws.set_known_bytes(id, bytes));
    record_file_time(id, &path, cx);
    true
}

fn document_arg(args: &Value) -> Result<DocumentId, CommandError> {
    args["document"]
        .as_u64()
        .map(DocumentId)
        .ok_or_else(|| CommandError::Execution("missing \"document\"".into()))
}

fn keep_mine(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let Some((id, _)) = target(window, cx) else {
        return Ok(Value::Null);
    };
    if !accept_file_on_disk(id, cx) {
        warn("documents-keep-mine", "editor-the-file-changed-on-disk", cx);
    }
    Ok(Value::Null)
}

/// Qt's `reopenWithEncoding`: read the file again as `encoding`; the tab then saves as UTF-8.
fn reopen_with_encoding(
    encoding: &str,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let Some((id, _)) = target(window, cx) else {
        return Ok(Value::Null);
    };
    read_again(id, ReadAs::Encoding(encoding.to_owned()), cx);
    Ok(Value::Null)
}

fn read_with_encoding(encoding: String, path: PathBuf, before: BeforeReading, cx: &mut App) {
    const TITLE: &str = "documents-reopen-with-encoding";
    let target = before.target;
    let from = path.clone();
    let read = cx.background_spawn(async move {
        let raw = fs::read(&path).map_err(|_| COULD_NOT_RELOAD)?;
        let utf8 = utf8_from(&raw, &encoding).ok_or("documents-the-file-is-not-text-9da21eb4")?;
        let loaded =
            parse_subtitle_file(&utf8, &path, &load_options()).map_err(|_| COULD_NOT_RELOAD)?;
        Ok::<_, &str>(StagedOpen {
            path,
            loaded,
            file_bytes: raw,
            replaces: Some(target),
        })
    });
    cx.spawn(async move |cx| {
        let read = read.await;
        cx.update(|cx| {
            let id = before.id;
            if !end_reading(id, cx) {
                return;
            }
            let staged = match read {
                Ok(staged) => staged,
                Err(problem) => {
                    warn(TITLE, problem, cx);
                    return;
                }
            };
            if show_read(staged, &before, TITLE, cx) {
                mark_unsaved(id, cx);
                record_file_time(id, &from, cx);
                update_bars(cx, |bars| bars.encodings.remove(&id));
            }
        });
    })
    .detach();
}

/// Qt's `chooseReopenEncoding`: the detected encoding first, then the rest, in a list dialog.
pub(crate) fn choose_encoding(window: &mut Window, cx: &mut App) {
    let Some((id, _)) = target(Some(window), cx) else {
        return;
    };
    let Some(dialogs) = command_dialog_host(Some(window), cx) else {
        return;
    };
    let suggested = cx.global::<FileBars>().encodings.get(&id).and_then(|name| {
        reopen_encodings()
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    });
    let encodings: Vec<_> = suggested
        .into_iter()
        .chain(
            reopen_encodings()
                .iter()
                .filter(|e| suggested.is_none_or(|s| s.name != e.name)),
        )
        .collect();
    let detected = tr("documents-detected-8ec519ed", cx);
    let rows = encodings
        .iter()
        .enumerate()
        .map(|(i, e)| ChoiceRow {
            text: e.label.to_owned(),
            detail: if i == 0 && suggested.is_some() {
                detected.clone()
            } else {
                String::new()
            },
        })
        .collect();
    let names: Vec<String> = encodings.iter().map(|e| e.name.to_owned()).collect();
    let text = tr(
        if is_dirty(id, cx) {
            "documents-reopening-drops-the-changes-you"
        } else {
            "documents-the-file-then-saves-as"
        },
        cx,
    );
    let handle = window.window_handle();
    chooser::choose(
        dialogs,
        Choice {
            title_ftl: "documents-reopen-with-encoding",
            text,
            rows,
            accept_ftl: "documents-reopen",
        },
        move |row, cx| {
            let Some(name) = row.and_then(|row| names.get(row)) else {
                return;
            };
            let args = json!({ "encoding": name });
            let _ = handle.update(cx, |_, window, cx| {
                let _ = CommandRegistry::dispatch_global(REOPEN_ENCODING, &args, Some(window), cx);
            });
        },
        cx,
    );
}

pub fn install(cx: &mut App) {
    if cx.has_global::<FileBars>() {
        return;
    }
    cx.set_global(FileBars::default());
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&ws, |_, change: &WorkspaceChanged, cx| {
            on_workspace(change, cx)
        })
        .detach();
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(RELOAD, |_, window, cx| reload(window.as_deref(), cx));
        reg.register_handler(KEEP_MINE, |_, window, cx| keep_mine(window.as_deref(), cx));
        reg.register_handler(CHANGED_ON_DISK, |args, _, cx| {
            let id = document_arg(args)?;
            differs_on_disk(id, cx);
            Ok(json!({ "changed": changed_on_disk(id, cx) }))
        });
        reg.register_handler(ACCEPT_FILE_ON_DISK, |args, _, cx| {
            Ok(json!({ "ok": accept_file_on_disk(document_arg(args)?, cx) }))
        });
        reg.register_handler(REOPEN_ENCODING, |args, window, cx| {
            let encoding = args["encoding"].as_str().unwrap_or_default().to_owned();
            reopen_with_encoding(&encoding, window.as_deref(), cx)
        });
        reg.register_handler(CHOOSE_ENCODING, |_, window, cx| {
            if let Some(window) = window {
                choose_encoding(window, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(DISMISS_ENCODING, |_, window, cx| {
            if let Some((id, _)) = target(window.as_deref(), cx) {
                update_bars(cx, |bars| bars.encodings.remove(&id));
            }
            Ok(Value::Null)
        });
    });
    register_inline_bar_source(inline_bar_order::DISK_CHANGE, disk_change_bar, cx);
    register_inline_bar_source(inline_bar_order::ENCODING, encoding_bar, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_open::BackgroundOpenHandle;
    use crate::background_open::tests::load_in_background;
    use crate::document_commands::mixes_encodings;
    use gpui::TestAppContext;
    use hikari_document::SubtitleFormat;
    use hikari_shell::{I18nEntity, TaskPoolGlobal, WorkspaceEntity, install_shell_globals};

    fn activate(staged: StagedOpen, cx: &mut App) -> Result<DocumentId, LoadError> {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        ws.update(cx, |ws, cx| ws.activate_staged(staged, cx))
    }

    #[gpui::test]
    fn a_reload_reads_the_file_like_an_open_and_a_deleted_file_is_unsaved(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-reload-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("song.srt");
        let write = |text: &str| {
            let cue = format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
            fs::write(&path, cue).expect("subtitles");
        };
        write("first");
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
            load_in_background(1, cx);
        });
        let opened = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
        let id = cx.update(|cx| activate(opened, cx).expect("tab"));
        let start = |command: &str, args: Value, cx: &mut TestAppContext| {
            cx.update(|cx| CommandRegistry::dispatch_global(command, &args, None, cx))
                .expect("runs");
        };
        let finish = |cx: &mut TestAppContext| {
            while !cx.update(|cx| cx.global::<FileBars>().reading.is_empty()) {
                cx.run_until_parked();
                cx.update(|cx| {
                    cx.global::<TaskPoolGlobal>().0.wait_idle();
                    let service = cx.global::<BackgroundOpenHandle>().0.clone();
                    service.update(cx, |service, cx| service.poll(cx));
                });
            }
        };
        let run = |command: &str, args: Value, cx: &mut TestAppContext| {
            start(command, args, cx);
            finish(cx);
        };
        let shown = |cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let session = ws.session(id, cx).expect("session");
                let document = session.document();
                let lines: Vec<_> = document
                    .lines()
                    .map(|l| (l.start.value, l.end.value, l.text.to_vec()))
                    .collect();
                (document.parts().format, lines, session.is_dirty())
            })
        };
        let (format, before, _) = shown(cx);
        assert_eq!((format, before.len()), (SubtitleFormat::Srt, 1));

        let set_time = |seconds| {
            let file = fs::File::options().write(true).open(&path).expect("file");
            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            file.set_modified(time).expect("time");
        };
        let noticed = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                check_external_change(cx);
                changed_on_disk(id, cx)
            })
        };
        set_time(1);
        assert!(!noticed(cx));
        write("second");
        set_time(2);
        assert!(noticed(cx));
        assert!(cx.update(|cx| accept_file_on_disk(id, cx)));
        set_time(3);
        assert!(!noticed(cx));
        write("third");
        set_time(4);
        assert!(noticed(cx));
        run(RELOAD, Value::Null, cx);
        let (format, lines, dirty) = shown(cx);
        assert_eq!((format, dirty), (SubtitleFormat::Srt, false));
        let expected = vec![(before[0].0, before[0].1, b"third".to_vec())];
        assert_eq!(lines, expected);

        write("read too late");
        let session = ws.read_with(cx, |ws, _| ws.session_entity(id).expect("session"));
        for (reloads, text) in [(1, "typed"), (2, "typed after the second")] {
            for _ in 0..reloads {
                start(RELOAD, Value::Null, cx);
            }
            session.update(cx, |session, cx| {
                let line = session.document().lines().next().expect("line").id;
                assert!(session.edit_draft_text(line, text.into(), cx));
            });
            finish(cx);
            let kept = session.read_with(cx, |session, _| session.draft_text().map(<[u8]>::to_vec));
            assert_eq!(kept.as_deref(), Some(text.as_bytes()));
        }

        start(RELOAD, Value::Null, cx);
        write("third");
        run(RELOAD, Value::Null, cx);
        assert_eq!(shown(cx), (SubtitleFormat::Srt, expected.clone(), false));

        fs::remove_file(&path).expect("deletes");
        cx.update(check_external_change);
        assert_eq!(shown(cx), (SubtitleFormat::Srt, expected, true));

        write("fourth");
        run(REOPEN_ENCODING, json!({ "encoding": "windows-1252" }), cx);
        let (format, lines, _) = shown(cx);
        assert_eq!(format, SubtitleFormat::Srt);
        assert_eq!(lines, [(before[0].0, before[0].1, b"fourth".to_vec())]);

        let imports: [(&str, &[u8], &str); 2] = [
            (
                "song.lrc",
                b"[00:01.00]\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x90\xa2\x8a\x45\n",
                "こんにちは世界",
            ),
            (
                "clip.ytt",
                br#"<timedtext format="3"><body><p t="1000" d="2000">Hello</p></body></timedtext>"#,
                "Hello",
            ),
        ];
        for (name, bytes, text) in imports {
            let path = folder.join(name);
            fs::write(&path, bytes).expect("import");
            let opened = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
            let id = cx.update(|cx| activate(opened, cx).expect("tab"));
            let first_line = |cx: &mut TestAppContext| {
                ws.read_with(cx, |ws, cx| {
                    let session = ws.session(id, cx).expect("session");
                    let line = session.document().lines().next().expect("line");
                    (session.is_dirty(), line.text.to_vec())
                })
            };
            let (dirty, before) = first_line(cx);
            assert!(dirty && String::from_utf8_lossy(&before).contains(text));
            ws.update(cx, |ws, cx| ws.set_destination(id, Some(path), cx));
            run(RELOAD, Value::Null, cx);
            assert_eq!(first_line(cx), (false, before));
            run(REOPEN_ENCODING, json!({ "encoding": "Shift_JIS" }), cx);
            assert!(String::from_utf8_lossy(&first_line(cx).1).contains(text));
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn only_tabs_without_unsaved_changes_take_what_git_wrote(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-git-reload-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
        });
        let write = |name: &str, text: &str| {
            let path = folder.join(name);
            let cue = format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
            fs::write(&path, cue).expect("subtitles");
            path
        };
        let [clean, edited, edited_late, shown] =
            ["clean.srt", "edited.srt", "late.srt", "shown.srt"].map(|name| {
                let path = write(name, "main");
                let opened = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
                let id = cx.update(|cx| activate(opened, cx).expect("tab"));
                write(name, "signs");
                id
            });
        cx.update(|cx| {
            mark_unsaved(edited, cx);
            reload_changed(vec![clean, edited, edited_late], cx);
            mark_unsaved(edited_late, cx);
        });
        cx.run_until_parked();
        let text = |id: DocumentId, cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let document = ws.session(id, cx).expect("session").document();
                let line = document.lines().next().expect("line");
                String::from_utf8_lossy(&line.text).into_owned()
            })
        };
        assert_eq!(text(clean, cx), "signs");
        assert_eq!([text(edited, cx), text(edited_late, cx)], ["main", "main"]);
        assert_eq!(ws.read_with(cx, |ws, _| ws.active_document()), Some(shown));

        let is_unsaved = |cx: &mut TestAppContext| cx.update(|cx| has_unsaved_work(clean, cx));
        fs::remove_file(folder.join("clean.srt")).expect("deletes");
        cx.update(|cx| {
            note_removed_by_git(vec![clean], cx);
            reload_changed(vec![clean], cx);
        });
        cx.run_until_parked();
        assert!(cx.update(|cx| is_dirty(clean, cx)) && !is_unsaved(cx));
        write("clean.srt", "signs");
        cx.update(|cx| reload_changed(vec![clean], cx));
        cx.run_until_parked();
        assert!(!cx.update(|cx| is_dirty(clean, cx)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn an_encoding_is_never_asked_for_a_hss_file(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hk-hss-encoding-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        cx.update(|cx| {
            let ws = cx.new(|_| WorkspaceEntity::new());
            install_shell_globals(cx);
            cx.set_global(WorkspaceHandle(ws));
            install(cx);
            let utf16: Vec<u8> =
                "\u{feff}HikariSub Source 1\n\n@k3m5x2qa 1 2\nstyle: Default\n> One\n"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect();
            let mut open = |name: &str| {
                let path = folder.join(name);
                fs::write(&path, &utf16).expect("writes");
                let staged = load_subtitle_file_sync(&path, None, &load_options());
                let id = activate(staged.expect("opens"), cx).expect("tab");
                remember(id, cx);
                let suggested = cx.global::<FileBars>().encodings.contains_key(&id);
                (suggested, mixes_encodings(id, cx))
            };
            assert_eq!(open("one.hss"), (false, false));
            assert!(open("one.ass").0);
        });
        let _ = fs::remove_dir_all(&folder);
    }
}
