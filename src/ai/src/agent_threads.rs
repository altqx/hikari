use crate::compaction::apply_compaction;
use crate::mentions::queued_attachments_to_prompt_parts;
use crate::policy::{
    AgentMode, Decision, Risk, agent_mode_from_id, agent_mode_id, agent_mode_rank, allowance_key,
    always_ask, asks_permission, decide, decide_mcp, is_change, is_git_change, is_staging,
    judge_request, judge_verdict, string_at, user_only_setting,
};
pub use crate::policy::{MCP_CALL_OPERATION, PLUGIN_TOOL_OPERATION};
use crate::providers::{
    AiError, Capabilities, Config, ConfigStore, ErrorKind, KeyStore, Model, ModelRef, Preset,
    ReasoningEffort, Role, SearchService, StreamEvent, StreamId, context_window_of, cost_of,
    effective_capabilities_of, error_kind_id, external_agent_of, infer_capabilities_for_model,
    price_of, search_service_id, supports_reasoning_effort,
};
use crate::requests::{AiRequests, EventSink, request_error, usage_of};
use crate::sidecar_host::{
    SessionAdmission, SessionAdmit, SessionWithdraw, SidecarError, SidecarRequest, SidecarResult,
    SidecarState, WeakSidecarHost, rpc,
};
use crate::swarm::swarm_scopes_overlap;
use crate::tasks::{
    AgentTask, MAX_RUNNING_CHILDREN, TaskAsk, TaskRefusal, TaskScope, TaskStatus, check_task,
    child_system, outside_scope, task_refusal_id, task_status_id, worker_system,
};
use crate::thread::{
    AgentThread, EpisodeGroupingPlan, QueuedAttachment, QueuedMessage, QueuedMessageMode,
    ThreadFilter, ThreadGroup, ThreadKind, ThreadRepository, ThreadSearchHit, WorkflowMode,
    derive_preview, is_group_tucked, is_valid_group_id, plan_episode_auto_grouping,
};
use crate::{AiApiHost, ApiCaller, ApiError, SettledCall, api_errors};
use hikari_document::{DocumentId, LineId};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const AGENT_PROVIDER_PREFIX: &str = "agent:";
pub const DEFAULT_CONTEXT_TOKENS: i64 = 128_000;
pub const ESTIMATE_FROM: usize = 3;
pub const TASK_RESULT_CHARS: usize = 12_000;

const TASK_REQUEST: &str = "_hikari/task.request";
mod swarm_turns;

const TASK_CAPABILITIES: &str = "_hikari/task.capabilities";
const TASK_STATUS: &str = "_hikari/task.status";
const TASK_WAIT: &str = "_hikari/task.wait";
const TASK_CANCEL: &str = "_hikari/task.cancel";

const DEFAULT_WAIT_MS: u64 = 600_000;
const MAX_WAIT_MS: u64 = 1_800_000;
const CANCEL_WAIT_MS: u64 = 10_000;
const OUTPUT_CHARS: usize = 4_000;
const TITLE_CHARS: usize = 60;
const PROPOSAL_TEXT_CHARS: usize = 300;

const SYSTEM_PROMPT: &str = "You are Hikari AI, the assistant in HikariSub, a subtitle editor. You read and edit the user's subtitles only through your tools. Read the Lines before you change them, keep the user's style and override tags, and edit with document_apply: name each change for the user, such as \"Shortened 2 Lines\". Your changes wait in the user's review until they keep or undo them. Some actions need the user's approval; when one is denied, don't try it again: ask what they want. When the work has steps, show them with update_plan. Answer briefly.";

const FROM_SUMMARY: &str = "We are carrying on from an earlier conversation. My next message follows on from your summary of it.";
const SIGNED_OUT: &str = "signedOut";
const NO_JUDGE: &str = "Auto has no judge model without a provider, so it asks you.";

#[derive(Debug, Clone)]
pub struct AgentDefaults {
    pub mode: AgentMode,
    pub thread_cap: f64,
    pub daily_cap: f64,
    pub auto_compact: bool,
}

