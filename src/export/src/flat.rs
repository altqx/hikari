use std::collections::BTreeMap;

use hikari_document::SubtitleDocument;
use hikari_subtitle::{Colour, IntField, Line, StyleValues};

use crate::export::ExportLoss;

pub const WHITE: u32 = 0xFFFFFF;

pub type StyleMap = BTreeMap<Vec<u8>, StyleValues>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub italic: bool,
    pub bold: bool,
    pub underline: bool,
    pub strike: bool,
    pub colour: u32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            italic: false,
            bold: false,
            underline: false,
            strike: false,
            colour: WHITE,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: Vec<u8>,
    pub look: Look,
    pub syllable_us: i64,
}

pub type Row = Vec<Piece>;

#[derive(Clone)]
pub struct Flat<'a> {
    pub line: &'a Line,
    pub order: usize,
    pub start_us: i64,
    pub end_us: i64,
    pub rows: Vec<Row>,
    pub style: Option<&'a StyleValues>,
    pub alignment: i32,
    pub pos: Option<(f64, f64)>,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub dropped: u32,
    pub colour_tag: bool,
    pub formatting_tag: bool,
    pub strike_tag: bool,
    pub karaoke: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PlayRes {
    pub x: f64,
    pub y: f64,
}

impl Default for PlayRes {
    fn default() -> Self {
        Self { x: 384.0, y: 288.0 }
    }
}

const TAGS: [&[u8]; 53] = [
    b"xbord", b"ybord", b"xshad", b"yshad", b"fscx", b"fscy", b"fsp", b"fs", b"fn", b"fade",
    b"fad", b"fax", b"fay", b"frx", b"fry", b"frz", b"fr", b"fe", b"alpha", b"an", b"a", b"1c",
    b"2c", b"3c", b"4c", b"1a", b"2a", b"3a", b"4a", b"clip", b"c", b"iclip", b"i", b"blur",
    b"bord", b"be", b"b", b"kf", b"ko", b"kt", b"k", b"K", b"move", b"org", b"pos", b"p", b"q",
    b"r", b"shad", b"s", b"t", b"u", b"pbo",
];

fn trimmed(mut s: &[u8]) -> &[u8] {
    while matches!(s.first(), Some(b' ' | b'\t')) {
        s = &s[1..];
    }
    while matches!(s.last(), Some(b' ' | b'\t')) {
        s = &s[..s.len() - 1];
    }
    s
}

fn trimmed_start(mut s: &[u8]) -> &[u8] {
    while matches!(s.first(), Some(b' ' | b'\t')) {
        s = &s[1..];
    }
    s
}

fn ass_colour(mut s: &[u8]) -> u32 {
    s = trimmed(s);
    while matches!(s.first(), Some(b'&' | b'H' | b'h')) {
        s = &s[1..];
    }
    let mut v = 0u32;
    for &b in s {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            _ => break,
        };
        v = v.wrapping_shl(4) | d;
    }
    ((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF)
}

fn arguments(mut args: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    args = trimmed(args);
    if let Some(rest) = args.strip_prefix(b"(") {
        args = rest;
    }
    if let Some(close) = args.iter().position(|&b| b == b')') {
        args = &args[..close];
    }
    while !args.is_empty() {
        let (part, next) = match args.iter().position(|&b| b == b',') {
            Some(pos) => (&args[..pos], &args[pos + 1..]),
            None => (args, &[][..]),
        };
        out.push(leading_double(part));
        args = next;
    }
    out
}

fn scrolling(effect: &[u8]) -> bool {
    let starts = |word: &[u8]| {
        effect.len() >= word.len()
            && effect[..word.len()]
                .iter()
                .zip(word)
                .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    };
    starts(b"banner;") || starts(b"scroll up;") || starts(b"scroll down;")
}

pub fn leading_int(mut s: &[u8]) -> i64 {
    s = trimmed(s);
    if let Some(rest) = s.strip_prefix(b"+") {
        s = rest;
    }
    let neg = if let Some(rest) = s.strip_prefix(b"-") {
        s = rest;
        true
    } else {
        false
    };
    let n = s.iter().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 {
        return 0;
    }
    let Ok(text) = std::str::from_utf8(&s[..n]) else {
        return 0;
    };
    let Ok(val) = text.parse::<i64>() else {
        return 0;
    };
    if neg { -val } else { val }
}

