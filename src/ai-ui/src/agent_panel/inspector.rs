use std::cell::Cell;

use gpui::{
    ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ScrollBar, ToolButton, scroll_area};
use hikari_shell::{
    LocaleDirectionExt as _, active_theme, colour_to_rgba, panel_padding_px, program_direction,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use super::AgentPanelView;
use super::popups::mode_name_id;
use super::threads::kind_label_id;
use super::timeline::{money_text, token_text};
use crate::direction::flow_row;
use crate::widgets::hairline;
use crate::{tr_cx, tr_fmt_cx};

pub struct StudioInspectorView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    scroll: ScrollHandle,
    render_count: Cell<usize>,
}

impl StudioInspectorView {
    pub(super) fn new(panel: WeakEntity<AgentPanelView>, controller: AgentController) -> Self {
        Self {
            panel,
            controller,
            scroll: ScrollHandle::new(),
            render_count: Cell::new(0),
        }
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }
}

impl Render for StudioInspectorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let active_doc = self.controller.active_title();
        let thread = self.controller.thread();
        let panel_close = self.panel.clone();

        let header = flow_row(cx)
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .px(panel_padding_px())
            .h(px(28.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(tr_cx(cx, "agent-inspector-title")),
            )
            .child(
                ToolButton::new(
                    "agentInspectorClose",
                    "tab-close",
                    tr_cx(cx, "agent-toggle-inspector"),
                )
                .on_click(move |_: &ClickEvent, _, cx| {
                    let _ = panel_close.update(cx, |panel, cx| panel.toggle_inspector(cx));
                }),
            );

        let mut body = div()
            .id("agentStudioInspectorBody")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(panel_padding_px())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .text_align_for(program_direction(cx));

        if !active_doc.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .child(tr_cx(cx, "agent-inspector-active-document")),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(colour_to_rgba(roles.raised()))
                            .type_role(TypeRole::SMALL, cx)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(SharedString::from(active_doc)),
                    ),
            );
        }

        if let Some(thread) = thread {
            if !thread.attached.is_empty() {
                let mut list = div().flex().flex_col().gap(px(4.0)).child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .child(tr_cx(cx, "agent-inspector-attached-files")),
                );
                for doc in &thread.attached {
                    list = list.child(
                        div()
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(colour_to_rgba(roles.raised()))
                            .type_role(TypeRole::SMALL, cx)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(SharedString::from(doc.title.clone())),
                    );
                }
                body = body.child(list);
            }

            let tokens = if thread.context_window > 0 {
                let mut args = FluentArgs::new();
                args.set("arg1", token_text(thread.context_tokens));
                args.set("arg2", token_text(thread.context_window));
                tr_fmt_cx(cx, "agent-of-tokens", &args)
            } else {
                let mut args = FluentArgs::new();
                args.set("arg1", token_text(thread.context_tokens));
                tr_fmt_cx(cx, "agent-tokens", &args)
            };
            let cost = if thread.cost_unknown && thread.cost == 0.0 {
                tr_cx(cx, "agent-cost-not-reported")
            } else {
                SharedString::from(money_text(thread.cost))
            };
            let mode = tr_cx(cx, mode_name_id(&thread.mode));
            let kind = tr_cx(cx, kind_label_id(thread.kind));
            let summary = SharedString::from(format!("{kind} · {mode} · {cost}"));

            let branch_note = thread.forked_from_turn.map(|turn| {
                let mut args = FluentArgs::new();
                args.set("arg1", (turn + 1).to_string());
                tr_fmt_cx(cx, "agent-inspector-branch-of", &args)
            });

            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .child(tr_cx(cx, "agent-inspector-thread-details")),
                    )
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(summary),
                    )
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(tokens),
                    )
                    .when_some(branch_note, |d, note| {
                        d.child(
                            div()
                                .type_role(TypeRole::SMALL, cx)
                                .text_color(muted)
                                .child(note),
                        )
                    }),
            );
        } else {
            body = body.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(muted)
                    .child(tr_cx(cx, "agent-inspector-empty")),
            );
        }

        div()
            .id("agentStudioInspector")
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .child(header)
            .child(hairline(cx))
            .child(scroll_area(
                div().flex_1().min_h_0().w_full(),
                body,
                ScrollBar::vertical("agentStudioInspectorScrollBar", &self.scroll),
            ))
    }
}
