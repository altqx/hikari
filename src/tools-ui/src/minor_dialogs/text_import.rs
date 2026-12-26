use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ass::{
    MAX_TEXT_IMPORT_SIZE, TextImportLine, TextImportOptions, TextImportProblem, import_text,
};
use hikari_document::{SubtitleDocument, SubtitleFormat, add_text_lines, text_import_file};
use hikari_i18n::FluentValue;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    DialogContent, FileDialogOutcome, FileDialogRole, FileDialogService, LastDirMemory,
    LocaleDirectionExt as _, OpenFileRequest, ToastHandle, ToastLevel, WorkspaceHandle,
    program_direction, text_filters,
};
use hikari_subtitle::decode_styles;
use hikari_text_encoding::{encoding_label, reopen_encodings, suggested_encoding, utf8_from};
use serde_json::{Map, Value, json};

use super::kit::{
    self, DialogBody, Palette, body_column, button, checkbox, combo, field_error, input_text,
    label, list_bar, list_frame, menu_heading, mirrored_row, new_input, radio, text_field, tr,
    tr_args,
};
use super::{active_session, set_setting_text, setting_text};

const DIALOG_ID: &str = "textImport";
const PREVIEW_ROWS: usize = 20;
const MAX_OPTION_LENGTH: usize = 16;

pub(super) fn pick_and_open(shell: WindowId, cx: &mut App) {
    choose_file(
        "documents-import-text",
        FileDialogRole::Custom("text"),
        text_filters(),
        shell,
        cx,
        open_path,
    );
}

pub(super) fn choose_file(
    prompt_ftl: &'static str,
    role: FileDialogRole,
    filters: Vec<hikari_shell::FileFilter>,
    shell: WindowId,
    cx: &mut App,
    then: fn(PathBuf, WindowId, &mut App),
) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
    else {
        return;
    };
    let initial_dir = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(role))
        .map(PathBuf::from)
        .unwrap_or_default();
    let prompt = kit::tr(cx, prompt_ftl);
    let request = OpenFileRequest {
        role,
        prompt_ftl: Cow::Borrowed(prompt_ftl),
        filters,
        multiple: false,
        initial_dir: None,
    };
    backend.open_files(
        request,
        initial_dir,
        prompt,
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            if let Some(dir) = path.parent() {
                cx.default_global::<LastDirMemory>()
                    .remember_directory(role, dir.to_path_buf());
            }
            then(path, shell, cx);
        }),
    );
}

pub(super) fn could_not_read(title_ftl: &str, path: &Path, cx: &mut App) {
    let message = format!(
        "{}: {}",
        tr(cx, title_ftl),
        tr_args(
            cx,
            "documents-could-not-read",
            &[("arg1", FluentValue::from(path.display().to_string()))],
        )
    );
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |t, cx| {
            t.push(ToastLevel::Error, message, None, cx);
        });
    }
}

pub(super) fn open_path(path: PathBuf, shell: WindowId, cx: &mut App) {
    let Ok(bytes) = read_capped(&path) else {
        could_not_read("documents-import-text", &path, cx);
        return;
    };
    kit::close_dialog(DIALOG_ID, shell, cx);
    kit::open_dialog(DIALOG_ID, true, shell, cx, move |window, cx| {
        TextImportDialog::new(path, bytes, shell, window, cx)
    });
}

fn read_capped(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut out = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_TEXT_IMPORT_SIZE as u64 + 1)
        .read_to_end(&mut out)?;
    Ok(out)
}

pub(super) struct ImportTarget {
    pub open_file_available: bool,
    pub styles: Vec<SharedString>,
    pub style: usize,
}

pub(super) fn import_target(shell: WindowId, cx: &App) -> ImportTarget {
    let Some((_, entity)) = active_session(shell, cx) else {
        return ImportTarget {
            open_file_available: false,
            styles: Vec::new(),
            style: 0,
        };
    };
    let session = entity.read(cx).session();
    let doc = session.document();
    if doc.parts().format != SubtitleFormat::Ass {
        return ImportTarget {
            open_file_available: false,
            styles: Vec::new(),
            style: 0,
        };
    }
    let mut styles: Vec<SharedString> = Vec::new();
    for style in decode_styles(doc) {
        let name: SharedString = String::from_utf8_lossy(&style.name).into_owned().into();
        if !styles.contains(&name) {
            styles.push(name);
        }
    }
    let active_style = session
        .selection()
        .active
        .and_then(|id| doc.line(id))
        .map(|l| SharedString::from(String::from_utf8_lossy(&l.style).into_owned()));
    let chosen = match active_style {
        Some(s) if styles.contains(&s) => s,
        _ if styles.is_empty() || styles.iter().any(|s| s == "Default") => "Default".into(),
        _ => styles[0].clone(),
    };
    if !styles.contains(&chosen) {
        styles.insert(0, chosen.clone());
    }
    let style = styles.iter().position(|s| *s == chosen).unwrap_or(0);
    ImportTarget {
        open_file_available: true,
        styles,
        style,
    }
}

