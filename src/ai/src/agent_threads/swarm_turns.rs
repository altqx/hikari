use super::*;
use crate::swarm::{
    LineField, LineFieldMask, LineFieldScope, SwarmScope, check_operation_in_scope_with_owned,
    check_worker_mode,
};
use crate::tasks::SwarmLease;
use std::path::Path;

pub(super) const SWARM_TURN: &str = "_hikari/swarm.turn";
pub(super) const SWARM_TURN_STOP: &str = "_hikari/swarm.turn_stop";
pub(super) const SWARM_REPORT: &str = "_hikari/swarm.report";
pub(super) const SWARM_QUEUED: &str = "_hikari/swarm.queued";

const CONTINUE: &str = "Continue your part.";
const MAX_ESTIMATED_LINES: usize = 50_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct WorkerKey {
    parent: String,
    swarm: String,
    worker: String,
}

impl WorkerKey {
    fn of(params: &Value) -> Self {
        Self {
            parent: string_at(params, "sessionId").to_owned(),
            swarm: string_at(params, "swarmId").to_owned(),
            worker: string_at(params, "worker").to_owned(),
        }
    }

    pub(super) fn is_of(&self, parent: &str) -> bool {
        self.parent == parent
    }

    fn names(&self, task: &AgentTask) -> bool {
        task.parent == self.parent
            && task
                .swarm
                .as_ref()
                .is_some_and(|lease| lease.swarm_id == self.swarm && lease.worker == self.worker)
    }
}

pub(super) struct WorkerTurn {
    pub(super) request: Arc<SidecarRequest>,
    pub(super) input_tokens: i64,
    pub(super) output_tokens: i64,
    cost_before: f64,
}

impl WorkerTurn {
    pub(super) fn answer(self, child: &AgentThread, report: &str, detail: &str) {
        let Some(task) = child.task.as_ref() else {
            return;
        };
        self.request.respond(json!({
            "childSessionId": child.id,
            "status": task_status_id(task.status),
            "stoppedFor": task.stopped_for,
            "text": report,
            "detail": detail,
            "usage": { "inputTokens": self.input_tokens, "outputTokens": self.output_tokens },
            "costUsd": child.cost - self.cost_before,
        }));
    }
}

struct WorkerStart {
    key: WorkerKey,
    prompt: String,
    role: String,
    fork: String,
    mode: AgentMode,
    model: ModelRef,
    target: String,
    scope: SwarmScope,
}

impl WorkerStart {
    fn task(&self) -> AgentTask {
        worker_task(&self.key, &self.prompt, &self.scope)
    }
}

fn worker_task(key: &WorkerKey, prompt: &str, scope: &SwarmScope) -> AgentTask {
    AgentTask {
        parent: key.parent.clone(),
        brief: prompt.to_owned(),
        swarm: Some(SwarmLease {
            swarm_id: key.swarm.clone(),
            worker: key.worker.clone(),
            scope: scope.clone(),
            owned: BTreeSet::new(),
        }),
        ..AgentTask::default()
    }
}

pub(super) fn lease_of(scope: &TaskScope) -> SwarmScope {
    SwarmScope::LineField(LineFieldScope {
        document: scope.document.0,
        lines: scope.lines.iter().map(|&line| line as u64).collect(),
        line_range: None,
        fields: LineFieldMask::from_fields(LineField::ALL),
    })
}

pub(super) fn read_scope(scope: &SwarmScope) -> Option<TaskScope> {
    let SwarmScope::LineField(scope) = scope else {
        return None;
    };
    let range = scope.line_range.map(|(first, last)| first..=last);
    Some(TaskScope {
        document: scope.document_id(),
        lines: scope
            .lines
            .iter()
            .copied()
            .chain(range.into_iter().flatten().take(MAX_ESTIMATED_LINES))
            .map(|line| line as i64)
            .collect(),
    })
}

fn document_of(scope: &SwarmScope) -> Option<DocumentId> {
    match scope {
        SwarmScope::LineField(scope) => Some(scope.document_id()),
        SwarmScope::SignBlock(scope) => Some(scope.document_id()),
        _ => None,
    }
}

