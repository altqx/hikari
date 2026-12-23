use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, App, Entity, EventEmitter, Global, Pixels, SharedString, Size, Window, px,
    size,
};
use hikari_dock::window_catalog;
pub use hikari_dock::{
    DockPanelEntry, DockPanelMeta, DockPlacement, PanelCatalog, PanelId, PanelRegistry, PanelView,
    register_catalog_panels, register_panel,
};
use hikari_i18n::I18n;
use hikari_settings::WindowId;

use crate::adapters::I18nEntity;
use crate::header_tools::{hidden_tool_rows, run_hidden_tool};
use crate::menu_bar::MenuItem;
use crate::overlays::ContextMenuHandler;
use crate::shell_windows::active_shell_window;

/// Static, Fluent-keyed descriptor for an L3 panel registered with `hikari-shell` and `hikari-dock`.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelDescriptor {
    pub name: Cow<'static, str>,
    pub title_ftl: Cow<'static, str>,
    pub icon: Option<Cow<'static, str>>,
    pub preferred_placement: DockPlacement,
    pub minimum_body_hint: Size<Pixels>,
    pub closable: bool,
    pub floatable: bool,
    pub allowed_in_sidebar: bool,
    pub show_in_view_menu: bool,
    pub toggle_command: Option<Cow<'static, str>>,
}

impl PanelDescriptor {
    pub fn new(
        name: impl Into<Cow<'static, str>>,
        title_ftl: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            name: name.into(),
            title_ftl: title_ftl.into(),
            icon: None,
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(240.0), px(160.0)),
            closable: true,
            floatable: true,
            allowed_in_sidebar: true,
            show_in_view_menu: true,
            toggle_command: None,
        }
    }

    pub fn core_panel(
        name: impl Into<Cow<'static, str>>,
        title_ftl: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            allowed_in_sidebar: false,
            preferred_placement: DockPlacement::Center,
            ..Self::new(name, title_ftl)
        }
    }

    /// Returns the toggle command ID for this panel's View-menu item.
    pub fn effective_toggle_command(&self) -> Cow<'static, str> {
        if let Some(cmd) = &self.toggle_command {
            cmd.clone()
        } else {
            Cow::Owned(format!("PANEL_TOGGLE_{}", self.name.to_ascii_uppercase()))
        }
    }

    /// Resolves this descriptor into a localized [`DockPanelMeta`] for `hikari-dock`.
    pub fn to_dock_meta(&self, i18n: &I18n) -> DockPanelMeta {
        let title = SharedString::from(i18n.get(self.title_ftl.as_ref()).into_owned());
        DockPanelMeta {
            name: self.name.as_ref().to_owned(),
            title,
            icon: self
                .icon
                .as_deref()
                .map(|role| SharedString::from(role.to_owned())),
            min_size: self.minimum_body_hint,
            closable: self.closable,
            floatable: self.floatable,
            allowed_in_sidebar: self.allowed_in_sidebar,
            preferred_placement: self.preferred_placement,
        }
    }
}

/// Registration contract implemented by L3 panel crates to supply lazy [`DockPanelEntry`] builders.
pub trait PanelRegistration: Send + Sync + 'static {
    fn descriptor(&self) -> PanelDescriptor;

    /// Constructs the panel entity lazily on its first open as a [`DockPanelEntry`].
    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry;

    /// Minimum body size hint used by layout before the body view has been built (Q1043).
    fn minimum_body_hint(&self) -> Size<Pixels> {
        self.descriptor().minimum_body_hint
    }

    /// The name of the plugin that brings this panel, `None` for the app's own panels.
    fn plugin(&self) -> Option<SharedString> {
        None
    }
}

/// What [`request_panel`] asks a window's dock to do with a registered panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelAction {
    Show,
    Toggle,
    Float,
    Close,
}

pub type PanelActionHandler = Arc<dyn Fn(&str, PanelAction, &mut Window, &mut App)>;

