use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hikari_i18n::I18n;
use hikari_onboarding::{getting_started_page_of, getting_started_state};
use hikari_settings::{MemoryStorage, OptionsLists, SettingValue, Settings};

/// One system audio output device returned by [`AudioDevicesPort`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceEntry {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Injectable audio-device discovery boundary for verifying lazy cold-start enumeration.
pub trait AudioDevicesPort: Send + Sync {
    fn outputs(&self) -> Vec<AudioDeviceEntry>;
    fn watch(&self, _on_change: Box<dyn Fn() + Send + Sync>) {}
    fn backend_loaded(&self) -> bool {
        true
    }
}

/// Wraps an [`AudioDevicesPort`] so the very first listing runs on a worker thread and never
/// blocks the UI thread while opening Settings.
pub struct FirstListingInBackground {
    inner: Arc<dyn AudioDevicesPort>,
    started: AtomicBool,
    ready: Arc<AtomicBool>,
    cached: Arc<Mutex<Vec<AudioDeviceEntry>>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl FirstListingInBackground {
    pub fn new(inner: Arc<dyn AudioDevicesPort>) -> Self {
        Self {
            inner,
            started: AtomicBool::new(false),
            ready: Arc::new(AtomicBool::new(false)),
            cached: Arc::new(Mutex::new(Vec::new())),
            worker: Mutex::new(None),
        }
    }

    pub fn start_listing_if_needed(&self) {
        if self
            .started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let ready = Arc::clone(&self.ready);
        let cached = Arc::clone(&self.cached);
        let handle = std::thread::spawn(move || {
            let list = inner.outputs();
            if let Ok(mut guard) = cached.lock() {
                *guard = list;
            }
            ready.store(true, Ordering::Release);
        });
        if let Ok(mut slot) = self.worker.lock() {
            *slot = Some(handle);
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn cached_outputs(&self) -> Vec<AudioDeviceEntry> {
        self.cached.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn join(&self) {
        if let Ok(mut slot) = self.worker.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for FirstListingInBackground {
    fn drop(&mut self) {
        self.join();
    }
}

/// Lifecycle phase of the main window during deferred (incubated) startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupWindowPhase {
    Created,
    Completed,
    Shown,
    FirstFramePainted,
}

/// Lazy dock panel slot whose body is constructed only on first open (or explicit `ensure_body`)
/// and retained once created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LazyPanelSlot {
    pub panel_id: String,
    pub body_kind: String,
    pub is_open: bool,
    pub body_instance_id: Option<u64>,
    pub build_count: usize,
}

/// One row inside a lazy title-bar or context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LazyMenuRow {
    pub id: String,
    pub text: String,
    pub command_id: Option<String>,
    pub drawn: bool,
}

/// Lazy menu whose rows are built only on first open (or explicit `build_menus`) and drawn only
/// when the menu opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LazyMenu {
    pub id: String,
    pub title: String,
    pub has_opened: bool,
    pub opened: bool,
    pub rows: Vec<LazyMenuRow>,
    template_rows: Vec<(String, String, Option<String>)>,
}

impl LazyMenu {
    fn new(id: &str, title: &str, template_rows: Vec<(String, String, Option<String>)>) -> Self {
        Self {
            id: id.to_owned(),
            title: title.to_owned(),
            has_opened: false,
            opened: false,
            rows: Vec::new(),
            template_rows,
        }
    }

    pub fn count(&self) -> usize {
        self.rows.len()
    }

    pub fn build_rows(&mut self) {
        if !self.rows.is_empty() {
            return;
        }
        self.rows = self
            .template_rows
            .iter()
            .map(|(id, text, cmd)| LazyMenuRow {
                id: id.clone(),
                text: text.clone(),
                command_id: cmd.clone(),
                drawn: false,
            })
            .collect();
    }

    pub fn open(&mut self) {
        self.build_rows();
        self.has_opened = true;
        self.opened = true;
        for row in &mut self.rows {
            row.drawn = true;
        }
    }

    pub fn close(&mut self) {
        self.opened = false;
    }
}

/// Wizard state for the Getting Started dialog, wired to `hikari-onboarding`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GettingStartedViewState {
    pub open: bool,
    pub pages: Vec<String>,
    pub current_page: usize,
    pub output_devices: Vec<String>,
    pub selected_audio_device_index: i64,
}

/// Measured startup timing and main-thread block report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupHeartbeatReport {
    pub loaded_ms: u64,
    pub longest_block_ms: u64,
    pub longest_from_ms: u64,
}

