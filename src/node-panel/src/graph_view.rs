use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Div, Entity, EventEmitter,
    FocusHandle, Focusable, Font, FontWeight, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Rgba, ScrollDelta,
    ScrollEvent, SharedString, Subscription, Task, TextRun, Window, accesskit, anchored, canvas,
    deferred, div, fill, point, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, Panel, PanelEvent};
use hikari_settings::WindowId;
use hikari_shell::controls::{TextField, tooltip_body, with_tooltip};
use hikari_shell::{
    HeaderTool, HeaderTools, HeldKey, HotkeyWindow, KeymapHandle, LocaleDirectionExt as _,
    LuaTrustBar, PanelCommands, TextMenu, after_blur, offer_panel_commands, program_direction,
};
use hikari_subtitle::LineId;
use hikari_theme::ui_font::{TypeRole, UiFont};

use crate::add_popup_view::{AddPopup, AddPopupAction};
use crate::controller::{CanvasNodeItem, CanvasPortItem, CanvasWireItem, FormFieldRow};
use crate::field_inputs::{FieldInputs, FieldKey, FieldText, focus_after_frame, with_field_keys};
use crate::geometry::{
    FrameDrag, FrameEdges, GRID_STEP, Geometry, HEADER_HEIGHT, MAX_ZOOM, MIN_ZOOM, NODE_WIDTH, Pt,
    ROW_HEIGHT, Rect, RerouteDrag, WIDEST_NODE, fit, reshaped, same_wire, step_target,
    wire_controls,
};
use crate::graph_menus::{self, MenuContext, PortInfo};
use crate::inspector_view::NodeInspectorView;
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{
    dispatch_global_key, global_command, tr, tr_args, tr_count, wire_problem_text, with_key,
};
use crate::widgets::{
    BorderPx as _, Menu, MenuKey, Pal, alpha, bounds_probe, button, card_rename_field, darker,
    hsla, icon, icon_menu_button, label, menu_popup, on_press, primary_button, quiet_tool_button,
    tab_stop, tool_button,
};

pub const PANEL_NODE_GRAPH: &str = "NodeGraph";

const REFUSAL_TIME: Duration = Duration::from_secs(3);
const FRAME_TITLE: &str = "node-effects-frame";
/// GPUI reports a wheel notch as three lines; Qt counts 120 for it.
const ROTATION_PER_LINE: f64 = 120.0 / 3.0;

/// A wire being dragged from an output, or picked up from an input.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingWire {
    pub from_node: String,
    pub from_port: String,
    pub port_type: String,
    pub detach_node: String,
    pub detach_port: String,
    pub world: Pt,
    pub at: Pt,
}

