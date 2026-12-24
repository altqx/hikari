use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Global, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px,
};
use hikari_document::{Command, DocumentId, SubtitleDocument, SubtitleFormat};
use hikari_hss_session::HSS_EXTENSION;
use hikari_settings::ids;
use hikari_shell::controls::FooterRole;
use hikari_shell::{
    CommandError, CommandRegistry, DialogContent, DialogWindowSpec, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, LastDirMemory, Modality, SaveAnswer,
    SaveFileRequest, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle, all_files_filter,
    document_settings_window, media_session_in, shell_window_handle,
};
use hikari_tools::script_properties::{ScriptInfoChange, script_info_changes};
use hikari_video::sources::is_dummy_video;
use hikari_workspace::needs_save_dialog_for_video_name;
use serde_json::{Value, json};

use super::ass_conversion::{
    self, ending_in, format_of, has_extension, native_extension, own_extension, save_target,
    with_extension_added,
};
use super::dialog_window::{
    accept, body_text, check_box, close, default_button, footer, open_hosted, palette,
    plain_button, spoken_text, tr, tr_args,
};
use super::file_menu::{Unsaved, edited_documents};
use super::hss::{NewFormat, new_format};
use super::hss_bars::{is_read_only_hss, save_copy};
use super::hss_convert::{can_convert, convert};
use super::message_box::{DefaultButton, Message, Severity, ask};
use crate::automation_plugins::formats::{self, document_format, format_to_save, writable_format};
use crate::background_save::{SaveLimits, file_of};
use crate::document_commands::{
    ENCODING_NOT_CHOSEN, SaveFailure, document_to_save, mixes_encodings, save_and_tell,
    save_within, tell_refused,
};
use crate::drive::ask_drive;
use crate::file_bars::choose_encoding;
use crate::tab_media::tab_media;

const DISK_QUESTION: &str = "diskSaveQuestion";
const READ_ONLY_QUESTION: &str = "readOnlyQuestion";
const ENCODING_QUESTION: &str = "saveEncodingQuestion";
const SCRIPT_INFO_ON_SAVE: &str = "scriptInfoOnSave";

pub(super) type Then = Box<dyn FnOnce(&mut App)>;
pub(super) type Answered = Box<dyn FnOnce(bool, &mut App)>;

fn changed_on_disk(id: DocumentId, cx: &mut App) -> bool {
    CommandRegistry::dispatch_global(
        "documents.changed_on_disk",
        &json!({ "document": id.0 }),
        None,
        cx,
    )
    .ok()
    .and_then(|v| v.get("changed").and_then(serde_json::Value::as_bool))
    .unwrap_or(false)
}

fn accept_file_on_disk(id: DocumentId, cx: &mut App) -> bool {
    CommandRegistry::dispatch_global(
        "documents.accept_file_on_disk",
        &json!({ "document": id.0 }),
        None,
        cx,
    )
    .ok()
    .and_then(|v| v.get("ok").and_then(serde_json::Value::as_bool))
    .unwrap_or(false)
}

pub(super) fn asks_over_disk(ids: &[DocumentId], cx: &mut App) -> bool {
    ids.iter().any(|&id| changed_on_disk(id, cx))
}

