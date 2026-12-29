use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, accesskit, canvas, div,
    prelude::FluentBuilder as _, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::swarm::{
    HonyaBibleEntry, HonyaCharacterEntry, SwarmCommand, SwarmRunState, SwarmSnapshot,
    SwarmTaskStatus, WorkerSnapshot, WorkerState,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, ButtonKind, ProgressBar, ScrollBar, ToolButton, scroll_area, theme_icon,
};
use hikari_shell::{
    EmptyStateView, LocaleDirectionExt as _, active_theme, colour_to_rgba, panel_padding_px,
    program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};

use super::bible_drawer::{BibleFilter, HonyaBibleDrawerState, HonyaLockCb};
use super::qa_timeline::{QaFilter, SwarmQaTimelineState};
use super::{
    OutcomeWorkGroup, format_scope_badge, group_workers_by_outcome, keyboard_button,
    swarm_run_state_label_id, tell_unsent, worker_state_label_id,
};
use crate::agent_panel::action_dock::collect_pending_actions;
use crate::agent_panel::threads::chip;
use crate::agent_panel::timeline::{money_text, token_text};
use crate::agent_panel::{AgentPanelView, PanelLayoutTier, TimelineActionCb};
use crate::direction::flow_row;
use crate::widgets::hairline;
use crate::{tr_cx, tr_fmt_cx};

const STUDIO_BIBLE_WIDTH_PX: f32 = 272.0;

pub struct SwarmOverviewView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    layout_tier: PanelLayoutTier,
    snapshot: Option<SwarmSnapshot>,
    collapsed_stages: BTreeSet<String>,
    bible: HonyaBibleDrawerState,
    qa: SwarmQaTimelineState,
    timeline_action: Option<TimelineActionCb>,
    worker_model_anchors: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    scroll: ScrollHandle,
    bible_scroll: ScrollHandle,
    render_count: Cell<usize>,
}

impl SwarmOverviewView {
    pub(crate) fn new(
        panel: WeakEntity<AgentPanelView>,
        controller: AgentController,
        layout_tier: PanelLayoutTier,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let snapshot = controller.active_swarm_snapshot();
        let mut bible = HonyaBibleDrawerState::new(layout_tier == PanelLayoutTier::Studio);
        bible.refresh_project_bible(&controller);
        let qa = SwarmQaTimelineState::new(window, cx);
        Self {
            panel,
            controller,
            layout_tier,
            snapshot,
            collapsed_stages: BTreeSet::new(),
            bible,
            qa,
            timeline_action: None,
            worker_model_anchors: Rc::new(RefCell::new(HashMap::new())),
            scroll: ScrollHandle::new(),
            bible_scroll: ScrollHandle::new(),
            render_count: Cell::new(0),
        }
    }

    pub fn sync_from_controller(&mut self, cx: &mut Context<Self>) {
        let next = self.controller.active_swarm_snapshot();
        let snap_changed = next != self.snapshot;
        let honya_changed = next.as_ref().map(|s| (&s.honya_bible, &s.honya_characters))
            != self
                .snapshot
                .as_ref()
                .map(|s| (&s.honya_bible, &s.honya_characters));
        if snap_changed {
            if next.as_ref().map(|s| &s.swarm_id) != self.snapshot.as_ref().map(|s| &s.swarm_id) {
                self.qa.cancel_fix();
            }
            self.snapshot = next;
            if honya_changed {
                self.bible.refresh_project_bible(&self.controller);
            }
            cx.notify();
        }
    }

    pub fn refresh_project_bible(&mut self, cx: &mut Context<Self>) {
        self.bible.refresh_project_bible(&self.controller);
        cx.notify();
    }

    pub fn note_pending_approvals_changed(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.is_some() {
            cx.notify();
        }
    }

    pub fn cached_bible_entries(&self) -> (Vec<HonyaBibleEntry>, Vec<HonyaCharacterEntry>) {
        self.snapshot
            .as_ref()
            .map(|snap| self.bible.merged_entries_cached(snap))
            .unwrap_or_default()
    }

