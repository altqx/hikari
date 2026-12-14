use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, BorrowAppContext as _, Context, FocusHandle, FontWeight, IntoElement,
    ParentElement, Render, SharedString, Styled, WeakEntity, Window, div, prelude::*, px,
};
use hikari_document::DocumentId;
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    LastDirMemory, SaveFileRequest, ToastHandle, ToastLevel, WorkspaceHandle, subtitles_filters,
};
use serde_json::{Value, json};

use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, close_window, danger_button, dialog_chrome, field_box,
    icon, open_dialog, palette, plain_button, primary_button, tr, tr_args, tr_count,
};
use crate::document_commands::save_document;

const QUESTION: &str = "closeQuestion";
const REVIEW: &str = "unsavedChanges";
const ROW_HEIGHT: f32 = 48.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseKind {
    Quit,
    Window,
}

#[derive(Clone)]
struct Unsaved {
    id: DocumentId,
    title: String,
    folder: String,
    untitled: bool,
}

#[derive(Clone)]
struct Choice {
    doc: Unsaved,
    save: bool,
    path: Option<PathBuf>,
}

impl Choice {
    fn save(doc: Unsaved) -> Self {
        Self {
            doc,
            save: true,
            path: None,
        }
    }
}

struct Words {
    title: SharedString,
    many: SharedString,
    one: SharedString,
    save: SharedString,
    discard: SharedString,
}

fn words(kind: CloseKind, n: usize, name: &str, cx: &App) -> Words {
    let name = [("arg1", name.to_owned())];
    let count = i64::try_from(n).unwrap_or(i64::MAX);
    match kind {
        CloseKind::Quit => Words {
            title: tr(cx, "documents-quit"),
            many: tr_count(
                cx,
                "documents-save-the-changes-to-documents-81da8443",
                count,
                &[],
            ),
            one: tr_args(cx, "documents-save-the-changes-to-before-6f9b955f", &name),
            save: tr(cx, "documents-save-and-quit"),
            discard: tr(cx, "documents-quit-without-saving"),
        },
        CloseKind::Window => Words {
            title: tr(cx, "documents-close-window"),
            many: tr_count(
                cx,
                "documents-save-the-changes-to-documents-c7156dc9",
                count,
                &[],
            ),
            one: tr_args(cx, "documents-save-the-changes-to-before-395937c7", &name),
            save: tr(cx, "documents-save-and-close"),
            discard: tr(cx, "documents-close-without-saving"),
        },
    }
}

fn document_title(destination: Option<&std::path::Path>, cx: &App) -> String {
    destination
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
}

fn unsaved_documents(cx: &App) -> Vec<Unsaved> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return Vec::new();
    };
    let ws = ws.read(cx);
    ws.open_documents()
        .iter()
        .filter(|&&id| ws.session(id, cx).is_some_and(|s| s.is_dirty()))
        .map(|&id| {
            let destination = ws.destination(id);
            Unsaved {
                id,
                title: document_title(destination, cx),
                folder: destination
                    .and_then(|p| p.parent())
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                untitled: destination.is_none(),
            }
        })
        .collect()
}

fn active_document(cx: &App) -> Result<DocumentId, CommandError> {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_document())
        .ok_or_else(|| CommandError::Execution("no active document to save".into()))
}

fn is_untitled(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .is_some_and(|ws| ws.0.read(cx).destination(id).is_none())
}

fn save_failed(err: &CommandError, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let message = err.to_string();
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Error, message, None, cx);
        });
    }
}

type Picked = Box<dyn FnOnce(Option<PathBuf>, &mut App)>;

