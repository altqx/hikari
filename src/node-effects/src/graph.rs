use std::collections::{BTreeMap, BTreeSet, HashMap};

use hikari_ass::ass_time_text;
use hikari_document::SubtitleDocument;
use hikari_subtitle::{DocumentTime, IntField, Line, LineId, TimeField};
use serde_json::{Map, Value, json};

use crate::catalogue::{
    PortSpec, PortType, field_spec, node_spec, plugin_node_problem, port_type_named,
};
use crate::graph_blocks::hss_graphs;
use crate::tags::{node_tag_port_type, node_tag_spec};

/// Add-only node-effect graph JSON format version.
pub const NODE_GRAPH_FORMAT: i32 = 1;

pub(crate) const MAX_GROUP_DEPTH: usize = 32;

/// Returns whether `id` uses only ASCII letters, digits, `_`, and `-`.
pub fn is_node_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// One node instance inside a [`NodeGraph`].
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    pub id: String,
    pub node_type: String,
    pub fields: Value,
    pub at: Option<(f64, f64)>,
    pub bypass: bool,
    pub collapsed: bool,
    pub shown: Vec<String>,
}

impl GraphNode {
    pub fn new(id: impl Into<String>, node_type: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            node_type: node_type.into(),
            fields: Value::Object(Map::new()),
            at: None,
            bypass: false,
            collapsed: false,
            shown: Vec::new(),
        }
    }
}

/// One endpoint (`node.port`) of a [`GraphWire`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GraphEnd {
    pub node: String,
    pub port: String,
}

impl GraphEnd {
    pub fn new(node: impl Into<String>, port: impl Into<String>) -> Self {
        Self {
            node: node.into(),
            port: port.into(),
        }
    }
}

/// Directed wire from an output port to an input port, with optional canvas reroute points.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphWire {
    pub from: GraphEnd,
    pub to: GraphEnd,
    pub via: Vec<(f64, f64)>,
}

impl GraphWire {
    pub fn new(from: GraphEnd, to: GraphEnd) -> Self {
        Self {
            from,
            to,
            via: Vec::new(),
        }
    }
}

/// Visual backdrop frame grouping nodes on the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphFrame {
    pub title: String,
    pub at: (f64, f64),
    pub size: (f64, f64),
}

/// Serializable reference to a subtitle Line stored in `sources` or `skip`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphLineRef {
    /// The id of the Line or karaoke block in a `.hss`. Where it is given, only it decides.
    pub id: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub style: Option<String>,
    pub text: Option<String>,
}

/// Whether a graph runs on karaoke lines of its style or explicitly selected lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GraphTarget {
    #[default]
    Karaoke,
    Lines,
}

/// Complete node-effect graph stored in a `graph <name>` comment line or library JSON file.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeGraph {
    pub format: i32,
    pub seed: i64,
    pub all_styles: bool,
    pub target: GraphTarget,
    pub nodes: Vec<GraphNode>,
    pub wires: Vec<GraphWire>,
    pub sources: Vec<GraphLineRef>,
    pub skip: Vec<GraphLineRef>,
    pub frames: Vec<GraphFrame>,
}

impl Default for NodeGraph {
    fn default() -> Self {
        Self {
            format: NODE_GRAPH_FORMAT,
            seed: 0,
            all_styles: false,
            target: GraphTarget::Karaoke,
            nodes: Vec::new(),
            wires: Vec::new(),
            sources: Vec::new(),
            skip: Vec::new(),
            frames: Vec::new(),
        }
    }
}

/// Parse or validation diagnostic tied to a node and optional port/field name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphProblem {
    pub node: String,
    pub port: String,
    pub message: String,
}

impl GraphProblem {
    pub fn new(
        node: impl Into<String>,
        port: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            node: node.into(),
            port: port.into(),
            message: message.into(),
        }
    }
}

/// Resolved input and output ports of a [`GraphNode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodePorts {
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
}

/// Pass-through mapping for one output of a bypassed node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BypassPass {
    pub output: String,
    pub input: Option<String>,
}

/// Resolved document line ids matching [`GraphLineRef`] entries, plus missing count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedLineRefs {
    pub lines: Vec<LineId>,
    pub missing: usize,
}

/// One `graph <name>` comment line discovered inside a [`SubtitleDocument`].
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentGraph {
    pub line: LineId,
    pub name: String,
    pub style: String,
    pub graph: Result<NodeGraph, GraphProblem>,
}

fn end_text(end: &GraphEnd) -> String {
    format!("{}.{}", end.node, end.port)
}

