use std::collections::{BTreeMap, BTreeSet};

use crate::style_values::{StyleValues, style_tag_value};
use crate::text_projection::{display_offset, project, raw_offset, to_utf8, to_utf16};

/// Normalized override property -> value map (`"i"` -> `"1"`, `"1c"` -> `"0000FF"`).
pub type TagState = BTreeMap<Vec<u16>, Vec<u16>>;

/// Extradata key storing a line's saved run order in the document.
pub const RUN_ORDER_KEY: &str = "_hikari_tm_order";

/// Upper bound on input UTF-16 code units processed by tag transfer.
pub const MAX_TAG_TRANSFER_UNITS: usize = 16_384;

/// Upper bound on override tags processed by tag transfer.
pub const MAX_TAG_TRANSFER_TAGS: usize = 1024;

/// Upper bound on document styles scanned by tag transfer.
pub const MAX_TAG_TRANSFER_STYLES: usize = 4096;

const MAX_TAG_TRANSFER_WORK: usize = 1 << 20;
const MAX_TRANSFORM_OPENING: usize = 1024;

/// Original tag spelling and position that sets or restores one override property.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagSetter {
    pub order: usize,
    pub tag: Vec<u16>,
    pub written: bool,
}

impl TagSetter {
    fn written(order: usize, tag: Vec<u16>) -> Self {
        Self {
            order,
            tag,
            written: true,
        }
    }

    fn implicit(order: usize, tag: Vec<u16>) -> Self {
        Self {
            order,
            tag,
            written: false,
        }
    }
}

/// One inline formatting stretch in the original line that differs from the line's base state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagRun {
    pub number: i32,
    pub text: Vec<u16>,
    pub display_start: usize,
    pub display_end: usize,
    pub raw_start: usize,
    pub raw_end: usize,
    pub differs: TagState,
    pub opens: BTreeMap<Vec<u16>, TagSetter>,
    pub closes: BTreeMap<Vec<u16>, TagSetter>,
}

/// Extracted carried leading/trailing blocks and transferable inline runs of an original line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginalTags {
    pub leading: Vec<u16>,
    pub trailing: Vec<u16>,
    pub leading_spaces: usize,
    pub trailing_spaces: usize,
    pub runs: Vec<TagRun>,
    pub defaults: TagState,
    pub base: TagState,
    pub named: BTreeMap<Vec<u16>, TagState>,
    pub karaoke: bool,
    pub drawing: bool,
    pub malformed: bool,
}

/// Placement of a numbered [`TagRun`] over UTF-16 `[start, end)` in a translation draft's body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunPlacement {
    pub start: usize,
    pub end: usize,
    pub run: i32,
}

/// Editable translation body plus placed runs from the original line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationDraft {
    pub body: Vec<u16>,
    pub placements: Vec<RunPlacement>,
    pub carried: bool,
}

impl Default for TranslationDraft {
    fn default() -> Self {
        Self {
            body: Vec::new(),
            placements: Vec::new(),
            carried: true,
        }
    }
}

#[derive(Clone, Debug)]
struct Tag {
    order: usize,
    name: Vec<u16>,
    args: Vec<u16>,
    text: Vec<u16>,
}

#[derive(Clone, Debug)]
struct Piece {
    block: bool,
    raw_start: usize,
    raw_end: usize,
    tags: Vec<Tag>,
}

struct Tokens {
    pieces: Vec<Piece>,
    malformed: bool,
}

// Longest names first so `\bord` is not read as `\b`.
const TAG_NAMES: &[&str] = &[
    "alpha", "iclip", "xbord", "ybord", "xshad", "yshad", "blur", "bord", "clip", "fade", "fscx",
    "fscy", "move", "shad", "fad", "fax", "fay", "frx", "fry", "frz", "fsc", "fsp", "org", "pbo",
    "pos", "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "an", "be", "fe", "fn", "fr", "fs",
    "kf", "ko", "kt", "a", "b", "c", "i", "k", "K", "p", "q", "r", "s", "t", "u",
];

fn u16_lit(s: &str) -> Vec<u16> {
    to_utf16(s)
}

fn eq_ascii(s: &[u16], lit: &str) -> bool {
    s.len() == lit.len() && s.iter().zip(lit.bytes()).all(|(&a, b)| a == u16::from(b))
}

fn starts_with_ascii(s: &[u16], lit: &str) -> bool {
    s.len() >= lit.len()
        && s[..lit.len()]
            .iter()
            .zip(lit.bytes())
            .all(|(&a, b)| a == u16::from(b))
}

fn is_ascii_letter(c: u16) -> bool {
    (u16::from(b'a')..=u16::from(b'z')).contains(&c)
        || (u16::from(b'A')..=u16::from(b'Z')).contains(&c)
}

fn is_ascii_alnum(c: u16) -> bool {
    is_ascii_letter(c) || (u16::from(b'0')..=u16::from(b'9')).contains(&c)
}

fn is_word_unit(c: u16) -> bool {
    if c < 0x80 {
        return is_ascii_alnum(c);
    }
    if c == 0x00A0 || (0x00A1..=0x00BF).contains(&c) || c == 0x00D7 || c == 0x00F7 {
        return false;
    }
    if (0x2000..=0x206F).contains(&c)
        || (0x2E00..=0x2E7F).contains(&c)
        || (0x3000..=0x303F).contains(&c)
    {
        return false;
    }
    if (0xFF01..=0xFF0F).contains(&c)
        || (0xFF1A..=0xFF20).contains(&c)
        || (0xFF3B..=0xFF40).contains(&c)
        || (0xFF5B..=0xFF65).contains(&c)
    {
        return false;
    }
    true
}

fn tag_name(s: &[u16]) -> Vec<u16> {
    for &name in TAG_NAMES {
        if starts_with_ascii(s, name) {
            return u16_lit(name);
        }
    }
    let end = s
        .iter()
        .position(|&c| !is_ascii_letter(c))
        .unwrap_or(s.len());
    s[..end].to_vec()
}

fn name_of(tag: &[u16]) -> Vec<u16> {
    if tag.len() <= 1 {
        return Vec::new();
    }
    let Some(rel) = tag[1..]
        .iter()
        .position(|&c| c != u16::from(b' ') && c != u16::from(b'\t'))
    else {
        return Vec::new();
    };
    tag_name(&tag[1 + rel..])
}

fn parse_block(content: &[u16], order: &mut usize) -> Vec<Tag> {
    let mut tags = Vec::new();
    let mut i = content.iter().position(|&c| c == u16::from(b'\\'));
    while let Some(pos) = i {
        let tag_order = *order;
        *order += 1;
        let mut name_start = pos + 1;
        while name_start < content.len()
            && (content[name_start] == u16::from(b' ') || content[name_start] == u16::from(b'\t'))
        {
            name_start += 1;
        }
        let name = tag_name(&content[name_start..]);
        let args_start = name_start + name.len();
        let mut end = args_start;
        if end < content.len() && content[end] == u16::from(b'(') {
            let mut depth = 0i32;
            while end < content.len() {
                if content[end] == u16::from(b'(') {
                    depth += 1;
                } else if content[end] == u16::from(b')') {
                    depth -= 1;
                    if depth == 0 {
                        end += 1;
                        break;
                    }
                }
                end += 1;
            }
        } else {
            end = content[args_start..]
                .iter()
                .position(|&c| c == u16::from(b'\\'))
                .map_or(content.len(), |r| args_start + r);
        }
        tags.push(Tag {
            order: tag_order,
            name,
            args: content[args_start..end].to_vec(),
            text: content[pos..end].to_vec(),
        });
        i = content[end..]
            .iter()
            .position(|&c| c == u16::from(b'\\'))
            .map(|r| end + r);
    }
    tags
}

fn tokenize(raw: &[u16]) -> Tokens {
    let mut out = Tokens {
        pieces: Vec::new(),
        malformed: false,
    };
    let mut order = 0usize;
    let mut text_start = 0usize;
    let mut i = 0usize;
    while i < raw.len() {
        if raw[i] == u16::from(b'}')
            || (raw[i] == u16::from(b'\\')
                && i + 1 < raw.len()
                && (raw[i + 1] == u16::from(b'{') || raw[i + 1] == u16::from(b'}')))
        {
            out.malformed = true;
            return out;
        }
        if raw[i] != u16::from(b'{') {
            i += 1;
            continue;
        }
        let Some(rel_close) = raw[i + 1..].iter().position(|&c| c == u16::from(b'}')) else {
            out.malformed = true;
            return out;
        };
        let close = i + 1 + rel_close;
        if raw[i + 1..close].contains(&u16::from(b'{')) {
            out.malformed = true;
            return out;
        }
        if i > text_start {
            out.pieces.push(Piece {
                block: false,
                raw_start: text_start,
                raw_end: i,
                tags: Vec::new(),
            });
        }
        out.pieces.push(Piece {
            block: true,
            raw_start: i,
            raw_end: close + 1,
            tags: parse_block(&raw[i + 1..close], &mut order),
        });
        i = close + 1;
        text_start = close + 1;
    }
    if raw.len() > text_start {
        out.pieces.push(Piece {
            block: false,
            raw_start: text_start,
            raw_end: raw.len(),
            tags: Vec::new(),
        });
    }
    out
}

fn is_whitespace(raw: &[u16], i: &mut usize) -> bool {
    if raw[*i] == u16::from(b'\\')
        && *i + 1 < raw.len()
        && (raw[*i + 1] == u16::from(b'N')
            || raw[*i + 1] == u16::from(b'n')
            || raw[*i + 1] == u16::from(b'h'))
    {
        *i += 1;
        return true;
    }
    raw[*i] == u16::from(b' ') || raw[*i] == u16::from(b'\t')
}

