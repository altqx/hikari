use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, Global};
use hikari_hotkeys::{
    CustomShortcutKind, HotkeyMap, HotkeyWindow, RegisteredPluginCommand, SavedScriptBinding,
    ScriptCommandEntry, ScriptShortcutRegistry,
};
use hikari_minisign::parse_public_key;
use hikari_plugin_protocol::manifest::{
    DEFAULT_PANEL_ICON, Manifest, Panel, PanelArea, PanelIcon, TrustTier, WebViewPanelSpec,
};
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_protocol::surface::panel_tree_problem;
use hikari_plugin_runtime::marketplace::OfficialAuthor;
use hikari_plugin_runtime::popups::PopupController;
use hikari_plugin_runtime::process::HostLaunchConfig;
use hikari_plugin_runtime::registry_bridge::{PluginRegistryBridge, plugin_nodes_run};
use hikari_seams::{EditorCompletionProvider, NodePluginProvider, SandboxLauncher};
use hikari_shell::KeymapHandle;
use hikari_theme::{IconBridge, plugin_icon_role};
use serde_json::{Map, Value};

pub const CANCEL_GRACE: Duration = Duration::from_secs(2);
pub const PROGRESS_COALESCE_INTERVAL: Duration = Duration::from_millis(50);

/// Official plugin folded into core HikariSub that still surfaces a notice in the Plugins view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetiredBuiltInPlugin {
    pub id: String,
    pub name: String,
    pub built_in_since: String,
}

impl RetiredBuiltInPlugin {
    pub fn defaults() -> Vec<Self> {
        vec![Self {
            id: "git-line-marks".to_owned(),
            name: "Git line marks".to_owned(),
            built_in_since: "0.1.0-beta.7".to_owned(),
        }]
    }
}

/// Live progress entry for a running plugin background job (newest first).
#[derive(Clone, Debug, PartialEq)]
pub struct PluginJobEntry {
    pub id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub title: String,
    pub progress: Option<f32>,
    pub message: String,
    pub cancelling_since: Option<Instant>,
    pub last_update: Instant,
    pub coalesced_updates: usize,
}

impl PluginJobEntry {
    pub fn offers_force_stop(&self, now: Instant) -> bool {
        self.cancelling_since
            .is_some_and(|t| now.saturating_duration_since(t) >= CANCEL_GRACE)
    }
}

/// Active status bar item contributed by a running plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusItemState {
    pub plugin_id: String,
    pub item_id: String,
    pub text: String,
    pub icon: Option<String>,
    pub tooltip: String,
    pub tone: String,
    pub visible: bool,
}

/// Declarative widget panel registered by an enabled plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct DeclarativePanelState {
    pub plugin_id: String,
    pub panel_id: String,
    pub dock_id: String,
    pub title: String,
    pub icon_role: String,
    pub area: PanelArea,
    pub minimum_size: (u32, u32),
    pub tree: Option<Value>,
}

/// Project-scoped plugin recommendations and trust cues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectPluginCues {
    pub project_root: Option<PathBuf>,
    pub trusted: bool,
    pub recommends_changes: bool,
    pub missing_plugins: Vec<String>,
}

/// Per-plugin remembered folder grants shown in details and settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RememberedFolder {
    pub handle: String,
    pub path: PathBuf,
    pub writable: bool,
}

/// Snapshot of one installed or dev plugin surfaced to the Plugins panel and Settings page.
#[derive(Clone, Debug)]
pub struct ManagedPluginSnapshot {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub summary: String,
    pub icon_role: String,
    pub tier: TrustTier,
    pub enabled: bool,
    pub is_dev: bool,
    pub official: bool,
    pub revoked_reason: Option<String>,
    /// The version the marketplace names in place of the revoked one; may be empty.
    pub last_good: String,
    /// The update that waits for the user; empty for none.
    pub held: String,
    pub auto_update: bool,
    pub from_marketplace: bool,
    pub rollback_version: Option<String>,
    pub pinned_key: Option<String>,
    pub manifest: Manifest,
    pub package_root: PathBuf,
    pub data_dir: PathBuf,
    pub remembered_folders: Vec<RememberedFolder>,
    pub marked_lines: usize,
    pub last_error: Option<String>,
    pub settings: Map<String, Value>,
}

