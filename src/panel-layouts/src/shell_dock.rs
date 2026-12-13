use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use hikari_dock::geometry::ScreenRect;
use hikari_dock::sidebars::SIDEBAR_DEFAULT_WIDTH;
use hikari_i18n::I18n;
use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};
use hikari_workspace::side_bars::{SideBarId, SideBarStart, SideBars, default_side_bars, side_of};

use crate::arrangement::{
    LayoutRect, MAX_LAYOUT_BYTES, WorkspaceArrangement, keep_floating_payload_on_screens,
    plugin_panel_id, remember_plugin_panel,
};
use crate::presets::{
    PRESET_EDITING, PRESET_KARAOKE, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING,
};
use crate::workspace_layout::WorkspaceLayoutController;

/// Standard corner leg size (logical pixels) for the focused-panel accent triangle.
pub const PANEL_FOCUS_MARK_LEG_PX: f32 = 9.0;

/// Major panels visited by F6 / Shift+F6 panel cycling in canonical order.
pub const F6_MAJOR_PANELS: &[&str] = &["Grid", "Reference", "Video", "Audio", "Editor"];

/// Special F6 target representing the active automation/job progress card.
pub const PROGRESS_CARD_TARGET: &str = "ProgressCard";

/// Accent corner triangle painted in the top-right (LTR) or top-left (RTL) corner of the focused
/// panel's header bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelFocusMark {
    pub visible: bool,
    pub colour: Colour,
    pub leg: f32,
    pub mirrored: bool,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub accepts_pointer: bool,
}

impl PanelFocusMark {
    /// Computes the corner mark geometry for a header of `header_width` logical pixels.
    pub fn compute(visible: bool, theme: BuiltinTheme, header_width: f32, rtl: bool) -> Self {
        let colour = builtin_resolved(theme, &ThemePicks::default())
            .roles
            .accent();
        let leg = PANEL_FOCUS_MARK_LEG_PX;
        let left = if rtl {
            0.0
        } else {
            (header_width - leg).max(0.0)
        };
        Self {
            visible,
            colour,
            leg,
            mirrored: rtl,
            left,
            top: 0.0,
            width: leg,
            height: leg,
            accepts_pointer: false,
        }
    }

    /// Returns true when local header coordinate `(x, y)` lies inside the painted corner triangle.
    pub fn contains_point(self, x: f32, y: f32) -> bool {
        if !self.visible || y < self.top || y > self.top + self.leg {
            return false;
        }
        let dy = y - self.top;
        if self.mirrored {
            let dx = x - self.left;
            dx >= 0.0 && dx + dy <= self.leg
        } else {
            let right = self.left + self.leg;
            let dx = right - x;
            dx >= 0.0 && dx + dy <= self.leg
        }
    }
}

/// Active window identifier used by [`PanelFocusRouter`] to verify floating-window activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveWindowTarget {
    Main,
    Floating(String),
}

/// Focus router for major-panel F6 cycling, per-panel control focus memory, pointer-follow focus,
/// non-retargeting Reference focus, and corner focus mark state.
#[derive(Debug, Clone)]
pub struct PanelFocusRouter {
    focused_panel: String,
    focused_control: String,
    active_window: ActiveWindowTarget,
    last_control_by_panel: BTreeMap<String, String>,
    editing_target: Option<String>,
    reference_target: Option<String>,
    progress_card_visible: bool,
    focus_follows_pointer: bool,
    popup_open: bool,
    rtl: bool,
    theme: BuiltinTheme,
}

impl Default for PanelFocusRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl PanelFocusRouter {
    pub fn new() -> Self {
        Self {
            focused_panel: "Grid".to_owned(),
            focused_control: "editingGrid".to_owned(),
            active_window: ActiveWindowTarget::Main,
            last_control_by_panel: BTreeMap::from([
                ("Grid".to_owned(), "editingGrid".to_owned()),
                ("Reference".to_owned(), "referenceGrid".to_owned()),
                ("Video".to_owned(), "videoSurface".to_owned()),
                ("Audio".to_owned(), "audioSurface".to_owned()),
                ("Editor".to_owned(), "lineText".to_owned()),
            ]),
            editing_target: None,
            reference_target: None,
            progress_card_visible: false,
            focus_follows_pointer: false,
            popup_open: false,
            rtl: false,
            theme: BuiltinTheme::Dark,
        }
    }

