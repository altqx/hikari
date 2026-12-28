use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{App, Global};
use hikari_hotkeys::{
    CustomShortcutKind, HotkeyMap, HotkeyWindow, RegisteredPluginCommand, SavedScriptBinding,
    ScriptCommandEntry, ScriptShortcutRegistry,
};
use hikari_minisign::parse_public_key;
use hikari_plugin_protocol::manifest::{
    DEFAULT_PANEL_ICON, Manifest, MinHikariVersion, Panel, PanelArea, PanelIcon, TrustTier,
    WebViewPanelSpec,
};
use hikari_plugin_protocol::project_plugins::{
    ProjectPlugins, missing_plugins, plugin_on, plugin_runs_anywhere,
};
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_protocol::surface::{input_values, panel_tree_problem};
use hikari_plugin_runtime::installer::keeps_its_key;
use hikari_plugin_runtime::marketplace::OfficialAuthor;
use hikari_plugin_runtime::popups::PopupController;
use hikari_plugin_runtime::process::HostLaunchConfig;
use hikari_plugin_runtime::registry_bridge::{PluginRegistryBridge, plugin_nodes_run};
use hikari_seams::{NodePluginProvider, SandboxLauncher};
use hikari_settings::WindowId;
use hikari_shell::KeymapHandle;
use hikari_theme::{IconBridge, IconManifest, plugin_icon_role};
use serde_json::{Map, Value};

use crate::package_files::read_package_file;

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
    pub tree: Option<Arc<Value>>,
    /// The current value of every input in `tree`, by widget id.
    pub values: Map<String, Value>,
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
    /// The user's own switch. A Project can say otherwise: see [`PluginRuntimeState::runs`].
    pub enabled: bool,
    /// Whether it stays stopped until the user reviewed what its changed files ask for.
    pub waits_for_review: bool,
    /// The HikariSub version it needs when this one is older. It stays stopped until then.
    pub needed_hikari: Option<MinHikariVersion>,
    pub is_dev: bool,
    pub official: bool,
    pub revoked_reason: Option<String>,
    /// The version the marketplace names in place of the revoked one; may be empty.
    pub last_good: String,
    /// The update that waits for the user; empty for none.
    pub held: String,
    pub auto_update: bool,
    /// Whether its AI tools marked as reading only run without asking.
    pub trust_tool_marks: bool,
    pub from_marketplace: bool,
    pub rollback_version: Option<String>,
    pub pinned_key: Option<String>,
    pub manifest: Manifest,
    pub package_root: PathBuf,
    pub data_dir: PathBuf,
    pub remembered_folders: Vec<RememberedFolder>,
    pub last_error: Option<String>,
    /// Why one of its programs wasn't started. The plugin itself may run.
    pub program_error: Option<String>,
    pub settings: Map<String, Value>,
    /// Its place in the order plugins were installed.
    pub installed: i64,
}

impl ManagedPluginSnapshot {
    /// Whether what the plugin brings shows in the app's own lists.
    pub fn shows_content(&self) -> bool {
        self.enabled && self.may_run() && self.keeps_its_key()
    }

    /// Whether its switch shows as on.
    pub fn is_switched_on(&self) -> bool {
        self.enabled && !self.waits_for_review && self.needed_hikari.is_none()
    }

    fn may_run(&self) -> bool {
        self.revoked_reason.is_none() && !self.waits_for_review && self.needed_hikari.is_none()
    }

    fn keeps_its_key(&self) -> bool {
        keeps_its_key(self.pinned_key.as_deref(), &self.manifest)
    }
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
        self.trust_tool_marks = installed.trust_tool_marks;
    }
}

const MAX_PLUGIN_ICON_BYTES: u64 = 256 * 1024;
const MANIFEST_ICON_KEY: &str = "__manifest__";

/// Resolves a plugin panel's icon into a `hikari_theme::IconBridge` role (`own:` or built-in),
/// falling back to `manifest.icon` and then `"plugins"` (#1666), also for a role HikariSub doesn't have.
pub fn resolved_panel_icon_role(plugin_id: &str, panel: &Panel, manifest: &Manifest) -> String {
    match manifest.panel_icon(panel) {
        PanelIcon::Own(own_id) => plugin_icon_role(plugin_id, &format!("own:{own_id}")),
        PanelIcon::Role(role) if IconManifest::global().exists(&role) => role,
        PanelIcon::Role(_) | PanelIcon::PluginIcon(_) => own_icon_role(plugin_id, manifest),
    }
}

