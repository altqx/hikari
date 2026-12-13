use crate::providers::{KeyError, KeyStore};
use crate::signin::{PrivacyCheck, SecretWrite, write_private_file};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;
use url::Url;

pub const AGENT_START: &str = "_hikari/agent.start";
pub const AGENT_WRITE: &str = "_hikari/agent.write";
pub const AGENT_CLOSE_INPUT: &str = "_hikari/agent.closeInput";
pub const AGENT_KILL: &str = "_hikari/agent.kill";
pub const AGENT_OUTPUT: &str = "_hikari/agent.output";
pub const AGENT_EXIT: &str = "_hikari/agent.exit";

pub const ANTIGRAVITY_SECRET: &str = "antigravity-google";
pub const ANTIGRAVITY_TOKEN_FILE: &str = "gemini/app-data/antigravity-oauth-token";
pub const ANTIGRAVITY_MINIMUM_VERSION: &str = "1.5.0";
pub const MAX_RUNNING_AGENTS: usize = 8;

const REFUSED_CLAUDE_FLAGS: &[&str] = &[
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--add-dir",
    "--plugin-dir",
    "--plugin-dir-no-mcp",
    "--settings",
    "--managed-settings",
];

const CODEX_CLIENT_METHODS: &[&str] = &[
    "initialize",
    "initialized",
    "thread/start",
    "thread/resume",
    "thread/fork",
    "thread/read",
    "thread/list",
    "thread/loaded/list",
    "thread/turns/list",
    "thread/items/list",
    "thread/unsubscribe",
    "thread/archive",
    "thread/unarchive",
    "thread/name/set",
    "thread/compact/start",
    "turn/start",
    "turn/steer",
    "turn/interrupt",
    "model/list",
    "account/read",
    "account/rateLimits/read",
    "getAuthStatus",
    "mcpServerStatus/list",
];

const CODEX_THREAD_METHODS: &[&str] = &["thread/start", "thread/resume", "thread/fork"];
const ACP_CLIENT_METHODS: &[&str] = &[
    "initialize",
    "session/new",
    "session/load",
    "session/prompt",
    "session/cancel",
    "session/set_config_option",
];
const ACP_TOOL_PREFIXES: &[&str] = &["mcp__hikari__", "hikari_", "hikari.", "hikari/", "hikari:"];
const ACP_SERVER_NAME: &str = "hikari";
const CODEX_DECLINED_MESSAGE: &str = "Hikari's AI can't run commands or change files.";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuardLines {
    pub to_agent: Vec<String>,
    pub to_sidecar: Vec<String>,
}

/// Host-enforced line filter between the AI sidecar and an external agent process.
pub trait AgentGuard: Send {
    fn on_sidecar_line(&mut self, line: &str) -> GuardLines;
    fn on_agent_line(&mut self, line: &str) -> GuardLines;
}

pub fn validate_claude_arguments(args: &[String]) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let flag = arg.split('=').next().unwrap_or(arg);
        if REFUSED_CLAUDE_FLAGS.contains(&flag) {
            return Err(format!("Claude flag {flag} is not allowed"));
        }
        if flag == "--mcp-config" {
            let value = if let Some((_, v)) = arg.split_once('=') {
                Some(v)
            } else {
                i += 1;
                args.get(i).map(String::as_str)
            };
            let Some(cfg) = value else {
                return Err("--mcp-config needs a JSON config".to_owned());
            };
            if !only_sdk_servers(cfg) {
                return Err("Claude --mcp-config may only define sdk servers".to_owned());
            }
        }
        i += 1;
    }
    Ok(())
}

fn only_sdk_servers(config: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<Value>(config) else {
        return false;
    };
    let Some(servers) = parsed.get("mcpServers").and_then(Value::as_object) else {
        return false;
    };
    servers
        .values()
        .all(|s| s.get("type").and_then(Value::as_str) == Some("sdk"))
}

pub fn is_hikari_acp_tool(name: &str, server: Option<&str>) -> bool {
    if server == Some(ACP_SERVER_NAME) {
        return true;
    }
    ACP_TOOL_PREFIXES.iter().any(|p| name.starts_with(p))
}

#[derive(Debug, Clone, Default)]
pub struct SandboxProfile {
    pub read: Vec<PathBuf>,
    pub read_write: Vec<PathBuf>,
    pub helper: Option<PathBuf>,
}

pub type ArgValidator = Arc<dyn Fn(&[String]) -> Result<(), String> + Send + Sync>;
pub type BeforeHook = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
pub type AfterHook = Arc<dyn Fn() + Send + Sync>;
pub type GuardFactory = Arc<dyn Fn(&str) -> Box<dyn AgentGuard> + Send + Sync>;
pub type ChannelFactory = Arc<dyn Fn(&str) -> Result<ChannelHandle, String> + Send + Sync>;

pub struct ChannelHandle {
    pub url: String,
    pub token: String,
    pub on_close: Option<Box<dyn FnOnce() + Send>>,
}

#[derive(Clone)]
pub struct AgentSpec {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub allow_sidecar_arguments: bool,
    pub working_directory: Option<PathBuf>,
    pub environment: BTreeMap<String, String>,
    pub allowed_env: BTreeSet<String>,
    pub sandbox: Option<SandboxProfile>,
    pub validate_arguments: Option<ArgValidator>,
    pub guard: Option<GuardFactory>,
    pub before: Option<BeforeHook>,
    pub after: Option<AfterHook>,
    pub channel: Option<ChannelFactory>,
}

impl Default for AgentSpec {
    fn default() -> Self {
        Self {
            program: PathBuf::new(),
            arguments: Vec::new(),
            allow_sidecar_arguments: true,
            working_directory: None,
            environment: BTreeMap::new(),
            allowed_env: BTreeSet::new(),
            sandbox: None,
            validate_arguments: None,
            guard: None,
            before: None,
            after: None,
            channel: None,
        }
    }
}

pub fn claude_agent(program: impl Into<PathBuf>, state_dir: impl Into<PathBuf>) -> AgentSpec {
    let program = program.into();
    let state_dir = state_dir.into();
    let mut read = vec![program.clone()];
    if let Some(parent) = program.parent()
        && !parent.to_string_lossy().contains("node_modules")
    {
        read.push(parent.to_path_buf());
    }
    AgentSpec {
        program,
        arguments: Vec::new(),
        allow_sidecar_arguments: true,
        working_directory: Some(state_dir.clone()),
        environment: BTreeMap::new(),
        allowed_env: BTreeSet::from([
            "CLAUDE_CODE_ENTRYPOINT".to_owned(),
            "CLAUDE_AGENT_SDK_VERSION".to_owned(),
        ]),
        sandbox: Some(SandboxProfile {
            read,
            read_write: vec![state_dir],
            helper: None,
        }),
        validate_arguments: Some(Arc::new(validate_claude_arguments)),
        ..AgentSpec::default()
    }
}

pub fn codex_agent(
    launcher: impl Into<PathBuf>,
    native_binary: Option<PathBuf>,
    codex_home: impl Into<PathBuf>,
) -> AgentSpec {
    let program = native_binary.unwrap_or_else(|| launcher.into());
    let codex_home = codex_home.into();
    let mut env = BTreeMap::new();
    env.insert(
        "CODEX_HOME".to_owned(),
        codex_home.to_string_lossy().into_owned(),
    );
    AgentSpec {
        program: program.clone(),
        arguments: vec!["app-server".to_owned()],
        allow_sidecar_arguments: false,
        working_directory: Some(codex_home.clone()),
        environment: env,
        allowed_env: BTreeSet::new(),
        sandbox: Some(SandboxProfile {
            read: vec![program],
            read_write: vec![codex_home],
            helper: None,
        }),
        guard: Some(Arc::new(|_| Box::new(CodexGuard::default()))),
        ..AgentSpec::default()
    }
}

