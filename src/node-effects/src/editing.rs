use std::collections::{BTreeMap, BTreeSet};

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{Line, LineId, SharedLine};
use serde_json::{Map, Value, json};

use crate::catalogue::{
    FieldKind, FieldSpec, PortSpec, PortType, field_spec, node_spec, port_type_name,
    port_types_connect,
};
use crate::eval::graph_candidates;
use crate::graph::{
    GraphEnd, GraphFrame, GraphNode, GraphWire, NODE_GRAPH_FORMAT, NodeGraph, NodePorts,
    document_graphs, generated_effect, graph_from_json, graph_json, graph_line, graph_name_of,
    graph_text, is_generated_by, is_graph_name, is_node_id, node_field, node_ports,
};
use crate::graph_blocks::{
    add_block, delete_block, edit_block, graph_block, graph_body, runs_its_own_graphs, stored_style,
};
use crate::math_ops::{self, Operation};
use crate::tags::{TagValueKind, node_tag_spec};
use crate::validation::{is_lua_node, wire_makes_loop};

const COLUMN: f64 = 300.0;
const GAP: f64 = 28.0;
const MARGIN: f64 = 40.0;
const HEADER: f64 = 32.0;
const ROW: f64 = 22.0;

/// Why the canvas refuses to draw a proposed wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WireRefusal {
    UnknownNode,
    NotAnOutput,
    NotAnInput,
    SameNode,
    Types,
    Loop,
}

/// Refusal reason plus port types when `reason == WireRefusal::Types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefusedWire {
    pub reason: WireRefusal,
    pub from: PortType,
    pub to: PortType,
}

impl RefusedWire {
    fn new(reason: WireRefusal) -> Self {
        Self {
            reason,
            from: PortType::Any,
            to: PortType::Any,
        }
    }
}

/// Result of pasting a clipboard subgraph into a [`NodeGraph`].
#[derive(Debug, Clone, PartialEq)]
pub struct PastedNodes {
    pub graph: NodeGraph,
    pub ids: Vec<String>,
}

fn node_of<'a>(graph: &'a NodeGraph, id: &str) -> Option<&'a GraphNode> {
    graph.nodes.iter().find(|n| n.id == id)
}

fn node_in<'a>(graph: &'a mut NodeGraph, id: &str) -> Option<&'a mut GraphNode> {
    graph.nodes.iter_mut().find(|n| n.id == id)
}

fn port_of<'a>(ports: &'a [PortSpec], name: &str) -> Option<&'a PortSpec> {
    ports.iter().find(|p| p.name == name)
}

fn feeds(wire: &GraphWire, input: &GraphEnd) -> bool {
    wire.to == *input
}

fn named_graph(document: &SubtitleDocument, name: &str, except: Option<LineId>) -> bool {
    document_graphs(document)
        .iter()
        .any(|g| g.name == name && Some(g.line) != except)
}

fn shown_outputs(graph: &NodeGraph, node: &GraphNode, ports: &NodePorts) -> usize {
    if !folds_unwired_outputs(node) {
        return ports.outputs.len();
    }
    ports
        .outputs
        .iter()
        .filter(|p| {
            graph
                .wires
                .iter()
                .any(|w| w.from.node == node.id && w.from.port == p.name)
        })
        .count()
}

fn height_of(graph: &NodeGraph, node: &GraphNode) -> f64 {
    let mut rows = card_fields(node).len() + usize::from(is_lua_node(node));
    if let Ok(ports) = node_ports(node) {
        let outputs = shown_outputs(graph, node, &ports);
        let inputs = ports
            .inputs
            .iter()
            .filter(|p| {
                reads_input(node, &p.name)
                    || graph
                        .wires
                        .iter()
                        .any(|w| w.to.node == node.id && w.to.port == p.name)
            })
            .count();
        rows += inputs + outputs + usize::from(outputs < ports.outputs.len());
    }
    HEADER + ROW * (rows.max(1) as f64)
}

/// Returns why the canvas refuses `wire`, or `None` when it may be connected.
pub fn wire_refusal(graph: &NodeGraph, wire: &GraphWire) -> Option<RefusedWire> {
    let (Some(from), Some(to)) = (
        node_of(graph, &wire.from.node),
        node_of(graph, &wire.to.node),
    ) else {
        return Some(RefusedWire::new(WireRefusal::UnknownNode));
    };
    if from.id == to.id {
        return Some(RefusedWire::new(WireRefusal::SameNode));
    }
    let (Ok(from_ports), Ok(to_ports)) = (node_ports(from), node_ports(to)) else {
        return Some(RefusedWire::new(WireRefusal::UnknownNode));
    };
    let Some(out_port) = port_of(&from_ports.outputs, &wire.from.port) else {
        return Some(RefusedWire::new(WireRefusal::NotAnOutput));
    };
    let Some(in_port) = port_of(&to_ports.inputs, &wire.to.port) else {
        return Some(RefusedWire::new(WireRefusal::NotAnInput));
    };
    if !port_types_connect(out_port.port_type, in_port.port_type) {
        return Some(RefusedWire {
            reason: WireRefusal::Types,
            from: out_port.port_type,
            to: in_port.port_type,
        });
    }
    if wire_makes_loop(graph, wire) {
        return Some(RefusedWire::new(WireRefusal::Loop));
    }
    None
}

