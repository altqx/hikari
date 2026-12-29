#![forbid(unsafe_code)]

use hikari_ai::agent_threads::{
    AgentAnswer, AgentDefaults, AgentRequestsPort, AgentThreads, AgentWiring,
};
use hikari_ai::policy::{AgentMode, Decision};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Price, Providers, Role,
    preset_provider,
};
use hikari_ai::requests::AiRequests;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions, WeakSidecarHost};
use hikari_ai::tasks::TaskStatus;
use hikari_ai::thread::{AgentThread, ThreadRepository};
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use hikari_document::DocumentId;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn string_at<'a>(object: &'a Value, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or("")
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "hikari-ai-tasks-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).expect("temp dir");
    p
}

fn wait_for(mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    pred()
}

struct MemConfig {
    stored: Config,
}

impl ConfigStore for MemConfig {
    fn load(&self) -> Config {
        self.stored.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.stored = config.clone();
        true
    }
}

#[derive(Default)]
struct MemKeys {
    keys: BTreeMap<String, String>,
}

impl KeyStore for MemKeys {
    fn read(&mut self, provider_id: &str) -> Result<String, KeyError> {
        self.keys
            .get(provider_id)
            .cloned()
            .ok_or(KeyError::NotFound)
    }
    fn write(&mut self, provider_id: &str, secret: &str) -> Result<(), KeyError> {
        self.keys.insert(provider_id.to_owned(), secret.to_owned());
        Ok(())
    }
    fn remove(&mut self, provider_id: &str) -> Result<(), KeyError> {
        self.keys
            .remove(provider_id)
            .map(|_| ())
            .ok_or(KeyError::NotFound)
    }
}

struct ReviewTurn {
    id: u64,
    caller: String,
    parent_turn: u64,
}

struct ReviewChange {
    caller: String,
    name: String,
    turn_id: u64,
}

struct FakeApiState {
    revision: i64,
    lines: BTreeMap<i64, String>,
    review_turns: Vec<ReviewTurn>,
    review_changes: Vec<ReviewChange>,
}

impl FakeApiState {
    fn new() -> Self {
        let mut lines = BTreeMap::new();
        lines.insert(1, "Hello there".to_owned());
        lines.insert(2, "General Kenobi".to_owned());
        lines.insert(3, "Third line".to_owned());
        lines.insert(4, "Fourth line".to_owned());
        lines.insert(5, "Fifth line".to_owned());
        Self {
            revision: 1,
            lines,
            review_turns: Vec::new(),
            review_changes: Vec::new(),
        }
    }
}

struct FakeApi {
    state: Arc<Mutex<FakeApiState>>,
}

impl AiApiHost for FakeApi {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        let mut st = self.state.lock().expect("fake api");
        match method {
            "lines.get" => {
                let ids = params
                    .get("ids")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut out = Vec::new();
                for (row, id_val) in ids.iter().enumerate() {
                    if let Some(id) = id_val.as_i64()
                        && let Some(text) = st.lines.get(&id)
                    {
                        out.push(json!({ "id": id, "row": row as i64, "text": text }));
                    }
                }
                Ok(json!({ "revision": st.revision, "lines": out }))
            }
            "lines.list" => {
                let out: Vec<Value> = st
                    .lines
                    .iter()
                    .enumerate()
                    .map(|(row, (id, text))| json!({ "id": id, "row": row as i64, "text": text }))
                    .collect();
                Ok(json!({ "revision": st.revision, "lines": out }))
            }
            "document.apply" => {
                if let Some(rev) = params.get("revision").and_then(Value::as_i64)
                    && rev != st.revision
                {
                    return Err(ApiError::new(api_errors::STALE_REVISION, "stale revision"));
                }
                let edits = params
                    .get("edits")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut changed = false;
                for edit in &edits {
                    if string_at(edit, "op") == "set_line"
                        && let Some(id) = edit.get("line").and_then(Value::as_i64)
                        && let Some(text) = edit
                            .get("fields")
                            .and_then(|f| f.get("text"))
                            .and_then(Value::as_str)
                    {
                        st.lines.insert(id, text.to_owned());
                        changed = true;
                    }
                }
                if changed {
                    st.revision += 1;
                    let turn_id = st
                        .review_turns
                        .iter()
                        .rev()
                        .find(|t| t.caller == caller.id)
                        .map_or(0, |t| t.id);
                    st.review_changes.push(ReviewChange {
                        caller: caller.label.clone(),
                        name: string_at(&params, "name").to_owned(),
                        turn_id,
                    });
                }
                Ok(json!({ "changed": changed, "revision": st.revision }))
            }
            "skills.list" => {
                if !caller.skills {
                    return Err(ApiError::new(
                        api_errors::NOT_GRANTED,
                        "caller may not list skills",
                    ));
                }
                let mut skills = Vec::new();
                if let Some(ref project) = caller.project {
                    let root = Path::new(project).join(".hikari").join("skills");
                    if let Ok(entries) = fs::read_dir(&root) {
                        for entry in entries.flatten() {
                            let skill_md = entry.path().join("SKILL.md");
                            if skill_md.is_file()
                                && let Some(name) = entry.file_name().to_str()
                            {
                                skills.push(json!({ "name": name, "origin": "project" }));
                            }
                        }
                    }
                }
                Ok(json!({ "skills": skills }))
            }
            _ => Ok(json!({})),
        }
    }
}

