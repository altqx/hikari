use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::catalogue::{
    FieldKind, FieldSpec, field_spec, node_spec, plugin_node_problem, plugin_of_node_type,
    port_type_name, port_types_connect,
};
use crate::graph::{
    GraphEnd, GraphNode, GraphProblem, GraphWire, MAX_GROUP_DEPTH, NODE_GRAPH_FORMAT, NodeGraph,
    NodePorts, flatten_graph, graph_from_json, is_node_id, node_field, node_ports,
};
use crate::image_source::{ImageLoadError, parse_image_file_field, validate_relative_image_path};
use crate::tags::{is_hex_colour, is_whole_number, node_tag_spec, node_tag_value_problem};

const LOOP_NODES: &[&str] = &[
    "units.repeat",
    "units.frames",
    "units.clip_gradient",
    "units.array",
    "units.particles",
    "units.texture_levels",
    "units.highlights",
    "units.inline_fx",
];

const LUA_TYPES: &[&str] = &[
    "Number", "Text", "Colour", "Alpha", "Time", "Point", "Bool", "Tags",
];

fn is_loop_node(node_type: &str) -> bool {
    LOOP_NODES.contains(&node_type)
}

fn is_domain_node(node: &GraphNode) -> bool {
    node.node_type == "units.for_each" || is_loop_node(&node.node_type)
}

fn needs_units(node_type: &str) -> bool {
    is_loop_node(node_type)
        || node_type == "text.join"
        || node_type == "output.build"
        || node_type == "output.emit"
        || node_type == "drawings.trace"
}

fn texture_ports(node_type: &str) -> &'static [&'static str] {
    match node_type {
        "units.texture_levels" | "textures.sample" | "textures.adjust" | "drawings.trace" => {
            &["texture"]
        }
        "textures.mix" => &["a", "b"],
        _ => &[],
    }
}

fn source_stage(node: &GraphNode, port: &str) -> u8 {
    u8::from(node.node_type == "output.build" && port == "units")
}

fn target_stage(node: &GraphNode, port: &str) -> u8 {
    u8::from(node.node_type == "output.build" && port != "units")
}

fn field_problem(f: &FieldSpec, value: &Value) -> Option<String> {
    if value.is_null()
        && f.fallback.is_null()
        && matches!(f.kind, FieldKind::Time | FieldKind::Number)
    {
        return None;
    }
    let ranged = |v: f64| -> Option<String> {
        if !v.is_finite() {
            return Some("is not a finite number".to_owned());
        }
        if f.minimum.is_some_and(|min| v < min) {
            return Some("is below its minimum".to_owned());
        }
        if f.maximum.is_some_and(|max| v > max) {
            return Some("is above its maximum".to_owned());
        }
        None
    };
    match f.kind {
        FieldKind::Number | FieldKind::Time => {
            let Some(v) = value.as_f64() else {
                return Some("is not a number".to_owned());
            };
            ranged(v)
        }
        FieldKind::Integer => {
            if !is_whole_number(value) {
                return Some("is not a whole number".to_owned());
            }
            ranged(value.as_f64().unwrap_or(0.0))
        }
        FieldKind::Alpha => {
            let v = value.as_f64().unwrap_or(-1.0);
            if !is_whole_number(value) || !(0.0..=255.0).contains(&v) {
                return Some("is not an alpha from 0 to 255".to_owned());
            }
            None
        }
        FieldKind::Text => (!value.is_string()).then(|| "is not text".to_owned()),
        FieldKind::Bool => (!value.is_boolean()).then(|| "is not true or false".to_owned()),
        FieldKind::Colour => {
            (!is_hex_colour(value)).then(|| "is not a colour as #RRGGBB".to_owned())
        }
        FieldKind::Point => {
            let ok = value
                .as_array()
                .is_some_and(|arr| arr.len() == 2 && arr[0].is_number() && arr[1].is_number());
            (!ok).then(|| "is not a point as [x, y]".to_owned())
        }
        FieldKind::Choice => {
            let ok = value
                .as_str()
                .is_some_and(|s| f.choices.iter().any(|c| c == s));
            (!ok).then(|| "is not one of its choices".to_owned())
        }
        FieldKind::List | FieldKind::Ports => {
            (!value.is_array()).then(|| "is not a list".to_owned())
        }
        FieldKind::Graph => (!value.is_object()).then(|| "is not a graph object".to_owned()),
    }
}