/// Returns `graph` with `wire` replacing any existing wire feeding `wire.to`.
pub fn with_wire(mut graph: NodeGraph, wire: GraphWire) -> NodeGraph {
    graph.wires.retain(|w| !feeds(w, &wire.to));
    graph.wires.push(wire);
    graph
}

/// Returns `graph` without `node` and every wire connected to it.
pub fn without_node(mut graph: NodeGraph, node: &str) -> NodeGraph {
    graph.nodes.retain(|n| n.id != node);
    graph
        .wires
        .retain(|w| w.from.node != node && w.to.node != node);
    graph
}

/// Inserts `node` into an existing `wire`, wiring its first free compatible input and first compatible output.
pub fn with_node_on_wire(mut graph: NodeGraph, node: &str, wire: &GraphWire) -> Option<NodeGraph> {
    let n = node_of(&graph, node)?.clone();
    if n.id == wire.from.node || n.id == wire.to.node {
        return None;
    }
    let pos = graph
        .wires
        .iter()
        .position(|w| w.from == wire.from && w.to == wire.to)?;
    let ports = node_ports(&n).ok()?;
    graph.wires.remove(pos);

    for input in &ports.inputs {
        let into = GraphWire::new(wire.from.clone(), GraphEnd::new(&n.id, &input.name));
        if graph.wires.iter().any(|w| feeds(w, &into.to)) || wire_refusal(&graph, &into).is_some() {
            continue;
        }
        let fed = with_wire(graph.clone(), into);
        for output in &ports.outputs {
            let onward = GraphWire::new(GraphEnd::new(&n.id, &output.name), wire.to.clone());
            if wire_refusal(&fed, &onward).is_none() {
                return Some(with_wire(fed, onward));
            }
        }
    }
    None
}

/// Returns `graph` with all wires connected to `node` removed while keeping the node itself.
pub fn with_node_disconnected(mut graph: NodeGraph, node: &str) -> NodeGraph {
    graph
        .wires
        .retain(|w| w.from.node != node && w.to.node != node);
    graph
}

/// Renames node `from` to `to` and updates all incident wires; returns `None` if invalid or taken.
pub fn with_node_renamed(mut graph: NodeGraph, from: &str, to: &str) -> Option<NodeGraph> {
    if !is_node_id(to) || node_of(&graph, to).is_some() || node_of(&graph, from).is_none() {
        return None;
    }
    for n in &mut graph.nodes {
        if n.id == from {
            n.id = to.to_owned();
        }
    }
    for w in &mut graph.wires {
        if w.from.node == from {
            w.from.node = to.to_owned();
        }
        if w.to.node == from {
            w.to.node = to.to_owned();
        }
    }
    Some(graph)
}

/// Sets `field` to `value` on each of `nodes`, or removes it when `value` is `None`.
pub fn with_field_on_nodes(
    mut graph: NodeGraph,
    nodes: &[String],
    field: &str,
    value: Option<&Value>,
) -> NodeGraph {
    for n in &mut graph.nodes {
        if !nodes.iter().any(|id| id == &n.id) {
            continue;
        }
        if let Some(val) = value {
            if !n.fields.is_object() {
                n.fields = Value::Object(Map::new());
            }
            if let Some(obj) = n.fields.as_object_mut() {
                obj.insert(field.to_owned(), val.clone());
            }
        } else if let Some(obj) = n.fields.as_object_mut() {
            obj.remove(field);
        }
    }
    graph
}

/// Copies `nodes` (with canvas positions), wires between them, and frames holding any of them.
pub fn copied_nodes(graph: &NodeGraph, nodes: &[String]) -> NodeGraph {
    let chosen = |id: &str| nodes.iter().any(|n| n == id);
    let mut clip = laid_out_graph(graph.clone());
    clip.nodes.retain(|n| chosen(&n.id));
    clip.wires
        .retain(|w| chosen(&w.from.node) && chosen(&w.to.node));
    let mut kept_frames = Vec::new();
    for f in 0..clip.frames.len() {
        if nodes_in_frame(&clip, f).iter().any(|id| chosen(id)) {
            kept_frames.push(clip.frames[f].clone());
        }
    }
    clip.frames = kept_frames;
    clip
}

