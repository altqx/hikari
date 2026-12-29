use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, ClipboardItem, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, Global, KeyDownEvent, ListAlignment,
    ListState, MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription,
    Task, WeakEntity, Window, accesskit, div, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, DockToolbarRoom, Panel, PanelEvent};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{Defaults, MemoryStorage, Settings, WindowId as SettingsWindowId, ids};
use hikari_shell::controls::{
    Button, CONTROL_HEIGHT, LazyRows, ScrollBar, TextField, ToolButton, draw_while_focused,
    follow_rows, reveal_row, scroll_area, theme_icon, when_in_view,
};
use hikari_shell::{
    CommandDescriptor, CommandError, CommandRegistry, ContextMenuSpec, DialogButton,
    DialogButtonRole, DialogSpec, EmptyStateView, HotkeyWindow, I18nEntity, I18nHandle,
    LayoutDirection, LocaleChanged, LocaleDirectionExt as _, LogNoticeRequest, LogSeverity,
    MenuItem, NEW_FORMAT_HSS, PanelDescriptor, PanelRegistration, ProjectChanged, ProjectsHandle,
    SettingsChanged, SettingsHandle, WorkspaceHandle, active_theme, colour_to_rgba, command_window,
    panel_padding_px, panel_window, post_notice, register_panel_menu, show_context_menu,
    show_dialog, window_project,
};
use hikari_theme::{TypeRole, UiFontStyled};
use hikari_workspace::explorer::{FileKind, classify, opens_as_media};
use hikari_workspace::explorer_model::{
    EntryTransfer, ExplorerModel, ExplorerOpError, ExplorerRow, ExplorerRowKind, NameProblem,
    ScannedFile, TrashHandler,
};
use hikari_workspace::{PROJECT_FOLDER, Workspace};
use serde_json::json;

use crate::folder_watch::{FolderChange, FolderWatch};
use crate::git_status::{ExplorerGitMap, RowGitDecoration};
use crate::text_file::{TextFileError, canonical_tab_path, is_known_binary_file};
use crate::text_file_tab::{format_text_file_error, open_text_file_or_notify};

pub const EXPLORER_PANEL_NAME: &str = "Explorer";
pub const EXPLORER_TOGGLE_COMMAND: &str = "GLOBAL_SHOW_EXPLORER";
pub const EXPLORER_MIN_WIDTH_PX: f32 = 180.0;
pub const EXPLORER_DEFAULT_WIDTH_PX: f32 = 240.0;

const RESCAN_DELAY: Duration = Duration::from_millis(100);
const GIT_STATUS_DEBOUNCE: Duration = Duration::from_millis(150);
const PANEL_ACTION_COMMAND: &str = "explorer.panel_action";
const GROUP_BY_NAME_COMMAND: &str = "explorer.group_by_name";
const ALL_FILES_COMMAND: &str = "explorer.all_files";
const TRASH_FTL: &str = "explorer-move-to-the-trash-9ea9d5cf";
const TOOLBAR_GAP: f32 = 2.0;
const TOOLBAR_WIDTH: f32 = 4.0 * CONTROL_HEIGHT + 3.0 * TOOLBAR_GAP;

/// Returns the static Fluent-keyed dock descriptor for the workspace Explorer panel.
pub fn explorer_panel_descriptor() -> PanelDescriptor {
    PanelDescriptor {
        icon: Some("explorer".into()),
        preferred_placement: DockPlacement::Left,
        minimum_body_hint: size(px(EXPLORER_MIN_WIDTH_PX), px(160.0)),
        toggle_command: Some(EXPLORER_TOGGLE_COMMAND.into()),
        ..PanelDescriptor::new(EXPLORER_PANEL_NAME, "explorer-explorer")
    }
}

/// Formats `path` using the platform's native path separator.
pub fn to_native_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        raw.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        raw.into_owned()
    }
}

/// Parses keyframe frame numbers from a `# keyframe format v1` text file.
pub fn parse_keyframes_v1(text: &str) -> Vec<i32> {
    let mut frames = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("fps") {
            continue;
        }
        if let Ok(frame) = trimmed.parse::<i32>() {
            frames.push(frame);
        }
    }
    frames
}

/// Focus target inside the workspace window for keyboard routing tests.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExplorerFocusTarget {
    #[default]
    Grid,
    Video,
    ExplorerList,
    ExplorerInlineField,
}

/// Keyboard input handled by [`ExplorerPanelController::handle_key`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExplorerKey {
    Left,
    Right,
    Up,
    Down,
    Enter,
    F2,
    Delete,
    Cut,
    Copy,
    Paste,
}

/// Internal Explorer clipboard entry for Cut/Copy/Paste file operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExplorerClipboard {
    Cut(PathBuf),
    Copy(PathBuf),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TransferKind {
    PasteCut,
    PasteCopy,
    Duplicate,
}

struct TransferRequest {
    source: PathBuf,
    folder: PathBuf,
    kind: TransferKind,
}

/// Outcome returned when activating or opening a row in the explorer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExplorerOpenOutcome {
    None,
    ToggledFolder,
    OpenedSubtitle(DocumentId),
    OpenedVideo(PathBuf),
    LoadedKeyframes(Vec<i32>),
    OpenedAudio(PathBuf),
    OpenedProjectSettings,
    OpenedText(PathBuf),
    OpenedOther(PathBuf),
}

/// One row in an Explorer context or panel options menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerMenuItem {
    pub id: String,
    pub label: String,
    pub separator: bool,
    pub enabled: bool,
    pub checkable: bool,
    pub checked: bool,
}

impl ExplorerMenuItem {
    fn action(id: &str, label: String, enabled: bool) -> Self {
        Self {
            id: id.to_owned(),
            label,
            separator: false,
            enabled,
            checkable: false,
            checked: false,
        }
    }

    fn toggle(id: &str, label: String, checked: bool) -> Self {
        Self {
            id: id.to_owned(),
            label,
            separator: false,
            enabled: true,
            checkable: true,
            checked,
        }
    }

    fn separator() -> Self {
        Self {
            id: "|".to_owned(),
            label: String::new(),
            separator: true,
            enabled: false,
            checkable: false,
            checked: false,
        }
    }
}

/// Metadata tracked for each open tab in the Explorer controller.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerTabRecord {
    pub id: DocumentId,
    pub path: Option<PathBuf>,
    pub title: String,
    pub untouched_untitled: bool,
}

/// Video + audio state attached to the active tab for Explorer media-routing checks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExplorerVideoState {
    pub has_video: bool,
    pub video_path: Option<PathBuf>,
    pub frame: i32,
    pub keyframes: Vec<i32>,
    pub audio_ready: bool,
    pub audio_path: Option<PathBuf>,
}

/// Active inline rename, new-file, or new-folder edit inside the Explorer panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExplorerInlineEditKind {
    Rename {
        target: PathBuf,
    },
    NewFile {
        folder: PathBuf,
        subtitle_only: bool,
    },
    NewFolder {
        folder: PathBuf,
    },
}

/// The name being typed in the Explorer panel (F2 rename or New subtitle file).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerInlineEdit {
    pub kind: ExplorerInlineEditKind,
    pub text: String,
    /// The end of the part that starts selected: the name without its extension.
    pub stem: usize,
    pub problem: Option<String>,
}

/// Pending confirmation prompt before moving an item to the trash.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerTrashPrompt {
    pub path: PathBuf,
    pub is_folder: bool,
    pub message: String,
}

const MAX_EXPLORER_TEXT_BYTES: u64 = 4 * 1024 * 1024;

fn read_bounded_string(path: &Path, limit: u64) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > limit {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn read_project_excludes(project_root: &Path) -> Option<Vec<String>> {
    let toml_path = project_root.join(PROJECT_FOLDER).join("project.toml");
    let raw = read_bounded_string(&toml_path, MAX_EXPLORER_TEXT_BYTES)?;
    let value: toml::Value = toml::from_str(&raw).ok()?;
    let arr = value.get("explorer")?.get("exclude")?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect(),
    )
}

fn format_name_problem(i18n: &I18n, name: &str, problem: &NameProblem) -> String {
    match problem {
        NameProblem::Empty => i18n.get("explorer-type-a-name").into_owned(),
        NameProblem::DotEntry => {
            let mut args = FluentArgs::new();
            args.set("arg1", name);
            i18n.format("explorer-can-t-be-a-name", &args)
        }
        NameProblem::InvalidCharacters => {
            let mut args = FluentArgs::new();
            args.set("arg1", "/ \\");
            i18n.format("explorer-a-name-can-t-contain", &args)
        }
        NameProblem::AlreadyExists => {
            let mut args = FluentArgs::new();
            args.set("arg1", name);
            i18n.format("explorer-is-already-in-this-folder", &args)
        }
    }
}

fn stem_len(name: &str) -> usize {
    name.rfind('.').filter(|&dot| dot > 0).unwrap_or(name.len())
}

fn clean_compare_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        if !matches!(comp, std::path::Component::CurDir) {
            out.push(comp);
        }
    }
    out
}

/// Controller coordinating the L0 [`ExplorerModel`], dock state, tabs, media routing,
/// inline rename/new-file fields, menus, and settings persistence.
pub struct ExplorerPanelController {
    model: ExplorerModel,
    workspace: Workspace,
    tabs: BTreeMap<DocumentId, ExplorerTabRecord>,
    settings: Settings<MemoryStorage>,
    i18n: I18n,
    dock_open: bool,
    dock_width: f32,
    window_width: f32,
    home_visible: bool,
    focus: ExplorerFocusTarget,
    inline_edit: Option<ExplorerInlineEdit>,
    trash_prompt: Option<ExplorerTrashPrompt>,
    problem: Option<String>,
    video: ExplorerVideoState,
    settings_dialog_open: bool,
    settings_project_tab: bool,
    revealed_paths: Vec<String>,
    clipboard_text: Option<String>,
    clipboard: Option<ExplorerClipboard>,
}

impl ExplorerPanelController {
    pub fn new(settings: Settings<MemoryStorage>, i18n: I18n) -> Self {
        let mut model = ExplorerModel::new();
        model.set_all_files(settings.boolean(ids::EXPLORER_ALL_FILES));
        model.set_group_by_name(settings.boolean(ids::EXPLORER_GROUP_BY_NAME));
        Self {
            model,
            workspace: Workspace::new(),
            tabs: BTreeMap::new(),
            settings,
            i18n,
            dock_open: false,
            dock_width: EXPLORER_DEFAULT_WIDTH_PX,
            window_width: 1200.0,
            home_visible: true,
            focus: ExplorerFocusTarget::Grid,
            inline_edit: None,
            trash_prompt: None,
            problem: None,
            video: ExplorerVideoState::default(),
            settings_dialog_open: false,
            settings_project_tab: false,
            revealed_paths: Vec::new(),
            clipboard_text: None,
            clipboard: None,
        }
    }

    pub fn set_trash_handler(&mut self, handler: TrashHandler) {
        self.model.set_trash_handler(handler);
    }

    pub fn model(&self) -> &ExplorerModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut ExplorerModel {
        &mut self.model
    }

