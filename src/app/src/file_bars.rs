use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Window};
use hikari_ai_ui::AiReviewHub;
use hikari_document::{DocumentId, Line, LoadError, ReloadTarget, StagedOpen, parse_subtitle_file};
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
    Awaited, is_writing, once_written, saving, target_of, was_written_since, writes_so_far,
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
const RELOAD_FROM_DISK: &str = "documents.reload_from_disk";
const MAX_STALE_RETRIES: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: Option<u64>,
}

struct QueuedAutoReload {
    path: PathBuf,
    stamp: FileStamp,
    bytes: Vec<u8>,
}

enum BoundedReadError {
    NotFound,
    TooLarge(FileStamp),
    Unreadable(FileStamp),
}

/// Result of reloading an open document from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadOutcome {
    Reloaded {
        document: DocumentId,
        revision: u64,
        lines: usize,
    },
    Unchanged {
        document: DocumentId,
        revision: u64,
    },
}

/// Why an explicit disk reload could not proceed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadFailure {
    NoWorkspace,
    UnknownDocument,
    NoFileOnDisk,
    UnsupportedFormat,
    Dirty,
    Saving,
    PendingReview,
    TooLarge,
    ReadFailed,
    ParseFailed,
    StaleTarget,
}

impl ReloadFailure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoWorkspace => "no_workspace",
            Self::UnknownDocument => "unknown_document",
            Self::NoFileOnDisk => "no_file_on_disk",
            Self::UnsupportedFormat => "unsupported_format",
            Self::Dirty => "dirty",
            Self::Saving => "saving",
            Self::PendingReview => "pending_review",
            Self::TooLarge => "too_large",
            Self::ReadFailed => "read_failed",
            Self::ParseFailed => "parse_failed",
            Self::StaleTarget => "stale_target",
        }
    }
}

#[derive(Default)]
struct FileBars {
    read_at: HashMap<DocumentId, FileStamp>,
    changed: BTreeSet<DocumentId>,
    removed: BTreeSet<DocumentId>,
    /// Tabs whose file Git removed, with the revision that was saved in it.
    removed_by_git: HashMap<DocumentId, u64>,
    encodings: HashMap<DocumentId, String>,
    /// Tabs whose file is being read again, each with the read that waits for it.
    reading: HashMap<DocumentId, Option<WaitingRead>>,
    auto_reloading: HashMap<DocumentId, Option<QueuedAutoReload>>,
    failed_auto_reload: HashMap<DocumentId, FileStamp>,
}

impl Global for FileBars {}

impl FileBars {
    fn shown(&self) -> (BTreeSet<DocumentId>, HashMap<DocumentId, String>) {
        (self.changed.clone(), self.encodings.clone())
    }
}

fn stamp_of_metadata(meta: &fs::Metadata) -> FileStamp {
    FileStamp {
        modified: meta.modified().ok(),
        len: Some(meta.len()),
    }
}

fn file_stamp(path: &Path) -> FileStamp {
    match fs::metadata(path) {
        Ok(meta) => stamp_of_metadata(&meta),
        Err(_) => FileStamp {
            modified: None,
            len: None,
        },
    }
}

fn read_bounded_regular_file(
    path: &Path,
    known: Option<FileStamp>,
    max_bytes: u64,
) -> Result<Option<(FileStamp, Vec<u8>)>, BoundedReadError> {
    let pre_meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(BoundedReadError::NotFound);
        }
        Err(_) => {
            return Err(BoundedReadError::Unreadable(FileStamp {
                modified: None,
                len: None,
            }));
        }
    };
    let pre_stamp = stamp_of_metadata(&pre_meta);
    if !pre_meta.is_file() {
        return Err(BoundedReadError::Unreadable(pre_stamp));
    }
    if known == Some(pre_stamp) {
        return Ok(None);
    }
    if pre_meta.len() > max_bytes {
        return Err(BoundedReadError::TooLarge(pre_stamp));
    }
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(BoundedReadError::NotFound);
        }
        Err(_) => return Err(BoundedReadError::Unreadable(pre_stamp)),
    };
    let meta = match file.metadata() {
        Ok(meta) => meta,
        Err(_) => return Err(BoundedReadError::Unreadable(pre_stamp)),
    };
    let stamp = stamp_of_metadata(&meta);
    if !meta.is_file() {
        return Err(BoundedReadError::Unreadable(stamp));
    }
    if known == Some(stamp) {
        return Ok(None);
    }
    if meta.len() > max_bytes {
        return Err(BoundedReadError::TooLarge(stamp));
    }
    let limit = max_bytes.saturating_add(1);
    let mut bytes = Vec::with_capacity(meta.len().min(max_bytes) as usize);
    if file.take(limit).read_to_end(&mut bytes).is_err() {
        return Err(BoundedReadError::Unreadable(stamp));
    }
    if bytes.len() as u64 > max_bytes {
        return Err(BoundedReadError::TooLarge(stamp));
    }
    Ok(Some((stamp, bytes)))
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
    let stamp = ask_drive(path, file_stamp, cx).unwrap_or(FileStamp {
        modified: None,
        len: None,
    });
    record_stamp(id, stamp, cx);
}

