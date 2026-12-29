use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use hikari_plugin_protocol::install_link::is_plugin_id;
use hikari_plugin_protocol::manifest::{Manifest, TrustTier, parse_manifest, setting_refusal};
use hikari_plugin_protocol::registry::{DEV_PREFIX, Registry, Source, load_registry};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::installer::{InstallReview, Installer, PluginFolders};
use crate::marketplace::Listing;
use crate::package::MANIFEST_NAME;

pub const DEFAULT_MARKETPLACE_ORIGIN: &str = "https://marketplace.hikarisub.org";
pub const MAX_PLUGINS_PAYLOAD_BYTES: usize = 512 * 1024;
pub const MAX_PLUGIN_SETTINGS_BYTES: usize = 64 * 1024;
const MAX_PLUGIN_NAME_CHARS: usize = 128;
const MAX_VERSION_LEN: usize = 64;
const MAX_SOURCE_URL_LEN: usize = 512;
const MAX_SETTING_KEY_LEN: usize = 128;
const PLUGIN_SYNC_STATE_FILE: &str = "plugin-sync-state.json";

/// Origin of a synced plugin inventory record. Dev plugins are strictly local and never represented.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncedPluginSource {
    Marketplace,
    File,
}

/// Validated synced representation of one plugin entry (`docs/accounts.md` §4.1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncedPluginEntry {
    pub source: SyncedPluginSource,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    #[serde(default = "default_auto_update")]
    pub auto_update: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default)]
    pub settings: Map<String, Value>,
}

const fn default_auto_update() -> bool {
    true
}

/// Elevated capability categories requested by a plugin manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluginCapability {
    Unrestricted,
    AllDocuments,
    Network,
    FileGrants,
    VcsRead,
    VcsWrite,
    Hosts,
    Background,
    Programs,
    Presence,
    McpServers,
}

/// A synced marketplace plugin not yet installed locally, queued for explicit user trust approval.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingSyncedPlugin {
    pub id: String,
    pub entry: SyncedPluginEntry,
}

/// Read-only informational record of a file-installed plugin (never uploaded or auto-installed).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InformationalFilePlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
}

/// Cleanly applicable state update for an already-trusted locally installed marketplace plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledPluginSyncUpdate {
    pub id: String,
    pub enabled: Option<bool>,
    pub auto_update: Option<bool>,
    pub settings: Map<String, Value>,
}

/// Computed difference between remote synced plugin entries and local installed plugins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginSyncDiff {
    pub pending_approval: Vec<PendingSyncedPlugin>,
    pub remote_file_plugins: Vec<InformationalFilePlugin>,
    pub local_file_plugins: Vec<InformationalFilePlugin>,
    pub updates: Vec<InstalledPluginSyncUpdate>,
    pub uninstall_marketplace_ids: Vec<String>,
}

/// Summary of local registry mutations and deferred lifecycle work for UI/runtime refresh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppliedPluginSyncChanges {
    pub changed_installed_ids: BTreeSet<String>,
    pub pending_uninstall_ids: BTreeSet<String>,
    pub state_changed: bool,
}

impl AppliedPluginSyncChanges {
    pub fn is_empty(&self) -> bool {
        self.changed_installed_ids.is_empty()
            && self.pending_uninstall_ids.is_empty()
            && !self.state_changed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct PluginSyncLocalState {
    #[serde(default)]
    pending_approval: BTreeMap<String, SyncedPluginEntry>,
    #[serde(default)]
    skipped: BTreeSet<String>,
    #[serde(default)]
    remote_file_plugins: BTreeMap<String, InformationalFilePlugin>,
    #[serde(default)]
    pending_uninstalls: BTreeSet<String>,
}

impl PluginSyncLocalState {
    fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_atomic(&self, path: &Path, seq: u64) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let mut partial = path.as_os_str().to_os_string();
        partial.push(format!(".partial.{}.{seq}", std::process::id()));
        let partial_path = PathBuf::from(partial);
        fs::write(&partial_path, bytes)
            .map_err(|e| format!("cannot write {}: {e}", partial_path.display()))?;
        if let Err(err) = fs::rename(&partial_path, path) {
            let _ = fs::remove_file(&partial_path);
            return Err(format!("cannot replace {}: {err}", path.display()));
        }
        Ok(())
    }
}

/// Builds [`PluginFolders`] using the standard HikariSub user-folder layout.
pub fn plugin_folders_for_user_root(user_root: &Path) -> PluginFolders {
    PluginFolders {
        plugins: user_root.join("plugins"),
        data: user_root.join("plugin-data"),
        cache: user_root.join("cache").join("plugins"),
        compiled: user_root.join("cache").join("plugin-code"),
        registry: user_root.join("plugins.json"),
    }
}

/// Loads the persisted `plugins.json` registry while completely ignoring `.dev/` shadow entries.
fn load_non_dev_registry(folders: &PluginFolders) -> Result<Registry, String> {
    let mut stored = load_registry(&folders.registry)?;
    stored.retain(|key, plugin| !key.starts_with(DEV_PREFIX) && plugin.source != Source::Dev);
    Ok(stored)
}

/// Reads the installed non-dev manifest for `id` directly from `plugins/<id>/hikari-plugin.json`.
fn read_non_dev_manifest(folders: &PluginFolders, id: &str, api_version: i64) -> Option<Manifest> {
    let text = fs::read_to_string(folders.plugins.join(id).join(MANIFEST_NAME)).ok()?;
    let manifest = parse_manifest(&text, api_version).ok()?;
    (manifest.id == id).then_some(manifest)
}

/// Returns whether `id` is a valid reverse-DNS plugin identifier with no path traversal.
pub fn is_valid_synced_plugin_id(id: &str) -> bool {
    is_plugin_id(id)
}

/// Returns whether `version` is a safe semver-like version string.
pub fn is_valid_synced_version(version: &str) -> bool {
    if version.is_empty() || version.len() > MAX_VERSION_LEN || version.contains("..") {
        return false;
    }
    let bytes = version.as_bytes();
    if !bytes[0].is_ascii_digit() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

/// Validates an optional marketplace source URL against `https://marketplace.hikarisub.org`.
pub fn is_valid_marketplace_source_url(raw: &str) -> bool {
    if raw.is_empty()
        || raw.len() > MAX_SOURCE_URL_LEN
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.contains('\\')
        || raw.contains("..")
        || raw.contains('@')
        || raw.contains('?')
        || raw.contains('#')
        || raw.to_ascii_lowercase().contains("%2e")
    {
        return false;
    }
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host.eq_ignore_ascii_case("marketplace.hikarisub.org")
}

fn is_valid_plugin_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_PLUGIN_NAME_CHARS
        && !name.chars().any(char::is_control)
}

fn is_valid_setting_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_SETTING_KEY_LEN
        && !key.chars().any(char::is_control)
        && !key.contains('/')
        && !key.contains('\\')
        && !key.contains("..")
}