impl ManagedPluginSnapshot {
    /// Takes over what the user and the marketplace decided about the installed version.
    pub fn take_choices(&mut self, installed: &InstalledPlugin) {
        self.revoked_reason = installed.revoked.as_ref().map(|r| r.reason.clone());
        self.last_good = installed
            .revoked
            .as_ref()
            .map(|r| r.last_good.clone())
            .unwrap_or_default();
        self.held.clone_from(&installed.held);
        self.auto_update = installed.auto_update;
    }
}

const MAX_PLUGIN_ICON_BYTES: u64 = 256 * 1024;
const MANIFEST_ICON_KEY: &str = "__manifest__";

/// Resolves a plugin panel's icon into a `hikari_theme::IconBridge` role (`own:` or built-in),
/// falling back to `manifest.icon` and then `"plugins"` (#1666).
pub fn resolved_panel_icon_role(plugin_id: &str, panel: &Panel, manifest: &Manifest) -> String {
    match manifest.panel_icon(panel) {
        PanelIcon::Own(own_id) => plugin_icon_role(plugin_id, &format!("own:{own_id}")),
        PanelIcon::Role(role) => role,
        PanelIcon::PluginIcon(raw) => {
            if raw.starts_with("own:") {
                plugin_icon_role(plugin_id, &raw)
            } else if raw.to_ascii_lowercase().ends_with(".svg") {
                plugin_icon_role(plugin_id, &format!("own:{MANIFEST_ICON_KEY}"))
            } else {
                DEFAULT_PANEL_ICON.to_owned()
            }
        }
    }
}

