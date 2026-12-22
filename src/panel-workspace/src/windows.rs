use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use gpui::{
    App, BorrowAppContext as _, Context, FocusHandle, Focusable, Global, KeyDownEvent, Keystroke,
    Render, Window, WindowId as GpuiWindowId, div, prelude::*, px,
};
use hikari_dock::{
    PanelCatalog, ScreenRect, register_window_catalog, unregister_window_catalog,
    whole_on_screen_at, whole_on_screens,
};
use hikari_document::{
    DocumentId, DocumentStore, DraftChange, LoadError, Selection, load_ass_file_sync,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    HotkeyWindow, Keymap, MenuBarModel, STATUS_BAR_FIELD_COUNT, StatusBarController,
    StatusBarField, StatusBarFields, StatusBarInputs, active_theme, colour_to_rgba,
    default_menu_bar, set_active_theme,
};
use hikari_subtitle::{LineId, Record, SubtitleFormat};
use hikari_theme::{BuiltinTheme, ThemeMetrics, ThemePicks, builtin_resolved};
use serde::{Deserialize, Serialize};

use crate::log::{AppLog, LogController, LogNotice, LogSeverity};

pub const SHELL_PANEL_NAMES: [&str; 13] = [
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
    "Plugins",
];

const MAX_SESSION_JSON_BYTES: u64 = 4 * 1024 * 1024;

fn read_bounded_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() as u64 <= limit).then_some(buf)
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseKind {
    None,
    Window,
    Quit,
}