pub(super) fn add_into_open_file(
    lines: &[TextImportLine],
    style: &str,
    shell: WindowId,
    cx: &mut App,
) -> bool {
    let Some((_, entity)) = active_session(shell, cx) else {
        return false;
    };
    entity.update(cx, |s, cx| {
        s.update_session(cx, |session| {
            add_text_lines(session, lines, style.as_bytes()).is_ok()
        })
    })
}

pub(super) fn open_as_new_file(document: SubtitleDocument, shell: WindowId, cx: &mut App) {
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        ws.update(cx, |ws, cx| {
            ws.create_unsaved_in(shell, document, cx);
        });
    }
}

struct TextImportDialog {
    shell: WindowId,
    focus: FocusHandle,
    default_button: FocusHandle,
    preview_scroll: ScrollHandle,
    file_name: SharedString,
    bytes: Option<Vec<u8>>,
    encoding: String,
    text: Option<String>,
    options: TextImportOptions,
    actor_separator: Entity<InputState>,
    comment_starter: Entity<InputState>,
    lines: Vec<TextImportLine>,
    problem: Option<SharedString>,
    target: ImportTarget,
    into_open_file: bool,
    _subs: Vec<Subscription>,
}

impl TextImportDialog {
    fn new(
        path: PathBuf,
        bytes: Vec<u8>,
        shell: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved: Map<String, Value> =
            serde_json::from_str(&setting_text(ids::TEXT_IMPORT_OPTIONS, shell, cx))
                .unwrap_or_default();
        let mut options = TextImportOptions::default();
        let text_opt = |key: &str, fallback: &str| {
            saved
                .get(key)
                .and_then(Value::as_str)
                .map(|s| s.chars().take(MAX_OPTION_LENGTH).collect())
                .unwrap_or_else(|| fallback.to_owned())
        };
        options.actor_separator = text_opt("actorSeparator", &options.actor_separator);
        options.comment_starter = text_opt("commentStarter", &options.comment_starter);
        if let Some(b) = saved.get("keepBlankLines").and_then(Value::as_bool) {
            options.keep_blank_lines = b;
        }
        if let Some(b) = saved.get("namesCarryOver").and_then(Value::as_bool) {
            options.names_carry_over = b;
        }
        let none = tr(cx, "documents-none");
        let actor_separator = new_input(
            options.actor_separator.clone(),
            Some(none.clone()),
            window,
            cx,
        );
        let comment_starter = new_input(options.comment_starter.clone(), Some(none), window, cx);
        let subs = [&actor_separator, &comment_starter]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.options_changed(cx);
                    }
                })
            })
            .collect();
        let too_large = bytes.len() > MAX_TEXT_IMPORT_SIZE;
        let encoding = if too_large {
            "UTF-8".to_owned()
        } else {
            suggested_encoding(&bytes).unwrap_or_else(|| "UTF-8".to_owned())
        };
        let target = import_target(shell, cx);
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            default_button: cx.focus_handle().tab_stop(true),
            preview_scroll: ScrollHandle::new(),
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
            bytes: (!too_large).then_some(bytes),
            encoding,
            text: None,
            options,
            actor_separator,
            comment_starter,
            lines: Vec::new(),
            problem: None,
            into_open_file: target.open_file_available,
            target,
            _subs: subs,
        };
        this.decode();
        this.reread(cx);
        this
    }

    fn decode(&mut self) {
        self.text = self
            .bytes
            .as_deref()
            .and_then(|b| utf8_from(b, &self.encoding))
            .and_then(|u| String::from_utf8(u).ok());
    }

    fn reread(&mut self, cx: &mut Context<Self>) {
        self.lines.clear();
        self.problem = None;
        if self.bytes.is_none() {
            self.problem = Some(
                tr_args(
                    cx,
                    "documents-the-file-is-larger-than",
                    &[("count", FluentValue::from(MAX_TEXT_IMPORT_SIZE >> 20))],
                )
                .into(),
            );
        } else if let Some(text) = &self.text {
            match import_text(text, &self.options) {
                Ok(lines) => self.lines = lines,
                Err(TextImportProblem::TimecodesFile) => {
                    self.problem = Some(tr(cx, "documents-this-is-a-timecodes-file"))
                }
                Err(TextImportProblem::NoLines) => {
                    self.problem = Some(tr(cx, "documents-the-file-has-no-lines"))
                }
            }
        } else {
            self.problem = Some(
                tr_args(
                    cx,
                    "documents-the-file-isn-t-text",
                    &[("arg1", FluentValue::from(encoding_label(&self.encoding)))],
                )
                .into(),
            );
        }
        cx.notify();
    }

    fn options_changed(&mut self, cx: &mut Context<Self>) {
        let cap = |s: String| s.chars().take(MAX_OPTION_LENGTH).collect::<String>();
        self.options.actor_separator = cap(input_text(&self.actor_separator, cx));
        self.options.comment_starter = cap(input_text(&self.comment_starter, cx));
        set_setting_text(
            ids::TEXT_IMPORT_OPTIONS,
            json!({
                "actorSeparator": self.options.actor_separator,
                "commentStarter": self.options.comment_starter,
                "keepBlankLines": self.options.keep_blank_lines,
                "namesCarryOver": self.options.names_carry_over,
            })
            .to_string(),
            cx,
        );
        self.reread(cx);
    }

    fn encodings(&self) -> Vec<(String, SharedString)> {
        let offered = reopen_encodings();
        let mut rows: Vec<(String, SharedString)> = Vec::new();
        if !offered.iter().any(|e| e.name == self.encoding) {
            rows.push((self.encoding.clone(), encoding_label(&self.encoding).into()));
        }
        rows.extend(
            offered
                .iter()
                .map(|e| (e.name.to_owned(), SharedString::new_static(e.label))),
        );
        rows
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        if self.lines.is_empty() {
            return;
        }
        if self.into_open_file {
            let style = self
                .target
                .styles
                .get(self.target.style)
                .cloned()
                .unwrap_or_else(|| "Default".into());
            if !add_into_open_file(&self.lines, &style, self.shell, cx) {
                return;
            }
        } else {
            let loaded = text_import_file(&self.lines);
            open_as_new_file(SubtitleDocument::new(loaded.document), self.shell, cx);
        }
        kit::finish(DIALOG_ID, self.shell, true, cx);
    }
}

