use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    App, Div, ElementId, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, accesskit, div, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::swarm::{
    SwarmCommand, SwarmModelRef, SwarmRunState, SwarmSnapshot, SwarmTaskItem, WorkerSnapshot,
    WorkerState,
};
use hikari_shell::{ToastHandle, ToastLevel, active_theme, colour_to_rgba};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};

use crate::tr_cx;

pub mod bible_drawer;
pub mod board;
pub mod overview;
pub mod qa_timeline;

pub use bible_drawer::{BibleFilter, HonyaBibleDrawerState};
pub use board::SwarmBoardView;
pub use overview::SwarmOverviewView;
pub use qa_timeline::{QaFilter, SwarmQaTimelineState};

const UNSENT_TOAST_TTL: Duration = Duration::from_secs(6);

fn request_command(
    controller: &AgentController,
    swarm_id: &str,
    command: SwarmCommand,
) -> oneshot::Receiver<bool> {
    let (done, accepted) = oneshot::channel();
    controller.request_swarm_command(swarm_id, command, move |ok| {
        let _ = done.send(ok);
    });
    accepted
}

fn tell_unsent(cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let message = tr_cx(cx, "agent-swarm-message-unsent");
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Warning, message, Some(UNSENT_TOAST_TTL), cx);
        });
    }
}

fn keyboard_button(button: Stateful<Div>, label: SharedString, cx: &App) -> Stateful<Div> {
    let focus = colour_to_rgba(active_theme(cx).roles.focus());
    button
        .role(accesskit::Role::Button)
        .aria_label(label)
        .tab_index(0)
        .focus_visible(move |s| s.border_color(focus))
}

fn filter_chip(
    id: impl Into<ElementId>,
    label: SharedString,
    active: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = active_theme(cx);
    let roles = theme.roles;
    let (fill, border) = if active {
        (theme.tint_fill(roles.accent(), 0.16), roles.accent())
    } else {
        (roles.raised(), roles.line())
    };
    keyboard_button(div().id(id), label.clone(), cx)
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(fill))
        .border_1()
        .border_color(colour_to_rgba(border))
        .type_role(TypeRole::SMALL, cx)
        .cursor_pointer()
        .child(label)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SwarmTab {
    #[default]
    Thread,
    Overview,
    Board,
}

