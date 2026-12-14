use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, SharedString, Window, div, prelude::*, px,
};
use hikari_ai::agent_controller::ThreadListItem;
use hikari_ai::thread::iso_day_of_ms;
use hikari_i18n::FluentArgs;
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{Colour, Roles, ThemeMetrics};

use super::AgentPanelView;
use crate::{tr_cx, tr_fmt_cx};

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ThreadDay {
    Project,
    Today,
    Yesterday,
    Date(String),
}

fn thread_day(thread: &ThreadListItem, now_ms: i64) -> ThreadDay {
    if thread.in_active_project {
        return ThreadDay::Project;
    }
    match now_ms.div_euclid(DAY_MS) - thread.updated_ms.div_euclid(DAY_MS) {
        0 => ThreadDay::Today,
        1 => ThreadDay::Yesterday,
        _ => ThreadDay::Date(iso_day_of_ms(thread.updated_ms)),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn chip(text: SharedString, tint: Colour) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(4.0))
        .py(px(1.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(colour_to_rgba(tint))
        .text_size(px(11.0))
        .text_color(colour_to_rgba(tint))
        .whitespace_nowrap()
        .child(text)
}

fn state_chip(state: &str, roles: &Roles, cx: &Context<AgentPanelView>) -> Option<AnyElement> {
    let (id, tint) = match state {
        "" => return None,
        "running" => ("agent-running-b51b4dc1", roles.accent()),
        "cap" => ("agent-at-cap", roles.warning()),
        _ => ("agent-full-access", roles.danger()),
    };
    Some(chip(tr_cx(cx, id), tint).into_any_element())
}

impl AgentPanelView {
    pub(super) fn render_threads_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let query = self.thread_search.trim().to_owned();
        let field_text = if self.thread_search.is_empty() {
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
                        .child(tr_cx(cx, "agent-search-threads")),
                )
        } else {
            div()
                .flex()
                .items_center()
                .child(SharedString::from(self.thread_search.clone()))
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .bg(colour_to_rgba(roles.text())),
                )
        };
        let search = div()
            .id("agentThreadSearch")
            .flex_none()
            .h(px(ThemeMetrics::CONTROL_HEIGHT + 4.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.accent()))
            .child(field_text);

        let threads = self.filtered_threads();
        let mut view = div()
            .id("agentThreadsList")
            .flex_1()
            .min_h_0()
            .m(px(8.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(search);
        if threads.is_empty() && !query.is_empty() {
            let mut args = FluentArgs::new();
            args.set("arg1", query);
            return view
                .child(
                    div()
                        .id("agentNoThreadsMatch")
                        .mt(px(12.0))
                        .w_full()
                        .text_center()
                        .text_color(muted)
                        .child(tr_fmt_cx(cx, "agent-no-threads-match", &args)),
                )
                .into_any_element();
        }

        let now = now_ms();
        let current = self.controller.current();
        let select = colour_to_rgba(roles.select());
        let raised = colour_to_rgba(roles.raised());
        let mut list = div()
            .id("agentThreadRows")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll();
        let mut last_day: Option<ThreadDay> = None;
        for (row, thread) in threads.into_iter().enumerate() {
            let day = thread_day(&thread, now);
            if last_day.as_ref() != Some(&day) {
                let label = match &day {
                    ThreadDay::Project => tr_cx(cx, "agent-this-project"),
                    ThreadDay::Today => tr_cx(cx, "agent-today"),
                    ThreadDay::Yesterday => tr_cx(cx, "agent-yesterday"),
                    ThreadDay::Date(iso) => SharedString::from(iso.clone()),
                };
                list = list.child(
                    div()
                        .flex_none()
                        .pt(px(8.0))
                        .pb(px(4.0))
                        .text_size(px(12.0))
                        .text_color(muted)
                        .child(label),
                );
                last_day = Some(day);
            }
            let cost = if thread.cost_unknown {
                tr_cx(cx, "agent-cost-not-reported").to_string()
            } else {
                format!("${:.2}", thread.cost)
            };
            let details = [thread.files.join(", "), thread.model.clone(), cost]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let title = if thread.title.is_empty() {
                tr_cx(cx, "agent-new-thread")
            } else {
                SharedString::from(thread.title.clone())
            };
            let highlighted = thread.id == current;
            let id = thread.id.clone();
            list = list.child(
                div()
                    .id(("agentThreadRow", row))
                    .flex_none()
                    .px(px(8.0))
                    .py(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .when(highlighted, |d| d.bg(select))
                    .when(!highlighted, |d| d.hover(move |s| s.bg(raised)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(muted)
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(SharedString::from(details)),
                            ),
                    )
                    .children(state_chip(&thread.state, &roles, cx))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _: &mut Window, cx| {
                            this.controller.open(&id);
                            this.threads_list_open = false;
                            cx.notify();
                        }),
                    ),
            );
        }
        view = view.child(list);
        view.into_any_element()
    }
}
