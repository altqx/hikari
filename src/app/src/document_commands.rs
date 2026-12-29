use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use gpui::{App, BorrowAppContext as _, SharedString, Window};
use hikari_ass::{SaveOptions, encode_subtitle};
use hikari_document::{Command, DocumentId, DocumentSession, LineId, SaveRefusal};
use hikari_editor::draft_problem_key;
use hikari_panel_video::VideoFrameSource as _;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, I18nHandle, LogNoticeRequest, LogSeverity,
    Need, TypingStep, WorkspaceEntity, WorkspaceHandle, command_window, post_notice, step_typing,
};
use hikari_text_encoding::is_wide_text;
use serde_json::{Value, json};

use crate::automation_plugins::formats::{FileBytes, bytes_to_save, format_to_save};
use crate::background_save::{
    Content, SaveLimits, StartedSave, limits_of_move, moving_to, target_of, write_in_background,
};
use crate::lifecycle::hss::settle_new_format;
use crate::lifecycle::{tab_title, tr, tr_args};
use crate::video_wiring::{live_video, open_subtitle_file, shown_script};

const MAX_DUPLICATE_COUNT: usize = 5_000;
static NEXT_SAVE: AtomicU64 = AtomicU64::new(1);

const MAX_LINKS: usize = 40;

/// The file a save to `path` writes: symlinks are followed, so the link itself stays.
pub(crate) fn save_target_of(path: &Path) -> Result<PathBuf, CommandError> {
    let mut target = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        let Ok(link) = fs::read_link(&target) else {
            return validate_save_destination(&target).map(|()| target);
        };
        target = target.parent().unwrap_or(Path::new("")).join(link);
    }
    Err(CommandError::Execution(format!(
        "too many symlinks at {}",
        path.display()
    )))
}

fn validate_save_destination(path: &Path) -> Result<(), CommandError> {
    if path.as_os_str().is_empty() {
        return Err(CommandError::Execution(
            "save destination path is empty".into(),
        ));
    }
    if path.is_dir() {
        return Err(CommandError::Execution(format!(
            "refusing to save over directory {}",
            path.display()
        )));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        return Err(CommandError::Execution(format!(
            "save parent is not a directory: {}",
            parent.display()
        )));
    }
    Ok(())
}

fn workspace_entity(cx: &App) -> Result<gpui::Entity<hikari_shell::WorkspaceEntity>, CommandError> {
    cx.try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("WorkspaceHandle is not installed".into()))
}

/// The document a save from `window` writes. A window outside every shell window has none, and the
/// user is told that nothing was saved.
pub(crate) fn document_to_save(
    window: Option<&Window>,
    cx: &mut App,
) -> Result<DocumentId, CommandError> {
    let ws = workspace_entity(cx)?;
    let Some(window) = command_window(window, cx) else {
        let notice = save_failed_notice("", cx);
        post_notice(cx, notice);
        return Err(CommandError::Execution(
            "the save came from no shell window".into(),
        ));
    };
    ws.read(cx)
        .active_in(window)
        .ok_or_else(|| CommandError::Execution("no active document to save".into()))
}

pub(crate) const SAVE_FAILED: &str = "editor-save-failed-the-file-on";
pub(crate) const CHANGED_ON_DISK: &str = "editor-the-file-changed-on-disk";
pub(crate) const ENCODING_NOT_CHOSEN: &str = "documents-not-saved-choose-the-encoding";
const USED_BY_ANOTHER_TAB: &str = "editor-another-open-document-uses-that";

pub(crate) fn save_failed_notice(title: &str, cx: &App) -> LogNoticeRequest {
    not_saved_notice(title, SAVE_FAILED, cx)
}

fn not_saved_notice(title: &str, why: &str, cx: &App) -> LogNoticeRequest {
    let text = cx.try_global::<I18nHandle>().map_or_else(
        || why.to_owned(),
        |i18n| i18n.0.read(cx).get(why).into_owned(),
    );
    LogNoticeRequest::new(LogSeverity::Error, title, text)
}

pub(crate) fn tell_not_written(document: DocumentId, destination: &Path, why: &str, cx: &mut App) {
    let title = destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut notice = not_saved_notice(&title, why, cx).details(destination.display().to_string());
    notice.window = window_of(document, cx);
    post_notice(cx, notice);
}

#[derive(Clone)]
pub(crate) enum SaveFailure {
    /// Nothing was written, and the user doesn't know yet why.
    Refused(SharedString),
    /// The document couldn't become ASS, and the user has been told why.
    NotConverted(CommandError),
    /// The file is as it was, and the user has been told why.
    NotWritten(CommandError),
    /// The save still runs, and the document's autosave holds its text.
    GivenUp,
}

impl From<SaveFailure> for CommandError {
    fn from(failure: SaveFailure) -> Self {
        match failure {
            SaveFailure::Refused(why) => CommandError::Execution(why.to_string()),
            SaveFailure::NotConverted(err) | SaveFailure::NotWritten(err) => err,
            SaveFailure::GivenUp => CommandError::Execution("the save was still running".into()),
        }
    }
}

#[cfg(test)]
pub(crate) fn save_document(
    id: DocumentId,
    save_as: Option<PathBuf>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let answer = save_and_tell(id, save_as, cx);
    crate::background_save::drain(cx);
    answer.take().expect("every save is over")
}

type SaveResult = Result<Value, CommandError>;

pub(crate) fn save_and_tell(
    id: DocumentId,
    save_as: Option<PathBuf>,
    cx: &mut App,
) -> Rc<Cell<Option<SaveResult>>> {
    let answer = Rc::new(Cell::new(None));
    let saved = Rc::clone(&answer);
    let done = move |result: Result<Value, SaveFailure>, cx: &mut App| {
        if let Err(SaveFailure::Refused(why)) = &result {
            tell_refused(id, why, cx);
        }
        saved.set(Some(result.map_err(CommandError::from)));
    };
    save_and_then(id, save_as, Box::new(done), cx);
    answer
}

