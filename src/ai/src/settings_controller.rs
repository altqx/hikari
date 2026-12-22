use crate::cli::{
    AgentBadge, AgentCli, AgentCompat as CliAgentCompat, AgentInstall, AgentInstallMethod,
    AgentUpdateOutcome, agent_badge,
};
use crate::features::AiFeatures;
use crate::providers::{
    Config, ErrorKind, Model, ModelRef, Preset, Provider, ROLES, Role, SaveError, SearchService,
    Wire, capabilities_of, error_kind_id, preset_from_id, preset_id, preset_provider, role_from_id,
    role_id, search_service_from_id, wire_from_id, wire_id,
};
use crate::signin::{SignInFailure, SignInFlow, SignInProgress, openable};
use crate::updater::{SidecarDownloadError, SidecarRollback};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use url::Url;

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

fn method_id(method: AgentInstallMethod) -> &'static str {
    match method {
        AgentInstallMethod::Native => "native",
        AgentInstallMethod::Npm => "npm",
        AgentInstallMethod::Pnpm => "pnpm",
        AgentInstallMethod::Bun => "bun",
        AgentInstallMethod::Yarn => "yarn",
        AgentInstallMethod::Volta => "volta",
        AgentInstallMethod::Homebrew => "homebrew",
        AgentInstallMethod::WinGet => "winget",
        AgentInstallMethod::Chocolatey => "chocolatey",
        AgentInstallMethod::Mise => "mise",
        AgentInstallMethod::Unknown => "unknown",
    }
}

fn badge_id(badge: AgentBadge) -> &'static str {
    match badge {
        AgentBadge::Current => "current",
        AgentBadge::UpdateAvailable => "update",
        AgentBadge::Unsupported => "unsupported",
        AgentBadge::KnownBroken => "broken",
        AgentBadge::Unknown => "",
    }
}

