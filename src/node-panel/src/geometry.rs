use std::collections::{HashMap, HashSet};

use crate::controller::{CanvasFrameItem, CanvasNodeItem, CanvasPortItem, CanvasWireItem};

pub const NODE_WIDTH: f64 = 180.0;
pub const WIDEST_NODE: f64 = 260.0;
pub const HEADER_HEIGHT: f64 = 26.0;
pub const ROW_HEIGHT: f64 = 22.0;
pub const GRID_STEP: f64 = 20.0;
pub const FRAME_MARGIN: f64 = 20.0;
pub const FRAME_TITLE_HEIGHT: f64 = 24.0;
pub const SMALLEST_FRAME: (f64, f64) = (80.0, 60.0);
pub const MIN_ZOOM: f64 = 0.25;
pub const MAX_ZOOM: f64 = 2.0;

pub type Pt = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn contains(&self, p: Pt) -> bool {
        p.0 >= self.x && p.0 < self.x + self.width && p.1 >= self.y && p.1 < self.y + self.height
    }
}

pub fn same_wire(a: &CanvasWireItem, b: &CanvasWireItem) -> bool {
    a.to_node == b.to_node
        && a.to_port == b.to_port
        && a.from_node == b.from_node
        && a.from_port == b.from_port
}

/// A reroute point being dragged, in world coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct RerouteDrag {
    pub to_node: String,
    pub to_port: String,
    pub index: usize,
    pub x: f64,
    pub y: f64,
}

/// A frame being dragged by its title, carrying the nodes inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameDrag {
    pub index: usize,
    pub dx: f64,
    pub dy: f64,
    pub ids: Vec<String>,
}

/// Which edges of a frame a resize handle moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameEdges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

