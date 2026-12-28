use crate::sandbox::{
    ProcessHandle, ProcessStart, Sandbox, SandboxCoverage, StartedProcess, start_unconfined,
    warn_incomplete,
};
use crate::{AiApiHost, ApiCaller, ApiError, ApiReply, api_errors};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

pub const SIDECAR_PROTOCOL_VERSION: i64 = 1;

pub mod rpc {
    pub const HIKARI_API_ERROR: i32 = -32000;
    pub const PROVIDER_FAILED: i32 = -32010;
    pub const TASK_REFUSED: i32 = -32020;
    pub const BUSY: i32 = -32003;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const REQUEST_CANCELLED: i32 = -32800;
}

const INHERITED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TZ",
    "TMPDIR",
    "TEMP",
    "TMP",
    "XDG_RUNTIME_DIR",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "USERPROFILE",
    "USERNAME",
    "USERDOMAIN",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
];

const API_CALL_METHOD: &str = "_hikari/api.call";
const CANCEL_REQUEST_METHOD: &str = "$/cancel_request";
pub const SWARM_EVENT_METHOD: &str = "_hikari/swarm.event";
pub const SWARM_COMMAND_METHOD: &str = "_hikari/swarm.command";
pub const SWARM_SNAPSHOT_METHOD: &str = "_hikari/swarm.snapshot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarState {
    Idle,
    Starting,
    Ready,
    Stopping,
    Stopped,
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarError {
    SidecarLost,
    Stopped,
    Refused,
    Busy,
    Cancelled,
    Remote,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SidecarFailure {
    pub error: SidecarError,
    pub code: i32,
    pub message: String,
    pub data: Value,
}

impl SidecarFailure {
    pub fn new(error: SidecarError, message: impl Into<String>) -> Self {
        Self {
            error,
            code: 0,
            message: message.into(),
            data: Value::Null,
        }
    }
}

pub type SidecarResult = Result<Value, SidecarFailure>;
pub type SidecarReply = Box<dyn FnOnce(SidecarResult) + Send + 'static>;
pub type NotificationHandler = Arc<dyn Fn(&str, &Value) + Send + Sync + 'static>;
pub type SidecarRequestHandler = Arc<dyn Fn(Value, Arc<SidecarRequest>) + Send + Sync + 'static>;
pub type McpGate =
    Arc<dyn Fn(&Value, &str, &Value) -> Result<ApiCaller, ApiError> + Send + Sync + 'static>;
pub type McpNotify = Arc<dyn Fn(&str, &str) + Send + Sync + 'static>;

pub type SessionRanHook = Box<dyn FnOnce(&Result<Value, ApiError>) + Send + 'static>;
pub type LostHandler = Arc<dyn Fn(&str) + Send + Sync + 'static>;
pub type ProcessEndedHandler = Arc<dyn Fn() + Send + Sync + 'static>;

pub struct SessionAdmission {
    pub caller: ApiCaller,
    /// What runs in place of the call's own parameters.
    pub params: Option<Value>,
    pub ran: Option<SessionRanHook>,
}

pub type SessionAdmit = Box<dyn FnOnce(Result<SessionAdmission, ApiError>) + Send + 'static>;
pub type SessionWithdraw = Box<dyn FnOnce(Box<dyn FnOnce() + Send + 'static>) + Send + 'static>;
pub type SessionGate =
    Arc<dyn Fn(&str, &str, &Value, SessionAdmit, SessionWithdraw) + Send + Sync + 'static>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidecarInfo {
    pub version: String,
    pub versions: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct SidecarOptions {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub working_directory: Option<PathBuf>,
    pub environment: Option<BTreeMap<String, String>>,
    /// Without one the sidecar runs with the user's full rights.
    pub sandbox: Option<Sandbox>,
    pub build_id: String,
    pub hikari_api_version: i32,
    pub hikari_api: Option<Value>,
    pub handshake_ms: u64,
    pub shutdown_ms: u64,
    pub max_outstanding: usize,
    pub max_outstanding_bytes: usize,
    pub max_message_bytes: usize,
    pub max_diagnostic_bytes: usize,
    pub crash_limit: usize,
    pub crash_window_ms: u64,
    pub first_backoff_ms: u64,
}

impl Default for SidecarOptions {
    fn default() -> Self {
        Self {
            program: PathBuf::new(),
            arguments: Vec::new(),
            working_directory: None,
            environment: None,
            sandbox: None,
            build_id: String::new(),
            hikari_api_version: 1,
            hikari_api: None,
            handshake_ms: 10_000,
            shutdown_ms: 3_000,
            max_outstanding: 64,
            max_outstanding_bytes: 16 << 20,
            max_message_bytes: 64 << 20,
            max_diagnostic_bytes: 64 << 10,
            crash_limit: 3,
            crash_window_ms: 60_000,
            first_backoff_ms: 500,
        }
    }
}

/// Filters `from` down to the safe environment variables a sidecar process needs to run.
pub fn sidecar_environment(from: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut clean = BTreeMap::new();
    for (k, v) in from {
        let allowed = INHERITED_ENV.iter().any(|&name| {
            #[cfg(windows)]
            {
                k.eq_ignore_ascii_case(name)
            }
            #[cfg(not(windows))]
            {
                k == name
            }
        });
        if allowed {
            clean.insert(k.clone(), v.clone());
        }
    }
    clean
}

pub(crate) fn current_environment() -> BTreeMap<String, String> {
    utf8_variables(std::env::vars_os())
}

fn utf8_variables(
    variables: impl IntoIterator<Item = (OsString, OsString)>,
) -> BTreeMap<String, String> {
    variables
        .into_iter()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

fn error_body(code: i32, message: String, data: Value) -> Value {
    let mut err = Map::new();
    err.insert("code".to_owned(), json!(code));
    err.insert("message".to_owned(), json!(message));
    if !data.is_null() {
        err.insert("data".to_owned(), data);
    }
    json!({ "error": Value::Object(err) })
}

/// Submits what `request` asks for. The sidecar can cancel it, which ends its slow work.
fn submit_for(
    request: &Arc<SidecarRequest>,
    hikari: &dyn AiApiHost,
    caller: &ApiCaller,
    operation: &str,
    params: Value,
    done: ApiReply,
) {
    let cancelled = Arc::new(AtomicBool::new(false));
    let waiting = Arc::clone(&cancelled);
    let asked = Arc::downgrade(request);
    request.on_cancel(move || {
        cancelled.store(true, Ordering::SeqCst);
        if let Some(asked) = asked.upgrade()
            && asked.open()
        {
            asked.fail(rpc::REQUEST_CANCELLED, "cancelled", Value::Null);
        }
    });
    let waiting = Arc::new(move || !waiting.load(Ordering::SeqCst));
    hikari.submit_while(caller, operation, params, waiting, done);
}

pub(crate) fn fail_api(request: &SidecarRequest, error: ApiError) {
    let mut data = Map::new();
    data.insert("code".to_owned(), json!(error.code));
    if let Some(extra) = error.data {
        data.insert("data".to_owned(), extra);
    }
    request.fail(rpc::HIKARI_API_ERROR, error.message, Value::Object(data));
}

pub struct SidecarRequest {
    host: Weak<HostCore>,
    id: Value,
    generation: u64,
    inner: Mutex<SidecarRequestInner>,
}

struct SidecarRequestInner {
    answered: bool,
    session: Option<String>,
    cancel: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl SidecarRequest {
    fn new(host: Weak<HostCore>, id: Value, generation: u64) -> Arc<Self> {
        Arc::new(Self {
            host,
            id,
            generation,
            inner: Mutex::new(SidecarRequestInner {
                answered: false,
                session: None,
                cancel: None,
            }),
        })
    }

    pub fn open(&self) -> bool {
        let answered = self.inner.lock().map(|g| g.answered).unwrap_or(true);
        if answered {
            return false;
        }
        let Some(host) = self.host.upgrade() else {
            return false;
        };
        let state = host.state.lock().expect("host mutex");
        !state.dropped && state.generation == self.generation
    }

    pub fn respond(&self, result: Value) {
        {
            let mut guard = self.inner.lock().expect("request mutex");
            if guard.answered {
                return;
            }
            guard.answered = true;
            guard.cancel = None;
        }
        if let Some(host) = self.host.upgrade() {
            host.answer_incoming(&self.id, self.generation, json!({ "result": result }));
        }
    }

    pub fn fail(&self, code: i32, message: impl Into<String>, data: Value) {
        {
            let mut guard = self.inner.lock().expect("request mutex");
            if guard.answered {
                return;
            }
            guard.answered = true;
            guard.cancel = None;
        }
        if let Some(host) = self.host.upgrade() {
            host.answer_incoming(
                &self.id,
                self.generation,
                error_body(code, message.into(), data),
            );
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        if !self.open() {
            return;
        }
        if let Some(host) = self.host.upgrade() {
            host.send_message(json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            }));
        }
    }

    pub fn on_cancel(&self, cancel: impl FnOnce() + Send + 'static) {
        let mut guard = self.inner.lock().expect("request mutex");
        if guard.answered {
            return;
        }
        guard.cancel = Some(Box::new(cancel));
    }

    fn set_session(&self, session: &str) {
        self.inner.lock().expect("request mutex").session = Some(session.to_owned());
    }

    fn is_from(&self, session: &str) -> bool {
        self.inner.lock().expect("request mutex").session.as_deref() == Some(session)
    }

    fn cancel(&self) {
        let cb = self.inner.lock().expect("request mutex").cancel.take();
        if let Some(cb) = cb {
            cb();
        }
    }
}

struct PendingRequest {
    reply: SidecarReply,
    bytes: usize,
    sent: bool,
}

type ChildSlot = Arc<Mutex<Option<Box<dyn ProcessHandle>>>>;

fn end_process(child: &ChildSlot) {
    if let Some(mut child) = child.lock().expect("child mutex").take() {
        child.kill_tree();
    }
}

struct ActiveProcess {
    pid: u32,
    stdin: Option<Box<dyn Write + Send>>,
    child: ChildSlot,
    stderr_reader: Option<thread::JoinHandle<()>>,
}

struct HostState {
    state: SidecarState,
    info: SidecarInfo,
    caller: ApiCaller,
    dropped: bool,
    generation: u64,
    next_id: u64,
    initialize_id: u64,
    pending: HashMap<u64, PendingRequest>,
    queue: VecDeque<u64>,
    queued_messages: HashMap<u64, Value>,
    pending_bytes: usize,
    handlers: HashMap<String, SidecarRequestHandler>,
    incoming: HashMap<String, Arc<SidecarRequest>>,
    crashes: VecDeque<Instant>,
    diagnostics: Vec<u8>,
    process: Option<ActiveProcess>,
    last_shutdown_killed: bool,
    on_notification: Option<NotificationHandler>,
    on_session_update: Option<NotificationHandler>,
    on_swarm_event: Option<NotificationHandler>,
    on_ui_focus: Option<NotificationHandler>,
    on_lost: Option<LostHandler>,
    lost_watchers: Vec<LostHandler>,
    on_ready: Option<Arc<dyn Fn() + Send + Sync>>,
    on_refused: Option<Arc<dyn Fn() + Send + Sync>>,
    on_process_ended: Vec<ProcessEndedHandler>,
    mcp_gate: Option<McpGate>,
    mcp_notifiers: HashMap<u64, McpNotify>,
    next_mcp_notifier_id: u64,
    session_gate: Option<SessionGate>,
}

struct HostCore {
    sandbox_coverage: Option<SandboxCoverage>,
    options: SidecarOptions,
    hikari: Option<Arc<dyn AiApiHost>>,
    state: Mutex<HostState>,
    cv: Condvar,
    write_lock: Mutex<()>,
}

/// Non-owning handle to an [`AiSidecarHost`], cleared automatically when the host is dropped.
#[derive(Clone)]
pub struct WeakSidecarHost {
    core: Weak<HostCore>,
}

impl WeakSidecarHost {
    pub fn is_alive(&self) -> bool {
        self.core
            .upgrade()
            .map(|c| !c.state.lock().expect("host mutex").dropped)
            .unwrap_or(false)
    }

    pub fn request(&self, method: &str, params: Value, reply: SidecarReply) -> Option<u64> {
        let core = self.core.upgrade()?;
        if core.state.lock().expect("host mutex").dropped {
            return None;
        }
        Some(core.request(method, params, reply))
    }

    pub fn cancel(&self, id: u64) {
        if let Some(core) = self.core.upgrade() {
            core.cancel(id);
        }
    }

    /// Answers the API calls that `session` still waits for as cancelled.
    pub fn cancel_calls_of(&self, session: &str) {
        if let Some(core) = self.core.upgrade() {
            core.cancel_calls_of(session);
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        if let Some(core) = self.core.upgrade() {
            core.notify(method, params);
        }
    }

    pub fn handle(&self, method: &str, handler: SidecarRequestHandler) {
        if let Some(core) = self.core.upgrade() {
            core.state
                .lock()
                .expect("host mutex")
                .handlers
                .insert(method.to_owned(), handler);
        }
    }

    pub fn on_notification(&self, handler: NotificationHandler) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_notification = Some(handler);
        }
    }

    pub fn ptr_eq(&self, other: &WeakSidecarHost) -> bool {
        Weak::ptr_eq(&self.core, &other.core)
    }

    pub fn state(&self) -> SidecarState {
        self.core
            .upgrade()
            .map(|c| c.state.lock().expect("host mutex").state)
            .unwrap_or(SidecarState::Stopped)
    }

    pub fn set_session_gate(&self, gate: Option<SessionGate>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").session_gate = gate;
        }
    }

    pub fn on_session_update(&self, handler: Option<NotificationHandler>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_session_update = handler;
        }
    }

    pub fn on_swarm_event(&self, handler: Option<NotificationHandler>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_swarm_event = handler;
        }
    }

    pub fn on_ui_focus(&self, handler: Option<NotificationHandler>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_ui_focus = handler;
        }
    }

    pub fn on_lost(&self, handler: Option<LostHandler>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_lost = handler;
        }
    }

    /// Registers a callback invoked after the sidecar completes its initialize handshake.
    pub fn on_ready(&self, handler: Option<Arc<dyn Fn() + Send + Sync + 'static>>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_ready = handler;
        }
    }

    /// Registers a callback invoked when the sidecar fails protocol or API compatibility checks.
    pub fn on_refused(&self, handler: Option<Arc<dyn Fn() + Send + Sync + 'static>>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").on_refused = handler;
        }
    }

    pub fn set_mcp_gate(&self, gate: Option<McpGate>) {
        if let Some(core) = self.core.upgrade() {
            core.state.lock().expect("host mutex").mcp_gate = gate;
        }
    }

    pub fn add_mcp_notify(&self, handler: McpNotify) -> Option<u64> {
        let core = self.core.upgrade()?;
        let mut st = core.state.lock().expect("host mutex");
        let id = st.next_mcp_notifier_id;
        st.next_mcp_notifier_id += 1;
        st.mcp_notifiers.insert(id, handler);
        Some(id)
    }

    pub fn remove_mcp_notify(&self, id: u64) {
        if let Some(core) = self.core.upgrade() {
            core.state
                .lock()
                .expect("host mutex")
                .mcp_notifiers
                .remove(&id);
        }
    }

    pub fn gate_session(
        &self,
        session: &str,
        operation: &str,
        params: &Value,
        request: Arc<SidecarRequest>,
        admitted: Box<dyn FnOnce(Arc<SidecarRequest>) + Send + 'static>,
    ) {
        if let Some(core) = self.core.upgrade() {
            core.gate_session(session, operation, params, request, admitted);
        } else {
            fail_api(
                &request,
                ApiError::new(api_errors::UNAVAILABLE, "No agent thread takes this call"),
            );
        }
    }
}

