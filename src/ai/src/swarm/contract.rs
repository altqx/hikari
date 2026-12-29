use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::scope::SwarmScope;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmRunState {
    #[default]
    Running,
    Paused,
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    #[default]
    Waiting,
    Working,
    Paused,
    Stopped,
    Killed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmTaskStatus {
    #[default]
    Pending,
    InProgress,
    Done,
    Blocked,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QaArtifactKind {
    Screenshot,
    Clip,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QaStatus {
    #[default]
    Pending,
    Approved,
    FixRequested,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HonyaTermPolicy {
    #[default]
    Preferred,
    Locked,
    Forbidden,
    DoNotTranslate,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmModelRef {
    pub provider_id: String,
    pub model: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmGoal {
    pub title: String,
    pub line: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmGroup {
    pub id: String,
    pub title: String,
    pub status: SwarmTaskStatus,
    #[serde(default)]
    pub task_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmTaskItem {
    pub id: String,
    pub title: String,
    pub status: SwarmTaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmPlan {
    pub goal: SwarmGoal,
    #[serde(default)]
    pub groups: Vec<SwarmGroup>,
    #[serde(default)]
    pub tasks: Vec<SwarmTaskItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerTokenUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerSnapshot {
    pub name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by: Option<String>,
    pub model: SwarmModelRef,
    pub mode: String,
    pub state: WorkerState,
    pub scope: SwarmScope,
    #[serde(default)]
    pub scope_label: String,
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub tokens: WorkerTokenUsage,
    #[serde(default)]
    pub read_seq: u64,
    #[serde(default)]
    pub last_post_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_task: Option<String>,
    #[serde(default)]
    pub history_length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardMessage {
    pub seq: u64,
    pub timestamp_ms: i64,
    pub from: String,
    pub channel: String,
    #[serde(default)]
    pub mentions: Vec<String>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_seqs: Option<Vec<u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaTimelineEntry {
    pub seq: u64,
    #[serde(default)]
    pub artifact_index: usize,
    pub worker: String,
    pub kind: QaArtifactKind,
    pub uri: String,
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_id: Option<u64>,
    pub caption: String,
    pub status: QaStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_seq: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HonyaBibleEntry {
    pub term: String,
    pub translation: String,
    pub policy: HonyaTermPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_by: Option<String>,
    #[serde(default)]
    pub conflict: bool,
}

/// Live Honya glossary, character bible, and deterministic audit projection for [`SwarmSnapshot`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HonyaLiveSnapshot {
    #[serde(default)]
    pub glossary_terms: usize,
    #[serde(default)]
    pub locked_terms: usize,
    #[serde(default)]
    pub characters: usize,
    #[serde(default)]
    pub conflict_count: usize,
    #[serde(default)]
    pub unconfirmed_lines: usize,
    #[serde(default)]
    pub audit_findings: usize,
    #[serde(default)]
    pub audit_clean: bool,
}

impl HonyaLiveSnapshot {
    pub fn merge_entries(prev: Option<&Self>, entries: &[HonyaBibleEntry]) -> Self {
        let locked_terms = entries
            .iter()
            .filter(|e| {
                matches!(
                    e.policy,
                    HonyaTermPolicy::Locked | HonyaTermPolicy::DoNotTranslate
                )
            })
            .count();
        let conflict_count = entries.iter().filter(|e| e.conflict).count();
        let characters = prev.map_or(0, |p| p.characters);
        let unconfirmed_lines = prev.map_or(0, |p| p.unconfirmed_lines);
        let audit_findings = prev.map_or(0, |p| p.audit_findings);
        Self {
            glossary_terms: entries.len(),
            locked_terms,
            characters,
            conflict_count,
            unconfirmed_lines,
            audit_findings,
            audit_clean: audit_findings == 0 && conflict_count == 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HonyaCharacterEntry {
    pub name: String,
    #[serde(default)]
    pub translated_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pronouns: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub honorific: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBudgetSnapshot {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub spent_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_remaining_usd: Option<f64>,
    #[serde(default)]
    pub exceeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exceeded_reason: Option<String>,
}

/// Complete live state of one `$swarm` consumed by the GPUI Swarm UI (`AI-UI-6`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmSnapshot {
    pub swarm_id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub state: SwarmRunState,
    #[serde(default)]
    pub coordinator_model: SwarmModelRef,
    #[serde(default)]
    pub coordinator_mode: String,
    #[serde(default)]
    pub max_active_workers: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<SwarmPlan>,
    #[serde(default)]
    pub workers: Vec<WorkerSnapshot>,
    #[serde(default)]
    pub board_head_seq: u64,
    #[serde(default)]
    pub board: Vec<BoardMessage>,
    #[serde(default)]
    pub qa_timeline: Vec<QaTimelineEntry>,
    #[serde(default)]
    pub honya_bible: Vec<HonyaBibleEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub honya: Option<HonyaLiveSnapshot>,
    #[serde(default)]
    pub honya_characters: Vec<HonyaCharacterEntry>,
    #[serde(default)]
    pub budget: SwarmBudgetSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Incremental JSON-RPC notification payload emitted on `_hikari/swarm.event`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SwarmEvent {
    #[serde(rename_all = "camelCase")]
    Snapshot {
        swarm_id: String,
        snapshot: Box<SwarmSnapshot>,
    },
    #[serde(rename_all = "camelCase")]
    TitleUpdated {
        swarm_id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        goal: Option<SwarmGoal>,
    },
    #[serde(rename_all = "camelCase")]
    PlanUpdated { swarm_id: String, plan: SwarmPlan },
    #[serde(rename_all = "camelCase")]
    WorkerUpdated {
        swarm_id: String,
        worker: Box<WorkerSnapshot>,
    },
    #[serde(rename_all = "camelCase")]
    BoardPosted {
        swarm_id: String,
        message: BoardMessage,
    },
    #[serde(rename_all = "camelCase")]
    QaUpdated {
        swarm_id: String,
        entry: QaTimelineEntry,
    },
    #[serde(rename_all = "camelCase")]
    HonyaUpdated {
        swarm_id: String,
        entries: Vec<HonyaBibleEntry>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        snapshot: Option<HonyaLiveSnapshot>,
    },
    #[serde(rename_all = "camelCase")]
    BudgetUpdated {
        swarm_id: String,
        budget: SwarmBudgetSnapshot,
    },
    #[serde(rename_all = "camelCase")]
    StateChanged {
        swarm_id: String,
        state: SwarmRunState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl SwarmEvent {
    pub fn swarm_id(&self) -> &str {
        match self {
            Self::Snapshot { swarm_id, .. }
            | Self::TitleUpdated { swarm_id, .. }
            | Self::PlanUpdated { swarm_id, .. }
            | Self::WorkerUpdated { swarm_id, .. }
            | Self::BoardPosted { swarm_id, .. }
            | Self::QaUpdated { swarm_id, .. }
            | Self::HonyaUpdated { swarm_id, .. }
            | Self::BudgetUpdated { swarm_id, .. }
            | Self::StateChanged { swarm_id, .. } => swarm_id,
        }
    }

    pub fn from_json(value: &Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value.clone())
    }
}

/// Interactive command sent from the GPUI Swarm UI to the sidecar over `_hikari/swarm.command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum SwarmCommand {
    PauseAll,
    ResumeAll,
    #[serde(rename_all = "camelCase")]
    StopAll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    PauseWorker {
        worker: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ResumeWorker {
        worker: String,
    },
    #[serde(rename_all = "camelCase")]
    SwitchWorkerModel {
        target: String,
        model: SwarmModelRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume: Option<bool>,
    },
    #[serde(rename_all = "camelCase")]
    PostMessage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Vec<String>>,
        body: String,
    },
    #[serde(rename_all = "camelCase")]
    KillWorker {
        worker: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    SetQaStatus {
        seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_index: Option<usize>,
        status: QaStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    UpdateHonyaTerm {
        entry: HonyaBibleEntry,
    },
}

/// Maintains live [`SwarmSnapshot`] projections by reducing incremental [`SwarmEvent`]s.
#[derive(Debug, Default)]
pub struct SwarmProjection {
    swarms: BTreeMap<String, SwarmSnapshot>,
    active_swarm: Option<String>,
}

impl SwarmProjection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.swarms.clear();
        self.active_swarm = None;
    }

    pub fn is_empty(&self) -> bool {
        self.swarms.is_empty()
    }

    pub fn active_swarm_id(&self) -> Option<&str> {
        self.active_swarm.as_deref()
    }

    pub fn set_active_swarm(&mut self, swarm_id: Option<String>) {
        self.active_swarm = swarm_id;
    }

    pub fn snapshot(&self, swarm_id: &str) -> Option<&SwarmSnapshot> {
        self.swarms.get(swarm_id)
    }

    pub fn active_snapshot(&self) -> Option<&SwarmSnapshot> {
        self.active_swarm
            .as_deref()
            .and_then(|id| self.swarms.get(id))
            .or_else(|| self.swarms.values().next_back())
    }

    pub fn snapshot_for_session(&self, session_id: &str) -> Option<&SwarmSnapshot> {
        if let Some(active) = self.active_snapshot()
            && active.session_id == session_id
        {
            return Some(active);
        }
        self.swarms
            .values()
            .rev()
            .find(|snap| snap.session_id == session_id)
    }

    pub fn snapshots(&self) -> Vec<SwarmSnapshot> {
        self.swarms.values().cloned().collect()
    }

    pub fn apply_event(&mut self, event: SwarmEvent) -> String {
        let id = event.swarm_id().to_owned();
        if self.active_swarm.is_none() {
            self.active_swarm = Some(id.clone());
        }
        match event {
            SwarmEvent::Snapshot { swarm_id, snapshot } => {
                self.active_swarm = Some(swarm_id.clone());
                self.swarms.insert(swarm_id, *snapshot);
            }
            SwarmEvent::TitleUpdated {
                swarm_id,
                title,
                goal,
            } => {
                let entry = self.entry_mut(&swarm_id);
                entry.title = title;
                if let Some(goal) = goal {
                    let plan = entry.plan.get_or_insert_with(SwarmPlan::default);
                    plan.goal = goal;
                }
            }
            SwarmEvent::PlanUpdated { swarm_id, plan } => {
                self.entry_mut(&swarm_id).plan = Some(plan);
            }
            SwarmEvent::WorkerUpdated { swarm_id, worker } => {
                let worker = *worker;
                let entry = self.entry_mut(&swarm_id);
                if let Some(existing) = entry.workers.iter_mut().find(|w| w.name == worker.name) {
                    *existing = worker;
                } else {
                    entry.workers.push(worker);
                }
            }
            SwarmEvent::BoardPosted { swarm_id, message } => {
                let entry = self.entry_mut(&swarm_id);
                entry.board_head_seq = entry.board_head_seq.max(message.seq);
                if let Some(existing) = entry.board.iter_mut().find(|m| m.seq == message.seq) {
                    *existing = message;
                } else {
                    entry.board.push(message);
                }
            }
            SwarmEvent::QaUpdated {
                swarm_id,
                entry: qa,
            } => {
                let snap = self.entry_mut(&swarm_id);
                if let Some(existing) = snap
                    .qa_timeline
                    .iter_mut()
                    .find(|e| e.seq == qa.seq && e.artifact_index == qa.artifact_index)
                {
                    *existing = qa;
                } else {
                    snap.qa_timeline.push(qa);
                }
            }
            SwarmEvent::HonyaUpdated {
                swarm_id,
                entries,
                snapshot,
            } => {
                let entry = self.entry_mut(&swarm_id);
                let live = snapshot.unwrap_or_else(|| {
                    HonyaLiveSnapshot::merge_entries(entry.honya.as_ref(), &entries)
                });
                entry.honya_bible = entries;
                entry.honya = Some(live);
            }
            SwarmEvent::BudgetUpdated { swarm_id, budget } => {
                self.entry_mut(&swarm_id).budget = budget;
            }
            SwarmEvent::StateChanged {
                swarm_id,
                state,
                reason,
            } => {
                let snap = self.entry_mut(&swarm_id);
                snap.state = state;
                snap.reason = reason;
            }
        }
        id
    }

    fn entry_mut(&mut self, swarm_id: &str) -> &mut SwarmSnapshot {
        self.swarms
            .entry(swarm_id.to_owned())
            .or_insert_with(|| SwarmSnapshot {
                swarm_id: swarm_id.to_owned(),
                ..SwarmSnapshot::default()
            })
    }
}
