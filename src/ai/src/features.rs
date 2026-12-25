use crate::broker::{
    ANTIGRAVITY_SECRET, AgentBroker, AgentSpec, AntigravitySignIn, TokenFileLease,
};
use crate::cli::{
    AgentCatalog, AgentCli, AgentInstall, AgentUpdateOutcome, UPDATE_TIMEOUT_MS,
    canonical_agent_path, start_agent_update,
};
use crate::command_line::{joined_command, split_command};
use crate::http_relay::{HttpRelay, with_registry_targets, with_search_targets};
use crate::mcp_clients::{
    McpClients, McpSecrets, McpServerEntry, McpServerStatus, McpTransport, PluginStartFn,
    mcp_secret_entry, new_mcp_server_id,
};
use crate::mcp_server::{
    McpEndpoint, McpServer, new_mcp_token, read_mcp_endpoint, write_mcp_endpoint,
};
use crate::plugin_tools::PluginTools;
use crate::providers::{
    Config, ConfigStore, KeyError, KeyStore, Providers, SearchKeys, search_service_from_id,
};
use crate::requests::{AiRequests, ProjectKeys};
use crate::sandbox::{SandboxCoverage, SandboxLauncher};
use crate::sidecar_host::{AiSidecarHost, WeakSidecarHost};
use crate::signin::AiSignIn;
use crate::updater::{AiSidecarUpdater, SidecarDownloadError, SidecarInstall, SidecarRollback};
use hikari_settings::{
    Defaults, SettingValue, SettingsStorage, convert, find_setting, ids as setting_ids,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime};

pub const OPENCODE_AGENT_ID: &str = "opencode";
pub const ANTIGRAVITY_AGENT_ID: &str = "antigravity";

/// Non-blocking observer invoked after [`AiSettingsStore::set`] or [`AiSettingsStore::reset`].
///
/// Runs while the caller holds mutable access to [`AiSettingsStore`], so implementations must not
/// re-enter the store or block on external locks.
pub type SettingWriteHook = Arc<dyn Fn(&'static str, Option<SettingValue>) + Send + Sync>;

/// `Send`-safe settings store wrapping any [`SettingsStorage`] with schema defaults.
pub struct AiSettingsStore {
    storage: Box<dyn SettingsStorage + Send>,
    defaults: Defaults,
    on_write: Option<SettingWriteHook>,
}

impl AiSettingsStore {
    pub fn new(storage: impl SettingsStorage + Send + 'static) -> Self {
        Self {
            storage: Box::new(storage),
            defaults: Defaults::default(),
            on_write: None,
        }
    }

    pub fn set_write_hook(&mut self, hook: Option<SettingWriteHook>) {
        self.on_write = hook;
    }

    /// Mirrors an external settings change without firing the outbound write hook.
    /// Returns `true` when the stored value changed.
    pub fn apply_external(&mut self, id: &str, value: Option<SettingValue>) -> bool {
        let Some(def) = find_setting(id) else {
            return false;
        };
        let next = value.map(|v| convert(&v, def.setting_type));
        if self.storage.read(def) == next {
            return false;
        }
        match next {
            Some(v) => self.storage.write(def, v),
            None => self.storage.remove(def),
        }
        true
    }

    pub fn value(&self, id: &str) -> SettingValue {
        let Some(def) = find_setting(id) else {
            return SettingValue::Text(String::new());
        };
        self.storage
            .read(def)
            .unwrap_or_else(|| self.defaults.value(def))
    }

    pub fn boolean(&self, id: &str) -> bool {
        matches!(self.value(id), SettingValue::Bool(true))
    }

    pub fn text(&self, id: &str) -> String {
        match self.value(id) {
            SettingValue::Text(s) => s,
            _ => String::new(),
        }
    }

    pub fn list(&self, id: &str) -> Vec<String> {
        match self.value(id) {
            SettingValue::List(v) => v,
            _ => Vec::new(),
        }
    }

    pub fn is_set(&self, id: &str) -> bool {
        find_setting(id).is_some_and(|def| self.storage.read(def).is_some())
    }

    pub fn set(&mut self, id: &str, value: impl Into<SettingValue>) -> Result<(), &'static str> {
        let def = find_setting(id).ok_or("unknown setting")?;
        let typed = convert(&value.into(), def.setting_type);
        self.storage.write(def, typed.clone());
        if let Some(hook) = &self.on_write {
            hook(def.id, Some(typed));
        }
        Ok(())
    }

    pub fn reset(&mut self, id: &str) {
        if let Some(def) = find_setting(id) {
            self.storage.remove(def);
            if let Some(hook) = &self.on_write {
                hook(def.id, None);
            }
        }
    }
}

/// Object-safe wrapper around [`KeyStore`] for concrete orchestration types.
pub struct DynKeyStore(pub Box<dyn KeyStore + Send>);

impl KeyStore for DynKeyStore {
    fn read(&mut self, provider_id: &str) -> Result<String, KeyError> {
        self.0.read(provider_id)
    }

    fn write(&mut self, provider_id: &str, secret: &str) -> Result<(), KeyError> {
        self.0.write(provider_id, secret)
    }

    fn remove(&mut self, provider_id: &str) -> Result<(), KeyError> {
        self.0.remove(provider_id)
    }
}

/// Object-safe wrapper around [`ConfigStore`] for concrete orchestration types.
pub struct DynConfigStore(pub Box<dyn ConfigStore + Send>);

impl ConfigStore for DynConfigStore {
    fn load(&self) -> Config {
        self.0.load()
    }

    fn save(&mut self, config: &Config) -> bool {
        self.0.save(config)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcpAgent {
    pub id: String,
    pub name: String,
    pub command: String,
    pub arguments: String,
    pub program: String,
}

#[derive(Debug, Clone)]
pub struct AiTiming {
    pub check_ms: u64,
    pub idle_ms: u64,
    pub poll_ms: u64,
    pub crash_window_ms: u64,
}

impl Default for AiTiming {
    fn default() -> Self {
        Self {
            check_ms: 60 * 60 * 1000,
            idle_ms: 2 * 60 * 1000,
            poll_ms: 5 * 1000,
            crash_window_ms: 10 * 60 * 1000,
        }
    }
}

pub type KeyStoreFactory = Arc<dyn Fn() -> Box<dyn KeyStore + Send> + Send + Sync>;
pub type ConfigStoreFactory = Arc<dyn Fn() -> Box<dyn ConfigStore + Send> + Send + Sync>;
/// Makes the host of an installed sidecar; `None` when its files can't run.
pub type SidecarHostFactory = Arc<dyn Fn(&SidecarInstall) -> Option<AiSidecarHost> + Send + Sync>;
pub type SidecarUpdaterFactory = Arc<dyn Fn() -> AiSidecarUpdater + Send + Sync>;
pub type AgentsBinder = Arc<dyn Fn(&AgentBroker, &Arc<Mutex<DynKeyStore>>) + Send + Sync>;
pub type AcpCliFinder = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;
pub type AcpSpecBuilder = Arc<
    dyn Fn(&AcpAgent, Option<Arc<TokenFileLease<DynKeyStore>>>) -> Option<AgentSpec> + Send + Sync,
>;
pub type SignInFactory =
    Arc<dyn Fn(Arc<Mutex<DynKeyStore>>) -> AiSignIn<DynKeyStore> + Send + Sync>;
pub type AgentOnPathFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;
pub type FindAgentFn = Arc<dyn Fn(&str) -> (Option<AgentCli>, String) + Send + Sync>;
pub type AgentInstallFn = Arc<dyn Fn(&AgentCli) -> AgentInstall + Send + Sync>;
pub type AgentLatestFn = Arc<dyn Fn(&AgentInstall) -> Option<String> + Send + Sync>;
pub type AgentUpdateFn =
    Arc<dyn Fn(&AgentInstall, &Path, &str) -> (AgentUpdateOutcome, String, String) + Send + Sync>;
pub type SandboxCoverageFn = Arc<dyn Fn() -> Vec<String> + Send + Sync>;
pub type ToolsChannelCheckFn = Arc<dyn Fn() -> String + Send + Sync>;
pub type ProjectRootsFn = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

const JOB_NONE: u8 = 0;
const JOB_CHECK: u8 = 1;
const JOB_UPDATE: u8 = 2;
const JOB_DESCRIBE: u8 = 3;
const JOB_INSTALL: u8 = 4;

/// Kind of background AI sidecar operation currently running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentJob {
    Check,
    Update,
    Describe,
    Install,
}

impl ComponentJob {
    const fn to_u8(self) -> u8 {
        match self {
            Self::Check => JOB_CHECK,
            Self::Update => JOB_UPDATE,
            Self::Describe => JOB_DESCRIBE,
            Self::Install => JOB_INSTALL,
        }
    }

