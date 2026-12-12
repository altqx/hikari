use crate::perspective;
use crate::resample::script_resolution;
use crate::script_resolution::{atoi_bytes, stamp_script_resolution};
use crate::tag_lerp as lerp;
use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{LineId, LineVisibility, SharedLine, StyleValues, decode_styles};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default)]
pub struct LineIn {
    pub text: String,
    pub style: StyleValues,
    pub duration_ms: f64,
    pub default_x: f64,
    pub default_y: f64,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub accel: f64,
    pub shortest_rotation: bool,
    pub cascade: bool,
    pub excluded: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            accel: 1.0,
            shortest_rotation: false,
            cascade: false,
            excluded: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    None,
    DifferentShapes,
    RectAndDrawing,
    OneSidedClip,
    DifferentTransforms,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: String,
    pub key: String,
    pub at: usize,
    pub from: String,
    pub to: String,
    pub skip: Skip,
    pub name: String,
    pub before: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    TooFewLines,
    NothingChanges,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub changes: Vec<Change>,
    pub start_block_only: bool,
    pub texts: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Run {
    pub ids: Vec<LineId>,
    pub lines: Vec<LineIn>,
}

#[derive(Clone)]
struct Item {
    name: String,
    args: String,
    raw: String,
}

impl Item {
    fn text(&self) -> String {
        if self.name.is_empty() {
            self.raw.clone()
        } else {
            format!("\\{}{}", self.name, self.args)
        }
    }
}

#[derive(Clone)]
struct Piece {
    block: bool,
    text: String,
    items: Vec<Item>,
    at: usize,
    emptied: bool,
}

const KNOWN_NAMES: [&str; 51] = [
    "iclip", "alpha", "xbord", "ybord", "xshad", "yshad", "clip", "bord", "shad", "blur", "fscx",
    "fscy", "fade", "move", "fsp", "frx", "fry", "frz", "fax", "fay", "fad", "pos", "org", "pbo",
    "fs", "fr", "fn", "fe", "an", "be", "kf", "ko", "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a",
    "b", "i", "u", "s", "a", "q", "p", "r", "t", "k", "c",
];

const ICLIP_SPEC: lerp::TagSpec = lerp::TagSpec {
    key: "iclip",
    kind: lerp::Kind::Rect,
};

fn parse_items(content: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let first = content.find('\\');
    if first != Some(0) {
        let prefix = match first {
            Some(idx) => &content[..idx],
            None => content,
        };
        items.push(Item {
            name: String::new(),
            args: String::new(),
            raw: prefix.to_owned(),
        });
        if first.is_none() {
            return items;
        }
    }
    let mut i = first.unwrap();
    let bytes = content.as_bytes();
    while i < bytes.len() {
        let rest = &content[i + 1..];
        let mut name = String::new();
        for &known in &KNOWN_NAMES {
            if rest.starts_with(known) {
                name.push_str(known);
                break;
            }
        }
        if name.is_empty() {
            let n = rest.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
            name.push_str(&rest[..n]);
        }
        let mut end = i + 1 + name.len();
        let mut depth = 0u32;
        while end < bytes.len() {
            match bytes[end] {
                b'(' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                b'\\' if depth == 0 => break,
                _ => {}
            }
            end += 1;
        }
        let args = &content[i + 1 + name.len()..end];
        if name.is_empty() {
            items.push(Item {
                name: String::new(),
                args: String::new(),
                raw: format!("\\{args}"),
            });
        } else {
            items.push(Item {
                name,
                args: args.to_owned(),
                raw: String::new(),
            });
        }
        i = end;
    }
    items
}

fn characters(s: &str) -> usize {
    s.bytes().filter(|&b| (b & 0xC0) != 0x80).count()
}

struct Parsed {
    pieces: Vec<Piece>,
    plain: String,
}

fn parse(text: &str) -> Parsed {
    let mut out = Parsed {
        pieces: Vec::new(),
        plain: String::new(),
    };
    let mut i = 0usize;
    let mut at = 0usize;
    let add_text = |out: &mut Parsed, at: &mut usize, t: &str| {
        out.pieces.push(Piece {
            block: false,
            text: t.to_owned(),
            items: Vec::new(),
            at: *at,
            emptied: false,
        });
        out.plain.push_str(t);
        *at += characters(t);
    };
    while i < text.len() {
        let open = text[i..].find('{').map(|rel| i + rel);
        let close = open.and_then(|o| text[o..].find('}').map(|rel| o + rel));
        let (Some(open), Some(close)) = (open, close) else {
            add_text(&mut out, &mut at, &text[i..]);
            break;
        };
        if open > i {
            add_text(&mut out, &mut at, &text[i..open]);
        }
        out.pieces.push(Piece {
            block: true,
            text: String::new(),
            items: parse_items(&text[open + 1..close]),
            at,
            emptied: false,
        });
        i = close + 1;
    }
    out
}

fn serialize(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for p in pieces {
        if !p.block {
            out.push_str(&p.text);
            continue;
        }
        if p.emptied && p.items.is_empty() {
            continue;
        }
        out.push('{');
        for item in &p.items {
            out.push_str(&item.text());
        }
        out.push('}');
    }
    out
}

fn spec_of(name: &str) -> Option<&'static lerp::TagSpec> {
    if name == "iclip" {
        Some(&ICLIP_SPEC)
    } else {
        lerp::tag_spec(name)
    }
}