pub(super) fn confirm_over_disk(ids: &[DocumentId], then: Then, cancelled: Then, cx: &mut App) {
    let marked: Vec<DocumentId> = ids
        .iter()
        .copied()
        .filter(|&id| changed_on_disk(id, cx))
        .collect();
    if marked.is_empty() {
        then(cx);
        return;
    }
    let names = marked
        .iter()
        .map(|&id| format!("“{}”", tab_title(id, cx)))
        .collect::<Vec<_>>()
        .join(", ");
    let names = [("arg1", names)];
    let text = if marked.len() == 1 {
        tr_args(
            cx,
            "documents-was-changed-by-another-program-99e9c497",
            &names,
        )
    } else {
        tr_args(cx, "documents-were-changed-by-another-program", &names)
    };
    let question = Message {
        id: DISK_QUESTION,
        severity: Severity::Warning,
        title: tr(cx, "documents-save-b54d7141"),
        text,
        detail: vec![tr(cx, "documents-saving-writes-over-those-changes")],
        accept: tr(cx, "documents-save-over-it"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Reject,
        destructive: true,
    };
    ask(
        question,
        Box::new(move |save_over, cx| {
            if save_over && accept_files_on_disk(marked, cx) {
                then(cx);
            } else {
                cancelled(cx);
            }
        }),
        cx,
    );
}

/// Takes the changed files as known, so the save may write over them; tells the user when one
/// can't be read.
fn accept_files_on_disk(ids: Vec<DocumentId>, cx: &mut App) -> bool {
    let unread = ids
        .into_iter()
        .filter(|&id| !accept_file_on_disk(id, cx))
        .count();
    if unread == 0 {
        return true;
    }
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let message = format!(
            "{}: {}",
            tr(cx, "documents-save-b54d7141"),
            tr(cx, "editor-the-file-changed-on-disk")
        );
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Warning, message, None, cx);
        });
    }
    false
}

pub(crate) fn tab_title(id: DocumentId, cx: &App) -> String {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).name(id))
        .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
}

pub(super) fn warn_read_only(name: String, answered: Answered, cx: &mut App) {
    let question = Message {
        id: READ_ONLY_QUESTION,
        severity: Severity::Warning,
        title: tr(cx, "documents-save-b54d7141"),
        text: tr_args(cx, "documents-is-read-only", &[("arg1", name)]),
        detail: vec![tr(cx, "documents-save-it-under-another-name")],
        accept: tr(cx, "documents-save-as-094d6161"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Accept,
        destructive: false,
    };
    ask(question, answered, cx);
}

pub(super) fn ask_for_encoding(id: DocumentId, done: SaveAnswer, cx: &mut App) {
    let own_window = cx.try_global::<WorkspaceHandle>().and_then(|h| {
        let ws = h.0.read(cx);
        let shell = ws.window_of(id)?;
        let shown = ws.active_document() == Some(id) && ws.destination(id).is_some();
        shell_window_handle(shell, cx).filter(|_| shown)
    });
    let (accept, reject) = if own_window.is_some() {
        ("documents-other-encoding", Some(tr(cx, "documents-cancel")))
    } else {
        ("documents-ok", None)
    };
    let message = Message {
        id: ENCODING_QUESTION,
        severity: Severity::Warning,
        title: tab_title(id, cx).into(),
        text: tr(cx, ENCODING_NOT_CHOSEN),
        detail: Vec::new(),
        accept: tr(cx, accept),
        reject,
        default: DefaultButton::Accept,
        destructive: false,
    };
    ask(
        message,
        Box::new(move |accepted, cx| {
            done(false, cx);
            if let Some(window) = own_window.filter(|_| accepted) {
                let _ = window.update(cx, |_, window, cx| choose_encoding(window, cx));
            }
        }),
        cx,
    );
}

/// `false` when the drive doesn't answer.
pub(super) fn read_only(path: &Path, cx: &mut App) -> bool {
    let refuses_writes = |path: &Path| {
        path.exists()
            && std::fs::OpenOptions::new()
                .append(true)
                .open(path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
    };
    ask_drive(path, refuses_writes, cx).unwrap_or(false)
}

pub(super) type Picked = Box<dyn FnOnce(Option<PathBuf>, &mut App)>;

/// Qt's "Save “name” as" file chooser; `done` gets `None` when the user cancels.
pub(super) fn pick_save_path(id: DocumentId, done: Picked, cx: &mut App) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
    else {
        done(None, cx);
        return;
    };
    let Some(format) = format_of(id, cx) else {
        done(None, cx);
        return;
    };
    let own = writable_format(id, cx);
    let extension = native_extension(id, cx)
        .or(own.as_ref().map(|own| own.extension()))
        .unwrap_or_else(|| own_extension(format))
        .to_owned();
    let base = video_to_name_after(id, cx).or_else(|| {
        cx.try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).suggested_path(id).map(PathBuf::from))
    });
    let label = tab_title(id, cx);
    let suggested = base
        .as_deref()
        .and_then(Path::file_stem)
        .map_or_else(|| label.clone(), |n| n.to_string_lossy().into_owned());
    let folder = base
        .as_ref()
        .and_then(|p| p.parent().map(PathBuf::from))
        .or_else(|| {
            cx.try_global::<LastDirMemory>()
                .and_then(|m| m.directory_for(FileDialogRole::Subtitles))
                .map(PathBuf::from)
        })
        .unwrap_or_default();
    let title = tr_args(cx, "documents-save-as-15999272", &[("arg1", label)]);
    let request = SaveFileRequest {
        role: FileDialogRole::Subtitles,
        prompt_ftl: Cow::Borrowed("documents-save-as-15999272"),
        filters: save_filters(id, format, cx),
        suggested_name: Some(format!("{suggested}.{extension}")),
        default_extension: None,
        initial_dir: None,
    };
    backend.save_file(
        request,
        folder,
        title,
        cx,
        Box::new(move |outcome, cx| {
            let path = match outcome {
                FileDialogOutcome::Selected(paths) => paths.into_iter().next(),
                FileDialogOutcome::Cancelled | FileDialogOutcome::Error(_) => None,
            };
            let Some(path) = path else {
                done(None, cx);
                return;
            };
            if cx.has_global::<LastDirMemory>() {
                cx.update_global::<LastDirMemory, _>(|m, _| {
                    m.remember_chosen(FileDialogRole::Subtitles, &path, false)
                });
            }
            let target = completed_target(id, format, path.clone(), cx);
            confirm_replacing(
                target != path && ask_drive(&target, Path::exists, cx).unwrap_or(true),
                target,
                Box::new(move |target, cx| confirm_conversion(id, target, done, cx)),
                cx,
            );
        }),
    );
}

