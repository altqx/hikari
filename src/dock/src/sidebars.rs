use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    accesskit, div, px,
};
use gpui_component::{h_flex, v_flex};
use hikari_theme::{HikariTheme, IconBridge};
use serde::{Deserialize, Serialize};

use crate::chrome::{DockLabels, DockPalette, panel_focus_mark};
use crate::error::DockError;
use crate::header::{DOCK_MENU_BUTTON_SIZE, ToolbarSpec};
use crate::panel::{DockArea, DockPlacement, PanelCatalog};

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 320.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 240.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 640.0;
pub const MIDDLE_MIN_WIDTH: f32 = 1500.0;
pub const BOTH_SIDEBARS_THRESHOLD: f32 = SIDEBAR_DEFAULT_WIDTH * 2.0 + MIDDLE_MIN_WIDTH;
pub const SIDEBAR_STRIP_HEIGHT: f32 = 35.0;
pub const SIDEBAR_ICON_SIZE: f32 = 24.0;
pub const SIDEBAR_ICON_GAP: f32 = 4.0;
pub const SIDEBAR_STRIP_MARGIN: f32 = 4.0;
pub const SIDEBAR_TOOLBAR_GAP: f32 = 8.0;
pub const SIDEBAR_COMPACT_TOOLBAR_MAX: f32 = 32.0;

/// Computed horizontal geometry for one icon button in a side-bar strip.
#[derive(Clone, Debug, PartialEq)]
pub struct SideBarStripIconLayout {
    pub panel_name: String,
    pub x: f32,
    pub width: f32,
}

/// Resolved single-row geometry for a side-bar strip: panel icons, active panel toolbar slot,
/// and the trailing options menu button.
#[derive(Clone, Debug, PartialEq)]
pub struct SideBarStripLayout {
    pub strip_width: f32,
    pub icons: Vec<SideBarStripIconLayout>,
    pub menu_button_x: f32,
    pub menu_button_width: f32,
    pub menu_button_visible: bool,
    pub toolbar_room: f32,
    pub toolbar_x: f32,
    pub toolbar_width: f32,
    pub toolbar_visible: bool,
    pub toolbar_folded: bool,
    pub toolbar_id: Option<SharedString>,
}

/// Computes icon, toolbar-slot, and menu-button geometry for a side-bar header strip of `strip_width`.
pub fn compute_sidebar_strip_layout(
    panel_names: &[String],
    active_toolbar: Option<&ToolbarSpec>,
    strip_width: f32,
) -> SideBarStripLayout {
    let strip_width = strip_width.max(0.0);
    let mut icons = Vec::with_capacity(panel_names.len());
    let mut cursor_x = SIDEBAR_STRIP_MARGIN;
    for (ix, name) in panel_names.iter().enumerate() {
        if ix > 0 {
            cursor_x += SIDEBAR_ICON_GAP;
        }
        icons.push(SideBarStripIconLayout {
            panel_name: name.clone(),
            x: cursor_x,
            width: SIDEBAR_ICON_SIZE,
        });
        cursor_x += SIDEBAR_ICON_SIZE;
    }
    let icons_right = cursor_x;

    let menu_button_visible = !panel_names.is_empty();
    let menu_button_width = DOCK_MENU_BUTTON_SIZE;
    let menu_button_x = (strip_width - SIDEBAR_STRIP_MARGIN - menu_button_width).max(0.0);
    let toolbar_room =
        (menu_button_x - SIDEBAR_STRIP_MARGIN - icons_right - SIDEBAR_TOOLBAR_GAP).max(0.0);

    let (toolbar_visible, toolbar_folded, toolbar_width, toolbar_id) = match active_toolbar {
        Some(toolbar) if toolbar_room >= toolbar.implicit_width && toolbar.implicit_width > 0.0 => {
            (
                true,
                false,
                toolbar.implicit_width,
                Some(toolbar.id.clone()),
            )
        }
        Some(toolbar) => {
            if let Some(folded) = toolbar.folded_width {
                let compact = folded.min(SIDEBAR_COMPACT_TOOLBAR_MAX).min(toolbar_room);
                if compact >= folded {
                    (true, true, compact, Some(toolbar.id.clone()))
                } else {
                    (false, true, 0.0, None)
                }
            } else {
                (false, false, 0.0, None)
            }
        }
        None => (false, false, 0.0, None),
    };
    let toolbar_x = (menu_button_x - SIDEBAR_STRIP_MARGIN - toolbar_width).max(icons_right);

    SideBarStripLayout {
        strip_width,
        icons,
        menu_button_x,
        menu_button_width,
        menu_button_visible,
        toolbar_room,
        toolbar_x,
        toolbar_width,
        toolbar_visible,
        toolbar_folded,
        toolbar_id,
    }
}