fn line_wide(key: &str) -> bool {
    matches!(key, "pos" | "org" | "clip" | "iclip")
}

fn number_text(v: f64, decimals: usize) -> String {
    let mut out = format!("{v:.decimals$}");
    if out.contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
    if out == "-0" { String::from("0") } else { out }
}

fn byte_of(s: &str, chars: usize) -> usize {
    let mut n = 0usize;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        if (b & 0xC0) != 0x80 {
            if n == chars {
                return i;
            }
            n += 1;
        }
    }
    s.len()
}

fn text_from(s: &str, at: usize, count: usize) -> String {
    let begin = byte_of(s, at);
    let end = byte_of(s, at + count);
    s[begin..end].to_owned()
}

fn spelled(formatted: &str, key: &str, name: &str) -> String {
    format!("\\{name}{}", &formatted[1 + key.len()..])
}

#[derive(Clone)]
struct Transform {
    numbers: Vec<f64>,
    inner: Vec<Item>,
}

fn parse_prefix_f64(s: &str) -> Option<f64> {
    let trimmed = s.trim_start();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    let mut digits = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        digits = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            digits = true;
            i += 1;
        }
    }
    if !digits {
        return None;
    }
    let mut end = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut e = i + 1;
        if e < bytes.len() && (bytes[e] == b'-' || bytes[e] == b'+') {
            e += 1;
        }
        let d0 = e;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > d0 {
            end = e;
        }
    }
    trimmed[..end].parse::<f64>().ok()
}

fn parse_transform(args: &str) -> Option<Transform> {
    let mut args = args.strip_prefix('(')?.strip_suffix(')')?;
    let mut out = Transform {
        numbers: Vec::new(),
        inner: Vec::new(),
    };
    while out.numbers.len() < 3 {
        let comma = args.find(',');
        let slash = args.find('\\');
        let Some(c) = comma else {
            break;
        };
        if slash.is_some_and(|s| s < c) {
            break;
        }
        let v = parse_prefix_f64(&args[..c])?;
        out.numbers.push(v);
        args = &args[c + 1..];
    }
    out.inner = parse_items(args);
    Some(out)
}

fn transform_text(t: &Transform) -> String {
    let mut out = String::from("\\t(");
    for (i, &v) in t.numbers.iter().enumerate() {
        let dec = if i < 2 && t.numbers.len() >= 2 { 0 } else { 2 };
        out.push_str(&number_text(v, dec));
        out.push(',');
    }
    for item in &t.inner {
        out.push_str(&item.text());
    }
    out.push(')');
    out
}