#[derive(Debug, Clone, PartialEq)]
struct WireTarget {
    node: String,
    port: String,
    problem: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Gesture {
    None,
    Background {
        start: Pt,
        last: Pt,
        panning: bool,
        moved: bool,
    },
    Node {
        id: String,
        start: Pt,
        narrow: bool,
        dragged: bool,
        moving: Vec<String>,
        by: Pt,
    },
    Frame {
        index: usize,
        start: Pt,
        dragged: bool,
    },
    FrameEdge {
        index: usize,
        edges: FrameEdges,
        start: Pt,
        base: Rect,
    },
    Reroute {
        to_node: String,
        to_port: String,
        index: usize,
        start: Pt,
        dragged: bool,
    },
    Wire,
    Minimap,
}

/// What a pointer press on the canvas landed on, front to back.
#[derive(Debug, Clone, PartialEq)]
enum Hit {
    InsertButton,
    Minimap,
    Reroute(CanvasWireItem, usize),
    Output(String, CanvasPortItem),
    Input(String, CanvasPortItem),
    Fold(String),
    Card(String),
    FrameEdge(usize, FrameEdges),
    FrameTitle(usize),
    Background,
}

#[derive(Default)]
struct Snapshot {
    nodes: Vec<CanvasNodeItem>,
    wires: Vec<CanvasWireItem>,
    frames: Vec<crate::controller::CanvasFrameItem>,
    selection: Vec<String>,
}

/// The text field that is open over the canvas.
#[derive(Clone, PartialEq, Eq, Hash)]
enum CanvasField {
    Node(String),
    Frame(usize),
    Connect,
    Add,
}

const CRUMB: &str = "node-graph-crumb-";
const ADD: &str = "node-graph-add";
const ZOOM_OUT: &str = "node-graph-zoom-out";
const ZOOM_100: &str = "node-graph-zoom";
const ZOOM_IN: &str = "node-graph-zoom-in";
const FIT: &str = "node-graph-fit";

/// The Graph panel: the node canvas of Node effects mode (`NodeGraphCanvas.qml`).
pub struct NodeGraphView {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    header: HeaderTools,
    stage: Rc<Cell<Bounds<Pixels>>>,
    snap: Snapshot,
    widths: HashMap<String, f64>,
    pub zoom: f64,
    pub pan: Pt,
    unfolded: HashSet<String>,
    fitted_for: Option<(Option<LineId>, usize)>,
    fit_pending: bool,
    pointer: Option<Pt>,
    hovered_wire: Option<CanvasWireItem>,
    selected_wire: Option<CanvasWireItem>,
    landing_wire: Option<CanvasWireItem>,
    selected_frame: Option<usize>,
    selected_reroute: Option<(String, String, usize)>,
    pending: Option<PendingWire>,
    target: Option<WireTarget>,
    refusal: String,
    refusal_task: Option<Task<()>>,
    gesture: Gesture,
    frame_drag: Option<FrameDrag>,
    frame_shape: Option<(usize, Rect)>,
    reroute_drag: Option<RerouteDrag>,
    selection_box: Option<(Pt, Pt)>,
    space_held: bool,
    compare_held: Option<HeldKey>,
    _held_blur: Option<Subscription>,
    minimap_shown: bool,
    renaming: Option<(String, String)>,
    renaming_frame: Option<(usize, String)>,
    fields: FieldInputs<CanvasField>,
    typing: Option<Entity<InputState>>,
    rename_menu: Option<TextMenu<InputState>>,
    card_inputs: HashMap<CardInputId, Entity<NodeInspectorView>>,
    pub(crate) menu: Option<Menu>,
    pub(crate) menu_context: Option<(MenuContext, Pt)>,
    pub(crate) connect: Option<graph_menus::ConnectPopup>,
    pub(crate) add: Option<AddPopup>,
    empty_menu: Option<Menu>,
    preset_button: Rc<Cell<Bounds<Pixels>>>,
    library_button: Rc<Cell<Bounds<Pixels>>>,
    _subscriptions: Vec<Subscription>,
}

/// The node and the name of an input that is edited on the node's card.
type CardInputId = (String, String);

impl EventEmitter<PanelEvent> for NodeGraphView {}

impl NodeGraphView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        offer_panel_commands(window, cx);
        let effects = NodeEffects::of(window, cx);
        let mut subscriptions = vec![cx.subscribe_in(
            &effects,
            window,
            |this, _, event: &NodeEffectsEvent, window, cx| match event {
                NodeEffectsEvent::Changed => this.graph_changed(cx),
                NodeEffectsEvent::CentreOn(id) => {
                    this.centre_on(id);
                    cx.notify();
                }
                NodeEffectsEvent::FocusGraph => window.focus(&this.focus, cx),
                _ => {}
            },
        )];
        subscriptions.push(cx.on_release(|this, cx| {
            this.effects
                .update(cx, |e, cx| e.set_graph_panel_shown(false, cx));
        }));
        let mut this = Self {
            effects,
            focus: cx.focus_handle(),
            header: HeaderTools::default(),
            stage: Rc::new(Cell::new(Bounds::default())),
            snap: Snapshot::default(),
            widths: HashMap::new(),
            zoom: 1.0,
            pan: (40.0, 40.0),
            unfolded: HashSet::new(),
            fitted_for: None,
            fit_pending: false,
            pointer: None,
            hovered_wire: None,
            selected_wire: None,
            landing_wire: None,
            selected_frame: None,
            selected_reroute: None,
            pending: None,
            target: None,
            refusal: String::new(),
            refusal_task: None,
            gesture: Gesture::None,
            frame_drag: None,
            frame_shape: None,
            reroute_drag: None,
            selection_box: None,
            space_held: false,
            compare_held: None,
            _held_blur: None,
            minimap_shown: false,
            renaming: None,
            renaming_frame: None,
            fields: FieldInputs::default(),
            typing: None,
            rename_menu: None,
            card_inputs: HashMap::new(),
            menu: None,
            menu_context: None,
            connect: None,
            add: None,
            empty_menu: None,
            preset_button: Rc::default(),
            library_button: Rc::default(),
            _subscriptions: subscriptions,
        };
        this.refresh_snapshot(cx);
        if this.effects.read(cx).controller().has_graph() && !this.snap.nodes.is_empty() {
            this.fitted_for = Some(this.fit_key(cx));
            this.fit_pending = true;
        }
        this
    }

    pub fn effects(&self) -> &Entity<NodeEffects> {
        &self.effects
    }

    fn fit_key(&self, cx: &App) -> (Option<LineId>, usize) {
        let c = self.effects.read(cx).controller();
        (c.current(), c.path().len())
    }

    fn refresh_snapshot(&mut self, cx: &App) {
        let effects = self.effects.read(cx);
        self.minimap_shown = effects.minimap_shown();
        let c = effects.controller();
        self.snap = Snapshot {
            nodes: c.nodes(),
            wires: c.wires(),
            frames: c.frames(),
            selection: c.selection().to_vec(),
        };
    }

    fn graph_changed(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::take(&mut self.snap.selection);
        self.refresh_snapshot(cx);
        if self
            .selected_frame
            .is_some_and(|f| f >= self.snap.frames.len())
        {
            self.selected_frame = None;
        }
        if let Some((n, p, i)) = &self.selected_reroute
            && !self
                .snap
                .wires
                .iter()
                .any(|w| &w.to_node == n && &w.to_port == p && w.via.len() > *i)
        {
            self.selected_reroute = None;
        }
        self.hovered_wire = None;
        if self.snap.selection != before && !self.snap.selection.is_empty() {
            self.selected_wire = None;
            self.selected_frame = None;
            self.selected_reroute = None;
        }
        let key = self.fit_key(cx);
        if self.fitted_for != Some(key) && self.effects.read(cx).controller().has_graph() {
            self.fitted_for = Some(key);
            self.fit_pending = true;
        }
        cx.notify();
    }

    pub(crate) fn editable(&self, cx: &App) -> bool {
        let c = self.effects.read(cx).controller();
        c.editable() && !c.newer_format()
    }

    fn viewport(&self) -> (f64, f64) {
        let b = self.stage.get();
        (f64::from(b.size.width), f64::from(b.size.height))
    }

    fn local(&self, p: Point<Pixels>) -> Pt {
        let b = self.stage.get();
        (f64::from(p.x - b.origin.x), f64::from(p.y - b.origin.y))
    }

    fn to_window(&self, p: Pt) -> Point<Pixels> {
        let b = self.stage.get();
        point(b.origin.x + px(p.0 as f32), b.origin.y + px(p.1 as f32))
    }

    pub fn to_world(&self, p: Pt) -> Pt {
        (
            (p.0 - self.pan.0) / self.zoom,
            (p.1 - self.pan.1) / self.zoom,
        )
    }

    fn to_screen(&self, p: Pt) -> Pt {
        (p.0 * self.zoom + self.pan.0, p.1 * self.zoom + self.pan.1)
    }

    fn node_drag(&self) -> Option<(&[String], f64, f64)> {
        match &self.gesture {
            Gesture::Node {
                dragged: true,
                moving,
                by,
                ..
            } => Some((moving.as_slice(), by.0, by.1)),
            _ => None,
        }
    }

    fn geo(&self) -> Geometry<'_> {
        Geometry {
            nodes: &self.snap.nodes,
            wires: &self.snap.wires,
            frames: &self.snap.frames,
            selection: &self.snap.selection,
            widths: &self.widths,
            unfolded: &self.unfolded,
            node_drag: self.node_drag(),
            frame_drag: self.frame_drag.as_ref(),
            frame_shape: self.frame_shape,
            reroute_drag: self.reroute_drag.as_ref(),
        }
    }

    pub(crate) fn node(&self, id: &str) -> Option<&CanvasNodeItem> {
        self.snap.nodes.iter().find(|n| n.id == id)
    }

    pub(crate) fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut crate::controller::NodeEffectsController,
            &mut hikari_document::DocumentSession,
        ) -> R,
    ) -> Option<R> {
        let out = self.effects.update(cx, |e, cx| e.edit(cx, f));
        self.refresh_snapshot(cx);
        cx.notify();
        out
    }

    fn set_selection(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if !ids.is_empty() {
            self.selected_wire = None;
            self.selected_frame = None;
            self.selected_reroute = None;
        }
        self.effects.update(cx, |e, cx| {
            e.controller_mut(cx).set_selection(ids);
            e.request(NodeEffectsEvent::Changed, cx);
        });
        self.refresh_snapshot(cx);
        cx.notify();
    }

    fn select(&mut self, id: &str, add: bool, cx: &mut Context<Self>) {
        if !add {
            let ids = if id.is_empty() {
                Vec::new()
            } else {
                vec![id.to_owned()]
            };
            self.set_selection(ids, cx);
            return;
        }
        let mut chosen = self.snap.selection.clone();
        if let Some(at) = chosen.iter().position(|x| x == id) {
            chosen.remove(at);
        } else {
            chosen.push(id.to_owned());
        }
        self.set_selection(chosen, cx);
    }

    fn select_box(&mut self, ids: Vec<String>, ctrl: bool, shift: bool, cx: &mut Context<Self>) {
        if ctrl {
            let mut chosen = self.snap.selection.clone();
            for id in ids {
                if let Some(at) = chosen.iter().position(|x| *x == id) {
                    chosen.remove(at);
                } else {
                    chosen.push(id);
                }
            }
            self.set_selection(chosen, cx);
        } else if shift {
            let mut chosen = self.snap.selection.clone();
            for id in ids {
                if !chosen.contains(&id) {
                    chosen.push(id);
                }
            }
            self.set_selection(chosen, cx);
        } else {
            self.set_selection(ids, cx);
        }
    }

    fn select_wire(&mut self, w: Option<CanvasWireItem>, cx: &mut Context<Self>) {
        let some = w.is_some();
        self.selected_wire = w;
        if some {
            self.set_selection(Vec::new(), cx);
        }
        cx.notify();
    }

    fn select_frame(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected_reroute = None;
        self.selected_wire = None;
        self.set_selection(Vec::new(), cx);
        self.selected_frame = Some(index);
    }

    fn select_reroute(&mut self, w: &CanvasWireItem, index: usize, cx: &mut Context<Self>) {
        self.selected_frame = None;
        self.selected_wire = None;
        self.set_selection(Vec::new(), cx);
        self.selected_reroute = Some((w.to_node.clone(), w.to_port.clone(), index));
    }

    pub fn centre_on(&mut self, id: &str) {
        let geo = self.geo();
        let Some(n) = geo.node(id) else {
            return;
        };
        let c = geo.centre(n);
        let (w, h) = self.viewport();
        self.pan = (w / 2.0 - c.0 * self.zoom, h / 2.0 - c.1 * self.zoom);
    }

    fn ensure_visible(&mut self, id: &str) {
        let geo = self.geo();
        let Some(n) = geo.node(id) else {
            return;
        };
        let r = geo.card_rect(n);
        let (vw, vh) = self.viewport();
        let (left, top) = self.to_screen((r.x, r.y));
        let (right, bottom) = (left + r.width * self.zoom, top + r.height * self.zoom);
        if left < 0.0 || top < 0.0 || right > vw || bottom > vh {
            self.centre_on(id);
        }
    }

    fn step(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        if self.snap.nodes.is_empty() {
            return;
        }
        let current = self
            .effects
            .read(cx)
            .controller()
            .selected()
            .map(str::to_owned);
        let target = {
            let geo = self.geo();
            match current.as_deref().and_then(|id| geo.node(id)) {
                None => Some(self.snap.nodes[0].id.clone()),
                Some(cur) => step_target(&geo, cur, dx, dy).map(|n| n.id.clone()),
            }
        };
        if let Some(id) = target {
            self.select(&id, false, cx);
            self.ensure_visible(&id);
        }
    }

    fn nudge(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        if self.snap.selection.is_empty() || !self.editable(cx) {
            return;
        }
        let ids = self.snap.selection.clone();
        self.edit(cx, |c, s| {
            c.move_nodes(&ids, dx * GRID_STEP, dy * GRID_STEP, s)
        });
    }

    pub fn zoom_at(&mut self, at: Pt, to: f64) {
        let z = to.clamp(MIN_ZOOM, MAX_ZOOM);
        let world = self.to_world(at);
        self.zoom = z;
        self.pan = (at.0 - world.0 * z, at.1 - world.1 * z);
    }

    pub fn zoom_by(&mut self, factor: f64) {
        let (w, h) = self.viewport();
        self.zoom_at((w / 2.0, h / 2.0), self.zoom * factor);
    }

    pub fn fit(&mut self) {
        let geo = self.geo();
        let all: Vec<&CanvasNodeItem> = self.snap.nodes.iter().collect();
        let (z, x, y) = fit(geo.bounds(&all), self.viewport());
        self.zoom = z;
        self.pan = (x, y);
    }

    fn frame_selection(&mut self) {
        let geo = self.geo();
        let chosen: Vec<&CanvasNodeItem> = self
            .snap
            .nodes
            .iter()
            .filter(|n| self.snap.selection.contains(&n.id))
            .collect();
        let nodes: Vec<&CanvasNodeItem> = if chosen.is_empty() {
            self.snap.nodes.iter().collect()
        } else {
            chosen
        };
        let (z, x, y) = fit(geo.bounds(&nodes), self.viewport());
        self.zoom = z;
        self.pan = (x, y);
    }

    fn paste_point(&self) -> Pt {
        let (w, h) = self.viewport();
        self.pointer.unwrap_or((w / 2.0, h / 2.0))
    }

    pub(crate) fn paste_at(&mut self, at: Pt, cx: &mut Context<Self>) -> bool {
        let world = self.to_world(at);
        self.edit(cx, |c, s| c.paste(world.0.round(), world.1.round(), s))
            .is_some_and(|ids| !ids.is_empty())
    }

    pub(crate) fn put_in_frame(&mut self, ids: &[String], cx: &mut Context<Self>) {
        if ids.is_empty() || !self.editable(cx) {
            return;
        }
        let bounds = {
            let geo = self.geo();
            let nodes: Vec<&CanvasNodeItem> = ids.iter().filter_map(|id| geo.node(id)).collect();
            geo.bounds(&nodes)
        };
        let Some(b) = bounds else {
            return;
        };
        let x = b.x - crate::geometry::FRAME_MARGIN;
        let y = b.y - crate::geometry::FRAME_MARGIN - crate::geometry::FRAME_TITLE_HEIGHT;
        let w = b.x + b.width + crate::geometry::FRAME_MARGIN - x;
        let h = b.y + b.height + crate::geometry::FRAME_MARGIN - y;
        let title = tr(cx, FRAME_TITLE);
        self.edit(cx, |c, s| c.add_frame(x, y, w, h, &title, s));
    }

    pub(crate) fn add_frame_at(&mut self, at: Pt, cx: &mut Context<Self>) {
        if !self.editable(cx) {
            return;
        }
        let w = self.to_world(at);
        let (x, y) = (
            (w.0 / GRID_STEP).round() * GRID_STEP,
            (w.1 / GRID_STEP).round() * GRID_STEP,
        );
        let title = tr(cx, FRAME_TITLE);
        self.edit(cx, |c, s| c.add_frame(x, y, 240.0, 160.0, &title, s));
    }

    pub(crate) fn remove_frame(&mut self, index: usize, cx: &mut Context<Self>) {
        self.edit(cx, |c, s| c.delete_frame(index, s));
        self.selected_frame = None;
    }

    pub(crate) fn start_frame_rename(&mut self, index: usize, cx: &mut Context<Self>) {
        self.select_frame(index, cx);
        let title = self
            .snap
            .frames
            .get(index)
            .map(|f| f.title.clone())
            .unwrap_or_default();
        self.renaming_frame = Some((index, title));
    }

    fn finish_frame_rename(&mut self, cx: &mut Context<Self>) {
        let Some((index, typed)) = self.renaming_frame.take() else {
            return;
        };
        let text = if typed.trim().is_empty() {
            tr(cx, FRAME_TITLE)
        } else {
            typed
        };
        self.edit(cx, |c, s| c.rename_frame(index, &text, s));
    }

    pub(crate) fn start_rename(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.editable(cx) && self.geo().node(id).is_some() {
            self.renaming = Some((id.to_owned(), id.to_owned()));
            cx.notify();
        }
    }

    fn rename_problem(&self, cx: &App) -> String {
        match &self.renaming {
            Some((id, to)) if to != id => self
                .effects
                .read(cx)
                .controller()
                .node_name_refusal(id, to)
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let Some((from, to)) = self.renaming.clone() else {
            return;
        };
        if to == from || !self.rename_problem(cx).is_empty() {
            return;
        }
        self.renaming = None;
        self.edit(cx, |c, s| c.rename_node(&from, &to, s));
        self.select(&to, false, cx);
    }

    pub(crate) fn add_reroute_at(&mut self, w: &CanvasWireItem, at: Pt, cx: &mut Context<Self>) {
        let world = self.to_world(at);
        let segment = self
            .geo()
            .wire_hit(world, "", Some(w), self.zoom)
            .map_or(w.via.len(), |h| h.segment);
        let (to_node, to_port) = (w.to_node.clone(), w.to_port.clone());
        self.edit(cx, |c, s| {
            c.add_reroute(
                &to_node,
                &to_port,
                segment,
                world.0.round(),
                world.1.round(),
                s,
            )
        });
    }

    pub(crate) fn remove_wire(&mut self, w: &CanvasWireItem, cx: &mut Context<Self>) {
        if !self.editable(cx) {
            return;
        }
        let (n, p) = (w.to_node.clone(), w.to_port.clone());
        self.edit(cx, |c, s| c.disconnect_input(&n, &p, s));
        if self.selected_wire.as_ref().is_some_and(|x| same_wire(x, w)) {
            self.selected_wire = None;
        }
        if self.hovered_wire.as_ref().is_some_and(|x| same_wire(x, w)) {
            self.hovered_wire = None;
        }
    }

    pub(crate) fn go_to(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select(id, false, cx);
        self.centre_on(id);
    }

    pub(crate) fn show_refusal(&mut self, text: String, cx: &mut Context<Self>) {
        self.refusal = text;
        if self.refusal.is_empty() {
            self.refusal_task = None;
            return;
        }
        self.refusal_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFUSAL_TIME).await;
            let _ = this.update(cx, |this, cx| {
                this.refusal.clear();
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn open_add(&mut self, at: Option<Pt>, text: &str, cx: &mut Context<Self>) {
        self.add = Some(AddPopup::open(at, None, None, text, &self.effects, cx));
        cx.notify();
    }

    pub(crate) fn open_insert(
        &mut self,
        w: &CanvasWireItem,
        at: Option<Pt>,
        cx: &mut Context<Self>,
    ) {
        let at = at.or_else(|| self.geo().wire_middle(w).map(|m| self.to_screen(m)));
        self.add = Some(AddPopup::open(
            at,
            None,
            Some(w.clone()),
            "",
            &self.effects,
            cx,
        ));
        cx.notify();
    }

    fn add_at(&mut self, node_type: &str, cx: &mut Context<Self>) {
        let Some(add) = self.add.as_ref() else {
            return;
        };
        let (vw, vh) = self.viewport();
        let at = add.at.unwrap_or((vw / 2.0, vh / 2.0));
        let world = self.to_world(at);
        let into = add.into.clone();
        let from = add.from.clone();
        let node_type = node_type.to_owned();
        if let Some(w) = into {
            let inserted = self.edit(cx, |c, s| {
                c.insert_node_on_wire(
                    &node_type,
                    (
                        (world.0 - NODE_WIDTH / 2.0).round(),
                        (world.1 - HEADER_HEIGHT).round(),
                    ),
                    (&w.from_node, &w.from_port),
                    (&w.to_node, &w.to_port),
                    s,
                )
            });
            if inserted.flatten().is_none() {
                let text = tr(cx, "node-effects-that-node-doesn-t-fit");
                self.show_refusal(text, cx);
            }
            self.selected_wire = None;
            return;
        }
        let y = world.1
            - if from.is_some() {
                HEADER_HEIGHT + ROW_HEIGHT / 2.0
            } else {
                0.0
            };
        self.edit(cx, |c, s| {
            c.add_node(
                &node_type,
                world.0.round(),
                y.round(),
                from.as_ref().map(|f| f.from_node.as_str()),
                from.as_ref().map(|f| f.from_port.as_str()),
                s,
            )
        });
    }

    fn add_snippet_at(&mut self, tier: &str, name: &str, cx: &mut Context<Self>) {
        let (vw, vh) = self.viewport();
        let at = self
            .add
            .as_ref()
            .and_then(|a| a.at)
            .unwrap_or((vw / 2.0, vh / 2.0));
        let world = self.to_world(at);
        let (tier, name) = (tier.to_owned(), name.to_owned());
        self.edit(cx, |c, s| {
            c.add_snippet(&tier, &name, world.0.round(), world.1.round(), s)
        });
    }

    fn landing(&self, id: &str, cx: &App) -> Option<CanvasWireItem> {
        let geo = self.geo();
        let n = geo.node(id)?;
        let r = geo.card_rect(n);
        let middle = (r.x + r.width / 2.0, r.y + HEADER_HEIGHT / 2.0);
        let w = geo.wire_at(middle, id, self.zoom)?;
        self.effects
            .read(cx)
            .controller()
            .fits_on_wire(id, &w.from_node, &w.from_port, &w.to_node, &w.to_port)
            .then_some(w)
    }

    fn card_point(&self, id: &str) -> Pt {
        let geo = self.geo();
        match geo.node(id) {
            Some(n) => {
                let p = geo.position(n);
                (
                    p.0 * self.zoom + self.pan.0 + 12.0,
                    p.1 * self.zoom + self.pan.1 + HEADER_HEIGHT * self.zoom,
                )
            }
            None => {
                let (w, h) = self.viewport();
                (w / 2.0, h / 2.0)
            }
        }
    }

    fn wire_middle_screen(&self, w: &CanvasWireItem) -> Option<Pt> {
        self.geo().wire_middle(w).map(|m| self.to_screen(m))
    }

    fn open_menu_from_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (vw, vh) = self.viewport();
        let centre = (vw / 2.0, vh / 2.0);
        if let Some(i) = self.selected_frame
            && let Some(f) = self.snap.frames.get(i)
        {
            let at = (
                f.x * self.zoom + self.pan.0 + 12.0,
                f.y * self.zoom + self.pan.1 + crate::geometry::FRAME_TITLE_HEIGHT * self.zoom,
            );
            self.open_menu(MenuContext::Frame(i), at, window, cx);
        } else if let Some(w) = self.selected_wire.clone() {
            let at = self.wire_middle_screen(&w).unwrap_or(centre);
            self.open_menu(MenuContext::Wire(w), at, window, cx);
        } else if !self.snap.selection.is_empty() {
            let at = self.card_point(&self.snap.selection[0].clone());
            self.open_menu(
                MenuContext::Nodes(self.snap.selection.clone()),
                at,
                window,
                cx,
            );
        } else {
            self.open_menu(MenuContext::Canvas, centre, window, cx);
        }
    }

    pub(crate) fn open_menu(
        &mut self,
        ctx: MenuContext,
        at: Pt,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_clipboard(cx);
        let entries = graph_menus::entries(&ctx, self, cx);
        self.menu = Some(Menu::new("canvas", entries, self.to_window(at)));
        self.menu_context = Some((ctx, at));
        cx.notify();
    }

    pub(crate) fn every(&self, ids: &[String], flag: fn(&CanvasNodeItem) -> bool) -> bool {
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.snap.nodes.iter().any(|n| n.id == *id && flag(n)))
    }

    pub(crate) fn toggle_bypass(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let on = !self.every(&ids, |n| n.bypass);
        self.edit(cx, |c, s| c.set_bypassed(&ids, on, s));
    }

    pub(crate) fn toggle_collapse(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let on = !self.every(&ids, |n| n.collapsed);
        self.edit(cx, |c, s| c.set_collapsed(&ids, on, s));
    }

    fn described_node(&self, cx: &App) -> Option<CanvasNodeItem> {
        if self.snap.selection.len() != 1 {
            return None;
        }
        let id = self.effects.read(cx).controller().selected()?.to_owned();
        self.snap
            .nodes
            .iter()
            .find(|n| n.id == id && n.known && !n.node_type.starts_with("plugin:"))
            .cloned()
    }

    fn action(&self, ks: &Keystroke, cx: &App) -> Option<String> {
        let keymap = cx.try_global::<KeymapHandle>()?.0.read(cx);
        let action = keymap.resolve_keystroke(HotkeyWindow::NodeGraph, ks, false, true)?;
        let id = hikari_shell::hotkey_id_of(action)?;
        (hikari_shell::hotkey_window_of(id) == HotkeyWindow::NodeGraph).then(|| action.to_owned())
    }

    /// The registry would update this view again, so its own commands run here.
    fn run_global_key(
        &mut self,
        ks: &Keystroke,
        typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match global_command(ks, typing, cx) {
            Some(own) if Self::COMMANDS.contains(&own.as_str()) => {
                self.claims(&own, cx) && self.run_hotkey(&own, window, cx)
            }
            Some(_) => dispatch_global_key(ks, typing, window, cx),
            None => false,
        }
    }

    pub(crate) fn run_hotkey(
        &mut self,
        symbol: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.effects.read(cx).controller().has_graph() {
            return false;
        }
        const EDITS: &[&str] = &[
            "NODE_GRAPH_ADD_NODE",
            "NODE_GRAPH_DELETE",
            "NODE_GRAPH_GROUP",
            "NODE_GRAPH_RENAME",
            "NODE_GRAPH_CUT",
            "NODE_GRAPH_BYPASS",
            "NODE_GRAPH_COLLAPSE",
            "NODE_GRAPH_FRAME",
            "NODE_GRAPH_PASTE",
            "NODE_GRAPH_DUPLICATE",
            "NODE_GRAPH_MOVE_LEFT",
            "NODE_GRAPH_MOVE_RIGHT",
            "NODE_GRAPH_MOVE_UP",
            "NODE_GRAPH_MOVE_DOWN",
        ];
        if EDITS.contains(&symbol) && !self.editable(cx) {
            return false;
        }
        let selection = self.snap.selection.clone();
        let (vw, vh) = self.viewport();
        match symbol {
            "NODE_GRAPH_ADD_NODE" => {
                window.focus(&self.focus, cx);
                self.open_add(None, "", cx);
            }
            "NODE_GRAPH_SELECT_ALL" => {
                let all = self.snap.nodes.iter().map(|n| n.id.clone()).collect();
                self.set_selection(all, cx);
            }
            "NODE_GRAPH_DELETE" => {
                if let Some((n, p, i)) = self.selected_reroute.take() {
                    self.edit(cx, |c, s| c.delete_reroute(&n, &p, i, s));
                } else if let Some(f) = self.selected_frame {
                    self.remove_frame(f, cx);
                } else if let Some(w) = self.selected_wire.clone() {
                    self.remove_wire(&w, cx);
                } else {
                    self.edit(cx, |c, s| c.remove_selected(s));
                }
            }
            "NODE_GRAPH_RENAME" => {
                if selection.len() != 1 {
                    return false;
                }
                window.focus(&self.focus, cx);
                self.start_rename(&selection[0], cx);
            }
            "NODE_GRAPH_COPY" => return self.copy(cx),
            "NODE_GRAPH_CUT" => {
                let ok = self.edit(cx, |c, s| c.cut_selection(s)) == Some(true);
                self.write_clipboard(cx);
                return ok;
            }
            "NODE_GRAPH_PASTE" => {
                self.read_clipboard(cx);
                let at = self.paste_point();
                return self.paste_at(at, cx);
            }
            "NODE_GRAPH_DUPLICATE" => {
                return self
                    .edit(cx, |c, s| c.duplicate_selection(s))
                    .is_some_and(|ids| !ids.is_empty());
            }
            "NODE_GRAPH_ABOUT" => {
                let Some(n) = self.described_node(cx) else {
                    return false;
                };
                self.effects
                    .read(cx)
                    .controller()
                    .open_node_guide(&n.node_type);
            }
            "NODE_GRAPH_GROUP" => {
                self.edit(cx, |c, s| c.group_selection(s));
            }
            "NODE_GRAPH_FRAME" => {
                if selection.is_empty() {
                    let at = self.paste_point();
                    self.add_frame_at(at, cx);
                } else {
                    self.put_in_frame(&selection, cx);
                }
            }
            "NODE_GRAPH_BYPASS" => {
                if selection.is_empty() {
                    return false;
                }
                self.toggle_bypass(selection, cx);
            }
            "NODE_GRAPH_COLLAPSE" => {
                if selection.is_empty() {
                    return false;
                }
                self.toggle_collapse(selection, cx);
            }
            "NODE_GRAPH_ENTER_GROUP" => {
                let id = self
                    .effects
                    .read(cx)
                    .controller()
                    .selected()
                    .map(str::to_owned);
                let Some(n) =
                    id.and_then(|id| self.snap.nodes.iter().find(|n| n.id == id).cloned())
                else {
                    return false;
                };
                if !n.group {
                    return false;
                }
                self.effects.update(cx, |e, cx| {
                    e.controller_mut(cx).enter_group(&n.id);
                    e.request(NodeEffectsEvent::Changed, cx);
                });
            }
            "NODE_GRAPH_LEAVE_GROUP" => {
                self.effects.update(cx, |e, cx| {
                    e.controller_mut(cx).leave_group();
                    e.request(NodeEffectsEvent::Changed, cx);
                });
            }
            "NODE_GRAPH_FIT" => self.fit(),
            "NODE_GRAPH_FRAME_SELECTION" => self.frame_selection(),
            "NODE_GRAPH_ZOOM_100" => self.zoom_at((vw / 2.0, vh / 2.0), 1.0),
            "NODE_GRAPH_ZOOM_IN" => self.zoom_by(1.25),
            "NODE_GRAPH_ZOOM_OUT" => self.zoom_by(1.0 / 1.25),
            "NODE_GRAPH_SELECT_LEFT" => self.step(-1.0, 0.0, cx),
            "NODE_GRAPH_SELECT_RIGHT" => self.step(1.0, 0.0, cx),
            "NODE_GRAPH_SELECT_UP" => self.step(0.0, -1.0, cx),
            "NODE_GRAPH_SELECT_DOWN" => self.step(0.0, 1.0, cx),
            "NODE_GRAPH_MOVE_LEFT" => self.nudge(-1.0, 0.0, cx),
            "NODE_GRAPH_MOVE_RIGHT" => self.nudge(1.0, 0.0, cx),
            "NODE_GRAPH_MOVE_UP" => self.nudge(0.0, -1.0, cx),
            "NODE_GRAPH_MOVE_DOWN" => self.nudge(0.0, 1.0, cx),
            "NODE_GRAPH_COMPARE_SOURCE" => {
                if !self.effects.read(cx).controller().video_preview() {
                    return false;
                }
                self.effects.update(cx, |e, cx| {
                    let c = e.controller_mut(cx);
                    let on = !c.comparing_source();
                    c.set_comparing_source(on);
                    e.request(NodeEffectsEvent::Changed, cx);
                });
            }
            _ => return false,
        }
        let _ = window;
        cx.notify();
        true
    }

    pub(crate) fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let ok = self
            .effects
            .update(cx, |e, cx| e.controller_mut(cx).copy_selection());
        self.write_clipboard(cx);
        ok
    }

    fn write_clipboard(&self, cx: &mut App) {
        let text = self
            .effects
            .read(cx)
            .controller()
            .clipboard_text()
            .to_owned();
        if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    fn read_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.effects
                .update(cx, |e, cx| e.controller_mut(cx).set_clipboard_text(text));
        }
    }

    fn claims(&self, symbol: &str, cx: &App) -> bool {
        let editable = self.editable(cx);
        let c = self.effects.read(cx).controller();
        let n = self.snap.selection.len();
        match symbol {
            "NODE_GRAPH_BYPASS" | "NODE_GRAPH_COLLAPSE" => editable && n > 0,
            "NODE_GRAPH_ABOUT" => self.described_node(cx).is_some(),
            "NODE_GRAPH_RENAME" => editable && n == 1,
            "NODE_GRAPH_COPY" => n > 0,
            "NODE_GRAPH_CUT" | "NODE_GRAPH_DUPLICATE" => editable && n > 0,
            "NODE_GRAPH_PASTE" => editable,
            "NODE_GRAPH_FRAME" => editable,
            "NODE_GRAPH_COMPARE_SOURCE" => c.video_preview(),
            _ => true,
        }
    }

    fn start_wire(&mut self, node: &str, port: &CanvasPortItem, at: Pt, cx: &mut Context<Self>) {
        self.pending = Some(PendingWire {
            from_node: node.to_owned(),
            from_port: port.name.clone(),
            port_type: port.port_type.clone(),
            detach_node: String::new(),
            detach_port: String::new(),
            world: self.to_world(at),
            at,
        });
        self.gesture = Gesture::Wire;
        self.drag_wire(at, cx);
    }

    fn pick_up_wire(&mut self, node: &str, port: &str, at: Pt, cx: &mut Context<Self>) -> bool {
        let Some(w) = self
            .snap
            .wires
            .iter()
            .find(|w| w.to_node == node && w.to_port == port)
            .cloned()
        else {
            return false;
        };
        self.pending = Some(PendingWire {
            from_node: w.from_node,
            from_port: w.from_port,
            port_type: w.port_type,
            detach_node: node.to_owned(),
            detach_port: port.to_owned(),
            world: self.to_world(at),
            at,
        });
        self.gesture = Gesture::Wire;
        self.drag_wire(at, cx);
        true
    }

    fn drag_wire(&mut self, at: Pt, cx: &mut Context<Self>) {
        let world = self.to_world(at);
        let hit = self.geo().input_at(world);
        let Some(p) = self.pending.as_mut() else {
            return;
        };
        p.world = world;
        p.at = at;
        let p = p.clone();
        self.target = match hit {
            Some((node, port)) if !port.is_empty() => {
                let problem = if node == p.detach_node && port == p.detach_port {
                    String::new()
                } else {
                    self.effects
                        .read(cx)
                        .controller()
                        .wire_problem(&p.from_node, &p.from_port, &node, &port)
                        .map(|problem| wire_problem_text(cx, problem))
                        .unwrap_or_default()
                };
                Some(WireTarget {
                    node,
                    port,
                    problem,
                })
            }
            _ => None,
        };
        cx.notify();
    }

    fn drop_wire(&mut self, at: Pt, cx: &mut Context<Self>) {
        let Some(p) = self.pending.take() else {
            return;
        };
        self.target = None;
        let hit = self.geo().input_at(self.to_world(at));
        match hit {
            Some((node, port)) if !port.is_empty() => {
                if node == p.detach_node && port == p.detach_port {
                    return;
                }
                let problem = self.effects.read(cx).controller().wire_problem(
                    &p.from_node,
                    &p.from_port,
                    &node,
                    &port,
                );
                if let Some(problem) = problem {
                    self.show_refusal(wire_problem_text(cx, problem), cx);
                    return;
                }
                let refusal = self.edit(cx, |c, s| {
                    if !p.detach_node.is_empty() {
                        c.disconnect_input(&p.detach_node, &p.detach_port, s);
                    }
                    c.connect_ports(&p.from_node, &p.from_port, &node, &port, s)
                });
                self.show_refusal(
                    refusal
                        .flatten()
                        .map(|problem| wire_problem_text(cx, problem))
                        .unwrap_or_default(),
                    cx,
                );
            }
            Some(_) => {}
            None => {
                if !p.detach_node.is_empty() {
                    self.edit(cx, |c, s| {
                        c.disconnect_input(&p.detach_node, &p.detach_port, s)
                    });
                } else {
                    self.add = Some(AddPopup::open(
                        Some(at),
                        Some(p),
                        None,
                        "",
                        &self.effects,
                        cx,
                    ));
                }
            }
        }
        cx.notify();
    }

    fn insert_button_wire(&self, cx: &App) -> Option<CanvasWireItem> {
        let w = self
            .hovered_wire
            .clone()
            .or_else(|| self.selected_wire.clone())?;
        (self.editable(cx)
            && self.pending.is_none()
            && self.landing_wire.is_none()
            && self.geo().wire_length(&w, self.zoom) >= 64.0)
            .then_some(w)
    }

    fn minimap_rect(&self) -> Option<Rect> {
        if !self.minimap_shown {
            return None;
        }
        let (vw, vh) = self.viewport();
        Some(Rect {
            x: vw - 12.0 - 180.0,
            y: vh - 12.0 - 120.0,
            width: 180.0,
            height: 120.0,
        })
    }

    fn minimap_mapping(&self) -> (Rect, f64, Pt) {
        let (vw, vh) = self.viewport();
        let seen = Rect {
            x: -self.pan.0 / self.zoom,
            y: -self.pan.1 / self.zoom,
            width: vw / self.zoom,
            height: vh / self.zoom,
        };
        let geo = self.geo();
        let (mut left, mut top) = (seen.x, seen.y);
        let (mut right, mut bottom) = (seen.x + seen.width, seen.y + seen.height);
        for n in &self.snap.nodes {
            let r = geo.card_rect(n);
            left = left.min(r.x);
            top = top.min(r.y);
            right = right.max(r.x + r.width);
            bottom = bottom.max(r.y + r.height);
        }
        let whole = Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        };
        let factor =
            ((180.0 - 8.0) / whole.width.max(1.0)).min((120.0 - 8.0) / whole.height.max(1.0));
        let offset = (
            (180.0 - whole.width * factor) / 2.0 - whole.x * factor,
            (120.0 - whole.height * factor) / 2.0 - whole.y * factor,
        );
        (seen, factor, offset)
    }

    fn minimap_pan_to(&mut self, local: Pt) {
        let Some(r) = self.minimap_rect() else {
            return;
        };
        let (_, factor, offset) = self.minimap_mapping();
        let (x, y) = (local.0 - r.x, local.1 - r.y);
        let (wx, wy) = ((x - offset.0) / factor, (y - offset.1) / factor);
        let (vw, vh) = self.viewport();
        self.pan = (vw / 2.0 - wx * self.zoom, vh / 2.0 - wy * self.zoom);
    }

    fn hit(&self, at: Pt, cx: &App) -> Hit {
        if let Some(w) = self.insert_button_wire(cx)
            && let Some(m) = self.wire_middle_screen(&w)
            && (at.0 - m.0).abs() <= 11.0
            && (at.1 - m.1).abs() <= 11.0
        {
            return Hit::InsertButton;
        }
        if let Some(r) = self.minimap_rect()
            && r.contains(at)
            && self.effects.read(cx).controller().has_graph()
        {
            return Hit::Minimap;
        }
        let world = self.to_world(at);
        let geo = self.geo();
        let z = self.zoom;
        let mut card_hit = None;
        let mut order: Vec<&CanvasNodeItem> = self.snap.nodes.iter().collect();
        order.sort_by_key(|n| self.snap.selection.contains(&n.id));
        for n in order.iter().rev() {
            let r = geo.card_rect(n);
            if n.collapsed {
                if r.contains(world) {
                    card_hit = Some(Hit::Card(n.id.clone()));
                    break;
                }
                continue;
            }
            let p = geo.position(n);
            let rows_y = p.1 + HEADER_HEIGHT;
            let row = ((world.1 - rows_y) / ROW_HEIGHT).floor();
            let first_input = (n.fields.len() + Geometry::lua_rows(n)) as f64;
            let inputs = n.inputs.len() as f64;
            let outs = geo.shown_outputs(n);
            if row >= first_input && row < first_input + inputs {
                let port = &n.inputs[(row - first_input) as usize];
                if world.0 >= p.0 - 8.0 && world.0 < p.0 + 10.0 && port.wired && self.editable(cx) {
                    return Hit::Input(n.id.clone(), port.clone());
                }
            }
            let first_output = first_input + inputs;
            if row >= first_output && row < first_output + outs.len() as f64 {
                let port = outs[(row - first_output) as usize];
                let w = geo.width_of(n);
                if world.0 >= p.0 + w - 10.0 && world.0 < p.0 + w + 8.0 && self.editable(cx) {
                    return Hit::Output(n.id.clone(), port.clone());
                }
            }
            if r.contains(world) {
                if Geometry::foldable(n) && row == first_output + outs.len() as f64 {
                    return Hit::Fold(n.id.clone());
                }
                card_hit = Some(Hit::Card(n.id.clone()));
                break;
            }
        }
        for w in &self.snap.wires {
            for (i, p) in w.via.iter().enumerate() {
                let v = geo.via_point(w, i, *p);
                if (world.0 - v.0).abs() * z <= 7.0 && (world.1 - v.1).abs() * z <= 7.0 {
                    return Hit::Reroute(w.clone(), i);
                }
            }
        }
        if let Some(h) = card_hit {
            return h;
        }
        for i in (0..self.snap.frames.len()).rev() {
            let Some(r) = geo.frame_rect(i) else {
                continue;
            };
            if self.editable(cx) {
                let near = |a: f64, b: f64| (a - b).abs() * z <= 4.0;
                let inside_x = world.0 >= r.x - 4.0 / z && world.0 <= r.x + r.width + 4.0 / z;
                let inside_y = world.1 >= r.y - 4.0 / z && world.1 <= r.y + r.height + 4.0 / z;
                let corner = world.0 >= r.x + r.width - 8.0 / z
                    && world.0 <= r.x + r.width + 4.0 / z
                    && world.1 >= r.y + r.height - 8.0 / z
                    && world.1 <= r.y + r.height + 4.0 / z;
                let edges = if corner {
                    Some(FrameEdges {
                        left: false,
                        right: true,
                        top: false,
                        bottom: true,
                    })
                } else if inside_y && near(world.0, r.x) {
                    Some(FrameEdges {
                        left: true,
                        right: false,
                        top: false,
                        bottom: false,
                    })
                } else if inside_y && near(world.0, r.x + r.width) {
                    Some(FrameEdges {
                        left: false,
                        right: true,
                        top: false,
                        bottom: false,
                    })
                } else if inside_x && near(world.1, r.y) {
                    Some(FrameEdges {
                        left: false,
                        right: false,
                        top: true,
                        bottom: false,
                    })
                } else if inside_x && near(world.1, r.y + r.height) {
                    Some(FrameEdges {
                        left: false,
                        right: false,
                        top: false,
                        bottom: true,
                    })
                } else {
                    None
                };
                if let Some(e) = edges {
                    return Hit::FrameEdge(i, e);
                }
            }
            if r.contains(world) && world.1 < r.y + crate::geometry::FRAME_TITLE_HEIGHT {
                return Hit::FrameTitle(i);
            }
        }
        Hit::Background
    }

    fn cursor_for(&self, cx: &App) -> CursorStyle {
        match &self.gesture {
            Gesture::Background { panning: true, .. } => return CursorStyle::ClosedHand,
            Gesture::Wire => return CursorStyle::Crosshair,
            _ => {}
        }
        if self.space_held {
            return CursorStyle::OpenHand;
        }
        let Some(at) = self.pointer else {
            return CursorStyle::Arrow;
        };
        let editable = self.editable(cx);
        match self.hit(at, cx) {
            Hit::InsertButton | Hit::Minimap | Hit::Fold(_) => CursorStyle::PointingHand,
            Hit::Input(..) | Hit::Output(..) => CursorStyle::Crosshair,
            Hit::Reroute(..) | Hit::FrameTitle(_) if editable => CursorStyle::ClosedHand,
            Hit::FrameEdge(_, e) => {
                if e.right && e.bottom {
                    CursorStyle::ResizeUpLeftDownRight
                } else if e.left || e.right {
                    CursorStyle::ResizeLeftRight
                } else {
                    CursorStyle::ResizeUpDown
                }
            }
            _ => CursorStyle::Arrow,
        }
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self.local(ev.position);
        self.close_overlays();
        if ev.button == MouseButton::Right {
            self.right_click(at, window, cx);
            return;
        }
        if ev.button == MouseButton::Middle {
            self.gesture = Gesture::Background {
                start: at,
                last: at,
                panning: true,
                moved: false,
            };
            cx.notify();
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
        if self.space_held {
            self.gesture = Gesture::Background {
                start: at,
                last: at,
                panning: true,
                moved: false,
            };
            cx.notify();
            return;
        }
        let double = ev.click_count >= 2;
        let mods = ev.modifiers;
        match self.hit(at, cx) {
            Hit::InsertButton => {
                if let Some(w) = self.insert_button_wire(cx)
                    && let Some(m) = self.wire_middle_screen(&w)
                {
                    self.open_insert(&w, Some((m.0, m.1 + 22.0)), cx);
                }
            }
            Hit::Minimap => {
                self.gesture = Gesture::Minimap;
                self.minimap_pan_to(at);
            }
            Hit::Reroute(w, i) => {
                if double {
                    return;
                }
                self.select_reroute(&w, i, cx);
                self.gesture = Gesture::Reroute {
                    to_node: w.to_node.clone(),
                    to_port: w.to_port.clone(),
                    index: i,
                    start: self.to_world(at),
                    dragged: false,
                };
            }
            Hit::Output(node, port) => self.start_wire(&node, &port, at, cx),
            Hit::Input(node, port) => {
                if !self.pick_up_wire(&node, &port.name, at, cx) {
                    self.card_press(&node, at, mods.control || mods.shift, double, cx);
                }
            }
            Hit::Fold(id) => {
                if !self.unfolded.remove(&id) {
                    self.unfolded.insert(id);
                }
            }
            Hit::Card(id) => self.card_press(&id, at, mods.control || mods.shift, double, cx),
            Hit::FrameEdge(index, edges) => {
                self.select_frame(index, cx);
                if let Some(base) = self.geo().frame_rect(index) {
                    self.gesture = Gesture::FrameEdge {
                        index,
                        edges,
                        start: self.to_world(at),
                        base,
                    };
                }
            }
            Hit::FrameTitle(index) => {
                if double {
                    if self.editable(cx) {
                        self.start_frame_rename(index, cx);
                    }
                    return;
                }
                self.select_frame(index, cx);
                self.gesture = Gesture::Frame {
                    index,
                    start: self.to_world(at),
                    dragged: false,
                };
            }
            Hit::Background => {
                if double {
                    if !self.editable(cx) {
                        return;
                    }
                    let world = self.to_world(at);
                    if let Some(hit) = self.geo().wire_hit(world, "", None, self.zoom) {
                        let (n, p) = (hit.wire.to_node.clone(), hit.wire.to_port.clone());
                        self.edit(cx, |c, s| {
                            c.add_reroute(&n, &p, hit.segment, world.0.round(), world.1.round(), s)
                        });
                    } else {
                        self.open_add(Some(at), "", cx);
                    }
                    return;
                }
                self.gesture = Gesture::Background {
                    start: at,
                    last: at,
                    panning: false,
                    moved: false,
                };
            }
        }
        cx.notify();
    }

    fn card_press(&mut self, id: &str, at: Pt, adding: bool, double: bool, cx: &mut Context<Self>) {
        if double {
            if self.snap.nodes.iter().any(|n| n.id == id && n.group) {
                let id = id.to_owned();
                self.effects.update(cx, |e, cx| {
                    e.controller_mut(cx).enter_group(&id);
                    e.request(NodeEffectsEvent::Changed, cx);
                });
            }
            return;
        }
        let chosen = self.snap.selection.iter().any(|x| x == id);
        let narrow = chosen && !adding && self.snap.selection.len() > 1;
        if !chosen || adding {
            self.select(id, adding, cx);
        }
        self.gesture = Gesture::Node {
            id: id.to_owned(),
            start: at,
            narrow,
            dragged: false,
            moving: Vec::new(),
            by: (0.0, 0.0),
        };
    }

    fn right_click(&mut self, at: Pt, window: &mut Window, cx: &mut Context<Self>) {
        match self.hit(at, cx) {
            Hit::Card(id) | Hit::Fold(id) => {
                if let Some((port, input)) = self.port_row_at(&id, self.to_world(at)) {
                    self.open_port_menu(&id, &port, input, at, window, cx);
                    return;
                }
                if !self.snap.selection.contains(&id) {
                    self.select(&id, false, cx);
                }
                self.open_menu(
                    MenuContext::Nodes(self.snap.selection.clone()),
                    at,
                    window,
                    cx,
                );
            }
            Hit::Input(node, port) => self.open_port_menu(&node, &port, true, at, window, cx),
            Hit::Output(node, port) => self.open_port_menu(&node, &port, false, at, window, cx),
            Hit::Reroute(w, _) => {
                self.select_wire(Some(w.clone()), cx);
                self.open_menu(MenuContext::Wire(w), at, window, cx);
            }
            Hit::FrameTitle(i) => {
                self.select_frame(i, cx);
                self.open_menu(MenuContext::Frame(i), at, window, cx);
            }
            _ => match self.geo().wire_at(self.to_world(at), "", self.zoom) {
                Some(w) => {
                    self.select_wire(Some(w.clone()), cx);
                    self.open_menu(MenuContext::Wire(w), at, window, cx);
                }
                None => self.open_menu(MenuContext::Canvas, at, window, cx),
            },
        }
    }

    fn port_row_at(&self, node: &str, world: Pt) -> Option<(CanvasPortItem, bool)> {
        let geo = self.geo();
        let n = self
            .snap
            .nodes
            .iter()
            .find(|n| n.id == node && !n.collapsed)?;
        let top = geo.position(n).1 + HEADER_HEIGHT;
        let fields = n.fields.len() + Geometry::lua_rows(n);
        let row = ((world.1 - top) / ROW_HEIGHT).floor() - fields as f64;
        if row < 0.0 {
            return None;
        }
        let row = row as usize;
        if let Some(input) = n.inputs.get(row) {
            return Some((input.clone(), true));
        }
        let output = geo
            .shown_outputs(n)
            .get(row - n.inputs.len())
            .map(|port| (*port).clone())?;
        Some((output, false))
    }

    fn open_port_menu(
        &mut self,
        node: &str,
        port: &CanvasPortItem,
        input: bool,
        at: Pt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let info = PortInfo {
            node: node.to_owned(),
            name: port.name.clone(),
            port_type: port.port_type.clone(),
            type_title_id: port.type_title_id,
            input,
            wired: port.wired,
            changed: input && port.changed,
            fallback: if input {
                port.fallback.clone()
            } else {
                String::new()
            },
            has_field: input && port.has_field,
            shown: input && port.shown,
        };
        self.open_menu(MenuContext::Port(info), at, window, cx);
    }

    fn mouse_move(&mut self, position: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let at = self.local(position);
        let (vw, vh) = self.viewport();
        let inside = at.0 >= 0.0 && at.1 >= 0.0 && at.0 < vw && at.1 < vh;
        self.pointer = inside.then_some(at);
        let z = self.zoom;
        match self.gesture.clone() {
            Gesture::None => {
                if inside && !pressed {
                    let hovered = if self.minimap_rect().is_some_and(|r| r.contains(at)) {
                        None
                    } else {
                        self.geo().wire_at(self.to_world(at), "", z)
                    };
                    let keep = self.insert_button_wire(cx).is_some_and(|w| {
                        self.wire_middle_screen(&w).is_some_and(|m| {
                            (at.0 - m.0).abs() <= 11.0 && (at.1 - m.1).abs() <= 11.0
                        })
                    });
                    if !keep && hovered != self.hovered_wire {
                        self.hovered_wire = hovered;
                    }
                }
            }
            Gesture::Background {
                start,
                last,
                panning,
                moved,
            } => {
                let moved = moved || (at.0 - start.0).abs() + (at.1 - start.1).abs() > 4.0;
                if panning {
                    self.pan = (self.pan.0 + at.0 - last.0, self.pan.1 + at.1 - last.1);
                } else if moved {
                    self.selection_box = Some((start, at));
                }
                self.gesture = Gesture::Background {
                    start,
                    last: at,
                    panning,
                    moved,
                };
            }
            Gesture::Node {
                id,
                start,
                narrow,
                dragged,
                ..
            } => {
                if !self.editable(cx) {
                    return;
                }
                let dragged = dragged || (at.0 - start.0).abs().max((at.1 - start.1).abs()) > 4.0;
                if !dragged {
                    return;
                }
                let chosen = self.snap.selection.contains(&id);
                let moving = if chosen {
                    self.snap.selection.clone()
                } else {
                    vec![id.clone()]
                };
                let many = self.snap.selection.len() > 1;
                let by = ((at.0 - start.0) / z, (at.1 - start.1) / z);
                self.gesture = Gesture::Node {
                    id: id.clone(),
                    start,
                    narrow,
                    dragged,
                    moving,
                    by,
                };
                self.landing_wire = if chosen && !many {
                    self.landing(&id, cx)
                } else {
                    None
                };
            }
            Gesture::Frame {
                index,
                start,
                dragged,
            } => {
                if !self.editable(cx) {
                    return;
                }
                let p = self.to_world(at);
                let (dx, dy) = ((p.0 - start.0).round(), (p.1 - start.1).round());
                if !dragged && dx.abs() + dy.abs() < 4.0 {
                    return;
                }
                let ids = self
                    .frame_drag
                    .as_ref()
                    .map(|d| d.ids.clone())
                    .unwrap_or_else(|| self.effects.read(cx).controller().nodes_in_frame(index));
                self.frame_drag = Some(FrameDrag { index, dx, dy, ids });
                self.gesture = Gesture::Frame {
                    index,
                    start,
                    dragged: true,
                };
            }
            Gesture::FrameEdge {
                index,
                edges,
                start,
                base,
            } => {
                let p = self.to_world(at);
                self.frame_shape = Some((
                    index,
                    reshaped(
                        base,
                        edges,
                        (p.0 - start.0).round(),
                        (p.1 - start.1).round(),
                    ),
                ));
            }
            Gesture::Reroute {
                to_node,
                to_port,
                index,
                start,
                dragged,
            } => {
                if !self.editable(cx) {
                    return;
                }
                let p = self.to_world(at);
                if !dragged && (p.0 - start.0).abs() + (p.1 - start.1).abs() < 4.0 {
                    return;
                }
                self.reroute_drag = Some(RerouteDrag {
                    to_node: to_node.clone(),
                    to_port: to_port.clone(),
                    index,
                    x: p.0.round(),
                    y: p.1.round(),
                });
                self.gesture = Gesture::Reroute {
                    to_node,
                    to_port,
                    index,
                    start,
                    dragged: true,
                };
            }
            Gesture::Wire => self.drag_wire(at, cx),
            Gesture::Minimap => self.minimap_pan_to(at),
        }
        cx.notify();
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let at = self.local(ev.position);
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        match gesture {
            Gesture::Background { moved, .. } => {
                let b = self.selection_box.take();
                if let Some((from, to)) = b {
                    let ids = self.geo().touched(self.to_world(from), self.to_world(to));
                    self.select_box(ids, ev.modifiers.control, ev.modifiers.shift, cx);
                } else if !moved && ev.button == MouseButton::Left {
                    match self.geo().wire_at(self.to_world(at), "", self.zoom) {
                        Some(w) => self.select_wire(Some(w), cx),
                        None if !(ev.modifiers.control || ev.modifiers.shift) => {
                            self.select_wire(None, cx);
                            self.select("", false, cx);
                            self.selected_frame = None;
                            self.selected_reroute = None;
                        }
                        None => {}
                    }
                }
            }
            Gesture::Node {
                id,
                narrow,
                dragged,
                moving,
                by,
                ..
            } => {
                let onto = self.landing_wire.take();
                if !dragged {
                    if narrow {
                        self.select(&id, false, cx);
                    }
                } else {
                    let node = self.snap.nodes.iter().find(|n| n.id == id).cloned();
                    if let Some(node) = node {
                        let dx = (node.x + by.0).round() - node.x;
                        let dy = (node.y + by.1).round() - node.y;
                        self.edit(cx, |c, s| {
                            c.move_nodes(&moving, dx, dy, s);
                            if let Some(w) = &onto {
                                c.put_node_on_wire(
                                    &id,
                                    &w.from_node,
                                    &w.from_port,
                                    &w.to_node,
                                    &w.to_port,
                                    s,
                                );
                            }
                        });
                    }
                }
            }
            Gesture::Frame { dragged, .. } => {
                let d = self.frame_drag.take();
                if let (Some(d), true) = (d, dragged) {
                    self.edit(cx, |c, s| c.move_frame(d.index, d.dx, d.dy, s));
                }
            }
            Gesture::FrameEdge { .. } => {
                if let Some((i, r)) = self.frame_shape.take() {
                    self.edit(cx, |c, s| {
                        c.reshape_frame(i, r.x, r.y, r.width, r.height, s)
                    });
                }
            }
            Gesture::Reroute { dragged, .. } => {
                let d = self.reroute_drag.take();
                if let (Some(d), true) = (d, dragged) {
                    self.edit(cx, |c, s| {
                        c.move_reroute(&d.to_node, &d.to_port, d.index, d.x, d.y, s)
                    });
                }
            }
            Gesture::Wire => self.drop_wire(at, cx),
            Gesture::Minimap | Gesture::None => {}
        }
        cx.notify();
    }

    fn scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let at = self.local(ev.position);
        let angle = match ev.delta {
            ScrollDelta::Lines(l) => f64::from(l.y) * ROTATION_PER_LINE,
            ScrollDelta::Pixels(p) => f64::from(p.y),
        };
        self.zoom_at(at, self.zoom * 1.0015f64.powf(angle));
        cx.notify();
    }

    fn close_overlays(&mut self) {
        self.renaming = None;
        self.renaming_frame = None;
        self.menu = None;
        self.connect = None;
        self.add = None;
        self.empty_menu = None;
    }

    fn typing_on_card(&self, window: &Window, cx: &App) -> bool {
        self.card_inputs
            .values()
            .any(|input| input.read(cx).typing(window, cx))
    }

    fn prepare_card_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.zoom as f32;
        let effects = self.effects.read(cx);
        let rows: Vec<(CardInputId, FormFieldRow, f64)> = match effects.document(cx) {
            Some(doc) => {
                let geo = self.geo();
                let edited = self.snap.nodes.iter().flat_map(|n| {
                    let width = geo.card_rect(n).width;
                    n.inputs
                        .iter()
                        .filter(|i| i.shown && !i.wired)
                        .map(move |i| (n, i, width))
                });
                edited
                    .filter_map(|(n, i, card)| {
                        let field = effects.controller().card_field(&n.id, &i.name, doc)?;
                        let name = self.measure(window, cx, &i.name, TypeRole::BODY, false);
                        Some(((n.id.clone(), i.name.clone()), field, card - 26.0 - name))
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        let focused = self
            .card_inputs
            .values()
            .any(|input| input.focus_handle(cx).contains_focused(window, cx))
            .then(|| window.focused(cx))
            .flatten();
        self.card_inputs
            .retain(|id, _| rows.iter().any(|(row, _, _)| row == id));
        for (id, field, width) in rows {
            let input = self.card_inputs.entry(id.clone()).or_insert_with(|| {
                cx.new(|cx| NodeInspectorView::on_card(id.0, field.clone(), window, cx))
            });
            input.update(cx, |input, _| input.set_card(field, zoom, width as f32));
        }
        let still = self
            .card_inputs
            .values()
            .any(|input| input.focus_handle(cx).contains_focused(window, cx));
        if let Some(left) = focused.filter(|_| !still) {
            focus_after_frame(&self.focus, left, window, cx);
        }
    }

    fn typing_in(&self) -> Option<CanvasField> {
        if let Some((node, _)) = &self.renaming {
            Some(CanvasField::Node(node.clone()))
        } else if let Some((frame, _)) = &self.renaming_frame {
            Some(CanvasField::Frame(*frame))
        } else if self.connect.is_some() {
            Some(CanvasField::Connect)
        } else {
            self.add.is_some().then_some(CanvasField::Add)
        }
    }

    fn prepare_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = self.typing_in().map(|field| {
            let (text, placeholder) = match &field {
                CanvasField::Node(_) => (self.renaming.as_ref().map(|r| r.1.clone()), None),
                CanvasField::Frame(_) => (self.renaming_frame.as_ref().map(|r| r.1.clone()), None),
                CanvasField::Connect => self
                    .connect
                    .as_ref()
                    .map(|c| (c.search.clone(), c.search_placeholder(cx)))
                    .unzip(),
                CanvasField::Add => self
                    .add
                    .as_ref()
                    .map(|a| (a.search.clone(), a.search_placeholder(cx)))
                    .unzip(),
            };
            let renames = matches!(field, CanvasField::Node(_) | CanvasField::Frame(_));
            self.fields.opened(
                &field,
                FieldText {
                    text: text.unwrap_or_default(),
                    placeholder: placeholder.unwrap_or_default(),
                    scrub: None,
                },
                renames,
                Self::field_event,
                window,
                cx,
            )
        });
        self.rename_menu = self
            .typing
            .as_ref()
            .filter(|_| self.renaming.is_some())
            .map(|field| TextMenu::new(field, window, cx));
        self.fields.drop_undrawn(&self.focus, window, cx);
    }

    /// A frame's rename field, or the open popup's search.
    pub(crate) fn typing_field(&self, cx: &mut Context<Self>) -> Option<Div> {
        let field = TextField::new("node-canvas-field", self.typing.as_ref()?);
        let field = match (&self.connect, &self.add) {
            (Some(connect), _) => field.aria_label(connect.search_placeholder(cx)),
            (None, Some(add)) => field.aria_label(add.search_placeholder(cx)),
            (None, None) => field
                .aria_label(tr(cx, "node-effects-frame-title"))
                .font(UiFont::current(cx).family, 12.0),
        };
        Some(with_field_keys(field, Self::field_key, cx))
    }

    fn field_event(
        &mut self,
        field: &CanvasField,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (field, event) {
            (_, InputEvent::Change) => {}
            (CanvasField::Node(_), InputEvent::Blur) => {
                self.renaming = None;
                cx.notify();
                return;
            }
            (CanvasField::Frame(_), InputEvent::Blur) => {
                self.renaming_frame = None;
                cx.notify();
                return;
            }
            _ => return,
        }
        let Some(text) = self.fields.text(field, cx) else {
            return;
        };
        match field {
            CanvasField::Node(_) => {
                if let Some(renaming) = self.renaming.as_mut() {
                    renaming.1 = text;
                }
            }
            CanvasField::Frame(_) => {
                if let Some(renaming) = self.renaming_frame.as_mut() {
                    renaming.1 = text;
                }
            }
            CanvasField::Connect => graph_menus::search_connect(self, text, cx),
            CanvasField::Add => {
                if let Some(add) = self.add.as_mut() {
                    add.search_for(text, &self.effects, cx);
                }
            }
        }
        cx.notify();
    }

    fn field_key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) -> bool {
        match (self.typing_in(), key) {
            (Some(CanvasField::Node(_)), FieldKey::Accept { .. }) => self.finish_rename(cx),
            (Some(CanvasField::Node(_)), FieldKey::Cancel) => self.renaming = None,
            (Some(CanvasField::Frame(_)), FieldKey::Accept { .. }) => self.finish_frame_rename(cx),
            (Some(CanvasField::Frame(_)), FieldKey::Cancel) => self.renaming_frame = None,
            (Some(CanvasField::Connect), key) => graph_menus::connect_key(self, key, cx),
            (Some(CanvasField::Add), key) => {
                let action = self.add.as_mut().map_or(AddPopupAction::None, |add| {
                    add.field_key(key, &self.effects, cx)
                });
                self.run_add_action(action, cx);
            }
            _ => return false,
        }
        true
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.typing_in().is_some() || self.typing_on_card(window, cx) {
            if self.run_global_key(ks, true, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if let Some(m) = self.menu.as_mut() {
            match m.handle_key(ks, program_direction(cx)) {
                MenuKey::Close => self.menu = None,
                MenuKey::Pick(id) => {
                    self.menu = None;
                    graph_menus::pick(self, &id, window, cx);
                }
                MenuKey::Handled => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let m = ks.modifiers;
        let plain = !m.control && !m.alt && !m.shift && !m.platform;
        let symbol = self.action(ks, cx);
        let graph_key = symbol.is_some();
        if ks.key == "space" && plain {
            self.space_held = true;
            self.watch_blur(window, cx);
        } else if symbol.as_deref() == Some("NODE_GRAPH_COMPARE_SOURCE") {
            if self.effects.read(cx).controller().video_preview() {
                if !ev.is_held {
                    self.compare_held = Some(HeldKey::new(ks, window));
                    self.watch_blur(window, cx);
                }
                let repeat = ev.is_held;
                self.effects.update(cx, |e, cx| {
                    e.controller_mut(cx).compare_key_pressed(repeat);
                    e.request(NodeEffectsEvent::Changed, cx);
                });
            } else {
                return;
            }
        } else if let Some(symbol) = symbol.filter(|s| self.claims(s, cx)) {
            if !self.run_hotkey(&symbol, window, cx) {
                return;
            }
        } else if ks.key == "escape" && self.pending.is_some() {
            self.pending = None;
            self.target = None;
            self.gesture = Gesture::None;
        } else if ks.key == "escape" && self.selected_wire.is_some() {
            self.select_wire(None, cx);
        } else if !graph_key && self.run_global_key(ks, false, window, cx) {
        } else if (ks.key == "menu" || (ks.key == "f10" && m.shift)) && !m.control {
            self.open_menu_from_keys(window, cx);
        } else if !m.control
            && !m.alt
            && self.effects.read(cx).controller().has_graph()
            && self.editable(cx)
            && let Some(ch) = ks.key_char.as_deref()
            && ch.chars().count() == 1
            && !ch.trim().is_empty()
        {
            self.open_add(None, ch, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn key_up(&mut self, ev: &KeyUpEvent, window: &Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.key == "space" {
            self.space_held = false;
            cx.notify();
            return;
        }
        if let Some(held) = &self.compare_held
            && (held.ends_with(ks, window)
                || self.action(ks, cx).as_deref() == Some("NODE_GRAPH_COMPARE_SOURCE"))
        {
            self.compare_held = None;
            self.effects.update(cx, |e, cx| {
                e.controller_mut(cx).compare_key_released(false);
                e.request(NodeEffectsEvent::Changed, cx);
            });
        }
    }

    fn watch_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._held_blur = Some(after_blur(&self.focus, window, cx, Self::keyboard_left));
    }

    fn keyboard_left(&mut self, cx: &mut Context<Self>) {
        self.space_held = false;
        if self.compare_held.take().is_some() {
            self.effects.update(cx, |e, cx| {
                e.controller_mut(cx).cancel_compare_hold();
                e.request(NodeEffectsEvent::Changed, cx);
            });
        }
        cx.notify();
    }

    fn run_add_action(&mut self, action: AddPopupAction, cx: &mut Context<Self>) {
        match action {
            AddPopupAction::None => {}
            AddPopupAction::Close => self.add = None,
            AddPopupAction::Node {
                node_type,
                keep_open,
            } => {
                self.add_at(&node_type, cx);
                self.after_add(keep_open, cx);
            }
            AddPopupAction::Snippet {
                tier,
                name,
                keep_open,
            } => {
                self.add_snippet_at(&tier, &name, cx);
                self.after_add(keep_open, cx);
            }
        }
    }

    fn after_add(&mut self, keep_open: bool, cx: &mut Context<Self>) {
        let viewport = self.viewport();
        let effects = self.effects.clone();
        match self.add.as_mut() {
            Some(add) if keep_open && add.into.is_none() => add.restart(viewport, &effects, cx),
            _ => self.add = None,
        }
    }

    fn empty_menu_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.empty_menu.as_mut() else {
            return;
        };
        match m.handle_key(&ev.keystroke, program_direction(cx)) {
            MenuKey::Close => self.empty_menu = None,
            MenuKey::Pick(id) => {
                self.empty_menu = None;
                graph_menus::pick_graph_source(&self.effects, &id, cx);
            }
            MenuKey::Handled => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn open_empty_menu(&mut self, library: bool, cx: &mut Context<Self>) {
        let button = if library {
            &self.library_button
        } else {
            &self.preset_button
        };
        let at = button.get().bottom_left();
        let c = self.effects.read(cx).controller();
        let entries = if library {
            graph_menus::library_entries(c, false, cx)
        } else {
            graph_menus::preset_entries(cx)
        };
        self.empty_menu = Some(Menu::new(
            if library { "library" } else { "preset" },
            entries,
            at,
        ));
        cx.notify();
    }
}

const CARD_ID: TypeRole = TypeRole::CAPTION;

fn role_px(role: TypeRole, cx: &App) -> Pixels {
    UiFont::current(cx).role_size(role)
}

impl NodeGraphView {
    fn measure(&self, window: &Window, cx: &App, text: &str, role: TypeRole, mono: bool) -> f64 {
        if text.is_empty() {
            return 0.0;
        }
        let ui = UiFont::current(cx);
        let size = f32::from(ui.role_size(role));
        let mut font: Font = gpui::font(if mono { ui.mono_family } else { ui.family });
        font.weight = role.weight;
        let run = TextRun {
            len: text.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(size),
            &[run],
            None,
        );
        f64::from(line.width)
    }

    fn fitted_width(&self, n: &CanvasNodeItem, window: &Window, cx: &App) -> f64 {
        let body = |t: &str| self.measure(window, cx, t, TypeRole::BODY, false);
        let mono = |t: &str| self.measure(window, cx, t, TypeRole::BODY, true);
        let title = if n.title.is_empty() {
            &n.node_type
        } else {
            &n.title
        };
        let bypassed = tr(cx, "node-effects-bypassed");
        let mut need = 16.0
            + if n.problem { 20.0 } else { 0.0 }
            + self.measure(window, cx, title, TypeRole::BODY_STRONG, false)
            + 12.0
            + self.measure(window, cx, &n.id, CARD_ID, true)
            + if n.bypass {
                self.measure(window, cx, &bypassed, TypeRole::TINY, false) + 20.0
            } else {
                0.0
            };
        for f in &n.fields {
            need = need.max(16.0 + body(&f.label) + 12.0 + mono(&f.text));
        }
        for i in &n.inputs {
            let extra = if i.shown && !i.wired {
                16.0 + 110.0
            } else if !i.constant.is_empty() {
                12.0 + mono(&i.constant)
            } else {
                0.0
            };
            need = need.max(18.0 + body(&i.name) + extra);
        }
        for o in &n.outputs {
            need = need.max(18.0 + body(&o.name));
        }
        ((need / GRID_STEP).ceil() * GRID_STEP).clamp(NODE_WIDTH, WIDEST_NODE)
    }
}

fn pt(p: Pt) -> Point<Pixels> {
    point(px(p.0 as f32), px(p.1 as f32))
}

impl NodeGraphView {
    fn header_tools(&self, cx: &mut Context<Self>) -> Vec<HeaderTool> {
        let c = self.effects.read(cx).controller();
        let has_graph = c.has_graph();
        let editable = self.editable(cx);
        let depth = c.path().len();
        let mut crumbs = Vec::new();
        if depth > 0 {
            crumbs.push(c.name());
            crumbs.extend(c.path().iter().cloned());
        }
        let view = cx.weak_entity();
        let does = |act: fn(&mut Self, &mut Context<Self>)| {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, act);
            }
        };
        let add = {
            let view = view.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    this.run_hotkey("NODE_GRAPH_ADD_NODE", window, cx);
                });
            }
        };
        let mut tools: Vec<HeaderTool> = crumbs
            .into_iter()
            .enumerate()
            .map(|(level, name)| {
                let effects = self.effects.downgrade();
                HeaderTool::new(format!("{CRUMB}{level}"), name, move |_, cx| {
                    let _ = effects.update(cx, |e, cx| {
                        while e.controller().path().len() > level {
                            e.controller_mut(cx).leave_group();
                        }
                        e.request(NodeEffectsEvent::Changed, cx);
                    });
                })
                .enabled(level < depth)
            })
            .collect();
        tools.push(
            HeaderTool::new(ADD, tr(cx, "node-effects-add-node-cfb3ebda"), add)
                .icon("add")
                .enabled(has_graph && editable),
        );
        if has_graph {
            tools.extend([
                HeaderTool::new(
                    ZOOM_OUT,
                    tr(cx, "node-effects-zoom-out"),
                    does(|this, cx| {
                        this.zoom_by(1.0 / 1.25);
                        cx.notify();
                    }),
                )
                .icon("zoom-out")
                .enabled(self.zoom > MIN_ZOOM),
                HeaderTool::new(
                    ZOOM_100,
                    tr_args(
                        cx,
                        "node-effects-text-b4cc66b3",
                        &[&format!("{}", (self.zoom * 100.0).round())],
                    ),
                    does(|this, cx| {
                        let (w, h) = this.viewport();
                        this.zoom_at((w / 2.0, h / 2.0), 1.0);
                        cx.notify();
                    }),
                ),
                HeaderTool::new(
                    ZOOM_IN,
                    tr(cx, "node-effects-zoom-in"),
                    does(|this, cx| {
                        this.zoom_by(1.25);
                        cx.notify();
                    }),
                )
                .icon("zoom-in")
                .enabled(self.zoom < MAX_ZOOM),
            ]);
        }
        tools.push(
            HeaderTool::new(
                FIT,
                tr(cx, "node-effects-fit-the-graph-in-view"),
                does(|this, cx| {
                    this.fit();
                    cx.notify();
                }),
            )
            .icon("zoom-reset")
            .enabled(has_graph),
        );
        tools
    }

    fn render_header(
        &self,
        tools: &[HeaderTool],
        pal: &Pal,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let count = |one: &str, many: &str, count: usize| {
            if count == 1 {
                tr(cx, one)
            } else {
                tr_count(cx, many, count, &[])
            }
        };
        let counts = format!(
            "{} · {}",
            count(
                "node-effects-1-node",
                "node-effects-nodes-c6df613e",
                self.snap.nodes.len()
            ),
            count(
                "node-effects-1-wire",
                "node-effects-wires",
                self.snap.wires.len()
            ),
        );
        let hover = pal.hover;
        let text_button = |tool: &HeaderTool| {
            div()
                .id(tool.id.clone())
                .h(px(26.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .when(tool.enabled, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(hover))
                })
                .child(label(
                    tool.text.clone(),
                    if tool.enabled { pal.text } else { pal.disabled },
                ))
        };
        let mut row = div()
            .flex()
            .flex_row_for(pal.dir)
            .items_center()
            .gap(px(2.0))
            .h_full();
        for (index, tool) in tools.iter().enumerate() {
            let icon = tool.icon.unwrap_or_default();
            let quiet = |command: &str| {
                let name = tool.text.to_string();
                let tip = with_key(cx, &name, command);
                quiet_tool_button(
                    tool.id.clone(),
                    icon,
                    name,
                    tip,
                    tool.enabled,
                    false,
                    pal,
                    window,
                    cx,
                )
            };
            let button = match tool.id.as_ref() {
                ADD => tool_button(
                    tool.id.clone(),
                    icon,
                    tool.text.to_string(),
                    tool.enabled,
                    self.add.is_some(),
                    pal,
                    window,
                    cx,
                ),
                ZOOM_OUT => {
                    row = row.child(
                        div()
                            .ms_for(pal.dir, px(6.0))
                            .child(label(counts.clone(), pal.muted)),
                    );
                    quiet("NODE_GRAPH_ZOOM_OUT").ms_for(pal.dir, px(6.0))
                }
                ZOOM_100 => {
                    let name = tr(cx, "node-effects-reset-to-100");
                    let tip = with_key(cx, &name, "NODE_GRAPH_ZOOM_100");
                    with_tooltip(
                        text_button(tool)
                            .role(accesskit::Role::Button)
                            .aria_label(name),
                        Some(tip.into()),
                    )
                }
                ZOOM_IN => quiet("NODE_GRAPH_ZOOM_IN"),
                FIT => tab_stop(quiet("NODE_GRAPH_FIT"), pal),
                _ => {
                    if index > 0 {
                        row = row.child(label(pal.dir.chevron_forward(), pal.muted));
                    }
                    text_button(tool)
                }
            };
            let run = Rc::clone(&tool.run);
            row = row.child(button.when(tool.enabled, |d| {
                d.on_click(move |_, window, cx| run(window, cx))
            }));
        }
        row.into_any_element()
    }

    fn render_empty(&self, pal: &Pal, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = self.effects.read(cx).controller();
        let unreadable = c.unreadable().to_owned();
        let about_graphs = match c.applies_itself() {
            true => "node-effects-a-graph-in-a-hss",
            false => "node-effects-a-graph-turns-karaoke-lines",
        };
        let editable = self.editable(cx);
        let library_empty =
            c.library().iter().all(|t| t.graphs.is_empty()) && c.plugin_library().is_empty();
        let mut col = div()
            .w(px(420.0))
            .max_w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(icon("node-editor", 32.0, pal.text, pal.accent, window, cx))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.text)
                    .text_center()
                    .child(SharedString::from(tr(
                        cx,
                        if unreadable.is_empty() {
                            "node-effects-this-file-has-no-node"
                        } else {
                            "node-effects-this-graph-can-t-be"
                        },
                    ))),
            )
            .child(
                div()
                    .text_color(pal.muted)
                    .text_center()
                    .child(SharedString::from(if unreadable.is_empty() {
                        tr(cx, about_graphs)
                    } else {
                        unreadable.clone()
                    })),
            );
        if unreadable.is_empty() {
            let preset_open = self.empty_menu.as_ref().is_some_and(|m| m.key == "preset");
            let library_open = self.empty_menu.as_ref().is_some_and(|m| m.key == "library");
            col = col.child(
                div()
                    .flex()
                    .max_w_full()
                    .flex_row_for(pal.dir)
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.0))
                    .child(
                        primary_button(
                            "node-graph-new",
                            tr(cx, "node-effects-new-graph"),
                            editable,
                            false,
                            pal,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.edit(cx, |c, s| c.new_graph(s));
                            },
                        )),
                    )
                    .child(
                        button(
                            "node-graph-from-preset",
                            tr(cx, "node-effects-from-a-preset"),
                            false,
                            false,
                            editable,
                            pal,
                        )
                        .relative()
                        .child(bounds_probe(Rc::clone(&self.preset_button)))
                        .when(preset_open, |b| b.bg(pal.pressed))
                        .when(editable, |b| {
                            on_press(
                                b,
                                cx.listener(|this, _: &(), _, cx| this.open_empty_menu(false, cx)),
                            )
                        }),
                    )
                    .child(
                        icon_menu_button(
                            "node-graph-from-library",
                            "node-library",
                            tr(cx, "node-effects-from-the-library"),
                            editable && !library_empty,
                            library_open,
                            pal,
                            window,
                            cx,
                        )
                        .relative()
                        .child(bounds_probe(Rc::clone(&self.library_button)))
                        .when(editable && !library_empty, |b| {
                            on_press(
                                b,
                                cx.listener(|this, _: &(), _, cx| this.open_empty_menu(true, cx)),
                            )
                        }),
                    ),
            );
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(24.0))
            .child(col)
            .into_any_element()
    }

    fn render_trust_bar(&self, cx: &App) -> Option<AnyElement> {
        let c = self.effects.read(cx).controller();
        if !(c.has_graph() && c.has_lua() && !c.trusted()) {
            return None;
        }
        let lua = c.lua_nodes();
        let asking = if lua.len() == 1 {
            tr_args(
                cx,
                "node-effects-in-this-graph-lua-code-8ac53922",
                &[&lua[0]],
            )
        } else {
            tr_args(
                cx,
                "node-effects-in-this-graph-lua-code-c723fa3c",
                &[&lua.join("”, “")],
            )
        };
        let (trusting, guiding) = (self.effects.clone(), self.effects.clone());
        Some(
            LuaTrustBar::new(
                "node-effects-trust",
                asking,
                move |_, cx| trusting.update(cx, NodeEffects::trust_document),
                move |_, cx| {
                    guiding.read(cx).controller().open_trust_guide();
                },
            )
            .into_any_element(),
        )
    }

    fn render_applying(&self, pal: &Pal, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.effects.read(cx).controller();
        let p = c.applying()?;
        let text = if p.total == 0 {
            tr(cx, "node-effects-applying-node-effect")
        } else if c.typesetting() {
            tr_count(
                cx,
                "node-effects-applying-node-effect-of-line",
                p.total,
                &[&p.done.to_string()],
            )
        } else {
            tr_count(
                cx,
                "node-effects-applying-node-effect-of-karaoke",
                p.total,
                &[&p.done.to_string()],
            )
        };
        let progress = if p.total > 0 {
            p.done as f32 / p.total as f32
        } else {
            0.0
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(30.0))
                        .ps_for(pal.dir, px(12.0))
                        .pe_for(pal.dir, px(8.0))
                        .flex()
                        .flex_row_for(pal.dir)
                        .text_align_for(pal.dir)
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            label(text, pal.muted)
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis(),
                        )
                        .child(
                            button(
                                "node-applying-stop",
                                tr(cx, "node-effects-stop"),
                                false,
                                true,
                                true,
                                pal,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.effects
                                        .update(cx, |e, cx| e.controller_mut(cx).stop_applying());
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(2.0))
                        .bg(pal.line)
                        .child(div().h_full().w(gpui::relative(progress)).bg(pal.accent)),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_lines)]
    fn render_stage(
        &mut self,
        pal: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let z = self.zoom;
        let zf = z as f32;
        let editable = self.editable(cx);
        let trusted = self.effects.read(cx).controller().trusted();
        let not_trusted = tr(cx, "node-effects-not-trusted");
        let bypassed_text: SharedString = tr(cx, "node-effects-bypassed").into();
        let geo = self.geo();
        let pan = self.pan;
        let to_screen = move |p: Pt| (p.0 * z + pan.0, p.1 * z + pan.1);
        let s = move |v: f64| px((v * z) as f32);

        let mut stage = div()
            .id("node-canvas")
            .relative()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .bg(pal.background)
            .track_focus(&self.focus)
            .cursor(self.cursor_for(cx));

        let stage_cell = Rc::clone(&self.stage);
        let grid_colour = if pal.high_contrast {
            pal.line
        } else {
            alpha(pal.muted, 0.35)
        };
        let wires_to_draw = self.wire_paint_list(pal);
        stage = stage.child(
            canvas(
                move |bounds, _, _| {
                    stage_cell.set(bounds);
                },
                move |bounds, _, window, _| {
                    let step = GRID_STEP * z;
                    if step >= 6.0 {
                        let dot = px(z.round().max(1.0) as f32);
                        let (w, h) = (f64::from(bounds.size.width), f64::from(bounds.size.height));
                        let mut x = ((pan.0 % step) + step) % step;
                        while x < w {
                            let mut y = ((pan.1 % step) + step) % step;
                            while y < h {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        bounds.origin
                                            + point(px(x.round() as f32), px(y.round() as f32)),
                                        size(dot, dot),
                                    ),
                                    grid_colour,
                                ));
                                y += step;
                            }
                            x += step;
                        }
                    }
                    for (stops, colour, width) in &wires_to_draw {
                        for pair in stops.windows(2) {
                            let (a, b) = (to_screen(pair[0]), to_screen(pair[1]));
                            let (ca, cb) = wire_controls(pair[0], pair[1]);
                            let (ca, cb) = (to_screen(ca), to_screen(cb));
                            let mut path = PathBuilder::stroke(px((*width * z) as f32));
                            path.move_to(bounds.origin + pt(a));
                            path.cubic_bezier_to(
                                bounds.origin + pt(b),
                                bounds.origin + pt(ca),
                                bounds.origin + pt(cb),
                            );
                            if let Ok(path) = path.build() {
                                window.paint_path(path, *colour);
                            }
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        );

        for (i, f) in self.snap.frames.iter().enumerate() {
            let Some(r) = geo.frame_rect(i) else {
                continue;
            };
            let (x, y) = to_screen((r.x, r.y));
            let chosen = self.selected_frame == Some(i);
            let mut frame = div()
                .absolute()
                .left(px(x as f32))
                .top(px(y as f32))
                .w(s(r.width))
                .h(s(r.height))
                .rounded(px(6.0 * zf))
                .bg(pal.hover)
                .border_color(if chosen { pal.accent } else { pal.control })
                .border_px(px(if chosen { 2.0 } else { 1.0 } * zf));
            match &self.renaming_frame {
                Some((ri, _)) if *ri == i => {
                    frame = frame.child(
                        div()
                            .absolute()
                            .left(s(4.0))
                            .top(s(2.0))
                            .w(s(r.width.max(128.0) - 8.0))
                            .children(self.typing_field(cx)),
                    );
                }
                _ => {
                    frame = frame.child(
                        div()
                            .absolute()
                            .left(s(8.0))
                            .top(px(0.0))
                            .h(s(crate::geometry::FRAME_TITLE_HEIGHT))
                            .w(s(r.width - 16.0))
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(role_px(TypeRole::BODY, cx) * zf)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(SharedString::from(f.title.clone())),
                    );
                }
            }
            stage = stage.child(frame);
        }

        for w in self.snap.wires.iter().filter(|w| !w.via.is_empty()) {
            for (i, p) in w.via.iter().enumerate() {
                let v = to_screen(geo.via_point(w, i, *p));
                let chosen = self
                    .selected_reroute
                    .as_ref()
                    .is_some_and(|(n, pp, ii)| *n == w.to_node && *pp == w.to_port && *ii == i);
                let d = if chosen { 10.0 } else { 6.0 } * z;
                stage = stage.child(
                    div()
                        .absolute()
                        .left(px((v.0 - d / 2.0) as f32))
                        .top(px((v.1 - d / 2.0) as f32))
                        .size(px(d as f32))
                        .rounded_full()
                        .bg(pal.wire(&w.port_type))
                        .when(chosen, |d| {
                            d.border_px(px(2.0 * zf)).border_color(pal.accent)
                        }),
                );
            }
        }

        let mut order: Vec<&CanvasNodeItem> = self.snap.nodes.iter().collect();
        order.sort_by_key(|n| self.snap.selection.contains(&n.id));
        let refused_rows: HashSet<(String, String)> = match &self.pending {
            Some(p) => {
                let c = self.effects.read(cx).controller();
                self.snap
                    .nodes
                    .iter()
                    .flat_map(|n| n.inputs.iter().map(move |i| (n, i)))
                    .filter(|(n, i)| {
                        !(p.detach_node == n.id && p.detach_port == i.name)
                            && c.wire_problem(&p.from_node, &p.from_port, &n.id, &i.name)
                                .is_some()
                    })
                    .map(|(n, i)| (n.id.clone(), i.name.clone()))
                    .collect()
            }
            None => HashSet::new(),
        };
        for n in order {
            let chosen = self.snap.selection.contains(&n.id);
            let r = geo.card_rect(n);
            let (x, y) = to_screen((r.x, r.y));
            stage = stage.child(self.render_card(
                n,
                chosen,
                (x, y),
                r,
                &geo,
                trusted,
                &not_trusted,
                &bypassed_text,
                &refused_rows,
                pal,
                window,
                cx,
            ));
        }

        if let Some((a, b)) = self.selection_box {
            stage = stage.child(
                div()
                    .absolute()
                    .left(px(a.0.min(b.0) as f32))
                    .top(px(a.1.min(b.1) as f32))
                    .w(px((b.0 - a.0).abs() as f32))
                    .h(px((b.1 - a.1).abs() as f32))
                    .bg(alpha(pal.accent, 0.12))
                    .border_1()
                    .border_color(pal.accent),
            );
        }

        let message = match &self.target {
            Some(t) if !t.problem.is_empty() => t.problem.clone(),
            _ => self.refusal.clone(),
        };
        if !message.is_empty() {
            let (vw, vh) = self.viewport();
            let at = self
                .pending
                .as_ref()
                .map_or((vw / 2.0, vh - 40.0), |p| p.at);
            let width =
                320.0f64.min(self.measure(window, cx, &message, TypeRole::BODY, false) + 16.0);
            stage = stage.child(
                div()
                    .absolute()
                    .left(px((vw - width - 8.0).min((at.0 + 14.0).max(8.0)) as f32))
                    .top(px((vh - 40.0).min((at.1 + 14.0).max(8.0)) as f32))
                    .w(px(width as f32))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(3.0))
                    .bg(pal.panel)
                    .border_1()
                    .border_color(pal.danger)
                    .text_color(pal.text)
                    .child(SharedString::from(message)),
            );
        }

        if let Some(w) = self.insert_button_wire(cx)
            && let Some(m) = self.wire_middle_screen(&w)
        {
            stage = stage.child(
                div()
                    .absolute()
                    .left(px((m.0 - 11.0) as f32))
                    .top(px((m.1 - 11.0) as f32))
                    .size(px(22.0))
                    .rounded_full()
                    .bg(pal.raised)
                    .border_1()
                    .border_color(pal.control)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("add", 16.0, pal.text, pal.accent, window, cx)),
            );
        }

        let c = self.effects.read(cx).controller();
        if c.has_graph() && c.has_lua() && !c.trusted() {
            stage = stage.child(div().absolute().size_full().bg(alpha(pal.background, 0.5)));
        }

        if let Some(r) = self.minimap_rect()
            && c.has_graph()
        {
            stage = stage.child(self.render_minimap(r, pal));
        }

        let _ = editable;
        stage
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.scroll(ev, cx)))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, ev: &KeyUpEvent, window, cx| this.key_up(ev, window, cx)))
            .into_any_element()
    }

    fn wire_paint_list(&self, pal: &Pal) -> Vec<(Vec<Pt>, gpui::Hsla, f64)> {
        let geo = self.geo();
        let chosen = &self.snap.selection;
        let mut out = Vec::new();
        for w in &self.snap.wires {
            if let Some(p) = &self.pending
                && p.detach_node == w.to_node
                && p.detach_port == w.to_port
            {
                continue;
            }
            let Some(stops) = geo.wire_stops(w) else {
                continue;
            };
            let thick = chosen.contains(&w.from_node) || chosen.contains(&w.to_node);
            let marked = self.selected_wire.as_ref().is_some_and(|x| same_wire(x, w))
                || self.landing_wire.as_ref().is_some_and(|x| same_wire(x, w));
            let hovered = self.hovered_wire.as_ref().is_some_and(|x| same_wire(x, w));
            let width = if thick || marked || hovered { 2.4 } else { 1.6 };
            let colour = if marked || thick {
                pal.accent
            } else {
                pal.wire(&w.port_type)
            };
            out.push((stops, hsla(colour), width));
        }
        if let Some(p) = &self.pending
            && let Some(n) = geo.node(&p.from_node)
        {
            let refused = self.target.as_ref().is_some_and(|t| !t.problem.is_empty());
            let colour = if refused {
                pal.danger
            } else {
                pal.wire(&p.port_type)
            };
            out.push((
                vec![geo.output_point(n, &p.from_port), p.world],
                hsla(colour),
                2.0,
            ));
        }
        out
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn render_card(
        &self,
        n: &CanvasNodeItem,
        chosen: bool,
        at: Pt,
        r: Rect,
        geo: &Geometry<'_>,
        trusted: bool,
        not_trusted: &str,
        bypassed_text: &SharedString,
        refused_rows: &HashSet<(String, String)>,
        pal: &Pal,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let z = self.zoom as f32;
        let s = |v: f64| px(v as f32 * z);
        let faded = if n.bypass { 0.5 } else { 1.0 };
        let fade = |c: Rgba| alpha(c, c.a * faded);
        let edge = if !n.known || (n.bypass && !chosen && !n.problem) {
            None
        } else if n.problem {
            Some(match n.problem_severity.as_str() {
                "error" => pal.danger,
                "info" => pal.accent,
                _ => pal.warning,
            })
        } else if chosen {
            Some(pal.accent)
        } else {
            Some(pal.line)
        };
        let wired = n.inputs.iter().filter(|input| input.wired).count();
        let spoken = tr_args(
            cx,
            "node-effects-of-inputs-wired",
            &[
                &n.title,
                &n.id,
                &wired.to_string(),
                &n.inputs.len().to_string(),
            ],
        );
        let mut card = div()
            .id(SharedString::from(format!("node-card-{}", n.id)))
            .role(accesskit::Role::Button)
            .aria_label(spoken)
            .aria_selected(chosen)
            .when(n.problem, |card| {
                card.aria_description(tr(cx, "node-effects-has-a-problem"))
            })
            .absolute()
            .left(px(at.0 as f32))
            .top(px(at.1 as f32))
            .w(s(r.width))
            .h(s(r.height))
            .rounded(s(6.0))
            .bg(fade(pal.panel))
            .text_size(role_px(TypeRole::BODY, cx) * z)
            .text_color(fade(pal.text));
        if let Some(edge) = edge {
            card = card.child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(s(6.0))
                    .border_color(edge)
                    .border_px(px(if chosen || n.problem { 2.0 } else { 1.0 } * z)),
            );
        } else if !n.known {
            card = card.child(
                div()
                    .absolute()
                    .size_full()
                    .border_dashed()
                    .border_color(pal.danger)
                    .border_px(px(2.0 * z)),
            );
        } else {
            card = card.child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(s(6.0))
                    .border_dashed()
                    .border_color(pal.muted)
                    .border_px(px(z)),
            );
        }

        let title_text = if n.title.is_empty() {
            &n.node_type
        } else {
            &n.title
        };
        let renaming = self.renaming.as_ref().filter(|(id, _)| *id == n.id);
        let id_w = (self.measure(window, cx, &n.id, CARD_ID, true)).min((r.width - 16.0) / 2.0);
        let mut title_row = div()
            .absolute()
            .left(s(8.0))
            .top(px(0.0))
            .w(s(r.width - 16.0))
            .h(s(HEADER_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(s(6.0));
        if n.problem {
            let colour = match n.problem_severity.as_str() {
                "error" => pal.danger,
                "info" => pal.accent,
                _ => pal.warning,
            };
            let role = match n.problem_severity.as_str() {
                "error" => "notice-error",
                "info" => "notice-info",
                _ => "notice-warning",
            };
            title_row = title_row.child(icon(role, 14.0 * z, colour, colour, window, cx));
        }
        title_row = title_row.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fade(pal.text))
                .child(SharedString::from(title_text.clone())),
        );
        if n.bypass {
            title_row = title_row.child(
                div()
                    .px(s(5.0))
                    .py(s(1.0))
                    .rounded(s(3.0))
                    .bg(pal.raised)
                    .border_color(pal.line)
                    .border_px(px(z))
                    .text_size(role_px(TypeRole::TINY, cx) * z)
                    .text_color(pal.muted)
                    .whitespace_nowrap()
                    .child(bypassed_text.clone()),
            );
        }
        if renaming.is_none() {
            title_row = title_row.child(
                div()
                    .w(s(id_w))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(UiFont::mono_family(cx))
                    .text_size(role_px(CARD_ID, cx) * z)
                    .text_color(fade(pal.muted))
                    .child(SharedString::from(n.id.clone())),
            );
        }
        card = card.child(title_row);

        if renaming.is_some() {
            let problem = self.rename_problem(cx);
            let mut col = div()
                .absolute()
                .left(px(4.0 * z))
                .top(px(2.0 * z))
                .w(s(r.width - 8.0))
                .flex()
                .flex_col()
                .children(self.typing.as_ref().zip(self.rename_menu.as_ref()).map(
                    |(state, menu)| {
                        let name = tr(cx, "node-effects-node-name");
                        let field = card_rename_field(
                            "node-rename-field",
                            state,
                            name,
                            &problem,
                            menu,
                            pal,
                            cx,
                        );
                        with_field_keys(field, Self::field_key, cx)
                    },
                ));
            if !problem.is_empty() {
                col = col.child(
                    crate::widgets::popup_frame(pal)
                        .p(px(6.0))
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(icon(
                            "notice-warning",
                            14.0,
                            pal.danger,
                            pal.danger,
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(11.0))
                                .text_color(pal.text)
                                .child(SharedString::from(problem)),
                        ),
                );
            }
            card = card.child(col);
        }

        if n.collapsed {
            if let Some(first) = n.inputs.first() {
                card = card.child(port_dot(
                    &first.port_type,
                    false,
                    (0.0, HEADER_HEIGHT / 2.0),
                    z,
                    faded,
                    pal,
                ));
            }
            if let Some(first) = n.outputs.first() {
                card = card.child(port_dot(
                    &first.port_type,
                    false,
                    (r.width, HEADER_HEIGHT / 2.0),
                    z,
                    faded,
                    pal,
                ));
            }
            return card.into_any_element();
        }

        let mut row_y = HEADER_HEIGHT;
        let row = |y: f64| {
            div()
                .absolute()
                .left(px(0.0))
                .top(s(y))
                .w(s(r.width))
                .h(s(ROW_HEIGHT))
                .flex()
                .flex_row()
                .items_center()
        };
        for f in &n.fields {
            card = card.child(
                row(row_y)
                    .px(s(8.0))
                    .gap(s(12.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(s(r.width - 16.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(f.label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_right()
                            .font_family(UiFont::mono_family(cx))
                            .text_color(fade(pal.muted))
                            .child(SharedString::from(f.text.clone())),
                    ),
            );
            row_y += ROW_HEIGHT;
        }
        if n.lua {
            let text = if trusted {
                n.code.lines().next().unwrap_or("").to_owned()
            } else {
                not_trusted.to_owned()
            };
            card = card.child(
                row(row_y).px(s(8.0)).child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_family(UiFont::mono_family(cx))
                        .text_color(fade(if trusted { pal.muted } else { pal.warning }))
                        .child(SharedString::from(text)),
                ),
            );
            row_y += ROW_HEIGHT;
        }
        for i in &n.inputs {
            let refused = refused_rows.contains(&(n.id.clone(), i.name.clone()));
            let row_alpha = if refused { 0.35 } else { 1.0 };
            let colour = |c: Rgba| alpha(c, c.a * faded * row_alpha);
            let editor = self.card_inputs.get(&(n.id.clone(), i.name.clone()));
            let gap = if editor.is_some() { 8.0 } else { 12.0 };
            let mut el = row(row_y).pl(s(10.0)).pr(s(8.0)).gap(s(gap)).child(
                div()
                    .flex_shrink_0()
                    .max_w(s(r.width - 18.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(colour(pal.text))
                    .child(SharedString::from(i.name.clone())),
            );
            if let Some(editor) = editor {
                let input = editor.read(cx);
                let refusal = input.card_refusal().map(SharedString::from);
                let (typing, hovering) = match refusal {
                    Some(refusal) if input.typing(window, cx) => (Some(refusal), None),
                    refusal => (None, refusal),
                };
                let field = div()
                    .id(SharedString::from(format!("card-{}-{}", n.id, i.name)))
                    .flex_1()
                    .min_w_0()
                    .opacity(faded * row_alpha)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(editor.clone())
                    .when_some(typing, |d, refusal| {
                        let tip = tooltip_body(refusal, window, cx);
                        d.child(deferred(
                            anchored()
                                .snap_to_window_with_margin(px(8.0))
                                .child(div().pt(px(4.0)).child(tip)),
                        ))
                    });
                el = el.child(with_tooltip(field, hovering));
            } else if !i.constant.is_empty() {
                el = el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_right()
                        .font_family(UiFont::mono_family(cx))
                        .text_color(colour(pal.muted))
                        .child(SharedString::from(i.constant.clone())),
                );
            }
            card = card.child(el);
            card = card.child(port_dot(
                &i.port_type,
                !i.wired && !i.constant.is_empty(),
                (0.0, row_y + ROW_HEIGHT / 2.0),
                z,
                faded * row_alpha,
                pal,
            ));
            row_y += ROW_HEIGHT;
        }
        let outs = geo.shown_outputs(n);
        for o in &outs {
            card = card.child(
                row(row_y).pl(s(8.0)).pr(s(10.0)).justify_end().child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(o.name.clone())),
                ),
            );
            card = card.child(port_dot(
                &o.port_type,
                false,
                (r.width, row_y + ROW_HEIGHT / 2.0),
                z,
                faded,
                pal,
            ));
            row_y += ROW_HEIGHT;
        }
        if Geometry::foldable(n) {
            let hidden = n.outputs.len() - outs.len();
            let text = if hidden == 1 {
                tr(cx, "node-effects-1-more-output")
            } else if hidden > 1 {
                tr_count(cx, "node-effects-more-outputs", hidden, &[])
            } else {
                tr(cx, "node-effects-fewer-outputs")
            };
            card = card.child(
                row(row_y)
                    .id(SharedString::from(format!("node-outputs-{}", n.id)))
                    .role(accesskit::Role::Button)
                    .aria_label(text.clone())
                    .px(s(8.0))
                    .justify_end()
                    .text_color(pal.accent)
                    .child(SharedString::from(text)),
            );
        }
        card.into_any_element()
    }

    fn render_minimap(&self, r: Rect, pal: &Pal) -> AnyElement {
        let (seen, factor, offset) = self.minimap_mapping();
        let geo = self.geo();
        let node_colour = if pal.high_contrast {
            pal.text
        } else {
            alpha(pal.muted, 0.45)
        };
        let mut map = div()
            .absolute()
            .left(px(r.x as f32))
            .top(px(r.y as f32))
            .w(px(180.0))
            .h(px(120.0))
            .bg(alpha(pal.panel, 0.9))
            .border_1()
            .border_color(pal.line)
            .overflow_hidden();
        for n in &self.snap.nodes {
            let c = geo.card_rect(n);
            map = map.child(
                div()
                    .absolute()
                    .left(px((offset.0 + c.x * factor) as f32))
                    .top(px((offset.1 + c.y * factor) as f32))
                    .w(px((c.width * factor).max(2.0) as f32))
                    .h(px((c.height * factor).max(2.0) as f32))
                    .bg(if self.snap.selection.contains(&n.id) {
                        pal.accent
                    } else {
                        node_colour
                    }),
            );
        }
        map = map.child(
            div()
                .absolute()
                .left(px(((offset.0 + seen.x * factor).round() + 0.5) as f32))
                .top(px(((offset.1 + seen.y * factor).round() + 0.5) as f32))
                .w(px(((seen.width * factor).round() - 1.0) as f32))
                .h(px(((seen.height * factor).round() - 1.0) as f32))
                .border_1()
                .border_color(pal.accent),
        );
        map.into_any_element()
    }

    fn render_popups(
        &mut self,
        pal: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(m) = &self.menu {
            out.push(menu_popup(
                m,
                pal,
                window,
                cx,
                |v: &mut Self| &mut v.menu,
                |this, id, window, cx| {
                    graph_menus::pick(this, id, window, cx);
                },
            ));
        }
        if let Some(m) = &self.empty_menu {
            out.push(menu_popup(
                m,
                pal,
                window,
                cx,
                |v: &mut Self| &mut v.empty_menu,
                |this, id, _, cx| {
                    graph_menus::pick_graph_source(&this.effects, id, cx);
                },
            ));
        }
        let viewport = self.viewport();
        let origin = self.stage.get().origin;
        if self.connect.is_some() {
            out.push(graph_menus::render_connect(self, viewport, origin, pal, cx));
        }
        if self.add.is_some() {
            out.push(crate::add_popup_view::render(
                self, viewport, origin, pal, cx,
            ));
        }
        out
    }

    pub(crate) fn add_popup_action(&mut self, action: AddPopupAction, cx: &mut Context<Self>) {
        self.run_add_action(action, cx);
        cx.notify();
    }
}

