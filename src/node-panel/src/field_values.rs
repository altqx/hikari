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

pub(crate) fn format_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

pub fn range_text(minimum: Option<f64>, maximum: Option<f64>) -> String {
    match (minimum, maximum) {
        (Some(min), Some(max)) => format!("{} – {}", format_num(min), format_num(max)),
        (Some(min), None) => format!("At least {}", format_num(min)),
        (None, Some(max)) => format!("At most {}", format_num(max)),
        (None, None) => String::new(),
    }
}

pub(crate) fn out_of_range(minimum: Option<f64>, maximum: Option<f64>, v: f64) -> Option<String> {
    let below = minimum.is_some_and(|min| v < min);
    let above = maximum.is_some_and(|max| v > max);
    if !below && !above {
        return None;
    }
    match (minimum, maximum) {
        (Some(min), Some(max)) => Some(format!(
            "Between {} and {}",
            format_num(min),
            format_num(max)
        )),
        (Some(min), None) => Some(format!("At least {}", format_num(min))),
        (None, Some(max)) => Some(format!("At most {}", format_num(max))),
        (None, None) => None,
    }
}

pub fn tag_field_meta(tag: &str) -> Option<TagFieldMeta> {
    let spec = node_tag_spec(tag)?;
    Some(meta_for_tag(spec))
}

pub(crate) fn meta_for_tag(spec: &TagSpec) -> TagFieldMeta {
    TagFieldMeta {
        tag: spec.name.to_owned(),
        kind: tag_kind_name(spec.kind).to_owned(),
        value: node_tag_default_value(spec.name),
        unit: spec.unit.to_owned(),
        minimum: spec.minimum,
        maximum: spec.maximum,
        range: range_text(spec.minimum, spec.maximum),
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

pub fn field_refusal(nodes: &[&GraphNode], field_name: &str, value: &Value) -> Option<String> {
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
                return Some("Enter a number".to_owned());
            };
            if ts.kind == TagValueKind::Integer && num != num.floor() {
                return Some("Enter a whole number".to_owned());
            }
            return out_of_range(ts.minimum, ts.maximum, num);
        }
        if f.name == "fade" {
            let j = field_json(Some(f), value);
            if node_tag_value_problem(&ts, &j).is_some() {
                return Some("Enter alpha values 0–255 and times in ms".to_owned());
            }
            return None;
        }
    }

    let j = field_json(Some(f), value);
    if numeric_kind(f.kind) {
        let Some(num) = j.as_f64() else {
            return Some("Enter a number".to_owned());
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
        return (!ok).then(|| "Enter X and Y as numbers".to_owned());
    }

    if f.kind == FieldKind::Colour {
        let ok = value.as_str().is_some_and(|s| {
            let bytes = s.as_bytes();
            bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
        });
        return (!ok).then(|| "Enter a colour as #RRGGBB".to_owned());
    }

    if first.node_type == "tags.move" && f.name == "path" {
        let text = value.as_str().unwrap_or("");
        if !text.trim().is_empty() && parse_move_path(text).is_err() {
            return Some("Enter at least two points as x1, y1, x2, y2…".to_owned());
        }
    }

    None
}

pub fn node_name_refusal(graph: Option<&NodeGraph>, from: &str, to: &str) -> Option<String> {
    if from == to {
        return None;
    }
    if to.is_empty() {
        return Some("Enter a name".to_owned());
    }
    if !is_node_id(to) {
        return Some("Use only letters, digits, _ and -".to_owned());
    }
    if graph.is_some_and(|v| v.nodes.iter().any(|n| n.id == to)) {
        return Some(format!("Another node is called “{to}”."));
    }
    None
}