impl Default for AgentDefaults {
    fn default() -> Self {
        Self {
            mode: AgentMode::Auto,
            thread_cap: 2.0,
            daily_cap: 10.0,
            auto_compact: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentAnswer {
    AllowOnce,
    AllowInThread,
    Deny,
    AskAgain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewindError {
    ThreadNotFound,
    ThreadRunning,
    MissingTurn,
    MissingCheckpoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindTurnInfo {
    pub turn_index: usize,
    pub review_turn: u64,
    pub prompt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentModelsFailureKind {
    NoComponent,
    Refused,
    TimedOut,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentModelsFailure {
    pub kind: AgentModelsFailureKind,
    pub detail: String,
}

pub type AgentModelsResult = Result<Vec<Model>, AgentModelsFailure>;

#[derive(Debug, Clone)]
pub struct AgentAsk {
    pub id: u64,
    pub thread: String,
    pub kind: Decision,
    pub operation: String,
    pub params: Value,
    pub reason: String,
    pub document: Option<DocumentId>,
    pub stale: bool,
}

/// Object-safe bridge from [`AgentThreads`] to [`AiRequests`].
pub trait AgentRequestsPort: Send + Sync {
    fn caching(&self) -> bool;
    fn web_search(&self) -> bool;
    fn search_service(&self) -> Option<SearchService>;
    fn wire_provider(&self, provider_id: &str, project: &str) -> String;
    fn end_conversation(&self, provider_id: &str, cache_key: &str, project: &str);
    fn complete(&self, role: Role, request: Value, sink: EventSink) -> StreamId;
    fn cancel(&self, id: StreamId);
    fn host(&self) -> Option<WeakSidecarHost>;
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> AgentRequestsPort
    for AiRequests<C, K>
{
    fn caching(&self) -> bool {
        AiRequests::caching(self)
    }

    fn web_search(&self) -> bool {
        AiRequests::web_search(self)
    }

    fn search_service(&self) -> Option<SearchService> {
        AiRequests::search_service(self)
    }

    fn wire_provider(&self, provider_id: &str, project: &str) -> String {
        AiRequests::wire_provider(self, provider_id, project)
    }

    fn end_conversation(&self, provider_id: &str, cache_key: &str, project: &str) {
        AiRequests::end_conversation(self, provider_id, cache_key, project);
    }

    fn complete(&self, role: Role, request: Value, sink: EventSink) -> StreamId {
        AiRequests::complete(self, role, request, sink, "")
    }

    fn cancel(&self, id: StreamId) {
        AiRequests::cancel(self, id);
    }

    fn host(&self) -> Option<WeakSidecarHost> {
        AiRequests::host(self)
    }
}

pub type RequestsProvider = Arc<dyn Fn() -> Option<Arc<dyn AgentRequestsPort>> + Send + Sync>;
pub type HostProvider = Arc<dyn Fn() -> Option<WeakSidecarHost> + Send + Sync>;
pub type ConfigProvider = Arc<dyn Fn() -> Option<Config> + Send + Sync>;
pub type DefaultsProvider = Arc<dyn Fn() -> AgentDefaults + Send + Sync>;
pub type BeginTurnFn = Arc<dyn Fn(&str, &str, u64) -> u64 + Send + Sync>;
pub type ReviewChangeFn = Arc<dyn Fn(DocumentId, &str) -> Option<u64> + Send + Sync>;
pub type EditingTargetFn = Arc<dyn Fn() -> Option<DocumentId> + Send + Sync>;
pub type DocumentTitleFn = Arc<dyn Fn(DocumentId) -> String + Send + Sync>;
pub type SafeFoldersFn = Arc<dyn Fn() -> Vec<String> + Send + Sync>;
pub type ProjectFn = Arc<dyn Fn() -> String + Send + Sync>;
pub type AgentRefusalFn = Arc<dyn Fn(&str) -> String + Send + Sync>;
pub type InstructionsFn = Arc<dyn Fn(&str) -> String + Send + Sync>;
pub type ScriptNeedsFn = Arc<dyn Fn(&str) -> Value + Send + Sync>;
pub type AgentsListFn = Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>;
pub type ScopeCharsFn = Arc<dyn Fn(&TaskScope) -> usize + Send + Sync>;
pub type NowMsFn = Arc<dyn Fn() -> i64 + Send + Sync>;
pub type TodayIsoFn = Arc<dyn Fn() -> String + Send + Sync>;
pub type ThreadChangedCb = Arc<dyn Fn(&str) + Send + Sync>;
pub type ThreadsChangedCb = Arc<dyn Fn() + Send + Sync>;
pub type AskedCb = Arc<dyn Fn(u64) + Send + Sync>;
pub type SummarisedCb = Arc<dyn Fn(&str, &str) + Send + Sync>;
pub type SwarmEventCb = Arc<dyn Fn(&Value) + Send + Sync>;
pub type SwarmsLostCb = Arc<dyn Fn() + Send + Sync>;
type ModelsDoneBox = Box<dyn FnOnce(AgentModelsResult) + Send + 'static>;
type WithdrawBox = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
pub struct AgentWiring {
    pub requests: Option<RequestsProvider>,
    pub agent_host: Option<HostProvider>,
    pub config: Option<ConfigProvider>,
    pub api: Option<Arc<dyn AiApiHost>>,
    pub defaults: Option<DefaultsProvider>,
    pub begin_turn: Option<BeginTurnFn>,
    pub review_change: Option<ReviewChangeFn>,
    pub editing_target: Option<EditingTargetFn>,
    pub document_title: Option<DocumentTitleFn>,
    pub safe_folders: Option<SafeFoldersFn>,
    pub project: Option<ProjectFn>,
    pub agent_refusal: Option<AgentRefusalFn>,
    pub instructions: Option<InstructionsFn>,
    pub script_needs: Option<ScriptNeedsFn>,
    pub agents: Option<AgentsListFn>,
    pub scope_chars: Option<ScopeCharsFn>,
    pub now_ms: Option<NowMsFn>,
    pub today_iso: Option<TodayIsoFn>,
}

struct Run {
    request: u64,
    stopped_for: String,
    tool_by_call_id: HashMap<String, String>,
    tool_started_ms: HashMap<String, i64>,
    answer_start: Option<(usize, usize)>,
    web_calls: BTreeSet<String>,
    search_failure_shown: bool,
    compaction: bool,
    compaction_failure: String,
    finishing: bool,
}

impl Run {
    fn new(request: u64, compaction: bool) -> Self {
        Self {
            request,
            stopped_for: String::new(),
            tool_by_call_id: HashMap::new(),
            tool_started_ms: HashMap::new(),
            answer_start: None,
            web_calls: BTreeSet::new(),
            search_failure_shown: false,
            compaction,
            compaction_failure: String::new(),
            finishing: false,
        }
    }
}

struct TaskWait {
    id: u64,
    parent: String,
    task: String,
    request: Arc<SidecarRequest>,
    done: Arc<(Mutex<bool>, Condvar)>,
}

type EstimateAnswer = Box<dyn FnOnce(bool) + Send + 'static>;

struct Held {
    request: Arc<SidecarRequest>,
    answered: EstimateAnswer,
}

struct EstimatedTask {
    worker: Option<swarm_turns::WorkerKey>,
    tokens: usize,
    cost: Option<f64>,
    held: Option<Held>,
}

struct Estimate {
    parent: String,
    for_workers: bool,
    tasks: Vec<EstimatedTask>,
}

impl Estimate {
    fn is_held(&self) -> bool {
        self.tasks.iter().any(|task| task.held.is_some())
    }

    fn join(&mut self, tasks: impl IntoIterator<Item = EstimatedTask>) {
        for task in tasks {
            match self.tasks.iter_mut().find(|t| t.worker == task.worker) {
                Some(known) if task.held.is_some() => *known = task,
                Some(_) => {}
                None => self.tasks.push(task),
            }
        }
    }

    fn into_answers(self) -> impl Iterator<Item = EstimateAnswer> {
        let held = self.tasks.into_iter().filter_map(|task| task.held);
        held.map(|held| held.answered)
    }

    fn write_to(&self, item: &mut Value) {
        item["children"] = json!(self.tasks.len());
        item["tokens"] = json!(self.tasks.iter().map(|task| task.tokens).sum::<usize>());
        let cost: Option<f64> = self.tasks.iter().map(|task| task.cost).sum();
        if let Some(cost) = cost {
            item["cost"] = json!(cost);
        } else if let Some(fields) = item.as_object_mut() {
            fields.remove("cost");
        }
    }
}

struct Inner {
    threads: BTreeMap<String, AgentThread>,
    groups: Vec<ThreadGroup>,
    runs: HashMap<String, Run>,
    attached: HashMap<String, Vec<DocumentId>>,
    asks: BTreeMap<u64, AgentAsk>,
    waiting: HashMap<u64, SessionAdmit>,
    compact_after: HashMap<String, String>,
    prompt_extras: HashMap<String, Vec<Value>>,
    task_waits: Vec<TaskWait>,
    estimates: BTreeMap<u64, Estimate>,
    worker_turns: HashMap<String, swarm_turns::WorkerTurn>,
    approved_workers: HashSet<swarm_turns::WorkerKey>,
    results: HashMap<String, Vec<String>>,
    estimated_turn: HashMap<String, u64>,
    declined_turns: BTreeSet<String>,
    next_ask: u64,
    next_wait: u64,
    next_id: u64,
    next_queued_id: u64,
    next_group_id: u64,
    host: Option<WeakSidecarHost>,
    live: BTreeSet<String>,
    on_thread_changed: Option<ThreadChangedCb>,
    on_stream_chunk: Option<ThreadChangedCb>,
    on_threads_changed: Option<ThreadsChangedCb>,
    on_asked: Option<AskedCb>,
    on_summarised: Option<SummarisedCb>,
    on_swarm_event: Option<SwarmEventCb>,
    on_swarms_lost: Option<SwarmsLostCb>,
    on_ui_focus: Option<UiFocusCb>,
}

pub type UiFocusCb = Arc<dyn Fn(&str, crate::follow::UiFocusHint) + Send + Sync>;

type GitGate = Box<dyn FnOnce() + Send>;

enum Withdrawal {
    NotYet,
    Withdrawn,
    Then(WithdrawBox),
}

fn work_on_git_gates() -> mpsc::Sender<GitGate> {
    let (gates, waiting) = mpsc::channel::<GitGate>();
    thread::spawn(move || {
        for gate in waiting {
            gate();
        }
    });
    gates
}

struct AgentThreadsState {
    wiring: AgentWiring,
    git_gates: mpsc::Sender<GitGate>,
    store: Option<Mutex<ThreadRepository>>,
    inner: Mutex<Inner>,
}

/// Orchestrates AI agent threads, permission gating, proposals, compaction, and sub-agent tasks.
#[derive(Clone)]
pub struct AgentThreads {
    state: Arc<AgentThreadsState>,
}

fn turn_stopped() -> ApiError {
    let message = "This turn has stopped; make no more changes.";
    ApiError::new(api_errors::REFUSED, message)
}

fn model_supports_effort(cfg: Option<&Config>, model: &ModelRef) -> bool {
    if let Some(agent) = external_agent_of(model) {
        let base = Capabilities {
            tools: true,
            vision: matches!(agent, "claude" | "codex"),
            reasoning: matches!(agent, "claude" | "codex"),
            ..Capabilities::default()
        };
        let caps = infer_capabilities_for_model(
            if model.model_id.is_empty() {
                agent
            } else {
                &model.model_id
            },
            base,
        );
        return supports_reasoning_effort(model, caps);
    }
    let caps = cfg
        .and_then(|c| c.provider(&model.provider_id))
        .map(|p| effective_capabilities_of(p, &model.model_id))
        .unwrap_or_else(|| infer_capabilities_for_model(&model.model_id, Capabilities::default()));
    supports_reasoning_effort(model, caps)
}

fn clipped(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut cut = limit;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text[..cut].to_owned()
}

fn is_batch_edit_tool(tool: &str) -> bool {
    matches!(
        tool,
        "document_script" | "document.script" | "hss_patch" | "hss.patch"
    )
}

fn clipped_batch_output(output: &str) -> String {
    if output.len() <= OUTPUT_CHARS {
        return output.to_owned();
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_str(output) else {
        return clipped(output, OUTPUT_CHARS);
    };
    for unshown in ["logs", "returnValue", "inserted", "diagnostics"] {
        fields.remove(unshown);
    }
    let mut kept = Value::Object(fields);
    for list in ["sample", "warnings"] {
        while kept.to_string().len() > OUTPUT_CHARS
            && kept
                .get_mut(list)
                .and_then(Value::as_array_mut)
                .is_some_and(|entries| entries.pop().is_some())
        {}
    }
    clipped(&kept.to_string(), OUTPUT_CHARS)
}

fn running_batch_edit<'a>(items: &'a mut [Value], tool: &str, name: &str) -> Option<&'a mut Value> {
    let mut running = items.iter_mut().filter(|item| {
        let input = item.get("input").unwrap_or(&Value::Null);
        let label = match tool {
            "document_script" => input
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("Run document_script"),
            _ => string_at(input, "name"),
        };
        string_at(item, "kind") == "tool"
            && string_at(item, "status") == "running"
            && string_at(item, "tool").replace('.', "_") == tool
            && label == name
    });
    let found = running.next()?;
    running.next().is_none().then_some(found)
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    clipped(line, TITLE_CHARS)
}

fn tool_name(operation: &str) -> String {
    operation.replace('.', "_")
}

fn model_json(model: &ModelRef) -> Value {
    json!({
        "providerId": model.provider_id,
        "model": model.model_id,
    })
}

fn is_web_tool(tool: &str) -> bool {
    tool == "web_search" || tool == "web_fetch"
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn without_images(mut message: Value) -> Value {
    if let Some(parts) = message.get("parts").and_then(Value::as_array) {
        let kept: Vec<Value> = parts
            .iter()
            .map(|part| {
                if string_at(part, "type") == "image" {
                    json!({ "type": "text", "text": "[an image the user attached]" })
                } else {
                    part.clone()
                }
            })
            .collect();
        if let Some(obj) = message.as_object_mut() {
            obj.insert("parts".to_owned(), Value::Array(kept));
        }
    }
    message
}

fn urls_of(tool: &str, output: &str) -> Value {
    let Ok(parsed) = serde_json::from_str::<Value>(output) else {
        return json!([]);
    };
    if !parsed.is_object() {
        return json!([]);
    }
    let mut urls = Vec::new();
    if tool == "web_fetch" {
        let url = string_at(&parsed, "url");
        if !url.is_empty() {
            urls.push(json!(url));
        }
        return Value::Array(urls);
    }
    if let Some(results) = parsed.get("results").and_then(Value::as_array) {
        for r in results {
            let url = string_at(r, "url");
            if !url.is_empty() {
                urls.push(json!(url));
            }
        }
    }
    Value::Array(urls)
}

fn drop_search_results(thread: &mut AgentThread, calls: &BTreeSet<String>) {
    if calls.is_empty() {
        return;
    }
    for message in &mut thread.history {
        let Some(parts) = message.get_mut("parts").and_then(Value::as_array_mut) else {
            continue;
        };
        for part in parts {
            if string_at(part, "type") == "toolResult"
                && calls.contains(string_at(part, "callId"))
                && let Some(obj) = part.as_object_mut()
            {
                obj.insert(
                    "content".to_owned(),
                    json!("The search results aren't kept after the turn."),
                );
            }
        }
    }
}

fn offset_at(val: &Value, key: &str) -> Option<usize> {
    let n = val.get(key)?.as_i64()?;
    (n >= 0).then_some(n as usize)
}

fn item_with_mut<'a>(
    thread: &'a mut AgentThread,
    key: &str,
    value: &Value,
) -> Option<&'a mut Value> {
    thread
        .items
        .iter_mut()
        .rev()
        .find(|item| item.get(key) == Some(value))
}

fn ask_area(operation: &str) -> &'static str {
    if operation == "document.apply" {
        "subtitles"
    } else if operation == "settings.set" {
        "settings"
    } else if operation == "commands.run" {
        "command"
    } else if operation == MCP_CALL_OPERATION {
        "mcp"
    } else if operation == PLUGIN_TOOL_OPERATION || operation.starts_with("plugins.") {
        "plugin"
    } else if operation.starts_with("files.") {
        "files"
    } else if operation.starts_with("automation.") {
        "automation"
    } else {
        "other"
    }
}

fn proposed_line_ids(edits: &[Value]) -> Vec<i64> {
    let mut ids = Vec::new();
    for edit in edits {
        let op = string_at(edit, "op");
        if op != "insert_line"
            && let Some(line) = edit.get("line").and_then(Value::as_i64)
        {
            ids.push(line);
        }
    }
    ids
}

fn proposal_row(edit: &Value, lines: &BTreeMap<i64, Value>) -> Value {
    let op = string_at(edit, "op");
    let mut row = Map::new();
    let mut before = String::new();
    if op != "insert_line"
        && let Some(id) = edit.get("line").and_then(Value::as_i64)
    {
        row.insert("line".to_owned(), json!(id));
        if let Some(found) = lines.get(&id) {
            if let Some(r) = found.get("row") {
                row.insert("row".to_owned(), r.clone());
            }
            before = clipped(string_at(found, "text"), PROPOSAL_TEXT_CHARS);
        }
    }
    let fields = edit.get("fields").and_then(Value::as_object);
    let text = fields.and_then(|f| f.get("text")).and_then(Value::as_str);
    if op == "set_line" || op == "insert_line" {
        row.insert(
            "change".to_owned(),
            json!(if op == "set_line" {
                "edited"
            } else {
                "inserted"
            }),
        );
        if let Some(after) = text {
            if op == "set_line" {
                row.insert("before".to_owned(), json!(before));
            }
            row.insert(
                "after".to_owned(),
                json!(clipped(after, PROPOSAL_TEXT_CHARS)),
            );
        }
        let mut others = Vec::new();
        if let Some(f) = fields {
            for k in f.keys() {
                if k != "text" {
                    others.push(k.as_str());
                }
            }
        }
        if !others.is_empty() {
            row.insert("fields".to_owned(), json!(others.join(", ")));
        }
    } else if op == "delete_line" || op == "move_line" {
        row.insert(
            "change".to_owned(),
            json!(if op == "delete_line" {
                "deleted"
            } else {
                "moved"
            }),
        );
        row.insert("before".to_owned(), json!(before));
    } else {
        row.insert("change".to_owned(), json!("other"));
        let mut what = op.to_owned();
        for key in ["key", "name", "style"] {
            let v = string_at(edit, key);
            if !v.is_empty() {
                what.push(' ');
                what.push_str(v);
                break;
            }
        }
        row.insert("what".to_owned(), json!(what));
    }
    Value::Object(row)
}

fn refusal_text(refusal: TaskRefusal) -> &'static str {
    match refusal {
        TaskRefusal::Depth => "A sub-agent can't hand work to another agent; do the work yourself.",
        TaskRefusal::TooManyChildren => {
            "4 sub-agents already run for this thread. Wait for one to finish, or do this part yourself."
        }
        TaskRefusal::ModeEscalation => "A sub-agent's mode can't be broader than this thread's.",
        TaskRefusal::CostCap => {
            "This thread is over its cost cap, so no sub-agent starts. Only the user can raise the cap."
        }
        TaskRefusal::DailyCap => "Today's AI cost cap is reached, so no sub-agent starts.",
        TaskRefusal::ScopeOverlap => {
            "That scope overlaps a running sub-agent's. Give each running sub-agent Lines no other one has."
        }
        TaskRefusal::InvalidScope => {
            "The scope needs a Document this thread may edit, as documents_list gives it, and Line ids in it."
        }
        TaskRefusal::NoTarget => "No such target. agent_capabilities lists the ones that work now.",
        TaskRefusal::Declined => {
            "The user didn't start more sub-agents in this turn. Do the work yourself, or ask them."
        }
        TaskRefusal::NotFound => "This thread has no task with that id.",
        TaskRefusal::Stopped => "This turn has stopped; start no sub-agents.",
    }
}

fn refuse_task(request: &SidecarRequest, refusal: TaskRefusal) {
    request.fail(
        rpc::TASK_REFUSED,
        refusal_text(refusal),
        json!({ "code": task_refusal_id(refusal) }),
    );
}

fn ints_at(object: &Value, key: &str) -> Vec<i64> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

fn current_turn(thread: &AgentThread) -> u64 {
    for item in thread.items.iter().rev() {
        if string_at(item, "kind") == "user"
            && item.get("steered").is_none()
            && let Some(t) = item.get("turn").and_then(Value::as_u64)
        {
            return t;
        }
    }
    0
}

fn is_prompt(message: &Value) -> bool {
    string_at(message, "author") == "user"
        && !message
            .get("parts")
            .and_then(Value::as_array)
            .is_some_and(|parts| {
                parts
                    .iter()
                    .any(|part| matches!(string_at(part, "type"), "toolResult" | "videoReadOutput"))
            })
}

fn prompt_positions(history: &[Value]) -> Vec<usize> {
    history
        .iter()
        .enumerate()
        .filter(|(_, message)| is_prompt(message))
        .map(|(idx, _)| idx)
        .collect()
}

fn history_len_before_turn(
    user_items: &[(usize, Option<usize>)],
    history: &[Value],
    turn_index: usize,
) -> usize {
    let next_start_not_summarised = user_items[turn_index..]
        .iter()
        .find_map(|&(_, start)| start.filter(|&start| start <= history.len()));
    next_start_not_summarised.unwrap_or_else(|| {
        if turn_index == 0 {
            0
        } else {
            prompt_positions(history)
                .get(turn_index)
                .copied()
                .unwrap_or(history.len())
        }
    })
}

fn slice_thread_up_to_turn(
    src: &AgentThread,
    turn_index: usize,
) -> Option<(Vec<Value>, Vec<Value>)> {
    let user_items: Vec<(usize, Option<usize>)> = src
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| string_at(item, "kind") == "user" && item.get("steered").is_none())
        .map(|(idx, item)| {
            let hist = item
                .get("history")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok());
            (idx, hist)
        })
        .collect();

    if !user_items.is_empty() {
        if turn_index >= user_items.len() {
            return None;
        }
        if turn_index + 1 < user_items.len() {
            let items_end = user_items[turn_index + 1].0;
            let history_end = history_len_before_turn(&user_items, &src.history, turn_index + 1);
            return Some((
                src.items[..items_end].to_vec(),
                src.history[..history_end].to_vec(),
            ));
        }
        return Some((src.items.clone(), src.history.clone()));
    }

    let user_hist = prompt_positions(&src.history);
    if turn_index >= user_hist.len() {
        return None;
    }
    let history_end = user_hist
        .get(turn_index + 1)
        .copied()
        .unwrap_or(src.history.len());
    Some((Vec::new(), src.history[..history_end].to_vec()))
}

fn default_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn default_today_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

struct ProposedEdits {
    document: Option<DocumentId>,
    rows: Value,
    stale: bool,
}

impl AgentThreads {
    pub fn new(wiring: AgentWiring, store: Option<ThreadRepository>) -> Self {
        let mut threads = BTreeMap::new();
        let mut groups = Vec::new();
        let mut max_queued_id = 0u64;
        if let Some(ref repo) = store {
            for t in repo.load_all() {
                for msg in &t.queued_messages {
                    max_queued_id = max_queued_id.max(msg.id);
                }
                threads.insert(t.id.clone(), t);
            }
            groups = repo.load_groups();
        }
        Self {
            state: Arc::new(AgentThreadsState {
                wiring,
                git_gates: work_on_git_gates(),
                store: store.map(Mutex::new),
                inner: Mutex::new(Inner {
                    threads,
                    groups,
                    runs: HashMap::new(),
                    attached: HashMap::new(),
                    asks: BTreeMap::new(),
                    waiting: HashMap::new(),
                    compact_after: HashMap::new(),
                    prompt_extras: HashMap::new(),
                    task_waits: Vec::new(),
                    estimates: BTreeMap::new(),
                    worker_turns: HashMap::new(),
                    approved_workers: HashSet::new(),
                    results: HashMap::new(),
                    estimated_turn: HashMap::new(),
                    declined_turns: BTreeSet::new(),
                    next_ask: 1,
                    next_wait: 1,
                    next_id: 1,
                    next_queued_id: max_queued_id.saturating_add(1),
                    next_group_id: 1,
                    host: None,
                    live: BTreeSet::new(),
                    on_thread_changed: None,
                    on_stream_chunk: None,
                    on_threads_changed: None,
                    on_asked: None,
                    on_summarised: None,
                    on_swarm_event: None,
                    on_swarms_lost: None,
                    on_ui_focus: None,
                }),
            }),
        }
    }

    pub fn on_thread_changed(&self, cb: ThreadChangedCb) {
        self.state.inner.lock().expect("threads").on_thread_changed = Some(cb);
    }

    pub fn on_stream_chunk(&self, cb: ThreadChangedCb) {
        self.state.inner.lock().expect("threads").on_stream_chunk = Some(cb);
    }

    pub fn on_swarm_event(&self, cb: SwarmEventCb) {
        self.state.inner.lock().expect("threads").on_swarm_event = Some(cb);
    }

    pub fn on_swarms_lost(&self, cb: SwarmsLostCb) {
        self.state.inner.lock().expect("threads").on_swarms_lost = Some(cb);
    }

    pub fn handle_swarm_event(&self, params: &Value) {
        let cb = self
            .state
            .inner
            .lock()
            .expect("threads")
            .on_swarm_event
            .clone();
        if let Some(cb) = cb {
            cb(params);
        }
    }

    pub fn send_swarm_command(
        &self,
        swarm_id: &str,
        command: &crate::swarm::SwarmCommand,
    ) -> Result<(), String> {
        let Some(host) = self.ensure_host(false) else {
            return Err("The AI sidecar is not running.".to_owned());
        };
        let payload = json!({
            "swarmId": swarm_id,
            "command": command,
        });
        host.request(
            crate::sidecar_host::SWARM_COMMAND_METHOD,
            payload,
            Box::new(|_| {}),
        )
        .ok_or_else(|| "The AI sidecar is not connected.".to_owned())?;
        Ok(())
    }

    pub fn request_swarm_command(
        &self,
        swarm_id: &str,
        command: &crate::swarm::SwarmCommand,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let Some(host) = self.ensure_host(false) else {
            done(false);
            return;
        };
        host.request(
            crate::sidecar_host::SWARM_COMMAND_METHOD,
            json!({
                "swarmId": swarm_id,
                "command": command,
            }),
            Box::new(move |reply| done(reply.is_ok())),
        );
    }

    pub fn on_ui_focus(&self, cb: UiFocusCb) {
        self.state.inner.lock().expect("threads").on_ui_focus = Some(cb);
    }

    pub fn handle_ui_focus(&self, params: &Value) {
        let Some((session_id, hint)) = crate::follow::UiFocusHint::parse_notification(params)
        else {
            return;
        };
        let session = session_id.unwrap_or_default();
        let (cb, canonical_worker) = {
            let inner = self.state.inner.lock().expect("threads");
            let worker = inner.threads.get(&session).and_then(|t| {
                let task = t.task.as_ref()?;
                if !t.title.is_empty() {
                    Some(t.title.clone())
                } else {
                    Some(task.id.clone())
                }
            });
            (inner.on_ui_focus.clone(), worker)
        };
        if let Some(cb) = cb {
            cb(&session, hint.with_default_worker(canonical_worker));
        }
    }
    pub fn handle_session_update(&self, params: &Value) {
        self.session_update(params);
    }

    pub fn begin_session_stream(&self, id: &str) -> bool {
        let cb = {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.threads.contains_key(id) {
                return false;
            }
            inner
                .runs
                .entry(id.to_owned())
                .or_insert_with(|| Run::new(0, false));
            inner.on_thread_changed.clone()
        };
        if let Some(cb) = cb {
            cb(id);
        }
        true
    }

    pub fn end_session_stream(&self, id: &str) {
        let cb = {
            let mut inner = self.state.inner.lock().expect("threads");
            inner.runs.remove(id);
            inner.on_thread_changed.clone()
        };
        if let Some(cb) = cb {
            cb(id);
        }
    }

    pub fn streaming_tail(&self, id: &str) -> Option<(String, String)> {
        let inner = self.state.inner.lock().expect("threads");
        if !inner.runs.contains_key(id) {
            return None;
        }
        let t = inner.threads.get(id)?;
        let last = t.items.last()?;
        let kind = string_at(last, "kind");
        if !matches!(kind, "text" | "thought")
            || last.get("citations").is_some()
            || last.get("searchSuggestions").is_some()
            || (kind == "thought" && last.get("durationMs").is_some())
        {
            return None;
        }
        Some((kind.to_owned(), string_at(last, "text").to_owned()))
    }

    pub fn attention_counts(&self) -> (usize, usize) {
        let inner = self.state.inner.lock().expect("threads");
        let mut ask_parents: HashSet<&str> = HashSet::new();
        for ask in inner.asks.values() {
            if let Some(t) = inner.threads.get(&ask.thread) {
                if let Some(task) = &t.task {
                    ask_parents.insert(task.parent.as_str());
                } else {
                    ask_parents.insert(ask.thread.as_str());
                }
            }
        }
        let mut needs_approval = 0usize;
        let mut running = 0usize;
        for (id, t) in &inner.threads {
            if t.task.is_some() || t.archived {
                continue;
            }
            if ask_parents.contains(id.as_str()) {
                needs_approval += 1;
            }
            if inner.runs.contains_key(id) {
                running += 1;
            }
        }
        (needs_approval, running)
    }

    pub fn on_threads_changed(&self, cb: ThreadsChangedCb) {
        self.state.inner.lock().expect("threads").on_threads_changed = Some(cb);
    }

    pub fn on_asked(&self, cb: AskedCb) {
        self.state.inner.lock().expect("threads").on_asked = Some(cb);
    }

    pub fn on_summarised(&self, cb: SummarisedCb) {
        self.state.inner.lock().expect("threads").on_summarised = Some(cb);
    }

    pub fn threads(&self) -> Vec<AgentThread> {
        let inner = self.state.inner.lock().expect("threads");
        let mut out: Vec<AgentThread> = inner
            .threads
            .values()
            .filter(|t| t.task.is_none())
            .cloned()
            .collect();
        out.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn thread(&self, id: &str) -> Option<AgentThread> {
        self.state
            .inner
            .lock()
            .expect("threads")
            .threads
            .get(id)
            .cloned()
    }

    pub fn children(&self, parent: &str) -> Vec<AgentThread> {
        let inner = self.state.inner.lock().expect("threads");
        let mut out: Vec<AgentThread> = inner
            .threads
            .values()
            .filter(|t| t.task.as_ref().is_some_and(|tk| tk.parent == parent))
            .cloned()
            .collect();
        out.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn asks(&self) -> BTreeMap<u64, AgentAsk> {
        self.state.inner.lock().expect("threads").asks.clone()
    }

    pub fn running(&self, id: &str) -> bool {
        self.state
            .inner
            .lock()
            .expect("threads")
            .runs
            .contains_key(id)
    }

    /// Whether `root_id` or any of its descendant child/worker threads is currently running.
    pub fn family_running(&self, root_id: &str) -> bool {
        let inner = self.state.inner.lock().expect("threads");
        if inner.runs.contains_key(root_id) {
            return true;
        }
        inner.runs.keys().any(|id| {
            let mut cursor = id.as_str();
            for _ in 0..8 {
                let Some(thread) = inner.threads.get(cursor) else {
                    return false;
                };
                let Some(task) = thread.task.as_ref() else {
                    return false;
                };
                if task.parent == root_id {
                    return true;
                }
                cursor = task.parent.as_str();
            }
            false
        })
    }

    pub fn compacting(&self, id: &str) -> bool {
        let inner = self.state.inner.lock().expect("threads");
        inner.compact_after.contains_key(id) || inner.runs.get(id).is_some_and(|r| r.compaction)
    }

    pub fn queued_messages(&self, id: &str) -> Vec<QueuedMessage> {
        self.state
            .inner
            .lock()
            .expect("threads")
            .threads
            .get(id)
            .map(|t| t.queued_messages.clone())
            .unwrap_or_default()
    }

    pub fn queued(&self, id: &str) -> String {
        self.state
            .inner
            .lock()
            .expect("threads")
            .threads
            .get(id)
            .and_then(|t| t.queued_messages.first())
            .map(|m| m.text.clone())
            .unwrap_or_default()
    }

    pub fn push_queued(
        &self,
        id: &str,
        text: impl Into<String>,
        attachments: Vec<QueuedAttachment>,
        mode: QueuedMessageMode,
    ) -> Option<QueuedMessage> {
        let text = text.into();
        if text.is_empty() && attachments.is_empty() {
            return None;
        }
        let now = self.now_ms();
        let (msg, snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let msg_id = Self::alloc_queued_id(&mut inner);
            let t = inner.threads.get_mut(id)?;
            let msg = QueuedMessage {
                id: msg_id,
                text,
                attachments,
                mode,
                created_at: now,
            };
            t.queued_messages.push(msg.clone());
            t.updated = now;
            (msg, t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
        Some(msg)
    }

    pub fn pop_queued(&self, id: &str) -> Option<QueuedMessage> {
        let now = self.now_ms();
        let (msg, snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let t = inner.threads.get_mut(id)?;
            if t.queued_messages.is_empty() {
                return None;
            }
            let msg = t.queued_messages.remove(0);
            t.updated = now;
            (msg, t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
        Some(msg)
    }

    pub fn remove_queued(&self, id: &str, message_id: u64) -> Option<QueuedMessage> {
        let now = self.now_ms();
        let (msg, snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let t = inner.threads.get_mut(id)?;
            let pos = t.queued_messages.iter().position(|m| m.id == message_id)?;
            let msg = t.queued_messages.remove(pos);
            t.updated = now;
            (msg, t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
        Some(msg)
    }

    pub fn reorder_queued(&self, id: &str, message_id: u64, to_index: usize) -> bool {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return false;
            };
            let Some(from_index) = t.queued_messages.iter().position(|m| m.id == message_id) else {
                return false;
            };
            let target = to_index.min(t.queued_messages.len().saturating_sub(1));
            if from_index != target {
                let msg = t.queued_messages.remove(from_index);
                t.queued_messages.insert(target, msg);
                t.updated = now;
            }
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
        true
    }

    pub fn set_queued_mode(&self, id: &str, message_id: u64, mode: QueuedMessageMode) -> bool {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return false;
            };
            let Some(msg) = t.queued_messages.iter_mut().find(|m| m.id == message_id) else {
                return false;
            };
            msg.mode = mode;
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
        true
    }

    pub fn clear_queued(&self, id: &str) {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            if t.queued_messages.is_empty() {
                return;
            }
            t.queued_messages.clear();
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
    }

    /// Creates a new child thread copying turns `0..=turn_index` without mutating the parent.
    pub fn fork_from_turn(&self, thread_id: &str, turn_index: usize) -> Option<String> {
        let now = self.now_ms();
        let (child_id, child_snap, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let src = inner.threads.get(thread_id)?.clone();
            let (items, history) = slice_thread_up_to_turn(&src, turn_index)?;
            let child_id = Self::alloc_id(&mut inner);
            let title = if src.title.is_empty() {
                String::new()
            } else {
                clipped(&format!("{} (branch)", src.title), 200)
            };
            let preview = derive_preview(&json!({
                "items": items,
                "history": history,
            }));
            let child = AgentThread {
                id: child_id.clone(),
                title,
                renamed: src.renamed,
                created: now,
                updated: now,
                mode: src.mode,
                model: src.model.clone(),
                history,
                items,
                files: src.files.clone(),
                cost: 0.0,
                cost_unknown: false,
                context_tokens: 0,
                cap: src.cap,
                allowed: src.allowed.clone(),
                project: src.project.clone(),
                task: None,
                pinned: false,
                archived: false,
                unread: false,
                group_id: src.group_id.clone(),
                kind: src.kind,
                workflow_mode: src.workflow_mode,
                reasoning_effort: src.reasoning_effort,
                parent_id: Some(src.id.clone()),
                forked_from_turn: Some(turn_index),
                preview,
                swarm_workers: 0,
                queued_messages: Vec::new(),
            };
            inner.threads.insert(child_id.clone(), child.clone());
            (child_id, child, inner.on_threads_changed.clone())
        };
        self.save_snapshot(&child_snap);
        if let Some(cb) = cb_all {
            cb();
        }
        Some(child_id)
    }

    pub fn rewindable_turns(&self, thread_id: &str) -> Vec<RewindTurnInfo> {
        let inner = self.state.inner.lock().expect("threads");
        let Some(t) = inner.threads.get(thread_id) else {
            return Vec::new();
        };
        t.items
            .iter()
            .filter(|item| string_at(item, "kind") == "user" && item.get("steered").is_none())
            .enumerate()
            .map(|(turn_index, item)| RewindTurnInfo {
                turn_index,
                review_turn: item.get("turn").and_then(Value::as_u64).unwrap_or(0),
                prompt: string_at(item, "text").to_owned(),
            })
            .collect()
    }

    pub fn turn_info_for_review_turn(
        &self,
        thread_id: &str,
        review_turn: u64,
    ) -> Option<RewindTurnInfo> {
        if review_turn == 0 {
            return None;
        }
        self.rewindable_turns(thread_id)
            .into_iter()
            .find(|info| info.review_turn == review_turn)
    }

    pub fn latest_rewindable_turn(&self, thread_id: &str) -> Option<RewindTurnInfo> {
        self.rewindable_turns(thread_id).pop()
    }

    /// Truncates `thread_id` back to the state immediately before `turn_index`, returning that turn's prompt.
    pub fn rewind_before_turn(
        &self,
        thread_id: &str,
        turn_index: usize,
    ) -> Result<String, RewindError> {
        let now = self.now_ms();
        let (prompt, snap, was_live, host, model, project, cb_one, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            if inner.runs.contains_key(thread_id) {
                return Err(RewindError::ThreadRunning);
            }
            let Some(t) = inner.threads.get_mut(thread_id) else {
                return Err(RewindError::ThreadNotFound);
            };
            let user_positions: Vec<(usize, Option<usize>)> = t
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    string_at(item, "kind") == "user" && item.get("steered").is_none()
                })
                .map(|(idx, item)| {
                    let hist = item
                        .get("history")
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok());
                    (idx, hist)
                })
                .collect();
            let Some(&(items_cut, _)) = user_positions.get(turn_index) else {
                return Err(RewindError::MissingTurn);
            };
            let prompt = string_at(&t.items[items_cut], "text").to_owned();
            let history_cut = history_len_before_turn(&user_positions, &t.history, turn_index);
            t.items.truncate(items_cut);
            t.history.truncate(history_cut);
            t.queued_messages.clear();
            t.preview = t.effective_preview();
            t.updated = now;
            let snap = t.clone();
            let model = self.model_of_thread(&snap);
            let project = snap.project.clone();
            let was_live = inner.live.remove(thread_id);
            inner.compact_after.remove(thread_id);
            inner.prompt_extras.remove(thread_id);
            (
                prompt,
                snap,
                was_live,
                inner.host.clone(),
                model,
                project,
                inner.on_thread_changed.clone(),
                inner.on_threads_changed.clone(),
            )
        };
        if was_live {
            if let Some(h) = host {
                h.request(
                    "_hikari/session.close",
                    json!({ "sessionId": thread_id }),
                    Box::new(|_| {}),
                );
            }
            if let (Some(m), Some(req)) = (model, self.requests()) {
                req.end_conversation(&m.provider_id, thread_id, &project);
            }
        }
        self.save_snapshot(&snap);
        if let Some(cb) = cb_one {
            cb(thread_id);
        }
        if let Some(cb) = cb_all {
            cb();
        }
        Ok(prompt)
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> bool {
        self.mutate_thread_meta(id, |t| t.pinned = pinned)
    }

    pub fn set_archived(&self, id: &str, archived: bool) -> bool {
        self.mutate_thread_meta(id, |t| t.archived = archived)
    }

    pub fn set_unread(&self, id: &str, unread: bool) -> bool {
        self.mutate_thread_meta(id, |t| t.unread = unread)
    }

    pub fn set_kind(&self, id: &str, kind: ThreadKind) -> bool {
        self.mutate_thread_meta(id, |t| t.kind = kind)
    }

    pub fn set_workflow_mode(&self, id: &str, workflow_mode: WorkflowMode) -> bool {
        self.mutate_thread_meta(id, |t| t.workflow_mode = workflow_mode)
    }

    pub fn set_reasoning_effort(&self, id: &str, effort: ReasoningEffort) -> bool {
        self.mutate_thread_meta(id, |t| t.reasoning_effort = effort)
    }

    pub fn assign_group(&self, id: &str, group_id: Option<&str>) -> bool {
        let gid = match group_id.filter(|s| !s.is_empty()) {
            Some(s) if is_valid_group_id(s) => Some(s.to_owned()),
            Some(_) => return false,
            None => None,
        };
        self.mutate_thread_meta(id, |t| t.group_id = gid)
    }

    fn mutate_thread_meta(&self, id: &str, edit: impl FnOnce(&mut AgentThread)) -> bool {
        let now = self.now_ms();
        let (snap, cb_one, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return false;
            };
            edit(t);
            t.updated = now;
            (
                t.clone(),
                inner.on_thread_changed.clone(),
                inner.on_threads_changed.clone(),
            )
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb_one {
            cb(id);
        }
        if let Some(cb) = cb_all {
            cb();
        }
        true
    }

    pub fn groups(&self) -> Vec<ThreadGroup> {
        self.state.inner.lock().expect("threads").groups.clone()
    }

    pub fn is_group_tucked(&self, group_id: &str) -> bool {
        let inner = self.state.inner.lock().expect("threads");
        let Some(group) = inner.groups.iter().find(|g| g.id == group_id) else {
            return false;
        };
        let rows: Vec<_> = inner
            .threads
            .values()
            .filter(|t| t.task.is_none() && t.group_id.as_deref() == Some(group_id))
            .map(AgentThread::to_index_row)
            .collect();
        let refs: Vec<&_> = rows.iter().collect();
        is_group_tucked(group, &refs)
    }

    pub fn create_group(
        &self,
        name: impl Into<String>,
        project_root: impl Into<String>,
        linked_episode: Option<String>,
        auto_tuck: bool,
    ) -> Option<ThreadGroup> {
        let name = name.into().trim().to_owned();
        if name.is_empty() {
            return None;
        }
        let project_root = project_root.into();
        let now = self.now_ms();
        let (group, all_groups, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let gid = Self::alloc_group_id(&mut inner);
            let sort_order = inner
                .groups
                .iter()
                .map(|g| g.sort_order)
                .max()
                .map_or(0, |n| n.saturating_add(1));
            let group = ThreadGroup {
                id: gid,
                name,
                project_root,
                linked_episode,
                auto_tuck,
                collapsed: false,
                sort_order,
                created_at: now,
                updated_at: now,
            };
            inner.groups.push(group.clone());
            (
                group,
                inner.groups.clone(),
                inner.on_threads_changed.clone(),
            )
        };
        self.persist_groups(&all_groups);
        if let Some(cb) = cb_all {
            cb();
        }
        Some(group)
    }

    pub fn rename_group(&self, group_id: &str, name: impl Into<String>) -> bool {
        let name = name.into().trim().to_owned();
        if name.is_empty() {
            return false;
        }
        self.mutate_group(group_id, |g| g.name = name).is_some()
    }

    pub fn set_group_collapsed(&self, group_id: &str, collapsed: bool) -> bool {
        self.mutate_group(group_id, |g| g.collapsed = collapsed)
            .is_some()
    }

    pub fn toggle_group_collapsed(&self, group_id: &str) -> Option<bool> {
        self.mutate_group(group_id, |g| g.collapsed = !g.collapsed)
            .map(|g| g.collapsed)
    }

    pub fn set_group_auto_tuck(&self, group_id: &str, auto_tuck: bool) -> bool {
        self.mutate_group(group_id, |g| g.auto_tuck = auto_tuck)
            .is_some()
    }

    fn mutate_group(
        &self,
        group_id: &str,
        edit: impl FnOnce(&mut ThreadGroup),
    ) -> Option<ThreadGroup> {
        let now = self.now_ms();
        let (updated, all_groups, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let group = inner.groups.iter_mut().find(|g| g.id == group_id)?;
            edit(group);
            group.updated_at = now;
            let updated = group.clone();
            (
                updated,
                inner.groups.clone(),
                inner.on_threads_changed.clone(),
            )
        };
        self.persist_groups(&all_groups);
        if let Some(cb) = cb_all {
            cb();
        }
        Some(updated)
    }

    pub fn delete_group(&self, group_id: &str) -> bool {
        let now = self.now_ms();
        let (all_groups, snaps, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let before = inner.groups.len();
            inner.groups.retain(|g| g.id != group_id);
            if inner.groups.len() == before {
                return false;
            }
            let mut snaps = Vec::new();
            for t in inner.threads.values_mut() {
                if t.group_id.as_deref() == Some(group_id) {
                    t.group_id = None;
                    t.updated = now;
                    snaps.push(t.clone());
                }
            }
            (
                inner.groups.clone(),
                snaps,
                inner.on_threads_changed.clone(),
            )
        };
        self.persist_groups(&all_groups);
        for snap in snaps {
            self.save_snapshot(&snap);
        }
        if let Some(cb) = cb_all {
            cb();
        }
        true
    }

    pub fn auto_group_episodes(&self) -> EpisodeGroupingPlan {
        let now = self.now_ms();
        let (plan, all_groups, snaps, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let rows: Vec<_> = inner
                .threads
                .values()
                .filter(|t| t.task.is_none())
                .map(AgentThread::to_index_row)
                .collect();
            let plan = plan_episode_auto_grouping(&rows, &inner.groups, now);
            if plan.created_groups.is_empty() && plan.assignments.is_empty() {
                return plan;
            }
            inner.groups.extend(plan.created_groups.iter().cloned());
            let mut snaps = Vec::with_capacity(plan.assignments.len());
            for (tid, gid) in &plan.assignments {
                if let Some(t) = inner.threads.get_mut(tid) {
                    t.group_id = Some(gid.clone());
                    t.updated = now;
                    snaps.push(t.clone());
                }
            }
            (
                plan,
                inner.groups.clone(),
                snaps,
                inner.on_threads_changed.clone(),
            )
        };
        if !plan.created_groups.is_empty() {
            self.persist_groups(&all_groups);
        }
        for snap in snaps {
            self.save_snapshot(&snap);
        }
        if let Some(cb) = cb_all {
            cb();
        }
        plan
    }

    pub fn search(&self, query: &str, filter: &ThreadFilter) -> Vec<ThreadSearchHit> {
        if let Some(ref store) = self.state.store {
            return store.lock().expect("store").search(query, filter);
        }
        self.search_in_memory(query, filter)
    }

    pub fn search_async(
        &self,
        query: impl Into<String>,
        filter: ThreadFilter,
        cb: impl FnOnce(Vec<ThreadSearchHit>) + Send + 'static,
    ) -> bool {
        let query = query.into();
        if let Some(ref store) = self.state.store {
            return store.lock().expect("store").search_async(query, filter, cb);
        }
        let hits = self.search_in_memory(&query, &filter);
        cb(hits);
        true
    }

    pub fn flush_store(&self) {
        if let Some(ref store) = self.state.store {
            store.lock().expect("store").flush();
        }
    }

    fn search_in_memory(&self, query: &str, filter: &ThreadFilter) -> Vec<ThreadSearchHit> {
        let q = query.trim().to_lowercase();
        let inner = self.state.inner.lock().expect("threads");
        let mut hits = Vec::new();
        for t in inner.threads.values() {
            let row = t.to_index_row();
            if !filter.matches(&row) {
                continue;
            }
            if q.is_empty() {
                hits.push(ThreadSearchHit {
                    matched_excerpt: if row.preview.is_empty() {
                        row.title.clone()
                    } else {
                        row.preview.clone()
                    },
                    row,
                    score: 0,
                    matched_title: false,
                    matched_file: false,
                    matched_body: false,
                    turn_index: None,
                });
                continue;
            }
            let in_title = row.title.to_lowercase().contains(&q);
            let in_file = row.files.iter().any(|f| f.to_lowercase().contains(&q));
            let in_body = row.preview.to_lowercase().contains(&q)
                || t.items
                    .iter()
                    .any(|item| string_at(item, "text").to_lowercase().contains(&q));
            if !in_title && !in_file && !in_body {
                continue;
            }
            let score = (if in_title { 1000 } else { 0 })
                + (if in_file { 400 } else { 0 })
                + (if in_body { 150 } else { 0 });
            hits.push(ThreadSearchHit {
                matched_excerpt: if row.preview.is_empty() {
                    row.title.clone()
                } else {
                    row.preview.clone()
                },
                row,
                score,
                matched_title: in_title,
                matched_file: in_file,
                matched_body: in_body,
                turn_index: None,
            });
        }
        hits.sort_by(|a, b| {
            b.matched_title
                .cmp(&a.matched_title)
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| b.row.updated.cmp(&a.row.updated))
                .then_with(|| a.row.id.cmp(&b.row.id))
        });
        hits
    }

    fn persist_groups(&self, groups: &[ThreadGroup]) {
        if let Some(ref store) = self.state.store {
            store.lock().expect("store").save_groups(groups);
        }
    }

    pub fn spent_today(&self) -> f64 {
        let day = self.today_iso();
        self.state
            .store
            .as_ref()
            .map(|s| s.lock().expect("store").spent_on(&day))
            .unwrap_or(0.0)
    }

    pub fn spend(&self, dollars: f64) {
        let day = self.today_iso();
        if let Some(store) = &self.state.store {
            store.lock().expect("store").spend(&day, dollars);
        }
    }

    pub fn create(&self) -> String {
        let defaults = self.defaults();
        let project = self
            .state
            .wiring
            .project
            .as_ref()
            .map(|f| f())
            .unwrap_or_default();
        let now = self.now_ms();
        let (id, snapshot, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let id = Self::alloc_id(&mut inner);
            let t = AgentThread {
                id: id.clone(),
                created: now,
                updated: now,
                mode: defaults.mode,
                cap: defaults.thread_cap,
                project,
                ..AgentThread::default()
            };
            inner.threads.insert(id.clone(), t.clone());
            (id, t, inner.on_threads_changed.clone())
        };
        self.save_snapshot(&snapshot);
        if let Some(cb) = cb {
            cb();
        }
        id
    }

    pub fn rename(&self, id: &str, title: impl Into<String>) {
        let title = clipped(&title.into(), 200);
        let now = self.now_ms();
        let (snap, cb_one, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            t.title = title;
            t.renamed = true;
            t.updated = now;
            (
                t.clone(),
                inner.on_thread_changed.clone(),
                inner.on_threads_changed.clone(),
            )
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb_one {
            cb(id);
        }
        if let Some(cb) = cb_all {
            cb();
        }
    }

    pub fn remove(&self, id: &str) {
        let kids: Vec<String> = self.children(id).into_iter().map(|c| c.id).collect();
        for child in kids {
            self.remove(&child);
        }
        self.stop(id);
        let (cancelled_waits, host, model, project, cb_all) = {
            let mut inner = self.state.inner.lock().expect("threads");
            inner.results.remove(id);
            inner.approved_workers.retain(|worker| !worker.is_of(id));
            let mut waits = Vec::new();
            if let Some(turn) = inner.worker_turns.remove(id) {
                waits.push(turn.request);
            }
            inner.task_waits.retain(|w| {
                if w.parent == id {
                    let (lock, cv) = &*w.done;
                    *lock.lock().expect("wait") = true;
                    cv.notify_all();
                    waits.push(Arc::clone(&w.request));
                    false
                } else {
                    true
                }
            });
            let Some(t) = inner.threads.remove(id) else {
                return;
            };
            let model = self.model_of_thread(&t);
            let project = t.project.clone();
            inner.live.remove(id);
            inner.attached.remove(id);
            inner.compact_after.remove(id);
            inner.prompt_extras.remove(id);
            (
                waits,
                inner.host.clone(),
                model,
                project,
                inner.on_threads_changed.clone(),
            )
        };
        for req in cancelled_waits {
            req.fail(rpc::REQUEST_CANCELLED, "The thread is gone.", Value::Null);
        }
        if let Some(h) = host {
            h.request(
                "_hikari/session.close",
                json!({ "sessionId": id, "discard": true }),
                Box::new(|_| {}),
            );
            if let (Some(m), Some(req)) = (model, self.requests()) {
                req.end_conversation(&m.provider_id, id, &project);
            }
        }
        if let Some(ref store) = self.state.store {
            store.lock().expect("store").remove(id);
        }
        if let Some(cb) = cb_all {
            cb();
        }
    }

    pub fn set_mode(&self, id: &str, mode: AgentMode) {
        let now = self.now_ms();
        let (snap, cb, kids) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let snap = if let Some(t) = inner.threads.get_mut(id)
                && t.mode != mode
            {
                t.mode = mode;
                t.updated = now;
                Some(t.clone())
            } else {
                None
            };
            let kids: Vec<String> = inner
                .threads
                .values()
                .filter(|c| {
                    c.task.as_ref().is_some_and(|tk| tk.parent == id)
                        && agent_mode_rank(c.mode) > agent_mode_rank(mode)
                })
                .map(|c| c.id.clone())
                .collect();
            (snap, inner.on_thread_changed.clone(), kids)
        };
        if let Some(s) = snap {
            self.save_snapshot(&s);
            if let Some(cb) = cb {
                cb(id);
            }
        }
        for kid in kids {
            self.set_mode(&kid, mode);
        }
    }

    pub fn set_model(&self, id: &str, model: ModelRef) {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get(id) else {
                return;
            };
            let before = self.model_of_thread(t);
            let clear_live = match before {
                None => true,
                Some(ref b) => external_agent_of(b) != external_agent_of(&model),
            };
            if clear_live {
                inner.live.remove(id);
            }
            let t = inner.threads.get_mut(id).expect("thread");
            t.model = Some(model);
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
    }

    pub fn set_attached(&self, id: &str, documents: Vec<DocumentId>) {
        self.state
            .inner
            .lock()
            .expect("threads")
            .attached
            .insert(id.to_owned(), documents);
    }

    pub fn model_of(&self, thread: &AgentThread) -> Option<ModelRef> {
        self.model_of_thread(thread)
    }

    pub fn send(&self, id: &str, text: impl Into<String>) {
        self.send_with_parts(id, text, Vec::new());
    }

    fn enqueue_if_running(
        &self,
        id: &str,
        text: String,
        attachments: Vec<QueuedAttachment>,
        mode: QueuedMessageMode,
    ) -> Result<Option<QueuedMessage>, (String, Vec<QueuedAttachment>)> {
        let now = self.now_ms();
        let queued = {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.threads.contains_key(id) {
                return Ok(None);
            }
            if !inner.runs.contains_key(id) {
                return Err((text, attachments));
            }
            let msg_id = Self::alloc_queued_id(&mut inner);
            let t = inner.threads.get_mut(id).expect("thread");
            let msg = QueuedMessage {
                id: msg_id,
                text,
                attachments,
                mode,
                created_at: now,
            };
            t.queued_messages.push(msg.clone());
            t.updated = now;
            (msg, t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&queued.1);
        if let Some(cb) = queued.2 {
            cb(id);
        }
        Ok(Some(queued.0))
    }

    pub fn send_with_attachments(
        &self,
        id: &str,
        text: impl Into<String>,
        attachments: Vec<QueuedAttachment>,
        mode: QueuedMessageMode,
    ) {
        let text = text.into();
        if text.is_empty() && attachments.is_empty() {
            return;
        }
        if mode == QueuedMessageMode::Steer {
            self.dispatch_steer(id, text, attachments, mode);
            return;
        }
        if let Err((text, attachments)) = self.enqueue_if_running(id, text, attachments, mode) {
            let extra_parts = queued_attachments_to_prompt_parts(&attachments);
            self.start_turn(id, text, extra_parts);
        }
    }

    pub fn send_with_parts(&self, id: &str, text: impl Into<String>, extra_parts: Vec<Value>) {
        let text = text.into();
        if text.is_empty() && extra_parts.is_empty() {
            return;
        }
        if let Err((text, _)) =
            self.enqueue_if_running(id, text, Vec::new(), QueuedMessageMode::Queue)
        {
            self.start_turn(id, text, extra_parts);
        }
    }

    pub fn steer(&self, id: &str) {
        self.steer_queued(id, None);
    }

    fn dispatch_steer(
        &self,
        id: &str,
        text: String,
        attachments: Vec<QueuedAttachment>,
        mode: QueuedMessageMode,
    ) {
        enum SteerAction {
            Drop,
            Send(WeakSidecarHost, String, Vec<QueuedAttachment>),
            Queued(Box<AgentThread>, Option<ThreadChangedCb>),
            StartTurn(String, Vec<QueuedAttachment>),
        }

        let now = self.now_ms();
        let action = {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.threads.contains_key(id) {
                SteerAction::Drop
            } else if !inner.runs.contains_key(id) {
                SteerAction::StartTurn(text, attachments)
            } else if let Some(host) = inner.host.clone() {
                SteerAction::Send(host, text, attachments)
            } else {
                let msg_id = Self::alloc_queued_id(&mut inner);
                let t = inner.threads.get_mut(id).expect("thread");
                t.queued_messages.push(QueuedMessage {
                    id: msg_id,
                    text,
                    attachments,
                    mode,
                    created_at: now,
                });
                t.updated = now;
                SteerAction::Queued(Box::new(t.clone()), inner.on_thread_changed.clone())
            }
        };
        let (host, text, attachments) = match action {
            SteerAction::Drop => return,
            SteerAction::Queued(snap, cb) => {
                self.save_snapshot(&snap);
                if let Some(cb) = cb {
                    cb(id);
                }
                return;
            }
            SteerAction::StartTurn(text, attachments) => {
                let extra_parts = queued_attachments_to_prompt_parts(&attachments);
                self.start_turn(id, text, extra_parts);
                return;
            }
            SteerAction::Send(host, text, attachments) => (host, text, attachments),
        };

        let mut prompt = Vec::new();
        if !text.is_empty() {
            prompt.push(json!({ "type": "text", "text": text }));
        }
        prompt.extend(queued_attachments_to_prompt_parts(&attachments));
        let weak = Arc::downgrade(&self.state);
        let id_owned = id.to_owned();
        let text_clone = text;
        let attachments_clone = attachments;
        host.request(
            "_hikari/session.steer",
            json!({
                "sessionId": id,
                "prompt": prompt,
            }),
            Box::new(move |result| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                let threads = AgentThreads { state };
                let taken = result
                    .ok()
                    .and_then(|v| v.get("taken").and_then(Value::as_bool))
                    .unwrap_or(false);
                if taken {
                    threads.push_and_touch(
                        &id_owned,
                        json!({ "kind": "user", "text": text_clone, "steered": true }),
                    );
                } else if let Err((text, attachments)) =
                    threads.enqueue_if_running(&id_owned, text_clone, attachments_clone, mode)
                {
                    let extra_parts = queued_attachments_to_prompt_parts(&attachments);
                    threads.start_turn(&id_owned, text, extra_parts);
                }
            }),
        );
    }

    pub fn steer_queued(&self, id: &str, message_id: Option<u64>) {
        let now = self.now_ms();
        let (msg, snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.runs.contains_key(id) {
                return;
            }
            if inner.host.is_none() {
                return;
            }
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            let pos = if let Some(mid) = message_id {
                t.queued_messages.iter().position(|m| m.id == mid)
            } else {
                t.queued_messages
                    .iter()
                    .position(|m| m.mode == QueuedMessageMode::Steer)
                    .or_else(|| (!t.queued_messages.is_empty()).then_some(0))
            };
            let Some(pos) = pos else {
                return;
            };
            let msg = t.queued_messages.remove(pos);
            t.updated = now;
            (msg, t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
        self.dispatch_steer(id, msg.text, msg.attachments, msg.mode);
    }

    pub fn stop(&self, id: &str) {
        self.stop_for(id, "stopped");
    }

    pub fn stop_children(&self, id: &str) {
        for child in self.children(id) {
            let is_worker = child.task.is_some_and(|task| task.swarm.is_some());
            self.stop_for(&child.id, if is_worker { "parent" } else { "stopped" });
        }
    }

    pub fn end_agent(&self, agent: &str) {
        let targets: Vec<(String, bool, bool)> = {
            let mut inner = self.state.inner.lock().expect("threads");
            let mut out = Vec::new();
            let ids: Vec<String> = inner.threads.keys().cloned().collect();
            for id in ids {
                let model = inner.threads.get(&id).and_then(|t| self.model_of_thread(t));
                if model.as_ref().and_then(external_agent_of) != Some(agent) {
                    continue;
                }
                let held = inner.live.remove(&id);
                let is_running = inner.runs.contains_key(&id);
                out.push((id, held, is_running));
            }
            out
        };
        let host = self.state.inner.lock().expect("threads").host.clone();
        for (id, held, is_running) in targets {
            if is_running {
                self.stop_for(&id, SIGNED_OUT);
            } else if held {
                self.push_and_touch(&id, json!({ "kind": "notice", "notice": SIGNED_OUT }));
            }
            if held && let Some(ref h) = host {
                h.request(
                    "_hikari/session.close",
                    json!({ "sessionId": id }),
                    Box::new(|_| {}),
                );
            }
        }
    }

    pub fn list_agent_models(
        &self,
        agent: &str,
        timeout_ms: u64,
        done: impl FnOnce(AgentModelsResult) + Send + 'static,
    ) {
        if let Some(ref refusal_fn) = self.state.wiring.agent_refusal {
            let refusal = refusal_fn(agent);
            if !refusal.is_empty() {
                done(Err(AgentModelsFailure {
                    kind: AgentModelsFailureKind::Refused,
                    detail: refusal,
                }));
                return;
            }
        }
        let Some(h) = self.ensure_host(true) else {
            done(Err(AgentModelsFailure {
                kind: AgentModelsFailureKind::NoComponent,
                detail: String::new(),
            }));
            return;
        };
        let session = format!("models:{agent}");
        h.request(
            "session/new",
            json!({
                "sessionId": session,
                "agent": agent,
                "model": model_json(&ModelRef::new(format!("{AGENT_PROVIDER_PREFIX}{agent}"), "")),
                "system": "",
                "history": [],
            }),
            Box::new(|_| {}),
        );

        let answered = Arc::new(AtomicBool::new(false));
        let done_slot: Arc<Mutex<Option<ModelsDoneBox>>> =
            Arc::new(Mutex::new(Some(Box::new(done))));

        let finish = {
            let answered = Arc::clone(&answered);
            let done_slot = Arc::clone(&done_slot);
            let h = h.clone();
            let session = session.clone();
            move |res: AgentModelsResult| {
                if answered.swap(true, Ordering::SeqCst) {
                    return;
                }
                h.request(
                    "_hikari/session.close",
                    json!({ "sessionId": session }),
                    Box::new(|_| {}),
                );
                if let Some(cb) = done_slot.lock().expect("done").take() {
                    cb(res);
                }
            }
        };

        let finish_timeout = {
            let answered = Arc::clone(&answered);
            let done_slot = Arc::clone(&done_slot);
            let h = h.clone();
            let session = session.clone();
            move |req_id: u64| {
                if answered.swap(true, Ordering::SeqCst) {
                    return;
                }
                h.cancel(req_id);
                h.request(
                    "_hikari/session.close",
                    json!({ "sessionId": session }),
                    Box::new(|_| {}),
                );
                if let Some(cb) = done_slot.lock().expect("done").take() {
                    cb(Err(AgentModelsFailure {
                        kind: AgentModelsFailureKind::TimedOut,
                        detail: String::new(),
                    }));
                }
            }
        };

        let req_id = h
            .request(
                "_hikari/session.models",
                json!({ "sessionId": session }),
                Box::new(move |result| match result {
                    Ok(val) => {
                        let mut out = Vec::new();
                        if let Some(arr) = val.get("models").and_then(Value::as_array) {
                            for m in arr {
                                let id = string_at(m, "id");
                                if !id.is_empty() {
                                    let name = string_at(m, "name");
                                    out.push(Model {
                                        id: id.to_owned(),
                                        name: if name.is_empty() {
                                            id.to_owned()
                                        } else {
                                            name.to_owned()
                                        },
                                        ..Model::default()
                                    });
                                }
                            }
                        }
                        finish(Ok(out));
                    }
                    Err(failure) => {
                        finish(Err(AgentModelsFailure {
                            kind: AgentModelsFailureKind::Failed,
                            detail: failure.message,
                        }));
                    }
                }),
            )
            .unwrap_or(0);

        if timeout_ms > 0 {
            let answered_timer = Arc::clone(&answered);
            thread::spawn(move || {
                let deadline = Duration::from_millis(timeout_ms);
                let step = Duration::from_millis(10);
                let mut waited = Duration::ZERO;
                while waited < deadline {
                    if answered_timer.load(Ordering::SeqCst) {
                        return;
                    }
                    let sleep_for = (deadline - waited).min(step);
                    thread::sleep(sleep_for);
                    waited += sleep_for;
                }
                finish_timeout(req_id);
            });
        }
    }

    pub fn compact(&self, id: &str, instruction: impl Into<String>) {
        let instruction = instruction.into();
        let should_start = {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.threads.contains_key(id) {
                return;
            }
            if inner.compact_after.contains_key(id)
                || inner.runs.get(id).is_some_and(|r| r.compaction)
            {
                return;
            }
            if inner.runs.contains_key(id) {
                inner
                    .compact_after
                    .insert(id.to_owned(), instruction.clone());
                false
            } else {
                true
            }
        };
        if !should_start {
            self.touch_id(id);
            return;
        }
        self.start_compaction(id, instruction, true);
    }

    pub fn new_thread_from_summary(&self, id: &str) {
        let can_start = {
            let inner = self.state.inner.lock().expect("threads");
            inner.threads.contains_key(id) && !inner.runs.contains_key(id)
        };
        if can_start {
            self.start_compaction(id, String::new(), false);
        }
    }

    pub fn retry(&self, id: &str) {
        let (text, extra_parts) = {
            let mut inner = self.state.inner.lock().expect("threads");
            if inner.runs.contains_key(id) {
                return;
            }
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            let user_item = t
                .items
                .iter()
                .rev()
                .find(|item| string_at(item, "kind") == "user" && item.get("steered").is_none())
                .cloned();
            let Some(user) = user_item else {
                return;
            };
            let text = string_at(&user, "text").to_owned();
            let mut dropped = Vec::new();
            if let Some(index) = user.get("history").and_then(Value::as_i64) {
                let keep = index.max(0) as usize;
                if keep < t.history.len() {
                    dropped = t.history.split_off(keep);
                }
            }
            let extras_in_history: Vec<Value> = dropped
                .first()
                .and_then(|message| message.get("parts"))
                .and_then(Value::as_array)
                .map(|parts| {
                    let text_parts = usize::from(!text.is_empty());
                    parts.iter().skip(text_parts).cloned().collect()
                })
                .unwrap_or_default();
            let extra_parts = inner
                .prompt_extras
                .entry(id.to_owned())
                .or_insert(extras_in_history)
                .clone();
            inner.live.remove(id);
            (text, extra_parts)
        };
        self.start_turn(id, text, extra_parts);
    }

    pub fn raise_cap(&self, id: &str) {
        let defaults = self.defaults();
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            t.cap = t.cap.max(t.cost) + defaults.thread_cap;
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
    }

    pub fn document_changed(&self, document: DocumentId, revision: i64) {
        let mut touched = Vec::new();
        let now = self.now_ms();
        let cb = {
            let mut inner = self.state.inner.lock().expect("threads");
            let stale_ids: Vec<(u64, String)> = inner
                .asks
                .iter_mut()
                .filter_map(|(&id, ask)| {
                    if ask.kind != Decision::Propose || ask.stale || ask.document != Some(document)
                    {
                        return None;
                    }
                    if ask.params.get("revision").and_then(Value::as_i64) == Some(revision) {
                        return None;
                    }
                    ask.stale = true;
                    Some((id, ask.thread.clone()))
                })
                .collect();
            for (ask_id, tid) in stale_ids {
                if let Some(t) = inner.threads.get_mut(&tid) {
                    if let Some(item) = item_with_mut(t, "ask", &json!(ask_id))
                        && let Some(obj) = item.as_object_mut()
                    {
                        obj.insert("status".to_owned(), json!("stale"));
                    }
                    t.updated = now;
                    touched.push((tid, t.clone()));
                }
            }
            inner.on_thread_changed.clone()
        };
        for (tid, snap) in touched {
            self.save_snapshot(&snap);
            if let Some(ref cb) = cb {
                cb(&tid);
            }
        }
    }

    pub fn answer(&self, ask_id: u64, answer: AgentAnswer, message: impl Into<String>) {
        let message = message.into();
        let estimate_done = {
            let mut inner = self.state.inner.lock().expect("threads");
            if inner.estimates.contains_key(&ask_id) {
                if answer != AgentAnswer::AllowOnce && answer != AgentAnswer::Deny {
                    return;
                }
                let est = inner.estimates.remove(&ask_id).expect("estimate");
                if let Some(p) = inner.threads.get_mut(&est.parent)
                    && let Some(item) = item_with_mut(p, "ask", &json!(ask_id))
                    && let Some(obj) = item.as_object_mut()
                {
                    obj.insert(
                        "status".to_owned(),
                        json!(if answer == AgentAnswer::Deny {
                            "declined"
                        } else {
                            "started"
                        }),
                    );
                }
                if answer == AgentAnswer::AllowOnce {
                    let workers = est.tasks.iter().filter_map(|task| task.worker.clone());
                    inner.approved_workers.extend(workers);
                }
                Some(est.into_answers().collect::<Vec<_>>())
            } else {
                None
            }
        };
        if let Some(answered) = estimate_done {
            for cb in answered {
                cb(answer == AgentAnswer::AllowOnce);
            }
            return;
        }

        let (ask, admit, digest, has_thread) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(ask_ref) = inner.asks.get(&ask_id) else {
                return;
            };
            let proposal = ask_ref.kind == Decision::Propose;
            let script = ask_ref.kind == Decision::Script;
            let install = ask_ref.kind == Decision::Install;
            if proposal
                && (answer == AgentAnswer::AskAgain) != ask_ref.stale
                && answer != AgentAnswer::Deny
            {
                return;
            }
            if !proposal && answer == AgentAnswer::AskAgain {
                return;
            }
            if (script || install) && answer == AgentAnswer::AllowInThread {
                return;
            }
            let ask = inner.asks.remove(&ask_id).expect("ask");
            let admit = inner.waiting.remove(&ask_id);
            let digest = if install {
                inner
                    .threads
                    .get_mut(&ask.thread)
                    .and_then(|t| item_with_mut(t, "ask", &json!(ask_id)))
                    .map(|item| string_at(item, "digest").to_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let has_thread = inner.threads.contains_key(&ask.thread);
            (ask, admit, digest, has_thread)
        };
        let Some(admit) = admit else {
            return;
        };
        if !has_thread {
            admit(Err(ApiError::new(
                api_errors::REFUSED,
                "The thread is gone.",
            )));
            return;
        }

        let proposal = ask.kind == Decision::Propose;
        let script = ask.kind == Decision::Script;
        let install = ask.kind == Decision::Install;
        let mut status = "allowed";

        if script && answer == AgentAnswer::Deny {
            status = "declined";
            let mut text = "The user didn't run the script; nothing changed.".to_owned();
            if !message.is_empty() {
                text.push_str(" The user said: ");
                text.push_str(&message);
            }
            admit(Err(ApiError::with_data(
                api_errors::REFUSED,
                text,
                json!({ "reason": "declined" }),
            )));
        } else if script {
            self.set_ask_item_status(&ask.thread, ask_id, "running", None);
            self.run_script(&ask.thread, ask_id, admit);
            return;
        } else if install && answer == AgentAnswer::Deny {
            status = "declined";
            let mut text = "The user didn't install the plugin; nothing changed.".to_owned();
            if !message.is_empty() {
                text.push_str(" The user said: ");
                text.push_str(&message);
            }
            admit(Err(ApiError::with_data(
                api_errors::REFUSED,
                text,
                json!({ "reason": "declined" }),
            )));
        } else if install {
            self.set_ask_item_status(&ask.thread, ask_id, "running", None);
            self.run_install(&ask.thread, ask_id, &digest, admit);
            return;
        } else if proposal && answer == AgentAnswer::Deny {
            status = "declined";
            let mut text = "The user declined these subtitle edits; nothing changed. Don't propose them again unless they ask.".to_owned();
            if !message.is_empty() {
                text.push_str(" The user said: ");
                text.push_str(&message);
            }
            admit(Err(ApiError::with_data(
                api_errors::REFUSED,
                text,
                json!({ "reason": "declined" }),
            )));
        } else if answer == AgentAnswer::AskAgain {
            status = "retried";
            admit(Err(ApiError::with_data(
                api_errors::STALE_REVISION,
                "The subtitles changed while the user looked at your proposal; read them again and propose the edits again.",
                json!({ "reason": "stale" }),
            )));
        } else if proposal {
            status = "applied";
            self.admit_call(&ask.thread, &ask.operation, &ask.params, false, admit);
        } else if answer == AgentAnswer::Deny {
            status = "denied";
            let text = if message.is_empty() {
                format!("The user denied {}.", tool_name(&ask.operation))
            } else {
                format!("The user denied {}: {message}", tool_name(&ask.operation))
            };
            admit(Err(ApiError::with_data(
                api_errors::REFUSED,
                format!("{text} Don't try it again; ask the user what they want instead."),
                json!({ "reason": "denied" }),
            )));
        } else {
            if answer == AgentAnswer::AllowInThread && ask.kind != Decision::AlwaysAsk {
                let mut inner = self.state.inner.lock().expect("threads");
                if let Some(t) = inner.threads.get_mut(&ask.thread) {
                    t.allowed.insert(allowance_key(&ask.operation, &ask.params));
                }
                status = "allowedInThread";
            }
            self.admit_call(&ask.thread, &ask.operation, &ask.params, false, admit);
        }

        let msg_opt = (!message.is_empty()).then_some(message.as_str());
        self.set_ask_item_status(&ask.thread, ask_id, status, msg_opt);
    }

    fn alloc_id(inner: &mut Inner) -> String {
        loop {
            let n = inner.next_id;
            inner.next_id += 1;
            let id = format!("{n:016x}");
            if !inner.threads.contains_key(&id) {
                return id;
            }
        }
    }

    fn alloc_queued_id(inner: &mut Inner) -> u64 {
        let id = inner.next_queued_id;
        inner.next_queued_id = inner.next_queued_id.saturating_add(1);
        id
    }

    fn alloc_group_id(inner: &mut Inner) -> String {
        loop {
            let n = inner.next_group_id;
            inner.next_group_id += 1;
            let id = format!("grp-{n:08x}");
            if !inner.groups.iter().any(|g| g.id == id) {
                return id;
            }
        }
    }

    fn defaults(&self) -> AgentDefaults {
        self.state
            .wiring
            .defaults
            .as_ref()
            .map(|f| f())
            .unwrap_or_default()
    }

    fn config(&self) -> Option<Config> {
        self.state.wiring.config.as_ref().and_then(|f| f())
    }

    fn requests(&self) -> Option<Arc<dyn AgentRequestsPort>> {
        self.state.wiring.requests.as_ref().and_then(|f| f())
    }

    fn now_ms(&self) -> i64 {
        self.state
            .wiring
            .now_ms
            .as_ref()
            .map(|f| f())
            .unwrap_or_else(default_now_ms)
    }

    fn today_iso(&self) -> String {
        self.state
            .wiring
            .today_iso
            .as_ref()
            .map(|f| f())
            .unwrap_or_else(default_today_iso)
    }

    fn searches(&self) -> bool {
        self.requests().is_some_and(|r| r.web_search())
    }

    fn model_of_thread(&self, thread: &AgentThread) -> Option<ModelRef> {
        let cfg = self.config();
        if let Some(ref m) = thread.model {
            if external_agent_of(m).is_some() {
                return Some(m.clone());
            }
            if cfg
                .as_ref()
                .and_then(|c| c.provider(&m.provider_id))
                .is_some()
            {
                return Some(m.clone());
            }
        }
        cfg.and_then(|c| c.model_for(Role::Chat).cloned())
    }

    fn wire_model(&self, thread: &AgentThread, model: &ModelRef) -> Value {
        let provider = self
            .requests()
            .map(|r| r.wire_provider(&model.provider_id, &thread.project))
            .unwrap_or_else(|| model.provider_id.clone());
        model_json(&ModelRef::new(provider, &model.model_id))
    }

    fn caller_of(&self, inner: &Inner, thread: &AgentThread) -> ApiCaller {
        let attached = inner
            .attached
            .get(&thread.id)
            .map(|docs| docs.iter().map(|d| d.0).collect())
            .unwrap_or_default();
        ApiCaller {
            id: format!("ai:{}", thread.id),
            label: if thread.task.is_some() {
                thread.title.clone()
            } else {
                "AI".to_owned()
            },
            reviewed: true,
            all_documents: false,
            attached,
            skills: true,
            project: (!thread.project.is_empty()).then(|| thread.project.clone()),
            script_approved: false,
            approved_package: None,
        }
    }

    fn save_snapshot(&self, thread: &AgentThread) {
        if let Some(ref store) = self.state.store {
            store.lock().expect("store").save(thread);
        }
    }

    fn push_and_touch(&self, id: &str, item: Value) {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            t.items.push(item);
            t.preview = t.effective_preview();
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
    }

    fn touch_stream_chunk(&self, id: &str) {
        let now = self.now_ms();
        let cb = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            t.updated = now;
            inner
                .on_stream_chunk
                .clone()
                .or_else(|| inner.on_thread_changed.clone())
        };
        if let Some(cb) = cb {
            cb(id);
        }
    }

    fn touch_id(&self, id: &str) {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(id);
        }
    }

    fn set_ask_item_status(
        &self,
        thread_id: &str,
        ask_id: u64,
        status: &str,
        message: Option<&str>,
    ) {
        let now = self.now_ms();
        let (snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(thread_id) else {
                return;
            };
            if let Some(item) = item_with_mut(t, "ask", &json!(ask_id))
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("status".to_owned(), json!(status));
                if let Some(msg) = message {
                    obj.insert("message".to_owned(), json!(msg));
                }
            }
            t.updated = now;
            (t.clone(), inner.on_thread_changed.clone())
        };
        self.save_snapshot(&snap);
        if let Some(cb) = cb {
            cb(thread_id);
        }
    }

    fn ensure_host(&self, external_agent: bool) -> Option<WeakSidecarHost> {
        let candidate = if external_agent {
            self.state.wiring.agent_host.as_ref().and_then(|f| f())
        } else {
            self.requests().and_then(|r| r.host())
        }?;
        if !candidate.is_alive() {
            return None;
        }
        let need_wire = {
            let mut inner = self.state.inner.lock().expect("threads");
            let same = inner.host.as_ref().is_some_and(|h| h.ptr_eq(&candidate));
            if same {
                false
            } else {
                inner.host = Some(candidate.clone());
                inner.live.clear();
                true
            }
        };
        if need_wire {
            let weak_gate = Arc::downgrade(&self.state);
            candidate.set_session_gate(Some(Arc::new(
                move |session, op, params, admit, on_withdraw| {
                    if let Some(state) = weak_gate.upgrade() {
                        AgentThreads { state }.gate(session, op, params, admit, on_withdraw);
                    } else {
                        admit(Err(ApiError::new(
                            api_errors::UNAVAILABLE,
                            "The agent is gone.",
                        )));
                    }
                },
            )));
            let weak_upd = Arc::downgrade(&self.state);
            candidate.on_session_update(Some(Arc::new(move |_method, params| {
                if let Some(state) = weak_upd.upgrade() {
                    AgentThreads { state }.session_update(params);
                }
            })));
            let weak_swarm = Arc::downgrade(&self.state);
            candidate.on_swarm_event(Some(Arc::new(move |_method, params| {
                if let Some(state) = weak_swarm.upgrade() {
                    AgentThreads { state }.handle_swarm_event(params);
                }
            })));
            let weak_focus = Arc::downgrade(&self.state);
            candidate.on_ui_focus(Some(Arc::new(move |_method, params| {
                if let Some(state) = weak_focus.upgrade() {
                    AgentThreads { state }.handle_ui_focus(params);
                }
            })));
            let weak_lost = Arc::downgrade(&self.state);
            candidate.on_lost(Some(Arc::new(move |_reason| {
                let Some(state) = weak_lost.upgrade() else {
                    return;
                };
                let swarms_lost = {
                    let mut inner = state.inner.lock().expect("threads");
                    inner.live.clear();
                    inner.on_swarms_lost.clone()
                };
                if let Some(swarms_lost) = swarms_lost {
                    swarms_lost();
                }
            })));
            self.bind_task_handlers(&candidate);
            self.bind_swarm_handlers(&candidate);
        }
        Some(candidate)
    }

    fn bind_task_handlers(&self, host: &WeakSidecarHost) {
        let weak_cap = Arc::downgrade(&self.state);
        host.handle(
            TASK_CAPABILITIES,
            Arc::new(move |params, req| {
                if let Some(state) = weak_cap.upgrade() {
                    AgentThreads { state }.task_capabilities(&params, req);
                } else {
                    req.fail(rpc::METHOD_NOT_FOUND, "The agent is gone.", Value::Null);
                }
            }),
        );
        let weak_req = Arc::downgrade(&self.state);
        host.handle(
            TASK_REQUEST,
            Arc::new(move |params, req| {
                if let Some(state) = weak_req.upgrade() {
                    AgentThreads { state }.task_request(&params, req);
                } else {
                    req.fail(rpc::METHOD_NOT_FOUND, "The agent is gone.", Value::Null);
                }
            }),
        );
        let weak_st = Arc::downgrade(&self.state);
        host.handle(
            TASK_STATUS,
            Arc::new(move |params, req| {
                if let Some(state) = weak_st.upgrade() {
                    AgentThreads { state }.task_status(&params, req);
                } else {
                    req.fail(rpc::METHOD_NOT_FOUND, "The agent is gone.", Value::Null);
                }
            }),
        );
        let weak_wait = Arc::downgrade(&self.state);
        host.handle(
            TASK_WAIT,
            Arc::new(move |params, req| {
                if let Some(state) = weak_wait.upgrade() {
                    AgentThreads { state }.task_wait(&params, req);
                } else {
                    req.fail(rpc::METHOD_NOT_FOUND, "The agent is gone.", Value::Null);
                }
            }),
        );
        let weak_cancel = Arc::downgrade(&self.state);
        host.handle(
            TASK_CANCEL,
            Arc::new(move |params, req| {
                if let Some(state) = weak_cancel.upgrade() {
                    AgentThreads { state }.task_cancel(&params, req);
                } else {
                    req.fail(rpc::METHOD_NOT_FOUND, "The agent is gone.", Value::Null);
                }
            }),
        );
    }

    fn open_session_payload(
        &self,
        thread: &AgentThread,
        model: &ModelRef,
        wire: &Value,
    ) -> Option<Value> {
        {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.live.insert(thread.id.clone()) {
                return None;
            }
        }
        let defaults = self.defaults();
        let caching = self.requests().is_some_and(|r| r.caching());
        let search = self.searches();
        let cfg = self.config();
        let mut system = SYSTEM_PROMPT.to_owned();
        if let Some(ref task) = thread.task {
            system.push_str("\n\n");
            system.push_str(&match task.swarm {
                Some(ref lease) => worker_system(task, lease),
                None => child_system(task, &task.document_title),
            });
        }
        if let Some(ref instr) = self.state.wiring.instructions {
            let joined = instr(&thread.project);
            if !joined.is_empty() {
                system.push_str("\n\n");
                system.push_str(&joined);
            }
        }
        let mut open = Map::new();
        open.insert("sessionId".to_owned(), json!(thread.id));
        open.insert("model".to_owned(), wire.clone());
        open.insert("system".to_owned(), json!(system));
        open.insert("history".to_owned(), Value::Array(thread.history.clone()));
        open.insert("cacheKey".to_owned(), json!(thread.id));
        open.insert("caching".to_owned(), json!(caching));
        open.insert("webSearch".to_owned(), json!(search));
        open.insert(
            "contextTokens".to_owned(),
            json!(context_window_of(cfg.as_ref(), model)),
        );
        open.insert("autoCompact".to_owned(), json!(defaults.auto_compact));
        open.insert(
            "workflowMode".to_owned(),
            json!(thread.workflow_mode.as_str()),
        );
        if model_supports_effort(cfg.as_ref(), model) {
            open.insert(
                "reasoningEffort".to_owned(),
                json!(thread.reasoning_effort.as_str()),
            );
        }
        open.insert("mode".to_owned(), json!(agent_mode_id(thread.mode)));
        if let Some(agent) = external_agent_of(model) {
            open.insert("agent".to_owned(), json!(agent));
        }
        if let Some(ref task) = thread.task {
            if let Some(ref lease) = task.swarm {
                open.insert(
                    "task".to_owned(),
                    json!({
                        "parent": task.parent,
                        "taskId": task.id,
                        "swarm": {
                            "swarmId": lease.swarm_id,
                            "worker": lease.worker,
                            "scope": lease.scope,
                        },
                    }),
                );
            } else if let Some(ref scope) = task.scope {
                let mut scope_obj = Map::new();
                scope_obj.insert("document".to_owned(), json!(scope.document.0 as i64));
                if !task.lines.is_empty() {
                    scope_obj.insert("lines".to_owned(), json!(task.lines));
                }
                open.insert(
                    "task".to_owned(),
                    json!({
                        "parent": task.parent,
                        "taskId": task.id,
                        "scope": Value::Object(scope_obj),
                    }),
                );
            }
        } else {
            open.insert("delegate".to_owned(), json!(true));
        }
        Some(Value::Object(open))
    }

    fn start_turn(&self, id: &str, mut text: String, extra_parts: Vec<Value>) {
        let Some(thread_snap) = self.thread(id) else {
            return;
        };
        let defaults = self.defaults();
        let model = self.model_of_thread(&thread_snap);
        let agent = model
            .as_ref()
            .and_then(|m| external_agent_of(m).map(str::to_owned));
        let Some(model) = model else {
            self.push_and_touch(id, json!({ "kind": "notice", "notice": "noModel" }));
            return;
        };
        if let Some(ref agent_name) = agent
            && let Some(ref refusal_fn) = self.state.wiring.agent_refusal
        {
            let refused = refusal_fn(agent_name);
            if !refused.is_empty() {
                self.push_and_touch(
                    id,
                    json!({ "kind": "notice", "notice": "notOffered", "detail": refused }),
                );
                return;
            }
        }
        let wire = self.wire_model(&thread_snap, &model);
        let Some(h) = self.ensure_host(agent.is_some()) else {
            self.push_and_touch(id, json!({ "kind": "notice", "notice": "noSidecar" }));
            return;
        };
        if defaults.daily_cap > 0.0 && self.spent_today() >= defaults.daily_cap {
            self.push_and_touch(id, json!({ "kind": "notice", "notice": "dailyCap" }));
            return;
        }
        if thread_snap.cap > 0.0 && thread_snap.cost >= thread_snap.cap {
            self.push_and_touch(id, json!({ "kind": "notice", "notice": "cap" }));
            return;
        }

        let mut asked = text.clone();
        let mut is_results = false;
        {
            let mut inner = self.state.inner.lock().expect("threads");
            if thread_snap.task.is_none()
                && let Some(res_list) = inner.results.remove(id)
                && !res_list.is_empty()
            {
                let mut joined = "Results from your sub-agents:".to_owned();
                for r in res_list {
                    joined.push_str("\n\n");
                    joined.push_str(&r);
                }
                is_results = text.is_empty();
                asked = if is_results {
                    joined.clone()
                } else {
                    format!("{joined}\n\nThe user's message:\n{text}")
                };
                if is_results {
                    text = joined;
                }
            }
        }
        if asked.is_empty() && extra_parts.is_empty() {
            return;
        }

        let caller_id = format!("ai:{id}");
        let label = if is_results {
            String::new()
        } else {
            first_line(&text)
        };
        let parent_turn = thread_snap.task.as_ref().map_or(0, |t| t.parent_turn);
        let turn = self
            .state
            .wiring
            .begin_turn
            .as_ref()
            .map(|f| f(&caller_id, &label, parent_turn))
            .unwrap_or(0);
        let now = self.now_ms();
        let (updated_snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(id) else {
                return;
            };
            if !t.renamed && t.title.is_empty() && !text.is_empty() {
                t.title = first_line(&text);
            }
            let mut item = json!({
                "kind": "user",
                "text": text,
                "turn": turn,
                "history": t.history.len() as i64,
                "time": now,
            });
            if is_results && let Some(obj) = item.as_object_mut() {
                obj.insert("results".to_owned(), json!(true));
            }
            if t.task.is_some()
                && t.items.is_empty()
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("brief".to_owned(), json!(true));
            }
            t.items.push(item);
            t.preview = t.effective_preview();
            t.updated = now;
            let snap = t.clone();
            inner
                .prompt_extras
                .insert(id.to_owned(), extra_parts.clone());
            (snap, inner.on_thread_changed.clone())
        };

        if let Some(open) = self.open_session_payload(&updated_snap, &model, &wire) {
            h.request("session/new", open, Box::new(|_| {}));
        }

        let mut prompt = Vec::new();
        if !asked.is_empty() {
            prompt.push(json!({ "type": "text", "text": asked }));
        }
        prompt.extend(extra_parts);
        let caching = self.requests().is_some_and(|r| r.caching());
        let search = self.searches();
        let cfg = self.config();

        {
            let mut inner = self.state.inner.lock().expect("threads");
            inner.runs.insert(id.to_owned(), Run::new(0, false));
        }
        let weak = Arc::downgrade(&self.state);
        let id_owned = id.to_owned();
        let mut prompt_params = Map::new();
        prompt_params.insert("sessionId".to_owned(), json!(id));
        prompt_params.insert("prompt".to_owned(), Value::Array(prompt));
        prompt_params.insert("model".to_owned(), wire);
        prompt_params.insert("caching".to_owned(), json!(caching));
        prompt_params.insert("webSearch".to_owned(), json!(search));
        prompt_params.insert(
            "contextTokens".to_owned(),
            json!(context_window_of(cfg.as_ref(), &model)),
        );
        prompt_params.insert("autoCompact".to_owned(), json!(defaults.auto_compact));
        prompt_params.insert(
            "workflowMode".to_owned(),
            json!(thread_snap.workflow_mode.as_str()),
        );
        if model_supports_effort(cfg.as_ref(), &model) {
            prompt_params.insert(
                "reasoningEffort".to_owned(),
                json!(thread_snap.reasoning_effort.as_str()),
            );
        }
        prompt_params.insert("mode".to_owned(), json!(agent_mode_id(thread_snap.mode)));
        if is_results {
            prompt_params.insert("automatic".to_owned(), json!(true));
        }
        self.save_snapshot(&updated_snap);
        let req_id = h
            .request(
                "session/prompt",
                Value::Object(prompt_params),
                Box::new(move |result| {
                    if let Some(state) = weak.upgrade() {
                        AgentThreads { state }.finished(&id_owned, result);
                    }
                }),
            )
            .unwrap_or(0);
        let stopped_before_sent = {
            let mut inner = self.state.inner.lock().expect("threads");
            inner.runs.get_mut(id).is_some_and(|run| {
                run.request = req_id;
                !run.finishing && !run.stopped_for.is_empty()
            })
        };
        if stopped_before_sent {
            Self::cancel_prompt(&h, id, req_id);
        }
        if let Some(cb) = cb {
            cb(id);
        }
    }

    fn start_compaction(&self, id: &str, instruction: String, apply: bool) {
        let Some(thread_snap) = self.thread(id) else {
            return;
        };
        let Some(model) = self.model_of_thread(&thread_snap) else {
            self.push_and_touch(id, json!({ "kind": "notice", "notice": "noModel" }));
            return;
        };
        if external_agent_of(&model).is_some() {
            return;
        }
        let wire = self.wire_model(&thread_snap, &model);
        let Some(h) = self.ensure_host(false) else {
            self.push_and_touch(id, json!({ "kind": "notice", "notice": "noSidecar" }));
            return;
        };
        if let Some(open) = self.open_session_payload(&thread_snap, &model, &wire) {
            h.request("session/new", open, Box::new(|_| {}));
        }
        let mut params = Map::new();
        params.insert("sessionId".to_owned(), json!(id));
        if !instruction.is_empty() {
            params.insert("instruction".to_owned(), json!(instruction));
        }
        if !apply {
            params.insert("apply".to_owned(), json!(false));
        }
        {
            let mut inner = self.state.inner.lock().expect("threads");
            inner.runs.insert(id.to_owned(), Run::new(0, true));
        }
        let weak = Arc::downgrade(&self.state);
        let id_owned = id.to_owned();
        let req_id = h
            .request(
                "_hikari/session.compact",
                Value::Object(params),
                Box::new(move |result| {
                    if let Some(state) = weak.upgrade() {
                        AgentThreads { state }.compaction_done(&id_owned, result, apply);
                    }
                }),
            )
            .unwrap_or(0);
        {
            let mut inner = self.state.inner.lock().expect("threads");
            if let Some(run) = inner.runs.get_mut(id) {
                run.request = req_id;
            }
        }
        self.touch_id(id);
    }

    fn compaction_done(&self, id: &str, result: SidecarResult, apply: bool) {
        let stopped = {
            let mut inner = self.state.inner.lock().expect("threads");
            match inner.runs.get_mut(id) {
                Some(r) if r.compaction && !r.finishing => {
                    r.finishing = true;
                    !r.stopped_for.is_empty()
                }
                _ => return,
            }
        };
        if self.thread(id).is_none() {
            self.state.inner.lock().expect("threads").runs.remove(id);
            return;
        }
        match result {
            Err(failure) => {
                let now = self.now_ms();
                let notice_item =
                    (!stopped && failure.error != SidecarError::Cancelled).then(|| {
                        let err: AiError = request_error(&failure);
                        let detail = if err.detail.is_empty() {
                            error_kind_id(err.kind).to_owned()
                        } else {
                            err.detail
                        };
                        json!({
                            "kind": "notice",
                            "notice": "compactFailed",
                            "detail": clipped(&detail, OUTPUT_CHARS),
                        })
                    });
                let snap = {
                    let inner = self.state.inner.lock().expect("threads");
                    inner.threads.get(id).cloned().map(|mut s| {
                        if let Some(ref item) = notice_item {
                            s.items.push(item.clone());
                        }
                        s.updated = now;
                        s
                    })
                };
                if let Some(s) = snap {
                    self.save_snapshot(&s);
                }
                let cb = {
                    let mut inner = self.state.inner.lock().expect("threads");
                    if matches!(
                        failure.error,
                        SidecarError::SidecarLost | SidecarError::Stopped
                    ) {
                        inner.live.clear();
                    }
                    if let Some(t) = inner.threads.get_mut(id) {
                        if let Some(item) = notice_item {
                            t.items.push(item);
                        }
                        t.updated = now;
                    }
                    inner.runs.remove(id);
                    inner.on_thread_changed.clone()
                };
                if let Some(cb) = cb {
                    cb(id);
                }
                return;
            }
            Ok(val) => {
                let compacted = val
                    .get("compacted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let summary = string_at(&val, "summary").to_owned();
                if !apply && !summary.is_empty() {
                    let to = self.create();
                    let now = self.now_ms();
                    let (src_snap, dst_snap, cb_one, cb_all, cb_sum) = {
                        let mut inner = self.state.inner.lock().expect("threads");
                        let Some(src) = inner.threads.get(id).cloned() else {
                            inner.runs.remove(id);
                            return;
                        };
                        let dst = inner.threads.get_mut(&to).expect("new thread");
                        dst.title = src.title.clone();
                        dst.mode = src.mode;
                        dst.model = src.model.clone();
                        dst.history = vec![
                            json!({
                                "author": "user",
                                "parts": [{ "type": "text", "text": FROM_SUMMARY }],
                            }),
                            json!({
                                "author": "assistant",
                                "parts": [{ "type": "text", "text": summary }],
                            }),
                        ];
                        dst.items.push(json!({
                            "kind": "compaction",
                            "from": src.title,
                            "summary": summary,
                        }));
                        dst.updated = now;
                        let dst_snap = dst.clone();
                        if let Some(s) = inner.threads.get_mut(id) {
                            s.updated = now;
                        }
                        let src_snap = inner.threads.get(id).cloned();
                        (
                            src_snap,
                            dst_snap,
                            inner.on_thread_changed.clone(),
                            inner.on_threads_changed.clone(),
                            inner.on_summarised.clone(),
                        )
                    };
                    self.save_snapshot(&dst_snap);
                    if let Some(s) = src_snap {
                        self.save_snapshot(&s);
                    }
                    self.state.inner.lock().expect("threads").runs.remove(id);
                    if let Some(cb) = cb_one {
                        cb(&to);
                        cb(id);
                    }
                    if let Some(cb) = cb_all {
                        cb();
                    }
                    if let Some(cb) = cb_sum {
                        cb(id, &to);
                    }
                    self.run_queued(id);
                    return;
                }
                let now = self.now_ms();
                let notice_item = (apply && !compacted)
                    .then(|| json!({ "kind": "notice", "notice": "nothingToCompact" }));
                let snap = {
                    let inner = self.state.inner.lock().expect("threads");
                    inner.threads.get(id).cloned().map(|mut s| {
                        if let Some(ref item) = notice_item {
                            s.items.push(item.clone());
                        }
                        s.updated = now;
                        s
                    })
                };
                if let Some(s) = snap {
                    self.save_snapshot(&s);
                }
                let cb = {
                    let mut inner = self.state.inner.lock().expect("threads");
                    if let Some(t) = inner.threads.get_mut(id) {
                        if let Some(item) = notice_item {
                            t.items.push(item);
                        }
                        t.updated = now;
                    }
                    inner.runs.remove(id);
                    inner.on_thread_changed.clone()
                };
                if let Some(cb) = cb {
                    cb(id);
                }
            }
        }
        self.run_queued(id);
    }

    fn run_queued(&self, id: &str) {
        if let Some(msg) = self.pop_queued(id) {
            let extra_parts = queued_attachments_to_prompt_parts(&msg.attachments);
            self.start_turn(id, msg.text, extra_parts);
        }
    }

    fn finished(&self, id: &str, result: SidecarResult) {
        let Some((web_calls, stopped_for, compaction_failure)) = ({
            let mut inner = self.state.inner.lock().expect("threads");
            match inner.runs.get_mut(id) {
                Some(r) if !r.finishing => {
                    r.finishing = true;
                    Some((
                        std::mem::take(&mut r.web_calls),
                        std::mem::take(&mut r.stopped_for),
                        std::mem::take(&mut r.compaction_failure),
                    ))
                }
                _ => None,
            }
        }) else {
            return;
        };
        self.close_asks(id, "The turn ended.", "turnEnded");
        let now = self.now_ms();
        let mut notice = String::new();
        let mut detail = String::new();
        let mut clear_live = false;
        let mut drop_live_id = false;
        match result {
            Ok(val) => {
                let reason = string_at(&val, "stopReason");
                match reason {
                    "cancelled" => {
                        notice = if stopped_for.is_empty() {
                            "stopped".to_owned()
                        } else {
                            stopped_for.clone()
                        };
                    }
                    "max_tokens" => notice = "maxTokens".to_owned(),
                    "refusal" => notice = "refusal".to_owned(),
                    "max_turn_requests" => notice = "maxRequests".to_owned(),
                    "compaction_failed" => {
                        notice = "compactFailed".to_owned();
                        detail = compaction_failure.clone();
                    }
                    _ => {}
                }
            }
            Err(failure) => {
                if matches!(
                    failure.error,
                    SidecarError::SidecarLost | SidecarError::Stopped
                ) {
                    notice = "lost".to_owned();
                    detail = failure.message;
                    clear_live = true;
                } else if failure.error == SidecarError::Cancelled {
                    notice = if stopped_for.is_empty() {
                        "stopped".to_owned()
                    } else {
                        stopped_for.clone()
                    };
                } else if stopped_for == SIGNED_OUT {
                    notice = SIGNED_OUT.to_owned();
                } else {
                    let err = request_error(&failure);
                    notice = "failed".to_owned();
                    detail = if err.detail.is_empty() {
                        error_kind_id(err.kind).to_owned()
                    } else {
                        err.detail
                    };
                    if failure.code != rpc::PROVIDER_FAILED {
                        drop_live_id = true;
                    }
                }
            }
        }
        let notice_item = (!notice.is_empty()).then(|| {
            let mut item = json!({ "kind": "notice", "notice": notice });
            if !detail.is_empty()
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("detail".to_owned(), json!(clipped(&detail, OUTPUT_CHARS)));
            }
            item
        });
        let snap = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(mut s) = inner.threads.get(id).cloned() else {
                inner.runs.remove(id);
                return;
            };
            drop_search_results(&mut s, &web_calls);
            if let Some(ref item) = notice_item {
                s.items.push(item.clone());
            }
            s.preview = s.effective_preview();
            s.updated = now;
            s
        };
        self.save_snapshot(&snap);
        let (is_task, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            if clear_live {
                inner.live.clear();
            } else if drop_live_id {
                inner.live.remove(id);
            }
            let is_task = if let Some(t) = inner.threads.get_mut(id) {
                drop_search_results(t, &web_calls);
                if let Some(item) = notice_item {
                    t.items.push(item);
                }
                t.preview = t.effective_preview();
                t.updated = now;
                t.task.is_some()
            } else {
                inner.runs.remove(id);
                return;
            };
            inner.runs.remove(id);
            if notice.is_empty() {
                inner.prompt_extras.remove(id);
            }
            (is_task, inner.on_thread_changed.clone())
        };
        if let Some(cb) = cb {
            cb(id);
        }
        if is_task {
            self.child_ended(id, &notice, &detail);
            return;
        }
        let pending_compact = {
            let mut inner = self.state.inner.lock().expect("threads");
            if notice != "lost" {
                inner.compact_after.remove(id)
            } else {
                inner.compact_after.remove(id);
                None
            }
        };
        if let Some(instruction) = pending_compact {
            self.start_compaction(id, instruction, true);
            return;
        }
        if notice.is_empty() || matches!(notice.as_str(), "maxTokens" | "refusal" | "maxRequests") {
            self.run_queued(id);
            self.deliver_results(id);
        }
    }

    fn session_update(&self, params: &Value) {
        let session_id = string_at(params, "sessionId").to_owned();
        let Some(update) = params.get("update").filter(|v| v.is_object()) else {
            return;
        };
        let kind = string_at(update, "sessionUpdate");

        if kind == "usage" {
            let summary = update
                .get("compaction")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !summary
                && let Some(run) = self
                    .state
                    .inner
                    .lock()
                    .expect("threads")
                    .runs
                    .get_mut(&session_id)
            {
                run.answer_start = None;
            }
            if let Some(usage) = update.get("usage") {
                self.add_usage(&session_id, usage, !summary);
            }
            self.touch_id(&session_id);
            return;
        }

        enum UpdateEmit {
            None,
            StreamChunk,
            Full,
        }

        let search_service = self.requests().and_then(|r| r.search_service());
        let cfg = self.config();
        let now = self.now_ms();
        let emit = {
            let mut inner = self.state.inner.lock().expect("threads");
            if !inner.threads.contains_key(&session_id) {
                return;
            }
            let stamp_thought_duration = |items: &mut [Value]| {
                if let Some(last) = items.last_mut()
                    && matches!(
                        string_at(last, "kind"),
                        "thought" | "thinking" | "reasoning"
                    )
                    && last.get("durationMs").is_none()
                    && let Some(started) = last.get("startedAt").and_then(Value::as_i64)
                    && let Some(obj) = last.as_object_mut()
                {
                    obj.insert("durationMs".to_owned(), json!((now - started).max(0)));
                }
            };
            match kind {
                "agent_message_chunk" | "agent_thought_chunk" | "thinking_chunk" => {
                    let text = update
                        .get("content")
                        .map(|c| string_at(c, "text"))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| string_at(update, "text"));
                    if text.is_empty() {
                        UpdateEmit::None
                    } else {
                        let item_kind = if kind == "agent_message_chunk" {
                            "text"
                        } else {
                            "thought"
                        };
                        let t = inner.threads.get_mut(&session_id).expect("thread");
                        let prev_was_tail = t.items.last().is_some_and(|last| {
                            let last_kind = string_at(last, "kind");
                            matches!(last_kind, "text" | "thought")
                                && last.get("citations").is_none()
                                && last.get("searchSuggestions").is_none()
                                && (last_kind != "thought" || last.get("durationMs").is_none())
                        });
                        if item_kind == "text" {
                            stamp_thought_duration(&mut t.items);
                        }
                        let append_to_last = t.items.last().is_some_and(|last| {
                            string_at(last, "kind") == item_kind
                                && (item_kind != "thought" || last.get("durationMs").is_none())
                        });
                        let (idx, start_offset) = if append_to_last {
                            let idx = t.items.len() - 1;
                            let prev_len = utf16_len(string_at(&t.items[idx], "text"));
                            if let Some(obj) = t.items[idx].as_object_mut() {
                                let mut combined = obj
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned();
                                combined.push_str(text);
                                obj.insert("text".to_owned(), json!(combined));
                            }
                            (idx, prev_len)
                        } else if item_kind == "thought" {
                            t.items.push(json!({
                                "kind": item_kind,
                                "text": text,
                                "startedAt": now,
                            }));
                            (t.items.len() - 1, 0)
                        } else {
                            t.items.push(json!({ "kind": item_kind, "text": text }));
                            (t.items.len() - 1, 0)
                        };
                        let plain_tail = t.items[idx].get("citations").is_none()
                            && t.items[idx].get("searchSuggestions").is_none();
                        if item_kind == "text"
                            && let Some(run) = inner.runs.get_mut(&session_id)
                            && run.answer_start.is_none()
                        {
                            run.answer_start = Some((idx, start_offset));
                        }
                        let tail_qualifies = inner.runs.contains_key(&session_id) && plain_tail;
                        if tail_qualifies && (append_to_last == prev_was_tail) {
                            UpdateEmit::StreamChunk
                        } else {
                            UpdateEmit::Full
                        }
                    }
                }
                "thinking_done" => {
                    let t = inner.threads.get_mut(&session_id).expect("thread");
                    let explicit = update.get("durationMs").and_then(Value::as_i64);
                    if let Some(last) = t.items.last_mut()
                        && matches!(
                            string_at(last, "kind"),
                            "thought" | "thinking" | "reasoning"
                        )
                        && let Some(obj) = last.as_object_mut()
                    {
                        let ms = explicit.unwrap_or_else(|| {
                            obj.get("startedAt")
                                .and_then(Value::as_i64)
                                .map_or(0, |started| (now - started).max(0))
                        });
                        obj.insert("durationMs".to_owned(), json!(ms.max(0)));
                        UpdateEmit::Full
                    } else {
                        UpdateEmit::None
                    }
                }
                "tool_call" => {
                    let t_ref = inner.threads.get_mut(&session_id).expect("thread");
                    stamp_thought_duration(&mut t_ref.items);
                    let call_id = string_at(update, "toolCallId").to_owned();
                    let tool = string_at(update, "title").to_owned();
                    let started_ms = self.now_ms();
                    if let Some(run) = inner.runs.get_mut(&session_id) {
                        run.tool_by_call_id.insert(call_id.clone(), tool.clone());
                        run.tool_started_ms.insert(call_id.clone(), started_ms);
                        if is_web_tool(&tool) {
                            run.web_calls.insert(call_id.clone());
                        }
                    }
                    if string_at(update, "kind") != "edit" || is_batch_edit_tool(&tool) {
                        let input = update.get("rawInput").cloned().unwrap_or(Value::Null);
                        let mut item = json!({
                            "kind": "tool",
                            "id": call_id,
                            "tool": tool,
                            "read": string_at(update, "kind") == "read",
                            "input": input,
                            "status": "running",
                        });
                        if let Some(svc) = search_service
                            && is_web_tool(&tool)
                            && let Some(obj) = item.as_object_mut()
                        {
                            obj.insert("service".to_owned(), json!(search_service_id(svc)));
                        }
                        inner
                            .threads
                            .get_mut(&session_id)
                            .expect("thread")
                            .items
                            .push(item);
                    }
                    UpdateEmit::Full
                }
                "tool_call_update" => {
                    let call_id = string_at(update, "toolCallId").to_owned();
                    let mut output = String::new();
                    if let Some(content) = update.get("content").and_then(Value::as_array) {
                        for c in content {
                            if let Some(inner_c) = c.get("content") {
                                output.push_str(string_at(inner_c, "text"));
                            }
                        }
                    }
                    let status = if string_at(update, "status") == "failed" {
                        "failed"
                    } else {
                        "done"
                    };
                    let now_ms = self.now_ms();
                    let (fallback_tool, duration_ms) = inner
                        .runs
                        .get_mut(&session_id)
                        .map(|r| {
                            let tool = r.tool_by_call_id.get(&call_id).cloned().unwrap_or_default();
                            let dur = r
                                .tool_started_ms
                                .remove(&call_id)
                                .map(|start| (now_ms - start).max(0));
                            (tool, dur)
                        })
                        .unwrap_or_default();
                    let t = inner.threads.get_mut(&session_id).expect("thread");
                    if let Some(item) = item_with_mut(t, "id", &json!(call_id))
                        && string_at(item, "kind") == "tool"
                    {
                        let tool_str = string_at(item, "tool").to_owned();
                        if let Some(obj) = item.as_object_mut() {
                            obj.insert("status".to_owned(), json!(status));
                            if let Some(ms) = duration_ms {
                                obj.insert("durationMs".to_owned(), json!(ms));
                            }
                            if is_web_tool(&tool_str) && status == "done" {
                                obj.insert("urls".to_owned(), urls_of(&tool_str, &output));
                            } else {
                                let kept = if is_batch_edit_tool(&tool_str) {
                                    clipped_batch_output(&output)
                                } else {
                                    clipped(&output, OUTPUT_CHARS)
                                };
                                obj.insert("output".to_owned(), json!(kept));
                            }
                        }
                    } else if status == "failed" {
                        t.items.push(json!({
                            "kind": "tool",
                            "id": call_id,
                            "tool": fallback_tool,
                            "read": false,
                            "status": "failed",
                            "output": clipped(&output, OUTPUT_CHARS),
                        }));
                    }
                    UpdateEmit::Full
                }
                "plan" => {
                    let entries = update.get("entries").cloned().unwrap_or_else(|| json!([]));
                    let t = inner.threads.get_mut(&session_id).expect("thread");
                    if let Some(last) = t.items.last_mut()
                        && string_at(last, "kind") == "plan"
                        && let Some(obj) = last.as_object_mut()
                    {
                        obj.insert("entries".to_owned(), entries);
                    } else {
                        t.items.push(json!({ "kind": "plan", "entries": entries }));
                    }
                    UpdateEmit::Full
                }
                "sources" => {
                    let answer_start = inner.runs.get(&session_id).and_then(|r| r.answer_start);
                    let model = inner
                        .threads
                        .get(&session_id)
                        .and_then(|t| self.model_of_thread(t));
                    let is_gemini = cfg
                        .as_ref()
                        .zip(model.as_ref())
                        .and_then(|(c, m)| c.provider(&m.provider_id))
                        .is_some_and(|p| p.preset == Preset::Gemini);
                    let t = inner.threads.get_mut(&session_id).expect("thread");
                    let mut reset_start = false;
                    let answer_idx = answer_start.and_then(|(idx, _)| {
                        (idx < t.items.len() && string_at(&t.items[idx], "kind") == "text")
                            .then_some(idx)
                    });
                    if let (Some(idx), Some((_, base))) = (answer_idx, answer_start) {
                        let length = offset_at(update, "textLength");
                        let placeable = length.is_some_and(|l| {
                            base + l == utf16_len(string_at(&t.items[idx], "text"))
                        });
                        let mut cited: Vec<Value> = t.items[idx]
                            .get("citations")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if let Some(citations) = update.get("citations").and_then(Value::as_array) {
                            for c in citations {
                                let url = string_at(c, "url");
                                if url.is_empty()
                                    || cited.iter().any(|k| string_at(k, "url") == url)
                                {
                                    continue;
                                }
                                let title = string_at(c, "title");
                                let mut kept = json!({
                                    "index": (cited.len() + 1) as i64,
                                    "url": url,
                                    "title": if title.is_empty() { url } else { title },
                                });
                                let quote = string_at(c, "quote");
                                if !quote.is_empty()
                                    && let Some(obj) = kept.as_object_mut()
                                {
                                    obj.insert(
                                        "quote".to_owned(),
                                        json!(clipped(quote, OUTPUT_CHARS)),
                                    );
                                }
                                if placeable
                                    && let (Some(from), Some(to), Some(len)) =
                                        (offset_at(c, "start"), offset_at(c, "end"), length)
                                    && from < to
                                    && to <= len
                                    && let Some(obj) = kept.as_object_mut()
                                {
                                    obj.insert("start".to_owned(), json!((base + from) as i64));
                                    obj.insert("end".to_owned(), json!((base + to) as i64));
                                }
                                cited.push(kept);
                            }
                        }
                        if let Some(obj) = t.items[idx].as_object_mut() {
                            if !cited.is_empty() {
                                obj.insert("citations".to_owned(), Value::Array(cited));
                            }
                            let suggestions = string_at(update, "searchSuggestions");
                            if !suggestions.is_empty() {
                                obj.insert("searchSuggestions".to_owned(), json!(suggestions));
                            }
                        }
                    }
                    if let Some(searches) = update
                        .get("searches")
                        .and_then(Value::as_array)
                        .filter(|a| !a.is_empty())
                    {
                        let item = json!({
                            "kind": "search",
                            "by": if is_gemini { "google" } else { "provider" },
                            "searches": searches,
                        });
                        if let (Some(idx), Some((_, 0))) = (answer_idx, answer_start) {
                            t.items.insert(idx, item);
                            reset_start = true;
                        } else {
                            t.items.push(item);
                        }
                    }
                    if reset_start && let Some(run) = inner.runs.get_mut(&session_id) {
                        run.answer_start = None;
                    }
                    UpdateEmit::Full
                }
                "search_failed" => {
                    let already = inner
                        .runs
                        .get_mut(&session_id)
                        .map(|r| std::mem::replace(&mut r.search_failure_shown, true))
                        .unwrap_or(false);
                    if !already {
                        let status = update
                            .get("httpStatus")
                            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
                            .unwrap_or(0);
                        inner
                            .threads
                            .get_mut(&session_id)
                            .expect("thread")
                            .items
                            .push(json!({
                                "kind": "notice",
                                "notice": if string_at(update, "reason") == "key" {
                                    "searchKey"
                                } else {
                                    "searchUsedUp"
                                },
                                "service": string_at(update, "service"),
                                "status": status,
                            }));
                        UpdateEmit::Full
                    } else {
                        UpdateEmit::None
                    }
                }
                "compacted" => {
                    let t = inner.threads.get_mut(&session_id).expect("thread");
                    apply_compaction(t, update);
                    let before = update.get("before").cloned().unwrap_or(json!(0));
                    let after = update.get("after").cloned().unwrap_or(json!(0));
                    let mut item = json!({
                        "kind": "compaction",
                        "before": before,
                        "after": after,
                    });
                    let summary = string_at(update, "summary");
                    if !summary.is_empty()
                        && let Some(obj) = item.as_object_mut()
                    {
                        obj.insert("summary".to_owned(), json!(summary));
                    }
                    if let Some(a) = update.get("after").and_then(Value::as_i64) {
                        t.context_tokens = a;
                    }
                    t.items.push(item);
                    UpdateEmit::Full
                }
                "compaction_failed" => {
                    if let Some(run) = inner.runs.get_mut(&session_id) {
                        run.compaction_failure = clipped(string_at(update, "reason"), OUTPUT_CHARS);
                    }
                    UpdateEmit::None
                }
                "history" => {
                    if let Some(msg) = update.get("message").filter(|v| v.is_object()) {
                        inner
                            .threads
                            .get_mut(&session_id)
                            .expect("thread")
                            .history
                            .push(without_images(msg.clone()));
                    }
                    UpdateEmit::None
                }
                _ => UpdateEmit::None,
            }
        };
        match emit {
            UpdateEmit::None => {}
            UpdateEmit::StreamChunk => self.touch_stream_chunk(&session_id),
            UpdateEmit::Full => self.touch_id(&session_id),
        }
    }

    fn gate(
        &self,
        session: &str,
        operation: &str,
        params: &Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        if !is_git_change(operation) {
            self.gate_now(session, operation, params, admit, on_withdraw);
            return;
        }
        let withdrawal = Arc::new(Mutex::new(Withdrawal::NotYet));
        let on_its_withdrawal = Arc::clone(&withdrawal);
        on_withdraw(Box::new(move || {
            let mut withdrawal = on_its_withdrawal.lock().expect("withdrawal");
            let before = std::mem::replace(&mut *withdrawal, Withdrawal::Withdrawn);
            drop(withdrawal);
            if let Withdrawal::Then(then) = before {
                then();
            }
        }));
        let state = Arc::downgrade(&self.state);
        let (session, operation) = (session.to_owned(), operation.to_owned());
        let params = params.clone();
        let gate = Box::new(move || {
            let Some(state) = state.upgrade() else {
                let message = "The agent is gone.";
                admit(Err(ApiError::new(api_errors::UNAVAILABLE, message)));
                return;
            };
            if matches!(
                *withdrawal.lock().expect("withdrawal"),
                Withdrawal::Withdrawn
            ) {
                return;
            }
            let on_withdraw: SessionWithdraw = Box::new(move |then| {
                let mut now = withdrawal.lock().expect("withdrawal");
                if matches!(*now, Withdrawal::Withdrawn) {
                    drop(now);
                    then();
                } else {
                    *now = Withdrawal::Then(then);
                }
            });
            AgentThreads { state }.gate_now(&session, &operation, &params, admit, on_withdraw);
        });
        if let Err(unsent) = self.state.git_gates.send(gate) {
            unsent.0();
        }
    }

    fn has_stopped(&self, session: &str) -> bool {
        let inner = self.state.inner.lock().expect("threads");
        let run = inner.runs.get(session);
        run.is_none_or(|run| !run.stopped_for.is_empty())
    }

    fn gate_now(
        &self,
        session: &str,
        operation: &str,
        params: &Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let (thread, caller, run_stopped) = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get(session) else {
                drop(inner);
                admit(Err(ApiError::new(
                    api_errors::NOT_GRANTED,
                    "No agent thread has that id.",
                )));
                return;
            };
            let caller = self.caller_of(&inner, t);
            let run_stopped = inner
                .runs
                .get(session)
                .is_none_or(|r| !r.stopped_for.is_empty());
            (t.clone(), caller, run_stopped)
        };

        let is_write = is_change(operation);

        if let Some(ref task) = thread.task {
            let outside = if operation == MCP_CALL_OPERATION || operation == PLUGIN_TOOL_OPERATION {
                let read_only = params
                    .get("readOnly")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !read_only {
                    Some(if operation == MCP_CALL_OPERATION {
                        "A sub-agent may only read through MCP tools.".to_owned()
                    } else {
                        "A sub-agent may only use a plugin's trusted read tools.".to_owned()
                    })
                } else {
                    None
                }
            } else if is_write {
                if let Some(ref lease) = task.swarm {
                    self.outside_lease(lease, &caller, operation, params)
                } else if let Some(ref scope) = task.scope {
                    let target = self.state.wiring.editing_target.as_ref().and_then(|f| f());
                    outside_scope(scope, operation, params, target)
                } else {
                    Some("This sub-agent's task has ended.".to_owned())
                }
            } else {
                None
            };
            if let Some(msg) = outside {
                admit(Err(ApiError::new(api_errors::NOT_GRANTED, msg)));
                return;
            }
        }

        if operation == MCP_CALL_OPERATION {
            self.gate_mcp(&thread, params, run_stopped, admit, on_withdraw);
            return;
        }
        if operation == PLUGIN_TOOL_OPERATION {
            self.gate_plugin_tool(&thread, params, run_stopped, admit, on_withdraw);
            return;
        }
        if !is_write {
            self.admit_call(&thread.id, operation, params, false, admit);
            return;
        }
        if run_stopped {
            admit(Err(turn_stopped()));
            return;
        }
        if !asks_permission(operation) {
            self.admit_call(&thread.id, operation, params, false, admit);
            return;
        }
        if let Some(setting) = user_only_setting(operation, params) {
            admit(Err(ApiError::with_data(
                api_errors::REFUSED,
                format!(
                    "Only the user can change \"{setting}\". Tell them what to change it to in Settings."
                ),
                json!({ "setting": setting, "reason": "user_only" }),
            )));
            return;
        }

        let safe_folders = self
            .state
            .wiring
            .safe_folders
            .as_ref()
            .map(|f| f())
            .unwrap_or_default();
        let safe_refs: Vec<&str> = safe_folders.iter().map(String::as_str).collect();
        let write_target = |p: &Value| {
            self.state
                .wiring
                .api
                .as_ref()
                .and_then(|a| a.write_target(&caller, p))
        };
        let holds_code_or_settings = |path: &str| {
            let api = self.state.wiring.api.as_ref();
            api.is_none_or(|api| api.holds_code_or_settings(path))
        };
        let risk = always_ask(
            operation,
            params,
            write_target,
            &holds_code_or_settings,
            &safe_refs,
            &thread.project,
        );
        let api = self.state.wiring.api.as_ref();
        let staging = match api.filter(|_| is_staging(operation)) {
            Some(api) => api.settle(&caller, operation, params),
            None => Ok(None),
        };
        let staging = match staging {
            Ok(staging) => staging,
            Err(failure) => {
                admit(Err(failure));
                return;
            }
        };
        if staging.is_some() && self.has_stopped(session) {
            admit(Err(turn_stopped()));
            return;
        }
        let params = staging.as_ref().map_or(params, |staging| &staging.params);
        let must_ask = staging.as_ref().filter(|staging| staging.must_ask);
        let resolves = |staging: &SettledCall| {
            let mut told = staging.about.iter();
            told.any(|(what, _)| what.starts_with("resolves"))
        };
        let reason = match must_ask {
            Some(staging) if resolves(staging) => "It marks a conflict as resolved.",
            Some(_) => "It loses a version of a file that was staged before.",
            None => &risk.reason,
        };
        let is_risky = risk.risk != Risk::None || must_ask.is_some();
        let allowed = thread.allowed.contains(&allowance_key(operation, params));
        match decide(thread.mode, operation, is_risky, allowed) {
            Decision::Run => self.admit_call(&thread.id, operation, params, false, admit),
            Decision::Judge => self.judge(&thread, operation, params, admit, on_withdraw),
            Decision::Ask => self.open_ask(
                &thread,
                Decision::Ask,
                operation,
                params,
                "",
                admit,
                on_withdraw,
            ),
            Decision::AlwaysAsk => self.open_ask(
                &thread,
                Decision::AlwaysAsk,
                operation,
                params,
                reason,
                admit,
                on_withdraw,
            ),
            Decision::Propose => self.open_proposal(&thread, params, admit, on_withdraw),
            Decision::Script => self.open_script(&thread, params, admit, on_withdraw),
            Decision::Install => self.open_install(&thread, &caller, params, admit, on_withdraw),
        }
    }

    fn gate_mcp(
        &self,
        thread: &AgentThread,
        params: &Value,
        run_stopped: bool,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let flag = |k: &str| params.get(k).and_then(Value::as_bool).unwrap_or(false);
        let read_only = flag("readOnly");
        let decision = decide_mcp(
            thread.mode,
            read_only,
            flag("destructive"),
            flag("approved"),
            thread
                .allowed
                .contains(&allowance_key(MCP_CALL_OPERATION, params)),
        );
        if !read_only && run_stopped {
            admit(Err(turn_stopped()));
            return;
        }
        match decision {
            Decision::Run => self.admit_call(&thread.id, MCP_CALL_OPERATION, params, false, admit),
            Decision::Judge => {
                self.judge(thread, MCP_CALL_OPERATION, params, admit, on_withdraw)
            }
            Decision::Ask => self.open_ask(
                thread,
                Decision::Ask,
                MCP_CALL_OPERATION,
                params,
                "",
                admit,
                on_withdraw,
            ),
            Decision::AlwaysAsk | Decision::Propose | Decision::Script | Decision::Install => self
                .open_ask(
                    thread,
                    Decision::AlwaysAsk,
                    MCP_CALL_OPERATION,
                    params,
                    "Its MCP server doesn't promise that it only reads or changes nothing it can't undo.",
                    admit,
                    on_withdraw,
                ),
        }
    }

    fn gate_plugin_tool(
        &self,
        thread: &AgentThread,
        params: &Value,
        run_stopped: bool,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        if params
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            self.admit_call(&thread.id, PLUGIN_TOOL_OPERATION, params, false, admit);
            return;
        }
        if run_stopped {
            admit(Err(turn_stopped()));
            return;
        }
        let allowed = thread
            .allowed
            .contains(&allowance_key(PLUGIN_TOOL_OPERATION, params));
        match decide(thread.mode, PLUGIN_TOOL_OPERATION, false, allowed) {
            Decision::Run => {
                self.admit_call(&thread.id, PLUGIN_TOOL_OPERATION, params, false, admit)
            }
            Decision::Judge => {
                self.judge(thread, PLUGIN_TOOL_OPERATION, params, admit, on_withdraw)
            }
            _ => self.open_ask(
                thread,
                Decision::Ask,
                PLUGIN_TOOL_OPERATION,
                params,
                "",
                admit,
                on_withdraw,
            ),
        }
    }

