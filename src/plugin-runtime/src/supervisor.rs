use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockWriteGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use hikari_helper_framing::{Decoder, Header, encode, kind};
use hikari_minisign::parse_public_key;
use hikari_plugin_protocol::grants::{GrantScope, GrantSet, path_inside};
use hikari_plugin_protocol::manifest::{Manifest, NodeContribution, NodePort};
use hikari_plugin_protocol::rpc::{
    PluginApiBridge, PluginLifecycleEvent, PluginRpcError, check_rpc_grant,
};
use hikari_plugin_protocol::wire::{
    HostReply, HostRequest, ServiceCall, ServiceReply, encode_cancel_frame, encode_request_frame,
};
use hikari_seams::{
    BlockedNodePlugin, CompletionItem, EditorCompletionProvider, EditorField, HoverInfo,
    NodePluginBlock, NodePluginDescriptor, NodePluginListing, NodePluginPort, NodePluginProvider,
    ProcessHandle, ProcessStart, SandboxLauncher, StartedProcess,
};
use serde_json::{Value, json};

use crate::confinement::{StartRefusal, base_environment, host_profile, start_host};
use crate::protocol_public_key;

const MAX_NODE_CODE_BYTES: u64 = 1 << 20;
pub const DEFAULT_CANCEL_GRACE_MS: u64 = 500;
pub const MAX_RESTART_COUNT: u32 = 3;
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
const PLUGIN_MEMORY_CAP_BYTES: usize = 64 * 1024 * 1024;

/// Answers the host's service calls (API, notices, settings, panels) for the plugin named first.
pub type ServiceFn<'a> = dyn FnMut(&str, ServiceCall) -> ServiceReply + 'a;

