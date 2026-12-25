use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::follow::FollowMode;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ToolButton, theme_icon, with_tooltip};
use hikari_shell::{active_theme, colour_to_rgba, panel_padding_px};
use hikari_theme::{Roles, TypeRole, UiFontStyled as _};

use super::popups::{PopupAnchors, track_bounds};
use super::threads::chip;
use super::{AGENT_HEADER_HEIGHT_PX, AgentPanelView, PanelLayoutTier};
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

pub struct PanelHeaderView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    anchors: Rc<PopupAnchors>,
    layout_tier: PanelLayoutTier,
    rail_open: bool,
    inspector_open: bool,
    render_count: Cell<usize>,
}

impl PanelHeaderView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        controller: AgentController,
        anchors: Rc<PopupAnchors>,
        layout_tier: PanelLayoutTier,
        rail_open: bool,
        inspector_open: bool,
    ) -> Self {
        Self {
            panel,
            controller,
            anchors,
            layout_tier,
            rail_open,
            inspector_open,
            render_count: Cell::new(0),
        }
    }

    pub(super) fn sync_state(
        &mut self,
        layout_tier: PanelLayoutTier,
        rail_open: bool,
        inspector_open: bool,
        cx: &mut Context<Self>,
    ) {
        if self.layout_tier != layout_tier
            || self.rail_open != rail_open
            || self.inspector_open != inspector_open
        {
            self.layout_tier = layout_tier;
            self.rail_open = rail_open;
            self.inspector_open = inspector_open;
            cx.notify();
        }
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    fn render_follow_control(
        &self,
        roles: &Roles,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ctrl_toggle = self.controller.clone();
        match self.controller.follow_mode() {
            FollowMode::Off => ToolButton::new(
                "agentFollowAiButton",
                "tracking",
                tr_cx(cx, "agent-follow-ai"),
            )
            .checked(false)
            .on_click(move |_: &ClickEvent, _, _| {
                ctrl_toggle.toggle_follow();
            })
            .into_any_element(),
            FollowMode::Following { worker_filter } => {
                let label = match worker_filter {
                    Some(worker) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", worker);
                        tr_fmt_cx(cx, "agent-following-worker", &args)
                    }
                    None => tr_cx(cx, "agent-following-ai"),
                };
                let tip = tr_cx(cx, "agent-stop-following-ai");
                with_tooltip(
                    flow_row(cx)
                        .id("agentFollowAiButton")
                        .flex_shrink(1.0)
                        .min_w_0()
                        .max_w(px(160.0))
                        .h(px(22.0))
                        .px(px(6.0))
                        .gap(px(4.0))
                        .items_center()
                        .rounded_full()
                        .border_1()
                        .border_color(colour_to_rgba(roles.accent()))
                        .bg(colour_to_rgba(roles.select()))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colour_to_rgba(roles.text()))
                        .cursor_pointer()
                        .role(gpui::accesskit::Role::Button)
                        .aria_label(tip.clone())
                        .on_click(move |_: &ClickEvent, _, _| {
                            ctrl_toggle.toggle_follow();
                        })
                        .child(theme_icon("tracking", 12.0, true, window, cx))
                        .child(
                            div()
                                .flex_shrink(1.0)
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(label),
                        ),
                    Some(tip),
                )
                .into_any_element()
            }
            FollowMode::PausedByUser { worker_filter, .. } => {
                let label = match worker_filter {
                    Some(worker) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", worker);
                        tr_fmt_cx(cx, "agent-follow-paused-resume-worker", &args)
                    }
                    None => tr_cx(cx, "agent-follow-paused-resume"),
                };
                let ctrl_resume = self.controller.clone();
                let ctrl_off = self.controller.clone();
                let stop_tip = tr_cx(cx, "agent-stop-following-ai");
                flow_row(cx)
                    .id("agentFollowPausedGroup")
                    .flex_shrink(1.0)
                    .min_w_0()
                    .items_center()
                    .gap(px(2.0))
                    .child(with_tooltip(
                        flow_row(cx)
                            .id("agentFollowPausedPill")
                            .flex_shrink(1.0)
                            .min_w_0()
                            .max_w(px(220.0))
                            .h(px(22.0))
                            .px(px(6.0))
                            .gap(px(4.0))
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(colour_to_rgba(roles.warning()))
                            .bg(colour_to_rgba(roles.raised()))
                            .hover(|s| s.bg(colour_to_rgba(roles.hover())))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colour_to_rgba(roles.text()))
                            .cursor_pointer()
                            .role(gpui::accesskit::Role::Button)
                            .aria_label(label.clone())
                            .on_click(move |_: &ClickEvent, _, _| {
                                ctrl_resume.resume_follow();
                            })
                            .child(theme_icon("media-play", 12.0, true, window, cx))
                            .child(
                                div()
                                    .flex_shrink(1.0)
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(label.clone()),
                            ),
                        Some(label),
                    ))
                    .child(
                        ToolButton::new("agentFollowOffButton", "clear", stop_tip).on_click(
                            move |_: &ClickEvent, _, _| {
                                ctrl_off.disable_follow();
                            },
                        ),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Render for PanelHeaderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let roles = active_theme(cx).roles;
        let ready = self.controller.ready();
        let open_thread = self.controller.thread();
        let in_sub_agent = open_thread.as_ref().is_some_and(|t| t.child.is_some());
        let mode = open_thread
            .as_ref()
            .map(|t| t.mode.as_str())
            .filter(|m| !m.is_empty())
            .unwrap_or("auto");

        let title_text = open_thread
            .as_ref()
            .filter(|t| !t.title.is_empty())
            .map_or_else(
                || tr_cx(cx, "agent-new-thread"),
                |t| SharedString::from(t.title.clone()),
            );

        let (needs_approval, running_count) = if ready {
            self.controller.thread_attention_counts()
        } else {
            (0, 0)
        };
        let rail_icon = if self.layout_tier == PanelLayoutTier::Compact {
            "history"
        } else {
            "side-bar-left"
        };

        let panel_back = self.panel.clone();
        let panel_rail = self.panel.clone();
        let panel_inspector = self.panel.clone();
        let panel_menu = self.panel.clone();
        let panel_new = self.panel.clone();

        flow_row(cx)
            .id("agentHeader")
            .w_full()
            .h(px(AGENT_HEADER_HEIGHT_PX))
            .items_center()
            .gap(px(4.0))
            .px(panel_padding_px())
            .bg(colour_to_rgba(roles.panel()))
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .when(ready && in_sub_agent, |d| {
                d.child(
                    ToolButton::new(
                        "agentBackToParent",
                        "chevron-left",
                        tr_cx(cx, "agent-back-to-the-parent-thread"),
                    )
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ =
                            panel_back.update(cx, |panel, cx| panel.show_parent_thread(window, cx));
                    }),
                )
            })
            .children((ready && !in_sub_agent).then(|| {
                ToolButton::new(
                    "agentThreadsButton",
                    rail_icon,
                    tr_cx(cx, "agent-toggle-thread-rail"),
                )
                .checked(self.rail_open)
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ =
                        panel_rail.update(cx, |panel, cx| panel.toggle_threads_list(window, cx));
                })
            }))
            .when(ready && needs_approval > 0, |d| {
                d.child(chip(
                    SharedString::from(needs_approval.to_string()),
                    roles.warning(),
                ))
            })
            .when(ready && needs_approval == 0 && running_count > 0, |d| {
                d.child(chip(
                    SharedString::from(running_count.to_string()),
                    roles.accent(),
                ))
            })
            .child(
                div()
                    .id("agentTitle")
                    .flex_1()
                    .min_w_0()
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(title_text),
            )
            .when(mode == "full" && open_thread.is_some(), |d| {
                d.child(chip(tr_cx(cx, "agent-full-access"), roles.danger()))
            })
            .when(ready, |d| {
                d.child(self.render_follow_control(&roles, window, cx))
            })
            .when(ready && self.layout_tier == PanelLayoutTier::Studio, |d| {
                d.child(
                    ToolButton::new(
                        "agentInspectorButton",
                        "side-bar-right",
                        tr_cx(cx, "agent-toggle-inspector"),
                    )
                    .checked(self.inspector_open)
                    .on_click(move |_: &ClickEvent, _, cx| {
                        let _ = panel_inspector.update(cx, |panel, cx| panel.toggle_inspector(cx));
                    }),
                )
            })
            .when(ready && !in_sub_agent, |d| {
                let has_thread = open_thread.is_some();
                d.child(
                    div()
                        .relative()
                        .child(track_bounds(&self.anchors, |a| &a.thread_menu))
                        .child(
                            ToolButton::new(
                                "agentThreadMenuButton",
                                "panel-menu",
                                tr_cx(cx, "workspace-more-options"),
                            )
                            .disabled(!has_thread)
                            .on_click(
                                move |_: &ClickEvent, window, cx| {
                                    let _ = panel_menu
                                        .update(cx, |panel, cx| panel.open_thread_menu(window, cx));
                                },
                            ),
                        ),
                )
            })
            .children(ready.then(|| {
                ToolButton::new("agentNewThread", "add", tr_cx(cx, "agent-new-thread")).on_click(
                    move |_: &ClickEvent, window, cx| {
                        let _ = panel_new.update(cx, |panel, cx| {
                            panel.start_new_thread(window, cx);
                        });
                    },
                )
            }))
    }
}
