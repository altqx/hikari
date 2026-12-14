use std::collections::HashMap;
use std::sync::Arc;

use std::rc::Rc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TitlebarOptions,
    Window, WindowDecorations, WindowId, WindowKind, WindowOptions, accesskit, div, point,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::{Root, v_flex};
use hikari_theme::{HikariTheme, IconBridge, UiFontStyled as _};

use crate::chrome::{DockLabels, DockPalette};
use crate::drag::{FloatingWindowMenuAction, ScaleSizeGuard};
use crate::envelope::{FloatingPanelState, SavedWindowBounds};
use crate::error::DockError;
use crate::geometry::{ResizeEdges, ScreenRect, resized_from};
use crate::group_header::{HEADER_FONT_SIZE, MenuRequester, TITLE_X};
use crate::header::{DOCK_HEADER_HEIGHT, DOCK_MENU_BUTTON_SIZE, DOCK_MENU_INSET, MenuTrigger};
use crate::panel::{
    DockArea, DockPanelEntry, DockPlacement, PANEL_BODY_MARGIN, PanelCatalog, find_panel_placement,
};

/// Callback invoked when an unhandled key event reaches a floating panel window's root.
///
/// Receives `(panel_name, event, main_window, floating_window, cx)` and returns `true` if handled.
pub type FloatingKeyHandler =
    Arc<dyn Fn(&str, &KeyDownEvent, AnyWindowHandle, &mut Window, &mut App) -> bool + Send + Sync>;

/// Drop-shadow margin (logical pixels) drawn around composited frameless floating windows.
pub const FLOATING_SHADOW_PX: i32 = 8;

/// Gap (logical pixels) between a floating header's title text and its menu button.
pub const FLOATING_TITLE_GAP_PX: i32 = 4;

/// Server-side window frame supplied by the platform window manager or Wayland compositor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SystemFrame {
    #[default]
    None,
    Border,
    TitleBar,
}

/// Determines which server-side frame a Wayland compositor provides from its advertised globals.
pub fn server_side_frame(globals: &[&str]) -> SystemFrame {
    let border_only = globals.iter().any(|g| {
        matches!(
            *g,
            "hyprland_surface_manager_v1" | "hyprland_focus_grab_manager_v1"
        )
    });
    if border_only {
        SystemFrame::Border
    } else {
        SystemFrame::TitleBar
    }
}

/// Computed chrome and frame geometry for one floating panel window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingChromeState {
    pub compositing: bool,
    pub system_frame: SystemFrame,
    pub multi_group: bool,
    pub tool_window: bool,
    pub frameless: bool,
    pub transparent_surface: bool,
    pub shadow_px: i32,
    pub content_inset_px: i32,
    pub title_mode: bool,
    pub system_title: bool,
    pub outer_title_visible: bool,
    pub inner_group_titles_visible: bool,
    pub menu_button_visible: bool,
    pub has_system_move_area: bool,
}

impl FloatingChromeState {
    /// Computes floating window chrome parameters from compositing state, server-side frame, and
    /// whether the floating window hosts multiple panel groups.
    pub const fn compute(compositing: bool, system_frame: SystemFrame, multi_group: bool) -> Self {
        let frameless = matches!(system_frame, SystemFrame::None);
        let shadow_px = if compositing && frameless {
            FLOATING_SHADOW_PX
        } else {
            0
        };
        let system_title = matches!(system_frame, SystemFrame::TitleBar);
        Self {
            compositing,
            system_frame,
            multi_group,
            tool_window: true,
            frameless,
            transparent_surface: compositing && frameless,
            shadow_px,
            content_inset_px: shadow_px + 1,
            title_mode: true,
            system_title,
            outer_title_visible: !system_title,
            inner_group_titles_visible: multi_group,
            menu_button_visible: true,
            has_system_move_area: false,
        }
    }

    /// Returns whether any server-side frame (`Border` or `TitleBar`) is active.
    pub const fn has_system_frame(self) -> bool {
        !matches!(self.system_frame, SystemFrame::None)
    }

    /// Right edge of the floating header's title text relative to `menu_button_x`.
    pub const fn title_right_edge(self, menu_button_x: i32) -> i32 {
        menu_button_x - FLOATING_TITLE_GAP_PX
    }
}

