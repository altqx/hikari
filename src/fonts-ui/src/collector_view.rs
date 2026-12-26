use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window, accesskit, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size};
use hikari_fonts::{CollectorAction, archive_path};
use hikari_i18n::FluentArgs;
use hikari_shell::{
    AppDialog, BackgroundRun, ContextMenuSpec, DialogContent, DialogWindowSpec, FileDialogCallback,
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nEntity, I18nHandle,
    LiteralMenuItem, LocaleDirectionExt as _, MessageBoxSpec, MessageChoice, MessageChoiceRole,
    MessageHost, NoticeSeverity, OpenFolderRequest, RunCard, SaveFileRequest,
    controls::{
        Button, ButtonKind, CheckBox, ControlColours, FieldLook, ScrollBar, field_frame,
        icon_element, rgba,
    },
    dialog_body, dialog_window_handle, program_direction, run_line, show_context_menu,
    show_dialog_window, with_text_menu,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFontStyled as _};

use crate::collector::{
    CollectorConflict, CollectorRowState, CollectorRowView, CollectorStage, CollectorStop,
    FontCollectorEntity,
};

// MUST KILL: body text size duplicated until the typography UiFont reaches L3 crates.
pub(crate) const BODY_TEXT_PX: f32 = 13.33;
const NATURAL_WIDTH: f32 = 725.0;

pub const FONT_COLLECTOR_DIALOG_ID: &str = "fontCollector";
const START_ON_ALL_TABS: &str = "font-collector-start-on-tabs";

const SEGMENT_ACTIONS: [CollectorAction; 5] = [
    CollectorAction::Check,
    CollectorAction::CopyToFolder,
    CollectorAction::LinkToFolder,
    CollectorAction::Zip,
    CollectorAction::Attach,
];

pub(crate) fn tr(cx: &App, id: &str) -> String {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get(id).into_owned())
        .unwrap_or_else(|| id.to_owned())
}

fn tr_format(cx: &App, id: &str, args: &FluentArgs) -> String {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).runtime().format(id, args))
        .unwrap_or_else(|| id.to_owned())
}

pub(crate) fn tr_count(cx: &App, id: &str, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    tr_format(cx, id, &args)
}

pub(crate) fn tr_args(cx: &App, id: &str, pairs: &[(&str, String)]) -> String {
    let mut args = FluentArgs::new();
    for (k, v) in pairs {
        args.set(*k, v.clone());
    }
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).runtime().format(id, &args))
        .unwrap_or_else(|| id.to_owned())
}

/// The Collect fonts window.
pub struct FontCollectorView {
    controller: Entity<FontCollectorEntity>,
    path: Entity<InputState>,
    acknowledge: bool,
    start_focus: FocusHandle,
    rows_scroll: ScrollHandle,
    messages: Entity<MessageHost>,
    _subscriptions: Vec<Subscription>,
}

