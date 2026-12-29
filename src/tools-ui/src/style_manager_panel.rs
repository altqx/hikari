use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    SharedString, Subscription, Window, px, size,
};
use hikari_accounts::cloud_styles::extra_font_names;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::DocumentId;
use hikari_hss::TextDirection;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{WindowId, ids};
use hikari_shell::font_checks::{FontFamiliesAnswered, FontFamilyChecksHandle};
use hikari_shell::font_scan::FontScanHandle;
use hikari_shell::{
    DocumentSessionEntity, I18nEntity, LocaleChanged, PanelDescriptor, PanelRegistration,
    PluginContent, ProjectChanged, ProjectsHandle, SettingsChanged, SettingsEntity, SettingsHandle,
    ToastHandle, ToastLevel, WorkspaceEntity, WorkspaceHandle, plugin_content,
};
use hikari_subtitle::{Colour, StyleValues};
use hikari_tools::style_manager::{
    ClashChoices, PluginCatalog, StyleCatalogs, StyleEdit, StyleList, Tier, commit_style,
    compare_styles, default_style, document_styles, new_style_name, set_document_styles,
    transfer_styles_with_choices,
};

use crate::cloud_styles::{CloudMutationError, CloudStylesController, CloudStylesHandle};
use crate::style_direction::{SharedDirection, choose_direction};
use serde_json::json;

pub const STYLE_MANAGER_PANEL_NAME: &str = "styles";
pub const STYLE_MANAGER_COMMAND_ID: &str = "GLOBAL_OPEN_STYLE_MANAGER";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BorderStyleOption {
    pub code: i32,
    pub ftl_id: &'static str,
}

