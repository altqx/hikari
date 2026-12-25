use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use hikari_seams::{BlockedNodePlugin, NodePluginDescriptor, NodePluginPort, NodePluginProvider};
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
    Texture,
}

const PORT_TYPE_NAMES: [(PortType, &str); 12] = [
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
    (PortType::Texture, "Texture"),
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

/// Translatable display metadata and optional grouping for one choice field value (#1621).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceOption {
    pub id: String,
    pub label_key: String,
    pub group_key: Option<String>,
}

/// Schema specification for one constant field on a node.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSpec {
    pub name: String,
    pub kind: FieldKind,
    pub fallback: Value,
    pub summary: String,
    pub choices: Vec<String>,
    pub choices_meta: Vec<ChoiceOption>,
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
    interned: BTreeMap<String, Vec<Weak<PluginNode>>>,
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
        let reused = reg
            .by_type
            .get(&id)
            .filter(|existing| existing.as_ref() == &node)
            .cloned()
            .or_else(|| {
                let bucket = reg.interned.entry(id.clone()).or_default();
                let mut found = None;
                bucket.retain(|w| {
                    if let Some(arc) = w.upgrade() {
                        if found.is_none() && arc.as_ref() == &node {
                            found = Some(arc);
                        }
                        true
                    } else {
                        false
                    }
                });
                found
            });
        let arc = reused.unwrap_or_else(|| {
            let created = Arc::new(node);
            reg.interned
                .entry(id.clone())
                .or_default()
                .push(Arc::downgrade(&created));
            created
        });
        next.insert(id, arc);
    }
    reg.by_type = next;
    reg.unavailable = unavailable;
}

/// Makes `provider`'s nodes the active plugin node catalogue. Returns the plugins whose nodes
/// can't run.
pub fn sync_plugin_nodes_from_provider(
    provider: &dyn NodePluginProvider,
) -> Vec<BlockedNodePlugin> {
    let listing = provider.list_nodes();
    let blocked = listing.blocked.iter();
    set_plugin_nodes(
        listing
            .nodes
            .into_iter()
            .map(plugin_node_from_descriptor)
            .collect(),
        blocked
            .map(|p| (p.plugin.clone(), p.plugin_name.clone()))
            .collect(),
    );
    listing.blocked
}

fn plugin_node_from_descriptor(node: NodePluginDescriptor) -> PluginNode {
    let port_type =
        |port: &NodePluginPort| port_type_named(&port.port_type).unwrap_or(PortType::Number);
    let ports = |ports: &[NodePluginPort]| {
        ports
            .iter()
            .map(|port| PortSpec::new(port.name.clone(), port_type(port)))
            .collect()
    };
    let fields = node
        .inputs
        .iter()
        .filter_map(|port| {
            let fallback = serde_json::from_str(port.fallback_json.as_deref()?).ok()?;
            Some(field(
                &port.name,
                constant_field_kind(port_type(port)),
                fallback,
                "Its value while no wire reaches it.",
            ))
        })
        .collect();
    PluginNode {
        spec: NodeSpec {
            id: plugin_node_type(&node.plugin, &node.node),
            category: node.plugin.clone(),
            summary: node.summary,
            inputs: ports(&node.inputs),
            outputs: ports(&node.outputs),
            fields,
            since: 1,
            dynamic_ports: false,
        },
        plugin: node.plugin,
        plugin_name: node.plugin_name,
        title: node.title,
        code: node.lua_source,
    }
}

fn constant_field_kind(port_type: PortType) -> FieldKind {
    match port_type {
        PortType::Time => FieldKind::Time,
        PortType::Alpha => FieldKind::Alpha,
        PortType::Text | PortType::Tags => FieldKind::Text,
        PortType::Colour => FieldKind::Colour,
        PortType::Point => FieldKind::Point,
        PortType::Bool => FieldKind::Bool,
        _ => FieldKind::Number,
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
        choices_meta: Vec::new(),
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
        choices_meta: Vec::new(),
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
        choices_meta: Vec::new(),
        minimum: None,
        maximum: None,
        unit: String::new(),
        shown_when: None,
    }
}

fn precision_field() -> FieldSpec {
    choice(
        "precision",
        &["auto", "0", "1", "2", "3", "4", "5", "6"],
        "Decimal places for generated tag numbers (auto uses per-tag defaults).",
        Some("auto"),
    )
}

