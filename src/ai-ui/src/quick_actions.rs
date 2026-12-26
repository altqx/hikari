use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, accesskit, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::mentions::format_timecode_ms;
use hikari_ai::workflows::{QuickActionDispatch, QuickActionPresetId};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, TextField, push_button_focused, theme_icon};
use hikari_shell::{
    InlineAnchorTarget, InlineOverlayHandle, InlineOverlayPlacement, InlineOverlaySpec,
    QUICK_ACTIONS_OVERLAY_ID, QuickActionContext, QuickActionsHandle, QuickActionsHost,
    TAKES_ESCAPE_KEY_CONTEXT, active_theme, colour_to_rgba, show_panel,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use crate::agent_panel::PANEL_AGENT;
use crate::direction::flow_row;
use crate::widgets::tnum;
use crate::{tr_cx, tr_fmt_cx};

const POPOVER_WIDTH_PX: f32 = 380.0;
const POPOVER_HEIGHT_PX: f32 = 340.0;

pub type QuickActionDismissCb = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn preset_label_id(preset: QuickActionPresetId) -> &'static str {
    match preset {
        QuickActionPresetId::TranslateSelection => "agent-quick-actions-translate",
        QuickActionPresetId::PolishWithHonya => "agent-quick-actions-honya",
        QuickActionPresetId::FixTimingAndCps => "agent-quick-actions-timing-cps",
        QuickActionPresetId::TypesetSignAtPlayhead => "agent-quick-actions-typeset-sign",
        QuickActionPresetId::InspectAndExplainTags => "agent-quick-actions-inspect-tags",
        QuickActionPresetId::CustomInstruction => "agent-quick-actions-custom",
    }
}

pub fn preset_detail_id(preset: QuickActionPresetId) -> &'static str {
    match preset {
        QuickActionPresetId::TranslateSelection => "agent-quick-actions-translate-detail",
        QuickActionPresetId::PolishWithHonya => "agent-quick-actions-honya-detail",
        QuickActionPresetId::FixTimingAndCps => "agent-quick-actions-timing-cps-detail",
        QuickActionPresetId::TypesetSignAtPlayhead => "agent-quick-actions-typeset-sign-detail",
        QuickActionPresetId::InspectAndExplainTags => "agent-quick-actions-inspect-tags-detail",
        QuickActionPresetId::CustomInstruction => "agent-quick-actions-custom-detail",
    }
}

/// Floating compact inline command popover triggered by `Ctrl+K` / Grid right-click.
/// Hosted inside [`hikari_shell::InlineOverlayHost`] outside the dock tree so Grid, Editor,
/// and Agent panel `.cached(...)` views are never invalidated when opening, navigating, or closing.
pub struct QuickActionPopoverView {
    controller: AgentController,
    context: QuickActionContext,
    focus_handle: FocusHandle,
    previous_focus: Option<FocusHandle>,
    selected_index: usize,
    new_side_thread: bool,
    editing_custom: bool,
    custom_input: Entity<InputState>,
    _custom_sub: Subscription,
    on_dismiss: Option<QuickActionDismissCb>,
}

