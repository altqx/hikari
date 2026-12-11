use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Task, Window, div,
};
use gpui_component::h_flex;

use crate::chrome::{DockA11yShared, DockLabels, DockPalette, create_dock_area_accessible};
use crate::envelope::{
    DEFAULT_MAX_PANELS, ENVELOPE_SCHEMA_VERSION, RestoreOutcome, WorkspaceEnvelope,
};
use crate::error::DockError;
use crate::floating::{FloatingHost, FloatingWindowConfig};
use crate::panel::{
    DockArea, DockPlacement, DockSkin, PanelCatalog, register_window_catalog,
    unregister_window_catalog,
};
use crate::sidebars::{SideBarEdge, SideBarFrameState};
use crate::tabs::{TabLayoutController, TabSwitchOutcome};

/// High-level per-window docking coordinator combining [`DockArea`], [`FloatingHost`],
/// [`TabLayoutController`] (ADR 0020), [`SideBarFrameState`] (ADR 0032), and DK4 layout locking.
pub struct DockWorkspace {
    dock_area: Entity<DockArea>,
    skin: Rc<DockSkin>,
    a11y: Rc<DockA11yShared>,
    catalog: PanelCatalog,
    floating_host: Entity<FloatingHost>,
    tabs: TabLayoutController,
    sidebars: SideBarFrameState,
    default_arrangement: WorkspaceEnvelope,
    labels: DockLabels,
    max_panels: usize,
}

impl DockWorkspace {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<SharedString>,
        catalog: PanelCatalog,
        initial_tab_id: u64,
        build_initial: impl FnOnce(&Entity<DockArea>, &mut Window, &mut App) -> WorkspaceEnvelope,
        translation_preset: WorkspaceEnvelope,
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
        let tabs = TabLayoutController::new(initial_tab_id, initial.clone(), translation_preset);

        cx.on_release(move |this: &mut Self, cx| {
            this.floating_host
                .update(cx, |host, cx| host.close_all_without_docking(cx));
            this.catalog.clear();
            unregister_window_catalog(main_window_id, cx);
        })
        .detach();

        Self {
            dock_area,
            skin,
            a11y,
            catalog,
            floating_host,
            tabs,
            sidebars,
            default_arrangement: initial,
            labels,
            max_panels: DEFAULT_MAX_PANELS,
        }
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

    pub fn tabs(&self) -> &TabLayoutController {
        &self.tabs
    }

    pub fn tabs_mut(&mut self) -> &mut TabLayoutController {
        &mut self.tabs
    }

    pub fn sidebars(&self) -> &SideBarFrameState {
        &self.sidebars
    }

    pub fn sidebars_mut(&mut self) -> &mut SideBarFrameState {
        &mut self.sidebars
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
        *self.a11y.open_menu_panel.borrow_mut() = panel;
        self.dock_area.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn open_menu_panel(&self) -> Option<String> {
        self.a11y.open_menu_panel.borrow().clone()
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
        let (preset, saved_layout, dock_area, floating_host) = {
            let state = ws.read(cx);
            let active = &state.tabs.active_tab().arrangement;
            (
                active.preset.clone(),
                active.saved_layout.clone(),
                state.dock_area.clone(),
                state.floating_host.clone(),
            )
        };
        let locked = dock_area.read(cx).is_locked();
        let dock = dock_area.read(cx).dump(cx);
        let floating = FloatingHost::dump_floating(&floating_host, cx);
        WorkspaceEnvelope {
            version: ENVELOPE_SCHEMA_VERSION,
            preset,
            saved_layout,
            locked,
            dock,
            floating,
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

        self.tabs.set_active_arrangement(target.clone());
        let restore_floating = FloatingHost::restore_floating(
            self.floating_host.clone(),
            target.floating,
            available,
            cx,
        );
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
        let host = ws.read(cx).floating_host.clone();
        FloatingHost::tear_out(host, panel_name, window, cx)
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

    pub fn switch_tab(
        &mut self,
        target_index: usize,
        available: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<TabSwitchOutcome, DockError>> {
        let task = self.tabs.switch_to(
            target_index,
            window,
            self.dock_area.clone(),
            self.floating_host.clone(),
            available,
            cx,
        );
        cx.notify();
        task
    }

    pub fn move_panel_to_sidebar(
        &mut self,
        panel_name: &str,
        edge: SideBarEdge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let result = self.sidebars.move_panel_to_sidebar(
            panel_name,
            edge,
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
}

impl Render for DockWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = DockPalette::from_app(cx);
        let window_width = f32::from(window.bounds().size.width);
        let ws = cx.entity();
        let on_click_icon = move |edge: SideBarEdge, name: String, _: &mut Window, cx: &mut App| {
            ws.update(cx, |this, cx| {
                this.sidebars.click_icon(edge, &name, window_width);
                cx.notify();
            });
        };

        let left_edge = self.sidebars.visual_left_edge();
        let right_edge = self.sidebars.visual_right_edge();
        let left_sb = self.sidebars.render_edge(
            left_edge,
            true,
            &self.catalog,
            &self.labels,
            on_click_icon.clone(),
            cx,
        );
        let right_sb = self.sidebars.render_edge(
            right_edge,
            false,
            &self.catalog,
            &self.labels,
            on_click_icon,
            cx,
        );

        h_flex()
            .size_full()
            .bg(palette.background)
            .text_color(palette.text)
            .child(left_sb)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.dock_area.clone()),
            )
            .child(right_sb)
    }
}