impl SwarmTab {
    pub fn index(self) -> usize {
        match self {
            Self::Thread => 0,
            Self::Overview => 1,
            Self::Board => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Overview,
            2 => Self::Board,
            _ => Self::Thread,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum OutcomeStage {
    Translation,
    Tlc,
    Typesetting,
    Timing,
    Qc,
    Mux,
    Custom(String),
}

impl OutcomeStage {
    pub fn key(&self) -> String {
        match self {
            Self::Translation => "translation".to_owned(),
            Self::Tlc => "tlc".to_owned(),
            Self::Typesetting => "typesetting".to_owned(),
            Self::Timing => "timing".to_owned(),
            Self::Qc => "qc".to_owned(),
            Self::Mux => "mux".to_owned(),
            Self::Custom(name) => format!("custom:{}", name.to_ascii_lowercase()),
        }
    }

    pub fn label_id(&self) -> Option<&'static str> {
        match self {
            Self::Translation => Some("agent-swarm-stage-translation"),
            Self::Tlc => Some("agent-swarm-stage-tlc"),
            Self::Typesetting => Some("agent-swarm-stage-typesetting"),
            Self::Timing => Some("agent-swarm-stage-timing"),
            Self::Qc => Some("agent-swarm-stage-qc"),
            Self::Mux => Some("agent-swarm-stage-mux"),
            Self::Custom(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutcomeWorkGroup {
    pub stage: OutcomeStage,
    pub custom_title: Option<String>,
    pub tasks: Vec<SwarmTaskItem>,
    pub workers: Vec<WorkerSnapshot>,
}

pub fn classify_outcome_stage(text: &str) -> OutcomeStage {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return OutcomeStage::Custom("General".to_owned());
    }
    if lower.contains("tlc") || lower.contains("translation check") || lower.contains("editor") {
        OutcomeStage::Tlc
    } else if lower.contains("translat")
        || lower.contains("honya")
        || lower.starts_with("tl-")
        || lower == "tl"
    {
        OutcomeStage::Translation
    } else if lower.contains("typeset")
        || lower.contains("sign")
        || lower.starts_with("ts-")
        || lower == "ts"
    {
        OutcomeStage::Typesetting
    } else if lower.contains("timing")
        || lower.contains("timer")
        || lower.contains("karaoke")
        || lower.contains("kfx")
        || lower.contains("snap")
    {
        OutcomeStage::Timing
    } else if lower.contains("qc")
        || lower.contains("qa")
        || lower.contains("verif")
        || lower.contains("quality")
    {
        OutcomeStage::Qc
    } else if lower.contains("mux") || lower.contains("burn") || lower.contains("encode") {
        OutcomeStage::Mux
    } else {
        OutcomeStage::Custom(text.trim().to_owned())
    }
}

pub fn group_workers_by_outcome(snapshot: &SwarmSnapshot) -> Vec<OutcomeWorkGroup> {
    let mut groups: BTreeMap<OutcomeStage, OutcomeWorkGroup> = BTreeMap::new();
    let mut worker_stage: BTreeMap<String, OutcomeStage> = BTreeMap::new();

    if let Some(plan) = &snapshot.plan {
        let mut group_id_to_stage: BTreeMap<String, OutcomeStage> = BTreeMap::new();
        for group in &plan.groups {
            let stage = classify_outcome_stage(&group.title);
            let custom_title = matches!(stage, OutcomeStage::Custom(_))
                .then(|| group.title.clone())
                .filter(|t| !t.is_empty());
            group_id_to_stage.insert(group.id.clone(), stage.clone());
            groups
                .entry(stage.clone())
                .or_insert_with(|| OutcomeWorkGroup {
                    stage,
                    custom_title,
                    tasks: Vec::new(),
                    workers: Vec::new(),
                });
        }
        for task in &plan.tasks {
            let stage = task
                .group_id
                .as_ref()
                .and_then(|gid| group_id_to_stage.get(gid).cloned())
                .or_else(|| {
                    plan.groups
                        .iter()
                        .find(|g| g.task_ids.iter().any(|tid| tid == &task.id))
                        .and_then(|g| group_id_to_stage.get(&g.id).cloned())
                })
                .unwrap_or_else(|| classify_outcome_stage(&task.title));
            if let Some(owner) = &task.owner {
                worker_stage
                    .entry(owner.clone())
                    .or_insert_with(|| stage.clone());
            }
            groups
                .entry(stage.clone())
                .or_insert_with(|| OutcomeWorkGroup {
                    stage,
                    custom_title: None,
                    tasks: Vec::new(),
                    workers: Vec::new(),
                })
                .tasks
                .push(task.clone());
        }
    }

    let mut assigned = BTreeSet::new();
    for worker in &snapshot.workers {
        let stage = worker_stage.get(&worker.name).cloned().unwrap_or_else(|| {
            let role_stage = classify_outcome_stage(&worker.role);
            if matches!(role_stage, OutcomeStage::Custom(_)) {
                let name_stage = classify_outcome_stage(&worker.name);
                if matches!(name_stage, OutcomeStage::Custom(_)) {
                    role_stage
                } else {
                    name_stage
                }
            } else {
                role_stage
            }
        });
        let custom_title = match &stage {
            OutcomeStage::Custom(name) => Some(name.clone()),
            _ => None,
        };
        if assigned.insert(worker.name.clone()) {
            groups
                .entry(stage.clone())
                .or_insert_with(|| OutcomeWorkGroup {
                    stage,
                    custom_title,
                    tasks: Vec::new(),
                    workers: Vec::new(),
                })
                .workers
                .push(worker.clone());
        }
    }

    groups.into_values().collect()
}

pub fn format_scope_badge(worker: &WorkerSnapshot) -> String {
    let trimmed = worker.scope_label.trim();
    if !trimmed.is_empty() {
        trimmed.to_owned()
    } else {
        worker.scope.label()
    }
}

pub fn worker_state_label_id(state: WorkerState) -> &'static str {
    match state {
        WorkerState::Working => "agent-swarm-worker-working",
        WorkerState::Waiting => "agent-swarm-worker-waiting",
        WorkerState::Paused => "agent-swarm-worker-paused",
        WorkerState::Stopped => "agent-swarm-worker-stopped",
        WorkerState::Killed => "agent-swarm-worker-killed",
    }
}

pub fn swarm_run_state_label_id(state: SwarmRunState) -> &'static str {
    match state {
        SwarmRunState::Running => "agent-swarm-state-running",
        SwarmRunState::Paused => "agent-swarm-state-paused",
        SwarmRunState::Done => "agent-swarm-state-done",
        SwarmRunState::Stopped => "agent-swarm-state-stopped",
        SwarmRunState::Failed => "agent-swarm-state-failed",
    }
}

pub fn parse_swarm_model_value(value: &str) -> Option<SwarmModelRef> {
    let (provider, model) = value.split_once('\t')?;
    let provider = provider.trim();
    let model = model.trim();
    if provider.is_empty() {
        return None;
    }
    Some(SwarmModelRef {
        provider_id: provider.to_owned(),
        model: model.to_owned(),
    })
}