fn read_bounded_svg(root: &Path, relative: &str) -> Option<Vec<u8>> {
    if relative.is_empty() || !relative.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    let rel = Path::new(relative);
    if rel.is_absolute() {
        return None;
    }
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                cur.push(part);
                let meta = std::fs::symlink_metadata(&cur).ok()?;
                if meta.file_type().is_symlink() {
                    return None;
                }
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    let meta = std::fs::symlink_metadata(&cur).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_PLUGIN_ICON_BYTES {
        return None;
    }
    let file = File::open(&cur).ok()?;
    let mut buf = Vec::with_capacity(meta.len().min(MAX_PLUGIN_ICON_BYTES) as usize);
    file.take(MAX_PLUGIN_ICON_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_PLUGIN_ICON_BYTES {
        return None;
    }
    Some(buf)
}

fn nodes_run(plugin: &ManagedPluginSnapshot) -> bool {
    plugin_nodes_run(
        &plugin.manifest,
        plugin.enabled,
        plugin.revoked_reason.is_some(),
        plugin.pinned_key.as_deref(),
    )
}

pub struct PluginRuntimeState {
    pub user_dir: Option<PathBuf>,
    pub launches: BTreeMap<String, HostLaunchConfig>,
    pub shortcuts: ScriptShortcutRegistry,
    pub built_in_hotkeys: HotkeyMap,
    pub plugins: BTreeMap<String, ManagedPluginSnapshot>,
    pub jobs: Vec<PluginJobEntry>,
    pub status_items: BTreeMap<(String, String), StatusItemState>,
    pub widget_panels: BTreeMap<String, DeclarativePanelState>,
    pub webview_panels: BTreeMap<String, WebViewPanelSpec>,
    pub popups: PopupController,
    pub project_cues: ProjectPluginCues,
    pub retired_built_ins: Vec<RetiredBuiltInPlugin>,
    pub network_enabled: bool,
    being_replaced: BTreeMap<String, Option<ManagedPluginSnapshot>>,
}

impl PluginRuntimeState {
    fn new(user_dir: Option<PathBuf>) -> Self {
        Self {
            user_dir,
            launches: BTreeMap::new(),
            shortcuts: ScriptShortcutRegistry::new(),
            built_in_hotkeys: HotkeyMap::new(),
            plugins: BTreeMap::new(),
            jobs: Vec::new(),
            status_items: BTreeMap::new(),
            widget_panels: BTreeMap::new(),
            webview_panels: BTreeMap::new(),
            popups: PopupController::new(),
            project_cues: ProjectPluginCues::default(),
            retired_built_ins: RetiredBuiltInPlugin::defaults(),
            network_enabled: false,
            being_replaced: BTreeMap::new(),
        }
    }

    fn default_key_for(manifest: &Manifest, command_id: &str) -> Option<String> {
        manifest
            .keybindings
            .iter()
            .find(|kb| kb.command == command_id && !kb.key.is_empty())
            .map(|kb| kb.key.clone())
    }

    fn register_enabled_contributions(
        &mut self,
        bridge: &PluginRegistryBridge,
        plugin_id: &str,
        plugin_name: &str,
        manifest: &Manifest,
        package_root: &Path,
    ) {
        bridge.upsert_manifest(manifest.clone(), package_root.to_path_buf());
        for cmd in &manifest.commands {
            let full_id = format!("plugin.{plugin_id}.{}", cmd.id);
            let default_key = Self::default_key_for(manifest, &cmd.id);
            self.shortcuts
                .register_plugin_command(RegisteredPluginCommand {
                    id: full_id,
                    title: cmd.title.clone(),
                    plugin_name: plugin_name.to_owned(),
                    default_key,
                });
        }
        for panel in &manifest.panels {
            let dock_id = format!("plugin:{plugin_id}/{}", panel.id);
            let icon_role = resolved_panel_icon_role(plugin_id, panel, manifest);
            if panel.entry.is_empty() && panel.qml.is_empty() {
                self.widget_panels.insert(
                    dock_id.clone(),
                    DeclarativePanelState {
                        plugin_id: plugin_id.to_owned(),
                        panel_id: panel.id.clone(),
                        dock_id,
                        title: panel.title.clone(),
                        icon_role,
                        area: panel.area,
                        minimum_size: (220, 100),
                        tree: None,
                    },
                );
            } else if let Some(mut spec) = panel.web_view_spec(manifest, package_root.to_path_buf())
            {
                spec.icon = Some(icon_role);
                self.webview_panels.insert(dock_id, spec);
            }
        }
    }

    pub fn register_plugin(
        &mut self,
        bridge: &PluginRegistryBridge,
        mut snapshot: ManagedPluginSnapshot,
        package_root: PathBuf,
        launch: Option<HostLaunchConfig>,
    ) {
        let plugin_id = snapshot.id.clone();
        if self.being_replaced.contains_key(&plugin_id) {
            return;
        }
        snapshot.package_root = package_root.clone();
        if snapshot.enabled {
            self.register_enabled_contributions(
                bridge,
                &plugin_id,
                &snapshot.name,
                &snapshot.manifest,
                &package_root,
            );
        } else {
            self.unregister_plugin_contributions(bridge, &plugin_id);
        }
        if !nodes_run(&snapshot) {
            bridge.turn_nodes_off(&snapshot.manifest);
        }
        match launch {
            Some(launch) => self.launches.insert(plugin_id.clone(), launch),
            None => self.launches.remove(&plugin_id),
        };
        self.plugins.insert(plugin_id, snapshot);
        self.shortcuts.resolve(&self.built_in_hotkeys);
    }

    pub fn set_plugin_enabled(
        &mut self,
        bridge: &PluginRegistryBridge,
        plugin_id: &str,
        enabled: bool,
    ) {
        let Some(existing) = self.plugins.get_mut(plugin_id) else {
            return;
        };
        existing.enabled = enabled;
        if enabled {
            let manifest = existing.manifest.clone();
            let name = existing.name.clone();
            let package_root = existing.package_root.clone();
            self.register_enabled_contributions(bridge, plugin_id, &name, &manifest, &package_root);
        } else {
            self.unregister_plugin_contributions(bridge, plugin_id);
        }
        if let Some(plugin) = self.plugins.get(plugin_id)
            && !nodes_run(plugin)
        {
            bridge.turn_nodes_off(&plugin.manifest);
        }
        self.shortcuts.resolve(&self.built_in_hotkeys);
    }

    /// Collects bounded, symlink-free SVG bytes for every enabled plugin's `contributes.icons`
    /// and SVG `manifest.icon` ready for `hikari_theme::IconBridge::set_own_icons` (#1666).
    pub fn collect_plugin_own_icons(&self) -> HashMap<String, Vec<u8>> {
        let mut out = HashMap::new();
        for plugin in self.plugins.values().filter(|p| p.enabled) {
            for icon in &plugin.manifest.icons {
                if let Some(bytes) = read_bounded_svg(&plugin.package_root, &icon.path) {
                    let role = plugin_icon_role(&plugin.id, &format!("own:{}", icon.id));
                    out.insert(role, bytes);
                }
            }
            if !plugin.manifest.icon.is_empty()
                && let Some(bytes) = read_bounded_svg(&plugin.package_root, &plugin.manifest.icon)
            {
                let role = plugin_icon_role(&plugin.id, &format!("own:{MANIFEST_ICON_KEY}"));
                out.insert(role, bytes);
            }
        }
        out
    }

    pub fn unregister_plugin_contributions(
        &mut self,
        bridge: &PluginRegistryBridge,
        plugin_id: &str,
    ) {
        bridge.remove_manifest(plugin_id);
        let prefix = format!("plugin.{plugin_id}.");
        self.shortcuts.unregister_plugin_commands(&prefix);
        self.forget_running(plugin_id);
        self.widget_panels.retain(|_, p| p.plugin_id != plugin_id);
        self.webview_panels.retain(|_, p| p.plugin_id != plugin_id);
    }

    /// How to start each plugin that is on and has code.
    pub fn wanted_processes(&self) -> BTreeMap<String, HostLaunchConfig> {
        self.launches
            .iter()
            .filter(|(id, _)| self.plugins.get(*id).is_some_and(|p| p.enabled))
            .map(|(id, launch)| (id.clone(), launch.clone()))
            .collect()
    }

    /// Drops what a plugin showed while it ran.
    pub fn forget_running(&mut self, plugin_id: &str) {
        self.popups.close_of(plugin_id);
        self.status_items.retain(|(pid, _), _| pid != plugin_id);
        self.jobs.retain(|j| j.plugin_id != plugin_id);
        for panel in self.widget_panels.values_mut() {
            if panel.plugin_id == plugin_id {
                panel.tree = None;
            }
        }
    }

    /// Stops and forgets a plugin and keeps it out until [`Self::end_replacing`]; `false` if it already is.
    pub fn begin_replacing(&mut self, bridge: &PluginRegistryBridge, plugin_id: &str) -> bool {
        if self.being_replaced.contains_key(plugin_id) {
            return false;
        }
        self.unregister_plugin_contributions(bridge, plugin_id);
        self.launches.remove(plugin_id);
        let shown = self.plugins.remove(plugin_id);
        self.being_replaced.insert(plugin_id.to_owned(), shown);
        self.shortcuts.resolve(&self.built_in_hotkeys);
        true
    }

    /// The installed plugins, with those whose files are being changed as they were before.
    pub fn listed_plugins(&self) -> BTreeMap<&str, &ManagedPluginSnapshot> {
        let changing = self.being_replaced.values().flatten();
        self.plugins
            .values()
            .chain(changing)
            .map(|plugin| (plugin.id.as_str(), plugin))
            .collect()
    }

    /// Lets a plugin whose files have changed be registered again.
    pub fn end_replacing(&mut self, plugin_id: &str) {
        self.being_replaced.remove(plugin_id);
    }

    pub fn render_widget_panel(&mut self, dock_id: &str, tree: Value) -> Result<(), String> {
        if let Some(problem) = panel_tree_problem(&tree) {
            return Err(problem);
        }
        let Some(panel) = self.widget_panels.get_mut(dock_id) else {
            return Err(format!("unknown panel {dock_id}"));
        };
        panel.tree = Some(tree);
        Ok(())
    }

    pub fn forget_folder(&mut self, plugin_id: &str, handle: &str) -> bool {
        let Some(p) = self.plugins.get_mut(plugin_id) else {
            return false;
        };
        let before = p.remembered_folders.len();
        p.remembered_folders.retain(|f| f.handle != handle);
        p.remembered_folders.len() != before
    }

    pub fn clear_plugin_marks(&mut self, plugin_id: &str) -> usize {
        let Some(p) = self.plugins.get_mut(plugin_id) else {
            return 0;
        };
        std::mem::take(&mut p.marked_lines)
    }

    pub fn set_plugin_setting(&mut self, plugin_id: &str, key: String, value: Value) -> bool {
        let Some(p) = self.plugins.get_mut(plugin_id) else {
            return false;
        };
        p.settings.insert(key, value);
        true
    }

    pub fn start_job(&mut self, job_id: String, plugin_id: String, title: String, now: Instant) {
        let plugin_name = self
            .plugins
            .get(&plugin_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| plugin_id.clone());
        self.jobs.insert(
            0,
            PluginJobEntry {
                id: job_id,
                plugin_id,
                plugin_name,
                title,
                progress: None,
                message: String::new(),
                cancelling_since: None,
                last_update: now,
                coalesced_updates: 0,
            },
        );
    }

    pub fn update_job_progress(
        &mut self,
        job_id: &str,
        progress: Option<f32>,
        message: String,
        now: Instant,
    ) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) else {
            return false;
        };
        let within_window =
            now.saturating_duration_since(job.last_update) < PROGRESS_COALESCE_INTERVAL;
        job.progress = progress;
        job.message = message;
        if within_window {
            job.coalesced_updates += 1;
            false
        } else {
            job.last_update = now;
            true
        }
    }

    pub fn request_cancel_job(&mut self, job_id: &str, now: Instant) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) else {
            return false;
        };
        if job.cancelling_since.is_none() {
            job.cancelling_since = Some(now);
        }
        true
    }

    pub fn finish_job(&mut self, job_id: &str) {
        self.jobs.retain(|j| j.id != job_id);
    }

    pub fn update_status_item(&mut self, entry: StatusItemState) {
        let key = (entry.plugin_id.clone(), entry.item_id.clone());
        if entry.visible {
            self.status_items.insert(key, entry);
        } else {
            self.status_items.remove(&key);
        }
    }

    pub fn snapshot_from_installed(
        plugin_id: &str,
        installed: &InstalledPlugin,
        manifest: Manifest,
        data_dir: PathBuf,
    ) -> ManagedPluginSnapshot {
        let icon_role = if manifest.icon.is_empty() {
            DEFAULT_PANEL_ICON.to_owned()
        } else {
            plugin_icon_role(plugin_id, &manifest.icon)
        };
        let remembered_folders = installed
            .grants
            .iter()
            .map(|(handle, rec)| RememberedFolder {
                handle: handle.clone(),
                path: PathBuf::from(&rec.path),
                writable: rec.writable,
            })
            .collect();
        ManagedPluginSnapshot {
            id: plugin_id.to_owned(),
            name: if manifest.name.is_empty() {
                plugin_id.to_owned()
            } else {
                manifest.name.clone()
            },
            version: installed.version.clone(),
            author: manifest.authors.first().cloned().unwrap_or_default(),
            summary: if manifest.summary.is_empty() {
                manifest.description.clone()
            } else {
                manifest.summary.clone()
            },
            icon_role,
            tier: manifest.tier,
            enabled: installed.enabled,
            is_dev: installed.source == Source::Dev,
            official: OfficialAuthor::hikarisub().owns(
                plugin_id,
                installed.key.as_deref().and_then(parse_public_key),
            ),
            revoked_reason: None,
            last_good: String::new(),
            held: String::new(),
            auto_update: true,
            from_marketplace: installed.source == Source::Marketplace,
            rollback_version: (!installed.previous.is_empty()).then(|| installed.previous.clone()),
            pinned_key: installed.key.clone(),
            manifest,
            package_root: PathBuf::new(),
            data_dir,
            remembered_folders,
            marked_lines: 0,
            last_error: None,
            settings: installed.settings.clone(),
        }
    }
}

