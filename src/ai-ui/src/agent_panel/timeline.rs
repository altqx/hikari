use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, FontWeight, Render, Rgba, ScrollHandle, SharedString, Stateful, Subscription,
    WeakEntity, Window, accesskit, canvas, div, prelude::*, px, relative,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::agent_controller::{AgentController, OpenThreadView};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, ButtonKind, ScrollBar, ToolButton, scroll_area, theme_icon, tinted_icon,
};
use hikari_shell::{
    CommandRegistry, EmptyStateView, LayoutDirection, active_theme, colour_to_rgba,
    panel_padding_px, program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFontStyled};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::Value;

use super::answer::{self, answer_text};
use super::component::ComponentDownload;
use super::items::TAG_SOURCES;
use super::popups::PopupAnchors;
use super::{AgentPanelView, RestoreCheckpointCb};
use crate::commands::CMD_SHOW_AI_REVIEW;
use crate::direction::{flow_row, padded};
use crate::{tr_cx, tr_fmt_cx};

const SOURCES_SHOWN: usize = 5;

pub(super) fn token_text(n: i64) -> String {
    if n >= 1000 {
        let decimals = if n >= 100_000 { 0 } else { 1 };
        format!("{:.*}K", decimals, n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

pub(super) fn money_text(v: f64) -> String {
    format!("${v:.2}")
}

fn short_time(ms: i64) -> String {
    let Ok(ms) = u64::try_from(ms) else {
        return String::new();
    };
    let Ok(ts) = Timestamp::try_from(UNIX_EPOCH + Duration::from_millis(ms)) else {
        return String::new();
    };
    let zoned = ts.to_zoned_datetime(TimeZone::system());
    format!("{:02}:{:02}", zoned.hour(), zoned.minute())
}

pub(super) fn str_of<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or("")
}

fn flag(item: &Value, key: &str) -> bool {
    item.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(super) fn link_button(
    id: impl Into<ElementId>,
    icon: &str,
    label: SharedString,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    flow_row(cx)
        .id(id)
        .role(accesskit::Role::Link)
        .aria_label(label.clone())
        .group("agent-link")
        .flex_none()
        .min_w_0()
        .p(px(2.0))
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .text_color(colour_to_rgba(roles.accent()))
        .child(tinted_icon(
            icon,
            14.0,
            roles.accent(),
            roles.accent(),
            window,
            cx,
        ))
        .child(
            div()
                .min_w_0()
                .text_ellipsis()
                .whitespace_nowrap()
                .group_hover("agent-link", |s| s.underline())
                .child(label),
        )
}

pub(super) fn card(id: impl Into<ElementId>, edge: Colour, cx: &App) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let edged = edge != roles.line();
    div()
        .id(id)
        .relative()
        .w_full()
        .px(px(12.0))
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .overflow_hidden()
        .rounded(px(ThemeMetrics::POPUP_RADIUS))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(edge))
        .when(edged, |d| {
            d.child(
                div()
                    .absolute()
                    .map(|d| match program_direction(cx) {
                        LayoutDirection::Ltr => d.left_0(),
                        LayoutDirection::Rtl => d.right_0(),
                    })
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .bg(colour_to_rgba(edge)),
            )
        })
}

pub struct TimelineView {
    pub(super) panel: WeakEntity<AgentPanelView>,
    pub(super) panel_focus: FocusHandle,
    pub(super) controller: AgentController,
    pub(super) anchors: Rc<PopupAnchors>,
    timeline_scroll: ScrollHandle,
    timeline_count: usize,
    pub(super) timeline_unfolds: bool,
    timeline_thread: String,
    tail_index: Option<usize>,
    pub(super) expanded: BTreeSet<(usize, u32)>,
    pub(super) expanded_details: BTreeSet<u64>,
    pub(super) replying: Option<u64>,
    pub(super) reply: Entity<InputState>,
    restore_checkpoint_cb: Option<RestoreCheckpointCb>,
    pub(super) answer: answer::AnswerState,
    pub(super) proposal_focus: FocusHandle,
    proposal_wants_focus: bool,
    pub(super) download: ComponentDownload,
    render_count: Cell<usize>,
    _reply_sub: Subscription,
}

impl TimelineView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        panel_focus: FocusHandle,
        controller: AgentController,
        anchors: Rc<PopupAnchors>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reply = cx.new(|cx| InputState::new(window, cx));
        let _reply_sub =
            cx.subscribe_in(&reply, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(ask) = this.replying
                {
                    this.send_reply(ask, this.reply_answer_for(ask), window, cx);
                }
            });
        let download = ComponentDownload::new(controller.features());
        let tail_index = controller.streaming_tail().map(|t| t.item_index);
        Self {
            panel,
            panel_focus,
            controller,
            anchors,
            timeline_scroll: ScrollHandle::new(),
            timeline_count: 0,
            timeline_unfolds: false,
            timeline_thread: String::new(),
            tail_index,
            expanded: BTreeSet::new(),
            expanded_details: BTreeSet::new(),
            replying: None,
            reply,
            restore_checkpoint_cb: None,
            answer: answer::AnswerState::default(),
            proposal_focus: cx.focus_handle(),
            proposal_wants_focus: false,
            download,
            render_count: Cell::new(0),
            _reply_sub,
        }
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub(super) fn items(&self) -> Vec<Value> {
        self.controller.items()
    }

    pub(super) fn in_sub_agent(&self) -> bool {
        self.controller
            .thread()
            .is_some_and(|thread| thread.child.is_some())
    }

    pub(super) fn sync_tail_index(
        &mut self,
        tail_index: Option<usize>,
        force_notify: bool,
        cx: &mut Context<Self>,
    ) {
        if self.tail_index != tail_index || force_notify {
            self.tail_index = tail_index;
            cx.notify();
        }
    }

    pub(super) fn set_restore_checkpoint(&mut self, cb: RestoreCheckpointCb) {
        self.restore_checkpoint_cb = Some(cb);
    }

    pub(super) fn set_reply_placeholder(
        &self,
        text: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.reply
            .update(cx, |field, cx| field.set_placeholder(text, window, cx));
    }

    pub(super) fn toggle_details(&mut self, ask_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_details.remove(&ask_id) {
            self.expanded_details.insert(ask_id);
        }
        cx.notify();
    }

    pub(super) fn details_expanded(&self, ask_id: u64) -> bool {
        self.expanded_details.contains(&ask_id)
    }

    pub(super) fn blur_answer(&mut self) {
        self.answer.blur();
    }

    pub(super) fn close_answer_popups(&mut self, cx: &mut Context<Self>) -> bool {
        if self.answer.close_popups() {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn cancel_reply(&mut self, cx: &mut Context<Self>) -> bool {
        if self.replying.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn follow_download(&mut self) {
        self.download.follow(self.controller.features());
    }

    pub(super) fn mark_proposal_wants_focus(&mut self, wants: bool) {
        self.proposal_wants_focus = wants;
    }

    pub(super) fn newest_open_proposal(&self) -> Option<usize> {
        self.items().iter().rposition(|item| {
            str_of(item, "kind") == "proposal" && str_of(item, "status") == "open"
        })
    }

    pub(super) fn focus_new_proposal(
        &mut self,
        composer_focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.proposal_wants_focus && !composer_focused && self.newest_open_proposal().is_some() {
            self.proposal_wants_focus = false;
            window.focus(&self.proposal_focus, cx);
        }
    }

    pub(super) fn send_reply(
        &mut self,
        ask: u64,
        answer: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.reply.read(cx).value();
        self.controller.answer(ask, answer, &text);
        self.replying = None;
        cx.notify();
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.focus_panel(window, cx));
        });
    }

    pub(super) fn open_settings(&self, setting: &str, window: &mut Window, cx: &mut App) {
        let _ = CommandRegistry::dispatch_global(
            "GLOBAL_SETTINGS",
            &serde_json::json!({ "link": format!("hikarisub://settings/{setting}") }),
            Some(window),
            cx,
        );
    }

    pub(super) fn focus_composer(&self, window: &mut Window, cx: &mut App) {
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.focus_composer(window, cx));
        });
    }

    pub(super) fn set_composer_text(&self, text: String, window: &mut Window, cx: &mut App) {
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                panel.set_composer_text(text, window, cx);
                panel.focus_composer(window, cx);
            });
        });
    }

    pub(super) fn show_thread(&self, id: &str, window: &mut Window, cx: &mut App) {
        let id = id.to_owned();
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.show_thread(&id, window, cx));
        });
    }

    pub(super) fn render_no_provider(&self, cx: &mut Context<Self>) -> AnyElement {
        let open_settings = Button::new("agentOpenSettings", tr_cx(cx, "agent-open-settings-ai"))
            .icon("settings")
            .primary()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_settings(hikari_settings::ids::AI_OFF, window, cx);
            }));
        let empty = EmptyStateView::new(tr_cx(cx, "agent-add-a-provider-to-use"))
            .with_detail(tr_cx(cx, "agent-hikarisub-has-no-ai-server"))
            .with_detail(tr_cx(cx, "agent-nothing-is-sent-until-you"))
            .with_icon("ai-assistant")
            .with_button(open_settings);
        div().flex_1().min_h_0().child(empty).into_any_element()
    }

    pub(super) fn render_project_instructions(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = colour_to_rgba(active_theme(cx).roles.muted());
        flow_row(cx)
            .id("agentProjectInstructions")
            .flex_none()
            .mt(px(4.0))
            .mx(panel_padding_px())
            .items_center()
            .gap(px(8.0))
            .child(theme_icon("notice-info", 14.0, true, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(muted)
                    .child(tr_cx(cx, "agent-this-project-s-agents-md")),
            )
            .child(
                Button::new("agentOpenProjectInstructions", tr_cx(cx, "agent-open"))
                    .flat()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, _| {
                        this.controller.open_project_instructions();
                    })),
            )
    }

    pub(super) fn render_timeline(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self.items();
        let thread_id = self.controller.current();
        if thread_id != self.timeline_thread {
            self.timeline_thread = thread_id;
            self.expanded.clear();
            self.answer.clear();
            self.replying = None;
            self.timeline_count = usize::MAX;
        }
        let unfolds = std::mem::take(&mut self.timeline_unfolds);
        let at_end =
            -self.timeline_scroll.offset().y + px(1.0) >= self.timeline_scroll.max_offset().y;
        if items.len() != self.timeline_count || (at_end && !unfolds) {
            self.timeline_count = items.len();
            self.timeline_scroll.scroll_to_bottom();
        }
        let running = self.controller.thread().is_some_and(|t| t.running);
        let tail_index = self.tail_index;
        let last = items.len().saturating_sub(1);
        let mut timeline = div()
            .id("agentTimeline")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.timeline_scroll)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px());
        for (index, item) in items.iter().enumerate() {
            if tail_index == Some(index) {
                continue;
            }
            let row = match str_of(item, "kind") {
                "user" => self.render_user_item(index, item, window, cx),
                "text" => self.render_text_item(index, item, index == last && running, window, cx),
                "change" => self.render_change_item(index, item, window, cx),
                "proposal" if str_of(item, "status") == "applied" => continue,
                "proposal" => self.render_proposal_item(index, item, window, cx),
                "tool" => self.render_tool_item(index, item, window, cx),
                "plan" => self.render_plan_item(index, item, cx),
                "ask" => self.render_ask_item(index, item, window, cx),
                "notice" => self.render_notice_item(index, item, index == last, window, cx),
                "search" => self.render_search_item(index, item, window, cx),
                "script" => self.render_script_item(index, item, window, cx),
                "tasks" => self.render_tasks_item(index, item, window, cx),
                "estimate" => self.render_estimate_item(index, item, window, cx),
                "install" => self.render_install_item(index, item, window, cx),
                "compaction" => self.render_compaction_item(index, item, window, cx),
                _ => continue,
            };
            timeline = timeline.child(div().flex_none().w_full().child(row));
        }
        scroll_area(
            div()
                .flex_1()
                .min_h(px(super::AGENT_TIMELINE_MIN_HEIGHT_PX)),
            timeline,
            ScrollBar::vertical("agentTimelineScrollBar", &self.timeline_scroll),
        )
        .into_any_element()
    }

    fn render_user_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let rtl = program_direction(cx).is_rtl();
        let brief = flag(item, "brief");
        let results = flag(item, "results");
        let from_agent = brief || results;
        let mut text = str_of(item, "text").to_owned();
        if results {
            text = match text.split_once('\n') {
                Some((_, rest)) => rest.trim_start_matches('\n').to_owned(),
                None => String::new(),
            };
        }
        let bubble_border: gpui::Hsla = if from_agent {
            colour_to_rgba(roles.line()).into()
        } else {
            gpui::transparent_black()
        };
        let bubble = div()
            .p(px(8.0))
            .rounded(px(8.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(bubble_border)
            .when(brief, |d| d.w_full())
            .when(!brief, |d| d.max_w(relative(0.86)))
            .when(results, |d| d.line_clamp(12))
            .child(SharedString::from(text));
        let mut column = div()
            .id(("agentUser", index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .when(brief != rtl, |d| d.items_start())
            .when(brief == rtl, |d| d.items_end());
        if from_agent {
            column = column.child(div().text_color(muted).child(tr_cx(
                cx,
                if brief {
                    "agent-brief-written-by-the-agent"
                } else {
                    "agent-results-from-your-sub-agents"
                },
            )));
        }
        column = column.child(bubble);
        if !brief {
            let mut meta = String::new();
            if flag(item, "steered") {
                meta.push_str(&tr_cx(cx, "agent-steered"));
                meta.push_str(" · ");
            }
            if let Some(ms) = item.get("time").and_then(Value::as_i64) {
                meta.push_str(&short_time(ms));
            }
            let turn = item.get("turn").and_then(Value::as_i64).unwrap_or(0);
            let restore = (turn > 0
                && self.restore_checkpoint_cb.is_some()
                && !self.in_sub_agent())
            .then(|| {
                link_button(
                    ("agentRestore", index),
                    "checkpoint",
                    tr_cx(cx, "agent-restore-checkpoint"),
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                    if let Some(cb) = &this.restore_checkpoint_cb {
                        cb(turn);
                    }
                }))
            });
            column = column.child(
                flow_row(cx)
                    .items_center()
                    .gap(px(6.0))
                    .child(div().text_color(muted).child(SharedString::from(meta)))
                    .children(restore),
            );
        }
        column.into_any_element()
    }

    fn render_text_item(
        &self,
        index: usize,
        item: &Value,
        streaming: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let citations: Vec<Value> = item
            .get("citations")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut answer = div()
            .id(("agentAnswer", index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.render_answer_text(index, answer_text(item, streaming), cx))
            .children(
                Some(str_of(item, "searchSuggestions"))
                    .filter(|html| !html.is_empty())
                    .and_then(|html| self.render_search_suggestions(index, html, cx)),
            );
        if citations.is_empty() {
            return answer.into_any_element();
        }
        let all = self.expanded.contains(&(index, TAG_SOURCES));
        let mut sources = div()
            .id(("agentSources", index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                flow_row(cx)
                    .items_center()
                    .gap(px(8.0))
                    .child(tinted_icon(
                        "citations",
                        14.0,
                        roles.muted(),
                        roles.muted(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr_cx(cx, "agent-sources")),
                    ),
            );
        let shown = if all {
            citations.len()
        } else {
            citations.len().min(SOURCES_SHOWN)
        };
        for (row, citation) in citations.iter().take(shown).enumerate() {
            let url = str_of(citation, "url").to_owned();
            let number = citation
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .to_string();
            let site = self.controller.site_of(&url);
            let open = url.clone();
            let link_bounds = Rc::new(Cell::new(Bounds::default()));
            let on_hover = self.source_link_hover(
                index,
                citation.get("index").and_then(Value::as_u64).unwrap_or(0),
                link_bounds.clone(),
                cx,
            );
            sources = sources.child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(14.0))
                            .text_color(muted)
                            .child(SharedString::from(number)),
                    )
                    .child(
                        link_button(
                            ElementId::NamedInteger(
                                format!("agentSource_{index}").into(),
                                row as u64,
                            ),
                            "open-link",
                            SharedString::from(str_of(citation, "title").to_owned()),
                            window,
                            cx,
                        )
                        .relative()
                        .max_w(relative(0.65))
                        .child(
                            canvas(move |bounds, _, _| link_bounds.set(bounds), |_, _, _, _| {})
                                .absolute()
                                .size_full(),
                        )
                        .on_hover(on_hover)
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, _| {
                                this.controller.open_link(&open);
                            },
                        )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(muted)
                            .child(SharedString::from(site)),
                    ),
            );
        }
        if !all && citations.len() > SOURCES_SHOWN {
            let mut args = FluentArgs::new();
            args.set("count", (citations.len() - SOURCES_SHOWN) as i64);
            sources = sources.child(
                flow_row(cx).child(
                    link_button(
                        ("agentMoreSources", index),
                        "chevron-down",
                        tr_fmt_cx(cx, "agent-show-more", &args),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.timeline_unfolds = true;
                            this.expanded.insert((index, TAG_SOURCES));
                            cx.notify();
                        },
                    )),
                ),
            );
        }
        answer = answer.child(sources);
        answer.into_any_element()
    }

    fn render_change_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let name = str_of(item, "name");
        let title = str_of(item, "title");
        let label = if title.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {title}")
        };
        let judged = flag(item, "judged")
            .then(|| super::threads::chip(tr_cx(cx, "agent-judge-approved"), roles.success()));
        card(("agentChange", index), roles.accent(), cx)
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .child(theme_icon("run-applied", 14.0, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(label)),
                    )
                    .children(judged)
                    .child(
                        link_button(
                            ("agentChangeReview", index),
                            "review-keep",
                            tr_cx(cx, "agent-review"),
                            window,
                            cx,
                        )
                        .on_click(|_, window, cx| {
                            let _ = CommandRegistry::dispatch_global(
                                CMD_SHOW_AI_REVIEW,
                                &Value::Null,
                                Some(window),
                                cx,
                            );
                        }),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_compact_offer(
        &self,
        thread: &OpenThreadView,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let used = if thread.compact_window > 0 {
            thread.context_tokens as f64 / thread.compact_window as f64
        } else {
            0.0
        };
        if thread.child.is_some()
            || thread.external
            || thread.running
            || self.controller.auto_compact()
            || used < 0.97
        {
            return None;
        }
        let roles = active_theme(cx).roles;
        let mut args = FluentArgs::new();
        args.set("arg1", token_text(thread.context_tokens));
        args.set("arg2", token_text(thread.compact_window));
        let offer = card("agentCompactOffer", roles.warning(), cx)
            .child(
                flow_row(cx)
                    .items_center()
                    .gap(px(8.0))
                    .child(tinted_icon(
                        "notice-warning",
                        14.0,
                        roles.warning(),
                        roles.warning(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr_cx(cx, "agent-this-conversation-is-nearly-full")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_fmt_cx(
                        cx,
                        "agent-of-tokens-automatic-compaction-is",
                        &args,
                    )),
            )
            .child(
                flow_row(cx)
                    .gap(px(6.0))
                    .child(
                        Button::new("agentOfferCompact", tr_cx(cx, "agent-compact-thread"))
                            .icon("compact")
                            .kind(ButtonKind::Highlighted)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.compact("");
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(
                            "agentOfferSummaryThread",
                            tr_cx(cx, "agent-new-thread-from-summary"),
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.controller.new_thread_from_summary();
                                cx.notify();
                            },
                        )),
                    ),
            );
        Some(
            div()
                .px(panel_padding_px())
                .pb(px(4.0))
                .child(offer)
                .into_any_element(),
        )
    }

    pub(super) fn render_queued(
        &self,
        thread: &OpenThreadView,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if thread.child.is_some() || thread.queued.is_empty() {
            return None;
        }
        let roles = active_theme(cx).roles;
        let queued = tr_fmt_cx(cx, "agent-queued", &{
            let mut args = FluentArgs::new();
            args.set("arg1", thread.queued.clone());
            args
        });
        let edit_text = thread.queued.clone();
        Some(
            padded(flow_row(cx), 8.0, 4.0, cx)
                .mx(panel_padding_px())
                .h(px(ThemeMetrics::CONTROL_HEIGHT + 8.0))
                .items_center()
                .gap(px(4.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.raised()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .child(theme_icon("history", 14.0, true, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(queued),
                )
                .child(
                    Button::new("agentSteerNow", tr_cx(cx, "agent-steer-now"))
                        .flat()
                        .disabled(!thread.running)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.steer();
                            cx.notify();
                        })),
                )
                .child(
                    ToolButton::new("agentQueuedEdit", "edit", tr_cx(cx, "agent-edit")).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.controller.set_queued("");
                            this.set_composer_text(edit_text.clone(), window, cx);
                        }),
                    ),
                )
                .child(
                    ToolButton::new(
                        "agentQueuedRemove",
                        "clear",
                        tr_cx(cx, "agent-remove-8cc8aa74"),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.set_queued("");
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_meter(
        &self,
        thread: &OpenThreadView,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let can_compact = !thread.external;
        let context_used = if thread.compact_window > 0 {
            thread.context_tokens as f64 / thread.compact_window as f64
        } else {
            0.0
        };
        let hot = can_compact && context_used >= 0.9;
        let used = if thread.context_window > 0 {
            (thread.context_tokens as f64 / thread.context_window as f64).min(1.0)
        } else {
            0.0
        };
        let tokens_label = if thread.context_window > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", token_text(thread.context_tokens));
            args.set("arg2", token_text(thread.context_window));
            tr_fmt_cx(cx, "agent-of-tokens", &args)
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", token_text(thread.context_tokens));
            tr_fmt_cx(cx, "agent-tokens", &args)
        };
        let note = if thread.compacting {
            Some(tr_cx(cx, "agent-compacting"))
        } else if hot && thread.running && self.controller.auto_compact() {
            Some(tr_cx(cx, "agent-compacts-at-the-next-tool"))
        } else {
            None
        };
        let tokens = match note {
            Some(note) => format!("{tokens_label} · {note}"),
            None => tokens_label.to_string(),
        };
        let cost = if thread.cost_unknown && thread.cost == 0.0 {
            tr_cx(cx, "agent-cost-not-reported").to_string()
        } else if thread.cap > 0.0 {
            let mut args = FluentArgs::new();
            args.set("arg1", money_text(thread.cost));
            args.set("arg2", money_text(thread.cap));
            tr_fmt_cx(cx, "agent-of", &args).to_string()
        } else {
            money_text(thread.cost)
        };
        let over = thread.cap > 0.0 && thread.cost >= thread.cap;
        let hot_ink: Rgba = colour_to_rgba(if hot { roles.warning() } else { roles.muted() });
        flow_row(cx)
            .id("agentMeter")
            .flex_none()
            .mx(panel_padding_px())
            .mt(px(4.0))
            .items_center()
            .gap(px(8.0))
            .type_role(TypeRole::SMALL, cx)
            .when(thread.context_window > 0, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(px(64.0))
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(colour_to_rgba(roles.raised()))
                        .child(div().h_full().w(relative(used as f32)).rounded(px(2.0)).bg(
                            colour_to_rgba(if hot { roles.warning() } else { roles.accent() }),
                        )),
                )
            })
            .when(hot, |d| {
                d.child(tinted_icon(
                    "notice-warning",
                    14.0,
                    roles.warning(),
                    roles.warning(),
                    window,
                    cx,
                ))
            })
            .child(
                div()
                    .id("agentTokens")
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(hot_ink)
                    .child(SharedString::from(tokens)),
            )
            .child(
                div()
                    .id("agentCost")
                    .flex_none()
                    .text_color(colour_to_rgba(if over {
                        roles.danger()
                    } else {
                        roles.muted()
                    }))
                    .child(SharedString::from(cost)),
            )
            .into_any_element()
    }
}

