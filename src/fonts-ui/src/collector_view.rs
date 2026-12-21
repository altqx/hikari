use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size};
use hikari_fonts::CollectorAction;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    DialogWindowSpec, I18nHandle, close_dialog_window,
    controls::{
        Button, ButtonKind, CheckBox, ControlColours, FieldLook, JoinedEdges, field_frame,
        icon_element, rgba,
    },
    open_dialog_window,
};
use hikari_theme::Colour;
use hikari_theme::ThemeMetrics;

use crate::collector::{CollectorRowView, CollectorStage, FontCollectorEntity};
use crate::widgets::{below, menu_row, popup_frame};

// MUST KILL: body text size duplicated until the typography UiFont reaches L3 crates.
pub(crate) const BODY_TEXT_PX: f32 = 13.33;

pub const FONT_COLLECTOR_DIALOG_ID: &str = "fontCollector";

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

pub(crate) fn tr_count(cx: &App, id: &str, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).runtime().format(id, &args))
        .unwrap_or_else(|| id.to_owned())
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
    start_menu_open: bool,
    focus: FocusHandle,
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
        let path_sub = cx.subscribe_in(
            &path,
            window,
            move |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = state.read(cx).value().to_string();
                    ctrl.update(cx, |c, cx| c.set_path_text(text, cx));
                }
                InputEvent::PressEnter { .. } => this.start(false, window, cx),
                _ => {}
            },
        );
        let observe = cx.observe(&controller, |_, _, cx| cx.notify());
        let own_window = window.window_handle().window_id();
        let ctrl_close = controller.clone();
        let closed = cx.on_window_closed(move |cx, closed| {
            if closed == own_window {
                ctrl_close.update(cx, |c, cx| {
                    if c.stage() != CollectorStage::Running {
                        c.close(cx);
                    }
                });
            }
        });
        Self {
            controller,
            path,
            acknowledge: false,
            start_menu_open: false,
            focus: cx.focus_handle(),
            _subscriptions: vec![path_sub, observe, closed],
        }
    }

    pub fn controller(&self) -> &Entity<FontCollectorEntity> {
        &self.controller
    }

    fn start(&mut self, all_tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.acknowledge = false;
        self.start_menu_open = false;
        let path = self.path.read(cx).value().to_string();
        let refused = self
            .controller
            .update(cx, |c, cx| c.start(Some(&path), all_tabs, cx))
            .err();
        if let Some(refusal) = refused {
            drop(window.prompt(
                gpui::PromptLevel::Warning,
                &refusal.title,
                Some(&refusal.message),
                &[tr(cx, "fonts-close").as_str()],
                cx,
            ));
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let acknowledge = self.acknowledge;
        self.controller
            .update(cx, |c, cx| c.apply(acknowledge, false, cx));
    }

    fn summary(&self, cx: &App) -> String {
        let ctrl = self.controller.read(cx);
        let rows = ctrl.rows();
        if rows.is_empty() {
            return String::new();
        }
        let missing = rows.iter().filter(|r| r.status == "missing").count();
        let bold = rows
            .iter()
            .filter(|r| r.status == "simulated" && r.simulated_bold)
            .count();
        let italic = rows
            .iter()
            .filter(|r| r.status == "simulated" && !r.simulated_bold)
            .count();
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
        let files = match ctrl.files_to_write() {
            0 => rows
                .iter()
                .filter(|r| !r.missing && !r.file.is_empty())
                .map(|r| r.file.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            staged => staged,
        };
        let action = if ctrl.stage() == CollectorStage::Running || files == 0 {
            String::new()
        } else {
            match ctrl.action() {
                CollectorAction::Zip => tr_count(cx, "fonts-zip-archive-adds-file-s", files),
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
        match row.status.as_str() {
            "missing" => tr(cx, "fonts-not-on-this-computer"),
            "simulated" => {
                let what = if row.simulated_bold && row.simulated_italic {
                    tr(cx, "fonts-simulated-bold-and-italic")
                } else if row.simulated_bold {
                    tr(cx, "fonts-simulated-bold")
                } else {
                    tr(cx, "fonts-simulated-italic")
                };
                format!("{} · {what}", row.file)
            }
            _ => row.file.clone(),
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
        let mut row = div()
            .flex()
            .flex_row()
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
                    .relative()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(i > 0, |el| el.border_l_1().border_color(rgba(c.control)))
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
                            ctrl.update(cx, |c, cx| {
                                let from_mkv = c.from_mkv();
                                c.change_options(action, from_mkv, cx);
                            });
                        }
                    })
                    .child(label),
            );
        }
        row.into_any_element()
    }

    fn render_list(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mono = hikari_shell::monospace_family(cx);
        let c = ControlColours::active(cx);
        let rows = self.controller.read(cx).rows().to_vec();
        let log = self.controller.read(cx).log_text().trim().to_owned();
        let small = px(12.0);
        let header = div()
            .flex()
            .flex_row()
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
                    .pl(px(24.0))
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
            let found = row.status == "found";
            let simulated = row.status == "simulated";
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
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(ThemeMetrics::GRID_ROW_HEIGHT))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .text_size(small)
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
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .w(px(174.0 + 24.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(div().size(px(16.0)).flex_shrink_0().children(glyph))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .child(row.family.clone()),
                            )
                            .child(
                                div()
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
            .flex_1()
            .min_h(px(ThemeMetrics::GRID_HEADER_HEIGHT
                + 4.0 * ThemeMetrics::GRID_ROW_HEIGHT
                + 2.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .border_1()
            .border_color(rgba(c.line))
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_review(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ctrl = self.controller.read(cx);
        if ctrl.stage() != CollectorStage::Review {
            return None;
        }
        let c = ControlColours::active(cx);
        let incomplete = ctrl.review_incomplete();
        let action = ctrl.action();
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
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
                )
                .into_any_element(),
        )
    }
}

fn colour(cx: &App, role: impl Fn(&hikari_theme::Roles) -> Colour) -> Colour {
    role(&hikari_shell::active_theme(cx).roles)
}

impl Focusable for FontCollectorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FontCollectorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = hikari_shell::monospace_family(cx);
        let c = ControlColours::active(cx);
        let theme = gpui_component::Theme::global(cx);
        let (font, font_size) = (theme.font_family.clone(), px(BODY_TEXT_PX));
        let (action, stage, from_mkv, from_mkv_enabled, subs_dir, hint, can_show) = {
            let ctrl = self.controller.read(cx);
            (
                ctrl.action(),
                ctrl.stage(),
                ctrl.from_mkv(),
                ctrl.from_mkv_enabled(cx),
                ctrl.use_subs_directory(),
                ctrl.action_hint(cx),
                ctrl.output_folder().is_some_and(|p| p.is_dir()),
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
                .w(px(41.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .flex_shrink_0()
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
                        field_frame(
                            FieldLook {
                                disabled: !path_enabled,
                                editing: path_focused,
                                ..FieldLook::default()
                            },
                            &c,
                        )
                        .flex_1()
                        .min_w(px(150.0))
                        .font_family(mono.clone())
                        .child(
                            Input::new(&self.path)
                                .appearance(false)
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
        let start_label = tr(cx, "fonts-start");
        let close_label = tr(cx, "fonts-close");
        let start_menu = self.start_menu_open.then(|| {
            let enabled = !working && self.controller.read(cx).action() != CollectorAction::Attach;
            popup_frame("font-collector-start-menu-popup", cx)
                .min_w(px(180.0))
                .child(
                    menu_row("font-collector-start-on-tabs", enabled, cx)
                        .child(tr(cx, "fonts-start-on-all-tabs"))
                        .when(enabled, |row| {
                            row.on_click(cx.listener(|this, _, window, cx| {
                                this.start(true, window, cx);
                            }))
                        }),
                )
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.start_menu_open = false;
                    cx.notify();
                }))
                .into_any_element()
        });
        div()
            .id("font-collector-dialog")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .p(px(24.0))
            .gap(px(12.0))
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .font_family(font)
            .text_size(font_size)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if this.start_menu_open {
                        this.start_menu_open = false;
                        cx.notify();
                    } else {
                        close_dialog_window(FONT_COLLECTOR_DIALOG_ID, window, cx);
                    }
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
                            .child(div().text_size(small).text_color(rgba(c.muted)).child(hint)),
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
                        .text_color(rgba(c.muted))
                        .child(summary),
                )
            })
            .children(self.render_review(window, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .child(div().flex_1().flex().when(
                        action != CollectorAction::Check && !attaching,
                        |el| {
                            el.child(
                                Button::new(
                                    "font-collector-show-folder",
                                    tr(cx, "fonts-show-folder"),
                                )
                                .flat()
                                .disabled(!(can_show && !working))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(folder) =
                                            this.controller.read(cx).output_folder()
                                        {
                                            cx.open_with_system(&folder);
                                        }
                                    },
                                )),
                            )
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .child(
                                Button::new("font-collector-start", start_label)
                                    .primary()
                                    .joined(JoinedEdges {
                                        left: false,
                                        right: true,
                                    })
                                    .disabled(working)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start(false, window, cx)
                                    })),
                            )
                            .child(below(
                                Button::new("font-collector-start-menu", "▾")
                                    .primary()
                                    .min_width(24.0)
                                    .joined(JoinedEdges {
                                        left: true,
                                        right: false,
                                    })
                                    .disabled(working)
                                    .no_focus()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.start_menu_open = !this.start_menu_open;
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                start_menu,
                                0.0,
                            )),
                    )
                    .child(Button::new("font-collector-close", close_label).on_click(
                        |_, window, cx| close_dialog_window(FONT_COLLECTOR_DIALOG_ID, window, cx),
                    )),
            )
    }
}