fn same_shape(a: &Transform, b: &Transform) -> bool {
    a.numbers.len() == b.numbers.len()
        && a.inner.len() == b.inner.len()
        && a.inner
            .iter()
            .zip(b.inner.iter())
            .all(|(x, y)| x.name == y.name)
}

#[derive(Clone)]
enum ClipValue {
    Rect(lerp::Value),
    Drawing(lerp::Drawing),
}

fn clip_value(spec: &lerp::TagSpec, args: &str) -> Option<ClipValue> {
    if let Some(rect) = lerp::parse(spec, args) {
        return Some(ClipValue::Rect(rect));
    }
    lerp::parse_drawing(args).map(ClipValue::Drawing)
}

fn clip_text(spec: &lerp::TagSpec, v: &ClipValue) -> String {
    match v {
        ClipValue::Rect(rect) => lerp::format(spec, *rect),
        ClipValue::Drawing(d) => lerp::format_drawing(spec.key, d),
    }
}

fn rotation_from(from: f64, to: f64) -> f64 {
    let mut a = from % 360.0;
    let mut b = to % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    if b < 0.0 {
        b += 360.0;
    }
    let delta = b - a;
    if delta.abs() > 180.0 {
        a + if delta > 0.0 { 360.0 } else { -360.0 }
    } else {
        a
    }
}

fn rotation_to(to: f64) -> f64 {
    let b = to % 360.0;
    if b < 0.0 { b + 360.0 } else { b }
}

fn is_rotation(key: &str) -> bool {
    matches!(key, "frx" | "fry" | "frz")
}

struct End<'a> {
    parsed: Parsed,
    line: &'a LineIn,
    pos: lerp::Value,
    org: lerp::Value,
    clip: Option<ClipValue>,
    iclip: Option<ClipValue>,
    own_org: bool,
}

fn read_end(line: &LineIn) -> End<'_> {
    let parsed = parse(&line.text);
    let mut pos: Option<lerp::Value> = None;
    let mut org: Option<lerp::Value> = None;
    let mut mv: Option<lerp::Value> = None;
    let mut clip: Option<ClipValue> = None;
    let mut iclip: Option<ClipValue> = None;
    let pos_spec = lerp::tag_spec("pos").unwrap();
    let org_spec = lerp::tag_spec("org").unwrap();
    let clip_spec = lerp::tag_spec("clip").unwrap();
    for p in &parsed.pieces {
        for item in &p.items {
            if item.name == "pos" && pos.is_none() {
                pos = lerp::parse(pos_spec, &item.args);
            } else if item.name == "org" && org.is_none() {
                org = lerp::parse(org_spec, &item.args);
            } else if item.name == "move" && mv.is_none() {
                if let Some(open) = item.args.find('(')
                    && let Some(c1_rel) = item.args[open..].find(',')
                    && let Some(c2_rel) = item.args[open + c1_rel + 1..].find(',')
                {
                    let second = open + c1_rel + 1 + c2_rel;
                    let arg = format!("{})", &item.args[open..second]);
                    mv = lerp::parse(pos_spec, &arg);
                }
            } else if item.name == "clip" && clip.is_none() {
                clip = clip_value(clip_spec, &item.args);
            } else if item.name == "iclip" && iclip.is_none() {
                iclip = clip_value(&ICLIP_SPEC, &item.args);
            }
        }
    }
    let resolved_pos = pos.unwrap_or_else(|| {
        mv.unwrap_or(lerp::Value {
            v: [line.default_x, line.default_y, 0.0, 0.0],
        })
    });
    let own_org = org.is_some();
    let resolved_org = org.unwrap_or(resolved_pos);
    End {
        parsed,
        line,
        pos: resolved_pos,
        org: resolved_org,
        clip,
        iclip,
        own_org,
    }
}

