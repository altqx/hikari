use std::cell::Cell;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, FontWeight, MouseDownEvent,
    Pixels, Rgba, SharedString, Stateful, Window, anchored, canvas, deferred, div, point,
    prelude::*, px,
};
use hikari_ai::model_picker::ModelPickerRowKind;
use hikari_shell::qt_controls::{
    button as qt_button, icon as qt_icon, primary_button, window_modal,
};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{Roles, ThemeMetrics};

use super::AgentPanelView;
use crate::tr_cx;

const MENU_ROW_HEIGHT: f32 = 28.0;
const PICK_ROW_HEIGHT: f32 = 24.0;
const PICK_HEADING_HEIGHT: f32 = 20.0;
const PICK_VISIBLE_ROWS: f32 = 12.0;
const ATTACH_VISIBLE_ROWS: f32 = 8.0;
const PANEL_MARGIN: f32 = 8.0;

const MODES: [(&str, &str, &str); 3] = [
    (
        "manual",
        "agent-manual",
        "agent-you-approve-each-subtitle-edit",
    ),
    ("auto", "agent-auto", "agent-the-judge-model-approves-each"),
    (
        "full",
        "agent-full-access",
        "agent-nothing-asks-except-the-always",
    ),
];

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
    .size_full()
}

pub(super) fn mode_name_id(mode: &str) -> &'static str {
    match mode {
        "manual" => "agent-manual",
        "full" => "agent-full-access",
        _ => "agent-auto",
    }
}