    pub fn focused_panel(&self) -> &str {
        &self.focused_panel
    }

    pub fn focused_control(&self) -> &str {
        &self.focused_control
    }

    pub fn active_window(&self) -> &ActiveWindowTarget {
        &self.active_window
    }

    pub fn set_editing_target(&mut self, target: Option<String>) {
        self.editing_target = target;
    }

    pub fn editing_target(&self) -> Option<&str> {
        self.editing_target.as_deref()
    }

    pub fn set_reference_target(&mut self, target: Option<String>) {
        self.reference_target = target;
    }

    pub fn reference_target(&self) -> Option<&str> {
        self.reference_target.as_deref()
    }

    /// Returns whether content commands may run on `target` (refused for the read-only Reference).
    pub fn allow_content_command(&self, target: &str) -> bool {
        self.editing_target.as_deref() == Some(target)
            && self.reference_target.as_deref() != Some(target)
    }

    pub fn set_progress_card_visible(&mut self, visible: bool) {
        self.progress_card_visible = visible;
    }

    pub fn progress_card_visible(&self) -> bool {
        self.progress_card_visible
    }

    pub fn set_focus_follows_pointer(&mut self, enabled: bool) {
        self.focus_follows_pointer = enabled;
    }

    pub fn set_popup_open(&mut self, open: bool) {
        self.popup_open = open;
    }

    pub fn set_rtl(&mut self, rtl: bool) {
        self.rtl = rtl;
    }

    pub fn rtl(&self) -> bool {
        self.rtl
    }

    pub fn set_theme(&mut self, theme: BuiltinTheme) {
        self.theme = theme;
    }

    /// Focuses `control` inside `panel`, activating its floating window if `panel` floats, without
    /// retargeting `editing_target` when `panel` is `"Reference"`.
    pub fn focus_control(&mut self, panel: &str, control: &str, is_floating: bool) {
        self.focused_panel = panel.to_owned();
        self.focused_control = control.to_owned();
        self.last_control_by_panel
            .insert(panel.to_owned(), control.to_owned());
        self.active_window = if is_floating {
            ActiveWindowTarget::Floating(panel.to_owned())
        } else {
            ActiveWindowTarget::Main
        };
    }

    /// Focuses `panel`, restoring the last control that held focus inside it.
    pub fn focus_panel(&mut self, panel: &str, is_floating: bool) {
        let control = self
            .last_control_by_panel
            .get(panel)
            .cloned()
            .unwrap_or_else(|| panel.to_owned());
        self.focus_control(panel, &control, is_floating);
    }

    /// Cycles focus forward (`forward == true`) or backward (`Shift+F6`) across currently open major
    /// panels and the progress card (when visible), skipping closed panels.
    pub fn cycle_f6(&mut self, forward: bool, ctrl: &WorkspaceLayoutController) -> Option<String> {
        let mut ring: Vec<String> = F6_MAJOR_PANELS
            .iter()
            .copied()
            .filter(|p| ctrl.host().is_open(p))
            .map(str::to_owned)
            .collect();
        if self.progress_card_visible {
            ring.push(PROGRESS_CARD_TARGET.to_owned());
        }
        if ring.is_empty() {
            return None;
        }
        let next = match ring.iter().position(|p| p == &self.focused_panel) {
            Some(idx) => {
                if forward {
                    &ring[(idx + 1) % ring.len()]
                } else {
                    &ring[(idx + ring.len() - 1) % ring.len()]
                }
            }
            None => &ring[0],
        }
        .clone();
        let floating = next != PROGRESS_CARD_TARGET && ctrl.host().is_floating(&next);
        self.focus_panel(&next, floating);
        Some(next)
    }

