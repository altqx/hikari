use hikari_cmath_sys::ExactMaths;
use std::collections::BTreeSet;

use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_subtitle::{Line, LineId, SharedLine};

use crate::format::{atoi_bytes, formatted_2dp};
use crate::script::default_position;
use crate::script_resolution::{script_resolution, stamp_script_resolution};
use crate::style::StyleValues;
use crate::tools::translation_mode;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

pub struct Geometry<'a> {
    pub width: i32,
    pub height: i32,
    pub style: &'a dyn Fn(&Line) -> StyleValues,
    pub size: &'a dyn Fn(&Line) -> Option<Size>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShiftParts {
    pub position: bool,
    pub move_start: bool,
    pub move_end: bool,
    pub origin: bool,
    pub clip: bool,
    pub drawing: bool,
}

impl Default for ShiftParts {
    fn default() -> Self {
        Self {
            position: true,
            move_start: true,
            move_end: true,
            origin: true,
            clip: true,
            drawing: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Centre,
    Right,
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelativeTo {
    ActiveLine,
    VideoFrame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CycleTag {
    Blur,
    Bord,
    Shad,
    Alpha,
    An,
    Fsp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tag {
    begin: usize,
    end: usize,
    value: usize,
    value_end: usize,
}

fn takes_parentheses(name: &[u8]) -> bool {
    matches!(name, b"pos" | b"move" | b"org" | b"clip" | b"iclip" | b"t")
}

fn starts_value(name: &[u8], rest: &[u8]) -> bool {
    if takes_parentheses(name) {
        return rest.first() == Some(&b'(');
    }
    name == b"fn" || name == b"r" || rest.is_empty() || !rest[0].is_ascii_lowercase()
}

fn closing_parenthesis(text: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, &b) in text.iter().enumerate().skip(open) {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i;
            }
        } else if b == b'}' {
            return i.saturating_sub(1);
        }
    }
    text.len().saturating_sub(1)
}

fn each_tag(
    text: &[u8],
    from: usize,
    to: usize,
    skip_transforms: bool,
    mut visit: impl FnMut(usize) -> bool,
) {
    let to = to.min(text.len());
    let mut in_block = false;
    let mut i = from;
    while i < to {
        let c = text[i];
        if c == b'{' {
            in_block = true;
            i += 1;
            continue;
        }
        if c == b'}' {
            in_block = false;
            i += 1;
            continue;
        }
        if !in_block || c != b'\\' {
            i += 1;
            continue;
        }
        if skip_transforms && text.get(i + 1..i + 3) == Some(b"t(") {
            i = closing_parenthesis(text, i + 2) + 1;
            continue;
        }
        if !visit(i) {
            return;
        }
        i += 1;
    }
}

fn tag_at(text: &[u8], name: &[u8], at: usize) -> Option<Tag> {
    let v = at + 1 + name.len();
    if text.get(at + 1..v) != Some(name) || !starts_value(name, &text[v..]) {
        return None;
    }
    if takes_parentheses(name) {
        let close = closing_parenthesis(text, v);
        return Some(Tag {
            begin: at,
            end: (close + 1).min(text.len()),
            value: v + 1,
            value_end: close,
        });
    }
    let end = plain_value_end(text, v);
    Some(Tag {
        begin: at,
        end,
        value: v,
        value_end: end,
    })
}

fn plain_value_end(text: &[u8], from: usize) -> usize {
    let mut depth = 0usize;
    for (i, &b) in text.iter().enumerate().skip(from) {
        match b {
            b'\\' | b'}' => return i,
            b'(' => depth += 1,
            b')' if depth == 0 => return i,
            b')' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

fn find_tag(
    text: &[u8],
    name: &[u8],
    from: usize,
    to: usize,
    skip_transforms: bool,
) -> Option<Tag> {
    let mut found = None;
    each_tag(text, from, to, skip_transforms, |at| {
        found = tag_at(text, name, at);
        found.is_none()
    });
    found
}

fn all_tags(text: &[u8], name: &[u8]) -> Vec<Tag> {
    let mut out: Vec<Tag> = Vec::new();
    each_tag(text, 0, text.len(), false, |at| {
        if out.last().is_none_or(|t| at >= t.end) {
            out.extend(tag_at(text, name, at));
        }
        true
    });
    out
}

fn trim_ws(bytes: &[u8]) -> &[u8] {
    let s = bytes
        .iter()
        .position(|&b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(bytes.len());
    let e = bytes
        .iter()
        .rposition(|&b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .map_or(s, |i| i + 1);
    &bytes[s..e]
}

fn parse_number(bytes: &[u8]) -> Option<f64> {
    let trimmed = trim_ws(bytes);
    if trimmed.is_empty() {
        return None;
    }
    let s = std::str::from_utf8(trimmed).ok()?;
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

fn arguments(text: &[u8]) -> Vec<&[u8]> {
    text.split(|&b| b == b',').collect()
}

fn start_block_end(text: &[u8]) -> Option<usize> {
    if text.first() != Some(&b'{') {
        return None;
    }
    text.iter().position(|&b| b == b'}')
}

fn put_start_tag(text: &mut Vec<u8>, name: &[u8], tag: &[u8]) {
    if let Some(close) = start_block_end(text) {
        if let Some(t) = find_tag(text, name, 0, close + 1, true) {
            text.splice(t.begin..t.end, tag.iter().copied());
        } else {
            text.splice(close..close, tag.iter().copied());
        }
        return;
    }
    let mut wrapped = Vec::with_capacity(tag.len() + 2);
    wrapped.push(b'{');
    wrapped.extend_from_slice(tag);
    wrapped.push(b'}');
    text.splice(0..0, wrapped);
}

fn edited(line: &Line) -> &[u8] {
    if line.translation().is_empty() {
        &line.text
    } else {
        line.translation()
    }
}

fn set_edited(line: &mut Line, next: Vec<u8>) {
    if line.translation().is_empty() {
        line.text = next;
    } else {
        line.set_translation(next);
    }
}

fn edit_edited(line: &mut Line, f: impl FnOnce(&mut Vec<u8>)) {
    if line.translation().is_empty() {
        f(&mut line.text);
    } else {
        line.edit_translation(f);
    }
}

fn alignment_of(line: &Line, g: &Geometry<'_>) -> i32 {
    let text = edited(line);
    if let Some(t) = find_tag(text, b"an", 0, text.len(), false)
        && let Some(v) = parse_number(&text[t.value..t.value_end])
        && (1.0..=9.0).contains(&v)
    {
        return v as i32;
    }
    let an = atoi_bytes(&(g.style)(line).alignment);
    if (1..=9).contains(&an) { an } else { 2 }
}

fn x_fraction(an: i32) -> f64 {
    match an % 3 {
        1 => 0.0,
        2 => 0.5,
        _ => 1.0,
    }
}

fn y_fraction(an: i32) -> f64 {
    if an >= 7 {
        0.0
    } else if an >= 4 {
        0.5
    } else {
        1.0
    }
}

struct Anchor {
    x: f64,
    y: f64,
    tag: Option<Tag>,
    is_move: bool,
}

fn anchor_of(line: &Line, g: &Geometry<'_>) -> Anchor {
    let text = edited(line);
    let pos = find_tag(text, b"pos", 0, text.len(), false);
    let mov = find_tag(text, b"move", 0, text.len(), false);
    let (first, is_move) = match (pos, mov) {
        (Some(p), Some(m)) if p.begin < m.begin => (Some(p), false),
        (Some(p), None) => (Some(p), false),
        (_, Some(m)) => (Some(m), true),
        (None, None) => (None, false),
    };
    if let Some(tag) = first {
        let args = arguments(&text[tag.value..tag.value_end]);
        if args.len() >= 2
            && let (Some(x), Some(y)) = (parse_number(args[0]), parse_number(args[1]))
        {
            return Anchor {
                x,
                y,
                tag: Some(tag),
                is_move,
            };
        }
    }
    let style = (g.style)(line);
    let p = default_position(line, &style, alignment_of(line, g), g.width, g.height);
    Anchor {
        x: f64::from(p.x),
        y: f64::from(p.y),
        tag: None,
        is_move: false,
    }
}

fn with_arguments(name: &[u8], args: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(b'\\');
    out.extend_from_slice(name);
    out.push(b'(');
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(a);
    }
    out.push(b')');
    out
}

fn moved_position(
    text: &[u8],
    tag: Tag,
    is_move: bool,
    dx: f64,
    dy: f64,
    start: bool,
    end: bool,
) -> Vec<u8> {
    let mut args: Vec<Vec<u8>> = arguments(&text[tag.value..tag.value_end])
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
    let points = if is_move { 4 } else { 2 };
    for (i, arg) in args.iter_mut().take(points).enumerate() {
        if ((i < 2 && start) || (i >= 2 && end))
            && let Some(v) = parse_number(arg)
        {
            *arg = formatted_2dp(v + if i % 2 == 1 { dy } else { dx }).into_bytes();
        }
    }
    with_arguments(if is_move { b"move" } else { b"pos" }, &args)
}

fn rotated(line: &Line, g: &Geometry<'_>) -> bool {
    if let Some(angle) = parse_number(&(g.style)(line).angle)
        && angle != 0.0
    {
        return true;
    }
    let text = edited(line);
    for name in [b"frx".as_slice(), b"fry", b"frz", b"fr"] {
        for t in all_tags(text, name) {
            if let Some(v) = parse_number(&text[t.value..t.value_end])
                && v != 0.0
            {
                return true;
            }
        }
    }
    false
}

fn moved_drawing(drawing: &[u8], dx: f64, dy: f64, factor: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(drawing.len());
    let mut is_y = false;
    let mut i = 0;
    while i < drawing.len() {
        let c = drawing[i];
        if c.is_ascii_digit() || c == b'-' || c == b'.' {
            let mut e = i + 1;
            while e < drawing.len() && (drawing[e].is_ascii_digit() || drawing[e] == b'.') {
                e += 1;
            }
            if let Some(v) = parse_number(&drawing[i..e]) {
                out.extend_from_slice(
                    formatted_2dp(v + (if is_y { dy } else { dx }) * factor).as_bytes(),
                );
            } else {
                out.extend_from_slice(&drawing[i..e]);
            }
            is_y = !is_y;
            i = e;
            continue;
        }
        if c.is_ascii_lowercase() {
            is_y = false;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn moved_clip(args: &[u8], dx: f64, dy: f64) -> Vec<u8> {
    let parts = arguments(args);
    if parts.len() == 4 {
        let mut joined = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let Some(v) = parse_number(part) else {
                return args.to_vec();
            };
            if i > 0 {
                joined.push(b',');
            }
            joined
                .extend_from_slice(formatted_2dp(v + if i % 2 == 1 { dy } else { dx }).as_bytes());
        }
        return joined;
    }
    if parts.len() == 2
        && let Some(scale) = parse_number(parts[0])
        && scale >= 1.0
    {
        let mut out = parts[0].to_vec();
        out.push(b',');
        out.extend_from_slice(&moved_drawing(
            parts[1],
            dx,
            dy,
            2.0_f64.exact_powf(scale - 1.0),
        ));
        return out;
    }
    moved_drawing(args, dx, dy, 1.0)
}

fn moved_drawings(text: &[u8], dx: f64, dy: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut scale = 0i32;
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'{' {
            let end = text[i..]
                .iter()
                .position(|&b| b == b'}')
                .map_or(text.len(), |p| i + p + 1);
            for t in all_tags(&text[i..end], b"p") {
                if let Some(v) = parse_number(&text[i + t.value..i + t.value_end]) {
                    scale = v as i32;
                }
            }
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        let end = text[i..]
            .iter()
            .position(|&b| b == b'{')
            .map_or(text.len(), |p| i + p);
        if scale > 0 {
            out.extend_from_slice(&moved_drawing(
                &text[i..end],
                dx,
                dy,
                2.0_f64.powi(scale - 1),
            ));
        } else {
            out.extend_from_slice(&text[i..end]);
        }
        i = end;
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| from + p)
}

fn plain_position(text: &[u8]) -> Option<(Tag, (f64, f64))> {
    let mut search = 0;
    while let Some(at) = find_subslice(text, b"\\pos(", search) {
        search = at + 1;
        let mut i = at + 5;
        let parse_plain = |k: &mut usize| -> Option<f64> {
            let s = *k;
            if *k < text.len() && text[*k] == b'-' {
                *k += 1;
            }
            let digits = *k;
            while *k < text.len() && (text[*k].is_ascii_digit() || text[*k] == b'.') {
                *k += 1;
            }
            if *k > digits {
                parse_number(&text[s..*k])
            } else {
                None
            }
        };
        let Some(x) = parse_plain(&mut i) else {
            continue;
        };
        if text.get(i) != Some(&b',') {
            continue;
        }
        i += 1;
        let Some(y) = parse_plain(&mut i) else {
            continue;
        };
        if text.get(i) != Some(&b')') {
            continue;
        }
        return Some((
            Tag {
                begin: at,
                end: i + 1,
                value: at + 5,
                value_end: i,
            },
            (x, y),
        ));
    }
    None
}

fn petzku_alignment(line: &Line, g: &Geometry<'_>) -> i32 {
    let text = edited(line);
    if let Some(at) = find_subslice(text, b"\\an", 0)
        && let Some(&digit) = text.get(at + 3)
        && digit.is_ascii_digit()
    {
        return i32::from(digit - b'0');
    }
    atoi_bytes(&(g.style)(line).alignment)
}

fn lua_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

pub fn formatted(v: f64) -> Vec<u8> {
    formatted_2dp(v).into_bytes()
}

pub fn start_tag(text: &[u8], name: &[u8]) -> Vec<u8> {
    let Some(close) = start_block_end(text) else {
        return Vec::new();
    };
    find_tag(text, name, 0, close + 1, true)
        .map(|t| text[t.begin..t.end].to_vec())
        .unwrap_or_default()
}

pub fn start_block(text: &[u8]) -> Vec<u8> {
    start_block_end(text)
        .map(|close| text[..=close].to_vec())
        .unwrap_or_default()
}

pub fn with_start_tag(text: &[u8], name: &[u8], tag: &[u8]) -> Vec<u8> {
    let mut out = text.to_vec();
    put_start_tag(&mut out, name, tag);
    out
}

pub fn with_start_block(text: &[u8], block: &[u8]) -> Vec<u8> {
    let rest = match start_block_end(text) {
        Some(close) => &text[close + 1..],
        None => text,
    };
    let mut out = Vec::with_capacity(block.len() + rest.len());
    out.extend_from_slice(block);
    out.extend_from_slice(rest);
    out
}

pub fn line_box(line: &Line, g: &Geometry<'_>) -> Option<BoxRect> {
    let size = (g.size)(line)?;
    let a = anchor_of(line, g);
    let an = alignment_of(line, g);
    let left = a.x - x_fraction(an) * size.width;
    let top = a.y - y_fraction(an) * size.height;
    Some(BoxRect {
        left,
        top,
        right: left + size.width,
        bottom: top + size.height,
    })
}

pub fn change_alignment_text(line: &Line, an: i32, g: &Geometry<'_>) -> Vec<u8> {
    let mut text = edited(line).to_vec();
    let from = alignment_of(line, g);
    if !(1..=9).contains(&an) || an == from {
        return text;
    }
    let size = (g.size)(line).unwrap_or_default();
    let dx = (x_fraction(an) - x_fraction(from)) * size.width;
    let dy = (y_fraction(an) - y_fraction(from)) * size.height;
    let a = anchor_of(line, g);
    let pin_origin = rotated(line, g) && find_tag(&text, b"org", 0, text.len(), false).is_none();
    if let Some(tag) = a.tag {
        let repl = moved_position(&text, tag, a.is_move, dx, dy, true, true);
        text.splice(tag.begin..tag.end, repl);
    } else {
        let tag = format!(
            "\\pos({},{})",
            formatted_2dp(a.x + dx),
            formatted_2dp(a.y + dy)
        );
        put_start_tag(&mut text, b"pos", tag.as_bytes());
    }
    if pin_origin {
        let tag = format!("\\org({},{})", formatted_2dp(a.x), formatted_2dp(a.y));
        put_start_tag(&mut text, b"org", tag.as_bytes());
    }
    let an_tag = [b'\\', b'a', b'n', b'0' + an as u8];
    put_start_tag(&mut text, b"an", &an_tag);
    text
}

pub fn shifted_text(line: &Line, dx: f64, dy: f64, g: &Geometry<'_>, parts: ShiftParts) -> Vec<u8> {
    let mut text = edited(line).to_vec();
    if dx == 0.0 && dy == 0.0 {
        return text;
    }
    let a = anchor_of(line, g);
    if let Some(tag) = a.tag {
        if if a.is_move {
            parts.move_start || parts.move_end
        } else {
            parts.position
        } {
            let repl = moved_position(
                &text,
                tag,
                a.is_move,
                dx,
                dy,
                if a.is_move { parts.move_start } else { true },
                parts.move_end,
            );
            text.splice(tag.begin..tag.end, repl);
        }
    } else if parts.position {
        let tag = format!(
            "\\pos({},{})",
            formatted_2dp(a.x + dx),
            formatted_2dp(a.y + dy)
        );
        put_start_tag(&mut text, b"pos", tag.as_bytes());
    }
    for name in [b"org".as_slice(), b"clip", b"iclip"] {
        if if name == b"org" {
            !parts.origin
        } else {
            !parts.clip
        } {
            continue;
        }
        let tags = all_tags(&text, name);
        for t in tags.into_iter().rev() {
            let args = &text[t.value..t.value_end];
            let replacement = if name == b"org" {
                let vals = arguments(args);
                let (Some(x), Some(y)) = (
                    vals.first().and_then(|v| parse_number(v)),
                    vals.get(1).and_then(|v| parse_number(v)),
                ) else {
                    continue;
                };
                if vals.len() != 2 {
                    continue;
                }
                format!("{},{}", formatted_2dp(x + dx), formatted_2dp(y + dy)).into_bytes()
            } else {
                moved_clip(args, dx, dy)
            };
            text.splice(t.value..t.value_end, replacement);
        }
    }
    if parts.drawing {
        text = moved_drawings(&text, dx, dy);
    }
    text
}

pub fn position_to_margins_line(line: &mut Line, g: &Geometry<'_>) -> bool {
    if find_tag(edited(line), b"move", 0, edited(line).len(), false).is_some() {
        return false;
    }
    let Some((tag, (x, y))) = plain_position(edited(line)) else {
        return false;
    };
    let style = (g.style)(line);
    let an = petzku_alignment(line, g);
    let row = (an - 1) / 3;
    if row == 2 {
        line.margin_vertical.value = lua_round(y) as i64;
    } else if row == 0 {
        line.margin_vertical.value = lua_round(f64::from(g.height) - y) as i64;
    }
    let style_l = atoi_bytes(&style.margin_left);
    let style_r = atoi_bytes(&style.margin_right);
    let left = if line.margin_left.value != 0 {
        line.margin_left.value as f64
    } else {
        f64::from(style_l)
    };
    let right = if line.margin_right.value != 0 {
        line.margin_right.value as f64
    } else {
        f64::from(style_r)
    };
    let buffer = (left + right) / 2.0;
    let (mut ml, mut mr) = match an % 3 {
        2 => (
            buffer + (x - f64::from(g.width) / 2.0),
            buffer - (x - f64::from(g.width) / 2.0),
        ),
        1 => (x, 2.0 * buffer - x),
        _ => (
            2.0 * buffer + (x - f64::from(g.width)),
            -(x - f64::from(g.width)),
        ),
    };
    if ml == 0.0 {
        ml = -1.0;
        mr -= 1.0;
    }
    if mr == 0.0 {
        mr = -1.0;
        ml -= 1.0;
    }
    if ml == f64::from(style_l) {
        ml = 0.0;
    }
    if mr == f64::from(style_r) {
        mr = 0.0;
    }
    line.margin_left.value = lua_round(ml) as i64;
    line.margin_right.value = lua_round(mr) as i64;
    edit_edited(line, |text| {
        text.drain(tag.begin..tag.end);
        if let Some(empty) = find_subslice(text, b"{}", 0) {
            text.drain(empty..empty + 2);
        }
    });
    true
}

pub fn margins_to_position_line(line: &mut Line, g: &Geometry<'_>) -> bool {
    let text = edited(line);
    if find_tag(text, b"pos", 0, text.len(), false).is_some()
        || find_tag(text, b"move", 0, text.len(), false).is_some()
    {
        return false;
    }
    let style = (g.style)(line);
    let l = if line.margin_left.value != 0 {
        line.margin_left.value as f64
    } else {
        f64::from(atoi_bytes(&style.margin_left))
    };
    let r = if line.margin_right.value != 0 {
        line.margin_right.value as f64
    } else {
        f64::from(atoi_bytes(&style.margin_right))
    };
    let v = if line.margin_vertical.value != 0 {
        line.margin_vertical.value as f64
    } else {
        f64::from(atoi_bytes(&style.margin_vertical))
    };
    let an = petzku_alignment(line, g);
    let x = match an % 3 {
        1 => l,
        2 => (l + f64::from(g.width) - r) / 2.0,
        _ => f64::from(g.width) - r,
    };
    let row = (an - 1) / 3;
    let y = if row == 2 {
        v
    } else if row == 0 {
        f64::from(g.height) - v
    } else {
        f64::from(g.height) / 2.0
    };
    let pos = format!("{{\\pos({},{})}}", x.trunc() as i64, y.trunc() as i64);
    edit_edited(line, |text| {
        text.splice(0..0, pos.bytes());
        if let Some(joint) = find_subslice(text, b"}{", 0) {
            text.drain(joint..joint + 2);
        }
    });
    true
}

/// Inserts alpha-phantom tags around each row's `{}`-marked or selected span (UTF-16 code unit offsets).
pub fn phantom_text(text: &str, keep: Keep, selection: Option<(usize, usize)>) -> String {
    const HIDE: &str = "{\\alpha&HFF&}";
    const SHOW: &str = "{\\alpha}";
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut start = 0usize;
    if units.first() == Some(&(b'{' as u16))
        && let Some(close) = units.iter().position(|&c| c == b'}' as u16)
        && close + 1 < units.len()
    {
        start = close + 1;
    }
    let slice_str = |a: usize, b: usize| String::from_utf16_lossy(&units[a..b]);
    let apply = |beg: &str, mid: &str, end: &str| -> String {
        if keep == Keep::Start {
            format!("{HIDE}{mid}{SHOW}{beg}{mid}{HIDE}{end}")
        } else {
            format!("{HIDE}{beg}{SHOW}{mid}{end}{HIDE}{mid}")
        }
    };
    let mut out = slice_str(0, start);
    let mut row = start;
    loop {
        let br = units[row..]
            .windows(2)
            .position(|w| w == [b'\\' as u16, b'N' as u16])
            .map(|p| row + p);
        let row_end = br.unwrap_or(units.len());
        let part = &units[row..row_end];
        if let Some((sel_a, sel_b)) = selection
            && sel_a != sel_b
        {
            let from = sel_a.max(row);
            let to = sel_b.min(row_end);
            if from < to {
                out.push_str(&apply(
                    &slice_str(row, from),
                    &slice_str(from, to),
                    &slice_str(to, row_end),
                ));
            } else {
                out.push_str(&slice_str(row, row_end));
            }
        } else {
            let a = part
                .windows(2)
                .position(|w| w == [b'{' as u16, b'}' as u16]);
            let b = a.and_then(|pos| {
                part.get(pos + 2..)?
                    .windows(2)
                    .position(|w| w == [b'{' as u16, b'}' as u16])
                    .map(|p| pos + 2 + p)
            });
            if let (Some(a), Some(b)) = (a, b) {
                out.push_str(&apply(
                    &slice_str(row, row + a),
                    &slice_str(row + a + 2, row + b),
                    &slice_str(row + b + 2, row_end),
                ));
            } else {
                out.push_str(&slice_str(row, row_end));
            }
        }
        let Some(br_pos) = br else {
            break;
        };
        out.push_str("\\N");
        row = br_pos + 2;
    }
    out
}

pub const fn cycle_tag_name(tag: CycleTag) -> &'static [u8] {
    match tag {
        CycleTag::Blur => b"blur",
        CycleTag::Bord => b"bord",
        CycleTag::Shad => b"shad",
        CycleTag::Alpha => b"alpha",
        CycleTag::An => b"an",
        CycleTag::Fsp => b"fsp",
    }
}

pub fn default_cycle_values(tag: CycleTag) -> Vec<Vec<u8>> {
    let slice: &[&[u8]] = match tag {
        CycleTag::Blur => &[
            b"0.6", b"0.8", b"1", b"1.2", b"1.5", b"2", b"2.5", b"3", b"4", b"5", b"6", b"8",
            b"10", b"0.4", b"0.5",
        ],
        CycleTag::Bord => &[
            b"0", b"1", b"1.5", b"2", b"2.5", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"10",
            b"11", b"12", b"15", b"20",
        ],
        CycleTag::Shad => &[
            b"0", b"1", b"1.5", b"2", b"2.5", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"10",
            b"11", b"12",
        ],
        CycleTag::Alpha => &[
            b"FF", b"00", b"10", b"30", b"60", b"80", b"A0", b"C0", b"E0",
        ],
        CycleTag::An => &[b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"9"],
        CycleTag::Fsp => &[
            b"0", b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"10", b"12", b"15", b"20", b"30",
        ],
    };
    slice.iter().map(|v| v.to_vec()).collect()
}

pub fn cycle_text(source: &[u8], tag: CycleTag, values: &[Vec<u8>], back: bool) -> Vec<u8> {
    let mut text = source.to_vec();
    if values.is_empty() {
        return text;
    }
    let alpha = tag == CycleTag::Alpha;
    let value_of = |mut v: &[u8]| -> Option<f64> {
        if !alpha {
            return parse_number(v);
        }
        while let Some(&first) = v.first() {
            if matches!(first, b'&' | b'H' | b'h') {
                v = &v[1..];
            } else {
                break;
            }
        }
        while v.last() == Some(&b'&') {
            v = &v[..v.len() - 1];
        }
        let s = std::str::from_utf8(v).ok()?;
        let hex_len = s.bytes().take_while(u8::is_ascii_hexdigit).count();
        if hex_len == 0 {
            return None;
        }
        u32::from_str_radix(&s[..hex_len], 16).ok().map(f64::from)
    };
    let name = cycle_tag_name(tag);
    let written = |v: &[u8]| -> Vec<u8> {
        let mut out = Vec::new();
        out.push(b'\\');
        out.extend_from_slice(name);
        if alpha {
            out.extend_from_slice(b"&H");
            out.extend_from_slice(v);
            out.push(b'&');
        } else {
            out.extend_from_slice(v);
        }
        out
    };
    let close = start_block_end(&text);
    let found = close.and_then(|c| find_tag(&text, name, 0, c + 1, true));
    let Some(found) = found else {
        put_start_tag(&mut text, name, &written(&values[0]));
        return text;
    };
    let current = value_of(&text[found.value..found.value_end]);
    let equal = |v: &[u8]| -> bool {
        match (current, value_of(v)) {
            (Some(c), Some(n)) => (n - c).abs() < 1e-9,
            _ => false,
        }
    };
    let next = if let Some(at) = values.iter().position(|v| equal(v)) {
        if back {
            (at + values.len() - 1) % values.len()
        } else {
            (at + 1) % values.len()
        }
    } else {
        let mut best: Option<f64> = None;
        let mut chosen = if back { values.len() - 1 } else { 0 };
        for (i, v) in values.iter().enumerate() {
            let (Some(c), Some(n)) = (current, value_of(v)) else {
                continue;
            };
            if (back && n >= c) || (!back && n <= c) {
                continue;
            }
            if best.is_none_or(|b| if back { n > b } else { n < b }) {
                best = Some(n);
                chosen = i;
            }
        }
        chosen
    };
    text.splice(found.begin..found.end, written(&values[next]));
    text
}

fn same_line_fields(a: &Line, b: &Line) -> bool {
    a.text == b.text
        && a.translation() == b.translation()
        && a.margin_left.value == b.margin_left.value
        && a.margin_right.value == b.margin_right.value
        && a.margin_vertical.value == b.margin_vertical.value
}

fn without_hidden_translation(session: &DocumentSession, line: &Line) -> Line {
    let mut copy = line.clone();
    if !translation_mode(session) {
        copy.clear_translation();
    }
    copy
}

fn with_hidden_translation(session: &DocumentSession, mut edited: Line, original: &Line) -> Line {
    if !translation_mode(session) {
        edited.set_translation(original.translation().to_vec());
    }
    edited
}

fn shown_selected<'a>(
    session: &'a DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Vec<&'a Line> {
    session
        .document()
        .lines()
        .map(|l| &**l)
        .filter(|l| session.selection().selected.contains(&l.id) && visible.is_none_or(|f| f(l.id)))
        .collect()
}

fn commit_changes(
    session: &mut DocumentSession,
    name: impl Into<Vec<u8>>,
    changed: Vec<Line>,
) -> Result<(), CommandRefusal> {
    if changed.is_empty() {
        return Ok(());
    }
    let touched: BTreeSet<LineId> = changed.iter().map(|c| c.id).collect();
    let rev = session.revision();
    session.run(Command::new(name, rev, touched, false, move |doc| {
        let res = script_resolution(doc);
        stamp_script_resolution(doc, res);
        for c in &changed {
            let Some(mut record) = doc.line(c.id).map(|l| (**l).clone()) else {
                return false;
            };
            record.text = c.text.clone();
            record.set_translation(c.translation().to_vec());
            record.margin_left = c.margin_left.clone();
            record.margin_right = c.margin_right.clone();
            record.margin_vertical = c.margin_vertical.clone();
            record.edited = true;
            if !doc.replace_line(SharedLine::new(record)) {
                return false;
            }
        }
        true
    }))
}

fn each_selected(
    session: &mut DocumentSession,
    name: impl Into<Vec<u8>>,
    visible: Option<&dyn Fn(LineId) -> bool>,
    mut edit: impl FnMut(&mut Line),
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = shown_selected(session, visible)
        .into_iter()
        .cloned()
        .collect();
    if lines.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let mut changed = Vec::new();
    for line in &lines {
        let mut copy = without_hidden_translation(session, line);
        edit(&mut copy);
        let copy = with_hidden_translation(session, copy, line);
        if !same_line_fields(&copy, line) {
            changed.push(copy);
        }
    }
    commit_changes(session, name, changed)
}

pub fn change_alignment(
    session: &mut DocumentSession,
    an: i32,
    g: &Geometry<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    if !(1..=9).contains(&an) {
        return Err(CommandRefusal::Invalid);
    }
    each_selected(session, b"Change alignment".to_vec(), visible, |l| {
        let next = change_alignment_text(l, an, g);
        set_edited(l, next);
    })
}

pub fn shift(
    session: &mut DocumentSession,
    dx: f64,
    dy: f64,
    g: &Geometry<'_>,
    parts: ShiftParts,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    each_selected(session, b"Shift position".to_vec(), visible, |l| {
        let next = shifted_text(l, dx, dy, g, parts);
        set_edited(l, next);
    })
}

pub fn align(
    session: &mut DocumentSession,
    edge: Edge,
    to: RelativeTo,
    g: &Geometry<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let reference = if to == RelativeTo::VideoFrame {
        Some(BoxRect {
            left: 0.0,
            top: 0.0,
            right: f64::from(g.width),
            bottom: f64::from(g.height),
        })
    } else {
        session
            .selection()
            .active
            .and_then(|id| session.document().line(id))
            .and_then(|l| line_box(&without_hidden_translation(session, l), g))
    };
    let Some(reference) = reference else {
        return Err(CommandRefusal::Invalid);
    };
    let step_name: &[u8] = match edge {
        Edge::Left => b"Align left edges",
        Edge::Centre => b"Align centres",
        Edge::Right => b"Align right edges",
        Edge::Top => b"Align top edges",
        Edge::Middle => b"Align middles",
        Edge::Bottom => b"Align bottom edges",
    };
    each_selected(session, step_name.to_vec(), visible, |l| {
        let Some(b) = line_box(l, g) else {
            return;
        };
        let (dx, dy) = match edge {
            Edge::Left => (reference.left - b.left, 0.0),
            Edge::Centre => (
                (reference.left + reference.right) / 2.0 - (b.left + b.right) / 2.0,
                0.0,
            ),
            Edge::Right => (reference.right - b.right, 0.0),
            Edge::Top => (0.0, reference.top - b.top),
            Edge::Middle => (
                0.0,
                (reference.top + reference.bottom) / 2.0 - (b.top + b.bottom) / 2.0,
            ),
            Edge::Bottom => (0.0, reference.bottom - b.bottom),
        };
        let next = shifted_text(l, dx, dy, g, ShiftParts::default());
        set_edited(l, next);
    })
}

pub fn distribute(
    session: &mut DocumentSession,
    axis: Axis,
    g: &Geometry<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let mut placed: Vec<(Line, f64)> = shown_selected(session, visible)
        .into_iter()
        .filter_map(|l| {
            let b = line_box(&without_hidden_translation(session, l), g)?;
            let centre = if axis == Axis::Horizontal {
                (b.left + b.right) / 2.0
            } else {
                (b.top + b.bottom) / 2.0
            };
            Some((l.clone(), centre))
        })
        .collect();
    if placed.len() < 3 {
        return Err(CommandRefusal::Invalid);
    }
    placed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let first = placed.first().unwrap().1;
    let last = placed.last().unwrap().1;
    let step = (last - first) / (placed.len() - 1) as f64;
    let mut changed = Vec::new();
    for (i, (line, centre)) in placed.iter().enumerate().take(placed.len() - 1).skip(1) {
        let d = first + step * (i as f64) - centre;
        let mut copy = without_hidden_translation(session, line);
        let next = if axis == Axis::Horizontal {
            shifted_text(&copy, d, 0.0, g, ShiftParts::default())
        } else {
            shifted_text(&copy, 0.0, d, g, ShiftParts::default())
        };
        set_edited(&mut copy, next);
        let copy = with_hidden_translation(session, copy, line);
        if !same_line_fields(&copy, line) {
            changed.push(copy);
        }
    }
    let step_name: &[u8] = if axis == Axis::Horizontal {
        b"Distribute horizontally"
    } else {
        b"Distribute vertically"
    };
    commit_changes(session, step_name.to_vec(), changed)
}

pub fn position_to_margins(
    session: &mut DocumentSession,
    g: &Geometry<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    each_selected(session, b"Position to margins".to_vec(), visible, |l| {
        let _ = position_to_margins_line(l, g);
    })
}

pub fn margins_to_position(
    session: &mut DocumentSession,
    g: &Geometry<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    each_selected(session, b"Margins to position".to_vec(), visible, |l| {
        let _ = margins_to_position_line(l, g);
    })
}

pub fn phantom(
    session: &mut DocumentSession,
    keep: Keep,
    selection: Option<(usize, usize)>,
) -> Result<(), CommandRefusal> {
    let Some(active) = session.selection().active else {
        return Err(CommandRefusal::Invalid);
    };
    let Some(line) = session.document().line(active).map(|l| (**l).clone()) else {
        return Err(CommandRefusal::Invalid);
    };
    let mut copy = without_hidden_translation(session, &line);
    let src = String::from_utf8_lossy(edited(&copy)).into_owned();
    set_edited(&mut copy, phantom_text(&src, keep, selection).into_bytes());
    let copy = with_hidden_translation(session, copy, &line);
    let changed = if same_line_fields(&copy, &line) {
        Vec::new()
    } else {
        vec![copy]
    };
    let step_name: &[u8] = if keep == Keep::Start {
        b"Phantom: keep the start aligned"
    } else {
        b"Phantom: keep the end aligned"
    };
    commit_changes(session, step_name.to_vec(), changed)
}

pub fn cycle(
    session: &mut DocumentSession,
    tag: CycleTag,
    values: &[Vec<u8>],
    back: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let mut name = if back {
        b"Cycle back \\".to_vec()
    } else {
        b"Cycle \\".to_vec()
    };
    name.extend_from_slice(cycle_tag_name(tag));
    each_selected(session, name, visible, |l| {
        let next = cycle_text(edited(l), tag, values, back);
        set_edited(l, next);
    })
}
