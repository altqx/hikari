use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use hikari_api::registry::{Access, Registry};
use hikari_helper_framing::{Decoder, Header, encode, kind};
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{
    HostReply, HostRequest, MAX_PLUGIN_MEMORY_BYTES, ServiceCall, ServiceReply,
    encode_request_frame,
};
use hikari_seams::{ProcessHandle, ProcessStart, SandboxLauncher, StartedProcess};
use serde_json::{Value, json};

use crate::confinement::{StartRefusal, base_environment, host_profile, start_host};
use crate::programs::ProgramEvent;

pub const STILL_WORKING_AFTER: Duration = Duration::from_secs(10);
/// How long a plugin has to answer a request for suggestions.
pub const PROVIDER_WAIT: Duration = Duration::from_secs(1);
const MAX_QUEUED: usize = 64;
const MIN_REPEAT: Duration = Duration::from_millis(100);
const MAX_DIAGNOSTICS: usize = 8 * 1024;

/// How to start one plugin's host. A changed config means a new process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostLaunchConfig {
    pub host_binary: PathBuf,
    pub plugin_id: String,
    pub version: String,
    pub tier: TrustTier,
    pub plugin_root: PathBuf,
    pub wasm_path: PathBuf,
    /// Where the host keeps the plugin's compiled code; only HikariSub and this host may write there.
    pub compiled_dir: PathBuf,
    /// The `background` permission: without it a plugin's timers are refused.
    pub background: bool,
}

impl HostLaunchConfig {
    fn load_request(&self, locale: &str, settings_json: &str) -> HostRequest {
        HostRequest::Load {
            plugin_id: self.plugin_id.clone(),
            version: self.version.clone(),
            wasm_path: self.wasm_path.clone(),
            cwasm_path: Some(self.compiled_dir.join("plugin.cwasm")),
            plugin_dir: Some(self.plugin_root.clone()),
            locale: locale.to_owned(),
            tier: self.tier,
            settings_json: settings_json.to_owned(),
            memory_cap_bytes: MAX_PLUGIN_MEMORY_BYTES,
            background: self.background,
        }
    }
}

/// What a plugin's host process sent, tagged with the start it belongs to.
#[derive(Debug)]
pub struct HostMessage {
    pub plugin: String,
    pub start: u64,
    pub body: HostMessageBody,
}

#[derive(Debug)]
pub enum HostMessageBody {
    /// The host didn't start.
    Refused(StartRefusal),
    Frame(Header, Vec<u8>),
    Closed {
        diagnostics: String,
    },
}

pub type HostMessageSink = Arc<dyn Fn(HostMessage) + Send + Sync>;

/// A running host process: frames go in here, and come back through the [`HostMessageSink`].
pub trait HostLink: Send {
    fn send(&self, frame: Vec<u8>);
    fn kill(&self);
}

pub trait HostLauncher: Send + Sync {
    /// Starts a host without waiting for it; a refusal comes through `sink`.
    fn launch(
        &self,
        config: &HostLaunchConfig,
        start: u64,
        sink: HostMessageSink,
    ) -> Box<dyn HostLink>;
}

/// Runs `hikari-plugin-host` in the sandbox, with one thread per pipe.
pub struct ConfinedHostLauncher(pub Arc<dyn SandboxLauncher>);

#[derive(Default)]
struct HostControl {
    process: Option<Box<dyn ProcessHandle>>,
    killed: bool,
}

impl HostControl {
    fn kill(&mut self) {
        self.killed = true;
        if let Some(mut process) = self.process.take() {
            process.kill_tree();
        }
    }
}

struct ConfinedHostLink {
    control: Arc<Mutex<HostControl>>,
    frames: mpsc::Sender<Vec<u8>>,
}

fn locked(control: &Mutex<HostControl>) -> MutexGuard<'_, HostControl> {
    control.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HostLink for ConfinedHostLink {
    fn send(&self, frame: Vec<u8>) {
        let _ = self.frames.send(frame);
    }

    fn kill(&self) {
        locked(&self.control).kill();
    }
}

impl Drop for ConfinedHostLink {
    fn drop(&mut self) {
        self.kill();
    }
}

fn spawn_host(
    launcher: &dyn SandboxLauncher,
    config: &HostLaunchConfig,
) -> Result<StartedProcess, StartRefusal> {
    let temp = config.compiled_dir.join("tmp");
    fs::create_dir_all(&temp).map_err(StartRefusal::Spawn)?;
    let profile = host_profile(
        &config.host_binary,
        &config.plugin_id,
        &config.plugin_root,
        &config.compiled_dir,
    );
    let start = ProcessStart {
        program: config.host_binary.clone(),
        arguments: vec!["--serve".to_owned(), "--bidirectional".to_owned()],
        environment: base_environment(&temp),
        working_directory: Some(config.compiled_dir.clone()),
    };
    start_host(launcher, &profile, &start)
}

fn keep_end(kept: &mut Vec<u8>, more: &[u8]) {
    kept.extend_from_slice(more);
    let extra = kept.len().saturating_sub(MAX_DIAGNOSTICS);
    kept.drain(..extra);
}

fn write_frames(mut stdin: Box<dyn Write + Send>, frames: &mpsc::Receiver<Vec<u8>>) {
    for frame in frames {
        if stdin
            .write_all(&frame)
            .and_then(|()| stdin.flush())
            .is_err()
        {
            break;
        }
    }
}

fn read_diagnostics(mut stderr: Box<dyn Read + Send>) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 1024];
    while let Ok(n @ 1..) = stderr.read(&mut chunk) {
        keep_end(&mut kept, &chunk[..n]);
    }
    String::from_utf8_lossy(&kept).trim().to_owned()
}

fn read_frames(mut stdout: Box<dyn Read + Send>, tell: impl Fn(HostMessageBody)) {
    let mut decoder = Decoder::new();
    let mut chunk = [0u8; 8192];
    while let Ok(n @ 1..) = stdout.read(&mut chunk) {
        decoder.feed(&chunk[..n]);
        while let Some(frame) = decoder.take_frame() {
            let payload = decoder.payload(&frame).to_vec();
            tell(HostMessageBody::Frame(frame.header, payload));
        }
        if decoder.failed() {
            break;
        }
    }
}

