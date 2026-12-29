use crate::words;
use hikari_i18n::I18n;
use hikari_node_effects::{
    FieldKind, FieldSpec, GraphNode, NodeGraph, TagSpec, TagValueKind, field_spec, is_node_id,
    node_field, node_spec, node_tag_default_value, node_tag_port_type, node_tag_spec,
    node_tag_value_problem, parse_move_path, port_type_name,
};
use serde_json::Value;

/// UI metadata for one ASS tag in `tags.tag` or `tags.tags`.
#[derive(Debug, Clone, PartialEq)]
pub struct TagFieldMeta {
    pub tag: String,
    pub kind: String,
    pub value: Value,
    pub unit: String,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub range: String,
    pub mono: bool,
    pub port_type: String,
}

pub fn numeric_kind(kind: FieldKind) -> bool {
    matches!(
        kind,
        FieldKind::Number | FieldKind::Integer | FieldKind::Alpha | FieldKind::Time
    )
}

pub fn kind_name(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Number => "Number",
        FieldKind::Integer => "Integer",
        FieldKind::Text => "Text",
        FieldKind::Bool => "Bool",
        FieldKind::Colour => "Colour",
        FieldKind::Alpha => "Alpha",
        FieldKind::Time => "Time",
        FieldKind::Point => "Point",
        FieldKind::Choice => "Choice",
        FieldKind::List => "List",
        FieldKind::Ports => "Ports",
        FieldKind::Graph => "Graph",
    }
}

pub fn tag_kind_name(kind: TagValueKind) -> &'static str {
    match kind {
        TagValueKind::Number => "Number",
        TagValueKind::Integer => "Integer",
        TagValueKind::Alpha => "Alpha",
        TagValueKind::Colour => "Colour",
        TagValueKind::Point => "Point",
        TagValueKind::Clip => "Clip",
        TagValueKind::Font => "Font",
        TagValueKind::Style => "Style",
        TagValueKind::Raw => "Text",
        TagValueKind::Fade7 => "Fade7",
    }
}

/// Converts a user-supplied JSON value into the canonical JSON type for `spec`.
pub fn field_json(spec: Option<&FieldSpec>, value: &Value) -> Value {
    let Some(spec) = spec else {
        return value.clone();
    };
    if numeric_kind(spec.kind)
        && let Some(s) = value.as_str()
    {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Value::Null;
        }
        return match trimmed.parse::<f64>() {
            Ok(d) if d.is_finite() => {
                if spec.kind == FieldKind::Integer {
                    Value::from(d.round() as i64)
                } else {
                    Value::from(d)
                }
            }
            _ => Value::String(trimmed.to_owned()),
        };
    }
    if spec.kind == FieldKind::Integer
        && let Some(d) = value.as_f64()
    {
        return Value::from(d.round() as i64);
    }
    value.clone()
}

pub(crate) fn point_slots(value: &Value) -> [Value; 2] {
    match value.as_array().map(Vec::as_slice) {
        Some([x, y]) => [x.clone(), y.clone()],
        _ => [Value::from(0), Value::from(0)],
    }
}

pub(crate) fn with_own_slots(node: &GraphNode, field: &str, value: &Value) -> Value {
    match value.as_array().map(Vec::as_slice) {
        Some([x, y]) if x.is_null() || y.is_null() => {
            let [own_x, own_y] = point_slots(&node_field(node, field));
            let or_own = |slot: &Value, own| if slot.is_null() { own } else { slot.clone() };
            Value::Array(vec![or_own(x, own_x), or_own(y, own_y)])
        }
        _ => value.clone(),
    }
}

pub(crate) fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

/// Why a typed value or name can't be used.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    AtLeast(f64),
    AtMost(f64),
    Between(f64, f64),
    NotANumber,
    NotWhole,
    NotAFade,
    NotAPoint,
    NotAColour,
    NotAPath,
    NoName,
    NameCharacters,
    NameTaken(String),
}

impl Refusal {
    pub fn text(&self, i18n: Option<&I18n>) -> String {
        let plain = |id| words(i18n, id, &[]);
        match self {
            Self::AtLeast(min) => words(i18n, "node-effects-at-least", &[&format_number(*min)]),
            Self::AtMost(max) => words(i18n, "node-effects-at-most", &[&format_number(*max)]),
            Self::Between(min, max) => words(
                i18n,
                "node-effects-between-and",
                &[&format_number(*min), &format_number(*max)],
            ),
            Self::NotANumber => plain("node-effects-enter-a-number"),
            Self::NotWhole => plain("node-effects-enter-a-whole-number"),
            Self::NotAFade => plain("node-effects-enter-alpha-values-0-255"),
            Self::NotAPoint => plain("node-effects-enter-x-and-y-as"),
            Self::NotAColour => plain("node-effects-enter-a-colour-as-rrggbb"),
            Self::NotAPath => plain("node-effects-enter-at-least-two-points"),
            Self::NoName => plain("node-effects-enter-a-name"),
            Self::NameCharacters => plain("node-effects-use-only-letters-digits-and"),
            Self::NameTaken(name) => words(i18n, "node-effects-another-node-is-called", &[name]),
        }
    }
}

