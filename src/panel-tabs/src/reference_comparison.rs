use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{
    Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
};
use hikari_ass::load_ass;
use hikari_document::{
    Command, DocumentId, DocumentSession, DocumentStore, Selection, SharedLine, StagedOpen,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::ComparisonSnapshot;
use hikari_settings::{MemoryStorage, SettingValue, Settings, ids};
use hikari_shell::{EmptyStateView, colour_to_rgba, panel_padding_px};
use hikari_subtitle::{LineId, LineVisibility};
use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};
use hikari_tools::reference_navigation::{LinkedMatch, Occurrence, seek_occurrences_for_documents};
use hikari_tools::subtitle_comparison::{
    ComparedDocument, MenuStyle, SubtitleComparison, common_styles, compare_by,
};
use hikari_workspace::{Workspace, parse_session};

use crate::tab_bar::read_bounded_bytes;

const MAX_REF_FILE_BYTES: u64 = 16 * 1024 * 1024;
const DEFAULT_ROW_HEIGHT: f32 = 24.0;

fn select_first_line(session: &mut DocumentSession) {
    let first = session.document().lines().next().map(|l| l.id);
    if let Some(first) = first {
        session.set_selection(Selection::single(first));
    }
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
}

fn read_bounded_string(path: &Path, limit: u64) -> Option<String> {
    let bytes = read_bounded_bytes(path, limit)?;
    String::from_utf8(bytes).ok()
}

/// Blends an overlay colour onto a base colour using premultiplied alpha-over compositing.
pub fn selection_over(base: Colour, overlay: Colour) -> Colour {
    let a = u32::from(overlay.a());
    let inv = 255u32.saturating_sub(a);
    let blend =
        |b: u8, o: u8| -> u8 { ((u32::from(o) * a + u32::from(b) * inv + 127) / 255) as u8 };
    Colour::from_rgb(
        blend(base.r(), overlay.r()),
        blend(base.g(), overlay.g()),
        blend(base.b(), overlay.b()),
    )
}

/// Returns the fixed 5-colour subtitle comparison palette for `theme`.
pub fn theme_comparison_colours(theme: BuiltinTheme) -> [Colour; 5] {
    builtin_resolved(theme, &ThemePicks::default())
        .content
        .grid
        .comparison
}

/// One style toggle entry inside the tab bar's Subtitle comparison submenu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComparisonStyleMenuItem {
    pub id: String,
    pub name: String,
    pub checked: bool,
}

/// State of the Subtitle comparison submenu opened from a tab context menu.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ComparisonMenuState {
    pub tab_menu_opened: bool,
    pub submenu_opened: bool,
    pub styles_menu_opened: bool,
    pub tab_index: Option<usize>,
    pub shown: bool,
    pub enabled: bool,
    pub compare_enabled: bool,
    pub turn_off_enabled: bool,
    pub by_times_enabled: bool,
    pub by_times_checked: bool,
    pub by_visible_enabled: bool,
    pub by_visible_checked: bool,
    pub by_selections_enabled: bool,
    pub by_selections_checked: bool,
    pub by_styles_enabled: bool,
    pub by_styles_checked: bool,
    pub by_chosen_styles_checked: bool,
    pub style_items: Vec<ComparisonStyleMenuItem>,
}

/// One entry in the Reference panel's panel-options overflow menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PanelOptionsEntry {
    pub id: String,
    pub text: String,
    pub enabled: bool,
    pub checked: bool,
}

/// One cross-tab occurrence entry listed in the Reference grid context menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceOccurrenceRow {
    pub document: DocumentId,
    pub row: usize,
    pub text: String,
    pub checked: bool,
}

/// State of the Reference grid's right-click occurrence menu.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReferenceOccurrenceMenuState {
    pub opened: bool,
    pub no_occurrences_visible: bool,
    pub no_occurrences_enabled: bool,
    pub occurrences_heading_visible: bool,
    pub rows: Vec<ReferenceOccurrenceRow>,
}

/// Grid context menu state for the Show subtitles preview entry.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GridPreviewMenuState {
    pub visible: bool,
    pub show_preview_enabled: bool,
    pub show_preview_text: String,
    pub show_preview_keys: String,
}

/// Accessible names exposed by the Reference panel controls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceA11yNames {
    pub navigation: String,
    pub linked: String,
    pub previous_match: String,
    pub next_match: String,
    pub match_status: String,
    pub grid: String,
}

/// Which grid currently has keyboard focus.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FocusedGrid {
    #[default]
    Editing,
    Reference,
}

/// Coordinates subtitle comparison menus, live recomparison, Reference dock navigation,
/// read-only reference protection, cross-tab occurrences, and linked scroll sync.
pub struct ReferenceComparisonController {
    i18n: I18n,
    theme: BuiltinTheme,
    settings: Settings<MemoryStorage>,
    workspace: Workspace,
    store: DocumentStore,
    comparison: SubtitleComparison,
    linked_match: LinkedMatch,
    reference_dock_open: bool,
    reference_linked: bool,
    reference_bar_visible: bool,
    focused_grid: FocusedGrid,
    clipboard: String,
    status_text: String,
    row_height: f32,
    editing_scroll_y: f32,
    reference_scroll_y: f32,
    comparison_menu: ComparisonMenuState,
    grid_menu: GridPreviewMenuState,
    occurrence_menu: ReferenceOccurrenceMenuState,
    panel_options_open: bool,
    pending_close_tab: Option<DocumentId>,
    pending_replace_open: Option<PathBuf>,
    pending_session_tabs: Option<Vec<PathBuf>>,
    unresolved_restores: Vec<(DocumentId, PathBuf)>,
    hidden_blocks: BTreeMap<DocumentId, Vec<Vec<LineId>>>,
    last_find_headers: Vec<String>,
}