impl HostLauncher for ConfinedHostLauncher {
    fn launch(
        &self,
        config: &HostLaunchConfig,
        start: u64,
        sink: HostMessageSink,
    ) -> Box<dyn HostLink> {
        let control = Arc::new(Mutex::new(HostControl::default()));
        let (frames, to_write) = mpsc::channel::<Vec<u8>>();
        let link = ConfinedHostLink {
            control: Arc::clone(&control),
            frames,
        };
        let launcher = Arc::clone(&self.0);
        let config = config.clone();
        thread::spawn(move || {
            let tell = |body| {
                sink(HostMessage {
                    plugin: config.plugin_id.clone(),
                    start,
                    body,
                });
            };
            let StartedProcess {
                mut handle,
                stdin,
                stdout,
                stderr,
            } = match spawn_host(launcher.as_ref(), &config) {
                Ok(started) => started,
                Err(refusal) => return tell(HostMessageBody::Refused(refusal)),
            };
            {
                let mut control = locked(&control);
                if control.killed {
                    handle.kill_tree();
                    return;
                }
                control.process = Some(handle);
            }
            thread::spawn(move || write_frames(stdin, &to_write));
            let diagnostics = thread::spawn(move || read_diagnostics(stderr));
            read_frames(stdout, tell);
            locked(&control).kill();
            tell(HostMessageBody::Closed {
                diagnostics: diagnostics.join().unwrap_or_default(),
            });
        });
        Box::new(link)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessState {
    Idle,
    Starting,
    Ready,
    LoadFailed,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    ForceStopped,
    Crashed,
}

/// Why a command wasn't queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunRefusal {
    /// The user stopped a plugin that works in the background, so only the user starts it again.
    Held,
    /// The plugin is off, or it didn't load.
    NotRunning,
    QueueFull,
}

/// Names one service call that waits for its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingCall {
    start: u64,
    header: Header,
}

/// What a plugin's process did, in order.
#[derive(Debug, PartialEq)]
pub enum Notice {
    Loaded,
    LoadFailed(String),
    /// The host's sandbox couldn't be set up, so it wasn't started.
    Unconfined(String),
    Stopped {
        reason: StopReason,
        diagnostics: String,
    },
    Service {
        call: PendingCall,
        request: ServiceCall,
    },
    CommandEnded {
        ticket: u64,
        command: String,
        result: Result<Value, String>,
    },
    Answered {
        ticket: u64,
        result: Result<Value, String>,
    },
    /// The plugin stopped, didn't load or got a newer request before this one could end.
    CommandDropped {
        ticket: u64,
        message: String,
    },
    EventFailed {
        event: String,
        message: String,
    },
    UnitEnded,
    JobBegan {
        work: Work,
        title: String,
        cancellable: bool,
    },
    JobProgress {
        fraction: Option<f64>,
        text: String,
    },
    JobEnded,
    WorkChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Load,
    Command(String),
    Event(String),
    Timer,
    Format(String),
    Provider,
}

/// What HikariSub asks a plugin for itself: suggestions for the line editor, or a file format.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Completion(Value),
    Hover(Value),
    Export {
        format: String,
        /// JSON text, so a long document is turned into text before it gets here.
        snapshot: String,
        options: Value,
    },
    Import {
        format: String,
        bytes: Vec<u8>,
        file_name: String,
    },
}

impl Ask {
    fn is_format(&self) -> bool {
        matches!(self, Self::Export { .. } | Self::Import { .. })
    }

    fn replaces(&self, older: &Self) -> bool {
        matches!(
            (self, older),
            (Self::Completion(_), Self::Completion(_)) | (Self::Hover(_), Self::Hover(_))
        )
    }

    fn request(&self, plugin_id: String) -> HostRequest {
        match self {
            Self::Completion(request) => HostRequest::ProvideCompletion {
                plugin_id,
                request_json: request.to_string(),
            },
            Self::Hover(request) => HostRequest::ProvideHover {
                plugin_id,
                request_json: request.to_string(),
            },
            Self::Export {
                format,
                snapshot,
                options,
            } => HostRequest::ExportFormat {
                plugin_id,
                id: format.clone(),
                snapshot_json: snapshot.clone(),
                options_json: options.to_string(),
            },
            Self::Import {
                format,
                bytes,
                file_name,
            } => HostRequest::ImportFormat {
                plugin_id,
                id: format.clone(),
                bytes_b64: hikari_base64::encode(bytes),
                filename: file_name.clone(),
            },
        }
    }
}

/// Who asked for a command: a menu, a key, the palette, the API or the AI.
pub type Via = &'static str;

const VIA_API: &str = "api";
const VIA_AI: &str = "ai";

#[derive(Clone, Debug, PartialEq)]
enum Unit {
    Load,
    Command {
        ticket: u64,
        command: String,
        args: Value,
        via: String,
        /// An AI tool marked as reading only, which may change nothing while it runs.
        read_tool: bool,
    },
    Event {
        name: String,
        data: Value,
        coalesce: Option<String>,
    },
    Timer {
        id: u64,
        last: bool,
    },
    Ask {
        ticket: u64,
        ask: Ask,
        asked: Instant,
    },
}

/// Whether a plugin that handles this event answers something the user just did.
pub fn event_answers_user(name: &str, data: &Value) -> bool {
    let kind = data.get("kind").and_then(Value::as_str);
    matches!(
        (name, kind.unwrap_or_default()),
        ("panel.event", "click")
            | ("dialog.event", "click" | "button")
            | (
                "quick_pick.event" | "input_box.event",
                "accept" | "button" | "back"
            )
    )
}

/// What a service call would change outside the plugin; `None` when it changes nothing.
fn change_in(request: &ServiceCall) -> Option<&str> {
    match request {
        ServiceCall::ApiCall { operation, .. } | ServiceCall::FilesCall { operation, .. } => {
            let known = Registry::global().find(operation);
            let changes = known.is_some_and(|known| known.access == Access::Write)
                || operation.starts_with("programs.")
                || operation.starts_with("net.")
                || operation == "files.write";
            changes.then_some(operation)
        }
        ServiceCall::NetCall { operation, .. } => Some(operation),
        ServiceCall::SettingSet { .. } => Some("settings.set"),
        _ => None,
    }
}

impl Unit {
    fn event_kind(&self) -> Option<(&str, &str)> {
        match self {
            Self::Event { name, data, .. } => Some((name, data.get("kind")?.as_str()?)),
            _ => None,
        }
    }

    fn is_user_click(&self) -> bool {
        matches!(
            self.event_kind(),
            Some(("panel.event", "click") | ("dialog.event", "click" | "button"))
        )
    }

    fn answers_user(&self) -> bool {
        if let Self::Command { via, .. } = self {
            return !via.is_empty() && via != VIA_API && via != VIA_AI;
        }
        matches!(self, Self::Event { name, data, .. } if event_answers_user(name, data))
    }