struct SlotValues {
    values: BTreeMap<String, lerp::Value>,
    names: BTreeMap<String, String>,
    order: Vec<String>,
    reset: bool,
    transforms: Vec<Transform>,
    transforms_text: String,
}

fn slot_values(parsed: &Parsed, at: usize) -> SlotValues {
    let mut out = SlotValues {
        values: BTreeMap::new(),
        names: BTreeMap::new(),
        order: Vec::new(),
        reset: false,
        transforms: Vec::new(),
        transforms_text: String::new(),
    };
    for p in &parsed.pieces {
        if !p.block || p.at != at {
            continue;
        }
        for item in &p.items {
            if item.name == "r" {
                out.values.clear();
                out.reset = true;
                continue;
            }
            if item.name == "t" {
                if let Some(t) = parse_transform(&item.args) {
                    out.transforms.push(t);
                }
                out.transforms_text.push_str(&item.text());
                continue;
            }
            let Some(spec) = spec_of(&item.name) else {
                continue;
            };
            if line_wide(spec.key) {
                continue;
            }
            if let Some(v) = lerp::parse(spec, &item.args) {
                let key = spec.key.to_owned();
                if !out.values.contains_key(&key) {
                    out.order.push(key.clone());
                }
                out.values.insert(key.clone(), v);
                out.names.insert(key, item.name.clone());
            }
        }
    }
    out
}

struct Slot {
    at: usize,
    changes: Vec<Change>,
    values: BTreeMap<String, (lerp::Value, lerp::Value)>,
    names: BTreeMap<String, String>,
    from_transforms: Vec<Transform>,
    to_transforms: Vec<Transform>,
}

fn change_id(key: &str, at: usize) -> String {
    format!("{key}@{at}")
}