/// Fail-closed validation for an untrusted remote plugin sync entry.
pub fn validate_synced_plugin_entry(id: &str, value: &Value) -> Option<SyncedPluginEntry> {
    if !is_valid_synced_plugin_id(id) {
        return None;
    }
    let obj = value.as_object()?;
    let source = match obj.get("source")?.as_str()? {
        "marketplace" => SyncedPluginSource::Marketplace,
        "file" => SyncedPluginSource::File,
        _ => return None,
    };
    let name = obj.get("name")?.as_str()?;
    if !is_valid_plugin_name(name) {
        return None;
    }
    let version = obj.get("version")?.as_str()?;
    if !is_valid_synced_version(version) {
        return None;
    }
    let enabled = obj.get("enabled")?.as_bool()?;
    let auto_update = match obj.get("auto_update") {
        Some(v) => v.as_bool()?,
        None => source == SyncedPluginSource::Marketplace,
    };
    let source_url = match obj.get("source_url") {
        None | Some(Value::Null) => None,
        Some(Value::String(url)) if source == SyncedPluginSource::Marketplace => {
            if !is_valid_marketplace_source_url(url) {
                return None;
            }
            Some(url.clone())
        }
        Some(_) => return None,
    };

    let mut clean_settings = Map::new();
    if let Some(raw_settings) = obj.get("settings") {
        let settings_obj = raw_settings.as_object()?;
        if source == SyncedPluginSource::Marketplace {
            for (k, v) in settings_obj {
                if !is_valid_setting_key(k) {
                    return None;
                }
                clean_settings.insert(k.clone(), v.clone());
            }
            let encoded_len = serde_json::to_vec(&clean_settings).ok()?.len();
            if encoded_len > MAX_PLUGIN_SETTINGS_BYTES {
                return None;
            }
        }
    }

    Some(SyncedPluginEntry {
        source,
        name: name.trim().to_owned(),
        version: version.to_owned(),
        enabled,
        auto_update: source == SyncedPluginSource::Marketplace && auto_update,
        source_url,
        settings: clean_settings,
    })
}

/// Lists elevated capabilities requested by `manifest`.
pub fn manifest_requested_capabilities(manifest: &Manifest) -> Vec<PluginCapability> {
    let mut caps = Vec::new();
    if manifest.tier == TrustTier::Unrestricted {
        caps.push(PluginCapability::Unrestricted);
    }
    if manifest.permissions.all_documents.is_some() {
        caps.push(PluginCapability::AllDocuments);
    }
    if !manifest.permissions.network_hosts.is_empty() {
        caps.push(PluginCapability::Network);
    }
    if !manifest.permissions.files.is_empty() {
        caps.push(PluginCapability::FileGrants);
    }
    if manifest.permissions.vcs_read.is_some() {
        caps.push(PluginCapability::VcsRead);
    }
    if manifest.permissions.vcs_write.is_some() {
        caps.push(PluginCapability::VcsWrite);
    }
    if manifest.permissions.hosts.is_some() {
        caps.push(PluginCapability::Hosts);
    }
    if manifest.permissions.background.is_some() {
        caps.push(PluginCapability::Background);
    }
    if manifest.permissions.programs.is_some() || !manifest.programs.is_empty() {
        caps.push(PluginCapability::Programs);
    }
    if manifest.permissions.presence.is_some() {
        caps.push(PluginCapability::Presence);
    }
    if !manifest.mcp_servers.is_empty() {
        caps.push(PluginCapability::McpServers);
    }
    caps
}

/// Returns whether `manifest` requests any elevated permissions beyond a plain Restricted sandbox.
pub fn manifest_has_elevated_permissions(manifest: &Manifest) -> bool {
    !manifest_requested_capabilities(manifest).is_empty()
}

/// Filters `raw_settings` through `manifest.settings`, keeping only declared non-secret valid values.
pub fn filter_non_secret_settings(
    manifest: &Manifest,
    raw_settings: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = Map::new();
    for declared in &manifest.settings {
        if declared.secret() {
            continue;
        }
        if let Some(value) = raw_settings.get(&declared.id)
            && setting_refusal(declared, value).is_none()
        {
            out.insert(declared.id.clone(), value.clone());
        }
    }
    out
}

/// Verifies that a reviewed synced package is marketplace-signed, non-revoked, and key-pinned.
pub fn verify_synced_install_review(
    review: &InstallReview,
    listing: &Listing,
) -> Result<(), String> {
    if review.source != Source::Marketplace {
        return Err("synced plugin installs must come from the signed marketplace".to_owned());
    }
    if listing.revoked.is_some() {
        return Err("cannot install a revoked marketplace plugin".to_owned());
    }
    if review.package.manifest.id != listing.id {
        return Err("package id does not match marketplace listing".to_owned());
    }
    if review.signer != Some(listing.public_key) {
        return Err("package signature does not match the marketplace author key".to_owned());
    }
    if let Some(pinned) = review.pinned
        && pinned != listing.public_key
        && !review.needs_retrust
    {
        return Err("signing key differs from pinned key without retrust flag".to_owned());
    }
    Ok(())
}

