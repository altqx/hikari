use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyView, App, Entity, Global, Pixels, SharedString, Window};
use hikari_settings::PluginCatalogueRow;

/// Stable identifier for a page registered in the Settings window.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SettingsPageId(pub Cow<'static, str>);

impl SettingsPageId {
    pub fn new(id: impl Into<Cow<'static, str>>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

/// Active settings scope tab in the Settings window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    #[default]
    Yours,
    Project,
}

/// Searchable metadata for one section inside a registered settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsSectionMeta {
    pub id: Cow<'static, str>,
    pub title_ftl: Cow<'static, str>,
    /// Shown as given in place of the translated `title_ftl`, e.g. a plugin's own name.
    pub literal_title: Option<Cow<'static, str>>,
    pub keywords_ftl: Option<Cow<'static, str>>,
    pub project: bool,
    pub setting_ids: Vec<Cow<'static, str>>,
}

impl SettingsSectionMeta {
    pub fn title(&self, i18n: &hikari_i18n::I18n) -> String {
        match &self.literal_title {
            Some(title) => title.as_ref().to_owned(),
            None => i18n.get(self.title_ftl.as_ref()).into_owned(),
        }
    }
}

/// Descriptor for a page displayed in the Settings window sidebar and search index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsPageMeta {
    pub id: SettingsPageId,
    pub title_ftl: Cow<'static, str>,
    pub icon: Option<Cow<'static, str>>,
    pub order: u16,
    pub supports_project_tab: bool,
    pub sections: Vec<SettingsSectionMeta>,
}

/// How far below the top of its page each section of a registered page was last drawn, by
/// section id (`page.section`), so that the page list can scroll to it.
pub type SectionTops = Rc<RefCell<HashMap<Cow<'static, str>, Pixels>>>;

/// Shared state passed to each registered settings page builder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsPageState {
    pub tab: SettingsTab,
    pub project_root: Option<PathBuf>,
    pub search_query: String,
    pub focus_section: Option<String>,
    pub focus_setting: Option<String>,
    pub section_tops: SectionTops,
}

/// Registration contract implemented by L3 crates contributing a page to the Settings window.
pub trait SettingsPageRegistration: Send + Sync + 'static {
    fn meta(&self) -> SettingsPageMeta;

    fn build(&self, state: Entity<SettingsPageState>, window: &mut Window, cx: &mut App)
    -> AnyView;

    /// Whether the Project tab lists this page after its project pages, as qt-final does for
    /// Plugins while a plugin has project-settable settings.
    fn has_project_content(&self, _cx: &App) -> bool {
        false
    }

    /// Sections that change while the app runs, such as one per installed plugin; `None` keeps
    /// [`SettingsPageMeta::sections`] from [`Self::meta`].
    fn live_sections(&self, _cx: &App) -> Option<Vec<SettingsSectionMeta>> {
        None
    }

    fn plugin_rows(&self, _cx: &App) -> Vec<PluginCatalogueRow> {
        Vec::new()
    }
}

struct RegisteredPage {
    page: Arc<dyn SettingsPageRegistration>,
    insertion_order: usize,
}

type SectionBuilder = dyn Fn(&mut Window, &mut App) -> Option<AnyView>;

/// Global registry of external settings pages consumed by the Settings UI crate.
#[derive(Default)]
pub struct SettingsPageRegistry {
    entries: HashMap<SettingsPageId, RegisteredPage>,
    next_order: usize,
    sections: HashMap<&'static str, Rc<SectionBuilder>>,
}

impl Global for SettingsPageRegistry {}