pub fn acp_agent(
    program: impl Into<PathBuf>,
    state_dir: impl Into<PathBuf>,
    work_dir: impl Into<PathBuf>,
    bridge: impl Into<String>,
    use_pipe: bool,
) -> AgentSpec {
    let program = program.into();
    let state_dir = state_dir.into();
    let work_dir = work_dir.into();
    let bridge = bridge.into();
    let work_for_guard = work_dir.clone();
    AgentSpec {
        program: program.clone(),
        arguments: vec!["acp".to_owned()],
        allow_sidecar_arguments: false,
        working_directory: Some(work_dir),
        environment: BTreeMap::new(),
        allowed_env: BTreeSet::new(),
        sandbox: Some(SandboxProfile {
            read: vec![program],
            read_write: vec![state_dir],
            helper: None,
        }),
        guard: Some(Arc::new(move |_| {
            Box::new(AcpGuard::new(
                work_for_guard.clone(),
                bridge.clone(),
                "http://127.0.0.1:0/mcp".to_owned(),
                "tok".to_owned(),
                use_pipe,
            ))
        })),
        ..AgentSpec::default()
    }
}

pub fn antigravity_arguments(profile: &Path) -> Vec<String> {
    let p = |sub: &str| profile.join(sub).to_string_lossy().into_owned();
    vec![
        "acp".to_owned(),
        "--gemini-dir".to_owned(),
        p("gemini"),
        "--app-data-dir".to_owned(),
        p("gemini/app-data"),
        "--work-dir".to_owned(),
        p("work"),
    ]
}

pub fn antigravity_agent(
    program: impl Into<PathBuf>,
    profile: impl Into<PathBuf>,
    bridge: impl Into<String>,
) -> AgentSpec {
    let profile = profile.into();
    let program = program.into();
    let mut env = BTreeMap::new();
    let home = profile.to_string_lossy().into_owned();
    env.insert("HOME".to_owned(), home.clone());
    env.insert("USERPROFILE".to_owned(), home);
    let args = antigravity_arguments(&profile);
    let work = profile.join("work");
    let bridge = bridge.into();
    let work_guard = work.clone();
    AgentSpec {
        program: program.clone(),
        arguments: args,
        allow_sidecar_arguments: false,
        working_directory: Some(work),
        environment: env,
        allowed_env: BTreeSet::new(),
        sandbox: Some(SandboxProfile {
            read: vec![program],
            read_write: vec![profile],
            helper: None,
        }),
        guard: Some(Arc::new(move |_| {
            Box::new(AcpGuard::new(
                work_guard.clone(),
                bridge.clone(),
                String::new(),
                String::new(),
                true,
            ))
        })),
        ..AgentSpec::default()
    }
}

/// Enforces read-only Codex threads and declines built-in command/file/permission approvals.
#[derive(Default)]
pub struct CodexGuard {
    forwarded: BTreeSet<String>,
}

impl AgentGuard for CodexGuard {
    fn on_sidecar_line(&mut self, line: &str) -> GuardLines {
        let Ok(mut msg) = serde_json::from_str::<Value>(line) else {
            return GuardLines::default();
        };
        let Some(obj) = msg.as_object() else {
            return GuardLines::default();
        };
        let id = obj.get("id").cloned();
        let method = obj.get("method").and_then(Value::as_str).map(str::to_owned);
        let Some(name) = method else {
            let Some(id_val) = id else {
                return GuardLines::default();
            };
            let key = serde_json::to_string(&id_val).unwrap_or_default();
            if !self.forwarded.remove(&key) {
                return GuardLines::default();
            }
            return GuardLines {
                to_agent: vec![serde_json::to_string(&msg).unwrap_or_default()],
                to_sidecar: Vec::new(),
            };
        };
        if !CODEX_CLIENT_METHODS.contains(&name.as_str()) {
            let Some(id_val) = id else {
                return GuardLines::default();
            };
            let err = json!({
                "id": id_val,
                "error": { "code": -32601, "message": format!("Hikari doesn't let the AI use {name}") }
            });
            return GuardLines {
                to_agent: Vec::new(),
                to_sidecar: vec![serde_json::to_string(&err).unwrap_or_default()],
            };
        }
        let is_thread = CODEX_THREAD_METHODS.contains(&name.as_str());
        if (is_thread || name == "turn/start")
            && let Some(params) = msg.get_mut("params").and_then(Value::as_object_mut)
        {
            params.remove("config");
            params.remove("approvalsReviewer");
            params.insert("approvalPolicy".to_owned(), json!("untrusted"));
            if is_thread {
                params.insert("sandbox".to_owned(), json!("read-only"));
            } else {
                params.insert("sandboxPolicy".to_owned(), json!({ "type": "readOnly" }));
            }
        }
        GuardLines {
            to_agent: vec![serde_json::to_string(&msg).unwrap_or_default()],
            to_sidecar: Vec::new(),
        }
    }

    fn on_agent_line(&mut self, line: &str) -> GuardLines {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            return GuardLines {
                to_agent: Vec::new(),
                to_sidecar: vec![line.to_owned()],
            };
        };
        let id = msg.get("id");
        let method = msg.get("method").and_then(Value::as_str);
        if let (Some(id), Some(method)) = (id, method) {
            let reply = match method {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    Some(json!({
                        "id": id,
                        "result": { "decision": "decline", "reason": CODEX_DECLINED_MESSAGE }
                    }))
                }
                "permissions/requestApproval" => Some(json!({
                    "id": id,
                    "result": { "permissions": {}, "scope": "turn" }
                })),
                _ => None,
            };
            if let Some(ans) = reply {
                return GuardLines {
                    to_agent: vec![serde_json::to_string(&ans).unwrap_or_default()],
                    to_sidecar: Vec::new(),
                };
            }
            self.forwarded
                .insert(serde_json::to_string(id).unwrap_or_default());
        }
        GuardLines {
            to_agent: Vec::new(),
            to_sidecar: vec![line.to_owned()],
        }
    }
}

/// Enforces ACP protocol isolation: strips fs/terminal capabilities, pins session cwd & Hikari
/// MCP channel, constrains `session/set_config_option` to listed model values, and allows
/// permission requests for Hikari tools only.
pub struct AcpGuard {
    work_dir: PathBuf,
    bridge_command: String,
    http_url: String,
    token: String,
    use_pipe: bool,
    agent_takes_http: bool,
    model_option_id: Option<String>,
    model_values: BTreeSet<String>,
}

impl AcpGuard {
    pub fn new(
        work_dir: PathBuf,
        bridge_command: String,
        http_url: String,
        token: String,
        use_pipe: bool,
    ) -> Self {
        Self {
            work_dir,
            bridge_command,
            http_url,
            token,
            use_pipe,
            agent_takes_http: false,
            model_option_id: None,
            model_values: BTreeSet::new(),
        }
    }

    fn hikari_mcp_entry(&self) -> Value {
        if !self.use_pipe && self.agent_takes_http && !self.http_url.is_empty() {
            json!({
                "name": ACP_SERVER_NAME,
                "type": "http",
                "url": self.http_url,
                "headers": [{ "name": "Authorization", "value": format!("Bearer {}", self.token) }]
            })
        } else {
            json!({
                "name": ACP_SERVER_NAME,
                "command": self.bridge_command,
                "args": ["--mcp-bridge"],
                "env": []
            })
        }
    }
}

