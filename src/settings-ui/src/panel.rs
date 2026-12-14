use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_settings::{
    CATALOGUE_PAGES, CATALOGUE_ROWS, CatalogueSearchResult, PluginCatalogueRow, SetError,
    SettingLink, SettingValue, WindowId, apply_notice_ftl, catalogue_description, catalogue_label,
    catalogue_page_of, catalogue_projectable, catalogue_section_of, find_options_binding,
    find_setting, ids, options_page_of_id, parse_setting_link, search_catalogue,
};
use hikari_shell::keymap_data::{
    FIRST_SCRIPT_HOTKEY_ID, Hotkey, HotkeyAnswer, HotkeyFilterMode, HotkeyKey, HotkeyMap,
    HotkeySourceFilter, default_hotkeys,
};
use hikari_shell::{
    AppLinkRouter, CommandDescriptor, CommandRegistry, HotkeyCaptureConflict, HotkeyCaptureMode,
    HotkeyCapturePopup, HotkeyCaptureRequest, HotkeyWindow, I18nEntity, Keymap, KeymapHandle,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, PanelRegistrationStore,
    SettingsChanged, SettingsEntity, SettingsHandle, SettingsPageId, SettingsPageMeta,
    SettingsPageRegistry, SettingsPageState, SettingsTab, active_theme, colour_to_rgba,
    default_menu_bar, hotkey_id_of, hotkey_name, is_retired_hotkey, panel_padding_px,
};
use serde_json::json;

use crate::shortcuts::{CustomShortcutRow, ShortcutListItem, ShortcutsEditor, ShortcutsListModel};

use crate::sidebar::{
    SIDEBAR_CHEVRON_GAP_PX, SIDEBAR_CHEVRON_WIDTH_PX, SIDEBAR_ICON_GAP_PX, SIDEBAR_ICON_WIDTH_PX,
    SIDEBAR_ROW_HEIGHT_PX, SIDEBAR_ROW_PAD_X_PX, SIDEBAR_ROW_PAD_Y_PX, SIDEBAR_WIDTH_PX,
    SidebarEntry, SidebarEntryKind, SidebarRowGeometry, build_sidebar_entries,
    compute_sidebar_geometry, parent_page_of,
};
use crate::sync::install_settings_live_sync;

pub const SETTINGS_PANEL_NAME: &str = "settings";
pub const SETTINGS_COMMAND_ID: &str = "GLOBAL_SETTINGS";
pub const SETTINGS_LINK_HOST: &str = "settings";

const TAG_BUTTON_SLOT_IDS: [&str; 20] = [
    ids::EDITOR_TAG_BUTTON1,
    ids::EDITOR_TAG_BUTTON2,
    ids::EDITOR_TAG_BUTTON3,
    ids::EDITOR_TAG_BUTTON4,
    ids::EDITOR_TAG_BUTTON5,
    ids::EDITOR_TAG_BUTTON6,
    ids::EDITOR_TAG_BUTTON7,
    ids::EDITOR_TAG_BUTTON8,
    ids::EDITOR_TAG_BUTTON9,
    ids::EDITOR_TAG_BUTTON10,
    ids::EDITOR_TAG_BUTTON11,
    ids::EDITOR_TAG_BUTTON12,
    ids::EDITOR_TAG_BUTTON13,
    ids::EDITOR_TAG_BUTTON14,
    ids::EDITOR_TAG_BUTTON15,
    ids::EDITOR_TAG_BUTTON16,
    ids::EDITOR_TAG_BUTTON17,
    ids::EDITOR_TAG_BUTTON18,
    ids::EDITOR_TAG_BUTTON19,
    ids::EDITOR_TAG_BUTTON20,
];

/// Most recent `hikarisub://settings[...]` link routed through [`AppLinkRouter`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsLinkTarget {
    pub pending: Option<SettingLink>,
}

impl Global for SettingsLinkTarget {}

/// One rendered built-in setting row in the Settings content pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleSettingRow {
    pub id: String,
    pub section: String,
    pub label: String,
    pub description: String,
    pub value: SettingValue,
    pub is_modified: bool,
    pub projectable: bool,
    pub next_open_notice: bool,
    pub apply_notice_ftl: Option<&'static str>,
}

fn is_known_settings_page(page_id: &str, cx: &App) -> bool {
    CATALOGUE_PAGES.iter().any(|p| p.id == page_id)
        || cx
            .try_global::<SettingsPageRegistry>()
            .is_some_and(|reg| reg.list().iter().any(|meta| meta.id.as_str() == page_id))
}

/// Interactive Settings panel with `#1658` fixed-geometry sidebar, search, Yours/Project scope,
/// external `SettingsPageRegistration` hosting, and `#1698` live `SettingsEntity` bindings.
pub struct SettingsPanelView {
    focus_handle: FocusHandle,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    page_state: Entity<SettingsPageState>,
    external_views: HashMap<SettingsPageId, AnyView>,
    active_page: String,
    active_section: Option<String>,
    expanded_pages: BTreeSet<String>,
    hovered_row: Option<String>,
    search_query: String,
    search_result: Option<CatalogueSearchResult>,
    plugin_rows: Vec<PluginCatalogueRow>,
    shortcuts_model: Option<ShortcutsListModel>,
    shortcuts_editor: ShortcutsEditor,
    shortcuts_capture: Entity<HotkeyCapturePopup>,
    custom_shortcuts: Vec<CustomShortcutRow>,
    last_row_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    last_label_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    last_shortcut_header_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    last_shortcut_command_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for SettingsPanelView {}

impl Focusable for SettingsPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsPanelView {
    pub fn new(
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let page_state = cx.new(|_| SettingsPageState {
            tab: SettingsTab::Yours,
            project_root: None,
            search_query: String::new(),
            focus_section: None,
            focus_setting: None,
        });

        let shortcuts_capture = cx.new(|cx| HotkeyCapturePopup::new(i18n.clone(), cx));

        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe(&settings, |this, _, _event: &SettingsChanged, cx| {
                if !this.search_query.is_empty() {
                    let query = this.search_query.clone();
                    this.recompute_search(&query, cx);
                }
                if this.shortcuts_model.is_some() {
                    this.refresh_shortcuts_model(cx);
                }
                cx.notify();
            }),
        );
        subscriptions.push(cx.observe(&i18n, |this, _, cx| {
            if !this.search_query.is_empty() {
                let query = this.search_query.clone();
                this.recompute_search(&query, cx);
            }
            if this.shortcuts_model.is_some() {
                this.refresh_shortcuts_model(cx);
            }
            cx.notify();
        }));

        let saved_page = settings
            .read(cx)
            .text(ids::WORKSPACE_SETTINGS_PAGE, WindowId(0));
        let initial_page = if !saved_page.is_empty() && is_known_settings_page(&saved_page, cx) {
            saved_page
        } else {
            "general".to_owned()
        };

        let mut expanded_pages = BTreeSet::new();
        expanded_pages.insert(initial_page.clone());

