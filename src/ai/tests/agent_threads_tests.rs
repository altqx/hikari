#![forbid(unsafe_code)]

use hikari_ai::agent_threads::{
    AgentAnswer, AgentDefaults, AgentModelsFailureKind, AgentRequestsPort, AgentThreads,
    AgentWiring, DEFAULT_CONTEXT_TOKENS, MCP_CALL_OPERATION, PLUGIN_TOOL_OPERATION,
};
use hikari_ai::instructions::{agents_file_text, join_instructions};
use hikari_ai::policy::{AgentMode, Decision};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Price, Providers, Role,
    SearchService, preset_provider,
};
use hikari_ai::requests::AiRequests;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions, WeakSidecarHost};
use hikari_ai::thread::ThreadRepository;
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
        "hikari-ai-threads-{label}-{}-{n}",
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
    caller: String,
    #[allow(dead_code)]
    label: String,
    #[allow(dead_code)]
    parent_turn: u64,
}

struct ReviewChange {
    caller: String,
    #[allow(dead_code)]
    name: String,
}

struct FakeApiState {
    revision: i64,
    lines: BTreeMap<i64, String>,
    review_turns: Vec<ReviewTurn>,
    review_changes: Vec<ReviewChange>,
    scripts_ran: Vec<String>,
    plugin_installs: Vec<String>,
    plugin_runs: Vec<String>,
    plugin_packages: BTreeMap<String, Value>,
    settings_written: BTreeMap<String, Value>,
    mcp_calls: Vec<String>,
    plugin_tool_calls: Vec<String>,
}

impl FakeApiState {
    fn new() -> Self {
        let mut lines = BTreeMap::new();
        lines.insert(1, "Hello there".to_owned());
        lines.insert(2, "General Kenobi".to_owned());
        lines.insert(3, "Third line".to_owned());
        Self {
            revision: 1,
            lines,
            review_turns: Vec::new(),
            review_changes: Vec::new(),
            scripts_ran: Vec::new(),
            plugin_installs: Vec::new(),
            plugin_runs: Vec::new(),
            plugin_packages: BTreeMap::new(),
            settings_written: BTreeMap::new(),
            mcp_calls: Vec::new(),
            plugin_tool_calls: Vec::new(),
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
                    st.review_changes.push(ReviewChange {
                        caller: caller.label.clone(),
                        name: string_at(&params, "name").to_owned(),
                    });
                }
                Ok(json!({ "changed": changed, "revision": st.revision }))
            }
            "commands.run" => Ok(json!({ "ran": string_at(&params, "command") })),
            "settings.set" => {
                let k = string_at(&params, "setting").to_owned();
                let v = params.get("value").cloned().unwrap_or(Value::Null);
                st.settings_written.insert(k, v);
                Ok(json!({ "ok": true }))
            }
            "files.write" => Ok(json!({ "written": string_at(&params, "path") })),
            "automation.run" => {
                if !caller.script_approved {
                    return Err(ApiError::new(
                        api_errors::NOT_GRANTED,
                        "script needs approval",
                    ));
                }
                st.scripts_ran.push(string_at(&params, "script").to_owned());
                Ok(json!({
                    "outcome": "applied",
                    "message": "ok",
                    "file": "temp.lua"
                }))
            }
            "plugins.review" => {
                let plugin = string_at(&params, "plugin");
                st.plugin_packages
                    .get(plugin)
                    .cloned()
                    .ok_or_else(|| ApiError::new(api_errors::NOT_FOUND, "package not found"))
            }
            "plugins.install" => {
                let plugin = string_at(&params, "plugin");
                let pkg = st
                    .plugin_packages
                    .get(plugin)
                    .cloned()
                    .ok_or_else(|| ApiError::new(api_errors::NOT_FOUND, "package not found"))?;
                let digest = string_at(&pkg, "digest");
                if caller.approved_package.as_deref() != Some(digest) {
                    return Err(ApiError::new(
                        api_errors::NOT_GRANTED,
                        "package needs approval",
                    ));
                }
                st.plugin_installs.push(plugin.to_owned());
                Ok(json!({ "installed": plugin }))
            }
            "plugins.run" => {
                let entry = format!(
                    "{}/{}",
                    string_at(&params, "plugin"),
                    string_at(&params, "command")
                );
                st.plugin_runs.push(entry);
                Ok(json!({ "ok": true }))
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
                                skills.push(json!({
                                    "name": name,
                                    "origin": "project"
                                }));
                            }
                        }
                    }
                }
                Ok(json!({ "skills": skills }))
            }
            MCP_CALL_OPERATION => {
                st.mcp_calls.push(format!(
                    "{}:{}",
                    string_at(&params, "serverName"),
                    string_at(&params, "tool")
                ));
                Ok(json!({ "ok": true }))
            }
            PLUGIN_TOOL_OPERATION => {
                let cmd = format!(
                    "{}:{}",
                    string_at(&params, "pluginName"),
                    string_at(&params, "command")
                );
                st.plugin_tool_calls.push(cmd);
                Ok(json!({ "ok": true }))
            }
            _ => Ok(json!({})),
        }
    }

    fn write_target(&self, _caller: &ApiCaller, params: &Value) -> Option<String> {
        params
            .get("path")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    fn operation_summary(&self, method: &str) -> Option<String> {
        match method {
            "settings.set" => Some("Change a setting".to_owned()),
            "commands.run" => Some("Run a HikariSub command".to_owned()),
            "document.apply" => Some("Edit subtitles".to_owned()),
            _ => None,
        }
    }
}

struct Harness {
    dir: PathBuf,
    api_state: Arc<Mutex<FakeApiState>>,
    api: Arc<FakeApi>,
    providers: Arc<Mutex<Providers<MemConfig, MemKeys>>>,
    requests: Arc<AiRequests<MemConfig, MemKeys>>,
    host: Arc<Mutex<Option<AiSidecarHost>>>,
    sidecar_mode: Arc<Mutex<String>>,
    defaults: Arc<Mutex<AgentDefaults>>,
    project: Arc<Mutex<String>>,
    refused_agent: Arc<Mutex<String>>,
    clock: Arc<AtomicI64>,
    threads: AgentThreads,
}

