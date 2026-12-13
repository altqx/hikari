use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{
    App, BorrowAppContext as _, Context, FocusHandle, Focusable, Global, KeyDownEvent, Keystroke,
    Render, Window, WindowId as GpuiWindowId, div, prelude::*, px,
};
use hikari_dock::{PanelCatalog, register_window_catalog, unregister_window_catalog};
use hikari_document::{DocumentId, DocumentStore, DraftChange, LoadError, load_ass_file_sync};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    HotkeyWindow, Keymap, MenuBarModel, STATUS_BAR_FIELD_COUNT, StatusBarController,
    StatusBarField, StatusBarFields, StatusBarInputs, active_theme, colour_to_rgba,
    default_menu_bar, set_active_theme,
};
use hikari_subtitle::{Record, SubtitleFormat};
use hikari_theme::{BuiltinTheme, ThemeMetrics, ThemePicks, builtin_resolved};
use serde::{Deserialize, Serialize};

use crate::log::{LogController, LogNotice, LogSeverity};

pub const SHELL_PANEL_NAMES: [&str; 12] = [
    "Grid",
    "Editor",
    "Video",
    "Audio",
    "Styles",
    "Search",
    "Timing",
    "Spelling",
    "Templates",
    "KanjiTimer",
    "NodeEffects",
    "Log",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShellWindowId(pub usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionMismatchQuestion {
    pub window: ShellWindowId,
    pub document: DocumentId,
    pub subs_width: i32,
    pub subs_height: i32,
    pub video_width: i32,
    pub video_height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowToast {
    pub severity: LogSeverity,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowQuestion {
    pub kind: String,
    pub title: String,
    pub text: String,
    pub severity: LogSeverity,
    pub opened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowFocusOwner {
    MainWindow,
    Question(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverlayMark {
    pub family: i32,
    pub frame: i64,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowVideoState {
    pub has_video: bool,
    pub ready: bool,
    pub video_name: String,
    pub width: i32,
    pub height: i32,
    pub shown_frame: i64,
    pub last_frame: Option<i64>,
    pub playing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowAudioState {
    pub ready: bool,
    pub audio_name: String,
    pub playing: bool,
    pub dock_open: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabMediaBinding {
    pub video_name: Option<String>,
    pub video_width: i32,
    pub video_height: i32,
    pub shown_frame: i64,
    pub audio_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowToolPanelsState {
    pub style_rows: Vec<String>,
    pub template_count: usize,
    pub kanji_styles: Vec<String>,
    pub find_query: String,
    pub find_match_count: usize,
    pub shifted_text: String,
    pub misspelling: String,
}

impl WindowToolPanelsState {
    pub fn find_count_text(&self, i18n: &I18n) -> String {
        if self.find_match_count == 0 {
            i18n.get("search-no-matches").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", self.find_match_count as i64);
            i18n.format("search-match-es", &args)
        }
    }
}

/// Unique instance tokens identifying per-window owned controllers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowControllerIds {
    pub shell: u64,
    pub editor: u64,
    pub visual_tools: u64,
    pub video_view: u64,
    pub status_bar: u64,
    pub template_editor: u64,
    pub node_effects: u64,
    pub kanji_timer: u64,
    pub workspace_layout: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedLayoutRecord {
    name: String,
    window_tag: String,
    panels: Vec<String>,
}

/// Per-window shell state isolated from sibling windows in [`ProjectWindowHost`].
pub struct ShellWindowState {
    pub id: ShellWindowId,
    pub panel_names: BTreeMap<String, String>,
    pub has_title_bar: bool,
    pub menu_bar: MenuBarModel,
    pub tab_bar_shown: bool,
    pub controller_ids: WindowControllerIds,
    pub tabs: Vec<DocumentId>,
    pub current_tab: Option<usize>,
    pub status_fields: StatusBarFields,
    pub status_tooltips: [String; STATUS_BAR_FIELD_COUNT],
    pub show_frames: bool,
    pub frames_shown: bool,
    pub editing_title: String,
    pub editor_text: String,
    pub visual_tool_family: i32,
    pub overlay: Vec<OverlayMark>,
    pub tool_panels: WindowToolPanelsState,
    pub video: WindowVideoState,
    pub audio: WindowAudioState,
    pub toasts: Vec<WindowToast>,
    pub find_question: Option<WindowQuestion>,
    pub group_break_question: Option<String>,
    pub resolution_question: Option<ResolutionMismatchQuestion>,
    pub focus_owner: WindowFocusOwner,
    pub theme_bg: [u8; 4],
    pub targets_changed_count: usize,
    pub status_changed_count: usize,
    pub applied_layout: Option<String>,
    resolution_asked: HashSet<(DocumentId, i32, i32)>,
}

impl ShellWindowState {
    fn new(id: ShellWindowId, next_ctrl_base: u64, theme_bg: [u8; 4], i18n: &I18n) -> Self {
        let mut panel_names = BTreeMap::new();
        for &canonical in &SHELL_PANEL_NAMES {
            let unique = if id.0 == 0 {
                canonical.to_owned()
            } else {
                format!("{canonical}~{}", id.0)
            };
            panel_names.insert(canonical.to_owned(), unique);
        }
        Self {
            id,
            panel_names,
            has_title_bar: true,
            menu_bar: default_menu_bar(),
            tab_bar_shown: false,
            controller_ids: WindowControllerIds {
                shell: next_ctrl_base,
                editor: next_ctrl_base + 1,
                visual_tools: next_ctrl_base + 2,
                video_view: next_ctrl_base + 3,
                status_bar: next_ctrl_base + 4,
                template_editor: next_ctrl_base + 5,
                node_effects: next_ctrl_base + 6,
                kanji_timer: next_ctrl_base + 7,
                workspace_layout: next_ctrl_base + 8,
            },
            tabs: Vec::new(),
            current_tab: None,
            status_fields: StatusBarFields::default(),
            status_tooltips: StatusBarController::tooltips_for(i18n, ""),
            show_frames: false,
            frames_shown: false,
            editing_title: String::new(),
            editor_text: String::new(),
            visual_tool_family: 0,
            overlay: Vec::new(),
            tool_panels: WindowToolPanelsState::default(),
            video: WindowVideoState::default(),
            audio: WindowAudioState::default(),
            toasts: Vec::new(),
            find_question: None,
            group_break_question: None,
            resolution_question: None,
            focus_owner: WindowFocusOwner::MainWindow,
            theme_bg,
            targets_changed_count: 0,
            status_changed_count: 0,
            applied_layout: None,
            resolution_asked: HashSet::new(),
        }
    }

    pub fn home(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_document(&self) -> Option<DocumentId> {
        self.current_tab.and_then(|idx| self.tabs.get(idx).copied())
    }

    pub fn unique_panel_name(&self, canonical: &str) -> Option<&str> {
        self.panel_names.get(canonical).map(String::as_str)
    }

    pub fn menu_count(&self) -> usize {
        self.menu_bar.menus.len()
    }

    pub fn status_field(&self, field: StatusBarField) -> &str {
        self.status_fields.get(field)
    }

    pub fn fps_tooltip(&self) -> &str {
        &self.status_tooltips[StatusBarField::FramesPerSecond as usize]
    }
}

/// Multi-window shell host coordinating per-window state isolation, shared theme/hotkeys,
/// targeted notices/questions, and the cross-window playback mutex.
pub struct ProjectWindowHost {
    windows: BTreeMap<ShellWindowId, ShellWindowState>,
    next_window_id: usize,
    next_ctrl_id: u64,
    active_window: ShellWindowId,
    focused_window: ShellWindowId,
    last_used_window: ShellWindowId,
    playing_window: Option<ShellWindowId>,
    store: DocumentStore,
    tab_timecodes: HashMap<DocumentId, PathBuf>,
    tab_media: HashMap<DocumentId, TabMediaBinding>,
    keymap: Keymap,
    keymap_instance_id: u64,
    theme: BuiltinTheme,
    theme_bg: [u8; 4],
    log: LogController,
    known_words: HashSet<String>,
    saved_layouts_file: PathBuf,
    saved_layouts: HashMap<String, String>,
    pending_resolution_mismatches: HashMap<ShellWindowId, ResolutionMismatchQuestion>,
    resolution_mismatch_events: Vec<ResolutionMismatchQuestion>,
    i18n: I18n,
}

impl Global for ProjectWindowHost {}

impl ProjectWindowHost {
    pub fn new(layouts_dir: impl Into<PathBuf>, i18n: I18n) -> Self {
        let theme = BuiltinTheme::Dark;
        let theme_bg = resolved_theme_bg(theme);
        let first_id = ShellWindowId(0);
        let mut windows = BTreeMap::new();
        windows.insert(
            first_id,
            ShellWindowState::new(first_id, 1, theme_bg, &i18n),
        );
        let mut known_words = HashSet::new();
        known_words.insert("hello".to_owned());
        Self {
            windows,
            next_window_id: 1,
            next_ctrl_id: 100,
            active_window: first_id,
            focused_window: first_id,
            last_used_window: first_id,
            playing_window: None,
            store: DocumentStore::new(),
            tab_timecodes: HashMap::new(),
            tab_media: HashMap::new(),
            keymap: Keymap::with_defaults(),
            keymap_instance_id: 1,
            theme,
            theme_bg,
            log: LogController::new(),
            known_words,
            saved_layouts_file: layouts_dir.into().join("layouts.json"),
            saved_layouts: HashMap::new(),
            pending_resolution_mismatches: HashMap::new(),
            resolution_mismatch_events: Vec::new(),
            i18n,
        }
    }

    pub fn open_shell_window(&mut self) -> ShellWindowId {
        let id = ShellWindowId(self.next_window_id);
        self.next_window_id += 1;
        let ctrl_base = self.next_ctrl_id;
        self.next_ctrl_id += 100;
        self.windows.insert(
            id,
            ShellWindowState::new(id, ctrl_base, self.theme_bg, &self.i18n),
        );
        id
    }

    pub fn close_shell_window(&mut self, id: ShellWindowId) -> bool {
        if self.windows.remove(&id).is_none() {
            return false;
        }
        self.pending_resolution_mismatches.remove(&id);
        if self.playing_window == Some(id) {
            self.playing_window = None;
        }
        if let Some(&fallback) = self.windows.keys().next() {
            if self.active_window == id {
                self.active_window = fallback;
            }
            if self.focused_window == id {
                self.focused_window = fallback;
            }
            if self.last_used_window == id {
                self.last_used_window = fallback;
            }
        }
        true
    }

    pub fn window(&self, id: ShellWindowId) -> Option<&ShellWindowState> {
        self.windows.get(&id)
    }

    pub fn window_mut(&mut self, id: ShellWindowId) -> Option<&mut ShellWindowState> {
        self.windows.get_mut(&id)
    }

    pub fn window_ids(&self) -> Vec<ShellWindowId> {
        self.windows.keys().copied().collect()
    }

    pub fn active_window(&self) -> ShellWindowId {
        self.active_window
    }

    pub fn focused_window(&self) -> ShellWindowId {
        self.focused_window
    }

    pub fn last_used_window(&self) -> ShellWindowId {
        self.last_used_window
    }

    pub fn store(&self) -> &DocumentStore {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut DocumentStore {
        &mut self.store
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn keymap_instance_id(&self) -> u64 {
        self.keymap_instance_id
    }

    pub fn log(&self) -> &LogController {
        &self.log
    }

    pub fn active_video(&self) -> Option<&WindowVideoState> {
        self.windows.get(&self.active_window).map(|w| &w.video)
    }

    pub fn active_audio(&self) -> Option<&WindowAudioState> {
        self.windows.get(&self.active_window).map(|w| &w.audio)
    }

    pub fn editing_target(&self) -> Option<DocumentId> {
        self.windows
            .get(&self.active_window)
            .and_then(ShellWindowState::active_document)
    }

    pub fn window_of_tab(&self, doc: DocumentId) -> Option<ShellWindowId> {
        self.windows
            .iter()
            .find_map(|(&wid, state)| state.tabs.contains(&doc).then_some(wid))
    }

    pub fn activate_shell_window(&mut self, id: ShellWindowId) -> bool {
        if !self.windows.contains_key(&id) {
            return false;
        }
        self.active_window = id;
        self.focused_window = id;
        self.last_used_window = id;
        if let Some(pending) = self.pending_resolution_mismatches.remove(&id) {
            self.emit_resolution_mismatch(pending);
        }
        true
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Result<DocumentId, LoadError> {
        self.open_file_in(self.active_window, path)
    }

    pub fn open_file_in(
        &mut self,
        window: ShellWindowId,
        path: impl AsRef<Path>,
    ) -> Result<DocumentId, LoadError> {
        if !self.windows.contains_key(&window) {
            return Err(LoadError::UnknownDocument);
        }
        let staged = load_ass_file_sync(path.as_ref(), None)?;
        let doc = self.store.activate(staged)?;
        if let Some(win) = self.windows.get_mut(&window) {
            win.tabs.push(doc);
            win.current_tab = Some(win.tabs.len() - 1);
            win.tab_bar_shown = !win.tabs.is_empty();
        }
        self.sync_window_from_active_tab(window, false);
        Ok(doc)
    }

    pub fn add_page(&mut self) -> Option<DocumentId> {
        self.add_page_in(self.active_window)
    }

    pub fn add_page_in(&mut self, window: ShellWindowId) -> Option<DocumentId> {
        if !self.windows.contains_key(&window) {
            return None;
        }
        let doc = self.store.create_new();
        if let Some(win) = self.windows.get_mut(&window) {
            win.tabs.push(doc);
            win.current_tab = Some(win.tabs.len() - 1);
            win.tab_bar_shown = true;
        }
        self.sync_window_from_active_tab(window, false);
        self.sync_window_video_for_active_tab(window);
        Some(doc)
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        self.select_tab_in(self.active_window, index)
    }

    pub fn select_tab_in(&mut self, window: ShellWindowId, index: usize) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        if index >= win.tabs.len() {
            return false;
        }
        win.current_tab = Some(index);
        self.sync_window_from_active_tab(window, false);
        self.sync_window_video_for_active_tab(window);
        true
    }

    pub fn set_show_frames(&mut self, window: ShellWindowId, show: bool) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.show_frames = show;
        }
        self.sync_window_from_active_tab(window, false);
    }

    pub fn open_timecodes_file(&mut self, path: impl AsRef<Path>) -> bool {
        let Some(doc) = self.editing_target() else {
            return false;
        };
        self.tab_timecodes.insert(doc, path.as_ref().to_path_buf());
        self.sync_window_from_active_tab(self.active_window, false);
        true
    }

    pub fn set_find_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        let ids = self.window_ids();
        for wid in ids {
            if let Some(win) = self.windows.get_mut(&wid) {
                win.tool_panels.find_query = query.clone();
            }
            self.sync_tool_panels(wid);
        }
    }

    pub fn commit_actor_in(&mut self, window: ShellWindowId, actor: impl Into<Vec<u8>>) -> bool {
        let Some(doc) = self
            .windows
            .get(&window)
            .and_then(ShellWindowState::active_document)
        else {
            return false;
        };
        let Some(session) = self.store.session_mut(doc) else {
            return false;
        };
        let Some(line_id) = session.document().lines().next().map(|l| l.id) else {
            return false;
        };
        let change = DraftChange {
            actor: Some(actor.into()),
            ..DraftChange::default()
        };
        if !session.edit_draft(line_id, &change) || !session.commit_draft() {
            return false;
        }
        self.notify_document_edited(doc);
        true
    }

    pub fn edit_document_first_line(
        &mut self,
        doc: DocumentId,
        text: Option<&[u8]>,
        style: Option<&[u8]>,
    ) -> bool {
        let Some(session) = self.store.session_mut(doc) else {
            return false;
        };
        let Some(line_id) = session.document().lines().next().map(|l| l.id) else {
            return false;
        };
        let change = DraftChange {
            text: text.map(|b| b.to_vec()),
            style: style.map(|b| b.to_vec()),
            ..DraftChange::default()
        };
        if !session.edit_draft(line_id, &change) || !session.commit_draft() {
            return false;
        }
        self.notify_document_edited(doc);
        true
    }

    pub fn click_editor_and_append_in(&mut self, window: ShellWindowId, suffix: &str) -> bool {
        if !self.activate_shell_window(window) {
            return false;
        }
        let Some(doc) = self.editing_target() else {
            return false;
        };
        let Some(current_text) = self
            .store
            .session(doc)
            .and_then(|s| s.document().lines().next())
            .map(|l| l.text.clone())
        else {
            return false;
        };
        let mut updated = current_text;
        updated.extend_from_slice(suffix.as_bytes());
        self.edit_document_first_line(doc, Some(&updated), None)
    }

    pub fn trigger_menu_command_in(&mut self, window: ShellWindowId, command: &str) -> bool {
        if !self.activate_shell_window(window) {
            return false;
        }
        self.dispatch_command(window, command)
    }

    pub fn handle_keystroke(&mut self, window: ShellWindowId, keystroke: &Keystroke) -> bool {
        if !self.windows.contains_key(&window) {
            return false;
        }
        self.activate_shell_window(window);
        let Some(action) = self
            .keymap
            .resolve_keystroke(HotkeyWindow::Global, keystroke, false, false)
            .map(str::to_owned)
        else {
            return false;
        };
        self.dispatch_command(window, &action)
    }

    pub fn close_active_tab_in(&mut self, window: ShellWindowId) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        let Some(idx) = win.current_tab else {
            return false;
        };
        if idx >= win.tabs.len() {
            return false;
        }
        let removed = win.tabs.remove(idx);
        self.tab_media.remove(&removed);
        self.tab_timecodes.remove(&removed);
        if win.tabs.is_empty() {
            win.current_tab = None;
            win.tab_bar_shown = false;
        } else {
            win.current_tab = Some(idx.min(win.tabs.len() - 1));
        }
        self.sync_window_from_active_tab(window, true);
        self.sync_window_video_for_active_tab(window);
        true
    }

    pub fn apply_theme(&mut self, theme: BuiltinTheme) {
        self.theme = theme;
        self.theme_bg = resolved_theme_bg(theme);
        for win in self.windows.values_mut() {
            win.theme_bg = self.theme_bg;
        }
    }

    pub fn apply_theme_gpui(&mut self, theme: BuiltinTheme, cx: &mut App) {
        self.apply_theme(theme);
        set_active_theme(
            theme.id(),
            builtin_resolved(theme, &ThemePicks::default()),
            cx,
        );
    }

    pub fn rebind_hotkey(&mut self, action: &str, accel: &str) {
        self.keymap.set_binding(HotkeyWindow::Global, action, accel);
    }

    pub fn menu_shortcut_for(&self, window: ShellWindowId, action: &str) -> Option<String> {
        let win = self.windows.get(&window)?;
        let exists = win.menu_bar.menus.iter().any(|top| {
            top.items.iter().any(|item| match item {
                hikari_shell::MenuItem::Command { command_id, .. } => command_id == action,
                _ => false,
            })
        });
        if !exists {
            return None;
        }
        self.keymap
            .display_shortcut_for(action, Some(HotkeyWindow::Global))
    }

    pub fn save_layout_as(&mut self, window: ShellWindowId, name: &str) -> bool {
        let Some(win) = self.windows.get(&window) else {
            return false;
        };
        let normalized_panels: Vec<String> = win
            .panel_names
            .values()
            .map(|unique| strip_window_suffix(unique))
            .collect();
        let record = SavedLayoutRecord {
            name: name.to_owned(),
            window_tag: "w0".to_owned(),
            panels: normalized_panels,
        };
        let Ok(payload) = serde_json::to_string(&record) else {
            return false;
        };
        self.saved_layouts.insert(name.to_owned(), payload);
        if let Some(parent) = self.saved_layouts_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_vec_pretty(&self.saved_layouts) {
            let _ = fs::write(&self.saved_layouts_file, json);
        }
        true
    }

    pub fn saved_layouts_file(&self) -> &Path {
        &self.saved_layouts_file
    }

    pub fn saved_layout_named(&self, name: &str) -> Option<&str> {
        self.saved_layouts.get(name).map(String::as_str)
    }

    pub fn apply_saved_layout(&mut self, window: ShellWindowId, name: &str) -> bool {
        if !self.saved_layouts.contains_key(name) {
            return false;
        }
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        win.applied_layout = Some(name.to_owned());
        true
    }

    pub fn save_document(&mut self, doc: DocumentId) -> bool {
        if self.store.destination(doc).is_some() {
            return self.store.save_sync(doc, None, None, false).is_ok();
        }
        let target_window = self.window_of_tab(doc).unwrap_or(self.active_window);
        let title = self.i18n.get("documents-save-b54d7141").into_owned();
        let text = self
            .i18n
            .get("documents-choose-where-to-save-the")
            .into_owned();
        self.post_window_notice(target_window, LogSeverity::Warning, title, text);
        false
    }

    pub fn post_global_notice(&mut self, severity: LogSeverity, title: String, text: String) {
        self.post_window_notice(self.active_window, severity, title, text);
    }

    pub fn post_window_notice(
        &mut self,
        window: ShellWindowId,
        severity: LogSeverity,
        title: String,
        text: String,
    ) {
        self.log.set_notice_listener_connected(true);
        self.log
            .notice(severity, title.clone(), text.clone(), "", window.0 as i32);
        if let Some(win) = self.windows.get_mut(&window) {
            win.toasts.push(WindowToast {
                severity,
                title,
                text,
            });
        }
    }

    pub fn log_notices(&self) -> Vec<LogNotice> {
        self.log.notices().iter().cloned().collect()
    }

    pub fn emit_find_question(
        &mut self,
        window: ShellWindowId,
        kind: impl Into<String>,
        title: impl Into<String>,
        text: impl Into<String>,
        severity: LogSeverity,
    ) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.find_question = Some(WindowQuestion {
                kind: kind.into(),
                title: title.into(),
                text: text.into(),
                severity,
                opened: true,
            });
        }
    }

    pub fn emit_group_break_refused(
        &mut self,
        window: ShellWindowId,
        group_name: impl Into<String>,
    ) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.group_break_question = Some(group_name.into());
        }
    }

    pub fn close_group_break_question(&mut self, window: ShellWindowId) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.group_break_question = None;
        }
    }

    pub fn open_video_in(
        &mut self,
        window: ShellWindowId,
        name: impl Into<String>,
        width: i32,
        height: i32,
        frame: i64,
    ) -> bool {
        let name = name.into();
        let Some(active_doc) = self
            .windows
            .get(&window)
            .and_then(ShellWindowState::active_document)
        else {
            return false;
        };
        if let Some(win) = self.windows.get_mut(&window) {
            win.video = WindowVideoState {
                has_video: true,
                ready: true,
                video_name: name.clone(),
                width,
                height,
                shown_frame: frame,
                last_frame: Some(frame),
                playing: false,
            };
        }
        let binding = self.tab_media.entry(active_doc).or_default();
        binding.video_name = Some(name);
        binding.video_width = width;
        binding.video_height = height;
        binding.shown_frame = frame;
        self.refresh_overlay(window);
        self.check_resolution_mismatch(window, active_doc, width, height);
        true
    }

    pub fn show_frame_in(&mut self, window: ShellWindowId, frame: i64) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        if !win.video.has_video {
            return false;
        }
        win.video.shown_frame = frame;
        win.video.last_frame = Some(frame);
        if let Some(doc) = win.active_document()
            && let Some(binding) = self.tab_media.get_mut(&doc)
        {
            binding.shown_frame = frame;
        }
        self.refresh_overlay(window);
        true
    }

    pub fn select_visual_tool_family(&mut self, window: ShellWindowId, family: i32) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.visual_tool_family = family;
        }
        self.refresh_overlay(window);
    }

    pub fn resolution_mismatch_events(&self) -> &[ResolutionMismatchQuestion] {
        &self.resolution_mismatch_events
    }

    pub fn play_video_in(&mut self, window: ShellWindowId) -> bool {
        if !self.windows.get(&window).is_some_and(|w| w.video.has_video) {
            return false;
        }
        self.pause_other_windows(window);
        if let Some(win) = self.windows.get_mut(&window) {
            win.audio.playing = false;
            win.video.playing = true;
            win.video.last_frame = Some(win.video.shown_frame);
        }
        self.playing_window = Some(window);
        true
    }

    pub fn pause_video_in(&mut self, window: ShellWindowId) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        win.video.playing = false;
        if self.playing_window == Some(window) && !win.audio.playing {
            self.playing_window = None;
        }
        true
    }

    pub fn open_audio_in(&mut self, window: ShellWindowId, name: impl Into<String>) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        let name = name.into();
        win.audio.ready = true;
        win.audio.audio_name = name.clone();
        win.audio.dock_open = true;
        if let Some(doc) = win.active_document() {
            self.tab_media.entry(doc).or_default().audio_name = Some(name);
        }
        true
    }

    pub fn play_audio_in(&mut self, window: ShellWindowId) -> bool {
        if !self.windows.get(&window).is_some_and(|w| w.audio.ready) {
            return false;
        }
        self.pause_other_windows(window);
        if let Some(win) = self.windows.get_mut(&window) {
            win.video.playing = false;
            win.audio.playing = true;
        }
        self.playing_window = Some(window);
        true
    }

    pub fn pause_audio_in(&mut self, window: ShellWindowId) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        win.audio.playing = false;
        if self.playing_window == Some(window) && !win.video.playing {
            self.playing_window = None;
        }
        true
    }

    pub fn move_tab(
        &mut self,
        doc: DocumentId,
        target_window: ShellWindowId,
        index: Option<usize>,
    ) -> bool {
        let Some(source_window) = self.window_of_tab(doc) else {
            return false;
        };
        if !self.windows.contains_key(&target_window) {
            return false;
        }
        if let Some(src) = self.windows.get_mut(&source_window) {
            src.tabs.retain(|&id| id != doc);
            src.current_tab = if src.tabs.is_empty() {
                None
            } else {
                Some(src.current_tab.unwrap_or(0).min(src.tabs.len() - 1))
            };
        }
        let close_source = source_window != target_window
            && self
                .windows
                .get(&source_window)
                .is_some_and(|w| w.tabs.is_empty());
        if let Some(dst) = self.windows.get_mut(&target_window) {
            let insert_at = index.map_or(dst.tabs.len(), |i| i.min(dst.tabs.len()));
            dst.tabs.insert(insert_at, doc);
            dst.current_tab = Some(insert_at);
            dst.tab_bar_shown = true;
        }
        if close_source {
            self.close_shell_window(source_window);
        } else {
            self.sync_window_from_active_tab(source_window, true);
            self.sync_window_video_for_active_tab(source_window);
        }
        self.sync_window_from_active_tab(target_window, true);
        self.sync_window_video_for_active_tab(target_window);
        true
    }

    fn dispatch_command(&mut self, window: ShellWindowId, command: &str) -> bool {
        match command {
            "GLOBAL_CLOSE_PAGE" => self.close_active_tab_in(window),
            _ => false,
        }
    }

    fn pause_other_windows(&mut self, playing: ShellWindowId) {
        for (&wid, win) in &mut self.windows {
            if wid != playing {
                win.video.playing = false;
                win.audio.playing = false;
            }
        }
    }

    fn check_resolution_mismatch(
        &mut self,
        window: ShellWindowId,
        doc: DocumentId,
        video_width: i32,
        video_height: i32,
    ) {
        let (subs_width, subs_height) = self.script_resolution(doc);
        if subs_width <= 0
            || subs_height <= 0
            || (subs_width == video_width && subs_height == video_height)
        {
            return;
        }
        let already_asked = self.windows.get(&window).is_some_and(|w| {
            w.resolution_asked
                .contains(&(doc, video_width, video_height))
        });
        if already_asked {
            return;
        }
        let question = ResolutionMismatchQuestion {
            window,
            document: doc,
            subs_width,
            subs_height,
            video_width,
            video_height,
        };
        if self.active_window == window {
            self.emit_resolution_mismatch(question);
        } else {
            self.pending_resolution_mismatches.insert(window, question);
        }
    }

    fn emit_resolution_mismatch(&mut self, question: ResolutionMismatchQuestion) {
        if let Some(win) = self.windows.get_mut(&question.window) {
            let key = (
                question.document,
                question.video_width,
                question.video_height,
            );
            if !win.resolution_asked.insert(key) {
                return;
            }
            win.resolution_question = Some(question.clone());
            win.focus_owner = WindowFocusOwner::Question("resolutionMismatch".to_owned());
        }
        self.resolution_mismatch_events.push(question);
    }

    fn refresh_overlay(&mut self, window: ShellWindowId) {
        let Some(win) = self.windows.get_mut(&window) else {
            return;
        };
        if win.visual_tool_family > 0 && win.video.has_video {
            win.overlay = vec![OverlayMark {
                family: win.visual_tool_family,
                frame: win.video.shown_frame,
                width: win.video.width,
                height: win.video.height,
            }];
        } else {
            win.overlay.clear();
        }
    }

    fn notify_document_edited(&mut self, doc: DocumentId) {
        let matching_windows: Vec<ShellWindowId> = self
            .windows
            .iter()
            .filter_map(|(&wid, state)| (state.active_document() == Some(doc)).then_some(wid))
            .collect();
        for wid in matching_windows {
            self.sync_window_from_active_tab(wid, true);
        }
    }

    fn sync_window_from_active_tab(&mut self, window: ShellWindowId, bump_signals: bool) {
        let active_doc = self
            .windows
            .get(&window)
            .and_then(ShellWindowState::active_document);
        let Some(doc) = active_doc else {
            if let Some(win) = self.windows.get_mut(&window) {
                win.editing_title.clear();
                win.editor_text.clear();
                win.frames_shown = false;
                win.status_fields = StatusBarFields::default();
                win.status_tooltips = StatusBarController::tooltips_for(&self.i18n, "");
                win.tool_panels = WindowToolPanelsState::default();
                if bump_signals {
                    win.targets_changed_count += 1;
                    win.status_changed_count += 1;
                }
            }
            return;
        };

        let title = self
            .store
            .destination(doc)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map_or_else(
                || self.i18n.get("documents-untitled").into_owned(),
                str::to_owned,
            );
        let first_text = self
            .store
            .session(doc)
            .and_then(|s| s.document().lines().next())
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .unwrap_or_default();
        let (script_width, script_height) = self.script_resolution(doc);
        let is_ass = self
            .store
            .session(doc)
            .is_some_and(|s| s.parts().format == SubtitleFormat::Ass);
        let timecodes_name = self
            .tab_timecodes
            .get(&doc)
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        let has_timecodes = !timecodes_name.is_empty();

        let fields = StatusBarController::fields_for(&StatusBarInputs {
            document: true,
            document_key: doc.0 as usize,
            ass: is_ass,
            script_width,
            script_height,
            ..StatusBarInputs::default()
        });
        let tooltips = StatusBarController::tooltips_for(&self.i18n, &timecodes_name);

        if let Some(win) = self.windows.get_mut(&window) {
            win.editing_title = title;
            win.editor_text = first_text;
            win.frames_shown = win.show_frames && has_timecodes;
            win.status_fields = fields;
            win.status_tooltips = tooltips;
            if bump_signals {
                win.targets_changed_count += 1;
                win.status_changed_count += 1;
            }
        }
        self.sync_tool_panels(window);
    }

    fn sync_tool_panels(&mut self, window: ShellWindowId) {
        let Some(doc) = self
            .windows
            .get(&window)
            .and_then(ShellWindowState::active_document)
        else {
            return;
        };
        let Some(session) = self.store.session(doc) else {
            return;
        };
        let query = self
            .windows
            .get(&window)
            .map(|w| w.tool_panels.find_query.clone())
            .unwrap_or_default();

        let mut style_names = Vec::new();
        for section in &session.parts().sections {
            for record in section.records.iter() {
                if let Record::Style(style) = record {
                    let name = String::from_utf8_lossy(&style.name).into_owned();
                    if !style_names.contains(&name) {
                        style_names.push(name);
                    }
                }
            }
        }
        if style_names.is_empty() {
            style_names.push("Default".to_owned());
        }

        let mut style_counts: HashMap<String, usize> = HashMap::new();
        let mut template_count = 0usize;
        let mut find_match_count = 0usize;
        let mut shifted_text = String::new();
        let mut misspelling = String::new();

        for (idx, line) in session.document().lines().enumerate() {
            let style_name = String::from_utf8_lossy(&line.style).into_owned();
            *style_counts.entry(style_name).or_insert(0) += 1;
            let effect = String::from_utf8_lossy(&line.effect);
            if line.comment && effect.trim_start().starts_with("template") {
                template_count += 1;
            }
            let text = String::from_utf8_lossy(&line.text);
            if idx == 0 {
                shifted_text = text.clone().into_owned();
            }
            if !query.is_empty() && !line.comment {
                find_match_count += text.matches(&query).count();
            }
            if misspelling.is_empty() && !line.comment {
                for word in text.split(|c: char| !c.is_alphabetic()) {
                    if !word.is_empty() && !self.known_words.contains(&word.to_ascii_lowercase()) {
                        misspelling = word.to_owned();
                        break;
                    }
                }
            }
        }

        let style_rows: Vec<String> = style_names
            .iter()
            .map(|name| format!("{name}:{}", style_counts.get(name).copied().unwrap_or(0)))
            .collect();

        if let Some(win) = self.windows.get_mut(&window) {
            win.tool_panels.style_rows = style_rows;
            win.tool_panels.template_count = template_count;
            win.tool_panels.kanji_styles = style_names;
            win.tool_panels.find_match_count = find_match_count;
            win.tool_panels.shifted_text = shifted_text;
            win.tool_panels.misspelling = misspelling;
        }
    }

    fn sync_window_video_for_active_tab(&mut self, window: ShellWindowId) {
        let active_doc = self
            .windows
            .get(&window)
            .and_then(ShellWindowState::active_document);
        let binding = active_doc.and_then(|doc| self.tab_media.get(&doc).cloned());
        if let Some(win) = self.windows.get_mut(&window) {
            if let Some(b) = binding
                && let Some(video_name) = b.video_name
            {
                win.video = WindowVideoState {
                    has_video: true,
                    ready: true,
                    video_name,
                    width: b.video_width,
                    height: b.video_height,
                    shown_frame: b.shown_frame,
                    last_frame: Some(b.shown_frame),
                    playing: false,
                };
            } else {
                win.video = WindowVideoState::default();
            }
        }
        self.refresh_overlay(window);
    }

    fn script_resolution(&self, doc: DocumentId) -> (i32, i32) {
        let Some(session) = self.store.session(doc) else {
            return (0, 0);
        };
        let parse_prop = |key: &[u8]| -> i32 {
            session
                .document()
                .script_info(key)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .and_then(|text| text.trim().parse::<i32>().ok())
                .unwrap_or(0)
        };
        (parse_prop(b"PlayResX"), parse_prop(b"PlayResY"))
    }
}

