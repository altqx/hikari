use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use hikari_seams::{NodePluginDescriptor, NodePluginProvider};
use serde_json::{Map, Value, json};

use crate::math_ops;
use crate::tags::{node_tag_default_value, node_tag_names};

/// Data type carried by a node input or output port.
///
/// `Number`, `Time`, and `Alpha` are numeric and connect to one another; `Any` is resolved from fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortType {
    Number,
    Text,
    Colour,
    Alpha,
    Time,
    Point,
    Tags,
    Drawing,
    Bool,
    Units,
    Any,
}

const PORT_TYPE_NAMES: [(PortType, &str); 11] = [
    (PortType::Number, "Number"),
    (PortType::Text, "Text"),
    (PortType::Colour, "Colour"),
    (PortType::Alpha, "Alpha"),
    (PortType::Time, "Time"),
    (PortType::Point, "Point"),
    (PortType::Tags, "Tags"),
    (PortType::Drawing, "Drawing"),
    (PortType::Bool, "Bool"),
    (PortType::Units, "Units"),
    (PortType::Any, "Any"),
];

pub fn port_type_name(port_type: PortType) -> &'static str {
    PORT_TYPE_NAMES
        .iter()
        .find(|(t, _)| *t == port_type)
        .map_or("", |(_, name)| *name)
}

pub fn port_type_named(name: &str) -> Option<PortType> {
    PORT_TYPE_NAMES
        .iter()
        .find(|(_, n)| *n == name)
        .map(|(t, _)| *t)
}

fn is_numeric(port_type: PortType) -> bool {
    matches!(
        port_type,
        PortType::Number | PortType::Time | PortType::Alpha
    )
}

/// Returns whether an output of `from` may wire into an input of `to`.
pub fn port_types_connect(from: PortType, to: PortType) -> bool {
    from == to || (is_numeric(from) && is_numeric(to))
}

/// Named typed input or output port on a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortSpec {
    pub name: String,
    pub port_type: PortType,
}

impl PortSpec {
    pub fn new(name: impl Into<String>, port_type: PortType) -> Self {
        Self {
            name: name.into(),
            port_type,
        }
    }
}

/// Typed constant field kind on a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldKind {
    Number,
    Integer,
    Text,
    Bool,
    Colour,
    Alpha,
    Time,
    Point,
    Choice,
    List,
    Ports,
    Graph,
}

/// Conditional visibility rule for a node field (and matching input port).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldCondition {
    pub field: String,
    pub values: Vec<Value>,
}

/// Schema specification for one constant field on a node.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSpec {
    pub name: String,
    pub kind: FieldKind,
    pub fallback: Value,
    pub summary: String,
    pub choices: Vec<String>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub unit: String,
    pub shown_when: Option<FieldCondition>,
}

/// Complete catalogue specification for one built-in or plugin node type.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSpec {
    pub id: String,
    pub category: String,
    pub summary: String,
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
    pub fields: Vec<FieldSpec>,
    pub since: i32,
    pub dynamic_ports: bool,
}

/// A node declared by a plugin manifest (`plugin:<plugin>/<node>`).
#[derive(Debug, Clone, PartialEq)]
pub struct PluginNode {
    pub plugin: String,
    pub plugin_name: String,
    pub title: String,
    pub code: String,
    pub spec: NodeSpec,
}

const PLUGIN_PREFIX: &str = "plugin:";

pub fn plugin_node_type(plugin: &str, node: &str) -> String {
    format!("{PLUGIN_PREFIX}{plugin}/{node}")
}

pub fn plugin_of_node_type(node_type: &str) -> Option<String> {
    let rest = node_type.strip_prefix(PLUGIN_PREFIX)?;
    let (plugin, _) = rest.split_once('/')?;
    if plugin.is_empty() {
        return None;
    }
    Some(plugin.to_owned())
}

#[derive(Default)]
struct PluginRegistry {
    by_type: BTreeMap<String, Arc<PluginNode>>,
    unavailable: BTreeMap<String, String>,
}

fn plugin_registry() -> &'static Mutex<PluginRegistry> {
    static REGISTRY: OnceLock<Mutex<PluginRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(PluginRegistry::default()))
}

thread_local! {
    static HELD_PLUGINS: RefCell<Option<BTreeMap<String, Arc<PluginNode>>>> = const { RefCell::new(None) };
}

/// Keeps a consistent thread-local snapshot of active plugin nodes across validate/flatten/eval.
pub struct PluginNodesHeld {
    outer: Option<BTreeMap<String, Arc<PluginNode>>>,
}

impl PluginNodesHeld {
    pub fn new() -> Self {
        let outer = HELD_PLUGINS.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_some() {
                slot.clone()
            } else {
                let guard = plugin_registry().lock().unwrap_or_else(|e| e.into_inner());
                *slot = Some(guard.by_type.clone());
                None
            }
        });
        Self { outer }
    }
}