    pub fn settings(&self) -> &Settings<MemoryStorage> {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings<MemoryStorage> {
        &mut self.settings
    }

    pub fn i18n(&self) -> &I18n {
        &self.i18n
    }

    pub fn set_language(&mut self, tag: &str) {
        self.i18n.set_language(tag);
    }

    pub fn dock_open(&self) -> bool {
        self.dock_open
    }

    pub fn dock_width(&self) -> f32 {
        self.dock_width
    }

    pub fn set_window_width(&mut self, width: f32) {
        self.window_width = width.max(EXPLORER_MIN_WIDTH_PX * 2.0);
    }

    pub fn explorer_bounds(&self) -> Option<(f32, f32)> {
        self.dock_open.then_some((0.0, self.dock_width))
    }

    pub fn grid_left(&self) -> f32 {
        if self.dock_open { self.dock_width } else { 0.0 }
    }

    pub fn home_visible(&self) -> bool {
        self.home_visible
    }

    pub fn home_left(&self) -> f32 {
        if self.dock_open { self.dock_width } else { 0.0 }
    }

    pub fn is_empty_state(&self) -> bool {
        self.dock_open && self.model.folder().as_os_str().is_empty()
    }

    pub fn focus(&self) -> ExplorerFocusTarget {
        self.focus
    }

    pub fn set_focus(&mut self, focus: ExplorerFocusTarget) {
        self.focus = focus;
    }

    pub fn inline_edit(&self) -> Option<&ExplorerInlineEdit> {
        self.inline_edit.as_ref()
    }

    /// What went wrong with the name being typed, or with the last action.
    pub fn problem(&self) -> Option<&str> {
        self.inline_edit
            .as_ref()
            .and_then(|edit| edit.problem.as_deref())
            .or(self.problem.as_deref())
    }

    pub fn trash_prompt(&self) -> Option<&ExplorerTrashPrompt> {
        self.trash_prompt.as_ref()
    }

    pub fn video(&self) -> &ExplorerVideoState {
        &self.video
    }

    pub fn settings_dialog_open(&self) -> bool {
        self.settings_dialog_open
    }

    pub fn settings_project_tab(&self) -> bool {
        self.settings_project_tab
    }

    pub fn close_settings_dialog(&mut self) {
        self.settings_dialog_open = false;
        self.settings_project_tab = false;
    }

    pub fn revealed_paths(&self) -> &[String] {
        &self.revealed_paths
    }

    pub fn clipboard_text(&self) -> Option<&str> {
        self.clipboard_text.as_deref()
    }

    pub fn clipboard(&self) -> Option<&ExplorerClipboard> {
        self.clipboard.as_ref()
    }

    /// Triggers `GLOBAL_SHOW_EXPLORER`, opening the Explorer dock on the left.
    pub fn show_explorer(&mut self) {
        self.dock_open = true;
    }

    pub fn close_dock(&mut self) {
        self.dock_open = false;
    }

    /// Opens `folder` as the active project, applying project excludes and opening the Explorer dock.
    pub fn open_project(&mut self, folder: &Path) -> bool {
        if !folder.is_dir() {
            return false;
        }
        let excludes = read_project_excludes(folder)
            .unwrap_or_else(|| self.settings.list(ids::EXPLORER_EXCLUDE));
        self.model.set_excludes(excludes);
        self.model
            .set_all_files(self.settings.boolean(ids::EXPLORER_ALL_FILES));
        self.model
            .set_group_by_name(self.settings.boolean(ids::EXPLORER_GROUP_BY_NAME));
        self.problem = None;
        self.model.set_folder(folder);
        self.dock_open = true;
        true
    }

    /// Closes the current project, clearing Explorer rows and closing the dock.
    pub fn close_project(&mut self) {
        self.inline_edit = None;
        self.trash_prompt = None;
        self.problem = None;
        self.clipboard = None;
        self.model.clear_folder();
        self.dock_open = false;
    }

    /// Refreshes loaded folders from disk so added or removed files are reflected.
    pub fn sync_with_disk(&mut self) {
        self.model.refresh();
    }

    /// Updates the explorer exclude patterns live from `explorer.exclude`.
    pub fn sync_excludes_from_settings(&mut self, excludes: Vec<String>) {
        self.model.set_excludes(excludes);
    }

    fn sync_new_format_from_settings(&mut self, new_format: i64) {
        let _ = self.settings.set(ids::DOCUMENTS_NEW_FORMAT, new_format);
    }

    fn sync_toggles_from_settings(&mut self, all_files: bool, group_by_name: bool) {
        let _ = self.settings.set(ids::EXPLORER_ALL_FILES, all_files);
        let _ = self
            .settings
            .set(ids::EXPLORER_GROUP_BY_NAME, group_by_name);
        self.model.set_all_files(all_files);
        self.model.set_group_by_name(group_by_name);
    }

    /// Returns visible row index matching a relative file or folder name.
    pub fn row_by_name(&self, name: &str) -> Option<usize> {
        self.model.rows().iter().position(|row| row.name == name)
    }

    pub fn row_at(&self, row: usize) -> Option<&ExplorerRow> {
        self.model.row_at(row)
    }

    /// Clicks a visible row, selecting it and focusing the explorer list.
    pub fn click_row(&mut self, row: usize) {
        if row < self.model.count() {
            self.model.set_current_row(Some(row));
            self.focus = ExplorerFocusTarget::ExplorerList;
        }
    }

    /// Creates a new untouched untitled tab in the workspace.
    pub fn add_untitled_page(&mut self) -> DocumentId {
        let title = self.i18n.get("documents-untitled").into_owned();
        let id = self.workspace.add(title.clone());
        let _ = self.workspace.set_editing_target(id);
        self.tabs.insert(
            id,
            ExplorerTabRecord {
                id,
                path: None,
                title,
                untouched_untitled: true,
            },
        );
        self.home_visible = false;
        id
    }

    pub fn target_untitled(&self) -> bool {
        self.workspace
            .editing_target()
            .and_then(|id| self.tabs.get(&id))
            .is_some_and(|tab| tab.untouched_untitled)
    }

    pub fn tab_titles(&self) -> Vec<String> {
        self.workspace
            .tabs_in(0)
            .into_iter()
            .filter_map(|id| self.tabs.get(&id).map(|t| t.title.clone()))
            .collect()
    }

    pub fn current_tab_title(&self) -> Option<&str> {
        self.workspace
            .editing_target()
            .and_then(|id| self.tabs.get(&id))
            .map(|t| t.title.as_str())
    }

    pub fn tab_of_file(&self, path: &Path) -> Option<DocumentId> {
        let wanted = clean_compare_path(path);
        self.workspace.tabs_in(0).into_iter().find(|id| {
            self.tabs
                .get(id)
                .and_then(|t| t.path.as_deref())
                .is_some_and(|p| clean_compare_path(p) == wanted)
        })
    }

    /// Opens `path` in a tab: activates existing tab, replaces an untouched untitled tab, or creates a new tab.
    pub fn open_in_tab(&mut self, path: &Path) -> ExplorerOpenOutcome {
        let clean = clean_compare_path(path);
        if let Some(existing) = self.tab_of_file(&clean) {
            let _ = self.workspace.set_editing_target(existing);
            self.home_visible = false;
            return ExplorerOpenOutcome::OpenedSubtitle(existing);
        }
        let title = clean
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(target_id) = self.workspace.editing_target()
            && self
                .tabs
                .get(&target_id)
                .is_some_and(|tab| tab.untouched_untitled)
        {
            if let Some(tab) = self.tabs.get_mut(&target_id) {
                tab.path = Some(clean);
                tab.title = title.clone();
                tab.untouched_untitled = false;
            }
            self.workspace.set_title(target_id, title);
            self.home_visible = false;
            return ExplorerOpenOutcome::OpenedSubtitle(target_id);
        }
        let id = self.workspace.add(title.clone());
        let _ = self.workspace.set_editing_target(id);
        self.tabs.insert(
            id,
            ExplorerTabRecord {
                id,
                path: Some(clean),
                title,
                untouched_untitled: false,
            },
        );
        self.home_visible = false;
        ExplorerOpenOutcome::OpenedSubtitle(id)
    }

    /// Replaces the current tab with `path` (or loads media onto the current tab for media files).
    pub fn open_in_this_tab(&mut self, path: &Path) -> ExplorerOpenOutcome {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let kind = classify(name);
        if opens_as_media(kind) {
            return self.open_media(path, kind);
        }
        let clean = clean_compare_path(path);
        let title = clean
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(target_id) = self.workspace.editing_target() {
            if let Some(tab) = self.tabs.get_mut(&target_id) {
                tab.path = Some(clean);
                tab.title = title.clone();
                tab.untouched_untitled = false;
            }
            self.workspace.set_title(target_id, title);
            self.home_visible = false;
            ExplorerOpenOutcome::OpenedSubtitle(target_id)
        } else {
            self.open_in_tab(&clean)
        }
    }

    fn open_media(&mut self, path: &Path, kind: FileKind) -> ExplorerOpenOutcome {
        let clean = clean_compare_path(path);
        match kind {
            FileKind::Video => {
                self.video.has_video = true;
                self.video.video_path = Some(clean.clone());
                self.video.frame = 0;
                ExplorerOpenOutcome::OpenedVideo(clean)
            }
            FileKind::Keyframes => {
                let text = read_bounded_string(&clean, MAX_EXPLORER_TEXT_BYTES).unwrap_or_default();
                let frames = parse_keyframes_v1(&text);
                self.video.keyframes = frames.clone();
                ExplorerOpenOutcome::LoadedKeyframes(frames)
            }
            FileKind::Audio => {
                self.video.audio_ready = true;
                self.video.audio_path = Some(clean.clone());
                ExplorerOpenOutcome::OpenedAudio(clean)
            }
            _ => ExplorerOpenOutcome::OpenedOther(clean),
        }
    }

    /// Double-clicks or activates `row`.
    pub fn activate_row(&mut self, row: usize) -> ExplorerOpenOutcome {
        let Some(entry) = self.model.row_at(row).cloned() else {
            return ExplorerOpenOutcome::None;
        };
        self.model.set_current_row(Some(row));
        match entry.kind {
            ExplorerRowKind::ProjectSettings => {
                self.settings_dialog_open = true;
                self.settings_project_tab = true;
                ExplorerOpenOutcome::OpenedProjectSettings
            }
            ExplorerRowKind::Folder => {
                self.model.toggle(row);
                ExplorerOpenOutcome::ToggledFolder
            }
            ExplorerRowKind::Subtitles => self.open_in_tab(&entry.path),
            ExplorerRowKind::Video => self.open_media(&entry.path, FileKind::Video),
            ExplorerRowKind::Audio => self.open_media(&entry.path, FileKind::Audio),
            ExplorerRowKind::Keyframes => self.open_media(&entry.path, FileKind::Keyframes),
            ExplorerRowKind::Timecodes => self.open_media(&entry.path, FileKind::Timecodes),
            ExplorerRowKind::Fonts | ExplorerRowKind::Chapters | ExplorerRowKind::Other => {
                ExplorerOpenOutcome::OpenedOther(entry.path)
            }
        }
    }

    /// Returns the row context menu items for `row` in exact display order.
    pub fn row_menu_for(&self, row: usize) -> Vec<ExplorerMenuItem> {
        let Some(entry) = self.model.row_at(row) else {
            return Vec::new();
        };
        if entry.kind == ExplorerRowKind::ProjectSettings {
            return vec![
                ExplorerMenuItem::action(
                    "explorerMenuOpen",
                    self.i18n.get("explorer-open").into_owned(),
                    true,
                ),
                ExplorerMenuItem::separator(),
                ExplorerMenuItem::action(
                    "explorerMenuCopyPath",
                    self.i18n.get("explorer-copy-path").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuCopyRelativePath",
                    self.i18n.get("explorer-copy-relative-path").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuShowInFolder",
                    self.i18n.get("explorer-show-in-folder").into_owned(),
                    true,
                ),
            ];
        }
        let has_clipboard = self.clipboard.is_some();
        if entry.kind == ExplorerRowKind::Folder {
            return vec![
                ExplorerMenuItem::action(
                    "explorerMenuNewFile",
                    self.i18n.get("explorer-new-file-menu").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuNewFolder",
                    self.i18n.get("explorer-new-folder-menu").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuNewSubtitleFile",
                    self.i18n
                        .get("explorer-new-subtitle-file-here")
                        .into_owned(),
                    true,
                ),
                ExplorerMenuItem::separator(),
                ExplorerMenuItem::action(
                    "explorerMenuCut",
                    self.i18n.get("explorer-cut").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuCopy",
                    self.i18n.get("explorer-copy").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuPaste",
                    self.i18n.get("explorer-paste").into_owned(),
                    has_clipboard,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuDuplicate",
                    self.i18n.get("explorer-duplicate").into_owned(),
                    true,
                ),
                ExplorerMenuItem::separator(),
                ExplorerMenuItem::action(
                    "explorerMenuRename",
                    self.i18n.get("explorer-rename").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuTrash",
                    self.i18n
                        .get("explorer-move-to-the-trash-fc3ba86b")
                        .into_owned(),
                    true,
                ),
                ExplorerMenuItem::separator(),
                ExplorerMenuItem::action(
                    "explorerMenuCopyPath",
                    self.i18n.get("explorer-copy-path").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuCopyRelativePath",
                    self.i18n.get("explorer-copy-relative-path").into_owned(),
                    true,
                ),
                ExplorerMenuItem::action(
                    "explorerMenuShowInFolder",
                    self.i18n.get("explorer-show-in-folder").into_owned(),
                    true,
                ),
            ];
        }
        let subtitles = entry.kind == ExplorerRowKind::Subtitles;
        let media = matches!(
            entry.kind,
            ExplorerRowKind::Video
                | ExplorerRowKind::Audio
                | ExplorerRowKind::Keyframes
                | ExplorerRowKind::Timecodes
        );
        let text_media = matches!(
            entry.kind,
            ExplorerRowKind::Keyframes | ExplorerRowKind::Timecodes
        );
        let mut items = Vec::with_capacity(18);
        if subtitles {
            items.push(ExplorerMenuItem::action(
                "explorerMenuOpenNewTab",
                self.i18n.get("explorer-open-in-a-new-tab").into_owned(),
                true,
            ));
            items.push(ExplorerMenuItem::action(
                "explorerMenuOpenHere",
                self.i18n.get("explorer-open-in-this-tab").into_owned(),
                true,
            ));
            items.push(ExplorerMenuItem::action(
                "explorerMenuOpenAsText",
                self.i18n.get("explorer-open-as-text").into_owned(),
                true,
            ));
        } else if media {
            items.push(ExplorerMenuItem::action(
                "explorerMenuOpenHere",
                self.i18n.get("explorer-open-in-this-tab").into_owned(),
                true,
            ));
            if text_media {
                items.push(ExplorerMenuItem::action(
                    "explorerMenuOpenAsText",
                    self.i18n.get("explorer-open-as-text").into_owned(),
                    true,
                ));
            }
        } else if entry.kind != ExplorerRowKind::Fonts && !is_known_binary_file(&entry.path) {
            items.push(ExplorerMenuItem::action(
                "explorerMenuOpenAsText",
                self.i18n.get("explorer-open-as-text").into_owned(),
                true,
            ));
        } else {
            items.push(ExplorerMenuItem::action(
                "explorerMenuOpen",
                self.i18n.get("explorer-open").into_owned(),
                true,
            ));
        }
        items.extend([
            ExplorerMenuItem::action(
                "explorerMenuNewFile",
                self.i18n.get("explorer-new-file-menu").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuNewFolder",
                self.i18n.get("explorer-new-folder-menu").into_owned(),
                true,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuCut",
                self.i18n.get("explorer-cut").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuCopy",
                self.i18n.get("explorer-copy").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuPaste",
                self.i18n.get("explorer-paste").into_owned(),
                has_clipboard,
            ),
            ExplorerMenuItem::action(
                "explorerMenuDuplicate",
                self.i18n.get("explorer-duplicate").into_owned(),
                true,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuRename",
                self.i18n.get("explorer-rename").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuTrash",
                self.i18n
                    .get("explorer-move-to-the-trash-fc3ba86b")
                    .into_owned(),
                true,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuCopyPath",
                self.i18n.get("explorer-copy-path").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuCopyRelativePath",
                self.i18n.get("explorer-copy-relative-path").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuShowInFolder",
                self.i18n.get("explorer-show-in-folder").into_owned(),
                true,
            ),
        ]);
        items
    }

    /// Returns the context menu items for empty space / project root in the Explorer panel.
    pub fn root_menu(&self) -> Vec<ExplorerMenuItem> {
        if self.model.folder().as_os_str().is_empty() {
            return Vec::new();
        }
        vec![
            ExplorerMenuItem::action(
                "explorerMenuNewFile",
                self.i18n.get("explorer-new-file-menu").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuNewFolder",
                self.i18n.get("explorer-new-folder-menu").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuNewSubtitleFile",
                self.i18n
                    .get("explorer-new-subtitle-file-here")
                    .into_owned(),
                true,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuPaste",
                self.i18n.get("explorer-paste").into_owned(),
                self.clipboard.is_some(),
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuRefresh",
                self.i18n.get("explorer-refresh").into_owned(),
                true,
            ),
            ExplorerMenuItem::action(
                "explorerMenuCollapseAll",
                self.i18n.get("explorer-collapse-all").into_owned(),
                true,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuShowInFolder",
                self.i18n.get("explorer-show-in-folder").into_owned(),
                true,
            ),
        ]
    }

    /// Returns the Explorer panel options menu items in exact display order.
    pub fn panel_options_menu(&self) -> Vec<ExplorerMenuItem> {
        let has_project = !self.model.folder().as_os_str().is_empty();
        vec![
            ExplorerMenuItem::action(
                "panelOptions_explorerNewFile",
                self.i18n.get("explorer-new-file").into_owned(),
                has_project,
            ),
            ExplorerMenuItem::action(
                "panelOptions_explorerNewFolder",
                self.i18n.get("explorer-new-folder").into_owned(),
                has_project,
            ),
            ExplorerMenuItem::action(
                "panelOptions_explorerNewSubtitleFile",
                self.i18n.get("explorer-new-subtitle-file").into_owned(),
                has_project,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "panelOptions_explorerRefresh",
                self.i18n.get("explorer-refresh").into_owned(),
                has_project,
            ),
            ExplorerMenuItem::action(
                "panelOptions_explorerCollapseAll",
                self.i18n.get("explorer-collapse-all").into_owned(),
                has_project,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::toggle(
                "panelOptions_explorerGroupByName",
                self.i18n.get("explorer-group-by-name").into_owned(),
                self.model.group_by_name(),
            ),
            ExplorerMenuItem::toggle(
                "panelOptions_explorerAllFiles",
                self.i18n.get("explorer-show-all-files").into_owned(),
                self.model.all_files(),
            ),
        ]
    }

    /// Executes a row context-menu action on `row`.
    pub fn trigger_row_menu_action(&mut self, row: usize, action_id: &str) -> ExplorerOpenOutcome {
        let Some(entry) = self.model.row_at(row).cloned() else {
            return ExplorerOpenOutcome::None;
        };
        match action_id {
            "explorerMenuOpen" => self.activate_row(row),
            "explorerMenuOpenNewTab" => self.open_in_tab(&entry.path),
            "explorerMenuOpenHere" => self.open_in_this_tab(&entry.path),
            "explorerMenuOpenAsText" => {
                ExplorerOpenOutcome::OpenedText(clean_compare_path(&entry.path))
            }
            "explorerMenuShowInFolder" => {
                self.revealed_paths.push(to_native_path(&entry.path));
                ExplorerOpenOutcome::None
            }
            "explorerMenuCopyPath" => {
                self.clipboard_text = Some(to_native_path(&entry.path));
                ExplorerOpenOutcome::None
            }
            "explorerMenuCopyRelativePath" => {
                let _ = self.copy_relative_path(row);
                ExplorerOpenOutcome::None
            }
            "explorerMenuNewFile" => {
                self.begin_new_file(Some(row));
                ExplorerOpenOutcome::None
            }
            "explorerMenuNewFolder" => {
                self.begin_new_folder(Some(row));
                ExplorerOpenOutcome::None
            }
            "explorerMenuNewSubtitleFile" => {
                self.begin_new_subtitle_file(Some(row));
                ExplorerOpenOutcome::None
            }
            "explorerMenuCut" => {
                self.cut_row(row);
                ExplorerOpenOutcome::None
            }
            "explorerMenuCopy" => {
                self.copy_row(row);
                ExplorerOpenOutcome::None
            }
            "explorerMenuPaste" => {
                let _ = self.paste_into(Some(row));
                ExplorerOpenOutcome::None
            }
            "explorerMenuDuplicate" => {
                let _ = self.duplicate_row(row);
                ExplorerOpenOutcome::None
            }
            "explorerMenuRename" => {
                self.begin_rename(row);
                ExplorerOpenOutcome::None
            }
            "explorerMenuTrash" => {
                self.request_trash(row);
                ExplorerOpenOutcome::None
            }
            _ => ExplorerOpenOutcome::None,
        }
    }

    /// Executes a root / empty-space context-menu action.
    pub fn trigger_root_menu_action(&mut self, action_id: &str) {
        if self.model.folder().as_os_str().is_empty() {
            return;
        }
        match action_id {
            "explorerMenuNewFile" => {
                self.begin_new_file(None);
            }
            "explorerMenuNewFolder" => {
                self.begin_new_folder(None);
            }
            "explorerMenuNewSubtitleFile" => {
                self.begin_new_subtitle_file(None);
            }
            "explorerMenuPaste" => {
                let _ = self.paste_into(None);
            }
            "explorerMenuRefresh" => self.model.refresh(),
            "explorerMenuCollapseAll" => self.collapse_all(),
            "explorerMenuShowInFolder" => {
                self.revealed_paths
                    .push(to_native_path(self.model.folder()));
            }
            _ => {}
        }
    }

    /// Executes a panel options menu action or header toggle.
    pub fn trigger_panel_menu_action(&mut self, action_id: &str) {
        match action_id {
            "panelOptions_explorerNewFile" => {
                self.begin_new_file(self.model.current_row());
            }
            "panelOptions_explorerNewFolder" => {
                self.begin_new_folder(self.model.current_row());
            }
            "panelOptions_explorerNewSubtitleFile" => {
                self.begin_new_subtitle_file(self.model.current_row());
            }
            "panelOptions_explorerRefresh" => self.model.refresh(),
            "panelOptions_explorerCollapseAll" => self.collapse_all(),
            "panelOptions_explorerAllFiles" => self.toggle_all_files(),
            "panelOptions_explorerGroupByName" => self.toggle_group_by_name(),
            _ => {}
        }
    }

    pub fn collapse_all(&mut self) {
        self.model.collapse_all();
    }

    pub fn cut_row(&mut self, row: usize) -> bool {
        let Some(entry) = self.model.row_at(row) else {
            return false;
        };
        if entry.kind == ExplorerRowKind::ProjectSettings {
            return false;
        }
        self.clipboard = Some(ExplorerClipboard::Cut(entry.path.clone()));
        self.problem = None;
        true
    }

    pub fn copy_row(&mut self, row: usize) -> bool {
        let Some(entry) = self.model.row_at(row) else {
            return false;
        };
        if entry.kind == ExplorerRowKind::ProjectSettings {
            return false;
        }
        self.clipboard = Some(ExplorerClipboard::Copy(entry.path.clone()));
        self.problem = None;
        true
    }

    pub fn paste_into(&mut self, row: Option<usize>) -> Result<Option<PathBuf>, ExplorerOpError> {
        match self.request_paste(row) {
            Some(request) => self.transfer_now(request).map(Some),
            None => Ok(None),
        }
    }

    pub fn duplicate_row(&mut self, row: usize) -> Result<Option<PathBuf>, ExplorerOpError> {
        match self.request_duplicate(row) {
            Some(request) => self.transfer_now(request).map(Some),
            None => Ok(None),
        }
    }

    fn request_paste(&mut self, row: Option<usize>) -> Option<TransferRequest> {
        let folder = self.model.folder_at(row);
        if folder.as_os_str().is_empty() {
            return None;
        }
        let (source, kind) = match self.clipboard.clone()? {
            ExplorerClipboard::Cut(source) => {
                self.clipboard = None;
                (source, TransferKind::PasteCut)
            }
            ExplorerClipboard::Copy(source) => (source, TransferKind::PasteCopy),
        };
        Some(TransferRequest {
            source,
            folder,
            kind,
        })
    }

    fn request_duplicate(&self, row: usize) -> Option<TransferRequest> {
        let entry = self.model.row_at(row)?;
        if entry.kind == ExplorerRowKind::ProjectSettings {
            return None;
        }
        let folder = entry.path.parent().unwrap_or(self.model.folder());
        Some(TransferRequest {
            source: entry.path.clone(),
            folder: folder.to_path_buf(),
            kind: TransferKind::Duplicate,
        })
    }

    fn plan_transfer(&self, request: &TransferRequest) -> Result<EntryTransfer, ExplorerOpError> {
        match request.kind {
            TransferKind::PasteCut => self.model.plan_move(&request.source, &request.folder),
            TransferKind::PasteCopy | TransferKind::Duplicate => {
                self.model.plan_copy(&request.source, &request.folder)
            }
        }
    }

    fn finish_transfer(
        &mut self,
        request: TransferRequest,
        done: Result<EntryTransfer, ExplorerOpError>,
    ) -> Result<PathBuf, ExplorerOpError> {
        let err = match done {
            Ok(transfer) => {
                self.problem = None;
                return Ok(self.model.finish_transfer(&transfer));
            }
            Err(err) => err,
        };
        let name = request.source.file_name().unwrap_or_default();
        let mut args = FluentArgs::new();
        args.set("arg1", name.to_string_lossy().into_owned());
        let key = match (request.kind, &err) {
            (TransferKind::Duplicate, _) => "explorer-couldn-t-duplicate",
            (_, ExplorerOpError::IntoSelfOrDescendant) => "explorer-into-itself",
            (_, ExplorerOpError::AlreadyExists) => "explorer-is-already-in-this-folder",
            _ => "explorer-couldn-t-paste",
        };
        self.problem = Some(self.i18n.format(key, &args));
        if request.kind == TransferKind::PasteCut
            && self.clipboard.is_none()
            && request.folder.starts_with(self.model.folder())
        {
            self.clipboard = Some(ExplorerClipboard::Cut(request.source));
        }
        Err(err)
    }

    fn transfer_now(&mut self, request: TransferRequest) -> Result<PathBuf, ExplorerOpError> {
        let done = self
            .plan_transfer(&request)
            .and_then(|transfer| transfer.run().map(|()| transfer));
        self.finish_transfer(request, done)
    }

    pub fn copy_relative_path(&mut self, row: usize) -> Option<String> {
        let entry = self.model.row_at(row)?;
        let root = self.model.folder();
        let rel = entry.path.strip_prefix(root).unwrap_or(&entry.path);
        let text = to_native_path(rel);
        self.clipboard_text = Some(text.clone());
        Some(text)
    }

    /// Toggles the user's `explorer.allFiles` setting and updates the model.
    pub fn toggle_all_files(&mut self) {
        let next = !self.model.all_files();
        self.model.set_all_files(next);
        let _ = self.settings.set(ids::EXPLORER_ALL_FILES, next);
    }

    /// Toggles the user's `explorer.groupByName` setting and updates the model.
    pub fn toggle_group_by_name(&mut self) {
        let next = !self.model.group_by_name();
        self.model.set_group_by_name(next);
        let _ = self.settings.set(ids::EXPLORER_GROUP_BY_NAME, next);
    }

    /// Starts inline rename for `row`, selecting the filename stem before the extension.
    pub fn begin_rename(&mut self, row: usize) -> bool {
        let Some(entry) = self.model.row_at(row).cloned() else {
            return false;
        };
        if entry.kind == ExplorerRowKind::ProjectSettings {
            return false;
        }
        let stem = if entry.kind == ExplorerRowKind::Folder {
            entry.name.len()
        } else {
            stem_len(&entry.name)
        };
        self.problem = None;
        self.inline_edit = Some(ExplorerInlineEdit {
            kind: ExplorerInlineEditKind::Rename { target: entry.path },
            text: entry.name,
            stem,
            problem: None,
        });
        self.focus = ExplorerFocusTarget::ExplorerInlineField;
        true
    }

    /// Starts inline new-file creation inside the folder associated with `row`.
    pub fn begin_new_file(&mut self, row: Option<usize>) -> bool {
        if self.model.folder().as_os_str().is_empty() {
            return false;
        }
        let folder = self.model.folder_at(row);
        self.problem = None;
        self.inline_edit = Some(ExplorerInlineEdit {
            kind: ExplorerInlineEditKind::NewFile {
                folder,
                subtitle_only: false,
            },
            stem: 0,
            text: String::new(),
            problem: None,
        });
        self.focus = ExplorerFocusTarget::ExplorerInlineField;
        true
    }

    /// Starts inline new-folder creation inside the folder associated with `row`.
    pub fn begin_new_folder(&mut self, row: Option<usize>) -> bool {
        if self.model.folder().as_os_str().is_empty() {
            return false;
        }
        let folder = self.model.folder_at(row);
        self.problem = None;
        self.inline_edit = Some(ExplorerInlineEdit {
            kind: ExplorerInlineEditKind::NewFolder { folder },
            stem: 0,
            text: String::new(),
            problem: None,
        });
        self.focus = ExplorerFocusTarget::ExplorerInlineField;
        true
    }

    /// Starts inline new-subtitle-file creation inside the folder associated with `row`.
    pub fn begin_new_subtitle_file(&mut self, row: Option<usize>) -> bool {
        if self.model.folder().as_os_str().is_empty() {
            return false;
        }
        let folder = self.model.folder_at(row);
        let is_hss = self.settings.integer(ids::DOCUMENTS_NEW_FORMAT) == NEW_FORMAT_HSS;
        let extension = if is_hss { "hss" } else { "ass" };
        let text = format!("{}.{extension}", self.i18n.get("explorer-untitled"));
        self.problem = None;
        self.inline_edit = Some(ExplorerInlineEdit {
            kind: ExplorerInlineEditKind::NewFile {
                folder,
                subtitle_only: true,
            },
            stem: stem_len(&text),
            text,
            problem: None,
        });
        self.focus = ExplorerFocusTarget::ExplorerInlineField;
        true
    }

    /// Opens the trash confirmation prompt for `row`.
    pub fn request_trash(&mut self, row: usize) -> bool {
        let Some(entry) = self.model.row_at(row).cloned() else {
            return false;
        };
        if entry.kind == ExplorerRowKind::ProjectSettings {
            return false;
        }
        let is_folder = entry.kind == ExplorerRowKind::Folder;
        let mut args = FluentArgs::new();
        args.set("arg1", entry.name.as_str());
        let message = if is_folder {
            self.i18n
                .format("explorer-move-the-folder-and-everything", &args)
        } else {
            self.i18n
                .format("explorer-move-to-the-trash-8a417c12", &args)
        };
        self.trash_prompt = Some(ExplorerTrashPrompt {
            path: entry.path,
            is_folder,
            message,
        });
        true
    }

    /// Answers the pending trash confirmation prompt (`confirm = true` trashes, `false` cancels).
    pub fn answer_trash_prompt(&mut self, confirm: bool) -> Result<bool, ExplorerOpError> {
        let Some(prompt) = self.trash_prompt.take() else {
            return Ok(false);
        };
        if !confirm {
            return Ok(false);
        }
        let moved = self.model.move_to_trash(&prompt.path);
        self.problem = moved.is_err().then(|| {
            let name = prompt.path.file_name().unwrap_or_default();
            let mut args = FluentArgs::new();
            args.set("arg1", name.to_string_lossy());
            self.i18n.format("explorer-couldn-t-move-to-the", &args)
        });
        moved.map(|()| true)
    }

    /// The name in the inline field changed to `text`.
    pub fn set_inline_text(&mut self, text: String) {
        if let Some(edit) = &mut self.inline_edit {
            edit.text = text;
            self.revalidate_inline_edit();
        }
    }

    pub fn cancel_inline_edit(&mut self) {
        self.inline_edit = None;
        self.focus = ExplorerFocusTarget::ExplorerList;
    }

    /// Dispatches a keyboard event according to the active focus target.
    pub fn handle_key(&mut self, key: ExplorerKey) -> ExplorerOpenOutcome {
        match self.focus {
            ExplorerFocusTarget::Video => {
                if self.video.has_video {
                    match key {
                        ExplorerKey::Right => self.video.frame += 1,
                        ExplorerKey::Left => self.video.frame = (self.video.frame - 1).max(0),
                        _ => {}
                    }
                }
                ExplorerOpenOutcome::None
            }
            ExplorerFocusTarget::ExplorerList => self.handle_list_key(key),
            ExplorerFocusTarget::Grid | ExplorerFocusTarget::ExplorerInlineField => {
                ExplorerOpenOutcome::None
            }
        }
    }

    fn handle_list_key(&mut self, key: ExplorerKey) -> ExplorerOpenOutcome {
        let count = self.model.count();
        if count == 0 {
            if key == ExplorerKey::Paste {
                let _ = self.paste_into(None);
            }
            return ExplorerOpenOutcome::None;
        }
        let current = self.model.current_row().unwrap_or(0);
        match key {
            ExplorerKey::Down => {
                let next = (current + 1).min(count - 1);
                self.model.set_current_row(Some(next));
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Up => {
                let prev = current.saturating_sub(1);
                self.model.set_current_row(Some(prev));
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Right => {
                if let Some(entry) = self.model.row_at(current).cloned()
                    && entry.expandable
                {
                    if !entry.expanded {
                        self.model.set_expanded(current, true);
                    } else if let Some(next_row) = self.model.row_at(current + 1)
                        && next_row.depth > entry.depth
                    {
                        self.model.set_current_row(Some(current + 1));
                    }
                }
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Left => {
                if let Some(entry) = self.model.row_at(current).cloned() {
                    if entry.expandable && entry.expanded {
                        self.model.set_expanded(current, false);
                    } else if entry.depth > 0 {
                        for idx in (0..current).rev() {
                            if let Some(candidate) = self.model.row_at(idx)
                                && candidate.depth < entry.depth
                            {
                                self.model.set_current_row(Some(idx));
                                break;
                            }
                        }
                    }
                }
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Enter => self.activate_row(current),
            ExplorerKey::F2 => {
                self.begin_rename(current);
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Delete => {
                self.request_trash(current);
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Cut => {
                self.cut_row(current);
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Copy => {
                self.copy_row(current);
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Paste => {
                let _ = self.paste_into(Some(current));
                ExplorerOpenOutcome::None
            }
        }
    }

    fn revalidate_inline_edit(&mut self) {
        let Some(edit) = self.inline_edit.as_ref() else {
            return;
        };
        let (folder, renaming) = match &edit.kind {
            ExplorerInlineEditKind::Rename { target } => {
                let folder = target
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.model.folder().to_path_buf());
                (folder, Some(target.as_path()))
            }
            ExplorerInlineEditKind::NewFile { folder, .. }
            | ExplorerInlineEditKind::NewFolder { folder } => (folder.clone(), None),
        };
        let candidate = edit.text.trim().to_owned();
        let problem = self
            .model
            .name_problem(&folder, &candidate, renaming)
            .map(|p| format_name_problem(&self.i18n, &candidate, &p));
        if let Some(edit_mut) = self.inline_edit.as_mut() {
            edit_mut.problem = problem;
        }
    }

    /// Renames or creates the file/folder, or keeps the field open with the problem.
    pub fn commit_inline_edit(&mut self) -> ExplorerOpenOutcome {
        self.revalidate_inline_edit();
        let Some(edit) = self.inline_edit.as_ref() else {
            return ExplorerOpenOutcome::None;
        };
        if edit.problem.is_some() {
            return ExplorerOpenOutcome::None;
        }
        let kind = edit.kind.clone();
        let name = edit.text.trim().to_owned();
        match kind {
            ExplorerInlineEditKind::Rename { target } => {
                if self.model.rename(&target, &name).is_ok() {
                    self.inline_edit = None;
                    self.focus = ExplorerFocusTarget::ExplorerList;
                } else {
                    let mut args = FluentArgs::new();
                    args.set("arg1", name.as_str());
                    if let Some(edit_mut) = self.inline_edit.as_mut() {
                        edit_mut.problem =
                            Some(self.i18n.format("explorer-couldn-t-rename", &args));
                    }
                }
                ExplorerOpenOutcome::None
            }
            ExplorerInlineEditKind::NewFile {
                folder,
                subtitle_only,
            } => {
                let created = if subtitle_only {
                    self.model.new_subtitle_file(&folder, &name)
                } else {
                    self.model.create_file(&folder, &name)
                };
                match created {
                    Ok(created) => {
                        self.inline_edit = None;
                        self.focus = ExplorerFocusTarget::ExplorerList;
                        if subtitle_only || classify(&name) == FileKind::Subtitles {
                            self.open_in_tab(&created)
                        } else {
                            ExplorerOpenOutcome::OpenedOther(created)
                        }
                    }
                    Err(_) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", name.as_str());
                        if let Some(edit_mut) = self.inline_edit.as_mut() {
                            edit_mut.problem =
                                Some(self.i18n.format("explorer-couldn-t-create", &args));
                        }
                        ExplorerOpenOutcome::None
                    }
                }
            }
            ExplorerInlineEditKind::NewFolder { folder } => {
                match self.model.create_folder(&folder, &name) {
                    Ok(_) => {
                        self.inline_edit = None;
                        self.focus = ExplorerFocusTarget::ExplorerList;
                        ExplorerOpenOutcome::None
                    }
                    Err(_) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", name.as_str());
                        if let Some(edit_mut) = self.inline_edit.as_mut() {
                            edit_mut.problem =
                                Some(self.i18n.format("explorer-couldn-t-create", &args));
                        }
                        ExplorerOpenOutcome::None
                    }
                }
            }
        }
    }
}

const ROW_MIN_HEIGHT: f32 = 22.0;
const ROW_INDENT: f32 = 14.0;

fn kind_icon(kind: ExplorerRowKind) -> &'static str {
    match kind {
        ExplorerRowKind::Folder => "file-folder",
        ExplorerRowKind::ProjectSettings => "settings",
        ExplorerRowKind::Subtitles => "file-subtitles",
        ExplorerRowKind::Video => "file-video",
        ExplorerRowKind::Audio => "file-audio",
        ExplorerRowKind::Keyframes => "file-keyframes",
        ExplorerRowKind::Timecodes => "file-timecodes",
        ExplorerRowKind::Fonts => "tag-font",
        ExplorerRowKind::Chapters => "chapters",
        ExplorerRowKind::Other => "file-other",
    }
}

/// Returns the bundled icon name for a visible Explorer row (open/closed folders, Git dotfiles, `.hss`, code/config/text, media).
pub fn row_icon(row: &ExplorerRow) -> &'static str {
    match row.kind {
        ExplorerRowKind::ProjectSettings => "settings",
        ExplorerRowKind::Folder => {
            if row.expanded {
                "folder-open"
            } else {
                "file-folder"
            }
        }
        ExplorerRowKind::Video => "file-video",
        ExplorerRowKind::Audio => "file-audio",
        ExplorerRowKind::Keyframes => "file-keyframes",
        ExplorerRowKind::Timecodes => "file-timecodes",
        ExplorerRowKind::Fonts => "tag-font",
        ExplorerRowKind::Chapters => "chapters",
        ExplorerRowKind::Subtitles | ExplorerRowKind::Other => {
            let lower = row.name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" | ".git"
            ) {
                return "source-control";
            }
            if matches!(
                lower.as_str(),
                ".editorconfig" | ".aiexclude" | ".env" | ".hikariignore"
            ) || lower.starts_with(".env.")
            {
                return "script-properties";
            }
            if matches!(lower.as_str(), "readme" | "license" | "changelog") {
                return "review-file";
            }
            let ext = lower
                .rfind('.')
                .filter(|&dot| dot > 0)
                .map(|dot| &lower[dot + 1..])
                .unwrap_or("");
            match ext {
                "hss" => "convert-to-hss",
                "ass" | "ssa" | "srt" | "sub" | "mpl" => "file-subtitles",
                "lua" | "moon" | "py" | "rs" | "js" | "jsx" | "ts" | "tsx" | "sh" | "bash"
                | "zsh" | "ps1" | "bat" | "css" | "html" | "c" | "h" | "cpp" => "builtin-script",
                "json" | "toml" | "yml" | "yaml" | "xml" | "ini" | "cfg" | "conf" | "lock" => {
                    "script-properties"
                }
                "md" | "markdown" | "txt" | "rst" | "log" => "review-file",
                _ => kind_icon(row.kind),
            }
        }
    }
}

fn row_menu_icon(id: &str) -> Option<&'static str> {
    Some(match id {
        "explorerMenuOpen" => "open-subtitles",
        "explorerMenuOpenNewTab" => "tab-new",
        "explorerMenuOpenHere" => "open-subtitles",
        "explorerMenuOpenAsText" => "review-file",
        "explorerMenuNewFile" => "new-subtitle-file",
        "explorerMenuNewFolder" => "open-project",
        "explorerMenuNewSubtitleFile" => "file-subtitles",
        "explorerMenuCut" => "edit-cut",
        "explorerMenuCopy" => "edit-copy",
        "explorerMenuPaste" => "edit-paste",
        "explorerMenuDuplicate" => "duplicate",
        "explorerMenuRename" => "edit",
        "explorerMenuTrash" => "delete",
        "explorerMenuCopyPath" => "copy-path",
        "explorerMenuCopyRelativePath" => "copy-path",
        "explorerMenuShowInFolder" => "show-in-folder",
        "explorerMenuRefresh" => "refresh",
        "explorerMenuCollapseAll" => "compact",
        _ => return None,
    })
}

fn row_menu_shortcut(id: &str) -> Option<&'static str> {
    match id {
        "explorerMenuCut" => Some("Ctrl+X"),
        "explorerMenuCopy" => Some("Ctrl+C"),
        "explorerMenuPaste" => Some("Ctrl+V"),
        "explorerMenuRename" => Some("F2"),
        "explorerMenuTrash" => Some("Del"),
        _ => None,
    }
}

struct NameField {
    input: Entity<InputState>,
    _sub: Subscription,
}

pub struct ExplorerPanelView {
    controller: ExplorerPanelController,
    window: SettingsWindowId,
    focus_handle: FocusHandle,
    name_field: Option<NameField>,
    rows: ListState,
    drawn_rows: Vec<ExplorerRow>,
    shown_row: Option<usize>,
    git_status: ExplorerGitMap,
    git_status_gen: u64,
    _git_status_task: Option<Task<()>>,
    last_transfer: Option<Task<()>>,
    // Drop `_rescan` before `watch`: `notify` drops `tx` on its own thread and wakes a live task.
    _rescan: Option<Task<()>>,
    watch: Option<FolderWatch>,
    _self_sub: Subscription,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
    _project_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for ExplorerPanelView {}

impl ExplorerPanelView {
    pub fn new(
        mut controller: ExplorerPanelController,
        window: SettingsWindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| {
                cx.subscribe(&i18n, |this, _, event: &LocaleChanged, cx| {
                    this.controller.set_language(&event.language);
                    cx.notify();
                })
            });
        let _settings_sub =
            cx.try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|settings| {
                    cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                        let followed = [
                            ids::EXPLORER_EXCLUDE,
                            ids::EXPLORER_ALL_FILES,
                            ids::EXPLORER_GROUP_BY_NAME,
                            ids::DOCUMENTS_NEW_FORMAT,
                        ];
                        if event.full_reload
                            || followed.iter().any(|id| event.changed_ids.contains(id))
                        {
                            this.follow_settings(cx);
                            cx.notify();
                        }
                    })
                });
        let _project_sub = cx
            .try_global::<ProjectsHandle>()
            .map(|h| h.0.clone())
            .map(|projects| {
                cx.subscribe(&projects, move |this, _, event: &ProjectChanged, cx| {
                    if event.window == window {
                        this.follow_project(cx);
                    }
                })
            });
        if let Some(project) = window_project(window, cx) {
            controller.open_project(&project.root);
        }
        let mut view = Self {
            controller,
            window,
            focus_handle: cx.focus_handle(),
            name_field: None,
            rows: ListState::new(0, ListAlignment::Top, px(200.0)),
            drawn_rows: Vec::new(),
            shown_row: None,
            git_status: ExplorerGitMap::default(),
            git_status_gen: 0,
            _git_status_task: None,
            last_transfer: None,
            _rescan: None,
            watch: None,
            _self_sub: cx.observe_self(|this, _| {
                this.show_current_row();
                this.follow_folders();
            }),
            _i18n_sub,
            _settings_sub,
            _project_sub,
        };
        view.follow_settings(cx);
        if view.has_project() {
            view.schedule_git_status_refresh(true, cx);
        }
        view
    }

    pub fn git_status(&self) -> &ExplorerGitMap {
        &self.git_status
    }

    fn schedule_git_status_refresh(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let root = self.controller.model().folder().to_path_buf();
        self.git_status_gen = self.git_status_gen.wrapping_add(1);
        let generation = self.git_status_gen;
        if root.as_os_str().is_empty() {
            self._git_status_task = None;
            if !self.git_status.is_empty() {
                self.git_status = ExplorerGitMap::default();
            }
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            if !immediate {
                cx.background_executor().timer(GIT_STATUS_DEBOUNCE).await;
            }
            let bg_root = root.clone();
            let queried = cx
                .background_executor()
                .spawn(async move { ExplorerGitMap::query_folder(&bg_root) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.git_status_gen != generation || this.controller.model().folder() != root {
                    return;
                }
                let next = queried.unwrap_or_default();
                if this.git_status != next {
                    this.git_status = next;
                    cx.notify();
                }
            });
        });
        self._git_status_task = Some(task);
    }

    fn paste(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        if let Some(request) = self.controller.request_paste(row) {
            self.start_transfer(request, cx);
        }
    }

    fn duplicate(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(request) = self.controller.request_duplicate(row) {
            self.start_transfer(request, cx);
        }
    }

    fn start_transfer(&mut self, request: TransferRequest, cx: &mut Context<Self>) {
        let previous = self.last_transfer.take();
        self.last_transfer = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let planned = this.update(cx, |this, _| {
                let selected = this.controller.model().current_path();
                (
                    selected.map(Path::to_path_buf),
                    this.controller.plan_transfer(&request),
                )
            });
            let Ok((selected_before, planned)) = planned else {
                return;
            };
            let done = match planned {
                Ok(transfer) => {
                    cx.background_executor()
                        .spawn(async move { transfer.run().map(|()| transfer) })
                        .await
                }
                Err(err) => Err(err),
            };
            let _ = this.update(cx, |this, cx| {
                let selected = this.controller.model().current_path();
                let selected = selected.map(Path::to_path_buf);
                let _ = this.controller.finish_transfer(request, done);
                let model = this.controller.model_mut();
                if selected != selected_before
                    && let Some(row) = selected.and_then(|path| model.row_of(&path))
                {
                    model.set_current_row(Some(row));
                }
                this.schedule_git_status_refresh(false, cx);
                cx.notify();
            });
        }));
    }

    fn follow_settings(&mut self, cx: &App) {
        let Some(settings) = cx.try_global::<SettingsHandle>() else {
            return;
        };
        let settings = settings.0.read(cx);
        self.controller
            .sync_excludes_from_settings(settings.list(ids::EXPLORER_EXCLUDE, self.window));
        self.controller.sync_new_format_from_settings(
            settings.integer(ids::DOCUMENTS_NEW_FORMAT, self.window),
        );
        self.controller.sync_toggles_from_settings(
            settings.boolean(ids::EXPLORER_ALL_FILES, self.window),
            settings.boolean(ids::EXPLORER_GROUP_BY_NAME, self.window),
        );
    }

    pub fn controller(&self) -> &ExplorerPanelController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut ExplorerPanelController {
        &mut self.controller
    }

    pub fn has_project(&self) -> bool {
        !self.controller.model().folder().as_os_str().is_empty()
    }

    fn follow_project(&mut self, cx: &mut Context<Self>) {
        let root = window_project(self.window, cx).map(|project| project.root);
        if root.as_deref().unwrap_or(Path::new("")) == self.controller.model().folder() {
            return;
        }
        self.close_name_field();
        match root {
            Some(root) => {
                self.controller.open_project(&root);
                self.follow_settings(cx);
                self.git_status = ExplorerGitMap::default();
                self.schedule_git_status_refresh(true, cx);
            }
            None => {
                self.controller.close_project();
                self.git_status = ExplorerGitMap::default();
                self._git_status_task = None;
            }
        }
        cx.notify();
    }

    fn follow_rows(&mut self) {
        follow_rows(
            &self.rows,
            &mut self.drawn_rows,
            self.controller.model().rows(),
            px(ROW_MIN_HEIGHT),
        );
    }

    fn show_current_row(&mut self) {
        self.follow_rows();
        let current = self.controller.model().current_row();
        if current != self.shown_row
            && let Some(row) = current
        {
            reveal_row(&self.rows, row);
        }
        self.shown_row = current;
    }

    /// Keeps the tree up to date with changes made outside the app.
    pub fn watch_folders(&mut self, cx: &mut Context<Self>) {
        let Some((watch, changes)) = FolderWatch::new() else {
            return;
        };
        self._rescan = Some(Self::rescan_on_change(changes, cx));
        self.watch = Some(watch);
        self.follow_folders();
    }

    fn rescan_on_change(
        mut changes: mpsc::UnboundedReceiver<FolderChange>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(first) = changes.next().await {
                cx.background_executor().timer(RESCAN_DELAY).await;
                let mut batch = vec![first];
                while let Ok(change) = changes.try_recv() {
                    batch.push(change);
                }
                if this.update(cx, |this, cx| this.rescan(&batch, cx)).is_err() {
                    return;
                }
            }
        })
    }

    fn follow_folders(&mut self) {
        let Some(watch) = &mut self.watch else {
            return;
        };
        let model = self.controller.model_mut();
        for path in watch.follow(model.watched_paths()) {
            model.unwatch_path(&path);
        }
    }

    fn rescan(&mut self, changes: &[FolderChange], cx: &mut Context<Self>) {
        let model = self.controller.model_mut();
        let watched = model.watched_paths().clone();
        let mut changed: BTreeSet<&PathBuf> = BTreeSet::new();
        let mut content_changed = false;
        for change in changes {
            match change {
                FolderChange::Anywhere => changed.extend(&watched),
                FolderChange::ContentChanged => content_changed = true,
                FolderChange::At(path) => {
                    if let Some(folder) = watched.get(path) {
                        changed.insert(folder);
                        if let Some(watch) = &mut self.watch {
                            watch.renew(folder);
                        }
                    }
                    changed.extend(path.parent().and_then(|parent| watched.get(parent)));
                }
            }
        }
        if !changed.is_empty() {
            for folder in changed {
                model.notify_folder_changed(folder);
            }
            model.rescan_pending();
            let renamed_row_gone = self.controller.inline_edit().is_some_and(|edit| {
                matches!(&edit.kind, ExplorerInlineEditKind::Rename { target }
                    if self.controller.model().row_of_entry(target, false).is_none())
            });
            if renamed_row_gone {
                self.close_name_field();
            }
            self.schedule_git_status_refresh(false, cx);
            cx.notify();
        } else if content_changed {
            self.schedule_git_status_refresh(false, cx);
        }
    }

    fn tr(&self, id: &str) -> SharedString {
        SharedString::from(self.controller.i18n().get(id).into_owned())
    }

    fn persist_toggles(&self, cx: &mut Context<Self>) {
        let model = self.controller.model();
        let (all, group) = (model.all_files(), model.group_by_name());
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::EXPLORER_ALL_FILES, all, cx);
                let _ = settings.set(ids::EXPLORER_GROUP_BY_NAME, group, cx);
            });
        }
    }

    fn panel_action(&mut self, action: &str, cx: &mut Context<Self>) {
        self.controller.trigger_panel_menu_action(action);
        if matches!(
            action,
            "panelOptions_explorerAllFiles" | "panelOptions_explorerGroupByName"
        ) {
            self.persist_toggles(cx);
        }
        if action == "panelOptions_explorerRefresh" {
            self.schedule_git_status_refresh(true, cx);
        }
        cx.notify();
    }

    fn activate(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.controller.row_at(row).cloned() else {
            return;
        };
        self.controller.model_mut().set_current_row(Some(row));
        match entry.kind {
            ExplorerRowKind::Folder => self.controller.model_mut().toggle(row),
            ExplorerRowKind::ProjectSettings => {
                dispatch(
                    "GLOBAL_SETTINGS",
                    json!({ "link": "hikarisub://settings?scope=project" }),
                    window,
                    cx,
                );
            }
            ExplorerRowKind::Subtitles => open_subtitles(&entry.path, "new", window, cx),
            ExplorerRowKind::Video
            | ExplorerRowKind::Audio
            | ExplorerRowKind::Keyframes
            | ExplorerRowKind::Timecodes => open_media(&entry.path, entry.kind, window, cx),
            ExplorerRowKind::Fonts | ExplorerRowKind::Chapters | ExplorerRowKind::Other => {
                open_other(&entry.path, window, cx);
            }
        }
        cx.notify();
    }

    fn row_menu_action(
        &mut self,
        path: &Path,
        project_settings: bool,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = self.controller.model();
        let Some((row, entry)) = model
            .row_of_entry(path, project_settings)
            .and_then(|row| Some((row, model.row_at(row)?.clone())))
        else {
            return;
        };
        match id {
            "explorerMenuOpen" => {
                self.activate(row, window, cx);
                return;
            }
            "explorerMenuOpenNewTab" => open_subtitles(&entry.path, "new", window, cx),
            "explorerMenuOpenHere" if entry.kind == ExplorerRowKind::Subtitles => {
                open_subtitles(&entry.path, "this", window, cx);
            }
            "explorerMenuOpenHere" => open_media(&entry.path, entry.kind, window, cx),
            "explorerMenuOpenAsText" => open_text_file_or_notify(&entry.path, window, cx),
            "explorerMenuShowInFolder" => cx.reveal_path(&entry.path),
            "explorerMenuCopyPath" => {
                cx.write_to_clipboard(ClipboardItem::new_string(to_native_path(&entry.path)));
            }
            "explorerMenuCopyRelativePath" => {
                if let Some(rel) = self.controller.copy_relative_path(row) {
                    cx.write_to_clipboard(ClipboardItem::new_string(rel));
                }
            }
            "explorerMenuPaste" => self.paste(Some(row), cx),
            "explorerMenuDuplicate" => self.duplicate(row, cx),
            other => {
                self.controller.trigger_row_menu_action(row, other);
            }
        }
        window.focus(&self.focus_handle, cx);
        self.open_name_field(window, cx);
        self.ask_about_trash(window, cx);
        cx.notify();
    }

    fn root_menu_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_project() {
            return;
        }
        match id {
            "explorerMenuShowInFolder" => {
                cx.reveal_path(self.controller.model().folder());
            }
            "explorerMenuPaste" => self.paste(None, cx),
            other => {
                self.controller.trigger_root_menu_action(other);
                if other == "explorerMenuRefresh" {
                    self.schedule_git_status_refresh(true, cx);
                }
            }
        }
        window.focus(&self.focus_handle, cx);
        self.open_name_field(window, cx);
        cx.notify();
    }

    fn open_name_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.controller.inline_edit() else {
            return;
        };
        let (text, stem) = (edit.text.clone(), edit.stem);
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(text, window, cx);
            input.set_selected_range(0..stem, cx);
            input.focus(window, cx);
            input
        });
        if let ExplorerInlineEditKind::Rename { target } = &edit.kind {
            let row = self.drawn_rows.iter().position(|row| {
                row.kind != ExplorerRowKind::ProjectSettings && row.path == *target
            });
            if let Some(row) = row {
                let focus = input.read(cx).focus_handle(cx);
                draw_while_focused(&self.rows, row, focus, px(ROW_MIN_HEIGHT));
                reveal_row(&self.rows, row);
            }
        }
        let sub = cx.subscribe_in(&input, window, Self::on_name_event);
        self.name_field = Some(NameField { input, _sub: sub });
        cx.notify();
    }

    fn on_name_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.name_field.as_ref().map(|field| &field.input) != Some(input) {
            return;
        }
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                self.controller.set_inline_text(text);
            }
            InputEvent::PressEnter { .. } => self.finish_name(window, cx),
            InputEvent::Blur => self.close_name_field(),
            InputEvent::Focus => return,
        }
        cx.notify();
    }

    fn close_name_field(&mut self) {
        self.name_field = None;
        self.controller.cancel_inline_edit();
    }

    fn finish_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = self.controller.commit_inline_edit();
        if self.controller.inline_edit().is_some() {
            return;
        }
        self.name_field = None;
        window.focus(&self.focus_handle, cx);
        self.schedule_git_status_refresh(false, cx);
        match outcome {
            ExplorerOpenOutcome::OpenedSubtitle(_) => {
                if let Some(path) = self
                    .controller
                    .model()
                    .current_path()
                    .map(Path::to_path_buf)
                {
                    open_subtitles(&path, "new", window, cx);
                }
            }
            ExplorerOpenOutcome::OpenedOther(path) if !is_known_binary_file(&path) => {
                open_text_file_or_notify(&path, window, cx);
            }
            _ => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        if self.name_field.is_some() {
            if key == "escape" {
                self.close_name_field();
                window.focus(&self.focus_handle, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let primary = (mods.control || mods.platform) && !mods.alt && !mods.shift;
        if primary {
            let clip_key = match key {
                "x" => Some(ExplorerKey::Cut),
                "c" => Some(ExplorerKey::Copy),
                "v" => Some(ExplorerKey::Paste),
                _ => None,
            };
            if let Some(k) = clip_key {
                self.controller.set_focus(ExplorerFocusTarget::ExplorerList);
                if k == ExplorerKey::Paste {
                    let row = self.controller.model().current_row().unwrap_or(0);
                    self.paste(Some(row), cx);
                } else {
                    let _ = self.controller.handle_key(k);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        let count = self.controller.model().count();
        match key {
            "home" if count > 0 => {
                self.controller.model_mut().set_current_row(Some(0));
                cx.notify();
                return;
            }
            "end" if count > 0 => {
                self.controller.model_mut().set_current_row(Some(count - 1));
                cx.notify();
                return;
            }
            "enter" => {
                if let Some(row) = self.controller.model().current_row() {
                    self.activate(row, window, cx);
                }
                return;
            }
            "menu" => return self.open_current_row_menu(window, cx),
            "f10" if mods.shift => {
                return self.open_current_row_menu(window, cx);
            }
            _ => {}
        }
        let key = match key {
            "left" => Some(ExplorerKey::Left),
            "right" => Some(ExplorerKey::Right),
            "up" => Some(ExplorerKey::Up),
            "down" => Some(ExplorerKey::Down),
            "f2" => Some(ExplorerKey::F2),
            "delete" => Some(ExplorerKey::Delete),
            _ => None,
        };
        if let Some(k) = key {
            self.controller.set_focus(ExplorerFocusTarget::ExplorerList);
            let _ = self.controller.handle_key(k);
            self.open_name_field(window, cx);
            self.ask_about_trash(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn run_panel_action(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_action(action, cx);
        if matches!(
            action,
            "panelOptions_explorerNewFile"
                | "panelOptions_explorerNewFolder"
                | "panelOptions_explorerNewSubtitleFile"
        ) {
            self.open_name_field(window, cx);
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let buttons = [
            (
                "panelOptions_explorerNewFile",
                "new-subtitle-file",
                "explorer-new-file",
            ),
            (
                "panelOptions_explorerNewFolder",
                "open-project",
                "explorer-new-folder",
            ),
            (
                "panelOptions_explorerRefresh",
                "refresh",
                "explorer-refresh",
            ),
            (
                "panelOptions_explorerCollapseAll",
                "compact",
                "explorer-collapse-all",
            ),
        ];
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(TOOLBAR_GAP))
            .children(buttons.map(|(action, icon, label)| {
                ToolButton::new(action, icon, self.tr(label))
                    .no_focus()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.run_panel_action(action, window, cx);
                    }))
            }))
    }

    fn render_row(
        &self,
        idx: usize,
        dir: LayoutDirection,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.drawn_rows.get(idx) else {
            return div().into_any_element();
        };
        let roles = active_theme(cx).roles;
        let current = self.controller.model().current_row() == Some(idx);
        let raised = colour_to_rgba(roles.raised());
        let is_project_settings = row.kind == ExplorerRowKind::ProjectSettings;
        let editing = !is_project_settings
            && self.controller.inline_edit().is_some_and(|edit| {
                matches!(&edit.kind, ExplorerInlineEditKind::Rename { target } if *target == row.path)
            });
        let label = if is_project_settings {
            self.tr("explorer-project-settings")
        } else {
            SharedString::from(row.name.clone())
        };
        let git_decoration = (!is_project_settings)
            .then(|| {
                self.git_status
                    .decoration_for(&row.path, row.kind == ExplorerRowKind::Folder)
            })
            .flatten();
        let ink = if is_project_settings {
            roles.muted()
        } else {
            match git_decoration {
                Some(RowGitDecoration::File(dec)) | Some(RowGitDecoration::FolderDot(dec)) => {
                    dec.colour(&roles)
                }
                Some(RowGitDecoration::Ignored) => roles.muted(),
                None => roles.text(),
            }
        };
        let is_cut = !is_project_settings
            && matches!(
                self.controller.clipboard(),
                Some(ExplorerClipboard::Cut(cut_path)) if *cut_path == row.path
            );
        let guide_colour = colour_to_rgba(roles.line().with_alpha(0x5A));
        let guides = (0..row.depth).map(|level| {
            let offset = px(4.0 + level as f32 * ROW_INDENT + 7.5);
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(1.0))
                .bg(guide_colour)
                .when(dir.is_rtl(), |d| d.right(offset))
                .when(!dir.is_rtl(), |d| d.left(offset))
        });
        let chevron = div()
            .id(("explorer-chevron", idx))
            .size(px(16.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(row.expandable, |slot| {
                slot.child(theme_icon(
                    if row.expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    16.0,
                    true,
                    window,
                    cx,
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.controller.model_mut().toggle(idx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            });
        let body = match self.name_field.as_ref().filter(|_| editing) {
            Some(field) => {
                let mut args = FluentArgs::new();
                args.set("arg1", row.name.as_str());
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        TextField::new("explorerRenameField", &field.input).aria_label(
                            self.controller
                                .i18n()
                                .format("explorer-new-name-for", &args),
                        ),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .text_color(colour_to_rgba(ink))
                .child(label.clone())
                .into_any_element(),
        };
        let git_indicator: Option<AnyElement> = (!editing)
            .then(|| match git_decoration {
                Some(RowGitDecoration::File(dec)) => dec.badge().map(|badge| {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colour_to_rgba(dec.colour(&roles)))
                        .child(badge)
                        .into_any_element()
                }),
                Some(RowGitDecoration::FolderDot(dec)) => Some(
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(6.0))
                                .rounded_full()
                                .bg(colour_to_rgba(dec.colour(&roles))),
                        )
                        .into_any_element(),
                ),
                Some(RowGitDecoration::Ignored) | None => None,
            })
            .flatten();
        let indent = px(4.0 + row.depth as f32 * ROW_INDENT);
        div()
            .id(("explorer-row", idx))
            .relative()
            .w_full()
            .role(accesskit::Role::TreeItem)
            .aria_label(label)
            .aria_level(row.depth + 1)
            .aria_position_in_set(idx)
            .aria_selected(current)
            .when(current, |d| d.aria_active_descendant())
            .when(row.expandable, |d| {
                d.aria_description(self.tr(if row.expanded {
                    "explorer-expanded"
                } else {
                    "explorer-collapsed"
                }))
            })
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .min_h(px(ROW_MIN_HEIGHT))
            .when(dir.is_rtl(), |d| d.pr(indent).pl(px(4.0)))
            .when(!dir.is_rtl(), |d| d.pl(indent).pr(px(4.0)))
            .when(current, |d| d.bg(colour_to_rgba(roles.select())))
            .when(!current, |d| d.hover(move |s| s.bg(raised)))
            .when(is_cut, |d| d.opacity(0.5))
            .children(guides)
            .child(chevron)
            .child(theme_icon(row_icon(row), 16.0, true, window, cx))
            .child(body)
            .children(git_indicator)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.controller.click_row(idx);
                    window.focus(&this.focus_handle, cx);
                    if event.click_count == 2 {
                        this.activate(idx, window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.controller.click_row(idx);
                    window.focus(&this.focus_handle, cx);
                    this.open_row_menu(idx, event.position, None, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn open_current_row_menu(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.controller.model().current_row() else {
            return;
        };
        let explorer = cx.entity().downgrade();
        when_in_view(&self.rows, row, window, cx, move |place, window, cx| {
            let _ = explorer.update(cx, |view, cx| {
                if view.controller.model().current_row() == Some(row) {
                    view.open_row_menu(row, place.origin, Some(place), window, cx);
                }
            });
        });
    }

    fn open_row_menu(
        &self,
        row: usize,
        anchor: Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.controller.row_at(row) else {
            return;
        };
        let path = entry.path.clone();
        let project_settings = entry.kind == ExplorerRowKind::ProjectSettings;
        let items = self.controller.row_menu_for(row);
        let explorer = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(anchor, items.into_iter().map(row_menu_row).collect())
            .on_activate(move |id, _, window, cx| {
                explorer
                    .update(cx, |view, cx| {
                        view.row_menu_action(&path, project_settings, id, window, cx)
                    })
                    .is_ok()
            });
        let spec = match below {
            Some(bounds) => spec.below(bounds),
            None => spec,
        };
        cx.defer_in(window, move |_, window, cx| {
            show_context_menu(window, cx, spec);
        });
    }

    fn open_root_menu(&self, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.controller.root_menu();
        if items.is_empty() {
            return;
        }
        let explorer = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(anchor, items.into_iter().map(row_menu_row).collect())
            .on_activate(move |id, _, window, cx| {
                explorer
                    .update(cx, |view, cx| view.root_menu_action(id, window, cx))
                    .is_ok()
            });
        cx.defer_in(window, move |_, window, cx| {
            show_context_menu(window, cx, spec);
        });
    }

    fn ask_about_trash(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.controller.trash_prompt() else {
            return;
        };
        let explorer = cx.entity().downgrade();
        let spec = DialogSpec::new("explorerTrash", TRASH_FTL)
            .message(prompt.message.clone())
            .buttons(vec![
                DialogButton {
                    id: "trash".into(),
                    label_ftl: TRASH_FTL.into(),
                    role: DialogButtonRole::Danger,
                },
                DialogButton {
                    id: "cancel".into(),
                    label_ftl: "explorer-cancel".into(),
                    role: DialogButtonRole::Cancel,
                },
            ])
            .default_button("trash")
            .on_close(move |button, cx| {
                let trash = button == Some("trash");
                let _ = explorer.update(cx, |view, cx| {
                    let _ = view.controller.answer_trash_prompt(trash);
                    view.controller.set_focus(ExplorerFocusTarget::ExplorerList);
                    if trash {
                        view.schedule_git_status_refresh(false, cx);
                    }
                    cx.notify();
                });
            });
        cx.defer_in(window, move |_, window, cx| {
            show_dialog(window, cx, spec);
        });
    }
}

fn dispatch(command: &str, args: serde_json::Value, window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(command, &args, Some(window), cx);
}

/// The tab of the shell window `window` whose file is `path`, as qt-final's `tabOfFile`.
pub fn tab_of_file(window: SettingsWindowId, path: &Path, cx: &App) -> Option<DocumentId> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let wanted = clean_compare_path(path);
    let mut tabs = workspace.documents_in(window);
    tabs.find(|id| {
        workspace
            .destination(*id)
            .is_some_and(|dest| clean_compare_path(dest) == wanted)
    })
}

/// Opens a file of the project as the Explorer does: subtitles in a new tab, media in the current one, text files in the built-in editor.
pub fn open_project_file(path: &Path, kind: FileKind, window: &mut Window, cx: &mut App) {
    match ExplorerRowKind::from_file_kind(kind) {
        ExplorerRowKind::Subtitles => open_subtitles(path, "new", window, cx),
        row_kind @ (ExplorerRowKind::Video
        | ExplorerRowKind::Audio
        | ExplorerRowKind::Keyframes
        | ExplorerRowKind::Timecodes) => open_media(path, row_kind, window, cx),
        _ => open_other(path, window, cx),
    }
}

pub fn file_kind_icon(kind: FileKind) -> &'static str {
    kind_icon(ExplorerRowKind::from_file_kind(kind))
}

/// The search for the project files the Explorer shows in a shell window; run it off the main thread.
pub struct ProjectFileSearch {
    root: PathBuf,
    excludes: Vec<String>,
    all_files: bool,
}

impl ProjectFileSearch {
    pub fn new(window: SettingsWindowId, cx: &App) -> Option<Self> {
        Self::in_folder(window_project(window, cx)?.root, window, cx)
    }

    /// The same search in any folder.
    pub fn in_folder(root: PathBuf, window: SettingsWindowId, cx: &App) -> Option<Self> {
        let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
        Some(Self {
            root,
            excludes: settings.list(ids::EXPLORER_EXCLUDE, window),
            all_files: settings.boolean(ids::EXPLORER_ALL_FILES, window),
        })
    }

    pub fn run(self) -> Vec<ScannedFile> {
        let mut model = ExplorerModel::new();
        model.set_excludes(read_project_excludes(&self.root).unwrap_or(self.excludes));
        model.set_all_files(self.all_files);
        model.set_folder(&self.root);
        model.scan_files()
    }
}

fn open_subtitles(path: &Path, tab: &str, window: &mut Window, cx: &mut App) {
    if let Some(id) =
        command_window(Some(window), cx).and_then(|shell| tab_of_file(shell, path, cx))
        && let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone())
    {
        workspace.update(cx, |ws, cx| ws.set_active(id, cx));
        return;
    }
    dispatch(
        "GLOBAL_OPEN_SUBS",
        json!({ "file": path.to_string_lossy(), "tab": tab }),
        window,
        cx,
    );
}

fn open_other(path: &Path, window: &mut Window, cx: &mut App) {
    if is_known_binary_file(path) {
        let title = cx
            .try_global::<I18nHandle>()
            .map(|h| {
                h.0.read(cx)
                    .get("explorer-text-cannot-open-title")
                    .into_owned()
            })
            .unwrap_or_else(|| {
                I18n::bundled()
                    .get("explorer-text-cannot-open-title")
                    .into_owned()
            });
        let text = format_text_file_error(&TextFileError::BinaryFile, path, cx);
        post_notice(
            cx,
            LogNoticeRequest::new(LogSeverity::Warning, title, text.to_string()),
        );
        return;
    }
    open_text_file_or_notify(path, window, cx);
}

fn open_media(path: &Path, kind: ExplorerRowKind, window: &mut Window, cx: &mut App) {
    let file = path.to_string_lossy();
    match kind {
        ExplorerRowKind::Video => {
            dispatch("GLOBAL_OPEN_VIDEO", json!({ "file": file }), window, cx);
        }
        ExplorerRowKind::Audio => {
            dispatch("GLOBAL_OPEN_AUDIO", json!({ "file": file }), window, cx);
        }
        ExplorerRowKind::Keyframes => {
            dispatch("GLOBAL_OPEN_KEYFRAMES", json!({ "file": file }), window, cx);
        }
        ExplorerRowKind::Timecodes => {
            dispatch("GLOBAL_OPEN_TIMECODES", json!({ "file": file }), window, cx);
        }
        _ => {}
    }
}

impl Focusable for ExplorerPanelView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ExplorerPanelView {
    fn panel_name(&self) -> &'static str {
        EXPLORER_PANEL_NAME
    }
}

impl Panel for ExplorerPanelView {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.tr("explorer-explorer")
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let fits = cx
            .try_global::<DockToolbarRoom>()
            .is_none_or(|room| room.0 >= TOOLBAR_WIDTH);
        (fits && self.has_project()).then(|| self.render_toolbar(cx))
    }
}

impl Render for ExplorerPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let roles = active_theme(cx).roles;
        let mut root = div()
            .id("explorer-panel")
            .key_context("ExplorerPanel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir);

        let creating_meta = self
            .controller
            .inline_edit()
            .and_then(|edit| match edit.kind {
                ExplorerInlineEditKind::NewFile {
                    subtitle_only: true,
                    ..
                } => Some(("file-subtitles", "explorer-new-subtitle-file-name")),
                ExplorerInlineEditKind::NewFile {
                    subtitle_only: false,
                    ..
                } => Some(("file-other", "explorer-new-file-name")),
                ExplorerInlineEditKind::NewFolder { .. } => {
                    Some(("file-folder", "explorer-new-folder-name"))
                }
                ExplorerInlineEditKind::Rename { .. } => None,
            });
        if let (Some((icon, aria_ftl)), Some(field)) = (creating_meta, self.name_field.as_ref()) {
            root = root.child(
                div()
                    .mx(panel_padding_px())
                    .mt(panel_padding_px())
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(6.0))
                    .child(theme_icon(icon, 16.0, true, window, cx))
                    .child(
                        div().flex_1().min_w_0().child(
                            TextField::new("explorerNewFileName", &field.input)
                                .aria_label(self.tr(aria_ftl)),
                        ),
                    ),
            );
        }
        if let Some(problem) = self.controller.problem() {
            root = root.child(
                div()
                    .id("explorer-problem")
                    .role(accesskit::Role::Alert)
                    .min_w_0()
                    .mx(panel_padding_px())
                    .mt(px(4.0))
                    .text_color(colour_to_rgba(roles.danger()))
                    .child(SharedString::from(problem.to_owned())),
            );
        }

        self.follow_rows();
        if self.drawn_rows.is_empty() {
            let has_project = self.has_project();
            let message = if has_project {
                self.tr("explorer-no-files-to-show-here")
            } else {
                self.tr("explorer-open-a-folder-as-a")
            };
            let mut empty = EmptyStateView::new(message).with_icon("explorer");
            if !has_project {
                empty = empty.with_button(
                    Button::new("explorerOpenFolder", self.tr("explorer-open-folder"))
                        .icon("open-project")
                        .on_click(|_, window, cx| {
                            let _ = CommandRegistry::dispatch_global(
                                "GLOBAL_OPEN_FOLDER",
                                &json!({}),
                                Some(window),
                                cx,
                            );
                        }),
                );
            } else if !self.controller.model().all_files() {
                empty = empty.with_button(
                    Button::new("explorerEmptyAllFiles", self.tr("explorer-show-all-files"))
                        .icon("show-all-files")
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.panel_action("panelOptions_explorerAllFiles", cx);
                        })),
                );
            }
            root = root.child(
                div()
                    .id("explorerEmpty")
                    .flex_1()
                    .min_h_0()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if this.has_project() {
                                window.focus(&this.focus_handle, cx);
                                this.open_root_menu(event.position, window, cx);
                                cx.notify();
                            }
                        }),
                    )
                    .child(empty),
            );
        } else {
            root = root.child(scroll_area(
                div().flex_1().min_h_0(),
                div()
                    .id("explorer-list")
                    .role(accesskit::Role::Tree)
                    .aria_label(self.tr("explorer-explorer"))
                    .aria_size_of_set(self.drawn_rows.len())
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if this.has_project() {
                                window.focus(&this.focus_handle, cx);
                                this.open_root_menu(event.position, window, cx);
                                cx.notify();
                            }
                        }),
                    )
                    .child(LazyRows::new(
                        &self.rows,
                        px(ROW_MIN_HEIGHT),
                        cx.processor(move |this, idx: usize, window, cx| {
                            this.render_row(idx, dir, window, cx)
                        }),
                    )),
                ScrollBar::vertical("explorerScrollBar", &self.rows),
            ));
        }

        root
    }
}