        let mut view = Self {
            focus_handle: cx.focus_handle(),
            settings,
            i18n,
            page_state,
            external_views: HashMap::new(),
            active_page: initial_page,
            active_section: None,
            expanded_pages,
            hovered_row: None,
            search_query: String::new(),
            search_result: None,
            plugin_rows: Vec::new(),
            shortcuts_model: None,
            shortcuts_editor: ShortcutsEditor::new(),
            shortcuts_capture,
            custom_shortcuts: Vec::new(),
            last_row_bounds: Rc::new(RefCell::new(HashMap::new())),
            last_label_bounds: Rc::new(RefCell::new(HashMap::new())),
            last_shortcut_header_bounds: Rc::new(RefCell::new(HashMap::new())),
            last_shortcut_command_bounds: Rc::new(RefCell::new(HashMap::new())),
            _subscriptions: subscriptions,
        };

        let pending = cx
            .try_global::<SettingsLinkTarget>()
            .and_then(|target| target.pending.clone());
        if let Some(link) = pending {
            view.open_link(&link, cx);
            if cx.has_global::<SettingsLinkTarget>() {
                cx.update_global::<SettingsLinkTarget, _>(|target, _| target.pending = None);
            }
        }
        view
    }

    pub fn page_state(&self) -> &Entity<SettingsPageState> {
        &self.page_state
    }