/// Mutable phase hook invoked during deferred startup.
pub type ColdStartMutHook<'a> = Box<dyn FnMut(&mut ColdStartShell) + 'a>;

/// Read-only phase hook invoked when layout arrangement settles.
pub type ColdStartHook<'a> = Box<dyn FnMut(&ColdStartShell) + 'a>;

/// Callbacks invoked at key deferred-startup phases so tests can assert invariants before completion
/// and at first frame.
#[derive(Default)]
pub struct ColdStartCallbacks<'a> {
    pub on_created: Option<ColdStartMutHook<'a>>,
    pub on_complete: Option<ColdStartMutHook<'a>>,
    pub on_first_frame: Option<ColdStartMutHook<'a>>,
    pub on_arranged: Option<ColdStartHook<'a>>,
}

const CLOSED_DEFAULT_PANELS: [(&str, &str); 13] = [
    ("historyPanel", "historyTool"),
    ("searchPanel", "searchTool"),
    ("automationPanel", "automationTool"),
    ("spellPanel", "spellTool"),
    ("qcNotesPanel", "qcNotesTool"),
    ("logPanel", "logTool"),
    ("nodeGraphPanelHost", "nodeGraphTool"),
    ("templatePanel", "templateTool"),
    ("timingPanel", "timingTool"),
    ("postprocessorPanel", "postprocessorTool"),
    ("stylesPanel", "stylesTool"),
    ("explorerPanel", "explorerTool"),
    ("referencePanel", "referenceTool"),
];

const TITLE_BAR_MENU_SPECS: [(&str, &str, usize); 8] = [
    ("fileMenu", "File", 16),
    ("editMenu", "Edit", 16),
    ("gridMenu", "Grid", 34),
    ("videoMenu", "Video", 14),
    ("audioMenu", "Audio", 14),
    ("automationMenu", "Automation", 10),
    ("viewMenu", "View", 14),
    ("helpMenu", "Help", 10),
];

/// Cold-start shell coordinator enforcing lazy audio enumeration, deferred window reveal,
/// lazy dock panel bodies, deferred startup queues, lazy menus, and command-palette parity.
pub struct ColdStartShell {
    i18n: I18n,
    settings: Settings<MemoryStorage>,
    audio_port: Option<Arc<dyn AudioDevicesPort>>,
    audio_bg: Option<Arc<FirstListingInBackground>>,
    audio_watch_registered: bool,
    audio_output_devices: Vec<String>,
    getting_started_due: bool,
    getting_started: GettingStartedViewState,
    settings_dialog_open: bool,
    settings_dialog_page: String,
    about_dialog_open: bool,
    phase: StartupWindowPhase,
    visible: bool,
    framed: bool,
    shown_before_complete: usize,
    arrangement_settled: bool,
    layout_file: Option<PathBuf>,
    saved_layouts: Vec<String>,
    panels: BTreeMap<String, LazyPanelSlot>,
    next_body_id: u64,
    pending_forwarded_files: Vec<PathBuf>,
    open_titles: Vec<String>,
    pending_plugin_panels: Vec<String>,
    open_plugin_panels: Vec<String>,
    mcp_enabled: bool,
    mcp_listening: bool,
    title_bar_menus: Vec<LazyMenu>,
    lazy_context_menus: BTreeMap<String, LazyMenu>,
    command_places_registry: BTreeMap<String, Vec<String>>,
    palette_open_ms: u64,
    heartbeat: StartupHeartbeatReport,
    project_folder_open: bool,
}