/// Computes the diff between remote synced plugins and locally installed non-dev plugins.
///
/// Missing marketplace plugins are always queued as `pending_approval` and never auto-installed.
/// File-installed plugins are always informational only and never auto-installed or uninstalled.
pub fn compute_plugin_sync_diff(
    local_registry: &Registry,
    local_manifests: &BTreeMap<String, Manifest>,
    remote_active: &BTreeMap<String, SyncedPluginEntry>,
    remote_removed: &BTreeSet<String>,
) -> PluginSyncDiff {
    let mut diff = PluginSyncDiff::default();

    for (id, installed) in local_registry {
        if installed.source == Source::File {
            let name = local_manifests
                .get(id)
                .map_or_else(|| id.clone(), |m| m.name.clone());
            diff.local_file_plugins.push(InformationalFilePlugin {
                id: id.clone(),
                name,
                version: installed.version.clone(),
                enabled: installed.enabled,
            });
        }
    }

    for (id, entry) in remote_active {
        if !is_valid_synced_plugin_id(id) {
            continue;
        }
        match entry.source {
            SyncedPluginSource::File => {
                if !local_registry.contains_key(id) {
                    diff.remote_file_plugins.push(InformationalFilePlugin {
                        id: id.clone(),
                        name: entry.name.clone(),
                        version: entry.version.clone(),
                        enabled: entry.enabled,
                    });
                }
            }
            SyncedPluginSource::Marketplace => match local_registry.get(id) {
                None => {
                    diff.pending_approval.push(PendingSyncedPlugin {
                        id: id.clone(),
                        entry: entry.clone(),
                    });
                }
                Some(installed) if installed.source == Source::Marketplace => {
                    let desired_enabled = if installed.revoked.is_some() {
                        false
                    } else {
                        entry.enabled
                    };
                    let enabled_change =
                        (installed.enabled != desired_enabled).then_some(desired_enabled);
                    let auto_update_change =
                        (installed.auto_update != entry.auto_update).then_some(entry.auto_update);
                    let next_settings = local_manifests
                        .get(id)
                        .map(|m| filter_non_secret_settings(m, &entry.settings))
                        .unwrap_or_else(|| {
                            let mut settings = installed.settings.clone();
                            settings.extend(entry.settings.clone());
                            settings
                        });
                    let settings_changed = next_settings != installed.settings;
                    if enabled_change.is_some() || auto_update_change.is_some() || settings_changed
                    {
                        diff.updates.push(InstalledPluginSyncUpdate {
                            id: id.clone(),
                            enabled: enabled_change,
                            auto_update: auto_update_change,
                            settings: next_settings,
                        });
                    }
                }
                Some(_) => {}
            },
        }
    }

    for id in remote_removed {
        if !is_valid_synced_plugin_id(id) || remote_active.contains_key(id) {
            continue;
        }
        if let Some(installed) = local_registry.get(id)
            && installed.source == Source::Marketplace
        {
            diff.uninstall_marketplace_ids.push(id.clone());
        }
    }

    diff
}

/// Applies synced non-secret settings and toggle choices immediately after an approved install,
/// targeting the persisted non-dev entry so `.dev/` shadows are never touched.
pub fn apply_post_install_synced_choices(
    installer: &Installer,
    manifest: &Manifest,
    synced: &SyncedPluginEntry,
) -> Result<(), String> {
    let filtered = filter_non_secret_settings(manifest, &synced.settings);
    let desired_enabled = synced.enabled && installer.needs_newer_hikari(manifest).is_none();
    installer.edit_installed_non_dev(&manifest.id, |plugin| {
        if plugin.revoked.is_none() {
            plugin.enabled = desired_enabled;
        }
        plugin.auto_update = synced.auto_update;
        plugin.settings = filtered;
    })
}

/// Snapshot token pairing `clear_generation` and `persist_seq` for safe off-thread file removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearToken {
    pub clear_generation: u64,
    pub persist_seq: u64,
}

/// Coordinates local plugin registry reads/applies with the pending-approval and file-plugin state.
pub struct PluginSyncBridge {
    state_path: Option<PathBuf>,
    state: Mutex<PluginSyncLocalState>,
    unreadable: Mutex<BTreeSet<String>>,
    io_lock: Mutex<()>,
    applied_changes: Mutex<AppliedPluginSyncChanges>,
    revision: AtomicU64,
    clear_generation: AtomicU64,
    persist_seq: AtomicU64,
}

impl PluginSyncBridge {
    pub fn new(cache_dir: &Path) -> Self {
        let state_path = cache_dir.join("account").join(PLUGIN_SYNC_STATE_FILE);
        let state = PluginSyncLocalState::load(&state_path);
        Self {
            state_path: Some(state_path),
            state: Mutex::new(state),
            unreadable: Mutex::default(),
            io_lock: Mutex::new(()),
            applied_changes: Mutex::new(AppliedPluginSyncChanges::default()),
            revision: AtomicU64::new(0),
            clear_generation: AtomicU64::new(0),
            persist_seq: AtomicU64::new(0),
        }
    }