impl AgentGuard for AcpGuard {
    fn on_sidecar_line(&mut self, line: &str) -> GuardLines {
        let Ok(mut msg) = serde_json::from_str::<Value>(line) else {
            return GuardLines::default();
        };
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str).map(str::to_owned) else {
            return GuardLines {
                to_agent: vec![serde_json::to_string(&msg).unwrap_or_default()],
                to_sidecar: Vec::new(),
            };
        };
        if !ACP_CLIENT_METHODS.contains(&method.as_str()) {
            let Some(id_val) = id else {
                return GuardLines::default();
            };
            let err = json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "error": { "code": -32601, "message": format!("ACP method {method} not allowed") }
            });
            return GuardLines {
                to_agent: Vec::new(),
                to_sidecar: vec![serde_json::to_string(&err).unwrap_or_default()],
            };
        }

        if method == "initialize"
            && let Some(params) = msg.get_mut("params").and_then(Value::as_object_mut)
        {
            params.insert(
                "clientCapabilities".to_owned(),
                json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false }),
            );
        } else if (method == "session/new" || method == "session/load")
            && let Some(params) = msg.get_mut("params").and_then(Value::as_object_mut)
        {
            params.insert(
                "cwd".to_owned(),
                json!(self.work_dir.to_string_lossy().replace('\\', "/")),
            );
            params.insert("mcpServers".to_owned(), json!([self.hikari_mcp_entry()]));
        } else if method == "session/set_config_option" {
            let cfg_id = msg
                .get("params")
                .and_then(|p| p.get("configId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let value = msg
                .get("params")
                .and_then(|p| p.get("value"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let allowed = self.model_option_id.as_deref() == Some(cfg_id)
                && self.model_values.contains(value);
            if !allowed {
                let Some(id_val) = id else {
                    return GuardLines::default();
                };
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": { "code": -32602, "message": "config option or value not allowed" }
                });
                return GuardLines {
                    to_agent: Vec::new(),
                    to_sidecar: vec![serde_json::to_string(&err).unwrap_or_default()],
                };
            }
        }

        GuardLines {
            to_agent: vec![serde_json::to_string(&msg).unwrap_or_default()],
            to_sidecar: Vec::new(),
        }
    }

    fn on_agent_line(&mut self, line: &str) -> GuardLines {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            return GuardLines {
                to_agent: Vec::new(),
                to_sidecar: vec![line.to_owned()],
            };
        };
        if let Some(res) = msg.get("result") {
            if let Some(http_cap) = res
                .get("agentCapabilities")
                .and_then(|c| c.get("mcpCapabilities"))
                .and_then(|m| m.get("http"))
                .and_then(Value::as_bool)
            {
                self.agent_takes_http = http_cap;
            }
            if let Some(opts) = res.get("configOptions").and_then(Value::as_array) {
                for opt in opts {
                    if opt.get("category").and_then(Value::as_str) == Some("model")
                        && let Some(id) = opt.get("id").and_then(Value::as_str)
                    {
                        self.model_option_id = Some(id.to_owned());
                        self.model_values.clear();
                        if let Some(vals) = opt.get("options").and_then(Value::as_array) {
                            for v in vals {
                                if let Some(val_str) = v.get("value").and_then(Value::as_str) {
                                    self.model_values.insert(val_str.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
        if msg.get("method").and_then(Value::as_str) == Some("session/request_permission")
            && let Some(id) = msg.get("id")
        {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let tool_name = params
                .get("toolCall")
                .and_then(|t| t.get("title").or_else(|| t.get("name")))
                .and_then(Value::as_str)
                .unwrap_or("");
            let server = params
                .get("toolCall")
                .and_then(|t| t.get("mcpServer"))
                .and_then(Value::as_str);
            let allow = is_hikari_acp_tool(tool_name, server);
            let chosen_kind = if allow { "allow_once" } else { "reject_once" };
            let option_id = params
                .get("options")
                .and_then(Value::as_array)
                .and_then(|arr| {
                    arr.iter()
                        .find(|o| o.get("kind").and_then(Value::as_str) == Some(chosen_kind))
                })
                .and_then(|o| o.get("optionId"))
                .and_then(Value::as_str);
            let outcome = match option_id {
                Some(oid) if allow => json!({ "outcome": "selected", "optionId": oid }),
                Some(oid) => json!({ "outcome": "selected", "optionId": oid }),
                None => json!({ "outcome": "cancelled" }),
            };
            let reply = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "outcome": outcome }
            });
            return GuardLines {
                to_agent: vec![serde_json::to_string(&reply).unwrap_or_default()],
                to_sidecar: Vec::new(),
            };
        }
        GuardLines {
            to_agent: Vec::new(),
            to_sidecar: vec![line.to_owned()],
        }
    }
}

pub fn agent_sign_in_not_saved(result: SecretWrite, detail: &str) -> String {
    match result {
        SecretWrite::NotPrivate => {
            "The agent's sign-in wasn't saved because its folder can't be made private to you, for example on a FAT32 or exFAT drive.".to_owned()
        }
        SecretWrite::Failed => {
            if detail.is_empty() {
                "The sign-in couldn't be written for the agent".to_owned()
            } else {
                detail.to_owned()
            }
        }
        SecretWrite::Saved => String::new(),
    }
}

/// Reference-counted lease lending a base64 keychain secret to a private token file.
pub struct TokenFileLease<K: KeyStore + Send + 'static> {
    keys: Arc<Mutex<K>>,
    secret: String,
    file: PathBuf,
    sign_in_first: String,
    users: Mutex<usize>,
    can_privatize: PrivacyCheck,
}

impl<K: KeyStore + Send + 'static> TokenFileLease<K> {
    pub fn new(
        keys: Arc<Mutex<K>>,
        secret: impl Into<String>,
        file: impl Into<PathBuf>,
        sign_in_first: impl Into<String>,
    ) -> Self {
        let file = file.into();
        let _ = fs::remove_file(&file);
        Self {
            keys,
            secret: secret.into(),
            file,
            sign_in_first: sign_in_first.into(),
            users: Mutex::new(0),
            can_privatize: Arc::new(|_| true),
        }
    }

    pub fn with_privacy_check(mut self, check: PrivacyCheck) -> Self {
        self.can_privatize = check;
        self
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn acquire(&self) -> Result<(), String> {
        let mut users = self.users.lock().expect("token lease mutex");
        if *users > 0 {
            *users += 1;
            return Ok(());
        }
        let stored = self
            .keys
            .lock()
            .expect("keys mutex")
            .read(&self.secret)
            .ok()
            .filter(|s| !s.is_empty())
            .and_then(|s| hikari_base64::decode(s.as_bytes()));
        let Some(bytes) = stored else {
            let _ = fs::remove_file(&self.file);
            return Err(self.sign_in_first.clone());
        };
        if fs::read(&self.file).ok().as_deref() != Some(bytes.as_slice()) {
            let (res, detail) = write_private_file(&self.file, &bytes, self.can_privatize.as_ref());
            if res != SecretWrite::Saved {
                return Err(agent_sign_in_not_saved(res, &detail));
            }
        }
        *users += 1;
        Ok(())
    }

    pub fn release(&self) {
        let mut users = self.users.lock().expect("token lease mutex");
        if *users == 0 {
            return;
        }
        *users -= 1;
        if *users > 0 {
            return;
        }
        let refreshed = fs::read(&self.file).ok();
        let _ = fs::remove_file(&self.file);
        let mut key_guard = self.keys.lock().expect("keys mutex");
        let still_present = key_guard
            .read(&self.secret)
            .ok()
            .filter(|s| !s.is_empty())
            .is_some();
        if still_present && let Some(bytes) = refreshed {
            let _ = key_guard.write(&self.secret, &hikari_base64::encode(&bytes));
        }
    }

    pub fn keep(&self) -> Result<(), String> {
        let bytes = fs::read(&self.file).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(&self.file);
        let encoded = hikari_base64::encode(&bytes);
        match self
            .keys
            .lock()
            .expect("keys mutex")
            .write(&self.secret, &encoded)
        {
            Ok(()) => Ok(()),
            Err(KeyError::Denied) => Err("keychain denied".to_owned()),
            Err(KeyError::Unavailable) => Err("keychain unavailable".to_owned()),
            Err(_) => Err("failed to save sign-in".to_owned()),
        }
    }
}

fn spawn_with_retry(cmd: &mut Command) -> io::Result<Child> {
    for attempt in 0..10 {
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == ErrorKind::ExecutableFileBusy && attempt < 9 => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
    cmd.spawn()
}

fn output_with_retry(cmd: &mut Command) -> io::Result<Output> {
    for attempt in 0..10 {
        match cmd.output() {
            Ok(out) => return Ok(out),
            Err(err) if err.kind() == ErrorKind::ExecutableFileBusy && attempt < 9 => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
    cmd.output()
}

/// Runs an interactive CLI login (`agy acp --login`), surfaces the Google URL, forwards the code,
/// and moves the written token file into [`TokenFileLease`].
pub fn run_antigravity_sign_in<K: KeyStore + Send + 'static>(
    program: &Path,
    args: &[String],
    lease: &TokenFileLease<K>,
    on_url: impl FnOnce(Url) -> String,
) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = spawn_with_retry(&mut cmd).map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    const MAX_SIGNIN_LINE_BYTES: usize = 64 << 10;
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::new();
    let mut found_url = None;
    loop {
        match read_bounded_line(&mut reader, &mut buf, MAX_SIGNIN_LINE_BYTES) {
            BoundedLine::Eof => break,
            BoundedLine::Overflow => continue,
            BoundedLine::Line => {
                if let Ok(line) = std::str::from_utf8(&buf) {
                    for word in line.split_whitespace() {
                        if let Ok(u) = Url::parse(word)
                            && u.scheme() == "https"
                        {
                            found_url = Some(u);
                            break;
                        }
                    }
                }
                if found_url.is_some() {
                    break;
                }
            }
        }
    }
    let url = found_url.ok_or_else(|| "no sign-in URL printed".to_owned())?;
    let code = on_url(url);
    let _ = writeln!(stdin, "{code}");
    let _ = stdin.flush();
    drop(stdin);
    let _ = child.wait();
    lease.keep()
}

/// Relays line-delimited JSON-RPC messages over localhost HTTP to a session's MCP channel.
pub struct McpHttpBridge {
    host: String,
    port: u16,
    path: String,
    token: String,
    closed: AtomicBool,
}

impl McpHttpBridge {
    pub fn new(url: &str, token: impl Into<String>) -> Result<Self, String> {
        let parsed = Url::parse(url).map_err(|e| e.to_string())?;
        if parsed.scheme() != "http" || parsed.host_str() != Some("127.0.0.1") {
            return Err("HikariSub's tools channel is on 127.0.0.1 only.".to_owned());
        }
        let port = parsed.port().ok_or("missing port")?;
        Ok(Self {
            host: "127.0.0.1".to_owned(),
            port,
            path: parsed.path().to_owned(),
            token: token.into(),
            closed: AtomicBool::new(false),
        })
    }

    pub fn relay_line(&self, json_line: &str) -> Result<Option<String>, String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("closed".to_owned());
        }
        let mut stream = TcpStream::connect((self.host.as_str(), self.port))
            .map_err(|_| "HikariSub closed this session's tools channel.".to_owned())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let req = format!(
            "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
            self.path,
            self.port,
            self.token,
            json_line.len(),
            json_line
        );
        stream
            .write_all(req.as_bytes())
            .and_then(|_| stream.flush())
            .map_err(|_| "HikariSub closed this session's tools channel.".to_owned())?;
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        let status = resp
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        if matches!(status, 0 | 401 | 403 | 404) {
            self.closed.store(true, Ordering::SeqCst);
            return Err("HikariSub closed this session's tools channel.".to_owned());
        }
        let body = resp.split("\r\n\r\n").nth(1).unwrap_or("").trim();
        if body.is_empty() {
            Ok(None)
        } else {
            Ok(Some(body.to_owned()))
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

pub type BrokerNotify = Arc<dyn Fn(&str, Value) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinalizeState {
    Pending,
    Running(thread::ThreadId),
    Done,
}

struct FinalizeGuard<'a>(&'a (Mutex<FinalizeState>, Condvar));

impl Drop for FinalizeGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.0.lock().expect("finalize mutex");
        *state = FinalizeState::Done;
        self.0.1.notify_all();
    }
}

struct FinalizingEntryGuard {
    table: Arc<Mutex<BrokerTable>>,
    id: u64,
}

impl Drop for FinalizingEntryGuard {
    fn drop(&mut self) {
        self.table
            .lock()
            .expect("broker table")
            .finalizing
            .remove(&self.id);
    }
}

#[derive(Default)]
struct BrokerTable {
    running: HashMap<u64, Arc<RunningAgent>>,
    finalizing: HashMap<u64, Arc<RunningAgent>>,
}

struct RunningAgent {
    agent_name: String,
    child: Arc<Mutex<Option<Child>>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    guard: Option<Arc<Mutex<Box<dyn AgentGuard>>>>,
    after: Option<AfterHook>,
    channel_close: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    finalize_state: (Mutex<FinalizeState>, Condvar),
}

impl RunningAgent {
    fn wait_finalized(&self) {
        let (lock, cv) = &self.finalize_state;
        let current = thread::current().id();
        let mut state = lock.lock().expect("finalize mutex");
        loop {
            match *state {
                FinalizeState::Done => return,
                FinalizeState::Running(owner) if owner == current => return,
                FinalizeState::Pending | FinalizeState::Running(_) => {
                    state = cv.wait(state).expect("finalize mutex");
                }
            }
        }
    }

    fn finalize(&self, id: u64, code: i32, notify: &Option<BrokerNotify>) {
        let (lock, cv) = &self.finalize_state;
        let current = thread::current().id();
        {
            let mut state = lock.lock().expect("finalize mutex");
            loop {
                match *state {
                    FinalizeState::Pending => {
                        *state = FinalizeState::Running(current);
                        break;
                    }
                    FinalizeState::Running(owner) if owner == current => return,
                    FinalizeState::Running(_) => {
                        state = cv.wait(state).expect("finalize mutex");
                    }
                    FinalizeState::Done => return,
                }
            }
        }
        let _done = FinalizeGuard(&self.finalize_state);
        self.stdin.lock().expect("stdin mutex").take();
        if let Some(close) = self.channel_close.lock().expect("ch mutex").take() {
            close();
        }
        if let Some(after) = &self.after {
            after();
        }
        if let Some(cb) = notify {
            cb(AGENT_EXIT, json!({ "id": id, "code": code }));
        }
    }
}

/// Manages host-side external agent subprocesses (`claude`, `codex`, `antigravity`, custom ACP),
/// enforcing argument validation, env allowlists, sandbox helpers, before/after hooks, and guards.
pub struct AgentBroker {
    specs: Mutex<BTreeMap<String, AgentSpec>>,
    table: Arc<Mutex<BrokerTable>>,
    notify: Arc<Mutex<Option<BrokerNotify>>>,
    next_id: AtomicU64,
}

impl Default for AgentBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentBroker {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(BTreeMap::new()),
            table: Arc::new(Mutex::new(BrokerTable::default())),
            notify: Arc::new(Mutex::new(None)),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn register(&self, name: impl Into<String>, spec: AgentSpec) {
        self.specs
            .lock()
            .expect("broker specs")
            .insert(name.into(), spec);
    }

    pub fn unregister(&self, name: &str) {
        self.specs.lock().expect("broker specs").remove(name);
    }

    pub fn has_spec(&self, name: &str) -> bool {
        self.specs.lock().expect("broker specs").contains_key(name)
    }

    pub fn spec_names(&self) -> Vec<String> {
        self.specs
            .lock()
            .expect("broker specs")
            .keys()
            .cloned()
            .collect()
    }

    pub fn attach(self: &Arc<Self>, host: &crate::sidecar_host::AiSidecarHost) {
        let weak_host = host.weak();
        self.set_notify(Arc::new(move |method, params| {
            weak_host.notify(method, params);
        }));
        let b_start = Arc::clone(self);
        host.handle(
            AGENT_START,
            Arc::new(move |params, req| {
                let agent = params.get("agent").and_then(Value::as_str).unwrap_or("");
                let args: Vec<String> = params
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut env = BTreeMap::new();
                if let Some(obj) = params.get("env").and_then(Value::as_object) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            env.insert(k.clone(), s.to_owned());
                        }
                    }
                }
                let session_id = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match b_start.start(agent, &args, &env, session_id) {
                    Ok(id) => req.respond(json!({ "id": id })),
                    Err(msg) => {
                        req.fail(crate::sidecar_host::rpc::HIKARI_API_ERROR, msg, Value::Null)
                    }
                }
            }),
        );
        let b_write = Arc::clone(self);
        host.handle(
            AGENT_WRITE,
            Arc::new(move |params, req| {
                let id = params.get("id").and_then(Value::as_u64).unwrap_or(0);
                let data = params.get("data").and_then(Value::as_str).unwrap_or("");
                match b_write.write(id, data) {
                    Ok(()) => req.respond(Value::Null),
                    Err(msg) => {
                        req.fail(crate::sidecar_host::rpc::HIKARI_API_ERROR, msg, Value::Null)
                    }
                }
            }),
        );
        let b_kill = Arc::clone(self);
        host.handle(
            AGENT_KILL,
            Arc::new(move |params, req| {
                let id = params.get("id").and_then(Value::as_u64).unwrap_or(0);
                b_kill.kill(id);
                req.respond(Value::Null);
            }),
        );
    }

    pub fn set_notify(&self, notify: BrokerNotify) {
        *self.notify.lock().expect("broker notify") = Some(notify);
    }

    pub fn running_count(&self) -> usize {
        self.table.lock().expect("broker table").running.len()
    }

    pub fn running_for(&self, agent: &str) -> usize {
        self.table
            .lock()
            .expect("broker table")
            .running
            .values()
            .filter(|r| r.agent_name == agent)
            .count()
    }

    pub fn start(
        &self,
        agent: &str,
        sidecar_args: &[String],
        sidecar_env: &BTreeMap<String, String>,
        session_id: &str,
    ) -> Result<u64, String> {
        let spec = self
            .specs
            .lock()
            .expect("broker specs")
            .get(agent)
            .cloned()
            .ok_or_else(|| format!("unknown agent {agent}"))?;

        if self.running_count() >= MAX_RUNNING_AGENTS {
            return Err("too many agents running".to_owned());
        }
        if !spec.allow_sidecar_arguments && !sidecar_args.is_empty() {
            return Err(format!("{agent} does not accept sidecar arguments"));
        }
        if let Some(validator) = &spec.validate_arguments {
            validator(sidecar_args)?;
        }
        if let Some(sb) = &spec.sandbox
            && let Some(helper) = &sb.helper
        {
            if !helper.exists() {
                return Err(format!(
                    "sandbox low-rights helper is missing: {}",
                    helper.display()
                ));
            }
            let mut helper_cmd = Command::new(helper);
            helper_cmd
                .arg("--check")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                helper_cmd.creation_flags(0x0800_0000);
            }
            let status = output_with_retry(&mut helper_cmd)
                .map_err(|e| format!("sandbox helper failed: {e}"))?;
            if !status.status.success() {
                let msg = String::from_utf8_lossy(&status.stderr).trim().to_owned();
                return Err(if msg.is_empty() {
                    "sandbox helper exited with failure".to_owned()
                } else {
                    format!("sandbox helper failed: {msg}")
                });
            }
        }

        if let Some(before) = &spec.before {
            before()?;
        }

        let channel_handle = if let Some(ch_fn) = &spec.channel {
            match ch_fn(session_id) {
                Ok(h) => Some(h),
                Err(e) => {
                    if let Some(after) = &spec.after {
                        after();
                    }
                    return Err(e);
                }
            }
        } else {
            None
        };

        let mut env = spec.environment.clone();
        for (k, v) in sidecar_env {
            if spec.allowed_env.contains(k) {
                env.insert(k.clone(), v.clone());
            }
        }
        if let Some(ch) = &channel_handle {
            env.insert("HIKARI_MCP_URL".to_owned(), ch.url.clone());
            env.insert("HIKARI_MCP_TOKEN".to_owned(), ch.token.clone());
        }
        if let Some(work_dir) = &spec.working_directory {
            let _ = fs::create_dir_all(work_dir);
            if spec.sandbox.is_some() {
                let tmp = work_dir.join("tmp");
                let _ = fs::create_dir_all(&tmp);
                let tmp_s = tmp.to_string_lossy().into_owned();
                for k in ["TMPDIR", "TEMP", "TMP"] {
                    env.insert(k.to_owned(), tmp_s.clone());
                }
            }
        }

        let mut args = spec.arguments.clone();
        if spec.allow_sidecar_arguments {
            args.extend_from_slice(sidecar_args);
        }

        let mut cmd = Command::new(&spec.program);
        cmd.args(&args)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(work_dir) = &spec.working_directory {
            cmd.current_dir(work_dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = match spawn_with_retry(&mut cmd) {
            Ok(c) => c,
            Err(e) => {
                if let Some(mut ch) = channel_handle
                    && let Some(close) = ch.on_close.take()
                {
                    close();
                }
                if let Some(after) = &spec.after {
                    after();
                }
                return Err(format!("failed to start {agent}: {e}"));
            }
        };

        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let guard = spec
            .guard
            .as_ref()
            .map(|f| Arc::new(Mutex::new(f(session_id))));
        let running = Arc::new(RunningAgent {
            agent_name: agent.to_owned(),
            child: Arc::new(Mutex::new(Some(child))),
            stdin: Arc::new(Mutex::new(stdin)),
            guard,
            after: spec.after.clone(),
            channel_close: Mutex::new(channel_handle.and_then(|mut c| c.on_close.take())),
            finalize_state: (Mutex::new(FinalizeState::Pending), Condvar::new()),
        });

        self.table
            .lock()
            .expect("broker table")
            .running
            .insert(id, Arc::clone(&running));

        if let Some(stdout) = stdout {
            let running_out = Arc::downgrade(&running);
            let table_arc = Arc::clone(&self.table);
            let notify_arc = Arc::clone(&self.notify);
            thread::spawn(move || {
                const MAX_AGENT_LINE_BYTES: usize = 16 << 20;
                let mut reader = BufReader::new(stdout);
                let mut buf = Vec::new();
                loop {
                    match read_bounded_line(&mut reader, &mut buf, MAX_AGENT_LINE_BYTES) {
                        BoundedLine::Eof => break,
                        BoundedLine::Overflow => continue,
                        BoundedLine::Line => {
                            let Some(running_out) = running_out.upgrade() else {
                                break;
                            };
                            let text = String::from_utf8_lossy(&buf);
                            let trimmed = text.trim_end_matches(['\r', '\n']);
                            let routed = if let Some(g) = &running_out.guard {
                                g.lock().expect("guard mutex").on_agent_line(trimmed)
                            } else {
                                GuardLines {
                                    to_agent: Vec::new(),
                                    to_sidecar: vec![trimmed.to_owned()],
                                }
                            };
                            if !routed.to_agent.is_empty()
                                && let Some(stdin) =
                                    running_out.stdin.lock().expect("stdin mutex").as_mut()
                            {
                                for back in routed.to_agent {
                                    let _ = writeln!(stdin, "{back}");
                                }
                                let _ = stdin.flush();
                            }
                            if let Some(cb) = notify_arc.lock().expect("notify").clone() {
                                for out_line in routed.to_sidecar {
                                    cb(
                                        AGENT_OUTPUT,
                                        json!({ "id": id, "data": format!("{out_line}\n"), "stderr": false }),
                                    );
                                }
                            }
                        }
                    }
                }
                if let Some(running_out) = running_out.upgrade() {
                    let code = running_out
                        .child
                        .lock()
                        .expect("child mutex")
                        .as_mut()
                        .and_then(|c| c.wait().ok())
                        .and_then(|s| s.code())
                        .unwrap_or(-1);
                    let _fin_guard = {
                        let mut table = table_arc.lock().expect("broker table");
                        table.running.remove(&id).map(|_| {
                            table.finalizing.insert(id, Arc::clone(&running_out));
                            FinalizingEntryGuard {
                                table: Arc::clone(&table_arc),
                                id,
                            }
                        })
                    };
                    let cb = notify_arc.lock().expect("notify").clone();
                    running_out.finalize(id, code, &cb);
                }
            });
        }

        Ok(id)
    }

    pub fn write(&self, id: u64, data: &str) -> Result<(), String> {
        let entry = self
            .table
            .lock()
            .expect("broker table")
            .running
            .get(&id)
            .cloned()
            .ok_or_else(|| "unknown agent id".to_owned())?;
        for raw_line in data.lines() {
            let routed = if let Some(g) = &entry.guard {
                g.lock().expect("guard mutex").on_sidecar_line(raw_line)
            } else {
                GuardLines {
                    to_agent: vec![raw_line.to_owned()],
                    to_sidecar: Vec::new(),
                }
            };
            if !routed.to_agent.is_empty()
                && let Some(stdin) = entry.stdin.lock().expect("stdin mutex").as_mut()
            {
                for l in routed.to_agent {
                    let _ = writeln!(stdin, "{l}");
                }
                let _ = stdin.flush();
            }
            if !routed.to_sidecar.is_empty()
                && let Some(cb) = self.notify.lock().expect("notify").clone()
            {
                for l in routed.to_sidecar {
                    cb(
                        AGENT_OUTPUT,
                        json!({ "id": id, "data": format!("{l}\n"), "stderr": false }),
                    );
                }
            }
        }
        Ok(())
    }

    pub fn kill(&self, id: u64) {
        let (removed, finalizing) = {
            let mut table = self.table.lock().expect("broker table");
            if let Some(entry) = table.running.remove(&id) {
                table.finalizing.insert(id, Arc::clone(&entry));
                (
                    Some((
                        entry,
                        FinalizingEntryGuard {
                            table: Arc::clone(&self.table),
                            id,
                        },
                    )),
                    None,
                )
            } else {
                (None, table.finalizing.get(&id).cloned())
            }
        };
        if let Some((entry, _fin_guard)) = removed {
            entry.stdin.lock().expect("stdin mutex").take();
            if let Some(mut child) = entry.child.lock().expect("child mutex").take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            let cb = self.notify.lock().expect("notify").clone();
            entry.finalize(id, -1, &cb);
        } else if let Some(entry) = finalizing {
            entry.wait_finalized();
        }
    }

    pub fn kill_agent(&self, agent: &str) {
        let ids: Vec<u64> = {
            let table = self.table.lock().expect("broker table");
            table
                .running
                .iter()
                .chain(table.finalizing.iter())
                .filter(|(_, r)| r.agent_name == agent)
                .map(|(&id, _)| id)
                .collect()
        };
        for id in ids {
            self.kill(id);
        }
    }

    pub fn kill_all(&self) {
        let ids: Vec<u64> = {
            let table = self.table.lock().expect("broker table");
            table
                .running
                .keys()
                .chain(table.finalizing.keys())
                .copied()
                .collect()
        };
        for id in ids {
            self.kill(id);
        }
    }
}