fn pasted_id(graph: &NodeGraph, id: &str) -> String {
    if node_of(graph, id).is_none() {
        return id.to_owned();
    }
    let base = match id.rsplit_once('_') {
        Some((prefix, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            prefix
        }
        _ => id,
    };
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}_{n}");
        if node_of(graph, &candidate).is_none() {
            return candidate;
        }
        n += 1;
    }
}

/// Pastes `clip` into `graph` with its bounding top-left at `at`, renaming colliding node ids.
pub fn with_pasted(mut graph: NodeGraph, clip: &NodeGraph, at: (f64, f64)) -> PastedNodes {
    let mut left = 0.0_f64;
    let mut top = 0.0_f64;
    let mut placed = false;
    for n in &clip.nodes {
        let Some((x, y)) = n.at else {
            continue;
        };
        if placed {
            left = left.min(x);
            top = top.min(y);
        } else {
            left = x;
            top = y;
            placed = true;
        }
    }
    let shifted = |p: (f64, f64)| (at.0 + p.0 - left, at.1 + p.1 - top);

    let mut ids = Vec::with_capacity(clip.nodes.len());
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for orig in &clip.nodes {
        let new_id = pasted_id(&graph, &orig.id);
        renamed.insert(orig.id.clone(), new_id.clone());
        let mut copy = orig.clone();
        copy.id = new_id.clone();
        let pos = orig.at.unwrap_or((left, top));
        copy.at = Some(shifted(pos));
        ids.push(new_id);
        graph.nodes.push(copy);
    }
    for orig in &clip.wires {
        let (Some(from_node), Some(to_node)) =
            (renamed.get(&orig.from.node), renamed.get(&orig.to.node))
        else {
            continue;
        };
        let mut w = orig.clone();
        w.from.node = from_node.clone();
        w.to.node = to_node.clone();
        for pt in &mut w.via {
            *pt = shifted(*pt);
        }
        graph.wires.push(w);
    }
    for orig in &clip.frames {
        let mut f = orig.clone();
        f.at = shifted(f.at);
        graph.frames.push(f);
    }
    PastedNodes { graph, ids }
}

/// Moves `nodes` by `(dx, dy)` and moves reroute points of wires whose both ends are in `nodes`.
pub fn with_nodes_moved(graph: NodeGraph, nodes: &[String], dx: f64, dy: f64) -> NodeGraph {
    let mut graph = laid_out_graph(graph);
    let moving = |id: &str| nodes.iter().any(|n| n == id);
    for n in &mut graph.nodes {
        if moving(&n.id)
            && let Some((x, y)) = n.at
        {
            n.at = Some((x + dx, y + dy));
        }
    }
    for w in &mut graph.wires {
        if moving(&w.from.node) && moving(&w.to.node) {
            for (x, y) in &mut w.via {
                *x += dx;
                *y += dy;
            }
        }
    }
    graph
}

fn in_frame(frame: &GraphFrame, p: (f64, f64)) -> bool {
    p.0 >= frame.at.0
        && p.0 < frame.at.0 + frame.size.0
        && p.1 >= frame.at.1
        && p.1 < frame.at.1 + frame.size.1
}

fn wire_into_mut<'a>(graph: &'a mut NodeGraph, to: &GraphEnd) -> Option<&'a mut GraphWire> {
    graph.wires.iter_mut().find(|w| w.to == *to)
}

/// Returns the ids of nodes whose canvas position lies within `graph.frames[frame]`.
pub fn nodes_in_frame(graph: &NodeGraph, frame: usize) -> Vec<String> {
    let Some(f) = graph.frames.get(frame) else {
        return Vec::new();
    };
    graph
        .nodes
        .iter()
        .filter(|n| n.at.is_some_and(|p| in_frame(f, p)))
        .map(|n| n.id.clone())
        .collect()
}

/// Appends a frame to `graph`.
pub fn with_frame(mut graph: NodeGraph, frame: GraphFrame) -> NodeGraph {
    graph.frames.push(frame);
    graph
}

/// Moves `graph.frames[frame]` along with every node and wire reroute point inside it by `(dx, dy)`.
pub fn with_frame_moved(graph: NodeGraph, frame: usize, dx: f64, dy: f64) -> NodeGraph {
    if frame >= graph.frames.len() {
        return graph;
    }
    let mut graph = laid_out_graph(graph);
    let f = graph.frames[frame].clone();
    for n in &mut graph.nodes {
        if let Some(p) = n.at
            && in_frame(&f, p)
        {
            n.at = Some((p.0 + dx, p.1 + dy));
        }
    }
    for w in &mut graph.wires {
        for pt in &mut w.via {
            if in_frame(&f, *pt) {
                *pt = (pt.0 + dx, pt.1 + dy);
            }
        }
    }
    graph.frames[frame].at = (f.at.0 + dx, f.at.1 + dy);
    graph
}

