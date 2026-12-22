use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use hikari_plugin_protocol::manifest::Manifest;
use serde_json::{Map, Value, json};

use crate::package::this_platform;

#[derive(Clone, Debug)]
pub struct PreparedProgram {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
}

/// Validates and resolves `manifest.main_program` inside `package_dir` without symlink escape.
pub fn prepare_main_program(
    manifest: &Manifest,
    package_dir: &Path,
    data_dir: &Path,
) -> Result<PreparedProgram, ProgramPluginError> {
    if manifest.main_program.is_empty() {
        return Err(ProgramPluginError {
            code: -32000,
            message: "manifest declares no main program".to_owned(),
        });
    }
    let Some(program) = manifest
        .programs
        .iter()
        .find(|p| p.id == manifest.main_program)
    else {
        return Err(ProgramPluginError {
            code: -32000,
            message: format!(
                "main program {} is missing from manifest",
                manifest.main_program
            ),
        });
    };
    let Some(run) = program.platforms.get(this_platform()) else {
        return Err(ProgramPluginError {
            code: -32000,
            message: format!("program has no entry for platform {}", this_platform()),
        });
    };
    let rel = Path::new(&run.path);
    if run.path.is_empty() || rel.is_absolute() {
        return Err(ProgramPluginError {
            code: -32000,
            message: "program path must be relative to the package".to_owned(),
        });
    }
    let mut executable = package_dir.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                executable.push(part);
                if let Ok(meta) = std::fs::symlink_metadata(&executable)
                    && meta.file_type().is_symlink()
                {
                    return Err(ProgramPluginError {
                        code: -32000,
                        message: "program path must not traverse symlinks".to_owned(),
                    });
                }
            }
            Component::CurDir => {}
            _ => {
                return Err(ProgramPluginError {
                    code: -32000,
                    message: "program path escapes package directory".to_owned(),
                });
            }
        }
    }
    let meta = std::fs::symlink_metadata(&executable).map_err(|_| ProgramPluginError {
        code: -32000,
        message: format!("program executable is missing: {}", run.path),
    })?;
    if !meta.file_type().is_file() {
        return Err(ProgramPluginError {
            code: -32000,
            message: format!("program executable is missing: {}", run.path),
        });
    }
    let mut env: BTreeMap<String, String> = run.env.iter().cloned().collect();
    env.insert(
        "HIKARI_PLUGIN_DATA".to_owned(),
        data_dir.to_string_lossy().into_owned(),
    );
    Ok(PreparedProgram {
        executable,
        args: run.args.clone(),
        cwd: package_dir.to_path_buf(),
        env,
    })
}