fn is_unanswered_call(message: &Value) -> bool {
    let parts = message.get("parts").and_then(Value::as_array);
    string_at(message, "author") == "assistant"
        && parts
            .into_iter()
            .flatten()
            .any(|part| matches!(string_at(part, "type"), "toolCall" | "videoReadCall"))
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    let folder = |path: &Path| path.parent().and_then(|p| p.canonicalize().ok());
    folder(a).is_some() && folder(a) == folder(b) && a.file_name() == b.file_name()
}

impl AgentThreads {
    pub(super) fn bind_swarm_handlers(&self, host: &WeakSidecarHost) {
        type Handler = fn(&AgentThreads, &Value, Arc<SidecarRequest>);
        let handlers: [(&str, Handler); 4] = [
            (SWARM_TURN, Self::worker_turn),
            (SWARM_TURN_STOP, Self::worker_turn_stop),
            (SWARM_REPORT, Self::swarm_report),
            (SWARM_QUEUED, Self::swarm_queued),
        ];
        for (method, handler) in handlers {
            let weak = Arc::downgrade(&self.state);
            host.handle(
                method,
                Arc::new(move |params, request| match weak.upgrade() {
                    Some(state) => handler(&AgentThreads { state }, &params, request),
                    None => {
                        request.fail(rpc::METHOD_NOT_FOUND, "The agent is gone.", Value::Null);
                    }
                }),
            );
        }
    }

    pub(super) fn outside_lease(
        &self,
        lease: &SwarmLease,
        caller: &ApiCaller,
        operation: &str,
        params: &Value,
    ) -> Option<String> {
        let target = self.state.wiring.editing_target.as_ref().and_then(|f| f());
        let inside = check_operation_in_scope_with_owned(
            &lease.scope,
            operation,
            params,
            target,
            &[],
            Some(&lease.owned),
        );
        if let Err(violation) = inside {
            return Some(violation.message);
        }
        let api = self.state.wiring.api.as_ref();
        let written = |params: &Value| api.and_then(|api| api.write_target(caller, params));
        let is_in_folder = match &lease.scope {
            SwarmScope::HonyaFiles(files) if operation == "files.write" => {
                let allowed = files.validate_write_path(string_at(params, "path"), &[]);
                written(params)
                    .zip(allowed.ok())
                    .is_some_and(|(written, allowed)| is_same_file(Path::new(&written), &allowed))
            }
            SwarmScope::MuxOutput(_) => {
                let in_project = written(&json!({ "path": string_at(params, "path") }));
                in_project.is_some() && in_project == written(params)
            }
            _ => true,
        };
        (!is_in_folder).then(|| "That folder isn't this worker's project folder.".to_owned())
    }

    fn worker_model(&self, parent: &AgentThread, wanted: &Value) -> Option<(ModelRef, String)> {
        let id = string_at(wanted, "model");
        let own = self.model_of_thread(parent);
        let own = own.filter(|own| self.wire_model(parent, own) == *wanted);
        let listed = self.targets().into_iter().find_map(|(key, label)| {
            let (provider, listed) = key.split_once('\n')?;
            let model = ModelRef::new(provider, id);
            let is_named = provider == string_at(wanted, "providerId")
                || self.wire_model(parent, &model) == *wanted;
            ((listed.is_empty() || listed == id) && is_named).then_some((model, label))
        });
        listed.or_else(|| own.map(|own| (own.clone(), own.model_id)))
    }

