use hikari_cmath_sys::ExactMaths;
use std::collections::{BTreeMap, BTreeSet};

use hikari_ass::legacy::atoi;
use hikari_document::SubtitleDocument;
use hikari_override_tags::{
    Colour, TagKind, TagName, TokenKind, arguments, format_alpha, format_colour, format_fixed,
    parse_colour, parse_hex, parse_number, parse_transform, tokenize, tokenize_block,
};
use hikari_subtitle::{Record, SectionKind, SubtitleFormat};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resolution {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StyleValues {
    pub name: Vec<u8>,
    pub fontname: Vec<u8>,
    pub fontsize: Vec<u8>,
    pub primary: Colour,
    pub secondary: Colour,
    pub outline: Colour,
    pub back: Colour,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike_out: bool,
    pub scale_x: Vec<u8>,
    pub scale_y: Vec<u8>,
    pub spacing: Vec<u8>,
    pub angle: Vec<u8>,
    pub border_style: i32,
    pub outline_width: Vec<u8>,
    pub shadow: Vec<u8>,
    pub alignment: Vec<u8>,
    pub margin_left: Vec<u8>,
    pub margin_right: Vec<u8>,
    pub margin_vertical: Vec<u8>,
    pub encoding: Vec<u8>,
}

impl Default for StyleValues {
    fn default() -> Self {
        Self {
            name: b"Default".to_vec(),
            fontname: b"Arial".to_vec(),
            fontsize: b"20".to_vec(),
            primary: Colour {
                r: 255,
                g: 255,
                b: 255,
                a: 0,
            },
            secondary: Colour {
                r: 255,
                g: 0,
                b: 0,
                a: 0,
            },
            outline: Colour {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            back: Colour {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            bold: false,
            italic: false,
            underline: false,
            strike_out: false,
            scale_x: b"100".to_vec(),
            scale_y: b"100".to_vec(),
            spacing: b"0".to_vec(),
            angle: b"0".to_vec(),
            border_style: 1,
            outline_width: b"2".to_vec(),
            shadow: b"2".to_vec(),
            alignment: b"2".to_vec(),
            margin_left: b"10".to_vec(),
            margin_right: b"10".to_vec(),
            margin_vertical: b"10".to_vec(),
            encoding: b"1".to_vec(),
        }
    }
}

fn trim_field(bytes: &[u8]) -> &[u8] {
    let s = bytes
        .iter()
        .position(|&b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(bytes.len());
    let e = bytes
        .iter()
        .rposition(|&b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .map_or(s, |i| i + 1);
    &bytes[s..e.max(s)]
}

fn parse_bool_field(bytes: &[u8]) -> bool {
    std::str::from_utf8(trim_field(bytes))
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .is_some_and(|v| v != 0)
}

fn parse_i32_field(bytes: &[u8], default: i32) -> i32 {
    std::str::from_utf8(trim_field(bytes))
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(default)
}

fn parse_ass_colour(bytes: &[u8]) -> Colour {
    std::str::from_utf8(trim_field(bytes))
        .ok()
        .map(parse_colour)
        .unwrap_or(Colour {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        })
}

fn ssa_field_index(ass_index: usize) -> Option<usize> {
    match ass_index {
        0..=4 | 6..=8 => Some(ass_index),
        5 => Some(6),
        9..=14 => None,
        15..=21 => Some(ass_index - 6),
        _ => Some(17),
    }
}

fn numpad_alignment(ssa: Vec<u8>) -> Vec<u8> {
    match ssa.as_slice() {
        b"5" => b"7".to_vec(),
        b"6" => b"8".to_vec(),
        b"7" => b"9".to_vec(),
        b"9" => b"4".to_vec(),
        b"10" => b"5".to_vec(),
        b"11" => b"6".to_vec(),
        _ => ssa,
    }
}

pub fn decode_styles(doc: &SubtitleDocument) -> Vec<StyleValues> {
    let mut out = Vec::new();
    let mut ssa = false;
    for section in doc.parts().sections.iter() {
        ssa |= section.kind == SectionKind::SsaStyles;
        for record in section.records.iter() {
            let Record::Style(style) = record else {
                continue;
            };
            let field = |ass_index: usize| -> Option<&[u8]> {
                let index = if ssa {
                    ssa_field_index(ass_index)?
                } else {
                    ass_index
                };
                style.fields.get(index).map(Vec::as_slice)
            };
            let get = |i: usize, fallback: &[u8]| -> Vec<u8> {
                field(i)
                    .map(|v| trim_field(v).to_vec())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| fallback.to_vec())
            };
            let mut v = StyleValues {
                name: style.name.clone(),
                fontname: get(1, b"Arial"),
                fontsize: get(2, b"20"),
                primary: field(3)
                    .map(parse_ass_colour)
                    .unwrap_or(StyleValues::default().primary),
                secondary: field(4)
                    .map(parse_ass_colour)
                    .unwrap_or(StyleValues::default().secondary),
                outline: field(5)
                    .map(parse_ass_colour)
                    .unwrap_or(StyleValues::default().outline),
                back: field(6)
                    .map(parse_ass_colour)
                    .unwrap_or(StyleValues::default().back),
                bold: field(7).is_some_and(parse_bool_field),
                italic: field(8).is_some_and(parse_bool_field),
                underline: field(9).is_some_and(parse_bool_field),
                strike_out: field(10).is_some_and(parse_bool_field),
                scale_x: get(11, b"100"),
                scale_y: get(12, b"100"),
                spacing: get(13, b"0"),
                angle: get(14, b"0"),
                border_style: field(15).map_or(1, |b| parse_i32_field(b, 1)),
                outline_width: get(16, b"2"),
                shadow: get(17, b"2"),
                alignment: get(18, b"2"),
                margin_left: get(19, b"10"),
                margin_right: get(20, b"10"),
                margin_vertical: get(21, b"10"),
                encoding: get(22, b"1"),
            };
            if ssa {
                v.alignment = numpad_alignment(v.alignment);
            }
            if v.name.is_empty()
                && let Some(name) = field(0)
            {
                v.name = trim_field(name).to_vec();
            }
            out.push(v);
        }
    }
    out
}

pub fn written_script_resolution(doc: &SubtitleDocument) -> Resolution {
    let read = |key: &[u8]| doc.script_info(key).map_or(0, |value| atoi(value) as i32);
    Resolution {
        width: read(b"PlayResX"),
        height: read(b"PlayResY"),
    }
}

pub fn script_resolution(doc: &SubtitleDocument) -> Resolution {
    let written = written_script_resolution(doc);
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 384,
            height: 288,
        };
    }
    if x < 1 {
        x = if y == 1024 {
            1280
        } else {
            (i64::from(y) * 4 / 3).max(1) as i32
        };
    } else if y < 1 {
        y = if x == 1280 {
            1024
        } else {
            (i64::from(x) * 3 / 4).max(1) as i32
        };
    }
    Resolution {
        width: x,
        height: y,
    }
}

pub fn stamp_script_resolution(doc: &mut SubtitleDocument, resolution: Resolution) -> bool {
    let written = written_script_resolution(doc);
    if doc.parts().format != SubtitleFormat::Ass
        || resolution.width < 1
        || resolution.height < 1
        || (written.width >= 1 && written.height >= 1)
    {
        return false;
    }
    doc.set_script_info(b"PlayResX", resolution.width.to_string().into_bytes())
        && doc.set_script_info(b"PlayResY", resolution.height.to_string().into_bytes())
}

#[derive(Debug, Clone, Copy)]
pub struct BakeFrame {
    pub now: f64,
    pub duration: f64,
    pub play_res_x: i32,
    pub play_res_y: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct RetimeWindow {
    pub offset: f64,
    pub duration: f64,
    pub line_duration: f64,
}

#[derive(Debug, Clone)]
struct ParsedTag {
    name: String,
    value: String,
}

#[derive(Debug, Clone)]
enum BlockItem {
    Tag(ParsedTag),
    Raw(String),
}

#[derive(Debug, Clone)]
struct Piece {
    is_block: bool,
    text: String,
    items: Vec<BlockItem>,
    had_tags: bool,
    emptied: bool,
}

fn parse_block_items(inner: &str) -> Vec<BlockItem> {
    let mut items = Vec::new();
    for tok in tokenize_block(inner) {
        match tok.kind {
            TokenKind::RawComment | TokenKind::PlainText => {
                items.push(BlockItem::Raw(tok.span.as_str(inner).to_owned()));
            }
            TokenKind::Tag {
                name_span,
                value_span,
                ..
            } => {
                items.push(BlockItem::Tag(ParsedTag {
                    name: name_span.as_str(inner).to_owned(),
                    value: value_span.as_str(inner).to_owned(),
                }));
            }
            TokenKind::BlockOpen | TokenKind::BlockClose => {}
        }
    }
    items
}

fn parse_pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut current_block: Option<Vec<BlockItem>> = None;
    for tok in tokenize(text) {
        match tok.kind {
            TokenKind::PlainText => {
                pieces.push(Piece {
                    is_block: false,
                    text: tok.span.as_str(text).to_owned(),
                    items: Vec::new(),
                    had_tags: false,
                    emptied: false,
                });
            }
            TokenKind::BlockOpen => {
                current_block = Some(Vec::new());
            }
            TokenKind::BlockClose => {
                if let Some(items) = current_block.take() {
                    let had_tags = items.iter().any(|i| matches!(i, BlockItem::Tag(_)));
                    pieces.push(Piece {
                        is_block: true,
                        text: String::new(),
                        items,
                        had_tags,
                        emptied: false,
                    });
                }
            }
            TokenKind::RawComment => {
                if let Some(items) = current_block.as_mut() {
                    items.push(BlockItem::Raw(tok.span.as_str(text).to_owned()));
                }
            }
            TokenKind::Tag {
                name_span,
                value_span,
                ..
            } => {
                if let Some(items) = current_block.as_mut() {
                    items.push(BlockItem::Tag(ParsedTag {
                        name: name_span.as_str(text).to_owned(),
                        value: value_span.as_str(text).to_owned(),
                    }));
                }
            }
        }
    }
    pieces
}

fn serialize_items(items: &[BlockItem]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            BlockItem::Tag(t) => {
                out.push('\\');
                out.push_str(&t.name);
                out.push_str(&t.value);
            }
            BlockItem::Raw(raw) => out.push_str(raw),
        }
    }
    out
}