pub fn reshaped(base: Rect, edge: FrameEdges, dx: f64, dy: f64) -> Rect {
    let (mut left, mut top) = (base.x, base.y);
    let (mut right, mut bottom) = (base.x + base.width, base.y + base.height);
    if edge.left {
        left = (left + dx).min(right - SMALLEST_FRAME.0);
    }
    if edge.right {
        right = (right + dx).max(left + SMALLEST_FRAME.0);
    }
    if edge.top {
        top = (top + dy).min(bottom - SMALLEST_FRAME.1);
    }
    if edge.bottom {
        bottom = (bottom + dy).max(top + SMALLEST_FRAME.1);
    }
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

/// One cubic segment of a wire, bent like the Qt canvas draws it.
pub fn wire_point(a: Pt, b: Pt, t: f64) -> Pt {
    let dx = 30f64.max((b.0 - a.0).abs() / 2.0);
    let u = 1.0 - t;
    let x = u * u * u * a.0
        + 3.0 * u * u * t * (a.0 + dx)
        + 3.0 * u * t * t * (b.0 - dx)
        + t * t * t * b.0;
    let y = u * u * u * a.1 + 3.0 * u * u * t * a.1 + 3.0 * u * t * t * b.1 + t * t * t * b.1;
    (x, y)
}

pub fn wire_controls(a: Pt, b: Pt) -> (Pt, Pt) {
    let dx = 30f64.max((b.0 - a.0).abs() / 2.0);
    ((a.0 + dx, a.1), (b.0 - dx, b.1))
}

/// Where a pointer hit a wire: the wire and the segment between two of its stops.
#[derive(Debug, Clone, PartialEq)]
pub struct WireHit {
    pub wire: CanvasWireItem,
    pub segment: usize,
}

/// Card and wire geometry of one canvas frame, with in-flight drags applied.
pub struct Geometry<'a> {
    pub nodes: &'a [CanvasNodeItem],
    pub wires: &'a [CanvasWireItem],
    pub frames: &'a [CanvasFrameItem],
    pub selection: &'a [String],
    pub widths: &'a HashMap<String, f64>,
    pub unfolded: &'a HashSet<String>,
    pub node_drag: Option<(&'a [String], f64, f64)>,
    pub frame_drag: Option<&'a FrameDrag>,
    pub frame_shape: Option<(usize, Rect)>,
    pub reroute_drag: Option<&'a RerouteDrag>,
}

impl Geometry<'_> {
    pub fn node(&self, id: &str) -> Option<&CanvasNodeItem> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn lua_rows(n: &CanvasNodeItem) -> usize {
        usize::from(n.lua)
    }

    pub fn foldable(n: &CanvasNodeItem) -> bool {
        n.folds && n.outputs.iter().any(|o| !o.wired)
    }

    pub fn shown_outputs<'n>(&self, n: &'n CanvasNodeItem) -> Vec<&'n CanvasPortItem> {
        if n.folds && !self.unfolded.contains(&n.id) {
            n.outputs.iter().filter(|o| o.wired).collect()
        } else {
            n.outputs.iter().collect()
        }
    }

    pub fn row_count(&self, n: &CanvasNodeItem) -> usize {
        if n.collapsed {
            return 0;
        }
        n.fields.len()
            + Self::lua_rows(n)
            + n.inputs.len()
            + self.shown_outputs(n).len()
            + usize::from(Self::foldable(n))
    }

    pub fn width_of(&self, n: &CanvasNodeItem) -> f64 {
        self.widths.get(&n.id).copied().unwrap_or(NODE_WIDTH)
    }

    pub fn node_height(&self, n: &CanvasNodeItem) -> f64 {
        if n.collapsed {
            HEADER_HEIGHT
        } else {
            HEADER_HEIGHT + self.row_count(n) as f64 * ROW_HEIGHT + 6.0
        }
    }

    pub fn offset_of(&self, id: &str) -> Pt {
        if let Some((ids, dx, dy)) = self.node_drag
            && ids.iter().any(|x| x == id)
        {
            return (dx, dy);
        }
        if let Some(d) = self.frame_drag
            && d.ids.iter().any(|x| x == id)
        {
            return (d.dx, d.dy);
        }
        (0.0, 0.0)
    }

    pub fn position(&self, n: &CanvasNodeItem) -> Pt {
        let by = self.offset_of(&n.id);
        (n.x + by.0, n.y + by.1)
    }

    pub fn card_rect(&self, n: &CanvasNodeItem) -> Rect {
        let p = self.position(n);
        Rect {
            x: p.0,
            y: p.1,
            width: self.width_of(n),
            height: self.node_height(n),
        }
    }

    pub fn frame_rect(&self, index: usize) -> Option<Rect> {
        if let Some((i, r)) = self.frame_shape
            && i == index
        {
            return Some(r);
        }
        let f = self.frames.get(index)?;
        let by = match self.frame_drag {
            Some(d) if d.index == index => (d.dx, d.dy),
            _ => (0.0, 0.0),
        };
        Some(Rect {
            x: f.x + by.0,
            y: f.y + by.1,
            width: f.width,
            height: f.height,
        })
    }

    pub fn input_point(&self, n: &CanvasNodeItem, name: &str) -> Pt {
        let p = self.position(n);
        if n.collapsed {
            return (p.0, p.1 + HEADER_HEIGHT / 2.0);
        }
        let i = n.inputs.iter().position(|x| x.name == name).unwrap_or(0);
        let row = (n.fields.len() + Self::lua_rows(n) + i) as f64 + 0.5;
        (p.0, p.1 + HEADER_HEIGHT + row * ROW_HEIGHT)
    }

    pub fn output_point(&self, n: &CanvasNodeItem, name: &str) -> Pt {
        let p = self.position(n);
        let w = self.width_of(n);
        if n.collapsed {
            return (p.0 + w, p.1 + HEADER_HEIGHT / 2.0);
        }
        let outs = self.shown_outputs(n);
        let i = outs
            .iter()
            .position(|x| x.name == name)
            .unwrap_or(outs.len());
        let row = (n.fields.len() + Self::lua_rows(n) + n.inputs.len() + i) as f64 + 0.5;
        (p.0 + w, p.1 + HEADER_HEIGHT + row * ROW_HEIGHT)
    }

    pub fn wire_ends(&self, w: &CanvasWireItem) -> Option<(Pt, Pt)> {
        let a = self.node(&w.from_node)?;
        let b = self.node(&w.to_node)?;
        Some((
            self.output_point(a, &w.from_port),
            self.input_point(b, &w.to_port),
        ))
    }

    pub fn via_point(&self, w: &CanvasWireItem, index: usize, p: Pt) -> Pt {
        if let Some(d) = self.reroute_drag
            && d.to_node == w.to_node
            && d.to_port == w.to_port
            && d.index == index
        {
            return (d.x, d.y);
        }
        if let Some(d) = self.frame_drag
            && let Some(f) = self.frames.get(d.index)
            && p.0 >= f.x
            && p.0 < f.x + f.width
            && p.1 >= f.y
            && p.1 < f.y + f.height
        {
            return (p.0 + d.dx, p.1 + d.dy);
        }
        if let Some((ids, dx, dy)) = self.node_drag {
            let moving = |id: &str| ids.iter().any(|x| x == id);
            if moving(&w.from_node) && moving(&w.to_node) {
                return (p.0 + dx, p.1 + dy);
            }
        }
        p
    }

    pub fn wire_stops(&self, w: &CanvasWireItem) -> Option<Vec<Pt>> {
        let (a, b) = self.wire_ends(w)?;
        let mut stops = Vec::with_capacity(w.via.len() + 2);
        stops.push(a);
        for (i, p) in w.via.iter().enumerate() {
            stops.push(self.via_point(w, i, *p));
        }
        stops.push(b);
        Some(stops)
    }

    pub fn wire_hit(
        &self,
        world: Pt,
        except: &str,
        only: Option<&CanvasWireItem>,
        zoom: f64,
    ) -> Option<WireHit> {
        let mut best = None;
        let mut best_distance = if only.is_some() {
            f64::INFINITY
        } else {
            6.0 / zoom
        };
        let all: Vec<&CanvasWireItem> = match only {
            Some(w) => vec![w],
            None => self.wires.iter().collect(),
        };
        for w in all {
            if !except.is_empty() && (w.from_node == except || w.to_node == except) {
                continue;
            }
            let Some(stops) = self.wire_stops(w) else {
                continue;
            };
            for s in 0..stops.len().saturating_sub(1) {
                let (a, b) = (stops[s], stops[s + 1]);
                let mut last = a;
                for i in 1..=32 {
                    let next = wire_point(a, b, f64::from(i) / 32.0);
                    let (sx, sy) = (next.0 - last.0, next.1 - last.1);
                    let length = sx * sx + sy * sy;
                    let t = if length > 0.0 {
                        (((world.0 - last.0) * sx + (world.1 - last.1) * sy) / length)
                            .clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let d = (world.0 - last.0 - t * sx).hypot(world.1 - last.1 - t * sy);
                    if d < best_distance {
                        best_distance = d;
                        best = Some(WireHit {
                            wire: w.clone(),
                            segment: s,
                        });
                    }
                    last = next;
                }
            }
        }
        best
    }

    pub fn wire_at(&self, world: Pt, except: &str, zoom: f64) -> Option<CanvasWireItem> {
        self.wire_hit(world, except, None, zoom).map(|h| h.wire)
    }

    /// The on-screen length of a wire at `zoom`.
    pub fn wire_length(&self, w: &CanvasWireItem, zoom: f64) -> f64 {
        let Some(stops) = self.wire_stops(w) else {
            return 0.0;
        };
        let mut length = 0.0;
        for s in 0..stops.len().saturating_sub(1) {
            let mut last = stops[s];
            for i in 1..=16 {
                let next = wire_point(stops[s], stops[s + 1], f64::from(i) / 16.0);
                length += (next.0 - last.0).hypot(next.1 - last.1);
                last = next;
            }
        }
        length * zoom
    }

    /// The middle of a wire in world coordinates.
    pub fn wire_middle(&self, w: &CanvasWireItem) -> Option<Pt> {
        let stops = self.wire_stops(w)?;
        let s = (stops.len() - 1) / 2;
        Some(wire_point(stops[s], stops[s + 1], 0.5))
    }

    /// The cards from the bottom one to the topmost.
    pub fn paint_order(&self) -> Vec<&CanvasNodeItem> {
        let mut order: Vec<_> = self.nodes.iter().collect();
        order.sort_by_key(|n| self.selection.contains(&n.id));
        order
    }

    /// The topmost node under `world` and, when the point is on one of its input rows, that input.
    pub fn input_at(&self, world: Pt) -> Option<(String, String)> {
        for n in self.paint_order().into_iter().rev() {
            let p = self.position(n);
            if world.0 < p.0 - 10.0
                || world.0 > p.0 + self.width_of(n)
                || world.1 < p.1
                || world.1 > p.1 + self.node_height(n)
            {
                continue;
            }
            let row = ((world.1 - p.1 - HEADER_HEIGHT) / ROW_HEIGHT).floor() as i64
                - (n.fields.len() + Self::lua_rows(n)) as i64;
            let port = if !n.collapsed && row >= 0 && (row as usize) < n.inputs.len() {
                n.inputs[row as usize].name.clone()
            } else {
                String::new()
            };
            if port.is_empty() && world.0 < p.0 {
                continue;
            }
            return Some((n.id.clone(), port));
        }
        None
    }

    /// Ids of the nodes a box between `a` and `b` touches.
    pub fn touched(&self, a: Pt, b: Pt) -> Vec<String> {
        let (left, right) = (a.0.min(b.0), a.0.max(b.0));
        let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
        self.nodes
            .iter()
            .filter(|n| {
                let p = self.position(n);
                p.0 <= right
                    && p.0 + self.width_of(n) >= left
                    && p.1 <= bottom
                    && p.1 + self.node_height(n) >= top
            })
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn centre(&self, n: &CanvasNodeItem) -> Pt {
        let p = self.position(n);
        (
            p.0 + self.width_of(n) / 2.0,
            p.1 + self.node_height(n) / 2.0,
        )
    }

    /// The box around `nodes`, or `None` when there are none.
    pub fn bounds(&self, nodes: &[&CanvasNodeItem]) -> Option<Rect> {
        if nodes.is_empty() {
            return None;
        }
        let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
        let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for n in nodes {
            let p = self.position(n);
            left = left.min(p.0);
            top = top.min(p.1);
            right = right.max(p.0 + self.width_of(n));
            bottom = bottom.max(p.1 + self.node_height(n));
        }
        Some(Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// The topmost card under `world`.
    pub fn card_at(&self, world: Pt) -> Option<&CanvasNodeItem> {
        self.paint_order()
            .into_iter()
            .rev()
            .find(|n| self.card_rect(n).contains(world))
    }
}

/// The zoom and pan that fit `bounds` in a viewport, as Fit and Frame selection do.
pub fn fit(bounds: Option<Rect>, viewport: (f64, f64)) -> (f64, f64, f64) {
    let Some(b) = bounds.filter(|_| viewport.0 > 0.0) else {
        return (1.0, 40.0, 40.0);
    };
    let z = ((viewport.0 - 60.0) / b.width)
        .min((viewport.1 - 60.0) / b.height)
        .clamp(MIN_ZOOM, 1.0);
    (
        z,
        (viewport.0 - b.width * z) / 2.0 - b.x * z,
        (viewport.1 - b.height * z) / 2.0 - b.y * z,
    )
}

/// Picks the nearest node in direction `(dx, dy)` from `from`, as the arrow-key selection does.
pub fn step_target<'n>(
    geo: &Geometry<'n>,
    from: &CanvasNodeItem,
    dx: f64,
    dy: f64,
) -> Option<&'n CanvasNodeItem> {
    let start = geo.centre(from);
    let mut best = None;
    let mut best_score = f64::INFINITY;
    for n in geo.nodes {
        if n.id == from.id {
            continue;
        }
        let c = geo.centre(n);
        let along = (c.0 - start.0) * dx + (c.1 - start.1) * dy;
        if along <= 0.0 {
            continue;
        }
        let score = along + 2.0 * ((c.0 - start.0) * dy - (c.1 - start.1) * dx).abs();
        if score < best_score {
            best_score = score;
            best = Some(n);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_point_bends_like_the_qt_canvas_and_fit_centres_bounds() {
        let a = (0.0, 0.0);
        let b = (200.0, 100.0);
        assert_eq!(wire_point(a, b, 0.0), a);
        assert_eq!(wire_point(a, b, 1.0), b);
        let mid = wire_point(a, b, 0.5);
        assert!((mid.0 - 100.0).abs() < 1e-9 && (mid.1 - 50.0).abs() < 1e-9);
        let short = wire_controls((0.0, 0.0), (10.0, 0.0));
        assert_eq!(short, ((30.0, 0.0), (-20.0, 0.0)));

        let (z, px, py) = fit(
            Some(Rect {
                x: 100.0,
                y: 50.0,
                width: 400.0,
                height: 200.0,
            }),
            (460.0, 260.0),
        );
        assert_eq!(z, 1.0);
        assert_eq!((px, py), (-70.0, -20.0));
        assert_eq!(fit(None, (460.0, 260.0)), (1.0, 40.0, 40.0));
        let (tiny, _, _) = fit(
            Some(Rect {
                x: 0.0,
                y: 0.0,
                width: 10_000.0,
                height: 100.0,
            }),
            (460.0, 260.0),
        );
        assert_eq!(tiny, MIN_ZOOM);
    }

    #[test]
    fn a_wire_drops_on_the_card_that_is_drawn_on_top() {
        let card = |id: &str, y: f64| CanvasNodeItem {
            id: id.to_owned(),
            node_type: String::new(),
            title: String::new(),
            fields: Vec::new(),
            code: String::new(),
            known: true,
            group: false,
            lua: false,
            folds: false,
            x: 0.0,
            y,
            problem: false,
            problem_severity: String::new(),
            bypass: false,
            collapsed: false,
            inputs: vec![CanvasPortItem {
                name: format!("{id} input"),
                port_type: String::new(),
                type_title_id: "",
                wired: false,
                constant: String::new(),
                changed: false,
                fallback: String::new(),
                has_field: false,
                shown: true,
            }],
            outputs: Vec::new(),
        };
        let nodes = [card("lower", 0.0), card("upper", 20.0)];
        let input_at = |selection: &[String], y: f64| {
            Geometry {
                nodes: &nodes,
                wires: &[],
                frames: &[],
                selection,
                widths: &HashMap::new(),
                unfolded: &HashSet::new(),
                node_drag: None,
                frame_drag: None,
                frame_shape: None,
                reroute_drag: None,
            }
            .input_at((5.0, y))
        };
        let input = |id: &str, port: &str| Some((id.to_owned(), port.to_owned()));
        assert_eq!(input_at(&[], 47.0), input("upper", "upper input"));
        assert_eq!(input_at(&[], 30.0), input("upper", ""));
        assert_eq!(
            input_at(&["lower".to_owned()], 30.0),
            input("lower", "lower input")
        );
    }
}