fn own_icon_role(plugin_id: &str, manifest: &Manifest) -> String {
    let icon = &manifest.icon;
    if icon.starts_with("own:") {
        plugin_icon_role(plugin_id, icon)
    } else if icon.to_ascii_lowercase().ends_with(".svg") {
        plugin_icon_role(plugin_id, &format!("own:{MANIFEST_ICON_KEY}"))
    } else {
        DEFAULT_PANEL_ICON.to_owned()
    }
}

fn read_bounded_svg(root: &Path, relative: &str) -> Option<Vec<u8>> {
    if !relative.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    read_package_file(root, relative, MAX_PLUGIN_ICON_BYTES)
}

fn nodes_run(plugin: &ManagedPluginSnapshot) -> bool {
    plugin_nodes_run(
        &plugin.manifest,
        plugin.is_switched_on(),
        plugin.revoked_reason.is_some(),
        plugin.pinned_key.as_deref(),
    )
}

/// What the Project of a window says about plugins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowProject {
    /// Nothing of `plugins` applies without the user's trust.
    pub is_trusted: bool,
    pub plugins: ProjectPlugins,
}

impl WindowProject {
    /// The plugins it turns on or off, or whose settings it changes.
    pub(crate) fn names(&self, plugin: &str) -> bool {
        let listed = self.plugins.enabled.iter().chain(&self.plugins.disabled);
        listed
            .chain(self.plugins.settings.keys())
            .any(|id| id == plugin)
    }

    /// Whether it has something to say about plugins but isn't trusted.
    pub(crate) fn is_locked(&self) -> bool {
        let named = &self.plugins;
        let names_none =
            named.enabled.is_empty() && named.disabled.is_empty() && named.settings.is_empty();
        !self.is_trusted && !names_none
    }
}

pub struct PluginRuntimeState {
    windows: BTreeMap<WindowId, Option<WindowProject>>,
    pub user_dir: Option<PathBuf>,
    pub launches: BTreeMap<String, HostLaunchConfig>,
    pub shortcuts: ScriptShortcutRegistry,
    pub built_in_hotkeys: HotkeyMap,
    pub plugins: BTreeMap<String, ManagedPluginSnapshot>,
    pub status_items: BTreeMap<(String, String), StatusItemState>,
    pub widget_panels: BTreeMap<String, DeclarativePanelState>,
    pub webview_panels: BTreeMap<String, WebViewPanelSpec>,
    pub popups: PopupController,
    pub retired_built_ins: Vec<RetiredBuiltInPlugin>,
    pub network_enabled: bool,
    being_replaced: BTreeMap<String, Option<ManagedPluginSnapshot>>,
}

impl PluginRuntimeState {
    fn new(user_dir: Option<PathBuf>) -> Self {
        Self {
            windows: BTreeMap::new(),
            user_dir,
            launches: BTreeMap::new(),
            shortcuts: ScriptShortcutRegistry::new(),
            built_in_hotkeys: HotkeyMap::new(),
            plugins: BTreeMap::new(),
            status_items: BTreeMap::new(),
            widget_panels: BTreeMap::new(),
            webview_panels: BTreeMap::new(),
            popups: PopupController::new(),
            retired_built_ins: RetiredBuiltInPlugin::defaults(),
            network_enabled: false,
            being_replaced: BTreeMap::new(),
        }
    }

    pub(crate) fn window_project(&self, window: WindowId) -> Option<&WindowProject> {
        self.windows.get(&window)?.as_ref()
    }

    fn applied_in(&self, window: WindowId) -> Option<&ProjectPlugins> {
        self.window_project(window)
            .filter(|project| project.is_trusted)
            .map(|project| &project.plugins)
    }

    /// Whether the plugin is on in `window`, where its commands, panels and events show.
    pub fn is_on_in(&self, plugin: &ManagedPluginSnapshot, window: WindowId) -> bool {
        plugin.may_run() && plugin_on(&plugin.id, plugin.enabled, self.applied_in(window))
    }

    /// Whether the plugin is on in at least one window, so that its process runs.
    pub fn runs(&self, plugin: &ManagedPluginSnapshot) -> bool {
        let windows = self.windows.keys().map(|&window| self.applied_in(window));
        plugin.may_run() && plugin_runs_anywhere(&plugin.id, plugin.enabled, windows)
    }

