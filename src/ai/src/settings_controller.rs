use crate::features::{AiFeatures, ComponentJob, DynKeyStore};
use crate::providers::{
    Config, ErrorKind, Model, Preset, Provider, SaveError, SearchService, error_kind_id,
    preset_from_id, preset_id, searches_natively, wire_id,
};
use crate::signin::{AiSignIn, openable};
use crate::updater::{AgentCompat as SidecarAgentCompat, SidecarDownloadError, SidecarRollback};
use antigravity::GoogleSignIn;
use external_agents::{AgentEntry, CustomProgram, new_agent_entries};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use url::Url;

mod antigravity;
mod codex;
mod external_agents;
mod provider_drafts;
mod roles;
mod search_keys;

pub use antigravity::AntigravityState;
pub use codex::CodexState;
pub use external_agents::{AgentRow, CustomAgentRow};
pub use search_keys::SearchWork;

pub fn what_is_sent_url() -> &'static str {
    "https://hikarisub.org/en/docs/help/what-is-sent#ai"
}

pub fn gemini_keys_url() -> &'static str {
    "https://aistudio.google.com/apikey"
}

pub fn open_router_keys_url() -> &'static str {
    "https://openrouter.ai/settings/keys"
}

pub fn whats_new_url() -> &'static str {
    "https://github.com/altqx/hikari/releases/tag/ai-channel"
}

pub fn search_keys_url(service: SearchService) -> &'static str {
    match service {
        SearchService::Exa => "https://dashboard.exa.ai/api-keys",
        SearchService::Tavily => "https://app.tavily.com/home",
        SearchService::Brave => "https://api-dashboard.search.brave.com/app/keys",
        SearchService::Firecrawl => "https://www.firecrawl.dev/app/api-keys",
    }
}

pub fn save_error_id(error: SaveError) -> &'static str {
    match error {
        SaveError::Key => "key",
        SaveError::KeychainUnavailable => "keychainUnavailable",
        SaveError::KeychainDenied => "keychainDenied",
        SaveError::KeychainNotPrivate => "keychainNotPrivate",
        SaveError::Config => "config",
    }
}

pub fn download_error_id(error: SidecarDownloadError) -> &'static str {
    match error {
        SidecarDownloadError::Manifest | SidecarDownloadError::NoAsset => "downloadManifest",
        SidecarDownloadError::Signature => "downloadSignature",
        SidecarDownloadError::Network => "downloadNetwork",
        SidecarDownloadError::Mismatch | SidecarDownloadError::Unpack => "downloadDamaged",
        SidecarDownloadError::Disk => "downloadDisk",
    }
}

fn fresh_id(config: &Config, preset: Preset) -> String {
    let base = preset_id(preset);
    if config.provider(base).is_none() {
        return base.to_owned();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if config.provider(&candidate).is_none() {
            return candidate;
        }
        n += 1;
    }
}

fn same_endpoint(a: &Provider, b: &Provider) -> bool {
    a.id == b.id && a.preset == b.preset && a.wire == b.wire && a.base_url == b.base_url
}

#[derive(Clone, Default)]
pub struct ProviderForm {
    pub id: String,
    pub preset: String,
    pub name: String,
    pub base_url: String,
    pub wire: String,
    pub key: String,
}