pub const BORDER_STYLES: [BorderStyleOption; 3] = [
    BorderStyleOption {
        code: 1,
        ftl_id: "styles-outline",
    },
    BorderStyleOption {
        code: 3,
        ftl_id: "styles-opaque-box",
    },
    BorderStyleOption {
        code: 4,
        ftl_id: "styles-opaque-box-per-line-libass",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleEncodingOption {
    pub code: &'static str,
    pub ftl_id: &'static str,
}

pub const STYLE_ENCODINGS: [StyleEncodingOption; 20] = [
    StyleEncodingOption {
        code: "-1",
        ftl_id: "styles-1-detect-text-direction-libass",
    },
    StyleEncodingOption {
        code: "0",
        ftl_id: "styles-0-ansi",
    },
    StyleEncodingOption {
        code: "1",
        ftl_id: "styles-1-default",
    },
    StyleEncodingOption {
        code: "2",
        ftl_id: "styles-2-symbol",
    },
    StyleEncodingOption {
        code: "77",
        ftl_id: "styles-77-mac",
    },
    StyleEncodingOption {
        code: "128",
        ftl_id: "styles-128-japanese",
    },
    StyleEncodingOption {
        code: "129",
        ftl_id: "styles-129-hangul",
    },
    StyleEncodingOption {
        code: "130",
        ftl_id: "styles-130-johab",
    },
    StyleEncodingOption {
        code: "134",
        ftl_id: "styles-134-chinese-gb2312",
    },
    StyleEncodingOption {
        code: "136",
        ftl_id: "styles-136-chinese-big5",
    },
    StyleEncodingOption {
        code: "161",
        ftl_id: "styles-161-greek",
    },
    StyleEncodingOption {
        code: "162",
        ftl_id: "styles-162-turkish",
    },
    StyleEncodingOption {
        code: "163",
        ftl_id: "styles-163-vietnamese",
    },
    StyleEncodingOption {
        code: "177",
        ftl_id: "styles-177-hebrew",
    },
    StyleEncodingOption {
        code: "178",
        ftl_id: "styles-178-arabic",
    },
    StyleEncodingOption {
        code: "186",
        ftl_id: "styles-186-baltic",
    },
    StyleEncodingOption {
        code: "204",
        ftl_id: "styles-204-russian",
    },
    StyleEncodingOption {
        code: "222",
        ftl_id: "styles-222-thai",
    },
    StyleEncodingOption {
        code: "238",
        ftl_id: "styles-238-central-european-polish",
    },
    StyleEncodingOption {
        code: "255",
        ftl_id: "styles-255-oem",
    },
];

const DEFAULT_ENCODING_INDEX: usize = 2;
const BIG5_WRITTEN_BY_EARLIER_VERSIONS: &[u8] = b"135";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleColourSlot {
    Primary = 1,
    Secondary = 2,
    Outline = 3,
    Back = 4,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleColourPopover {
    pub opened: bool,
    pub generation: u64,
    pub slot: StyleColourSlot,
    pub colour: Colour,
}

impl Default for StyleColourPopover {
    fn default() -> Self {
        Self {
            opened: false,
            generation: 0,
            slot: StyleColourSlot::Primary,
            colour: Colour {
                r: 255,
                g: 255,
                b: 255,
                a: 0,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogRowInfo {
    pub name: String,
    pub tier: String,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StyleEditorLayoutReport {
    pub window_width: f32,
    pub window_height: f32,
    pub content_width: f32,
    pub view_width: f32,
    pub horizontal_scrollbar_visible: bool,
    pub horizontal_scrollbar_size: f32,
    pub column_rects: [(f32, f32); 4],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StyleEditorState {
    pub active: bool,
    pub in_store: bool,
    pub row: Option<usize>,
    pub cloud_id: Option<String>,
    pub copy_of: Option<Vec<u8>>,
    pub original: Option<StyleValues>,
    pub draft: StyleValues,
    /// The `style_field` bits that differ between the edited styles.
    pub opened_mixed: u32,
    /// Those of `opened_mixed` that nobody has changed yet.
    pub mixed: u32,
    /// The text direction chosen since the editor opened, for a `.hss`.
    pub direction: Option<TextDirection>,
    pub name_focused: bool,
    pub colour_popover: StyleColourPopover,
}

impl StyleEditorState {
    pub fn border_style_index(&self) -> usize {
        BORDER_STYLES
            .iter()
            .position(|b| b.code == self.draft.border_style)
            .unwrap_or(0)
    }

    pub fn border_style_ftl_id(&self) -> &'static str {
        BORDER_STYLES[self.border_style_index()].ftl_id
    }

    pub fn set_border_style_index(&mut self, index: usize) {
        if let Some(opt) = BORDER_STYLES.get(index) {
            self.draft.border_style = opt.code;
        }
    }

    pub fn encoding_index(&self) -> usize {
        let code: &[u8] = match self.draft.encoding.as_slice() {
            BIG5_WRITTEN_BY_EARLIER_VERSIONS => b"136",
            code => code,
        };
        STYLE_ENCODINGS
            .iter()
            .position(|e| e.code.as_bytes() == code)
            .unwrap_or(DEFAULT_ENCODING_INDEX)
    }

    pub fn encoding_code(&self) -> &'static str {
        STYLE_ENCODINGS[self.encoding_index()].code
    }

    pub fn colour_of(&self, slot: StyleColourSlot) -> Colour {
        match slot {
            StyleColourSlot::Primary => self.draft.primary,
            StyleColourSlot::Secondary => self.draft.secondary,
            StyleColourSlot::Outline => self.draft.outline,
            StyleColourSlot::Back => self.draft.back,
        }
    }

    pub fn set_colour(&mut self, slot: StyleColourSlot, colour: Colour) {
        match slot {
            StyleColourSlot::Primary => self.draft.primary = colour,
            StyleColourSlot::Secondary => self.draft.secondary = colour,
            StyleColourSlot::Outline => self.draft.outline = colour,
            StyleColourSlot::Back => self.draft.back = colour,
        }
    }
}

/// Interactive L3 GPUI Style Manager and Style Editor panel/dialog backed by [`StyleCatalogs`]
/// and `hikari_tools::style_manager`.
pub struct StyleManagerView {
    focus_handle: FocusHandle,
    pub(crate) workspace: Entity<WorkspaceEntity>,
    pub(crate) document: Option<DocumentId>,
    pub(crate) settings: Entity<SettingsEntity>,
    pub(crate) i18n: Entity<I18nEntity>,
    pub(crate) catalogs: StyleCatalogs,
    pub(crate) doc_selected: Vec<usize>,
    pub(crate) store_selected: Vec<usize>,
    pub(crate) editor: StyleEditorState,
    pub(crate) preview_text: String,
    visible: bool,
    pub(crate) ui: crate::style_manager_window::WindowUi,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
    _plugins_sub: Subscription,
    _font_checks_sub: Option<Subscription>,
    _font_scan_sub: Option<Subscription>,
    _projects_sub: Option<Subscription>,
    _cloud_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for StyleManagerView {}

impl Focusable for StyleManagerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.edited_list_focus()
            .unwrap_or_else(|| self.focus_handle.clone())
    }
}

fn plugin_catalogs(i18n: &Entity<I18nEntity>, cx: &App) -> Vec<PluginCatalog> {
    let i18n = i18n.read(cx).runtime();
    let catalogues = plugin_content(cx).style_catalogues.into_iter();
    catalogues
        .map(|catalogue| {
            let mut args = FluentArgs::new();
            args.set("arg1", catalogue.title);
            args.set("arg2", catalogue.plugin_name);
            PluginCatalog {
                name: i18n.format("styles-text", &args).into_bytes(),
                file: catalogue.file,
            }
        })
        .collect()
}

impl StyleManagerView {
    fn follow_plugin_catalogs(&mut self, cx: &mut Context<Self>) {
        let catalogs = plugin_catalogs(&self.i18n, cx);
        self.catalogs.set_plugin_catalogs(catalogs);
        cx.notify();
    }

    pub fn new(
        catalog_dir: PathBuf,
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut catalogs = StyleCatalogs::new(catalog_dir);
        catalogs.set_plugin_catalogs(plugin_catalogs(&i18n, cx));
        let last_catalog = settings.read(cx).text("styles.lastCatalog", WindowId(0));
        if !last_catalog.is_empty() && !catalogs.choose(last_catalog.as_bytes()) {
            let _ = catalogs.choose(b"Default");
        }
        let preview_text = settings
            .read(cx)
            .text(ids::STYLES_PREVIEW_TEXT, WindowId(0));
        let _i18n_sub = cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
            this.follow_plugin_catalogs(cx);
        });
        let _plugins_sub = cx.observe_global::<PluginContent>(Self::follow_plugin_catalogs);
        let _settings_sub = cx.subscribe(&settings, |this, entity, event: &SettingsChanged, cx| {
            if event.full_reload || event.changed_ids.contains(&ids::STYLES_PREVIEW_TEXT) {
                let next = entity.read(cx).text(ids::STYLES_PREVIEW_TEXT, WindowId(0));
                if this.preview_text != next {
                    this.preview_text = next;
                    cx.notify();
                }
            }
        });
        let projects = cx.try_global::<ProjectsHandle>().map(|p| p.0.clone());
        let checks = cx
            .try_global::<FontFamilyChecksHandle>()
            .map(|c| c.0.clone());
        let font_scan = cx.try_global::<FontScanHandle>().map(|s| s.0.clone());
        let cloud = cx.try_global::<CloudStylesHandle>().map(|c| c.0.clone());
        if let Some(cloud) = &cloud {
            let state = cloud.read(cx);
            catalogs.set_cloud_state(
                state.is_signed_in(),
                state.is_offline(),
                state.limit() as usize,
                state.slots(),
            );
        }
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            document: None,
            settings,
            i18n,
            catalogs,
            doc_selected: Vec::new(),
            store_selected: Vec::new(),
            editor: StyleEditorState::default(),
            preview_text,
            visible: false,
            ui: Default::default(),
            _i18n_sub,
            _settings_sub,
            _plugins_sub,
            _font_checks_sub: checks.map(|checks| {
                cx.subscribe(&checks, |_, _, _: &FontFamiliesAnswered, cx| cx.notify())
            }),
            _font_scan_sub: font_scan.map(|scan| cx.observe(&scan, |_, _, cx| cx.notify())),
            _projects_sub: projects.map(|projects| {
                cx.subscribe(&projects, |this, _, _: &ProjectChanged, cx| {
                    this.show_project_catalogues(cx);
                })
            }),
            _cloud_sub: cloud.map(|cloud| cx.observe(&cloud, Self::sync_cloud_catalog)),
        }
    }

    pub(crate) fn cloud_controller(&self, cx: &App) -> Option<Entity<CloudStylesController>> {
        cx.try_global::<CloudStylesHandle>().map(|h| h.0.clone())
    }

    pub(crate) fn sync_cloud_catalog(
        &mut self,
        cloud: Entity<CloudStylesController>,
        cx: &mut Context<Self>,
    ) {
        let (signed_in, offline, limit, slots) = {
            let state = cloud.read(cx);
            (
                state.is_signed_in(),
                state.is_offline(),
                state.limit() as usize,
                state.slots(),
            )
        };
        let was_in_cloud = self.catalogs.in_cloud();
        let selected_cloud_ids: Vec<String> = if was_in_cloud {
            self.store_selected
                .iter()
                .filter_map(|&row| self.catalogs.cloud_slot(row).map(|s| s.id.clone()))
                .collect()
        } else {
            Vec::new()
        };
        self.catalogs
            .set_cloud_state(signed_in, offline, limit, slots);
        if was_in_cloud && self.catalogs.in_cloud() {
            self.store_selected = selected_cloud_ids
                .iter()
                .filter_map(|id| self.catalogs.cloud_slots().iter().position(|s| &s.id == id))
                .collect();
            if self.editor.active
                && self.editor.in_store
                && let Some(cloud_id) = self.editor.cloud_id.as_deref()
            {
                if let Some(new_row) = self
                    .catalogs
                    .cloud_slots()
                    .iter()
                    .position(|s| s.id == cloud_id)
                {
                    self.editor.row = Some(new_row);
                } else {
                    self.end_edit(cx);
                }
            }
        } else {
            let len = self.catalogs.styles().len();
            self.store_selected.retain(|&row| row < len);
            if was_in_cloud && self.editor.active && self.editor.in_store {
                self.end_edit(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_cloud_from_handle(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.cloud_controller(cx) {
            self.sync_cloud_catalog(cloud, cx);
        }
    }

    pub(crate) fn refresh_cloud_styles(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.cloud_controller(cx) {
            cloud.update(cx, |c, cx| c.refresh(cx));
        }
    }

    pub(crate) fn local_catalogue_read_only(&self) -> bool {
        self.catalogs.from_plugin()
            || (self.catalogs.current_tier() == Tier::Mine
                && self
                    .catalogs
                    .names_in_tier(Tier::Project)
                    .iter()
                    .any(|p| p.as_slice() == self.catalogs.current()))
    }

    pub(crate) fn format_cloud_error(&self, err: CloudMutationError, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        match err {
            CloudMutationError::SignedOut => i18n.get("styles-cloud-sign-in-hint").into_owned(),
            CloudMutationError::Offline => i18n.get("styles-cloud-offline-note").into_owned(),
            CloudMutationError::Busy => i18n.get("styles-cloud-pending").into_owned(),
            CloudMutationError::LimitReached { count, limit } => {
                let mut args = FluentArgs::new();
                args.set("count", FluentValue::from(count as i64));
                args.set("limit", FluentValue::from(limit as i64));
                i18n.format("styles-cloud-limit-reached", &args)
            }
            CloudMutationError::NotEnoughRoom { remaining, limit } => {
                let mut args = FluentArgs::new();
                args.set("remaining", FluentValue::from(remaining as i64));
                args.set("limit", FluentValue::from(limit as i64));
                i18n.format("styles-cloud-not-enough-room", &args)
            }
            CloudMutationError::NotFound => i18n.get("styles-the-style-is-gone").into_owned(),
            CloudMutationError::Failed(msg) => msg,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        cx.notify();
    }

    pub fn catalogs(&self) -> &StyleCatalogs {
        &self.catalogs
    }

    pub fn catalogs_mut(&mut self) -> &mut StyleCatalogs {
        &mut self.catalogs
    }

    pub fn preview_text(&self) -> &str {
        &self.preview_text
    }

    pub fn catalog_name(&self) -> String {
        String::from_utf8_lossy(self.catalogs.current()).into_owned()
    }

    pub fn catalog_tier(&self) -> &'static str {
        if self.catalogs.in_cloud() {
            "cloud"
        } else if self.catalogs.from_plugin() {
            "plugin"
        } else {
            match self.catalogs.current_tier() {
                Tier::Project => "project",
                Tier::Mine => "mine",
            }
        }
    }

    pub fn catalog_read_only(&self) -> bool {
        self.catalogs.read_only()
    }

    pub fn catalog_from_plugin(&self) -> bool {
        self.catalogs.from_plugin()
    }

    pub fn store_commands_enabled(&self) -> bool {
        !self.catalogs.read_only()
    }

    pub fn catalog_rows(&self) -> Vec<CatalogRowInfo> {
        let mut out: Vec<CatalogRowInfo> = self
            .catalogs
            .rows()
            .into_iter()
            .map(|r| CatalogRowInfo {
                name: String::from_utf8_lossy(&r.name).into_owned(),
                tier: match r.tier {
                    Tier::Project => "project".to_owned(),
                    Tier::Mine => "mine".to_owned(),
                },
                hidden: r.hidden,
            })
            .collect();
        for plugin in self.catalogs.plugin_catalogs() {
            out.push(CatalogRowInfo {
                name: String::from_utf8_lossy(&plugin.name).into_owned(),
                tier: "plugin".to_owned(),
                hidden: false,
            });
        }
        out
    }

    pub fn store_styles(&self) -> Vec<String> {
        self.catalogs
            .styles()
            .iter()
            .map(|s| String::from_utf8_lossy(&s.name).into_owned())
            .collect()
    }

    pub fn document_styles_list(&self, cx: &App) -> Vec<String> {
        let Some(session_entity) = self.active_session(cx) else {
            return Vec::new();
        };
        document_styles(session_entity.read(cx).session())
            .unwrap_or_default()
            .into_iter()
            .map(|s| String::from_utf8_lossy(&s.name).into_owned())
            .collect()
    }

    /// The document whose styles are listed and edited: the active one until an edit binds it.
    pub(crate) fn active_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        let workspace = self.workspace.read(cx);
        match self.document {
            Some(id) => workspace.session_entity(id),
            None => workspace.active_session_entity(),
        }
    }

    pub(crate) fn persist_last_catalog(&self, cx: &mut Context<Self>) {
        if self.catalogs.from_plugin() || self.catalogs.in_cloud() {
            return;
        }
        let name = self.catalog_name();
        let _ = self
            .settings
            .update(cx, |s, cx| s.set("styles.lastCatalog", name, cx));
    }

    pub fn create_catalog(&mut self, name: &str, tier: Tier, cx: &mut Context<Self>) -> bool {
        if !self.catalogs.create(name.as_bytes().to_vec(), tier) {
            return false;
        }
        self.persist_last_catalog(cx);
        cx.notify();
        true
    }

    pub fn save_catalog(&mut self, cx: &mut Context<Self>) -> bool {
        let ok = self.catalogs.save();
        if ok {
            self.persist_last_catalog(cx);
        }
        cx.notify();
        ok
    }

    /// Selects a catalogue inside the Style Manager (updating `styles.lastCatalog` when `persist` is true;
    /// pass `persist = false` when previewing a conversion-settings catalogue so `styles.lastCatalog` stays untouched).
    pub fn choose_catalog_in(
        &mut self,
        name: &str,
        tier: &str,
        persist: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let ok = match tier {
            "cloud" => self.catalogs.choose_cloud(),
            "plugin" => self.catalogs.choose_plugin(name.as_bytes()),
            "project" => self.catalogs.choose_in(name.as_bytes(), Tier::Project),
            _ => self.catalogs.choose_in(name.as_bytes(), Tier::Mine),
        };
        if ok && persist && !matches!(tier, "plugin" | "cloud") {
            self.persist_last_catalog(cx);
        }
        cx.notify();
        ok
    }

    pub(crate) fn choose_catalog_in_any_tier(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let chosen = self.catalogs.choose(name.as_bytes());
        if chosen {
            self.persist_last_catalog(cx);
        }
        cx.notify();
        chosen
    }

    pub fn copy_plugin_catalog_to_mine(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let copied = self.catalogs.copy_plugin_to_mine()?;
        self.persist_last_catalog(cx);
        cx.notify();
        Some(String::from_utf8_lossy(&copied).into_owned())
    }

    pub fn delete_catalog(&mut self, name: &str, tier: &str, cx: &mut Context<Self>) -> bool {
        let tier = match tier {
            "plugin" | "cloud" => return false,
            "project" => Tier::Project,
            _ => Tier::Mine,
        };
        let ok = self.catalogs.remove_in(name.as_bytes(), tier);
        if ok {
            if self
                .settings
                .read(cx)
                .text("styles.lastCatalog", WindowId(0))
                == name
            {
                let _ = self.settings.update(cx, |s, cx| {
                    s.set("styles.lastCatalog", self.catalog_name(), cx)
                });
            }
            cx.notify();
        }
        ok
    }

    pub fn doc_selected(&self) -> &[usize] {
        &self.doc_selected
    }

    pub fn set_doc_selected(&mut self, selected: Vec<usize>, cx: &mut Context<Self>) {
        self.doc_selected = selected;
        cx.notify();
    }

    pub fn store_selected(&self) -> &[usize] {
        &self.store_selected
    }

    pub(crate) fn set_selected_rows(&mut self, store: bool, rows: Vec<usize>) {
        if store {
            self.store_selected = rows;
        } else {
            self.doc_selected = rows;
        }
    }

    pub fn editor(&self) -> &StyleEditorState {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut StyleEditorState {
        &mut self.editor
    }

    pub fn open_colour_popover(&mut self, slot: StyleColourSlot, cx: &mut Context<Self>) {
        let next_gen = self.editor.colour_popover.generation + 1;
        let colour = self.editor.colour_of(slot);
        self.editor.colour_popover = StyleColourPopover {
            opened: true,
            generation: next_gen,
            slot,
            colour,
        };
        cx.notify();
    }

    pub fn set_popover_colour(&mut self, colour: Colour, cx: &mut Context<Self>) {
        if !self.editor.colour_popover.opened {
            return;
        }
        self.editor.colour_popover.colour = colour;
        self.editor
            .set_colour(self.editor.colour_popover.slot, colour);
        cx.notify();
    }

    pub fn close_colour_popover(&mut self, cx: &mut Context<Self>) {
        self.editor.colour_popover.opened = false;
        cx.notify();
    }

    pub fn begin_edit(
        &mut self,
        in_store: bool,
        row: usize,
        cx: &mut Context<Self>,
    ) -> Option<StyleValues> {
        let style = self.open_edit(in_store, row, cx)?;
        self.set_selected_rows(in_store, vec![row]);
        self.set_selected_rows(!in_store, Vec::new());
        Some(style)
    }

    pub(crate) fn style_at(&self, in_store: bool, row: usize, cx: &App) -> Option<StyleValues> {
        if in_store {
            return self.catalogs.styles().get(row).cloned();
        }
        let session = self.active_session(cx)?;
        let styles = document_styles(session.read(cx).session())?;
        styles.into_iter().nth(row)
    }

    pub(crate) fn open_edit(
        &mut self,
        in_store: bool,
        row: usize,
        cx: &mut Context<Self>,
    ) -> Option<StyleValues> {
        let style = self.style_at(in_store, row, cx)?;
        self.bind_document(cx);
        self.editor.active = true;
        self.editor.in_store = in_store;
        self.editor.row = Some(row);
        self.editor.cloud_id = (in_store && self.catalogs.in_cloud())
            .then(|| self.catalogs.cloud_slot(row).map(|s| s.id.clone()))
            .flatten();
        self.editor.original = Some(style.clone());
        self.editor.draft = style.clone();
        self.editor.opened_mixed = 0;
        self.editor.direction = None;
        self.editor.mixed = 0;
        self.editor.name_focused = true;
        self.editor.colour_popover.opened = false;
        self.visible = true;
        cx.notify();
        Some(style)
    }

    pub fn begin_new(&mut self, in_store: bool, cx: &mut Context<Self>) -> StyleValues {
        let existing = if in_store {
            self.catalogs.styles().clone()
        } else {
            self.active_session(cx)
                .and_then(|s| document_styles(s.read(cx).session()))
                .unwrap_or_default()
        };
        let name = new_style_name(&existing, b"New Style");
        let style = default_style(name);
        self.bind_document(cx);
        self.editor.active = true;
        self.editor.in_store = in_store;
        self.editor.row = None;
        self.editor.cloud_id = None;
        self.editor.copy_of = None;
        self.editor.original = None;
        self.editor.draft = style.clone();
        self.editor.opened_mixed = 0;
        self.editor.direction = None;
        self.editor.mixed = 0;
        self.editor.name_focused = true;
        self.editor.colour_popover.opened = false;
        cx.notify();
        style
    }

    /// Starts a new style from `row`, added only when it is applied.
    pub fn begin_copy(
        &mut self,
        in_store: bool,
        row: usize,
        cx: &mut Context<Self>,
    ) -> Option<StyleValues> {
        let mut copy = self.style_at(in_store, row, cx)?;
        let source = copy.name.clone();
        let mut args = FluentArgs::new();
        let shown = String::from_utf8_lossy(&source).into_owned();
        args.set("arg1", FluentValue::from(shown));
        copy.name = self
            .i18n
            .read(cx)
            .format("styles-copy-of", &args)
            .into_bytes();
        self.begin_new(in_store, cx);
        self.editor.copy_of = Some(source);
        self.editor.draft = copy.clone();
        Some(copy)
    }

    fn bind_document(&mut self, cx: &App) {
        if self.document.is_none() {
            self.document = self.workspace.read(cx).active_document();
        }
    }

    pub fn end_edit(&mut self, cx: &mut Context<Self>) {
        self.editor.active = false;
        self.editor.row = None;
        self.editor.cloud_id = None;
        self.editor.original = None;
        self.editor.opened_mixed = 0;
        self.editor.direction = None;
        self.editor.mixed = 0;
        self.editor.name_focused = false;
        self.editor.colour_popover.opened = false;
        cx.notify();
    }

    pub fn needs_rename_question(&self, values: &StyleValues) -> bool {
        self.editor
            .original
            .as_ref()
            .is_some_and(|orig| !self.editor.in_store && orig.name != values.name)
    }

    pub fn commit_edit(
        &mut self,
        values: StyleValues,
        selected: Vec<usize>,
        rename_lines: bool,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let in_store = self.editor.in_store;
        let old_name = self
            .editor
            .original
            .as_ref()
            .map(|o| o.name.clone())
            .unwrap_or_default();
        let fields = self.editor.original.as_ref().map_or(u32::MAX, |orig| {
            compare_styles(orig, &values) | self.editor.opened_mixed & !self.editor.mixed
        });
        let edit = StyleEdit {
            row: self.editor.row,
            style: values.clone(),
            old_name: old_name.clone(),
            selected,
            fields,
        };

        if in_store {
            if self.catalogs.in_cloud() {
                return self.commit_cloud_edit(values, edit, cx);
            }
            if self.catalogs.read_only() {
                let reason = if self.catalogs.unreadable() {
                    "styles-this-catalogue-could-not-be-read"
                } else {
                    "styles-this-catalogue-comes-with-a"
                };
                return Err(self.i18n.read(cx).get(reason).into_owned());
            }
            let styles = self.catalogs.styles_mut();
            let row = commit_style(styles, &edit).map_err(|dup| {
                let name = String::from_utf8_lossy(&dup);
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(name.as_ref()));
                self.i18n
                    .read(cx)
                    .format("styles-style-named-already-exists", &args)
            })?;
            self.catalogs.mark_changed();
            self.store_catalogue(cx);
            self.editor.row = Some(row);
            self.editor.original = Some(values.clone());
            self.editor.draft = values;
            cx.notify();
            return Ok(row);
        }

        let Some(session_entity) = self.active_session(cx) else {
            return Err(self.i18n.read(cx).get("grid-no-document-open").into_owned());
        };
        let mut styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let old_len = styles.len();
        let row = commit_style(&mut styles, &edit).map_err(|dup| {
            let name = String::from_utf8_lossy(&dup);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name.as_ref()));
            self.i18n
                .read(cx)
                .format("styles-style-named-already-exists", &args)
        })?;
        let mut origin: Vec<Option<usize>> = (0..old_len).map(Some).collect();
        while origin.len() < styles.len() {
            origin.push(None);
        }
        let rename = if rename_lines && !old_name.is_empty() && old_name != values.name {
            Some((old_name, values.name.clone()))
        } else {
            None
        };
        let copy = self
            .editor
            .copy_of
            .clone()
            .filter(|_| self.editor.row.is_none())
            .map(|source| (source, values.name.clone()));
        let direction = self.editor.direction.or(match self.shown_direction(cx) {
            Some(SharedDirection::One(copied))
                if self.editor.copy_of.is_some() && self.editor.row.is_none() =>
            {
                Some(copied)
            }
            _ => None,
        });
        let named: Vec<Vec<u8>> = match edit.selected.as_slice() {
            [] => vec![values.name.clone()],
            rows => rows
                .iter()
                .filter_map(|&row| Some(styles.get(row)?.name.clone()))
                .collect(),
        };
        let refused = crate::refused_edit_key(session_entity.read(cx).session())
            .map(|key| self.i18n.read(cx).get(key).into_owned());
        session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let began = session.begin_transaction("Style editing");
                if !began && direction.is_some() {
                    return Err(refused.unwrap_or_default());
                }
                let set = set_document_styles(session, &styles, &origin, rename, copy)
                    .map_err(|refusal| refused.unwrap_or_else(|| format!("{refusal:?}")))
                    .and_then(|()| match direction {
                        Some(chosen) if !choose_direction(session, &named, chosen) => {
                            Err("direction".to_owned())
                        }
                        _ => Ok(()),
                    });
                if began && set.is_ok() {
                    session.commit_transaction();
                } else if began {
                    session.rollback_transaction();
                }
                set
            })
        })?;
        self.editor.direction = None;
        self.see_document(cx);
        self.editor.row = Some(row);
        self.editor.original = Some(values.clone());
        self.editor.draft = values;
        cx.notify();
        Ok(row)
    }

    pub fn add_to_store(
        &mut self,
        rows: &[usize],
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        let Some(session) = self.active_session(cx) else {
            return Vec::new();
        };
        let styles = document_styles(session.read(cx).session()).unwrap_or_default();
        let picked = rows.iter().filter_map(|&row| styles.get(row).cloned());
        self.add_styles_to_store(&picked.collect(), choices, cx)
    }

    fn commit_cloud_edit(
        &mut self,
        values: StyleValues,
        mut edit: StyleEdit,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let Some(cloud) = self.cloud_controller(cx) else {
            return Err(self.format_cloud_error(CloudMutationError::SignedOut, cx));
        };
        if self.catalogs.read_only() {
            return Err(self.format_cloud_error(CloudMutationError::Offline, cx));
        }
        let mut simulated = self.catalogs.styles().clone();
        let before_len = simulated.len();
        if let Some(cloud_id) = self.editor.cloud_id.as_deref() {
            let Some(resolved_row) = self
                .catalogs
                .cloud_slots()
                .iter()
                .position(|s| s.id == cloud_id)
            else {
                return Err(self.format_cloud_error(CloudMutationError::NotFound, cx));
            };
            edit.row = Some(resolved_row);
            edit.old_name = simulated[resolved_row].name.clone();
        } else {
            edit.row = None;
        }
        let row = commit_style(&mut simulated, &edit).map_err(|dup| {
            let name = String::from_utf8_lossy(&dup);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name.as_ref()));
            self.i18n
                .read(cx)
                .format("styles-style-named-already-exists", &args)
        })?;
        let is_new = self.editor.cloud_id.is_none() || row >= before_len;
        let final_row = if is_new {
            let created = cloud.update(cx, |c, cx| c.create_style(values.clone(), Vec::new(), cx));
            created.map_err(|err| self.format_cloud_error(err, cx))?
        } else {
            let mut targets: Vec<usize> = vec![row];
            if edit.fields != 0 {
                for &r in &edit.selected {
                    if r != row && r < before_len && !targets.contains(&r) {
                        targets.push(r);
                    }
                }
            }
            let updates: Vec<(String, StyleValues, Vec<String>)> = targets
                .into_iter()
                .filter_map(|r| {
                    let slot = self.catalogs.cloud_slot(r)?;
                    if slot.etag.is_empty() {
                        return Some((String::new(), simulated[r].clone(), Vec::new()));
                    }
                    let extra = extra_font_names(&slot.style, &slot.fonts);
                    Some((slot.id.clone(), simulated[r].clone(), extra))
                })
                .collect();
            if updates.iter().any(|(id, _, _)| id.is_empty()) {
                return Err(self.format_cloud_error(CloudMutationError::Busy, cx));
            }
            for (id, style, fonts) in updates {
                cloud
                    .update(cx, |c, cx| c.update_style(&id, style, fonts, cx))
                    .map_err(|err| self.format_cloud_error(err, cx))?;
            }
            row
        };
        self.sync_cloud_catalog(cloud, cx);
        self.editor.row = Some(final_row);
        self.editor.cloud_id = self.catalogs.cloud_slot(final_row).map(|s| s.id.clone());
        self.editor.original = Some(values.clone());
        self.editor.draft = values;
        cx.notify();
        Ok(final_row)
    }

    pub(crate) fn save_styles_to_cloud(
        &mut self,
        styles: &StyleList,
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        let Some(cloud) = self.cloud_controller(cx) else {
            return Vec::new();
        };
        let result = cloud.update(cx, |c, cx| c.save_batch_with_choices(styles, choices, cx));
        match result {
            Ok(landed) => {
                self.sync_cloud_catalog(cloud, cx);
                cx.notify();
                landed
            }
            Err(err) => {
                let title = self
                    .i18n
                    .read(cx)
                    .get("styles-cloud-save-failed")
                    .into_owned();
                let detail = self.format_cloud_error(err, cx);
                if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
                    toasts.update(cx, |host, cx| {
                        host.push_notice(ToastLevel::Warning, title, detail, cx);
                    });
                }
                Vec::new()
            }
        }
    }

    pub(crate) fn add_styles_to_store(
        &mut self,
        styles: &StyleList,
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        if self.catalogs.in_cloud() {
            return self.save_styles_to_cloud(styles, choices, cx);
        }
        if self.catalogs.read_only() {
            return Vec::new();
        }
        let landed = transfer_styles_with_choices(self.catalogs.styles_mut(), styles, choices);
        if !landed.is_empty() {
            self.catalogs.mark_changed();
            self.store_catalogue(cx);
            cx.notify();
        }
        landed
    }

    pub(crate) fn add_styles_to_document(
        &mut self,
        styles: &StyleList,
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        let Some(session) = self.active_session(cx) else {
            return Vec::new();
        };
        cx.notify();
        let landed = Self::add_styles_to(&session, styles, choices, cx);
        self.see_document(cx);
        landed
    }

    pub(crate) fn add_styles_to(
        session: &Entity<DocumentSessionEntity>,
        styles: &StyleList,
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        let Some(mut into) = document_styles(session.read(cx).session()) else {
            return Vec::new();
        };
        let before = into.len();
        let landed = transfer_styles_with_choices(&mut into, styles, choices);
        if landed.is_empty() {
            return landed;
        }
        let origin: Vec<Option<usize>> = (0..into.len())
            .map(|row| (row < before).then_some(row))
            .collect();
        let _ = session.update(cx, |session, cx| {
            session.update_session(cx, |session| {
                set_document_styles(session, &into, &origin, None, None)
            })
        });
        landed
    }
}