fn has_visible(raw: &[u16], piece: &Piece) -> bool {
    let text = &raw[..piece.raw_end];
    let mut i = piece.raw_start;
    while i < piece.raw_end {
        if !is_whitespace(text, &mut i) {
            return true;
        }
        i += 1;
    }
    false
}

fn is_clip(name: &[u16]) -> bool {
    eq_ascii(name, "clip") || eq_ascii(name, "iclip")
}

fn is_line_wide(name: &[u16]) -> bool {
    [
        "pos", "move", "org", "fad", "fade", "clip", "iclip", "an", "a", "q",
    ]
    .iter()
    .any(|&n| eq_ascii(name, n))
}

fn is_karaoke(name: &[u16]) -> bool {
    ["k", "K", "kf", "ko", "kt"]
        .iter()
        .any(|&n| eq_ascii(name, n))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    None,
    Flag,
    Bold,
    Colour,
    Alpha,
    Number,
    Integer,
    Text,
    Transform,
    Reset,
}

struct Effect {
    kind: Kind,
    components: Vec<Vec<u16>>,
}

fn effect_of(name: &[u16]) -> Effect {
    if eq_ascii(name, "i") || eq_ascii(name, "u") || eq_ascii(name, "s") {
        return Effect {
            kind: Kind::Flag,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "b") {
        return Effect {
            kind: Kind::Bold,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "c") || eq_ascii(name, "1c") {
        return Effect {
            kind: Kind::Colour,
            components: vec![u16_lit("1c")],
        };
    }
    if eq_ascii(name, "2c") || eq_ascii(name, "3c") || eq_ascii(name, "4c") {
        return Effect {
            kind: Kind::Colour,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "alpha") {
        return Effect {
            kind: Kind::Alpha,
            components: vec![u16_lit("1a"), u16_lit("2a"), u16_lit("3a"), u16_lit("4a")],
        };
    }
    if eq_ascii(name, "1a") || eq_ascii(name, "2a") || eq_ascii(name, "3a") || eq_ascii(name, "4a")
    {
        return Effect {
            kind: Kind::Alpha,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "fn") {
        return Effect {
            kind: Kind::Text,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "fr") || eq_ascii(name, "frz") {
        return Effect {
            kind: Kind::Number,
            components: vec![u16_lit("frz")],
        };
    }
    if eq_ascii(name, "bord") {
        return Effect {
            kind: Kind::Number,
            components: vec![u16_lit("xbord"), u16_lit("ybord")],
        };
    }
    if eq_ascii(name, "shad") {
        return Effect {
            kind: Kind::Number,
            components: vec![u16_lit("xshad"), u16_lit("yshad")],
        };
    }
    if eq_ascii(name, "fsc") {
        return Effect {
            kind: Kind::Number,
            components: vec![u16_lit("fscx"), u16_lit("fscy")],
        };
    }
    if eq_ascii(name, "fe") {
        return Effect {
            kind: Kind::Integer,
            components: vec![name.to_vec()],
        };
    }
    if [
        "fs", "fscx", "fscy", "fsp", "frx", "fry", "fax", "fay", "be", "blur", "xbord", "ybord",
        "xshad", "yshad",
    ]
    .iter()
    .any(|&n| eq_ascii(name, n))
    {
        return Effect {
            kind: Kind::Number,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "t") {
        return Effect {
            kind: Kind::Transform,
            components: vec![name.to_vec()],
        };
    }
    if eq_ascii(name, "r") {
        return Effect {
            kind: Kind::Reset,
            components: Vec::new(),
        };
    }
    Effect {
        kind: Kind::None,
        components: Vec::new(),
    }
}

fn trimmed_u16(s: &[u16]) -> Vec<u16> {
    let Some(first) = s
        .iter()
        .position(|&c| c != u16::from(b' ') && c != u16::from(b'\t'))
    else {
        return Vec::new();
    };
    let last = s
        .iter()
        .rposition(|&c| c != u16::from(b' ') && c != u16::from(b'\t'))
        .unwrap_or(first);
    s[first..=last].to_vec()
}

fn hex_u16(value: u32, digits: usize) -> Vec<u16> {
    u16_lit(&format!("{value:0digits$X}"))
}

fn argument_of(mut args: &[u16]) -> &[u16] {
    if args.first().copied() == Some(u16::from(b'(')) {
        let start = args[1..]
            .iter()
            .position(|&c| c != u16::from(b' ') && c != u16::from(b'\t'))
            .map_or(args.len(), |p| p + 1);
        args = &args[start..];
        let mut end = args
            .iter()
            .position(|&c| c == u16::from(b',') || c == u16::from(b'\\') || c == u16::from(b')'))
            .unwrap_or(args.len());
        if end < args.len() && args[end] == u16::from(b'\\') {
            end = args[end..]
                .iter()
                .position(|&c| c == u16::from(b')'))
                .map_or(args.len(), |r| end + r);
        }
        args = &args[..end];
    }
    let Some(last) = args
        .iter()
        .rposition(|&c| c != u16::from(b' ') && c != u16::from(b'\t'))
    else {
        return &[];
    };
    &args[..=last]
}

fn is_ass_space(c: u16) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0A | 0x0B | 0x0C | 0x0D)
}

fn is_digit(c: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&c)
}

fn skip_sign(text: &[u16], i: &mut usize) -> bool {
    while *i < text.len() && is_ass_space(text[*i]) {
        *i += 1;
    }
    let negative = *i < text.len() && text[*i] == u16::from(b'-');
    if *i < text.len() && (text[*i] == u16::from(b'-') || text[*i] == u16::from(b'+')) {
        *i += 1;
    }
    negative
}

fn integer_of(text: &[u16]) -> i32 {
    let mut i = 0;
    let negative = skip_sign(text, &mut i);
    let mut n: i64 = 0;
    while i < text.len() && is_digit(text[i]) {
        n = (n * 10 + i64::from(text[i] - u16::from(b'0'))).min(1i64 << 32);
        i += 1;
    }
    let signed = if negative { -n } else { n };
    signed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn decimal_of(text: &[u16]) -> f64 {
    let mut i = 0;
    let negative = skip_sign(text, &mut i);
    let mut s = String::new();
    let mut point = false;
    let mut magnitude: i64 = 0;
    let mut significant = false;
    while i < text.len() && (is_digit(text[i]) || (text[i] == u16::from(b'.') && !point)) {
        point = point || text[i] == u16::from(b'.');
        significant = significant || (text[i] != u16::from(b'0') && text[i] != u16::from(b'.'));
        if is_digit(text[i]) && (if point { !significant } else { significant }) {
            magnitude += if point { -1 } else { 1 };
        }
        s.push(text[i] as u8 as char);
        i += 1;
    }
    if !s.bytes().any(|b| b.is_ascii_digit()) {
        return 0.0;
    }
    if i + 1 < text.len() && (text[i] == u16::from(b'e') || text[i] == u16::from(b'E')) {
        let mut e = i + 1;
        let minus = text[e] == u16::from(b'-');
        if text[e] == u16::from(b'-') || text[e] == u16::from(b'+') {
            e += 1;
        }
        if e < text.len() && is_digit(text[e]) {
            let mut exponent: i64 = 0;
            s.push_str(if minus { "e-" } else { "e" });
            while e < text.len() && is_digit(text[e]) {
                exponent = (exponent * 10 + i64::from(text[e] - u16::from(b'0'))).min(100_000);
                s.push(text[e] as u8 as char);
                e += 1;
            }
            magnitude += if minus { -exponent } else { exponent };
        }
    }
    let mut n = s.parse::<f64>().unwrap_or(0.0);
    if n.is_infinite() {
        n = if magnitude > 0 { f64::INFINITY } else { 0.0 };
    }
    if n == 0.0 {
        return 0.0;
    }
    if negative { -n } else { n }
}

fn format_number(v: f64) -> Vec<u16> {
    let v = if v == 0.0 { 0.0 } else { v };
    u16_lit(&format!("{v}"))
}

fn normalised(kind: Kind, args: &[u16]) -> Vec<u16> {
    let arg = argument_of(args);
    match kind {
        Kind::Flag | Kind::Bold => {
            let n = integer_of(arg);
            if kind == Kind::Flag || n == 0 || n == 1 {
                u16_lit(if n != 0 { "1" } else { "0" })
            } else {
                u16_lit(&n.to_string())
            }
        }
        Kind::Colour | Kind::Alpha => {
            let mut i = 0;
            while i < arg.len() && (arg[i] == u16::from(b'&') || arg[i] == u16::from(b'H')) {
                i += 1;
            }
            let negative = skip_sign(arg, &mut i);
            if i + 2 < arg.len()
                && arg[i] == u16::from(b'0')
                && (arg[i + 1] == u16::from(b'x') || arg[i + 1] == u16::from(b'X'))
            {
                i += 2;
            }
            let mut magnitude: i64 = 0;
            while i < arg.len() {
                let c = arg[i];
                let d = if is_digit(c) {
                    i64::from(c - u16::from(b'0'))
                } else if (u16::from(b'a')..=u16::from(b'f')).contains(&c) {
                    i64::from(c - u16::from(b'a') + 10)
                } else if (u16::from(b'A')..=u16::from(b'F')).contains(&c) {
                    i64::from(c - u16::from(b'A') + 10)
                } else {
                    break;
                };
                magnitude = (magnitude * 16 + d).min(1i64 << 32);
                i += 1;
            }
            let signed = (if negative { -magnitude } else { magnitude })
                .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            let n = signed as u32;
            if kind == Kind::Colour {
                hex_u16(n & 0xFF_FFFF, 6)
            } else {
                hex_u16(n & 0xFF, 2)
            }
        }
        Kind::Integer => u16_lit(&integer_of(arg).to_string()),
        Kind::Number => format_number(decimal_of(arg)),
        Kind::None | Kind::Text | Kind::Transform | Kind::Reset => trimmed_u16(arg),
    }
}

fn is_style_value(kind: Kind, args: &[u16]) -> bool {
    let arg = argument_of(args);
    if arg.is_empty() {
        return true;
    }
    if kind != Kind::Flag && kind != Kind::Bold {
        return false;
    }
    let n = integer_of(arg);
    n != 0 && n != 1 && (kind == Kind::Flag || n < 100)
}

fn value_in<'a>(state: &'a TagState, component: &[u16]) -> &'a [u16] {
    state.get(component).map_or(&[], Vec::as_slice)
}

fn clamped(name: &[u16], value: Vec<u16>) -> Vec<u16> {
    let n = decimal_of(&value);
    let v = if eq_ascii(name, "bord")
        || eq_ascii(name, "xbord")
        || eq_ascii(name, "ybord")
        || eq_ascii(name, "shad")
        || eq_ascii(name, "fscx")
        || eq_ascii(name, "fscy")
    {
        n.max(0.0)
    } else if eq_ascii(name, "blur") {
        n.clamp(0.0, 100.0)
    } else if eq_ascii(name, "be") {
        (n + 0.5).trunc().clamp(0.0, 127.0)
    } else {
        return value;
    };
    if v == n {
        return value;
    }
    normalised(Kind::Number, &format_number(v))
}

fn font_size_after(state: &TagState, defaults: &TagState, args: &[u16]) -> Option<Vec<u16>> {
    let arg = argument_of(args);
    let style_size = value_in(defaults, &u16_lit("fs"));
    let mut size = decimal_of(arg);
    if let Some(&first) = arg.first()
        && (first == u16::from(b'+') || first == u16::from(b'-'))
    {
        let current = value_in(state, &u16_lit("fs"));
        if current.is_empty() {
            return None;
        }
        size = decimal_of(current) * (1.0 + size / 10.0);
    }
    if arg.is_empty() || size <= 0.0 {
        return (!style_size.is_empty()).then(|| style_size.to_vec());
    }
    Some(format_number(size))
}

fn defaults_for(style: Option<&StyleValues>) -> TagState {
    let mut d = TagState::new();
    for (k, v) in [
        ("i", "0"),
        ("b", "0"),
        ("u", "0"),
        ("s", "0"),
        ("be", "0"),
        ("blur", "0"),
        ("fax", "0"),
        ("fay", "0"),
        ("frx", "0"),
        ("fry", "0"),
        ("frz", "0"),
        ("fsp", "0"),
        ("fscx", "100"),
        ("fscy", "100"),
    ] {
        d.insert(u16_lit(k), u16_lit(v));
    }
    let Some(style) = style else {
        return d;
    };
    let fields: &[(&str, Kind, &[&str])] = &[
        ("fs", Kind::Number, &["fs"]),
        ("bord", Kind::Number, &["xbord", "ybord"]),
        ("shad", Kind::Number, &["xshad", "yshad"]),
        ("fsp", Kind::Number, &["fsp"]),
        ("fscx", Kind::Number, &["fscx"]),
        ("fscy", Kind::Number, &["fscy"]),
        ("frz", Kind::Number, &["frz"]),
        ("1c", Kind::Colour, &["1c"]),
        ("2c", Kind::Colour, &["2c"]),
        ("3c", Kind::Colour, &["3c"]),
        ("4c", Kind::Colour, &["4c"]),
        ("1a", Kind::Alpha, &["1a"]),
        ("2a", Kind::Alpha, &["2a"]),
        ("3a", Kind::Alpha, &["3a"]),
        ("4a", Kind::Alpha, &["4a"]),
        ("fn", Kind::Text, &["fn"]),
        ("b", Kind::Bold, &["b"]),
        ("i", Kind::Flag, &["i"]),
        ("u", Kind::Flag, &["u"]),
        ("s", Kind::Flag, &["s"]),
    ];
    for &(tag, kind, components) in fields {
        let Some(value) = style_tag_value(style, tag) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let norm = normalised(kind, &to_utf16(&value));
        for &comp in components {
            d.insert(u16_lit(comp), norm.clone());
        }
    }
    if !style.encoding.is_empty() {
        d.insert(
            u16_lit("fe"),
            normalised(Kind::Integer, &to_utf16(&style.encoding)),
        );
    }
    d
}

struct Assignment {
    order: usize,
    value: Vec<u16>,
    tag: Vec<u16>,
}

type History = BTreeMap<Vec<u16>, Vec<Assignment>>;

fn units_of(state: &TagState) -> usize {
    state.iter().map(|(k, v)| k.len() + v.len()).sum()
}

struct Budget {
    left: usize,
}

impl Budget {
    fn new() -> Self {
        Self {
            left: MAX_TAG_TRANSFER_WORK,
        }
    }

    fn spend(&mut self, units: usize) -> bool {
        if units > self.left {
            return false;
        }
        self.left -= units;
        true
    }
}

fn is_empty_transform(tag: &Tag) -> bool {
    if !eq_ascii(&tag.name, "t") {
        return false;
    }
    let mut order = 0;
    for nested in parse_block(&tag.args, &mut order) {
        let kind = effect_of(&nested.name).kind;
        if (kind != Kind::None && kind != Kind::Reset && kind != Kind::Transform)
            || is_clip(&nested.name)
        {
            return false;
        }
    }
    true
}

fn is_clip_transform(tag: &Tag) -> bool {
    if !eq_ascii(&tag.name, "t") {
        return false;
    }
    let mut order = 0;
    let mut clip = false;
    for nested in parse_block(&tag.args, &mut order) {
        let kind = effect_of(&nested.name).kind;
        if kind != Kind::None && kind != Kind::Reset && kind != Kind::Transform {
            return false;
        }
        clip = clip || is_clip(&nested.name);
    }
    clip
}

fn split_clip_transform(tag: &Tag) -> Option<(Vec<u16>, Tag)> {
    if !eq_ascii(&tag.name, "t")
        || is_empty_transform(tag)
        || is_clip_transform(tag)
        || tag.args.first().copied() != Some(u16::from(b'('))
    {
        return None;
    }
    let mut inner = &tag.args[1..];
    if inner.last().copied() == Some(u16::from(b')')) {
        inner = &inner[..inner.len() - 1];
    }
    let times_end = inner
        .iter()
        .position(|&c| c == u16::from(b'\\'))
        .unwrap_or(inner.len());
    let times = &inner[..times_end];
    let mut clip = Vec::new();
    let mut rest = Vec::new();
    let mut order = 0;
    for nested in parse_block(inner, &mut order) {
        if is_clip(&nested.name) {
            clip.extend_from_slice(&nested.text);
        } else {
            rest.extend_from_slice(&nested.text);
        }
    }
    if clip.is_empty() {
        return None;
    }
    let mut glyphs = tag.clone();
    let mut new_args = vec![u16::from(b'(')];
    new_args.extend_from_slice(times);
    new_args.extend_from_slice(&rest);
    new_args.push(u16::from(b')'));
    let mut new_text = u16_lit("\\t");
    new_text.extend_from_slice(&new_args);
    glyphs.args = new_args;
    glyphs.text = new_text;

    let mut hoisted = u16_lit("\\t(");
    hoisted.extend_from_slice(times);
    hoisted.extend_from_slice(&clip);
    hoisted.push(u16::from(b')'));
    Some((hoisted, glyphs))
}

fn changes_state(tag: &Tag) -> bool {
    effect_of(&tag.name).kind != Kind::None && !is_empty_transform(tag)
}

fn apply_tag(
    state: &mut TagState,
    tag: &Tag,
    defaults: &TagState,
    named: &BTreeMap<Vec<u16>, TagState>,
    history: Option<&mut History>,
) -> usize {
    let effect = effect_of(&tag.name);
    let mut touched = effect.components.clone();
    let mut copied = 0usize;
    match effect.kind {
        Kind::None => return 0,
        Kind::Reset => {
            for component in state.keys() {
                touched.push(component.clone());
            }
            let style = argument_of(&tag.args).to_vec();
            let found = if style.is_empty() {
                None
            } else {
                named.get(&style)
            };
            *state = found.cloned().unwrap_or_else(|| defaults.clone());
            if found.is_some() {
                state.insert(u16_lit("r"), style);
            }
            copied += units_of(state);
            for component in state.keys() {
                touched.push(component.clone());
            }
        }
        Kind::Transform => {
            if is_empty_transform(tag) {
                return 0;
            }
            let t_key = u16_lit("t");
            let prev = state.get(&t_key).map_or(String::new(), |v| to_utf8(v));
            let mut count: u64 = 0;
            let mut hash: u64 = 1_469_598_103_934_665_603;
            if let Some((a, b)) = prev.split_once('|') {
                if let Ok(c) = a.parse::<u64>() {
                    count = c;
                }
                if let Ok(h) = b.parse::<u64>() {
                    hash = h;
                }
            }
            for &unit in &tag.text {
                hash = (hash ^ u64::from(unit)).wrapping_mul(1_099_511_628_211);
            }
            state.insert(t_key, u16_lit(&format!("{}|{hash}", count + 1)));
        }
        _ => {
            let base = state
                .get(&u16_lit("r"))
                .and_then(|name| named.get(name))
                .unwrap_or(defaults);
            if eq_ascii(&tag.name, "fs") {
                let next = font_size_after(state, base, &tag.args)
                    .unwrap_or_else(|| argument_of(&tag.args).to_vec());
                state.insert(u16_lit("fs"), next);
            } else {
                let styles = eq_ascii(&tag.name, "fsc")
                    || (eq_ascii(&tag.name, "fn") && eq_ascii(argument_of(&tag.args), "0"));
                for component in &effect.components {
                    if styles || is_style_value(effect.kind, &tag.args) {
                        if let Some(val) = base.get(component) {
                            state.insert(component.clone(), val.clone());
                        } else {
                            state.remove(component);
                        }
                    } else {
                        let val = clamped(&tag.name, normalised(effect.kind, &tag.args));
                        state.insert(component.clone(), val);
                    }
                }
            }
        }
    }
    if let Some(hist) = history {
        for component in touched {
            let value = value_in(state, &component).to_vec();
            copied += value.len() + tag.text.len();
            hist.entry(component).or_default().push(Assignment {
                order: tag.order,
                value,
                tag: tag.text.clone(),
            });
        }
    }
    copied
}

fn differences(state: &TagState, base: &TagState) -> TagState {
    let mut out = TagState::new();
    for (component, value) in state {
        if value_in(base, component) != value.as_slice() {
            out.insert(component.clone(), value.clone());
        }
    }
    for component in base.keys() {
        if !state.contains_key(component) {
            out.insert(component.clone(), Vec::new());
        }
    }
    out
}

struct Segment {
    raw_start: usize,
    raw_end: usize,
    order: usize,
    differs: TagState,
    visible: bool,
    after_boundary: bool,
}

#[derive(Clone, Copy)]
struct Group {
    first: usize,
    last: usize,
}

fn groups_of(segments: &[Segment]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut open = false;
    for (i, seg) in segments.iter().enumerate() {
        if seg.differs.is_empty() {
            open = false;
        } else if open
            && !seg.after_boundary
            && segments[groups.last().unwrap().last].differs == seg.differs
        {
            groups.last_mut().unwrap().last = i;
        } else {
            groups.push(Group { first: i, last: i });
            open = true;
        }
    }
    groups
}

fn is_display_space(c: u16) -> bool {
    c == u16::from(b' ') || c == u16::from(b'\n') || c == u16::from(b'\t') || c == 0x00A0
}

fn run_at(tags: &OriginalTags, number: i32) -> Option<&TagRun> {
    if number < 1 {
        return None;
    }
    tags.runs.get((number - 1) as usize)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PartRank {
    ClosingReset = 0,
    Closing = 1,
    OpeningReset = 2,
    Opening = 3,
}

impl PartRank {
    fn is_reset(self) -> bool {
        matches!(self, Self::ClosingReset | Self::OpeningReset)
    }
}

struct TransitionPart {
    rank: PartRank,
    setter: TagSetter,
    after_reset: TagSetter,
}

fn transition_value_of<'a>(
    tags: &'a OriginalTags,
    run: Option<&'a TagRun>,
    component: &[u16],
) -> &'a [u16] {
    if let Some(r) = run
        && let Some(v) = r.differs.get(component)
    {
        return v.as_slice();
    }
    value_in(&tags.base, component)
}

fn push_transition_part(parts: &mut Vec<TransitionPart>, s: &TagSetter, opening: bool) {
    if !s.tag.is_empty() {
        let is_reset = eq_ascii(&name_of(&s.tag), "r");
        let rank = match (opening, is_reset) {
            (false, true) => PartRank::ClosingReset,
            (false, false) => PartRank::Closing,
            (true, true) => PartRank::OpeningReset,
            (true, false) => PartRank::Opening,
        };
        parts.push(TransitionPart {
            rank,
            setter: s.clone(),
            after_reset: TagSetter::default(),
        });
    }
}

fn transition(tags: &OriginalTags, from: i32, to: i32, at_end: bool) -> Vec<u16> {
    let f = run_at(tags, from);
    let t = run_at(tags, to);
    let mut components = BTreeSet::new();
    for run in [f, t].into_iter().flatten() {
        for component in run.differs.keys() {
            components.insert(component.clone());
        }
    }
    let mut parts: Vec<TransitionPart> = Vec::new();

    let t_key = u16_lit("t");
    for component in &components {
        if transition_value_of(tags, f, component) == transition_value_of(tags, t, component) {
            continue;
        }
        let opening = t.is_some_and(|r| r.differs.contains_key(component));
        if component == &t_key
            && opening
            && let Some(fr) = f
            && fr.differs.contains_key(component)
        {
            let tr = t.unwrap();
            if let (Some(from_s), Some(to_s)) = (fr.opens.get(component), tr.opens.get(component))
                && to_s.tag.starts_with(&from_s.tag)
            {
                let added = TagSetter::written(to_s.order, to_s.tag[from_s.tag.len()..].to_vec());
                let mut state = TagState::new();
                state.insert(
                    component.clone(),
                    transition_value_of(tags, f, component).to_vec(),
                );
                let mut order = 0;
                for tag in parse_block(&added.tag, &mut order) {
                    apply_tag(&mut state, &tag, &tags.defaults, &tags.named, None);
                }
                if value_in(&state, component) == transition_value_of(tags, t, component) {
                    parts.push(TransitionPart {
                        rank: PartRank::Opening,
                        setter: added,
                        after_reset: to_s.clone(),
                    });
                    continue;
                }
            }
            if let Some(close) = fr.closes.get(component) {
                push_transition_part(&mut parts, close, false);
            }
        }
        let setters = if opening {
            &t.unwrap().opens
        } else {
            &f.unwrap().closes
        };
        if let Some(s) = setters.get(component)
            && (s.written || !at_end)
        {
            push_transition_part(&mut parts, s, opening);
        }
    }

    if let (Some(fr), Some(tr)) = (f, t)
        && from != to
        && parts.is_empty()
    {
        for close in fr.closes.values() {
            push_transition_part(&mut parts, close, false);
        }
        for open in tr.opens.values() {
            push_transition_part(&mut parts, open, true);
        }
    }

    let has_reset = parts.iter().any(|p| p.rank.is_reset());
    if has_reset {
        for part in &mut parts {
            if !part.after_reset.tag.is_empty() {
                part.setter = part.after_reset.clone();
            }
        }
    }
    if let Some(tr) = t
        && has_reset
    {
        for (component, open) in &tr.opens {
            if transition_value_of(tags, f, component) == transition_value_of(tags, t, component) {
                push_transition_part(&mut parts, open, true);
            }
        }
    }
    parts.sort_by_key(|p| (p.rank, p.setter.order));
    let mut out = Vec::new();
    let mut written = BTreeSet::new();
    for part in &parts {
        if written.insert(part.setter.tag.clone()) {
            out.extend_from_slice(&part.setter.tag);
        }
    }
    if !has_reset || (at_end && t.is_none()) {
        return out;
    }

    let mut state = tags.base.clone();
    let mut target = tags.base.clone();
    if let Some(fr) = f {
        for (c, v) in &fr.differs {
            state.insert(c.clone(), v.clone());
        }
    }
    if let Some(tr) = t {
        for (c, v) in &tr.differs {
            target.insert(c.clone(), v.clone());
        }
    }
    let mut order = 0;
    for tag in parse_block(&out, &mut order) {
        apply_tag(&mut state, &tag, &tags.defaults, &tags.named, None);
    }
    let mut all = BTreeSet::new();
    for k in state.keys().chain(target.keys()) {
        all.insert(k.clone());
    }
    let r_key = u16_lit("r");
    for component in all {
        let value = value_in(&target, &component);
        if component == t_key || component == r_key || value_in(&state, &component) == value {
            continue;
        }
        let mut setter = t
            .and_then(|tr| tr.opens.get(&component))
            .map(|s| s.tag.clone())
            .unwrap_or_default();
        if setter.is_empty() && !value.is_empty() {
            match effect_of(&component).kind {
                Kind::Colour | Kind::Alpha => {
                    setter.push(u16::from(b'\\'));
                    setter.extend_from_slice(&component);
                    setter.extend_from_slice(&u16_lit("&H"));
                    setter.extend_from_slice(value);
                    setter.push(u16::from(b'&'));
                }
                Kind::Flag | Kind::Bold | Kind::Number | Kind::Integer | Kind::Text => {
                    setter.push(u16::from(b'\\'));
                    setter.extend_from_slice(&component);
                    setter.extend_from_slice(value);
                }
                Kind::None | Kind::Transform | Kind::Reset => {}
            }
        }
        if !setter.is_empty() && written.insert(setter.clone()) {
            out.extend_from_slice(&setter);
        }
    }
    out
}

fn braced(tags: &[u16]) -> Vec<u16> {
    if tags.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(tags.len() + 2);
    out.push(u16::from(b'{'));
    out.extend_from_slice(tags);
    out.push(u16::from(b'}'));
    out
}

fn valid_placements(tags: &OriginalTags, draft: &TranslationDraft) -> Vec<RunPlacement> {
    let mut sorted = draft.placements.clone();
    sorted.sort_by_key(|p| p.start);
    let mut out: Vec<RunPlacement> = Vec::new();
    for p in sorted {
        if run_at(tags, p.run).is_none() || p.start >= p.end || p.end > draft.body.len() {
            continue;
        }
        if out.last().is_some_and(|prev| p.start < prev.end) {
            continue;
        }
        out.push(p);
    }
    out
}

fn last_setter(
    history: &History,
    component: &[u16],
    before: usize,
    value: &[u16],
    work: &mut usize,
) -> TagSetter {
    let Some(assignments) = history.get(component) else {
        return TagSetter::default();
    };
    let end = assignments.partition_point(|a| a.order < before);
    for a in assignments[..end].iter().rev() {
        *work += 1 + value.len();
        if a.value.as_slice() == value {
            return TagSetter::written(a.order, a.tag.clone());
        }
    }
    TagSetter::default()
}

fn transforms_to(history: &History, last: TagSetter, from: usize, work: &mut usize) -> TagSetter {
    let t_key = u16_lit("t");
    let Some(assignments) = history.get(&t_key) else {
        return last;
    };
    if last.tag.is_empty() {
        return last;
    }
    let end = assignments.partition_point(|a| a.order <= last.order);
    let mut begin = end;
    while begin > 0
        && assignments[begin - 1].order >= from
        && eq_ascii(&name_of(&assignments[begin - 1].tag), "t")
    {
        *work += 1;
        begin -= 1;
    }
    let mut tags = Vec::new();
    for a in &assignments[begin..end] {
        if tags.len() > MAX_TRANSFORM_OPENING {
            break;
        }
        tags.extend_from_slice(&a.tag);
    }
    TagSetter::written(last.order, tags)
}

fn first_setter(
    history: &History,
    component: &[u16],
    from: usize,
    value: &[u16],
    work: &mut usize,
) -> TagSetter {
    let Some(assignments) = history.get(component) else {
        return TagSetter::default();
    };
    let start = assignments.partition_point(|a| a.order < from);
    for a in &assignments[start..] {
        *work += 1 + value.len();
        if a.value.as_slice() == value {
            return TagSetter::written(a.order, a.tag.clone());
        }
    }
    TagSetter::default()
}

fn alone<F>(mut setter: TagSetter, component: &[u16], value: &[u16], expected: F) -> TagSetter
where
    F: Fn(&[u16]) -> Vec<u16>,
{
    let name = name_of(&setter.tag);
    let effect = effect_of(&name);
    if effect.components.len() < 2 {
        return setter;
    }
    let one = !eq_ascii(&name, "fsc");
    for other in &effect.components {
        if other.as_slice() != component && (!one || expected(other).as_slice() != value) {
            let mut tag = vec![u16::from(b'\\')];
            tag.extend_from_slice(component);
            if effect.kind == Kind::Alpha && !value.is_empty() {
                tag.extend_from_slice(&u16_lit("&H"));
                tag.extend_from_slice(value);
                tag.push(u16::from(b'&'));
            } else {
                tag.extend_from_slice(value);
            }
            setter.tag = tag;
            return setter;
        }
    }
    setter
}

/// Extracts leading/trailing carried tags and transferable inline formatting runs from `original`.
pub fn read_original_tags(
    original: &[u16],
    style: Option<&StyleValues>,
    styles: &[StyleValues],
) -> OriginalTags {
    let mut out = OriginalTags {
        defaults: defaults_for(style),
        ..Default::default()
    };
    if original.len() > MAX_TAG_TRANSFER_UNITS || units_of(&out.defaults) > MAX_TAG_TRANSFER_UNITS {
        out.malformed = true;
        return out;
    }
    let tokens = tokenize(original);
    let tag_count: usize = tokens.pieces.iter().map(|p| p.tags.len()).sum();
    if tokens.malformed || tag_count > MAX_TAG_TRANSFER_TAGS {
        out.malformed = true;
        return out;
    }
    let mut budget = Budget::new();
    let too_much = || OriginalTags {
        defaults: defaults_for(style),
        malformed: true,
        ..Default::default()
    };

    let mut drawing_now = false;
    let mut looked = BTreeSet::new();
    for piece in &tokens.pieces {
        if !piece.block && drawing_now {
            out.drawing = true;
            return out;
        }
        for tag in &piece.tags {
            if effect_of(&tag.name).kind == Kind::Reset {
                let name = argument_of(&tag.args).to_vec();
                if !name.is_empty() && !looked.contains(&name) {
                    if !budget.spend(styles.len() + 1) {
                        return too_much();
                    }
                    let u8_name = to_utf8(&name);
                    if let Some(found) = styles.iter().rev().find(|s| s.name == u8_name) {
                        let defs = defaults_for(Some(found));
                        let cost = units_of(&defs);
                        out.named.insert(name.clone(), defs);
                        if !budget.spend(cost) {
                            return too_much();
                        }
                    }
                    looked.insert(name);
                }
            }
            if eq_ascii(&tag.name, "p") {
                drawing_now = integer_of(argument_of(&tag.args)) >= 1;
            }
            out.karaoke = out.karaoke || is_karaoke(&tag.name);
        }
    }

    let mut first = tokens.pieces.len();
    let mut last = 0usize;
    for (i, piece) in tokens.pieces.iter().enumerate() {
        if !piece.block && has_visible(original, piece) {
            first = first.min(i);
            last = i;
        }
    }

    let mut state = out.defaults.clone();
    let mut base_set = false;
    let mut history = History::new();
    let mut leading_setters: BTreeMap<Vec<u16>, TagSetter> = BTreeMap::new();
    let mut leading = Vec::new();
    let mut hoisted = Vec::new();
    let mut trailing = Vec::new();
    let mut trailing_done = Vec::new();
    let mut leading_done = Vec::new();
    let mut leading_pending = Vec::new();
    let mut segments: Vec<Segment> = Vec::new();
    let mut tags_seen = 0usize;
    let mut deviated = false;

    for (i, piece) in tokens.pieces.iter().enumerate() {
        let is_leading = i < first;
        let is_trailing = first < tokens.pieces.len() && i > last;
        if !is_leading && !base_set {
            out.base = state.clone();
            base_set = true;
        }
        if !piece.block {
            if is_leading {
                leading_pending.extend_from_slice(&original[piece.raw_start..piece.raw_end]);
            }
            if is_trailing && (!trailing.is_empty() || !trailing_done.is_empty()) {
                let spaces = &original[piece.raw_start..piece.raw_end];
                trailing_done.extend_from_slice(&braced(&trailing));
                trailing_done.extend_from_slice(spaces);
                out.trailing_spaces += spaces.len();
                trailing.clear();
            }
            if !is_leading && !is_trailing && !out.karaoke {
                if !budget.spend(units_of(&state)) {
                    return too_much();
                }
                segments.push(Segment {
                    raw_start: piece.raw_start,
                    raw_end: piece.raw_end,
                    order: tags_seen,
                    differs: state.clone(),
                    visible: has_visible(original, piece),
                    after_boundary: deviated,
                });
                deviated = false;
            }
            continue;
        }
        tags_seen += piece.tags.len();
        for written in &piece.tags {
            if is_karaoke(&written.name) || is_empty_transform(written) {
                continue;
            }
            if is_line_wide(&written.name) || is_clip_transform(written) {
                if is_leading {
                    if !leading_pending.is_empty() {
                        leading_done.extend_from_slice(&braced(&leading));
                        leading_done.extend_from_slice(&leading_pending);
                        out.leading_spaces += leading_pending.len();
                        leading.clear();
                        leading_pending.clear();
                    }
                    leading.extend_from_slice(&written.text);
                } else {
                    hoisted.extend_from_slice(&written.text);
                }
                continue;
            }
            let split = if is_leading {
                None
            } else {
                split_clip_transform(written)
            };
            let tag = if let Some((clip_text, glyphs)) = split {
                hoisted.extend_from_slice(&clip_text);
                glyphs
            } else {
                written.clone()
            };
            let effect = effect_of(&tag.name);
            if is_leading {
                if !leading_pending.is_empty() {
                    leading_done.extend_from_slice(&braced(&leading));
                    leading_done.extend_from_slice(&leading_pending);
                    out.leading_spaces += leading_pending.len();
                    leading.clear();
                    leading_pending.clear();
                }
                leading.extend_from_slice(&tag.text);
                for component in &effect.components {
                    leading_setters.insert(
                        component.clone(),
                        TagSetter::written(tag.order, tag.text.clone()),
                    );
                }
            } else if is_trailing
                && (effect
                    .components
                    .iter()
                    .any(|c| leading_setters.contains_key(c))
                    || (effect.kind == Kind::Reset && !leading_setters.is_empty()))
            {
                trailing.extend_from_slice(&tag.text);
            }
            let copied = apply_tag(
                &mut state,
                &tag,
                &out.defaults,
                &out.named,
                Some(&mut history),
            );
            if !budget.spend(copied) {
                return too_much();
            }
            if !deviated
                && let Some(prev) = segments.last()
                && changes_state(&tag)
            {
                if !budget.spend(units_of(&state)) {
                    return too_much();
                }
                deviated = state != prev.differs;
            }
            if is_leading && effect.kind == Kind::Reset {
                if !budget.spend(units_of(&state)) {
                    return too_much();
                }
                leading_setters.clear();
                for component in state.keys() {
                    leading_setters.insert(
                        component.clone(),
                        TagSetter::written(tag.order, tag.text.clone()),
                    );
                }
            }
        }
    }
    if !base_set {
        out.base = state;
    }
    let mut lead_all = leading;
    lead_all.extend_from_slice(&hoisted);
    out.leading = leading_done;
    out.leading.extend_from_slice(&braced(&lead_all));
    out.trailing = trailing_done;
    out.trailing.extend_from_slice(&braced(&trailing));

    for segment in &mut segments {
        segment.differs = differences(&segment.differs, &out.base);
    }

    let proj = project(&to_utf8(original));
    let proj_u16 = to_utf16(&proj.text);
    let t_key = u16_lit("t");
    let fs_key = u16_lit("fs");
    let r_key = u16_lit("r");

    for group in groups_of(&segments) {
        let first_seg = &segments[group.first];
        let last_seg = &segments[group.last];
        if !segments[group.first..=group.last].iter().any(|s| s.visible) {
            continue;
        }
        let mut start = display_offset(&proj, first_seg.raw_start);
        let mut end = display_offset(&proj, last_seg.raw_end);
        while start < end && is_display_space(proj_u16[start]) {
            start += 1;
        }
        while end > start && is_display_space(proj_u16[end - 1]) {
            end -= 1;
        }
        if start == end {
            continue;
        }
        let mut run = TagRun {
            number: 0,
            text: proj_u16[start..end].to_vec(),
            display_start: start,
            display_end: end,
            raw_start: first_seg.raw_start,
            raw_end: last_seg.raw_end,
            differs: first_seg.differs.clone(),
            opens: BTreeMap::new(),
            closes: BTreeMap::new(),
        };
        let mut closable = true;
        let mut work = units_of(&run.differs) + run.text.len();
        for (component, value) in &run.differs {
            let mut open = last_setter(&history, component, first_seg.order, value, &mut work);
            if component == &t_key {
                let from_order = leading_setters.get(component).map_or(0, |s| s.order + 1);
                open = transforms_to(&history, open, from_order, &mut work);
                closable = closable && open.tag.len() <= MAX_TRANSFORM_OPENING;
            } else if component == &fs_key && eq_ascii(&name_of(&open.tag), "fs") {
                let mut order = 0;
                let parsed = parse_block(&open.tag, &mut order);
                if let Some(first_tag) = parsed.first() {
                    let arg = argument_of(&first_tag.args);
                    if let Some(&first_ch) = arg.first()
                        && (first_ch == u16::from(b'+') || first_ch == u16::from(b'-'))
                    {
                        let mut abs_tag = u16_lit("\\fs");
                        abs_tag.extend_from_slice(value);
                        open.tag = abs_tag;
                    }
                }
            }
            let open_alone = alone(open, component, value, |other| {
                run.differs
                    .get(other)
                    .cloned()
                    .unwrap_or_else(|| value_in(&out.base, other).to_vec())
            });
            run.opens.insert(component.clone(), open_alone);

            let base_value = value_in(&out.base, component).to_vec();
            let mut close =
                first_setter(&history, component, last_seg.order, &base_value, &mut work);
            if close.tag.is_empty() {
                if let Some(ls) = leading_setters.get(component) {
                    close = TagSetter::implicit(ls.order, ls.tag.clone());
                } else if component != &t_key
                    && component != &r_key
                    && base_value.as_slice() == value_in(&out.defaults, component)
                {
                    let mut reset = vec![u16::from(b'\\')];
                    reset.extend_from_slice(component);
                    close = TagSetter::implicit(last_seg.order, reset);
                }
            }
            closable = closable && !close.tag.is_empty();
            let close_alone = alone(close, component, &base_value, |other| {
                value_in(&out.base, other).to_vec()
            });
            run.closes.insert(component.clone(), close_alone);

            work += run.opens[component].tag.len() + run.closes[component].tag.len();
            if !budget.spend(work) {
                return too_much();
            }
            work = 0;
        }
        if !budget.spend(work) {
            return too_much();
        }
        if !closable {
            continue;
        }
        run.number = out.runs.len() as i32 + 1;
        out.runs.push(run);
    }
    out
}

/// Converts `original` into an editable draft whose runs are placed on their original words.
pub fn draft_of_original(original: &[u16], tags: &OriginalTags) -> TranslationDraft {
    let mut draft = TranslationDraft::default();
    let tokens = tokenize(original);
    if tokens.malformed || tags.drawing {
        draft.body = original.to_vec();
        return draft;
    }
    let mut starts = BTreeMap::new();
    let mut ends = BTreeMap::new();
    let mut carried_lead = tags.leading_spaces;
    for piece in &tokens.pieces {
        if piece.block {
            continue;
        }
        let len = piece.raw_end - piece.raw_start;
        if carried_lead >= len {
            carried_lead -= len;
            continue;
        }
        starts.insert(piece.raw_start, draft.body.len());
        draft
            .body
            .extend_from_slice(&original[piece.raw_start..piece.raw_end]);
        ends.insert(piece.raw_end, draft.body.len());
    }
    let trim = tags.trailing_spaces.min(draft.body.len());
    draft.body.truncate(draft.body.len() - trim);
    for run in &tags.runs {
        if let (Some(&s), Some(&e)) = (starts.get(&run.raw_start), ends.get(&run.raw_end)) {
            draft.placements.push(RunPlacement {
                start: s,
                end: e,
                run: run.number,
            });
        }
    }
    draft
}

/// Composes the saved ASS translation from `tags` and `draft`, optionally reporting where each run landed.
pub fn compose_translation(
    tags: &OriginalTags,
    draft: &TranslationDraft,
    mut placed: Option<&mut Vec<RunPlacement>>,
) -> Vec<u16> {
    if let Some(p) = placed.as_deref_mut() {
        p.clear();
    }
    if draft.body.is_empty() {
        return Vec::new();
    }
    let mut out = if draft.carried {
        tags.leading.clone()
    } else {
        Vec::new()
    };
    let mut current = 0i32;
    let mut pos = 0usize;
    let mut current_end = 0usize;

    let move_to = |at: usize,
                   run: i32,
                   current: &mut i32,
                   pos: &mut usize,
                   out: &mut Vec<u16>,
                   placed: &mut Option<&mut Vec<RunPlacement>>| {
        out.extend_from_slice(&draft.body[*pos..at]);
        *pos = at;
        if let Some(p) = placed.as_deref_mut()
            && *current != 0
            && let Some(last) = p.last_mut()
        {
            last.end = out.len();
        }
        out.extend_from_slice(&braced(&transition(
            tags,
            *current,
            run,
            at == draft.body.len(),
        )));
        if let Some(p) = placed.as_deref_mut()
            && run != 0
        {
            p.push(RunPlacement {
                start: out.len(),
                end: out.len(),
                run,
            });
        }
        *current = run;
    };

    let only_blocks = |mut from: usize, to: usize| -> bool {
        while from < to && draft.body[from] == u16::from(b'{') {
            let Some(rel) = draft.body[from..]
                .iter()
                .position(|&c| c == u16::from(b'}'))
            else {
                return false;
            };
            let close = from + rel;
            if close >= to {
                return false;
            }
            from = close + 1;
        }
        from == to
    };

    for p in valid_placements(tags, draft) {
        if current != 0 && current_end < p.start && only_blocks(current_end, p.start) {
            move_to(
                current_end,
                p.run,
                &mut current,
                &mut pos,
                &mut out,
                &mut placed,
            );
            current_end = p.end;
            continue;
        }
        if current != 0 && current_end < p.start {
            move_to(
                current_end,
                0,
                &mut current,
                &mut pos,
                &mut out,
                &mut placed,
            );
        }
        move_to(
            p.start,
            p.run,
            &mut current,
            &mut pos,
            &mut out,
            &mut placed,
        );
        current_end = p.end;
    }
    if current != 0 {
        move_to(
            current_end,
            0,
            &mut current,
            &mut pos,
            &mut out,
            &mut placed,
        );
    }
    out.extend_from_slice(&draft.body[pos..]);
    if draft.carried {
        out.extend_from_slice(&tags.trailing);
    }
    out
}

/// Parses a saved `translation` back into a [`TranslationDraft`] that composes identically.
pub fn read_translation(
    tags: &OriginalTags,
    translation: &[u16],
    order: &[i32],
) -> TranslationDraft {
    let mut plain = TranslationDraft::default();
    if translation.is_empty() {
        return plain;
    }
    let inner = if !tags.leading.is_empty() || !tags.trailing.is_empty() {
        if translation.len() < tags.leading.len() + tags.trailing.len()
            || !translation.starts_with(&tags.leading)
            || !translation.ends_with(&tags.trailing)
        {
            return TranslationDraft {
                body: translation.to_vec(),
                placements: Vec::new(),
                carried: false,
            };
        }
        &translation[tags.leading.len()..translation.len() - tags.trailing.len()]
    } else {
        translation
    };
    plain.body = inner.to_vec();
    if tags.runs.is_empty() || inner.len() > MAX_TAG_TRANSFER_UNITS {
        return plain;
    }
    let tokens = tokenize(inner);
    let tag_count: usize = tokens.pieces.iter().map(|p| p.tags.len()).sum();
    if tokens.malformed || tag_count > MAX_TAG_TRANSFER_TAGS {
        return plain;
    }

    let mut segments: Vec<Segment> = Vec::new();
    let mut state = tags.base.clone();
    let mut at_text = state.clone();
    let mut deviated = false;
    let mut budget = Budget::new();
    for piece in &tokens.pieces {
        if piece.block {
            for tag in &piece.tags {
                if !budget.spend(apply_tag(
                    &mut state,
                    tag,
                    &tags.defaults,
                    &tags.named,
                    None,
                )) {
                    return plain;
                }
                if !deviated && !segments.is_empty() && changes_state(tag) {
                    if !budget.spend(units_of(&state)) {
                        return plain;
                    }
                    deviated = state != at_text;
                }
            }
        } else {
            let diff = differences(&state, &tags.base);
            let cost = units_of(&diff) + units_of(&state);
            segments.push(Segment {
                raw_start: piece.raw_start,
                raw_end: piece.raw_end,
                order: 0,
                differs: diff,
                visible: true,
                after_boundary: deviated,
            });
            deviated = false;
            at_text = state.clone();
            if !budget.spend(cost) {
                return plain;
            }
        }
    }

    let mut labels = vec![0i32; segments.len()];
    let mut used = vec![false; tags.runs.len()];
    let groups = groups_of(&segments);
    for &group in &groups {
        let mut label = -1i32;
        for (r, run) in tags.runs.iter().enumerate() {
            if used[r] {
                continue;
            }
            if !budget.spend(units_of(&run.differs) + 1) {
                return plain;
            }
            if run.differs == segments[group.first].differs {
                used[r] = true;
                label = run.number;
                break;
            }
        }
        for slot in &mut labels[group.first..=group.last] {
            *slot = label;
        }
    }

    let mut under = labels.clone();
    for &group in &groups {
        if under[group.first] != -1 || segments[group.first].differs.is_empty() {
            continue;
        }
        let differs = &segments[group.first].differs;
        for (r, run) in tags.runs.iter().enumerate() {
            if used[r] {
                continue;
            }
            if !budget.spend(units_of(&run.differs) + 1) {
                return plain;
            }
            let within = run.differs.iter().all(|(k, v)| differs.get(k) == Some(v));
            if within {
                used[r] = true;
                for slot in &mut under[group.first..=group.last] {
                    *slot = run.number;
                }
                break;
            }
        }
    }

    let try_read = |run_of: &[i32]| -> Option<TranslationDraft> {
        let mut draft = TranslationDraft::default();
        let mut boundary = Vec::new();
        let mut pending: Vec<&Piece> = Vec::new();
        let settle = |before_raw: i32,
                      after_raw: i32,
                      at_end: bool,
                      draft: &mut TranslationDraft,
                      boundary: &mut Vec<usize>,
                      pending: &mut Vec<&Piece>|
         -> bool {
            let before = before_raw.max(0);
            let after = after_raw.max(0);
            let mut expected = if before != after {
                transition(tags, before, after, at_end)
            } else {
                Vec::new()
            };
            if at_end && before != after {
                let inside = transition(tags, before, after, false);
                for block in pending.iter().take(pending.len().saturating_sub(1)) {
                    let raw = &inner[block.raw_start..block.raw_end];
                    if raw.len() >= 2 && raw[1..raw.len() - 1] == inside {
                        expected = inside;
                        break;
                    }
                }
            }
            let mut found = expected.is_empty();
            let mut at = draft.body.len();
            for block in pending.iter() {
                let raw = &inner[block.raw_start..block.raw_end];
                if !found && raw.len() >= 2 && raw[1..raw.len() - 1] == expected {
                    found = true;
                    at = draft.body.len();
                    continue;
                }
                draft.body.extend_from_slice(raw);
            }
            boundary.push(at);
            pending.clear();
            found
        };

        let mut previous = 0i32;
        let mut s = 0usize;
        for piece in &tokens.pieces {
            if piece.block {
                pending.push(piece);
                continue;
            }
            if !settle(
                previous,
                run_of[s],
                false,
                &mut draft,
                &mut boundary,
                &mut pending,
            ) {
                return None;
            }
            draft
                .body
                .extend_from_slice(&inner[piece.raw_start..piece.raw_end]);
            previous = run_of[s];
            s += 1;
        }
        if !settle(previous, 0, true, &mut draft, &mut boundary, &mut pending) {
            return None;
        }
        for &group in &groups {
            if run_of[group.first] > 0 {
                draft.placements.push(RunPlacement {
                    start: boundary[group.first],
                    end: boundary[group.last + 1],
                    run: run_of[group.first],
                });
            }
        }
        if compose_translation(tags, &draft, None) != translation {
            return None;
        }
        Some(draft)
    };

    if !order.is_empty() {
        let mut hinted = vec![0i32; segments.len()];
        let mut taken = vec![false; tags.runs.len()];
        let mut next = 0usize;
        for &group in &groups {
            let differs = &segments[group.first].differs;
            if differs.is_empty() {
                continue;
            }
            let mut label = -1i32;
            if next < order.len()
                && let Some(run) = run_at(tags, order[next])
                && !taken[(run.number - 1) as usize]
            {
                if !budget.spend(units_of(&run.differs) + 1) {
                    return plain;
                }
                let within = run.differs.iter().all(|(k, v)| differs.get(k) == Some(v));
                if within {
                    taken[(run.number - 1) as usize] = true;
                    label = run.number;
                    next += 1;
                }
            }
            for slot in &mut hinted[group.first..=group.last] {
                *slot = label;
            }
        }
        if next == order.len()
            && let Some(draft) = try_read(&hinted)
        {
            return draft;
        }
    }

    if under != labels
        && let Some(draft) = try_read(&under)
    {
        return draft;
    }
    try_read(&labels).unwrap_or(plain)
}

struct Drawn {
    raw_start: usize,
    text_start: usize,
    text_end: usize,
    state: TagState,
}

fn drawn_text(tags: &OriginalTags, raw: &[u16], budget: &mut Budget) -> Option<Vec<Drawn>> {
    let tokens = tokenize(raw);
    if tokens.malformed {
        return None;
    }
    let mut out = Vec::new();
    let mut state = tags.base.clone();
    let mut text = 0usize;
    for piece in &tokens.pieces {
        if piece.block {
            for tag in &piece.tags {
                if !budget.spend(apply_tag(
                    &mut state,
                    tag,
                    &tags.defaults,
                    &tags.named,
                    None,
                )) {
                    return None;
                }
            }
            continue;
        }
        if !budget.spend(units_of(&state) + 1) {
            return None;
        }
        let units = piece.raw_end - piece.raw_start;
        out.push(Drawn {
            raw_start: piece.raw_start,
            text_start: text,
            text_end: text + units,
            state: state.clone(),
        });
        text += units;
    }
    Some(out)
}

/// Checks whether the composed translation preserves the draft body's own formatting with placed runs overlaid.
pub fn keeps_own_formatting(tags: &OriginalTags, draft: &TranslationDraft) -> bool {
    if !draft.body.contains(&u16::from(b'{')) {
        return true;
    }
    let mut alone_draft = draft.clone();
    alone_draft.carried = false;
    let mut budget = Budget::new();
    let Some(own) = drawn_text(tags, &draft.body, &mut budget) else {
        return false;
    };
    let composed_text = compose_translation(tags, &alone_draft, None);
    let Some(composed) = drawn_text(tags, &composed_text, &mut budget) else {
        return false;
    };
    let total = own.last().map_or(0, |d| d.text_end);
    if composed.last().map_or(0, |d| d.text_end) != total {
        return false;
    }
    let text_at = |raw: usize| -> usize {
        for d in &own {
            if raw <= d.raw_start {
                return d.text_start;
            }
            if raw < d.raw_start + (d.text_end - d.text_start) {
                return d.text_start + (raw - d.raw_start);
            }
        }
        total
    };
    struct Placed<'a> {
        start: usize,
        end: usize,
        run: Option<&'a TagRun>,
    }
    let mut placed = Vec::new();
    let mut cuts = BTreeSet::new();
    for p in valid_placements(tags, draft) {
        let start = text_at(p.start);
        let end = text_at(p.end);
        placed.push(Placed {
            start,
            end,
            run: run_at(tags, p.run),
        });
        cuts.insert(start);
        cuts.insert(end);
    }
    for d in own.iter().chain(composed.iter()) {
        cuts.insert(d.text_start);
    }
    cuts.insert(total);
    let mut o = 0usize;
    let mut c = 0usize;
    let mut r = 0usize;
    let mut from = 0usize;
    for to in cuts {
        if to <= from {
            continue;
        }
        while o + 1 < own.len() && own[o].text_end <= from {
            o += 1;
        }
        while c + 1 < composed.len() && composed[c].text_end <= from {
            c += 1;
        }
        while r < placed.len() && placed[r].end <= from {
            r += 1;
        }
        let mut expected = own[o].state.clone();
        if r < placed.len()
            && placed[r].start <= from
            && let Some(run) = placed[r].run
        {
            for (component, value) in &run.differs {
                if value.is_empty() {
                    expected.remove(component);
                } else {
                    expected.insert(component.clone(), value.clone());
                }
            }
        }
        let drawn_state = &composed[c].state;
        if !budget.spend(units_of(&expected) + units_of(drawn_state) + 1) {
            return false;
        }
        if differences(&expected, &tags.base) != differences(drawn_state, &tags.base) {
            return false;
        }
        from = to;
    }
    true
}