fn slot_changes(first: &End<'_>, last: &End<'_>, offsets: &[usize]) -> Vec<Slot> {
    let mut slots = Vec::new();
    let mut current_from: BTreeMap<String, lerp::Value> = BTreeMap::new();
    let mut current_to: BTreeMap<String, lerp::Value> = BTreeMap::new();
    for &at in offsets {
        let a = slot_values(&first.parsed, at);
        let b = slot_values(&last.parsed, at);
        if a.reset {
            current_from.clear();
        }
        if b.reset {
            current_to.clear();
        }
        let mut slot = Slot {
            at,
            changes: Vec::new(),
            values: BTreeMap::new(),
            names: BTreeMap::new(),
            from_transforms: Vec::new(),
            to_transforms: Vec::new(),
        };
        let mut keys = a.order.clone();
        for k in &b.order {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        for key in keys {
            let spec = lerp::tag_spec(&key).unwrap();
            let value_of =
                |s: &SlotValues, current: &mut BTreeMap<String, lerp::Value>, line: &LineIn| {
                    if let Some(&v) = s.values.get(&key) {
                        current.insert(key.clone(), v);
                        v
                    } else {
                        *current.entry(key.clone()).or_insert_with(|| {
                            lerp::style_default(spec, &line.style).unwrap_or_default()
                        })
                    }
                };
            let from = value_of(&a, &mut current_from, first.line);
            let to = value_of(&b, &mut current_to, last.line);
            let name = a
                .names
                .get(&key)
                .or_else(|| b.names.get(&key))
                .cloned()
                .unwrap_or_else(|| key.clone());
            let from_text = spelled(&lerp::format(spec, from), &key, &name);
            let to_text = spelled(&lerp::format(spec, to), &key, &name);
            if from_text == to_text {
                continue;
            }
            slot.changes.push(Change {
                id: change_id(&key, at),
                key: key.clone(),
                at,
                from: from_text,
                to: to_text,
                skip: Skip::None,
                name: name.clone(),
                before: String::new(),
            });
            slot.values.insert(key.clone(), (from, to));
            slot.names.insert(key, name);
        }
        if a.transforms_text != b.transforms_text {
            let same = a.transforms.len() == b.transforms.len()
                && a.transforms
                    .iter()
                    .zip(b.transforms.iter())
                    .all(|(x, y)| same_shape(x, y));
            slot.changes.push(Change {
                id: change_id("t", at),
                key: String::from("t"),
                at,
                from: a.transforms_text,
                to: b.transforms_text,
                skip: if same {
                    Skip::None
                } else {
                    Skip::DifferentTransforms
                },
                name: String::from("t"),
                before: String::new(),
            });
            slot.from_transforms = a.transforms;
            slot.to_transforms = b.transforms;
        }
        slots.push(slot);
    }
    slots
}

fn clip_change(
    spec: &lerp::TagSpec,
    from: &Option<ClipValue>,
    to: &Option<ClipValue>,
) -> Option<Change> {
    if from.is_none() && to.is_none() {
        return None;
    }
    let key = spec.key.to_owned();
    let from_str = from
        .as_ref()
        .map(|v| clip_text(spec, v))
        .unwrap_or_default();
    let to_str = to.as_ref().map(|v| clip_text(spec, v)).unwrap_or_default();
    if from_str == to_str {
        return None;
    }
    let skip = match (from, to) {
        (None, _) | (_, None) => Skip::OneSidedClip,
        (Some(ClipValue::Rect(_)), Some(ClipValue::Drawing(_)))
        | (Some(ClipValue::Drawing(_)), Some(ClipValue::Rect(_))) => Skip::RectAndDrawing,
        (Some(ClipValue::Drawing(a)), Some(ClipValue::Drawing(b)))
            if lerp::lerp_drawing(a, b, 0.0).is_none() =>
        {
            Skip::DifferentShapes
        }
        _ => Skip::None,
    };
    Some(Change {
        id: key.clone(),
        key: key.clone(),
        at: 0,
        from: from_str,
        to: to_str,
        skip,
        name: key,
        before: String::new(),
    })
}

fn lerped_value(
    key: &str,
    from: lerp::Value,
    to: lerp::Value,
    t: f64,
    options: &Options,
) -> lerp::Value {
    let spec = lerp::tag_spec(key).unwrap();
    if options.shortest_rotation && is_rotation(key) {
        let a = lerp::Value {
            v: [rotation_from(from.v[0], to.v[0]), 0.0, 0.0, 0.0],
        };
        let b = lerp::Value {
            v: [rotation_to(to.v[0]), 0.0, 0.0, 0.0],
        };
        let mut out = lerp::lerp(spec, a, b, t, lerp::Blend::Rgb);
        if out.v[0] < 0.0 {
            out.v[0] += 360.0;
        }
        return out;
    }
    lerp::lerp(spec, from, to, t, lerp::Blend::Rgb)
}

fn lerped_transform(from: &Transform, to: &Transform, t: f64) -> Transform {
    let mut out = from.clone();
    let n = out.numbers.len();
    for i in 0..n {
        let mut v = from.numbers[i] + (to.numbers[i] - from.numbers[i]) * t;
        if i < 2 && n >= 2 {
            v = v.round();
        }
        out.numbers[i] = v;
    }
    for i in 0..out.inner.len() {
        let a = &from.inner[i];
        let b = &to.inner[i];
        let Some(spec) = spec_of(&a.name) else {
            continue;
        };
        if let (Some(va), Some(vb)) = (lerp::parse(spec, &a.args), lerp::parse(spec, &b.args)) {
            let s = spelled(
                &lerp::format(spec, lerp::lerp(spec, va, vb, t, lerp::Blend::Rgb)),
                spec.key,
                &a.name,
            );
            out.inner[i].args = s[1 + a.name.len()..].to_owned();
        }
    }
    out
}

fn matches_key(item: &Item, key: &str) -> bool {
    if item.name.is_empty() {
        return false;
    }
    if key == "pos" {
        return item.name == "pos" || item.name == "move";
    }
    spec_of(&item.name).is_some_and(|spec| spec.key == key)
}

fn remove_key(block: &mut Piece, key: &str) {
    block.items.retain(|item| !matches_key(item, key));
    for item in &mut block.items {
        if item.name != "t" {
            continue;
        }
        let Some(mut t) = parse_transform(&item.args) else {
            continue;
        };
        if !t.inner.iter().any(|i| matches_key(i, key)) {
            continue;
        }
        t.inner.retain(|i| !matches_key(i, key));
        item.args = if t.inner.is_empty() {
            String::new()
        } else {
            transform_text(&t)[2..].to_owned()
        };
    }
    block
        .items
        .retain(|item| !(item.name == "t" && item.args.is_empty()));
    block.emptied = true;
}

fn block_at_index(pieces: &mut Vec<Piece>, at: usize) -> Option<usize> {
    if let Some(pos) = pieces.iter().rposition(|p| p.block && p.at == at) {
        return Some(pos);
    }
    let len = pieces.len();
    for i in 0..len {
        if pieces[i].block {
            continue;
        }
        let length = characters(&pieces[i].text);
        if at < pieces[i].at
            || at > pieces[i].at + length
            || (at == pieces[i].at + length && i + 1 < len)
        {
            continue;
        }
        let byte = byte_of(&pieces[i].text, at - pieces[i].at);
        let after_text = pieces[i].text[byte..].to_owned();
        pieces[i].text.truncate(byte);
        let mut inserted = vec![Piece {
            block: true,
            text: String::new(),
            items: Vec::new(),
            at,
            emptied: false,
        }];
        if !after_text.is_empty() {
            inserted.push(Piece {
                block: false,
                text: after_text,
                items: Vec::new(),
                at,
                emptied: false,
            });
        }
        pieces.splice((i + 1)..(i + 1), inserted);
        pieces.retain(|x| x.block || !x.text.is_empty());
        return pieces.iter().rposition(|p| p.block && p.at == at);
    }
    if pieces.is_empty() && at == 0 {
        pieces.push(Piece {
            block: true,
            text: String::new(),
            items: Vec::new(),
            at: 0,
            emptied: false,
        });
        return Some(0);
    }
    None
}

fn first_block_index(pieces: &mut Vec<Piece>) -> usize {
    if pieces.is_empty() || !pieces[0].block {
        pieces.insert(
            0,
            Piece {
                block: true,
                text: String::new(),
                items: Vec::new(),
                at: 0,
                emptied: false,
            },
        );
    }
    0
}

fn included(c: &Change, options: &Options) -> bool {
    c.skip == Skip::None && !options.excluded.iter().any(|id| id == &c.id)
}

struct Ends<'a> {
    first: End<'a>,
    last: End<'a>,
    wide: Vec<Change>,
    slots: Vec<Slot>,
}