impl FontCollectorView {
    pub fn new(
        controller: Entity<FontCollectorEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = controller.read(cx).path_text().to_owned();
        let path = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let ctrl = controller.clone();
        let path_sub =
            cx.subscribe_in(&path, window, move |_, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    ctrl.update(cx, |c, cx| c.set_path_text(text, cx));
                }
            });
        let observe = cx.observe(&controller, |_, _, cx| cx.notify());
        let this = cx.entity().downgrade();
        cx.default_global::<CollectorWindow>().0 = Some(this);
        cx.defer(refresh_run_card);
        cx.on_release(|_, cx| cx.defer(refresh_run_card)).detach();
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        Self {
            controller,
            path,
            acknowledge: false,
            start_focus: cx.focus_handle().tab_stop(true),
            rows_scroll: ScrollHandle::new(),
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
            _subscriptions: vec![path_sub, observe],
        }
    }

    pub fn controller(&self) -> &Entity<FontCollectorEntity> {
        &self.controller
    }

    fn start(
        &mut self,
        all_tabs: bool,
        replace: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.acknowledge = false;
        let stopped = self
            .controller
            .update(cx, |c, cx| c.start(all_tabs, replace, cx))
            .err();
        match stopped {
            None => {}
            Some(CollectorStop::ArchiveExists(archive)) => {
                let spec = archive_question(&archive, cx);
                self.ask(spec, window, cx, move |this, answer, window, cx| {
                    if answer == REPLACE {
                        this.start(all_tabs, Some(&archive), window, cx);
                    }
                });
            }
            Some(CollectorStop::Refused {
                message,
                path_needed,
            }) => {
                let spec = MessageBoxSpec {
                    title: tr(cx, "fonts-collect-fonts"),
                    text: message,
                    severity: if path_needed {
                        NoticeSeverity::Warning
                    } else {
                        NoticeSeverity::Error
                    },
                    ..MessageBoxSpec::default()
                };
                self.ask(spec, window, cx, move |this, _, window, cx| {
                    if path_needed {
                        let field = this.path.read(cx).focus_handle(cx);
                        field.focus(window, cx);
                    }
                });
            }
        }
    }

    fn apply(
        &mut self,
        answered: Option<&CollectorConflict>,
        keep_existing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let acknowledged = self.acknowledge;
        let conflict = self.controller.update(cx, |c, cx| {
            c.apply(acknowledged, answered, keep_existing, cx)
        });
        let Some(conflict) = conflict else {
            return;
        };
        let spec = match &conflict {
            CollectorConflict::Archive(archive) => archive_question(archive, cx),
            CollectorConflict::Files { place, names } => {
                existing_question("fonts-font-files-already-exist-in", place, names, cx)
            }
            CollectorConflict::Attached { place, names } => {
                existing_question("fonts-font-s-already-attached-to", place, names, cx)
            }
        };
        self.ask(
            spec,
            window,
            cx,
            move |this, answer, window, cx| match answer {
                REPLACE => this.apply(Some(&conflict), false, window, cx),
                KEEP => this.apply(Some(&conflict), true, window, cx),
                _ => {}
            },
        );
    }

    fn ask(
        &mut self,
        spec: MessageBoxSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
        answered: impl FnOnce(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let this = cx.entity().downgrade();
        let window = window.window_handle();
        self.messages.update(cx, |messages, cx| {
            let answered = move |answer: hikari_shell::MessageBoxOutcome,
                                 _: &mut MessageHost,
                                 cx: &mut Context<MessageHost>| {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            answered(this, &answer.choice_id, window, cx);
                        })
                    });
                });
            };
            messages.ask(spec, Some(Box::new(answered)), cx);
        });
        cx.notify();
    }

    fn summary(&self, cx: &App) -> String {
        let ctrl = self.controller.read(cx);
        let rows = ctrl.rows();
        if rows.is_empty() {
            return String::new();
        }
        let count =
            |wanted: &dyn Fn(&CollectorRowView) -> bool| rows.iter().filter(|r| wanted(r)).count();
        let simulated = |r: &CollectorRowView| r.state == CollectorRowState::Simulated;
        let missing = count(&|r| r.state == CollectorRowState::Missing);
        let bold = count(&|r| simulated(r) && r.simulated_bold);
        let italic = count(&|r| simulated(r) && !r.simulated_bold);
        let mut parts = vec![tr_count(cx, "fonts-font-s", rows.len())];
        if missing > 0 {
            parts.push(tr_count(cx, "fonts-missing", missing));
        }
        if bold > 0 {
            parts.push(tr_count(cx, "fonts-made-bold-by-the-renderer", bold));
        }
        if italic > 0 {
            parts.push(tr_count(cx, "fonts-made-italic-by-the-renderer", italic));
        }
        let files = ctrl.files_to_write();
        let copied_instead = ctrl.files_copied_instead();
        let action = if !ctrl.outcome_text().is_empty() {
            ctrl.outcome_text().to_owned()
        } else if ctrl.stage() == CollectorStage::Running || files == 0 {
            String::new()
        } else {
            match ctrl.review_action() {
                CollectorAction::Zip => tr_count(cx, "fonts-zip-archive-adds-file-s", files),
                CollectorAction::LinkToFolder if copied_instead > 0 => tr_args(
                    cx,
                    "fonts-link-to-a-folder-links-b4f21238",
                    &[
                        ("arg1", tr_count(cx, "fonts-file-s", files - copied_instead)),
                        ("arg2", tr_count(cx, "fonts-file-s", copied_instead)),
                    ],
                ),
                CollectorAction::LinkToFolder => {
                    tr_count(cx, "fonts-link-to-a-folder-links-aeb7f28a", files)
                }
                CollectorAction::CopyToFolder => {
                    tr_count(cx, "fonts-copy-to-a-folder-copies", files)
                }
                CollectorAction::Attach => {
                    tr_count(cx, "fonts-attach-to-subtitles-adds-file", files)
                }
                CollectorAction::Check => String::new(),
            }
        };
        let mut out = parts.join(" · ");
        out.push('.');
        if !action.is_empty() {
            out.push(' ');
            out.push_str(&action);
        }
        out
    }

    fn style_name(row: &CollectorRowView, cx: &App) -> String {
        if row.bold >= 700 && row.italic {
            tr(cx, "fonts-bold-italic-966d8e2f")
        } else if row.bold >= 700 {
            tr(cx, "fonts-bold")
        } else if row.italic {
            tr(cx, "fonts-italic")
        } else if row.bold == 400 {
            tr(cx, "fonts-regular")
        } else {
            tr_args(cx, "fonts-weight", &[("arg1", row.bold.to_string())])
        }
    }

    fn file_text(row: &CollectorRowView, cx: &App) -> String {
        let file = if row.from_video {
            format!("{} · {}", row.file, tr(cx, "fonts-from-the-video"))
        } else {
            row.file.clone()
        };
        match &row.state {
            CollectorRowState::Found => file,
            CollectorRowState::Missing => tr(cx, "fonts-not-on-this-computer"),
            CollectorRowState::NotWritten(reason) => reason.clone(),
            CollectorRowState::Simulated => {
                let what = if row.simulated_bold && row.simulated_italic {
                    tr(cx, "fonts-simulated-bold-and-italic")
                } else if row.simulated_bold {
                    tr(cx, "fonts-simulated-bold")
                } else {
                    tr(cx, "fonts-simulated-italic")
                };
                format!("{file} · {what}")
            }
        }
    }

    fn render_segments(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let ctrl = self.controller.read(cx);
        let current = ctrl.action();
        let working = ctrl.stage() == CollectorStage::Running;
        let labels = [
            tr(cx, "fonts-check-fonts"),
            tr(cx, "fonts-copy-to-a-folder"),
            tr(cx, "fonts-link-to-a-folder"),
            tr(cx, "fonts-zip-archive"),
            tr(cx, "fonts-attach-to-subtitles"),
        ];
        let dir = program_direction(cx);
        let mut row = div()
            .id("font-collector-actions")
            .role(accesskit::Role::TabList)
            .flex()
            .flex_row_for(dir)
            .h(px(24.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(rgba(c.control))
            .overflow_hidden();
        for (i, (action, label)) in SEGMENT_ACTIONS.iter().zip(labels).enumerate() {
            let on = *action == current;
            let action = *action;
            let ctrl = self.controller.clone();
            row = row.child(
                div()
                    .id(("font-collector-action", i))
                    .role(accesskit::Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(on)
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(i > 0 && !dir.is_rtl(), |el| {
                        el.border_l_1().border_color(rgba(c.control))
                    })
                    .when(i > 0 && dir.is_rtl(), |el| {
                        el.border_r_1().border_color(rgba(c.control))
                    })
                    .when(on, |el| {
                        el.bg(rgba(c.select))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(2.0))
                                    .bg(rgba(c.accent)),
                            )
                    })
                    .when(!on && !working, |el| {
                        el.cursor_pointer().hover(move |s| s.bg(rgba(c.hover)))
                    })
                    .text_color(rgba(if working { c.disabled } else { c.text }))
                    .on_click(move |_, _, cx| {
                        if !working {
                            ctrl.update(cx, |c, cx| c.set_action(action, cx));
                        }
                    })
                    .child(div().min_w_0().truncate().child(label)),
            );
        }
        row.into_any_element()
    }

    fn render_list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mono = hikari_theme::UiFont::mono_family(cx);
        let c = ControlColours::active(cx);
        let rows = self.controller.read(cx).rows().to_vec();
        let log = self.controller.read(cx).log_text().trim().to_owned();
        let small = px(12.0);
        let dir = program_direction(cx);
        let header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(12.0))
            .h(px(ThemeMetrics::GRID_HEADER_HEIGHT))
            .px(px(12.0))
            .bg(rgba(c.raised))
            .rounded_t(px(ThemeMetrics::POPUP_RADIUS - 1.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgba(c.muted))
            .child(
                div()
                    .ps_for(dir, px(24.0))
                    .w(px(174.0 + 24.0))
                    .flex_shrink_0()
                    .child(tr(cx, "fonts-font-and-style")),
            )
            .child(div().flex_1().child(tr(cx, "fonts-file")))
            .child(div().child(tr(cx, "fonts-lines")));
        let mut body = div()
            .id("font-collector-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .track_scroll(&self.rows_scroll)
            .overflow_y_scroll();
        if rows.is_empty() {
            let text = if log.is_empty() {
                tr(cx, "fonts-start-lists-the-fonts-the-d6b9e8e7")
            } else {
                log
            };
            body = body.child(
                div()
                    .p(px(12.0))
                    .text_size(small)
                    .text_color(rgba(c.muted))
                    .child(text),
            );
        }
        let danger = c.danger;
        let warning = c.warning;
        for (index, row) in rows.iter().enumerate() {
            let found = row.state == CollectorRowState::Found;
            let simulated = row.state == CollectorRowState::Simulated;
            let status_colour = if found {
                colour(cx, |r| r.success())
            } else if simulated {
                warning
            } else {
                danger
            };
            let glyph = (!found)
                .then(|| {
                    icon_element(
                        if simulated {
                            "notice-warning"
                        } else {
                            "notice-error"
                        },
                        16.0,
                        status_colour,
                        false,
                        window,
                        cx,
                    )
                })
                .flatten();
            let ctrl = self.controller.clone();
            body = body.child(
                div()
                    .id(("font-collector-row", index))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(12.0))
                    .h(px(ThemeMetrics::GRID_ROW_HEIGHT))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .text_size(small)
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgba(c.hover)))
                    .when(!row.notes.is_empty(), |el| {
                        el.tooltip(text_tooltip(row.notes.clone()))
                    })
                    .on_click(move |_, _, cx| {
                        ctrl.update(cx, |c, cx| {
                            c.choose_row(index, cx);
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .gap(px(8.0))
                            .w(px(174.0 + 24.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(div().size(px(16.0)).flex_shrink_0().children(glyph))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(row.family.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgba(c.muted))
                                    .whitespace_nowrap()
                                    .child(Self::style_name(row, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(found || simulated, |el| el.font_family(mono.clone()))
                            .text_color(rgba(if found { c.muted } else { status_colour }))
                            .child(Self::file_text(row, cx)),
                    )
                    .child(
                        div()
                            .min_w(px(40.0))
                            .flex()
                            .justify_end()
                            .font_family(mono.clone())
                            .child(row.lines.to_string()),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .h(px(ThemeMetrics::GRID_HEADER_HEIGHT
                + 10.0 * ThemeMetrics::GRID_ROW_HEIGHT
                + 2.0))
            .flex_grow_1()
            .min_h(px(ThemeMetrics::GRID_HEADER_HEIGHT
                + 4.0 * ThemeMetrics::GRID_ROW_HEIGHT
                + 2.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .border_1()
            .border_color(rgba(c.line))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .child(
                        ScrollBar::vertical("font-collector-rows-bar", &self.rows_scroll).at_edge(),
                    ),
            )
            .into_any_element()
    }

    fn render_running(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ctrl = self.controller.read(cx);
        if ctrl.stage() != CollectorStage::Running {
            return None;
        }
        let c = ControlColours::active(cx);
        let (doing, fraction) = run_progress(ctrl, cx);
        let controller = self.controller.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w_0().truncate().child(doing))
                        .child(
                            div()
                                .text_color(rgba(c.muted))
                                .child(tr(cx, "fonts-closing-the-window-keeps-it")),
                        )
                        .child(
                            div().text_size(px(13.0)).child(
                                Button::new("font-collector-stop", tr(cx, "fonts-stop"))
                                    .flat()
                                    .on_click(move |_, _, cx| controller.read(cx).stop()),
                            ),
                        ),
                )
                .child(run_line(Some(fraction.unwrap_or_default()), cx))
                .into_any_element(),
        )
    }

    fn render_attach_warnings(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let ctrl = self.controller.read(cx);
        if ctrl.stage() != CollectorStage::Review || ctrl.attach_warnings().is_empty() {
            return None;
        }
        let warning = ControlColours::active(cx).warning;
        let row = |text: &String| {
            let icon = icon_element("notice-warning", 16.0, warning, false, window, cx);
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .children(icon)
                .child(div().flex_1().min_w_0().child(text.clone()))
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .text_size(px(12.0))
                .children(ctrl.attach_warnings().iter().map(row))
                .into_any_element(),
        )
    }

    fn render_review(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ctrl = self.controller.read(cx);
        if ctrl.stage() != CollectorStage::Review {
            return None;
        }
        let c = ControlColours::active(cx);
        let incomplete = ctrl.review_incomplete();
        let action = ctrl.review_action();
        let warning = c.warning;
        let text = if incomplete {
            tr(cx, "fonts-some-fonts-were-not-found")
        } else {
            ctrl.review_text().to_owned()
        };
        let (ack_id, apply_id) = match action {
            CollectorAction::Attach => ("fonts-attach-it-incomplete", "fonts-attach-fonts"),
            CollectorAction::Zip => ("fonts-write-it-labelled-incomplete", "fonts-write-archive"),
            CollectorAction::LinkToFolder => {
                ("fonts-link-it-labelled-incomplete", "fonts-link-fonts")
            }
            _ => ("fonts-copy-it-labelled-incomplete", "fonts-copy-fonts"),
        };
        let can_apply = !incomplete || self.acknowledge;
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(ThemeMetrics::HEADER_HEIGHT))
                .pl(px(12.0))
                .pr(px(4.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(rgba(c.raised))
                .text_size(px(12.0))
                .children(icon_element(
                    if incomplete {
                        "notice-warning"
                    } else {
                        "notice-info"
                    },
                    16.0,
                    if incomplete { warning } else { c.text },
                    false,
                    window,
                    cx,
                ))
                .child(div().flex_1().min_w_0().truncate().child(text))
                .when(incomplete, |el| {
                    let view = cx.entity().downgrade();
                    el.child(
                        div().text_size(px(13.0)).child(
                            CheckBox::new("font-collector-acknowledge", tr(cx, ack_id))
                                .checked(self.acknowledge)
                                .on_toggle(move |checked, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.acknowledge = checked;
                                        cx.notify();
                                    });
                                }),
                        ),
                    )
                })
                .child(
                    div().text_size(px(13.0)).child(
                        Button::new("font-collector-apply", tr(cx, apply_id))
                            .kind(ButtonKind::Highlighted)
                            .disabled(!can_apply)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply(None, false, window, cx)
                            })),
                    ),
                )
                .into_any_element(),
        )
    }
}