/// Resizes and repositions `graph.frames[frame]`.
pub fn with_frame_reshaped(
    mut graph: NodeGraph,
    frame: usize,
    at: (f64, f64),
    size: (f64, f64),
) -> NodeGraph {
    if let Some(f) = graph.frames.get_mut(frame) {
        f.at = at;
        f.size = size;
    }
    graph
}

/// Renames `graph.frames[frame]`.
pub fn with_frame_renamed(
    mut graph: NodeGraph,
    frame: usize,
    title: impl Into<String>,
) -> NodeGraph {
    if let Some(f) = graph.frames.get_mut(frame) {
        f.title = title.into();
    }
    graph
}

/// Removes `graph.frames[frame]` without removing any nodes.
pub fn without_frame(mut graph: NodeGraph, frame: usize) -> NodeGraph {
    if frame < graph.frames.len() {
        graph.frames.remove(frame);
    }
    graph
}

/// Inserts a reroute point on the wire feeding `to` before `via[index]` (or at the end).
pub fn with_reroute(
    mut graph: NodeGraph,
    to: &GraphEnd,
    index: usize,
    point: (f64, f64),
) -> NodeGraph {
    if let Some(w) = wire_into_mut(&mut graph, to) {
        let pos = index.min(w.via.len());
        w.via.insert(pos, point);
    }
    graph
}

/// Moves reroute `via[index]` on the wire feeding `to`.
pub fn with_reroute_moved(
    mut graph: NodeGraph,
    to: &GraphEnd,
    index: usize,
    point: (f64, f64),
) -> NodeGraph {
    if let Some(w) = wire_into_mut(&mut graph, to)
        && let Some(slot) = w.via.get_mut(index)
    {
        *slot = point;
    }
    graph
}

/// Removes reroute `via[index]` on the wire feeding `to`.
pub fn without_reroute(mut graph: NodeGraph, to: &GraphEnd, index: usize) -> NodeGraph {
    if let Some(w) = wire_into_mut(&mut graph, to)
        && index < w.via.len()
    {
        w.via.remove(index);
    }
    graph
}

/// Sets `bypass` on each node in `nodes`.
pub fn with_nodes_bypassed(mut graph: NodeGraph, nodes: &[String], bypass: bool) -> NodeGraph {
    for n in &mut graph.nodes {
        if nodes.iter().any(|id| id == &n.id) {
            n.bypass = bypass;
        }
    }
    graph
}

/// Sets `collapsed` on each node in `nodes`.
pub fn with_nodes_collapsed(mut graph: NodeGraph, nodes: &[String], collapsed: bool) -> NodeGraph {
    for n in &mut graph.nodes {
        if nodes.iter().any(|id| id == &n.id) {
            n.collapsed = collapsed;
        }
    }
    graph
}

/// Adds or removes `input` in `node`'s `shown` list (moving to the end if already present when `shown == true`).
pub fn with_input_shown(mut graph: NodeGraph, node: &str, input: &str, shown: bool) -> NodeGraph {
    for n in &mut graph.nodes {
        if n.id != node {
            continue;
        }
        n.shown.retain(|existing| existing != input);
        if shown {
            n.shown.push(input.to_owned());
        }
    }
    graph
}

/// Generates an unused node id derived from the last dot-separated segment of `node_type`.
pub fn free_node_id(graph: &NodeGraph, node_type: &str) -> String {
    let tail = node_type.rsplit('.').next().unwrap_or(node_type);
    let mut base: String = tail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if base.is_empty() {
        base = "node".to_owned();
    }
    if node_of(graph, &base).is_none() {
        return base;
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}{n}");
        if node_of(graph, &candidate).is_none() {
            return candidate;
        }
        n += 1;
    }
}

fn inner_of(group: &GraphNode) -> Option<NodeGraph> {
    if group.node_type != "groups.group" {
        return None;
    }
    let mut obj = node_field(group, "graph").as_object()?.clone();
    obj.insert("format".to_owned(), json!(NODE_GRAPH_FORMAT));
    graph_from_json(&Value::Object(obj)).ok()
}

pub(crate) fn set_inner(group: &mut GraphNode, inner: &NodeGraph) {
    let whole = graph_json(inner);
    let mut fields = Map::new();
    if let Some(nodes) = whole.get("nodes") {
        fields.insert("nodes".to_owned(), nodes.clone());
    }
    if let Some(wires) = whole.get("wires") {
        fields.insert("wires".to_owned(), wires.clone());
    }
    if let Some(frames) = whole.get("frames") {
        fields.insert("frames".to_owned(), frames.clone());
    }
    if !group.fields.is_object() {
        group.fields = Value::Object(Map::new());
    }
    if let Some(obj) = group.fields.as_object_mut() {
        obj.insert("graph".to_owned(), Value::Object(fields));
    }
}