/// Which edge of the window a side bar occupies (logical start/end before RTL mirroring).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideBarEdge {
    Left,
    Right,
}

impl SideBarEdge {
    pub const fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Per-edge side bar state stored outside `DockAreaState` (ADR 0032).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideBarSlot {
    pub panels: Vec<String>,
    pub active: Option<String>,
    pub width: f32,
    pub open: bool,
}

impl SideBarSlot {
    pub fn new(panels: &[&str], open: bool) -> Self {
        let panels: Vec<String> = panels.iter().map(|name| (*name).to_string()).collect();
        let open = open && !panels.is_empty();
        let active = panels.first().cloned();
        Self {
            panels,
            active,
            width: SIDEBAR_DEFAULT_WIDTH,
            open,
        }
    }

    pub fn click_icon(&mut self, panel_name: &str) {
        if !self.panels.iter().any(|p| p == panel_name) {
            return;
        }
        if self.open && self.active.as_deref() == Some(panel_name) {
            self.open = false;
        } else {
            self.active = Some(panel_name.to_string());
            self.open = true;
        }
    }

    /// Updates width from a drag; dragging below [`SIDEBAR_MIN_WIDTH`] collapses the side bar
    /// while preserving its last valid width.
    pub fn resize_or_collapse(&mut self, dragged_width: f32) {
        if dragged_width < SIDEBAR_MIN_WIDTH {
            self.open = false;
        } else {
            self.width = dragged_width;
            self.open = true;
        }
    }
}

/// Per-window left and right side bar state, persisted in `workspace.sideBars` and Session `"sideBars"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideBarFrameState {
    pub left: SideBarSlot,
    pub right: SideBarSlot,
    pub ai_on_start: bool,
    #[serde(default)]
    pub rtl: bool,
}

impl SideBarFrameState {
    /// Creates default side bars for `window_width`: shows both only at `>= 2140 px`,
    /// otherwise starts with the AI side bar hidden and the tools side bar shown (ADR 0032).
    pub fn with_defaults(ai_panels: &[&str], tool_panels: &[&str], window_width: f32) -> Self {
        let show_both = window_width >= BOTH_SIDEBARS_THRESHOLD;
        Self {
            left: SideBarSlot::new(ai_panels, show_both),
            right: SideBarSlot::new(tool_panels, true),
            ai_on_start: true,
            rtl: false,
        }
    }

    pub fn slot(&self, edge: SideBarEdge) -> &SideBarSlot {
        match edge {
            SideBarEdge::Left => &self.left,
            SideBarEdge::Right => &self.right,
        }
    }

    pub fn slot_mut(&mut self, edge: SideBarEdge) -> &mut SideBarSlot {
        match edge {
            SideBarEdge::Left => &mut self.left,
            SideBarEdge::Right => &mut self.right,
        }
    }

    /// Logical edge rendered on the visual left (mirrored in RTL).
    pub const fn visual_left_edge(&self) -> SideBarEdge {
        if self.rtl {
            SideBarEdge::Right
        } else {
            SideBarEdge::Left
        }
    }

    /// Logical edge rendered on the visual right (mirrored in RTL).
    pub const fn visual_right_edge(&self) -> SideBarEdge {
        if self.rtl {
            SideBarEdge::Left
        } else {
            SideBarEdge::Right
        }
    }

