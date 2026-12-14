use std::collections::BTreeMap;
use std::io::Read as _;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, px, size,
};
use hikari_dock::DockPlacement;
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{MemoryStorage, Settings, WindowId as SettingsWindowId, ids};
use hikari_shell::{
    EmptyStateView, I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    PanelDescriptor, SettingsChanged, SettingsHandle, colour_to_rgba, panel_padding_px,
};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_workspace::explorer::{FileKind, classify, opens_as_media};
use hikari_workspace::explorer_model::{
    ExplorerModel, ExplorerOpError, ExplorerRow, ExplorerRowKind, NameProblem, TrashHandler,
};
use hikari_workspace::{PROJECT_FOLDER, Workspace};

pub const EXPLORER_PANEL_NAME: &str = "explorer";
pub const EXPLORER_TOGGLE_COMMAND: &str = "GLOBAL_SHOW_EXPLORER";
pub const EXPLORER_MIN_WIDTH_PX: f32 = 180.0;
pub const EXPLORER_DEFAULT_WIDTH_PX: f32 = 240.0;

/// Returns the static Fluent-keyed dock descriptor for the workspace Explorer panel.
pub fn explorer_panel_descriptor() -> PanelDescriptor {
    PanelDescriptor {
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
        raw.replace('\\', "/")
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
    Escape,
    Backspace,
    F2,
    Delete,
    Char(char),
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

/// Active inline rename or new-subtitle-file edit inside the Explorer panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExplorerInlineEditKind {
    Rename { target: PathBuf },
    NewFile { folder: PathBuf },
}

/// State of an inline text field in the Explorer panel (F2 rename or New subtitle file).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerInlineEdit {
    pub kind: ExplorerInlineEditKind,
    pub text: String,
    pub selection: Range<usize>,
    pub cursor: usize,
    pub problem: Option<String>,
}

impl ExplorerInlineEdit {
    fn new(kind: ExplorerInlineEditKind, text: String, select_end: usize) -> Self {
        let end = select_end.min(text.len());
        Self {
            kind,
            text,
            selection: 0..end,
            cursor: end,
            problem: None,
        }
    }

    pub fn selected_text(&self) -> &str {
        self.text.get(self.selection.clone()).unwrap_or("")
    }

    fn insert_char(&mut self, ch: char) {
        if !self.selection.is_empty() {
            let start = self.selection.start;
            self.text.replace_range(self.selection.clone(), "");
            self.cursor = start;
            self.selection = start..start;
        }
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
        self.selection = self.cursor..self.cursor;
    }

