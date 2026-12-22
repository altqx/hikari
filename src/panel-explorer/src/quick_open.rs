use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Escape, InputEvent, InputState, MoveDown, MoveUp};
use hikari_ass::load_ass;
use hikari_document::{DocumentSession, SharedLine, SubtitleDocument};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{MemoryStorage, Settings, ids};
use hikari_shell::controls::{TextField, replace_open};
use hikari_shell::keymap_data::HOTKEY_ACTIONS;
use hikari_shell::{
    HotkeyWindow, I18nHandle, Keymap, KeymapHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, MenuItem, active_theme, colour_to_rgba, default_menu_bar,
    hotkey_label, parse_mnemonic, type_role_size, widgets::icon,
};
use hikari_subtitle::{LineId, Record};
use hikari_workspace::explorer_model::ExplorerModel;
use hikari_workspace::quick_pick::{
    QuickPickItem, QuickPickMatchField, QuickPickModel, QuickPickRow,
};

/// Active search mode in Quick Open determined by the input prefix.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QuickOpenMode {
    #[default]
    Files,
    Commands,
    GoToLine,
    GoToTimeOrFrame,
    Styles,
    View,
    Help,
}

/// Shortcut triggers that open or switch Quick Open modes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickOpenShortcut {
    QuickOpen,
    CommandPalette,
}

/// Keyboard input handled by [`QuickOpenController::handle_key`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuickOpenKey {
    Up,
    Down,
    Enter,
    Escape,
}

/// Action emitted when an item is accepted in Quick Open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuickOpenOutcome {
    None,
    Closed,
    PrefixInserted(String),
    ExecutedCommand(String),
    OpenedFile(PathBuf),
    SelectedLine { row: usize, line_id: LineId },
    AppliedStyle(String),
    TriggeredView(String),
}

/// Metadata for a command listed in the `>` Command Palette.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickOpenCommand {
    pub id: String,
    pub label: String,
    pub menu_path: String,
    pub shortcut: String,
}

/// Active document state inspected by `:`, `@`, and `#` Quick Open modes.
pub struct QuickOpenTabDocument {
    pub session: DocumentSession,
    pub active_line: Option<LineId>,
    pub selected_lines: BTreeSet<LineId>,
    pub has_video: bool,
    pub fps: Option<f64>,
}

impl QuickOpenTabDocument {
    pub fn from_ass_bytes(bytes: &[u8]) -> Self {
        let session = DocumentSession::from_loaded(load_ass(bytes));
        Self::from_session(session)
    }

    pub fn from_document(doc: SubtitleDocument) -> Self {
        Self::from_session(DocumentSession::new(doc, false))
    }

    fn from_session(session: DocumentSession) -> Self {
        let first_id = session.document().lines().next().map(|l| l.id);
        let mut selected_lines = BTreeSet::new();
        if let Some(id) = first_id {
            selected_lines.insert(id);
        }
        Self {
            session,
            active_line: first_id,
            selected_lines,
            has_video: false,
            fps: None,
        }
    }

    pub fn set_selection(&mut self, ids: impl IntoIterator<Item = LineId>) {
        self.selected_lines = ids.into_iter().collect();
        if self.selected_lines.is_empty() {
            self.active_line = None;
        } else if self
            .active_line
            .is_none_or(|a| !self.selected_lines.contains(&a))
        {
            self.active_line = self.selected_lines.iter().next().copied();
        }
    }

    pub fn active_row_one_based(&self) -> Option<usize> {
        let active = self.active_line?;
        self.session.document().row(active).map(|zero| zero + 1)
    }
}

/// Parsed `@` query: either a frame index or a timestamp in milliseconds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParsedTimeOrFrame {
    Frame(i64),
    TimeMs(i64),
}

/// Parses a Quick Open `@` time (`M:SS`, `M:SS.ss`, `H:MM:SS.ss`) or integer frame number.
pub fn parse_time_or_frame(raw: &str) -> Option<ParsedTimeOrFrame> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return text.parse::<i64>().ok().map(ParsedTimeOrFrame::Frame);
    }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let (hours, minutes, sec_part) = if parts.len() == 2 {
        (0i64, parts[0].parse::<i64>().ok()?, parts[1])
    } else {
        (
            parts[0].parse::<i64>().ok()?,
            parts[1].parse::<i64>().ok()?,
            parts[2],
        )
    };
    if hours < 0 || !(0..60).contains(&minutes) {
        return None;
    }
    let (sec_str, frac_ms) = match sec_part.split_once('.') {
        Some((s, frac)) => {
            if frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let padded = format!("{frac:0<3}");
            let ms = padded.get(..3)?.parse::<i64>().ok()?;
            (s, ms)
        }
        None => (sec_part, 0i64),
    };
    if sec_str.is_empty() || !sec_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let seconds = sec_str.parse::<i64>().ok()?;
    if !(0..60).contains(&seconds) {
        return None;
    }
    let total_secs = hours
        .checked_mul(3600)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)?;
    let total_ms = total_secs.checked_mul(1000)?.checked_add(frac_ms)?;
    Some(ParsedTimeOrFrame::TimeMs(total_ms))
}