const REPLACE: &str = "replace";
const KEEP: &str = "keep";
const CANCEL: &str = "cancel";

fn archive_question(archive: &Path, cx: &App) -> MessageBoxSpec {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    MessageBoxSpec {
        title: tr(cx, "fonts-collect-fonts"),
        text: tr_args(cx, "fonts-already-exists", &[("arg1", name.into_owned())]),
        detail: Some(tr(cx, "fonts-writing-the-new-archive-replaces")),
        severity: NoticeSeverity::Warning,
        choices: replace_choices(false, cx),
        ..MessageBoxSpec::default()
    }
}

fn existing_question(id: &str, place: &str, names: &[String], cx: &App) -> MessageBoxSpec {
    const SHOWN: usize = 10;
    let mut args = FluentArgs::new();
    args.set("count", names.len() as i64);
    args.set("arg1", place);
    let text = tr_format(cx, id, &args);
    let mut detail = names[..names.len().min(SHOWN)].join("\n");
    if names.len() > SHOWN {
        detail.push('\n');
        detail.push_str(&tr_count(cx, "fonts-and-more", names.len() - SHOWN));
    }
    MessageBoxSpec {
        title: tr(cx, "fonts-collect-fonts"),
        text,
        detail: Some(detail),
        severity: NoticeSeverity::Warning,
        choices: replace_choices(true, cx),
        ..MessageBoxSpec::default()
    }
}

