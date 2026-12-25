use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    ClickEvent, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, accesskit, canvas, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Textarea, TextareaState};
use hikari_ai::agent_controller::AgentController;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, ControlColours, ToolButton, ToolFill, focus_outline, tab_focused, with_tooltip,
};
use hikari_shell::{TextMenu, active_theme, colour_to_rgba, panel_padding_px, program_direction};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use super::popups::{
    PopupAnchors, chip_remove_button, chooser_button, file_chip, mode_name_id, track_bounds,
};
use super::{
    AGENT_COMPOSER_RADIUS_PX, AgentPanelView, COMPOSER_LINE_HEIGHT, COMPOSER_TEXT_INSET,
    visible_file_chips,
};
use crate::direction::{flow_row, padded};
use crate::{tr_cx, tr_fmt_cx};

pub struct ComposerView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    composer: Entity<TextareaState>,
    anchors: Rc<PopupAnchors>,
    placeholder: SharedString,
    measured_height: Rc<Cell<Option<Pixels>>>,
    measuring: Rc<Cell<bool>>,
    render_count: Cell<usize>,
}

impl ComposerView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        controller: AgentController,
        composer: Entity<TextareaState>,
        anchors: Rc<PopupAnchors>,
    ) -> Self {
        Self {
            panel,
            controller,
            composer,
            anchors,
            placeholder: SharedString::default(),
            measured_height: Rc::new(Cell::new(None)),
            measuring: Rc::new(Cell::new(true)),
            render_count: Cell::new(0),
        }
    }

    pub(super) fn measured_height(&self) -> Option<Pixels> {
        self.measured_height.get()
    }

    pub(super) fn set_measuring(&self, measuring: bool) {
        self.measuring.set(measuring);
    }

    pub(super) fn set_placeholder(&mut self, placeholder: SharedString, cx: &mut Context<Self>) {
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.measured_height.set(None);
            cx.notify();
        }
    }

    pub(super) fn notify_changed(&mut self, cx: &mut Context<Self>) {
        self.measured_height.set(None);
        cx.notify();
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let roles = active_theme(cx).roles;
        let colours = ControlColours::active(cx);
        let ready = self.controller.ready();
        let open_thread = self.controller.thread();
        let mode = open_thread
            .as_ref()
            .map(|t| t.mode.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "auto".to_owned());
        let attached = open_thread
            .as_ref()
            .map(|t| t.attached.clone())
            .unwrap_or_default();
        let (shown_chips, hidden_chips) = visible_file_chips(&attached);

        let active_title = self.controller.active_title();
        let show_chips = !active_title.is_empty() || !attached.is_empty();
        let mut chips_row = flow_row(cx).flex_wrap().gap(px(4.0));
        if !active_title.is_empty() {
            let note = attached.is_empty().then(|| tr_cx(cx, "agent-active-tab"));
            chips_row = chips_row.child(file_chip(
                "agentActiveTab",
                active_title,
                note,
                true,
                window,
                cx,
            ));
        }
        for chip in shown_chips {
            let doc_id = chip.id;
            let panel = self.panel.clone();
            chips_row = chips_row.child(
                padded(
                    file_chip(
                        ("agentChip", doc_id as usize),
                        chip.title.clone(),
                        None,
                        false,
                        window,
                        cx,
                    ),
                    6.0,
                    2.0,
                    cx,
                )
                .child(chip_remove_button(&chip.title, window, cx).on_click(
                    move |_: &ClickEvent, window, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.detach_document(doc_id, window, cx);
                        });
                    },
                )),
            );
        }
        if hidden_chips > 0 {
            let mut args = FluentArgs::new();
            args.set("count", hidden_chips as i64);
            let panel = self.panel.clone();
            chips_row = chips_row.child(
                flow_row(cx)
                    .id("agentMoreFiles")
                    .role(accesskit::Role::Button)
                    .aria_label(tr_fmt_cx(cx, "agent-more-attached-file-s", &args))
                    .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                    .px(px(6.0))
                    .items_center()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .child(tr_fmt_cx(cx, "agent-more", &args))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.open_attach_menu(false, window, cx);
                        });
                    }),
            );
        }

        let composer_focus = self.composer.read(cx).focus_handle(cx);
        let composer_menu = TextMenu::new(&self.composer, window, cx);
        let composer_focused = composer_focus.is_focused(window) && !composer_menu.is_open(cx);
        let composer_border = if composer_focused {
            colour_to_rgba(roles.accent())
        } else {
            colour_to_rgba(colours.field_border())
        };
        let can_attach = ready && !self.controller.attachable().is_empty();
        let running = open_thread.as_ref().is_some_and(|t| t.running);
        let has_text = ready && !self.composer.read(cx).value().trim().is_empty();
        let stops = running && !has_text;
        let send_enabled = running || has_text;
        let composer_ink = if ready {
            roles.text()
        } else {
            roles.disabled()
        };
        let shows_hint = self.composer.read(cx).value().is_empty();
        let hint = shows_hint.then(|| {
            let ink = if ready {
                roles.muted()
            } else {
                roles.disabled()
            };
            div()
                .px(px(COMPOSER_TEXT_INSET))
                .text_size(px(BODY_TEXT))
                .line_height(COMPOSER_LINE_HEIGHT)
                .text_color(colour_to_rgba(ink))
                .child(self.placeholder.clone())
        });
        let composer_field = Textarea::new(&self.composer)
            .small()
            .appearance(false)
            .disabled(!ready)
            .aria_label(tr_cx(cx, "agent-message"))
            .aria_description(self.placeholder.clone())
            .when(shows_hint, |field| field.h(relative(1.0)).items_start())
            .px(px(0.0))
            .py(px(0.0))
            .text_size(px(BODY_TEXT))
            .selection_colors(
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.on_accent()),
            )
            .text_color(colour_to_rgba(composer_ink));

        let panel_send = self.panel.clone();
        let send = if stops {
            ToolButton::new("agentStop", "media-stop", tr_cx(cx, "agent-stop"))
                .fill(ToolFill::Raised)
        } else {
            ToolButton::new("agentSend", "ai-send", tr_cx(cx, "agent-send")).fill(ToolFill::Accent)
        };
        let send = send
            .disabled(!send_enabled)
            .on_click(move |_: &ClickEvent, window, cx| {
                let _ = panel_send.update(cx, |panel, cx| {
                    if stops {
                        panel.controller.stop();
                        cx.notify();
                    } else {
                        panel.send_composer(window, cx);
                    }
                });
            });

        let mode_ink = if !ready {
            colour_to_rgba(roles.disabled())
        } else if mode == "full" {
            colour_to_rgba(roles.danger())
        } else {
            colour_to_rgba(roles.text())
        };
        let model_label = open_thread
            .as_ref()
            .map(|t| t.model_text.clone())
            .filter(|m| !m.is_empty())
            .or_else(|| {
                let default = self.controller.default_model_text();
                (!default.is_empty()).then_some(default)
            })
            .map(SharedString::from)
            .unwrap_or_else(|| tr_cx(cx, "agent-choose-a-model"));

        let panel_attach = self.panel.clone();
        let panel_model = self.panel.clone();
        let panel_mode = self.panel.clone();
        let button_row = flow_row(cx)
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .child(
                ToolButton::new("agentAttach", "attach", tr_cx(cx, "agent-attach-a-file"))
                    .disabled(!can_attach)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_attach.update(cx, |panel, cx| {
                            panel.open_attach_menu(false, window, cx);
                        });
                    }),
            )
            .child(
                with_tooltip(
                    chooser_button(
                        "agentModelButton",
                        model_label.clone(),
                        colour_to_rgba(composer_ink),
                        window,
                        cx,
                    )
                    .aria_label(tr_cx(cx, "agent-model"))
                    .aria_description(model_label),
                    Some(tr_cx(cx, "agent-model")),
                )
                .child(track_bounds(&self.anchors, |a| &a.model))
                .when(ready, |d| {
                    d.on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_model.update(cx, |panel, cx| {
                            panel.open_model_picker(window, cx);
                        });
                    })
                }),
            )
            .child(
                chooser_button(
                    "agentModeButton",
                    tr_cx(cx, mode_name_id(&mode)),
                    mode_ink,
                    window,
                    cx,
                )
                .child(track_bounds(&self.anchors, |a| &a.mode))
                .when(ready, |d| {
                    d.on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_mode.update(cx, |panel, cx| {
                            panel.open_mode_menu(window, cx);
                        });
                    })
                }),
            )
            .child(
                div()
                    .map(|d| {
                        if program_direction(cx).is_rtl() {
                            d.mr_auto()
                        } else {
                            d.ml_auto()
                        }
                    })
                    .child(send),
            );

        let mut composer = div()
            .id("agentComposer")
            .relative()
            .when(running, |d| {
                d.key_context(hikari_shell::TAKES_ESCAPE_KEY_CONTEXT)
            })
            .children(hint)
            .child(
                div()
                    .when(shows_hint, |field| field.absolute().inset_0())
                    .child(composer_field),
            );
        if ready {
            composer = composer_menu.attach(composer, cx);
        }

        let measured = Rc::clone(&self.measured_height);
        let measuring = Rc::clone(&self.measuring);
        div()
            .id("agentComposerWrapper")
            .relative()
            .w_full()
            .flex_none()
            .p(panel_padding_px())
            .child(
                canvas(
                    move |bounds, _, _| {
                        let h: f32 = bounds.size.height.into();
                        if measuring.get() && h > 0.0 {
                            measured.set(Some(bounds.size.height));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .id("agentComposerBox")
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(8.0))
                    .rounded(px(AGENT_COMPOSER_RADIUS_PX))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(composer_border)
                    .when(
                        composer_focused && tab_focused(&composer_focus, window, cx),
                        |d| d.child(focus_outline(AGENT_COMPOSER_RADIUS_PX, 1.0, &colours)),
                    )
                    .child(track_bounds(&self.anchors, |a| &a.composer))
                    .when(show_chips, |d| d.child(chips_row))
                    .child(composer)
                    .child(button_row),
            )
    }
}
