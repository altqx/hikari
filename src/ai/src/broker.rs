//! Starts the agents (Claude Code, Codex and ACP agents) for the AI sidecar and relays their stdio.

mod antigravity;
mod guards;
mod roots;
mod specs;

pub use antigravity::*;
pub use guards::*;
pub use roots::{LentRoots, lend_roots, system_roots};
pub use specs::*;

use crate::mcp_bridge::MCP_TOKEN_VARIABLE;
use crate::mcp_server::{McpServer, PipeAdmits, new_mcp_token};
use crate::sandbox::{
    AgentPipe, ProcessHandle, ProcessStart, Sandbox, SandboxLauncher, SandboxProfile,
    StartedProcess, start_unconfined, warn_incomplete,
};
use crate::sidecar_host::{
    AiSidecarHost, WeakSidecarHost, current_environment, rpc, sidecar_environment,
};
use serde_json::{Value, json};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::Duration;

pub const AGENT_START: &str = "_hikari/agent.start";
pub const AGENT_WRITE: &str = "_hikari/agent.write";
pub const AGENT_CLOSE_INPUT: &str = "_hikari/agent.closeInput";
pub const AGENT_KILL: &str = "_hikari/agent.kill";
pub const AGENT_OUTPUT: &str = "_hikari/agent.output";
pub const AGENT_EXIT: &str = "_hikari/agent.exit";

pub const MAX_RUNNING_AGENTS: usize = 8;

const MAX_LINE_BYTES: usize = 64 << 20;
const EXIT_CHECK: Duration = Duration::from_millis(500);
const CLOSING_EXIT_CHECK: Duration = Duration::from_millis(10);
const LEFT_OVER_OUTPUT_WAIT: Duration = Duration::from_secs(2);

/// Where an agent session's private MCP channel listens: a URL on 127.0.0.1, or on Windows, where
/// a confined agent can't reach loopback, a pipe that only the agent's own processes may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelAddress {
    Url(String),
    Pipe(String),
}

impl Default for ChannelAddress {
    fn default() -> Self {
        Self::Url(String::new())
    }
}

impl ChannelAddress {
    pub(crate) const IS_PIPE: bool = cfg!(windows);

    /// The address, and the pipe there, which `server` doesn't serve yet.
    fn open(
        server: &McpServer,
        sandbox: Option<&Sandbox>,
    ) -> Result<(Self, Option<Arc<dyn AgentPipe>>), String> {
        if Self::IS_PIPE {
            let sandbox = sandbox.ok_or("the agent has no sandbox")?;
            let pipe = sandbox.launcher.open_pipe(&sandbox.profile);
            let pipe = pipe.map_err(|e| e.to_string())?;
            return Ok((Self::Pipe(pipe.name().to_owned()), Some(pipe)));
        }
        let port = server.listen_http(0)?;
        Ok((Self::Url(format!("http://127.0.0.1:{port}/mcp")), None))
    }
}

/// Starts a process that is already in its own sandbox, or says why it can't.
pub type ConfinedStart = Arc<dyn Fn() -> Result<StartedProcess, String> + Send + Sync>;
pub type ArgValidator = Arc<dyn Fn(&[String]) -> Result<(), String> + Send + Sync>;
pub type BeforeHook = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
pub type AfterHook = Arc<dyn Fn() + Send + Sync>;
pub type GuardFactory = Arc<dyn Fn() -> Box<dyn AgentGuard> + Send + Sync>;
pub type ChannelArguments = Arc<dyn Fn(&ChannelAddress) -> Vec<String> + Send + Sync>;
pub type ChannelGuard = Arc<dyn Fn(&ChannelAddress, &str) -> Box<dyn AgentGuard> + Send + Sync>;

