use crate::script_approval::AskedFile;
use hikari_helper_framing::{MAX_PAYLOAD, Outcome, kind};
use hikari_helper_host::{Event, HelperHandle, HelperHost, HostError, HostEvent, Limits};
use hikari_helper_messages::{Reader, Writer};
use hikari_lua_protocol::{
    Command, DialogRequest, DialogResult, HostServiceReply, HostServiceRequest, MacroCheck,
    MacroResult, MacroSnapshot, PROTOCOL_VERSION, ProgressEvent, ScriptGuard, ScriptInfo, Service,
    decode_dialog_request, decode_host_request, decode_info, decode_macro_checks,
    decode_macro_result_lazy, encode_dialog_request, encode_dialog_result, encode_guard_into,
    encode_host_reply, encode_snapshot_into,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptHostState {
    #[default]
    Idle,
    Loading,
    Ready,
    Running,
    LoadFailed,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Ok,
    Failed,
    Cancelled,
    HelperLost,
    ForceStopped,
    NotValid,
}

#[derive(Debug, Clone)]
pub enum ScriptHostEvent {
    Loaded,
    LoadFailed(String),
    Logged {
        text: String,
        level: i32,
    },
    /// The script needs a file that isn't approved; the user can be asked about this content.
    FileRefused(AskedFile),
    Progress(f64),
    MacroStarted,
    Task(String),
    Title(String),
    Finished {
        outcome: RunOutcome,
        message: String,
    },
    DialogWithdrawn,
    ServicesWithdrawn,
    ForceStopOffered,
    Unavailable(String),
    CheckFinished,
}

pub type DialogReply = Box<dyn FnOnce(DialogResult) + Send + 'static>;
pub type DialogHandler = Arc<dyn Fn(DialogRequest, DialogReply) + Send + Sync + 'static>;

pub type ServiceReply = Box<dyn FnOnce(HostServiceReply) + Send + 'static>;
pub type ServiceHandler = Arc<dyn Fn(HostServiceRequest, ServiceReply) + Send + Sync + 'static>;

pub type EventListener = Arc<dyn Fn(ScriptHostEvent) + Send + Sync + 'static>;

struct HostState {
    helper_path: PathBuf,
    script_path: String,
    shared_include: String,
    compile_cache: String,
    guard: Option<ScriptGuard>,
    trace_level: i32,
    protocol_version: u16,
    host: Option<Arc<HelperHost>>,
    state: ScriptHostState,
    info: ScriptInfo,
    last_error: String,
    next_run: u64,
    active_run_id: u64,
    active_check_id: u64,
    run_request: u64,
    load_request: u64,
    dialog_open: bool,
    cancel_requested: bool,
    force_stop_offered: bool,
    grace_ms: u64,
    load_ms: f64,
    load_started: Option<Instant>,
    dialog_handler: Option<DialogHandler>,
    service_handler: Option<ServiceHandler>,
    listener: Option<EventListener>,
    pending_services: BTreeSet<u64>,
    run_command: Command,
    last_result: Option<MacroResult>,
    last_dialog: Option<DialogRequest>,
    refused_size: Option<usize>,
    check_request: u64,
    last_checks: Option<Vec<MacroCheck>>,
    last_outcome: Option<(RunOutcome, String)>,
    run_notified: bool,
    grace_generation: u64,
    epoch: u64,
    extra_env: Vec<(String, String)>,
}

struct Shared {
    state: Mutex<HostState>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, HostState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, event: ScriptHostEvent) {
        let listener = self.lock().listener.clone();
        if let Some(cb) = listener {
            cb(event);
        }
        self.changed.notify_all();
    }

    fn start_helper(self: &Arc<Self>) {
        let (helper_path, protocol_version, epoch, extra_env) = {
            let mut st = self.lock();
            if let Some(old) = st.host.take() {
                drop(st);
                old.stop();
                st = self.lock();
            }
            st.epoch += 1;
            st.state = ScriptHostState::Loading;
            st.info = ScriptInfo::default();
            st.last_error.clear();
            st.active_run_id = 0;
            st.active_check_id = 0;
            st.run_request = 0;
            st.load_request = 0;
            st.check_request = 0;
            st.dialog_open = false;
            st.cancel_requested = false;
            st.force_stop_offered = false;
            st.grace_generation += 1;
            st.pending_services.clear();
            st.load_started = Some(Instant::now());
            (
                st.helper_path.clone(),
                st.protocol_version,
                st.epoch,
                st.extra_env.clone(),
            )
        };

        let weak = Arc::downgrade(self);
        let limits = Limits {
            max_outstanding_bytes: MAX_PAYLOAD,
            ..Limits::default()
        };
        let mut builder = HelperHost::new(
            &helper_path,
            std::iter::empty::<&str>(),
            protocol_version,
            limits,
        );
        if !extra_env.is_empty() {
            builder = builder.with_prepare(move |cmd| {
                for (k, v) in extra_env {
                    cmd.env(k, v);
                }
            });
        }
        let host = Arc::new(builder.with_lifecycle(move |ev| {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            shared.on_lifecycle(epoch, ev);
        }));
        let should_start = {
            let mut st = self.lock();
            if st.epoch == epoch {
                st.host = Some(Arc::clone(&host));
                true
            } else {
                false
            }
        };
        if should_start {
            host.start();
        } else {
            host.stop();
        }
    }

    fn on_lifecycle(self: &Arc<Self>, epoch: u64, ev: HostEvent) {
        match ev {
            HostEvent::Ready => {
                if self.lock().epoch == epoch {
                    self.send_load(epoch);
                }
            }
            HostEvent::Refused(version) => {
                let msg =
                    format!("the Lua helper speaks protocol {version}, not {PROTOCOL_VERSION}");
                let was_loading = {
                    let mut st = self.lock();
                    if st.epoch != epoch {
                        return;
                    }
                    let loading = st.state == ScriptHostState::Loading;
                    st.last_error = msg.clone();
                    st.state = if loading {
                        ScriptHostState::LoadFailed
                    } else {
                        ScriptHostState::Unavailable
                    };
                    loading
                };
                if was_loading {
                    self.emit(ScriptHostEvent::LoadFailed(msg));
                } else {
                    self.emit(ScriptHostEvent::Unavailable(msg));
                }
            }
            HostEvent::Lost => {
                let (was_loading, was_running, was_checking, msg) = {
                    let mut st = self.lock();
                    if st.epoch != epoch {
                        return;
                    }
                    let loading = st.state == ScriptHostState::Loading;
                    let running = st.state == ScriptHostState::Running;
                    let checking = st.active_check_id != 0;
                    st.active_check_id = 0;
                    st.check_request = 0;
                    let reason = if st.force_stop_offered && st.cancel_requested {
                        "force stopped".to_owned()
                    } else {
                        "the Lua helper stopped".to_owned()
                    };
                    if loading {
                        st.state = ScriptHostState::LoadFailed;
                        st.last_error = reason.clone();
                    } else if !running {
                        st.state = ScriptHostState::Unavailable;
                        st.last_error = reason.clone();
                    }
                    (loading, running, checking, reason)
                };
                if was_checking {
                    self.emit(ScriptHostEvent::CheckFinished);
                }
                if was_loading {
                    self.emit(ScriptHostEvent::LoadFailed(msg));
                } else if was_running {
                    self.end_run(epoch, RunOutcome::HelperLost, msg);
                } else {
                    self.emit(ScriptHostEvent::Unavailable(msg));
                }
            }
        }
    }

    fn send_load(self: &Arc<Self>, epoch: u64) {
        let (handle, payload) = {
            let st = self.lock();
            if st.epoch != epoch {
                return;
            }
            let Some(host) = &st.host else {
                return;
            };
            let mut w = Writer::new();
            w.i32(Command::Load as i32)
                .str(st.script_path.as_bytes())
                .str(st.shared_include.as_bytes())
                .i32(st.trace_level)
                .str(st.compile_cache.as_bytes());
            encode_guard_into(&mut w, st.guard.as_ref());
            (host.handle(), w.into_vec())
        };

        let weak = Arc::downgrade(self);
        match handle.request(
            0,
            &payload,
            Box::new(move |ev: Result<Event, HostError>| {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                shared.on_load_event(epoch, ev);
            }),
        ) {
            Ok(id) => {
                let mut st = self.lock();
                if st.epoch == epoch && st.state == ScriptHostState::Loading {
                    st.load_request = id;
                }
            }
            Err(_) => {
                let msg = "failed to send Load to Lua helper".to_owned();
                {
                    let mut st = self.lock();
                    if st.epoch != epoch {
                        return;
                    }
                    st.state = ScriptHostState::LoadFailed;
                    st.last_error = msg.clone();
                }
                self.emit(ScriptHostEvent::LoadFailed(msg));
            }
        }
    }

    fn file_refused(&self, reader: &mut Reader<'_>) {
        let path = String::from_utf8_lossy(reader.str()).into_owned();
        let sha256 = String::from_utf8_lossy(reader.str()).into_owned();
        if reader.ok() {
            self.emit(ScriptHostEvent::FileRefused(AskedFile { path, sha256 }));
        }
    }

    fn on_load_event(self: &Arc<Self>, epoch: u64, ev: Result<Event, HostError>) {
        match ev {
            Err(_) => {
                let msg = "the Lua helper stopped while loading".to_owned();
                {
                    let mut st = self.lock();
                    if st.epoch != epoch || st.state != ScriptHostState::Loading {
                        return;
                    }
                    st.load_request = 0;
                    st.pending_services.clear();
                    st.state = ScriptHostState::LoadFailed;
                    st.last_error = msg.clone();
                }
                self.emit(ScriptHostEvent::LoadFailed(msg));
            }
            Ok(event) if event.kind == kind::SERVICE => {
                let request = event.request;
                self.handle_service(epoch, request, 0, event);
            }
            Ok(event) if event.kind == kind::PROGRESS => {
                let mut r = Reader::new(&event.payload);
                if ProgressEvent::from_i32(r.i32()) == Some(ProgressEvent::Refused) {
                    self.file_refused(&mut r);
                }
            }
            Ok(event) if event.kind == kind::TERMINAL => {
                let emit_ev = {
                    let mut st = self.lock();
                    if st.epoch != epoch || st.state != ScriptHostState::Loading {
                        return;
                    }
                    st.load_request = 0;
                    st.pending_services.clear();
                    if let Some(started) = st.load_started.take() {
                        st.load_ms = started.elapsed().as_secs_f64() * 1000.0;
                    }
                    if event.outcome == Outcome::Ok
                        && let Some(info) = decode_info(&event.payload)
                    {
                        st.info = info;
                        st.state = ScriptHostState::Ready;
                        ScriptHostEvent::Loaded
                    } else {
                        let msg = if event.payload.is_empty() {
                            "failed to load script".to_owned()
                        } else {
                            String::from_utf8_lossy(&event.payload).into_owned()
                        };
                        st.state = ScriptHostState::LoadFailed;
                        st.last_error = msg.clone();
                        ScriptHostEvent::LoadFailed(msg)
                    }
                };
                self.emit(emit_ev);
            }
            Ok(_) => {}
        }
    }

    fn handle_service(self: &Arc<Self>, epoch: u64, request: u64, run: u64, event: Event) {
        let mut reader = Reader::new(&event.payload);
        let svc_kind = Service::from_i32(reader.i32());
        let body = &event.payload[reader.position()..];
        let Some(handle) = self.lock().host.as_deref().map(HelperHost::handle) else {
            return;
        };
        let call = event.call;

        match svc_kind {
            Some(Service::Dialog) => {
                let Some(dialog_req) = decode_dialog_request(body) else {
                    handle.answer(request, call, Outcome::InvalidInput, &[]);
                    return;
                };
                let handler = {
                    let mut st = self.lock();
                    if st.epoch != epoch || st.active_run_id != run || st.cancel_requested {
                        drop(st);
                        handle.answer(request, call, Outcome::Cancelled, &[]);
                        return;
                    }
                    st.dialog_open = true;
                    st.dialog_handler.clone()
                };
                let Some(handler) = handler else {
                    self.lock().dialog_open = false;
                    handle.answer(request, call, Outcome::Failed, &[]);
                    return;
                };
                let weak = Arc::downgrade(self);
                let reply: DialogReply = Box::new(move |result| {
                    let Some(shared) = weak.upgrade() else {
                        return;
                    };
                    let ok = {
                        let mut st = shared.lock();
                        if st.epoch != epoch
                            || st.active_run_id != run
                            || !st.dialog_open
                            || st.cancel_requested
                        {
                            false
                        } else {
                            st.dialog_open = false;
                            true
                        }
                    };
                    if ok {
                        let bytes = encode_dialog_result(&result);
                        handle.answer(request, call, Outcome::Ok, &bytes);
                    }
                });
                handler(dialog_req, reply);
            }
            Some(Service::Host) => {
                let Some(mut host_req) = decode_host_request(body) else {
                    handle.answer(request, call, Outcome::InvalidInput, &[]);
                    return;
                };
                let handler = {
                    let mut st = self.lock();
                    if st.epoch != epoch {
                        drop(st);
                        handle.answer(request, call, Outcome::Cancelled, &[]);
                        return;
                    }
                    host_req.script = st.script_path.clone();
                    host_req.run = run;
                    st.pending_services.insert(call);
                    st.service_handler.clone()
                };
                let Some(handler) = handler else {
                    self.lock().pending_services.remove(&call);
                    let bytes = encode_host_reply(&HostServiceReply::unavailable());
                    handle.answer(request, call, Outcome::Ok, &bytes);
                    return;
                };
                let weak = Arc::downgrade(self);
                let reply: ServiceReply = Box::new(move |service_reply| {
                    let Some(shared) = weak.upgrade() else {
                        return;
                    };
                    let ok = {
                        let mut st = shared.lock();
                        st.epoch == epoch && st.pending_services.remove(&call)
                    };
                    if ok {
                        let bytes = encode_host_reply(&service_reply);
                        handle.answer(request, call, Outcome::Ok, &bytes);
                    }
                });
                handler(host_req, reply);
            }
            None => {
                handle.answer(request, call, Outcome::Unsupported, &[]);
            }
        }
    }

    fn end_run(self: &Arc<Self>, epoch: u64, outcome: RunOutcome, message: String) {
        let (withdraw_dialog, withdraw_services, become_unavailable) = {
            let mut st = self.lock();
            if st.epoch != epoch || st.state != ScriptHostState::Running {
                return;
            }
            st.active_run_id = 0;
            st.run_request = 0;
            st.grace_generation += 1;
            let wd = std::mem::take(&mut st.dialog_open);
            let ws = !st.pending_services.is_empty();
            st.pending_services.clear();
            let lost = matches!(outcome, RunOutcome::HelperLost | RunOutcome::ForceStopped);
            st.state = if lost {
                ScriptHostState::Unavailable
            } else {
                ScriptHostState::Ready
            };
            st.cancel_requested = false;
            st.force_stop_offered = false;
            if !message.is_empty() {
                st.last_error = message.clone();
            }
            st.last_outcome = Some((outcome, message.clone()));
            (wd, ws, lost)
        };
        if withdraw_dialog {
            self.emit(ScriptHostEvent::DialogWithdrawn);
        }
        if withdraw_services {
            self.emit(ScriptHostEvent::ServicesWithdrawn);
        }
        self.emit(ScriptHostEvent::Finished {
            outcome,
            message: message.clone(),
        });
        {
            let mut st = self.lock();
            if st.epoch == epoch {
                st.run_notified = true;
            }
        }
        self.changed.notify_all();
        if become_unavailable {
            self.emit(ScriptHostEvent::Unavailable(message));
        }
    }

    fn on_run_event(self: &Arc<Self>, epoch: u64, run: u64, ev: Result<Event, HostError>) {
        match ev {
            Err(_) => {
                let forced = {
                    let st = self.lock();
                    st.epoch == epoch
                        && st.active_run_id == run
                        && st.force_stop_offered
                        && st.cancel_requested
                };
                if forced {
                    self.end_run(epoch, RunOutcome::ForceStopped, "force stopped".to_owned());
                } else {
                    self.end_run(
                        epoch,
                        RunOutcome::HelperLost,
                        "the Lua helper stopped".to_owned(),
                    );
                }
            }
            Ok(event) if event.kind == kind::SERVICE => {
                let request = event.request;
                self.handle_service(epoch, request, run, event);
            }
            Ok(event) if event.kind == kind::PROGRESS => {
                let mut r = Reader::new(&event.payload);
                match ProgressEvent::from_i32(r.i32()) {
                    Some(ProgressEvent::Set) => {
                        let p = r.f64();
                        if r.ok() {
                            self.emit(ScriptHostEvent::Progress(p));
                        }
                    }
                    Some(ProgressEvent::Task) => {
                        let text = String::from_utf8_lossy(r.str()).into_owned();
                        if r.ok() {
                            self.emit(ScriptHostEvent::Task(text));
                        }
                    }
                    Some(ProgressEvent::Title) => {
                        let text = String::from_utf8_lossy(r.str()).into_owned();
                        if r.ok() {
                            self.emit(ScriptHostEvent::Title(text));
                        }
                    }
                    Some(ProgressEvent::Log) => {
                        let level = r.i32();
                        let text = String::from_utf8_lossy(r.str()).into_owned();
                        if r.ok() {
                            self.emit(ScriptHostEvent::Logged { text, level });
                        }
                    }
                    Some(ProgressEvent::Started) => {
                        self.emit(ScriptHostEvent::MacroStarted);
                    }
                    Some(ProgressEvent::Refused) => self.file_refused(&mut r),
                    None => {}
                }
            }
            Ok(event) if event.kind == kind::TERMINAL => {
                let (cancelled, run_cmd) = {
                    let st = self.lock();
                    if st.epoch != epoch || st.active_run_id != run {
                        return;
                    }
                    (st.cancel_requested, st.run_command)
                };
                if cancelled || event.outcome == Outcome::Cancelled {
                    self.end_run(epoch, RunOutcome::Cancelled, String::new());
                    return;
                }
                if event.outcome != Outcome::Ok {
                    let msg = String::from_utf8_lossy(&event.payload).into_owned();
                    self.end_run(epoch, RunOutcome::Failed, msg);
                    return;
                }
                if run_cmd == Command::FilterConfig {
                    if let Some(dialog) = decode_dialog_request(&event.payload) {
                        self.lock().last_dialog = Some(dialog);
                        self.end_run(epoch, RunOutcome::Ok, String::new());
                    } else {
                        self.end_run(
                            epoch,
                            RunOutcome::Failed,
                            "malformed filter config dialog".to_owned(),
                        );
                    }
                    return;
                }
                let Some(result) = decode_macro_result_lazy(&event.payload) else {
                    self.end_run(
                        epoch,
                        RunOutcome::Failed,
                        "malformed macro result".to_owned(),
                    );
                    return;
                };
                if !result.valid {
                    let err = result.validation_error.clone();
                    self.lock().last_result = Some(result);
                    self.end_run(epoch, RunOutcome::NotValid, err);
                } else {
                    self.lock().last_result = Some(result);
                    self.end_run(epoch, RunOutcome::Ok, String::new());
                }
            }
            Ok(_) => {}
        }
    }
}

