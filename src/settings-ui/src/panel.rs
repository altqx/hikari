use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Global, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, Styled as _, Subscription, Task, Window, div, px, size,
};
use gpui_component::input::InputState;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_settings::{
    CATALOGUE_PAGES, CATALOGUE_ROWS, CatalogueSearchResult, PluginCatalogueRow, SetError,
    SettingLink, SettingValue, WindowId, catalogue_description, catalogue_label,
    catalogue_projectable, ids, options_page_of_id, parse_setting_link, search_catalogue,
};
use hikari_shell::keymap_data::HotkeyFilterMode;
use hikari_shell::{
    AppLinkRouter, CommandRegistry, I18nEntity, KeymapHandle, LocaleDirectionExt as _, MessageHost,
    PanelDescriptor, PanelRegistration, SectionTops, SettingsChanged, SettingsEntity,
    SettingsHandle, SettingsPageId, SettingsPageMeta, SettingsPageRegistry, SettingsPageState,
    SettingsTab,
};
use serde_json::json;

use crate::catalogue_text;
use crate::column::{Anchor, ColumnScroll};
use crate::landing::{Flash, RowFocus};
use crate::legacy_section::LegacySettings;
use crate::project_ai_keys::ProjectKeysPage;
use crate::shortcuts_page::ShortcutsPageView;
use crate::sidebar::{
    SIDEBAR_WIDTH_PX, SidebarEntry, SidebarEntryKind, SidebarRowGeometry, build_sidebar_entries,
    compute_sidebar_geometry, parent_page_of,
};
use crate::sync::install_settings_live_sync;

pub const SETTINGS_PANEL_NAME: &str = "settings";
pub const SETTINGS_COMMAND_ID: &str = "GLOBAL_SETTINGS";
pub const SETTINGS_LINK_HOST: &str = "settings";
const LEGACY_ACCOUNTS_PAGE_ID: &str = "accounts";
const LEGACY_ACCOUNTS_SITES_SECTION_ID: &str = "accounts.sites";
const ACCOUNT_GIT_SITES_SECTION_ID: &str = "account.git_sites";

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
}

fn is_known_settings_page(page_id: &str, cx: &App) -> bool {
    CATALOGUE_PAGES.iter().any(|p| p.id == page_id)
        || cx.try_global::<SettingsPageRegistry>().is_some_and(|reg| {
            reg.list_live(cx)
                .iter()
                .any(|meta| meta.id.as_str() == page_id)
        })
}

fn legacy_section_alias(target: &str) -> Option<&'static str> {
    match target {
        LEGACY_ACCOUNTS_PAGE_ID | LEGACY_ACCOUNTS_SITES_SECTION_ID => {
            Some(ACCOUNT_GIT_SITES_SECTION_ID)
        }
        _ => None,
    }
}

fn has_external_section(section_id: &str, cx: &App) -> bool {
    cx.try_global::<SettingsPageRegistry>().is_some_and(|reg| {
        reg.list_live(cx)
            .iter()
            .any(|meta| meta.sections.iter().any(|sec| sec.id == section_id))
    })
}

