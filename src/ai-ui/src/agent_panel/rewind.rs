use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    accesskit, div, prelude::FluentBuilder as _, px,
};
use hikari_ai::agent_threads::{RewindError, RewindTurnInfo};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind, CheckBox, ToolButton, theme_icon};
use hikari_shell::{active_theme, colour_to_rgba, panel_padding_px};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use super::AgentPanelView;
use crate::direction::flow_row;
use crate::review::{AiReviewHub, ReviewCheckpoint};
use crate::{tr_cx, tr_fmt_cx};

pub const DOUBLE_ESCAPE_WINDOW_MS: u64 = 500;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RewindScope {
    #[default]
    SubtitlesAndChat,
    SubtitlesOnly,
    ForkThreadHere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreCheckpointRequest {
    pub turn: u64,
    pub include_my_edits: bool,
    pub include_changed_files: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreCheckpointOutcome {
    Restored,
    NoCheckpoint,
}

pub type RestoreCheckpointCb =
    Arc<dyn Fn(RestoreCheckpointRequest, &mut App) -> RestoreCheckpointOutcome + Send + Sync>;

/// Deterministic double-`Esc` detector using caller-supplied timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoubleEscapeTracker {
    last_press_ms: Option<u64>,
    window_ms: u64,
}

impl Default for DoubleEscapeTracker {
    fn default() -> Self {
        Self::new(DOUBLE_ESCAPE_WINDOW_MS)
    }
}

impl DoubleEscapeTracker {
    pub fn new(window_ms: u64) -> Self {
        Self {
            last_press_ms: None,
            window_ms,
        }
    }

    pub fn record_press(&mut self, now_ms: u64) -> bool {
        if let Some(prev) = self.last_press_ms
            && now_ms.saturating_sub(prev) <= self.window_ms
        {
            self.last_press_ms = None;
            return true;
        }
        self.last_press_ms = Some(now_ms);
        false
    }

    pub fn reset(&mut self) {
        self.last_press_ms = None;
    }

    pub fn is_armed(&self) -> bool {
        self.last_press_ms.is_some()
    }
}

pub(super) fn default_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Debug, Clone)]
pub(super) struct RewindBarState {
    pub thread_id: String,
    pub turns: Vec<RewindTurnInfo>,
    pub selected_turn_pos: usize,
    pub scope: RewindScope,
    pub include_my_edits: bool,
    pub include_changed_files: bool,
    pub last_error: Option<RewindError>,
}

impl RewindBarState {
    pub fn current_turn(&self) -> Option<&RewindTurnInfo> {
        self.turns.get(self.selected_turn_pos)
    }
}

/// Restores a subtitle checkpoint atomically through [`AiReviewHub`] when installed.
pub fn restore_checkpoint_via_review_hub(
    request: RestoreCheckpointRequest,
    cx: &mut App,
) -> RestoreCheckpointOutcome {
    if request.turn == 0 {
        return RestoreCheckpointOutcome::NoCheckpoint;
    }
    let Some(hub) = AiReviewHub::global(cx) else {
        return RestoreCheckpointOutcome::NoCheckpoint;
    };
    let checkpoint = hub.read(cx).checkpoint(request.turn, cx);
    if checkpoint.is_empty() {
        return RestoreCheckpointOutcome::NoCheckpoint;
    }
    let restored = hub.update(cx, |hub, cx| {
        hub.restore(
            request.turn,
            request.include_my_edits,
            request.include_changed_files,
            cx,
        )
    });
    if restored {
        RestoreCheckpointOutcome::Restored
    } else {
        RestoreCheckpointOutcome::NoCheckpoint
    }
}

fn checkpoint_for(turn: u64, cx: &App) -> Option<ReviewCheckpoint> {
    if turn == 0 {
        return None;
    }
    AiReviewHub::global(cx).map(|hub| hub.read(cx).checkpoint(turn, cx))
}

fn scope_label_id(scope: RewindScope) -> &'static str {
    match scope {
        RewindScope::SubtitlesAndChat => "agent-rewind-scope-subtitles-and-chat",
        RewindScope::SubtitlesOnly => "agent-rewind-scope-subtitles-only",
        RewindScope::ForkThreadHere => "agent-rewind-scope-fork",
    }
}