#[derive(Default)]
struct ExplorerPanels(HashMap<SettingsWindowId, WeakEntity<ExplorerPanelView>>);

impl Global for ExplorerPanels {}

fn explorer_in(window: SettingsWindowId, cx: &App) -> Option<Entity<ExplorerPanelView>> {
    cx.try_global::<ExplorerPanels>()?.0.get(&window)?.upgrade()
}

/// Shows where `path` is in the Explorer of `window`, once that is open.
pub fn reveal_in_explorer(window: SettingsWindowId, path: &Path, cx: &mut App) {
    if let Some(explorer) = explorer_in(window, cx) {
        explorer.update(cx, |view, cx| {
            view.controller.model_mut().reveal(path);
            cx.notify();
        });
    }
}

fn canonical_folder_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| canonical_tab_path(path))
}

fn live_explorers(cx: &App) -> Vec<Entity<ExplorerPanelView>> {
    cx.try_global::<ExplorerPanels>()
        .map(|panels| panels.0.values().filter_map(WeakEntity::upgrade).collect())
        .unwrap_or_default()
}

pub(crate) fn refresh_explorers_for_saved_file(path: &Path, cx: &mut App) {
    let views = live_explorers(cx);
    if views.is_empty() {
        return;
    }
    let canon_file = canonical_tab_path(path);
    for explorer in views {
        explorer.update(cx, |view, cx| {
            if !view.has_project() {
                return;
            }
            let folder = view.controller.model().folder();
            let inside =
                path.starts_with(folder) || canon_file.starts_with(canonical_folder_path(folder));
            if inside {
                view.controller.sync_with_disk();
                view.schedule_git_status_refresh(true, cx);
                cx.notify();
            }
        });
    }
}