impl Focusable for TextImportDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for TextImportDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "documents-import-text")
    }

    fn natural_width(&self) -> f32 {
        648.0
    }

    fn default_button(&self, _cx: &App) -> Option<FocusHandle> {
        (!self.lines.is_empty()).then(|| self.default_button.clone())
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.import(cx);
    }
}

impl DialogContent for TextImportDialog {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "textImportChooseAnother",
                tr(cx, "documents-choose-another-file"),
                false,
                true,
                move |_, _, cx| {
                    kit::finish(DIALOG_ID, shell, false, cx);
                    pick_and_open(shell, cx);
                },
            )
            .into_any_element(),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        let can_import = !self.lines.is_empty();
        vec![
            button(
                "textImportImport",
                tr(cx, "documents-import"),
                true,
                can_import,
                cx.listener(|this, _, _, cx| this.import(cx)),
            )
            .track_focus(&self.default_button)
            .into_any_element(),
            button(
                "textImportCancel",
                tr(cx, "documents-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

pub(super) fn form_row(caption: SharedString, field: impl IntoElement, cx: &App) -> gpui::Div {
    mirrored_row(cx)
        .items_center()
        .gap(px(12.0))
        .child(label(caption).min_w(px(120.0)))
        .child(field)
}

impl Render for TextImportDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let encodings = self.encodings();
        let labels: Vec<SharedString> = encodings.iter().map(|(_, l)| l.clone()).collect();
        let current = encodings.iter().position(|(n, _)| *n == self.encoding);
        let grid = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(form_row(
                tr(cx, "documents-file"),
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_align_by(&self.file_name)
                    .child(self.file_name.clone()),
                cx,
            ))
            .child(form_row(
                tr(cx, "documents-encoding"),
                combo(
                    "textImportEncoding",
                    tr(cx, "documents-encoding"),
                    &labels,
                    current,
                    Some(214.0),
                    cx.listener(move |this, i: &usize, _, cx| {
                        if let Some((name, _)) = this.encodings().get(*i) {
                            this.encoding = name.clone();
                            this.decode();
                            this.reread(cx);
                        }
                    }),
                ),
                cx,
            ))
            .child(form_row(
                tr(cx, "documents-actor-separator"),
                text_field(
                    tr(cx, "documents-actor-separator"),
                    &self.actor_separator,
                    Some(120.0),
                    false,
                    true,
                    cx,
                ),
                cx,
            ))
            .child(form_row(
                tr(cx, "documents-comment-starter"),
                text_field(
                    tr(cx, "documents-comment-starter"),
                    &self.comment_starter,
                    Some(120.0),
                    false,
                    true,
                    cx,
                ),
                cx,
            ));
        let keep_blank = checkbox(
            "textImportKeepBlank",
            Some(tr(cx, "documents-keep-blank-lines-as-comment")),
            self.options.keep_blank_lines,
            true,
            cx.listener(|this, on: &bool, _, cx| {
                this.options.keep_blank_lines = *on;
                this.options_changed(cx);
            }),
        );
        let carry = checkbox(
            "textImportCarryOver",
            Some(tr(cx, "documents-a-line-without-an-actor")),
            self.options.names_carry_over,
            true,
            cx.listener(|this, on: &bool, _, cx| {
                this.options.names_carry_over = *on;
                this.options_changed(cx);
            }),
        );
        let can_import = !self.lines.is_empty();
        let preview_rows = self.lines.iter().take(PREVIEW_ROWS).map(|line| {
            let text: SharedString = if line.comment {
                tr_args(
                    cx,
                    "documents-comment",
                    &[("arg1", FluentValue::from(line.text.clone()))],
                )
                .into()
            } else {
                line.text.clone().into()
            };
            mirrored_row(cx)
                .px(px(8.0))
                .py(px(2.0))
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(120.0))
                        .flex_none()
                        .text_color(p.muted)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_align_by(&line.actor)
                        .child(line.actor.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if line.comment { p.muted } else { p.text })
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_align_by(&text)
                        .child(text),
                )
        });
        let more = self.lines.len().saturating_sub(PREVIEW_ROWS);
        let styles = self.target.styles.clone();
        let body = body_column(cx)
            .child(grid)
            .child(keep_blank)
            .child(carry)
            .when_some(self.problem.clone(), |d, problem| {
                d.child(field_error(problem))
            })
            .when(can_import, |d| {
                d.child(menu_heading(tr(cx, "documents-preview"), false, cx))
                    .child(
                        list_frame(cx)
                            .rounded(px(4.0))
                            .h(px(150.0))
                            .relative()
                            .child(
                                div()
                                    .id("textImportPreview")
                                    .size_full()
                                    .track_scroll(&self.preview_scroll)
                                    .overflow_y_scroll()
                                    .py(px(4.0))
                                    .children(preview_rows),
                            )
                            .child(list_bar("textImportPreviewBar", &self.preview_scroll, cx)),
                    )
            })
            .when(can_import && more > 0, |d| {
                d.child(div().text_color(p.muted).child(tr_args(
                    cx,
                    "documents-and-more-lines",
                    &[("count", FluentValue::from(more))],
                )))
            })
            .child(menu_heading(
                tr(cx, "documents-add-the-lines-to"),
                false,
                cx,
            ))
            .child(radio(
                "textImportIntoOpen",
                tr(cx, "documents-after-the-last-line-of"),
                self.into_open_file,
                self.target.open_file_available,
                cx.listener(|this, _, _, cx| {
                    this.into_open_file = this.target.open_file_available;
                    cx.notify();
                }),
            ))
            .child(radio(
                "textImportIntoNew",
                tr(cx, "documents-a-new-file"),
                !self.into_open_file,
                true,
                cx.listener(|this, _, _, cx| {
                    this.into_open_file = false;
                    cx.notify();
                }),
            ))
            .when(self.into_open_file, |d| {
                d.child(
                    mirrored_row(cx)
                        .items_center()
                        .gap(px(8.0))
                        .ms_for(program_direction(cx), px(24.0))
                        .child(label(tr(cx, "documents-style")))
                        .child(combo(
                            "textImportStyle",
                            tr(cx, "documents-style"),
                            &styles,
                            Some(self.target.style),
                            Some(220.0),
                            cx.listener(|this, i: &usize, _, cx| {
                                this.target.style = *i;
                                cx.notify();
                            }),
                        )),
                )
            });
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(body)
    }
}