struct TaskHarness {
    dir: PathBuf,
    api_state: Arc<Mutex<FakeApiState>>,
    host: Arc<Mutex<Option<AiSidecarHost>>>,
    defaults: Arc<Mutex<AgentDefaults>>,
    project: Arc<Mutex<String>>,
    threads: AgentThreads,
    document: i64,
}

impl TaskHarness {
    fn new(label: &str) -> Self {
        let dir = temp_dir(label);
        let mut p1 = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
        p1.models = vec![
            Model {
                id: "m".to_owned(),
                name: "M".to_owned(),
                price: Some(Price {
                    input: 0.0,
                    output: 0.0,
                    ..Default::default()
                }),
                ..Default::default()
            },
            Model {
                id: "approve".to_owned(),
                name: "Yes".to_owned(),
                price: Some(Price {
                    input: 0.5,
                    output: 0.0,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let mut p2 = preset_provider(Preset::OpenRouter, "or2", "Other");
        p2.models = vec![Model {
            id: "m2".to_owned(),
            name: "M2".to_owned(),
            price: Some(Price {
                input: 1.0,
                output: 1.0,
                ..Default::default()
            }),
            ..Default::default()
        }];
        let mut cfg = Config::default();
        cfg.providers.push(p1);
        cfg.providers.push(p2);
        cfg.roles.insert(Role::Chat, ModelRef::new("or", "m"));
        cfg.roles
            .insert(Role::Judge, ModelRef::new("or", "approve"));
        let mut keys = MemKeys::default();
        keys.keys.insert("or".to_owned(), "sk-1".to_owned());
        keys.keys.insert("or2".to_owned(), "sk-2".to_owned());
        let providers = Arc::new(Mutex::new(Providers::new(MemConfig { stored: cfg }, keys)));

        let api_state = Arc::new(Mutex::new(FakeApiState::new()));
        let api = Arc::new(FakeApi {
            state: Arc::clone(&api_state),
        });
        let host: Arc<Mutex<Option<AiSidecarHost>>> = Arc::new(Mutex::new(None));
        let host_for = {
            let host_arc = Arc::clone(&host);
            let dir_c = dir.clone();
            let api_c: Arc<dyn AiApiHost> = api.clone();
            Arc::new(move || -> Option<WeakSidecarHost> {
                let mut guard = host_arc.lock().expect("host lock");
                if guard.is_none() {
                    let opts = SidecarOptions {
                        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
                        arguments: vec![
                            "--build-id".to_owned(),
                            "test-build".to_owned(),
                            "--mode".to_owned(),
                            "ok".to_owned(),
                        ],
                        working_directory: Some(dir_c.join("ai/work")),
                        build_id: "test-build".to_owned(),
                        hikari_api_version: 1,
                        shutdown_ms: 600,
                        ..SidecarOptions::default()
                    };
                    *guard = Some(AiSidecarHost::new(
                        opts,
                        Some(api_c.clone()),
                        ApiCaller::new("ai", "AI", false),
                    ));
                }
                guard.as_ref().map(AiSidecarHost::weak)
            })
        };

        let requests = Arc::new(AiRequests::new(Arc::clone(&providers), host_for.clone()));
        let defaults = Arc::new(Mutex::new(AgentDefaults::default()));
        let project = Arc::new(Mutex::new(String::new()));
        let clock = Arc::new(AtomicI64::new(1000));

        let req_w = Arc::clone(&requests);
        let prov_w = Arc::clone(&providers);
        let def_w = Arc::clone(&defaults);
        let st_w = Arc::clone(&api_state);
        let proj_w = Arc::clone(&project);

        let wiring = AgentWiring {
            requests: Some(Arc::new(move || {
                Some(req_w.clone() as Arc<dyn AgentRequestsPort>)
            })),
            agent_host: Some(host_for),
            config: Some(Arc::new(move || {
                Some(prov_w.lock().unwrap().config().clone())
            })),
            api: Some(api),
            defaults: Some(Arc::new(move || def_w.lock().unwrap().clone())),
            begin_turn: Some(Arc::new(move |caller, _label, parent_turn| {
                let mut st = st_w.lock().unwrap();
                let id = st.review_turns.len() as u64 + 1;
                st.review_turns.push(ReviewTurn {
                    id,
                    caller: caller.to_owned(),
                    parent_turn,
                });
                id
            })),
            editing_target: Some(Arc::new(|| Some(DocumentId(1)))),
            document_title: Some(Arc::new(|_| "a.ass".to_owned())),
            project: Some(Arc::new(move || proj_w.lock().unwrap().clone())),
            now_ms: Some(Arc::new(move || clock.fetch_add(1, Ordering::Relaxed))),
            today_iso: Some(Arc::new(|| "2026-11-09".to_owned())),
            ..AgentWiring::default()
        };
        let repo = ThreadRepository::open(dir.join("threads"));
        let threads = AgentThreads::new(wiring, Some(repo));
        Self {
            dir,
            api_state,
            host,
            defaults,
            project,
            threads,
            document: 1,
        }
    }

    fn with_mode(&self, mode: AgentMode) -> String {
        let id = self.threads.create();
        self.threads.set_mode(&id, mode);
        id
    }

    fn kids(&self, parent: &str) -> Vec<AgentThread> {
        self.threads.children(parent)
    }

    fn idle(&self, id: &str) -> bool {
        wait_for(|| !self.threads.running(id))
    }

    fn items(&self, id: &str, kind: &str) -> Vec<Value> {
        self.threads
            .thread(id)
            .map(|t| {
                t.items
                    .into_iter()
                    .filter(|i| string_at(i, "kind") == kind)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn notice(&self, id: &str) -> String {
        self.items(id, "notice")
            .last()
            .map(|n| string_at(n, "notice").to_owned())
            .unwrap_or_default()
    }

    fn tool_output(&self, id: &str, index: usize) -> String {
        let tools = self.items(id, "tool");
        tools
            .get(index)
            .map(|t| string_at(t, "output").to_owned())
            .unwrap_or_default()
    }

    fn revision(&self) -> i64 {
        self.api_state.lock().unwrap().revision
    }

    fn line_text(&self, id: i64) -> String {
        self.api_state
            .lock()
            .unwrap()
            .lines
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    fn received_as(&self, method: &str) -> Vec<Value> {
        let h = self.host.lock().unwrap().as_ref().unwrap().weak();
        let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let slot_c = Arc::clone(&slot);
        h.request(
            "received",
            Value::Null,
            Box::new(move |r| {
                *slot_c.lock().unwrap() = Some(r.unwrap_or_else(|_| json!([])));
            }),
        );
        assert!(wait_for(|| slot.lock().unwrap().is_some()));
        slot.lock()
            .unwrap()
            .take()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|m| string_at(m, "method") == method)
            .filter_map(|m| m.get("params").cloned())
            .collect()
    }
}

impl Drop for TaskHarness {
    fn drop(&mut self) {
        if let Some(h) = self.host.lock().unwrap().take() {
            h.shutdown();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn scope_of(document: i64, lines: &[i64]) -> Value {
    if lines.is_empty() {
        json!({ "document": document })
    } else {
        json!({ "document": document, "lines": lines })
    }
}

fn delegate(brief: Value, scope: Value, extra: Value) -> Value {
    let mut obj = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    let task_str = match brief {
        Value::String(s) => s,
        other => serde_json::to_string(&other).unwrap(),
    };
    obj.insert("task".to_owned(), json!(task_str));
    obj.insert("scope".to_owned(), scope);
    json!({ "method": "_hikari/task.request", "params": Value::Object(obj) })
}

fn task_call(method: &str, task_id: &str, extra: Value) -> Value {
    let mut obj = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    obj.insert("taskId".to_owned(), json!(task_id));
    json!({ "method": method, "params": Value::Object(obj) })
}

fn set_line(revision: i64, line: i64, text: &str, name: &str) -> Value {
    json!({
        "operation": "document.apply",
        "params": {
            "revision": revision,
            "name": name,
            "edits": [{ "op": "set_line", "line": line, "fields": { "text": text } }]
        }
    })
}

fn op_call(op: &str, params: Value) -> Value {
    json!({ "operation": op, "params": params })
}

fn script(calls: Vec<Value>, extra: Value) -> String {
    let mut obj = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    obj.insert("calls".to_owned(), Value::Array(calls));
    serde_json::to_string(&Value::Object(obj)).unwrap()
}

fn hang_script() -> Value {
    json!({ "calls": [], "hang": true })
}

#[test]
fn two_children_on_other_providers_edit_disjoint_lines_under_parents_turn() {
    let h = TaskHarness::new("disjoint");
    let parent = h.with_mode(AgentMode::FullAccess);
    let r = h.revision();
    let first = json!({ "calls": [set_line(r, 1, "Hi", "Shortened 1")], "say": "Did 1." });
    let second = json!({ "calls": [set_line(r + 1, 3, "Hey", "Shortened 3")], "say": "Did 3." });
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(
                    first,
                    scope_of(h.document, &[1]),
                    json!({ "title": "Part 1", "target": { "providerId": "or", "model": "m" } }),
                ),
                task_call("_hikari/task.wait", "t1", json!({ "timeoutMs": 20_000 })),
                delegate(
                    second,
                    scope_of(h.document, &[3]),
                    json!({ "title": "Part 3", "target": { "providerId": "or2", "model": "m2" } }),
                ),
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&parent);
        k.len() == 2
            && k[0].task.as_ref().unwrap().status != TaskStatus::Running
            && k[1].task.as_ref().unwrap().status != TaskStatus::Running
    }));
    assert!(h.idle(&parent));
    let k = h.kids(&parent);
    assert_eq!(k[0].task.as_ref().unwrap().status, TaskStatus::Done);
    assert_eq!(k[1].task.as_ref().unwrap().status, TaskStatus::Done);
    assert_eq!(k[0].task.as_ref().unwrap().summary, "Did 1.");
    assert_eq!(k[1].model, Some(ModelRef::new("or2", "m2")));
    assert_eq!(k[1].task.as_ref().unwrap().target, "Hikari · M2");
    assert_eq!(h.threads.threads().len(), 1);
    assert!(h.tool_output(&parent, 1).contains("Did 1."));
    assert_eq!(h.line_text(1), "Hi");
    assert_eq!(h.line_text(3), "Hey");

    let st = h.api_state.lock().unwrap();
    assert_eq!(st.review_changes.len(), 2);
    assert_eq!(st.review_changes[0].caller, "Part 1");
    assert_eq!(st.review_changes[0].name, "Shortened 1");
    assert_eq!(st.review_changes[1].caller, "Part 3");
    assert_eq!(st.review_changes[1].name, "Shortened 3");
    let parent_turn = st.review_turns[0].id;
    let c1_turn = st
        .review_turns
        .iter()
        .find(|t| t.id == st.review_changes[0].turn_id)
        .unwrap();
    let c2_turn = st
        .review_turns
        .iter()
        .find(|t| t.id == st.review_changes[1].turn_id)
        .unwrap();
    assert_eq!(c1_turn.parent_turn, parent_turn);
    assert_eq!(c2_turn.parent_turn, parent_turn);
}

#[test]
fn child_reads_parents_project_skills_with_same_grant() {
    let h = TaskHarness::new("child-skills");
    let show = h.dir.join("show");
    fs::create_dir_all(show.join(".hikari/skills/honorifics")).unwrap();
    fs::write(
        show.join(".hikari/skills/honorifics/SKILL.md"),
        "---\nname: honorifics\ndescription: Honorifics.\n---\n",
    )
    .unwrap();
    *h.project.lock().unwrap() = show.to_string_lossy().into_owned();
    let parent = h.with_mode(AgentMode::FullAccess);
    h.project.lock().unwrap().clear();

    let child = json!({ "calls": [op_call("skills.list", json!({}))], "say": "Checked" });
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(
                    child,
                    scope_of(h.document, &[1]),
                    json!({ "title": "Skills" }),
                ),
                task_call("_hikari/task.wait", "t1", json!({ "timeoutMs": 20_000 })),
            ],
            Value::Null,
        ),
    );
    assert!(h.idle(&parent));
    let kids = h.kids(&parent);
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].project, show.to_string_lossy());
    assert!(h.tool_output(&kids[0].id, 0).contains("honorifics"));
}

#[test]
fn declining_estimate_refuses_third_child_and_rest_of_turn() {
    let h = TaskHarness::new("decline-estimate");
    let parent = h.with_mode(AgentMode::FullAccess);
    let calls: Vec<Value> = [1, 2, 3]
        .into_iter()
        .map(|line| delegate(json!("ok"), scope_of(h.document, &[line]), Value::Null))
        .collect();
    h.threads.send(&parent, script(calls, Value::Null));
    assert!(wait_for(|| !h.items(&parent, "estimate").is_empty()));
    let est_ask = h.items(&parent, "estimate")[0]
        .get("ask")
        .and_then(Value::as_u64)
        .unwrap();
    h.threads.answer(est_ask, AgentAnswer::Deny, "");
    assert!(wait_for(|| {
        let tools = h.items(&parent, "tool");
        tools.len() == 3 && string_at(&tools[2], "status") != "running"
    }));
    assert!(h.tool_output(&parent, 2).contains("declined"));
    assert_eq!(
        string_at(&h.items(&parent, "estimate")[0], "status"),
        "declined"
    );
    assert_eq!(h.kids(&parent).len(), 2);
}

#[test]
fn childs_question_is_users_and_judge_sees_roots_messages_and_brief() {
    let h = TaskHarness::new("child-judge");
    let parent = h.with_mode(AgentMode::Auto);
    let child = json!({ "calls": [set_line(h.revision(), 1, "Hi", "Fix")] });
    h.threads.send(
        &parent,
        script(
            vec![delegate(
                child,
                scope_of(h.document, &[1]),
                json!({ "mode": "manual" }),
            )],
            Value::Null,
        ),
    );
    assert!(wait_for(|| !h.threads.asks().is_empty()));
    let asks = h.threads.asks();
    let (&ask_id, ask) = asks.iter().next().unwrap();
    let kids = h.kids(&parent);
    assert_eq!(kids.len(), 1);
    assert_eq!(ask.thread, kids[0].id);
    assert_eq!(ask.kind, Decision::Propose);
    h.threads.answer(ask_id, AgentAnswer::AllowOnce, "");
    assert!(wait_for(|| {
        h.kids(&parent)[0].task.as_ref().unwrap().status == TaskStatus::Done
    }));

    let judged = h.with_mode(AgentMode::Auto);
    let reads = json!({
        "calls": [
            op_call("lines.list", json!({})),
            set_line(h.revision(), 1, "Yo", "Fix")
        ]
    });
    h.threads.send(
        &judged,
        script(
            vec![delegate(
                reads,
                scope_of(h.document, &[1]),
                json!({ "title": "Judged" }),
            )],
            Value::Null,
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&judged);
        k.len() == 1 && k[0].task.as_ref().unwrap().status != TaskStatus::Running
    }));
    let completes = h.received_as("_hikari/complete");
    let sent = serde_json::to_string(completes.last().unwrap()).unwrap();
    assert!(sent.contains("Another AI agent wrote its task"));
    assert!(sent.contains("_hikari/task.request"));
    assert!(!sent.contains("General Kenobi"));
}