/// Builds a view drawn over each floating window's content, such as the window's context-menu host.
#[derive(Clone)]
pub struct FloatingOverlay(pub Rc<FloatingOverlayFn>);

pub type FloatingOverlayFn = dyn Fn(&mut Window, &mut App) -> AnyView;

impl std::fmt::Debug for FloatingOverlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FloatingOverlay")
    }
}

/// Configuration for floating panel windows spawned by [`FloatingHost`].
#[derive(Clone, Debug, Default)]
pub struct FloatingWindowConfig {
    pub labels: DockLabels,
    pub decorations: Option<WindowDecorations>,
    pub rtl: bool,
    pub overlay: Option<FloatingOverlay>,
}

/// Live runtime record for one torn-out floating panel window.
pub struct FloatingEntry {
    pub panel_name: String,
    pub entry: DockPanelEntry,
    pub last_placement: DockPlacement,
    pub window: AnyWindowHandle,
    pub last_bounds: SavedWindowBounds,
}

struct FloatingWindowView {
    panel_name: String,
    shell_id: ElementId,
    header_id: ElementId,
    menu_id: ElementId,
    pane_id: ElementId,
    title: SharedString,
    window_title: SharedString,
    entry: DockPanelEntry,
    host: Entity<FloatingHost>,
    overlay: Option<AnyView>,
    _host_obs: Option<gpui::Subscription>,
}

impl Render for FloatingWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._host_obs.is_none() {
            self._host_obs = Some(cx.observe(&self.host, |_, _, cx| cx.notify()));
        }
        let palette = DockPalette::from_app(cx);
        let (more_options, rtl, requester, expanded) = {
            let state = self.host.read(cx);
            (
                state.config.labels.more_options.clone(),
                state.config.rtl,
                state.menu_requester.clone(),
                state.open_menu.as_deref() == Some(self.panel_name.as_str()),
            )
        };
        let menu_icon = IconBridge::try_global(cx)
            .zip(HikariTheme::try_global(cx))
            .and_then(|(bridge, theme)| {
                bridge.icon_element(
                    "panel-menu",
                    px(16.0),
                    theme.resolved.roles.text(),
                    theme.resolved.roles.accent(),
                    rtl,
                    window,
                )
            });
        let panel_name_for_dclick = self.panel_name.clone();
        let panel_name_for_key = self.panel_name.clone();
        let host_for_dclick = self.host.clone();
        let host_for_key = self.host.clone();
        let window_width = window.viewport_size().width;
        let inset = (DOCK_HEADER_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0;
        let button_x = if rtl {
            px(DOCK_MENU_INSET)
        } else {
            window_width - px(DOCK_MENU_INSET + DOCK_MENU_BUTTON_SIZE)
        };
        let button_bounds = Bounds::new(
            point(button_x, px(inset)),
            size(px(DOCK_MENU_BUTTON_SIZE), px(DOCK_MENU_BUTTON_SIZE)),
        );

        let menu_button = {
            let requester = requester.clone();
            let name = self.panel_name.clone();
            div()
                .id(self.menu_id.clone())
                .role(accesskit::Role::Button)
                .aria_label(more_options)
                .aria_expanded(expanded)
                .absolute()
                .top(px(inset))
                .left(button_x)
                .size(px(DOCK_MENU_BUTTON_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(palette.radius)
                .hover(|s| s.bg(palette.hover))
                .children(menu_icon)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    if let Some(request) = requester.as_ref() {
                        request(
                            name.clone(),
                            MenuTrigger::MenuButtonClick,
                            event.position(),
                            Some(button_bounds),
                            window,
                            cx,
                        );
                    }
                })
        };

        let show_title = self.window_title != self.title;
        let name_for_menu = self.panel_name.clone();
        let header = div()
            .id(self.header_id.clone())
            .role(accesskit::Role::TitleBar)
            .aria_label(self.title.clone())
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(DOCK_HEADER_HEIGHT))
            .bg(palette.panel)
            .when(show_title, |header| {
                header.child(
                    div()
                        .absolute()
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .when(rtl, |d| d.right(px(TITLE_X)))
                        .when(!rtl, |d| d.left(px(TITLE_X)))
                        .text_size(px(HEADER_FONT_SIZE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text)
                        .child(self.title.clone()),
                )
            })
            .child(menu_button)
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                if event.click_count == 2
                    && !host_for_dclick.read(cx).dock_area.read(cx).is_locked()
                {
                    let _ = host_for_dclick
                        .update(cx, |host, cx| host.dock_back(&panel_name_for_dclick, cx));
                }
            })
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                if let Some(request) = requester.as_ref() {
                    request(
                        name_for_menu.clone(),
                        MenuTrigger::HeaderRightClick,
                        event.position,
                        None,
                        window,
                        cx,
                    );
                }
            });

        v_flex()
            .id(self.shell_id.clone())
            .relative()
            .size_full()
            .ui_font(cx)
            .bg(palette.panel)
            .text_color(palette.text)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let (handler, main_window) = {
                    let state = host_for_key.read(cx);
                    (state.key_handler.clone(), state.main_window)
                };
                if let Some(handler) = handler
                    && handler(&panel_name_for_key, event, main_window, window, cx)
                {
                    cx.stop_propagation();
                }
            })
            .child(header)
            .child(
                div()
                    .id(self.pane_id.clone())
                    .role(accesskit::Role::Pane)
                    .aria_label(self.title.clone())
                    .flex_1()
                    .min_h_0()
                    .p(px(PANEL_BODY_MARGIN))
                    .child(self.entry.any_view()),
            )
            .children(self.overlay.clone())
    }
}