fn middle_text(run: &Ends<'_>, line: &LineIn, t: f64, options: &Options) -> String {
    let mut pieces = parse(&line.text).pieces;
    for c in &run.wide {
        if !included(c, options) {
            continue;
        }
        for p in &mut pieces {
            if p.block {
                remove_key(p, &c.key);
            }
        }
        let text = if c.key == "pos" || c.key == "org" {
            let spec = lerp::tag_spec(&c.key).unwrap();
            let (from, to) = if c.key == "pos" {
                (run.first.pos, run.last.pos)
            } else {
                (run.first.org, run.last.org)
            };
            lerp::format(spec, lerp::lerp(spec, from, to, t, lerp::Blend::Rgb))
        } else {
            let (spec, from, to) = if c.key == "clip" {
                (
                    lerp::tag_spec("clip").unwrap(),
                    run.first.clip.as_ref().unwrap(),
                    run.last.clip.as_ref().unwrap(),
                )
            } else {
                (
                    &ICLIP_SPEC,
                    run.first.iclip.as_ref().unwrap(),
                    run.last.iclip.as_ref().unwrap(),
                )
            };
            match (from, to) {
                (ClipValue::Rect(a), ClipValue::Rect(b)) => {
                    lerp::format(spec, lerp::lerp(spec, *a, *b, t, lerp::Blend::Rgb))
                }
                (ClipValue::Drawing(a), ClipValue::Drawing(b)) => {
                    lerp::format_drawing(spec.key, &lerp::lerp_drawing(a, b, t).unwrap())
                }
                _ => unreachable!(),
            }
        };
        let items = parse_items(&text);
        let idx = first_block_index(&mut pieces);
        pieces[idx].items.splice(0..0, items);
    }

    let mut written: BTreeMap<String, String> = BTreeMap::new();
    for slot in &run.slots {
        for c in &slot.changes {
            if !included(c, options) {
                continue;
            }
            for p in &mut pieces {
                if p.block && p.at == slot.at {
                    if c.key == "t" {
                        p.items.retain(|i| i.name != "t");
                        p.emptied = true;
                    } else {
                        remove_key(p, &c.key);
                    }
                }
            }
            let text = if c.key == "t" {
                let mut s = String::new();
                for (a, b) in slot.from_transforms.iter().zip(slot.to_transforms.iter()) {
                    s.push_str(&transform_text(&lerped_transform(a, b, t)));
                }
                s
            } else {
                let &(from, to) = slot.values.get(&c.key).unwrap();
                let spec = lerp::tag_spec(&c.key).unwrap();
                let name = slot.names.get(&c.key).unwrap();
                let s = spelled(
                    &lerp::format(spec, lerped_value(&c.key, from, to, t, options)),
                    &c.key,
                    name,
                );
                if written.get(&c.key).is_some_and(|prev| prev == &s) {
                    continue;
                }
                written.insert(c.key.clone(), s.clone());
                s
            };
            if let Some(idx) = block_at_index(&mut pieces, slot.at) {
                pieces[idx].items.extend(parse_items(&text));
            }
        }
    }
    serialize(&pieces)
}

