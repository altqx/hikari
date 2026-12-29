use crate::inline::{Answer, Outcome, Prepared, read_answer};
use crate::providers::{
    AiError, Config, ConfigStore, ErrorKind, KeyStore, ModelRef, Role, StreamEvent, StreamId,
    cost_of, price_of,
};
use crate::requests::{AiRequests, TranslateSink, usage_of};
use hikari_document::{Command, CommandRefusal, DocumentSession, LineId};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, Weak};

const MAX_OUTPUT_TOKENS: i32 = 1024;

#[derive(Debug, Clone)]
pub struct InlineJob {
    pub key: u64,
    pub prepared: Prepared,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineResult {
    pub key: u64,
    pub answer: Answer,
    pub error: Option<AiError>,
    pub needs_review: bool,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineEnd {
    Done,
    Stopped,
    DailyCap,
    NoModel,
}

pub type SpendFn = Arc<dyn Fn(f64) + Send + Sync + 'static>;
pub type CapFn = Arc<dyn Fn() -> bool + Send + Sync + 'static>;
pub type LineDoneFn = Arc<dyn Fn(&InlineResult) + Send + Sync + 'static>;
pub type LinesDoneFn = Arc<dyn Fn(&[InlineResult]) + Send + Sync + 'static>;
pub type FinishedFn = Arc<dyn Fn(InlineEnd) + Send + Sync + 'static>;
pub type ConfigFn = Arc<dyn Fn() -> Option<Config> + Send + Sync + 'static>;

pub struct InlineWiring<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    pub requests: Option<Arc<AiRequests<C, K>>>,
    pub config: Option<ConfigFn>,
    pub spend: Option<SpendFn>,
    pub over_daily_cap: Option<CapFn>,
    pub line_done: Option<LineDoneFn>,
    pub lines_done: Option<LinesDoneFn>,
    pub finished: Option<FinishedFn>,
    pub parallel: usize,
    pub project: String,
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> Default for InlineWiring<C, K> {
    fn default() -> Self {
        Self {
            requests: None,
            config: None,
            spend: None,
            over_daily_cap: None,
            line_done: None,
            lines_done: None,
            finished: None,
            parallel: 4,
            project: String::new(),
        }
    }
}

/// Builds the `_hikari/complete` Request JSON for one prepared subtitle line, carrying no tools.
pub fn inline_request(prepared: &Prepared) -> Value {
    json!({
        "system": prepared.system,
        "messages": [{
            "author": "user",
            "parts": [{ "type": "text", "text": prepared.user }]
        }],
        "maxOutputTokens": MAX_OUTPUT_TOKENS,
    })
}

/// Applies all changed [`InlineResult`] entries to `session` in a single undoable command.
pub fn apply_inline_results(
    session: &mut DocumentSession,
    command_name: impl Into<Vec<u8>>,
    results: &[InlineResult],
) -> Result<usize, CommandRefusal> {
    let mut updates: HashMap<LineId, Vec<u8>> = HashMap::new();
    for res in results {
        if res.error.is_none() && res.answer.outcome == Outcome::Changed {
            updates.insert(LineId(res.key), res.answer.text.as_bytes().to_vec());
        }
    }
    if updates.is_empty() {
        return Ok(0);
    }
    let applied = updates.len();
    let expected_revision = session.revision();
    let touches: std::collections::BTreeSet<LineId> = updates.keys().copied().collect();
    session.run(Command {
        name: command_name.into(),
        expected_revision,
        touches,
        keep_groups: false,
        apply: move |doc: &mut hikari_document::SubtitleDocument| {
            let changed = doc.update_lines(|line| {
                let new_text = updates.remove(&line.id)?;
                let mut next = (**line).clone();
                next.text = new_text;
                Some(hikari_subtitle::SharedLine::new(next))
            });
            changed > 0
        },
    })?;
    Ok(applied)
}

struct InlineState {
    waiting: VecDeque<InlineJob>,
    running: HashMap<u64, StreamId>,
    prepared: HashMap<u64, Prepared>,
    model: Option<ModelRef>,
    total: usize,
    done: usize,
    cost: f64,
    cost_known: bool,
    ended: bool,
    stopping: bool,
    stop_reason: InlineEnd,
    pumping: bool,
    pump_again: bool,
}

struct InlineCore<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    role: Role,
    wiring: InlineWiring<C, K>,
    state: Mutex<InlineState>,
}

/// Runs one `_hikari/complete` request per subtitle line up to `parallel` concurrent requests.
pub struct InlineRun<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    core: Arc<InlineCore<C, K>>,
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> InlineRun<C, K> {
    pub fn new(role: Role, jobs: Vec<InlineJob>, wiring: InlineWiring<C, K>) -> Self {
        let total = jobs.len();
        Self {
            core: Arc::new(InlineCore {
                role,
                wiring,
                state: Mutex::new(InlineState {
                    waiting: jobs.into(),
                    running: HashMap::new(),
                    prepared: HashMap::new(),
                    model: None,
                    total,
                    done: 0,
                    cost: 0.0,
                    cost_known: true,
                    ended: false,
                    stopping: false,
                    stop_reason: InlineEnd::Stopped,
                    pumping: false,
                    pump_again: false,
                }),
            }),
        }
    }

    pub fn start(&self) {
        let cfg = self.core.wiring.config.as_ref().and_then(|f| f());
        let model = cfg
            .as_ref()
            .and_then(|c| c.model_for(self.core.role).cloned());
        if model.is_none() || self.core.wiring.requests.is_none() {
            self.core.end(InlineEnd::NoModel);
            return;
        }
        {
            let mut st = self.core.state.lock().expect("inline mutex");
            if st.ended {
                return;
            }
            st.model = model;
        }
        self.core.pump();
    }

    pub fn stop(&self) {
        self.core.stop_for(InlineEnd::Stopped);
    }

    pub fn drop_line(&self, key: u64) {
        let cancel_stream = {
            let mut st = self.core.state.lock().expect("inline mutex");
            st.waiting.retain(|j| j.key != key);
            st.prepared.remove(&key);
            st.running.remove(&key)
        };
        if let Some(stream) = cancel_stream
            && let Some(reqs) = &self.core.wiring.requests
        {
            reqs.cancel(stream);
        }
        self.core.pump();
    }

    pub fn total(&self) -> usize {
        self.core.state.lock().expect("inline mutex").total
    }

    pub fn done(&self) -> usize {
        self.core.state.lock().expect("inline mutex").done
    }

    pub fn cost(&self) -> f64 {
        self.core.state.lock().expect("inline mutex").cost
    }

    pub fn cost_known(&self) -> bool {
        self.core.state.lock().expect("inline mutex").cost_known
    }

    pub fn running(&self) -> bool {
        !self.core.state.lock().expect("inline mutex").ended
    }
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> Drop for InlineRun<C, K> {
    fn drop(&mut self) {
        let streams: Vec<StreamId> = {
            let mut st = self.core.state.lock().expect("inline mutex");
            st.ended = true;
            st.waiting.clear();
            st.running.drain().map(|(_, s)| s).collect()
        };
        if let Some(reqs) = &self.core.wiring.requests {
            for s in streams {
                reqs.cancel(s);
            }
        }
    }
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> InlineCore<C, K> {
    fn pump(self: &Arc<Self>) {
        {
            let mut st = self.state.lock().expect("inline mutex");
            if st.pumping {
                st.pump_again = true;
                return;
            }
            st.pumping = true;
        }
        loop {
            self.send_waiting();
            let mut st = self.state.lock().expect("inline mutex");
            if !std::mem::take(&mut st.pump_again) {
                st.pumping = false;
                return;
            }
        }
    }

    fn send_waiting(self: &Arc<Self>) {
        let Some(reqs) = self.wiring.requests.clone() else {
            self.end(InlineEnd::NoModel);
            return;
        };
        let parallel = self.wiring.parallel.max(1);
        loop {
            let cap_hit = self
                .wiring
                .over_daily_cap
                .as_ref()
                .map(|f| f())
                .unwrap_or(false);
            let next_job = {
                let mut st = self.state.lock().expect("inline mutex");
                if st.ended {
                    return;
                }
                if st.stopping {
                    if st.running.is_empty() {
                        let reason = st.stop_reason;
                        drop(st);
                        self.end(reason);
                    }
                    return;
                }
                if st.waiting.is_empty() {
                    if st.running.is_empty() {
                        drop(st);
                        self.end(InlineEnd::Done);
                    }
                    return;
                }
                if cap_hit {
                    drop(st);
                    self.stop_for(InlineEnd::DailyCap);
                    return;
                }
                if st.running.len() >= parallel {
                    return;
                }
                let job = st.waiting.pop_front().expect("waiting non-empty");
                st.prepared.insert(job.key, job.prepared.clone());
                st.running.insert(job.key, 0);
                job
            };

            let weak = Arc::downgrade(self);
            let key = next_job.key;
            let body = inline_request(&next_job.prepared);
            let stream_id = reqs.complete(
                self.role,
                body,
                Arc::new(move |ev| {
                    if let Some(core) = weak.upgrade() {
                        core.received(key, ev);
                    }
                }),
                &self.wiring.project,
            );
            let mut st = self.state.lock().expect("inline mutex");
            if let Some(slot) = st.running.get_mut(&key)
                && *slot == 0
            {
                *slot = stream_id;
            }
        }
    }

    fn received(self: &Arc<Self>, key: u64, event: StreamEvent) {
        let (finished_ev, failed_ev) = match event {
            StreamEvent::Finished(f) => (Some(f), None),
            StreamEvent::Failed(e) => (None, Some(e)),
            _ => return,
        };

        let (prepared_opt, model_opt, was_stopping, cost_delta) = {
            let mut st = self.state.lock().expect("inline mutex");
            if st.ended {
                return;
            }
            st.running.remove(&key);
            let prepared = st.prepared.remove(&key);
            let model = st.model.clone();
            let mut delta = None;
            if let Some(fin) = &finished_ev {
                let cfg = self.wiring.config.as_ref().and_then(|f| f());
                let price = model.as_ref().and_then(|m| price_of(cfg.as_ref(), m));
                if let Some(c) = cost_of(&fin.usage, price.as_ref()) {
                    st.cost += c;
                    delta = Some(c);
                } else {
                    st.cost_known = false;
                }
            }
            if prepared.is_some() {
                st.done += 1;
            }
            (prepared, model, st.stopping, delta)
        };
        let _ = model_opt;

        if let Some(c) = cost_delta
            && let Some(spend) = &self.wiring.spend
        {
            spend(c);
        }

        if let Some(prepared) = prepared_opt
            && !was_stopping
        {
            let result = if let Some(fin) = finished_ev {
                InlineResult {
                    key,
                    answer: read_answer(&prepared, &fin.text),
                    error: None,
                    needs_review: false,
                    issues: Vec::new(),
                }
            } else {
                InlineResult {
                    key,
                    answer: Answer {
                        outcome: Outcome::Empty,
                        text: String::new(),
                    },
                    error: failed_ev,
                    needs_review: false,
                    issues: Vec::new(),
                }
            };
            deliver_results(&self.wiring, &[result]);
        }

        self.pump();
    }

    fn stop_for(self: &Arc<Self>, reason: InlineEnd) {
        let streams: Vec<StreamId> = {
            let mut st = self.state.lock().expect("inline mutex");
            if st.ended || st.stopping {
                return;
            }
            st.stopping = true;
            st.stop_reason = reason;
            st.waiting.clear();
            st.running.values().copied().filter(|&s| s > 0).collect()
        };
        if streams.is_empty() {
            self.end(reason);
            return;
        }
        if let Some(reqs) = &self.wiring.requests {
            for s in streams {
                reqs.cancel(s);
            }
        }
    }

    fn end(&self, reason: InlineEnd) {
        {
            let mut st = self.state.lock().expect("inline mutex");
            if st.ended {
                return;
            }
            st.ended = true;
            st.waiting.clear();
            st.running.clear();
            st.prepared.clear();
        }
        if let Some(cb) = &self.wiring.finished {
            cb(reason);
        }
    }
}

fn deliver_results<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static>(
    wiring: &InlineWiring<C, K>,
    batch: &[InlineResult],
) {
    if batch.is_empty() {
        return;
    }
    if let Some(cb) = &wiring.lines_done {
        cb(batch);
        return;
    }
    if let Some(cb) = &wiring.line_done {
        for item in batch {
            cb(item);
        }
    }
}

#[derive(Debug, Clone)]
pub struct TranslationJob {
    pub key: u64,
    pub prepared: Prepared,
    pub start_ms: i64,
    pub end_ms: i64,
    pub actor: String,
    pub style: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationProjectFile {
    pub name: String,
    pub data: String,
}

pub type ProgressFn = Arc<dyn Fn(usize, usize) + Send + Sync + 'static>;
pub type ProjectChangedFn = Arc<dyn Fn(Vec<TranslationProjectFile>) + Send + Sync + 'static>;

pub struct TranslationWiring<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    pub lines: InlineWiring<C, K>,
    /// The Document whose Project folder the pipeline reads through `translation.project`.
    pub document: Option<u64>,
    /// The translated Lines before the run, oldest first.
    pub before: Vec<String>,
    pub translator: Option<ModelRef>,
    pub reviewer: Option<ModelRef>,
    pub target_language: String,
    pub source_language: String,
    pub progressed: Option<ProgressFn>,
    pub project_changed: Option<ProjectChangedFn>,
}

struct TranslationState {
    dropped: HashSet<u64>,
    stream: Option<StreamId>,
    cost: f64,
    cost_known: bool,
    running: bool,
    stopping: bool,
    stop_reason: InlineEnd,
}

struct TranslationCore<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    jobs: Vec<TranslationJob>,
    wiring: TranslationWiring<C, K>,
    state: Mutex<TranslationState>,
}

/// Runs the Honya batch translation pipeline in a single `_hikari/translate` request.
pub struct TranslationRun<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    core: Arc<TranslationCore<C, K>>,
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> TranslationRun<C, K> {
    pub fn new(jobs: Vec<TranslationJob>, wiring: TranslationWiring<C, K>) -> Self {
        Self {
            core: Arc::new(TranslationCore {
                jobs,
                wiring,
                state: Mutex::new(TranslationState {
                    dropped: HashSet::new(),
                    stream: None,
                    cost: 0.0,
                    cost_known: true,
                    running: true,
                    stopping: false,
                    stop_reason: InlineEnd::Stopped,
                }),
            }),
        }
    }

    pub fn start(&self) {
        let Some(translator) = self.core.wiring.translator.clone() else {
            self.core.end(InlineEnd::NoModel);
            return;
        };
        let Some(reqs) = self.core.wiring.lines.requests.clone() else {
            self.core.end(InlineEnd::NoModel);
            return;
        };
        if self.core.jobs.is_empty() {
            self.core.end(InlineEnd::Done);
            return;
        }
        if self.core.is_over_daily_cap() {
            self.core.end(InlineEnd::DailyCap);
            return;
        }

        let reviewer = self.core.wiring.reviewer.as_ref().unwrap_or(&translator);
        let models = json!({
            "translator": { "providerId": translator.provider_id, "model": translator.model_id },
            "reviewer": { "providerId": reviewer.provider_id, "model": reviewer.model_id },
        });

        let dropped = self
            .core
            .state
            .lock()
            .expect("translation mutex")
            .dropped
            .clone();
        let mut lines_arr = Vec::with_capacity(self.core.jobs.len());
        for job in &self.core.jobs {
            if dropped.contains(&job.key) {
                continue;
            }
            let masked = crate::inline::mask(&job.prepared.sent);
            let mut line = json!({
                "key": job.key,
                "text": masked.text,
                "start": job.start_ms,
                "end": job.end_ms,
            });
            if !job.actor.is_empty() {
                line["speaker"] = json!(job.actor);
            }
            lines_arr.push(line);
        }

        let mut params = Map::new();
        params.insert("models".to_owned(), models);
        params.insert(
            "language".to_owned(),
            json!(self.core.wiring.target_language),
        );
        if !self.core.wiring.source_language.is_empty() {
            params.insert(
                "sourceLanguage".to_owned(),
                json!(self.core.wiring.source_language),
            );
        }
        params.insert("lines".to_owned(), Value::Array(lines_arr));
        params.insert("before".to_owned(), json!(self.core.wiring.before));
        if let Some(document) = self.core.wiring.document {
            params.insert("document".to_owned(), json!(document));
        }

        let weak_prog: Weak<TranslationCore<C, K>> = Arc::downgrade(&self.core);
        let weak_done: Weak<TranslationCore<C, K>> = Arc::downgrade(&self.core);
        let stream_id = reqs.request_translation(
            Value::Object(params),
            TranslateSink {
                progress: Some(Arc::new(move |p| {
                    if let Some(core) = weak_prog.upgrade() {
                        core.on_progress(p);
                    }
                })),
                done: Box::new(move |res| {
                    if let Some(core) = weak_done.upgrade() {
                        core.answered(res);
                    }
                }),
            },
            &self.core.wiring.lines.project,
        );
        let mut st = self.core.state.lock().expect("translation mutex");
        if st.running {
            st.stream = Some(stream_id);
        }
    }

    pub fn stop(&self) {
        let stream = {
            let mut st = self.core.state.lock().expect("translation mutex");
            if !st.running || st.stopping {
                return;
            }
            st.stopping = true;
            st.stop_reason = InlineEnd::Stopped;
            st.stream
        };
        match stream {
            Some(s) => {
                if let Some(reqs) = &self.core.wiring.lines.requests {
                    reqs.cancel(s);
                }
            }
            None => self.core.end(InlineEnd::Stopped),
        }
    }

    pub fn drop_line(&self, key: u64) {
        self.core
            .state
            .lock()
            .expect("translation mutex")
            .dropped
            .insert(key);
    }

    pub fn cost(&self) -> f64 {
        self.core.state.lock().expect("translation mutex").cost
    }

    pub fn cost_known(&self) -> bool {
        self.core
            .state
            .lock()
            .expect("translation mutex")
            .cost_known
    }

    pub fn running(&self) -> bool {
        self.core.state.lock().expect("translation mutex").running
    }
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> TranslationCore<C, K> {
    fn is_over_daily_cap(&self) -> bool {
        self.wiring
            .lines
            .over_daily_cap
            .as_ref()
            .is_some_and(|f| f())
    }

    fn on_progress(&self, params: &Value) {
        if let Some(usage) = params.get("usage") {
            let role = params.get("role").and_then(Value::as_str).unwrap_or("");
            let model = if role == "reviewer" {
                self.wiring
                    .reviewer
                    .as_ref()
                    .or(self.wiring.translator.as_ref())
            } else {
                self.wiring.translator.as_ref()
            };
            let cfg = self.wiring.lines.config.as_ref().and_then(|f| f());
            let price = model.and_then(|m| price_of(cfg.as_ref(), m));
            let cost = cost_of(&usage_of(usage), price.as_ref());
            if let Some(c) = cost
                && let Some(spend) = &self.wiring.lines.spend
            {
                spend(c);
            }
            let is_over_cap = self.is_over_daily_cap();
            let mut cancel_stream = None;
            {
                let mut st = self.state.lock().expect("translation mutex");
                if let Some(c) = cost {
                    st.cost += c;
                } else {
                    st.cost_known = false;
                }
                if !st.stopping && is_over_cap {
                    st.stopping = true;
                    st.stop_reason = InlineEnd::DailyCap;
                    cancel_stream = st.stream;
                }
            }
            if let Some(s) = cancel_stream
                && let Some(reqs) = &self.wiring.lines.requests
            {
                reqs.cancel(s);
            }
            return;
        }
        if params.get("stage").and_then(Value::as_str) == Some("translate")
            && let (Some(done), Some(total)) = (
                params.get("done").and_then(Value::as_u64),
                params.get("total").and_then(Value::as_u64),
            )
            && let Some(cb) = &self.wiring.progressed
        {
            cb(done as usize, total as usize);
        }
    }

    fn answered(&self, result: Result<Value, AiError>) {
        let (dropped, stopping, stop_reason) = {
            let mut st = self.state.lock().expect("translation mutex");
            st.stream = None;
            (st.dropped.clone(), st.stopping, st.stop_reason)
        };

        let val = match result {
            Ok(v) => v,
            Err(err) => {
                if err.kind == ErrorKind::Cancelled && stopping {
                    self.end(stop_reason);
                    return;
                }
                let mut batch = Vec::with_capacity(self.jobs.len());
                for job in &self.jobs {
                    if !dropped.contains(&job.key) {
                        batch.push(InlineResult {
                            key: job.key,
                            answer: Answer {
                                outcome: Outcome::Empty,
                                text: String::new(),
                            },
                            error: Some(err.clone()),
                            needs_review: false,
                            issues: Vec::new(),
                        });
                    }
                }
                deliver_results(&self.wiring.lines, &batch);
                self.end(InlineEnd::Done);
                return;
            }
        };

        let mut by_key: HashMap<u64, &Value> = HashMap::new();
        if let Some(lines) = val.get("lines").and_then(Value::as_array) {
            by_key.reserve(lines.len());
            for item in lines {
                if let Some(k) = item.get("key").and_then(Value::as_u64) {
                    by_key.insert(k, item);
                }
            }
        }

        let mut batch = Vec::with_capacity(self.jobs.len());
        for job in &self.jobs {
            if dropped.contains(&job.key) {
                continue;
            }
            if let Some(found) = by_key.get(&job.key) {
                let text = found.get("text").and_then(Value::as_str).unwrap_or("");
                let review = found.get("review").and_then(Value::as_str).unwrap_or("");
                let issues = found
                    .get("issues")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                batch.push(InlineResult {
                    key: job.key,
                    answer: read_answer(&job.prepared, text),
                    error: None,
                    needs_review: review != "approved",
                    issues,
                });
            } else {
                batch.push(InlineResult {
                    key: job.key,
                    answer: Answer {
                        outcome: Outcome::Empty,
                        text: String::new(),
                    },
                    error: Some(AiError::with_detail(
                        ErrorKind::Network,
                        "the pipeline returned no translation",
                    )),
                    needs_review: false,
                    issues: Vec::new(),
                });
            }
        }

        deliver_results(&self.wiring.lines, &batch);

        if let Some(changed) = val.get("files").and_then(Value::as_array) {
            let files: Vec<TranslationProjectFile> = changed
                .iter()
                .filter_map(|f| {
                    let name = f.get("name").and_then(Value::as_str)?;
                    if name.is_empty() {
                        return None;
                    }
                    let data = f.get("data").and_then(Value::as_str).unwrap_or("");
                    Some(TranslationProjectFile {
                        name: name.to_owned(),
                        data: data.to_owned(),
                    })
                })
                .collect();
            if !files.is_empty()
                && let Some(cb) = &self.wiring.project_changed
            {
                cb(files);
            }
        }

        self.end(if stopping {
            stop_reason
        } else {
            InlineEnd::Done
        });
    }

    fn end(&self, why: InlineEnd) {
        {
            let mut st = self.state.lock().expect("translation mutex");
            if !st.running {
                return;
            }
            st.running = false;
        }
        if let Some(cb) = &self.wiring.lines.finished {
            cb(why);
        }
    }
}