impl CloseKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Window => "window",
            Self::Quit => "quit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabDropOutcome {
    Reordered(ShellWindowId, usize),
    MovedToWindow(ShellWindowId, usize),
    OpenedNewWindow(ShellWindowId),
    Stayed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiPanelState {
    pub id: String,
    pub open: bool,
    pub floating: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontCheckRow {
    pub family: String,
    pub first_line: LineId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontCheckReport {
    pub window: ShellWindowId,
    pub document: DocumentId,
    pub rows: Vec<FontCheckRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionWindowRecord {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionTabRecord {
    pub subtitles: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<usize>,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MultiWindowSessionFile {
    pub closed: bool,
    pub windows: Vec<SessionWindowRecord>,
    pub tabs: Vec<SessionTabRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct QuitLayoutPayload {
    preset: String,
    panels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct HostLayoutRecord {
    open_panels: Vec<String>,
    floating_panels: Vec<String>,
}

const TAB_BAR_HEIGHT: i32 = 36;
const TAB_SLOT_WIDTH: i32 = 140;
const MIN_WINDOW_WIDTH: i32 = 640;
const MIN_WINDOW_HEIGHT: i32 = 400;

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
    pub geometry: ScreenRect,
    pub maximized: bool,
    pub visible: bool,
    pub open_panels: HashSet<String>,
    pub floating_panels: HashSet<String>,
    pub visible_floating_panels: HashSet<String>,
    pub preset: String,
    pub pending_review: Vec<DocumentId>,
    pub move_tab_popup_targets: Option<Vec<(ShellWindowId, String)>>,
    pub queued_work_count: usize,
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
        let open_panels: HashSet<String> = ["Grid", "Editor", "Video", "Audio"]
            .into_iter()
            .map(str::to_owned)
            .collect();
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
            geometry: ScreenRect::new(40, 40, 900, 650),
            maximized: false,
            visible: true,
            open_panels,
            floating_panels: HashSet::new(),
            visible_floating_panels: HashSet::new(),
            preset: "Editing".to_owned(),
            pending_review: Vec::new(),
            move_tab_popup_targets: None,
            queued_work_count: 0,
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

    pub fn tab_bar_rect(&self) -> ScreenRect {
        ScreenRect::new(
            self.geometry.x,
            self.geometry.y,
            self.geometry.width,
            TAB_BAR_HEIGHT.min(self.geometry.height),
        )
    }

    pub fn tab_center(&self, index: usize) -> (i32, i32) {
        let x = self.geometry.x + (index as i32) * TAB_SLOT_WIDTH + TAB_SLOT_WIDTH / 2;
        let y = self.geometry.y + TAB_BAR_HEIGHT / 2;
        (x, y)
    }

    pub fn is_panel_open(&self, panel: &str) -> bool {
        self.open_panels.contains(panel)
    }

    pub fn is_panel_floating(&self, panel: &str) -> bool {
        self.floating_panels.contains(panel)
    }

    pub fn has_visible_floating_panels(&self) -> bool {
        !self.visible_floating_panels.is_empty()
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
    tab_presets: HashMap<DocumentId, String>,
    tab_scrolls: HashMap<DocumentId, i32>,
    keymap: Keymap,
    keymap_instance_id: u64,
    theme: BuiltinTheme,
    theme_bg: [u8; 4],
    log: AppLog,
    known_words: HashSet<String>,
    layouts_dir: PathBuf,
    saved_layouts_file: PathBuf,
    saved_layouts: HashMap<String, String>,
    pending_resolution_mismatches: HashMap<ShellWindowId, ResolutionMismatchQuestion>,
    resolution_mismatch_events: Vec<ResolutionMismatchQuestion>,
    screens: Vec<ScreenRect>,
    primary_screen: ScreenRect,
    session_restore_mode: i64,
    startup_offer_kind: String,
    quit_approved: bool,
    close_kind: CloseKind,
    quit_review_count: usize,
    tab_shown_events: Vec<i32>,
    document_written_count: usize,
    i18n: I18n,
}

impl Global for ProjectWindowHost {}

impl ProjectWindowHost {
    pub fn new(layouts_dir: impl Into<PathBuf>, i18n: I18n) -> Self {
        let layouts_dir = layouts_dir.into();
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
        let primary_screen = ScreenRect::new(0, 0, 1920, 1080);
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
            tab_presets: HashMap::new(),
            tab_scrolls: HashMap::new(),
            keymap: Keymap::with_defaults(),
            keymap_instance_id: 1,
            theme,
            theme_bg,
            log: AppLog::new(),
            known_words,
            saved_layouts_file: layouts_dir.join("layouts.json"),
            layouts_dir,
            saved_layouts: HashMap::new(),
            pending_resolution_mismatches: HashMap::new(),
            resolution_mismatch_events: Vec::new(),
            screens: vec![primary_screen],
            primary_screen,
            session_restore_mode: 0,
            startup_offer_kind: String::new(),
            quit_approved: false,
            close_kind: CloseKind::None,
            quit_review_count: 0,
            tab_shown_events: Vec::new(),
            document_written_count: 0,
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
        let Some(removed) = self.windows.remove(&id) else {
            return false;
        };
        for doc in removed.tabs {
            self.tab_media.remove(&doc);
            self.tab_timecodes.remove(&doc);
            self.tab_presets.remove(&doc);
            self.tab_scrolls.remove(&doc);
        }
        self.pending_resolution_mismatches.remove(&id);
        if self.playing_window == Some(id) {
            self.playing_window = None;
        }
        let fallback = self
            .visible_window_ids()
            .into_iter()
            .next()
            .or_else(|| self.windows.keys().next().copied());
        if let Some(fallback) = fallback {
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

    pub fn log(&self) -> std::sync::MutexGuard<'_, LogController> {
        self.log.lock()
    }

    /// Makes this model post to and read the application's one Log.
    pub fn set_app_log(&mut self, log: AppLog) {
        self.log = log;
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
        if !self.windows.get(&id).is_some_and(|w| w.visible) {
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
        let doc = win.tabs[index];
        if let Some(preset) = self.tab_presets.get(&doc).cloned() {
            win.preset = preset;
        }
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
        if !self.windows.get(&window).is_some_and(|w| w.visible) {
            return false;
        }
        self.activate_shell_window(window);
        if keystroke.modifiers.alt
            && !keystroke.modifiers.control
            && !keystroke.modifiers.shift
            && keystroke.key.eq_ignore_ascii_case("f4")
        {
            return self.request_close_window(window);
        }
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
        let mut log = self.log.lock();
        log.set_notice_listener_connected(true);
        log.notice(severity, title.clone(), text.clone(), "", window.0 as i32);
        drop(log);
        if let Some(win) = self.windows.get_mut(&window) {
            win.toasts.push(WindowToast {
                severity,
                title,
                text,
            });
        }
    }

    pub fn log_notices(&self) -> Vec<LogNotice> {
        self.log.lock().notices().iter().cloned().collect()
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
        if !self.windows.get(&target_window).is_some_and(|w| w.visible) {
            return false;
        }
        if source_window == target_window {
            let Some(win) = self.windows.get_mut(&source_window) else {
                return false;
            };
            let Some(old_idx) = win.tabs.iter().position(|&id| id == doc) else {
                return false;
            };
            win.tabs.remove(old_idx);
            let insert_at = index.map_or(win.tabs.len(), |i| i.min(win.tabs.len()));
            win.tabs.insert(insert_at, doc);
            win.current_tab = Some(insert_at);
            self.sync_window_from_active_tab(source_window, true);
            return true;
        }
        if let Some(src) = self.windows.get_mut(&source_window) {
            src.tabs.retain(|&id| id != doc);
            src.current_tab = if src.tabs.is_empty() {
                None
            } else {
                Some(src.current_tab.unwrap_or(0).min(src.tabs.len() - 1))
            };
        }
        let empty_source = self
            .windows
            .get(&source_window)
            .is_some_and(|w| w.tabs.is_empty());
        if let Some(dst) = self.windows.get_mut(&target_window) {
            let insert_at = index.map_or(dst.tabs.len(), |i| i.min(dst.tabs.len()));
            dst.tabs.insert(insert_at, doc);
            dst.current_tab = Some(insert_at);
            dst.tab_bar_shown = true;
            if let Some(preset) = self.tab_presets.get(&doc).cloned() {
                dst.preset = preset;
            }
        }
        if empty_source {
            if source_window == ShellWindowId(0) {
                self.hide_first_window_as_host();
            } else {
                self.close_shell_window(source_window);
            }
        } else {
            if let Some(rem_doc) = self
                .windows
                .get(&source_window)
                .and_then(ShellWindowState::active_document)
                && let Some(preset) = self.tab_presets.get(&rem_doc).cloned()
                && let Some(src) = self.windows.get_mut(&source_window)
            {
                src.preset = preset;
            }
            self.sync_window_from_active_tab(source_window, true);
            self.sync_window_video_for_active_tab(source_window);
        }
        self.sync_window_from_active_tab(target_window, true);
        self.sync_window_video_for_active_tab(target_window);
        self.activate_shell_window(target_window);
        if let Some(&scroll) = self.tab_scrolls.get(&doc) {
            self.tab_shown_events.push(scroll);
        }
        true
    }

    pub fn set_screens(&mut self, screens: Vec<ScreenRect>, primary: ScreenRect) {
        self.screens = if screens.is_empty() {
            vec![primary]
        } else {
            screens
        };
        self.primary_screen = primary;
    }

    pub fn primary_screen(&self) -> ScreenRect {
        self.primary_screen
    }

    pub fn set_window_geometry(&mut self, window: ShellWindowId, rect: ScreenRect) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        win.geometry = rect;
        true
    }

    pub fn set_window_maximized(&mut self, window: ShellWindowId, maximized: bool) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        win.maximized = maximized;
        true
    }

    pub fn set_panel_floating(
        &mut self,
        window: ShellWindowId,
        panel: &str,
        floating: bool,
    ) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        if floating {
            win.open_panels.insert(panel.to_owned());
            win.floating_panels.insert(panel.to_owned());
            if win.visible {
                win.visible_floating_panels.insert(panel.to_owned());
            }
        } else {
            win.floating_panels.remove(panel);
            win.visible_floating_panels.remove(panel);
        }
        true
    }

    pub fn queue_window_work(&mut self, window: ShellWindowId) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.queued_work_count += 1;
        }
    }

    pub fn apply_preset_in(&mut self, window: ShellWindowId, preset: &str) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        win.preset = preset.to_owned();
        if preset == "Timing" {
            win.open_panels.remove("Video");
        } else {
            win.open_panels.insert("Video".to_owned());
        }
        if let Some(doc) = win.active_document() {
            self.tab_presets.insert(doc, preset.to_owned());
        }
        true
    }

    pub fn set_target_scroll(&mut self, scroll: i32) {
        if let Some(doc) = self.editing_target() {
            self.tab_scrolls.insert(doc, scroll);
        }
    }

    pub fn tab_shown_events(&self) -> &[i32] {
        &self.tab_shown_events
    }

    pub fn document_written_count(&self) -> usize {
        self.document_written_count
    }

    pub fn set_session_restore_mode(&mut self, mode: i64) {
        self.session_restore_mode = mode;
    }

    pub fn startup_offer_kind(&self) -> &str {
        &self.startup_offer_kind
    }

    pub fn quit_approved(&self) -> bool {
        self.quit_approved
    }

    pub fn close_kind(&self) -> CloseKind {
        self.close_kind
    }

    pub fn quit_review_count(&self) -> usize {
        self.quit_review_count
    }

    pub fn last_session_path(&self) -> PathBuf {
        self.layouts_dir.join("last-session.hksession")
    }

    pub fn quit_layout_path(&self) -> PathBuf {
        self.layouts_dir.join("layout.json")
    }

    pub fn host_layout_path(&self) -> PathBuf {
        self.layouts_dir.join("host-layout.json")
    }

    pub fn visible_window_ids(&self) -> Vec<ShellWindowId> {
        self.windows
            .values()
            .filter(|w| w.visible)
            .map(|w| w.id)
            .collect()
    }

    pub fn newest_visible_window(&self) -> Option<ShellWindowId> {
        self.windows
            .values()
            .filter(|w| w.visible && w.id != ShellWindowId(0))
            .map(|w| w.id)
            .max()
    }

    pub fn all_tabs(&self) -> Vec<DocumentId> {
        self.windows
            .values()
            .filter(|w| w.visible)
            .flat_map(|w| w.tabs.iter().copied())
            .collect()
    }

    pub fn window_tab_titles(&self, window: ShellWindowId) -> Vec<String> {
        let Some(win) = self.windows.get(&window) else {
            return Vec::new();
        };
        win.tabs
            .iter()
            .enumerate()
            .map(|(idx, &doc)| {
                let name = self
                    .store
                    .destination(doc)
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map_or_else(
                        || self.i18n.get("documents-untitled").into_owned(),
                        str::to_owned,
                    );
                if win.current_tab == Some(idx) {
                    format!("{name}*")
                } else {
                    name
                }
            })
            .collect()
    }

    pub fn build_session_file(&self, closed: bool) -> MultiWindowSessionFile {
        let visible_windows: Vec<&ShellWindowState> =
            self.windows.values().filter(|w| w.visible).collect();
        let multi = visible_windows.len() > 1;
        let mut windows = Vec::with_capacity(visible_windows.len());
        let mut tabs = Vec::new();
        for (slot, win) in visible_windows.iter().enumerate() {
            windows.push(SessionWindowRecord {
                x: win.geometry.x,
                y: win.geometry.y,
                width: win.geometry.width,
                height: win.geometry.height,
                maximized: win.maximized,
                active: win.id == self.active_window,
            });
            for (tab_idx, &doc) in win.tabs.iter().enumerate() {
                if let Some(path) = self.store.destination(doc) {
                    tabs.push(SessionTabRecord {
                        subtitles: path.to_string_lossy().into_owned(),
                        window: if multi { Some(slot) } else { None },
                        active: win.current_tab == Some(tab_idx),
                    });
                }
            }
        }
        MultiWindowSessionFile {
            closed,
            windows,
            tabs,
        }
    }

    pub fn save_session_to(&self, path: &Path, closed: bool) -> Option<MultiWindowSessionFile> {
        let session = self.build_session_file(closed);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let json = serde_json::to_vec_pretty(&session).ok()?;
        fs::write(path, json).ok()?;
        Some(session)
    }

    pub fn write_crash_session(&self) {
        let path = self.last_session_path();
        let _ = self.save_session_to(&path, false);
    }

    pub fn load_session_from(&mut self, path: &Path) -> bool {
        let Some(bytes) = read_bounded_bytes(path, MAX_SESSION_JSON_BYTES) else {
            return false;
        };
        let Ok(session) = serde_json::from_slice::<MultiWindowSessionFile>(&bytes) else {
            return false;
        };
        self.apply_session_file(session)
    }

    pub fn apply_session_file(&mut self, session: MultiWindowSessionFile) -> bool {
        let non_primary: Vec<ShellWindowId> = self
            .windows
            .keys()
            .copied()
            .filter(|&id| id != ShellWindowId(0))
            .collect();
        for id in non_primary {
            self.windows.remove(&id);
        }
        if let Some(w0) = self.windows.get_mut(&ShellWindowId(0)) {
            w0.visible = true;
            w0.tabs.clear();
            w0.current_tab = None;
            w0.tab_bar_shown = false;
            w0.visible_floating_panels = w0.floating_panels.clone();
        }
        let mut slot_ids = Vec::new();
        let mut active_slot = 0usize;
        if session.windows.is_empty() {
            slot_ids.push(ShellWindowId(0));
        } else {
            for (slot, rec) in session.windows.iter().enumerate() {
                let wid = if slot == 0 {
                    ShellWindowId(0)
                } else {
                    self.open_shell_window()
                };
                let raw = ScreenRect::new(rec.x, rec.y, rec.width, rec.height);
                let placed = whole_on_screens(raw, &self.screens, self.primary_screen);
                if let Some(win) = self.windows.get_mut(&wid) {
                    win.geometry = placed;
                    win.maximized = rec.maximized;
                    win.visible = true;
                }
                if rec.active {
                    active_slot = slot;
                }
                slot_ids.push(wid);
            }
        }
        let mut chosen_tab_per_window: HashMap<ShellWindowId, usize> = HashMap::new();
        for tab in &session.tabs {
            let slot = tab.window.unwrap_or(0);
            let wid = slot_ids.get(slot).copied().unwrap_or(ShellWindowId(0));
            if self.open_file_in(wid, Path::new(&tab.subtitles)).is_ok()
                && tab.active
                && let Some(win) = self.windows.get(&wid)
            {
                chosen_tab_per_window.insert(wid, win.tabs.len().saturating_sub(1));
            }
        }
        for (wid, idx) in chosen_tab_per_window {
            self.select_tab_in(wid, idx);
        }
        let active_wid = slot_ids
            .get(active_slot)
            .copied()
            .unwrap_or(ShellWindowId(0));
        self.activate_shell_window(active_wid);
        self.startup_offer_kind.clear();
        true
    }

    pub fn relaunch_from_last_session(
        layouts_dir: impl Into<PathBuf>,
        session_restore_mode: i64,
        screens: Vec<ScreenRect>,
        primary: ScreenRect,
        i18n: I18n,
    ) -> Self {
        let mut host = Self::new(layouts_dir, i18n);
        host.set_screens(screens, primary);
        host.set_session_restore_mode(session_restore_mode);
        let host_layout_path = host.host_layout_path();
        if let Some(bytes) = read_bounded_bytes(&host_layout_path, MAX_SESSION_JSON_BYTES)
            && let Ok(layout) = serde_json::from_slice::<HostLayoutRecord>(&bytes)
            && let Some(w0) = host.windows.get_mut(&ShellWindowId(0))
        {
            w0.open_panels = layout.open_panels.into_iter().collect();
            w0.floating_panels = layout.floating_panels.into_iter().collect();
            w0.visible_floating_panels = w0.floating_panels.clone();
        }
        let session_path = host.last_session_path();
        if let Some(bytes) = read_bounded_bytes(&session_path, MAX_SESSION_JSON_BYTES)
            && let Ok(session) = serde_json::from_slice::<MultiWindowSessionFile>(&bytes)
        {
            if !session.closed {
                host.startup_offer_kind = "crash".to_owned();
            } else if session_restore_mode == 2 {
                host.apply_session_file(session);
            } else if session_restore_mode == 1 {
                host.startup_offer_kind = "ask".to_owned();
            }
        }
        host
    }

    pub fn restore_startup_session(&mut self) -> bool {
        let path = self.last_session_path();
        self.load_session_from(&path)
    }

    pub fn save_layout_for_quit(&self) -> bool {
        let Some(win) = self.windows.get(&self.active_window) else {
            return false;
        };
        let payload = QuitLayoutPayload {
            preset: win.preset.clone(),
            panels: win.open_panels.iter().cloned().collect(),
        };
        let path = self.quit_layout_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        serde_json::to_vec_pretty(&payload)
            .ok()
            .and_then(|bytes| fs::write(path, bytes).ok())
            .is_some()
    }

    pub fn read_quit_layout_preset(bytes: &[u8]) -> Option<String> {
        serde_json::from_slice::<QuitLayoutPayload>(bytes)
            .ok()
            .map(|p| p.preset)
    }

    pub fn save_host_layout(&self) -> bool {
        let Some(w0) = self.windows.get(&ShellWindowId(0)) else {
            return false;
        };
        let record = HostLayoutRecord {
            open_panels: w0.open_panels.iter().cloned().collect(),
            floating_panels: w0.floating_panels.iter().cloned().collect(),
        };
        let path = self.host_layout_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        serde_json::to_vec_pretty(&record)
            .ok()
            .and_then(|bytes| fs::write(path, bytes).ok())
            .is_some()
    }

    pub fn request_close_window(&mut self, window: ShellWindowId) -> bool {
        if !self.windows.get(&window).is_some_and(|w| w.visible) {
            return false;
        }
        if self.visible_window_ids().len() <= 1 {
            return self.request_quit_from(window);
        }
        self.close_kind = CloseKind::Window;
        let dirty: Vec<DocumentId> = self
            .windows
            .get(&window)
            .map(|w| {
                w.tabs
                    .iter()
                    .copied()
                    .filter(|&doc| self.store.session(doc).is_some_and(|s| s.is_dirty()))
                    .collect()
            })
            .unwrap_or_default();
        if !dirty.is_empty() {
            if let Some(win) = self.windows.get_mut(&window) {
                win.pending_review = dirty;
            }
            return true;
        }
        self.finish_close_window(window);
        true
    }

    pub fn request_quit_from(&mut self, window: ShellWindowId) -> bool {
        if !self.windows.get(&window).is_some_and(|w| w.visible) {
            return false;
        }
        self.close_kind = CloseKind::Quit;
        self.quit_review_count += 1;
        let dirty: Vec<DocumentId> = self
            .all_tabs()
            .into_iter()
            .filter(|&doc| self.store.session(doc).is_some_and(|s| s.is_dirty()))
            .collect();
        if !dirty.is_empty() {
            if let Some(win) = self.windows.get_mut(&window) {
                win.pending_review = dirty;
            }
            return true;
        }
        self.finish_quit();
        true
    }

    pub fn cancel_close_review(&mut self, window: ShellWindowId) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.pending_review.clear();
        }
        self.close_kind = CloseKind::None;
    }

    pub fn discard_close_review(&mut self, window: ShellWindowId) -> bool {
        if let Some(win) = self.windows.get_mut(&window) {
            win.pending_review.clear();
        }
        match self.close_kind {
            CloseKind::Window => {
                self.finish_close_window(window);
                true
            }
            CloseKind::Quit => {
                self.finish_quit();
                true
            }
            CloseKind::None => false,
        }
    }

    fn finish_close_window(&mut self, window: ShellWindowId) {
        if window == ShellWindowId(0) {
            self.hide_first_window_as_host();
        } else {
            if let Some(win) = self.windows.get_mut(&window) {
                win.queued_work_count = 0;
            }
            self.close_shell_window(window);
        }
        self.write_crash_session();
        self.close_kind = CloseKind::None;
    }

    fn hide_first_window_as_host(&mut self) {
        let removed_tabs = if let Some(w0) = self.windows.get_mut(&ShellWindowId(0)) {
            w0.visible = false;
            w0.visible_floating_panels.clear();
            w0.current_tab = None;
            w0.tab_bar_shown = false;
            w0.pending_review.clear();
            w0.queued_work_count = 0;
            std::mem::take(&mut w0.tabs)
        } else {
            Vec::new()
        };
        for doc in removed_tabs {
            self.tab_media.remove(&doc);
            self.tab_timecodes.remove(&doc);
            self.tab_presets.remove(&doc);
            self.tab_scrolls.remove(&doc);
        }
        if let Some(next_visible) = self.visible_window_ids().into_iter().next() {
            self.active_window = next_visible;
            self.focused_window = next_visible;
            self.last_used_window = next_visible;
        }
    }

    fn finish_quit(&mut self) {
        let session_path = self.last_session_path();
        let _ = self.save_session_to(&session_path, true);
        self.quit_approved = true;
        for win in self.windows.values_mut() {
            win.visible = false;
            win.visible_floating_panels.clear();
            win.pending_review.clear();
        }
        self.close_kind = CloseKind::None;
    }

    pub fn api_set_panel_open(&mut self, panel: &str, open: bool) -> bool {
        let target = self.last_used_window;
        let Some(win) = self.windows.get_mut(&target) else {
            return false;
        };
        if open {
            win.open_panels.insert(panel.to_owned());
        } else {
            win.open_panels.remove(panel);
        }
        true
    }

    pub fn api_focus_panel(&mut self, panel: &str) -> bool {
        let target = self.last_used_window;
        self.windows
            .get(&target)
            .is_some_and(|w| w.visible && w.open_panels.contains(panel))
    }

    pub fn api_run_command(&mut self, command: &str) -> bool {
        let target = self.last_used_window;
        match command {
            "GLOBAL_SEARCH" => self.api_set_panel_open("Search", true),
            "GLOBAL_PLUGINS" => self.api_set_panel_open("Plugins", true),
            other => self.dispatch_command(target, other),
        }
    }

    pub fn api_panels(&self) -> Vec<ApiPanelState> {
        let Some(win) = self.windows.get(&self.last_used_window) else {
            return Vec::new();
        };
        SHELL_PANEL_NAMES
            .iter()
            .map(|&name| ApiPanelState {
                id: name.to_owned(),
                open: win.open_panels.contains(name),
                floating: win.floating_panels.contains(name),
            })
            .collect()
    }

    pub fn open_forwarded_paths(&mut self, paths: &[PathBuf]) -> Vec<DocumentId> {
        let target = self.last_used_window;
        let mut opened = Vec::new();
        for path in paths {
            if let Ok(doc) = self.open_file_in(target, path) {
                opened.push(doc);
            }
        }
        opened
    }

    pub fn move_tab_target_windows(&self, source: ShellWindowId) -> Vec<(ShellWindowId, String)> {
        self.windows
            .values()
            .filter(|w| w.visible && w.id != source)
            .map(|w| (w.id, w.editing_title.clone()))
            .collect()
    }

    pub fn open_move_tab_popup(&mut self, window: ShellWindowId) -> bool {
        let targets = self.move_tab_target_windows(window);
        if targets.is_empty() {
            return false;
        }
        if let Some(win) = self.windows.get_mut(&window) {
            win.move_tab_popup_targets = Some(targets);
            return true;
        }
        false
    }

    pub fn trigger_move_tab_popup(&mut self, window: ShellWindowId, target_index: usize) -> bool {
        let Some(doc) = self
            .windows
            .get(&window)
            .and_then(ShellWindowState::active_document)
        else {
            return false;
        };
        let target = self
            .windows
            .get_mut(&window)
            .and_then(|w| w.move_tab_popup_targets.take())
            .and_then(|list| list.get(target_index).map(|(wid, _)| *wid));
        let Some(target_window) = target else {
            return false;
        };
        self.move_tab(doc, target_window, None)
    }

    pub fn move_tab_to_new_window(
        &mut self,
        doc: DocumentId,
        drop_point: Option<(i32, i32)>,
    ) -> Option<ShellWindowId> {
        let source_window = self.window_of_tab(doc)?;
        let source_geom = self.windows.get(&source_window)?.geometry;
        let width = source_geom.width.max(MIN_WINDOW_WIDTH);
        let height = source_geom.height.max(MIN_WINDOW_HEIGHT);
        let new_id = self.open_shell_window();
        let placed = if let Some((px_x, px_y)) = drop_point {
            let candidate = ScreenRect::new(px_x - 30, px_y - 20, width, height);
            whole_on_screen_at(candidate, (px_x, px_y), &self.screens, self.primary_screen)
        } else {
            let candidate = ScreenRect::new(source_geom.x + 30, source_geom.y + 30, width, height);
            whole_on_screens(candidate, &self.screens, self.primary_screen)
        };
        if let Some(win) = self.windows.get_mut(&new_id) {
            win.geometry = placed;
        }
        if self.move_tab(doc, new_id, None) {
            Some(new_id)
        } else {
            self.close_shell_window(new_id);
            None
        }
    }

    pub fn drop_tab_at(
        &mut self,
        source_window: ShellWindowId,
        tab_index: usize,
        drop_point: (i32, i32),
    ) -> TabDropOutcome {
        let Some(doc) = self
            .windows
            .get(&source_window)
            .and_then(|w| w.tabs.get(tab_index).copied())
        else {
            return TabDropOutcome::Stayed;
        };
        let visible_windows: Vec<(ShellWindowId, ScreenRect, ScreenRect, usize)> = self
            .windows
            .values()
            .filter(|w| w.visible)
            .map(|w| (w.id, w.tab_bar_rect(), w.geometry, w.tabs.len()))
            .collect();

        for (wid, bar_rect, _, tab_count) in &visible_windows {
            if bar_rect.contains_point(drop_point.0, drop_point.1) {
                let rel_x = (drop_point.0 - bar_rect.x).max(0);
                let slot = ((rel_x / TAB_SLOT_WIDTH) as usize).min(*tab_count);
                if *wid == source_window {
                    let target_idx = slot.min(tab_count.saturating_sub(1));
                    self.move_tab(doc, source_window, Some(target_idx));
                    return TabDropOutcome::Reordered(source_window, target_idx);
                }
                self.move_tab(doc, *wid, Some(slot));
                return TabDropOutcome::MovedToWindow(*wid, slot);
            }
        }
        for (_, _, body_rect, _) in &visible_windows {
            if body_rect.contains_point(drop_point.0, drop_point.1) {
                return TabDropOutcome::Stayed;
            }
        }
        match self.move_tab_to_new_window(doc, Some(drop_point)) {
            Some(opened) => TabDropOutcome::OpenedNewWindow(opened),
            None => TabDropOutcome::Stayed,
        }
    }

    pub fn collect_fonts_in_active_window(&self) -> Option<FontCheckReport> {
        let window = self.active_window;
        let doc = self.editing_target()?;
        let session = self.store.session(doc)?;
        let mut style_fonts: HashMap<String, String> = HashMap::new();
        for section in &session.parts().sections {
            for record in section.records.iter() {
                if let Record::Style(style) = record {
                    let name = String::from_utf8_lossy(&style.name).into_owned();
                    let font = style
                        .fields
                        .get(1)
                        .map(|f| String::from_utf8_lossy(f).trim().to_owned())
                        .unwrap_or_default();
                    if !font.is_empty() {
                        style_fonts.insert(name, font);
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        for line in session.document().lines() {
            if line.comment {
                continue;
            }
            let style_name = String::from_utf8_lossy(&line.style);
            if let Some(font) = style_fonts.get(style_name.as_ref())
                && seen.insert(font.clone())
            {
                rows.push(FontCheckRow {
                    family: font.clone(),
                    first_line: line.id,
                });
            }
            let text = String::from_utf8_lossy(&line.text);
            for family in extract_fn_override_fonts(&text) {
                if seen.insert(family.clone()) {
                    rows.push(FontCheckRow {
                        family,
                        first_line: line.id,
                    });
                }
            }
        }
        Some(FontCheckReport {
            window,
            document: doc,
            rows,
        })
    }

    pub fn choose_collected_font(&mut self, report: &FontCheckReport, row_index: usize) -> bool {
        let Some(row) = report.rows.get(row_index) else {
            return false;
        };
        if !self.activate_shell_window(report.window) {
            return false;
        }
        if let Some(tab_idx) = self
            .windows
            .get(&report.window)
            .and_then(|w| w.tabs.iter().position(|&id| id == report.document))
        {
            self.select_tab_in(report.window, tab_idx);
        }
        if let Some(session) = self.store.session_mut(report.document) {
            let mut selected = std::collections::BTreeSet::new();
            selected.insert(row.first_line);
            session.set_selection(Selection {
                active: Some(row.first_line),
                anchor: Some(row.first_line),
                selected,
                ..Selection::default()
            });
            return true;
        }
        false
    }

    fn dispatch_command(&mut self, window: ShellWindowId, command: &str) -> bool {
        match command {
            "GLOBAL_CLOSE_PAGE" => self.close_active_tab_in(window),
            "GLOBAL_QUIT" => self.request_quit_from(window),
            "GLOBAL_MOVE_TAB_TO_NEW_WINDOW" => self
                .windows
                .get(&window)
                .and_then(ShellWindowState::active_document)
                .and_then(|doc| self.move_tab_to_new_window(doc, None))
                .is_some(),
            "GLOBAL_MOVE_TAB_TO_WINDOW" => self.open_move_tab_popup(window),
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

fn extract_fn_override_fonts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        let block = &after_open[..close];
        let mut cursor = block;
        while let Some(pos) = cursor.find("\\fn") {
            let after_fn = &cursor[pos + 3..];
            let end = after_fn.find('\\').unwrap_or(after_fn.len());
            let family = after_fn[..end].trim();
            if !family.is_empty() {
                out.push(family.to_owned());
            }
            cursor = &after_fn[end..];
        }
        rest = &after_open[close + 1..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_plugins_command_opens_plugins_panel() {
        let mut host = ProjectWindowHost::new(std::env::temp_dir(), I18n::bundled());
        assert!(
            !host
                .api_panels()
                .iter()
                .find(|p| p.id == "Plugins")
                .expect("Plugins panel listed")
                .open
        );
        assert!(host.api_run_command("GLOBAL_PLUGINS"));
        assert!(
            host.api_panels()
                .iter()
                .find(|p| p.id == "Plugins")
                .expect("Plugins panel listed")
                .open
        );
        assert!(host.api_focus_panel("Plugins"));
    }
}
