use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use hikari_document::DocumentId;
use hikari_settings::SettingValue;
use hikari_settings::ids as setting_ids;
use serde_json::{Value, json};
use url::Url;

use crate::agent_threads::{
    AgentAnswer, AgentDefaults, AgentModelsFailure, AgentModelsFailureKind, AgentModelsResult,
    AgentRequestsPort, AgentThreads, AgentWiring, RewindError, RewindTurnInfo,
};
use crate::cited_answer::{CitationSpan, cited_answer_html, site_of};
use crate::features::{AcpAgent, AiFeatures, AiSettingsStore};
use crate::follow::{
    FollowClock, FollowController, FollowDispatch, FollowMode, FollowOutcome, UiFocusHint,
};
use crate::instructions::agent_instructions;
use crate::mentions::{
    ContextAttachment, ContextPayload, MAX_DROPPED_FILE_BYTES, MentionCandidate, MentionCatalog,
    MentionKind, MentionTabEntry, MentionThreadEntry, PathAccessPolicy,
    classify_dropped_path_with_policy, clipped_text, count_locked_terms, decoded_text,
    encode_bgra_base64_as_png_base64, estimate_audio_tokens, estimate_image_tokens,
    estimate_text_tokens, estimate_video_tokens, format_timecode_ms, parse_line_range,
    parse_time_range_ms, parse_timecode_ms, read_safe_regular_file, resolve_safe_regular_file,
};
use crate::model_picker::{
    ModelPickerGroup, ModelPickerItem, ModelPickerModel, ModelPickerRequest, ModelPickerTexts,
    model_picker_items,
};
use crate::policy::{AgentMode, agent_mode_from_id, agent_mode_id};
use crate::providers::{
    AGENT_PROVIDER_PREFIX, Capabilities, Config, Model, ModelRef, Preset, ReasoningEffort,
    context_window_of, effective_capabilities_of, external_agent_of, infer_capabilities_for_model,
    supports_reasoning_effort,
};
use crate::swarm::{
    HonyaBibleEntry, HonyaCharacterEntry, HonyaTermPolicy, SwarmCommand, SwarmEvent,
    SwarmProjection, SwarmSnapshot,
};
use crate::tasks::{TaskScope, TaskStatus, task_status_id};
use crate::thread::{
    AgentThread, EpisodeGroupingPlan, QueuedAttachment, QueuedMessage, QueuedMessageMode,
    ThreadFilter, ThreadGroup, ThreadKind, ThreadRepository, ThreadSearchHit, WorkflowMode,
};
use crate::workflows::{
    QuickActionDispatch, WorkflowScope, WorkflowStoreError, WorkflowTemplate, WorkflowTemplateStore,
};
use crate::{AiApiHost, ApiCaller};

const RECENT_MODELS_KEPT: usize = 5;

struct BuiltinAgent {
    program: &'static str,
    name: &'static str,
}

const BUILTIN_AGENTS: &[BuiltinAgent] = &[
    BuiltinAgent {
        program: "claude",
        name: "Claude Code",
    },
    BuiltinAgent {
        program: "codex",
        name: "Codex",
    },
];

fn builtin_ref(program: &str) -> ModelRef {
    ModelRef::new(format!("{AGENT_PROVIDER_PREFIX}{program}"), "")
}

fn acp_ref(agent: &AcpAgent) -> ModelRef {
    ModelRef::new(format!("{AGENT_PROVIDER_PREFIX}acp:{}", agent.id), "")
}

pub fn model_value(model: &ModelRef) -> String {
    format!("{}\t{}", model.provider_id, model.model_id)
}