pub(super) fn menu_frame(id: &'static str, roles: &Roles) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .py(px(4.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(ThemeMetrics::POPUP_RADIUS))
        .bg(colour_to_rgba(roles.panel()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .shadow_md()
        .text_size(px(13.0))
        .text_color(colour_to_rgba(roles.text()))
}

pub(super) fn menu_row(id: impl Into<ElementId>, enabled: bool, roles: &Roles) -> Stateful<Div> {
    let accent = colour_to_rgba(roles.accent());
    let on_accent = colour_to_rgba(roles.on_accent());
    div()
        .id(id)
        .group("agent-menu-row")
        .flex_none()
        .min_h(px(MENU_ROW_HEIGHT))
        .mx(px(4.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .text_color(colour_to_rgba(if enabled {
            roles.text()
        } else {
            roles.disabled()
        }))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(accent).text_color(on_accent))
        })
}

fn lit_muted(roles: &Roles, enabled: bool) -> (Rgba, Rgba) {
    let muted = colour_to_rgba(roles.muted());
    let lit = if enabled {
        colour_to_rgba(roles.on_accent())
    } else {
        muted
    };
    (muted, lit)
}

pub(super) fn menu_separator(roles: &Roles) -> Div {
    div()
        .flex_none()
        .my(px(2.0))
        .mx(px(4.0))
        .h(px(1.0))
        .bg(colour_to_rgba(roles.line()))
}

fn check_indicator(checked: bool, enabled: bool, roles: &Roles) -> Div {
    let on = checked && enabled;
    let border = if !enabled {
        roles.disabled()
    } else if on {
        roles.accent()
    } else {
        roles.control()
    };
    let mark = if enabled {
        roles.on_accent()
    } else {
        roles.disabled()
    };
    div()
        .flex_none()
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .border_1()
        .border_color(colour_to_rgba(border))
        .bg(colour_to_rgba(if on {
            roles.accent()
        } else {
            roles.field()
        }))
        .text_size(px(11.0))
        .line_height(px(12.0))
        .text_color(colour_to_rgba(mark))
        .when(checked, |d| d.child("✓"))
}

fn ink_radio(checked: bool, ink: Rgba, lit: Rgba) -> Div {
    div()
        .flex_none()
        .size(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(ink)
        .group_hover("agent-menu-row", move |s| s.border_color(lit))
        .when(checked, |d| {
            d.child(
                div()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(ink)
                    .group_hover("agent-menu-row", move |s| s.bg(lit)),
            )
        })
}

fn clamp_left(left: Pixels, width: Pixels, panel: Bounds<Pixels>) -> Pixels {
    let min = panel.origin.x + px(PANEL_MARGIN);
    let max = (panel.origin.x + panel.size.width - px(PANEL_MARGIN) - width).max(min);
    left.clamp(min, max)
}

fn popup_above(at: gpui::Point<Pixels>, list: impl IntoElement) -> AnyElement {
    deferred(
        anchored()
            .anchor(gpui::Anchor::BottomLeft)
            .position(at)
            .snap_to_window_with_margin(px(PANEL_MARGIN))
            .child(list),
    )
    .with_priority(1)
    .into_any_element()
}

impl AgentPanelView {
    fn close_popups(&mut self, cx: &mut Context<Self>) {
        self.thread_menu_open = false;
        self.model_picker_open = false;
        self.mode_menu_open = false;
        self.attach_menu_open = false;
        cx.notify();
    }

    pub(super) fn render_attach_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let composer = self.anchors.composer.get();
        let max_width = composer.size.width.max(px(120.0));
        let attached: Vec<u64> = self
            .controller
            .thread()
            .map(|t| t.attached.iter().map(|a| a.id).collect())
            .unwrap_or_default();
        let (muted, lit) = lit_muted(&roles, true);
        let mut list = menu_frame("agentAttachMenu", &roles)
            .min_w(px(200.0).min(max_width))
            .max_w(max_width)
            .max_h(px(8.0 + ATTACH_VISIBLE_ROWS * MENU_ROW_HEIGHT))
            .overflow_y_scroll()
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_popups(cx)),
            );
        let active_title = self.controller.active_title();
        if !active_title.is_empty() {
            list = list.child(
                menu_row("agentAttachActiveTab", false, &roles)
                    .child(check_indicator(true, false, &roles))
                    .child(qt_icon("open-subtitles", 16.0, false, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis_middle()
                            .whitespace_nowrap()
                            .child(SharedString::from(active_title)),
                    )
                    .child(
                        div()
                            .pl(px(24.0))
                            .italic()
                            .text_color(muted)
                            .whitespace_nowrap()
                            .child(tr_cx(cx, "agent-active-tab")),
                    ),
            );
        }
        for doc in self.controller.attachable() {
            let id = doc.id;
            let checked = attached.contains(&id);
            list = list.child(
                menu_row(("agentAttach", id as usize), true, &roles)
                    .child(
                        check_indicator(checked, true, &roles)
                            .group_hover("agent-menu-row", move |s| s.border_color(lit)),
                    )
                    .child(qt_icon("open-subtitles", 16.0, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis_middle()
                            .whitespace_nowrap()
                            .child(SharedString::from(doc.title)),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.toggle_attached(id, cx);
                        this.attach_menu_open = false;
                        if this.composer_text.ends_with('@') {
                            this.composer_text.pop();
                        }
                        this.focus_composer_in(window, cx);
                    })),
            );
        }
        popup_above(composer.origin, list)
    }

    pub(super) fn render_mode_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let panel = self.anchors.panel.get();
        let button = self.anchors.mode.get();
        let width = px(320.0).min(panel.size.width - px(2.0 * PANEL_MARGIN));
        let current = self.current_mode();
        let (muted, lit) = lit_muted(&roles, true);
        let mut list = menu_frame("agentModeMenu", &roles)
            .w(width)
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_popups(cx)),
            );
        for (mode, name, detail) in MODES {
            let ink = if mode == "full" {
                colour_to_rgba(roles.danger())
            } else {
                colour_to_rgba(roles.text())
            };
            list = list.child(
                menu_row(
                    SharedString::from(format!("agentMode_{mode}")),
                    true,
                    &roles,
                )
                .py(px(4.0))
                .items_start()
                .child(div().pt(px(2.0)).child(ink_radio(
                    current == mode,
                    colour_to_rgba(roles.text()),
                    lit,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink)
                                .group_hover("agent-menu-row", move |s| s.text_color(lit))
                                .child(tr_cx(cx, name)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(muted)
                                .group_hover("agent-menu-row", move |s| s.text_color(lit))
                                .child(tr_cx(cx, detail)),
                        ),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.mode_menu_open = false;
                    this.choose_mode(mode, window, cx);
                })),
            );
        }
        list = list.child(menu_separator(&roles)).child(
            menu_row("agentModeDefault", true, &roles)
                .child(div().size(px(14.0)))
                .child(qt_icon("settings", 16.0, true, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(tr_cx(cx, "agent-default-for-new-threads")),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.mode_menu_open = false;
                    this.open_settings("ai", hikari_settings::ids::AI_AGENT_MODE, window, cx);
                    cx.notify();
                })),
        );
        let left = clamp_left(button.origin.x, width, panel);
        popup_above(point(left, button.origin.y), list)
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
        let rows = self.model_picker_rows();
        let busy = self.controller.agent_models_loading();
        let muted = colour_to_rgba(roles.muted());

        let field_text: AnyElement = if self.model_picker_filter.is_empty() {
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .bg(colour_to_rgba(roles.text())),
                )
                .child(
                    div()
                        .text_color(muted)
                        .child(tr_cx(cx, "agent-search-models")),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .child(SharedString::from(self.model_picker_filter.clone()))
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .bg(colour_to_rgba(roles.text())),
                )
                .into_any_element()
        };
        let field = div()
            .id("quickPickField")
            .relative()
            .flex_none()
            .h(px(28.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.accent()))
            .child(field_text)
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
                        .text_size(px(12.0))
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
                        .map(|role| qt_icon(role, 16.0, !unavailable, window, cx)),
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
            .w(width)
            .p(px(6.0))
            .flex()
            .flex_col()
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .shadow_lg()
            .text_size(px(13.0))
            .text_color(colour_to_rgba(roles.text()))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_popups(cx)))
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
        let confirm = primary_button(
            "agentFullAccessConfirm",
            tr_cx(cx, "agent-turn-on-full-access-119ee9f7"),
            true,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.confirm_full_access(true, window, cx);
        }));
        let cancel = qt_button("agentFullAccessCancel", tr_cx(cx, "agent-cancel"), true, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.confirm_full_access(false, window, cx);
            }));
        let dont_ask = div()
            .id("agentFullAccessDontWarn")
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .child(check_indicator(dont_warn, true, &roles))
            .child(tr_cx(cx, "agent-don-t-warn-me-again"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(flag) = this.full_access_prompt.as_mut() {
                    *flag = !*flag;
                }
                cx.notify();
            }));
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
                .text_size(px(13.0))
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
    div()
        .id(id)
        .relative()
        .min_w_0()
        .overflow_hidden()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .px(px(6.0))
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
        .child(qt_icon("chevron-down", 12.0, true, window, cx))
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
    div()
        .id(id)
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
        .text_size(px(12.0))
        .child(qt_icon("file-subtitles", 14.0, true, window, cx))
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

