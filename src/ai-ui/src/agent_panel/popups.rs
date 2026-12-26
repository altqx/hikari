use std::cell::Cell;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, FontWeight, MouseDownEvent,
    Pixels, Rgba, SharedString, Stateful, Window, accesskit, anchored, canvas, deferred, div,
    point, prelude::*, px,
};
use hikari_ai::thread::WorkflowMode;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, CheckBox, TextField, theme_icon};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled};

use super::AgentPanelView;
use crate::direction::{flow_row, padded};
use crate::{tr_cx, tr_fmt_cx};

#[derive(Default)]
pub(super) struct PopupAnchors {
    pub panel: Cell<Bounds<Pixels>>,
    pub composer: Cell<Bounds<Pixels>>,
    pub model: Cell<Bounds<Pixels>>,
    pub mode: Cell<Bounds<Pixels>>,
    pub workflow_mode: Cell<Bounds<Pixels>>,
    pub thread_menu: Cell<Bounds<Pixels>>,
}

pub(super) fn track_bounds(
    anchors: &std::rc::Rc<PopupAnchors>,
    pick: fn(&PopupAnchors) -> &Cell<Bounds<Pixels>>,
) -> impl IntoElement + use<> {
    let anchors = anchors.clone();
    canvas(
        move |bounds, _, _| pick(&anchors).set(bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub(super) fn mode_name_id(mode: &str) -> &'static str {
    match mode {
        "manual" => "agent-manual",
        "full" => "agent-full-access",
        _ => "agent-auto",
    }
}

pub(super) fn workflow_mode_name_id(mode: WorkflowMode) -> &'static str {
    match mode {
        WorkflowMode::Ask => "agent-workflow-ask",
        WorkflowMode::Edit => "agent-workflow-edit",
        WorkflowMode::Plan => "agent-workflow-plan",
        WorkflowMode::Honya => "agent-workflow-honya",
        WorkflowMode::Swarm => "agent-workflow-swarm",
    }
}

pub(super) fn workflow_mode_detail_id(mode: WorkflowMode) -> &'static str {
    match mode {
        WorkflowMode::Ask => "agent-workflow-ask-detail",
        WorkflowMode::Edit => "agent-workflow-edit-detail",
        WorkflowMode::Plan => "agent-workflow-plan-detail",
        WorkflowMode::Honya => "agent-workflow-honya-detail",
        WorkflowMode::Swarm => "agent-workflow-swarm-detail",
    }
}

pub(super) fn window_modal(window: &Window, dialog: impl IntoElement) -> AnyElement {
    let size = window.viewport_size();
    deferred(
        anchored().position(point(px(0.0), px(0.0))).child(
            div()
                .id("agentWindowModal")
                .occlude()
                .child(hikari_shell::covers_web_views())
                .w(size.width)
                .h(size.height)
                .flex()
                .items_center()
                .justify_center()
                .child(dialog),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

impl AgentPanelView {
    pub(super) fn render_full_access_prompt(
        &self,
        dont_warn: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let confirm = Button::new(
            "agentFullAccessConfirm",
            tr_cx(cx, "agent-turn-on-full-access-119ee9f7"),
        )
        .primary()
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.confirm_full_access(true, window, cx);
        }));
        let cancel = Button::new("agentFullAccessCancel", tr_cx(cx, "agent-cancel")).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.confirm_full_access(false, window, cx);
            }),
        );
        let this = cx.entity().downgrade();
        let dont_ask = CheckBox::new(
            "agentFullAccessDontWarn",
            tr_cx(cx, "agent-don-t-warn-me-again"),
        )
        .checked(dont_warn)
        .on_toggle(move |checked, _, cx| {
            let _ = this.update(cx, |this, cx| {
                if let Some(flag) = this.full_access_prompt.as_mut() {
                    *flag = checked;
                }
                cx.notify();
            });
        });
        window_modal(
            window,
            div()
                .id("agentFullAccessQuestion")
                .w(px(360.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(ThemeMetrics::POPUP_RADIUS))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .shadow_lg()
                .type_role(TypeRole::BODY, cx)
                .text_color(colour_to_rgba(roles.text()))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr_cx(cx, "agent-turn-on-full-access-43e813e4")),
                )
                .child(tr_cx(cx, "agent-the-agent-changes-subtitles-styles"))
                .child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_cx(cx, "agent-these-still-ask-in-every")),
                )
                .child(dont_ask)
                .child(
                    flow_row(cx)
                        .justify_end()
                        .gap(px(8.0))
                        .child(cancel)
                        .child(confirm),
                ),
        )
    }
}

pub(super) fn chooser_button(
    id: &'static str,
    label: SharedString,
    ink: Rgba,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let hover = colour_to_rgba(roles.hover());
    let pressed = colour_to_rgba(roles.pressed());
    let focus = colour_to_rgba(roles.focus());
    flow_row(cx)
        .id(id)
        .role(accesskit::Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(focus))
        .relative()
        .min_w_0()
        .overflow_hidden()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(5.0))
        .items_center()
        .gap(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(ink)
                .child(label),
        )
        .child(theme_icon("chevron-down", 12.0, true, window, cx))
}