pub(crate) fn refused(id: DocumentId, refusal: SaveRefusal, cx: &App) -> SaveFailure {
    let ws = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let is_loading = ws.is_some_and(|ws| ws.is_loading(id));
    let draft_problem = || ws?.session_entity(id)?.read(cx).draft_problem();
    let why = match refusal {
        SaveRefusal::UnknownDocument | SaveRefusal::NoDestination if !is_loading => {
            "editor-this-document-can-t-be"
        }
        SaveRefusal::InvalidDraft => {
            draft_problem().map_or("editor-the-document-can-t-be", draft_problem_key)
        }
        _ => "editor-the-document-can-t-be",
    };
    SaveFailure::Refused(tr(cx, why))
}

pub(crate) fn tell_refused(id: DocumentId, why: &str, cx: &mut App) {
    let args = [("arg1", tab_title(id, cx)), ("arg2", why.to_owned())];
    let text = tr_args(cx, "documents-could-not-be-saved-4243307c", &args);
    let mut notice =
        LogNoticeRequest::new(LogSeverity::Error, tr(cx, "documents-save-b54d7141"), text);
    notice.window = window_of(id, cx);
    post_notice(cx, notice);
}

pub(crate) fn window_of(id: DocumentId, cx: &App) -> Option<hikari_settings::WindowId> {
    workspace_entity(cx).ok()?.read(cx).window_of(id)
}

/// Why a save must leave `destination` alone: another tab has that file, or it isn't what this tab read or saved last.
fn unsafe_to_write(
    id: DocumentId,
    destination: &Path,
    ws: &gpui::Entity<WorkspaceEntity>,
    cx: &mut App,
) -> Option<&'static str> {
    let target = target_of(destination, cx);
    let open = ws.read(cx).open_documents().to_vec();
    let files: Vec<_> = open
        .into_iter()
        .map(|open| {
            let file = ws.read(cx).destination(open).map(Path::to_path_buf);
            (open, file, moving_to(open, cx))
        })
        .collect();
    let mut owns = false;
    let mut owner = None;
    for (open, file, moving) in files {
        let mut has_target = |file: Option<PathBuf>| {
            file.is_some_and(|file| file == destination || target_of(&file, cx) == target)
        };
        let has_file = has_target(file);
        owns |= open == id && has_file;
        if has_file || has_target(moving) {
            owner = Some(owner.map_or(open, |owner: DocumentId| owner.min(open)));
        }
    }
    if owner.is_some_and(|owner| owner != id) {
        return Some(USED_BY_ANOTHER_TAB);
    }
    (owns && crate::file_bars::differs_on_disk(id, cx)).then_some(CHANGED_ON_DISK)
}

fn refuse_unsafe_write(
    id: DocumentId,
    destination: &Path,
    ws: &gpui::Entity<WorkspaceEntity>,
    cx: &mut App,
) -> Result<(), SaveFailure> {
    let Some(why) = unsafe_to_write(id, destination, ws, cx) else {
        return Ok(());
    };
    tell_not_written(id, destination, why, cx);
    Err(SaveFailure::NotWritten(CommandError::Execution(format!(
        "nothing was written to {}: {why}",
        destination.display()
    ))))
}

pub(crate) fn would_mix_encodings(source: &[u8], written: &[u8], known: Option<&[u8]>) -> bool {
    is_wide_text(source) && (known.is_none() || written != source)
}

/// Commits what is still being typed first, as the save does.
pub(crate) fn mixes_encodings(id: DocumentId, cx: &mut App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let Some(session) = ws.read(cx).session_entity(id) else {
        return false;
    };
    if !is_wide_text(&session.read(cx).document().parts().source) {
        return false;
    }
    let Ok(snapshot) = session.update(cx, |session, cx| session.prepare_save_with_flush(cx)) else {
        return false;
    };
    would_mix_encodings(
        &snapshot.parts.source,
        &encode_subtitle(&snapshot.parts, SaveOptions::default()),
        ws.read(cx).known_bytes(id),
    )
}

pub(crate) fn tell_encoding_not_chosen(
    id: DocumentId,
    destination: &Path,
    cx: &mut App,
) -> SaveFailure {
    tell_not_written(id, destination, ENCODING_NOT_CHOSEN, cx);
    SaveFailure::NotWritten(CommandError::Execution(format!(
        "nothing was written to {}: its encoding was not chosen",
        destination.display()
    )))
}

pub(crate) fn destination_of(id: DocumentId, save_as: Option<&Path>, cx: &App) -> Option<PathBuf> {
    let ws = workspace_entity(cx).ok()?;
    let destination = save_as.or_else(|| ws.read(cx).destination(id));
    destination.map(Path::to_path_buf)
}

pub(crate) type Saved = Box<dyn FnOnce(Result<Value, SaveFailure>, &mut App)>;

/// Saves `id` as it is now. `done` runs once the file is written or the save has failed.
pub(crate) fn save_and_then(id: DocumentId, save_as: Option<PathBuf>, done: Saved, cx: &mut App) {
    save_within(id, save_as, SaveLimits::default(), done, cx);
}