    fn worker_start(
        &self,
        parent: &AgentThread,
        params: &Value,
    ) -> Result<WorkerStart, TaskRefusal> {
        let key = WorkerKey::of(params);
        if key.swarm.is_empty() || key.worker.is_empty() {
            return Err(TaskRefusal::InvalidScope);
        }
        let mode = agent_mode_from_id(string_at(params, "mode"));
        let mode = check_worker_mode(parent.mode, mode).unwrap_or(parent.mode);
        let scope = params.get("scope").cloned().unwrap_or_default();
        let scope: SwarmScope =
            serde_json::from_value(scope).map_err(|_| TaskRefusal::InvalidScope)?;
        let (model, target) = params
            .get("model")
            .and_then(|wanted| self.worker_model(parent, wanted))
            .ok_or(TaskRefusal::NoTarget)?;

        if parent.cap > 0.0 && parent.cost >= parent.cap {
            return Err(TaskRefusal::CostCap);
        }
        let daily_cap = self.defaults().daily_cap;
        if daily_cap > 0.0 && self.spent_today() >= daily_cap {
            return Err(TaskRefusal::DailyCap);
        }

        let editing = self.state.wiring.editing_target.as_ref().and_then(|f| f());
        let inner = self.state.inner.lock().expect("threads");
        match inner
            .runs
            .get(&parent.id)
            .map(|run| run.stopped_for.as_str())
        {
            None | Some("") => {}
            Some("cap") => return Err(TaskRefusal::CostCap),
            Some("dailyCap") => return Err(TaskRefusal::DailyCap),
            Some(_) => return Err(TaskRefusal::Stopped),
        }
        if let Some(document) = document_of(&scope) {
            let attached = inner.attached.get(&parent.id);
            if editing != Some(document) && !attached.is_some_and(|d| d.contains(&document)) {
                return Err(TaskRefusal::InvalidScope);
            }
        }
        let mut running = 0;
        for child in inner.threads.values() {
            let Some(task) = child.task.as_ref().filter(|t| t.parent == parent.id) else {
                continue;
            };
            if key.names(task) && inner.runs.contains_key(&child.id) {
                return Err(TaskRefusal::ScopeOverlap);
            }
            if task.status != TaskStatus::Running {
                continue;
            }
            let held = match (&task.swarm, &task.scope) {
                (Some(lease), _) => {
                    running += 1;
                    lease.scope.clone()
                }
                (None, Some(scope)) => lease_of(scope),
                (None, None) => continue,
            };
            if swarm_scopes_overlap(&held, &scope) {
                return Err(TaskRefusal::ScopeOverlap);
            }
        }
        if running >= MAX_RUNNING_CHILDREN {
            return Err(TaskRefusal::TooManyChildren);
        }
        let prompt = string_at(params, "prompt");
        Ok(WorkerStart {
            key,
            prompt: if prompt.is_empty() { CONTINUE } else { prompt }.to_owned(),
            role: string_at(params, "role").to_owned(),
            fork: string_at(params, "fork").to_owned(),
            mode,
            model,
            target,
            scope,
        })
    }