fn list_problem(node: &GraphNode) -> Option<String> {
    match node.node_type.as_str() {
        "colours.gradient" | "units.clip_gradient" | "units.texture_levels" => {
            let stops = node_field(node, "colours");
            let arr = stops.as_array()?;
            if arr.is_empty() {
                return Some("has no colour".to_owned());
            }
            if arr.iter().any(|stop| !is_hex_colour(stop)) {
                return Some("holds a value that is not a colour as #RRGGBB".to_owned());
            }
            None
        }
        "tags.tag" => {
            let fade = node.fields.as_object().and_then(|o| o.get("fade"))?;
            let spec = node_tag_spec("fade")?;
            node_tag_value_problem(spec, fade)
        }
        "tags.tags" => {
            let rows = node_field(node, "tags");
            let arr = rows.as_array()?;
            for row in arr {
                let Some(obj) = row.as_object() else {
                    return Some("holds a row that is not an object".to_owned());
                };
                for k in obj.keys() {
                    if k != "tag" && k != "value" && k != "input" {
                        return Some(format!("has an unknown key \"{k}\""));
                    }
                }
                let Some(tag_name) = obj.get("tag").and_then(Value::as_str) else {
                    return Some("holds a row without a tag".to_owned());
                };
                let Some(spec) = node_tag_spec(tag_name) else {
                    return Some(format!("holds an unknown tag \"{tag_name}\""));
                };
                if let Some(as_input) = obj.get("input")
                    && !as_input.is_boolean()
                {
                    return Some("has an input flag that is not true or false".to_owned());
                }
                let Some(val) = obj.get("value") else {
                    if obj.get("input").and_then(Value::as_bool) == Some(true) {
                        continue;
                    }
                    return Some("holds a row without a value".to_owned());
                };
                if let Some(why) = node_tag_value_problem(spec, val) {
                    return Some(format!("{tag_name} {why}"));
                }
            }
            None
        }
        "values.choose" => {
            let values = node_field(node, "values");
            let val_type = node_field(node, "type");
            let arr = values.as_array()?;
            if arr.is_empty() {
                return Some("has no value".to_owned());
            }
            let t = val_type.as_str().unwrap_or("");
            for v in arr {
                let ok = match t {
                    "text" => v.is_string(),
                    "colour" => is_hex_colour(v),
                    "alpha" => {
                        is_whole_number(v) && v.as_f64().is_some_and(|n| (0.0..=255.0).contains(&n))
                    }
                    _ => v.as_f64().is_some_and(f64::is_finite),
                };
                if !ok {
                    return Some("holds a value that is not of its type".to_owned());
                }
            }
            None
        }
        _ => None,
    }
}