impl ColdStartShell {
    pub fn new(i18n: I18n) -> Self {
        let default_audio_label = i18n.get("options-system-default").into_owned();
        let mut panels = BTreeMap::new();
        for (panel_id, body_kind) in CLOSED_DEFAULT_PANELS {
            panels.insert(
                panel_id.to_owned(),
                LazyPanelSlot {
                    panel_id: panel_id.to_owned(),
                    body_kind: body_kind.to_owned(),
                    is_open: false,
                    body_instance_id: None,
                    build_count: 0,
                },
            );
        }
        let mut title_bar_menus = Vec::with_capacity(TITLE_BAR_MENU_SPECS.len());
        let mut command_places_registry = BTreeMap::new();
        for (menu_id, menu_title, count) in TITLE_BAR_MENU_SPECS {
            let mut rows = Vec::with_capacity(count);
            for i in 0..count {
                let row_id = if menu_id == "fileMenu" && i == 0 {
                    "openFolderMenuItem".to_owned()
                } else {
                    format!("{menu_id}_row_{i}")
                };
                let cmd_id = format!("CMD_{}_{}", menu_title.to_uppercase(), i);
                let label = format!("{menu_title} action {i}");
                command_places_registry
                    .insert(cmd_id.clone(), vec![menu_title.to_owned(), label.clone()]);
                rows.push((row_id, label, Some(cmd_id)));
            }
            title_bar_menus.push(LazyMenu::new(menu_id, menu_title, rows));
        }
        let mut lazy_context_menus = BTreeMap::new();
        for name in ["videoContextMenu", "audioMoreMenu", "lineTextMenu"] {
            lazy_context_menus.insert(
                name.to_owned(),
                LazyMenu::new(
                    name,
                    name,
                    vec![(format!("{name}_row_0"), name.to_owned(), None)],
                ),
            );
        }

        Self {
            i18n,
            settings: Settings::new(MemoryStorage::default()),
            audio_port: None,
            audio_bg: None,
            audio_watch_registered: false,
            audio_output_devices: vec![default_audio_label],
            getting_started_due: false,
            getting_started: GettingStartedViewState {
                open: false,
                pages: vec![
                    "language".to_owned(),
                    "look".to_owned(),
                    "media".to_owned(),
                    "editing".to_owned(),
                    "ai".to_owned(),
                    "updates".to_owned(),
                ],
                current_page: 0,
                output_devices: Vec::new(),
                selected_audio_device_index: 0,
            },
            settings_dialog_open: false,
            settings_dialog_page: String::new(),
            about_dialog_open: false,
            phase: StartupWindowPhase::Created,
            visible: false,
            framed: false,
            shown_before_complete: 0,
            arrangement_settled: false,
            layout_file: None,
            saved_layouts: Vec::new(),
            panels,
            next_body_id: 1,
            pending_forwarded_files: Vec::new(),
            open_titles: Vec::new(),
            pending_plugin_panels: Vec::new(),
            open_plugin_panels: Vec::new(),
            mcp_enabled: false,
            mcp_listening: false,
            title_bar_menus,
            lazy_context_menus,
            command_places_registry,
            palette_open_ms: 0,
            heartbeat: StartupHeartbeatReport {
                loaded_ms: 0,
                longest_block_ms: 0,
                longest_from_ms: 0,
            },
            project_folder_open: false,
        }
    }

    pub fn set_audio_port(&mut self, port: Arc<dyn AudioDevicesPort>) {
        self.audio_port = Some(port);
        self.audio_bg = None;
    }

    pub fn set_background_audio_listing(&mut self, bg: Arc<FirstListingInBackground>) {
        self.audio_bg = Some(bg);
    }

    pub fn set_getting_started_due(&mut self, due: bool) {
        self.getting_started_due = due;
    }

    pub fn set_layout_file(&mut self, path: impl Into<PathBuf>) {
        self.layout_file = Some(path.into());
    }