/// Manages one Lua script inside its own dedicated `hikari-lua-helper` process.
pub struct LuaScriptHost {
    shared: Arc<Shared>,
}

impl LuaScriptHost {
    pub fn new(
        helper_path: impl Into<PathBuf>,
        script_path: impl Into<String>,
        shared_include: impl Into<String>,
        trace_level: i32,
    ) -> Self {
        Self::with_protocol_version(
            helper_path,
            script_path,
            shared_include,
            trace_level,
            PROTOCOL_VERSION as u16,
        )
    }

    pub fn with_protocol_version(
        helper_path: impl Into<PathBuf>,
        script_path: impl Into<String>,
        shared_include: impl Into<String>,
        trace_level: i32,
        protocol_version: u16,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(HostState {
                    helper_path: helper_path.into(),
                    script_path: script_path.into(),
                    shared_include: shared_include.into(),
                    compile_cache: String::new(),
                    guard: None,
                    trace_level: trace_level.clamp(0, 5),
                    protocol_version,
                    host: None,
                    state: ScriptHostState::Idle,
                    info: ScriptInfo::default(),
                    last_error: String::new(),
                    next_run: 1,
                    active_run_id: 0,
                    active_check_id: 0,
                    run_request: 0,
                    load_request: 0,
                    dialog_open: false,
                    cancel_requested: false,
                    force_stop_offered: false,
                    grace_ms: 3000,
                    load_ms: 0.0,
                    load_started: None,
                    dialog_handler: None,
                    service_handler: None,
                    listener: None,
                    pending_services: BTreeSet::new(),
                    run_command: Command::Run,
                    last_result: None,
                    last_dialog: None,
                    refused_size: None,
                    check_request: 0,
                    last_checks: None,
                    last_outcome: None,
                    run_notified: true,
                    grace_generation: 0,
                    epoch: 0,
                    extra_env: Vec::new(),
                }),
                changed: Condvar::new(),
            }),
        }
    }

    pub fn set_listener(&self, listener: EventListener) {
        self.shared.lock().listener = Some(listener);
    }

    pub fn set_dialog_handler(&self, handler: Option<DialogHandler>) {
        self.shared.lock().dialog_handler = handler;
    }

    pub fn set_service_handler(&self, handler: Option<ServiceHandler>) {
        self.shared.lock().service_handler = handler;
    }

    pub fn set_compile_cache(&self, dir: impl Into<String>) {
        self.shared.lock().compile_cache = dir.into();
    }

    /// Checks each file this script runs, from the next load on.
    pub fn set_guard(&self, guard: Option<ScriptGuard>) {
        self.shared.lock().guard = guard;
    }

    pub fn set_grace_period(&self, ms: u64) {
        self.shared.lock().grace_ms = ms;
    }

    pub fn trace_level(&self) -> i32 {
        self.shared.lock().trace_level
    }

    pub fn set_trace_level(&self, level: i32) {
        self.shared.lock().trace_level = level.clamp(0, 5);
    }

    pub fn set_extra_env(&self, env: Vec<(String, String)>) {
        self.shared.lock().extra_env = env;
    }

    pub fn load(&self) {
        self.shared.start_helper();
    }

    pub fn restart(&self) {
        self.shared.start_helper();
    }

    pub fn wait_loaded(&self, timeout: Duration) -> ScriptHostState {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.lock();
        while matches!(st.state, ScriptHostState::Idle | ScriptHostState::Loading) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (g, _) = self
                .shared
                .changed
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            st = g;
        }
        st.state
    }

    pub fn wait_finished(&self, timeout: Duration) -> Option<(RunOutcome, String)> {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.lock();
        while st.state == ScriptHostState::Running || !st.run_notified {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (g, _) = self
                .shared
                .changed
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            st = g;
        }
        st.last_outcome.clone()
    }

    pub fn wait_checked(&self, timeout: Duration) -> Option<Vec<MacroCheck>> {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.lock();
        while st.active_check_id != 0 {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (g, _) = self
                .shared
                .changed
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            st = g;
        }
        st.last_checks.clone()
    }

    pub fn run(&self, macro_index: i32, snapshot: &MacroSnapshot, validate_first: bool) -> bool {
        let cmd = if validate_first {
            Command::RunValidated
        } else {
            Command::Run
        };
        self.send_macro(cmd, macro_index, snapshot, &[])
    }

    pub fn validate(&self, macro_index: i32, snapshot: &MacroSnapshot) -> bool {
        self.send_macro(Command::Validate, macro_index, snapshot, &[])
    }

    pub fn run_filter(
        &self,
        filter_index: i32,
        snapshot: &MacroSnapshot,
        settings: &DialogRequest,
    ) -> bool {
        let encoded = encode_dialog_request(settings);
        let mut prefix = Writer::new();
        prefix.bytes(&encoded);
        self.send_macro(
            Command::RunFilter,
            filter_index,
            snapshot,
            prefix.as_slice(),
        )
    }

    pub fn filter_config(&self, filter_index: i32, snapshot: &MacroSnapshot) -> bool {
        self.send_macro(Command::FilterConfig, filter_index, snapshot, &[])
    }

    fn send_macro(
        &self,
        command: Command,
        index: i32,
        snapshot: &MacroSnapshot,
        prefix: &[u8],
    ) -> bool {
        self.stop_check();
        let (handle, run_id, epoch, payload) = {
            let mut st = self.shared.lock();
            st.refused_size = None;
            if st.state != ScriptHostState::Ready {
                return false;
            }
            let count = match command {
                Command::RunFilter | Command::FilterConfig => st.info.filters.len(),
                _ => st.info.macros.len(),
            };
            if index < 0 || (index as usize) >= count {
                return false;
            }
            let mut w = Writer::new();
            w.i32(command as i32).i32(index);
            let mut payload = w.into_vec();
            payload.extend_from_slice(prefix);
            let mut snap_w = Writer::new();
            encode_snapshot_into(&mut snap_w, snapshot);
            payload.extend_from_slice(snap_w.as_slice());
            if payload.len() > MAX_PAYLOAD {
                st.refused_size = Some(payload.len());
                return false;
            }
            let Some(handle) = st.host.as_deref().map(HelperHost::handle) else {
                return false;
            };
            let run_id = st.next_run;
            st.next_run += 1;
            st.active_run_id = run_id;
            st.run_request = 0;
            st.state = ScriptHostState::Running;
            st.run_command = command;
            st.cancel_requested = false;
            st.force_stop_offered = false;
            st.last_result = None;
            st.last_dialog = None;
            st.last_outcome = None;
            st.run_notified = false;
            (handle, run_id, st.epoch, payload)
        };

        let weak = Arc::downgrade(&self.shared);
        match handle.request(
            run_id,
            &payload,
            Box::new(move |ev: Result<Event, HostError>| {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                shared.on_run_event(epoch, run_id, ev);
            }),
        ) {
            Ok(req_id) => {
                let need_cancel = {
                    let mut st = self.shared.lock();
                    if st.epoch == epoch && st.active_run_id == run_id {
                        st.run_request = req_id;
                        st.cancel_requested
                    } else {
                        false
                    }
                };
                if need_cancel {
                    handle.cancel(req_id);
                }
                true
            }
            Err(_) => {
                let mut st = self.shared.lock();
                if st.epoch == epoch && st.active_run_id == run_id {
                    st.active_run_id = 0;
                    st.state = ScriptHostState::Ready;
                }
                false
            }
        }
    }

    pub fn check(&self, snapshot: &MacroSnapshot, budget: Duration) -> bool {
        let (handle, run_id, epoch, payload) = {
            let mut st = self.shared.lock();
            st.refused_size = None;
            if st.state != ScriptHostState::Ready || st.active_check_id != 0 {
                return false;
            }
            let mut w = Writer::new();
            w.i32(Command::Check as i32)
                .i32(budget.as_millis().max(1) as i32);
            encode_snapshot_into(&mut w, snapshot);
            let payload = w.into_vec();
            if payload.len() > MAX_PAYLOAD {
                st.refused_size = Some(payload.len());
                return false;
            }
            let Some(handle) = st.host.as_deref().map(HelperHost::handle) else {
                return false;
            };
            let run_id = st.next_run;
            st.next_run += 1;
            st.active_check_id = run_id;
            st.check_request = 0;
            st.last_checks = None;
            (handle, run_id, st.epoch, payload)
        };

        let weak = Arc::downgrade(&self.shared);
        match handle.request(
            run_id,
            &payload,
            Box::new(move |ev: Result<Event, HostError>| {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                match ev {
                    Ok(event) if event.kind == kind::TERMINAL => {
                        let done = {
                            let mut st = shared.lock();
                            if st.epoch != epoch || st.active_check_id != run_id {
                                false
                            } else {
                                st.active_check_id = 0;
                                st.check_request = 0;
                                if event.outcome == Outcome::Ok {
                                    st.last_checks = decode_macro_checks(&event.payload);
                                }
                                true
                            }
                        };
                        if done {
                            shared.emit(ScriptHostEvent::CheckFinished);
                        }
                    }
                    Err(_) => {
                        let done = {
                            let mut st = shared.lock();
                            if st.epoch == epoch && st.active_check_id == run_id {
                                st.active_check_id = 0;
                                st.check_request = 0;
                                true
                            } else {
                                false
                            }
                        };
                        if done {
                            shared.emit(ScriptHostEvent::CheckFinished);
                        }
                    }
                    Ok(_) => {}
                }
            }),
        ) {
            Ok(req_id) => {
                let stale = {
                    let mut st = self.shared.lock();
                    if st.epoch == epoch && st.active_check_id == run_id {
                        st.check_request = req_id;
                        false
                    } else {
                        true
                    }
                };
                if stale {
                    handle.cancel(req_id);
                }
                true
            }
            Err(_) => {
                let mut st = self.shared.lock();
                if st.epoch == epoch && st.active_check_id == run_id {
                    st.active_check_id = 0;
                }
                false
            }
        }
    }

    pub fn stop_check(&self) {
        let (was_active, cancel_target): (bool, Option<(HelperHandle, u64)>) = {
            let mut st = self.shared.lock();
            if st.active_check_id == 0 {
                (false, None)
            } else {
                st.active_check_id = 0;
                let req = std::mem::take(&mut st.check_request);
                st.last_checks = None;
                let target = (req != 0)
                    .then(|| st.host.as_ref().map(|h| (h.handle(), req)))
                    .flatten();
                (true, target)
            }
        };
        if let Some((handle, req)) = cancel_target {
            handle.cancel(req);
        }
        if was_active {
            self.shared.emit(ScriptHostEvent::CheckFinished);
        }
    }

    pub fn cancel(&self) {
        let (handle, req, withdraw_dialog, grace_ms, epoch, grace_gen) = {
            let mut st = self.shared.lock();
            if st.state != ScriptHostState::Running || st.cancel_requested {
                return;
            }
            st.cancel_requested = true;
            st.grace_generation += 1;
            let wd = std::mem::take(&mut st.dialog_open);
            let h = st.host.as_deref().map(HelperHost::handle);
            (
                h,
                st.run_request,
                wd,
                st.grace_ms,
                st.epoch,
                st.grace_generation,
            )
        };
        if withdraw_dialog {
            self.shared.emit(ScriptHostEvent::DialogWithdrawn);
        }
        if let Some(h) = handle {
            h.cancel(req);
        }
        let weak: Weak<Shared> = Arc::downgrade(&self.shared);
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(grace_ms);
            loop {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let st = shared.lock();
                if st.epoch != epoch
                    || st.grace_generation != grace_gen
                    || st.state != ScriptHostState::Running
                    || !st.cancel_requested
                {
                    return;
                }
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let _ = shared.changed.wait_timeout(st, deadline - now);
            }
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let should_offer = {
                let mut st = shared.lock();
                if st.epoch == epoch
                    && st.grace_generation == grace_gen
                    && st.state == ScriptHostState::Running
                    && st.cancel_requested
                    && !st.force_stop_offered
                {
                    st.force_stop_offered = true;
                    true
                } else {
                    false
                }
            };
            if should_offer {
                shared.emit(ScriptHostEvent::ForceStopOffered);
            }
        });
    }

    pub fn force_stop(&self) -> bool {
        let (host_to_stop, epoch) = {
            let mut st = self.shared.lock();
            if st.state != ScriptHostState::Running || !st.force_stop_offered {
                return false;
            }
            (st.host.take(), st.epoch)
        };
        if let Some(host) = host_to_stop {
            host.stop();
        }
        self.shared
            .end_run(epoch, RunOutcome::ForceStopped, "force stopped".to_owned());
        true
    }

    pub fn terminate(&self) {
        let host = {
            let mut st = self.shared.lock();
            if st.state == ScriptHostState::Running {
                st.state = ScriptHostState::Unavailable;
                st.active_run_id = 0;
                st.run_request = 0;
            }
            st.active_check_id = 0;
            st.check_request = 0;
            st.host.take()
        };
        if let Some(h) = host {
            h.stop();
        }
    }

    pub fn state(&self) -> ScriptHostState {
        self.shared.lock().state
    }

    pub fn info(&self) -> ScriptInfo {
        self.shared.lock().info.clone()
    }

    pub fn last_error(&self) -> String {
        self.shared.lock().last_error.clone()
    }

    pub fn last_result(&self) -> Option<MacroResult> {
        self.shared.lock().last_result.clone()
    }

    pub fn last_dialog(&self) -> Option<DialogRequest> {
        self.shared.lock().last_dialog.clone()
    }

    pub fn last_checks(&self) -> Option<Vec<MacroCheck>> {
        self.shared.lock().last_checks.clone()
    }

    pub fn refused_size(&self) -> Option<usize> {
        self.shared.lock().refused_size
    }

    pub fn force_stop_available(&self) -> bool {
        self.shared.lock().force_stop_offered
    }

    pub fn checking(&self) -> bool {
        self.shared.lock().active_check_id != 0
    }

    pub fn pending_services(&self) -> usize {
        self.shared.lock().pending_services.len()
    }

    pub fn diagnostics(&self) -> Vec<u8> {
        self.shared
            .lock()
            .host
            .as_deref()
            .map(HelperHost::diagnostics)
            .unwrap_or_default()
    }

    pub fn session(&self) -> u64 {
        self.shared
            .lock()
            .host
            .as_deref()
            .map(HelperHost::session)
            .unwrap_or(0)
    }

    pub fn process_id(&self) -> u32 {
        self.shared
            .lock()
            .host
            .as_deref()
            .map(HelperHost::process_id)
            .unwrap_or(0)
    }

    pub fn load_ms(&self) -> f64 {
        self.shared.lock().load_ms
    }
}

impl Drop for LuaScriptHost {
    fn drop(&mut self) {
        {
            let mut st = self.shared.lock();
            st.epoch += 1;
            st.listener = None;
        }
        self.terminate();
    }
}