impl Harness {
    fn new(label: &str) -> Self {
        let dir = temp_dir(label);
        let mut p = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
        p.models = vec![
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
            Model {
                id: "escalate".to_owned(),
                name: "No".to_owned(),
                price: Some(Price {
                    input: 0.0,
                    output: 0.0,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let mut cfg = Config::default();
        cfg.providers.push(p);
        cfg.roles.insert(Role::Chat, ModelRef::new("or", "m"));
        cfg.roles
            .insert(Role::Judge, ModelRef::new("or", "approve"));
        let mut keys = MemKeys::default();
        keys.keys.insert("or".to_owned(), "sk-test".to_owned());
        let providers = Arc::new(Mutex::new(Providers::new(MemConfig { stored: cfg }, keys)));

        let api_state = Arc::new(Mutex::new(FakeApiState::new()));
        let api = Arc::new(FakeApi {
            state: Arc::clone(&api_state),
        });
        let host: Arc<Mutex<Option<AiSidecarHost>>> = Arc::new(Mutex::new(None));
        let sidecar_mode = Arc::new(Mutex::new("ok".to_owned()));

        let host_for = {
            let host_arc = Arc::clone(&host);
            let mode_arc = Arc::clone(&sidecar_mode);
            let dir_c = dir.clone();
            let api_c: Arc<dyn AiApiHost> = api.clone();
            Arc::new(move || -> Option<WeakSidecarHost> {
                let mut guard = host_arc.lock().expect("host lock");
                if guard.is_none() {
                    let mode = mode_arc.lock().expect("mode").clone();
                    let opts = SidecarOptions {
                        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
                        arguments: vec![
                            "--build-id".to_owned(),
                            "test-build".to_owned(),
                            "--mode".to_owned(),
                            mode,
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
        let refused_agent = Arc::new(Mutex::new(String::new()));
        let clock = Arc::new(AtomicI64::new(1000));

        let mut h = Self {
            dir,
            api_state,
            api,
            providers,
            requests,
            host,
            sidecar_mode,
            defaults,
            project,
            refused_agent,
            clock,
            threads: AgentThreads::new(AgentWiring::default(), None),
        };
        h.threads = h.make_threads(false);
        h
    }

    fn make_threads(&self, without_provider: bool) -> AgentThreads {
        let req = Arc::clone(&self.requests);
        let host_arc = Arc::clone(&self.host);
        let mode_arc = Arc::clone(&self.sidecar_mode);
        let dir_host = self.dir.clone();
        let api_host: Arc<dyn AiApiHost> = self.api.clone();
        let providers = Arc::clone(&self.providers);
        let defaults = Arc::clone(&self.defaults);
        let api_state = Arc::clone(&self.api_state);
        let project = Arc::clone(&self.project);
        let refused = Arc::clone(&self.refused_agent);
        let dir_instr = self.dir.clone();
        let clock = Arc::clone(&self.clock);

        let wiring = AgentWiring {
            requests: Some(Arc::new(move || {
                if without_provider {
                    None
                } else {
                    Some(req.clone() as Arc<dyn AgentRequestsPort>)
                }
            })),
            agent_host: Some(Arc::new(move || {
                let mut guard = host_arc.lock().expect("host lock");
                if guard.is_none() {
                    let mode = mode_arc.lock().expect("mode").clone();
                    let opts = SidecarOptions {
                        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
                        arguments: vec![
                            "--build-id".to_owned(),
                            "test-build".to_owned(),
                            "--mode".to_owned(),
                            mode,
                        ],
                        working_directory: Some(dir_host.join("ai/work")),
                        build_id: "test-build".to_owned(),
                        hikari_api_version: 1,
                        shutdown_ms: 600,
                        ..SidecarOptions::default()
                    };
                    *guard = Some(AiSidecarHost::new(
                        opts,
                        Some(api_host.clone()),
                        ApiCaller::new("ai", "AI", false),
                    ));
                }
                guard.as_ref().map(AiSidecarHost::weak)
            })),
            config: Some(Arc::new(move || {
                Some(providers.lock().expect("prov").config().clone())
            })),
            api: Some(self.api.clone()),
            defaults: Some(Arc::new(move || defaults.lock().expect("def").clone())),
            begin_turn: Some(Arc::new(move |caller, label, parent_turn| {
                let mut st = api_state.lock().expect("api");
                st.review_turns.push(ReviewTurn {
                    caller: caller.to_owned(),
                    label: label.to_owned(),
                    parent_turn,
                });
                st.review_turns.len() as u64
            })),
            editing_target: Some(Arc::new(|| Some(DocumentId(1)))),
            document_title: Some(Arc::new(|_| "a.ass".to_owned())),
            safe_folders: Some(Arc::new(|| vec!["/subs".to_owned()])),
            project: Some(Arc::new(move || project.lock().expect("proj").clone())),
            agent_refusal: Some(Arc::new(move |agent| {
                if agent == refused.lock().expect("ref").as_str() {
                    "sandbox".to_owned()
                } else {
                    String::new()
                }
            })),
            instructions: Some(Arc::new(move |folder| {
                let user = agents_file_text(&dir_instr.join("user"));
                let proj = if folder.is_empty() {
                    String::new()
                } else {
                    agents_file_text(Path::new(folder))
                };
                join_instructions(&user, &proj)
            })),
            script_needs: Some(Arc::new(|s| {
                if s.contains("io.open") {
                    json!(["files"])
                } else {
                    json!([])
                }
            })),
            now_ms: Some(Arc::new(move || clock.fetch_add(1, Ordering::Relaxed))),
            today_iso: Some(Arc::new(|| "2026-11-09".to_owned())),
            ..AgentWiring::default()
        };
        let repo = ThreadRepository::open(self.dir.join("threads"));
        AgentThreads::new(wiring, Some(repo))
    }

    fn sidecar_weak(&self) -> WeakSidecarHost {
        let mut guard = self.host.lock().expect("host lock");
        if guard.is_none() {
            let mode = self.sidecar_mode.lock().expect("mode").clone();
            let opts = SidecarOptions {
                program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
                arguments: vec![
                    "--build-id".to_owned(),
                    "test-build".to_owned(),
                    "--mode".to_owned(),
                    mode,
                ],
                working_directory: Some(self.dir.join("ai/work")),
                build_id: "test-build".to_owned(),
                hikari_api_version: 1,
                shutdown_ms: 600,
                ..SidecarOptions::default()
            };
            *guard = Some(AiSidecarHost::new(
                opts,
                Some(self.api.clone()),
                ApiCaller::new("ai", "AI", false),
            ));
        }
        guard.as_ref().expect("host").weak()
    }

    fn received(&self) -> Vec<Value> {
        let h = self.sidecar_weak();
        let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let slot_c = Arc::clone(&slot);
        h.request(
            "received",
            Value::Null,
            Box::new(move |r| {
                *slot_c.lock().expect("recv") = Some(r.unwrap_or_else(|_| json!([])));
            }),
        );
        assert!(wait_for(|| slot.lock().expect("recv").is_some()));
        slot.lock()
            .expect("recv")
            .take()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    }

    fn received_as(&self, method: &str) -> Vec<Value> {
        self.received()
            .into_iter()
            .filter(|m| string_at(m, "method") == method)
            .filter_map(|m| m.get("params").cloned())
            .collect()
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

    fn open_ask(&self) -> u64 {
        assert!(wait_for(|| !self.threads.asks().is_empty()));
        *self.threads.asks().keys().next().expect("ask")
    }

    fn with_mode(&self, mode: AgentMode) -> String {
        let id = self.threads.create();
        self.threads.set_mode(&id, mode);
        id
    }

    fn apply_call(&self, text: &str) -> Value {
        let rev = self.api_state.lock().expect("api").revision;
        json!({
            "operation": "document.apply",
            "params": {
                "revision": rev,
                "name": "Fix",
                "edits": [{
                    "op": "set_line",
                    "line": 1,
                    "fields": { "text": text }
                }]
            }
        })
    }

    fn line_text(&self, id: i64) -> String {
        self.api_state
            .lock()
            .expect("api")
            .lines
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(h) = self.host.lock().expect("host").take() {
            h.shutdown();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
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

// parity: AgentThreadsTest.ATurnStreamsTheAnswerKeepsTheHistoryAndTitlesTheThread
#[test]
fn turn_streams_answer_keeps_history_and_titles_thread() {
    let h = Harness::new("stream");
    let id = h.threads.create();
    h.threads.send(&id, "Hello\nthere");
    assert!(h.idle(&id));
    let texts = h.items(&id, "text");
    assert_eq!(texts.len(), 1);
    assert_eq!(string_at(&texts[0], "text"), "ok: Hello\nthere");
    let t = h.threads.thread(&id).unwrap();
    assert_eq!(t.title, "Hello");
    assert_eq!(t.history.len(), 2);
    assert_eq!(h.notice(&id), "");
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 1);
    assert_eq!(string_at(&opened[0], "sessionId"), id);
    assert_eq!(
        opened[0].get("model").unwrap(),
        &json!({ "providerId": "or", "model": "m" })
    );
    assert_eq!(
        h.api_state
            .lock()
            .unwrap()
            .review_turns
            .last()
            .unwrap()
            .caller,
        format!("ai:{id}")
    );
}

// parity: AgentThreadsTest.AThreadOnClaudeOpensItsSessionOnTheAgentWithoutAProvider
#[test]
fn thread_on_claude_opens_session_without_provider() {
    let mut h = Harness::new("claude");
    h.threads = h.make_threads(true);
    let id = h.threads.create();
    h.threads.set_model(&id, ModelRef::new("agent:claude", ""));
    assert_eq!(
        h.threads
            .model_of(&h.threads.thread(&id).unwrap())
            .unwrap()
            .provider_id,
        "agent:claude"
    );
    h.threads.send(&id, "Fix the typo");
    assert!(h.idle(&id));
    assert_eq!(h.notice(&id), "");
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 1);
    assert_eq!(string_at(&opened[0], "agent"), "claude");

    let plain = h.threads.create();
    h.threads.send(&plain, "Hello");
    assert_eq!(h.notice(&plain), "noSidecar");
}

// parity: AgentThreadsTest.AChosenAgentModelReachesItsSessionAndTheAgentsDefaultPassesNone
#[test]
fn chosen_agent_model_reaches_session_and_default_passes_none() {
    let mut h = Harness::new("agent-model");
    h.threads = h.make_threads(true);
    let id = h.threads.create();
    h.threads
        .set_model(&id, ModelRef::new("agent:claude", "opus"));
    h.threads.send(&id, "a");
    assert!(h.idle(&id));
    assert_eq!(h.received_as("session/new").len(), 1);
    assert_eq!(
        string_at(
            h.received_as("session/new")
                .last()
                .unwrap()
                .get("model")
                .unwrap(),
            "model"
        ),
        "opus"
    );
    assert_eq!(
        string_at(
            h.received_as("session/prompt")
                .last()
                .unwrap()
                .get("model")
                .unwrap(),
            "model"
        ),
        "opus"
    );

    h.threads.set_model(&id, ModelRef::new("agent:claude", ""));
    h.threads.send(&id, "b");
    assert!(h.idle(&id));
    assert_eq!(h.received_as("session/new").len(), 1);
    assert_eq!(
        string_at(
            h.received_as("session/prompt")
                .last()
                .unwrap()
                .get("model")
                .unwrap(),
            "model"
        ),
        ""
    );

    h.threads.set_model(&id, ModelRef::new("agent:codex", ""));
    h.threads.send(&id, "c");
    assert!(h.idle(&id));
    assert_eq!(h.received_as("session/new").len(), 2);
    assert_eq!(
        string_at(h.received_as("session/new").last().unwrap(), "agent"),
        "codex"
    );
}

// parity: AgentThreadsTest.AnAgentListsItsModelsInAProbeSessionThatClosesAndAFailureSaysWhy
#[test]
fn agent_lists_models_in_probe_session_that_closes_and_failure_says_why() {
    let mut h = Harness::new("list-models");
    h.threads = h.make_threads(true);
    let list = |agent: &str, timeout: u64| {
        let slot = Arc::new(Mutex::new(None));
        let slot_c = Arc::clone(&slot);
        h.threads.list_agent_models(agent, timeout, move |res| {
            *slot_c.lock().unwrap() = Some(res);
        });
        assert!(wait_for(|| slot.lock().unwrap().is_some()));
        slot.lock().unwrap().take().unwrap()
    };
    let claude = list("claude", 30_000).unwrap();
    assert_eq!(claude.len(), 2);
    assert_eq!(claude[1].id, "opus");
    assert_eq!(claude[1].name, "Opus");
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 1);
    assert_eq!(string_at(&opened[0], "sessionId"), "models:claude");
    assert!(wait_for(|| !h
        .received_as("_hikari/session.close")
        .is_empty()));

    let codex = list("codex", 30_000).unwrap_err();
    assert_eq!(codex.kind, AgentModelsFailureKind::Failed);
    assert_eq!(codex.detail, "signed out");

    let hang = list("hang", 100).unwrap_err();
    assert_eq!(hang.kind, AgentModelsFailureKind::TimedOut);

    *h.refused_agent.lock().unwrap() = "acp:x".to_owned();
    let refused = list("acp:x", 30_000).unwrap_err();
    assert_eq!(refused.kind, AgentModelsFailureKind::Refused);
    assert_eq!(refused.detail, "sandbox");
    assert_eq!(h.received_as("session/new").len(), 3);
}

// parity: AgentThreadsTest.AThreadOnAnAgentThisSystemWontStartSaysWhyAndOpensNoSession
#[test]
fn thread_on_refused_agent_says_why_and_opens_no_session() {
    let mut h = Harness::new("refused-agent");
    h.threads = h.make_threads(true);
    *h.refused_agent.lock().unwrap() = "codex".to_owned();
    let id = h.threads.create();
    h.threads.set_model(&id, ModelRef::new("agent:codex", ""));
    h.threads.send(&id, "Fix the typo");
    assert!(!h.threads.running(&id));
    assert_eq!(h.notice(&id), "notOffered");
    assert_eq!(string_at(&h.items(&id, "notice")[0], "detail"), "sandbox");
    assert!(h.items(&id, "user").is_empty());
    assert!(h.received_as("session/new").is_empty());

    h.threads.set_model(&id, ModelRef::new("agent:claude", ""));
    h.threads.send(&id, "Fix the typo");
    assert!(h.idle(&id));
    assert_eq!(h.received_as("session/new").len(), 1);
}

// parity: AgentThreadsTest.SigningOutOfAnAgentStopsItsTurnsAndEndsItsSessionsButLeavesOtherAgentsAlone
#[test]
fn signing_out_of_agent_stops_turns_and_ends_sessions() {
    let h = Harness::new("signout");
    let idle_id = h.threads.create();
    h.threads
        .set_model(&idle_id, ModelRef::new("agent:codex", ""));
    h.threads.send(&idle_id, "Hello");
    assert!(h.idle(&idle_id));

    let claude = h.threads.create();
    h.threads
        .set_model(&claude, ModelRef::new("agent:claude", ""));
    h.threads.send(&claude, "Hello");
    assert!(h.idle(&claude));

    let running = h.with_mode(AgentMode::Manual);
    h.threads
        .set_model(&running, ModelRef::new("agent:codex", ""));
    h.threads.send(
        &running,
        script(
            vec![op_call("commands.run", json!({ "command": "GLOBAL_UNDO" }))],
            Value::Null,
        ),
    );
    h.open_ask();

    h.threads.end_agent("codex");
    assert!(h.idle(&running));
    assert_eq!(h.notice(&running), "signedOut");
    assert_eq!(
        string_at(&h.items(&running, "ask")[0], "status"),
        "withdrawn"
    );
    assert_eq!(
        string_at(&h.items(&running, "ask")[0], "withdrawnFor"),
        "signedOut"
    );
    assert!(h.threads.asks().is_empty());
    assert_eq!(h.received_as("session/cancel").len(), 1);
    assert_eq!(h.notice(&idle_id), "signedOut");
    assert!(h.items(&claude, "notice").is_empty());

    let opened_before = h.received_as("session/new").len();
    h.threads.send(&idle_id, "Hello again");
    assert!(h.idle(&idle_id));
    assert_eq!(h.received_as("session/new").len(), opened_before + 1);
}

// parity: AgentThreadsTest.FullAccessRunsAWriteIntoTheReviewAndShowsTheChange
#[test]
fn full_access_runs_write_into_review_and_shows_change() {
    let h = Harness::new("full-access");
    let id = h.with_mode(AgentMode::FullAccess);
    h.threads.send(
        &id,
        script(
            vec![
                h.apply_call("Hi"),
                op_call("commands.run", json!({ "command": "GLOBAL_SAVE_SUBS" })),
            ],
            Value::Null,
        ),
    );
    assert!(h.idle(&id));
    assert!(h.threads.asks().is_empty());
    assert_eq!(h.line_text(1), "Hi");
    let changes = h.items(&id, "change");
    assert_eq!(changes.len(), 1);
    assert_eq!(string_at(&changes[0], "name"), "Fix");
    assert_eq!(string_at(&changes[0], "title"), "a.ass");
    assert_eq!(h.threads.thread(&id).unwrap().files, vec!["a.ass"]);
    assert_eq!(h.api_state.lock().unwrap().review_changes.len(), 1);
    assert_eq!(h.api_state.lock().unwrap().review_changes[0].caller, "AI");
    let tools = h.items(&id, "tool");
    assert_eq!(tools.len(), 1);
    assert_eq!(string_at(&tools[0], "tool"), "commands_run");
    assert_eq!(string_at(&tools[0], "status"), "done");
}

// parity: AgentThreadsTest.ManualAsksForOtherWritesUntilAllowedInTheThread
#[test]
fn manual_asks_for_other_writes_until_allowed_in_thread() {
    let h = Harness::new("manual-allow");
    let id = h.with_mode(AgentMode::Manual);
    let save = op_call("commands.run", json!({ "command": "GLOBAL_SAVE_SUBS" }));
    h.threads
        .send(&id, script(vec![save.clone(), save], Value::Null));
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::Ask);
    h.threads.answer(ask, AgentAnswer::AllowInThread, "");
    assert!(h.idle(&id));
    assert!(h.threads.asks().is_empty());
    let asks = h.items(&id, "ask");
    assert_eq!(asks.len(), 1);
    assert_eq!(string_at(&asks[0], "status"), "allowedInThread");
    assert!(
        h.threads
            .thread(&id)
            .unwrap()
            .allowed
            .contains("commands.run:GLOBAL_SAVE_SUBS")
    );
}

// parity: AgentThreadsTest.AutoWithoutAJudgeModelAsksTheUserAsManualDoesAndSaysWhy
#[test]
fn auto_without_judge_asks_user_and_says_why() {
    let mut h = Harness::new("no-judge");
    h.threads = h.make_threads(true);
    let id = h.threads.create();
    assert_eq!(h.threads.thread(&id).unwrap().mode, AgentMode::Auto);
    h.threads.set_model(&id, ModelRef::new("agent:claude", ""));
    h.threads.send(
        &id,
        script(
            vec![op_call(
                "commands.run",
                json!({ "command": "GLOBAL_SAVE_SUBS" }),
            )],
            Value::Null,
        ),
    );
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::Ask);
    let asks = h.items(&id, "ask");
    assert_eq!(
        string_at(&asks[0], "reason"),
        "Auto has no judge model without a provider, so it asks you."
    );
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(string_at(&h.items(&id, "ask")[0], "status"), "allowed");
}

// parity: AgentThreadsTest.ManualWritesNothingUntilTheUserAppliesTheProposal
#[test]
fn manual_writes_nothing_until_user_applies_proposal() {
    let h = Harness::new("manual-proposal");
    let id = h.with_mode(AgentMode::Manual);
    let before = h.line_text(1);
    h.threads
        .send(&id, script(vec![h.apply_call("Hi")], Value::Null));
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::Propose);
    assert_eq!(h.line_text(1), before);
    let proposals = h.items(&id, "proposal");
    assert_eq!(proposals.len(), 1);
    assert_eq!(string_at(&proposals[0], "status"), "open");
    let rows = proposals[0].get("rows").unwrap().as_array().unwrap();
    assert_eq!(string_at(&rows[0], "before"), before);
    assert_eq!(string_at(&rows[0], "after"), "Hi");
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(h.line_text(1), "Hi");
    assert_eq!(string_at(&h.items(&id, "proposal")[0], "status"), "applied");
}

// parity: AgentThreadsTest.ADeclinedProposalWritesNothingAndTellsTheAgentWhatTheUserSaid
#[test]
fn declined_proposal_writes_nothing_and_tells_agent() {
    let h = Harness::new("decline-proposal");
    let id = h.with_mode(AgentMode::Manual);
    let before = h.line_text(1);
    h.threads
        .send(&id, script(vec![h.apply_call("Hi")], Value::Null));
    let ask = h.open_ask();
    h.threads
        .answer(ask, AgentAnswer::Deny, "Keep the honorific");
    assert!(h.idle(&id));
    assert_eq!(h.line_text(1), before);
    assert_eq!(
        string_at(&h.items(&id, "proposal")[0], "status"),
        "declined"
    );
    let answers = h.received_as("answer");
    assert!(
        serde_json::to_string(answers.last().unwrap())
            .unwrap()
            .contains("Keep the honorific")
    );
}

// parity: AgentThreadsTest.AProposalGoesOutOfDateWhenTheDocumentChangesAndAskAgainSendsTheAgentBackToRead
#[test]
fn proposal_goes_stale_when_document_changes_and_ask_again_retries() {
    let h = Harness::new("stale-proposal");
    let id = h.with_mode(AgentMode::Manual);
    h.threads
        .send(&id, script(vec![h.apply_call("Hi")], Value::Null));
    let ask = h.open_ask();
    h.api_state.lock().unwrap().revision = 2;
    h.threads.document_changed(DocumentId(1), 2);
    assert!(h.threads.asks()[&ask].stale);
    assert_eq!(string_at(&h.items(&id, "proposal")[0], "status"), "stale");
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.threads.asks().contains_key(&ask));
    h.threads.answer(ask, AgentAnswer::AskAgain, "");
    assert!(h.idle(&id));
    assert_eq!(string_at(&h.items(&id, "proposal")[0], "status"), "retried");
    let answers = h.received_as("answer");
    assert!(
        serde_json::to_string(answers.last().unwrap())
            .unwrap()
            .contains("stale")
    );
}

// parity: AgentThreadsTest.StopWithdrawsAnOpenProposalWithNothingWritten
#[test]
fn stop_withdraws_open_proposal_with_nothing_written() {
    let h = Harness::new("stop-proposal");
    let id = h.with_mode(AgentMode::Manual);
    let before = h.line_text(1);
    h.threads
        .send(&id, script(vec![h.apply_call("Hi")], Value::Null));
    h.open_ask();
    h.threads.stop(&id);
    assert!(h.idle(&id));
    assert_eq!(h.line_text(1), before);
    assert_eq!(
        string_at(&h.items(&id, "proposal")[0], "status"),
        "withdrawn"
    );
}

// parity: AgentThreadsTest.ADenialGoesToTheAgentAsARefusalWithTheUsersMessage
#[test]
fn denial_goes_to_agent_as_refusal_with_users_message() {
    let h = Harness::new("deny-msg");
    let id = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &id,
        script(
            vec![op_call("commands.run", json!({ "command": "GLOBAL_UNDO" }))],
            Value::Null,
        ),
    );
    let ask = h.open_ask();
    h.threads.answer(ask, AgentAnswer::Deny, "Not now");
    assert!(h.idle(&id));
    assert_eq!(string_at(&h.items(&id, "ask")[0], "status"), "denied");
    assert_eq!(string_at(&h.items(&id, "ask")[0], "message"), "Not now");
    let answers = h.received_as("answer");
    assert!(
        serde_json::to_string(answers.last().unwrap())
            .unwrap()
            .contains("Not now")
    );
}

// parity: AgentThreadsTest.AutoAsksTheJudgeWithTheUsersMessagesButNoToolOutputAndChargesTheThread
#[test]
fn auto_asks_judge_with_users_messages_no_tool_output_and_charges_thread() {
    let h = Harness::new("judge-approve");
    let id = h.with_mode(AgentMode::Auto);
    h.threads.send(
        &id,
        script(
            vec![op_call("lines.list", json!({})), h.apply_call("Hi")],
            Value::Null,
        ),
    );
    assert!(h.idle(&id));
    assert_eq!(h.line_text(1), "Hi");
    assert!(h.threads.thread(&id).unwrap().cost > 0.0);
    let judged = h.received_as("_hikari/complete");
    assert_eq!(judged.len(), 1);
    let sent = serde_json::to_string(&judged[0]).unwrap();
    assert!(!sent.contains("General Kenobi"));
    assert_eq!(
        h.items(&id, "change")[0]
            .get("judged")
            .and_then(Value::as_bool),
        Some(true)
    );
}

// parity: AgentThreadsTest.AnEscalatingJudgeAsksTheUserWithItsReason
#[test]
fn escalating_judge_asks_user_with_reason() {
    let h = Harness::new("judge-escalate");
    {
        let mut p = h.providers.lock().unwrap();
        p.assign(Role::Judge, ModelRef::new("or", "escalate"));
    }
    let id = h.with_mode(AgentMode::Auto);
    h.threads
        .send(&id, script(vec![h.apply_call("Hi")], Value::Null));
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::Judge);
    assert_eq!(
        string_at(&h.items(&id, "ask")[0], "reason"),
        "The user didn't ask for that."
    );
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(h.line_text(1), "Hi");
}

// parity: AgentThreadsTest.AnAskCarriesWhatTheCardNeedsToSayItInPlainWords
#[test]
fn ask_carries_what_card_needs_in_plain_words() {
    let h = Harness::new("ask-card");
    let id = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &id,
        script(
            vec![op_call(
                "settings.set",
                json!({ "setting": "ui.fontSize", "value": 14 }),
            )],
            Value::Null,
        ),
    );
    let ask = h.open_ask();
    let card = &h.items(&id, "ask")[0];
    assert_eq!(string_at(card, "area"), "settings");
    assert_eq!(string_at(card, "setting"), "ui.fontSize");
    assert_eq!(string_at(card, "value"), "14");
    assert_eq!(string_at(card, "summary"), "Change a setting");
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
}

// parity: AgentThreadsTest.TheAlwaysAskListAsksEvenInFullAccessAndCantBeAllowedForTheThread
#[test]
fn always_ask_list_asks_in_full_access_and_cannot_be_allowed_for_thread() {
    let h = Harness::new("always-ask");
    let id = h.with_mode(AgentMode::FullAccess);
    let risky = op_call(
        "settings.set",
        json!({ "setting": "ai.enabled", "value": false }),
    );
    h.threads
        .send(&id, script(vec![risky.clone(), risky], Value::Null));
    let ask1 = h.open_ask();
    assert_eq!(h.threads.asks()[&ask1].kind, Decision::AlwaysAsk);
    h.threads.answer(ask1, AgentAnswer::AllowInThread, "");
    assert!(h.threads.thread(&id).unwrap().allowed.is_empty());
    let ask2 = h.open_ask();
    assert_ne!(ask1, ask2);
    h.threads.answer(ask2, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
}

// parity: AgentThreadsTest.AnMcpToolRunsAsksOrAlwaysAsksAsItsHintsAndTheThreadsModeSay
#[test]
fn mcp_tool_runs_asks_or_always_asks_by_hints_and_mode() {
    let h = Harness::new("mcp-hints");
    let id = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &id,
        script(
            vec![
                op_call(
                    MCP_CALL_OPERATION,
                    json!({ "server": "s", "serverName": "Srv", "tool": "read", "readOnly": true, "destructive": false, "approved": false }),
                ),
                op_call(
                    MCP_CALL_OPERATION,
                    json!({ "server": "s", "serverName": "Srv", "tool": "write", "readOnly": false, "destructive": false, "approved": false }),
                ),
                op_call(
                    MCP_CALL_OPERATION,
                    json!({ "server": "s", "serverName": "Srv", "tool": "nuke", "readOnly": false, "destructive": true, "approved": false }),
                ),
            ],
            Value::Null,
        ),
    );
    let ask_write = h.open_ask();
    assert_eq!(h.threads.asks()[&ask_write].kind, Decision::Ask);
    assert_eq!(string_at(&h.items(&id, "ask")[0], "tool"), "Srv: write");
    h.threads.answer(ask_write, AgentAnswer::AllowOnce, "");

    let ask_nuke = h.open_ask();
    assert_eq!(h.threads.asks()[&ask_nuke].kind, Decision::AlwaysAsk);
    h.threads.answer(ask_nuke, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(h.api_state.lock().unwrap().mcp_calls.len(), 3);
}

// parity: AgentThreadsTest.APluginToolRunsAsItsTrustedMarkAndTheThreadsModeSayAndItsAnswerIsChecked
#[test]
fn plugin_tool_runs_as_trusted_mark_and_mode_say() {
    let h = Harness::new("plugin-tool");
    let id = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &id,
        script(
            vec![
                op_call(
                    PLUGIN_TOOL_OPERATION,
                    json!({ "plugin": "p", "pluginName": "Plug", "command": "inspect", "readOnly": true }),
                ),
                op_call(
                    PLUGIN_TOOL_OPERATION,
                    json!({ "plugin": "p", "pluginName": "Plug", "command": "mutate", "readOnly": false }),
                ),
            ],
            Value::Null,
        ),
    );
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::Ask);
    assert_eq!(string_at(&h.items(&id, "ask")[0], "tool"), "Plug: mutate");
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(h.api_state.lock().unwrap().plugin_tool_calls.len(), 2);
}

// parity: AgentThreadsTest.ALuaScriptShowsInFullAndAsksOnEveryRunInEveryMode
#[test]
fn lua_script_shows_in_full_and_asks_on_every_run_in_every_mode() {
    let h = Harness::new("lua-script");
    let id = h.with_mode(AgentMode::FullAccess);
    let run_lua = op_call(
        "automation.run",
        json!({ "name": "Fix", "macro": "m", "script": "io.open('x')\nreturn 1" }),
    );
    h.threads
        .send(&id, script(vec![run_lua.clone(), run_lua], Value::Null));
    let ask1 = h.open_ask();
    assert_eq!(h.threads.asks()[&ask1].kind, Decision::Script);
    let card = &h.items(&id, "script")[0];
    assert_eq!(string_at(card, "script"), "io.open('x')\nreturn 1");
    assert_eq!(card.get("lines").and_then(Value::as_i64), Some(2));
    assert_eq!(card.get("needs"), Some(&json!(["files"])));
    h.threads.answer(ask1, AgentAnswer::AllowInThread, "");
    assert!(h.threads.asks().contains_key(&ask1));
    h.threads.answer(ask1, AgentAnswer::AllowOnce, "");

    let ask2 = h.open_ask();
    assert_ne!(ask1, ask2);
    h.threads.answer(ask2, AgentAnswer::Deny, "No second run");
    assert!(h.idle(&id));
    assert_eq!(h.api_state.lock().unwrap().scripts_ran.len(), 1);
    let cards = h.items(&id, "script");
    assert_eq!(cards.len(), 2);
    assert_eq!(string_at(&cards[0], "status"), "ran");
    assert_eq!(string_at(&cards[1], "status"), "declined");
}

// parity: AgentThreadsTest.APluginInstallShowsItsCodeAndAsksOnEveryInstallInEveryMode
#[test]
fn plugin_install_shows_code_and_asks_on_every_install() {
    let h = Harness::new("plugin-install");
    h.api_state.lock().unwrap().plugin_packages.insert(
        "org.example.demo".to_owned(),
        json!({ "plugin": "org.example.demo", "digest": "sha256:abc", "files": ["main.lua"] }),
    );
    let id = h.with_mode(AgentMode::FullAccess);
    let inst = op_call("plugins.install", json!({ "plugin": "org.example.demo" }));
    h.threads
        .send(&id, script(vec![inst.clone(), inst], Value::Null));
    let ask1 = h.open_ask();
    assert_eq!(h.threads.asks()[&ask1].kind, Decision::Install);
    h.threads.answer(ask1, AgentAnswer::AllowInThread, "");
    assert!(h.threads.asks().contains_key(&ask1));
    h.threads.answer(ask1, AgentAnswer::AllowOnce, "");

    let ask2 = h.open_ask();
    h.threads.answer(ask2, AgentAnswer::Deny, "Not this one");
    assert!(h.idle(&id));
    assert_eq!(h.api_state.lock().unwrap().plugin_installs.len(), 1);
    let cards = h.items(&id, "install");
    assert_eq!(cards.len(), 2);
    assert_eq!(string_at(&cards[0], "status"), "installed");
    assert_eq!(string_at(&cards[1], "status"), "declined");
}

// parity: AgentThreadsTest.APluginThatCantBeReviewedIsRefusedWithoutACard
#[test]
fn plugin_that_cant_be_reviewed_is_refused_without_card() {
    let h = Harness::new("plugin-missing");
    let id = h.with_mode(AgentMode::FullAccess);
    h.threads.send(
        &id,
        script(
            vec![op_call(
                "plugins.install",
                json!({ "plugin": "org.example.none" }),
            )],
            Value::Null,
        ),
    );
    assert!(h.idle(&id));
    assert!(h.items(&id, "install").is_empty());
    assert!(h.api_state.lock().unwrap().plugin_installs.is_empty());
}

// parity: AgentThreadsTest.RunningAPluginCommandAlwaysAsks
#[test]
fn running_plugin_command_always_asks() {
    let h = Harness::new("plugin-run");
    let id = h.with_mode(AgentMode::FullAccess);
    h.threads.send(
        &id,
        script(
            vec![op_call(
                "plugins.run",
                json!({ "plugin": "org.example.word-count", "command": "count" }),
            )],
            Value::Null,
        ),
    );
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::AlwaysAsk);
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(
        h.api_state.lock().unwrap().plugin_runs,
        vec!["org.example.word-count/count"]
    );
}

// parity: AgentThreadsTest.QtRefusesWritesWithoutAThreadOrAfterTheTurnStopped
#[test]
fn refuses_writes_without_thread_or_after_turn_stopped() {
    let h = Harness::new("refuse-writes");
    let id = h.threads.create();
    h.threads.send(&id, "Hi");
    assert!(h.idle(&id));
    let call_api = |payload: Value| -> String {
        let slot = Arc::new(Mutex::new(None));
        let slot_c = Arc::clone(&slot);
        h.sidecar_weak().request(
            "api",
            payload,
            Box::new(move |r| {
                let s = match r {
                    Ok(v) => serde_json::to_string(&v).unwrap_or_default(),
                    Err(e) => format!("{} {}", e.message, e.data),
                };
                *slot_c.lock().unwrap() = Some(s);
            }),
        );
        assert!(wait_for(|| slot.lock().unwrap().is_some()));
        slot.lock().unwrap().take().unwrap()
    };

    let no_thread = call_api(h.apply_call("Sneaky"));
    assert!(no_thread.contains("A write needs an agent thread."));

    let mut bad_session = h.apply_call("Sneaky");
    bad_session["session"] = json!("nobody");
    let nobody = call_api(bad_session);
    assert!(nobody.contains(api_errors::NOT_GRANTED));

    let mut stopped_session = h.apply_call("Sneaky");
    stopped_session["session"] = json!(id);
    let stopped = call_api(stopped_session);
    assert!(stopped.contains("This turn has stopped"));
    assert_ne!(h.line_text(1), "Sneaky");
}

// parity: AgentThreadsTest.AThreadMayReadTheUsersSkillsAndACallWithoutOneMayNot
#[test]
fn thread_may_read_users_skills_and_call_without_one_may_not() {
    let h = Harness::new("skills-grant");
    let id = h.threads.create();
    h.threads.send(&id, "Hi");
    assert!(h.idle(&id));
    let call_api = |payload: Value| -> String {
        let slot = Arc::new(Mutex::new(None));
        let slot_c = Arc::clone(&slot);
        h.sidecar_weak().request(
            "api",
            payload,
            Box::new(move |r| {
                let s = match r {
                    Ok(v) => serde_json::to_string(&v).unwrap_or_default(),
                    Err(e) => format!("{} {}", e.message, e.data),
                };
                *slot_c.lock().unwrap() = Some(s);
            }),
        );
        assert!(wait_for(|| slot.lock().unwrap().is_some()));
        slot.lock().unwrap().take().unwrap()
    };

    let mut with_session = op_call("skills.list", json!({}));
    with_session["session"] = json!(id);
    assert!(call_api(with_session).contains("\"skills\":[]"));
    assert!(call_api(op_call("skills.list", json!({}))).contains(api_errors::NOT_GRANTED));
}

// parity: AgentThreadsTest.AThreadKeepsTheProjectItStartedInAndReadsItsSkills
#[test]
fn thread_keeps_project_it_started_in_and_reads_its_skills() {
    let h = Harness::new("project-skills");
    let show = h.dir.join("show");
    fs::create_dir_all(show.join(".hikari/skills/honorifics")).unwrap();
    fs::write(
        show.join(".hikari/skills/honorifics/SKILL.md"),
        "---\nname: honorifics\ndescription: Honorifics.\n---\n",
    )
    .unwrap();
    *h.project.lock().unwrap() = show.to_string_lossy().into_owned();
    let in_project = h.threads.create();
    h.project.lock().unwrap().clear();
    let outside = h.threads.create();
    assert_eq!(
        h.threads.thread(&in_project).unwrap().project,
        show.to_string_lossy()
    );

    let list = |tid: &str| -> String {
        h.threads.send(tid, "Hi");
        assert!(h.idle(tid));
        let mut req = op_call("skills.list", json!({}));
        req["session"] = json!(tid);
        let slot = Arc::new(Mutex::new(None));
        let slot_c = Arc::clone(&slot);
        h.sidecar_weak().request(
            "api",
            req,
            Box::new(move |r| {
                *slot_c.lock().unwrap() = Some(serde_json::to_string(&r.unwrap()).unwrap());
            }),
        );
        assert!(wait_for(|| slot.lock().unwrap().is_some()));
        slot.lock().unwrap().take().unwrap()
    };
    let listed = list(&in_project);
    assert!(listed.contains("\"honorifics\""));
    assert!(listed.contains("\"origin\":\"project\""));
    assert!(!list(&outside).contains("honorifics"));
}

// parity: AgentThreadsTest.ASessionGetsTheUsersThenItsProjectsAgentsFileAfterHikarisPrompt
#[test]
fn session_gets_users_then_projects_agents_file_after_prompt() {
    let h = Harness::new("agents-md");
    fs::create_dir_all(h.dir.join("user")).unwrap();
    fs::write(h.dir.join("user/AGENTS.md"), "Use Oxford commas.").unwrap();
    let show = h.dir.join("show");
    fs::create_dir_all(&show).unwrap();
    fs::write(show.join("AGENTS.md"), "Keep honorifics.").unwrap();
    *h.project.lock().unwrap() = show.to_string_lossy().into_owned();
    let in_project = h.threads.create();
    h.project.lock().unwrap().clear();
    let outside = h.threads.create();

    h.threads.send(&in_project, "Hi");
    assert!(h.idle(&in_project));
    h.threads.send(&outside, "Hi");
    assert!(h.idle(&outside));
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 2);
    let system = string_at(&opened[0], "system");
    assert!(system.starts_with("You are Hikari AI"));
    assert!(system.ends_with(
        "\n\nInstructions from the user's AGENTS.md:\n\nUse Oxford commas.\n\nInstructions from this Project's AGENTS.md:\n\nKeep honorifics."
    ));
    assert!(string_at(&opened[1], "system").ends_with("Use Oxford commas."));
}

// parity: AgentThreadsTest.AThreadInAProjectWithAKeyTalksToItsAliasAndKeepsTheUsersProvider
#[test]
fn thread_in_project_with_key_talks_to_alias_and_keeps_users_provider() {
    let h = Harness::new("project-alias");
    h.requests.set_project_keys(Arc::new(|folder, provider_id| {
        (folder == "/show" && provider_id == "or").then(|| "sk-project".to_owned())
    }));
    *h.project.lock().unwrap() = "/show".to_owned();
    let in_project = h.threads.create();
    h.project.lock().unwrap().clear();
    let outside = h.threads.create();

    h.threads.send(&in_project, "Hi");
    assert!(h.idle(&in_project));
    h.threads.send(&outside, "Hi");
    assert!(h.idle(&outside));
    h.threads.remove(&in_project);
    h.threads.remove(&outside);

    let alias = json!({ "providerId": "or@p1", "model": "m" });
    let own = json!({ "providerId": "or", "model": "m" });
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[0].get("model").unwrap(), &alias);
    assert_eq!(opened[1].get("model").unwrap(), &own);
    let prompts = h.received_as("session/prompt");
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0].get("model").unwrap(), &alias);
    assert_eq!(prompts[1].get("model").unwrap(), &own);
    let told = h.received_as("_hikari/providers.set");
    assert!(!told.is_empty());
    assert!(
        serde_json::to_string(&told[0])
            .unwrap()
            .contains("\"id\":\"or@p1\"")
    );
    assert!(wait_for(
        || h.received_as("_hikari/conversation.end").len() == 2
    ));
}