fn free_port_name(ports: &Value, base: &str) -> String {
    let taken = |name: &str| {
        ports.as_array().is_some_and(|arr| {
            arr.iter()
                .any(|p| p.get("name").and_then(Value::as_str) == Some(name))
        })
    };
    if !taken(base) {
        return base.to_owned();
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}{n}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Returns the nested group graph addressed by `path` (outermost first), or `root` when `path` is empty.
pub fn graph_at(root: &NodeGraph, path: &[String]) -> Option<NodeGraph> {
    let mut current = root.clone();
    for group_id in path {
        let node = node_of(&current, group_id)?;
        current = inner_of(node)?;
    }
    Some(current)
}

/// Replaces the nested group graph addressed by `path` with `inner`.
pub fn with_graph_at(mut root: NodeGraph, path: &[String], inner: &NodeGraph) -> Option<NodeGraph> {
    let Some((first, rest)) = path.split_first() else {
        return Some(inner.clone());
    };
    let below = inner_of(node_of(&root, first)?)?;
    let replaced = with_graph_at(below, rest, inner)?;
    let group = node_in(&mut root, first)?;
    set_inner(group, &replaced);
    Some(root)
}

/// Moves `nodes` into a new `groups.group` named `group_id`, wiring crossing edges through `groups.input`/`groups.output`.
pub fn grouped_nodes(graph: &NodeGraph, nodes: &[String], group_id: &str) -> Option<NodeGraph> {
    let chosen: BTreeSet<&str> = nodes.iter().map(String::as_str).collect();
    if chosen.is_empty()
        || !is_node_id(group_id)
        || (node_of(graph, group_id).is_some() && !chosen.contains(group_id))
    {
        return None;
    }
    for id in &chosen {
        node_of(graph, id)?;
    }

    let mut inner = NodeGraph::default();
    let mut outer = NodeGraph {
        format: graph.format,
        seed: graph.seed,
        all_styles: graph.all_styles,
        target: graph.target,
        frames: graph.frames.clone(),
        ..NodeGraph::default()
    };

    let mut left = 0.0_f64;
    let mut right = 0.0_f64;
    let mut top = 0.0_f64;
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    let mut first = true;
    for n in &graph.nodes {
        if !chosen.contains(n.id.as_str()) {
            outer.nodes.push(n.clone());
            continue;
        }
        inner.nodes.push(n.clone());
        let (x, y) = n.at.unwrap_or((0.0, 0.0));
        if first {
            left = x;
            right = x;
            top = y;
            first = false;
        } else {
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
        }
        sum_x += x;
        sum_y += y;
    }

    let in_id = free_node_id(&inner, "in");
    let out_id = free_node_id(&inner, "out");
    let mut in_node = GraphNode::new(&in_id, "groups.input");
    let mut out_node = GraphNode::new(&out_id, "groups.output");
    in_node.fields = json!({"ports": []});
    out_node.fields = json!({"ports": []});
    in_node.at = Some((left - COLUMN, top));
    out_node.at = Some((right + COLUMN, top));

    let type_of = |output: &GraphEnd| -> PortType {
        node_of(graph, &output.node)
            .and_then(|n| node_ports(n).ok())
            .and_then(|p| port_of(&p.outputs, &output.port).map(|s| s.port_type))
            .unwrap_or(PortType::Number)
    };
    let add_port = |io: &mut GraphNode, source: &GraphEnd, base: &str| -> String {
        let name = free_port_name(&io.fields["ports"], base);
        let ty = port_type_name(type_of(source));
        if let Some(arr) = io.fields.get_mut("ports").and_then(Value::as_array_mut) {
            arr.push(json!({"name": name, "type": ty}));
        }
        name
    };

    let mut input_for: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut output_for: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut outer_wires = Vec::new();
    for w in &graph.wires {
        let from_in = chosen.contains(w.from.node.as_str());
        let to_in = chosen.contains(w.to.node.as_str());
        if from_in && to_in {
            inner.wires.push(w.clone());
        } else if to_in {
            let key = (w.from.node.clone(), w.from.port.clone());
            let port_name = if let Some(existing) = input_for.get(&key) {
                existing.clone()
            } else {
                let created = add_port(&mut in_node, &w.from, &w.to.port);
                outer_wires.push(GraphWire::new(
                    w.from.clone(),
                    GraphEnd::new(group_id, &created),
                ));
                input_for.insert(key, created.clone());
                created
            };
            inner.wires.push(GraphWire::new(
                GraphEnd::new(&in_id, port_name),
                w.to.clone(),
            ));
        } else if from_in {
            let key = (w.from.node.clone(), w.from.port.clone());
            let port_name = if let Some(existing) = output_for.get(&key) {
                existing.clone()
            } else {
                let created = add_port(&mut out_node, &w.from, &w.from.port);
                inner.wires.push(GraphWire::new(
                    w.from.clone(),
                    GraphEnd::new(&out_id, &created),
                ));
                output_for.insert(key, created.clone());
                created
            };
            outer_wires.push(GraphWire::new(
                GraphEnd::new(group_id, port_name),
                w.to.clone(),
            ));
        } else {
            outer.wires.push(w.clone());
        }
    }

    inner.nodes.push(in_node);
    inner.nodes.push(out_node);

    let mut group = GraphNode::new(group_id, "groups.group");
    let count = chosen.len() as f64;
    group.at = Some((sum_x / count, sum_y / count));
    set_inner(&mut group, &inner);
    outer.nodes.push(group);
    outer.wires.extend(outer_wires);
    Some(outer)
}

/// Inserts `snippet` into `graph` as a new `groups.group` named `group_id` at `at`.
pub fn with_snippet(
    mut graph: NodeGraph,
    snippet: &NodeGraph,
    group_id: &str,
    at: (f64, f64),
) -> Option<NodeGraph> {
    if snippet.nodes.is_empty() || !is_node_id(group_id) || node_of(&graph, group_id).is_some() {
        return None;
    }
    let mut inner = laid_out_graph(snippet.clone());
    let mut left = 0.0_f64;
    let mut right = 0.0_f64;
    let mut top = 0.0_f64;
    let mut first = true;
    for n in &inner.nodes {
        let (x, y) = n.at.unwrap_or((0.0, 0.0));
        if first {
            left = x;
            right = x;
            top = y;
            first = false;
        } else {
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
        }
    }
    let mut in_node = GraphNode::new(free_node_id(&inner, "in"), "groups.input");
    let mut out_node = GraphNode::new(free_node_id(&inner, "out"), "groups.output");
    in_node.fields = json!({"ports": []});
    out_node.fields = json!({"ports": []});
    in_node.at = Some((left - COLUMN, top));
    out_node.at = Some((right + COLUMN, top));
    inner.nodes.push(in_node);
    inner.nodes.push(out_node);

    let mut group = GraphNode::new(group_id, "groups.group");
    group.at = Some(at);
    set_inner(&mut group, &inner);
    graph.nodes.push(group);
    Some(graph)
}

/// Returns whether the canvas folds unwired outputs on `node` until expanded.
pub fn folds_unwired_outputs(node: &GraphNode) -> bool {
    node.node_type == "units.info" || node.node_type == "units.source_tags"
}

/// Returns the constant fields shown as dedicated rows on `node`'s canvas card in catalogue order.
pub fn card_fields(node: &GraphNode) -> Vec<FieldSpec> {
    let Some(spec) = node_spec(&node.node_type) else {
        return Vec::new();
    };
    let ports = node_ports(node).ok();
    spec.fields
        .into_iter()
        .filter(|f| {
            let is_port = ports
                .as_ref()
                .is_some_and(|p| p.inputs.iter().any(|i| i.name == f.name));
            let in_title = (node.node_type == "lua.code" && f.name == "code")
                || (node.node_type == "tags.move" && f.name == "path_expression")
                || (node.node_type == "tags.tag" && f.name == "tag");
            !is_port
                && !in_title
                && f.kind != FieldKind::Graph
                && f.kind != FieldKind::Ports
                && reads_input(node, &f.name)
        })
        .collect()
}

fn calculation(node: &GraphNode) -> Option<&'static Operation> {
    if node.node_type != "math.calculate" {
        return None;
    }
    let op = node_field(node, "op");
    math_ops::operation(op.as_str().unwrap_or(""))
}

