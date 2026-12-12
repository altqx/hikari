use crate::format::parse_c_double;
use crate::style::decode_colour;

pub type Values = Vec<f64>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub tag: Option<Tag>,
    pub raw: Vec<u8>,
}

impl Item {
    pub fn from_tag(tag: Tag) -> Self {
        Self {
            tag: Some(tag),
            raw: Vec::new(),
        }
    }

    pub fn from_raw(raw: Vec<u8>) -> Self {
        Self { tag: None, raw }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub block: bool,
    pub emptied: bool,
    pub text: Vec<u8>,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Number,
    Colour,
    Alpha,
    Rect,
    Other,
}

const KNOWN_NAMES: [&[u8]; 51] = [
    b"iclip", b"alpha", b"xbord", b"ybord", b"xshad", b"yshad", b"clip", b"bord", b"shad", b"blur",
    b"fscx", b"fscy", b"fade", b"move", b"fsp", b"frx", b"fry", b"frz", b"fax", b"fay", b"fad",
    b"pos", b"org", b"pbo", b"fs", b"fr", b"fn", b"fe", b"an", b"be", b"kf", b"ko", b"1c", b"2c",
    b"3c", b"4c", b"1a", b"2a", b"3a", b"4a", b"b", b"i", b"u", b"s", b"a", b"q", b"p", b"r", b"t",
    b"k", b"c",
];

pub fn number(v: &[u8]) -> f64 {
    let s = String::from_utf8_lossy(v);
    parse_c_double(&s).unwrap_or(0.0)
}

pub fn parse_tags(content: &[u8]) -> Vec<Item> {
    let mut items = Vec::new();
    let mut i = 0usize;
    let first = content.iter().position(|&b| b == b'\\');
    if first != Some(0) {
        let end = first.unwrap_or(content.len());
        items.push(Item::from_raw(content[..end].to_vec()));
        let Some(pos) = first else {
            return items;
        };
        i = pos;
    }
    while i < content.len() {
        let rest = &content[i + 1..];
        let mut name: &[u8] = &[];
        for &known in &KNOWN_NAMES {
            if rest.starts_with(known) {
                name = known;
                break;
            }
        }
        if name.is_empty() {
            let mut n = 0usize;
            while n < rest.len()
                && rest[n] != b'\\'
                && rest[n] != b'('
                && rest[n].is_ascii_alphabetic()
            {
                n += 1;
            }
            name = &rest[..n];
        }
        let val_start = i + 1 + name.len();
        let mut end = val_start;
        let mut depth = 0i32;
        while end < content.len() {
            match content[end] {
                b'(' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                b'\\' if depth == 0 => break,
                _ => {}
            }
            end += 1;
        }
        items.push(Item::from_tag(Tag {
            name: name.to_vec(),
            value: content[val_start..end].to_vec(),
        }));
        i = end;
    }
    items
}

pub fn parse(text: &[u8]) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut i = 0usize;
    while i < text.len() {
        let open = text[i..].iter().position(|&b| b == b'{').map(|p| i + p);
        let close = open.and_then(|o| text[o..].iter().position(|&b| b == b'}').map(|p| o + p));
        let (Some(open), Some(close)) = (open, close) else {
            pieces.push(Piece {
                block: false,
                emptied: false,
                text: text[i..].to_vec(),
                items: Vec::new(),
            });
            break;
        };
        if open > i {
            pieces.push(Piece {
                block: false,
                emptied: false,
                text: text[i..open].to_vec(),
                items: Vec::new(),
            });
        }
        pieces.push(Piece {
            block: true,
            emptied: false,
            text: Vec::new(),
            items: parse_tags(&text[open + 1..close]),
        });
        i = close + 1;
    }
    pieces
}

pub fn serialize(pieces: &[Piece]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in pieces {
        if !p.block {
            out.extend_from_slice(&p.text);
            continue;
        }
        if p.emptied && p.items.is_empty() {
            continue;
        }
        out.push(b'{');
        for item in &p.items {
            if let Some(tag) = &item.tag {
                out.push(b'\\');
                out.extend_from_slice(&tag.name);
                out.extend_from_slice(&tag.value);
            } else {
                out.extend_from_slice(&item.raw);
            }
        }
        out.push(b'}');
    }
    out
}

pub fn canonical(name: &[u8]) -> &[u8] {
    match name {
        b"c" => b"1c",
        b"fr" => b"frz",
        other => other,
    }
}

pub fn kind_of(canonical_name: &[u8]) -> Kind {
    match canonical_name {
        b"fs" | b"fsp" | b"fscx" | b"fscy" | b"frx" | b"fry" | b"frz" | b"fax" | b"fay"
        | b"bord" | b"xbord" | b"ybord" | b"shad" | b"xshad" | b"yshad" | b"blur" | b"be" => {
            Kind::Number
        }
        [b'1'..=b'4', b'c'] => Kind::Colour,
        [b'1'..=b'4', b'a'] | b"alpha" => Kind::Alpha,
        b"clip" | b"iclip" => Kind::Rect,
        _ => Kind::Other,
    }
}

pub fn arguments(value: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Some(open) = value.iter().position(|&b| b == b'(') else {
        return out;
    };
    let close = value.iter().rposition(|&b| b == b')');
    let inside = match close {
        Some(c) if c > open => &value[open + 1..c],
        _ => &value[open + 1..],
    };
    let mut p = 0usize;
    loop {
        if let Some(rel) = inside[p..].iter().position(|&b| b == b',') {
            out.push(inside[p..p + rel].to_vec());
            p += rel + 1;
        } else {
            out.push(inside[p..].to_vec());
            break;
        }
    }
    out
}

pub fn hex_value(value: &[u8]) -> i32 {
    let mut s = String::new();
    for &c in value {
        if c.is_ascii_hexdigit() {
            s.push(c as char);
        }
    }
    if s.is_empty() {
        return 0;
    }
    i64::from_str_radix(&s, 16)
        .map(|v| v as i32)
        .unwrap_or(i32::MAX)
}

pub fn parse_value(kind: Kind, value: &[u8]) -> Option<Values> {
    match kind {
        Kind::Number => Some(vec![number(value)]),
        Kind::Colour => {
            let c = decode_colour(value);
            Some(vec![c.r as f64, c.g as f64, c.b as f64])
        }
        Kind::Alpha => Some(vec![f64::from(hex_value(value) & 0xFF)]),
        Kind::Rect => {
            let args = arguments(value);
            if args.len() != 4 {
                return None;
            }
            Some(args.iter().map(|a| number(a)).collect())
        }
        Kind::Other => None,
    }
}

pub fn fixed(v: f64) -> String {
    let mut s = format!("{v:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".to_owned() } else { s }
}

pub fn channel(v: f64) -> i32 {
    (v.round() as i64).clamp(0, 255) as i32
}

pub fn format_values(kind: Kind, v: &[f64]) -> Vec<u8> {
    match kind {
        Kind::Colour => format!(
            "&H{:02X}{:02X}{:02X}&",
            channel(v[2]),
            channel(v[1]),
            channel(v[0])
        )
        .into_bytes(),
        Kind::Alpha => format!("&H{:02X}&", channel(v[0])).into_bytes(),
        Kind::Rect => {
            let mut s = String::from("(");
            for (i, &val) in v.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&(val.round() as i64).to_string());
            }
            s.push(')');
            s.into_bytes()
        }
        Kind::Number | Kind::Other => fixed(v[0]).into_bytes(),
    }
}