/// Shifts placements after replacing UTF-16 `[start, end)` in the body with `inserted` units.
pub fn shift_placements(
    placements: &mut Vec<RunPlacement>,
    start: usize,
    end: usize,
    inserted: usize,
) {
    let moved = |x: usize| {
        if x <= start {
            x
        } else if x >= end {
            x - (end - start) + inserted
        } else {
            start + inserted
        }
    };
    for p in placements.iter_mut() {
        p.start = moved(p.start);
        p.end = moved(p.end);
    }
    placements.retain(|p| p.start < p.end);
}

/// Places or toggles `run` over UTF-16 `[start, end)`, trimming overlapping runs.
pub fn place_run(placements: &mut Vec<RunPlacement>, start: usize, end: usize, run: i32) -> bool {
    if start >= end {
        return false;
    }
    let placed = RunPlacement { start, end, run };
    let before = placements.len();
    placements.retain(|&p| p != placed);
    if placements.len() < before {
        return true;
    }
    placements.retain(|p| !(p.run == run || (p.start >= start && p.end <= end)));
    for p in placements.iter_mut() {
        if p.end <= start || p.start >= end {
            continue;
        }
        if p.start < start && p.end > end {
            if start - p.start >= p.end - end {
                p.end = start;
            } else {
                p.start = end;
            }
        } else if p.start < start {
            p.end = start;
        } else {
            p.start = end;
        }
    }
    placements.push(placed);
    placements.sort_by_key(|p| p.start);
    true
}

