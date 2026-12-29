use std::cell::Cell;
use std::collections::BTreeSet;
use std::time::{Duration, UNIX_EPOCH};

use futures::channel::oneshot;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ListAlignment, ListOffset, ListState, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::swarm::{BoardMessage, SwarmCommand, SwarmSnapshot};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, ButtonKind, LazyRows, ScrollBar, TextField, follow_rows, scroll_area,
};
use hikari_shell::{
    EmptyStateView, LocaleDirectionExt as _, active_theme, colour_to_rgba, panel_padding_px,
    program_direction,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::{keyboard_button, request_command, tell_unsent};
use crate::agent_panel::markdown::{InlineSpan, parse_inlines};
use crate::agent_panel::threads::chip;
use crate::agent_panel::{TimelineAction, TimelineActionCb};
use crate::direction::flow_row;
use crate::widgets::hairline;
use crate::{tr_cx, tr_fmt_cx};

const BOARD_OVERSCAN_PX: f32 = 200.0;
const BOARD_ROW_HEIGHT_PX: f32 = 58.0;

pub struct SwarmBoardView {
    controller: AgentController,
    snapshot: Option<SwarmSnapshot>,
    worker_filter: Option<String>,
    channel_filter: Option<String>,
    steer_target: Option<String>,
    shown_messages: Vec<BoardMessage>,
    list: ListState,
    pub(in crate::agent_panel) composer: Entity<InputState>,
    last_placeholder: SharedString,
    timeline_action: Option<TimelineActionCb>,
    render_count: Cell<usize>,
    _composer_sub: Subscription,
}

impl SwarmBoardView {
    pub(crate) fn new(
        controller: AgentController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| InputState::new(window, cx));
        let _composer_sub = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send_message(window, cx);
                }
            },
        );
        let list = ListState::new(0, ListAlignment::Top, px(BOARD_OVERSCAN_PX));
        let snapshot = controller.active_swarm_snapshot();
        let mut view = Self {
            controller,
            snapshot,
            worker_filter: None,
            channel_filter: None,
            steer_target: None,
            shown_messages: Vec::new(),
            list,
            composer,
            last_placeholder: SharedString::default(),
            timeline_action: None,
            render_count: Cell::new(0),
            _composer_sub,
        };
        view.refresh_placeholder(window, cx);
        view.rebuild_rows();
        view
    }

    pub fn sync_from_controller(&mut self, cx: &mut Context<Self>) {
        let next = self.controller.active_swarm_snapshot();
        if next != self.snapshot {
            let swarm_id = |snapshot: &Option<SwarmSnapshot>| {
                snapshot.as_ref().map(|snapshot| snapshot.swarm_id.clone())
            };
            if swarm_id(&next) != swarm_id(&self.snapshot) {
                self.worker_filter = None;
                self.channel_filter = None;
                self.steer_target = None;
            }
            self.snapshot = next;
            self.rebuild_rows();
            cx.notify();
        }
    }

    pub fn set_timeline_action(&mut self, cb: TimelineActionCb) {
        self.timeline_action = Some(cb);
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub fn worker_filter(&self) -> Option<&str> {
        self.worker_filter.as_deref()
    }

    pub fn channel_filter(&self) -> Option<&str> {
        self.channel_filter.as_deref()
    }

    pub fn steer_target(&self) -> Option<&str> {
        self.steer_target.as_deref()
    }

    pub fn visible_messages(&self) -> &[BoardMessage] {
        &self.shown_messages
    }

    pub fn list_item_count(&self) -> usize {
        self.list.item_count()
    }

    pub fn set_worker_filter(&mut self, worker: Option<String>, cx: &mut Context<Self>) {
        if self.worker_filter != worker {
            self.worker_filter = worker;
            self.rebuild_rows();
            cx.notify();
        }
    }

    pub fn set_channel_filter(&mut self, channel: Option<String>, cx: &mut Context<Self>) {
        if self.channel_filter != channel {
            self.channel_filter = channel;
            self.rebuild_rows();
            cx.notify();
        }
    }

    pub fn set_steer_target(
        &mut self,
        target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.steer_target = target;
        self.refresh_placeholder(window, cx);
        self.composer
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub fn send_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.composer.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            return;
        }
        let target = self.steer_target.clone();
        let Some(accepted) = self.post_steer(target.as_deref(), &raw, cx) else {
            return;
        };
        self.composer.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if !accepted.await.unwrap_or(false) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.put_back_unsent(&raw, window, cx);
                });
            }
        })
        .detach();
    }

    fn put_back_unsent(&mut self, unsent: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            let typed_since = input.value().trim().to_owned();
            let restored = if typed_since.is_empty() {
                unsent.to_owned()
            } else {
                format!("{unsent} {typed_since}")
            };
            input.set_value(restored, window, cx);
        });
        tell_unsent(cx);
    }

    pub fn post_steer(
        &mut self,
        target: Option<&str>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<oneshot::Receiver<bool>> {
        let snapshot = self.snapshot.as_ref()?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (to, body) = match target {
            Some(worker) if !worker.is_empty() && worker != "all" => {
                let mention = format!("@{worker}");
                let body = if trimmed.contains(&mention) {
                    trimmed.to_owned()
                } else {
                    format!("{mention} {trimmed}")
                };
                (Some(vec![worker.to_owned()]), body)
            }
            _ => (None, trimmed.to_owned()),
        };
        let accepted = request_command(
            &self.controller,
            &snapshot.swarm_id,
            SwarmCommand::PostMessage {
                from: Some("user".to_owned()),
                channel: self.channel_filter.clone(),
                to,
                body,
            },
        );
        cx.notify();
        Some(accepted)
    }

    pub(crate) fn refresh_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = match &self.steer_target {
            Some(target) => {
                let mut args = FluentArgs::new();
                args.set("target", target.as_str());
                tr_fmt_cx(cx, "agent-swarm-board-placeholder", &args)
            }
            None => tr_cx(cx, "agent-swarm-board-placeholder-all"),
        };
        if placeholder == self.last_placeholder {
            return;
        }
        self.last_placeholder = placeholder.clone();
        self.composer.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
        });
    }

    fn rebuild_rows(&mut self) {
        let max_y = self.list.max_offset_for_scrollbar().y;
        let cur_y = -self.list.scroll_px_offset_for_scrollbar().y;
        let was_at_bottom = max_y <= px(0.0) || cur_y + px(8.0) >= max_y;

        let filtered: Vec<BoardMessage> = self
            .snapshot
            .as_ref()
            .map(|snap| {
                snap.board
                    .iter()
                    .filter(|msg| {
                        let worker_ok = match &self.worker_filter {
                            None => true,
                            Some(w) => msg.from == *w || msg.mentions.iter().any(|m| m == w),
                        };
                        let channel_ok = match &self.channel_filter {
                            None => true,
                            Some(ch) => msg.channel == *ch,
                        };
                        worker_ok && channel_ok
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let prev_len = self.shown_messages.len();
        follow_rows(
            &self.list,
            &mut self.shown_messages,
            &filtered,
            px(BOARD_ROW_HEIGHT_PX),
        );
        let new_len = self.shown_messages.len();
        if new_len > prev_len && new_len > 0 && was_at_bottom {
            self.list.scroll_to(ListOffset {
                item_ix: new_len,
                offset_in_item: px(0.0),
            });
        }
    }

    fn render_board_row(
        &mut self,
        row_ix: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(msg) = self.shown_messages.get(row_ix).cloned() else {
            return div().into_any_element();
        };
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let mut seq_args = FluentArgs::new();
        seq_args.set("seq", msg.seq as i64);
        let seq_text = tr_fmt_cx(cx, "agent-swarm-board-seq", &seq_args);
        let time_text = short_time_ms(msg.timestamp_ms);

        let from_tint = match msg.from.as_str() {
            "user" => roles.accent(),
            "coordinator" => roles.warning(),
            _ => roles.text(),
        };

        let header =
            flow_row(cx)
                .w_full()
                .items_center()
                .flex_wrap()
                .gap(px(5.0))
                .child(
                    div()
                        .font_family(UiFont::mono_family(cx))
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .child(seq_text),
                )
                .when(!time_text.is_empty(), |row| {
                    row.child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .child(SharedString::from(time_text)),
                    )
                })
                .child(
                    div()
                        .font_family(UiFont::mono_family(cx))
                        .type_role(TypeRole::SMALL, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colour_to_rgba(from_tint))
                        .child(SharedString::from(msg.from.clone())),
                )
                .when(!msg.channel.is_empty(), |row| {
                    row.child(chip(SharedString::from(msg.channel.clone()), roles.muted()))
                })
                .children(msg.mentions.iter().map(|mention| {
                    chip(SharedString::from(format!("@{mention}")), roles.accent())
                }));

        let body_el = self.render_message_body(row_ix, &msg.body, cx);

        div()
            .id(("swarmBoardRow", row_ix))
            .role(accesskit::Role::ListItem)
            .w_full()
            .px(panel_padding_px())
            .py(px(6.0))
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(header)
            .child(body_el)
            .into_any_element()
    }

    fn render_message_body(&self, row_ix: usize, body: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let spans = parse_inlines(body);
        let has_pills = spans.iter().any(|s| {
            matches!(
                s,
                InlineSpan::TimestampPill { .. } | InlineSpan::LinePill { .. }
            )
        });
        if !has_pills {
            return div()
                .w_full()
                .type_role(TypeRole::SMALL, cx)
                .child(SharedString::from(body.to_owned()))
                .into_any_element();
        }
        let mut row = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(4.0));
        let mut text_buf = String::new();
        let flush_text = |buf: &mut String, row: gpui::Div| {
            if buf.is_empty() {
                return row;
            }
            let chunk = std::mem::take(buf);
            row.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .child(SharedString::from(chunk)),
            )
        };
        for (span_ix, span) in spans.into_iter().enumerate() {
            match span {
                InlineSpan::TimestampPill { label, ms } => {
                    row = flush_text(&mut text_buf, row);
                    let cb = self.timeline_action.clone();
                    let mut args = FluentArgs::new();
                    args.set("arg1", label.clone());
                    let spoken = tr_fmt_cx(cx, "agent-seek-timestamp", &args);
                    let pill = div().id(("swarmBoardTs", row_ix * 32 + span_ix));
                    row = row.child(
                        keyboard_button(pill, spoken, cx)
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .bg(colour_to_rgba(theme.tint_fill(roles.accent(), 0.14)))
                            .border_1()
                            .border_color(colour_to_rgba(roles.accent()))
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .cursor_pointer()
                            .on_click(move |_: &ClickEvent, _, cx| {
                                if let Some(cb) = &cb {
                                    cb(TimelineAction::SeekVideoMs(ms), cx);
                                }
                            })
                            .child(SharedString::from(label)),
                    );
                }
                InlineSpan::LinePill { label, line_number } => {
                    row = flush_text(&mut text_buf, row);
                    let cb = self.timeline_action.clone();
                    let mut args = FluentArgs::new();
                    args.set("arg1", line_number.to_string());
                    let spoken = tr_fmt_cx(cx, "agent-select-line", &args);
                    let pill = div().id(("swarmBoardLine", row_ix * 32 + span_ix));
                    row = row.child(
                        keyboard_button(pill, spoken, cx)
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .bg(colour_to_rgba(theme.tint_fill(roles.accent(), 0.14)))
                            .border_1()
                            .border_color(colour_to_rgba(roles.accent()))
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .cursor_pointer()
                            .on_click(move |_: &ClickEvent, _, cx| {
                                if let Some(cb) = &cb {
                                    cb(TimelineAction::SelectGridLine { line_number }, cx);
                                }
                            })
                            .child(SharedString::from(label)),
                    );
                }
                InlineSpan::Text(t)
                | InlineSpan::Bold(t)
                | InlineSpan::Italic(t)
                | InlineSpan::Strike(t)
                | InlineSpan::Code(t)
                | InlineSpan::Link { label: t, .. } => text_buf.push_str(&t),
            }
        }
        row = flush_text(&mut text_buf, row);
        row.into_any_element()
    }
}