// parity: AgentThreadsTest.StopWithdrawsTheOpenAskAndEndsTheTurn
#[test]
fn stop_withdraws_open_ask_and_ends_turn() {
    let h = Harness::new("stop-ask");
    let id = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &id,
        script(
            vec![op_call("commands.run", json!({ "command": "GLOBAL_UNDO" }))],
            Value::Null,
        ),
    );
    h.open_ask();
    h.threads.stop(&id);
    assert!(h.idle(&id));
    assert!(h.threads.asks().is_empty());
    assert_eq!(string_at(&h.items(&id, "ask")[0], "status"), "withdrawn");
    assert_eq!(h.notice(&id), "stopped");
}

// parity: AgentThreadsTest.StopBeforeTheSidecarAnswersItsHandshakeEndsTheTurn
#[test]
fn stop_before_sidecar_answers_handshake_ends_turn() {
    let h = Harness::new("stop-handshake");
    *h.sidecar_mode.lock().unwrap() = "hang-init".to_owned();
    let id = h.threads.create();
    h.threads.send(&id, "Hello");
    assert!(h.threads.running(&id));
    h.threads.stop(&id);
    assert!(h.idle(&id));
    assert_eq!(h.notice(&id), "stopped");
}

// parity: AgentThreadsTest.TheThreadCapStopsTheTurnAndRaisingItLetsTheNextOneRun
#[test]
fn thread_cap_stops_turn_and_raising_it_lets_next_run() {
    let h = Harness::new("thread-cap");
    h.defaults.lock().unwrap().thread_cap = 1.0;
    let id = h.threads.create();
    h.threads.send(
        &id,
        script(
            vec![],
            json!({ "hang": true, "usage": { "inputTokens": 1, "reportedCost": 1.2 } }),
        ),
    );
    assert!(h.idle(&id));
    assert_eq!(h.notice(&id), "cap");
    h.threads.send(&id, "More");
    assert!(!h.threads.running(&id));
    h.threads.raise_cap(&id);
    h.threads.send(&id, "More");
    assert!(h.idle(&id));
    assert_eq!(
        string_at(h.items(&id, "text").last().unwrap(), "text"),
        "ok: More"
    );
}