    const fn from_u8(value: u8) -> Option<Self> {
        match value {
            JOB_CHECK => Some(Self::Check),
            JOB_UPDATE => Some(Self::Update),
            JOB_DESCRIBE => Some(Self::Describe),
            JOB_INSTALL => Some(Self::Install),
            _ => None,
        }
    }
}

/// Non-blocking progress and recent outcome of background sidecar checks, updates, and installs.
#[derive(Debug, Default)]
pub struct ComponentActivity {
    received: AtomicU64,
    total: AtomicU64,
    busy: AtomicBool,
    job: AtomicU8,
    cancel: AtomicBool,
    install_size: AtomicU64,
    last_error: Mutex<Option<SidecarDownloadError>>,
    install_error: Mutex<Option<SidecarDownloadError>>,
}

impl ComponentActivity {
    /// Returns `(received, total)` download byte counts for the active job.
    pub fn progress(&self) -> (u64, u64) {
        (
            self.received.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

    /// Returns whether a background sidecar job is currently running.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Returns the active background job kind, or `None` when idle.
    pub fn job(&self) -> Option<ComponentJob> {
        if !self.busy.load(Ordering::Acquire) {
            return None;
        }
        ComponentJob::from_u8(self.job.load(Ordering::Acquire))
    }

    /// Claims the busy slot for `job` and resets progress and cancellation state.
    pub fn begin(&self, job: ComponentJob) -> bool {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        self.cancel.store(false, Ordering::Release);
        self.job.store(job.to_u8(), Ordering::Release);
        self.received.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        match job {
            ComponentJob::Check | ComponentJob::Update => {
                *self
                    .last_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = None;
            }
            ComponentJob::Install => {
                self.clear_install_error();
            }
            ComponentJob::Describe => {}
        }
        true
    }

    /// Requests cancellation of the active job; does nothing while idle.
    pub fn request_cancel(&self) {
        if self.is_busy() {
            self.cancel.store(true, Ordering::Release);
        }
    }

    /// Returns whether cancellation has been requested for the active job.
    pub fn cancel_requested(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    /// Updates the active download byte counts from the transport progress sink.
    pub fn set_progress(&self, received: u64, total: u64) {
        self.received.store(received, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    /// Completes the active job, clearing busy, progress, cancel, and job state while recording the outcome.
    pub fn finish<T>(&self, result: &Result<T, SidecarDownloadError>) {
        let job = self.job();
        let cancelled = self.cancel.load(Ordering::Acquire);
        match job {
            Some(ComponentJob::Check | ComponentJob::Update) => match result {
                Ok(_) => {
                    *self
                        .last_error
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = None;
                }
                Err(err) => {
                    *self
                        .last_error
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = (!cancelled).then_some(*err);
                }
            },
            Some(ComponentJob::Install) => match result {
                Ok(_) => self.clear_install_error(),
                Err(err) => {
                    *self
                        .install_error
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = (!cancelled).then_some(*err);
                }
            },
            Some(ComponentJob::Describe) | None => {}
        }
        self.received.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.cancel.store(false, Ordering::Release);
        self.job.store(JOB_NONE, Ordering::Release);
        self.busy.store(false, Ordering::Release);
    }

    /// Returns the error from the most recent failed check or update, if any.
    pub fn last_error(&self) -> Option<SidecarDownloadError> {
        *self
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the download error id for the most recent failed check or update, if any.
    pub fn last_error_id(&self) -> Option<&'static str> {
        self.last_error()
            .map(crate::settings_controller::download_error_id)
    }

    /// Returns the error from the most recent failed sidecar install, if any.
    pub fn install_error(&self) -> Option<SidecarDownloadError> {
        *self
            .install_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the download error id for the most recent failed sidecar install, if any.
    pub fn install_error_id(&self) -> Option<&'static str> {
        self.install_error()
            .map(crate::settings_controller::download_error_id)
    }

    /// Returns the last known sidecar install download size in bytes, or `0` if unknown.
    pub fn install_size(&self) -> u64 {
        self.install_size.load(Ordering::Relaxed)
    }

    /// Records the sidecar install download size in bytes from a describe lookup.
    pub fn set_install_size(&self, bytes: u64) {
        self.install_size.store(bytes, Ordering::Relaxed);
    }

    fn clear_install_error(&self) {
        *self
            .install_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Non-blocking snapshot of AI sidecar installation and update metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentSnapshot {
    pub present: bool,
    pub installed: bool,
    pub version: String,
    pub runtime: String,
    pub anthropic: String,
    pub openai: String,
    pub google: String,
    pub available: String,
    pub available_bytes: u64,
    pub staged: String,
    pub newer_needs_app: bool,
    pub rollback: Option<SidecarRollback>,
    pub policy_off: bool,
    pub checked_at: Option<SystemTime>,
}

/// A file a sign-in is lent in, and the check its folder must pass first.
#[derive(Clone)]
pub struct PrivateTokenFile {
    pub path: PathBuf,
    pub can_privatize: crate::signin::PrivacyCheck,
}

impl ComponentSnapshot {
    /// The `ai_*_version` properties of usage data and crash reports; empty without a component.
    pub fn version_properties(&self) -> Map<String, Value> {
        if self.version.is_empty() {
            return Map::new();
        }
        [
            ("ai_component_version", &self.version),
            ("ai_runtime_version", &self.runtime),
            ("ai_anthropic_version", &self.anthropic),
            ("ai_openai_version", &self.openai),
            ("ai_google_version", &self.google),
        ]
        .into_iter()
        .filter(|(_, version)| !version.is_empty())
        .map(|(id, version)| (id.to_owned(), json!(version)))
        .collect()
    }
}

#[derive(Default)]
pub struct AiFeaturePorts {
    pub key_store: Option<KeyStoreFactory>,
    pub config_store: Option<ConfigStoreFactory>,
    pub sidecar_host: Option<SidecarHostFactory>,
    pub sidecar_updater: Option<SidecarUpdaterFactory>,
    pub activity: Arc<ComponentActivity>,
    pub local_sidecar: Option<SidecarInstall>,
    pub auto_update_off_by_policy: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub agents: Option<AgentsBinder>,
    pub acp_cli: Option<AcpCliFinder>,
    pub acp_spec: Option<AcpSpecBuilder>,
    pub antigravity_token: Option<PrivateTokenFile>,
    pub sign_in: Option<SignInFactory>,
    pub agent_on_path: Option<AgentOnPathFn>,
    pub find_agent: Option<FindAgentFn>,
    pub agent_install: Option<AgentInstallFn>,
    pub agent_latest: Option<AgentLatestFn>,
    pub agent_update: Option<AgentUpdateFn>,
    pub file_sandbox_missing: Option<SandboxCoverageFn>,
    pub sandbox_launcher: Option<Arc<dyn SandboxLauncher>>,
    pub tools_channel_problem: Option<ToolsChannelCheckFn>,
    /// Whether agents other than Claude run with Windows' low rights.
    pub low_rights: bool,
    pub codex_auth_path: Option<PathBuf>,
    /// Where the user's own MCP servers start. Without one, in the home folder.
    pub working_dir: Option<PathBuf>,
    /// Confined `ai/clips/` scratch store root for `bodyFileHandle` streaming.
    pub clips_dir: Option<PathBuf>,
    pub use_catalog: bool,
    pub timing: AiTiming,
}

/// Parses `ai.mcp.pluginServers` JSON rows into [`McpServerEntry`] choice records.
pub fn plugin_mcp_choices(rows: &[String]) -> Vec<McpServerEntry> {
    let mut out = Vec::new();
    for row in rows {
        let Ok(val) = serde_json::from_str::<Value>(row) else {
            continue;
        };
        let Some(obj) = val.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(plugin) = obj.get("plugin").and_then(Value::as_str) else {
            continue;
        };
        let trusted = obj.get("trusted").and_then(Value::as_bool).unwrap_or(false);
        let approved = obj
            .get("approved")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        out.push(McpServerEntry {
            id: id.to_owned(),
            plugin: plugin.to_owned(),
            trusted,
            approved,
            ..McpServerEntry::default()
        });
    }
    out
}

/// Encodes a plugin MCP server choice into a single JSON string for `ai.mcp.pluginServers`.
pub fn plugin_mcp_choice_row(server: &McpServerEntry) -> String {
    let approved: Vec<&str> = server.approved.iter().map(String::as_str).collect();
    serde_json::to_string(&json!({
        "id": server.id,
        "plugin": server.plugin,
        "trusted": server.trusted,
        "approved": approved,
    }))
    .unwrap_or_default()
}

pub fn mcp_servers_from_settings(settings: &AiSettingsStore) -> Vec<McpServerEntry> {
    let mut out = Vec::new();
    for row in settings.list(setting_ids::AI_MCP_SERVERS) {
        if let Ok(val) = serde_json::from_str::<Value>(&row)
            && let Some(entry) = McpServerEntry::from_json(&val)
        {
            out.push(entry);
        }
    }
    out
}

fn is_safe_custom_agent_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("custom-") else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= 32
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn lost_verdict(
    ready: bool,
    crashes: &mut VecDeque<Instant>,
    now: Instant,
    window: Duration,
) -> Option<&'static str> {
    if !ready {
        return Some("initialize");
    }
    crashes.push_back(now);
    while crashes
        .front()
        .is_some_and(|&t| now.saturating_duration_since(t) > window)
    {
        crashes.pop_front();
    }
    (crashes.len() >= 2).then_some("crashed")
}

/// Whether `program`, with its links followed, is in one of `folders`.
pub fn is_inside(program: &str, folders: &[PathBuf]) -> bool {
    let program = canonical_agent_path(program);
    folders.iter().any(|folder| {
        let folder = canonical_agent_path(&folder.to_string_lossy());
        !folder.is_empty() && (program == folder || program.starts_with(&format!("{folder}/")))
    })
}

struct Live {
    keys: Arc<Mutex<DynKeyStore>>,
    updater: Option<Arc<Mutex<AiSidecarUpdater>>>,
    providers: Arc<Mutex<Providers<DynConfigStore, SharedKeyStore>>>,
    search_keys: Arc<Mutex<SearchKeys<SharedKeyStore>>>,
    requests: Arc<AiRequests<DynConfigStore, SharedKeyStore>>,
    mcp: Arc<McpClients<SharedKeyStore>>,
    relay: Arc<HttpRelay>,
    host: Option<AiSidecarHost>,
    agents: Option<Arc<AgentBroker>>,
    acp_added: Vec<String>,
    antigravity: Option<Arc<TokenFileLease<DynKeyStore>>>,
    sign_in: Option<Arc<AiSignIn<DynKeyStore>>>,
    drafting: bool,
    host_version: String,
    host_ready: bool,
    crashes: VecDeque<Instant>,
    last_active: Instant,
    check_timer_active: bool,
    last_checked: Option<Instant>,
    poll_needed: bool,
}

#[derive(Default)]
struct AgentCache {
    valid: bool,
    searched: bool,
    found: HashMap<String, bool>,
    custom: Vec<AcpAgent>,
    acp: Vec<AcpAgent>,
    refused_in_projects: BTreeSet<String>,
    file_sandbox_problem: Option<String>,
    tools_channel_problem: Option<String>,
}

type BusySourceFn = Arc<dyn Fn() -> bool + Send + Sync>;
pub type RolledBackCb = Arc<dyn Fn(&str, &str) + Send + Sync>;
pub type AgentEndingCb = Arc<dyn Fn(&str) + Send + Sync>;

struct FeaturesInner {
    live: Option<Live>,
    check_requested: bool,
    update_requested: bool,
    install_requested: bool,
    describe_requested: bool,
    pending_failures: Vec<(String, String)>,
    project_keys: Option<ProjectKeys>,
    plugin_mcp_servers: Vec<McpServerEntry>,
    plugin_mcp_start: Option<PluginStartFn>,
    project_roots: Option<ProjectRootsFn>,
    busy_sources: BTreeMap<u64, BusySourceFn>,
    next_busy_id: u64,
    cache: AgentCache,
    catalog: Option<AgentCatalog>,
    on_switched: Vec<Arc<dyn Fn(bool) + Send + Sync>>,
    on_components_changed: Vec<Arc<dyn Fn() + Send + Sync>>,
    on_rolled_back: Vec<RolledBackCb>,
    on_agents_changed: Vec<Arc<dyn Fn() + Send + Sync>>,
    on_agent_ending: Vec<AgentEndingCb>,
    on_mcp_servers_changed: Vec<Arc<dyn Fn() + Send + Sync>>,
}

struct FeaturesState {
    settings: Arc<Mutex<AiSettingsStore>>,
    ports: AiFeaturePorts,
    web_search_applied: Mutex<u64>,
    plugin_tools: PluginTools,
    inner: Mutex<FeaturesInner>,
}

/// Root AI subsystem lifecycle behind `ai.off`: when off, nothing is constructed or started.
#[derive(Clone)]
pub struct AiFeatures {
    state: Arc<FeaturesState>,
}

/// Reference to [`AiFeatures`] for callbacks that the features themselves keep.
#[derive(Clone)]
pub struct WeakAiFeatures(Weak<FeaturesState>);

impl WeakAiFeatures {
    pub fn upgrade(&self) -> Option<AiFeatures> {
        self.0.upgrade().map(|state| AiFeatures { state })
    }
}

fn custom_agent_at(rows: &[String], id: &str) -> Option<usize> {
    rows.iter().position(|row| {
        serde_json::from_str::<Value>(row).is_ok_and(|row| row["id"].as_str() == Some(id))
    })
}

impl AiFeatures {
    pub fn downgrade(&self) -> WeakAiFeatures {
        WeakAiFeatures(Arc::downgrade(&self.state))
    }

    /// Turns AI on, and returns `true`, for a profile that never chose and has a provider or the AI component.
    #[must_use]
    pub fn settle_off_default(settings: &mut AiSettingsStore, ports: &AiFeaturePorts) -> bool {
        if settings.is_set(setting_ids::AI_OFF) {
            return false;
        }
        let has_component = || {
            let updater = ports.sidecar_updater.as_ref();
            ports.local_sidecar.is_some() || updater.is_some_and(|f| f().current().is_some())
        };
        let has_provider = || {
            let configs = ports.config_store.as_ref();
            configs.is_some_and(|f| f().load().enabled())
        };
        (has_provider() || has_component()) && settings.set(setting_ids::AI_OFF, false).is_ok()
    }

    pub fn new(settings: Arc<Mutex<AiSettingsStore>>, ports: AiFeaturePorts) -> Self {
        let catalog = ports.use_catalog.then(AgentCatalog::new);
        let features = Self {
            state: Arc::new(FeaturesState {
                settings,
                ports,
                web_search_applied: Mutex::new(0),
                plugin_tools: PluginTools::default(),
                inner: Mutex::new(FeaturesInner {
                    live: None,
                    check_requested: false,
                    update_requested: false,
                    install_requested: false,
                    describe_requested: false,
                    pending_failures: Vec::new(),
                    project_keys: None,
                    plugin_mcp_servers: Vec::new(),
                    plugin_mcp_start: None,
                    project_roots: None,
                    busy_sources: BTreeMap::new(),
                    next_busy_id: 1,
                    cache: AgentCache::default(),
                    catalog,
                    on_switched: Vec::new(),
                    on_components_changed: Vec::new(),
                    on_rolled_back: Vec::new(),
                    on_agents_changed: Vec::new(),
                    on_agent_ending: Vec::new(),
                    on_mcp_servers_changed: Vec::new(),
                }),
            }),
        };
        features.apply();
        features
    }

    pub fn ports(&self) -> &AiFeaturePorts {
        &self.state.ports
    }

    /// Returns the shared non-blocking activity state for background sidecar checks and updates.
    pub fn component_activity(&self) -> Arc<ComponentActivity> {
        Arc::clone(&self.state.ports.activity)
    }

    pub fn settings(&self) -> &Arc<Mutex<AiSettingsStore>> {
        &self.state.settings
    }

    pub fn on(&self) -> bool {
        self.state.inner.lock().expect("features").live.is_some()
    }

    pub fn on_switched(&self, cb: Arc<dyn Fn(bool) + Send + Sync>) {
        self.state
            .inner
            .lock()
            .expect("features")
            .on_switched
            .push(cb);
    }

    pub fn on_components_changed(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.state
            .inner
            .lock()
            .expect("features")
            .on_components_changed
            .push(cb);
    }

    pub fn on_rolled_back(&self, cb: RolledBackCb) {
        self.state
            .inner
            .lock()
            .expect("features")
            .on_rolled_back
            .push(cb);
    }

    pub fn on_agents_changed(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.state
            .inner
            .lock()
            .expect("features")
            .on_agents_changed
            .push(cb);
    }

    pub fn on_agent_ending(&self, cb: AgentEndingCb) {
        self.state
            .inner
            .lock()
            .expect("features")
            .on_agent_ending
            .push(cb);
    }

    /// Ends the chats and every process of `agent`, as after signing out of it.
    pub fn end_agent(&self, agent: &str) {
        let cbs = self
            .state
            .inner
            .lock()
            .expect("features")
            .on_agent_ending
            .clone();
        for cb in cbs {
            cb(agent);
        }
        if let Some(broker) = self.agent_broker() {
            broker.kill_agent(agent);
        }
    }

    /// Calls `cb` after a change to the plugins' MCP servers or to the status of any server.
    pub fn on_mcp_servers_changed(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.state
            .inner
            .lock()
            .expect("features")
            .on_mcp_servers_changed
            .push(cb);
    }

    /// Re-evaluates all `ai.*` settings (call after mutating [`Settings`]).
    pub fn sync_setting(&self, id: &str) {
        match id {
            setting_ids::AI_OFF => self.apply(),
            setting_ids::AI_PROMPT_CACHING => {
                let on = self
                    .state
                    .settings
                    .lock()
                    .expect("settings")
                    .boolean(setting_ids::AI_PROMPT_CACHING);
                if let Some(ref live) = self.state.inner.lock().expect("features").live {
                    live.requests.set_caching(on);
                }
            }
            setting_ids::AI_WEB_SEARCH | setting_ids::AI_SEARCH_SERVICE => {
                self.apply_web_search_in_background();
            }
            setting_ids::AI_AGENTS_CUSTOM => {
                self.rebuild_agent_cache();
                self.sync_acp_agents();
                self.emit_agents_changed();
                self.search_catalog();
            }
            setting_ids::AI_MCP_SERVERS | setting_ids::AI_MCP_PLUGIN_SERVERS => {
                self.apply_mcp_servers();
            }
            setting_ids::AI_AUTO_UPDATE => {
                if self.auto_update() {
                    self.state.inner.lock().expect("features").check_requested = true;
                }
                self.emit_components_changed();
            }
            _ => {}
        }
    }

    pub fn apply(&self) {
        let wanted = !self
            .state
            .settings
            .lock()
            .expect("settings")
            .boolean(setting_ids::AI_OFF);
        if wanted == self.on() {
            return;
        }
        if wanted {
            let keys = self.new_key_store();
            let antigravity = self.state.ports.antigravity_token.as_ref().map(|token| {
                Arc::new(TokenFileLease::new(
                    Arc::clone(&keys),
                    ANTIGRAVITY_SECRET,
                    &token.path,
                    "Sign in with Google for Antigravity in Settings first",
                    Arc::clone(&token.can_privatize),
                ))
            });
            let configs = DynConfigStore(
                self.state
                    .ports
                    .config_store
                    .as_ref()
                    .map(|f| f())
                    .unwrap_or_else(|| Box::new(NullConfigStore)),
            );
            let providers = Arc::new(Mutex::new(Providers::new(
                configs,
                SharedKeyStore(Arc::clone(&keys)),
            )));
            let weak_state = Arc::downgrade(&self.state);
            let host_for = Arc::new(move || {
                weak_state
                    .upgrade()
                    .and_then(|st| AiFeatures { state: st }.sidecar_for_action())
            });
            let requests = Arc::new(AiRequests::new(Arc::clone(&providers), host_for));
            let caching = self
                .state
                .settings
                .lock()
                .expect("settings")
                .boolean(setting_ids::AI_PROMPT_CACHING);
            requests.set_caching(caching);

            let search_keys = Arc::new(Mutex::new(SearchKeys::new(SharedKeyStore(Arc::clone(
                &keys,
            )))));
            let work_dir = self
                .state
                .ports
                .working_dir
                .clone()
                .or_else(std::env::home_dir)
                .unwrap_or_default();
            let mcp = Arc::new(McpClients::new(
                Arc::new(Mutex::new(SharedKeyStore(Arc::clone(&keys)))),
                work_dir,
            ));

            let (project_keys, plugin_start) = {
                let inner = self.state.inner.lock().expect("features");
                (inner.project_keys.clone(), inner.plugin_mcp_start.clone())
            };
            if let Some(pk) = project_keys {
                requests.set_project_keys(pk);
            }
            if let Some(ps) = plugin_start {
                mcp.set_plugin_start(ps);
            }
            let status_state = Arc::downgrade(&self.state);
            mcp.on_status_changed(Arc::new(move || {
                if let Some(state) = status_state.upgrade() {
                    AiFeatures { state }.emit_mcp_servers_changed();
                }
            }));
            mcp.set_servers_in_background(self.mcp_servers());

            let req_search = Arc::clone(&requests);
            let npm_registry =
                url::Url::parse("https://registry.npmjs.org").expect("npm registry url");
            let relay_targets = with_search_targets(
                mcp.relay_targets(with_registry_targets(
                    requests.relay_targets(),
                    npm_registry,
                )),
                Arc::clone(&search_keys),
                Arc::new(move |svc| req_search.search_access(svc)),
            );
            let mut relay = HttpRelay::with_system_network(relay_targets);
            if let Some(clips_dir) = self.state.ports.clips_dir.clone() {
                let settings_for_excludes = Arc::clone(&self.state.settings);
                relay = relay.with_clip_store(
                    hikari_api::clip_store::ClipStore::new(clips_dir),
                    Some(Arc::new(move || {
                        settings_for_excludes
                            .lock()
                            .expect("settings")
                            .list(setting_ids::AI_EXCLUDE)
                    })),
                );
            }
            let relay = Arc::new(relay);
            let sign_in = self
                .state
                .ports
                .sign_in
                .as_ref()
                .map(|f| Arc::new(f(Arc::clone(&keys))));
            let updater = self
                .state
                .ports
                .sidecar_updater
                .as_ref()
                .map(|f| Arc::new(Mutex::new(f())));

            let has_current = updater
                .as_ref()
                .is_some_and(|u| u.lock().expect("updater").current().is_some());
            if has_current
                && self.auto_update()
                && let Some(ref u) = updater
            {
                u.lock().expect("updater").switch_to_staged();
            }

            {
                let mut inner = self.state.inner.lock().expect("features");
                inner.live = Some(Live {
                    keys,
                    updater,
                    providers,
                    search_keys,
                    requests,
                    mcp,
                    relay,
                    host: None,
                    agents: None,
                    acp_added: Vec::new(),
                    antigravity,
                    sign_in,
                    drafting: false,
                    host_version: String::new(),
                    host_ready: false,
                    crashes: VecDeque::new(),
                    last_active: Instant::now(),
                    check_timer_active: has_current,
                    last_checked: None,
                    poll_needed: false,
                });
                if has_current {
                    inner.check_requested = true;
                }
            }
            self.apply_web_search_in_background();
            self.search_catalog();
        } else {
            let old_host = {
                let mut inner = self.state.inner.lock().expect("features");
                inner.live.take().and_then(|mut l| l.host.take())
            };
            if let Some(h) = old_host {
                h.shutdown();
            }
        }
        let cbs = self
            .state
            .inner
            .lock()
            .expect("features")
            .on_switched
            .clone();
        for cb in cbs {
            cb(wanted);
        }
    }

    pub fn providers(&self) -> Option<Arc<Mutex<Providers<DynConfigStore, SharedKeyStore>>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .map(|l| Arc::clone(&l.providers))
    }

    pub fn requests(&self) -> Option<Arc<AiRequests<DynConfigStore, SharedKeyStore>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .map(|l| Arc::clone(&l.requests))
    }

    pub fn keys(&self) -> Option<Arc<Mutex<DynKeyStore>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .map(|l| Arc::clone(&l.keys))
    }

    pub fn search_keys(&self) -> Option<Arc<Mutex<SearchKeys<SharedKeyStore>>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .map(|l| Arc::clone(&l.search_keys))
    }

    pub fn updater(&self) -> Option<Arc<Mutex<AiSidecarUpdater>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .and_then(|l| l.updater.clone())
    }

    pub fn mcp_clients(&self) -> Option<Arc<McpClients<SharedKeyStore>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .map(|l| Arc::clone(&l.mcp))
    }