    /// Moves focus to the panel under the pointer when `focus_follows_pointer` is enabled and no
    /// non-focusing tooltip/popup is suppressing hover changes.
    pub fn on_pointer_enter_panel(
        &mut self,
        panel: &str,
        ctrl: &WorkspaceLayoutController,
    ) -> bool {
        if !self.focus_follows_pointer || self.popup_open || !ctrl.host().is_open(panel) {
            return false;
        }
        if self.focused_panel == panel {
            return false;
        }
        let floating = ctrl.host().is_floating(panel);
        self.focus_panel(panel, floating);
        true
    }

    /// Returns the corner focus mark for `panel` given its header width.
    pub fn focus_mark(&self, panel: &str, header_width: f32) -> PanelFocusMark {
        PanelFocusMark::compute(
            self.focused_panel == panel,
            self.theme,
            header_width,
            self.rtl,
        )
    }
}

/// Drop payload classification used by [`ShellDockLayoutController::accepts_file_drop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropPayloadKind {
    ExternalFiles,
    DockPanelDrag,
}

/// Panel menu rows displayed for one panel header or View › Panels submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelMenuRows {
    pub move_panel: bool,
    pub float_panel: bool,
    pub close_panel: bool,
    pub float_checked: bool,
}

/// Computed side-bar widths and docking-area minimum fit for a window size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideBarFitResult {
    pub left_width: i32,
    pub right_width: i32,
    pub docking_area_width: i32,
    pub layout_min_width: i32,
    pub layout_min_height: i32,
}

impl SideBarFitResult {
    pub const fn fits(self) -> bool {
        self.layout_min_width <= self.docking_area_width
    }
}

/// Minimum panel dimensions used to validate docked-layout reachability and main-window minimums.
pub fn panel_minimum_size(panel: &str) -> (i32, i32) {
    match panel {
        "Video" => (240, 210),
        "Audio" => (240, 120),
        "Editor" => (260, 170),
        "Grid" => (280, 120),
        "Reference" => (240, 120),
        "NodeGraph" => (260, 180),
        "NodeInspector" | "NodeSources" | "NodeOutput" => (200, 140),
        _ => (200, 120),
    }
}

/// Shell-level coordinator combining [`WorkspaceLayoutController`] and [`PanelFocusRouter`] for
/// floating/docking focus, panel menus, file-drop isolation, side-bar squeezing, Timing/NodeEffects
/// arrangements, and plugin-panel persistence.
pub struct ShellDockLayoutController {
    pub layouts: WorkspaceLayoutController,
    pub focus: PanelFocusRouter,
    node_effects_file: Option<PathBuf>,
    before_node_effects: Option<WorkspaceArrangement>,
    saved_left_sidebar_width: i32,
    saved_right_sidebar_width: i32,
    effective_left_sidebar_width: i32,
    effective_right_sidebar_width: i32,
    last_window_width: i32,
    audio_height_ratio: f32,
    ai_enabled: bool,
    history_cursor: usize,
    editor_draft_text: Option<String>,
    opened_extra_panels: BTreeSet<String>,
}