    fn work(&self) -> Work {
        match self {
            Self::Load => Work::Load,
            Self::Command { command, .. } => Work::Command(command.clone()),
            Self::Event { name, .. } => Work::Event(name.clone()),
            Self::Timer { .. } => Work::Timer,
            Self::Ask { ask, .. } => match ask {
                Ask::Export { format, .. } | Ask::Import { format, .. } => {
                    Work::Format(format.clone())
                }
                Ask::Completion(_) | Ask::Hover(_) => Work::Provider,
            },
        }
    }

    fn ticket(&self) -> Option<u64> {
        match self {
            Self::Command { ticket, .. } | Self::Ask { ticket, .. } => Some(*ticket),
            Self::Load | Self::Event { .. } | Self::Timer { .. } => None,
        }
    }

    fn is_too_late(&self, now: Instant) -> bool {
        matches!(self, Self::Ask { ask, asked, .. }
            if !ask.is_format() && now.saturating_duration_since(*asked) >= PROVIDER_WAIT)
    }
}

struct Running {
    unit: Unit,
    request: u64,
    open_services: usize,
    spent: Duration,
    since: Option<Instant>,
    still_working: bool,
}

struct Timer {
    due: Instant,
    every: Option<Duration>,
}

struct Job {
    id: u64,
    cancelled: bool,
}

/// One plugin in its own host process. Work runs one unit at a time: the load, a command, an
/// event or a timer. Nothing here blocks: the owner passes messages in and takes notices out.
pub struct PluginProcess {
    config: HostLaunchConfig,
    launcher: Arc<dyn HostLauncher>,
    sink: HostMessageSink,
    locale: String,
    settings_json: String,
    link: Option<Box<dyn HostLink>>,
    state: ProcessState,
    load_error: String,
    held: bool,
    starts: u64,
    next_request: u64,
    next_ticket: u64,
    queue: VecDeque<Unit>,
    program_events: VecDeque<ProgramEvent>,
    running: Option<Running>,
    timers: BTreeMap<u64, Timer>,
    job: Option<Job>,
    notices: VecDeque<Notice>,
}

impl PluginProcess {
    pub fn new(
        config: HostLaunchConfig,
        launcher: Arc<dyn HostLauncher>,
        sink: HostMessageSink,
    ) -> Self {
        Self {
            config,
            launcher,
            sink,
            locale: String::new(),
            settings_json: "{}".to_owned(),
            link: None,
            state: ProcessState::Idle,
            load_error: String::new(),
            held: false,
            starts: 0,
            next_request: 1,
            next_ticket: 1,
            queue: VecDeque::new(),
            program_events: VecDeque::new(),
            running: None,
            timers: BTreeMap::new(),
            job: None,
            notices: VecDeque::new(),
        }
    }

    pub fn config(&self) -> &HostLaunchConfig {
        &self.config
    }

    pub fn state(&self) -> ProcessState {
        self.state
    }

    /// The language the plugin gets at its next start.
    pub fn set_locale(&mut self, locale: &str) {
        locale.clone_into(&mut self.locale);
    }

    /// The settings the plugin gets at its next start; it asks for later changes itself.
    pub fn set_settings(&mut self, settings_json: String) {
        self.settings_json = settings_json;
    }

    /// Why the last load failed.
    pub fn load_error(&self) -> &str {
        &self.load_error
    }

    pub fn take_notice(&mut self) -> Option<Notice> {
        self.notices.pop_front()
    }

    pub fn work(&self) -> Option<Work> {
        self.running.as_ref().map(|r| r.unit.work())
    }

    /// The number [`Self::run`] or [`Self::ask`] gave what runs now.
    pub fn running_ticket(&self) -> Option<u64> {
        self.running.as_ref()?.unit.ticket()
    }