/// Returns whether `node` reads input or field `name` under its current field values.
pub fn reads_input(node: &GraphNode, name: &str) -> bool {
    if node.node_type == "tags.tag" {
        if name == "tag" || name == "before" {
            return true;
        }
        let tag_val = node_field(node, "tag");
        let Some(spec) = tag_val.as_str().and_then(node_tag_spec) else {
            return false;
        };
        return match spec.kind {
            TagValueKind::Number | TagValueKind::Integer => name == "value",
            TagValueKind::Alpha => name == "alpha",
            TagValueKind::Colour => name == "colour",
            TagValueKind::Point => name == "point",
            TagValueKind::Clip => name == "point" || name == "point2" || name == "drawing",
            TagValueKind::Font | TagValueKind::Style | TagValueKind::Raw => name == "text",
            TagValueKind::Fade7 => name == "fade",
        };
    }
    let Some(spec) = node_spec(&node.node_type) else {
        return true;
    };
    let Some(f) = field_spec(&spec, name) else {
        return true;
    };
    let Some(cond) = &f.shown_when else {
        return true;
    };
    let value = node_field(node, &cond.field);
    cond.values.iter().any(|v| {
        if let (Some(a), Some(b)) = (v.as_f64(), value.as_f64()) {
            a == b
        } else {
            v == &value
        }
    })
}