    /// The key store everything uses while AI is on, or a new one while it is off.
    pub fn key_store(&self) -> Arc<Mutex<DynKeyStore>> {
        let inner = self.state.inner.lock().expect("features");
        match &inner.live {
            Some(live) => Arc::clone(&live.keys),
            None => self.new_key_store(),
        }
    }

    fn new_key_store(&self) -> Arc<Mutex<DynKeyStore>> {
        let store = self.state.ports.key_store.as_ref().map(|make| make());
        let store = store.unwrap_or_else(|| Box::new(NullKeyStore));
        Arc::new(Mutex::new(DynKeyStore(store)))
    }

    pub fn sign_in(&self) -> Option<Arc<AiSignIn<DynKeyStore>>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .and_then(|l| l.sign_in.clone())
    }

    pub fn agent_broker(&self) -> Option<Arc<AgentBroker>> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .and_then(|l| l.agents.clone())
    }

    pub fn sidecar(&self) -> Option<WeakSidecarHost> {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .and_then(|l| l.host.as_ref().map(AiSidecarHost::weak))
    }

    pub fn has_sidecar(&self) -> bool {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .is_some_and(|l| l.host.is_some())
    }

    pub fn set_drafting(&self, drafting: bool) {
        if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
            live.drafting = drafting;
        }
    }

    pub fn set_project_keys(&self, keys: ProjectKeys) {
        let mut inner = self.state.inner.lock().expect("features");
        inner.project_keys = Some(Arc::clone(&keys));
        if let Some(ref live) = inner.live {
            live.requests.set_project_keys(keys);
        }
    }

    pub fn set_project_roots(&self, roots: ProjectRootsFn) {
        let mut inner = self.state.inner.lock().expect("features");
        inner.project_roots = Some(roots);
        inner.cache.valid = false;
    }

    pub fn set_plugin_mcp_servers(&self, servers: Vec<McpServerEntry>) {
        let changed = {
            let mut inner = self.state.inner.lock().expect("features");
            if inner.plugin_mcp_servers == servers {
                false
            } else {
                inner.plugin_mcp_servers = servers;
                true
            }
        };
        if changed {
            self.apply_mcp_servers();
            self.emit_mcp_servers_changed();
        }
    }

    /// The AI tools of the plugins that run. They stay while AI is off.
    pub fn plugin_tools(&self) -> &PluginTools {
        &self.state.plugin_tools
    }

    fn apply_mcp_servers(&self) {
        if let Some(clients) = self.mcp_clients() {
            clients.set_servers_in_background(self.mcp_servers());
        }
    }

    pub fn plugin_mcp_servers(&self) -> Vec<McpServerEntry> {
        self.state
            .inner
            .lock()
            .expect("features")
            .plugin_mcp_servers
            .clone()
    }

    pub fn set_plugin_mcp_start(&self, start: PluginStartFn) {
        let mut inner = self.state.inner.lock().expect("features");
        inner.plugin_mcp_start = Some(Arc::clone(&start));
        if let Some(ref live) = inner.live {
            live.mcp.set_plugin_start(start);
        }
    }

    pub fn keep_plugin_mcp_choices(&self, installed: &BTreeSet<String>) {
        let mut settings = self.state.settings.lock().expect("settings");
        let rows = settings.list(setting_ids::AI_MCP_PLUGIN_SERVERS);
        let kept: Vec<String> = rows
            .iter()
            .filter(|row| {
                plugin_mcp_choices(&[(*row).clone()])
                    .first()
                    .is_some_and(|c| installed.contains(&c.plugin))
            })
            .cloned()
            .collect();
        if kept != rows {
            let _ = settings.set(setting_ids::AI_MCP_PLUGIN_SERVERS, kept);
        }
        drop(settings);
        self.sync_setting(setting_ids::AI_MCP_PLUGIN_SERVERS);
    }

    pub fn mcp_servers(&self) -> Vec<McpServerEntry> {
        let settings = self.state.settings.lock().expect("settings");
        let mut out = mcp_servers_from_settings(&settings);
        let chosen = plugin_mcp_choices(&settings.list(setting_ids::AI_MCP_PLUGIN_SERVERS));
        drop(settings);
        let plugin_servers = self
            .state
            .inner
            .lock()
            .expect("features")
            .plugin_mcp_servers
            .clone();
        for mut server in plugin_servers {
            if let Some(choice) = chosen.iter().find(|c| c.id == server.id) {
                server.trusted = choice.trusted;
                server.approved = choice.approved.clone();
                out.push(server);
            }
        }
        out
    }

    /// Turns web search on or off at once and adds its service when that key has been read, which
    /// waits for a keychain prompt.
    pub fn apply_web_search(&self) {
        if let Some(read_key) = self.start_web_search() {
            read_key();
        }
    }

    fn apply_web_search_in_background(&self) {
        if let Some(read_key) = self.start_web_search() {
            std::thread::spawn(read_key);
        }
    }

    fn start_web_search(&self) -> Option<impl FnOnce() + Send + 'static> {
        let (on, service_id) = {
            let s = self.state.settings.lock().expect("settings");
            (
                s.boolean(setting_ids::AI_WEB_SEARCH),
                s.text(setting_ids::AI_SEARCH_SERVICE),
            )
        };
        let (requests, search_keys) = {
            let inner = self.state.inner.lock().expect("features");
            let live = inner.live.as_ref()?;
            (Arc::clone(&live.requests), Arc::clone(&live.search_keys))
        };
        let applied = {
            let mut applied = self.state.web_search_applied.lock().expect("web search");
            *applied += 1;
            requests.set_web_search(on, None);
            *applied
        };
        let service = search_service_from_id(&service_id).filter(|_| on)?;
        let state = Arc::clone(&self.state);
        Some(move || {
            let key = search_keys.lock().expect("search keys").read(service);
            let latest = state.web_search_applied.lock().expect("web search");
            if key.is_some() && *latest == applied {
                requests.set_web_search(true, Some(service));
            }
        })
    }

    pub fn add_busy_source(&self, source: BusySourceFn) -> u64 {
        let mut inner = self.state.inner.lock().expect("features");
        let id = inner.next_busy_id;
        inner.next_busy_id += 1;
        inner.busy_sources.insert(id, source);
        id
    }

    pub fn remove_busy_source(&self, id: u64) {
        self.state
            .inner
            .lock()
            .expect("features")
            .busy_sources
            .remove(&id);
    }

    pub fn is_busy(&self) -> bool {
        let (host_busy, sources) = {
            let inner = self.state.inner.lock().expect("features");
            let host_busy = inner
                .live
                .as_ref()
                .and_then(|l| l.host.as_ref())
                .is_some_and(|h| h.outstanding() > 0);
            let sources: Vec<BusySourceFn> = inner.busy_sources.values().cloned().collect();
            (host_busy, sources)
        };
        host_busy || sources.iter().any(|s| s())
    }

    pub fn runnable(&self) -> Option<SidecarInstall> {
        if let Some(ref local) = self.state.ports.local_sidecar {
            return Some(local.clone());
        }
        let updater = self.updater()?;
        updater.lock().expect("updater").current()
    }

    fn running_host_version(&self) -> Option<String> {
        let inner = self.state.inner.lock().expect("features");
        let live = inner.live.as_ref()?;
        let host = live.host.as_ref()?;
        if !live.host_ready {
            return None;
        }
        let version = host.info().version;
        (!version.is_empty()).then_some(version)
    }

    pub fn sidecar_version(&self) -> String {
        if let Some(version) = self.running_host_version() {
            return version;
        }
        if !self.on() {
            return String::new();
        }
        self.runnable().map(|i| i.version).unwrap_or_default()
    }

    /// Reads component metadata without blocking on the updater lock; returns `None` while busy.
    pub fn component_snapshot(&self) -> Option<ComponentSnapshot> {
        let policy_off = self.auto_update_off_by_policy();
        let (updater, host_version) = {
            let inner = self.state.inner.lock().expect("features");
            let Some(ref live) = inner.live else {
                return Some(ComponentSnapshot {
                    present: false,
                    policy_off,
                    ..ComponentSnapshot::default()
                });
            };
            let host_version = live
                .host
                .as_ref()
                .filter(|_| live.host_ready)
                .map(|h| h.info().version)
                .filter(|v| !v.is_empty());
            (live.updater.clone(), host_version)
        };
        let Some(updater) = updater else {
            return Some(ComponentSnapshot {
                present: false,
                policy_off,
                ..ComponentSnapshot::default()
            });
        };
        let Ok(u) = updater.try_lock() else {
            return None;
        };
        let current = u.current();
        let installed = current.is_some();
        let runnable = self.state.ports.local_sidecar.as_ref().or(current.as_ref());
        let (version, runtime, anthropic, openai, google) = match runnable {
            Some(install) => {
                let pkg = |name: &str| install.packages.get(name).cloned().unwrap_or_default();
                (
                    host_version.unwrap_or_else(|| install.version.clone()),
                    pkg("bun"),
                    pkg("@anthropic-ai/sdk"),
                    pkg("openai"),
                    pkg("@google/genai"),
                )
            }
            None => (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        Some(ComponentSnapshot {
            present: true,
            installed,
            version,
            runtime,
            anthropic,
            openai,
            google,
            available: u.available().to_owned(),
            available_bytes: u.available_bytes(),
            staged: u.staged().map(|s| s.version).unwrap_or_default(),
            newer_needs_app: u.newer_needs_app(),
            rollback: u.rollback().cloned(),
            policy_off,
            checked_at: u.last_check(),
        })
    }

    /// Clears a persisted rollback notice without blocking; returns `false` if unavailable or busy.
    pub fn dismiss_rollback(&self) -> bool {
        let Some(updater) = self.updater() else {
            return false;
        };
        let Ok(mut u) = updater.try_lock() else {
            return false;
        };
        u.set_rollback(None);
        drop(u);
        self.emit_components_changed();
        true
    }

    pub fn sidecar_for_action(&self) -> Option<WeakSidecarHost> {
        let can_start = {
            let inner = self.state.inner.lock().expect("features");
            let live = inner.live.as_ref()?;
            live.drafting || live.providers.lock().expect("prov").enabled() || live.host.is_some()
        };
        if !can_start {
            return None;
        }
        self.ensure_sidecar()
    }

    pub fn sidecar_for_mcp(&self) -> Option<WeakSidecarHost> {
        if !self.on() {
            return None;
        }
        self.ensure_sidecar()
    }

    pub fn ensure_sidecar(&self) -> Option<WeakSidecarHost> {
        if let Some(existing) = self.sidecar() {
            if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
                live.last_active = Instant::now();
            }
            return Some(existing);
        }
        let install = self.runnable()?;
        let host_factory = self.state.ports.sidecar_host.as_ref()?;
        let host = host_factory(&install)?;
        let weak = host.weak();

        let (relay, mcp, keys, broker) = {
            let mut inner = self.state.inner.lock().expect("features");
            let Some(ref mut live) = inner.live else {
                host.shutdown();
                return None;
            };
            let broker = Arc::new(AgentBroker::new(self.state.ports.sandbox_launcher.clone()));
            live.agents = Some(Arc::clone(&broker));
            live.host_version = install.version.clone();
            live.host_ready = false;
            live.last_active = Instant::now();
            live.crashes.clear();
            live.host = Some(host);
            (
                Arc::clone(&live.relay),
                Arc::clone(&live.mcp),
                Arc::clone(&live.keys),
                broker,
            )
        };

        let inner = self.state.inner.lock().expect("features");
        if let Some(ref live) = inner.live
            && let Some(ref h) = live.host
        {
            relay.attach(h);
            mcp.attach(h);
            mcp.use_broker(&broker);
            self.state.plugin_tools.attach(h);
            broker.attach(h);
            self.watch_host(h, install.version);
        }
        drop(inner);

        if let Some(ref binder) = self.state.ports.agents {
            binder(&broker, &keys);
        }
        self.sync_acp_agents();
        Some(weak)
    }

    /// Whether the sidecar runs wholly confined, or would on this machine.
    pub fn sandboxed(&self) -> bool {
        let inner = self.state.inner.lock().expect("features");
        if let Some(host) = inner.live.as_ref().and_then(|live| live.host.as_ref()) {
            return host
                .sandbox_coverage()
                .is_some_and(SandboxCoverage::complete);
        }
        self.state
            .ports
            .sandbox_launcher
            .as_ref()
            .is_some_and(|launcher| launcher.system_coverage(false).complete())
    }

    fn watch_host(&self, host: &AiSidecarHost, version: String) {
        let weak_ready = Arc::downgrade(&self.state);
        let ready_ver = version.clone();
        host.on_ready(Arc::new(move || {
            let Some(state) = weak_ready.upgrade() else {
                return;
            };
            let matched = {
                let mut inner = state.inner.lock().expect("features");
                if let Some(ref mut live) = inner.live
                    && live.host_version == ready_ver
                {
                    live.host_ready = true;
                    true
                } else {
                    false
                }
            };
            if matched {
                let features = AiFeatures { state };
                if let Some(clients) = features.mcp_clients() {
                    clients.host_ready();
                }
                features.plugin_tools().host_ready();
                features.emit_components_changed();
            }
        }));

        if self.state.ports.local_sidecar.is_some() {
            return;
        }

        let weak_refused = Arc::downgrade(&self.state);
        let refused_ver = version.clone();
        host.on_refused(Arc::new(move || {
            let Some(state) = weak_refused.upgrade() else {
                return;
            };
            let matched = {
                let mut inner = state.inner.lock().expect("features");
                if inner
                    .live
                    .as_ref()
                    .is_some_and(|l| l.host_version == refused_ver)
                {
                    inner
                        .pending_failures
                        .push((refused_ver.clone(), "initialize".to_owned()));
                    true
                } else {
                    false
                }
            };
            if matched {
                AiFeatures { state }.emit_components_changed();
            }
        }));

        let weak_lost = Arc::downgrade(&self.state);
        let crash_window = Duration::from_millis(self.state.ports.timing.crash_window_ms);
        host.add_lost_watcher(Arc::new(move |_| {
            let Some(state) = weak_lost.upgrade() else {
                return;
            };
            let changed = {
                let mut inner = state.inner.lock().expect("features");
                let verdict = if let Some(ref mut live) = inner.live
                    && live.host_version == version
                {
                    let verdict = lost_verdict(
                        live.host_ready,
                        &mut live.crashes,
                        Instant::now(),
                        crash_window,
                    );
                    live.host_ready = false;
                    verdict
                } else {
                    None
                };
                if let Some(reason) = verdict {
                    inner
                        .pending_failures
                        .push((version.clone(), reason.to_owned()));
                    true
                } else {
                    false
                }
            };
            if changed {
                AiFeatures { state }.emit_components_changed();
            }
        }));
    }

    pub fn auto_update_off_by_policy(&self) -> bool {
        self.state
            .ports
            .auto_update_off_by_policy
            .as_ref()
            .is_some_and(|f| f())
    }

    pub fn auto_update(&self) -> bool {
        !self.auto_update_off_by_policy()
            && self
                .state
                .settings
                .lock()
                .expect("settings")
                .boolean(setting_ids::AI_AUTO_UPDATE)
    }

    pub fn check_timer_active(&self) -> bool {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .is_some_and(|l| l.check_timer_active)
    }

    /// Requests a background sidecar update check and wakes the app's update driver.
    pub fn request_check(&self) {
        self.state.inner.lock().expect("features").check_requested = true;
        self.emit_components_changed();
    }

    /// Requests a background sidecar update download and wakes the app's update driver.
    pub fn request_update(&self) {
        self.state.inner.lock().expect("features").update_requested = true;
        self.emit_components_changed();
    }

    /// Requests a background sidecar install, clearing any prior install error.
    pub fn request_install(&self) {
        self.state.inner.lock().expect("features").install_requested = true;
        self.state.ports.activity.clear_install_error();
        self.emit_components_changed();
    }

    /// Requests a background sidecar download-size lookup and wakes the app's update driver.
    pub fn request_describe(&self) {
        self.state
            .inner
            .lock()
            .expect("features")
            .describe_requested = true;
        self.emit_components_changed();
    }

    /// Takes a pending update check request for the app's update driver to run off the main thread.
    pub fn take_check_request(&self) -> bool {
        let mut inner = self.state.inner.lock().expect("features");
        std::mem::replace(&mut inner.check_requested, false)
    }

    /// Takes a pending explicit update request for the app's update driver to run off the main thread.
    pub fn take_update_request(&self) -> bool {
        let mut inner = self.state.inner.lock().expect("features");
        std::mem::replace(&mut inner.update_requested, false)
    }

    /// Takes a pending sidecar install request for the app's update driver to run off the main thread.
    pub fn take_install_request(&self) -> bool {
        let mut inner = self.state.inner.lock().expect("features");
        std::mem::replace(&mut inner.install_requested, false)
    }

    /// Takes a pending sidecar describe request for the app's update driver to run off the main thread.
    pub fn take_describe_request(&self) -> bool {
        let mut inner = self.state.inner.lock().expect("features");
        std::mem::replace(&mut inner.describe_requested, false)
    }

    /// Returns whether a sidecar install is pending or currently running.
    pub fn installing(&self) -> bool {
        self.state.inner.lock().expect("features").install_requested
            || self.state.ports.activity.job() == Some(ComponentJob::Install)
    }

    /// Cancels any pending or active sidecar install, describe, or update download.
    pub fn cancel_component(&self) {
        {
            let mut inner = self.state.inner.lock().expect("features");
            inner.install_requested = false;
            inner.describe_requested = false;
        }
        self.state.ports.activity.request_cancel();
        self.emit_components_changed();
    }

    /// Looks up the sidecar install download size in bytes from the release channel.
    pub fn describe_component(&self) -> Result<u64, SidecarDownloadError> {
        let Some(updater) = self.updater() else {
            return Err(SidecarDownloadError::NoAsset);
        };
        updater.lock().expect("updater").describe()
    }

    /// Installs the sidecar component if absent, enabling periodic update checks on success.
    pub fn install_component(&self) -> Result<SidecarInstall, SidecarDownloadError> {
        let Some(updater) = self.updater() else {
            return Err(SidecarDownloadError::NoAsset);
        };
        let result = {
            let mut u = updater.lock().expect("updater");
            if let Some(current) = u.current() {
                Ok(current)
            } else {
                u.install()
            }
        };
        if result.is_ok()
            && let Some(ref mut live) = self.state.inner.lock().expect("features").live
        {
            live.check_timer_active = true;
        }
        self.emit_components_changed();
        result
    }

    /// Takes pending sidecar failure reports for the app's update driver to report off the host threads.
    pub fn take_sidecar_failures(&self) -> Vec<(String, String)> {
        let mut inner = self.state.inner.lock().expect("features");
        std::mem::take(&mut inner.pending_failures)
    }

    pub fn stage(&self) -> Result<Option<String>, SidecarDownloadError> {
        self.run_check(self.auto_update())
    }

    pub fn check_now(&self) -> Result<Option<String>, SidecarDownloadError> {
        self.stage()
    }

    pub fn update_now(&self) -> Result<Option<String>, SidecarDownloadError> {
        self.run_check(true)
    }

    fn run_check(&self, download: bool) -> Result<Option<String>, SidecarDownloadError> {
        let Some(updater) = self.updater() else {
            return Ok(None);
        };
        let result = updater.lock().expect("updater").check(download);
        let (has_host, has_current, host_ver) = {
            let mut inner = self.state.inner.lock().expect("features");
            let Some(ref mut live) = inner.live else {
                return result;
            };
            live.last_checked = Some(Instant::now());
            let cur = updater.lock().expect("updater").current();
            if cur.is_some() {
                live.check_timer_active = true;
            }
            (
                live.host.is_some(),
                cur.is_some(),
                live.host_version.clone(),
            )
        };
        if let Ok(Some(_staged_ver)) = &result {
            if !has_host && !has_current {
                updater.lock().expect("updater").switch_to_staged();
                if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
                    live.check_timer_active = true;
                }
            } else if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
                live.poll_needed = true;
            }
        } else if has_host {
            let next_ver = updater
                .lock()
                .expect("updater")
                .current()
                .map(|c| c.version);
            if next_ver.as_deref() != Some(host_ver.as_str())
                && let Some(ref mut live) = self.state.inner.lock().expect("features").live
            {
                live.poll_needed = true;
            }
        }
        self.emit_components_changed();
        result
    }

    /// Switches to a staged sidecar update once the host has been idle for `timing.idle_ms`.
    pub fn poll_idle_switch(&self, now: Instant) -> bool {
        let updater = match self.updater() {
            Some(u) => u,
            None => return false,
        };
        let has_staged = updater.lock().expect("updater").staged().is_some();
        let current_ver = updater
            .lock()
            .expect("updater")
            .current()
            .map(|c| c.version);
        if self.is_busy() {
            if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
                live.last_active = now;
            }
            return false;
        }
        let idle_elapsed = {
            let inner = self.state.inner.lock().expect("features");
            let Some(ref live) = inner.live else {
                return false;
            };
            let version_changed =
                live.host.is_some() && current_ver.as_deref() != Some(live.host_version.as_str());
            if !has_staged && !version_changed {
                return false;
            }
            now.saturating_duration_since(live.last_active)
                >= Duration::from_millis(self.state.ports.timing.idle_ms)
        };
        if !idle_elapsed {
            return false;
        }
        if has_staged {
            updater.lock().expect("updater").switch_to_staged();
        }
        self.replace_host();
        if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
            live.poll_needed = false;
        }
        self.emit_components_changed();
        true
    }

    /// Ends every agent, so each gives back what it was lent, then the sidecar. Call it when the app quits.
    pub fn close(&self) {
        let live = self.state.inner.lock().expect("features").live.take();
        let Some(live) = live else {
            return;
        };
        if let Some(agents) = live.agents {
            agents.kill_all();
        }
        if let Some(host) = live.host {
            host.shutdown();
        }
    }

    pub fn replace_host(&self) {
        let old = {
            let mut inner = self.state.inner.lock().expect("features");
            inner.live.as_mut().map(|l| {
                l.host_ready = false;
                l.host_version.clear();
                (l.host.take(), l.agents.take())
            })
        };
        if let Some((Some(host), _agents)) = old {
            host.shutdown();
        }
    }

    /// Marks the active sidecar version as failed (e.g. handshake failure or repeated crashes),
    /// rolling back to the previous version if one exists.
    pub fn report_sidecar_failure(&self, version: &str, reason: &str) -> bool {
        let Some(updater) = self.updater() else {
            return false;
        };
        let (can_rollback, to_ver) = {
            let mut u = updater.lock().expect("updater");
            let matches_current = u.current().is_some_and(|c| c.version == version);
            if !matches_current || u.previous().is_empty() {
                return false;
            }
            u.reject(version);
            let to = u.current().map(|c| c.version).unwrap_or_default();
            (true, to)
        };
        if !can_rollback {
            return false;
        }
        self.replace_host();
        updater
            .lock()
            .expect("updater")
            .set_rollback(Some(SidecarRollback {
                version: version.to_owned(),
                to: to_ver,
                reason: reason.to_owned(),
                report_sent: false,
            }));
        let cbs = self
            .state
            .inner
            .lock()
            .expect("features")
            .on_rolled_back
            .clone();
        for cb in cbs {
            cb(version, reason);
        }
        self.emit_components_changed();
        true
    }

    /// Records that a crash report about the last rollback was sent, for its notice.
    pub fn mark_rollback_reported(&self) {
        let Some(updater) = self.updater() else {
            return;
        };
        {
            let mut updater = updater.lock().expect("updater");
            let Some(mut rollback) = updater.rollback().cloned() else {
                return;
            };
            rollback.report_sent = true;
            updater.set_rollback(Some(rollback));
        }
        self.emit_components_changed();
    }

    pub fn agent_sessions(&self, agent: &str) -> usize {
        self.state
            .inner
            .lock()
            .expect("features")
            .live
            .as_ref()
            .and_then(|l| l.agents.as_ref())
            .map_or(0, |b| b.running_for(agent))
    }

    pub fn parse_custom_agent_specs(&self) -> Vec<AcpAgent> {
        let rows = self
            .state
            .settings
            .lock()
            .expect("settings")
            .list(setting_ids::AI_AGENTS_CUSTOM);
        let mut out = Vec::new();
        for row in rows {
            let Ok(v) = serde_json::from_str::<Value>(&row) else {
                continue;
            };
            let id = v.get("id").and_then(Value::as_str).unwrap_or("");
            let command = v.get("command").and_then(Value::as_str).unwrap_or("");
            if !is_safe_custom_agent_id(id) || command.is_empty() {
                continue;
            }
            out.push(AcpAgent {
                id: id.to_owned(),
                name: v
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                command: command.to_owned(),
                arguments: v
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                program: String::new(),
            });
        }
        out
    }

    pub fn custom_agents(&self) -> Vec<AcpAgent> {
        self.ensure_agent_cache();
        self.state
            .inner
            .lock()
            .expect("features")
            .cache
            .custom
            .clone()
    }

    /// Adds `agent`, or replaces the one with its id in place.
    pub fn save_custom_agent(&self, agent: &AcpAgent) {
        let row = json!({
            "id": agent.id,
            "name": agent.name,
            "command": agent.command,
            "arguments": agent.arguments,
        })
        .to_string();
        self.change_custom_agents(|rows| match custom_agent_at(rows, &agent.id) {
            Some(at) => rows[at] = row,
            None => rows.push(row),
        });
    }

    pub fn remove_custom_agent(&self, id: &str) {
        self.change_custom_agents(|rows| {
            if let Some(at) = custom_agent_at(rows, id) {
                rows.remove(at);
            }
        });
    }

    fn change_custom_agents(&self, change: impl FnOnce(&mut Vec<String>)) {
        let mut settings = self.state.settings.lock().expect("settings");
        let mut rows = settings.list(setting_ids::AI_AGENTS_CUSTOM);
        change(&mut rows);
        let _ = settings.set(setting_ids::AI_AGENTS_CUSTOM, rows);
        drop(settings);
        self.sync_setting(setting_ids::AI_AGENTS_CUSTOM);
    }

    pub fn acp_agents(&self) -> Vec<AcpAgent> {
        self.ensure_agent_cache();
        self.state.inner.lock().expect("features").cache.acp.clone()
    }

    pub fn agent_found(&self, agent: &str) -> bool {
        let Some(ref on_path) = self.state.ports.agent_on_path else {
            return false;
        };
        self.ensure_agent_cache();
        {
            let inner = self.state.inner.lock().expect("features");
            if let Some(&cached) = inner.cache.found.get(agent) {
                return cached;
            }
            if inner.catalog.is_some() {
                return false;
            }
        }
        let found = on_path(agent);
        self.state
            .inner
            .lock()
            .expect("features")
            .cache
            .found
            .insert(agent.to_owned(), found);
        found
    }

    pub fn refresh_agents(&self) {
        if self.search_catalog() {
            return;
        }
        self.rebuild_agent_cache();
        self.sync_acp_agents();
        self.emit_agents_changed();
    }

    /// Drops the agents whose program is inside a Project folder that is now open, and offers them
    /// again once it's closed.
    pub fn projects_changed(&self) {
        let offered = self.acp_agents();
        self.rebuild_agent_cache();
        if self.acp_agents() != offered {
            self.sync_acp_agents();
            self.emit_agents_changed();
        }
    }

    pub fn acp_refusal(&self, program: &str) -> String {
        if program.is_empty() {
            return String::new();
        }
        let roots = self
            .state
            .inner
            .lock()
            .expect("features")
            .project_roots
            .as_ref()
            .map(|f| f())
            .unwrap_or_default();
        if is_inside(program, &roots) {
            return "Custom agent executable is inside an open Project folder.".to_owned();
        }
        String::new()
    }

    /// Returns a refusal reason if `agent` cannot be offered on this machine (e.g. missing file
    /// sandboxing or tools channel); Claude remains offered even when Codex/ACP are refused.
    pub fn agent_refusal(&self, agent: &str) -> String {
        if agent == "claude" {
            return String::new();
        }
        let problem = self.file_sandbox_problem();
        if problem.is_empty() {
            self.tools_channel_problem()
        } else {
            problem
        }
    }

    /// Why `agent` isn't offered: `sandbox`, `channel`, or empty when it is.
    pub fn agent_refusal_kind(&self, agent: &str) -> &'static str {
        if agent == "claude" {
            ""
        } else if !self.file_sandbox_problem().is_empty() {
            "sandbox"
        } else if !self.tools_channel_problem().is_empty() {
            "channel"
        } else {
            ""
        }
    }

    /// As [`Self::agent_refusal_kind`] for a custom agent's program, with `project` for one inside
    /// an open Project.
    pub fn program_refusal_kind(&self, program: &str) -> &'static str {
        match self.agent_refusal_kind("acp:custom") {
            "" if !self.acp_refusal(program).is_empty() => "project",
            kind => kind,
        }
    }

    pub fn runs_with_low_rights(&self, agent: &str) -> bool {
        agent != "claude" && self.state.ports.low_rights
    }

    fn file_sandbox_problem(&self) -> String {
        let Some(missing) = &self.state.ports.file_sandbox_missing else {
            return String::new();
        };
        let mut inner = self.state.inner.lock().expect("features");
        let problem = &mut inner.cache.file_sandbox_problem;
        problem.get_or_insert_with(|| missing().join(", ")).clone()
    }

    fn tools_channel_problem(&self) -> String {
        let Some(problem_of) = &self.state.ports.tools_channel_problem else {
            return String::new();
        };
        let mut inner = self.state.inner.lock().expect("features");
        let problem = &mut inner.cache.tools_channel_problem;
        problem.get_or_insert_with(|| problem_of()).clone()
    }

    /// Google's sign-in for Antigravity, or `None` when it isn't installed or not offered.
    pub fn antigravity_sign_in(&self) -> Option<AntigravitySignIn<DynKeyStore>> {
        if !self.agent_refusal(ANTIGRAVITY_AGENT_ID).is_empty() {
            return None;
        }
        let mut agents = self.acp_agents().into_iter();
        let antigravity = agents.find(|agent| agent.id == ANTIGRAVITY_AGENT_ID)?;
        let spec = self.state.ports.acp_spec.as_ref()?(&antigravity, None)?;
        let lease = {
            let inner = self.state.inner.lock().expect("features");
            inner.live.as_ref()?.antigravity.clone()?
        };
        let launcher = self.state.ports.sandbox_launcher.clone();
        Some(AntigravitySignIn::new(spec, launcher, lease))
    }

    pub fn offered_agents(&self) -> Vec<String> {
        let mut out = Vec::new();
        for name in ["claude", "codex"] {
            if self.agent_found(name) && self.agent_refusal(name).is_empty() {
                out.push(name.to_owned());
            }
        }
        for acp in self.acp_agents() {
            let key = format!("acp:{}", acp.id);
            if self.agent_refusal(&key).is_empty() {
                out.push(key);
            }
        }
        out
    }

    fn ensure_agent_cache(&self) {
        let searched = {
            let inner = self.state.inner.lock().expect("features");
            if inner.cache.valid {
                return;
            }
            inner.cache.searched
        };
        if !searched {
            self.search_catalog();
        }
        self.rebuild_agent_cache();
    }

    /// Where `command` was found: in the catalogue, which searches in the background, or by `search`.
    fn found_program(&self, command: &str, search: impl FnOnce() -> Option<PathBuf>) -> String {
        {
            let inner = self.state.inner.lock().expect("features");
            if let Some(catalog) = &inner.catalog {
                return catalog.path(command);
            }
        }
        search().map_or_else(String::new, |program| {
            program.to_string_lossy().into_owned()
        })
    }

    fn rebuild_agent_cache(&self) {
        let custom = self.parse_custom_agent_specs();
        let mut acp = Vec::new();
        let mut refused_in_projects = BTreeSet::new();
        let mut found = HashMap::new();

        if let Some(ref on_path) = self.state.ports.agent_on_path {
            for name in ["claude", "codex"] {
                let program = self.found_program(name, || on_path(name).then(|| name.into()));
                let offered = !program.is_empty() && self.acp_refusal(&program).is_empty();
                found.insert(name.to_owned(), offered);
            }
        }
        if let Some(ref finder) = self.state.ports.acp_cli {
            let builtin = [
                (OPENCODE_AGENT_ID, "OpenCode", "opencode"),
                (ANTIGRAVITY_AGENT_ID, "Antigravity", "agy"),
            ]
            .map(|(id, name, command)| AcpAgent {
                id: id.to_owned(),
                name: name.to_owned(),
                command: command.to_owned(),
                ..AcpAgent::default()
            });
            for mut agent in builtin.into_iter().chain(custom.iter().cloned()) {
                agent.program = self.found_program(&agent.command, || finder(&agent.command));
                if agent.program.is_empty() {
                    continue;
                }
                if self.acp_refusal(&agent.program).is_empty() {
                    acp.push(agent);
                } else {
                    refused_in_projects.insert(agent.id);
                }
            }
        }

        let mut inner = self.state.inner.lock().expect("features");
        inner.cache.found = found;
        inner.cache.custom = custom;
        inner.cache.acp = acp;
        inner.cache.refused_in_projects = refused_in_projects;
        inner.cache.valid = true;
    }

    /// Searches for the agents' programs again in the background. `false` without a catalogue.
    fn search_catalog(&self) -> bool {
        let mut commands: Vec<String> = ["claude", "codex", "opencode", "agy"]
            .map(str::to_owned)
            .into();
        for custom in self.parse_custom_agent_specs() {
            if !commands.contains(&custom.command) {
                commands.push(custom.command);
            }
        }
        let state = Arc::downgrade(&self.state);
        let mut inner = self.state.inner.lock().expect("features");
        inner.cache.searched = true;
        let Some(catalog) = &inner.catalog else {
            return false;
        };
        catalog.refresh(commands, Vec::new(), move || {
            if let Some(state) = state.upgrade() {
                let features = Self { state };
                features.rebuild_agent_cache();
                features.sync_acp_agents();
                features.emit_agents_changed();
            }
        });
        true
    }

    fn sync_acp_agents(&self) {
        let Some(ref spec_builder) = self.state.ports.acp_spec else {
            return;
        };
        let acp_list = self.acp_agents();
        let (broker, antigravity, prev) = {
            let mut inner = self.state.inner.lock().expect("features");
            let Some(ref mut live) = inner.live else {
                return;
            };
            let Some(ref broker) = live.agents else {
                return;
            };
            (
                Arc::clone(broker),
                live.antigravity.clone(),
                std::mem::take(&mut live.acp_added),
            )
        };
        for name in prev {
            broker.unregister(&name);
        }
        let mut added = Vec::new();
        for agent in acp_list {
            let lease = (agent.id == ANTIGRAVITY_AGENT_ID)
                .then(|| antigravity.clone())
                .flatten();
            if let Some(spec) = spec_builder(&agent, lease) {
                let key = format!("acp:{}", agent.id);
                broker.register(&key, spec);
                added.push(key);
            }
        }
        if let Some(ref mut live) = self.state.inner.lock().expect("features").live {
            live.acp_added = added;
        }
    }

    /// Notifies listeners that sidecar component state or update activity changed.
    pub fn emit_components_changed(&self) {
        let cbs = self
            .state
            .inner
            .lock()
            .expect("features")
            .on_components_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_mcp_servers_changed(&self) {
        let cbs = self
            .state
            .inner
            .lock()
            .expect("features")
            .on_mcp_servers_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }

    fn emit_agents_changed(&self) {
        let cbs = self
            .state
            .inner
            .lock()
            .expect("features")
            .on_agents_changed
            .clone();
        for cb in cbs {
            cb();
        }
    }
}