pub fn leading_double(mut s: &[u8]) -> f64 {
    s = trimmed(s);
    if let Some(rest) = s.strip_prefix(b"+") {
        s = rest;
    }
    let mut i = 0usize;
    if s.get(i) == Some(&b'-') {
        i += 1;
    }
    let start_digits = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    let has_int = i > start_digits;
    let mut has_frac = false;
    if s.get(i) == Some(&b'.') {
        let dot = i;
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        has_frac = i > dot + 1;
    }
    if !has_int && !has_frac {
        return 0.0;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let exp_start = i;
        i += 1;
        if matches!(s.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let d_start = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i == d_start {
            i = exp_start;
        }
    }
    let Ok(text) = std::str::from_utf8(&s[..i]) else {
        return 0.0;
    };
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => v,
        _ => 0.0,
    }
}

pub fn rgb_of(c: Colour) -> u32 {
    (((c.r & 0xFF) as u32) << 16) | (((c.g & 0xFF) as u32) << 8) | ((c.b & 0xFF) as u32)
}

pub fn look_of(style: Option<&StyleValues>) -> Look {
    let Some(style) = style else {
        return Look::default();
    };
    Look {
        italic: style.italic,
        bold: style.bold,
        underline: style.underline,
        strike: style.strike_out,
        colour: rgb_of(style.primary),
    }
}

pub fn play_res(document: &SubtitleDocument) -> PlayRes {
    let read = |key: &[u8]| document.script_info(key).map_or(0, leading_int);
    let mut x = read(b"PlayResX");
    let mut y = read(b"PlayResY");
    if x <= 0 && y <= 0 {
        return PlayRes::default();
    }
    if x <= 0 {
        x = if y == 1024 { 1280 } else { y * 4 / 3 };
    }
    if y <= 0 {
        y = if x == 1280 { 1024 } else { x * 3 / 4 };
    }
    PlayRes {
        x: x as f64,
        y: y as f64,
    }
}

pub struct Flattener<'a> {
    styles: &'a StyleMap,
    soft_breaks: bool,
}

struct FlattenState {
    base: Look,
    look: Look,
    drawing: bool,
    karaoke_us: i64,
    syllable: i64,
    alignment_set: bool,
    pos_set: bool,
    rows: Vec<Row>,
}

impl<'a> Flattener<'a> {
    pub fn new(styles: &'a StyleMap, soft_breaks: bool) -> Self {
        Self {
            styles,
            soft_breaks,
        }
    }