    fn worker_turn(&self, params: &Value, request: Arc<SidecarRequest>) {
        let Some(parent) = self.thread(string_at(params, "sessionId")) else {
            refuse_task(&request, TaskRefusal::NotFound);
            return;
        };
        if parent.task.is_some() {
            refuse_task(&request, TaskRefusal::Depth);
            return;
        }
        let start = match self.worker_start(&parent, params) {
            Ok(start) => start,
            Err(refusal) => {
                refuse_task(&request, refusal);
                return;
            }
        };
        let turn = current_turn(&parent);
        let turn_key = format!("{}:{turn}", parent.id);
        let (in_turn, declined, already_estimated) = {
            let inner = self.state.inner.lock().expect("threads");
            let children: Vec<AgentThread> = inner
                .threads
                .values()
                .filter(|child| child.task.as_ref().is_some_and(|t| t.parent == parent.id))
                .cloned()
                .collect();
            let is_known = |child: &AgentThread| {
                child
                    .task
                    .as_ref()
                    .is_some_and(|task| start.key.names(task))
            };
            let already_estimated = inner.approved_workers.contains(&start.key)
                || children.iter().any(is_known)
                || inner.estimated_turn.get(&parent.id) == Some(&turn);
            let in_turn: Vec<AgentThread> = children
                .into_iter()
                .filter(|child| child.task.as_ref().is_some_and(|t| t.parent_turn == turn))
                .collect();
            let declined = inner.declined_turns.contains(&turn_key);
            (in_turn, declined, already_estimated)
        };
        if declined && !already_estimated {
            refuse_task(&request, TaskRefusal::Declined);
            return;
        }
        if already_estimated || in_turn.len() + 1 < ESTIMATE_FROM {
            self.run_worker(start, request);
            return;
        }

        let held_for = start.key.clone();
        let (tokens, cost) = self.estimate(&start.task(), &start.model);
        let mut waiting = self.queued_workers(&parent, params);
        waiting.retain(|task| task.worker.as_ref() != Some(&held_for));
        let weak = Arc::downgrade(&self.state);
        let parent_id = parent.id.clone();
        let asking = Arc::clone(&request);
        let answered: EstimateAnswer = Box::new(move |run| {
            let Some(state) = weak.upgrade() else {
                refuse_task(&request, TaskRefusal::NotFound);
                return;
            };
            let threads = AgentThreads { state };
            {
                let mut inner = threads.state.inner.lock().expect("threads");
                if run {
                    inner.estimated_turn.insert(parent_id, turn);
                } else {
                    inner.declined_turns.insert(turn_key);
                }
            }
            if run {
                threads.run_worker(start, request);
            } else {
                refuse_task(&request, TaskRefusal::Declined);
            }
        });
        waiting.push(EstimatedTask {
            worker: Some(held_for),
            tokens,
            cost,
            held: Some(Held {
                request: Arc::clone(&asking),
                answered,
            }),
        });
        self.ask_for_workers(&parent.id, &in_turn, waiting, &asking);
    }

    fn queued_workers(&self, parent: &AgentThread, params: &Value) -> Vec<EstimatedTask> {
        let queued = params.get("queued").and_then(Value::as_array);
        let queued = queued.into_iter().flatten().filter_map(|worker| {
            let (model, _) = self.worker_model(parent, worker.get("model")?)?;
            let key = WorkerKey {
                worker: string_at(worker, "worker").to_owned(),
                ..WorkerKey::of(params)
            };
            let scope = serde_json::from_value(worker.get("scope")?.clone()).ok()?;
            let task = worker_task(&key, string_at(worker, "prompt"), &scope);
            let (tokens, cost) = self.estimate(&task, &model);
            Some(EstimatedTask {
                worker: Some(key),
                tokens,
                cost,
                held: None,
            })
        });
        queued.collect()
    }

    fn ask_for_workers(
        &self,
        parent_id: &str,
        in_turn: &[AgentThread],
        waiting: Vec<EstimatedTask>,
        request: &SidecarRequest,
    ) {
        let mut waiting = Some(waiting);
        let Some(ask_id) = self.open_worker_estimate(parent_id) else {
            let mut tasks = self.estimated(in_turn);
            tasks.extend(waiting.into_iter().flatten());
            let ask_id = self.open_estimate(Estimate {
                parent: parent_id.to_owned(),
                for_workers: true,
                tasks,
            });
            self.withdraw_with(ask_id, request);
            return;
        };
        self.change_estimate(ask_id, |estimate| {
            estimate.join(waiting.take().into_iter().flatten());
        });
        if let Some(waiting) = waiting {
            self.ask_for_workers(parent_id, in_turn, waiting, request);
        }
    }

    fn change_estimate(&self, ask_id: u64, change: impl FnOnce(&mut Estimate)) {
        let (snap, cb) = {
            let mut guard = self.state.inner.lock().expect("threads");
            let inner = &mut *guard;
            let Some(estimate) = inner.estimates.get_mut(&ask_id) else {
                return;
            };
            change(estimate);
            let is_held = estimate.is_held();
            let snap = inner.threads.get_mut(&estimate.parent).map(|parent| {
                if let Some(item) = item_with_mut(parent, "ask", &json!(ask_id)) {
                    estimate.write_to(item);
                    if !is_held {
                        item["status"] = json!("withdrawn");
                    }
                }
                parent.clone()
            });
            if !is_held {
                inner.estimates.remove(&ask_id);
            }
            (snap, inner.on_thread_changed.clone())
        };
        if let Some(snap) = snap {
            self.save_snapshot(&snap);
            if let Some(cb) = cb {
                cb(&snap.id);
            }
        }
    }