    pub fn in_memory() -> Self {
        Self {
            state_path: None,
            state: Mutex::new(PluginSyncLocalState::default()),
            unreadable: Mutex::default(),
            io_lock: Mutex::new(()),
            applied_changes: Mutex::new(AppliedPluginSyncChanges::default()),
            revision: AtomicU64::new(0),
            clear_generation: AtomicU64::new(0),
            persist_seq: AtomicU64::new(0),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Monotonic counter incremented on every sign-out or Reset sync clear.
    pub fn clear_generation(&self) -> u64 {
        self.clear_generation.load(Ordering::Acquire)
    }

    /// Drains any registry/state changes recorded since the last UI refresh.
    pub fn take_applied_changes(&self) -> AppliedPluginSyncChanges {
        std::mem::take(
            &mut *self
                .applied_changes
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn persist_snapshot(
        &self,
        snapshot: &PluginSyncLocalState,
        expected_clear_gen: u64,
        expected_seq: u64,
    ) -> Result<(), String> {
        let Some(path) = &self.state_path else {
            return Ok(());
        };
        let _io = self.io_lock.lock().unwrap_or_else(PoisonError::into_inner);
        if self.clear_generation.load(Ordering::Acquire) != expected_clear_gen
            || self.persist_seq.load(Ordering::Acquire) != expected_seq
        {
            return Ok(());
        }
        snapshot.write_atomic(path, expected_seq)
    }

    /// Reads local installed non-dev plugins as sanitized sync entries, excluding `.dev/` shadows,
    /// paths, keys, grants, secrets, and plugins queued for deferred remote uninstall. A plugin whose
    /// manifest can't be read is left out too, and [`Self::preserves_uninstalled_key`] keeps it.
    pub fn read_local_entries(
        &self,
        user_root: &Path,
        api_version: i64,
    ) -> Result<BTreeMap<String, Value>, String> {
        let folders = plugin_folders_for_user_root(user_root);
        let registry = load_non_dev_registry(&folders)?;
        let pending_uninstalls = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_uninstalls
            .clone();
        let mut out = BTreeMap::new();
        let mut unreadable = BTreeSet::new();
        for (id, installed) in &registry {
            if !is_valid_synced_plugin_id(id)
                || installed.source == Source::Dev
                || pending_uninstalls.contains(id)
            {
                continue;
            }
            let Some(manifest) = read_non_dev_manifest(&folders, id, api_version) else {
                unreadable.insert(id.clone());
                continue;
            };
            let name = Some(manifest.name.trim())
                .filter(|n| is_valid_plugin_name(n))
                .unwrap_or(id)
                .to_owned();
            if !is_valid_synced_version(&installed.version) {
                continue;
            }
            let entry = match installed.source {
                Source::Marketplace => SyncedPluginEntry {
                    source: SyncedPluginSource::Marketplace,
                    name,
                    version: installed.version.clone(),
                    enabled: installed.enabled,
                    auto_update: installed.auto_update,
                    source_url: None,
                    settings: filter_non_secret_settings(&manifest, &installed.settings),
                },
                Source::File => SyncedPluginEntry {
                    source: SyncedPluginSource::File,
                    name,
                    version: installed.version.clone(),
                    enabled: installed.enabled,
                    auto_update: false,
                    source_url: None,
                    settings: Map::new(),
                },
                Source::Dev => continue,
            };
            if let Ok(val) = serde_json::to_value(&entry) {
                out.insert(id.clone(), val);
            }
        }
        *self
            .unreadable
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = unreadable;
        Ok(out)
    }

    /// Returns whether a sync baseline key that [`Self::read_local_entries`] left out should be
    /// preserved rather than tombstoned.
    pub fn preserves_uninstalled_key(&self, id: &str) -> bool {
        if self
            .unreadable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(id)
        {
            return true;
        }
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.pending_approval.contains_key(id)
            || st.skipped.contains(id)
            || st.remote_file_plugins.contains_key(id)
    }

    /// Applies validated remote entries to local non-dev plugins without ever auto-installing missing
    /// plugins or deleting files on the sync thread (remote uninstalls are deferred to UI lifecycle).
    pub fn apply_synced_entries(
        &self,
        user_root: &Path,
        api_version: i64,
        app_version: &str,
        remote_active: &BTreeMap<String, SyncedPluginEntry>,
        remote_removed: &BTreeSet<String>,
    ) -> Result<PluginSyncDiff, String> {
        let folders = plugin_folders_for_user_root(user_root);
        let mut installer = Installer::new(folders.clone(), api_version);
        installer.set_app_version(app_version);

        let local_registry = load_non_dev_registry(&folders)?;
        let mut local_manifests = BTreeMap::new();
        for id in local_registry.keys() {
            if let Some(manifest) = read_non_dev_manifest(&folders, id, api_version) {
                local_manifests.insert(id.clone(), manifest);
            }
        }

        let diff = compute_plugin_sync_diff(
            &local_registry,
            &local_manifests,
            remote_active,
            remote_removed,
        );

        let mut changed_installed = BTreeSet::new();
        for update in &diff.updates {
            let desired_enabled = update.enabled;
            let desired_auto = update.auto_update;
            let desired_settings = update.settings.clone();
            if let Some(true) = desired_enabled
                && let Some(manifest) = local_manifests.get(&update.id)
                && installer.needs_newer_hikari(manifest).is_some()
            {
                installer.edit_installed_non_dev(&update.id, |plugin| {
                    if let Some(auto) = desired_auto {
                        plugin.auto_update = auto;
                    }
                    plugin.settings = desired_settings;
                })?;
                changed_installed.insert(update.id.clone());
                continue;
            }
            installer.edit_installed_non_dev(&update.id, |plugin| {
                if let Some(enabled) = desired_enabled
                    && (plugin.revoked.is_none() || !enabled)
                {
                    plugin.enabled = enabled;
                }
                if let Some(auto) = desired_auto {
                    plugin.auto_update = auto;
                }
                plugin.settings = desired_settings;
            })?;
            changed_installed.insert(update.id.clone());
        }

        let deferred_uninstalls: BTreeSet<String> =
            diff.uninstall_marketplace_ids.iter().cloned().collect();

        let (snapshot_to_save, clear_gen, seq) = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for id in remote_removed {
                st.pending_approval.remove(id);
                st.skipped.remove(id);
                st.remote_file_plugins.remove(id);
            }
            for id in local_registry.keys() {
                st.pending_approval.remove(id);
                st.skipped.remove(id);
                st.remote_file_plugins.remove(id);
            }
            st.pending_uninstalls
                .retain(|id| local_registry.contains_key(id) && !remote_active.contains_key(id));
            st.pending_uninstalls
                .extend(deferred_uninstalls.iter().cloned());

            let mut next_pending = BTreeMap::new();
            for pending in &diff.pending_approval {
                if !st.skipped.contains(&pending.id) {
                    next_pending.insert(pending.id.clone(), pending.entry.clone());
                }
            }
            st.pending_approval = next_pending;

            st.remote_file_plugins = diff
                .remote_file_plugins
                .iter()
                .map(|item| (item.id.clone(), item.clone()))
                .collect();

            st.skipped.retain(|id| remote_active.contains_key(id));
            let clear_gen = self.clear_generation.load(Ordering::Acquire);
            let seq = self.persist_seq.fetch_add(1, Ordering::SeqCst) + 1;
            (st.clone(), clear_gen, seq)
        };

        self.persist_snapshot(&snapshot_to_save, clear_gen, seq)?;

        {
            let mut changes = self
                .applied_changes
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            changes.changed_installed_ids.extend(changed_installed);
            changes.pending_uninstall_ids.extend(deferred_uninstalls);
            changes.state_changed = true;
        }
        self.revision.fetch_add(1, Ordering::Release);
        Ok(diff)
    }

    /// Completes an explicitly approved marketplace plugin installation after signature and permission review.
    pub fn complete_approved_install(
        &self,
        installer: &Installer,
        review: &InstallReview,
        listing: &Listing,
        approved_retrust: bool,
        synced: &SyncedPluginEntry,
    ) -> Result<(), String> {
        verify_synced_install_review(review, listing)?;
        installer.install(review, approved_retrust)?;
        apply_post_install_synced_choices(installer, &review.package.manifest, synced)?;
        self.mark_installed_approved(&review.package.manifest.id)?;
        Ok(())
    }

    pub fn pending_approvals(&self) -> Vec<PendingSyncedPlugin> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_approval
            .iter()
            .map(|(id, entry)| PendingSyncedPlugin {
                id: id.clone(),
                entry: entry.clone(),
            })
            .collect()
    }

    pub fn remote_file_plugins(&self) -> Vec<InformationalFilePlugin> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remote_file_plugins
            .values()
            .cloned()
            .collect()
    }

    /// Marketplace plugin IDs queued for uninstall through the UI `PluginFilesGuard` lifecycle path.
    pub fn pending_uninstalls(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_uninstalls
            .iter()
            .cloned()
            .collect()
    }

    pub fn pending_entry(&self, id: &str) -> Option<SyncedPluginEntry> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_approval
            .get(id)
            .cloned()
    }