impl fmt::Debug for ProviderForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderForm")
            .field("id", &self.id)
            .field("preset", &self.preset)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderStatus {
    pub state: String,
    pub error: String,
    pub http_status: i32,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
    pub id: String,
    pub preset: String,
    pub name: String,
    pub base_url: String,
    pub wire: String,
    pub needs_key: bool,
    pub signed_in: bool,
    pub model_count: usize,
    pub searches_on_its_own: bool,
    pub status: ProviderStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftState {
    pub state: String,
    pub error: String,
    pub http_status: i32,
    pub detail: String,
    pub models: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadState {
    pub needed: bool,
    pub size: u64,
    pub received: u64,
    pub active: bool,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentsState {
    pub installed: bool,
    pub version: String,
    pub available: String,
    pub available_bytes: u64,
    pub newer_needs_app: bool,
    pub staged: String,
    pub state: String,
    pub error: String,
    pub auto_update_off_by_policy: bool,
    pub rollback: Option<SidecarRollback>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchState {
    pub service: String,
    pub has_key: bool,
    pub state: String,
    pub error: String,
    pub http_status: i32,
    pub can_add_anyway: bool,
    /// Goes up each time a typed key is saved.
    pub saved_keys: usize,
}

struct Probed {
    provider: Provider,
    typed_key: String,
    models: Vec<Model>,
}

type OpenUrlFn = Arc<dyn Fn(&Url) + Send + Sync>;
/// Called after a change; returns `false` once it no longer wants calls.
pub type ChangeListener = Arc<dyn Fn() -> bool + Send + Sync>;

const JOB_POLL: Duration = Duration::from_millis(50);
const REQUEST_WAIT: Duration = Duration::from_secs(60);

struct Inner {
    status: HashMap<String, ProviderStatus>,
    draft: DraftState,
    probed: Option<Probed>,
    draft_generation: u64,
    draft_installs: bool,
    component_missing: bool,
    component_state: String,
    component_error: String,
    codex: CodexState,
    codex_run: u64,
    google: GoogleSignIn,
    agents: BTreeMap<String, AgentEntry>,
    custom_programs: HashMap<String, CustomProgram>,
    search: SearchState,
    search_generation: u64,
    sign_in_page: Option<Url>,
    open_url: Option<OpenUrlFn>,
    running_sign_in: Option<Arc<AiSignIn<DynKeyStore>>>,
    agent_compat: BTreeMap<String, SidecarAgentCompat>,
    listeners: Vec<ChangeListener>,
}

/// Non-GUI controller powering Settings › AI: providers, roles, sidecar download/updates,
/// external agents, Codex/OpenRouter sign-in, and web-search keys.
#[derive(Clone)]
pub struct AiSettingsController {
    features: AiFeatures,
    inner: Arc<Mutex<Inner>>,
}

impl AiSettingsController {
    pub fn new(features: AiFeatures) -> Self {
        let ctrl = Self {
            features: features.clone(),
            inner: Arc::new(Mutex::new(Inner {
                status: HashMap::new(),
                draft: DraftState::default(),
                probed: None,
                draft_generation: 0,
                draft_installs: false,
                component_missing: false,
                component_state: String::new(),
                component_error: String::new(),
                codex: CodexState {
                    browser_available: true,
                    ..CodexState::default()
                },
                codex_run: 0,
                google: GoogleSignIn::default(),
                agents: new_agent_entries(),
                custom_programs: HashMap::new(),
                search: SearchState::default(),
                search_generation: 0,
                sign_in_page: None,
                open_url: None,
                running_sign_in: None,
                agent_compat: BTreeMap::new(),
                listeners: Vec::new(),
            })),
        };
        let weak_features = features.downgrade();
        let weak_inner = Arc::downgrade(&ctrl.inner);
        let alive = move || {
            Some(Self {
                features: weak_features.upgrade()?,
                inner: weak_inner.upgrade()?,
            })
        };
        let alive_components = alive.clone();
        let alive_mcp = alive.clone();
        features.on_mcp_servers_changed(Arc::new(move || {
            if let Some(ctrl) = alive_mcp() {
                ctrl.emit();
            }
        }));
        features.on_components_changed(Arc::new(move || {
            if let Some(ctrl) = alive_components() {
                ctrl.emit();
            }
        }));
        features.on_switched(Arc::new(move |on| {
            if let Some(ctrl) = alive() {
                ctrl.switched(on);
            }
        }));
        ctrl
    }

    fn switched(&self, on: bool) {
        self.cancel_sign_in();
        self.cancel_antigravity_sign_in();
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.codex = CodexState {
                browser_available: true,
                ..CodexState::default()
            };
            st.google.forget();
            st.status.clear();
            st.search = SearchState::default();
            st.search_generation += 1;
            st.draft_installs = false;
            st.component_missing = false;
        }
        self.begin_draft("");
        if !on {
            self.features.cancel_component();
        } else if self.component_needed() {
            self.features.request_install();
        }
    }

    /// Calls `listener` after every change, on any thread, until it returns `false`.
    pub fn on_changed(&self, listener: ChangeListener) {
        self.inner
            .lock()
            .expect("settings ctrl")
            .listeners
            .push(listener);
    }

    fn emit(&self) {
        let listeners = self.inner.lock().expect("settings ctrl").listeners.clone();
        let gone: Vec<_> = listeners.iter().filter(|listener| !listener()).collect();
        if !gone.is_empty() {
            self.inner
                .lock()
                .expect("settings ctrl")
                .listeners
                .retain(|kept| !gone.iter().any(|listener| Arc::ptr_eq(listener, kept)));
        }
    }

    pub fn set_open_url(&self, open: OpenUrlFn) {
        self.inner.lock().expect("settings ctrl").open_url = Some(open);
    }

    pub fn providers(&self) -> Vec<ProviderRow> {
        if !self.features.on() {
            return Vec::new();
        }
        let Some(provs) = self.features.providers() else {
            return Vec::new();
        };
        let cfg = provs.lock().expect("prov").config().clone();
        let st = self.inner.lock().expect("settings ctrl");
        cfg.providers
            .iter()
            .map(|p| ProviderRow {
                id: p.id.clone(),
                preset: preset_id(p.preset).to_owned(),
                name: p.name.clone(),
                base_url: p.base_url.clone(),
                wire: wire_id(p.wire).to_owned(),
                needs_key: p.needs_key,
                signed_in: p.signed_in,
                model_count: p.models.len(),
                searches_on_its_own: searches_natively(p),
                status: st.status.get(&p.id).cloned().unwrap_or_default(),
            })
            .collect()
    }

    pub fn lacks_key(&self, provider_id: &str) -> bool {
        let st = self.inner.lock().expect("settings ctrl");
        st.status.get(provider_id).is_some_and(|status| {
            status.state == "failed" && status.error == error_kind_id(ErrorKind::Key)
        })
    }

    pub fn form(&self, provider_id: &str) -> Option<ProviderForm> {
        let provs = self.features.providers()?;
        let cfg = provs.lock().expect("prov").config().clone();
        let p = cfg.provider(provider_id)?;
        Some(ProviderForm {
            id: p.id.clone(),
            preset: preset_id(p.preset).to_owned(),
            name: p.name.clone(),
            base_url: p.base_url.clone(),
            wire: wire_id(p.wire).to_owned(),
            key: String::new(),
        })
    }

    pub fn new_provider_id(&self, preset: &str) -> String {
        let Some(provs) = self.features.providers() else {
            return String::new();
        };
        let Some(kind) = preset_from_id(preset) else {
            return String::new();
        };
        fresh_id(provs.lock().expect("prov").config(), kind)
    }

    pub fn draft(&self) -> DraftState {
        self.inner.lock().expect("settings ctrl").draft.clone()
    }

    pub fn download(&self) -> DownloadState {
        let needed = self.component_needed();
        let activity = self.features.component_activity();
        let (received, total) = if activity.job() == Some(ComponentJob::Install) {
            activity.progress()
        } else {
            (0, 0)
        };
        DownloadState {
            needed,
            size: if total > 0 {
                total
            } else {
                activity.install_size()
            },
            received,
            active: self.features.installing(),
            error: activity.install_error_id().unwrap_or_default().to_owned(),
        }
    }

    /// Whether the AI component must be downloaded first. Never waits for a running download.
    pub fn component_needed(&self) -> bool {
        if !self.features.on() || self.features.ports().local_sidecar.is_some() {
            return false;
        }
        let snapshot = self.features.component_snapshot();
        let mut st = self.inner.lock().expect("settings ctrl");
        if let Some(snapshot) = snapshot {
            st.component_missing = snapshot.present && !snapshot.installed;
        }
        st.component_missing || self.features.installing()
    }

    /// Whether the AI component runs wholly confined, for the privacy text.
    pub fn sandboxed(&self) -> bool {
        self.features.sandboxed()
    }

    /// Installs the AI component if it is missing and blocks until that is done.
    pub fn install_component(&self) -> Result<(), String> {
        self.install_while(&|| true)
    }

    fn install_while(&self, wanted: &dyn Fn() -> bool) -> Result<(), String> {
        if !self.features.on() {
            return Err("off".to_owned());
        }
        if self.features.ports().local_sidecar.is_some() || self.features.updater().is_none() {
            return Ok(());
        }
        let activity = self.features.component_activity();
        let mut joined = false;
        loop {
            if !wanted() {
                return Err("cancelled".to_owned());
            }
            if activity.job() == Some(ComponentJob::Install) {
                joined = true;
            } else if self.features.runnable().is_some() {
                return Ok(());
            } else if !self.features.on() {
                return Err("off".to_owned());
            } else if joined {
                return Err(activity
                    .install_error_id()
                    .unwrap_or("cancelled")
                    .to_owned());
            } else if activity.begin(ComponentJob::Install) {
                break;
            }
            thread::sleep(JOB_POLL);
        }
        self.features.take_install_request();
        self.features.emit_components_changed();
        let result = self.features.install_component();
        let cancelled = activity.cancel_requested();
        activity.finish(&result);
        self.features.emit_components_changed();
        match result {
            Ok(_) => Ok(()),
            Err(_) if cancelled => Err("cancelled".to_owned()),
            Err(error) => Err(download_error_id(error).to_owned()),
        }
    }

    pub fn components(&self) -> ComponentsState {
        let st = self.inner.lock().expect("settings ctrl");
        let off_policy = self.features.auto_update_off_by_policy();
        if let Some(ref local) = self.features.ports().local_sidecar {
            return ComponentsState {
                installed: true,
                version: local.version.clone(),
                auto_update_off_by_policy: off_policy,
                ..ComponentsState::default()
            };
        }
        let Some(updater) = self.features.updater() else {
            return ComponentsState {
                auto_update_off_by_policy: off_policy,
                ..ComponentsState::default()
            };
        };
        let u = updater.lock().expect("updater");
        let cur = u.current();
        let staged = u.staged();
        ComponentsState {
            installed: cur.is_some(),
            version: cur.map(|c| c.version).unwrap_or_default(),
            available: u.available().to_owned(),
            available_bytes: u.available_bytes(),
            newer_needs_app: u.newer_needs_app(),
            staged: staged.map(|s| s.version).unwrap_or_default(),
            state: st.component_state.clone(),
            error: st.component_error.clone(),
            auto_update_off_by_policy: off_policy,
            rollback: u.rollback().cloned(),
        }
    }

    pub fn check_components(&self) -> Result<Option<String>, String> {
        self.features.request_check();
        Ok(None)
    }

    pub fn update_components(&self) -> Result<Option<String>, String> {
        self.features.request_update();
        Ok(None)
    }

    pub fn dismiss_component_notice(&self) {
        if let Some(updater) = self.features.updater() {
            updater.lock().expect("updater").set_rollback(None);
        }
    }

    pub fn open_sign_in_page(&self) -> Option<Url> {
        let (url, open_cb) = {
            let st = self.inner.lock().expect("settings ctrl");
            (st.sign_in_page.clone(), st.open_url.clone())
        };
        if let Some(ref u) = url
            && openable(u)
            && let Some(open) = open_cb
        {
            open(u);
        }
        url
    }

    pub fn cancel_sign_in(&self) {
        let running = {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.codex_run += 1;
            st.codex.state.clear();
            st.codex.user_code.clear();
            st.codex.error.clear();
            st.codex.host.clear();
            st.sign_in_page = None;
            if st.draft.state == "signingIn" {
                st.draft_generation += 1;
                st.draft = DraftState::default();
            }
            st.running_sign_in.take()
        };
        if let Some(sign_in) = running.or_else(|| self.features.sign_in()) {
            sign_in.cancel();
        }
        self.emit();
    }
}

/// Runs a sign-in flow asynchronously on a background thread so UI callers never block.
pub fn spawn_background<F: FnOnce() + Send + 'static>(f: F) -> thread::JoinHandle<()> {
    thread::spawn(f)
}

/// Formats a `Value` representation of [`AiSettingsController::providers`] for UI snapshots.
pub fn providers_json_snapshot(rows: &[ProviderRow]) -> Value {
    Value::Array(
        rows.iter()
            .map(|r| {
                json!({
                    "id": r.id,
                    "preset": r.preset,
                    "name": r.name,
                    "baseUrl": r.base_url,
                    "wire": r.wire,
                    "needsKey": r.needs_key,
                    "signedIn": r.signed_in,
                    "modelCount": r.model_count,
                    "searchesOnItsOwn": r.searches_on_its_own,
                    "state": r.status.state,
                    "error": r.status.error,
                    "httpStatus": r.status.http_status,
                    "detail": r.status.detail,
                })
            })
            .collect(),
    )
}

/// Convenience helper for converting a filesystem path string for display.
pub fn normalize_agent_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