impl Default for PluginNodesHeld {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PluginNodesHeld {
    fn drop(&mut self) {
        HELD_PLUGINS.with(|cell| {
            *cell.borrow_mut() = self.outer.take();
        });
    }
}

/// Replaces the active plugin node catalogue and unavailable-plugin reasons.
pub fn set_plugin_nodes(nodes: Vec<PluginNode>, unavailable: BTreeMap<String, String>) {
    let mut reg = plugin_registry().lock().unwrap_or_else(|e| e.into_inner());
    let mut next = BTreeMap::new();
    for node in nodes {
        let id = node.spec.id.clone();
        if let Some(existing) = reg.by_type.get(&id)
            && existing.as_ref() == &node
        {
            next.insert(id, Arc::clone(existing));
        } else {
            next.insert(id, Arc::new(node));
        }
    }
    reg.by_type = next;
    reg.unavailable = unavailable;
}

/// Synchronizes plugin nodes from an L0 [`NodePluginProvider`] seam into the node catalogue.
pub fn sync_plugin_nodes_from_provider(provider: &dyn NodePluginProvider) {
    let mut available = Vec::new();
    let mut unavailable = BTreeMap::new();
    for desc in provider.list_nodes() {
        let Some(plugin_id) = plugin_of_node_type(&desc.id) else {
            continue;
        };
        if !desc.trusted {
            unavailable.insert(plugin_id, desc.category.clone());
            continue;
        }
        available.push(plugin_node_from_descriptor(&plugin_id, &desc));
    }
    set_plugin_nodes(available, unavailable);
}

fn plugin_node_from_descriptor(plugin_id: &str, desc: &NodePluginDescriptor) -> PluginNode {
    let parse_ports = |specs: &[String]| -> Vec<PortSpec> {
        specs
            .iter()
            .filter_map(|raw| {
                let (name, ty) = raw.split_once(':')?;
                let port_type = port_type_named(ty)?;
                Some(PortSpec::new(name, port_type))
            })
            .collect()
    };
    PluginNode {
        plugin: plugin_id.to_owned(),
        plugin_name: desc.category.clone(),
        title: desc.name.clone(),
        code: desc.lua_source.clone(),
        spec: NodeSpec {
            id: desc.id.clone(),
            category: plugin_id.to_owned(),
            summary: desc.summary.clone(),
            inputs: parse_ports(&desc.inputs),
            outputs: parse_ports(&desc.outputs),
            fields: Vec::new(),
            since: 1,
            dynamic_ports: false,
        },
    }
}

/// Returns all currently active plugin nodes.
pub fn plugin_nodes() -> Vec<PluginNode> {
    let reg = plugin_registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.by_type.values().map(|n| (**n).clone()).collect()
}

/// Looks up one active plugin node by full type id (`plugin:<plugin>/<node>`).
pub fn plugin_node(node_type: &str) -> Option<Arc<PluginNode>> {
    let held = HELD_PLUGINS.with(|cell| cell.borrow().as_ref().map(|m| m.get(node_type).cloned()));
    if let Some(found) = held {
        return found;
    }
    let reg = plugin_registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.by_type.get(node_type).cloned()
}

/// Explains why a plugin node type cannot run, or returns `None` when it is not a plugin type or is available.
pub fn plugin_node_problem(node_type: &str) -> Option<String> {
    let plugin = plugin_of_node_type(node_type)?;
    if plugin_node(node_type).is_some() {
        return None;
    }
    let reg = plugin_registry().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(name) = reg.unavailable.get(&plugin) {
        return Some(format!(
            "comes from the plugin \"{name}\", which is turned off or not trusted"
        ));
    }
    for node in reg.by_type.values() {
        if node.plugin == plugin {
            return Some(format!(
                "is not a node of the plugin \"{}\"",
                node.plugin_name
            ));
        }
    }
    Some(format!(
        "comes from the plugin \"{plugin}\", which is not installed"
    ))
}

/// Returns all built-in node specifications in catalogue order.
pub fn node_catalogue() -> &'static [NodeSpec] {
    static CATALOGUE: OnceLock<Vec<NodeSpec>> = OnceLock::new();
    CATALOGUE.get_or_init(make_catalogue)
}

/// Looks up a built-in or active plugin [`NodeSpec`] by id.
pub fn node_spec(id: &str) -> Option<NodeSpec> {
    if let Some(spec) = node_catalogue().iter().find(|s| s.id == id) {
        return Some(spec.clone());
    }
    plugin_node(id).map(|n| n.spec.clone())
}

/// Looks up a field specification by name on `spec`.
pub fn field_spec<'a>(spec: &'a NodeSpec, name: &str) -> Option<&'a FieldSpec> {
    spec.fields.iter().find(|f| f.name == name)
}

/// Builds the JSON Schema describing a node's constant fields.
pub fn node_fields_schema(spec: &NodeSpec) -> Value {
    let mut properties = Map::new();
    for f in &spec.fields {
        properties.insert(f.name.clone(), field_schema(f));
    }
    json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false,
    })
}

fn field_schema(f: &FieldSpec) -> Value {
    let mut s = Map::new();
    match f.kind {
        FieldKind::Number | FieldKind::Time => {
            s.insert(
                "type".to_owned(),
                if f.fallback.is_null() {
                    json!(["number", "null"])
                } else {
                    json!("number")
                },
            );
        }
        FieldKind::Integer => {
            s.insert("type".to_owned(), json!("integer"));
        }
        FieldKind::Alpha => {
            s.insert("type".to_owned(), json!("integer"));
            s.insert("minimum".to_owned(), json!(0));
            s.insert("maximum".to_owned(), json!(255));
        }
        FieldKind::Text => {
            s.insert("type".to_owned(), json!("string"));
        }
        FieldKind::Bool => {
            s.insert("type".to_owned(), json!("boolean"));
        }
        FieldKind::Colour => {
            s.insert("type".to_owned(), json!("string"));
            s.insert("pattern".to_owned(), json!("^#[0-9A-Fa-f]{6}$"));
        }
        FieldKind::Point => {
            s.insert("type".to_owned(), json!("array"));
            s.insert("items".to_owned(), json!({"type": "number"}));
            s.insert("minItems".to_owned(), json!(2));
            s.insert("maxItems".to_owned(), json!(2));
        }
        FieldKind::Choice => {
            s.insert("enum".to_owned(), json!(f.choices));
        }
        FieldKind::List => {
            s.insert("type".to_owned(), json!("array"));
        }
        FieldKind::Ports => {
            s.insert("type".to_owned(), json!("array"));
            s.insert(
                "items".to_owned(),
                json!({
                    "type": "object",
                    "properties": {
                        "name": {"type": "string"},
                        "type": {"type": "string"},
                    },
                    "required": ["name", "type"],
                    "additionalProperties": false,
                }),
            );
        }
        FieldKind::Graph => {
            s.insert("type".to_owned(), json!("object"));
        }
    }
    if f.kind != FieldKind::Alpha {
        if let Some(min) = f.minimum {
            s.insert("minimum".to_owned(), json!(min));
        }
        if let Some(max) = f.maximum {
            s.insert("maximum".to_owned(), json!(max));
        }
    }
    s.insert("description".to_owned(), json!(f.summary));
    if !f.fallback.is_null() {
        s.insert("default".to_owned(), f.fallback.clone());
    }
    Value::Object(s)
}

