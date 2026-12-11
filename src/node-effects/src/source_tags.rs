use std::collections::BTreeSet;

use hikari_lua_protocol::{NodeColour, NodePoint};
use hikari_override_tags::{TagName, TokenKind, parse_colour, parse_hex, tokenize};

use crate::karaoke_layout::{StyleColour, StyleInfo};

/// Unit granularity used when collecting source ASS override tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceUnit {
    Line,
    Syl,
    Char,
    Furi,
}

/// Effective ASS visual state extracted from a unit's source override tags + style fallback.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceTagValues {
    pub position: NodePoint,
    pub origin: NodePoint,
    pub primary: NodeColour,
    pub secondary: NodeColour,
    pub outline: NodeColour,
    pub back: NodeColour,
    pub primary_alpha: f64,
    pub secondary_alpha: f64,
    pub outline_alpha: f64,
    pub back_alpha: f64,
    pub size: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation: f64,
    pub alignment: f64,
    pub has_position: bool,
}

impl Default for SourceTagValues {
    fn default() -> Self {
        Self {
            position: NodePoint::default(),
            origin: NodePoint::default(),
            primary: NodeColour::default(),
            secondary: NodeColour::default(),
            outline: NodeColour::default(),
            back: NodeColour::default(),
            primary_alpha: 0.0,
            secondary_alpha: 0.0,
            outline_alpha: 0.0,
            back_alpha: 0.0,
            size: 0.0,
            scale_x: 100.0,
            scale_y: 100.0,
            rotation: 0.0,
            alignment: 2.0,
            has_position: false,
        }
    }
}

fn is_karaoke_tag(name: TagName, raw_name: &str) -> bool {
    matches!(
        name,
        TagName::K | TagName::CapitalK | TagName::Kf | TagName::Ko | TagName::Kt
    ) || matches!(raw_name, "k" | "K" | "kf" | "ko" | "kt")
}

fn parse_raw_tag_block(inner: &str) -> Vec<(TagName, String, String)> {
    let wrapped = format!("{{{inner}}}");
    let tokens = tokenize(&wrapped);
    let mut out = Vec::new();
    for tok in tokens {
        if let TokenKind::Tag {
            name,
            name_span,
            value_span,
        } = tok.kind
        {
            let raw_name = name_span.as_str(&wrapped);
            if raw_name.is_empty() {
                continue;
            }
            out.push((
                name,
                raw_name.to_owned(),
                value_span.as_str(&wrapped).to_owned(),
            ));
        }
    }
    out
}

fn serialize_non_karaoke(inner: &str) -> String {
    let mut out = String::new();
    for (name, raw_name, value) in parse_raw_tag_block(inner) {
        if is_karaoke_tag(name, &raw_name) {
            continue;
        }
        out.push('\\');
        out.push_str(&raw_name);
        out.push_str(&value);
    }
    out
}

fn first_override_block(text: &str) -> String {
    if !text.starts_with('{') {
        return String::new();
    }
    let Some(close) = text.find('}') else {
        return String::new();
    };
    serialize_non_karaoke(&text[1..close])
}

fn all_override_blocks(text: &str) -> String {
    let mut out = String::new();
    let tokens = tokenize(text);
    for tok in tokens {
        if let TokenKind::Tag {
            name,
            name_span,
            value_span,
        } = tok.kind
        {
            let raw_name = name_span.as_str(text);
            if raw_name.is_empty() || is_karaoke_tag(name, raw_name) {
                continue;
            }
            out.push('\\');
            out.push_str(raw_name);
            out.push_str(value_span.as_str(text));
        }
    }
    out
}

fn blocks_up_to_byte(text: &str, byte_offset: usize) -> String {
    let mut out = String::new();
    let mut plain_bytes = 0usize;
    for tok in tokenize(text) {
        match tok.kind {
            TokenKind::PlainText => {
                plain_bytes += tok.span.len();
                if plain_bytes > byte_offset {
                    break;
                }
            }
            TokenKind::Tag {
                name,
                name_span,
                value_span,
            } if plain_bytes <= byte_offset => {
                let raw_name = name_span.as_str(text);
                if !raw_name.is_empty() && !is_karaoke_tag(name, raw_name) {
                    out.push('\\');
                    out.push_str(raw_name);
                    out.push_str(value_span.as_str(text));
                }
            }
            _ => {}
        }
    }
    out
}

fn parse_double(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let t = t.strip_prefix('+').unwrap_or(t);
    let v = t.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

fn split_paren_args(value: &str) -> Vec<&str> {
    let Some(open) = value.find('(') else {
        return Vec::new();
    };
    let Some(close) = value.rfind(')') else {
        return Vec::new();
    };
    if close <= open {
        return Vec::new();
    }
    value[open + 1..close].split(',').collect()
}

fn is_rect_clip(value: &str) -> bool {
    let args = split_paren_args(value);
    args.len() == 4 && args.iter().all(|a| parse_double(a).is_some())
}

fn canonical_name(name: TagName, raw_name: &str) -> String {
    name.canonical()
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| raw_name.to_owned())
}