impl ReferenceComparisonController {
    pub fn new(i18n: I18n) -> Self {
        Self {
            i18n,
            theme: BuiltinTheme::Dark,
            settings: Settings::new(MemoryStorage::default()),
            workspace: Workspace::new(),
            store: DocumentStore::new(),
            comparison: SubtitleComparison::new(),
            linked_match: LinkedMatch::default(),
            reference_dock_open: false,
            reference_linked: false,
            reference_bar_visible: true,
            focused_grid: FocusedGrid::Editing,
            clipboard: String::new(),
            status_text: String::new(),
            row_height: DEFAULT_ROW_HEIGHT,
            editing_scroll_y: 0.0,
            reference_scroll_y: 0.0,
            comparison_menu: ComparisonMenuState::default(),
            grid_menu: GridPreviewMenuState::default(),
            occurrence_menu: ReferenceOccurrenceMenuState::default(),
            panel_options_open: false,
            pending_close_tab: None,
            pending_replace_open: None,
            pending_session_tabs: None,
            unresolved_restores: Vec::new(),
            hidden_blocks: BTreeMap::new(),
            last_find_headers: Vec::new(),
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn comparison(&self) -> &SubtitleComparison {
        &self.comparison
    }

    pub fn settings(&self) -> &Settings<MemoryStorage> {
        &self.settings
    }

    pub fn theme(&self) -> BuiltinTheme {
        self.theme
    }

    pub fn set_theme(&mut self, theme: BuiltinTheme) {
        self.theme = theme;
    }

    pub fn comparison_colours(&self, _reference: bool) -> [Colour; 5] {
        theme_comparison_colours(self.theme)
    }

    pub fn set_comparison_type(&mut self, value: i64) -> bool {
        self.settings
            .set(ids::COMPARISON_TYPE, SettingValue::Int(value))
            .is_ok()
    }

    pub fn comparison_type(&self) -> i32 {
        self.settings.integer(ids::COMPARISON_TYPE) as i32
    }

    pub fn set_comparison_styles(&mut self, styles: Vec<String>) -> bool {
        self.settings
            .set(ids::COMPARISON_STYLES, SettingValue::List(styles))
            .is_ok()
    }

    pub fn comparison_styles(&self) -> Vec<String> {
        self.settings.list(ids::COMPARISON_STYLES)
    }

    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    pub fn clipboard(&self) -> &str {
        &self.clipboard
    }

    pub fn set_clipboard(&mut self, text: impl Into<String>) {
        self.clipboard = text.into();
    }

    pub fn focused_grid(&self) -> FocusedGrid {
        self.focused_grid
    }

    pub fn focus_grid(&mut self, grid: FocusedGrid) {
        self.focused_grid = grid;
    }

    pub fn reference_dock_open(&self) -> bool {
        self.reference_dock_open
    }

    pub fn reference_linked(&self) -> bool {
        self.reference_linked
    }

    pub fn reference_bar_visible(&self) -> bool {
        self.reference_bar_visible
    }

    pub fn update_reference_toolbar_fit(&mut self, available_width: f32, required_width: f32) {
        self.reference_bar_visible = required_width <= available_width;
    }

    pub fn reference_muted_number_and_times(&self) -> bool {
        true
    }

    pub fn reference_row_background(&self, row: usize) -> Option<Colour> {
        let ref_id = self.workspace.reference()?;
        let session = self.store.session(ref_id)?;
        let line = session.document().lines().nth(row)?;
        let resolved = builtin_resolved(self.theme, &ThemePicks::default());
        let selected = session.selection().selected.contains(&line.id);
        let sel_overlay = resolved
            .content
            .grid
            .comparison_selection
            .unwrap_or(resolved.roles.accent());
        if line.comment {
            Some(if selected {
                selection_over(resolved.content.grid.comment, sel_overlay)
            } else {
                resolved.content.grid.comment
            })
        } else {
            Some(if selected {
                selection_over(resolved.roles.background(), sel_overlay)
            } else {
                resolved.roles.background()
            })
        }
    }

    pub fn row_height(&self) -> f32 {
        self.row_height
    }

    pub fn editing_scroll_y(&self) -> f32 {
        self.editing_scroll_y
    }

    pub fn reference_scroll_y(&self) -> f32 {
        self.reference_scroll_y
    }

    pub fn set_editing_scroll_y(&mut self, y: f32) {
        self.editing_scroll_y = y;
        if !self.reference_linked || !self.reference_dock_open {
            return;
        }
        let top_row = (y / self.row_height).floor().max(0.0) as usize;
        if let Some(partner_row) = self.compared_reference_row(top_row) {
            self.reference_scroll_y = partner_row as f32 * self.row_height;
        }
    }

    pub fn tab(&self, index: usize) -> Option<DocumentId> {
        self.workspace.tabs().get(index).copied()
    }

    pub fn current_tab(&self) -> Option<usize> {
        let target = self.workspace.editing_target()?;
        self.workspace.tabs().iter().position(|&id| id == target)
    }

    pub fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.store.session(id)
    }

    pub fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.store.session_mut(id)
    }

    pub fn is_translation_mode(&self, id: DocumentId) -> bool {
        self.store
            .session(id)
            .is_some_and(|s| s.document().script_info(b"TLMode") == Some(b"Yes"))
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Option<DocumentId> {
        let path = path.as_ref().to_path_buf();
        let bytes = read_bounded_bytes(&path, MAX_REF_FILE_BYTES)?;
        let loaded = load_ass(&bytes);
        let staged = StagedOpen {
            path: path.clone(),
            file_bytes: bytes,
            loaded,
            replaces: None,
        };
        let id = self.store.activate(staged).ok()?;
        if let Some(session) = self.store.session_mut(id) {
            select_first_line(session);
        }
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        self.workspace.add_with_id(id, title, false);
        self.workspace.set_editing_target(id);
        Some(id)
    }

    pub fn open_reference(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref().to_path_buf();
        let Some(bytes) = read_bounded_bytes(&path, MAX_REF_FILE_BYTES) else {
            return false;
        };
        let loaded = load_ass(&bytes);
        let staged = StagedOpen {
            path: path.clone(),
            file_bytes: bytes,
            loaded,
            replaces: None,
        };
        let Ok(id) = self.store.activate(staged) else {
            return false;
        };
        if let Some(session) = self.store.session_mut(id) {
            session.set_protected(true);
            select_first_line(session);
        }
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        self.workspace.add_with_id(id, title, true);
        self.reference_dock_open = true;
        self.reference_linked = false;
        self.linked_match.clear();
        true
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        let Some(id) = self.tab(index) else {
            return false;
        };
        let was_ref_tab =
            self.workspace.reference() == Some(id) && self.workspace.reference_is_tab();
        if !self.workspace.set_editing_target(id) {
            return false;
        }
        if was_ref_tab {
            if let Some(session) = self.store.session_mut(id) {
                session.set_protected(false);
            }
            self.reference_dock_open = false;
            self.reference_linked = false;
            self.linked_match.clear();
        } else if self.reference_linked {
            self.sync_linked_reference();
        }
        true
    }

    pub fn active_row(&self, id: DocumentId) -> Option<usize> {
        let session = self.store.session(id)?;
        let active = session.selection().active?;
        session.document().row(active)
    }

    pub fn reference_row(&self) -> Option<usize> {
        let ref_id = self.workspace.reference()?;
        self.active_row(ref_id)
    }

    pub fn select_line(&mut self, id: DocumentId, row: usize) -> bool {
        let Some(line_id) = self
            .store
            .session(id)
            .and_then(|s| s.document().lines().nth(row).map(|l| l.id))
        else {
            return false;
        };
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let changed = session.set_selection(Selection::single(line_id));
        if Some(id) == self.workspace.editing_target() && self.reference_linked {
            self.sync_linked_reference();
        }
        changed
    }

    pub fn select_editing_row(&mut self, row: usize) -> bool {
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        self.select_line(target, row)
    }

    pub fn select_reference_row(&mut self, row: usize) -> bool {
        let Some(ref_id) = self.workspace.reference() else {
            return false;
        };
        self.select_line(ref_id, row)
    }

    pub fn select_all_lines(&mut self, id: DocumentId) -> bool {
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let all: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
        let active = session
            .selection()
            .active
            .or_else(|| all.iter().next().copied());
        session.set_selection(Selection {
            active,
            selected: all,
            anchor: active,
            extent: None,
        })
    }

    pub fn press_grid_nav(&mut self, grid: FocusedGrid, delta: isize, extend: bool) -> bool {
        let doc_id = match grid {
            FocusedGrid::Editing => self.workspace.editing_target(),
            FocusedGrid::Reference => self.workspace.reference(),
        };
        let Some(id) = doc_id else {
            return false;
        };
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        if lines.is_empty() {
            return false;
        }
        let cur_idx = session
            .selection()
            .active
            .and_then(|a| lines.iter().position(|&l| l == a))
            .unwrap_or(0);
        let next_idx = (cur_idx as isize + delta).clamp(0, lines.len() as isize - 1) as usize;
        let next_id = lines[next_idx];
        let mut sel = session.selection().clone();
        if extend {
            sel.active = Some(next_id);
            sel.selected.insert(next_id);
            sel.extent = Some(next_id);
        } else {
            sel = Selection::single(next_id);
        }
        session.set_selection(sel);
        if grid == FocusedGrid::Editing && self.reference_linked {
            self.sync_linked_reference();
        }
        true
    }

    pub fn set_target_comment(&mut self, comment: bool) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        if self.workspace.check_content_command(id).is_err() {
            return false;
        }
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let Some(line_id) = session.selection().active else {
            return false;
        };
        let mut touches = BTreeSet::new();
        touches.insert(line_id);
        let cmd = Command::new(
            b"Set comment".to_vec(),
            session.revision(),
            touches,
            false,
            move |d| {
                let Some(line) = d.line(line_id) else {
                    return false;
                };
                let mut updated = (**line).clone();
                updated.comment = comment;
                updated.edited = true;
                d.replace_line(SharedLine::new(updated))
            },
        );
        session.run(cmd).is_ok()
    }