impl Render for TimelineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let ready = self.controller.ready();
        let open_thread = self.controller.thread();
        let in_sub_agent = open_thread.as_ref().is_some_and(|t| t.child.is_some());

        let timeline_body = if !ready {
            self.render_no_provider(cx)
        } else {
            self.render_timeline(window, cx)
        };
        let compact_offer = open_thread
            .as_ref()
            .filter(|_| ready && !in_sub_agent)
            .and_then(|t| self.render_compact_offer(t, window, cx));
        let queued = open_thread
            .as_ref()
            .filter(|_| ready && !in_sub_agent)
            .and_then(|t| self.render_queued(t, window, cx));
        let meter = (ready && self.controller.cost_meter())
            .then(|| {
                open_thread
                    .as_ref()
                    .map(|t| self.render_meter(t, window, cx))
            })
            .flatten();
        let component_strip = self.render_component_strip(window, cx);
        let sub_agent = open_thread
            .as_ref()
            .filter(|_| ready)
            .and_then(|thread| Some((thread, thread.child.as_ref()?)));
        let sub_agent_banner =
            sub_agent.map(|(_, child)| self.render_sub_agent_banner(child, window, cx));
        let sub_agent_footer =
            sub_agent.map(|(thread, child)| self.render_sub_agent_footer(thread, child, cx));
        let project_instructions = open_thread
            .as_ref()
            .is_some_and(|t| ready && t.project_instructions)
            .then(|| self.render_project_instructions(window, cx));

        div()
            .id("agentTimelineStage")
            .size_full()
            .flex()
            .flex_col()
            .children(component_strip)
            .children(sub_agent_banner)
            .children(project_instructions)
            .child(timeline_body)
            .children(compact_offer)
            .children(queued)
            .children(meter)
            .children(sub_agent_footer)
            .children(self.render_citation_hover(window, cx))
    }
}
