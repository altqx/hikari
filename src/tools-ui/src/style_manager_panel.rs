use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, EmptyStateView, I18nEntity, LocaleChanged, LocaleDirectionExt as _,
    PanelDescriptor, PanelRegistration, ServiceRegistryGlobal, SettingsChanged, SettingsEntity,
    SettingsHandle, WorkspaceEntity, WorkspaceHandle, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_subtitle::{Colour, StyleValues};
use hikari_tools::style_manager::{
    ClashAction, ClashChoice, ClashChoices, CleanResult, PluginCatalog, StyleCatalogs, StyleEdit,
    StyleMove, Tier, clean_document_styles, commit_style, compare_styles, default_style,
    document_styles, free_style_name, move_styles, new_style_name, set_document_styles,
    transfer_styles_with_choices,
};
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
        ftl_id: "styles-135-chinese-big5",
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferClashInfo {
    pub name: String,
    pub same: bool,
    pub suggestion: String,
    pub occurrence: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingStylePrompt {
    pub style_name: String,
    pub text: String,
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
    pub original: Option<StyleValues>,
    pub draft: StyleValues,
    pub name_focused: bool,
    pub font_filter: String,
    pub available_fonts: Vec<String>,
    pub font_catalogs: BTreeMap<String, Vec<String>>,
    pub font_catalog_index: usize,
    pub font_sample_filter_on: bool,
    pub font_sample_filter_text: String,
    pub font_sample_supported: BTreeSet<String>,
    pub font_dropdown_open: bool,
    pub font_scroll_offset: usize,
    pub font_face_lookups: usize,
    pub live_sample_family: String,
    pub colour_popover: StyleColourPopover,
}

impl StyleEditorState {
    pub fn font_catalog_choices(&self) -> Vec<String> {
        crate::with_bundled_i18n(|rt| self.font_catalog_choices_with(rt))
    }

    pub fn font_catalog_choices_with(&self, i18n: &I18n) -> Vec<String> {
        let mut out = vec![
            i18n.get("fonts-all-fonts").into_owned(),
            i18n.get("fonts-without-catalogue").into_owned(),
        ];
        out.extend(self.font_catalogs.keys().cloned());
        out
    }

    pub fn current_font_catalog_label(&self) -> String {
        crate::with_bundled_i18n(|rt| self.current_font_catalog_label_with(rt))
    }

    pub fn current_font_catalog_label_with(&self, i18n: &I18n) -> String {
        let choices = self.font_catalog_choices_with(i18n);
        choices
            .get(self.font_catalog_index)
            .cloned()
            .unwrap_or_else(|| i18n.get("fonts-all-fonts").into_owned())
    }

    pub fn catalog_filtered_fonts(&self) -> Vec<String> {
        let mut list: Vec<String> = match self.font_catalog_index {
            0 => self.available_fonts.clone(),
            1 => {
                let assigned: BTreeSet<&str> = self
                    .font_catalogs
                    .values()
                    .flat_map(|v| v.iter().map(String::as_str))
                    .collect();
                self.available_fonts
                    .iter()
                    .filter(|f| !assigned.contains(f.as_str()))
                    .cloned()
                    .collect()
            }
            idx => {
                let Some(name) = self.font_catalogs.keys().nth(idx - 2) else {
                    return self.available_fonts.clone();
                };
                let members: BTreeSet<&str> = self.font_catalogs[name]
                    .iter()
                    .map(String::as_str)
                    .collect();
                self.available_fonts
                    .iter()
                    .filter(|f| members.contains(f.as_str()))
                    .cloned()
                    .collect()
            }
        };
        if self.font_sample_filter_on && !self.font_sample_supported.is_empty() {
            list.retain(|f| self.font_sample_supported.contains(f));
        }
        list
    }

    pub fn filtered_fonts(&self) -> Vec<String> {
        let base = self.catalog_filtered_fonts();
        let query = self.font_filter.trim().to_ascii_lowercase();
        if query.is_empty() {
            return base;
        }
        base.into_iter()
            .filter(|f| f.to_ascii_lowercase().contains(&query))
            .collect()
    }

    pub fn visible_font_rows(&self) -> Vec<String> {
        if !self.font_dropdown_open {
            return Vec::new();
        }
        const MAX_VISIBLE_ROWS: usize = 20;
        let all = self.filtered_fonts();
        let start = self.font_scroll_offset.min(all.len());
        let end = (start + MAX_VISIBLE_ROWS).min(all.len());
        all[start..end].to_vec()
    }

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
        let code = String::from_utf8_lossy(&self.draft.encoding);
        STYLE_ENCODINGS
            .iter()
            .position(|e| e.code == code.as_ref())
            .unwrap_or(0)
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
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    catalogs: StyleCatalogs,
    doc_selected: Vec<usize>,
    store_selected: Vec<usize>,
    editor: StyleEditorState,
    missing_style_prompt: Option<MissingStylePrompt>,
    preview_text: String,
    visible: bool,
    _i18n_sub: Subscription,
    _settings_sub: Subscription,
}

impl EventEmitter<PanelEvent> for StyleManagerView {}

impl Focusable for StyleManagerView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StyleManagerView {
    pub fn new(
        catalog_dir: PathBuf,
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut catalogs = StyleCatalogs::new(catalog_dir);
        let last_catalog = settings.read(cx).text("styles.lastCatalog", WindowId(0));
        if !last_catalog.is_empty() && !catalogs.choose(last_catalog.as_bytes()) {
            let _ = catalogs.choose(b"Default");
        }
        let (preview_text, font_sample_filter_text, font_sample_filter_on) = {
            let store = settings.read(cx);
            (
                store.text(ids::STYLES_PREVIEW_TEXT, WindowId(0)),
                store.text(ids::STYLES_EDIT_FILTER_TEXT, WindowId(0)),
                store.boolean(ids::STYLES_EDIT_FILTER_TEXT_ON, WindowId(0)),
            )
        };
        let _i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify());
        let _settings_sub = cx.subscribe(&settings, |this, entity, event: &SettingsChanged, cx| {
            let mut changed = false;
            if event.full_reload || event.changed_ids.contains(&ids::STYLES_PREVIEW_TEXT) {
                let next = entity.read(cx).text(ids::STYLES_PREVIEW_TEXT, WindowId(0));
                if this.preview_text != next {
                    this.preview_text = next;
                    changed = true;
                }
            }
            if event.full_reload || event.changed_ids.contains(&ids::STYLES_EDIT_FILTER_TEXT) {
                let next = entity
                    .read(cx)
                    .text(ids::STYLES_EDIT_FILTER_TEXT, WindowId(0));
                if this.editor.font_sample_filter_text != next {
                    this.editor.font_sample_filter_text = next;
                    changed = true;
                }
            }
            if event.full_reload || event.changed_ids.contains(&ids::STYLES_EDIT_FILTER_TEXT_ON) {
                let next = entity
                    .read(cx)
                    .boolean(ids::STYLES_EDIT_FILTER_TEXT_ON, WindowId(0));
                if this.editor.font_sample_filter_on != next {
                    this.editor.font_sample_filter_on = next;
                    changed = true;
                }
            }
            if changed {
                cx.notify();
            }
        });
        let editor = StyleEditorState {
            font_sample_filter_on,
            font_sample_filter_text,
            ..StyleEditorState::default()
        };
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            catalogs,
            doc_selected: Vec::new(),
            store_selected: Vec::new(),
            editor,
            missing_style_prompt: None,
            preview_text,
            visible: false,
            _i18n_sub,
            _settings_sub,
        };
        view.refresh_fonts(cx);
        view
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
        if self.catalogs.from_plugin() {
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

    pub fn delete_catalog_enabled(&self) -> bool {
        !self.catalogs.read_only() && self.catalogs.current() != b"Default"
    }

    pub fn store_commands_enabled(&self) -> bool {
        !self.catalogs.read_only()
    }

    pub fn set_plugin_catalogs(&mut self, plugins: Vec<PluginCatalog>, cx: &mut Context<Self>) {
        self.catalogs.set_plugin_catalogs(plugins);
        cx.notify();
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

    fn active_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        self.workspace.read(cx).active_session_entity()
    }

    fn persist_last_catalog(&self, cx: &mut Context<Self>) {
        if self.catalogs.from_plugin() {
            return;
        }
        let name = self.catalog_name();
        let _ = self
            .settings
            .update(cx, |s, cx| s.set("styles.lastCatalog", name, cx));
    }

    pub fn create_catalog(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        if !self.catalogs.create(name.as_bytes().to_vec(), Tier::Mine) {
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
            "plugin" => self.catalogs.choose_plugin(name.as_bytes()),
            "project" => self.catalogs.choose_in(name.as_bytes(), Tier::Project),
            _ => self.catalogs.choose_in(name.as_bytes(), Tier::Mine),
        };
        if ok && persist && tier != "plugin" {
            self.persist_last_catalog(cx);
        }
        cx.notify();
        ok
    }

    pub fn copy_plugin_catalog_to_mine(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let copied = self.catalogs.copy_plugin_to_mine()?;
        self.persist_last_catalog(cx);
        cx.notify();
        Some(String::from_utf8_lossy(&copied).into_owned())
    }

    pub fn delete_catalog(&mut self, name: &str, tier: &str, cx: &mut Context<Self>) -> bool {
        let tier = match tier {
            "plugin" => return false,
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

    pub fn editor(&self) -> &StyleEditorState {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut StyleEditorState {
        &mut self.editor
    }

    pub fn missing_style_prompt(&self) -> Option<&MissingStylePrompt> {
        self.missing_style_prompt.as_ref()
    }

    pub fn refresh_fonts(&mut self, cx: &App) {
        let mut names = Vec::new();
        if let Some(services) = cx.try_global::<ServiceRegistryGlobal>() {
            let resolver = services.font_resolver();
            for face in resolver.list_faces() {
                if !names.contains(&face.family) {
                    names.push(face.family);
                }
            }
        }
        names.sort_by_key(|f| f.to_ascii_lowercase());
        self.editor.available_fonts = names;
    }

    pub fn set_font_families(&mut self, mut families: Vec<String>, cx: &mut Context<Self>) {
        families.sort_by_key(|f| f.to_ascii_lowercase());
        families.dedup();
        self.editor.available_fonts = families;
        cx.notify();
    }

    pub fn set_font_filter(&mut self, filter: impl Into<String>, cx: &mut Context<Self>) {
        self.editor.font_filter = filter.into();
        cx.notify();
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
        let style = if in_store {
            self.catalogs.styles().get(row)?.clone()
        } else {
            let session_entity = self.active_session(cx)?;
            let styles = document_styles(session_entity.read(cx).session())?;
            styles.get(row)?.clone()
        };
        self.editor.active = true;
        self.editor.in_store = in_store;
        self.editor.row = Some(row);
        self.editor.original = Some(style.clone());
        self.editor.draft = style.clone();
        self.editor.name_focused = true;
        self.editor.colour_popover.opened = false;
        if !in_store {
            self.doc_selected = vec![row];
        } else {
            self.store_selected = vec![row];
        }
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
        self.editor.active = true;
        self.editor.in_store = in_store;
        self.editor.row = None;
        self.editor.original = None;
        self.editor.draft = style.clone();
        self.editor.name_focused = true;
        self.editor.colour_popover.opened = false;
        cx.notify();
        style
    }

    pub fn end_edit(&mut self, cx: &mut Context<Self>) {
        self.editor.active = false;
        self.editor.row = None;
        self.editor.original = None;
        self.editor.name_focused = false;
        self.editor.colour_popover.opened = false;
        cx.notify();
    }

    /// Opens the Style Editor on the named document style, or asks to create it if missing.
    pub fn edit_document_style_by_name(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session(cx) else {
            return false;
        };
        let styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        if let Some(idx) = styles.iter().position(|s| s.name == name.as_bytes()) {
            self.missing_style_prompt = None;
            self.begin_edit(false, idx, cx);
            return true;
        }
        self.visible = true;
        self.editor.active = true;
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(name));
        let text = self
            .i18n
            .read(cx)
            .format("styles-this-file-has-no-style", &args);
        self.missing_style_prompt = Some(MissingStylePrompt {
            style_name: name.to_owned(),
            text,
        });
        cx.notify();
        false
    }

    pub fn answer_missing_style_prompt(&mut self, answer: &str, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.missing_style_prompt.take() else {
            return false;
        };
        if answer != "create" {
            cx.notify();
            return false;
        }
        let Some(session_entity) = self.active_session(cx) else {
            return false;
        };
        let mut styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let mut origin: Vec<Option<usize>> = (0..styles.len()).map(Some).collect();
        let new_index = styles.len();
        let created = default_style(prompt.style_name.into_bytes());
        styles.push(created.clone());
        origin.push(None);
        let ok = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &styles, &origin, None, None).is_ok()
            })
        });
        if ok {
            self.begin_edit(false, new_index, cx);
        }
        ok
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
        let fields = self
            .editor
            .original
            .as_ref()
            .map_or(u32::MAX, |orig| compare_styles(orig, &values));
        let edit = StyleEdit {
            row: self.editor.row,
            style: values.clone(),
            old_name: old_name.clone(),
            selected,
            fields,
        };

        if in_store {
            if self.catalogs.read_only() {
                return Err(self
                    .i18n
                    .read(cx)
                    .get("styles-this-catalogue-comes-with-a")
                    .into_owned());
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
            let _ = self.catalogs.save();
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
        session_entity
            .update(cx, |ent, cx| {
                ent.update_session(cx, |session| {
                    set_document_styles(session, &styles, &origin, rename, None)
                })
            })
            .map_err(|e| format!("{e:?}"))?;
        self.editor.row = Some(row);
        self.editor.original = Some(values.clone());
        self.editor.draft = values;
        self.doc_selected = vec![row];
        cx.notify();
        Ok(row)
    }

    pub fn transfer_clashes(
        &self,
        to_store: bool,
        rows: &[usize],
        cx: &App,
    ) -> Vec<TransferClashInfo> {
        let Some(session_entity) = self.active_session(cx) else {
            return Vec::new();
        };
        let doc_styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let (from, to) = if to_store {
            (&doc_styles, self.catalogs.styles())
        } else {
            (self.catalogs.styles(), &doc_styles)
        };
        let mut out = Vec::new();
        let mut counts: std::collections::BTreeMap<Vec<u8>, usize> =
            std::collections::BTreeMap::new();
        for &row in rows {
            let Some(style) = from.get(row) else {
                continue;
            };
            if let Some(existing) = to.iter().find(|s| s.name == style.name) {
                let occ = counts.entry(style.name.clone()).or_insert(0);
                let occurrence = *occ;
                *occ += 1;
                out.push(TransferClashInfo {
                    name: String::from_utf8_lossy(&style.name).into_owned(),
                    same: existing == style,
                    suggestion: String::from_utf8_lossy(&free_style_name(to, &style.name))
                        .into_owned(),
                    occurrence,
                });
            }
        }
        out
    }

    pub fn add_to_store(
        &mut self,
        rows: &[usize],
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        if self.catalogs.read_only() {
            return Vec::new();
        }
        let Some(session_entity) = self.active_session(cx) else {
            return Vec::new();
        };
        let doc_styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let selected_set: BTreeSet<usize> = rows.iter().copied().collect();
        let mut picked = Vec::new();
        for (i, s) in doc_styles.iter().enumerate() {
            if selected_set.contains(&i) {
                picked.push(s.clone());
            }
        }
        let landed = transfer_styles_with_choices(self.catalogs.styles_mut(), &picked, choices);
        if !landed.is_empty() {
            self.catalogs.mark_changed();
            let _ = self.catalogs.save();
            cx.notify();
        }
        landed
    }

    pub fn add_to_document(
        &mut self,
        rows: &[usize],
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        let Some(session_entity) = self.active_session(cx) else {
            return Vec::new();
        };
        let mut doc_styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let old_len = doc_styles.len();
        let picked: Vec<StyleValues> = rows
            .iter()
            .filter_map(|&i| self.catalogs.styles().get(i).cloned())
            .collect();
        let landed = transfer_styles_with_choices(&mut doc_styles, &picked, choices);
        if landed.is_empty() {
            return landed;
        }
        let mut origin: Vec<Option<usize>> = (0..old_len).map(Some).collect();
        while origin.len() < doc_styles.len() {
            origin.push(None);
        }
        let _ = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &doc_styles, &origin, None, None)
            })
        });
        cx.notify();
        landed
    }

    pub fn move_document_styles(
        &mut self,
        rows: &[usize],
        dir: StyleMove,
        cx: &mut Context<Self>,
    ) -> Vec<usize> {
        let Some(session_entity) = self.active_session(cx) else {
            return Vec::new();
        };
        let mut styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let next_selected = move_styles(&mut styles, rows.to_vec(), dir);
        let origin: Vec<Option<usize>> = styles.iter().map(|_| None).collect();
        let _ = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &styles, &origin, None, None)
            })
        });
        self.doc_selected = next_selected.clone();
        cx.notify();
        next_selected
    }

    pub fn delete_unused_styles(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(CleanResult, String)> {
        let session_entity = self.active_session(cx)?;
        let res = session_entity
            .update(cx, |ent, cx| ent.update_session(cx, clean_document_styles))
            .ok()?;
        let mut report = String::new();
        if !res.deleted.is_empty() {
            let mut args = FluentArgs::new();
            args.set("count", FluentValue::from(res.deleted.len() as i64));
            let header = self
                .i18n
                .read(cx)
                .format("styles-deleted-unused-styles", &args);
            report.push_str(&header);
            report.push('\n');
            for name in &res.deleted {
                report.push_str(&String::from_utf8_lossy(name));
                report.push('\n');
            }
        }
        cx.notify();
        Some((res, report))
    }

    pub fn clash_choice(action: ClashAction, new_name: &str) -> ClashChoice {
        ClashChoice {
            action,
            new_name: new_name.as_bytes().to_vec(),
        }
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
        SharedString::from(
            self.i18n
                .read(cx)
                .get("main-window-style-manager")
                .into_owned(),
        )
    }
}

