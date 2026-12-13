use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, MouseDownEvent,
    Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_automation::{
    AutomationRegistry, BUILTIN_KARAOKE_TEMPLATER, RegisteredScript, is_builtin_script,
    script_file_name,
};
use hikari_dock::DockPanelMeta;
use hikari_i18n::I18n;
use hikari_lua_protocol::{ScriptFilter, ScriptInfo, ScriptMacro, ScriptState, ScriptStatus};
use hikari_shell::{
    EmptyStateView, I18nEntity, LocaleChanged, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::ThemeMetrics;

pub const PANEL_AUTOMATION: &str = "hikari.automation";
pub const AUTOMATION_PANEL_MIN_WIDTH: f32 = 260.0;

thread_local! {
    static PANEL_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

fn tr(id: &str) -> String {
    PANEL_I18N.with(|cell| cell.get_or_init(I18n::bundled).get(id).into_owned())
}

pub fn automation_panel_meta() -> DockPanelMeta {
    DockPanelMeta::new(PANEL_AUTOMATION, tr("automation-automation"))
}

pub fn automation_panel_meta_with_i18n(i18n: &I18n) -> DockPanelMeta {
    DockPanelMeta::new(PANEL_AUTOMATION, i18n.get("automation-automation"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptRowState {
    Loading,
    Ready,
    Running,
    Failed,
    Unavailable,
    Disabled,
}

impl ScriptRowState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Failed => "failed",
            Self::Unavailable => "unavailable",
            Self::Disabled => "disabled",
        }
    }

    pub const fn badge_visible(self) -> bool {
        matches!(
            self,
            Self::Loading | Self::Running | Self::Failed | Self::Unavailable
        )
    }

    pub fn from_protocol(state: ScriptState) -> Self {
        match state {
            ScriptState::Loading => Self::Loading,
            ScriptState::Ready => Self::Ready,
            ScriptState::Running => Self::Running,
            ScriptState::LoadFailed => Self::Failed,
            ScriptState::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroRow {
    pub script_path: String,
    pub ordinal: usize,
    pub name: String,
    pub description: String,
    pub alias: String,
    pub enabled: bool,
    pub has_validate: bool,
    pub has_is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRow {
    pub path: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub state: ScriptRowState,
    pub error: String,
    pub generation: u64,
    pub built_in: bool,
    pub autoload: bool,
    pub autoload_enabled: bool,
    pub macros: Vec<MacroRow>,
    pub filters: Vec<ScriptFilter>,
}

impl ScriptRow {
    pub fn show_enabled_checkbox(&self) -> bool {
        self.autoload && !self.built_in
    }

    pub fn enabled_checkbox_interactive(&self) -> bool {
        self.show_enabled_checkbox() && self.state != ScriptRowState::Loading
    }

    pub fn show_reload_button(&self) -> bool {
        self.state != ScriptRowState::Disabled
    }

    pub fn can_reload(&self) -> bool {
        self.state != ScriptRowState::Disabled
    }

    pub fn can_edit(&self) -> bool {
        !self.built_in
    }

    pub fn can_unload(&self) -> bool {
        !self.built_in && !self.autoload
    }

    pub fn script_menu_row_ids(&self) -> Vec<&'static str> {
        vec![
            "scriptMenuReload",
            "scriptMenuEdit",
            "|",
            "scriptMenuUnload",
        ]
    }

    pub fn macro_menu_row_ids() -> Vec<&'static str> {
        vec![
            "macroMenuRun",
            "|",
            "macroMenuSetShortcut",
            "macroMenuClearShortcut",
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NarrowRowLayout {
    pub row_width: f32,
    pub title_right: f32,
    pub controls_right: f32,
}

impl NarrowRowLayout {
    pub fn fits_inside(self) -> bool {
        self.title_right <= self.row_width + 0.5 && self.controls_right <= self.row_width + 0.5
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroMenuNode {
    Item {
        object_name: String,
        label: String,
        full_name: String,
        script_path: String,
        ordinal: usize,
        alias: String,
    },
    Submenu {
        object_name: String,
        title: String,
        path: String,
        children: Vec<MacroMenuNode>,
    },
}

/// Splits `/` segments in registered macro names into nested submenus preserving registration order.
pub fn build_macro_menu_tree(scripts: &[ScriptRow]) -> Vec<MacroMenuNode> {
    let mut root: Vec<MacroMenuNode> = Vec::new();
    for script in scripts {
        if script.state != ScriptRowState::Ready && script.state != ScriptRowState::Running {
            continue;
        }
        for m in &script.macros {
            let parts: Vec<&str> = m.name.split('/').filter(|s| !s.is_empty()).collect();
            if parts.is_empty() {
                continue;
            }
            insert_macro_node(&mut root, &parts, "", m);
        }
    }
    root
}

fn insert_macro_node(nodes: &mut Vec<MacroMenuNode>, parts: &[&str], prefix: &str, m: &MacroRow) {
    if parts.len() == 1 {
        let leaf = parts[0];
        nodes.push(MacroMenuNode::Item {
            object_name: format!("macro_{}", m.name),
            label: leaf.to_owned(),
            full_name: m.name.clone(),
            script_path: m.script_path.clone(),
            ordinal: m.ordinal,
            alias: m.alias.clone(),
        });
        return;
    }
    let head = parts[0];
    let sub_path = if prefix.is_empty() {
        head.to_owned()
    } else {
        format!("{prefix}/{head}")
    };
    let sub_id = format!("macroMenu_{sub_path}");
    if let Some(pos) = nodes
        .iter()
        .position(|n| matches!(n, MacroMenuNode::Submenu { path, .. } if path == &sub_path))
    {
        if let MacroMenuNode::Submenu { children, .. } = &mut nodes[pos] {
            insert_macro_node(children, &parts[1..], &sub_path, m);
        }
    } else {
        let mut children = Vec::new();
        insert_macro_node(&mut children, &parts[1..], &sub_path, m);
        nodes.push(MacroMenuNode::Submenu {
            object_name: sub_id,
            title: head.to_owned(),
            path: sub_path,
            children,
        });
    }
}

/// Formats a macro menu tree into indented `menu`/`item` lines for deterministic assertions.
pub fn describe_macro_menu(nodes: &[MacroMenuNode]) -> Vec<String> {
    let mut out = Vec::new();
    describe_into(nodes, 0, &mut out);
    out
}

fn describe_into(nodes: &[MacroMenuNode], depth: usize, out: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    for node in nodes {
        match node {
            MacroMenuNode::Item {
                object_name, label, ..
            } => {
                out.push(format!("{indent}item \"{label}\" ({object_name})"));
            }
            MacroMenuNode::Submenu {
                object_name,
                title,
                children,
                ..
            } => {
                out.push(format!("{indent}menu \"{title}\" ({object_name})"));
                describe_into(children, depth + 1, out);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroCheckResult {
    pub enabled: bool,
    pub active: bool,
    pub note: String,
    pub checking: bool,
}

impl Default for MacroCheckResult {
    fn default() -> Self {
        Self {
            enabled: true,
            active: false,
            note: String::new(),
            checking: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroCheckOutcome {
    Allowed { note: String, active: bool },
    Blocked { reason: String },
    ValidationError,
    TooLarge { needed_mb: u64, limit_mb: u64 },
    TimedOut,
}

/// Coordinates on-open macro validation & `is_active` checks shared by the Automation menu and Command Palette.
#[derive(Debug, Default)]
pub struct AutomationMenuChecker {
    generation: u64,
    open_surfaces: usize,
    checking_scripts: BTreeMap<String, u64>,
    results: HashMap<(String, usize), MacroCheckResult>,
}

impl AutomationMenuChecker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_checking(&self) -> bool {
        !self.checking_scripts.is_empty()
    }

    /// Starts a fresh check pass when a menu or command palette opens.
    pub fn open_surface(&mut self, scripts: &[ScriptRow]) -> Vec<(String, Vec<usize>)> {
        self.open_surfaces += 1;
        if self.open_surfaces > 1 && !self.results.is_empty() {
            return Vec::new();
        }
        self.generation += 1;
        let generation = self.generation;
        self.results.clear();
        self.checking_scripts.clear();

        let mut to_check = Vec::new();
        for script in scripts {
            if script.state != ScriptRowState::Ready {
                continue;
            }
            let mut ordinals = Vec::new();
            for m in &script.macros {
                if m.has_validate || m.has_is_active {
                    ordinals.push(m.ordinal);
                    self.results.insert(
                        (script.path.clone(), m.ordinal),
                        MacroCheckResult {
                            enabled: true,
                            active: false,
                            note: tr("automation-checking"),
                            checking: true,
                        },
                    );
                }
            }
            if !ordinals.is_empty() {
                self.checking_scripts
                    .insert(script.path.clone(), generation);
                to_check.push((script.path.clone(), ordinals));
            }
        }
        to_check
    }

    pub fn close_surface(&mut self) {
        self.open_surfaces = self.open_surfaces.saturating_sub(1);
        if self.open_surfaces == 0 {
            self.checking_scripts.clear();
        }
    }

    /// Cancels in-flight checks so a user-selected macro runs immediately; the next open checks again.
    pub fn cancel_for_run(&mut self) {
        self.generation += 1;
        self.checking_scripts.clear();
        self.results.clear();
        self.open_surfaces = 0;
    }

    pub fn apply_check_answer(
        &mut self,
        generation: u64,
        script_path: &str,
        answers: &[(usize, MacroCheckOutcome)],
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        self.checking_scripts.remove(script_path);
        for (ordinal, outcome) in answers {
            let entry = match outcome {
                MacroCheckOutcome::Allowed { note, active } => MacroCheckResult {
                    enabled: true,
                    active: *active,
                    note: note.clone(),
                    checking: false,
                },
                MacroCheckOutcome::Blocked { reason } => MacroCheckResult {
                    enabled: false,
                    active: false,
                    note: if reason.is_empty() {
                        tr("automation-can-t-run-on-this-538ef0eb")
                    } else {
                        reason.clone()
                    },
                    checking: false,
                },
                MacroCheckOutcome::ValidationError => MacroCheckResult {
                    enabled: false,
                    active: false,
                    note: tr("automation-its-validation-function-stopped-with"),
                    checking: false,
                },
                MacroCheckOutcome::TooLarge {
                    needed_mb,
                    limit_mb,
                } => {
                    let note = PANEL_I18N.with(|cell| {
                        let i18n = cell.get_or_init(I18n::bundled);
                        let mut args = hikari_i18n::FluentArgs::new();
                        args.set("arg1", needed_mb.to_string());
                        args.set("arg2", limit_mb.to_string());
                        i18n.format("automation-can-t-run-on-this-b614b0d4", &args)
                    });
                    MacroCheckResult {
                        enabled: false,
                        active: false,
                        note,
                        checking: false,
                    }
                }
                MacroCheckOutcome::TimedOut => MacroCheckResult {
                    enabled: true,
                    active: false,
                    note: String::new(),
                    checking: false,
                },
            };
            self.results
                .insert((script_path.to_owned(), *ordinal), entry);
        }
        true
    }

    pub fn check_of(&self, script_path: &str, ordinal: usize) -> MacroCheckResult {
        self.results
            .get(&(script_path.to_owned(), ordinal))
            .cloned()
            .unwrap_or_default()
    }
}

/// Controller for the Automation Dock panel: scripts, macros, autoload toggles, filters, and menu tree.
pub struct AutomationPanelController {
    scripts: Vec<ScriptRow>,
    disabled_autoload: Vec<String>,
    autoload_paths: Vec<String>,
    running_macro: Option<(String, usize)>,
    running_filter: Option<(String, usize)>,
    filter_text: String,
    menu_checker: AutomationMenuChecker,
    toggled_events: Vec<(String, bool)>,
}

impl Default for AutomationPanelController {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationPanelController {
    pub fn new() -> Self {
        Self {
            scripts: Vec::new(),
            disabled_autoload: Vec::new(),
            autoload_paths: Vec::new(),
            running_macro: None,
            running_filter: None,
            filter_text: String::new(),
            menu_checker: AutomationMenuChecker::new(),
            toggled_events: Vec::new(),
        }
    }

    pub fn minimum_width(&self) -> f32 {
        AUTOMATION_PANEL_MIN_WIDTH
    }

    pub fn scripts(&self) -> &[ScriptRow] {
        &self.scripts
    }

    pub fn script(&self, path: &str) -> Option<&ScriptRow> {
        self.scripts.iter().find(|s| s.path == path)
    }

    pub fn is_macro_running(&self) -> bool {
        self.running_macro.is_some()
    }

    pub fn running_macro(&self) -> Option<(&str, usize)> {
        self.running_macro.as_ref().map(|(p, o)| (p.as_str(), *o))
    }

    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    pub fn set_filter_text(&mut self, text: impl Into<String>) {
        self.filter_text = text.into();
    }

    pub fn menu_checker(&self) -> &AutomationMenuChecker {
        &self.menu_checker
    }

    pub fn menu_checker_mut(&mut self) -> &mut AutomationMenuChecker {
        &mut self.menu_checker
    }

    pub fn set_autoload(&mut self, enabled_paths: Vec<String>, disabled_paths: Vec<String>) {
        self.autoload_paths = enabled_paths;
        self.disabled_autoload = disabled_paths;
        for row in &mut self.scripts {
            row.autoload = self.autoload_paths.contains(&row.path)
                || self.disabled_autoload.contains(&row.path);
            row.autoload_enabled = !self.disabled_autoload.contains(&row.path);
        }
        self.sync_disabled_rows();
    }

    pub fn upsert_status(&mut self, status: &ScriptStatus) {
        let built_in = is_builtin_script(&status.path);
        let autoload = !built_in
            && (self.autoload_paths.contains(&status.path)
                || self.disabled_autoload.contains(&status.path));
        let macro_running = self.running_macro.is_some();
        let file = script_file_name(&status.path);
        let name = if !status.info.name.is_empty() {
            status.info.name.clone()
        } else {
            file.to_owned()
        };
        let macros: Vec<MacroRow> = status
            .info
            .macros
            .iter()
            .enumerate()
            .map(|(ordinal, m)| MacroRow {
                script_path: status.path.clone(),
                ordinal,
                name: m.name.clone(),
                description: m.description.clone(),
                alias: format!("{file}:{ordinal}"),
                enabled: status.state == ScriptState::Ready && !macro_running,
                has_validate: m.has_validate,
                has_is_active: m.has_is_active,
            })
            .collect();

        let row = ScriptRow {
            path: status.path.clone(),
            name,
            description: status.info.description.clone(),
            author: status.info.author.clone(),
            version: status.info.version.clone(),
            state: ScriptRowState::from_protocol(status.state),
            error: status.error.clone(),
            generation: status.generation,
            built_in,
            autoload,
            autoload_enabled: !self.disabled_autoload.contains(&status.path),
            macros,
            filters: status.info.filters.clone(),
        };

        if let Some(existing) = self.scripts.iter_mut().find(|s| s.path == status.path) {
            *existing = row;
        } else {
            self.scripts.push(row);
        }
        self.sync_disabled_rows();
    }

    pub fn add_builtin_templater(&mut self, macros: Vec<ScriptMacro>) {
        self.upsert_status(&ScriptStatus {
            path: BUILTIN_KARAOKE_TEMPLATER.to_owned(),
            state: ScriptState::Ready,
            info: ScriptInfo {
                name: tr("automation-karaoke"),
                macros,
                ..Default::default()
            },
            error: String::new(),
            generation: 1,
            force_stop_offered: false,
        });
    }

    fn sync_disabled_rows(&mut self) {
        self.scripts.retain(|s| {
            s.state != ScriptRowState::Disabled || self.disabled_autoload.contains(&s.path)
        });
        for path in &self.disabled_autoload {
            if !self.scripts.iter().any(|s| &s.path == path) {
                self.scripts.push(ScriptRow {
                    path: path.clone(),
                    name: script_file_name(path).to_owned(),
                    description: String::new(),
                    author: String::new(),
                    version: String::new(),
                    state: ScriptRowState::Disabled,
                    error: String::new(),
                    generation: 0,
                    built_in: false,
                    autoload: true,
                    autoload_enabled: false,
                    macros: Vec::new(),
                    filters: Vec::new(),
                });
            }
        }
    }

    pub fn toggle_autoload(&mut self, path: &str) -> Option<bool> {
        let row = self.scripts.iter().find(|s| s.path == path)?;
        if !row.enabled_checkbox_interactive() {
            return None;
        }
        let next_enabled = !row.autoload_enabled;
        if next_enabled {
            self.disabled_autoload.retain(|p| p != path);
            if !self.autoload_paths.iter().any(|p| p == path) {
                self.autoload_paths.push(path.to_owned());
            }
        } else {
            self.autoload_paths.retain(|p| p != path);
            if !self.disabled_autoload.iter().any(|p| p == path) {
                self.disabled_autoload.push(path.to_owned());
            }
        }
        if let Some(row) = self.scripts.iter_mut().find(|s| s.path == path) {
            row.autoload_enabled = next_enabled;
            if !next_enabled {
                row.state = ScriptRowState::Disabled;
                row.macros.clear();
            } else {
                row.state = ScriptRowState::Loading;
            }
        }
        self.toggled_events.push((path.to_owned(), next_enabled));
        Some(next_enabled)
    }

    pub fn toggled_events(&self) -> &[(String, bool)] {
        &self.toggled_events
    }

    pub fn begin_reload(&mut self, path: &str) -> bool {
        let Some(row) = self.scripts.iter_mut().find(|s| s.path == path) else {
            return false;
        };
        if !row.can_reload() {
            return false;
        }
        row.generation += 1;
        row.state = ScriptRowState::Loading;
        row.error.clear();
        for m in &mut row.macros {
            m.enabled = false;
        }
        true
    }

    pub fn finish_reload(&mut self, path: &str, state: ScriptState, error: String) {
        let macro_running = self.running_macro.is_some();
        if let Some(row) = self.scripts.iter_mut().find(|s| s.path == path) {
            row.state = ScriptRowState::from_protocol(state);
            row.error = error;
            for m in &mut row.macros {
                m.enabled = row.state == ScriptRowState::Ready && !macro_running;
            }
        }
    }

    pub fn unload(&mut self, path: &str) -> bool {
        let Some(pos) = self.scripts.iter().position(|s| s.path == path) else {
            return false;
        };
        if !self.scripts[pos].can_unload() {
            return false;
        }
        self.scripts.remove(pos);
        true
    }

    pub fn begin_macro_run(&mut self, script_path: &str, ordinal: usize) -> bool {
        if self.running_macro.is_some() {
            return false;
        }
        let Some(row) = self.scripts.iter().find(|s| s.path == script_path) else {
            return false;
        };
        if row.state != ScriptRowState::Ready || ordinal >= row.macros.len() {
            return false;
        }
        self.menu_checker.cancel_for_run();
        self.running_macro = Some((script_path.to_owned(), ordinal));
        for s in &mut self.scripts {
            if s.path == script_path {
                s.state = ScriptRowState::Running;
            }
            for m in &mut s.macros {
                m.enabled = false;
            }
        }
        true
    }

    pub fn finish_macro_run(&mut self) {
        let Some((script_path, _)) = self.running_macro.take() else {
            return;
        };
        for s in &mut self.scripts {
            if s.path == script_path && s.state == ScriptRowState::Running {
                s.state = ScriptRowState::Ready;
            }
            let ready = s.state == ScriptRowState::Ready;
            for m in &mut s.macros {
                m.enabled = ready;
            }
        }
    }

    pub fn begin_filter_run(&mut self, script_path: &str, filter_index: usize) -> bool {
        if self.running_macro.is_some() || self.running_filter.is_some() {
            return false;
        }
        let Some(row) = self.scripts.iter().find(|s| s.path == script_path) else {
            return false;
        };
        if row.state != ScriptRowState::Ready || filter_index >= row.filters.len() {
            return false;
        }
        self.running_filter = Some((script_path.to_owned(), filter_index));
        true
    }

    pub fn finish_filter_run(&mut self) {
        self.running_filter = None;
    }

    pub fn is_filter_running(&self) -> bool {
        self.running_filter.is_some()
    }

    pub fn registry(&self) -> AutomationRegistry {
        let mut reg = AutomationRegistry::new();
        for s in &self.scripts {
            if s.state == ScriptRowState::Ready || s.state == ScriptRowState::Running {
                reg.set_script(RegisteredScript {
                    path: s.path.clone(),
                    sha256: String::new(),
                    macros: s.macros.iter().map(|m| m.name.clone()).collect(),
                });
            }
        }
        reg
    }

    pub fn macro_menu_tree(&self) -> Vec<MacroMenuNode> {
        build_macro_menu_tree(&self.scripts)
    }

    /// Computes horizontal layout of every script row at `panel_width` to verify controls never clip.
    pub fn measure_row_layout(&self, panel_width: f32) -> Vec<NarrowRowLayout> {
        let pad = ThemeMetrics::SPACING[2] * 2.0;
        let usable = (panel_width - pad).max(0.0);
        let controls_w = 24.0 + 28.0 + 28.0 + 8.0;
        self.scripts
            .iter()
            .map(|row| {
                let title_w = (usable - controls_w).max(40.0);
                let extra = if row.show_enabled_checkbox() {
                    20.0
                } else {
                    0.0
                };
                let used = (title_w + extra + controls_w).min(usable);
                NarrowRowLayout {
                    row_width: panel_width,
                    title_right: ThemeMetrics::SPACING[2] + title_w.min(usable - controls_w),
                    controls_right: ThemeMetrics::SPACING[2] + used,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomationPanelEvent {
    RunMacro { script_path: String, ordinal: usize },
    ReloadScript(String),
    ToggleAutoload(String),
}

pub struct AutomationPanelView {
    controller: AutomationPanelController,
    i18n: Option<Entity<I18nEntity>>,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<AutomationPanelEvent> for AutomationPanelView {}

impl Focusable for AutomationPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AutomationPanelView {
    pub fn new(
        controller: AutomationPanelController,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let i18n_sub = i18n.as_ref().map(|entity| {
            cx.subscribe(entity, |_this, _entity, _: &LocaleChanged, cx| {
                cx.notify();
            })
        });
        Self {
            controller,
            i18n,
            focus_handle: cx.focus_handle(),
            _i18n_sub: i18n_sub,
        }
    }

    pub fn controller(&self) -> &AutomationPanelController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut AutomationPanelController {
        &mut self.controller
    }

    fn tr_shared(&self, id: &str, cx: &App) -> SharedString {
        if let Some(i18n) = &self.i18n {
            SharedString::from(i18n.read(cx).get(id).into_owned())
        } else {
            SharedString::from(tr(id))
        }
    }
}

impl Render for AutomationPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.background());
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let danger = colour_to_rgba(roles.danger());
        let accent = colour_to_rgba(roles.accent());
        let control_bg = colour_to_rgba(roles.control());

        let title = self.tr_shared("automation-automation", cx);
        let reload_label = self.tr_shared("automation-reload", cx);
        let builtin_label = self.tr_shared("automation-built-in", cx);
        let empty_label = self.tr_shared("automation-no-scripts-loaded", cx);
        let loading_label = self.tr_shared("automation-loading", cx);
        let running_label = self.tr_shared("automation-running", cx);
        let failed_label = self.tr_shared("automation-failed-to-load", cx);

        let list = div()
            .id("hikari-automation-panel")
            .track_focus(&self.focus_handle)
            .min_w(px(self.controller.minimum_width()))
            .size_full()
            .p(panel_padding_px())
            .bg(bg)
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                div()
                    .id("hikari-automation-panel-title")
                    .a11y_static_text(title.clone())
                    .text_color(text)
                    .child(title),
            );

        if self.controller.scripts().is_empty() {
            return list.child(
                div()
                    .id("hikari-automation-empty")
                    .flex_1()
                    .child(EmptyStateView::new(empty_label).with_icon("automation")),
            );
        }

        let mut cards = div()
            .id("hikari-automation-panel-scripts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]));

        for (s_idx, script) in self.controller.scripts().iter().enumerate() {
            let script_path = script.path.clone();
            let script_name = SharedString::from(script.name.clone());
            let mut header = div()
                .id(("script_row", s_idx))
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(ThemeMetrics::SPACING[1]));

            let mut left = div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ThemeMetrics::SPACING[1]))
                .overflow_hidden();

            if script.show_enabled_checkbox() {
                let checked = script.autoload_enabled;
                let interactive = script.enabled_checkbox_interactive();
                let toggle_path = script_path.clone();
                let mut cb = div()
                    .id(("enabled", s_idx))
                    .a11y_checkbox(script_name.clone(), checked)
                    .size(px(14.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(if checked { accent } else { border })
                    .bg(if checked { accent } else { control_bg });
                if interactive {
                    cb = cb.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            if this.controller.toggle_autoload(&toggle_path).is_some() {
                                cx.emit(AutomationPanelEvent::ToggleAutoload(toggle_path.clone()));
                                cx.notify();
                            }
                        }),
                    );
                }
                left = left.child(cb);
            }

            left = left.child(div().text_color(text).child(script_name));
            if script.built_in {
                left = left.child(
                    div()
                        .id(("builtIn", s_idx))
                        .px(px(6.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(control_bg)
                        .text_color(muted)
                        .child(builtin_label.clone()),
                );
            }
            if script.state.badge_visible() {
                let badge = match script.state {
                    ScriptRowState::Loading => loading_label.clone(),
                    ScriptRowState::Running => running_label.clone(),
                    ScriptRowState::Failed | ScriptRowState::Unavailable => failed_label.clone(),
                    ScriptRowState::Ready | ScriptRowState::Disabled => SharedString::default(),
                };
                left = left.child(
                    div()
                        .id(("state", s_idx))
                        .text_color(if script.state == ScriptRowState::Failed {
                            danger
                        } else {
                            muted
                        })
                        .child(badge),
                );
            }

            header = header.child(left);
            if script.show_reload_button() {
                let reload_path = script_path.clone();
                header = header.child(
                    div()
                        .id(("reload", s_idx))
                        .a11y_button(reload_label.clone())
                        .px(px(ThemeMetrics::SPACING[1]))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(control_bg)
                        .text_color(text)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                if this.controller.begin_reload(&reload_path) {
                                    cx.emit(AutomationPanelEvent::ReloadScript(
                                        reload_path.clone(),
                                    ));
                                    cx.notify();
                                }
                            }),
                        )
                        .child(reload_label.clone()),
                );
            }

            let mut card = div()
                .id(("script_card", s_idx))
                .p(px(ThemeMetrics::SPACING[1]))
                .bg(raised)
                .border_1()
                .border_color(border)
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(header);

            if !script.error.is_empty() {
                let err = SharedString::from(script.error.clone());
                card = card.child(div().id(("error", s_idx)).text_color(danger).child(err));
            }

            for m in &script.macros {
                let m_label = SharedString::from(m.name.clone());
                let m_path = m.script_path.clone();
                let m_ord = m.ordinal;
                let mut m_row = div()
                    .id(("macro", s_idx * 1024 + m_ord))
                    .a11y_button(m_label.clone())
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .text_color(if m.enabled { text } else { muted });
                if m.enabled {
                    m_row = m_row.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            if this.controller.begin_macro_run(&m_path, m_ord) {
                                cx.emit(AutomationPanelEvent::RunMacro {
                                    script_path: m_path.clone(),
                                    ordinal: m_ord,
                                });
                                cx.notify();
                            }
                        }),
                    );
                }
                card = card.child(m_row.child(m_label));
            }

            cards = cards.child(card);
        }

        list.child(cards)
    }
}
