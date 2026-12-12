use hikari_seams::TextMeasureStyle;
use hikari_subtitle::{Document, LinePayload, Record, SectionKind};

use crate::format::{atoi_bytes, parse_c_double};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colour {
    pub r: i64,
    pub g: i64,
    pub b: i64,
    pub a: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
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
    pub complete: bool,
}

impl Default for StyleValues {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            fontname: Vec::new(),
            fontsize: Vec::new(),
            primary: Colour::default(),
            secondary: Colour::default(),
            outline: Colour::default(),
            back: Colour::default(),
            bold: false,
            italic: false,
            underline: false,
            strike_out: false,
            scale_x: Vec::new(),
            scale_y: Vec::new(),
            spacing: Vec::new(),
            angle: Vec::new(),
            border_style: 1,
            outline_width: Vec::new(),
            shadow: Vec::new(),
            alignment: Vec::new(),
            margin_left: Vec::new(),
            margin_right: Vec::new(),
            margin_vertical: Vec::new(),
            encoding: Vec::new(),
            complete: false,
        }
    }
}

impl StyleValues {
    pub fn to_text_measure_style(&self) -> TextMeasureStyle {
        let parse_f64 = |b: &[u8], fallback: f64| -> f64 {
            let s = String::from_utf8_lossy(b);
            parse_c_double(&s)
                .unwrap_or_else(|| f64::from(atoi_bytes(b)).max(0.0).max(fallback * 0.0))
        };
        let font_size = {
            let s = String::from_utf8_lossy(&self.fontsize);
            parse_c_double(&s).unwrap_or_else(|| f64::from(atoi_bytes(&self.fontsize)))
        };
        TextMeasureStyle {
            font_family: String::from_utf8_lossy(&self.fontname).into_owned(),
            font_size,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strikeout: self.strike_out,
            scale_x: parse_f64(&self.scale_x, 100.0),
            scale_y: parse_f64(&self.scale_y, 100.0),
            spacing: parse_f64(&self.spacing, 0.0),
            encoding: atoi_bytes(&self.encoding),
        }
    }
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|&b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

fn trim_right_ascii(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&b| !b.is_ascii_whitespace())
        .map_or(0, |i| i + 1);
    &bytes[..end]
}

fn trim_left_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn tokens(s: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for i in 0..=s.len() {
        if i == s.len() || s[i] == b',' {
            if i == s.len() && start == s.len() && (s.is_empty() || s.last() == Some(&b',')) {
                break;
            }
            out.push(&s[start..i]);
            start = i + 1;
        }
    }
    out
}

fn is_number(s: &[u8]) -> bool {
    if s.is_empty() {
        return false;
    }
    let start = usize::from(s[0] == b'+' || s[0] == b'-');
    s[start..].iter().all(|b| b.is_ascii_digit())
}

fn parse_i64_radix(s: &[u8], radix: u32) -> Option<i64> {
    let text = std::str::from_utf8(s).ok()?;
    i64::from_str_radix(text, radix).ok()
}

fn wx_substring(s: &[u8], from: usize, to: usize) -> &[u8] {
    if from >= s.len() || to < from {
        return &[];
    }
    let end = (to + 1).min(s.len());
    &s[from..end]
}

pub fn decode_colour(text: &[u8]) -> Colour {
    let mut c = Colour::default();
    if is_number(text) {
        let v = parse_i64_radix(text, 10).unwrap_or(0);
        c.r = v & 0xFF;
        c.g = (v >> 8) & 0xFF;
        c.b = (v >> 16) & 0xFF;
        c.a = (v >> 24) & 0xFF;
        return c;
    }
    let mut s = Vec::with_capacity(text.len());
    for &ch in text {
        let up = ch.to_ascii_uppercase();
        if up != b'&' && up != b'H' && up != b'#' {
            s.push(up);
        }
    }
    let html = text.first() == Some(&b'#');
    let mut slice = s.as_slice();
    if slice.len() > 7 {
        if let Some(a) = parse_i64_radix(wx_substring(slice, 0, 1), 16) {
            c.a = a;
        }
        slice = &slice[2..];
    }
    let mut red = wx_substring(slice, 4, 5);
    let green = wx_substring(slice, 2, 3);
    let mut blue = wx_substring(slice, 0, 1);
    if html {
        std::mem::swap(&mut red, &mut blue);
    }
    if let Some(r) = parse_i64_radix(red, 16) {
        c.r = r;
    }
    if let Some(g) = parse_i64_radix(green, 16) {
        c.g = g;
    }
    if let Some(b) = parse_i64_radix(blue, 16) {
        c.b = b;
    }
    c
}