impl SettingsPageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn register<P: SettingsPageRegistration>(&mut self, page: P) {
        self.register_arc(Arc::new(page));
    }

    pub fn register_arc(&mut self, page: Arc<dyn SettingsPageRegistration>) {
        let id = page.meta().id;
        let insertion_order = self.entries.get(&id).map_or_else(
            || {
                let order = self.next_order;
                self.next_order += 1;
                order
            },
            |existing| existing.insertion_order,
        );
        self.entries.insert(
            id,
            RegisteredPage {
                page,
                insertion_order,
            },
        );
    }

    /// Registers what the built-in section `id` shows under its title, for a section another crate draws.
    pub fn register_section(
        &mut self,
        id: &'static str,
        build: impl Fn(&mut Window, &mut App) -> Option<AnyView> + 'static,
    ) {
        self.sections.insert(id, Rc::new(build));
    }

    pub fn has_section(&self, id: &str) -> bool {
        self.sections.contains_key(id)
    }

    /// Builds a registered section from the global registry without holding a global borrow.
    pub fn build_section_global(id: &str, window: &mut Window, cx: &mut App) -> Option<AnyView> {
        let build = Rc::clone(cx.try_global::<Self>()?.sections.get(id)?);
        build(window, cx)
    }

    pub fn contains(&self, id: &SettingsPageId) -> bool {
        self.entries.contains_key(id)
    }

    pub fn unregister(&mut self, id: &SettingsPageId) -> bool {
        self.entries.remove(id).is_some()
    }

    pub fn get(&self, id: &SettingsPageId) -> Option<&Arc<dyn SettingsPageRegistration>> {
        self.entries.get(id).map(|entry| &entry.page)
    }

    pub fn meta(&self, id: &SettingsPageId) -> Option<SettingsPageMeta> {
        self.entries.get(id).map(|entry| entry.page.meta())
    }

    /// Returns all registered page descriptors ordered by `(order, insertion_order)`.
    /// Pages whose [`SettingsPageRegistration::has_project_content`] is true, in [`Self::list`] order.
    pub fn with_project_content(&self, cx: &App) -> Vec<SettingsPageId> {
        self.list()
            .into_iter()
            .map(|meta| meta.id)
            .filter(|id| {
                self.entries
                    .get(id)
                    .is_some_and(|entry| entry.page.has_project_content(cx))
            })
            .collect()
    }

    /// [`Self::list`] with each page's [`SettingsPageRegistration::live_sections`] in place.
    pub fn list_live(&self, cx: &App) -> Vec<SettingsPageMeta> {
        self.list()
            .into_iter()
            .map(|mut meta| {
                if let Some(sections) = self
                    .entries
                    .get(&meta.id)
                    .and_then(|entry| entry.page.live_sections(cx))
                {
                    meta.sections = sections;
                }
                meta
            })
            .collect()
    }

    pub fn plugin_rows(&self, cx: &App) -> Vec<PluginCatalogueRow> {
        self.list()
            .iter()
            .filter_map(|meta| self.entries.get(&meta.id))
            .flat_map(|entry| entry.page.plugin_rows(cx))
            .collect()
    }

    pub fn list(&self) -> Vec<SettingsPageMeta> {
        let mut items: Vec<(u16, usize, SettingsPageMeta)> = self
            .entries
            .values()
            .map(|entry| {
                let meta = entry.page.meta();
                (meta.order, entry.insertion_order, meta)
            })
            .collect();
        items.sort_by_key(|(order, insertion_order, _)| (*order, *insertion_order));
        items.into_iter().map(|(_, _, meta)| meta).collect()
    }

    pub fn build(
        &self,
        id: &SettingsPageId,
        state: Entity<SettingsPageState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        let page = self.entries.get(id)?.page.clone();
        Some(page.build(state, window, cx))
    }

    /// Builds a registered page from the global [`SettingsPageRegistry`] without holding a global borrow.
    pub fn build_global(
        id: &SettingsPageId,
        state: Entity<SettingsPageState>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        let page = cx
            .try_global::<Self>()
            .and_then(|reg| reg.entries.get(id))
            .map(|entry| Arc::clone(&entry.page))?;
        Some(page.build(state, window, cx))
    }
}

pub type SettingRowClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a feature adds to the row of its setting: a line that says what the value does now, and a
/// button beside the control.
#[derive(Clone)]
pub struct SettingRowExtra {
    pub note: SharedString,
    pub button: SharedString,
    pub on_click: SettingRowClick,
}

type SettingRowExtraFn = Rc<dyn Fn(&App) -> SettingRowExtra>;

/// The [`SettingRowExtra`] of each setting that has one.
#[derive(Clone, Default)]
pub struct SettingRowExtras(HashMap<&'static str, SettingRowExtraFn>);

impl Global for SettingRowExtras {}

/// Adds to the row of `setting` in the Settings window what `extra` gives each time it is drawn.
pub fn register_setting_row_extra(
    setting: &'static str,
    extra: impl Fn(&App) -> SettingRowExtra + 'static,
    cx: &mut App,
) {
    let extras = cx.default_global::<SettingRowExtras>();
    extras.0.insert(setting, Rc::new(extra));
}

pub fn setting_row_extra(setting: &str, cx: &App) -> Option<SettingRowExtra> {
    let extra = cx.try_global::<SettingRowExtras>()?.0.get(setting)?;
    Some(extra(cx))
}

/// A group of grammar rules that one setting turns on or off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrammarRuleGroup {
    pub setting: &'static str,
    pub title: String,
    pub description: String,
    pub rules: usize,
}

/// What the Settings window offers for spelling and grammar, supplied by the spelling UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpellingChoices {
    /// Installed dictionaries as `(symbol, display name)`.
    pub dictionaries: Vec<(String, String)>,
    /// In Settings order.
    pub grammar_groups: Vec<GrammarRuleGroup>,
    /// The version of the grammar checker.
    pub grammar_version: &'static str,
}

/// Returns the current [`SpellingChoices`].
pub type SpellingChoicesFn = dyn Fn(&App) -> SpellingChoices;

/// Installed by the spelling UI so the Settings UI can list dictionaries and rule groups.
#[derive(Clone)]
pub struct SpellingChoicesSource(pub Rc<SpellingChoicesFn>);

impl Global for SpellingChoicesSource {}

/// The spelling UI's [`SpellingChoices`], or none when it isn't installed.
pub fn spelling_choices(cx: &App) -> SpellingChoices {
    match cx.try_global::<SpellingChoicesSource>() {
        Some(source) => {
            let source = source.0.clone();
            source(cx)
        }
        None => SpellingChoices::default(),
    }
}
