use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, Global,
    IntoElement, ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px,
};
use hikari_document::{Command, DocumentId, SubtitleDocument};
use hikari_settings::ids;
use hikari_shell::controls::FooterRole;
use hikari_shell::{
    CommandError, CommandRegistry, DialogContent, DialogWindowSpec, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, LastDirMemory, MediaSessionHandle, Modality,
    SaveFileRequest, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle, all_files_filter,
    document_settings_window,
};
use hikari_tools::script_properties::{ScriptInfoChange, script_info_changes};
use hikari_workspace::needs_save_dialog_for_video_name;
use serde_json::{Value, json};

use super::ass_conversion::{
    self, ending_in, format_of, native_extension, own_extension, save_target,
};
use super::dialog_window::{
    accept, body_text, check_box, close, danger_button, default_button, footer, icon, open_hosted,
    palette, plain_button, tr, tr_args,
};
use super::file_menu::{Unsaved, edited_documents, save_failed};
use super::message_box::{DefaultButton, Message, Severity, ask};
use crate::document_commands::{SaveFailure, document_to_save, save_document, try_save_document};

const DISK_QUESTION: &str = "diskSaveQuestion";
const READ_ONLY_QUESTION: &str = "readOnlyQuestion";
const SCRIPT_INFO_ON_SAVE: &str = "scriptInfoOnSave";

pub(super) type Then = Box<dyn FnOnce(&mut App)>;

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
    let title = tr(cx, "documents-save-b54d7141");
    open_hosted(DISK_QUESTION, cx, move |_, cx| {
        let view = cx.new(|cx| DiskQuestion {
            default: cx.focus_handle().tab_stop(true),
            ids: marked,
            names,
            then: Some(then),
            cancelled: Some(cancelled),
        });
        let default = view.read(cx).default.clone();
        let on_reject = view.clone();
        let mut spec = DialogWindowSpec::new("", title);
        spec.modality = Modality::Window;
        spec.default_button = Some(default);
        spec.on_enter = Some(Rc::new(|_, cx| close(DISK_QUESTION, cx)));
        spec.on_reject = Some(Rc::new(move |_, cx| answer(&on_reject, false, cx)));
        (view, spec)
    });
}

pub(super) fn tab_title(id: DocumentId, cx: &App) -> String {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).name(id))
        .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
}

struct DiskQuestion {
    default: FocusHandle,
    ids: Vec<DocumentId>,
    names: String,
    then: Option<Then>,
    cancelled: Option<Then>,
}

fn answer(question: &Entity<DiskQuestion>, save_over: bool, cx: &mut App) {
    let (ids, then, cancelled) = question.update(cx, |q, _| {
        (q.ids.clone(), q.then.take(), q.cancelled.take())
    });
    let (Some(then), Some(cancelled)) = (then, cancelled) else {
        return;
    };
    if !save_over {
        cancelled(cx);
        return;
    }
    let unread = ids
        .into_iter()
        .filter(|&id| !accept_file_on_disk(id, cx))
        .count();
    if unread == 0 {
        then(cx);
        return;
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
    cancelled(cx);
}

fn warning_body(text: SharedString, detail: SharedString, window: &mut Window, cx: &App) -> Div {
    let p = palette(cx);
    let mut row = div().flex().gap(px(16.0)).w(px(420.0)).mt(px(8.0));
    if let Some(glyph) = icon(
        "notice-warning",
        32.0,
        p.raw_warning,
        p.raw_warning,
        window,
        cx,
    ) {
        row = row.child(div().flex_none().child(glyph));
    }
    row.child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .mt(px(4.0))
            .flex_1()
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text),
            )
            .child(div().text_color(p.muted).child(detail)),
    )
}

impl Render for DiskQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let names = [("arg1", self.names.clone())];
        let text = if self.ids.len() == 1 {
            tr_args(
                cx,
                "documents-was-changed-by-another-program-99e9c497",
                &names,
            )
        } else {
            tr_args(cx, "documents-were-changed-by-another-program", &names)
        };
        body_text(warning_body(
            text,
            tr(cx, "documents-saving-writes-over-those-changes"),
            window,
            cx,
        ))
    }
}