/// An agent CLI the app starts for the sidecar.
#[derive(Clone, Default)]
pub struct AgentSpec {
    /// From the app's settings or PATH, never from the sidecar.
    pub program: PathBuf,
    /// Go before the sidecar's arguments.
    pub arguments: Vec<String>,
    pub working_directory: Option<PathBuf>,
    /// Added to the clean environment the sidecar gets.
    pub environment: BTreeMap<String, String>,
    /// The variables the sidecar may set.
    pub allowed_env: BTreeSet<String>,
    /// The agent runs with the user's full rights without one.
    pub sandbox: Option<SandboxProfile>,
    /// Starts only where the whole of `sandbox` applies, with `environment` as its whole environment.
    pub confined: bool,
    /// Starts the process in place of `program` and everything above that describes it.
    pub start: Option<ConfinedStart>,
    /// Why the sidecar's arguments are refused.
    pub validate_arguments: Option<ArgValidator>,
    pub guard: Option<GuardFactory>,
    /// Gives each process a private MCP channel for the session the sidecar names: the arguments
    /// that point the agent at it. The token goes in `HIKARI_MCP_TOKEN`.
    pub channel_arguments: Option<ChannelArguments>,
    /// Gives each process a private MCP channel for the session the sidecar names, through a guard
    /// that names the channel and its token in the agent's own protocol.
    pub channel_guard: Option<ChannelGuard>,
    /// Runs before the process starts, which it doesn't on an error.
    pub before: Option<BeforeHook>,
    /// Runs after the process ended.
    pub after: Option<AfterHook>,
}

pub type AgentNotify = Arc<dyn Fn(&str, Value) + Send + Sync>;
/// A JSON-RPC error code and message.
pub type Refusal = (i32, String);
pub type AgentAnswer = Box<dyn FnOnce(Result<Value, Refusal>) + Send>;

fn invalid(why: impl Into<String>) -> Refusal {
    (rpc::INVALID_PARAMS, why.into())
}

fn busy(why: impl Into<String>) -> Refusal {
    (rpc::BUSY, why.into())
}

#[derive(Clone, Copy)]
enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Copy)]
enum Side {
    Sidecar,
    Agent,
}

struct Guarded {
    guard: Box<dyn AgentGuard>,
    sidecar_line: Vec<u8>,
    agent_line: Vec<u8>,
}

/// The lines `data` completes after `partial`, or nothing when a line grows past the limit.
fn take_lines(partial: &mut Vec<u8>, data: &[u8]) -> Option<Vec<Vec<u8>>> {
    if partial.len() + data.len() > MAX_LINE_BYTES {
        return None;
    }
    let mut lines = Vec::new();
    let mut rest = data;
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        partial.extend_from_slice(&rest[..end]);
        lines.push(std::mem::take(partial));
        rest = &rest[end + 1..];
    }
    partial.extend_from_slice(rest);
    Some(lines)
}

fn joined(lines: &[Vec<u8>]) -> Vec<u8> {
    lines
        .iter()
        .flat_map(|line| line.iter().copied().chain(*b"\n"))
        .collect()
}

enum Stage {
    Starting,
    Running {
        process: Box<dyn ProcessHandle>,
        after: Option<AfterHook>,
    },
    Ended,
}

struct RunningAgent {
    id: u64,
    name: String,
    guarded: Option<Mutex<Guarded>>,
    input: Mutex<Option<Sender<Vec<u8>>>>,
    channel: Mutex<Option<McpServer>>,
    stage: Mutex<Stage>,
    ending: Once,
}

impl RunningAgent {
    fn send(&self, data: Vec<u8>) {
        if !data.is_empty()
            && let Some(input) = &*self.input.lock().expect("agent input")
        {
            let _ = input.send(data);
        }
    }

    /// Lets only this agent's own processes use its pipe. A client that comes while the agent
    /// starts waits until it has started.
    fn admits(self: &Arc<Self>) -> PipeAdmits {
        let agent = Arc::downgrade(self);
        Box::new(move |pid| {
            agent
                .upgrade()
                .is_some_and(|agent| match &*agent.stage.lock().expect("agent stage") {
                    Stage::Running { process, .. } => process.runs(pid),
                    Stage::Starting | Stage::Ended => false,
                })
        })
    }

    /// What the guard leaves for the sidecar of what `from` said, or nothing when a line is over
    /// the limit.
    fn route(&self, guarded: &Mutex<Guarded>, data: &[u8], from: Side) -> Option<Vec<u8>> {
        let mut guarded = guarded.lock().expect("agent guard");
        let Guarded {
            guard,
            sidecar_line,
            agent_line,
        } = &mut *guarded;
        let partial = match from {
            Side::Sidecar => sidecar_line,
            Side::Agent => agent_line,
        };
        let mut to_sidecar = Vec::new();
        for line in take_lines(partial, data)? {
            let lines = match from {
                Side::Sidecar => guard.on_sidecar_line(&line),
                Side::Agent => guard.on_agent_line(&line),
            };
            self.send(joined(&lines.to_agent));
            to_sidecar.extend(joined(&lines.to_sidecar));
        }
        Some(to_sidecar)
    }
}