pub fn decode_style(style_line: &[u8], ssa: bool) -> StyleValues {
    let mut v = StyleValues::default();
    let toks = tokens(style_line);
    let mut idx = 0usize;
    let next = |i: &mut usize| -> Option<&[u8]> {
        let tok = toks.get(*i).copied()?;
        *i += 1;
        Some(tok)
    };
    let Some(first) = next(&mut idx) else {
        return v;
    };
    if let Some(space) = first.iter().position(|&b| b == b' ') {
        v.name = first[space + 1..].to_vec();
    }
    let Some(t) = next(&mut idx) else { return v };
    v.fontname = t.to_vec();
    let Some(t) = next(&mut idx) else { return v };
    v.fontsize = t.to_vec();
    let Some(t) = next(&mut idx) else { return v };
    v.primary = decode_colour(t);
    let Some(t) = next(&mut idx) else { return v };
    v.secondary = decode_colour(t);
    if !ssa {
        let Some(t) = next(&mut idx) else { return v };
        v.outline = decode_colour(t);
        let Some(t) = next(&mut idx) else { return v };
        v.back = decode_colour(t);
    } else {
        let Some(_) = next(&mut idx) else { return v };
        let Some(t) = next(&mut idx) else { return v };
        v.outline = decode_colour(t);
        v.back = v.outline;
    }
    let Some(t) = next(&mut idx) else { return v };
    v.bold = t != b"0";
    let Some(t) = next(&mut idx) else { return v };
    v.italic = t != b"0";
    if !ssa {
        let Some(t) = next(&mut idx) else { return v };
        v.underline = t != b"0";
        let Some(t) = next(&mut idx) else { return v };
        v.strike_out = t != b"0";
        let Some(t) = next(&mut idx) else { return v };
        v.scale_x = t.to_vec();
        let Some(t) = next(&mut idx) else { return v };
        v.scale_y = t.to_vec();
        let Some(t) = next(&mut idx) else { return v };
        v.spacing = t.to_vec();
        let Some(t) = next(&mut idx) else { return v };
        v.angle = t.to_vec();
    } else {
        v.scale_x = b"100".to_vec();
        v.scale_y = b"100".to_vec();
        v.spacing = b"0".to_vec();
        v.angle = b"0".to_vec();
    }
    let Some(t) = next(&mut idx) else { return v };
    let trimmed = trim_ascii(t);
    if let Ok(text) = std::str::from_utf8(trimmed)
        && let Ok(border) = text.parse::<i32>()
        && (border == 3 || border == 4)
    {
        v.border_style = border;
    }
    let Some(t) = next(&mut idx) else { return v };
    v.outline_width = t.to_vec();
    let Some(t) = next(&mut idx) else { return v };
    v.shadow = t.to_vec();
    let Some(t) = next(&mut idx) else { return v };
    v.alignment = if ssa {
        match t {
            b"9" => b"4".to_vec(),
            b"10" => b"5".to_vec(),
            b"11" => b"6".to_vec(),
            b"5" => b"7".to_vec(),
            b"6" => b"8".to_vec(),
            b"7" => b"9".to_vec(),
            other => other.to_vec(),
        }
    } else {
        t.to_vec()
    };
    let Some(t) = next(&mut idx) else { return v };
    v.margin_left = t.to_vec();
    let Some(t) = next(&mut idx) else { return v };
    v.margin_right = t.to_vec();
    let Some(t) = next(&mut idx) else { return v };
    v.margin_vertical = t.to_vec();
    if ssa && next(&mut idx).is_none() {
        return v;
    }
    let Some(t) = next(&mut idx) else { return v };
    v.encoding = trim_right_ascii(t).to_vec();
    v.complete = true;
    v
}

pub fn decode_styles<L: LinePayload>(document: &Document<L>) -> Vec<StyleValues> {
    let mut out = Vec::new();
    let parts = document.parts();
    let bytes = parts.source.as_ref();
    let mut ssa = false;
    for section in parts.sections.iter() {
        if section.kind == SectionKind::SsaStyles {
            ssa = true;
        }
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                if style.inserted || style.edited || style.span.length == 0 {
                    let mut line = b"Style: ".to_vec();
                    for (i, field) in style.fields.iter().enumerate() {
                        if i > 0 {
                            line.push(b',');
                        }
                        line.extend_from_slice(field);
                    }
                    out.push(decode_style(&line, ssa));
                } else {
                    let raw = &bytes[style.span.offset..style.span.end()];
                    out.push(decode_style(trim_left_ascii(raw), ssa));
                }
            }
        }
    }
    out
}

pub fn style_tag_value(style: &StyleValues, tag: &[u8]) -> Option<Vec<u8>> {
    let hex2 = |v: i64| format!("{:02X}", v as u32).into_bytes();
    let ass = |c: Colour| {
        let mut out = b"&H".to_vec();
        out.extend_from_slice(&hex2(c.b));
        out.extend_from_slice(&hex2(c.g));
        out.extend_from_slice(&hex2(c.r));
        out.push(b'&');
        out
    };
    let flag = |on: bool| if on { b"1".to_vec() } else { b"0".to_vec() };
    match tag {
        b"fs" => Some(style.fontsize.clone()),
        b"bord" => Some(style.outline_width.clone()),
        b"shad" => Some(style.shadow.clone()),
        b"fsp" => Some(style.spacing.clone()),
        b"fscx" => Some(style.scale_x.clone()),
        b"fscy" => Some(style.scale_y.clone()),
        b"c" | b"1c" => Some(ass(style.primary)),
        b"2c" => Some(ass(style.secondary)),
        b"3c" => Some(ass(style.outline)),
        b"4c" => Some(ass(style.back)),
        b"1a" => Some(hex2(style.primary.a)),
        b"2a" => Some(hex2(style.secondary.a)),
        b"3a" => Some(hex2(style.outline.a)),
        b"4a" => Some(hex2(style.back.a)),
        b"fn" => Some(style.fontname.clone()),
        b"b" => Some(flag(style.bold)),
        b"i" => Some(flag(style.italic)),
        b"u" => Some(flag(style.underline)),
        b"s" => Some(flag(style.strike_out)),
        b"fr" | b"frz" => Some(style.angle.clone()),
        _ => None,
    }
}