/// Manages HikariSub's own MCP server lifecycle behind `ai.off`, `ai.mcp.server`, `ai.mcp.http`,
/// and `ai.mcp.skills`.
pub struct AiMcp {
    settings: Arc<Mutex<AiSettingsStore>>,
    ai: AiFeatures,
    endpoint_file: Option<PathBuf>,
    project: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    program: PathBuf,
    state: Arc<Mutex<AiMcpInner>>,
    busy_source: u64,
}

struct AiMcpInner {
    endpoint: McpEndpoint,
    server: Option<Arc<McpServer>>,
    held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiMcpSetup {
    pub claude_code: String,
    pub codex: String,
    pub json: String,
    pub port: u16,
}

fn toml_quote(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

impl AiMcp {
    pub fn new(
        settings: Arc<Mutex<AiSettingsStore>>,
        ai: AiFeatures,
        endpoint_file: Option<PathBuf>,
        project: Option<Arc<dyn Fn() -> String + Send + Sync>>,
        held: bool,
    ) -> Self {
        let mut endpoint = endpoint_file
            .as_deref()
            .and_then(read_mcp_endpoint)
            .unwrap_or_default();
        if endpoint.token.is_empty() {
            endpoint.token = new_mcp_token();
        }
        let program = std::env::var_os("APPIMAGE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok())
            .unwrap_or_else(|| PathBuf::from("hikarisub"));

        let state = Arc::new(Mutex::new(AiMcpInner {
            endpoint,
            server: None,
            held,
        }));
        let state_busy = Arc::downgrade(&state);
        let busy_source = ai.add_busy_source(Arc::new(move || {
            state_busy.upgrade().is_some_and(|s| {
                s.lock()
                    .expect("mcp")
                    .server
                    .as_ref()
                    .is_some_and(|srv| srv.connections() > 0)
            })
        }));
        let mcp = Self {
            settings,
            ai,
            endpoint_file,
            project,
            program,
            state,
            busy_source,
        };
        mcp.apply();
        mcp
    }

    pub fn start(&self) {
        let was_held = {
            let mut inner = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut inner.held, false)
        };
        if was_held {
            self.apply();
        }
    }

    /// Re-evaluates MCP server state when an `ai.off` / `ai.mcp.*` setting changes.
    pub fn sync_setting(&self, id: &str) {
        if matches!(
            id,
            setting_ids::AI_OFF | setting_ids::AI_MCP_SERVER | setting_ids::AI_MCP_HTTP
        ) {
            self.apply();
        }
    }

    pub fn apply(&self) {
        let (held, ai_on, server_on, http_on) = {
            let inner = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let s = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
            (
                inner.held,
                self.ai.on(),
                s.boolean(setting_ids::AI_MCP_SERVER),
                s.boolean(setting_ids::AI_MCP_HTTP),
            )
        };
        if held {
            return;
        }
        if !ai_on || !server_on {
            let mut inner = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if inner.server.is_none() {
                return;
            }
            inner.server = None;
            inner.endpoint.socket.clear();
            let ep = inner.endpoint.clone();
            drop(inner);
            self.save(&ep);
            return;
        }

        let ep_to_save = {
            let mut inner = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if inner.server.is_none() {
                let ai_weak = Arc::downgrade(&self.ai.state);
                let srv = Arc::new(McpServer::new(
                    Arc::new(move || {
                        ai_weak
                            .upgrade()
                            .and_then(|state| AiFeatures { state }.sidecar_for_mcp())
                    }),
                    inner.endpoint.token.clone(),
                ));
                let Ok(sock) = srv.listen_local() else {
                    return;
                };
                inner.endpoint.socket = sock;
                let settings_c = Arc::clone(&self.settings);
                let project_c = self.project.clone();
                srv.set_skills(Arc::new(move || {
                    if !settings_c
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .boolean(setting_ids::AI_MCP_SKILLS)
                    {
                        return None;
                    }
                    Some(project_c.as_ref().map(|f| f()).unwrap_or_default())
                }));
                inner.server = Some(srv);
            }
            let Some(srv) = inner.server.as_ref() else {
                return;
            };
            if http_on && srv.http_port() == 0 {
                let preferred = inner.endpoint.port;
                let port = (preferred != 0)
                    .then(|| srv.listen_http(preferred).ok())
                    .flatten()
                    .or_else(|| srv.listen_http(0).ok());
                if let Some(p) = port {
                    inner.endpoint.port = p;
                }
            } else if !http_on {
                srv.close_http();
            }
            inner.endpoint.clone()
        };
        self.save(&ep_to_save);
    }

    pub fn server(&self) -> Option<Arc<McpServer>> {
        self.state.lock().expect("mcp").server.clone()
    }

    pub fn endpoint(&self) -> McpEndpoint {
        self.state.lock().expect("mcp").endpoint.clone()
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn claude_code_setup(&self) -> String {
        format!(
            "claude mcp add hikari -- \"{}\" --mcp",
            self.program.display()
        )
    }

    pub fn codex_setup(&self) -> String {
        format!(
            "[mcp_servers.hikari]\ncommand = {}\nargs = [\"--mcp\"]\n",
            toml_quote(&self.program.to_string_lossy())
        )
    }

    pub fn http_setup(&self) -> String {
        let inner = self.state.lock().expect("mcp");
        let port = inner.server.as_ref().map_or(0, |s| s.http_port());
        if port == 0 {
            return String::new();
        }
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "hikari": {
                    "type": "http",
                    "url": format!("http://127.0.0.1:{port}/mcp"),
                    "headers": {
                        "Authorization": format!("Bearer {}", inner.endpoint.token),
                    }
                }
            }
        }))
        .unwrap_or_default()
    }

    pub fn setup(&self) -> AiMcpSetup {
        AiMcpSetup {
            claude_code: self.claude_code_setup(),
            codex: self.codex_setup(),
            json: self.http_setup(),
            port: self.state.lock().expect("mcp").endpoint.port,
        }
    }

    pub fn reset_token(&self) {
        let ep = {
            let mut inner = self.state.lock().expect("mcp");
            inner.endpoint.token = new_mcp_token();
            if let Some(ref srv) = inner.server {
                srv.set_token(inner.endpoint.token.clone());
            }
            inner.endpoint.clone()
        };
        self.save(&ep);
    }

    fn save(&self, ep: &McpEndpoint) {
        if let Some(ref file) = self.endpoint_file {
            let _ = write_mcp_endpoint(file, ep);
        }
    }
}

