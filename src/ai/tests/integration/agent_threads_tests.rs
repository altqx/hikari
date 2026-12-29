#![forbid(unsafe_code)]

use hikari_ai::agent_threads::{
    AgentAnswer, AgentDefaults, AgentModelsFailureKind, AgentRequestsPort, AgentThreads,
    AgentWiring, MCP_CALL_OPERATION, PLUGIN_TOOL_OPERATION,
};
use hikari_ai::instructions::agent_instructions;
use hikari_ai::policy::{AgentMode, Decision};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Price, Providers, Role,
    preset_provider,
};
use hikari_ai::requests::AiRequests;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions, WeakSidecarHost};
use hikari_ai::thread::{QueuedMessageMode, ThreadRepository};
use hikari_ai::{AiApiHost, ApiCaller, ApiError, ApiReply, SettledCall, StillWaiting, api_errors};
use hikari_document::DocumentId;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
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
    pushed_to: Vec<Value>,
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
            pushed_to: Vec::new(),
            plugin_tool_calls: Vec::new(),
        }
    }
}

struct FakeApi {
    state: Arc<Mutex<FakeApiState>>,
    /// The slow calls, which never get an answer.
    slow: Mutex<Vec<StillWaiting>>,
    slow_git: Mutex<Option<mpsc::Receiver<()>>>,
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
            "vcs.push" => {
                st.pushed_to.push(params["repository"].clone());
                Ok(json!({}))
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

    fn settle(
        &self,
        _caller: &ApiCaller,
        operation: &str,
        params: &Value,
    ) -> Result<Option<SettledCall>, ApiError> {
        if operation == "vcs.stage" {
            return Ok(Some(SettledCall {
                params: params.clone(),
                must_ask: params["paths"] == json!(["staged and edited.ass"]),
                about: Vec::new(),
            }));
        }
        assert_eq!(operation, "vcs.push");
        let slow_git = self.slow_git.lock().expect("slow Git").take();
        if let Some(slow_git) = slow_git {
            let _ = slow_git.recv();
        }
        Ok(Some(SettledCall {
            must_ask: true,
            params: json!({ "repository": "/show" }),
            about: vec![("repository".to_owned(), "/show".to_owned())],
        }))
    }

    fn submit_while(
        &self,
        caller: &ApiCaller,
        method: &str,
        params: Value,
        waiting: StillWaiting,
        done: ApiReply,
    ) {
        if method == "video.frames" {
            self.slow.lock().expect("slow calls").push(waiting);
        } else {
            self.submit(caller, method, params, done);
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
            slow: Mutex::default(),
            slow_git: Mutex::default(),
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
        self.make_threads_with(without_provider, Some(self.api.clone()))
    }

    fn make_threads_with(
        &self,
        without_provider: bool,
        api: Option<Arc<dyn AiApiHost>>,
    ) -> AgentThreads {
        let req = Arc::clone(&self.requests);
        let host_arc = Arc::clone(&self.host);
        let mode_arc = Arc::clone(&self.sidecar_mode);
        let dir_host = self.dir.clone();
        let api_host: Arc<dyn AiApiHost> = self.api.clone();
        let providers = Arc::clone(&self.providers);
        let defaults = Arc::clone(&self.defaults);
        let api_state = Arc::clone(&self.api_state);
        let reviewed = Arc::clone(&self.api_state);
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
            api,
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
            review_change: Some(Arc::new(move |_, _| {
                let changes = reviewed.lock().expect("api").review_changes.len() as u64;
                (changes > 0).then_some(changes)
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
                agent_instructions(Some(&dir_instr.join("user")), folder)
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
    assert_eq!(changes[0]["changeId"], 1);
    assert_eq!(h.threads.thread(&id).unwrap().files, vec!["a.ass"]);
    assert_eq!(h.api_state.lock().unwrap().review_changes.len(), 1);
    assert_eq!(h.api_state.lock().unwrap().review_changes[0].caller, "AI");
    let tools = h.items(&id, "tool");
    assert_eq!(tools.len(), 1);
    assert_eq!(string_at(&tools[0], "tool"), "commands_run");
    assert_eq!(string_at(&tools[0], "status"), "done");
}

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

#[test]
fn a_push_goes_to_the_repository_that_the_user_was_asked_about() {
    let h = Harness::new("settled-push");
    let id = h.with_mode(AgentMode::FullAccess);
    let push = op_call("vcs.push", json!({}));
    h.threads.send(&id, script(vec![push], Value::Null));
    let ask = h.open_ask();
    assert_eq!(h.items(&id, "ask")[0]["about"][0]["text"], "/show");
    h.threads.answer(ask, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(h.api_state.lock().unwrap().pushed_to, ["/show"]);
}

#[test]
fn a_slow_git_holds_up_no_other_thread_and_asks_nothing_for_a_stopped_turn() {
    let h = Harness::new("slow-git");
    let (go_on, waits) = mpsc::channel();
    *h.api.slow_git.lock().unwrap() = Some(waits);
    let pushes = h.with_mode(AgentMode::FullAccess);
    let push = vec![op_call("vcs.push", json!({}))];
    h.threads.send(&pushes, script(push.clone(), Value::Null));
    assert!(wait_for(|| h.api.slow_git.lock().unwrap().is_none()));

    let other = h.with_mode(AgentMode::FullAccess);
    h.threads.send(&other, script(Vec::new(), Value::Null));
    assert!(h.idle(&other));

    h.threads.stop(&pushes);
    go_on.send(()).unwrap();
    assert!(h.idle(&pushes));
    let asks = h.with_mode(AgentMode::FullAccess);
    h.threads.send(&asks, script(push, Value::Null));
    h.open_ask();
    assert!(h.items(&pushes, "ask").is_empty());
}

#[test]
fn staging_always_asks_in_full_access() {
    let h = Harness::new("staging");
    let id = h.with_mode(AgentMode::FullAccess);
    let stage = |path: &str| op_call("vcs.stage", json!({ "paths": [path] }));
    let calls = vec![stage("edited.ass"), stage("staged and edited.ass")];
    h.threads.send(&id, script(calls, Value::Null));
    let first = h.open_ask();
    assert_eq!(h.threads.asks()[&first].kind, Decision::AlwaysAsk);
    h.threads.answer(first, AgentAnswer::AllowOnce, "");
    let second = h.open_ask();
    assert_eq!(h.threads.asks()[&second].kind, Decision::AlwaysAsk);
    h.threads.answer(second, AgentAnswer::AllowOnce, "");
    assert!(h.idle(&id));
    assert_eq!(h.items(&id, "ask").len(), 2);
}

#[test]
fn a_change_is_asked_about_even_while_the_threads_have_no_api() {
    let mut h = Harness::new("no-api");
    h.threads = h.make_threads_with(false, None);
    let id = h.with_mode(AgentMode::Manual);
    h.threads
        .send(&id, script(vec![h.apply_call("Hi")], Value::Null));
    let ask = h.open_ask();
    assert_eq!(h.threads.asks()[&ask].kind, Decision::Propose);
    h.threads.answer(ask, AgentAnswer::Deny, "");
    assert!(h.idle(&id));
    assert_eq!(h.line_text(1), "Hello there");
}

#[test]
fn a_setting_kept_for_the_user_is_refused_without_asking() {
    let h = Harness::new("user-only-setting");
    let id = h.with_mode(AgentMode::Manual);
    let trust = op_call(
        "settings.set",
        json!({ "setting": "trust.folders", "value": ["/"] }),
    );
    h.threads.send(&id, script(vec![trust], Value::Null));
    assert!(h.idle(&id));
    assert!(h.items(&id, "ask").is_empty());
    assert!(h.api_state.lock().unwrap().settings_written.is_empty());
    let answers = h.received_as("answer");
    assert!(
        serde_json::to_string(answers.last().unwrap())
            .unwrap()
            .contains("Only the user can change")
    );
}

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

#[test]
fn stop_ends_a_turn_whose_tool_still_runs() {
    let h = Harness::new("stop-slow-tool");
    let id = h.threads.create();
    let look = json!({ "operation": "video.frames", "params": {} });
    h.threads.send(&id, script(vec![look], Value::Null));
    let asked = || h.api.slow.lock().expect("slow calls").pop();
    let mut slow = None;
    assert!(wait_for(|| {
        slow = slow.take().or_else(asked);
        slow.is_some()
    }));
    let waiting = slow.expect("the slow call");
    assert!(waiting() && h.threads.running(&id));
    h.threads.stop(&id);
    assert!(h.idle(&id));
    assert!(!waiting());
}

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

#[test]
fn retrying_a_turn_sends_its_attachments_again() {
    let h = Harness::new("retry-attachments");
    let id = h.threads.create();
    let image = json!({ "type": "image", "mediaType": "image/png", "base64": "AAAA" });
    let hang = script(Vec::new(), json!({ "say": "Looking", "hang": true }));
    h.threads.send_with_parts(&id, hang, vec![image.clone()]);
    assert!(wait_for(|| !h.items(&id, "text").is_empty()));
    h.threads.stop(&id);
    assert!(h.idle(&id));

    h.threads.retry(&id);
    let prompts = h.received_as("session/prompt");
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1]["prompt"][1], image);
    assert_eq!(prompts[1]["prompt"], prompts[0]["prompt"]);
}

#[test]
fn a_message_queued_during_a_summary_for_a_new_thread_is_sent_after_it() {
    let h = Harness::new("queued-during-summary");
    let id = h.threads.create();
    let summary = json!({ "result": { "compacted": true, "summary": "So far" } });
    h.threads
        .send(&id, script(Vec::new(), json!({ "compact": [summary] })));
    assert!(h.idle(&id));

    assert!(
        h.threads
            .push_queued(&id, "Next", Vec::new(), QueuedMessageMode::Queue)
            .is_some()
    );
    h.threads.new_thread_from_summary(&id);
    assert!(wait_for(|| {
        h.items(&id, "text")
            .iter()
            .any(|item| string_at(item, "text") == "ok: Next")
    }));
    assert!(h.threads.queued_messages(&id).is_empty());
}

#[test]
fn rewind_before_turn_closes_live_sidecar_session_and_reopens_with_truncated_history() {
    let h = Harness::new("rewind-session-close");
    let id = h.threads.create();
    h.threads.send(&id, "First prompt");
    assert!(h.idle(&id));
    h.threads.send(&id, "Second prompt");
    assert!(h.idle(&id));
    assert_eq!(h.received_as("session/new").len(), 1);
    assert!(h.received_as("_hikari/session.close").is_empty());

    let prompt = h
        .threads
        .rewind_before_turn(&id, 1)
        .expect("rewind before turn 1");
    assert_eq!(prompt, "Second prompt");
    assert!(wait_for(|| {
        h.received_as("_hikari/session.close")
            .iter()
            .any(|msg| string_at(msg, "sessionId") == id)
    }));

    h.threads.send(&id, "Revised second prompt");
    assert!(h.idle(&id));
    let opened = h.received_as("session/new");
    assert_eq!(opened.len(), 2);
    let history = opened[1]["history"]
        .as_array()
        .expect("reopened history array");
    assert_eq!(history.len(), 2);
    assert!(
        !serde_json::to_string(history)
            .unwrap()
            .contains("Second prompt"),
        "re-opened sidecar session must not retain rewound turns"
    );
}