// parity: AgentThreadsTest.TheDailyCapStopsEveryThreadForTheDay
#[test]
fn daily_cap_stops_every_thread_for_day() {
    let h = Harness::new("daily-cap");
    h.defaults.lock().unwrap().thread_cap = 0.0;
    h.defaults.lock().unwrap().daily_cap = 1.0;
    let id1 = h.threads.create();
    h.threads.send(
        &id1,
        script(
            vec![],
            json!({ "hang": true, "usage": { "inputTokens": 1, "reportedCost": 1.5 } }),
        ),
    );
    assert!(h.idle(&id1));
    assert_eq!(h.notice(&id1), "dailyCap");

    let id2 = h.threads.create();
    h.threads.send(&id2, "Hello");
    assert!(!h.threads.running(&id2));
    assert_eq!(h.notice(&id2), "dailyCap");
}

// parity: AgentThreadsTest.ASidecarCrashMidTurnShowsLostAndRetryResendsTheMessageOnTheEarlierHistory
#[test]
fn sidecar_crash_mid_turn_shows_lost_and_retry_resends() {
    let h = Harness::new("crash-retry");
    let id = h.threads.create();
    h.threads.send(&id, "First");
    assert!(h.idle(&id));
    assert_eq!(h.threads.thread(&id).unwrap().history.len(), 2);

    let marker = h.dir.join("crashed.marker");
    h.threads.send(
        &id,
        script(vec![], json!({ "crashUnless": marker.to_string_lossy() })),
    );
    assert!(h.idle(&id));
    assert_eq!(h.notice(&id), "lost");

    h.threads.retry(&id);
    assert!(h.idle(&id));
    assert_eq!(
        string_at(h.items(&id, "text").last().unwrap(), "text"),
        "recovered"
    );
}