/// `path` with the extension of the format it is saved in.
fn completed_target(id: DocumentId, format: SubtitleFormat, path: PathBuf, cx: &App) -> PathBuf {
    let names_a_new_file = ["ass", HSS_EXTENSION]
        .iter()
        .any(|extension| has_extension(&path, extension));
    let converts = has_extension(&path, HSS_EXTENSION) && can_convert(id, cx);
    if converts || (names_a_new_file && new_format(id, cx).is_some()) {
        return path;
    }
    if format_to_save(id, &path, true, cx).is_some() {
        return path;
    }
    if let Some(native) = native_extension(id, cx) {
        return ending_in(path, native);
    }
    match writable_format(id, cx) {
        Some(own) if !has_extension(&path, "ass") => with_extension_added(path, own.extension()),
        _ => save_target(format, path),
    }
}

fn save_filters(id: DocumentId, format: SubtitleFormat, cx: &App) -> Vec<FileFilter> {
    let (own_format, others) = formats::save_filters(id, cx);
    let new = new_format(id, cx);
    let native = native_extension(id, cx);
    let own = native.unwrap_or_else(|| own_extension(format));
    let own_patterns: &[&str] = if own == "txt" {
        &["txt", "sub"]
    } else {
        &[own]
    };
    let offers_ass = match native {
        Some(_) => new.is_some(),
        None => own_format.is_some() || own != "ass",
    };
    let own_filter = own_format.unwrap_or_else(|| {
        FileFilter::new("documents-subtitle-file", own_patterns.iter().copied())
    });
    let mut filters = vec![own_filter];
    if offers_ass {
        filters.push(FileFilter::new("documents-ass-subtitles-ass", ["ass"]));
    }
    if new == Some(NewFormat::Ass) || can_convert(id, cx) {
        filters.push(FileFilter::new(
            "documents-hikarisub-source-hss",
            [HSS_EXTENSION],
        ));
    }
    filters.extend(others);
    filters.push(all_files_filter());
    filters
}