impl FontCollectorView {
    fn choose_path(&mut self, zip: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = std::path::PathBuf::from(self.path.read(cx).value().trim());
        let start = if current.is_dir() {
            current.clone()
        } else {
            current
                .parent()
                .filter(|p| p.is_dir())
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
        };
        let chosen = if zip {
            let name = current
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let receiver = cx.prompt_for_new_path(&start, name.as_deref());
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(path))) = receiver.await else {
                    return;
                };
                let _ = this.update_in(cx, |this, window, cx| this.set_path(path, window, cx));
            })
        } else {
            let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: None,
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update_in(cx, |this, window, cx| this.set_path(path, window, cx));
            })
        };
        chosen.detach();
    }

    fn set_path(&mut self, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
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
    if hikari_shell::raise_dialog_window(FONT_COLLECTOR_DIALOG_ID, cx) {
        return;
    }
    controller.update(cx, |c, cx| c.open(cx));
    let spec = DialogWindowSpec {
        id: FONT_COLLECTOR_DIALOG_ID,
        title: tr(cx, "fonts-collect-fonts").into(),
        size: size(px(773.0), px(488.0)),
        minimum: size(px(560.0), px(400.0)),
        modal: false,
        resizable: true,
    };
    let ctrl = controller.clone();
    open_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| FontCollectorView::new(ctrl.clone(), window, cx)),
        cx,
    );
}

pub(crate) fn text_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| gpui_component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}