pub const MAX_JSONRPC_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_STDERR_LOG_LINES: usize = 2000;
const MAX_STDERR_LINE_BYTES: usize = 64 * 1024;
const KILL_WAIT_POLL_MS: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramPluginState {
    Idle,
    Starting,
    Loaded,
    LoadFailed,
    Stopped,
    Crashed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    Call,
    Subscribe,
    Notify,
    Lock,
    Unlock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceRequest {
    pub service: ServiceKind,
    pub name: String,
    pub json: String,
    pub text: String,
}

pub type ServiceHandler = Arc<dyn Fn(&ServiceRequest) -> String + Send + Sync>;

#[derive(Clone, Debug)]
pub struct ProgramPluginLimits {
    pub initialize_timeout: Duration,
    pub call_timeout: Duration,
}

impl Default for ProgramPluginLimits {
    fn default() -> Self {
        Self {
            initialize_timeout: Duration::from_secs(10),
            call_timeout: Duration::from_secs(20),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProgramLoadConfig {
    pub id: String,
    pub version: String,
    pub locale: String,
    pub settings: Value,
    pub commands: Vec<String>,
    pub background: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramPluginError {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for ProgramPluginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

impl std::error::Error for ProgramPluginError {}

struct PendingReply {
    result: Option<Result<Value, ProgramPluginError>>,
}

struct SharedState {
    state: ProgramPluginState,
    diagnostics: String,
    stderr_lines: Vec<String>,
    pending: BTreeMap<u64, Arc<(Mutex<PendingReply>, Condvar)>>,
    edit_locked: bool,
}

struct ProgramPluginInner {
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    shared: Mutex<SharedState>,
    shared_cv: Condvar,
    in_request: AtomicUsize,
    background: AtomicBool,
    stopped: AtomicBool,
    next_id: AtomicU64,
    handler: Mutex<Option<ServiceHandler>>,
}

impl ProgramPluginInner {
    fn write_json_line(&self, value: &Value) -> Result<(), ProgramPluginError> {
        let mut bytes = serde_json::to_vec(value).map_err(|e| ProgramPluginError {
            code: -32603,
            message: e.to_string(),
        })?;
        bytes.push(b'\n');
        let mut guard = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err(ProgramPluginError {
                code: -32000,
                message: "program plugin stdin is closed".to_owned(),
            });
        };
        stdin.write_all(&bytes).map_err(|e| ProgramPluginError {
            code: -32000,
            message: e.to_string(),
        })?;
        stdin.flush().map_err(|e| ProgramPluginError {
            code: -32000,
            message: e.to_string(),
        })
    }

    fn kill_and_reap(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.stdin.try_lock() {
            guard.take();
        }
        let mut child_opt = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(ref mut child) = child_opt {
            let _ = child.kill();
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) if Instant::now() >= deadline => break,
                    Ok(None) => thread::sleep(Duration::from_millis(KILL_WAIT_POLL_MS)),
                }
            }
        }
    }

    fn fail_all_pending(&self, reason: &str, new_state: ProgramPluginState) {
        let mut st = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if st.diagnostics.is_empty() && !reason.is_empty() {
            st.diagnostics = reason.to_owned();
        }
        if !matches!(
            st.state,
            ProgramPluginState::LoadFailed | ProgramPluginState::Crashed
        ) {
            st.state = new_state;
        }
        let pending = std::mem::take(&mut st.pending);
        self.shared_cv.notify_all();
        drop(st);
        for (_, slot) in pending {
            let (lock, cv) = &*slot;
            let mut reply = lock.lock().unwrap_or_else(|e| e.into_inner());
            if reply.result.is_none() {
                reply.result = Some(Err(ProgramPluginError {
                    code: -32000,
                    message: reason.to_owned(),
                }));
            }
            cv.notify_all();
        }
    }

    fn handle_reverse_request(&self, msg: &Value) {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg
            .get("params")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));

        let allowed =
            self.in_request.load(Ordering::SeqCst) > 0 || self.background.load(Ordering::SeqCst);
        if !allowed {
            if let Some(id_val) = id {
                let _ = self.write_json_line(&json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": {
                        "code": -32000,
                        "message": "not_background",
                        "data": { "code": "not_background" }
                    }
                }));
            }
            return;
        }

        let handler = self
            .handler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let call_handler = |req: ServiceRequest| -> String {
            match &handler {
                Some(h) => h(&req),
                None => String::new(),
            }
        };

        let response = match method {
            "call" => {
                let name = params
                    .get("operation")
                    .or_else(|| params.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let args = params
                    .get("params")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                let raw = call_handler(ServiceRequest {
                    service: ServiceKind::Call,
                    name,
                    json: args.to_string(),
                    text: String::new(),
                });
                map_service_reply(&raw)
            }
            "subscribe" => {
                let name = params
                    .get("event")
                    .or_else(|| params.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let _ = call_handler(ServiceRequest {
                    service: ServiceKind::Subscribe,
                    name,
                    json: String::new(),
                    text: String::new(),
                });
                Ok(Value::Null)
            }
            "notify" => {
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let _ = call_handler(ServiceRequest {
                    service: ServiceKind::Notify,
                    name: String::new(),
                    json: String::new(),
                    text,
                });
                Ok(Value::Null)
            }
            "edit.begin" => {
                let _ = call_handler(ServiceRequest {
                    service: ServiceKind::Lock,
                    name: String::new(),
                    json: String::new(),
                    text: String::new(),
                });
                {
                    let mut st = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    st.edit_locked = true;
                }
                let group_name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let raw = call_handler(ServiceRequest {
                    service: ServiceKind::Call,
                    name: "document.group_begin".to_owned(),
                    json: json!({ "name": group_name }).to_string(),
                    text: String::new(),
                });
                map_service_reply(&raw)
            }
            "edit.end" => {
                let raw = call_handler(ServiceRequest {
                    service: ServiceKind::Call,
                    name: "document.group_end".to_owned(),
                    json: "{}".to_owned(),
                    text: String::new(),
                });
                let _ = call_handler(ServiceRequest {
                    service: ServiceKind::Unlock,
                    name: String::new(),
                    json: String::new(),
                    text: String::new(),
                });
                {
                    let mut st = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    st.edit_locked = false;
                }
                map_service_reply(&raw)
            }
            other => Err(ProgramPluginError {
                code: -32601,
                message: format!("unknown host method {other}"),
            }),
        };

        if let Some(id_val) = id {
            let reply = match response {
                Ok(result) => json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": result,
                }),
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "error": {
                        "code": err.code,
                        "message": err.message,
                    }
                }),
            };
            let _ = self.write_json_line(&reply);
        }
    }
}