fn serialize_pieces(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for p in pieces {
        if !p.is_block {
            out.push_str(&p.text);
            continue;
        }
        if p.emptied {
            continue;
        }
        let has_tags = p.items.iter().any(|i| matches!(i, BlockItem::Tag(_)));
        let has_comment = p
            .items
            .iter()
            .any(|i| matches!(i, BlockItem::Raw(raw) if !raw.is_empty()));
        if p.had_tags && !has_tags && !has_comment {
            continue;
        }
        out.push('{');
        out.push_str(&serialize_items(&p.items));
        out.push('}');
    }
    out
}

fn canonical_tag_name(name: &str) -> &str {
    match name {
        "c" => "1c",
        "fr" => "frz",
        other => other,
    }
}

fn tag_kind(name: &str) -> TagKind {
    match canonical_tag_name(name) {
        "1c" | "2c" | "3c" | "4c" => TagKind::Colour,
        "alpha" | "1a" | "2a" | "3a" | "4a" => TagKind::Alpha,
        "clip" | "iclip" => TagKind::Rect,
        "fs" | "fsp" | "fscx" | "fscy" | "frz" | "frx" | "fry" | "fax" | "fay" | "blur" | "be"
        | "bord" | "xbord" | "ybord" | "shad" | "xshad" | "yshad" => TagKind::Number,
        _ => TagName::Unknown.kind(),
    }
}

