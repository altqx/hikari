use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    SharedString, accesskit, canvas, div, prelude::*, px,
};
use hikari_ai::agent_controller::ThreadListItem;
use hikari_ai::thread::iso_day_of_ms;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ScrollBar, TextField, scroll_area};
use hikari_shell::{EmptyStateView, active_theme, colour_to_rgba, panel_padding_px};
use hikari_theme::{Colour, Roles, ThemeMetrics, TypeRole, UiFontStyled};

use super::AgentPanelView;
use crate::direction::flow_row;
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
        let query = self.thread_search.read(cx).value().trim().to_owned();
        let search = TextField::new("agentThreadSearch", &self.thread_search)
            .height(ThemeMetrics::CONTROL_HEIGHT + 4.0)
            .aria_label(tr_cx(cx, "agent-search-threads"));

        let threads = self.filtered_threads(cx);
        let mut view = div()
            .id("agentThreadsList")
            .flex_1()
            .min_h_0()
            .m(panel_padding_px())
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
                        .flex_1()
                        .min_h_0()
                        .child(EmptyStateView::new(tr_fmt_cx(
                            cx,
                            "agent-no-threads-match",
                            &args,
                        ))),
                )
                .into_any_element();
        }

        let now = now_ms();
        let current = self.controller.current();
        let select = colour_to_rgba(roles.select());
        let focus = colour_to_rgba(roles.focus());
        let raised = colour_to_rgba(roles.raised());
        let mut list = div()
            .id("agentThreadRows")
            .role(accesskit::Role::List)
            .aria_label(tr_cx(cx, "agent-threads"))
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.threads_scroll);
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
                        .type_role(TypeRole::SMALL, cx)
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
            let details = SharedString::from(details);
            let title = if thread.title.is_empty() {
                tr_cx(cx, "agent-new-thread")
            } else {
                SharedString::from(thread.title.clone())
            };
            let highlighted = thread.id == current;
            let id = thread.id.clone();
            let (keyed, clicked) = (id.clone(), id.clone());
            let bounds = Rc::new(Cell::new(Bounds::default()));
            let drawn = bounds.clone();
            list = list.child(
                flow_row(cx)
                    .id(("agentThreadRow", row))
                    .role(accesskit::Role::ListItem)
                    .aria_label(title.clone())
                    .aria_description(details.clone())
                    .aria_selected(highlighted)
                    .tab_index(0)
                    .focus_visible(move |s| s.border_color(focus))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .relative()
                    .child(
                        canvas(move |area, _, _| drawn.set(area), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if key.key == "menu" || (key.key == "f10" && key.modifiers.shift) {
                            let row = bounds.get();
                            this.controller.open(&keyed);
                            this.open_thread_menu_at(row.origin, Some(row), window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.controller.open(&clicked);
                            this.open_thread_menu_at(event.position, None, window, cx);
                        }),
                    )
                    .flex_none()
                    .px(px(8.0))
                    .py(px(6.0))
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
                                    .type_role(TypeRole::SMALL, cx)
                                    .text_color(muted)
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(details),
                            ),
                    )
                    .children(state_chip(&thread.state, &roles, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.show_thread(&id, window, cx);
                    })),
            );
        }
        view = view.child(scroll_area(
            div().flex_1().min_h_0(),
            list,
            ScrollBar::vertical("agentThreadsScrollBar", &self.threads_scroll),
        ));
        view.into_any_element()
    }
}