    fn backspace(&mut self) {
        if !self.selection.is_empty() {
            let start = self.selection.start;
            self.text.replace_range(self.selection.clone(), "");
            self.cursor = start;
            self.selection = start..start;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let prev = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        self.selection = prev..prev;
    }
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

fn rename_selection_end(name: &str, is_folder: bool) -> usize {
    if is_folder {
        return name.len();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => dot,
        _ => name.len(),
    }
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
    video: ExplorerVideoState,
    settings_dialog_open: bool,
    settings_project_tab: bool,
    revealed_paths: Vec<String>,
    clipboard_text: Option<String>,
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
            video: ExplorerVideoState::default(),
            settings_dialog_open: false,
            settings_project_tab: false,
            revealed_paths: Vec::new(),
            clipboard_text: None,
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
        self.model.set_folder(folder);
        self.dock_open = true;
        true
    }

    /// Closes the current project, clearing Explorer rows and closing the dock.
    pub fn close_project(&mut self) {
        self.inline_edit = None;
        self.trash_prompt = None;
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
        let is_file = !matches!(
            entry.kind,
            ExplorerRowKind::Folder | ExplorerRowKind::ProjectSettings
        );
        let is_project_settings = entry.kind == ExplorerRowKind::ProjectSettings;
        vec![
            ExplorerMenuItem::action(
                "explorerMenuOpenNewTab",
                self.i18n.get("explorer-open-in-a-new-tab").into_owned(),
                entry.kind == ExplorerRowKind::Subtitles,
            ),
            ExplorerMenuItem::action(
                "explorerMenuOpenHere",
                self.i18n.get("explorer-open-in-this-tab").into_owned(),
                is_file,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuShowInFolder",
                self.i18n.get("explorer-show-in-folder").into_owned(),
                !is_project_settings,
            ),
            ExplorerMenuItem::action(
                "explorerMenuCopyPath",
                self.i18n.get("explorer-copy-path").into_owned(),
                !is_project_settings,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuNewFile",
                self.i18n
                    .get("explorer-new-subtitle-file-here")
                    .into_owned(),
                !is_project_settings,
            ),
            ExplorerMenuItem::action(
                "explorerMenuRename",
                self.i18n.get("explorer-rename").into_owned(),
                !is_project_settings,
            ),
            ExplorerMenuItem::separator(),
            ExplorerMenuItem::action(
                "explorerMenuTrash",
                self.i18n
                    .get("explorer-move-to-the-trash-fc3ba86b")
                    .into_owned(),
                !is_project_settings,
            ),
        ]
    }

    /// Returns the Explorer panel options menu items in exact display order.
    pub fn panel_options_menu(&self) -> Vec<ExplorerMenuItem> {
        vec![
            ExplorerMenuItem::action(
                "panelOptions_explorerNewFile",
                self.i18n.get("explorer-new-subtitle-file").into_owned(),
                !self.model.folder().as_os_str().is_empty(),
            ),
            ExplorerMenuItem::action(
                "panelOptions_explorerRefresh",
                self.i18n.get("explorer-refresh").into_owned(),
                !self.model.folder().as_os_str().is_empty(),
            ),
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
            ExplorerMenuItem::separator(),
        ]
    }

    /// Executes a row context-menu action on `row`.
    pub fn trigger_row_menu_action(&mut self, row: usize, action_id: &str) -> ExplorerOpenOutcome {
        let Some(entry) = self.model.row_at(row).cloned() else {
            return ExplorerOpenOutcome::None;
        };
        match action_id {
            "explorerMenuOpenNewTab" => self.open_in_tab(&entry.path),
            "explorerMenuOpenHere" => self.open_in_this_tab(&entry.path),
            "explorerMenuShowInFolder" => {
                self.revealed_paths.push(to_native_path(&entry.path));
                ExplorerOpenOutcome::None
            }
            "explorerMenuCopyPath" => {
                self.clipboard_text = Some(to_native_path(&entry.path));
                ExplorerOpenOutcome::None
            }
            "explorerMenuNewFile" => {
                self.begin_new_subtitle_file(Some(row));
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

    /// Executes a panel options menu action or header toggle.
    pub fn trigger_panel_menu_action(&mut self, action_id: &str) {
        match action_id {
            "panelOptions_explorerNewFile" => {
                self.begin_new_subtitle_file(self.model.current_row());
            }
            "panelOptions_explorerRefresh" => self.model.refresh(),
            "panelOptions_explorerAllFiles" => self.toggle_all_files(),
            "panelOptions_explorerGroupByName" => self.toggle_group_by_name(),
            _ => {}
        }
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
        let select_end = rename_selection_end(&entry.name, entry.kind == ExplorerRowKind::Folder);
        let edit = ExplorerInlineEdit::new(
            ExplorerInlineEditKind::Rename { target: entry.path },
            entry.name,
            select_end,
        );
        self.inline_edit = Some(edit);
        self.focus = ExplorerFocusTarget::ExplorerInlineField;
        self.revalidate_inline_edit();
        true
    }

    /// Starts inline new-subtitle-file creation inside the folder associated with `row`.
    pub fn begin_new_subtitle_file(&mut self, row: Option<usize>) -> bool {
        if self.model.folder().as_os_str().is_empty() {
            return false;
        }
        let folder = self.model.folder_at(row);
        let default_name = self.i18n.get("explorer-untitled").into_owned();
        let len = default_name.len();
        self.inline_edit = Some(ExplorerInlineEdit::new(
            ExplorerInlineEditKind::NewFile { folder },
            default_name,
            len,
        ));
        self.focus = ExplorerFocusTarget::ExplorerInlineField;
        self.revalidate_inline_edit();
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
        self.model.move_to_trash(&prompt.path)?;
        Ok(true)
    }

    /// Types `text` into the currently focused inline edit field.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            let _ = self.handle_key(ExplorerKey::Char(ch));
        }
    }

    /// Dispatches a keyboard event according to the active focus target.
    pub fn handle_key(&mut self, key: ExplorerKey) -> ExplorerOpenOutcome {
        if self.inline_edit.is_some() {
            return self.handle_inline_key(key);
        }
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
            ExplorerKey::Escape | ExplorerKey::Backspace | ExplorerKey::Char(_) => {
                ExplorerOpenOutcome::None
            }
        }
    }

    fn handle_inline_key(&mut self, key: ExplorerKey) -> ExplorerOpenOutcome {
        match key {
            ExplorerKey::Escape => {
                self.inline_edit = None;
                self.focus = ExplorerFocusTarget::ExplorerList;
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Backspace => {
                if let Some(edit) = &mut self.inline_edit {
                    edit.backspace();
                }
                self.revalidate_inline_edit();
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Char(ch) => {
                if let Some(edit) = &mut self.inline_edit {
                    edit.insert_char(ch);
                }
                self.revalidate_inline_edit();
                ExplorerOpenOutcome::None
            }
            ExplorerKey::Enter => self.commit_inline_edit(),
            _ => ExplorerOpenOutcome::None,
        }
    }

    fn effective_new_file_name(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.ends_with(".ass") || lower.ends_with(".ssa") || lower.ends_with(".srt") {
            trimmed.to_owned()
        } else {
            format!("{trimmed}.ass")
        }
    }

    fn revalidate_inline_edit(&mut self) {
        let Some(edit) = self.inline_edit.as_ref() else {
            return;
        };
        let (folder, candidate, renaming) = match &edit.kind {
            ExplorerInlineEditKind::Rename { target } => {
                let folder = target
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.model.folder().to_path_buf());
                (folder, edit.text.trim().to_owned(), Some(target.as_path()))
            }
            ExplorerInlineEditKind::NewFile { folder } => (
                folder.clone(),
                Self::effective_new_file_name(&edit.text),
                None,
            ),
        };
        let problem = self
            .model
            .name_problem(&folder, &candidate, renaming)
            .map(|p| format_name_problem(&self.i18n, &candidate, &p));
        if let Some(edit_mut) = self.inline_edit.as_mut() {
            edit_mut.problem = problem;
        }
    }

    fn commit_inline_edit(&mut self) -> ExplorerOpenOutcome {
        self.revalidate_inline_edit();
        let Some(edit) = self.inline_edit.as_ref() else {
            return ExplorerOpenOutcome::None;
        };
        if edit.problem.is_some() {
            return ExplorerOpenOutcome::None;
        }
        let kind = edit.kind.clone();
        let text = edit.text.clone();
        match kind {
            ExplorerInlineEditKind::Rename { target } => {
                if self.model.rename(&target, text.trim()).is_ok() {
                    self.inline_edit = None;
                    self.focus = ExplorerFocusTarget::ExplorerList;
                } else {
                    let mut args = FluentArgs::new();
                    args.set("arg1", text.trim());
                    if let Some(edit_mut) = self.inline_edit.as_mut() {
                        edit_mut.problem =
                            Some(self.i18n.format("explorer-couldn-t-rename", &args));
                    }
                }
                ExplorerOpenOutcome::None
            }
            ExplorerInlineEditKind::NewFile { folder } => {
                let filename = Self::effective_new_file_name(&text);
                match self.model.new_subtitle_file(&folder, &filename) {
                    Ok(created) => {
                        self.inline_edit = None;
                        self.focus = ExplorerFocusTarget::ExplorerList;
                        self.open_in_tab(&created)
                    }
                    Err(_) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", filename.as_str());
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

/// GPUI L3 view rendering [`ExplorerPanelController`] with focus tracking and keyboard navigation.
pub struct ExplorerPanelView {
    controller: ExplorerPanelController,
    focus_handle: FocusHandle,
    theme: BuiltinTheme,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
}

impl ExplorerPanelView {
    pub fn new(
        mut controller: ExplorerPanelController,
        theme: BuiltinTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        let _settings_sub =
            cx.try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|settings| {
                    let initial = settings
                        .read(cx)
                        .list(ids::EXPLORER_EXCLUDE, SettingsWindowId(0));
                    controller.sync_excludes_from_settings(initial);
                    cx.subscribe(&settings, |this, settings, event: &SettingsChanged, cx| {
                        if event.full_reload || event.changed_ids.contains(&ids::EXPLORER_EXCLUDE) {
                            let excludes = settings
                                .read(cx)
                                .list(ids::EXPLORER_EXCLUDE, SettingsWindowId(0));
                            this.controller.sync_excludes_from_settings(excludes);
                            cx.notify();
                        }
                    })
                });
        Self {
            controller,
            focus_handle: cx.focus_handle(),
            theme,
            _i18n_sub,
            _settings_sub,
        }
    }

    pub fn controller(&self) -> &ExplorerPanelController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut ExplorerPanelController {
        &mut self.controller
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = match event.keystroke.key.as_str() {
            "left" => Some(ExplorerKey::Left),
            "right" => Some(ExplorerKey::Right),
            "up" => Some(ExplorerKey::Up),
            "down" => Some(ExplorerKey::Down),
            "enter" => Some(ExplorerKey::Enter),
            "escape" => Some(ExplorerKey::Escape),
            "backspace" => Some(ExplorerKey::Backspace),
            "f2" => Some(ExplorerKey::F2),
            "delete" => Some(ExplorerKey::Delete),
            _ => event
                .keystroke
                .key_char
                .as_deref()
                .and_then(|s| s.chars().next())
                .map(ExplorerKey::Char),
        };
        if let Some(k) = key {
            self.controller.set_focus(ExplorerFocusTarget::ExplorerList);
            let _ = self.controller.handle_key(k);
            cx.notify();
        }
    }
}

impl Focusable for ExplorerPanelView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ExplorerPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let roles = builtin_resolved(self.theme, &ThemePicks::default()).roles;
        let bg = colour_to_rgba(roles.panel());
        let fg = colour_to_rgba(roles.text());
        let border = colour_to_rgba(roles.line());
        let selected_bg = colour_to_rgba(roles.accent());
        let selected_fg = colour_to_rgba(roles.on_accent());
        let header_title =
            SharedString::from(self.controller.i18n().get("explorer-explorer").into_owned());
        let mut root = div()
            .id("explorer-panel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .p(panel_padding_px())
            .bg(bg)
            .text_color(fg)
            .text_align_for(dir)
            .border_color(border);
        root = if dir.is_rtl() {
            root.border_l_1()
        } else {
            root.border_r_1()
        };
        root = root.child(
            div()
                .pb_1()
                .border_b_1()
                .border_color(border)
                .child(header_title),
        );

        if self.controller.is_empty_state() {
            let empty_msg = SharedString::from(
                self.controller
                    .i18n()
                    .get("explorer-open-a-folder-as-a")
                    .into_owned(),
            );
            root = root.child(
                div()
                    .flex_1()
                    .child(EmptyStateView::new(empty_msg).with_icon("explorer")),
            );
        } else {
            let mut list = div()
                .id("explorer-list")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll();
            let current = self.controller.model().current_row();
            for (idx, row) in self.controller.model().rows().iter().enumerate() {
                let indent = px((row.depth as f32) * 14.0 + 8.0);
                let label = if row.kind == ExplorerRowKind::ProjectSettings {
                    SharedString::from(
                        self.controller
                            .i18n()
                            .get("explorer-project-settings")
                            .into_owned(),
                    )
                } else {
                    SharedString::from(row.name.clone())
                };
                let mut item = div().pl(indent).pr_2().py_1().child(label);
                if current == Some(idx) {
                    item = item.bg(selected_bg).text_color(selected_fg);
                }
                list = list.child(item);
            }
            root = root.child(list);
        }

        if let Some(edit) = self.controller.inline_edit() {
            let mut banner = div().px_2().py_1().border_t_1().border_color(border);
            banner = banner.child(SharedString::from(edit.text.clone()));
            if let Some(problem) = &edit.problem {
                banner = banner.child(SharedString::from(problem.clone()));
            }
            root = root.child(banner);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui::AppContext as _;
    use hikari_i18n::I18n;
    use hikari_settings::{Defaults, MemoryStorage, SettingValue, Settings, ids};
    use hikari_shell::{SettingsEntity, SettingsHandle, install_shell_globals};
    use hikari_theme::BuiltinTheme;

    use super::{ExplorerPanelController, ExplorerPanelView};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn explorer_view_updates_excludes_live_from_settings_entity() {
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

                let mut controller = ExplorerPanelController::new(
                    Settings::with_defaults(MemoryStorage::default(), Defaults::default()),
                    I18n::bundled(),
                );
                assert!(controller.open_project(&folder));
                let view = cx.new(|cx| ExplorerPanelView::new(controller, BuiltinTheme::Dark, cx));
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
            });
            Ok(())
        });
        let _ = fs::remove_dir_all(&dir);
        res.expect("headless explorer live exclude sync");
    }
}