/// Qt's "Save “name” as" file chooser; `done` gets `None` when the user cancels.
fn pick_save_path(id: DocumentId, done: Picked, cx: &mut App) {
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

fn save_as(id: DocumentId, cx: &mut App) {
    pick_save_path(
        id,
        Box::new(move |path, cx| {
            if let Some(path) = path
                && let Err(err) = save_document(id, Some(path), cx)
            {
                save_failed(&err, cx);
            }
        }),
        cx,
    );
}

type Saved = Box<dyn FnOnce(bool, &mut App)>;

/// Saves the chosen documents in order, asking for a file name for untitled ones;
/// `done(false)` when a save fails or a picker is cancelled.
fn save_choices(mut rest: Vec<Choice>, done: Saved, cx: &mut App) {
    while !rest.is_empty() {
        let choice = rest.remove(0);
        if !choice.save {
            continue;
        }
        if choice.doc.untitled && choice.path.is_none() {
            let id = choice.doc.id;
            pick_save_path(
                id,
                Box::new(move |path, cx| match path {
                    Some(path) => {
                        rest.insert(
                            0,
                            Choice {
                                path: Some(path),
                                ..choice
                            },
                        );
                        save_choices(rest, done, cx);
                    }
                    None => done(false, cx),
                }),
                cx,
            );
            return;
        }
        if let Err(err) = save_document(choice.doc.id, choice.path, cx) {
            save_failed(&err, cx);
            done(false, cx);
            return;
        }
    }
    done(true, cx);
}

fn finish_close(cx: &mut App) {
    super::dialog_window::close(QUESTION, cx);
    super::dialog_window::close(REVIEW, cx);
    cx.quit();
}

fn cancel_close(cx: &mut App) {
    if let Some(ui) = super::updates_ui::updates(cx) {
        ui.update(cx, |ui, cx| ui.cancel_restart(cx));
    }
}

fn resolve(choices: Vec<Choice>, cx: &mut App) {
    save_choices(
        choices,
        Box::new(move |saved, cx| {
            if saved {
                finish_close(cx);
            } else if !super::dialog_window::is_open(REVIEW, cx) {
                cancel_close(cx);
            }
        }),
        cx,
    );
}

fn dismiss(window: &mut Window, cx: &mut App) {
    close_window(window);
    cancel_close(cx);
}

/// Qt's single-document `MessageBox` question.
struct CloseQuestion {
    focus: FocusHandle,
    kind: CloseKind,
    doc: Unsaved,
}

fn answer_save(question: &WeakEntity<CloseQuestion>, window: &mut Window, cx: &mut App) {
    let Some(question) = question.upgrade() else {
        return;
    };
    let doc = question.read(cx).doc.clone();
    close_window(window);
    resolve(vec![Choice::save(doc)], cx);
}

impl Render for CloseQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let w = words(self.kind, 1, &self.doc.title, cx);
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
        row = row.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .mt(px(4.0))
                .flex_1()
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(w.one),
                )
                .child(
                    div()
                        .line_height(px(17.0))
                        .text_color(p.muted)
                        .child(tr(cx, "documents-changes-you-don-t-save")),
                ),
        );
        let save_label = if self.doc.untitled {
            tr(cx, "documents-save-as-094d6161")
        } else {
            tr(cx, "documents-save-b54d7141")
        };
        let on_save = cx.entity().downgrade();
        let on_enter = on_save.clone();
        let buttons = vec![
            primary_button(
                "close-question-save",
                save_label,
                true,
                cx,
                move |_, window, cx| answer_save(&on_save, window, cx),
            )
            .into_any_element(),
            danger_button(
                "close-question-discard",
                tr(cx, "documents-don-t-save"),
                cx,
                move |_, _, cx| finish_close(cx),
            )
            .into_any_element(),
            plain_button(
                "close-question-cancel",
                tr(cx, "documents-cancel"),
                true,
                cx,
                |_, window, cx| dismiss(window, cx),
            )
            .into_any_element(),
        ];
        dialog_chrome(
            DialogChrome {
                body: vec![row.into_any_element()],
                leading: Vec::new(),
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            dismiss,
            move |window, cx| answer_save(&on_enter, window, cx),
        )
    }
}

/// Qt's `closeReview` window for several unsaved documents.
struct CloseReview {
    focus: FocusHandle,
    kind: CloseKind,
    choices: Vec<Choice>,
}

fn proceed(review: &WeakEntity<CloseReview>, cx: &mut App) {
    let Some(review) = review.upgrade() else {
        return;
    };
    let choices = review.read(cx).choices.clone();
    resolve(choices, cx);
}