impl StyleManagerView {
    pub fn ass_more_menu_items(&self) -> Vec<&'static str> {
        vec![
            "assMoveToTop",
            "assMoveToBottom",
            "assSortByName",
            "|",
            "assClean",
        ]
    }

    pub fn store_more_menu_items(&self) -> Vec<&'static str> {
        vec!["storeMoveToTop", "storeMoveToBottom", "storeSortByName"]
    }

    pub fn set_font_catalogs(
        &mut self,
        catalogs: BTreeMap<String, Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        self.editor.font_catalogs = catalogs;
        let max_idx = self.editor.font_catalog_choices().len().saturating_sub(1);
        if self.editor.font_catalog_index > max_idx {
            self.editor.font_catalog_index = 0;
        }
        cx.notify();
    }

    pub fn choose_font_catalog(&mut self, index: usize, cx: &mut Context<Self>) {
        let len = self.editor.font_catalog_choices().len();
        self.editor.font_catalog_index = if index < len { index } else { 0 };
        cx.notify();
    }

    pub fn delete_font_catalog(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let was_selected = self
            .editor
            .font_catalog_choices()
            .get(self.editor.font_catalog_index)
            .is_some_and(|c| c == name);
        if self.editor.font_catalogs.remove(name).is_none() {
            return false;
        }
        if was_selected
            || self.editor.font_catalog_index >= self.editor.font_catalog_choices().len()
        {
            self.editor.font_catalog_index = 0;
        }
        cx.notify();
        true
    }

    pub fn font_sample_filter_text(&self) -> &str {
        &self.editor.font_sample_filter_text
    }

    pub fn font_sample_filter_on(&self) -> bool {
        self.editor.font_sample_filter_on
    }

    pub fn set_font_sample_filter_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let next = text.into();
        self.editor.font_sample_filter_text = next.clone();
        if self
            .settings
            .read(cx)
            .text(ids::STYLES_EDIT_FILTER_TEXT, WindowId(0))
            != next
        {
            let _ = self
                .settings
                .update(cx, |s, cx| s.set(ids::STYLES_EDIT_FILTER_TEXT, next, cx));
        }
        cx.notify();
    }

    pub fn set_font_sample_filter(
        &mut self,
        enabled: bool,
        supported: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        self.editor.font_sample_filter_on = enabled;
        self.editor.font_sample_supported = supported;
        if self
            .settings
            .read(cx)
            .boolean(ids::STYLES_EDIT_FILTER_TEXT_ON, WindowId(0))
            != enabled
        {
            let _ = self.settings.update(cx, |s, cx| {
                s.set(ids::STYLES_EDIT_FILTER_TEXT_ON, enabled, cx)
            });
        }
        cx.notify();
    }

    pub fn set_available_fonts(&mut self, families: Vec<String>, cx: &mut Context<Self>) {
        self.editor.available_fonts = families;
        cx.notify();
    }

    pub fn open_font_dropdown(&mut self, cx: &mut Context<Self>) {
        self.editor.font_dropdown_open = true;
        self.editor.font_scroll_offset = 0;
        let visible = self.editor.visible_font_rows();
        self.editor.font_face_lookups += visible.len();
        if let Some(first) = visible.first() {
            self.editor.live_sample_family = first.clone();
        }
        cx.notify();
    }

    pub fn position_font_dropdown_at_end(&mut self, cx: &mut Context<Self>) {
        let total = self.editor.filtered_fonts().len();
        self.editor.font_scroll_offset = total.saturating_sub(20);
        cx.notify();
    }

    pub fn position_font_dropdown_at_beginning(&mut self, cx: &mut Context<Self>) {
        self.editor.font_scroll_offset = 0;
        cx.notify();
    }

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