#[test]
fn children_cost_counts_in_parents_meter_and_cap_and_crash_interrupts_them() {
    let h = TaskHarness::new("child-cost-crash");
    h.defaults.lock().unwrap().thread_cap = 1.0;
    let parent = h.with_mode(AgentMode::FullAccess);
    let costly = json!({
        "calls": [],
        "hang": true,
        "usage": { "inputTokens": 1, "reportedCost": 1.5 }
    });
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(costly, scope_of(h.document, &[1]), Value::Null),
                delegate(hang_script(), scope_of(h.document, &[2]), Value::Null),
            ],
            json!({ "hang": true }),
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&parent);
        k.len() == 1 && k[0].task.as_ref().unwrap().status == TaskStatus::Stopped
    }));
    assert!(h.idle(&parent));
    assert!((h.threads.thread(&parent).unwrap().cost - 1.5).abs() < 1e-9);
    assert_eq!(h.kids(&parent)[0].task.as_ref().unwrap().stopped_for, "cap");
    assert_eq!(h.notice(&parent), "cap");
    assert!(h.tool_output(&parent, 1).contains("cost_cap"));
    assert!((h.threads.spent_today() - 1.5).abs() < 1e-9);

    h.defaults.lock().unwrap().thread_cap = 0.0;
    let other = h.with_mode(AgentMode::FullAccess);
    let marker = h.dir.join("crashed.marker");
    let crash = json!({ "crashUnless": marker.to_string_lossy() });
    h.threads.send(
        &other,
        script(
            vec![
                delegate(hang_script(), scope_of(h.document, &[1]), Value::Null),
                delegate(crash, scope_of(h.document, &[3]), Value::Null),
            ],
            json!({ "hang": true }),
        ),
    );
    assert!(wait_for(|| {
        let k = h.kids(&other);
        k.len() == 2
            && k.iter()
                .all(|c| c.task.as_ref().unwrap().status == TaskStatus::Interrupted)
    }));
    assert!(h.idle(&other));
    assert_eq!(h.notice(&other), "lost");
    assert!(!h.threads.running(&h.kids(&other)[0].id));
}