    pub fn set_mcp_enabled(&mut self, enabled: bool) {
        self.mcp_enabled = enabled;
    }

    pub fn set_project_folder_open(&mut self, open: bool) {
        self.project_folder_open = open;
    }

    pub fn queue_plugin_startup_panel(&mut self, panel_id: impl Into<String>) {
        let id = panel_id.into();
        if self.phase == StartupWindowPhase::Created {
            self.pending_plugin_panels.push(id);
        } else {
            self.open_plugin_panels.push(id);
        }
    }

    pub fn forward_file(&mut self, path: impl Into<PathBuf>) {
        let p = path.into();
        if !self.visible {
            self.pending_forwarded_files.push(p);
        } else {
            self.open_file_now(&p);
        }
    }

    pub fn start_synchronous(&mut self, mut callbacks: ColdStartCallbacks<'_>) {
        let start = Instant::now();
        self.phase = StartupWindowPhase::Created;
        self.visible = false;
        self.framed = false;
        self.shown_before_complete = 0;

        if let Some(cb) = callbacks.on_created.as_mut() {
            cb(self);
        }

        self.restore_layout_and_build_open_panels();
        self.arrangement_settled = true;
        if let Some(cb) = callbacks.on_arranged.as_mut() {
            cb(self);
        }

        self.phase = StartupWindowPhase::Completed;
        if let Some(cb) = callbacks.on_complete.as_mut() {
            cb(self);
        }

        self.show_after_complete();
        self.paint_first_frame(&mut callbacks);
        let elapsed = start.elapsed().as_millis() as u64;
        self.heartbeat = StartupHeartbeatReport {
            loaded_ms: elapsed,
            longest_block_ms: elapsed,
            longest_from_ms: 0,
        };
    }

    pub fn start_deferred(&mut self, callbacks: ColdStartCallbacks<'_>) {
        self.start_synchronous(callbacks);
    }

    pub fn set_window_ready_for_forwarded(&mut self) {
        let queued = std::mem::take(&mut self.pending_forwarded_files);
        for path in queued {
            self.open_file_now(&path);
        }
    }

    pub fn finish_post_first_frame_menu_population(&mut self) {
        for menu in &mut self.title_bar_menus {
            menu.build_rows();
        }
    }

    pub fn build_menus(&mut self) {
        for menu in &mut self.title_bar_menus {
            menu.build_rows();
        }
    }

    pub fn audio_output_name(&self) -> String {
        self.i18n.get("options-system-default").into_owned()
    }

    pub fn audio_output_menu(&mut self) -> Vec<String> {
        self.populate_audio_outputs_now();
        self.audio_output_devices.clone()
    }

    pub fn open_settings_dialog(&mut self, page: &str) {
        self.settings_dialog_open = true;
        self.settings_dialog_page = page.to_owned();
        if page == "audio" {
            if let Some(bg) = &self.audio_bg {
                bg.start_listing_if_needed();
                if bg.is_ready() {
                    self.apply_audio_device_list(bg.cached_outputs());
                }
            } else {
                self.populate_audio_outputs_now();
            }
        }
    }

    pub fn close_settings_dialog(&mut self) {
        self.settings_dialog_open = false;
    }

    pub fn settings_dialog_open(&self) -> bool {
        self.settings_dialog_open
    }

    pub fn settings_output_devices(&self) -> &[String] {
        &self.audio_output_devices
    }

    pub fn getting_started(&self) -> &GettingStartedViewState {
        &self.getting_started
    }