fn port(name: &str, port_type: PortType) -> PortSpec {
    PortSpec::new(name, port_type)
}

fn field(name: &str, kind: FieldKind, fallback: Value, summary: &str) -> FieldSpec {
    FieldSpec {
        name: name.to_owned(),
        kind,
        fallback,
        summary: summary.to_owned(),
        choices: Vec::new(),
        minimum: None,
        maximum: None,
        unit: String::new(),
        shown_when: None,
    }
}

fn choice(name: &str, choices: &[&str], summary: &str, fallback: Option<&str>) -> FieldSpec {
    let default_val = fallback.unwrap_or_else(|| choices.first().copied().unwrap_or(""));
    FieldSpec {
        name: name.to_owned(),
        kind: FieldKind::Choice,
        fallback: json!(default_val),
        summary: summary.to_owned(),
        choices: choices.iter().map(|s| (*s).to_owned()).collect(),
        minimum: None,
        maximum: None,
        unit: String::new(),
        shown_when: None,
    }
}

fn choice_owned(name: &str, choices: Vec<String>, summary: &str, fallback: &str) -> FieldSpec {
    FieldSpec {
        name: name.to_owned(),
        kind: FieldKind::Choice,
        fallback: json!(fallback),
        summary: summary.to_owned(),
        choices,
        minimum: None,
        maximum: None,
        unit: String::new(),
        shown_when: None,
    }
}

fn at_least(mut spec: FieldSpec, minimum: f64) -> FieldSpec {
    spec.minimum = Some(minimum);
    spec
}

fn in_unit(mut spec: FieldSpec, unit: &str) -> FieldSpec {
    spec.unit = unit.to_owned();
    spec
}

fn when(mut spec: FieldSpec, field: &str, values: Vec<Value>) -> FieldSpec {
    spec.shown_when = Some(FieldCondition {
        field: field.to_owned(),
        values,
    });
    spec
}

fn ops_reading(port_name: &str) -> Vec<Value> {
    math_ops::operations()
        .iter()
        .filter(|op| {
            if port_name == "ease" {
                op.eased
            } else {
                op.inputs.iter().any(|i| i.port == port_name)
            }
        })
        .map(|op| json!(op.name))
        .collect()
}

fn node(
    id: &str,
    category: &str,
    summary: &str,
    inputs: Vec<PortSpec>,
    outputs: Vec<PortSpec>,
    fields: Vec<FieldSpec>,
    dynamic_ports: bool,
) -> NodeSpec {
    NodeSpec {
        id: id.to_owned(),
        category: category.to_owned(),
        summary: summary.to_owned(),
        inputs,
        outputs,
        fields,
        since: 1,
        dynamic_ports,
    }
}

fn domain_ports(mut more: Vec<PortSpec>) -> Vec<PortSpec> {
    let mut out = Vec::with_capacity(more.len() + 1);
    out.push(port("units", PortType::Units));
    out.append(&mut more);
    out
}

