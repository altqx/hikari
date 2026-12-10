use gpui::{App, Entity, Window};
use gpui_component::dock::{DockArea, DockPlacement, panel_handle};
use serde::{Deserialize, Serialize};

use crate::panel::{
    PANEL_AGENT, PANEL_EXPLORER, PANEL_QC_NOTES, PANEL_REVIEW, PANEL_STYLES, PANEL_TIMING,
    PanelStore, canonical_panel_name,
};

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 320.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 240.0;
pub const MIDDLE_MIN_WIDTH: f32 = 1500.0;
pub const BOTH_SIDEBARS_THRESHOLD: f32 = SIDEBAR_DEFAULT_WIDTH * 2.0 + MIDDLE_MIN_WIDTH;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideBarEdge {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideBarSlot {
    pub panels: Vec<String>,
    pub active: Option<String>,
    pub width: f32,
    pub open: bool,
}

impl SideBarSlot {
    pub fn new(panels: &[&str], open: bool) -> Self {
        let panels: Vec<String> = panels.iter().map(|s| (*s).to_string()).collect();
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

    pub fn set_width_or_collapse(&mut self, width: f32) {
        if width < SIDEBAR_MIN_WIDTH {
            self.open = false;
        } else {
            self.width = width;
            self.open = true;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideBarFrameState {
    pub left: SideBarSlot,
    pub right: SideBarSlot,
    pub ai_on_start: bool,
    pub rtl: bool,
}

impl SideBarFrameState {
    pub fn for_window_width(window_width: f32) -> Self {
        let show_both = window_width >= BOTH_SIDEBARS_THRESHOLD;
        Self {
            left: SideBarSlot::new(&[PANEL_AGENT, PANEL_REVIEW], show_both),
            right: SideBarSlot::new(
                &[PANEL_EXPLORER, PANEL_STYLES, PANEL_TIMING, PANEL_QC_NOTES],
                true,
            ),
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

    fn enforce_narrow_window_limit(&mut self, preferred: SideBarEdge, window_width: f32) {
        if !(self.left.open && self.right.open) {
            return;
        }
        if window_width < SIDEBAR_MIN_WIDTH * 2.0 + MIDDLE_MIN_WIDTH {
            match preferred {
                SideBarEdge::Left => self.right.open = false,
                SideBarEdge::Right => self.left.open = false,
            }
        }
    }

    pub fn move_panel_to_sidebar(
        &mut self,
        panel_name: &'static str,
        edge: SideBarEdge,
        dock_area: &Entity<DockArea>,
        window_width: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(entity) = PanelStore::get(panel_name, cx) else {
            return false;
        };
        dock_area.update(cx, |area, cx| {
            area.remove_panel(entity, window, cx);
        });
        for other in [&mut self.left, &mut self.right] {
            other.panels.retain(|p| p != panel_name);
            if other.active.as_deref() == Some(panel_name) {
                other.active = other.panels.first().cloned();
            }
        }
        let target = self.slot_mut(edge);
        target.panels.push(panel_name.to_string());
        target.active = Some(panel_name.to_string());
        target.open = true;
        self.enforce_narrow_window_limit(edge, window_width);
        true
    }

    pub fn move_panel_to_dock(
        &mut self,
        panel_name: &str,
        placement: DockPlacement,
        dock_area: &Entity<DockArea>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(canonical) = canonical_panel_name(panel_name) else {
            return false;
        };
        let mut removed = false;
        for slot in [&mut self.left, &mut self.right] {
            let before = slot.panels.len();
            slot.panels.retain(|p| p != canonical);
            if slot.panels.len() != before {
                removed = true;
                if slot.active.as_deref() == Some(canonical) {
                    slot.active = slot.panels.first().cloned();
                }
            }
        }
        if !removed {
            return false;
        }
        let entity = PanelStore::get_or_create(canonical, None, window, cx);
        dock_area.update(cx, |area, cx| {
            area.add_panel_view(panel_handle(entity), placement, None, window, cx);
        });
        true
    }
}