fn port_dot(
    port_type: &str,
    hollow: bool,
    centre: Pt,
    z: f32,
    opacity: f32,
    pal: &Pal,
) -> AnyElement {
    let colour = pal.port(port_type);
    let units = port_type == "Units";
    let d = if units { 8.0 } else { 10.0 } * z;
    let radius = if units || port_type == "Tags" {
        1.0 * z
    } else {
        d / 2.0
    };
    let fill_colour = if hollow { pal.field } else { colour };
    let border = if hollow { colour } else { darker(colour, 1.25) };
    let bw = if hollow { 2.0 } else { 1.0 } * z;
    let (cx_, cy_) = (centre.0 as f32 * z, centre.1 as f32 * z);
    if units {
        let fill_c = hsla(alpha(fill_colour, fill_colour.a * opacity));
        let edge_c = hsla(alpha(border, border.a * opacity));
        let half = 5.0 * z * std::f32::consts::SQRT_2 * 0.8;
        return canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let c = bounds.origin + point(px(cx_), px(cy_));
                let pts = [
                    point(c.x, c.y - px(half)),
                    point(c.x + px(half), c.y),
                    point(c.x, c.y + px(half)),
                    point(c.x - px(half), c.y),
                ];
                let mut f = PathBuilder::fill();
                f.move_to(pts[0]);
                for p in &pts[1..] {
                    f.line_to(*p);
                }
                f.close();
                if let Ok(path) = f.build() {
                    window.paint_path(path, fill_c);
                }
                let mut e = PathBuilder::stroke(px(bw));
                e.move_to(pts[0]);
                for p in &pts[1..] {
                    e.line_to(*p);
                }
                e.close();
                if let Ok(path) = e.build() {
                    window.paint_path(path, edge_c);
                }
            },
        )
        .absolute()
        .size_full()
        .into_any_element();
    }
    div()
        .absolute()
        .left(px(cx_ - d / 2.0))
        .top(px(cy_ - d / 2.0))
        .size(px(d))
        .rounded(px(radius))
        .bg(alpha(fill_colour, fill_colour.a * opacity))
        .border_px(px(bw))
        .border_color(alpha(border, border.a * opacity))
        .into_any_element()
}

