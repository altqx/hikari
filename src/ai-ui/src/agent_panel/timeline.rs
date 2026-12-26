use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, FontWeight, ListAlignment, ListOffset, ListState, Render, Rgba, SharedString,
    Stateful, Subscription, WeakEntity, Window, accesskit, canvas, div, prelude::*, px, relative,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::agent_controller::{AgentController, OpenThreadView};
use hikari_api::{ClipMetadata, ClipStore};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, ButtonKind, LazyRows, ScrollBar, ToolButton, follow_rows, scroll_area, theme_icon,
    tinted_icon,
};
use hikari_shell::{
    CommandRegistry, EmptyStateView, LayoutDirection, active_theme, colour_to_rgba,
    panel_padding_px, program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFontStyled};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::Value;

use super::action_dock::pending_action_index_set;
use super::answer::{self, answer_text, has_inline_citations};
use super::batch_edit_card::parse_batch_edit_item;
use super::component::ComponentDownload;
use super::diff_card::ChangeCardState;
use super::items::TAG_SOURCES;
use super::popups::PopupAnchors;
use super::visual_review::{
    VisualCompareState, VisualReviewCache, parse_burned_clip_item, parse_visual_compare_item,
};
use super::{AgentPanelView, TimelineAction, TimelineActionCb};
use crate::direction::{flow_row, padded};
use crate::{tr_cx, tr_fmt_cx};

const SOURCES_SHOWN: usize = 5;
const TIMELINE_OVERSCAN_PX: f32 = 240.0;
const TIMELINE_ROW_HEIGHT_PX: f32 = 64.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineRow {
    Item(usize),
    ToolGroup {
        first_index: usize,
        indices: Vec<usize>,
    },
}

pub fn is_groupable_read_tool(item: &Value) -> bool {
    if str_of(item, "kind") != "tool" || str_of(item, "status") == "failed" {
        return false;
    }
    if parse_batch_edit_item(item).is_some()
        || parse_burned_clip_item(item).is_some()
        || parse_visual_compare_item(item).is_some()
    {
        return false;
    }
    if let Some(read) = item.get("read").and_then(Value::as_bool) {
        return read;
    }
    let tool = str_of(item, "tool");
    tool.starts_with("read_")
        || tool.starts_with("get_")
        || tool.starts_with("find_")
        || tool.starts_with("list_")
        || tool.starts_with("inspect_")
        || matches!(tool, "web_search" | "web_fetch")
}

pub fn build_timeline_rows(
    items: &[Value],
    tail_index: Option<usize>,
    pending_dock: &BTreeSet<usize>,
) -> Vec<TimelineRow> {
    let mut rows = Vec::new();
    let mut read_run: Vec<usize> = Vec::new();

    let flush_run = |rows: &mut Vec<TimelineRow>, read_run: &mut Vec<usize>| {
        if read_run.len() >= 2 {
            let first_index = read_run[0];
            rows.push(TimelineRow::ToolGroup {
                first_index,
                indices: std::mem::take(read_run),
            });
        } else if let Some(only) = read_run.pop() {
            rows.push(TimelineRow::Item(only));
        }
    };

    for (index, item) in items.iter().enumerate() {
        if tail_index == Some(index) || pending_dock.contains(&index) {
            continue;
        }
        let kind = str_of(item, "kind");
        if kind == "proposal" && str_of(item, "status") == "applied" {
            continue;
        }
        if !matches!(
            kind,
            "user"
                | "text"
                | "thought"
                | "thinking"
                | "reasoning"
                | "change"
                | "proposal"
                | "tool"
                | "plan"
                | "ask"
                | "notice"
                | "search"
                | "script"
                | "tasks"
                | "estimate"
                | "install"
                | "compaction"
                | "visual"
                | "visual_qa"
                | "artifact"
                | "clip"
                | "batch_edit"
        ) {
            continue;
        }
        if is_groupable_read_tool(item) {
            read_run.push(index);
        } else {
            flush_run(&mut rows, &mut read_run);
            rows.push(TimelineRow::Item(index));
        }
    }
    flush_run(&mut rows, &mut read_run);
    rows
}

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
    timeline_list: ListState,
    empty_workflows_scroll: gpui::ScrollHandle,
    shown_rows: Vec<TimelineRow>,
    cached_items: Vec<Value>,
    pub(super) timeline_unfolds: bool,
    timeline_thread: String,
    tail_index: Option<usize>,
    pub(super) expanded: BTreeSet<(usize, u32)>,
    pub(super) expanded_details: BTreeSet<u64>,
    pub(super) copied_code_block: Option<(usize, usize)>,
    pub(super) replying: Option<u64>,
    pub(super) reply: Entity<InputState>,
    has_restore_checkpoint: bool,
    pub(super) timeline_action_cb: Option<TimelineActionCb>,
    pub(super) clip_store: Option<ClipStore>,
    pub(super) clip_meta_cache: HashMap<String, Option<ClipMetadata>>,
    pub(super) visual_cache: VisualReviewCache,
    pub(super) visual_compare_states: HashMap<usize, VisualCompareState>,
    pub(super) playing_clips: HashSet<String>,
    pub(super) change_card_states: HashMap<usize, ChangeCardState>,
    pub(super) batch_undone: BTreeSet<usize>,
    pub(super) answer: answer::AnswerState,
    pub(super) download: ComponentDownload,
    render_count: Cell<usize>,
    _reply_sub: Subscription,
    _release_sub: Subscription,
}