impl Drop for AiMcp {
    fn drop(&mut self) {
        self.ai.remove_busy_source(self.busy_source);
        let ep = {
            let mut inner = self.state.lock().expect("mcp");
            if inner.server.is_none() {
                return;
            }
            inner.server = None;
            inner.endpoint.socket.clear();
            inner.endpoint.clone()
        };
        self.save(&ep);
    }
}

/// Manages user-configured and plugin-provided external MCP servers and their keychain secrets.
pub struct AiMcpServers {
    settings: Arc<Mutex<AiSettingsStore>>,
    ai: AiFeatures,
    changing: Mutex<()>,
}

#[derive(Debug, Clone, Default)]
pub struct McpServerForm {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub command: String,
    pub url: String,
    pub environment: String,
    pub bearer: String,
    pub trusted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerRow {
    pub id: String,
    pub plugin: String,
    pub on: bool,
    pub name: String,
    pub transport: String,
    pub command: String,
    pub url: String,
    pub trusted: bool,
    pub approved: BTreeSet<String>,
    pub tools: Vec<McpToolRow>,
    pub status: Option<McpServerStatus>,
}

/// A tool a server listed, and whether calling it asks first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolRow {
    pub name: String,
    pub read_only: bool,
    pub always_asks: bool,
}

fn parse_env_lines(text: &str) -> Result<BTreeMap<String, String>, ()> {
    let mut env = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(());
        };
        let key = k.trim();
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || key.as_bytes()[0].is_ascii_digit()
        {
            return Err(());
        }
        env.insert(key.to_owned(), v.trim().to_owned());
    }
    Ok(env)
}