impl ShellDockLayoutController {
    pub fn new(
        layout_file: Option<PathBuf>,
        saved_layouts_file: Option<PathBuf>,
        i18n: I18n,
    ) -> Self {
        let node_effects_file = layout_file
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.join("layout-node-effects.json")));
        let mut layouts = WorkspaceLayoutController::new(layout_file, saved_layouts_file, i18n);
        layouts.set_side_bars(default_side_bars(SideBarStart::default()));
        layouts.capture_default();
        layouts.restore_saved();
        let saved_left = SIDEBAR_DEFAULT_WIDTH as i32;
        let saved_right = SIDEBAR_DEFAULT_WIDTH as i32;
        Self {
            layouts,
            focus: PanelFocusRouter::new(),
            node_effects_file,
            before_node_effects: None,
            saved_left_sidebar_width: saved_left,
            saved_right_sidebar_width: saved_right,
            effective_left_sidebar_width: saved_left,
            effective_right_sidebar_width: saved_right,
            last_window_width: 1280,
            audio_height_ratio: 0.28,
            ai_enabled: true,
            history_cursor: 0,
            editor_draft_text: None,
            opened_extra_panels: BTreeSet::new(),
        }
    }

    pub fn set_ai_enabled(&mut self, enabled: bool) {
        self.ai_enabled = enabled;
    }

    pub fn ai_enabled(&self) -> bool {
        self.ai_enabled
    }

    pub fn set_editor_draft(&mut self, text: Option<String>) {
        self.editor_draft_text = text;
    }

    pub fn editor_draft(&self) -> Option<&str> {
        self.editor_draft_text.as_deref()
    }

    pub fn history_cursor(&self) -> usize {
        self.history_cursor
    }

    pub fn set_history_cursor(&mut self, cursor: usize) {
        self.history_cursor = cursor;
    }

    pub fn audio_height_ratio(&self) -> f32 {
        self.audio_height_ratio
    }

    pub fn in_node_effects(&self) -> bool {
        self.before_node_effects.is_some()
    }

    /// Returns true only for external OS file drops — panel drags belong to the docking engine.
    pub const fn accepts_file_drop(&self, payload: DropPayloadKind) -> bool {
        matches!(payload, DropPayloadKind::ExternalFiles)
    }

    /// Returns the standard panel menu entries (`Move`, `Float`, `Close`) for `panel`.
    pub fn panel_menu_rows(&self, panel: &str) -> PanelMenuRows {
        PanelMenuRows {
            move_panel: !self.layouts.locked(),
            float_panel: !self.layouts.locked(),
            close_panel: !self.layouts.locked(),
            float_checked: self.layouts.host().is_floating(panel),
        }
    }

    /// Shows `panel`, focusing it and activating its window (including when floating or when AI is off).
    pub fn show_panel(&mut self, panel: &str) {
        self.layouts.host_mut().set_open(panel, true);
        if matches!(panel, "Reference" | "Spellchecker" | "Log") {
            self.opened_extra_panels.insert(panel.to_owned());
            self.recompute_sidebar_squeeze(false);
        }
        let floating = self.layouts.host().is_floating(panel);
        self.focus.focus_panel(panel, floating);
    }

    /// Closes `panel`. Closing a floating Reference window also unloads the reference document.
    pub fn close_panel(&mut self, panel: &str) {
        let was_floating_ref = panel == "Reference" && self.layouts.host().is_floating("Reference");
        self.layouts.host_mut().set_open(panel, false);
        self.opened_extra_panels.remove(panel);
        if was_floating_ref {
            self.layouts.host_mut().set_has_reference(false);
            self.focus.set_reference_target(None);
        }
        if self.focus.focused_panel() == panel {
            let next = self.layouts.host().focused_panel.clone();
            let floating = self.layouts.host().is_floating(&next);
            self.focus.focus_panel(&next, floating);
        }
    }

    /// Floats or redocks `panel`, keeping its in-memory state (e.g. editor draft) and focusing it.
    pub fn set_panel_floating(&mut self, panel: &str, floating: bool) -> bool {
        if self.layouts.locked() {
            return false;
        }
        self.layouts.host_mut().set_floating(panel, floating);
        self.focus.focus_panel(panel, floating);
        true
    }

    /// Handles a double-click on `panel`'s header: floats if docked, redocks if floating.
    pub fn double_click_header(&mut self, panel: &str) -> bool {
        if self.layouts.locked() {
            return false;
        }
        let next = !self.layouts.host().is_floating(panel);
        self.set_panel_floating(panel, next)
    }

    /// Opens the Edit › History menu command: puts History beside Postprocessor in the tools side
    /// bar, shows History (not Postprocessor), and focuses the history list at `history_cursor`.
    pub fn trigger_edit_history(&mut self) {
        let mut bars = self.layouts.side_bars().clone();
        bars.second.hidden = false;
        if let Some(pos) = bars.second.panels.iter().position(|p| p == "Postprocessor") {
            if !bars.second.panels.iter().any(|p| p == "History") {
                bars.second.panels.insert(pos + 1, "History".to_owned());
            }
        } else if !bars.second.panels.iter().any(|p| p == "History") {
            bars.second.panels.push("History".to_owned());
        }
        bars.second.shown = "History".to_owned();
        self.layouts.set_side_bars(bars);
        self.layouts.host_mut().set_open("History", false);
        self.layouts.host_mut().set_open("Postprocessor", false);
        self.focus.focus_control("History", "historyList", false);
    }

    /// Applies a built-in preset, updating Timing's 1/3 audio height ratio and preserving any active
    /// side-bar squeeze (side bars do NOT grow back merely from changing arrangements).
    pub fn apply_preset(&mut self, preset: &str) -> bool {
        if self.in_node_effects() {
            let _ = self.leave_node_effects();
        }
        let ok = self.layouts.apply_preset(preset);
        if ok {
            self.audio_height_ratio = if preset == PRESET_TIMING {
                1.0 / 3.0
            } else {
                0.28
            };
            self.recompute_sidebar_squeeze(false);
        }
        ok
    }

    /// Enters Node Effects mode, saving the current tab arrangement and loading/building the
    /// dedicated node-effects layout (`NodeGraph`, `NodeInspector`, `NodeSources`, `NodeOutput`).
    pub fn enter_node_effects(&mut self) -> bool {
        if self.before_node_effects.is_some() {
            return false;
        }
        let before = WorkspaceArrangement {
            preset: self.layouts.preset().to_owned(),
            payload: self.layouts.host().serialize_payload(),
            layout: self.layouts.layout().to_owned(),
            locked: self.layouts.locked(),
        };
        self.before_node_effects = Some(before);
        let restored = self
            .node_effects_file
            .as_deref()
            .and_then(read_bounded_layout)
            .and_then(|b| WorkspaceArrangement::parse(&b, self.layouts.i18n()).ok())
            .is_some_and(|arr| self.layouts.host_mut().restore_payload(&arr.payload, true));
        if !restored {
            for panel in ["Video", "Audio", "Editor", "Grid"] {
                self.layouts.host_mut().set_open(panel, false);
            }
            for panel in ["NodeGraph", "NodeInspector", "NodeSources", "NodeOutput"] {
                self.layouts.host_mut().set_open(panel, true);
            }
        }
        self.recompute_sidebar_squeeze(false);
        true
    }

    /// Leaves Node Effects mode, persisting the node-effects layout and restoring the prior tab arrangement.
    pub fn leave_node_effects(&mut self) -> bool {
        let Some(before) = self.before_node_effects.take() else {
            return false;
        };
        if let Some(ref path) = self.node_effects_file {
            let ne =
                WorkspaceArrangement::new(PRESET_EDITING, self.layouts.host().serialize_payload());
            let _ = hikari_document::atomic_write(path, &ne.serialise_indented(), None);
        }
        self.layouts
            .host_mut()
            .restore_payload(&before.payload, true);
        self.recompute_sidebar_squeeze(false);
        true
    }

    /// Resets both side bars to their default configuration and saved widths.
    pub fn reset_side_bars(&mut self) {
        self.layouts
            .set_side_bars(default_side_bars(SideBarStart::default()));
        self.saved_left_sidebar_width = SIDEBAR_DEFAULT_WIDTH as i32;
        self.saved_right_sidebar_width = SIDEBAR_DEFAULT_WIDTH as i32;
        self.effective_left_sidebar_width = self.saved_left_sidebar_width;
        self.effective_right_sidebar_width = self.saved_right_sidebar_width;
        self.recompute_sidebar_squeeze(true);
    }

    /// Toggles visibility of the left (`first`) or right (`second`) side bar.
    pub fn toggle_side_bar(&mut self, left: bool) {
        let mut bars = self.layouts.side_bars().clone();
        if left {
            bars.first.hidden = !bars.first.hidden;
        } else {
            bars.second.hidden = !bars.second.hidden;
        }
        self.layouts.set_side_bars(bars);
        self.recompute_sidebar_squeeze(false);
    }

    pub fn side_bar_widths(&self) -> (i32, i32) {
        (
            self.effective_left_sidebar_width,
            self.effective_right_sidebar_width,
        )
    }

    pub fn saved_side_bar_widths(&self) -> (i32, i32) {
        (
            self.saved_left_sidebar_width,
            self.saved_right_sidebar_width,
        )
    }

    /// Resizes the main window, allowing previously squeezed side bars to grow back toward their
    /// saved widths as room becomes available.
    pub fn resize_window(&mut self, width: i32, height: i32) -> SideBarFitResult {
        let grew = width > self.last_window_width;
        self.last_window_width = width;
        self.layouts.host_mut().main_rect.width = width;
        self.layouts.host_mut().main_rect.height = height;
        self.recompute_sidebar_squeeze(grew)
    }

    /// Computes minimum width/height required by the currently docked open panels.
    pub fn docked_layout_minimum(&self) -> (i32, i32) {
        let open: Vec<&str> = self
            .layouts
            .host()
            .panels
            .values()
            .filter(|p| p.open && !p.floating)
            .map(|p| p.id.as_str())
            .collect();
        if open.is_empty() {
            return (320, 240);
        }
        let cols = open.len().min(3) as i32;
        let max_panel_w = open
            .iter()
            .map(|p| panel_minimum_size(p).0)
            .max()
            .unwrap_or(200);
        let max_panel_h = open
            .iter()
            .map(|p| panel_minimum_size(p).1)
            .max()
            .unwrap_or(120);
        let min_w =
            (max_panel_w * cols.min(2) + (open.len().saturating_sub(4) as i32) * 80).max(320);
        let min_h = (max_panel_h * 2).max(240);
        (min_w, min_h)
    }

    /// Computes main-window minimum size `(docked_min + chrome)` bounded by the screen's available size.
    pub fn main_window_minimum(
        &self,
        chrome_w: i32,
        chrome_h: i32,
        screen: ScreenRect,
    ) -> (i32, i32) {
        let (dw, dh) = self.docked_layout_minimum();
        (
            (dw + chrome_w).min(screen.width),
            (dh + chrome_h).min(screen.height),
        )
    }

    fn recompute_sidebar_squeeze(&mut self, allow_grow_back: bool) -> SideBarFitResult {
        let bars = self.layouts.side_bars().clone();
        let left_shown = !bars.first.hidden;
        let right_shown = !bars.second.hidden;
        let (min_w, min_h) = self.docked_layout_minimum();
        let win_w = self.layouts.host().main_rect.width;

        let target_left = if !left_shown {
            0
        } else if allow_grow_back {
            self.saved_left_sidebar_width
        } else {
            self.effective_left_sidebar_width
                .min(self.saved_left_sidebar_width)
        };
        let target_right = if !right_shown {
            0
        } else if allow_grow_back {
            self.saved_right_sidebar_width
        } else {
            self.effective_right_sidebar_width
                .min(self.saved_right_sidebar_width)
        };

        let avail_for_bars = (win_w - min_w).max(0);
        let shown_count = i32::from(left_shown) + i32::from(right_shown);
        let (left_w, right_w) = if shown_count == 0 {
            (0, 0)
        } else if target_left + target_right <= avail_for_bars {
            (target_left, target_right)
        } else if shown_count == 2 {
            let half = (avail_for_bars / 2).max(0);
            (half.min(target_left), half.min(target_right))
        } else if left_shown {
            (avail_for_bars.min(target_left), 0)
        } else {
            (0, avail_for_bars.min(target_right))
        };

        if left_shown {
            self.effective_left_sidebar_width = left_w;
        }
        if right_shown {
            self.effective_right_sidebar_width = right_w;
        }
        SideBarFitResult {
            left_width: if left_shown { left_w } else { 0 },
            right_width: if right_shown { right_w } else { 0 },
            docking_area_width: (win_w - left_w - right_w).max(0),
            layout_min_width: min_w,
            layout_min_height: min_h,
        }
    }

    /// Registers a plugin panel, docks or floats it, and persists its metadata in `layout.json`.
    pub fn register_plugin_panel(
        &mut self,
        plugin: &str,
        panel: &str,
        title: &str,
        plugin_name: &str,
    ) -> String {
        let id = plugin_panel_id(plugin, panel);
        remember_plugin_panel(&id, title, plugin_name);
        self.layouts.host_mut().ensure_panel(&id);
        id
    }

    /// Checks whether all 6 workspace arrangements fit in `(width, height)` with side bars on or off.
    pub fn verify_arrangement_fit(
        &mut self,
        arrangement: &str,
        width: i32,
        height: i32,
        side_bars_off: bool,
    ) -> SideBarFitResult {
        self.resize_window(width, height);
        self.reset_side_bars();
        if side_bars_off {
            self.toggle_side_bar(true);
            self.toggle_side_bar(false);
        }
        if arrangement == "NodeEffects" {
            let _ = self.enter_node_effects();
        } else {
            let _ = self.apply_preset(arrangement);
        }
        self.recompute_sidebar_squeeze(false)
    }

    /// Moves any off-screen floating panels back onto `screens` and returns how many moved.
    pub fn recover_offscreen_floating(&mut self, screens: &[ScreenRect]) -> usize {
        self.layouts.host_mut().screens = screens.to_vec();
        let moved = self.layouts.host_mut().keep_floating_panels_on_screen();
        let payload = self.layouts.host().serialize_payload();
        let (clamped, _) = keep_floating_payload_on_screens(&payload, screens, 80, 30);
        let _ = self.layouts.host_mut().restore_payload(&clamped, false);
        moved
    }

    /// Resets the current layout so any floated/closed panel redocks at its initial place.
    pub fn reset_layout(&mut self) -> bool {
        let ok = self.layouts.reset_current_layout();
        self.recompute_sidebar_squeeze(false);
        ok
    }

    /// Returns the side bar holding `panel`, if any.
    pub fn panel_side_bar(&self, panel: &str) -> Option<SideBarId> {
        side_of(self.layouts.side_bars(), panel)
    }

    /// Returns the list of built-in arrangements checked by `everyArrangementFitsTheDockingArea`.
    pub const fn all_arrangements() -> &'static [&'static str] {
        &[
            PRESET_EDITING,
            PRESET_TIMING,
            PRESET_TRANSLATION,
            PRESET_TYPESETTING,
            PRESET_KARAOKE,
            "NodeEffects",
        ]
    }
}

/// Ensures every panel docked in a small window remains within the visible docking bounds.
pub fn panel_reachable_in_window(panel_rect: LayoutRect, window_w: i32, window_h: i32) -> bool {
    panel_rect.width > 0
        && panel_rect.height > 0
        && panel_rect.x >= 0
        && panel_rect.y >= 0
        && panel_rect.x + panel_rect.width <= window_w
        && panel_rect.y + panel_rect.height <= window_h
}

/// Computes the docked Audio panel height in Timing layout for a docking area of `area_height`.
pub fn timing_audio_height(area_height: i32) -> i32 {
    ((area_height as f32) / 3.0).round() as i32
}

/// Helper to build a test-friendly `SideBars` with empty left and configured right side bar.
pub fn side_bars_with_right(panels: &[&str]) -> SideBars {
    let mut bars = default_side_bars(SideBarStart::default());
    bars.first.hidden = true;
    bars.second.panels = panels.iter().map(|s| (*s).to_owned()).collect();
    bars.second.shown = panels.first().copied().unwrap_or_default().to_owned();
    bars.second.hidden = false;
    bars
}

fn read_bounded_layout(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take((MAX_LAYOUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= MAX_LAYOUT_BYTES).then_some(buf)
}