fn replace_choices(can_keep: bool, cx: &App) -> Vec<MessageChoice> {
    let choice = |id, label, role, default| MessageChoice::new(id, tr(cx, label), role, default);
    let mut choices = vec![choice(
        REPLACE,
        "fonts-replace",
        MessageChoiceRole::Destructive,
        false,
    )];
    if can_keep {
        let action = MessageChoiceRole::Action;
        choices.push(choice(KEEP, "fonts-keep-existing", action, false));
    }
    let reject = MessageChoiceRole::Reject;
    choices.push(choice(CANCEL, "fonts-cancel", reject, true));
    choices
}

fn colour(cx: &App, role: impl Fn(&hikari_theme::Roles) -> Colour) -> Colour {
    role(&hikari_shell::active_theme(cx).roles)
}

impl Focusable for FontCollectorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.start_focus.clone()
    }
}

impl Render for FontCollectorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = hikari_theme::UiFont::mono_family(cx);
        let c = ControlColours::active(cx);
        let theme = gpui_component::Theme::global(cx);
        let (font, font_size) = (theme.font_family.clone(), px(BODY_TEXT_PX));
        let (action, stage, from_mkv, from_mkv_enabled, subs_dir, hint) = {
            let ctrl = self.controller.read(cx);
            (
                ctrl.action(),
                ctrl.stage(),
                ctrl.from_mkv(),
                ctrl.from_mkv_enabled(cx),
                ctrl.use_subs_directory(),
                ctrl.action_hint(cx),
            )
        };
        let working = stage == CollectorStage::Running;
        let zip = action == CollectorAction::Zip;
        let attaching = action == CollectorAction::Attach;
        let path_enabled = !working && action != CollectorAction::Check && !attaching;
        let placeholder = tr(
            cx,
            if zip {
                "fonts-choose-an-archive"
            } else {
                "fonts-choose-a-folder"
            },
        );
        self.path.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
        });
        let path_focused = self.path.read(cx).focus_handle(cx).is_focused(window);
        let small = px(12.0);
        let label = |text: String| {
            div()
                .min_w(px(64.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(small)
                .text_color(rgba(c.muted))
                .child(text)
        };
        let ctrl_subs = self.controller.clone();
        let ctrl_mkv = self.controller.clone();
        let save_row = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .flex_1()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        with_text_menu(
                            field_frame(
                                FieldLook {
                                    disabled: !path_enabled,
                                    editing: path_focused,
                                    ..FieldLook::default()
                                },
                                &c,
                            ),
                            &self.path,
                            window,
                            cx,
                        )
                        .flex_1()
                        .min_w(px(150.0))
                        .font_family(mono.clone())
                        .child(
                            Input::new(&self.path)
                                .appearance(false)
                                .selection_colors(rgba(c.accent), rgba(c.on_accent))
                                .with_size(Size::Size(small / 0.875))
                                .disabled(!path_enabled)
                                .h(px(22.0)),
                        ),
                    )
                    .child(
                        Button::new("font-collector-browse", tr(cx, "fonts-browse"))
                            .flat()
                            .disabled(!path_enabled)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_path(zip, window, cx);
                            })),
                    ),
            )
            .child(
                CheckBox::new(
                    "font-collector-subs-dir",
                    tr(cx, "fonts-write-beside-the-subtitles-in"),
                )
                .checked(subs_dir)
                .disabled(!path_enabled)
                .tooltip(tr(cx, "fonts-beside-the-video-when-the"))
                .on_toggle(move |checked, _, cx| {
                    ctrl_subs.update(cx, |c, cx| c.set_use_subs_directory(checked, cx));
                }),
            )
            .child(
                CheckBox::new(
                    "font-collector-from-mkv",
                    tr(cx, "fonts-take-the-fonts-from-the"),
                )
                .checked(from_mkv)
                .disabled(working || !from_mkv_enabled)
                .on_toggle(move |checked, _, cx| {
                    ctrl_mkv.update(cx, |c, cx| c.set_from_mkv(checked, cx));
                }),
            )
            .when(attaching, |el| {
                el.child(
                    div()
                        .text_size(small)
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "fonts-not-with-attach-to-subtitles")),
                )
            });
        let summary = self.summary(cx);
        let summary_colour = if self.controller.read(cx).outcome_failed() {
            c.warning
        } else {
            c.muted
        };
        let body = div()
            .id("font-collector-dialog")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(rgba(c.text))
            .font_family(font)
            .text_size(font_size)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    close_collector(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.0))
                    .child(label(tr(cx, "fonts-action")))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(4.0))
                            .child(self.render_segments(cx))
                            .child(
                                div()
                                    .type_role(TypeRole::SMALL, cx)
                                    .text_color(rgba(c.muted))
                                    .child(hint),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.0))
                    .child(label(tr(cx, "fonts-save-to")))
                    .child(save_row),
            )
            .child(self.render_list(window, cx))
            .when(!summary.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(small)
                        .text_color(rgba(summary_colour))
                        .child(summary),
                )
            })
            .when(working, |body| body.track_focus(&self.start_focus))
            .children(self.render_running(cx))
            .children(self.render_attach_warnings(window, cx))
            .children(self.render_review(window, cx))
            .child(self.messages.read(cx).box_view().clone());
        dialog_body(NATURAL_WIDTH, body)
    }
}