fn map_service_reply(raw: &str) -> Result<Value, ProgramPluginError> {
    if raw.trim().is_empty() {
        return Ok(Value::Null);
    }
    let parsed: Value = serde_json::from_str(raw).map_err(|e| ProgramPluginError {
        code: -32603,
        message: e.to_string(),
    })?;
    if let Some(err) = parsed.get("error") {
        let kind = err.get("code").and_then(Value::as_str).unwrap_or("");
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("host call failed")
            .to_owned();
        let code = if kind == "unknown_operation" {
            -32601
        } else {
            -32000
        };
        return Err(ProgramPluginError { code, message: msg });
    }
    Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<Result<Vec<u8>, ()>>> {
    let mut out = Vec::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok((!out.is_empty()).then_some(Ok(out)));
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if out.len() + pos > max_bytes {
                reader.consume(take);
                return Ok(Some(Err(())));
            }
            out.extend_from_slice(&buf[..pos]);
            reader.consume(take);
            if out.last() == Some(&b'\r') {
                out.pop();
            }
            return Ok(Some(Ok(out)));
        }
        let len = buf.len();
        if out.len() + len > max_bytes {
            reader.consume(len);
            loop {
                let more = reader.fill_buf()?;
                if more.is_empty() {
                    break;
                }
                if let Some(pos) = more.iter().position(|&b| b == b'\n') {
                    reader.consume(pos + 1);
                    break;
                }
                let n = more.len();
                reader.consume(n);
            }
            return Ok(Some(Err(())));
        }
        out.extend_from_slice(buf);
        reader.consume(len);
    }
}

fn spawn_stdout_reader(stdout: std::process::ChildStdout, weak: Weak<ProgramPluginInner>) {
    let _ = thread::Builder::new()
        .name("hikari-prog-rpc-out".to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let line = match read_bounded_line(&mut reader, MAX_JSONRPC_LINE_BYTES) {
                    Ok(Some(Ok(bytes))) => bytes,
                    Ok(Some(Err(()))) => {
                        if let Some(inner) = weak.upgrade() {
                            inner.kill_and_reap();
                            inner.fail_all_pending(
                                "Program wrote a line exceeding the JSON-RPC frame limit",
                                ProgramPluginState::Crashed,
                            );
                        }
                        break;
                    }
                    Ok(None) | Err(_) => {
                        if let Some(inner) = weak.upgrade() {
                            let state = if inner.stopped.load(Ordering::SeqCst) {
                                ProgramPluginState::Stopped
                            } else {
                                ProgramPluginState::Crashed
                            };
                            inner.fail_all_pending("Program plugin closed stdout", state);
                        }
                        break;
                    }
                };

                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let parsed: Result<Value, _> = serde_json::from_slice(&line);
                let Ok(msg) = parsed else {
                    inner.kill_and_reap();
                    inner.fail_all_pending(
                        "Program wrote something other than JSON-RPC to stdout",
                        ProgramPluginState::Crashed,
                    );
                    break;
                };
                let is_rpc = msg.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
                if !is_rpc {
                    inner.kill_and_reap();
                    inner.fail_all_pending(
                        "Program wrote something other than JSON-RPC to stdout",
                        ProgramPluginState::Crashed,
                    );
                    break;
                }

                if msg.get("method").is_some() {
                    inner.handle_reverse_request(&msg);
                    continue;
                }

                if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                    let slot = {
                        let mut st = inner.shared.lock().unwrap_or_else(|e| e.into_inner());
                        st.pending.remove(&id)
                    };
                    if let Some(slot) = slot {
                        let outcome = if let Some(err) = msg.get("error") {
                            Err(ProgramPluginError {
                                code: err.get("code").and_then(Value::as_i64).unwrap_or(-32000),
                                message: err
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("plugin error")
                                    .to_owned(),
                            })
                        } else {
                            Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                        };
                        let (lock, cv) = &*slot;
                        let mut reply = lock.lock().unwrap_or_else(|e| e.into_inner());
                        reply.result = Some(outcome);
                        cv.notify_all();
                    }
                }
            }
        });
}

fn spawn_stderr_reader(stderr: std::process::ChildStderr, weak: Weak<ProgramPluginInner>) {
    let _ = thread::Builder::new()
        .name("hikari-prog-rpc-err".to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            while let Ok(Some(entry)) = read_bounded_line(&mut reader, MAX_STDERR_LINE_BYTES) {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if let Ok(bytes) = entry {
                    let line = String::from_utf8_lossy(&bytes).into_owned();
                    let mut st = inner.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if st.stderr_lines.len() < MAX_STDERR_LOG_LINES {
                        st.stderr_lines.push(line);
                        inner.shared_cv.notify_all();
                    }
                }
            }
        });
}