    /// The running unit has worked for [`STILL_WORKING_AFTER`] and isn't a job.
    pub fn still_working(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.still_working)
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
            || self.job.is_some()
            || !self.queue.is_empty()
            || !self.program_events.is_empty()
    }

    pub fn in_job(&self) -> bool {
        self.job.is_some()
    }

    /// The running unit answers something the user just did, so the plugin may open a popup.
    pub fn answers_user(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.unit.answers_user())
    }

    /// Starts the host unless it runs; tries again after a stop or a failed load.
    pub fn start(&mut self, now: Instant) {
        if matches!(self.state, ProcessState::Starting | ProcessState::Ready) {
            return;
        }
        self.held = false;
        self.starts += 1;
        self.state = ProcessState::Starting;
        let link = self
            .launcher
            .launch(&self.config, self.starts, Arc::clone(&self.sink));
        self.link = Some(link);
        self.queue.push_front(Unit::Load);
        self.next(now);
    }

    pub fn takes_commands(&self) -> Result<(), RunRefusal> {
        if self.held {
            return Err(RunRefusal::Held);
        }
        if self.state == ProcessState::LoadFailed {
            return Err(RunRefusal::NotRunning);
        }
        Ok(())
    }

    /// Queues a command and starts a stopped host.
    pub fn run(
        &mut self,
        command: &str,
        args: Value,
        via: Via,
        now: Instant,
    ) -> Result<u64, RunRefusal> {
        self.enqueue(now, |ticket| Unit::Command {
            ticket,
            command: command.to_owned(),
            args,
            via: via.to_owned(),
            read_tool: false,
        })
    }

    /// Queues a command as an AI tool that only reads: whatever would change something is refused while it runs.
    pub fn run_read_tool(
        &mut self,
        command: &str,
        args: Value,
        now: Instant,
    ) -> Result<u64, RunRefusal> {
        self.enqueue(now, |ticket| Unit::Command {
            ticket,
            command: command.to_owned(),
            args,
            via: VIA_AI.to_owned(),
            read_tool: true,
        })
    }

    fn in_read_tool(&self) -> bool {
        let unit = self.running.as_ref().map(|running| &running.unit);
        matches!(
            unit,
            Some(Unit::Command {
                read_tool: true,
                ..
            })
        )
    }

    /// Queues what HikariSub wants from the plugin and starts a stopped host. A newer request for
    /// suggestions replaces one that still waits.
    pub fn ask(&mut self, ask: Ask, now: Instant) -> Result<u64, RunRefusal> {
        let older = self
            .queue
            .iter()
            .position(|unit| matches!(unit, Unit::Ask { ask: older, .. } if ask.replaces(older)));
        if let Some(older) = older.and_then(|at| self.queue.remove(at)) {
            self.drop_unit(&older, "A newer request replaced it.");
        }
        self.enqueue(now, |ticket| Unit::Ask {
            ticket,
            ask,
            asked: now,
        })
    }

    fn enqueue(&mut self, now: Instant, unit: impl FnOnce(u64) -> Unit) -> Result<u64, RunRefusal> {
        self.takes_commands()?;
        if self.queue.len() >= MAX_QUEUED {
            return Err(RunRefusal::QueueFull);
        }
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.queue.push_back(unit(ticket));
        match self.state {
            ProcessState::Idle | ProcessState::Stopped => self.start(now),
            _ => self.next(now),
        }
        Ok(ticket)
    }

    /// Queues an event for a plugin that runs. A queued event with the same `coalesce` key takes the newer data.
    pub fn deliver(
        &mut self,
        event: &str,
        data: Value,
        coalesce: Option<String>,
        now: Instant,
    ) -> bool {
        if !matches!(self.state, ProcessState::Starting | ProcessState::Ready) {
            return false;
        }
        if coalesce.is_some() {
            let queued = self.queue.iter_mut().find_map(|unit| match unit {
                Unit::Event {
                    coalesce: key,
                    data,
                    ..
                } if *key == coalesce => Some(data),
                _ => None,
            });
            if let Some(queued) = queued {
                *queued = data;
                return true;
            }
        }
        if self.queue.len() >= MAX_QUEUED {
            return false;
        }
        self.queue.push_back(Unit::Event {
            name: event.to_owned(),
            data,
            coalesce,
        });
        self.next(now);
        true
    }

    /// Queues what a plugin's program wrote or how it ended: all of it, in order.
    pub fn deliver_program_event(&mut self, event: ProgramEvent, now: Instant) {
        if !matches!(self.state, ProcessState::Starting | ProcessState::Ready) {
            return;
        }
        self.program_events.push_back(event);
        self.next(now);
    }

    /// From now on the running job learns that it is cancelled when it asks.
    pub fn cancel_job(&mut self) {
        if let Some(job) = &mut self.job {
            job.cancelled = true;
        }
    }

    pub fn force_stop(&mut self) {
        if self.link.is_some() {
            self.held = self.config.background;
            self.stopped(StopReason::ForceStopped, String::new());
        }
    }

    /// Stops the host without a notice, because the plugin is turned off or removed.
    pub fn end(&mut self) {
        self.link = None;
        self.queue.clear();
        self.program_events.clear();
        self.running = None;
        self.timers.clear();
        self.job = None;
        self.notices.clear();
        self.state = ProcessState::Stopped;
    }

    /// Whether the process that made `call` still runs.
    pub fn is_waiting(&self, call: PendingCall) -> bool {
        call.start == self.starts && self.link.is_some()
    }

    pub fn answer(&mut self, call: PendingCall, reply: &ServiceReply, now: Instant) {
        if call.start != self.starts {
            return;
        }
        let Some(link) = &self.link else {
            return;
        };
        let header = Header {
            kind: kind::TERMINAL,
            code: 0,
            ..call.header
        };
        let frame = serde_json::to_vec(reply)
            .ok()
            .and_then(|body| encode(&header, &body))
            .or_else(|| {
                let error = PluginRpcError::internal("the answer is too large");
                let body = serde_json::to_vec(&ServiceReply::refused(error)).ok()?;
                encode(&header, &body)
            });
        if let Some(frame) = frame {
            link.send(frame);
        }
        if let Some(running) = &mut self.running {
            running.open_services = running.open_services.saturating_sub(1);
            if running.open_services == 0 {
                running.since = Some(now);
            }
        }
    }

    pub fn handle(&mut self, message: HostMessage, now: Instant) {
        if message.start != self.starts || self.link.is_none() {
            return;
        }
        match message.body {
            HostMessageBody::Refused(StartRefusal::Sandbox(why)) => self.fail_unconfined(why),
            HostMessageBody::Refused(StartRefusal::Spawn(error)) => {
                self.fail_load(error.to_string());
            }
            HostMessageBody::Closed { diagnostics } if self.state == ProcessState::Starting => {
                self.fail_load(diagnostics);
            }
            HostMessageBody::Closed { diagnostics } => {
                self.stopped(StopReason::Crashed, diagnostics);
            }
            HostMessageBody::Frame(header, payload) if header.kind == kind::REQUEST => {
                self.serve(header, &payload, now);
            }
            HostMessageBody::Frame(header, payload) if header.kind == kind::TERMINAL => {
                let reply = serde_json::from_slice(&payload)
                    .unwrap_or_else(|err| HostReply::err(err.to_string()));
                self.end_unit(header.request, reply, now);
            }
            HostMessageBody::Frame(..) => {}
        }
    }

    /// When [`Self::on_time`] is due next.
    pub fn next_deadline(&self) -> Option<Instant> {
        let timer = self.timers.values().map(|t| t.due).min();
        let watchdog = self
            .running
            .as_ref()
            .filter(|r| self.job.is_none() && !r.still_working)
            .and_then(|r| Some(r.since? + STILL_WORKING_AFTER.saturating_sub(r.spent)));
        timer.into_iter().chain(watchdog).min()
    }

    pub fn on_time(&mut self, now: Instant) {
        if self.job.is_none()
            && let Some(running) = &mut self.running
            && !running.still_working
            && let Some(since) = running.since
            && running.spent + now.saturating_duration_since(since) >= STILL_WORKING_AFTER
        {
            running.still_working = true;
            self.notices.push_back(Notice::WorkChanged);
        }
        let mut fired = Vec::new();
        self.timers.retain(|&id, timer| {
            if timer.due > now {
                return true;
            }
            fired.push((id, timer.every.is_none()));
            match timer.every {
                Some(every) => {
                    timer.due = now + every;
                    true
                }
                None => false,
            }
        });
        for (id, last) in fired {
            let same = |unit: &Unit| matches!(unit, Unit::Timer { id: other, .. } if *other == id);
            let waiting =
                self.running.as_ref().is_some_and(|r| same(&r.unit)) || self.queue.iter().any(same);
            if last || (!waiting && self.queue.len() < MAX_QUEUED) {
                self.queue.push_back(Unit::Timer { id, last });
            }
        }
        self.next(now);
    }

    fn next(&mut self, now: Instant) {
        if self.running.is_some() || self.link.is_none() {
            return;
        }
        if self.state != ProcessState::Ready && self.queue.front() != Some(&Unit::Load) {
            return;
        }
        while let Some(late) = self.queue.pop_front_if(|unit| unit.is_too_late(now)) {
            self.drop_unit(&late, "The plugin was busy for too long.");
        }
        let Some(unit) = self.queue.pop_front().or_else(|| self.next_program_event()) else {
            return;
        };
        let request = self.next_request;
        self.next_request += 1;
        let Some(frame) = encode_request_frame(self.starts, 1, request, &self.request_of(&unit))
        else {
            self.running = Some(Running::begin(unit, request, now));
            self.end_unit(request, HostReply::err("the request is too large"), now);
            return;
        };
        if let Some(link) = &self.link {
            link.send(frame);
        }
        self.running = Some(Running::begin(unit, request, now));
        self.notices.push_back(Notice::WorkChanged);
    }

    fn request_of(&self, unit: &Unit) -> HostRequest {
        let plugin_id = self.config.plugin_id.clone();
        match unit {
            Unit::Load => self.config.load_request(&self.locale, &self.settings_json),
            Unit::Command {
                command, args, via, ..
            } => HostRequest::RunCommand {
                plugin_id,
                id: command.clone(),
                args_json: args.to_string(),
                context_json: json!({ "via": via }).to_string(),
            },
            Unit::Event { name, data, .. } => HostRequest::OnEvent {
                plugin_id,
                name: name.clone(),
                data_json: data.to_string(),
            },
            Unit::Timer { id, last } => HostRequest::OnTimer {
                plugin_id,
                id: *id,
                last: *last,
            },
            Unit::Ask { ask, .. } => ask.request(plugin_id),
        }
    }

    fn serve(&mut self, header: Header, payload: &[u8], now: Instant) {
        let call = PendingCall {
            start: self.starts,
            header,
        };
        if let Some(running) = &mut self.running {
            if let Some(since) = running.since.take() {
                running.spent += now.saturating_duration_since(since);
            }
            running.open_services += 1;
        }
        let request = match serde_json::from_slice::<ServiceCall>(payload) {
            Ok(request) => request,
            Err(err) => {
                let error = PluginRpcError::invalid_params(err.to_string());
                self.answer(call, &ServiceReply::refused(error), now);
                return;
            }
        };
        let refused = change_in(&request).filter(|_| self.in_read_tool());
        if let Some(what) = refused {
            let message =
                format!("{what} can't change anything while the plugin runs as a read AI tool");
            let error = PluginRpcError::refused("refused", message).with_reason("read_tool");
            return self.answer(call, &ServiceReply::refused(error), now);
        }
        match self.serve_own(&request, now) {
            Some(reply) => self.answer(call, &reply, now),
            None => self.notices.push_back(Notice::Service { call, request }),
        }
    }

    fn serve_own(&mut self, request: &ServiceCall, now: Instant) -> Option<ServiceReply> {
        Some(match request {
            ServiceCall::TimerSchedule { .. } | ServiceCall::TimerCancel { .. }
                if !self.config.background =>
            {
                ServiceReply::refused(PluginRpcError::refused(
                    "not_granted",
                    "Timers need the background permission in hikari-plugin.json.",
                ))
            }
            ServiceCall::TimerSchedule { id, ms, repeating } => {
                let wait = Duration::from_millis(u64::from(*ms));
                let every = repeating.then(|| wait.max(MIN_REPEAT));
                self.timers.insert(
                    *id,
                    Timer {
                        due: now + every.unwrap_or(wait),
                        every,
                    },
                );
                ServiceReply::done()
            }
            ServiceCall::TimerCancel { id } => {
                self.timers.remove(id);
                self.queue
                    .retain(|unit| !matches!(unit, Unit::Timer { id: other, .. } if other == id));
                ServiceReply::done()
            }
            ServiceCall::JobBegin {
                id,
                title,
                cancellable,
            } => self.begin_job(*id, title, *cancellable),
            ServiceCall::JobProgress { id, fraction, text } => {
                if self.job.as_ref().is_none_or(|job| job.id != *id) {
                    return Some(ServiceReply::refused(PluginRpcError::refused(
                        "refused",
                        "Begin a job first.",
                    )));
                }
                self.notices.push_back(Notice::JobProgress {
                    fraction: (*fraction >= 0.0).then(|| fraction.min(1.0)),
                    text: text.clone(),
                });
                ServiceReply::done()
            }
            ServiceCall::JobCancelled { id } => ServiceReply::value(&Value::Bool(
                self.job
                    .as_ref()
                    .is_some_and(|job| job.id == *id && job.cancelled),
            )),
            _ => return None,
        })
    }

    fn begin_job(&mut self, id: u64, title: &str, cancellable: bool) -> ServiceReply {
        let refused =
            |message: &str| ServiceReply::refused(PluginRpcError::refused("refused", message));
        let Some(running) = &mut self.running else {
            return refused("Nothing runs that could become a job.");
        };
        let may = match &running.unit {
            Unit::Command { .. } | Unit::Timer { .. } => true,
            Unit::Ask { ask, .. } => ask.is_format(),
            unit => unit.is_user_click(),
        };
        if !may {
            return refused(
                "Only a command, a timer, a format call or a click in the plugin's own panel or dialog can become a job.",
            );
        }
        if self.job.is_some() {
            return refused("This is a job already.");
        }
        running.still_working = false;
        self.notices.push_back(Notice::JobBegan {
            work: running.unit.work(),
            title: title.to_owned(),
            cancellable,
        });
        self.notices.push_back(Notice::WorkChanged);
        self.job = Some(Job {
            id,
            cancelled: false,
        });
        ServiceReply::done()
    }

    fn end_job(&mut self) {
        if self.job.take().is_some() {
            self.notices.push_back(Notice::JobEnded);
        }
    }

    fn end_unit(&mut self, request: u64, reply: HostReply, now: Instant) {
        let Some(running) = self.running.take_if(|r| r.request == request) else {
            return;
        };
        self.end_job();
        self.notices.push_back(Notice::UnitEnded);
        self.notices.push_back(Notice::WorkChanged);
        let broken_off = reply.broken_off;
        let result = match reply {
            HostReply {
                ok: true, result, ..
            } => Ok(result.unwrap_or(Value::Null)),
            HostReply { error, .. } => Err(error.unwrap_or_default()),
        };
        let why = result.as_ref().err().cloned().unwrap_or_default();
        match running.unit {
            Unit::Load => match result {
                Ok(_) => {
                    self.state = ProcessState::Ready;
                    self.notices.push_back(Notice::Loaded);
                }
                Err(message) => {
                    self.fail_load(message);
                    return;
                }
            },
            Unit::Command {
                ticket, command, ..
            } => self.notices.push_back(Notice::CommandEnded {
                ticket,
                command,
                result,
            }),
            Unit::Event { name, .. } => self.event_ended(name, result),
            Unit::Timer { .. } => self.event_ended("timer".to_owned(), result),
            Unit::Ask { ticket, .. } => {
                self.notices.push_back(Notice::Answered { ticket, result });
            }
        }
        if broken_off {
            self.stopped(StopReason::Crashed, why);
        } else {
            self.next(now);
        }
    }

    fn next_program_event(&mut self) -> Option<Unit> {
        self.program_events.pop_front().map(|event| Unit::Event {
            name: event.name().to_owned(),
            data: event.into_data(),
            coalesce: None,
        })
    }

    fn event_ended(&mut self, event: String, result: Result<Value, String>) {
        if let Err(message) = result {
            self.notices
                .push_back(Notice::EventFailed { event, message });
        }
    }

    fn drop_unit(&mut self, unit: &Unit, message: &str) {
        if let Some(ticket) = unit.ticket() {
            self.notices.push_back(Notice::CommandDropped {
                ticket,
                message: message.to_owned(),
            });
        }
    }

    fn fail_pending(&mut self, message: &str) {
        let running = self.running.take().map(|r| r.unit);
        for unit in running.into_iter().chain(std::mem::take(&mut self.queue)) {
            self.drop_unit(&unit, message);
        }
        self.program_events.clear();
        self.timers.clear();
        self.end_job();
        self.link = None;
    }

    fn fail_load(&mut self, message: String) {
        self.fail_start(&message);
        self.notices.push_back(Notice::LoadFailed(message));
    }

    fn fail_unconfined(&mut self, why: String) {
        self.fail_start(&why);
        self.notices.push_back(Notice::Unconfined(why));
    }

    fn fail_start(&mut self, message: &str) {
        self.fail_pending(message);
        self.state = ProcessState::LoadFailed;
        message.clone_into(&mut self.load_error);
    }

    fn stopped(&mut self, reason: StopReason, diagnostics: String) {
        self.fail_pending("The plugin stopped.");
        self.state = ProcessState::Stopped;
        self.notices.push_back(Notice::Stopped {
            reason,
            diagnostics,
        });
    }
}

