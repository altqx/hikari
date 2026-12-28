use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, RwLock};

use gpui::{
    AnyView, App, Context, Entity, FocusHandle, Global, Pixels, SharedString, Size, Window,
    WindowId, px, size,
};
use gpui_component::Placement;
pub use gpui_component::dock::{
    BasePanel, BasePanelView, DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement,
    DockSkin, DockState, InsertTarget, NodeId, PaneTree, Panel, PanelBuildContext, PanelEvent,
    PanelId, PanelInfo, PanelRegistry, PanelState, PanelView, RootKind, TabGroup, panel_handle,
    register_panel,
};

use crate::freed_space::sizes_without;

/// qt-final's `Panel` body margin on every side, whether the panel is docked, floating or in a side bar.
pub const PANEL_BODY_MARGIN: f32 = 4.0;

#[derive(Default)]
pub(crate) struct PanelMinimums(pub(crate) HashMap<String, Size<Pixels>>);

impl Global for PanelMinimums {}

pub(crate) fn panel_least_for_body(body: Size<Pixels>) -> Size<Pixels> {
    Size {
        width: body.width + px(2.0 * PANEL_BODY_MARGIN),
        height: body.height + px(2.0 * PANEL_BODY_MARGIN + crate::header::DOCK_HEADER_HEIGHT),
    }
}

/// The dock library takes only static names, but plugins name their own panels.
fn shared_name(name: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = names.get(name) {
        return known;
    }
    let name: &'static str = Box::leak(name.into());
    names.insert(name);
    name
}

fn least_sized(handle: Arc<dyn BasePanelView>, meta: &DockPanelMeta) -> Arc<dyn BasePanelView> {
    Arc::new(least::LeastSized {
        inner: handle,
        name: shared_name(&meta.name),
        body: meta.min_size,
    })
}

mod least {
    use std::any::Any;
    use std::sync::Arc;

    use gpui::{AnyView, App, FocusHandle, Pixels, Size, WeakEntity, Window};

    use super::{
        BasePanelView, PanelId, PanelMinimums, PanelState, TabGroup, panel_least_for_body,
    };

    pub(super) struct LeastSized {
        pub(super) inner: Arc<dyn BasePanelView>,
        pub(super) name: &'static str,
        pub(super) body: Size<Pixels>,
    }

    impl BasePanelView for LeastSized {
        fn panel_name(&self, _: &App) -> &'static str {
            self.name
        }

        fn panel_id(&self, cx: &App) -> PanelId {
            self.inner.panel_id(cx)
        }

        fn closable(&self, cx: &App) -> bool {
            self.inner.closable(cx)
        }

        fn zoomable(&self, cx: &App) -> bool {
            self.inner.zoomable(cx)
        }

        fn visible(&self, cx: &App) -> bool {
            self.inner.visible(cx)
        }

        fn min_size(&self, cx: &App) -> Option<Size<Pixels>> {
            let body = cx
                .try_global::<PanelMinimums>()
                .and_then(|minimums| minimums.0.get(self.name).copied())
                .unwrap_or(self.body);
            Some(panel_least_for_body(body))
        }

        fn set_active(&self, active: bool, window: &mut Window, cx: &mut App) {
            self.inner.set_active(active, window, cx);
        }

        fn set_zoomed(&self, zoomed: bool, window: &mut Window, cx: &mut App) {
            self.inner.set_zoomed(zoomed, window, cx);
        }

        fn on_added_to(&self, group: WeakEntity<TabGroup>, window: &mut Window, cx: &mut App) {
            self.inner.on_added_to(group, window, cx);
        }

        fn on_removed(&self, window: &mut Window, cx: &mut App) {
            self.inner.on_removed(window, cx);
        }

        fn view(&self) -> AnyView {
            self.inner.view()
        }

        fn focus_handle(&self, cx: &App) -> FocusHandle {
            self.inner.focus_handle(cx)
        }

        fn dump(&self, cx: &App) -> PanelState {
            self.inner.dump(cx)
        }

        fn as_any(&self) -> &dyn Any {
            self.inner.as_any()
        }
    }
}

type RemoveFn = Arc<dyn Fn(&mut DockArea, &mut Window, &mut Context<DockArea>) + Send + Sync>;
type FocusFn = Arc<dyn Fn(&App) -> FocusHandle + Send + Sync>;

/// Static metadata describing a panel's identity and placement rules.
#[derive(Clone, Debug, PartialEq)]
pub struct DockPanelMeta {
    pub name: String,
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub tip: Option<SharedString>,
    pub min_size: Size<Pixels>,
    pub closable: bool,
    pub floatable: bool,
    pub allowed_in_sidebar: bool,
    pub preferred_placement: DockPlacement,
}