/// Manages an external AI sidecar process communicating via line-delimited JSON-RPC 2.0 on stdio.
pub struct AiSidecarHost {
    core: Arc<HostCore>,
}

impl AiSidecarHost {
    pub fn new(
        mut options: SidecarOptions,
        hikari: Option<Arc<dyn AiApiHost>>,
        caller: ApiCaller,
    ) -> Self {
        if options.hikari_api.is_none() {
            let mut reference = hikari.as_ref().map(|h| h.api_reference()).unwrap_or_else(
                || json!({ "version": options.hikari_api_version, "operations": [] }),
            );
            if let Some(obj) = reference.as_object_mut() {
                obj.remove("nodes");
            }
            options.hikari_api = Some(reference);
        }
        prepare_private_folder(options.working_directory.as_deref());

        prepare_private_folder(options.working_directory.as_deref());
        let sandbox_coverage = options.sandbox.as_ref().map(|sandbox| {
            let coverage = sandbox.launcher.coverage(&sandbox.profile);
            warn_incomplete("the AI sidecar", &coverage);
            coverage
        });
        let core = Arc::new(HostCore {
            sandbox_coverage,
            options,
            hikari,
            state: Mutex::new(HostState {
                state: SidecarState::Idle,
                info: SidecarInfo::default(),
                caller,
                dropped: false,
                generation: 0,
                next_id: 1,
                initialize_id: 0,
                pending: HashMap::new(),
                queue: VecDeque::new(),
                queued_messages: HashMap::new(),
                pending_bytes: 0,
                handlers: HashMap::new(),
                incoming: HashMap::new(),
                crashes: VecDeque::new(),
                diagnostics: Vec::new(),
                process: None,
                last_shutdown_killed: false,
                on_notification: None,
                on_session_update: None,
                on_swarm_event: None,
                on_ui_focus: None,
                on_lost: None,
                lost_watchers: Vec::new(),
                on_ready: None,
                on_refused: None,
                on_process_ended: Vec::new(),
                mcp_gate: None,
                mcp_notifiers: HashMap::new(),
                next_mcp_notifier_id: 1,
                session_gate: None,
            }),
            cv: Condvar::new(),
            write_lock: Mutex::new(()),
        });

        let weak_for_api = Arc::downgrade(&core);
        core.state.lock().expect("host mutex").handlers.insert(
            API_CALL_METHOD.to_owned(),
            Arc::new(move |params, req| {
                if let Some(c) = weak_for_api.upgrade() {
                    c.call_api(params, req);
                }
            }),
        );

        Self { core }
    }