impl DialogContent for DiskQuestion {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on_over = cx.entity();
        footer(vec![
            (
                FooterRole::Destructive,
                danger_button(
                    "disk-question-save-over",
                    tr(cx, "documents-save-over-it"),
                    cx,
                    move |_, _, cx| {
                        accept(DISK_QUESTION, cx);
                        answer(&on_over, true, cx);
                    },
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                default_button(
                    "disk-question-cancel",
                    tr(cx, "documents-cancel"),
                    &self.default,
                    |_, _, cx| close(DISK_QUESTION, cx),
                )
                .into_any_element(),
            ),
        ])
    }
}

pub(super) type Answered = Box<dyn FnOnce(bool, &mut App)>;

pub(super) fn warn_read_only(name: String, answered: Answered, cx: &mut App) {
    let title = tr(cx, "documents-save-b54d7141");
    open_hosted(READ_ONLY_QUESTION, cx, move |_, cx| {
        let view = cx.new(|cx| ReadOnlyQuestion {
            default: cx.focus_handle().tab_stop(true),
            name,
            answered: Some(answered),
        });
        let default = view.read(cx).default.clone();
        let on_enter = view.clone();
        let on_reject = view.clone();
        let mut spec = DialogWindowSpec::new("", title);
        spec.modality = Modality::Window;
        spec.default_button = Some(default);
        spec.on_enter = Some(Rc::new(move |_, cx| {
            accept(READ_ONLY_QUESTION, cx);
            choose(&on_enter, true, cx);
        }));
        spec.on_reject = Some(Rc::new(move |_, cx| choose(&on_reject, false, cx)));
        (view, spec)
    });
}

pub(super) fn read_only(path: &std::path::Path) -> bool {
    path.exists()
        && std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

struct ReadOnlyQuestion {
    default: FocusHandle,
    name: String,
    answered: Option<Answered>,
}

fn choose(question: &Entity<ReadOnlyQuestion>, save_as: bool, cx: &mut App) {
    if let Some(answered) = question.update(cx, |q, _| q.answered.take()) {
        answered(save_as, cx);
    }
}

impl Render for ReadOnlyQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        body_text(warning_body(
            tr_args(cx, "documents-is-read-only", &[("arg1", self.name.clone())]),
            tr(cx, "documents-save-it-under-another-name"),
            window,
            cx,
        ))
    }
}

impl DialogContent for ReadOnlyQuestion {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on_save = cx.entity();
        footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "read-only-save-as",
                    tr(cx, "documents-save-as-094d6161"),
                    &self.default,
                    move |_, _, cx| {
                        accept(READ_ONLY_QUESTION, cx);
                        choose(&on_save, true, cx);
                    },
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                plain_button(
                    "read-only-cancel",
                    tr(cx, "documents-cancel"),
                    true,
                    cx,
                    |_, _, cx| close(READ_ONLY_QUESTION, cx),
                )
                .into_any_element(),
            ),
        ])
    }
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
    let native = native_extension(id, cx);
    let extension = native.unwrap_or_else(|| own_extension(format));
    let base = video_to_name_after(id, cx).or_else(|| {
        cx.try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).source_file(id).map(PathBuf::from))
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
        filters: save_filters(extension),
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
            let target = match native {
                Some(extension) => ending_in(path.clone(), extension),
                None => save_target(format, path.clone()),
            };
            confirm_replacing(
                target != path && target.exists(),
                target,
                Box::new(move |target, cx| confirm_conversion(id, target, done, cx)),
                cx,
            );
        }),
    );
}