impl DockPanelMeta {
    pub fn new(name: impl Into<String>, title: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            icon: None,
            tip: None,
            min_size: size(px(240.0), px(160.0)),
            closable: true,
            floatable: true,
            allowed_in_sidebar: true,
            preferred_placement: DockPlacement::Right,
        }
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn core_panel(name: impl Into<String>, title: impl Into<SharedString>) -> Self {
        Self {
            allowed_in_sidebar: false,
            preferred_placement: DockPlacement::Center,
            ..Self::new(name, title)
        }
    }
}

/// Type-erased handle to a live panel entity so `FloatingHost`, side bars, and `PanelRegistry`
/// can move any concrete `Panel` between containers without recreating its controller.
#[derive(Clone)]
pub struct DockPanelEntry {
    meta: DockPanelMeta,
    handle: Arc<dyn BasePanelView>,
    remove_fn: RemoveFn,
    focus_fn: FocusFn,
    self_cached: bool,
}

impl DockPanelEntry {
    pub fn new<P: Panel>(meta: DockPanelMeta, entity: Entity<P>) -> Self {
        let entity_for_remove = entity.clone();
        let remove_fn: RemoveFn = Arc::new(move |area, window, cx| {
            area.remove_panel(entity_for_remove.clone(), window, cx);
        });
        let entity_for_focus = entity.clone();
        let focus_fn: FocusFn =
            Arc::new(move |cx| gpui::Focusable::focus_handle(&entity_for_focus, cx));
        let handle = least_sized(panel_handle(entity), &meta);
        Self {
            meta,
            handle,
            remove_fn,
            focus_fn,
            self_cached: false,
        }
    }

    pub fn with_self_cached(mut self, self_cached: bool) -> Self {
        self.self_cached = self_cached;
        self
    }

    pub fn self_cached(&self) -> bool {
        self.self_cached
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.meta.icon = Some(icon.into());
        self
    }

    pub fn with_title(mut self, title: impl Into<SharedString>) -> Self {
        self.meta.title = title.into();
        self
    }

    pub fn meta(&self) -> &DockPanelMeta {
        &self.meta
    }

    pub fn name(&self) -> &str {
        &self.meta.name
    }

    pub fn title(&self) -> SharedString {
        self.meta.title.clone()
    }

    pub fn icon(&self) -> Option<&SharedString> {
        self.meta.icon.as_ref()
    }

    pub fn panel_view(&self) -> Arc<dyn BasePanelView> {
        self.handle.clone()
    }

    pub fn panel_id(&self, cx: &App) -> PanelId {
        self.handle.panel_id(cx)
    }

    pub fn any_view(&self) -> AnyView {
        self.handle.view()
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        (self.focus_fn)(cx)
    }

    pub fn dump_state(&self, cx: &App) -> PanelState {
        self.handle.dump(cx)
    }

    pub fn remove_from_dock(
        &self,
        area: &mut DockArea,
        window: &mut Window,
        cx: &mut Context<DockArea>,
    ) {
        let left = sizes_without(area, self.panel_id(cx), self.name(), cx);
        (self.remove_fn)(area, window, cx);
        if let Some((split, sizes)) = left {
            area.set_split_sizes(split, sizes, window, cx);
        }
        remove_empty_docks(area, window, cx);
    }
}

fn remove_empty_docks(area: &mut DockArea, window: &mut Window, cx: &mut Context<DockArea>) {
    for placement in [
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ] {
        let empty = area
            .layout(placement)
            .is_some_and(|tree| tree.panels().next().is_none());
        if empty {
            area.remove_dock(placement, window, cx);
        }
    }
}

/// Per-window catalog of live [`DockPanelEntry`] instances keyed by stable panel name.
///
/// Reusing handles from this catalog inside `PanelRegistry` builders lets `DockArea::load`
/// swap per-tab arrangements (ADR 0020) without recreating panel controllers or dropping drafts.
#[derive(Clone, Default)]
pub struct PanelCatalog {
    entries: Arc<RwLock<HashMap<String, DockPanelEntry>>>,
}