    fn style_named(&self, name: &[u8]) -> Option<&'a StyleValues> {
        self.styles
            .get(name)
            .or_else(|| self.styles.get(b"Default".as_slice()))
    }

    pub fn flatten(&self, line: &'a Line, order: usize) -> Flat<'a> {
        let style = self.style_named(&line.style);
        let base = look_of(style);
        let alignment = style
            .map(|s| {
                let a = leading_int(&s.alignment);
                if (1..=9).contains(&a) { a as i32 } else { 2 }
            })
            .unwrap_or(2);
        let margin = |own: &IntField, styled: Option<&[u8]>| -> i32 {
            if own.value != 0 {
                own.value as i32
            } else {
                styled.map_or(0, leading_int) as i32
            }
        };
        let mut flat = Flat {
            line,
            order,
            start_us: line.start.value.microseconds().max(0),
            end_us: line.end.value.microseconds().max(0),
            rows: Vec::new(),
            style,
            alignment,
            pos: None,
            margin_l: margin(&line.margin_left, style.map(|s| s.margin_left.as_slice())),
            margin_r: margin(&line.margin_right, style.map(|s| s.margin_right.as_slice())),
            margin_v: margin(
                &line.margin_vertical,
                style.map(|s| s.margin_vertical.as_slice()),
            ),
            dropped: if scrolling(&line.effect) {
                ExportLoss::Effect.bit()
            } else {
                0
            },
            colour_tag: false,
            formatting_tag: false,
            strike_tag: false,
            karaoke: false,
        };
        let mut state = FlattenState {
            base,
            look: base,
            drawing: false,
            karaoke_us: 0,
            syllable: -1,
            alignment_set: false,
            pos_set: false,
            rows: vec![Vec::new()],
        };
        self.read(&line.text, &mut flat, &mut state);
        flat.rows = finish_rows(state.rows);
        flat
    }

    fn read(&self, text: &[u8], flat: &mut Flat<'a>, state: &mut FlattenState) {
        let mut run = Vec::new();
        let mut i = 0usize;
        while i < text.len() {
            let c = text[i];
            if c == b'{'
                && let Some(rel) = text[i + 1..].iter().position(|&b| b == b'}')
            {
                let close = i + 1 + rel;
                flush_run(&mut run, state);
                self.block(&text[i + 1..close], flat, state);
                i = close + 1;
                continue;
            }
            if c == b'\\' && i + 1 < text.len() {
                let next = text[i + 1];
                if next == b'N' || (next == b'n' && self.soft_breaks) {
                    flush_run(&mut run, state);
                    if !state.drawing {
                        state.rows.push(Vec::new());
                    }
                    i += 2;
                    continue;
                }
                if next == b'n' {
                    run.push(b' ');
                    i += 2;
                    continue;
                }
                if next == b'h' {
                    run.extend_from_slice("\u{00A0}".as_bytes());
                    i += 2;
                    continue;
                }
            }
            run.push(c);
            i += 1;
        }
        flush_run(&mut run, state);
    }

    fn block(&self, block: &[u8], flat: &mut Flat<'a>, state: &mut FlattenState) {
        let Some(mut i) = block.iter().position(|&b| b == b'\\') else {
            return;
        };
        while i < block.len() {
            let mut end = i + 1;
            let mut depth = 0i32;
            while end < block.len() && (depth > 0 || block[end] != b'\\') {
                if block[end] == b'(' {
                    depth += 1;
                } else if block[end] == b')' && depth > 0 {
                    depth -= 1;
                }
                end += 1;
            }
            self.tag(&block[i + 1..end], flat, state);
            i = end;
        }
    }

    fn tag(&self, token: &[u8], flat: &mut Flat<'a>, state: &mut FlattenState) {
        let Some(&name) = TAGS.iter().find(|&&n| token.starts_with(n)) else {
            return;
        };
        let arg = &token[name.len()..];
        let empty = trimmed(arg).is_empty();
        match name {
            b"i" => {
                state.look.italic = if empty {
                    state.base.italic
                } else {
                    leading_int(arg) != 0
                };
                flat.formatting_tag = true;
            }
            b"b" => {
                let v = leading_int(arg);
                state.look.bold = if empty {
                    state.base.bold
                } else {
                    v == 1 || v >= 600
                };
                flat.formatting_tag = true;
            }
            b"u" => {
                state.look.underline = if empty {
                    state.base.underline
                } else {
                    leading_int(arg) != 0
                };
                flat.formatting_tag = true;
            }
            b"s" => {
                state.look.strike = if empty {
                    state.base.strike
                } else {
                    leading_int(arg) != 0
                };
                flat.formatting_tag = true;
                flat.strike_tag = true;
            }
            b"c" | b"1c" => {
                state.look.colour = if empty {
                    state.base.colour
                } else {
                    ass_colour(arg)
                };
                flat.colour_tag = true;
            }
            b"r" => {
                let style = trimmed(arg);
                if style.is_empty() {
                    state.look = state.base;
                } else if let Some(s) = self.styles.get(style) {
                    state.look = look_of(Some(s));
                } else {
                    state.look = state.base;
                }
            }
            b"an" | b"a" => {
                let mut v = leading_int(arg) as i32;
                if name == b"a" {
                    let h = v & 3;
                    v = if h == 0 {
                        0
                    } else {
                        h + if (v & 4) != 0 {
                            6
                        } else if (v & 8) != 0 {
                            3
                        } else {
                            0
                        }
                    };
                }
                if !state.alignment_set && (1..=9).contains(&v) {
                    flat.alignment = v;
                    state.alignment_set = true;
                }
            }
            b"pos" | b"move" => {
                let args = arguments(arg);
                if name == b"move" {
                    flat.dropped |= ExportLoss::Movement.bit();
                }
                if !state.pos_set && args.len() >= 2 {
                    flat.pos = Some((args[0], args[1]));
                    state.pos_set = true;
                }
            }
            b"k" | b"K" | b"kf" | b"ko" => {
                state.syllable = state.karaoke_us;
                state.karaoke_us += leading_int(arg).max(0) * 10_000;
                flat.karaoke = true;
            }
            b"kt" => {
                state.karaoke_us = leading_int(arg).max(0) * 10_000;
                flat.karaoke = true;
            }
            b"p" => {
                state.drawing = leading_int(arg) > 0;
                if state.drawing {
                    flat.dropped |= ExportLoss::Drawing.bit();
                }
            }
            b"pbo" => {
                flat.dropped |= ExportLoss::Drawing.bit();
            }
            b"clip" | b"iclip" => {
                flat.dropped |= ExportLoss::Clip.bit();
            }
            b"t" => {
                flat.dropped |= ExportLoss::Transform.bit();
            }
            b"fad" | b"fade" => {
                flat.dropped |= ExportLoss::Fade.bit();
            }
            b"org" => {
                flat.dropped |= ExportLoss::Rotation.bit();
            }
            b"fax" | b"fay" | b"fr" | b"frx" | b"fry" | b"frz" => {
                if leading_double(arg) != 0.0 {
                    flat.dropped |= ExportLoss::Rotation.bit();
                }
            }
            b"fn" | b"fs" | b"fscx" | b"fscy" | b"fsp" => {
                flat.dropped |= ExportLoss::Font.bit();
            }
            b"q" | b"fe" => {}
            _ => {
                flat.dropped |= ExportLoss::Outline.bit();
            }
        }
    }
}