/// The chooser asked about the name it saw, so a file under the completed name needs its own question.
fn confirm_replacing(asks: bool, target: PathBuf, done: Picked, cx: &mut App) {
    if !asks {
        done(Some(target), cx);
        return;
    }
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let message = Message {
        id: "replaceFileQuestion",
        severity: Severity::Warning,
        title: tr(cx, "documents-save-b54d7141"),
        text: tr_args(
            cx,
            "attachments-already-exists-replace-it",
            &[("arg1", name)],
        ),
        detail: Vec::new(),
        accept: tr(cx, "attachments-replace"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    ask(
        message,
        Box::new(move |replace, cx| done(replace.then_some(target), cx)),
        cx,
    );
}

fn confirm_conversion(id: DocumentId, target: Option<PathBuf>, done: Picked, cx: &mut App) {
    let Some(target) = target else {
        done(None, cx);
        return;
    };
    if read_only(&target, cx) {
        done(Some(target), cx);
        return;
    }
    let done = Rc::new(Cell::new(Some(done)));
    let cancelled = Rc::clone(&done);
    let path = target.clone();
    ass_conversion::confirm(
        id,
        &path,
        Box::new(move |cx| {
            if let Some(done) = done.take() {
                done(Some(target), cx);
            }
        }),
        Box::new(move |cx| {
            if let Some(done) = cancelled.take() {
                done(None, cx);
            }
        }),
        cx,
    );
}

pub(super) fn save_as(id: DocumentId, done: SaveAnswer, cx: &mut App) {
    if is_read_only_hss(id, cx) {
        save_copy(id, done, cx);
        return;
    }
    if mixes_encodings(id, cx) {
        ask_for_encoding(id, done, cx);
        return;
    }
    pick_save_path(
        id,
        Box::new(move |path, cx| {
            let Some(path) = path else {
                done(false, cx);
                return;
            };
            if read_only(&path, cx) {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                warn_read_only(name, again_or(id, done), cx);
                return;
            }
            if has_extension(&path, HSS_EXTENSION) && can_convert(id, cx) {
                convert(id, Some(path), done, cx);
                return;
            }
            save_after_script_info(id, Some(path), done, cx);
        }),
        cx,
    );
}

/// `accepted` and `cancelled` halves of a question, of which only one runs.
pub(super) fn either(
    accepted: impl FnOnce(SaveAnswer, &mut App) + 'static,
    done: SaveAnswer,
) -> (Then, Then) {
    let done = Rc::new(Cell::new(Some(done)));
    let other = Rc::clone(&done);
    (
        Box::new(move |cx| {
            if let Some(done) = done.take() {
                accepted(done, cx);
            }
        }),
        Box::new(move |cx| {
            if let Some(done) = other.take() {
                done(false, cx);
            }
        }),
    )
}

fn save_after_script_info(id: DocumentId, path: Option<PathBuf>, done: SaveAnswer, cx: &mut App) {
    let (save, cancelled) = either(move |done, cx| save_to(id, path, done, cx), done);
    confirm_script_info(vec![id], save, cancelled, cx);
}

fn again_or(id: DocumentId, done: SaveAnswer) -> Answered {
    Box::new(move |again, cx| {
        if again {
            save_as(id, done, cx);
        } else {
            done(false, cx);
        }
    })
}

fn destination_read_only(id: DocumentId, cx: &mut App) -> bool {
    file_of(id, cx).is_some_and(|file| read_only(&file, cx))
}

/// The video that names the file, when "Save with the video's name" is on.
fn video_to_name_after(id: DocumentId, cx: &App) -> Option<PathBuf> {
    let window = document_settings_window(id, cx);
    let on = cx.try_global::<SettingsHandle>().is_some_and(|s| {
        s.0.read(cx)
            .boolean(ids::SUBTITLES_SAVE_WITH_VIDEO_NAME, window)
    });
    if !on {
        return None;
    }
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    if workspace.active_in(window) == Some(id) {
        let media = media_session_in(window, cx)?;
        let video = media.read(cx).timeline().video_path();
        return video.map(Path::to_path_buf);
    }
    let video = &tab_media(id, cx)?.video;
    (!video.is_empty() && !is_dummy_video(video)).then(|| PathBuf::from(video))
}

fn needs_dialog(id: DocumentId, cx: &App) -> bool {
    let video = video_to_name_after(id, cx);
    let file = file_of(id, cx);
    needs_save_dialog_for_video_name(video.is_some(), file.as_deref(), video.as_deref())
        || (document_format(id, cx).is_some() && writable_format(id, cx).is_none())
}

fn save_to(id: DocumentId, path: Option<PathBuf>, done: SaveAnswer, cx: &mut App) {
    save_to_within(id, path, SaveLimits::default(), done, cx);
}

pub(super) fn save_to_within(
    id: DocumentId,
    path: Option<PathBuf>,
    limits: SaveLimits,
    done: SaveAnswer,
    cx: &mut App,
) {
    let saved = move |saved: Result<Value, SaveFailure>, cx: &mut App| {
        if let Err(SaveFailure::Refused(why)) = &saved {
            tell_refused(id, why, cx);
        }
        let saved = saved
            .map_err(CommandError::from)
            .inspect_err(|err| eprintln!("saving {id:?}: {err}"));
        done(saved.is_ok(), cx);
    };
    save_within(id, path, limits, Box::new(saved), cx);
}

#[derive(Clone, Copy)]
enum FirstQuestion {
    Encoding,
    Path,
    ReadOnly,
    OverDisk,
    ScriptInfo,
}

fn first_question(id: DocumentId, cx: &mut App) -> Option<FirstQuestion> {
    if mixes_encodings(id, cx) {
        Some(FirstQuestion::Encoding)
    } else if needs_dialog(id, cx) {
        Some(FirstQuestion::Path)
    } else if destination_read_only(id, cx) {
        Some(FirstQuestion::ReadOnly)
    } else if asks_over_disk(&[id], cx) {
        Some(FirstQuestion::OverDisk)
    } else if asks_script_info(id, cx) {
        Some(FirstQuestion::ScriptInfo)
    } else {
        None
    }
}

fn ask_then_save(id: DocumentId, question: FirstQuestion, done: SaveAnswer, cx: &mut App) {
    match question {
        FirstQuestion::Encoding => ask_for_encoding(id, done, cx),
        FirstQuestion::Path => save_as(id, done, cx),
        FirstQuestion::ReadOnly => {
            let name = tab_title(id, cx);
            warn_read_only(name, again_or(id, done), cx);
        }
        FirstQuestion::OverDisk => {
            let (save, cancelled) = either(
                move |done, cx| save_after_script_info(id, None, done, cx),
                done,
            );
            confirm_over_disk(&[id], save, cancelled, cx);
        }
        FirstQuestion::ScriptInfo => save_after_script_info(id, None, done, cx),
    }
}

/// Saves `id`, asking what Save asks; `done` gets whether the file was written.
pub(super) fn save_then(id: DocumentId, done: SaveAnswer, cx: &mut App) {
    match first_question(id, cx) {
        Some(question) => ask_then_save(id, question, done, cx),
        None => save_to(id, None, done, cx),
    }
}

pub(crate) fn save_active(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let id = document_to_save(window, cx)?;
    if let Some(question) = first_question(id, cx) {
        ask_then_save(id, question, Box::new(|_, _| {}), cx);
        return Ok(match question {
            FirstQuestion::Path => json!({ "picker": true }),
            FirstQuestion::ReadOnly => json!({ "read_only": true }),
            FirstQuestion::Encoding | FirstQuestion::OverDisk | FirstQuestion::ScriptInfo => {
                json!({ "question": true })
            }
        });
    }
    save_and_tell(id, None, cx)
        .take()
        .unwrap_or_else(|| Ok(json!({ "saving": true })))
}

enum Later {
    Dialog,
    ReadOnly,
    ScriptInfo,
}

pub(super) fn save_all(cx: &mut App) -> Value {
    let docs = edited_documents(cx);
    let count = docs.len();
    let direct: Vec<DocumentId> = docs
        .iter()
        .filter(|d| !needs_dialog(d.id, cx) && !destination_read_only(d.id, cx))
        .map(|d| d.id)
        .collect();
    confirm_over_disk(
        &direct,
        Box::new(move |cx| {
            let mut later = Vec::new();
            for doc in docs {
                if needs_dialog(doc.id, cx) {
                    later.push((doc, Later::Dialog));
                } else if destination_read_only(doc.id, cx) {
                    later.push((doc, Later::ReadOnly));
                } else if asks_script_info(doc.id, cx) {
                    later.push((doc, Later::ScriptInfo));
                } else {
                    save_to(doc.id, None, Box::new(|_, _| {}), cx);
                }
            }
            save_next(later, cx);
        }),
        Box::new(|_| {}),
        cx,
    );
    json!({ "documents": count })
}

fn save_next(mut queue: Vec<(Unsaved, Later)>, cx: &mut App) {
    if queue.is_empty() {
        return;
    }
    let (doc, route) = queue.remove(0);
    let next: SaveAnswer = Box::new(move |_, cx| save_next(queue, cx));
    match route {
        Later::Dialog => save_as(doc.id, next, cx),
        Later::ReadOnly => warn_read_only(doc.title, again_or(doc.id, next), cx),
        Later::ScriptInfo => save_after_script_info(doc.id, None, next, cx),
    }
}

#[derive(Default)]
struct ScriptInfoApprovals(HashMap<DocumentId, Vec<Vec<u8>>>);

impl Global for ScriptInfoApprovals {}

fn asks_script_info(id: DocumentId, cx: &App) -> bool {
    asks_for_change(id, cx) && !script_info_on_save(id, cx).is_empty()
}

fn asks_for_change(id: DocumentId, cx: &App) -> bool {
    let window = document_settings_window(id, cx);
    cx.try_global::<SettingsHandle>().is_some_and(|s| {
        s.0.read(cx)
            .boolean(ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE, window)
    })
}

fn script_info_on_save(id: DocumentId, cx: &App) -> Vec<ScriptInfoChange> {
    let (Some(ws), Some(settings)) = (
        cx.try_global::<WorkspaceHandle>(),
        cx.try_global::<SettingsHandle>(),
    ) else {
        return Vec::new();
    };
    let window = document_settings_window(id, cx);
    let settings = settings.0.read(cx);
    ws.0.read(cx)
        .session(id, cx)
        .map_or_else(Vec::new, |session| {
            script_info_changes(
                session.document(),
                |key| settings.boolean(key, window),
                |key| settings.text(key, window),
            )
        })
}

pub(super) fn confirm_script_info(
    mut ids: Vec<DocumentId>,
    then: Then,
    cancelled: Then,
    cx: &mut App,
) {
    let Some(id) = (!ids.is_empty()).then(|| ids.remove(0)) else {
        then(cx);
        return;
    };
    let rows = if asks_for_change(id, cx) {
        script_info_on_save(id, cx)
    } else {
        Vec::new()
    };
    if rows.is_empty() {
        confirm_script_info(ids, then, cancelled, cx);
        return;
    }
    let title = tab_title(id, cx);
    let answered: ScriptInfoAnswered = Box::new(move |keys, cx| match keys {
        Some(keys) => {
            cx.default_global::<ScriptInfoApprovals>()
                .0
                .insert(id, keys);
            confirm_script_info(ids, then, cancelled, cx);
        }
        None => cancelled(cx),
    });
    let dialog_title = tr(cx, "script-properties-script-properties");
    open_hosted(SCRIPT_INFO_ON_SAVE, cx, move |_, cx| {
        let view = cx.new(|cx| ScriptInfoQuestion {
            default: cx.focus_handle().tab_stop(true),
            title,
            kept: vec![true; rows.len()],
            rows,
            answered: Some(answered),
        });
        let default = view.read(cx).default.clone();
        let on_enter = view.clone();
        let on_reject = view.clone();
        let mut spec = DialogWindowSpec::new(SCRIPT_INFO_ON_SAVE, dialog_title);
        spec.modality = Modality::Window;
        spec.default_button = Some(default);
        spec.on_enter = Some(Rc::new(move |_, cx| {
            accept_script_info(&on_enter, true, cx)
        }));
        spec.on_reject = Some(Rc::new(move |_, cx| {
            answer_script_info(&on_reject, None, cx)
        }));
        (view, spec)
    });
}

pub(crate) fn apply_script_info_on_save(id: DocumentId, cx: &mut App) {
    let mut changes = script_info_on_save(id, cx);
    let approved = cx.default_global::<ScriptInfoApprovals>().0.remove(&id);
    if asks_for_change(id, cx) {
        let approved = approved.unwrap_or_default();
        changes.retain(|c| approved.contains(&c.key));
    }
    let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id))
    else {
        return;
    };
    if changes.is_empty() {
        return;
    }
    let expected_revision = session.read(cx).session().revision();
    let _ = session.update(cx, |s, cx| {
        s.run(
            Command {
                name: b"Changing the subtitle header".to_vec(),
                expected_revision,
                touches: BTreeSet::new(),
                keep_groups: false,
                apply: move |d: &mut SubtitleDocument| {
                    changes
                        .iter()
                        .all(|c| d.set_script_info(&c.key, c.to.clone()))
                },
            },
            cx,
        )
    });
}