/// Manages secondary `WindowKind::Floating` GPUI windows for torn-out panels belonging to one main window.
pub struct FloatingHost {
    main_window: AnyWindowHandle,
    dock_area: Entity<DockArea>,
    catalog: PanelCatalog,
    config: FloatingWindowConfig,
    entries: HashMap<String, FloatingEntry>,
    remembered_bounds: HashMap<String, SavedWindowBounds>,
    grouped_windows: HashMap<WindowId, Vec<String>>,
    scale_guards: HashMap<String, ScaleSizeGuard>,
    key_handler: Option<FloatingKeyHandler>,
    compositing: bool,
    system_frame_overrides: HashMap<WindowId, SystemFrame>,
    system_frame_changes: usize,
    pub(crate) menu_requester: Option<MenuRequester>,
    pub(crate) open_menu: Option<String>,
}

impl FloatingHost {
    pub fn new(
        main_window: AnyWindowHandle,
        dock_area: Entity<DockArea>,
        catalog: PanelCatalog,
        config: FloatingWindowConfig,
    ) -> Self {
        Self {
            main_window,
            dock_area,
            catalog,
            config,
            entries: HashMap::new(),
            remembered_bounds: HashMap::new(),
            grouped_windows: HashMap::new(),
            scale_guards: HashMap::new(),
            key_handler: None,
            compositing: true,
            system_frame_overrides: HashMap::new(),
            system_frame_changes: 0,
            menu_requester: None,
            open_menu: None,
        }
    }

    /// Sets whether desktop compositing is active for floating window drop shadows.
    pub fn set_compositing(&mut self, compositing: bool, cx: &mut Context<Self>) {
        if self.compositing != compositing {
            self.compositing = compositing;
            cx.notify();
        }
    }

    pub fn compositing(&self) -> bool {
        self.compositing
    }

    /// Sets or clears a server-side frame override for `window_id`.
    pub fn set_window_system_frame(
        &mut self,
        window_id: WindowId,
        frame: Option<SystemFrame>,
        cx: &mut Context<Self>,
    ) {
        let prev = self.system_frame_overrides.get(&window_id).copied();
        let next = frame.filter(|f| *f != SystemFrame::None);
        if prev != next {
            if let Some(f) = next {
                self.system_frame_overrides.insert(window_id, f);
            } else {
                self.system_frame_overrides.remove(&window_id);
            }
            self.system_frame_changes += 1;
            cx.notify();
        }
    }

    pub fn system_frame_change_count(&self) -> usize {
        self.system_frame_changes
    }

    pub fn main_window(&self) -> AnyWindowHandle {
        self.main_window
    }

    /// Returns the computed chrome state for a floating (or main) window.
    pub fn window_chrome_state(&self, window_id: WindowId) -> FloatingChromeState {
        let frame = self
            .system_frame_overrides
            .get(&window_id)
            .copied()
            .unwrap_or(SystemFrame::None);
        let multi_group = self
            .grouped_windows
            .get(&window_id)
            .is_some_and(|panels| panels.len() > 1);
        FloatingChromeState::compute(self.compositing, frame, multi_group)
    }