// parity: AgentThreadsTest.ASteerJoinsTheRunningTurnAndAQueuedMessageRunsWhenItEnds
#[test]
fn steer_joins_running_turn_and_queued_runs_when_it_ends() {
    let h = Harness::new("steer-queue");
    let id = h.with_mode(AgentMode::Manual);
    h.threads.send(
        &id,
        script(
            vec![op_call("commands.run", json!({ "command": "GLOBAL_UNDO" }))],
            Value::Null,
        ),
    );
    let ask = h.open_ask();
    h.threads.send(&id, "Steer me");
    assert_eq!(h.threads.queued(&id), "Steer me");
    h.threads.steer(&id);
    assert!(wait_for(|| {
        h.items(&id, "user")
            .iter()
            .any(|u| u.get("steered") == Some(&json!(true)))
    }));
    h.threads.send(&id, "Next turn");
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(wait_for(|| {
        !h.threads.running(&id)
            && h.items(&id, "text")
                .iter()
                .any(|t| string_at(t, "text") == "ok: Next turn")
    }));
}

// parity: AgentThreadsTest.AReopenedThreadReplaysItsHistoryIntoANewSession
#[test]
fn reopened_thread_replays_history_into_new_session() {
    let mut h = Harness::new("reopen");
    let id = h.threads.create();
    h.threads.send(&id, "Remember me");
    assert!(h.idle(&id));
    assert_eq!(h.threads.thread(&id).unwrap().history.len(), 2);

    h.threads = h.make_threads(false);
    assert_eq!(h.threads.thread(&id).unwrap().history.len(), 2);
    h.threads.send(&id, "Follow up");
    assert!(h.idle(&id));
    let opened = h.received_as("session/new");
    let last_history = opened
        .last()
        .unwrap()
        .get("history")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(last_history.len(), 2);
}