fn make_catalogue() -> Vec<NodeSpec> {
    use PortType::*;
    let calc_ops: Vec<String> = math_ops::operations()
        .iter()
        .map(|o| o.name.to_owned())
        .collect();
    let first_calc_op = calc_ops.first().cloned().unwrap_or_default();

    vec![
        node(
            "units.for_each",
            "units",
            "Each unit of every karaoke Line the graph applies to: the Line itself, its syllables, their characters or the furigana. Blank units (no duration or only spaces) can be skipped.",
            vec![],
            vec![
                port("units", Units),
                port("index", Number),
                port("count", Number),
            ],
            vec![
                choice(
                    "unit",
                    &["syl", "line", "char", "furi"],
                    "What one unit is.",
                    None,
                ),
                field(
                    "skip_blank",
                    FieldKind::Bool,
                    json!(true),
                    "Leave out units with no duration or only spaces.",
                ),
                field(
                    "keep_tags",
                    FieldKind::Bool,
                    json!(false),
                    "Keep the source line's first override block and inline tags on each unit; the graph's tags win on conflicts.",
                ),
            ],
            false,
        ),
        node(
            "units.repeat",
            "units",
            "Each unit `count` times; j runs from 1 to count.",
            vec![port("units", Units), port("count", Number)],
            vec![
                port("units", Units),
                port("j", Number),
                port("count", Number),
            ],
            vec![at_least(
                field("count", FieldKind::Integer, json!(1), "How many times."),
                0.0,
            )],
            false,
        ),
        node(
            "units.frames",
            "units",
            "Each unit once per step of time from `start` to `end` (absolute ms); without them, the unit's own span.",
            vec![
                port("units", Units),
                port("start", Time),
                port("end", Time),
                port("step", Time),
            ],
            domain_ports(vec![
                port("start", Time),
                port("end", Time),
                port("index", Number),
                port("count", Number),
                port("progress", Number),
            ]),
            vec![
                field(
                    "start",
                    FieldKind::Time,
                    Value::Null,
                    "The first step's start; null: the unit's start.",
                ),
                field(
                    "end",
                    FieldKind::Time,
                    Value::Null,
                    "The last step's end; null: the unit's end.",
                ),
                at_least(
                    field("step", FieldKind::Time, json!(40), "One step, in ms."),
                    1.0,
                ),
            ],
            false,
        ),
        node(
            "units.clip_gradient",
            "units",
            "Each unit once per strip of its box, side by side across or stacked down: the strip's \\clip rectangle (whole pixels, the edges shared) and its colour along the gradient.",
            vec![
                port("units", Units),
                port("strips", Number),
                port("padding", Number),
            ],
            domain_ports(vec![
                port("index", Number),
                port("count", Number),
                port("progress", Number),
                port("clip", Tags),
                port("colour", Colour),
                port("from", Point),
                port("to", Point),
            ]),
            vec![
                at_least(
                    field("strips", FieldKind::Integer, json!(8), "How many strips."),
                    1.0,
                ),
                choice(
                    "direction",
                    &["across", "down"],
                    "Strips side by side from left to right, or stacked from top to bottom.",
                    None,
                ),
                field(
                    "colours",
                    FieldKind::List,
                    json!(["#FFFFFF", "#000000"]),
                    "The gradient's stops, as #RRGGBB, at least one.",
                ),
                in_unit(
                    field(
                        "padding",
                        FieldKind::Number,
                        json!(0),
                        "Added to the box on every side, in pixels.",
                    ),
                    "px",
                ),
            ],
            false,
        ),
        node(
            "units.array",
            "units",
            "Each unit once per copy: on a grid centred on it, on a circle around it, or spread evenly along a path drawn from its position. angle is in degrees, as \\frz takes it.",
            vec![
                port("units", Units),
                port("path", Drawing),
                port("count", Number),
                port("radius", Number),
                port("rotation", Number),
                port("scale", Number),
            ],
            domain_ports(vec![
                port("index", Number),
                port("count", Number),
                port("offset", Point),
                port("position", Point),
                port("angle", Number),
            ]),
            vec![
                choice(
                    "shape",
                    &["grid", "circle", "path"],
                    "Where the copies go.",
                    None,
                ),
                at_least(
                    field(
                        "columns",
                        FieldKind::Integer,
                        json!(3),
                        "Grid: copies in a row.",
                    ),
                    1.0,
                ),
                at_least(
                    field("rows", FieldKind::Integer, json!(1), "Grid: rows."),
                    1.0,
                ),
                field(
                    "spacing",
                    FieldKind::Point,
                    json!([40, 40]),
                    "Grid: from one copy to the next, as [across, down].",
                ),
                at_least(
                    field(
                        "count",
                        FieldKind::Integer,
                        json!(8),
                        "Circle and path: how many copies.",
                    ),
                    1.0,
                ),
                field(
                    "radius",
                    FieldKind::Number,
                    json!(50),
                    "Circle: its radius.",
                ),
                in_unit(
                    field(
                        "start_angle",
                        FieldKind::Number,
                        json!(90),
                        "Circle: the first copy's angle, in degrees counter-clockwise from the right.",
                    ),
                    "°",
                ),
                field(
                    "relative",
                    FieldKind::Bool,
                    json!(false),
                    "Rotate and scale the copies' offsets around the unit's position.",
                ),
                when(
                    in_unit(
                        field(
                            "rotation",
                            FieldKind::Number,
                            json!(0),
                            "Degrees counter-clockwise to rotate the offsets and add to angle.",
                        ),
                        "°",
                    ),
                    "relative",
                    vec![json!(true)],
                ),
                when(
                    in_unit(
                        field(
                            "scale",
                            FieldKind::Number,
                            json!(100),
                            "Scale the offsets, in percent.",
                        ),
                        "%",
                    ),
                    "relative",
                    vec![json!(true)],
                ),
            ],
            false,
        ),
        node(
            "units.particles",
            "units",
            "Each unit once per particle, spread at random over a rectangle or an ellipse centred on it. The same graph seed, node seed and Line give the same particles on every run and platform.",
            vec![
                port("units", Units),
                port("count", Number),
                port("width", Number),
                port("height", Number),
            ],
            domain_ports(vec![
                port("index", Number),
                port("count", Number),
                port("offset", Point),
                port("position", Point),
                port("random", Number),
            ]),
            vec![
                at_least(
                    field(
                        "count",
                        FieldKind::Integer,
                        json!(20),
                        "How many particles.",
                    ),
                    0.0,
                ),
                choice(
                    "area",
                    &["rectangle", "ellipse"],
                    "The area they spread over.",
                    None,
                ),
                at_least(
                    field("width", FieldKind::Number, json!(100), "The area's width."),
                    0.0,
                ),
                at_least(
                    field(
                        "height",
                        FieldKind::Number,
                        json!(100),
                        "The area's height.",
                    ),
                    0.0,
                ),
                choice(
                    "scope",
                    &["graph", "line", "unit", "element"],
                    "One layout for the whole run, per Line, per unit (the same across repeats and frames) or per piece.",
                    Some("element"),
                ),
                field(
                    "seed",
                    FieldKind::Integer,
                    json!(0),
                    "Added to the graph's seed.",
                ),
            ],
            false,
        ),
        node(
            "units.highlights",
            "units",
            "Each syllable or character once per highlight, as the templater's multi gives it: the highlight's start, end and duration. A furigana or Line unit has one, its own.",
            vec![port("units", Units)],
            domain_ports(vec![port("index", Number), port("count", Number)]),
            vec![field(
                "skip_blank",
                FieldKind::Bool,
                json!(true),
                "Leave out highlights with no duration.",
            )],
            false,
        ),
        node(
            "units.inline_fx",
            "units",
            "Only the units whose inline-fx ({\\-name}, kept until the next one) is `fx`, as the templater's fx modifier keeps them. Characters have their syllable's; a Line unit has none.",
            vec![port("units", Units)],
            vec![port("units", Units)],
            vec![field(
                "fx",
                FieldKind::Text,
                json!(""),
                "The inline-fx name; empty: units without one.",
            )],
            false,
        ),
        node(
            "units.info",
            "units",
            "What the karaoke templater's $variables give for the current unit and its Line, rounded as the templater rounds them. Times of a syllable are from its Line's start. line_alignment is the Line's first \\an, or its Style's alignment.",
            vec![],
            vec![
                port("text", Text),
                port("i", Number),
                port("n", Number),
                port("start", Time),
                port("end", Time),
                port("duration", Time),
                port("kdur", Number),
                port("mid", Time),
                port("left", Number),
                port("center", Number),
                port("right", Number),
                port("width", Number),
                port("top", Number),
                port("middle", Number),
                port("bottom", Number),
                port("height", Number),
                port("x", Number),
                port("y", Number),
                port("position", Point),
                port("layer", Number),
                port("line_index", Number),
                port("line_start", Time),
                port("line_end", Time),
                port("line_duration", Time),
                port("line_left", Number),
                port("line_center", Number),
                port("line_right", Number),
                port("line_width", Number),
                port("line_top", Number),
                port("line_middle", Number),
                port("line_bottom", Number),
                port("line_height", Number),
                port("style_fontsize", Number),
                port("style_scale_x", Number),
                port("style_scale_y", Number),
                port("style_spacing", Number),
                port("style_angle", Number),
                port("style_outline", Number),
                port("style_shadow", Number),
                port("style_alignment", Number),
                port("style_primary", Colour),
                port("style_secondary", Colour),
                port("style_outline_colour", Colour),
                port("style_back", Colour),
                port("line_alignment", Number),
            ],
            vec![],
            false,
        ),
        node(
            "units.source_tags",
            "units",
            "The unit's values from the source line's override tags, falling back to its Style.",
            vec![],
            vec![
                port("position", Point),
                port("origin", Point),
                port("primary", Colour),
                port("secondary", Colour),
                port("outline", Colour),
                port("back", Colour),
                port("primary_alpha", Alpha),
                port("secondary_alpha", Alpha),
                port("outline_alpha", Alpha),
                port("back_alpha", Alpha),
                port("size", Number),
                port("scale_x", Number),
                port("scale_y", Number),
                port("rotation", Number),
                port("alignment", Number),
                port("has_position", Bool),
            ],
            vec![],
            false,
        ),
        node(
            "values.number",
            "values",
            "A number.",
            vec![],
            vec![port("value", Number)],
            vec![field("value", FieldKind::Number, json!(0), "The number.")],
            false,
        ),
        node(
            "values.text",
            "values",
            "A text.",
            vec![],
            vec![port("value", Text)],
            vec![field("value", FieldKind::Text, json!(""), "The text.")],
            false,
        ),
        node(
            "values.colour",
            "values",
            "A colour.",
            vec![],
            vec![port("value", Colour)],
            vec![field(
                "value",
                FieldKind::Colour,
                json!("#FFFFFF"),
                "The colour, as #RRGGBB.",
            )],
            false,
        ),
        node(
            "values.point",
            "values",
            "A point from its coordinates.",
            vec![port("x", Number), port("y", Number)],
            vec![port("point", Point)],
            vec![
                field("x", FieldKind::Number, json!(0), "Across."),
                field("y", FieldKind::Number, json!(0), "Down."),
            ],
            false,
        ),
        node(
            "values.choose",
            "values",
            "One of a list of values by its place (from 1); places past the end wrap around.",
            vec![port("index", Number)],
            vec![port("value", Any)],
            vec![
                choice(
                    "type",
                    &["number", "text", "colour", "alpha", "time"],
                    "The values' type.",
                    None,
                ),
                field(
                    "values",
                    FieldKind::List,
                    json!([]),
                    "The values, at least one.",
                ),
                field("index", FieldKind::Number, json!(1), "The place."),
            ],
            true,
        ),
        node(
            "math.calculate",
            "math",
            "Works out a number from its inputs. Op picks how.",
            vec![
                port("a", Number),
                port("b", Number),
                port("c", Number),
                port("d", Number),
                port("e", Number),
                port("p", Point),
                port("q", Point),
            ],
            vec![port("result", Number)],
            vec![
                choice_owned("op", calc_ops, "The operation.", &first_calc_op),
                when(
                    field("a", FieldKind::Number, json!(0), "The first operand."),
                    "op",
                    ops_reading("a"),
                ),
                when(
                    field("b", FieldKind::Number, json!(0), "The second operand."),
                    "op",
                    ops_reading("b"),
                ),
                when(
                    field("c", FieldKind::Number, json!(0), "The third operand."),
                    "op",
                    ops_reading("c"),
                ),
                when(
                    field("d", FieldKind::Number, json!(0), "The fourth operand."),
                    "op",
                    ops_reading("d"),
                ),
                when(
                    field("e", FieldKind::Number, json!(0), "The fifth operand."),
                    "op",
                    ops_reading("e"),
                ),
                when(
                    field("p", FieldKind::Point, json!([0, 0]), "The first point."),
                    "op",
                    ops_reading("p"),
                ),
                when(
                    field("q", FieldKind::Point, json!([0, 0]), "The second point."),
                    "op",
                    ops_reading("q"),
                ),
                when(
                    choice(
                        "ease",
                        &["linear", "in", "out", "in_out"],
                        "The easing (quadratic), for ease.",
                        None,
                    ),
                    "op",
                    ops_reading("ease"),
                ),
            ],
            false,
        ),
        node(
            "math.compare",
            "math",
            "Whether a stands in that relation to b.",
            vec![port("a", Number), port("b", Number)],
            vec![port("result", Bool)],
            vec![
                choice(
                    "op",
                    &[
                        "less",
                        "less_or_equal",
                        "equal",
                        "not_equal",
                        "greater_or_equal",
                        "greater",
                    ],
                    "The relation.",
                    None,
                ),
                field("a", FieldKind::Number, json!(0), "The first operand."),
                field("b", FieldKind::Number, json!(0), "The second operand."),
            ],
            false,
        ),
        node(
            "math.progress",
            "math",
            "How far index is through count, from 0 at the first to 1 at the last, eased.",
            vec![port("index", Number), port("count", Number)],
            vec![port("progress", Number)],
            vec![
                choice(
                    "ease",
                    &["linear", "in", "out", "in_out"],
                    "The easing (quadratic).",
                    None,
                ),
                field("index", FieldKind::Number, json!(1), "The place, from 1."),
                field("count", FieldKind::Number, json!(1), "How many places."),
            ],
            false,
        ),
        node(
            "math.random",
            "math",
            "A seeded random number from min to max, in multiples of step from min when step is above 0. The same graph seed, node and scope give the same number on every run and platform.",
            vec![
                port("min", Number),
                port("max", Number),
                port("step", Number),
            ],
            vec![port("value", Number)],
            vec![
                field("min", FieldKind::Number, json!(0), "The smallest value."),
                field("max", FieldKind::Number, json!(1), "The largest value."),
                at_least(
                    field("step", FieldKind::Number, json!(0), "0: any value."),
                    0.0,
                ),
                choice(
                    "scope",
                    &["graph", "line", "unit", "element"],
                    "One number for the whole run, per Line, per unit (the same across repeats and frames) or per piece.",
                    Some("element"),
                ),
                field(
                    "seed",
                    FieldKind::Integer,
                    json!(0),
                    "Added to the graph's seed.",
                ),
            ],
            false,
        ),
        node(
            "time.retime",
            "time",
            "A Line's start and end as the templater's retime(mode, start_offset, end_offset) sets them.",
            vec![port("start_offset", Time), port("end_offset", Time)],
            vec![port("start", Time), port("end", Time)],
            vec![
                choice(
                    "mode",
                    &[
                        "line",
                        "syl",
                        "presyl",
                        "postsyl",
                        "preline",
                        "postline",
                        "start2syl",
                        "syl2end",
                        "sylpct",
                        "set",
                    ],
                    "The templater's retime mode.",
                    Some("line"),
                ),
                field(
                    "start_offset",
                    FieldKind::Time,
                    json!(0),
                    "Added to the start (sylpct: a percentage).",
                ),
                field(
                    "end_offset",
                    FieldKind::Time,
                    json!(0),
                    "Added to the end (sylpct: a percentage).",
                ),
            ],
            false,
        ),
        node(
            "time.stagger",
            "time",
            "step times the place: index - 1 from the start, count - index from the end, or the distance from the middle.",
            vec![
                port("index", Number),
                port("count", Number),
                port("step", Time),
            ],
            vec![port("offset", Time)],
            vec![
                choice(
                    "from",
                    &["start", "end", "centre"],
                    "Where the first unit is.",
                    None,
                ),
                field("index", FieldKind::Number, json!(1), "The place, from 1."),
                field("count", FieldKind::Number, json!(1), "How many places."),
                field(
                    "step",
                    FieldKind::Time,
                    json!(0),
                    "The time between places.",
                ),
            ],
            false,
        ),
        node(
            "tags.tag",
            "tags",
            "One override tag after Before. Pick a tag; its value fields follow.",
            vec![
                port("before", Tags),
                port("value", Number),
                port("point", Point),
                port("point2", Point),
                port("colour", Colour),
                port("alpha", Alpha),
                port("drawing", Drawing),
                port("text", Text),
            ],
            vec![port("tags", Tags)],
            vec![
                choice_owned(
                    "tag",
                    node_tag_names(),
                    "The tag, without its backslash.",
                    "an",
                ),
                field("value", FieldKind::Number, json!(0), "Its number."),
                field(
                    "point",
                    FieldKind::Point,
                    json!([0, 0]),
                    "Its point, as [x, y].",
                ),
                field(
                    "point2",
                    FieldKind::Point,
                    json!([0, 0]),
                    "Its second point.",
                ),
                field(
                    "colour",
                    FieldKind::Colour,
                    json!("#FFFFFF"),
                    "Its colour, as #RRGGBB.",
                ),
                field(
                    "alpha",
                    FieldKind::Alpha,
                    json!(0),
                    "Its alpha, 0 (opaque) to 255.",
                ),
                field("text", FieldKind::Text, json!(""), "Its text."),
                field(
                    "drawing",
                    FieldKind::Text,
                    json!(""),
                    "Vector drawing commands for clip or iclip.",
                ),
                field(
                    "fade",
                    FieldKind::List,
                    node_tag_default_value("fade"),
                    "Seven fade values: a1, a2, a3 (0 to 255) and t1, t2, t3, t4 (ms).",
                ),
            ],
            false,
        ),
        node(
            "tags.tags",
            "tags",
            "Several override tags after Before, in order. Each row holds a tag and its constant value, and any row can be shown as an input port named after the tag.",
            vec![port("before", Tags)],
            vec![port("tags", Tags)],
            vec![field(
                "tags",
                FieldKind::List,
                json!([]),
                "The tag rows, each a tag, its value and an optional input flag.",
            )],
            true,
        ),
        node(
            "tags.move",
            "tags",
            "\\move after `before`, with its times when timed; or move pieces through their shadow inside a Build.",
            vec![
                port("before", Tags),
                port("from", Point),
                port("to", Point),
                port("t1", Time),
                port("t2", Time),
                port("rotation", Number),
                port("scale", Number),
            ],
            vec![port("tags", Tags)],
            vec![
                when(
                    field(
                        "from",
                        FieldKind::Point,
                        json!([0, 0]),
                        "Where it starts, as [x, y].",
                    ),
                    "mode",
                    vec![json!("line")],
                ),
                when(
                    field("to", FieldKind::Point, json!([0, 0]), "Where it ends."),
                    "mode",
                    vec![json!("line")],
                ),
                field("timed", FieldKind::Bool, json!(false), "Write t1 and t2."),
                field(
                    "t1",
                    FieldKind::Time,
                    json!(0),
                    "When it starts, from the Line's start.",
                ),
                field("t2", FieldKind::Time, json!(0), "When it ends."),
                field(
                    "relative",
                    FieldKind::Bool,
                    json!(false),
                    "Read from and to as offsets from the unit's position, rotated and scaled.",
                ),
                when(
                    in_unit(
                        field(
                            "rotation",
                            FieldKind::Number,
                            json!(0),
                            "Degrees counter-clockwise to rotate the offsets.",
                        ),
                        "°",
                    ),
                    "relative",
                    vec![json!(true)],
                ),
                when(
                    in_unit(
                        field(
                            "scale",
                            FieldKind::Number,
                            json!(100),
                            "Scale the offsets, in percent.",
                        ),
                        "%",
                    ),
                    "relative",
                    vec![json!(true)],
                ),
                choice(
                    "mode",
                    &["line", "pieces"],
                    "Move the whole Line with \\move, or each piece inside a Build through its shadow.",
                    None,
                ),
                when(
                    field(
                        "path",
                        FieldKind::Text,
                        json!(""),
                        "Points along the path, as x1, y1, x2, y2…",
                    ),
                    "mode",
                    vec![json!("pieces")],
                ),
                when(
                    field(
                        "path_expression",
                        FieldKind::Text,
                        json!(""),
                        "Lua expression giving x, y from t (0 to 1), index, count and u.",
                    ),
                    "mode",
                    vec![json!("pieces")],
                ),
                when(
                    choice(
                        "timing",
                        &["by_length", "even"],
                        "How steps share the piece's time: by distance or evenly.",
                        None,
                    ),
                    "mode",
                    vec![json!("pieces")],
                ),
            ],
            false,
        ),
        node(
            "tags.fade",
            "tags",
            "\\fad after `before`.",
            vec![
                port("before", Tags),
                port("fade_in", Time),
                port("fade_out", Time),
            ],
            vec![port("tags", Tags)],
            vec![
                field("fade_in", FieldKind::Time, json!(0), "The fade in, in ms."),
                field(
                    "fade_out",
                    FieldKind::Time,
                    json!(0),
                    "The fade out, in ms.",
                ),
            ],
            false,
        ),
        node(
            "tags.transform",
            "tags",
            "\\t over `tags` after `before`; t1 and t2 when timed, accel when it is not 1.",
            vec![
                port("before", Tags),
                port("tags", Tags),
                port("t1", Time),
                port("t2", Time),
                port("accel", Number),
            ],
            vec![port("tags", Tags)],
            vec![
                field("timed", FieldKind::Bool, json!(true), "Write t1 and t2."),
                field(
                    "t1",
                    FieldKind::Time,
                    json!(0),
                    "When it starts, from the Line's start.",
                ),
                field("t2", FieldKind::Time, json!(0), "When it ends."),
                at_least(
                    field("accel", FieldKind::Number, json!(1), "The acceleration."),
                    0.0,
                ),
            ],
            false,
        ),
        node(
            "colours.gradient",
            "colours",
            "The colour at progress (0 to 1) along evenly spaced stops.",
            vec![port("progress", Number)],
            vec![port("colour", Colour)],
            vec![
                field(
                    "colours",
                    FieldKind::List,
                    json!(["#FFFFFF", "#000000"]),
                    "The stops, as #RRGGBB, at least one.",
                ),
                field("progress", FieldKind::Number, json!(0), "How far along."),
            ],
            false,
        ),
        node(
            "audio.peaks",
            "audio",
            "How loud the audio is over the unit, or from Start to End in ms. Level is the loudest sample, from 0 to 1; Low and High are the lowest and highest, from −1 to 1. With no audio they are 0.",
            vec![port("start", Time), port("end", Time)],
            vec![
                port("level", Number),
                port("low", Number),
                port("high", Number),
            ],
            vec![
                field(
                    "start",
                    FieldKind::Time,
                    Value::Null,
                    "The span's start; null: the unit's start.",
                ),
                field(
                    "end",
                    FieldKind::Time,
                    Value::Null,
                    "The span's end; null: the unit's end.",
                ),
                at_least(
                    field(
                        "smoothing",
                        FieldKind::Time,
                        json!(0),
                        "The window, in ms, the level is averaged over; 0: no smoothing.",
                    ),
                    0.0,
                ),
                choice(
                    "anchor",
                    &["span", "start", "middle", "end"],
                    "Whether to read the whole span or a moment in it.",
                    None,
                ),
            ],
            false,
        ),
        node(
            "drawings.shape",
            "drawings",
            "A vector drawing.",
            vec![],
            vec![port("drawing", Drawing)],
            vec![
                field(
                    "shape",
                    FieldKind::Text,
                    json!("m 0 0 l 10 0 10 10 0 10"),
                    "The drawing commands.",
                ),
                at_least(
                    field("scale", FieldKind::Integer, json!(1), "The \\p scale."),
                    1.0,
                ),
            ],
            false,
        ),
        node(
            "drawings.text",
            "drawings",
            "The text (unwired, the unit's own) drawn in its Line's Style font, at \\p1 from the text's top left, as Yutils' text_to_shape draws it. width and height are the text's.",
            vec![port("text", Text)],
            vec![
                port("drawing", Drawing),
                port("width", Number),
                port("height", Number),
            ],
            vec![],
            false,
        ),
        node(
            "drawings.combine",
            "drawings",
            "a and b combined, each filled as libass fills it: unite, subtract (b taken away from a), intersect, or exclude (what only one of them covers). Each one's \\p scale is kept; the result is at \\p1.",
            vec![port("a", Drawing), port("b", Drawing)],
            vec![port("drawing", Drawing)],
            vec![choice(
                "op",
                &["unite", "subtract", "intersect", "exclude"],
                "How to combine them.",
                None,
            )],
            false,
        ),
        node(
            "text.join",
            "text",
            "The units of the current Line joined: each one's tags as an override block, then its text (unwired, the unit's own).",
            vec![port("units", Units), port("tags", Tags), port("text", Text)],
            vec![port("text", Text)],
            vec![choice(
                "unit_text",
                &["stripped", "raw", "none"],
                "The unit's text while no text is wired: without tags, with them, or none.",
                None,
            )],
            false,
        ),
        node(
            "output.build",
            "output",
            "Gathers pieces into one Line, spanning from the earliest piece start to the latest piece end. Unwired piece text uses the Emit's unit text.",
            vec![
                port("units", Units),
                port("tags", Tags),
                port("text", Text),
                port("drawing", Drawing),
            ],
            vec![
                port("units", Units),
                port("piece_start", Time),
                port("piece_end", Time),
            ],
            vec![
                choice(
                    "per",
                    &["line", "unit"],
                    "What one built Line holds: every piece from the source Line, or one unit's pieces.",
                    None,
                ),
                choice(
                    "scope",
                    &["graph", "line", "unit", "element"],
                    "What \"Each piece\" means for Random and Particles under this Build.",
                    Some("element"),
                ),
                field(
                    "seed",
                    FieldKind::Integer,
                    json!(0),
                    "Added to the graph's seed for nodes under this Build.",
                ),
            ],
            false,
        ),
        node(
            "output.emit",
            "output",
            "One Line per unit: the source Line with these times, Layer, tags and text (or drawing), Effect \"fx <graph name>\". Unwired times are the source Line's. Lines come in the templater's order: Line units first, then by syllable, then by `order`.",
            vec![
                port("units", Units),
                port("when", Bool),
                port("start", Time),
                port("end", Time),
                port("layer", Number),
                port("tags", Tags),
                port("text", Text),
                port("drawing", Drawing),
            ],
            vec![],
            vec![
                field("when", FieldKind::Bool, json!(true), "Write the Line."),
                field("layer", FieldKind::Integer, json!(0), "Its layer."),
                field(
                    "order",
                    FieldKind::Integer,
                    json!(0),
                    "Its place among the emits for one unit; ties keep graph order.",
                ),
                choice(
                    "unit_text",
                    &["stripped", "raw", "none"],
                    "The unit's text while no text or drawing is wired: without tags, with them, or none.",
                    None,
                ),
            ],
            false,
        ),
        node(
            "groups.group",
            "groups",
            "A graph inside a node. Its inputs are its Group input's ports, its outputs its Group output's.",
            vec![],
            vec![],
            vec![field(
                "graph",
                FieldKind::Graph,
                json!({"nodes": [], "wires": []}),
                "The inner nodes and wires.",
            )],
            true,
        ),
        node(
            "groups.input",
            "groups",
            "Inside a group: its inputs, as outputs.",
            vec![],
            vec![],
            vec![field(
                "ports",
                FieldKind::Ports,
                json!([]),
                "The ports, each a name and a port type.",
            )],
            true,
        ),
        node(
            "groups.output",
            "groups",
            "Inside a group: its outputs, as inputs.",
            vec![],
            vec![],
            vec![field(
                "ports",
                FieldKind::Ports,
                json!([]),
                "The ports, each a name and a port type.",
            )],
            true,
        ),
        node(
            "lua.code",
            "lua",
            "Lua code run in the automation helper once per Line for all its units, only once the user trusts the Document's Lua. Its inputs are globals and it sets its outputs as globals; it gets no random numbers.",
            vec![],
            vec![],
            vec![
                field("code", FieldKind::Text, json!(""), "The code."),
                field(
                    "inputs",
                    FieldKind::Ports,
                    json!([]),
                    "Its inputs, each a name and a port type.",
                ),
                field("outputs", FieldKind::Ports, json!([]), "Its outputs."),
            ],
            true,
        ),
    ]
}