    fn run_worker(&self, start: WorkerStart, request: Arc<SidecarRequest>) {
        let prompt = start.prompt.clone();
        let Some((child_id, parent_snap, cb)) = self.prepare_worker(start, &request) else {
            refuse_task(&request, TaskRefusal::NotFound);
            return;
        };
        if let Some(parent) = parent_snap {
            self.save_snapshot(&parent);
            if let Some(cb) = cb {
                cb(&parent.id);
            }
        }
        self.start_turn(&child_id, prompt, Vec::new());
        self.end_child_that_never_ran(&child_id);
    }

    fn prepare_worker(
        &self,
        start: WorkerStart,
        request: &Arc<SidecarRequest>,
    ) -> Option<(String, Option<AgentThread>, Option<ThreadChangedCb>)> {
        let now = self.now_ms();
        let editing = self.state.wiring.editing_target.as_ref().and_then(|f| f());
        let document = document_of(&start.scope).or(editing);
        let title_of = self.state.wiring.document_title.as_ref();
        let document_title = document.zip(title_of).map(|(d, title)| title(d));

        let mut inner = self.state.inner.lock().expect("threads");
        let parent = inner.threads.get(&start.key.parent)?.clone();
        let mode = check_worker_mode(parent.mode, Some(start.mode)).unwrap_or(parent.mode);
        let known = inner.threads.values().find_map(|child| {
            let task = child.task.as_ref()?;
            start
                .key
                .names(task)
                .then(|| (child.id.clone(), self.model_of_thread(child), child.cost))
        });
        let worker_turn = |cost_before| WorkerTurn {
            request: Arc::clone(request),
            input_tokens: 0,
            output_tokens: 0,
            cost_before,
        };

        if let Some((id, before, cost)) = known {
            let agent_of = |model: &ModelRef| external_agent_of(model).map(str::to_owned);
            if before.as_ref().and_then(agent_of) != agent_of(&start.model) {
                inner.live.remove(&id);
            }
            inner.worker_turns.insert(id.clone(), worker_turn(cost));
            let child = inner.threads.get_mut(&id)?;
            child.mode = mode;
            child.model = Some(start.model);
            let task = child.task.as_mut()?;
            task.brief = start.prompt;
            task.target = start.target;
            task.status = TaskStatus::Running;
            task.stopped_for.clear();
            task.summary.clear();
            return Some((id, None, None));
        }

        let siblings = |inner: &Inner, in_swarm: bool| {
            let tasks = inner.threads.values().filter_map(|c| c.task.as_ref());
            tasks
                .filter(|t| t.parent == parent.id)
                .filter(|t| {
                    !in_swarm
                        || t.swarm
                            .as_ref()
                            .is_some_and(|lease| lease.swarm_id == start.key.swarm)
                })
                .count()
        };
        let task_id = format!("t{}", siblings(&inner, false) + 1);
        let workers = siblings(&inner, true) + 1;
        let id = Self::alloc_id(&mut inner);
        let mut documents = inner.attached.get(&parent.id).cloned().unwrap_or_default();
        documents.extend(document.filter(|d| !documents.contains(d)));
        let child = AgentThread {
            id: id.clone(),
            title: start.key.worker.clone(),
            renamed: true,
            created: now,
            updated: now,
            mode,
            model: Some(start.model.clone()),
            project: parent.project.clone(),
            history: Self::forked_history(&inner, &start.key, &start.fork),
            task: Some(AgentTask {
                id: task_id.clone(),
                role: start.role.clone(),
                parent_turn: current_turn(&parent),
                document_title: document_title.unwrap_or_default(),
                target: start.target.clone(),
                ..start.task()
            }),
            ..AgentThread::default()
        };
        inner.attached.insert(id.clone(), documents);
        inner.threads.insert(id.clone(), child);
        inner.worker_turns.insert(id.clone(), worker_turn(0.0));
        let parent = inner.threads.get_mut(&start.key.parent)?;
        parent
            .items
            .push(json!({ "kind": "task", "task": task_id, "child": id }));
        parent.swarm_workers = u16::try_from(workers).unwrap_or(u16::MAX);
        parent.updated = now;
        let snap = parent.clone();
        Some((id, Some(snap), inner.on_thread_changed.clone()))
    }