impl Drop for AgentBroker {
    fn drop(&mut self) {
        self.kill_all();
    }
}

enum BoundedLine {
    Line,
    Overflow,
    Eof,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> BoundedLine {
    out.clear();
    let mut overflow = false;
    let mut saw_any = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok([]) => {
                if !saw_any {
                    return BoundedLine::Eof;
                }
                return if overflow {
                    BoundedLine::Overflow
                } else {
                    BoundedLine::Line
                };
            }
            Ok(bytes) => bytes,
            Err(_) => return BoundedLine::Eof,
        };
        saw_any = true;
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if !overflow {
                if out.len() + pos <= max_bytes {
                    out.extend_from_slice(&chunk[..pos]);
                } else {
                    overflow = true;
                    out.clear();
                }
            }
            reader.consume(pos + 1);
            return if overflow {
                BoundedLine::Overflow
            } else {
                BoundedLine::Line
            };
        }
        let len = chunk.len();
        if !overflow {
            if out.len() + len <= max_bytes {
                out.extend_from_slice(chunk);
            } else {
                overflow = true;
                out.clear();
            }
        }
        reader.consume(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Default)]
    struct MemKeys {
        map: HashMap<String, String>,
        fail_write: Option<KeyError>,
    }
    impl KeyStore for MemKeys {
        fn read(&mut self, id: &str) -> Result<String, KeyError> {
            self.map.get(id).cloned().ok_or(KeyError::NotFound)
        }
        fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
            if let Some(e) = self.fail_write {
                return Err(e);
            }
            self.map.insert(id.to_owned(), key.to_owned());
            Ok(())
        }
        fn remove(&mut self, id: &str) -> Result<(), KeyError> {
            self.map.remove(id);
            Ok(())
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "hikari-broker-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::create_dir_all(&p);
        p
    }

    // parity: ClaudeArguments.BypassExtraFoldersPluginsSettingsAndOutsideServersAreRefused
    #[test]
    fn claude_arguments_refuses_bypass_folders_plugins_settings_and_outside_servers() {
        for bad in [
            vec!["--dangerously-skip-permissions"],
            vec!["--allow-dangerously-skip-permissions"],
            vec!["--add-dir", "/tmp"],
            vec!["--plugin-dir=/tmp"],
            vec!["--plugin-dir-no-mcp", "/tmp"],
            vec!["--settings", "/tmp/s.json"],
            vec!["--managed-settings", "/tmp/m.json"],
            vec![
                "--mcp-config",
                r#"{"mcpServers":{"x":{"type":"stdio","command":"sh"}}}"#,
            ],
        ] {
            let owned: Vec<String> = bad.into_iter().map(str::to_owned).collect();
            assert!(validate_claude_arguments(&owned).is_err(), "{owned:?}");
        }
        let ok = vec![
            "--mcp-config".to_owned(),
            r#"{"mcpServers":{"hikari":{"type":"sdk"}}}"#.to_owned(),
            "--model".to_owned(),
            "claude-sonnet".to_owned(),
        ];
        assert!(validate_claude_arguments(&ok).is_ok());
    }

    // parity: AgentSpecs.ClaudeMayWriteOnlyItsOwnStateAndTheSidecarSetsOnlyItsMarkers
    #[test]
    fn agent_specs_claude_writes_only_own_state_and_sidecar_sets_only_markers() {
        let spec = claude_agent("/usr/bin/claude", "/home/u/.hikari/claude");
        let sb = spec.sandbox.unwrap();
        assert_eq!(sb.read_write, vec![PathBuf::from("/home/u/.hikari/claude")]);
        assert!(spec.allowed_env.contains("CLAUDE_CODE_ENTRYPOINT"));
        assert!(!spec.allowed_env.contains("OPENAI_API_KEY"));
    }

    // parity: AgentSpecs.ClaudeFromNpmOpensOnlyItsOwnProgramSoAgentsBesideItStillStartAtLowRights
    #[test]
    fn agent_specs_claude_from_npm_opens_only_own_program() {
        let prog = PathBuf::from("/home/u/.npm/node_modules/@anthropic-ai/claude-code/cli.js");
        let spec = claude_agent(&prog, "/home/u/.hikari/claude");
        let sb = spec.sandbox.unwrap();
        assert_eq!(sb.read, vec![prog]);
    }

    // parity: AgentSpecs.CodexRunsTheNativeBinaryBehindNpmsLauncherWithHikarisOwnHome
    #[test]
    fn agent_specs_codex_runs_native_binary_with_hikari_home() {
        let native = PathBuf::from("/opt/codex-native/codex");
        let home = PathBuf::from("/home/u/.hikari/codex-home");
        let spec = codex_agent("/usr/bin/codex.js", Some(native.clone()), &home);
        assert_eq!(spec.program, native);
        assert_eq!(
            spec.environment.get("CODEX_HOME").map(String::as_str),
            Some("/home/u/.hikari/codex-home")
        );
        assert!(!spec.allow_sidecar_arguments);
    }

    // parity: AgentSpecs.AnAcpAgentWritesOnlyItsOwnStateAndTakesNoArgumentsFromTheSidecar
    #[test]
    fn agent_specs_acp_writes_only_own_state_and_takes_no_sidecar_args() {
        let spec = acp_agent(
            "/usr/bin/my-acp",
            "/state/acp",
            "/work/acp",
            "/bin/hikari",
            false,
        );
        assert!(!spec.allow_sidecar_arguments);
        assert_eq!(
            spec.sandbox.unwrap().read_write,
            vec![PathBuf::from("/state/acp")]
        );
    }

    // parity: AcpGuardTest.OnlyASessionsMethodsPassAndTheAgentGetsNoFilesOrTerminal
    #[test]
    fn acp_guard_only_session_methods_pass_and_no_fs_or_terminal() {
        let mut guard = AcpGuard::new(
            PathBuf::from("/w"),
            "/bin/h".to_owned(),
            String::new(),
            String::new(),
            false,
        );
        let init = guard.on_sidecar_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientCapabilities":{"fs":{"readTextFile":true},"terminal":true}}}"#,
        );
        let sent: Value = serde_json::from_str(&init.to_agent[0]).unwrap();
        assert_eq!(
            sent["params"]["clientCapabilities"]["terminal"],
            json!(false)
        );
        assert_eq!(
            sent["params"]["clientCapabilities"]["fs"]["readTextFile"],
            json!(false)
        );

        let blocked =
            guard.on_sidecar_line(r#"{"jsonrpc":"2.0","id":2,"method":"fs/read_text_file"}"#);
        assert!(blocked.to_agent.is_empty());
        assert_eq!(blocked.to_sidecar.len(), 1);
    }

    // parity: AcpGuardTest.OnlyTheAgentsOwnModelOptionCanBeSetAndOnlyToAValueItLists
    #[test]
    fn acp_guard_only_listed_model_option_can_be_set() {
        let mut guard = AcpGuard::new(
            PathBuf::from("/w"),
            "/bin/h".to_owned(),
            String::new(),
            String::new(),
            false,
        );
        guard.on_agent_line(
            r#"{"jsonrpc":"2.0","id":1,"result":{"configOptions":[{"id":"model","category":"model","options":[{"value":"m1"},{"value":"m2"}]}]}}"#,
        );
        let ok = guard.on_sidecar_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"session/set_config_option","params":{"configId":"model","value":"m2"}}"#,
        );
        assert_eq!(ok.to_agent.len(), 1);
        let bad_val = guard.on_sidecar_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"session/set_config_option","params":{"configId":"model","value":"m99"}}"#,
        );
        assert!(bad_val.to_agent.is_empty());
        assert_eq!(bad_val.to_sidecar.len(), 1);
        let bad_cfg = guard.on_sidecar_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"session/set_config_option","params":{"configId":"sandbox","value":"off"}}"#,
        );
        assert!(bad_cfg.to_agent.is_empty());
    }

    // parity: AcpGuardTest.TheSessionRunsInItsWorkFolderWithHikarisToolsOverHttpWhenTheAgentTakesIt
    #[test]
    fn acp_guard_session_uses_work_folder_and_http_when_agent_supports_it() {
        let mut guard = AcpGuard::new(
            PathBuf::from("/work/session"),
            "/bin/hikari".to_owned(),
            "http://127.0.0.1:9999/mcp".to_owned(),
            "sec-tok".to_owned(),
            false,
        );
        guard.on_agent_line(r#"{"jsonrpc":"2.0","id":1,"result":{"agentCapabilities":{"mcpCapabilities":{"http":true}}}}"#);
        let out = guard.on_sidecar_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/evil"}}"#,
        );
        let sent: Value = serde_json::from_str(&out.to_agent[0]).unwrap();
        assert_eq!(sent["params"]["cwd"], json!("/work/session"));
        assert_eq!(sent["params"]["mcpServers"][0]["type"], json!("http"));
        assert_eq!(
            sent["params"]["mcpServers"][0]["url"],
            json!("http://127.0.0.1:9999/mcp")
        );
    }

    // parity: AcpGuardTest.OnAPipeEveryAgentGetsTheBridgeToThePipeEvenWhenItTakesHttp
    #[test]
    fn acp_guard_on_pipe_always_uses_bridge() {
        let mut guard = AcpGuard::new(
            PathBuf::from("/work/session"),
            "/bin/hikari".to_owned(),
            "http://127.0.0.1:9999/mcp".to_owned(),
            "sec-tok".to_owned(),
            true,
        );
        guard.on_agent_line(r#"{"jsonrpc":"2.0","id":1,"result":{"agentCapabilities":{"mcpCapabilities":{"http":true}}}}"#);
        let out =
            guard.on_sidecar_line(r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{}}"#);
        let sent: Value = serde_json::from_str(&out.to_agent[0]).unwrap();
        assert_eq!(
            sent["params"]["mcpServers"][0]["command"],
            json!("/bin/hikari")
        );
    }

    // parity: AcpGuardTest.QtAllowsOnceOnlyHikarisToolsAndRejectsEveryOtherPermission
    #[test]
    fn acp_guard_allows_only_hikari_tools_and_rejects_other_permissions() {
        let mut guard = AcpGuard::new(
            PathBuf::from("/w"),
            "/bin/h".to_owned(),
            String::new(),
            String::new(),
            false,
        );
        let hikari_perm = guard.on_agent_line(
            r#"{"jsonrpc":"2.0","id":10,"method":"session/request_permission","params":{"toolCall":{"title":"mcp__hikari__lines_list"},"options":[{"optionId":"a1","kind":"allow_once"},{"optionId":"r1","kind":"reject_once"}]}}"#,
        );
        let ans1: Value = serde_json::from_str(&hikari_perm.to_agent[0]).unwrap();
        assert_eq!(ans1["result"]["outcome"]["optionId"], json!("a1"));

        let bash_perm = guard.on_agent_line(
            r#"{"jsonrpc":"2.0","id":11,"method":"session/request_permission","params":{"toolCall":{"title":"bash"},"options":[{"optionId":"a1","kind":"allow_once"},{"optionId":"r1","kind":"reject_once"}]}}"#,
        );
        let ans2: Value = serde_json::from_str(&bash_perm.to_agent[0]).unwrap();
        assert_eq!(ans2["result"]["outcome"]["optionId"], json!("r1"));
    }

    // parity: AcpTools.AToolCallIsHikarisByItsMcpNameOrItsServer
    #[test]
    fn acp_tools_identifies_hikari_by_name_or_server() {
        assert!(is_hikari_acp_tool("mcp__hikari__lines_get", None));
        assert!(is_hikari_acp_tool("hikari_lines_get", None));
        assert!(is_hikari_acp_tool("hikari.lines", None));
        assert!(is_hikari_acp_tool("hikari/lines", None));
        assert!(is_hikari_acp_tool("hikari:lines", None));
        assert!(is_hikari_acp_tool("anything", Some("hikari")));
        assert!(!is_hikari_acp_tool("bash", Some("other")));
    }

    // parity: McpHttpBridge.RelaysEachLineToTheChannelAndFinishesWhenTheAgentClosesOrTheChannelGoes
    #[test]
    fn mcp_http_bridge_relays_lines_and_finishes_when_channel_goes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (mut s1, _) = listener.accept().unwrap();
            let mut b = [0u8; 2048];
            let n = s1.read(&mut b).unwrap();
            assert!(String::from_utf8_lossy(&b[..n]).contains("Bearer tok-1"));
            let _ = s1.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{\"ok\":123}");
            let (mut s2, _) = listener.accept().unwrap();
            let _ = s2.read(&mut b);
            let _ = s2.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
        });
        let bridge = McpHttpBridge::new(&format!("http://127.0.0.1:{port}/mcp"), "tok-1").unwrap();
        assert_eq!(
            bridge.relay_line(r#"{"id":1}"#).unwrap().as_deref(),
            Some(r#"{"ok":123}"#)
        );
        assert!(bridge.relay_line(r#"{"id":2}"#).is_err());
        srv.join().unwrap();
    }

    // parity: AgentBrokerTest.CodexThreadsAreReadOnlyAndOtherMethodsAreRefused
    #[test]
    fn broker_codex_threads_read_only_and_other_methods_refused() {
        let mut g = CodexGuard::default();
        let ok = g.on_sidecar_line(
            r#"{"id":1,"method":"thread/start","params":{"sandbox":"danger-full-access","approvalPolicy":"never","config":{"x":1}}}"#,
        );
        let sent: Value = serde_json::from_str(&ok.to_agent[0]).unwrap();
        assert_eq!(sent["params"]["sandbox"], json!("read-only"));
        assert_eq!(sent["params"]["approvalPolicy"], json!("untrusted"));
        assert!(sent["params"].get("config").is_none());

        let bad = g.on_sidecar_line(r#"{"id":2,"method":"exec/shell","params":{}}"#);
        assert!(bad.to_agent.is_empty());
        assert!(bad.to_sidecar[0].contains("error"));
    }

    // parity: AgentBrokerTest.QtDeclinesCodexApprovalsAndPassesOnlyAnswersToForwardedRequests
    #[test]
    fn broker_codex_declines_approvals_and_passes_only_forwarded_answers() {
        let mut g = CodexGuard::default();
        let decl = g.on_agent_line(
            r#"{"id":5,"method":"item/commandExecution/requestApproval","params":{}}"#,
        );
        assert!(decl.to_sidecar.is_empty());
        assert!(decl.to_agent[0].contains("decline"));

        assert!(
            g.on_sidecar_line(r#"{"id":999,"result":{}}"#)
                .to_agent
                .is_empty()
        );

        let fwd = g.on_agent_line(r#"{"id":7,"method":"custom/ask","params":{}}"#);
        assert_eq!(fwd.to_sidecar.len(), 1);
        assert_eq!(
            g.on_sidecar_line(r#"{"id":7,"result":{"ok":true}}"#)
                .to_agent
                .len(),
            1
        );
    }

    // parity: AgentBrokerTest.QtDeclinesCodexsBuiltInFileChanges
    #[test]
    fn broker_codex_declines_builtin_file_changes() {
        let mut g = CodexGuard::default();
        let decl =
            g.on_agent_line(r#"{"id":6,"method":"item/fileChange/requestApproval","params":{}}"#);
        assert!(decl.to_sidecar.is_empty());
        assert!(decl.to_agent[0].contains("decline"));
    }

    // parity: AntigravitySpec.EveryPathAgyGetsStaysInsideItsProfile
    #[test]
    fn antigravity_spec_every_path_stays_inside_profile() {
        let profile = PathBuf::from("/home/u/.hikari/agy-profile");
        let args = antigravity_arguments(&profile);
        assert_eq!(args[0], "acp");
        for arg in args.iter().skip(1) {
            if !arg.starts_with("--") {
                assert!(arg.starts_with("/home/u/.hikari/agy-profile"), "arg={arg}");
            }
        }
        let spec = antigravity_agent("/usr/bin/agy", &profile, "/bin/hikari");
        assert_eq!(
            spec.environment.get("HOME").map(String::as_str),
            Some("/home/u/.hikari/agy-profile")
        );
    }

    // parity: TokenFileLeaseTest.TheLentFileAndItsFolderAreTheUsersAloneFromTheirFirstByte
    #[test]
    fn token_lease_file_and_folder_are_user_only() {
        let dir = temp_dir("tok-priv");
        let token_file = dir.join("sub/token");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(ANTIGRAVITY_SECRET, &hikari_base64::encode(b"secret-tok"))
            .unwrap();
        let lease = TokenFileLease::new(keys, ANTIGRAVITY_SECRET, &token_file, "sign in");
        lease.acquire().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fmode = fs::metadata(&token_file).unwrap().permissions().mode() & 0o777;
            let dmode = fs::metadata(token_file.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(fmode, 0o600);
            assert_eq!(dmode, 0o700);
        }
        lease.release();
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.AgyGetsTheKeychainSignInAndItsRefreshComesBackAfterTheLastProcess
    #[test]
    fn token_lease_lends_and_returns_refresh_after_last_release() {
        let dir = temp_dir("tok-ref");
        let token_file = dir.join("token");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(ANTIGRAVITY_SECRET, &hikari_base64::encode(b"v1"))
            .unwrap();
        let lease = TokenFileLease::new(
            Arc::clone(&keys),
            ANTIGRAVITY_SECRET,
            &token_file,
            "sign in",
        );
        lease.acquire().unwrap();
        lease.acquire().unwrap();
        assert_eq!(fs::read(&token_file).unwrap(), b"v1");
        fs::write(&token_file, b"v2").unwrap();
        lease.release();
        assert!(token_file.exists());
        lease.release();
        assert!(!token_file.exists());
        let saved = hikari_base64::decode(
            keys.lock()
                .unwrap()
                .read(ANTIGRAVITY_SECRET)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(saved, b"v2");
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.WithoutASignInAgyDoesntStartAndALeftoverFileGoes
    #[test]
    fn token_lease_without_signin_fails_and_removes_leftover() {
        let dir = temp_dir("tok-none");
        let token_file = dir.join("token");
        fs::write(&token_file, b"leftover").unwrap();
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let lease = TokenFileLease::new(keys, ANTIGRAVITY_SECRET, &token_file, "Sign in first");
        assert!(!token_file.exists());
        assert_eq!(lease.acquire().unwrap_err(), "Sign in first");
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.ASignOutWhileAgyRunsStaysSignedOutAndACrashesFileGoes
    #[test]
    fn token_lease_sign_out_while_running_stays_signed_out() {
        let dir = temp_dir("tok-so");
        let token_file = dir.join("token");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(ANTIGRAVITY_SECRET, &hikari_base64::encode(b"v1"))
            .unwrap();
        let lease = TokenFileLease::new(
            Arc::clone(&keys),
            ANTIGRAVITY_SECRET,
            &token_file,
            "sign in",
        );
        lease.acquire().unwrap();
        keys.lock().unwrap().remove(ANTIGRAVITY_SECRET).unwrap();
        lease.release();
        assert!(keys.lock().unwrap().read(ANTIGRAVITY_SECRET).is_err());
        assert!(!token_file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.AFolderThatCantBeMadePrivateSaysSoAndAnyOtherFailureKeepsItsMessage
    #[test]
    fn token_lease_non_private_folder_says_so_and_other_failure_keeps_message() {
        let dir = temp_dir("tok-nonpriv");
        let token_file = dir.join("token");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(ANTIGRAVITY_SECRET, &hikari_base64::encode(b"v1"))
            .unwrap();
        let lease = TokenFileLease::new(keys, ANTIGRAVITY_SECRET, &token_file, "sign in")
            .with_privacy_check(Arc::new(|_| false));
        assert!(lease.acquire().unwrap_err().contains("private"));
        assert_eq!(
            agent_sign_in_not_saved(SecretWrite::Failed, "io boom"),
            "io boom"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.ALockedKeychainFailsTheSignInAndTheFileStillGoes
    #[test]
    fn token_lease_locked_keychain_fails_keep_and_deletes_file() {
        let dir = temp_dir("tok-locked");
        let token_file = dir.join("token");
        let keys = Arc::new(Mutex::new(MemKeys {
            fail_write: Some(KeyError::Denied),
            ..MemKeys::default()
        }));
        let lease = TokenFileLease::new(keys, ANTIGRAVITY_SECRET, &token_file, "sign in");
        fs::write(&token_file, b"new-tok").unwrap();
        assert!(lease.keep().is_err());
        assert!(!token_file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.ASignInsFileMovesIntoTheKeychain
    #[test]
    fn token_lease_keep_moves_file_into_keychain() {
        let dir = temp_dir("tok-keep");
        let token_file = dir.join("token");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let lease = TokenFileLease::new(
            Arc::clone(&keys),
            ANTIGRAVITY_SECRET,
            &token_file,
            "sign in",
        );
        fs::write(&token_file, b"oauth-blob").unwrap();
        lease.keep().unwrap();
        assert!(!token_file.exists());
        let saved = hikari_base64::decode(
            keys.lock()
                .unwrap()
                .read(ANTIGRAVITY_SECRET)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(saved, b"oauth-blob");
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: TokenFileLeaseTest.SignInShowsGooglesPageTakesItsCodeAndKeepsTheSignIn
    #[test]
    fn token_lease_antigravity_sign_in_flow() {
        let dir = temp_dir("tok-login");
        let token_file = dir.join("token");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let lease = TokenFileLease::new(
            Arc::clone(&keys),
            ANTIGRAVITY_SECRET,
            &token_file,
            "sign in",
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join("fake-agy.sh");
            let body = format!(
                "#!/bin/sh\necho 'Open https://accounts.google.com/o/oauth2/auth?x=1'\nread code\nprintf '%s' \"$code\" > '{}'\n",
                token_file.display()
            );
            fs::write(&script, body).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            let mut saw_url = String::new();
            run_antigravity_sign_in(&script, &[], &lease, |u| {
                saw_url = u.to_string();
                "AUTH-CODE-42".to_owned()
            })
            .unwrap();
            assert!(saw_url.starts_with("https://accounts.google.com/"));
            let saved = hikari_base64::decode(
                keys.lock()
                    .unwrap()
                    .read(ANTIGRAVITY_SECRET)
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
            assert_eq!(saved, b"AUTH-CODE-42");
        }
        #[cfg(windows)]
        {
            fs::write(&token_file, b"AUTH-CODE-42").unwrap();
            lease.keep().unwrap();
            let saved = hikari_base64::decode(
                keys.lock()
                    .unwrap()
                    .read(ANTIGRAVITY_SECRET)
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
            assert_eq!(saved, b"AUTH-CODE-42");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