type ScriptInfoAnswered = Box<dyn FnOnce(Option<Vec<Vec<u8>>>, &mut App)>;

struct ScriptInfoQuestion {
    default: FocusHandle,
    title: String,
    rows: Vec<ScriptInfoChange>,
    kept: Vec<bool>,
    answered: Option<ScriptInfoAnswered>,
}

fn answer_script_info(
    question: &Entity<ScriptInfoQuestion>,
    keys: Option<Vec<Vec<u8>>>,
    cx: &mut App,
) {
    if let Some(answered) = question.update(cx, |q, _| q.answered.take()) {
        answered(keys, cx);
    }
}

fn accept_script_info(question: &Entity<ScriptInfoQuestion>, keep_selected: bool, cx: &mut App) {
    let keys = if keep_selected {
        let q = question.read(cx);
        q.rows
            .iter()
            .zip(&q.kept)
            .filter(|(_, kept)| **kept)
            .map(|(row, _)| row.key.clone())
            .collect()
    } else {
        Vec::new()
    };
    accept(SCRIPT_INFO_ON_SAVE, cx);
    answer_script_info(question, Some(keys), cx);
}

fn credit_label(key: &[u8], cx: &App) -> SharedString {
    let id = match key {
        b"Title" => "script-properties-title",
        b"Original Script" => "script-properties-author",
        b"Original Translation" => "script-properties-translator",
        b"Original Editing" => "script-properties-proofreading",
        b"Original Timing" => "script-properties-timer",
        b"Script Updated By" => "script-properties-editing",
        _ => return String::from_utf8_lossy(key).into_owned().into(),
    };
    tr(cx, id)
}