    pub fn weak(&self) -> WeakSidecarHost {
        WeakSidecarHost {
            core: Arc::downgrade(&self.core),
        }
    }

    pub fn state(&self) -> SidecarState {
        self.core.state.lock().expect("host mutex").state
    }

    pub fn info(&self) -> SidecarInfo {
        self.core.state.lock().expect("host mutex").info.clone()
    }

    pub fn outstanding(&self) -> usize {
        self.core.state.lock().expect("host mutex").pending.len()
    }

    pub fn diagnostics(&self) -> Vec<u8> {
        self.core
            .state
            .lock()
            .expect("host mutex")
            .diagnostics
            .clone()
    }

    pub fn process_id(&self) -> Option<u32> {
        self.core
            .state
            .lock()
            .expect("host mutex")
            .process
            .as_ref()
            .map(|p| p.pid)
    }

    /// What this machine enforces of the sidecar's sandbox; `None` when it has none.
    pub fn sandbox_coverage(&self) -> Option<&SandboxCoverage> {
        self.core.sandbox_coverage.as_ref()
    }

    pub fn last_shutdown_killed(&self) -> bool {
        self.core
            .state
            .lock()
            .expect("host mutex")
            .last_shutdown_killed
    }

    pub fn request(&self, method: &str, params: Value, reply: SidecarReply) -> u64 {
        self.core.request(method, params, reply)
    }