// parity: AgentThreadsTest.EveryThreadFollowsTheWebSearchSettingFromItsNextMessage
#[test]
fn every_thread_follows_web_search_setting_from_next_message() {
    let h = Harness::new("web-search");
    let id = h.threads.create();
    h.threads.send(&id, "One");
    assert!(h.idle(&id));
    assert_eq!(
        h.received_as("session/prompt")
            .last()
            .unwrap()
            .get("webSearch")
            .and_then(Value::as_bool),
        Some(false)
    );

    h.requests.set_web_search(true, Some(SearchService::Exa));
    h.threads.send(&id, "Two");
    assert!(h.idle(&id));
    assert_eq!(
        h.received_as("session/prompt")
            .last()
            .unwrap()
            .get("webSearch")
            .and_then(Value::as_bool),
        Some(true)
    );
}

// parity: AgentThreadsTest.AnAnswersSourcesBecomeItsCitationsAndItsSearchesARowBeforeIt
#[test]
fn answers_sources_become_citations_and_searches_row_before_it() {
    let h = Harness::new("sources");
    let id = h.threads.create();
    let say = "Answer here";
    h.threads.send(
        &id,
        script(
            vec![],
            json!({
                "say": say,
                "updates": [{
                    "sessionUpdate": "sources",
                    "textLength": say.encode_utf16().count(),
                    "citations": [
                        { "url": "https://example.com/a", "title": "Example A", "start": 0, "end": 6 },
                        { "url": "https://example.com/a", "title": "Dup" }
                    ],
                    "searches": ["hikari subtitles"],
                    "searchSuggestions": "<div>chip</div>"
                }]
            }),
        ),
    );
    assert!(h.idle(&id));
    let items = h.threads.thread(&id).unwrap().items;
    let search_pos = items
        .iter()
        .position(|i| string_at(i, "kind") == "search")
        .unwrap();
    let text_pos = items
        .iter()
        .position(|i| string_at(i, "kind") == "text")
        .unwrap();
    assert!(search_pos < text_pos);
    let cites = items[text_pos]
        .get("citations")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(cites.len(), 1);
    assert_eq!(cites[0].get("start").and_then(Value::as_i64), Some(0));
    assert_eq!(cites[0].get("end").and_then(Value::as_i64), Some(6));
    assert_eq!(
        string_at(&items[text_pos], "searchSuggestions"),
        "<div>chip</div>"
    );
}