fn parse_tag_value(kind: TagKind, value: &str) -> Option<Vec<f64>> {
    match kind {
        TagKind::Number => parse_number(value).map(|v| vec![v]),
        TagKind::Colour => {
            if value.contains('&') {
                let c = parse_colour(value);
                Some(vec![f64::from(c.r), f64::from(c.g), f64::from(c.b)])
            } else {
                None
            }
        }
        TagKind::Alpha => parse_hex(value).map(|v| vec![f64::from(v & 0xFF)]),
        TagKind::Rect => {
            let args: Vec<&str> = arguments(value).map(|s| s.as_str(value)).collect();
            if args.len() != 4 {
                return None;
            }
            let nums: Option<Vec<f64>> = args.iter().map(|a| parse_number(a)).collect();
            nums
        }
        _ => None,
    }
}

fn format_tag_value(kind: TagKind, values: &[f64]) -> String {
    match kind {
        TagKind::Number => format_fixed(values.first().copied().unwrap_or(0.0), 3),
        TagKind::Colour => {
            let clamp_u8 = |v: f64| v.round().clamp(0.0, 255.0) as u8;
            format_colour(
                clamp_u8(values.first().copied().unwrap_or(0.0)),
                clamp_u8(values.get(1).copied().unwrap_or(0.0)),
                clamp_u8(values.get(2).copied().unwrap_or(0.0)),
            )
        }
        TagKind::Alpha => {
            let a = values
                .first()
                .copied()
                .unwrap_or(0.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            format_alpha(a)
        }
        TagKind::Rect => {
            let parts: Vec<String> = values
                .iter()
                .map(|&v| (v.round() as i64).to_string())
                .collect();
            format!("({})", parts.join(","))
        }
        _ => String::new(),
    }
}

fn num_bytes(bytes: &[u8]) -> f64 {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(parse_number)
        .unwrap_or(0.0)
}

fn style_state(s: &StyleValues) -> BTreeMap<String, Vec<f64>> {
    let mut st = BTreeMap::new();
    st.insert("fs".to_owned(), vec![num_bytes(&s.fontsize)]);
    st.insert("fsp".to_owned(), vec![num_bytes(&s.spacing)]);
    st.insert("fscx".to_owned(), vec![num_bytes(&s.scale_x)]);
    st.insert("fscy".to_owned(), vec![num_bytes(&s.scale_y)]);
    st.insert("frz".to_owned(), vec![num_bytes(&s.angle)]);
    for z in ["frx", "fry", "fax", "fay", "blur", "be"] {
        st.insert(z.to_owned(), vec![0.0]);
    }
    let ow = num_bytes(&s.outline_width);
    for o in ["bord", "xbord", "ybord"] {
        st.insert(o.to_owned(), vec![ow]);
    }
    let sh = num_bytes(&s.shadow);
    for s_key in ["shad", "xshad", "yshad"] {
        st.insert(s_key.to_owned(), vec![sh]);
    }
    let colours = [s.primary, s.secondary, s.outline, s.back];
    for (n, c) in colours.iter().enumerate() {
        let d = (b'1' + n as u8) as char;
        st.insert(
            format!("{d}c"),
            vec![f64::from(c.r), f64::from(c.g), f64::from(c.b)],
        );
        st.insert(format!("{d}a"), vec![f64::from(c.a)]);
    }
    st.insert("alpha".to_owned(), vec![f64::from(s.primary.a)]);
    st
}

fn style_named<'a>(
    name: &str,
    fallback: &'a StyleValues,
    styles: &'a [StyleValues],
) -> &'a StyleValues {
    if name.is_empty() {
        return fallback;
    }
    styles
        .iter()
        .find(|s| s.name.as_slice() == name.as_bytes())
        .unwrap_or(fallback)
}