/// As [`save_and_then`], within `limits`.
pub(crate) fn save_within(
    id: DocumentId,
    save_as: Option<PathBuf>,
    limits: SaveLimits,
    done: Saved,
    cx: &mut App,
) {
    let limits = match save_as {
        Some(_) => limits,
        None => limits_of_move(id, cx).unwrap_or(limits),
    };
    let save_as = save_as.or_else(|| moving_to(id, cx));
    let format = destination_of(id, save_as.as_deref(), cx)
        .and_then(|path| format_to_save(id, &path, save_as.is_some(), cx));
    let save = match start_save(id, save_as, cx) {
        Ok(save) => StartedSave { limits, ..save },
        Err(failure) => {
            done(Err(failure), cx);
            return;
        }
    };
    let Some(format) = format else {
        write_in_background(save, Content::Own, done, cx);
        return;
    };
    if is_wide_text(&save.plan.snapshot.parts.source) {
        let destination = save.plan.destination.clone();
        save.record_failure(cx);
        done(Err(tell_encoding_not_chosen(id, &destination, cx)), cx);
        return;
    }
    let path = save.plan.destination.clone();
    let format_id = format.clone();
    let answered: FileBytes = Box::new(move |bytes, cx| match bytes {
        Ok(bytes) => write_plugin_save(save, Content::Plugin { format, bytes }, done, cx),
        Err(why) => {
            let destination = save.plan.destination.clone();
            save.record_failure(cx);
            done(Err(tell_plugin_failed(id, &destination, &why, cx)), cx);
        }
    });
    bytes_to_save(id, &format_id, &path, answered, cx);
}

fn write_plugin_save(save: StartedSave, content: Content, done: Saved, cx: &mut App) {
    if save.later_one_wrote_its_file(cx) {
        done(Ok(json!({ "superseded": true })), cx);
        return;
    }
    let Some(done) = save.join_later_one(done, cx) else {
        return;
    };
    let refused = workspace_entity(cx)
        .map_err(|_| refused(save.plan.document, SaveRefusal::UnknownDocument, cx))
        .and_then(|ws| refuse_unsafe_write(save.plan.document, &save.plan.destination, &ws, cx));
    match refused {
        Ok(()) => write_in_background(save, content, done, cx),
        Err(failure) => {
            save.record_failure(cx);
            done(Err(failure), cx);
        }
    }
}

fn tell_plugin_failed(id: DocumentId, destination: &Path, why: &str, cx: &mut App) -> SaveFailure {
    let name = destination.file_name().unwrap_or_default();
    let args = [
        ("arg1", name.to_string_lossy().into_owned()),
        ("arg2", why.to_owned()),
    ];
    let text = tr_args(cx, "documents-could-not-be-saved-4243307c", &args);
    let title = tr(cx, "documents-save-b54d7141");
    let mut notice = LogNoticeRequest::new(LogSeverity::Error, title, text.clone());
    notice.window = window_of(id, cx);
    post_notice(cx, notice);
    SaveFailure::NotWritten(CommandError::Execution(text.to_string()))
}

fn start_save(
    id: DocumentId,
    save_as: Option<PathBuf>,
    cx: &mut App,
) -> Result<StartedSave, SaveFailure> {
    let ws = workspace_entity(cx).map_err(|_| refused(id, SaveRefusal::UnknownDocument, cx))?;
    let tab_file = destination_of(id, None, cx);
    if let Some(destination) = destination_of(id, save_as.as_deref(), cx) {
        refuse_unsafe_write(id, &destination, &ws, cx)?;
        settle_new_format(id, &destination, cx).map_err(|err| {
            eprintln!("saving {}: {err}", destination.display());
            SaveFailure::Refused(tr(cx, "editor-the-document-can-t-be"))
        })?;
        crate::lifecycle::convert_for_save(id, &destination, cx)?;
    }
    crate::lifecycle::before_save(id, cx);
    let layout = crate::panels::tab_layouts::layout_for_file(id, cx);
    let mut plan = ws
        .update(cx, |w, cx| w.prepare_save(id, save_as, layout, cx))
        .map_err(|refusal| refused(id, refusal, cx))?;
    crate::project_garbage::keep_to_project(&mut plan, cx);
    let number = NEXT_SAVE.fetch_add(1, Ordering::Relaxed);
    let target = target_of(&plan.destination, cx);
    Ok(StartedSave {
        number,
        limits: SaveLimits::default(),
        plan,
        target,
        tab_file,
    })
}

fn window_for_tabs(window: Option<&Window>, cx: &mut App) -> Result<WindowId, CommandError> {
    command_window(window, cx)
        .ok_or_else(|| CommandError::Execution("the command came from no shell window".into()))
}

fn switch_tab(step: isize, window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let window = window_for_tabs(window, cx)?;
    let ws = workspace_entity(cx)?;
    let (tabs, current) = {
        let ws = ws.read(cx);
        (
            ws.tabs_in(window).collect::<Vec<_>>(),
            ws.current_tab(window),
        )
    };
    if tabs.is_empty() {
        return Err(CommandError::Execution("no open tabs".into()));
    }
    let current_idx = current
        .and_then(|current| tabs.iter().position(|&tab| tab == current))
        .unwrap_or(0);
    let len = tabs.len() as isize;
    let next_idx = ((current_idx as isize + step).rem_euclid(len)) as usize;
    let target = tabs[next_idx];
    ws.update(cx, |ws, cx| ws.select_tab(target, cx));
    Ok(json!({
        "document": target.document().map(|id| id.0),
        "index": next_idx,
        "tabs": tabs.len(),
    }))
}

fn close_active_tab(
    args: &Value,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let window = window_for_tabs(window, cx)?;
    let active = workspace_entity(cx)?
        .read(cx)
        .active_in(window)
        .ok_or_else(|| CommandError::Execution("no active tab to close".into()))?;
    close_tab(active, args.get("close_video").and_then(Value::as_bool), cx)
}

pub(crate) fn close_document(id: DocumentId, cx: &mut App) -> Result<Value, CommandError> {
    close_tab(id, None, cx)
}