fn short_time_ms(ms: i64) -> String {
    let Ok(ms) = u64::try_from(ms) else {
        return String::new();
    };
    let Ok(ts) = Timestamp::try_from(UNIX_EPOCH + Duration::from_millis(ms)) else {
        return String::new();
    };
    let zoned = ts.to_zoned_datetime(TimeZone::system());
    format!("{:02}:{:02}", zoned.hour(), zoned.minute())
}

impl Render for SwarmBoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        self.refresh_placeholder(window, cx);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let Some(snapshot) = self.snapshot.clone() else {
            return EmptyStateView::new(tr_cx(cx, "agent-swarm-empty"))
                .with_icon("ai-assistant")
                .into_any_element();
        };

        let mut worker_names: Vec<String> = vec!["coordinator".to_owned()];
        for w in &snapshot.workers {
            if !worker_names.contains(&w.name) {
                worker_names.push(w.name.clone());
            }
        }

        let channels: Vec<String> = snapshot
            .board
            .iter()
            .filter(|m| !m.channel.is_empty())
            .map(|m| m.channel.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let filter_bar = {
            let mut row = flow_row(cx)
                .id("swarmBoardWorkerFilters")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .px(panel_padding_px())
                .py(px(6.0));

            let all_active = self.worker_filter.is_none();
            let all_label = tr_cx(cx, "agent-swarm-board-filter-all");
            row = row.child(
                keyboard_button(div().id("swarmBoardFilterAll"), all_label.clone(), cx)
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(if all_active {
                        theme.tint_fill(roles.accent(), 0.16)
                    } else {
                        roles.raised()
                    }))
                    .border_1()
                    .border_color(colour_to_rgba(if all_active {
                        roles.accent()
                    } else {
                        roles.line()
                    }))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_worker_filter(None, cx);
                    }))
                    .child(all_label),
            );

            for (ix, name) in worker_names.iter().enumerate() {
                let active = self.worker_filter.as_deref() == Some(name.as_str());
                let target = name.clone();
                row = row.child(
                    keyboard_button(
                        div().id(("swarmBoardFilterWorker", ix)),
                        name.clone().into(),
                        cx,
                    )
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(if active {
                        theme.tint_fill(roles.accent(), 0.16)
                    } else {
                        roles.raised()
                    }))
                    .border_1()
                    .border_color(colour_to_rgba(if active {
                        roles.accent()
                    } else {
                        roles.line()
                    }))
                    .font_family(UiFont::mono_family(cx))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_worker_filter(Some(target.clone()), cx);
                    }))
                    .child(SharedString::from(name.clone())),
                );
            }
            row
        };

        let channel_bar = (channels.len() > 1).then(|| {
            let mut row = flow_row(cx)
                .id("swarmBoardChannelFilters")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .px(panel_padding_px())
                .pb(px(6.0));
            let all_active = self.channel_filter.is_none();
            let all_label = tr_cx(cx, "agent-swarm-board-channel-all");
            row = row.child(
                keyboard_button(div().id("swarmBoardChannelAll"), all_label.clone(), cx)
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(if all_active {
                        theme.tint_fill(roles.accent(), 0.14)
                    } else {
                        roles.raised()
                    }))
                    .border_1()
                    .border_color(colour_to_rgba(if all_active {
                        roles.accent()
                    } else {
                        roles.line()
                    }))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_channel_filter(None, cx);
                    }))
                    .child(all_label),
            );
            for (ix, ch) in channels.iter().enumerate() {
                let active = self.channel_filter.as_deref() == Some(ch.as_str());
                let ch_target = ch.clone();
                row = row.child(
                    keyboard_button(div().id(("swarmBoardChannel", ix)), ch.clone().into(), cx)
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(if active {
                            theme.tint_fill(roles.accent(), 0.14)
                        } else {
                            roles.raised()
                        }))
                        .border_1()
                        .border_color(colour_to_rgba(if active {
                            roles.accent()
                        } else {
                            roles.line()
                        }))
                        .font_family(UiFont::mono_family(cx))
                        .type_role(TypeRole::SMALL, cx)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_channel_filter(Some(ch_target.clone()), cx);
                        }))
                        .child(SharedString::from(ch.clone())),
                );
            }
            row
        });

        let feed: AnyElement = if self.shown_messages.is_empty() {
            let empty_key = if snapshot.board.is_empty() {
                "agent-swarm-board-empty"
            } else {
                "agent-swarm-board-empty-filtered"
            };
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p(panel_padding_px())
                .type_role(TypeRole::SMALL, cx)
                .text_color(colour_to_rgba(roles.muted()))
                .child(tr_cx(cx, empty_key))
                .into_any_element()
        } else {
            let lazy = div()
                .id("swarmBoardList")
                .role(accesskit::Role::List)
                .aria_label(tr_cx(cx, "agent-swarm-board-region"))
                .size_full()
                .child(LazyRows::new(
                    &self.list,
                    px(BOARD_ROW_HEIGHT_PX),
                    cx.processor(Self::render_board_row),
                ));
            scroll_area(
                div().flex_1().min_h_0().w_full(),
                lazy,
                ScrollBar::vertical("swarmBoardScrollBar", &self.list),
            )
            .into_any_element()
        };

        let target_bar = {
            let mut row = flow_row(cx)
                .id("swarmBoardTargets")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(4.0));
            let all_selected = self.steer_target.is_none();
            let all_label = tr_cx(cx, "agent-swarm-board-target-all");
            row = row.child(
                keyboard_button(div().id("swarmBoardTargetAll"), all_label.clone(), cx)
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(if all_selected {
                        theme.tint_fill(roles.accent(), 0.16)
                    } else {
                        roles.raised()
                    }))
                    .border_1()
                    .border_color(colour_to_rgba(if all_selected {
                        roles.accent()
                    } else {
                        roles.line()
                    }))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.set_steer_target(None, window, cx);
                    }))
                    .child(all_label),
            );
            for (ix, name) in worker_names.iter().enumerate() {
                let active = self.steer_target.as_deref() == Some(name.as_str());
                let target = name.clone();
                let mention = SharedString::from(format!("@{name}"));
                row = row.child(
                    keyboard_button(div().id(("swarmBoardTarget", ix)), mention.clone(), cx)
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(if active {
                            theme.tint_fill(roles.accent(), 0.16)
                        } else {
                            roles.raised()
                        }))
                        .border_1()
                        .border_color(colour_to_rgba(if active {
                            roles.accent()
                        } else {
                            roles.line()
                        }))
                        .font_family(UiFont::mono_family(cx))
                        .type_role(TypeRole::SMALL, cx)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.set_steer_target(Some(target.clone()), window, cx);
                        }))
                        .child(mention),
                );
            }
            row
        };

        let composer_box = div()
            .id("swarmBoardComposer")
            .flex_none()
            .w_full()
            .p(panel_padding_px())
            .bg(colour_to_rgba(roles.panel()))
            .border_t_1()
            .border_color(colour_to_rgba(roles.line()))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(target_bar)
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div().flex_1().min_w(px(100.0)).child(
                            TextField::new("swarmBoardInput", &self.composer)
                                .height(26.0)
                                .aria_label(tr_cx(cx, "agent-swarm-board-region")),
                        ),
                    )
                    .child(
                        Button::new("swarmBoardSend", tr_cx(cx, "agent-swarm-board-send"))
                            .kind(ButtonKind::Highlighted)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.send_message(window, cx);
                            })),
                    ),
            );

        div()
            .id("swarmBoard")
            .role(accesskit::Role::Region)
            .aria_label(tr_cx(cx, "agent-swarm-board-region"))
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .text_align_for(program_direction(cx))
            .child(filter_bar)
            .children(channel_bar)
            .child(hairline(cx))
            .child(feed)
            .child(composer_box)
            .into_any_element()
    }
}