impl Focusable for QuickActionPopoverView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl QuickActionPopoverView {
    pub fn new(
        controller: AgentController,
        context: QuickActionContext,
        previous_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let placeholder = tr_cx(cx, "agent-quick-actions-custom-placeholder");
        let custom_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()));
        let _custom_sub = cx.subscribe_in(
            &custom_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift, .. } = event {
                    let _ = this.dispatch_selected(*shift, window, cx);
                }
            },
        );
        Self {
            controller,
            context,
            focus_handle,
            previous_focus,
            selected_index: 0,
            new_side_thread: false,
            editing_custom: false,
            custom_input,
            _custom_sub,
            on_dismiss: None,
        }
    }

    pub fn with_on_dismiss(mut self, cb: QuickActionDismissCb) -> Self {
        self.on_dismiss = Some(cb);
        self
    }

    pub fn context(&self) -> &QuickActionContext {
        &self.context
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn selected_preset(&self) -> QuickActionPresetId {
        QuickActionPresetId::ALL[self.selected_index.min(QuickActionPresetId::ALL.len() - 1)]
    }

    pub fn new_side_thread(&self) -> bool {
        self.new_side_thread
    }

    pub fn is_editing_custom(&self) -> bool {
        self.editing_custom
    }

    pub fn set_side_thread(&mut self, side: bool, cx: &mut Context<Self>) {
        if self.new_side_thread != side {
            self.new_side_thread = side;
            cx.notify();
        }
    }

    pub fn toggle_side_thread(&mut self, cx: &mut Context<Self>) {
        self.new_side_thread = !self.new_side_thread;
        cx.notify();
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.selected_index = (self.selected_index + 1) % QuickActionPresetId::ALL.len();
        self.editing_custom = self.selected_preset() == QuickActionPresetId::CustomInstruction;
        cx.notify();
    }

    pub fn select_prev(&mut self, cx: &mut Context<Self>) {
        let len = QuickActionPresetId::ALL.len();
        self.selected_index = (self.selected_index + len - 1) % len;
        self.editing_custom = self.selected_preset() == QuickActionPresetId::CustomInstruction;
        cx.notify();
    }

    pub fn select_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_index = idx.min(QuickActionPresetId::ALL.len() - 1);
        self.editing_custom = self.selected_preset() == QuickActionPresetId::CustomInstruction;
        if self.editing_custom {
            let input_focus = self.custom_input.focus_handle(cx);
            window.focus(&input_focus, cx);
        }
        cx.notify();
    }

    pub fn set_custom_instruction(
        &mut self,
        text: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_index = QuickActionPresetId::ALL.len() - 1;
        self.editing_custom = true;
        let value = text.into();
        self.custom_input.update(cx, |input, cx| {
            input.set_value(value, window, cx);
        });
        cx.notify();
    }

    pub fn dispatch_selected(
        &mut self,
        force_side_thread: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let preset = self.selected_preset();
        let custom_text = self.custom_input.read(cx).value().to_string();
        if preset == QuickActionPresetId::CustomInstruction && custom_text.trim().is_empty() {
            self.editing_custom = true;
            let input_focus = self.custom_input.focus_handle(cx);
            window.focus(&input_focus, cx);
            cx.notify();
            return Err("custom instruction required".to_owned());
        }

        let dispatch = QuickActionDispatch {
            preset,
            custom_instruction: if preset == QuickActionPresetId::CustomInstruction {
                custom_text
            } else {
                String::new()
            },
            document_id: self.context.document_id.map(|id| id.0),
            selected_line_ids: self
                .context
                .selected_line_ids
                .iter()
                .map(|id| id.0 as i64)
                .collect(),
            selected_lines_preview: self
                .context
                .selected_lines_preview
                .iter()
                .map(|(id, text)| (id.0 as i64, text.clone()))
                .collect(),
            playhead_ms: self.context.playhead_ms,
            new_side_thread: self.new_side_thread || force_side_thread,
        };
        let result = self.controller.dispatch_quick_action(dispatch);
        if result.is_ok() {
            self.close_overlay_only(cx);
            show_panel(PANEL_AGENT, cx);
            if let Some(cb) = &self.on_dismiss {
                cb(window, cx);
            }
        }
        result
    }

    fn close_overlay_only(&self, cx: &mut App) {
        if let Some(host) = cx.try_global::<InlineOverlayHandle>().map(|h| h.0.clone()) {
            host.update(cx, |host, cx| {
                host.close_by_id(QUICK_ACTIONS_OVERLAY_ID, cx);
            });
        }
    }

    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_inner(true, window, cx);
    }

    pub fn dismiss_without_focus_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_inner(false, window, cx);
    }

    fn dismiss_inner(&mut self, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay_only(cx);
        if restore_focus {
            if let Some(prev) = self.previous_focus.take() {
                window.focus(&prev, cx);
            }
        } else {
            self.previous_focus = None;
        }
        if let Some(cb) = &self.on_dismiss {
            cb(window, cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let input_focused = self.custom_input.focus_handle(cx).is_focused(window);
        match ks.key.as_str() {
            "escape" if !m.modified() => {
                self.dismiss(window, cx);
                cx.stop_propagation();
            }
            "down" if !m.modified() => {
                self.select_next(cx);
                if self.editing_custom {
                    let focus = self.custom_input.focus_handle(cx);
                    window.focus(&focus, cx);
                } else if input_focused {
                    window.focus(&self.focus_handle, cx);
                }
                cx.stop_propagation();
            }
            "up" if !m.modified() => {
                self.select_prev(cx);
                if self.editing_custom {
                    let focus = self.custom_input.focus_handle(cx);
                    window.focus(&focus, cx);
                } else if input_focused {
                    window.focus(&self.focus_handle, cx);
                }
                cx.stop_propagation();
            }
            "tab" if !m.control && !m.alt && !m.platform => {
                self.toggle_side_thread(cx);
                cx.stop_propagation();
            }
            "enter" if !m.control && !m.alt && !m.platform && !push_button_focused(window, cx) => {
                if !input_focused {
                    let _ = self.dispatch_selected(m.shift, window, cx);
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Render for QuickActionPopoverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let line_color = colour_to_rgba(roles.line());
        let muted = colour_to_rgba(roles.muted());
        let text_color = colour_to_rgba(roles.text());
        let raised = colour_to_rgba(roles.raised());
        let hover_bg = colour_to_rgba(roles.hover());
        let accent = colour_to_rgba(roles.accent());
        let selected_bg = colour_to_rgba(roles.accent().with_alpha(36));

        let sel_badge = if self.context.selected_line_ids.is_empty() {
            tr_cx(cx, "agent-quick-actions-no-selection")
        } else {
            let mut sel_args = FluentArgs::new();
            sel_args.set("count", self.context.selected_line_ids.len() as i64);
            tr_fmt_cx(cx, "agent-quick-actions-selection", &sel_args)
        };

        let playhead_badge = self.context.playhead_ms.map(|ms| {
            let mut args = FluentArgs::new();
            args.set("timecode", format_timecode_ms(ms));
            tr_fmt_cx(cx, "agent-quick-actions-playhead", &args)
        });

        let target_label = if self.new_side_thread {
            tr_cx(cx, "agent-quick-actions-target-side")
        } else {
            tr_cx(cx, "agent-quick-actions-target-active")
        };

        let header = flow_row(cx)
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(line_color)
            .child(
                flow_row(cx)
                    .items_center()
                    .gap(px(6.0))
                    .child(theme_icon("ai-assistant", 14.0, true, window, cx))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_color)
                            .child(tr_cx(cx, "agent-quick-actions-title")),
                    ),
            )
            .child(
                Button::new("quickActionTargetToggle", target_label)
                    .flat()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_side_thread(cx);
                    })),
            );

        let context_bar = flow_row(cx)
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(5.0))
            .bg(raised)
            .border_b_1()
            .border_color(line_color)
            .type_role(TypeRole::SMALL, cx)
            .font_features(tnum())
            .text_color(muted)
            .child(sel_badge)
            .children(playhead_badge.map(|badge| {
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(line_color)
                    .font_features(tnum())
                    .text_color(text_color)
                    .child(badge)
            }));

        let mut rows = Vec::with_capacity(QuickActionPresetId::ALL.len());
        for (idx, preset) in QuickActionPresetId::ALL.iter().copied().enumerate() {
            let is_selected = idx == self.selected_index;
            let row = div()
                .id(("quickActionRow", idx))
                .role(accesskit::Role::ListItem)
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .cursor_pointer()
                .when(is_selected, |d| {
                    d.bg(selected_bg).border_1().border_color(accent)
                })
                .when(!is_selected, |d| {
                    d.border_1()
                        .border_color(gpui::transparent_black())
                        .hover(move |s| s.bg(hover_bg))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select_index(idx, window, cx);
                    if preset != QuickActionPresetId::CustomInstruction {
                        let _ = this.dispatch_selected(false, window, cx);
                    }
                }))
                .child(
                    flow_row(cx)
                        .items_center()
                        .gap(px(8.0))
                        .child(theme_icon(preset.icon(), 14.0, true, window, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .type_role(TypeRole::BODY, cx)
                                        .font_weight(if is_selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(text_color)
                                        .child(tr_cx(cx, preset_label_id(preset))),
                                )
                                .child(
                                    div()
                                        .type_role(TypeRole::SMALL, cx)
                                        .text_color(muted)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(tr_cx(cx, preset_detail_id(preset))),
                                ),
                        ),
                );
            rows.push(row);
        }

        let custom_box = (self.editing_custom
            || self.selected_preset() == QuickActionPresetId::CustomInstruction)
            .then(|| {
                flow_row(cx)
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .pt(px(4.0))
                    .pb(px(6.0))
                    .child(
                        div().flex_1().min_w_0().child(
                            TextField::new("quickActionCustomInput", &self.custom_input)
                                .height(28.0)
                                .aria_label(tr_cx(cx, "agent-quick-actions-custom")),
                        ),
                    )
                    .child(
                        Button::new("quickActionCustomRun", tr_cx(cx, "agent-quick-actions-run"))
                            .primary()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let _ = this.dispatch_selected(false, window, cx);
                            })),
                    )
            });

        let footer = div()
            .px(px(10.0))
            .py(px(5.0))
            .border_t_1()
            .border_color(line_color)
            .type_role(TypeRole::SMALL, cx)
            .text_color(muted)
            .child(tr_cx(cx, "agent-quick-actions-hint"));

        div()
            .id("aiQuickActionPopover")
            .key_context(TAKES_ESCAPE_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.dismiss_without_focus_restore(window, cx);
            }))
            .w_full()
            .flex()
            .flex_col()
            .child(header)
            .child(context_bar)
            .child(
                div()
                    .p(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(rows),
            )
            .children(custom_box)
            .child(footer)
    }
}