fn check_level(
    graph: &NodeGraph,
    prefix: &str,
    in_group: bool,
    depth: usize,
    problems: &mut Vec<GraphProblem>,
) {
    if depth > MAX_GROUP_DEPTH {
        problems.push(GraphProblem::new(
            prefix.trim_end_matches('/'),
            "graph",
            "groups are nested too deeply",
        ));
        return;
    }
    let mut by_id: BTreeMap<&str, &GraphNode> = BTreeMap::new();
    let mut ports: BTreeMap<&str, NodePorts> = BTreeMap::new();
    let mut group_inputs = 0u32;
    let mut group_outputs = 0u32;

    for node in &graph.nodes {
        let id = format!("{prefix}{}", node.id);
        if !is_node_id(&node.id) {
            problems.push(GraphProblem::new(
                id,
                "",
                "has an id that is not letters, digits, '_' and '-'",
            ));
            continue;
        }
        if by_id.insert(node.id.as_str(), node).is_some() {
            problems.push(GraphProblem::new(id, "", "has an id another node has"));
            continue;
        }
        if node.bypass {
            if let Ok(resolved) = node_ports(node) {
                ports.insert(node.id.as_str(), resolved);
            }
            continue;
        }
        let Some(spec) = node_spec(&node.node_type) else {
            let msg = plugin_node_problem(&node.node_type)
                .unwrap_or_else(|| format!("has the unknown type \"{}\"", node.node_type));
            problems.push(GraphProblem::new(id, "", msg));
            continue;
        };
        let mut fields_ok = true;
        if let Some(obj) = node.fields.as_object() {
            for (k, v) in obj {
                let f = field_spec(&spec, k);
                if f.is_none() && plugin_of_node_type(&node.node_type).is_some() {
                    continue;
                }
                match f {
                    None => {
                        problems.push(GraphProblem::new(
                            &id,
                            k,
                            format!("is not a field of {}", spec.id),
                        ));
                        fields_ok = false;
                    }
                    Some(f) => {
                        if let Some(why) = field_problem(f, v) {
                            problems.push(GraphProblem::new(&id, k, why));
                            fields_ok = false;
                        }
                    }
                }
            }
        }
        if !fields_ok {
            continue;
        }
        if let Some(why) = list_problem(node) {
            let port_name = match node.node_type.as_str() {
                "values.choose" => "values",
                "tags.tag" => "fade",
                "tags.tags" => "tags",
                _ => "colours",
            };
            problems.push(GraphProblem::new(&id, port_name, why));
        }
        if node.node_type == "groups.input" || node.node_type == "groups.output" {
            if !in_group {
                problems.push(GraphProblem::new(&id, "", "belongs inside a group"));
            }
            let count = if node.node_type == "groups.input" {
                group_inputs += 1;
                group_inputs
            } else {
                group_outputs += 1;
                group_outputs
            };
            if count > 1 {
                problems.push(GraphProblem::new(
                    &id,
                    "",
                    format!("is a second {} in one group", spec.id),
                ));
            }
        }
        if node.node_type == "lua.code"
            && node_field(node, "code").as_str().unwrap_or("").is_empty()
        {
            problems.push(GraphProblem::new(&id, "code", "is empty"));
        }
        if node.node_type == "textures.image" {
            let raw = node_field(node, "file");
            let (rel, _) = parse_image_file_field(raw.as_str().unwrap_or(""));
            if let Err(err) = validate_relative_image_path(rel) {
                let msg = match err {
                    ImageLoadError::Empty => "is empty",
                    ImageLoadError::AbsolutePath(_) => "must be a relative path",
                    _ => "is not a valid relative path",
                };
                problems.push(GraphProblem::new(&id, "file", msg));
            }
        }
        if node.node_type == "tags.move" && node_field(node, "mode").as_str() == Some("pieces") {
            let expr = node_field(node, "path_expression");
            let has_expr = expr.as_str().is_some_and(|s| !s.trim().is_empty());
            if !has_expr {
                let path = node_field(node, "path");
                if let Err(err) = parse_move_path(path.as_str().unwrap_or("")) {
                    problems.push(GraphProblem::new(&id, "path", err));
                }
            }
        }
        let resolved = match node_ports(node) {
            Ok(p) => p,
            Err(mut p) => {
                p.node = format!("{prefix}{}", p.node);
                problems.push(p);
                continue;
            }
        };
        if node.node_type == "lua.code" {
            for p in resolved.inputs.iter().chain(resolved.outputs.iter()) {
                if !LUA_TYPES.contains(&port_type_name(p.port_type)) {
                    problems.push(GraphProblem::new(
                        &id,
                        &p.name,
                        "is of a type Lua cannot take",
                    ));
                }
            }
        }
        if node.node_type == "groups.group" {
            let before = problems.len();
            let inner = node_field(node, "graph");
            let mut whole = Map::new();
            whole.insert("format".to_owned(), json!(NODE_GRAPH_FORMAT));
            if let Some(obj) = inner.as_object() {
                for (k, v) in obj {
                    whole.insert(k.clone(), v.clone());
                }
            }
            match graph_from_json(&Value::Object(whole)) {
                Err(mut p) => {
                    p.node = if p.node.is_empty() {
                        id.clone()
                    } else {
                        format!("{id}/{}", p.node)
                    };
                    problems.push(p);
                }
                Ok(graph_inside) => {
                    let next_prefix = format!("{id}/");
                    check_level(&graph_inside, &next_prefix, true, depth + 1, problems);
                }
            }
            if problems.len() != before {
                continue;
            }
        }
        ports.insert(node.id.as_str(), resolved);
    }

    let mut fed: BTreeSet<(&str, &str)> = BTreeSet::new();
    for w in &graph.wires {
        let to = format!("{prefix}{}", w.to.node);
        if !by_id.contains_key(w.from.node.as_str()) {
            problems.push(GraphProblem::new(
                to,
                &w.to.port,
                format!("is wired from the unknown node \"{prefix}{}\"", w.from.node),
            ));
            continue;
        }
        if !by_id.contains_key(w.to.node.as_str()) {
            problems.push(GraphProblem::new(
                format!("{prefix}{}", w.from.node),
                &w.from.port,
                format!("is wired to the unknown node \"{to}\""),
            ));
            continue;
        }
        let (Some(from_ports), Some(to_ports)) = (
            ports.get(w.from.node.as_str()),
            ports.get(w.to.node.as_str()),
        ) else {
            fed.insert((w.to.node.as_str(), w.to.port.as_str()));
            continue;
        };
        let Some(out_port) = from_ports.outputs.iter().find(|p| p.name == w.from.port) else {
            problems.push(GraphProblem::new(
                format!("{prefix}{}", w.from.node),
                &w.from.port,
                "is not an output",
            ));
            continue;
        };
        let Some(in_port) = to_ports.inputs.iter().find(|p| p.name == w.to.port) else {
            problems.push(GraphProblem::new(to, &w.to.port, "is not an input"));
            continue;
        };
        if !fed.insert((w.to.node.as_str(), w.to.port.as_str())) {
            problems.push(GraphProblem::new(&to, &w.to.port, "has a second wire"));
        }
        if !port_types_connect(out_port.port_type, in_port.port_type) {
            problems.push(GraphProblem::new(
                to,
                &w.to.port,
                format!(
                    "takes {}, not {}",
                    port_type_name(in_port.port_type),
                    port_type_name(out_port.port_type)
                ),
            ));
        }
    }

    for node in &graph.nodes {
        if node.bypass || !ports.contains_key(node.id.as_str()) {
            continue;
        }
        if needs_units(&node.node_type) && !fed.contains(&(node.id.as_str(), "units")) {
            problems.push(GraphProblem::new(
                format!("{prefix}{}", node.id),
                "units",
                "needs units wired in",
            ));
        }
        if node.node_type == "units.array"
            && node_field(node, "shape").as_str() == Some("path")
            && !fed.contains(&(node.id.as_str(), "path"))
        {
            problems.push(GraphProblem::new(
                format!("{prefix}{}", node.id),
                "path",
                "needs a drawing wired in for a path",
            ));
        }
    }
}