fn flush_run(run: &mut Vec<u8>, state: &mut FlattenState) {
    if run.is_empty() {
        return;
    }
    let text = std::mem::take(run);
    if state.drawing {
        return;
    }
    state.rows.last_mut().expect("row").push(Piece {
        text,
        look: state.look,
        syllable_us: state.syllable,
    });
    state.syllable = -1;
}

fn finish_rows(input: Vec<Row>) -> Vec<Row> {
    let mut rows = Vec::new();
    for row in input {
        let mut merged: Row = Vec::new();
        for piece in row {
            if let Some(last) = merged.last_mut()
                && last.look == piece.look
                && piece.syllable_us < 0
            {
                last.text.extend_from_slice(&piece.text);
            } else {
                merged.push(piece);
            }
        }
        while let Some(first) = merged.first_mut() {
            let lead = first.text.len() - trimmed_start(&first.text).len();
            if lead > 0 {
                first.text.drain(..lead);
            }
            if !first.text.is_empty() {
                break;
            }
            merged.remove(0);
        }
        while let Some(last) = merged.last_mut() {
            while matches!(last.text.last(), Some(b' ' | b'\t')) {
                last.text.pop();
            }
            if !last.text.is_empty() {
                break;
            }
            merged.pop();
        }
        if !merged.is_empty() {
            rows.push(merged);
        }
    }
    rows
}

pub fn positioned(f: &Flat<'_>) -> bool {
    f.pos.is_some() || f.alignment != 2
}

pub fn uniform_flag(row: &Row, get: impl Fn(Look) -> bool) -> bool {
    let first = get(row[0].look);
    row.iter().all(|p| get(p.look) == first)
}

pub fn uniform_colour(row: &Row) -> bool {
    let first = row[0].look.colour;
    row.iter().all(|p| p.look.colour == first)
}

pub fn rounded_div(value: i64, by: i64) -> i64 {
    (value + by / 2) / by
}

pub fn padded(v: i64, width: usize) -> Vec<u8> {
    format!("{v:0width$}").into_bytes()
}

pub fn clock(us: i64, hour_digits: usize, fraction: u8) -> Vec<u8> {
    let ms = rounded_div(us, 1_000);
    let mut out = padded(ms / 3_600_000, hour_digits);
    out.push(b':');
    out.extend_from_slice(&padded((ms / 60_000) % 60, 2));
    out.push(b':');
    out.extend_from_slice(&padded((ms / 1_000) % 60, 2));
    out.push(fraction);
    out.extend_from_slice(&padded(ms % 1_000, 3));
    out
}

pub fn decimal(v: f64) -> Vec<u8> {
    let mut s = format!("{v:.2}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" {
        return b"0".to_vec();
    }
    s.into_bytes()
}

pub fn hex(rgb: u32, upper: bool) -> Vec<u8> {
    if upper {
        format!("{rgb:06X}").into_bytes()
    } else {
        format!("{rgb:06x}").into_bytes()
    }
}

pub fn identifier_for(name: &[u8]) -> Vec<u8> {
    let mut id: Vec<u8> = name
        .iter()
        .map(|&c| {
            if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' {
                c
            } else {
                b'_'
            }
        })
        .collect();
    if id.is_empty() || id[0].is_ascii_digit() || id[0] == b'-' {
        id.insert(0, b's');
    }
    id
}

pub fn plain_row(row: &Row) -> Vec<u8> {
    let mut out = Vec::new();
    for p in row {
        out.extend_from_slice(&p.text);
    }
    out
}

pub fn joined_rows(
    f: &Flat<'_>,
    separator: &[u8],
    mut text: impl FnMut(&Row) -> Vec<u8>,
) -> Vec<u8> {
    let mut out = Vec::new();
    for (r, row) in f.rows.iter().enumerate() {
        if r > 0 {
            out.extend_from_slice(separator);
        }
        out.extend_from_slice(&text(row));
    }
    out
}