/// What the check does now and how far it is, once it is known.
fn run_progress(ctrl: &FontCollectorEntity, cx: &App) -> (String, Option<f32>) {
    let (checked, total) = (ctrl.rows().len(), ctrl.faces_to_check());
    if total == 0 {
        return (tr(cx, "fonts-checking-fonts"), None);
    }
    let mut args = FluentArgs::new();
    args.set("arg1", checked.to_string());
    args.set("count", total as i64);
    let doing = tr_format(cx, "fonts-checking-of-font-s", &args);
    (doing, Some(checked as f32 / total as f32))
}

const RUN_CARD_PLACE: u32 = 30;

#[derive(Default)]
struct CollectorWindow(Option<WeakEntity<FontCollectorView>>);

impl Global for CollectorWindow {}

struct CollectorRunCard(Entity<RunCard>);

impl Global for CollectorRunCard {}

fn run_without_window(cx: &App) -> Option<BackgroundRun> {
    let window = cx.try_global::<CollectorWindow>()?.0.as_ref()?;
    let ctrl = cx.try_global::<crate::FontCollectorHandle>()?.0.read(cx);
    if window.upgrade().is_some() || ctrl.stage() != CollectorStage::Running {
        return None;
    }
    let (doing, progress) = run_progress(ctrl, cx);
    Some(BackgroundRun {
        title: tr(cx, "fonts-collecting-fonts").into(),
        doing: doing.into(),
        progress,
        can_stop: true,
    })
}