    fn judge(
        &self,
        thread: &AgentThread,
        operation: &str,
        params: &Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let Some(requests) = self.requests() else {
            self.open_ask(
                thread,
                Decision::Ask,
                operation,
                params,
                NO_JUDGE,
                admit,
                on_withdraw,
            );
            return;
        };
        let root_items = {
            let inner = self.state.inner.lock().expect("threads");
            if let Some(ref task) = thread.task
                && let Some(parent) = inner.threads.get(&task.parent)
            {
                parent.items.clone()
            } else {
                thread.items.clone()
            }
        };
        let messages: Vec<String> = root_items
            .iter()
            .filter(|item| {
                string_at(item, "kind") == "user"
                    && item.get("results").is_none()
                    && item.get("brief").is_none()
            })
            .map(|item| string_at(item, "text").to_owned())
            .collect();
        let brief = thread.task.as_ref().map(|t| t.brief.as_str()).unwrap_or("");
        let judge_model = self
            .config()
            .and_then(|c| c.model_for(Role::Judge).cloned());

        let done = Arc::new(AtomicBool::new(false));
        let stream_slot = Arc::new(AtomicU64::new(0));
        let withdraw_cb: Arc<Mutex<Option<WithdrawBox>>> = Arc::new(Mutex::new(None));
        {
            let done_w = Arc::clone(&done);
            let stream_w = Arc::clone(&stream_slot);
            let req_w = Arc::clone(&requests);
            let withdraw_cb_w = Arc::clone(&withdraw_cb);
            on_withdraw(Box::new(move || {
                if !done_w.swap(true, Ordering::SeqCst) {
                    let s = stream_w.load(Ordering::SeqCst);
                    if s != 0 {
                        req_w.cancel(s);
                    }
                }
                if let Some(cb) = withdraw_cb_w.lock().expect("withdraw").take() {
                    cb();
                }
            }));
        }

        let weak = Arc::downgrade(&self.state);
        let id = thread.id.clone();
        let op_owned = operation.to_owned();
        let params_owned = params.clone();
        let admit_slot = Arc::new(Mutex::new(Some(admit)));
        let done_ev = Arc::clone(&done);
        let withdraw_slot = Arc::clone(&withdraw_cb);

        let msg_refs: Vec<&str> = messages.iter().map(String::as_str).collect();
        let stream_id = requests.complete(
            Role::Judge,
            judge_request(operation, params, &msg_refs, brief),
            Arc::new(move |event| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                if done_ev.load(Ordering::SeqCst) {
                    return;
                }
                match event {
                    StreamEvent::Finished(fin) => {
                        if done_ev.swap(true, Ordering::SeqCst) {
                            return;
                        }
                        let Some(admit) = admit_slot.lock().expect("admit").take() else {
                            return;
                        };
                        let threads = AgentThreads { state };
                        if let Some(ref jm) = judge_model
                            && let Some(cfg) = threads.config()
                            && let Some(cost) =
                                cost_of(&fin.usage, price_of(Some(&cfg), jm).as_ref())
                        {
                            threads.charge_thread_and_parent(&id, cost);
                        }
                        let (t_opt, run_stopped) = {
                            let inner = threads.state.inner.lock().expect("threads");
                            (
                                inner.threads.get(&id).cloned(),
                                inner
                                    .runs
                                    .get(&id)
                                    .is_none_or(|r| !r.stopped_for.is_empty()),
                            )
                        };
                        let Some(t) = t_opt else {
                            admit(Err(ApiError::new(
                                api_errors::REFUSED,
                                "The thread is gone.",
                            )));
                            return;
                        };
                        if run_stopped {
                            admit(Err(turn_stopped()));
                            return;
                        }
                        let verdict = judge_verdict(&fin.text);
                        if verdict.approved {
                            threads.admit_call(&id, &op_owned, &params_owned, true, admit);
                        } else {
                            let ws = Arc::clone(&withdraw_slot);
                            let forward_withdraw: SessionWithdraw = Box::new(move |cb| {
                                *ws.lock().expect("withdraw") = Some(cb);
                            });
                            threads.open_ask(
                                &t,
                                Decision::Judge,
                                &op_owned,
                                &params_owned,
                                &verdict.reason,
                                admit,
                                forward_withdraw,
                            );
                        }
                    }
                    StreamEvent::Failed(err) => {
                        if done_ev.swap(true, Ordering::SeqCst) {
                            return;
                        }
                        if err.kind == ErrorKind::Cancelled {
                            return;
                        }
                        let Some(admit) = admit_slot.lock().expect("admit").take() else {
                            return;
                        };
                        let threads = AgentThreads { state };
                        let (t_opt, run_stopped) = {
                            let inner = threads.state.inner.lock().expect("threads");
                            (
                                inner.threads.get(&id).cloned(),
                                inner
                                    .runs
                                    .get(&id)
                                    .is_none_or(|r| !r.stopped_for.is_empty()),
                            )
                        };
                        let Some(t) = t_opt else {
                            admit(Err(ApiError::new(
                                api_errors::REFUSED,
                                "The thread is gone.",
                            )));
                            return;
                        };
                        if run_stopped {
                            admit(Err(turn_stopped()));
                            return;
                        }
                        let ws = Arc::clone(&withdraw_slot);
                        let forward_withdraw: SessionWithdraw = Box::new(move |cb| {
                            *ws.lock().expect("withdraw") = Some(cb);
                        });
                        if err.kind == ErrorKind::NoProvider {
                            threads.open_ask(
                                &t,
                                Decision::Ask,
                                &op_owned,
                                &params_owned,
                                NO_JUDGE,
                                admit,
                                forward_withdraw,
                            );
                        } else {
                            let why = if err.detail.is_empty() {
                                error_kind_id(err.kind).to_owned()
                            } else {
                                err.detail
                            };
                            threads.open_ask(
                                &t,
                                Decision::Judge,
                                &op_owned,
                                &params_owned,
                                &format!("The judge couldn't answer: {}", clipped(&why, 200)),
                                admit,
                                forward_withdraw,
                            );
                        }
                    }
                    _ => {}
                }
            }),
        );
        stream_slot.store(stream_id, Ordering::SeqCst);
    }

    fn charge_thread_and_parent(&self, id: &str, cost: f64) {
        let day = self.today_iso();
        if let Some(ref store) = self.state.store {
            store.lock().expect("store").spend(&day, cost);
        }
        {
            let mut inner = self.state.inner.lock().expect("threads");
            if let Some(t) = inner.threads.get_mut(id) {
                t.cost += cost;
            }
        }
        self.charge_parent(id, cost);
    }

    #[allow(clippy::too_many_arguments)]
    fn open_ask(
        &self,
        thread: &AgentThread,
        kind: Decision,
        operation: &str,
        params: &Value,
        reason: &str,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let kind_type = match kind {
            Decision::AlwaysAsk => "always",
            Decision::Judge => "judge",
            _ => "ask",
        };
        let settled = match self.settle(thread, kind, operation, params) {
            Ok(settled) => settled,
            Err(failure) => {
                admit(Err(failure));
                return;
            }
        };
        if settled.is_some() && self.has_stopped(&thread.id) {
            admit(Err(turn_stopped()));
            return;
        }
        let params = settled.as_ref().map_or(params, |settled| &settled.params);
        let tool_label = if operation == MCP_CALL_OPERATION {
            format!(
                "{}: {}",
                string_at(params, "serverName"),
                string_at(params, "tool")
            )
        } else if operation == PLUGIN_TOOL_OPERATION {
            format!(
                "{}: {}",
                string_at(params, "pluginName"),
                string_at(params, "command")
            )
        } else {
            tool_name(operation)
        };
        let mut item = json!({
            "kind": "ask",
            "type": kind_type,
            "tool": tool_label,
            "operation": operation,
            "params": clipped(&serde_json::to_string(params).unwrap_or_default(), OUTPUT_CHARS),
            "area": ask_area(operation),
            "reason": reason,
            "status": "open",
        });
        if let Some(summary) = self
            .state
            .wiring
            .api
            .as_ref()
            .and_then(|a| a.operation_summary(operation))
            && let Some(obj) = item.as_object_mut()
        {
            obj.insert("summary".to_owned(), json!(summary));
        }
        if let (Some(settled), Some(obj)) = (&settled, item.as_object_mut()) {
            let about = settled.about.iter();
            let about = about.map(|(what, text)| json!({ "what": what, "text": text }));
            obj.insert("about".to_owned(), about.collect());
        }
        if operation == "document.apply" {
            let edits = self.read_edits(thread, params);
            if let Some(obj) = item.as_object_mut() {
                obj.insert("rows".to_owned(), edits.rows);
                if let Some(doc) = edits.document {
                    obj.insert("document".to_owned(), json!(doc.0 as i64));
                    if let Some(ref title_fn) = self.state.wiring.document_title {
                        obj.insert("title".to_owned(), json!(title_fn(doc)));
                    }
                }
            }
        } else if operation == "settings.set"
            && let Some(obj) = item.as_object_mut()
        {
            obj.insert("setting".to_owned(), json!(string_at(params, "setting")));
            if let Some(val) = params.get("value") {
                let s = val
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| serde_json::to_string(val).unwrap_or_default());
                obj.insert("value".to_owned(), json!(clipped(&s, TITLE_CHARS)));
            }
        }
        let ask = AgentAsk {
            id: 0,
            thread: thread.id.clone(),
            kind,
            operation: operation.to_owned(),
            params: params.clone(),
            reason: reason.to_owned(),
            document: None,
            stale: false,
        };
        self.wait_ask(&thread.id, ask, item, admit, on_withdraw);
    }

    fn settle(
        &self,
        thread: &AgentThread,
        kind: Decision,
        operation: &str,
        params: &Value,
    ) -> Result<Option<SettledCall>, ApiError> {
        let api = self.state.wiring.api.as_ref();
        let is_told = is_staging(operation) || kind == Decision::AlwaysAsk;
        let Some(api) = api.filter(|_| is_told && is_git_change(operation)) else {
            return Ok(None);
        };
        let caller = {
            let inner = self.state.inner.lock().expect("threads");
            self.caller_of(&inner, thread)
        };
        api.settle(&caller, operation, params)
    }

    fn read_edits(&self, thread: &AgentThread, params: &Value) -> ProposedEdits {
        let document = params
            .get("document")
            .and_then(Value::as_u64)
            .map(DocumentId)
            .or_else(|| self.state.wiring.editing_target.as_ref().and_then(|f| f()));
        let edits = params
            .get("edits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let ids = proposed_line_ids(&edits);
        let mut lines = BTreeMap::new();
        let mut stale = false;
        if let Some(ref api) = self.state.wiring.api
            && !ids.is_empty()
        {
            let caller = {
                let inner = self.state.inner.lock().expect("threads");
                self.caller_of(&inner, thread)
            };
            let mut ask = json!({ "ids": ids, "fields": ["text"] });
            if let Some(doc) = document
                && let Some(obj) = ask.as_object_mut()
            {
                obj.insert("document".to_owned(), json!(doc.0 as i64));
            }
            if let Ok(res) = api.call(&caller, "lines.get", ask) {
                if let Some(arr) = res.get("lines").and_then(Value::as_array) {
                    for line in arr {
                        if let Some(id) = line.get("id").and_then(Value::as_i64) {
                            lines.insert(id, line.clone());
                        }
                    }
                }
                if let (Some(now), Some(proposed)) = (res.get("revision"), params.get("revision"))
                    && !proposed.is_null()
                    && now != proposed
                {
                    stale = true;
                }
            }
        }
        let rows: Vec<Value> = edits.iter().map(|e| proposal_row(e, &lines)).collect();
        ProposedEdits {
            document,
            rows: Value::Array(rows),
            stale,
        }
    }

    fn open_proposal(
        &self,
        thread: &AgentThread,
        params: &Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let edits = self.read_edits(thread, params);
        let title = edits
            .document
            .and_then(|d| self.state.wiring.document_title.as_ref().map(|f| f(d)))
            .unwrap_or_default();
        let mut item = json!({
            "kind": "proposal",
            "name": string_at(params, "name"),
            "title": title,
            "rows": edits.rows,
            "status": if edits.stale { "stale" } else { "open" },
        });
        if let Some(doc) = edits.document
            && let Some(obj) = item.as_object_mut()
        {
            obj.insert("document".to_owned(), json!(doc.0 as i64));
        }
        let ask = AgentAsk {
            id: 0,
            thread: thread.id.clone(),
            kind: Decision::Propose,
            operation: "document.apply".to_owned(),
            params: params.clone(),
            reason: String::new(),
            document: edits.document,
            stale: edits.stale,
        };
        self.wait_ask(&thread.id, ask, item, admit, on_withdraw);
    }

    fn open_script(
        &self,
        thread: &AgentThread,
        params: &Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let script = string_at(params, "script");
        let document = self.state.wiring.editing_target.as_ref().and_then(|f| f());
        let line_count =
            script.bytes().filter(|&b| b == b'\n').count() + usize::from(!script.ends_with('\n'));
        let title = document
            .and_then(|d| self.state.wiring.document_title.as_ref().map(|f| f(d)))
            .unwrap_or_default();
        let needs = self
            .state
            .wiring
            .script_needs
            .as_ref()
            .map(|f| f(script))
            .unwrap_or_else(|| json!([]));
        let item = json!({
            "kind": "script",
            "name": string_at(params, "name"),
            "macro": string_at(params, "macro"),
            "script": script,
            "lines": line_count as i64,
            "title": title,
            "needs": needs,
            "status": "open",
        });
        let ask = AgentAsk {
            id: 0,
            thread: thread.id.clone(),
            kind: Decision::Script,
            operation: "automation.run".to_owned(),
            params: params.clone(),
            reason: String::new(),
            document: None,
            stale: false,
        };
        self.wait_ask(&thread.id, ask, item, admit, on_withdraw);
    }

    fn run_script(&self, thread_id: &str, ask_id: u64, admit: SessionAdmit) {
        let mut caller = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get(thread_id) else {
                drop(inner);
                admit(Err(ApiError::new(
                    api_errors::REFUSED,
                    "The thread is gone.",
                )));
                return;
            };
            self.caller_of(&inner, t)
        };
        caller.script_approved = true;
        let weak = Arc::downgrade(&self.state);
        let id = thread_id.to_owned();
        admit(Ok(SessionAdmission {
            caller,
            params: None,
            ran: Some(Box::new(move |result| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                let threads = AgentThreads { state };
                let now = threads.now_ms();
                let (snap, cb) = {
                    let mut inner = threads.state.inner.lock().expect("threads");
                    let Some(t) = inner.threads.get_mut(&id) else {
                        return;
                    };
                    if let Some(item) = item_with_mut(t, "ask", &json!(ask_id))
                        && let Some(obj) = item.as_object_mut()
                    {
                        match result {
                            Ok(val) => {
                                let outcome = string_at(val, "outcome");
                                obj.insert(
                                    "status".to_owned(),
                                    json!(if outcome == "applied" {
                                        "ran"
                                    } else {
                                        "failed"
                                    }),
                                );
                                obj.insert("outcome".to_owned(), json!(outcome));
                                obj.insert("result".to_owned(), json!(string_at(val, "message")));
                                obj.insert("file".to_owned(), json!(string_at(val, "file")));
                            }
                            Err(err) => {
                                obj.insert("status".to_owned(), json!("failed"));
                                obj.insert("result".to_owned(), json!(err.message));
                            }
                        }
                    }
                    t.updated = now;
                    (t.clone(), inner.on_thread_changed.clone())
                };
                threads.save_snapshot(&snap);
                if let Some(cb) = cb {
                    cb(&id);
                }
            })),
        }));
    }

    fn open_install(
        &self,
        thread: &AgentThread,
        caller: &ApiCaller,
        params: &Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let Some(ref api) = self.state.wiring.api else {
            admit(Err(ApiError::new(
                api_errors::UNAVAILABLE,
                "Plugins are not available.",
            )));
            return;
        };
        let mut item = match api.call(caller, "plugins.review", params.clone()) {
            Ok(val) => val,
            Err(err) => {
                admit(Err(err));
                return;
            }
        };
        if let Some(obj) = item.as_object_mut() {
            obj.insert("kind".to_owned(), json!("install"));
            obj.insert("status".to_owned(), json!("open"));
        }
        let ask = AgentAsk {
            id: 0,
            thread: thread.id.clone(),
            kind: Decision::Install,
            operation: "plugins.install".to_owned(),
            params: params.clone(),
            reason: String::new(),
            document: None,
            stale: false,
        };
        self.wait_ask(&thread.id, ask, item, admit, on_withdraw);
    }

    fn run_install(&self, thread_id: &str, ask_id: u64, digest: &str, admit: SessionAdmit) {
        let mut caller = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get(thread_id) else {
                drop(inner);
                admit(Err(ApiError::new(
                    api_errors::REFUSED,
                    "The thread is gone.",
                )));
                return;
            };
            self.caller_of(&inner, t)
        };
        caller.approved_package = Some(digest.to_owned());
        let weak = Arc::downgrade(&self.state);
        let id = thread_id.to_owned();
        admit(Ok(SessionAdmission {
            caller,
            params: None,
            ran: Some(Box::new(move |result| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                let threads = AgentThreads { state };
                let now = threads.now_ms();
                let (snap, cb) = {
                    let mut inner = threads.state.inner.lock().expect("threads");
                    let Some(t) = inner.threads.get_mut(&id) else {
                        return;
                    };
                    if let Some(item) = item_with_mut(t, "ask", &json!(ask_id))
                        && let Some(obj) = item.as_object_mut()
                    {
                        match result {
                            Ok(_) => {
                                obj.insert("status".to_owned(), json!("installed"));
                            }
                            Err(err) => {
                                obj.insert("status".to_owned(), json!("failed"));
                                obj.insert("result".to_owned(), json!(err.message));
                            }
                        }
                    }
                    t.updated = now;
                    (t.clone(), inner.on_thread_changed.clone())
                };
                threads.save_snapshot(&snap);
                if let Some(cb) = cb {
                    cb(&id);
                }
            })),
        }));
    }

    fn wait_ask(
        &self,
        thread_id: &str,
        mut ask: AgentAsk,
        mut item: Value,
        admit: SessionAdmit,
        on_withdraw: SessionWithdraw,
    ) {
        let now = self.now_ms();
        let (ask_id, snap, cb_changed, cb_asked) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let id = inner.next_ask;
            inner.next_ask += 1;
            ask.id = id;
            if let Some(obj) = item.as_object_mut() {
                obj.insert("ask".to_owned(), json!(id));
            }
            inner.asks.insert(id, ask);
            inner.waiting.insert(id, admit);
            let snap = inner.threads.get_mut(thread_id).map(|t| {
                t.items.push(item);
                t.updated = now;
                t.clone()
            });
            (
                id,
                snap,
                inner.on_thread_changed.clone(),
                inner.on_asked.clone(),
            )
        };
        let weak = Arc::downgrade(&self.state);
        on_withdraw(Box::new(move || {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let threads = AgentThreads { state };
            let now = threads.now_ms();
            let (tid, snap, cb) = {
                let mut inner = threads.state.inner.lock().expect("threads");
                let Some(ask) = inner.asks.remove(&ask_id) else {
                    return;
                };
                inner.waiting.remove(&ask_id);
                let tid = ask.thread;
                let snap = inner.threads.get_mut(&tid).map(|t| {
                    if let Some(item) = item_with_mut(t, "ask", &json!(ask_id))
                        && let Some(obj) = item.as_object_mut()
                    {
                        obj.insert("status".to_owned(), json!("withdrawn"));
                        obj.insert("withdrawnFor".to_owned(), json!("agent"));
                    }
                    t.updated = now;
                    t.clone()
                });
                (tid, snap, inner.on_thread_changed.clone())
            };
            if let Some(s) = snap {
                threads.save_snapshot(&s);
                if let Some(cb) = cb {
                    cb(&tid);
                }
            }
        }));
        if let Some(s) = snap {
            self.save_snapshot(&s);
            if let Some(cb) = cb_changed {
                cb(thread_id);
            }
        }
        if let Some(cb) = cb_asked {
            cb(ask_id);
        }
    }

    fn admit_call(
        &self,
        thread_id: &str,
        operation: &str,
        params: &Value,
        judged: bool,
        admit: SessionAdmit,
    ) {
        let caller = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get(thread_id) else {
                drop(inner);
                admit(Err(ApiError::new(
                    api_errors::REFUSED,
                    "The thread is gone.",
                )));
                return;
            };
            self.caller_of(&inner, t)
        };
        let batch_tool = match operation {
            "document.apply" => Some("document_script"),
            "hss.patch" => Some("hss_patch"),
            _ => None,
        };
        let ran = if let Some(batch_tool) = batch_tool {
            let shows_change = operation == "document.apply";
            let caller_id = caller.id.clone();
            let document = params
                .get("document")
                .and_then(Value::as_u64)
                .map(DocumentId)
                .or_else(|| self.state.wiring.editing_target.as_ref().and_then(|f| f()));
            let name = string_at(params, "name").to_owned();
            let weak = Arc::downgrade(&self.state);
            let id = thread_id.to_owned();
            Some(Box::new(move |result: &Result<Value, ApiError>| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                let Ok(val) = result else {
                    return;
                };
                let says_no = |key: &str| val.get(key).and_then(Value::as_bool) == Some(false);
                if says_no("changed") || says_no("applied") {
                    return;
                }
                let threads = AgentThreads { state };
                let title = document
                    .filter(|_| shows_change)
                    .and_then(|d| threads.state.wiring.document_title.as_ref().map(|f| f(d)))
                    .unwrap_or_default();
                let change_id = document
                    .zip(threads.state.wiring.review_change.as_ref())
                    .and_then(|(d, f)| f(d, &caller_id));
                let mut item = json!({
                    "kind": "change",
                    "name": name,
                    "title": title,
                    "judged": judged,
                });
                if let Some(doc) = document
                    && let Some(obj) = item.as_object_mut()
                {
                    obj.insert("document".to_owned(), json!(doc.0 as i64));
                }
                let now = threads.now_ms();
                let (snap, cb) = {
                    let mut inner = threads.state.inner.lock().expect("threads");
                    let Some(t) = inner.threads.get_mut(&id) else {
                        return;
                    };
                    let change_id = change_id
                        .map(|change| json!(change))
                        .filter(|change| t.items.iter().all(|i| i.get("changeId") != Some(change)));
                    if let Some(change) = change_id {
                        if let Some(tool) = running_batch_edit(&mut t.items, batch_tool, &name) {
                            tool["changeId"] = change.clone();
                        }
                        item["changeId"] = change;
                    }
                    if shows_change {
                        t.items.push(item);
                    }
                    if !title.is_empty() && !t.files.contains(&title) {
                        t.files.push(title);
                    }
                    if let Some(lease) = t.task.as_mut().and_then(|task| task.swarm.as_mut())
                        && let Some(document) = document
                    {
                        let inserted = val.get("inserted").and_then(Value::as_array);
                        let inserted = inserted.into_iter().flatten().filter_map(Value::as_u64);
                        lease
                            .owned
                            .extend(inserted.map(|line| (document, LineId(line))));
                    }
                    if let Some(ref mut task) = t.task
                        && let Some(ref mut scope) = task.scope
                        && !scope.lines.is_empty()
                        && let Some(inserted) = val.get("inserted").and_then(Value::as_array)
                    {
                        for line in inserted {
                            if let Some(lid) = line.as_i64() {
                                scope.lines.push(lid);
                                task.lines.push(lid);
                            }
                        }
                    }
                    t.updated = now;
                    (t.clone(), inner.on_thread_changed.clone())
                };
                threads.save_snapshot(&snap);
                if let Some(cb) = cb {
                    cb(&id);
                }
            })
                as Box<dyn FnOnce(&Result<Value, ApiError>) + Send + 'static>)
        } else {
            None
        };
        admit(Ok(SessionAdmission {
            caller,
            params: Some(params.clone()),
            ran,
        }));
    }

    fn add_usage(&self, thread_id: &str, usage_json: &Value, context: bool) {
        let usage = usage_of(usage_json);
        let cfg = self.config();
        let (model, should_cost) = {
            let mut inner = self.state.inner.lock().expect("threads");
            if let Some(turn) = inner.worker_turns.get_mut(thread_id) {
                turn.input_tokens += usage.input_tokens;
                turn.output_tokens += usage.output_tokens;
            }
            let Some(t) = inner.threads.get_mut(thread_id) else {
                return;
            };
            if context {
                t.context_tokens = usage.input_tokens + usage.output_tokens;
            }
            let snap = t.clone();
            (self.model_of_thread(&snap), true)
        };
        if !should_cost {
            return;
        }
        let cost = model
            .as_ref()
            .and_then(|m| cost_of(&usage, price_of(cfg.as_ref(), m).as_ref()));
        let Some(cost) = cost else {
            if let Some(t) = self
                .state
                .inner
                .lock()
                .expect("threads")
                .threads
                .get_mut(thread_id)
            {
                t.cost_unknown = true;
            }
            return;
        };
        let (thread_cap, thread_cost) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(t) = inner.threads.get_mut(thread_id) else {
                return;
            };
            t.cost += cost;
            (t.cap, t.cost)
        };
        let day = self.today_iso();
        if let Some(ref store) = self.state.store {
            store.lock().expect("store").spend(&day, cost);
        }
        self.charge_parent(thread_id, cost);
        let defaults = self.defaults();
        if thread_cap > 0.0 && thread_cost >= thread_cap {
            self.stop_for(thread_id, "cap");
        } else if defaults.daily_cap > 0.0 && self.spent_today() >= defaults.daily_cap {
            self.stop_for(thread_id, "dailyCap");
        }
    }

    fn cancel_prompt(host: &WeakSidecarHost, id: &str, request: u64) {
        if host.state() == SidecarState::Ready {
            host.notify("session/cancel", json!({ "sessionId": id }));
        } else {
            host.cancel(request);
        }
    }

    fn stop_for(&self, id: &str, why: &str) {
        let is_parent = {
            let inner = self.state.inner.lock().expect("threads");
            inner.threads.get(id).is_some_and(|t| t.task.is_none())
        };
        if is_parent {
            let child_why = if why == "stopped" { "parent" } else { why };
            let running_kids: Vec<String> = self
                .children(id)
                .into_iter()
                .filter(|c| {
                    c.task
                        .as_ref()
                        .is_some_and(|tk| tk.status == TaskStatus::Running)
                })
                .map(|c| c.id)
                .collect();
            for kid in running_kids {
                self.stop_for(&kid, child_why);
            }
            self.answer_waits(id);
        }
        let (host, req_id) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let req_id = {
                let Some(run) = inner.runs.get_mut(id) else {
                    return;
                };
                if run.finishing || !run.stopped_for.is_empty() {
                    return;
                }
                run.stopped_for = why.to_owned();
                run.request
            };
            (inner.host.clone(), req_id)
        };
        if let Some(ref h) = host {
            Self::cancel_prompt(h, id, req_id);
        }
        let close_reason = match why {
            "stopped" => "The user stopped the turn.",
            SIGNED_OUT => "The user signed out of the agent.",
            _ => "The cost cap stopped the turn.",
        };
        self.close_asks(id, close_reason, why);
        if let Some(host) = host {
            host.cancel_calls_of(id);
        }
    }

    fn close_asks(&self, thread_id: &str, why: &str, withdrawn_for: &str) {
        let (estimates, admits) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let est_ids: Vec<u64> = inner
                .estimates
                .iter()
                .filter(|(_, e)| {
                    e.parent == thread_id && !(e.for_workers && withdrawn_for == "turnEnded")
                })
                .map(|(&id, _)| id)
                .collect();
            let mut estimates = Vec::new();
            for eid in est_ids {
                if let Some(est) = inner.estimates.remove(&eid) {
                    if let Some(t) = inner.threads.get_mut(thread_id)
                        && let Some(item) = item_with_mut(t, "ask", &json!(eid))
                        && let Some(obj) = item.as_object_mut()
                    {
                        obj.insert("status".to_owned(), json!("withdrawn"));
                        obj.insert("withdrawnFor".to_owned(), json!(withdrawn_for));
                    }
                    estimates.extend(est.into_answers());
                }
            }
            let ask_ids: Vec<u64> = inner
                .asks
                .iter()
                .filter(|(_, a)| a.thread == thread_id)
                .map(|(&id, _)| id)
                .collect();
            let mut admits = Vec::new();
            for aid in ask_ids {
                inner.asks.remove(&aid);
                if let Some(admit) = inner.waiting.remove(&aid) {
                    admits.push(admit);
                }
                if let Some(t) = inner.threads.get_mut(thread_id)
                    && let Some(item) = item_with_mut(t, "ask", &json!(aid))
                    && let Some(obj) = item.as_object_mut()
                {
                    obj.insert("status".to_owned(), json!("withdrawn"));
                    obj.insert("withdrawnFor".to_owned(), json!(withdrawn_for));
                }
            }
            (estimates, admits)
        };
        for cb in estimates {
            cb(false);
        }
        for admit in admits {
            admit(Err(ApiError::new(api_errors::REFUSED, why)));
        }
    }

    fn needs_you_inner(inner: &Inner, child_id: &str) -> bool {
        inner.asks.values().any(|a| a.thread == child_id)
    }

    fn targets(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(cfg) = self.config() {
            for p in &cfg.providers {
                for m in &p.models {
                    let display = if m.name.is_empty() { &m.id } else { &m.name };
                    out.push((format!("{}\n{}", p.id, m.id), format!("Hikari · {display}")));
                }
            }
        }
        if let Some(ref agents_fn) = self.state.wiring.agents {
            for (id, label) in agents_fn() {
                out.push((format!("{AGENT_PROVIDER_PREFIX}{id}\n"), label));
            }
        }
        out
    }

    fn task_state_inner(inner: &Inner, child: &AgentThread) -> Value {
        let task = child.task.as_ref().expect("child task");
        let status =
            if task.status == TaskStatus::Running && Self::needs_you_inner(inner, &child.id) {
                "needs_you"
            } else {
                task_status_id(task.status)
            };
        let mut out = json!({
            "taskId": task.id,
            "childSessionId": child.id,
            "title": child.title,
            "status": status,
            "cost": if child.cost_unknown { Value::Null } else { json!(child.cost) },
        });
        if !task.summary.is_empty()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("summary".to_owned(), json!(task.summary));
        }
        out
    }

    fn child_by_task_id<'a>(
        inner: &'a Inner,
        parent_id: &str,
        task_id: &str,
    ) -> Option<&'a AgentThread> {
        inner.threads.values().find(|t| {
            t.task
                .as_ref()
                .is_some_and(|tk| tk.parent == parent_id && tk.id == task_id)
        })
    }

    fn task_capabilities(&self, params: &Value, request: Arc<SidecarRequest>) {
        let session_id = string_at(params, "sessionId");
        let (parent, running_count) = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(p) = inner.threads.get(session_id) else {
                drop(inner);
                refuse_task(&request, TaskRefusal::NotFound);
                return;
            };
            if p.task.is_some() {
                drop(inner);
                refuse_task(&request, TaskRefusal::Depth);
                return;
            }
            let running = inner
                .threads
                .values()
                .filter(|c| {
                    c.task.as_ref().is_some_and(|tk| {
                        tk.parent == p.id && tk.swarm.is_none() && tk.status == TaskStatus::Running
                    })
                })
                .count();
            (p.clone(), running)
        };
        let mut list = Vec::new();
        for (key, label) in self.targets() {
            let Some((provider, model)) = key.split_once('\n') else {
                continue;
            };
            let target = if let Some(agent) = provider.strip_prefix(AGENT_PROVIDER_PREFIX) {
                json!({ "agent": agent })
            } else {
                json!({ "providerId": provider, "model": model })
            };
            list.push(json!({ "target": target, "label": label }));
        }
        request.respond(json!({
            "targets": list,
            "running": running_count as i64,
            "limit": MAX_RUNNING_CHILDREN as i64,
            "mode": agent_mode_id(parent.mode),
        }));
    }

    fn task_request(&self, params: &Value, request: Arc<SidecarRequest>) {
        let session_id = string_at(params, "sessionId");
        let brief = string_at(params, "task");
        if brief.is_empty() {
            request.fail(
                rpc::INVALID_PARAMS,
                "agent_delegate needs the task, written for an agent that sees nothing else.",
                Value::Null,
            );
            return;
        }
        let client_req_id = string_at(params, "clientRequestId");
        let (parent, caller, existing_state, run_stopped_for) = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(p) = inner.threads.get(session_id) else {
                drop(inner);
                refuse_task(&request, TaskRefusal::NotFound);
                return;
            };
            let existing = if !client_req_id.is_empty() {
                inner
                    .threads
                    .values()
                    .find(|c| {
                        c.task.as_ref().is_some_and(|tk| {
                            tk.parent == p.id && tk.client_request_id == client_req_id
                        })
                    })
                    .map(|c| Self::task_state_inner(&inner, c))
            } else {
                None
            };
            let stopped_for = inner
                .runs
                .get(&p.id)
                .filter(|r| !r.finishing)
                .map(|r| r.stopped_for.clone());
            (p.clone(), self.caller_of(&inner, p), existing, stopped_for)
        };
        if let Some(state) = existing_state {
            request.respond(state);
            return;
        }
        if parent.task.is_none() {
            match run_stopped_for.as_deref() {
                None => {
                    refuse_task(&request, TaskRefusal::Stopped);
                    return;
                }
                Some(why) if !why.is_empty() => {
                    refuse_task(
                        &request,
                        match why {
                            "cap" => TaskRefusal::CostCap,
                            "dailyCap" => TaskRefusal::DailyCap,
                            _ => TaskRefusal::Stopped,
                        },
                    );
                    return;
                }
                _ => {}
            }
        }

        let asked_mode = string_at(params, "mode");
        let mode = if asked_mode.is_empty() {
            None
        } else {
            let Some(m) = agent_mode_from_id(asked_mode) else {
                request.fail(
                    rpc::INVALID_PARAMS,
                    "mode is manual, auto or full.",
                    Value::Null,
                );
                return;
            };
            Some(m)
        };

        let all_targets = self.targets();
        let (model, label) = if let Some(target) = params.get("target").filter(|v| {
            v.is_object() && (v.get("agent").is_some() || v.get("providerId").is_some())
        }) {
            let agent = string_at(target, "agent");
            let key = if agent.is_empty() {
                format!(
                    "{}\n{}",
                    string_at(target, "providerId"),
                    string_at(target, "model")
                )
            } else {
                format!("{AGENT_PROVIDER_PREFIX}{agent}\n")
            };
            let found = all_targets.iter().find(|(k, _)| k == &key);
            let Some((k, l)) = found else {
                refuse_task(&request, TaskRefusal::NoTarget);
                return;
            };
            let (prov, mod_id) = k.split_once('\n').unwrap_or((k, ""));
            (ModelRef::new(prov, mod_id), l.clone())
        } else {
            let Some(m) = self.model_of_thread(&parent) else {
                refuse_task(&request, TaskRefusal::NoTarget);
                return;
            };
            let key = format!("{}\n{}", m.provider_id, m.model_id);
            let label = all_targets
                .iter()
                .find(|(k, _)| k == &key)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| {
                    if m.model_id.is_empty() {
                        m.provider_id.clone()
                    } else {
                        m.model_id.clone()
                    }
                });
            (m, label)
        };

        let Some(scope_obj) = params.get("scope").filter(|v| v.is_object()) else {
            refuse_task(&request, TaskRefusal::InvalidScope);
            return;
        };
        let Some(doc_raw) = scope_obj
            .get("document")
            .and_then(Value::as_i64)
            .filter(|&d| d >= 1)
        else {
            refuse_task(&request, TaskRefusal::InvalidScope);
            return;
        };
        let scope = TaskScope {
            document: DocumentId(doc_raw as u64),
            lines: ints_at(scope_obj, "lines"),
        };
        let editing = self.state.wiring.editing_target.as_ref().and_then(|f| f());
        if editing != Some(scope.document) && !caller.attached.contains(&scope.document.0) {
            refuse_task(&request, TaskRefusal::InvalidScope);
            return;
        }
        if scope.lines.iter().any(|&id| id < 1) {
            refuse_task(&request, TaskRefusal::InvalidScope);
            return;
        }

        let defaults = self.defaults();
        let turn = current_turn(&parent);
        let turn_key = format!("{}:{turn}", parent.id);
        let (running_count, running_scopes, leases, in_turn, declined, already_estimated) = {
            let inner = self.state.inner.lock().expect("threads");
            let mut running = 0usize;
            let mut scopes = Vec::new();
            let mut leases = Vec::new();
            let mut in_turn = Vec::new();
            for c in inner.threads.values() {
                if let Some(ref tk) = c.task
                    && tk.parent == parent.id
                {
                    if tk.status == TaskStatus::Running {
                        running += usize::from(tk.swarm.is_none());
                        scopes.extend(tk.scope.clone());
                        leases.extend(tk.swarm.as_ref().map(|lease| lease.scope.clone()));
                    }
                    if tk.parent_turn == turn {
                        in_turn.push(c.clone());
                    }
                }
            }
            (
                running,
                scopes,
                leases,
                in_turn,
                inner.declined_turns.contains(&turn_key),
                inner.estimated_turn.get(&parent.id) == Some(&turn),
            )
        };
        let ask = TaskAsk {
            from_child: parent.task.is_some(),
            running: running_count,
            parent_mode: parent.mode,
            mode,
            over_cap: parent.cap > 0.0 && parent.cost >= parent.cap,
            over_daily_cap: defaults.daily_cap > 0.0 && self.spent_today() >= defaults.daily_cap,
            scope: scope.clone(),
            running_scopes,
        };
        let checked_mode = match check_task(&ask) {
            Ok(m) => m,
            Err(r) => {
                refuse_task(&request, r);
                return;
            }
        };
        let wanted = swarm_turns::lease_of(&scope);
        if leases
            .iter()
            .any(|lease| swarm_scopes_overlap(lease, &wanted))
        {
            refuse_task(&request, TaskRefusal::ScopeOverlap);
            return;
        }
        if declined {
            refuse_task(&request, TaskRefusal::Declined);
            return;
        }

        if in_turn.len() + 1 < ESTIMATE_FROM || already_estimated {
            self.start_child(
                &parent.id,
                params,
                checked_mode,
                model,
                label,
                scope,
                request,
            );
            return;
        }

        let next = AgentTask {
            brief: brief.to_owned(),
            scope: Some(scope.clone()),
            ..AgentTask::default()
        };
        let (tokens, cost) = self.estimate(&next, &model);
        let weak = Arc::downgrade(&self.state);
        let parent_id = parent.id.clone();
        let params_owned = params.clone();
        let req_go = Arc::clone(&request);
        let answered = Box::new(move |run: bool| {
            let Some(state) = weak.upgrade() else {
                refuse_task(&req_go, TaskRefusal::NotFound);
                return;
            };
            let threads = AgentThreads { state };
            {
                let mut inner = threads.state.inner.lock().expect("threads");
                if run {
                    inner.estimated_turn.insert(parent_id.clone(), turn);
                } else {
                    inner.declined_turns.insert(turn_key);
                }
            }
            if !run {
                refuse_task(&req_go, TaskRefusal::Declined);
                return;
            }
            threads.start_child(
                &parent_id,
                &params_owned,
                checked_mode,
                model,
                label,
                scope,
                req_go,
            );
        });

        let mut tasks = self.estimated(&in_turn);
        tasks.push(EstimatedTask {
            worker: None,
            tokens,
            cost,
            held: Some(Held {
                request: Arc::clone(&request),
                answered,
            }),
        });
        let ask_id = self.open_estimate(Estimate {
            parent: parent.id.clone(),
            for_workers: false,
            tasks,
        });
        self.withdraw_with(ask_id, &request);
    }

    fn withdraw_with(&self, ask_id: u64, request: &SidecarRequest) {
        let weak_cancel = Arc::downgrade(&self.state);
        request.on_cancel(move || {
            let Some(state) = weak_cancel.upgrade() else {
                return;
            };
            let threads = AgentThreads { state };
            let now = threads.now_ms();
            let (pid, snap, cb) = {
                let mut inner = threads.state.inner.lock().expect("threads");
                let Some(est) = inner.estimates.remove(&ask_id) else {
                    return;
                };
                let pid = est.parent;
                let snap = inner.threads.get_mut(&pid).map(|p| {
                    if let Some(open) = item_with_mut(p, "ask", &json!(ask_id))
                        && let Some(obj) = open.as_object_mut()
                    {
                        obj.insert("status".to_owned(), json!("withdrawn"));
                    }
                    p.updated = now;
                    p.clone()
                });
                (pid, snap, inner.on_thread_changed.clone())
            };
            if let Some(s) = snap {
                threads.save_snapshot(&s);
                if let Some(cb) = cb {
                    cb(&pid);
                }
            }
        });
    }

    fn scope_chars(&self, task: &AgentTask) -> usize {
        let scope = match (&task.scope, &task.swarm) {
            (Some(scope), _) => Some(scope.clone()),
            (None, Some(lease)) => swarm_turns::read_scope(&lease.scope),
            (None, None) => None,
        };
        scope
            .zip(self.state.wiring.scope_chars.as_ref())
            .map_or(0, |(scope, chars)| chars(&scope))
    }

    fn estimate(&self, task: &AgentTask, model: &ModelRef) -> (usize, Option<f64>) {
        let read = ((task.brief.len() + self.scope_chars(task)) / 4 + 1) as i64;
        let usage = crate::providers::Usage {
            input_tokens: read * 3,
            output_tokens: read * 3 / 2,
            ..Default::default()
        };
        let price = price_of(self.config().as_ref(), model);
        ((read * 9 / 2) as usize, cost_of(&usage, price.as_ref()))
    }

    fn estimated(&self, started: &[AgentThread]) -> Vec<EstimatedTask> {
        let with_model = started
            .iter()
            .filter_map(|child| Some((child.task.as_ref()?, self.model_of_thread(child)?)));
        with_model
            .map(|(task, model)| {
                let (tokens, cost) = self.estimate(task, &model);
                EstimatedTask {
                    worker: None,
                    tokens,
                    cost,
                    held: None,
                }
            })
            .collect()
    }

    fn open_estimate(&self, estimate: Estimate) -> u64 {
        let now = self.now_ms();
        let parent_id = estimate.parent.clone();
        let mut item = json!({ "kind": "estimate", "status": "open" });
        estimate.write_to(&mut item);
        let (ask_id, snap, cb_changed, cb_asked) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let ask_id = inner.next_ask;
            inner.next_ask += 1;
            inner.estimates.insert(ask_id, estimate);
            item["ask"] = json!(ask_id);
            let snap = inner.threads.get_mut(&parent_id).map(|p| {
                p.items.push(item);
                p.updated = now;
                p.clone()
            });
            (
                ask_id,
                snap,
                inner.on_thread_changed.clone(),
                inner.on_asked.clone(),
            )
        };
        if let Some(s) = snap {
            self.save_snapshot(&s);
            if let Some(cb) = cb_changed {
                cb(&parent_id);
            }
        }
        if let Some(cb) = cb_asked {
            cb(ask_id);
        }
        ask_id
    }

    #[allow(clippy::too_many_arguments)]
    fn start_child(
        &self,
        parent_id: &str,
        params: &Value,
        mode: AgentMode,
        model: ModelRef,
        target: String,
        scope: TaskScope,
        request: Arc<SidecarRequest>,
    ) {
        let now = self.now_ms();
        let brief = string_at(params, "task").to_owned();
        let title_in = string_at(params, "title");
        let doc_title = self
            .state
            .wiring
            .document_title
            .as_ref()
            .map(|f| f(scope.document))
            .unwrap_or_default();
        let (child_id, parent_snap, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(parent) = inner.threads.get(parent_id).cloned() else {
                drop(inner);
                refuse_task(&request, TaskRefusal::NotFound);
                return;
            };
            let number = inner
                .threads
                .values()
                .filter(|c| c.task.as_ref().is_some_and(|tk| tk.parent == parent_id))
                .count()
                + 1;
            let child_id = Self::alloc_id(&mut inner);
            let task_id = format!("t{number}");
            let fallback_title = first_line(&brief);
            let title = clipped(
                if title_in.is_empty() {
                    &fallback_title
                } else {
                    title_in
                },
                200,
            );
            let task = AgentTask {
                parent: parent_id.to_owned(),
                id: task_id.clone(),
                brief: brief.clone(),
                role: string_at(params, "role").to_owned(),
                client_request_id: string_at(params, "clientRequestId").to_owned(),
                parent_turn: current_turn(&parent),
                document_title: doc_title,
                lines: scope.lines.clone(),
                status: TaskStatus::Running,
                stopped_for: String::new(),
                summary: String::new(),
                target,
                scope: Some(scope.clone()),
                swarm: None,
            };
            let child = AgentThread {
                id: child_id.clone(),
                title,
                renamed: true,
                created: now,
                updated: now,
                mode,
                model: Some(model),
                project: parent.project,
                task: Some(task),
                ..AgentThread::default()
            };
            inner
                .attached
                .insert(child_id.clone(), vec![scope.document]);
            inner.threads.insert(child_id.clone(), child);
            let parent_mut = inner.threads.get_mut(parent_id).expect("parent");
            parent_mut
                .items
                .push(json!({ "kind": "task", "task": task_id, "child": child_id }));
            parent_mut.updated = now;
            (
                child_id,
                parent_mut.clone(),
                inner.on_thread_changed.clone(),
            )
        };
        self.save_snapshot(&parent_snap);
        if let Some(cb) = cb {
            cb(parent_id);
        }

        self.start_turn(&child_id, brief, Vec::new());

        self.end_child_that_never_ran(&child_id);
        let state_json = {
            let inner = self.state.inner.lock().expect("threads");
            inner
                .threads
                .get(&child_id)
                .map(|c| Self::task_state_inner(&inner, c))
        };
        if let Some(val) = state_json {
            request.respond(val);
        } else {
            refuse_task(&request, TaskRefusal::NotFound);
        }
    }

    fn end_child_that_never_ran(&self, child_id: &str) {
        let failed_immediately = {
            let inner = self.state.inner.lock().expect("threads");
            if !inner.runs.contains_key(child_id)
                && let Some(c) = inner.threads.get(child_id)
                && c.task
                    .as_ref()
                    .is_some_and(|tk| tk.status == TaskStatus::Running)
            {
                let n = c
                    .items
                    .last()
                    .map(|i| string_at(i, "notice").to_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "failed".to_owned());
                Some(n)
            } else {
                None
            }
        };
        if let Some(n) = failed_immediately {
            self.child_ended(child_id, &n, "");
        }
    }

    fn task_status(&self, params: &Value, request: Arc<SidecarRequest>) {
        let parent_id = string_at(params, "sessionId");
        let task_id = string_at(params, "taskId");
        let state = {
            let inner = self.state.inner.lock().expect("threads");
            Self::child_by_task_id(&inner, parent_id, task_id)
                .map(|c| Self::task_state_inner(&inner, c))
        };
        match state {
            Some(s) => request.respond(s),
            None => refuse_task(&request, TaskRefusal::NotFound),
        }
    }

    fn task_wait(&self, params: &Value, request: Arc<SidecarRequest>) {
        let parent_id = string_at(params, "sessionId").to_owned();
        let task_id = string_at(params, "taskId").to_owned();
        let timeout_ms = params
            .get("timeoutMs")
            .and_then(|v| v.as_f64())
            .map(|ms| ms.clamp(1.0, MAX_WAIT_MS as f64) as u64)
            .unwrap_or(DEFAULT_WAIT_MS);
        let (wait_id, done_pair) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(child) = Self::child_by_task_id(&inner, &parent_id, &task_id) else {
                drop(inner);
                refuse_task(&request, TaskRefusal::NotFound);
                return;
            };
            if child
                .task
                .as_ref()
                .is_some_and(|tk| tk.status != TaskStatus::Running)
            {
                let val = Self::task_state_inner(&inner, child);
                drop(inner);
                request.respond(val);
                return;
            }
            let wait_id = inner.next_wait;
            inner.next_wait += 1;
            let done = Arc::new((Mutex::new(false), Condvar::new()));
            inner.task_waits.push(TaskWait {
                id: wait_id,
                parent: parent_id.clone(),
                task: task_id.clone(),
                request: Arc::clone(&request),
                done: Arc::clone(&done),
            });
            (wait_id, done)
        };

        let weak_cancel = Arc::downgrade(&self.state);
        request.on_cancel(move || {
            let Some(state) = weak_cancel.upgrade() else {
                return;
            };
            let removed = {
                let mut inner = state.inner.lock().expect("threads");
                inner
                    .task_waits
                    .iter()
                    .position(|w| w.id == wait_id)
                    .map(|idx| inner.task_waits.remove(idx))
            };
            if let Some(w) = removed {
                let (lock, cv) = &*w.done;
                *lock.lock().expect("wait") = true;
                cv.notify_all();
                w.request.fail(
                    rpc::REQUEST_CANCELLED,
                    "The wait was cancelled; the task goes on.",
                    Value::Null,
                );
            }
        });

        let weak_timer = Arc::downgrade(&self.state);
        thread::spawn(move || {
            let (lock, cv) = &*done_pair;
            let guard = lock.lock().expect("wait");
            let (guard, _) = cv
                .wait_timeout_while(guard, Duration::from_millis(timeout_ms), |done| !*done)
                .expect("wait");
            if *guard {
                return;
            }
            drop(guard);
            let Some(state) = weak_timer.upgrade() else {
                return;
            };
            let (removed, state_val) = {
                let mut inner = state.inner.lock().expect("threads");
                let Some(pos) = inner.task_waits.iter().position(|w| w.id == wait_id) else {
                    return;
                };
                let w = inner.task_waits.remove(pos);
                let val = Self::child_by_task_id(&inner, &w.parent, &w.task).map(|c| {
                    let mut st = Self::task_state_inner(&inner, c);
                    if let Some(obj) = st.as_object_mut() {
                        obj.insert("waitTimedOut".to_owned(), json!(true));
                    }
                    st
                });
                (w, val)
            };
            match state_val {
                Some(v) => removed.request.respond(v),
                None => refuse_task(&removed.request, TaskRefusal::NotFound),
            }
        });
    }

    fn answer_waits(&self, parent_id: &str) {
        let responses: Vec<(Arc<SidecarRequest>, Value)> = {
            let mut inner = self.state.inner.lock().expect("threads");
            let mut open = Vec::new();
            let mut keep = Vec::new();
            for w in inner.task_waits.drain(..) {
                if w.parent == parent_id {
                    open.push(w);
                } else {
                    keep.push(w);
                }
            }
            inner.task_waits = keep;
            let mut out = Vec::new();
            for w in open {
                let (lock, cv) = &*w.done;
                *lock.lock().expect("wait") = true;
                cv.notify_all();
                if let Some(c) = Self::child_by_task_id(&inner, parent_id, &w.task) {
                    let mut st = Self::task_state_inner(&inner, c);
                    if c.task
                        .as_ref()
                        .is_some_and(|tk| tk.status == TaskStatus::Running)
                        && let Some(obj) = st.as_object_mut()
                    {
                        obj.insert(
                            "status".to_owned(),
                            json!(task_status_id(TaskStatus::Stopped)),
                        );
                    }
                    out.push((w.request, st));
                }
            }
            out
        };
        for (req, val) in responses {
            req.respond(val);
        }
    }

    fn task_cancel(&self, params: &Value, request: Arc<SidecarRequest>) {
        let parent_id = string_at(params, "sessionId");
        let task_id = string_at(params, "taskId");
        let (child_id, done_state) = {
            let inner = self.state.inner.lock().expect("threads");
            let Some(child) = Self::child_by_task_id(&inner, parent_id, task_id) else {
                drop(inner);
                refuse_task(&request, TaskRefusal::NotFound);
                return;
            };
            if child
                .task
                .as_ref()
                .is_some_and(|tk| tk.status != TaskStatus::Running)
            {
                (
                    child.id.clone(),
                    Some(Self::task_state_inner(&inner, child)),
                )
            } else {
                (child.id.clone(), None)
            }
        };
        if let Some(st) = done_state {
            request.respond(st);
            return;
        }
        let mut wait_params = params.clone();
        if let Some(obj) = wait_params.as_object_mut() {
            obj.insert("timeoutMs".to_owned(), json!(CANCEL_WAIT_MS));
        }
        self.task_wait(&wait_params, request);
        self.stop_for(&child_id, "stopped");
    }

    fn child_ended(&self, child_id: &str, notice: &str, detail: &str) {
        let now = self.now_ms();
        let (child_snap, parent_id, parent_snap, waited_replies, worker_turn, should_deliver, cb) = {
            let mut inner = self.state.inner.lock().expect("threads");
            let Some(child) = inner.threads.get_mut(child_id) else {
                return;
            };
            let Some(ref mut task) = child.task else {
                return;
            };
            if task.status != TaskStatus::Running {
                return;
            }
            if notice.is_empty() || matches!(notice, "maxTokens" | "refusal" | "maxRequests") {
                task.status = TaskStatus::Done;
            } else if notice == "lost" {
                task.status = TaskStatus::Interrupted;
            } else if matches!(notice, "stopped" | "parent" | "cap" | "dailyCap") {
                task.status = TaskStatus::Stopped;
                task.stopped_for = notice.to_owned();
            } else {
                task.status = TaskStatus::Failed;
            }
            let mut answer_parts = Vec::new();
            for item in child.items.iter().rev() {
                if string_at(item, "kind") == "user" {
                    break;
                }
                if string_at(item, "kind") == "text" {
                    answer_parts.push(string_at(item, "text").to_owned());
                }
            }
            answer_parts.reverse();
            let answer = answer_parts.join("\n\n");
            let lead = match task.status {
                TaskStatus::Failed => {
                    if detail.is_empty() {
                        "It failed.\n\n".to_owned()
                    } else {
                        format!("It failed: {detail}\n\n")
                    }
                }
                TaskStatus::Interrupted => {
                    "It was interrupted when the AI helper stopped; it won't run again by itself. Its edits so far stay in the review.\n\n".to_owned()
                }
                TaskStatus::Stopped => {
                    if task.stopped_for == "cap" || task.stopped_for == "dailyCap" {
                        "It stopped at the cost cap. Its edits so far stay in the review.\n\n".to_owned()
                    } else {
                        "It was stopped. Its edits so far stay in the review.\n\n".to_owned()
                    }
                }
                _ => String::new(),
            };
            task.summary = clipped(&format!("{lead}{answer}"), TASK_RESULT_CHARS);
            let status = task.status;
            let parent_id = task.parent.clone();
            let task_id = task.id.clone();
            let summary = task.summary.clone();
            let title = child.title.clone();
            child.updated = now;
            let child_snap = child.clone();

            let mut waited_replies = Vec::new();
            let mut keep = Vec::new();
            let child_state = Self::task_state_inner(&inner, &child_snap);
            for w in inner.task_waits.drain(..) {
                if w.parent == parent_id && w.task == task_id {
                    let (lock, cv) = &*w.done;
                    *lock.lock().expect("wait") = true;
                    cv.notify_all();
                    waited_replies.push((w.request, child_state.clone()));
                } else {
                    keep.push(w);
                }
            }
            inner.task_waits = keep;

            let worker_turn = inner.worker_turns.remove(child_id);
            let is_worker = child_snap.task.as_ref().is_some_and(|t| t.swarm.is_some());
            let mut should_deliver = is_worker
                && (matches!(status, TaskStatus::Done | TaskStatus::Failed)
                    || child_snap
                        .task
                        .as_ref()
                        .is_some_and(|t| t.stopped_for == "stopped"));
            if !is_worker && waited_replies.is_empty() && inner.threads.contains_key(&parent_id) {
                inner
                    .results
                    .entry(parent_id.clone())
                    .or_default()
                    .push(format!(
                        "Task {task_id} ({title}) {}:\n{summary}",
                        task_status_id(status)
                    ));
                should_deliver = status == TaskStatus::Done || status == TaskStatus::Failed;
            }
            let parent_snap = inner.threads.get_mut(&parent_id).map(|p| {
                p.updated = now;
                p.clone()
            });
            (
                child_snap,
                parent_id,
                parent_snap,
                waited_replies,
                worker_turn.map(|turn| (turn, answer)),
                should_deliver,
                inner.on_thread_changed.clone(),
            )
        };
        self.save_snapshot(&child_snap);
        if let Some(ref ps) = parent_snap {
            self.save_snapshot(ps);
        }
        if let Some(ref cb) = cb {
            cb(child_id);
            if parent_snap.is_some() {
                cb(&parent_id);
            }
        }
        for (req, val) in waited_replies {
            req.respond(val);
        }
        if let Some((turn, report)) = worker_turn {
            turn.answer(&child_snap, &report, detail);
        }
        if should_deliver {
            self.deliver_results(&parent_id);
        }
    }

    fn deliver_results(&self, parent_id: &str) {
        let should_start = {
            let inner = self.state.inner.lock().expect("threads");
            if inner.runs.contains_key(parent_id) {
                return;
            }
            let has_results = inner.results.get(parent_id).is_some_and(|v| !v.is_empty());
            if !has_results {
                return;
            }
            let child_waiting = inner.threads.values().any(|c| {
                c.task
                    .as_ref()
                    .is_some_and(|tk| tk.parent == parent_id && tk.status == TaskStatus::Running)
                    && Self::needs_you_inner(&inner, &c.id)
            });
            !child_waiting
        };
        if should_start {
            self.start_turn(parent_id, String::new(), Vec::new());
        }
    }

    fn charge_parent(&self, child_id: &str, cost: f64) {
        let over_cap_parent = {
            let mut inner = self.state.inner.lock().expect("threads");
            let parent_id = inner
                .threads
                .get(child_id)
                .and_then(|c| c.task.as_ref().map(|tk| tk.parent.clone()));
            let Some(pid) = parent_id else {
                return;
            };
            let Some(parent) = inner.threads.get_mut(&pid) else {
                return;
            };
            parent.cost += cost;
            if parent.cap > 0.0 && parent.cost >= parent.cap {
                Some(pid)
            } else {
                None
            }
        };
        if let Some(pid) = over_cap_parent {
            self.stop_for(&pid, "cap");
            if !self.running(&pid) {
                self.push_and_touch(&pid, json!({ "kind": "notice", "notice": "cap" }));
            }
        }
    }
}