impl CloseReview {
    fn segment(
        &self,
        index: usize,
        save: bool,
        label: SharedString,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let on = self.choices[index].save == save;
        let weak = cx.entity().downgrade();
        let hover = p.hover;
        div()
            .id(("close-choice", index * 2 + usize::from(save)))
            .px(px(10.0))
            .h(px(26.0))
            .flex()
            .items_center()
            .cursor_pointer()
            .min_w(px(86.0))
            .justify_center()
            .when(on, |s| {
                s.bg(p.accent.opacity(0.3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .border_b_2()
                    .border_color(p.accent)
            })
            .when(!on, |s| s.hover(move |s| s.bg(hover)))
            .child(label)
            .on_click(move |_, _, cx| {
                if let Some(this) = weak.upgrade() {
                    this.update(cx, |this, cx| {
                        this.choices[index].save = save;
                        cx.notify();
                    });
                }
            })
    }

    fn choose_file(&self, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let weak = cx.entity().downgrade();
        let id = self.choices[index].doc.id;
        div()
            .id(("close-choose-file", index))
            .px(px(8.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .text_size(px(BODY_TEXT_PX * 12.0 / 13.0))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(tr(cx, "documents-choose-file"))
            .on_click(move |_, _, cx| {
                let weak = weak.clone();
                pick_save_path(
                    id,
                    Box::new(move |path, cx| {
                        if let (Some(path), Some(this)) = (path, weak.upgrade()) {
                            this.update(cx, |this, cx| {
                                this.choices[index].path = Some(path);
                                cx.notify();
                            });
                        }
                    }),
                    cx,
                );
            })
    }

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let choice = &self.choices[index];
        let pending = choice.doc.untitled && choice.path.is_none();
        let folder: SharedString = match &choice.path {
            Some(path) => path.display().to_string().into(),
            None if choice.doc.untitled => tr(cx, "documents-not-saved-yet"),
            None => choice.doc.folder.clone().into(),
        };
        let folder_label = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(BODY_TEXT_PX * 12.0 / 13.0))
            .text_color(p.muted)
            .when(pending, |s| s.italic())
            .child(folder);
        let info = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(folder_label)
            .when(choice.doc.untitled, |s| {
                s.child(self.choose_file(index, cx))
            });
        let toggle = div()
            .flex()
            .flex_none()
            .border_1()
            .border_color(p.line)
            .rounded(px(4.0))
            .overflow_hidden()
            .child(self.segment(index, true, tr(cx, "documents-save-b54d7141"), cx))
            .child(self.segment(index, false, tr(cx, "documents-don-t-save"), cx));
        div()
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .gap(px(12.0))
            .pl(px(10.0))
            .pr(px(14.0))
            .when(index > 0, |s| s.border_t_1().border_color(p.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(choice.doc.title.clone()),
                    )
                    .child(info),
            )
            .child(toggle)
            .into_any_element()
    }
}

impl Render for CloseReview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let n = self.choices.len();
        let first = self
            .choices
            .first()
            .map(|c| c.doc.title.clone())
            .unwrap_or_default();
        let w = words(self.kind, n, &first, cx);
        let saving = self.choices.iter().filter(|c| c.save).count();
        let rows: Vec<_> = (0..n).map(|i| self.row(i, cx)).collect();
        let list_height = (n.min(5) as f32) * ROW_HEIGHT + 2.0;
        let body = vec![
            div()
                .mt(px(6.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(w.many)
                .into_any_element(),
            div()
                .mt(px(-6.0))
                .text_color(p.muted)
                .child(tr(cx, "documents-changes-you-don-t-save"))
                .into_any_element(),
            field_box(cx)
                .id("close-review-rows")
                .flex_1()
                .min_h(px(list_height.min(2.0 * ROW_HEIGHT + 2.0)))
                .overflow_y_scroll()
                .children(rows)
                .into_any_element(),
            div()
                .text_size(px(BODY_TEXT_PX * 12.0 / 13.0))
                .text_color(p.muted)
                .child(tr_args(
                    cx,
                    "documents-saves-discards",
                    &[
                        ("arg1", saving.to_string()),
                        ("arg2", (n - saving).to_string()),
                    ],
                ))
                .into_any_element(),
        ];
        let on_save = cx.entity().downgrade();
        let on_enter = on_save.clone();
        let leading = vec![
            danger_button("close-without-saving", w.discard, cx, move |_, _, cx| {
                finish_close(cx)
            })
            .into_any_element(),
        ];
        let buttons = vec![
            primary_button("close-save-and-close", w.save, true, cx, move |_, _, cx| {
                proceed(&on_save, cx)
            })
            .into_any_element(),
            plain_button(
                "close-cancel",
                tr(cx, "documents-cancel"),
                true,
                cx,
                |_, window, cx| dismiss(window, cx),
            )
            .into_any_element(),
        ];
        dialog_chrome(
            DialogChrome {
                body,
                leading,
                buttons,
                flush: false,
            },
            &self.focus,
            cx,
            dismiss,
            move |_, cx| proceed(&on_enter, cx),
        )
    }
}

fn review(kind: CloseKind, docs: Vec<Unsaved>, cx: &mut App) {
    let n = docs.len();
    let first = docs.first().map(|d| d.title.clone()).unwrap_or_default();
    let title = words(kind, n, &first, cx).title;
    let (id, width, height, resizable) = if n == 1 {
        (QUESTION, 468.0, 146.0, false)
    } else {
        (REVIEW, 608.0, 180.0 + (n.min(5) as f32) * ROW_HEIGHT, true)
    };
    let spec = DialogSpec {
        id,
        title,
        width,
        height,
        resizable,
        activate: true,
    };
    let guard = |window: &mut Window, cx: &mut App| {
        window.on_window_should_close(cx, |_, cx| {
            cancel_close(cx);
            true
        });
    };
    if n == 1 {
        let doc = docs.into_iter().next().expect("one document");
        open_dialog(spec, cx, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            guard(window, cx);
            CloseQuestion { focus, kind, doc }
        });
    } else {
        open_dialog(spec, cx, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            guard(window, cx);
            CloseReview {
                focus,
                kind,
                choices: docs.into_iter().map(Choice::save).collect(),
            }
        });
    }
}