fn apply_tag_to_state(
    state: &mut BTreeMap<String, Vec<f64>>,
    tag: &ParsedTag,
    style: &StyleValues,
    styles: &[StyleValues],
) {
    if tag.name == "r" {
        *state = style_state(style_named(&tag.value, style, styles));
        return;
    }
    let canon = canonical_tag_name(&tag.name);
    let kind = tag_kind(canon);
    let Some(val) = parse_tag_value(kind, &tag.value) else {
        return;
    };
    state.insert(canon.to_owned(), val.clone());
    if canon == "alpha" {
        for n in ["1a", "2a", "3a", "4a"] {
            state.insert(n.to_owned(), val.clone());
        }
    }
}

fn set_tag_in_block(block: &mut Piece, tag: ParsedTag) {
    let canon = canonical_tag_name(&tag.name).to_owned();
    for item in block.items.iter_mut().rev() {
        if let BlockItem::Tag(existing) = item {
            if existing.name == "r" {
                break;
            }
            if canonical_tag_name(&existing.name) == canon {
                existing.value = tag.value;
                return;
            }
        }
    }
    block.items.push(BlockItem::Tag(tag));
}

fn anim_progress(now: f64, t1: f64, t2: f64, accel: f64) -> f64 {
    if now < t1 {
        0.0
    } else if now >= t2 {
        1.0
    } else {
        ((now - t1) / (t2 - t1)).exact_powf(accel)
    }
}

fn animates(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| {
        p.items.iter().any(|i| {
            matches!(
                i,
                BlockItem::Tag(t) if matches!(t.name.as_str(), "t" | "fad" | "fade" | "move")
            )
        })
    })
}

fn bake_move(pieces: &mut [Piece], frame: &BakeFrame) {
    let mut found: Option<(usize, usize)> = None;
    'outer: for (pi, p) in pieces.iter().enumerate() {
        for (ii, item) in p.items.iter().enumerate() {
            if let BlockItem::Tag(t) = item
                && t.name == "move"
            {
                found = Some((pi, ii));
                break 'outer;
            }
        }
    }
    let Some((pi, ii)) = found else {
        return;
    };
    let val = match &pieces[pi].items[ii] {
        BlockItem::Tag(t) => t.value.clone(),
        BlockItem::Raw(_) => return,
    };
    let args: Vec<&str> = arguments(&val).map(|s| s.as_str(&val)).collect();
    if args.len() < 4 {
        return;
    }
    let x1 = parse_number(args[0]).unwrap_or(0.0);
    let y1 = parse_number(args[1]).unwrap_or(0.0);
    let x2 = parse_number(args[2]).unwrap_or(0.0);
    let y2 = parse_number(args[3]).unwrap_or(0.0);
    if x1 == x2 && y1 == y2 {
        return;
    }
    let mut t1 = if args.len() >= 6 {
        parse_number(args[4]).unwrap_or(0.0)
    } else {
        0.0
    };
    let mut t2 = if args.len() >= 6 {
        parse_number(args[5]).unwrap_or(0.0)
    } else {
        0.0
    };
    if t1 > t2 {
        std::mem::swap(&mut t1, &mut t2);
    }
    if t1 <= 0.0 && t2 <= 0.0 {
        t1 = 0.0;
        t2 = frame.duration;
    }
    let k = if frame.now <= t1 {
        0.0
    } else if frame.now >= t2 {
        1.0
    } else {
        (frame.now - t1) / (t2 - t1)
    };
    let pos = ParsedTag {
        name: "pos".to_owned(),
        value: format!(
            "({},{})",
            format_fixed(x1 + (x2 - x1) * k, 3),
            format_fixed(y1 + (y2 - y1) * k, 3)
        ),
    };
    pieces[pi].items[ii] = BlockItem::Tag(pos);
    for p in pieces.iter_mut() {
        p.items
            .retain(|i| !matches!(i, BlockItem::Tag(t) if t.name == "move"));
    }
}

