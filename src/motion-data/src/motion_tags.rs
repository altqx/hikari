use hikari_cmath_sys::ExactMaths;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use hikari_subtitle::StyleValues;

use crate::Track as MotionTrack;
use crate::motion_data::{MotionFollow, MotionOptions};
use crate::printf;

const RAD: f64 = PI / 180.0;
const DEG: f64 = 180.0 / PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Other,
    Comment,
    Pos,
    Org,
    Move,
    Fad,
    Fade,
    An,
    RectClip,
    RectIClip,
    VectClip,
    VectIClip,
    T,
    Karaoke,
    Reset,
    Fn,
    Fs,
    Fsp,
    Fscx,
    Fscy,
    Frz,
    Frx,
    Fry,
    Bord,
    XBord,
    YBord,
    Shad,
    XShad,
    YShad,
    Alpha,
    A1,
    A2,
    A3,
    A4,
    C1,
    C2,
    C3,
    C4,
    Be,
    Blur,
    Fax,
    Fay,
    Bold,
    Italic,
    Underline,
    Strike,
    Drawing,
}

const ALL_KINDS: &[Kind] = &[
    Kind::Other,
    Kind::Comment,
    Kind::Pos,
    Kind::Org,
    Kind::Move,
    Kind::Fad,
    Kind::Fade,
    Kind::An,
    Kind::RectClip,
    Kind::RectIClip,
    Kind::VectClip,
    Kind::VectIClip,
    Kind::T,
    Kind::Karaoke,
    Kind::Reset,
    Kind::Fn,
    Kind::Fs,
    Kind::Fsp,
    Kind::Fscx,
    Kind::Fscy,
    Kind::Frz,
    Kind::Frx,
    Kind::Fry,
    Kind::Bord,
    Kind::XBord,
    Kind::YBord,
    Kind::Shad,
    Kind::XShad,
    Kind::YShad,
    Kind::Alpha,
    Kind::A1,
    Kind::A2,
    Kind::A3,
    Kind::A4,
    Kind::C1,
    Kind::C2,
    Kind::C3,
    Kind::C4,
    Kind::Be,
    Kind::Blur,
    Kind::Fax,
    Kind::Fay,
    Kind::Bold,
    Kind::Italic,
    Kind::Underline,
    Kind::Strike,
    Kind::Drawing,
];

const NAMES: &[(&str, Kind)] = &[
    ("alpha", Kind::Alpha),
    ("iclip", Kind::VectIClip),
    ("xbord", Kind::XBord),
    ("ybord", Kind::YBord),
    ("xshad", Kind::XShad),
    ("yshad", Kind::YShad),
    ("clip", Kind::VectClip),
    ("bord", Kind::Bord),
    ("shad", Kind::Shad),
    ("blur", Kind::Blur),
    ("fscx", Kind::Fscx),
    ("fscy", Kind::Fscy),
    ("move", Kind::Move),
    ("fade", Kind::Fade),
    ("fsp", Kind::Fsp),
    ("frx", Kind::Frx),
    ("fry", Kind::Fry),
    ("frz", Kind::Frz),
    ("fax", Kind::Fax),
    ("fay", Kind::Fay),
    ("pos", Kind::Pos),
    ("org", Kind::Org),
    ("fad", Kind::Fade),
    ("pbo", Kind::Other),
    ("fs", Kind::Fs),
    ("fn", Kind::Fn),
    ("fr", Kind::Frz),
    ("fe", Kind::Other),
    ("be", Kind::Be),
    ("kf", Kind::Karaoke),
    ("ko", Kind::Karaoke),
    ("kt", Kind::Other),
    ("an", Kind::An),
    ("1c", Kind::C1),
    ("2c", Kind::C2),
    ("3c", Kind::C3),
    ("4c", Kind::C4),
    ("1a", Kind::A1),
    ("2a", Kind::A2),
    ("3a", Kind::A3),
    ("4a", Kind::A4),
    ("p", Kind::Drawing),
    ("b", Kind::Bold),
    ("i", Kind::Italic),
    ("u", Kind::Underline),
    ("s", Kind::Strike),
    ("k", Kind::Karaoke),
    ("K", Kind::Karaoke),
    ("q", Kind::Other),
    ("r", Kind::Reset),
    ("t", Kind::T),
    ("a", Kind::Other),
    ("c", Kind::C1),
];

fn is_number_byte(b: u8) -> bool {
    b.is_ascii_digit() || b == b'.' || b == b'-'
}

pub(crate) fn parse_strict_number(text: &str) -> Option<f64> {
    if text.is_empty()
        || text.starts_with('+')
        || text.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        || text.as_bytes().last().is_some_and(u8::is_ascii_whitespace)
    {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("inf") || lower.contains("nan") {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn leading_number(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut n = 0;
    while n < bytes.len() && is_number_byte(bytes[n]) {
        n += 1;
    }
    parse_strict_number(text.get(..n)?)
}

fn split_args(args: &str) -> Vec<&str> {
    args.split(',').collect()
}

fn inner(value: &str) -> &str {
    let Some(rest) = value.strip_prefix('(') else {
        return "";
    };
    rest.strip_suffix(')').unwrap_or(rest)
}

fn parse_numbers(args: &str) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    for part in split_args(args) {
        out.push(parse_strict_number(part)?);
    }
    Some(out)
}

#[derive(Clone, Copy, Debug)]
struct TagView<'a> {
    kind: Kind,
    name: &'a str,
    value: &'a str,
}

fn view_tag(tag: &str) -> TagView<'_> {
    let Some(body) = tag.strip_prefix('\\') else {
        return TagView {
            kind: Kind::Comment,
            name: "",
            value: tag,
        };
    };
    for &(name, kind) in NAMES {
        let Some(value) = body.strip_prefix(name) else {
            continue;
        };
        let mut out = TagView { kind, name, value };
        if out.kind == Kind::Fade {
            out.kind = match parse_numbers(inner(out.value)) {
                Some(ref args) if args.len() == 2 => Kind::Fad,
                Some(ref args) if args.len() == 7 => Kind::Fade,
                _ => Kind::Other,
            };
        } else if matches!(out.kind, Kind::VectClip | Kind::VectIClip)
            && parse_numbers(inner(out.value)).is_some_and(|args| args.len() == 4)
        {
            out.kind = if out.kind == Kind::VectClip {
                Kind::RectClip
            } else {
                Kind::RectIClip
            };
        }
        return out;
    }
    TagView {
        kind: Kind::Other,
        name: "",
        value: body,
    }
}