// parity: AgentThreadsTest.SearchServiceRowsKeepTheirPagesAndTheFinishedTurnDropsTheResults
#[test]
fn search_service_rows_keep_pages_and_finished_turn_drops_results() {
    let h = Harness::new("search-drop");
    h.requests.set_web_search(true, Some(SearchService::Exa));
    let id = h.threads.create();
    h.threads.send(
        &id,
        script(
            vec![],
            json!({
                "say": "Found it",
                "updates": [
                    {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "ws1",
                        "title": "web_search",
                        "kind": "read",
                        "rawInput": { "q": "test" }
                    },
                    {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "ws1",
                        "status": "completed",
                        "content": [{ "type": "content", "content": { "type": "text", "text": "{\"results\":[{\"url\":\"https://example.com/1\"}]}" } }]
                    },
                    {
                        "sessionUpdate": "history",
                        "message": {
                            "author": "tool",
                            "parts": [{ "type": "toolResult", "callId": "ws1", "content": "raw page body" }]
                        }
                    }
                ]
            }),
        ),
    );
    assert!(h.idle(&id));
    let tools = h.items(&id, "tool");
    assert_eq!(tools.len(), 1);
    assert_eq!(string_at(&tools[0], "service"), "exa");
    assert_eq!(
        tools[0].get("urls"),
        Some(&json!(["https://example.com/1"]))
    );
    let tool_history: Vec<Value> = h
        .threads
        .thread(&id)
        .unwrap()
        .history
        .into_iter()
        .filter(|m| string_at(m, "author") == "tool")
        .collect();
    assert_eq!(tool_history.len(), 1);
    let tool_dump = serde_json::to_string(&tool_history).unwrap();
    assert!(!tool_dump.contains("raw page body"));
    assert!(tool_dump.contains("The search results aren't kept after the turn."));
}

