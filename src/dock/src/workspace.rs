use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Axis, Bounds, Context, Div, DragMoveEvent,
    Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    SharedString, Size, Styled as _, Task, WeakFocusHandle, Window, WindowId, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::dock::{DockEvent, NodeId, PaneNode, PaneRef, PanelId};
use gpui_component::h_flex;

use crate::chrome::{DockA11yShared, DockLabels, DockPalette, create_dock_area_accessible};
use crate::drag::FloatingWindowMenuAction;
use crate::envelope::{
    DEFAULT_MAX_PANELS, ENVELOPE_SCHEMA_VERSION, RestoreOutcome, WorkspaceEnvelope,
};
use crate::error::DockError;
use crate::floating::{
    DockHome, FloatClosed, FloatingHost, FloatingKeyHandler, FloatingWindowConfig,
};
use crate::focus::{
    ESCAPE_KEEPS_FOCUS_PANELS, GRID_PANEL_NAME, mark_tab_focus, order_panel_cycle,
    panel_initial_focus, register_workspace,
};
use crate::group_header::{FloatToggler, LockedDragHandler, MenuRequester};
use crate::header::{
    DOCK_HEADER_HEIGHT, GroupHeaderLayout, MenuTrigger, PanelHeaderDescriptor, TabMeasurement,
    compute_group_header_layout,
};
use crate::panel::{
    DockArea, DockAreaState, DockPanelEntry, DockPanelMeta, DockPlacement, DockSkin, InsertTarget,
    PanelCatalog, PanelInfo, PanelMinimums, PanelState, find_panel_placement, panel_least_for_body,
    register_window_catalog, unregister_window_catalog,
};
use crate::panel_drag::{PanelDrop, drag_tracker, dropped_on_area, edge_highlight};
use crate::place::{PanelPlace, docked_rect};
use crate::pointer::report_moved_focus;
use crate::room::node_rect;
use crate::separator::{border_layer, exposed_border_layer};
use crate::sidebars::{
    GripDown, IconDrag, SideBarCallbacks, SideBarEdge, SideBarFrameState, SideBarIcon,
    SideBarStripLayout, both_side_bars_fit, compute_sidebar_strip_layout,
};

/// Lets the window system move its windows first when a screen changes.
const SCREENS_SETTLE: Duration = Duration::from_millis(250);

/// Events emitted by [`DockWorkspace`] to the host shell.
#[derive(Clone, Debug, PartialEq)]
pub enum DockWorkspaceEvent {
    MenuRequested {
        panel_name: String,
        trigger: MenuTrigger,
        anchor: Option<Point<Pixels>>,
        button: Option<Bounds<Pixels>>,
        window: Option<AnyWindowHandle>,
        in_sidebar: bool,
        can_move_left: bool,
        can_move_right: bool,
    },
    SideBarsChanged,
    /// Dragged panels were docked, maybe into a floating window.
    PanelsDropped,
    LayoutChangeRefused {
        panel_name: Option<String>,
    },
    /// The pointer entered the body of `panel_name`.
    PanelHovered {
        panel_name: String,
        /// A mouse button is held.
        pressed: bool,
    },
    /// The icon of `panel_name` was dragged off its side bar into the area between the side bars.
    DraggedOutOfSideBar {
        panel_name: String,
    },
    /// A click moved the focus.
    ClickMovedFocus {
        window: AnyWindowHandle,
    },
    PanelShown {
        panel_name: String,
    },
    /// A floating window closed with its panels, by its own close button or its menu.
    FloatingPanelsClosed,
}

/// Builds a panel that is known by name but not yet in the catalog (lazy first open).
pub type PanelBuilder = Rc<dyn Fn(&str, &mut Window, &mut App) -> Option<DockPanelEntry>>;

/// Docks a panel that has no place to go back to.
pub type DockAtFirstPlace = fn(&Entity<DockWorkspace>, &DockPanelEntry, &mut Window, &mut App);

#[derive(Clone, Copy)]
struct SidebarResize {
    edge: SideBarEdge,
    anchor_x: f32,
    start_width: f32,
}

/// High-level per-window docking coordinator combining [`DockArea`], [`FloatingHost`],
/// [`SideBarFrameState`] (ADR 0032), and DK4 layout locking.
pub struct DockWorkspace {
    dock_area: Entity<DockArea>,
    skin: Rc<DockSkin>,
    a11y: Rc<DockA11yShared>,
    catalog: PanelCatalog,
    floating_host: Entity<FloatingHost>,
    preset: String,
    saved_layout: Option<String>,
    sidebars: SideBarFrameState,
    sidebars_loaded: bool,
    pending_show_before_load: Vec<String>,
    default_arrangement: WorkspaceEnvelope,
    labels: DockLabels,
    max_panels: usize,
    panel_headers: HashMap<String, PanelHeaderDescriptor>,
    menu_window: Option<AnyWindowHandle>,
    panel_min_sizes: HashMap<String, Size<Pixels>>,
    main_window_id: WindowId,
    main_window: AnyWindowHandle,
    floating_panel_active: Option<String>,
    last_focus: HashMap<String, WeakFocusHandle>,
    hovered_panel: Option<(WindowId, String)>,
    panel_builder: Option<PanelBuilder>,
    panel_metas: HashMap<String, DockPanelMeta>,
    sidebar_resize: Option<SidebarResize>,
    exposed_border_pressed: Rc<Cell<Point<Pixels>>>,
    icon_drag: Option<IconDrag>,
    painted_size: Rc<Cell<Size<Pixels>>>,
    middle_size: Rc<Cell<Size<Pixels>>>,
    window_least: Option<Size<Pixels>>,
    center_overlay: Option<CenterOverlay>,
    beside_overlay: Option<String>,
    active_in_side_bars: Vec<String>,
    places: BTreeMap<String, PanelPlace>,
    sidebar_origins: HashMap<String, (SideBarEdge, usize)>,
    closed_floating: BTreeSet<String>,
    dock_at_first_place: Option<DockAtFirstPlace>,
}

impl EventEmitter<DockWorkspaceEvent> for DockWorkspace {}

/// A view that covers the docked panels between the side bars.
#[derive(Clone)]
pub struct CenterOverlay {
    pub view: AnyView,
    pub focus: FocusHandle,
    /// A panel at the left edge that stays in view, with the overlay beside it.
    pub beside: Option<&'static str>,
}