    pub fn window_shadow(&self, window_id: WindowId) -> i32 {
        self.window_chrome_state(window_id).shadow_px
    }

    pub fn window_system_title(&self, window_id: WindowId) -> bool {
        self.window_chrome_state(window_id).system_title
    }

    pub fn window_system_frame(&self, window_id: WindowId) -> bool {
        self.window_chrome_state(window_id).has_system_frame()
    }

    pub fn set_key_handler(&mut self, handler: Option<FloatingKeyHandler>) {
        self.key_handler = handler;
    }

    pub fn key_handler(&self) -> Option<FloatingKeyHandler> {
        self.key_handler.clone()
    }

    pub fn set_labels(&mut self, labels: DockLabels, cx: &mut Context<Self>) {
        self.config.labels = labels;
        cx.notify();
    }

    pub fn labels(&self) -> &DockLabels {
        &self.config.labels
    }

    pub fn set_rtl(&mut self, rtl: bool, cx: &mut Context<Self>) {
        if self.config.rtl != rtl {
            self.config.rtl = rtl;
            cx.notify();
        }
    }

    pub fn is_rtl(&self) -> bool {
        self.config.rtl
    }

    pub fn is_floating(&self, panel_name: &str) -> bool {
        self.entries.contains_key(panel_name)
    }

    pub fn floating_count(&self) -> usize {
        self.entries.len()
    }

    pub fn floating_window(&self, panel_name: &str) -> Option<AnyWindowHandle> {
        self.entries.get(panel_name).map(|entry| entry.window)
    }

    pub fn floating_entry(&self, panel_name: &str) -> Option<&FloatingEntry> {
        self.entries.get(panel_name)
    }