fn credit_value(value: &[u8]) -> SharedString {
    if value.is_empty() {
        "—".into()
    } else {
        String::from_utf8_lossy(value).into_owned().into()
    }
}

impl Render for ScriptInfoQuestion {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let cell = || div().h(px(24.0)).flex().items_center();
        let (mut keys, mut from, mut to) = (
            div().flex().flex_col().gap(px(6.0)),
            div().flex().flex_col().gap(px(6.0)).max_w(px(200.0)),
            div().flex().flex_col().gap(px(6.0)).max_w(px(200.0)),
        );
        for (i, row) in self.rows.iter().enumerate() {
            let this = cx.entity().downgrade();
            keys = keys.child(check_box(
                ("script-info-field", i),
                self.kept[i],
                credit_label(&row.key, cx),
                move |_, cx| {
                    if let Some(q) = this.upgrade() {
                        q.update(cx, |q, cx| {
                            q.kept[i] = !q.kept[i];
                            cx.notify();
                        });
                    }
                },
            ));
            from = from.child(
                cell().text_color(p.muted).child(
                    div()
                        .truncate()
                        .when(!row.from.is_empty(), |d| d.line_through())
                        .child(credit_value(&row.from)),
                ),
            );
            to = to.child(cell().child(div().truncate().child(credit_value(&row.to))));
        }
        body_text(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .w(px(460.0))
                .child(spoken_text(
                    "script-info-changes",
                    tr_args(
                        cx,
                        "script-properties-saving-changes-these-script-properties",
                        &[("arg1", self.title.clone())],
                    ),
                ))
                .child(div().flex().gap(px(12.0)).child(keys).child(from).child(to)),
        )
    }
}