fn format_ms_compact(ms: i64) -> String {
    let total_secs = ms / 1000;
    let rem_ms = ms % 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{:02}", rem_ms / 10)
    } else if rem_ms > 0 {
        format!("{mins}:{secs:02}.{:02}", rem_ms / 10)
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn collect_menu_paths(
    items: &[MenuItem],
    prefix: &[String],
    i18n: &I18n,
    out: &mut BTreeMap<String, (String, String)>,
) {
    for item in items {
        match item {
            MenuItem::Command {
                command_id,
                label_ftl,
                ..
            } => {
                let label = parse_mnemonic(&i18n.get(label_ftl)).text.into_owned();
                let path = prefix.join(" › ");
                out.entry(command_id.to_string()).or_insert((label, path));
            }
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                let mut next = prefix.to_vec();
                next.push(parse_mnemonic(&i18n.get(label_ftl)).text.into_owned());
                collect_menu_paths(items, &next, i18n, out);
            }
            MenuItem::Literal(_)
            | MenuItem::Separator
            | MenuItem::LabelOnly { .. }
            | MenuItem::Heading { .. }
            | MenuItem::View(_) => {}
        }
    }
}

fn build_command_catalog(i18n: &I18n, keymap: &Keymap) -> Vec<QuickOpenCommand> {
    let menu = default_menu_bar();
    let mut menu_info: BTreeMap<String, (String, String)> = BTreeMap::new();
    for top in &menu.menus {
        let top_label = parse_mnemonic(&i18n.get(&top.label_ftl)).text.into_owned();
        collect_menu_paths(&top.items, &[top_label], i18n, &mut menu_info);
    }

    let mut commands = Vec::with_capacity(HOTKEY_ACTIONS.len());
    for action in HOTKEY_ACTIONS {
        let (label, menu_path) = if let Some((m_label, m_path)) = menu_info.get(action.symbol) {
            (m_label.clone(), m_path.clone())
        } else if let Some(h_label) = hotkey_label(action.id, i18n) {
            (parse_mnemonic(&h_label).text.into_owned(), String::new())
        } else {
            (action.symbol.to_owned(), String::new())
        };
        let shortcut = keymap
            .display_shortcut_for(action.symbol, Some(HotkeyWindow::Global))
            .unwrap_or_default();
        commands.push(QuickOpenCommand {
            id: action.symbol.to_owned(),
            label,
            menu_path,
            shortcut,
        });
    }
    commands
}

/// Controller driving Quick Open (`Ctrl+P`) and Command Palette (`Ctrl+Shift+P`)
/// over L0 [`QuickPickModel`] and [`ExplorerModel`].
pub struct QuickOpenController {
    model: QuickPickModel,
    settings: Settings<MemoryStorage>,
    i18n: I18n,
    commands: Vec<QuickOpenCommand>,
    explorer: ExplorerModel,
    recent_files: Vec<PathBuf>,
    open_files: Vec<PathBuf>,
    opened_tabs: Vec<PathBuf>,
    document: Option<QuickOpenTabDocument>,
    visible: bool,
    text: String,
    mode: QuickOpenMode,
    foot: String,
    empty_text: String,
    popup_bounds: (f32, f32, f32, f32),
}

impl QuickOpenController {
    pub fn new(settings: Settings<MemoryStorage>, i18n: I18n, keymap: &Keymap) -> Self {
        let commands = build_command_catalog(&i18n, keymap);
        Self {
            model: QuickPickModel::new(),
            settings,
            i18n,
            commands,
            explorer: ExplorerModel::new(),
            recent_files: Vec::new(),
            open_files: Vec::new(),
            opened_tabs: Vec::new(),
            document: None,
            visible: false,
            text: String::new(),
            mode: QuickOpenMode::Files,
            foot: String::new(),
            empty_text: String::new(),
            popup_bounds: (260.0, 48.0, 680.0, 380.0),
        }
    }