fn bake_transforms(
    pieces: &mut [Piece],
    style: &StyleValues,
    styles: &[StyleValues],
    frame: &BakeFrame,
) {
    let mut state = style_state(style);
    for block in pieces.iter_mut() {
        if !block.is_block {
            continue;
        }
        let mut transforms = Vec::new();
        for item in &block.items {
            if let BlockItem::Tag(t) = item {
                if t.name == "t" {
                    transforms.push(t.clone());
                } else {
                    apply_tag_to_state(&mut state, t, style, styles);
                }
            }
        }
        if transforms.is_empty() {
            continue;
        }
        block
            .items
            .retain(|i| !matches!(i, BlockItem::Tag(t) if t.name == "t"));
        let mut current: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for t in transforms {
            let Some(parts) = parse_transform(&t.value) else {
                continue;
            };
            let head = parts.head.as_str(&t.value);
            let head_wrapped = format!("{head})");
            let numbers: Vec<f64> = arguments(&head_wrapped)
                .map(|s| s.as_str(&head_wrapped).trim())
                .filter(|s| !s.is_empty())
                .filter_map(parse_number)
                .collect();
            let (mut t1, mut t2, mut accel) = (0.0, 0.0, 1.0);
            if numbers.len() == 1 {
                accel = numbers[0];
            } else if numbers.len() >= 2 {
                t1 = numbers[0];
                t2 = numbers[1];
                if numbers.len() >= 3 {
                    accel = numbers[2];
                }
            }
            if t2 == 0.0 {
                t2 = frame.duration;
            }
            let k = anim_progress(frame.now, t1, t2, accel);
            for inner in parse_block_items(parts.tags.as_str(&t.value)) {
                let BlockItem::Tag(inner_tag) = inner else {
                    continue;
                };
                let canon = canonical_tag_name(&inner_tag.name).to_owned();
                let kind = tag_kind(&canon);
                let Some(target) = parse_tag_value(kind, &inner_tag.value) else {
                    if k >= 1.0 {
                        set_tag_in_block(block, inner_tag);
                    }
                    continue;
                };
                let from = current
                    .get(&canon)
                    .or_else(|| state.get(&canon))
                    .cloned()
                    .unwrap_or_else(|| {
                        vec![
                            0.0,
                            0.0,
                            f64::from(frame.play_res_x),
                            f64::from(frame.play_res_y),
                        ]
                    });
                let mut reached = target.clone();
                for c in 0..reached.len().min(from.len()) {
                    reached[c] = from[c] + (target[c] - from[c]) * k;
                }
                set_tag_in_block(
                    block,
                    ParsedTag {
                        name: inner_tag.name,
                        value: format_tag_value(kind, &reached),
                    },
                );
                current.insert(canon, reached);
            }
        }
        for (name, reached) in current {
            state.insert(name, reached);
        }
        if block.items.is_empty() {
            block.emptied = true;
        }
    }
}