/// Schedules an immediate Git status refresh on open Explorers overlapping `repo_root`.
pub fn refresh_explorers_for_repository(repo_root: &Path, cx: &mut App) {
    let views = live_explorers(cx);
    if views.is_empty() {
        return;
    }
    let raw_repo = clean_compare_path(repo_root);
    let canon_repo = canonical_folder_path(repo_root);
    for explorer in views {
        explorer.update(cx, |view, cx| {
            if !view.has_project() {
                return;
            }
            let folder = view.controller.model().folder();
            let raw_folder = clean_compare_path(folder);
            let overlaps =
                raw_folder.starts_with(&raw_repo) || raw_repo.starts_with(&raw_folder) || {
                    let canon_folder = canonical_folder_path(folder);
                    canon_folder.starts_with(&canon_repo) || canon_repo.starts_with(&canon_folder)
                };
            if overlaps {
                view.schedule_git_status_refresh(true, cx);
            }
        });
    }
}

fn active_explorer(cx: &App) -> Option<Entity<ExplorerPanelView>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?;
    explorer_in(workspace.0.read(cx).active_window(), cx)
}

pub fn register_explorer_menu(cx: &mut App) {
    cx.global_mut::<CommandRegistry>()
        .register(CommandDescriptor::custom(
            PANEL_ACTION_COMMAND,
            HotkeyWindow::Global,
        ));
    cx.global_mut::<CommandRegistry>().register_handler(
        PANEL_ACTION_COMMAND,
        |action, window, cx| {
            let (Some(action), Some(window)) = (action.as_str(), window) else {
                return Err(CommandError::InvalidArgs("an Explorer action".into()));
            };
            if let Some(explorer) = explorer_in(panel_window(window, cx), cx) {
                explorer.update(cx, |view, cx| view.run_panel_action(action, window, cx));
            }
            Ok(serde_json::Value::Null)
        },
    );
    for (command, action, checked) in [
        (
            GROUP_BY_NAME_COMMAND,
            "panelOptions_explorerGroupByName",
            ExplorerModel::group_by_name as fn(&ExplorerModel) -> bool,
        ),
        (
            ALL_FILES_COMMAND,
            "panelOptions_explorerAllFiles",
            ExplorerModel::all_files,
        ),
    ] {
        let registry = cx.global_mut::<CommandRegistry>();
        registry.register_handler(command, move |_, _, cx| {
            if let Some(explorer) = active_explorer(cx) {
                explorer.update(cx, |view, cx| view.panel_action(action, cx));
            }
            Ok(serde_json::Value::Null)
        });
        registry.set_checked(command, move |cx| {
            active_explorer(cx)
                .is_some_and(|explorer| checked(explorer.read(cx).controller.model()))
        });
    }
    register_panel_menu(cx, EXPLORER_PANEL_NAME, |cx| {
        let Some(explorer) = active_explorer(cx) else {
            return Vec::new();
        };
        let explorer = explorer.read(cx);
        let has_project = explorer.has_project();
        let items = explorer.controller.panel_options_menu();
        items
            .into_iter()
            .map(|item| panel_menu_row(item, has_project))
            .collect()
    });
}