fn is_placed(placements: &[RunPlacement], run: i32) -> bool {
    placements.iter().any(|p| p.run == run)
}

/// Returns the lowest-numbered unplaced run in `tags`, or `0` when all are placed.
pub fn next_unplaced_run(tags: &OriginalTags, placements: &[RunPlacement]) -> i32 {
    for run in &tags.runs {
        if !is_placed(placements, run.number) {
            return run.number;
        }
    }
    0
}

/// Returns the first run setting `property` (`"i"`, `"b"`, `"u"`), preferring unplaced ones, or `0`.
pub fn run_with_property(
    tags: &OriginalTags,
    placements: &[RunPlacement],
    property: &[u16],
) -> i32 {
    let mut placed = 0;
    for run in &tags.runs {
        if !run.differs.contains_key(property) {
            continue;
        }
        if !is_placed(placements, run.number) {
            return run.number;
        }
        if placed == 0 {
            placed = run.number;
        }
    }
    placed
}

/// Suggests placements for unplaced runs whose text appears once as a whole word outside placements.
pub fn suggest_placements(tags: &OriginalTags, draft: &TranslationDraft) -> Vec<RunPlacement> {
    let mut out = Vec::new();
    if draft.body.len() > MAX_TAG_TRANSFER_UNITS || tokenize(&draft.body).malformed {
        return out;
    }
    let proj = project(&to_utf8(&draft.body));
    let text = to_utf16(&proj.text);
    let is_word = |at: usize, len: usize| -> bool {
        let needle = &text[at..at + len];
        if at > 0 && is_word_unit(text[at - 1]) && is_word_unit(needle[0]) {
            return false;
        }
        let after = at + len;
        !(after < text.len() && is_word_unit(text[after]) && is_word_unit(needle[len - 1]))
    };
    let overlaps = |list: &[RunPlacement], p: RunPlacement| -> bool {
        list.iter()
            .any(|q| p.run != q.run && p.start < q.end && q.start < p.end)
    };
    for run in &tags.runs {
        if run.text.is_empty() || is_placed(&draft.placements, run.number) {
            continue;
        }
        let mut found = None;
        let mut count = 0usize;
        if run.text.len() <= text.len() {
            for at in 0..=text.len() - run.text.len() {
                if text[at..at + run.text.len()] == run.text[..] && is_word(at, run.text.len()) {
                    found = Some(at);
                    count += 1;
                }
            }
        }
        if count != 1 {
            continue;
        }
        let at = found.unwrap();
        let p = RunPlacement {
            start: raw_offset(&proj, at, true),
            end: raw_offset(&proj, at + run.text.len(), false),
            run: run.number,
        };
        let crosses_tags = p.start < p.end && draft.body[p.start..p.end].contains(&u16::from(b'{'));
        if p.start < p.end && !crosses_tags && !overlaps(&draft.placements, p) {
            out.push(p);
        }
    }
    let candidates = out.clone();
    out.retain(|&p| !overlaps(&candidates, p));
    out.sort_by_key(|p| p.start);
    out
}

