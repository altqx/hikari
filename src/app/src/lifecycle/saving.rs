use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, Context, Div, FocusHandle, FontWeight, Global, IntoElement, ParentElement, Render,
    SharedString, Styled, WeakEntity, Window, div, prelude::*, px,
};
use hikari_document::{Command, DocumentId, SubtitleDocument};
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{FooterRole, focus_as_tab};
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    LastDirMemory, SaveFileRequest, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle,
    subtitles_filters,
};
use hikari_tools::script_properties::{ScriptInfoChange, script_info_changes};
use serde_json::{Value, json};

use super::dialog_window::{
    DialogChrome, DialogSpec, check_box, close_window, danger_button, default_button,
    dialog_chrome, footer, icon, open_dialog, palette, plain_button, tr, tr_args,
};
use super::file_menu::{
    Unsaved, active_document, document_title, is_untitled, save_failed, unsaved_documents,
};
use crate::document_commands::save_document;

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
    let spec = DialogSpec {
        id: "diskSaveQuestion",
        title: tr(cx, "documents-save-b54d7141"),
        width: 468.0,
        height: 146.0,
        resizable: false,
        activate: true,
    };
    open_dialog(spec, cx, move |window, cx| {
        let focus = cx.focus_handle();
        let default = cx.focus_handle().tab_stop(true);
        focus_as_tab(&default, window, cx);
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            answer(&this, false, cx);
            true
        });
        DiskQuestion {
            focus,
            default,
            ids: marked,
            names,
            then: Some(then),
            cancelled: Some(cancelled),
        }
    });
}

pub(super) fn tab_title(id: DocumentId, cx: &App) -> String {
    let ws = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx));
    ws.and_then(|ws| {
        ws.destination(id)
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| ws.title(id).map(str::to_owned))
    })
    .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
}

struct DiskQuestion {
    focus: FocusHandle,
    default: FocusHandle,
    ids: Vec<DocumentId>,
    names: String,
    then: Option<Then>,
    cancelled: Option<Then>,
}