/// Refuses every host service call with `unknown_operation("host services")`.
pub fn refuse_services(_: &str, _: ServiceCall) -> ServiceReply {
    ServiceReply {
        ok: false,
        payload_json: None,
        error: Some(PluginRpcError::unknown_operation("host services")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostLaunchConfig {
    pub host_binary: PathBuf,
    pub plugin_id: String,
    pub plugin_root: PathBuf,
    pub wasm_path: PathBuf,
    /// Where the host keeps the plugin's compiled code; only HikariSub and this host may write there.
    pub compiled_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cancel_grace: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    NotStarted,
    /// This machine can't enforce the host's sandbox, so it wasn't started.
    SandboxUnavailable(String),
    SpawnFailed(String),
    Io(String),
    Protocol(String),
    TimedOut,
    Crashed(String),
    Busy,
}

/// Abstract host process seam so `PluginSupervisor` can swap onto `hikari-helper-host` cleanly.
pub trait HostProcess: Send {
    fn send_request(&mut self, request_id: u64, req: &HostRequest) -> Result<(), HostError>;
    fn send_cancel(&mut self, request_id: u64) -> Result<(), HostError>;
    fn recv_reply(
        &mut self,
        timeout: Duration,
        services: &mut ServiceFn<'_>,
    ) -> Result<HostReply, HostError>;
    /// Instantiates the plugin's component; hosts that need no load step accept it as done.
    fn load(
        &mut self,
        _request_id: u64,
        _req: &HostRequest,
        _services: &mut ServiceFn<'_>,
    ) -> Result<(), HostError> {
        Ok(())
    }
    fn kill(&mut self);
    fn is_alive(&mut self) -> bool;
}

pub trait HostProcessFactory: Send + Sync {
    fn spawn(&self, config: &HostLaunchConfig) -> Result<Box<dyn HostProcess>, HostError>;
}

/// A confined plugin host speaking `hikari-helper-framing` over stdin/stdout.
pub struct ChildHostProcess {
    child: Box<dyn ProcessHandle>,
    stdin: Box<dyn Write + Send>,
    stdout: Box<dyn Read + Send>,
    decoder: Decoder,
    session_id: u64,
    plugin_id: String,
}

impl ChildHostProcess {
    fn spawn(launcher: &dyn SandboxLauncher, config: &HostLaunchConfig) -> Result<Self, HostError> {
        let temp = config.compiled_dir.join("tmp");
        fs::create_dir_all(&temp).map_err(|e| HostError::SpawnFailed(e.to_string()))?;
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
        let StartedProcess {
            handle,
            stdin,
            stdout,
            mut stderr,
        } = start_host(launcher, &profile, &start).map_err(|refusal| match refusal {
            StartRefusal::Sandbox(why) => HostError::SandboxUnavailable(why),
            StartRefusal::Spawn(e) => HostError::SpawnFailed(e.to_string()),
        })?;
        thread::spawn(move || io::copy(&mut stderr, &mut io::stderr()));
        Ok(Self {
            child: handle,
            stdin,
            stdout,
            decoder: Decoder::new(),
            session_id: 1,
            plugin_id: config.plugin_id.clone(),
        })
    }

    fn answer_service(
        &mut self,
        header: Header,
        payload: &[u8],
        services: &mut ServiceFn<'_>,
    ) -> Result<(), HostError> {
        let reply = match serde_json::from_slice::<ServiceCall>(payload) {
            Ok(call) => services(&self.plugin_id, call),
            Err(err) => ServiceReply {
                ok: false,
                payload_json: None,
                error: Some(PluginRpcError::invalid_params(err.to_string())),
            },
        };
        let body = serde_json::to_vec(&reply).map_err(|e| HostError::Protocol(e.to_string()))?;
        let frame = encode(
            &Header {
                kind: kind::TERMINAL,
                code: 0,
                ..header
            },
            &body,
        )
        .ok_or_else(|| HostError::Protocol("service reply exceeds frame size".to_owned()))?;
        self.stdin
            .write_all(&frame)
            .map_err(|e| HostError::Io(e.to_string()))?;
        self.stdin.flush().map_err(|e| HostError::Io(e.to_string()))
    }
}

impl HostProcess for ChildHostProcess {
    fn send_request(&mut self, request_id: u64, req: &HostRequest) -> Result<(), HostError> {
        let frame = encode_request_frame(self.session_id, 1, request_id, req)
            .ok_or_else(|| HostError::Protocol("request exceeds frame size".to_owned()))?;
        self.stdin
            .write_all(&frame)
            .map_err(|e| HostError::Io(e.to_string()))?;
        self.stdin.flush().map_err(|e| HostError::Io(e.to_string()))
    }

    fn send_cancel(&mut self, request_id: u64) -> Result<(), HostError> {
        let frame = encode_cancel_frame(self.session_id, 1, request_id);
        self.stdin
            .write_all(&frame)
            .map_err(|e| HostError::Io(e.to_string()))?;
        self.stdin.flush().map_err(|e| HostError::Io(e.to_string()))
    }

    fn recv_reply(
        &mut self,
        timeout: Duration,
        services: &mut ServiceFn<'_>,
    ) -> Result<HostReply, HostError> {
        let deadline = Instant::now() + timeout;
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(frame) = self.decoder.take_frame() {
                let payload = self.decoder.payload(&frame).to_vec();
                if frame.header.kind == kind::REQUEST {
                    self.answer_service(frame.header, &payload, services)?;
                    continue;
                }
                return serde_json::from_slice(&payload)
                    .map_err(|e| HostError::Protocol(e.to_string()));
            }
            if self.decoder.failed() {
                return Err(HostError::Protocol("framing decoder error".to_owned()));
            }
            if Instant::now() >= deadline {
                return Err(HostError::TimedOut);
            }
            let n = self
                .stdout
                .read(&mut chunk)
                .map_err(|e| HostError::Io(e.to_string()))?;
            if n == 0 {
                return Err(HostError::Crashed("plugin host closed stdout".to_owned()));
            }
            self.decoder.feed(&chunk[..n]);
        }
    }

    fn load(
        &mut self,
        request_id: u64,
        req: &HostRequest,
        services: &mut ServiceFn<'_>,
    ) -> Result<(), HostError> {
        self.send_request(request_id, req)?;
        let reply = self.recv_reply(LOAD_TIMEOUT, services)?;
        if reply.ok {
            Ok(())
        } else {
            Err(HostError::Protocol(
                reply
                    .error
                    .unwrap_or_else(|| "plugin did not load".to_owned()),
            ))
        }
    }

    fn kill(&mut self) {
        self.child.kill_tree();
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.wait_timeout(Duration::ZERO), Ok(None))
    }
}

impl Drop for ChildHostProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Starts plugin hosts in the sandbox; they may call back into host services while a request is in flight.
pub struct ConfinedHostProcessFactory(pub Arc<dyn SandboxLauncher>);

impl HostProcessFactory for ConfinedHostProcessFactory {
    fn spawn(&self, config: &HostLaunchConfig) -> Result<Box<dyn HostProcess>, HostError> {
        Ok(Box::new(ChildHostProcess::spawn(self.0.as_ref(), config)?))
    }
}

/// Starts nothing, for a runtime that no sandbox was given.
pub struct NoHostProcessFactory;

impl HostProcessFactory for NoHostProcessFactory {
    fn spawn(&self, _config: &HostLaunchConfig) -> Result<Box<dyn HostProcess>, HostError> {
        Err(HostError::NotStarted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginRunState {
    LazyPending,
    Running,
    Stopped,
    Crashed,
}

struct ManagedPlugin {
    manifest: Manifest,
    config: HostLaunchConfig,
    state: PluginRunState,
    restarts: u32,
    process: Option<Box<dyn HostProcess>>,
}

/// Lazy post-first-frame per-plugin OS process supervisor with crash isolation and epoch cancel → kill escalation.
pub struct PluginSupervisor {
    factory: Arc<dyn HostProcessFactory>,
    first_frame_ready: bool,
    next_request_id: u64,
    plugins: BTreeMap<String, ManagedPlugin>,
    lifecycle_events: Vec<(String, PluginLifecycleEvent)>,
}

impl PluginSupervisor {
    pub fn new(factory: Arc<dyn HostProcessFactory>) -> Self {
        Self {
            factory,
            first_frame_ready: false,
            next_request_id: 1,
            plugins: BTreeMap::new(),
            lifecycle_events: Vec::new(),
        }
    }

    pub fn set_factory(&mut self, factory: Arc<dyn HostProcessFactory>) {
        self.factory = factory;
    }

    pub fn register(&mut self, manifest: Manifest, config: HostLaunchConfig) {
        let id = manifest.id.clone();
        self.plugins.insert(
            id,
            ManagedPlugin {
                manifest,
                config,
                state: PluginRunState::LazyPending,
                restarts: 0,
                process: None,
            },
        );
    }

    pub fn unregister(&mut self, plugin_id: &str) {
        if let Some(mut managed) = self.plugins.remove(plugin_id) {
            if let Some(mut proc) = managed.process.take() {
                proc.kill();
            }
            self.lifecycle_events
                .push((plugin_id.to_owned(), PluginLifecycleEvent::Stopped));
        }
    }

    /// Marks the GPUI first frame as rendered, enabling lazy plugin host spawns (Q1151).
    pub fn mark_first_frame_rendered(&mut self) {
        self.first_frame_ready = true;
    }

    pub fn is_first_frame_ready(&self) -> bool {
        self.first_frame_ready
    }

    pub fn state(&self, plugin_id: &str) -> Option<PluginRunState> {
        self.plugins.get(plugin_id).map(|p| p.state)
    }

    pub fn manifest(&self, plugin_id: &str) -> Option<&Manifest> {
        self.plugins.get(plugin_id).map(|p| &p.manifest)
    }

    pub fn take_lifecycle_events(&mut self) -> Vec<(String, PluginLifecycleEvent)> {
        std::mem::take(&mut self.lifecycle_events)
    }

    pub fn ensure_started(
        &mut self,
        plugin_id: &str,
        services: &mut ServiceFn<'_>,
    ) -> Result<(), HostError> {
        if !self.first_frame_ready {
            return Err(HostError::NotStarted);
        }
        let managed = self
            .plugins
            .get_mut(plugin_id)
            .ok_or(HostError::NotStarted)?;
        if let Some(proc) = managed.process.as_mut()
            && proc.is_alive()
        {
            return Ok(());
        }
        let mut proc = self.factory.spawn(&managed.config)?;
        let load = HostRequest::Load {
            plugin_id: plugin_id.to_owned(),
            version: managed.manifest.version.clone(),
            wasm_path: managed.config.wasm_path.clone(),
            cwasm_path: Some(managed.config.compiled_dir.join("plugin.cwasm")),
            plugin_dir: Some(managed.config.plugin_root.clone()),
            locale: String::new(),
            tier: managed.manifest.tier,
            settings_json: "{}".to_owned(),
            memory_cap_bytes: PLUGIN_MEMORY_CAP_BYTES,
        };
        let load_id = self.next_request_id;
        self.next_request_id += 1;
        if let Err(err) = proc.load(load_id, &load, services) {
            proc.kill();
            managed.state = PluginRunState::Crashed;
            return Err(err);
        }
        managed.process = Some(proc);
        managed.state = PluginRunState::Running;
        self.lifecycle_events
            .push((plugin_id.to_owned(), PluginLifecycleEvent::Ready));
        Ok(())
    }

    /// Invokes a command on a single plugin; crashes stay isolated to that plugin alone.
    pub fn invoke_command(
        &mut self,
        plugin_id: &str,
        command: &str,
        params: Value,
        timeout: Duration,
        services: &mut ServiceFn<'_>,
    ) -> Result<Value, HostError> {
        self.ensure_started(plugin_id, services)?;
        let req = HostRequest::RunCommand {
            plugin_id: plugin_id.to_owned(),
            id: command.to_owned(),
            args_json: params.to_string(),
            context_json: String::new(),
        };
        self.request(plugin_id, &req, timeout, services)
    }

    pub fn is_running(&self, plugin_id: &str) -> bool {
        self.plugins
            .get(plugin_id)
            .is_some_and(|p| p.state == PluginRunState::Running && p.process.is_some())
    }

    /// Hands an event to a plugin that is already running.
    pub fn send_event(
        &mut self,
        plugin_id: &str,
        name: &str,
        data: &Value,
        timeout: Duration,
        services: &mut ServiceFn<'_>,
    ) -> Result<(), HostError> {
        if !self.is_running(plugin_id) {
            return Err(HostError::NotStarted);
        }
        let req = HostRequest::OnEvent {
            plugin_id: plugin_id.to_owned(),
            name: name.to_owned(),
            data_json: data.to_string(),
        };
        self.request(plugin_id, &req, timeout, services).map(|_| ())
    }

    /// Calls a running plugin back for a timer it set.
    pub fn fire_timer(
        &mut self,
        plugin_id: &str,
        id: u64,
        last: bool,
        timeout: Duration,
        services: &mut ServiceFn<'_>,
    ) -> Result<(), HostError> {
        if !self.is_running(plugin_id) {
            return Err(HostError::NotStarted);
        }
        let req = HostRequest::OnTimer {
            plugin_id: plugin_id.to_owned(),
            id,
            last,
        };
        self.request(plugin_id, &req, timeout, services).map(|_| ())
    }

    fn request(
        &mut self,
        plugin_id: &str,
        req: &HostRequest,
        timeout: Duration,
        services: &mut ServiceFn<'_>,
    ) -> Result<Value, HostError> {
        let req_id = self.next_request_id;
        self.next_request_id += 1;
        let managed = self
            .plugins
            .get_mut(plugin_id)
            .ok_or(HostError::NotStarted)?;
        let proc = managed.process.as_mut().ok_or(HostError::NotStarted)?;
        if let Err(err) = proc.send_request(req_id, req) {
            return Err(self.handle_crash(plugin_id, err));
        }
        match proc.recv_reply(timeout, services) {
            Ok(reply) if reply.ok => Ok(reply.result.unwrap_or(Value::Null)),
            Ok(reply) => Err(HostError::Protocol(
                reply.error.unwrap_or_else(|| "command failed".to_owned()),
            )),
            Err(HostError::TimedOut) => {
                self.cancel_or_kill(plugin_id, req_id);
                Err(HostError::TimedOut)
            }
            Err(err) => Err(self.handle_crash(plugin_id, err)),
        }
    }

    /// Sends an epoch cancel frame first, then escalates to OS kill if the host does not respond.
    pub fn cancel_or_kill(&mut self, plugin_id: &str, req_id: u64) {
        let Some(managed) = self.plugins.get_mut(plugin_id) else {
            return;
        };
        let grace = managed.config.cancel_grace;
        let mut kill_needed = true;
        if let Some(proc) = managed.process.as_mut()
            && proc.send_cancel(req_id).is_ok()
            && proc.recv_reply(grace, &mut refuse_services).is_ok()
        {
            kill_needed = false;
        }
        if kill_needed {
            if let Some(mut proc) = managed.process.take() {
                proc.kill();
            }
            managed.state = PluginRunState::Stopped;
            self.lifecycle_events
                .push((plugin_id.to_owned(), PluginLifecycleEvent::Stopped));
        }
    }

    fn handle_crash(&mut self, plugin_id: &str, err: HostError) -> HostError {
        if let Some(managed) = self.plugins.get_mut(plugin_id) {
            if let Some(mut proc) = managed.process.take() {
                proc.kill();
            }
            managed.restarts = managed.restarts.saturating_add(1);
            managed.state = if managed.restarts >= MAX_RESTART_COUNT {
                PluginRunState::Crashed
            } else {
                PluginRunState::Stopped
            };
            self.lifecycle_events
                .push((plugin_id.to_owned(), PluginLifecycleEvent::Stopped));
        }
        err
    }

    pub fn stop(&mut self, plugin_id: &str) {
        if let Some(managed) = self.plugins.get_mut(plugin_id) {
            if let Some(mut proc) = managed.process.take() {
                proc.kill();
            }
            managed.state = PluginRunState::Stopped;
            self.lifecycle_events
                .push((plugin_id.to_owned(), PluginLifecycleEvent::Stopped));
        }
    }
}

/// Shared handle to a [`PluginSupervisor`] with its own lock so requests release runtime state.
#[derive(Clone)]
pub struct SupervisorHandle(Arc<Mutex<PluginSupervisor>>);

impl SupervisorHandle {
    pub fn new(supervisor: PluginSupervisor) -> Self {
        Self(Arc::new(Mutex::new(supervisor)))
    }

    pub fn lock(&self) -> MutexGuard<'_, PluginSupervisor> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` with the supervisor if idle, or returns [`HostError::Busy`] when already in use.
    pub fn try_with<R>(
        &self,
        f: impl FnOnce(&mut PluginSupervisor) -> Result<R, HostError>,
    ) -> Result<R, HostError> {
        let mut guard = match self.0.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(err)) => err.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(HostError::Busy),
        };
        f(&mut guard)
    }
}

fn grants_for_manifest(manifest: &Manifest) -> GrantSet {
    let mut grants = GrantSet::default();
    grants.allow(GrantScope::ApiRead);
    grants.allow(GrantScope::ApiWrite);
    if manifest.permissions.all_documents.is_some() {
        grants.allow(GrantScope::AllDocuments);
    }
    if manifest.permissions.vcs_read.is_some() {
        grants.allow(GrantScope::VcsRead);
    }
    if manifest.permissions.background.is_some() {
        grants.allow(GrantScope::Background);
    }
    if manifest.permissions.programs.is_some() {
        grants.allow(GrantScope::Programs);
    }
    if manifest.permissions.presence.is_some() {
        grants.allow(GrantScope::Presence);
    }
    if !manifest.permissions.network_hosts.is_empty() {
        grants.allow(GrantScope::Network);
    }
    if !manifest.permissions.files.is_empty() {
        grants.allow(GrantScope::Files);
    }
    grants
}

type RpcHandler = Arc<dyn Fn(&str, &str, Value) -> Result<Value, PluginRpcError> + Send + Sync>;

/// L0 bridge tying enabled plugin manifests to `hikari_seams::{NodePluginProvider, EditorCompletionProvider}` and `PluginApiBridge`.
pub struct PluginRegistryBridge {
    manifests: RwLock<BTreeMap<String, (Manifest, PathBuf)>>,
    nodes_off: RwLock<BTreeMap<String, String>>,
    generation: AtomicU64,
    rpc_handler: RwLock<Option<RpcHandler>>,
    panel_events: Mutex<Vec<(String, String, &'static str)>>,
    trigger_chars: Vec<char>,
}

impl Default for PluginRegistryBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginRegistryBridge {
    pub fn new() -> Self {
        Self {
            manifests: RwLock::new(BTreeMap::new()),
            nodes_off: RwLock::new(BTreeMap::new()),
            generation: AtomicU64::new(1),
            rpc_handler: RwLock::new(None),
            panel_events: Mutex::new(Vec::new()),
            trigger_chars: vec!['\\', '{'],
        }
    }

    pub fn set_rpc_handler(&self, handler: RpcHandler) {
        let mut guard = self.rpc_handler.write().unwrap_or_else(|e| e.into_inner());
        *guard = Some(handler);
    }

    pub fn upsert_manifest(&self, manifest: Manifest, root: PathBuf) {
        self.nodes_off().remove(&manifest.id);
        let mut guard = self.manifests.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(manifest.id.clone(), (manifest, root));
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn remove_manifest(&self, plugin_id: &str) {
        let mut guard = self.manifests.write().unwrap_or_else(|e| e.into_inner());
        let nodes_were_off = self.nodes_off().remove(plugin_id).is_some();
        if guard.remove(plugin_id).is_some() || nodes_were_off {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Lists an installed plugin's nodes as not running, until its manifest is set again or removed.
    pub fn turn_nodes_off(&self, manifest: &Manifest) {
        if !manifest.nodes.is_empty() {
            self.nodes_off()
                .insert(manifest.id.clone(), manifest.name.clone());
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn nodes_off(&self) -> RwLockWriteGuard<'_, BTreeMap<String, String>> {
        self.nodes_off.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn take_panel_events(&self) -> Vec<(String, String, &'static str)> {
        let mut guard = self.panel_events.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }
}

/// Whether the nodes of an installed plugin run. Its tier doesn't matter, because their Lua runs
/// in the sandbox either way.
pub fn plugin_nodes_run(
    manifest: &Manifest,
    enabled: bool,
    revoked: bool,
    installed_key: Option<&str>,
) -> bool {
    let signed_as_installed = installed_key
        .and_then(parse_public_key)
        .is_none_or(|key| manifest.public_key.as_ref().map(protocol_public_key) == Some(key));
    enabled && !revoked && signed_as_installed
}

fn node_descriptors(
    manifest: &Manifest,
    root: &Path,
) -> Result<Vec<NodePluginDescriptor>, NodePluginBlock> {
    let ports = |ports: &[NodePort]| {
        ports
            .iter()
            .map(|port| NodePluginPort {
                name: port.name.clone(),
                port_type: port.port_type.clone(),
                fallback_json: (!port.fallback.is_null()).then(|| port.fallback.to_string()),
            })
            .collect()
    };
    manifest
        .nodes
        .iter()
        .map(|node| {
            Ok(NodePluginDescriptor {
                plugin: manifest.id.clone(),
                plugin_name: manifest.name.clone(),
                node: node.id.clone(),
                title: node.title.clone(),
                summary: node.summary.clone(),
                inputs: ports(&node.inputs),
                outputs: ports(&node.outputs),
                lua_source: read_node_code(root, node)?,
            })
        })
        .collect()
}

fn read_node_code(root: &Path, node: &NodeContribution) -> Result<String, NodePluginBlock> {
    let unreadable = || NodePluginBlock::Unreadable {
        node: node.id.clone(),
        file: node.file.clone(),
    };
    let path = path_inside(root, &node.file).map_err(|_| unreadable())?;
    let mut code = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_NODE_CODE_BYTES + 1).read_to_end(&mut code))
        .map_err(|_| unreadable())?;
    if code.len() as u64 > MAX_NODE_CODE_BYTES {
        return Err(NodePluginBlock::TooLarge {
            node: node.id.clone(),
            file: node.file.clone(),
        });
    }
    Ok(String::from_utf8_lossy(&code).into_owned())
}

impl NodePluginProvider for PluginRegistryBridge {
    fn list_nodes(&self) -> NodePluginListing {
        let manifests = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        let off = self.nodes_off().clone();
        let mut listing = NodePluginListing::default();
        for (manifest, root) in manifests.values() {
            if off.contains_key(&manifest.id) {
                continue;
            }
            match node_descriptors(manifest, root) {
                Ok(nodes) => listing.nodes.extend(nodes),
                Err(block) => listing.blocked.push(BlockedNodePlugin {
                    plugin: manifest.id.clone(),
                    plugin_name: manifest.name.clone(),
                    block,
                }),
            }
        }
        listing.blocked.extend(
            off.into_iter()
                .map(|(plugin, plugin_name)| BlockedNodePlugin {
                    plugin,
                    plugin_name,
                    block: NodePluginBlock::Off,
                }),
        );
        listing
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}

impl EditorCompletionProvider for PluginRegistryBridge {
    fn trigger_chars(&self, _field: EditorField) -> &[char] {
        &self.trigger_chars
    }

    fn completions(
        &self,
        _field: EditorField,
        text: &str,
        caret_utf8: usize,
        _trigger: Option<char>,
    ) -> Vec<CompletionItem> {
        let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        let prefix_slice = &text[..caret_utf8.min(text.len())];
        let mut items = Vec::new();
        for (manifest, _) in guard.values() {
            for snippet in &manifest.snippets {
                if !snippet.prefix.is_empty() && prefix_slice.ends_with(&snippet.prefix) {
                    let start = prefix_slice.len() - snippet.prefix.len();
                    items.push(CompletionItem {
                        label: snippet.title.clone(),
                        insert_text: snippet.insert.clone(),
                        detail: (!snippet.description.is_empty())
                            .then(|| snippet.description.clone()),
                        replace_range: start..prefix_slice.len(),
                    });
                }
            }
        }
        items
    }

    fn has_hover(&self, _field: EditorField) -> bool {
        let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        guard.values().any(|(m, _)| m.hover.is_some())
    }

    fn hover(&self, _field: EditorField, _text: &str, _offset_utf8: usize) -> Option<HoverInfo> {
        None
    }
}

impl PluginApiBridge for PluginRegistryBridge {
    fn dispatch_rpc(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, PluginRpcError> {
        let grants = {
            let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
            let Some((manifest, _)) = guard.get(plugin_id) else {
                return Err(PluginRpcError::unknown_operation(method));
            };
            grants_for_manifest(manifest)
        };
        check_rpc_grant(&grants, method, &params)?;
        let handler = self
            .rpc_handler
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match handler {
            Some(f) => f(plugin_id, method, params),
            None => Ok(json!({ "ok": true })),
        }
    }

    fn notify_panel_ready(&self, plugin_id: &str, panel_id: &str) {
        let mut guard = self.panel_events.lock().unwrap_or_else(|e| e.into_inner());
        guard.push((plugin_id.to_owned(), panel_id.to_owned(), "ready"));
    }

    fn notify_panel_closed(&self, plugin_id: &str, panel_id: &str) {
        let mut guard = self.panel_events.lock().unwrap_or_else(|e| e.into_inner());
        guard.push((plugin_id.to_owned(), panel_id.to_owned(), "closed"));
    }
}