impl DockWorkspace {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<SharedString>,
        catalog: PanelCatalog,
        build_initial: impl FnOnce(&Entity<DockArea>, &mut Window, &mut App) -> WorkspaceEnvelope,
        sidebars: SideBarFrameState,
        config: FloatingWindowConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let main_window = window.window_handle();
        let main_window_id = main_window.window_id();
        register_window_catalog(main_window_id, &catalog, cx);
        let labels = config.labels.clone();
        let (dock_area, skin, a11y) = create_dock_area_accessible(
            id,
            Some(ENVELOPE_SCHEMA_VERSION),
            catalog.clone(),
            labels.clone(),
            window,
            cx,
        );
        let initial = build_initial(&dock_area, window, cx);
        let floating_host =
            cx.new(|_| FloatingHost::new(main_window, dock_area.clone(), catalog.clone(), config));
        let weak = cx.entity().downgrade();
        let requester: MenuRequester = Rc::new(
            move |name: String,
                  trigger: MenuTrigger,
                  anchor: Point<Pixels>,
                  button: Option<Bounds<Pixels>>,
                  window: &mut Window,
                  cx: &mut App| {
                let from = window.window_handle();
                let _ = weak.update(cx, |this, cx| {
                    this.menu_window = Some(from);
                    this.request_panel_menu_at(&name, trigger, Some(anchor), button, cx);
                    this.menu_window = None;
                });
            },
        );
        *a11y.header.menu_requester.borrow_mut() = Some(requester.clone());
        let weak = cx.entity().downgrade();
        let on_locked_drag: LockedDragHandler = Rc::new(move |panel: &str, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| {
                let _ = this.refuse_drag_if_locked(Some(panel), cx);
            });
        });
        *a11y.header.on_locked_drag.borrow_mut() = Some(on_locked_drag);
        a11y.header.rtl.set(sidebars.rtl);
        let weak = cx.entity().downgrade();
        let dock_home: DockHome = Rc::new(move |entry, window, cx| {
            if let Some(ws) = weak.upgrade() {
                Self::dock_in_place(&ws, entry, window, cx);
            }
        });
        let weak = cx.entity().downgrade();
        let float_closed: FloatClosed = Rc::new(move |panels, cx| {
            let _ = weak.update(cx, |ws, cx| {
                ws.closed_floating.extend(panels);
                cx.emit(DockWorkspaceEvent::SideBarsChanged);
                cx.emit(DockWorkspaceEvent::FloatingPanelsClosed);
                cx.notify();
            });
        });
        let weak = cx.entity().downgrade();
        let float_toggler: FloatToggler = Rc::new(move |name, cx| {
            let weak = weak.clone();
            cx.defer(move |cx| {
                let _ = main_window.update(cx, |_, window, cx| {
                    if let Some(ws) = weak.upgrade() {
                        Self::handle_header_double_click(&ws, &name, window, cx).detach();
                    }
                });
            });
        });
        *a11y.header.float_toggler.borrow_mut() = Some(float_toggler.clone());
        floating_host.update(cx, |host, _| {
            host.menu_requester = Some(requester);
            host.dock_home = Some(dock_home);
            host.float_closed = Some(float_closed);
            host.float_toggler = Some(float_toggler);
        });
        let weak = floating_host.downgrade();
        cx.observe_displays(move |_, cx| {
            let weak = weak.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(SCREENS_SETTLE).await;
                let _ = weak.update(cx, |host, cx| host.keep_on_screen(cx));
            })
            .detach();
        })
        .detach();

        // `subscribe_in` hands over the window that drew the workspace last, which can be a float.
        cx.subscribe(&dock_area, |this, _, event: &DockEvent, cx| {
            let main_window = this.main_window;
            if let DockEvent::DragDrop { item, target } = event {
                let target = PanelDrop::on(*target, main_window);
                dropped_on_area(&this.floating_host.clone(), item, target, cx);
            }
            if matches!(event, DockEvent::LayoutChanged) {
                let _ = main_window.update(cx, |_, window, cx| {
                    this.fit_middle_to_minimums(window, cx);
                });
                cx.notify();
            }
        })
        .detach();

        cx.on_release(move |this: &mut Self, cx| {
            this.floating_host
                .update(cx, |host, cx| host.close_all_without_docking(cx));
            this.catalog.clear();
            unregister_window_catalog(main_window_id, cx);
        })
        .detach();
        register_workspace(cx.weak_entity(), cx);
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.focus_a_panel_if_none(window, cx);
            }
        })
        .detach();
        cx.defer_in(window, |this, window, cx| {
            this.focus_a_panel_if_none(window, cx)
        });

        Self {
            dock_area,
            skin,
            a11y,
            catalog,
            floating_host,
            preset: initial.preset.clone(),
            saved_layout: initial.saved_layout.clone(),
            sidebars,
            sidebars_loaded: true,
            pending_show_before_load: Vec::new(),
            default_arrangement: initial,
            labels,
            max_panels: DEFAULT_MAX_PANELS,
            panel_headers: HashMap::new(),
            menu_window: None,
            panel_min_sizes: HashMap::new(),
            main_window_id,
            main_window,
            floating_panel_active: None,
            last_focus: HashMap::new(),
            hovered_panel: None,
            panel_builder: None,
            panel_metas: HashMap::new(),
            sidebar_resize: None,
            exposed_border_pressed: Rc::new(Cell::new(Point::default())),
            icon_drag: None,
            painted_size: Rc::new(Cell::new(Size::default())),
            middle_size: Rc::new(Cell::new(Size::default())),
            window_least: None,
            center_overlay: None,
            beside_overlay: None,
            active_in_side_bars: Vec::new(),
            places: BTreeMap::new(),
            sidebar_origins: HashMap::new(),
            closed_floating: BTreeSet::new(),
            dock_at_first_place: None,
        }
    }

    /// Lets side bars, `show_panel` and menus reach panels that have not been built yet.
    pub fn set_panel_builder(
        &mut self,
        builder: PanelBuilder,
        metas: impl IntoIterator<Item = DockPanelMeta>,
    ) {
        self.panel_builder = Some(builder);
        self.panel_metas = metas
            .into_iter()
            .map(|meta| (meta.name.clone(), meta))
            .collect();
    }

    /// Updates localized titles on both live catalog entries and unbuilt panel metadata.
    pub fn set_panel_titles(
        &mut self,
        titles: impl IntoIterator<Item = (String, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for (name, title) in titles {
            if self.catalog.set_title(&name, title.clone()) {
                changed = true;
            }
            if let Some(meta) = self.panel_metas.get_mut(&name)
                && meta.title != title
            {
                meta.title = title;
                changed = true;
            }
        }
        if changed {
            self.dock_area.update(cx, |_, cx| cx.notify());
            self.floating_host.update(cx, |_, cx| cx.notify());
            cx.notify();
        }
    }

    /// Shows `count` on the panel's side bar icon; 0 takes it off.
    pub fn set_badge(&mut self, panel_name: &str, count: usize, cx: &mut Context<Self>) {
        let mut badges = self.a11y.header.badges.borrow_mut();
        let before = if count == 0 {
            badges.remove(panel_name)
        } else {
            badges.insert(panel_name.to_owned(), count)
        };
        if before.unwrap_or(0) != count {
            cx.notify();
        }
    }

    pub fn panel_meta(&self, panel_name: &str) -> Option<DockPanelMeta> {
        self.catalog
            .get(panel_name)
            .map(|entry| entry.meta().clone())
            .or_else(|| self.panel_metas.get(panel_name).cloned())
    }

    pub fn known_panel_names(&self) -> Vec<String> {
        let mut names = self.catalog.names();
        for name in self.panel_metas.keys() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    }

    /// Returns the live entry for `panel_name`, building it through the panel builder on first use.
    pub fn ensure_entry(
        &self,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<DockPanelEntry, DockError> {
        if let Some(entry) = self.catalog.get(panel_name) {
            return Ok(entry);
        }
        let entry = self
            .panel_builder
            .clone()
            .and_then(|build| build(panel_name, window, cx))
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        self.catalog.insert(entry.clone());
        Ok(entry)
    }

    fn ensure_sidebar_actives(&self, window: &mut Window, cx: &mut App) {
        for edge in [SideBarEdge::Left, SideBarEdge::Right] {
            let slot = self.sidebars.slot(edge);
            if slot.open
                && let Some(active) = slot.active.clone()
            {
                let _ = self.ensure_entry(&active, window, cx);
            }
        }
    }

    /// Tells side bar panels when they appear and disappear, as a tab group does for its panels.
    fn sync_active_in_side_bars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active: Vec<String> = [SideBarEdge::Left, SideBarEdge::Right]
            .into_iter()
            .map(|edge| self.sidebars.slot(edge))
            .filter(|slot| slot.open)
            .filter_map(|slot| slot.active.clone())
            .collect();
        if active == self.active_in_side_bars {
            return;
        }
        let before = std::mem::replace(&mut self.active_in_side_bars, active);
        let now = &self.active_in_side_bars;
        let hidden = before
            .iter()
            .filter(|name| !now.contains(name) && !self.is_panel_shown(name, cx))
            .map(|name| (name, false));
        let shown = now
            .iter()
            .filter(|name| !before.contains(name))
            .map(|name| (name, true));
        let changes: Vec<_> = hidden
            .chain(shown)
            .filter_map(|(name, active)| Some((self.catalog.get(name)?.panel_view(), active)))
            .collect();
        window.defer(cx, move |window, cx| {
            for (panel, active) in changes {
                panel.set_active(active, window, cx);
            }
        });
    }

    /// Covers the docked panels with `overlay` or uncovers them. Keyboard focus inside an overlay
    /// that goes away moves to a panel.
    pub fn set_center_overlay(
        &mut self,
        overlay: Option<CenterOverlay>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removed = std::mem::replace(&mut self.center_overlay, overlay);
        self.beside_overlay = None;
        self.hovered_panel = None;
        if self.center_overlay.is_none() {
            self.measure_middle_again();
            if removed.is_some_and(|old| old.focus.contains_focused(window, cx)) {
                window.blur(cx);
                if window.is_window_active() {
                    self.focus_a_panel_if_none(window, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn dock_area(&self) -> &Entity<DockArea> {
        &self.dock_area
    }

    pub fn skin(&self) -> &Rc<DockSkin> {
        &self.skin
    }

    pub fn catalog(&self) -> &PanelCatalog {
        &self.catalog
    }

    pub fn floating_host(&self) -> &Entity<FloatingHost> {
        &self.floating_host
    }

    pub fn sidebars(&self) -> &SideBarFrameState {
        &self.sidebars
    }

    pub fn sidebars_mut(&mut self) -> &mut SideBarFrameState {
        &mut self.sidebars
    }

    /// Replaces both side bars (toggle, swap, reset) and tells subscribers to persist them.
    pub fn set_sidebars(&mut self, state: SideBarFrameState, cx: &mut Context<Self>) {
        self.sidebars = state;
        self.measure_middle_again();
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
        cx.notify();
    }

    /// Returns `(index, count)` of `panel_name` inside its dock tab group.
    pub fn tab_position(&self, panel_name: &str, cx: &App) -> Option<(usize, usize)> {
        let state = self.dock_area.read(cx).dump(cx);
        let (names, _) = find_group_in_area(&state, panel_name)?;
        let index = names.iter().position(|name| name == panel_name)?;
        Some((index, names.len()))
    }

    /// Moves `panel_name` `step` places along its tab group, refusing while locked.
    pub fn move_tab(
        &mut self,
        panel_name: &str,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        self.refuse_drag_if_locked(Some(panel_name), cx)?;
        let (index, count) = self
            .tab_position(panel_name, cx)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        let Some(target) = index.checked_add_signed(step).filter(|t| *t < count) else {
            return Ok(());
        };
        let entry = self.ensure_entry(panel_name, window, cx)?;
        let panel_id = entry.panel_id(cx);
        let Some(placement) = find_panel_placement(self.dock_area.read(cx), panel_id) else {
            return Ok(());
        };
        let Some(node) = self
            .dock_area
            .read(cx)
            .layout(placement)
            .and_then(|tree| tree.find_panel_node(panel_id))
        else {
            return Ok(());
        };
        self.dock_area.update(cx, |area, cx| {
            area.move_panel(
                panel_id,
                InsertTarget::Tabs {
                    node,
                    ix: Some(target),
                    activate: true,
                },
                window,
                cx,
            );
        });
        cx.notify();
        Ok(())
    }

    pub fn is_sidebars_loaded(&self) -> bool {
        self.sidebars_loaded
    }

    /// Marks side bars as not yet loaded so `show_panel` requests are queued until [`Self::load_sidebars`].
    pub fn defer_sidebars_load(&mut self, cx: &mut Context<Self>) {
        self.sidebars_loaded = false;
        self.pending_show_before_load.clear();
        cx.notify();
    }

    /// Installs the persisted or default side-bar state and replays any panels requested before load.
    pub fn load_sidebars(
        &mut self,
        state: SideBarFrameState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebars = state;
        self.sidebars_loaded = true;
        let pending = std::mem::take(&mut self.pending_show_before_load);
        for panel_name in pending {
            let _ = self.show_panel(&panel_name, window, cx);
        }
        cx.notify();
    }

    /// Serializes the current side-bar state to JSON.
    pub fn save_sidebars_json(&self) -> Result<String, DockError> {
        self.sidebars.to_json()
    }

    /// Restores side bars from a persisted JSON snapshot (replaying any deferred panel reveals).
    pub fn restore_sidebars_json(
        &mut self,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let state = SideBarFrameState::from_json(raw)?;
        self.load_sidebars(state, window, cx);
        Ok(())
    }

    /// Computes the live strip layout (icons, active panel toolbar slot, menu button) for `edge`.
    pub fn sidebar_strip_layout(
        &self,
        edge: SideBarEdge,
        available_width: f32,
    ) -> SideBarStripLayout {
        let slot = self.sidebars.slot(edge);
        let active_toolbar = slot
            .active
            .as_deref()
            .and_then(|name| self.panel_headers.get(name))
            .and_then(|desc| desc.toolbar.as_ref());
        compute_sidebar_strip_layout(&slot.panels, active_toolbar, available_width)
    }

    /// Returns whether `panel_name` is currently visible in a side bar, floating window, or dock area.
    pub fn is_panel_shown(&self, panel_name: &str, cx: &App) -> bool {
        if self.sidebars_loaded && self.sidebars.contains_panel(panel_name).is_some() {
            return self.sidebars.is_panel_shown(panel_name);
        }
        if self.floating_host.read(cx).is_floating(panel_name) {
            return true;
        }
        self.catalog.get(panel_name).is_some_and(|entry| {
            find_panel_placement(self.dock_area.read(cx), entry.panel_id(cx)).is_some()
        })
    }

    pub fn set_max_panels(&mut self, max_panels: usize) {
        self.max_panels = max_panels;
    }

    pub fn set_labels(&mut self, labels: DockLabels, cx: &mut Context<Self>) {
        self.labels = labels.clone();
        *self.a11y.labels.borrow_mut() = labels.clone();
        self.floating_host
            .update(cx, |host, cx| host.set_labels(labels, cx));
        cx.notify();
    }

    /// Marks which panel's header options menu is currently expanded for screen readers.
    pub fn set_open_menu_panel(&mut self, panel: Option<String>, cx: &mut Context<Self>) {
        self.floating_host.update(cx, |host, cx| {
            host.open_menu = panel.clone();
            host.open_window_menu = None;
            cx.notify();
        });
        *self.a11y.open_menu_panel.borrow_mut() = panel;
        self.dock_area.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn open_menu_panel(&self) -> Option<String> {
        self.a11y.open_menu_panel.borrow().clone()
    }

    /// Names a docked panel's `Pane` node for screen readers instead of its title.
    pub fn set_pane_name(
        &mut self,
        panel_name: impl Into<String>,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.a11y
            .pane_names
            .borrow_mut()
            .insert(panel_name.into(), name.into());
        self.dock_area.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Sets an accessible description on a docked panel's `Pane` node (e.g. `"Editing: episode.ass"`).
    pub fn set_panel_description(
        &mut self,
        panel_name: impl Into<String>,
        description: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.a11y
            .panel_descriptions
            .borrow_mut()
            .insert(panel_name.into(), description.into());
        self.dock_area.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn clear_panel_description(&mut self, panel_name: &str, cx: &mut Context<Self>) {
        if self
            .a11y
            .panel_descriptions
            .borrow_mut()
            .remove(panel_name)
            .is_some()
        {
            self.dock_area.update(cx, |_, cx| cx.notify());
            cx.notify();
        }
    }

    pub fn labels(&self) -> &DockLabels {
        &self.labels
    }

    pub fn set_rtl(&mut self, rtl: bool, cx: &mut Context<Self>) {
        self.sidebars.rtl = rtl;
        self.a11y.header.rtl.set(rtl);
        self.dock_area.update(cx, |_, cx| cx.notify());
        self.floating_host
            .update(cx, |host, cx| host.set_rtl(rtl, cx));
        cx.notify();
    }

    pub fn is_rtl(&self) -> bool {
        self.sidebars.rtl
    }

    pub fn is_locked(&self, cx: &App) -> bool {
        self.dock_area.read(cx).is_locked()
    }

    /// Toggles DK4 layout lock, refusing to lock while any floating panel window is open.
    pub fn set_locked(
        &mut self,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        if locked {
            let floating = self.floating_host.read(cx).floating_count();
            if floating > 0 {
                return Err(DockError::FloatingPanelsOpen(floating));
            }
        }
        self.dock_area
            .update(cx, |area, cx| area.set_locked(locked, window, cx));
        cx.notify();
        Ok(())
    }

    pub fn capture_envelope(ws: &Entity<Self>, cx: &mut App) -> WorkspaceEnvelope {
        let (preset, saved_layout, dock_area, floating_host, places, closed_floating) = {
            let state = ws.read(cx);
            (
                state.preset.clone(),
                state.saved_layout.clone(),
                state.dock_area.clone(),
                state.floating_host.clone(),
                state.places.clone(),
                state.closed_floating.clone(),
            )
        };
        let locked = dock_area.read(cx).is_locked();
        let dock = dock_area.read(cx).dump(cx);
        let floating_windows = FloatingHost::dump_floating(&floating_host, cx);
        WorkspaceEnvelope {
            version: ENVELOPE_SCHEMA_VERSION,
            preset,
            saved_layout,
            locked,
            dock,
            floating: Vec::new(),
            floating_windows,
            places,
            float_bounds: floating_host.read(cx).past_bounds(),
            closed_floating,
        }
    }

    pub fn save_layout_json(ws: &Entity<Self>, cx: &mut App) -> Result<String, DockError> {
        Self::capture_envelope(ws, cx).to_json()
    }

    /// Validates `raw` and restores it in place; when `fallback_on_reject` is false, a rejected
    /// layout leaves the live arrangement untouched.
    pub fn restore_layout_json(
        &mut self,
        raw: &str,
        fallback_on_reject: bool,
        available: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<RestoreOutcome, DockError>> {
        let outcome = WorkspaceEnvelope::parse_and_validate(raw, self.max_panels);
        let target = match &outcome {
            RestoreOutcome::Restored(env) => (**env).clone(),
            RestoreOutcome::Rejected { .. } if fallback_on_reject => {
                self.default_arrangement.clone()
            }
            RestoreOutcome::Rejected { .. } => return Task::ready(Ok(outcome)),
        };

        let load_res = self.dock_area.update(cx, |area, cx| {
            let was_locked = area.is_locked();
            area.set_locked(false, window, cx);
            let res = area.load(target.dock.clone(), window, cx);
            let next_locked = if res.is_ok() {
                target.locked
            } else {
                was_locked
            };
            area.set_locked(next_locked, window, cx);
            res
        });
        if let Err(err) = load_res {
            return Task::ready(Err(DockError::Engine(err.to_string())));
        }

        self.places.clone_from(&target.places);
        self.closed_floating.clone_from(&target.closed_floating);
        self.preset.clone_from(&target.preset);
        self.saved_layout.clone_from(&target.saved_layout);
        self.measure_middle_again();
        self.refresh_constraints(window, cx);
        let floating = target.resolved_floating_windows();
        for panel in floating.iter().flat_map(|window| &window.panels) {
            let _ = self.ensure_entry(&panel.panel_name, window, cx);
        }
        let restore_floating =
            FloatingHost::restore_floating(self.floating_host.clone(), floating, available, cx);
        self.floating_host.update(cx, |host, _| {
            host.set_past_bounds(target.float_bounds);
        });
        cx.notify();
        cx.spawn(async move |_, _| {
            restore_floating.await?;
            Ok(outcome)
        })
    }

    pub fn tear_out_panel(
        ws: &Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        Self::tear_out_group(ws, &[panel_name.to_owned()], 0, window, cx)
    }

    pub(crate) fn tear_out_group(
        ws: &Entity<Self>,
        panel_names: &[String],
        shown: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        let host = ws.read(cx).floating_host.clone();
        let movable = !ws.read(cx).is_locked(cx)
            && panel_names.iter().all(|name| ws.read(cx).floatable(name));
        for name in panel_names.iter().filter(|_| movable) {
            let from_sidebar = ws.update(cx, |ws, cx| {
                ws.closed_floating.remove(name);
                ws.take_from_sidebar(name, cx)
            });
            let entry = ws.read(cx).catalog.get(name);
            if let Some(entry) = entry.filter(|_| from_sidebar) {
                Self::dock_in_place(ws, &entry, window, cx);
            }
            ws.update(cx, |ws, cx| {
                ws.remember_place(name, cx);
                ws.float_over_place(name, window, cx);
            });
        }
        FloatingHost::tear_out_group(host, panel_names, shown, window, cx)
    }

    pub(crate) fn floatable(&self, panel_name: &str) -> bool {
        self.panel_meta(panel_name)
            .is_some_and(|meta| meta.floatable)
    }

    pub(crate) fn forget_side_bar_slots(&mut self, panel_names: &[String]) {
        for name in panel_names {
            self.sidebar_origins.remove(name);
        }
    }

    /// Sets where a panel docks when nothing it was next to is docked any more.
    pub fn set_dock_at_first_place(&mut self, dock: DockAtFirstPlace) {
        self.dock_at_first_place = Some(dock);
    }

    /// Closes the floating windows and forgets where panels were, for a layout that replaces the
    /// one they were in.
    pub fn clear_floats_and_places(&mut self, cx: &mut Context<Self>) {
        self.places.clear();
        self.closed_floating.clear();
        self.floating_host.update(cx, |host, cx| {
            host.close_all_without_docking(cx);
            host.set_past_bounds(BTreeMap::new());
        });
    }

    /// Whether a closed panel goes back to where it was docked when it is shown again.
    pub fn remembers_place(&self, panel_name: &str) -> bool {
        self.places.contains_key(panel_name)
    }

    fn remember_place(&mut self, panel_name: &str, cx: &App) {
        let docked = self.dock_area.read(cx).dump(cx);
        if let Some(place) = PanelPlace::of(&docked, panel_name) {
            let absent = self
                .places
                .iter()
                .filter(|(name, _)| PanelPlace::of(&docked, name).is_none())
                .map(|(_, place)| place);
            let place = place.beside_absent(panel_name, absent);
            self.places.insert(panel_name.to_owned(), place);
        }
    }

    /// A panel that never floated opens over its docked place, at the size of its body.
    fn float_over_place(&mut self, panel_name: &str, window: &Window, cx: &mut Context<Self>) {
        let area = self.dock_area.read(cx);
        let Some(docked) = docked_rect(&area.dump(cx), middle_bounds(area), panel_name) else {
            return;
        };
        let header = Size {
            width: px(0.0),
            height: px(DOCK_HEADER_HEIGHT),
        };
        let over = Bounds::new(window.bounds().origin + docked.origin, docked.size - header);
        self.floating_host
            .update(cx, |host, _| host.float_first_at(panel_name, over));
    }

    fn take_from_sidebar(&mut self, panel_name: &str, cx: &mut Context<Self>) -> bool {
        let Some(edge) = self.sidebars.contains_panel(panel_name) else {
            return false;
        };
        let panels = &self.sidebars.slot(edge).panels;
        let index = panels.iter().position(|p| p == panel_name).unwrap_or(0);
        self.sidebar_origins
            .insert(panel_name.to_owned(), (edge, index));
        self.sidebars.remove_panel(panel_name);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
        cx.notify();
        true
    }

    fn return_to_sidebar(
        &mut self,
        panel_name: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((edge, index)) = self.sidebar_origins.remove(panel_name) else {
            return false;
        };
        self.floating_host.update(cx, |host, cx| {
            host.close_panel_without_docking(panel_name, cx)
        });
        let both_fit = self.both_side_bars_fit(window, cx);
        self.sidebars.insert_panel(panel_name, edge, index);
        self.sidebars.keep_one_unless_both_fit(edge, both_fit);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
        cx.notify();
        true
    }

    /// Docks a closed or floating panel where it was, else at its first place.
    pub fn dock_in_place(
        ws: &Entity<Self>,
        entry: &DockPanelEntry,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (area, catalog, place, first) = {
            let ws = ws.read(cx);
            (
                ws.dock_area.clone(),
                ws.catalog.clone(),
                ws.places.get(entry.name()).cloned(),
                ws.dock_at_first_place,
            )
        };
        let restored = place.is_some_and(|place| {
            area.update(cx, |area, cx| {
                place.restore(area, entry, &catalog, window, cx)
            })
        });
        if restored {
            return;
        }
        match first {
            Some(dock) => dock(ws, entry, window, cx),
            None => area.update(cx, |area, cx| {
                let placement = entry.meta().preferred_placement;
                area.add_panel_view(entry.panel_view(), placement, None, window, cx);
            }),
        }
    }

    /// Floats `panel_name` again if it was floating when it was closed.
    pub fn reopen_floating(
        ws: &Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let floated = ws.update(cx, |ws, _| ws.closed_floating.remove(panel_name));
        if !floated || ws.read(cx).is_locked(cx) {
            return false;
        }
        Self::tear_out_panel(ws, panel_name, window, cx).detach();
        true
    }

    pub fn dock_back_panel(
        ws: &Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), DockError> {
        let host = ws.read(cx).floating_host.clone();
        host.update(cx, |host, cx| {
            host.dock_back_in_window(panel_name, window, cx)
        })
    }

    pub fn move_panel_to_sidebar(
        &mut self,
        panel_name: &str,
        edge: SideBarEdge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let both_fit = self.both_side_bars_fit(window, cx);
        self.remember_place(panel_name, cx);
        self.sidebar_origins.remove(panel_name);
        let result = self.sidebars.move_panel_to_sidebar(
            panel_name,
            edge,
            &self.catalog,
            &self.dock_area,
            window,
            cx,
        );
        if result.is_ok() {
            self.sidebars.keep_one_unless_both_fit(edge, both_fit);
            cx.notify();
        }
        result
    }

    fn drop_icon(&mut self, panel_name: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let at = window.mouse_position();
        let area = self.dock_area.read(cx);
        if area.is_locked() {
            return;
        }
        let over_area = area.bounds().contains(&at);
        let Some((edge, index)) = self.sidebars.drop_target(at, &self.a11y.header) else {
            if over_area {
                cx.emit(DockWorkspaceEvent::DraggedOutOfSideBar {
                    panel_name: panel_name.to_owned(),
                });
            }
            return;
        };
        let panels = &self.sidebars.slot(edge).panels;
        let passed = panels.iter().take(index).any(|p| p == panel_name);
        self.sidebars
            .insert_panel(panel_name, edge, index - usize::from(passed));
        let _ = self.ensure_entry(panel_name, window, cx);
        self.focus_panel(panel_name, window, cx);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
    }

    pub fn move_panel_to_dock(
        &mut self,
        panel_name: &str,
        placement: DockPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let result = self.sidebars.move_panel_to_dock(
            panel_name,
            placement,
            &self.catalog,
            &self.dock_area,
            window,
            cx,
        );
        if result.is_ok() {
            cx.notify();
        }
        result
    }

    pub fn set_panel_header(
        &mut self,
        panel_name: impl Into<String>,
        descriptor: PanelHeaderDescriptor,
        cx: &mut Context<Self>,
    ) {
        let panel_name = panel_name.into();
        self.a11y
            .header
            .descriptors
            .borrow_mut()
            .insert(panel_name.clone(), descriptor.clone());
        self.floating_host.update(cx, |host, cx| {
            host.panel_headers
                .insert(panel_name.clone(), descriptor.clone());
            cx.notify();
        });
        self.panel_headers.insert(panel_name, descriptor);
        cx.notify();
    }

    /// Replaces the title a panel's tab, header and floating window show, until the next locale
    /// change puts back the registered title.
    pub fn set_panel_title(
        &mut self,
        panel_name: &str,
        title: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.catalog.set_title(panel_name, title.into());
        self.floating_host.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn panel_header(&self, panel_name: &str) -> PanelHeaderDescriptor {
        self.panel_headers
            .get(panel_name)
            .cloned()
            .unwrap_or_default()
    }

    /// Computes the live header layout for the dock group holding `panel_name` at `available_width`.
    pub fn group_header_layout(
        &self,
        panel_name: &str,
        available_width: f32,
        cx: &App,
    ) -> Option<GroupHeaderLayout> {
        self.group_header_layout_with_measure(
            panel_name,
            available_width,
            |title| title.chars().count() as f32 * 7.5,
            cx,
        )
    }

    pub fn group_header_layout_with_measure(
        &self,
        panel_name: &str,
        available_width: f32,
        measure_label: impl Fn(&str) -> f32,
        cx: &App,
    ) -> Option<GroupHeaderLayout> {
        let state = self.dock_area.read(cx).dump(cx);
        let (group_names, active_index) = find_group_in_area(&state, panel_name)?;
        let tabs: Vec<TabMeasurement> = group_names
            .iter()
            .map(|name| {
                let entry = self.catalog.get(name);
                let title = entry
                    .as_ref()
                    .map(|e| e.title())
                    .unwrap_or_else(|| name.clone().into());
                let width = measure_label(title.as_ref());
                let mut tab = TabMeasurement::new(name.clone(), title, width);
                if let Some(icon) = entry.as_ref().and_then(|e| e.icon().cloned()) {
                    tab = tab.with_icon(icon);
                }
                tab
            })
            .collect();
        let active_name = group_names
            .get(active_index)
            .map(String::as_str)
            .unwrap_or(panel_name);
        let descriptor = self.panel_header(active_name);
        Some(compute_group_header_layout(
            &tabs,
            active_index,
            &descriptor,
            available_width,
        ))
    }

    /// Requests the panel options menu for `panel_name` and marks it open for accessibility.
    pub fn request_panel_menu(
        &mut self,
        panel_name: &str,
        trigger: MenuTrigger,
        cx: &mut Context<Self>,
    ) {
        self.request_panel_menu_at(panel_name, trigger, None, None, cx);
    }

    pub fn request_panel_menu_at(
        &mut self,
        panel_name: &str,
        trigger: MenuTrigger,
        anchor: Option<Point<Pixels>>,
        button: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let (in_sidebar, can_move_left, can_move_right) = self
            .sidebars
            .panel_move_capabilities(panel_name)
            .map(|(_, left, right)| (true, left, right))
            .unwrap_or((false, false, false));
        if trigger == MenuTrigger::FloatingWindowMenu {
            let win_id = self.menu_window.map(|w| w.window_id());
            self.floating_host.update(cx, |host, cx| {
                host.open_menu = None;
                host.open_window_menu = win_id;
                cx.notify();
            });
            *self.a11y.open_menu_panel.borrow_mut() = None;
            self.dock_area.update(cx, |_, cx| cx.notify());
            cx.notify();
        } else {
            self.set_open_menu_panel(Some(panel_name.to_string()), cx);
        }
        cx.emit(DockWorkspaceEvent::MenuRequested {
            panel_name: panel_name.to_string(),
            trigger,
            anchor,
            button,
            window: self.menu_window,
            in_sidebar,
            can_move_left,
            can_move_right,
        });
    }

    pub fn close_panel_menu(&mut self, cx: &mut Context<Self>) {
        self.set_open_menu_panel(None, cx);
    }

    /// Refuses structural drag changes while the layout is locked and emits `LayoutChangeRefused`.
    pub fn refuse_drag_if_locked(
        &mut self,
        panel_name: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        if self.is_locked(cx) {
            cx.emit(DockWorkspaceEvent::LayoutChangeRefused {
                panel_name: panel_name.map(str::to_string),
            });
            return Err(DockError::LayoutLocked);
        }
        Ok(())
    }

    /// The panel menu's Float or Dock: a panel floated from a side bar goes back into it.
    pub fn toggle_floating(
        ws: &Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<bool, DockError>> {
        let returned = !ws.read(cx).is_locked(cx)
            && ws.read(cx).floating_host.read(cx).floats_alone(panel_name)
            && ws.update(cx, |ws, cx| ws.return_to_sidebar(panel_name, window, cx));
        if returned {
            Self::focus_on_next_frame(ws, panel_name, window);
            return Task::ready(Ok(false));
        }
        Self::handle_header_double_click(ws, panel_name, window, cx)
    }

    /// Floats `panel_name`, docks it back where it was docked if it floats alone, or gives it a
    /// floating window of its own if it shares one. Refuses while the layout is locked.
    pub fn handle_header_double_click(
        ws: &Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<bool, DockError>> {
        let refused = ws.update(cx, |ws, cx| {
            ws.refuse_drag_if_locked(Some(panel_name), cx).err()
        });
        if let Some(err) = refused {
            return Task::ready(Err(err));
        }
        let host = ws.read(cx).floating_host.clone();
        if host.read(cx).floats_alone(panel_name) {
            let docked = Self::dock_back_panel(ws, panel_name, window, cx);
            if docked.is_ok() {
                Self::focus_on_next_frame(ws, panel_name, window);
            }
            return Task::ready(docked.map(|()| false));
        }
        let floating = if host.read(cx).is_floating(panel_name) {
            FloatingHost::detach(&host, panel_name, cx)
        } else {
            Self::tear_out_panel(ws, panel_name, window, cx)
        };
        let main_window = window.window_handle();
        let (ws, name) = (ws.downgrade(), panel_name.to_owned());
        cx.spawn(async move |cx| {
            floating.await?;
            let _ = main_window.update(cx, |_, window, cx| {
                ws.update(cx, |ws, cx| ws.focus_panel(&name, window, cx))
            });
            Ok(true)
        })
    }

    pub(crate) fn focus_on_next_frame(ws: &Entity<Self>, panel_name: &str, window: &Window) {
        let (ws, name) = (ws.downgrade(), panel_name.to_owned());
        window.on_next_frame(move |window, cx| {
            let _ = ws.update(cx, |ws, cx| ws.focus_panel(&name, window, cx));
        });
    }

    pub fn set_panel_min_size(
        &mut self,
        panel_name: impl Into<String>,
        min_size: Option<Size<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = panel_name.into();
        match min_size {
            Some(size) if f32::from(size.width) > 0.0 || f32::from(size.height) > 0.0 => {
                self.panel_min_sizes.insert(name.clone(), size);
                cx.default_global::<PanelMinimums>().0.insert(name, size);
            }
            _ => {
                self.panel_min_sizes.remove(&name);
                cx.default_global::<PanelMinimums>().0.remove(&name);
            }
        }
        self.refresh_constraints(window, cx);
        self.fit_middle_to_minimums(window, cx);
        self.dock_area.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn panel_min_size(&self, panel_name: &str) -> Option<Size<Pixels>> {
        self.panel_min_sizes.get(panel_name).copied()
    }

    /// Minimum extent required by panels currently docked in `placement` (including header height
    /// for bottom docks).
    pub fn dock_min_extent(&self, placement: DockPlacement, cx: &App) -> Pixels {
        let area = self.dock_area.read(cx);
        let docked = |name: &str| {
            let id = self.catalog.get(name)?.panel_id(cx);
            find_panel_placement(area, id).filter(|&at| at == placement)
        };
        self.panel_min_sizes
            .iter()
            .filter_map(|(name, least)| match docked(name)? {
                DockPlacement::Left | DockPlacement::Right => Some(least.width),
                DockPlacement::Bottom => Some(least.height + px(DOCK_HEADER_HEIGHT)),
                DockPlacement::Center => None,
            })
            .fold(px(0.0), Pixels::max)
    }

    /// Current live extent of `placement` from `DockArea`.
    pub fn dock_extent(&self, placement: DockPlacement, cx: &App) -> Option<Pixels> {
        let state = self.dock_area.read(cx).dump(cx);
        match placement {
            DockPlacement::Left => state.left_dock.map(|d| d.size()),
            DockPlacement::Right => state.right_dock.map(|d| d.size()),
            DockPlacement::Bottom => state.bottom_dock.map(|d| d.size()),
            DockPlacement::Center => None,
        }
    }

    /// Resizes `placement` to `requested`, clamping at [`Self::dock_min_extent`] (allowed even
    /// while the layout is locked).
    pub fn resize_dock_clamped(
        &mut self,
        placement: DockPlacement,
        requested: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pixels {
        let min_extent = self.dock_min_extent(placement, cx);
        let clamped = px(f32::from(requested).max(f32::from(min_extent)));
        self.dock_area.update(cx, |area, cx| {
            area.set_dock_size(placement, clamped, window, cx)
        });
        cx.notify();
        clamped
    }

    /// Re-applies minimum panel size constraints across all edge docks (e.g. after layout restore).
    pub fn refresh_constraints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for placement in [
            DockPlacement::Left,
            DockPlacement::Right,
            DockPlacement::Bottom,
        ] {
            let min_extent = self.dock_min_extent(placement, cx);
            if f32::from(min_extent) <= 0.0 {
                continue;
            }
            if let Some(current) = self.dock_extent(placement, cx)
                && f32::from(current) < f32::from(min_extent)
            {
                self.dock_area.update(cx, |area, cx| {
                    area.set_dock_size(placement, min_extent, window, cx)
                });
            }
        }
    }

    /// Shows and focuses `panel_name` in its owning side bar (without opening it in the middle
    /// dock) or in `DockArea` if it is not a side-bar panel. Queues the request if side bars have
    /// not finished loading yet.
    pub fn show_panel(
        &mut self,
        panel_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let entry = self.ensure_entry(panel_name, window, cx)?;
        if !self.sidebars_loaded {
            if !self
                .pending_show_before_load
                .iter()
                .any(|p| p == panel_name)
            {
                self.pending_show_before_load.push(panel_name.to_string());
            }
            return Ok(());
        }
        cx.emit(DockWorkspaceEvent::PanelShown {
            panel_name: panel_name.to_string(),
        });
        let both_fit = self.both_side_bars_fit(window, cx);
        if self.sidebars.show_panel(panel_name, both_fit).is_some() {
            self.focus_panel(panel_name, window, cx);
            return Ok(());
        }
        if self.floating_host.read(cx).is_floating(panel_name) {
            self.floating_host
                .update(cx, |host, cx| host.select_panel(panel_name, cx));
            self.focus_panel(panel_name, window, cx);
            return Ok(());
        }
        let panel_id = entry.panel_id(cx);
        if find_panel_placement(self.dock_area.read(cx), panel_id).is_some() {
            self.dock_area
                .update(cx, |area, cx| area.select_panel(panel_id, window, cx));
        } else {
            let placement = entry.meta().preferred_placement;
            self.dock_area.update(cx, |area, cx| {
                area.add_panel_view(entry.panel_view(), placement, None, window, cx);
            });
        }
        self.focus_panel(panel_name, window, cx);
        Ok(())
    }

    /// Hides `panel_name`: for a side-bar panel, collapses its side bar without removing its icon;
    /// for a docked or floating panel, closes it.
    pub fn hide_panel(
        &mut self,
        panel_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, DockError> {
        if self.sidebars.contains_panel(panel_name).is_some() {
            let hid = self.sidebars.hide_panel(panel_name);
            if hid {
                cx.notify();
            }
            return Ok(hid);
        }
        if self.floating_host.read(cx).is_floating(panel_name) {
            self.floating_host.update(cx, |host, cx| {
                host.close_panel_without_docking(panel_name, cx)
            });
            self.closed_floating.insert(panel_name.to_owned());
            cx.notify();
            return Ok(true);
        }
        self.remember_place(panel_name, cx);
        let entry = self
            .catalog
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        self.dock_area.update(cx, |area, cx| {
            entry.remove_from_dock(area, window, cx);
        });
        cx.notify();
        Ok(true)
    }

    /// Shows and focuses `panel_name`, or hides its side bar and restores focus to
    /// `fallback_focus_panel` when `panel_name` is already shown and focused (matching Find toggle).
    pub fn open_or_hide_panel(
        &mut self,
        panel_name: &str,
        fallback_focus_panel: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, DockError> {
        let entry = self.ensure_entry(panel_name, window, cx)?;
        let shown_and_focused =
            self.is_panel_shown(panel_name, cx) && entry.focus_handle(cx).is_focused(window);
        if shown_and_focused {
            self.hide_panel(panel_name, window, cx)?;
            if let Some(fallback) = fallback_focus_panel
                && let Some(fallback_entry) = self.catalog.get(fallback)
            {
                let handle = fallback_entry.focus_handle(cx);
                window.focus(&handle, cx);
            }
            return Ok(false);
        }
        self.show_panel(panel_name, window, cx)?;
        Ok(true)
    }

    /// Closes `panel_name`, taking its icon off the side-bar strip if it lives in a side bar or
    /// removing it from the dock area.
    pub fn close_panel(
        &mut self,
        panel_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        if self.sidebars.remove_panel(panel_name).is_some() {
            cx.notify();
            return Ok(());
        }
        self.remember_place(panel_name, cx);
        let entry = self
            .catalog
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        self.dock_area.update(cx, |area, cx| {
            entry.remove_from_dock(area, window, cx);
        });
        cx.notify();
        Ok(())
    }

    /// Installs a key-event routing hook invoked when shortcuts are pressed in floating windows.
    pub fn set_floating_key_handler(
        &mut self,
        handler: Option<FloatingKeyHandler>,
        cx: &mut Context<Self>,
    ) {
        self.floating_host
            .update(cx, |host, _| host.set_key_handler(handler));
    }

    /// Returns whether focus was most recently routed to an open floating panel window.
    pub fn is_floating_panel_active(&self, cx: &App) -> bool {
        self.active_floating_panel(cx).is_some()
    }

    /// Returns the name of the currently active floating panel, if still floating.
    pub fn active_floating_panel(&self, cx: &App) -> Option<String> {
        let name = self.floating_panel_active.as_deref()?;
        self.floating_host
            .read(cx)
            .is_floating(name)
            .then(|| name.to_string())
    }

    /// Ordered visible panel cycle for F6: visual left side bar, the shown dock and floating
    /// panels in the built-in panel order, then the visual right side bar.
    pub fn f6_panel_cycle(&self, cx: &App) -> Vec<String> {
        let side_bar_panel = |edge| {
            let slot = self.sidebars.slot(edge);
            slot.open.then(|| slot.active.clone()).flatten()
        };
        let left = side_bar_panel(self.sidebars.visual_left_edge());
        let right = side_bar_panel(self.sidebars.visual_right_edge());

        let mut middle = Vec::new();
        let state = self.dock_area.read(cx).dump(cx);
        for dock in [&state.left_dock, &state.right_dock, &state.bottom_dock]
            .into_iter()
            .flatten()
            .filter(|dock| dock.open())
        {
            collect_active_panels(dock.panel(), &mut middle);
        }
        collect_active_panels(&state.center, &mut middle);
        for floating in self.floating_host.read(cx).floating_names() {
            if !middle.contains(&floating) {
                middle.push(floating);
            }
        }
        order_panel_cycle(left, middle, right)
    }

    /// The panel whose body the pointer is over.
    pub fn hovered_panel(&self, cx: &App) -> Option<&str> {
        let (_, name) = self.hovered_panel.as_ref()?;
        self.is_panel_shown(name, cx).then_some(name)
    }

    pub(crate) fn pointer_at_panel(
        &mut self,
        window: WindowId,
        panel_name: &str,
        inside: bool,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        let inside = inside && !(window == self.main_window_id && self.is_covered(panel_name, cx));
        let was_inside = self
            .hovered_panel
            .as_ref()
            .is_some_and(|(at, name)| *at == window && name == panel_name);
        if inside && !was_inside {
            self.hovered_panel = Some((window, panel_name.to_owned()));
            cx.emit(DockWorkspaceEvent::PanelHovered {
                panel_name: panel_name.to_owned(),
                pressed,
            });
        } else if was_inside && !inside {
            self.hovered_panel = None;
        }
    }

    pub(crate) fn shows_docked_panels(&self, window: WindowId) -> bool {
        self.center_overlay.is_none() || window != self.main_window_id
    }

    pub(crate) fn overlay_has_focus(&self, window: &Window, cx: &App) -> bool {
        let overlay = self.center_overlay.as_ref();
        overlay.is_some_and(|overlay| overlay.focus.contains_focused(window, cx))
    }

    /// Whether `panel_name` is docked behind the overlay.
    pub fn is_covered(&self, panel_name: &str, cx: &App) -> bool {
        let Some(overlay) = &self.center_overlay else {
            return false;
        };
        let is_docked = self.sidebars.contains_panel(panel_name).is_none()
            && self.catalog.get(panel_name).is_some_and(|entry| {
                find_panel_placement(self.dock_area.read(cx), entry.panel_id(cx)).is_some()
            });
        let has_room = self.beside_overlay.as_deref() == Some(panel_name)
            && self.docked_group(panel_name, cx).is_some();
        let is_beside = overlay.beside == Some(panel_name) && self.overlay_inset(cx).is_some();
        is_docked && !has_room && !is_beside
    }

    /// Makes the overlay leave room for `panel_name` until the panel closes or the overlay changes.
    pub fn uncover_panel(&mut self, panel_name: &str, cx: &mut Context<Self>) {
        if self.is_covered(panel_name, cx) {
            self.beside_overlay = Some(panel_name.to_owned());
            cx.notify();
        }
    }

    /// Where the group of a docked panel lies in the middle.
    fn docked_group(&self, panel_name: &str, cx: &App) -> Option<Bounds<Pixels>> {
        if self.sidebars.contains_panel(panel_name).is_some() {
            return None;
        }
        let panel = self.catalog.get(panel_name)?.panel_id(cx);
        let tree = self.dock_area.read(cx).layout(DockPlacement::Center)?;
        let middle = Bounds::new(Point::default(), self.middle_size.get());
        node_rect(tree.root(), tree.find_panel_node(panel)?, middle)
    }

    /// How the overlay leaves room for a panel. `None` when it covers all of the middle.
    fn cover(&self, cx: &App) -> Option<Cover> {
        let middle = Bounds::new(Point::default(), self.middle_size.get());
        let mut covered = middle;
        let mut uncovered = Vec::new();
        let inset = self.overlay_inset(cx);
        if let Some(inset) = inset {
            uncovered.push(Bounds::new(
                Point::default(),
                Size {
                    width: inset,
                    height: middle.size.height,
                },
            ));
            covered.origin.x += inset;
            covered.size.width -= inset;
        }
        let beside = self.beside_overlay.as_deref();
        let group = beside.and_then(|panel| self.docked_group(panel, cx));
        if let Some(group) = group {
            let mut cover = Cover::beside(covered, group);
            uncovered.extend(cover.uncovered);
            cover.uncovered = uncovered;
            return Some(cover);
        }
        inset.is_some().then_some(Cover {
            overlay: covered,
            blank: Vec::new(),
            uncovered,
        })
    }

    /// The width a panel at the left edge keeps beside the overlay, as qt-final's `homeInset`.
    fn overlay_inset(&self, cx: &App) -> Option<Pixels> {
        let entry = self.catalog.get(self.center_overlay.as_ref()?.beside?)?;
        let area = self.dock_area.read(cx);
        if area.is_zoomed() || area.is_dock_open(DockPlacement::Left) {
            return None;
        }
        let tree = area.layout(DockPlacement::Center)?;
        let panel = entry.panel_id(cx);
        let group = tree.find_panel_node(panel)?;
        let PaneRef::Tabs { panels, active_ix } = tree.find_node(group)?.kind() else {
            return None;
        };
        let middle = Bounds::new(Point::default(), self.middle_size.get());
        let at = node_rect(tree.root(), group, middle)?;
        let beside = panels.get(active_ix) == Some(&panel)
            && at.left() < px(8.0)
            && at.right() < middle.size.width / 2.0;
        beside.then(|| at.right())
    }

    /// Returns whether `window` is this workspace's main window or one of its floating panel windows.
    pub fn owns_window(&self, window: WindowId, cx: &App) -> bool {
        if window == self.main_window_id {
            return true;
        }
        let host = self.floating_host.read(cx);
        host.floating_names().iter().any(|name| {
            host.floating_window(name)
                .is_some_and(|handle| handle.window_id() == window)
        })
    }

    /// Returns the panel holding keyboard focus in `window`, if any.
    pub fn focused_panel(&self, window: &Window, cx: &App) -> Option<String> {
        let floating = self.floating_host.read(cx);
        let in_window = window.window_handle().window_id();
        self.catalog.names().into_iter().find(|name| {
            let window_of_panel = floating
                .floating_window(name)
                .map_or(self.main_window_id, |handle| handle.window_id());
            window_of_panel == in_window
                && self
                    .catalog
                    .get(name)
                    .is_some_and(|entry| entry.focus_handle(cx).contains_focused(window, cx))
        })
    }

    /// Like [`Self::focused_panel`], but focus in a group's header counts as its shown panel.
    pub fn focused_panel_or_header(&self, window: &Window, cx: &App) -> Option<String> {
        self.focused_panel(window, cx).or_else(|| {
            let id = window.window_handle().window_id();
            if id == self.main_window_id {
                return self.a11y.header.focused_panel(window, cx);
            }
            let floating = self.floating_host.read(cx);
            floating.window_header(id)?.focused_panel(window, cx)
        })
    }

    fn panel_window_focus(
        &self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(String, Option<FocusHandle>)> {
        let entry = self.catalog.get(name)?;
        let handle = entry.focus_handle(cx);
        if let Some(floating_win) = self.floating_host.read(cx).floating_window(name) {
            return floating_win
                .update(cx, |_, fw, cx| {
                    handle
                        .contains_focused(fw, cx)
                        .then(|| (name.to_owned(), fw.focused(cx)))
                })
                .ok()
                .flatten();
        }
        handle
            .contains_focused(window, cx)
            .then(|| (name.to_owned(), window.focused(cx)))
    }

    /// Focuses `panel_name` the way F6 does: the control it last had focused, else its initial
    /// focus target (see [`crate::set_panel_initial_focus`]), else the panel itself. A panel that
    /// was not in the last frame gets its initial focus target.
    pub fn focus_panel(
        &mut self,
        panel_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self.catalog.get(panel_name) else {
            return false;
        };
        let panel = entry.focus_handle(cx);
        let remembered = self
            .last_focus
            .get(panel_name)
            .and_then(WeakFocusHandle::upgrade);
        let pick = |fw: &Window, cx: &App| {
            let initial = panel_initial_focus(&panel, cx);
            if !panel.is_rendered(fw) {
                return initial;
            }
            remembered
                .clone()
                .or(Some(initial))
                .filter(|target| panel.contains(target, fw))
                .unwrap_or_else(|| panel.clone())
        };
        if let Some(floating_win) = self.floating_host.read(cx).floating_window(panel_name) {
            self.floating_panel_active = Some(panel_name.to_owned());
            let _ = floating_win.update(cx, |_, fw, cx| {
                fw.activate_window();
                let target = pick(fw, cx);
                fw.focus(&target, cx);
            });
        } else {
            self.floating_panel_active = None;
            if !window.is_window_active() {
                window.activate_window();
            }
            let target = pick(window, cx);
            window.focus(&target, cx);
        }
        cx.notify();
        true
    }

    /// Advances focus across [`Self::f6_panel_cycle`] (including open floating panels) and returns
    /// the newly focused panel name.
    pub fn cycle_focus_f6(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let cycle = self.f6_panel_cycle(cx);
        if cycle.is_empty() {
            return None;
        }
        let mut current = None;
        for (ix, name) in cycle.iter().enumerate() {
            if let Some((name, focused)) = self.panel_window_focus(name, window, cx) {
                if let Some(focused) = focused {
                    self.last_focus.insert(name, focused.downgrade());
                }
                current = Some(ix);
                break;
            }
        }
        let next_ix = match (current, reverse) {
            (Some(ix), false) => (ix + 1) % cycle.len(),
            (Some(ix), true) => (ix + cycle.len() - 1) % cycle.len(),
            (None, false) => 0,
            (None, true) => cycle.len() - 1,
        };
        let target = cycle[next_ix].clone();
        self.focus_panel(&target, window, cx);
        Some(target)
    }

    fn focus_a_panel_if_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.focused(cx).is_none() {
            self.focus_main_panel(window, cx);
        }
    }

    /// Focuses the Grid, or the first panel shown when the layout has none.
    pub fn focus_main_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.f6_panel_cycle(cx);
        let target = shown
            .iter()
            .find(|name| name.as_str() == GRID_PANEL_NAME)
            .or_else(|| shown.first())
            .cloned();
        if let Some(target) = target {
            self.focus_panel(&target, window, cx);
        }
    }

    fn escape_to_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.focused_panel(window, cx) else {
            return false;
        };
        if ESCAPE_KEEPS_FOCUS_PANELS.contains(&panel.as_str())
            || !self.is_panel_shown(GRID_PANEL_NAME, cx)
        {
            return false;
        }
        self.focus_panel(GRID_PANEL_NAME, window, cx)
    }

    /// The narrowest the middle dock layout can get: its tab groups' minimum widths summed across
    /// horizontal splits, as qt-final's `Docking.layoutMinimumSize` bounds the side bars.
    pub fn middle_least_width(&self, cx: &App) -> f32 {
        let least = self.panel_least_sizes(cx);
        self.dock_area
            .read(cx)
            .layout(DockPlacement::Center)
            .map(|tree| layout_least(tree.root(), Axis::Horizontal, &least))
            .unwrap_or(0.0)
    }

    /// The least size of a docked panel: its live minimum from [`Self::set_panel_min_size`],
    /// else its registered `min_size`, inside qt-final's body margins and below the header.
    pub fn panel_least_size(&self, panel_name: &str) -> Option<Size<Pixels>> {
        let body = self.panel_min_sizes.get(panel_name).copied().or_else(|| {
            self.catalog
                .get(panel_name)
                .map(|entry| entry.meta().min_size)
                .or_else(|| self.panel_metas.get(panel_name).map(|meta| meta.min_size))
        })?;
        Some(panel_least_for_body(body))
    }

    pub(crate) fn panel_least_sizes(&self, cx: &App) -> HashMap<PanelId, Size<Pixels>> {
        self.catalog
            .names()
            .into_iter()
            .filter_map(|name| {
                let entry = self.catalog.get(&name)?;
                Some((entry.panel_id(cx), self.panel_least_size(&name)?))
            })
            .collect()
    }

    /// Raises every middle split slot that is below its panels' least size, as KDDW clamps
    /// to `Docking.setMinimumSize`, taking the room from the nearest siblings that can spare it.
    pub fn fit_middle_to_minimums(&mut self, window: &mut Window, cx: &mut App) {
        if self.middle_size.get() == Size::default() {
            return;
        }
        let least = self.panel_least_sizes(cx);
        let mut fits = Vec::new();
        if let Some(tree) = self.dock_area.read(cx).layout(DockPlacement::Center) {
            collect_fits(tree.root(), &least, self.middle_size.get(), &mut fits);
        }
        if fits.is_empty() {
            return;
        }
        self.dock_area.update(cx, |area, cx| {
            for (node, sizes) in fits {
                area.set_split_sizes(node, sizes, window, cx);
            }
        });
    }

    fn measure_middle_again(&self) {
        self.middle_size.set(Size::default());
    }

    fn middle_measurer(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let measured = self.middle_size.clone();
        let workspace = cx.entity().downgrade();
        canvas(
            move |bounds, window, cx| {
                if measured.replace(bounds.size) == bounds.size {
                    return;
                }
                window.redraw_before_present();
                window.defer(cx, move |window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.fit_middle_to_minimums(window, cx);
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// The least window size that holds the middle's least layout, each open side bar at its
    /// minimum and everything outside the workspace, bounded to the screen, as qt-final's
    /// `LayoutMinimumKeeper::wanted`.
    pub fn least_window_size(&self, window: &Window, cx: &App) -> Size<Pixels> {
        let least = self.panel_least_sizes(cx);
        let (middle_w, middle_h) = self
            .dock_area
            .read(cx)
            .layout(DockPlacement::Center)
            .map_or((0.0, 0.0), |tree| {
                (
                    layout_least(tree.root(), Axis::Horizontal, &least),
                    layout_least(tree.root(), Axis::Vertical, &least),
                )
            });
        let bars = self.sidebars.open_min_width();
        let viewport = window.viewport_size();
        let painted = self.painted_size.get();
        let outside_w = (f32::from(viewport.width) - f32::from(painted.width)).max(0.0);
        let outside_h = (f32::from(viewport.height) - f32::from(painted.height)).max(0.0);
        let mut wanted = Size {
            width: px((middle_w + bars + outside_w).ceil()),
            height: px((middle_h + outside_h).ceil()),
        };
        if let Some(display) = window.display(cx) {
            let screen = display.visible_bounds().size;
            wanted.width = wanted.width.min(screen.width);
            wanted.height = wanted.height.min(screen.height);
        }
        wanted
    }

    fn grow_window_to_least(&mut self, window: &mut Window, cx: &App) {
        if self.painted_size.get().width <= px(0.0) {
            return;
        }
        let least = self.least_window_size(window, cx);
        if self.window_least == Some(least) {
            return;
        }
        self.window_least = Some(least);
        window.set_min_size(Some(least));
        let size = window.viewport_size();
        let grown = Size {
            width: size.width.max(least.width),
            height: size.height.max(least.height),
        };
        if grown == size {
            return;
        }
        let screen = window.display(cx).map(|display| display.visible_bounds());
        let before = window.bounds();
        window.resize(grown);
        if let Some(screen) = screen.filter(|screen| holds(screen, &before)) {
            let fitted = whole_on(Bounds::new(before.origin, grown), screen);
            if fitted.origin != before.origin {
                window.set_position(fitted.origin);
            }
        }
    }

    /// qt-final's `bothSideBarsFit`: the screen holds the middle's least width and two side bars.
    pub fn both_side_bars_fit(&self, window: &Window, cx: &App) -> bool {
        let screen = window.display(cx).map_or(0.0, |display| {
            f32::from(display.visible_bounds().size.width)
        });
        both_side_bars_fit(screen, self.middle_least_width(cx))
    }

    fn active_middle_least_width(&self, cx: &App) -> f32 {
        let Some(overlay) = &self.center_overlay else {
            return self.middle_least_width(cx);
        };
        let mut least = OVERLAY_LEAST_WIDTH;
        if let Some(beside) = overlay.beside
            && self.overlay_inset(cx).is_some()
            && let Some(size) = self.panel_least_size(beside)
        {
            least += f32::from(size.width);
        }
        if let Some(panel) = self.beside_overlay.as_deref()
            && let Some(size) = self.panel_least_size(panel)
        {
            least = least.max(f32::from(size.width));
        }
        least
    }

    pub fn resize_sidebar_by(
        &mut self,
        edge: SideBarEdge,
        outward_delta: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        let window_width = f32::from(window.bounds().size.width);
        let middle_least = self.active_middle_least_width(cx);
        let width = self
            .sidebars
            .resize_edge_by(edge, outward_delta, window_width, middle_least);
        cx.notify();
        width
    }

    fn resize_sidebar_to(
        &mut self,
        edge: SideBarEdge,
        target_width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        let window_width = f32::from(window.bounds().size.width);
        let middle_least = self.active_middle_least_width(cx);
        let width = self
            .sidebars
            .resize_edge_to(edge, target_width, window_width, middle_least);
        cx.notify();
        width
    }

    pub fn main_window_id(&self) -> WindowId {
        self.main_window_id
    }

    pub fn main_window(&self) -> AnyWindowHandle {
        self.main_window
    }

    /// Executes a window-level menu action (`Dock` or `Close`) on a multi-group floating window.
    pub fn invoke_floating_window_menu(
        ws: &Entity<Self>,
        panel_name: &str,
        action: FloatingWindowMenuAction,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), DockError> {
        let (host, panels) = {
            let state = ws.read(cx);
            let panels = state
                .floating_host
                .read(cx)
                .floating_group_panels(panel_name);
            (state.floating_host.clone(), panels)
        };
        if panels.is_empty() {
            return Err(DockError::PanelNotFound(panel_name.to_string()));
        }
        match action {
            FloatingWindowMenuAction::Dock => {
                for name in panels {
                    host.update(cx, |host, cx| host.dock_back_in_window(&name, window, cx))?;
                }
            }
            FloatingWindowMenuAction::Close => {
                for name in panels {
                    host.update(cx, |host, cx| {
                        host.close_panel_without_docking(&name, cx);
                    });
                    ws.update(cx, |ws, _| ws.closed_floating.insert(name));
                }
                ws.update(cx, |_, cx| {
                    cx.emit(DockWorkspaceEvent::FloatingPanelsClosed);
                });
            }
        }
        Ok(())
    }
}

fn find_group_in_area(state: &DockAreaState, panel_name: &str) -> Option<(Vec<String>, usize)> {
    find_group_in_panel(&state.center, panel_name)
        .or_else(|| {
            state
                .left_dock
                .as_ref()
                .and_then(|d| find_group_in_panel(d.panel(), panel_name))
        })
        .or_else(|| {
            state
                .right_dock
                .as_ref()
                .and_then(|d| find_group_in_panel(d.panel(), panel_name))
        })
        .or_else(|| {
            state
                .bottom_dock
                .as_ref()
                .and_then(|d| find_group_in_panel(d.panel(), panel_name))
        })
}

fn find_group_in_panel(state: &PanelState, panel_name: &str) -> Option<(Vec<String>, usize)> {
    match state.info {
        PanelInfo::Panel(_) => {
            (state.panel_name == panel_name).then(|| (vec![state.panel_name.clone()], 0))
        }
        PanelInfo::Tabs { active_index } => {
            let names: Vec<String> = state
                .children
                .iter()
                .map(|child| child.panel_name.clone())
                .collect();
            names
                .iter()
                .any(|name| name == panel_name)
                .then_some((names, active_index))
        }
        PanelInfo::Stack { .. } => state
            .children
            .iter()
            .find_map(|child| find_group_in_panel(child, panel_name)),
    }
}

fn collect_active_panels(state: &PanelState, out: &mut Vec<String>) {
    match state.info {
        PanelInfo::Panel(_) => {
            if !state.panel_name.is_empty() && !out.contains(&state.panel_name) {
                out.push(state.panel_name.clone());
            }
        }
        PanelInfo::Tabs { active_index } => {
            if let Some(active) = state
                .children
                .get(active_index)
                .or_else(|| state.children.first())
            {
                collect_active_panels(active, out);
            }
        }
        PanelInfo::Stack { .. } => {
            for child in &state.children {
                collect_active_panels(child, out);
            }
        }
    }
}

impl Render for DockWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cover = self.cover(cx);
        self.ensure_sidebar_actives(window, cx);
        self.sync_active_in_side_bars(window, cx);
        cx.defer_in(window, |this, window, cx| {
            this.grow_window_to_least(window, cx)
        });
        let palette = DockPalette::from_app(cx);
        let window_width = f32::from(window.bounds().size.width);
        let ws = cx.entity();
        let ws_for_menu = cx.entity();
        let ws_for_grip = cx.entity();
        let callbacks = SideBarCallbacks {
            on_click_icon: Rc::new(move |edge, name, window, cx| {
                ws.update(cx, |this, cx| {
                    let both_fit = this.both_side_bars_fit(window, cx);
                    this.sidebars.click_icon(edge, &name, both_fit);
                    let _ = this.ensure_entry(&name, window, cx);
                    if this.is_panel_shown(&name, cx) {
                        this.focus_panel(&name, window, cx);
                    } else if this.is_panel_shown(GRID_PANEL_NAME, cx) {
                        this.focus_panel(GRID_PANEL_NAME, window, cx);
                    }
                    cx.emit(DockWorkspaceEvent::SideBarsChanged);
                    cx.notify();
                });
            }),
            on_menu: Rc::new(move |name, anchor, button, _, cx| {
                ws_for_menu.update(cx, |this, cx| {
                    this.request_panel_menu_at(
                        &name,
                        MenuTrigger::SideBarIconContextMenu,
                        Some(anchor),
                        button,
                        cx,
                    );
                });
            }),
        };
        let on_grip_down: GripDown = Rc::new(move |edge, at, window, cx| {
            ws_for_grip.update(cx, |this, cx| {
                let window_width = f32::from(window.bounds().size.width);
                let middle_least = this.active_middle_least_width(cx);
                let start_width = this
                    .sidebars
                    .effective_width(edge, window_width, middle_least);
                this.sidebar_resize = Some(SidebarResize {
                    edge,
                    anchor_x: f32::from(at.x),
                    start_width,
                });
                cx.notify();
            });
        });

        let left_edge = self.sidebars.visual_left_edge();
        let right_edge = self.sidebars.visual_right_edge();
        let (left_w, _, right_w) = self
            .sidebars
            .resolved_widths(window_width, self.active_middle_least_width(cx));
        let meta_of = |name: &str| self.panel_meta(name);
        let resizing = self.sidebar_resize.map(|resize| resize.edge);
        let open_menu = self.open_menu_panel();
        let locked = self.dock_area.read(cx).is_locked();
        let left_sb = self.sidebars.render_edge_with_options(
            left_edge,
            true,
            left_w,
            &meta_of,
            &self.catalog,
            &self.labels,
            &self.a11y.header,
            callbacks.clone(),
            self.icon_drag.as_ref(),
            locked,
            open_menu.as_deref(),
            window,
            cx,
        );
        let right_sb = self.sidebars.render_edge_with_options(
            right_edge,
            false,
            right_w,
            &meta_of,
            &self.catalog,
            &self.labels,
            &self.a11y.header,
            callbacks,
            self.icon_drag.as_ref(),
            locked,
            open_menu.as_deref(),
            window,
            cx,
        );
        let left_grip = self.sidebars.render_resize_grip(
            left_edge,
            true,
            left_w,
            resizing == Some(left_edge),
            on_grip_down.clone(),
            cx,
        );
        let right_grip = self.sidebars.render_resize_grip(
            right_edge,
            false,
            right_w,
            resizing == Some(right_edge),
            on_grip_down,
            cx,
        );

        h_flex()
            .id("hikari-dock-workspace")
            .relative()
            .size_full()
            .capture_any_mouse_down(report_moved_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                let m = &ks.modifiers;
                if ks.key == "escape" && !m.modified() && this.escape_to_grid(window, cx) {
                    cx.stop_propagation();
                } else if ks.key == "tab" && !(m.control || m.alt || m.platform || m.function) {
                    if m.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    mark_tab_focus(window, cx);
                    cx.stop_propagation();
                }
            }))
            .bg(palette.background)
            .text_color(palette.text)
            .on_drag_move(
                cx.listener(|this, moved: &DragMoveEvent<SideBarIcon>, _, cx| {
                    let drag = Some(IconDrag {
                        panel: moved.drag(cx).0.clone(),
                        over: this
                            .sidebars
                            .drop_target(moved.event.position, &this.a11y.header),
                    });
                    if this.icon_drag != drag {
                        this.icon_drag = drag;
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, icon: &SideBarIcon, window, cx| {
                this.icon_drag = None;
                this.drop_icon(&icon.0, window, cx);
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.icon_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(drag_tracker(self.floating_host.clone()))
            .child(sidebar_resize_tracker(cx.entity()))
            .child(left_sb)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(self.center_overlay.is_none() || cover.is_some(), |middle| {
                        middle
                            .child(self.dock_area.clone())
                            .when(cover.is_none(), |middle| {
                                middle.children(border_layer(
                                    &self.dock_area,
                                    &self.panel_least_sizes(cx),
                                    cx,
                                ))
                            })
                    })
                    .child(self.middle_measurer(cx))
                    .children(edge_highlight(
                        &self.floating_host,
                        window.window_handle().window_id(),
                        cx,
                    ))
                    .children(
                        cover
                            .iter()
                            .flat_map(|cover| &cover.blank)
                            .map(|&part| filling(part).occlude().bg(palette.background)),
                    )
                    .children(self.center_overlay.clone().map(|overlay| {
                        let over = match &cover {
                            Some(cover) => filling(cover.overlay).overflow_hidden().occlude(),
                            None => div().absolute().inset_0(),
                        };
                        over.child(overlay.view)
                    }))
                    .when_some(cover.as_ref(), |middle, cover| {
                        middle.children(exposed_border_layer(
                            &self.dock_area,
                            &self.panel_least_sizes(cx),
                            &cover.uncovered,
                            &self.exposed_border_pressed,
                            cx,
                        ))
                    }),
            )
            .child(right_sb)
            .children(left_grip)
            .children(right_grip)
            .when(self.sidebar_resize.is_some(), |ws| {
                ws.child(
                    div()
                        .id("hikari-sb-resize-shield")
                        .absolute()
                        .inset_0()
                        .cursor_col_resize()
                        .occlude(),
                )
            })
            .child({
                let painted = self.painted_size.clone();
                canvas(
                    move |bounds, _, _| painted.set(bounds.size),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
    }
}

fn sidebar_resize_tracker(workspace: Entity<DockWorkspace>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let on_move = workspace.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let handled = on_move.update(cx, |this, cx| {
                    let Some(resize) = this.sidebar_resize else {
                        return false;
                    };
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.sidebar_resize = None;
                        cx.emit(DockWorkspaceEvent::SideBarsChanged);
                        cx.notify();
                        return false;
                    }
                    let x = f32::from(event.position.x);
                    let delta = if resize.edge == this.sidebars.visual_left_edge() {
                        x - resize.anchor_x
                    } else {
                        resize.anchor_x - x
                    };
                    let target = (resize.start_width + delta).max(0.0);
                    this.resize_sidebar_to(resize.edge, target, window, cx);
                    true
                });
                if handled {
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if !phase.capture() || event.button != MouseButton::Left {
                    return;
                }
                let ended = workspace.update(cx, |this, cx| {
                    if this.sidebar_resize.take().is_some() {
                        cx.emit(DockWorkspaceEvent::SideBarsChanged);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                });
                if ended {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

const TAB_GROUP_LEAST_WIDTH: f32 = 100.0;
const OVERLAY_LEAST_WIDTH: f32 = 320.0;

struct Cover {
    overlay: Bounds<Pixels>,
    blank: Vec<Bounds<Pixels>>,
    uncovered: Vec<Bounds<Pixels>>,
}

impl Cover {
    /// The overlay takes the largest part of `room` beside `group`, and the rest stays blank.
    fn beside(room: Bounds<Pixels>, group: Bounds<Pixels>) -> Self {
        let part = |left: Pixels, top: Pixels, right: Pixels, bottom: Pixels| {
            let size = Size {
                width: (right - left).max(px(0.0)),
                height: (bottom - top).max(px(0.0)),
            };
            Bounds::new(Point::new(left, top), size)
        };
        let (left, top, right, bottom) = (room.left(), room.top(), room.right(), room.bottom());
        let mut blank = vec![
            part(left, top, right, group.top()),
            part(left, group.bottom(), right, bottom),
            part(left, top, group.left(), bottom),
            part(group.right(), top, right, bottom),
        ];
        blank.retain(|part| !part.is_empty());
        let area = |part: &Bounds<Pixels>| f32::from(part.size.width) * f32::from(part.size.height);
        blank.sort_by(|a, b| area(a).total_cmp(&area(b)));
        let overlay = blank.pop().unwrap_or(room);
        Self {
            overlay,
            blank,
            uncovered: vec![group],
        }
    }
}

fn filling(part: Bounds<Pixels>) -> Div {
    div()
        .absolute()
        .left(part.left())
        .top(part.top())
        .w(part.size.width)
        .h(part.size.height)
}

pub(crate) fn middle_bounds(area: &DockArea) -> Bounds<Pixels> {
    let open = |edge| {
        let size = area.dock_size(edge).filter(|_| area.is_dock_open(edge));
        size.unwrap_or(px(0.0))
    };
    let mut middle = area.bounds();
    let left = open(DockPlacement::Left);
    middle.origin.x += left;
    middle.size.width -= left + open(DockPlacement::Right);
    middle.size.height -= open(DockPlacement::Bottom);
    middle
}

pub(crate) fn along(size: Size<Pixels>, axis: Axis) -> f32 {
    f32::from(match axis {
        Axis::Horizontal => size.width,
        Axis::Vertical => size.height,
    })
}

/// The least extent `node` takes along `axis`. The borders between panels are drawn over the
/// panels and take no room.
pub fn layout_least(node: &PaneNode, axis: Axis, least: &HashMap<PanelId, Size<Pixels>>) -> f32 {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => panels
            .iter()
            .filter_map(|panel| least.get(panel))
            .map(|size| along(*size, axis))
            .fold(TAB_GROUP_LEAST_WIDTH, f32::max),
        PaneRef::Split {
            axis: split_axis,
            children,
            ..
        } if split_axis == axis => children
            .iter()
            .map(|child| layout_least(child, axis, least))
            .sum::<f32>(),
        PaneRef::Split { children, .. } => children
            .iter()
            .map(|child| layout_least(child, axis, least))
            .fold(0.0, f32::max),
    }
}

fn collect_fits(
    node: &PaneNode,
    least: &HashMap<PanelId, Size<Pixels>>,
    room: Size<Pixels>,
    fits: &mut Vec<(NodeId, Vec<Pixels>)>,
) {
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        return;
    };
    let stored: Option<Vec<f32>> = sizes.iter().map(|size| size.map(f32::from)).collect();
    let mut shown = stored.map(|stored| scaled_to(&stored, along(room, axis)));
    if let Some(sizes) = &mut shown {
        let mins: Vec<f32> = children
            .iter()
            .map(|child| layout_least(child, axis, least))
            .collect();
        if let Some(fitted) = fit_sizes(sizes, &mins) {
            fits.push((node.id(), fitted.iter().copied().map(px).collect()));
            *sizes = fitted;
        }
    }
    for (ix, child) in children.iter().enumerate() {
        let slot = px(shown.as_ref().map_or(0.0, |sizes| sizes[ix]));
        let room = match axis {
            Axis::Horizontal => Size {
                width: slot,
                ..room
            },
            Axis::Vertical => Size {
                height: slot,
                ..room
            },
        };
        collect_fits(child, least, room, fits);
    }
}

pub(crate) fn scaled_to(sizes: &[f32], room: f32) -> Vec<f32> {
    let total: f32 = sizes.iter().sum();
    let scale = if room > 0.0 && total > 0.0 {
        room / total
    } else {
        1.0
    };
    sizes.iter().map(|size| size * scale).collect()
}

fn fit_sizes(sizes: &[f32], mins: &[f32]) -> Option<Vec<f32>> {
    let mut fitted = sizes.to_vec();
    let slots = fitted.len();
    let mut changed = false;
    for ix in 0..slots {
        let mut need = mins[ix] - fitted[ix];
        for distance in 1..slots {
            for donor in [ix.checked_sub(distance), Some(ix + distance)]
                .into_iter()
                .flatten()
                .filter(|&donor| donor < slots)
            {
                if need < 0.5 {
                    break;
                }
                let take = (fitted[donor] - mins[donor]).max(0.0).min(need);
                if take > 0.0 {
                    fitted[donor] -= take;
                    fitted[ix] += take;
                    need -= take;
                    changed = true;
                }
            }
        }
    }
    changed.then_some(fitted)
}

fn holds(outer: &Bounds<Pixels>, inner: &Bounds<Pixels>) -> bool {
    inner.origin.x >= outer.origin.x
        && inner.origin.y >= outer.origin.y
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

pub(crate) fn whole_on(frame: Bounds<Pixels>, target: Bounds<Pixels>) -> Bounds<Pixels> {
    let outer = Size {
        width: frame.size.width.min(target.size.width),
        height: frame.size.height.min(target.size.height),
    };
    let x = frame
        .origin
        .x
        .min(target.right() - outer.width)
        .max(target.origin.x);
    let y = frame
        .origin
        .y
        .min(target.bottom() - outer.height)
        .max(target.origin.y);
    Bounds::new(gpui::point(x, y), outer)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use gpui::{EventEmitter, FocusHandle, Focusable, TestAppContext, point};
    use gpui_component::dock::{BasePanel, Panel, PanelEvent};

    use super::*;
    use crate::header::{DOCK_TAB_ICON_GAP, DOCK_TAB_ICON_SIZE};
    use crate::panel::{DockPanelEntry, DockPanelMeta};

    struct StubPanel {
        name: &'static str,
        focus: FocusHandle,
        heard: Rc<RefCell<Vec<bool>>>,
    }

    impl EventEmitter<PanelEvent> for StubPanel {}

    impl Focusable for StubPanel {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for StubPanel {
        fn panel_name(&self) -> &'static str {
            self.name
        }

        fn set_active(&mut self, active: bool, _window: &mut Window, _cx: &mut Context<Self>) {
            self.heard.borrow_mut().push(active);
        }
    }

    impl Panel for StubPanel {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.name
        }
    }

    impl Render for StubPanel {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn panels_of_one_view_type_keep_their_own_names(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let names = ["plugin:one/notes", "plugin:two/notes"].map(|name| {
                let view = cx.new(|cx| StubPanel {
                    name: "plugin-webview",
                    focus: cx.focus_handle(),
                    heard: Rc::default(),
                });
                DockPanelEntry::new(DockPanelMeta::new(name, "Notes"), view)
                    .panel_view()
                    .panel_name(cx)
            });
            assert_eq!(names, ["plugin:one/notes", "plugin:two/notes"]);
        });
    }

    #[gpui::test]
    fn group_header_layout_forwards_panel_icon_and_reserves_width(cx: &mut TestAppContext) {
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            let with_icon_entity = cx.new(|cx| StubPanel {
                name: "plugin.keyframes",
                focus: cx.focus_handle(),
                heard: Rc::default(),
            });
            let plain_entity = cx.new(|cx| StubPanel {
                name: "plain",
                focus: cx.focus_handle(),
                heard: Rc::default(),
            });
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new("plugin.keyframes", "Keyframes").with_icon("file-keyframes"),
                with_icon_entity,
            ));
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new("plain", "Plain"),
                plain_entity,
            ));
            let cat_for_init = catalog.clone();
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |a, cx| {
                        a.add_panel_view(
                            cat_for_init.get("plugin.keyframes").unwrap().panel_view(),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        );
                        a.add_panel_view(
                            cat_for_init.get("plain").unwrap().panel_view(),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        );
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });

        vcx.update(|_, cx| {
            let layout = ws
                .read(cx)
                .group_header_layout_with_measure("plugin.keyframes", 400.0, |_| 80.0, cx)
                .expect("group header layout");
            let icon_tab = layout
                .tabs
                .iter()
                .find(|t| t.panel_name == "plugin.keyframes")
                .expect("icon tab");
            let plain_tab = layout
                .tabs
                .iter()
                .find(|t| t.panel_name == "plain")
                .expect("plain tab");
            assert_eq!(icon_tab.icon.as_deref(), Some("file-keyframes"));
            assert_eq!(plain_tab.icon, None);
            let icon_delta = TabMeasurement::new("plugin.keyframes", "Keyframes", 80.0)
                .with_icon("file-keyframes")
                .natural_width(icon_tab.selected)
                - TabMeasurement::new("plain", "Plain", 80.0).natural_width(icon_tab.selected);
            assert_eq!(icon_delta, DOCK_TAB_ICON_SIZE + DOCK_TAB_ICON_GAP);
            assert_eq!(
                icon_tab.natural_width,
                TabMeasurement::new("plugin.keyframes", "Keyframes", 80.0)
                    .with_icon("file-keyframes")
                    .natural_width(icon_tab.selected)
            );
            assert_eq!(
                plain_tab.natural_width,
                TabMeasurement::new("plain", "Plain", 80.0).natural_width(plain_tab.selected)
            );
        });
    }

    struct FieldPanel {
        name: &'static str,
        focus: FocusHandle,
        field: FocusHandle,
        header_field: Option<FocusHandle>,
    }

    impl EventEmitter<PanelEvent> for FieldPanel {}

    impl Focusable for FieldPanel {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for FieldPanel {
        fn panel_name(&self) -> &'static str {
            self.name
        }
    }

    impl Panel for FieldPanel {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.name
        }

        fn title_suffix(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Option<impl IntoElement> {
            let field = self.header_field.as_ref()?;
            Some(div().size(px(20.0)).track_focus(field))
        }
    }

    impl Render for FieldPanel {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let window = window.window_handle().window_id();
            let _read_as_app_panels_do = crate::focus::workspace_for_window(window, cx);
            div()
                .size_full()
                .track_focus(&self.focus)
                .child(div().size_full().track_focus(&self.field))
        }
    }

    #[gpui::test]
    fn header_and_side_bar_keys_match_qt(cx: &mut TestAppContext) {
        let header_field = cx.update(|cx| cx.focus_handle());
        let editor_field = header_field.clone();
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            for name in ["Editor", "grid", "video", "Styles", "Search"] {
                let panel = cx.new(|cx| FieldPanel {
                    name,
                    focus: cx.focus_handle(),
                    field: cx.focus_handle(),
                    header_field: (name == "Editor").then(|| header_field.clone()),
                });
                catalog.insert(DockPanelEntry::new(DockPanelMeta::new(name, name), panel));
            }
            let panels = catalog.clone();
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |a, cx| {
                        let view = |name| panels.get(name).unwrap().panel_view();
                        let pair = crate::DockLayout::tabs()
                            .panel_view(view("Editor"), cx)
                            .panel_view(view("grid"), cx);
                        let single = crate::DockLayout::tabs().panel_view(view("video"), cx);
                        let split = crate::DockLayout::v_split()
                            .child(pair, None)
                            .child(single, None);
                        a.set_center(split, window, cx);
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&["Styles", "Search"], &[], 2400.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        vcx.simulate_resize(gpui::size(px(1600.0), px(800.0)));
        vcx.run_until_parked();
        let header = ws.read_with(vcx, |ws, _| ws.a11y.header.clone());
        let in_header = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, _| header.stops.focused(window))
        };
        let in_strip = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, _| header.side_bar_stops.focused(window))
        };
        let tab = |name: &str| Some(Some(name.to_owned()));
        let menu_button = Some(None);

        let mut header_stops = Vec::new();
        let mut strip_stops = Vec::new();
        for _ in 0..8 {
            vcx.update(|window, cx| window.focus_next(cx));
            vcx.run_until_parked();
            header_stops.extend(in_header(vcx));
            strip_stops.extend(in_strip(vcx));
        }
        header_stops.dedup();
        strip_stops.dedup();
        assert!(header_stops.contains(&Some("Editor".to_owned())));
        assert!(header_stops.contains(&None));
        assert!(!header_stops.contains(&Some("grid".to_owned())));
        assert!(!header_stops.contains(&Some("video".to_owned())));
        assert!(!strip_stops.contains(&Some("Search".to_owned())));

        while in_header(vcx) != tab("Editor") {
            vcx.update(|window, cx| window.focus_next(cx));
            vcx.run_until_parked();
        }
        let under_focus = vcx.update(|window, cx| ws.read(cx).focused_panel_or_header(window, cx));
        assert_eq!(under_focus.as_deref(), Some("Editor"));
        vcx.update(|window, cx| window.focus(&editor_field, cx));
        vcx.run_until_parked();
        let under_focus = vcx.update(|window, cx| ws.read(cx).focused_panel_or_header(window, cx));
        assert_eq!(under_focus.as_deref(), Some("Editor"));
        while in_header(vcx) != tab("Editor") {
            vcx.update(|window, cx| window.focus_next(cx));
            vcx.run_until_parked();
        }
        for (key, expected) in [
            ("left", tab("Editor")),
            ("right", menu_button.clone()),
            ("right", tab("grid")),
            ("right", menu_button.clone()),
            ("right", menu_button.clone()),
            ("left", tab("grid")),
            ("left", tab("Editor")),
        ] {
            vcx.simulate_keystrokes(key);
            vcx.run_until_parked();
            assert_eq!(in_header(vcx), expected, "{key}");
        }

        vcx.dispatch_action(crate::ShowFocusedContextMenu);
        let open_menu = ws.read_with(vcx, |ws, _| ws.open_menu_panel());
        assert_eq!(open_menu.as_deref(), Some("Editor"));
        ws.update(vcx, |ws, cx| ws.close_panel_menu(cx));
        vcx.run_until_parked();
        assert_eq!(in_header(vcx), tab("Editor"));

        while in_strip(vcx) != tab("Styles") {
            vcx.update(|window, cx| window.focus_next(cx));
            vcx.run_until_parked();
        }
        vcx.simulate_keystrokes("left");
        assert_eq!(in_strip(vcx), tab("Styles"));
        vcx.simulate_keystrokes("right");
        assert_eq!(in_strip(vcx), tab("Search"));
        vcx.simulate_keystrokes("right");
        assert_eq!(in_strip(vcx), tab("Search"));
        ws.update(vcx, |ws, cx| ws.set_rtl(true, cx));
        vcx.run_until_parked();
        vcx.simulate_keystrokes("right");
        assert_eq!(in_strip(vcx), tab("Styles"));
    }

    #[gpui::test]
    fn restored_layout_reopens_floating_panels_not_built_yet(cx: &mut TestAppContext) {
        fn entry(name: &'static str, cx: &mut App) -> DockPanelEntry {
            let panel = cx.new(|cx| StubPanel {
                name,
                focus: cx.focus_handle(),
                heard: Rc::default(),
            });
            DockPanelEntry::new(DockPanelMeta::new(name, name), panel)
        }
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            catalog.insert(entry("Editor", cx));
            for name in ["Editor", "Log"] {
                let catalog = catalog.clone();
                crate::register_panel(cx, name, move |_, _, _| {
                    catalog.get(name).expect("built panel").panel_view()
                });
            }
            let editor = catalog.get("Editor").unwrap().panel_view();
            let mut ws = DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |area, cx| {
                        let tabs = crate::DockLayout::tabs().panel_view(editor, cx);
                        area.set_center(tabs, window, cx);
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            );
            ws.set_panel_builder(
                Rc::new(|name, _, cx| (name == "Log").then(|| entry("Log", cx))),
                [],
            );
            ws
        });
        let mut saved = vcx.update(|_, cx| DockWorkspace::capture_envelope(&ws, cx));
        let without_floats = saved.to_json().expect("layout json");
        saved.floating.push(crate::FloatingPanelState {
            panel_name: "Log".into(),
            last_placement: DockPlacement::Center,
            bounds: None,
            open: true,
            state: serde_json::Value::Null,
        });
        let saved = saved.to_json().expect("layout json");
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.restore_layout_json(&saved, false, None, window, cx)
                    .detach();
            });
        });
        vcx.run_until_parked();
        assert_eq!(
            ws.read_with(vcx, |ws, cx| ws.floating_host().read(cx).floating_names()),
            ["Log"]
        );

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.show_panel("Log", window, cx).expect("show Log");
            });
        });
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, cx| {
            assert_eq!(ws.floating_host().read(cx).floating_names(), ["Log"]);
            let log = ws.catalog().get("Log").expect("built Log").panel_id(cx);
            assert_eq!(
                find_panel_placement(ws.dock_area().read(cx), log),
                None,
                "a floating panel must not also be docked"
            );
        });

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.closed_floating.insert("Log".into());
                ws.restore_layout_json(&without_floats, false, None, window, cx)
                    .detach();
            });
        });
        vcx.run_until_parked();
        let after = vcx.update(|_, cx| DockWorkspace::capture_envelope(&ws, cx));
        assert!(after.floating_windows.is_empty());
        assert!(
            after.float_bounds.is_empty() && after.closed_floating.is_empty(),
            "the replaced layout's floats don't reach the next one"
        );
    }

    #[gpui::test]
    fn side_bar_panels_hear_when_they_appear_and_disappear(cx: &mut TestAppContext) {
        let heard: HashMap<&str, Rc<RefCell<Vec<bool>>>> = ["Styles", "Search"]
            .map(|name| (name, Rc::default()))
            .into();
        let panels = heard.clone();
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            for (name, heard) in panels {
                let panel = cx.new(|cx| StubPanel {
                    name,
                    focus: cx.focus_handle(),
                    heard,
                });
                catalog.insert(DockPanelEntry::new(DockPanelMeta::new(name, name), panel));
            }
            DockWorkspace::new(
                "test-dock",
                catalog,
                |area, _, cx| WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx)),
                SideBarFrameState::with_defaults(&["Styles", "Search"], &[], 2400.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        vcx.run_until_parked();
        for name in ["Search", "Search", "Styles"] {
            ws.update(vcx, |ws, cx| {
                ws.sidebars_mut().click_icon(SideBarEdge::Left, name, true);
                cx.notify();
            });
            vcx.run_until_parked();
        }
        assert_eq!(*heard["Search"].borrow(), [true, false]);
        assert_eq!(*heard["Styles"].borrow(), [true, false, true]);
    }

    #[gpui::test]
    fn f6_cycles_panels_in_qt_order_and_returns_to_the_last_focused_control(
        cx: &mut TestAppContext,
    ) {
        let mut fields = HashMap::new();
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            for name in ["Editor", "grid", "video"] {
                let panel = cx.new(|cx| FieldPanel {
                    name,
                    focus: cx.focus_handle(),
                    field: cx.focus_handle(),
                    header_field: None,
                });
                fields.insert(name, panel.read(cx).field.clone());
                if name == "grid" {
                    let (focus, field) =
                        (panel.read(cx).focus.clone(), panel.read(cx).field.clone());
                    crate::set_panel_initial_focus(&focus, &field, cx);
                }
                catalog.insert(DockPanelEntry::new(
                    DockPanelMeta::core_panel(name, name),
                    panel,
                ));
            }
            let cat_for_init = catalog.clone();
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |a, cx| {
                        let mut split = crate::DockLayout::v_split();
                        for name in ["Editor", "grid", "video"] {
                            split = split.child(
                                crate::DockLayout::tabs()
                                    .panel_view(cat_for_init.get(name).unwrap().panel_view(), cx),
                                None,
                            );
                        }
                        a.set_center(split, window, cx);
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        vcx.run_until_parked();

        let focused_panel = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| ws.read(cx).focused_panel(window, cx))
        };
        let field_focused = |vcx: &mut gpui::VisualTestContext, name: &str| {
            let field = fields[name].clone();
            vcx.update(|window, _| field.is_focused(window))
        };
        assert_eq!(focused_panel(vcx).as_deref(), Some("grid"));
        assert!(field_focused(vcx, "grid"));

        let mut order = Vec::new();
        for _ in 0..3 {
            vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.cycle_focus_f6(false, window, cx)));
            vcx.run_until_parked();
            order.push(focused_panel(vcx).unwrap_or_default());
        }
        assert_eq!(order, ["video", "Editor", "grid"]);

        let editor_field = fields["Editor"].clone();
        vcx.update(|window, cx| window.focus(&editor_field, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.cycle_focus_f6(false, window, cx)));
        vcx.run_until_parked();
        assert!(field_focused(vcx, "grid"));
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.cycle_focus_f6(true, window, cx)));
        vcx.run_until_parked();
        assert!(field_focused(vcx, "Editor"));

        let overlay = vcx.update(|_, cx| {
            cx.new(|cx| FieldPanel {
                name: "overlay",
                focus: cx.focus_handle(),
                field: cx.focus_handle(),
                header_field: None,
            })
        });
        let cover = |vcx: &mut gpui::VisualTestContext, on: bool| {
            vcx.update(|window, cx| {
                let overlay = on.then(|| CenterOverlay {
                    view: overlay.clone().into(),
                    focus: overlay.read(cx).focus.clone(),
                    beside: None,
                });
                ws.update(cx, |ws, cx| ws.set_center_overlay(overlay, window, cx));
            });
            vcx.run_until_parked();
        };
        cover(vcx, true);
        cover(vcx, false);
        assert!(field_focused(vcx, "Editor"));
        cover(vcx, true);
        let overlay_field = overlay.read_with(vcx, |overlay, _| overlay.field.clone());
        vcx.update(|window, cx| window.focus(&overlay_field, cx));
        vcx.run_until_parked();
        cover(vcx, false);
        assert_eq!(focused_panel(vcx).as_deref(), Some("grid"));
        assert!(field_focused(vcx, "grid"));
    }

    #[test]
    fn only_the_panel_asked_for_shows_beside_an_overlay() {
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(width), px(height)))
        };
        let room = at(0.0, 0.0, 960.0, 746.0);
        let group = at(0.0, 0.0, 448.0, 578.0);
        let Cover { overlay, blank, .. } = Cover::beside(room, group);
        assert_eq!(overlay, at(448.0, 0.0, 512.0, 746.0));
        assert_eq!(blank, [at(0.0, 578.0, 960.0, 168.0)]);
    }

    #[gpui::test]
    fn a_panel_asked_for_behind_an_overlay_stays_beside_it_until_it_closes(
        cx: &mut TestAppContext,
    ) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let split = [("video", 500.0), ("Grid", 300.0)].into_iter().fold(
                    crate::DockLayout::v_split(),
                    |split, (name, height)| {
                        let view = panels.get(name).unwrap().panel_view();
                        split.child(
                            crate::DockLayout::tabs().panel_view(view, cx),
                            Some(px(height)),
                        )
                    },
                );
                area.set_center(split, window, cx);
            },
            cx,
        );
        vcx.simulate_resize(gpui::size(px(1000.0), px(800.0)));
        vcx.run_until_parked();
        let cover = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                let view = cx.new(|cx| StubPanel {
                    name: "home",
                    focus: cx.focus_handle(),
                    heard: Rc::default(),
                });
                let overlay = CenterOverlay {
                    focus: view.read(cx).focus.clone(),
                    view: view.into(),
                    beside: None,
                };
                ws.update(cx, |ws, cx| {
                    ws.set_center_overlay(Some(overlay), window, cx)
                });
            });
            vcx.run_until_parked();
        };
        let state = |vcx: &gpui::VisualTestContext| {
            ws.read_with(vcx, |ws, cx| {
                (
                    ws.is_covered("Grid", cx),
                    ws.cover(cx).map(|cover| cover.overlay),
                )
            })
        };
        let ask = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                ws.update(cx, |ws, cx| {
                    ws.show_panel("Grid", window, cx).unwrap();
                    ws.uncover_panel("Grid", cx);
                });
            });
            vcx.run_until_parked();
        };
        ask(vcx);
        cover(vcx);
        assert_eq!(state(vcx), (true, None));

        ask(vcx);
        let (covered, part) = state(vcx);
        let part = part.expect("room for the panel");
        assert!(!covered);
        assert_eq!(part.origin, Point::default());
        assert_eq!(part.size.width, px(1000.0));
        assert!(
            (f32::from(part.size.height) - 500.0).abs() < 2.0,
            "{part:?}"
        );
        assert!(ws.read_with(vcx, |ws, cx| ws.is_covered("video", cx)));

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| ws.hide_panel("Grid", window, cx).unwrap());
        });
        assert_eq!(state(vcx), (false, None));
        vcx.update(|window, cx| {
            let grid = ws.read(cx).catalog.get("Grid").unwrap();
            DockWorkspace::dock_in_place(&ws, &grid, window, cx);
        });
        ask(vcx);
        assert!(state(vcx).1.is_some());
        cover(vcx);
        assert_eq!(state(vcx), (true, None));
    }

    pub(crate) fn video_and_editor(
        arrange: impl Fn(&mut DockArea, &PanelCatalog, &mut Window, &mut Context<DockArea>) + 'static,
        cx: &mut TestAppContext,
    ) -> (Entity<DockWorkspace>, &mut gpui::VisualTestContext) {
        cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            for name in ["video", "Editor", "Grid"] {
                let panel = cx.new(|cx| FieldPanel {
                    name,
                    focus: cx.focus_handle(),
                    field: cx.focus_handle(),
                    header_field: None,
                });
                catalog.insert(DockPanelEntry::new(DockPanelMeta::new(name, name), panel));
            }
            let panels = catalog.clone();
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |area, cx| arrange(area, &panels, window, cx));
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 2400.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        })
    }

    #[gpui::test]
    fn side_bar_icons_are_dragged_to_a_new_place(cx: &mut TestAppContext) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let view = panels.get("Editor").unwrap().panel_view();
                area.add_panel_view(view, DockPlacement::Center, None, window, cx);
            },
            cx,
        );
        vcx.simulate_resize(gpui::size(px(1600.0), px(800.0)));
        let dragged_out = Rc::new(RefCell::new(Vec::new()));
        vcx.update(|_, cx| {
            ws.update(cx, |ws, cx| {
                for name in ["Agent", "Search", "Styles", "Log"] {
                    let panel = cx.new(|cx| StubPanel {
                        name,
                        focus: cx.focus_handle(),
                        heard: Rc::default(),
                    });
                    let meta = DockPanelMeta::new(name, name);
                    ws.catalog.insert(DockPanelEntry::new(meta, panel));
                }
                let bars = ["Search", "Styles", "Log"];
                let bars = SideBarFrameState::with_defaults(&["Agent"], &bars, 2400.0);
                ws.set_sidebars(bars, cx);
            });
            let out = Rc::clone(&dragged_out);
            cx.subscribe(&ws, move |_, event: &DockWorkspaceEvent, _| {
                if let DockWorkspaceEvent::DraggedOutOfSideBar { panel_name } = event {
                    out.borrow_mut().push(panel_name.clone());
                }
            })
            .detach();
        });
        vcx.run_until_parked();
        let strips = ws.read_with(vcx, |ws, _| ws.a11y.header.side_bar_strips.borrow().clone());
        let icon = |edge: u64, ix: usize| {
            strips[&edge].origin + point(px(16.0 + ix as f32 * 28.0), px(15.0))
        };
        let drag = |from, to, vcx: &mut gpui::VisualTestContext| {
            let none = gpui::Modifiers::default();
            vcx.simulate_mouse_down(from, MouseButton::Left, none);
            vcx.simulate_mouse_move(from + point(px(6.0), px(0.0)), MouseButton::Left, none);
            vcx.simulate_mouse_move(to, MouseButton::Left, none);
            vcx.simulate_mouse_up(to, MouseButton::Left, none);
            vcx.run_until_parked();
            ws.read_with(vcx, |ws, _| {
                let bars = ws.sidebars();
                [&bars.left, &bars.right].map(|bar| (bar.panels.join(" "), bar.active.clone()))
            })
        };
        let bar = |panels: &str, shown: &str| (panels.to_owned(), Some(shown.to_owned()));
        let (left, right) = (0, 1);
        let past_end = icon(right, 5);

        assert_eq!(
            drag(icon(right, 0), past_end, vcx),
            [bar("Agent", "Agent"), bar("Styles Log Search", "Search")]
        );
        assert_eq!(
            drag(
                icon(right, 2),
                icon(left, 0) - point(px(10.0), px(0.0)),
                vcx
            ),
            [bar("Search Agent", "Search"), bar("Styles Log", "Log")]
        );
        let below_the_strip = icon(left, 0) + point(px(0.0), px(300.0));
        let unchanged = [bar("Search Agent", "Search"), bar("Styles Log", "Log")];
        assert_eq!(drag(icon(right, 0), below_the_strip, vcx), unchanged);
        assert!(dragged_out.borrow().is_empty());

        drag(icon(right, 0), point(px(800.0), px(400.0)), vcx);
        assert_eq!(*dragged_out.borrow(), ["Styles"]);

        vcx.update(|window, cx| {
            let area = ws.read(cx).dock_area.clone();
            area.update(cx, |area, cx| area.set_locked(true, window, cx));
        });
        vcx.run_until_parked();
        assert_eq!(drag(icon(left, 0), past_end, vcx), unchanged, "locked");
    }

    #[gpui::test]
    fn a_side_column_goes_away_with_its_last_panel_and_comes_back_as_wide(cx: &mut TestAppContext) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let mut add = |name, placement| {
                    let view = panels.get(name).unwrap().panel_view();
                    area.add_panel_view(view, placement, None, window, cx);
                };
                add("Editor", DockPlacement::Center);
                add("video", DockPlacement::Left);
            },
            cx,
        );
        let columns = |vcx: &gpui::VisualTestContext| {
            ws.read_with(vcx, |ws, cx| {
                let area = ws.dock_area.read(cx);
                [DockPlacement::Center, DockPlacement::Left]
                    .map(|at| area.layout(at).map(|tree| tree.panels().count()))
            })
        };
        assert_eq!(columns(vcx), [Some(1), Some(1)]);
        let area = ws.read_with(vcx, |ws, _| ws.dock_area.clone());
        vcx.update(|window, cx| {
            area.update(cx, |area, cx| {
                area.set_dock_size(DockPlacement::Left, px(420.0), window, cx);
            });
            ws.update(cx, |ws, cx| ws.close_panel("video", window, cx).unwrap());
        });
        assert_eq!(columns(vcx), [Some(1), None]);

        vcx.update(|window, cx| {
            let video = ws.read(cx).catalog.get("video").unwrap();
            DockWorkspace::dock_in_place(&ws, &video, window, cx);
        });
        assert_eq!(columns(vcx), [Some(1), Some(1)]);
        let width = area.read_with(vcx, |area, _| area.dock_size(DockPlacement::Left));
        assert_eq!(width, Some(px(420.0)));
    }

    #[gpui::test]
    fn crossing_borders_move_together_and_a_double_click_evens_out_the_panels(
        cx: &mut TestAppContext,
    ) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let group = |name| {
                    let view = panels.get(name).unwrap().panel_view();
                    crate::DockLayout::tabs().panel_view(view, cx)
                };
                let column = crate::DockLayout::v_split()
                    .child(group("Editor"), Some(px(300.0)))
                    .child(group("Grid"), Some(px(500.0)));
                let split = crate::DockLayout::h_split()
                    .child(group("video"), Some(px(400.0)))
                    .child(column, Some(px(800.0)));
                area.set_center(split, window, cx);
            },
            cx,
        );
        vcx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
        vcx.run_until_parked();
        let slots = |vcx: &gpui::VisualTestContext| {
            ws.read_with(vcx, |ws, cx| {
                let center = ws.dock_area.read(cx).dump(cx).center;
                [&center, &center.children[1]].map(|split| match &split.info {
                    PanelInfo::Stack { sizes, .. } => {
                        sizes.iter().map(|size| f32::from(*size).round()).collect()
                    }
                    _ => Vec::new(),
                })
            })
        };
        assert_eq!(slots(vcx), [vec![400.0, 800.0], vec![300.0, 500.0]]);

        let none = gpui::Modifiers::default();
        vcx.simulate_mouse_down(point(px(400.0), px(300.0)), MouseButton::Left, none);
        for to in [point(px(420.0), px(310.0)), point(px(500.0), px(360.0))] {
            vcx.simulate_mouse_move(to, MouseButton::Left, none);
        }
        vcx.simulate_mouse_up(point(px(500.0), px(360.0)), MouseButton::Left, none);
        vcx.run_until_parked();
        assert_eq!(slots(vcx), [vec![500.0, 700.0], vec![360.0, 440.0]]);

        vcx.simulate_event(gpui::MouseDownEvent {
            position: point(px(500.0), px(700.0)),
            modifiers: none,
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        vcx.run_until_parked();
        assert_eq!(slots(vcx), [vec![600.0, 600.0], vec![360.0, 440.0]]);
    }

    fn middle_split_sizes(
        ws: &Entity<DockWorkspace>,
        vcx: &mut gpui::VisualTestContext,
    ) -> Vec<Option<f32>> {
        ws.read_with(vcx, |ws, cx| {
            let tree = ws.dock_area.read(cx).layout(DockPlacement::Center);
            let PaneRef::Split { sizes, .. } = tree.unwrap().root().kind() else {
                panic!("a split");
            };
            sizes
                .iter()
                .map(|size| size.map(|size| f32::from(size).round()))
                .collect()
        })
    }

    #[gpui::test]
    fn a_restored_layout_keeps_its_widths_when_a_side_bar_closes_with_it(cx: &mut TestAppContext) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let group = |name| {
                    let view = panels.get(name).unwrap().panel_view();
                    crate::DockLayout::tabs().panel_view(view, cx)
                };
                let split = crate::DockLayout::h_split()
                    .child(group("video"), Some(px(880.0)))
                    .child(group("Editor"), Some(px(420.0)));
                area.set_center(split, window, cx);
            },
            cx,
        );
        vcx.simulate_resize(gpui::size(px(1300.0), px(800.0)));
        vcx.update(|window, cx| {
            let catalog = ws.read(cx).catalog().clone();
            crate::register_catalog_panels(&catalog, |_, _, _, _| None, cx);
            ws.update(cx, |ws, cx| {
                let least = Some(gpui::size(px(400.0), px(100.0)));
                ws.set_panel_min_size("Editor", least, window, cx);
            });
        });
        vcx.run_until_parked();
        let saved = vcx.update(|_, cx| DockWorkspace::save_layout_json(&ws, cx).unwrap());
        let mut bars = SideBarFrameState::with_defaults(&["Grid"], &[], 2400.0);
        ws.update(vcx, |ws, cx| ws.set_sidebars(bars.clone(), cx));
        vcx.run_until_parked();
        assert_ne!(middle_split_sizes(&ws, vcx), [Some(880.0), Some(420.0)]);

        bars.left.open = false;
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.set_sidebars(bars, cx);
                ws.restore_layout_json(&saved, false, None, window, cx)
                    .detach();
            });
        });
        vcx.run_until_parked();
        assert_eq!(middle_split_sizes(&ws, vcx), [Some(880.0), Some(420.0)]);
    }

    #[gpui::test]
    fn panels_keep_their_minimum_width_when_the_middle_gets_another_width(cx: &mut TestAppContext) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let group = |name| {
                    let view = panels.get(name).unwrap().panel_view();
                    crate::DockLayout::tabs().panel_view(view, cx)
                };
                let split = crate::DockLayout::h_split()
                    .child(group("video"), Some(px(560.0)))
                    .child(group("Editor"), Some(px(400.0)));
                area.set_center(split, window, cx);
            },
            cx,
        );
        let widths = |width: f32, vcx: &mut gpui::VisualTestContext| {
            vcx.simulate_resize(gpui::size(px(width), px(800.0)));
            vcx.run_until_parked();
            middle_split_sizes(&ws, vcx)
        };
        widths(960.0, vcx);
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let least = |width| Some(gpui::size(px(width), px(100.0)));
                ws.set_panel_min_size("video", least(462.0), window, cx);
                ws.set_panel_min_size("Editor", least(402.0), window, cx);
            });
        });
        let editor = ws.read_with(vcx, |ws, _| ws.panel_least_size("Editor").unwrap().width);
        let editor = f32::from(editor);
        for width in [960.0, 900.0, 885.0] {
            assert_eq!(
                widths(width, vcx),
                [Some(width - editor), Some(editor)],
                "{width}"
            );
        }
    }

    #[gpui::test]
    fn the_least_dock_size_is_known_while_a_panel_draws(cx: &mut TestAppContext) {
        let mut video = None;
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            let panel = cx.new(|cx| StubPanel {
                name: "video",
                focus: cx.focus_handle(),
                heard: Rc::default(),
            });
            video = Some(panel.clone());
            let entry = DockPanelEntry::new(DockPanelMeta::new("video", "video"), panel);
            let view = entry.panel_view();
            catalog.insert(entry);
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |a, cx| {
                        a.add_panel_view(view, DockPlacement::Bottom, None, window, cx);
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 2400.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        let least = vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let body = gpui::size(px(462.0), px(200.0));
                ws.set_panel_min_size("video", Some(body), window, cx);
            });
            video.unwrap().update(cx, |_, cx| {
                [DockPlacement::Bottom, DockPlacement::Left]
                    .map(|placement| ws.read(cx).dock_min_extent(placement, cx))
            })
        });
        assert_eq!(least, [px(200.0 + DOCK_HEADER_HEIGHT), px(0.0)]);
    }

    #[gpui::test]
    fn double_clicks_and_the_panel_menu_float_and_dock_like_kddw(cx: &mut TestAppContext) {
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            for name in ["video", "grid", "Styles", "Search"] {
                let panel = cx.new(|cx| StubPanel {
                    name,
                    focus: cx.focus_handle(),
                    heard: Rc::default(),
                });
                catalog.insert(DockPanelEntry::new(DockPanelMeta::new(name, name), panel));
            }
            crate::panel::register_catalog_panels(&catalog, |_, _, _, _| None, cx);
            let panels = catalog.clone();
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |area, cx| {
                        let mut split = crate::DockLayout::v_split();
                        for name in ["video", "grid"] {
                            let view = panels.get(name).unwrap().panel_view();
                            split =
                                split.child(crate::DockLayout::tabs().panel_view(view, cx), None);
                        }
                        area.set_center(split, window, cx);
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&["Styles", "Search"], &[], 2400.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        vcx.run_until_parked();
        let double_click = |vcx: &mut gpui::VisualTestContext, name: &str| {
            vcx.update(|window, cx| {
                DockWorkspace::handle_header_double_click(&ws, name, window, cx).detach();
            });
            vcx.run_until_parked();
        };
        let menu = |vcx: &mut gpui::VisualTestContext, name: &str| {
            vcx.update(|window, cx| {
                DockWorkspace::toggle_floating(&ws, name, window, cx).detach();
            });
            vcx.run_until_parked();
        };
        let shares_float_with = |vcx: &mut gpui::VisualTestContext, name: &str| {
            ws.read_with(vcx, |ws, cx| {
                ws.floating_host().read(cx).floating_group_panels(name)
            })
        };
        let side_bar = |vcx: &mut gpui::VisualTestContext| {
            ws.read_with(vcx, |ws, _| {
                ws.sidebars().slot(SideBarEdge::Left).panels.clone()
            })
        };

        menu(vcx, "Styles");
        assert_eq!(shares_float_with(vcx, "Styles"), ["Styles"]);
        double_click(vcx, "Styles");
        assert!(shares_float_with(vcx, "Styles").is_empty());
        assert_eq!(
            side_bar(vcx),
            ["Search"],
            "a double-click docks beside the panels"
        );
        assert!(ws.read_with(vcx, |ws, cx| ws.is_panel_shown("Styles", cx)));

        menu(vcx, "Search");
        assert!(side_bar(vcx).is_empty());
        menu(vcx, "Search");
        assert!(shares_float_with(vcx, "Search").is_empty());
        assert_eq!(
            side_bar(vcx),
            ["Search"],
            "the menu docks into the side bar"
        );

        double_click(vcx, "video");
        vcx.update(|window, cx| {
            let host = ws.read(cx).floating_host().clone();
            host.update(cx, |host, cx| {
                host.pair_floating_panels("video", "grid", window, cx)
                    .expect("grid joins video's window");
            });
        });
        vcx.run_until_parked();
        assert_eq!(shares_float_with(vcx, "grid").len(), 2);

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| ws.show_panel("video", window, cx))
                .expect("shown");
        });
        vcx.run_until_parked();
        let (docked, front) = ws.read_with(vcx, |ws, cx| {
            let host = ws.floating_host().read(cx);
            let float = host.floating_window("video").expect("still floating");
            let record = host.floating_window_record(float.window_id()).unwrap();
            let mut front = Vec::new();
            collect_active_panels(&record.area.read(cx).dump(cx).center, &mut front);
            let docked = format!("{:?}", ws.dock_area.read(cx).dump(cx));
            (docked.contains("\"video\""), front)
        });
        assert!(!docked, "showing a floating panel docks no second one");
        assert_eq!(front, ["video"]);
        double_click(vcx, "grid");
        assert_eq!(shares_float_with(vcx, "grid"), ["grid"]);
        assert_eq!(shares_float_with(vcx, "video"), ["video"]);
    }

    #[test]
    fn slots_below_their_minimum_take_room_from_the_nearest_siblings() {
        assert_eq!(
            fit_sizes(&[422.0, 538.0], &[475.0, 328.0]),
            Some(vec![475.0, 485.0])
        );
        assert_eq!(
            fit_sizes(&[100.0, 250.0, 300.0], &[200.0, 200.0, 100.0]),
            Some(vec![200.0, 200.0, 250.0])
        );
        assert_eq!(fit_sizes(&[300.0, 300.0], &[200.0, 200.0]), None);
        assert_eq!(
            fit_sizes(&[100.0, 210.0], &[200.0, 200.0]),
            Some(vec![110.0, 200.0])
        );
    }

    struct OccludingOverlay {
        focus: FocusHandle,
    }

    impl Render for OccludingOverlay {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("test-home-overlay")
                .track_focus(&self.focus)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .occlude()
                .size_full()
        }
    }

    struct BoundsPanel {
        name: &'static str,
        focus: FocusHandle,
        bounds: Rc<Cell<Bounds<Pixels>>>,
    }

    impl EventEmitter<PanelEvent> for BoundsPanel {}

    impl Focusable for BoundsPanel {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for BoundsPanel {
        fn panel_name(&self) -> &'static str {
            self.name
        }
    }

    impl Panel for BoundsPanel {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.name
        }
    }

    impl Render for BoundsPanel {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let bounds_slot = Rc::clone(&self.bounds);
            div().size_full().track_focus(&self.focus).child(
                canvas(move |bounds, _, _| bounds_slot.set(bounds), |_, _, _, _| {}).size_full(),
            )
        }
    }

    struct TopBarHost {
        top_bar_clicks: Rc<Cell<usize>>,
        workspace: Entity<DockWorkspace>,
    }

    impl Render for TopBarHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let clicks = Rc::clone(&self.top_bar_clicks);
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(
                    div()
                        .id("test-top-bar")
                        .flex_none()
                        .w_full()
                        .h(px(30.0))
                        .on_mouse_down(MouseButton::Left, move |_, _, _| {
                            clicks.set(clicks.get() + 1);
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(self.workspace.clone()),
                )
        }
    }

    #[gpui::test]
    fn sidebars_and_exposed_splits_resize_across_an_occluding_center_overlay(
        cx: &mut TestAppContext,
    ) {
        let left_bounds = Rc::new(Cell::new(Bounds::default()));
        let right_bounds = Rc::new(Cell::new(Bounds::default()));
        let top_bar_clicks = Rc::new(Cell::new(0usize));
        let left_bounds_for_panel = Rc::clone(&left_bounds);
        let right_bounds_for_panel = Rc::clone(&right_bounds);
        let top_bar_clicks_for_host = Rc::clone(&top_bar_clicks);
        let mut ws_slot = None;
        let (_host, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            for (name, bounds) in [
                ("video", Rc::new(Cell::new(Bounds::default()))),
                ("Editor", Rc::new(Cell::new(Bounds::default()))),
                ("Grid", Rc::new(Cell::new(Bounds::default()))),
                ("Explorer", Rc::new(Cell::new(Bounds::default()))),
                ("Agent", left_bounds_for_panel),
                ("Search", right_bounds_for_panel),
            ] {
                let panel = cx.new(|cx| BoundsPanel {
                    name,
                    focus: cx.focus_handle(),
                    bounds,
                });
                catalog.insert(DockPanelEntry::new(DockPanelMeta::new(name, name), panel));
            }
            let panels = catalog.clone();
            let ws = cx.new(|cx| {
                DockWorkspace::new(
                    "test-dock",
                    catalog,
                    move |area, window, cx| {
                        area.update(cx, |area, cx| {
                            let group = |name| {
                                let view = panels.get(name).unwrap().panel_view();
                                crate::DockLayout::tabs().panel_view(view, cx)
                            };
                            let split = crate::DockLayout::h_split()
                                .child(group("video"), Some(px(560.0)))
                                .child(group("Editor"), Some(px(440.0)));
                            area.set_center(split, window, cx);
                        });
                        WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                    },
                    SideBarFrameState::with_defaults(&["Agent"], &["Search"], 2400.0),
                    FloatingWindowConfig::default(),
                    window,
                    cx,
                )
            });
            ws_slot = Some(ws.clone());
            TopBarHost {
                top_bar_clicks: top_bar_clicks_for_host,
                workspace: ws,
            }
        });
        let ws = ws_slot.expect("workspace");

        let changed = Rc::new(Cell::new(0usize));
        vcx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
        vcx.update(|window, cx| {
            let changed_slot = Rc::clone(&changed);
            cx.subscribe(&ws, move |_, event: &DockWorkspaceEvent, _| {
                if matches!(event, DockWorkspaceEvent::SideBarsChanged) {
                    changed_slot.set(changed_slot.get() + 1);
                }
            })
            .detach();
            ws.update(cx, |ws, cx| {
                ws.set_panel_min_size("video", Some(gpui::size(px(462.0), px(160.0))), window, cx);
                ws.set_panel_min_size("Editor", Some(gpui::size(px(402.0), px(160.0))), window, cx);
                let home = cx.new(|cx| OccludingOverlay {
                    focus: cx.focus_handle(),
                });
                let overlay = CenterOverlay {
                    focus: home.read(cx).focus.clone(),
                    view: home.into(),
                    beside: None,
                };
                ws.set_center_overlay(Some(overlay), window, cx);
            });
        });
        vcx.run_until_parked();

        let none = gpui::Modifiers::default();
        let drag_x = |vcx: &mut gpui::VisualTestContext, from_x: f32, steps: &[f32]| {
            vcx.simulate_mouse_down(point(px(from_x), px(230.0)), MouseButton::Left, none);
            for &x in steps {
                vcx.simulate_mouse_move(point(px(x), px(230.0)), MouseButton::Left, none);
                vcx.run_until_parked();
            }
            let end_x = *steps.last().unwrap_or(&from_x);
            vcx.simulate_mouse_up(point(px(end_x), px(230.0)), MouseButton::Left, none);
            vcx.run_until_parked();
        };

        let before_left_body = left_bounds.get().size.width;
        assert!(
            before_left_body > px(300.0),
            "left sidebar starts at default width: {before_left_body:?}"
        );

        let before_changes = changed.get();
        drag_x(vcx, 323.0, &[363.0, 403.0]);
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().left.width), 400.0);
        assert!(ws.read_with(vcx, |ws, _| ws.sidebars().left.open));
        assert!(
            left_bounds.get().size.width > before_left_body + px(70.0),
            "retained sidebar panel must resize during drag: {:?}",
            left_bounds.get()
        );
        assert_eq!(changed.get(), before_changes + 1);

        drag_x(vcx, 398.0, &[338.0]);
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().left.width), 340.0);
        drag_x(vcx, 342.0, &[260.0, 200.0]);
        assert!(!ws.read_with(vcx, |ws, _| ws.sidebars().left.open));
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().left.width), 258.0);
        assert_eq!(changed.get(), before_changes + 3);

        ws.update(vcx, |ws, cx| {
            ws.sidebars_mut().left.open = true;
            ws.sidebars_mut().left.width = 320.0;
            cx.notify();
        });
        vcx.run_until_parked();
        let before_right_body = right_bounds.get().size.width;
        let before_changes = changed.get();
        drag_x(
            vcx,
            1200.0 - 320.0 - 3.0,
            &[1200.0 - 370.0 - 3.0, 1200.0 - 420.0 - 3.0],
        );
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().right.width), 420.0);
        assert!(
            right_bounds.get().size.width > before_right_body + px(90.0),
            "retained right sidebar panel must resize during drag: {:?}",
            right_bounds.get()
        );
        assert_eq!(changed.get(), before_changes + 1);

        drag_x(vcx, 1200.0 - 420.0 + 2.0, &[1200.0 - 360.0 + 2.0]);
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().right.width), 360.0);
        assert_eq!(changed.get(), before_changes + 2);

        let before_out_changes = changed.get();
        vcx.simulate_mouse_down(
            point(px(1200.0 - 360.0 - 3.0), px(230.0)),
            MouseButton::Left,
            none,
        );
        vcx.simulate_mouse_move(
            point(px(1200.0 - 390.0 - 3.0), px(-20.0)),
            MouseButton::Left,
            none,
        );
        vcx.simulate_mouse_up(
            point(px(1200.0 - 390.0 - 3.0), px(-20.0)),
            MouseButton::Left,
            none,
        );
        vcx.run_until_parked();
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().right.width), 390.0);
        assert_eq!(changed.get(), before_out_changes + 1);
        assert!(ws.read_with(vcx, |ws, _| ws.sidebar_resize.is_none()));

        ws.update(vcx, |ws, cx| ws.set_rtl(true, cx));
        vcx.run_until_parked();
        drag_x(vcx, 393.0, &[423.0]);
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().right.width), 420.0);
        drag_x(vcx, 1200.0 - 320.0 - 3.0, &[1200.0 - 370.0 - 3.0]);
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().left.width), 370.0);

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.set_rtl(false, cx);
                ws.set_center_overlay(None, window, cx);
            });
        });
        vcx.run_until_parked();
        assert!(
            left_bounds.get().size.width < px(260.0),
            "uncovering dock panels restores document minimum clamping: {:?}",
            left_bounds.get()
        );

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.set_panel_min_size("Editor", None, window, cx);
                ws.sidebars_mut().left.open = false;
                ws.sidebars_mut().right.open = true;
                ws.sidebars_mut().right.width = 320.0;
                cx.notify();
            });
        });
        vcx.run_until_parked();

        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let panels = ws.catalog.clone();
                let area = ws.dock_area.clone();
                area.update(cx, |area, cx| {
                    let group = |name| {
                        let view = panels.get(name).unwrap().panel_view();
                        crate::DockLayout::tabs().panel_view(view, cx)
                    };
                    let right = crate::DockLayout::v_split()
                        .child(group("Editor"), Some(px(500.0)))
                        .child(group("Grid"), Some(px(270.0)));
                    let split = crate::DockLayout::h_split()
                        .child(group("Explorer"), Some(px(260.0)))
                        .child(right, Some(px(620.0)));
                    area.set_center(split, window, cx);
                });
                let home = cx.new(|cx| OccludingOverlay {
                    focus: cx.focus_handle(),
                });
                let overlay = CenterOverlay {
                    focus: home.read(cx).focus.clone(),
                    view: home.into(),
                    beside: Some("Explorer"),
                };
                ws.set_center_overlay(Some(overlay), window, cx);
            });
        });
        vcx.run_until_parked();

        let initial_inset = ws
            .read_with(vcx, |ws, cx| ws.overlay_inset(cx))
            .expect("Explorer beside Home");
        assert!(
            (f32::from(initial_inset) - 260.0).abs() < 2.0,
            "{initial_inset:?}"
        );

        let before_top_clicks = top_bar_clicks.get();
        vcx.simulate_mouse_down(point(initial_inset, px(28.0)), MouseButton::Left, none);
        vcx.simulate_mouse_up(point(initial_inset, px(28.0)), MouseButton::Left, none);
        vcx.run_until_parked();
        assert_eq!(
            top_bar_clicks.get(),
            before_top_clicks + 1,
            "exposed border hitbox must not protrude above middle into the tab bar"
        );

        let right_split_heights = |vcx: &mut gpui::VisualTestContext| {
            ws.read_with(vcx, |ws, cx| {
                let center = ws.dock_area.read(cx).dump(cx).center;
                match &center.children[1].info {
                    PanelInfo::Stack { sizes, .. } => sizes
                        .iter()
                        .map(|s| f32::from(*s).round())
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                }
            })
        };
        let hidden_before = right_split_heights(vcx);
        vcx.simulate_mouse_down(point(px(450.0), px(530.0)), MouseButton::Left, none);
        vcx.simulate_mouse_move(point(px(450.0), px(570.0)), MouseButton::Left, none);
        vcx.simulate_mouse_move(point(px(450.0), px(610.0)), MouseButton::Left, none);
        vcx.simulate_mouse_up(point(px(450.0), px(610.0)), MouseButton::Left, none);
        vcx.run_until_parked();
        assert_eq!(
            right_split_heights(vcx),
            hidden_before,
            "hidden split behind Home must stay unexposed"
        );

        let start_x = f32::from(initial_inset) + 3.0;
        vcx.simulate_mouse_down(point(px(start_x), px(230.0)), MouseButton::Left, none);
        vcx.simulate_mouse_move(
            point(px(start_x + 20.0), px(230.0)),
            MouseButton::Left,
            none,
        );
        vcx.simulate_mouse_move(
            point(px(start_x + 80.0), px(230.0)),
            MouseButton::Left,
            none,
        );
        vcx.simulate_mouse_up(
            point(px(start_x + 80.0), px(230.0)),
            MouseButton::Left,
            none,
        );
        vcx.run_until_parked();

        let resized_inset = ws
            .read_with(vcx, |ws, cx| ws.overlay_inset(cx))
            .expect("Explorer still beside Home");
        assert!(
            (f32::from(resized_inset) - 340.0).abs() < 2.0,
            "expected Explorer width ~340, got {resized_inset:?}"
        );

        ws.update(vcx, |ws, cx| ws.uncover_panel("Grid", cx));
        vcx.run_until_parked();
        let cover_before = ws
            .read_with(vcx, |ws, cx| ws.cover(cx).map(|cover| cover.overlay))
            .expect("Cover::beside active");
        let split_y = 30.0 + f32::from(cover_before.size.height);
        vcx.simulate_mouse_down(point(px(500.0), px(split_y - 3.0)), MouseButton::Left, none);
        vcx.simulate_mouse_move(
            point(px(500.0), px(split_y + 17.0)),
            MouseButton::Left,
            none,
        );
        vcx.simulate_mouse_move(
            point(px(500.0), px(split_y + 37.0)),
            MouseButton::Left,
            none,
        );
        vcx.simulate_mouse_up(
            point(px(500.0), px(split_y + 37.0)),
            MouseButton::Left,
            none,
        );
        vcx.run_until_parked();
        let cover_after = ws
            .read_with(vcx, |ws, cx| ws.cover(cx).map(|cover| cover.overlay))
            .expect("Cover::beside still active");
        assert!(
            (f32::from(cover_after.size.height - cover_before.size.height) - 40.0).abs() < 2.0,
            "Cover::beside exposed border should move +40px: before={cover_before:?} after={cover_after:?}"
        );

        let before_changes = changed.get();
        drag_x(vcx, 1200.0 - 320.0 - 3.0, &[1200.0 - 380.0 - 3.0]);
        assert_eq!(ws.read_with(vcx, |ws, _| ws.sidebars().right.width), 380.0);
        assert_eq!(changed.get(), before_changes + 1);
    }

    #[gpui::test]
    fn set_panel_titles_updates_both_catalog_and_unbuilt_panel_metas(cx: &mut TestAppContext) {
        let (ws, vcx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            let catalog = PanelCatalog::new();
            let built_grid = cx.new(|cx| StubPanel {
                name: "Grid",
                focus: cx.focus_handle(),
                heard: Rc::default(),
            });
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new("Grid", "ตารางบรรทัด"),
                built_grid,
            ));
            let cat_for_init = catalog.clone();
            let mut workspace = DockWorkspace::new(
                "i18n-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |a, cx| {
                        a.add_panel_view(
                            cat_for_init.get("Grid").unwrap().panel_view(),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        );
                    });
                    WorkspaceEnvelope::new("editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &["Styles"], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            );
            workspace.set_panel_builder(
                Rc::new(|_, _, _| None),
                [
                    DockPanelMeta::new("Grid", "ตารางบรรทัด"),
                    DockPanelMeta::new("Styles", "สไตล์"),
                    DockPanelMeta::new("Original", "ข้อความต้นฉบับ"),
                    DockPanelMeta::new("History", "ประวัติ"),
                ],
            );
            workspace
        });

        ws.update(vcx, |ws, cx| {
            assert_eq!(ws.panel_meta("Styles").unwrap().title.as_ref(), "สไตล์");
            ws.set_panel_titles(
                [
                    ("Grid".to_owned(), SharedString::from("Subtitle Grid")),
                    ("Styles".to_owned(), SharedString::from("Styles")),
                    ("Original".to_owned(), SharedString::from("Original")),
                    ("History".to_owned(), SharedString::from("History")),
                ],
                cx,
            );
        });
        vcx.run_until_parked();

        ws.read_with(vcx, |ws, _| {
            for (name, expected) in [
                ("Grid", "Subtitle Grid"),
                ("Styles", "Styles"),
                ("Original", "Original"),
                ("History", "History"),
            ] {
                let meta = ws.panel_meta(name).expect("panel meta");
                assert_eq!(meta.title.as_ref(), expected);
                assert!(
                    !meta
                        .title
                        .chars()
                        .any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)),
                    "Thai leaked in {name}: {}",
                    meta.title
                );
            }
        });
    }
}
