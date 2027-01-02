use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Empty, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyboardButton, MouseButton,
    ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, accesskit, canvas, div, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::dock::PanelHandle;
use gpui_component::{h_flex, v_flex};
use hikari_theme::{HikariTheme, IconBridge};

use crate::ShowFocusedContextMenu;
use crate::chrome::{DockLabels, DockPalette, cached_panel_view, focus_frame, panel_focus_mark};
use crate::error::DockError;
use crate::focus::mark_tab_focus;
use crate::group_header::{HeaderState, activates_control, panel_menu_icon};
use crate::header::{DOCK_MENU_BUTTON_SIZE, DockToolbarRoom};
use crate::panel::{DockArea, DockPanelMeta, DockPlacement, PANEL_BODY_MARGIN, PanelCatalog};
use crate::pointer::pointer_tracker;
use crate::tooltip::with_dock_tooltip;

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 320.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 240.0;
pub const MIDDLE_MIN_WIDTH: f32 = 1500.0;
pub const BOTH_SIDEBARS_THRESHOLD: f32 = SIDEBAR_DEFAULT_WIDTH * 2.0 + MIDDLE_MIN_WIDTH;
pub const SIDEBAR_STRIP_HEIGHT: f32 = 30.0;
pub const SIDEBAR_ICON_SIZE: f32 = 24.0;
pub const SIDEBAR_ICON_GAP: f32 = 4.0;
pub const SIDEBAR_STRIP_MARGIN: f32 = 4.0;
const ICON_PITCH: f32 = SIDEBAR_ICON_SIZE + SIDEBAR_ICON_GAP;
pub const SIDEBAR_TOOLBAR_GAP: f32 = 8.0;
const LEAST_ICON_PITCH: f32 = 20.0;
const MORE_PANELS: &str = "more panels";
const DRAGGED_ICON_OPACITY: f32 = 0.35;
const DROP_LINE_HEIGHT: f32 = 22.0;