/// The shell windows with a dock, installed by the app, that [`request_panel`] routes to.
#[derive(Clone)]
pub struct PanelHost {
    windows: BTreeMap<WindowId, AnyWindowHandle>,
    handler: PanelActionHandler,
}

impl Global for PanelHost {}

impl PanelHost {
    pub fn install(
        handler: impl Fn(&str, PanelAction, &mut Window, &mut App) + 'static,
        cx: &mut App,
    ) {
        cx.set_global(Self {
            windows: BTreeMap::new(),
            handler: Arc::new(handler),
        });
    }

    pub fn add_window(&mut self, window: WindowId, handle: AnyWindowHandle) {
        self.windows.insert(window, handle);
    }

    pub fn window(&self, window: WindowId) -> Option<AnyWindowHandle> {
        self.windows.get(&window).copied()
    }

    pub fn remove_window(&mut self, window: WindowId) {
        self.windows.remove(&window);
    }
}

/// [`request_panel_in`] the active shell window.
pub fn request_panel(name: &str, action: PanelAction, cx: &mut App) -> bool {
    request_panel_in(active_shell_window(cx), name, action, cx)
}

/// Builds `name` on first use and applies `action` in the dock of `window` on the next effect
/// cycle. Returns `false` when `window` has no dock or `name` is not a registered panel.
pub fn request_panel_in(window: WindowId, name: &str, action: PanelAction, cx: &mut App) -> bool {
    let registered = cx
        .try_global::<PanelRegistrationStore>()
        .is_some_and(|store| store.get(name).is_some());
    let Some(host) = cx.try_global::<PanelHost>() else {
        return false;
    };
    let Some(window) = host.window(window).filter(|_| registered) else {
        return false;
    };
    let handler = host.handler.clone();
    let name = name.to_owned();
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| handler(&name, action, window, cx));
    });
    true
}

/// Shows and focuses `name` in its side bar or dock group, building it on first open.
pub fn show_panel(name: &str, cx: &mut App) -> bool {
    request_panel(name, PanelAction::Show, cx)
}

/// One panel, named as qt-final names its docks.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelStatus {
    pub panel: String,
    /// The Hikari API's `panels.list` reports it.
    pub in_api: bool,
    pub title: SharedString,
    pub open: bool,
    pub floating: bool,
    pub focused: bool,
    /// The plugin that brings the panel.
    pub plugin: Option<SharedString>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutKind {
    Preset,
    Saved,
}

/// One row of View > Layout.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutStatus {
    pub kind: LayoutKind,
    /// What [`apply_layout`] takes.
    pub name: String,
    pub title: SharedString,
    pub current: bool,
    /// Why the layout can't be applied now.
    pub disabled_ftl: Option<&'static str>,
}

pub type LayoutStatusList = Rc<dyn Fn(&App) -> Vec<LayoutStatus>>;
pub type LayoutApplier = Rc<dyn Fn(LayoutKind, String, &mut App)>;
pub type PanelStatusList = Rc<dyn Fn(&mut App) -> Vec<PanelStatus>>;
pub type PanelNameResolver = Rc<dyn Fn(&str) -> Option<String>>;

/// The app's answers to the Hikari API's panel calls. Names are qt-final's dock names.
#[derive(Clone)]
pub struct PanelApi {
    pub list: PanelStatusList,
    /// Maps a qt-final dock name to the registered panel name.
    pub resolve: PanelNameResolver,
    pub layouts: LayoutStatusList,
    pub apply_layout: LayoutApplier,
}

impl Global for PanelApi {}

/// Emitted on [`PanelEventsHandle`] when a panel's open or floating state changes.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelChanged {
    pub panel: String,
}

pub struct PanelEvents;

impl EventEmitter<PanelChanged> for PanelEvents {}

/// Global entity that emits [`PanelChanged`] for the main window's panels.
#[derive(Clone)]
pub struct PanelEventsHandle(pub Entity<PanelEvents>);

impl Global for PanelEventsHandle {}