fn panel_menu_row(item: ExplorerMenuItem, has_project: bool) -> MenuItem {
    if item.separator {
        return MenuItem::Separator;
    }
    let row = match item.id.as_str() {
        "panelOptions_explorerGroupByName" => MenuItem::literal(GROUP_BY_NAME_COMMAND, item.label),
        "panelOptions_explorerAllFiles" => MenuItem::literal(ALL_FILES_COMMAND, item.label),
        id => MenuItem::literal(PANEL_ACTION_COMMAND, item.label)
            .args(json!(id))
            .icon(match id {
                "panelOptions_explorerNewFile" => "new-subtitle-file",
                "panelOptions_explorerNewFolder" => "open-project",
                "panelOptions_explorerNewSubtitleFile" => "file-subtitles",
                "panelOptions_explorerCollapseAll" => "compact",
                _ => "refresh",
            }),
    };
    row.enabled(has_project).into()
}

fn row_menu_row(item: ExplorerMenuItem) -> MenuItem {
    if item.separator {
        return MenuItem::Separator;
    }
    let icon = row_menu_icon(&item.id).unwrap_or_default();
    let shortcut = row_menu_shortcut(&item.id).unwrap_or_default();
    MenuItem::literal(item.id, item.label)
        .icon(icon)
        .shortcut(shortcut)
        .enabled(item.enabled)
        .into()
}