fn fade_level(fade: &ParsedTag, frame: &BakeFrame) -> f64 {
    let args: Vec<&str> = arguments(&fade.value)
        .map(|s| s.as_str(&fade.value))
        .collect();
    let (a1, a2, a3, mut t1, t2, mut t3, mut t4) = if fade.name == "fad" {
        if args.len() < 2 {
            return 0.0;
        }
        (
            255.0,
            0.0,
            255.0,
            -1.0,
            parse_number(args[0]).unwrap_or(0.0),
            parse_number(args[1]).unwrap_or(0.0),
            -1.0,
        )
    } else {
        if args.len() < 7 {
            return 0.0;
        }
        (
            parse_number(args[0]).unwrap_or(0.0),
            parse_number(args[1]).unwrap_or(0.0),
            parse_number(args[2]).unwrap_or(0.0),
            parse_number(args[3]).unwrap_or(0.0),
            parse_number(args[4]).unwrap_or(0.0),
            parse_number(args[5]).unwrap_or(0.0),
            parse_number(args[6]).unwrap_or(0.0),
        )
    };
    if t1 == -1.0 && t4 == -1.0 {
        t1 = 0.0;
        t4 = frame.duration;
        t3 = t4 - t3;
    }
    let now = frame.now;
    if now < t1 {
        a1
    } else if now < t2 {
        a1 * (1.0 - (now - t1) / (t2 - t1)) + a2 * ((now - t1) / (t2 - t1))
    } else if now < t3 {
        a2
    } else if now < t4 {
        a2 * (1.0 - (now - t3) / (t4 - t3)) + a3 * ((now - t3) / (t4 - t3))
    } else {
        a3
    }
}

fn style_alphas(style: &StyleValues, faded: impl Fn(f64) -> f64) -> Vec<BlockItem> {
    let alphas = [
        style.primary.a,
        style.secondary.a,
        style.outline.a,
        style.back.a,
    ];
    let item = |name: String, a: u8| {
        BlockItem::Tag(ParsedTag {
            name,
            value: format_tag_value(TagKind::Alpha, &[faded(f64::from(a))]),
        })
    };
    if alphas.iter().all(|&a| a == alphas[0]) {
        return vec![item("alpha".to_owned(), alphas[0])];
    }
    (1..)
        .zip(alphas)
        .map(|(n, a)| item(format!("{n}a"), a))
        .collect()
}

fn bake_fade(
    pieces: &mut Vec<Piece>,
    style: &StyleValues,
    styles: &[StyleValues],
    frame: &BakeFrame,
) {
    let mut fade: Option<ParsedTag> = None;
    for wanted in ["fad", "fade"] {
        if fade.is_some() {
            break;
        }
        for p in pieces.iter() {
            for item in &p.items {
                if let BlockItem::Tag(t) = item
                    && t.name == wanted
                {
                    fade = Some(t.clone());
                    break;
                }
            }
            if fade.is_some() {
                break;
            }
        }
    }
    let Some(fade) = fade else {
        return;
    };
    for p in pieces.iter_mut() {
        let had = !p.items.is_empty();
        p.items
            .retain(|i| !matches!(i, BlockItem::Tag(t) if t.name == "fad" || t.name == "fade"));
        if had && p.items.is_empty() {
            p.emptied = true;
        }
    }
    let level = fade_level(&fade, frame);
    if level <= 0.0 {
        return;
    }
    let faded = |a: f64| (a - (a * level - 127.0) / 255.0 + level).clamp(0.0, 255.0);
    for p in pieces.iter_mut() {
        for mut item in std::mem::take(&mut p.items) {
            let mut reset_alphas = Vec::new();
            if let BlockItem::Tag(t) = &mut item {
                if t.name == "r" {
                    reset_alphas = style_alphas(style_named(&t.value, style, styles), faded);
                } else if tag_kind(&t.name) == TagKind::Alpha {
                    let cur = f64::from(parse_hex(&t.value).unwrap_or(0) & 0xFF);
                    t.value = format_tag_value(TagKind::Alpha, &[faded(cur)]);
                }
            }
            p.items.push(item);
            p.items.append(&mut reset_alphas);
        }
    }
    if pieces.first().is_none_or(|p| !p.is_block) {
        pieces.insert(
            0,
            Piece {
                is_block: true,
                text: String::new(),
                items: Vec::new(),
                had_tags: false,
                emptied: false,
            },
        );
    }
    pieces[0].items.splice(0..0, style_alphas(style, faded));
    pieces[0].emptied = false;
}

pub fn bake_animations(
    text: &[u8],
    style: &StyleValues,
    styles: &[StyleValues],
    frame: BakeFrame,
) -> Vec<u8> {
    let Ok(s) = std::str::from_utf8(text) else {
        return text.to_vec();
    };
    let mut pieces = parse_pieces(s);
    if !animates(&pieces) {
        return text.to_vec();
    }
    bake_move(&mut pieces, &frame);
    bake_transforms(&mut pieces, style, styles, &frame);
    bake_fade(&mut pieces, style, styles, &frame);
    serialize_pieces(&pieces).into_bytes()
}

fn whole_str(v: f64) -> String {
    (v.round() as i64).to_string()
}