impl PanelCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, entry: DockPanelEntry) {
        if let Ok(mut guard) = self.entries.write() {
            guard.insert(entry.meta.name.clone(), entry);
        }
    }

    pub fn set_title(&self, name: &str, title: SharedString) -> bool {
        if let Ok(mut guard) = self.entries.write()
            && let Some(entry) = guard.get_mut(name)
            && entry.meta.title != title
        {
            entry.meta.title = title;
            return true;
        }
        false
    }

    /// Sets the tooltip of the panel's tab and title.
    pub fn set_tip(&self, name: &str, tip: Option<SharedString>) {
        if let Ok(mut guard) = self.entries.write()
            && let Some(entry) = guard.get_mut(name)
        {
            entry.meta.tip = tip;
        }
    }

    pub fn remove(&self, name: &str) -> Option<DockPanelEntry> {
        self.entries
            .write()
            .ok()
            .and_then(|mut guard| guard.remove(name))
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.entries.write() {
            guard.clear();
        }
    }

    pub fn get(&self, name: &str) -> Option<DockPanelEntry> {
        self.entries
            .read()
            .ok()
            .and_then(|guard| guard.get(name).cloned())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries
            .read()
            .ok()
            .is_some_and(|guard| guard.contains_key(name))
    }

    pub fn len(&self) -> usize {
        self.entries.read().map(|guard| guard.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .entries
            .read()
            .map(|guard| guard.keys().cloned().collect())
            .unwrap_or_default();
        names.sort_unstable();
        names
    }
}

#[derive(Default)]
struct WindowPanelCatalogs {
    by_window: HashMap<WindowId, PanelCatalog>,
}

impl Global for WindowPanelCatalogs {}

/// Associates `catalog` with `window_id` so multi-window [`DockArea::load`] resolves panels to
/// their own window's catalog.
pub fn register_window_catalog(window_id: WindowId, catalog: &PanelCatalog, cx: &mut App) {
    if !cx.has_global::<WindowPanelCatalogs>() {
        cx.set_global(WindowPanelCatalogs::default());
    }
    cx.global_mut::<WindowPanelCatalogs>()
        .by_window
        .insert(window_id, catalog.clone());
}

/// Removes `window_id` from the per-window catalog registry when its window closes.
pub fn unregister_window_catalog(window_id: WindowId, cx: &mut App) {
    if cx.has_global::<WindowPanelCatalogs>() {
        cx.global_mut::<WindowPanelCatalogs>()
            .by_window
            .remove(&window_id);
    }
}

/// Returns the [`PanelCatalog`] registered for `window_id`, if that window is still live.
pub fn window_catalog(window_id: WindowId, cx: &App) -> Option<PanelCatalog> {
    cx.try_global::<WindowPanelCatalogs>()
        .and_then(|registry| registry.by_window.get(&window_id).cloned())
}

/// Registers every panel in `catalog` with `gpui-component`'s global [`PanelRegistry`] so
/// [`DockArea::load`] resolves them to their live [`DockPanelEntry`] handles.
pub fn register_catalog_panels(
    catalog: &PanelCatalog,
    fallback: impl Fn(&str, PanelBuildContext, &mut Window, &mut App) -> Option<Arc<dyn BasePanelView>>
    + Send
    + Sync
    + 'static,
    cx: &mut App,
) {
    let fallback = Arc::new(fallback);
    for name in catalog.names() {
        let catalog = catalog.clone();
        let fallback = fallback.clone();
        let key = name.clone();
        register_panel(cx, &name, move |ctx, window, cx| {
            if let Some(entry) = window_catalog(window.window_handle().window_id(), cx)
                .and_then(|per_window| per_window.get(&key))
                .or_else(|| catalog.get(&key))
            {
                return entry.panel_view();
            }
            fallback(&key, ctx, window, cx).expect("registered panel missing from catalog")
        });
    }
}

/// Returns which [`DockPlacement`] currently holds `panel_id`, if any.
pub fn find_panel_placement(area: &DockArea, panel_id: PanelId) -> Option<DockPlacement> {
    [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ]
    .into_iter()
    .find(|&placement| {
        area.layout(placement)
            .and_then(|tree| tree.find_panel_node(panel_id))
            .is_some()
    })
}

/// Places `entry` in a column immediately right of `anchor_panel` (DK2 first-placement rule),
/// falling back to [`DockPlacement::Right`] when the anchor is closed or floating.
pub fn dock_panel_right_of(
    area: &mut DockArea,
    anchor_panel: Option<PanelId>,
    entry: &DockPanelEntry,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let anchor_node = anchor_panel.and_then(|id| {
        area.layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(id))
    });
    if let Some(node) = anchor_node {
        let panel_id = entry.panel_id(cx);
        area.add_panel_view(entry.panel_view(), DockPlacement::Center, width, window, cx);
        area.split_at(node, panel_id, Placement::Right, window, cx);
    } else {
        area.add_panel_view(entry.panel_view(), DockPlacement::Right, width, window, cx);
    }
}
