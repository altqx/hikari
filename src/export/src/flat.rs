use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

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
pub struct Piece<'a> {
    pub text: Cow<'a, [u8]>,
    pub look: Look,
    pub syllable_us: i64,
}

pub type Row<'a> = Vec<Piece<'a>>;

#[derive(Clone)]
pub struct Flat<'a> {
    pub line: &'a Line,
    pub order: usize,
    pub start_us: i64,
    pub end_us: i64,
    pub rows: Vec<Row<'a>>,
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

fn match_tag(token: &[u8]) -> Option<&'static [u8]> {
    let candidates: &[&'static [u8]] = match *token.first()? {
        b'1' => &[b"1c", b"1a"],
        b'2' => &[b"2c", b"2a"],
        b'3' => &[b"3c", b"3a"],
        b'4' => &[b"4c", b"4a"],
        b'K' => &[b"K"],
        b'a' => &[b"alpha", b"an", b"a"],
        b'b' => &[b"blur", b"bord", b"be", b"b"],
        b'c' => &[b"clip", b"c"],
        b'f' => &[
            b"fscx", b"fscy", b"fsp", b"fs", b"fn", b"fade", b"fad", b"fax", b"fay", b"frx",
            b"fry", b"frz", b"fr", b"fe",
        ],
        b'i' => &[b"iclip", b"i"],
        b'k' => &[b"kf", b"ko", b"kt", b"k"],
        b'm' => &[b"move"],
        b'o' => &[b"org"],
        b'p' => &[b"pos", b"pbo", b"p"],
        b'q' => &[b"q"],
        b'r' => &[b"r"],
        b's' => &[b"shad", b"s"],
        b't' => &[b"t"],
        b'u' => &[b"u"],
        b'x' => &[b"xbord", b"xshad"],
        b'y' => &[b"ybord", b"yshad"],
        _ => return None,
    };
    candidates.iter().copied().find(|&n| token.starts_with(n))
}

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

fn arguments_pair(mut args: &[u8]) -> Option<(f64, f64)> {
    args = trimmed(args);
    if let Some(rest) = args.strip_prefix(b"(") {
        args = rest;
    }
    if let Some(close) = args.iter().position(|&b| b == b')') {
        args = &args[..close];
    }
    let comma = args.iter().position(|&b| b == b',')?;
    let first = leading_double(&args[..comma]);
    let rest = &args[comma + 1..];
    let second_part = match rest.iter().position(|&b| b == b',') {
        Some(pos) => &rest[..pos],
        None => rest,
    };
    Some((first, leading_double(second_part)))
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
    default_style: Option<&'a StyleValues>,
    default_look: Look,
    default_alignment: i32,
    default_margins: (i32, i32, i32),
    soft_breaks: bool,
}

struct FlattenState<'a> {
    base: Look,
    look: Look,
    drawing: bool,
    karaoke_us: i64,
    syllable: i64,
    alignment_set: bool,
    pos_set: bool,
    rows: Vec<Row<'a>>,
}

fn style_alignment(style: Option<&StyleValues>) -> i32 {
    style
        .map(|s| {
            let a = leading_int(&s.alignment);
            if (1..=9).contains(&a) { a as i32 } else { 2 }
        })
        .unwrap_or(2)
}

fn style_margins(style: Option<&StyleValues>) -> (i32, i32, i32) {
    match style {
        Some(s) => (
            leading_int(&s.margin_left) as i32,
            leading_int(&s.margin_right) as i32,
            leading_int(&s.margin_vertical) as i32,
        ),
        None => (0, 0, 0),
    }
}

impl<'a> Flattener<'a> {
    pub fn new(styles: &'a StyleMap, soft_breaks: bool) -> Self {
        let default_style = styles.get(b"Default".as_slice());
        Self {
            styles,
            default_style,
            default_look: look_of(default_style),
            default_alignment: style_alignment(default_style),
            default_margins: style_margins(default_style),
            soft_breaks,
        }
    }

