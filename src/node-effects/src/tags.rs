use hikari_lua_protocol::NodeColour;
use serde_json::{Value, json};

use crate::catalogue::PortType;

/// Maximum fractional decimal places accepted by [`TagPrecision::Fixed`].
pub const MAX_TAG_PRECISION: u8 = 6;

/// Rounding precision override for ASS tags emitted by a tag-writing node (#1641).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TagPrecision {
    #[default]
    Auto,
    Fixed(u8),
}

impl TagPrecision {
    pub const fn fixed(decimals: u8) -> Self {
        if decimals > MAX_TAG_PRECISION {
            Self::Fixed(MAX_TAG_PRECISION)
        } else {
            Self::Fixed(decimals)
        }
    }

    /// Parses a node `"precision"` field (`"auto"` or integer/string `"0"`..=`"6"`).
    pub fn from_json(value: &Value) -> Self {
        if let Some(s) = value.as_str() {
            if s == "auto" {
                return Self::Auto;
            }
            if let Ok(d) = s.parse::<u8>() {
                return Self::fixed(d);
            }
        }
        if let Some(n) = value.as_u64() {
            return Self::fixed(n.min(u64::from(MAX_TAG_PRECISION)) as u8);
        }
        Self::Auto
    }

    /// Returns `None` for [`TagPrecision::Auto`] so saved graphs omit default precision.
    pub fn to_json(self) -> Option<Value> {
        match self {
            Self::Auto => None,
            Self::Fixed(d) => Some(json!(d.min(MAX_TAG_PRECISION).to_string())),
        }
    }
}

/// Default decimal places for an ASS override tag per #1641 (Q1157).
///
/// Returns `None` for non-numeric / raw / vector-drawing tags left untouched.
pub fn tag_default_decimals(tag: &str) -> Option<u8> {
    match tag {
        "pos" | "org" | "move" | "clip" | "iclip" | "fs" | "fsp" | "pbo" | "fax" | "fay" => Some(3),
        "fscx" | "fscy" | "bord" | "xbord" | "ybord" | "shad" | "xshad" | "yshad" | "blur"
        | "be" | "frx" | "fry" | "frz" | "fr" | "t" => Some(2),
        "alpha" | "1a" | "2a" | "3a" | "4a" | "c" | "1c" | "2c" | "3c" | "4c" | "an" | "a"
        | "b" | "i" | "u" | "s" | "q" | "p" | "fe" | "k" | "kf" | "ko" | "K" | "kt" | "fad"
        | "fade" => Some(0),
        _ => None,
    }
}

/// Resolves the decimal count for `tag` under `precision`.
///
/// Integer, alpha, colour, karaoke, and millisecond time tags stay integer (`0`) regardless of
/// any per-node fractional override.
pub fn resolve_tag_decimals(tag: &str, precision: TagPrecision) -> u8 {
    if tag_default_decimals(tag) == Some(0) {
        return 0;
    }
    match precision {
        TagPrecision::Auto => tag_default_decimals(tag).unwrap_or(2),
        TagPrecision::Fixed(d) => d.min(MAX_TAG_PRECISION),
    }
}

/// Formats a numeric ASS tag value rounded half away from zero to `decimals` places (#1641).
///
/// Non-finite values become `"0"`, `-0` normalizes to `"0"`, trailing fractional zeros are
/// stripped, and extreme magnitudes format without `i64` overflow.
pub fn format_tag_number(value: f64, decimals: u8) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    let d = decimals.min(MAX_TAG_PRECISION);
    if d == 0 || value.abs() >= 1e15 {
        let rounded = value.round();
        if rounded == 0.0 {
            return "0".to_owned();
        }
        return format!("{rounded:.0}");
    }
    let scale = 10_f64.powi(i32::from(d));
    let rounded = (value * scale).round() / scale;
    if rounded == 0.0 {
        return "0".to_owned();
    }
    let mut s = format!("{rounded:.prec$}", prec = usize::from(d));
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        return "0".to_owned();
    }
    s
}