/// Maps each run in `before` (index `run - 1`) to its matching run number in `now`, or `0`.
pub fn match_runs(before: &OriginalTags, now: &OriginalTags) -> Vec<i32> {
    let mut out = vec![0i32; before.runs.len()];
    let mut taken = vec![false; now.runs.len()];
    for i in 0..before.runs.len().min(now.runs.len()) {
        if now.runs[i].differs == before.runs[i].differs && now.runs[i].text == before.runs[i].text
        {
            taken[i] = true;
            out[i] = now.runs[i].number;
        }
    }
    for (i, run) in before.runs.iter().enumerate() {
        if out[i] != 0 {
            continue;
        }
        for (j, cand) in now.runs.iter().enumerate() {
            if !taken[j] && cand.differs == run.differs && cand.text == run.text {
                taken[j] = true;
                out[i] = cand.number;
                break;
            }
        }
    }
    if before.runs.len() == now.runs.len() {
        for i in 0..before.runs.len() {
            if out[i] == 0
                && !taken[i]
                && (now.runs[i].differs == before.runs[i].differs
                    || now.runs[i].text == before.runs[i].text)
            {
                taken[i] = true;
                out[i] = now.runs[i].number;
            }
        }
    }
    out
}

/// Returns run numbers in text order as [`compose_translation`] writes them.
pub fn run_order(placements: &[RunPlacement]) -> Vec<i32> {
    let mut sorted = placements.to_vec();
    sorted.sort_by_key(|p| p.start);
    sorted.into_iter().map(|p| p.run).collect()
}