    fn style_named(&self, name: &[u8]) -> Option<&'a StyleValues> {
        if name == b"Default" {
            return self.default_style;
        }
        self.styles.get(name).or(self.default_style)
    }

    pub fn flatten(&self, line: &'a Line, order: usize) -> Flat<'a> {
        let (style, base, alignment, (ml_s, mr_s, mv_s)) = if line.style.as_slice() == b"Default" {
            (
                self.default_style,
                self.default_look,
                self.default_alignment,
                self.default_margins,
            )
        } else {
            let style = self.style_named(&line.style);
            (
                style,
                look_of(style),
                style_alignment(style),
                style_margins(style),
            )
        };
        let margin = |own: &IntField, styled: i32| -> i32 {
            if own.value != 0 {
                own.value as i32
            } else {
                styled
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
            margin_l: margin(&line.margin_left, ml_s),
            margin_r: margin(&line.margin_right, mr_s),
            margin_v: margin(&line.margin_vertical, mv_s),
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
        let rows = vec![Vec::with_capacity(2)];
        let mut state = FlattenState {
            base,
            look: base,
            drawing: false,
            karaoke_us: 0,
            syllable: -1,
            alignment_set: false,
            pos_set: false,
            rows,
        };
        self.read(&line.text, &mut flat, &mut state);
        flat.rows = finish_rows(state.rows);
        flat
    }

    fn read(&self, text: &'a [u8], flat: &mut Flat<'a>, state: &mut FlattenState<'a>) {
        let mut run = Run::new(text);
        let mut i = 0usize;
        while i < text.len() {
            let start = i;
            while i < text.len() && text[i] != b'{' && text[i] != b'\\' {
                i += 1;
            }
            if i > start {
                if !state.drawing {
                    run.push_source(start..i);
                }
                if i >= text.len() {
                    break;
                }
            }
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
                    if !state.drawing {
                        run.push_bytes(b" ");
                    }
                    i += 2;
                    continue;
                }
                if next == b'h' {
                    if !state.drawing {
                        run.push_bytes("\u{00A0}".as_bytes());
                    }
                    i += 2;
                    continue;
                }
            }
            if !state.drawing {
                run.push_source(i..i + 1);
            }
            i += 1;
        }
        flush_run(&mut run, state);
    }

    fn block(&self, block: &[u8], flat: &mut Flat<'a>, state: &mut FlattenState<'a>) {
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

    fn tag(&self, token: &[u8], flat: &mut Flat<'a>, state: &mut FlattenState<'a>) {
        let Some(name) = match_tag(token) else {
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
                if name == b"move" {
                    flat.dropped |= ExportLoss::Movement.bit();
                }
                if !state.pos_set
                    && let Some(pair) = arguments_pair(arg)
                {
                    flat.pos = Some(pair);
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

struct Run<'a> {
    source: &'a [u8],
    span: Range<usize>,
    owned: Option<Vec<u8>>,
}

impl<'a> Run<'a> {
    fn new(source: &'a [u8]) -> Self {
        Self {
            source,
            span: 0..0,
            owned: None,
        }
    }

    fn push_source(&mut self, range: Range<usize>) {
        if let Some(owned) = &mut self.owned {
            owned.extend_from_slice(&self.source[range]);
        } else if self.span.is_empty() {
            self.span = range;
        } else if self.span.end == range.start {
            self.span.end = range.end;
        } else {
            let mut owned = self.source[self.span.clone()].to_vec();
            owned.extend_from_slice(&self.source[range]);
            self.owned = Some(owned);
        }
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        let span = self.span.clone();
        self.owned
            .get_or_insert_with(|| self.source[span].to_vec())
            .extend_from_slice(bytes);
    }

    fn take(&mut self) -> Option<Cow<'a, [u8]>> {
        let span = std::mem::replace(&mut self.span, 0..0);
        match self.owned.take() {
            Some(owned) if !owned.is_empty() => Some(Cow::Owned(owned)),
            Some(_) => None,
            None if span.is_empty() => None,
            None => Some(Cow::Borrowed(&self.source[span])),
        }
    }
}

fn flush_run<'a>(run: &mut Run<'a>, state: &mut FlattenState<'a>) {
    let Some(text) = run.take() else {
        return;
    };
    if state.drawing {
        return;
    }
    if let Some(last) = state.rows.last_mut() {
        last.push(Piece {
            text,
            look: state.look,
            syllable_us: state.syllable,
        });
    }
    state.syllable = -1;
}

fn trim_start_in_place(text: &mut Cow<'_, [u8]>) {
    let lead = text.len() - trimmed_start(text).len();
    if lead == 0 {
        return;
    }
    match text {
        Cow::Borrowed(s) => *s = &s[lead..],
        Cow::Owned(v) => {
            v.drain(..lead);
        }
    }
}

fn trim_end_in_place(text: &mut Cow<'_, [u8]>) {
    let mut keep = text.len();
    while keep > 0 && matches!(text[keep - 1], b' ' | b'\t') {
        keep -= 1;
    }
    match text {
        Cow::Borrowed(s) => *s = &s[..keep],
        Cow::Owned(v) => v.truncate(keep),
    }
}

fn finish_rows(mut input: Vec<Row<'_>>) -> Vec<Row<'_>> {
    input.retain_mut(|row| {
        if row.len() > 1 {
            let mut write = 0usize;
            for read in 0..row.len() {
                if write > 0 && row[write - 1].look == row[read].look && row[read].syllable_us < 0 {
                    let tail = std::mem::take(&mut row[read].text);
                    row[write - 1].text.to_mut().extend_from_slice(&tail);
                } else {
                    if write != read {
                        row.swap(write, read);
                    }
                    write += 1;
                }
            }
            row.truncate(write);
        }
        while let Some(first) = row.first_mut() {
            trim_start_in_place(&mut first.text);
            if !first.text.is_empty() {
                break;
            }
            row.remove(0);
        }
        while let Some(last) = row.last_mut() {
            trim_end_in_place(&mut last.text);
            if !last.text.is_empty() {
                break;
            }
            row.pop();
        }
        !row.is_empty()
    });
    input
}

pub fn positioned(f: &Flat<'_>) -> bool {
    f.pos.is_some() || f.alignment != 2
}

pub fn uniform_flag(row: &Row<'_>, get: impl Fn(Look) -> bool) -> bool {
    let first = get(row[0].look);
    row.iter().all(|p| get(p.look) == first)
}

pub fn uniform_colour(row: &Row<'_>) -> bool {
    let first = row[0].look.colour;
    row.iter().all(|p| p.look.colour == first)
}

pub fn rounded_div(value: i64, by: i64) -> i64 {
    (value + by / 2) / by
}

pub fn push_usize(out: &mut Vec<u8>, mut v: usize) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[i..]);
}

pub fn push_i32(out: &mut Vec<u8>, v: i32) {
    if v < 0 {
        out.push(b'-');
    }
    push_usize(out, v.unsigned_abs() as usize);
}

fn push_padded_u64(out: &mut Vec<u8>, mut v: u64, width: usize) {
    let mut buf = [b'0'; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    let digits = buf.len() - i;
    if digits < width {
        let start = buf.len().saturating_sub(width);
        out.extend_from_slice(&buf[start..]);
    } else {
        out.extend_from_slice(&buf[i..]);
    }
}

pub fn push_clock(out: &mut Vec<u8>, us: i64, hour_digits: usize, fraction: u8) {
    let ms = rounded_div(us, 1_000).max(0) as u64;
    let hours = ms / 3_600_000;
    let mins = (ms / 60_000) % 60;
    let secs = (ms / 1_000) % 60;
    let rem_ms = ms % 1_000;
    push_padded_u64(out, hours, hour_digits);
    out.push(b':');
    out.push(b'0' + (mins / 10) as u8);
    out.push(b'0' + (mins % 10) as u8);
    out.push(b':');
    out.push(b'0' + (secs / 10) as u8);
    out.push(b'0' + (secs % 10) as u8);
    out.push(fraction);
    out.push(b'0' + (rem_ms / 100) as u8);
    out.push(b'0' + ((rem_ms / 10) % 10) as u8);
    out.push(b'0' + (rem_ms % 10) as u8);
}

pub fn push_hex_upper(out: &mut Vec<u8>, rgb: u32) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = [
        HEX[((rgb >> 20) & 0xF) as usize],
        HEX[((rgb >> 16) & 0xF) as usize],
        HEX[((rgb >> 12) & 0xF) as usize],
        HEX[((rgb >> 8) & 0xF) as usize],
        HEX[((rgb >> 4) & 0xF) as usize],
        HEX[(rgb & 0xF) as usize],
    ];
    out.extend_from_slice(&bytes);
}

pub fn padded(v: i64, width: usize) -> Vec<u8> {
    format!("{v:0width$}").into_bytes()
}

pub fn clock(us: i64, hour_digits: usize, fraction: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(hour_digits + 10);
    push_clock(&mut out, us, hour_digits, fraction);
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

pub fn plain_row(row: &Row<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    for p in row {
        out.extend_from_slice(&p.text);
    }
    out
}

pub fn joined_rows(
    f: &Flat<'_>,
    separator: &[u8],
    mut text: impl FnMut(&Row<'_>) -> Vec<u8>,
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