fn record_stamp(id: DocumentId, stamp: FileStamp, cx: &mut App) {
    update_bars(cx, |bars| {
        bars.read_at.insert(id, stamp);
        bars.changed.remove(&id);
        bars.removed.remove(&id);
        bars.removed_by_git.remove(&id);
        bars.failed_auto_reload.remove(&id);
    });
}

fn remember(id: DocumentId, cx: &mut App) {
    remember_with_stamp(id, None, cx);
}

fn remember_with_stamp(id: DocumentId, stamp: Option<FileStamp>, cx: &mut App) {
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
    match stamp {
        Some(stamp) => {
            target_of(&path, cx);
            record_stamp(id, stamp, cx);
        }
        None => record_file_time(id, &path, cx),
    }
}

fn after_reload(id: DocumentId, stamp: Option<FileStamp>, cx: &mut App) {
    if cx.has_global::<FileBars>() {
        remember_with_stamp(id, stamp, cx);
    }
    crate::lifecycle::hss_bars::refresh_includes_after_save(id, cx);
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
            bars.auto_reloading.remove(id);
            bars.failed_auto_reload.remove(id);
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

fn commit_document_pending_edits(id: DocumentId, cx: &mut App) {
    if let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id))
    {
        session.update(cx, |s, cx| s.commit_pending_edits(cx));
    }
}

fn is_saving_document(id: DocumentId, path: &Path, cx: &mut App) -> bool {
    is_writing(path, cx) || !saving(&Awaited::Of(vec![id]), cx).is_empty()
}

fn has_pending_ai_review(id: DocumentId, cx: &mut App) -> bool {
    let Some(hub) = AiReviewHub::global(cx) else {
        return false;
    };
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return false;
    };
    let Some(session) = ws.session(id, cx) else {
        return false;
    };
    let controller = Arc::clone(hub.read(cx).controller());
    if controller.waiting(id, session) > 0 {
        return true;
    }
    let Some(path) = ws.destination(id).map(Path::to_path_buf) else {
        return false;
    };
    let pending_paths: Vec<PathBuf> = controller.with_review(|review| {
        review
            .pending_files()
            .iter()
            .map(|file| PathBuf::from(&file.path))
            .collect()
    });
    if pending_paths.is_empty() {
        return false;
    }
    let doc_target = target_of(&path, cx);
    pending_paths
        .into_iter()
        .any(|pending| target_of(&pending, cx) == doc_target)
}

fn can_auto_reload(id: DocumentId, path: &Path, cx: &mut App) -> bool {
    !has_unsaved_work(id, cx)
        && !is_saving_document(id, path, cx)
        && !has_pending_ai_review(id, cx)
        && document_format(id, cx).is_none()
}

fn is_transient_empty(bytes: &[u8], known_bytes: Option<&[u8]>) -> bool {
    bytes.is_empty() && known_bytes.is_some_and(|known| !known.is_empty())
}

enum DiskLook {
    Removed,
    Unchanged,
    Unreadable(FileStamp),
    Bytes { stamp: FileStamp, bytes: Vec<u8> },
}

/// Checks whether the active tab's file changed on disk, auto-reloading clean eligible tabs.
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
    if is_saving_document(id, &path, cx) {
        return;
    }
    let max_bytes = load_options().max_bytes;
    let look = move |path: &Path| match read_bounded_regular_file(path, Some(known), max_bytes) {
        Ok(None) => DiskLook::Unchanged,
        Ok(Some((stamp, bytes))) => DiskLook::Bytes { stamp, bytes },
        Err(BoundedReadError::NotFound) => DiskLook::Removed,
        Err(BoundedReadError::TooLarge(stamp) | BoundedReadError::Unreadable(stamp)) => {
            DiskLook::Unreadable(stamp)
        }
    };
    let Some(seen) = ask_drive(&path, look, cx) else {
        return;
    };
    match seen {
        DiskLook::Removed => {
            if update_bars(cx, |bars| {
                bars.failed_auto_reload.remove(&id);
                bars.removed.insert(id)
            }) {
                mark_unsaved(id, cx);
            }
        }
        DiskLook::Unchanged => {
            update_bars(cx, |bars| bars.removed.remove(&id));
            if is_only_removed_by_git(id, cx) {
                reload_changed(vec![id], cx);
            }
        }
        DiskLook::Unreadable(stamp) => {
            update_bars(cx, |bars| {
                bars.removed.remove(&id);
                bars.failed_auto_reload.insert(id, stamp);
                bars.changed.insert(id);
            });
        }
        DiskLook::Bytes { stamp, bytes } => {
            update_bars(cx, |bars| bars.removed.remove(&id));
            if is_only_removed_by_git(id, cx) {
                reload_changed(vec![id], cx);
                return;
            }
            let known_bytes = cx
                .global::<WorkspaceHandle>()
                .0
                .read(cx)
                .known_bytes(id)
                .map(<[u8]>::to_vec);
            if known_bytes.as_deref() == Some(bytes.as_slice()) {
                record_stamp(id, stamp, cx);
                return;
            }
            if cx.global::<FileBars>().failed_auto_reload.get(&id) == Some(&stamp) {
                update_bars(cx, |bars| bars.changed.insert(id));
                return;
            }
            commit_document_pending_edits(id, cx);
            if !can_auto_reload(id, &path, cx) {
                update_bars(cx, |bars| bars.changed.insert(id));
                return;
            }
            if is_transient_empty(&bytes, known_bytes.as_deref()) {
                update_bars(cx, |bars| {
                    bars.failed_auto_reload.insert(id, stamp);
                    bars.changed.insert(id);
                });
                return;
            }
            auto_reload(id, path, stamp, bytes, MAX_STALE_RETRIES, cx);
        }
    }
}