struct Flow<'a> {
    graph: &'a NodeGraph,
    by_id: BTreeMap<&'a str, &'a GraphNode>,
}

impl<'a> Flow<'a> {
    fn new(graph: &'a NodeGraph) -> Self {
        let by_id = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        Self { graph, by_id }
    }

    fn feeding(&self, node: &str, port: &str) -> Option<&'a GraphEnd> {
        self.graph
            .wires
            .iter()
            .find(|w| w.to.node == node && w.to.port == port)
            .map(|w| &w.from)
    }

    fn chain_from(&self, node: &str) -> BTreeSet<&'a str> {
        let mut chain = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut collapsed = false;
        let mut at = self.feeding(node, "units");
        while let Some(end) = at {
            if !seen.insert(end.node.as_str()) {
                break;
            }
            let Some(&src) = self.by_id.get(end.node.as_str()) else {
                break;
            };
            if src.node_type == "output.build" {
                if node_field(src, "per").as_str() != Some("unit") {
                    break;
                }
                collapsed = true;
            } else if !collapsed || src.node_type == "units.for_each" {
                chain.insert(src.id.as_str());
            }
            at = self.feeding(&src.id, "units");
        }
        chain
    }

    fn has_cycles(&self, problems: &mut Vec<GraphProblem>) -> bool {
        let mut state: BTreeMap<(&'a str, u8), u8> = BTreeMap::new();
        for node in &self.graph.nodes {
            if self.visit_cycle((node.id.as_str(), 0), &mut state, problems) {
                return true;
            }
            if node.node_type == "output.build"
                && self.visit_cycle((node.id.as_str(), 1), &mut state, problems)
            {
                return true;
            }
        }
        false
    }

    fn visit_cycle(
        &self,
        vertex: (&'a str, u8),
        state: &mut BTreeMap<(&'a str, u8), u8>,
        problems: &mut Vec<GraphProblem>,
    ) -> bool {
        match state.get(&vertex).copied().unwrap_or(0) {
            1 => {
                problems.push(GraphProblem::new(vertex.0, "", "is wired into a loop"));
                return true;
            }
            2 => return false,
            _ => {}
        }
        state.insert(vertex, 1);
        let Some(&node) = self.by_id.get(vertex.0) else {
            state.insert(vertex, 2);
            return false;
        };
        if vertex.1 == 1
            && node.node_type == "output.build"
            && self.visit_cycle((vertex.0, 0), state, problems)
        {
            return true;
        }
        for w in &self.graph.wires {
            if w.to.node != vertex.0 || target_stage(node, &w.to.port) != vertex.1 {
                continue;
            }
            if let Some(&from) = self.by_id.get(w.from.node.as_str())
                && self.visit_cycle(
                    (from.id.as_str(), source_stage(from, &w.from.port)),
                    state,
                    problems,
                )
            {
                return true;
            }
        }
        state.insert(vertex, 2);
        false
    }

    fn check_reads(
        &self,
        consumer: &'a str,
        port: &str,
        domain: &BTreeSet<&'a str>,
        seen: &mut BTreeSet<(String, String)>,
        problems: &mut Vec<GraphProblem>,
    ) {
        let Some(from) = self.feeding(consumer, port) else {
            return;
        };
        if from.port == "units" || !seen.insert((consumer.to_owned(), port.to_owned())) {
            return;
        }
        let Some(&source) = self.by_id.get(from.node.as_str()) else {
            return;
        };
        if is_domain_node(source) || source.node_type == "output.build" {
            if !domain.contains(source.id.as_str()) {
                problems.push(GraphProblem::new(
                    consumer,
                    port,
                    format!("reads {}.{} outside its units", source.id, from.port),
                ));
            }
            return;
        }
        if source.node_type == "text.join" {
            return;
        }
        if let Ok(ports) = node_ports(source) {
            for input in &ports.inputs {
                self.check_reads(&source.id, &input.name, domain, seen, problems);
            }
        }
    }

    fn check_scopes(&self, problems: &mut Vec<GraphProblem>) {
        for node in &self.graph.nodes {
            let own = matches!(
                node.node_type.as_str(),
                "output.emit" | "output.build" | "text.join"
            );
            if !own && !is_loop_node(&node.node_type) {
                continue;
            }
            let mut domain = self.chain_from(&node.id);
            if node.node_type == "output.build" {
                domain.insert(&node.id);
            }
            if let Ok(ports) = node_ports(node) {
                let mut seen = BTreeSet::new();
                for input in &ports.inputs {
                    if input.name != "units" {
                        self.check_reads(&node.id, &input.name, &domain, &mut seen, problems);
                    }
                }
            }
        }
    }
}

/// Returns whether `node` executes user Lua code (`lua.code` or `tags.move` pieces mode with `path_expression`).
pub fn is_lua_node(node: &GraphNode) -> bool {
    if node.node_type == "lua.code" {
        return true;
    }
    if node.node_type != "tags.move" || node_field(node, "mode").as_str() != Some("pieces") {
        return false;
    }
    node_field(node, "path_expression")
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
}

/// Whether a node of `graph`, at any depth, runs user Lua code. A graph that can't be read counts.
pub fn holds_lua(graph: &NodeGraph) -> bool {
    flatten_graph(graph).map_or(true, |flat| flat.nodes.iter().any(is_lua_node))
}

/// Parses a `tags.move` `path` field (`"x1, y1, x2, y2, ..."`), requiring at least two finite `(x, y)` points.
pub fn parse_move_path(text: &str) -> Result<Vec<(f64, f64)>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("needs at least two points as x1, y1, x2, y2…".to_owned());
    }
    let mut values = Vec::new();
    for raw_token in trimmed.split(',') {
        let token = raw_token.trim();
        if token.is_empty() {
            return Err("has an empty coordinate in the path".to_owned());
        }
        let num = token.strip_prefix('+').unwrap_or(token);
        let Ok(v) = num.parse::<f64>() else {
            return Err("has a coordinate that is not a finite number".to_owned());
        };
        if !v.is_finite() {
            return Err("has a coordinate that is not a finite number".to_owned());
        }
        values.push(v);
    }
    if values.len() < 4 || values.len() % 2 != 0 {
        return Err("needs at least two points as x1, y1, x2, y2…".to_owned());
    }
    Ok(values
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[x, y]| (x, y))
        .collect())
}