    pub fn model(&self) -> &QuickPickModel {
        &self.model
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

    pub fn set_language(&mut self, tag: &str, keymap: &Keymap) {
        self.i18n.set_language(tag);
        self.commands = build_command_catalog(&self.i18n, keymap);
        if self.visible {
            self.refresh_mode();
        }
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn mode(&self) -> QuickOpenMode {
        self.mode
    }

    pub fn foot(&self) -> &str {
        &self.foot
    }

    pub fn empty_text(&self) -> &str {
        &self.empty_text
    }

    pub fn document(&self) -> Option<&QuickOpenTabDocument> {
        self.document.as_ref()
    }

    pub fn document_mut(&mut self) -> Option<&mut QuickOpenTabDocument> {
        self.document.as_mut()
    }

    pub fn set_document(&mut self, doc: Option<QuickOpenTabDocument>) {
        self.document = doc;
        if self.visible {
            self.refresh_mode();
        }
    }

    pub fn open_project_folder(&mut self, folder: &Path) -> bool {
        if !folder.is_dir() {
            return false;
        }
        self.explorer.set_folder(folder);
        if self.visible {
            self.refresh_mode();
        }
        true
    }

    /// Files open in a tab, tagged "open" in the file list like Qt's `openTag`.
    pub fn set_open_files(&mut self, files: Vec<PathBuf>) {
        self.open_files = files;
    }

    pub fn set_recent_files(&mut self, files: Vec<PathBuf>) {
        self.recent_files = files;
        if self.visible {
            self.refresh_mode();
        }
    }

    pub fn opened_tabs(&self) -> &[PathBuf] {
        &self.opened_tabs
    }

    pub fn tab_of_file(&self, path: &Path) -> Option<usize> {
        self.opened_tabs.iter().position(|p| p == path)
    }

    /// Localized accessible name of the popup (`"Command palette"` vs `"Quick Open"`).
    pub fn accessible_name(&self) -> String {
        if self.mode == QuickOpenMode::Commands {
            self.i18n
                .get("quick-pick-command-palette-12614ee4")
                .into_owned()
        } else {
            self.i18n.get("quick-pick-quick-open-d69c898b").into_owned()
        }
    }

    /// Returns visible row labels (including group headings) from [`QuickPickModel`].
    pub fn labels(&self) -> Vec<String> {
        self.model
            .rows()
            .iter()
            .map(|row| match row {
                QuickPickRow::Heading { label, .. } => label.clone(),
                QuickPickRow::Item { item_index, .. } => {
                    self.model.items()[*item_index].label.clone()
                }
            })
            .collect()
    }

    /// Opens Quick Open (empty text) or Command Palette (`">"`), or toggles prefix while open.
    pub fn open(&mut self, shortcut: QuickOpenShortcut) {
        if self.visible {
            match shortcut {
                QuickOpenShortcut::CommandPalette => {
                    if !self.text.starts_with('>') {
                        self.text.insert(0, '>');
                    }
                }
                QuickOpenShortcut::QuickOpen => {
                    if let Some(rest) = self.text.strip_prefix('>') {
                        self.text = rest.to_owned();
                    }
                }
            }
        } else {
            self.visible = true;
            self.text = match shortcut {
                QuickOpenShortcut::QuickOpen => String::new(),
                QuickOpenShortcut::CommandPalette => ">".to_owned(),
            };
        }
        self.refresh_mode();
    }

    /// Makes list row `row` the current one, as hovering and clicking it does.
    pub fn set_current_row(&mut self, row: usize) {
        self.model.set_current(Some(row));
    }

    /// Closes Quick Open without accepting any item.
    pub fn close(&mut self) {
        self.visible = false;
    }

    /// Handles a mouse press at window coordinates `(x, y)`; presses outside popup bounds close it.
    pub fn press_at(&mut self, x: f32, y: f32) -> bool {
        if !self.visible {
            return false;
        }
        let (left, top, width, height) = self.popup_bounds;
        let inside = x >= left && x <= left + width && y >= top && y <= top + height;
        if !inside {
            self.close();
            return true;
        }
        false
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.refresh_mode();
    }

    /// Takes over an edit of the text field. Deleting part of a lone prefix (`"view "`) removes all of it.
    pub fn edit_text(&mut self, text: &str) {
        let (mode, rest) = Self::detect_mode(&self.text);
        let cuts_lone_prefix = mode != QuickOpenMode::Files
            && rest.is_empty()
            && text.len() < self.text.len()
            && self.text.starts_with(text);
        self.set_text(if cuts_lone_prefix { "" } else { text });
    }

    /// Processes a keystroke while Quick Open is closed or open.
    pub fn handle_key(&mut self, key: QuickOpenKey) -> QuickOpenOutcome {
        match key {
            QuickOpenKey::Escape if self.visible => {
                self.close();
                QuickOpenOutcome::Closed
            }
            QuickOpenKey::Down if self.visible => {
                self.model.move_by(1);
                QuickOpenOutcome::None
            }
            QuickOpenKey::Up if self.visible => {
                self.model.move_by(-1);
                QuickOpenOutcome::None
            }
            QuickOpenKey::Enter if self.visible => self.accept_current(),
            _ => QuickOpenOutcome::None,
        }
    }

    fn detect_mode(text: &str) -> (QuickOpenMode, &str) {
        if let Some(rest) = text.strip_prefix('>') {
            (QuickOpenMode::Commands, rest)
        } else if let Some(rest) = text.strip_prefix(':') {
            (QuickOpenMode::GoToLine, rest)
        } else if let Some(rest) = text.strip_prefix('@') {
            (QuickOpenMode::GoToTimeOrFrame, rest)
        } else if let Some(rest) = text.strip_prefix('#') {
            (QuickOpenMode::Styles, rest)
        } else if let Some(rest) = text.strip_prefix("view ") {
            (QuickOpenMode::View, rest)
        } else if let Some(rest) = text.strip_prefix('?') {
            (QuickOpenMode::Help, rest)
        } else {
            (QuickOpenMode::Files, text)
        }
    }

    fn refresh_mode(&mut self) {
        let text = self.text.clone();
        let (mode, query) = Self::detect_mode(&text);
        self.mode = mode;
        self.foot.clear();
        self.empty_text.clear();

        match mode {
            QuickOpenMode::Files => self.populate_files(query),
            QuickOpenMode::Commands => self.populate_commands(query),
            QuickOpenMode::GoToLine => self.populate_go_to_line(query),
            QuickOpenMode::GoToTimeOrFrame => self.populate_go_to_time_or_frame(query),
            QuickOpenMode::Styles => self.populate_styles(query),
            QuickOpenMode::View => self.populate_view(query),
            QuickOpenMode::Help => self.populate_help(query),
        }
    }

    fn populate_files(&mut self, query: &str) {
        self.model.set_filtering(true);
        self.model.set_keep_order(false);
        self.model
            .set_match_on(vec![QuickPickMatchField::Description]);
        let mut items = Vec::new();
        if !self.recent_files.is_empty() {
            items.push(QuickPickItem::separator(
                self.i18n.get("quick-pick-recently-opened").into_owned(),
            ));
            for path in &self.recent_files {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let parent = path.parent().map(home_short).unwrap_or_default();
                let mut item = QuickPickItem::new(path.to_string_lossy().into_owned(), name);
                item.description = parent;
                item.icon = "file-subtitles".to_owned();
                item.trailing = self.open_tag(path);
                items.push(item);
            }
        }
        let scanned = self.explorer.scan_files();
        if !scanned.is_empty() {
            items.push(QuickPickItem::separator(
                self.i18n.get("quick-pick-project-files").into_owned(),
            ));
            for file in scanned {
                let rel_dir = file
                    .relative
                    .rsplit_once('/')
                    .map(|(dir, _)| dir.to_owned())
                    .unwrap_or_default();
                let mut item =
                    QuickPickItem::new(file.path.to_string_lossy().into_owned(), file.name);
                item.description = rel_dir;
                item.icon = "file-other".to_owned();
                item.trailing = self.open_tag(&file.path);
                items.push(item);
            }
        }
        self.empty_text = self.i18n.get("quick-pick-no-matching-files").into_owned();
        if self.explorer.folder().as_os_str().is_empty() {
            self.foot = self.i18n.get("quick-pick-open-a-folder-as-a").into_owned();
        }
        self.model.set_items(items);
        self.model.set_filter(query);
    }

    fn open_tag(&self, path: &Path) -> String {
        if self.open_files.iter().any(|open| open == path) {
            self.i18n.get("quick-pick-open").into_owned()
        } else {
            String::new()
        }
    }

    fn populate_commands(&mut self, query: &str) {
        self.model.set_filtering(true);
        self.model.set_keep_order(false);
        self.model
            .set_match_on(vec![QuickPickMatchField::Description]);
        let recent_ids = self.settings.list(ids::RECENT_COMMANDS);
        let mut recent_seen = BTreeSet::new();
        let mut items = Vec::new();

        let mut recent_cmds = Vec::new();
        for rid in &recent_ids {
            if let Some(cmd) = self.commands.iter().find(|c| &c.id == rid)
                && recent_seen.insert(cmd.id.clone())
            {
                recent_cmds.push(cmd);
            }
        }
        if !recent_cmds.is_empty() {
            items.push(QuickPickItem::separator(
                self.i18n.get("quick-pick-recently-used").into_owned(),
            ));
            for (rank, cmd) in recent_cmds.iter().enumerate() {
                let mut item = QuickPickItem::new(&cmd.id, &cmd.label);
                item.description = cmd.menu_path.clone();
                item.shortcut = cmd.shortcut.clone();
                item.rank = Some(rank as i32);
                items.push(item);
            }
        }

        items.push(QuickPickItem::separator(
            self.i18n.get("quick-pick-all-commands").into_owned(),
        ));
        for (offset, cmd) in self.commands.iter().enumerate() {
            if recent_seen.contains(&cmd.id) {
                continue;
            }
            let mut item = QuickPickItem::new(&cmd.id, &cmd.label);
            item.description = cmd.menu_path.clone();
            item.shortcut = cmd.shortcut.clone();
            item.rank = Some((recent_cmds.len() + offset) as i32);
            items.push(item);
        }

        self.empty_text = self
            .i18n
            .get("quick-pick-no-matching-commands")
            .into_owned();
        self.model.set_items(items);
        self.model.set_filter(query);
    }

    fn populate_go_to_line(&mut self, query: &str) {
        self.model.set_filtering(false);
        self.model.set_keep_order(true);
        let Some(doc_state) = &self.document else {
            self.empty_text = self.i18n.get("quick-pick-not-available-here").into_owned();
            self.model.set_items(Vec::new());
            return;
        };
        let lines: Vec<&SharedLine> = doc_state.session.document().lines().collect();
        let count = lines.len();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut args = FluentArgs::new();
            args.set("arg1", count as i64);
            self.foot = self.i18n.format("quick-pick-type-a-line-number-1", &args);
            self.model.set_items(Vec::new());
            return;
        }
        let parsed = trimmed.parse::<usize>().ok();
        match parsed {
            Some(row) if row >= 1 && row <= count => {
                let line = lines[row - 1];
                let text = String::from_utf8_lossy(&line.text).into_owned();
                let mut item = QuickPickItem::new(format!("line:{row}"), row.to_string());
                item.description = text;
                self.model.set_items(vec![item]);
            }
            _ => {
                let mut args = FluentArgs::new();
                args.set("arg1", trimmed);
                args.set("count", count as i64);
                self.empty_text = self
                    .i18n
                    .format("quick-pick-not-a-line-this-document", &args);
                self.model.set_items(Vec::new());
            }
        }
    }

    fn populate_go_to_time_or_frame(&mut self, query: &str) {
        self.model.set_filtering(false);
        self.model.set_keep_order(true);
        let Some(doc_state) = &self.document else {
            self.empty_text = self.i18n.get("quick-pick-not-available-here").into_owned();
            self.model.set_items(Vec::new());
            return;
        };
        let trimmed = query.trim();
        if trimmed.is_empty() {
            self.foot = self.i18n.get("quick-pick-go-to-a-time-or").into_owned();
            self.model.set_items(Vec::new());
            return;
        }
        let Some(parsed) = parse_time_or_frame(trimmed) else {
            let mut args = FluentArgs::new();
            args.set("arg1", trimmed);
            self.empty_text = self.i18n.format("quick-pick-not-a-time-or-frame", &args);
            self.model.set_items(Vec::new());
            return;
        };
        let target_ms = match parsed {
            ParsedTimeOrFrame::Frame(frame) => {
                if !doc_state.has_video {
                    self.empty_text = self.i18n.get("quick-pick-frames-need-a-video").into_owned();
                    self.model.set_items(Vec::new());
                    return;
                }
                let fps = doc_state.fps.unwrap_or(24000.0 / 1001.0);
                ((frame as f64 / fps) * 1000.0).round() as i64
            }
            ParsedTimeOrFrame::TimeMs(ms) => ms,
        };

        let Some(target_us) = target_ms.checked_mul(1000) else {
            let mut args = FluentArgs::new();
            args.set("arg1", trimmed);
            self.empty_text = self.i18n.format("quick-pick-not-a-time-or-frame", &args);
            self.model.set_items(Vec::new());
            return;
        };
        let lines: Vec<&SharedLine> = doc_state.session.document().lines().collect();
        let found = lines
            .iter()
            .enumerate()
            .find(|(_, l)| {
                l.start.value.microseconds() <= target_us && target_us < l.end.value.microseconds()
            })
            .or_else(|| {
                lines
                    .iter()
                    .enumerate()
                    .find(|(_, l)| l.start.value.microseconds() >= target_us)
            });

        let formatted_time = format_ms_compact(target_ms);
        if let Some((idx, line)) = found {
            let mut args = FluentArgs::new();
            args.set("arg1", formatted_time.as_str());
            let label = self.i18n.format("quick-pick-select-the-line-at", &args);
            let mut item = QuickPickItem::new(format!("line:{}", idx + 1), label);
            item.description = String::from_utf8_lossy(&line.text).into_owned();
            self.model.set_items(vec![item]);
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", formatted_time.as_str());
            self.empty_text = self.i18n.format("quick-pick-no-line-shows-at-or", &args);
            self.model.set_items(Vec::new());
        }
    }

    fn populate_styles(&mut self, query: &str) {
        self.model.set_filtering(true);
        self.model.set_keep_order(false);
        self.model
            .set_match_on(vec![QuickPickMatchField::Description]);
        let Some(doc_state) = &self.document else {
            self.empty_text = self.i18n.get("quick-pick-not-available-here").into_owned();
            self.model.set_items(Vec::new());
            return;
        };
        let has_selection = !doc_state.selected_lines.is_empty();
        let needs_selection = self.i18n.get("quick-pick-needs-a-selection").into_owned();
        let mut items = Vec::new();
        for section in &doc_state.session.document().parts().sections {
            for record in section.records.iter() {
                if let Record::Style(style) = record {
                    let name = String::from_utf8_lossy(&style.name).trim().to_owned();
                    let font = style
                        .fields
                        .get(1)
                        .map(|f| String::from_utf8_lossy(f).trim().to_owned())
                        .unwrap_or_default();
                    let size = style
                        .fields
                        .get(2)
                        .map(|f| String::from_utf8_lossy(f).trim().to_owned())
                        .unwrap_or_default();
                    let mut item = QuickPickItem::new(format!("style:{name}"), name);
                    item.description = format!("{font} {size}").trim().to_owned();
                    if !has_selection {
                        item.disabled = needs_selection.clone();
                    }
                    items.push(item);
                }
            }
        }
        self.model.set_items(items);
        self.model.set_filter(query);
    }

    fn populate_view(&mut self, query: &str) {
        self.model.set_filtering(true);
        self.model.set_keep_order(true);
        self.model.set_match_on(Vec::new());
        let items = vec![
            QuickPickItem::separator(self.i18n.get("quick-pick-panels").into_owned()),
            QuickPickItem::new(
                "panel:explorer",
                self.i18n.get("explorer-explorer").into_owned(),
            ),
            QuickPickItem::separator(self.i18n.get("quick-pick-layouts").into_owned()),
        ];
        self.model.set_items(items);
        self.model.set_filter(query);
    }

    fn populate_help(&mut self, query: &str) {
        self.model.set_filtering(true);
        self.model.set_keep_order(true);
        self.model
            .set_match_on(vec![QuickPickMatchField::Description]);
        let entries: [(&str, &str, &str); 6] = [
            ("prefix:>", ">", "quick-pick-run-a-command"),
            ("prefix::", ":", "quick-pick-go-to-a-line-by"),
            ("prefix:@", "@", "quick-pick-go-to-a-time-or"),
            ("prefix:#", "#", "quick-pick-apply-a-style"),
            ("prefix:view ", "view", "quick-pick-show-a-panel-or-switch"),
            ("prefix:?", "?", "quick-pick-list-these-searches"),
        ];
        let items = entries
            .into_iter()
            .map(|(id, label, desc_ftl)| {
                let mut item = QuickPickItem::new(id, label);
                item.description = self.i18n.get(desc_ftl).into_owned();
                item
            })
            .collect();
        self.model.set_items(items);
        self.model.set_filter(query);
    }

    fn accept_current(&mut self) -> QuickOpenOutcome {
        let Some(item) = self.model.current_item().cloned() else {
            return QuickOpenOutcome::None;
        };
        if !item.disabled.is_empty() {
            return QuickOpenOutcome::None;
        }
        match self.mode {
            QuickOpenMode::Help => {
                if let Some(prefix) = item.id.strip_prefix("prefix:") {
                    self.text = prefix.to_owned();
                    self.refresh_mode();
                    return QuickOpenOutcome::PrefixInserted(self.text.clone());
                }
                QuickOpenOutcome::None
            }
            QuickOpenMode::Commands => {
                self.close();
                if item.id == "GLOBAL_CLEAR_COMMAND_HISTORY" {
                    let _ = self
                        .settings
                        .set(ids::RECENT_COMMANDS, Vec::<String>::new());
                } else {
                    let mut recent = self.settings.list(ids::RECENT_COMMANDS);
                    recent.retain(|r| r != &item.id);
                    recent.insert(0, item.id.clone());
                    let _ = self.settings.set(ids::RECENT_COMMANDS, recent);
                }
                QuickOpenOutcome::ExecutedCommand(item.id)
            }
            QuickOpenMode::Files => {
                self.close();
                let path = PathBuf::from(&item.id);
                if !self.opened_tabs.contains(&path) {
                    self.opened_tabs.push(path.clone());
                }
                QuickOpenOutcome::OpenedFile(path)
            }
            QuickOpenMode::GoToLine | QuickOpenMode::GoToTimeOrFrame => {
                let Some(row_str) = item.id.strip_prefix("line:") else {
                    return QuickOpenOutcome::None;
                };
                let Ok(row) = row_str.parse::<usize>() else {
                    return QuickOpenOutcome::None;
                };
                self.close();
                if let Some(doc_state) = self.document.as_mut() {
                    let line_id = doc_state
                        .session
                        .document()
                        .lines()
                        .nth(row.saturating_sub(1))
                        .map(|l| l.id);
                    if let Some(line_id) = line_id {
                        doc_state.set_selection([line_id]);
                        return QuickOpenOutcome::SelectedLine { row, line_id };
                    }
                }
                QuickOpenOutcome::Closed
            }
            QuickOpenMode::Styles => {
                let Some(style_name) = item.id.strip_prefix("style:") else {
                    return QuickOpenOutcome::None;
                };
                self.close();
                if let Some(doc_state) = self.document.as_mut() {
                    let selected = doc_state.selected_lines.clone();
                    let style_bytes = style_name.as_bytes().to_vec();
                    let mut doc = doc_state.session.document().clone();
                    doc.update_lines(|line| {
                        if selected.contains(&line.id) {
                            let mut next = (**line).clone();
                            next.style = style_bytes.clone();
                            Some(SharedLine::new(next))
                        } else {
                            None
                        }
                    });
                    doc_state.session = DocumentSession::new(doc, true);
                }
                QuickOpenOutcome::AppliedStyle(style_name.to_owned())
            }
            QuickOpenMode::View => {
                self.close();
                QuickOpenOutcome::TriggeredView(item.id)
            }
        }
    }
}

/// Qt's `QuickPick` popup hosting Quick Open and the Command Palette: 8 px under the title row,
/// centred, 360–600 px wide, closing when pressed outside. Accepted items are emitted for the window to run.
pub struct QuickOpenPopupView {
    controller: QuickOpenController,
    field: Entity<InputState>,
    return_focus: Option<FocusHandle>,
    top_inset: f32,
    _field_sub: Subscription,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<QuickOpenOutcome> for QuickOpenPopupView {}

const QUICK_PICK_HANG_FROM: f32 = 8.0;
const QUICK_PICK_VISIBLE_ROWS: usize = 12;

impl QuickOpenPopupView {
    pub fn new(
        controller: QuickOpenController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        let _field_sub = cx.subscribe_in(&field, window, Self::on_field);
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| {
                cx.subscribe(&i18n, |this, _, event: &LocaleChanged, cx| {
                    let keymap = cx
                        .try_global::<KeymapHandle>()
                        .map(|k| k.0.read(cx).keymap().clone())
                        .unwrap_or_else(Keymap::with_defaults);
                    this.controller.set_language(&event.language, &keymap);
                    cx.notify();
                })
            });
        Self {
            controller,
            field,
            return_focus: None,
            top_inset: 0.0,
            _field_sub,
            _i18n_sub,
        }
    }