    /// Marks a pending synced plugin as skipped on this machine without tombstoning it remotely.
    pub fn skip_pending(&self, id: &str) -> Result<(), String> {
        let (snapshot, clear_gen, seq) = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.pending_approval.remove(id);
            if is_valid_synced_plugin_id(id) {
                st.skipped.insert(id.to_owned());
            }
            let clear_gen = self.clear_generation.load(Ordering::Acquire);
            let seq = self.persist_seq.fetch_add(1, Ordering::SeqCst) + 1;
            (st.clone(), clear_gen, seq)
        };
        self.persist_snapshot(&snapshot, clear_gen, seq)?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Removes `id` from pending/skipped after explicit installation completes on this machine.
    pub fn mark_installed_approved(&self, id: &str) -> Result<(), String> {
        let (snapshot, clear_gen, seq) = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.pending_approval.remove(id);
            st.skipped.remove(id);
            st.remote_file_plugins.remove(id);
            st.pending_uninstalls.remove(id);
            let clear_gen = self.clear_generation.load(Ordering::Acquire);
            let seq = self.persist_seq.fetch_add(1, Ordering::SeqCst) + 1;
            (st.clone(), clear_gen, seq)
        };
        self.persist_snapshot(&snapshot, clear_gen, seq)?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Removes `id` from the deferred remote uninstall queue once `change_files` uninstalls it.
    pub fn complete_pending_uninstall(&self, id: &str) -> Result<(), String> {
        let (snapshot, clear_gen, seq) = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if !st.pending_uninstalls.remove(id) {
                return Ok(());
            }
            let clear_gen = self.clear_generation.load(Ordering::Acquire);
            let seq = self.persist_seq.fetch_add(1, Ordering::SeqCst) + 1;
            (st.clone(), clear_gen, seq)
        };
        self.persist_snapshot(&snapshot, clear_gen, seq)?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Clears in-memory sync state and increments [`Self::clear_generation`] without performing disk I/O.
    pub fn clear_in_memory_state(&self) -> ClearToken {
        let token = {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            *st = PluginSyncLocalState::default();
            let clear_generation = self.clear_generation.fetch_add(1, Ordering::SeqCst) + 1;
            let persist_seq = self.persist_seq.fetch_add(1, Ordering::SeqCst) + 1;
            ClearToken {
                clear_generation,
                persist_seq,
            }
        };
        {
            let mut changes = self
                .applied_changes
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            changes.pending_uninstall_ids.clear();
            changes.state_changed = true;
        }
        self.revision.fetch_add(1, Ordering::Release);
        token
    }

    /// Removes the persisted cache file off the UI thread if no newer clear or write has superseded `token`.
    pub fn remove_persisted_state_file(&self, token: ClearToken) {
        let Some(path) = &self.state_path else {
            return;
        };
        let _io = self.io_lock.lock().unwrap_or_else(PoisonError::into_inner);
        if self.clear_generation.load(Ordering::Acquire) != token.clear_generation
            || self.persist_seq.load(Ordering::Acquire) != token.persist_seq
        {
            return;
        }
        let _ = fs::remove_file(path);
    }

    /// Clears pending approval and remote file listings on sign-out or Reset sync (background threads).
    pub fn clear_sync_state(&self) {
        let token = self.clear_in_memory_state();
        self.remove_persisted_state_file(token);
    }
}