    pub(crate) fn offers_content(&self, plugin: &ManagedPluginSnapshot) -> bool {
        self.runs(plugin) && plugin.keeps_its_key()
    }

    pub(crate) fn turned_off_by_project(&self, plugin: &str, window: WindowId) -> bool {
        self.applied_in(window)
            .is_some_and(|project| project.disabled.iter().any(|id| id == plugin))
    }

    pub(crate) fn missing_in(&self, window: WindowId) -> Vec<String> {
        let installed = self.listed_plugins();
        self.applied_in(window)
            .map(|project| missing_plugins(project, |id| installed.contains_key(id)))
            .unwrap_or_default()
    }

    pub(crate) fn absent_in(&self, plugin: &str) -> BTreeSet<WindowId> {
        let Some(plugin) = self.plugins.get(plugin) else {
            return BTreeSet::new();
        };
        let windows = self.windows.keys().copied();
        windows
            .filter(|&window| !self.is_on_in(plugin, window))
            .collect()
    }

    /// Takes over what the Projects of all main windows say. Gives the plugins that start or stop by it, or `None` when
    /// nothing changed.
    pub(crate) fn set_windows(
        &mut self,
        bridge: &PluginRegistryBridge,
        windows: BTreeMap<WindowId, Option<WindowProject>>,
    ) -> Option<Vec<String>> {
        if self.windows == windows {
            return None;
        }
        let running = |state: &Self| {
            let plugins = state.plugins.values();
            plugins
                .filter(|plugin| state.runs(plugin))
                .map(|plugin| plugin.id.clone())
                .collect::<BTreeSet<_>>()
        };
        let before = running(self);
        self.windows = windows;
        let changed: Vec<String> = before
            .symmetric_difference(&running(self))
            .cloned()
            .collect();
        for plugin in &changed {
            self.follow_switch(bridge, plugin);
        }
        Some(changed)
    }

    /// Registers what a running plugin brings. One that is off keeps at most its nodes, which follow the user's switch.
    fn follow_switch(&mut self, bridge: &PluginRegistryBridge, plugin_id: &str) {
        let Some(plugin) = self.plugins.get(plugin_id) else {
            return;
        };
        let plugin = plugin.clone();
        let runs = self.runs(&plugin);
        if runs {
            self.register_enabled_contributions(
                bridge,
                plugin_id,
                &plugin.name,
                &plugin.manifest,
                &plugin.package_root,
            );
        } else {
            self.unregister_plugin_contributions(bridge, plugin_id);
        }
        if !nodes_run(&plugin) {
            bridge.turn_nodes_off(&plugin.manifest);
        } else if !runs && !plugin.manifest.nodes.is_empty() {
            bridge.keep_nodes(&plugin.manifest, plugin.package_root.clone());
        }
        self.shortcuts.resolve(&self.built_in_hotkeys);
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
    }