/// Returns the display label shown for input `name` on `node` (operation-specific for `math.calculate`).
pub fn input_label<'a>(node: &GraphNode, name: &'a str) -> &'a str {
    let Some(op) = calculation(node) else {
        return name;
    };
    op.inputs
        .iter()
        .find(|i| i.port == name)
        .map_or(name, |i| i.label)
}

fn depth_of(
    graph: &NodeGraph,
    id: &str,
    guard: usize,
    memo: &mut BTreeMap<String, usize>,
) -> usize {
    if let Some(&d) = memo.get(id) {
        return d;
    }
    let mut d = 0usize;
    if guard < graph.nodes.len() {
        for w in &graph.wires {
            if w.to.node == id
                && let Some(from) = node_of(graph, &w.from.node)
                && !(from.node_type == "output.build" && w.from.port != "units")
            {
                d = d.max(depth_of(graph, &w.from.node, guard + 1, memo) + 1);
            }
        }
    }
    memo.insert(id.to_owned(), d);
    d
}

/// Assigns left-to-right column positions to every unpositioned node while keeping authored positions.
pub fn laid_out_graph(mut graph: NodeGraph) -> NodeGraph {
    let snapshot = graph.clone();
    let mut memo = BTreeMap::new();
    let mut bottom: BTreeMap<usize, f64> = BTreeMap::new();
    for node in &mut graph.nodes {
        let column = depth_of(&snapshot, &node.id, 0, &mut memo);
        if node.at.is_some() {
            continue;
        }
        let y = bottom.entry(column).or_insert(MARGIN);
        node.at = Some((MARGIN + COLUMN * (column as f64), *y));
        *y += height_of(&snapshot, node) + GAP;
    }
    graph
}

/// Picks an unused valid graph name derived from `base` (`"base"`, `"base 2"`, ...).
pub fn free_graph_name(document: &SubtitleDocument, base: &str) -> String {
    let mut effective_base = base;
    let mut name = base.to_owned();
    let mut n = 2u32;
    while !is_graph_name(&name) || named_graph(document, &name, None) {
        if !is_graph_name(effective_base) {
            effective_base = "graph";
        }
        name = format!("{effective_base} {n}");
        n += 1;
    }
    name
}

fn first_karaoke_style(document: &SubtitleDocument) -> String {
    let every_style = NodeGraph {
        all_styles: true,
        ..NodeGraph::default()
    };
    let lines = graph_candidates(document, "", &every_style);
    let style = lines.first().map_or(&b"Default"[..], |line| &line.style);
    String::from_utf8_lossy(style).into_owned()
}

fn run_on_graph_line<F>(
    session: &mut DocumentSession,
    graph_line_id: LineId,
    command_name: &str,
    change: F,
) -> Result<(), CommandRefusal>
where
    F: FnOnce(&mut SubtitleDocument) -> bool,
{
    let touches = BTreeSet::from([graph_line_id]);
    let cmd = Command::new(
        command_name.as_bytes().to_vec(),
        session.revision(),
        touches,
        false,
        move |doc: &mut SubtitleDocument| {
            let Some(existing) = doc.line(graph_line_id) else {
                return false;
            };
            if graph_name_of(existing).is_none() {
                return false;
            }
            change(doc)
        },
    );
    session.run(cmd)
}

/// Inserts a new `graph <name>` comment line into `session` as one undo step.
pub fn add_graph(
    session: &mut DocumentSession,
    name: &str,
    style: &str,
    graph: &NodeGraph,
    command_name: Option<&str>,
) -> Result<LineId, CommandRefusal> {
    if !is_graph_name(name) || named_graph(session.document(), name, None) {
        return Err(CommandRefusal::Invalid);
    }
    if runs_its_own_graphs(session.document()) {
        let command_name = command_name.unwrap_or("New graph");
        return add_block(session, name, style, graph, command_name);
    }
    let new_line = SharedLine::new(graph_line(name, style, graph));
    let mut added: Option<LineId> = None;
    let cmd = Command::new(
        command_name.unwrap_or("New graph").as_bytes().to_vec(),
        session.revision(),
        BTreeSet::new(),
        false,
        |doc: &mut SubtitleDocument| {
            let graphs = document_graphs(doc);
            let first_line = doc.lines().next().map(|l| l.id);
            added = if let Some(last_graph) = graphs.last() {
                doc.insert_line_after(last_graph.line, &new_line)
            } else if let Some(first) = first_line {
                doc.insert_line_before(first, &new_line)
            } else {
                doc.append_line(&new_line)
            };
            added.is_some()
        },
    );
    session.run(cmd)?;
    added.ok_or(CommandRefusal::Invalid)
}