fn kind_of(tag: &str) -> Kind {
    view_tag(tag).kind
}

fn is_clip(k: Kind) -> bool {
    matches!(
        k,
        Kind::RectClip | Kind::RectIClip | Kind::VectClip | Kind::VectIClip
    )
}

fn is_alpha(k: Kind) -> bool {
    matches!(k, Kind::Alpha | Kind::A1 | Kind::A2 | Kind::A3 | Kind::A4)
}

fn is_colour(k: Kind) -> bool {
    matches!(k, Kind::C1 | Kind::C2 | Kind::C3 | Kind::C4)
}

fn is_once(k: Kind) -> bool {
    matches!(
        k,
        Kind::Pos
            | Kind::Org
            | Kind::Move
            | Kind::Fad
            | Kind::Fade
            | Kind::An
            | Kind::RectClip
            | Kind::RectIClip
    )
}

fn is_repeatable(k: Kind) -> bool {
    !is_once(k)
        && !matches!(
            k,
            Kind::Other | Kind::Comment | Kind::T | Kind::VectClip | Kind::VectIClip
        )
}

fn is_transformable(k: Kind) -> bool {
    matches!(
        k,
        Kind::Fs
            | Kind::Fsp
            | Kind::Fscx
            | Kind::Fscy
            | Kind::Frz
            | Kind::Frx
            | Kind::Fry
            | Kind::Bord
            | Kind::XBord
            | Kind::YBord
            | Kind::Shad
            | Kind::XShad
            | Kind::YShad
            | Kind::Alpha
            | Kind::A1
            | Kind::A2
            | Kind::A3
            | Kind::A4
            | Kind::C1
            | Kind::C2
            | Kind::C3
            | Kind::C4
            | Kind::Be
            | Kind::Blur
            | Kind::Fax
            | Kind::Fay
            | Kind::RectClip
            | Kind::RectIClip
    )
}

fn out_name(k: Kind) -> &'static str {
    match k {
        Kind::Fs => "fs",
        Kind::Fsp => "fsp",
        Kind::Fscx => "fscx",
        Kind::Fscy => "fscy",
        Kind::Frz => "frz",
        Kind::Frx => "frx",
        Kind::Fry => "fry",
        Kind::Bord => "bord",
        Kind::XBord => "xbord",
        Kind::YBord => "ybord",
        Kind::Shad => "shad",
        Kind::XShad => "xshad",
        Kind::YShad => "yshad",
        Kind::Alpha => "alpha",
        Kind::A1 => "1a",
        Kind::A2 => "2a",
        Kind::A3 => "3a",
        Kind::A4 => "4a",
        Kind::C1 => "1c",
        Kind::C2 => "2c",
        Kind::C3 => "3c",
        Kind::C4 => "4c",
        Kind::Be => "be",
        Kind::Blur => "blur",
        Kind::Fax => "fax",
        Kind::Fay => "fay",
        Kind::RectClip => "clip",
        Kind::RectIClip => "iclip",
        _ => "",
    }
}

pub(crate) fn round2(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    (value * 100.0 + 0.5).floor() / 100.0
}

pub(crate) fn format_g(value: f64) -> String {
    printf::general(value)
}

pub(crate) fn format_lua(value: f64) -> String {
    printf::general_prec(value, 14)
}

fn format_int(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }
    (value as i64).to_string()
}

fn format_hex(value: f64) -> String {
    let v = if value.is_finite() {
        (value as i64) as u64
    } else {
        0
    };
    format!("{v:02X}")
}

