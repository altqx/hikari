use gpui::{Keystroke, Modifiers};
use hikari_document::DocumentSession;
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{HotkeyWindow, Keymap};
use serde_json::Value;

use crate::add_popup::AddNodePopupState;
use crate::controller::{CanvasFrameItem, CanvasNodeItem, CanvasWireItem, NodeEffectsController};
use crate::with_bundled_i18n;

pub const GRID_STEP: f64 = 20.0;
pub const CARD_MIN_WIDTH: f64 = 180.0;
pub const CARD_MAX_WIDTH: f64 = 260.0;
pub const CARD_TITLE_HEIGHT: f64 = 26.0;
pub const CARD_ROW_HEIGHT: f64 = 22.0;
pub const CARD_PAD_Y: f64 = 8.0;
pub const FRAME_PAD: f64 = 20.0;
pub const FRAME_HEADER_HEIGHT: f64 = 24.0;
pub const FRAME_DEFAULT_WIDTH: f64 = 240.0;
pub const FRAME_DEFAULT_HEIGHT: f64 = 160.0;
pub const FRAME_MIN_WIDTH: f64 = 80.0;
pub const FRAME_MIN_HEIGHT: f64 = 60.0;
pub const TRUST_BAR_HEIGHT: f64 = 34.0;
pub const MINIMAP_WIDTH: f64 = 180.0;
pub const MINIMAP_HEIGHT: f64 = 120.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectF {
    pub fn right(self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(self) -> f64 {
        self.y + self.height
    }

    pub fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    pub fn contains_point(self, px: f64, py: f64) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
}

pub fn card_width(node: &CanvasNodeItem) -> f64 {
    let mut longest = node.title.chars().count();
    if node.bypass {
        longest = longest.max(node.title.chars().count() + 10);
    }
    if !node.collapsed {
        for inp in &node.inputs {
            let row_chars = inp.name.chars().count() + inp.constant.chars().count() + 3;
            longest = longest.max(row_chars);
        }
        for out in &node.outputs {
            if !node.folds || out.wired {
                longest = longest.max(out.name.chars().count() + 4);
            }
        }
        for f in &node.fields {
            let row_chars = f.name.chars().count() + f.text.chars().count() + 3;
            longest = longest.max(row_chars);
        }
    }
    let raw = 24.0 + (longest as f64) * 7.2;
    let stepped = (raw / GRID_STEP).ceil() * GRID_STEP;
    stepped.clamp(CARD_MIN_WIDTH, CARD_MAX_WIDTH)
}

pub fn card_height(node: &CanvasNodeItem) -> f64 {
    if node.collapsed {
        return CARD_TITLE_HEIGHT;
    }
    let shown_outputs = if node.folds {
        let wired = node.outputs.iter().filter(|o| o.wired).count();
        wired + usize::from(wired < node.outputs.len())
    } else {
        node.outputs.len()
    };
    let rows = node.fields.len() + usize::from(node.lua) + node.inputs.len() + shown_outputs;
    32.0 + (rows.max(1) as f64) * CARD_ROW_HEIGHT
}

pub fn card_rect(node: &CanvasNodeItem) -> RectF {
    RectF {
        x: node.x,
        y: node.y,
        width: card_width(node),
        height: card_height(node),
    }
}

pub fn input_point(node: &CanvasNodeItem, port: &str) -> (f64, f64) {
    if node.collapsed {
        return (node.x, node.y + CARD_TITLE_HEIGHT * 0.5);
    }
    let idx = node.inputs.iter().position(|p| p.name == port).unwrap_or(0);
    let y = node.y + CARD_TITLE_HEIGHT + 4.0 + (idx as f64 + 0.5) * CARD_ROW_HEIGHT;
    (node.x, y)
}

pub fn output_point(node: &CanvasNodeItem, port: &str) -> (f64, f64) {
    let w = card_width(node);
    if node.collapsed {
        return (node.x + w, node.y + CARD_TITLE_HEIGHT * 0.5);
    }
    let idx = node
        .outputs
        .iter()
        .position(|p| p.name == port)
        .unwrap_or(0);
    let y = node.y
        + CARD_TITLE_HEIGHT
        + 4.0
        + ((node.inputs.len() + idx) as f64 + 0.5) * CARD_ROW_HEIGHT;
    (node.x + w, y)
}

pub fn wire_ends(wire: &CanvasWireItem, nodes: &[CanvasNodeItem]) -> ((f64, f64), (f64, f64)) {
    let a = nodes
        .iter()
        .find(|n| n.id == wire.from_node)
        .map(|n| output_point(n, &wire.from_port))
        .unwrap_or((0.0, 0.0));
    let b = nodes
        .iter()
        .find(|n| n.id == wire.to_node)
        .map(|n| input_point(n, &wire.to_port))
        .unwrap_or((0.0, 0.0));
    (a, b)
}

pub fn wire_polyline(wire: &CanvasWireItem, nodes: &[CanvasNodeItem]) -> Vec<(f64, f64)> {
    let (a, b) = wire_ends(wire, nodes);
    let mut pts = Vec::with_capacity(wire.via.len() + 2);
    pts.push(a);
    pts.extend_from_slice(&wire.via);
    pts.push(b);
    pts
}

pub fn wire_point(wire: &CanvasWireItem, nodes: &[CanvasNodeItem], t: f64) -> (f64, f64) {
    let pts = wire_polyline(wire, nodes);
    let t = t.clamp(0.0, 1.0);
    let seg_count = pts.len().saturating_sub(1);
    if seg_count == 0 {
        return pts.first().copied().unwrap_or((0.0, 0.0));
    }
    let mut seg_lens = Vec::with_capacity(seg_count);
    let mut total = 0.0;
    for pair in pts.windows(2) {
        let len = dist(pair[0], pair[1]);
        seg_lens.push(len);
        total += len;
    }
    if total <= 1e-6 {
        return pts[0];
    }
    let mut target = t * total;
    for (idx, &len) in seg_lens.iter().enumerate() {
        if target <= len || idx + 1 == seg_count {
            let frac = if len <= 1e-6 { 0.0 } else { target / len };
            let p0 = pts[idx];
            let p1 = pts[idx + 1];
            return (p0.0 + (p1.0 - p0.0) * frac, p0.1 + (p1.1 - p0.1) * frac);
        }
        target -= len;
    }
    *pts.last().unwrap_or(&(0.0, 0.0))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuKind {
    None,
    Node {
        node_id: String,
    },
    Canvas,
    Wire {
        to_node: String,
        to_port: String,
    },
    Port {
        node_id: String,
        port: String,
        is_input: bool,
    },
    Frame {
        index: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RerouteSelection {
    pub to_node: String,
    pub to_port: String,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineCardEditorState {
    pub node_id: String,
    pub port: String,
    pub text: String,
    pub refusal: Option<String>,
    pub focused: bool,
}

impl InlineCardEditorState {
    pub fn tip_shown(&self) -> bool {
        self.focused && self.refusal.is_some()
    }

    pub fn refused(&self) -> bool {
        self.refusal.is_some()
    }

    pub fn refused_edge_width(&self) -> u32 {
        if self.refusal.is_some() { 2 } else { 1 }
    }

    pub fn clear_refusal(&mut self) {
        self.refusal = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameResizeEdge {
    Right,
    Bottom,
    Corner,
}

#[derive(Debug, Clone)]
pub struct NodeCanvasState {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
    pub viewport_w: f64,
    pub viewport_h: f64,
    pub pointer_screen: (f64, f64),
    pub space_held: bool,
    pub selected_wire: Option<CanvasWireItem>,
    pub hovered_wire: Option<CanvasWireItem>,
    pub landing_wire: Option<CanvasWireItem>,
    pub selected_frame: Option<usize>,
    pub selected_reroute: Option<RerouteSelection>,
    pub renaming_node: Option<String>,
    pub rename_text: String,
    pub rename_problem: Option<String>,
    pub renaming_frame: Option<usize>,
    pub selection_box: Option<(f64, f64, f64, f64)>,
    pub drag_by: Option<(f64, f64)>,
    pub minimap_shown: bool,
    pub context_menu: ContextMenuKind,
    pub context_menu_world: (f64, f64),
    pub refusal: Option<String>,
    pub trust_details_open: bool,
    pub add_popup: AddNodePopupState,
    pub inline_editor: Option<InlineCardEditorState>,
    keymap: Keymap,
}

impl Default for NodeCanvasState {
    fn default() -> Self {
        Self::new(Keymap::with_defaults())
    }
}

impl NodeCanvasState {
    pub fn new(keymap: Keymap) -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            viewport_w: 800.0,
            viewport_h: 600.0,
            pointer_screen: (400.0, 300.0),
            space_held: false,
            selected_wire: None,
            hovered_wire: None,
            landing_wire: None,
            selected_frame: None,
            selected_reroute: None,
            renaming_node: None,
            rename_text: String::new(),
            rename_problem: None,
            renaming_frame: None,
            selection_box: None,
            drag_by: None,
            minimap_shown: false,
            context_menu: ContextMenuKind::None,
            context_menu_world: (0.0, 0.0),
            refusal: None,
            trust_details_open: false,
            add_popup: AddNodePopupState::default(),
            inline_editor: None,
            keymap,
        }
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
    }

    pub fn world_to_screen(&self, p: (f64, f64)) -> (f64, f64) {
        (p.0 * self.zoom + self.pan_x, p.1 * self.zoom + self.pan_y)
    }

    pub fn screen_to_world(&self, p: (f64, f64)) -> (f64, f64) {
        (
            (p.0 - self.pan_x) / self.zoom,
            (p.1 - self.pan_y) / self.zoom,
        )
    }

    pub fn paste_point_world(&self) -> (f64, f64) {
        self.screen_to_world(self.pointer_screen)
    }

    pub fn zoom_percent_text(&self) -> String {
        format!("{} %", (self.zoom * 100.0).round() as i64)
    }

    pub fn reset_zoom(&mut self) {
        self.zoom = 1.0;
    }

    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom * 1.25).min(4.0);
    }

    pub fn zoom_out(&mut self) {
        self.zoom = (self.zoom / 1.25).max(0.1);
    }

    pub fn centre_on(&mut self, node_id: &str, ctrl: &NodeEffectsController) -> bool {
        let nodes = ctrl.nodes();
        let Some(node) = nodes.iter().find(|n| n.id == node_id) else {
            return false;
        };
        let r = card_rect(node);
        let cx = r.x + r.width * 0.5;
        let cy = r.y + r.height * 0.5;
        self.pan_x = self.viewport_w * 0.5 - cx * self.zoom;
        self.pan_y = self.viewport_h * 0.5 - cy * self.zoom;
        true
    }

    pub fn fit(&mut self, ctrl: &NodeEffectsController) {
        let nodes = ctrl.nodes();
        if nodes.is_empty() {
            return;
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for n in &nodes {
            let r = card_rect(n);
            min_x = min_x.min(r.x);
            min_y = min_y.min(r.y);
            max_x = max_x.max(r.right());
            max_y = max_y.max(r.bottom());
        }
        self.fit_bounds(min_x, min_y, max_x, max_y);
    }

    pub fn frame_selection(&mut self, ctrl: &NodeEffectsController) {
        let sel = ctrl.selection();
        if sel.is_empty() {
            self.fit(ctrl);
            return;
        }
        let nodes = ctrl.nodes();
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for n in &nodes {
            if sel.contains(&n.id) {
                let r = card_rect(n);
                min_x = min_x.min(r.x);
                min_y = min_y.min(r.y);
                max_x = max_x.max(r.right());
                max_y = max_y.max(r.bottom());
            }
        }
        if min_x.is_finite() {
            self.fit_bounds(min_x, min_y, max_x, max_y);
        }
    }

    fn fit_bounds(&mut self, min_x: f64, min_y: f64, max_x: f64, max_y: f64) {
        let pad = 60.0;
        let bw = (max_x - min_x).max(1.0) + pad * 2.0;
        let bh = (max_y - min_y).max(1.0) + pad * 2.0;
        let zx = self.viewport_w / bw;
        let zy = self.viewport_h / bh;
        self.zoom = zx.min(zy).clamp(0.1, 1.0);
        let cx = (min_x + max_x) * 0.5;
        let cy = (min_y + max_y) * 0.5;
        self.pan_x = self.viewport_w * 0.5 - cx * self.zoom;
        self.pan_y = self.viewport_h * 0.5 - cy * self.zoom;
    }

    pub fn minimap_transform(&self, ctrl: &NodeEffectsController) -> ((f64, f64), f64) {
        let nodes = ctrl.nodes();
        if nodes.is_empty() {
            return ((0.0, 0.0), 1.0);
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for n in &nodes {
            let r = card_rect(n);
            min_x = min_x.min(r.x);
            min_y = min_y.min(r.y);
            max_x = max_x.max(r.right());
            max_y = max_y.max(r.bottom());
        }
        let margin = 12.0;
        let bw = (max_x - min_x).max(1.0);
        let bh = (max_y - min_y).max(1.0);
        let factor = ((MINIMAP_WIDTH - margin * 2.0) / bw)
            .min((MINIMAP_HEIGHT - margin * 2.0) / bh)
            .min(1.0);
        let ox = (MINIMAP_WIDTH - bw * factor) * 0.5 - min_x * factor;
        let oy = (MINIMAP_HEIGHT - bh * factor) * 0.5 - min_y * factor;
        ((ox, oy), factor)
    }

    pub fn click_minimap(&mut self, local_x: f64, local_y: f64, ctrl: &NodeEffectsController) {
        let ((ox, oy), factor) = self.minimap_transform(ctrl);
        if factor <= 1e-9 {
            return;
        }
        let wx = (local_x - ox) / factor;
        let wy = (local_y - oy) / factor;
        self.pan_x = self.viewport_w * 0.5 - wx * self.zoom;
        self.pan_y = self.viewport_h * 0.5 - wy * self.zoom;
    }

    pub fn trust_bar_visible(&self, ctrl: &NodeEffectsController) -> bool {
        ctrl.has_lua() && !ctrl.trusted()
    }

    pub fn canvas_top_y(&self, ctrl: &NodeEffectsController) -> f64 {
        if self.trust_bar_visible(ctrl) {
            TRUST_BAR_HEIGHT
        } else {
            0.0
        }
    }

    pub fn canvas_dimmed(&self, ctrl: &NodeEffectsController) -> bool {
        self.trust_bar_visible(ctrl)
    }

    pub fn trust_asking_text(&self, ctrl: &NodeEffectsController) -> String {
        with_bundled_i18n(|i18n| self.trust_asking_text_i18n(ctrl, i18n))
    }

    pub fn trust_asking_text_i18n(&self, ctrl: &NodeEffectsController, i18n: &I18n) -> String {
        let nodes = ctrl.lua_nodes();
        let mut args = FluentArgs::new();
        if nodes.len() == 1 {
            args.set("arg1", nodes[0].as_str());
            i18n.format("node-effects-in-this-graph-lua-code-8ac53922", &args)
        } else {
            let joined = nodes.join("”, “");
            args.set("arg1", joined.as_str());
            i18n.format("node-effects-in-this-graph-lua-code-c723fa3c", &args)
        }
    }

    pub fn wire_insert_plus_visible(&self) -> bool {
        self.hovered_wire.is_some() && self.zoom >= 0.35
    }

    pub fn wire_middle_screen(
        &self,
        wire: &CanvasWireItem,
        nodes: &[CanvasNodeItem],
    ) -> (f64, f64) {
        let mut mid = self.world_to_screen(wire_point(wire, nodes, 0.5));
        for &v in &wire.via {
            let vs = self.world_to_screen(v);
            if dist(mid, vs) <= 12.0 {
                mid = self.world_to_screen(wire_point(wire, nodes, 0.62));
            }
        }
        mid
    }

    pub fn wire_at(
        &self,
        world: (f64, f64),
        exclude_node: Option<&str>,
        ctrl: &NodeEffectsController,
    ) -> Option<CanvasWireItem> {
        let nodes = ctrl.nodes();
        let threshold = 10.0 / self.zoom.max(0.25);
        for w in ctrl.wires() {
            if let Some(ex) = exclude_node
                && (w.from_node == ex || w.to_node == ex)
            {
                continue;
            }
            let pts = wire_polyline(&w, &nodes);
            for pair in pts.windows(2) {
                if point_to_segment_dist(world, pair[0], pair[1]) <= threshold {
                    return Some(w);
                }
            }
        }
        None
    }

    pub fn claims_key(&self, ks: &Keystroke, ctrl: &NodeEffectsController) -> bool {
        if ks.key.eq_ignore_ascii_case("space")
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && !ks.modifiers.platform
        {
            return true;
        }
        let Some(action) = self.resolve_node_graph_action(ks) else {
            return false;
        };
        match action {
            "NODE_GRAPH_ABOUT" | "NODE_GRAPH_RENAME" => ctrl.selection().len() == 1,
            "NODE_GRAPH_BYPASS" | "NODE_GRAPH_COLLAPSE" => {
                ctrl.editable() && !ctrl.selection().is_empty()
            }
            "NODE_GRAPH_FRAME" => ctrl.editable(),
            "NODE_GRAPH_COPY" | "NODE_GRAPH_CUT" | "NODE_GRAPH_DUPLICATE" => {
                !ctrl.selection().is_empty()
            }
            "NODE_GRAPH_PASTE" => ctrl.editable() && ctrl.can_paste(),
            _ => true,
        }
    }

    pub fn resolve_node_graph_action(&self, ks: &Keystroke) -> Option<&str> {
        let action = self
            .keymap
            .resolve_keystroke(HotkeyWindow::NodeGraph, ks, false, true)?;
        let id = hikari_shell::hotkey_id_of(action)?;
        if hikari_shell::hotkey_window_of(id) == HotkeyWindow::NodeGraph {
            Some(action)
        } else {
            None
        }
    }

    pub fn handle_key(
        &mut self,
        ks: &Keystroke,
        ctrl: &mut NodeEffectsController,
        session: &mut DocumentSession,
    ) -> bool {
        let key_lower = ks.key.to_ascii_lowercase();

        if self.renaming_node.is_some() {
            if key_lower == "escape" {
                self.renaming_node = None;
                self.rename_problem = None;
                return true;
            }
            if key_lower == "enter" || key_lower == "return" {
                return self.commit_node_rename(ctrl, session);
            }
            return false;
        }

        if let Some(frame_idx) = self.renaming_frame {
            if key_lower == "escape" {
                self.renaming_frame = None;
                return true;
            }
            if key_lower == "enter" || key_lower == "return" {
                ctrl.rename_frame(frame_idx, &self.rename_text, session);
                self.renaming_frame = None;
                return true;
            }
            return false;
        }

        if key_lower == "menu" || (key_lower == "f10" && ks.modifiers.shift) {
            self.open_context_menu_for_selection(ctrl);
            return true;
        }

        if key_lower == "escape" {
            if self.context_menu != ContextMenuKind::None {
                self.context_menu = ContextMenuKind::None;
                return true;
            }
            if self.add_popup.open {
                self.add_popup.close();
                return true;
            }
            return false;
        }

        if let Some(action) = self.resolve_node_graph_action(ks).map(str::to_owned) {
            return self.dispatch_action(&action, ctrl, session);
        }

        if !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
            && ks.key.len() == 1
            && ks.key.as_bytes()[0].is_ascii_alphabetic()
            && ctrl.editable()
        {
            let ch = ks.key.to_ascii_lowercase();
            let world = self.paste_point_world();
            self.add_popup.open_at(world, None, &ch, ctrl);
            return true;
        }

        false
    }

    fn dispatch_action(
        &mut self,
        action: &str,
        ctrl: &mut NodeEffectsController,
        session: &mut DocumentSession,
    ) -> bool {
        match action {
            "NODE_GRAPH_SELECT_ALL" => {
                let ids: Vec<String> = ctrl.nodes().into_iter().map(|n| n.id).collect();
                ctrl.set_selection(ids);
                self.selected_wire = None;
                self.selected_frame = None;
                true
            }
            "NODE_GRAPH_GROUP" => {
                let ok = ctrl.group_selection(session);
                if ok {
                    ctrl.commit(session);
                }
                ok
            }
            "NODE_GRAPH_ENTER_GROUP" => {
                if let Some(sel) = ctrl.selected().map(str::to_owned) {
                    ctrl.enter_group(&sel)
                } else {
                    false
                }
            }
            "NODE_GRAPH_LEAVE_GROUP" => ctrl.leave_group(),
            "NODE_GRAPH_DELETE" => self.delete_selection(ctrl, session),
            "NODE_GRAPH_SELECT_LEFT" => self.pick_nearest((-1.0, 0.0), ctrl),
            "NODE_GRAPH_SELECT_RIGHT" => self.pick_nearest((1.0, 0.0), ctrl),
            "NODE_GRAPH_SELECT_UP" => self.pick_nearest((0.0, -1.0), ctrl),
            "NODE_GRAPH_SELECT_DOWN" => self.pick_nearest((0.0, 1.0), ctrl),
            "NODE_GRAPH_MOVE_LEFT" => self.nudge_selection((-GRID_STEP, 0.0), ctrl, session),
            "NODE_GRAPH_MOVE_RIGHT" => self.nudge_selection((GRID_STEP, 0.0), ctrl, session),
            "NODE_GRAPH_MOVE_UP" => self.nudge_selection((0.0, -GRID_STEP), ctrl, session),
            "NODE_GRAPH_MOVE_DOWN" => self.nudge_selection((0.0, GRID_STEP), ctrl, session),
            "NODE_GRAPH_FIT" => {
                self.fit(ctrl);
                true
            }
            "NODE_GRAPH_FRAME_SELECTION" => {
                self.frame_selection(ctrl);
                true
            }
            "NODE_GRAPH_ZOOM_100" => {
                self.reset_zoom();
                true
            }
            "NODE_GRAPH_ZOOM_IN" => {
                self.zoom_in();
                true
            }
            "NODE_GRAPH_ZOOM_OUT" => {
                self.zoom_out();
                true
            }
            "NODE_GRAPH_ABOUT" => {
                if let Some(sel) = ctrl.selected().map(str::to_owned)
                    && let Some(node) = ctrl.nodes().into_iter().find(|n| n.id == sel)
                {
                    ctrl.open_node_guide(&node.node_type)
                } else {
                    false
                }
            }
            "NODE_GRAPH_RENAME" => self.begin_node_rename(ctrl),
            "NODE_GRAPH_BYPASS" => {
                if !ctrl.editable() || ctrl.selection().is_empty() {
                    return false;
                }
                let sel = ctrl.selection().to_vec();
                let nodes = ctrl.nodes();
                let all_bypassed = sel
                    .iter()
                    .all(|id| nodes.iter().find(|n| &n.id == id).is_some_and(|n| n.bypass));
                ctrl.set_bypassed(&sel, !all_bypassed, session);
                true
            }
            "NODE_GRAPH_COLLAPSE" => {
                if !ctrl.editable() || ctrl.selection().is_empty() {
                    return false;
                }
                let sel = ctrl.selection().to_vec();
                let nodes = ctrl.nodes();
                let all_collapsed = sel.iter().all(|id| {
                    nodes
                        .iter()
                        .find(|n| &n.id == id)
                        .is_some_and(|n| n.collapsed)
                });
                ctrl.set_collapsed(&sel, !all_collapsed, session);
                true
            }
            "NODE_GRAPH_FRAME" => self.put_in_frame(ctrl, session),
            "NODE_GRAPH_COPY" => ctrl.copy_selection(),
            "NODE_GRAPH_CUT" => ctrl.cut_selection(session),
            "NODE_GRAPH_PASTE" => {
                let (wx, wy) = self.paste_point_world();
                !ctrl.paste(wx, wy, session).is_empty()
            }
            "NODE_GRAPH_DUPLICATE" => !ctrl.duplicate_selection(session).is_empty(),
            "NODE_GRAPH_ADD_NODE" => {
                let world = self.paste_point_world();
                self.add_popup.open_at(world, None, "", ctrl);
                true
            }
            _ => false,
        }
    }

    pub fn delete_selection(
        &mut self,
        ctrl: &mut NodeEffectsController,
        session: &mut DocumentSession,
    ) -> bool {
        if let Some(rr) = self.selected_reroute.take() {
            ctrl.delete_reroute(&rr.to_node, &rr.to_port, rr.index, session);
            return true;
        }
        if let Some(wire) = self.selected_wire.take() {
            ctrl.disconnect_input(&wire.to_node, &wire.to_port, session);
            return true;
        }
        if let Some(frame_idx) = self.selected_frame.take() {
            ctrl.delete_frame(frame_idx, session);
            return true;
        }
        if !ctrl.selection().is_empty() {
            ctrl.remove_selected(session);
            return true;
        }
        false
    }

    fn pick_nearest(&self, dir: (f64, f64), ctrl: &mut NodeEffectsController) -> bool {
        let nodes = ctrl.nodes();
        let Some(cur_id) = ctrl.selected() else {
            if let Some(first) = nodes.first() {
                ctrl.set_selection(vec![first.id.clone()]);
                return true;
            }
            return false;
        };
        let Some(cur) = nodes.iter().find(|n| n.id == cur_id) else {
            return false;
        };
        let cur_r = card_rect(cur);
        let cx = cur_r.x + cur_r.width * 0.5;
        let cy = cur_r.y + cur_r.height * 0.5;

        let mut best: Option<(&str, f64)> = None;
        for cand in &nodes {
            if cand.id == cur.id {
                continue;
            }
            let r = card_rect(cand);
            let dx = (r.x + r.width * 0.5) - cx;
            let dy = (r.y + r.height * 0.5) - cy;
            let along = dx * dir.0 + dy * dir.1;
            if along <= 1.0 {
                continue;
            }
            let perp = (dx * dir.1 - dy * dir.0).abs();
            let score = along + perp * 2.0;
            if best.is_none_or(|(_, s)| score < s) {
                best = Some((&cand.id, score));
            }
        }
        if let Some((next_id, _)) = best {
            ctrl.set_selection(vec![next_id.to_owned()]);
            true
        } else {
            false
        }
    }

    fn nudge_selection(
        &self,
        delta: (f64, f64),
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) -> bool {
        let sel = ctrl.selection().to_vec();
        if sel.is_empty() {
            return false;
        }
        ctrl.move_nodes(&sel, delta.0, delta.1, session);
        true
    }

    pub fn begin_node_rename(&mut self, ctrl: &NodeEffectsController) -> bool {
        if ctrl.selection().len() != 1 {
            return false;
        }
        let id = ctrl.selection()[0].clone();
        self.renaming_node = Some(id.clone());
        self.rename_text = id;
        self.rename_problem = None;
        true
    }

    pub fn set_rename_text(&mut self, text: impl Into<String>, ctrl: &NodeEffectsController) {
        self.rename_text = text.into();
        if let Some(from) = &self.renaming_node {
            self.rename_problem = ctrl.node_name_refusal(from, &self.rename_text);
        }
    }

    pub fn commit_node_rename(
        &mut self,
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) -> bool {
        let Some(from) = self.renaming_node.clone() else {
            return false;
        };
        if let Some(problem) = ctrl.node_name_refusal(&from, &self.rename_text) {
            self.rename_problem = Some(problem);
            return false;
        }
        if ctrl.rename_node(&from, &self.rename_text, session) {
            self.renaming_node = None;
            self.rename_problem = None;
            true
        } else {
            false
        }
    }

    pub fn put_in_frame(
        &mut self,
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) -> bool {
        if !ctrl.editable() {
            return false;
        }
        let sel = ctrl.selection().to_vec();
        if sel.is_empty() {
            let (wx, wy) = self.paste_point_world();
            ctrl.add_frame(
                wx,
                wy,
                FRAME_DEFAULT_WIDTH,
                FRAME_DEFAULT_HEIGHT,
                "Frame",
                session,
            );
            return true;
        }
        let nodes = ctrl.nodes();
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for n in &nodes {
            if sel.contains(&n.id) {
                let r = card_rect(n);
                min_x = min_x.min(r.x);
                min_y = min_y.min(r.y);
                max_x = max_x.max(r.right());
                max_y = max_y.max(r.bottom());
            }
        }
        if !min_x.is_finite() {
            return false;
        }
        let x = min_x - FRAME_PAD;
        let y = min_y - FRAME_PAD - FRAME_HEADER_HEIGHT;
        let w = (max_x + FRAME_PAD) - x;
        let h = (max_y + FRAME_PAD) - y;
        ctrl.add_frame(x, y, w, h, "Frame", session);
        true
    }

    pub fn box_select(
        &mut self,
        screen_from: (f64, f64),
        screen_to: (f64, f64),
        mods: Modifiers,
        ctrl: &mut NodeEffectsController,
    ) {
        let w0 = self.screen_to_world(screen_from);
        let w1 = self.screen_to_world(screen_to);
        let rect = RectF {
            x: w0.0.min(w1.0),
            y: w0.1.min(w1.1),
            width: (w1.0 - w0.0).abs(),
            height: (w1.1 - w0.1).abs(),
        };
        let touched: Vec<String> = ctrl
            .nodes()
            .into_iter()
            .filter(|n| card_rect(n).intersects(rect))
            .map(|n| n.id)
            .collect();
        let next = if mods.control {
            let mut sel = ctrl.selection().to_vec();
            for id in touched {
                if let Some(pos) = sel.iter().position(|x| x == &id) {
                    sel.remove(pos);
                } else {
                    sel.push(id);
                }
            }
            sel
        } else if mods.shift {
            let mut sel = ctrl.selection().to_vec();
            for id in touched {
                if !sel.contains(&id) {
                    sel.push(id);
                }
            }
            sel
        } else {
            touched
        };
        ctrl.set_selection(next);
        self.selection_box = None;
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.pan_x += dx;
        self.pan_y += dy;
    }

    pub fn drag_selection(
        &mut self,
        node_id: &str,
        world_delta: (f64, f64),
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) {
        let sel = if ctrl.selection().contains(&node_id.to_owned()) {
            ctrl.selection().to_vec()
        } else {
            ctrl.set_selection(vec![node_id.to_owned()]);
            vec![node_id.to_owned()]
        };
        let snapped = (
            (world_delta.0 / GRID_STEP).round() * GRID_STEP,
            (world_delta.1 / GRID_STEP).round() * GRID_STEP,
        );
        self.drag_by = Some(snapped);
        ctrl.move_nodes(&sel, snapped.0, snapped.1, session);

        if sel.len() == 1
            && let Some(node) = ctrl.nodes().into_iter().find(|n| n.id == sel[0])
        {
            let header_pt = (node.x + card_width(&node) * 0.5, node.y + 15.0);
            self.landing_wire = self.wire_at(header_pt, Some(&node.id), ctrl);
            if let Some(wire) = self.landing_wire.take() {
                ctrl.place_node_on_wire(
                    &node.id,
                    (&wire.from_node, &wire.from_port),
                    (&wire.to_node, &wire.to_port),
                    session,
                );
            }
        }
        self.drag_by = None;
    }

    pub fn drag_frame(
        &mut self,
        frame_idx: usize,
        screen_delta: (f64, f64),
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) {
        let dx = screen_delta.0 / self.zoom;
        let dy = screen_delta.1 / self.zoom;
        ctrl.move_frame(frame_idx, dx, dy, session);
        self.selected_frame = Some(frame_idx);
    }

    pub fn resize_frame(
        &mut self,
        frame_idx: usize,
        edge: FrameResizeEdge,
        screen_delta: (f64, f64),
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) {
        let frames = ctrl.frames();
        let Some(f) = frames.get(frame_idx) else {
            return;
        };
        let dx = screen_delta.0 / self.zoom;
        let dy = screen_delta.1 / self.zoom;
        let (nw, nh) = match edge {
            FrameResizeEdge::Right => ((f.width + dx).max(FRAME_MIN_WIDTH), f.height),
            FrameResizeEdge::Bottom => (f.width, (f.height + dy).max(FRAME_MIN_HEIGHT)),
            FrameResizeEdge::Corner => (
                (f.width + dx).max(FRAME_MIN_WIDTH),
                (f.height + dy).max(FRAME_MIN_HEIGHT),
            ),
        };
        ctrl.reshape_frame(frame_idx, f.x, f.y, nw, nh, session);
    }

    pub fn begin_frame_rename(&mut self, frame_idx: usize, ctrl: &NodeEffectsController) -> bool {
        let frames = ctrl.frames();
        let Some(f) = frames.get(frame_idx) else {
            return false;
        };
        self.renaming_frame = Some(frame_idx);
        self.rename_text = f.title.clone();
        true
    }

    pub fn click_wire(&mut self, screen_pt: (f64, f64), ctrl: &mut NodeEffectsController) -> bool {
        let world = self.screen_to_world(screen_pt);
        if let Some(wire) = self.wire_at(world, None, ctrl) {
            self.selected_wire = Some(wire);
            self.selected_frame = None;
            self.selected_reroute = None;
            ctrl.set_selection(Vec::new());
            true
        } else {
            false
        }
    }

    pub fn double_click_wire(
        &mut self,
        screen_pt: (f64, f64),
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) -> bool {
        let world = self.screen_to_world(screen_pt);
        if let Some(rr) = self.reroute_at(world, ctrl) {
            self.selected_reroute = Some(rr);
            return false;
        }
        let Some(wire) = self.wire_at(world, None, ctrl) else {
            return false;
        };
        let index = wire.via.len();
        ctrl.add_reroute(
            &wire.to_node,
            &wire.to_port,
            index,
            world.0,
            world.1,
            session,
        );
        self.selected_reroute = Some(RerouteSelection {
            to_node: wire.to_node,
            to_port: wire.to_port,
            index,
        });
        true
    }

    pub fn reroute_at(
        &self,
        world: (f64, f64),
        ctrl: &NodeEffectsController,
    ) -> Option<RerouteSelection> {
        let radius = 10.0 / self.zoom.max(0.25);
        for w in ctrl.wires() {
            for (index, &pt) in w.via.iter().enumerate() {
                if dist(world, pt) <= radius {
                    return Some(RerouteSelection {
                        to_node: w.to_node,
                        to_port: w.to_port,
                        index,
                    });
                }
            }
        }
        None
    }

    pub fn reroute_dot_size(&self, to_node: &str, to_port: &str, index: usize) -> f64 {
        let selected = self
            .selected_reroute
            .as_ref()
            .is_some_and(|r| r.to_node == to_node && r.to_port == to_port && r.index == index);
        if selected { 10.0 } else { 6.0 }
    }

    pub fn connect_ports_drag(
        &mut self,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) -> bool {
        match ctrl.connect_ports(from_node, from_port, to_node, to_port, session) {
            None => {
                self.refusal = None;
                true
            }
            Some(err) => {
                self.refusal = Some(err);
                false
            }
        }
    }

    pub fn open_context_menu_for_selection(&mut self, ctrl: &NodeEffectsController) {
        if let Some(frame_idx) = self.selected_frame {
            self.context_menu = ContextMenuKind::Frame { index: frame_idx };
        } else if let Some(node_id) = ctrl.selected() {
            self.context_menu = ContextMenuKind::Node {
                node_id: node_id.to_owned(),
            };
        } else {
            self.context_menu = ContextMenuKind::Canvas;
        }
    }

    pub fn right_click_node(&mut self, node_id: &str, ctrl: &mut NodeEffectsController) {
        if !ctrl.selection().contains(&node_id.to_owned()) {
            ctrl.set_selection(vec![node_id.to_owned()]);
        }
        self.context_menu = ContextMenuKind::Node {
            node_id: node_id.to_owned(),
        };
    }

    pub fn right_click_canvas(&mut self, screen_pt: (f64, f64)) {
        self.context_menu_world = self.screen_to_world(screen_pt);
        self.context_menu = ContextMenuKind::Canvas;
    }

    pub fn right_click_port(&mut self, node_id: &str, port: &str, is_input: bool) {
        self.context_menu = ContextMenuKind::Port {
            node_id: node_id.to_owned(),
            port: port.to_owned(),
            is_input,
        };
    }

    pub fn right_click_frame(&mut self, frame_idx: usize) {
        self.selected_frame = Some(frame_idx);
        self.context_menu = ContextMenuKind::Frame { index: frame_idx };
    }

    pub fn right_click_wire(&mut self, wire: &CanvasWireItem, screen_pt: (f64, f64)) {
        self.context_menu_world = self.screen_to_world(screen_pt);
        self.context_menu = ContextMenuKind::Wire {
            to_node: wire.to_node.clone(),
            to_port: wire.to_port.clone(),
        };
    }

    pub fn port_menu_shows_show_on_node(&self) -> bool {
        matches!(
            self.context_menu,
            ContextMenuKind::Port { is_input: true, .. }
        )
    }

    pub fn inline_edit_type(
        &mut self,
        node_id: &str,
        port: &str,
        typed: &str,
        ctrl: &mut NodeEffectsController,
        session: &DocumentSession,
    ) -> bool {
        if !ctrl.editable() {
            return false;
        }
        let val = Value::String(typed.to_owned());
        if let Some(problem) = ctrl.node_field_refusal(node_id, port, &val) {
            self.inline_editor = Some(InlineCardEditorState {
                node_id: node_id.to_owned(),
                port: port.to_owned(),
                text: typed.to_owned(),
                refusal: Some(problem),
                focused: true,
            });
            return false;
        }
        let parsed = typed.trim().parse::<f64>().map(Value::from).unwrap_or(val);
        ctrl.set_field(node_id, port, &parsed, session);
        self.inline_editor = Some(InlineCardEditorState {
            node_id: node_id.to_owned(),
            port: port.to_owned(),
            text: typed.to_owned(),
            refusal: None,
            focused: true,
        });
        true
    }
}

pub fn frame_rect(frame: &CanvasFrameItem) -> RectF {
    RectF {
        x: frame.x,
        y: frame.y,
        width: frame.width,
        height: frame.height,
    }
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn point_to_segment_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-9 {
        return dist(p, a);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj = (a.0 + t * dx, a.1 + t * dy);
    dist(p, proj)
}