fn conflict_key(name: TagName, raw_name: &str, value: &str) -> String {
    let canon = canonical_name(name, raw_name);
    match canon.as_str() {
        "pos" | "move" => "pos_move".to_owned(),
        "fad" | "fade" => "fade".to_owned(),
        "a" | "an" => "an".to_owned(),
        "clip" | "iclip" => {
            if is_rect_clip(value) {
                "clip_rect".to_owned()
            } else {
                "clip_vec".to_owned()
            }
        }
        _ => canon,
    }
}

struct TransformParts {
    prefix: String,
    inner: Vec<(TagName, String, String)>,
}

fn split_transform(value: &str) -> Option<TransformParts> {
    let open = value.find('(')?;
    let close = value.rfind(')')?;
    if close <= open {
        return None;
    }
    let inside = &value[open + 1..close];
    let Some(slash) = inside.find('\\') else {
        return Some(TransformParts {
            prefix: inside.to_owned(),
            inner: Vec::new(),
        });
    };
    Some(TransformParts {
        prefix: inside[..slash].to_owned(),
        inner: parse_raw_tag_block(&inside[slash..]),
    })
}

fn legacy_alignment(a: i32) -> Option<i32> {
    match a {
        1 => Some(1),
        2 => Some(2),
        3 => Some(3),
        5 => Some(7),
        6 => Some(8),
        7 => Some(9),
        9 => Some(4),
        10 => Some(5),
        11 => Some(6),
        _ => None,
    }
}

fn to_node_colour(c: StyleColour) -> NodeColour {
    NodeColour {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

fn style_alpha(style: &StyleInfo, field_index: usize) -> f64 {
    let Some(raw) = style.fields.get(field_index) else {
        return 0.0;
    };
    f64::from(parse_colour(raw.trim()).a)
}

fn parse_tag_colour(value: &str) -> Option<NodeColour> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let c = parse_colour(trimmed);
    Some(NodeColour {
        r: i32::from(c.r),
        g: i32::from(c.g),
        b: i32::from(c.b),
    })
}

fn parse_tag_alpha(value: &str) -> Option<f64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let hex = parse_hex(trimmed).unwrap_or(0);
    Some(f64::from((hex & 0xFF) as u8))
}

/// Source override tags carried by a unit, with karaoke timing tags stripped.
pub fn unit_source_tags(
    line_text: &str,
    unit: SourceUnit,
    syl_index: i32,
    syl_raw: &str,
    char_byte_offset: usize,
) -> String {
    match unit {
        SourceUnit::Line => all_override_blocks(line_text),
        SourceUnit::Syl => {
            if syl_index <= 1 {
                all_override_blocks(syl_raw)
            } else {
                format!(
                    "{}{}",
                    first_override_block(line_text),
                    all_override_blocks(syl_raw)
                )
            }
        }
        SourceUnit::Char => {
            if syl_index <= 1 {
                blocks_up_to_byte(syl_raw, char_byte_offset)
            } else {
                format!(
                    "{}{}",
                    first_override_block(line_text),
                    blocks_up_to_byte(syl_raw, char_byte_offset)
                )
            }
        }
        SourceUnit::Furi => {
            let before_bar = syl_raw.split_once('|').map_or(syl_raw, |(left, _)| left);
            if syl_index == 1 {
                all_override_blocks(before_bar)
            } else if syl_index > 1 {
                format!(
                    "{}{}",
                    first_override_block(line_text),
                    all_override_blocks(before_bar)
                )
            } else {
                first_override_block(line_text)
            }
        }
    }
}

/// Merges surviving source override tags before `graph_tags`, with graph tags winning conflicts.
pub fn merge_source_and_graph_tags(source_tags: &str, graph_tags: &str) -> String {
    if source_tags.is_empty() {
        return graph_tags.to_owned();
    }
    if graph_tags.is_empty() {
        return source_tags.to_owned();
    }

    let mut graph_top = BTreeSet::new();
    let mut graph_anim = BTreeSet::new();
    for (name, raw_name, value) in parse_raw_tag_block(graph_tags) {
        if raw_name == "t" {
            if let Some(parts) = split_transform(&value) {
                for (in_name, in_raw, in_val) in parts.inner {
                    graph_anim.insert(conflict_key(in_name, &in_raw, &in_val));
                }
            }
            continue;
        }
        graph_top.insert(conflict_key(name, &raw_name, &value));
    }

    let mut kept = String::new();
    for (name, raw_name, value) in parse_raw_tag_block(source_tags) {
        if raw_name == "t" {
            let Some(parts) = split_transform(&value) else {
                continue;
            };
            let mut surviving = String::new();
            for (in_name, in_raw, in_val) in parts.inner {
                let key = conflict_key(in_name, &in_raw, &in_val);
                if graph_top.contains(&key) || graph_anim.contains(&key) {
                    continue;
                }
                surviving.push('\\');
                surviving.push_str(&in_raw);
                surviving.push_str(&in_val);
            }
            if !surviving.is_empty() {
                kept.push_str("\\t(");
                kept.push_str(&parts.prefix);
                kept.push_str(&surviving);
                kept.push(')');
            }
            continue;
        }
        if graph_top.contains(&conflict_key(name, &raw_name, &value)) {
            continue;
        }
        kept.push('\\');
        kept.push_str(&raw_name);
        kept.push_str(&value);
    }
    kept.push_str(graph_tags);
    kept
}