fn listed_tools<K: KeyStore + Send + 'static>(
    clients: &McpClients<K>,
    server: &str,
) -> Vec<McpToolRow> {
    let tools = clients.tools(server).into_iter();
    tools
        .map(|name| {
            let hints = clients.hints(server, &name).unwrap_or_default();
            McpToolRow {
                name,
                read_only: hints.read_only,
                always_asks: !hints.read_only && hints.destructive,
            }
        })
        .collect()
}

impl AiMcpServers {
    pub fn new(settings: Arc<Mutex<AiSettingsStore>>, ai: AiFeatures) -> Self {
        Self {
            settings,
            ai,
            changing: Mutex::new(()),
        }
    }

    pub fn servers(&self) -> Vec<McpServerRow> {
        let clients = self.ai.mcp_clients();
        let chosen = self.choices();
        let own = self.entries().into_iter().map(|server| (server, true));
        let from_plugins = self.ai.plugin_mcp_servers().into_iter().map(|mut server| {
            let choice = chosen.iter().find(|c| c.id == server.id);
            server.trusted = choice.is_some_and(|c| c.trusted);
            server.approved = choice.map(|c| c.approved.clone()).unwrap_or_default();
            (server, choice.is_some())
        });
        own.chain(from_plugins)
            .map(|(server, on)| {
                let clients = clients.as_deref();
                let command = if server.plugin.is_empty() && server.transport == McpTransport::Stdio
                {
                    joined_command(&server.command, &server.arguments)
                } else {
                    String::new()
                };
                McpServerRow {
                    tools: clients.map_or_else(Vec::new, |c| listed_tools(c, &server.id)),
                    status: clients.and_then(|c| c.status(&server.id)),
                    id: server.id,
                    plugin: server.plugin,
                    on,
                    name: server.name,
                    transport: server.transport.id().to_owned(),
                    command,
                    url: server.url,
                    trusted: server.trusted,
                    approved: server.approved,
                }
            })
            .collect()
    }