    /// Takes over the panels of an installed plugin, on or off, so that each keeps its place in the layout.
    fn register_panels(&mut self, plugin: &ManagedPluginSnapshot) {
        let (plugin_id, manifest) = (plugin.id.as_str(), &plugin.manifest);
        self.forget_panels(plugin_id);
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
                        minimum_size: (160, 120),
                        tree: None,
                        values: Map::new(),
                    },
                );
            } else if let Some(mut spec) =
                panel.web_view_spec(manifest, plugin.package_root.clone())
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
        snapshot.package_root = package_root;
        match launch {
            Some(launch) => self.launches.insert(plugin_id.clone(), launch),
            None => self.launches.remove(&plugin_id),
        };
        self.register_panels(&snapshot);
        self.plugins.insert(plugin_id.clone(), snapshot);
        self.follow_switch(bridge, &plugin_id);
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
        self.follow_switch(bridge, plugin_id);
    }

    /// Collects bounded, symlink-free SVG bytes for every running plugin's `contributes.icons`
    /// and SVG `manifest.icon` ready for `hikari_theme::IconBridge::set_own_icons` (#1666).
    pub fn collect_plugin_own_icons(&self) -> HashMap<String, Vec<u8>> {
        let mut out = HashMap::new();
        for plugin in self.plugins.values().filter(|plugin| self.runs(plugin)) {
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
    }

    fn forget_panels(&mut self, plugin_id: &str) {
        self.widget_panels.retain(|_, p| p.plugin_id != plugin_id);
        self.webview_panels.retain(|_, p| p.plugin_id != plugin_id);
    }

    /// How to start each plugin that is on and has code.
    pub fn wanted_processes(&self) -> BTreeMap<String, HostLaunchConfig> {
        self.launches
            .iter()
            .filter(|(id, _)| self.plugins.get(*id).is_some_and(|p| self.runs(p)))
            .map(|(id, launch)| (id.clone(), launch.clone()))
            .collect()
    }

    /// Drops what a plugin showed while it ran.
    pub fn forget_running(&mut self, plugin_id: &str) {
        self.status_items.retain(|(pid, _), _| pid != plugin_id);
        for panel in self.widget_panels.values_mut() {
            if panel.plugin_id == plugin_id {
                panel.values.clear();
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
        self.forget_panels(plugin_id);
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

    pub(crate) fn is_being_replaced(&self, plugin_id: &str) -> bool {
        self.being_replaced.contains_key(plugin_id)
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
        panel.values = match input_values(&tree) {
            Value::Object(values) => values,
            _ => Map::new(),
        };
        panel.tree = Some(Arc::new(tree));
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

    pub fn set_plugin_setting(&mut self, plugin_id: &str, key: String, value: Value) -> bool {
        let Some(p) = self.plugins.get_mut(plugin_id) else {
            return false;
        };
        p.settings.insert(key, value);
        true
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
        let icon_role = own_icon_role(plugin_id, &manifest);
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
            installed: installed.installed,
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
            waits_for_review: false,
            needed_hikari: None,
            is_dev: installed.source == Source::Dev,
            official: OfficialAuthor::hikarisub().owns(
                plugin_id,
                installed.key.as_deref().and_then(parse_public_key),
            ),
            revoked_reason: None,
            last_good: String::new(),
            held: String::new(),
            auto_update: true,
            trust_tool_marks: false,
            from_marketplace: installed.source == Source::Marketplace,
            rollback_version: (!installed.previous.is_empty()).then(|| installed.previous.clone()),
            pinned_key: installed.key.clone(),
            manifest,
            package_root: PathBuf::new(),
            data_dir,
            remembered_folders,
            last_error: None,
            program_error: None,
            settings: installed.settings.clone(),
        }
    }
}

/// Process-wide GPUI global hosting the plugin state, `PluginRegistryBridge` and `ScriptShortcutRegistry`.
///
/// L4 `hikari-app` extracts `registry_bridge()` to wire `NodePluginProvider`
/// with zero L3↔L3 coupling.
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

    /// Returns the shared L0 bridge implementing `NodePluginProvider`
    /// for L4 `hikari-app` service injection.
    pub fn registry_bridge(&self) -> Arc<PluginRegistryBridge> {
        Arc::clone(&self.bridge)
    }

    pub fn node_plugin_provider(&self) -> Arc<dyn NodePluginProvider> {
        Arc::clone(&self.bridge) as Arc<dyn NodePluginProvider>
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

    pub(crate) fn sync_all_plugin_shortcuts_to_keymap(&self, cx: &mut App) {
        let plugins: Vec<String> = self.with_state(|st| st.plugins.keys().cloned().collect());
        for plugin in plugins {
            self.sync_plugin_shortcuts_to_keymap(&plugin, cx);
        }
    }

    /// Mirrors `plugin_id`'s enabled/disabled commands into the L2 [`KeymapHandle`] global (#2166).
    pub fn sync_plugin_shortcuts_to_keymap(&self, plugin_id: &str, cx: &mut App) {
        let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let commands = self.with_state(|st| {
            st.plugins
                .get(plugin_id)
                .filter(|p| st.runs(p))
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

#[cfg(test)]
mod tests {
    use hikari_plugin_protocol::manifest::NodeContribution;

    use super::*;

    const PLUGIN: &str = "com.example.checker";
    const FIRST: WindowId = WindowId(0);
    const SECOND: WindowId = WindowId(1);

    fn project(is_trusted: bool, enabled: &[&str], disabled: &[&str]) -> Option<WindowProject> {
        let ids = |ids: &[&str]| ids.iter().map(|&id| id.to_owned()).collect();
        Some(WindowProject {
            is_trusted,
            plugins: ProjectPlugins {
                enabled: ids(enabled),
                disabled: ids(disabled),
                settings: BTreeMap::new(),
            },
        })
    }

    #[test]
    fn an_unknown_panel_icon_falls_back_to_the_plugins_own() {
        let role = |panel: &str, icon: &str| {
            let panel = Panel {
                id: "checks".into(),
                title: "Checks".into(),
                icon: panel.into(),
                area: PanelArea::Right,
                qml: String::new(),
                entry: String::new(),
            };
            let manifest = Manifest {
                icon: icon.into(),
                ..Default::default()
            };
            resolved_panel_icon_role(PLUGIN, &panel, &manifest)
        };
        assert_eq!(role("styles", "icon.svg"), "styles");
        let own = plugin_icon_role(PLUGIN, "own:__manifest__");
        assert_eq!(role("no-such-role", "icon.svg"), own);
        assert_eq!(role("no-such-role", "icon.png"), DEFAULT_PANEL_ICON);
    }

    #[test]
    fn only_a_trusted_project_switches_plugins_and_only_in_its_window() {
        let rt = PluginRuntimeGlobal::new(None);
        let manifest = Manifest {
            id: PLUGIN.into(),
            ..Default::default()
        };
        let installed = InstalledPlugin::default();
        let mut plugin =
            PluginRuntimeState::snapshot_from_installed(PLUGIN, &installed, manifest, "/d".into());
        plugin.enabled = false;
        rt.with_state_mut(|st, bridge| {
            st.register_plugin(bridge, plugin.clone(), "/p".into(), None);
            let mut open = |first, second| {
                st.set_windows(bridge, BTreeMap::from([(FIRST, first), (SECOND, second)]));
                let known = &st.plugins[PLUGIN];
                let on_in = |window| st.is_on_in(known, window);
                (st.runs(known), on_in(FIRST), on_in(SECOND))
            };
            let on = || project(true, &[PLUGIN], &[]);
            let off = || project(true, &[], &[PLUGIN]);
            assert_eq!(
                open(project(false, &[PLUGIN], &[]), None),
                (false, false, false)
            );
            assert_eq!(open(on(), off()), (true, true, false));
            assert_eq!(open(off(), None), (false, false, false));

            open(on(), None);
            assert_eq!(st.absent_in(PLUGIN), BTreeSet::from([SECOND]));
            plugin.waits_for_review = true;
            st.register_plugin(bridge, plugin.clone(), "/p".into(), None);
            assert!(!st.runs(&st.plugins[PLUGIN]), "not reviewed yet");
            plugin.waits_for_review = false;
            plugin.revoked_reason = Some("harmful".into());
            st.register_plugin(bridge, plugin, "/p".into(), None);
            assert!(!st.runs(&st.plugins[PLUGIN]), "revoked");
        });
    }

    #[test]
    fn a_plugin_the_project_turns_off_keeps_its_nodes_and_the_place_of_its_panels() {
        let root = std::env::temp_dir().join(format!("hikari-kept-nodes-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("glow.lua"), "out = size").unwrap();
        let rt = PluginRuntimeGlobal::new(None);
        let manifest = Manifest {
            id: PLUGIN.into(),
            nodes: vec![NodeContribution {
                id: "glow".into(),
                title: "Glow".into(),
                summary: String::new(),
                file: "glow.lua".into(),
                inputs: Vec::new(),
                outputs: Vec::new(),
            }],
            panels: vec![Panel {
                id: "marks".into(),
                title: "Marks".into(),
                icon: String::new(),
                area: PanelArea::Right,
                qml: String::new(),
                entry: String::new(),
            }],
            ..Default::default()
        };
        let installed = InstalledPlugin::default();
        let mut plugin =
            PluginRuntimeState::snapshot_from_installed(PLUGIN, &installed, manifest, "/d".into());
        plugin.enabled = true;
        rt.with_state_mut(|st, bridge| {
            st.register_plugin(bridge, plugin, root.clone(), None);
            let off = BTreeMap::from([(FIRST, project(true, &[], &[PLUGIN]))]);
            assert_eq!(st.set_windows(bridge, off), Some(vec![PLUGIN.to_owned()]));
            assert_eq!(bridge.list_nodes().nodes.len(), 1);
            assert!(
                st.widget_panels
                    .contains_key(&format!("plugin:{PLUGIN}/marks"))
            );
            st.set_plugin_enabled(bridge, PLUGIN, false);
            assert!(bridge.list_nodes().nodes.is_empty());
        });
        std::fs::remove_dir_all(&root).unwrap();
    }
}