fn count_badge(count: usize, rtl: bool, palette: &DockPalette) -> impl IntoElement {
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    div()
        .absolute()
        .bottom_0()
        .map(|badge| if rtl { badge.left_0() } else { badge.right_0() })
        .min_w(px(12.0))
        .h(px(12.0))
        .px(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(palette.accent)
        .text_color(palette.accent_text)
        .text_size(px(9.0))
        .line_height(px(12.0))
        .child(text)
}

/// Whether both side bars may show at their minimum beside a middle layout that needs
/// `middle_least` on a screen `screen_width` wide; an unknown screen (`0`) always fits.
pub fn both_side_bars_fit(screen_width: f32, middle_least: f32) -> bool {
    screen_width <= 0.0 || middle_least + 2.0 * SIDEBAR_MIN_WIDTH <= screen_width
}

/// Computed horizontal geometry for one icon button in a side-bar strip.
#[derive(Clone, Debug, PartialEq)]
pub struct SideBarStripIconLayout {
    pub panel_name: String,
    pub panel_index: usize,
    pub x: f32,
    pub width: f32,
}

/// Resolved single-row geometry for a side-bar strip: the panel icons that fit, the panels behind
/// the "»" button at `more_x`, the room left for the active panel's toolbar, and the trailing
/// options menu button.
#[derive(Clone, Debug, PartialEq)]
pub struct SideBarStripLayout {
    pub strip_width: f32,
    pub icons: Vec<SideBarStripIconLayout>,
    pub hidden: Vec<String>,
    pub more_x: f32,
    pub menu_button_x: f32,
    pub menu_button_visible: bool,
    pub toolbar_room: f32,
}

fn icon_room(strip_width: f32) -> f32 {
    strip_width - DOCK_MENU_BUTTON_SIZE - 3.0 * SIDEBAR_STRIP_MARGIN
}

fn icon_pitch(count: usize, strip_width: f32) -> f32 {
    let room = icon_room(strip_width);
    let gaps = count.saturating_sub(1).max(1) as f32;
    let without_narrowing = (room - SIDEBAR_ICON_SIZE) / gaps;
    let pitch = if without_narrowing >= SIDEBAR_ICON_SIZE {
        without_narrowing
    } else {
        room / count.max(1) as f32
    };
    pitch.clamp(LEAST_ICON_PITCH, ICON_PITCH)
}

fn icon_width(pitch: f32) -> f32 {
    pitch.min(SIDEBAR_ICON_SIZE)
}

/// The indexes of the panels whose icons show: all, or the first that fit beside the "»" button.
/// The active panel takes the last place when its own is hidden.
fn shown_icons(count: usize, active: Option<usize>, strip_width: f32) -> Vec<usize> {
    let room = icon_room(strip_width);
    if count as f32 * LEAST_ICON_PITCH <= room {
        return (0..count).collect();
    }
    let fit = ((room - SIDEBAR_ICON_SIZE) / LEAST_ICON_PITCH).max(1.0) as usize;
    let mut shown: Vec<usize> = (0..fit).collect();
    if let Some(active) = active.filter(|active| *active >= fit) {
        shown[fit - 1] = active;
    }
    shown
}

/// Computes icon, toolbar-room, and menu-button geometry for a side-bar header strip of `strip_width`.
pub fn compute_sidebar_strip_layout(
    panel_names: &[String],
    active: Option<&str>,
    strip_width: f32,
) -> SideBarStripLayout {
    let strip_width = strip_width.max(0.0);
    let active = active.and_then(|active| panel_names.iter().position(|name| name == active));
    let shown = shown_icons(panel_names.len(), active, strip_width);
    let pitch = icon_pitch(panel_names.len(), strip_width);
    let icons: Vec<_> = shown
        .iter()
        .enumerate()
        .map(|(place, &panel_index)| SideBarStripIconLayout {
            panel_name: panel_names[panel_index].clone(),
            panel_index,
            x: SIDEBAR_STRIP_MARGIN + place as f32 * pitch,
            width: icon_width(pitch),
        })
        .collect();
    let hidden: Vec<String> = (0..panel_names.len())
        .filter(|index| !shown.contains(index))
        .map(|index| panel_names[index].clone())
        .collect();
    let more_x = icons
        .last()
        .map_or(SIDEBAR_STRIP_MARGIN, |icon| icon.x + icon.width);
    let icons_right = if hidden.is_empty() {
        more_x
    } else {
        more_x + SIDEBAR_ICON_SIZE
    };

    let menu_button_visible = !panel_names.is_empty();
    let menu_button_x = (strip_width - SIDEBAR_STRIP_MARGIN - DOCK_MENU_BUTTON_SIZE).max(0.0);
    let toolbar_room =
        (menu_button_x - SIDEBAR_STRIP_MARGIN - icons_right - SIDEBAR_TOOLBAR_GAP).max(0.0);

    SideBarStripLayout {
        strip_width,
        icons,
        hidden,
        more_x,
        menu_button_x,
        menu_button_visible,
        toolbar_room,
    }
}

/// Which edge of the window a side bar occupies (logical start/end before RTL mirroring).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    const fn owner(self) -> u64 {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}

/// Per-edge side bar state stored outside `DockAreaState` (ADR 0032).
#[derive(Clone, Debug, PartialEq)]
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

    fn take(&mut self, panel_name: &str) {
        let Some(index) = self.panels.iter().position(|p| p == panel_name) else {
            return;
        };
        self.panels.remove(index);
        if self.active.as_deref() == Some(panel_name) {
            let neighbour = index.min(self.panels.len().saturating_sub(1));
            self.active = self.panels.get(neighbour).cloned();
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
#[derive(Clone, Debug, PartialEq)]
pub struct SideBarFrameState {
    pub left: SideBarSlot,
    pub right: SideBarSlot,
    pub ai_on_start: bool,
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

    pub fn swap(&mut self) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.ai_on_start = !self.ai_on_start;
    }

    pub fn toggle(&mut self, edge: SideBarEdge, both_fit: bool) {
        let opening = !self.slot(edge).open;
        if opening {
            let slot = self.slot_mut(edge);
            if slot.active.is_none() {
                slot.active = slot.panels.first().cloned();
            }
            slot.open = true;
            self.keep_one_unless_both_fit(edge, both_fit);
        } else {
            self.slot_mut(edge).open = false;
        }
    }

    pub fn click_icon(&mut self, edge: SideBarEdge, panel_name: &str, both_fit: bool) {
        self.slot_mut(edge).click_icon(panel_name);
        if self.slot(edge).open {
            self.keep_one_unless_both_fit(edge, both_fit);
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

    /// Resizes `edge` to `target_width`, clamping to [`Self::side_bar_room`] and collapsing below
    /// [`SIDEBAR_MIN_WIDTH`].
    pub fn resize_edge_to(
        &mut self,
        edge: SideBarEdge,
        target_width: f32,
        window_width: f32,
        middle_min_width: f32,
    ) -> f32 {
        if !self.slot(edge).open {
            return 0.0;
        }
        let room = self.side_bar_room(window_width, middle_min_width);
        let target = target_width.max(0.0);
        let kept = if target < SIDEBAR_MIN_WIDTH {
            target
        } else {
            target.min(room).round()
        };
        self.slot_mut(edge).resize_or_collapse(kept);
        self.effective_width(edge, window_width, middle_min_width)
    }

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
    pub fn show_panel(&mut self, panel_name: &str, both_fit: bool) -> Option<SideBarEdge> {
        let edge = self.contains_panel(panel_name)?;
        let slot = self.slot_mut(edge);
        slot.active = Some(panel_name.to_string());
        slot.open = true;
        self.keep_one_unless_both_fit(edge, both_fit);
        Some(edge)
    }

    /// Removes `panel_name` from whichever side bar owns it, taking its icon off the strip.
    pub fn remove_panel(&mut self, panel_name: &str) -> Option<SideBarEdge> {
        let edge = self.contains_panel(panel_name)?;
        self.slot_mut(edge).take(panel_name);
        Some(edge)
    }

    /// Puts `panel_name` on `edge`'s strip at `index` and shows it.
    pub fn insert_panel(&mut self, panel_name: &str, edge: SideBarEdge, index: usize) {
        self.remove_panel(panel_name);
        let slot = self.slot_mut(edge);
        slot.panels
            .insert(index.min(slot.panels.len()), panel_name.to_owned());
        slot.active = Some(panel_name.to_owned());
        slot.open = true;
    }

    pub(crate) fn drop_target(
        &self,
        at: Point<Pixels>,
        header: &HeaderState,
    ) -> Option<(SideBarEdge, usize)> {
        let strips = header.side_bar_strips.borrow();
        [SideBarEdge::Left, SideBarEdge::Right]
            .into_iter()
            .filter(|edge| self.slot(*edge).open)
            .find_map(|edge| {
                let strip = strips.get(&edge.owner())?;
                let from_start = if self.rtl {
                    strip.right() - at.x
                } else {
                    at.x - strip.left()
                };
                if !strip.contains(&at) {
                    return None;
                }
                let slot = self.slot(edge);
                let width = f32::from(strip.size.width);
                let layout =
                    compute_sidebar_strip_layout(&slot.panels, slot.active.as_deref(), width);
                let pitch = icon_pitch(slot.panels.len(), width);
                let place = (f32::from(from_start) - SIDEBAR_STRIP_MARGIN) / pitch;
                let place = place.round().max(0.0) as usize;
                let index = match (layout.icons.get(place), layout.icons.last()) {
                    (Some(icon), _) => icon.panel_index,
                    (None, Some(last)) => last.panel_index + 1,
                    (None, None) => 0,
                };
                Some((edge, index))
            })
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

    pub(crate) fn keep_one_unless_both_fit(&mut self, preferred: SideBarEdge, both_fit: bool) {
        if self.left.open && self.right.open && !both_fit {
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
        self.insert_panel(panel_name, edge, usize::MAX);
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
        if self.remove_panel(panel_name).is_none() {
            return Err(DockError::PanelNotFound(panel_name.to_string()));
        }
        dock_area.update(cx, |area, cx| {
            area.add_panel_view(entry.panel_view(), placement, None, window, cx);
        });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_edge_with_options(
        &self,
        edge: SideBarEdge,
        visual_left: bool,
        rendered_width: f32,
        meta_of: &dyn Fn(&str) -> Option<DockPanelMeta>,
        catalog: &PanelCatalog,
        labels: &DockLabels,
        header: &Rc<HeaderState>,
        callbacks: SideBarCallbacks,
        drag: Option<&IconDrag>,
        locked: bool,
        open_menu: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let slot = self.slot(edge);
        if !slot.open {
            let closed_id = match edge {
                SideBarEdge::Left => "hikari-sb-closed-left",
                SideBarEdge::Right => "hikari-sb-closed-right",
            };
            return div().id(closed_id).w(px(0.0)).into_any_element();
        }

        let strip_layout = compute_sidebar_strip_layout(
            &slot.panels,
            slot.active.as_deref(),
            rendered_width.max(SIDEBAR_MIN_WIDTH),
        );
        let toolbar = slot
            .active
            .as_deref()
            .and_then(|name| catalog.get(name))
            .and_then(|entry| {
                let panel = entry.panel_view();
                cx.set_global(DockToolbarRoom(strip_layout.toolbar_room));
                PanelHandle::of(&panel)?.title_suffix(window, cx)
            });

        let palette = DockPalette::from_app(cx);
        let theme = HikariTheme::try_global(cx);
        let bridge = IconBridge::try_global(cx);
        let sidebar_label = match edge {
            SideBarEdge::Left => labels.left_sidebar.clone(),
            SideBarEdge::Right => labels.right_sidebar.clone(),
        };
        let owner = edge.owner();
        let edge_ix = owner as usize;
        let SideBarCallbacks {
            on_click_icon,
            on_menu,
            on_more,
        } = callbacks;

        let strip_bounds = header
            .side_bar_strips
            .borrow()
            .get(&owner)
            .copied()
            .unwrap_or_default();
        let rtl = self.rtl;
        let bounds_in_strip = move |from_start: bool, offset: f32, width: f32, height: f32| {
            let x = if from_start == rtl {
                strip_bounds.right() - px(offset + width)
            } else {
                strip_bounds.left() + px(offset)
            };
            let y = strip_bounds.top() + px((SIDEBAR_STRIP_HEIGHT - height) / 2.0);
            Bounds::new(point(x, y), size(px(width), px(height)))
        };
        let shown_ix = slot
            .active
            .as_ref()
            .and_then(|active| {
                let icons = &mut strip_layout.icons.iter();
                icons.position(|icon| icon.panel_name == *active)
            })
            .unwrap_or(0);
        let shown_title = slot
            .active
            .as_deref()
            .and_then(|name| catalog.get(name))
            .map(|entry| entry.title());
        let more = (!strip_layout.hidden.is_empty()).then_some(MORE_PANELS);
        let icon_focus: Rc<[FocusHandle]> = strip_layout
            .icons
            .iter()
            .map(|icon| icon.panel_name.as_str())
            .chain(more)
            .enumerate()
            .map(|(ix, name)| {
                let stops = &header.side_bar_stops;
                stops.handle(owner, Some(name), ix == shown_ix, window, cx)
            })
            .collect();
        let menu_focus = header.side_bar_stops.handle(owner, None, true, window, cx);
        let by_keyboard = window.last_input_was_keyboard();

        let pitch = icon_pitch(slot.panels.len(), strip_layout.strip_width);
        let mut icons = h_flex()
            .id(("hikari-sb-tabs", edge_ix))
            .role(accesskit::Role::TabList)
            .aria_label(shown_title.clone().unwrap_or_else(|| sidebar_label.clone()))
            .aria_size_of_set(slot.panels.len())
            .absolute()
            .top(px((SIDEBAR_STRIP_HEIGHT - SIDEBAR_ICON_SIZE) / 2.0))
            .gap(px(pitch - icon_width(pitch)))
            .items_center();
        icons = if self.rtl {
            icons.right(px(SIDEBAR_STRIP_MARGIN)).flex_row_reverse()
        } else {
            icons.left(px(SIDEBAR_STRIP_MARGIN))
        };
        for (ix, placed) in strip_layout.icons.iter().enumerate() {
            let name = &placed.panel_name;
            let meta = meta_of(name);
            let title = meta
                .as_ref()
                .map(|m| m.title.clone())
                .unwrap_or_else(|| name.clone().into());
            let title = labels.side_bar_title(name, &title);
            let badge = header.badges.borrow().get(name).copied();
            let label = match badge {
                Some(count) => SharedString::from(format!("{title} ({count})")),
                None => title,
            };
            let is_active = slot.active.as_deref() == Some(name.as_str());
            let role = meta
                .as_ref()
                .and_then(|m| m.icon.clone())
                .unwrap_or_else(|| "panels".into());
            let icon_el = bridge.zip(theme).and_then(|(bridge, theme)| {
                bridge.icon_element(
                    role.as_ref(),
                    px(16.0),
                    theme.resolved.roles.text(),
                    theme.resolved.roles.accent(),
                    self.rtl,
                    window,
                )
            });
            let name_for_click = name.clone();
            let name_for_menu = name.clone();
            let name_for_key = name.clone();
            let icon_bounds = bounds_in_strip(true, placed.x, placed.width, SIDEBAR_ICON_SIZE);
            let click = on_click_icon.clone();
            let menu = on_menu.clone();
            let menu_key = on_menu.clone();
            let dragged = drag.is_some_and(|drag| drag.panel == *name);
            let drag_icon = SideBarIcon(name.clone());
            icons = icons.child(
                div()
                    .id(("hikari-sb-tab", edge_ix * 256 + placed.panel_index))
                    .role(accesskit::Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(is_active)
                    .aria_position_in_set(placed.panel_index)
                    .track_focus(&icon_focus[ix])
                    .flex_none()
                    .w(px(placed.width))
                    .h(px(SIDEBAR_ICON_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(palette.radius)
                    .when(is_active, |d| d.bg(palette.select))
                    .when(!is_active, |d| d.hover(|s| s.bg(palette.hover)))
                    .map(|icon| with_dock_tooltip(icon, label, cx))
                    .children(icon_el)
                    .children(badge.map(|count| count_badge(count, self.rtl, &palette)))
                    .when(dragged, |icon| icon.opacity(DRAGGED_ICON_OPACITY))
                    .when(!locked, |icon| {
                        icon.on_drag(drag_icon, |_, _, _, cx| cx.new(|_| Empty))
                    })
                    .when(by_keyboard && icon_focus[ix].is_focused(window), |icon| {
                        icon.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(palette.radius)
                                .border_1()
                                .border_color(palette.focus),
                        )
                    })
                    .on_click(move |event, window, cx| {
                        let enter = matches!(
                            event,
                            ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter
                        );
                        if !enter {
                            click(edge, name_for_click.clone(), window, cx)
                        }
                    })
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        cx.stop_propagation();
                        menu(
                            name_for_menu.clone(),
                            event.position,
                            Some(icon_bounds),
                            window,
                            cx,
                        );
                    })
                    .on_action(move |_: &ShowFocusedContextMenu, window, cx| {
                        menu_key(
                            name_for_key.clone(),
                            icon_bounds.origin,
                            Some(icon_bounds),
                            window,
                            cx,
                        );
                    }),
            );
        }

        let more_button = icon_focus.get(strip_layout.icons.len()).map(|focus| {
            let hidden = strip_layout.hidden.clone();
            let bounds = bounds_in_strip(
                true,
                strip_layout.more_x,
                SIDEBAR_ICON_SIZE,
                SIDEBAR_ICON_SIZE,
            );
            let waiting: usize = {
                let badges = header.badges.borrow();
                hidden.iter().filter_map(|name| badges.get(name)).sum()
            };
            let icon = bridge.zip(theme).and_then(|(bridge, theme)| {
                let roles = &theme.resolved.roles;
                bridge.icon_element(
                    "menu-more",
                    px(16.0),
                    roles.text(),
                    roles.accent(),
                    self.rtl,
                    window,
                )
            });
            div()
                .id(("hikari-sb-more", edge_ix))
                .role(accesskit::Role::Button)
                .aria_label(labels.more_panels.clone())
                .track_focus(focus)
                .absolute()
                .top(px((SIDEBAR_STRIP_HEIGHT - SIDEBAR_ICON_SIZE) / 2.0))
                .map(|button| {
                    if rtl {
                        button.right(px(strip_layout.more_x))
                    } else {
                        button.left(px(strip_layout.more_x))
                    }
                })
                .size(px(SIDEBAR_ICON_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(palette.radius)
                .hover(|s| s.bg(palette.hover))
                .map(|button| with_dock_tooltip(button, labels.more_panels.clone(), cx))
                .children(icon)
                .when(waiting > 0, |button| {
                    button.child(count_badge(waiting, rtl, &palette))
                })
                .when(by_keyboard && focus.is_focused(window), |button| {
                    button.child(focus_frame(&palette))
                })
                .on_click(move |_, window, cx| on_more(hidden.clone(), bounds, window, cx))
        });

        let menu_icon = panel_menu_icon(self.rtl, window, cx);
        let drop_index = drag
            .and_then(|drag| drag.over)
            .and_then(|(over, index)| (over == edge).then_some(index))
            .map(|index| {
                let icons = &mut strip_layout.icons.iter();
                icons
                    .position(|icon| icon.panel_index >= index)
                    .unwrap_or(strip_layout.icons.len())
            });
        let mut strip = div()
            .id(("hikari-sb-strip", edge_ix))
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(SIDEBAR_STRIP_HEIGHT))
            .bg(palette.panel)
            .when(drop_index.is_some(), |strip| {
                strip.bg(palette.drop_fill).child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(palette.accent),
                )
            })
            .child(
                canvas(
                    {
                        let header = header.clone();
                        move |bounds, window, _| {
                            let old = header.side_bar_strips.borrow_mut().insert(owner, bounds);
                            if old != Some(bounds) {
                                window.redraw_before_present();
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(icons)
            .children(more_button)
            .children(drop_index.map(|index| {
                let start = px(SIDEBAR_STRIP_MARGIN + index as f32 * pitch - 3.0);
                div()
                    .absolute()
                    .top(px((SIDEBAR_STRIP_HEIGHT - DROP_LINE_HEIGHT) / 2.0))
                    .map(|line| {
                        if rtl {
                            line.right(start)
                        } else {
                            line.left(start)
                        }
                    })
                    .w(px(2.0))
                    .h(px(DROP_LINE_HEIGHT))
                    .bg(palette.accent)
            }))
            .on_key_down({
                let icon_focus = icon_focus.clone();
                let menu_focus = menu_focus.clone();
                move |event: &KeyDownEvent, window, cx| {
                    let current = icon_focus.iter().position(|icon| icon.is_focused(window));
                    if current.is_none() && !menu_focus.is_focused(window) {
                        return;
                    }
                    if activates_control(event) {
                        cx.stop_propagation();
                        return;
                    }
                    let forward = match event.keystroke.key.as_str() {
                        "left" => rtl,
                        "right" => !rtl,
                        _ => return,
                    };
                    let Some(current) = current else { return };
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    cx.stop_propagation();
                    let next = if forward {
                        current.checked_add(1)
                    } else {
                        current.checked_sub(1)
                    };
                    if let Some(icon) = next.and_then(|ix| icon_focus.get(ix)) {
                        window.focus(icon, cx);
                        mark_tab_focus(window, cx);
                    }
                }
            });
        let focused = slot
            .active
            .as_deref()
            .and_then(|name| catalog.get(name))
            .is_some_and(|entry| entry.focus_handle(cx).contains_focused(window, cx));
        if focused {
            strip = strip.child(panel_focus_mark(palette.accent, self.rtl, window));
        }
        if let Some(active_name) = slot.active.clone() {
            let expanded = open_menu == Some(active_name.as_str());
            let menu = on_menu.clone();
            let strip_menu = on_menu.clone();
            let strip_target = active_name.clone();
            let button = bounds_in_strip(
                false,
                SIDEBAR_STRIP_MARGIN,
                DOCK_MENU_BUTTON_SIZE,
                DOCK_MENU_BUTTON_SIZE,
            );
            strip = strip.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                strip_menu(
                    strip_target.clone(),
                    event.position,
                    Some(button),
                    window,
                    cx,
                );
            });
            if let Some(toolbar) = toolbar {
                let beside_menu = px(2.0 * SIDEBAR_STRIP_MARGIN + DOCK_MENU_BUTTON_SIZE);
                strip = strip.child(
                    div()
                        .id(("hikari-sb-toolbar", edge_ix))
                        .absolute()
                        .top_0()
                        .h_full()
                        .map(|d| {
                            if self.rtl {
                                d.left(beside_menu)
                            } else {
                                d.right(beside_menu)
                            }
                        })
                        .max_w(px(strip_layout.toolbar_room))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(toolbar),
                );
            }
            if strip_layout.menu_button_visible {
                strip = strip.child(
                    div()
                        .id(("hikari-sb-menu", edge_ix))
                        .role(accesskit::Role::Button)
                        .aria_label(labels.more_options.clone())
                        .when_some(shown_title, |button, title| button.aria_description(title))
                        .aria_expanded(expanded)
                        .track_focus(&menu_focus)
                        .absolute()
                        .map(|d| {
                            if self.rtl {
                                d.left(px(SIDEBAR_STRIP_MARGIN))
                            } else {
                                d.right(px(SIDEBAR_STRIP_MARGIN))
                            }
                        })
                        .top(px((SIDEBAR_STRIP_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0))
                        .size(px(DOCK_MENU_BUTTON_SIZE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(palette.radius)
                        .hover(|s| s.bg(palette.hover))
                        .children(menu_icon)
                        .when(by_keyboard && menu_focus.is_focused(window), |button| {
                            button.child(focus_frame(&palette))
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_click(move |event, window, cx| {
                            menu(
                                active_name.clone(),
                                event.position(),
                                Some(button),
                                window,
                                cx,
                            )
                        }),
                );
            }
        }

        let body = if slot.panels.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.muted)
                .child(labels.empty_sidebar.clone())
                .into_any_element()
        } else if let Some(entry) = slot.active.as_deref().and_then(|name| catalog.get(name)) {
            div()
                .id(("hikari-sb-pane", edge_ix))
                .track_focus(&entry.focus_handle(cx).tab_stop(false))
                .role(accesskit::Role::Pane)
                .aria_label(entry.title())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(px(PANEL_BODY_MARGIN))
                .bg(palette.field)
                .child(pointer_tracker(entry.name().to_owned()))
                .child(if entry.self_cached() {
                    div()
                        .size_full()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .child(entry.any_view())
                        .into_any_element()
                } else {
                    cached_panel_view(entry.any_view())
                })
                .into_any_element()
        } else {
            div().flex_1().into_any_element()
        };

        let content = v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(strip)
            .child(body);
        div()
            .id(("hikari-sb-open", edge_ix))
            .role(accesskit::Role::Group)
            .aria_label(sidebar_label)
            .relative()
            .flex_shrink_0()
            .w(px(rendered_width.max(SIDEBAR_MIN_WIDTH)))
            .h_full()
            .bg(palette.panel)
            .when(visual_left, |d| {
                d.border_r(palette.separator_thickness)
                    .border_color(palette.line)
            })
            .when(!visual_left, |d| {
                d.border_l(palette.separator_thickness)
                    .border_color(palette.line)
            })
            .child(content)
            .into_any_element()
    }

    pub(crate) fn render_resize_grip(
        &self,
        edge: SideBarEdge,
        visual_left: bool,
        rendered_width: f32,
        resizing: bool,
        on_grip_down: GripDown,
        cx: &App,
    ) -> Option<AnyElement> {
        if !self.slot(edge).open {
            return None;
        }
        let palette = DockPalette::from_app(cx);
        let edge_ix = edge.owner() as usize;
        let inset = rendered_width.max(SIDEBAR_MIN_WIDTH) - 6.0;
        let grip = div()
            .id(("hikari-sb-grip", edge_ix))
            .absolute()
            .top_0()
            .h_full()
            .w(px(11.0))
            .when(visual_left, |d| d.left(px(inset)))
            .when(!visual_left, |d| d.right(px(inset)))
            .occlude()
            .cursor_col_resize()
            .when(resizing, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(5.0))
                        .w(px(1.0))
                        .h_full()
                        .bg(palette.accent),
                )
            })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                on_grip_down(edge, event.position, window, cx);
            });
        Some(grip.into_any_element())
    }
}

pub(crate) struct SideBarIcon(pub(crate) String);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct IconDrag {
    pub(crate) panel: String,
    pub(crate) over: Option<(SideBarEdge, usize)>,
}

type IconClick = Rc<dyn Fn(SideBarEdge, String, &mut Window, &mut App)>;
type MenuOpen = Rc<dyn Fn(String, Point<Pixels>, Option<Bounds<Pixels>>, &mut Window, &mut App)>;
pub(crate) type GripDown = Rc<dyn Fn(SideBarEdge, Point<Pixels>, &mut Window, &mut App)>;

pub(crate) type MoreOpen = Rc<dyn Fn(Vec<String>, Bounds<Pixels>, &mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct SideBarCallbacks {
    pub(crate) on_click_icon: IconClick,
    pub(crate) on_menu: MenuOpen,
    pub(crate) on_more: MoreOpen,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_that_do_not_fit_go_behind_a_button_and_drops_land_between_the_shown_ones() {
        let names: Vec<String> = (0..20).map(|ix| format!("panel{ix}")).collect();
        for strip_width in [SIDEBAR_MIN_WIDTH, SIDEBAR_DEFAULT_WIDTH, 600.0] {
            for count in 1..=names.len() {
                for active in [0, count - 1] {
                    let case = format!("{count} icons in {strip_width} px, {active} active");
                    let active = names[active].as_str();
                    let layout =
                        compute_sidebar_strip_layout(&names[..count], Some(active), strip_width);
                    let icons = &layout.icons;
                    for pair in icons.windows(2) {
                        assert!(pair[0].x + pair[0].width <= pair[1].x + 0.01, "{case}");
                    }
                    assert!(icons.iter().all(|icon| icon.width >= 20.0), "{case}");
                    assert!(icons.iter().any(|icon| icon.panel_name == active), "{case}");
                    assert_eq!(icons.len() + layout.hidden.len(), count, "{case}");
                    let more = if layout.hidden.is_empty() {
                        0.0
                    } else {
                        SIDEBAR_ICON_SIZE
                    };
                    let end = layout.menu_button_x - SIDEBAR_STRIP_MARGIN;
                    assert!(layout.more_x + more <= end + 0.01, "{case}");

                    let mut bars = SideBarFrameState::with_defaults(&[], &[], 2400.0);
                    bars.left.panels = names[..count].to_vec();
                    bars.left.active = Some(active.to_owned());
                    bars.left.open = true;
                    let header = HeaderState::default();
                    let strip = Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(strip_width), px(SIDEBAR_STRIP_HEIGHT)),
                    );
                    let owner = SideBarEdge::Left.owner();
                    header.side_bar_strips.borrow_mut().insert(owner, strip);
                    for icon in icons {
                        let target = bars.drop_target(point(px(icon.x), px(15.0)), &header);
                        assert_eq!(
                            target,
                            Some((SideBarEdge::Left, icon.panel_index)),
                            "{case}"
                        );
                    }
                }
            }
        }
        let twelve = compute_sidebar_strip_layout(&names[..12], None, SIDEBAR_DEFAULT_WIDTH);
        assert_eq!((twelve.icons[11].x, twelve.icons[11].width), (268.0, 24.0));
        let narrow = compute_sidebar_strip_layout(&names, Some("panel17"), SIDEBAR_MIN_WIDTH);
        assert_eq!(narrow.icons.last().unwrap().panel_name, "panel17");
        assert_eq!(narrow.hidden.last().unwrap(), "panel19");
    }

    #[gpui::test]
    fn sidebar_panel_caching_isolates_sibling_notifications_and_preserves_bounds(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::Cell;

        use gpui::{Context, EventEmitter, Focusable, Render, VisualTestContext};
        use gpui_component::dock::{BasePanel, Panel, PanelEvent};

        use crate::panel::DockPanelEntry;

        struct SidebarPanel {
            focus: FocusHandle,
            renders: Rc<Cell<usize>>,
            bounds: Rc<Cell<Bounds<Pixels>>>,
        }

        impl EventEmitter<PanelEvent> for SidebarPanel {}

        impl Focusable for SidebarPanel {
            fn focus_handle(&self, _cx: &App) -> FocusHandle {
                self.focus.clone()
            }
        }

        impl BasePanel for SidebarPanel {
            fn panel_name(&self) -> &'static str {
                "Notes"
            }
        }

        impl Panel for SidebarPanel {
            fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                "Notes"
            }
        }

        impl Render for SidebarPanel {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                let bounds_slot = Rc::clone(&self.bounds);
                div().size_full().child(
                    canvas(move |bounds, _, _| bounds_slot.set(bounds), |_, _, _, _| {})
                        .size_full(),
                )
            }
        }

        struct SiblingPanel {
            renders: Rc<Cell<usize>>,
        }

        impl Render for SiblingPanel {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                div().size_full()
            }
        }

        struct Host {
            sidebars: SideBarFrameState,
            catalog: PanelCatalog,
            labels: DockLabels,
            header: Rc<HeaderState>,
            sibling: Entity<SiblingPanel>,
        }

        impl Render for Host {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let meta_of = |name: &str| self.catalog.get(name).map(|e| e.meta().clone());
                let callbacks = SideBarCallbacks {
                    on_click_icon: Rc::new(|_, _, _, _| {}),
                    on_menu: Rc::new(|_, _, _, _, _| {}),
                    on_more: Rc::new(|_, _, _, _| {}),
                };
                let sb = self.sidebars.render_edge_with_options(
                    SideBarEdge::Left,
                    true,
                    SIDEBAR_DEFAULT_WIDTH,
                    &meta_of,
                    &self.catalog,
                    &self.labels,
                    &self.header,
                    callbacks,
                    None,
                    false,
                    None,
                    window,
                    cx,
                );
                h_flex()
                    .size_full()
                    .child(sb)
                    .child(div().flex_1().h_full().child(self.sibling.clone()))
            }
        }

        cx.update(crate::init);
        let sb_renders = Rc::new(Cell::new(0usize));
        let sb_bounds = Rc::new(Cell::new(Bounds::default()));
        let sibling_renders = Rc::new(Cell::new(0usize));
        let mut sb_panel_slot = None;
        let mut sibling_slot = None;

        let window = cx.add_window(|_, cx| {
            let sb_panel = cx.new(|cx| SidebarPanel {
                focus: cx.focus_handle(),
                renders: Rc::clone(&sb_renders),
                bounds: Rc::clone(&sb_bounds),
            });
            let sibling = cx.new(|_| SiblingPanel {
                renders: Rc::clone(&sibling_renders),
            });
            let catalog = PanelCatalog::new();
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new("Notes", "Notes"),
                sb_panel.clone(),
            ));
            let mut sidebars = SideBarFrameState::with_defaults(&["Notes"], &[], 2400.0);
            sidebars.left.open = true;
            sb_panel_slot = Some(sb_panel);
            sibling_slot = Some(sibling.clone());
            Host {
                sidebars,
                catalog,
                labels: DockLabels::default(),
                header: Rc::new(HeaderState::default()),
                sibling,
            }
        });

        let sb_panel = sb_panel_slot.expect("sidebar panel");
        let sibling = sibling_slot.expect("sibling panel");
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_resize(size(px(900.0), px(500.0)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let initial_sb = sb_renders.get();
        let initial_sibling = sibling_renders.get();
        assert!(initial_sb >= 1 && initial_sibling >= 1);
        let b0 = sb_bounds.get();
        assert!(
            b0.size.width > px(300.0) && b0.size.height > px(440.0),
            "cached sidebar panel must fill its body: {b0:?}"
        );

        vcx.update(|_, cx| sibling.update(cx, |_, cx| cx.notify()));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(sibling_renders.get() > initial_sibling);
        assert_eq!(
            sb_renders.get(),
            initial_sb,
            "notifying sibling must not re-render cached sidebar panel"
        );

        let before_sb_notify = sb_renders.get();
        vcx.update(|_, cx| sb_panel.update(cx, |_, cx| cx.notify()));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(sb_renders.get() > before_sb_notify);

        let before_resize = sb_renders.get();
        vcx.simulate_resize(size(px(900.0), px(650.0)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(sb_renders.get() > before_resize);
        assert!(sb_bounds.get().size.height > b0.size.height + px(100.0));
    }
}