/// Reads locally file-installed non-dev plugins (read-only informational list).
pub fn read_local_file_plugins(
    user_root: &Path,
    api_version: i64,
) -> Result<Vec<InformationalFilePlugin>, String> {
    let folders = plugin_folders_for_user_root(user_root);
    let registry = load_non_dev_registry(&folders)?;
    let mut out = Vec::new();
    for (id, installed) in &registry {
        if installed.source != Source::File {
            continue;
        }
        let name = read_non_dev_manifest(&folders, id, api_version)
            .map(|m| m.name)
            .unwrap_or_else(|| id.clone());
        out.push(InformationalFilePlugin {
            id: id.clone(),
            name,
            version: installed.version.clone(),
            enabled: installed.enabled,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use hikari_minisign::PublicKey;
    use hikari_plugin_protocol::registry::{FolderGrantRecord, Revoked, dev_key};
    use serde_json::json;

    use super::*;
    use crate::marketplace::ListedVersion;
    use crate::package::PackageFile;

    const MARKET_ID: &str = "org.example.macros";
    const FILE_ID: &str = "org.local.sideload";
    const AUTHOR_KEY: PublicKey = PublicKey {
        id: [3; 8],
        key: [5; 32],
    };

    fn temp_root(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hikari-plugin-sync-bridge-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn install_test_plugin(
        user_root: &Path,
        id: &str,
        source: Source,
        extra_manifest: &str,
        min_hikari: Option<&str>,
    ) -> (Installer, Listing) {
        let installer = Installer::new(plugin_folders_for_user_root(user_root), 1);
        let key_field = if source == Source::Marketplace {
            format!(r#", "publicKey": "{}""#, AUTHOR_KEY.text())
        } else {
            String::new()
        };
        let hikari_field = min_hikari
            .map(|req| format!(r#", "hikari": "{req}""#))
            .unwrap_or_default();
        let manifest = format!(
            r#"{{
                "id": "{id}",
                "name": "Test Plugin",
                "version": "1.2.0",
                "api": 1,
                "wasm": "plugin.wasm",
                "authors": ["Ada"]{key_field}{hikari_field}{extra_manifest}
            }}"#
        );
        let files = vec![
            PackageFile {
                path: "hikari-plugin.json".to_owned(),
                data: manifest.into_bytes(),
            },
            PackageFile {
                path: "plugin.wasm".to_owned(),
                data: Vec::new(),
            },
        ];
        let listing = Listing {
            id: id.to_owned(),
            author: "ada".to_owned(),
            author_name: "Ada".to_owned(),
            repo: String::new(),
            public_key: AUTHOR_KEY,
            categories: Vec::new(),
            revoked: None,
            versions: vec![ListedVersion {
                version: "1.2.0".to_owned(),
                min_hikari: min_hikari.and_then(
                    hikari_plugin_protocol::manifest::MinHikariVersion::parse_requirement,
                ),
                for_this_computer: true,
                ..ListedVersion::default()
            }],
        };
        let review = match source {
            Source::Marketplace => installer
                .review_listed(files, &listing, &listing.versions[0], false)
                .unwrap(),
            Source::File => installer.review(b"", files, None).unwrap(),
            Source::Dev => panic!("use install_dev for dev plugins"),
        };
        installer.install(&review, false).unwrap();
        (installer, listing)
    }

    fn install_dev_shadow(user_root: &Path, id: &str) -> PathBuf {
        let dev_dir = temp_root("dev-shadow");
        let manifest = format!(
            r#"{{
                "id": "{id}",
                "name": "Dev Shadow",
                "version": "9.9.9",
                "api": 1,
                "wasm": "plugin.wasm",
                "authors": ["Dev"]
            }}"#
        );
        fs::write(dev_dir.join("hikari-plugin.json"), manifest).unwrap();
        fs::write(dev_dir.join("plugin.wasm"), b"").unwrap();
        let installer = Installer::new(plugin_folders_for_user_root(user_root), 1);
        let review = installer.review_dev(&dev_dir).unwrap();
        installer.install_dev(&review, &dev_dir).unwrap();
        dev_dir
    }

    #[test]
    fn validates_ids_versions_and_marketplace_urls_fail_closed() {
        for bad_id in [
            "",
            "single",
            "../escape.plugin",
            "org.example/evil",
            "org.example\\evil",
            ".dev/org.example.dev",
            "org..example",
            "Org.Upper.Case",
            "org.example.null\0byte",
            &format!("a.{}", "b".repeat(100)),
        ] {
            let val = json!({
                "source": "marketplace",
                "name": "Bad",
                "version": "1.0.0",
                "enabled": true,
            });
            assert_eq!(validate_synced_plugin_entry(bad_id, &val), None, "{bad_id}");
        }

        for bad_url in [
            "http://marketplace.hikarisub.org/p.hikariplugin",
            "https://evil.example/p.hikariplugin",
            "https://marketplace.hikarisub.org.evil.com/p.hikariplugin",
            "https://user@marketplace.hikarisub.org/p.hikariplugin",
            "https://@marketplace.hikarisub.org/p.hikariplugin",
            "https://marketplace.hikarisub.org:8443/p.hikariplugin",
            "https://marketplace.hikarisub.org/../secret",
            "https://marketplace.hikarisub.org/%2e%2e/secret",
            "https://marketplace.hikarisub.org/p?redirect=evil",
            "https://marketplace.hikarisub.org/p#frag",
            "file:///etc/passwd",
        ] {
            let val = json!({
                "source": "marketplace",
                "name": "Ok",
                "version": "1.0.0",
                "enabled": true,
                "source_url": bad_url,
            });
            assert_eq!(
                validate_synced_plugin_entry(MARKET_ID, &val),
                None,
                "{bad_url}"
            );
        }

        for bad_ver in ["", "../1.0", "v1.0.0", "1.0..0", "1.0/2", "1.0\n0"] {
            let val = json!({
                "source": "marketplace",
                "name": "Ok",
                "version": bad_ver,
                "enabled": true,
            });
            assert_eq!(
                validate_synced_plugin_entry(MARKET_ID, &val),
                None,
                "{bad_ver}"
            );
        }

        let dev_val = json!({
            "source": "dev",
            "name": "Local Dev",
            "version": "0.1.0",
            "enabled": true,
            "path": "/home/user/dev-plugin",
        });
        assert_eq!(validate_synced_plugin_entry(MARKET_ID, &dev_val), None);

        let valid = json!({
            "source": "marketplace",
            "name": "Macros",
            "version": "1.2.3-beta.1",
            "enabled": true,
            "auto_update": false,
            "source_url": "https://marketplace.hikarisub.org/plugins/macros",
            "path": "/should/be/dropped",
            "key": "RW_SHOULD_BE_DROPPED",
            "grants": { "out": { "path": "/tmp", "writable": true } },
            "settings": { "theme": "dark" }
        });
        let parsed = validate_synced_plugin_entry(MARKET_ID, &valid).unwrap();
        assert_eq!(parsed.source, SyncedPluginSource::Marketplace);
        assert_eq!(parsed.name, "Macros");
        assert_eq!(parsed.version, "1.2.3-beta.1");
        assert!(!parsed.auto_update);
        assert_eq!(parsed.settings.get("theme"), Some(&json!("dark")));

        let file_entry = validate_synced_plugin_entry(
            FILE_ID,
            &json!({
                "source": "file",
                "name": "Local Tool",
                "version": "0.5.0",
                "enabled": true,
                "auto_update": true,
                "settings": { "secret_path": "/private/key" }
            }),
        )
        .unwrap();
        assert_eq!(file_entry.source, SyncedPluginSource::File);
        assert!(!file_entry.auto_update);
        assert!(file_entry.settings.is_empty());
    }

    #[test]
    fn never_auto_installs_missing_plugins_and_excludes_secrets_and_file_installs() {
        let user_root = temp_root("security");
        let cache_dir = temp_root("security-cache");
        let bridge = PluginSyncBridge::new(&cache_dir);

        let extra = r#",
            "contributes": {
                "settings": [
                    {"id": "prefix", "title": "Prefix", "type": "string", "default": "a"},
                    {"id": "api-token", "title": "API Token", "type": "secret"}
                ]
            }
        "#;
        let (installer, _) =
            install_test_plugin(&user_root, MARKET_ID, Source::Marketplace, extra, None);
        installer
            .edit(MARKET_ID, |p| {
                p.settings.insert("prefix".to_owned(), json!("local"));
                p.settings
                    .insert("api-token".to_owned(), json!("should-never-sync"));
                p.grants.insert(
                    "work".to_owned(),
                    FolderGrantRecord {
                        path: "/secret/folder".to_owned(),
                        writable: true,
                    },
                );
            })
            .unwrap();
        let _ = install_test_plugin(&user_root, FILE_ID, Source::File, "", None);

        let local_entries = bridge.read_local_entries(&user_root, 1).unwrap();
        let market_json = local_entries.get(MARKET_ID).unwrap();
        assert_eq!(market_json["settings"]["prefix"], json!("local"));
        assert!(market_json["settings"].get("api-token").is_none());
        assert!(market_json.get("key").is_none());
        assert!(market_json.get("grants").is_none());
        assert!(market_json.get("path").is_none());
        assert_eq!(local_entries[FILE_ID]["source"], json!("file"));
        assert_eq!(local_entries[FILE_ID]["settings"], json!({}));

        let missing_market = "org.remote.newtool";
        let missing_file = "org.remote.sideload";
        let mut remote_active = BTreeMap::new();
        remote_active.insert(
            MARKET_ID.to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "Test Plugin".to_owned(),
                version: "1.2.0".to_owned(),
                enabled: false,
                auto_update: false,
                source_url: None,
                settings: Map::from_iter([
                    ("prefix".to_owned(), json!("synced")),
                    ("api-token".to_owned(), json!("injected-secret")),
                ]),
            },
        );
        remote_active.insert(
            missing_market.to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "Remote Tool".to_owned(),
                version: "2.0.0".to_owned(),
                enabled: true,
                auto_update: true,
                source_url: None,
                settings: Map::from_iter([("mode".to_owned(), json!("fast"))]),
            },
        );
        remote_active.insert(
            missing_file.to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::File,
                name: "Other Machine File Plugin".to_owned(),
                version: "0.9.0".to_owned(),
                enabled: true,
                auto_update: false,
                source_url: None,
                settings: Map::new(),
            },
        );

        let diff = bridge
            .apply_synced_entries(&user_root, 1, "0.1.0", &remote_active, &BTreeSet::new())
            .unwrap();

        let reg = installer.registry().unwrap();
        assert!(
            !reg.contains_key(missing_market),
            "missing marketplace plugin must NEVER auto-install"
        );
        assert!(
            !reg.contains_key(missing_file),
            "remote file-installed plugin must NEVER auto-install"
        );
        assert_eq!(diff.pending_approval.len(), 1);
        assert_eq!(diff.pending_approval[0].id, missing_market);
        assert_eq!(diff.remote_file_plugins.len(), 1);
        assert_eq!(diff.remote_file_plugins[0].id, missing_file);
        assert_eq!(diff.local_file_plugins.len(), 1);
        assert_eq!(diff.local_file_plugins[0].id, FILE_ID);

        let updated = &reg[MARKET_ID];
        assert!(!updated.enabled);
        assert!(!updated.auto_update);
        assert_eq!(updated.settings.get("prefix"), Some(&json!("synced")));
        assert!(
            updated.settings.get("api-token").is_none(),
            "secret settings must never be applied by sync"
        );
        assert_eq!(
            updated.grants["work"].path, "/secret/folder",
            "local folder grants must not be disturbed by sync"
        );
        assert!(bridge.preserves_uninstalled_key(missing_market));
        assert!(bridge.preserves_uninstalled_key(missing_file));

        installer
            .edit(MARKET_ID, |p| {
                p.enabled = false;
                p.revoked = Some(Revoked {
                    reason: "Compromised".to_owned(),
                    last_good: String::new(),
                });
            })
            .unwrap();
        remote_active.get_mut(MARKET_ID).unwrap().enabled = true;
        bridge
            .apply_synced_entries(&user_root, 1, "0.1.0", &remote_active, &BTreeSet::new())
            .unwrap();
        assert!(
            !installer.registry().unwrap()[MARKET_ID].enabled,
            "sync must never re-enable a revoked plugin"
        );

        let _ = fs::remove_dir_all(&user_root);
        let _ = fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn a_plugin_with_an_unreadable_manifest_keeps_what_was_synced_before() {
        let user_root = temp_root("unreadable");
        let bridge = PluginSyncBridge::in_memory();
        let extra = r#", "contributes": {"settings": [
            {"id": "prefix", "title": "Prefix", "type": "string", "default": "a"},
            {"id": "suffix", "title": "Suffix", "type": "string", "default": "a"}
        ]}"#;
        let (installer, _) =
            install_test_plugin(&user_root, MARKET_ID, Source::Marketplace, extra, None);
        for setting in ["prefix", "suffix"] {
            installer
                .set_setting(MARKET_ID, setting, json!("local"))
                .unwrap();
        }
        let before = bridge.read_local_entries(&user_root, 1).unwrap();
        assert!(!bridge.preserves_uninstalled_key(MARKET_ID));

        let folder = installer.folders().plugins.join(MARKET_ID);
        let file = folder.join(MANIFEST_NAME);
        let readable = fs::read_to_string(&file).unwrap();
        let newer = readable.replace(r#""api": 1"#, r#""api": 2"#);
        for broken in [newer.as_str(), "{"] {
            fs::write(&file, broken).unwrap();
            let local = bridge.read_local_entries(&user_root, 1).unwrap();
            assert!(local.is_empty(), "{broken}");
            assert!(bridge.preserves_uninstalled_key(MARKET_ID), "{broken}");
        }

        let mut remote = validate_synced_plugin_entry(MARKET_ID, &before[MARKET_ID]).unwrap();
        remote.settings = Map::from_iter([("prefix".to_owned(), json!("synced"))]);
        let remote_active = BTreeMap::from([(MARKET_ID.to_owned(), remote)]);
        bridge
            .apply_synced_entries(&user_root, 1, "9.0.0", &remote_active, &BTreeSet::new())
            .unwrap();
        fs::write(&file, &readable).unwrap();
        let local = bridge.read_local_entries(&user_root, 1).unwrap();
        assert_eq!(
            local[MARKET_ID]["settings"],
            json!({"prefix": "synced", "suffix": "local"})
        );

        installer.uninstall(MARKET_ID, false).unwrap();
        bridge.read_local_entries(&user_root, 1).unwrap();
        assert!(!bridge.preserves_uninstalled_key(MARKET_ID));
        let _ = fs::remove_dir_all(&user_root);
    }

    #[test]
    fn dev_shadow_never_tombstones_or_strips_synced_plugins() {
        let user_root = temp_root("dev-shadow-user");
        let cache_dir = temp_root("dev-shadow-cache");
        let bridge = PluginSyncBridge::new(&cache_dir);

        let (installer, _) = install_test_plugin(
            &user_root,
            MARKET_ID,
            Source::Marketplace,
            r#", "contributes": {"settings": [{"id": "mode", "title": "Mode", "type": "string", "default": "a"}]}"#,
            None,
        );
        let dev_over_installed = install_dev_shadow(&user_root, MARKET_ID);
        let pending_id = "org.example.shadow-pending";
        let dev_over_pending = install_dev_shadow(&user_root, pending_id);

        let local = bridge.read_local_entries(&user_root, 1).unwrap();
        assert!(
            local.contains_key(MARKET_ID),
            "underlying marketplace plugin shadowed by .dev/ must still read for sync"
        );
        assert_eq!(local[MARKET_ID]["version"], json!("1.2.0"));
        assert!(!local.contains_key(pending_id));

        let mut remote_active = BTreeMap::new();
        remote_active.insert(
            MARKET_ID.to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "Test Plugin".to_owned(),
                version: "1.2.0".to_owned(),
                enabled: false,
                auto_update: true,
                source_url: None,
                settings: Map::from_iter([("mode".to_owned(), json!("b"))]),
            },
        );
        remote_active.insert(
            pending_id.to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "Pending Shadowed".to_owned(),
                version: "1.0.0".to_owned(),
                enabled: true,
                auto_update: true,
                source_url: None,
                settings: Map::new(),
            },
        );

        bridge
            .apply_synced_entries(&user_root, 1, "0.1.0", &remote_active, &BTreeSet::new())
            .unwrap();

        assert!(
            bridge.preserves_uninstalled_key(pending_id),
            ".dev/ shadow must not strip pending synced plugin from preserved keys"
        );
        assert_eq!(bridge.pending_approvals().len(), 1);
        assert_eq!(bridge.pending_approvals()[0].id, pending_id);

        let raw = load_registry(&installer.folders().registry).unwrap();
        assert!(!raw[MARKET_ID].enabled);
        assert_eq!(raw[MARKET_ID].settings.get("mode"), Some(&json!("b")));
        assert!(
            raw[&dev_key(MARKET_ID)].enabled,
            "sync must never mutate the .dev/ shadow entry"
        );

        let _ = fs::remove_dir_all(&user_root);
        let _ = fs::remove_dir_all(&cache_dir);
        let _ = fs::remove_dir_all(&dev_over_installed);
        let _ = fs::remove_dir_all(&dev_over_pending);
    }

    #[test]
    fn needs_newer_hikari_blocks_remote_enable_and_remote_uninstall_is_deferred() {
        let user_root = temp_root("min-hikari");
        let cache_dir = temp_root("min-hikari-cache");
        let bridge = PluginSyncBridge::new(&cache_dir);

        let (installer, _) = install_test_plugin(
            &user_root,
            MARKET_ID,
            Source::Marketplace,
            r#", "contributes": {"settings": [{"id": "flag", "title": "Flag", "type": "boolean", "default": false}]}"#,
            Some(">=9.0.0"),
        );
        installer
            .edit_installed_non_dev(MARKET_ID, |p| p.enabled = false)
            .unwrap();

        let mut remote_active = BTreeMap::new();
        remote_active.insert(
            MARKET_ID.to_owned(),
            SyncedPluginEntry {
                source: SyncedPluginSource::Marketplace,
                name: "Test Plugin".to_owned(),
                version: "1.2.0".to_owned(),
                enabled: true,
                auto_update: false,
                source_url: None,
                settings: Map::from_iter([("flag".to_owned(), json!(true))]),
            },
        );

        bridge
            .apply_synced_entries(&user_root, 1, "0.1.0", &remote_active, &BTreeSet::new())
            .unwrap();
        let after_old_app = load_registry(&installer.folders().registry).unwrap();
        assert!(
            !after_old_app[MARKET_ID].enabled,
            "plugin requiring >=9.0.0 must stay disabled on 0.1.0"
        );
        assert_eq!(
            after_old_app[MARKET_ID].settings.get("flag"),
            Some(&json!(true))
        );
        assert!(!after_old_app[MARKET_ID].auto_update);

        bridge
            .apply_synced_entries(&user_root, 1, "9.0.0", &remote_active, &BTreeSet::new())
            .unwrap();
        let after_new_app = load_registry(&installer.folders().registry).unwrap();
        assert!(after_new_app[MARKET_ID].enabled);

        let removed = BTreeSet::from([MARKET_ID.to_owned()]);
        bridge
            .apply_synced_entries(&user_root, 1, "9.0.0", &BTreeMap::new(), &removed)
            .unwrap();
        assert!(
            installer.folders().plugins.join(MARKET_ID).exists(),
            "remote uninstall must be deferred to UI lifecycle, not deleted on sync thread"
        );
        assert_eq!(bridge.pending_uninstalls(), vec![MARKET_ID.to_owned()]);
        assert!(
            !bridge
                .read_local_entries(&user_root, 1)
                .unwrap()
                .contains_key(MARKET_ID),
            "pending deferred uninstall must not resurrect plugin on subsequent read_local"
        );

        let _ = fs::remove_dir_all(&user_root);
        let _ = fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn approved_install_enforces_marketplace_signature_and_applies_non_secret_choices() {
        let user_root = temp_root("approved");
        let cache_dir = temp_root("approved-cache");
        let bridge = PluginSyncBridge::new(&cache_dir);
        let installer = Installer::new(plugin_folders_for_user_root(&user_root), 1);

        let extra = r#",
            "permissions": {"network": {"hosts": ["example.org"], "reason": "Fetch"}},
            "contributes": {
                "settings": [
                    {"id": "lang", "title": "Lang", "type": "string", "default": "en"},
                    {"id": "token", "title": "Token", "type": "secret"}
                ]
            }
        "#;
        let manifest_text = format!(
            r#"{{
                "id": "{MARKET_ID}",
                "name": "Macros",
                "version": "1.2.0",
                "api": 1,
                "wasm": "plugin.wasm",
                "authors": ["Ada"],
                "publicKey": "{}"{extra}
            }}"#,
            AUTHOR_KEY.text()
        );
        let files = vec![
            PackageFile {
                path: "hikari-plugin.json".to_owned(),
                data: manifest_text.into_bytes(),
            },
            PackageFile {
                path: "plugin.wasm".to_owned(),
                data: Vec::new(),
            },
        ];
        let listing = Listing {
            id: MARKET_ID.to_owned(),
            author: "ada".to_owned(),
            author_name: "Ada".to_owned(),
            repo: String::new(),
            public_key: AUTHOR_KEY,
            categories: Vec::new(),
            revoked: None,
            versions: vec![ListedVersion {
                version: "1.2.0".to_owned(),
                for_this_computer: true,
                ..ListedVersion::default()
            }],
        };

        let review = installer
            .review_listed(files.clone(), &listing, &listing.versions[0], false)
            .unwrap();
        assert!(manifest_has_elevated_permissions(&review.package.manifest));
        assert_eq!(
            manifest_requested_capabilities(&review.package.manifest),
            vec![PluginCapability::Network]
        );

        let mut wrong_key_listing = listing.clone();
        wrong_key_listing.public_key.key = [99; 32];
        assert!(verify_synced_install_review(&review, &wrong_key_listing).is_err());

        let synced = SyncedPluginEntry {
            source: SyncedPluginSource::Marketplace,
            name: "Macros".to_owned(),
            version: "1.2.0".to_owned(),
            enabled: false,
            auto_update: false,
            source_url: None,
            settings: Map::from_iter([
                ("lang".to_owned(), json!("ja")),
                ("token".to_owned(), json!("secret-should-drop")),
            ]),
        };
        bridge
            .complete_approved_install(&installer, &review, &listing, false, &synced)
            .unwrap();

        let installed = &installer.registry().unwrap()[MARKET_ID];
        assert_eq!(installed.source, Source::Marketplace);
        assert_eq!(installed.key.as_deref(), Some(AUTHOR_KEY.text().as_str()));
        assert!(!installed.enabled);
        assert!(!installed.auto_update);
        assert_eq!(installed.settings.get("lang"), Some(&json!("ja")));
        assert!(installed.settings.get("token").is_none());

        let clear_token = bridge.clear_in_memory_state();
        assert_eq!(clear_token.clear_generation, 1);
        bridge.remove_persisted_state_file(clear_token);
        assert!(
            !cache_dir
                .join("account")
                .join(PLUGIN_SYNC_STATE_FILE)
                .exists()
        );

        let _ = fs::remove_dir_all(&user_root);
        let _ = fs::remove_dir_all(&cache_dir);
    }
}