fn retime_move(tag: &ParsedTag, w: &RetimeWindow) -> Vec<BlockItem> {
    let args: Vec<&str> = arguments(&tag.value)
        .map(|s| s.as_str(&tag.value))
        .collect();
    if args.len() < 4 {
        return vec![BlockItem::Tag(tag.clone())];
    }
    let mut t1 = if args.len() >= 6 {
        parse_number(args[4]).unwrap_or(0.0)
    } else {
        0.0
    };
    let mut t2 = if args.len() >= 6 {
        parse_number(args[5]).unwrap_or(0.0)
    } else {
        0.0
    };
    if t1 > t2 {
        std::mem::swap(&mut t1, &mut t2);
    }
    if t1 <= 0.0 && t2 <= 0.0 {
        t1 = 0.0;
        t2 = w.line_duration;
    }
    t1 -= w.offset;
    t2 -= w.offset;
    if t2 <= 0.0 {
        return vec![BlockItem::Tag(ParsedTag {
            name: "pos".to_owned(),
            value: format!("({},{})", args[2], args[3]),
        })];
    }
    if t1 >= w.duration {
        return vec![BlockItem::Tag(ParsedTag {
            name: "pos".to_owned(),
            value: format!("({},{})", args[0], args[1]),
        })];
    }
    vec![BlockItem::Tag(ParsedTag {
        name: "move".to_owned(),
        value: format!(
            "({},{},{},{},{},{})",
            args[0],
            args[1],
            args[2],
            args[3],
            whole_str(t1),
            whole_str(t2)
        ),
    })]
}

fn retime_transform(tag: &ParsedTag, w: &RetimeWindow) -> Vec<BlockItem> {
    let Some(parts) = parse_transform(&tag.value) else {
        return vec![BlockItem::Tag(tag.clone())];
    };
    let head = parts.head.as_str(&tag.value);
    let head_wrapped = format!("{head})");
    let raw_nums: Vec<String> = arguments(&head_wrapped)
        .map(|s| s.as_str(&head_wrapped).trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let (mut t1, mut t2) = (0.0, 0.0);
    let mut accel: Option<String> = None;
    if raw_nums.len() == 1 {
        accel = Some(raw_nums[0].clone());
    } else if raw_nums.len() >= 2 {
        t1 = parse_number(&raw_nums[0]).unwrap_or(0.0);
        t2 = parse_number(&raw_nums[1]).unwrap_or(0.0);
        if raw_nums.len() >= 3 {
            accel = Some(raw_nums[2].clone());
        }
    }
    if t2 == 0.0 {
        t2 = w.line_duration;
    }
    t1 -= w.offset;
    t2 -= w.offset;
    let inner_tags = parts.tags.as_str(&tag.value);
    if t2 <= 0.0 {
        return parse_block_items(inner_tags)
            .into_iter()
            .filter(|i| matches!(i, BlockItem::Tag(_)))
            .collect();
    }
    if t1 >= w.duration {
        return Vec::new();
    }
    let mut out_parts = vec![whole_str(t1), whole_str(t2)];
    if let Some(a) = accel {
        out_parts.push(a);
    }
    out_parts.push(inner_tags.to_owned());
    vec![BlockItem::Tag(ParsedTag {
        name: "t".to_owned(),
        value: format!("({})", out_parts.join(",")),
    })]
}

fn retime_fade(tag: &ParsedTag, w: &RetimeWindow) -> Vec<BlockItem> {
    let args: Vec<&str> = arguments(&tag.value)
        .map(|s| s.as_str(&tag.value))
        .collect();
    let (alphas, mut t) = if tag.name == "fad" {
        if args.len() < 2 {
            return vec![BlockItem::Tag(tag.clone())];
        }
        (
            ["255", "0", "255"],
            [
                0.0,
                parse_number(args[0]).unwrap_or(0.0),
                w.line_duration - parse_number(args[1]).unwrap_or(0.0),
                w.line_duration,
            ],
        )
    } else {
        if args.len() < 7 {
            return vec![BlockItem::Tag(tag.clone())];
        }
        (
            [args[0], args[1], args[2]],
            [
                parse_number(args[3]).unwrap_or(0.0),
                parse_number(args[4]).unwrap_or(0.0),
                parse_number(args[5]).unwrap_or(0.0),
                parse_number(args[6]).unwrap_or(0.0),
            ],
        )
    };
    for v in &mut t {
        *v -= w.offset;
    }
    if t[1] <= 0.0 && t[2] >= w.duration && parse_number(alphas[1]).unwrap_or(0.0) == 0.0 {
        return Vec::new();
    }
    vec![BlockItem::Tag(ParsedTag {
        name: "fade".to_owned(),
        value: format!(
            "({},{},{},{},{},{},{})",
            alphas[0],
            alphas[1],
            alphas[2],
            whole_str(t[0]),
            whole_str(t[1]),
            whole_str(t[2]),
            whole_str(t[3])
        ),
    })]
}

pub fn retime_animations(text: &[u8], window: RetimeWindow) -> Vec<u8> {
    let Ok(s) = std::str::from_utf8(text) else {
        return text.to_vec();
    };
    let mut pieces = parse_pieces(s);
    if !animates(&pieces) {
        return text.to_vec();
    }
    for p in &mut pieces {
        if !p.is_block {
            continue;
        }
        let had = !p.items.is_empty();
        let mut items = Vec::new();
        for item in std::mem::take(&mut p.items) {
            match item {
                BlockItem::Raw(raw) => items.push(BlockItem::Raw(raw)),
                BlockItem::Tag(t) => match t.name.as_str() {
                    "move" => items.extend(retime_move(&t, &window)),
                    "t" => items.extend(retime_transform(&t, &window)),
                    "fad" | "fade" => items.extend(retime_fade(&t, &window)),
                    _ => items.push(BlockItem::Tag(t)),
                },
            }
        }
        if had && items.is_empty() {
            p.emptied = true;
        }
        p.items = items;
    }
    serialize_pieces(&pieces).into_bytes()
}

pub fn merge_blocks(text: &[u8]) -> Vec<u8> {
    let Ok(s) = std::str::from_utf8(text) else {
        return text.to_vec();
    };
    let mut out = s.to_owned();
    loop {
        let bytes = out.as_bytes();
        let mut merged_at: Option<usize> = None;
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'{'
                && i + 1 < bytes.len()
                && bytes[i + 1] == b'\\'
                && let Some(rel) = memchr::memchr(b'}', &bytes[i + 2..])
            {
                let close = i + 2 + rel;
                if close + 2 < bytes.len()
                    && bytes[close + 1] == b'{'
                    && bytes[close + 2] == b'\\'
                    && memchr::memchr(b'}', &bytes[close + 3..]).is_some()
                {
                    merged_at = Some(close);
                    break;
                }
                i = close + 1;
                continue;
            }
            i += 1;
        }
        if let Some(close) = merged_at {
            out.replace_range(close..close + 2, "");
        } else {
            break;
        }
    }
    out.into_bytes()
}