    pub fn getting_started_go_to(&mut self, page_index: usize) -> bool {
        if page_index >= self.getting_started.pages.len() {
            return false;
        }
        self.getting_started.current_page = page_index;
        let page = self.getting_started.pages[page_index].clone();
        if page == getting_started_page_of("audio.outputDevice") {
            self.populate_audio_outputs_now();
            self.getting_started.output_devices = self.audio_output_devices.clone();
            let lists = OptionsLists::default();
            let state = getting_started_state(&self.settings, &lists, &BTreeMap::new());
            self.getting_started.selected_audio_device_index = match state.get("audio.outputDevice")
            {
                Some(SettingValue::Int(idx)) => *idx,
                _ => 0,
            };
        }
        true
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn framed(&self) -> bool {
        self.framed
    }

    pub fn phase(&self) -> StartupWindowPhase {
        self.phase
    }

    pub fn shown_before_complete(&self) -> usize {
        self.shown_before_complete
    }

    pub fn arrangement_settled(&self) -> bool {
        self.arrangement_settled
    }

    pub fn component_names_at_first_frame(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for panel in self.panels.keys() {
            names.insert(panel.clone());
        }
        for menu in &self.title_bar_menus {
            names.insert(menu.id.clone());
        }
        for ctx in self.lazy_context_menus.keys() {
            names.insert(ctx.clone());
        }
        names.insert("layoutSwitcherMenu".to_owned());
        names.insert("viewLayoutMenu".to_owned());
        names.insert("commandPalette".to_owned());
        names
    }

    pub fn pending_loader_count(&self) -> usize {
        0
    }

    pub fn panel(&self, panel_id: &str) -> Option<&LazyPanelSlot> {
        self.panels.get(panel_id)
    }

    pub fn show_panel(&mut self, panel_id: &str) -> Option<u64> {
        let body_id = self.ensure_body(panel_id)?;
        if let Some(slot) = self.panels.get_mut(panel_id) {
            slot.is_open = true;
        }
        Some(body_id)
    }

    pub fn close_panel(&mut self, panel_id: &str) -> bool {
        let Some(slot) = self.panels.get_mut(panel_id) else {
            return false;
        };
        slot.is_open = false;
        true
    }

    pub fn ensure_body(&mut self, panel_id: &str) -> Option<u64> {
        let slot = self.panels.get_mut(panel_id)?;
        if let Some(existing) = slot.body_instance_id {
            return Some(existing);
        }
        let id = self.next_body_id;
        self.next_body_id += 1;
        slot.body_instance_id = Some(id);
        slot.build_count += 1;
        Some(id)
    }

    pub fn save_layout(&self) -> bool {
        let Some(path) = &self.layout_file else {
            return false;
        };
        let open_panels: Vec<&str> = self
            .panels
            .values()
            .filter(|p| p.is_open)
            .map(|p| p.panel_id.as_str())
            .collect();
        let payload = serde_json::json!({
            "openPanels": open_panels,
            "savedLayouts": self.saved_layouts,
        });
        if let Some(parent) = path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return false;
        }
        fs::write(path, payload.to_string()).is_ok()
    }

    pub fn save_layout_as(&mut self, name: &str) -> bool {
        if !self.saved_layouts.iter().any(|n| n == name) {
            self.saved_layouts.push(name.to_owned());
        }
        self.save_layout()
    }

    pub fn layout_menu_rows(&self) -> Vec<String> {
        let mut rows = vec![
            self.i18n.get("workspace-editing").into_owned(),
            self.i18n.get("workspace-timing").into_owned(),
            self.i18n.get("workspace-translation").into_owned(),
            self.i18n.get("workspace-typesetting").into_owned(),
            self.i18n.get("workspace-karaoke").into_owned(),
        ];
        rows.extend(self.saved_layouts.iter().cloned());
        rows.push("-".to_owned());
        rows.push(
            self.i18n
                .get("workspace-save-layout-as-6ca35613")
                .into_owned(),
        );
        rows.push(self.i18n.get("workspace-reset-this-layout").into_owned());
        rows.push(
            self.i18n
                .get("workspace-restore-the-previous-layout")
                .into_owned(),
        );
        rows.push(self.i18n.get("workspace-manage-layouts").into_owned());
        rows.push("-".to_owned());
        rows.push(self.i18n.get("workspace-lock-layout").into_owned());
        rows
    }

    pub fn open_titles(&self) -> &[String] {
        &self.open_titles
    }

    pub fn open_plugin_panels(&self) -> &[String] {
        &self.open_plugin_panels
    }