fn choice_option_meta(
    node_type: &str,
    field_name: &str,
    id: &str,
) -> (&'static str, Option<&'static str>) {
    match (node_type, field_name, id) {
        (_, "precision", "auto") => ("nodes-choice-precision-auto", None),
        (_, "precision", "0") => ("nodes-choice-precision-0", None),
        (_, "precision", "1") => ("nodes-choice-precision-1", None),
        (_, "precision", "2") => ("nodes-choice-precision-2", None),
        (_, "precision", "3") => ("nodes-choice-precision-3", None),
        (_, "precision", "4") => ("nodes-choice-precision-4", None),
        (_, "precision", "5") => ("nodes-choice-precision-5", None),
        (_, "precision", "6") => ("nodes-choice-precision-6", None),
        (_, "scope", "graph") => ("nodes-the-graph-s-seed", None),
        (_, "scope", "line") => ("nodes-each-line", None),
        (_, "scope", "unit") => ("nodes-each-unit", None),
        (_, "scope", "element") => ("nodes-each-piece", None),
        ("audio.peaks", "anchor", "span") => ("nodes-span", None),
        ("audio.peaks", "anchor", "start") => ("nodes-start", None),
        ("audio.peaks", "anchor", "middle") => ("nodes-middle", None),
        ("audio.peaks", "anchor", "end") => ("nodes-end", None),
        ("units.for_each", "unit", "syl") => ("nodes-choice-unit-syl", None),
        ("units.for_each", "unit", "line") => ("nodes-choice-unit-line", None),
        ("units.for_each", "unit", "char") => ("nodes-choice-unit-char", None),
        ("units.for_each", "unit", "furi") => ("nodes-choice-unit-furi", None),
        ("units.clip_gradient", "direction", "across") => ("nodes-choice-direction-across", None),
        ("units.clip_gradient", "direction", "down") => ("nodes-choice-direction-down", None),
        ("units.array", "shape", "grid") => ("nodes-choice-shape-grid", None),
        ("units.array", "shape", "circle") => ("nodes-choice-shape-circle", None),
        ("units.array", "shape", "path") => ("nodes-choice-shape-path", None),
        ("units.particles", "area", "rectangle") => ("nodes-choice-area-rectangle", None),
        ("units.particles", "area", "ellipse") => ("nodes-choice-area-ellipse", None),
        ("values.choose", "type", "number") => ("nodes-choice-type-number", None),
        ("values.choose", "type", "text") => ("nodes-choice-type-text", None),
        ("values.choose", "type", "colour") => ("nodes-choice-type-colour", None),
        ("values.choose", "type", "alpha") => ("nodes-choice-type-alpha", None),
        ("values.choose", "type", "time") => ("nodes-choice-type-time", None),
        (_, "ease", "linear") => ("nodes-choice-ease-linear", None),
        (_, "ease", "in") => ("nodes-choice-ease-in", None),
        (_, "ease", "out") => ("nodes-choice-ease-out", None),
        (_, "ease", "in_out") => ("nodes-choice-ease-in-out", None),
        ("math.compare", "op", "less") => ("nodes-choice-cmp-less", None),
        ("math.compare", "op", "less_or_equal") => ("nodes-choice-cmp-less-or-equal", None),
        ("math.compare", "op", "equal") => ("nodes-choice-cmp-equal", None),
        ("math.compare", "op", "not_equal") => ("nodes-choice-cmp-not-equal", None),
        ("math.compare", "op", "greater_or_equal") => ("nodes-choice-cmp-greater-or-equal", None),
        ("math.compare", "op", "greater") => ("nodes-choice-cmp-greater", None),
        ("math.calculate", "op", "add") => {
            ("nodes-choice-calc-add", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "subtract") => {
            ("nodes-choice-calc-subtract", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "multiply") => {
            ("nodes-choice-calc-multiply", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "divide") => {
            ("nodes-choice-calc-divide", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "modulo") => {
            ("nodes-choice-calc-modulo", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "power") => {
            ("nodes-choice-calc-power", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "square_root") => (
            "nodes-choice-calc-square-root",
            Some("nodes-group-arithmetic"),
        ),
        ("math.calculate", "op", "log") => {
            ("nodes-choice-calc-log", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "exp") => {
            ("nodes-choice-calc-exp", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "absolute") => {
            ("nodes-choice-calc-absolute", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "negate") => {
            ("nodes-choice-calc-negate", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "sign") => {
            ("nodes-choice-calc-sign", Some("nodes-group-arithmetic"))
        }
        ("math.calculate", "op", "floor") => {
            ("nodes-choice-calc-floor", Some("nodes-group-rounding"))
        }
        ("math.calculate", "op", "ceil") => {
            ("nodes-choice-calc-ceil", Some("nodes-group-rounding"))
        }
        ("math.calculate", "op", "round") => {
            ("nodes-choice-calc-round", Some("nodes-group-rounding"))
        }
        ("math.calculate", "op", "fraction") => {
            ("nodes-choice-calc-fraction", Some("nodes-group-rounding"))
        }
        ("math.calculate", "op", "snap") => {
            ("nodes-choice-calc-snap", Some("nodes-group-rounding"))
        }
        ("math.calculate", "op", "minimum") => {
            ("nodes-choice-calc-minimum", Some("nodes-group-comparison"))
        }
        ("math.calculate", "op", "maximum") => {
            ("nodes-choice-calc-maximum", Some("nodes-group-comparison"))
        }
        ("math.calculate", "op", "clamp") => {
            ("nodes-choice-calc-clamp", Some("nodes-group-comparison"))
        }
        ("math.calculate", "op", "sine") => {
            ("nodes-choice-calc-sine", Some("nodes-group-waves-trig"))
        }
        ("math.calculate", "op", "cosine") => {
            ("nodes-choice-calc-cosine", Some("nodes-group-waves-trig"))
        }
        ("math.calculate", "op", "tangent") => {
            ("nodes-choice-calc-tangent", Some("nodes-group-waves-trig"))
        }
        ("math.calculate", "op", "atan2") => {
            ("nodes-choice-calc-atan2", Some("nodes-group-waves-trig"))
        }
        ("math.calculate", "op", "wave_sine") => (
            "nodes-choice-calc-wave-sine",
            Some("nodes-group-waves-trig"),
        ),
        ("math.calculate", "op", "wave_triangle") => (
            "nodes-choice-calc-wave-triangle",
            Some("nodes-group-waves-trig"),
        ),
        ("math.calculate", "op", "wave_square") => (
            "nodes-choice-calc-wave-square",
            Some("nodes-group-waves-trig"),
        ),
        ("math.calculate", "op", "wave_saw") => {
            ("nodes-choice-calc-wave-saw", Some("nodes-group-waves-trig"))
        }
        ("math.calculate", "op", "lerp") => {
            ("nodes-choice-calc-lerp", Some("nodes-group-curves-mapping"))
        }
        ("math.calculate", "op", "map_range") => (
            "nodes-choice-calc-map-range",
            Some("nodes-group-curves-mapping"),
        ),
        ("math.calculate", "op", "ease") => {
            ("nodes-choice-calc-ease", Some("nodes-group-curves-mapping"))
        }
        ("math.calculate", "op", "distance") => {
            ("nodes-choice-calc-distance", Some("nodes-group-points"))
        }
        ("math.calculate", "op", "angle") => {
            ("nodes-choice-calc-angle", Some("nodes-group-points"))
        }
        ("time.retime", "mode", "line") => {
            ("nodes-choice-retime-line", Some("nodes-group-retime-line"))
        }
        ("time.retime", "mode", "preline") => (
            "nodes-choice-retime-preline",
            Some("nodes-group-retime-line"),
        ),
        ("time.retime", "mode", "postline") => (
            "nodes-choice-retime-postline",
            Some("nodes-group-retime-line"),
        ),
        ("time.retime", "mode", "syl") => {
            ("nodes-choice-retime-syl", Some("nodes-group-retime-syl"))
        }
        ("time.retime", "mode", "presyl") => {
            ("nodes-choice-retime-presyl", Some("nodes-group-retime-syl"))
        }
        ("time.retime", "mode", "postsyl") => (
            "nodes-choice-retime-postsyl",
            Some("nodes-group-retime-syl"),
        ),
        ("time.retime", "mode", "start2syl") => (
            "nodes-choice-retime-start2syl",
            Some("nodes-group-retime-syl"),
        ),
        ("time.retime", "mode", "syl2end") => (
            "nodes-choice-retime-syl2end",
            Some("nodes-group-retime-syl"),
        ),
        ("time.retime", "mode", "sylpct") => {
            ("nodes-choice-retime-sylpct", Some("nodes-group-retime-syl"))
        }
        ("time.retime", "mode", "set") => (
            "nodes-choice-retime-set",
            Some("nodes-group-retime-absolute"),
        ),
        ("time.stagger", "from", "start") => ("nodes-start", None),
        ("time.stagger", "from", "end") => ("nodes-end", None),
        ("time.stagger", "from", "centre") => ("nodes-choice-stagger-centre", None),
        ("tags.move", "mode", "line") => ("nodes-choice-move-line", None),
        ("tags.move", "mode", "pieces") => ("nodes-choice-move-pieces", None),
        ("tags.move", "timing", "by_length") => ("nodes-choice-timing-by-length", None),
        ("tags.move", "timing", "even") => ("nodes-choice-timing-even", None),
        ("drawings.combine", "op", "unite") => ("nodes-choice-combine-unite", None),
        ("drawings.combine", "op", "subtract") => ("nodes-choice-combine-subtract", None),
        ("drawings.combine", "op", "intersect") => ("nodes-choice-combine-intersect", None),
        ("drawings.combine", "op", "exclude") => ("nodes-choice-combine-exclude", None),
        (_, "unit_text", "stripped") => ("nodes-choice-unit-text-stripped", None),
        (_, "unit_text", "raw") => ("nodes-choice-unit-text-raw", None),
        (_, "unit_text", "none") => ("nodes-choice-unit-text-none", None),
        ("output.build", "per", "line") => ("nodes-each-line", None),
        ("output.build", "per", "unit") => ("nodes-each-unit", None),
        ("tags.tag", "tag", "an") => ("nodes-choice-tag-an", Some("nodes-group-tag-position")),
        ("tags.tag", "tag", "a") => ("nodes-choice-tag-a", Some("nodes-group-tag-position")),
        ("tags.tag", "tag", "pos") => ("nodes-choice-tag-pos", Some("nodes-group-tag-position")),
        ("tags.tag", "tag", "org") => ("nodes-choice-tag-org", Some("nodes-group-tag-position")),
        ("tags.tag", "tag", "q") => ("nodes-choice-tag-q", Some("nodes-group-tag-position")),
        ("tags.tag", "tag", "pbo") => ("nodes-choice-tag-pbo", Some("nodes-group-tag-position")),
        ("tags.tag", "tag", "c") => ("nodes-choice-tag-c", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "1c") => ("nodes-choice-tag-1c", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "2c") => ("nodes-choice-tag-2c", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "3c") => ("nodes-choice-tag-3c", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "4c") => ("nodes-choice-tag-4c", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "alpha") => ("nodes-choice-tag-alpha", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "1a") => ("nodes-choice-tag-1a", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "2a") => ("nodes-choice-tag-2a", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "3a") => ("nodes-choice-tag-3a", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "4a") => ("nodes-choice-tag-4a", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "fade") => ("nodes-choice-tag-fade", Some("nodes-group-tag-colour")),
        ("tags.tag", "tag", "bord") => ("nodes-choice-tag-bord", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "xbord") => ("nodes-choice-tag-xbord", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "ybord") => ("nodes-choice-tag-ybord", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "shad") => ("nodes-choice-tag-shad", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "xshad") => ("nodes-choice-tag-xshad", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "yshad") => ("nodes-choice-tag-yshad", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "be") => ("nodes-choice-tag-be", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "blur") => ("nodes-choice-tag-blur", Some("nodes-group-tag-border")),
        ("tags.tag", "tag", "fn") => ("nodes-choice-tag-fn", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "fs") => ("nodes-choice-tag-fs", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "fscx") => ("nodes-choice-tag-fscx", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "fscy") => ("nodes-choice-tag-fscy", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "fsp") => ("nodes-choice-tag-fsp", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "b") => ("nodes-choice-tag-b", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "i") => ("nodes-choice-tag-i", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "u") => ("nodes-choice-tag-u", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "s") => ("nodes-choice-tag-s", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "fe") => ("nodes-choice-tag-fe", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "r") => ("nodes-choice-tag-r", Some("nodes-group-tag-font")),
        ("tags.tag", "tag", "fr") => ("nodes-choice-tag-fr", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "frx") => ("nodes-choice-tag-frx", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "fry") => ("nodes-choice-tag-fry", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "frz") => ("nodes-choice-tag-frz", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "fax") => ("nodes-choice-tag-fax", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "fay") => ("nodes-choice-tag-fay", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "clip") => ("nodes-choice-tag-clip", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "iclip") => {
            ("nodes-choice-tag-iclip", Some("nodes-group-tag-transform"))
        }
        ("tags.tag", "tag", "p") => ("nodes-choice-tag-p", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "raw") => ("nodes-choice-tag-raw", Some("nodes-group-tag-transform")),
        ("tags.tag", "tag", "k") => ("nodes-choice-tag-k", Some("nodes-group-tag-karaoke")),
        ("tags.tag", "tag", "kf") => ("nodes-choice-tag-kf", Some("nodes-group-tag-karaoke")),
        ("tags.tag", "tag", "ko") => ("nodes-choice-tag-ko", Some("nodes-group-tag-karaoke")),
        ("tags.tag", "tag", "K") => ("nodes-choice-tag-K", Some("nodes-group-tag-karaoke")),
        ("tags.tag", "tag", "kt") => ("nodes-choice-tag-kt", Some("nodes-group-tag-karaoke")),
        ("textures.noise", "kind", "gradient") => ("nodes-choice-noise-gradient", None),
        ("textures.noise", "kind", "value") => ("nodes-choice-noise-value", None),
        (_, "space", "screen") => ("nodes-choice-space-screen", None),
        (_, "space", "unit") => ("nodes-choice-space-unit", None),
        ("textures.pattern", "shape", "stripes") => ("nodes-choice-pattern-stripes", None),
        ("textures.pattern", "shape", "checkers") => ("nodes-choice-pattern-checkers", None),
        ("textures.pattern", "shape", "rings") => ("nodes-choice-pattern-rings", None),
        ("textures.pattern", "shape", "linear") => ("nodes-choice-pattern-linear", None),
        ("textures.pattern", "shape", "radial") => ("nodes-choice-pattern-radial", None),
        ("units.texture_levels" | "drawings.trace", "region", "line") => {
            ("nodes-choice-region-line", None)
        }
        ("units.texture_levels" | "drawings.trace", "region", "unit") => {
            ("nodes-choice-region-unit", None)
        }
        ("units.texture_levels" | "drawings.trace", "region", "frame") => {
            ("nodes-choice-region-frame", None)
        }
        ("units.texture_levels" | "drawings.trace", "mode", "smooth") => {
            ("nodes-choice-trace-smooth", None)
        }
        ("units.texture_levels" | "drawings.trace", "mode", "blocky") => {
            ("nodes-choice-trace-blocky", None)
        }
        ("textures.cells", "output", "distance") => ("nodes-choice-cells-distance", None),
        ("textures.cells", "output", "edge") => ("nodes-choice-cells-edge", None),
        ("textures.cells", "output", "cell") => ("nodes-choice-cells-cell", None),
        ("textures.mix", "op", "mix") => ("nodes-choice-mix-mix", None),
        ("textures.mix", "op", "add") => ("nodes-choice-mix-add", None),
        ("textures.mix", "op", "multiply") => ("nodes-choice-mix-multiply", None),
        ("textures.mix", "op", "minimum") => ("nodes-choice-mix-minimum", None),
        ("textures.mix", "op", "maximum") => ("nodes-choice-mix-maximum", None),
        ("textures.image", "channel", "luma") => ("nodes-choice-image-luma", None),
        ("textures.image", "channel", "alpha") => ("nodes-choice-image-alpha", None),
        ("textures.image", "channel", "red") => ("nodes-choice-image-red", None),
        ("textures.image", "channel", "green") => ("nodes-choice-image-green", None),
        ("textures.image", "channel", "blue") => ("nodes-choice-image-blue", None),
        ("textures.image", "repeat", "none") => ("nodes-choice-image-once", None),
        ("textures.image", "repeat", "tile") => ("nodes-choice-image-tile", None),
        ("units.texture_levels", "layers", "stacked") => ("nodes-choice-layers-stacked", None),
        ("units.texture_levels", "layers", "banded") => ("nodes-choice-layers-banded", None),
        _ => ("", None),
    }
}

fn populate_choice_meta(node_type: &str, field: &mut FieldSpec) {
    if field.kind != FieldKind::Choice {
        return;
    }
    field.choices_meta = field
        .choices
        .iter()
        .map(|id| {
            let (label_key, group_key) = choice_option_meta(node_type, &field.name, id);
            ChoiceOption {
                id: id.clone(),
                label_key: label_key.to_owned(),
                group_key: group_key.map(str::to_owned),
            }
        })
        .collect();
}

fn at_least(mut spec: FieldSpec, minimum: f64) -> FieldSpec {
    spec.minimum = Some(minimum);
    spec
}

fn in_unit(mut spec: FieldSpec, unit: &str) -> FieldSpec {
    spec.unit = unit.to_owned();
    spec
}

fn in_range(mut spec: FieldSpec, minimum: f64, maximum: f64) -> FieldSpec {
    spec.minimum = Some(minimum);
    spec.maximum = Some(maximum);
    spec
}

fn region_field() -> FieldSpec {
    choice(
        "region",
        &["line", "unit", "frame"],
        "What area is traced: the unit's Line's box, the unit's own box (both grown by padding) or the whole script resolution.",
        None,
    )
}

fn padding_field() -> FieldSpec {
    in_unit(
        field(
            "padding",
            FieldKind::Number,
            json!(0),
            "Added to a line or unit box on every side, in pixels.",
        ),
        "px",
    )
}

fn cell_field() -> FieldSpec {
    in_unit(
        at_least(
            field(
                "cell",
                FieldKind::Number,
                json!(4),
                "The sampling grid's step, in pixels.",
            ),
            1.0,
        ),
        "px",
    )
}

fn tolerance_field() -> FieldSpec {
    in_unit(
        at_least(
            field(
                "tolerance",
                FieldKind::Number,
                json!(1),
                "How far a simplified outline may stray, in pixels.",
            ),
            0.0,
        ),
        "px",
    )
}

fn trace_mode_field() -> FieldSpec {
    choice(
        "mode",
        &["smooth", "blocky"],
        "Traced outlines, or one rectangle per run of same-level cells.",
        None,
    )
}

fn drawing_scale_field() -> FieldSpec {
    in_range(
        field(
            "scale",
            FieldKind::Integer,
            json!(1),
            "The drawings' \\p scale.",
        ),
        1.0,
        16.0,
    )
}

fn texture_seed_fields() -> [FieldSpec; 2] {
    [
        field(
            "seed",
            FieldKind::Integer,
            json!(0),
            "Added to the graph's seed.",
        ),
        choice(
            "scope",
            &["graph", "line", "unit", "element"],
            "One pattern for the whole run, per Line, per unit or per piece.",
            Some("graph"),
        ),
    ]
}

fn texture_offset_field() -> FieldSpec {
    field(
        "offset",
        FieldKind::Point,
        json!([0, 0]),
        "Moves the pattern by this many pixels before sampling.",
    )
}

fn texture_space_field() -> FieldSpec {
    choice(
        "space",
        &["screen", "unit"],
        "Sample at script pixels, so the pattern stays put, or from the unit's top left, so it travels with the unit.",
        None,
    )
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
    mut fields: Vec<FieldSpec>,
    dynamic_ports: bool,
) -> NodeSpec {
    for f in &mut fields {
        populate_choice_meta(id, f);
    }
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
                precision_field(),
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
            "units.texture_levels",
            "units",
            "Each unit once per level of a texture, traced over a region into drawings: level k covers where the texture is at or above its threshold (stacked) or only up to the next one (banded). A level with no area gives no unit. Drawings are in script pixels, for \\an7\\pos(0,0).",
            vec![
                port("units", Units),
                port("texture", Texture),
                port("padding", Number),
            ],
            domain_ports(vec![
                port("index", Number),
                port("count", Number),
                port("progress", Number),
                port("drawing", Drawing),
                port("clip", Tags),
                port("colour", Colour),
            ]),
            vec![
                in_range(
                    field("levels", FieldKind::Integer, json!(4), "How many levels."),
                    2.0,
                    16.0,
                ),
                field(
                    "colours",
                    FieldKind::List,
                    json!(["#FFFFFF", "#000000"]),
                    "The levels' colours as a gradient, as #RRGGBB, at least one.",
                ),
                region_field(),
                padding_field(),
                cell_field(),
                tolerance_field(),
                trace_mode_field(),
                choice(
                    "layers",
                    &["stacked", "banded"],
                    "Each level on top of the one below, or each pixel in one level only.",
                    None,
                ),
                drawing_scale_field(),
                precision_field(),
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
                precision_field(),
            ],
            false,
        ),
        node(
            "tags.tags",
            "tags",
            "Several override tags after Before, in order. Each row holds a tag and its constant value, and any row can be shown as an input port named after the tag.",
            vec![port("before", Tags)],
            vec![port("tags", Tags)],
            vec![
                field(
                    "tags",
                    FieldKind::List,
                    json!([]),
                    "The tag rows, each a tag, its value and an optional input flag.",
                ),
                precision_field(),
            ],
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
                precision_field(),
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
                precision_field(),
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
                precision_field(),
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
            "drawings.trace",
            "drawings",
            "Where a texture is at or above the threshold, traced over a region into one drawing as Texture levels traces a level: for Combine drawings, Array's path or a \\clip tag. Drawings are in script pixels.",
            vec![
                port("units", Units),
                port("texture", Texture),
                port("threshold", Number),
            ],
            vec![port("drawing", Drawing)],
            vec![
                in_range(
                    field(
                        "threshold",
                        FieldKind::Number,
                        json!(0.5),
                        "The value from which the texture is inside.",
                    ),
                    0.0,
                    1.0,
                ),
                region_field(),
                padding_field(),
                cell_field(),
                tolerance_field(),
                trace_mode_field(),
                drawing_scale_field(),
            ],
            false,
        ),
        node(
            "textures.noise",
            "textures",
            "Seeded noise from 0 to 1: improved gradient noise or value noise, summed over octaves. A Time into time moves it along its third axis. The same graph seed, node and scope give the same texture on every run and platform.",
            vec![port("time", Time), port("offset", Point)],
            vec![port("texture", Texture)],
            vec![
                field(
                    "time",
                    FieldKind::Time,
                    json!(0),
                    "Where the noise is along its third axis, in ms.",
                ),
                texture_offset_field(),
                choice(
                    "kind",
                    &["gradient", "value"],
                    "Improved gradient noise, or value noise.",
                    None,
                ),
                in_unit(
                    at_least(
                        field("size", FieldKind::Number, json!(120), "Pixels per feature."),
                        1.0,
                    ),
                    "px",
                ),
                in_range(
                    field(
                        "octaves",
                        FieldKind::Integer,
                        json!(3),
                        "Octaves summed; 1: plain noise.",
                    ),
                    1.0,
                    8.0,
                ),
                at_least(
                    field(
                        "roughness",
                        FieldKind::Number,
                        json!(0.5),
                        "Each octave's strength against the last.",
                    ),
                    0.0,
                ),
                at_least(
                    field(
                        "detail",
                        FieldKind::Number,
                        json!(2),
                        "Each octave's frequency against the last.",
                    ),
                    1.0,
                ),
                in_unit(
                    at_least(
                        field(
                            "period",
                            FieldKind::Number,
                            json!(1000),
                            "The ms one unit of time moves the noise through.",
                        ),
                        1.0,
                    ),
                    "ms",
                ),
            ]
            .into_iter()
            .chain(texture_seed_fields())
            .chain([texture_space_field()])
            .collect(),
            false,
        ),
        node(
            "textures.pattern",
            "textures",
            "An exact pattern from 0 to 1: stripes, checkers or rings, or a linear or radial gradient from `from` (0) to `to` (1).",
            vec![port("offset", Point)],
            vec![port("texture", Texture)],
            vec![
                texture_offset_field(),
                choice(
                    "shape",
                    &["stripes", "checkers", "rings", "linear", "radial"],
                    "The pattern.",
                    None,
                ),
                in_unit(
                    at_least(
                        field("size", FieldKind::Number, json!(40), "Pixels per repeat."),
                        1.0,
                    ),
                    "px",
                ),
                in_unit(
                    field(
                        "angle",
                        FieldKind::Number,
                        json!(0),
                        "Degrees counter-clockwise.",
                    ),
                    "°",
                ),
                in_range(
                    field(
                        "ratio",
                        FieldKind::Number,
                        json!(0.5),
                        "The share of each repeat that is 1, for stripes, checkers and rings.",
                    ),
                    0.0,
                    1.0,
                ),
                field(
                    "from",
                    FieldKind::Point,
                    json!([0, 0]),
                    "Where a linear or radial gradient is 0, and the rings' centre.",
                ),
                field(
                    "to",
                    FieldKind::Point,
                    json!([100, 0]),
                    "Where a linear or radial gradient is 1.",
                ),
                texture_space_field(),
            ],
            false,
        ),
        node(
            "textures.sample",
            "textures",
            "A texture's value at a point, from 0 to 1.",
            vec![port("texture", Texture), port("point", Point)],
            vec![port("value", Number)],
            vec![field(
                "point",
                FieldKind::Point,
                json!([0, 0]),
                "Where to read the texture, in script pixels.",
            )],
            false,
        ),
        node(
            "textures.cells",
            "textures",
            "Seeded cell noise from 0 to 1: one jittered point per cell, giving the distance to the nearest point, the edges between cells (the second-nearest distance minus the nearest) or one flat value per cell.",
            vec![port("offset", Point)],
            vec![port("texture", Texture)],
            vec![
                texture_offset_field(),
                in_unit(
                    at_least(
                        field("size", FieldKind::Number, json!(80), "Pixels per cell."),
                        1.0,
                    ),
                    "px",
                ),
                in_range(
                    field(
                        "jitter",
                        FieldKind::Number,
                        json!(1),
                        "How far each point may stray from its cell's centre; 0: a regular grid.",
                    ),
                    0.0,
                    1.0,
                ),
                choice(
                    "output",
                    &["distance", "edge", "cell"],
                    "The distance to the nearest point, the edges between cells, or one value per cell.",
                    None,
                ),
            ]
            .into_iter()
            .chain(texture_seed_fields())
            .chain([texture_space_field()])
            .collect(),
            false,
        ),
        node(
            "textures.mix",
            "textures",
            "Two textures combined point by point, clamped to 0 to 1: mixed by amount, added, multiplied, or the smaller or larger of the two.",
            vec![
                port("a", Texture),
                port("b", Texture),
                port("amount", Number),
            ],
            vec![port("texture", Texture)],
            vec![
                choice(
                    "op",
                    &["mix", "add", "multiply", "minimum", "maximum"],
                    "How to combine them.",
                    None,
                ),
                when(
                    in_range(
                        field(
                            "amount",
                            FieldKind::Number,
                            json!(0.5),
                            "How much of b: 0 gives a, 1 gives b.",
                        ),
                        0.0,
                        1.0,
                    ),
                    "op",
                    vec![json!("mix")],
                ),
            ],
            false,
        ),
        node(
            "textures.adjust",
            "textures",
            "A texture's values with low mapped to 0 and high to 1, clamped, and inverted if asked.",
            vec![port("texture", Texture)],
            vec![port("texture", Texture)],
            vec![
                field("low", FieldKind::Number, json!(0), "The value that becomes 0."),
                field("high", FieldKind::Number, json!(1), "The value that becomes 1."),
                field("invert", FieldKind::Bool, json!(false), "Turn 0 into 1 and 1 into 0."),
            ],
            false,
        ),
        node(
            "textures.image",
            "textures",
            "An image file beside the script, sampled from 0 to 1 for tracing into vector drawings. Cannot export to template lines.",
            vec![port("offset", Point)],
            vec![port("texture", Texture)],
            vec![
                field(
                    "file",
                    FieldKind::Text,
                    json!(""),
                    "Relative path to an image file beside the script.",
                ),
                texture_offset_field(),
                in_unit(
                    at_least(
                        field(
                            "scale",
                            FieldKind::Number,
                            json!(100),
                            "Image size as a percentage of its pixels.",
                        ),
                        1.0,
                    ),
                    "%",
                ),
                choice(
                    "channel",
                    &["luma", "alpha", "red", "green", "blue"],
                    "Which channel of the image to sample.",
                    None,
                ),
                choice(
                    "repeat",
                    &["none", "tile"],
                    "Place the image once or tile it in both directions.",
                    None,
                ),
                texture_space_field(),
            ],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugins_node_keeps_its_port_types_and_constants() {
        let port = |name: &str, port_type: &str, fallback: Option<&str>| NodePluginPort {
            name: name.to_owned(),
            port_type: port_type.to_owned(),
            fallback_json: fallback.map(str::to_owned),
        };
        let node = plugin_node_from_descriptor(NodePluginDescriptor {
            plugin: "com.example.glow".to_owned(),
            node: "glow".to_owned(),
            inputs: vec![
                port("units", "Units", None),
                port("tint", "Colour", Some("\"#FF0000\"")),
            ],
            outputs: vec![port("out", "Tags", None)],
            ..NodePluginDescriptor::default()
        });

        assert_eq!(
            plugin_of_node_type(&node.spec.id).as_deref(),
            Some("com.example.glow")
        );
        assert_eq!(
            node.spec.inputs,
            [
                PortSpec::new("units", PortType::Units),
                PortSpec::new("tint", PortType::Colour)
            ]
        );
        assert_eq!(node.spec.outputs, [PortSpec::new("out", PortType::Tags)]);
        let [tint] = &node.spec.fields[..] else {
            panic!("only the input with a default has a constant");
        };
        assert_eq!(
            (tint.name.as_str(), tint.kind, &tint.fallback),
            ("tint", FieldKind::Colour, &json!("#FF0000"))
        );
    }
}
