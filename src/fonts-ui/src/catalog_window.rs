use gpui::{App, Context, Entity, Subscription};
use hikari_fonts::RenameClash;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{ClashChoice, Tier};
use hikari_shell::I18nEntity;
use hikari_shell::controls::TierTransfer;

use crate::catalogs::{FontCatalogsEntity, FontCatalogsEvent, FontsFromSubtitlesOutcome};
use crate::tiered_catalogs::{CatalogKey, CatalogRow};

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
    chosen: Option<CatalogKey>,
    _sub: Subscription,
}

impl FontCatalogWindowState {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&catalogs, |this, _, event: &FontCatalogsEvent, cx| {
            if matches!(event, FontCatalogsEvent::CatalogsChanged) {
                this.keep_a_catalog_chosen(cx);
            }
            cx.notify();
        });
        Self {
            visible: false,
            open_count: 0,
            catalogs,
            i18n,
            current_font: String::new(),
            chosen: None,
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

    pub fn chosen(&self) -> Option<&CatalogKey> {
        self.chosen.as_ref()
    }

    /// The row of the chosen catalogue among [`FontCatalogsEntity::catalog_rows`].
    pub fn chosen_row(&self, cx: &App) -> Option<(usize, CatalogRow)> {
        let chosen = self.chosen.as_ref()?;
        self.catalogs
            .read(cx)
            .catalog_rows()
            .into_iter()
            .enumerate()
            .find(|(_, row)| row.key == *chosen)
    }

    /// After a project opened or closed, the catalogue of the same name takes over from a chosen
    /// one that is gone.
    fn keep_a_catalog_chosen(&mut self, cx: &App) {
        if self.chosen_row(cx).is_some() {
            return;
        }
        let catalogs = self.catalogs.read(cx);
        self.chosen = self
            .chosen
            .take()
            .and_then(|gone| catalogs.catalog_key(&gone.name))
            .or_else(|| catalogs.catalog_key(catalogs.catalogs().names().first()?));
    }

    pub fn open_for(&mut self, family: impl Into<String>, cx: &mut Context<Self>) {
        self.current_font = family.into();
        if self.open_count == 0 {
            let catalogs = self.catalogs.read(cx);
            let holding = catalogs.catalogs_of(&self.current_font);
            self.chosen = holding.first().and_then(|name| catalogs.catalog_key(name));
        }
        if !self.visible {
            self.open_count = self.open_count.saturating_add(1);
        }
        self.visible = true;
        self.keep_a_catalog_chosen(cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.catalogs.update(cx, |cats, cx| cats.save_if_dirty(cx));
        cx.notify();
    }

    pub fn choose(&mut self, key: CatalogKey, cx: &mut Context<Self>) {
        self.chosen = Some(key);
        cx.notify();
    }

    /// Chooses the catalogue `by` rows further in the list.
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let mut rows = self.catalogs.read(cx).catalog_rows();
        if rows.is_empty() {
            return;
        }
        let at = self.chosen_row(cx).map_or(0, |(at, _)| {
            at.saturating_add_signed(by).min(rows.len() - 1)
        });
        self.choose(rows.swap_remove(at).key, cx);
    }

    pub fn create_catalog(&mut self, name: &str, tier: Tier, cx: &mut Context<Self>) -> bool {
        let created = self
            .catalogs
            .update(cx, |cats, cx| cats.add_catalog(name, tier, cx));
        let done = created.is_some();
        if let Some(key) = created {
            self.choose(key, cx);
        }
        done
    }

    pub fn rename_catalog(
        &mut self,
        key: &CatalogKey,
        to: &str,
        clash: RenameClash,
        cx: &mut Context<Self>,
    ) -> bool {
        let renamed = self
            .catalogs
            .update(cx, |cats, cx| cats.rename_catalog(key, to, clash, cx));
        let done = renamed.is_some();
        if let Some(renamed) = renamed {
            let in_use = self.catalogs.read(cx).catalog_key(&renamed.name);
            self.choose(in_use.unwrap_or(renamed), cx);
        }
        done
    }

    /// Deletes a catalogue and chooses the one that takes its place in the list.
    pub fn delete_catalog(&mut self, key: &CatalogKey, cx: &mut Context<Self>) -> bool {
        let names = self.catalogs.read(cx).catalog_names();
        let at = names.iter().position(|name| *name == key.name);
        let deleted = self
            .catalogs
            .update(cx, |cats, cx| cats.remove_catalog(key, cx));
        if deleted {
            let catalogs = self.catalogs.read(cx);
            let left = catalogs.catalogs().names();
            self.chosen = at
                .and_then(|at| left.get(at.min(left.len().checked_sub(1)?)))
                .and_then(|name| catalogs.catalog_key(name));
            cx.notify();
        }
        deleted
    }

    pub fn set_fonts(
        &mut self,
        key: &CatalogKey,
        families: &[String],
        add: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.catalogs.update(cx, |cats, cx| {
            cats.set_fonts_in_catalog(key, families, add, cx)
        })
    }

    /// Copies or moves a catalogue to the other tier and chooses it there.
    pub fn transfer_catalog(
        &mut self,
        key: &CatalogKey,
        choice: &ClashChoice,
        transfer: TierTransfer,
        cx: &mut Context<Self>,
    ) {
        let landed = self.catalogs.update(cx, |cats, cx| {
            cats.transfer_catalog(key, choice, transfer, cx)
        });
        let in_use = landed.and_then(|key| self.catalogs.read(cx).catalog_key(&key.name));
        if let Some(key) = in_use {
            self.choose(key, cx);
        }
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
            if let Some(existing) = self.catalogs.read(cx).catalogs().find_no_case(trimmed)
                && !existing.fonts.is_empty()
            {
                let mut args = FluentArgs::new();
                args.set("arg1", existing.name.as_str());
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