fn end_of(text: &str) -> Option<GraphEnd> {
    let dot = text.find('.')?;
    if dot == 0 || dot + 1 == text.len() {
        return None;
    }
    Some(GraphEnd::new(&text[..dot], &text[dot + 1..]))
}

fn pair_of(value: Option<&Value>) -> Option<(f64, f64)> {
    let arr = value?.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let x = arr[0].as_f64().filter(|n| n.is_finite())?;
    let y = arr[1].as_f64().filter(|n| n.is_finite())?;
    Some((x, y))
}

fn pair_json(pair: (f64, f64)) -> Value {
    json!([number_json(pair.0), number_json(pair.1)])
}

fn number_json(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9_007_199_254_740_992.0 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

fn first_unknown_key<'a>(object: &'a Map<String, Value>, allowed: &[&str]) -> Option<&'a str> {
    object
        .keys()
        .find(|k| !allowed.contains(&k.as_str()))
        .map(String::as_str)
}

fn node_of(value: &Value, index: usize) -> Result<GraphNode, GraphProblem> {
    let where_str = format!("nodes[{index}]");
    let Some(obj) = value.as_object() else {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} is not an object"),
        ));
    };
    let id_val = obj.get("id");
    let name = id_val
        .and_then(Value::as_str)
        .map_or_else(|| where_str.clone(), str::to_owned);
    if let Some(unknown) = first_unknown_key(
        obj,
        &["id", "type", "fields", "at", "bypass", "collapsed", "shown"],
    ) {
        return Err(GraphProblem::new(
            name,
            "",
            format!("has an unknown key \"{unknown}\""),
        ));
    }
    let Some(id) = id_val.and_then(Value::as_str) else {
        return Err(GraphProblem::new("", "", format!("{where_str} has no id")));
    };
    let Some(node_type) = obj.get("type").and_then(Value::as_str) else {
        return Err(GraphProblem::new(name, "", "has no type"));
    };
    let mut node = GraphNode::new(id, node_type);
    if let Some(fields) = obj.get("fields") {
        if !fields.is_object() {
            return Err(GraphProblem::new(name, "", "fields is not an object"));
        }
        node.fields = fields.clone();
    }
    if let Some(at_val) = obj.get("at") {
        let Some(pair) = pair_of(Some(at_val)) else {
            return Err(GraphProblem::new(name, "", "at is not [x, y]"));
        };
        node.at = Some(pair);
    }
    for (key, slot) in [
        ("bypass", &mut node.bypass),
        ("collapsed", &mut node.collapsed),
    ] {
        if let Some(v) = obj.get(key) {
            let Some(flag) = v.as_bool() else {
                return Err(GraphProblem::new(
                    name,
                    "",
                    format!("{key} is not true or false"),
                ));
            };
            *slot = flag;
        }
    }
    if let Some(shown) = obj.get("shown") {
        let Some(arr) = shown.as_array() else {
            return Err(GraphProblem::new(
                name,
                "",
                "shown is not a list of input names",
            ));
        };
        for item in arr {
            let Some(input) = item.as_str().filter(|s| !s.is_empty()) else {
                return Err(GraphProblem::new(
                    name,
                    "",
                    "shown is not a list of input names",
                ));
            };
            if node.shown.iter().any(|existing| existing == input) {
                return Err(GraphProblem::new(
                    name,
                    "",
                    format!("shown names \"{input}\" twice"),
                ));
            }
            node.shown.push(input.to_owned());
        }
    }
    Ok(node)
}

fn wire_of(value: &Value, index: usize) -> Result<GraphWire, GraphProblem> {
    let where_str = format!("wires[{index}]");
    let Some(obj) = value.as_object() else {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} is not {{\"from\", \"to\"}}"),
        ));
    };
    if first_unknown_key(obj, &["from", "to", "via"]).is_some() {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} is not {{\"from\", \"to\"}}"),
        ));
    }
    let a = obj.get("from").and_then(Value::as_str).and_then(end_of);
    let b = obj.get("to").and_then(Value::as_str).and_then(end_of);
    let (Some(from), Some(to)) = (a, b) else {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} needs \"from\" and \"to\" as \"node.port\""),
        ));
    };
    let mut wire = GraphWire::new(from, to);
    if let Some(via) = obj.get("via") {
        let Some(arr) = via.as_array() else {
            return Err(GraphProblem::new(
                "",
                "",
                format!("{where_str} has via that is not a list of [x, y]"),
            ));
        };
        for point in arr {
            let Some(pair) = pair_of(Some(point)) else {
                return Err(GraphProblem::new(
                    "",
                    "",
                    format!("{where_str} has via that is not a list of [x, y]"),
                ));
            };
            wire.via.push(pair);
        }
    }
    Ok(wire)
}