impl Render for StyleManagerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let has_styles = !self.document_styles_list(cx).is_empty();
        let i18n = self.i18n.read(cx);
        let dir = i18n.direction();
        let catalog_heading = i18n.get("styles-style-catalogue").into_owned();
        let edit_heading = i18n.get("styles-edit-style-c247fa55").into_owned();
        let empty_styles = i18n.get("styles-no-styles-the-file-has").into_owned();
        let border_label = i18n.get(self.editor.border_style_ftl_id()).into_owned();
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .p(panel_padding_px())
            .gap(px(6.0))
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(div().child(format!(
                "{catalog_heading}: {} ({})",
                self.catalog_name(),
                self.catalog_tier()
            )));
        if self.editor.active {
            root = root.child(div().child(format!(
                "{edit_heading}: {} ({border_label})",
                String::from_utf8_lossy(&self.editor.draft.name),
            )));
        } else if !has_styles {
            root = root.child(EmptyStateView::new(empty_styles).with_icon("styles"));
        }
        root
    }
}

pub struct StyleManagerPanelRegistration {
    catalog_dir: PathBuf,
}

impl StyleManagerPanelRegistration {
    pub fn new(catalog_dir: PathBuf) -> Self {
        Self { catalog_dir }
    }
}

impl PanelRegistration for StyleManagerPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("styles".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(300.0), px(260.0)),
            toggle_command: Some(STYLE_MANAGER_COMMAND_ID.into()),
            ..PanelDescriptor::new(STYLE_MANAGER_PANEL_NAME, "main-window-style-manager")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let dir = self.catalog_dir.clone();
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| StyleManagerView::new(dir, workspace, settings, i18n.clone(), cx));
        DockPanelEntry::new(meta, entity)
    }
}