/// What one start needs once it has been allowed.
struct Launch {
    start: Option<ConfinedStart>,
    process: ProcessStart,
    sandbox: Option<Sandbox>,
    before: Option<BeforeHook>,
    after: Option<AfterHook>,
    input: Receiver<Vec<u8>>,
}

#[derive(Default)]
struct Table {
    closed: bool,
    agents: HashMap<u64, Arc<RunningAgent>>,
}

struct Shared {
    specs: Mutex<BTreeMap<String, AgentSpec>>,
    table: Mutex<Table>,
    notify: Mutex<Option<AgentNotify>>,
    host: Arc<Mutex<Option<WeakSidecarHost>>>,
    launcher: Option<Arc<dyn SandboxLauncher>>,
}

/// Answers the sidecar's `_hikari/agent.*` requests: starts the agents the app knows, each in its
/// own sandbox and under the process number the sidecar picked, and relays their stdio as
/// `_hikari/agent.output` and `_hikari/agent.exit` notifications. Every agent ends with the sidecar
/// that started it.
pub struct AgentBroker {
    shared: Arc<Shared>,
}

impl AgentBroker {
    pub fn new(launcher: Option<Arc<dyn SandboxLauncher>>) -> Self {
        Self {
            shared: Arc::new(Shared {
                specs: Mutex::default(),
                table: Mutex::default(),
                notify: Mutex::default(),
                host: Arc::default(),
                launcher,
            }),
        }
    }

    pub fn register(&self, agent: impl Into<String>, spec: AgentSpec) {
        self.shared
            .specs
            .lock()
            .expect("agent specs")
            .insert(agent.into(), spec);
    }

    /// Starts no more of `agent`; those running go on.
    pub fn unregister(&self, agent: &str) {
        self.shared.specs.lock().expect("agent specs").remove(agent);
    }

    pub fn has_spec(&self, agent: &str) -> bool {
        self.shared
            .specs
            .lock()
            .expect("agent specs")
            .contains_key(agent)
    }

    pub fn attach(&self, host: &AiSidecarHost) {
        *self.shared.host.lock().expect("agent host") = Some(host.weak());
        let notified = host.weak();
        self.set_notify(Arc::new(move |method, params| {
            notified.notify(method, params)
        }));
        for method in [AGENT_START, AGENT_WRITE, AGENT_CLOSE_INPUT, AGENT_KILL] {
            let shared = Arc::downgrade(&self.shared);
            host.handle(
                method,
                Arc::new(move |params, request| {
                    let answer = move |result: Result<Value, Refusal>| match result {
                        Ok(value) => request.respond(value),
                        Err((code, why)) => request.fail(code, why, Value::Null),
                    };
                    match shared.upgrade() {
                        Some(shared) => shared.call(method, &params, Box::new(answer)),
                        None => answer(Err(busy("agents aren't available"))),
                    }
                }),
            );
        }
        let shared = Arc::downgrade(&self.shared);
        host.on_process_ended(Arc::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared.kill_all();
            }
        }));
    }

    pub fn set_notify(&self, notify: AgentNotify) {
        *self.shared.notify.lock().expect("agent notify") = Some(notify);
    }

    /// Answers one `_hikari/agent.*` request.
    pub fn call(&self, method: &str, params: &Value, answer: AgentAnswer) {
        self.shared.call(method, params, answer);
    }

    pub fn running_count(&self) -> usize {
        self.shared.agents(|_| true).len()
    }

    pub fn running_for(&self, agent: &str) -> usize {
        self.shared.agents(|running| running.name == agent).len()
    }

    /// Kills every process of `agent` and reports each exit, as `agent.kill` does for one.
    pub fn kill_agent(&self, agent: &str) {
        for running in self.shared.agents(|running| running.name == agent) {
            self.shared.end(&running, Some(-1));
        }
    }

    pub fn kill_all(&self) {
        self.shared.kill_all();
    }
}

impl Drop for AgentBroker {
    fn drop(&mut self) {
        self.shared.table.lock().expect("agents").closed = true;
        self.shared.kill_all();
    }
}

impl Shared {
    fn agents(&self, wanted: impl Fn(&RunningAgent) -> bool) -> Vec<Arc<RunningAgent>> {
        let table = self.table.lock().expect("agents");
        table
            .agents
            .values()
            .filter(|a| wanted(a))
            .cloned()
            .collect()
    }