impl Drop for AgentThreadsState {
    fn drop(&mut self) {
        let host = self.inner.lock().expect("threads").host.take();
        if let Some(h) = host {
            h.set_session_gate(None);
            h.on_session_update(None);
            h.on_swarm_event(None);
            h.on_ui_focus(None);
            h.on_lost(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicI64;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("hikari-ai-v2-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn deterministic_wiring(clock: Arc<AtomicI64>) -> AgentWiring {
        AgentWiring {
            now_ms: Some(Arc::new(move || clock.fetch_add(100, Ordering::SeqCst))),
            ..AgentWiring::default()
        }
    }

    #[test]
    fn a_long_batch_edit_output_stays_readable_json() {
        let line = "魔王の城。".repeat(40);
        let output = json!({
            "applied": true,
            "summary": { "updated": 20 },
            "sample": vec![json!({ "op": "set_line", "after": { "text": line } }); 20],
            "logs": [line],
        })
        .to_string();
        let kept = clipped_batch_output(&output);
        assert!(output.len() > OUTPUT_CHARS && kept.len() <= OUTPUT_CHARS);
        let kept: Value = serde_json::from_str(&kept).expect("whole JSON");
        assert_eq!(kept["summary"]["updated"], 20);
        assert_eq!(kept["applied"], true);
        assert!(!kept["sample"].as_array().expect("sample").is_empty());
    }

    #[test]
    fn a_change_id_goes_on_the_one_batch_edit_that_made_it() {
        let running = |id: &str, summary: &str| {
            json!({
                "kind": "tool", "id": id, "tool": "document_script",
                "status": "running", "input": { "summary": summary }
            })
        };
        let mut items = vec![running("a", "Shift"), running("b", "Trim")];
        let found = running_batch_edit(&mut items, "document_script", "Trim").expect("one match");
        assert_eq!(found["id"], "b");
        items.push(running("c", "Trim"));
        assert!(running_batch_edit(&mut items, "document_script", "Trim").is_none());
        assert!(running_batch_edit(&mut items, "hss_patch", "Shift").is_none());
    }

    #[test]
    fn fork_from_turn_copies_prefix_without_mutating_parent_and_persists() {
        let dir = TempDir::new("fork");
        let clock = Arc::new(AtomicI64::new(10_000));
        let repo = ThreadRepository::open(&dir.0);

        let parent = AgentThread {
            id: "parent01".to_owned(),
            title: "Ep 04 Honya".to_owned(),
            renamed: true,
            created: 1_000,
            updated: 2_000,
            mode: AgentMode::Auto,
            model: Some(ModelRef::new("anthropic", "claude-sonnet")),
            history: vec![
                json!({"author": "user", "parts": [{"type": "text", "text": "Turn 0"}]}),
                json!({"author": "assistant", "parts": [{"type": "text", "text": "Reply 0"}]}),
                json!({"author": "user", "parts": [{"type": "text", "text": "Turn 1"}]}),
                json!({"author": "assistant", "parts": [{"type": "text", "text": "Reply 1"}]}),
                json!({"author": "user", "parts": [{"type": "text", "text": "Turn 2"}]}),
                json!({"author": "assistant", "parts": [{"type": "text", "text": "Reply 2"}]}),
            ],
            items: vec![
                json!({"kind": "user", "text": "Turn 0", "turn": 1, "history": 0}),
                json!({"kind": "text", "text": "Reply 0"}),
                json!({"kind": "user", "text": "Turn 1", "turn": 2, "history": 2}),
                json!({"kind": "tool", "name": "read_lines", "output": "ok"}),
                json!({"kind": "text", "text": "Reply 1"}),
                json!({"kind": "user", "text": "Turn 2", "turn": 3, "history": 4}),
                json!({"kind": "text", "text": "Reply 2"}),
            ],
            files: vec!["ep04.ass".to_owned()],
            cost: 0.45,
            cap: 3.0,
            project: "/shows/frieren".to_owned(),
            kind: ThreadKind::Honya,
            workflow_mode: WorkflowMode::Honya,
            group_id: Some("ep-04".to_owned()),
            queued_messages: vec![QueuedMessage {
                id: 1,
                text: "Parent queued item".to_owned(),
                attachments: Vec::new(),
                mode: QueuedMessageMode::Queue,
                created_at: 2_050,
            }],
            ..AgentThread::default()
        };
        assert!(repo.save(&parent));

        let threads = AgentThreads::new(deterministic_wiring(Arc::clone(&clock)), Some(repo));
        let parent_before = threads.thread("parent01").expect("parent loaded");
        assert_eq!(threads.fork_from_turn("parent01", 3), None);
        assert_eq!(threads.fork_from_turn("missing", 0), None);

        let child_id = threads
            .fork_from_turn("parent01", 1)
            .expect("fork at turn 1");
        assert_ne!(child_id, "parent01");

        let child = threads.thread(&child_id).expect("child exists");
        assert_eq!(child.parent_id.as_deref(), Some("parent01"));
        assert_eq!(child.forked_from_turn, Some(1));
        assert_eq!(child.title, "Ep 04 Honya (branch)");
        assert_eq!(child.kind, ThreadKind::Honya);
        assert_eq!(child.workflow_mode, WorkflowMode::Honya);
        assert_eq!(child.group_id.as_deref(), Some("ep-04"));
        assert_eq!(child.items.len(), 5);
        assert_eq!(child.history.len(), 4);
        assert_eq!(child.preview, "Reply 1");
        assert!(child.queued_messages.is_empty());
        assert!((child.cost - 0.0).abs() < 1e-12);

        let parent_after = threads.thread("parent01").expect("parent intact");
        assert_eq!(parent_after, parent_before);

        threads.rename(&child_id, "Literal Register Branch");
        threads.set_archived(&child_id, true);
        assert_eq!(
            threads.thread("parent01").expect("still intact"),
            parent_before
        );
        drop(threads);

        let reopened = AgentThreads::new(
            deterministic_wiring(clock),
            Some(ThreadRepository::open(&dir.0)),
        );
        let persisted_child = reopened.thread(&child_id).expect("child persisted");
        assert_eq!(persisted_child.title, "Literal Register Branch");
        assert!(persisted_child.archived);
        assert_eq!(persisted_child.parent_id.as_deref(), Some("parent01"));
        assert_eq!(persisted_child.forked_from_turn, Some(1));
        assert_eq!(persisted_child.items.len(), 5);
        assert_eq!(persisted_child.history.len(), 4);

        let persisted_parent = reopened.thread("parent01").expect("parent persisted");
        assert_eq!(persisted_parent.items.len(), 7);
        assert_eq!(persisted_parent.history.len(), 6);
        assert_eq!(persisted_parent.queued_messages.len(), 1);
    }

    #[test]
    fn multi_item_queued_messages_support_push_reorder_remove_pop_and_persist() {
        let dir = TempDir::new("queue");
        let clock = Arc::new(AtomicI64::new(50_000));
        let threads = AgentThreads::new(
            deterministic_wiring(Arc::clone(&clock)),
            Some(ThreadRepository::open(&dir.0)),
        );

        let id = threads.create();
        let m1 = threads
            .push_queued(
                &id,
                "Check L10-L40 CPS",
                vec![QueuedAttachment {
                    kind: "lines".to_owned(),
                    label: "L10-L40".to_owned(),
                    metadata: json!({"start": 10, "end": 40}),
                }],
                QueuedMessageMode::Queue,
            )
            .expect("push m1");
        let m2 = threads
            .push_queued(
                &id,
                "Soften neon sign blur",
                vec![QueuedAttachment {
                    kind: "frame".to_owned(),
                    label: "04:12.40".to_owned(),
                    metadata: json!({"ms": 252_400}),
                }],
                QueuedMessageMode::Steer,
            )
            .expect("push m2");
        let m3 = threads
            .push_queued(
                &id,
                "Run final QC pass",
                Vec::new(),
                QueuedMessageMode::Queue,
            )
            .expect("push m3");

        assert!(m1.id < m2.id && m2.id < m3.id);
        assert_eq!(threads.queued(&id), "Check L10-L40 CPS");
        assert_eq!(threads.queued_messages(&id).len(), 3);

        assert!(threads.reorder_queued(&id, m3.id, 0));
        assert_eq!(
            threads
                .queued_messages(&id)
                .iter()
                .map(|m| m.id)
                .collect::<Vec<_>>(),
            vec![m3.id, m1.id, m2.id]
        );
        assert_eq!(threads.queued(&id), "Run final QC pass");

        assert!(threads.set_queued_mode(&id, m1.id, QueuedMessageMode::Steer));
        let removed = threads.remove_queued(&id, m2.id).expect("remove m2");
        assert_eq!(removed.text, "Soften neon sign blur");

        let popped = threads.pop_queued(&id).expect("pop front");
        assert_eq!(popped.id, m3.id);
        assert_eq!(threads.queued_messages(&id).len(), 1);
        drop(threads);

        let reopened = AgentThreads::new(
            deterministic_wiring(clock),
            Some(ThreadRepository::open(&dir.0)),
        );
        let persisted = reopened.queued_messages(&id);
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].id, m1.id);
        assert_eq!(persisted[0].text, "Check L10-L40 CPS");
        assert_eq!(persisted[0].mode, QueuedMessageMode::Steer);
        assert_eq!(persisted[0].attachments.len(), 1);
        assert_eq!(persisted[0].attachments[0].label, "L10-L40");

        let m4 = reopened
            .push_queued(
                &id,
                "Post-restart item",
                Vec::new(),
                QueuedMessageMode::Queue,
            )
            .expect("push m4");
        assert!(m4.id > m1.id);
        reopened.clear_queued(&id);
        assert!(reopened.queued_messages(&id).is_empty());
    }

    #[test]
    fn agent_threads_groups_tucking_metadata_and_fts_survive_restart() {
        let dir = TempDir::new("groups-fts");
        let clock = Arc::new(AtomicI64::new(80_000));
        let repo = ThreadRepository::open(&dir.0);

        for (id, title, body, kind) in [
            (
                "ep4a",
                "OP Sign",
                "看板の遠近を合わせた",
                ThreadKind::Typeset,
            ),
            (
                "ep4b",
                "Dialogue TLC",
                "魔王城の結界を統一",
                ThreadKind::Honya,
            ),
        ] {
            let t = AgentThread {
                id: id.to_owned(),
                title: title.to_owned(),
                files: vec!["ep04.ass".to_owned()],
                project: "/shows/frieren".to_owned(),
                kind,
                items: vec![json!({"kind": "user", "text": body})],
                ..AgentThread::default()
            };
            assert!(repo.save(&t));
        }

        let threads = AgentThreads::new(deterministic_wiring(Arc::clone(&clock)), Some(repo));
        let plan = threads.auto_group_episodes();
        assert_eq!(plan.created_groups.len(), 1);
        let gid = plan.created_groups[0].id.clone();

        assert!(!threads.is_group_tucked(&gid));
        assert!(threads.set_archived("ep4a", true));
        assert!(!threads.is_group_tucked(&gid));
        assert!(threads.set_archived("ep4b", true));
        assert!(threads.is_group_tucked(&gid));
        assert!(threads.set_archived("ep4a", false));
        assert!(!threads.is_group_tucked(&gid));

        assert!(threads.set_pinned("ep4a", true));
        assert!(threads.set_unread("ep4b", true));
        assert!(threads.set_workflow_mode("ep4a", WorkflowMode::Plan));
        assert_eq!(threads.toggle_group_collapsed(&gid), Some(true));
        assert!(threads.rename_group(&gid, "Episode 04"));

        let hits = threads.search(
            "結界",
            &ThreadFilter {
                group_id: Some(gid.clone()),
                kind: Some(ThreadKind::Honya),
                ..ThreadFilter::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].row.id, "ep4b");
        drop(threads);

        let reopened = AgentThreads::new(
            deterministic_wiring(clock),
            Some(ThreadRepository::open(&dir.0)),
        );
        let groups = reopened.groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Episode 04");
        assert!(groups[0].collapsed);
        let ep4a = reopened.thread("ep4a").expect("ep4a");
        assert!(ep4a.pinned);
        assert_eq!(ep4a.workflow_mode, WorkflowMode::Plan);
        assert!(reopened.delete_group(&gid));
        assert!(reopened.groups().is_empty());
        assert_eq!(reopened.thread("ep4a").unwrap().group_id, None);
        assert!(!reopened.assign_group("ep4a", Some("../bad")));
        assert_eq!(reopened.thread("ep4a").unwrap().group_id, None);

        reopened.push_and_touch("ep4a", json!({"kind": "user", "text": "Second turn"}));
        reopened.push_and_touch(
            "ep4a",
            json!({"kind": "text", "text": "Updated preview after reload"}),
        );
        let updated_ep4a = reopened.thread("ep4a").expect("ep4a updated");
        assert_eq!(updated_ep4a.preview, "Updated preview after reload");
        assert_eq!(
            updated_ep4a.effective_preview(),
            "Updated preview after reload"
        );
        assert_eq!(updated_ep4a.turn_count(), 2);
        drop(reopened);

        let verify_repo = ThreadRepository::open(&dir.0);
        let idx_rows = verify_repo.load_index();
        let idx_ep4a = idx_rows
            .iter()
            .find(|r| r.id == "ep4a")
            .expect("ep4a index");
        assert_eq!(idx_ep4a.preview, "Updated preview after reload");
        assert_eq!(idx_ep4a.turn_count, 2);
    }

    #[test]
    fn attachment_only_messages_queue_and_dispatch_without_data_loss() {
        let dir = TempDir::new("att-only");
        let clock = Arc::new(AtomicI64::new(90_000));
        let repo = ThreadRepository::open(&dir.0);
        let threads = AgentThreads::new(deterministic_wiring(clock), Some(repo));
        let id = threads.create();

        let att = QueuedAttachment {
            kind: "image".to_owned(),
            label: "@image clipboard.png".to_owned(),
            metadata: json!({
                "id": 1,
                "estimatedTokens": 360,
                "payload": {
                    "type": "image",
                    "name": "clipboard.png",
                    "media_type": "image/png",
                    "width": 16,
                    "height": 16,
                    "base64": "AAAA",
                }
            }),
        };

        assert!(
            threads
                .push_queued(&id, "", Vec::new(), QueuedMessageMode::Queue)
                .is_none(),
            "empty text with no attachments must be rejected"
        );
        let queued = threads
            .push_queued(&id, "", vec![att.clone()], QueuedMessageMode::Queue)
            .expect("attachment-only message must queue");
        assert!(queued.text.is_empty());
        assert_eq!(queued.attachments.len(), 1);
        threads.clear_queued(&id);

        assert!(threads.begin_session_stream(&id));
        threads.send_with_attachments(&id, "", vec![att.clone()], QueuedMessageMode::Queue);
        assert_eq!(
            threads.queued_messages(&id).len(),
            1,
            "attachment-only send during active turn must enqueue atomically"
        );
        threads.end_session_stream(&id);
        threads.clear_queued(&id);

        threads.send_with_attachments(&id, "", vec![att], QueuedMessageMode::Queue);
        assert!(
            threads.queued_messages(&id).is_empty(),
            "attachment-only send when idle must not strand in queue"
        );
        assert!(
            !threads.thread(&id).unwrap().items.is_empty(),
            "attachment-only send when idle must reach start_turn instead of dropping silently"
        );
    }

    #[test]
    fn rewind_and_fork_at_a_summarised_turn_drop_every_later_turn_from_history() {
        let mut thread = AgentThread {
            id: "folded01".to_owned(),
            ..AgentThread::default()
        };
        for turn in 0..5 {
            thread.items.push(json!({
                "kind": "user",
                "text": format!("ask {turn}"),
                "history": thread.history.len(),
            }));
            thread.history.extend([
                json!({"author": "user", "parts": [{"type": "text", "text": format!("ask {turn}")}]}),
                json!({"author": "assistant", "parts": [{"type": "toolCall", "id": "c", "name": "lines_list"}]}),
                json!({"author": "user", "parts": [{"type": "toolResult", "callId": "c", "content": "[]"}]}),
                json!({"author": "assistant", "parts": [{"type": "text", "text": format!("reply {turn}")}]}),
            ]);
        }
        apply_compaction(
            &mut thread,
            &json!({
                "headEnd": 1,
                "keptFrom": 12,
                "message": {"author": "assistant", "parts": [{"type": "text", "text": "summary"}]},
            }),
        );
        assert_eq!(thread.history.len(), 10);
        let kept = thread.history[..2].to_vec();

        for turn_index in [1, 2, 3] {
            let dir = TempDir::new("rewind-folded");
            let repo = ThreadRepository::open(&dir.0);
            assert!(repo.save(&thread));
            let clock = Arc::new(AtomicI64::new(5_000));
            let threads = AgentThreads::new(deterministic_wiring(clock), Some(repo));

            let child = threads
                .fork_from_turn("folded01", turn_index - 1)
                .and_then(|id| threads.thread(&id))
                .expect("fork");
            assert_eq!(child.history, kept, "fork before turn {turn_index}");
            assert_eq!(
                threads.rewind_before_turn("folded01", turn_index),
                Ok(format!("ask {turn_index}"))
            );
            let rewound = threads.thread("folded01").expect("rewound thread");
            assert_eq!(rewound.items.len(), turn_index);
            assert_eq!(rewound.history, kept, "rewind before turn {turn_index}");
        }
    }

    #[test]
    fn rewind_before_turn_truncates_atomically_and_guards_running_threads() {
        let dir = TempDir::new("rewind-turn");
        let clock = Arc::new(AtomicI64::new(5_000));
        let repo = ThreadRepository::open(&dir.0);
        let thread = AgentThread {
            id: "rewind01".to_owned(),
            title: "Rewind Test".to_owned(),
            created: 1_000,
            updated: 2_000,
            history: vec![
                json!({"author": "user", "parts": [{"type": "text", "text": "Fix OP"}]}),
                json!({"author": "assistant", "parts": [{"type": "text", "text": "Done OP"}]}),
                json!({"author": "user", "parts": [{"type": "text", "text": "Fix ED"}]}),
                json!({"author": "assistant", "parts": [{"type": "text", "text": "Done ED"}]}),
            ],
            items: vec![
                json!({"kind": "user", "text": "Fix OP", "turn": 11, "history": 0}),
                json!({"kind": "text", "text": "Done OP"}),
                json!({"kind": "user", "text": "Fix ED", "turn": 12, "history": 2}),
                json!({"kind": "text", "text": "Done ED"}),
            ],
            queued_messages: vec![QueuedMessage {
                id: 1,
                text: "Queued follow-up".to_owned(),
                attachments: Vec::new(),
                mode: QueuedMessageMode::Queue,
                created_at: 2_500,
            }],
            ..AgentThread::default()
        };
        assert!(repo.save(&thread));

        let threads = AgentThreads::new(deterministic_wiring(Arc::clone(&clock)), Some(repo));
        let turns = threads.rewindable_turns("rewind01");
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].review_turn, 12);
        assert_eq!(
            threads
                .turn_info_for_review_turn("rewind01", 12)
                .map(|t| t.turn_index),
            Some(1)
        );
        assert_eq!(
            threads.rewind_before_turn("rewind01", 5),
            Err(RewindError::MissingTurn)
        );
        assert_eq!(
            threads.rewind_before_turn("missing", 0),
            Err(RewindError::ThreadNotFound)
        );