fn frame_of(value: &Value, index: usize) -> Result<GraphFrame, GraphProblem> {
    let where_str = format!("frames[{index}]");
    let Some(obj) = value.as_object() else {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} is not {{\"title\", \"at\", \"size\"}}"),
        ));
    };
    if first_unknown_key(obj, &["title", "at", "size"]).is_some() {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} is not {{\"title\", \"at\", \"size\"}}"),
        ));
    }
    let title = obj.get("title").and_then(Value::as_str);
    let at = pair_of(obj.get("at"));
    let size = pair_of(obj.get("size"));
    let (Some(title), Some(at), Some(size)) = (title, at, size) else {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} needs a title, \"at\" as [x, y] and \"size\" as [w, h] above 0"),
        ));
    };
    if size.0 <= 0.0 || size.1 <= 0.0 {
        return Err(GraphProblem::new(
            "",
            "",
            format!("{where_str} needs a title, \"at\" as [x, y] and \"size\" as [w, h] above 0"),
        ));
    }
    Ok(GraphFrame {
        title: title.to_owned(),
        at,
        size,
    })
}

fn refs_json(refs: &[GraphLineRef]) -> Value {
    let items: Vec<Value> = refs
        .iter()
        .map(|r| {
            let mut obj = Map::new();
            if let Some(v) = &r.id {
                obj.insert("id".to_owned(), json!(v));
            }
            if let Some(v) = &r.start {
                obj.insert("start".to_owned(), json!(v));
            }
            if let Some(v) = &r.end {
                obj.insert("end".to_owned(), json!(v));
            }
            if let Some(v) = &r.style {
                obj.insert("style".to_owned(), json!(v));
            }
            if let Some(v) = &r.text {
                obj.insert("text".to_owned(), json!(v));
            }
            Value::Object(obj)
        })
        .collect();
    Value::Array(items)
}

fn refs_of(value: &Value, key: &str) -> Result<Vec<GraphLineRef>, GraphProblem> {
    let Some(arr) = value.as_array() else {
        return Err(GraphProblem::new("", "", format!("{key} is not a list")));
    };
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let where_str = format!("{key}[{i}]");
        let Some(obj) = item.as_object() else {
            return Err(GraphProblem::new(
                "",
                "",
                format!("{where_str} is not an object"),
            ));
        };
        if let Some(unknown) = first_unknown_key(obj, &["id", "start", "end", "style", "text"]) {
            return Err(GraphProblem::new(
                "",
                "",
                format!("{where_str} has an unknown key \"{unknown}\""),
            ));
        }
        let mut r = GraphLineRef::default();
        for (part, slot) in [
            ("id", &mut r.id),
            ("start", &mut r.start),
            ("end", &mut r.end),
            ("style", &mut r.style),
            ("text", &mut r.text),
        ] {
            if let Some(v) = obj.get(part) {
                let Some(s) = v.as_str() else {
                    return Err(GraphProblem::new(
                        "",
                        "",
                        format!("{where_str}.{part} is not text"),
                    ));
                };
                *slot = Some(s.to_owned());
            }
        }
        out.push(r);
    }
    Ok(out)
}