    fn call(self: &Arc<Self>, method: &str, params: &Value, answer: AgentAnswer) {
        if method == AGENT_START {
            return self.start(params, answer);
        }
        let agent = params["process"].as_u64().and_then(|id| {
            let table = self.table.lock().expect("agents");
            table.agents.get(&id).cloned()
        });
        let Some(agent) = agent else {
            return answer(Err(invalid("no such agent process")));
        };
        match method {
            AGENT_WRITE => {
                let data = params["data"]
                    .as_str()
                    .and_then(|data| hikari_base64::decode(data.as_bytes()));
                let Some(data) = data else {
                    return answer(Err(invalid("data must be base64")));
                };
                self.write(&agent, data);
            }
            AGENT_CLOSE_INPUT => drop(agent.input.lock().expect("agent input").take()),
            AGENT_KILL => self.end(&agent, Some(-1)),
            _ => {
                let why = format!("unknown method {method}");
                return answer(Err((rpc::METHOD_NOT_FOUND, why)));
            }
        }
        answer(Ok(json!({})));
    }

    fn start(self: &Arc<Self>, params: &Value, answer: AgentAnswer) {
        match self.admit(params) {
            Ok((agent, launch)) => {
                let shared = Arc::clone(self);
                thread::spawn(move || shared.launch(&agent, launch, answer));
            }
            Err(refusal) => answer(Err(refusal)),
        }
    }

    /// Checks a start against the agent's spec and opens its tools channel.
    fn admit(&self, params: &Value) -> Result<(Arc<RunningAgent>, Launch), Refusal> {
        let name = params["agent"].as_str().unwrap_or_default();
        let spec = self.specs.lock().expect("agent specs").get(name).cloned();
        let spec = spec.ok_or_else(|| invalid("Hikari doesn't know that agent"))?;
        let id = params["process"]
            .as_u64()
            .filter(|&id| id > 0)
            .ok_or_else(|| invalid("process must be a positive number"))?;
        let mut arguments = sidecar_arguments(&params["args"])?;
        if let Some(validate) = &spec.validate_arguments {
            validate(&arguments).map_err(invalid)?;
        }
        let sandbox = self.sandbox_for(name, &spec)?;

        let mut environment = if spec.confined {
            BTreeMap::new()
        } else {
            sidecar_environment(&current_environment())
        };
        environment.extend(spec.environment);
        for (variable, value) in params["env"].as_object().into_iter().flatten() {
            if let Some(value) = value.as_str()
                && spec.allowed_env.contains(variable)
            {
                environment.insert(variable.clone(), value.to_owned());
            }
        }

        let mut guard = spec.guard.as_ref().map(|make| make());
        let mut channel = None;
        let mut pipe = None;
        if spec.channel_arguments.is_some() || spec.channel_guard.is_some() {
            let session = params["session"].as_str().filter(|s| !s.is_empty());
            let session =
                session.ok_or_else(|| invalid("this agent needs the session it serves"))?;
            let host = Arc::clone(&self.host);
            let token = new_mcp_token();
            let server = McpServer::new(
                Arc::new(move || host.lock().expect("agent host").clone()),
                token.clone(),
            );
            server.set_channel(session);
            let (address, opened) = ChannelAddress::open(&server, sandbox.as_ref())
                .map_err(|why| busy(format!("Hikari's tools channel didn't open: {why}")))?;
            if let Some(point_at) = &spec.channel_arguments {
                arguments = [point_at(&address), arguments].concat();
                environment.insert(MCP_TOKEN_VARIABLE.to_owned(), token.clone());
            }
            if let Some(make) = &spec.channel_guard {
                guard = Some(make(&address, &token));
            }
            channel = Some(server);
            pipe = opened;
        }

        let arguments = [spec.arguments, arguments].concat();
        let (input, receiver) = mpsc::channel();
        let agent = Arc::new(RunningAgent {
            id,
            name: name.to_owned(),
            guarded: guard.map(|guard| {
                Mutex::new(Guarded {
                    guard,
                    sidecar_line: Vec::new(),
                    agent_line: Vec::new(),
                })
            }),
            input: Mutex::new(Some(input)),
            channel: Mutex::new(channel),
            stage: Mutex::new(Stage::Starting),
            ending: Once::new(),
        });
        self.keep(Arc::clone(&agent))?;
        if let (Some(pipe), Some(server)) = (pipe, &*agent.channel.lock().expect("agent channel")) {
            server.listen_pipe(pipe, agent.admits());
        }
        Ok((
            agent,
            Launch {
                start: spec.start,
                process: ProcessStart {
                    program: spec.program,
                    arguments,
                    environment,
                    working_directory: spec.working_directory,
                },
                sandbox,
                before: spec.before,
                after: spec.after,
                input: receiver,
            },
        ))
    }