/// Process-wide GPUI global hosting the plugin state, `PluginRegistryBridge` and `ScriptShortcutRegistry`.
///
/// L4 `hikari-app` extracts `registry_bridge()` to wire `NodePluginProvider`, `EditorCompletionProvider`,
/// and `PluginApiBridge` (into `hikari-webview-panel`) with zero L3↔L3 coupling.
#[derive(Clone)]
pub struct PluginRuntimeGlobal {
    sandbox: Option<Arc<dyn SandboxLauncher>>,
    state: Arc<Mutex<PluginRuntimeState>>,
    bridge: Arc<PluginRegistryBridge>,
    first_frame_ready: Arc<AtomicBool>,
}

impl Global for PluginRuntimeGlobal {}

impl PluginRuntimeGlobal {
    /// A runtime that starts no plugin, because no sandbox was given.
    pub fn new(user_dir: Option<PathBuf>) -> Self {
        Self::with_sandbox(user_dir, None)
    }

    pub fn with_sandbox(
        user_dir: Option<PathBuf>,
        sandbox: Option<Arc<dyn SandboxLauncher>>,
    ) -> Self {
        Self {
            sandbox,
            state: Arc::new(Mutex::new(PluginRuntimeState::new(user_dir))),
            bridge: Arc::new(PluginRegistryBridge::new()),
            first_frame_ready: Arc::new(AtomicBool::new(false)),
        }
    }