    pub fn request_sync(&self, method: &str, params: Value, timeout: Duration) -> SidecarResult {
        let (tx, rx) = std::sync::mpsc::channel();
        self.request(
            method,
            params,
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        rx.recv_timeout(timeout)
            .unwrap_or_else(|_| Err(SidecarFailure::new(SidecarError::SidecarLost, "timed out")))
    }

    pub fn cancel(&self, request_id: u64) {
        self.core.cancel(request_id);
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.core.notify(method, params);
    }

    pub fn handle(&self, method: &str, handler: SidecarRequestHandler) {
        self.core
            .state
            .lock()
            .expect("host mutex")
            .handlers
            .insert(method.to_owned(), handler);
    }

    pub fn on_notification(&self, handler: NotificationHandler) {
        self.core.state.lock().expect("host mutex").on_notification = Some(handler);
    }

    pub fn on_session_update(&self, handler: NotificationHandler) {
        self.core
            .state
            .lock()
            .expect("host mutex")
            .on_session_update = Some(handler);
    }

    pub fn on_swarm_event(&self, handler: NotificationHandler) {
        self.core.state.lock().expect("host mutex").on_swarm_event = Some(handler);
    }

    pub fn on_ui_focus(&self, handler: NotificationHandler) {
        self.core.state.lock().expect("host mutex").on_ui_focus = Some(handler);
    }

    pub fn on_lost(&self, handler: Arc<dyn Fn(&str) + Send + Sync + 'static>) {
        self.core.state.lock().expect("host mutex").on_lost = Some(handler);
    }

    /// Adds a callback run on every loss after `on_lost`; unlike `on_lost` it is never replaced.
    pub fn add_lost_watcher(&self, handler: LostHandler) {
        self.core
            .state
            .lock()
            .expect("host mutex")
            .lost_watchers
            .push(handler);
    }

    /// Registers a callback invoked after the sidecar completes its initialize handshake.
    pub fn on_ready(&self, handler: Arc<dyn Fn() + Send + Sync + 'static>) {
        self.core.state.lock().expect("host mutex").on_ready = Some(handler);
    }

    /// Registers a callback invoked when the sidecar fails protocol or API compatibility checks.
    pub fn on_refused(&self, handler: Arc<dyn Fn() + Send + Sync + 'static>) {
        self.core.state.lock().expect("host mutex").on_refused = Some(handler);
    }

    /// Runs `handler` whenever the sidecar's process ended: lost, refused or stopped.
    pub fn on_process_ended(&self, handler: ProcessEndedHandler) {
        let mut state = self.core.state.lock().expect("host mutex");
        state.on_process_ended.push(handler);
    }

    pub fn set_attached_documents(&self, documents: Vec<u64>) {
        self.core.state.lock().expect("host mutex").caller.attached = documents;
    }

    pub fn set_mcp_gate(&self, gate: Option<McpGate>) {
        self.core.state.lock().expect("host mutex").mcp_gate = gate;
    }

    pub fn set_session_gate(&self, gate: Option<SessionGate>) {
        self.core.state.lock().expect("host mutex").session_gate = gate;
    }

    pub fn shutdown(&self) {
        self.core.shutdown();
    }

    pub fn reset(&self) {
        let mut st = self.core.state.lock().expect("host mutex");
        if st.state == SidecarState::Stopped || st.state == SidecarState::Refused {
            st.state = SidecarState::Idle;
            st.crashes.clear();
        }
    }
}

impl Drop for AiSidecarHost {
    fn drop(&mut self) {
        {
            let mut st = self.core.state.lock().expect("host mutex");
            st.dropped = true;
            self.core.cv.notify_all();
        }
        self.core.shutdown();
    }
}

impl HostCore {
    fn request(self: &Arc<Self>, method: &str, params: Value, reply: SidecarReply) -> u64 {
        let refusal;
        let id;

        {
            let mut st = self.state.lock().expect("host mutex");
            id = st.next_id;
            st.next_id += 1;

            let mut msg = Map::new();
            msg.insert("jsonrpc".to_owned(), json!("2.0"));
            msg.insert("id".to_owned(), json!(id));
            msg.insert("method".to_owned(), json!(method));
            if !params.is_null() {
                msg.insert("params".to_owned(), params);
            }
            let message = Value::Object(msg);
            let bytes = serde_json::to_string(&message)
                .map(|s| s.len() + 1)
                .unwrap_or(0);

            if st.dropped {
                refusal = Some(SidecarFailure::new(
                    SidecarError::SidecarLost,
                    "the sidecar was stopped",
                ));
            } else if st.state == SidecarState::Stopped {
                refusal = Some(SidecarFailure::new(
                    SidecarError::Stopped,
                    "the sidecar crashed too often",
                ));
            } else if st.state == SidecarState::Refused {
                refusal = Some(SidecarFailure::new(
                    SidecarError::Refused,
                    "the sidecar doesn't run with this app",
                ));
            } else if st.pending.len() >= self.options.max_outstanding
                || st.pending_bytes + bytes > self.options.max_outstanding_bytes
                || bytes > self.options.max_message_bytes
            {
                refusal = Some(SidecarFailure::new(
                    SidecarError::Busy,
                    "too many requests are outstanding",
                ));
            } else {
                st.pending.insert(
                    id,
                    PendingRequest {
                        reply,
                        bytes,
                        sent: false,
                    },
                );
                st.pending_bytes += bytes;
                st.queue.push_back(id);
                st.queued_messages.insert(id, message);
                let should_send = st.state == SidecarState::Ready;
                let should_start = st.state == SidecarState::Idle;
                drop(st);
                if should_send {
                    self.send_queued();
                } else if should_start {
                    self.start();
                }
                return id;
            }
        }

        if let Some(fail) = refusal {
            reply(Err(fail));
        }
        id
    }

    fn cancel(&self, request_id: u64) {
        let mut unsent_reply: Option<SidecarReply> = None;

        {
            let _write_guard = self.write_lock.lock().expect("write mutex");
            let mut st = self.state.lock().expect("host mutex");
            if let Some(pending) = st.pending.get(&request_id) {
                if pending.sent {
                    if let Ok(mut line) = serde_json::to_string(&json!({
                        "jsonrpc": "2.0",
                        "method": CANCEL_REQUEST_METHOD,
                        "params": { "requestId": request_id },
                    }))
                    .map(String::into_bytes)
                    {
                        line.push(b'\n');
                        if let Some(proc) = st.process.as_mut()
                            && let Some(stdin) = proc.stdin.as_mut()
                        {
                            let _ = stdin.write_all(&line);
                            let _ = stdin.flush();
                        }
                    }
                } else if let Some(removed) = st.pending.remove(&request_id) {
                    st.pending_bytes = st.pending_bytes.saturating_sub(removed.bytes);
                    st.queue.retain(|&q| q != request_id);
                    st.queued_messages.remove(&request_id);
                    unsent_reply = Some(removed.reply);
                }
            }
        }

        if let Some(reply) = unsent_reply {
            reply(Err(SidecarFailure::new(
                SidecarError::Cancelled,
                "cancelled",
            )));
        }
    }

    fn notify(&self, method: &str, params: Value) {
        let is_ready = self.state.lock().expect("host mutex").state == SidecarState::Ready;
        if !is_ready {
            return;
        }
        let mut msg = Map::new();
        msg.insert("jsonrpc".to_owned(), json!("2.0"));
        msg.insert("method".to_owned(), json!(method));
        if !params.is_null() {
            msg.insert("params".to_owned(), params);
        }
        self.send_message(Value::Object(msg));
    }