    pub fn floating_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.entries.keys().cloned().collect();
        names.sort_unstable();
        names
    }

    pub fn remembered_bounds(&self, panel_name: &str) -> Option<&SavedWindowBounds> {
        self.remembered_bounds.get(panel_name)
    }

    /// Tears `panel_name` out of `dock_area` into its own `WindowKind::Floating` GPUI window.
    ///
    /// Takes `window: &mut Window` directly because GPUI temporarily removes an active window
    /// from `App::windows` during callbacks on that window.
    pub fn tear_out(
        host: Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        let setup = (|| -> Result<_, DockError> {
            let (dock_area, catalog, bounds) = {
                let state = host.read(cx);
                if state.dock_area.read(cx).is_locked() {
                    return Err(DockError::LayoutLocked);
                }
                if state.entries.contains_key(panel_name) {
                    return Err(DockError::AlreadyFloating(panel_name.to_string()));
                }
                let bounds = state
                    .remembered_bounds
                    .get(panel_name)
                    .cloned()
                    .unwrap_or_else(|| SavedWindowBounds::default_floating(state.entries.len()));
                (state.dock_area.clone(), state.catalog.clone(), bounds)
            };

            let entry = catalog
                .get(panel_name)
                .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
            if !entry.meta().floatable {
                return Err(DockError::NotFloatable(panel_name.to_string()));
            }
            let panel_id = entry.panel_id(cx);
            let placement = find_panel_placement(dock_area.read(cx), panel_id)
                .unwrap_or(entry.meta().preferred_placement);

            dock_area.update(cx, |area, cx| {
                entry.remove_from_dock(area, window, cx);
            });
            Ok((entry, placement, bounds))
        })();

        let (entry, placement, bounds) = match setup {
            Ok(v) => v,
            Err(err) => return Task::ready(Err(err)),
        };

        // altqx/gpui v0.3.0-hikari.2 binds WindowKind::Floating to GetActiveWindow() on Windows.
        window.activate_window();
        let opening =
            Self::open_floating_window(host.clone(), entry.clone(), placement, bounds, cx);
        cx.spawn(async move |cx| {
            let result = opening.await;
            if result.is_err() {
                cx.update(|cx| {
                    let (main_window, dock_area) = {
                        let state = host.read(cx);
                        (state.main_window, state.dock_area.clone())
                    };
                    let _ = main_window.update(cx, |_, window, cx| {
                        dock_area.update(cx, |area, cx| {
                            area.add_panel_view(entry.panel_view(), placement, None, window, cx);
                        });
                    });
                });
            }
            result
        })
    }

    /// Opens a `WindowKind::Floating` window hosting `entry` directly (used by tear-out and restore).
    pub fn open_floating_window(
        host: Entity<Self>,
        entry: DockPanelEntry,
        last_placement: DockPlacement,
        bounds: SavedWindowBounds,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        let panel_name = entry.name().to_string();
        let title = entry.title();
        let min_size = entry.meta().min_size;
        let (config, main_window) = {
            let state = host.read(cx);
            (state.config.clone(), state.main_window)
        };
        // altqx/gpui v0.3.0-hikari.2 binds WindowKind::Floating to GetActiveWindow() on Windows.
        let _ = main_window.update(cx, |_, window, _| window.activate_window());
        let window_title = if config.labels.floating_window_prefix.is_empty() {
            title.clone()
        } else {
            format!("{} — {}", config.labels.floating_window_prefix, title).into()
        };

        let host_for_view = host.clone();
        let host_for_close = host.downgrade();
        let entry_for_view = entry.clone();
        let panel_name_for_view = panel_name.clone();

        let window_title_for_view = window_title.clone();
        let config_overlay = config.overlay.clone();
        let options = WindowOptions {
            window_bounds: Some(bounds.to_gpui()),
            titlebar: Some(TitlebarOptions {
                title: Some(window_title),
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: true,
            window_min_size: Some(min_size),
            window_decorations: config.decorations,
            ..Default::default()
        };

        let opening = cx.open_window(options, move |window, cx| {
            let panel_name_close = panel_name_for_view.clone();
            let host_close = host_for_close.clone();
            window.on_window_should_close(cx, move |window, cx| {
                let closing_bounds = SavedWindowBounds::from_gpui(window.window_bounds());
                let panel_name_close = panel_name_close.clone();
                let host_close = host_close.clone();
                cx.defer(move |cx| {
                    let _ = host_close.update(cx, |host, cx| {
                        let _ = host.dock_back_internal(
                            &panel_name_close,
                            None,
                            Some(closing_bounds),
                            false,
                            cx,
                        );
                    });
                });
                true
            });

            let shell_id =
                ElementId::Name(format!("hikari-floating-shell-{panel_name_for_view}").into());
            let header_id =
                ElementId::Name(format!("hikari-floating-header-{panel_name_for_view}").into());
            let menu_id =
                ElementId::Name(format!("hikari-floating-menu-{panel_name_for_view}").into());
            let overlay = config_overlay.as_ref().map(|make| (make.0)(window, cx));
            let pane_id =
                ElementId::Name(format!("hikari-floating-pane-{panel_name_for_view}").into());
            let view = cx.new(|_| FloatingWindowView {
                panel_name: panel_name_for_view,
                shell_id,
                header_id,
                menu_id,
                pane_id,
                title,
                window_title: window_title_for_view,
                entry: entry_for_view,
                host: host_for_view,
                overlay,
                _host_obs: None,
            });
            cx.new(|cx| Root::new(view, window, cx))
        });

        cx.spawn(async move |cx| {
            let handle = opening
                .await
                .map_err(|err| DockError::WindowUnavailable(err.to_string()))?;
            let any_handle: AnyWindowHandle = handle.into();
            cx.update(|cx| {
                let actual_bounds = any_handle
                    .update(cx, |_, window, _| {
                        SavedWindowBounds::from_gpui(window.window_bounds())
                    })
                    .unwrap_or_else(|_| bounds.clone());
                host.update(cx, |host, cx| {
                    host.remembered_bounds
                        .insert(panel_name.clone(), actual_bounds.clone());
                    host.entries.insert(
                        panel_name.clone(),
                        FloatingEntry {
                            panel_name,
                            entry,
                            last_placement,
                            window: any_handle,
                            last_bounds: actual_bounds,
                        },
                    );
                    cx.notify();
                });
            });
            Ok(any_handle)
        })
    }

    /// Docks `panel_name` back from a floating window callback or background task.
    pub fn dock_back(&mut self, panel_name: &str, cx: &mut Context<Self>) -> Result<(), DockError> {
        self.dock_back_internal(panel_name, None, None, true, cx)
    }

    /// Docks `panel_name` back when already executing inside `main_window`.
    pub fn dock_back_in_window(
        &mut self,
        panel_name: &str,
        main_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        self.dock_back_internal(panel_name, Some(main_window), None, true, cx)
    }

    /// Docks every currently floating panel back into `main_window`.
    pub fn dock_all_in_window(
        &mut self,
        main_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        for name in self.floating_names() {
            self.dock_back_internal(&name, Some(main_window), None, true, cx)?;
        }
        Ok(())
    }

    fn dock_back_internal(
        &mut self,
        panel_name: &str,
        active_main_window: Option<&mut Window>,
        closing_bounds: Option<SavedWindowBounds>,
        close_window: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let Some(floating) = self.entries.remove(panel_name) else {
            return Ok(());
        };
        self.scale_guards.remove(panel_name);
        let win_id = floating.window.window_id();
        let window_empty = if let Some(group) = self.grouped_windows.get_mut(&win_id) {
            group.retain(|p| p != panel_name);
            if group.is_empty() {
                self.grouped_windows.remove(&win_id);
                true
            } else {
                false
            }
        } else {
            true
        };
        let bounds = closing_bounds.unwrap_or_else(|| {
            floating
                .window
                .update(cx, |_, window, _| {
                    SavedWindowBounds::from_gpui(window.window_bounds())
                })
                .unwrap_or_else(|_| floating.last_bounds.clone())
        });
        self.remembered_bounds.insert(floating.panel_name, bounds);

        let dock_area = self.dock_area.clone();
        let view = floating.entry.panel_view();
        let placement = floating.last_placement;
        if let Some(window) = active_main_window {
            dock_area.update(cx, |area, cx| {
                area.add_panel_view(view, placement, None, window, cx);
            });
        } else {
            self.main_window
                .update(cx, |_, window, cx| {
                    dock_area.update(cx, |area, cx| {
                        area.add_panel_view(view, placement, None, window, cx);
                    });
                })
                .map_err(|err| DockError::WindowUnavailable(err.to_string()))?;
        }

        if close_window && window_empty {
            let floating_window = floating.window;
            cx.defer(move |cx| {
                let _ = floating_window.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
        Ok(())
    }

    /// Closes all floating windows without re-inserting their panels into `dock_area`.
    pub fn close_all_without_docking(&mut self, cx: &mut Context<Self>) {
        self.grouped_windows.clear();
        self.scale_guards.clear();
        let drained: Vec<FloatingEntry> = self.entries.drain().map(|(_, entry)| entry).collect();
        for floating in drained {
            if let Ok(bounds) = floating.window.update(cx, |_, window, _| {
                SavedWindowBounds::from_gpui(window.window_bounds())
            }) {
                self.remembered_bounds.insert(floating.panel_name, bounds);
            }
            let win = floating.window;
            cx.defer(move |cx| {
                let _ = win.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
    }

    /// Closes one floating panel entry without re-inserting it into `dock_area`.
    pub fn close_panel_without_docking(
        &mut self,
        panel_name: &str,
        cx: &mut Context<Self>,
    ) -> Option<FloatingEntry> {
        let floating = self.entries.remove(panel_name)?;
        self.scale_guards.remove(panel_name);
        let win = floating.window;
        let win_id = win.window_id();
        let close_window = if let Some(group) = self.grouped_windows.get_mut(&win_id) {
            group.retain(|p| p != panel_name);
            if group.is_empty() {
                self.grouped_windows.remove(&win_id);
                true
            } else {
                false
            }
        } else {
            true
        };
        if let Ok(bounds) = win.update(cx, |_, window, _| {
            SavedWindowBounds::from_gpui(window.window_bounds())
        }) {
            self.remembered_bounds
                .insert(floating.panel_name.clone(), bounds);
        }
        if close_window {
            cx.defer(move |cx| {
                let _ = win.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
        Some(floating)
    }

    /// Returns the current integer screen rectangle tracked for a floating panel.
    pub fn floating_bounds(&self, panel_name: &str) -> Option<ScreenRect> {
        let (x, y, w, h) = self.entries.get(panel_name)?.last_bounds.rect();
        Some(ScreenRect::new(
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        ))
    }

    /// Updates the stored bounds for a floating panel (e.g. from test geometry or a resize grip).
    pub fn set_floating_bounds(
        &mut self,
        panel_name: &str,
        rect: ScreenRect,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let entry = self
            .entries
            .get_mut(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        let saved = SavedWindowBounds::Windowed {
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        };
        entry.last_bounds = saved.clone();
        self.remembered_bounds.insert(panel_name.to_string(), saved);
        cx.notify();
        Ok(())
    }

    /// Resizes a floating panel by dragging `edges` by `(delta_x, delta_y)`, clamping at its minimum size.
    pub fn resize_floating_panel(
        &mut self,
        panel_name: &str,
        edges: ResizeEdges,
        delta_x: i32,
        delta_y: i32,
        cx: &mut Context<Self>,
    ) -> Result<ScreenRect, DockError> {
        let entry = self
            .entries
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        let (x, y, w, h) = entry.last_bounds.rect();
        let current = ScreenRect::new(
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        );
        let min_size = entry.entry.meta().min_size;
        let resized = resized_from(
            current,
            edges,
            delta_x,
            delta_y,
            f32::from(min_size.width).round() as i32,
            f32::from(min_size.height).round() as i32,
        );
        self.set_floating_bounds(panel_name, resized, cx)?;
        Ok(resized)
    }

    /// Pairs `secondary` (docked or already floating) into `primary`'s floating window, creating
    /// a multi-group floating window with its own window-level menu.
    pub fn pair_floating_panels(
        &mut self,
        primary: &str,
        secondary: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<AnyWindowHandle, DockError> {
        let (target_window, bounds) = {
            let p = self
                .entries
                .get(primary)
                .ok_or_else(|| DockError::PanelNotFound(primary.to_string()))?;
            (p.window, p.last_bounds.clone())
        };
        let target_win_id = target_window.window_id();

        if let Some(existing) = self.entries.remove(secondary) {
            let old_win = existing.window;
            let old_win_id = old_win.window_id();
            if old_win_id != target_win_id {
                let close_old = if let Some(old_group) = self.grouped_windows.get_mut(&old_win_id) {
                    old_group.retain(|p| p != secondary);
                    if old_group.is_empty() {
                        self.grouped_windows.remove(&old_win_id);
                        true
                    } else {
                        false
                    }
                } else {
                    true
                };
                if close_old {
                    cx.defer(move |cx| {
                        let _ = old_win.update(cx, |_, window, _| window.remove_window());
                    });
                }
            }
            self.entries.insert(
                secondary.to_string(),
                FloatingEntry {
                    panel_name: secondary.to_string(),
                    entry: existing.entry,
                    last_placement: existing.last_placement,
                    window: target_window,
                    last_bounds: bounds,
                },
            );
        } else {
            let entry = self
                .catalog
                .get(secondary)
                .ok_or_else(|| DockError::PanelNotFound(secondary.to_string()))?;
            let panel_id = entry.panel_id(cx);
            let placement = find_panel_placement(self.dock_area.read(cx), panel_id)
                .unwrap_or(entry.meta().preferred_placement);
            self.dock_area.update(cx, |area, cx| {
                entry.remove_from_dock(area, window, cx);
            });
            self.entries.insert(
                secondary.to_string(),
                FloatingEntry {
                    panel_name: secondary.to_string(),
                    entry,
                    last_placement: placement,
                    window: target_window,
                    last_bounds: bounds,
                },
            );
        }

        let group = self
            .grouped_windows
            .entry(target_win_id)
            .or_insert_with(|| vec![primary.to_string()]);
        if !group.iter().any(|p| p == secondary) {
            group.push(secondary.to_string());
        }
        cx.notify();
        Ok(target_window)
    }

    /// Returns all panel names sharing the floating window that hosts `panel_name`.
    pub fn floating_group_panels(&self, panel_name: &str) -> Vec<String> {
        let Some(entry) = self.entries.get(panel_name) else {
            return Vec::new();
        };
        if let Some(group) = self.grouped_windows.get(&entry.window.window_id()) {
            return group.clone();
        }
        vec![panel_name.to_string()]
    }

    /// Returns the window-level menu items (`Dock`, separator, `Close`) for a multi-group floating window.
    pub fn floating_window_menu_items(
        &self,
        panel_name: &str,
    ) -> Vec<Option<FloatingWindowMenuAction>> {
        if self.floating_group_panels(panel_name).len() > 1 {
            vec![
                Some(FloatingWindowMenuAction::Dock),
                None,
                Some(FloatingWindowMenuAction::Close),
            ]
        } else {
            Vec::new()
        }
    }

    /// Returns or initializes the [`ScaleSizeGuard`] preserving `panel_name`'s logical size across DPI changes.
    pub fn scale_guard_mut(
        &mut self,
        panel_name: &str,
        initial_scale: f64,
        min_size: (i32, i32),
    ) -> Option<&mut ScaleSizeGuard> {
        let rect = self.floating_bounds(panel_name)?;
        Some(
            self.scale_guards
                .entry(panel_name.to_string())
                .or_insert_with(|| {
                    ScaleSizeGuard::new((rect.width, rect.height), initial_scale, min_size)
                }),
        )
    }

    /// Captures live bounds and per-panel state for every open floating window.
    pub fn dump_floating(host: &Entity<Self>, cx: &mut App) -> Vec<FloatingPanelState> {
        let mut snapshot: Vec<(
            String,
            DockPanelEntry,
            DockPlacement,
            AnyWindowHandle,
            SavedWindowBounds,
        )> = host
            .read(cx)
            .entries
            .values()
            .map(|item| {
                (
                    item.panel_name.clone(),
                    item.entry.clone(),
                    item.last_placement,
                    item.window,
                    item.last_bounds.clone(),
                )
            })
            .collect();
        snapshot.sort_unstable_by(|a, b| a.0.cmp(&b.0));

        snapshot
            .into_iter()
            .map(|(panel_name, entry, last_placement, window, fallback)| {
                let bounds = window
                    .update(cx, |_, window, _| {
                        SavedWindowBounds::from_gpui(window.window_bounds())
                    })
                    .unwrap_or(fallback);
                let state = match entry.dump_state(cx).info {
                    crate::panel::PanelInfo::Panel(value) => value,
                    _ => serde_json::Value::Null,
                };
                FloatingPanelState {
                    panel_name,
                    last_placement,
                    bounds: Some(bounds),
                    open: true,
                    state,
                }
            })
            .collect()
    }

    /// Replaces the currently open floating windows with `floating`, optionally clamping bounds to `available`.
    pub fn restore_floating(
        host: Entity<Self>,
        floating: Vec<FloatingPanelState>,
        available: Option<Bounds<Pixels>>,
        cx: &mut App,
    ) -> Task<Result<usize, DockError>> {
        let catalog = host.read(cx).catalog.clone();
        host.update(cx, |host, cx| host.close_all_without_docking(cx));

        cx.spawn(async move |cx| {
            let mut opened = 0usize;
            for (index, item) in floating.into_iter().enumerate() {
                if !item.open {
                    continue;
                }
                let Some(entry) = catalog.get(&item.panel_name) else {
                    continue;
                };
                let mut bounds = item
                    .bounds
                    .unwrap_or_else(|| SavedWindowBounds::default_floating(index));
                if let Some(area) = available {
                    bounds = bounds.clamp_to_bounds(area);
                }
                let task = cx.update(|cx| {
                    Self::open_floating_window(host.clone(), entry, item.last_placement, bounds, cx)
                });
                task.await?;
                opened += 1;
            }
            Ok(opened)
        })
    }
}

/// Ensures a main window's initial bounds fit inside `available` so its title bar is never clipped off-screen.
pub fn clamp_window_to_available(
    desired: Bounds<Pixels>,
    available: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let min_w = px(240.0);
    let min_h = px(160.0);
    let width = desired
        .size
        .width
        .clamp(min_w, available.size.width.max(min_w));
    let height = desired
        .size
        .height
        .clamp(min_h, available.size.height.max(min_h));
    let max_x = (available.origin.x + available.size.width - width).max(available.origin.x);
    let max_y = (available.origin.y + available.size.height - height).max(available.origin.y);
    Bounds {
        origin: gpui::Point {
            x: desired.origin.x.clamp(available.origin.x, max_x),
            y: desired.origin.y.clamp(available.origin.y, max_y),
        },
        size: gpui::Size { width, height },
    }
}