    pub fn editor_commit_text(&mut self, text: &str) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        if self.workspace.check_content_command(id).is_err() {
            return false;
        }
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let Some(line_id) = session.selection().active else {
            return false;
        };
        if !session.edit_draft_text(line_id, text.as_bytes().to_vec()) {
            return false;
        }
        if !session.commit_draft() {
            return false;
        }
        self.recompare_if_active_for(id);
        true
    }

    pub fn editor_commit_and_advance(&mut self, text: &str) -> bool {
        if !self.editor_commit_text(text) {
            return false;
        }
        self.press_grid_nav(FocusedGrid::Editing, 1, false)
    }

    pub fn editor_undo(&mut self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        if !self.store.session_mut(id).is_some_and(|s| s.undo()) {
            return false;
        }
        self.recompare_if_active_for(id);
        true
    }

    pub fn duplicate_lines(&mut self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        if self.workspace.check_content_command(id).is_err() {
            return false;
        }
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let selected: Vec<LineId> = session.selection().selected.iter().copied().collect();
        if selected.is_empty() {
            return false;
        }
        let cmd = Command::new(
            b"Duplicate".to_vec(),
            session.revision(),
            BTreeSet::new(),
            false,
            move |d| {
                let mut ok = false;
                for line_id in selected {
                    if let Some(existing) = d.line(line_id).cloned() {
                        let mut copy = (*existing).clone();
                        copy.id = LineId(0);
                        if d.insert_line_after(line_id, &SharedLine::new(copy))
                            .is_some()
                        {
                            ok = true;
                        }
                    }
                }
                ok
            },
        );
        let ok = session.run(cmd).is_ok();
        if ok {
            self.recompare_if_active_for(id);
        }
        ok
    }

    pub fn copy_active_grid_lines(&mut self) -> bool {
        let doc_id = match self.focused_grid {
            FocusedGrid::Reference => self.workspace.reference(),
            FocusedGrid::Editing => self.workspace.editing_target(),
        };
        let Some(id) = doc_id else {
            return false;
        };
        self.copy_document_selected_lines(id)
    }

    pub fn copy_reference_selected_lines(&mut self) -> bool {
        let Some(id) = self.workspace.reference() else {
            return false;
        };
        self.copy_document_selected_lines(id)
    }

    fn copy_document_selected_lines(&mut self, id: DocumentId) -> bool {
        let Some(session) = self.store.session(id) else {
            return false;
        };
        let selected = &session.selection().selected;
        let mut out = Vec::new();
        for line in session.document().lines() {
            if selected.contains(&line.id) {
                let text = String::from_utf8_lossy(&line.text);
                out.push(format!(
                    "Dialogue: 0,0:00:00.00,0:00:00.00,{},,0,0,0,,{text}",
                    String::from_utf8_lossy(&line.style)
                ));
            }
        }
        if out.is_empty() {
            return false;
        }
        self.clipboard = out.join("\n");
        true
    }

    pub fn paste_into_focused_grid(&mut self) -> bool {
        if self.focused_grid == FocusedGrid::Reference {
            self.status_text = self
                .i18n
                .get("documents-the-reference-is-protected-read")
                .into_owned();
            return false;
        }
        true
    }

    pub fn cut_target_lines(&mut self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        if self.workspace.check_content_command(id).is_err() {
            return false;
        }
        let Some(session) = self.store.session(id) else {
            return false;
        };
        let selected = session.selection().selected.clone();
        if selected.is_empty() {
            return false;
        }
        let mut copied = Vec::new();
        for line in session.document().lines() {
            if selected.contains(&line.id) {
                copied.push(format!(
                    "Dialogue: 0,0:00:00.00,0:00:00.00,{},,0,0,0,,{}",
                    String::from_utf8_lossy(&line.style),
                    String::from_utf8_lossy(&line.text)
                ));
            }
        }
        self.clipboard = copied.join("\n");
        self.delete_target_selected_lines()
    }

    pub fn delete_target_selected_lines(&mut self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        if self.workspace.check_content_command(id).is_err() {
            return false;
        }
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let selected = session.selection().selected.clone();
        if selected.is_empty() {
            return false;
        }
        let cmd = Command::new(
            b"Delete".to_vec(),
            session.revision(),
            selected.clone(),
            false,
            move |d| d.remove_lines_if(|l| selected.contains(&l.id)) > 0,
        );
        let ok = session.run(cmd).is_ok();
        if ok {
            if let Some(first) = self
                .store
                .session(id)
                .and_then(|s| s.document().lines().next().map(|l| l.id))
                && let Some(s) = self.store.session_mut(id)
            {
                s.set_selection(Selection::single(first));
            }
            self.recompare_if_active_for(id);
        }
        ok
    }

    pub fn hide_selected_lines(&mut self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let selected: Vec<LineId> = session.selection().selected.iter().copied().collect();
        if selected.is_empty() {
            return false;
        }
        let set: BTreeSet<LineId> = selected.iter().copied().collect();
        let cmd = Command::new(
            b"Hide lines".to_vec(),
            session.revision(),
            set.clone(),
            false,
            move |d| {
                d.update_lines(|l| {
                    if set.contains(&l.id) {
                        let mut next = (**l).clone();
                        next.visibility = LineVisibility::Hidden;
                        Some(SharedLine::new(next))
                    } else {
                        None
                    }
                }) > 0
            },
        );
        if session.run(cmd).is_err() {
            return false;
        }
        self.hidden_blocks.entry(id).or_default().push(selected);
        true
    }

    pub fn toggle_hidden_block(&mut self, block_index: usize) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        let Some(block) = self
            .hidden_blocks
            .get(&id)
            .and_then(|blocks| blocks.get(block_index))
            .cloned()
        else {
            return false;
        };
        let set: BTreeSet<LineId> = block.into_iter().collect();
        let Some(session) = self.store.session_mut(id) else {
            return false;
        };
        let cmd = Command::new(
            b"Toggle hidden block".to_vec(),
            session.revision(),
            set.clone(),
            false,
            move |d| {
                d.update_lines(|l| {
                    if set.contains(&l.id) {
                        let mut next = (**l).clone();
                        next.visibility = if next.visibility == LineVisibility::Hidden {
                            LineVisibility::VisibleBlock
                        } else {
                            LineVisibility::Hidden
                        };
                        Some(SharedLine::new(next))
                    } else {
                        None
                    }
                }) > 0
            },
        );
        if session.run(cmd).is_err() {
            return false;
        }
        if (self.comparison_type() & compare_by::VISIBLE) != 0 {
            self.recompare_if_active_for(id);
        }
        true
    }

    pub fn open_tab_comparison_menu(&mut self, tab_index: Option<usize>) -> &ComparisonMenuState {
        let Some(idx) = tab_index else {
            self.comparison_menu = ComparisonMenuState {
                tab_menu_opened: true,
                shown: false,
                enabled: false,
                ..ComparisonMenuState::default()
            };
            return &self.comparison_menu;
        };
        let tabs = self.workspace.tabs();
        let target = self.workspace.editing_target();
        let clicked = tabs.get(idx).copied();
        let is_other_tab = clicked.is_some() && clicked != target;
        let cmp_active = self.comparison.active();
        let enabled = is_other_tab || cmp_active;

        let ctype = self.comparison_type();
        let saved_styles: Vec<Vec<u8>> = self
            .comparison_styles()
            .into_iter()
            .map(String::into_bytes)
            .collect();

        let style_items: Vec<ComparisonStyleMenuItem> = if let (Some(a_id), Some(b_id)) =
            (target, clicked)
            && is_other_tab
            && let (Some(sa), Some(sb)) = (self.store.session(a_id), self.store.session(b_id))
        {
            let common = common_styles(sa.document(), sb.document());
            let items: Vec<MenuStyle> = self.comparison.open_menu(&common, &saved_styles);
            items
                .into_iter()
                .map(|m| {
                    let name = String::from_utf8_lossy(&m.name).into_owned();
                    ComparisonStyleMenuItem {
                        id: format!("compareStyle_{name}"),
                        name,
                        checked: m.checked,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let target_has_sel = target
            .and_then(|id| self.store.session(id))
            .is_some_and(|s| !s.selection().selected.is_empty());
        let clicked_has_sel = clicked
            .and_then(|id| self.store.session(id))
            .is_some_and(|s| !s.selection().selected.is_empty());

        self.comparison_menu = ComparisonMenuState {
            tab_menu_opened: true,
            submenu_opened: true,
            styles_menu_opened: false,
            tab_index: Some(idx),
            shown: true,
            enabled,
            compare_enabled: is_other_tab,
            turn_off_enabled: cmp_active,
            by_times_enabled: is_other_tab,
            by_times_checked: (ctype & compare_by::TIMES) != 0,
            by_visible_enabled: is_other_tab,
            by_visible_checked: (ctype & compare_by::VISIBLE) != 0,
            by_selections_enabled: is_other_tab && target_has_sel && clicked_has_sel,
            by_selections_checked: (ctype & compare_by::SELECTIONS) != 0,
            by_styles_enabled: is_other_tab,
            by_styles_checked: (ctype & compare_by::STYLES) != 0,
            by_chosen_styles_checked: self.comparison.chosen_styles_shown(),
            style_items,
        };
        &self.comparison_menu
    }

    pub fn open_comparison_styles_submenu(&mut self) {
        self.comparison_menu.styles_menu_opened = true;
    }

    pub fn close_tab_menu(&mut self) {
        self.comparison_menu.tab_menu_opened = false;
        self.comparison_menu.submenu_opened = false;
        self.comparison_menu.styles_menu_opened = false;
    }

    pub fn comparison_menu(&self) -> &ComparisonMenuState {
        &self.comparison_menu
    }

    pub fn toggle_compare_bit(&mut self, bit: i32) {
        let next = SubtitleComparison::toggle_bit(self.comparison_type(), bit);
        self.set_comparison_type(i64::from(next));
        let idx = self.comparison_menu.tab_index;
        let styles_open = self.comparison_menu.styles_menu_opened;
        self.open_tab_comparison_menu(idx);
        self.comparison_menu.styles_menu_opened = styles_open;
    }

    pub fn toggle_compare_style(&mut self, style_name: &str) {
        let currently_checked = self
            .comparison
            .chosen_styles()
            .iter()
            .any(|s| s == style_name.as_bytes());
        let next_checked = !currently_checked;
        let next_type = self.comparison.toggle_style(
            self.comparison_type(),
            style_name.as_bytes(),
            next_checked,
        );
        self.set_comparison_type(i64::from(next_type));
        let saved: Vec<String> = self
            .comparison
            .chosen_styles()
            .iter()
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        self.set_comparison_styles(saved);
        if let Some(item) = self
            .comparison_menu
            .style_items
            .iter_mut()
            .find(|i| i.name == style_name)
        {
            item.checked = next_checked;
        }
        self.comparison_menu.by_chosen_styles_checked = self.comparison.chosen_styles_shown();
    }

    pub fn trigger_compare_from_menu(&mut self) -> bool {
        let Some(idx) = self.comparison_menu.tab_index else {
            return false;
        };
        let ok = self.compare_with_tab(idx);
        self.close_tab_menu();
        ok
    }

    pub fn compare_with_tab(&mut self, tab_index: usize) -> bool {
        let Some(first) = self.workspace.editing_target() else {
            return false;
        };
        let Some(second) = self.tab(tab_index) else {
            return false;
        };
        if first == second {
            return false;
        }
        self.compare_documents(first, second)
    }

    pub fn compare_with_reference(&mut self) -> bool {
        let Some(first) = self.workspace.editing_target() else {
            return false;
        };
        let Some(second) = self.workspace.reference() else {
            return false;
        };
        if first == second {
            return false;
        }
        self.panel_options_open = false;
        self.compare_documents(first, second)
    }

    fn compare_documents(&mut self, first: DocumentId, second: DocumentId) -> bool {
        let (Some(sa), Some(sb)) = (self.store.session(first), self.store.session(second)) else {
            return false;
        };
        let a = ComparedDocument {
            document: sa.document(),
            selected: sa.selection().selected.clone(),
            translation_mode: self.is_translation_mode(first),
        };
        let b = ComparedDocument {
            document: sb.document(),
            selected: sb.selection().selected.clone(),
            translation_mode: self.is_translation_mode(second),
        };
        let ctype = self.comparison_type();
        self.comparison.compare(first.0, second.0, &a, &b, ctype);
        true
    }

    fn recompare_if_active_for(&mut self, changed: DocumentId) {
        if !self.comparison.active() {
            return;
        }
        let (Some(first), Some(second)) = (self.comparison.first(), self.comparison.second())
        else {
            return;
        };
        if changed.0 != first && changed.0 != second {
            return;
        }
        let first_id = DocumentId(first);
        let second_id = DocumentId(second);
        let (Some(sa), Some(sb)) = (self.store.session(first_id), self.store.session(second_id))
        else {
            return;
        };
        let a = ComparedDocument {
            document: sa.document(),
            selected: sa.selection().selected.clone(),
            translation_mode: self.is_translation_mode(first_id),
        };
        let b = ComparedDocument {
            document: sb.document(),
            selected: sb.selection().selected.clone(),
            translation_mode: self.is_translation_mode(second_id),
        };
        let ctype = self.comparison_type();
        self.comparison.recompare(&a, &b, ctype);
    }

    pub fn turn_off_comparison(&mut self) {
        self.comparison.remove();
        self.close_tab_menu();
    }

    pub fn comparison_snapshot_for(&self, id: DocumentId) -> ComparisonSnapshot {
        let Some(session) = self.store.session(id) else {
            return ComparisonSnapshot::default();
        };
        self.comparison
            .snapshot_for(id.0, session.document(), self.is_translation_mode(id))
    }

    /// Encodes comparison states for `id` as `=` (match), `x` (mismatch), or `.` (unmatched/none).
    pub fn comparison_states_for(&self, id: DocumentId) -> String {
        let Some(session) = self.store.session(id) else {
            return String::new();
        };
        let snap = self.comparison_snapshot_for(id);
        let mut out = String::new();
        for line in session.document().lines() {
            let ch = match snap.for_line(line.id) {
                Some(m) if m.is_mismatch() => 'x',
                Some(m) if m.is_match() => '=',
                _ => '.',
            };
            out.push(ch);
        }
        out
    }

    pub fn editing_comparison_states(&self) -> String {
        self.workspace
            .editing_target()
            .map(|id| self.comparison_states_for(id))
            .unwrap_or_default()
    }

    pub fn reference_comparison_states(&self) -> String {
        self.workspace
            .reference()
            .map(|id| self.comparison_states_for(id))
            .unwrap_or_default()
    }

    pub fn comparison_marks_for(&self, id: DocumentId, row: usize) -> Vec<i32> {
        self.comparison
            .table(id.0)
            .and_then(|t| t.get(row))
            .map(|entry| entry.marks.iter().skip(1).copied().collect())
            .unwrap_or_default()
    }

    pub fn review_close_tab(&mut self, index: usize) -> Vec<DocumentId> {
        let Some(id) = self.tab(index) else {
            return Vec::new();
        };
        self.pending_close_tab = Some(id);
        if self.store.session(id).is_some_and(|s| s.is_dirty()) {
            vec![id]
        } else {
            Vec::new()
        }
    }

    pub fn review_open_replacing_target(
        &mut self,
        path: impl AsRef<Path>,
    ) -> (bool, Vec<DocumentId>) {
        let path = path.as_ref().to_path_buf();
        if !is_regular_file(&path) {
            return (false, Vec::new());
        }
        self.pending_replace_open = Some(path);
        let dirty = self
            .workspace
            .editing_target()
            .and_then(|id| self.store.session(id).map(|s| (id, s.is_dirty())))
            .filter(|(_, d)| *d)
            .map(|(id, _)| id)
            .into_iter()
            .collect();
        (true, dirty)
    }

    pub fn review_session(&mut self, kls_path: impl AsRef<Path>) -> (bool, Vec<DocumentId>) {
        let Some(text) = read_bounded_string(kls_path.as_ref(), MAX_REF_FILE_BYTES) else {
            return (false, Vec::new());
        };
        let normalized = text.replace("\r\n", "\n");
        let Some(session) = parse_session(&normalized) else {
            return (false, Vec::new());
        };
        let paths: Vec<PathBuf> = session
            .tabs
            .into_iter()
            .map(|t| PathBuf::from(t.subtitles))
            .collect();
        self.pending_session_tabs = Some(paths);
        let dirty = self
            .workspace
            .documents()
            .into_iter()
            .filter(|&id| self.store.session(id).is_some_and(|s| s.is_dirty()))
            .collect();
        (true, dirty)
    }

    pub fn finish_close(&mut self) {
        if let Some(id) = self.pending_close_tab.take() {
            self.close_document_id(id);
            return;
        }
        if let Some(path) = self.pending_replace_open.take() {
            let Some(old_id) = self.workspace.editing_target() else {
                return;
            };
            let Some(bytes) = read_bounded_bytes(&path, MAX_REF_FILE_BYTES) else {
                return;
            };
            let loaded = load_ass(&bytes);
            let staged = StagedOpen {
                path: path.clone(),
                file_bytes: bytes,
                loaded,
                replaces: None,
            };
            let Ok(new_id) = self.store.activate(staged) else {
                return;
            };
            if let Some(session) = self.store.session_mut(new_id) {
                select_first_line(session);
            }
            let title = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_owned();
            self.workspace.add_with_id(new_id, title, false);
            self.workspace.replace(old_id, new_id);
            self.store.close(old_id);
            self.comparison.replaced(old_id.0, new_id.0);
            return;
        }
        if let Some(paths) = self.pending_session_tabs.take() {
            self.comparison.remove();
            for old in self.workspace.documents() {
                self.workspace.remove(old);
                self.store.close(old);
            }
            self.unresolved_restores.clear();
            for path in paths {
                if is_regular_file(&path) {
                    let _ = self.open_file(&path);
                } else {
                    let placeholder = self.store.create_new();
                    let title = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_owned();
                    self.workspace.add_with_id(placeholder, title, false);
                    self.workspace.set_editing_target(placeholder);
                    self.unresolved_restores.push((placeholder, path));
                }
            }
        }
    }

    pub fn unresolved_restores(&self) -> &[(DocumentId, PathBuf)] {
        &self.unresolved_restores
    }

    pub fn retry_restore(&mut self, index: usize) -> bool {
        let Some((old_id, path)) = self.unresolved_restores.get(index).cloned() else {
            return false;
        };
        let Some(bytes) = read_bounded_bytes(&path, MAX_REF_FILE_BYTES) else {
            return false;
        };
        let loaded = load_ass(&bytes);
        let staged = StagedOpen {
            path: path.clone(),
            file_bytes: bytes,
            loaded,
            replaces: None,
        };
        let Ok(new_id) = self.store.activate(staged) else {
            return false;
        };
        if let Some(session) = self.store.session_mut(new_id) {
            select_first_line(session);
        }
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        self.workspace.add_with_id(new_id, title, false);
        self.workspace.replace(old_id, new_id);
        self.store.close(old_id);
        self.comparison.replaced(old_id.0, new_id.0);
        self.unresolved_restores.remove(index);
        true
    }

    pub fn close_editing_target(&mut self) -> bool {
        let Some(id) = self.workspace.editing_target() else {
            return false;
        };
        self.close_document_id(id)
    }

    fn close_document_id(&mut self, id: DocumentId) -> bool {
        self.comparison.remove();
        let removed = self.workspace.remove(id);
        self.store.close(id);
        removed
    }

    pub fn can_show_preview(&self) -> bool {
        self.workspace.reference().is_none() && self.workspace.tabs().len() >= 2
    }

    pub fn open_grid_preview_menu(&mut self) -> &GridPreviewMenuState {
        self.grid_menu = GridPreviewMenuState {
            visible: true,
            show_preview_enabled: self.can_show_preview(),
            show_preview_text: self.i18n.get("grid-show-subtitles-preview").into_owned(),
            show_preview_keys: String::from("Ctrl+Q"),
        };
        &self.grid_menu
    }

    pub fn close_grid_preview_menu(&mut self) {
        self.grid_menu.visible = false;
    }

    pub fn grid_preview_menu(&self) -> &GridPreviewMenuState {
        &self.grid_menu
    }

    pub fn show_preview(&mut self) -> bool {
        if !self.can_show_preview() {
            return false;
        }
        let Some(target) = self.workspace.editing_target() else {
            return false;
        };
        let partner = self.compared_partner_of(target);
        if let Some(partner_id) = partner {
            let active = self.active_row(target).unwrap_or(0);
            if self.compared_matched_row(target, active).is_none() {
                return false;
            }
            if !self.workspace.set_tab_reference(partner_id) {
                return false;
            }
            if let Some(session) = self.store.session_mut(partner_id) {
                session.set_protected(true);
            }
            self.reference_dock_open = true;
            self.reference_linked = true;
            self.sync_linked_reference();
            return true;
        }

        let tabs = self.workspace.tabs();
        let Some(cur_idx) = tabs.iter().position(|&t| t == target) else {
            return false;
        };
        let next_id = tabs[(cur_idx + 1) % tabs.len()];
        if next_id == target {
            return false;
        }
        if !self.workspace.set_tab_reference(next_id) {
            return false;
        }
        if let Some(session) = self.store.session_mut(next_id) {
            session.set_protected(true);
        }
        self.reference_dock_open = true;
        self.reference_linked = true;
        self.sync_linked_reference();
        true
    }

    fn compared_partner_of(&self, id: DocumentId) -> Option<DocumentId> {
        if !self.comparison.active() {
            return None;
        }
        let (first, second) = (self.comparison.first()?, self.comparison.second()?);
        if first == id.0 {
            Some(DocumentId(second))
        } else if second == id.0 {
            Some(DocumentId(first))
        } else {
            None
        }
    }

    fn compared_matched_row(&self, id: DocumentId, row: usize) -> Option<usize> {
        self.comparison
            .table(id.0)
            .and_then(|t| t.get(row))
            .and_then(|entry| entry.matched_row)
    }

    pub fn compared_reference_row(&self, editing_row: usize) -> Option<usize> {
        if !self.reference_linked {
            return None;
        }
        let target = self.workspace.editing_target()?;
        let ref_id = self.workspace.reference()?;
        if self.compared_partner_of(target) != Some(ref_id) {
            return None;
        }
        self.compared_matched_row(target, editing_row)
    }

    pub fn set_reference_linked(&mut self, linked: bool) {
        self.reference_linked = linked;
        if linked {
            self.sync_linked_reference();
        } else {
            self.linked_match.clear();
        }
    }

    fn sync_linked_reference(&mut self) {
        let (Some(target), Some(ref_id)) =
            (self.workspace.editing_target(), self.workspace.reference())
        else {
            self.linked_match.clear();
            return;
        };
        if self.compared_partner_of(target) == Some(ref_id) {
            let active = self.active_row(target).unwrap_or(0);
            if let Some(partner_row) = self.compared_matched_row(target, active) {
                self.linked_match.set(&[Occurrence {
                    row: partner_row,
                    length: 1,
                }]);
                self.set_reference_active_row_only(ref_id, partner_row);
            } else {
                self.linked_match.set(&[]);
            }
            return;
        }
        let (Some(ts), Some(rs)) = (self.store.session(target), self.store.session(ref_id)) else {
            return;
        };
        let active_id = ts
            .selection()
            .active
            .or_else(|| ts.document().lines().next().map(|l| l.id));
        let Some(editing_line) = active_id.and_then(|lid| ts.document().line(lid)) else {
            return;
        };
        let occurrences =
            seek_occurrences_for_documents(rs.document(), ts.parts().format, editing_line);
        self.linked_match.set(&occurrences);
        if let Some(cur) = self.linked_match.current() {
            self.set_reference_active_row_only(ref_id, cur.row);
        }
    }

    fn set_reference_active_row_only(&mut self, ref_id: DocumentId, row: usize) {
        if let Some(line_id) = self
            .store
            .session(ref_id)
            .and_then(|s| s.document().lines().nth(row).map(|l| l.id))
            && let Some(session) = self.store.session_mut(ref_id)
        {
            session.set_selection(Selection::single(line_id));
        }
    }

    pub fn reference_match_count(&self) -> usize {
        self.linked_match.count()
    }

    pub fn reference_match_index(&self) -> usize {
        self.linked_match.index()
    }

    pub fn reference_no_match(&self) -> bool {
        self.linked_match.no_match()
    }

    pub fn reference_has_nearest(&self) -> bool {
        self.linked_match.no_match() && self.linked_match.nearest().is_some()
    }

    pub fn reference_match_status(&self) -> String {
        if !self.reference_linked || !self.linked_match.active() {
            return String::new();
        }
        if self.linked_match.no_match() {
            return self.i18n.get("reference-no-matching-line").into_owned();
        }
        let mut args = FluentArgs::new();
        args.set("arg1", (self.linked_match.index() + 1) as i64);
        args.set("arg2", self.linked_match.count() as i64);
        self.i18n.format("reference-match-of", &args)
    }

    pub fn step_reference_match(&mut self, delta: isize) -> bool {
        if !self.linked_match.step(delta) {
            return false;
        }
        if let (Some(ref_id), Some(cur)) = (self.workspace.reference(), self.linked_match.current())
        {
            self.set_reference_active_row_only(ref_id, cur.row);
        }
        true
    }

    pub fn jump_to_nearest_reference_line(&mut self) -> bool {
        let Some(nearest) = self.linked_match.nearest() else {
            return false;
        };
        let Some(ref_id) = self.workspace.reference() else {
            return false;
        };
        self.set_reference_active_row_only(ref_id, nearest);
        true
    }

    pub fn tab_a11y_description(&self, tab_index: usize) -> String {
        let Some(id) = self.tab(tab_index) else {
            return String::new();
        };
        if self.workspace.reference() == Some(id) {
            self.i18n.get("tabs-protected-reference").into_owned()
        } else {
            String::new()
        }
    }

    pub fn reference_panel_title(&self) -> String {
        let Some(ref_id) = self.workspace.reference() else {
            return String::new();
        };
        let title = self.workspace.title(ref_id).unwrap_or("");
        let mut args = FluentArgs::new();
        args.set("arg1", title);
        self.i18n
            .format("reference-reference-protected-read-only", &args)
    }

    pub fn reference_a11y_names(&self) -> ReferenceA11yNames {
        ReferenceA11yNames {
            navigation: self.i18n.get("reference-reference-navigation").into_owned(),
            linked: self.i18n.get("reference-linked").into_owned(),
            previous_match: self.i18n.get("reference-previous-match").into_owned(),
            next_match: self.i18n.get("reference-next-match").into_owned(),
            match_status: self.reference_match_status(),
            grid: self
                .i18n
                .get("reference-reference-lines-protected-read-only")
                .into_owned(),
        }
    }

    pub fn open_panel_options_menu(&mut self) -> Vec<PanelOptionsEntry> {
        self.panel_options_open = true;
        let mut entries = Vec::new();
        if !self.reference_bar_visible {
            let can_prev = self.reference_linked && self.linked_match.index() > 0;
            let can_next =
                self.reference_linked && self.linked_match.index() + 1 < self.linked_match.count();
            entries.push(PanelOptionsEntry {
                id: "panelOptions_toolbar_referenceIndependent".to_owned(),
                text: self.i18n.get("reference-independent").into_owned(),
                enabled: true,
                checked: !self.reference_linked,
            });
            entries.push(PanelOptionsEntry {
                id: "panelOptions_toolbar_referenceLinked".to_owned(),
                text: self.i18n.get("reference-linked").into_owned(),
                enabled: true,
                checked: self.reference_linked,
            });
            entries.push(PanelOptionsEntry {
                id: "panelOptions_toolbar_referencePreviousMatch".to_owned(),
                text: self.i18n.get("reference-previous-match").into_owned(),
                enabled: can_prev,
                checked: false,
            });
            entries.push(PanelOptionsEntry {
                id: "panelOptions_toolbar_referenceNextMatch".to_owned(),
                text: self.i18n.get("reference-next-match").into_owned(),
                enabled: can_next,
                checked: false,
            });
        }
        entries.push(PanelOptionsEntry {
            id: "panelOptions_compareWithReference".to_owned(),
            text: self
                .i18n
                .get("reference-compare-with-reference")
                .into_owned(),
            enabled: self.workspace.reference().is_some()
                && self.workspace.editing_target().is_some(),
            checked: false,
        });
        entries.push(PanelOptionsEntry {
            id: "|".to_owned(),
            text: String::new(),
            enabled: false,
            checked: false,
        });
        entries.push(PanelOptionsEntry {
            id: "panelOptionsClose".to_owned(),
            text: self.i18n.get("tabs-close-6ebab523").into_owned(),
            enabled: true,
            checked: false,
        });
        entries
    }

    pub fn close_panel_options_menu(&mut self) {
        self.panel_options_open = false;
    }

    pub fn panel_options_open(&self) -> bool {
        self.panel_options_open
    }

    pub fn close_reference(&mut self) {
        let Some(ref_id) = self.workspace.reference() else {
            return;
        };
        let is_tab = self.workspace.reference_is_tab();
        let is_compared = self.comparison.active()
            && (self.comparison.first() == Some(ref_id.0)
                || self.comparison.second() == Some(ref_id.0));
        if is_tab {
            self.workspace.set_reference(None);
            if let Some(session) = self.store.session_mut(ref_id) {
                session.set_protected(false);
            }
        } else if is_compared {
            self.workspace.promote_reference();
            if let Some(session) = self.store.session_mut(ref_id) {
                session.set_protected(false);
            }
        } else {
            self.workspace.set_reference(None);
            self.store.close(ref_id);
        }
        self.reference_dock_open = false;
        self.reference_linked = false;
        self.linked_match.clear();
        self.panel_options_open = false;
    }

    pub fn reference_occurrences(&self) -> Vec<ReferenceOccurrenceRow> {
        let Some(ref_id) = self.workspace.reference() else {
            return Vec::new();
        };
        let Some(ref_session) = self.store.session(ref_id) else {
            return Vec::new();
        };
        let Some(active_id) = ref_session.selection().active else {
            return Vec::new();
        };
        let Some(ref_line) = ref_session.document().line(active_id) else {
            return Vec::new();
        };
        let editing = self.workspace.editing_target();
        let editing_row = editing.and_then(|id| self.active_row(id));

        let mut rows = Vec::new();
        for doc_id in self.workspace.tabs() {
            if doc_id == ref_id {
                continue;
            }
            let Some(session) = self.store.session(doc_id) else {
                continue;
            };
            let title = self.workspace.title(doc_id).unwrap_or("").to_owned();
            let occs = seek_occurrences_for_documents(
                session.document(),
                ref_session.parts().format,
                ref_line,
            );
            for occ in occs {
                if occ.length == 0 {
                    continue;
                }
                let mut args = FluentArgs::new();
                args.set("arg1", title.clone());
                args.set("arg2", (occ.row + 1) as i64);
                let text = self.i18n.format("reference-line", &args);
                let checked = editing == Some(doc_id) && editing_row == Some(occ.row);
                rows.push(ReferenceOccurrenceRow {
                    document: doc_id,
                    row: occ.row,
                    text,
                    checked,
                });
            }
        }
        rows
    }

    pub fn open_reference_occurrence_menu(&mut self, row: usize) -> &ReferenceOccurrenceMenuState {
        self.select_reference_row(row);
        let rows = self.reference_occurrences();
        let empty = rows.is_empty();
        self.occurrence_menu = ReferenceOccurrenceMenuState {
            opened: true,
            no_occurrences_visible: empty,
            no_occurrences_enabled: false,
            occurrences_heading_visible: !empty,
            rows,
        };
        &self.occurrence_menu
    }

    pub fn close_reference_occurrence_menu(&mut self) {
        self.occurrence_menu.opened = false;
    }

    pub fn choose_reference_occurrence(&mut self, index: usize) -> bool {
        let rows = self.reference_occurrences();
        let Some(entry) = rows.get(index) else {
            return false;
        };
        if Some(entry.document) == self.workspace.editing_target() {
            let ok = self.select_line(entry.document, entry.row);
            self.occurrence_menu.opened = false;
            return ok;
        }
        let old_ref = self.workspace.reference();
        if let Some(old) = old_ref
            && self.workspace.reference_is_tab()
            && let Some(s) = self.store.session_mut(old)
        {
            s.set_protected(false);
        }
        if !self.workspace.set_tab_reference(entry.document) {
            return false;
        }
        if let Some(s) = self.store.session_mut(entry.document) {
            s.set_protected(true);
        }
        self.set_reference_active_row_only(entry.document, entry.row);
        self.occurrence_menu.opened = false;
        true
    }

    /// Searches all open tabs for `needle`; records matching tab titles while never mutating protected references.
    pub fn find_all_tabs(&mut self, needle: &str) -> Vec<String> {
        let mut headers = Vec::new();
        for id in self.workspace.tabs() {
            let Some(session) = self.store.session(id) else {
                continue;
            };
            let found = session
                .document()
                .lines()
                .any(|l| String::from_utf8_lossy(&l.text).contains(needle));
            if found && let Some(title) = self.workspace.title(id) {
                headers.push(title.to_owned());
            }
        }
        self.last_find_headers = headers.clone();
        headers
    }

    pub fn last_find_headers(&self) -> &[String] {
        &self.last_find_headers
    }

    /// Replaces `needle` with `replacement` across all writable tabs, skipping any protected reference.
    pub fn replace_all_tabs(&mut self, needle: &str, replacement: &str) -> usize {
        let mut replaced = 0usize;
        for id in self.workspace.tabs() {
            if self.workspace.check_content_command(id).is_err() {
                continue;
            }
            let Some(session) = self.store.session_mut(id) else {
                continue;
            };
            if session.is_protected() {
                continue;
            }
            let needle_s = needle.to_owned();
            let repl_s = replacement.to_owned();
            let cmd = Command::new(
                b"Replace all".to_vec(),
                session.revision(),
                BTreeSet::new(),
                false,
                move |d| {
                    d.update_lines(|l| {
                        let text = String::from_utf8_lossy(&l.text);
                        if text.contains(&needle_s) {
                            let mut next = (**l).clone();
                            next.text = text.replace(&needle_s, &repl_s).into_bytes();
                            next.edited = true;
                            Some(SharedLine::new(next))
                        } else {
                            None
                        }
                    }) > 0
                },
            );
            if session.run(cmd).is_ok() {
                replaced += 1;
            }
        }
        replaced
    }

    /// Deletes lines containing `needle` across all writable tabs, never mutating a protected reference.
    pub fn delete_matching_lines_all_tabs(&mut self, needle: &str) -> usize {
        let mut changed = 0usize;
        for id in self.workspace.tabs() {
            if self.workspace.check_content_command(id).is_err() {
                continue;
            }
            let Some(session) = self.store.session_mut(id) else {
                continue;
            };
            if session.is_protected() {
                continue;
            }
            let needle_s = needle.to_owned();
            let cmd = Command::new(
                b"Delete matching".to_vec(),
                session.revision(),
                BTreeSet::new(),
                false,
                move |d| {
                    d.remove_lines_if(|l| String::from_utf8_lossy(&l.text).contains(&needle_s)) > 0
                },
            );
            if session.run(cmd).is_ok() {
                changed += 1;
            }
        }
        changed
    }
}

/// GPUI view rendering the Reference panel toolbar and read-only line list.
pub struct ReferencePanelView {
    controller: ReferenceComparisonController,
    focus_handle: FocusHandle,
}

impl ReferencePanelView {
    pub fn new(controller: ReferenceComparisonController, cx: &mut Context<Self>) -> Self {
        Self {
            controller,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn controller(&self) -> &ReferenceComparisonController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut ReferenceComparisonController {
        &mut self.controller
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "down" => {
                self.controller.press_grid_nav(
                    FocusedGrid::Reference,
                    1,
                    event.keystroke.modifiers.shift,
                );
                cx.notify();
            }
            "up" => {
                self.controller.press_grid_nav(
                    FocusedGrid::Reference,
                    -1,
                    event.keystroke.modifiers.shift,
                );
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Focusable for ReferencePanelView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReferencePanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = builtin_resolved(self.controller.theme(), &ThemePicks::default());
        let bg = colour_to_rgba(resolved.roles.panel());
        let raised = colour_to_rgba(resolved.roles.raised());
        let fg = colour_to_rgba(resolved.roles.text());
        let muted = colour_to_rgba(resolved.roles.muted());
        let line_color = colour_to_rgba(resolved.roles.line());

        let independent = self
            .controller
            .i18n
            .get("reference-independent")
            .into_owned();
        let linked = self.controller.i18n.get("reference-linked").into_owned();
        let status = self.controller.reference_match_status();

        let mut list = div()
            .id("reference-grid-rows")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll();
        if let Some(ref_id) = self.controller.workspace().reference()
            && let Some(session) = self.controller.session(ref_id)
        {
            for (idx, line) in session.document().lines().enumerate() {
                let row_bg = self
                    .controller
                    .reference_row_background(idx)
                    .map(colour_to_rgba)
                    .unwrap_or(bg);
                let text = String::from_utf8_lossy(&line.text).into_owned();
                list = list.child(
                    div()
                        .id(("reference-row", idx))
                        .flex()
                        .flex_row()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(line_color)
                        .bg(row_bg)
                        .text_color(fg)
                        .child(SharedString::from(text)),
                );
            }
        } else {
            let empty_title = self
                .controller
                .i18n
                .get("reference-compare-with-reference")
                .into_owned();
            list = list.child(EmptyStateView::new(empty_title).with_icon("reference"));
        }

        let mut root = div()
            .id("reference-panel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .p(panel_padding_px())
            .bg(bg)
            .text_color(fg);
        if self.controller.reference_bar_visible() {
            root = root.child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(raised)
                    .child(SharedString::from(independent))
                    .child(SharedString::from(linked))
                    .child(div().text_color(muted).child(SharedString::from(status))),
            );
        }
        root.child(list)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use hikari_i18n::I18n;

    use super::{FocusedGrid, ReferenceComparisonController};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-panel-tabs-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_ass(path: &std::path::Path, events: &str) -> Vec<u8> {
        let content = format!(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             {events}"
        );
        fs::write(path, content.as_bytes()).expect("write ass fixture");
        content.into_bytes()
    }

    // parity: reference_workflow
    #[test]
    fn reference_workflow_links_navigates_protects_and_preserves_undo_integrity() {
        let dir = temp_dir("reference-workflow");
        let edit_path = dir.join("edit.ass");
        let ref_path = dir.join("ref.ass");

        let edit_before = write_ass(
            &edit_path,
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e1\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,e2\n\
             Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,e3\n",
        );
        let ref_before = write_ass(
            &ref_path,
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,r0\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,r1\n\
             Dialogue: 0,0:00:01.50,0:00:02.50,Default,,0,0,0,,r2\n\
             Dialogue: 0,0:00:02.50,0:00:03.50,Default,,0,0,0,,r3\n\
             Dialogue: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,r4\n",
        );

        let mut controller = ReferenceComparisonController::new(I18n::bundled());
        #[cfg(unix)]
        {
            let link_path = dir.join("ref-link.ass");
            std::os::unix::fs::symlink(&ref_path, &link_path).expect("create symlink");
            assert!(
                controller.open_file(&link_path).is_none(),
                "open_file must refuse symlink"
            );
            assert!(
                !controller.open_reference(&link_path),
                "open_reference must refuse symlink"
            );
            let _ = fs::remove_file(&link_path);
        }

        let edit_id = controller.open_file(&edit_path).expect("open edit.ass");
        let ref_id = controller.open_file(&ref_path).expect("open ref.ass");
        assert!(controller.select_tab(0));
        assert_eq!(controller.workspace().editing_target(), Some(edit_id));

        assert!(controller.show_preview());
        assert!(controller.reference_dock_open());
        assert!(controller.reference_linked());
        assert_eq!(controller.reference_match_status(), "Match 1 of 2");
        assert_eq!(controller.reference_row(), Some(0));

        assert!(controller.step_reference_match(1));
        assert_eq!(controller.reference_match_status(), "Match 2 of 2");
        assert_eq!(controller.reference_row(), Some(2));

        controller.focus_grid(FocusedGrid::Editing);
        assert!(controller.press_grid_nav(FocusedGrid::Editing, 1, false));
        assert_eq!(controller.reference_match_status(), "Match 1 of 1");
        assert_eq!(controller.reference_row(), Some(2));

        controller.set_reference_linked(false);
        assert!(!controller.reference_linked());
        assert!(controller.reference_match_status().is_empty());

        controller.focus_grid(FocusedGrid::Reference);
        assert!(controller.press_grid_nav(FocusedGrid::Reference, 1, false));
        assert_eq!(controller.reference_row(), Some(3));

        controller.set_clipboard("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,injected");
        assert!(!controller.paste_into_focused_grid());
        assert_eq!(
            controller.reference_panel_title(),
            "Reference (protected, read-only): ref.ass"
        );
        assert!(
            controller
                .session(ref_id)
                .expect("reference session")
                .is_protected()
        );
        assert_eq!(
            controller
                .session(ref_id)
                .expect("reference session")
                .document()
                .lines()
                .count(),
            5
        );

        controller.focus_grid(FocusedGrid::Editing);
        assert!(controller.editor_commit_text("e2-edited"));
        assert!(controller.editor_undo());
        assert_eq!(controller.replace_all_tabs("r3", "mutated"), 0);
        assert!(controller.press_grid_nav(FocusedGrid::Editing, 1, false));
        assert_eq!(controller.reference_row(), Some(3));

        let menu = controller.open_panel_options_menu();
        assert!(
            menu.iter()
                .any(|entry| entry.id == "panelOptionsClose" && entry.enabled)
        );
        controller.close_reference();
        assert_eq!(controller.reference_row(), None);
        assert!(!controller.reference_dock_open());
        assert_eq!(controller.tab(1), Some(ref_id));
        assert!(
            !controller
                .session(ref_id)
                .expect("reference tab still open")
                .is_protected()
        );

        assert_eq!(fs::read(&edit_path).expect("read edit.ass"), edit_before);
        assert_eq!(fs::read(&ref_path).expect("read ref.ass"), ref_before);
        let _ = fs::remove_dir_all(&dir);
    }
}