impl BasePanel for StyleManagerView {
    fn panel_name(&self) -> &'static str {
        STYLE_MANAGER_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(STYLE_MANAGER_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "catalog": self.catalog_name(),
            "tier": self.catalog_tier(),
            "editing": self.editor.active,
        }));
        state
    }
}

impl Panel for StyleManagerView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("search-styles").into_owned())
    }
}

impl StyleManagerView {
    pub fn editor_layout_report(
        &self,
        available_width: f32,
        available_height: f32,
    ) -> StyleEditorLayoutReport {
        const PREFERRED_W: f32 = 820.0;
        const PREFERRED_H: f32 = 640.0;
        const EDITOR_MIN_CONTENT_W: f32 = 820.0;
        let window_width = PREFERRED_W.min(available_width);
        let window_height = PREFERRED_H.min(available_height);
        let view_width = (window_width - 24.0).max(200.0);
        let content_width = if available_width >= 853.0 {
            view_width
        } else {
            EDITOR_MIN_CONTENT_W.max(view_width)
        };
        let horizontal_scrollbar_visible = content_width > view_width + 0.5;
        let horizontal_scrollbar_size = if horizontal_scrollbar_visible {
            (view_width / content_width).clamp(0.05, 0.99)
        } else {
            1.0
        };
        let gap = 8.0_f32;
        let col_w = ((content_width - gap * 3.0) / 4.0).max(1.0);
        let column_rects = [
            (0.0, col_w),
            (col_w + gap, col_w * 2.0 + gap),
            ((col_w + gap) * 2.0, col_w * 3.0 + gap * 2.0),
            ((col_w + gap) * 3.0, content_width),
        ];
        StyleEditorLayoutReport {
            window_width,
            window_height,
            content_width,
            view_width,
            horizontal_scrollbar_visible,
            horizontal_scrollbar_size,
            column_rects,
        }
    }

    pub fn border_style_label(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get(self.editor.border_style_ftl_id())
            .into_owned()
    }
}

pub struct StyleManagerPanelRegistration;

impl PanelRegistration for StyleManagerPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("styles".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(180.0), px(120.0)),
            ..PanelDescriptor::new(STYLE_MANAGER_PANEL_NAME, "search-styles")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| {
            crate::styles_panel::StylesPanelView::new(workspace, settings, i18n.clone(), window, cx)
        });
        DockPanelEntry::new(meta, entity)
    }
}