/// Thin GPUI root chrome view binding a shell window's focus handle, key dispatch,
/// and per-window dock catalog lifecycle (`cx.on_release` cleanup).
pub struct ShellWindowChromeView {
    shell_id: ShellWindowId,
    gpui_window_id: GpuiWindowId,
    focus_handle: FocusHandle,
}

impl ShellWindowChromeView {
    pub fn new(
        shell_id: ShellWindowId,
        gpui_window_id: GpuiWindowId,
        catalog: PanelCatalog,
        cx: &mut Context<Self>,
    ) -> Self {
        register_window_catalog(gpui_window_id, &catalog, cx);
        cx.on_release(move |view: &mut Self, cx: &mut App| {
            unregister_window_catalog(view.gpui_window_id, cx);
            if cx.has_global::<ProjectWindowHost>() {
                cx.update_global::<ProjectWindowHost, _>(|host, _| {
                    host.close_shell_window(view.shell_id);
                });
            }
        })
        .detach();
        Self {
            shell_id,
            gpui_window_id,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn shell_id(&self) -> ShellWindowId {
        self.shell_id
    }
}

impl Focusable for ShellWindowChromeView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ShellWindowChromeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let bg = colour_to_rgba(theme.roles.panel());
        let shell_id = self.shell_id;

        div()
            .id(("shell-window-chrome", shell_id.0))
            .size_full()
            .bg(bg)
            .p(px(ThemeMetrics::SPACING[1]))
            .track_focus(&self.focus_handle)
            .on_key_down(move |event: &KeyDownEvent, _window, cx| {
                if cx.has_global::<ProjectWindowHost>() {
                    cx.update_global::<ProjectWindowHost, _>(|host, _| {
                        host.handle_keystroke(shell_id, &event.keystroke);
                    });
                }
            })
    }
}

fn resolved_theme_bg(theme: BuiltinTheme) -> [u8; 4] {
    let resolved = builtin_resolved(theme, &ThemePicks::default());
    let c = resolved.roles.panel();
    [c.r(), c.g(), c.b(), c.a()]
}

fn strip_window_suffix(name: &str) -> String {
    match name.rsplit_once('~') {
        Some((prefix, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            prefix.to_owned()
        }
        _ => name.to_owned(),
    }
}