    fn sandbox_for(&self, name: &str, spec: &AgentSpec) -> Result<Option<Sandbox>, Refusal> {
        let Some(profile) = &spec.sandbox else {
            return if spec.confined {
                Err(busy(format!(
                    "{name} may only run in a sandbox and has no profile"
                )))
            } else {
                Ok(None)
            };
        };
        let launcher = self
            .launcher
            .as_ref()
            .ok_or_else(|| busy(format!("{name} needs a sandbox and this app has none")))?;
        let coverage = launcher.coverage(profile);
        if spec.confined && !coverage.complete() {
            return Err(busy(format!(
                "the sandbox can't apply here: {}",
                coverage.missing
            )));
        }
        if profile.low_rights_helper.is_some() && !coverage.missing.is_empty() {
            return Err(busy(format!(
                "the agent can't start at low rights: {}",
                coverage.missing
            )));
        }
        warn_incomplete(name, &coverage);
        Ok(Some(Sandbox {
            profile: profile.clone(),
            launcher: Arc::clone(launcher),
        }))
    }

    fn keep(&self, agent: Arc<RunningAgent>) -> Result<(), Refusal> {
        let mut table = self.table.lock().expect("agents");
        if table.closed {
            return Err(busy("agents aren't available"));
        }
        let full = table.agents.len() >= MAX_RUNNING_AGENTS;
        match table.agents.entry(agent.id) {
            Entry::Occupied(_) => Err(invalid("that process is already running")),
            Entry::Vacant(_) if full => Err(busy("too many agents are running")),
            Entry::Vacant(place) => {
                place.insert(agent);
                Ok(())
            }
        }
    }

    fn launch(self: &Arc<Self>, agent: &Arc<RunningAgent>, launch: Launch, answer: AgentAnswer) {
        let allowed = launch.before.as_ref().map_or(Ok(()), |before| before());
        let after = launch.after;
        let finish = |after: Option<AfterHook>| {
            if let Some(after) = after {
                after();
            }
        };
        let mut stage = agent.stage.lock().expect("agent stage");
        if matches!(*stage, Stage::Ended) {
            drop(stage);
            if allowed.is_ok() {
                finish(after);
            }
            let why = "stopped before it started".to_owned();
            return answer(Err((rpc::REQUEST_CANCELLED, why)));
        }
        if let Err(why) = allowed {
            drop(stage);
            self.end(agent, None);
            return answer(Err(invalid(why)));
        }
        let started = match (&launch.start, &launch.sandbox) {
            (Some(start), _) => match start() {
                Ok(started) => Ok(started),
                Err(why) => {
                    drop(stage);
                    finish(after);
                    self.end(agent, None);
                    return answer(Err(busy(why)));
                }
            },
            (None, Some(sandbox)) => sandbox.launcher.start(&sandbox.profile, &launch.process),
            (None, None) => start_unconfined(&launch.process),
        };
        let StartedProcess {
            handle,
            stdin,
            stdout,
            stderr,
        } = match started {
            Ok(started) => started,
            Err(e) => {
                drop(stage);
                eprintln!("warning: {} didn't start: {e}", agent.name);
                finish(after);
                answer(Ok(json!({})));
                return self.end(agent, Some(-1));
            }
        };
        *stage = Stage::Running {
            process: handle,
            after,
        };
        drop(stage);
        answer(Ok(json!({})));

        thread::spawn(move || feed(stdin, &launch.input));
        let (open, outputs) = mpsc::channel();
        self.read_from(agent, stdout, Stream::Stdout, open.clone());
        self.read_from(agent, stderr, Stream::Stderr, open);
        self.watch(agent, &outputs);
    }