pub fn range_text(minimum: Option<f64>, maximum: Option<f64>, i18n: Option<&I18n>) -> String {
    match (minimum, maximum) {
        (Some(min), Some(max)) => format!("{} – {}", format_number(min), format_number(max)),
        (Some(min), None) => Refusal::AtLeast(min).text(i18n),
        (None, Some(max)) => Refusal::AtMost(max).text(i18n),
        (None, None) => String::new(),
    }
}

pub(crate) fn unit_text(unit: &str, i18n: Option<&I18n>) -> String {
    match unit {
        "px" => words(i18n, "node-effects-px", &[]),
        "cs" => words(i18n, "node-effects-cs", &[]),
        "ms" => words(i18n, "node-effects-ms-22ac97cf", &[]),
        _ => unit.to_owned(),
    }
}

fn out_of_range(minimum: Option<f64>, maximum: Option<f64>, v: f64) -> Option<Refusal> {
    let below = minimum.is_some_and(|min| v < min);
    let above = maximum.is_some_and(|max| v > max);
    if !below && !above {
        return None;
    }
    match (minimum, maximum) {
        (Some(min), Some(max)) => Some(Refusal::Between(min, max)),
        (Some(min), None) => Some(Refusal::AtLeast(min)),
        (None, Some(max)) => Some(Refusal::AtMost(max)),
        (None, None) => None,
    }
}

pub fn tag_field_meta(tag: &str, i18n: Option<&I18n>) -> Option<TagFieldMeta> {
    let spec = node_tag_spec(tag)?;
    Some(meta_for_tag(spec, i18n))
}

pub(crate) fn meta_for_tag(spec: &TagSpec, i18n: Option<&I18n>) -> TagFieldMeta {
    TagFieldMeta {
        tag: spec.name.to_owned(),
        kind: tag_kind_name(spec.kind).to_owned(),
        value: node_tag_default_value(spec.name),
        unit: unit_text(spec.unit, i18n),
        minimum: spec.minimum,
        maximum: spec.maximum,
        range: range_text(spec.minimum, spec.maximum, i18n),
        mono: spec.kind == TagValueKind::Raw,
        port_type: port_type_name(node_tag_port_type(spec.name)).to_owned(),
    }
}

pub(crate) fn active_tag_spec(nodes: &[&GraphNode]) -> Option<TagSpec> {
    let first_node = *nodes.first()?;
    if first_node.node_type != "tags.tag" || !nodes.iter().all(|n| n.node_type == "tags.tag") {
        return None;
    }
    let first = node_field(first_node, "tag");
    let tag_name = first.as_str()?;
    if !nodes.iter().all(|n| node_field(n, "tag") == first) {
        return None;
    }
    node_tag_spec(tag_name).copied()
}

pub fn field_refusal(nodes: &[&GraphNode], field_name: &str, value: &Value) -> Option<Refusal> {
    let first = *nodes.first()?;
    if !nodes.iter().all(|n| n.node_type == first.node_type) {
        return None;
    }
    let spec = node_spec(&first.node_type)?;
    let f = field_spec(&spec, field_name)?;

    if let Some(ts) = active_tag_spec(nodes) {
        if f.name == "value" && matches!(ts.kind, TagValueKind::Number | TagValueKind::Integer) {
            let j = field_json(Some(f), value);
            let Some(num) = j.as_f64() else {
                return Some(Refusal::NotANumber);
            };
            if ts.kind == TagValueKind::Integer && num != num.floor() {
                return Some(Refusal::NotWhole);
            }
            return out_of_range(ts.minimum, ts.maximum, num);
        }
        if f.name == "fade" {
            let j = field_json(Some(f), value);
            if node_tag_value_problem(&ts, &j).is_some() {
                return Some(Refusal::NotAFade);
            }
            return None;
        }
    }

    let j = field_json(Some(f), value);
    if numeric_kind(f.kind) {
        let Some(num) = j.as_f64() else {
            return Some(Refusal::NotANumber);
        };
        let (min, max) = if f.kind == FieldKind::Alpha {
            (Some(0.0), Some(255.0))
        } else {
            (f.minimum, f.maximum)
        };
        return out_of_range(min, max, num);
    }

    if f.kind == FieldKind::Point {
        let ok = j
            .as_array()
            .is_some_and(|arr| arr.len() == 2 && arr.iter().all(|v| v.is_number()));
        return (!ok).then_some(Refusal::NotAPoint);
    }

    if f.kind == FieldKind::Colour {
        let ok = value.as_str().is_some_and(|s| {
            let bytes = s.as_bytes();
            bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
        });
        return (!ok).then_some(Refusal::NotAColour);
    }

    if first.node_type == "tags.move" && f.name == "path" {
        let text = value.as_str().unwrap_or("");
        if !text.trim().is_empty() && parse_move_path(text).is_err() {
            return Some(Refusal::NotAPath);
        }
    }

    None
}

pub fn node_name_refusal(graph: Option<&NodeGraph>, from: &str, to: &str) -> Option<Refusal> {
    if from == to {
        return None;
    }
    if to.is_empty() {
        return Some(Refusal::NoName);
    }
    if !is_node_id(to) {
        return Some(Refusal::NameCharacters);
    }
    if graph.is_some_and(|v| v.nodes.iter().any(|n| n.id == to)) {
        return Some(Refusal::NameTaken(to.to_owned()));
    }
    None
}