fn close_tab(
    active: DocumentId,
    close_video: Option<bool>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let ws = workspace_entity(cx)?;
    let closed = ws.update(cx, |w, cx| w.close(active, cx));
    let remaining = ws.read(cx).open_documents().len();
    let close_video = close_video.unwrap_or(remaining == 0);
    if close_video && let Some(live) = live_video(cx) {
        live.close(Instant::now());
    }
    Ok(json!({
        "closed": closed,
        "document": active.0,
        "remaining": remaining,
    }))
}

fn undo_or_redo(
    step: TypingStep,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let ws = workspace_entity(cx)?;
    let session = ws
        .read(cx)
        .active_session_entity()
        .ok_or_else(|| CommandError::Execution("no active document session".into()))?;
    let typed = window.is_some_and(|window| step_typing(&session, step, window, cx));
    let (applied, can_undo, can_redo) = session.update(cx, |s, cx| {
        let applied = typed
            || match step {
                TypingStep::Undo => s.undo(cx),
                TypingStep::Redo => s.redo(cx),
            };
        (applied, s.can_undo(), s.can_redo())
    });
    Ok(json!({
        "applied": applied,
        "can_undo": can_undo,
        "can_redo": can_redo,
    }))
}

fn step_back_to_last_save(session: &DocumentSession) -> Option<usize> {
    session
        .saved_step()
        .filter(|saved| *saved != session.history_cursor())
}

fn undo_to_last_save(cx: &mut App) -> Result<Value, CommandError> {
    let session = workspace_entity(cx)?
        .read(cx)
        .active_session_entity()
        .ok_or_else(|| CommandError::Execution("no active document session".into()))?;
    let applied = session.update(cx, |s, cx| {
        step_back_to_last_save(s.session()).is_some_and(|saved| s.go_to(saved, cx))
    });
    Ok(json!({ "applied": applied }))
}

fn duplicate_lines(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let ws = workspace_entity(cx)?;
    let session = ws
        .read(cx)
        .active_session_entity()
        .ok_or_else(|| CommandError::Execution("no active document session".into()))?;
    let repeat_count = args
        .get("count")
        .and_then(Value::as_u64)
        .map_or(1, |n| (n as usize).clamp(1, MAX_DUPLICATE_COUNT));

    let (revision, targets) = {
        let guard = session.read(cx);
        let mut selected: Vec<LineId> = guard.selection().selected.iter().copied().collect();
        if selected.is_empty() {
            if let Some(active) = guard.selection().active {
                selected.push(active);
            } else if let Some(first) = guard.document().lines().next() {
                selected.push(first.id);
            }
        }
        (guard.session().revision(), selected)
    };
    if targets.is_empty() {
        return Err(CommandError::Execution("no lines to duplicate".into()));
    }

    let touches: BTreeSet<LineId> = targets.iter().copied().collect();
    let mut inserted = 0usize;
    let outcome = session.update(cx, |s, cx| {
        s.run(
            Command::new(b"Duplicate lines", revision, touches, false, |doc| {
                for id in &targets {
                    let Some(source) = doc.line(*id).cloned() else {
                        continue;
                    };
                    let mut anchor = *id;
                    for _ in 0..repeat_count {
                        let Some(new_id) = doc.insert_line_after(anchor, &source) else {
                            break;
                        };
                        doc.mark_copy(new_id, *id);
                        anchor = new_id;
                        inserted += 1;
                    }
                }
                inserted > 0
            }),
            cx,
        )
    });
    outcome.map_err(|err| CommandError::Execution(format!("duplicate failed: {err:?}")))?;
    let total_lines = session.read(cx).document().lines().count();
    Ok(json!({
        "duplicated": inserted,
        "lines": total_lines,
    }))
}

fn sync_live_video_draft(cx: &App) -> bool {
    let Some(live) = live_video(cx) else {
        return false;
    };
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return false;
    };
    let (Some(id), Some(session)) = (workspace.active_document(), workspace.active_session(cx))
    else {
        return false;
    };
    live.metadata().is_some() && live.set_subtitles(shown_script(id, session, cx)).is_ok()
}

fn editor_type(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let ws = workspace_entity(cx)?;
    let session = ws
        .read(cx)
        .active_session_entity()
        .ok_or_else(|| CommandError::Execution("no active document session".into()))?;

    if args
        .get("discard")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        session.update(cx, |s, cx| s.discard_draft(cx));
        let synced = sync_live_video_draft(cx);
        return Ok(json!({
            "discarded": true,
            "video_synced": synced,
        }));
    }

    let line_id = {
        let guard = session.read(cx);
        guard
            .draft_line()
            .or(guard.selection().active)
            .or_else(|| guard.selection().selected.iter().next().copied())
            .or_else(|| guard.document().lines().next().map(|l| l.id))
            .ok_or_else(|| CommandError::Execution("no line available to edit".into()))?
    };

    let next_text: Option<Vec<u8>> = if let Some(raw) = args.get("text").and_then(Value::as_str) {
        Some(raw.as_bytes().to_vec())
    } else if let Some(suffix) = args.get("append").and_then(Value::as_str) {
        let guard = session.read(cx);
        let mut buf = if let Some(draft) = guard.draft_text() {
            draft.to_vec()
        } else if let Some(line) = guard.document().line(line_id) {
            line.text.clone()
        } else {
            return Err(CommandError::Execution("target line not found".into()));
        };
        buf.extend_from_slice(suffix.as_bytes());
        Some(buf)
    } else {
        None
    };

    let mut edited = false;
    if let Some(bytes) = next_text {
        edited = session.update(cx, |s, cx| s.edit_draft_text(line_id, bytes, cx));
        if !edited {
            return Err(CommandError::Execution("draft edit refused".into()));
        }
    }

    let commit = args.get("commit").and_then(Value::as_bool).unwrap_or(false);
    let committed = if commit {
        session.update(cx, |s, cx| s.commit_draft(cx))
    } else {
        false
    };

    let video_synced = if !committed && edited {
        sync_live_video_draft(cx)
    } else {
        false
    };

    let text_len = {
        let guard = session.read(cx);
        guard
            .draft_text()
            .map(<[u8]>::len)
            .or_else(|| guard.document().line(line_id).map(|l| l.text.len()))
            .unwrap_or(0)
    };

    Ok(json!({
        "line_id": line_id.0,
        "edited": edited,
        "committed": committed,
        "video_synced": video_synced,
        "text_len": text_len,
    }))
}