    /// Saves a server form; returns `Ok(server_id)` or `Err(field_name)` (`"name"`, `"command"`,
    /// `"url"`, `"environment"`, or `"keychain"`). Waits for the keychain when there are secrets.
    pub fn save(&self, form: McpServerForm) -> Result<String, &'static str> {
        let name = form.name.trim();
        if name.is_empty() {
            return Err("name");
        }
        let transport = if form.transport == "http" {
            "http"
        } else {
            "stdio"
        };
        let mut command = String::new();
        let mut arguments = Vec::new();
        let mut url_out = String::new();
        if transport == "stdio" {
            let parts = split_command(&form.command);
            if parts.is_empty() {
                return Err("command");
            }
            command = parts[0].clone();
            arguments = parts[1..].to_vec();
        } else {
            let trimmed = form.url.trim();
            let Ok(parsed) = url::Url::parse(trimmed) else {
                return Err("url");
            };
            if parsed.host_str().is_none()
                || (parsed.scheme() != "https" && parsed.scheme() != "http")
            {
                return Err("url");
            }
            url_out = trimmed.to_owned();
        }
        let env_map = parse_env_lines(&form.environment).map_err(|_| "environment")?;
        let bearer = form.bearer.trim();

        let servers = self.entries();
        let existing = servers.iter().find(|s| s.id == form.id);
        let mut entry = if let Some(existing) = existing {
            McpServerEntry {
                revision: existing.revision + 1,
                ..existing.clone()
            }
        } else {
            McpServerEntry {
                id: new_mcp_server_id(name, &servers),
                revision: 1,
                ..McpServerEntry::default()
            }
        };
        entry.name = name.to_owned();
        entry.transport = if transport == "http" {
            McpTransport::Http
        } else {
            McpTransport::Stdio
        };
        entry.command = command;
        entry.arguments = arguments;
        entry.url = url_out;
        entry.trusted = form.trusted;

        if !env_map.is_empty() || !bearer.is_empty() {
            let Some(keys) = self.ai.keys() else {
                return Err("keychain");
            };
            let secret_key = mcp_secret_entry(&entry.id);
            let mut k = keys.lock().expect("keys");
            let mut secrets = k
                .read(&secret_key)
                .ok()
                .map(|s| McpSecrets::from_json(&s))
                .unwrap_or_default();
            if !env_map.is_empty() {
                secrets.environment = env_map;
            }
            if !bearer.is_empty() {
                secrets.bearer = bearer.to_owned();
            }
            k.write(&secret_key, &secrets.to_json())
                .map_err(|_| "keychain")?;
        }

        let id = entry.id.clone();
        self.change_servers(|servers| match servers.iter_mut().find(|s| s.id == id) {
            Some(saved) => *saved = entry,
            None => servers.push(entry),
        });
        Ok(id)
    }

    /// Removes a server and its secrets. Waits for the keychain.
    pub fn remove(&self, id: &str) {
        self.change_servers(|servers| servers.retain(|s| s.id != id));
        if let Some(keys) = self.ai.keys() {
            let _ = keys.lock().expect("keys").remove(&mcp_secret_entry(id));
        }
    }

    pub fn set_on(&self, id: &str, on: bool) {
        let available = self.ai.plugin_mcp_servers();
        let server = available.into_iter().find(|s| s.id == id);
        self.change_choices(|chosen| {
            chosen.retain(|c| c.id != id);
            if let Some(server) = server.filter(|_| on) {
                chosen.push(McpServerEntry {
                    id: server.id,
                    plugin: server.plugin,
                    ..McpServerEntry::default()
                });
            }
        });
    }

    pub fn set_trusted(&self, id: &str, trusted: bool) {
        self.change_server(id, |server| server.trusted = trusted);
    }

    pub fn set_approved(&self, id: &str, tool: &str, approved: bool) {
        self.change_server(id, |server| {
            if approved {
                server.approved.insert(tool.to_owned());
            } else {
                server.approved.remove(tool);
            }
        });
    }

    fn change_server(&self, id: &str, change: impl FnOnce(&mut McpServerEntry)) {
        let in_plugin = self.ai.plugin_mcp_servers().iter().any(|p| p.id == id);
        let change = |servers: &mut Vec<McpServerEntry>| {
            if let Some(server) = servers.iter_mut().find(|s| s.id == id) {
                change(server);
            }
        };
        if in_plugin {
            self.change_choices(change);
        } else {
            self.change_servers(change);
        }
    }

    fn change_servers(&self, change: impl FnOnce(&mut Vec<McpServerEntry>)) {
        let changing = self.changing.lock().expect("mcp servers");
        let mut servers = self.entries();
        let before = servers.clone();
        change(&mut servers);
        if servers != before {
            self.store(&servers);
        }
        drop(changing);
    }

    fn change_choices(&self, change: impl FnOnce(&mut Vec<McpServerEntry>)) {
        let changing = self.changing.lock().expect("mcp servers");
        let mut chosen = self.choices();
        let before = chosen.clone();
        change(&mut chosen);
        if chosen != before {
            self.store_choices(&chosen);
        }
        drop(changing);
    }

    fn entries(&self) -> Vec<McpServerEntry> {
        mcp_servers_from_settings(&self.settings.lock().expect("settings"))
    }

    fn store(&self, servers: &[McpServerEntry]) {
        let rows: Vec<String> = servers
            .iter()
            .map(|s| serde_json::to_string(&s.to_json()).unwrap_or_default())
            .collect();
        let _ = self
            .settings
            .lock()
            .expect("settings")
            .set(setting_ids::AI_MCP_SERVERS, rows);
        self.ai.sync_setting(setting_ids::AI_MCP_SERVERS);
    }

    fn choices(&self) -> Vec<McpServerEntry> {
        plugin_mcp_choices(
            &self
                .settings
                .lock()
                .expect("settings")
                .list(setting_ids::AI_MCP_PLUGIN_SERVERS),
        )
    }

    fn store_choices(&self, chosen: &[McpServerEntry]) {
        let rows: Vec<String> = chosen.iter().map(plugin_mcp_choice_row).collect();
        let _ = self
            .settings
            .lock()
            .expect("settings")
            .set(setting_ids::AI_MCP_PLUGIN_SERVERS, rows);
        self.ai.sync_setting(setting_ids::AI_MCP_PLUGIN_SERVERS);
    }
}

/// Helper forwarding [`KeyStore`] to a shared `Arc<Mutex<DynKeyStore>>`.
pub struct SharedKeyStore(pub Arc<Mutex<DynKeyStore>>);

impl KeyStore for SharedKeyStore {
    fn read(&mut self, provider_id: &str) -> Result<String, KeyError> {
        self.0.lock().expect("keys").read(provider_id)
    }