    /// What confines the plugin hosts; without it none starts.
    pub fn sandbox(&self) -> Option<Arc<dyn SandboxLauncher>> {
        self.sandbox.clone()
    }

    /// Returns the shared L0 bridge implementing `NodePluginProvider`, `EditorCompletionProvider`,
    /// and `PluginApiBridge` for L4 `hikari-app` service injection.
    pub fn registry_bridge(&self) -> Arc<PluginRegistryBridge> {
        Arc::clone(&self.bridge)
    }

    pub fn node_plugin_provider(&self) -> Arc<dyn NodePluginProvider> {
        Arc::clone(&self.bridge) as Arc<dyn NodePluginProvider>
    }

    pub fn editor_completion_provider(&self) -> Arc<dyn EditorCompletionProvider> {
        Arc::clone(&self.bridge) as Arc<dyn EditorCompletionProvider>
    }

    /// Marks the first desktop frame as painted (Q1151), allowing lazy plugin activation.
    ///
    /// Never called under `--quit-after-first-frame`, preserving zero plugin-host spawns at startup.
    pub fn mark_first_frame_ready(&self) {
        self.first_frame_ready.store(true, Ordering::SeqCst);
    }

    pub fn is_first_frame_ready(&self) -> bool {
        self.first_frame_ready.load(Ordering::SeqCst)
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&PluginRuntimeState) -> R) -> R {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn with_state_mut<R>(
        &self,
        f: impl FnOnce(&mut PluginRuntimeState, &PluginRegistryBridge) -> R,
    ) -> R {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard, &self.bridge)
    }

    pub fn set_built_in_hotkeys(&self, map: HotkeyMap) {
        self.with_state_mut(|st, _| {
            st.built_in_hotkeys = map;
            st.shortcuts.resolve(&st.built_in_hotkeys);
        });
    }

    pub fn load_saved_shortcuts(&self, saved: &[SavedScriptBinding]) {
        self.with_state_mut(|st, _| {
            st.shortcuts.load_saved(saved);
            st.shortcuts.resolve(&st.built_in_hotkeys);
        });
    }

    pub fn set_plugin_shortcut(&self, command_id: &str, shortcut: &str) {
        self.with_state_mut(|st, _| {
            st.shortcuts
                .set_keys(command_id, HotkeyWindow::Global, shortcut);
            st.shortcuts.resolve(&st.built_in_hotkeys);
        });
    }

    pub fn clear_plugin_shortcut(&self, command_id: &str) {
        self.with_state_mut(|st, _| {
            st.shortcuts.clear_keys(command_id);
            st.shortcuts.resolve(&st.built_in_hotkeys);
        });
    }

    pub fn plugin_shortcut_entries(&self) -> Vec<ScriptCommandEntry> {
        self.with_state(|st| {
            st.shortcuts
                .entries()
                .into_iter()
                .filter(|e| e.kind == CustomShortcutKind::Plugin)
                .collect()
        })
    }

    /// Mirrors `plugin_id`'s enabled/disabled commands into the L2 [`KeymapHandle`] global (#2166).
    pub fn sync_plugin_shortcuts_to_keymap(&self, plugin_id: &str, cx: &mut App) {
        let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let commands = self.with_state(|st| {
            st.plugins
                .get(plugin_id)
                .filter(|p| p.enabled)
                .map(|p| {
                    p.manifest
                        .commands
                        .iter()
                        .map(|cmd| RegisteredPluginCommand {
                            id: format!("plugin.{plugin_id}.{}", cmd.id),
                            title: cmd.title.clone(),
                            plugin_name: p.name.clone(),
                            default_key: PluginRuntimeState::default_key_for(&p.manifest, &cmd.id),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        let prefix = format!("plugin.{plugin_id}.");
        keymap.update(cx, |km, cx| {
            km.unregister_plugin_commands(&prefix, cx);
            for cmd in commands {
                km.register_plugin_command(cmd, cx);
            }
        });
    }

    /// Syncs all enabled plugins' bounded SVG own icons into the global [`IconBridge`] (#1666).
    pub fn sync_own_icons_to_bridge(&self, cx: &App) {
        let Some(bridge) = IconBridge::try_global(cx) else {
            return;
        };
        let icons = self.with_state(|st| st.collect_plugin_own_icons());
        bridge.set_own_icons(icons);
    }
}