fn stop_run_without_window(cx: &mut App) {
    if let Some(collector) = cx.try_global::<crate::FontCollectorHandle>() {
        collector.0.read(cx).stop();
    }
}

pub(crate) fn refresh_run_card(cx: &mut App) {
    let run = run_without_window(cx);
    let pinned = cx
        .try_global::<CollectorRunCard>()
        .map(|card| card.0.clone());
    let card = match pinned {
        Some(card) => card,
        None if run.is_none() => return,
        None => {
            let card = RunCard::pin(
                RUN_CARD_PLACE,
                "fontsRunCard",
                "font-collector",
                stop_run_without_window,
                |_, cx| open_font_collector(cx),
                cx,
            );
            cx.set_global(CollectorRunCard(card.clone()));
            card
        }
    };
    card.update(cx, |card, cx| card.show(run, cx));
}

fn close_collector(cx: &mut App) {
    if let Some(handle) = dialog_window_handle(FONT_COLLECTOR_DIALOG_ID, cx) {
        handle.reject(cx);
    }
}

impl AppDialog for FontCollectorView {
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controller.read(cx).stage() != CollectorStage::Running {
            self.start(false, None, window, cx);
        }
    }
}

impl DialogContent for FontCollectorView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (action, working, can_show) = {
            let ctrl = self.controller.read(cx);
            (
                ctrl.action(),
                ctrl.stage() == CollectorStage::Running,
                ctrl.output_folder().is_some_and(Path::is_dir),
            )
        };
        if action == CollectorAction::Check || action == CollectorAction::Attach {
            return Vec::new();
        }
        vec![
            Button::new("font-collector-show-folder", tr(cx, "fonts-show-folder"))
                .flat()
                .disabled(!(can_show && !working))
                .on_click(cx.listener(|this, _, _, cx| {
                    let folder = this.controller.read(cx).output_folder();
                    if let Some(folder) = folder.map(Path::to_path_buf) {
                        cx.open_with_system(&folder);
                    }
                }))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let working = self.controller.read(cx).stage() == CollectorStage::Running;
        let view = cx.entity().downgrade();
        let start = Button::new("font-collector-start", tr(cx, "fonts-start"))
            .primary()
            .track_focus(&self.start_focus)
            .disabled(working)
            .on_click(cx.listener(|this, _, window, cx| this.start(false, None, window, cx)))
            .menu(
                tr(cx, "fonts-more-ways-to-start"),
                move |button, window, cx| {
                    let _ = view.update(cx, |this, cx| this.open_start_menu(button, window, cx));
                },
            );
        vec![
            start.into_any_element(),
            Button::new("font-collector-close", tr(cx, "fonts-close"))
                .on_click(|_, _, cx| close_collector(cx))
                .into_any_element(),
        ]
    }
}