/// Interactive Settings panel with `#1658` fixed-geometry sidebar, search, Yours/Project scope,
/// external `SettingsPageRegistration` hosting, and `#1698` live `SettingsEntity` bindings.
pub struct SettingsPanelView {
    pub(crate) focus_handle: FocusHandle,
    pub(crate) tree_scroll: ScrollHandle,
    pub(crate) tree_node_in_view: Option<usize>,
    pub(crate) settings: Entity<SettingsEntity>,
    pub(crate) i18n: Entity<I18nEntity>,
    pub(crate) page_state: Entity<SettingsPageState>,
    pub(crate) shell_window: WindowId,
    external_views: HashMap<SettingsPageId, AnyView>,
    pub(crate) section_views: HashMap<String, AnyView>,
    pub(crate) active_page: String,
    pub(crate) active_section: Option<String>,
    pub(crate) expanded_pages: BTreeSet<String>,
    pub(crate) hovered_row: Option<String>,
    pub(crate) inputs: HashMap<String, crate::qt_page::RowInput>,
    pub(crate) input_subscriptions: Vec<Subscription>,
    pub(crate) appearance: Option<crate::appearance_page::AppearanceViews>,
    pub(crate) discord: Option<crate::discord_page::DiscordViews>,
    pub(crate) style_choices: Option<crate::own_rows::StyleChoices>,
    pub(crate) output_devices: crate::output_devices::OutputDevices,
    pub(crate) messages: Entity<MessageHost>,
    pub(crate) column: ColumnScroll,
    pub(crate) row_focus: HashMap<String, RowFocus>,
    pub(crate) open_row_menu: Option<String>,
    pub(crate) flash: Option<Flash>,
    pub(crate) search_text_due: Option<String>,
    pub(crate) search_announcement: Option<Task<()>>,
    pub(crate) text_save: Option<Task<()>>,
    pub(crate) search_field: Option<Entity<InputState>>,
    pub(crate) landing_note: Option<SharedString>,
    pub(crate) project_keys: Option<ProjectKeysPage>,
    pub(crate) legacy: Option<LegacySettings>,
    search_query: String,
    search_result: Option<CatalogueSearchResult>,
    plugin_rows: Vec<PluginCatalogueRow>,
    shortcuts_page: Option<Entity<ShortcutsPageView>>,
    shortcuts_shown: Option<HotkeyFilterMode>,
    /// The settings that differ from their default, as of this frame.
    pub(crate) modified: BTreeSet<&'static str>,
    last_row_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    last_label_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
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
            section_tops: SectionTops::default(),
        });
        let section_tops = Rc::clone(&page_state.read(cx).section_tops);

        let mut subscriptions = vec![Self::follow_output_devices(cx)];
        subscriptions.push(
            cx.subscribe(&settings, |this, _, _event: &SettingsChanged, cx| {
                if !this.search_query.is_empty() {
                    let query = this.search_query.clone();
                    this.recompute_search(&query, cx);
                }
                cx.notify();
            }),
        );
        subscriptions.push(cx.observe(&settings, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe(&i18n, |this, _, cx| {
            if !this.search_query.is_empty() {
                let query = this.search_query.clone();
                this.recompute_search(&query, cx);
            }
            cx.notify();
        }));
        if let Some(projects) = cx.try_global::<hikari_shell::ProjectsHandle>() {
            let projects = projects.0.clone();
            subscriptions.push(cx.subscribe(
                &projects,
                |this, _, _: &hikari_shell::ProjectChanged, cx| this.sync_project_scope(cx),
            ));
        }

        let saved_page = settings
            .read(cx)
            .text(ids::WORKSPACE_SETTINGS_PAGE, WindowId(0));
        let (initial_page, initial_section) =
            if !saved_page.is_empty() && is_known_settings_page(&saved_page, cx) {
                (saved_page, None)
            } else if let Some(section) = legacy_section_alias(&saved_page)
                && has_external_section(section, cx)
            {
                (parent_page_of(section).to_owned(), Some(section.to_owned()))
            } else {
                ("general".to_owned(), None)
            };

        if let Some(section) = &initial_section {
            page_state.update(cx, |state, _| {
                state.focus_section = Some(section.clone());
            });
        }

        let messages = cx.new(|cx| MessageHost::new(i18n.clone(), cx));
        let mut expanded_pages = BTreeSet::new();
        expanded_pages.insert(initial_page.clone());

        let mut view = Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            tree_scroll: ScrollHandle::new(),
            tree_node_in_view: None,
            settings,
            i18n,
            page_state,
            shell_window: hikari_shell::active_settings_window(cx),
            external_views: HashMap::new(),
            section_views: HashMap::new(),
            active_page: initial_page,
            active_section: initial_section,
            expanded_pages,
            hovered_row: None,
            inputs: HashMap::new(),
            input_subscriptions: Vec::new(),
            appearance: None,
            discord: None,
            style_choices: None,
            output_devices: crate::output_devices::OutputDevices::default(),
            messages,
            column: ColumnScroll::new(section_tops),
            row_focus: HashMap::new(),
            open_row_menu: None,
            flash: None,
            search_text_due: None,
            search_announcement: None,
            text_save: None,
            search_field: None,
            landing_note: None,
            project_keys: None,
            legacy: None,
            search_query: String::new(),
            search_result: None,
            plugin_rows: Vec::new(),
            shortcuts_page: None,
            shortcuts_shown: None,
            modified: BTreeSet::new(),
            last_row_bounds: Rc::new(RefCell::new(HashMap::new())),
            last_label_bounds: Rc::new(RefCell::new(HashMap::new())),
            _subscriptions: subscriptions,
        };

        view.sync_project_scope(cx);
        let pending = cx
            .try_global::<SettingsLinkTarget>()
            .and_then(|target| target.pending.clone());
        if let Some(link) = pending {
            view.open_link(&link, cx);
            if cx.has_global::<SettingsLinkTarget>() {
                cx.update_global::<SettingsLinkTarget, _>(|target, _| target.pending = None);
            }
        }
        if view.column.wanted_row().is_none() {
            view.column.go_to(match &view.active_section {
                Some(section) => Anchor::Section(section.clone()),
                None => Anchor::Page(view.active_page.clone()),
            });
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
                    reg.list_live(cx)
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

    pub(crate) fn plugin_rows(&self) -> &[PluginCatalogueRow] {
        &self.plugin_rows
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
        }
        self.column.go_to(Anchor::Page(self.active_page.clone()));
        self.active_section = None;
        cx.notify();
    }

    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        let query = query.into();
        let changed = query.trim() != self.search_query.trim();
        self.search_query = query.clone();
        self.page_state.update(cx, |state, cx| {
            state.search_query = query.clone();
            cx.notify();
        });
        if query.trim().is_empty() {
            if self.search_result.take().is_some() {
                self.column.follow_new_parts();
                self.column.go_to(match &self.active_section {
                    Some(section) => Anchor::Section(section.clone()),
                    None => Anchor::Page(self.active_page.clone()),
                });
            }
        } else {
            self.recompute_search(&query, cx);
            if changed {
                self.column.show_from_top();
            }
        }
        self.announce_search_result(cx);
        cx.notify();
    }

    pub(crate) fn resolve_legacy_section_alias(
        &self,
        target: &str,
        cx: &App,
    ) -> Option<&'static str> {
        let alias = legacy_section_alias(target)?;
        self.external_page_of_section(alias, cx).map(|_| alias)
    }

    pub fn select_page(&mut self, page_id: &str, cx: &mut Context<Self>) {
        if !is_known_settings_page(page_id, cx) {
            if let Some(section_id) = self.resolve_legacy_section_alias(page_id, cx) {
                self.select_section(section_id, cx);
                return;
            }
            if self.external_page_of_section(page_id, cx).is_some() {
                self.select_section(page_id, cx);
                return;
            }
        }
        self.active_page = page_id.to_owned();
        self.active_section = None;
        self.expanded_pages.insert(page_id.to_owned());
        self.persist_active_page(page_id, cx);
        self.page_state.update(cx, |state, cx| {
            state.focus_section = None;
            state.focus_setting = None;
            cx.notify();
        });
        self.column.go_to(Anchor::Page(page_id.to_owned()));
        cx.notify();
    }

    pub fn select_section(&mut self, section_id: &str, cx: &mut Context<Self>) {
        let resolved = if self.external_page_of_section(section_id, cx).is_none()
            && let Some(alias) = self.resolve_legacy_section_alias(section_id, cx)
        {
            alias
        } else {
            section_id
        };
        let page_id = self
            .external_page_of_section(resolved, cx)
            .unwrap_or_else(|| parent_page_of(resolved).to_owned());
        self.active_page = page_id.clone();
        self.active_section = Some(resolved.to_owned());
        self.expanded_pages.insert(page_id.clone());
        self.persist_active_page(&page_id, cx);
        self.page_state.update(cx, |state, cx| {
            state.focus_section = Some(resolved.to_owned());
            state.focus_setting = None;
            cx.notify();
        });
        self.column.go_to(Anchor::Section(resolved.to_owned()));
        cx.notify();
    }

    pub(crate) fn persist_active_page(&self, page_id: &str, cx: &mut Context<Self>) {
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
            if let Some(page) = &self.shortcuts_page {
                page.update(cx, |page, cx| page.restart(cx));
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
        let mut entries = build_sidebar_entries(
            i18n.runtime(),
            &external_pages,
            tab,
            &self.expanded_pages,
            self.search_result.as_ref(),
            &crate::project_pages::extra_project_pages(cx),
            &|page| self.project_section_keys(page, cx),
        );
        entries.retain(|entry| match &entry.kind {
            SidebarEntryKind::Page { .. } => true,
            SidebarEntryKind::Section { section_id, .. } => !self.section_hidden(section_id, cx),
        });
        entries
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
        let section = self.active_section.clone();
        self.visible_rows_for_page(&self.active_page, cx)
            .into_iter()
            .filter(|row| section.as_ref().is_none_or(|s| *s == row.section))
            .collect()
    }

    /// Built-in setting rows of `page_id` shown for the current scope and search.
    pub fn visible_rows_for_page(&self, page_id: &str, cx: &App) -> Vec<VisibleSettingRow> {
        self.rows_of_page(page_id, &self.modified_now(cx), cx)
    }

    pub(crate) fn modified_now(&self, cx: &App) -> BTreeSet<&'static str> {
        let changed = self.settings.read(cx).modified_setting_ids(WindowId::YOURS);
        changed.into_iter().collect()
    }

    pub(crate) fn rows_of_page(
        &self,
        page_id: &str,
        modified: &BTreeSet<&'static str>,
        cx: &App,
    ) -> Vec<VisibleSettingRow> {
        let tab = self.page_state.read(cx).tab;
        let i18n = self.i18n.read(cx);
        let tr = |id: &'static str| catalogue_text(i18n.runtime(), id);
        let settings = self.settings.read(cx);

        let mut rows = Vec::new();
        for row in CATALOGUE_ROWS {
            if parent_page_of(row.section) != page_id {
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
            if !self.row_offered(row.setting, cx) {
                continue;
            }
            rows.push(VisibleSettingRow {
                id: row.setting.to_owned(),
                section: row.section.to_owned(),
                label: catalogue_label(row.setting, &tr),
                description: catalogue_description(row.setting, &tr),
                value: settings.value(row.setting, WindowId::YOURS),
                is_modified: modified.contains(row.setting),
                projectable: proj,
            });
        }

        rows
    }

    /// Opens the file the shown tab writes, or the one `setting` comes from.
    pub fn open_settings_file(&self, setting: Option<&str>, cx: &mut Context<Self>) {
        if self.tab(cx) == SettingsTab::Project {
            if let Some(file) = self.project_settings_file(setting, cx) {
                cx.open_with_system(&file);
            }
            return;
        }
        let which = if self.active_page == "hotkeys" {
            hikari_settings::SettingsFile::Hotkeys
        } else {
            hikari_settings::SettingsFile::Settings
        };
        let Some(file) = self
            .settings
            .read(cx)
            .file_store()
            .map(|store| store.files().path(which))
        else {
            return;
        };
        cx.open_with_system(&file);
    }

    pub fn has_built_external_page(&self, page_id: &str) -> bool {
        self.external_views
            .contains_key(&SettingsPageId::new(page_id.to_owned()))
    }

    pub fn shortcuts_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ShortcutsPageView> {
        let i18n = self.i18n.clone();
        let page = self
            .shortcuts_page
            .get_or_insert_with(|| cx.new(|cx| ShortcutsPageView::new(i18n, window, cx)))
            .clone();
        if let Some(mode) = self.shortcuts_shown.take() {
            page.update(cx, |page, cx| page.set_filter(mode, cx));
        }
        page
    }

    /// Opens the Shortcuts page with only the shortcuts of `mode` listed.
    pub fn show_shortcuts(&mut self, mode: HotkeyFilterMode, cx: &mut Context<Self>) {
        self.set_tab(SettingsTab::Yours, cx);
        self.shortcuts_shown = Some(mode);
        self.select_page("hotkeys", cx);
    }

    pub(crate) fn external_page_metas(&self, cx: &App) -> Vec<SettingsPageMeta> {
        cx.try_global::<SettingsPageRegistry>()
            .map(|reg| reg.list_live(cx))
            .unwrap_or_default()
    }

    pub(crate) fn external_page_of_section(&self, section_id: &str, cx: &App) -> Option<String> {
        self.external_page_metas(cx)
            .into_iter()
            .find(|page| page.sections.iter().any(|sec| sec.id == section_id))
            .map(|page| page.id.as_str().to_owned())
    }

    pub(crate) fn find_external_setting(
        &self,
        setting_id: &str,
        cx: &App,
    ) -> Option<(String, String)> {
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
        let changed = self.settings.read(cx).modified_setting_ids(WindowId::YOURS);
        let i18n = self.i18n.read(cx);
        let tr = |id: &'static str| catalogue_text(i18n.runtime(), id);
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
                let page_id = ext.id.as_str();
                let page_title = i18n.runtime().get(ext.title_ftl.as_ref()).to_lowercase();
                if ext.sections.is_empty()
                    && !res.modified
                    && !res.pages.contains_key(page_id)
                    && lower_words.iter().all(|word| page_title.contains(word))
                {
                    res.pages.insert(page_id.to_owned(), 1);
                    res.count += 1;
                }
                for sec in &ext.sections {
                    if project && !sec.project {
                        continue;
                    }
                    let sec_title = sec.title(i18n.runtime()).to_lowercase();
                    let sec_kw = sec
                        .keywords_ftl
                        .as_ref()
                        .map(|k| i18n.runtime().get(k.as_ref()).to_lowercase())
                        .unwrap_or_default();
                    let matches = |setting: &str| {
                        lower_words.iter().all(|w| {
                            setting.contains(w)
                                || sec_title.contains(w)
                                || sec_kw.contains(w)
                                || page_title.contains(w)
                        })
                    };
                    let mut hits = 0;
                    let mut new_hits = 0;
                    for sid in &sec.setting_ids {
                        if res.settings.contains(sid.as_ref()) {
                            hits += 1;
                            continue;
                        }
                        if res.modified && !changed.iter().any(|c| *c == sid.as_ref()) {
                            continue;
                        }
                        if matches(&sid.to_lowercase()) {
                            res.settings.insert(sid.as_ref().to_owned());
                            hits += 1;
                            new_hits += 1;
                        }
                    }
                    if sec.setting_ids.is_empty() && !res.modified && matches("") {
                        hits = 1;
                        new_hits = usize::from(!res.pages.contains_key(page_id));
                    }
                    if hits > 0 {
                        res.sections.insert(sec.id.as_ref().to_owned(), hits);
                    }
                    if new_hits > 0 {
                        *res.pages.entry(page_id.to_owned()).or_insert(0) += new_hits;
                        res.count += new_hits;
                    }
                }
            }
        }
        self.leave_out_hidden(&mut res, cx);
        self.search_result = Some(res);
    }

    pub(crate) fn has_external_view(&self, page_id: &SettingsPageId, cx: &App) -> bool {
        self.external_views.contains_key(page_id)
            || cx
                .try_global::<SettingsPageRegistry>()
                .is_some_and(|registry| registry.contains(page_id))
    }

    pub(crate) fn ensure_external_view(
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
        self.follow_scroll(cx);
        div()
            .flex()
            .flex_row_for(dir)
            .text_align_for(dir)
            .size_full()
            .child(self.render_qt_sidebar(window, cx))
            .child(self.render_column(window, cx))
            .child(self.question_box(cx))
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

/// Registers startup/live settings sync, the `hikarisub://settings` link handler, and the
/// `GLOBAL_SETTINGS` command, both of which open the Settings dialog window.
pub fn register_settings_ui(cx: &mut App) -> Subscription {
    if !cx.has_global::<SettingsLinkTarget>() {
        cx.set_global(SettingsLinkTarget::default());
    }
    let subscription = install_settings_live_sync(cx);
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        hikari_shell::install_settings_file_sync(settings, cx);
    }
    crate::open_notices::note_removed_rules(cx);
    crate::file_notices::report_settings_files(cx);
    crate::output_devices::watch_output_devices(cx);

    if cx.has_global::<AppLinkRouter>() {
        cx.update_global::<AppLinkRouter, _>(|router, _| {
            router.register_host(SETTINGS_LINK_HOST, |parsed, cx| {
                let Some(link) = parse_setting_link(&parsed.raw) else {
                    return false;
                };
                crate::dialog::open_settings_dialog(Some(link), cx);
                true
            });
        });
    }

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(SETTINGS_COMMAND_ID, |args, _window, cx| {
                if let Some(page) = args.get("page").and_then(|v| v.as_str()) {
                    crate::dialog::open_settings_page(page, false, cx);
                    return Ok(json!({ "dialog": crate::dialog::SETTINGS_DIALOG_ID }));
                }
                let link = args
                    .get("link")
                    .and_then(|v| v.as_str())
                    .and_then(parse_setting_link);
                crate::dialog::open_settings_dialog(link, cx);
                Ok(json!({ "dialog": crate::dialog::SETTINGS_DIALOG_ID }))
            });
        });
    }

    subscription
}