fn text_hash(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Serializes `graph` into its canonical JSON object representation, omitting unused optional keys.
pub fn graph_json(graph: &NodeGraph) -> Value {
    let nodes: Vec<Value> = graph
        .nodes
        .iter()
        .map(|n| {
            let mut obj = Map::new();
            obj.insert("id".to_owned(), json!(n.id));
            obj.insert("type".to_owned(), json!(n.node_type));
            let fields = if let Some(map) = n.fields.as_object()
                && map.get("precision").and_then(Value::as_str) == Some("auto")
            {
                let mut trimmed = map.clone();
                trimmed.remove("precision");
                Value::Object(trimmed)
            } else {
                n.fields.clone()
            };
            obj.insert("fields".to_owned(), fields);
            if let Some(at) = n.at {
                obj.insert("at".to_owned(), pair_json(at));
            }
            if n.bypass {
                obj.insert("bypass".to_owned(), json!(true));
            }
            if n.collapsed {
                obj.insert("collapsed".to_owned(), json!(true));
            }
            if !n.shown.is_empty() {
                obj.insert("shown".to_owned(), json!(n.shown));
            }
            Value::Object(obj)
        })
        .collect();
    let wires: Vec<Value> = graph
        .wires
        .iter()
        .map(|w| {
            let mut obj = Map::new();
            obj.insert("from".to_owned(), json!(end_text(&w.from)));
            obj.insert("to".to_owned(), json!(end_text(&w.to)));
            if !w.via.is_empty() {
                let via: Vec<Value> = w.via.iter().copied().map(pair_json).collect();
                obj.insert("via".to_owned(), Value::Array(via));
            }
            Value::Object(obj)
        })
        .collect();

    let mut out = Map::new();
    out.insert("format".to_owned(), json!(graph.format));
    out.insert("seed".to_owned(), json!(graph.seed));
    if graph.all_styles {
        out.insert("allStyles".to_owned(), json!(true));
    }
    if graph.target == GraphTarget::Lines {
        out.insert("target".to_owned(), json!("lines"));
    }
    out.insert("nodes".to_owned(), Value::Array(nodes));
    out.insert("wires".to_owned(), Value::Array(wires));
    if !graph.sources.is_empty() {
        out.insert("sources".to_owned(), refs_json(&graph.sources));
    }
    if !graph.skip.is_empty() {
        out.insert("skip".to_owned(), refs_json(&graph.skip));
    }
    if !graph.frames.is_empty() {
        let frames: Vec<Value> = graph
            .frames
            .iter()
            .map(|f| {
                json!({
                    "title": f.title,
                    "at": pair_json(f.at),
                    "size": pair_json(f.size),
                })
            })
            .collect();
        out.insert("frames".to_owned(), Value::Array(frames));
    }
    Value::Object(out)
}

/// Parses a [`NodeGraph`] from a JSON value.
pub fn graph_from_json(value: &Value) -> Result<NodeGraph, GraphProblem> {
    let Some(obj) = value.as_object() else {
        return Err(GraphProblem::new("", "", "the graph is not a JSON object"));
    };
    if let Some(unknown) = first_unknown_key(
        obj,
        &[
            "format",
            "seed",
            "allStyles",
            "target",
            "nodes",
            "wires",
            "sources",
            "skip",
            "frames",
        ],
    ) {
        return Err(GraphProblem::new(
            "",
            "",
            format!("the graph has an unknown key \"{unknown}\""),
        ));
    }
    let Some(format_val) = obj.get("format").and_then(Value::as_i64) else {
        return Err(GraphProblem::new("", "", "the graph has no format number"));
    };
    if format_val < 1 {
        return Err(GraphProblem::new("", "", "the graph has no format number"));
    }
    if format_val > i64::from(NODE_GRAPH_FORMAT) {
        return Err(GraphProblem::new(
            "",
            "",
            format!("the graph needs a newer HikariSub (graph format {format_val})"),
        ));
    }
    let mut graph = NodeGraph {
        format: format_val as i32,
        ..NodeGraph::default()
    };
    if let Some(seed_val) = obj.get("seed") {
        let Some(seed) = seed_val.as_i64() else {
            return Err(GraphProblem::new(
                "",
                "",
                "the graph's seed is not an integer",
            ));
        };
        graph.seed = seed;
    }
    if let Some(all_val) = obj.get("allStyles") {
        let Some(flag) = all_val.as_bool() else {
            return Err(GraphProblem::new("", "", "allStyles is not true or false"));
        };
        graph.all_styles = flag;
    }
    if let Some(target_val) = obj.get("target") {
        match target_val.as_str() {
            Some("karaoke") => graph.target = GraphTarget::Karaoke,
            Some("lines") => graph.target = GraphTarget::Lines,
            _ => {
                return Err(GraphProblem::new(
                    "",
                    "",
                    "target is not \"karaoke\" or \"lines\"",
                ));
            }
        }
    }
    let Some(nodes_arr) = obj.get("nodes").and_then(Value::as_array) else {
        return Err(GraphProblem::new("", "", "the graph has no node list"));
    };
    for (i, item) in nodes_arr.iter().enumerate() {
        graph.nodes.push(node_of(item, i)?);
    }
    if let Some(wires_val) = obj.get("wires") {
        let Some(wires_arr) = wires_val.as_array() else {
            return Err(GraphProblem::new("", "", "wires is not a list"));
        };
        for (i, item) in wires_arr.iter().enumerate() {
            graph.wires.push(wire_of(item, i)?);
        }
    }
    if let Some(sources_val) = obj.get("sources") {
        graph.sources = refs_of(sources_val, "sources")?;
    }
    if let Some(skip_val) = obj.get("skip") {
        graph.skip = refs_of(skip_val, "skip")?;
    }
    if let Some(frames_val) = obj.get("frames") {
        let Some(frames_arr) = frames_val.as_array() else {
            return Err(GraphProblem::new("", "", "frames is not a list"));
        };
        for (i, item) in frames_arr.iter().enumerate() {
            graph.frames.push(frame_of(item, i)?);
        }
    }
    Ok(graph)
}

/// Serializes `graph` as compact single-line JSON for storage in a `graph <name>` comment line.
pub fn graph_text(graph: &NodeGraph) -> String {
    graph_json(graph).to_string()
}

/// Parses a [`NodeGraph`] from JSON text.
pub fn parse_graph(text: &str) -> Result<NodeGraph, GraphProblem> {
    let val: Value = serde_json::from_str(text)
        .map_err(|e| GraphProblem::new("", "", format!("the graph is not JSON ({e})")))?;
    graph_from_json(&val)
}

/// Returns a node's authored field value, or its catalogue default, or `Value::Null` when unknown.
pub fn node_field(node: &GraphNode, name: &str) -> Value {
    if let Some(val) = node.fields.as_object().and_then(|o| o.get(name)) {
        return val.clone();
    }
    if let Some(spec) = node_spec(&node.node_type)
        && let Some(f) = field_spec(&spec, name)
    {
        return f.fallback.clone();
    }
    Value::Null
}

fn ports_of(node: &GraphNode, field_name: &str) -> Result<Vec<PortSpec>, GraphProblem> {
    let list = node_field(node, field_name);
    let Some(arr) = list.as_array() else {
        return Err(GraphProblem::new(
            &node.id,
            field_name,
            "is not a list of ports",
        ));
    };
    let mut out: Vec<PortSpec> = Vec::with_capacity(arr.len());
    for entry in arr {
        let obj = entry.as_object();
        let name = obj
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let port_type = obj
            .and_then(|o| o.get("type"))
            .and_then(Value::as_str)
            .and_then(port_type_named)
            .filter(|t| *t != PortType::Any);
        let (Some(name), Some(port_type)) = (name, port_type) else {
            return Err(GraphProblem::new(
                &node.id,
                field_name,
                "needs each port as {\"name\", \"type\"} with a known type",
            ));
        };
        if out.iter().any(|p| p.name == name) {
            return Err(GraphProblem::new(
                &node.id,
                field_name,
                format!("names the port \"{name}\" twice"),
            ));
        }
        out.push(PortSpec::new(name, port_type));
    }
    Ok(out)
}

pub(crate) fn inner_graph(group: &GraphNode) -> Result<NodeGraph, GraphProblem> {
    let inner = node_field(group, "graph");
    let Some(obj) = inner.as_object() else {
        return Err(GraphProblem::new(&group.id, "graph", "is not an object"));
    };
    let mut whole = Map::new();
    whole.insert("format".to_owned(), json!(NODE_GRAPH_FORMAT));
    for (k, v) in obj {
        if k != "nodes" && k != "wires" && k != "frames" {
            return Err(GraphProblem::new(
                &group.id,
                "graph",
                format!("has an unknown key \"{k}\""),
            ));
        }
        whole.insert(k.clone(), v.clone());
    }
    graph_from_json(&Value::Object(whole)).map_err(|mut p| {
        p.node = if p.node.is_empty() {
            group.id.clone()
        } else {
            format!("{}/{}", group.id, p.node)
        };
        p
    })
}

/// Resolves a node's input and output ports, expanding dynamic ports for `values.choose`, `tags.tags`, `lua.code`, and groups.
pub fn node_ports(node: &GraphNode) -> Result<NodePorts, GraphProblem> {
    node_ports_depth(node, 0)
}

fn node_ports_depth(node: &GraphNode, depth: usize) -> Result<NodePorts, GraphProblem> {
    if depth > MAX_GROUP_DEPTH {
        return Err(GraphProblem::new(
            &node.id,
            "graph",
            "groups are nested too deeply",
        ));
    }
    let Some(spec) = node_spec(&node.node_type) else {
        let msg = plugin_node_problem(&node.node_type)
            .unwrap_or_else(|| format!("has the unknown type \"{}\"", node.node_type));
        return Err(GraphProblem::new(&node.id, "", msg));
    };
    let mut ports = NodePorts {
        inputs: spec.inputs,
        outputs: spec.outputs,
    };
    if !spec.dynamic_ports {
        return Ok(ports);
    }
    match node.node_type.as_str() {
        "values.choose" => {
            let val_type = node_field(node, "type");
            let port_type = match val_type.as_str() {
                Some("number") => PortType::Number,
                Some("text") => PortType::Text,
                Some("colour") => PortType::Colour,
                Some("alpha") => PortType::Alpha,
                Some("time") => PortType::Time,
                _ => {
                    return Err(GraphProblem::new(
                        &node.id,
                        "type",
                        "is not a type Choose offers",
                    ));
                }
            };
            ports.outputs = vec![PortSpec::new("value", port_type)];
        }
        "tags.tags" => {
            let rows = node_field(node, "tags");
            let Some(arr) = rows.as_array() else {
                return Err(GraphProblem::new(&node.id, "tags", "is not a list"));
            };
            let mut seen = BTreeSet::from(["before".to_owned()]);
            for row in arr {
                let Some(obj) = row.as_object() else {
                    return Err(GraphProblem::new(
                        &node.id,
                        "tags",
                        "holds a row that is not an object",
                    ));
                };
                let Some(tag_name) = obj
                    .get("tag")
                    .and_then(Value::as_str)
                    .filter(|name| node_tag_spec(name).is_some())
                else {
                    return Err(GraphProblem::new(&node.id, "tags", "holds an unknown tag"));
                };
                if let Some(as_input) = obj.get("input") {
                    let Some(flag) = as_input.as_bool() else {
                        return Err(GraphProblem::new(
                            &node.id,
                            "tags",
                            "has an input flag that is not true or false",
                        ));
                    };
                    if flag {
                        if !seen.insert(tag_name.to_owned()) {
                            return Err(GraphProblem::new(
                                &node.id,
                                tag_name,
                                "is shown as an input twice",
                            ));
                        }
                        ports
                            .inputs
                            .push(PortSpec::new(tag_name, node_tag_port_type(tag_name)));
                    }
                }
            }
        }
        "lua.code" => {
            ports.inputs = ports_of(node, "inputs")?;
            ports.outputs = ports_of(node, "outputs")?;
        }
        "groups.input" => {
            ports.outputs = ports_of(node, "ports")?;
        }
        "groups.output" => {
            ports.inputs = ports_of(node, "ports")?;
        }
        "groups.group" => {
            let inner = inner_graph(node)?;
            for n in &inner.nodes {
                if n.node_type != "groups.input" && n.node_type != "groups.output" {
                    continue;
                }
                let relay = node_ports_depth(n, depth + 1).map_err(|mut p| {
                    p.node = format!("{}/{}", node.id, p.node);
                    p
                })?;
                if n.node_type == "groups.input" {
                    ports.inputs = relay.outputs;
                } else {
                    ports.outputs = relay.inputs;
                }
            }
        }
        _ => {}
    }
    Ok(ports)
}

/// Computes which input each output of a bypassed node passes through (first input of matching type).
pub fn bypass_passes(node: &GraphNode) -> Vec<BypassPass> {
    let Ok(ports) = node_ports(node) else {
        return Vec::new();
    };
    ports
        .outputs
        .iter()
        .map(|output| {
            let input = ports
                .inputs
                .iter()
                .find(|i| i.port_type == output.port_type)
                .map(|i| i.name.clone());
            BypassPass {
                output: output.name.clone(),
                input,
            }
        })
        .collect()
}

fn collect_bypassed(graph: &NodeGraph, prefix: &str, depth: usize, out: &mut Vec<GraphNode>) {
    if depth > MAX_GROUP_DEPTH {
        return;
    }
    for node in &graph.nodes {
        if node.bypass {
            let mut copy = node.clone();
            copy.id = format!("{prefix}{}", node.id);
            out.push(copy);
        } else if node.node_type == "groups.group"
            && let Ok(inner) = inner_graph(node)
        {
            let next_prefix = format!("{prefix}{}/", node.id);
            collect_bypassed(&inner, &next_prefix, depth + 1, out);
        }
    }
}

/// Returns all bypassed nodes with flattened `<group>/` id prefixes (excluding nodes inside bypassed groups).
pub fn bypassed_nodes(graph: &NodeGraph) -> Vec<GraphNode> {
    let mut out = Vec::new();
    collect_bypassed(graph, "", 0, &mut out);
    out
}

#[derive(Default)]
struct Flat {
    nodes: Vec<GraphNode>,
    wires: Vec<GraphWire>,
    relays: BTreeSet<String>,
    bypassed: BTreeMap<String, Vec<BypassPass>>,
}

struct GroupRelays {
    input: String,
    output: String,
}

fn flatten_into(
    graph: &NodeGraph,
    prefix: &str,
    depth: usize,
    out: &mut Flat,
) -> Option<GraphProblem> {
    if depth > MAX_GROUP_DEPTH {
        return Some(GraphProblem::new(
            prefix.trim_end_matches('/'),
            "graph",
            "groups are nested too deeply",
        ));
    }
    let mut groups: BTreeMap<String, GroupRelays> = BTreeMap::new();
    for node in &graph.nodes {
        let id = format!("{prefix}{}", node.id);
        if node.bypass {
            out.bypassed.insert(id, bypass_passes(node));
            continue;
        }
        if node.node_type != "groups.group" {
            let mut copy = node.clone();
            copy.id = id.clone();
            if node.node_type == "groups.input" || node.node_type == "groups.output" {
                out.relays.insert(id);
            }
            out.nodes.push(copy);
            continue;
        }
        let inner = match inner_graph(node) {
            Ok(g) => g,
            Err(mut p) => {
                p.node = format!("{prefix}{}", p.node);
                return Some(p);
            }
        };
        let mut relays = GroupRelays {
            input: String::new(),
            output: String::new(),
        };
        for n in &inner.nodes {
            if n.node_type == "groups.input" {
                relays.input = format!("{id}/{}", n.id);
            } else if n.node_type == "groups.output" {
                relays.output = format!("{id}/{}", n.id);
            }
        }
        groups.insert(id.clone(), relays);
        let next_prefix = format!("{id}/");
        if let Some(problem) = flatten_into(&inner, &next_prefix, depth + 1, out) {
            return Some(problem);
        }
    }
    for wire in &graph.wires {
        let mut w = GraphWire::new(
            GraphEnd::new(format!("{prefix}{}", wire.from.node), &wire.from.port),
            GraphEnd::new(format!("{prefix}{}", wire.to.node), &wire.to.port),
        );
        if let Some(g) = groups.get(&w.to.node) {
            if g.input.is_empty() {
                continue;
            }
            w.to.node = g.input.clone();
        }
        if let Some(g) = groups.get(&w.from.node) {
            if g.output.is_empty() {
                continue;
            }
            w.from.node = g.output.clone();
        }
        out.wires.push(w);
    }
    None
}

/// Expands all groups into `<group id>/` prefixed nodes and wires, removing bypassed nodes via [`bypass_passes`].
pub fn flatten_graph(graph: &NodeGraph) -> Result<NodeGraph, GraphProblem> {
    let mut flat = Flat::default();
    if let Some(problem) = flatten_into(graph, "", 0, &mut flat) {
        return Err(problem);
    }
    let feeding = |input: &GraphEnd| -> Option<GraphEnd> {
        flat.wires
            .iter()
            .find(|w| w.to == *input)
            .map(|w| w.from.clone())
    };
    let passed_on = |output: &GraphEnd| -> Option<GraphEnd> {
        if let Some(passes) = flat.bypassed.get(&output.node) {
            let pass = passes.iter().find(|p| p.output == output.port)?;
            let in_port = pass.input.as_deref()?;
            feeding(&GraphEnd::new(&output.node, in_port))
        } else {
            feeding(output)
        }
    };
    let skipped = |node: &str| flat.relays.contains(node) || flat.bypassed.contains_key(node);

    let mut out = NodeGraph {
        format: graph.format,
        seed: graph.seed,
        all_styles: graph.all_styles,
        target: graph.target,
        ..NodeGraph::default()
    };
    for node in &flat.nodes {
        if !flat.relays.contains(&node.id) {
            out.nodes.push(node.clone());
        }
    }
    for wire in &flat.wires {
        if skipped(&wire.to.node) {
            continue;
        }
        let mut from = Some(wire.from.clone());
        let mut hops = 0usize;
        while let Some(cur) = from.clone() {
            if !skipped(&cur.node) {
                break;
            }
            if hops > flat.wires.len() {
                return Err(GraphProblem::new(
                    cur.node.clone(),
                    cur.port,
                    if flat.bypassed.contains_key(&cur.node) {
                        "is bypassed in a loop"
                    } else {
                        "is wired in a loop through groups"
                    },
                ));
            }
            from = passed_on(&cur);
            hops += 1;
        }
        if let Some(resolved_from) = from {
            out.wires
                .push(GraphWire::new(resolved_from, wire.to.clone()));
        }
    }
    Ok(out)
}

/// Validates a graph name for both `graph <name>` comment effects and `<name>.json` library files.
pub fn is_graph_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with(' ')
        || name.ends_with(' ')
        || name.ends_with('.')
        || name.contains("karaoke")
        || name.contains("Karaoke")
    {
        return false;
    }
    const FORBIDDEN: &[u8] = b",/\\:*?\"<>|";
    !name
        .bytes()
        .any(|b| FORBIDDEN.contains(&b) || b < 0x20 || b == 0x7f)
}