fn open_subtitle_sync(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let file = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CommandError::InvalidArgs("document.open_sync requires non-empty string `file`".into())
        })?;
    let path = PathBuf::from(file);
    let lines = open_subtitle_file(&path, cx).map_err(CommandError::Execution)?;
    Ok(json!({
        "path": file,
        "lines": lines,
    }))
}

/// Registers L4 document, tab, edit, and memory-sampling commands in [`CommandRegistry`].
pub fn register_document_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_SAVE_SUBS", |_args, window, cx| {
            crate::lifecycle::save_active(window.as_deref(), cx)
        });
        reg.register_handler("GLOBAL_NEXT_TAB", |_args, window, cx| {
            switch_tab(1, window.as_deref(), cx)
        });
        reg.register_handler("GLOBAL_PREVIOUS_TAB", |_args, window, cx| {
            switch_tab(-1, window.as_deref(), cx)
        });
        reg.register_handler("GLOBAL_CLOSE_TAB", |args, window, cx| {
            close_active_tab(args, window.as_deref(), cx)
        });
        reg.register_handler("GLOBAL_UNDO", |_args, window, cx| {
            undo_or_redo(TypingStep::Undo, window, cx)
        });
        reg.register_handler("GLOBAL_REDO", |_args, window, cx| {
            undo_or_redo(TypingStep::Redo, window, cx)
        });
        reg.register_handler("GLOBAL_UNDO_TO_LAST_SAVE", |_args, _window, cx| {
            undo_to_last_save(cx)
        });
        reg.set_availability("GLOBAL_UNDO_TO_LAST_SAVE", |cx| {
            let session = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|workspace| workspace.0.read(cx).active_session(cx));
            match session.and_then(step_back_to_last_save) {
                Some(_) => CommandAvailability::Enabled,
                None => CommandAvailability::Disabled(None),
            }
        });
        reg.set_needs("GLOBAL_SAVE_SUBS", &[Need::EditableDocument]);
        reg.set_needs("GLOBAL_UNDO", &[Need::Document]);
        reg.set_needs("GLOBAL_REDO", &[Need::Document]);
        reg.register_handler("grid.duplicate_bulk", |args, _window, cx| {
            duplicate_lines(args, cx)
        });
        reg.register_handler("editor.type", |args, _window, cx| editor_type(args, cx));
        reg.register_handler("document.open_sync", |args, _window, cx| {
            open_subtitle_sync(args, cx)
        });
        reg.register_handler("perf.memory_sample", |_args, _window, _cx| {
            let mem = crate::process_memory();
            Ok(json!({
                "rss_bytes": mem.rss_bytes,
                "peak_bytes": mem.peak_bytes,
                "pss_bytes": mem.pss_bytes,
                "anon_bytes": mem.anon_bytes,
            }))
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_open::load_options;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ass::{load_ass, load_subtitle};
    use hikari_document::{Selection, SubtitleDocument, load_subtitle_file_sync};
    use hikari_settings::{Defaults, SettingValue, ids};
    use hikari_shell::{
        I18nEntity, OpenProject, ProjectsHandle, SettingsEntity, SettingsHandle, WorkspaceEntity,
        install_shell_globals, put_project_setting, register_shell_window, set_app_log_sink,
    };

    fn sample_doc(text: &str) -> SubtitleDocument {
        let ass = format!(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
        );
        SubtitleDocument::new(load_ass(ass.as_bytes()).document)
    }

    #[gpui::test]
    fn document_commands_save_tabs_undo_duplicate_and_type(cx: &mut TestAppContext) {
        let tmp = std::env::temp_dir().join(format!("hikari-doc-cmds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");
        let save_path = tmp.join("script.ass");

        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            register_document_commands(cx);

            let (doc_a, doc_b) = ws.update(cx, |w, cx| {
                let a = w.create_unsaved(sample_doc("first"), cx);
                w.set_destination(a, Some(save_path.clone()), cx);
                let b = w.create_unsaved(sample_doc("second"), cx);
                (a, b)
            });
            assert_eq!(ws.read(cx).active_document(), Some(doc_b));

            let next = CommandRegistry::dispatch_global("GLOBAL_NEXT_TAB", &Value::Null, None, cx)
                .expect("next tab");
            assert_eq!(next["document"].as_u64(), Some(doc_a.0));
            assert_eq!(ws.read(cx).active_document(), Some(doc_a));

            let prev =
                CommandRegistry::dispatch_global("GLOBAL_PREVIOUS_TAB", &Value::Null, None, cx)
                    .expect("prev tab");
            assert_eq!(prev["document"].as_u64(), Some(doc_b.0));
            let _ = CommandRegistry::dispatch_global("GLOBAL_NEXT_TAB", &Value::Null, None, cx)
                .expect("back to doc_a");

            let session = ws.read(cx).active_session_entity().expect("active session");
            let first_id = session.read(cx).document().lines().next().expect("line").id;
            session.update(cx, |s, cx| {
                s.set_selection(Selection::single(first_id), cx);
            });

            let dup = CommandRegistry::dispatch_global(
                "grid.duplicate_bulk",
                &json!({ "count": 2 }),
                None,
                cx,
            )
            .expect("duplicate");
            assert_eq!(dup["duplicated"].as_u64(), Some(2));
            assert_eq!(dup["lines"].as_u64(), Some(3));

            let undo = CommandRegistry::dispatch_global("GLOBAL_UNDO", &Value::Null, None, cx)
                .expect("undo");
            assert_eq!(undo["applied"].as_bool(), Some(true));
            assert_eq!(session.read(cx).document().lines().count(), 1);

            let redo = CommandRegistry::dispatch_global("GLOBAL_REDO", &Value::Null, None, cx)
                .expect("redo");
            assert_eq!(redo["applied"].as_bool(), Some(true));
            assert_eq!(session.read(cx).document().lines().count(), 3);

            let typed = CommandRegistry::dispatch_global(
                "editor.type",
                &json!({ "append": "!", "commit": true }),
                None,
                cx,
            )
            .expect("editor.type");
            assert_eq!(typed["edited"].as_bool(), Some(true));
            assert_eq!(typed["committed"].as_bool(), Some(true));

            let saved =
                CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, None, cx)
                    .expect("save");
            assert!(saved["bytes"].as_u64().unwrap_or(0) > 0);
            assert!(save_path.is_file());
            assert!(!session.read(cx).is_dirty());

            let closed =
                CommandRegistry::dispatch_global("GLOBAL_CLOSE_TAB", &Value::Null, None, cx)
                    .expect("close tab");
            assert_eq!(closed["closed"].as_bool(), Some(true));
            assert_eq!(closed["remaining"].as_u64(), Some(1));

            let mem =
                CommandRegistry::dispatch_global("perf.memory_sample", &Value::Null, None, cx)
                    .expect("memory sample");
            assert!(mem.get("rss_bytes").is_some());
        });

        assert!(save_target_of(&tmp).is_err(), "directories are refused");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let kept = tmp.join("kept");
            fs::create_dir_all(&kept).expect("folder");
            symlink(&kept, tmp.join("folder-link")).expect("link");
            symlink("kept/real.ass", tmp.join("file-link.ass")).expect("link");
            let id = cx.update(|cx| {
                let ws = workspace_entity(cx).expect("workspace");
                ws.update(cx, |ws, cx| ws.create_unsaved(sample_doc("linked"), cx))
            });
            for (link, real) in [
                ("file-link.ass", "kept/real.ass"),
                ("folder-link/other.ass", "kept/other.ass"),
            ] {
                cx.update(|cx| save_document(id, Some(tmp.join(link)), cx))
                    .expect("saves through the link");
                assert!(fs::metadata(tmp.join(real)).expect("target").is_file());
            }
            assert!(tmp.join("file-link.ass").is_symlink());
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn a_save_never_replaces_a_file_changed_elsewhere_or_open_in_another_tab(
        cx: &mut TestAppContext,
    ) {
        let tmp = std::env::temp_dir().join(format!("hikari-save-safety-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");
        let [one, two] = ["one.ass", "two.ass"].map(|name| {
            let path = tmp.join(name);
            fs::write(
                &path,
                encode_subtitle(sample_doc(name).parts(), Default::default()),
            )
            .expect("source file");
            path
        });
        let edit = |id, cx: &mut App| {
            let ws = workspace_entity(cx).unwrap();
            let session = ws.read(cx).session_entity(id).unwrap();
            session.update(cx, |s, cx| {
                let command = Command::new(
                    "Edit",
                    s.session().revision(),
                    BTreeSet::new(),
                    true,
                    |doc: &mut SubtitleDocument| doc.set_script_info(b"Title", b"Edited".to_vec()),
                );
                s.run(command, cx).unwrap();
            });
        };
        let ids = cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::file_bars::install(cx);
            for path in [&one, &two] {
                open_subtitle_file(path, cx).unwrap();
            }
            ws.read(cx).open_documents().to_vec()
        });
        let dirty = |id, cx: &App| {
            let ws = cx.global::<WorkspaceHandle>().0.read(cx);
            ws.session(id, cx).unwrap().is_dirty()
        };

        cx.update(|cx| {
            assert!(!dirty(ids[0], cx));
            edit(ids[0], cx);
            fs::write(&one, b"theirs").unwrap();
            assert!(save_document(ids[0], None, cx).is_err());
            assert_eq!(fs::read(&one).unwrap(), b"theirs");
            assert!(dirty(ids[0], cx) && crate::file_bars::changed_on_disk(ids[0], cx));

            assert!(crate::file_bars::accept_file_on_disk(ids[0], cx));
            save_document(ids[0], None, cx).unwrap();
            save_document(ids[0], None, cx).unwrap();
            assert!(!dirty(ids[0], cx));

            fs::remove_file(&one).unwrap();
            assert!(save_document(ids[0], None, cx).is_err());
            assert!(!one.exists());
            assert!(!crate::file_bars::changed_on_disk(ids[0], cx));

            let before = fs::read(&two).unwrap();
            let spelled = tmp.join(".").join("two.ass");
            assert!(save_document(ids[0], Some(spelled), cx).is_err());
            assert_eq!(fs::read(&two).unwrap(), before);
            save_document(ids[0], Some(tmp.join("three.ass")), cx).unwrap();
        });
        let _ = fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn a_plugin_save_that_ends_after_a_later_one_is_dropped(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-late-save-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("create temp dir");
        let file = folder.join("show.stl");
        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            let document = ws.update(cx, |ws, cx| ws.create_unsaved(sample_doc("text"), cx));
            let start = |cx: &mut App| {
                start_save(document, Some(file.clone()), cx)
                    .ok()
                    .expect("the save starts")
            };
            let (first, second) = (start(cx), start(cx));
            let plugin_answers = |save, bytes: &str, cx: &mut App| {
                let content = Content::Plugin {
                    format: "plugin:x/stl".into(),
                    bytes: bytes.into(),
                };
                let answer = Rc::new(Cell::new(None));
                let saved = Rc::clone(&answer);
                let done = move |result: Result<Value, _>, _: &mut App| saved.set(result.ok());
                write_plugin_save(save, content, Box::new(done), cx);
                answer.take().expect("the save ends without an error")
            };

            let written = plugin_answers(second, "second", cx);
            assert_eq!(written["bytes"], 6);
            let late = plugin_answers(first, "first", cx);
            assert_eq!(late, json!({ "superseded": true }));
            assert_eq!(fs::read(&file).expect("read"), b"second");
            assert_eq!(ws.read(cx).known_bytes(document), Some(&b"second"[..]));

            let slow = start(cx);
            let script = folder.join("show.ass");
            save_document(document, Some(script.clone()), cx).expect("saves");
            assert_eq!(plugin_answers(slow, "third", cx)["bytes"], 5);
            assert_eq!(fs::read(&file).expect("read"), b"third");
            assert_eq!(ws.read(cx).destination(document), Some(script.as_path()));
            let written = fs::read(&script).expect("read");
            assert_eq!(ws.read(cx).known_bytes(document), Some(&written[..]));
        });
        fs::remove_dir_all(&folder).expect("clean up");
    }

    #[gpui::test]
    fn a_save_before_the_encoding_is_chosen_never_damages_the_file(cx: &mut TestAppContext) {
        const TIMES: &str = "1\r\n00:00:01,000 --> 00:00:02,000\r\n";
        const NEXT: &str = "\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nplain\r\n";
        const ASS: &str = "[Script Info]\r\nActive Line: 0\r\n\r\n\
            [Aegisub Project Garbage]\r\nActive Line: 0\r\n\r\n[Events]\r\n";
        const DIALOGUE: &str = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,";
        let accented = |text: &str| text.chars().map(|c| c as u8).collect::<Vec<u8>>();
        let utf_16 = |text: &str, bom: &str, unit: fn(u16) -> [u8; 2]| {
            let text = format!("{bom}{text}");
            text.encode_utf16().flat_map(unit).collect::<Vec<u8>>()
        };
        let ass = format!("{ASS}{DIALOGUE}caf\u{e9}\r\n{DIALOGUE}plain");
        let srt = format!("{TIMES}caf\u{e9}{NEXT}");
        let mostly_japanese = format!("{TIMES}{}{NEXT}", "日本語の字幕".repeat(60));
        let japanese: &[u8] = b"\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd";
        let shift_jis = |text: &[u8]| [TIMES.as_bytes(), text, NEXT.as_bytes()].concat();
        let bom = "\u{feff}";
        let utf_32: Vec<u8> = format!("{bom}{ass}")
            .chars()
            .flat_map(|c| u32::from(c).to_be_bytes())
            .collect();
        let cases = [
            (
                "jp.srt",
                shift_jis(japanese),
                Some(shift_jis(&[b"abc\r\n".as_slice(), japanese].concat())),
            ),
            (
                "accents.ass",
                accented(&ass),
                Some(accented(&ass.replace("plain", "abc"))),
            ),
            ("le.ass", utf_16(&ass, bom, u16::to_le_bytes), None),
            ("be.ass", utf_16(&ass, bom, u16::to_be_bytes), None),
            ("no-bom.ass", utf_16(&ass, "", u16::to_le_bytes), None),
            ("le.srt", utf_16(&srt, bom, u16::to_le_bytes), None),
            (
                "no-bom.srt",
                utf_16(&mostly_japanese, "", u16::to_le_bytes),
                None,
            ),
            ("utf32.ass", utf_32, None),
        ];
        let tmp = std::env::temp_dir().join(format!("hikari-save-encoding-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");
        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::file_bars::install(cx);
            for (name, bytes, edited) in cases {
                let path = tmp.join(name);
                let copy = tmp.join(format!("copy-of-{name}"));
                fs::write(&path, &bytes).unwrap();
                let staged = load_subtitle_file_sync(&path, None, &load_options()).unwrap();
                let id = ws
                    .update(cx, |ws, cx| ws.activate_staged(staged, cx))
                    .unwrap();

                save_document(id, None, cx).unwrap();
                assert_eq!(fs::read(&path).unwrap(), bytes, "{name} saved unedited");

                if edited.is_none() {
                    let as_ass = tmp.join(format!("unedited-{name}.ass"));
                    save_document(id, Some(as_ass.clone()), cx).unwrap();
                    assert_eq!(fs::read(&as_ass).unwrap(), bytes, "{name} as .ass");
                    save_document(id, Some(path.clone()), cx).unwrap();
                }

                let session = ws.read(cx).session_entity(id).unwrap();
                session.update(cx, |s, cx| {
                    let line = s.document().lines().next().expect("a row").id;
                    assert!(s.edit_draft_text(line, b"abc".to_vec(), cx));
                });
                assert_eq!(mixes_encodings(id, cx), edited.is_none(), "{name} asks");
                assert_eq!(save_document(id, None, cx).is_ok(), edited.is_some());
                let refused = edited.is_none();
                assert_eq!(fs::read(&path).unwrap(), edited.unwrap_or(bytes), "{name}");
                if !refused {
                    continue;
                }
                assert!(save_document(id, Some(copy.clone()), cx).is_err());
                let parts = session.read(cx).document().parts().clone();
                let recovered =
                    load_subtitle(&encode_subtitle(&parts, SaveOptions::default()), "ass")
                        .expect("a recovered copy opens");
                let recovered = ws.update(cx, |ws, cx| {
                    ws.create_unsaved(SubtitleDocument::new(recovered.document), cx)
                });
                assert!(save_document(recovered, Some(copy.clone()), cx).is_err());
                assert!(!copy.exists(), "{name} saved as a copy");
            }
        });
        let _ = fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn save_writes_the_document_of_the_window_it_came_from(cx: &mut TestAppContext) {
        let tmp = std::env::temp_dir().join(format!("hikari-save-window-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");
        let paths = ["alpha", "beta"].map(|name| tmp.join(format!("{name}.ass")));

        let windows = [0, 1].map(|_| cx.add_window(|_, _| gpui::Empty));
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            register_document_commands(cx);
        });
        let documents = [0, 1].map(|n| {
            let shell = windows[n]
                .update(cx, |_, window, cx| register_shell_window(window, cx))
                .expect("window");
            ws.update(cx, |w, cx| {
                let id = w.create_unsaved_in(shell, sample_doc(["alpha", "beta"][n]), cx);
                w.set_destination(id, Some(paths[n].clone()), cx);
                w.activate_window(shell, cx);
                id
            })
        });
        assert_eq!(
            ws.read_with(cx, |w, _| w.active_document()),
            Some(documents[1])
        );

        windows[0]
            .update(cx, |_, window, cx| {
                CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, Some(window), cx)
            })
            .expect("window")
            .expect("save");

        let alpha = fs::read_to_string(&paths[0]).expect("alpha is saved");
        assert!(alpha.contains("alpha") && !alpha.contains("beta"));
        assert!(!paths[1].exists(), "beta belongs to the other window");

        let notices = Rc::new(Cell::new(0));
        let posted = notices.clone();
        cx.update(|cx| set_app_log_sink(cx, move |_, _| posted.set(posted.get() + 1)));
        let refused = cx
            .add_window(|_, _| gpui::Empty)
            .update(cx, |_, window, cx| {
                CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, Some(window), cx)
            })
            .expect("window");
        assert!(refused.is_err() && !paths[1].exists());
        assert_eq!(notices.get(), 1, "the user is told nothing was saved");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn undo_to_last_save_commits_the_draft_and_redo_brings_every_step_back(
        cx: &mut TestAppContext,
    ) {
        const TO_LAST_SAVE: &str = "GLOBAL_UNDO_TO_LAST_SAVE";
        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            register_document_commands(cx);
            ws.update(cx, |w, cx| w.create_unsaved(sample_doc("first"), cx));
            let session = ws.read(cx).active_session_entity().expect("session");

            let run = |id: &str, args: Value, cx: &mut App| {
                CommandRegistry::dispatch_global(id, &args, None, cx)
            };
            let append = |text: &str, commit: bool, cx: &mut App| {
                run(
                    "editor.type",
                    json!({ "append": text, "commit": commit }),
                    cx,
                )
                .expect("type");
            };
            let text = |cx: &App| {
                let line = session.read(cx).document().lines().next().expect("line");
                String::from_utf8(line.text.clone()).expect("utf-8")
            };
            let greyed = |cx: &mut App| {
                matches!(
                    run(TO_LAST_SAVE, Value::Null, cx),
                    Err(CommandError::Disabled { .. })
                )
            };

            append("1", true, cx);
            assert!(greyed(cx), "never saved");
            session.update(cx, |s, cx| s.mark_saved(s.session().content_id(), cx));
            append("2", false, cx);
            assert!(greyed(cx), "a draft alone is no step past the save");
            append("", true, cx);
            append("3", false, cx);

            let undone = run(TO_LAST_SAVE, Value::Null, cx).expect("undo to last save");
            assert_eq!(undone["applied"].as_bool(), Some(true));
            assert_eq!(text(cx), "first1");
            assert!(!session.read(cx).is_dirty());
            assert!(greyed(cx), "already at the save");

            for expected in ["first12", "first123"] {
                run("GLOBAL_REDO", Value::Null, cx).expect("redo");
                assert_eq!(text(cx), expected);
            }
        });
    }

    #[gpui::test]
    fn a_moved_document_is_saved_with_its_new_windows_project(cx: &mut TestAppContext) {
        let tmp = std::env::temp_dir().join(format!("hikari-save-project-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let path = tmp.join("moved.ass");
        let [first, second] = [WindowId(0), WindowId(1)];

        cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            register_document_commands(cx);

            for (window, name) in [(first, "First"), (second, "Second")] {
                let root = tmp.join(name);
                fs::create_dir_all(&root).expect("create project folder");
                let project = OpenProject {
                    root,
                    name: name.to_owned(),
                    trusted: true,
                };
                let projects = cx.global::<ProjectsHandle>().0.clone();
                projects.update(cx, |p, cx| p.set_project(window, Some(project), cx));
                for (id, value) in [
                    (
                        ids::SCRIPT_PROPERTIES_TITLE,
                        SettingValue::Text(name.into()),
                    ),
                    (ids::SCRIPT_PROPERTIES_TITLE_ON, SettingValue::Bool(true)),
                ] {
                    put_project_setting(window, id, Some(value), cx).expect("project setting");
                }
            }

            ws.update(cx, |w, cx| {
                let document = w.create_unsaved_in(first, sample_doc("moved"), cx);
                w.set_destination(document, Some(path.clone()), cx);
            });
            let save = |cx: &mut App| {
                CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, None, cx)
                    .expect("save");
                fs::read_to_string(&path).expect("saved")
            };
            assert!(save(cx).contains("Title: First"));

            ws.update(cx, |w, cx| {
                let document = w.active_document().expect("open");
                assert!(w.move_tab(document, second, usize::MAX, cx));
            });
            assert!(save(cx).contains("Title: Second"));
        });
        let _ = fs::remove_dir_all(&tmp);
    }
}