fn request_close(kind: CloseKind, cx: &mut App) -> Value {
    let docs = unsaved_documents(cx);
    let count = docs.len();
    if count == 0 {
        finish_close(cx);
    } else {
        review(kind, docs, cx);
    }
    json!({ "unsaved": count })
}

/// Makes the window manager's close button ask about unsaved documents first.
pub(crate) fn guard_main_window(window: &mut Window, cx: &mut App) {
    window.on_window_should_close(cx, |_, cx| {
        let docs = unsaved_documents(cx);
        if docs.is_empty() {
            cx.quit();
            return true;
        }
        review(CloseKind::Window, docs, cx);
        false
    });
}

pub(crate) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_SAVE_SUBS", |_, _, cx| {
            let id = active_document(cx)?;
            if is_untitled(id, cx) {
                save_as(id, cx);
                return Ok(json!({ "picker": true }));
            }
            save_document(id, None, cx)
        });
        reg.register_handler("GLOBAL_SAVE_SUBS_AS", |_, _, cx| {
            save_as(active_document(cx)?, cx);
            Ok(json!({ "picker": true }))
        });
        reg.register_handler("GLOBAL_SAVE_ALL_SUBS", |_, _, cx| {
            let choices: Vec<_> = unsaved_documents(cx)
                .into_iter()
                .map(Choice::save)
                .collect();
            let count = choices.len();
            save_choices(choices, Box::new(|_, _| {}), cx);
            Ok(json!({ "documents": count }))
        });
        reg.register_handler("GLOBAL_QUIT", |_, _, cx| {
            Ok(request_close(CloseKind::Quit, cx))
        });
        reg.register_handler("GLOBAL_CLOSE_WINDOW", |_, _, cx| {
            Ok(request_close(CloseKind::Window, cx))
        });
    });
}