fn format_float(value: f64) -> String {
    if !value.is_finite() {
        return printf::general(value);
    }
    let text = format!("{value:.15}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

type Value = [f64; 4];

fn hex_value(value: &str) -> Option<Value> {
    let rest = value
        .strip_prefix("&H")
        .or_else(|| value.strip_prefix("&h"))?;
    let end = rest.find('&')?;
    if end == 0 {
        return None;
    }
    let hex = rest.get(..end)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u64::from_str_radix(hex, 16).ok()?;
    Some([
        ((v >> 16) & 255) as f64,
        ((v >> 8) & 255) as f64,
        (v & 255) as f64,
        (v & 255) as f64,
    ])
}

fn value_of(v: &TagView<'_>) -> Option<Value> {
    if is_colour(v.kind) {
        let c = hex_value(v.value)?;
        return Some([c[0], c[1], c[2], 0.0]);
    }
    if is_alpha(v.kind) {
        let c = hex_value(v.value)?;
        return Some([c[3], 0.0, 0.0, 0.0]);
    }
    if matches!(v.kind, Kind::RectClip | Kind::RectIClip) {
        let args = parse_numbers(inner(v.value))?;
        if args.len() != 4 {
            return None;
        }
        return Some([args[0], args[1], args[2], args[3]]);
    }
    let n = leading_number(v.value)?;
    Some([n, 0.0, 0.0, 0.0])
}

fn format_value(k: Kind, v: &Value) -> String {
    let name = format!("\\{}", out_name(k));
    if matches!(k, Kind::Fs | Kind::Be) {
        return format!("{name}{}", format_int(v[0]));
    }
    if is_colour(k) {
        return format!(
            "{name}&H{}{}{}&",
            format_hex(v[0]),
            format_hex(v[1]),
            format_hex(v[2])
        );
    }
    if is_alpha(k) {
        return format!("{name}&H{}&", format_hex(v[0]));
    }
    if matches!(k, Kind::RectClip | Kind::RectIClip) {
        return format!(
            "{name}({},{},{},{})",
            format_lua(v[0]),
            format_lua(v[1]),
            format_lua(v[2]),
            format_lua(v[3])
        );
    }
    format!("{name}{}", format_float(v[0]))
}

#[derive(Clone, Debug)]
pub(crate) struct Props {
    pub fontsize: f64,
    pub spacing: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub angle: f64,
    pub outline: f64,
    pub shadow: f64,
    pub align: i32,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub bgr: [[f64; 3]; 4],
    pub alpha: [f64; 4],
}

impl Default for Props {
    fn default() -> Self {
        Self {
            fontsize: 0.0,
            spacing: 0.0,
            scale_x: 100.0,
            scale_y: 100.0,
            angle: 0.0,
            outline: 0.0,
            shadow: 0.0,
            align: 2,
            margin_l: 0,
            margin_r: 0,
            margin_v: 0,
            bgr: [[0.0; 3]; 4],
            alpha: [0.0; 4],
        }
    }
}

pub(crate) fn props_of(style: &StyleValues) -> Props {
    let num = |bytes: &[u8]| -> f64 {
        std::str::from_utf8(bytes)
            .ok()
            .and_then(parse_strict_number)
            .unwrap_or(0.0)
    };
    let colours = [style.primary, style.secondary, style.outline, style.back];
    let mut bgr = [[0.0; 3]; 4];
    let mut alpha = [0.0; 4];
    for (i, c) in colours.iter().enumerate() {
        bgr[i] = [c.b as f64, c.g as f64, c.r as f64];
        alpha[i] = c.a as f64;
    }
    Props {
        fontsize: num(&style.fontsize),
        spacing: num(&style.spacing),
        scale_x: num(&style.scale_x),
        scale_y: num(&style.scale_y),
        angle: num(&style.angle),
        outline: num(&style.outline_width),
        shadow: num(&style.shadow),
        align: num(&style.alignment) as i32,
        margin_l: num(&style.margin_left) as i32,
        margin_r: num(&style.margin_right) as i32,
        margin_v: num(&style.margin_vertical) as i32,
        bgr,
        alpha,
    }
}

fn style_value(k: Kind, p: &Props, res_x: f64, res_y: f64) -> Option<Value> {
    match k {
        Kind::Fs => Some([p.fontsize, 0.0, 0.0, 0.0]),
        Kind::Fsp => Some([p.spacing, 0.0, 0.0, 0.0]),
        Kind::Fscx => Some([p.scale_x, 0.0, 0.0, 0.0]),
        Kind::Fscy => Some([p.scale_y, 0.0, 0.0, 0.0]),
        Kind::Frz => Some([p.angle, 0.0, 0.0, 0.0]),
        Kind::Bord => Some([p.outline, 0.0, 0.0, 0.0]),
        Kind::Shad => Some([p.shadow, 0.0, 0.0, 0.0]),
        Kind::A1 => Some([p.alpha[0], 0.0, 0.0, 0.0]),
        Kind::A2 => Some([p.alpha[1], 0.0, 0.0, 0.0]),
        Kind::A3 => Some([p.alpha[2], 0.0, 0.0, 0.0]),
        Kind::A4 => Some([p.alpha[3], 0.0, 0.0, 0.0]),
        Kind::C1 => Some([p.bgr[0][0], p.bgr[0][1], p.bgr[0][2], 0.0]),
        Kind::C2 => Some([p.bgr[1][0], p.bgr[1][1], p.bgr[1][2], 0.0]),
        Kind::C3 => Some([p.bgr[2][0], p.bgr[2][1], p.bgr[2][2], 0.0]),
        Kind::C4 => Some([p.bgr[3][0], p.bgr[3][1], p.bgr[3][2], 0.0]),
        Kind::RectClip | Kind::RectIClip => Some([0.0, 0.0, res_x, res_y]),
        _ => is_transformable(k).then_some([0.0; 4]),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub block: bool,
    pub text: String,
    pub tags: Vec<String>,
}

fn split_tags(block: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0i32;
    for c in block.chars() {
        if c == '\\' && depth == 0 {
            out.push(String::new());
        }
        if out.is_empty() {
            out.push(String::new());
        }
        if let Some(last) = out.last_mut() {
            last.push(c);
        }
        if c == '(' {
            depth += 1;
        } else if c == ')' && depth > 0 {
            depth -= 1;
        }
    }
    out
}

pub(crate) fn parse_text(text: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let open = rest.find('{').map(|pos| i + pos);
        let close = open.and_then(|o| text[o..].find('}').map(|pos| o + pos));
        if open != Some(i) || close.is_none() {
            let end = match (open, close) {
                (Some(o), Some(_)) => o,
                _ => text.len(),
            };
            let chunk = &text[i..end];
            if let Some(last) = out.last_mut()
                && !last.block
            {
                last.text.push_str(chunk);
            } else {
                out.push(Piece {
                    block: false,
                    text: chunk.to_owned(),
                    tags: Vec::new(),
                });
            }
            i = end;
            continue;
        }
        if let (Some(o), Some(c)) = (open, close) {
            out.push(Piece {
                block: true,
                text: String::new(),
                tags: split_tags(&text[o + 1..c]),
            });
            i = c + 1;
        } else {
            break;
        }
    }
    out
}

pub(crate) fn render_text(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for p in pieces {
        if !p.block {
            out.push_str(&p.text);
            continue;
        }
        if p.tags.is_empty() {
            continue;
        }
        out.push('{');
        for t in &p.tags {
            out.push_str(t);
        }
        out.push('}');
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct Transform<'a> {
    start: f64,
    end: f64,
    accel: f64,
    effect: &'a str,
}

fn transform_of(value: &str, duration: i64) -> Transform<'_> {
    let content = inner(value);
    let slash = content.find('\\');
    let effect = slash.map_or("", |pos| &content[pos..]);
    let head = &content[..slash.unwrap_or(content.len())];
    let head = head.strip_suffix(',').unwrap_or(head);
    let mut args = Vec::new();
    if !head.is_empty() {
        for part in split_args(head) {
            args.push(parse_strict_number(part).unwrap_or(0.0));
        }
    }
    let mut out = Transform {
        start: 0.0,
        end: 0.0,
        accel: 1.0,
        effect,
    };
    if args.len() == 1 || args.len() >= 3 {
        out.accel = if args.len() == 1 { args[0] } else { args[2] };
    }
    if args.len() >= 2 {
        out.start = args[0];
        out.end = args[1];
    }
    if out.end == 0.0 {
        out.end = duration as f64;
    }
    out
}

fn drop_empty_blocks(pieces: &mut Vec<Piece>) {
    pieces.retain(|p| !(p.block && p.tags.is_empty()));
}

fn dedupe(pieces: &mut Vec<Piece>) {
    let mut drop_set: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut first: BTreeMap<Kind, (usize, usize)> = BTreeMap::new();
    for (p, piece) in pieces.iter().enumerate() {
        if !piece.block {
            continue;
        }
        for (t, tag) in piece.tags.iter().enumerate() {
            let k = kind_of(tag);
            if !is_once(k) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = first.entry(k) {
                e.insert((p, t));
            } else {
                drop_set.insert((p, t));
            }
        }
    }
    for (a, b) in [
        (Kind::Move, Kind::Pos),
        (Kind::Fade, Kind::Fad),
        (Kind::RectClip, Kind::RectIClip),
    ] {
        if let (Some(&pos_a), Some(&pos_b)) = (first.get(&a), first.get(&b)) {
            let later = if pos_a < pos_b { b } else { a };
            for (p, piece) in pieces.iter().enumerate() {
                if !piece.block {
                    continue;
                }
                for (t, tag) in piece.tags.iter().enumerate() {
                    if kind_of(tag) == later {
                        drop_set.insert((p, t));
                    }
                }
            }
        }
    }
    let mut p = 0;
    while p < pieces.len() {
        let mut end = p;
        while end < pieces.len() && pieces[end].block {
            end += 1;
        }
        let mut seen: BTreeSet<Kind> = BTreeSet::new();
        for q in (p..end).rev() {
            for t in (0..pieces[q].tags.len()).rev() {
                let k = kind_of(&pieces[q].tags[t]);
                if is_repeatable(k) && !seen.insert(k) {
                    drop_set.insert((q, t));
                }
            }
        }
        p = if end == p { p + 1 } else { end };
    }
    for (p, piece) in pieces.iter_mut().enumerate().rev() {
        for t in (0..piece.tags.len()).rev() {
            if drop_set.contains(&(p, t)) || piece.tags[t] == "\\clip()" {
                piece.tags.remove(t);
            }
        }
    }
    drop_empty_blocks(pieces);
}

fn has_any(tags: &[String], from: usize, kinds: &[Kind]) -> bool {
    tags.get(from..)
        .unwrap_or(&[])
        .iter()
        .any(|tag| kinds.contains(&kind_of(tag)))
}

fn missing_tags(
    tags: &[String],
    from: usize,
    p: &Props,
    setup: &Setup<'_>,
    fades: bool,
) -> Vec<String> {
    let o = &setup.options;
    let scale = o.main.scale;
    let mut out = Vec::new();
    let mut add = |on: bool, k: Kind, value: f64, skip_zero: bool| {
        if on && !has_any(tags, from, &[k]) && !(skip_zero && value == 0.0) {
            out.push(format!("\\{}{}", out_name(k), format_g(value)));
        }
    };
    add(scale, Kind::Fscx, p.scale_x, true);
    add(scale, Kind::Fscy, p.scale_y, true);
    add(scale && o.border, Kind::Bord, p.outline, true);
    add(scale && o.shadow, Kind::Shad, p.shadow, true);
    add(o.main.rotation, Kind::Frz, p.angle, false);
    if !o.bake_transforms || !fades || has_any(tags, from, &[Kind::Alpha]) {
        return out;
    }
    if p.alpha.iter().all(|&a| a == 0.0) {
        out.push("\\alpha&H00&".to_owned());
        return out;
    }
    let mut alpha = |k: Kind, value: f64| out.push(format_value(k, &[value, 0.0, 0.0, 0.0]));
    if !has_any(tags, from, &[Kind::A1]) {
        alpha(Kind::A1, p.alpha[0]);
    }
    if !has_any(tags, from, &[Kind::A2]) && has_any(tags, from, &[Kind::Karaoke]) {
        alpha(Kind::A2, p.alpha[1]);
    }
    if !has_any(tags, from, &[Kind::A3])
        && (has_any(tags, from, &[Kind::Bord, Kind::XBord, Kind::YBord]) || p.outline > 0.0)
    {
        alpha(Kind::A3, p.alpha[2]);
    }
    if !has_any(tags, from, &[Kind::A4])
        && (has_any(tags, from, &[Kind::Shad, Kind::XShad, Kind::YShad]) || p.shadow > 0.0)
    {
        alpha(Kind::A4, p.alpha[3]);
    }
    out
}

fn map_pairs(text: &str, separator: char, mut f: impl FnMut(f64, f64) -> [f64; 2]) -> String {
    let bytes = text.as_bytes();
    let sep = separator as u8;
    let run = |from: usize| -> usize {
        let mut j = from;
        while j < bytes.len() && is_number_byte(bytes[j]) {
            j += 1;
        }
        j
    };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let a = run(i);
        if a > i && a < bytes.len() && bytes[a] == sep {
            let b = run(a + 1);
            if b > a + 1
                && let (Some(x), Some(y)) = (
                    text.get(i..a).and_then(parse_strict_number),
                    text.get(a + 1..b).and_then(parse_strict_number),
                )
            {
                let [nx, ny] = f(x, y);
                out.push_str(&format_g(round2(nx)));
                out.push(separator);
                out.push_str(&format_g(round2(ny)));
                i = b;
                continue;
            }
        }
        if let Some(ch) = text.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn clip_to_float(tag: &str) -> String {
    let v = view_tag(tag);
    let content = inner(v.value);
    let Some(comma) = content.find(',') else {
        return tag.to_owned();
    };
    if matches!(v.kind, Kind::RectClip | Kind::RectIClip) {
        return tag.to_owned();
    }
    let scale_str = &content[..comma];
    if scale_str.is_empty() || !scale_str.bytes().all(|b| b.is_ascii_digit()) {
        return tag.to_owned();
    }
    let Some(scale) = parse_strict_number(scale_str) else {
        return tag.to_owned();
    };
    let divisor = 2.0_f64.exact_powf(scale - 1.0);
    if !divisor.is_finite() || divisor == 0.0 {
        return tag.to_owned();
    }
    let points = map_pairs(&content[comma + 1..], ' ', |x, y| {
        [x / divisor, y / divisor]
    });
    format!("\\{}({points})", v.name)
}

fn rect_to_vector(tag: &str) -> String {
    let v = view_tag(tag);
    let Some(a) = parse_numbers(inner(v.value)) else {
        return tag.to_owned();
    };
    if a.len() != 4 {
        return tag.to_owned();
    }
    format!(
        "\\{}(m {} {} l {} {} {} {} {} {})",
        v.name,
        format_g(a[0]),
        format_g(a[1]),
        format_g(a[2]),
        format_g(a[1]),
        format_g(a[2]),
        format_g(a[3]),
        format_g(a[0]),
        format_g(a[3])
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ResolvedFrame {
    pub x: f64,
    pub y: f64,
    pub ratio: f64,
    pub turn: f64,
}

impl Default for ResolvedFrame {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            ratio: 1.0,
            turn: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ResolvedTrack {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub scale: Vec<f64>,
    pub turn: Vec<f64>,
    pub ref_idx: usize,
}

impl ResolvedTrack {
    pub fn at(&self, index: usize) -> ResolvedFrame {
        if self.x.is_empty() {
            return ResolvedFrame::default();
        }
        let idx = index.min(self.x.len() - 1);
        let r = self.ref_idx.min(self.x.len() - 1);
        let base_scale = self.scale[r];
        let ratio = if base_scale != 0.0 && base_scale.is_finite() {
            self.scale[idx] / base_scale
        } else {
            1.0
        };
        ResolvedFrame {
            x: self.x[idx],
            y: self.y[idx],
            ratio,
            turn: self.turn[idx] - self.turn[r],
        }
    }

    pub fn follow(&self, px: f64, py: f64, frame: ResolvedFrame) -> [f64; 2] {
        if self.x.is_empty() {
            return [px, py];
        }
        let r = self.ref_idx.min(self.x.len() - 1);
        let dx = (px - self.x[r]) * frame.ratio;
        let dy = (py - self.y[r]) * frame.ratio;
        let radius = (dx * dx + dy * dy).sqrt();
        let angle = dy.exact_atan2(dx) * DEG;
        [
            frame.x + radius * ((angle - frame.turn) * RAD).exact_cos(),
            frame.y + radius * ((angle - frame.turn) * RAD).exact_sin(),
        ]
    }
}

pub(crate) fn resolve_track(
    data: &MotionTrack,
    follow: &MotionFollow,
    res_x: f64,
    res_y: f64,
) -> ResolvedTrack {
    let sx = res_x
        / if data.width > 0 {
            f64::from(data.width)
        } else {
            res_x
        };
    let sy = res_y
        / if data.height > 0 {
            f64::from(data.height)
        } else {
            res_y
        };
    let n = data
        .x
        .len()
        .min(data.y.len())
        .min(data.scale_x.len())
        .min(data.rotation.len());
    let ref_idx = (follow.relative_frame.clamp(1, (n as i32).max(1)) - 1) as usize;
    let mut t = ResolvedTrack {
        x: Vec::with_capacity(n),
        y: Vec::with_capacity(n),
        scale: Vec::with_capacity(n),
        turn: Vec::with_capacity(n),
        ref_idx,
    };
    for i in 0..n {
        t.x.push(sx * data.x[i]);
        t.y.push(sy * data.y[i]);
        t.scale.push(data.scale_x[i]);
        t.turn.push(-data.rotation[i]);
    }
    let hold = |v: &mut Vec<f64>, on: bool| {
        if !on && !v.is_empty() {
            let keep = v[ref_idx.min(v.len() - 1)];
            v.fill(keep);
        }
    };
    hold(&mut t.x, follow.x);
    hold(&mut t.y, follow.y);
    hold(&mut t.scale, follow.scale);
    hold(&mut t.turn, follow.rotation);
    t
}

pub(crate) struct Setup<'a> {
    pub main: &'a ResolvedTrack,
    pub rect: Option<&'a ResolvedTrack>,
    pub vector: Option<&'a ResolvedTrack>,
    pub options: MotionOptions,
    pub res_x: f64,
    pub res_y: f64,
    pub styles: BTreeMap<String, Props>,
}

impl Setup<'_> {
    pub fn follows_main(&self) -> bool {
        let m = &self.options.main;
        m.x || m.y || m.scale || m.rotation
    }

    pub fn touches_clips(&self) -> bool {
        let m = &self.options.main;
        let c = &self.options.clip;
        m.rect_clips
            || m.vector_clips
            || m.rect_to_vector
            || (self.options.clip_track.is_some()
                && (c.rect_clips || c.vector_clips || c.rect_to_vector))
    }

    pub fn to_vector(&self) -> bool {
        self.options.main.rect_to_vector
            || (self.options.clip_track.is_some() && self.options.clip.rect_to_vector)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Move {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub t1: f64,
    pub t2: f64,
}

impl Move {
    pub fn at(&self, time: f64) -> [f64; 2] {
        let progress = if self.t2 > self.t1 {
            ((time - self.t1) / (self.t2 - self.t1)).clamp(0.0, 1.0)
        } else if time >= self.t1 {
            1.0
        } else {
            0.0
        };
        [
            (1.0 - progress) * self.x1 + progress * self.x2,
            (1.0 - progress) * self.y1 + progress * self.y2,
        ]
    }
}

fn move_of(v: &TagView<'_>, duration: i64) -> Option<Move> {
    let a = parse_numbers(inner(v.value))?;
    if a.len() != 4 && a.len() != 6 {
        return None;
    }
    Some(Move {
        x1: a[0],
        y1: a[1],
        x2: a[2],
        y2: a[3],
        t1: if a.len() == 6 { a[4] } else { 0.0 },
        t2: if a.len() == 6 { a[5] } else { duration as f64 },
    })
}

pub(crate) struct PreparedLine {
    pub pieces: Vec<Piece>,
    pub props: Props,
    pub mv: Option<Move>,
    pub has_org: bool,
    pub has_clip: bool,
    pub duration: i64,
}

impl PreparedLine {
    pub fn linear(&self, setup: &Setup<'_>) -> bool {
        setup.options.linear
            && !(setup.options.origin && self.has_org)
            && !((setup.rect.is_some() || setup.vector.is_some()) && self.has_clip)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Frames {
    main: ResolvedFrame,
    rect: ResolvedFrame,
    vector: ResolvedFrame,
    index: usize,
    dx: f64,
    dy: f64,
}

fn frames_at(setup: &Setup<'_>, index: usize) -> Frames {
    let mut f = Frames {
        index,
        main: setup.main.at(index),
        ..Frames::default()
    };
    if let Some(rect) = setup.rect {
        f.rect = rect.at(index);
        f.rect.turn = 0.0;
    }
    if let Some(vector) = setup.vector {
        f.vector = vector.at(index);
    }
    f
}

fn pos_tag(x: f64, y: f64) -> String {
    format!("\\pos({},{})", format_g(round2(x)), format_g(round2(y)))
}

fn follow_tag(tag: &str, setup: &Setup<'_>, f: &Frames) -> String {
    let v = view_tag(tag);
    let o = &setup.options;
    let main = !o.clips_only;
    let scale = main && o.main.scale;
    let times = |factor: f64| -> String {
        match leading_number(v.value) {
            Some(n) => format!("\\{}{}", v.name, format_lua(round2(n * factor))),
            None => tag.to_owned(),
        }
    };
    match v.kind {
        Kind::Pos | Kind::Org => {
            let enabled = if v.kind == Kind::Pos {
                setup.follows_main()
            } else {
                o.origin
            };
            if !main || !enabled {
                return tag.to_owned();
            }
            let Some(args) = parse_numbers(inner(v.value)) else {
                return tag.to_owned();
            };
            if args.len() != 2 {
                return tag.to_owned();
            }
            if v.kind == Kind::Pos && o.absolute {
                if let (Some(&x), Some(&y)) = (setup.main.x.get(f.index), setup.main.y.get(f.index))
                {
                    return pos_tag(x, y);
                }
                return tag.to_owned();
            }
            let [x, y] = setup.main.follow(args[0], args[1], f.main);
            format!(
                "\\{}({},{})",
                v.name,
                format_g(round2(x)),
                format_g(round2(y))
            )
        }
        Kind::Fscx | Kind::Fscy => {
            if scale {
                times(f.main.ratio)
            } else {
                tag.to_owned()
            }
        }
        Kind::Bord | Kind::XBord | Kind::YBord => {
            if scale && o.border {
                times(f.main.ratio)
            } else {
                tag.to_owned()
            }
        }
        Kind::Shad | Kind::XShad | Kind::YShad => {
            if scale && o.shadow {
                times(f.main.ratio)
            } else {
                tag.to_owned()
            }
        }
        Kind::Blur => {
            if scale && o.blur {
                times(1.0 - (1.0 - f.main.ratio) * o.blur_scale)
            } else {
                tag.to_owned()
            }
        }
        Kind::Frz => {
            if !main || !o.main.rotation {
                return tag.to_owned();
            }
            match leading_number(v.value) {
                Some(n) => format!("\\{}{}", v.name, format_lua(round2(n + f.main.turn))),
                None => tag.to_owned(),
            }
        }
        Kind::RectClip | Kind::RectIClip => {
            let Some(rect) = setup.rect else {
                return tag.to_owned();
            };
            let mapped = map_pairs(v.value, ',', |x, y| rect.follow(x + f.dx, y + f.dy, f.rect));
            format!("\\{}{mapped}", v.name)
        }
        Kind::VectClip | Kind::VectIClip => {
            let Some(vector) = setup.vector else {
                return tag.to_owned();
            };
            let mapped = map_pairs(v.value, ' ', |x, y| {
                vector.follow(x + f.dx, y + f.dy, f.vector)
            });
            format!("\\{}{mapped}", v.name)
        }
        _ => tag.to_owned(),
    }
}

fn is_followed_kind(tag: &str) -> bool {
    matches!(
        kind_of(tag),
        Kind::Pos
            | Kind::Org
            | Kind::Fscx
            | Kind::Fscy
            | Kind::Bord
            | Kind::XBord
            | Kind::YBord
            | Kind::Shad
            | Kind::XShad
            | Kind::YShad
            | Kind::Blur
            | Kind::Frz
            | Kind::RectClip
            | Kind::RectIClip
            | Kind::VectClip
            | Kind::VectIClip
    )
}

fn follow_transform(tag: &str, setup: &Setup<'_>, f: &Frames) -> String {
    let v = view_tag(tag);
    let content = inner(v.value);
    let Some(slash) = content.find('\\') else {
        return tag.to_owned();
    };
    let mut out = format!("\\t({}", &content[..slash]);
    for t in split_tags(&content[slash..]) {
        out.push_str(&follow_tag(&t, setup, f));
    }
    out.push(')');
    out
}

fn apply_delta(setup: &Setup<'_>, pieces: &[Piece], f: &mut Frames) {
    if !setup.options.absolute {
        return;
    }
    let (Some(&mx), Some(&my)) = (setup.main.x.get(f.index), setup.main.y.get(f.index)) else {
        return;
    };
    for piece in pieces {
        if !piece.block {
            continue;
        }
        for tag in &piece.tags {
            let v = view_tag(tag);
            if v.kind != Kind::Pos || f.dx != 0.0 || f.dy != 0.0 {
                continue;
            }
            if let Some(args) = parse_numbers(inner(v.value))
                && args.len() == 2
            {
                f.dx = mx - args[0];
                f.dy = my - args[1];
            }
        }
    }
}

fn state_of(p: &Props, setup: &Setup<'_>) -> BTreeMap<Kind, Value> {
    let mut out = BTreeMap::new();
    for &k in ALL_KINDS {
        if let Some(v) = style_value(k, p, setup.res_x, setup.res_y) {
            out.insert(k, v);
        }
    }
    out
}

fn remember(state: &mut BTreeMap<Kind, Value>, k: Kind, v: Value) {
    state.insert(k, v);
    if k == Kind::Alpha {
        for a in [Kind::A1, Kind::A2, Kind::A3, Kind::A4] {
            state.insert(a, v);
        }
    }
}

pub(crate) struct FrameTime {
    pub index: usize,
    pub delta: i64,
    pub evaluate: i64,
}

fn bake(pieces: &mut [Piece], line: &PreparedLine, setup: &Setup<'_>, time: &FrameTime) {
    let mut state = state_of(&line.props, setup);
    for piece in pieces.iter_mut() {
        if !piece.block {
            continue;
        }
        let mut i = 0;
        while i < piece.tags.len() {
            let tag_clone = piece.tags[i].clone();
            let v = view_tag(&tag_clone);
            if v.kind == Kind::Reset {
                let props = setup.styles.get(v.value).unwrap_or(&line.props);
                state = state_of(props, setup);
                i += 1;
                continue;
            }
            if v.kind != Kind::T {
                if is_transformable(v.kind)
                    && let Some(val) = value_of(&v)
                {
                    remember(&mut state, v.kind, val);
                }
                i += 1;
                continue;
            }
            let t = transform_of(v.value, line.duration);
            let delta = time.delta as f64;
            let start = t.start - delta;
            let end = t.end - delta;
            let now = time.evaluate as f64;
            let linear = if end != start {
                (now - start) / (end - start)
            } else if now >= start {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            };
            let progress = linear.exact_powf(t.accel);
            let mut targets: Vec<(Kind, Vec<Value>)> = Vec::new();
            for sub in split_tags(t.effect) {
                let e = view_tag(&sub);
                let Some(val) = value_of(&e) else {
                    continue;
                };
                if !is_transformable(e.kind) {
                    continue;
                }
                if let Some((_, list)) = targets.iter_mut().find(|(k, _)| *k == e.kind) {
                    list.push(val);
                } else {
                    targets.push((e.kind, vec![val]));
                }
            }
            let mut baked = Vec::with_capacity(targets.len());
            for (k, ends) in targets {
                let mut value = state.get(&k).copied().unwrap_or([0.0; 4]);
                if linear >= 1.0 {
                    if let Some(&last) = ends.last() {
                        value = last;
                    }
                } else if linear > 0.0 || linear.is_nan() {
                    for e in ends {
                        for c in 0..4 {
                            value[c] = (1.0 - progress) * value[c] + progress * e[c];
                        }
                    }
                }
                baked.push(format_value(k, &value));
                remember(&mut state, k, value);
            }
            let added = baked.len();
            piece.tags.splice(i..=i, baked);
            i += added;
        }
    }
}

fn scale_fades(pieces: &mut [Piece], delta: i64) {
    let mut fade: Option<Vec<f64>> = None;
    for piece in pieces.iter_mut() {
        if !piece.block {
            continue;
        }
        piece.tags.retain(|tag| {
            let v = view_tag(tag);
            if v.kind != Kind::Fade {
                return true;
            }
            fade = parse_numbers(inner(v.value));
            false
        });
    }
    let Some(f) = fade else {
        return;
    };
    if f.len() != 7 {
        return;
    }
    let [a1, a2, a3, t1, t2, t3, t4] = [f[0], f[1], f[2], f[3], f[4], f[5], f[6]];
    let d = delta as f64;
    let alpha = if d < t1 {
        a1
    } else if d < t2 {
        if t2 != t1 {
            a1 + (a2 - a1) * (d - t1) / (t2 - t1)
        } else {
            a2
        }
    } else if d < t3 {
        a2
    } else if d < t4 {
        if t4 != t3 {
            a2 + (a3 - a2) * (d - t3) / (t4 - t3)
        } else {
            a3
        }
    } else {
        a3
    };
    let factor = (255.0 - alpha) / 255.0;
    for piece in pieces.iter_mut() {
        if !piece.block {
            continue;
        }
        for tag in &mut piece.tags {
            let v = view_tag(tag);
            if !is_alpha(v.kind) {
                continue;
            }
            if let Some(val) = value_of(&v) {
                let scaled = (255.0 - factor * (255.0 - val[0]) + 0.5).floor();
                *tag = format_value(v.kind, &[scaled, 0.0, 0.0, 0.0]);
            }
        }
    }
}

fn shift_animations(pieces: &mut [Piece], line: &PreparedLine, delta: i64) {
    let d = delta as f64;
    let duration = line.duration as f64;
    for piece in pieces.iter_mut() {
        if !piece.block {
            continue;
        }
        let mut out = Vec::with_capacity(piece.tags.len());
        for tag in &piece.tags {
            let v = view_tag(tag);
            if v.kind == Kind::Fade {
                let parts = split_args(inner(v.value));
                let mut text = String::from("\\fade(");
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        text.push(',');
                    }
                    if i < 3 {
                        text.push_str(part);
                    } else {
                        text.push_str(&format_lua(parse_strict_number(part).unwrap_or(0.0) - d));
                    }
                }
                text.push(')');
                out.push(text);
                continue;
            }
            if v.kind != Kind::T {
                out.push(tag.clone());
                continue;
            }
            let t = transform_of(v.value, line.duration);
            let start = t.start - d;
            let end = t.end - d;
            if t.effect.is_empty() || (end > 0.0 && (start > duration || end < start)) {
                continue;
            }
            if end <= 0.0 {
                out.extend(split_tags(t.effect));
                continue;
            }
            let mut text = format!("\\t({},{},", format_lua(start), format_lua(end));
            if t.accel != 1.0 {
                text.push_str(&format_lua(t.accel));
                text.push(',');
            }
            text.push_str(t.effect);
            text.push(')');
            out.push(text);
        }
        piece.tags = out;
    }
}

fn replace_move(pieces: &mut [Piece], mv: Move, time: f64) {
    for piece in pieces.iter_mut() {
        if !piece.block {
            continue;
        }
        for tag in &mut piece.tags {
            if kind_of(tag) != Kind::Move {
                continue;
            }
            let [x, y] = mv.at(time);
            *tag = format!("\\pos({},{})", format_lua(x), format_lua(y));
        }
    }
}

pub(crate) fn prepare_line(
    text: &str,
    duration: i64,
    props: &Props,
    setup: &Setup<'_>,
    line_margin_l: i32,
    line_margin_r: i32,
    line_margin_v: i32,
) -> PreparedLine {
    let mut line = PreparedLine {
        pieces: parse_text(text),
        props: props.clone(),
        mv: None,
        has_org: false,
        has_clip: false,
        duration,
    };
    for piece in &mut line.pieces {
        if !piece.block {
            continue;
        }
        for tag in &mut piece.tags {
            let v = view_tag(tag);
            if v.kind != Kind::Fad {
                continue;
            }
            let Some(args) = parse_numbers(inner(v.value)) else {
                continue;
            };
            if args.len() != 2 {
                continue;
            }
            let (in_ms, out_ms) = (args[0], args[1]);
            if in_ms != in_ms.floor() || out_ms != out_ms.floor() || in_ms < 0.0 || out_ms < 0.0 {
                continue;
            }
            *tag = format!(
                "\\fade(255,0,255,0,{},{},{duration})",
                format_int(in_ms),
                duration.saturating_sub(out_ms as i64)
            );
        }
    }
    dedupe(&mut line.pieces);
    let mut fades = false;
    for piece in &line.pieces {
        if !piece.block {
            continue;
        }
        for tag in &piece.tags {
            if kind_of(tag) == Kind::Fade {
                fades = true;
            }
        }
    }

    let mut align: Option<i32> = None;
    let mut positioned = false;
    for piece in &line.pieces {
        if !piece.block {
            continue;
        }
        for tag in &piece.tags {
            let v = view_tag(tag);
            if v.kind == Kind::An && align.is_none() {
                align = Some(leading_number(v.value).unwrap_or(0.0) as i32);
            }
            if positioned || !matches!(v.kind, Kind::Pos | Kind::Move) {
                continue;
            }
            if v.kind == Kind::Pos {
                positioned = parse_numbers(inner(v.value)).is_some();
            } else {
                line.mv = move_of(&v, duration);
                positioned = line.mv.is_some();
            }
        }
    }
    if !positioned {
        let an = align.unwrap_or(props.align);
        let mv = f64::from(if line_margin_v != 0 {
            line_margin_v
        } else {
            props.margin_v
        });
        let ml = f64::from(if line_margin_l != 0 {
            line_margin_l
        } else {
            props.margin_l
        });
        let mr = f64::from(if line_margin_r != 0 {
            line_margin_r
        } else {
            props.margin_r
        });
        let x = if an % 3 == 0 {
            setup.res_x - mr
        } else if an % 3 == 1 {
            ml
        } else {
            0.5 * setup.res_x
        };
        let row = (an + 2) / 3;
        let y = if row == 1 {
            setup.res_y - mv
        } else if row == 2 {
            0.5 * setup.res_y
        } else {
            mv
        };
        if !line.pieces.first().is_some_and(|p| p.block) {
            line.pieces.insert(
                0,
                Piece {
                    block: true,
                    text: String::new(),
                    tags: Vec::new(),
                },
            );
        }
        if let Some(first) = line.pieces.first_mut() {
            first
                .tags
                .insert(0, format!("\\pos({},{})", format_g(x), format_g(y)));
        }
    }
    if let Some(first) = line.pieces.first_mut()
        && first.block
    {
        let missing = missing_tags(&first.tags, 0, props, setup, fades);
        first.tags.splice(0..0, missing);
    }
    for piece in &mut line.pieces {
        if !piece.block {
            continue;
        }
        line.has_org = line.has_org || has_any(&piece.tags, 0, &[Kind::Org]);
        if let Some(at) = piece.tags.iter().position(|t| kind_of(t) == Kind::Reset) {
            let style_name = view_tag(&piece.tags[at]).value.to_owned();
            let style_props = setup.styles.get(&style_name).unwrap_or(props);
            let missing = missing_tags(&piece.tags, at + 1, style_props, setup, fades);
            piece.tags.splice(at + 1..at + 1, missing);
        }
        if !setup.touches_clips() {
            continue;
        }
        for tag in &mut piece.tags {
            if !is_clip(kind_of(tag)) {
                continue;
            }
            line.has_clip = true;
            *tag = clip_to_float(tag);
            if setup.to_vector() {
                *tag = rect_to_vector(tag);
            }
        }
    }
    line
}

pub(crate) fn frame_text(line: &PreparedLine, setup: &Setup<'_>, time: &FrameTime) -> String {
    let mut pieces = line.pieces.clone();
    if setup.options.bake_transforms {
        bake(&mut pieces, line, setup, time);
        scale_fades(&mut pieces, time.delta);
    } else {
        shift_animations(&mut pieces, line, time.delta);
    }
    if let Some(mv) = line.mv {
        replace_move(&mut pieces, mv, time.delta as f64);
    }
    let mut f = frames_at(setup, time.index);
    apply_delta(setup, &pieces, &mut f);
    for piece in &mut pieces {
        if !piece.block {
            continue;
        }
        for tag in &mut piece.tags {
            *tag = if kind_of(tag) == Kind::T {
                follow_transform(tag, setup, &f)
            } else {
                follow_tag(tag, setup, &f)
            };
        }
    }
    render_text(&pieces)
}

pub(crate) struct LinearSpan {
    pub first: usize,
    pub last: usize,
    pub begin: i64,
    pub end: i64,
}

pub(crate) fn linear_text(line: &PreparedLine, setup: &Setup<'_>, span: &LinearSpan) -> String {
    let mut first = frames_at(setup, span.first);
    let mut last = frames_at(setup, span.last);
    let mut at_first = line.pieces.clone();
    let mut at_last = line.pieces.clone();
    if let Some(mv) = line.mv
        && setup.follows_main()
        && !setup.options.clips_only
    {
        replace_move(&mut at_first, mv, span.begin as f64);
        replace_move(&mut at_last, mv, span.end as f64);
    }
    apply_delta(setup, &at_first, &mut first);
    apply_delta(setup, &at_last, &mut last);
    let times = format!("{},{}", span.begin, span.end);
    let mut out = at_first;
    for (p, piece) in out.iter_mut().enumerate() {
        if !piece.block {
            continue;
        }
        let mut tags = Vec::with_capacity(piece.tags.len());
        for (t, tag) in piece.tags.iter().enumerate() {
            if !is_followed_kind(tag) {
                tags.push(tag.clone());
                continue;
            }
            let last_tag = at_last
                .get(p)
                .and_then(|lp| lp.tags.get(t))
                .map_or(tag.as_str(), String::as_str);
            let a = follow_tag(tag, setup, &first);
            let b = follow_tag(last_tag, setup, &last);
            if a == *tag && b == last_tag {
                tags.push(tag.clone());
                continue;
            }
            let va = view_tag(&a);
            let vb = view_tag(&b);
            if va.kind == Kind::Pos && vb.kind == Kind::Pos {
                tags.push(format!(
                    "\\move({},{},{times})",
                    inner(va.value),
                    inner(vb.value)
                ));
                continue;
            }
            tags.push(a);
            tags.push(format!("\\t({times},{b})"));
        }
        piece.tags = tags;
    }
    render_text(&out)
}

pub(crate) fn finish_frame(text: &str, karaoke_shift: f64) -> String {
    let mut pieces = parse_text(text);
    dedupe(&mut pieces);
    let mut shift = karaoke_shift;
    for piece in &mut pieces {
        if !piece.block {
            continue;
        }
        let mut tags = Vec::with_capacity(piece.tags.len());
        for tag in &piece.tags {
            let v = view_tag(tag);
            let time = if v.kind == Kind::Karaoke {
                leading_number(v.value)
            } else {
                None
            };
            let Some(time) = time else {
                tags.push(tag.clone());
                continue;
            };
            if shift <= 0.0 || shift.is_nan() {
                tags.push(tag.clone());
                continue;
            }
            let old = -shift;
            let left = time - shift;
            shift -= time;
            if left <= 0.0 || left.is_nan() {
                continue;
            }
            let name = format!("\\{}", v.name);
            if v.name == "kf" {
                tags.push(format!(
                    "{name}{}{name}{}",
                    format_int(old),
                    format_int(time)
                ));
            } else {
                tags.push(format!("{name}{}", format_int(left)));
            }
        }
        piece.tags = tags;
    }
    render_text(&pieces)
}

pub(crate) fn finish_linear(text: &str) -> String {
    render_text(&parse_text(text))
}