    /// Hangs the pick 8 px below `inset` (the title row), as Qt's `QuickPick` hangs below the window's title bar.
    pub fn set_top_inset(&mut self, inset: f32) {
        self.top_inset = inset;
    }

    pub fn controller(&self) -> &QuickOpenController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut QuickOpenController {
        &mut self.controller
    }

    /// Opens (or switches) the popup, types `typed` into it and takes keyboard focus.
    pub fn show(
        &mut self,
        shortcut: QuickOpenShortcut,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.controller.visible() {
            replace_open(&cx.entity(), Self::cancel, window, cx);
            self.return_focus = window.focused(cx);
        }
        self.controller.open(shortcut);
        let text = format!("{}{typed}", self.controller.text());
        self.controller.set_text(text);
        self.show_text(window, cx);
        cx.notify();
    }

    fn on_field(
        &mut self,
        field: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let typed = field.read(cx).value().to_string();
                self.controller.edit_text(&typed);
                if self.controller.text() == typed {
                    self.show_placeholder(window, cx);
                } else {
                    self.show_text(window, cx);
                }
                cx.notify();
            }
            InputEvent::PressEnter {
                secondary: false, ..
            } => self.press(QuickOpenKey::Enter, window, cx),
            _ => {}
        }
    }

    fn show_placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let id = if self.controller.mode() == QuickOpenMode::Commands {
            "quick-pick-type-the-name-of-a"
        } else {
            "quick-pick-search-files-by-name-type"
        };
        let text = cx.global::<I18nHandle>().0.read(cx).get(id).into_owned();
        self.field
            .update(cx, |field, cx| field.set_placeholder(text, window, cx));
    }

    fn show_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.controller.text().to_owned();
        self.field.update(cx, |field, cx| {
            field.set_value(text, window, cx);
            field.focus(window, cx);
        });
        self.show_placeholder(window, cx);
    }

    fn press(&mut self, key: QuickOpenKey, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let outcome = self.controller.handle_key(key);
        if !self.controller.visible() {
            self.give_focus_back(window, cx);
        }
        match outcome {
            QuickOpenOutcome::None => {}
            QuickOpenOutcome::PrefixInserted(_) => self.show_text(window, cx),
            outcome => cx.emit(outcome),
        }
        cx.notify();
    }

    fn give_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.return_focus.take() {
            Some(focus) => window.focus(&focus, cx),
            None => window.blur(cx),
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controller.visible() {
            self.press(QuickOpenKey::Escape, window, cx);
        }
    }

    fn click_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.set_current_row(row);
        self.press(QuickOpenKey::Enter, window, cx);
    }
}