    pub fn set_layout_tier(&mut self, tier: PanelLayoutTier, cx: &mut Context<Self>) {
        if self.layout_tier != tier {
            self.layout_tier = tier;
            if self
                .bible
                .sync_default_open_for_studio(tier == PanelLayoutTier::Studio)
                && self.bible.is_open()
            {
                self.bible.refresh_project_bible(&self.controller);
            }
            cx.notify();
        }
    }

    pub fn set_timeline_action(&mut self, cb: TimelineActionCb) {
        self.timeline_action = Some(cb);
    }

    pub fn set_honya_lock_callback(&mut self, cb: HonyaLockCb) {
        self.bible.set_lock_callback(cb);
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub fn outcome_groups(&self) -> Vec<OutcomeWorkGroup> {
        self.snapshot
            .as_ref()
            .map(group_workers_by_outcome)
            .unwrap_or_default()
    }

    pub fn is_bible_open(&self) -> bool {
        self.bible.is_open()
    }

    pub fn toggle_bible_drawer(&mut self, cx: &mut Context<Self>) {
        self.bible.toggle();
        if self.bible.is_open() {
            self.bible.refresh_project_bible(&self.controller);
        }
        cx.notify();
    }

    pub fn set_bible_filter(&mut self, filter: BibleFilter, cx: &mut Context<Self>) {
        if self.bible.filter() != filter {
            self.bible.set_filter(filter);
            cx.notify();
        }
    }

    pub fn set_qa_filter(&mut self, filter: QaFilter, cx: &mut Context<Self>) {
        if self.qa.filter() != filter {
            self.qa.set_filter(filter);
            cx.notify();
        }
    }

    pub fn toggle_stage(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.collapsed_stages.remove(&key) {
            self.collapsed_stages.insert(key);
        }
        cx.notify();
    }

    pub fn pause_or_resume_worker(&mut self, worker_name: &str, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(worker) = snapshot.workers.iter().find(|w| w.name == worker_name) else {
            return;
        };
        let command = match worker.state {
            WorkerState::Working | WorkerState::Waiting => SwarmCommand::PauseWorker {
                worker: worker.name.clone(),
                reason: None,
            },
            WorkerState::Paused | WorkerState::Stopped => SwarmCommand::ResumeWorker {
                worker: worker.name.clone(),
            },
            WorkerState::Killed => return,
        };
        let _ = self
            .controller
            .send_swarm_command(&snapshot.swarm_id, command);
        cx.notify();
    }

    pub fn kill_worker(&mut self, worker_name: &str, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let _ = self.controller.send_swarm_command(
            &snapshot.swarm_id,
            SwarmCommand::KillWorker {
                worker: worker_name.to_owned(),
                reason: None,
            },
        );
        cx.notify();
    }

    pub fn toggle_pause_all(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let cmd = if snapshot.state == SwarmRunState::Paused {
            SwarmCommand::ResumeAll
        } else {
            SwarmCommand::PauseAll
        };
        let _ = self.controller.send_swarm_command(&snapshot.swarm_id, cmd);
        cx.notify();
    }

    pub fn emergency_stop_all(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let _ = self.controller.send_swarm_command(
            &snapshot.swarm_id,
            SwarmCommand::StopAll {
                reason: Some("Emergency stop".to_owned()),
            },
        );
        cx.notify();
    }

    pub fn lock_honya_term(&mut self, entry: &HonyaBibleEntry, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        self.bible
            .lock_term(&self.controller, &snapshot.swarm_id, entry, cx);
        cx.notify();
    }

    pub fn jump_qa_entry(&mut self, seq: u64, artifact_index: usize, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(entry) = snapshot
            .qa_timeline
            .iter()
            .find(|e| e.seq == seq && e.artifact_index == artifact_index)
        else {
            return;
        };
        SwarmQaTimelineState::dispatch_jump(entry, self.timeline_action.as_ref(), cx);
    }

    pub fn approve_qa_entry(&mut self, seq: u64, artifact_index: usize, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        SwarmQaTimelineState::dispatch_approve(
            &self.controller,
            &snapshot.swarm_id,
            seq,
            artifact_index,
        );
        cx.notify();
    }

    pub fn request_fix_qa_entry(
        &mut self,
        seq: u64,
        artifact_index: usize,
        note: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        SwarmQaTimelineState::dispatch_request_fix(
            &self.controller,
            &snapshot.swarm_id,
            seq,
            artifact_index,
            note,
        );
        cx.notify();
    }

    pub fn begin_qa_fix(
        &mut self,
        seq: u64,
        artifact_index: usize,
        worker: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.qa.begin_fix(seq, artifact_index, worker, window, cx);
        cx.notify();
    }

    pub fn submit_active_qa_fix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(swarm_id) = self.snapshot.as_ref().map(|s| s.swarm_id.clone()) else {
            return;
        };
        let Some(sent) = self.qa.submit_fix(&self.controller, &swarm_id, window, cx) else {
            return;
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if !sent.accepted.await.unwrap_or(false) {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.snapshot.as_ref().map(|s| &s.swarm_id) == Some(&swarm_id) {
                        this.qa.put_back_unsent(sent.target, sent.note, window, cx);
                    }
                    tell_unsent(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn cancel_qa_fix(&mut self, cx: &mut Context<Self>) {
        if self.qa.cancel_fix() {
            cx.notify();
        }
    }

    fn render_goal_banner(&self, snapshot: &SwarmSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let muted = colour_to_rgba(roles.muted());

        let (total_tasks, done_tasks) = snapshot
            .plan
            .as_ref()
            .map(|p| {
                let done = p
                    .tasks
                    .iter()
                    .filter(|t| t.status == SwarmTaskStatus::Done)
                    .count();
                (p.tasks.len(), done)
            })
            .unwrap_or((0, 0));
        let active_workers = snapshot
            .workers
            .iter()
            .filter(|w| w.state == WorkerState::Working)
            .count();
        let total_workers = snapshot.workers.len();

        let progress_fraction = if total_tasks > 0 {
            done_tasks as f32 / total_tasks as f32
        } else if total_workers > 0 {
            let settled = snapshot
                .workers
                .iter()
                .filter(|w| !matches!(w.state, WorkerState::Working))
                .count();
            settled as f32 / total_workers as f32
        } else {
            0.0
        };

        let title = if !snapshot.title.is_empty() {
            SharedString::from(snapshot.title.clone())
        } else if let Some(goal_title) = snapshot
            .plan
            .as_ref()
            .map(|p| p.goal.title.as_str())
            .filter(|s| !s.is_empty())
        {
            SharedString::from(goal_title.to_owned())
        } else {
            tr_cx(cx, "agent-swarm-goal-untitled")
        };

        let goal_line = snapshot
            .plan
            .as_ref()
            .map(|p| p.goal.line.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| SharedString::from(s.to_owned()));

        let state_tint = match snapshot.state {
            SwarmRunState::Running => roles.accent(),
            SwarmRunState::Paused => roles.warning(),
            SwarmRunState::Done => roles.accent(),
            SwarmRunState::Stopped | SwarmRunState::Failed => roles.danger(),
        };

        let mut progress_args = FluentArgs::new();
        progress_args.set("done", done_tasks as i64);
        progress_args.set("total", total_tasks as i64);
        let progress_text = tr_fmt_cx(cx, "agent-swarm-progress", &progress_args);

        let mut workers_args = FluentArgs::new();
        workers_args.set("active", active_workers as i64);
        workers_args.set("total", total_workers as i64);
        let workers_text = tr_fmt_cx(cx, "agent-swarm-workers-active", &workers_args);

        let budget = &snapshot.budget;
        let token_text_val = if let Some(max) = budget.max_tokens {
            let mut args = FluentArgs::new();
            args.set("used", token_text(budget.total_tokens as i64));
            args.set("max", token_text(max as i64));
            tr_fmt_cx(cx, "agent-swarm-budget-tokens", &args)
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", token_text(budget.total_tokens as i64));
            tr_fmt_cx(cx, "agent-tokens", &args)
        };
        let cost_text_val = if let Some(max) = budget.max_cost_usd {
            let mut args = FluentArgs::new();
            args.set("spent", money_text(budget.spent_usd));
            args.set("max", money_text(max));
            tr_fmt_cx(cx, "agent-swarm-budget-cost", &args)
        } else {
            SharedString::from(money_text(budget.spent_usd))
        };

        let is_paused = snapshot.state == SwarmRunState::Paused;
        let is_terminal = matches!(
            snapshot.state,
            SwarmRunState::Stopped | SwarmRunState::Done | SwarmRunState::Failed
        );

        let banner_bg = if budget.exceeded {
            theme.tint_fill(roles.danger(), 0.12)
        } else {
            roles.raised()
        };

        div()
            .id("swarmGoalBanner")
            .w_full()
            .p(panel_padding_px())
            .bg(colour_to_rgba(banner_bg))
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .overflow_hidden()
                            .type_role(TypeRole::BODY, cx)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(chip(
                        tr_cx(cx, swarm_run_state_label_id(snapshot.state)),
                        state_tint,
                    ))
                    .when(budget.exceeded, |row| {
                        row.child(chip(
                            tr_cx(cx, "agent-swarm-budget-exceeded"),
                            roles.danger(),
                        ))
                    }),
            )
            .when_some(goal_line, |col, line| {
                col.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .child(line),
                )
            })
            .child(ProgressBar::new(
                "swarmGoalProgress",
                Some(progress_fraction),
            ))
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.0))
                    .type_role(TypeRole::SMALL, cx)
                    .font_features(crate::widgets::tnum())
                    .text_color(muted)
                    .when(total_tasks > 0, |row| row.child(progress_text))
                    .child(workers_text)
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .child(token_text_val),
                    )
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .text_color(colour_to_rgba(if budget.exceeded {
                                roles.danger()
                            } else {
                                roles.muted()
                            }))
                            .child(cost_text_val),
                    ),
            )
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        Button::new(
                            "swarmPauseResumeAll",
                            tr_cx(
                                cx,
                                if is_paused {
                                    "agent-swarm-resume-all"
                                } else {
                                    "agent-swarm-pause-all"
                                },
                            ),
                        )
                        .disabled(is_terminal)
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.toggle_pause_all(cx);
                            },
                        )),
                    )
                    .child(
                        Button::new(
                            "swarmEmergencyStopAll",
                            tr_cx(cx, "agent-swarm-emergency-stop"),
                        )
                        .danger()
                        .disabled(is_terminal)
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.emergency_stop_all(cx);
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("swarmBibleToggle", tr_cx(cx, "agent-swarm-bible-title"))
                            .kind(if self.bible.is_open() {
                                ButtonKind::Highlighted
                            } else {
                                ButtonKind::Normal
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.toggle_bible_drawer(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_work_matrix(
        &self,
        snapshot: &SwarmSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let groups = group_workers_by_outcome(snapshot);
        let pending_by_worker: BTreeSet<String> = collect_pending_actions(&self.controller.items())
            .into_iter()
            .filter_map(|e| e.from_child)
            .collect();

        let mut container = div()
            .id("swarmWorkMatrix")
            .w_full()
            .p(panel_padding_px())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(tr_cx(cx, "agent-swarm-work-matrix")),
            );

        if groups.is_empty() {
            return container
                .child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .child(tr_cx(cx, "agent-swarm-no-workers")),
                )
                .into_any_element();
        }

        for (g_ix, group) in groups.into_iter().enumerate() {
            let stage_key = group.stage.key();
            let collapsed = self.collapsed_stages.contains(&stage_key);
            let title = if let Some(label_id) = group.stage.label_id() {
                tr_cx(cx, label_id)
            } else {
                SharedString::from(group.custom_title.unwrap_or_else(|| stage_key.clone()))
            };
            let mut count_args = FluentArgs::new();
            count_args.set("count", group.workers.len() as i64);
            let count_label = tr_fmt_cx(cx, "agent-swarm-stage-workers", &count_args);

            let key_toggle = stage_key.clone();
            let header = flow_row(cx).id(("swarmStageHeader", g_ix));
            let header = keyboard_button(header, title.clone(), cx)
                .border_1()
                .border_color(gpui::transparent_black())
                .w_full()
                .items_center()
                .gap(px(4.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_stage(key_toggle.clone(), cx);
                }))
                .child(theme_icon(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    12.0,
                    true,
                    window,
                    cx,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_role(TypeRole::SMALL, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(title),
                )
                .child(chip(count_label, roles.muted()));

            let mut section = div()
                .id(("swarmStageSection", g_ix))
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(header);

            if !collapsed {
                for (w_ix, worker) in group.workers.iter().enumerate() {
                    let has_pending = pending_by_worker.contains(&worker.name);
                    section = section.child(self.render_worker_row(
                        &snapshot.swarm_id,
                        g_ix * 64 + w_ix,
                        worker,
                        has_pending,
                        window,
                        cx,
                    ));
                }
            }
            container = container.child(section);
        }

        container.into_any_element()
    }

    fn render_worker_row(
        &self,
        swarm_id: &str,
        row_id: usize,
        worker: &WorkerSnapshot,
        has_pending_approval: bool,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let muted = colour_to_rgba(roles.muted());
        let state_tint = worker_state_tint(worker.state, &roles);
        let state_label = tr_cx(cx, worker_state_label_id(worker.state));
        let scope_label = SharedString::from(format_scope_badge(worker));
        let model_label = if worker.model.model.is_empty() {
            tr_cx(cx, "agent-swarm-worker-model")
        } else {
            SharedString::from(worker.model.model.clone())
        };
        let usage_label = SharedString::from(format!(
            "{} · {}",
            token_text(worker.tokens.total_tokens as i64),
            money_text(worker.tokens.cost_usd),
        ));

        let is_killed = worker.state == WorkerState::Killed;
        let can_resume = matches!(worker.state, WorkerState::Paused | WorkerState::Stopped);
        let pause_label = tr_cx(
            cx,
            if can_resume {
                "agent-swarm-worker-resume"
            } else {
                "agent-swarm-worker-pause"
            },
        );

        let worker_pause = worker.name.clone();
        let worker_steer = worker.name.clone();
        let worker_model = worker.name.clone();
        let worker_model_anchor = worker.name.clone();
        let worker_inspect = worker.name.clone();
        let worker_kill = worker.name.clone();
        let swarm_for_model = swarm_id.to_owned();
        let anchors_map = Rc::clone(&self.worker_model_anchors);
        let anchors_for_click = Rc::clone(&self.worker_model_anchors);
        let panel_steer = self.panel.clone();
        let panel_model = self.panel.clone();
        let panel_inspect = self.panel.clone();

        let row_bg = if has_pending_approval {
            theme.tint_fill(roles.warning(), 0.12)
        } else {
            roles.raised()
        };

        div()
            .id(("swarmWorkerRow", row_id))
            .role(accesskit::Role::Group)
            .aria_label(SharedString::from(format!(
                "{} · {} · {}",
                worker.name, worker.role, state_label
            )))
            .w_full()
            .p(px(8.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(row_bg))
            .border_1()
            .border_color(colour_to_rgba(if has_pending_approval {
                roles.warning()
            } else {
                roles.line()
            }))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(px(5.0))
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(worker.name.clone())),
                    )
                    .child(chip(state_label, state_tint))
                    .when(has_pending_approval, |row| {
                        row.child(chip(
                            tr_cx(cx, "agent-swarm-worker-needs-approval"),
                            roles.warning(),
                        ))
                    })
                    .child(chip(scope_label, roles.muted()))
                    .child(div().flex_1())
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .child(usage_label),
                    ),
            )
            .when_some(worker.current_task.as_ref(), |col, task| {
                col.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(SharedString::from(task.clone())),
                )
            })
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(px(4.0))
                    .child(
                        Button::new(("swarmWorkerPause", row_id), pause_label)
                            .disabled(is_killed)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pause_or_resume_worker(&worker_pause, cx);
                            })),
                    )
                    .child(
                        Button::new(
                            ("swarmWorkerSteer", row_id),
                            tr_cx(cx, "agent-swarm-worker-steer"),
                        )
                        .disabled(is_killed)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let _ = panel_steer.update(cx, |panel, cx| {
                                panel.steer_swarm_worker(worker_steer.clone(), window, cx);
                            });
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        anchors_map
                                            .borrow_mut()
                                            .insert(worker_model_anchor.clone(), bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                Button::new(("swarmWorkerModel", row_id), model_label)
                                    .icon("chevron-down")
                                    .disabled(is_killed || worker.state == WorkerState::Working)
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        let anchor = anchors_for_click
                                            .borrow()
                                            .get(&worker_model)
                                            .copied()
                                            .unwrap_or_default();
                                        let _ = panel_model.update(cx, |panel, cx| {
                                            panel.open_swarm_worker_model_picker(
                                                swarm_for_model.clone(),
                                                worker_model.clone(),
                                                anchor,
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            ),
                    )
                    .child(
                        Button::new(
                            ("swarmWorkerInspect", row_id),
                            tr_cx(cx, "agent-swarm-worker-inspect"),
                        )
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let _ = panel_inspect.update(cx, |panel, cx| {
                                panel.inspect_swarm_worker(worker_inspect.clone(), window, cx);
                            });
                        }),
                    )
                    .child(
                        ToolButton::new(
                            ("swarmWorkerKill", row_id),
                            "tab-close",
                            tr_cx(cx, "agent-swarm-worker-kill"),
                        )
                        .disabled(is_killed)
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.kill_worker(&worker_kill, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}

fn worker_state_tint(state: WorkerState, roles: &hikari_theme::Roles) -> Colour {
    match state {
        WorkerState::Working => roles.accent(),
        WorkerState::Waiting => roles.muted(),
        WorkerState::Paused => roles.warning(),
        WorkerState::Stopped | WorkerState::Killed => roles.danger(),
    }
}

impl Render for SwarmOverviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let roles = active_theme(cx).roles;
        let Some(snapshot) = self.snapshot.clone() else {
            return EmptyStateView::new(tr_cx(cx, "agent-swarm-empty"))
                .with_icon("ai-assistant")
                .into_any_element();
        };

        let studio_side_bible = self.layout_tier == PanelLayoutTier::Studio && self.bible.is_open();
        let inline_bible = self.layout_tier != PanelLayoutTier::Studio && self.bible.is_open();

        let main_scroll_content = div()
            .id("swarmOverviewScrollBody")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .child(self.render_work_matrix(&snapshot, window, cx))
            .when(inline_bible, |col| {
                col.child(self.bible.render(&snapshot, false, window, cx))
            });

        let main_area = scroll_area(
            div().flex_1().min_h_0().min_w_0().w_full(),
            main_scroll_content,
            ScrollBar::vertical("swarmOverviewScrollBar", &self.scroll),
        );

        let middle: AnyElement = if studio_side_bible {
            let bible_body = div()
                .id("swarmBibleSideScroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.bible_scroll)
                .child(self.bible.render(&snapshot, true, window, cx));
            let bible_pane = scroll_area(
                div().flex_none().w(px(STUDIO_BIBLE_WIDTH_PX)).h_full(),
                bible_body,
                ScrollBar::vertical("swarmBibleScrollBar", &self.bible_scroll),
            );
            flow_row(cx)
                .flex_1()
                .min_h_0()
                .w_full()
                .child(main_area)
                .child(
                    div()
                        .flex_none()
                        .w(px(1.0))
                        .h_full()
                        .bg(colour_to_rgba(roles.line())),
                )
                .child(bible_pane)
                .into_any_element()
        } else {
            main_area.into_any_element()
        };

        div()
            .id("swarmOverview")
            .role(accesskit::Role::Region)
            .aria_label(tr_cx(cx, "agent-swarm-overview-region"))
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .text_align_for(program_direction(cx))
            .child(self.render_goal_banner(&snapshot, cx))
            .child(middle)
            .child(hairline(cx))
            .child(self.qa.render(&snapshot, window, cx))
            .into_any_element()
    }
}