impl TimelineView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        panel_focus: FocusHandle,
        controller: AgentController,
        anchors: Rc<PopupAnchors>,
        timeline_action_cb: Option<TimelineActionCb>,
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
        let _release_sub = cx.on_release(|this: &mut Self, cx| {
            this.clear_visual_cache(None, cx);
        });
        let download = ComponentDownload::new(controller.features());
        let tail_index = controller.streaming_tail().map(|t| t.item_index);
        Self {
            panel,
            panel_focus,
            controller,
            anchors,
            timeline_list: ListState::new(0, ListAlignment::Top, px(TIMELINE_OVERSCAN_PX)),
            empty_workflows_scroll: gpui::ScrollHandle::new(),
            shown_rows: Vec::new(),
            cached_items: Vec::new(),
            timeline_unfolds: false,
            timeline_thread: String::new(),
            tail_index,
            expanded: BTreeSet::new(),
            expanded_details: BTreeSet::new(),
            copied_code_block: None,
            replying: None,
            reply,
            has_restore_checkpoint: false,
            timeline_action_cb,
            clip_store: None,
            clip_meta_cache: HashMap::new(),
            visual_cache: VisualReviewCache::new(),
            visual_compare_states: HashMap::new(),
            playing_clips: HashSet::new(),
            change_card_states: HashMap::new(),
            batch_undone: BTreeSet::new(),
            answer: answer::AnswerState::default(),
            download,
            render_count: Cell::new(0),
            _reply_sub,
            _release_sub,
        }
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub fn visible_rows(&self) -> &[TimelineRow] {
        &self.shown_rows
    }

    pub fn list_item_count(&self) -> usize {
        self.timeline_list.item_count()
    }

    pub(super) fn set_timeline_action(&mut self, cb: TimelineActionCb) {
        self.timeline_action_cb = Some(cb);
    }

    pub(super) fn dispatch_timeline_action(&self, action: TimelineAction, cx: &mut App) -> bool {
        if let Some(cb) = &self.timeline_action_cb {
            cb(action, cx)
        } else {
            false
        }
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

    pub(super) fn set_has_restore_checkpoint(&mut self, enabled: bool) {
        self.has_restore_checkpoint = enabled;
    }

    pub(super) fn set_clip_store(&mut self, store: ClipStore) {
        self.clip_store = Some(store);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self.items();
        let thread_id = self.controller.current();
        let thread_changed = thread_id != self.timeline_thread;
        if thread_changed {
            self.timeline_thread = thread_id;
            self.expanded.clear();
            self.answer.clear();
            self.copied_code_block = None;
            self.replying = None;
            self.change_card_states.clear();
            self.batch_undone.clear();
            self.clear_visual_cache(Some(window), cx);
            self.shown_rows.clear();
            self.timeline_list.reset(0);
        }

        let max_y = self.timeline_list.max_offset_for_scrollbar().y;
        let cur_y = -self.timeline_list.scroll_px_offset_for_scrollbar().y;
        let was_at_bottom = thread_changed || max_y <= px(0.0) || cur_y + px(8.0) >= max_y;
        let prev_len = self.shown_rows.len();

        let pending = pending_action_index_set(&items);
        let rows = build_timeline_rows(&items, self.tail_index, &pending);
        let is_empty_main_thread =
            items.is_empty() && self.controller.thread().is_none_or(|t| t.child.is_none());
        self.cached_items = items;
        follow_rows(
            &self.timeline_list,
            &mut self.shown_rows,
            &rows,
            px(TIMELINE_ROW_HEIGHT_PX),
        );

        if is_empty_main_thread {
            let templates = self.controller.workflow_templates();
            return super::workflows::render_empty_state_workflows(
                self.panel.clone(),
                &templates,
                &self.empty_workflows_scroll,
                window,
                cx,
            );
        }

        let unfolds = std::mem::take(&mut self.timeline_unfolds);
        let new_len = self.shown_rows.len();
        if new_len > 0 && (thread_changed || (new_len > prev_len && was_at_bottom && !unfolds)) {
            self.timeline_list.scroll_to(ListOffset {
                item_ix: new_len,
                offset_in_item: px(0.0),
            });
        }

        let lazy = div()
            .id("agentTimeline")
            .role(accesskit::Role::List)
            .aria_label(tr_cx(cx, "agent-conversation-timeline"))
            .size_full()
            .child(LazyRows::new(
                &self.timeline_list,
                px(TIMELINE_ROW_HEIGHT_PX),
                cx.processor(Self::render_timeline_row),
            ));
        scroll_area(
            div()
                .flex_1()
                .min_h(px(super::AGENT_TIMELINE_MIN_HEIGHT_PX)),
            lazy,
            ScrollBar::vertical("agentTimelineScrollBar", &self.timeline_list),
        )
        .into_any_element()
    }

    fn render_timeline_row(
        &mut self,
        row_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row_spec) = self.shown_rows.get(row_ix).cloned() else {
            return div().into_any_element();
        };
        let running = self.controller.thread().is_some_and(|t| t.running);
        let last = self.cached_items.len().saturating_sub(1);
        let content = match row_spec {
            TimelineRow::ToolGroup {
                first_index,
                indices,
            } => self.render_tool_group_item(first_index, &indices, &self.cached_items, window, cx),
            TimelineRow::Item(index) => {
                let Some(item) = self.cached_items.get(index).cloned() else {
                    return div().into_any_element();
                };
                match str_of(&item, "kind") {
                    "user" => self.render_user_item(index, &item, window, cx),
                    "text" => {
                        self.render_text_item(index, &item, index == last && running, window, cx)
                    }
                    "thought" | "thinking" | "reasoning" => {
                        self.render_thought_item(index, &item, window, cx)
                    }
                    "change" => self.render_inline_change_card(index, &item, window, cx),
                    "proposal" => self.render_proposal_item(index, &item, window, cx),
                    "tool" => {
                        if let Some(batch) = parse_batch_edit_item(&item) {
                            self.render_batch_edit_card(index, &batch, &item, window, cx)
                        } else if let Some(clip) = parse_burned_clip_item(&item) {
                            self.render_burned_clip_card(index, &clip, window, cx)
                        } else if let Some(visual) = parse_visual_compare_item(&item) {
                            self.render_visual_compare_card(index, &visual, window, cx)
                        } else {
                            self.render_tool_item(index, &item, window, cx)
                        }
                    }
                    "visual" | "visual_qa" | "artifact" => {
                        if let Some(visual) = parse_visual_compare_item(&item) {
                            self.render_visual_compare_card(index, &visual, window, cx)
                        } else if let Some(clip) = parse_burned_clip_item(&item) {
                            self.render_burned_clip_card(index, &clip, window, cx)
                        } else {
                            div().into_any_element()
                        }
                    }
                    "clip" => {
                        if let Some(clip) = parse_burned_clip_item(&item) {
                            self.render_burned_clip_card(index, &clip, window, cx)
                        } else {
                            div().into_any_element()
                        }
                    }
                    "batch_edit" => {
                        if let Some(batch) = parse_batch_edit_item(&item) {
                            self.render_batch_edit_card(index, &batch, &item, window, cx)
                        } else {
                            div().into_any_element()
                        }
                    }
                    "plan" => self.render_plan_item(index, &item, window, cx),
                    "ask" => self.render_ask_item(index, &item, window, cx),
                    "notice" => self.render_notice_item(index, &item, index == last, window, cx),
                    "search" => self.render_search_item(index, &item, window, cx),
                    "script" => self.render_script_item(index, &item, window, cx),
                    "tasks" => self.render_tasks_item(index, &item, window, cx),
                    "estimate" => self.render_estimate_item(index, &item, window, cx),
                    "install" => self.render_install_item(index, &item, window, cx),
                    "compaction" => self.render_compaction_item(index, &item, window, cx),
                    _ => div().into_any_element(),
                }
            }
        };
        let pad = panel_padding_px();
        div()
            .w_full()
            .px(pad)
            .when(row_ix == 0, |d| d.pt(pad))
            .pb(px(8.0))
            .child(content)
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
            let turn = item.get("turn").and_then(Value::as_u64).unwrap_or(0);
            let restore =
                (turn > 0 && self.has_restore_checkpoint && !self.in_sub_agent()).then(|| {
                    link_button(
                        ("agentRestore", index),
                        "checkpoint",
                        tr_cx(cx, "agent-restore-checkpoint"),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            let panel = this.panel.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = panel.update(cx, |panel, cx| {
                                    panel.open_rewind_for_review_turn(turn, window, cx);
                                });
                            });
                        },
                    ))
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
        let body = if has_inline_citations(item) {
            self.render_answer_text(index, answer_text(item, streaming), cx)
        } else {
            self.render_markdown_answer(index, str_of(item, "text"), streaming, window, cx)
        };
        let mut answer = div()
            .id(("agentAnswer", index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(body)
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn groups_consecutive_read_tools_and_keeps_mutating_failed_and_thinking_distinct() {
        let items = vec![
            json!({ "kind": "user", "text": "Inspect episode" }),
            json!({ "kind": "thought", "text": "Checking signs", "durationMs": 2400 }),
            json!({ "kind": "tool", "tool": "read_lines", "read": true, "status": "done" }),
            json!({ "kind": "tool", "tool": "get_frame", "read": true, "status": "done" }),
            json!({ "kind": "tool", "tool": "find_lines", "read": true, "status": "done" }),
            json!({ "kind": "tool", "tool": "apply_edits", "read": false, "status": "done" }),
            json!({ "kind": "tool", "tool": "read_lines", "read": true, "status": "done" }),
            json!({ "kind": "text", "text": "Checked L142 at 04:12.40" }),
            json!({ "kind": "tool", "tool": "read_lines", "read": true, "status": "done" }),
            json!({ "kind": "tool", "tool": "get_state", "read": true, "status": "done" }),
            json!({ "kind": "tool", "tool": "get_frame", "read": true, "status": "failed" }),
            json!({ "kind": "ask", "ask": 1, "status": "open", "summary": "Allow?" }),
            json!({ "kind": "ask", "ask": 2, "status": "allowed", "summary": "Past ask" }),
            json!({ "kind": "text", "text": "Streaming tail" }),
        ];
        let pending = pending_action_index_set(&items);
        let rows = build_timeline_rows(&items, Some(13), &pending);

        assert_eq!(
            rows,
            vec![
                TimelineRow::Item(0),
                TimelineRow::Item(1),
                TimelineRow::ToolGroup {
                    first_index: 2,
                    indices: vec![2, 3, 4],
                },
                TimelineRow::Item(5),
                TimelineRow::Item(6),
                TimelineRow::Item(7),
                TimelineRow::ToolGroup {
                    first_index: 8,
                    indices: vec![8, 9],
                },
                TimelineRow::Item(10),
                TimelineRow::Item(12),
            ]
        );
    }
}