impl Focusable for QuickOpenPopupView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for QuickOpenPopupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.controller.visible() {
            return div().id("quick-open-backdrop");
        }
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let high_contrast = theme.theme_type.is_high_contrast();
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let raised = colour_to_rgba(roles.raised());
        let select = colour_to_rgba(roles.select());
        let window_width = f32::from(window.bounds().size.width);
        let width = (window_width - 48.0).clamp(360.0, 600.0);

        let model = self.controller.model();
        let current = model.current();
        let mut list = div()
            .id("quick-pick-list")
            .flex()
            .flex_col()
            .w_full()
            .max_h(px(QUICK_PICK_VISIBLE_ROWS as f32 * 24.0))
            .overflow_y_scroll();
        for (idx, row) in model.rows().iter().enumerate() {
            match row {
                QuickPickRow::Heading {
                    label,
                    first_heading,
                } => {
                    list = list.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(px(20.0))
                            .pl(px(6.0))
                            .when(!first_heading, |d| d.border_t_1().border_color(line))
                            .text_size(px(12.0))
                            .text_color(muted)
                            .child(SharedString::from(label.clone())),
                    );
                }
                QuickPickRow::Item { item_index, .. } => {
                    let item = &model.items()[*item_index];
                    let unavailable = !item.disabled.is_empty();
                    let end = [item.trailing.as_str(), item.shortcut.as_str()]
                        .into_iter()
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                        .join("   ");
                    let description = if unavailable {
                        item.disabled.clone()
                    } else {
                        item.description.clone()
                    };
                    let is_current = current == Some(idx);
                    let ink = if unavailable {
                        roles.disabled()
                    } else {
                        roles.text()
                    };
                    list = list.child(
                        div()
                            .id(("quick-pick-row", idx))
                            .flex()
                            .flex_row_for(dir)
                            .flex_none()
                            .items_center()
                            .h(px(24.0))
                            .pr(px(6.0))
                            .rounded(px(4.0))
                            .when(is_current, |d| d.bg(select))
                            .when(is_current && high_contrast, |d| {
                                d.border_1().border_color(colour_to_rgba(roles.accent()))
                            })
                            .when(!is_current, |d| d.hover(move |s| s.bg(raised)))
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(24.0))
                                    .when(!item.icon.is_empty(), |d| {
                                        d.children(icon(
                                            &item.icon,
                                            16.0,
                                            ink,
                                            roles.accent(),
                                            window,
                                            cx,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(width * 0.6))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(colour_to_rgba(ink))
                                    .child(SharedString::from(item.label.clone())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .mx(px(12.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(muted)
                                    .child(SharedString::from(description)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(muted)
                                    .child(SharedString::from(end)),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.click_row(idx, window, cx)
                            })),
                    );
                }
            }
        }

        let field = TextField::new("quick-pick-field", &self.field)
            .aria_label(self.controller.accessible_name())
            .height(28.0);

        let mut card = div()
            .id("quick-pick")
            .absolute()
            .top(px(self.top_inset + QUICK_PICK_HANG_FROM))
            .left(px(((window_width - width) / 2.0).round()))
            .w(px(width))
            .p(px(6.0))
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(line)
            .text_color(text)
            .text_size(type_role_size(13.0, cx))
            .line_height(gpui::relative(1.15))
            .when(!high_contrast, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0.0, 0.0, 0.0, 0.25),
                    offset: gpui::point(px(0.0), px(2.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(hikari_shell::covers_web_views())
            .child(field)
            .child(div().h(px(6.0)).flex_none())
            .child(list);
        if self.controller.model().count() == 0 && !self.controller.empty_text().is_empty() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .pl(px(6.0))
                    .text_color(muted)
                    .child(SharedString::from(self.controller.empty_text().to_owned())),
            );
        }
        if !self.controller.foot().is_empty() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .pl(px(6.0))
                    .border_t_1()
                    .border_color(line)
                    .text_size(px(12.0))
                    .text_color(muted)
                    .child(SharedString::from(self.controller.foot().to_owned())),
            );
        }

        div()
            .id("quick-open-backdrop")
            .key_context("QuickOpen")
            .capture_action(
                cx.listener(|this, _: &MoveUp, window, cx| {
                    this.press(QuickOpenKey::Up, window, cx)
                }),
            )
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.press(QuickOpenKey::Down, window, cx)
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                this.press(QuickOpenKey::Escape, window, cx)
            }))
            .on_key_down(|event, _, cx| {
                if event.keystroke.key == "tab" {
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.controller.close();
                    this.give_focus_back(window, cx);
                    cx.notify();
                }),
            )
            .absolute()
            .inset_0()
            .child(card)
    }
}