    fn forked_history(inner: &Inner, key: &WorkerKey, fork: &str) -> Vec<Value> {
        if fork.is_empty() {
            return Vec::new();
        }
        let source = if fork == "coordinator" {
            inner.threads.get(&key.parent)
        } else {
            let source = WorkerKey {
                worker: fork.to_owned(),
                ..key.clone()
            };
            let mut threads = inner.threads.values();
            threads.find(|c| c.task.as_ref().is_some_and(|task| source.names(task)))
        };
        let mut history = source.map(|t| t.history.clone()).unwrap_or_default();
        while history.last().is_some_and(is_unanswered_call) {
            history.pop();
        }
        history
    }

    fn worker_turn_stop(&self, params: &Value, request: Arc<SidecarRequest>) {
        let key = WorkerKey::of(params);
        let (running, asking) = {
            let inner = self.state.inner.lock().expect("threads");
            let running = inner.threads.values().find_map(|child| {
                let is_it = child.task.as_ref().is_some_and(|task| key.names(task));
                (is_it && inner.runs.contains_key(&child.id)).then(|| child.id.clone())
            });
            let asking = inner.estimates.iter().find_map(|(&ask_id, estimate)| {
                let mut tasks = estimate.tasks.iter();
                let is_waiting = tasks.any(|t| t.held.is_some() && t.worker.as_ref() == Some(&key));
                is_waiting.then_some(ask_id)
            });
            (running, asking)
        };
        if let Some(id) = running {
            self.stop_for(&id, "stopped");
        }
        if let Some(ask_id) = asking {
            let mut held = None;
            self.change_estimate(ask_id, |estimate| {
                let mut tasks = estimate.tasks.iter();
                if let Some(at) = tasks.position(|t| t.worker.as_ref() == Some(&key)) {
                    held = estimate.tasks.remove(at).held;
                }
            });
            if let Some(held) = held {
                refuse_task(&held.request, TaskRefusal::Stopped);
            }
        }
        request.respond(Value::Null);
    }

    fn swarm_queued(&self, params: &Value, request: Arc<SidecarRequest>) {
        let parent_id = string_at(params, "sessionId");
        if let Some(ask_id) = self.open_worker_estimate(parent_id)
            && let Some(parent) = self.thread(parent_id)
        {
            let queued = self.queued_workers(&parent, params);
            self.change_estimate(ask_id, |estimate| estimate.join(queued));
        }
        request.respond(Value::Null);
    }

    fn open_worker_estimate(&self, parent_id: &str) -> Option<u64> {
        let inner = self.state.inner.lock().expect("threads");
        inner.estimates.iter().find_map(|(&ask_id, estimate)| {
            (estimate.for_workers && estimate.parent == parent_id).then_some(ask_id)
        })
    }

    fn swarm_report(&self, params: &Value, request: Arc<SidecarRequest>) {
        let parent_id = string_at(params, "sessionId");
        let text = clipped(string_at(params, "text"), TASK_RESULT_CHARS);
        let is_root = self.thread(parent_id).is_some_and(|t| t.task.is_none());
        if !is_root || text.is_empty() {
            refuse_task(&request, TaskRefusal::NotFound);
            return;
        }
        {
            let mut inner = self.state.inner.lock().expect("threads");
            let results = inner.results.entry(parent_id.to_owned()).or_default();
            results.push(text);
        }
        request.respond(Value::Null);
        self.deliver_results(parent_id);
    }
}
