use std::collections::HashMap;
use std::path::Path;

use gpui::{App, Context, Entity, Subscription};
use hikari_fonts::{LoadChoice, RenameClash};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::I18nEntity;

use crate::catalogs::{
    CatalogLoadPreview, FontCatalogsEntity, FontCatalogsEvent, FontsFromSubtitlesOutcome,
};

/// Notice emitted by the Font Catalogs window or Fonts from Subtitles dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogWindowNotice {
    pub text: String,
}

/// Controller state for the single-instance Font Catalogs manager window.
pub struct FontCatalogWindowState {
    visible: bool,
    open_count: u64,
    catalogs: Entity<FontCatalogsEntity>,
    i18n: Option<Entity<I18nEntity>>,
    current_font: String,
    selected_catalog: Option<String>,
    pending_load: Option<CatalogLoadPreview>,
    _sub: Subscription,
}

impl FontCatalogWindowState {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&catalogs, |this, cats, event: &FontCatalogsEvent, cx| {
            if matches!(event, FontCatalogsEvent::CatalogsChanged)
                && let Some(ref selected) = this.selected_catalog
                && cats.read(cx).catalogs().find(selected).is_none()
            {
                this.selected_catalog = cats.read(cx).catalog_names().into_iter().next();
            }
            cx.notify();
        });
        Self {
            visible: false,
            open_count: 0,
            catalogs,
            i18n,
            current_font: String::new(),
            selected_catalog: None,
            pending_load: None,
            _sub: sub,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn catalogs(&self) -> &Entity<FontCatalogsEntity> {
        &self.catalogs
    }

    /// Counts how many distinct window instances have been created (always 1 for single-instance).
    pub fn window_instance_count(&self) -> u64 {
        u64::from(self.open_count > 0)
    }

    pub fn current_font(&self) -> &str {
        &self.current_font
    }

    pub fn selected_catalog(&self) -> Option<&str> {
        self.selected_catalog.as_deref()
    }

    pub fn resolved_for(&self, cx: &App) -> String {
        self.catalogs.read(cx).resolved_preview_text()
    }

    pub fn sample_text(&self, cx: &App) -> String {
        self.catalogs.read(cx).resolved_preview_text()
    }

    pub fn open_for(
        &mut self,
        family: impl Into<String>,
        catalog: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.current_font = family.into();
        if catalog.is_some() {
            self.selected_catalog = catalog;
        } else if self.selected_catalog.is_none() {
            self.selected_catalog = self.catalogs.read(cx).catalog_names().into_iter().next();
        }
        if !self.visible {
            self.open_count = self.open_count.saturating_add(1);
        }
        self.visible = true;
        self.catalogs
            .update(cx, |cats, _| cats.mark_window_opened());
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.pending_load = None;
        cx.notify();
    }

    pub fn select_catalog(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.selected_catalog = name;
        cx.notify();
    }

    pub fn create_catalog(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let created = self
            .catalogs
            .update(cx, |cats, cx| cats.add_catalog(name, cx));
        if created {
            self.selected_catalog = Some(name.trim().to_owned());
            cx.notify();
        }
        created
    }

    pub fn rename_catalog(&mut self, from: &str, to: &str, cx: &mut Context<Self>) -> bool {
        let ok = self
            .catalogs
            .update(cx, |cats, cx| cats.rename_catalog(from, to, cx));
        if ok && self.selected_catalog.as_deref() == Some(from) {
            self.selected_catalog = Some(to.trim().to_owned());
        }
        cx.notify();
        ok
    }

    pub fn rename_catalog_with_clash(
        &mut self,
        from: &str,
        to: &str,
        clash: RenameClash,
        cx: &mut Context<Self>,
    ) -> bool {
        let ok = self.catalogs.update(cx, |cats, cx| {
            cats.rename_catalog_with_clash(from, to, clash, cx)
        });
        if ok && self.selected_catalog.as_deref() == Some(from) {
            self.selected_catalog = Some(to.trim().to_owned());
        }
        cx.notify();
        ok
    }

    pub fn delete_catalog(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let ok = self
            .catalogs
            .update(cx, |cats, cx| cats.remove_catalog(name, cx));
        if ok && self.selected_catalog.as_deref() == Some(name) {
            self.selected_catalog = self.catalogs.read(cx).catalog_names().into_iter().next();
        }
        cx.notify();
        ok
    }

    pub fn add_font(&mut self, catalog: &str, family: &str, cx: &mut Context<Self>) -> bool {
        self.catalogs
            .update(cx, |cats, cx| cats.add_font_to_catalog(catalog, family, cx))
    }

    pub fn remove_font(&mut self, catalog: &str, family: &str, cx: &mut Context<Self>) -> bool {
        self.catalogs.update(cx, |cats, cx| {
            cats.remove_font_from_catalog(catalog, family, cx)
        })
    }

    pub fn begin_load_file(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<CatalogLoadPreview> {
        let preview = self.catalogs.read(cx).preview_load_file(path);
        self.pending_load = preview.clone();
        cx.notify();
        preview
    }

    pub fn pending_load(&self) -> Option<&CatalogLoadPreview> {
        self.pending_load.as_ref()
    }

    pub fn apply_pending_load(
        &mut self,
        choices: &HashMap<String, LoadChoice>,
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(preview) = self.pending_load.take() else {
            return 0;
        };
        let count = self.catalogs.update(cx, |cats, cx| {
            cats.apply_load_preview(&preview, choices, cx)
        });
        cx.notify();
        count
    }

    pub fn status_text(&self, cx: &App) -> String {
        let state = self.catalogs.read(cx).autosave_state().clone();
        if state.failed {
            self.tr("fonts-not-saved-the-safety-copy", cx)
        } else {
            state.status
        }
    }

    pub fn is_status_visible(&self, cx: &App) -> bool {
        !self.status_text(cx).is_empty()
    }

    fn tr(&self, id: &str, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).get(id).into_owned()
        } else {
            I18n::bundled().get(id).into_owned()
        }
    }
}