/// Formats a numeric value for `tag` using [`resolve_tag_decimals`] and [`format_tag_number`].
pub fn format_tag_value(tag: &str, value: f64, precision: TagPrecision) -> String {
    format_tag_number(value, resolve_tag_decimals(tag, precision))
}

/// Formats an integer ASS tag value (time ms, flag, or centisecond duration) without `i64` overflow.
pub fn format_tag_int(value: f64) -> String {
    format_tag_number(value, 0)
}

/// Formats an ASS alpha byte (`&HXX&`), rounding half away from zero and clamping to `0..=255`.
pub fn format_tag_alpha(value: f64) -> String {
    let byte = if value.is_finite() {
        value.round().clamp(0.0, 255.0) as u8
    } else {
        0
    };
    format!("&H{byte:02X}&")
}

/// Formats an ASS BGR hex colour (`&HBBGGRR&`), clamping each channel to `0..=255`.
pub fn format_tag_colour(colour: NodeColour) -> String {
    let r = colour.r.clamp(0, 255) as u8;
    let g = colour.g.clamp(0, 255) as u8;
    let b = colour.b.clamp(0, 255) as u8;
    format!("&H{b:02X}{g:02X}{r:02X}&")
}

/// Typed value category carried by an ASS override tag in `tags.tag` and `tags.tags`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagValueKind {
    Number,
    Integer,
    Alpha,
    Colour,
    Point,
    Clip,
    Font,
    Style,
    Raw,
    Fade7,
}

/// Metadata and range constraints for one ASS override tag in node effects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TagSpec {
    pub name: &'static str,
    pub kind: TagValueKind,
    pub unit: &'static str,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub number_default: f64,
}

const fn tag(
    name: &'static str,
    kind: TagValueKind,
    unit: &'static str,
    minimum: Option<f64>,
    maximum: Option<f64>,
    number_default: f64,
) -> TagSpec {
    TagSpec {
        name,
        kind,
        unit,
        minimum,
        maximum,
        number_default,
    }
}