impl Running {
    fn begin(unit: Unit, request: u64, now: Instant) -> Self {
        Self {
            unit,
            request,
            open_services: 0,
            spent: Duration::ZERO,
            since: Some(now),
            still_working: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use hikari_seams::{SandboxCoverage, SandboxProfile};

    use super::*;
    use crate::backlog::Backlog;
    use crate::output::ProcessOutput;
    use crate::programs::ProgramEncoding;

    #[derive(Clone, Default)]
    struct FakeHost {
        sent: Arc<Mutex<Vec<(Header, Value)>>>,
    }

    struct FakeLink(FakeHost);

    impl HostLink for FakeLink {
        fn send(&self, frame: Vec<u8>) {
            let mut decoder = Decoder::new();
            decoder.feed(&frame);
            let frame = decoder.take_frame().unwrap();
            let body = serde_json::from_slice(decoder.payload(&frame)).unwrap();
            self.0.sent.lock().unwrap().push((frame.header, body));
        }

        fn kill(&self) {}
    }

    impl HostLauncher for FakeHost {
        fn launch(
            &self,
            _config: &HostLaunchConfig,
            _start: u64,
            _sink: HostMessageSink,
        ) -> Box<dyn HostLink> {
            Box::new(FakeLink(self.clone()))
        }
    }

    fn config(background: bool) -> HostLaunchConfig {
        HostLaunchConfig {
            host_binary: "hikari-plugin-host".into(),
            plugin_id: "com.example.p".to_owned(),
            version: "1.0.0".to_owned(),
            tier: TrustTier::Restricted,
            plugin_root: "/p".into(),
            wasm_path: "/p/main.wasm".into(),
            compiled_dir: "/compiled".into(),
            background,
        }
    }

    struct Bench {
        process: PluginProcess,
        host: FakeHost,
        now: Instant,
        calls: u64,
    }

    impl Bench {
        fn started(background: bool) -> Self {
            let host = FakeHost::default();
            let config = config(background);
            let process = PluginProcess::new(config, Arc::new(host.clone()), Arc::new(|_| {}));
            let mut bench = Self {
                process,
                host,
                now: Instant::now(),
                calls: 0,
            };
            bench.process.start(bench.now);
            bench.finish(HostReply::ok(json!({})));
            bench.notices();
            bench
        }

        fn sent(&self) -> (Header, Value) {
            self.host.sent.lock().unwrap().last().unwrap().clone()
        }

        fn sent_ops(&self) -> Vec<String> {
            let sent = self.host.sent.lock().unwrap();
            sent.iter()
                .filter_map(|(_, body)| Some(body.get("op")?.as_str()?.to_owned()))
                .collect()
        }

        fn frame(&mut self, header: Header, body: &impl serde::Serialize) {
            let message = HostMessage {
                plugin: "com.example.p".to_owned(),
                start: header.session,
                body: HostMessageBody::Frame(header, serde_json::to_vec(body).unwrap()),
            };
            self.process.handle(message, self.now);
        }

        fn finish(&mut self, reply: HostReply) {
            let running = self.process.running.as_ref().unwrap().request;
            let header = Header {
                kind: kind::TERMINAL,
                session: self.process.starts,
                request: running,
                ..Header::default()
            };
            self.frame(header, &reply);
        }

        fn call(&mut self, call: &ServiceCall) {
            self.calls += 1;
            let header = Header {
                kind: kind::REQUEST,
                session: self.process.starts,
                request: self.calls,
                ..Header::default()
            };
            self.frame(header, call);
        }

        fn close(&mut self) {
            let message = HostMessage {
                plugin: "com.example.p".to_owned(),
                start: self.process.starts,
                body: HostMessageBody::Closed {
                    diagnostics: "boom".to_owned(),
                },
            };
            self.process.handle(message, self.now);
        }

        fn wait(&mut self, time: Duration) {
            self.now += time;
            self.process.on_time(self.now);
        }

        fn notices(&mut self) -> Vec<Notice> {
            std::iter::from_fn(|| self.process.take_notice())
                .filter(|n| *n != Notice::WorkChanged)
                .collect()
        }
    }

    fn ask() -> ServiceCall {
        ServiceCall::DialogAsk {
            dialog_id: "d".to_owned(),
            spec_json: "{}".to_owned(),
        }
    }

    #[test]
    fn a_service_call_is_answered_later_and_its_wait_is_not_the_plugins_work() {
        let mut b = Bench::started(false);
        b.process.run("go", json!({}), "menu", b.now).unwrap();
        assert!(b.process.answers_user());
        b.call(&ask());
        let Some(Notice::Service { call, .. }) = b.notices().pop() else {
            panic!("the call is passed on");
        };
        b.wait(Duration::from_secs(3600));
        assert!(!b.process.still_working());

        b.process
            .answer(call, &ServiceReply::value(&json!({"button": "ok"})), b.now);
        let (header, reply) = b.sent();
        assert_eq!((header.kind, header.request), (kind::TERMINAL, 1));
        assert_eq!(reply["payload_json"], r#"{"button":"ok"}"#);
        b.wait(STILL_WORKING_AFTER);
        assert!(b.process.still_working());

        b.finish(HostReply::ok(json!(3)));
        assert!(b.notices().contains(&Notice::CommandEnded {
            ticket: 1,
            command: "go".to_owned(),
            result: Ok(json!(3)),
        }));
    }

    #[test]
    fn work_runs_one_unit_at_a_time_and_queued_events_take_the_newest_data() {
        let mut b = Bench::started(false);
        b.process.run("go", json!({}), "menu", b.now).unwrap();
        for revision in 1..=3 {
            let key = Some("document.changed".to_owned());
            b.process.deliver(
                "document.changed",
                json!({"revision": revision}),
                key,
                b.now,
            );
        }
        b.process.deliver("panel.event", json!({}), None, b.now);
        assert_eq!(b.sent_ops(), ["load", "run_command"]);
        b.finish(HostReply::ok(Value::Null));
        assert_eq!(b.sent().1["data_json"], r#"{"revision":3}"#);
        b.finish(HostReply::ok(Value::Null));
        assert_eq!(b.sent().1["name"], "panel.event");
    }

    #[test]
    fn program_output_arrives_whole_and_in_order_however_long_the_plugin_is_busy() {
        let mut b = Bench::started(false);
        b.process
            .deliver("document.changed", json!({}), None, b.now);
        let (sink, heard) = mpsc::channel();
        let sink = Mutex::new(sink);
        let output = ProcessOutput::new(
            "tidy",
            "p1",
            ProgramEncoding::Utf8,
            Backlog::new(1024 * 1024),
            Arc::new(move |event| sink.lock().unwrap().send(event).unwrap()),
        );
        let numbers =
            |range: Range<usize>| -> String { range.map(|number| format!("{number}\n")).collect() };
        for number in 0..30_000 {
            if number == 100 {
                output.tell("stderr", b"half\n");
            }
            output.tell("stdout", format!("{number}\n").as_bytes());
        }
        for event in heard.try_iter() {
            b.process.deliver_program_event(event, b.now);
        }
        let ended = ProgramEvent::Exited {
            plugin_id: "tidy".to_owned(),
            process: "p1".to_owned(),
            exit_code: 0,
            stopped: false,
        };
        b.process.deliver_program_event(ended, b.now);

        let mut events = Vec::new();
        while events
            .last()
            .is_none_or(|(name, _)| name != "program.exited")
        {
            b.finish(HostReply::ok(json!({})));
            let (_, sent) = b.sent();
            let data: Value = serde_json::from_str(sent["data_json"].as_str().unwrap()).unwrap();
            events.push((sent["name"].as_str().unwrap().to_owned(), data));
        }
        let text = |at: usize| events[at].1["data"].as_str().unwrap();
        assert_eq!(text(0), numbers(0..100));
        assert_eq!(
            (text(1), &events[1].1["stream"]),
            ("half\n", &json!("stderr"))
        );
        let rest: String = (2..events.len() - 1).map(text).collect();
        assert_eq!(rest, numbers(100..30_000));
        assert_eq!(events.len(), 6);
    }

    #[test]
    fn a_crash_fails_the_waiting_commands_and_the_next_command_starts_again() {
        let mut b = Bench::started(false);
        b.process.run("one", json!({}), "menu", b.now).unwrap();
        b.process.run("two", json!({}), "menu", b.now).unwrap();
        b.call(&ask());
        let Some(Notice::Service { call: stale, .. }) = b.notices().pop() else {
            panic!("the call is passed on");
        };
        b.close();
        let ended = b.notices();
        let dropped: Vec<u64> = ended
            .iter()
            .filter_map(|n| match n {
                Notice::CommandDropped { ticket, .. } => Some(*ticket),
                _ => None,
            })
            .collect();
        assert_eq!(dropped, [1, 2]);
        assert_eq!(
            ended.last(),
            Some(&Notice::Stopped {
                reason: StopReason::Crashed,
                diagnostics: "boom".to_owned(),
            })
        );
        assert!(
            !b.process
                .deliver("document.changed", json!({}), None, b.now)
        );

        b.process.run("three", json!({}), "menu", b.now).unwrap();
        assert_eq!(b.sent_ops().last().unwrap(), "load");
        let before = b.host.sent.lock().unwrap().len();
        b.process.answer(stale, &ServiceReply::done(), b.now);
        assert_eq!(b.host.sent.lock().unwrap().len(), before);
    }

    #[test]
    fn a_call_that_breaks_the_code_off_stops_the_plugin_and_the_next_command_starts_it() {
        let mut b = Bench::started(false);
        b.process.run("bad", json!({}), "menu", b.now).unwrap();
        b.finish(HostReply::broken_off("boom"));
        assert_eq!(
            b.notices().last(),
            Some(&Notice::Stopped {
                reason: StopReason::Crashed,
                diagnostics: "boom".to_owned(),
            })
        );
        b.process.run("next", json!({}), "menu", b.now).unwrap();
        b.finish(HostReply::ok(json!({})));
        assert_eq!(b.sent().1["id"], "next");
        assert_eq!(b.sent().0.session, 2);
    }

    #[test]
    fn a_background_plugin_the_user_stopped_waits_for_them_to_start_it() {
        let mut b = Bench::started(true);
        b.process.force_stop();
        let refused = b.process.run("go", json!({}), "api", b.now);
        assert_eq!(refused, Err(RunRefusal::Held));
        assert_eq!(b.process.state(), ProcessState::Stopped);
        b.process.start(b.now);
        assert!(b.process.run("go", json!({}), "api", b.now).is_ok());
    }

    #[test]
    fn only_background_plugins_have_timers_and_a_slow_one_does_not_pile_up() {
        let every = ServiceCall::TimerSchedule {
            id: 7,
            ms: 1,
            repeating: true,
        };
        let mut b = Bench::started(false);
        b.process.run("go", json!({}), "menu", b.now).unwrap();
        b.call(&every);
        assert_eq!(b.sent().1["error"]["kind"], "not_granted");
        assert_eq!(b.process.next_deadline(), Some(b.now + STILL_WORKING_AFTER));

        let mut b = Bench::started(true);
        b.process.run("go", json!({}), "menu", b.now).unwrap();
        b.call(&every);
        assert_eq!(b.process.next_deadline(), Some(b.now + MIN_REPEAT));
        for _ in 0..5 {
            b.wait(MIN_REPEAT);
        }
        assert_eq!(b.process.queue.len(), 1);
    }

    #[test]
    fn a_one_shot_timer_still_fires_when_the_queue_is_full() {
        let mut b = Bench::started(true);
        b.process.run("go", json!({}), "menu", b.now).unwrap();
        b.call(&ServiceCall::TimerSchedule {
            id: 7,
            ms: 1,
            repeating: false,
        });
        for _ in 0..MAX_QUEUED {
            assert!(b.process.deliver("panel.event", json!({}), None, b.now));
        }
        b.wait(Duration::from_millis(1));
        for _ in 0..=MAX_QUEUED {
            b.finish(HostReply::ok(Value::Null));
        }
        assert_eq!(b.sent_ops().last().unwrap(), "on_timer");
        assert_eq!(b.sent().1["id"], 7);
    }

    #[test]
    fn a_read_ai_tool_changes_nothing_while_it_runs() {
        let api = |operation: &str| ServiceCall::ApiCall {
            operation: operation.to_owned(),
            params_json: "{}".to_owned(),
        };
        let call = |operation: &str| (operation.to_owned(), "{}".to_owned());
        let (files_op, files_params) = call("files.write");
        let (net_op, net_params) = call("net.fetch");
        let changes = [
            api("document.apply"),
            api("programs.start"),
            api("files.write"),
            api("net.fetch"),
            ServiceCall::FilesCall {
                operation: files_op,
                params_json: files_params,
            },
            ServiceCall::NetCall {
                operation: net_op,
                params_json: net_params,
            },
            ServiceCall::SettingSet {
                id: "a".to_owned(),
                value_json: "1".to_owned(),
            },
        ];
        let mut b = Bench::started(false);
        b.process.run_read_tool("count", json!({}), b.now).unwrap();
        b.process.run("fix", json!({}), VIA_AI, b.now).unwrap();
        for change in &changes {
            b.call(change);
            assert_eq!(b.sent().1["ok"], false, "{change:?}");
        }
        assert!(b.notices().is_empty());
        b.call(&api("lines.list"));
        assert!(matches!(b.notices()[..], [Notice::Service { .. }]));

        b.finish(HostReply::ok(Value::Null));
        b.notices();
        for change in &changes {
            b.call(change);
            assert!(
                matches!(b.notices()[..], [Notice::Service { .. }]),
                "{change:?}"
            );
        }
    }

    #[test]
    fn jobs_start_only_from_what_the_user_did_and_learn_when_they_are_cancelled() {
        let begin = ServiceCall::JobBegin {
            id: 1,
            title: "Scan".to_owned(),
            cancellable: true,
        };
        let mut b = Bench::started(false);
        let show = json!({"kind": "show"});
        b.process.deliver("panel.event", show, None, b.now);
        b.call(&begin);
        assert_eq!(b.sent().1["ok"], false);
        assert!(!b.process.answers_user());
        b.finish(HostReply::ok(Value::Null));

        let click = json!({"kind": "click", "widget": "scan"});
        b.process.deliver("panel.event", click, None, b.now);
        b.call(&begin);
        assert_eq!(b.sent().1["ok"], true);
        b.wait(STILL_WORKING_AFTER * 2);
        assert!(!b.process.still_working());
        b.process.cancel_job();
        b.call(&ServiceCall::JobCancelled { id: 1 });
        assert_eq!(b.sent().1["payload_json"], "true");
        b.finish(HostReply::ok(Value::Null));
        assert!(b.notices().contains(&Notice::JobEnded));
    }

    #[test]
    fn requests_for_suggestions_are_replaced_or_dropped_when_late_and_format_calls_wait() {
        let mut b = Bench::started(false);
        b.process.run("go", json!({}), "menu", b.now).unwrap();
        let export = Ask::Export {
            format: "cues".to_owned(),
            snapshot: json!({"lines": []}).to_string(),
            options: json!({}),
        };
        b.process.ask(export, b.now).unwrap();
        for text in ["\\f", "\\fa"] {
            let request = json!({"text": text});
            b.process.ask(Ask::Completion(request), b.now).unwrap();
        }
        let dropped = |notices: Vec<Notice>| -> Vec<u64> {
            let ticket = |notice: &Notice| match notice {
                Notice::CommandDropped { ticket, .. } => Some(*ticket),
                _ => None,
            };
            notices.iter().filter_map(ticket).collect()
        };
        assert_eq!(dropped(b.notices()), [3]);

        b.wait(PROVIDER_WAIT);
        b.finish(HostReply::ok(Value::Null));
        let begin = ServiceCall::JobBegin {
            id: 1,
            title: "Writing".to_owned(),
            cancellable: true,
        };
        b.call(&begin);
        assert_eq!(b.sent().1["ok"], true);
        b.finish(HostReply::ok(json!({"bytes_b64": "aGk="})));
        let ended = b.notices();
        assert!(ended.contains(&Notice::Answered {
            ticket: 2,
            result: Ok(json!({"bytes_b64": "aGk="})),
        }));
        assert_eq!(dropped(ended), [4]);
        assert_eq!(b.sent_ops().last().unwrap(), "export_format");
    }

    #[derive(Debug)]
    struct BrokenSandbox;

    impl SandboxLauncher for BrokenSandbox {
        fn system_coverage(&self, _network: bool) -> SandboxCoverage {
            SandboxCoverage {
                files: true,
                network: true,
                missing: String::new(),
            }
        }

        fn coverage(&self, _profile: &SandboxProfile) -> SandboxCoverage {
            SandboxCoverage {
                missing: "no user namespaces".to_owned(),
                ..SandboxCoverage::default()
            }
        }

        fn start(
            &self,
            _profile: &SandboxProfile,
            _start: &ProcessStart,
        ) -> std::io::Result<StartedProcess> {
            panic!("a plugin host started without its sandbox")
        }
    }

    #[test]
    fn a_host_whose_sandbox_failed_never_starts() {
        let folder = std::env::temp_dir().join(format!("hk-unconfined-{}", std::process::id()));
        let config = HostLaunchConfig {
            compiled_dir: folder.clone(),
            ..config(false)
        };
        let (messages, received) = mpsc::channel();
        let messages = Mutex::new(messages);
        let mut process = PluginProcess::new(
            config,
            Arc::new(ConfinedHostLauncher(Arc::new(BrokenSandbox))),
            Arc::new(move |message| messages.lock().unwrap().send(message).unwrap()),
        );
        process.start(Instant::now());
        process.handle(received.recv().unwrap(), Instant::now());
        assert_eq!(process.state(), ProcessState::LoadFailed);
        let refused = Notice::Unconfined("no user namespaces".to_owned());
        assert!(std::iter::from_fn(|| process.take_notice()).any(|notice| notice == refused));
        let _ = fs::remove_dir_all(folder);
    }
}