pub struct ExplorerPanelRegistration;

impl PanelRegistration for ExplorerPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        explorer_panel_descriptor()
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let language = i18n.read(cx).runtime().language().to_owned();
        let mut runtime = I18n::bundled();
        runtime.set_language(&language);
        let window = panel_window(window, cx);
        let settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        let controller = ExplorerPanelController::new(settings, runtime);
        let entity = cx.new(|cx| {
            let mut view = ExplorerPanelView::new(controller, window, cx);
            view.watch_folders(cx);
            view
        });
        cx.default_global::<ExplorerPanels>()
            .0
            .insert(window, entity.downgrade());
        DockPanelEntry::new(meta, entity)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui::AppContext as _;
    use hikari_i18n::I18n;
    use hikari_settings::{Defaults, MemoryStorage, SettingValue, Settings, WindowId, ids};
    use hikari_shell::{
        I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, install_shell_globals,
    };

    use super::{ExplorerPanelController, ExplorerPanelView, FolderChange};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn explorer_view_follows_changed_excludes_and_language() {
        let dir = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-live-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ep01.ass"), b"").unwrap();
        fs::write(dir.join("ep01.draft.ass"), b"").unwrap();

        let folder = dir.clone();
        let res = hikari_test_support::run_headless(move |session| async move {
            let (settings, view) = session.update(|cx| {
                install_shell_globals(cx);
                let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
                cx.set_global(SettingsHandle(settings.clone()));
                let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
                cx.set_global(I18nHandle(i18n));

                let mut controller = ExplorerPanelController::new(
                    Settings::with_defaults(MemoryStorage::default(), Defaults::default()),
                    I18n::bundled(),
                );
                assert!(controller.open_project(&folder));
                let view = cx.new(|cx| ExplorerPanelView::new(controller, WindowId(0), cx));
                (settings, view)
            });

            let names = |view: &gpui::Entity<ExplorerPanelView>, cx: &gpui::App| -> Vec<String> {
                view.read(cx)
                    .controller()
                    .model()
                    .rows()
                    .iter()
                    .map(|r| r.name.clone())
                    .collect()
            };

            session.update(|cx| {
                assert_eq!(
                    names(&view, cx),
                    vec!["ep01.ass".to_owned(), "ep01.draft.ass".to_owned()]
                );
                settings.update(cx, |s, cx| {
                    s.set(
                        ids::EXPLORER_EXCLUDE,
                        SettingValue::List(vec!["*.draft.ass".to_owned()]),
                        cx,
                    )
                    .unwrap();
                });
            });
            session.update(|cx| {
                assert_eq!(names(&view, cx), vec!["ep01.ass".to_owned()]);
                settings.update(cx, |s, cx| {
                    s.reset(ids::EXPLORER_EXCLUDE, cx);
                });
            });
            session.update(|cx| {
                assert_eq!(
                    names(&view, cx),
                    vec!["ep01.ass".to_owned(), "ep01.draft.ass".to_owned()]
                );
                let i18n = cx.global::<I18nHandle>().0.clone();
                i18n.update(cx, |i18n, cx| i18n.set_language("pl", cx));
            });
            session.update(|cx| {
                assert_eq!(view.read(cx).controller().i18n().language(), "pl");
            });
            Ok(())
        });
        let _ = fs::remove_dir_all(&dir);
        res.expect("headless explorer live exclude sync");
    }

    #[test]
    fn a_change_outside_the_app_updates_the_rows_and_ends_a_rename_of_a_lost_file() {
        let dir = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-rescan-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ep02.ass"), b"").unwrap();

        let folder = dir.clone();
        let res = hikari_test_support::run_headless(move |session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let mut controller = ExplorerPanelController::new(
                    Settings::with_defaults(MemoryStorage::default(), Defaults::default()),
                    I18n::bundled(),
                );
                assert!(controller.open_project(&folder));
                assert!(controller.begin_rename(0));
                let view = cx.new(|cx| ExplorerPanelView::new(controller, WindowId(0), cx));

                fs::write(folder.join("ep01.ass"), b"").unwrap();
                view.update(cx, |view, cx| {
                    view.rescan(&[FolderChange::At(folder.join("ep01.ass"))], cx);
                    let names: Vec<_> = view
                        .controller()
                        .model()
                        .rows()
                        .iter()
                        .map(|row| row.name.as_str())
                        .collect();
                    assert_eq!(names, ["ep01.ass", "ep02.ass"]);
                    assert!(view.controller().inline_edit().is_some());
                });

                fs::remove_file(folder.join("ep02.ass")).unwrap();
                view.update(cx, |view, cx| {
                    view.rescan(&[FolderChange::Anywhere], cx);
                    assert_eq!(view.controller().model().count(), 1);
                    assert!(view.controller().inline_edit().is_none());
                });
            });
            Ok(())
        });
        let _ = fs::remove_dir_all(&dir);
        res.expect("headless explorer rescan");
    }

    #[test]
    fn controller_clipboard_inline_edits_and_context_menu_workflows() {
        use super::{
            ExplorerClipboard, ExplorerFocusTarget, ExplorerKey, ExplorerOpenOutcome, row_icon,
        };
        use hikari_workspace::explorer_model::ExplorerOpError;

        let dir = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-ops-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ep01.ass"), b"").unwrap();
        fs::write(dir.join(".gitignore"), b"*.tmp\n").unwrap();

        let mut controller = ExplorerPanelController::new(
            Settings::with_defaults(MemoryStorage::default(), Defaults::default()),
            I18n::bundled(),
        );
        assert!(controller.open_project(&dir));
        controller.set_focus(ExplorerFocusTarget::ExplorerList);

        assert!(controller.begin_new_folder(None));
        controller.set_inline_text("scripts".to_owned());
        assert_eq!(controller.commit_inline_edit(), ExplorerOpenOutcome::None);
        assert!(dir.join("scripts").is_dir());

        let scripts_row = controller.row_by_name("scripts").unwrap();
        assert!(controller.begin_new_file(Some(scripts_row)));
        controller.set_inline_text(".editorconfig".to_owned());
        assert_eq!(
            controller.commit_inline_edit(),
            ExplorerOpenOutcome::OpenedOther(dir.join("scripts/.editorconfig"))
        );
        assert!(dir.join("scripts/.editorconfig").is_file());

        let ep01_row = controller.row_by_name("ep01.ass").unwrap();
        controller.click_row(ep01_row);
        assert_eq!(
            controller.handle_key(ExplorerKey::Copy),
            ExplorerOpenOutcome::None
        );
        assert_eq!(
            controller.clipboard(),
            Some(&ExplorerClipboard::Copy(dir.join("ep01.ass")))
        );
        let scripts_row = controller.row_by_name("scripts").unwrap();
        controller.click_row(scripts_row);
        assert_eq!(
            controller.handle_key(ExplorerKey::Paste),
            ExplorerOpenOutcome::None
        );
        assert!(dir.join("scripts/ep01.ass").is_file());

        let copied_row = controller
            .model()
            .row_of(&dir.join("scripts/ep01.ass"))
            .unwrap();
        assert_eq!(
            controller.copy_relative_path(copied_row).as_deref(),
            Some(if cfg!(windows) {
                "scripts\\ep01.ass"
            } else {
                "scripts/ep01.ass"
            })
        );
        controller.trigger_row_menu_action(copied_row, "explorerMenuDuplicate");
        assert!(dir.join("scripts/ep01 copy.ass").is_file());

        let dup_row = controller
            .model()
            .row_of(&dir.join("scripts/ep01 copy.ass"))
            .unwrap();
        controller.click_row(dup_row);
        controller.handle_key(ExplorerKey::Cut);
        let gitignore_row = controller.row_by_name(".gitignore").unwrap();
        controller.click_row(gitignore_row);
        controller.handle_key(ExplorerKey::Paste);
        assert!(dir.join("ep01 copy.ass").is_file());
        assert!(!dir.join("scripts/ep01 copy.ass").exists());
        assert!(controller.clipboard().is_none());

        let scripts_row = controller.row_by_name("scripts").unwrap();
        assert!(controller.cut_row(scripts_row));
        assert_eq!(
            controller.paste_into(Some(scripts_row)),
            Err(ExplorerOpError::IntoSelfOrDescendant)
        );
        assert!(controller.problem().is_some());

        for row in controller.model().rows() {
            assert!(
                hikari_theme::bundled_icon_svg(row_icon(row)).is_some(),
                "missing bundled icon {}",
                row_icon(row)
            );
        }

        controller.collapse_all();
        assert!(!controller.model().rows().iter().any(|r| r.expanded));

        fs::write(dir.join("ep01.hss"), b"dialog \"hi\"\n").unwrap();
        fs::write(dir.join("ep01.mkv"), b"\x1a\x45\xdf\xa3").unwrap();
        fs::write(dir.join("font.otf"), b"OTTO\0\0").unwrap();
        fs::write(dir.join("poster.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(
            dir.join("ep01_keyframes.txt"),
            b"# keyframe format v1\n0\n24\n",
        )
        .unwrap();
        controller.toggle_all_files();
        controller.sync_with_disk();

        let menu_ids = |ctrl: &ExplorerPanelController, name: &str| -> Vec<String> {
            let row = ctrl.row_by_name(name).expect(name);
            ctrl.row_menu_for(row)
                .into_iter()
                .filter(|item| !item.separator)
                .map(|item| item.id)
                .collect()
        };
        assert!(menu_ids(&controller, "ep01.hss").contains(&"explorerMenuOpenAsText".to_owned()));
        assert!(menu_ids(&controller, ".gitignore").contains(&"explorerMenuOpenAsText".to_owned()));
        assert!(
            menu_ids(&controller, "ep01_keyframes.txt")
                .contains(&"explorerMenuOpenAsText".to_owned())
        );
        assert!(!menu_ids(&controller, "ep01.mkv").contains(&"explorerMenuOpenAsText".to_owned()));
        assert!(!menu_ids(&controller, "font.otf").contains(&"explorerMenuOpenAsText".to_owned()));
        assert!(
            !menu_ids(&controller, "poster.png").contains(&"explorerMenuOpenAsText".to_owned())
        );

        let hss_row = controller.row_by_name("ep01.hss").unwrap();
        assert_eq!(
            controller.trigger_row_menu_action(hss_row, "explorerMenuOpenAsText"),
            ExplorerOpenOutcome::OpenedText(dir.join("ep01.hss"))
        );
        let gitignore_row = controller.row_by_name(".gitignore").unwrap();
        assert_eq!(
            controller.activate_row(gitignore_row),
            ExplorerOpenOutcome::OpenedOther(dir.join(".gitignore"))
        );
        let mkv_row = controller.row_by_name("ep01.mkv").unwrap();
        assert_eq!(
            controller.activate_row(mkv_row),
            ExplorerOpenOutcome::OpenedVideo(dir.join("ep01.mkv"))
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn git_status_query_reports_real_repo_changes_ignored_and_folder_dots() {
        use crate::git_status::{ExplorerGitMap, GitDecoration, RowGitDecoration};

        let plain = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-nongit-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&plain);
        fs::create_dir_all(&plain).unwrap();
        assert!(ExplorerGitMap::query_folder(&plain).is_none());
        let _ = fs::remove_dir_all(&plain);

        let repo = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-git-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&repo);
        fs::create_dir_all(repo.join("sub")).unwrap();
        fs::create_dir_all(repo.join("build")).unwrap();

        let mut git = hikari_vcs::GitEngine::new();
        git.set_trust(hikari_vcs::TrustMode::Trusted);
        if git.choose_git().is_err() {
            let _ = fs::remove_dir_all(&repo);
            return;
        }
        git.init(&repo, "main").unwrap();
        git.config_set_local(&repo, "user.name", "Test").unwrap();
        git.config_set_local(&repo, "user.email", "test@example.com")
            .unwrap();
        fs::write(repo.join(".gitignore"), b"build/\n*.tmp\n").unwrap();
        fs::write(repo.join("ep01.ass"), b"v1\n").unwrap();
        git.stage_files(&repo, &[".gitignore", "ep01.ass"]).unwrap();
        git.commit(&repo, "init", false).unwrap();

        fs::write(repo.join("ep01.ass"), b"v2\n").unwrap();
        fs::write(repo.join("sub/ep02.ass"), b"new\n").unwrap();
        fs::write(repo.join("build/out.mkv"), b"bin").unwrap();
        fs::write(repo.join("scratch.tmp"), b"tmp").unwrap();

        let map = ExplorerGitMap::query_folder(&repo).expect("git status map");
        assert_eq!(
            map.decoration_for(&repo.join("ep01.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Modified))
        );
        assert_eq!(
            map.decoration_for(&repo.join("sub/ep02.ass"), false),
            Some(RowGitDecoration::File(GitDecoration::Untracked))
        );
        assert_eq!(
            map.decoration_for(&repo.join("sub"), true),
            Some(RowGitDecoration::FolderDot(GitDecoration::Untracked))
        );
        assert_eq!(
            map.decoration_for(&repo.join("build"), true),
            Some(RowGitDecoration::Ignored)
        );
        assert_eq!(
            map.decoration_for(&repo.join("build/out.mkv"), false),
            Some(RowGitDecoration::Ignored)
        );
        assert_eq!(
            map.decoration_for(&repo.join("scratch.tmp"), false),
            Some(RowGitDecoration::Ignored)
        );

        let _ = fs::remove_dir_all(&repo);
    }

    #[gpui::test]
    fn pastes_run_in_the_background_one_after_another(cx: &mut gpui::TestAppContext) {
        use super::ExplorerClipboard;

        let dir = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-paste-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        for folder in ["a", "b", "c"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("a/ep01.mkv"), b"first").unwrap();
        fs::write(dir.join("b/ep01.mkv"), b"second").unwrap();

        let view = cx.update(|cx| {
            install_shell_globals(cx);
            let mut controller = ExplorerPanelController::new(
                Settings::with_defaults(MemoryStorage::default(), Defaults::default()),
                I18n::bundled(),
            );
            assert!(controller.open_project(&dir));
            for folder in ["a", "b"] {
                let row = controller.row_by_name(folder).unwrap();
                controller.model_mut().toggle(row);
            }
            cx.new(|cx| ExplorerPanelView::new(controller, WindowId(0), cx))
        });
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                let model = view.controller.model();
                let into = model.row_of(&dir.join("c"));
                let first = model.row_of(&dir.join("a/ep01.mkv")).unwrap();
                let second = model.row_of(&dir.join("b/ep01.mkv")).unwrap();
                view.controller.copy_row(first);
                view.paste(into, cx);
                view.controller.cut_row(second);
                view.paste(into, cx);
                view.duplicate(first, cx);
            });
        });
        assert!(!dir.join("c/ep01.mkv").exists());
        cx.run_until_parked();

        let read = |path: &str| fs::read(dir.join(path)).unwrap();
        assert_eq!(read("c/ep01.mkv"), b"first");
        assert_eq!(read("b/ep01.mkv"), b"second");
        assert_eq!(read("a/ep01 copy.mkv"), b"first");
        view.read_with(cx, |view, _| {
            let source = ExplorerClipboard::Cut(dir.join("b/ep01.mkv"));
            assert_eq!(view.controller.clipboard(), Some(&source));
        });

        let _ = fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn refresh_explorers_for_repository_clears_stale_badges_after_commit(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::Cell;
        use std::rc::Rc;

        use crate::git_status::{GitDecoration, RowGitDecoration};

        use super::{ExplorerPanels, refresh_explorers_for_repository};

        let base = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-repo-refresh-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = base.join("repo");
        let sub = repo.join("season1");
        let other_repo = base.join("other_repo");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&other_repo).unwrap();

        let mut git = hikari_vcs::GitEngine::new();
        git.set_trust(hikari_vcs::TrustMode::Trusted);
        if git.choose_git().is_err() {
            let _ = fs::remove_dir_all(&base);
            return;
        }
        for dir in [&repo, &other_repo] {
            git.init(dir, "main").unwrap();
            git.config_set_local(dir, "user.name", "Test").unwrap();
            git.config_set_local(dir, "user.email", "test@example.com")
                .unwrap();
        }
        fs::write(repo.join("ep01.ass"), b"v1\n").unwrap();
        fs::write(sub.join("ep02.ass"), b"v1\n").unwrap();
        git.stage_files(&repo, &["ep01.ass", "season1/ep02.ass"])
            .unwrap();
        git.commit(&repo, "init", false).unwrap();

        fs::write(other_repo.join("other.ass"), b"v1\n").unwrap();
        git.stage_files(&other_repo, &["other.ass"]).unwrap();
        git.commit(&other_repo, "init", false).unwrap();

        fs::write(repo.join("ep01.ass"), b"v2\n").unwrap();
        fs::write(sub.join("ep02.ass"), b"v2\n").unwrap();
        fs::write(other_repo.join("other.ass"), b"v2\n").unwrap();

        #[cfg(unix)]
        let linked_repo = {
            let link = base.join("repo-link");
            std::os::unix::fs::symlink(&repo, &link).unwrap();
            link
        };

        let make_view = |folder: &std::path::Path, window: WindowId, cx: &mut gpui::App| {
            let mut controller = ExplorerPanelController::new(
                Settings::with_defaults(MemoryStorage::default(), Defaults::default()),
                I18n::bundled(),
            );
            assert!(controller.open_project(folder));
            let view = cx.new(|cx| ExplorerPanelView::new(controller, window, cx));
            cx.default_global::<ExplorerPanels>()
                .0
                .insert(window, view.downgrade());
            view
        };

        let root_notifies = Rc::new(Cell::new(0usize));
        let (root_view, sub_view, other_view, linked_view) = cx.update(|cx| {
            install_shell_globals(cx);
            let root_view = make_view(&repo, WindowId(0), cx);
            let sub_view = make_view(&sub, WindowId(1), cx);
            let other_view = make_view(&other_repo, WindowId(2), cx);
            #[cfg(unix)]
            let linked_view = Some(make_view(&linked_repo, WindowId(3), cx));
            #[cfg(not(unix))]
            let linked_view: Option<gpui::Entity<ExplorerPanelView>> = None;

            let counter = root_notifies.clone();
            cx.observe(&root_view, move |_, _| counter.set(counter.get() + 1))
                .detach();
            (root_view, sub_view, other_view, linked_view)
        });
        cx.run_until_parked();

        cx.update(|cx| {
            let root_status = root_view.read(cx).git_status();
            assert_eq!(
                root_status.decoration_for(&repo.join("ep01.ass"), false),
                Some(RowGitDecoration::File(GitDecoration::Modified))
            );
            assert_eq!(
                root_status.decoration_for(&sub, true),
                Some(RowGitDecoration::FolderDot(GitDecoration::Modified))
            );
            assert_eq!(
                sub_view
                    .read(cx)
                    .git_status()
                    .decoration_for(&sub.join("ep02.ass"), false),
                Some(RowGitDecoration::File(GitDecoration::Modified))
            );
            assert_eq!(
                other_view
                    .read(cx)
                    .git_status()
                    .decoration_for(&other_repo.join("other.ass"), false),
                Some(RowGitDecoration::File(GitDecoration::Modified))
            );
            if let Some(view) = &linked_view {
                assert_eq!(
                    view.read(cx).git_status().decoration_for(
                        &view.read(cx).controller().model().folder().join("ep01.ass"),
                        false
                    ),
                    Some(RowGitDecoration::File(GitDecoration::Modified))
                );
            }
        });

        git.stage_files(&repo, &["ep01.ass", "season1/ep02.ass"])
            .unwrap();
        git.commit(&repo, "commit changes", false).unwrap();
        git.stage_files(&other_repo, &["other.ass"]).unwrap();
        git.commit(&other_repo, "commit other", false).unwrap();

        let notifies_before = root_notifies.get();
        cx.update(|cx| refresh_explorers_for_repository(&repo, cx));
        cx.run_until_parked();

        cx.update(|cx| {
            assert!(root_notifies.get() > notifies_before);
            assert!(root_view.read(cx).git_status().is_empty());
            assert_eq!(
                root_view
                    .read(cx)
                    .git_status()
                    .decoration_for(&repo.join("ep01.ass"), false),
                None
            );
            assert_eq!(
                root_view.read(cx).git_status().decoration_for(&sub, true),
                None
            );
            assert!(sub_view.read(cx).git_status().is_empty());
            assert_eq!(
                sub_view
                    .read(cx)
                    .git_status()
                    .decoration_for(&sub.join("ep02.ass"), false),
                None
            );
            if let Some(view) = &linked_view {
                assert!(view.read(cx).git_status().is_empty());
            }
            assert_eq!(
                other_view
                    .read(cx)
                    .git_status()
                    .decoration_for(&other_repo.join("other.ass"), false),
                Some(RowGitDecoration::File(GitDecoration::Modified))
            );
        });

        fs::write(repo.join("ep01.ass"), b"v3\n").unwrap();
        cx.update(|cx| refresh_explorers_for_repository(&sub, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                root_view
                    .read(cx)
                    .git_status()
                    .decoration_for(&repo.join("ep01.ass"), false),
                Some(RowGitDecoration::File(GitDecoration::Modified))
            );
        });

        cx.update(|cx| refresh_explorers_for_repository(&other_repo, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(other_view.read(cx).git_status().is_empty());
        });

        let _ = fs::remove_dir_all(&base);
    }
}