// parity: AgentThreadsTest.CompactWaitsForTheRunningTurnThenPassesTheInstructionAndChargesTheThread
#[test]
fn compact_waits_for_running_turn_passes_instruction_and_charges() {
    let h = Harness::new("compact-wait");
    let id = h.with_mode(AgentMode::Manual);
    let compact_answer = json!({
        "updates": [
            {
                "sessionUpdate": "usage",
                "compaction": true,
                "usage": { "inputTokens": 100, "reportedCost": 0.25 }
            },
            {
                "sessionUpdate": "compacted",
                "before": 1000,
                "after": 100,
                "summary": "## Goal\n- QC",
                "from": 0,
                "to": 1,
                "stubs": []
            }
        ],
        "result": { "compacted": true }
    });
    h.threads.send(
        &id,
        script(
            vec![op_call("commands.run", json!({ "command": "GLOBAL_UNDO" }))],
            json!({ "compact": [compact_answer] }),
        ),
    );
    let ask = h.open_ask();
    h.threads.compact(&id, "keep the glossary decisions");
    h.threads.set_queued(&id, "Carry on");
    assert!(h.threads.compacting(&id));
    assert!(h.received_as("_hikari/session.compact").is_empty());

    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(wait_for(|| {
        h.items(&id, "user").len() == 2 && !h.threads.running(&id)
    }));
    assert!(!h.threads.compacting(&id));
    let compactions = h.received_as("_hikari/session.compact");
    assert_eq!(compactions.len(), 1);
    assert_eq!(
        string_at(&compactions[0], "instruction"),
        "keep the glossary decisions"
    );
    let divider = h.items(&id, "compaction");
    assert_eq!(divider.len(), 1);
    assert_eq!(divider[0].get("before").and_then(Value::as_i64), Some(1000));
    assert_eq!(divider[0].get("after").and_then(Value::as_i64), Some(100));
    assert_eq!(string_at(&divider[0], "summary"), "## Goal\n- QC");
    assert!((h.threads.thread(&id).unwrap().cost - 0.25).abs() < 1e-9);
    assert_eq!(string_at(&h.items(&id, "text")[0], "text"), "ok: Carry on");
}

// parity: AgentThreadsTest.AFailedCompactionOffersRetryAndANewThreadFromTheSummary
#[test]
fn failed_compaction_offers_retry_and_new_thread_from_summary() {
    let h = Harness::new("compact-fail");
    let failed = json!({
        "error": {
            "code": -32010,
            "message": "provider timeout",
            "data": { "kind": "timeout", "httpStatus": 0, "detail": "provider timeout" }
        }
    });
    let summary = json!({ "result": { "compacted": false, "summary": "## Goal\n- QC" } });
    let id = h.threads.create();
    h.threads.send(
        &id,
        script(vec![], json!({ "say": "ok", "compact": [failed, summary] })),
    );
    assert!(h.idle(&id));
    h.threads.compact(&id, "");
    assert!(wait_for(|| h.notice(&id) == "compactFailed"));
    assert_eq!(
        string_at(h.items(&id, "notice").last().unwrap(), "detail"),
        "provider timeout"
    );

    let opened = Arc::new(Mutex::new(String::new()));
    let opened_c = Arc::clone(&opened);
    h.threads.on_summarised(Arc::new(move |_from, to| {
        *opened_c.lock().unwrap() = to.to_owned();
    }));
    h.threads.new_thread_from_summary(&id);
    assert!(wait_for(|| !opened.lock().unwrap().is_empty()));
    let new_id = opened.lock().unwrap().clone();
    assert_eq!(
        h.received_as("_hikari/session.compact")
            .last()
            .unwrap()
            .get("apply")
            .and_then(Value::as_bool),
        Some(false)
    );
    let next = h.threads.thread(&new_id).unwrap();
    assert_eq!(next.title, h.threads.thread(&id).unwrap().title);
    assert_eq!(next.history.len(), 2);
    assert_eq!(
        string_at(&h.items(&new_id, "compaction")[0], "from"),
        next.title
    );
}

// parity: AgentThreadsTest.AnAutomaticCompactionThatFailsTwiceStopsTheTurnWithItsReason
#[test]
fn auto_compaction_failing_twice_stops_turn_with_reason() {
    let h = Harness::new("auto-compact-fail");
    let id = h.threads.create();
    h.threads.send(
        &id,
        script(
            vec![],
            json!({
                "reason": "compaction_failed",
                "updates": [{
                    "sessionUpdate": "compaction_failed",
                    "reason": "provider timeout"
                }]
            }),
        ),
    );
    assert!(h.idle(&id));
    assert_eq!(h.notice(&id), "compactFailed");
    assert_eq!(
        string_at(h.items(&id, "notice").last().unwrap(), "detail"),
        "provider timeout"
    );
}

// parity: AgentThreadsTest.TheSessionLearnsTheContextWindowAndWhetherToCompactByItself
#[test]
fn session_learns_context_window_and_auto_compact() {
    let h = Harness::new("context-window");
    h.defaults.lock().unwrap().auto_compact = false;
    let id = h.threads.create();
    h.threads.send(&id, "Hello");
    assert!(h.idle(&id));
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 1);
    assert_eq!(
        opened[0].get("contextTokens").and_then(Value::as_i64),
        Some(DEFAULT_CONTEXT_TOKENS)
    );
    assert_eq!(
        opened[0].get("autoCompact").and_then(Value::as_bool),
        Some(false)
    );

    h.defaults.lock().unwrap().auto_compact = true;
    h.threads.send(&id, "Again");
    assert!(h.idle(&id));
    assert_eq!(
        h.received_as("session/prompt")
            .last()
            .unwrap()
            .get("autoCompact")
            .and_then(Value::as_bool),
        Some(true)
    );
}