/// Replaces the JSON body of `graph_line_id` as one undo step (`"Edit graph"`).
pub fn edit_graph(
    session: &mut DocumentSession,
    graph_line_id: LineId,
    graph: &NodeGraph,
) -> Result<(), CommandRefusal> {
    if let Some(block) = graph_block(session.document(), graph_line_id) {
        let body = graph_body(graph);
        if block.body == body {
            return Ok(());
        }
        let needs_style = !graph.all_styles && block.style.is_none();
        let style = needs_style.then(|| {
            let shown = first_karaoke_style(session.document());
            stored_style(session.document(), &shown)
        });
        return edit_block(session, graph_line_id, "Edit graph", |block| {
            block.body = body;
            if style.is_some() {
                block.style = style;
            }
        });
    }
    let text = graph_text(graph).into_bytes();
    let unchanged = session.draft_line() != Some(graph_line_id)
        && session
            .document()
            .line(graph_line_id)
            .is_some_and(|line| graph_name_of(line).is_some() && line.text == text);
    if unchanged {
        return Ok(());
    }
    run_on_graph_line(session, graph_line_id, "Edit graph", |doc| {
        let Some(existing) = doc.line(graph_line_id) else {
            return false;
        };
        if existing.text == text {
            return true;
        }
        let mut updated: Line = (**existing).clone();
        updated.text = text;
        doc.replace_line(SharedLine::new(updated))
    })
}

/// Changes the Style of `graph_line_id` as one undo step (`"Edit graph"`).
pub fn set_graph_style(
    session: &mut DocumentSession,
    graph_line_id: LineId,
    style: &str,
) -> Result<(), CommandRefusal> {
    if graph_block(session.document(), graph_line_id).is_some() {
        let style = stored_style(session.document(), style);
        return edit_block(session, graph_line_id, "Edit graph", |block| {
            block.style = Some(style);
        });
    }
    let style_bytes = style.as_bytes().to_vec();
    run_on_graph_line(session, graph_line_id, "Edit graph", |doc| {
        let Some(existing) = doc.line(graph_line_id) else {
            return false;
        };
        let mut updated: Line = (**existing).clone();
        updated.style = style_bytes.into();
        doc.replace_line(SharedLine::new(updated))
    })
}

/// Renames `graph_line_id` and updates every `fx <old>` generated line to `fx <new>` in one undo step.
pub fn rename_graph(
    session: &mut DocumentSession,
    graph_line_id: LineId,
    name: &str,
) -> Result<(), CommandRefusal> {
    if !is_graph_name(name) || named_graph(session.document(), name, Some(graph_line_id)) {
        return Err(CommandRefusal::Invalid);
    }
    if graph_block(session.document(), graph_line_id).is_some() {
        return edit_block(session, graph_line_id, "Rename graph", |block| {
            block.name = name.to_owned();
        });
    }
    let new_effect = format!("graph {name}").into_bytes();
    let new_gen_effect = generated_effect(name).into_bytes();
    run_on_graph_line(session, graph_line_id, "Rename graph", |doc| {
        let Some(existing) = doc.line(graph_line_id) else {
            return false;
        };
        let Some(old_name) = graph_name_of(existing) else {
            return false;
        };
        let generated_ids: Vec<LineId> = doc
            .lines()
            .filter(|l| is_generated_by(l, &old_name))
            .map(|l| l.id)
            .collect();

        let mut updated: Line = (**existing).clone();
        updated.effect = new_effect;
        let mut ok = doc.replace_line(SharedLine::new(updated));
        for id in generated_ids {
            if let Some(gen_line) = doc.line(id) {
                let mut g: Line = (**gen_line).clone();
                g.effect = new_gen_effect.clone();
                ok = ok && doc.replace_line(SharedLine::new(g));
            }
        }
        ok
    })
}

/// Removes `graph_line_id` and every `fx <name>` line it generated in one undo step.
pub fn delete_graph(
    session: &mut DocumentSession,
    graph_line_id: LineId,
) -> Result<(), CommandRefusal> {
    if graph_block(session.document(), graph_line_id).is_some() {
        return delete_block(session, graph_line_id);
    }
    run_on_graph_line(session, graph_line_id, "Delete graph", |doc| {
        let Some(existing) = doc.line(graph_line_id) else {
            return false;
        };
        let Some(name) = graph_name_of(existing) else {
            return false;
        };
        doc.remove_lines_if(|line| line.id == graph_line_id || is_generated_by(line, &name));
        true
    })
}