fn save_filters(own: &'static str) -> Vec<FileFilter> {
    let own_patterns: &[&str] = if own == "txt" {
        &["txt", "sub"]
    } else {
        &[own]
    };
    let mut filters = vec![FileFilter::new(
        "documents-subtitle-file",
        own_patterns.iter().copied(),
    )];
    if own != "ass" {
        filters.push(FileFilter::new("documents-ass-subtitles-ass", ["ass"]));
    }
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
    if read_only(&target) {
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

pub(super) fn save_as(id: DocumentId, then: Then, cx: &mut App) {
    pick_save_path(
        id,
        Box::new(move |path, cx| {
            let Some(path) = path else {
                then(cx);
                return;
            };
            if read_only(&path) {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                warn_read_only(name, again_or(id, then), cx);
                return;
            }
            let (then, cancelled) = shared(then);
            confirm_script_info(
                vec![id],
                Box::new(move |cx| {
                    save_to(id, Some(path), cx);
                    then(cx);
                }),
                cancelled,
                cx,
            );
        }),
        cx,
    );
}

fn shared(then: Then) -> (Then, Then) {
    let cell = std::rc::Rc::new(std::cell::Cell::new(Some(then)));
    let other = cell.clone();
    let run = |cell: std::rc::Rc<std::cell::Cell<Option<Then>>>| -> Then {
        Box::new(move |cx| {
            if let Some(then) = cell.take() {
                then(cx);
            }
        })
    };
    (run(cell), run(other))
}

fn again_or(id: DocumentId, then: Then) -> Answered {
    Box::new(move |again, cx| {
        if again {
            save_as(id, then, cx);
        } else {
            then(cx);
        }
    })
}

fn destination_read_only(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).destination(id).map(read_only))
        .unwrap_or(false)
}

/// The video that names the file, when "Save with the video's name" is on.
fn video_to_name_after(id: DocumentId, cx: &App) -> Option<PathBuf> {
    let window = document_settings_window(id, cx);
    let on = cx.try_global::<SettingsHandle>().is_some_and(|s| {
        s.0.read(cx)
            .boolean(ids::SUBTITLES_SAVE_WITH_VIDEO_NAME, window)
    });
    let shown = cx
        .try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()
        == Some(id);
    if !on || !shown {
        return None;
    }
    let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
    media.timeline().video_path().map(Path::to_path_buf)
}

fn needs_dialog(id: DocumentId, cx: &App) -> bool {
    let video = video_to_name_after(id, cx);
    let destination = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).destination(id));
    needs_save_dialog_for_video_name(video.is_some(), destination, video.as_deref())
}

fn save_now(id: DocumentId) -> Then {
    Box::new(move |cx| save_to(id, None, cx))
}

fn save_to(id: DocumentId, path: Option<PathBuf>, cx: &mut App) {
    if let Err(SaveFailure::Refused(err)) = try_save_document(id, path, cx) {
        save_failed(&err, cx);
    }
}

pub(crate) fn save_active(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let id = document_to_save(window, cx)?;
    if needs_dialog(id, cx) {
        save_as(id, Box::new(|_| {}), cx);
        return Ok(json!({ "picker": true }));
    }
    if destination_read_only(id, cx) {
        let name = tab_title(id, cx);
        warn_read_only(name, again_or(id, Box::new(|_| {})), cx);
        return Ok(json!({ "read_only": true }));
    }
    if asks_over_disk(&[id], cx) {
        confirm_over_disk(
            &[id],
            Box::new(move |cx| confirm_script_info(vec![id], save_now(id), Box::new(|_| {}), cx)),
            Box::new(|_| {}),
            cx,
        );
        return Ok(json!({ "question": true }));
    }
    if asks_script_info(id, cx) {
        confirm_script_info(vec![id], save_now(id), Box::new(|_| {}), cx);
        return Ok(json!({ "question": true }));
    }
    save_document(id, None, cx)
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
                    save_now(doc.id)(cx);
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
    let next: Then = Box::new(move |cx| save_next(queue, cx));
    match route {
        Later::Dialog => save_as(doc.id, next, cx),
        Later::ReadOnly => warn_read_only(doc.title, again_or(doc.id, next), cx),
        Later::ScriptInfo => {
            let (then, cancelled) = shared(next);
            let save = save_now(doc.id);
            confirm_script_info(
                vec![doc.id],
                Box::new(move |cx| {
                    save(cx);
                    then(cx);
                }),
                cancelled,
                cx,
            );
        }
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
                .child(div().child(tr_args(
                    cx,
                    "script-properties-saving-changes-these-script-properties",
                    &[("arg1", self.title.clone())],
                )))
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

            save_as(id, Box::new(|_| {}), cx);
            assert_eq!(fs::read(&existing).expect("kept"), b"KEEP");
            assert_eq!(workspace.read(cx).destination(id), None);

            fs::remove_file(&existing).expect("remove");
            save_as(id, Box::new(|_| {}), cx);
            assert_eq!(workspace.read(cx).destination(id), Some(&*existing));
            assert!(existing.is_file() && !dir.join("name").exists());
        });
        let _ = fs::remove_dir_all(&dir);
    }
}