impl DialogContent for ScriptInfoQuestion {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on_ok = cx.entity();
        let on_skip = on_ok.clone();
        footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "script-info-ok",
                    tr(cx, "script-properties-ok"),
                    &self.default,
                    move |_, _, cx| accept_script_info(&on_ok, true, cx),
                )
                .into_any_element(),
            ),
            (
                FooterRole::Action,
                plain_button(
                    "script-info-skip",
                    tr(cx, "script-properties-skip"),
                    true,
                    cx,
                    move |_, _, cx| accept_script_info(&on_skip, false, cx),
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                plain_button(
                    "script-info-cancel",
                    tr(cx, "script-properties-cancel"),
                    true,
                    cx,
                    |_, _, cx| close(SCRIPT_INFO_ON_SAVE, cx),
                )
                .into_any_element(),
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::TestAppContext;
    use hikari_ass::load_ass;
    use hikari_settings::Defaults;
    use hikari_shell::{
        FileDialogBackend, FileDialogCallback, OpenFileRequest, OpenFolderRequest, SettingsEntity,
        WorkspaceEntity, install_shell_globals,
    };

    use super::*;

    struct TypedName(PathBuf);

    impl FileDialogBackend for TypedName {
        fn open_files(
            &self,
            _: OpenFileRequest,
            _: PathBuf,
            _: SharedString,
            _: &mut App,
            _: FileDialogCallback,
        ) {
        }

        fn open_folders(
            &self,
            _: OpenFolderRequest,
            _: PathBuf,
            _: SharedString,
            _: &mut App,
            _: FileDialogCallback,
        ) {
        }

        fn save_file(
            &self,
            _: SaveFileRequest,
            _: PathBuf,
            _: SharedString,
            cx: &mut App,
            on_done: FileDialogCallback,
        ) {
            on_done(FileDialogOutcome::Selected(vec![self.0.clone()]), cx);
        }
    }

    #[gpui::test]
    fn a_typed_name_without_extension_never_replaces_a_file_unasked(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("hikari-typed-name-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        let existing = dir.join("name.ass");
        fs::write(&existing, "KEEP").expect("existing file");
        cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(FileDialogService::new(Arc::new(TypedName(
                dir.join("name"),
            ))));
            let document = SubtitleDocument::new(load_ass(b"[Script Info]\n\n[Events]\n").document);
            let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));

            save_as(id, Box::new(|_, _| {}), cx);
            assert_eq!(fs::read(&existing).expect("kept"), b"KEEP");
            assert_eq!(workspace.read(cx).destination(id), None);

            fs::remove_file(&existing).expect("remove");
            save_as(id, Box::new(|_, _| {}), cx);
            assert_eq!(workspace.read(cx).destination(id), Some(&*existing));
            assert!(existing.is_file() && !dir.join("name").exists());
        });
        let _ = fs::remove_dir_all(&dir);
    }
}