fn answer(question: &WeakEntity<DiskQuestion>, save_over: bool, cx: &mut App) {
    let Some(question) = question.upgrade() else {
        return;
    };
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

fn close_answering(
    question: &WeakEntity<DiskQuestion>,
    save_over: bool,
    window: &mut Window,
    cx: &mut App,
) {
    answer(question, save_over, cx);
    close_window(window);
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
        let row = warning_body(
            text,
            tr(cx, "documents-saving-writes-over-those-changes"),
            window,
            cx,
        );
        let this = cx.entity().downgrade();
        let (on_over, on_cancel, on_escape, on_enter) =
            (this.clone(), this.clone(), this.clone(), this);
        let buttons = footer(vec![
            (
                FooterRole::Destructive,
                danger_button(
                    "disk-question-save-over",
                    tr(cx, "documents-save-over-it"),
                    cx,
                    move |_, window, cx| close_answering(&on_over, true, window, cx),
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                default_button(
                    "disk-question-cancel",
                    tr(cx, "documents-cancel"),
                    &self.default,
                    move |_, window, cx| close_answering(&on_cancel, false, window, cx),
                )
                .into_any_element(),
            ),
        ]);
        dialog_chrome(
            DialogChrome {
                body: vec![row.into_any_element()],
                leading: Vec::new(),
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            move |window, cx| close_answering(&on_escape, false, window, cx),
            move |window, cx| close_answering(&on_enter, false, window, cx),
        )
    }
}

pub(super) type Answered = Box<dyn FnOnce(bool, &mut App)>;

pub(super) fn warn_read_only(name: String, answered: Answered, cx: &mut App) {
    let spec = DialogSpec {
        id: "readOnlyQuestion",
        title: tr(cx, "documents-save-b54d7141"),
        width: 468.0,
        height: 146.0,
        resizable: false,
        activate: true,
    };
    open_dialog(spec, cx, move |window, cx| {
        let focus = cx.focus_handle();
        let default = cx.focus_handle().tab_stop(true);
        focus_as_tab(&default, window, cx);
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            choose(&this, false, cx);
            true
        });
        ReadOnlyQuestion {
            focus,
            default,
            name,
            answered: Some(answered),
        }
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
    focus: FocusHandle,
    default: FocusHandle,
    name: String,
    answered: Option<Answered>,
}

fn choose(question: &WeakEntity<ReadOnlyQuestion>, save_as: bool, cx: &mut App) {
    let answered = question
        .upgrade()
        .and_then(|q| q.update(cx, |q, _| q.answered.take()));
    if let Some(answered) = answered {
        answered(save_as, cx);
    }
}

fn close_choosing(
    question: &WeakEntity<ReadOnlyQuestion>,
    save_as: bool,
    window: &mut Window,
    cx: &mut App,
) {
    close_window(window);
    choose(question, save_as, cx);
}

impl Render for ReadOnlyQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = warning_body(
            tr_args(cx, "documents-is-read-only", &[("arg1", self.name.clone())]),
            tr(cx, "documents-save-it-under-another-name"),
            window,
            cx,
        );
        let this = cx.entity().downgrade();
        let (on_save, on_cancel, on_escape, on_enter) =
            (this.clone(), this.clone(), this.clone(), this);
        let buttons = footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "read-only-save-as",
                    tr(cx, "documents-save-as-094d6161"),
                    &self.default,
                    move |_, window, cx| close_choosing(&on_save, true, window, cx),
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
                    move |_, window, cx| close_choosing(&on_cancel, false, window, cx),
                )
                .into_any_element(),
            ),
        ]);
        dialog_chrome(
            DialogChrome {
                body: vec![row.into_any_element()],
                leading: Vec::new(),
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            move |window, cx| close_choosing(&on_escape, false, window, cx),
            move |window, cx| close_choosing(&on_enter, true, window, cx),
        )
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
    let destination = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).destination(id).map(PathBuf::from));
    let label = document_title(destination.as_deref(), cx);
    let suggested = destination
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{label}.ass"));
    let folder = destination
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
        filters: subtitles_filters(),
        suggested_name: Some(suggested),
        default_extension: Some("ass".to_owned()),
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
            if let Some(path) = &path
                && cx.has_global::<LastDirMemory>()
            {
                cx.update_global::<LastDirMemory, _>(|m, _| {
                    m.remember_chosen(FileDialogRole::Subtitles, path, false)
                });
            }
            done(path, cx);
        }),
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
                let name = document_title(Some(&path), cx);
                warn_read_only(name, again_or(id, then), cx);
                return;
            }
            let (then, cancelled) = shared(then);
            confirm_script_info(
                vec![id],
                Box::new(move |cx| {
                    if let Err(err) = save_document(id, Some(path), cx) {
                        save_failed(&err, cx);
                    }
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

fn save_now(id: DocumentId) -> Then {
    Box::new(move |cx| {
        if let Err(err) = save_document(id, None, cx) {
            save_failed(&err, cx);
        }
    })
}

pub(super) fn save_active(cx: &mut App) -> Result<Value, CommandError> {
    let id = active_document(cx)?;
    if is_untitled(id, cx) {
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
    let docs = unsaved_documents(cx);
    let count = docs.len();
    let direct: Vec<DocumentId> = docs
        .iter()
        .filter(|d| !d.untitled && !destination_read_only(d.id, cx))
        .map(|d| d.id)
        .collect();
    confirm_over_disk(
        &direct,
        Box::new(move |cx| {
            let mut later = Vec::new();
            for doc in docs {
                if doc.untitled {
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

// MUST KILL: becomes hikari_shell::document_settings_window(id, cx) once W29's projects land.
fn settings_window(_id: DocumentId, _cx: &App) -> WindowId {
    WindowId(0)
}

fn asks_for_change(id: DocumentId, cx: &App) -> bool {
    let window = settings_window(id, cx);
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
    let window = settings_window(id, cx);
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
    let spec = DialogSpec {
        id: "scriptInfoOnSave",
        title: tr(cx, "script-properties-script-properties"),
        width: 508.0,
        height: 118.0 + 30.0 * rows.len() as f32,
        resizable: false,
        activate: true,
    };
    open_dialog(spec, cx, move |window, cx| {
        let focus = cx.focus_handle();
        let default = cx.focus_handle().tab_stop(true);
        focus_as_tab(&default, window, cx);
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            answer_script_info(&this, None, cx);
            true
        });
        ScriptInfoQuestion {
            focus,
            default,
            title,
            kept: vec![true; rows.len()],
            rows,
            answered: Some(answered),
        }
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
    focus: FocusHandle,
    default: FocusHandle,
    title: String,
    rows: Vec<ScriptInfoChange>,
    kept: Vec<bool>,
    answered: Option<ScriptInfoAnswered>,
}

fn answer_script_info(
    question: &WeakEntity<ScriptInfoQuestion>,
    keys: Option<Vec<Vec<u8>>>,
    cx: &mut App,
) {
    let answered = question
        .upgrade()
        .and_then(|q| q.update(cx, |q, _| q.answered.take()));
    if let Some(answered) = answered {
        answered(keys, cx);
    }
}

enum ScriptInfoChoice {
    Ok,
    Skip,
    Cancel,
}

fn finish_script_info(
    question: &WeakEntity<ScriptInfoQuestion>,
    choice: ScriptInfoChoice,
    window: &mut Window,
    cx: &mut App,
) {
    let keys = match choice {
        ScriptInfoChoice::Ok => question.upgrade().map(|q| {
            let q = q.read(cx);
            q.rows
                .iter()
                .zip(&q.kept)
                .filter(|(_, kept)| **kept)
                .map(|(row, _)| row.key.clone())
                .collect()
        }),
        ScriptInfoChoice::Skip => Some(Vec::new()),
        ScriptInfoChoice::Cancel => None,
    };
    close_window(window);
    answer_script_info(question, keys, cx);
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
        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w(px(460.0))
            .child(div().child(tr_args(
                cx,
                "script-properties-saving-changes-these-script-properties",
                &[("arg1", self.title.clone())],
            )))
            .child(div().flex().gap(px(12.0)).child(keys).child(from).child(to));
        let this = cx.entity().downgrade();
        let (on_ok, on_skip, on_cancel, on_escape, on_enter) =
            (this.clone(), this.clone(), this.clone(), this.clone(), this);
        let buttons = footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "script-info-ok",
                    tr(cx, "script-properties-ok"),
                    &self.default,
                    move |_, window, cx| {
                        finish_script_info(&on_ok, ScriptInfoChoice::Ok, window, cx)
                    },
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
                    move |_, window, cx| {
                        finish_script_info(&on_skip, ScriptInfoChoice::Skip, window, cx)
                    },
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
                    move |_, window, cx| {
                        finish_script_info(&on_cancel, ScriptInfoChoice::Cancel, window, cx)
                    },
                )
                .into_any_element(),
            ),
        ]);
        dialog_chrome(
            DialogChrome {
                body: vec![body.into_any_element()],
                leading: Vec::new(),
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            move |window, cx| finish_script_info(&on_escape, ScriptInfoChoice::Cancel, window, cx),
            move |window, cx| finish_script_info(&on_enter, ScriptInfoChoice::Ok, window, cx),
        )
    }
}