    fn write(&mut self, provider_id: &str, secret: &str) -> Result<(), KeyError> {
        self.0.lock().expect("keys").write(provider_id, secret)
    }

    fn remove(&mut self, provider_id: &str) -> Result<(), KeyError> {
        self.0.lock().expect("keys").remove(provider_id)
    }
}

struct NullKeyStore;

impl KeyStore for NullKeyStore {
    fn read(&mut self, _provider_id: &str) -> Result<String, KeyError> {
        Err(KeyError::Unavailable)
    }
    fn write(&mut self, _provider_id: &str, _secret: &str) -> Result<(), KeyError> {
        Err(KeyError::Unavailable)
    }
    fn remove(&mut self, _provider_id: &str) -> Result<(), KeyError> {
        Err(KeyError::Unavailable)
    }
}

struct NullConfigStore;

impl ConfigStore for NullConfigStore {
    fn load(&self) -> Config {
        Config::default()
    }
    fn save(&mut self, _config: &Config) -> bool {
        false
    }
}

/// Runs an official agent CLI update command and returns `(outcome, version, last_line)`.
pub fn update_agent_cli(
    install: &AgentInstall,
    current_path: &Path,
    current_version: &str,
    cancel: &Arc<AtomicBool>,
) -> (AgentUpdateOutcome, String, String) {
    let handle = start_agent_update(
        install.clone(),
        current_path.to_string_lossy().into_owned(),
        current_version.to_owned(),
        UPDATE_TIMEOUT_MS,
        Arc::clone(cancel),
    );
    let res = handle.wait();
    (res.outcome, res.version, res.last_line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_settings::MemoryStorage;

    #[test]
    fn settings_store_write_hook_and_apply_external_prevent_echoes() {
        type WriteLog = Vec<(&'static str, Option<SettingValue>)>;
        let mut store = AiSettingsStore::new(MemoryStorage::default());
        let recorded: Arc<Mutex<WriteLog>> = Arc::new(Mutex::new(Vec::new()));
        let rec_hook = Arc::clone(&recorded);
        store.set_write_hook(Some(Arc::new(move |id, value| {
            rec_hook
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((id, value));
        })));

        assert!(store.apply_external(setting_ids::AI_OFF, Some(SettingValue::Bool(true))));
        assert!(!store.apply_external(setting_ids::AI_OFF, Some(SettingValue::Bool(true))));
        assert!(store.boolean(setting_ids::AI_OFF));
        assert!(store.is_set(setting_ids::AI_OFF));
        assert!(recorded.lock().unwrap().is_empty());

        store.set(setting_ids::AI_PROMPT_CACHING, false).unwrap();
        assert_eq!(
            *recorded.lock().unwrap(),
            vec![(
                setting_ids::AI_PROMPT_CACHING,
                Some(SettingValue::Bool(false))
            )]
        );
        assert!(!store.apply_external(
            setting_ids::AI_PROMPT_CACHING,
            Some(SettingValue::Bool(false)),
        ));

        store.reset(setting_ids::AI_PROMPT_CACHING);
        assert_eq!(
            recorded.lock().unwrap().last(),
            Some(&(setting_ids::AI_PROMPT_CACHING, None))
        );
        assert!(!store.is_set(setting_ids::AI_PROMPT_CACHING));
        assert!(!store.apply_external(setting_ids::AI_PROMPT_CACHING, None));
    }

    #[test]
    fn ai_mcp_sync_setting_starts_and_stops_on_ai_off_and_server_toggle() {
        let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
        settings
            .lock()
            .unwrap()
            .set(setting_ids::AI_OFF, false)
            .unwrap();
        let features = AiFeatures::new(Arc::clone(&settings), AiFeaturePorts::default());
        let mcp = AiMcp::new(Arc::clone(&settings), features.clone(), None, None, false);
        assert!(mcp.server().is_none());

        settings
            .lock()
            .unwrap()
            .set(setting_ids::AI_MCP_SERVER, true)
            .unwrap();
        mcp.sync_setting(setting_ids::AI_MCP_SERVER);
        assert!(mcp.server().is_some());

        settings
            .lock()
            .unwrap()
            .set(setting_ids::AI_OFF, true)
            .unwrap();
        features.sync_setting(setting_ids::AI_OFF);
        mcp.sync_setting(setting_ids::AI_OFF);
        assert!(mcp.server().is_none());
    }

    #[test]
    fn lost_verdict_rolls_back_on_early_loss_or_two_crashes_in_window() {
        let base = Instant::now();
        let window = Duration::from_secs(10 * 60);
        struct Case {
            label: &'static str,
            ready: bool,
            prior_secs: &'static [u64],
            now_secs: u64,
            expected: Option<&'static str>,
            expected_len: usize,
        }
        let cases = [
            Case {
                label: "not ready",
                ready: false,
                prior_secs: &[],
                now_secs: 0,
                expected: Some("initialize"),
                expected_len: 0,
            },
            Case {
                label: "first loss when ready",
                ready: true,
                prior_secs: &[],
                now_secs: 0,
                expected: None,
                expected_len: 1,
            },
            Case {
                label: "second loss within window",
                ready: true,
                prior_secs: &[0],
                now_secs: 5 * 60,
                expected: Some("crashed"),
                expected_len: 2,
            },
            Case {
                label: "second loss outside window drops old",
                ready: true,
                prior_secs: &[0],
                now_secs: 11 * 60,
                expected: None,
                expected_len: 1,
            },
        ];

        for Case {
            label,
            ready,
            prior_secs,
            now_secs,
            expected,
            expected_len,
        } in cases
        {
            let mut crashes: VecDeque<Instant> = prior_secs
                .iter()
                .map(|&s| base + Duration::from_secs(s))
                .collect();
            let now = base + Duration::from_secs(now_secs);
            let got = lost_verdict(ready, &mut crashes, now, window);
            assert_eq!(got, expected, "{label}");
            assert_eq!(crashes.len(), expected_len, "{label}: remaining crashes");
            if expected_len > 0 {
                assert_eq!(crashes.back(), Some(&now), "{label}: latest crash recorded");
            }
        }
    }

    #[test]
    fn component_snapshot_and_dismiss_return_immediately_while_updater_is_locked() {
        use crate::updater::{ChannelTransport, ChannelVerifier, FetchOutcome, SidecarCompat};
        use std::sync::Barrier;

        struct NoopTransport;
        impl ChannelTransport for NoopTransport {
            fn fetch(&self, _: &str, _: Option<&str>, _: u64) -> Result<FetchOutcome, String> {
                Err("unused".to_owned())
            }
        }
        struct NoopVerifier;
        impl ChannelVerifier for NoopVerifier {
            fn verify_manifest(&self, _: &[u8], _: &[u8], _: &str) -> Result<(), String> {
                Ok(())
            }
        }

        let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
        settings
            .lock()
            .unwrap()
            .set(setting_ids::AI_OFF, false)
            .unwrap();

        let no_updater = AiFeatures::new(
            Arc::clone(&settings),
            AiFeaturePorts {
                auto_update_off_by_policy: Some(Arc::new(|| true)),
                ..AiFeaturePorts::default()
            },
        );
        let absent = no_updater.component_snapshot().expect("no updater");
        assert!(!absent.present);
        assert!(absent.policy_off);
        assert!(!no_updater.dismiss_rollback());

        let root = std::env::temp_dir().join(format!(
            "hikari-ai-component-snapshot-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let updater_root = root.clone();
        let features = AiFeatures::new(
            Arc::clone(&settings),
            AiFeaturePorts {
                sidecar_updater: Some(Arc::new(move || {
                    AiSidecarUpdater::new(
                        updater_root.clone(),
                        SidecarCompat {
                            protocol: 1,
                            api_version: 1,
                        },
                        Arc::new(NoopTransport),
                        Arc::new(NoopVerifier),
                    )
                })),
                ..AiFeaturePorts::default()
            },
        );
        let changed = Arc::new(AtomicU64::new(0));
        let changed_cb = Arc::clone(&changed);
        features.on_components_changed(Arc::new(move || {
            changed_cb.fetch_add(1, Ordering::Relaxed);
        }));

        let initial = features.component_snapshot().expect("unlocked snapshot");
        assert!(initial.present);
        assert!(!initial.installed);

        let updater = features.updater().expect("updater");
        let locked = Barrier::new(2);
        let release = Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                let _guard = updater.lock().unwrap();
                locked.wait();
                release.wait();
            });
            locked.wait();
            assert!(features.component_snapshot().is_none());
            assert!(!features.dismiss_rollback());
            release.wait();
        });

        assert!(features.component_snapshot().is_some());
        assert!(features.dismiss_rollback());
        assert_eq!(changed.load(Ordering::Relaxed), 1);

        features.request_check();
        features.request_update();
        assert_eq!(changed.load(Ordering::Relaxed), 3);
        assert!(features.take_check_request());
        assert!(!features.take_check_request());
        assert!(features.take_update_request());
        assert!(!features.take_update_request());

        let activity = features.component_activity();
        assert!(activity.begin(ComponentJob::Update));
        assert!(activity.is_busy());
        assert_eq!(activity.job(), Some(ComponentJob::Update));
        assert!(!activity.begin(ComponentJob::Check));
        activity.set_progress(42, 100);
        assert_eq!(activity.progress(), (42, 100));
        activity.finish(&Err::<Option<String>, _>(SidecarDownloadError::NoAsset));
        assert!(!activity.is_busy());
        assert_eq!(activity.job(), None);
        assert_eq!(activity.progress(), (0, 0));
        assert_eq!(activity.last_error(), Some(SidecarDownloadError::NoAsset));
        assert_eq!(activity.last_error_id(), Some("downloadManifest"));

        assert!(activity.begin(ComponentJob::Check));
        assert!(activity.last_error().is_none());
        activity.finish(&Ok::<Option<String>, _>(None));
        assert!(!activity.is_busy());
        assert!(activity.last_error().is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn component_activity_finish_semantics() {
        struct Case {
            label: &'static str,
            job: ComponentJob,
            cancel: bool,
            outcome: Result<(), SidecarDownloadError>,
            expected_last_error: Option<SidecarDownloadError>,
            expected_install_error: Option<SidecarDownloadError>,
        }
        let cases = [
            Case {
                label: "failed install sets install_error only",
                job: ComponentJob::Install,
                cancel: false,
                outcome: Err(SidecarDownloadError::Network),
                expected_last_error: None,
                expected_install_error: Some(SidecarDownloadError::Network),
            },
            Case {
                label: "cancelled install leaves no error",
                job: ComponentJob::Install,
                cancel: true,
                outcome: Err(SidecarDownloadError::Network),
                expected_last_error: None,
                expected_install_error: None,
            },
            Case {
                label: "cancelled update leaves no last_error",
                job: ComponentJob::Update,
                cancel: true,
                outcome: Err(SidecarDownloadError::Network),
                expected_last_error: None,
                expected_install_error: None,
            },
            Case {
                label: "failed describe leaves no error",
                job: ComponentJob::Describe,
                cancel: false,
                outcome: Err(SidecarDownloadError::NoAsset),
                expected_last_error: None,
                expected_install_error: None,
            },
            Case {
                label: "cancelled staging check leaves no last_error",
                job: ComponentJob::Check,
                cancel: true,
                outcome: Err(SidecarDownloadError::Network),
                expected_last_error: None,
                expected_install_error: None,
            },
        ];

        for case in cases {
            let activity = ComponentActivity::default();
            assert!(activity.begin(case.job), "{}", case.label);
            assert_eq!(activity.job(), Some(case.job), "{}", case.label);
            if case.cancel {
                activity.request_cancel();
            }
            assert_eq!(activity.cancel_requested(), case.cancel, "{}", case.label);
            activity.finish(&case.outcome);
            assert!(!activity.is_busy(), "{}", case.label);
            assert_eq!(activity.job(), None, "{}", case.label);
            assert!(!activity.cancel_requested(), "{}", case.label);
            assert_eq!(
                activity.last_error(),
                case.expected_last_error,
                "{}",
                case.label
            );
            assert_eq!(
                activity.install_error(),
                case.expected_install_error,
                "{}",
                case.label
            );
            assert_eq!(
                activity.install_error_id(),
                case.expected_install_error
                    .map(crate::settings_controller::download_error_id),
                "{}",
                case.label
            );
        }
    }
}