struct AppQuickActionsHost {
    controller: AgentController,
}

impl QuickActionsHost for AppQuickActionsHost {
    fn is_on(&self, _cx: &App) -> bool {
        self.controller.on()
    }

    fn open(&self, context: QuickActionContext, window: &mut Window, cx: &mut App) {
        if !self.controller.on() {
            return;
        }
        let Some(host) = cx.try_global::<InlineOverlayHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let previous_focus = window.focused(cx);
        let anchor = match (context.from_editor, context.active_line_id) {
            (true, Some(line)) => InlineAnchorTarget::EditBox {
                line,
                byte_offset: 0,
                rect: context.anchor,
            },
            (false, Some(line)) => InlineAnchorTarget::GridRow {
                line,
                column: None,
                rect: context.anchor,
            },
            _ => InlineAnchorTarget::ViewportRect(context.anchor),
        };
        let controller = self.controller.clone();
        let popover = cx
            .new(|cx| QuickActionPopoverView::new(controller, context, previous_focus, window, cx));
        let focus = popover.focus_handle(cx);
        host.update(cx, |host, cx| {
            host.open(
                InlineOverlaySpec {
                    id: QUICK_ACTIONS_OVERLAY_ID.to_owned(),
                    anchor,
                    placement: InlineOverlayPlacement::Auto,
                    preferred_size: size(px(POPOVER_WIDTH_PX), px(POPOVER_HEIGHT_PX)),
                    dismissible_with_escape: true,
                    body: popover.into(),
                },
                cx,
            );
        });
        window.focus(&focus, cx);
    }
}

/// Installs the global [`QuickActionsHandle`] backed by `agent` so Grid and Editor can trigger
/// the floating `Ctrl+K` quick-action popover via `hikari-shell`.
pub fn install_quick_actions(agent: AgentController, cx: &mut App) {
    cx.set_global(QuickActionsHandle(Rc::new(AppQuickActionsHost {
        controller: agent,
    })));
}