/// Every panel of the main window, the API's first and in its order; empty before the app installs [`PanelApi`].
pub fn panel_statuses(cx: &mut App) -> Vec<PanelStatus> {
    match cx.try_global::<PanelApi>().map(|api| api.list.clone()) {
        Some(list) => list(cx),
        None => Vec::new(),
    }
}

/// The presets, then the saved layouts, in menu order; empty before the app installs [`PanelApi`].
pub fn layout_statuses(cx: &App) -> Vec<LayoutStatus> {
    cx.try_global::<PanelApi>()
        .map(|api| (api.layouts)(cx))
        .unwrap_or_default()
}

/// Applies a layout from [`layout_statuses`]. Returns whether it is there and can be applied now.
pub fn apply_layout(kind: LayoutKind, name: &str, cx: &mut App) -> bool {
    let can_apply = layout_statuses(cx)
        .iter()
        .any(|layout| layout.kind == kind && layout.name == name && layout.disabled_ftl.is_none());
    if can_apply && let Some(api) = cx.try_global::<PanelApi>().cloned() {
        (api.apply_layout)(kind, name.to_owned(), cx);
    }
    can_apply
}

fn api_panel_name(name: &str, cx: &App) -> Option<String> {
    (cx.try_global::<PanelApi>()?.resolve)(name)
}

/// qt-final's `showPanel` for the Hikari API: opens `name` where the layout keeps it.
pub fn api_open_panel(name: &str, cx: &mut App) -> bool {
    api_panel_name(name, cx).is_some_and(|panel| request_panel(&panel, PanelAction::Show, cx))
}

/// qt-final's `closePanel` for the Hikari API.
pub fn api_close_panel(name: &str, cx: &mut App) -> bool {
    api_panel_name(name, cx).is_some_and(|panel| request_panel(&panel, PanelAction::Close, cx))
}

/// Focuses `name` only when it is already open, as qt-final's API does.
pub fn api_focus_panel(name: &str, cx: &mut App) -> bool {
    let Some(panel) = api_panel_name(name, cx) else {
        return false;
    };
    let open = panel_statuses(cx)
        .iter()
        .any(|status| status.panel == name && status.open);
    open && request_panel(&panel, PanelAction::Show, cx)
}

type PanelMenuRows = Rc<dyn Fn(&mut App) -> Vec<MenuItem>>;

#[derive(Default)]
struct PanelMenus {
    rows: HashMap<String, PanelMenuRows>,
    handlers: HashMap<String, ContextMenuHandler>,
}

impl Global for PanelMenus {}

/// Sets the rows `panel` puts at the top of its ⋯ menu, above the shared dock rows.
pub fn register_panel_menu(
    cx: &mut App,
    panel: &str,
    rows: impl Fn(&mut App) -> Vec<MenuItem> + 'static,
) {
    cx.default_global::<PanelMenus>()
        .rows
        .insert(panel.to_owned(), Rc::new(rows));
}

/// Gives `panel`'s menu rows that are no commands their action. `on_activate` gets the row's id
/// and arguments, and returns `false` for a row that isn't its own.
pub fn register_panel_menu_handler(
    cx: &mut App,
    panel: &str,
    on_activate: impl Fn(&str, &serde_json::Value, &mut Window, &mut App) -> bool + 'static,
) {
    cx.default_global::<PanelMenus>()
        .handlers
        .insert(panel.to_owned(), Rc::new(on_activate));
}

pub fn panel_menu_handler(panel: &str, cx: &App) -> ContextMenuHandler {
    let own = cx
        .try_global::<PanelMenus>()
        .and_then(|menus| menus.handlers.get(panel).cloned());
    let panel = panel.to_owned();
    Rc::new(move |row, args, window, cx| {
        run_hidden_tool(&panel, row, window, cx)
            || own.as_ref().is_some_and(|own| own(row, args, window, cx))
    })
}

/// The header tools of `panel` that don't fit, then its rows from [`register_panel_menu`].
pub fn panel_menu_rows(panel: &str, cx: &mut App) -> Vec<MenuItem> {
    let rows = cx
        .try_global::<PanelMenus>()
        .and_then(|menus| menus.rows.get(panel).cloned());
    let mut items = hidden_tool_rows(panel, cx);
    items.extend(rows.map(|rows| rows(cx)).unwrap_or_default());
    items
}