/// Cascades every `\t(...)` in `text` back to back across `duration_ms`.
pub fn cascade_transforms(text: &str, duration_ms: f64) -> String {
    let mut pieces = parse(text).pieces;
    let mut positions: Vec<(usize, usize)> = Vec::new();
    for (pi, p) in pieces.iter().enumerate() {
        for (ii, item) in p.items.iter().enumerate() {
            if item.name == "t" && parse_transform(&item.args).is_some() {
                positions.push((pi, ii));
            }
        }
    }
    if positions.is_empty() {
        return text.to_owned();
    }
    let interval = duration_ms / positions.len() as f64;
    for (k, &(pi, ii)) in positions.iter().enumerate() {
        let mut t = parse_transform(&pieces[pi].items[ii].args).unwrap();
        let accel = if t.numbers.len() == 1 || t.numbers.len() == 3 {
            t.numbers.last().copied()
        } else {
            None
        };
        t.numbers = vec![
            (interval * k as f64).round(),
            (interval * (k + 1) as f64).round(),
        ];
        if let Some(a) = accel {
            t.numbers.push(a);
        }
        pieces[pi].items[ii].args = transform_text(&t)[2..].to_owned();
    }
    serialize(&pieces)
}

/// Plans interpolation across `lines` (at least 3 lines required).
pub fn plan(lines: &[LineIn], options: &Options) -> Result<Plan, Problem> {
    if lines.len() < 3 {
        return Err(Problem::TooFewLines);
    }
    let first = read_end(lines.first().unwrap());
    let last = read_end(lines.last().unwrap());
    let start_block_only = first.parsed.plain != last.parsed.plain;
    let mut offsets: BTreeSet<usize> = BTreeSet::from([0]);
    if !start_block_only {
        for e in [&first, &last] {
            for p in &e.parsed.pieces {
                if p.block {
                    offsets.insert(p.at);
                }
            }
        }
    }
    let mut wide = Vec::new();
    for key in ["pos", "org"] {
        if key == "org" && !first.own_org && !last.own_org {
            continue;
        }
        let spec = lerp::tag_spec(key).unwrap();
        let (from_v, to_v) = if key == "pos" {
            (first.pos, last.pos)
        } else {
            (first.org, last.org)
        };
        let from = lerp::format(spec, from_v);
        let to = lerp::format(spec, to_v);
        if from != to {
            wide.push(Change {
                id: key.to_owned(),
                key: key.to_owned(),
                at: 0,
                from,
                to,
                skip: Skip::None,
                name: key.to_owned(),
                before: String::new(),
            });
        }
    }
    if let Some(c) = clip_change(lerp::tag_spec("clip").unwrap(), &first.clip, &last.clip) {
        wide.push(c);
    }
    if let Some(c) = clip_change(&ICLIP_SPEC, &first.iclip, &last.iclip) {
        wide.push(c);
    }
    let offset_vec: Vec<usize> = offsets.into_iter().collect();
    let slots = slot_changes(&first, &last, &offset_vec);

    let mut changes = wide.clone();
    for slot in &slots {
        for c in &slot.changes {
            let mut copy = c.clone();
            if copy.at > 0 {
                copy.before = text_from(&first.parsed.plain, copy.at, 8);
            }
            changes.push(copy);
        }
    }
    if changes.is_empty() && !options.cascade {
        return Err(Problem::NothingChanges);
    }

    let run = Ends {
        first,
        last,
        wide,
        slots,
    };
    let span = (lines.len() - 1) as f64;
    let mut texts = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let mut text = if i == 0 || i + 1 == lines.len() {
            line.text.clone()
        } else {
            middle_text(
                &run,
                line,
                lerp::accelerate(i as f64 / span, options.accel),
                options,
            )
        };
        if options.cascade {
            text = cascade_transforms(&text, line.duration_ms);
        }
        texts.push(text);
    }
    Ok(Plan {
        changes,
        start_block_only,
        texts,
    })
}