    fn start(self: &Arc<Self>) {
        let (delay, generation) = {
            let mut st = self.state.lock().expect("host mutex");
            if st.state != SidecarState::Idle || st.dropped {
                return;
            }
            let now = Instant::now();
            let window = Duration::from_millis(self.options.crash_window_ms);
            while let Some(&front) = st.crashes.front() {
                if now.saturating_duration_since(front) > window {
                    st.crashes.pop_front();
                } else {
                    break;
                }
            }
            st.state = SidecarState::Starting;
            st.generation += 1;
            let delay = if st.crashes.is_empty() {
                0
            } else {
                let shift = (st.crashes.len() - 1).min(10) as u32;
                self.options.first_backoff_ms.saturating_mul(1u64 << shift)
            };
            (delay, st.generation)
        };

        let core = Arc::clone(self);
        thread::spawn(move || {
            if delay > 0 {
                let deadline = Instant::now() + Duration::from_millis(delay);
                let mut st = core.state.lock().expect("host mutex");
                loop {
                    if st.dropped
                        || st.generation != generation
                        || st.state != SidecarState::Starting
                    {
                        return;
                    }
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        break;
                    }
                    let (guard, _) = core.cv.wait_timeout(st, rem).expect("condvar wait");
                    st = guard;
                }
            }
            core.start_process(generation);
        });
    }