impl Focusable for NodeGraphView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Panel for NodeGraphView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.effects.read(cx).controller();
        SharedString::from(if c.has_graph() {
            tr_args(cx, "node-effects-graph-6df83d14", &[&c.name()])
        } else {
            tr(cx, "node-effects-graph-8163805a")
        })
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let tools = self.header_tools(cx);
        let row = self.render_header(&tools, &Pal::of(cx), window, cx);
        self.header.fit(PANEL_NODE_GRAPH, tools, row, window, cx)
    }
}

impl PanelCommands for NodeGraphView {
    const PANEL: &'static str = PANEL_NODE_GRAPH;
    const COMMANDS: &'static [&'static str] = &[
        "NODE_GRAPH_ADD_NODE",
        "NODE_GRAPH_COPY",
        "NODE_GRAPH_CUT",
        "NODE_GRAPH_PASTE",
        "NODE_GRAPH_DUPLICATE",
        "NODE_GRAPH_SELECT_ALL",
        "NODE_GRAPH_RENAME",
        "NODE_GRAPH_DELETE",
        "NODE_GRAPH_BYPASS",
        "NODE_GRAPH_COLLAPSE",
        "NODE_GRAPH_GROUP",
        "NODE_GRAPH_FRAME",
        "NODE_GRAPH_ENTER_GROUP",
        "NODE_GRAPH_LEAVE_GROUP",
        "NODE_GRAPH_FIT",
        "NODE_GRAPH_FRAME_SELECTION",
        "NODE_GRAPH_ZOOM_100",
        "NODE_GRAPH_ZOOM_IN",
        "NODE_GRAPH_ZOOM_OUT",
        "NODE_GRAPH_SELECT_LEFT",
        "NODE_GRAPH_SELECT_RIGHT",
        "NODE_GRAPH_SELECT_UP",
        "NODE_GRAPH_SELECT_DOWN",
        "NODE_GRAPH_MOVE_LEFT",
        "NODE_GRAPH_MOVE_RIGHT",
        "NODE_GRAPH_MOVE_UP",
        "NODE_GRAPH_MOVE_DOWN",
        "NODE_GRAPH_ABOUT",
        "NODE_GRAPH_COMPARE_SOURCE",
    ];

    fn has_target(window: WindowId, cx: &App) -> bool {
        NodeEffects::in_window(window, cx)
            .is_some_and(|effects| effects.read(cx).controller().has_graph())
    }

    fn can_run(&self, command: &str, cx: &App) -> bool {
        self.claims(command, cx)
    }

    fn run_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_hotkey(command, window, cx)
    }
}