/// Returns whether adding `wire` (replacing any wire already feeding `wire.to`) creates a cycle,
/// treating `output.build` as two stages (`units -> piece_start/piece_end -> tags/text/drawing -> units`).
pub fn wire_makes_loop(graph: &NodeGraph, wire: &GraphWire) -> bool {
    let by_id: BTreeMap<&str, &GraphNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let (Some(&from_node), Some(&to_node)) = (
        by_id.get(wire.from.node.as_str()),
        by_id.get(wire.to.node.as_str()),
    ) else {
        return false;
    };
    let goal = (
        wire.from.node.as_str(),
        source_stage(from_node, &wire.from.port),
    );
    let start = (wire.to.node.as_str(), target_stage(to_node, &wire.to.port));
    let mut reached: BTreeSet<(&str, u8)> = BTreeSet::new();
    let mut stack = vec![start];
    while let Some(v) = stack.pop() {
        if v == goal {
            return true;
        }
        if !reached.insert(v) {
            continue;
        }
        let Some(&cur) = by_id.get(v.0) else {
            continue;
        };
        if v.1 == 0 && cur.node_type == "output.build" {
            stack.push((v.0, 1));
        }
        for w in &graph.wires {
            if w.from.node != v.0 {
                continue;
            }
            if w.to == wire.to {
                continue;
            }
            if source_stage(cur, &w.from.port) != v.1 {
                continue;
            }
            if let Some(&next) = by_id.get(w.to.node.as_str()) {
                stack.push((next.id.as_str(), target_stage(next, &w.to.port)));
            }
        }
    }
    false
}