fn worker_turn(worker: &str, prompt: &Value, lines: &[i64]) -> Value {
    json!({
        "method": "_hikari/swarm.turn",
        "params": {
            "swarmId": "s1",
            "worker": worker,
            "role": "Translator",
            "prompt": prompt.to_string(),
            "model": { "providerId": "or2", "model": "m2" },
            "mode": "fullAccess",
            "scope": { "kind": "lineField", "document": 1, "lines": lines, "fields": ["text"] },
        }
    })
}

#[test]
fn a_worker_edits_only_its_lease_and_its_next_turn_goes_on_in_the_same_thread() {
    let h = TaskHarness::new("swarm-lease");
    let parent = h.with_mode(AgentMode::FullAccess);
    let r = h.revision();
    let untouched = h.line_text(3);
    let first = json!({
        "calls": [set_line(r, 1, "Hi", "Mine"), set_line(r + 1, 3, "Hey", "Not mine")],
        "say": "Did 1.",
        "usage": { "inputTokens": 1_000_000, "outputTokens": 0 },
    });
    let second = json!({ "calls": [], "say": "Again." });
    h.threads.send(
        &parent,
        script(
            vec![
                worker_turn("tl", &first, &[1]),
                worker_turn("tl", &second, &[1]),
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(
        || h.items(&parent, "tool").len() == 2 || h.kids(&parent).len() == 1
    ));
    assert!(h.idle(&parent));

    let kids = h.kids(&parent);
    assert_eq!(kids.len(), 1);
    let answers: Vec<Value> = (0..2)
        .map(|i| serde_json::from_str(&h.tool_output(&parent, i)).unwrap())
        .collect();
    assert_eq!(answers[0]["text"], "Did 1.");
    assert_eq!(answers[0]["usage"]["inputTokens"], 1_000_000);
    assert_eq!(answers[0]["costUsd"], 1.0);
    assert_eq!(answers[1]["text"], "Again.");
    assert_eq!(answers[1]["costUsd"], 0.0);
    assert_eq!(answers[1]["childSessionId"], json!(kids[0].id));
    assert_eq!(h.line_text(1), "Hi");
    assert_eq!(h.line_text(3), untouched);
}

#[test]
fn a_worker_cannot_overlap_a_running_lease_or_outrank_its_coordinator() {
    let h = TaskHarness::new("swarm-limits");
    let parent = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &parent,
        script(
            vec![
                delegate(hang_script(), scope_of(h.document, &[1]), json!({})),
                worker_turn("overlaps", &json!("Hi"), &[1, 2]),
                worker_turn("outranks", &json!("Hi"), &[3]),
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(|| h.kids(&parent).len() == 2));
    assert!(h.idle(&parent));
    assert!(h.tool_output(&parent, 1).contains("overlaps"));
    let worker = h.kids(&parent).remove(1);
    assert_eq!(worker.title, "outranks");
    assert_eq!(worker.mode, AgentMode::Manual);
}

#[test]
fn stopping_the_coordinator_stops_its_running_worker() {
    let h = TaskHarness::new("swarm-stop");
    let parent = h.with_mode(AgentMode::FullAccess);
    h.threads.send(
        &parent,
        script(vec![worker_turn("tl", &hang_script(), &[1])], Value::Null),
    );
    assert!(wait_for(|| {
        h.kids(&parent)
            .first()
            .is_some_and(|kid| h.threads.running(&kid.id))
    }));
    h.threads.stop(&parent);
    assert!(h.idle(&parent));
    let kid = h.kids(&parent).remove(0);
    assert!(h.idle(&kid.id));
    let task = h.threads.thread(&kid.id).unwrap().task.unwrap();
    assert_eq!(task.status, TaskStatus::Stopped);
    assert_eq!(task.stopped_for, "parent");
}

#[test]
fn stopping_the_only_worker_on_the_estimate_card_withdraws_the_card() {
    let h = TaskHarness::new("swarm-estimate");
    let parent = h.with_mode(AgentMode::FullAccess);
    let mut third = worker_turn("third", &json!("Hi"), &[3]);
    third["params"]["queued"] = json!([{
        "worker": "fourth",
        "prompt": "Hi",
        "model": { "providerId": "or2", "model": "m2" },
        "scope": { "kind": "readOnly" },
    }]);
    h.threads.send(
        &parent,
        script(
            vec![
                worker_turn("first", &json!("Hi"), &[1]),
                worker_turn("second", &json!("Hi"), &[2]),
                third,
            ],
            Value::Null,
        ),
    );
    assert!(wait_for(|| !h.items(&parent, "estimate").is_empty()));
    assert_eq!(h.items(&parent, "estimate")[0]["children"], 4);

    let stopper = json!({
        "method": "_hikari/swarm.turn_stop",
        "params": { "sessionId": parent, "swarmId": "s1", "worker": "third" }
    });
    let other = h.with_mode(AgentMode::FullAccess);
    h.threads.send(&other, script(vec![stopper], Value::Null));
    assert!(h.idle(&parent));
    assert_eq!(h.items(&parent, "estimate")[0]["status"], "withdrawn");
    assert_eq!(h.kids(&parent).len(), 2);
}

#[test]
fn an_approved_card_covers_its_queued_workers_in_later_coordinator_turns() {
    let h = TaskHarness::new("swarm-approved");
    let parent = h.with_mode(AgentMode::FullAccess);
    let listed = |worker: &str| {
        json!({
            "worker": worker,
            "prompt": "Hi",
            "model": { "providerId": "or2", "model": "m2" },
            "scope": { "kind": "readOnly" },
        })
    };
    let mut third = worker_turn("w3", &json!("Hi"), &[3]);
    third["params"]["queued"] = json!([listed("w4"), listed("w5"), listed("w6")]);
    let mut first_turn = vec![
        worker_turn("w1", &json!("Hi"), &[1]),
        worker_turn("w2", &json!("Hi"), &[2]),
    ];
    first_turn.push(third);
    h.threads.send(&parent, script(first_turn, Value::Null));
    assert!(wait_for(|| !h.items(&parent, "estimate").is_empty()));
    let card = &h.items(&parent, "estimate")[0];
    assert_eq!(card["children"], 6);
    h.threads
        .answer(card["ask"].as_u64().unwrap(), AgentAnswer::AllowOnce, "");
    assert!(h.idle(&parent));

    let later = ["w4", "w5", "w6"].map(|name| worker_turn(name, &json!("Hi"), &[1]));
    h.threads.send(&parent, script(later.to_vec(), Value::Null));
    assert!(wait_for(|| h.kids(&parent).len() == 6));
    assert!(h.idle(&parent));
    assert_eq!(h.items(&parent, "estimate").len(), 1);
}

#[test]
fn a_swarm_report_reaches_the_coordinator_as_a_turn_of_its_own() {
    let h = TaskHarness::new("swarm-report");
    let parent = h.with_mode(AgentMode::FullAccess);
    let report = json!({
        "method": "_hikari/swarm.report",
        "params": { "text": "#4 tl: Line 9 needs a decision." }
    });
    h.threads.send(&parent, script(vec![report], Value::Null));
    assert!(wait_for(|| {
        h.received_as("session/prompt").len() == 2 && !h.threads.running(&parent)
    }));
    let woken = h.received_as("session/prompt").remove(1);
    assert!(
        woken
            .to_string()
            .contains("#4 tl: Line 9 needs a decision.")
    );
}