/// Extracts the graph name from a `Comment` line whose Effect starts with `"graph "`.
pub fn graph_name_of(line: &Line) -> Option<String> {
    if !line.comment {
        return None;
    }
    let rest = line.effect.strip_prefix(b"graph ")?;
    let trimmed = std::str::from_utf8(rest).ok()?.trim_matches(' ');
    is_graph_name(trimmed).then(|| trimmed.to_owned())
}

/// Returns the Effect string (`"fx <name>"`) stamped on lines generated by `graph_name`.
pub fn generated_effect(graph_name: &str) -> String {
    format!("fx {graph_name}")
}

/// Returns whether `line` is a dialogue line generated by `graph_name`.
pub fn is_generated_by(line: &Line, graph_name: &str) -> bool {
    !line.comment && line.effect == generated_effect(graph_name).as_bytes()
}

/// Builds a `Comment` line storing `graph` under `graph <name>` with the given `style`.
pub fn graph_line(name: &str, style: &str, graph: &NodeGraph) -> Line {
    let zero_time = TimeField {
        lexeme: ass_time_text(0).into_bytes(),
        value: DocumentTime::from_microseconds(0),
    };
    let zero_int = IntField {
        lexeme: b"0".to_vec(),
        value: 0,
    };
    Line {
        comment: true,
        layer: zero_int.clone(),
        start: zero_time.clone(),
        end: zero_time,
        style: style.as_bytes().to_vec(),
        margin_left: zero_int.clone(),
        margin_right: zero_int.clone(),
        margin_vertical: zero_int,
        effect: format!("graph {name}").into_bytes(),
        text: graph_text(graph).into_bytes(),
        ..Line::default()
    }
}