/// JSON-RPC 2.0 over stdio link to an out-of-process program plugin (`manifest.main_program`).
pub struct ProgramPluginLink {
    inner: Arc<ProgramPluginInner>,
    limits: ProgramPluginLimits,
}

impl ProgramPluginLink {
    pub fn start(
        prepared: &PreparedProgram,
        load: &ProgramLoadConfig,
        handler: ServiceHandler,
        limits: ProgramPluginLimits,
    ) -> Result<Self, ProgramPluginError> {
        if !prepared.executable.is_file() {
            return Err(ProgramPluginError {
                code: -32000,
                message: format!(
                    "program executable is missing: {}",
                    prepared.executable.display()
                ),
            });
        }

        let mut cmd = Command::new(&prepared.executable);
        hikari_tool_process::without_console(&mut cmd)
            .args(&prepared.args)
            .current_dir(&prepared.cwd)
            .env_clear()
            .envs(&prepared.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = spawn_program_retrying_busy(&mut cmd).map_err(|e| ProgramPluginError {
            code: -32000,
            message: format!("failed to spawn program plugin: {e}"),
        })?;

        let stdin = child.stdin.take().ok_or_else(|| ProgramPluginError {
            code: -32000,
            message: "missing stdin pipe".to_owned(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| ProgramPluginError {
            code: -32000,
            message: "missing stdout pipe".to_owned(),
        })?;
        let stderr = child.stderr.take().ok_or_else(|| ProgramPluginError {
            code: -32000,
            message: "missing stderr pipe".to_owned(),
        })?;

        let inner = Arc::new(ProgramPluginInner {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(Some(stdin)),
            shared: Mutex::new(SharedState {
                state: ProgramPluginState::Starting,
                diagnostics: String::new(),
                stderr_lines: Vec::new(),
                pending: BTreeMap::new(),
                edit_locked: false,
            }),
            shared_cv: Condvar::new(),
            in_request: AtomicUsize::new(0),
            background: AtomicBool::new(load.background),
            stopped: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            handler: Mutex::new(Some(handler)),
        });

        spawn_stdout_reader(stdout, Arc::downgrade(&inner));
        spawn_stderr_reader(stderr, Arc::downgrade(&inner));

        let link = Self {
            inner,
            limits: limits.clone(),
        };

        let init_params = json!({
            "id": load.id,
            "version": load.version,
            "locale": load.locale,
            "settings": load.settings,
            "commands": load.commands,
        });
        match link.call_rpc("initialize", init_params, limits.initialize_timeout, false) {
            Ok(_) => {
                {
                    let mut st = link.inner.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if st.state == ProgramPluginState::Starting {
                        st.state = ProgramPluginState::Loaded;
                    }
                }
                Ok(link)
            }
            Err(err) => {
                link.inner.kill_and_reap();
                let mut st = link.inner.shared.lock().unwrap_or_else(|e| e.into_inner());
                st.state = ProgramPluginState::LoadFailed;
                if st.diagnostics.is_empty() {
                    st.diagnostics = err.message.clone();
                }
                Err(err)
            }
        }
    }

    pub fn state(&self) -> ProgramPluginState {
        self.inner
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
    }

    pub fn diagnostics(&self) -> String {
        self.inner
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .diagnostics
            .clone()
    }

    pub fn stderr_lines(&self) -> Vec<String> {
        self.inner
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stderr_lines
            .clone()
    }

    pub fn wait_for_log_prefix(&self, prefix: &str, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        let mut st = self.inner.shared.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(found) = st
                .stderr_lines
                .iter()
                .find_map(|line| line.strip_prefix(prefix).map(str::to_owned))
            {
                return Some(found);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (guard, _) = self
                .inner
                .shared_cv
                .wait_timeout(st, deadline.saturating_duration_since(now))
                .unwrap_or_else(|e| e.into_inner());
            st = guard;
        }
    }

    pub fn wait_for_log_contains(&self, needle: &str, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        let mut st = self.inner.shared.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(found) = st.stderr_lines.iter().find(|line| line.contains(needle)) {
                return Some(found.clone());
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (guard, _) = self
                .inner
                .shared_cv
                .wait_timeout(st, deadline.saturating_duration_since(now))
                .unwrap_or_else(|e| e.into_inner());
            st = guard;
        }
    }

    pub fn run_command(&self, command: &str, params: Value) -> Result<Value, ProgramPluginError> {
        let mut obj = params.as_object().cloned().unwrap_or_default();
        obj.insert("command".to_owned(), Value::String(command.to_owned()));
        self.call_rpc(
            "command",
            Value::Object(obj),
            self.limits.call_timeout,
            true,
        )
    }

    pub fn export_format(
        &self,
        format_id: &str,
        snapshot: Value,
    ) -> Result<Value, ProgramPluginError> {
        self.call_rpc(
            "format.export",
            json!({ "id": format_id, "snapshot": snapshot }),
            self.limits.call_timeout,
            true,
        )
    }

    pub fn import_format(
        &self,
        format_id: &str,
        bytes_base64: &str,
        path: &str,
    ) -> Result<Value, ProgramPluginError> {
        self.call_rpc(
            "format.import",
            json!({ "id": format_id, "bytes": bytes_base64, "path": path }),
            self.limits.call_timeout,
            true,
        )
    }

    pub fn provide(&self, kind: &str, params: Value) -> Result<Value, ProgramPluginError> {
        let method = match kind {
            "completion" => "provider.complete",
            "hover" => "provider.hover",
            other => other,
        };
        self.call_rpc(method, params, self.limits.call_timeout, true)
    }

    pub fn push_event(&self, name: &str, data: Value) -> Result<(), ProgramPluginError> {
        self.inner.write_json_line(&json!({
            "jsonrpc": "2.0",
            "method": "event",
            "params": { "name": name, "data": data }
        }))
    }

    pub fn deliver(&self, channel: &str, payload: Value) -> Result<(), ProgramPluginError> {
        let (method, id_key, id_val) = if let Some(id) = channel.strip_prefix("panel:") {
            ("panel", "panel", id)
        } else if let Some(id) = channel.strip_prefix("quick_pick:") {
            ("quick_pick", "pick", id)
        } else if let Some(id) = channel.strip_prefix("input_box:") {
            ("input_box", "box", id)
        } else {
            ("event", "name", channel)
        };
        let mut obj = payload.as_object().cloned().unwrap_or_default();
        obj.insert(id_key.to_owned(), Value::String(id_val.to_owned()));
        self.inner.write_json_line(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": Value::Object(obj)
        }))
    }

    pub fn end(&self) {
        self.inner.kill_and_reap();
        self.inner
            .fail_all_pending("Program plugin stopped", ProgramPluginState::Stopped);
    }

    fn call_rpc(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        counts_as_request: bool,
    ) -> Result<Value, ProgramPluginError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let slot = Arc::new((Mutex::new(PendingReply { result: None }), Condvar::new()));
        {
            let mut st = self.inner.shared.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(
                st.state,
                ProgramPluginState::Crashed
                    | ProgramPluginState::LoadFailed
                    | ProgramPluginState::Stopped
            ) {
                return Err(ProgramPluginError {
                    code: -32000,
                    message: if st.diagnostics.is_empty() {
                        "program plugin is not running".to_owned()
                    } else {
                        st.diagnostics.clone()
                    },
                });
            }
            st.pending.insert(id, Arc::clone(&slot));
        }

        struct RequestGuard<'a>(&'a AtomicUsize, bool);
        impl Drop for RequestGuard<'_> {
            fn drop(&mut self) {
                if self.1 {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
        }
        if counts_as_request {
            self.inner.in_request.fetch_add(1, Ordering::SeqCst);
        }
        let _guard = RequestGuard(&self.inner.in_request, counts_as_request);

        let write_res = self.inner.write_json_line(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));
        if let Err(err) = write_res {
            self.inner
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending
                .remove(&id);
            return Err(err);
        }

        let deadline = Instant::now() + timeout;
        let (lock, cv) = &*slot;
        let mut reply = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(outcome) = reply.result.take() {
                return outcome;
            }
            let now = Instant::now();
            if now >= deadline {
                self.inner
                    .shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .pending
                    .remove(&id);
                return Err(ProgramPluginError {
                    code: -32000,
                    message: format!("timed out waiting for {method}"),
                });
            }
            let (next, _) = cv
                .wait_timeout(reply, deadline.saturating_duration_since(now))
                .unwrap_or_else(|e| e.into_inner());
            reply = next;
        }
    }
}

impl Drop for ProgramPluginLink {
    fn drop(&mut self) {
        self.end();
    }
}

fn spawn_program_retrying_busy(cmd: &mut Command) -> std::io::Result<Child> {
    let mut attempts = 0u32;
    loop {
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 20 => {
                attempts += 1;
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
}