/// Controller state for the "Add fonts from subtitles" dialog.
pub struct FontsFromSubtitlesState {
    visible: bool,
    catalogs: Entity<FontCatalogsEntity>,
    i18n: Option<Entity<I18nEntity>>,
    catalog_text: String,
    catalog_input_focused: bool,
    all_open_files: bool,
    replace: bool,
    active_file_name: String,
    open_file_count: usize,
    last_notice: Option<String>,
}

impl FontsFromSubtitlesState {
    pub fn new(catalogs: Entity<FontCatalogsEntity>, i18n: Option<Entity<I18nEntity>>) -> Self {
        Self {
            visible: false,
            catalogs,
            i18n,
            catalog_text: String::new(),
            catalog_input_focused: false,
            all_open_files: false,
            replace: false,
            active_file_name: String::new(),
            open_file_count: 1,
            last_notice: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn catalog_text(&self) -> &str {
        &self.catalog_text
    }

    pub fn is_catalog_input_focused(&self) -> bool {
        self.catalog_input_focused
    }

    pub fn all_open_files(&self) -> bool {
        self.all_open_files
    }

    pub fn replace(&self) -> bool {
        self.replace
    }

    pub fn last_notice(&self) -> Option<&str> {
        self.last_notice.as_deref()
    }

    pub fn open_file_count(&self) -> usize {
        self.open_file_count
    }

    pub fn catalog_names(&self, cx: &App) -> Vec<String> {
        self.catalogs.read(cx).catalog_names()
    }

    pub fn open(
        &mut self,
        initial_catalog: impl Into<String>,
        active_file_name: impl Into<String>,
        open_file_count: usize,
        cx: &mut Context<Self>,
    ) {
        self.catalog_text = initial_catalog.into();
        self.active_file_name = active_file_name.into();
        self.open_file_count = open_file_count.max(1);
        self.all_open_files = false;
        self.replace = false;
        self.catalog_input_focused = false;
        self.visible = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.catalog_input_focused = false;
        cx.notify();
    }

    /// Clicks the catalog combobox so subsequent keystrokes edit the catalog name.
    pub fn click_catalog_box(&mut self, cx: &mut Context<Self>) {
        self.catalog_input_focused = true;
        cx.notify();
    }

    pub fn set_catalog_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.catalog_text = text.into();
        cx.notify();
    }

    /// Appends typed text when the catalog combobox has focus.
    pub fn type_into_catalog_box(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if !self.catalog_input_focused {
            return false;
        }
        self.catalog_text.push_str(text);
        cx.notify();
        true
    }

    pub fn set_all_open_files(&mut self, all: bool, cx: &mut Context<Self>) {
        self.all_open_files = all;
        cx.notify();
    }

    pub fn set_replace(&mut self, replace: bool, cx: &mut Context<Self>) {
        self.replace = replace;
        cx.notify();
    }

    pub fn hint_text(&self, cx: &App) -> String {
        let mut base = if self.all_open_files && self.open_file_count > 1 {
            let mut args = FluentArgs::new();
            args.set("count", self.open_file_count as i64);
            args.set("arg1", "\\fn");
            self.tr_fmt("fonts-the-fonts-of-every-style-546ce4c1", &args, cx)
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", "\\fn");
            args.set("arg2", self.active_file_name.as_str());
            self.tr_fmt("fonts-the-fonts-of-every-style-da5e85b0", &args, cx)
        };
        if self.replace {
            let trimmed = self.catalog_text.trim();
            if let Some(existing) = self
                .catalogs
                .read(cx)
                .catalog_names()
                .into_iter()
                .find(|n| n.eq_ignore_ascii_case(trimmed))
                && !self
                    .catalogs
                    .read(cx)
                    .fonts_in_catalog(&existing)
                    .is_empty()
            {
                let mut args = FluentArgs::new();
                args.set("arg1", existing.as_str());
                let suffix = self.tr_fmt("fonts-the-fonts-holds-now-are", &args, cx);
                base.push(' ');
                base.push_str(&suffix);
            }
        }
        base
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) -> Option<FontsFromSubtitlesOutcome> {
        let name = self.catalog_text.clone();
        let all = self.all_open_files;
        let replace = self.replace;
        let outcome = self.catalogs.update(cx, |cats, cx| {
            cats.add_fonts_from_subtitles(&name, all, replace, cx)
        });
        if let Some(ref res) = outcome {
            self.last_notice = Some(res.notice.clone());
            self.visible = false;
            self.catalog_input_focused = false;
            cx.notify();
        }
        outcome
    }

    fn tr_fmt(&self, id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).format(id, args)
        } else {
            I18n::bundled().format(id, args)
        }
    }
}