fn replay_auto_reload(id: DocumentId, next: QueuedAutoReload, retries_left: u8, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    if ws.read(cx).destination(id) != Some(next.path.as_path()) {
        return;
    }
    if ws.read(cx).known_bytes(id) == Some(next.bytes.as_slice()) {
        record_stamp(id, next.stamp, cx);
        return;
    }
    commit_document_pending_edits(id, cx);
    if !can_auto_reload(id, &next.path, cx) {
        update_bars(cx, |bars| bars.changed.insert(id));
        return;
    }
    let known = ws.read(cx).known_bytes(id).map(<[u8]>::to_vec);
    if is_transient_empty(&next.bytes, known.as_deref()) {
        update_bars(cx, |bars| {
            bars.failed_auto_reload.insert(id, next.stamp);
            bars.changed.insert(id);
        });
        return;
    }
    auto_reload(id, next.path, next.stamp, next.bytes, retries_left, cx);
}

fn auto_reload(
    id: DocumentId,
    path: PathBuf,
    stamp: FileStamp,
    bytes: Vec<u8>,
    retries_left: u8,
    cx: &mut App,
) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(target) = reload_target(id, cx) else {
        return;
    };
    {
        let bars = cx.global_mut::<FileBars>();
        if bars.reading.contains_key(&id) {
            return;
        }
        if let Some(queued) = bars.auto_reloading.get_mut(&id) {
            *queued = Some(QueuedAutoReload { path, stamp, bytes });
            return;
        }
        bars.auto_reloading.insert(id, None);
    }
    let writes = writes_so_far(cx);
    let was_read_only = is_read_only_hss(id, cx);
    let parse_path = path.clone();
    let parse = cx.background_spawn(async move {
        let loaded = parse_subtitle_file(&bytes, &parse_path, &load_options()).ok()?;
        if !was_read_only
            && loaded
                .document
                .native
                .as_ref()
                .is_some_and(|native| native.format().is_read_only())
        {
            return None;
        }
        Some(StagedOpen {
            path: parse_path,
            loaded,
            file_bytes: bytes,
            replaces: Some(target),
        })
    });
    cx.spawn(async move |cx| {
        let staged = parse.await;
        cx.update(|cx| {
            let mut retry: Option<(QueuedAutoReload, u8)> = None;
            let still_open = ws.read(cx).session(id, cx).is_some();
            let same_destination = ws.read(cx).destination(id) == Some(path.as_path());
            let manual_reading = cx
                .try_global::<FileBars>()
                .is_some_and(|bars| bars.reading.contains_key(&id));
            if still_open && same_destination && !manual_reading && !was_saved_since(id, writes, cx)
            {
                commit_document_pending_edits(id, cx);
                if !can_auto_reload(id, &path, cx) {
                    update_bars(cx, |bars| bars.changed.insert(id));
                } else if let Some(staged) = staged {
                    if reload_target(id, cx) != Some(target) {
                        if retries_left > 0 {
                            retry = Some((
                                QueuedAutoReload {
                                    path: staged.path,
                                    stamp,
                                    bytes: staged.file_bytes,
                                },
                                retries_left - 1,
                            ));
                        } else {
                            update_bars(cx, |bars| bars.changed.insert(id));
                        }
                    } else {
                        match ws.update(cx, |ws, cx| ws.reload_in_place(staged, cx)) {
                            Ok(id) => after_reload(id, Some(stamp), cx),
                            Err(_) => {
                                update_bars(cx, |bars| {
                                    bars.failed_auto_reload.insert(id, stamp);
                                    bars.changed.insert(id);
                                });
                            }
                        }
                    }
                } else {
                    update_bars(cx, |bars| {
                        bars.failed_auto_reload.insert(id, stamp);
                        bars.changed.insert(id);
                    });
                }
            }
            let queued = cx
                .try_global::<FileBars>()
                .is_some()
                .then(|| cx.global_mut::<FileBars>().auto_reloading.remove(&id))
                .flatten()
                .flatten();
            if let Some(next) = queued {
                replay_auto_reload(id, next, MAX_STALE_RETRIES, cx);
            } else if let Some((next, next_retries)) = retry {
                replay_auto_reload(id, next, next_retries, cx);
            }
        });
    })
    .detach();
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
            after_reload(id, None, cx);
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
        .filter_map(|id| {
            commit_document_pending_edits(id, cx);
            if has_unsaved_work(id, cx)
                || has_pending_ai_review(id, cx)
                || document_format(id, cx).is_some()
            {
                return None;
            }
            let path = ws.read(cx).destination(id)?.to_path_buf();
            if is_saving_document(id, &path, cx) {
                return None;
            }
            let read = ws.read(cx);
            let known = read.known_bytes(id)?.to_vec();
            let known = (!is_only_removed_by_git(id, cx)).then_some(known);
            Some((path, known, reload_target(id, cx)?))
        })
        .collect();
    let writes = writes_so_far(cx);
    let options = load_options();
    let load = cx.background_spawn(async move {
        reads
            .into_iter()
            .filter_map(|(path, known, target)| {
                let (_, bytes) = read_bounded_regular_file(&path, None, options.max_bytes)
                    .ok()
                    .flatten()?;
                if known.as_ref() == Some(&bytes) {
                    return None;
                }
                let loaded = parse_subtitle_file(&bytes, &path, &options).ok()?;
                Some(StagedOpen {
                    path,
                    loaded,
                    file_bytes: bytes,
                    replaces: Some(target),
                })
            })
            .collect::<Vec<StagedOpen>>()
    });
    cx.spawn(async move |cx| {
        let loaded = load.await;
        cx.update(|cx| {
            for staged in loaded {
                let document = staged.replaces.map(|target| target.document);
                if let Some(id) = document {
                    commit_document_pending_edits(id, cx);
                }
                if document.is_none_or(|id| {
                    has_unsaved_work(id, cx)
                        || has_pending_ai_review(id, cx)
                        || was_saved_since(id, writes, cx)
                }) {
                    continue;
                }
                if let Ok(id) = ws.update(cx, |ws, cx| ws.reload_in_place(staged, cx)) {
                    after_reload(id, None, cx);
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

/// Reloads `id` from its file on disk when it has no unsaved edits, in-flight save, or pending AI review.
pub fn reload_document_from_disk(
    id: DocumentId,
    cx: &mut App,
) -> Result<ReloadOutcome, ReloadFailure> {
    reload_document_from_disk_inner(id, false, cx)
}

/// Reloads `id` from its file on disk, discarding unsaved edits when `id` has no in-flight save.
pub fn force_reload_document_from_disk(
    id: DocumentId,
    cx: &mut App,
) -> Result<ReloadOutcome, ReloadFailure> {
    reload_document_from_disk_inner(id, true, cx)
}

fn reload_document_from_disk_inner(
    id: DocumentId,
    force: bool,
    cx: &mut App,
) -> Result<ReloadOutcome, ReloadFailure> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return Err(ReloadFailure::NoWorkspace);
    };
    let (path, known_bytes) = {
        let read = ws.read(cx);
        if read.session(id, cx).is_none() {
            return Err(ReloadFailure::UnknownDocument);
        }
        let Some(path) = read.destination(id).map(Path::to_path_buf) else {
            return Err(ReloadFailure::NoFileOnDisk);
        };
        (path, read.known_bytes(id).map(<[u8]>::to_vec))
    };
    if document_format(id, cx).is_some() {
        return Err(ReloadFailure::UnsupportedFormat);
    }
    if is_saving_document(id, &path, cx) {
        return Err(ReloadFailure::Saving);
    }
    commit_document_pending_edits(id, cx);
    if !force {
        if has_unsaved_work(id, cx) {
            return Err(ReloadFailure::Dirty);
        }
        if has_pending_ai_review(id, cx) {
            return Err(ReloadFailure::PendingReview);
        }
    }
    let revision = ws
        .read(cx)
        .session(id, cx)
        .map(|session| session.revision())
        .ok_or(ReloadFailure::UnknownDocument)?;
    let target = reload_target(id, cx).ok_or(ReloadFailure::UnknownDocument)?;
    let options = load_options();
    let max_bytes = options.max_bytes;
    let read = ask_drive_for(
        ACCEPT_PATIENCE,
        &path,
        move |path| read_bounded_regular_file(path, None, max_bytes),
        cx,
    );
    let (stamp, bytes) = match read {
        Some(Ok(Some(read))) => read,
        Some(Err(BoundedReadError::TooLarge(_))) => return Err(ReloadFailure::TooLarge),
        _ => return Err(ReloadFailure::ReadFailed),
    };
    if !is_dirty(id, cx) && known_bytes.as_deref() == Some(bytes.as_slice()) {
        if cx.has_global::<FileBars>() {
            record_stamp(id, stamp, cx);
        }
        return Ok(ReloadOutcome::Unchanged {
            document: id,
            revision,
        });
    }
    let loaded =
        parse_subtitle_file(&bytes, &path, &options).map_err(|_| ReloadFailure::ParseFailed)?;
    let staged = StagedOpen {
        path,
        loaded,
        file_bytes: bytes,
        replaces: Some(target),
    };
    ws.update(cx, |ws, cx| ws.reload_in_place(staged, cx))
        .map_err(|err| match err {
            LoadError::StaleTarget => ReloadFailure::StaleTarget,
            _ => ReloadFailure::ParseFailed,
        })?;
    after_reload(id, Some(stamp), cx);
    let (revision, lines) = ws
        .read(cx)
        .session(id, cx)
        .map(|session| (session.revision(), session.document().lines().count()))
        .ok_or(ReloadFailure::UnknownDocument)?;
    Ok(ReloadOutcome::Reloaded {
        document: id,
        revision,
        lines,
    })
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
        let len = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
            ws.0.read(cx)
                .known_bytes(id)
                .map(|bytes| bytes.len() as u64)
        });
        record_stamp(
            id,
            FileStamp {
                modified: written_at,
                len,
            },
            cx,
        );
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
        reg.register_handler(RELOAD_FROM_DISK, |args, _, cx| {
            let id = document_arg(args)?;
            let force = args["force"].as_bool().unwrap_or(false);
            let outcome = if force {
                force_reload_document_from_disk(id, cx)
            } else {
                reload_document_from_disk(id, cx)
            };
            match outcome {
                Ok(ReloadOutcome::Reloaded {
                    document,
                    revision,
                    lines,
                }) => Ok(json!({
                    "reloaded": true,
                    "document": document.0,
                    "revision": revision,
                    "lines": lines,
                })),
                Ok(ReloadOutcome::Unchanged { document, revision }) => Ok(json!({
                    "reloaded": false,
                    "document": document.0,
                    "revision": revision,
                })),
                Err(reason) => Err(CommandError::Execution(reason.code().into())),
            }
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
    use hikari_document::{SubtitleFormat, load_subtitle_file_sync};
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
        write("auto-reloaded");
        set_time(2);
        assert!(!noticed(cx));
        cx.run_until_parked();
        assert_eq!(
            shown(cx),
            (
                SubtitleFormat::Srt,
                vec![(before[0].0, before[0].1, b"auto-reloaded".to_vec())],
                false,
            )
        );
        cx.update(|cx| mark_unsaved(id, cx));
        write("second");
        set_time(3);
        assert!(noticed(cx));
        assert!(cx.update(|cx| accept_file_on_disk(id, cx)));
        set_time(4);
        assert!(!noticed(cx));
        write("third");
        set_time(5);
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

    #[gpui::test]
    fn clean_open_tab_auto_reloads_and_refreshes_host_hss_includes(cx: &mut TestAppContext) {
        use hikari_document::Selection;

        let folder = std::env::temp_dir().join(format!("hk-auto-reload-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let ed = folder.join("ED.hss");
        let ep = folder.join("Ep 01.hss");
        let ed_v1 = "HikariSub Source 1\n\n@bbbbbbbb 0:01.000 0:02.000\nstyle: Default\n> Old line 1\n\n@cccccccc 0:02.000 0:03.000\nstyle: Default\n> Old line 2\n";
        let ep_v1 = "HikariSub Source 1\ninclude: ED.hss\n\n@aaaaaaaa 0:00.000 0:01.000\nstyle: Default\n> Host line\n";
        fs::write(&ed, ed_v1).expect("ed");
        fs::write(&ep, ep_v1).expect("ep");

        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
        });
        let open = |path: &Path, cx: &mut TestAppContext| {
            let staged = load_subtitle_file_sync(path, None, &load_options()).expect("opens");
            cx.update(|cx| activate(staged, cx).expect("tab"))
        };
        let ep_id = open(&ep, cx);
        let ed_id = open(&ed, cx);

        let (rev_before, selected_id) = ws.update(cx, |ws, cx| {
            let entity = ws.session_entity(ed_id).expect("ed session");
            let second = entity
                .read(cx)
                .document()
                .lines()
                .nth(1)
                .expect("second line")
                .id;
            entity.update(cx, |s, cx| s.set_selection(Selection::single(second), cx));
            (entity.read(cx).session().revision(), second)
        });
        let lines_of = |id: DocumentId, cx: &mut TestAppContext| -> Vec<String> {
            ws.read_with(cx, |ws, cx| {
                ws.session(id, cx)
                    .expect("session")
                    .document()
                    .lines()
                    .map(|line| String::from_utf8_lossy(&line.text).into_owned())
                    .collect()
            })
        };

        let ed_v2 = ed_v1
            .replace("> Old line 1", "> Fresh line 1")
            .replace("> Old line 2", "> Fresh line 2");
        fs::write(&ed, &ed_v2).expect("write ed v2");
        cx.update(|cx| {
            check_external_change(cx);
            check_external_change(cx);
        });
        cx.run_until_parked();

        let (rev_after, dirty, changed, kept_selection) = cx.read(|cx| {
            let session = ws.read(cx).session(ed_id, cx).expect("session");
            (
                session.revision(),
                session.is_dirty(),
                changed_on_disk(ed_id, cx),
                session.selection().active,
            )
        });
        assert_eq!(lines_of(ed_id, cx), ["Fresh line 1", "Fresh line 2"]);
        assert!(rev_after > rev_before, "revision bumped on auto-reload");
        assert!(!dirty);
        assert!(!changed);
        assert_eq!(kept_selection, Some(selected_id));
        assert_eq!(
            lines_of(ep_id, cx),
            ["Fresh line 1", "Fresh line 2", "Host line"]
        );

        let unchanged = cx.update(|cx| reload_document_from_disk(ed_id, cx));
        assert_eq!(
            unchanged,
            Ok(ReloadOutcome::Unchanged {
                document: ed_id,
                revision: rev_after,
            })
        );

        let ed_v3 = ed_v2.replace("> Fresh line 1", "> Explicit reload");
        fs::write(&ed, &ed_v3).expect("write ed v3");
        let reloaded = cx.update(|cx| reload_document_from_disk(ed_id, cx));
        assert_eq!(
            reloaded,
            Ok(ReloadOutcome::Reloaded {
                document: ed_id,
                revision: rev_after + 1,
                lines: 2,
            })
        );
        cx.run_until_parked();
        assert_eq!(lines_of(ed_id, cx), ["Explicit reload", "Fresh line 2"]);
        assert_eq!(
            lines_of(ep_id, cx),
            ["Explicit reload", "Fresh line 2", "Host line"]
        );

        cx.update(|cx| mark_unsaved(ed_id, cx));
        assert_eq!(
            cx.update(|cx| reload_document_from_disk(ed_id, cx)),
            Err(ReloadFailure::Dirty)
        );
        let forced = cx.update(|cx| force_reload_document_from_disk(ed_id, cx));
        assert_eq!(
            forced,
            Ok(ReloadOutcome::Reloaded {
                document: ed_id,
                revision: rev_after + 2,
                lines: 2,
            })
        );
        assert!(!cx.read(|cx| is_dirty(ed_id, cx)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn dirty_and_pending_ai_review_tabs_keep_disk_change_bar_instead_of_auto_reloading(
        cx: &mut TestAppContext,
    ) {
        use std::sync::{Arc, Mutex};

        use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
        use hikari_ai::review_controller::ReviewController;
        use hikari_document::{Command, SubtitleDocument};
        use hikari_settings::{MemoryStorage, ids};
        use hikari_subtitle::{Line, SharedLine};

        let folder =
            std::env::temp_dir().join(format!("hk-dirty-review-reload-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("ep.srt");
        let write_srt = |text: &str| {
            let cue = format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
            fs::write(&path, cue).expect("srt");
        };
        write_srt("initial");

        let ws = cx.new(|_| WorkspaceEntity::new());
        let controller = Arc::new(ReviewController::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            let mut settings = AiSettingsStore::new(MemoryStorage::default());
            settings.set(ids::AI_OFF, false).expect("switch AI on");
            let features =
                AiFeatures::new(Arc::new(Mutex::new(settings)), AiFeaturePorts::default());
            AiReviewHub::install(Arc::clone(&controller), features, cx);
            install(cx);
        });
        let staged = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
        let id = cx.update(|cx| activate(staged, cx).expect("tab"));

        let first_text = |cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let line = ws
                    .session(id, cx)
                    .expect("session")
                    .document()
                    .lines()
                    .next()
                    .expect("line");
                String::from_utf8_lossy(&line.text).into_owned()
            })
        };

        let entity = ws.read_with(cx, |ws, _| ws.session_entity(id).expect("session"));
        entity.update(cx, |doc, cx| {
            let rev = doc.session().revision();
            let cmd = Command::new(
                "Edit",
                rev,
                BTreeSet::new(),
                true,
                |d: &mut SubtitleDocument| {
                    let mut line = Line::clone(d.lines().next().expect("line"));
                    line.text = b"unsaved user edit".to_vec();
                    d.replace_line(SharedLine::new(line))
                },
            );
            doc.run(cmd, cx).expect("edit");
        });
        write_srt("external while dirty");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(cx), "unsaved user edit");
        assert!(cx.read(|cx| is_dirty(id, cx) && changed_on_disk(id, cx)));

        entity.update(cx, |doc, cx| {
            let before = doc.document().clone();
            let previous = doc.session().content_id();
            let rev = doc.session().revision();
            let cmd = Command::new(
                "AI polish",
                rev,
                BTreeSet::new(),
                true,
                |d: &mut SubtitleDocument| {
                    let mut line = Line::clone(d.lines().next().expect("line"));
                    line.text = b"pending ai edit".to_vec();
                    d.replace_line(SharedLine::new(line))
                },
            );
            doc.run(cmd, cx).expect("ai edit");
            controller.with_review_mut(|r| r.begin_turn("ai:test", "AI", 0));
            controller.record(
                id,
                "ai:test",
                "AI",
                "AI polish",
                &before,
                previous,
                doc.session(),
            );
            let saved_content = doc.session().content_id();
            doc.mark_saved(saved_content, cx);
        });
        assert!(!cx.read(|cx| is_dirty(id, cx)));
        assert!(cx.update(|cx| accept_file_on_disk(id, cx)));

        write_srt("external while review pending");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(cx), "pending ai edit");
        assert!(cx.read(|cx| changed_on_disk(id, cx)));
        assert_eq!(
            cx.update(|cx| reload_document_from_disk(id, cx)),
            Err(ReloadFailure::PendingReview)
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn unreadable_empty_or_invalid_external_edits_fall_back_to_disk_change_bar(
        cx: &mut TestAppContext,
    ) {
        let folder =
            std::env::temp_dir().join(format!("hk-invalid-auto-reload-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let srt = folder.join("clip.srt");
        let valid_srt = |text: &str| format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
        fs::write(&srt, valid_srt("original")).expect("srt");

        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
        });
        let staged = load_subtitle_file_sync(&srt, None, &load_options()).expect("opens");
        let srt_id = cx.update(|cx| activate(staged, cx).expect("tab"));

        let first_text = |id: DocumentId, cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let line = ws
                    .session(id, cx)
                    .expect("session")
                    .document()
                    .lines()
                    .next()
                    .expect("line");
                String::from_utf8_lossy(&line.text).into_owned()
            })
        };

        fs::write(&srt, b"").expect("truncate");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(srt_id, cx), "original");
        assert!(cx.read(|cx| !is_dirty(srt_id, cx) && changed_on_disk(srt_id, cx)));

        fs::write(&srt, b"\x00\xff\xfenot a valid srt").expect("invalid bytes");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(srt_id, cx), "original");
        assert!(cx.read(|cx| !is_dirty(srt_id, cx) && changed_on_disk(srt_id, cx)));
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(srt_id, cx), "original");
        assert!(cx.read(|cx| changed_on_disk(srt_id, cx)));

        let rev_before = ws.read_with(cx, |ws, cx| ws.session(srt_id, cx).unwrap().revision());
        fs::write(&srt, valid_srt("recovered")).expect("valid again");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(srt_id, cx), "recovered");
        assert!(cx.read(|cx| !is_dirty(srt_id, cx) && !changed_on_disk(srt_id, cx)));
        assert!(ws.read_with(cx, |ws, cx| ws.session(srt_id, cx).unwrap().revision()) > rev_before);

        fs::remove_file(&srt).expect("delete");
        cx.update(check_external_change);
        assert_eq!(first_text(srt_id, cx), "recovered");
        assert!(cx.read(|cx| is_dirty(srt_id, cx)));

        let hss = folder.join("ed.hss");
        let good_hss =
            "HikariSub Source 1\n\n@bbbbbbbb 0:01.000 0:02.000\nstyle: Default\n> Clean hss\n";
        fs::write(&hss, good_hss).expect("hss");
        let staged = load_subtitle_file_sync(&hss, None, &load_options()).expect("opens hss");
        let hss_id = cx.update(|cx| activate(staged, cx).expect("hss tab"));

        fs::write(&hss, "HikariSub Source 1\n<<<<<<< broken\n").expect("broken hss");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(hss_id, cx), "Clean hss");
        assert!(cx.read(|cx| !is_read_only_hss(hss_id, cx) && changed_on_disk(hss_id, cx)));

        fs::write(&hss, good_hss.replace("Clean hss", "Updated hss")).expect("fixed hss");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(hss_id, cx), "Updated hss");
        assert!(cx.read(|cx| !is_dirty(hss_id, cx) && !changed_on_disk(hss_id, cx)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn auto_reload_guards_oversized_non_regular_plugin_and_pending_panel_edits(
        cx: &mut TestAppContext,
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};

        use hikari_document::{Command, SubtitleDocument};
        use hikari_subtitle::{Line, SharedLine};

        use crate::automation_plugins::formats::set_file_format;

        let folder = std::env::temp_dir().join(format!("hk-reload-guards-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let dir_path = folder.join("subdir");
        fs::create_dir_all(&dir_path).expect("subdir");
        assert!(matches!(
            read_bounded_regular_file(&dir_path, None, 1024),
            Err(BoundedReadError::Unreadable(_))
        ));

        let valid_srt = |text: &str| format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
        let srt = folder.join("guarded.srt");
        fs::write(&srt, valid_srt("keep me")).expect("srt");
        assert!(matches!(
            read_bounded_regular_file(&srt, None, 4),
            Err(BoundedReadError::TooLarge(_))
        ));

        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
        });
        let staged = load_subtitle_file_sync(&srt, None, &load_options()).expect("opens");
        let id = cx.update(|cx| activate(staged, cx).expect("tab"));

        let first_text = |doc_id: DocumentId, cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let line = ws
                    .session(doc_id, cx)
                    .expect("session")
                    .document()
                    .lines()
                    .next()
                    .expect("line");
                String::from_utf8_lossy(&line.text).into_owned()
            })
        };

        let oversized = fs::OpenOptions::new().write(true).open(&srt).expect("open");
        oversized
            .set_len(load_options().max_bytes + 1)
            .expect("sparse oversize");
        drop(oversized);
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(id, cx), "keep me");
        assert!(cx.read(|cx| !is_dirty(id, cx) && changed_on_disk(id, cx)));
        assert_eq!(
            cx.update(|cx| reload_document_from_disk(id, cx)),
            Err(ReloadFailure::TooLarge)
        );

        fs::write(&srt, valid_srt("plugin source")).expect("rewrite");
        cx.update(|cx| set_file_format(&srt, Some("plugin:test/custom".into()), cx));
        assert_eq!(
            cx.update(|cx| reload_document_from_disk(id, cx)),
            Err(ReloadFailure::UnsupportedFormat)
        );
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(id, cx), "keep me");
        assert!(cx.read(|cx| changed_on_disk(id, cx)));
        cx.update(|cx| set_file_format(&srt, None, cx));

        let panel_srt = folder.join("panel.srt");
        fs::write(&panel_srt, valid_srt("before hook")).expect("panel srt");
        let staged = load_subtitle_file_sync(&panel_srt, None, &load_options()).expect("opens");
        let panel_id = cx.update(|cx| activate(staged, cx).expect("panel tab"));
        let flushed_once = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&flushed_once);
        let entity = ws.read_with(cx, |ws, _| ws.session_entity(panel_id).expect("session"));
        entity.update(cx, |doc, _| {
            doc.add_before_history_move_hook(Arc::new(move |session, _| {
                if flag.swap(true, Ordering::AcqRel) {
                    return;
                }
                let rev = session.revision();
                let cmd = Command::new(
                    "Panel flush",
                    rev,
                    BTreeSet::new(),
                    true,
                    |d: &mut SubtitleDocument| {
                        let mut line = Line::clone(d.lines().next().expect("line"));
                        line.text = b"flushed panel edit".to_vec();
                        d.replace_line(SharedLine::new(line))
                    },
                );
                session.run(cmd).expect("flush edit");
            }));
        });
        assert!(!cx.read(|cx| is_dirty(panel_id, cx)));
        fs::write(&panel_srt, valid_srt("external overwrite")).expect("external");
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(panel_id, cx), "flushed panel edit");
        assert!(cx.read(|cx| is_dirty(panel_id, cx) && changed_on_disk(panel_id, cx)));
        assert_eq!(
            cx.update(|cx| reload_document_from_disk(panel_id, cx)),
            Err(ReloadFailure::Dirty)
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn queued_identical_stamp_replay_clean_stale_retry_and_canonical_review_path(
        cx: &mut TestAppContext,
    ) {
        use std::sync::Mutex;

        use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
        use hikari_ai::review_controller::ReviewController;
        use hikari_document::{Command, SubtitleDocument};
        use hikari_settings::{MemoryStorage, ids};
        use hikari_subtitle::{Line, SharedLine};

        let folder =
            std::env::temp_dir().join(format!("hk-replay-retry-review-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("sub")).expect("folder");
        let a_path = folder.join("a.srt");
        let other_path = folder.join("other.srt");
        let write_at = |path: &Path, text: &str, secs: u64| {
            let cue = format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
            fs::write(path, cue).expect("srt");
            let file = fs::File::options().write(true).open(path).expect("open");
            file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .expect("mtime");
        };
        write_at(&a_path, "v000", 1);
        write_at(&other_path, "side", 1);

        let ws = cx.new(|_| WorkspaceEntity::new());
        let controller = Arc::new(ReviewController::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            let mut settings = AiSettingsStore::new(MemoryStorage::default());
            settings.set(ids::AI_OFF, false).expect("switch AI on");
            let features =
                AiFeatures::new(Arc::new(Mutex::new(settings)), AiFeaturePorts::default());
            AiReviewHub::install(Arc::clone(&controller), features, cx);
            install(cx);
        });
        let other_id = cx.update(|cx| {
            let staged = load_subtitle_file_sync(&other_path, None, &load_options()).expect("open");
            activate(staged, cx).expect("other tab")
        });
        let a_id = cx.update(|cx| {
            let staged = load_subtitle_file_sync(&a_path, None, &load_options()).expect("open");
            activate(staged, cx).expect("a tab")
        });

        let first_text = |id: DocumentId, cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let line = ws
                    .session(id, cx)
                    .expect("session")
                    .document()
                    .lines()
                    .next()
                    .expect("line");
                String::from_utf8_lossy(&line.text).into_owned()
            })
        };

        write_at(&a_path, "v111", 10);
        cx.update(check_external_change);
        write_at(&a_path, "v222", 10);
        cx.update(|cx| {
            check_external_change(cx);
            ws.update(cx, |ws, cx| {
                ws.set_active(other_id, cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(first_text(a_id, cx), "v222");
        assert!(cx.read(|cx| !is_dirty(a_id, cx) && !changed_on_disk(a_id, cx)));

        ws.update(cx, |ws, cx| {
            ws.set_active(a_id, cx);
        });
        write_at(&a_path, "v333", 20);
        cx.update(|cx| {
            check_external_change(cx);
            let entity = ws.read(cx).session_entity(a_id).expect("session");
            entity.update(cx, |doc, cx| {
                let rev = doc.session().revision();
                let cmd = Command::new(
                    "Clean rev bump",
                    rev,
                    BTreeSet::new(),
                    true,
                    |d: &mut SubtitleDocument| {
                        let mut line = Line::clone(d.lines().next().expect("line"));
                        line.text = b"v222".to_vec();
                        d.replace_line(SharedLine::new(line))
                    },
                );
                doc.run(cmd, cx).expect("bump");
                let saved = doc.session().content_id();
                doc.mark_saved(saved, cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(first_text(a_id, cx), "v333");
        assert!(cx.read(|cx| !is_dirty(a_id, cx) && !changed_on_disk(a_id, cx)));

        let aliased = folder.join("sub").join("..").join("a.srt");
        controller.with_review_mut(|review| {
            review.stage_file(
                "ai:test",
                "AI",
                aliased.to_string_lossy().into_owned(),
                "a.srt",
                None,
                b"staged bytes".to_vec(),
            );
        });
        write_at(&a_path, "v444", 30);
        cx.update(check_external_change);
        cx.run_until_parked();
        assert_eq!(first_text(a_id, cx), "v333");
        assert!(cx.read(|cx| changed_on_disk(a_id, cx)));
        assert_eq!(
            cx.update(|cx| reload_document_from_disk(a_id, cx)),
            Err(ReloadFailure::PendingReview)
        );
        let _ = fs::remove_dir_all(&folder);
    }
}