impl FontCollectorView {
    fn open_start_menu(
        &mut self,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on_all_tabs =
            LiteralMenuItem::new(START_ON_ALL_TABS, tr(cx, "fonts-start-on-all-tabs"))
                .enabled(self.controller.read(cx).action() != CollectorAction::Attach);
        let view = cx.entity().downgrade();
        let menu = ContextMenuSpec::new(button.origin, vec![on_all_tabs.into()])
            .below(button)
            .on_activate(move |command, _, window, cx| {
                command == START_ON_ALL_TABS
                    && view
                        .update(cx, |this, cx| this.start(true, None, window, cx))
                        .is_ok()
            });
        show_context_menu(window, cx, menu);
    }

    fn choose_path(&mut self, zip: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = cx
            .try_global::<FileDialogService>()
            .map(|service| service.backend().clone())
        else {
            return;
        };
        let role = FileDialogRole::FontCollector;
        let current = PathBuf::from(self.path.read(cx).value().trim());
        let (folder, name) = if current.is_dir() {
            (Some(current), None)
        } else {
            let name = current
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let parent = current.parent().filter(|p| p.is_dir());
            (parent.map(Path::to_path_buf), name)
        };
        let start = folder.unwrap_or_default();
        let (this, window) = (cx.weak_entity(), window.window_handle());
        let done: FileDialogCallback = Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let path = if zip { archive_path(path) } else { path };
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.set_path(path, window, cx))
            });
        });
        if zip {
            let title = "fonts-select-the-name-of-the";
            let request = SaveFileRequest {
                role,
                prompt_ftl: title.into(),
                filters: vec![FileFilter::new("fonts-archive-files-zip", ["zip"])],
                suggested_name: name,
                default_extension: Some("zip".to_owned()),
                initial_dir: None,
            };
            backend.save_file(request, start, tr(cx, title).into(), cx, done);
        } else {
            let title = "fonts-choose-save-folder";
            let request = OpenFolderRequest {
                role,
                prompt_ftl: title.into(),
                multiple: false,
                initial_dir: None,
            };
            backend.open_folders(request, start, tr(cx, title).into(), cx, done);
        }
    }

    fn set_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let text = path.to_string_lossy().into_owned();
        self.path
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        self.controller
            .update(cx, |c, cx| c.set_path_text(text, cx));
    }
}

/// Opens the Collect fonts window for the active subtitles, or raises it when already open.
pub fn open_font_collector(cx: &mut App) {
    let Some(controller) = cx
        .try_global::<crate::FontCollectorHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    if let Some(handle) = dialog_window_handle(FONT_COLLECTOR_DIALOG_ID, cx) {
        handle.raise(cx);
        return;
    }
    controller.update(cx, |c, cx| c.open(cx));
    let mut spec = DialogWindowSpec::titled(FONT_COLLECTOR_DIALOG_ID, "fonts-collect-fonts");
    spec.resizable = true;
    let closed = controller.clone();
    spec.on_reject = Some(Rc::new(move |_, cx| {
        closed.update(cx, |c, cx| {
            if c.stage() != CollectorStage::Running {
                c.close(cx);
            }
        });
    }));
    show_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| FontCollectorView::new(controller.clone(), window, cx)),
        cx,
    );
}

pub(crate) fn text_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| gpui_component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}