/// Builds a serializable [`GraphLineRef`] from a subtitle [`Line`].
pub fn line_ref(line: &Line) -> GraphLineRef {
    GraphLineRef {
        id: None,
        start: Some(ass_time_text(line.start.value.microseconds() / 1000)),
        end: Some(ass_time_text(line.end.value.microseconds() / 1000)),
        style: Some(String::from_utf8_lossy(&line.style).into_owned()),
        text: Some(text_hash(&line.text)),
    }
}

/// Matches serialized `refs` to `candidates`: exact `(start, end, style, text)` first, then `(start, style)`.
pub fn resolve_line_refs(candidates: &[&Line], refs: &[GraphLineRef]) -> ResolvedLineRefs {
    resolve_line_refs_with(candidates, refs, &|_| None)
}

/// [`resolve_line_refs`], where `id_of` gives the ids that references with one are matched by.
pub fn resolve_line_refs_with(
    candidates: &[&Line],
    refs: &[GraphLineRef],
    id_of: &dyn Fn(LineId) -> Option<String>,
) -> ResolvedLineRefs {
    let own: Vec<GraphLineRef> = candidates.iter().map(|l| line_ref(l)).collect();
    let mut taken = vec![false; candidates.len()];
    let mut found: Vec<Option<LineId>> = vec![None; refs.len()];

    if refs.iter().any(|r| r.id.is_some()) {
        let ids = candidates.iter().enumerate();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        for (c_idx, id) in ids.filter_map(|(c_idx, line)| Some((c_idx, id_of(line.id)?))) {
            by_id.entry(id).or_insert(c_idx);
        }
        for (r_idx, r) in refs.iter().enumerate() {
            if let Some(&c_idx) = r.id.as_ref().and_then(|id| by_id.get(id)) {
                taken[c_idx] = true;
                found[r_idx] = Some(candidates[c_idx].id);
            }
        }
    }
    for (r_idx, r) in refs.iter().enumerate() {
        for (c_idx, o) in own.iter().enumerate() {
            if !taken[c_idx] && r == o {
                taken[c_idx] = true;
                found[r_idx] = Some(candidates[c_idx].id);
                break;
            }
        }
    }
    for (r_idx, r) in refs.iter().enumerate() {
        if found[r_idx].is_some() || r.id.is_some() {
            continue;
        }
        for (c_idx, o) in own.iter().enumerate() {
            if !taken[c_idx] && r.start.is_some() && r.start == o.start && r.style == o.style {
                taken[c_idx] = true;
                found[r_idx] = Some(candidates[c_idx].id);
                break;
            }
        }
    }

    let mut out = ResolvedLineRefs::default();
    for id in found {
        if let Some(line_id) = id {
            out.lines.push(line_id);
        } else {
            out.missing += 1;
        }
    }
    out
}

/// Returns every `graph <name>` comment line found in `document` in document order, or every `[graph]` block of a `.hss`.
pub fn document_graphs(document: &SubtitleDocument) -> Vec<DocumentGraph> {
    if let Some(graphs) = hss_graphs(document) {
        return graphs;
    }
    let mut out = Vec::new();
    for shared in document.lines() {
        let line: &Line = shared;
        if let Some(name) = graph_name_of(line) {
            let style = String::from_utf8_lossy(&line.style).into_owned();
            let text = String::from_utf8_lossy(&line.text);
            out.push(DocumentGraph {
                line: line.id,
                name,
                style,
                graph: parse_graph(&text),
            });
        }
    }
    out
}