const TAG_SPECS: [TagSpec; 51] = [
    tag("an", TagValueKind::Integer, "", Some(1.0), Some(9.0), 2.0),
    tag("pos", TagValueKind::Point, "", None, None, 0.0),
    tag("org", TagValueKind::Point, "", None, None, 0.0),
    tag("clip", TagValueKind::Clip, "", None, None, 0.0),
    tag("iclip", TagValueKind::Clip, "", None, None, 0.0),
    tag("1c", TagValueKind::Colour, "", None, None, 0.0),
    tag("2c", TagValueKind::Colour, "", None, None, 0.0),
    tag("3c", TagValueKind::Colour, "", None, None, 0.0),
    tag("4c", TagValueKind::Colour, "", None, None, 0.0),
    tag("1a", TagValueKind::Alpha, "", Some(0.0), Some(255.0), 0.0),
    tag("2a", TagValueKind::Alpha, "", Some(0.0), Some(255.0), 0.0),
    tag("3a", TagValueKind::Alpha, "", Some(0.0), Some(255.0), 0.0),
    tag("4a", TagValueKind::Alpha, "", Some(0.0), Some(255.0), 0.0),
    tag(
        "alpha",
        TagValueKind::Alpha,
        "",
        Some(0.0),
        Some(255.0),
        0.0,
    ),
    tag("bord", TagValueKind::Number, "px", Some(0.0), None, 2.0),
    tag("xbord", TagValueKind::Number, "px", Some(0.0), None, 2.0),
    tag("ybord", TagValueKind::Number, "px", Some(0.0), None, 2.0),
    tag("shad", TagValueKind::Number, "px", Some(0.0), None, 2.0),
    tag("xshad", TagValueKind::Number, "px", None, None, 0.0),
    tag("yshad", TagValueKind::Number, "px", None, None, 0.0),
    tag("be", TagValueKind::Number, "", Some(0.0), None, 0.0),
    tag("blur", TagValueKind::Number, "px", Some(0.0), None, 0.0),
    tag("fs", TagValueKind::Number, "px", Some(0.0), None, 40.0),
    tag("fscx", TagValueKind::Number, "%", Some(0.0), None, 100.0),
    tag("fscy", TagValueKind::Number, "%", Some(0.0), None, 100.0),
    tag("fsp", TagValueKind::Number, "px", None, None, 0.0),
    tag("frx", TagValueKind::Number, "°", None, None, 0.0),
    tag("fry", TagValueKind::Number, "°", None, None, 0.0),
    tag("frz", TagValueKind::Number, "°", None, None, 0.0),
    tag("fax", TagValueKind::Number, "", None, None, 0.0),
    tag("fay", TagValueKind::Number, "", None, None, 0.0),
    tag("b", TagValueKind::Integer, "", Some(0.0), Some(900.0), 1.0),
    tag("i", TagValueKind::Integer, "", Some(0.0), Some(1.0), 1.0),
    tag("u", TagValueKind::Integer, "", Some(0.0), Some(1.0), 1.0),
    tag("s", TagValueKind::Integer, "", Some(0.0), Some(1.0), 1.0),
    tag("q", TagValueKind::Integer, "", Some(0.0), Some(3.0), 0.0),
    tag("p", TagValueKind::Integer, "", Some(0.0), None, 1.0),
    tag("k", TagValueKind::Number, "cs", Some(0.0), None, 0.0),
    tag("kf", TagValueKind::Number, "cs", Some(0.0), None, 0.0),
    tag("ko", TagValueKind::Number, "cs", Some(0.0), None, 0.0),
    tag("K", TagValueKind::Number, "cs", Some(0.0), None, 0.0),
    tag("fn", TagValueKind::Font, "", None, None, 0.0),
    tag("r", TagValueKind::Style, "", None, None, 0.0),
    tag("raw", TagValueKind::Raw, "", None, None, 0.0),
    tag("kt", TagValueKind::Number, "cs", Some(0.0), None, 0.0),
    tag("fe", TagValueKind::Integer, "", Some(0.0), Some(255.0), 1.0),
    tag("pbo", TagValueKind::Number, "px", None, None, 0.0),
    tag("a", TagValueKind::Integer, "", Some(1.0), Some(11.0), 2.0),
    tag("fr", TagValueKind::Number, "°", None, None, 0.0),
    tag("c", TagValueKind::Colour, "", None, None, 0.0),
    tag("fade", TagValueKind::Fade7, "", None, None, 0.0),
];

/// Returns all 51 supported ASS override tag specifications.
pub fn node_tag_specs() -> &'static [TagSpec] {
    &TAG_SPECS
}

/// Looks up one tag specification by name (without leading backslash).
pub fn node_tag_spec(name: &str) -> Option<&'static TagSpec> {
    TAG_SPECS.iter().find(|spec| spec.name == name)
}

/// Returns every supported tag name in catalogue order.
pub fn node_tag_names() -> Vec<String> {
    TAG_SPECS.iter().map(|s| s.name.to_owned()).collect()
}

/// Returns the port type exposed when a `tags.tags` row is shown as an input port.
pub fn node_tag_port_type(name: &str) -> PortType {
    let Some(spec) = node_tag_spec(name) else {
        return PortType::Number;
    };
    match spec.kind {
        TagValueKind::Number | TagValueKind::Integer => PortType::Number,
        TagValueKind::Alpha => PortType::Alpha,
        TagValueKind::Colour => PortType::Colour,
        TagValueKind::Point => PortType::Point,
        TagValueKind::Clip => PortType::Drawing,
        TagValueKind::Font | TagValueKind::Style | TagValueKind::Raw | TagValueKind::Fade7 => {
            PortType::Text
        }
    }
}