        assert!(threads.begin_session_stream("rewind01"));
        assert_eq!(
            threads.rewind_before_turn("rewind01", 1),
            Err(RewindError::ThreadRunning)
        );
        threads.end_session_stream("rewind01");

        let model_ref = ModelRef::new("anthropic", "claude-sonnet");
        let wire = json!({ "provider": "anthropic", "model": "claude-sonnet" });
        let before_snap = threads.thread("rewind01").expect("before rewind");
        let first_open = threads
            .open_session_payload(&before_snap, &model_ref, &wire)
            .expect("first open_session_payload seeds live session");
        assert_eq!(
            first_open["history"].as_array().map(Vec::len),
            Some(4),
            "initial session payload must carry all 4 history messages"
        );
        assert!(
            threads
                .open_session_payload(&before_snap, &model_ref, &wire)
                .is_none(),
            "already-live session should not re-open before rewind"
        );
        threads
            .state
            .inner
            .lock()
            .expect("inner")
            .compact_after
            .insert("rewind01".to_owned(), "keep glossary".to_owned());

        let prompt = threads
            .rewind_before_turn("rewind01", 1)
            .expect("rewind before turn 1");
        assert_eq!(prompt, "Fix ED");
        {
            let inner = threads.state.inner.lock().expect("inner");
            assert!(
                !inner.live.contains("rewind01"),
                "rewind_before_turn must evict thread from live sessions"
            );
            assert!(
                !inner.compact_after.contains_key("rewind01"),
                "rewind_before_turn must clear pending compact_after"
            );
        }
        let after = threads.thread("rewind01").expect("thread after rewind");
        assert_eq!(after.items.len(), 2);
        assert_eq!(after.history.len(), 2);
        assert!(after.queued_messages.is_empty());
        assert_eq!(after.preview, "Done OP");

        let reopened_payload = threads
            .open_session_payload(&after, &model_ref, &wire)
            .expect("subsequent open_session_payload must re-open after rewind");
        assert_eq!(
            reopened_payload["history"].as_array().map(Vec::len),
            Some(2),
            "re-opened session must contain only pre-rewind turns"
        );

        let reopened = AgentThreads::new(
            deterministic_wiring(clock),
            Some(ThreadRepository::open(&dir.0)),
        );
        let persisted = reopened.thread("rewind01").expect("persisted rewind");
        assert_eq!(persisted.items.len(), 2);
        assert_eq!(persisted.history.len(), 2);
    }
}