fn scope_detail_id(scope: RewindScope) -> &'static str {
    match scope {
        RewindScope::SubtitlesAndChat => "agent-rewind-scope-subtitles-and-chat-detail",
        RewindScope::SubtitlesOnly => "agent-rewind-scope-subtitles-only-detail",
        RewindScope::ForkThreadHere => "agent-rewind-scope-fork-detail",
    }
}

fn error_label_id(error: RewindError) -> &'static str {
    match error {
        RewindError::ThreadRunning => "agent-rewind-err-running",
        RewindError::MissingCheckpoint => "agent-rewind-err-no-checkpoint",
        RewindError::ThreadNotFound | RewindError::MissingTurn => "agent-rewind-err-missing-turn",
    }
}

impl AgentPanelView {
    pub fn is_rewind_bar_open(&self) -> bool {
        self.rewind_bar.is_some()
    }

    pub fn rewind_bar_scope(&self) -> Option<RewindScope> {
        self.rewind_bar.as_ref().map(|bar| bar.scope)
    }

    pub fn set_rewind_scope(&mut self, scope: RewindScope, cx: &mut Context<Self>) {
        if let Some(bar) = &mut self.rewind_bar {
            bar.scope = scope;
            bar.last_error = None;
            cx.notify();
        }
    }

    pub fn close_rewind_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.rewind_bar.take().is_some() {
            self.double_escape.reset();
            self.focus_composer(window, cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn open_rewind_bar_for_latest(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(thread) = self.controller.thread() else {
            return false;
        };
        if thread.child.is_some() || thread.running {
            return false;
        }
        let turns = self.controller.rewindable_turns(&thread.id);
        if turns.is_empty() {
            return false;
        }
        let selected_turn_pos = turns.len() - 1;
        self.rewind_bar = Some(RewindBarState {
            thread_id: thread.id,
            turns,
            selected_turn_pos,
            scope: RewindScope::SubtitlesAndChat,
            include_my_edits: false,
            include_changed_files: false,
            last_error: None,
        });
        cx.notify();
        true
    }

    pub fn open_rewind_for_review_turn(
        &mut self,
        review_turn: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(thread) = self.controller.thread() else {
            return false;
        };
        if thread.child.is_some() || thread.running {
            return false;
        }
        let turns = self.controller.rewindable_turns(&thread.id);
        if turns.is_empty() {
            return false;
        }
        let selected_turn_pos = turns
            .iter()
            .position(|t| t.review_turn == review_turn)
            .unwrap_or(turns.len() - 1);
        self.rewind_bar = Some(RewindBarState {
            thread_id: thread.id,
            turns,
            selected_turn_pos,
            scope: RewindScope::SubtitlesAndChat,
            include_my_edits: false,
            include_changed_files: false,
            last_error: None,
        });
        cx.notify();
        true
    }

    fn invoke_restore_checkpoint(
        &self,
        request: RestoreCheckpointRequest,
        cx: &mut App,
    ) -> RestoreCheckpointOutcome {
        if let Some(cb) = &self.restore_checkpoint_cb {
            cb(request, cx)
        } else {
            restore_checkpoint_via_review_hub(request, cx)
        }
    }

    pub fn execute_rewind(
        &mut self,
        scope: RewindScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), RewindError> {
        let Some(bar) = self.rewind_bar.clone() else {
            return Err(RewindError::MissingTurn);
        };
        let Some(turn) = bar.current_turn().cloned() else {
            return Err(RewindError::MissingTurn);
        };
        if self.controller.thread().is_some_and(|t| t.running) {
            if let Some(state) = &mut self.rewind_bar {
                state.last_error = Some(RewindError::ThreadRunning);
            }
            cx.notify();
            return Err(RewindError::ThreadRunning);
        }

        let request = RestoreCheckpointRequest {
            turn: turn.review_turn,
            include_my_edits: bar.include_my_edits,
            include_changed_files: bar.include_changed_files,
        };

        match scope {
            RewindScope::SubtitlesAndChat => {
                let prompt = self
                    .controller
                    .rewind_before_turn(&bar.thread_id, turn.turn_index)
                    .inspect_err(|&err| {
                        if let Some(state) = &mut self.rewind_bar {
                            state.last_error = Some(err);
                        }
                        cx.notify();
                    })?;
                if turn.review_turn > 0 {
                    let _ = self.invoke_restore_checkpoint(request, cx);
                }
                self.rewind_bar = None;
                self.double_escape.reset();
                self.set_composer_text(prompt, window, cx);
                self.timeline.update(cx, |_, cx| cx.notify());
                self.thread_rail
                    .update(cx, |rail, cx| rail.sync_from_controller(cx));
                self.focus_composer(window, cx);
                Ok(())
            }
            RewindScope::SubtitlesOnly => {
                if turn.review_turn == 0 {
                    if let Some(state) = &mut self.rewind_bar {
                        state.last_error = Some(RewindError::MissingCheckpoint);
                    }
                    cx.notify();
                    return Err(RewindError::MissingCheckpoint);
                }
                match self.invoke_restore_checkpoint(request, cx) {
                    RestoreCheckpointOutcome::Restored => {
                        self.rewind_bar = None;
                        self.double_escape.reset();
                        self.focus_composer(window, cx);
                        cx.notify();
                        Ok(())
                    }
                    RestoreCheckpointOutcome::NoCheckpoint => {
                        if let Some(state) = &mut self.rewind_bar {
                            state.last_error = Some(RewindError::MissingCheckpoint);
                        }
                        cx.notify();
                        Err(RewindError::MissingCheckpoint)
                    }
                }
            }
            RewindScope::ForkThreadHere => {
                let Some(forked_id) = self
                    .controller
                    .fork_from_turn(&bar.thread_id, turn.turn_index)
                else {
                    if let Some(state) = &mut self.rewind_bar {
                        state.last_error = Some(RewindError::MissingTurn);
                    }
                    cx.notify();
                    return Err(RewindError::MissingTurn);
                };
                self.rewind_bar = None;
                self.double_escape.reset();
                self.show_thread(&forked_id, window, cx);
                Ok(())
            }
        }
    }

    pub(super) fn render_rewind_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bar = self.rewind_bar.as_ref()?;
        let turn = bar.current_turn()?;
        let roles = active_theme(cx).roles;
        let checkpoint = checkpoint_for(turn.review_turn, cx);
        let subtitle_missing =
            turn.review_turn == 0 || checkpoint.as_ref().is_some_and(ReviewCheckpoint::is_empty);
        let can_confirm = match bar.scope {
            RewindScope::SubtitlesOnly => {
                if self.restore_checkpoint_cb.is_some() && checkpoint.is_none() {
                    turn.review_turn > 0
                } else {
                    !subtitle_missing
                }
            }
            RewindScope::SubtitlesAndChat | RewindScope::ForkThreadHere => true,
        };

        let turn_count = bar.turns.len();
        let turn_num = bar.selected_turn_pos + 1;
        let mut turn_args = FluentArgs::new();
        turn_args.set("arg1", turn_num.to_string());
        turn_args.set("arg2", turn_count.to_string());
        let turn_badge = tr_fmt_cx(cx, "agent-rewind-turn-of", &turn_args);

        let snippet = turn.prompt.lines().next().unwrap_or("").trim().to_owned();

        let header = flow_row(cx)
            .w_full()
            .items_center()
            .gap(px(6.0))
            .child(theme_icon("checkpoint", 14.0, true, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_cx(cx, "agent-rewind-title")),
            )
            .when(turn_count > 1, |d| {
                d.child(
                    ToolButton::new(
                        "agentRewindPrev",
                        "chevron-left",
                        tr_cx(cx, "agent-rewind-prev"),
                    )
                    .disabled(bar.selected_turn_pos == 0)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(bar) = &mut this.rewind_bar
                            && bar.selected_turn_pos > 0
                        {
                            bar.selected_turn_pos -= 1;
                            bar.last_error = None;
                            cx.notify();
                        }
                    })),
                )
                .child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(turn_badge),
                )
                .child(
                    ToolButton::new(
                        "agentRewindNext",
                        "chevron-right",
                        tr_cx(cx, "agent-rewind-next"),
                    )
                    .disabled(bar.selected_turn_pos + 1 >= turn_count)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(bar) = &mut this.rewind_bar
                            && bar.selected_turn_pos + 1 < bar.turns.len()
                        {
                            bar.selected_turn_pos += 1;
                            bar.last_error = None;
                            cx.notify();
                        }
                    })),
                )
            })
            .child(
                ToolButton::new("agentRewindClose", "tab-close", tr_cx(cx, "agent-cancel"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_rewind_bar(window, cx);
                    })),
            );

        let scope_buttons = flow_row(cx).w_full().flex_wrap().gap(px(4.0)).children(
            [
                RewindScope::SubtitlesAndChat,
                RewindScope::SubtitlesOnly,
                RewindScope::ForkThreadHere,
            ]
            .into_iter()
            .enumerate()
            .map(|(ix, scope)| {
                Button::new(("agentRewindScope", ix), tr_cx(cx, scope_label_id(scope)))
                    .kind(if bar.scope == scope {
                        ButtonKind::Highlighted
                    } else {
                        ButtonKind::Normal
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_rewind_scope(scope, cx);
                    }))
            }),
        );

        let selected_scope = bar.scope;
        let mut box_view = div()
            .id("agentRewindBar")
            .role(accesskit::Role::Group)
            .aria_label(tr_cx(cx, "agent-rewind-title"))
            .flex_none()
            .mx(panel_padding_px())
            .mb(px(6.0))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.accent()))
            .child(header)
            .when(!snippet.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(snippet)),
                )
            })
            .child(scope_buttons)
            .child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, scope_detail_id(selected_scope))),
            );

        if let Some(cp) = &checkpoint {
            let edited = cp.edited_since();
            if edited > 0 && selected_scope != RewindScope::ForkThreadHere {
                let mut args = FluentArgs::new();
                args.set("count", edited as i64);
                box_view = box_view.child(
                    CheckBox::new(
                        "agentRewindIncludeEdits",
                        tr_fmt_cx(cx, "review-also-undo-my-edits-to", &args),
                    )
                    .checked(bar.include_my_edits)
                    .on_toggle(cx.processor(|this, checked: bool, _, cx| {
                        if let Some(bar) = &mut this.rewind_bar {
                            bar.include_my_edits = checked;
                            cx.notify();
                        }
                    })),
                );
            }
            if cp.files_changed_since > 0 && selected_scope != RewindScope::ForkThreadHere {
                let mut args = FluentArgs::new();
                args.set("count", cp.files_changed_since as i64);
                box_view = box_view.child(
                    CheckBox::new(
                        "agentRewindIncludeFiles",
                        tr_fmt_cx(cx, "review-also-put-back-file-s", &args),
                    )
                    .checked(bar.include_changed_files)
                    .on_toggle(cx.processor(|this, checked: bool, _, cx| {
                        if let Some(bar) = &mut this.rewind_bar {
                            bar.include_changed_files = checked;
                            cx.notify();
                        }
                    })),
                );
            }
        }

        if selected_scope == RewindScope::SubtitlesOnly && !can_confirm {
            box_view = box_view.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.warning()))
                    .child(tr_cx(cx, "agent-rewind-err-no-checkpoint")),
            );
        }

        if let Some(err) = bar.last_error {
            box_view = box_view.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.danger()))
                    .child(tr_cx(cx, error_label_id(err))),
            );
        }

        box_view = box_view.child(
            flow_row(cx)
                .w_full()
                .justify_end()
                .gap(px(6.0))
                .child(
                    Button::new("agentRewindCancel", tr_cx(cx, "agent-cancel")).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_rewind_bar(window, cx);
                        }),
                    ),
                )
                .child(
                    Button::new("agentRewindApply", tr_cx(cx, "agent-rewind-confirm"))
                        .primary()
                        .disabled(!can_confirm)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let _ = this.execute_rewind(selected_scope, window, cx);
                        })),
                ),
        );

        Some(box_view.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_escape_tracker_triggers_only_within_window_and_resets_after_fire_or_reset() {
        let mut tracker = DoubleEscapeTracker::new(500);
        assert!(!tracker.record_press(1000));
        assert!(tracker.is_armed());
        assert!(!tracker.record_press(1501));
        assert!(tracker.is_armed());
        assert!(tracker.record_press(2001));
        assert!(!tracker.is_armed());

        assert!(!tracker.record_press(3000));
        tracker.reset();
        assert!(!tracker.is_armed());
        assert!(!tracker.record_press(3100));
        assert!(tracker.record_press(3400));
    }
}