fn home_short(folder: &Path) -> String {
    let text = folder.to_string_lossy().into_owned();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && text.starts_with(&home) => {
            format!("~{}", &text[home.len()..])
        }
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use gpui::{EntityInputHandler as _, TestAppContext, VisualTestContext};
    use hikari_shell::controls::{QuickPick, QuickPickOptions};
    use hikari_shell::{I18nEntity, ensure_theme_initialized, route_shell_keys};

    use super::*;

    struct Root {
        editor: FocusHandle,
        palette: Entity<QuickOpenPopupView>,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            route_shell_keys(div())
                .size_full()
                .child(div().track_focus(&self.editor).size_full())
                .child(self.palette.clone())
        }
    }

    #[gpui::test]
    fn the_palette_edits_its_text_and_gives_the_focus_back_before_a_command_runs(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            let controller = QuickOpenController::new(
                Settings::new(MemoryStorage::default()),
                I18n::bundled(),
                &Keymap::with_defaults(),
            );
            let editor = cx.focus_handle().tab_stop(true);
            window.focus(&editor, cx);
            Root {
                editor,
                palette: cx.new(|cx| QuickOpenPopupView::new(controller, window, cx)),
            }
        });
        let (editor, palette) =
            root.read_with(cx, |root, _| (root.editor.clone(), root.palette.clone()));
        let ran = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        cx.update(|window, cx| {
            let (ran, editor) = (ran.clone(), editor.clone());
            window
                .subscribe(
                    &palette,
                    cx,
                    move |_, outcome: &QuickOpenOutcome, window, _| {
                        ran.borrow_mut()
                            .push((outcome.clone(), editor.is_focused(window)));
                    },
                )
                .detach();
        });
        let show = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                palette.update(cx, |palette, cx| {
                    palette.show(QuickOpenShortcut::CommandPalette, "", window, cx)
                });
            });
            cx.run_until_parked();
        };

        show(cx);
        cx.simulate_input("un");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("do");
        let text = |cx: &mut VisualTestContext| {
            palette.read_with(cx, |palette, _| palette.controller().text().to_owned())
        };
        assert_eq!(text(cx), ">undo");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input(">about");
        assert_eq!(text(cx), ">about");

        let field = palette.read_with(cx, |palette, _| palette.field.clone());
        cx.simulate_keystrokes("ctrl-a backspace");
        field.update_in(cx, |field, window, cx| {
            field.replace_and_mark_text_in_range(None, "に", None, window, cx);
            field.replace_text_in_range(None, "日本", window, cx);
        });
        cx.run_until_parked();
        assert_eq!(text(cx), "日本");

        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("view ");
        cx.simulate_keystrokes("backspace");
        assert_eq!(text(cx), "");
        assert_eq!(
            field.read_with(cx, |field, _| field.value().to_string()),
            ""
        );

        let labels = |cx: &mut VisualTestContext| {
            palette.read_with(cx, |palette, _| {
                let items = palette.controller().model().items();
                items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()
            })
        };
        let set_language = |tag: &str, cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let i18n = cx.global::<I18nHandle>().0.clone();
                i18n.update(cx, |i18n, cx| i18n.set_language(tag, cx));
            });
            cx.run_until_parked();
        };
        cx.simulate_input(">about");
        let english = labels(cx);
        set_language("pl", cx);
        assert_eq!(
            palette.read_with(cx, |p, _| p.controller().i18n().language().to_owned()),
            "pl"
        );
        assert_ne!(labels(cx), english, "command names stay English");
        set_language("en", cx);
        assert_eq!(labels(cx), english);

        cx.simulate_keystrokes("escape");
        assert!(cx.update(|window, _| editor.is_focused(window)));

        show(cx);
        cx.simulate_input("undo");
        cx.simulate_keystrokes("down up enter");
        let first = palette.read_with(cx, |palette, _| {
            palette.controller().model().current_id().map(str::to_owned)
        });
        assert_eq!(
            *ran.borrow(),
            [
                (QuickOpenOutcome::Closed, true),
                (
                    QuickOpenOutcome::ExecutedCommand(first.expect("a match")),
                    true
                ),
            ]
        );

        show(cx);
        let other = cx.update(|window, cx| cx.new(|cx| QuickPick::new(window, cx)));
        cx.update(|window, cx| {
            other.update(cx, |pick, cx| {
                pick.show(QuickPickOptions::default(), "", window, cx);
            });
        });
        assert!(!palette.read_with(cx, |palette, _| palette.controller().visible()));
        show(cx);
        assert!(!other.read_with(cx, |pick, _| pick.is_open()));
        cx.simulate_keystrokes("escape");
        assert!(cx.update(|window, _| editor.is_focused(window)));
    }
}