/// Restores equal-formatting run numbers from `order` where each entry matches the same formatting.
pub fn relabel_runs(tags: &OriginalTags, draft: &mut TranslationDraft, order: &[i32]) {
    let mut sorted = draft.placements.clone();
    sorted.sort_by_key(|p| p.start);
    if order.len() != sorted.len() {
        return;
    }
    let mut seen = BTreeSet::new();
    for (p, &chosen_num) in sorted.iter().zip(order.iter()) {
        let Some(read) = run_at(tags, p.run) else {
            return;
        };
        let Some(chosen) = run_at(tags, chosen_num) else {
            return;
        };
        if read.differs != chosen.differs || !seen.insert(chosen_num) {
            return;
        }
    }
    for (p, &chosen_num) in sorted.iter_mut().zip(order.iter()) {
        p.run = chosen_num;
    }
    draft.placements = sorted;
}

/// Returns whether every run in `runs` round-trips cleanly and keeps the body's own formatting.
pub fn placement_holds(tags: &OriginalTags, draft: &TranslationDraft, runs: &[i32]) -> bool {
    let order = run_order(&draft.placements);
    let mut back = read_translation(tags, &compose_translation(tags, draft, None), &order);
    relabel_runs(tags, &mut back, &order);
    if back.body != draft.body {
        return false;
    }
    for &run in runs {
        let placed = draft.placements.iter().find(|p| p.run == run);
        let read = back.placements.iter().find(|p| p.run == run);
        let (Some(p), Some(r)) = (placed, read) else {
            return false;
        };
        if r.start != p.start || r.end != p.end {
            return false;
        }
    }
    keeps_own_formatting(tags, draft)
}

