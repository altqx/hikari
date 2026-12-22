use std::cell::Cell;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, FontWeight, MouseDownEvent,
    Pixels, Rgba, SharedString, Stateful, Window, accesskit, anchored, canvas, deferred, div,
    point, prelude::*, px,
};
use gpui_component::input::{MoveDown, MoveUp};
use hikari_ai::model_picker::ModelPickerRowKind;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, CheckBox, TextField, theme_icon};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled};

use super::AgentPanelView;
use super::menus::clamp_left;
use crate::{tr_cx, tr_fmt_cx};

const PICK_ROW_HEIGHT: f32 = 24.0;
const PICK_HEADING_HEIGHT: f32 = 20.0;
const PICK_VISIBLE_ROWS: f32 = 12.0;
const PANEL_MARGIN: f32 = 8.0;

#[derive(Default)]
pub(super) struct PopupAnchors {
    pub panel: Cell<Bounds<Pixels>>,
    pub composer: Cell<Bounds<Pixels>>,
    pub model: Cell<Bounds<Pixels>>,
    pub mode: Cell<Bounds<Pixels>>,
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

fn window_modal(window: &Window, dialog: impl IntoElement) -> AnyElement {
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
    fn close_popups(&mut self, cx: &mut Context<Self>) {
        self.model_picker_open = false;
        cx.notify();
    }

    pub(super) fn render_model_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let panel = self.anchors.panel.get();
        let button = self.anchors.model.get();
        let width = px(280.0).max(px(360.0).min(panel.size.width - px(2.0 * PANEL_MARGIN)));
        let left = clamp_left(button.origin.x, width, panel);
        let viewport = window.viewport_size().height;
        let above = button.origin.y >= viewport - (button.origin.y + button.size.height);
        let rows = self.model_picker_rows(cx);
        let busy = self.controller.agent_models_loading();
        let muted = colour_to_rgba(roles.muted());

        let field = div()
            .id("quickPickField")
            .relative()
            .flex_none()
            .child(
                TextField::new("quickPickInput", &self.model_search)
                    .height(28.0)
                    .aria_label(tr_cx(cx, "agent-search-models")),
            )
            .when(busy, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .h(px(2.0))
                        .w(width / 3.0)
                        .bg(colour_to_rgba(roles.accent())),
                )
            });

        let mut list = div()
            .id("quickPickList")
            .flex()
            .flex_col()
            .max_h(px(PICK_VISIBLE_ROWS * PICK_ROW_HEIGHT))
            .overflow_y_scroll();
        let mut first_heading = true;
        let mut any_item = false;
        for (index, row) in rows.into_iter().enumerate() {
            if row.kind == ModelPickerRowKind::Heading {
                list = list.child(
                    div()
                        .flex_none()
                        .h(px(PICK_HEADING_HEIGHT))
                        .pl(px(6.0))
                        .flex()
                        .items_center()
                        .when(!first_heading, |d| {
                            d.border_t_1().border_color(colour_to_rgba(roles.line()))
                        })
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .whitespace_nowrap()
                        .child(SharedString::from(row.label)),
                );
                first_heading = false;
                continue;
            }
            let Some(item) = row.item else {
                continue;
            };
            any_item = true;
            let unavailable = item
                .disabled
                .as_deref()
                .is_some_and(|d| !d.trim().is_empty());
            let current = index == self.model_picker_current;
            let raised = colour_to_rgba(roles.raised());
            let gutter = div()
                .flex_none()
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .children(
                    item.icon
                        .as_deref()
                        .filter(|r| !r.is_empty())
                        .map(|role| theme_icon(role, 16.0, !unavailable, window, cx)),
                );
            let side = if unavailable {
                item.disabled.clone().unwrap_or_default()
            } else {
                item.description.clone()
            };
            list = list.child(
                div()
                    .id(("quickPickRow", index))
                    .flex_none()
                    .h(px(PICK_ROW_HEIGHT))
                    .pr(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .when(current, |d| d.bg(colour_to_rgba(roles.select())))
                    .when(!current, |d| d.hover(move |s| s.bg(raised)))
                    .child(gutter)
                    .child(
                        div()
                            .flex_none()
                            .max_w(width * 0.6)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(colour_to_rgba(if unavailable {
                                roles.disabled()
                            } else {
                                roles.text()
                            }))
                            .child(SharedString::from(item.label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ml(px(12.0))
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(muted)
                            .child(SharedString::from(side)),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.model_picker_current = index;
                        this.choose_picker_row(window, cx);
                    })),
            );
        }

        let pick = div()
            .id("agentModelPicker")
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
                this.close_popups(cx);
                this.focus_composer(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.move_picker_current(false, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.move_picker_current(true, cx);
                cx.stop_propagation();
            }))
            .child(field)
            .child(div().flex_none().h(px(6.0)))
            .child(list)
            .when(!any_item, |d| {
                d.child(
                    div()
                        .h(px(PICK_ROW_HEIGHT))
                        .pl(px(6.0))
                        .flex()
                        .items_center()
                        .text_color(muted)
                        .child(tr_cx(cx, "agent-no-matching-models")),
                )
            });

        let (corner, at) = if above {
            (
                gpui::Anchor::BottomLeft,
                point(left, button.origin.y - px(4.0)),
            )
        } else {
            (
                gpui::Anchor::TopLeft,
                point(left, button.origin.y + button.size.height + px(4.0)),
            )
        };
        deferred(
            anchored()
                .anchor(corner)
                .position(at)
                .snap_to_window_with_margin(px(PANEL_MARGIN))
                .child(pick),
        )
        .with_priority(1)
        .into_any_element()
    }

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
                    div()
                        .flex()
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
    div()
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
        .flex()
        .items_center()
        .gap(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(
            div()
                .min_w_0()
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
    div()
        .id(id)
        .role(accesskit::Role::Group)
        .aria_label(spoken)
        .flex_none()
        .max_w(px(280.0))
        .min_w_0()
        .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
        .pl(px(6.0))
        .pr(px(6.0))
        .flex()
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
                div()
                    .h(px(30.0))
                    .pl(px(6.0))
                    .flex()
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
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(delete)
                        .child(cancel),
                ),
        )
    }
}
