use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde::{Deserialize, Serialize};

use crate::chrome::{DockLabels, DockPalette};
use crate::error::DockError;
use crate::panel::{DockArea, DockPlacement, PanelCatalog};

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 320.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 240.0;
pub const MIDDLE_MIN_WIDTH: f32 = 1500.0;
pub const BOTH_SIDEBARS_THRESHOLD: f32 = SIDEBAR_DEFAULT_WIDTH * 2.0 + MIDDLE_MIN_WIDTH;
pub const SIDEBAR_STRIP_HEIGHT: f32 = 35.0;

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

        let tab_count = slot.panels.len();
        let tab_prefix = match edge {
            SideBarEdge::Left => "hikari-sb-tab-left",
            SideBarEdge::Right => "hikari-sb-tab-right",
        };
        for (ix, name) in slot.panels.iter().enumerate() {
            let title = catalog
                .get(name)
                .map(|entry| entry.title())
                .unwrap_or_else(|| name.clone().into());
            let is_active = slot.active.as_deref() == Some(name.as_str());
            let name_owned = name.clone();
            let cb = on_click_icon.clone();
            strip = strip.child(
                div()
                    .id((tab_prefix, ix))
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
                    .child(title),
            );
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
        let container = v_flex()
            .id(open_id)
            .w(px(slot.width.max(SIDEBAR_MIN_WIDTH)))
            .h_full()
            .bg(palette.panel)
            .child(strip)
            .child(body);

        if visual_left {
            container
                .border_r(palette.separator_thickness)
                .border_color(palette.line)
                .into_any_element()
        } else {
            container
                .border_l(palette.separator_thickness)
                .border_color(palette.line)
                .into_any_element()
        }
    }
}