/// Returns the default constant JSON value for `name`.
pub fn node_tag_default_value(name: &str) -> Value {
    let Some(spec) = node_tag_spec(name) else {
        return json!(0);
    };
    match spec.kind {
        TagValueKind::Number => json!(spec.number_default),
        TagValueKind::Integer | TagValueKind::Alpha => json!(spec.number_default as i64),
        TagValueKind::Colour => json!("#FFFFFF"),
        TagValueKind::Point => json!([0, 0]),
        TagValueKind::Clip => json!([0, 0, 0, 0]),
        TagValueKind::Font | TagValueKind::Style | TagValueKind::Raw => json!(""),
        TagValueKind::Fade7 => json!([255, 0, 255, 0, 300, 700, 1000]),
    }
}

pub(crate) fn is_hex_colour(value: &Value) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

pub(crate) fn is_whole_number(value: &Value) -> bool {
    if value.is_i64() || value.is_u64() {
        return true;
    }
    value
        .as_f64()
        .is_some_and(|v| v.is_finite() && v == v.floor())
}

fn is_finite_numbers(value: &Value, count: usize) -> bool {
    let Some(arr) = value.as_array() else {
        return false;
    };
    arr.len() == count && arr.iter().all(|v| v.as_f64().is_some_and(f64::is_finite))
}

/// Validates a tag value against `spec`, returning a human-readable problem message on mismatch.
pub fn node_tag_value_problem(spec: &TagSpec, value: &Value) -> Option<String> {
    match spec.kind {
        TagValueKind::Number => {
            let Some(v) = value.as_f64().filter(|v| v.is_finite()) else {
                return Some("is not a finite number".to_owned());
            };
            if spec.minimum.is_some_and(|min| v < min) {
                return Some("is below its minimum".to_owned());
            }
            if spec.maximum.is_some_and(|max| v > max) {
                return Some("is above its maximum".to_owned());
            }
            None
        }
        TagValueKind::Integer => {
            if !is_whole_number(value) {
                return Some("is not a whole number".to_owned());
            }
            let v = value.as_f64().unwrap_or(0.0);
            if spec.minimum.is_some_and(|min| v < min) {
                return Some("is below its minimum".to_owned());
            }
            if spec.maximum.is_some_and(|max| v > max) {
                return Some("is above its maximum".to_owned());
            }
            None
        }
        TagValueKind::Alpha => {
            let v = value.as_f64().unwrap_or(-1.0);
            if !is_whole_number(value) || !(0.0..=255.0).contains(&v) {
                return Some("is not an alpha from 0 to 255".to_owned());
            }
            None
        }
        TagValueKind::Colour => {
            (!is_hex_colour(value)).then(|| "is not a colour as #RRGGBB".to_owned())
        }
        TagValueKind::Point => {
            (!is_finite_numbers(value, 2)).then(|| "is not a point as [x, y]".to_owned())
        }
        TagValueKind::Clip => {
            if value.is_string() || is_finite_numbers(value, 4) {
                None
            } else {
                Some("is not a rectangle [x1, y1, x2, y2] or drawing text".to_owned())
            }
        }
        TagValueKind::Font | TagValueKind::Style | TagValueKind::Raw => {
            (!value.is_string()).then(|| "is not text".to_owned())
        }
        TagValueKind::Fade7 => {
            if !is_finite_numbers(value, 7) {
                return Some("is not 7 fade values [a1, a2, a3, t1, t2, t3, t4]".to_owned());
            }
            let arr = value.as_array().expect("checked length 7");
            for v in &arr[..3] {
                let n = v.as_f64().unwrap_or(-1.0);
                if !is_whole_number(v) || !(0.0..=255.0).contains(&n) {
                    return Some("has a fade alpha outside 0 to 255".to_owned());
                }
            }
            None
        }
    }
}