    pub fn set_project_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.page_state.update(cx, |state, cx| {
            if state.project_root != root {
                state.project_root = root;
                cx.notify();
            }
        });
    }

    pub fn active_page(&self) -> &str {
        &self.active_page
    }

    pub fn active_page_title(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        let page_id = self.active_page.as_str();
        CATALOGUE_PAGES
            .iter()
            .find(|p| p.id == page_id)
            .map(|p| i18n.get(p.name_ftl).into_owned())
            .or_else(|| {
                cx.try_global::<SettingsPageRegistry>().and_then(|reg| {
                    reg.list()
                        .into_iter()
                        .find(|meta| meta.id.as_str() == page_id)
                        .map(|meta| i18n.get(meta.title_ftl.as_ref()).into_owned())
                })
            })
            .unwrap_or_else(|| self.active_page.clone())
    }

    pub fn active_section(&self) -> Option<&str> {
        self.active_section.as_deref()
    }

    pub fn tab(&self, cx: &App) -> SettingsTab {
        self.page_state.read(cx).tab
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn search_result(&self) -> Option<&CatalogueSearchResult> {
        self.search_result.as_ref()
    }

    pub fn set_plugin_rows(&mut self, rows: Vec<PluginCatalogueRow>, cx: &mut Context<Self>) {
        self.plugin_rows = rows;
        if !self.search_query.is_empty() {
            let query = self.search_query.clone();
            self.recompute_search(&query, cx);
        }
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if self.page_state.read(cx).tab == tab {
            return;
        }
        self.page_state.update(cx, |state, cx| {
            state.tab = tab;
            cx.notify();
        });
        if !self.search_query.is_empty() {
            let query = self.search_query.clone();
            self.recompute_search(&query, cx);
        }
        let entries = self.sidebar_entries(cx);
        let active_visible = entries.iter().any(|entry| match &entry.kind {
            SidebarEntryKind::Page { page_id, .. } => page_id == &self.active_page,
            SidebarEntryKind::Section { .. } => false,
        });
        if !active_visible
            && let Some(first_page) = entries.iter().find_map(|entry| match &entry.kind {
                SidebarEntryKind::Page { page_id, .. } => Some(page_id.clone()),
                SidebarEntryKind::Section { .. } => None,
            })
        {
            self.active_page = first_page;
            self.active_section = None;
        }
        cx.notify();
    }

    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        let query = query.into();
        self.search_query = query.clone();
        self.page_state.update(cx, |state, cx| {
            state.search_query = query.clone();
            cx.notify();
        });
        if query.trim().is_empty() {
            self.search_result = None;
        } else {
            self.recompute_search(&query, cx);
        }
        if let Some(model) = self.shortcuts_model.as_mut() {
            model.set_search_query(query);
        }
        cx.notify();
    }

    pub fn select_page(&mut self, page_id: &str, cx: &mut Context<Self>) {
        self.active_page = page_id.to_owned();
        self.active_section = None;
        self.expanded_pages.insert(page_id.to_owned());
        self.persist_active_page(page_id, cx);
        self.page_state.update(cx, |state, cx| {
            state.focus_section = None;
            state.focus_setting = None;
            cx.notify();
        });
        cx.notify();
    }

    pub fn select_section(&mut self, section_id: &str, cx: &mut Context<Self>) {
        let page_id = parent_page_of(section_id).to_owned();
        self.active_page = page_id.clone();
        self.active_section = Some(section_id.to_owned());
        self.expanded_pages.insert(page_id.clone());
        self.persist_active_page(&page_id, cx);
        self.page_state.update(cx, |state, cx| {
            state.focus_section = Some(section_id.to_owned());
            state.focus_setting = None;
            cx.notify();
        });
        cx.notify();
    }

    fn persist_active_page(&self, page_id: &str, cx: &mut Context<Self>) {
        if !is_known_settings_page(page_id, cx) {
            return;
        }
        let current = self
            .settings
            .read(cx)
            .text(ids::WORKSPACE_SETTINGS_PAGE, WindowId(0));
        if current != page_id {
            let _ = self.settings.update(cx, |settings, cx| {
                settings.set(
                    ids::WORKSPACE_SETTINGS_PAGE,
                    SettingValue::Text(page_id.to_owned()),
                    cx,
                )
            });
        }
    }

    pub fn toggle_page_expanded(&mut self, page_id: &str, cx: &mut Context<Self>) {
        if !self.expanded_pages.remove(page_id) {
            self.expanded_pages.insert(page_id.to_owned());
        }
        cx.notify();
    }

    pub fn set_hovered_row(&mut self, row_id: Option<String>, cx: &mut Context<Self>) {
        if self.hovered_row != row_id {
            self.hovered_row = row_id;
            cx.notify();
        }
    }

    /// Navigates to the scope, page, section, and setting named by a parsed `hikarisub://settings` link.
    pub fn open_link(&mut self, link: &SettingLink, cx: &mut Context<Self>) {
        let target_tab = if link.project {
            SettingsTab::Project
        } else {
            SettingsTab::Yours
        };
        self.set_tab(target_tab, cx);
        if link.setting.is_empty() {
            return;
        }

        let section = catalogue_section_of(&link.setting);
        let page = catalogue_page_of(&link.setting);
        if !page.is_empty() {
            self.active_page = page.to_owned();
            self.active_section = if section.is_empty() {
                None
            } else {
                Some(section.to_owned())
            };
            self.expanded_pages.insert(page.to_owned());
        } else if let Some((ext_page, ext_sec)) = self.find_external_setting(&link.setting, cx) {
            self.active_page = ext_page.clone();
            self.active_section = Some(ext_sec.clone());
            self.expanded_pages.insert(ext_page);
        }

        let focus_section = self.active_section.clone();
        let focus_setting = Some(link.setting.clone());
        self.page_state.update(cx, |state, cx| {
            state.focus_section = focus_section;
            state.focus_setting = focus_setting;
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_setting(
        &mut self,
        id: &str,
        value: SettingValue,
        cx: &mut Context<Self>,
    ) -> Result<(), SetError> {
        self.settings
            .update(cx, |entity, cx| entity.set(id, value, cx))
    }

    pub fn reset_setting(&mut self, id: &str, cx: &mut Context<Self>) {
        self.settings.update(cx, |entity, cx| entity.reset(id, cx));
    }

    /// Resets every setting belonging to `page_id` alone without touching other pages.
    pub fn reset_page(&mut self, page_id: &str, cx: &mut Context<Self>) {
        let mut to_reset: Vec<&'static str> = CATALOGUE_ROWS
            .iter()
            .filter(|row| parent_page_of(row.section) == page_id)
            .map(|row| row.setting)
            .collect();
        if let Some(options_page) = options_page_of_id(page_id) {
            for binding in hikari_settings::options_bindings() {
                if binding.page == options_page && !to_reset.contains(&binding.setting) {
                    to_reset.push(binding.setting);
                }
                if binding.page == options_page
                    && !binding.size_setting.is_empty()
                    && !to_reset.contains(&binding.size_setting)
                {
                    to_reset.push(binding.size_setting);
                }
            }
        }
        if page_id == "lineEditor" {
            if !to_reset.contains(&ids::EDITOR_TAG_BUTTONS) {
                to_reset.push(ids::EDITOR_TAG_BUTTONS);
            }
            for slot in TAG_BUTTON_SLOT_IDS {
                if !to_reset.contains(&slot) {
                    to_reset.push(slot);
                }
            }
        }
        if page_id == "hotkeys" {
            if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
                keymap.update(cx, |km, cx| km.reset_all_to_defaults(cx));
            }
            let existing_overrides = self.settings.read(cx).hotkey_overrides();
            let removals: Vec<(String, String, Option<String>)> = existing_overrides
                .into_iter()
                .map(|ov| (ov.window, ov.action, None))
                .collect();
            self.settings.update(cx, |entity, cx| {
                let _ = entity.apply_hotkey_overrides(&removals, cx);
                let _ = entity.set_automation_hotkeys(&[], cx);
                entity.reset(ids::SHORTCUTS_HOTKEYS, cx);
                entity.reset(ids::SHORTCUTS_AUDIO_HOTKEYS, cx);
            });
            self.begin_shortcuts_options(cx);
            if self.shortcuts_model.is_some() {
                self.refresh_shortcuts_model(cx);
            }
            cx.notify();
            return;
        }
        self.settings.update(cx, |entity, cx| {
            for id in to_reset {
                entity.reset(id, cx);
            }
        });
    }

    /// Returns the active configured Line editor tag button slots (`0..=20`) shown on the Line editor page.
    pub fn tag_button_slots(&self, cx: &App) -> Vec<String> {
        let settings = self.settings.read(cx);
        let count = settings
            .integer(ids::EDITOR_TAG_BUTTONS, WindowId(0))
            .clamp(0, TAG_BUTTON_SLOT_IDS.len() as i64) as usize;
        TAG_BUTTON_SLOT_IDS[..count]
            .iter()
            .map(|id| settings.text(id, WindowId(0)))
            .collect()
    }

    pub fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.settings.update(cx, |entity, cx| entity.reset_all(cx));
    }

    /// Returns the merged ordered sidebar tree entries for the current tab and search state.
    pub fn sidebar_entries(&self, cx: &App) -> Vec<SidebarEntry> {
        let external_pages = self.external_page_metas(cx);
        let tab = self.page_state.read(cx).tab;
        let i18n = self.i18n.read(cx);
        build_sidebar_entries(
            i18n.runtime(),
            &external_pages,
            tab,
            &self.expanded_pages,
            self.search_result.as_ref(),
        )
    }

    /// Computes fixed-height sidebar row geometry (`#1658`) independent of hover or selection.
    pub fn sidebar_geometry(&self, cx: &App) -> Vec<SidebarRowGeometry> {
        let entries = self.sidebar_entries(cx);
        compute_sidebar_geometry(&entries, SIDEBAR_WIDTH_PX)
    }

    /// Last laid-out GPUI bounds recorded for each sidebar row ID during `render`.
    pub fn rendered_row_bounds(&self) -> HashMap<String, Bounds<Pixels>> {
        self.last_row_bounds.borrow().clone()
    }

    /// Last laid-out GPUI bounds recorded for each sidebar label during `render`.
    pub fn rendered_label_bounds(&self) -> HashMap<String, Bounds<Pixels>> {
        self.last_label_bounds.borrow().clone()
    }

    /// Built-in setting rows visible on the active page (including `#1672` video controls).
    pub fn visible_rows_for_active_page(&self, cx: &App) -> Vec<VisibleSettingRow> {
        let tab = self.page_state.read(cx).tab;
        let i18n = self.i18n.read(cx);
        let tr = |id: &'static str| i18n.runtime().get(id);
        let settings = self.settings.read(cx);
        let modified: BTreeSet<&'static str> = settings
            .modified_setting_ids(WindowId(0))
            .into_iter()
            .collect();

        let mut rows = Vec::new();
        for row in CATALOGUE_ROWS {
            if matches!(
                row.setting,
                ids::VIDEO_PLAYBACK_PLAYER | ids::VIDEO_SUBTITLE_PROVIDER
            ) {
                continue;
            }
            if parent_page_of(row.section) != self.active_page {
                continue;
            }
            if let Some(sec) = &self.active_section
                && row.section != sec
            {
                continue;
            }
            let proj = catalogue_projectable(row.setting);
            if tab == SettingsTab::Project && !proj {
                continue;
            }
            if let Some(search) = &self.search_result
                && !search.settings.contains(row.setting)
            {
                continue;
            }
            let notice = apply_notice_ftl(row.setting);
            rows.push(VisibleSettingRow {
                id: row.setting.to_owned(),
                section: row.section.to_owned(),
                label: catalogue_label(row.setting, &tr),
                description: catalogue_description(row.setting, &tr),
                value: settings.value(row.setting, WindowId(0)),
                is_modified: modified.contains(row.setting),
                projectable: proj,
                next_open_notice: notice.is_some(),
                apply_notice_ftl: notice,
            });
        }

        rows
    }

    pub fn has_built_external_page(&self, page_id: &str) -> bool {
        self.external_views
            .contains_key(&SettingsPageId::new(page_id.to_owned()))
    }

    /// Returns the lazily built `#1576` Settings › Shortcuts model with per-menu and per-group headers.
    pub fn shortcuts_model(&mut self, cx: &App) -> &ShortcutsListModel {
        self.ensure_shortcuts_model(cx);
        self.shortcuts_model
            .as_ref()
            .expect("shortcuts_model initialized")
    }

    pub fn set_custom_shortcuts(&mut self, rows: Vec<CustomShortcutRow>, cx: &mut Context<Self>) {
        self.custom_shortcuts = rows;
        if self.shortcuts_model.is_some() {
            self.refresh_shortcuts_model(cx);
        }
        cx.notify();
    }

    pub fn set_shortcut_context_filter(
        &mut self,
        filter: Option<HotkeyWindow>,
        cx: &mut Context<Self>,
    ) {
        self.ensure_shortcuts_model(cx);
        if let Some(model) = self.shortcuts_model.as_mut() {
            model.set_context_filter(filter);
        }
        cx.notify();
    }

    /// Selects a visible shortcut item only when it is a command row; headers cannot be selected (`#1576`).
    pub fn select_shortcut_item(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_model(cx);
        let changed = self
            .shortcuts_model
            .as_mut()
            .is_some_and(|model| model.select_item(index));
        if changed {
            cx.notify();
        }
        changed
    }

    /// Begins editing a visible shortcut item only when it is a command row; headers cannot be edited (`#1576`).
    pub fn begin_edit_shortcut_item(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_model(cx);
        let changed = self
            .shortcuts_model
            .as_mut()
            .is_some_and(|model| model.begin_edit(index));
        if changed {
            cx.notify();
        }
        changed
    }

    /// Moves shortcut keyboard selection forward, skipping all group headers (`#1576`).
    pub fn select_next_shortcut(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        self.ensure_shortcuts_model(cx);
        let next = self
            .shortcuts_model
            .as_mut()
            .and_then(ShortcutsListModel::select_next);
        cx.notify();
        next
    }

    /// Moves shortcut keyboard selection backward, skipping all group headers (`#1576`).
    pub fn select_previous_shortcut(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        self.ensure_shortcuts_model(cx);
        let prev = self
            .shortcuts_model
            .as_mut()
            .and_then(ShortcutsListModel::select_previous);
        cx.notify();
        prev
    }

    /// Last laid-out GPUI bounds recorded for visible shortcut group headers during `render`.
    pub fn last_shortcut_header_bounds(&self) -> HashMap<String, Bounds<Pixels>> {
        self.last_shortcut_header_bounds.borrow().clone()
    }

    /// Last laid-out GPUI bounds recorded for visible shortcut command rows during `render`.
    pub fn last_shortcut_command_bounds(&self) -> HashMap<String, Bounds<Pixels>> {
        self.last_shortcut_command_bounds.borrow().clone()
    }

    /// Returns the anchored shortcut capture popup hosted inside Settings › Shortcuts.
    pub fn shortcuts_capture_popup(&self) -> &Entity<HotkeyCapturePopup> {
        &self.shortcuts_capture
    }

    /// Returns the interactive, undoable Settings › Shortcuts editor, initializing it lazily if needed.
    pub fn shortcuts_editor(&mut self, cx: &App) -> &ShortcutsEditor {
        self.ensure_shortcuts_editor(cx);
        &self.shortcuts_editor
    }

    /// Starts or reloads an editing session in Settings › Shortcuts from the live keymap and saved scripts.
    pub fn begin_shortcuts_options(&mut self, cx: &mut Context<Self>) {
        let mut live = self.live_hotkey_map(cx);
        let script_map = self.saved_script_hotkey_map(cx);
        for (k, v) in script_map {
            live.insert(k, v);
        }
        self.shortcuts_editor
            .begin_options(&live, &default_menu_bar());
        cx.notify();
    }

    /// Commits pending Settings › Shortcuts edits to [`KeymapHandle`] and [`SettingsEntity`].
    pub fn commit_shortcuts_options(&mut self, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_editor(cx);
        let Some(next_map) = self.shortcuts_editor.commit() else {
            return false;
        };
        self.install_hotkey_map(next_map, cx);
        true
    }

    pub fn set_shortcuts_filter_mode(&mut self, mode: HotkeyFilterMode, cx: &mut Context<Self>) {
        self.ensure_shortcuts_editor(cx);
        self.shortcuts_editor.filter(mode);
        cx.notify();
    }

    pub fn set_shortcuts_source_filter(
        &mut self,
        source: HotkeySourceFilter,
        cx: &mut Context<Self>,
    ) {
        self.ensure_shortcuts_editor(cx);
        self.shortcuts_editor.filter_source(source);
        cx.notify();
    }

    pub fn set_shortcuts_conflicts_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.ensure_shortcuts_editor(cx);
        self.shortcuts_editor.filter_conflicts(on);
        cx.notify();
    }

    pub fn set_shortcuts_search(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.ensure_shortcuts_editor(cx);
        self.shortcuts_editor.search(query);
        cx.notify();
    }

    pub fn select_shortcut_editor_row(&mut self, position: Option<usize>, cx: &mut Context<Self>) {
        self.ensure_shortcuts_editor(cx);
        self.shortcuts_editor.select(position);
        cx.notify();
    }

    pub fn toggle_shortcut_gutter_block(&mut self, position: isize, cx: &mut Context<Self>) {
        self.ensure_shortcuts_editor(cx);
        self.shortcuts_editor.toggle_block(position);
        cx.notify();
    }

    /// Opens the anchored [`HotkeyCapturePopup`] to map a shortcut for the selected editor row.
    pub fn open_shortcut_map_capture(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ensure_shortcuts_editor(cx);
        let Some(row) = self.shortcuts_editor.selected_row() else {
            return false;
        };
        let action_name = self
            .shortcuts_editor
            .selected_map_name()
            .unwrap_or(&row.name)
            .to_owned();
        let default_window = row.key.window;
        let offer_windows = self.shortcuts_editor.selected_offers_windows();
        let command_id = (row.key.id < FIRST_SCRIPT_HOTKEY_ID).then_some(row.key.id);
        let panel_weak = cx.entity().downgrade();
        let capture = self.shortcuts_capture.clone();
        capture.update(cx, |popup, cx| {
            popup.open(
                HotkeyCaptureRequest {
                    action_name,
                    default_window,
                    offer_windows,
                    command_id,
                    mode: HotkeyCaptureMode::Anchored(Point {
                        x: px(24.0),
                        y: px(64.0),
                    }),
                    on_capture: Some(Box::new(move |accel, chosen_window, popup, cx| {
                        let conflict = panel_weak.upgrade().and_then(|panel| {
                            panel.update(cx, |p, _| {
                                p.shortcuts_editor.map_conflict(&accel, chosen_window)
                            })
                        });
                        if let Some(conflict) = conflict {
                            let panel_answer = panel_weak.clone();
                            let accel_answer = accel.clone();
                            popup.ask(
                                HotkeyCaptureConflict::from(&conflict),
                                Box::new(move |answer, cx| {
                                    if let Some(panel) = panel_answer.upgrade() {
                                        panel.update(cx, |p, cx| {
                                            p.apply_shortcut_map(
                                                &accel_answer,
                                                chosen_window,
                                                answer,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                                cx,
                            );
                        } else if let Some(panel) = panel_weak.upgrade() {
                            panel.update(cx, |p, cx| {
                                p.apply_shortcut_map(
                                    &accel,
                                    chosen_window,
                                    HotkeyAnswer::Cancel,
                                    cx,
                                );
                            });
                        }
                    })),
                    on_clear: None,
                },
                window,
                cx,
            );
        });
        cx.notify();
        true
    }

    /// Applies a captured shortcut (with optional conflict resolution answer) to the selected row and live keymap.
    pub fn apply_shortcut_map(
        &mut self,
        accel: &str,
        window: HotkeyWindow,
        answer: HotkeyAnswer,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ensure_shortcuts_editor(cx);
        if !self.shortcuts_editor.map(accel, window, answer) {
            return false;
        }
        let snapshot = self.shortcuts_editor.snapshot_current_map();
        self.install_hotkey_map(snapshot, cx);
        true
    }

    /// Restores the selected row in Settings › Shortcuts to its built-in default binding.
    pub fn restore_selected_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_editor(cx);
        if !self.shortcuts_editor.restore_selected() {
            return false;
        }
        let snapshot = self.shortcuts_editor.snapshot_current_map();
        self.install_hotkey_map(snapshot, cx);
        true
    }

    /// Clears the shortcut binding of the selected row in Settings › Shortcuts.
    pub fn remove_selected_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_editor(cx);
        if !self.shortcuts_editor.remove_selected() {
            return false;
        }
        let snapshot = self.shortcuts_editor.snapshot_current_map();
        self.install_hotkey_map(snapshot, cx);
        true
    }

    pub fn undo_shortcut_edit(&mut self, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_editor(cx);
        if !self.shortcuts_editor.undo() {
            return false;
        }
        let snapshot = self.shortcuts_editor.snapshot_current_map();
        self.install_hotkey_map(snapshot, cx);
        true
    }

    pub fn redo_shortcut_edit(&mut self, cx: &mut Context<Self>) -> bool {
        self.ensure_shortcuts_editor(cx);
        if !self.shortcuts_editor.redo() {
            return false;
        }
        let snapshot = self.shortcuts_editor.snapshot_current_map();
        self.install_hotkey_map(snapshot, cx);
        true
    }

    fn ensure_shortcuts_editor(&mut self, cx: &App) {
        if !self.shortcuts_editor.is_active() {
            let mut live = self.live_hotkey_map(cx);
            for (k, v) in self.saved_script_hotkey_map(cx) {
                live.insert(k, v);
            }
            self.shortcuts_editor
                .begin_options(&live, &default_menu_bar());
        }
    }

    fn live_hotkey_map(&self, cx: &App) -> HotkeyMap {
        if let Some(keymap) = cx.try_global::<KeymapHandle>() {
            return keymap.0.read(cx).hotkey_map().clone();
        }
        let mut map = default_hotkeys();
        for ov in self.settings.read(cx).hotkey_overrides() {
            let Some(window) = HotkeyWindow::from_toml_table_name(&ov.window) else {
                continue;
            };
            let Some(id) = ov
                .action
                .parse::<i32>()
                .ok()
                .or_else(|| hotkey_id_of(&ov.action))
            else {
                continue;
            };
            if is_retired_hotkey(id) {
                continue;
            }
            let key = HotkeyKey { id, window };
            if ov.shortcut.trim().is_empty() {
                map.remove(&key);
            } else {
                map.insert(
                    key,
                    Hotkey {
                        name: hotkey_name(id)
                            .map(str::to_owned)
                            .unwrap_or_else(|| ov.action.clone()),
                        accel: ov.shortcut,
                    },
                );
            }
        }
        map
    }

    fn saved_script_hotkey_map(&self, cx: &App) -> HotkeyMap {
        let mut out = HotkeyMap::new();
        for (offset, entry) in self
            .settings
            .read(cx)
            .automation_hotkeys()
            .into_iter()
            .enumerate()
        {
            if entry.shortcut.trim().is_empty() {
                continue;
            }
            let window =
                HotkeyWindow::from_toml_table_name(&entry.window).unwrap_or(HotkeyWindow::Global);
            let name = if entry.name.is_empty() {
                entry.id.clone()
            } else {
                entry.name.clone()
            };
            let accel = if entry.shortcut.contains('+') && !entry.shortcut.starts_with("Num ") {
                hikari_shell::accel_of_portable(&entry.shortcut)
            } else {
                entry.shortcut
            };
            out.insert(
                HotkeyKey {
                    id: FIRST_SCRIPT_HOTKEY_ID + offset as i32,
                    window,
                },
                Hotkey { name, accel },
            );
        }
        out
    }

    fn install_hotkey_map(&mut self, next_map: HotkeyMap, cx: &mut Context<Self>) {
        let builtin_only: HotkeyMap = next_map
            .into_iter()
            .filter(|(k, _)| k.id < FIRST_SCRIPT_HOTKEY_ID)
            .collect();
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            keymap.update(cx, |km, cx| {
                km.apply_hotkey_map(builtin_only, cx);
            });
        }
        if self.shortcuts_model.is_some() {
            self.refresh_shortcuts_model(cx);
        }
        cx.notify();
    }

    fn ensure_shortcuts_model(&mut self, cx: &App) {
        if self.shortcuts_model.is_none() {
            self.refresh_shortcuts_model(cx);
        }
    }

    fn refresh_shortcuts_model(&mut self, cx: &App) {
        let prev_filter = self
            .shortcuts_model
            .as_ref()
            .and_then(ShortcutsListModel::context_filter);
        let settings = self.settings.read(cx);
        let mut keymap = Keymap::with_defaults();
        keymap.apply_overrides(&settings.hotkey_overrides());
        keymap.apply_automation_hotkeys(&settings.automation_hotkeys());
        let i18n = self.i18n.read(cx);
        let mut model =
            ShortcutsListModel::build(&default_menu_bar(), &keymap, &self.custom_shortcuts, |id| {
                i18n.runtime().get(id).into_owned()
            });
        model.set_context_filter(prev_filter);
        model.set_search_query(self.search_query.clone());
        self.shortcuts_model = Some(model);
    }

    fn external_page_metas(&self, cx: &App) -> Vec<SettingsPageMeta> {
        cx.try_global::<SettingsPageRegistry>()
            .map(|reg| reg.list())
            .unwrap_or_default()
    }

    fn find_external_setting(&self, setting_id: &str, cx: &App) -> Option<(String, String)> {
        for page in self.external_page_metas(cx) {
            for sec in page.sections {
                if sec.setting_ids.iter().any(|id| id.as_ref() == setting_id) {
                    return Some((page.id.as_str().to_owned(), sec.id.as_ref().to_owned()));
                }
            }
        }
        None
    }

    fn recompute_search(&mut self, query: &str, cx: &App) {
        let project = self.page_state.read(cx).tab == SettingsTab::Project;
        let changed = self.settings.read(cx).modified_setting_ids(WindowId(0));
        let i18n = self.i18n.read(cx);
        let tr = |id: &'static str| i18n.runtime().get(id);
        let mut res = search_catalogue(query, &self.plugin_rows, &changed, project, &tr);

        let lower_words: Vec<String> = query
            .split_whitespace()
            .filter(|t| *t != "@modified" && !t.starts_with("@plugin:"))
            .map(str::to_lowercase)
            .collect();
        if res.plugin.is_empty() {
            for ext in self.external_page_metas(cx) {
                if project && !ext.supports_project_tab {
                    continue;
                }
                let page_title = i18n.runtime().get(ext.title_ftl.as_ref()).to_lowercase();
                for sec in &ext.sections {
                    if project && !sec.project {
                        continue;
                    }
                    let sec_title = i18n.runtime().get(sec.title_ftl.as_ref()).to_lowercase();
                    let sec_kw = sec
                        .keywords_ftl
                        .as_ref()
                        .map(|k| i18n.runtime().get(k.as_ref()).to_lowercase())
                        .unwrap_or_default();
                    for sid in &sec.setting_ids {
                        if res.settings.contains(sid.as_ref()) {
                            continue;
                        }
                        if res.modified && !changed.iter().any(|c| *c == sid.as_ref()) {
                            continue;
                        }
                        let sid_lower = sid.to_lowercase();
                        let matched = lower_words.iter().all(|w| {
                            sid_lower.contains(w)
                                || sec_title.contains(w)
                                || sec_kw.contains(w)
                                || page_title.contains(w)
                        });
                        if matched {
                            res.settings.insert(sid.as_ref().to_owned());
                            *res.sections.entry(sec.id.as_ref().to_owned()).or_insert(0) += 1;
                            *res.pages.entry(ext.id.as_str().to_owned()).or_insert(0) += 1;
                            res.count += 1;
                        }
                    }
                }
            }
        }
        self.search_result = Some(res);
    }

    fn ensure_external_view(
        &mut self,
        page_id: &SettingsPageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if let Some(existing) = self.external_views.get(page_id) {
            return Some(existing.clone());
        }
        let state = self.page_state.clone();
        let built = SettingsPageRegistry::build_global(page_id, state, window, cx)?;
        self.external_views.insert(page_id.clone(), built.clone());
        Some(built)
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let panel_bg = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let hover_bg = colour_to_rgba(roles.hover());
        let select_bg = colour_to_rgba(roles.select());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let field_bg = colour_to_rgba(roles.field());

        let i18n = self.i18n.read(cx);
        let dir = i18n.direction();
        let yours_label = i18n.get("options-yours").into_owned();
        let project_label = i18n.get("options-project").into_owned();
        let search_placeholder = i18n.get("options-search-settings").into_owned();
        let current_tab = self.page_state.read(cx).tab;
        let entries = self.sidebar_entries(cx);

        self.last_row_bounds.borrow_mut().clear();
        self.last_label_bounds.borrow_mut().clear();

        let search_display = if self.search_query.is_empty() {
            search_placeholder
        } else {
            self.search_query.clone()
        };

        let mut list = div().flex().flex_col().flex_1().w_full();
        for (idx, entry) in entries.into_iter().enumerate() {
            let row_id = entry.id.clone();
            let is_selected = match &entry.kind {
                SidebarEntryKind::Page { page_id, .. } => {
                    self.active_section.is_none() && self.active_page == *page_id
                }
                SidebarEntryKind::Section { section_id, .. } => {
                    self.active_section.as_deref() == Some(section_id.as_str())
                }
            };
            let is_hovered = self.hovered_row.as_deref() == Some(row_id.as_str());
            let row_bg = if is_selected {
                select_bg
            } else if is_hovered {
                hover_bg
            } else {
                panel_bg
            };

            let row_bounds_store = Rc::clone(&self.last_row_bounds);
            let label_bounds_store = Rc::clone(&self.last_label_bounds);
            let row_id_for_bounds = row_id.clone();
            let row_id_for_label = row_id.clone();
            let kind_for_click = entry.kind.clone();
            let row_id_for_hover = row_id.clone();

            let mut row = div()
                .id(("settings-sidebar-row", idx))
                .relative()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .w_full()
                .h(px(SIDEBAR_ROW_HEIGHT_PX))
                .py(px(SIDEBAR_ROW_PAD_Y_PX))
                .bg(row_bg)
                .text_align_for(dir)
                .text_color(text)
                .cursor_pointer()
                .hover(move |style| style.bg(if is_selected { select_bg } else { hover_bg }))
                .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                    let next = if *hovering {
                        Some(row_id_for_hover.clone())
                    } else {
                        None
                    };
                    this.set_hovered_row(next, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| match &kind_for_click {
                        SidebarEntryKind::Page { page_id, .. } => {
                            this.select_page(page_id, cx);
                        }
                        SidebarEntryKind::Section { section_id, .. } => {
                            this.select_section(section_id, cx);
                        }
                    }),
                )
                .child(
                    canvas(
                        move |bounds, _, _| {
                            row_bounds_store
                                .borrow_mut()
                                .insert(row_id_for_bounds.clone(), bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );
            row = if dir.is_rtl() {
                row.pr(px(entry.left_padding_px()))
                    .pl(px(SIDEBAR_ROW_PAD_X_PX))
            } else {
                row.pl(px(entry.left_padding_px()))
                    .pr(px(SIDEBAR_ROW_PAD_X_PX))
            };

            if let SidebarEntryKind::Page {
                has_children,
                expanded,
                ..
            } = &entry.kind
            {
                let chevron = if !*has_children {
                    " "
                } else if *expanded {
                    "▾"
                } else if dir.is_rtl() {
                    "◂"
                } else {
                    "▸"
                };
                let mut chevron_el = div()
                    .w(px(SIDEBAR_CHEVRON_WIDTH_PX))
                    .text_color(muted)
                    .child(chevron);
                let mut icon_el = div()
                    .w(px(SIDEBAR_ICON_WIDTH_PX))
                    .h(px(SIDEBAR_ICON_WIDTH_PX));
                if dir.is_rtl() {
                    chevron_el = chevron_el.ml(px(SIDEBAR_CHEVRON_GAP_PX));
                    icon_el = icon_el.ml(px(SIDEBAR_ICON_GAP_PX));
                } else {
                    chevron_el = chevron_el.mr(px(SIDEBAR_CHEVRON_GAP_PX));
                    icon_el = icon_el.mr(px(SIDEBAR_ICON_GAP_PX));
                }
                row = row.child(chevron_el).child(icon_el);
            }

            row = row.child(
                div()
                    .relative()
                    .flex_1()
                    .truncate()
                    .child(entry.label.clone())
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                label_bounds_store
                                    .borrow_mut()
                                    .insert(row_id_for_label.clone(), bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            );

            if let Some(count) = entry.match_count {
                row = row.child(
                    div()
                        .px(px(6.0))
                        .rounded(px(4.0))
                        .bg(accent)
                        .text_color(on_accent)
                        .child(count.to_string()),
                );
            }

            list = list.child(row);
        }

        let mut sidebar = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(SIDEBAR_WIDTH_PX))
            .h_full()
            .bg(panel_bg)
            .border_color(border);
        sidebar = if dir.is_rtl() {
            sidebar.border_l_1()
        } else {
            sidebar.border_r_1()
        };
        sidebar
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(4.0))
                    .p(px(8.0))
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .id("settings-tab-yours")
                            .flex_1()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(if current_tab == SettingsTab::Yours {
                                select_bg
                            } else {
                                panel_bg
                            })
                            .text_color(text)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.set_tab(SettingsTab::Yours, cx);
                                }),
                            )
                            .child(yours_label),
                    )
                    .child(
                        div()
                            .id("settings-tab-project")
                            .flex_1()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(if current_tab == SettingsTab::Project {
                                select_bg
                            } else {
                                panel_bg
                            })
                            .text_color(text)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.set_tab(SettingsTab::Project, cx);
                                }),
                            )
                            .child(project_label),
                    ),
            )
            .child(
                div()
                    .mx(px(8.0))
                    .my(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .bg(field_bg)
                    .border_1()
                    .border_color(border)
                    .text_color(if self.search_query.is_empty() {
                        muted
                    } else {
                        text
                    })
                    .child(search_display),
            )
            .child(list)
    }

    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.background());
        let panel_bg = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let raised = colour_to_rgba(roles.raised());

        let i18n = self.i18n.read(cx);
        let dir = i18n.direction();
        let reset_page_label = i18n.get("options-reset-page-129ec0be").into_owned();
        let reset_all_label = i18n.get("options-reset-all-b4e682e5").into_owned();
        let reset_label = i18n.get("options-reset-5acca524").into_owned();
        let on_label = i18n.get("options-on").into_owned();
        let off_label = i18n.get("options-off").into_owned();
        let page_id_str = self.active_page.clone();
        let page_title = self.active_page_title(cx);

        let header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(border)
            .child(div().text_align_for(dir).text_color(text).child(page_title))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("settings-reset-page")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(raised)
                            .border_1()
                            .border_color(border)
                            .text_color(text)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.reset_page(&page_id_str, cx);
                                }),
                            )
                            .child(reset_page_label),
                    )
                    .child(
                        div()
                            .id("settings-reset-all")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(raised)
                            .border_1()
                            .border_color(border)
                            .text_color(text)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.reset_all(cx);
                                }),
                            )
                            .child(reset_all_label),
                    ),
            );

        let ext_id = SettingsPageId::new(self.active_page.clone());
        if let Some(ext_view) = self.ensure_external_view(&ext_id, window, cx) {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(bg)
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .p(panel_padding_px())
                        .child(ext_view),
                );
        }

        if self.active_page == "hotkeys" {
            return self.render_shortcuts_content(header, cx);
        }

        let rows = self.visible_rows_for_active_page(cx);
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(8.0))
            .p(panel_padding_px());
        for (idx, row) in rows.into_iter().enumerate() {
            let setting_id = row.id.clone();
            let toggle_id = row.id.clone();
            let reset_id = row.id.clone();
            let value_label = match &row.value {
                SettingValue::Bool(b) => {
                    if *b {
                        on_label.clone()
                    } else {
                        off_label.clone()
                    }
                }
                SettingValue::Int(i) => i.to_string(),
                SettingValue::Text(s) => s.clone(),
                SettingValue::List(items) => items.join(", "),
            };

            let mut control = div()
                .id(("settings-row-control", idx))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .bg(if matches!(row.value, SettingValue::Bool(true)) {
                    accent
                } else {
                    raised
                })
                .text_color(if matches!(row.value, SettingValue::Bool(true)) {
                    on_accent
                } else {
                    text
                })
                .border_1()
                .border_color(border)
                .child(value_label);

            if let SettingValue::Bool(current) = row.value {
                control = control.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.set_setting(&toggle_id, SettingValue::Bool(!current), cx);
                    }),
                );
            } else if let SettingValue::Int(current) = row.value
                && let Some(binding) = find_options_binding(&setting_id)
                && binding.entries > 0
            {
                let next = (current + 1) % binding.entries as i64;
                control = control.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.set_setting(&toggle_id, SettingValue::Int(next), cx);
                    }),
                );
            }

            let mut row_el = div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(panel_bg)
                .border_1()
                .border_color(border)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(2.0))
                        .text_align_for(dir)
                        .child(div().text_color(text).child(row.label))
                        .when(!row.description.is_empty(), |el| {
                            el.child(div().text_color(muted).child(row.description))
                        })
                        .when_some(row.apply_notice_ftl, |el, ftl_id| {
                            let notice = self.i18n.read(cx).get(ftl_id).into_owned();
                            el.child(div().text_color(muted).child(notice))
                        }),
                )
                .child(control);

            if row.is_modified {
                row_el = row_el.child(
                    div()
                        .id(("settings-row-reset", idx))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .bg(raised)
                        .text_color(muted)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.reset_setting(&reset_id, cx);
                            }),
                        )
                        .child(reset_label.clone()),
                );
            }

            body = body.child(row_el);
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(bg)
            .child(header)
            .child(body)
    }

    fn render_shortcuts_content(&mut self, header: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        self.ensure_shortcuts_model(cx);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.background());
        let panel_bg = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let raised = colour_to_rgba(roles.raised());
        let font_size_px = cx
            .try_global::<crate::sync::FontUpdateState>()
            .map_or(13.0, |state| state.size_px);
        let header_font_px = (font_size_px - 2.0).max(10.0);

        let (context_filter, selected_item, visible_items) = {
            let model = self
                .shortcuts_model
                .as_ref()
                .expect("shortcuts_model initialized");
            (
                model.context_filter(),
                model.selected_item(),
                model.visible_items().to_vec(),
            )
        };

        let i18n = self.i18n.read(cx);
        let dir = i18n.direction();
        let not_set_label = i18n.get("options-not-set").into_owned();
        let map_label = i18n.get("options-map-shortcut").into_owned();
        let restore_label = i18n.get("options-restore-default").into_owned();
        let remove_label = i18n.get("options-remove").into_owned();
        let chip_specs: [(Option<HotkeyWindow>, String); 7] = [
            (None, i18n.get("options-all").into_owned()),
            (
                Some(HotkeyWindow::Global),
                i18n.get("hotkeys-global").into_owned(),
            ),
            (
                Some(HotkeyWindow::Grid),
                i18n.get("options-grid").into_owned(),
            ),
            (
                Some(HotkeyWindow::Editor),
                i18n.get("options-line-editor").into_owned(),
            ),
            (
                Some(HotkeyWindow::Video),
                i18n.get("hotkeys-video").into_owned(),
            ),
            (
                Some(HotkeyWindow::Audio),
                i18n.get("hotkeys-audio").into_owned(),
            ),
            (
                Some(HotkeyWindow::NodeGraph),
                i18n.get("hotkeys-node-graph").into_owned(),
            ),
        ];
        let window_labels: HashMap<HotkeyWindow, String> = chip_specs
            .iter()
            .filter_map(|(w, label)| w.map(|win| (win, label.clone())))
            .collect();

        let mut filter_bar = div()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .gap(px(6.0))
            .px(px(16.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(border);

        for (chip_idx, (filter_val, label)) in chip_specs.into_iter().enumerate() {
            let active = context_filter == filter_val;
            filter_bar = filter_bar.child(
                div()
                    .id(("settings-shortcuts-filter", chip_idx))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(if active { accent } else { raised })
                    .text_color(if active { on_accent } else { text })
                    .text_size(px(font_size_px))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.set_shortcut_context_filter(filter_val, cx);
                        }),
                    )
                    .child(label),
            );
        }

        let actions_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(16.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .id("settings-shortcuts-map")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(accent)
                    .text_color(on_accent)
                    .text_size(px(font_size_px))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.open_shortcut_map_capture(Some(window), cx);
                        }),
                    )
                    .child(map_label),
            )
            .child(
                div()
                    .id("settings-shortcuts-restore")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(raised)
                    .text_color(text)
                    .text_size(px(font_size_px))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.restore_selected_shortcut(cx);
                        }),
                    )
                    .child(restore_label),
            )
            .child(
                div()
                    .id("settings-shortcuts-remove")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(raised)
                    .text_color(text)
                    .text_size(px(font_size_px))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.remove_selected_shortcut(cx);
                        }),
                    )
                    .child(remove_label),
            );

        self.last_shortcut_header_bounds.borrow_mut().clear();
        self.last_shortcut_command_bounds.borrow_mut().clear();

        let mut list = div()
            .id("settings-shortcuts-list")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(2.0))
            .p(panel_padding_px())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let ks = &event.keystroke;
                if ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
                    if ks.key.eq_ignore_ascii_case("z") {
                        if ks.modifiers.shift {
                            this.redo_shortcut_edit(cx);
                        } else {
                            this.undo_shortcut_edit(cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    if ks.key.eq_ignore_ascii_case("y") && !ks.modifiers.shift {
                        this.redo_shortcut_edit(cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                match ks.key.as_str() {
                    "down" => {
                        this.select_next_shortcut(cx);
                    }
                    "up" => {
                        this.select_previous_shortcut(cx);
                    }
                    _ => {}
                }
            }));

        for (idx, item) in visible_items.into_iter().enumerate() {
            match item {
                ShortcutListItem::Header(group) => {
                    let bounds_map = self.last_shortcut_header_bounds.clone();
                    let group_id = group.id.clone();
                    list = list.child(
                        div()
                            .relative()
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .w_full()
                            .px(px(10.0))
                            .pt(px(10.0))
                            .pb(px(4.0))
                            .border_b_1()
                            .border_color(border)
                            .text_align_for(dir)
                            .text_size(px(header_font_px))
                            .text_color(muted)
                            .child(group.title)
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        bounds_map.borrow_mut().insert(group_id.clone(), bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                }
                ShortcutListItem::Command(row) => {
                    let is_selected = selected_item == Some(idx);
                    let bounds_map = self.last_shortcut_command_bounds.clone();
                    let sym_key = row.symbol.clone();
                    let key_text = if row.display_shortcut.is_empty() {
                        not_set_label.clone()
                    } else {
                        row.display_shortcut
                    };
                    let ctx_badge = if context_filter.is_none() {
                        window_labels.get(&row.window).cloned()
                    } else {
                        None
                    };
                    list = list.child(
                        div()
                            .id(("settings-shortcut-row", idx))
                            .relative()
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .w_full()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .bg(if is_selected { accent } else { panel_bg })
                            .text_align_for(dir)
                            .text_color(if is_selected { on_accent } else { text })
                            .text_size(px(font_size_px))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.focus(&this.focus_handle, cx);
                                    this.select_shortcut_item(idx, cx);
                                }),
                            )
                            .child(div().flex_1().min_w_0().child(row.name))
                            .when_some(ctx_badge, |el, badge| {
                                el.child(
                                    div()
                                        .text_size(px(header_font_px))
                                        .text_color(if is_selected { on_accent } else { muted })
                                        .child(badge),
                                )
                            })
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(raised)
                                    .text_color(text)
                                    .child(key_text),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        bounds_map.borrow_mut().insert(sym_key.clone(), bounds);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );
                }
            }
        }

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(bg)
            .child(header)
            .child(filter_bar)
            .child(actions_bar)
            .child(list)
            .child(self.shortcuts_capture.clone())
    }
}