impl BasePanel for NodeGraphView {
    fn panel_name(&self) -> &'static str {
        PANEL_NODE_GRAPH
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.effects
            .update(cx, |e, cx| e.set_graph_panel_shown(active, cx));
    }

    fn on_removed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.effects
            .update(cx, |e, cx| e.set_graph_panel_shown(false, cx));
    }
}

impl Render for NodeGraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        offer_panel_commands(window, cx);
        let pal = Pal::of(cx);
        self.refresh_snapshot(cx);
        let nodes = self.snap.nodes.clone();
        self.widths = nodes
            .iter()
            .map(|n| (n.id.clone(), self.fitted_width(n, window, cx)))
            .collect();
        if self.fit_pending && self.stage.get().size.width > px(0.0) {
            self.fit_pending = false;
            self.fit();
        }
        self.prepare_typing(window, cx);
        self.prepare_card_inputs(window, cx);
        let c = self.effects.read(cx).controller();
        let has_graph = c.has_graph();
        let mut root = div()
            .id("node-graph-panel")
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.panel);
        if let Some(bar) = self.render_trust_bar(cx) {
            root = root.child(bar);
        }
        if let Some(bar) = self.render_applying(&pal, cx) {
            root = root.child(bar);
        }
        if has_graph {
            root = root.child(self.render_stage(&pal, window, cx));
        } else {
            let stage_cell = Rc::clone(&self.stage);
            root = root.child(
                div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .track_focus(&self.focus)
                    .capture_key_down(cx.listener(Self::empty_menu_key))
                    .on_key_down(cx.listener(Self::key_down))
                    .child(
                        canvas(move |b, _, _| stage_cell.set(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(self.render_empty(&pal, window, cx)),
            );
        }
        let popups = self.render_popups(&pal, window, cx);
        let view = cx.entity().downgrade();
        root = root.child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let move_view = view.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let _ = move_view.update(cx, |this, cx| {
                            let pressed = ev.pressed_button.is_some();
                            if this.gesture != Gesture::None
                                || this.stage.get().contains(&ev.position)
                                || this.pointer.is_some()
                            {
                                this.mouse_move(ev.position, pressed, cx);
                            }
                        });
                    });
                    let up_view = view.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let _ = up_view.update(cx, |this, cx| {
                            if this.gesture != Gesture::None {
                                this.mouse_up(ev, cx);
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_0(),
        );
        for p in popups {
            root = root.child(p);
        }
        root
    }
}