/// Validates `graph`, returning every problem tied to its node/port; empty means the graph can run.
pub fn validate_graph(graph: &NodeGraph) -> Vec<GraphProblem> {
    let mut problems = Vec::new();
    if graph.format < 1 || graph.format > NODE_GRAPH_FORMAT {
        problems.push(GraphProblem::new(
            "",
            "",
            format!(
                "the graph format {} is not one this HikariSub reads",
                graph.format
            ),
        ));
    }
    check_level(graph, "", false, 0, &mut problems);
    if !problems.is_empty() {
        return problems;
    }
    let flat = match flatten_graph(graph) {
        Ok(f) => f,
        Err(p) => {
            problems.push(p);
            return problems;
        }
    };
    let flow = Flow::new(&flat);
    if flow.has_cycles(&mut problems) {
        return problems;
    }
    flow.check_scopes(&mut problems);
    for node in &flat.nodes {
        if needs_units(&node.node_type) && flow.feeding(&node.id, "units").is_none() {
            problems.push(GraphProblem::new(&node.id, "units", "needs units wired in"));
        }
        if node.node_type == "units.array"
            && node_field(node, "shape").as_str() == Some("path")
            && flow.feeding(&node.id, "path").is_none()
        {
            problems.push(GraphProblem::new(
                &node.id,
                "path",
                "needs a drawing wired in for a path",
            ));
        }
        for &port in texture_ports(&node.node_type) {
            if flow.feeding(&node.id, port).is_none() {
                problems.push(GraphProblem::new(
                    &node.id,
                    port,
                    "needs a texture wired in",
                ));
            }
        }
    }
    if !flat.nodes.iter().any(|n| n.node_type == "output.emit") {
        problems.push(GraphProblem::new(
            "",
            "",
            "the graph has no Emit node, so it writes no Line",
        ));
    }
    problems
}