fn line_wide_key(name: &str) -> Option<&'static str> {
    match name {
        "pos" | "move" => Some("pos"),
        "org" => Some("org"),
        "an" | "a" => Some("an"),
        "fad" | "fade" => Some("fad"),
        _ => None,
    }
}

fn is_last_wins(name: &str) -> bool {
    matches!(
        name,
        "c" | "1c"
            | "2c"
            | "3c"
            | "4c"
            | "alpha"
            | "1a"
            | "2a"
            | "3a"
            | "4a"
            | "bord"
            | "xbord"
            | "ybord"
            | "shad"
            | "xshad"
            | "yshad"
            | "blur"
            | "be"
            | "fn"
            | "fs"
            | "fe"
            | "fscx"
            | "fscy"
            | "fsp"
            | "frz"
            | "fr"
            | "frx"
            | "fry"
            | "fax"
            | "fay"
            | "b"
            | "i"
            | "u"
            | "s"
    )
}

pub fn drop_redundant(text: &[u8]) -> Vec<u8> {
    let Ok(s) = std::str::from_utf8(text) else {
        return text.to_vec();
    };
    let mut pieces = parse_pieces(s);
    let mut seen_line_wide: BTreeSet<&'static str> = BTreeSet::new();
    for p in &mut pieces {
        if !p.is_block {
            continue;
        }
        let mut drop_flags = vec![false; p.items.len()];
        let mut pending: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, item) in p.items.iter().enumerate() {
            let BlockItem::Tag(tag) = item else {
                continue;
            };
            if tag.name == "r" {
                pending.clear();
                continue;
            }
            if let Some(key) = line_wide_key(&tag.name) {
                if !seen_line_wide.insert(key) {
                    drop_flags[i] = true;
                }
                continue;
            }
            if !is_last_wins(&tag.name) {
                continue;
            }
            let canon = canonical_tag_name(&tag.name).to_owned();
            let relative =
                tag.name == "fs" && (tag.value.starts_with('+') || tag.value.starts_with('-'));
            let earlier = pending.entry(canon).or_default();
            if !relative {
                for &idx in earlier.iter() {
                    drop_flags[idx] = true;
                }
                earlier.clear();
            }
            earlier.push(i);
        }
        let mut kept = Vec::with_capacity(p.items.len());
        for (i, item) in p.items.drain(..).enumerate() {
            if !drop_flags[i] {
                kept.push(item);
            }
        }
        p.items = kept;
    }
    serialize_pieces(&pieces).into_bytes()
}
