use gpui::{App, Context, IntoElement, SharedString, Window, div, prelude::*, px};
use hikari_ai::agent_controller::{ChildThreadMeta, OpenThreadView};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ToolButton};
use hikari_shell::{active_theme, panel_padding_px};

use super::AgentPanelView;
use super::component::notice_strip;
use super::popups::mode_name_id;
use super::threads::chip;
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

pub(super) fn scope_text(document: &str, lines: usize, cx: &App) -> SharedString {
    if lines == 0 {
        return SharedString::from(document.to_owned());
    }
    let mut args = FluentArgs::new();
    args.set("arg1", document);
    args.set("count", lines as i64);
    tr_fmt_cx(cx, "agent-line-s", &args)
}

impl AgentPanelView {
    pub(super) fn in_sub_agent(&self) -> bool {
        self.controller
            .thread()
            .is_some_and(|thread| thread.child.is_some())
    }

    pub(super) fn show_thread(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.open(id);
        self.threads_list_open = false;
        self.focus_panel(window, cx);
    }

    pub(super) fn show_parent_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.open_parent();
        self.focus_panel(window, cx);
    }

    pub(super) fn render_parent_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        ToolButton::new(
            "agentBackToParent",
            "chevron-left",
            tr_cx(cx, "agent-back-to-the-parent-thread"),
        )
        .on_click(cx.listener(|this, _, window, cx| this.show_parent_thread(window, cx)))
    }

    pub(super) fn render_sub_agent_banner(
        &self,
        child: &ChildThreadMeta,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let mut args = FluentArgs::new();
        args.set("arg1", child.parent_title.as_str());
        let text = tr_fmt_cx(cx, "agent-sub-agent-of-read-only", &args);
        notice_strip("agentChildBanner", "notice-info", text, window, cx)
    }

    pub(super) fn render_sub_agent_footer(
        &self,
        thread: &OpenThreadView,
        child: &ChildThreadMeta,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = active_theme(cx).roles.muted();
        let mut mode = FluentArgs::new();
        mode.set("arg1", tr_cx(cx, mode_name_id(&thread.mode)).to_string());
        let mut scope = FluentArgs::new();
        scope.set(
            "arg1",
            scope_text(&child.document, child.lines.len(), cx).to_string(),
        );
        flow_row(cx)
            .id("agentChildFooter")
            .flex_none()
            .m(panel_padding_px())
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(chip(
                tr_fmt_cx(cx, "agent-capped-by-the-parent", &mode),
                muted,
            ))
            .child(chip(tr_fmt_cx(cx, "agent-scope", &scope), muted))
            .child(div().flex_1())
            .when(thread.running, |footer| {
                footer.child(
                    Button::new("agentStopChild", tr_cx(cx, "agent-stop"))
                        .icon("media-stop")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.controller.stop();
                            cx.notify();
                        })),
                )
            })
    }
}