/// Registry of L3 [`PanelRegistration`] factories bridged directly into `hikari-dock`'s [`PanelCatalog`] and [`PanelRegistry`].
#[derive(Default)]
pub struct PanelRegistrationStore {
    entries: HashMap<String, Arc<dyn PanelRegistration>>,
    order: Vec<String>,
}

impl Global for PanelRegistrationStore {}

impl PanelRegistrationStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<P: PanelRegistration>(&mut self, panel: P) {
        self.register_arc(Arc::new(panel));
    }

    pub fn register_arc(&mut self, panel: Arc<dyn PanelRegistration>) {
        let key = panel.descriptor().name.as_ref().to_owned();
        if !self.entries.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.entries.insert(key, panel);
    }

    pub fn unregister(&mut self, name: &str) -> bool {
        if self.entries.remove(name).is_some() {
            self.order.retain(|k| k != name);
            true
        } else {
            false
        }
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn PanelRegistration>> {
        self.entries.get(name)
    }

    pub fn descriptor(&self, name: &str) -> Option<PanelDescriptor> {
        self.entries.get(name).map(|p| p.descriptor())
    }

    pub fn minimum_body_hint(&self, name: &str) -> Option<Size<Pixels>> {
        self.entries.get(name).map(|p| p.minimum_body_hint())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn list(&self) -> Vec<PanelDescriptor> {
        self.order
            .iter()
            .filter_map(|name| self.entries.get(name).map(|p| p.descriptor()))
            .collect()
    }

    /// Builds View-menu toggle items for every registered panel with `show_in_view_menu = true`.
    pub fn view_menu_items(&self) -> Vec<MenuItem> {
        self.list()
            .into_iter()
            .filter(|desc| desc.show_in_view_menu)
            .map(|desc| MenuItem::command(desc.effective_toggle_command(), desc.title_ftl))
            .collect()
    }

    /// Removes and returns a live panel body from `catalog` (used by plugin/webview unload).
    pub fn remove_from_catalog(
        &self,
        catalog: &PanelCatalog,
        name: &str,
    ) -> Option<DockPanelEntry> {
        catalog.remove(name)
    }

    /// Returns the existing live [`DockPanelEntry`] from `catalog`, or builds and caches it on first open.
    pub fn ensure_in_catalog(
        &self,
        catalog: &PanelCatalog,
        name: &str,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<DockPanelEntry> {
        if let Some(existing) = catalog.get(name) {
            return Some(existing);
        }
        let factory = self.entries.get(name)?;
        let entry = factory.build_entry(i18n, window, cx);
        catalog.insert(entry.clone());
        Some(entry)
    }

    /// Lets a dock layout build its panels by name, each in the catalog of the window it is for.
    pub fn bind_to_dock_registry(&self, i18n: &Entity<I18nEntity>, cx: &mut App) {
        for name in &self.order {
            let Some(factory) = self.entries.get(name).map(Arc::clone) else {
                continue;
            };
            let i18n = i18n.clone();
            let key = name.clone();
            register_panel(cx, name, move |_ctx, window, cx| {
                let catalog = window_catalog(window.window_handle().window_id(), cx);
                if let Some(existing) = catalog.as_ref().and_then(|catalog| catalog.get(&key)) {
                    return existing.panel_view();
                }
                let entry = factory.build_entry(&i18n, window, cx);
                let view = entry.panel_view();
                if let Some(catalog) = catalog {
                    catalog.insert(entry);
                }
                view
            });
        }
    }

    /// Gives the panels of `catalog` their titles in the current language.
    pub fn translate_titles(&self, catalog: &PanelCatalog, i18n: &I18n) {
        for desc in self.list() {
            catalog.set_title(
                &desc.name,
                SharedString::from(i18n.get(&desc.title_ftl).into_owned()),
            );
        }
    }
}