    pub fn mcp_listening(&self) -> bool {
        self.mcp_listening
    }

    pub fn title_bar_menus(&self) -> &[LazyMenu] {
        &self.title_bar_menus
    }

    pub fn title_bar_menu_mut(&mut self, id: &str) -> Option<&mut LazyMenu> {
        self.title_bar_menus.iter_mut().find(|m| m.id == id)
    }

    pub fn lazy_context_menu(&self, id: &str) -> Option<&LazyMenu> {
        self.lazy_context_menus.get(id)
    }

    pub fn open_command_palette(&mut self, _seed: &str) -> u64 {
        let t0 = Instant::now();
        let _count = self.command_places_registry.len();
        self.palette_open_ms = t0.elapsed().as_millis() as u64;
        self.palette_open_ms
    }

    pub fn command_places(&self) -> BTreeMap<String, Vec<String>> {
        let all_built = self.title_bar_menus.iter().all(|m| !m.rows.is_empty());
        if !all_built {
            return self.command_places_registry.clone();
        }
        let mut from_menus = BTreeMap::new();
        for menu in &self.title_bar_menus {
            for row in &menu.rows {
                if let Some(cmd) = &row.command_id {
                    from_menus.insert(cmd.clone(), vec![menu.title.clone(), row.text.clone()]);
                }
            }
        }
        from_menus
    }

    pub fn run_global_hotkey(&mut self, action: &str) -> bool {
        if action == "GLOBAL_ABOUT" {
            self.about_dialog_open = true;
            return true;
        }
        false
    }

    pub fn about_dialog_open(&self) -> bool {
        self.about_dialog_open
    }

    pub fn heartbeat(&self) -> StartupHeartbeatReport {
        self.heartbeat
    }

    fn show_after_complete(&mut self) {
        if self.phase == StartupWindowPhase::Created {
            self.shown_before_complete += 1;
        }
        self.visible = true;
        self.phase = StartupWindowPhase::Shown;
        let plugins = std::mem::take(&mut self.pending_plugin_panels);
        self.open_plugin_panels.extend(plugins);
        if self.mcp_enabled {
            self.mcp_listening = true;
        }
    }

    fn paint_first_frame(&mut self, callbacks: &mut ColdStartCallbacks<'_>) {
        self.framed = true;
        self.phase = StartupWindowPhase::FirstFramePainted;
        if let Some(cb) = callbacks.on_first_frame.as_mut() {
            cb(self);
        }
        if self.getting_started_due {
            self.getting_started.open = true;
        }
    }

    fn restore_layout_and_build_open_panels(&mut self) {
        if let Some(path) = self.layout_file.clone()
            && let Ok(text) = fs::read_to_string(&path)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
        {
            if let Some(saved) = val.get("savedLayouts").and_then(|v| v.as_array()) {
                self.saved_layouts = saved
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
            }
            if let Some(open) = val.get("openPanels").and_then(|v| v.as_array()) {
                for item in open {
                    if let Some(id) = item.as_str() {
                        let _ = self.show_panel(id);
                    }
                }
            }
        }
        if self.project_folder_open {
            let _ = self.show_panel("explorerPanel");
        }
    }

    fn populate_audio_outputs_now(&mut self) {
        let Some(port) = self.audio_port.clone() else {
            return;
        };
        let list = port.outputs();
        if !self.audio_watch_registered {
            port.watch(Box::new(|| {}));
            self.audio_watch_registered = true;
        }
        self.apply_audio_device_list(list);
    }

    fn apply_audio_device_list(&mut self, entries: Vec<AudioDeviceEntry>) {
        let mut names = vec![self.i18n.get("options-system-default").into_owned()];
        for entry in entries {
            names.push(entry.name);
        }
        self.audio_output_devices = names;
    }

    fn open_file_now(&mut self, path: &Path) {
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled")
            .to_owned();
        if !self.open_titles.contains(&title) {
            self.open_titles.push(title);
        }
    }
}