/// Reads effective tag values from `source_tags`, falling back to `style` and `(unit_x, unit_y)`.
pub fn read_source_tags(
    source_tags: &str,
    style: &StyleInfo,
    unit_x: f64,
    unit_y: f64,
) -> SourceTagValues {
    let def_a1 = style_alpha(style, 3);
    let def_a2 = style_alpha(style, 4);
    let def_a3 = style_alpha(style, 5);
    let def_a4 = style_alpha(style, 6);

    let mut out = SourceTagValues {
        position: NodePoint {
            x: unit_x,
            y: unit_y,
        },
        origin: NodePoint::default(),
        primary: to_node_colour(style.primary),
        secondary: to_node_colour(style.secondary),
        outline: to_node_colour(style.outline_colour),
        back: to_node_colour(style.back),
        primary_alpha: def_a1,
        secondary_alpha: def_a2,
        outline_alpha: def_a3,
        back_alpha: def_a4,
        size: style.fontsize,
        scale_x: style.scale_x,
        scale_y: style.scale_y,
        rotation: style.angle,
        alignment: f64::from(style.align),
        has_position: false,
    };

    let mut has_origin = false;
    let mut has_alignment = false;

    for (name, raw_name, val) in parse_raw_tag_block(source_tags) {
        let canon = canonical_name(name, &raw_name);
        match canon.as_str() {
            "pos" | "move" => {
                if !out.has_position {
                    let args = split_paren_args(&val);
                    if args.len() >= 2
                        && let (Some(x), Some(y)) = (parse_double(args[0]), parse_double(args[1]))
                    {
                        out.position = NodePoint { x, y };
                        out.has_position = true;
                    }
                }
            }
            "org" => {
                if !has_origin {
                    let args = split_paren_args(&val);
                    if args.len() >= 2
                        && let (Some(x), Some(y)) = (parse_double(args[0]), parse_double(args[1]))
                    {
                        out.origin = NodePoint { x, y };
                        has_origin = true;
                    }
                }
            }
            "an" => {
                if !has_alignment
                    && let Some(n) = parse_double(&val)
                    && (1.0..=9.0).contains(&n)
                {
                    out.alignment = n.floor();
                    has_alignment = true;
                }
            }
            "a" => {
                if !has_alignment
                    && let Some(n) = parse_double(&val)
                    && let Some(mapped) = legacy_alignment(n as i32)
                {
                    out.alignment = f64::from(mapped);
                    has_alignment = true;
                }
            }
            "1c" => {
                out.primary =
                    parse_tag_colour(&val).unwrap_or_else(|| to_node_colour(style.primary))
            }
            "2c" => {
                out.secondary =
                    parse_tag_colour(&val).unwrap_or_else(|| to_node_colour(style.secondary))
            }
            "3c" => {
                out.outline =
                    parse_tag_colour(&val).unwrap_or_else(|| to_node_colour(style.outline_colour))
            }
            "4c" => out.back = parse_tag_colour(&val).unwrap_or_else(|| to_node_colour(style.back)),
            "alpha" => {
                if let Some(a) = parse_tag_alpha(&val) {
                    out.primary_alpha = a;
                    out.secondary_alpha = a;
                    out.outline_alpha = a;
                    out.back_alpha = a;
                } else {
                    out.primary_alpha = def_a1;
                    out.secondary_alpha = def_a2;
                    out.outline_alpha = def_a3;
                    out.back_alpha = def_a4;
                }
            }
            "1a" => out.primary_alpha = parse_tag_alpha(&val).unwrap_or(def_a1),
            "2a" => out.secondary_alpha = parse_tag_alpha(&val).unwrap_or(def_a2),
            "3a" => out.outline_alpha = parse_tag_alpha(&val).unwrap_or(def_a3),
            "4a" => out.back_alpha = parse_tag_alpha(&val).unwrap_or(def_a4),
            "fs" => out.size = parse_double(&val).unwrap_or(style.fontsize),
            "fscx" => out.scale_x = parse_double(&val).unwrap_or(style.scale_x),
            "fscy" => out.scale_y = parse_double(&val).unwrap_or(style.scale_y),
            "frz" => out.rotation = parse_double(&val).unwrap_or(style.angle),
            "r" => {
                out.primary = to_node_colour(style.primary);
                out.secondary = to_node_colour(style.secondary);
                out.outline = to_node_colour(style.outline_colour);
                out.back = to_node_colour(style.back);
                out.primary_alpha = def_a1;
                out.secondary_alpha = def_a2;
                out.outline_alpha = def_a3;
                out.back_alpha = def_a4;
                out.size = style.fontsize;
                out.scale_x = style.scale_x;
                out.scale_y = style.scale_y;
                out.rotation = style.angle;
            }
            _ => {}
        }
    }

    if !has_origin {
        out.origin = out.position;
    }
    out
}