pub(super) fn file_chip(
    id: impl Into<ElementId>,
    name: String,
    note: Option<SharedString>,
    active: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let spoken = match &note {
        Some(note) => {
            let mut args = FluentArgs::new();
            args.set("arg1", name.as_str());
            args.set("arg2", note.to_string());
            tr_fmt_cx(cx, "agent-text-d7a57088", &args)
        }
        None => SharedString::from(name.clone()),
    };
    flow_row(cx)
        .id(id)
        .role(accesskit::Role::Group)
        .aria_label(spoken)
        .flex_none()
        .max_w(px(280.0))
        .min_w_0()
        .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
        .px(px(6.0))
        .items_center()
        .gap(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(if active {
            roles.accent()
        } else {
            roles.line()
        }))
        .type_role(TypeRole::SMALL, cx)
        .child(theme_icon("file-subtitles", 14.0, true, window, cx))
        .child(
            div()
                .id("fileChipName")
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis_middle()
                .whitespace_nowrap()
                .child(SharedString::from(name)),
        )
        .children(note.map(|note| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(colour_to_rgba(roles.muted()))
                .child(note)
        }))
}

pub(super) fn chip_remove_button(name: &str, window: &Window, cx: &App) -> Stateful<Div> {
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    let hover = colour_to_rgba(active_theme(cx).roles.hover());
    div()
        .id("fileChipRemove")
        .role(accesskit::Role::Button)
        .aria_label(tr_fmt_cx(cx, "agent-remove-ae0fcf7c", &args))
        .flex_none()
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(theme_icon("tab-close", 12.0, true, window, cx))
}

impl AgentPanelView {
    pub(super) fn render_rename_prompt(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let viewport = window.viewport_size();
        let width = px(360.0).max(px(600.0).min(viewport.width - px(48.0)));
        let card = div()
            .id("agentRenameThreadInput")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .w(width)
            .p(px(6.0))
            .flex()
            .flex_col()
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .shadow_lg()
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.renaming_thread = None;
                this.focus_panel(window, cx);
            }))
            .child(
                padded(flow_row(cx), 6.0, 0.0, cx)
                    .h(px(30.0))
                    .items_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_cx(cx, "agent-rename-thread-08e33439")),
            )
            .child(
                TextField::new("agentRenameField", &self.rename)
                    .height(28.0)
                    .aria_label(tr_cx(cx, "agent-thread-name")),
            );
        deferred(
            anchored()
                .position(point((viewport.width - width) / 2.0, px(8.0)))
                .child(card),
        )
        .with_priority(2)
        .into_any_element()
    }

    pub(super) fn render_create_group_prompt(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let viewport = window.viewport_size();
        let width = px(320.0).max(px(460.0).min(viewport.width - px(48.0)));
        let card = div()
            .id("agentCreateGroupInput")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .w(width)
            .p(px(6.0))
            .flex()
            .flex_col()
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .shadow_lg()
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.creating_group_for = None;
                this.focus_panel(window, cx);
            }))
            .child(
                padded(flow_row(cx), 6.0, 0.0, cx)
                    .h(px(30.0))
                    .items_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_cx(cx, "agent-create-group")),
            )
            .child(
                TextField::new("agentGroupNameField", &self.group_name)
                    .height(28.0)
                    .aria_label(tr_cx(cx, "agent-group-name")),
            );
        deferred(
            anchored()
                .position(point((viewport.width - width) / 2.0, px(8.0)))
                .child(card),
        )
        .with_priority(2)
        .into_any_element()
    }

    pub(super) fn render_delete_prompt(
        &self,
        title: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let mut args = FluentArgs::new();
        args.set("arg1", title);
        let delete = Button::new("agentDeleteConfirm", tr_cx(cx, "agent-delete-12243ae1"))
            .danger()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.confirm_delete(cx);
                this.focus_panel(window, cx);
            }));
        let cancel = Button::new("agentDeleteCancel", tr_cx(cx, "agent-cancel"))
            .primary()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.confirm_delete_thread = None;
                cx.notify();
            }));
        window_modal(
            window,
            div()
                .id("agentDeleteQuestion")
                .w(px(360.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .rounded(px(ThemeMetrics::POPUP_RADIUS))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .shadow_lg()
                .type_role(TypeRole::BODY, cx)
                .text_color(colour_to_rgba(roles.text()))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr_cx(cx, "agent-delete-thread-6dda65d4")),
                )
                .child(tr_fmt_cx(cx, "agent-delete-46175a0d", &args))
                .child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_cx(cx, "agent-its-messages-are-deleted-changes")),
                )
                .child(
                    flow_row(cx)
                        .justify_end()
                        .gap(px(8.0))
                        .child(delete)
                        .child(cancel),
                ),
        )
    }
}