/// Collects the shown selected lines in document order with their style, duration, and default position.
pub fn selected_run(session: &DocumentSession, visible: Option<&dyn Fn(LineId) -> bool>) -> Run {
    let doc = session.document();
    let styles = decode_styles(doc);
    let resolution = script_resolution(doc);
    let mut out = Run::default();
    for line in doc.lines() {
        if !session.selection().selected.contains(&line.id)
            || line.visibility == LineVisibility::Hidden
            || visible.is_some_and(|v| !v(line.id))
        {
            continue;
        }
        let style = styles
            .iter()
            .find(|s| s.name == line.style)
            .or_else(|| styles.first())
            .cloned()
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&line.text).into_owned();
        let mut an = atoi_bytes(&style.alignment);
        if let Some(at) = text.find("\\an") {
            an = atoi_bytes(&text.as_bytes()[at + 3..]);
        }
        if !(1..=9).contains(&an) {
            an = 2;
        }
        let pos =
            perspective::default_position(line, &style, an, resolution.width, resolution.height);
        let duration_ms =
            ((line.end.value.microseconds() - line.start.value.microseconds()) / 1000) as f64;
        out.ids.push(line.id);
        out.lines.push(LineIn {
            text,
            style,
            duration_ms,
            default_x: pos.x as f64,
            default_y: pos.y as f64,
        });
    }
    out
}

/// Applies `plan`'s texts to `run`'s lines in one `"Interpolate across Lines"` undo step.
pub fn apply_plan(
    session: &mut DocumentSession,
    run: &Run,
    plan: &Plan,
) -> Result<(), CommandRefusal> {
    let mut changes: BTreeMap<LineId, Vec<u8>> = BTreeMap::new();
    for ((&id, line), text) in run.ids.iter().zip(run.lines.iter()).zip(plan.texts.iter()) {
        if text != &line.text {
            changes.insert(id, text.as_bytes().to_vec());
        }
    }
    if changes.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = changes.keys().copied().collect();
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run(Command {
        name: b"Interpolate across Lines".to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            let res = script_resolution(d);
            stamp_script_resolution(d, res);
            for (id, text) in changes {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.text = text;
                next.edited = true;
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })
}