/// Drops placements that no longer hold after an edit to the draft body.
pub fn keep_held_placements(tags: &OriginalTags, draft: &mut TranslationDraft) {
    if placement_holds(tags, draft, &run_order(&draft.placements)) {
        return;
    }
    let mut placements = std::mem::take(&mut draft.placements);
    placements.sort_by_key(|p| p.start);
    let mut runs = Vec::new();
    for p in placements {
        draft.placements.push(p);
        runs.push(p.run);
        if !placement_holds(tags, draft, &runs) {
            draft.placements.pop();
            runs.pop();
        }
    }
}

/// Returns whether a non-empty carried `translation` leaves at least one run in `tags` unplaced.
pub fn has_unplaced_runs(tags: &OriginalTags, translation: &[u16]) -> bool {
    if translation.is_empty() || tags.runs.is_empty() || translation.len() > MAX_TAG_TRANSFER_UNITS
    {
        return false;
    }
    let draft = read_translation(tags, translation, &[]);
    draft.carried && next_unplaced_run(tags, &draft.placements) != 0
}

/// Reads `translation` using `order` and relabels equal-formatting runs accordingly.
pub fn read_translation_in_order(
    tags: &OriginalTags,
    translation: &[u16],
    order: &[i32],
) -> TranslationDraft {
    let mut draft = read_translation(tags, translation, order);
    relabel_runs(tags, &mut draft, order);
    draft
}

fn translation_hash(translation: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in translation.bytes() {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Encodes `_hikari_tm_order` extradata value when `order` changes how `translation` reads back.
pub fn run_order_value(tags: &OriginalTags, translation: &str, order: &[i32]) -> Option<String> {
    let text = to_utf16(translation);
    if order.is_empty()
        || read_translation_in_order(tags, &text, order).placements
            == read_translation(tags, &text, &[]).placements
    {
        return None;
    }
    let mut value = format!("1;{};", translation_hash(translation));
    for (i, &run) in order.iter().enumerate() {
        if i > 0 {
            value.push(',');
        }
        value.push_str(&run.to_string());
    }
    Some(value)
}

/// Decodes a saved `_hikari_tm_order` value if its version, hash, and run list are valid.
pub fn saved_run_order(value: &str, translation: &str) -> Option<Vec<i32>> {
    let prefix = format!("1;{};", translation_hash(translation));
    let list = value.strip_prefix(&prefix)?;
    if list.is_empty() {
        return None;
    }
    let mut order = Vec::new();
    for item in list.split(',') {
        if item.is_empty() {
            return None;
        }
        let run: i32 = item.parse().ok()?;
        if run < 1 {
            return None;
        }
        order.push(run);
    }
    Some(order)
}