pub(super) fn chip_remove_button(window: &Window, cx: &App) -> Stateful<Div> {
    let hover = colour_to_rgba(active_theme(cx).roles.hover());
    div()
        .id("fileChipRemove")
        .flex_none()
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(qt_icon("tab-close", 12.0, true, window, cx))
}

impl AgentPanelView {
    pub(super) fn render_thread_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let button = self.anchors.thread_menu.get();
        let thread = self.controller.thread();
        let can_compact = thread.as_ref().is_some_and(|t| !t.external);
        let compacting = thread.as_ref().is_some_and(|t| t.compacting);
        let running = thread.as_ref().is_some_and(|t| t.running);
        let entry = |id: &'static str,
                     icon: &'static str,
                     label: &'static str,
                     enabled: bool,
                     cx: &mut Context<Self>| {
            menu_row(id, enabled, &roles)
                .child(qt_icon(icon, 16.0, enabled, window, cx))
                .child(div().flex_1().whitespace_nowrap().child(tr_cx(cx, label)))
        };
        let rename = entry(
            "agentRenameThread",
            "edit",
            "agent-rename-thread-9db93a22",
            true,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.thread_menu_open = false;
            if let Some(t) = this.controller.thread() {
                this.start_rename(&t.id, &t.title, cx);
                window.focus(&this.focus_handle, cx);
            }
        }));
        let export = entry(
            "agentExportThread",
            "export",
            "agent-export-as-markdown-1f89ae59",
            true,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.thread_menu_open = false;
            this.export_thread(cx);
            cx.notify();
        }));
        let compact = entry(
            "agentCompactThread",
            "compact",
            "agent-compact-thread",
            can_compact && !compacting,
            cx,
        )
        .when(can_compact && !compacting, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.thread_menu_open = false;
                this.controller.compact("");
                cx.notify();
            }))
        });
        let from_summary = entry(
            "agentThreadFromSummary",
            "add",
            "agent-new-thread-from-summary",
            can_compact && !running,
            cx,
        )
        .when(can_compact && !running, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.thread_menu_open = false;
                this.controller.new_thread_from_summary();
                cx.notify();
            }))
        });
        let delete = entry(
            "agentDeleteThread",
            "delete",
            "agent-delete-thread-039099ac",
            true,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.thread_menu_open = false;
            if let Some(t) = this.controller.thread() {
                let title = if t.title.is_empty() {
                    tr_cx(cx, "agent-new-thread").to_string()
                } else {
                    t.title.clone()
                };
                this.request_delete_thread(&t.id, &title, cx);
                window.focus(&this.focus_handle, cx);
            }
        }));
        let list = menu_frame("agentThreadMenu", &roles)
            .min_w(px(200.0))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.thread_menu_open = false;
                cx.notify();
            }))
            .child(rename)
            .child(export)
            .child(menu_separator(&roles))
            .child(compact)
            .child(from_summary)
            .child(menu_separator(&roles))
            .child(delete);
        deferred(
            anchored()
                .position(point(button.origin.x, button.origin.y + button.size.height))
                .snap_to_window_with_margin(px(PANEL_MARGIN))
                .child(list),
        )
        .with_priority(1)
        .into_any_element()
    }

    pub(super) fn render_rename_prompt(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let viewport = window.viewport_size();
        let width = px(360.0).max(px(600.0).min(viewport.width - px(48.0)));
        let caret = div()
            .w(px(1.0))
            .h(px(14.0))
            .bg(colour_to_rgba(roles.text()));
        let field_text = if self.rename_draft.is_empty() {
            div().flex().items_center().child(caret).child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "agent-thread-name")),
            )
        } else {
            div()
                .flex()
                .items_center()
                .child(SharedString::from(self.rename_draft.clone()))
                .child(caret)
        };
        let card = div()
            .id("agentRenameThreadInput")
            .occlude()
            .w(width)
            .p(px(6.0))
            .flex()
            .flex_col()
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .shadow_lg()
            .text_size(px(13.0))
            .text_color(colour_to_rgba(roles.text()))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.renaming_thread = None;
                cx.notify();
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
                div()
                    .h(px(28.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.accent()))
                    .child(field_text),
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
        let mut args = hikari_i18n::FluentArgs::new();
        args.set("arg1", title);
        let delete = qt_button(
            "agentDeleteConfirm",
            tr_cx(cx, "agent-delete-12243ae1"),
            true,
            cx,
        )
        .text_color(colour_to_rgba(roles.danger()))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.confirm_delete(cx);
            this.focus_composer_in(window, cx);
        }));
        let cancel = primary_button("agentDeleteCancel", tr_cx(cx, "agent-cancel"), true, cx)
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
                .text_size(px(13.0))
                .text_color(colour_to_rgba(roles.text()))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr_cx(cx, "agent-delete-thread-6dda65d4")),
                )
                .child(crate::tr_fmt_cx(cx, "agent-delete-46175a0d", &args))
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