    fn start_process(self: &Arc<Self>, generation: u64) {
        let incoming = {
            let mut st = self.state.lock().expect("host mutex");
            if st.dropped || st.generation != generation || st.state != SidecarState::Starting {
                return;
            }
            st.diagnostics.clear();
            std::mem::take(&mut st.incoming)
        };
        for req in incoming.into_values() {
            req.cancel();
        }

        prepare_private_folder(self.options.working_directory.as_deref());
        let base_env = self
            .options
            .environment
            .clone()
            .unwrap_or_else(current_environment);
        let mut clean_env = sidecar_environment(&base_env);
        if self.options.sandbox.is_some()
            && let Some(work_dir) = &self.options.working_directory
        {
            let tmp_dir = work_dir.join("tmp");
            let _ = fs::create_dir_all(&tmp_dir);
            let tmp_str = tmp_dir.to_string_lossy().into_owned();
            for key in ["TMPDIR", "TEMP", "TMP"] {
                clean_env.insert(key.to_owned(), tmp_str.clone());
            }
        }

        let start = ProcessStart {
            program: self.options.program.clone(),
            arguments: self.options.arguments.clone(),
            environment: clean_env,
            working_directory: self.options.working_directory.clone(),
        };
        let started = match &self.options.sandbox {
            Some(sandbox) => sandbox.launcher.start(&sandbox.profile, &start),
            None => start_unconfined(&start),
        };
        let StartedProcess {
            handle,
            stdin,
            stdout,
            stderr,
        } = match started {
            Ok(started) => started,
            Err(err) => {
                self.lose(generation, format!("the sidecar failed to start: {err}"));
                return;
            }
        };

        let pid = handle.id();
        let child_arc: ChildSlot = Arc::new(Mutex::new(Some(handle)));

        let stderr_reader = {
            let mut stderr_pipe = stderr;
            let weak_err = Arc::downgrade(self);
            let max_diag = self.options.max_diagnostic_bytes;
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match stderr_pipe.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let Some(core_err) = weak_err.upgrade() else {
                                break;
                            };
                            let mut st = core_err.state.lock().expect("host mutex");
                            if st.dropped {
                                break;
                            }
                            st.diagnostics.extend_from_slice(&buf[..n]);
                            if st.diagnostics.len() > max_diag {
                                let drain = st.diagnostics.len() - max_diag;
                                st.diagnostics.drain(..drain);
                            }
                        }
                    }
                }
            })
        };

        let init_msg = {
            let mut st = self.state.lock().expect("host mutex");
            if st.dropped || st.generation != generation || st.state != SidecarState::Starting {
                drop(st);
                end_process(&child_arc);
                let _ = stderr_reader.join();
                return;
            }
            st.process = Some(ActiveProcess {
                pid,
                stdin: Some(stdin),
                child: Arc::clone(&child_arc),
                stderr_reader: Some(stderr_reader),
            });
            let init_id = st.next_id;
            st.next_id += 1;
            st.initialize_id = init_id;
            json!({
                "jsonrpc": "2.0",
                "id": init_id,
                "method": "initialize",
                "params": {
                    "protocolVersion": SIDECAR_PROTOCOL_VERSION,
                    "hikariApiVersion": self.options.hikari_api_version,
                    "buildId": self.options.build_id,
                    "hikariApi": self.options.hikari_api.clone().unwrap_or(Value::Null),
                }
            })
        };

        let core_out = Arc::clone(self);
        thread::spawn(move || core_out.read_stdout_loop(generation, stdout));

        let core_timer = Arc::clone(self);
        let handshake_ms = self.options.handshake_ms;
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(handshake_ms);
            let mut st = core_timer.state.lock().expect("host mutex");
            loop {
                if st.dropped || st.generation != generation || st.state != SidecarState::Starting {
                    return;
                }
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    break;
                }
                let (guard, _) = core_timer.cv.wait_timeout(st, rem).expect("condvar wait");
                st = guard;
            }
            drop(st);
            core_timer.lose(
                generation,
                "the sidecar didn't answer initialize in time".to_owned(),
            );
        });

        self.send_message(init_msg);
    }

    fn read_stdout_loop(self: &Arc<Self>, generation: u64, stdout: Box<dyn Read + Send>) {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = match reader.read_until(b'\n', &mut buf) {
                Ok(n) => n,
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            if buf.ends_with(b"\n") {
                buf.pop();
            }
            if buf.ends_with(b"\r") {
                buf.pop();
            }
            if buf.len() > self.options.max_message_bytes {
                self.lose(generation, "a sidecar message is too large".to_owned());
                return;
            }
            self.receive_line(generation, &buf);
            let still_same = self.state.lock().expect("host mutex").generation == generation;
            if !still_same {
                return;
            }
        }
        self.process_gone(generation);
    }

    fn receive_line(self: &Arc<Self>, generation: u64, line: &[u8]) {
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            self.lose(
                generation,
                "the sidecar wrote a line that isn't JSON-RPC".to_owned(),
            );
            return;
        };
        let Some(obj) = message.as_object() else {
            self.lose(
                generation,
                "the sidecar wrote a line that isn't JSON-RPC".to_owned(),
            );
            return;
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            self.lose(
                generation,
                "the sidecar wrote a line that isn't JSON-RPC".to_owned(),
            );
            return;
        }

        let id = obj.get("id");
        if let Some(method) = obj.get("method").and_then(Value::as_str) {
            let params = obj.get("params").cloned().unwrap_or(Value::Null);
            if let Some(req_id) = id {
                self.receive_request(generation, req_id.clone(), method, params);
                return;
            }
            if method == CANCEL_REQUEST_METHOD {
                if let Some(req_id) = params.get("requestId") {
                    self.cancel_incoming(req_id);
                }
                return;
            }
            if method == crate::mcp_server::MCP_NOTIFY {
                let (conn, text) = (
                    params.get("connection").and_then(Value::as_str),
                    params.get("text").and_then(Value::as_str),
                );
                if let (Some(conn), Some(text)) = (conn, text) {
                    let handlers: Vec<McpNotify> = {
                        let st = self.state.lock().expect("host mutex");
                        if st.state != SidecarState::Ready || st.generation != generation {
                            return;
                        }
                        st.mcp_notifiers.values().cloned().collect()
                    };
                    for handler in handlers {
                        handler(conn, text);
                    }
                }
                return;
            }
            let (is_ready, handler) = {
                let st = self.state.lock().expect("host mutex");
                if st.state != SidecarState::Ready || st.generation != generation {
                    return;
                }
                let is_session = method == "session/update" && params.get("sessionId").is_some();
                let is_swarm = method == SWARM_EVENT_METHOD;
                let is_ui_focus = method == crate::follow::UI_FOCUS_METHOD;
                let h = if is_session && st.on_session_update.is_some() {
                    st.on_session_update.clone()
                } else if is_swarm && st.on_swarm_event.is_some() {
                    st.on_swarm_event.clone()
                } else if is_ui_focus && st.on_ui_focus.is_some() {
                    st.on_ui_focus.clone()
                } else {
                    st.on_notification.clone()
                };
                (true, h)
            };
            if is_ready && let Some(cb) = handler {
                cb(method, &params);
            }
            return;
        }

        let Some(resp_id) = id.and_then(Value::as_u64).filter(|&v| v > 0) else {
            self.lose(
                generation,
                "the sidecar wrote a message that is neither request nor response".to_owned(),
            );
            return;
        };
        if obj.get("result").is_none() && obj.get("error").is_none() {
            self.lose(
                generation,
                "the sidecar wrote a message that is neither request nor response".to_owned(),
            );
            return;
        }
        self.receive_response(generation, resp_id, &message);
    }

    fn receive_response(self: &Arc<Self>, generation: u64, id: u64, message: &Value) {
        let mut ready_now = false;
        let mut refused_now = false;
        let mut on_ready = None;
        let mut on_refused = None;
        let mut pending_reply: Option<(SidecarReply, SidecarResult)> = None;
        let mut kill_proc = None;
        let mut fail_all_replies: Vec<SidecarReply> = Vec::new();
        let mut unexpected = false;

        {
            let mut st = self.state.lock().expect("host mutex");
            if st.generation != generation {
                return;
            }
            if st.state == SidecarState::Starting && id == st.initialize_id {
                let result = message.get("result");
                let protocol = result
                    .and_then(|r| r.get("protocolVersion"))
                    .and_then(Value::as_i64);
                let required = result
                    .and_then(|r| r.get("requiredApiVersion"))
                    .and_then(Value::as_i64);
                let refuse = protocol != Some(SIDECAR_PROTOCOL_VERSION)
                    || required.is_none()
                    || required.unwrap_or(i64::MAX) > i64::from(self.options.hikari_api_version);
                if refuse {
                    st.state = SidecarState::Refused;
                    st.generation += 1;
                    if let Some(mut proc) = st.process.take() {
                        proc.stdin.take();
                        kill_proc = Some((proc.child, proc.stderr_reader));
                    }
                    st.queue.clear();
                    st.queued_messages.clear();
                    st.pending_bytes = 0;
                    for (_, p) in st.pending.drain() {
                        fail_all_replies.push(p.reply);
                    }
                    refused_now = true;
                    on_refused = st.on_refused.clone();
                    self.cv.notify_all();
                } else {
                    let mut info = SidecarInfo::default();
                    if let Some(v) = result
                        .and_then(|r| r.get("version"))
                        .and_then(Value::as_str)
                    {
                        info.version = v.to_owned();
                    }
                    if let Some(vs) = result
                        .and_then(|r| r.get("versions"))
                        .and_then(Value::as_object)
                    {
                        for (k, v) in vs {
                            if let Some(s) = v.as_str() {
                                info.versions.insert(k.clone(), s.to_owned());
                            }
                        }
                    }
                    st.info = info;
                    st.state = SidecarState::Ready;
                    ready_now = true;
                    on_ready = st.on_ready.clone();
                    self.cv.notify_all();
                }
            } else if let Some(pending) = st.pending.get(&id) {
                if !pending.sent {
                    unexpected = true;
                } else if let Some(removed) = st.pending.remove(&id) {
                    st.pending_bytes = st.pending_bytes.saturating_sub(removed.bytes);
                    let res = if let Some(err) = message.get("error") {
                        let code = err.get("code").and_then(Value::as_i64).unwrap_or(0) as i32;
                        let text = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let data = err.get("data").cloned().unwrap_or(Value::Null);
                        let kind = if code == rpc::REQUEST_CANCELLED {
                            SidecarError::Cancelled
                        } else {
                            SidecarError::Remote
                        };
                        Err(SidecarFailure {
                            error: kind,
                            code,
                            message: text,
                            data,
                        })
                    } else {
                        Ok(message.get("result").cloned().unwrap_or(Value::Null))
                    };
                    pending_reply = Some((removed.reply, res));
                }
            } else {
                unexpected = true;
            }
        }

        if let Some((child, stderr_reader)) = kill_proc {
            end_process(&child);
            if let Some(handle) = stderr_reader {
                let _ = handle.join();
            }
        }
        if refused_now {
            self.tell_process_ended();
            let f = SidecarFailure::new(
                SidecarError::Refused,
                "the sidecar doesn't run with this app",
            );
            for reply in fail_all_replies {
                reply(Err(f.clone()));
            }
            if let Some(cb) = on_refused {
                cb();
            }
            return;
        }
        if unexpected {
            self.lose(
                generation,
                "the sidecar answered a request that isn't outstanding".to_owned(),
            );
            return;
        }
        if ready_now {
            self.send_queued();
            if let Some(cb) = on_ready {
                cb();
            }
            return;
        }
        if let Some((reply, res)) = pending_reply {
            reply(res);
        }
    }

    fn receive_request(self: &Arc<Self>, generation: u64, id: Value, method: &str, params: Value) {
        if !id.is_i64() && !id.is_u64() && !id.is_string() {
            self.lose(
                generation,
                "the sidecar sent a request with an invalid id".to_owned(),
            );
            return;
        }
        let key = serde_json::to_string(&id).unwrap_or_default();
        let handler_opt;
        let request;
        {
            let mut st = self.state.lock().expect("host mutex");
            if st.generation != generation {
                return;
            }
            if st.state != SidecarState::Ready {
                drop(st);
                self.respond_raw(
                    &id,
                    error_body(rpc::BUSY, "initialize first".to_owned(), Value::Null),
                );
                return;
            }
            if st.incoming.len() >= self.options.max_outstanding {
                drop(st);
                self.lose(
                    generation,
                    "the sidecar went over the outstanding-request limit".to_owned(),
                );
                return;
            }
            if st.incoming.contains_key(&key) {
                drop(st);
                self.lose(
                    generation,
                    "the sidecar reused the id of an outstanding request".to_owned(),
                );
                return;
            }
            handler_opt = st.handlers.get(method).cloned();
            if handler_opt.is_none() {
                drop(st);
                self.respond_raw(
                    &id,
                    error_body(
                        rpc::METHOD_NOT_FOUND,
                        format!("unknown method {method}"),
                        Value::Null,
                    ),
                );
                return;
            }
            request = SidecarRequest::new(Arc::downgrade(self), id, generation);
            st.incoming.insert(key, Arc::clone(&request));
        }

        if let Some(handler) = handler_opt {
            handler(params, request);
        }
    }

    fn call_api(self: &Arc<Self>, params: Value, request: Arc<SidecarRequest>) {
        let Some(operation) = params
            .get("operation")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            request.fail(
                rpc::INVALID_PARAMS,
                "_hikari/api.call needs an operation",
                Value::Null,
            );
            return;
        };
        let Some(hikari) = self.hikari.clone() else {
            fail_api(
                &request,
                ApiError::new(api_errors::UNAVAILABLE, "Hikari's API isn't available"),
            );
            return;
        };
        let call_params = params.get("params").cloned().unwrap_or(Value::Null);

        if let Some(session_val) = params.get("session") {
            let session_gate = self.state.lock().expect("host mutex").session_gate.clone();
            let (Some(session), Some(gate)) = (session_val.as_str(), session_gate) else {
                fail_api(
                    &request,
                    ApiError::new(api_errors::UNAVAILABLE, "No agent thread takes this call"),
                );
                return;
            };
            request.set_session(session);
            let withdrawn = Arc::new(AtomicBool::new(false));
            let withdrawn_admit = Arc::clone(&withdrawn);
            let req_admit = Arc::clone(&request);
            let op_name = operation.clone();
            let op_params = call_params.clone();
            let admit: SessionAdmit = Box::new(move |admitted| {
                if withdrawn_admit.load(Ordering::SeqCst) || !req_admit.open() {
                    return;
                }
                match admitted {
                    Err(err) => fail_api(&req_admit, err),
                    Ok(adm) => {
                        let ran = adm.ran;
                        let op_params = adm.params.unwrap_or(op_params);
                        let req_waits = Arc::clone(&req_admit);
                        let done = Box::new(move |res| {
                            if let Some(ran) = ran {
                                ran(&res);
                            }
                            match res {
                                Ok(val) => req_admit.respond(val),
                                Err(err) => fail_api(&req_admit, err),
                            }
                        });
                        submit_for(&req_waits, &*hikari, &adm.caller, &op_name, op_params, done);
                    }
                }
            });
            let req_withdraw = Arc::downgrade(&request);
            let withdraw: SessionWithdraw = Box::new(move |then| {
                if let Some(held) = req_withdraw.upgrade() {
                    let req_inner = Arc::downgrade(&held);
                    held.on_cancel(move || {
                        withdrawn.store(true, Ordering::SeqCst);
                        then();
                        if let Some(open) = req_inner.upgrade()
                            && open.open()
                        {
                            open.fail(rpc::REQUEST_CANCELLED, "cancelled", Value::Null);
                        }
                    });
                }
            });
            gate(session, &operation, &call_params, admit, withdraw);
            return;
        }

        let (default_caller, mcp_gate, has_session_gate) = {
            let st = self.state.lock().expect("host mutex");
            (
                st.caller.clone(),
                st.mcp_gate.clone(),
                st.session_gate.is_some(),
            )
        };
        let caller = if let Some(mcp) = params.get("mcp") {
            let Some(gate) = mcp_gate else {
                fail_api(
                    &request,
                    ApiError::new(api_errors::UNAVAILABLE, "No MCP server is on"),
                );
                return;
            };
            match gate(mcp, &operation, &call_params) {
                Ok(c) => c,
                Err(err) => {
                    fail_api(&request, err);
                    return;
                }
            }
        } else {
            if has_session_gate && hikari.is_write_operation(&operation) {
                fail_api(
                    &request,
                    ApiError::new(api_errors::REFUSED, "A write needs an agent thread."),
                );
                return;
            }
            default_caller
        };

        let answered = Arc::clone(&request);
        let done = Box::new(move |result| match result {
            Ok(val) => answered.respond(val),
            Err(err) => fail_api(&answered, err),
        });
        submit_for(&request, &*hikari, &caller, &operation, call_params, done);
    }

    fn gate_session(
        &self,
        session: &str,
        operation: &str,
        params: &Value,
        request: Arc<SidecarRequest>,
        admitted: Box<dyn FnOnce(Arc<SidecarRequest>) + Send + 'static>,
    ) {
        let gate = self.state.lock().expect("host mutex").session_gate.clone();
        let Some(gate) = gate else {
            fail_api(
                &request,
                ApiError::new(api_errors::UNAVAILABLE, "No agent thread takes this call"),
            );
            return;
        };
        let withdrawn = Arc::new(AtomicBool::new(false));
        let withdrawn_admit = Arc::clone(&withdrawn);
        let req_admit = Arc::clone(&request);
        let admit: SessionAdmit = Box::new(move |result| {
            if withdrawn_admit.load(Ordering::SeqCst) || !req_admit.open() {
                return;
            }
            match result {
                Ok(_) => admitted(req_admit),
                Err(err) => fail_api(&req_admit, err),
            }
        });
        let req_withdraw = Arc::downgrade(&request);
        let withdraw: SessionWithdraw = Box::new(move |then| {
            if let Some(held) = req_withdraw.upgrade() {
                let req_inner = Arc::downgrade(&held);
                held.on_cancel(move || {
                    withdrawn.store(true, Ordering::SeqCst);
                    then();
                    if let Some(open) = req_inner.upgrade()
                        && open.open()
                    {
                        open.fail(rpc::REQUEST_CANCELLED, "cancelled", Value::Null);
                    }
                });
            }
        });
        gate(session, operation, params, admit, withdraw);
    }

    fn answer_incoming(&self, id: &Value, generation: u64, body: Value) {
        let key = serde_json::to_string(id).unwrap_or_default();
        {
            let mut st = self.state.lock().expect("host mutex");
            if st.generation != generation {
                return;
            }
            st.incoming.remove(&key);
        }
        self.respond_raw(id, body);
    }

    fn cancel_incoming(&self, id: &Value) {
        let key = serde_json::to_string(id).unwrap_or_default();
        let req = self
            .state
            .lock()
            .expect("host mutex")
            .incoming
            .get(&key)
            .cloned();
        if let Some(req) = req {
            req.cancel();
        }
    }

    fn cancel_calls_of(&self, session: &str) {
        let incoming: Vec<_> = {
            let st = self.state.lock().expect("host mutex");
            st.incoming.values().cloned().collect()
        };
        for request in incoming.iter().filter(|request| request.is_from(session)) {
            request.cancel();
        }
    }

    fn respond_raw(&self, id: &Value, body: Value) {
        let mut msg = Map::new();
        msg.insert("jsonrpc".to_owned(), json!("2.0"));
        msg.insert("id".to_owned(), id.clone());
        if let Some(obj) = body.as_object() {
            for (k, v) in obj {
                msg.insert(k.clone(), v.clone());
            }
        }
        self.send_message(Value::Object(msg));
    }

    fn send_message(&self, message: Value) {
        let _write_guard = self.write_lock.lock().expect("write mutex");
        let mut line = match serde_json::to_string(&message) {
            Ok(s) => s.into_bytes(),
            Err(_) => return,
        };
        line.push(b'\n');
        let mut st = self.state.lock().expect("host mutex");
        if let Some(proc) = st.process.as_mut()
            && let Some(stdin) = proc.stdin.as_mut()
        {
            let _ = stdin.write_all(&line);
            let _ = stdin.flush();
        }
    }

    fn send_queued(&self) {
        let _write_guard = self.write_lock.lock().expect("write mutex");
        let mut st = self.state.lock().expect("host mutex");
        if st.state != SidecarState::Ready {
            return;
        }
        let mut batch = Vec::new();
        while let Some(id) = st.queue.pop_front() {
            if let Some(msg) = st.queued_messages.remove(&id)
                && let Some(pending) = st.pending.get_mut(&id)
            {
                pending.sent = true;
                batch.push(msg);
            }
        }
        if let Some(proc) = st.process.as_mut()
            && let Some(stdin) = proc.stdin.as_mut()
        {
            for msg in batch {
                if let Ok(mut line) = serde_json::to_string(&msg).map(String::into_bytes) {
                    line.push(b'\n');
                    let _ = stdin.write_all(&line);
                }
            }
            let _ = stdin.flush();
        }
    }

    fn lose(self: &Arc<Self>, generation: u64, reason: String) {
        let (next_gen, kill_proc, incoming, replies, on_lost, lost_watchers) = {
            let mut st = self.state.lock().expect("host mutex");
            if st.generation != generation
                || (st.state != SidecarState::Starting && st.state != SidecarState::Ready)
            {
                return;
            }
            st.generation += 1;
            let next_gen = st.generation;
            let proc = st.process.take().map(|mut p| {
                p.stdin.take();
                (p.child, p.stderr_reader)
            });
            let incoming = std::mem::take(&mut st.incoming);
            st.queue.clear();
            st.queued_messages.clear();
            st.pending_bytes = 0;
            let replies: Vec<SidecarReply> = st.pending.drain().map(|(_, p)| p.reply).collect();
            let on_lost = st.on_lost.clone();
            let lost_watchers = st.lost_watchers.clone();
            (next_gen, proc, incoming, replies, on_lost, lost_watchers)
        };

        for req in incoming.into_values() {
            req.cancel();
        }
        if let Some((child, stderr_reader)) = kill_proc {
            end_process(&child);
            if let Some(handle) = stderr_reader {
                let _ = handle.join();
            }
        }
        self.tell_process_ended();

        let (stopped_replies, should_restart) = {
            let mut st = self.state.lock().expect("host mutex");
            let now = Instant::now();
            st.crashes.push_back(now);
            let window = Duration::from_millis(self.options.crash_window_ms);
            while let Some(&front) = st.crashes.front() {
                if now.saturating_duration_since(front) > window {
                    st.crashes.pop_front();
                } else {
                    break;
                }
            }
            let give_up = st.crashes.len() >= self.options.crash_limit;
            let mut stopped_replies = Vec::new();
            let mut should_restart = false;
            if st.generation == next_gen && !st.dropped {
                st.state = if give_up {
                    SidecarState::Stopped
                } else {
                    SidecarState::Idle
                };
                if give_up {
                    st.queue.clear();
                    st.queued_messages.clear();
                    st.pending_bytes = 0;
                    stopped_replies = st.pending.drain().map(|(_, p)| p.reply).collect();
                } else if !st.queue.is_empty() {
                    should_restart = true;
                }
            }
            self.cv.notify_all();
            (stopped_replies, should_restart)
        };

        let failure = SidecarFailure::new(SidecarError::SidecarLost, reason.clone());
        for reply in replies {
            reply(Err(failure.clone()));
        }
        if !stopped_replies.is_empty() {
            let stopped_fail =
                SidecarFailure::new(SidecarError::Stopped, "the sidecar crashed too often");
            for reply in stopped_replies {
                reply(Err(stopped_fail.clone()));
            }
        }
        if should_restart {
            self.start();
        }
        if let Some(cb) = on_lost {
            cb(&reason);
        }
        for cb in lost_watchers {
            cb(&reason);
        }
    }

    fn tell_process_ended(&self) {
        let handlers = self
            .state
            .lock()
            .expect("host mutex")
            .on_process_ended
            .clone();
        for handler in handlers {
            handler();
        }
    }

    fn process_gone(self: &Arc<Self>, generation: u64) {
        let is_stopping = {
            let st = self.state.lock().expect("host mutex");
            st.generation == generation && st.state == SidecarState::Stopping
        };
        if is_stopping {
            return;
        }
        self.lose(generation, "the sidecar exited".to_owned());
    }

    fn shutdown(&self) {
        let (proc_opt, incoming, replies) = {
            let mut st = self.state.lock().expect("host mutex");
            if st.state == SidecarState::Stopping {
                return;
            }
            let had_proc = st.process.is_some();
            if st.state == SidecarState::Starting || st.state == SidecarState::Ready {
                st.state = if had_proc {
                    SidecarState::Stopping
                } else {
                    SidecarState::Idle
                };
            }
            st.generation += 1;
            let incoming = std::mem::take(&mut st.incoming);
            st.queue.clear();
            st.queued_messages.clear();
            st.pending_bytes = 0;
            let replies: Vec<SidecarReply> = st.pending.drain().map(|(_, p)| p.reply).collect();
            let proc = st.process.take();
            self.cv.notify_all();
            (proc, incoming, replies)
        };

        for req in incoming.into_values() {
            req.cancel();
        }
        let failure = SidecarFailure::new(SidecarError::SidecarLost, "the sidecar was stopped");
        for reply in replies {
            reply(Err(failure.clone()));
        }

        let mut was_killed = false;
        if let Some(mut proc) = proc_opt {
            drop(proc.stdin.take());
            let timeout = Duration::from_millis(self.options.shutdown_ms);
            let exited_cleanly = {
                let mut child_guard = proc.child.lock().expect("child mutex");
                if let Some(child) = child_guard.as_mut() {
                    matches!(child.wait_timeout(timeout), Ok(Some(_)))
                } else {
                    true
                }
            };
            was_killed = !exited_cleanly;
            end_process(&proc.child);
            if let Some(handle) = proc.stderr_reader {
                let _ = handle.join();
            }
        }

        self.tell_process_ended();

        let mut st = self.state.lock().expect("host mutex");
        st.last_shutdown_killed = was_killed;
        if st.state == SidecarState::Stopping {
            st.state = SidecarState::Idle;
        }
        self.cv.notify_all();
    }
}

fn prepare_private_folder(dir: Option<&Path>) {
    let Some(dir) = dir else {
        return;
    };
    let _ = fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt as _;

    #[test]
    fn a_variable_that_is_not_utf8_is_left_out_instead_of_panicking() {
        let broken = || OsString::from_vec(vec![b'x', 0xff]);
        let variables = utf8_variables([
            ("PATH".into(), "/usr/bin".into()),
            ("HOME".into(), broken()),
            (broken(), "value".into()),
        ]);
        assert_eq!(
            variables,
            BTreeMap::from([("PATH".to_owned(), "/usr/bin".to_owned())])
        );
    }
}