    /// Swaps contents and widths of the left and right side bars together.
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.ai_on_start = !self.ai_on_start;
    }

    pub fn toggle(&mut self, edge: SideBarEdge, window_width: f32) {
        let opening = !self.slot(edge).open;
        if opening && self.slot(edge).panels.is_empty() {
            return;
        }
        if opening {
            let slot = self.slot_mut(edge);
            if slot.active.is_none() {
                slot.active = slot.panels.first().cloned();
            }
            slot.open = true;
            self.enforce_narrow_window_limit(edge, window_width);
        } else {
            self.slot_mut(edge).open = false;
        }
    }

    pub fn click_icon(&mut self, edge: SideBarEdge, panel_name: &str, window_width: f32) {
        self.slot_mut(edge).click_icon(panel_name);
        if self.slot(edge).open {
            self.enforce_narrow_window_limit(edge, window_width);
        }
    }

    pub fn contains_panel(&self, panel_name: &str) -> Option<SideBarEdge> {
        if self.left.panels.iter().any(|p| p == panel_name) {
            Some(SideBarEdge::Left)
        } else if self.right.panels.iter().any(|p| p == panel_name) {
            Some(SideBarEdge::Right)
        } else {
            None
        }
    }

    /// Minimum width contribution of all currently open side bars.
    pub fn open_min_width(&self) -> f32 {
        let mut total = 0.0;
        if self.left.open {
            total += SIDEBAR_MIN_WIDTH;
        }
        if self.right.open {
            total += SIDEBAR_MIN_WIDTH;
        }
        total
    }

    /// Maximum width available to each open side bar while keeping at least `middle_min_width`
    /// for the central docking area.
    pub fn side_bar_room(&self, window_width: f32, middle_min_width: f32) -> f32 {
        let shown = usize::from(self.left.open) + usize::from(self.right.open);
        let available = (window_width - middle_min_width) / (shown.max(1) as f32);
        available.max(SIDEBAR_MIN_WIDTH).floor()
    }

    /// Rendered width of `edge` inside `window_width`, shrinking open side bars before the middle.
    pub fn effective_width(
        &self,
        edge: SideBarEdge,
        window_width: f32,
        middle_min_width: f32,
    ) -> f32 {
        let slot = self.slot(edge);
        if !slot.open {
            return 0.0;
        }
        let room = self.side_bar_room(window_width, middle_min_width);
        slot.width.min(room).max(SIDEBAR_MIN_WIDTH).round()
    }

    /// Returns `(visual_left_width, middle_width, visual_right_width)` for `window_width`.
    pub fn resolved_widths(&self, window_width: f32, middle_min_width: f32) -> (f32, f32, f32) {
        let left_w = self.effective_width(self.visual_left_edge(), window_width, middle_min_width);
        let right_w =
            self.effective_width(self.visual_right_edge(), window_width, middle_min_width);
        let middle_w = (window_width - left_w - right_w).max(0.0);
        (left_w, middle_w, right_w)
    }

    /// Resizes `edge` by dragging its inner edge `outward_delta` pixels (positive widens the bar),
    /// clamping to [`Self::side_bar_room`] and collapsing below [`SIDEBAR_MIN_WIDTH`].
    pub fn resize_edge_by(
        &mut self,
        edge: SideBarEdge,
        outward_delta: f32,
        window_width: f32,
        middle_min_width: f32,
    ) -> f32 {
        if !self.slot(edge).open {
            return 0.0;
        }
        let room = self.side_bar_room(window_width, middle_min_width);
        let current = self.effective_width(edge, window_width, middle_min_width);
        let target = (current + outward_delta).max(0.0);
        let kept = if target < SIDEBAR_MIN_WIDTH {
            target
        } else {
            target.min(room).round()
        };
        self.slot_mut(edge).resize_or_collapse(kept);
        self.effective_width(edge, window_width, middle_min_width)
    }

    /// Serializes the side-bar state to JSON for persistence across restarts.
    pub fn to_json(&self) -> Result<String, DockError> {
        serde_json::to_string(self).map_err(|err| DockError::Serialization(err.to_string()))
    }

    /// Parses and normalizes a persisted side-bar JSON snapshot.
    pub fn from_json(raw: &str) -> Result<Self, DockError> {
        let mut parsed: Self =
            serde_json::from_str(raw).map_err(|err| DockError::Serialization(err.to_string()))?;
        for slot in [&mut parsed.left, &mut parsed.right] {
            slot.width = slot.width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
            if slot
                .active
                .as_deref()
                .is_none_or(|name| !slot.panels.iter().any(|p| p == name))
            {
                slot.active = slot.panels.first().cloned();
            }
            if slot.panels.is_empty() {
                slot.open = false;
            }
        }
        Ok(parsed)
    }

    /// Returns whether `panel_name` is currently visible inside an open side bar.
    pub fn is_panel_shown(&self, panel_name: &str) -> bool {
        let Some(edge) = self.contains_panel(panel_name) else {
            return false;
        };
        let slot = self.slot(edge);
        slot.open && slot.active.as_deref() == Some(panel_name)
    }

    /// Hides the side bar currently displaying `panel_name` while keeping its icon on the strip.
    pub fn hide_panel(&mut self, panel_name: &str) -> bool {
        let Some(edge) = self.contains_panel(panel_name) else {
            return false;
        };
        let slot = self.slot_mut(edge);
        if slot.open && slot.active.as_deref() == Some(panel_name) {
            slot.open = false;
            true
        } else {
            false
        }
    }

    /// Shows `panel_name` inside the side bar that owns it, opening that side bar if hidden.
    pub fn show_panel(&mut self, panel_name: &str, window_width: f32) -> Option<SideBarEdge> {
        let edge = self.contains_panel(panel_name)?;
        let slot = self.slot_mut(edge);
        slot.active = Some(panel_name.to_string());
        slot.open = true;
        self.enforce_narrow_window_limit(edge, window_width);
        Some(edge)
    }

    /// Removes `panel_name` from whichever side bar owns it, taking its icon off the strip.
    pub fn remove_panel(&mut self, panel_name: &str) -> Option<SideBarEdge> {
        let edge = self.contains_panel(panel_name)?;
        let slot = self.slot_mut(edge);
        slot.panels.retain(|p| p != panel_name);
        if slot.active.as_deref() == Some(panel_name) {
            slot.active = slot.panels.first().cloned();
        }
        if slot.panels.is_empty() {
            slot.open = false;
        }
        Some(edge)
    }

    /// Moves `panel_name` left (`-1`) or right (`+1`) in its side bar strip.
    pub fn step_panel(&mut self, panel_name: &str, delta: isize) -> bool {
        let Some(edge) = self.contains_panel(panel_name) else {
            return false;
        };
        let slot = self.slot_mut(edge);
        let Some(index) = slot.panels.iter().position(|p| p == panel_name) else {
            return false;
        };
        let Some(target) = index.checked_add_signed(delta) else {
            return false;
        };
        if target >= slot.panels.len() || target == index {
            return false;
        }
        let item = slot.panels.remove(index);
        slot.panels.insert(target, item);
        true
    }

    /// Returns `(edge, can_move_left, can_move_right)` if `panel_name` lives in a side bar.
    pub fn panel_move_capabilities(&self, panel_name: &str) -> Option<(SideBarEdge, bool, bool)> {
        let edge = self.contains_panel(panel_name)?;
        let panels = &self.slot(edge).panels;
        let index = panels.iter().position(|p| p == panel_name)?;
        Some((edge, index > 0, index + 1 < panels.len()))
    }

    fn enforce_narrow_window_limit(&mut self, preferred: SideBarEdge, window_width: f32) {
        if !(self.left.open && self.right.open) {
            return;
        }
        if window_width < SIDEBAR_MIN_WIDTH * 2.0 + MIDDLE_MIN_WIDTH {
            self.slot_mut(preferred.opposite()).open = false;
        }
    }

    /// Moves a live panel from `dock_area` (or the opposite side bar) into `edge`,
    /// refusing core panels disallowed in side bars or locked layouts.
    pub fn move_panel_to_sidebar(
        &mut self,
        panel_name: &str,
        edge: SideBarEdge,
        catalog: &PanelCatalog,
        dock_area: &Entity<DockArea>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), DockError> {
        if dock_area.read(cx).is_locked() {
            return Err(DockError::LayoutLocked);
        }
        let entry = catalog
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        if !entry.meta().allowed_in_sidebar {
            return Err(DockError::SidebarDisallowed(panel_name.to_string()));
        }

        dock_area.update(cx, |area, cx| {
            entry.remove_from_dock(area, window, cx);
        });
        for slot in [&mut self.left, &mut self.right] {
            slot.panels.retain(|p| p != panel_name);
            if slot.active.as_deref() == Some(panel_name) {
                slot.active = slot.panels.first().cloned();
            }
        }
        let target = self.slot_mut(edge);
        target.panels.push(panel_name.to_string());
        target.active = Some(panel_name.to_string());
        target.open = true;
        self.enforce_narrow_window_limit(edge, f32::from(window.bounds().size.width));
        Ok(())
    }

    /// Moves a live panel out of whichever side bar holds it into `dock_area` at `placement`.
    pub fn move_panel_to_dock(
        &mut self,
        panel_name: &str,
        placement: DockPlacement,
        catalog: &PanelCatalog,
        dock_area: &Entity<DockArea>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), DockError> {
        if dock_area.read(cx).is_locked() {
            return Err(DockError::LayoutLocked);
        }
        let entry = catalog
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        let mut removed = false;
        for slot in [&mut self.left, &mut self.right] {
            let before = slot.panels.len();
            slot.panels.retain(|p| p != panel_name);
            if slot.panels.len() != before {
                removed = true;
                if slot.active.as_deref() == Some(panel_name) {
                    slot.active = slot.panels.first().cloned();
                }
                if slot.panels.is_empty() {
                    slot.open = false;
                }
            }
        }
        if !removed {
            return Err(DockError::PanelNotFound(panel_name.to_string()));
        }
        dock_area.update(cx, |area, cx| {
            area.add_panel_view(entry.panel_view(), placement, None, window, cx);
        });
        Ok(())
    }

    /// Renders one side bar slot using HikariSub's [`DockPalette`] and caller-supplied click callback.
    pub fn render_edge(
        &self,
        edge: SideBarEdge,
        visual_left: bool,
        catalog: &PanelCatalog,
        labels: &DockLabels,
        on_click_icon: impl Fn(SideBarEdge, String, &mut Window, &mut App) + Clone + 'static,
        cx: &App,
    ) -> AnyElement {
        let width = self.slot(edge).width.max(SIDEBAR_MIN_WIDTH);
        self.render_edge_with_options(
            edge,
            visual_left,
            width,
            catalog,
            labels,
            None,
            on_click_icon,
            |_, _, _| {},
            None,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_edge_with_options(
        &self,
        edge: SideBarEdge,
        visual_left: bool,
        rendered_width: f32,
        catalog: &PanelCatalog,
        labels: &DockLabels,
        active_toolbar: Option<&ToolbarSpec>,
        on_click_icon: impl Fn(SideBarEdge, String, &mut Window, &mut App) + Clone + 'static,
        on_menu_icon: impl Fn(String, &mut Window, &mut App) + Clone + 'static,
        window: Option<&Window>,
        cx: &App,
    ) -> AnyElement {
        let slot = self.slot(edge);
        if !slot.open {
            let closed_id = match edge {
                SideBarEdge::Left => "hikari-sb-closed-left",
                SideBarEdge::Right => "hikari-sb-closed-right",
            };
            return div().id(closed_id).w(px(0.0)).into_any_element();
        }

        let palette = DockPalette::from_app(cx);
        let sidebar_label = match edge {
            SideBarEdge::Left => labels.left_sidebar.clone(),
            SideBarEdge::Right => labels.right_sidebar.clone(),
        };
        let tabs_id = match edge {
            SideBarEdge::Left => "hikari-sb-tabs-left",
            SideBarEdge::Right => "hikari-sb-tabs-right",
        };
        let mut strip = h_flex()
            .id(tabs_id)
            .role(accesskit::Role::TabList)
            .aria_label(sidebar_label)
            .h(palette.sidebar_strip_height)
            .px_2()
            .gap_1()
            .items_center()
            .bg(palette.raised)
            .border_b(palette.separator_thickness)
            .border_color(palette.line);
        if self.rtl {
            strip = strip.flex_row_reverse();
        }
        let active_focused = window.is_some_and(|window| {
            slot.active
                .as_deref()
                .and_then(|name| catalog.get(name))
                .is_some_and(|entry| entry.focus_handle(cx).contains_focused(window, cx))
        });
        if let Some(window) = window
            && active_focused
        {
            strip = strip
                .relative()
                .child(panel_focus_mark(palette.accent, self.rtl, window));
        }

        let tab_count = slot.panels.len();
        let tab_prefix = match edge {
            SideBarEdge::Left => "hikari-sb-tab-left",
            SideBarEdge::Right => "hikari-sb-tab-right",
        };
        for (ix, name) in slot.panels.iter().enumerate() {
            let entry = catalog.get(name);
            let title = entry
                .as_ref()
                .map(|e| e.title())
                .unwrap_or_else(|| name.clone().into());
            let is_active = slot.active.as_deref() == Some(name.as_str());
            let icon_el = entry
                .as_ref()
                .and_then(|e| e.icon().cloned())
                .zip(window)
                .and_then(|(role, win)| {
                    let bridge = IconBridge::try_global(cx)?;
                    let theme = HikariTheme::try_global(cx)?;
                    let fg = if is_active {
                        theme.resolved.roles.text()
                    } else {
                        theme.resolved.roles.muted()
                    };
                    bridge.icon_element(
                        role.as_ref(),
                        px(16.0),
                        fg,
                        theme.resolved.roles.accent(),
                        self.rtl,
                        win,
                    )
                });
            let name_owned = name.clone();
            let name_for_menu = name.clone();
            let cb = on_click_icon.clone();
            let menu_cb = on_menu_icon.clone();
            strip = strip.child(
                h_flex()
                    .id((tab_prefix, ix))
                    .gap_1()
                    .items_center()
                    .role(accesskit::Role::Tab)
                    .aria_label(title.clone())
                    .aria_selected(is_active)
                    .aria_position_in_set(ix)
                    .aria_size_of_set(tab_count)
                    .px_2()
                    .py_1()
                    .rounded(palette.radius)
                    .text_xs()
                    .cursor_pointer()
                    .bg(if is_active {
                        palette.select
                    } else {
                        palette.raised
                    })
                    .text_color(if is_active {
                        palette.text
                    } else {
                        palette.muted
                    })
                    .on_click(move |_, window, cx| cb(edge, name_owned.clone(), window, cx))
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let shift_f10 = event.keystroke.key == "f10"
                            && event.keystroke.modifiers.shift
                            && !event.keystroke.modifiers.control
                            && !event.keystroke.modifiers.alt
                            && !event.keystroke.modifiers.platform;
                        let menu_key = event.keystroke.key == "contextmenu";
                        if shift_f10 || menu_key {
                            menu_cb(name_for_menu.clone(), window, cx);
                        }
                    })
                    .children(icon_el)
                    .child(title),
            );
        }

        let strip_layout = compute_sidebar_strip_layout(
            &slot.panels,
            active_toolbar,
            rendered_width.max(SIDEBAR_MIN_WIDTH),
        );
        if strip_layout.toolbar_visible
            && let Some(toolbar_id) = strip_layout.toolbar_id
        {
            let tb_id = match edge {
                SideBarEdge::Left => "hikari-sb-toolbar-left",
                SideBarEdge::Right => "hikari-sb-toolbar-right",
            };
            strip = strip.child(
                div()
                    .id(tb_id)
                    .ml_auto()
                    .w(px(strip_layout.toolbar_width))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .aria_label(toolbar_id),
            );
        }
        if strip_layout.menu_button_visible
            && let Some(active_name) = slot.active.clone()
        {
            let menu_id = match edge {
                SideBarEdge::Left => "hikari-sb-menu-left",
                SideBarEdge::Right => "hikari-sb-menu-right",
            };
            let menu_cb = on_menu_icon.clone();
            let menu_btn = div()
                .id(menu_id)
                .role(accesskit::Role::Button)
                .aria_label(labels.more_options.clone())
                .w(px(strip_layout.menu_button_width))
                .h(px(strip_layout.menu_button_width))
                .cursor_pointer()
                .on_click(move |_, window, cx| menu_cb(active_name.clone(), window, cx));
            strip = strip.child(if strip_layout.toolbar_visible {
                menu_btn
            } else {
                menu_btn.ml_auto()
            });
        }

        let body = if slot.panels.is_empty() {
            div()
                .flex_1()
                .p_3()
                .text_xs()
                .text_color(palette.muted)
                .child(labels.empty_sidebar.clone())
                .into_any_element()
        } else if let Some(entry) = slot.active.as_deref().and_then(|name| catalog.get(name)) {
            let pane_id = match edge {
                SideBarEdge::Left => "hikari-sb-pane-left",
                SideBarEdge::Right => "hikari-sb-pane-right",
            };
            div()
                .id(pane_id)
                .role(accesskit::Role::Pane)
                .aria_label(entry.title())
                .flex_1()
                .min_h_0()
                .child(entry.any_view())
                .into_any_element()
        } else {
            div().flex_1().into_any_element()
        };

        let open_id = match edge {
            SideBarEdge::Left => "hikari-sb-open-left",
            SideBarEdge::Right => "hikari-sb-open-right",
        };
        let grip_id = match edge {
            SideBarEdge::Left => "hikari-sb-grip-left",
            SideBarEdge::Right => "hikari-sb-grip-right",
        };
        let grip = div().id(grip_id).w(px(4.0)).h_full().cursor_col_resize();
        let content = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(strip)
            .child(body);
        let container = h_flex()
            .id(open_id)
            .w(px(rendered_width.max(SIDEBAR_MIN_WIDTH)))
            .h_full()
            .bg(palette.panel);

        if visual_left {
            container
                .border_r(palette.separator_thickness)
                .border_color(palette.line)
                .child(content)
                .child(grip)
                .into_any_element()
        } else {
            container
                .border_l(palette.separator_thickness)
                .border_color(palette.line)
                .child(grip)
                .child(content)
                .into_any_element()
        }
    }
}