    fn read_from(
        self: &Arc<Self>,
        agent: &Arc<RunningAgent>,
        mut from: Box<dyn Read + Send>,
        stream: Stream,
        open: Sender<()>,
    ) {
        let (shared, agent) = (Arc::clone(self), Arc::clone(agent));
        thread::spawn(move || {
            let mut buffer = vec![0; 64 << 10];
            loop {
                match from.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => shared.output(&agent, &buffer[..read], stream),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            drop(open);
        });
    }

    /// Waits for the process to end, then for the rest of what it printed.
    fn watch(&self, agent: &RunningAgent, outputs: &Receiver<()>) {
        let mut printing = true;
        loop {
            if printing {
                printing = outputs.recv_timeout(EXIT_CHECK) != Err(RecvTimeoutError::Disconnected);
            } else {
                thread::sleep(CLOSING_EXIT_CHECK);
            }
            let mut stage = agent.stage.lock().expect("agent stage");
            let Stage::Running { process, .. } = &mut *stage else {
                return;
            };
            let code = match process.wait_timeout(Duration::ZERO) {
                Ok(None) => continue,
                Ok(Some(code)) => code,
                Err(_) => -1,
            };
            if printing {
                process.kill_tree();
                drop(stage);
                let _ = outputs.recv_timeout(LEFT_OVER_OUTPUT_WAIT);
            } else {
                drop(stage);
            }
            return self.end(agent, Some(code));
        }
    }

    fn write(&self, agent: &RunningAgent, data: Vec<u8>) {
        match &agent.guarded {
            None => agent.send(data),
            Some(guarded) => self.pass(agent, agent.route(guarded, &data, Side::Sidecar)),
        }
    }

    fn output(&self, agent: &RunningAgent, data: &[u8], stream: Stream) {
        match (&agent.guarded, stream) {
            (Some(guarded), Stream::Stdout) => {
                self.pass(agent, agent.route(guarded, data, Side::Agent));
            }
            _ => self.tell_output(agent, data, stream),
        }
    }

    fn pass(&self, agent: &RunningAgent, routed: Option<Vec<u8>>) {
        match routed {
            Some(lines) => self.tell_output(agent, &lines, Stream::Stdout),
            None => self.end(agent, Some(-1)),
        }
    }

    fn tell_output(&self, agent: &RunningAgent, data: &[u8], stream: Stream) {
        if data.is_empty() || !self.table.lock().expect("agents").holds(agent) {
            return;
        }
        let stream = match stream {
            Stream::Stdout => "stdout",
            Stream::Stderr => "stderr",
        };
        self.tell(
            AGENT_OUTPUT,
            json!({ "process": agent.id, "stream": stream, "data": hikari_base64::encode(data) }),
        );
    }

    fn tell(&self, method: &str, params: Value) {
        let notify = self.notify.lock().expect("agent notify").clone();
        if let Some(notify) = notify {
            notify(method, params);
        }
    }

    /// Ends `agent` once, whoever asks first; the others wait until it has ended. Tells the sidecar
    /// when there is an exit code to report.
    fn end(&self, agent: &RunningAgent, code: Option<i32>) {
        agent.ending.call_once(|| {
            let stage =
                std::mem::replace(&mut *agent.stage.lock().expect("agent stage"), Stage::Ended);
            drop(agent.input.lock().expect("agent input").take());
            let after = match stage {
                Stage::Running { mut process, after } => {
                    process.kill_tree();
                    after
                }
                Stage::Starting | Stage::Ended => None,
            };
            drop(agent.channel.lock().expect("agent channel").take());
            if let Some(after) = after {
                after();
            }
            self.table.lock().expect("agents").agents.remove(&agent.id);
            if let Some(code) = code {
                self.tell(AGENT_EXIT, json!({ "process": agent.id, "code": code }));
            }
        });
    }

    fn kill_all(&self) {
        for agent in self.agents(|_| true) {
            self.end(&agent, None);
        }
    }
}

impl Table {
    fn holds(&self, agent: &RunningAgent) -> bool {
        self.agents
            .get(&agent.id)
            .is_some_and(|held| std::ptr::eq(Arc::as_ptr(held), agent))
    }
}

fn sidecar_arguments(arguments: &Value) -> Result<Vec<String>, Refusal> {
    if arguments.is_null() {
        return Ok(Vec::new());
    }
    arguments
        .as_array()
        .and_then(|list| list.iter().map(|a| a.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| invalid("args must be strings"))
}

fn feed(mut stdin: Box<dyn Write + Send>, input: &Receiver<Vec<u8>>) {
    for data in input {
        if stdin.write_all(&data).and_then(|()| stdin.flush()).is_err() {
            break;
        }
    }
}