/// Why the picker can't offer an agent's or provider's models, worded by the UI in its language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPickerText<'a> {
    SignInWith(&'a str),
    AddKeyFor(&'a str),
    AgentRefused,
    NoComponent,
    TimedOut,
    NoList,
}

pub type AgentPickerWords<'a> = &'a dyn Fn(AgentPickerText<'_>) -> String;

fn failure_text(failure: &AgentModelsFailure, words: AgentPickerWords<'_>) -> String {
    match failure.kind {
        AgentModelsFailureKind::Refused => words(AgentPickerText::AgentRefused),
        AgentModelsFailureKind::NoComponent => words(AgentPickerText::NoComponent),
        AgentModelsFailureKind::TimedOut => words(AgentPickerText::TimedOut),
        AgentModelsFailureKind::Failed if failure.detail.is_empty() => {
            words(AgentPickerText::NoList)
        }
        AgentModelsFailureKind::Failed => failure.detail.clone(),
    }
}

fn model_in<'a>(config: &'a Config, model_ref: &ModelRef) -> Option<&'a Model> {
    let provider = config.provider(&model_ref.provider_id)?;
    provider.models.iter().find(|m| m.id == model_ref.model_id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentModelOption {
    pub value: String,
    pub text: String,
    pub provider: String,
    pub agent: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentModelsSnapshot {
    pub loading: bool,
    pub models: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamingTail {
    pub thread_id: String,
    pub item_index: usize,
    pub kind: String,
    pub text: String,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadListItem {
    pub id: String,
    pub title: String,
    pub files: Vec<String>,
    pub model: String,
    pub cost: f64,
    pub cost_unknown: bool,
    pub state: String,
    pub needs_approval: bool,
    pub updated_ms: i64,
    pub project: String,
    pub in_active_project: bool,
    pub pinned: bool,
    pub archived: bool,
    pub unread: bool,
    pub group_id: Option<String>,
    pub kind: ThreadKind,
    pub workflow_mode: WorkflowMode,
    pub parent_id: Option<String>,
    pub forked_from_turn: Option<usize>,
    pub preview: String,
    pub turn_count: u32,
    pub swarm_workers: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedDoc {
    pub id: u64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildThreadMeta {
    pub parent: String,
    pub parent_title: String,
    pub target: String,
    pub status: String,
    pub document: String,
    pub lines: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenThreadView {
    pub id: String,
    pub child: Option<ChildThreadMeta>,
    pub title: String,
    pub mode: String,
    pub running: bool,
    pub compacting: bool,
    pub external: bool,
    pub queued: String,
    pub queued_messages: Vec<QueuedMessage>,
    pub cost: f64,
    pub cap: f64,
    pub cost_unknown: bool,
    pub context_tokens: i64,
    pub context_window: i64,
    pub compact_window: i64,
    pub model: String,
    pub model_text: String,
    pub attached: Vec<AttachedDoc>,
    pub project_instructions: bool,
    pub pinned: bool,
    pub archived: bool,
    pub unread: bool,
    pub group_id: Option<String>,
    pub kind: ThreadKind,
    pub workflow_mode: WorkflowMode,
    pub reasoning_effort: ReasoningEffort,
    pub supports_reasoning_effort: bool,
    pub model_capabilities: Capabilities,
    pub parent_id: Option<String>,
    pub forked_from_turn: Option<usize>,
    pub preview: String,
    pub swarm_workers: u16,
}

pub trait AgentWorkspaceHost: Send + Sync {
    fn api(&self) -> Option<Arc<dyn AiApiHost>> {
        None
    }
    fn editing_target(&self) -> Option<u64> {
        None
    }
    fn all_tabs(&self) -> Vec<u64> {
        Vec::new()
    }
    fn document_title(&self, _doc_id: u64) -> Option<String> {
        None
    }
    fn document_path(&self, _doc_id: u64) -> Option<PathBuf> {
        None
    }
    fn project_folder(&self) -> Option<String> {
        None
    }
    fn begin_turn(&self, _caller: &str, _label: &str, _parent_turn: u64) -> u64 {
        0
    }
    fn review_change(&self, _doc_id: u64, _caller: &str) -> Option<u64> {
        None
    }
    fn lacks_key(&self, _provider_id: &str) -> bool {
        false
    }
    fn codex_signed_out(&self) -> bool {
        false
    }
    fn open_url(&self, _url: &str) -> bool {
        false
    }
    /// Opens `path` in the program the system uses for it.
    fn open_file(&self, _path: &Path) -> bool {
        false
    }
    fn edit_script(&self, _path: &Path) -> bool {
        false
    }
    fn force_stop_script(&self) -> bool {
        false
    }
    fn scripts_folder(&self) -> Option<PathBuf> {
        None
    }
    fn script_needs(&self, _script: &str) -> Value {
        Value::Array(Vec::new())
    }
    fn now_ms(&self) -> Option<i64> {
        None
    }
    fn today_iso(&self) -> Option<String> {
        None
    }
    fn requests_override(&self) -> Option<Arc<dyn AgentRequestsPort>> {
        None
    }
}

#[derive(Default)]
struct AgentModelList {
    models: Vec<(String, String)>,
    loading: bool,
    asked: bool,
    failure: Option<AgentModelsFailure>,
}

type VoidCb = Arc<dyn Fn() + Send + Sync>;
type AskedCb = Arc<dyn Fn(&str) + Send + Sync>;
pub type FollowDispatchCb = Arc<dyn Fn(FollowDispatch) + Send + Sync>;
pub type SwarmCommandHandler = Arc<dyn Fn(&str, &SwarmCommand) -> Result<(), String> + Send + Sync>;

#[derive(Default)]
struct FollowState {
    controller: FollowController,
    on_changed: Vec<VoidCb>,
    on_dispatch: Vec<FollowDispatchCb>,
    was_running: bool,
}

#[derive(Default)]
struct Callbacks {
    on_switched: Vec<VoidCb>,
    on_threads_changed: Vec<VoidCb>,
    on_current_changed: Vec<VoidCb>,
    on_thread_changed: Vec<VoidCb>,
    on_stream_chunk: Vec<VoidCb>,
    on_swarm_changed: Vec<VoidCb>,
    on_models_changed: Vec<VoidCb>,
    on_agent_models_changed: Vec<VoidCb>,
    on_settings_changed: Vec<VoidCb>,
    on_workflows_changed: Vec<VoidCb>,
    on_asked: Vec<AskedCb>,
}

struct ControllerState {
    threads: Option<AgentThreads>,
    store_dir: Option<PathBuf>,
    attached: BTreeMap<String, Vec<u64>>,
    agent_models: BTreeMap<String, AgentModelList>,
    agent_models_revision: usize,
    current: String,
    items: Vec<Value>,
    streaming_tail: Option<StreamingTail>,
    swarm_projection: SwarmProjection,
    swarm_command_handler: Option<SwarmCommandHandler>,
    workflows: WorkflowTemplateStore,
    busy_source_id: u64,
    callbacks: Callbacks,
}

pub struct AgentController {
    ai: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    host: Arc<dyn AgentWorkspaceHost>,
    user_folder: Option<PathBuf>,
    state: Arc<Mutex<ControllerState>>,
    follow: Arc<Mutex<FollowState>>,
}

impl Clone for AgentController {
    fn clone(&self) -> Self {
        Self {
            ai: self.ai.clone(),
            settings: Arc::clone(&self.settings),
            host: Arc::clone(&self.host),
            user_folder: self.user_folder.clone(),
            state: Arc::clone(&self.state),
            follow: Arc::clone(&self.follow),
        }
    }
}

struct WeakAgentController {
    ai: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    host: Arc<dyn AgentWorkspaceHost>,
    user_folder: Option<PathBuf>,
    state: Weak<Mutex<ControllerState>>,
    follow: Weak<Mutex<FollowState>>,
}

impl WeakAgentController {
    fn upgrade(&self) -> Option<AgentController> {
        Some(AgentController {
            ai: self.ai.clone(),
            settings: Arc::clone(&self.settings),
            host: Arc::clone(&self.host),
            user_folder: self.user_folder.clone(),
            state: self.state.upgrade()?,
            follow: self.follow.upgrade()?,
        })
    }
}

impl AgentController {
    fn downgrade(&self) -> WeakAgentController {
        WeakAgentController {
            ai: self.ai.clone(),
            settings: Arc::clone(&self.settings),
            host: Arc::clone(&self.host),
            user_folder: self.user_folder.clone(),
            state: Arc::downgrade(&self.state),
            follow: Arc::downgrade(&self.follow),
        }
    }

    pub fn new(
        ai: AiFeatures,
        settings: Arc<Mutex<AiSettingsStore>>,
        host: Arc<dyn AgentWorkspaceHost>,
        user_folder: Option<PathBuf>,
    ) -> Self {
        let mut initial_models: BTreeMap<String, AgentModelList> = BTreeMap::new();
        {
            let saved = settings
                .lock()
                .expect("settings")
                .list(setting_ids::AI_AGENT_MODELS);
            for row in saved {
                if let Ok(v) = serde_json::from_str::<Value>(&row)
                    && let Some(agent) = v.get("agent").and_then(Value::as_str)
                {
                    let entry = initial_models.entry(agent.to_owned()).or_default();
                    if let Some(arr) = v.get("models").and_then(Value::as_array) {
                        for m in arr {
                            let id = m.get("id").and_then(Value::as_str).unwrap_or("");
                            let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                            if !id.is_empty() {
                                entry.models.push((id.to_owned(), name.to_owned()));
                            }
                        }
                    }
                }
            }
        }
        let store_dir = user_folder.as_ref().map(|d| d.join("ai").join("threads"));
        let project_root = host
            .project_folder()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        let workflows = WorkflowTemplateStore::new(user_folder.clone(), project_root);
        let state = Arc::new(Mutex::new(ControllerState {
            threads: None,
            store_dir,
            attached: BTreeMap::new(),
            agent_models: initial_models,
            agent_models_revision: 0,
            current: String::new(),
            items: Vec::new(),
            streaming_tail: None,
            swarm_projection: SwarmProjection::new(),
            swarm_command_handler: None,
            workflows,
            busy_source_id: 0,
            callbacks: Callbacks::default(),
        }));
        let ctrl = Self {
            ai,
            settings,
            host,
            user_folder,
            state,
            follow: Arc::new(Mutex::new(FollowState::default())),
        };

        let weak_busy = Arc::downgrade(&ctrl.state);
        let busy_id = ctrl.ai.add_busy_source(Arc::new(move || {
            let Some(st) = weak_busy.upgrade() else {
                return false;
            };
            let g = st.lock().expect("agent ctrl");
            let Some(threads) = &g.threads else {
                return false;
            };
            threads.threads().iter().any(|t| threads.running(&t.id))
        }));
        ctrl.state.lock().expect("agent ctrl").busy_source_id = busy_id;

        let ctrl_switch = ctrl.downgrade();
        ctrl.ai.on_switched(Arc::new(move |_| {
            if let Some(c) = ctrl_switch.upgrade() {
                c.apply();
            }
        }));
        let ctrl_agents = ctrl.downgrade();
        ctrl.ai.on_agents_changed(Arc::new(move || {
            if let Some(c) = ctrl_agents.upgrade() {
                c.emit_models_changed();
            }
        }));

        let ctrl_ending = ctrl.downgrade();
        ctrl.ai.on_agent_ending(Arc::new(move |agent| {
            if let Some(c) = ctrl_ending.upgrade() {
                c.end_agent(agent);
            }
        }));

        ctrl.apply();
        ctrl
    }

    fn end_agent(&self, agent: &str) {
        let threads = {
            let mut st = self.state.lock().expect("agent ctrl");
            if let Some(list) = st.agent_models.get_mut(agent) {
                list.asked = false;
            }
            st.threads.clone()
        };
        if let Some(threads) = threads {
            threads.end_agent(agent);
        }
    }

    pub fn shutdown(&self) {
        let busy_id = {
            let mut st = self.state.lock().expect("agent ctrl");
            st.threads = None;
            std::mem::take(&mut st.busy_source_id)
        };
        if busy_id != 0 {
            self.ai.remove_busy_source(busy_id);
        }
    }

    pub fn on_switched(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_switched
            .push(cb);
    }

    pub fn on_threads_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_threads_changed
            .push(cb);
    }

    pub fn on_current_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_current_changed
            .push(cb);
    }

    pub fn on_thread_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_thread_changed
            .push(cb);
    }

    pub fn on_stream_chunk(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_stream_chunk
            .push(cb);
    }

    pub fn on_swarm_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_swarm_changed
            .push(cb);
    }

    pub fn on_models_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_models_changed
            .push(cb);
    }

    pub fn on_agent_models_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_agent_models_changed
            .push(cb);
    }

    pub fn on_settings_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_settings_changed
            .push(cb);
    }

    pub fn on_workflows_changed(&self, cb: VoidCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_workflows_changed
            .push(cb);
    }

    pub fn on_asked(&self, cb: AskedCb) {
        self.state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_asked
            .push(cb);
    }

    pub fn on_follow_changed(&self, cb: VoidCb) {
        self.follow.lock().expect("follow").on_changed.push(cb);
    }

    pub fn on_follow_dispatch(&self, cb: FollowDispatchCb) {
        self.follow.lock().expect("follow").on_dispatch.push(cb);
    }

    pub fn follow_mode(&self) -> FollowMode {
        self.follow
            .lock()
            .expect("follow")
            .controller
            .mode()
            .clone()
    }

    pub fn active_follow_hint(&self) -> Option<UiFocusHint> {
        self.follow
            .lock()
            .expect("follow")
            .controller
            .active_hint()
            .cloned()
    }

    pub fn set_follow_clock(&self, clock: FollowClock) {
        self.follow
            .lock()
            .expect("follow")
            .controller
            .set_clock(clock);
    }

    pub fn toggle_follow(&self) {
        let outcome = self.follow.lock().expect("follow").controller.toggle();
        self.emit_follow_outcome(outcome);
    }

    pub fn disable_follow(&self) {
        let outcome = self.follow.lock().expect("follow").controller.set_off();
        self.emit_follow_outcome(outcome);
    }

    pub fn set_follow_worker(&self, worker: Option<String>) {
        let outcome = self
            .follow
            .lock()
            .expect("follow")
            .controller
            .follow_worker(worker);
        self.emit_follow_outcome(outcome);
    }

    pub fn pause_follow_by_user(&self) -> bool {
        let outcome = self
            .follow
            .lock()
            .expect("follow")
            .controller
            .pause_by_user();
        let changed = outcome.mode_changed;
        self.emit_follow_outcome(outcome);
        changed
    }

    pub fn resume_follow(&self) {
        let outcome = self.follow.lock().expect("follow").controller.resume();
        self.emit_follow_outcome(outcome);
    }

    pub fn submit_ui_focus_hint(&self, hint: UiFocusHint) {
        let outcome = self.follow.lock().expect("follow").controller.on_hint(hint);
        self.emit_follow_outcome(outcome);
    }

    fn session_in_current_family(&self, session: &str) -> bool {
        let current = self.current();
        if current.is_empty() {
            return false;
        }
        if session == current {
            return true;
        }
        let Some(threads) = self.engine() else {
            return false;
        };
        let mut cursor = session.to_owned();
        for _ in 0..8 {
            let Some(thread) = threads.thread(&cursor) else {
                return false;
            };
            let Some(task) = thread.task else {
                return false;
            };
            if task.parent == current {
                return true;
            }
            cursor = task.parent;
        }
        false
    }

    fn is_current_family_running(&self) -> bool {
        let current = self.current();
        if current.is_empty() {
            return false;
        }
        self.engine()
            .is_some_and(|threads| threads.family_running(&current))
    }

    fn submit_session_ui_focus_hint(&self, session: &str, hint: UiFocusHint) {
        if !self.session_in_current_family(session) {
            return;
        }
        self.submit_ui_focus_hint(hint);
    }

    fn reset_follow_for_thread_switch(&self) {
        let family_running = self.is_current_family_running();
        let dispatch = {
            let mut follow = self.follow.lock().expect("follow");
            follow.was_running = family_running;
            follow.controller.on_run_ended()
        };
        if let Some(dispatch) = dispatch {
            self.emit_follow_outcome(FollowOutcome {
                mode_changed: false,
                dispatch: Some(dispatch),
            });
        }
    }

    fn emit_follow_outcome(&self, outcome: FollowOutcome) {
        if !outcome.mode_changed && outcome.dispatch.is_none() {
            return;
        }
        let (changed_cbs, dispatch_cbs) = {
            let follow = self.follow.lock().expect("follow");
            let changed = if outcome.mode_changed {
                follow.on_changed.clone()
            } else {
                Vec::new()
            };
            let dispatch = if outcome.dispatch.is_some() {
                follow.on_dispatch.clone()
            } else {
                Vec::new()
            };
            (changed, dispatch)
        };
        for cb in changed_cbs {
            cb();
        }
        if let Some(dispatch) = outcome.dispatch {
            for cb in dispatch_cbs {
                cb(dispatch.clone());
            }
        }
    }

    fn sync_follow_running_state(&self) {
        let family_running = self.is_current_family_running();
        let dispatch = {
            let mut follow = self.follow.lock().expect("follow");
            let was_running = follow.was_running;
            follow.was_running = family_running;
            if was_running && !family_running {
                follow.controller.on_run_ended()
            } else {
                None
            }
        };
        if let Some(dispatch) = dispatch {
            self.emit_follow_outcome(FollowOutcome {
                mode_changed: false,
                dispatch: Some(dispatch),
            });
        }
    }

    pub fn notify_providers_changed(&self) {
        self.emit_models_changed();
    }

    pub fn notify_setting_changed(&self, id: &str) {
        if id == setting_ids::AI_AGENT_MODELS {
            return;
        }
        if id.starts_with("ai.agent.") {
            self.emit_settings_changed();
        }
        if id.starts_with("ai.") {
            self.emit_models_changed();
        }
    }

    pub fn on(&self) -> bool {
        self.state.lock().expect("agent ctrl").threads.is_some()
    }

    pub fn features(&self) -> &AiFeatures {
        &self.ai
    }

    pub fn engine(&self) -> Option<AgentThreads> {
        self.state.lock().expect("agent ctrl").threads.clone()
    }

    /// A change the agent proposed for an older revision of `document` can't be applied any more.
    pub fn document_changed(&self, document: DocumentId, revision: i64) {
        if let Some(threads) = self.engine() {
            threads.document_changed(document, revision);
        }
    }

    pub fn apply(&self) {
        let want_on = self.ai.on();
        if want_on == self.on() {
            return;
        }
        let mut latest = None;
        {
            let mut st = self.state.lock().expect("agent ctrl");
            for list in st.agent_models.values_mut() {
                list.loading = false;
                list.asked = false;
            }
            if !want_on {
                st.threads = None;
                st.attached.clear();
                st.current.clear();
                st.items.clear();
                st.streaming_tail = None;
                st.swarm_projection.clear();
            } else {
                let store = st.store_dir.as_ref().map(ThreadRepository::open);
                let wiring = self.build_wiring();
                let threads = AgentThreads::new(wiring, store);

                let ctrl_tc = self.downgrade();
                threads.on_thread_changed(Arc::new(move |id| {
                    let Some(c) = ctrl_tc.upgrade() else {
                        return;
                    };
                    let is_current = c.state.lock().expect("agent ctrl").current == id;
                    if is_current {
                        c.refresh_thread();
                    }
                    c.sync_follow_running_state();
                    c.emit_threads_changed();
                }));

                let ctrl_focus = self.downgrade();
                threads.on_ui_focus(Arc::new(move |session, hint| {
                    if let Some(c) = ctrl_focus.upgrade() {
                        c.submit_session_ui_focus_hint(session, hint);
                    }
                }));

                let ctrl_sc = self.downgrade();
                threads.on_stream_chunk(Arc::new(move |id| {
                    let Some(c) = ctrl_sc.upgrade() else {
                        return;
                    };
                    let is_current = c.state.lock().expect("agent ctrl").current == id;
                    if is_current {
                        c.refresh_streaming_tail(id);
                    }
                }));

                let ctrl_tsc = self.downgrade();
                threads.on_threads_changed(Arc::new(move || {
                    let Some(c) = ctrl_tsc.upgrade() else {
                        return;
                    };
                    let current_gone = {
                        let st = c.state.lock().expect("agent ctrl");
                        !st.current.is_empty()
                            && st
                                .threads
                                .as_ref()
                                .is_none_or(|t| t.thread(&st.current).is_none())
                    };
                    if current_gone {
                        c.select(String::new());
                    }
                    c.emit_threads_changed();
                }));

                let ctrl_ask = self.downgrade();
                threads.on_asked(Arc::new(move |ask_id| {
                    let Some(c) = ctrl_ask.upgrade() else {
                        return;
                    };
                    let thread_id = c
                        .engine()
                        .and_then(|t| t.asks().get(&ask_id).map(|a| a.thread.clone()))
                        .unwrap_or_default();
                    let cbs = c
                        .state
                        .lock()
                        .expect("agent ctrl")
                        .callbacks
                        .on_asked
                        .clone();
                    for cb in cbs {
                        cb(&thread_id);
                    }
                }));

                let ctrl_sum = self.downgrade();
                threads.on_summarised(Arc::new(move |_old_id, new_id| {
                    if let Some(c) = ctrl_sum.upgrade() {
                        c.select(new_id.to_owned());
                    }
                }));

                let ctrl_swarm = self.downgrade();
                threads.on_swarm_event(Arc::new(move |params| {
                    if let Some(c) = ctrl_swarm.upgrade() {
                        c.handle_swarm_notification(params);
                    }
                }));

                let ctrl_lost = self.downgrade();
                threads.on_swarms_lost(Arc::new(move || {
                    if let Some(c) = ctrl_lost.upgrade() {
                        c.forget_swarms();
                    }
                }));

                latest = threads.threads().first().map(|t| t.id.clone());
                st.threads = Some(threads);
            }
        }
        if !want_on {
            self.disable_follow();
        }
        if let Some(id) = latest {
            self.select(id);
        }
        self.emit_switched();
        self.emit_models_changed();
        self.emit_threads_changed();
        self.emit_current_changed();
        self.emit_thread_changed();
    }

    pub fn ready(&self) -> bool {
        let any_model = self.ai.providers().is_some_and(|p| {
            p.lock()
                .expect("providers")
                .config()
                .providers
                .iter()
                .any(|pr| !pr.models.is_empty())
        });
        any_model || self.found_agent().is_some()
    }

    pub fn active_project(&self) -> String {
        self.host.project_folder().unwrap_or_default()
    }

    pub fn thread_attention_counts(&self) -> (usize, usize) {
        self.engine()
            .map_or((0, 0), |threads| threads.attention_counts())
    }

    pub fn needs_approval_count(&self) -> usize {
        self.thread_attention_counts().0
    }

    pub fn running_count(&self) -> usize {
        self.thread_attention_counts().1
    }

    pub fn threads(&self) -> Vec<ThreadListItem> {
        let Some(threads) = self.engine() else {
            return Vec::new();
        };
        let active_project = self.host.project_folder().unwrap_or_default();
        let asks = threads.asks();
        let mut all: Vec<AgentThread> = threads
            .threads()
            .into_iter()
            .filter(|t| t.task.is_none())
            .collect();
        all.sort_by(|a, b| {
            let a_in = !active_project.is_empty() && a.project == active_project;
            let b_in = !active_project.is_empty() && b.project == active_project;
            b_in.cmp(&a_in)
                .then_with(|| b.pinned.cmp(&a.pinned))
                .then_with(|| b.updated.cmp(&a.updated))
                .then_with(|| a.id.cmp(&b.id))
        });
        all.into_iter()
            .map(|t| {
                let needs_approval = asks.values().any(|ask| {
                    ask.thread == t.id
                        || threads
                            .thread(&ask.thread)
                            .and_then(|child| child.task)
                            .is_some_and(|task| task.parent == t.id)
                });
                let state = if threads.running(&t.id) {
                    "running"
                } else if t.cap > 0.0 && t.cost >= t.cap {
                    "cap"
                } else {
                    ""
                };
                let model = threads
                    .model_of(&t)
                    .map(|m| self.model_text_of(&m))
                    .unwrap_or_default();
                let in_active_project = !active_project.is_empty() && t.project == active_project;
                let turn_count = t.turn_count();
                let preview = t.effective_preview();
                ThreadListItem {
                    id: t.id,
                    title: t.title,
                    files: t.files,
                    model,
                    cost: t.cost,
                    cost_unknown: t.cost_unknown,
                    state: state.to_owned(),
                    needs_approval,
                    updated_ms: t.updated,
                    project: t.project,
                    in_active_project,
                    pinned: t.pinned,
                    archived: t.archived,
                    unread: t.unread,
                    group_id: t.group_id,
                    kind: t.kind,
                    workflow_mode: t.workflow_mode,
                    parent_id: t.parent_id,
                    forked_from_turn: t.forked_from_turn,
                    preview,
                    turn_count,
                    swarm_workers: t.swarm_workers,
                }
            })
            .collect()
    }

    pub fn current(&self) -> String {
        self.state.lock().expect("agent ctrl").current.clone()
    }

    pub fn items(&self) -> Vec<Value> {
        self.state.lock().expect("agent ctrl").items.clone()
    }

    pub fn streaming_tail(&self) -> Option<StreamingTail> {
        self.state
            .lock()
            .expect("agent ctrl")
            .streaming_tail
            .clone()
    }

    pub fn thread(&self) -> Option<OpenThreadView> {
        let threads = self.engine()?;
        let current = self.current();
        if current.is_empty() {
            return None;
        }
        let t = threads.thread(&current)?;
        let model_ref = threads.model_of(&t);
        let model = model_ref.as_ref().map(model_value).unwrap_or_default();
        let model_text = model_ref
            .as_ref()
            .map(|r| self.model_text_of(r))
            .unwrap_or_default();
        let external = model_ref.as_ref().and_then(external_agent_of).is_some();
        let model_capabilities = model_ref
            .as_ref()
            .map(|r| self.capabilities_for_ref(r))
            .unwrap_or_default();
        let supports_effort = model_ref
            .as_ref()
            .is_some_and(|r| supports_reasoning_effort(r, model_capabilities));
        let compact_window = self
            .ai
            .providers()
            .map(|p| {
                let g = p.lock().expect("providers");
                model_ref
                    .as_ref()
                    .map_or(0, |r| context_window_of(Some(g.config()), r))
            })
            .unwrap_or(0);
        let context_window = compact_window;
        let attached = {
            let st = self.state.lock().expect("agent ctrl");
            st.attached
                .get(&current)
                .map(|ids| {
                    ids.iter()
                        .filter_map(|&id| {
                            self.host
                                .document_title(id)
                                .map(|title| AttachedDoc { id, title })
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let child = t.task.as_ref().map(|task| {
            let parent_title = threads
                .thread(&task.parent)
                .map(|p| p.title)
                .unwrap_or_default();
            ChildThreadMeta {
                parent: task.parent.clone(),
                parent_title,
                target: task.target.clone(),
                status: task_status_id(task.status).to_owned(),
                document: task.document_title.clone(),
                lines: task.lines.clone(),
            }
        });
        let project_instructions = self.project_instructions_file(&t).is_some();
        let preview = t.effective_preview();
        let queued = t
            .queued_messages
            .first()
            .map(|m| m.text.clone())
            .unwrap_or_default();

        Some(OpenThreadView {
            id: t.id.clone(),
            child,
            title: t.title.clone(),
            mode: agent_mode_id(t.mode).to_owned(),
            running: threads.running(&t.id),
            compacting: threads.compacting(&t.id),
            external,
            queued,
            queued_messages: t.queued_messages,
            cost: t.cost,
            cap: t.cap,
            cost_unknown: t.cost_unknown,
            context_tokens: t.context_tokens,
            context_window,
            compact_window,
            model,
            model_text,
            attached,
            project_instructions,
            pinned: t.pinned,
            archived: t.archived,
            unread: t.unread,
            group_id: t.group_id,
            kind: t.kind,
            workflow_mode: t.workflow_mode,
            reasoning_effort: t.reasoning_effort,
            supports_reasoning_effort: supports_effort,
            model_capabilities,
            parent_id: t.parent_id,
            forked_from_turn: t.forked_from_turn,
            preview,
            swarm_workers: t.swarm_workers,
        })
    }

    pub fn models(&self) -> Vec<AgentModelOption> {
        let mut out = Vec::new();
        let offered = self.ai.offered_agents();
        for agent in BUILTIN_AGENTS {
            if offered.iter().any(|a| a == agent.program) {
                out.push(AgentModelOption {
                    value: model_value(&builtin_ref(agent.program)),
                    text: agent.name.to_owned(),
                    provider: String::new(),
                    agent: agent.program.to_owned(),
                });
            }
        }
        for acp in self.ai.acp_agents() {
            out.push(AgentModelOption {
                value: model_value(&acp_ref(&acp)),
                text: acp.name.clone(),
                provider: String::new(),
                agent: format!("acp:{}", acp.id),
            });
        }
        if let Some(providers) = self.ai.providers() {
            let guard = providers.lock().expect("providers");
            for p in &guard.config().providers {
                for m in &p.models {
                    out.push(AgentModelOption {
                        value: model_value(&ModelRef::new(&p.id, &m.id)),
                        text: if m.name.is_empty() {
                            m.id.clone()
                        } else {
                            m.name.clone()
                        },
                        provider: p.name.clone(),
                        agent: String::new(),
                    });
                }
            }
        }
        out
    }

    pub fn agents(&self) -> Vec<AgentModelOption> {
        self.models()
            .into_iter()
            .filter(|m| !m.agent.is_empty())
            .collect()
    }

    pub fn agent_models(&self, agent: &str) -> AgentModelsSnapshot {
        let st = self.state.lock().expect("agent ctrl");
        let Some(list) = st.agent_models.get(agent) else {
            return AgentModelsSnapshot::default();
        };
        let provider = format!("{AGENT_PROVIDER_PREFIX}{agent}");
        AgentModelsSnapshot {
            loading: list.loading,
            models: list
                .models
                .iter()
                .map(|(id, name)| (model_value(&ModelRef::new(&provider, id)), name.clone()))
                .collect(),
        }
    }

    pub fn agent_models_revision(&self) -> usize {
        self.state.lock().expect("agent ctrl").agent_models_revision
    }

    pub fn agent_models_loading(&self) -> bool {
        self.state
            .lock()
            .expect("agent ctrl")
            .agent_models
            .values()
            .any(|l| l.loading)
    }

    pub fn load_agent_models(&self, agent: &str) {
        let Some(threads) = self.engine() else {
            return;
        };
        if !self.agent_found(agent) {
            return;
        }
        let key = agent.to_owned();
        {
            let mut st = self.state.lock().expect("agent ctrl");
            let entry = st.agent_models.entry(key.clone()).or_default();
            if entry.asked {
                return;
            }
            entry.asked = true;
            entry.loading = true;
            entry.failure = None;
            st.agent_models_revision += 1;
        }
        self.emit_agent_models_changed();

        let ctrl_weak = self.downgrade();
        let key_cb = key.clone();
        threads.list_agent_models(&key, 30_000, move |res: AgentModelsResult| {
            let Some(ctrl) = ctrl_weak.upgrade() else {
                return;
            };
            let save_needed = {
                let mut st = ctrl.state.lock().expect("agent ctrl");
                let entry = st.agent_models.entry(key_cb.clone()).or_default();
                entry.loading = false;
                let ok = match res {
                    Ok(models) => {
                        entry.models = models
                            .into_iter()
                            .map(|m| {
                                let name = if m.name.is_empty() {
                                    m.id.clone()
                                } else {
                                    m.name
                                };
                                (m.id, name)
                            })
                            .collect();
                        true
                    }
                    Err(err) => {
                        entry.failure = Some(err);
                        false
                    }
                };
                st.agent_models_revision += 1;
                ok
            };
            if save_needed {
                ctrl.save_agent_models();
            }
            ctrl.emit_agent_models_changed();
            ctrl.emit_thread_changed();
        });
    }

    pub fn retry_agent_models(&self, agent: &str) {
        {
            let mut st = self.state.lock().expect("agent ctrl");
            if let Some(entry) = st.agent_models.get_mut(agent)
                && !entry.loading
            {
                entry.asked = false;
            }
        }
        self.load_agent_models(agent);
    }

    pub fn picker_items(
        &self,
        current: &str,
        filter: &str,
        texts: ModelPickerTexts,
        words: AgentPickerWords<'_>,
    ) -> Vec<ModelPickerItem> {
        let recent = self
            .settings
            .lock()
            .expect("settings")
            .list(setting_ids::AI_MODELS_RECENT);
        let mut request = ModelPickerRequest {
            texts,
            recent,
            current: current.to_owned(),
            filter: filter.to_owned(),
            settings_row: true,
            ..ModelPickerRequest::default()
        };
        let offered = self.ai.offered_agents();
        let st = self.state.lock().expect("agent ctrl");
        let push_agent_group =
            |groups: &mut Vec<ModelPickerGroup>, key: &str, name: &str, r: ModelRef| {
                let default_caps = infer_capabilities_for_model(
                    key,
                    Capabilities {
                        tools: true,
                        vision: matches!(key, "claude" | "codex"),
                        reasoning: matches!(key, "claude" | "codex"),
                        ..Capabilities::default()
                    },
                );
                let default_effort = supports_reasoning_effort(&r, default_caps);
                let mut group = ModelPickerGroup {
                    name: name.to_owned(),
                    key: key.to_owned(),
                    agent_default: Some(ModelPickerModel {
                        value: model_value(&r),
                        name: name.to_owned(),
                        id: String::new(),
                        source: name.to_owned(),
                        capabilities: default_caps,
                        context_tokens: None,
                        supports_effort: default_effort,
                    }),
                    models: Vec::new(),
                    blocked_by: String::new(),
                    blocked_row: String::new(),
                    loading: false,
                    failure: None,
                };
                if key == "codex" && self.host.codex_signed_out() {
                    group.blocked_by = words(AgentPickerText::SignInWith("ChatGPT"));
                    group.blocked_row = format!("ai.agent.{key}");
                }
                if let Some(list) = st.agent_models.get(key) {
                    for (id, text) in &list.models {
                        let mref = ModelRef::new(&r.provider_id, id);
                        let caps = infer_capabilities_for_model(
                            id,
                            Capabilities {
                                tools: true,
                                vision: default_caps.vision,
                                ..Capabilities::default()
                            },
                        );
                        let effort = supports_reasoning_effort(&mref, caps);
                        group.models.push(ModelPickerModel {
                            value: model_value(&mref),
                            name: text.clone(),
                            id: id.clone(),
                            source: format!("{name} · {text}"),
                            capabilities: caps,
                            context_tokens: None,
                            supports_effort: effort,
                        });
                    }
                    group.loading = list.loading;
                    group.failure = list.failure.as_ref().map(|f| failure_text(f, words));
                }
                groups.push(group);
            };

        for agent in BUILTIN_AGENTS {
            if offered.iter().any(|a| a == agent.program) {
                push_agent_group(
                    &mut request.groups,
                    agent.program,
                    agent.name,
                    builtin_ref(agent.program),
                );
            }
        }
        for acp in self.ai.acp_agents() {
            let key = format!("acp:{}", acp.id);
            push_agent_group(&mut request.groups, &key, &acp.name, acp_ref(&acp));
        }
        drop(st);

        if let Some(providers) = self.ai.providers() {
            let configured = providers.lock().expect("providers").config().clone();
            for p in &configured.providers {
                let mut group = ModelPickerGroup {
                    name: p.name.clone(),
                    key: p.id.clone(),
                    agent_default: None,
                    models: p
                        .models
                        .iter()
                        .map(|m| {
                            let label = if m.name.is_empty() {
                                m.id.clone()
                            } else {
                                m.name.clone()
                            };
                            let mref = ModelRef::new(&p.id, &m.id);
                            let capabilities = effective_capabilities_of(p, &m.id);
                            let supports_effort = supports_reasoning_effort(&mref, capabilities);
                            ModelPickerModel {
                                value: model_value(&mref),
                                name: label,
                                id: m.id.clone(),
                                source: p.name.clone(),
                                capabilities,
                                context_tokens: m.context_tokens,
                                supports_effort,
                            }
                        })
                        .collect(),
                    ..ModelPickerGroup::default()
                };
                if p.needs_key && self.host.lacks_key(&p.id) {
                    group.blocked_by = words(if p.preset == Preset::OpenRouter {
                        AgentPickerText::SignInWith(&p.name)
                    } else {
                        AgentPickerText::AddKeyFor(&p.name)
                    });
                    group.blocked_row = format!("ai.provider.{}", p.id);
                }
                if !group.models.is_empty() {
                    request.groups.push(std::mem::take(&mut group));
                }
            }
        }
        model_picker_items(&request)
    }

    pub fn default_model(&self) -> String {
        self.default_ref()
            .as_ref()
            .map(model_value)
            .unwrap_or_default()
    }

    pub fn default_model_text(&self) -> String {
        self.default_ref()
            .as_ref()
            .map(|r| self.model_text_of(r))
            .unwrap_or_default()
    }

    pub fn attachable(&self) -> Vec<AttachedDoc> {
        let target = self.host.editing_target();
        self.host
            .all_tabs()
            .into_iter()
            .filter(|&id| Some(id) != target)
            .filter_map(|id| {
                self.host
                    .document_title(id)
                    .map(|title| AttachedDoc { id, title })
            })
            .collect()
    }

    pub fn active_title(&self) -> String {
        self.host
            .editing_target()
            .and_then(|id| self.host.document_title(id))
            .unwrap_or_default()
    }

    pub fn cost_meter(&self) -> bool {
        self.settings
            .lock()
            .expect("settings")
            .boolean(setting_ids::AI_AGENT_COST_METER)
    }

    pub fn auto_compact(&self) -> bool {
        self.settings
            .lock()
            .expect("settings")
            .boolean(setting_ids::AI_AGENT_AUTO_COMPACT)
    }

    pub fn full_access_warned(&self) -> bool {
        self.settings
            .lock()
            .expect("settings")
            .boolean(setting_ids::AI_AGENT_FULL_ACCESS_WARNED)
    }

    pub fn set_full_access_warned(&self) {
        let _ = self
            .settings
            .lock()
            .expect("settings")
            .set(setting_ids::AI_AGENT_FULL_ACCESS_WARNED, true);
        self.emit_settings_changed();
    }

    pub fn spent_today(&self) -> f64 {
        self.engine().map_or(0.0, |t| t.spent_today())
    }

    pub fn spend(&self, dollars: f64) {
        if dollars <= 0.0 {
            return;
        }
        if let Some(threads) = self.engine() {
            threads.spend(dollars);
            self.emit_thread_changed();
        }
    }

    pub fn daily_cap(&self) -> f64 {
        cents_setting(&self.settings, setting_ids::AI_AGENT_DAILY_CAP_CENTS)
    }

    pub fn thread_cap(&self) -> f64 {
        cents_setting(&self.settings, setting_ids::AI_AGENT_THREAD_CAP_CENTS)
    }

    pub fn running(&self) -> bool {
        self.engine()
            .is_some_and(|t| t.threads().iter().any(|th| t.running(&th.id)))
    }

    pub fn refreshed(&self) {
        self.emit_thread_changed();
    }

    pub fn project_changed(&self) {
        let project_root = self
            .host
            .project_folder()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        {
            let mut st = self.state.lock().expect("agent ctrl");
            st.workflows.set_project_root(project_root);
        }
        self.emit_workflows_changed();
        self.emit_threads_changed();
        self.emit_thread_changed();
    }

    pub fn workflow_templates(&self) -> Vec<WorkflowTemplate> {
        self.state
            .lock()
            .expect("agent ctrl")
            .workflows
            .templates()
            .to_vec()
    }

    pub fn workflow_template(&self, id: &str) -> Option<WorkflowTemplate> {
        self.state
            .lock()
            .expect("agent ctrl")
            .workflows
            .get(id)
            .cloned()
    }

    pub fn has_user_workflow_scope(&self) -> bool {
        self.user_folder.is_some()
    }

    pub fn has_project_workflow_scope(&self) -> bool {
        self.host
            .project_folder()
            .is_some_and(|p| !p.trim().is_empty())
    }

    pub fn reload_workflow_templates(&self) {
        let project_root = self
            .host
            .project_folder()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from);
        {
            let mut st = self.state.lock().expect("agent ctrl");
            st.workflows
                .set_roots(self.user_folder.clone(), project_root);
        }
        self.emit_workflows_changed();
    }

    pub fn create_workflow_template(
        &self,
        scope: WorkflowScope,
        template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        let saved = self
            .state
            .lock()
            .expect("agent ctrl")
            .workflows
            .create(scope, template)?;
        self.emit_workflows_changed();
        Ok(saved)
    }

    pub fn save_workflow_template(
        &self,
        scope: WorkflowScope,
        template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        let saved = self
            .state
            .lock()
            .expect("agent ctrl")
            .workflows
            .save(scope, template)?;
        self.emit_workflows_changed();
        Ok(saved)
    }

    pub fn update_workflow_template(
        &self,
        old_scope: WorkflowScope,
        old_id: &str,
        new_scope: WorkflowScope,
        template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        let saved = self
            .state
            .lock()
            .expect("agent ctrl")
            .workflows
            .update(old_scope, old_id, new_scope, template)?;
        self.emit_workflows_changed();
        Ok(saved)
    }

    fn resolve_agent_value(&self, value: &str) -> Option<String> {
        let acp_agents = self.ai.acp_agents();
        BUILTIN_AGENTS
            .iter()
            .map(|agent| builtin_ref(agent.program))
            .chain(acp_agents.iter().map(acp_ref))
            .find_map(|agent| {
                let rest = value.strip_prefix(agent.provider_id.as_str())?;
                if !rest.is_empty() && !rest.starts_with(['/', '\t']) {
                    return None;
                }
                let model = rest.get(1..).unwrap_or_default().trim();
                Some(model_value(&ModelRef::new(agent.provider_id, model)))
            })
    }

    pub fn resolve_model_value(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(agent) = self.resolve_agent_value(trimmed) {
            return Some(agent);
        }
        if let Some((p, m)) = trimmed.split_once('\t') {
            if !p.is_empty() && !m.is_empty() {
                return Some(trimmed.to_owned());
            }
            return None;
        }
        let providers = self.ai.providers()?;
        let guard = providers.lock().ok()?;
        let cfg = guard.config();
        if let Some((prefix, model_part)) =
            trimmed.split_once('/').or_else(|| trimmed.split_once(':'))
            && !prefix.is_empty()
            && !model_part.is_empty()
        {
            for provider in &cfg.providers {
                if provider.id.eq_ignore_ascii_case(prefix)
                    || provider.name.eq_ignore_ascii_case(prefix)
                {
                    if let Some(found) = provider.models.iter().find(|m| {
                        m.id.eq_ignore_ascii_case(model_part)
                            || m.name.eq_ignore_ascii_case(model_part)
                    }) {
                        return Some(model_value(&ModelRef::new(&provider.id, &found.id)));
                    }
                    return Some(model_value(&ModelRef::new(&provider.id, model_part)));
                }
            }
        }
        for provider in &cfg.providers {
            if let Some(found) = provider.models.iter().find(|m| {
                m.id.eq_ignore_ascii_case(trimmed) || m.name.eq_ignore_ascii_case(trimmed)
            }) {
                return Some(model_value(&ModelRef::new(&provider.id, &found.id)));
            }
        }
        None
    }

    pub fn duplicate_workflow_template(
        &self,
        source_id: &str,
        target_scope: WorkflowScope,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        let copy = self
            .state
            .lock()
            .expect("agent ctrl")
            .workflows
            .duplicate(source_id, target_scope)?;
        self.emit_workflows_changed();
        Ok(copy)
    }

    pub fn delete_workflow_template(
        &self,
        scope: WorkflowScope,
        id: &str,
    ) -> Result<(), WorkflowStoreError> {
        self.state
            .lock()
            .expect("agent ctrl")
            .workflows
            .delete(scope, id)?;
        self.emit_workflows_changed();
        Ok(())
    }

    pub fn launch_workflow_template(
        &self,
        id: &str,
        mut extra_attachments: Vec<ContextAttachment>,
        new_thread: bool,
    ) -> Result<String, String> {
        let template = self
            .workflow_template(id)
            .ok_or_else(|| format!("workflow template not found: {id}"))?;
        let threads = self
            .engine()
            .ok_or_else(|| "agent engine unavailable".to_owned())?;
        let current = self.current();
        let thread_id = if new_thread || current.is_empty() || threads.thread(&current).is_none() {
            self.new_thread()
                .ok_or_else(|| "agent engine unavailable".to_owned())?
        } else {
            current
        };
        self.set_workflow_mode(&thread_id, template.workflow_mode);
        if let Some(model) = template.preferred_model.as_deref()
            && let Some(resolved) = self.resolve_model_value(model)
        {
            self.set_model(&resolved);
        }

        let mut next_att_id = extra_attachments
            .iter()
            .map(|a| a.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let mut skill_names: Vec<String> = template.skill_refs.clone();
        if let Some(preset) = &template.swarm_preset
            && !skill_names.iter().any(|s| s == preset)
        {
            skill_names.push(preset.clone());
        }
        for skill in skill_names {
            let candidate = MentionCandidate {
                id: format!("skill:{skill}"),
                kind: MentionKind::Skill,
                token: format!("@skill {skill}"),
                argument: skill.clone(),
                detail: skill,
                estimated_tokens: MentionKind::Skill.default_estimated_tokens(),
                document_id: self.host.editing_target(),
                thread_id: None,
            };
            extra_attachments.push(self.resolve_mention(&candidate, next_att_id));
            next_att_id = next_att_id.saturating_add(1);
        }

        let prompt = if let Some(preset) = &template.swarm_preset {
            format!(
                "[workflow:{}][swarm:{}]\n{}",
                template.id, preset, template.prompt_template
            )
        } else {
            template.prompt_template
        };
        self.send_with_attachments(&prompt, extra_attachments, QueuedMessageMode::Queue);
        Ok(thread_id)
    }

    pub fn dispatch_quick_action(&self, req: QuickActionDispatch) -> Result<String, String> {
        let instruction = if req.custom_instruction.trim().is_empty() {
            req.preset.default_prompt().to_owned()
        } else {
            req.custom_instruction.trim().to_owned()
        };
        if instruction.is_empty() {
            return Err("empty quick action instruction".to_owned());
        }

        let threads = self
            .engine()
            .ok_or_else(|| "agent engine unavailable".to_owned())?;
        let current = self.current();
        let thread_id =
            if req.new_side_thread || current.is_empty() || threads.thread(&current).is_none() {
                self.new_thread()
                    .ok_or_else(|| "agent engine unavailable".to_owned())?
            } else {
                current
            };
        if let Some(mode) = req.preset.workflow_mode() {
            self.set_workflow_mode(&thread_id, mode);
        }

        let active_doc = req.document_id.or_else(|| self.host.editing_target());
        let mut attachments = Vec::new();
        let mut next_id = 1u64;

        let mut line_ids = req.selected_line_ids.clone();
        let mut serialized = String::new();
        if !line_ids.is_empty() {
            if let (Some(api), Some(doc_id)) = (self.host.api(), active_doc)
                && let Ok(val) = api.call(
                    &self.mention_caller(),
                    "lines.get",
                    json!({
                        "document": doc_id,
                        "ids": line_ids,
                        "fields": ["start", "end", "style", "actor", "text"],
                    }),
                )
                && let Some(arr) = val.get("lines").and_then(Value::as_array)
                && !arr.is_empty()
            {
                let lines: Vec<String> = arr
                    .iter()
                    .map(|l| {
                        let lid = l.get("id").and_then(Value::as_i64).unwrap_or(0);
                        let text = l.get("text").and_then(Value::as_str).unwrap_or("");
                        format!("#{lid}: {text}")
                    })
                    .collect();
                serialized = clipped_text(&lines.join("\n"));
            }
            if serialized.is_empty() && !req.selected_lines_preview.is_empty() {
                let lines: Vec<String> = req
                    .selected_lines_preview
                    .iter()
                    .map(|(lid, text)| format!("#{lid}: {text}"))
                    .collect();
                serialized = clipped_text(&lines.join("\n"));
            }
            let label = format!("@selection ({})", line_ids.len());
            let estimated_tokens = estimate_text_tokens(&serialized)
                .max(MentionKind::Selection.default_estimated_tokens());
            attachments.push(ContextAttachment {
                id: next_id,
                kind: MentionKind::Selection,
                label,
                estimated_tokens,
                payload: ContextPayload::Selection {
                    document_id: active_doc,
                    line_ids: std::mem::take(&mut line_ids),
                    serialized,
                },
            });
            next_id = next_id.saturating_add(1);
        } else {
            let sel_candidate = MentionCandidate {
                id: "kind:selection".to_owned(),
                kind: MentionKind::Selection,
                token: "@selection".to_owned(),
                argument: String::new(),
                detail: String::new(),
                estimated_tokens: MentionKind::Selection.default_estimated_tokens(),
                document_id: active_doc,
                thread_id: None,
            };
            let resolved = self.resolve_mention(&sel_candidate, next_id);
            if matches!(
                &resolved.payload,
                ContextPayload::Selection { line_ids, .. } if !line_ids.is_empty()
            ) {
                attachments.push(resolved);
                next_id = next_id.saturating_add(1);
            }
        }

        let playhead_ms = req.playhead_ms.or_else(|| {
            let api = self.host.api()?;
            let (_, ms) = Self::current_video_frame_and_time(api.as_ref(), &self.mention_caller());
            ms
        });
        if let Some(ms) = playhead_ms {
            let timecode = format_timecode_ms(ms);
            attachments.push(ContextAttachment {
                id: next_id,
                kind: MentionKind::Frame,
                label: format!("@frame {timecode}"),
                estimated_tokens: MentionKind::Frame.default_estimated_tokens(),
                payload: ContextPayload::Frame {
                    time_ms: Some(ms),
                    timecode,
                    with_subs: true,
                    width: 0,
                    height: 0,
                    media_type: None,
                    base64: None,
                },
            });
        }

        self.send_with_attachments(&instruction, attachments, QueuedMessageMode::Queue);
        Ok(thread_id)
    }

    pub fn new_thread(&self) -> Option<String> {
        let threads = self.engine()?;
        let id = threads.create();
        self.fall_back_to_an_agent(&id);
        self.select(id.clone());
        Some(id)
    }

    pub fn open(&self, id: &str) {
        if self.engine().is_some_and(|t| t.thread(id).is_some()) {
            self.select(id.to_owned());
        }
    }

    pub fn rename(&self, id: &str, title: &str) {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(threads) = self.engine() {
            threads.rename(id, trimmed);
        }
    }

    pub fn remove(&self, id: &str) {
        {
            let mut st = self.state.lock().expect("agent ctrl");
            st.attached.remove(id);
        }
        if let Some(threads) = self.engine() {
            threads.remove(id);
        }
    }

    pub fn send(&self, text: &str) {
        self.send_with_attachments(text, Vec::new(), QueuedMessageMode::Queue);
    }

    pub fn send_with_attachments(
        &self,
        text: &str,
        attachments: Vec<ContextAttachment>,
        mode: QueuedMessageMode,
    ) {
        let trimmed = text.trim();
        if trimmed.is_empty() && attachments.is_empty() {
            return;
        }
        let Some(threads) = self.engine() else {
            return;
        };
        let mut current = self.current();
        if current.is_empty() || threads.thread(&current).is_none() {
            if let Some(id) = self.new_thread() {
                current = id;
            } else {
                return;
            }
        }
        self.fall_back_to_an_agent(&current);
        for att in &attachments {
            if let ContextPayload::Tab { document_id, .. } = &att.payload {
                self.attach(*document_id);
            }
        }
        let attached: Vec<DocumentId> = self
            .state
            .lock()
            .expect("agent ctrl")
            .attached
            .get(&current)
            .map(|ids| ids.iter().copied().map(DocumentId).collect())
            .unwrap_or_default();
        threads.set_attached(&current, attached);
        let queued_attachments: Vec<QueuedAttachment> = attachments
            .iter()
            .map(ContextAttachment::to_queued_attachment)
            .collect();
        threads.send_with_attachments(&current, trimmed, queued_attachments, mode);
    }

    pub fn stop(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.stop(&current);
        }
    }

    pub fn stop_child(&self, id: &str) {
        if let Some(threads) = self.engine() {
            threads.stop(id);
        }
    }

    pub fn stop_children(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.stop_children(&current);
        }
    }

    pub fn open_parent(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && let Some(t) = threads.thread(&current)
            && let Some(task) = t.task
        {
            self.select(task.parent);
        }
    }

    pub fn steer(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.steer(&current);
        }
    }

    pub fn steer_queued(&self, message_id: u64) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.steer_queued(&current, Some(message_id));
        }
    }

    pub fn queued_messages(&self) -> Vec<QueuedMessage> {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.queued_messages(&current)
        } else {
            Vec::new()
        }
    }

    pub fn push_queued(
        &self,
        text: &str,
        attachments: Vec<QueuedAttachment>,
        mode: QueuedMessageMode,
    ) -> Option<QueuedMessage> {
        let current = self.current();
        let threads = self.engine()?;
        (!current.is_empty()).then(|| threads.push_queued(&current, text, attachments, mode))?
    }

    pub fn pop_queued(&self) -> Option<QueuedMessage> {
        let current = self.current();
        let threads = self.engine()?;
        (!current.is_empty()).then(|| threads.pop_queued(&current))?
    }

    pub fn remove_queued(&self, message_id: u64) -> Option<QueuedMessage> {
        let current = self.current();
        let threads = self.engine()?;
        (!current.is_empty()).then(|| threads.remove_queued(&current, message_id))?
    }

    pub fn reorder_queued(&self, message_id: u64, to_index: usize) -> bool {
        let current = self.current();
        let Some(threads) = self.engine() else {
            return false;
        };
        !current.is_empty() && threads.reorder_queued(&current, message_id, to_index)
    }

    pub fn set_queued_mode(&self, message_id: u64, mode: QueuedMessageMode) -> bool {
        let current = self.current();
        let Some(threads) = self.engine() else {
            return false;
        };
        !current.is_empty() && threads.set_queued_mode(&current, message_id, mode)
    }

    pub fn clear_queued(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.clear_queued(&current);
        }
    }

    pub fn fork_from_turn(&self, thread_id: &str, turn_index: usize) -> Option<String> {
        let threads = self.engine()?;
        let child_id = threads.fork_from_turn(thread_id, turn_index)?;
        self.select(child_id.clone());
        Some(child_id)
    }

    pub fn rewindable_turns(&self, thread_id: &str) -> Vec<RewindTurnInfo> {
        self.engine()
            .map(|t| t.rewindable_turns(thread_id))
            .unwrap_or_default()
    }

    pub fn turn_info_for_review_turn(
        &self,
        thread_id: &str,
        review_turn: u64,
    ) -> Option<RewindTurnInfo> {
        self.engine()?
            .turn_info_for_review_turn(thread_id, review_turn)
    }

    pub fn latest_rewindable_turn(&self, thread_id: &str) -> Option<RewindTurnInfo> {
        self.engine()?.latest_rewindable_turn(thread_id)
    }

    pub fn rewind_before_turn(
        &self,
        thread_id: &str,
        turn_index: usize,
    ) -> Result<String, RewindError> {
        let Some(threads) = self.engine() else {
            return Err(RewindError::ThreadNotFound);
        };
        threads.rewind_before_turn(thread_id, turn_index)
    }

    pub fn set_pinned(&self, thread_id: &str, pinned: bool) -> bool {
        self.engine()
            .is_some_and(|t| t.set_pinned(thread_id, pinned))
    }

    pub fn set_archived(&self, thread_id: &str, archived: bool) -> bool {
        self.engine()
            .is_some_and(|t| t.set_archived(thread_id, archived))
    }

    pub fn set_unread(&self, thread_id: &str, unread: bool) -> bool {
        self.engine()
            .is_some_and(|t| t.set_unread(thread_id, unread))
    }

    pub fn set_kind(&self, thread_id: &str, kind: ThreadKind) -> bool {
        self.engine().is_some_and(|t| t.set_kind(thread_id, kind))
    }

    pub fn set_workflow_mode(&self, thread_id: &str, workflow_mode: WorkflowMode) -> bool {
        self.engine()
            .is_some_and(|t| t.set_workflow_mode(thread_id, workflow_mode))
    }

    pub fn set_current_workflow_mode(&self, workflow_mode: WorkflowMode) -> bool {
        let Some(threads) = self.engine() else {
            return false;
        };
        let mut current = self.current();
        if current.is_empty() || threads.thread(&current).is_none() {
            let Some(id) = self.new_thread() else {
                return false;
            };
            current = id;
        }
        threads.set_workflow_mode(&current, workflow_mode)
    }

    pub fn set_reasoning_effort(&self, effort: ReasoningEffort) -> bool {
        let Some(threads) = self.engine() else {
            return false;
        };
        let mut current = self.current();
        if current.is_empty() || threads.thread(&current).is_none() {
            let Some(id) = self.new_thread() else {
                return false;
            };
            current = id;
        }
        threads.set_reasoning_effort(&current, effort)
    }

    pub fn capabilities_for_ref(&self, model_ref: &ModelRef) -> Capabilities {
        if let Some(agent) = external_agent_of(model_ref) {
            let base = Capabilities {
                tools: true,
                vision: matches!(agent, "claude" | "codex"),
                reasoning: matches!(agent, "claude" | "codex"),
                ..Capabilities::default()
            };
            return infer_capabilities_for_model(
                if model_ref.model_id.is_empty() {
                    agent
                } else {
                    &model_ref.model_id
                },
                base,
            );
        }
        if let Some(providers) = self.ai.providers() {
            let guard = providers.lock().expect("providers");
            if let Some(provider) = guard.config().provider(&model_ref.provider_id) {
                return effective_capabilities_of(provider, &model_ref.model_id);
            }
        }
        infer_capabilities_for_model(&model_ref.model_id, Capabilities::default())
    }

    pub fn current_model_capabilities(&self) -> Capabilities {
        self.thread()
            .map(|t| t.model_capabilities)
            .or_else(|| {
                self.default_ref()
                    .as_ref()
                    .map(|r| self.capabilities_for_ref(r))
            })
            .unwrap_or_default()
    }

    fn ai_exclude_globs(&self) -> Vec<String> {
        self.settings
            .lock()
            .expect("settings")
            .list(setting_ids::AI_EXCLUDE)
    }

    fn mention_caller(&self) -> ApiCaller {
        let mut caller = ApiCaller::new("agent-panel:mentions", "Agent panel", true);
        caller.skills = true;
        let project = self.active_project();
        if !project.is_empty() {
            caller.project = Some(project);
        }
        caller
    }

    fn honya_user_caller(&self) -> ApiCaller {
        let mut caller = ApiCaller::new("agent-panel:honya-lock", "Agent panel", false);
        let project = self.active_project();
        if !project.is_empty() {
            caller.project = Some(project);
        }
        caller
    }

    pub fn classify_dropped_path(&self, id: u64, path: &Path) -> Option<ContextAttachment> {
        let project = self.active_project();
        let project_root = (!project.is_empty()).then(|| Path::new(project.as_str()));
        let excludes = self.ai_exclude_globs();
        let policy = PathAccessPolicy {
            project_root,
            extra_excludes: &excludes,
            confine_to_project: false,
        };
        classify_dropped_path_with_policy(id, path, &policy)
    }

    fn current_video_frame_and_time(
        api: &dyn AiApiHost,
        caller: &ApiCaller,
    ) -> (Option<u64>, Option<i64>) {
        let frame_shown = api
            .call(caller, "media.active", json!({}))
            .ok()
            .and_then(|v| {
                let video = v.get("video")?;
                video
                    .get("open")
                    .and_then(Value::as_bool)
                    .filter(|&open| open)?;
                video.get("frameShown").and_then(Value::as_u64)
            })
            .or_else(|| {
                api.call(caller, "video.info", json!({}))
                    .ok()
                    .and_then(|v| {
                        v.get("open")
                            .and_then(Value::as_bool)
                            .filter(|&open| open)?;
                        v.get("frameShown").and_then(Value::as_u64)
                    })
            });
        let time_ms = frame_shown.and_then(|frame| {
            api.call(caller, "video.time_of_frame", json!({ "frame": frame }))
                .ok()
                .and_then(|v| v.get("time").and_then(Value::as_i64))
        });
        (frame_shown, time_ms)
    }

    pub fn mention_catalog(&self) -> MentionCatalog {
        let active_document_id = self.host.editing_target();
        let active_document_title = self.active_title();
        let tabs: Vec<MentionTabEntry> = self
            .attachable()
            .into_iter()
            .map(|doc| MentionTabEntry {
                document_id: doc.id,
                title: doc.title,
            })
            .collect();
        let current_id = self.current();
        let threads: Vec<MentionThreadEntry> = self
            .threads()
            .into_iter()
            .filter(|t| t.id != current_id && !t.archived)
            .take(8)
            .map(|t| MentionThreadEntry {
                id: t.id,
                title: t.title,
                preview: t.preview,
            })
            .collect();
        let mut catalog = MentionCatalog {
            active_document_id,
            active_document_title,
            selection_line_count: 0,
            playhead_timecode: String::new(),
            tabs,
            styles: Vec::new(),
            hss_blocks: Vec::new(),
            skills: Vec::new(),
            threads,
            has_glossary: false,
        };
        let project = self.active_project();
        if !project.is_empty() {
            let excludes = self.ai_exclude_globs();
            let policy = PathAccessPolicy {
                project_root: Some(Path::new(&project)),
                extra_excludes: &excludes,
                confine_to_project: true,
            };
            let glossary_path = Path::new(&project).join("GLOSSARY.md");
            catalog.has_glossary = resolve_safe_regular_file(&glossary_path, &policy).is_some();
        }
        let Some(api) = self.host.api() else {
            return catalog;
        };
        let caller = self.mention_caller();
        if let Some(doc_id) = active_document_id {
            if let Ok(sel) = api.call(&caller, "selection.get", json!({ "document": doc_id })) {
                catalog.selection_line_count = sel
                    .get("selected")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
            }
            if let Ok(styles) = api.call(&caller, "styles.list", json!({ "document": doc_id }))
                && let Some(arr) = styles.get("styles").and_then(Value::as_array)
            {
                catalog.styles = arr
                    .iter()
                    .filter_map(|s| {
                        s.as_str()
                            .or_else(|| s.get("name").and_then(Value::as_str))
                            .map(str::to_owned)
                    })
                    .take(24)
                    .collect();
            }
            if let Ok(hss) = api.call(&caller, "hss.inspect", json!({ "document": doc_id })) {
                let mut names = Vec::new();
                if let Some(arr) = hss.get("blocks").and_then(Value::as_array) {
                    for block in arr.iter().take(24) {
                        if let Some(name) = block
                            .get("name")
                            .or_else(|| block.get("id"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            names.push(name.to_owned());
                        }
                    }
                }
                if names.is_empty()
                    && hss.get("isHss").and_then(Value::as_bool).unwrap_or(false)
                    && !catalog.active_document_title.is_empty()
                {
                    names.push(catalog.active_document_title.clone());
                }
                catalog.hss_blocks = names;
            }
        }
        if let (_, Some(ms)) = Self::current_video_frame_and_time(api.as_ref(), &caller) {
            catalog.playhead_timecode = format_timecode_ms(ms);
        }
        if let Ok(skills) = api.call(&caller, "skills.list", json!({}))
            && let Some(arr) = skills.get("skills").and_then(Value::as_array)
        {
            catalog.skills = arr
                .iter()
                .filter_map(|s| {
                    s.get("skill")
                        .and_then(Value::as_str)
                        .or_else(|| s.as_str())
                        .map(str::to_owned)
                })
                .take(24)
                .collect();
        }
        catalog
    }

    pub fn resolve_mention(&self, candidate: &MentionCandidate, next_id: u64) -> ContextAttachment {
        let arg = candidate.argument.trim();
        let active_doc = candidate.document_id.or_else(|| self.host.editing_target());
        let api = self.host.api();
        let caller = self.mention_caller();
        let model_caps = self.current_model_capabilities();

        match candidate.kind {
            MentionKind::Lines => {
                let range_pair = parse_line_range(arg);
                let range_label = match range_pair {
                    Some((a, b)) if a == b => format!("L{a}"),
                    Some((a, b)) => format!("L{a}-{b}"),
                    None if !arg.is_empty() => arg.to_owned(),
                    None => "all".to_owned(),
                };
                let mut line_ids = Vec::new();
                let mut serialized = String::new();
                if let (Some(api), Some(doc_id)) = (&api, active_doc) {
                    const PAGE_SIZE: u64 = 200;
                    const MAX_LINES: u64 = 500;
                    let (mut offset, mut remaining) = match range_pair {
                        Some((start, end)) => (
                            (start - 1).max(0) as u64,
                            ((end - start + 1).max(1) as u64).min(MAX_LINES),
                        ),
                        None => (0, PAGE_SIZE),
                    };
                    let mut out = Vec::new();
                    while remaining > 0 {
                        let page_limit = remaining.min(PAGE_SIZE);
                        let Ok(val) = api.call(
                            &caller,
                            "lines.list",
                            json!({
                                "document": doc_id,
                                "fields": ["start", "end", "style", "actor", "text"],
                                "offset": offset,
                                "limit": page_limit,
                            }),
                        ) else {
                            break;
                        };
                        let Some(arr) = val.get("lines").and_then(Value::as_array) else {
                            break;
                        };
                        if arr.is_empty() {
                            break;
                        }
                        for (idx, line) in arr.iter().enumerate() {
                            let one_based = line
                                .get("row")
                                .and_then(Value::as_i64)
                                .unwrap_or((offset + idx as u64 + 1) as i64);
                            if let Some(lid) = line.get("id").and_then(Value::as_i64) {
                                line_ids.push(lid);
                            }
                            let text = line.get("text").and_then(Value::as_str).unwrap_or("");
                            let style = line.get("style").and_then(Value::as_str).unwrap_or("");
                            out.push(format!("L{one_based} [{style}]: {text}"));
                        }
                        let fetched = arr.len() as u64;
                        offset = offset.saturating_add(fetched);
                        remaining = remaining.saturating_sub(fetched);
                        if fetched < page_limit {
                            break;
                        }
                    }
                    serialized = clipped_text(&out.join("\n"));
                }
                let estimated_tokens = estimate_text_tokens(&serialized)
                    .max(MentionKind::Lines.default_estimated_tokens());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Lines,
                    label: format!("@lines {range_label}"),
                    estimated_tokens,
                    payload: ContextPayload::Lines {
                        document_id: active_doc,
                        range: range_label,
                        line_ids,
                        serialized,
                    },
                }
            }
            MentionKind::Selection => {
                let mut line_ids = Vec::new();
                let mut serialized = String::new();
                if let (Some(api), Some(doc_id)) = (&api, active_doc)
                    && let Ok(sel) =
                        api.call(&caller, "selection.get", json!({ "document": doc_id }))
                    && let Some(ids) = sel.get("selected").and_then(Value::as_array)
                {
                    line_ids = ids.iter().filter_map(Value::as_i64).collect();
                    if !line_ids.is_empty()
                        && let Ok(val) = api.call(
                            &caller,
                            "lines.get",
                            json!({
                                "document": doc_id,
                                "ids": line_ids,
                                "fields": ["style", "actor", "text"],
                            }),
                        )
                        && let Some(arr) = val.get("lines").and_then(Value::as_array)
                    {
                        let lines: Vec<String> = arr
                            .iter()
                            .map(|l| {
                                let lid = l.get("id").and_then(Value::as_i64).unwrap_or(0);
                                let text = l.get("text").and_then(Value::as_str).unwrap_or("");
                                format!("#{lid}: {text}")
                            })
                            .collect();
                        serialized = clipped_text(&lines.join("\n"));
                    }
                }
                let label = if line_ids.is_empty() {
                    "@selection".to_owned()
                } else {
                    format!("@selection ({})", line_ids.len())
                };
                let estimated_tokens = estimate_text_tokens(&serialized)
                    .max(MentionKind::Selection.default_estimated_tokens());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Selection,
                    label,
                    estimated_tokens,
                    payload: ContextPayload::Selection {
                        document_id: active_doc,
                        line_ids,
                        serialized,
                    },
                }
            }
            MentionKind::Style => {
                let style_name = if arg.is_empty() {
                    "Default".to_owned()
                } else {
                    arg.to_owned()
                };
                let mut serialized = String::new();
                if let (Some(api), Some(doc_id)) = (&api, active_doc)
                    && let Ok(val) = api.call(&caller, "styles.list", json!({ "document": doc_id }))
                    && let Some(arr) = val.get("styles").and_then(Value::as_array)
                    && let Some(found) = arr.iter().find(|s| {
                        s.get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|n| n.eq_ignore_ascii_case(&style_name))
                    })
                {
                    serialized =
                        clipped_text(&serde_json::to_string_pretty(found).unwrap_or_default());
                }
                let estimated_tokens = estimate_text_tokens(&serialized)
                    .max(MentionKind::Style.default_estimated_tokens());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Style,
                    label: format!("@style {style_name}"),
                    estimated_tokens,
                    payload: ContextPayload::Style {
                        document_id: active_doc,
                        style_name,
                        serialized,
                    },
                }
            }
            MentionKind::Hss => {
                let name = if arg.is_empty() {
                    "active".to_owned()
                } else {
                    arg.to_owned()
                };
                let mut serialized = String::new();
                if let (Some(api), Some(doc_id)) = (&api, active_doc)
                    && let Ok(val) = api.call(&caller, "hss.inspect", json!({ "document": doc_id }))
                {
                    let matched_block = (!arg.is_empty())
                        .then(|| {
                            val.get("blocks")
                                .and_then(Value::as_array)
                                .and_then(|blocks| {
                                    blocks.iter().find(|b| {
                                        b.get("name")
                                            .or_else(|| b.get("id"))
                                            .and_then(Value::as_str)
                                            .is_some_and(|n| n.eq_ignore_ascii_case(arg))
                                    })
                                })
                        })
                        .flatten();
                    if let Some(block) = matched_block {
                        serialized =
                            clipped_text(&serde_json::to_string_pretty(block).unwrap_or_default());
                    } else if let Some(source) = val.get("source").and_then(Value::as_str) {
                        serialized = clipped_text(source);
                    } else {
                        serialized =
                            clipped_text(&serde_json::to_string_pretty(&val).unwrap_or_default());
                    }
                }
                let estimated_tokens = estimate_text_tokens(&serialized)
                    .max(MentionKind::Hss.default_estimated_tokens());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Hss,
                    label: format!("@hss {name}"),
                    estimated_tokens,
                    payload: ContextPayload::Hss {
                        path: None,
                        name,
                        serialized,
                    },
                }
            }
            MentionKind::Frame => {
                let mut time_ms = parse_timecode_ms(arg);
                let mut width = 0u32;
                let mut height = 0u32;
                let mut media_type = None;
                let mut base64 = None;
                if let Some(api) = &api {
                    let frame_index = if let Some(ms) = time_ms {
                        api.call(&caller, "video.frame_at_time", json!({ "time": ms }))
                            .ok()
                            .and_then(|v| v.get("frame").and_then(Value::as_u64))
                    } else {
                        let (frame_shown, shown_ms) =
                            Self::current_video_frame_and_time(api.as_ref(), &caller);
                        if time_ms.is_none() {
                            time_ms = shown_ms;
                        }
                        frame_shown
                    };
                    let mut frame_params = json!({ "subtitles": true, "maxEdge": 1024 });
                    if let Some(frame) = frame_index
                        && let Some(obj) = frame_params.as_object_mut()
                    {
                        obj.insert("frame".to_owned(), json!(frame));
                    }
                    if let Ok(frame_res) = api.call(&caller, "video.frame", frame_params) {
                        width = frame_res.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                        height =
                            frame_res.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let format = frame_res
                            .get("format")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let data = frame_res.get("data").and_then(Value::as_str).unwrap_or("");
                        if format == "bgra" {
                            if let Some(png_b64) =
                                encode_bgra_base64_as_png_base64(data, width, height)
                            {
                                media_type = Some("image/png".to_owned());
                                base64 = Some(png_b64);
                            }
                        } else if format == "png"
                            && !data.is_empty()
                            && (data.len() as u64) <= (MAX_DROPPED_FILE_BYTES * 4 / 3 + 4)
                        {
                            media_type = Some("image/png".to_owned());
                            base64 = Some(data.to_owned());
                        }
                    }
                }
                let timecode = time_ms
                    .map(format_timecode_ms)
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!arg.is_empty()).then(|| arg.to_owned()))
                    .unwrap_or_else(|| "current".to_owned());
                let estimated_tokens = estimate_image_tokens(width, height);
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Frame,
                    label: format!("@frame {timecode}"),
                    estimated_tokens,
                    payload: ContextPayload::Frame {
                        time_ms,
                        timecode,
                        with_subs: true,
                        width,
                        height,
                        media_type,
                        base64,
                    },
                }
            }
            MentionKind::Video => {
                let range_ms = parse_time_range_ms(arg);
                let (start_ms, end_ms, duration_ms) = match range_ms {
                    Some((s, e)) => (Some(s), Some(e), (e - s).max(1_000)),
                    None => (None, None, 10_000),
                };
                let keyframe_fallback = !model_caps.video;
                let range_text = if !arg.is_empty() {
                    arg.to_owned()
                } else {
                    "clip".to_owned()
                };
                let estimated_tokens = estimate_video_tokens(duration_ms, keyframe_fallback);
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Video,
                    label: format!("@video {range_text}"),
                    estimated_tokens,
                    payload: ContextPayload::VideoClip {
                        start_ms,
                        end_ms,
                        range: range_text,
                        path: None,
                        keyframe_fallback,
                    },
                }
            }
            MentionKind::Audio => {
                let range_ms = parse_time_range_ms(arg);
                let (start_ms, end_ms, duration_ms) = match range_ms {
                    Some((s, e)) => (Some(s), Some(e), (e - s).max(1_000)),
                    None => (None, None, 10_000),
                };
                let range_text = if !arg.is_empty() {
                    arg.to_owned()
                } else {
                    "slice".to_owned()
                };
                let estimated_tokens = estimate_audio_tokens(duration_ms);
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Audio,
                    label: format!("@audio {range_text}"),
                    estimated_tokens,
                    payload: ContextPayload::AudioSlice {
                        start_ms,
                        end_ms,
                        range: range_text,
                        path: None,
                    },
                }
            }
            MentionKind::Glossary => {
                let project = self.active_project();
                let mut serialized = String::new();
                let mut locked_terms = 0;
                if !project.is_empty() {
                    let excludes = self.ai_exclude_globs();
                    let policy = PathAccessPolicy {
                        project_root: Some(Path::new(&project)),
                        extra_excludes: &excludes,
                        confine_to_project: true,
                    };
                    let path = Path::new(&project).join("GLOSSARY.md");
                    if let Some((_, bytes)) =
                        read_safe_regular_file(&path, &policy, MAX_DROPPED_FILE_BYTES)
                        && let Some(content) = decoded_text(bytes)
                    {
                        serialized = clipped_text(&content);
                        locked_terms = count_locked_terms(&content);
                    }
                }
                let estimated_tokens = estimate_text_tokens(&serialized)
                    .max(MentionKind::Glossary.default_estimated_tokens());
                let label = if locked_terms > 0 {
                    format!("@glossary ({locked_terms})")
                } else {
                    "@glossary".to_owned()
                };
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Glossary,
                    label,
                    estimated_tokens,
                    payload: ContextPayload::Glossary {
                        project,
                        locked_terms,
                        serialized,
                    },
                }
            }
            MentionKind::Skill => {
                let name = if arg.is_empty() {
                    "skill".to_owned()
                } else {
                    arg.to_owned()
                };
                let mut body = String::new();
                if let Some(api) = &api
                    && let Ok(val) = api.call(
                        &caller,
                        "skills.read",
                        json!({ "skill": name, "file": "SKILL.md" }),
                    )
                    && let Some(text) = val.get("data").and_then(Value::as_str)
                {
                    body = clipped_text(text);
                }
                let estimated_tokens =
                    estimate_text_tokens(&body).max(MentionKind::Skill.default_estimated_tokens());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Skill,
                    label: format!("@skill {name}"),
                    estimated_tokens,
                    payload: ContextPayload::Skill {
                        name,
                        path: None,
                        body,
                    },
                }
            }
            MentionKind::Thread => {
                let thread_id = candidate.thread_id.clone().unwrap_or_default();
                let (title, summary) = self
                    .engine()
                    .and_then(|threads| threads.thread(&thread_id))
                    .map(|t| (t.title.clone(), t.effective_preview()))
                    .unwrap_or_else(|| {
                        (
                            if arg.is_empty() {
                                "thread".to_owned()
                            } else {
                                arg.to_owned()
                            },
                            String::new(),
                        )
                    });
                let estimated_tokens = estimate_text_tokens(&summary)
                    .max(MentionKind::Thread.default_estimated_tokens());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Thread,
                    label: format!("@thread {title}"),
                    estimated_tokens,
                    payload: ContextPayload::ThreadRef {
                        thread_id,
                        title,
                        summary,
                    },
                }
            }
            MentionKind::Tab => {
                let doc_id = candidate.document_id.or(active_doc).unwrap_or(0);
                let title = self
                    .host
                    .document_title(doc_id)
                    .or_else(|| (!arg.is_empty()).then(|| arg.to_owned()))
                    .unwrap_or_else(|| self.active_title());
                ContextAttachment {
                    id: next_id,
                    kind: MentionKind::Tab,
                    label: format!("@tab {title}"),
                    estimated_tokens: MentionKind::Tab.default_estimated_tokens(),
                    payload: ContextPayload::Tab {
                        document_id: doc_id,
                        title,
                    },
                }
            }
            MentionKind::Image => ContextAttachment {
                id: next_id,
                kind: MentionKind::Image,
                label: "@image".to_owned(),
                estimated_tokens: MentionKind::Image.default_estimated_tokens(),
                payload: ContextPayload::Image {
                    name: "image.png".to_owned(),
                    media_type: "image/png".to_owned(),
                    width: 0,
                    height: 0,
                    base64: String::new(),
                },
            },
        }
    }

    pub fn assign_group(&self, thread_id: &str, group_id: Option<&str>) -> bool {
        self.engine()
            .is_some_and(|t| t.assign_group(thread_id, group_id))
    }

    pub fn groups(&self) -> Vec<ThreadGroup> {
        self.engine().map(|t| t.groups()).unwrap_or_default()
    }

    pub fn is_group_tucked(&self, group_id: &str) -> bool {
        self.engine().is_some_and(|t| t.is_group_tucked(group_id))
    }

    pub fn create_group(
        &self,
        name: &str,
        project_root: &str,
        linked_episode: Option<String>,
        auto_tuck: bool,
    ) -> Option<ThreadGroup> {
        self.engine()?
            .create_group(name, project_root, linked_episode, auto_tuck)
    }

    pub fn rename_group(&self, group_id: &str, name: &str) -> bool {
        self.engine()
            .is_some_and(|t| t.rename_group(group_id, name))
    }

    pub fn set_group_collapsed(&self, group_id: &str, collapsed: bool) -> bool {
        self.engine()
            .is_some_and(|t| t.set_group_collapsed(group_id, collapsed))
    }

    pub fn toggle_group_collapsed(&self, group_id: &str) -> Option<bool> {
        self.engine()?.toggle_group_collapsed(group_id)
    }

    pub fn set_group_auto_tuck(&self, group_id: &str, auto_tuck: bool) -> bool {
        self.engine()
            .is_some_and(|t| t.set_group_auto_tuck(group_id, auto_tuck))
    }

    pub fn delete_group(&self, group_id: &str) -> bool {
        self.engine().is_some_and(|t| t.delete_group(group_id))
    }

    pub fn auto_group_episodes(&self) -> EpisodeGroupingPlan {
        self.engine()
            .map(|t| t.auto_group_episodes())
            .unwrap_or_default()
    }

    pub fn search_threads(&self, query: &str, filter: &ThreadFilter) -> Vec<ThreadSearchHit> {
        self.engine()
            .map(|t| t.search(query, filter))
            .unwrap_or_default()
    }

    pub fn search_threads_async(
        &self,
        query: impl Into<String>,
        filter: ThreadFilter,
        cb: impl FnOnce(Vec<ThreadSearchHit>) + Send + 'static,
    ) -> bool {
        self.engine()
            .is_some_and(|t| t.search_async(query, filter, cb))
    }

    pub fn flush_store(&self) {
        if let Some(threads) = self.engine() {
            threads.flush_store();
        }
    }

    pub fn retry(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.retry(&current);
        }
    }

    pub fn raise_cap(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.raise_cap(&current);
        }
    }

    pub fn compact(&self, instruction: &str) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.compact(&current, instruction.trim());
        }
    }

    pub fn new_thread_from_summary(&self) {
        let current = self.current();
        if let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.new_thread_from_summary(&current);
        }
    }

    pub fn set_mode(&self, mode: &str) {
        let current = self.current();
        if let Some(m) = agent_mode_from_id(mode)
            && let Some(threads) = self.engine()
            && !current.is_empty()
        {
            threads.set_mode(&current, m);
        }
    }

    pub fn set_model(&self, value: &str) {
        let Some((provider, model)) = value.split_once('\t') else {
            return;
        };
        let current = self.current();
        let Some(threads) = self.engine() else {
            return;
        };
        if current.is_empty() {
            return;
        }
        threads.set_model(&current, ModelRef::new(provider, model));
        let mut settings = self.settings.lock().expect("settings");
        let mut recent = settings.list(setting_ids::AI_MODELS_RECENT);
        recent.retain(|r| r != value);
        recent.insert(0, value.to_owned());
        recent.truncate(RECENT_MODELS_KEPT);
        let _ = settings.set(setting_ids::AI_MODELS_RECENT, SettingValue::List(recent));
    }

    pub fn answer(&self, ask_id: u64, answer: &str, message: &str) {
        let Some(threads) = self.engine() else {
            return;
        };
        let a = match answer {
            "allowInThread" => AgentAnswer::AllowInThread,
            "deny" | "decline" => AgentAnswer::Deny,
            "askAgain" => AgentAnswer::AskAgain,
            _ => AgentAnswer::AllowOnce,
        };
        threads.answer(ask_id, a, message.trim());
    }

    pub fn open_script(&self, file: &str) -> bool {
        if file.is_empty() {
            return false;
        }
        let path = Path::new(file);
        if path.file_name().and_then(|n| n.to_str()) != Some(file) {
            return false;
        }
        let Some(folder) = self.host.scripts_folder() else {
            return false;
        };
        self.host.edit_script(&folder.join(file))
    }

    pub fn force_stop_script(&self) -> bool {
        self.host.force_stop_script()
    }

    pub fn select_line(&self, document: u64, line: u64) {
        if let Some(api) = self.host.api() {
            let caller = ApiCaller::new("agent-panel", "Agent panel", true);
            api.submit(
                &caller,
                "selection.set",
                json!({
                    "document": document,
                    "selected": [line],
                }),
                Box::new(|_| ()),
            );
        }
    }

    pub fn attach(&self, document: u64) {
        if self.host.document_title(document).is_none() {
            return;
        }
        let Some(threads) = self.engine() else {
            return;
        };
        if threads.thread(&self.current()).is_none() && self.new_thread().is_none() {
            return;
        }
        {
            let mut st = self.state.lock().expect("agent ctrl");
            let current = st.current.clone();
            let list = st.attached.entry(current).or_default();
            if !list.contains(&document) {
                list.push(document);
            }
        }
        self.emit_thread_changed();
    }

    pub fn detach(&self, document: u64) {
        {
            let mut st = self.state.lock().expect("agent ctrl");
            let current = st.current.clone();
            if let Some(list) = st.attached.get_mut(&current) {
                list.retain(|&d| d != document);
            }
        }
        self.emit_thread_changed();
    }

    pub fn cited_text(
        &self,
        text: &str,
        citations: &[CitationSpan],
        chip_hex: &str,
        ink_hex: &str,
    ) -> String {
        cited_answer_html(text, citations, chip_hex, ink_hex)
    }

    pub fn site_of(&self, url: &str) -> String {
        site_of(url)
    }

    pub fn open_link(&self, url: &str) -> bool {
        let Ok(parsed) = Url::parse(url) else {
            return false;
        };
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host_str().is_none_or(str::is_empty)
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return false;
        }
        self.host.open_url(parsed.as_str())
    }

    pub fn markdown(&self, id: &str) -> String {
        let Some(threads) = self.engine() else {
            return String::new();
        };
        let Some(t) = threads.thread(id) else {
            return String::new();
        };
        let mut out = format!("# {}\n\n", t.title);
        for item in &t.items {
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
            match kind {
                "user" => {
                    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                    out.push_str(&format!("**You:** {text}\n\n"));
                }
                "text" => {
                    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                    out.push_str(&format!("{text}\n\n"));
                    if let Some(citations) = item.get("citations").and_then(Value::as_array) {
                        for c in citations {
                            let idx = c.get("index").and_then(Value::as_u64).unwrap_or(0);
                            let title = c.get("title").and_then(Value::as_str).unwrap_or("");
                            let url = c.get("url").and_then(Value::as_str).unwrap_or("");
                            out.push_str(&format!("[{idx}] [{title}]({url})\n"));
                        }
                        out.push('\n');
                    }
                }
                "change" => {
                    let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                    let title = item.get("title").and_then(Value::as_str).unwrap_or("");
                    out.push_str(&format!("- {name} ({title})\n\n"));
                }
                _ => {}
            }
        }
        out
    }

    pub fn export_markdown(&self, id: &str, path: &Path) -> bool {
        let text = self.markdown(id);
        if text.is_empty() {
            return false;
        }
        hikari_settings::write_file_atomically(path, text.as_bytes(), None).is_ok()
    }

    pub fn project_instructions_file(&self, thread: &AgentThread) -> Option<PathBuf> {
        if thread.project.is_empty() {
            return None;
        }
        let path = Path::new(&thread.project).join("AGENTS.md");
        let meta = fs::metadata(&path).ok()?;
        if meta.is_file() && meta.len() > 0 {
            Some(path)
        } else {
            None
        }
    }

    pub fn open_project_instructions(&self) -> bool {
        let Some(threads) = self.engine() else {
            return false;
        };
        let current = self.current();
        let Some(t) = threads.thread(&current) else {
            return false;
        };
        let Some(file) = self.project_instructions_file(&t) else {
            return false;
        };
        self.host.open_file(&file)
    }

    fn build_wiring(&self) -> AgentWiring {
        let ai_req = self.ai.clone();
        let ai_host = self.ai.clone();
        let ai_cfg = self.ai.clone();
        let ai_agents = self.ai.clone();
        let ai_refusal = self.ai.clone();
        let settings_def = Arc::clone(&self.settings);
        let host_req = Arc::clone(&self.host);
        let host_turn = Arc::clone(&self.host);
        let host_review = Arc::clone(&self.host);
        let host_target = Arc::clone(&self.host);
        let host_title = Arc::clone(&self.host);
        let host_proj = Arc::clone(&self.host);
        let host_safe = Arc::clone(&self.host);
        let host_scope = Arc::clone(&self.host);
        let host_needs = Arc::clone(&self.host);
        let host_now = Arc::clone(&self.host);
        let host_today = Arc::clone(&self.host);
        let user_folder = self.user_folder.clone();
        let instructions_folder = self.user_folder.clone();

        AgentWiring {
            requests: Some(Arc::new(move || {
                host_req
                    .requests_override()
                    .or_else(|| ai_req.requests().map(|r| r as Arc<dyn AgentRequestsPort>))
            })),
            agent_host: Some(Arc::new(move || ai_host.sidecar_for_mcp())),
            config: Some(Arc::new(move || {
                ai_cfg
                    .providers()
                    .map(|p| p.lock().expect("providers").config().clone())
            })),
            api: self.host.api(),
            defaults: Some(Arc::new(move || {
                let g = settings_def.lock().expect("settings");
                let mode = agent_mode_from_id(&g.text(setting_ids::AI_AGENT_MODE))
                    .unwrap_or(AgentMode::Auto);
                let thread_cap = match g.value(setting_ids::AI_AGENT_THREAD_CAP_CENTS) {
                    SettingValue::Int(c) => (c as f64) / 100.0,
                    _ => 0.0,
                };
                let daily_cap = match g.value(setting_ids::AI_AGENT_DAILY_CAP_CENTS) {
                    SettingValue::Int(c) => (c as f64) / 100.0,
                    _ => 0.0,
                };
                let auto_compact = g.boolean(setting_ids::AI_AGENT_AUTO_COMPACT);
                AgentDefaults {
                    mode,
                    thread_cap,
                    daily_cap,
                    auto_compact,
                }
            })),
            begin_turn: Some(Arc::new(move |caller, label, parent_turn| {
                host_turn.begin_turn(caller, label, parent_turn)
            })),
            review_change: Some(Arc::new(move |doc, caller| {
                host_review.review_change(doc.0, caller)
            })),
            editing_target: Some(Arc::new(move || {
                host_target.editing_target().map(DocumentId)
            })),
            document_title: Some(Arc::new(move |doc_id| {
                host_title.document_title(doc_id.0).unwrap_or_default()
            })),
            safe_folders: Some(Arc::new(move || {
                let mut folders = Vec::new();
                if let Some(uf) = &user_folder {
                    folders.push(uf.to_string_lossy().into_owned());
                }
                for d in host_safe.all_tabs() {
                    if let Some(path) = host_safe.document_path(d)
                        && let Some(parent) = path.parent()
                    {
                        folders.push(parent.to_string_lossy().into_owned());
                    }
                }
                folders
            })),
            project: Some(Arc::new(move || {
                host_proj.project_folder().unwrap_or_default()
            })),
            agent_refusal: Some(Arc::new(move |agent| ai_refusal.agent_refusal(agent))),
            instructions: Some(Arc::new(move |project| {
                agent_instructions(instructions_folder.as_deref(), project)
            })),
            script_needs: Some(Arc::new(move |script| host_needs.script_needs(script))),
            agents: Some(Arc::new(move || {
                let mut out = Vec::new();
                for a in BUILTIN_AGENTS {
                    if ai_agents.agent_found(a.program) {
                        out.push((a.program.to_owned(), a.name.to_owned()));
                    }
                }
                for acp in ai_agents.acp_agents() {
                    out.push((format!("acp:{}", acp.id), acp.name));
                }
                out
            })),
            scope_chars: Some(Arc::new(move |scope: &TaskScope| {
                let Some(api) = host_scope.api() else {
                    return 0;
                };
                let mut caller = ApiCaller::new("ai:estimate", "AI", true);
                caller.attached = vec![scope.document.0];
                let (method, params) = if scope.lines.is_empty() {
                    (
                        "lines.list",
                        json!({
                            "document": scope.document.0,
                            "fields": ["text"],
                            "limit": 5000,
                        }),
                    )
                } else {
                    (
                        "lines.get",
                        json!({
                            "document": scope.document.0,
                            "fields": ["text"],
                            "ids": scope.lines,
                        }),
                    )
                };
                let Ok(val) = api.call(&caller, method, params) else {
                    return 0;
                };
                val.get("lines")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|l| l.get("text").and_then(Value::as_str))
                            .map(str::len)
                            .sum()
                    })
                    .unwrap_or(0)
            })),
            now_ms: Some(Arc::new(move || {
                host_now.now_ms().unwrap_or_else(system_now_ms)
            })),
            today_iso: Some(Arc::new(move || {
                host_today.today_iso().unwrap_or_else(system_today_iso)
            })),
        }
    }

    fn found_agent(&self) -> Option<ModelRef> {
        let offered = self.ai.offered_agents();
        for a in BUILTIN_AGENTS {
            if offered.iter().any(|o| o == a.program) {
                return Some(builtin_ref(a.program));
            }
        }
        self.ai.acp_agents().first().map(acp_ref)
    }

    fn default_ref(&self) -> Option<ModelRef> {
        if let Some(providers) = self.ai.providers() {
            let guard = providers.lock().expect("providers");
            if let Some(r) = guard.config().model_for(crate::providers::Role::Chat) {
                return Some(r.clone());
            }
            if let Some(p) = guard
                .config()
                .providers
                .iter()
                .find(|p| !p.models.is_empty())
            {
                return Some(ModelRef::new(&p.id, &p.models[0].id));
            }
        }
        self.found_agent()
    }

    fn fall_back_to_an_agent(&self, thread_id: &str) {
        let Some(threads) = self.engine() else {
            return;
        };
        let Some(t) = threads.thread(thread_id) else {
            return;
        };
        if threads.model_of(&t).is_some() {
            return;
        }
        if let Some(agent) = self.found_agent() {
            threads.set_model(thread_id, agent);
        }
    }

    fn agent_found(&self, agent: &str) -> bool {
        if let Some(id) = agent.strip_prefix("acp:") {
            self.ai.acp_agents().iter().any(|a| a.id == id)
        } else {
            self.ai.offered_agents().iter().any(|a| a == agent)
        }
    }

    fn model_text_of(&self, model_ref: &ModelRef) -> String {
        if let Some(providers) = self.ai.providers() {
            let guard = providers.lock().expect("providers");
            if let Some(m) = model_in(guard.config(), model_ref) {
                return if m.name.is_empty() {
                    m.id.clone()
                } else {
                    m.name.clone()
                };
            }
        }
        let acp_agents = self.ai.acp_agents();
        for acp in &acp_agents {
            if acp_ref(acp) == *model_ref {
                return acp.name.clone();
            }
        }
        let Some(program) = external_agent_of(model_ref) else {
            return model_ref.model_id.clone();
        };
        let mut name = program.to_owned();
        for acp in &acp_agents {
            if acp_ref(acp).provider_id == model_ref.provider_id {
                name = acp.name.clone();
            }
        }
        if let Some(builtin) = BUILTIN_AGENTS.iter().find(|b| b.program == program) {
            name = builtin.name.to_owned();
        }
        if model_ref.model_id.is_empty() {
            return name;
        }
        let mut model_label = model_ref.model_id.clone();
        let st = self.state.lock().expect("agent ctrl");
        if let Some(list) = st.agent_models.get(program)
            && let Some((_, text)) = list.models.iter().find(|(id, _)| id == &model_ref.model_id)
        {
            model_label = text.clone();
        }
        format!("{name} · {model_label}")
    }

    fn select(&self, id: String) {
        {
            let mut st = self.state.lock().expect("agent ctrl");
            if st.current == id {
                return;
            }
            st.current = id.clone();
        }
        if !id.is_empty()
            && let Some(threads) = self.engine()
            && threads.thread(&id).is_some_and(|t| t.unread)
        {
            threads.set_unread(&id, false);
        }
        self.reset_follow_for_thread_switch();
        self.refresh_thread();
        self.emit_current_changed();
    }

    fn refresh_streaming_tail(&self, id: &str) {
        let Some(threads) = self.engine() else {
            return;
        };
        if !threads.running(id) {
            self.refresh_thread();
            return;
        }
        let Some((kind, text)) = threads.streaming_tail(id) else {
            self.refresh_thread();
            return;
        };
        {
            let mut st = self.state.lock().expect("agent ctrl");
            if st.current != id {
                return;
            }
            let value = json!({ "kind": kind, "text": text });
            let is_open_tail = |item: &Value| {
                item.get("kind").and_then(Value::as_str) == Some(kind.as_str())
                    && item.get("citations").is_none()
                    && item.get("searchSuggestions").is_none()
                    && (kind != "thought" || item.get("durationMs").is_none())
            };
            let existing_idx = st.streaming_tail.as_ref().and_then(|existing| {
                (existing.thread_id == id
                    && existing.kind == kind
                    && existing.item_index < st.items.len()
                    && is_open_tail(&st.items[existing.item_index]))
                .then_some(existing.item_index)
            });
            let item_index = if let Some(idx) = existing_idx {
                st.items[idx] = value;
                idx
            } else {
                let reuse_last = st.items.last().is_some_and(is_open_tail);
                if reuse_last {
                    let idx = st.items.len() - 1;
                    st.items[idx] = value;
                    idx
                } else {
                    st.items.push(value);
                    st.items.len() - 1
                }
            };
            st.streaming_tail = Some(StreamingTail {
                thread_id: id.to_owned(),
                item_index,
                kind,
                text,
                streaming: true,
            });
        }
        self.emit_stream_chunk();
    }

    fn refresh_thread(&self) {
        let (items, streaming_tail) = {
            let Some(threads) = self.engine() else {
                let mut st = self.state.lock().expect("agent ctrl");
                st.items.clear();
                st.streaming_tail = None;
                drop(st);
                self.emit_thread_changed();
                return;
            };
            let current = self.current();
            let Some(t) = (!current.is_empty())
                .then(|| threads.thread(&current))
                .flatten()
            else {
                let mut st = self.state.lock().expect("agent ctrl");
                st.items.clear();
                st.streaming_tail = None;
                drop(st);
                self.emit_thread_changed();
                return;
            };
            let items = build_timeline_items(&threads, &t);
            let tail = threads.running(&current).then(|| {
                let idx = items.len().checked_sub(1)?;
                let last = &items[idx];
                let kind = last.get("kind").and_then(Value::as_str)?;
                if !matches!(kind, "text" | "thought")
                    || last.get("citations").is_some()
                    || last.get("searchSuggestions").is_some()
                    || (kind == "thought" && last.get("durationMs").is_some())
                {
                    return None;
                }
                Some(StreamingTail {
                    thread_id: current.clone(),
                    item_index: idx,
                    kind: kind.to_owned(),
                    text: last
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    streaming: true,
                })
            });
            (items, tail.flatten())
        };
        {
            let mut st = self.state.lock().expect("agent ctrl");
            st.items = items;
            st.streaming_tail = streaming_tail;
        }
        self.emit_thread_changed();
    }

    fn save_agent_models(&self) {
        let rows: Vec<String> = {
            let st = self.state.lock().expect("agent ctrl");
            st.agent_models
                .iter()
                .filter(|(_, l)| !l.models.is_empty())
                .filter_map(|(agent, list)| {
                    let models: Vec<Value> = list
                        .models
                        .iter()
                        .map(|(id, name)| json!({"id": id, "name": name}))
                        .collect();
                    serde_json::to_string(&json!({"agent": agent, "models": models})).ok()
                })
                .collect()
        };
        let _ = self
            .settings
            .lock()
            .expect("settings")
            .set(setting_ids::AI_AGENT_MODELS, SettingValue::List(rows));
    }

    fn emit_switched(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_switched
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_threads_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_threads_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_current_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_current_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_thread_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_thread_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_stream_chunk(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_stream_chunk
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_models_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_models_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_agent_models_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_agent_models_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    pub fn swarm_snapshot(&self, swarm_id: &str) -> Option<SwarmSnapshot> {
        self.state
            .lock()
            .expect("agent ctrl")
            .swarm_projection
            .snapshot(swarm_id)
            .cloned()
    }

    pub fn active_swarm_snapshot(&self) -> Option<SwarmSnapshot> {
        let st = self.state.lock().expect("agent ctrl");
        let current = st.current.as_str();
        if current.is_empty() {
            return st
                .swarm_projection
                .active_snapshot()
                .filter(|snap| snap.session_id.is_empty())
                .cloned();
        }
        st.swarm_projection.snapshot_for_session(current).cloned()
    }

    pub fn swarm_snapshots(&self) -> Vec<SwarmSnapshot> {
        self.state
            .lock()
            .expect("agent ctrl")
            .swarm_projection
            .snapshots()
    }

    pub fn set_active_swarm(&self, swarm_id: Option<String>) {
        self.state
            .lock()
            .expect("agent ctrl")
            .swarm_projection
            .set_active_swarm(swarm_id);
        self.emit_swarm_changed();
    }

    pub fn apply_swarm_event(&self, event: SwarmEvent) {
        self.state
            .lock()
            .expect("agent ctrl")
            .swarm_projection
            .apply_event(event);
        self.emit_swarm_changed();
    }

    fn forget_swarms(&self) {
        {
            let mut st = self.state.lock().expect("agent ctrl");
            if st.swarm_projection.is_empty() {
                return;
            }
            st.swarm_projection.clear();
        }
        self.emit_swarm_changed();
    }

    pub fn handle_swarm_notification(&self, params: &Value) -> bool {
        let Ok(event) = SwarmEvent::from_json(params) else {
            return false;
        };
        self.apply_swarm_event(event);
        true
    }

    pub fn set_swarm_command_handler(&self, handler: Option<SwarmCommandHandler>) {
        self.state.lock().expect("agent ctrl").swarm_command_handler = handler;
    }

    pub fn send_swarm_command(&self, swarm_id: &str, command: SwarmCommand) -> Result<(), String> {
        let handler = self
            .state
            .lock()
            .expect("agent ctrl")
            .swarm_command_handler
            .clone();
        if let Some(handler) = handler {
            return handler(swarm_id, &command);
        }
        let Some(threads) = self.engine() else {
            return Err("AI agent is turned off.".to_owned());
        };
        threads.send_swarm_command(swarm_id, &command)
    }

    pub fn request_swarm_command(
        &self,
        swarm_id: &str,
        command: SwarmCommand,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let handler = self
            .state
            .lock()
            .expect("agent ctrl")
            .swarm_command_handler
            .clone();
        if let Some(handler) = handler {
            done(handler(swarm_id, &command).is_ok());
        } else if let Some(threads) = self.engine() {
            threads.request_swarm_command(swarm_id, &command, done);
        } else {
            done(false);
        }
    }

    pub fn read_project_honya_bible(&self) -> (Vec<HonyaBibleEntry>, Vec<HonyaCharacterEntry>) {
        let project = self.active_project();
        if project.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let excludes = self.ai_exclude_globs();
        let policy = PathAccessPolicy {
            project_root: Some(Path::new(&project)),
            extra_excludes: &excludes,
            confine_to_project: true,
        };
        let mut terms = Vec::new();
        let glossary_path = Path::new(&project).join("GLOSSARY.md");
        if let Some((_, bytes)) =
            read_safe_regular_file(&glossary_path, &policy, MAX_DROPPED_FILE_BYTES)
            && let Ok(content) = String::from_utf8(bytes)
        {
            terms = parse_honya_glossary_markdown(&content);
        }
        let mut characters = Vec::new();
        let chars_path = Path::new(&project).join("CHARACTERS.md");
        if let Some((_, bytes)) =
            read_safe_regular_file(&chars_path, &policy, MAX_DROPPED_FILE_BYTES)
            && let Ok(content) = String::from_utf8(bytes)
        {
            characters = parse_honya_characters_markdown(&content);
        }
        (terms, characters)
    }

    pub fn persist_honya_locked_term(&self, entry: &HonyaBibleEntry) -> Result<(), String> {
        let Some(api) = self.host.api() else {
            return Ok(());
        };
        let caller = self.honya_user_caller();
        let project_res = api
            .call(&caller, "translation.project", json!({}))
            .map_err(|e| e.message)?;
        let existing = project_res
            .get("files")
            .and_then(Value::as_array)
            .and_then(|files| {
                files.iter().find_map(|file| {
                    let name = file.get("name").and_then(Value::as_str)?;
                    name.eq_ignore_ascii_case("GLOSSARY.md")
                        .then(|| file.get("data").and_then(Value::as_str))
                        .flatten()
                })
            })
            .unwrap_or("");
        let updated = upsert_locked_honya_glossary_markdown(existing, entry)
            .ok_or_else(|| "GLOSSARY.md holds text that isn't a glossary".to_owned())?;
        api.call(
            &caller,
            "translation.project_write",
            json!({ "file": "GLOSSARY.md", "data": updated }),
        )
        .map(|_| ())
        .map_err(|e| e.message)
    }

    fn emit_swarm_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_swarm_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_settings_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_settings_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_workflows_changed(&self) {
        let cbs = self
            .state
            .lock()
            .expect("agent ctrl")
            .callbacks
            .on_workflows_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }
}

const HONYA_DATA_OPEN: &str = "<!-- honya:data";
const HONYA_DATA_CLOSE: &str = "honya:data -->";

fn extract_honya_data_json(markdown: &str) -> Option<Value> {
    let start = markdown.find(HONYA_DATA_OPEN)? + HONYA_DATA_OPEN.len();
    let rest = &markdown[start..];
    let end = rest.find(HONYA_DATA_CLOSE)?;
    serde_json::from_str(rest[..end].trim()).ok()
}

fn parse_honya_policy(raw: Option<&str>, protected: bool, dnt: bool) -> HonyaTermPolicy {
    if dnt {
        return HonyaTermPolicy::DoNotTranslate;
    }
    match raw.unwrap_or("") {
        "hard_locked" | "locked" => HonyaTermPolicy::Locked,
        "forbidden" => HonyaTermPolicy::Forbidden,
        "do_not_translate" => HonyaTermPolicy::DoNotTranslate,
        _ if protected => HonyaTermPolicy::Locked,
        _ => HonyaTermPolicy::Preferred,
    }
}

pub fn parse_honya_glossary_markdown(markdown: &str) -> Vec<HonyaBibleEntry> {
    if let Some(data) = extract_honya_data_json(markdown)
        && let Some(terms) = data.get("terms").and_then(Value::as_array)
    {
        return terms
            .iter()
            .filter_map(|item| {
                let term = item.get("jp_term")?.as_str()?.trim();
                let translation = item.get("translated_term")?.as_str()?.trim();
                if term.is_empty() {
                    return None;
                }
                let protected = item
                    .get("protected")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let dnt = item
                    .get("do_not_translate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let policy =
                    parse_honya_policy(item.get("policy").and_then(Value::as_str), protected, dnt);
                let notes = item
                    .get("gloss")
                    .or_else(|| item.get("context_rule"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                Some(HonyaBibleEntry {
                    term: term.to_owned(),
                    translation: translation.to_owned(),
                    policy,
                    notes,
                    proposed_by: None,
                    conflict: false,
                })
            })
            .collect();
    }
    honya_term_lines(markdown)
        .filter_map(parse_honya_term_line)
        .map(|(term, translation)| HonyaBibleEntry {
            term: term.to_owned(),
            translation: translation.to_owned(),
            policy: HonyaTermPolicy::Preferred,
            notes: None,
            proposed_by: None,
            conflict: false,
        })
        .collect()
}

fn honya_term_lines(markdown: &str) -> impl Iterator<Item = &str> {
    markdown
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("---"))
}

fn parse_honya_term_line(line: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = line.split_once("->").or_else(|| line.split_once('→'))?;
    let term = lhs.trim().trim_start_matches('-').trim();
    let translation = rhs.trim();
    (!term.is_empty() && !translation.is_empty()).then_some((term, translation))
}

fn honya_glossary_root(markdown: &str) -> Option<serde_json::Map<String, Value>> {
    if !markdown.contains(HONYA_DATA_OPEN) {
        return honya_term_lines(markdown)
            .all(|line| parse_honya_term_line(line).is_some())
            .then(serde_json::Map::new);
    }
    match extract_honya_data_json(markdown)? {
        Value::Object(root) if root.get("terms").is_some_and(Value::is_array) => Some(root),
        _ => None,
    }
}

fn honya_cell(text: Option<&str>) -> String {
    let value = text.unwrap_or("").replace('|', "\\|").replace('\n', " ");
    let trimmed = value.trim();
    if trimmed.is_empty() {
        "—".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn format_honya_glossary_table(terms: &[Value]) -> String {
    let mut table = String::from("# Glossary\n\n");
    if terms.is_empty() {
        table.push_str("_No terms yet._\n");
        return table;
    }
    table.push_str(
        "| Source | Target | Category | Policy | Keep as is | Forbidden | Notes |\n|---|---|---|---|---|---|---|\n",
    );
    for item in terms {
        let source = honya_cell(item.get("jp_term").and_then(Value::as_str));
        let target = honya_cell(item.get("translated_term").and_then(Value::as_str));
        let category = honya_cell(item.get("category").and_then(Value::as_str));
        let protected = item
            .get("protected")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let policy = item
            .get("policy")
            .and_then(Value::as_str)
            .unwrap_or(if protected {
                "hard_locked"
            } else {
                "preferred"
            });
        let keep_as_is = if item
            .get("do_not_translate")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            "✓"
        } else {
            "—"
        };
        let forbidden_joined = item
            .get("forbidden_translations")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            });
        let forbidden = honya_cell(forbidden_joined.as_deref());
        let notes_parts: Vec<&str> = [
            item.get("context_rule").and_then(Value::as_str),
            item.get("gloss").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
        let notes_joined = notes_parts.join(" · ");
        let notes = honya_cell((!notes_joined.is_empty()).then_some(notes_joined.as_str()));
        table.push_str(&format!(
            "| {source} | {target} | {category} | {policy} | {keep_as_is} | {forbidden} | {notes} |\n"
        ));
    }
    table
}

pub fn upsert_locked_honya_glossary_markdown(
    existing: &str,
    entry: &HonyaBibleEntry,
) -> Option<String> {
    let mut root = honya_glossary_root(existing)?;
    let mut terms: Vec<Value> = match root.get("terms").and_then(Value::as_array) {
        Some(arr) => arr.clone(),
        None => parse_honya_glossary_markdown(existing)
            .into_iter()
            .map(|e| {
                let (policy, protected, dnt) = match e.policy {
                    HonyaTermPolicy::Locked => ("hard_locked", true, false),
                    HonyaTermPolicy::Preferred => ("preferred", false, false),
                    HonyaTermPolicy::Forbidden => ("forbidden", true, false),
                    HonyaTermPolicy::DoNotTranslate => ("hard_locked", true, true),
                };
                let mut obj = serde_json::Map::new();
                obj.insert("jp_term".to_owned(), json!(e.term));
                obj.insert("translated_term".to_owned(), json!(e.translation));
                obj.insert("policy".to_owned(), json!(policy));
                obj.insert("protected".to_owned(), json!(protected));
                obj.insert("do_not_translate".to_owned(), json!(dnt));
                if let Some(gloss) = e.notes {
                    obj.insert("gloss".to_owned(), json!(gloss));
                }
                Value::Object(obj)
            })
            .collect(),
    };

    let needle = entry.term.trim();
    if let Some(existing_obj) = terms
        .iter_mut()
        .filter_map(Value::as_object_mut)
        .find(|obj| {
            obj.get("jp_term")
                .and_then(Value::as_str)
                .is_some_and(|t| t.trim() == needle)
        })
    {
        existing_obj.insert("translated_term".to_owned(), json!(entry.translation));
        existing_obj.insert("policy".to_owned(), json!("hard_locked"));
        existing_obj.insert("protected".to_owned(), json!(true));
        if let Some(note) = &entry.notes
            && !note.trim().is_empty()
        {
            existing_obj.insert("gloss".to_owned(), json!(note));
        }
    } else {
        let mut obj = serde_json::Map::new();
        obj.insert("jp_term".to_owned(), json!(needle));
        obj.insert("translated_term".to_owned(), json!(entry.translation));
        obj.insert("policy".to_owned(), json!("hard_locked"));
        obj.insert("protected".to_owned(), json!(true));
        obj.insert("do_not_translate".to_owned(), json!(false));
        if let Some(note) = &entry.notes
            && !note.trim().is_empty()
        {
            obj.insert("gloss".to_owned(), json!(note));
        }
        terms.push(Value::Object(obj));
    }

    let table = format_honya_glossary_table(&terms);
    root.insert("terms".to_owned(), Value::Array(terms));
    let payload = serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default();
    Some(format!(
        "{table}\n{HONYA_DATA_OPEN}\n{payload}\n{HONYA_DATA_CLOSE}\n"
    ))
}

pub fn format_honya_glossary_markdown(entries: &[HonyaBibleEntry]) -> String {
    let terms: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let (policy, protected, dnt) = match entry.policy {
                HonyaTermPolicy::Locked => ("hard_locked", true, false),
                HonyaTermPolicy::Preferred => ("preferred", false, false),
                HonyaTermPolicy::Forbidden => ("forbidden", true, false),
                HonyaTermPolicy::DoNotTranslate => ("hard_locked", true, true),
            };
            json!({
                "jp_term": entry.term,
                "translated_term": entry.translation,
                "policy": policy,
                "protected": protected,
                "do_not_translate": dnt,
                "gloss": entry.notes,
            })
        })
        .collect();
    let table = format_honya_glossary_table(&terms);
    let payload = serde_json::to_string_pretty(&json!({ "terms": terms })).unwrap_or_default();
    format!("{table}\n{HONYA_DATA_OPEN}\n{payload}\n{HONYA_DATA_CLOSE}\n")
}

pub fn parse_honya_characters_markdown(markdown: &str) -> Vec<HonyaCharacterEntry> {
    if let Some(data) = extract_honya_data_json(markdown)
        && let Some(chars) = data.get("characters").and_then(Value::as_array)
    {
        return chars
            .iter()
            .filter_map(|item| {
                let name = item.get("jp_name")?.as_str()?.trim();
                let translated_name = item
                    .get("translated_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if name.is_empty() && translated_name.is_empty() {
                    return None;
                }
                let opt = |key: &str| {
                    item.get(key)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
                Some(HonyaCharacterEntry {
                    name: name.to_owned(),
                    translated_name: translated_name.to_owned(),
                    pronouns: opt("gender").or_else(|| opt("pronouns")),
                    honorific: opt("honorific"),
                    speech_style: opt("speech_style"),
                    notes: opt("notes"),
                })
            })
            .collect();
    }
    Vec::new()
}

fn child_card(threads: &AgentThreads, child: &AgentThread) -> Option<Value> {
    let task = child.task.as_ref()?;
    let needs_you =
        task.status == TaskStatus::Running && threads.asks().values().any(|a| a.thread == child.id);
    let status = if needs_you {
        "needs_you"
    } else {
        task_status_id(task.status)
    };
    Some(json!({
        "id": child.id,
        "task": task.id,
        "title": child.title,
        "target": task.target,
        "status": status,
        "stoppedFor": task.stopped_for,
        "cost": child.cost,
        "costUnknown": child.cost_unknown,
        "document": task.document_title,
        "lines": task.lines,
    }))
}

fn build_timeline_items(threads: &AgentThreads, thread: &AgentThread) -> Vec<Value> {
    let mut out = Vec::new();
    let mut group_children: Vec<Value> = Vec::new();
    let mut grouped: Vec<AgentThread> = Vec::new();

    let flush =
        |out: &mut Vec<Value>, group_children: &mut Vec<Value>, grouped: &mut Vec<AgentThread>| {
            if group_children.is_empty() {
                return;
            }
            out.push(json!({
                "kind": "tasks",
                "children": std::mem::take(group_children),
            }));
            for child in grouped.drain(..) {
                for item in &child.items {
                    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
                    let status = item.get("status").and_then(Value::as_str).unwrap_or("");
                    if matches!(
                        (kind, status),
                        ("ask" | "proposal" | "script", "open") | ("proposal", "stale")
                    ) {
                        let mut copy = item.clone();
                        if let Some(obj) = copy.as_object_mut() {
                            obj.insert("fromChild".to_owned(), Value::String(child.title.clone()));
                            obj.insert("childId".to_owned(), Value::String(child.id.clone()));
                        }
                        out.push(copy);
                    }
                }
            }
        };

    for item in &thread.items {
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind != "task" {
            flush(&mut out, &mut group_children, &mut grouped);
            out.push(item.clone());
            continue;
        }
        let Some(child_id) = item.get("child").and_then(Value::as_str) else {
            continue;
        };
        let Some(child) = threads.thread(child_id) else {
            continue;
        };
        if let Some(card) = child_card(threads, &child) {
            group_children.push(card);
            grouped.push(child);
        }
    }
    flush(&mut out, &mut group_children, &mut grouped);
    out
}

fn cents_setting(settings: &Arc<Mutex<AiSettingsStore>>, id: &str) -> f64 {
    match settings.lock().expect("settings").value(id) {
        SettingValue::Int(c) => (c as f64) / 100.0,
        _ => 0.0,
    }
}

fn system_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

fn system_today_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use super::*;
    use crate::features::{AiFeaturePorts, AiFeatures};
    use crate::tasks::AgentTask;
    use crate::thread::ThreadRepository;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("hikari-ai-ctrl-{tag}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct EmptyHost;
    impl AgentWorkspaceHost for EmptyHost {}

    fn controller_in(dir: &Path) -> AgentController {
        let store = Arc::new(Mutex::new(AiSettingsStore::new(
            hikari_settings::MemoryStorage::default(),
        )));
        store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, false)
            .expect("ai on");
        let features = AiFeatures::new(Arc::clone(&store), AiFeaturePorts::default());
        AgentController::new(
            features,
            store,
            Arc::new(EmptyHost),
            Some(dir.to_path_buf()),
        )
    }

    #[test]
    fn streaming_tail_uses_timeline_index_space_with_collapsed_tasks_and_child_asks() {
        let temp = TempDir::new("tasks-tail");
        let threads_dir = temp.0.join("ai").join("threads");
        {
            let repo = ThreadRepository::open(&threads_dir);
            let child_a = AgentThread {
                id: "child_a".to_owned(),
                title: "Typeset OP".to_owned(),
                updated: 20,
                task: Some(AgentTask {
                    id: "1".to_owned(),
                    parent: "parent".to_owned(),
                    target: "op".to_owned(),
                    status: TaskStatus::Running,
                    document_title: "ep04.ass".to_owned(),
                    lines: vec![1, 2],
                    ..AgentTask::default()
                }),
                items: vec![json!({
                    "kind": "ask",
                    "ask": 77,
                    "status": "open",
                    "summary": "Install font?"
                })],
                ..AgentThread::default()
            };
            let child_b = AgentThread {
                id: "child_b".to_owned(),
                title: "Check Timing".to_owned(),
                updated: 21,
                task: Some(AgentTask {
                    id: "2".to_owned(),
                    parent: "parent".to_owned(),
                    target: "timing".to_owned(),
                    status: TaskStatus::Done,
                    document_title: "ep04.ass".to_owned(),
                    ..AgentTask::default()
                }),
                ..AgentThread::default()
            };
            let parent = AgentThread {
                id: "parent".to_owned(),
                title: "Episode 04".to_owned(),
                updated: 30,
                items: vec![
                    json!({ "kind": "user", "text": "Run both tasks" }),
                    json!({ "kind": "task", "child": "child_a" }),
                    json!({ "kind": "task", "child": "child_b" }),
                    json!({ "kind": "task", "child": "missing_child" }),
                ],
                ..AgentThread::default()
            };
            assert!(repo.save(&child_a));
            assert!(repo.save(&child_b));
            assert!(repo.save(&parent));
            repo.flush();
        }

        let ctrl = controller_in(&temp.0);
        ctrl.open("parent");
        let initial_items = ctrl.items();
        assert_eq!(initial_items.len(), 3);
        assert_eq!(initial_items[0]["kind"], "user");
        assert_eq!(initial_items[1]["kind"], "tasks");
        assert_eq!(initial_items[2]["kind"], "ask");
        assert_eq!(initial_items[2]["ask"], 77);

        let stream_events = Arc::new(AtomicUsize::new(0));
        let full_events = Arc::new(AtomicUsize::new(0));
        let se = Arc::clone(&stream_events);
        ctrl.on_stream_chunk(Arc::new(move || {
            se.fetch_add(1, Ordering::Relaxed);
        }));
        let fe = Arc::clone(&full_events);
        ctrl.on_thread_changed(Arc::new(move || {
            fe.fetch_add(1, Ordering::Relaxed);
        }));

        let engine = ctrl.engine().expect("engine");
        assert!(engine.begin_session_stream("parent"));
        let full_after_start = full_events.load(Ordering::Relaxed);

        engine.handle_session_update(&json!({
            "sessionId": "parent",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Part 1" }
            }
        }));
        engine.handle_session_update(&json!({
            "sessionId": "parent",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": " + Part 2" }
            }
        }));

        assert_eq!(stream_events.load(Ordering::Relaxed), 2);
        assert_eq!(full_events.load(Ordering::Relaxed), full_after_start);

        let items = ctrl.items();
        assert_eq!(
            items.len(),
            4,
            "must append tail in st.items space without corrupting child ask"
        );
        assert_eq!(items[0]["kind"], "user");
        assert_eq!(items[1]["kind"], "tasks");
        assert_eq!(items[2]["kind"], "ask");
        assert_eq!(items[2]["ask"], 77);
        assert_eq!(items[3]["kind"], "text");
        assert_eq!(items[3]["text"], "Part 1 + Part 2");

        let tail = ctrl.streaming_tail().expect("streaming tail");
        assert_eq!(tail.item_index, 3);
        assert_eq!(tail.text, "Part 1 + Part 2");

        engine.end_session_stream("parent");
        assert!(ctrl.streaming_tail().is_none());
    }

    #[test]
    fn a_childs_stale_proposal_stays_in_the_parents_timeline_until_it_is_answered() {
        let temp = TempDir::new("stale-child");
        let repo = ThreadRepository::open(&temp.0);
        let proposal =
            |ask: u64, status: &str| json!({ "kind": "proposal", "ask": ask, "status": status });
        let child = AgentThread {
            id: "child".to_owned(),
            title: "Check Timing".to_owned(),
            task: Some(AgentTask {
                id: "1".to_owned(),
                parent: "parent".to_owned(),
                status: TaskStatus::Running,
                ..AgentTask::default()
            }),
            items: vec![
                proposal(1, "allowed"),
                proposal(2, "stale"),
                proposal(3, "open"),
            ],
            ..AgentThread::default()
        };
        assert!(repo.save(&child));
        let parent = AgentThread {
            id: "parent".to_owned(),
            items: vec![json!({ "kind": "task", "child": "child" })],
            ..AgentThread::default()
        };
        let threads = AgentThreads::new(AgentWiring::default(), Some(repo));
        let shown: Vec<Value> = build_timeline_items(&threads, &parent)[1..]
            .iter()
            .map(|item| item["ask"].clone())
            .collect();
        assert_eq!(shown, [2, 3]);
    }

    #[test]
    fn an_external_agents_model_value_survives_the_workflow_form() {
        let temp = TempDir::new("agent-model-value");
        let ctrl = controller_in(&temp.0);
        for (typed, value) in [
            ("agent:claude\t", "agent:claude\t"),
            ("agent:claude/", "agent:claude\t"),
            ("agent:claude", "agent:claude\t"),
            ("agent:codex/gpt-5", "agent:codex\tgpt-5"),
            ("agent:codex\tgpt-5", "agent:codex\tgpt-5"),
        ] {
            assert_eq!(
                ctrl.resolve_model_value(typed).as_deref(),
                Some(value),
                "{typed:?}"
            );
        }
        assert_eq!(ctrl.resolve_model_value("agent:unknown/gpt-5"), None);
    }

    #[test]
    fn post_citation_streaming_chunk_emits_full_update_instead_of_dropping_redraw() {
        let temp = TempDir::new("post-cite");
        let ctrl = controller_in(&temp.0);
        let id = ctrl.new_thread().expect("thread");

        let stream_events = Arc::new(AtomicUsize::new(0));
        let full_events = Arc::new(AtomicUsize::new(0));
        let se = Arc::clone(&stream_events);
        ctrl.on_stream_chunk(Arc::new(move || {
            se.fetch_add(1, Ordering::Relaxed);
        }));
        let fe = Arc::clone(&full_events);
        ctrl.on_thread_changed(Arc::new(move || {
            fe.fetch_add(1, Ordering::Relaxed);
        }));

        let engine = ctrl.engine().expect("engine");
        assert!(engine.begin_session_stream(&id));

        engine.handle_session_update(&json!({
            "sessionId": id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Cited claim." }
            }
        }));
        assert_eq!(stream_events.load(Ordering::Relaxed), 1);

        engine.handle_session_update(&json!({
            "sessionId": id,
            "update": {
                "sessionUpdate": "sources",
                "citations": [
                    { "url": "https://example.com/spec", "title": "Spec" }
                ]
            }
        }));
        assert!(ctrl.streaming_tail().is_none());
        let full_before_post_cite = full_events.load(Ordering::Relaxed);
        let stream_before_post_cite = stream_events.load(Ordering::Relaxed);

        engine.handle_session_update(&json!({
            "sessionId": id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": " Follow-up." }
            }
        }));

        assert_eq!(
            stream_events.load(Ordering::Relaxed),
            stream_before_post_cite,
            "post-citation chunk must not take the tail-only stream path"
        );
        assert!(
            full_events.load(Ordering::Relaxed) > full_before_post_cite,
            "post-citation chunk must emit a full thread update"
        );
        assert!(ctrl.streaming_tail().is_none());
        let items = ctrl.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["text"], "Cited claim. Follow-up.");
        assert_eq!(items[0]["citations"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn thinking_done_settles_streaming_tail_and_separates_next_thinking_phase() {
        let temp = TempDir::new("thinking-done");
        let ctrl = controller_in(&temp.0);
        let id = ctrl.new_thread().expect("thread");
        let engine = ctrl.engine().expect("engine");
        assert!(engine.begin_session_stream(&id));

        engine.handle_session_update(&json!({
            "sessionId": id,
            "update": { "sessionUpdate": "thinking_chunk", "text": "Phase 1" }
        }));
        let tail = ctrl.streaming_tail().expect("phase 1 tail");
        assert_eq!(tail.kind, "thought");
        assert_eq!(tail.text, "Phase 1");
        assert_eq!(tail.item_index, 0);

        engine.handle_session_update(&json!({
            "sessionId": id,
            "update": { "sessionUpdate": "thinking_done", "durationMs": 1800 }
        }));
        assert!(
            ctrl.streaming_tail().is_none(),
            "thinking_done must settle the thought out of streaming_tail"
        );
        let after_done = ctrl.items();
        assert_eq!(after_done.len(), 1);
        assert_eq!(after_done[0]["kind"], "thought");
        assert_eq!(after_done[0]["text"], "Phase 1");
        assert_eq!(after_done[0]["durationMs"], 1800);

        engine.handle_session_update(&json!({
            "sessionId": id,
            "update": { "sessionUpdate": "thinking_chunk", "text": "Phase 2" }
        }));
        let tail2 = ctrl.streaming_tail().expect("phase 2 tail");
        assert_eq!(tail2.kind, "thought");
        assert_eq!(tail2.text, "Phase 2");
        assert_eq!(tail2.item_index, 1);

        let items = ctrl.items();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["text"], "Phase 1");
        assert_eq!(items[0]["durationMs"], 1800);
        assert_eq!(items[1]["text"], "Phase 2");
        assert!(items[1].get("durationMs").is_none());
    }

    #[test]
    fn workflow_mode_reasoning_effort_mentions_and_multi_queue_persist_independently() {
        use crate::config_store::JsonConfigStore;
        use crate::model_picker::ModelCapabilityBadge;
        use crate::providers::preset_provider;

        let temp = TempDir::new("composer-state");
        let cfg_path = temp.0.join("providers.json");
        let make_ctrl = |cfg_path: PathBuf, dir: PathBuf| {
            let store = Arc::new(Mutex::new(AiSettingsStore::new(
                hikari_settings::MemoryStorage::default(),
            )));
            store
                .lock()
                .expect("settings")
                .set(setting_ids::AI_OFF, false)
                .expect("ai on");
            let ports = AiFeaturePorts {
                config_store: Some(Arc::new(move || {
                    Box::new(JsonConfigStore::new(cfg_path.clone()))
                })),
                ..AiFeaturePorts::default()
            };
            let features = AiFeatures::new(Arc::clone(&store), ports);
            AgentController::new(features, store, Arc::new(EmptyHost), Some(dir))
        };

        let ctrl = make_ctrl(cfg_path.clone(), temp.0.clone());
        if let Some(providers) = ctrl.features().providers() {
            let mut gemini = preset_provider(Preset::Gemini, "gemini", "Gemini");
            gemini.needs_key = false;
            gemini.models.push(Model {
                id: "gemini-2.5-pro".to_owned(),
                name: "Gemini 2.5 Pro".to_owned(),
                context_tokens: Some(1_000_000),
                ..Model::default()
            });
            let mut anthropic = preset_provider(Preset::Anthropic, "anthropic", "Anthropic");
            anthropic.needs_key = false;
            anthropic.models.push(Model {
                id: "claude-haiku-4".to_owned(),
                name: "Claude Haiku 4".to_owned(),
                context_tokens: Some(200_000),
                ..Model::default()
            });
            let mut guard = providers.lock().expect("providers");
            guard.add(gemini, "").expect("add gemini");
            guard.add(anthropic, "").expect("add anthropic");
        }

        let id = ctrl.new_thread().expect("thread");
        ctrl.set_mode("manual");
        assert!(ctrl.set_current_workflow_mode(WorkflowMode::Honya));
        assert!(ctrl.set_reasoning_effort(ReasoningEffort::High));
        let view = ctrl.thread().expect("open view");
        assert_eq!(view.mode, "manual");
        assert_eq!(view.workflow_mode, WorkflowMode::Honya);
        assert_eq!(view.reasoning_effort, ReasoningEffort::High);

        ctrl.set_mode("full");
        assert_eq!(
            ctrl.thread().expect("view").workflow_mode,
            WorkflowMode::Honya,
            "permission policy change must not overwrite workflow mode"
        );
        assert!(ctrl.set_current_workflow_mode(WorkflowMode::Plan));
        assert_eq!(
            ctrl.thread().expect("view").mode,
            "full",
            "workflow mode change must not overwrite permission policy"
        );

        let items = ctrl.picker_items("", "", ModelPickerTexts::default(), &|_| String::new());
        let gemini_item = items
            .iter()
            .find(|i| i.id == "gemini\tgemini-2.5-pro")
            .expect("gemini item");
        assert!(gemini_item.badges.contains(&ModelCapabilityBadge::Vision));
        assert!(
            gemini_item
                .badges
                .contains(&ModelCapabilityBadge::VideoAudio)
        );
        assert!(
            gemini_item
                .badges
                .contains(&ModelCapabilityBadge::Reasoning)
        );
        assert!(gemini_item.supports_effort);

        let haiku_item = items
            .iter()
            .find(|i| i.id == "anthropic\tclaude-haiku-4")
            .expect("haiku item");
        assert!(haiku_item.badges.contains(&ModelCapabilityBadge::Vision));
        assert!(haiku_item.badges.contains(&ModelCapabilityBadge::Fast));
        assert!(
            !haiku_item
                .badges
                .contains(&ModelCapabilityBadge::VideoAudio)
        );

        ctrl.set_model("anthropic\tclaude-haiku-4");
        let video_candidate = MentionCandidate {
            id: "kind:video:01:12-01:24".to_owned(),
            kind: MentionKind::Video,
            token: "@video 01:12-01:24".to_owned(),
            argument: "01:12-01:24".to_owned(),
            detail: "01:12-01:24".to_owned(),
            estimated_tokens: 1_800,
            document_id: None,
            thread_id: None,
        };
        let resolved_video = ctrl.resolve_mention(&video_candidate, 1);
        match resolved_video.payload {
            ContextPayload::VideoClip {
                start_ms,
                end_ms,
                keyframe_fallback,
                ..
            } => {
                assert_eq!(start_ms, Some(72_000));
                assert_eq!(end_ms, Some(84_000));
                assert!(
                    keyframe_fallback,
                    "vision-only model must activate video keyframe fallback"
                );
            }
            other => panic!("unexpected payload: {other:?}"),
        }

        let first = ctrl
            .push_queued(
                "First follow-up",
                vec![resolved_video.to_queued_attachment()],
                QueuedMessageMode::Queue,
            )
            .expect("q1");
        let second = ctrl
            .push_queued("Second follow-up", Vec::new(), QueuedMessageMode::Queue)
            .expect("q2");
        assert!(ctrl.reorder_queued(second.id, 0));
        ctrl.flush_store();

        let reopened = make_ctrl(cfg_path, temp.0.clone());
        reopened.open(&id);
        let reloaded = reopened.thread().expect("reloaded");
        assert_eq!(reloaded.mode, "full");
        assert_eq!(reloaded.workflow_mode, WorkflowMode::Plan);
        assert_eq!(reloaded.reasoning_effort, ReasoningEffort::High);
        assert_eq!(reloaded.queued_messages.len(), 2);
        assert_eq!(reloaded.queued_messages[0].text, "Second follow-up");
        assert_eq!(reloaded.queued_messages[1].text, "First follow-up");
        assert_eq!(reloaded.queued_messages[1].attachments.len(), 1);
        assert!(reopened.remove_queued(first.id).is_some());
        assert_eq!(reopened.queued_messages().len(), 1);
    }

    #[test]
    fn mentions_use_real_ha1_registry_contracts_and_avoid_tab_double_attach() {
        use crate::ApiError;
        use std::sync::Mutex as StdMutex;

        type RecordedCall = (String, Value, bool, Option<String>);
        struct RecordingApi {
            calls: StdMutex<Vec<RecordedCall>>,
        }

        impl AiApiHost for RecordingApi {
            fn call(
                &self,
                caller: &ApiCaller,
                method: &str,
                params: Value,
            ) -> Result<Value, ApiError> {
                self.calls.lock().unwrap().push((
                    method.to_owned(),
                    params.clone(),
                    caller.skills,
                    caller.project.clone(),
                ));
                match method {
                    "selection.get" => Ok(json!({ "selected": [101, 102] })),
                    "styles.list" => Ok(json!({
                        "styles": [{ "name": "Sign-Neon", "fontname": "Noto Sans JP" }]
                    })),
                    "hss.inspect" => Ok(json!({
                        "document": 1,
                        "revision": 3,
                        "isHss": true,
                        "source": "node glow { radius: 2.0 }",
                        "blocks": [{ "name": "op-glow", "kind": "effect" }],
                        "diagnostics": [],
                    })),
                    "media.active" => Ok(json!({
                        "video": { "open": true, "frameShown": 120, "width": 2, "height": 1 },
                        "audio": { "open": true },
                    })),
                    "video.time_of_frame" => {
                        assert_eq!(params["frame"], 120);
                        Ok(json!({ "time": 5_000 }))
                    }
                    "video.frame_at_time" => {
                        assert_eq!(params["time"], 252_400);
                        Ok(json!({ "frame": 6058 }))
                    }
                    "video.frame" => {
                        assert_eq!(params["subtitles"], true);
                        let bgra = hikari_base64::encode(&[0, 0, 255, 255, 0, 255, 0, 255]);
                        Ok(json!({
                            "frame": params["frame"],
                            "width": 2,
                            "height": 1,
                            "format": "bgra",
                            "data": bgra,
                        }))
                    }
                    "skills.list" => Ok(json!({
                        "skills": [{ "skill": "ass-typesetting", "origin": "builtin", "files": ["SKILL.md"] }]
                    })),
                    "skills.read" => {
                        assert_eq!(params["skill"], "ass-typesetting");
                        assert_eq!(params["file"], "SKILL.md");
                        assert!(params.get("name").is_none());
                        Ok(json!({
                            "skill": "ass-typesetting",
                            "file": "SKILL.md",
                            "size": 14,
                            "data": "# Typesetting\n",
                        }))
                    }
                    "lines.list" => {
                        let fields = params["fields"].as_array().expect("fields");
                        assert!(
                            !fields.iter().any(|f| f.as_str() == Some("id")),
                            "id is not a LineField in HA1"
                        );
                        assert_eq!(params["offset"], 249);
                        assert_eq!(params["limit"], 2);
                        Ok(json!({
                            "revision": 1,
                            "total": 400,
                            "lines": [
                                { "id": 500, "row": 250, "style": "Default", "text": "Line 250" },
                                { "id": 501, "row": 251, "style": "Default", "text": "Line 251" },
                            ]
                        }))
                    }
                    "lines.get" => {
                        let fields = params["fields"].as_array().expect("fields");
                        assert!(!fields.iter().any(|f| f.as_str() == Some("id")));
                        Ok(json!({
                            "revision": 1,
                            "lines": [
                                { "id": 101, "text": "Sel A" },
                                { "id": 102, "text": "Sel B" },
                            ]
                        }))
                    }
                    other => panic!("unexpected HA1 operation: {other}"),
                }
            }
        }

        struct ApiTestHost {
            api: Arc<RecordingApi>,
            project: PathBuf,
        }

        impl AgentWorkspaceHost for ApiTestHost {
            fn api(&self) -> Option<Arc<dyn AiApiHost>> {
                Some(self.api.clone())
            }
            fn editing_target(&self) -> Option<u64> {
                Some(1)
            }
            fn all_tabs(&self) -> Vec<u64> {
                vec![1, 2]
            }
            fn document_title(&self, doc_id: u64) -> Option<String> {
                match doc_id {
                    1 => Some("ep04.ass".to_owned()),
                    2 => Some("ep04_jp.ass".to_owned()),
                    _ => None,
                }
            }
            fn project_folder(&self) -> Option<String> {
                Some(self.project.to_string_lossy().into_owned())
            }
        }

        let temp = TempDir::new("ha1-mentions");
        let project = temp.0.join("proj");
        fs::create_dir_all(&project).expect("proj");
        fs::write(project.join("GLOSSARY.md"), "# Terms\n魔王 -> Demon King\n").expect("glossary");

        let api = Arc::new(RecordingApi {
            calls: StdMutex::new(Vec::new()),
        });
        let store = Arc::new(Mutex::new(AiSettingsStore::new(
            hikari_settings::MemoryStorage::default(),
        )));
        store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, false)
            .expect("ai on");
        let features = AiFeatures::new(Arc::clone(&store), AiFeaturePorts::default());
        let host = Arc::new(ApiTestHost {
            api: Arc::clone(&api),
            project: project.clone(),
        });
        let ctrl = AgentController::new(features, Arc::clone(&store), host, Some(temp.0.clone()));
        ctrl.attach(2);
        let attached = ctrl.thread().expect("thread for the attachment").attached;
        assert_eq!(attached.iter().map(|a| a.id).collect::<Vec<_>>(), [2]);
        let _id = ctrl.new_thread().expect("thread");

        let catalog = ctrl.mention_catalog();
        assert_eq!(catalog.playhead_timecode, "00:05.00");
        assert_eq!(catalog.skills, vec!["ass-typesetting"]);
        assert_eq!(catalog.hss_blocks, vec!["op-glow"]);
        assert!(catalog.has_glossary);

        let lines = ctrl.resolve_mention(
            &MentionCandidate {
                id: "kind:lines:250-251".to_owned(),
                kind: MentionKind::Lines,
                token: "@lines 250-251".to_owned(),
                argument: "250-251".to_owned(),
                detail: String::new(),
                estimated_tokens: 480,
                document_id: Some(1),
                thread_id: None,
            },
            1,
        );
        match lines.payload {
            ContextPayload::Lines {
                line_ids,
                serialized,
                ..
            } => {
                assert_eq!(line_ids, vec![500, 501]);
                assert!(serialized.contains("L250 [Default]: Line 250"));
                assert!(serialized.contains("L251 [Default]: Line 251"));
            }
            other => panic!("unexpected lines payload: {other:?}"),
        }

        let skill = ctrl.resolve_mention(
            &MentionCandidate {
                id: "skill:ass-typesetting".to_owned(),
                kind: MentionKind::Skill,
                token: "@skill ass-typesetting".to_owned(),
                argument: "ass-typesetting".to_owned(),
                detail: String::new(),
                estimated_tokens: 450,
                document_id: None,
                thread_id: None,
            },
            2,
        );
        match skill.payload {
            ContextPayload::Skill { body, .. } => assert_eq!(body, "# Typesetting\n"),
            other => panic!("unexpected skill payload: {other:?}"),
        }

        let frame = ctrl.resolve_mention(
            &MentionCandidate {
                id: "kind:frame:04:12.40".to_owned(),
                kind: MentionKind::Frame,
                token: "@frame 04:12.40".to_owned(),
                argument: "04:12.40".to_owned(),
                detail: String::new(),
                estimated_tokens: 360,
                document_id: None,
                thread_id: None,
            },
            3,
        );
        match frame.payload {
            ContextPayload::Frame {
                media_type,
                base64,
                width,
                height,
                ..
            } => {
                assert_eq!(width, 2);
                assert_eq!(height, 1);
                assert_eq!(media_type.as_deref(), Some("image/png"));
                let bytes = hikari_base64::decode(base64.expect("png b64").as_bytes()).unwrap();
                assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
            }
            other => panic!("unexpected frame payload: {other:?}"),
        }

        let hss = ctrl.resolve_mention(
            &MentionCandidate {
                id: "hss:op-glow".to_owned(),
                kind: MentionKind::Hss,
                token: "@hss op-glow".to_owned(),
                argument: "op-glow".to_owned(),
                detail: String::new(),
                estimated_tokens: 340,
                document_id: Some(1),
                thread_id: None,
            },
            4,
        );
        match hss.payload {
            ContextPayload::Hss { serialized, .. } => {
                assert!(serialized.contains("op-glow"));
            }
            other => panic!("unexpected hss payload: {other:?}"),
        }

        let tab = ctrl.resolve_mention(
            &MentionCandidate {
                id: "tab:2".to_owned(),
                kind: MentionKind::Tab,
                token: "@tab ep04_jp.ass".to_owned(),
                argument: "ep04_jp.ass".to_owned(),
                detail: String::new(),
                estimated_tokens: 640,
                document_id: Some(2),
                thread_id: None,
            },
            5,
        );
        assert_eq!(tab.label, "@tab ep04_jp.ass");
        assert!(
            ctrl.thread().expect("thread").attached.is_empty(),
            "resolving @tab must not double-attach to thread.attached before submission"
        );

        store
            .lock()
            .expect("settings")
            .set(
                setting_ids::AI_EXCLUDE,
                SettingValue::List(vec!["GLOSSARY.md".to_owned()]),
            )
            .expect("exclude glossary");
        let excluded_glossary = ctrl.resolve_mention(
            &MentionCandidate {
                id: "kind:glossary:".to_owned(),
                kind: MentionKind::Glossary,
                token: "@glossary".to_owned(),
                argument: String::new(),
                detail: String::new(),
                estimated_tokens: 600,
                document_id: None,
                thread_id: None,
            },
            6,
        );
        match excluded_glossary.payload {
            ContextPayload::Glossary {
                serialized,
                locked_terms,
                ..
            } => {
                assert!(serialized.is_empty());
                assert_eq!(locked_terms, 0);
            }
            other => panic!("unexpected glossary payload: {other:?}"),
        }
    }

    #[test]
    fn swarm_notifications_update_controller_snapshot_with_isolated_topic_callback() {
        let temp = TempDir::new("swarm-topic");
        let ctrl = controller_in(&temp.0);

        let swarm_events = Arc::new(AtomicUsize::new(0));
        let thread_events = Arc::new(AtomicUsize::new(0));
        let threads_events = Arc::new(AtomicUsize::new(0));
        let stream_events = Arc::new(AtomicUsize::new(0));

        let sw = Arc::clone(&swarm_events);
        ctrl.on_swarm_changed(Arc::new(move || {
            sw.fetch_add(1, Ordering::Relaxed);
        }));
        let te = Arc::clone(&thread_events);
        ctrl.on_thread_changed(Arc::new(move || {
            te.fetch_add(1, Ordering::Relaxed);
        }));
        let tse = Arc::clone(&threads_events);
        ctrl.on_threads_changed(Arc::new(move || {
            tse.fetch_add(1, Ordering::Relaxed);
        }));
        let se = Arc::clone(&stream_events);
        ctrl.on_stream_chunk(Arc::new(move || {
            se.fetch_add(1, Ordering::Relaxed);
        }));

        let engine = ctrl.engine().expect("engine");
        engine.handle_swarm_event(&json!({
            "event": "title_updated",
            "swarmId": "swarm-1",
            "title": "Ep 04 Swarm",
            "goal": { "title": "Ship Ep 04", "line": "TL + TS + QC" }
        }));
        engine.handle_swarm_event(&json!({
            "event": "board_posted",
            "swarmId": "swarm-1",
            "message": {
                "seq": 1,
                "timestampMs": 42,
                "from": "coordinator",
                "channel": "#general",
                "mentions": ["tl-1"],
                "body": "@tl-1 translate Act 1"
            }
        }));

        assert_eq!(swarm_events.load(Ordering::Relaxed), 2);
        assert_eq!(thread_events.load(Ordering::Relaxed), 0);
        assert_eq!(threads_events.load(Ordering::Relaxed), 0);
        assert_eq!(stream_events.load(Ordering::Relaxed), 0);

        let snap = ctrl.active_swarm_snapshot().expect("active swarm");
        assert_eq!(snap.swarm_id, "swarm-1");
        assert_eq!(snap.title, "Ep 04 Swarm");
        assert_eq!(snap.board_head_seq, 1);
        assert_eq!(snap.board.len(), 1);
    }

    #[test]
    fn locking_a_term_never_replaces_a_glossary_it_cant_read() {
        let entry = HonyaBibleEntry {
            term: "結界".to_owned(),
            translation: "Barrier".to_owned(),
            policy: HonyaTermPolicy::Locked,
            notes: None,
            proposed_by: None,
            conflict: false,
        };
        for unreadable in [
            "# Glossary\n\n<!-- honya:data\n{\"terms\": [{\"jp_term\": \"魔王\", \"translated_term\": \"Demon King\"},]}\nhonya:data -->\n",
            "<!-- honya:data\n{\"terms\": []}\n",
            "<!-- honya:data\n{\"terms\": {\"魔王\": \"Demon King\"}}\nhonya:data -->\n",
            "| Source | Target |\n|---|---|\n| 魔王 | Demon King |\n",
            "魔王: Demon King\n",
        ] {
            assert_eq!(
                upsert_locked_honya_glossary_markdown(unreadable, &entry),
                None,
                "{unreadable}"
            );
        }
        for (existing, terms) in [("", 1), ("# Terms\n魔王 -> Demon King\n", 2)] {
            let updated = upsert_locked_honya_glossary_markdown(existing, &entry).expect("updated");
            assert_eq!(parse_honya_glossary_markdown(&updated).len(), terms);
        }
    }

    #[test]
    fn persist_honya_locked_term_preserves_other_terms_metadata_and_uses_unreviewed_write() {
        use crate::ApiError;

        struct RecordingHonyaApi {
            initial_glossary: String,
            writes: Mutex<Vec<(bool, String, String)>>,
        }
        impl AiApiHost for RecordingHonyaApi {
            fn call(
                &self,
                caller: &ApiCaller,
                operation: &str,
                params: Value,
            ) -> Result<Value, ApiError> {
                match operation {
                    "translation.project" => Ok(json!({
                        "folder": "ep04",
                        "files": [
                            { "name": "PROJECT.md", "data": "# Project\n" },
                            { "name": "GLOSSARY.md", "data": self.initial_glossary }
                        ]
                    })),
                    "translation.project_write" => {
                        let file = params["file"].as_str().unwrap_or("").to_owned();
                        let data = params["data"].as_str().unwrap_or("").to_owned();
                        self.writes
                            .lock()
                            .expect("writes")
                            .push((caller.reviewed, file, data));
                        Ok(json!({ "file": "GLOSSARY.md", "size": 1 }))
                    }
                    other => Err(ApiError::new("unknown", other)),
                }
            }
        }
        struct ApiHost {
            project: String,
            api: Arc<dyn AiApiHost>,
        }
        impl AgentWorkspaceHost for ApiHost {
            fn project_folder(&self) -> Option<String> {
                Some(self.project.clone())
            }
            fn api(&self) -> Option<Arc<dyn AiApiHost>> {
                Some(Arc::clone(&self.api))
            }
        }

        let initial_glossary = concat!(
            "# Glossary\n\n",
            "| Source | Target | Category | Policy | Keep as is | Forbidden | Notes |\n",
            "|---|---|---|---|---|---|---|\n",
            "| 魔王 | Demon King | title | hard_locked | — | Devil Lord | Keep capitalized |\n\n",
            "<!-- honya:data\n",
            "{\n",
            "  \"version\": 2,\n",
            "  \"show\": \"Frieren\",\n",
            "  \"terms\": [\n",
            "    {\n",
            "      \"jp_term\": \"魔王\",\n",
            "      \"translated_term\": \"Demon King\",\n",
            "      \"romaji\": \"maou\",\n",
            "      \"category\": \"title\",\n",
            "      \"policy\": \"hard_locked\",\n",
            "      \"protected\": true,\n",
            "      \"do_not_translate\": false,\n",
            "      \"forbidden_translations\": [\"Devil Lord\"],\n",
            "      \"context_rule\": \"Always capitalize\",\n",
            "      \"gloss\": \"Primary antagonist\",\n",
            "      \"custom_tag\": \"keep-me\"\n",
            "    },\n",
            "    {\n",
            "      \"jp_term\": \"結界\",\n",
            "      \"translated_term\": \"Ward\",\n",
            "      \"romaji\": \"kekkai\",\n",
            "      \"category\": \"magic\",\n",
            "      \"policy\": \"preferred\",\n",
            "      \"protected\": false,\n",
            "      \"do_not_translate\": false,\n",
            "      \"forbidden_translations\": [\"Shield\"],\n",
            "      \"context_rule\": \"Spell dome\",\n",
            "      \"gloss\": \"Defensive spell\",\n",
            "      \"extra_meta\": 42\n",
            "    }\n",
            "  ]\n",
            "}\n",
            "honya:data -->\n"
        );
        let api = Arc::new(RecordingHonyaApi {
            initial_glossary: initial_glossary.to_owned(),
            writes: Mutex::new(Vec::new()),
        });
        let temp = TempDir::new("honya-lock-preserve");
        let store = Arc::new(Mutex::new(AiSettingsStore::new(
            hikari_settings::MemoryStorage::default(),
        )));
        let features = AiFeatures::new(Arc::clone(&store), AiFeaturePorts::default());
        let host: Arc<dyn AgentWorkspaceHost> = Arc::new(ApiHost {
            project: temp.0.to_string_lossy().into_owned(),
            api: api.clone(),
        });
        let ctrl = AgentController::new(features, store, host, Some(temp.0.clone()));

        ctrl.persist_honya_locked_term(&HonyaBibleEntry {
            term: "結界".to_owned(),
            translation: "Barrier".to_owned(),
            policy: HonyaTermPolicy::Locked,
            notes: None,
            proposed_by: Some("tl-act1".to_owned()),
            conflict: false,
        })
        .expect("persist lock");

        let writes = api.writes.lock().expect("writes");
        assert_eq!(writes.len(), 1);
        let (reviewed, file, written) = &writes[0];
        assert!(
            !reviewed,
            "user-initiated Lock must write unreviewed atomically"
        );
        assert_eq!(file, "GLOSSARY.md");
        assert!(
            written.contains(
                "| Source | Target | Category | Policy | Keep as is | Forbidden | Notes |"
            )
        );
        assert!(written.contains(
            "| 結界 | Barrier | magic | hard_locked | — | Shield | Spell dome · Defensive spell |"
        ));

        let data = extract_honya_data_json(written).expect("honya data json");
        assert_eq!(data["version"], 2);
        assert_eq!(data["show"], "Frieren");
        let terms = data["terms"].as_array().expect("terms array");
        assert_eq!(
            terms.len(),
            2,
            "locking 1 term must not drop existing terms"
        );
        assert_eq!(terms[0]["jp_term"], "魔王");
        assert_eq!(terms[0]["romaji"], "maou");
        assert_eq!(terms[0]["custom_tag"], "keep-me");
        assert_eq!(terms[1]["jp_term"], "結界");
        assert_eq!(terms[1]["translated_term"], "Barrier");
        assert_eq!(terms[1]["policy"], "hard_locked");
        assert_eq!(terms[1]["protected"], true);
        assert_eq!(terms[1]["romaji"], "kekkai");
        assert_eq!(terms[1]["category"], "magic");
        assert_eq!(terms[1]["forbidden_translations"], json!(["Shield"]));
        assert_eq!(terms[1]["context_rule"], "Spell dome");
        assert_eq!(terms[1]["gloss"], "Defensive spell");
        assert_eq!(terms[1]["extra_meta"], 42);
    }
}