fn outcome_id(outcome: AgentUpdateOutcome) -> &'static str {
    match outcome {
        AgentUpdateOutcome::Updated => "updated",
        AgentUpdateOutcome::Unchanged => "unchanged",
        AgentUpdateOutcome::TimedOut => "timedOut",
        AgentUpdateOutcome::Cancelled => "cancelled",
        AgentUpdateOutcome::Failed => "failed",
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

fn model_value(provider_id: &str, model_id: &str) -> String {
    format!("{provider_id}\t{model_id}")
}

fn same_endpoint(a: &Provider, b: &Provider) -> bool {
    a.id == b.id && a.preset == b.preset && a.wire == b.wire && a.base_url == b.base_url
}

fn searches_on_its_own(preset: Preset) -> bool {
    matches!(preset, Preset::Gemini | Preset::OpenAI | Preset::Anthropic)
}

#[derive(Debug, Clone, Default)]
pub struct ProviderForm {
    pub id: String,
    pub preset: String,
    pub name: String,
    pub base_url: String,
    pub wire: String,
    pub key: String,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleOption {
    pub value: String,
    pub label: String,
    pub provider_id: String,
    pub model_id: String,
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
pub struct CodexState {
    pub found: bool,
    pub path: String,
    pub version: String,
    pub can_import: bool,
    pub signed_in: Option<bool>,
    pub email: String,
    pub state: String,
    pub user_code: String,
    pub expires_at: i64,
    pub browser_available: bool,
    pub error: String,
    pub host: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchState {
    pub service: String,
    pub has_key: bool,
    pub state: String,
    pub error: String,
    pub http_status: i32,
    pub can_add_anyway: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentRow {
    pub id: String,
    pub found: bool,
    pub missing: String,
    pub refused: String,
    pub path: String,
    pub version: String,
    pub latest: String,
    pub badge: String,
    pub method: String,
    pub minimum: String,
    pub can_update: bool,
    pub command: String,
    pub session: bool,
    pub state: String,
    pub outcome: String,
    pub last_line: String,
}

struct Probed {
    provider: Provider,
    models: Vec<Model>,
}

#[derive(Default)]
struct AgentEntry {
    cli: Option<AgentCli>,
    missing: String,
    install: AgentInstall,
    latest: String,
    session: bool,
    updating: bool,
    cancel: Option<Arc<AtomicBool>>,
    outcome: String,
    last_line: String,
}

type OpenUrlFn = Arc<dyn Fn(&Url) + Send + Sync>;

struct Inner {
    status: HashMap<String, ProviderStatus>,
    draft: DraftState,
    probed: Option<Probed>,
    download_needed: bool,
    download_size: u64,
    download_received: u64,
    download_active: bool,
    download_error: String,
    component_state: String,
    component_error: String,
    codex: CodexState,
    agents: BTreeMap<String, AgentEntry>,
    search: SearchState,
    sign_in_page: Option<Url>,
    open_url: Option<OpenUrlFn>,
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
        let mut agents = BTreeMap::new();
        for name in ["claude", "codex"] {
            agents.insert(name.to_owned(), AgentEntry::default());
        }
        let ctrl = Self {
            features: features.clone(),
            inner: Arc::new(Mutex::new(Inner {
                status: HashMap::new(),
                draft: DraftState::default(),
                probed: None,
                download_needed: false,
                download_size: 0,
                download_received: 0,
                download_active: false,
                download_error: String::new(),
                component_state: String::new(),
                component_error: String::new(),
                codex: CodexState {
                    browser_available: true,
                    ..CodexState::default()
                },
                agents,
                search: SearchState::default(),
                sign_in_page: None,
                open_url: None,
            })),
        };
        let weak_inner = Arc::downgrade(&ctrl.inner);
        features.on_switched(Arc::new(move |on| {
            if !on && let Some(inner) = weak_inner.upgrade() {
                let mut st = inner.lock().expect("settings ctrl");
                st.codex = CodexState {
                    browser_available: true,
                    ..CodexState::default()
                };
                st.sign_in_page = None;
                st.status.clear();
                st.search = SearchState::default();
                st.probed = None;
                st.download_needed = false;
                st.download_size = 0;
                st.download_received = 0;
                st.download_active = false;
                st.download_error.clear();
                st.draft = DraftState::default();
            }
        }));
        ctrl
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
                searches_on_its_own: searches_on_its_own(p.preset),
                status: st.status.get(&p.id).cloned().unwrap_or_default(),
            })
            .collect()
    }

    pub fn roles(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let cfg = self
            .features
            .providers()
            .map(|p| p.lock().expect("prov").config().clone());
        for role in ROLES {
            let val = cfg
                .as_ref()
                .and_then(|c| c.roles.get(&role))
                .map(|m| model_value(&m.provider_id, &m.model_id))
                .unwrap_or_default();
            out.insert(role_id(role).to_owned(), val);
        }
        out
    }

    pub fn role_options(&self, role: Role) -> Vec<RoleOption> {
        let Some(provs) = self.features.providers() else {
            return Vec::new();
        };
        let cfg = provs.lock().expect("prov").config().clone();
        let mut out = Vec::new();
        for p in &cfg.providers {
            for m in &p.models {
                if role == Role::Vision && !capabilities_of(p, &m.id).vision {
                    continue;
                }
                let display = if m.name.is_empty() { &m.id } else { &m.name };
                out.push(RoleOption {
                    value: model_value(&p.id, &m.id),
                    label: format!("{} · {display}", p.name),
                    provider_id: p.id.clone(),
                    model_id: m.id.clone(),
                });
            }
        }
        out
    }

    pub fn apply_roles(&self, roles: &BTreeMap<String, String>) -> bool {
        let Some(provs) = self.features.providers() else {
            return false;
        };
        let mut p = provs.lock().expect("prov");
        let mut changed = false;
        for (role_name, value) in roles {
            let Some(role) = role_from_id(role_name) else {
                continue;
            };
            let current = p.config().roles.get(&role).cloned();
            if value.is_empty() {
                if role != Role::Chat && current.is_some() {
                    changed |= p.unassign(role);
                }
                continue;
            }
            let Some((provider_id, model_id)) = value.split_once('\t') else {
                continue;
            };
            if provider_id.is_empty() {
                continue;
            }
            let next = ModelRef::new(provider_id, model_id);
            if current.as_ref() != Some(&next) {
                changed |= p.assign(role, next);
            }
        }
        changed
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
        let st = self.inner.lock().expect("settings ctrl");
        DownloadState {
            needed: st.download_needed,
            size: st.download_size,
            received: st.download_received,
            active: st.download_active,
            error: st.download_error.clone(),
        }
    }

    pub fn component_needed(&self) -> bool {
        self.prepare_download();
        self.inner.lock().expect("settings ctrl").download_needed
    }

    pub fn prepare_download(&self) {
        if !self.features.on() {
            return;
        }
        if self.features.ports().local_sidecar.is_some() {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.download_needed = false;
            st.download_size = 0;
            return;
        }
        let Some(updater) = self.features.updater() else {
            return;
        };
        let mut u = updater.lock().expect("updater");
        if u.current().is_some() {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.download_needed = false;
            st.download_error.clear();
            return;
        }
        let described = u.describe();
        drop(u);
        let mut st = self.inner.lock().expect("settings ctrl");
        st.download_needed = true;
        if let Ok(bytes) = described {
            st.download_size = bytes;
        }
    }

    /// Whether the AI component runs wholly confined, for the privacy text.
    pub fn sandboxed(&self) -> bool {
        self.features.sandboxed()
    }

    pub fn install_component(&self) -> Result<(), String> {
        if !self.features.on() {
            return Err("off".to_owned());
        }
        if self.features.ports().local_sidecar.is_some() {
            return Ok(());
        }
        let Some(updater) = self.features.updater() else {
            return Ok(());
        };
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.download_active = true;
            st.download_error.clear();
        }
        let res = updater.lock().expect("updater").install();
        match res {
            Ok(_) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                st.download_needed = false;
                st.download_active = false;
                st.download_error.clear();
                Ok(())
            }
            Err(err) => {
                let code = download_error_id(err).to_owned();
                let mut st = self.inner.lock().expect("settings ctrl");
                st.download_needed = true;
                st.download_active = false;
                st.download_error = code.clone();
                Err(code)
            }
        }
    }

    pub fn cancel_component(&self) {
        let mut st = self.inner.lock().expect("settings ctrl");
        st.download_active = false;
        st.download_received = 0;
    }

    pub fn open_draft(&self) {
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.probed = None;
            st.draft = DraftState::default();
        }
        self.features.set_drafting(true);
        self.prepare_download();
    }

    pub fn close_draft(&self) {
        let was_signing = self.inner.lock().expect("settings ctrl").draft.state == "signingIn";
        if was_signing {
            self.cancel_sign_in();
        }
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.probed = None;
            st.draft = DraftState::default();
        }
        self.features.set_drafting(false);
    }

    fn parse_draft_provider(&self, form: &ProviderForm) -> Option<Provider> {
        let provs = self.features.providers()?;
        let cfg = provs.lock().expect("prov").config().clone();
        let key = form.key.trim();
        let mut p = if !form.id.is_empty()
            && let Some(existing) = cfg.provider(&form.id)
        {
            let mut copy = existing.clone();
            if !key.is_empty() {
                copy.signed_in = false;
            }
            copy
        } else {
            let preset = preset_from_id(&form.preset)?;
            let mut created = preset_provider(preset, fresh_id(&cfg, preset), "");
            if preset == Preset::Custom {
                created.needs_key = !key.is_empty();
            }
            created
        };
        let name = form.name.trim();
        if name.is_empty() {
            return None;
        }
        p.name = name.to_owned();
        if p.preset == Preset::Custom {
            let base = form.base_url.trim();
            let parsed = Url::parse(base).ok()?;
            if parsed.host_str().is_none()
                || (parsed.scheme() != "https" && parsed.scheme() != "http")
            {
                return None;
            }
            p.base_url = base.to_owned();
            if let Some(wire) = wire_from_id(&form.wire)
                && matches!(wire, Wire::Responses | Wire::ChatCompletions)
            {
                p.wire = wire;
            }
            if !key.is_empty() {
                p.needs_key = true;
            }
        }
        Some(p)
    }

    pub fn test_draft(&self, form: &ProviderForm) -> DraftState {
        let Some(provider) = self.parse_draft_provider(form) else {
            return self.set_draft("failed", "form", 0, "", 0);
        };
        let editing = self.features.providers().is_some_and(|p| {
            p.lock()
                .expect("prov")
                .config()
                .provider(&provider.id)
                .is_some()
        });
        let typed_key = form.key.trim().to_owned();
        if provider.needs_key && typed_key.is_empty() && !editing {
            return self.set_draft("failed", "key", 0, "", 0);
        }
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.probed = None;
        }
        self.set_draft("testing", "", 0, "", 0);
        self.features.set_drafting(true);

        if self.component_needed()
            && let Err(err) = self.install_component()
        {
            return self.set_draft("failed", &err, 0, "", 0);
        }

        let probe_key = if !typed_key.is_empty() || !provider.needs_key || !editing {
            typed_key
        } else {
            let Some(provs) = self.features.providers() else {
                return self.set_draft("failed", error_kind_id(ErrorKind::Key), 0, "", 0);
            };
            let Some(stored) = provs.lock().expect("prov").read_key(&provider.id) else {
                return self.set_draft("failed", error_kind_id(ErrorKind::Key), 0, "", 0);
            };
            stored
        };

        let Some(requests) = self.features.requests() else {
            return self.set_draft("failed", "noSidecar", 0, "", 0);
        };
        let (tx, rx) = std::sync::mpsc::channel();
        requests.probe(
            provider.clone(),
            probe_key,
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        match rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(Ok(models)) => {
                let count = models.len();
                self.inner.lock().expect("settings ctrl").probed =
                    Some(Probed { provider, models });
                self.set_draft("ok", "", 0, "", count)
            }
            Ok(Err(err)) => self.set_draft(
                "failed",
                error_kind_id(err.kind),
                err.http_status,
                &err.detail,
                0,
            ),
            Err(_) => self.set_draft("failed", error_kind_id(ErrorKind::Timeout), 0, "", 0),
        }
    }

    pub fn save_draft(&self, form: &ProviderForm) -> Result<String, DraftState> {
        let Some(mut provider) = self.parse_draft_provider(form) else {
            return Err(self.set_draft("failed", "form", 0, "", 0));
        };
        let Some(provs) = self.features.providers() else {
            return Err(self.set_draft("failed", "config", 0, "", 0));
        };
        let editing = provs
            .lock()
            .expect("prov")
            .config()
            .provider(&provider.id)
            .is_some();
        let key = form.key.trim().to_owned();
        if provider.needs_key && key.is_empty() && !editing {
            return Err(self.set_draft("failed", "key", 0, "", 0));
        }

        if let Some(probed) = self.inner.lock().expect("settings ctrl").probed.take()
            && same_endpoint(&probed.provider, &provider)
        {
            provider.models = probed.models;
        }
        let id = provider.id.clone();
        let res = {
            let mut p = provs.lock().expect("prov");
            if editing {
                let key_opt = (!key.is_empty()).then_some(key.as_str());
                p.update(provider, key_opt)
            } else {
                p.add(provider, &key)
            }
        };
        match res {
            Ok(()) => {
                self.features.set_drafting(false);
                self.set_draft("saved", "", 0, "", 0);
                Ok(id)
            }
            Err(err) => Err(self.set_draft("failed", save_error_id(err), 0, "", 0)),
        }
    }

    pub fn test_provider(&self, provider_id: &str) -> ProviderStatus {
        let exists = self.features.providers().is_some_and(|p| {
            p.lock()
                .expect("prov")
                .config()
                .provider(provider_id)
                .is_some()
        });
        if !exists {
            return ProviderStatus::default();
        }
        self.set_provider_status(provider_id, "testing", "", 0, "");
        if self.component_needed()
            && let Err(err) = self.install_component()
        {
            return self.set_provider_status(provider_id, "failed", &err, 0, "");
        }
        let Some(requests) = self.features.requests() else {
            return self.set_provider_status(provider_id, "failed", "noSidecar", 0, "");
        };
        let (tx, rx) = std::sync::mpsc::channel();
        requests.refresh_models(
            provider_id,
            Box::new(move |err| {
                let _ = tx.send(err);
            }),
        );
        match rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(None) => self.set_provider_status(provider_id, "ok", "", 0, ""),
            Ok(Some(err)) => self.set_provider_status(
                provider_id,
                "failed",
                error_kind_id(err.kind),
                err.http_status,
                &err.detail,
            ),
            Err(_) => self.set_provider_status(
                provider_id,
                "failed",
                error_kind_id(ErrorKind::Timeout),
                0,
                "",
            ),
        }
    }

    pub fn remove_provider(&self, provider_id: &str) -> Result<(), SaveError> {
        let Some(provs) = self.features.providers() else {
            return Err(SaveError::Config);
        };
        provs.lock().expect("prov").remove(provider_id)?;
        self.inner
            .lock()
            .expect("settings ctrl")
            .status
            .remove(provider_id);
        Ok(())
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
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.component_state = "checking".to_owned();
            st.component_error.clear();
        }
        match self.features.check_now() {
            Ok(v) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                st.component_state.clear();
                st.component_error.clear();
                Ok(v)
            }
            Err(err) => {
                let code = download_error_id(err).to_owned();
                let mut st = self.inner.lock().expect("settings ctrl");
                st.component_state = "failed".to_owned();
                st.component_error = code.clone();
                Err(code)
            }
        }
    }

    pub fn update_components(&self) -> Result<Option<String>, String> {
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.component_state = "updating".to_owned();
            st.component_error.clear();
        }
        match self.features.update_now() {
            Ok(v) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                st.component_state.clear();
                st.component_error.clear();
                Ok(v)
            }
            Err(err) => {
                let code = download_error_id(err).to_owned();
                let mut st = self.inner.lock().expect("settings ctrl");
                st.component_state = "failed".to_owned();
                st.component_error = code.clone();
                Err(code)
            }
        }
    }

    pub fn dismiss_component_notice(&self) {
        if let Some(updater) = self.features.updater() {
            updater.lock().expect("updater").set_rollback(None);
        }
    }

    pub fn codex(&self) -> CodexState {
        self.inner.lock().expect("settings ctrl").codex.clone()
    }

    pub fn check_codex(&self) {
        let Some(sign_in) = self.features.sign_in() else {
            return;
        };
        let can_import = self
            .features
            .ports()
            .codex_auth_path
            .as_deref()
            .and_then(crate::signin::session_from_codex_auth)
            .is_some();
        let session = sign_in.codex_session();
        let mut st = self.inner.lock().expect("settings ctrl");
        st.codex.can_import = can_import;
        if let Some(sess) = session {
            st.codex.signed_in = Some(true);
            st.codex.email = sess.email;
            st.codex.error.clear();
        } else {
            st.codex.signed_in = Some(false);
            st.codex.email.clear();
        }
    }

    pub fn sign_in_codex_device(&self) -> Result<String, SignInFailure> {
        self.run_codex_flow(SignInFlow::CodexDevice, false)
    }

    pub fn sign_in_codex_browser(&self) -> Result<String, SignInFailure> {
        self.run_codex_flow(SignInFlow::CodexBrowser, true)
    }

    fn run_codex_flow(
        &self,
        flow: SignInFlow,
        open_at_once: bool,
    ) -> Result<String, SignInFailure> {
        let Some(sign_in) = self.features.sign_in() else {
            return Err(SignInFailure::new("unavailable", "AI is off", ""));
        };
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.codex.state = "starting".to_owned();
            st.codex.error.clear();
            st.codex.host.clear();
            st.codex.user_code.clear();
        }
        let inner = Arc::clone(&self.inner);
        let result = sign_in.run_sync(flow, move |progress: SignInProgress| {
            let open_cb = {
                let mut st = inner.lock().expect("settings ctrl");
                st.codex.state = progress.step.clone();
                st.codex.user_code = progress.user_code.clone();
                st.codex.expires_at = progress.expires_at;
                st.codex.browser_available = progress.browser_available;
                st.sign_in_page = Some(progress.open_url.clone());
                open_at_once.then(|| st.open_url.clone()).flatten()
            };
            if let Some(open) = open_cb
                && openable(&progress.open_url)
            {
                open(&progress.open_url);
            }
        });
        let mut st = self.inner.lock().expect("settings ctrl");
        match result {
            Ok(signed) => {
                st.codex.signed_in = Some(true);
                st.codex.email = signed.email.clone();
                st.codex.state.clear();
                st.codex.user_code.clear();
                st.codex.error.clear();
                Ok(signed.email)
            }
            Err(fail) => {
                st.codex.state.clear();
                st.codex.user_code.clear();
                st.codex.error = fail.kind.clone();
                st.codex.host = fail.host.clone();
                Err(fail)
            }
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
        if let Some(sign_in) = self.features.sign_in() {
            sign_in.cancel();
        }
        let mut st = self.inner.lock().expect("settings ctrl");
        st.codex.state.clear();
        st.codex.user_code.clear();
        if st.draft.state == "signingIn" {
            st.draft = DraftState::default();
        }
    }

    pub fn import_codex(&self) -> Result<String, SignInFailure> {
        let Some(sign_in) = self.features.sign_in() else {
            return Err(SignInFailure::new("unavailable", "AI is off", ""));
        };
        let path = self
            .features
            .ports()
            .codex_auth_path
            .clone()
            .unwrap_or_default();
        match sign_in.import_codex(&path) {
            Ok(signed) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                st.codex.signed_in = Some(true);
                st.codex.email = signed.email.clone();
                st.codex.error.clear();
                Ok(signed.email)
            }
            Err(fail) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                st.codex.error = fail.kind.clone();
                st.codex.host = fail.host.clone();
                Err(fail)
            }
        }
    }

    pub fn refresh_codex(&self) -> Result<String, SignInFailure> {
        let Some(sign_in) = self.features.sign_in() else {
            return Err(SignInFailure::new("unavailable", "AI is off", ""));
        };
        match sign_in.refresh_codex() {
            Ok(signed) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                st.codex.signed_in = Some(true);
                st.codex.email = signed.email.clone();
                st.codex.error.clear();
                Ok(signed.email)
            }
            Err(fail) => {
                let mut st = self.inner.lock().expect("settings ctrl");
                if fail.kind == "expired" || fail.kind == "refused" || fail.kind == "notSignedIn" {
                    st.codex.signed_in = Some(false);
                    st.codex.email.clear();
                }
                st.codex.error = fail.kind.clone();
                st.codex.host = fail.host.clone();
                Err(fail)
            }
        }
    }

    pub fn sign_out_codex(&self) {
        if let Some(sign_in) = self.features.sign_in() {
            let _ = sign_in.sign_out_codex();
        }
        let mut st = self.inner.lock().expect("settings ctrl");
        st.codex.signed_in = Some(false);
        st.codex.email.clear();
        st.codex.error.clear();
    }

    pub fn sign_in_open_router(&self) -> Result<String, SignInFailure> {
        let Some(sign_in) = self.features.sign_in() else {
            return Err(SignInFailure::new("unavailable", "AI is off", ""));
        };
        self.set_draft("signingIn", "", 0, "", 0);
        let inner = Arc::clone(&self.inner);
        let result = sign_in.run_sync(SignInFlow::OpenRouter, move |progress| {
            let open_cb = {
                let mut st = inner.lock().expect("settings ctrl");
                st.sign_in_page = Some(progress.open_url.clone());
                st.open_url.clone()
            };
            if let Some(open) = open_cb
                && openable(&progress.open_url)
            {
                open(&progress.open_url);
            }
        });
        match result {
            Ok(signed) => {
                let Some(provs) = self.features.providers() else {
                    return Err(SignInFailure::new("unavailable", "AI is off", ""));
                };
                let mut p = provs.lock().expect("prov");
                let id = fresh_id(p.config(), Preset::OpenRouter);
                let mut provider = preset_provider(Preset::OpenRouter, &id, "OpenRouter");
                provider.signed_in = true;
                if let Err(err) = p.add(provider, &signed.key) {
                    let msg = save_error_id(err);
                    self.set_draft("failed", msg, 0, "", 0);
                    return Err(SignInFailure::new(msg, "save failed", ""));
                }
                self.set_draft("saved", "", 0, "", 0);
                Ok(id)
            }
            Err(fail) => {
                self.set_draft("failed", &fail.kind, 0, &fail.detail, 0);
                Err(fail)
            }
        }
    }

    pub fn sign_out_open_router(&self, provider_id: &str) -> Result<(), SaveError> {
        let Some(provs) = self.features.providers() else {
            return Err(SaveError::Config);
        };
        provs.lock().expect("prov").sign_out(provider_id)
    }

    pub fn agents(&self) -> Vec<AgentRow> {
        let compat_map = self
            .features
            .updater()
            .map(|u| u.lock().expect("updater").agent_compat().clone())
            .unwrap_or_default();
        let st = self.inner.lock().expect("settings ctrl");
        st.agents
            .iter()
            .map(|(name, a)| {
                let refused = self.features.agent_refusal(name);
                let compat = compat_map
                    .get(name)
                    .map(|c| CliAgentCompat {
                        minimum: c.minimum.clone(),
                        broken: c.broken.clone(),
                    })
                    .unwrap_or_default();
                let (found, path, version, badge) = match &a.cli {
                    Some(cli) => (
                        true,
                        cli.path.clone(),
                        cli.version.clone(),
                        badge_id(agent_badge(&cli.version, &a.latest, &compat)).to_owned(),
                    ),
                    None => (false, String::new(), String::new(), String::new()),
                };
                AgentRow {
                    id: name.clone(),
                    found,
                    missing: a.missing.clone(),
                    refused,
                    path,
                    version,
                    latest: a.latest.clone(),
                    badge,
                    method: method_id(a.install.method).to_owned(),
                    minimum: compat.minimum,
                    can_update: !a.install.program.is_empty(),
                    command: a.install.manual_command.clone(),
                    session: a.session,
                    state: if a.updating {
                        "updating".to_owned()
                    } else {
                        String::new()
                    },
                    outcome: a.outcome.clone(),
                    last_line: a.last_line.clone(),
                }
            })
            .collect()
    }

    pub fn check_agents(&self) {
        self.features.refresh_agents();
        self.refresh_agent_sessions();
        let Some(ref find_fn) = self.features.ports().find_agent else {
            return;
        };
        let names: Vec<String> = self
            .inner
            .lock()
            .expect("settings ctrl")
            .agents
            .keys()
            .cloned()
            .collect();
        for name in names {
            if self
                .inner
                .lock()
                .expect("settings ctrl")
                .agents
                .get(&name)
                .is_some_and(|a| a.updating)
            {
                continue;
            }
            let (cli, missing) = find_fn(&name);
            let install = cli
                .as_ref()
                .and_then(|c| self.features.ports().agent_install.as_ref().map(|f| f(c)))
                .unwrap_or_default();
            let latest = if cli.is_some() {
                self.features
                    .ports()
                    .agent_latest
                    .as_ref()
                    .and_then(|f| f(&install))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let mut st = self.inner.lock().expect("settings ctrl");
            if name == "codex" {
                st.codex.found = cli.is_some();
                st.codex.path = cli.as_ref().map(|c| c.path.clone()).unwrap_or_default();
                st.codex.version = cli.as_ref().map(|c| c.version.clone()).unwrap_or_default();
            }
            if let Some(a) = st.agents.get_mut(&name) {
                a.cli = cli;
                a.missing = missing;
                a.install = install;
                a.latest = latest;
            }
        }
    }

    pub fn update_agent(&self, agent: &str) {
        self.refresh_agent_sessions();
        let (install, path, version, cancel) = {
            let mut st = self.inner.lock().expect("settings ctrl");
            let Some(a) = st.agents.get_mut(agent) else {
                return;
            };
            let Some(ref cli) = a.cli else {
                return;
            };
            if a.install.program.is_empty() || a.session || a.updating {
                return;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            a.updating = true;
            a.cancel = Some(Arc::clone(&cancel));
            a.outcome.clear();
            a.last_line.clear();
            (
                a.install.clone(),
                PathBuf::from(&cli.path),
                cli.version.clone(),
                cancel,
            )
        };
        let (outcome, new_version, last_line) =
            if let Some(ref upd_fn) = self.features.ports().agent_update {
                upd_fn(&install, &path, &version)
            } else {
                crate::features::update_agent_cli(&install, &path, &version, &cancel)
            };
        let mut st = self.inner.lock().expect("settings ctrl");
        if let Some(a) = st.agents.get_mut(agent) {
            a.updating = false;
            a.cancel = None;
            a.outcome = outcome_id(outcome).to_owned();
            a.last_line = last_line;
            if outcome == AgentUpdateOutcome::Updated
                && let Some(ref mut cli) = a.cli
            {
                cli.version = new_version;
            }
        }
    }

    pub fn cancel_agent_update(&self, agent: &str) {
        if let Some(a) = self.inner.lock().expect("settings ctrl").agents.get(agent)
            && let Some(ref cancel) = a.cancel
        {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    pub fn refresh_agent_sessions(&self) {
        let mut st = self.inner.lock().expect("settings ctrl");
        for (name, a) in &mut st.agents {
            a.session = self.features.agent_sessions(name) > 0;
        }
    }

    pub fn search(&self) -> SearchState {
        self.inner.lock().expect("settings ctrl").search.clone()
    }

    pub fn check_search_key(&self, service: &str) -> SearchState {
        let (Some(keys), Some(svc)) =
            (self.features.search_keys(), search_service_from_id(service))
        else {
            return self.set_search("", false, "", "", 0, false);
        };
        let has_key = keys.lock().expect("search keys").read(svc).is_some();
        self.set_search(service, has_key, "", "", 0, false)
    }

    pub fn save_search_key(&self, service: &str, key: &str) -> SearchState {
        if self.features.search_keys().is_none() || search_service_from_id(service).is_none() {
            return self.search();
        }
        let trimmed = key.trim();
        let had = self.has_search_key(service);
        if trimmed.is_empty() {
            return self.set_search(
                service,
                had,
                "failed",
                save_error_id(SaveError::Key),
                0,
                false,
            );
        }
        self.run_search_test(service, Some(trimmed.to_owned()))
    }

    pub fn add_search_key_anyway(&self, service: &str, key: &str) -> SearchState {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return self.search();
        }
        let prev = self.search();
        let (state, error, http_status) = if prev.service == service {
            (prev.state, prev.error, prev.http_status)
        } else {
            (String::new(), String::new(), 0)
        };
        self.store_search_key(service, trimmed, &state, &error, http_status)
    }

    pub fn test_search_key(&self, service: &str) -> SearchState {
        self.run_search_test(service, None)
    }

    pub fn remove_search_key(&self, service: &str) -> SearchState {
        let (Some(keys), Some(svc)) =
            (self.features.search_keys(), search_service_from_id(service))
        else {
            return self.search();
        };
        let _ = keys.lock().expect("search keys").remove(svc);
        self.features.apply_web_search();
        self.set_search(service, false, "", "", 0, false)
    }

    fn store_search_key(
        &self,
        service: &str,
        key: &str,
        next_state: &str,
        next_error: &str,
        next_status: i32,
    ) -> SearchState {
        let (Some(keys), Some(svc)) =
            (self.features.search_keys(), search_service_from_id(service))
        else {
            return self.search();
        };
        let had = self.has_search_key(service);
        let stored = keys.lock().expect("search keys").store(svc, key);
        match stored {
            Ok(()) => {
                self.features.apply_web_search();
                self.set_search(service, true, next_state, next_error, next_status, false)
            }
            Err(err) => self.set_search(service, had, "failed", save_error_id(err), 0, false),
        }
    }

    fn run_search_test(&self, service: &str, typed_key: Option<String>) -> SearchState {
        let (Some(svc), Some(requests), Some(provs)) = (
            search_service_from_id(service),
            self.features.requests(),
            self.features.providers(),
        ) else {
            return self.search();
        };
        let had = self.has_search_key(service);
        let typed = typed_key.is_some();
        if !provs.lock().expect("prov").enabled() {
            return self.set_search(service, had, "failed", "noProvider", 0, typed);
        }
        self.set_search(service, had, "testing", "", 0, false);
        if self.component_needed()
            && let Err(err) = self.install_component()
        {
            return self.set_search(service, had, "failed", &err, 0, typed);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        requests.test_search(
            svc,
            typed_key.clone(),
            Box::new(move |err| {
                let _ = tx.send(err);
            }),
        );
        match rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(None) => {
                if let Some(k) = typed_key {
                    self.store_search_key(service, &k, "ok", "", 0)
                } else {
                    self.set_search(service, true, "ok", "", 0, false)
                }
            }
            Ok(Some(err)) => {
                let key_missing = !typed && err.kind == ErrorKind::Key;
                self.set_search(
                    service,
                    had && !key_missing,
                    "failed",
                    error_kind_id(err.kind),
                    err.http_status,
                    typed,
                )
            }
            Err(_) => self.set_search(
                service,
                had,
                "failed",
                error_kind_id(ErrorKind::Timeout),
                0,
                typed,
            ),
        }
    }

    fn has_search_key(&self, service: &str) -> bool {
        let st = self.inner.lock().expect("settings ctrl");
        st.search.service == service && st.search.has_key
    }

    fn set_draft(
        &self,
        state: &str,
        error: &str,
        http_status: i32,
        detail: &str,
        models: usize,
    ) -> DraftState {
        let next = DraftState {
            state: state.to_owned(),
            error: error.to_owned(),
            http_status,
            detail: detail.to_owned(),
            models,
        };
        self.inner.lock().expect("settings ctrl").draft = next.clone();
        next
    }

    fn set_provider_status(
        &self,
        provider_id: &str,
        state: &str,
        error: &str,
        http_status: i32,
        detail: &str,
    ) -> ProviderStatus {
        let next = ProviderStatus {
            state: state.to_owned(),
            error: error.to_owned(),
            http_status,
            detail: detail.to_owned(),
        };
        self.inner
            .lock()
            .expect("settings ctrl")
            .status
            .insert(provider_id.to_owned(), next.clone());
        next
    }

    fn set_search(
        &self,
        service: &str,
        has_key: bool,
        state: &str,
        error: &str,
        http_status: i32,
        can_add_anyway: bool,
    ) -> SearchState {
        let next = SearchState {
            service: service.to_owned(),
            has_key,
            state: state.to_owned(),
            error: error.to_owned(),
            http_status,
            can_add_anyway,
        };
        self.inner.lock().expect("settings ctrl").search = next.clone();
        next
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