impl BasePanel for SettingsPanelView {
    fn panel_name(&self) -> &'static str {
        SETTINGS_PANEL_NAME
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new(SETTINGS_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "active_page": self.active_page,
            "active_section": self.active_section,
            "tab": match self.page_state.read(cx).tab {
                SettingsTab::Yours => "yours",
                SettingsTab::Project => "project",
            },
        }));
        state
    }
}

impl Panel for SettingsPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("options-settings").into_owned())
    }
}

impl Render for SettingsPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = self.i18n.read(cx).direction();
        let theme = active_theme(cx);
        let roles = theme.roles;
        div()
            .flex()
            .flex_row_for(dir)
            .size_full()
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(self.render_sidebar(cx))
            .child(self.render_content(window, cx))
    }
}

/// Lazy `PanelRegistration` for the Settings panel; builds [`SettingsPanelView`] only on first open.
pub struct SettingsPanelRegistration;

impl PanelRegistration for SettingsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("settings".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(640.0), px(420.0)),
            toggle_command: Some(SETTINGS_COMMAND_ID.into()),
            show_in_view_menu: false,
            ..PanelDescriptor::new(SETTINGS_PANEL_NAME, "options-settings")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| SettingsPanelView::new(settings, i18n.clone(), cx));
        DockPanelEntry::new(meta, entity)
    }
}

