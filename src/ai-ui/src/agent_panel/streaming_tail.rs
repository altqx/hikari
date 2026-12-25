use std::cell::Cell;

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use hikari_ai::agent_controller::{AgentController, StreamingTail};
use hikari_shell::controls::{ScrollBar, scroll_area};
use hikari_shell::{
    LocaleDirectionExt as _, active_theme, colour_to_rgba, panel_padding_px, program_direction,
};
use hikari_theme::{TypeRole, UiFontStyled as _};

use crate::direction::flow_row;
use crate::tr_cx;

pub struct StreamingTailView {
    tail: Option<StreamingTail>,
    scroll: ScrollHandle,
    render_count: Cell<usize>,
}

impl StreamingTailView {
    pub(super) fn new() -> Self {
        Self {
            tail: None,
            scroll: ScrollHandle::new(),
            render_count: Cell::new(0),
        }
    }

    pub(super) fn is_active(&self) -> bool {
        self.tail.is_some()
    }

    pub(super) fn item_index(&self) -> Option<usize> {
        self.tail.as_ref().map(|tail| tail.item_index)
    }

    pub fn text(&self) -> Option<&str> {
        self.tail.as_ref().map(|tail| tail.text.as_str())
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    /// Updates the live streaming leaf from `controller`. Returns `true` only when
    /// visibility transitions between idle and active so the host layout can adjust once.
    pub(super) fn sync(&mut self, controller: &AgentController, cx: &mut Context<Self>) -> bool {
        let next = controller.streaming_tail();
        if next == self.tail {
            return false;
        }
        let was_active = self.tail.is_some();
        let now_active = next.is_some();
        self.tail = next;
        if now_active {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
        was_active != now_active
    }
}

impl Render for StreamingTailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let Some(tail) = &self.tail else {
            return div()
                .id("agentStreamingTailEmpty")
                .size_full()
                .into_any_element();
        };

        let roles = active_theme(cx).roles;
        let is_thought = tail.kind == "thought";
        let label = tr_cx(
            cx,
            if is_thought {
                "agent-streaming-thought"
            } else {
                "agent-streaming-reply"
            },
        );
        let body_text = if tail.streaming {
            format!("{} ▍", tail.text)
        } else {
            tail.text.clone()
        };
        let body_ink = if is_thought {
            roles.muted()
        } else {
            roles.text()
        };

        let scroller = div()
            .id("agentStreamingTailBody")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(panel_padding_px())
            .pb(px(6.0))
            .text_align_for(program_direction(cx))
            .text_color(colour_to_rgba(body_ink))
            .child(SharedString::from(body_text));

        div()
            .id("agentStreamingTail")
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .border_t_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(
                flow_row(cx)
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .px(panel_padding_px())
                    .pt(px(6.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(6.0))
                            .rounded(px(3.0))
                            .bg(colour_to_rgba(roles.accent())),
                    )
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(label),
                    ),
            )
            .child(scroll_area(
                div().flex_1().min_h_0().w_full(),
                scroller,
                ScrollBar::vertical("agentStreamingTailScrollBar", &self.scroll),
            ))
            .into_any_element()
    }
}