/// Registers startup/live settings sync, the lazy Settings panel, the `hikarisub://settings` link
/// handler, and the `GLOBAL_SETTINGS` command on `cx`.
pub fn register_settings_ui(cx: &mut App) -> Subscription {
    if !cx.has_global::<SettingsLinkTarget>() {
        cx.set_global(SettingsLinkTarget::default());
    }
    let subscription = install_settings_live_sync(cx);

    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(SettingsPanelRegistration);
        });
    }

    if cx.has_global::<AppLinkRouter>() {
        cx.update_global::<AppLinkRouter, _>(|router, _| {
            router.register_host(SETTINGS_LINK_HOST, |parsed, cx| {
                let Some(link) = parse_setting_link(&parsed.raw) else {
                    return false;
                };
                if !link.setting.is_empty()
                    && find_setting(&link.setting).is_none()
                    && !link.setting.starts_with("plugin.")
                {
                    return false;
                }
                cx.set_global(SettingsLinkTarget {
                    pending: Some(link),
                });
                true
            });
        });
    }

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register(CommandDescriptor::custom(
                SETTINGS_COMMAND_ID,
                HotkeyWindow::Global,
            ));
            reg.register_handler(SETTINGS_COMMAND_ID, |args, _window, cx| {
                if let Some(raw) = args.get("link").and_then(|v| v.as_str())
                    && let Some(link) = parse_setting_link(raw)
                {
                    cx.set_global(SettingsLinkTarget {
                        pending: Some(link),
                    });
                }
                Ok(json!({ "panel": SETTINGS_PANEL_NAME }))
            });
        });
    }

    subscription
}
