use crate::document::{Document, LinePayload};
use crate::records::{Record, SectionKind};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Colour {
    pub r: i64,
    pub g: i64,
    pub b: i64,
    pub a: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// `1` outline, `3` opaque box, `4` (libass) one box per line; any other value reads as `1`.
    pub border_style: i32,
    pub outline_width: Vec<u8>,
    pub shadow: Vec<u8>,
    /// ASS numpad numbering; SSA values are renumbered.
    pub alignment: Vec<u8>,
    pub margin_left: Vec<u8>,
    pub margin_right: Vec<u8>,
    pub margin_vertical: Vec<u8>,
    pub encoding: Vec<u8>,
    /// False when the line ran out of fields; the rest keep their defaults.
    pub complete: bool,
    /// SSA fields with no ASS counterpart; converting to ASS drops them.
    pub ssa_tertiary_colour: Option<Vec<u8>>,
    pub ssa_alpha_level: Option<Vec<u8>>,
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
            ssa_tertiary_colour: None,
            ssa_alpha_level: None,
        }
    }
}

pub fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0x0b)
}

fn trim_left(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if is_space(first) {
            s = &s[1..];
        } else {
            break;
        }
    }
    s
}

fn trim_right(mut s: &[u8]) -> &[u8] {
    while let Some(&last) = s.last() {
        if is_space(last) {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

pub(crate) fn trim(s: &[u8]) -> &[u8] {
    trim_right(trim_left(s))
}

fn wx_substring(s: &[u8], from: usize, to: usize) -> &[u8] {
    if from > s.len() {
        return &[];
    }
    let count = to.wrapping_sub(from).wrapping_add(1);
    let end = from.saturating_add(count).min(s.len());
    &s[from..end]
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

fn parse_radix_i64(bytes: &[u8], radix: u32) -> Option<i64> {
    if bytes.is_empty() {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let trimmed = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    if trimmed.is_empty() {
        return None;
    }
    let (neg, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r)
    } else {
        (false, trimmed)
    };
    let rest = if radix == 16 {
        rest.strip_prefix("0x")
            .or_else(|| rest.strip_prefix("0X"))
            .unwrap_or(rest)
    } else {
        rest
    };
    if rest.is_empty() {
        return None;
    }
    if neg {
        let mut mag: u64 = 0;
        let limit = (i64::MAX as u64) + 1;
        for b in rest.bytes() {
            let d = (b as char).to_digit(radix)? as u64;
            mag = mag.checked_mul(radix as u64)?.checked_add(d)?;
            if mag > limit {
                return None;
            }
        }
        Some(if mag == limit {
            i64::MIN
        } else {
            -(mag as i64)
        })
    } else {
        let mut val: i64 = 0;
        for b in rest.bytes() {
            let d = (b as char).to_digit(radix)? as i64;
            val = val.checked_mul(radix as i64)?.checked_add(d)?;
        }
        Some(val)
    }
}

fn is_number(s: &[u8]) -> bool {
    if s.is_empty() {
        return false;
    }
    let start = usize::from(matches!(s[0], b'+' | b'-'));
    s[start..].iter().all(u8::is_ascii_digit)
}

/// Parses a decimal (SSA), `&HAABBGGRR&`, or `#RRGGBB` style colour.
pub fn parse_colour(text: &[u8]) -> Colour {
    let mut c = Colour::default();
    if is_number(text) {
        let v = parse_radix_i64(text, 10).unwrap_or(0);
        c.r = v & 0xFF;
        c.g = (v >> 8) & 0xFF;
        c.b = (v >> 16) & 0xFF;
        c.a = (v >> 24) & 0xFF;
        return c;
    }
    let mut s = Vec::with_capacity(text.len());
    for &ch in text {
        let up = if ch.is_ascii_lowercase() { ch - 32 } else { ch };
        s.push(up);
    }
    let html = s.first() == Some(&b'#');
    s.retain(|&b| !matches!(b, b'&' | b'H' | b'#'));
    let mut slice: &[u8] = &s;
    if slice.len() > 7 {
        if let Some(a) = parse_radix_i64(wx_substring(slice, 0, 1), 16) {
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
    if let Some(v) = parse_radix_i64(red, 16) {
        c.r = v;
    }
    if let Some(v) = parse_radix_i64(green, 16) {
        c.g = v;
    }
    if let Some(v) = parse_radix_i64(blue, 16) {
        c.b = v;
    }
    c
}

/// Decodes one `Style:` line (left-trimmed) in ASS or SSA v4 field layout.
pub fn decode_style(style_line: &[u8], ssa: bool) -> StyleValues {
    let mut v = StyleValues::default();
    let t = tokens(style_line);
    let mut i = 0usize;
    let mut next = || -> Option<&[u8]> {
        let tok = *t.get(i)?;
        i += 1;
        Some(tok)
    };
    let Some(first) = next() else {
        return v;
    };
    v.name = match first.iter().position(|&b| b == b' ') {
        Some(space) => first[space + 1..].to_vec(),
        None => Vec::new(),
    };
    let Some(fontname) = next() else {
        return v;
    };
    v.fontname = fontname.to_vec();
    let Some(fontsize) = next() else {
        return v;
    };
    v.fontsize = fontsize.to_vec();
    let Some(primary) = next() else {
        return v;
    };
    v.primary = parse_colour(primary);
    let Some(secondary) = next() else {
        return v;
    };
    v.secondary = parse_colour(secondary);
    if !ssa {
        let Some(outline) = next() else {
            return v;
        };
        v.outline = parse_colour(outline);
        let Some(back) = next() else {
            return v;
        };
        v.back = parse_colour(back);
    } else {
        let Some(tertiary) = next() else {
            return v;
        };
        v.ssa_tertiary_colour = Some(tertiary.to_vec());
        let Some(outline) = next() else {
            return v;
        };
        v.outline = parse_colour(outline);
        v.back = v.outline;
    }
    let Some(bold) = next() else {
        return v;
    };
    v.bold = bold != b"0";
    let Some(italic) = next() else {
        return v;
    };
    v.italic = italic != b"0";
    if !ssa {
        let Some(underline) = next() else {
            return v;
        };
        v.underline = underline != b"0";
        let Some(strike_out) = next() else {
            return v;
        };
        v.strike_out = strike_out != b"0";
        let Some(scale_x) = next() else {
            return v;
        };
        v.scale_x = scale_x.to_vec();
        let Some(scale_y) = next() else {
            return v;
        };
        v.scale_y = scale_y.to_vec();
        let Some(spacing) = next() else {
            return v;
        };
        v.spacing = spacing.to_vec();
        let Some(angle) = next() else {
            return v;
        };
        v.angle = angle.to_vec();
    } else {
        v.scale_x = b"100".to_vec();
        v.scale_y = b"100".to_vec();
        v.spacing = b"0".to_vec();
        v.angle = b"0".to_vec();
    }
    let Some(border_tok) = next() else {
        return v;
    };
    let trimmed_border = trim(border_tok);
    if let Ok(text) = std::str::from_utf8(trimmed_border)
        && let Ok(border) = text.parse::<i32>()
        && !text.starts_with('+')
        && (border == 3 || border == 4)
    {
        v.border_style = border;
    }
    let Some(outline_width) = next() else {
        return v;
    };
    v.outline_width = outline_width.to_vec();
    let Some(shadow) = next() else {
        return v;
    };
    v.shadow = shadow.to_vec();
    let Some(alignment) = next() else {
        return v;
    };
    v.alignment = alignment.to_vec();
    if ssa {
        v.alignment = match v.alignment.as_slice() {
            b"9" => b"4".to_vec(),
            b"10" => b"5".to_vec(),
            b"11" => b"6".to_vec(),
            b"5" => b"7".to_vec(),
            b"6" => b"8".to_vec(),
            b"7" => b"9".to_vec(),
            _ => v.alignment,
        };
    }
    let Some(margin_left) = next() else {
        return v;
    };
    v.margin_left = margin_left.to_vec();
    let Some(margin_right) = next() else {
        return v;
    };
    v.margin_right = margin_right.to_vec();
    let Some(margin_vertical) = next() else {
        return v;
    };
    v.margin_vertical = margin_vertical.to_vec();
    if ssa {
        let Some(alpha) = next() else {
            return v;
        };
        v.ssa_alpha_level = Some(alpha.to_vec());
    }
    let Some(encoding) = next() else {
        return v;
    };
    v.encoding = trim_right(encoding).to_vec();
    v.complete = true;
    v
}

/// Counts every `Style` record in document order.
pub fn style_count<L: LinePayload>(document: &Document<L>) -> usize {
    document
        .parts()
        .sections
        .iter()
        .filter(|section| matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles))
        .flat_map(|section| section.records.iter())
        .filter(|record| matches!(record, Record::Style(_)))
        .count()
}

/// Decodes every `Style` line in document order; after a `[V4 Styles]` section, later styles keep the SSA layout.
pub fn decode_styles<L: LinePayload>(document: &Document<L>) -> Vec<StyleValues> {
    let mut out = Vec::new();
    let bytes = &document.parts().source;
    let mut ssa = false;
    for section in document.parts().sections.iter() {
        if !matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles) {
            continue;
        }
        if section.kind == SectionKind::SsaStyles {
            ssa = true;
        }
        for record in section.records.iter() {
            let Record::Style(style) = record else {
                continue;
            };
            if style.inserted || style.edited {
                let mut line = Vec::from(&b"Style: "[..]);
                for (idx, field) in style.fields.iter().enumerate() {
                    if idx > 0 {
                        line.push(b',');
                    }
                    line.extend_from_slice(field);
                }
                out.push(decode_style(&line, ssa));
                continue;
            }
            let raw = &bytes[style.span.offset..style.span.end()];
            out.push(decode_style(trim_left(raw), ssa));
        }
    }
    out
}

fn push_hex2(out: &mut Vec<u8>, value: i64) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let v = (value as u32) & 0xFF;
    out.push(DIGITS[((v >> 4) & 0xF) as usize]);
    out.push(DIGITS[(v & 0xF) as usize]);
}

fn format_ass_colour(c: Colour) -> Vec<u8> {
    let mut out = Vec::with_capacity(9);
    out.extend_from_slice(b"&H");
    push_hex2(&mut out, c.b);
    push_hex2(&mut out, c.g);
    push_hex2(&mut out, c.r);
    out.push(b'&');
    out
}

fn format_style_colour(c: Colour) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    out.extend_from_slice(b"&H");
    push_hex2(&mut out, c.a);
    push_hex2(&mut out, c.b);
    push_hex2(&mut out, c.g);
    push_hex2(&mut out, c.r);
    out
}

/// The style's value for an override tag name (`fs`, `bord`, `shad`, `fsp`, `fscx`, `fscy`, `c`/`1c`-`4c`, `1a`-`4a`, `fn`, `b`, `i`, `u`, `s`, `fr`/`frz`).
pub fn style_tag_value(style: &StyleValues, tag: &[u8]) -> Option<Vec<u8>> {
    let hex2 = |v: i64| {
        let mut out = Vec::with_capacity(2);
        push_hex2(&mut out, v);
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
        b"c" | b"1c" => Some(format_ass_colour(style.primary)),
        b"2c" => Some(format_ass_colour(style.secondary)),
        b"3c" => Some(format_ass_colour(style.outline)),
        b"4c" => Some(format_ass_colour(style.back)),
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

/// The `Style` line's 23 positional fields, name first (colours as `&HAABBGGRR`, flags `-1`/`0`).
pub fn style_raw_fields(style: &StyleValues) -> Vec<Vec<u8>> {
    let flag = |v: bool| if v { b"-1".to_vec() } else { b"0".to_vec() };
    vec![
        style.name.clone(),
        style.fontname.clone(),
        style.fontsize.clone(),
        format_style_colour(style.primary),
        format_style_colour(style.secondary),
        format_style_colour(style.outline),
        format_style_colour(style.back),
        flag(style.bold),
        flag(style.italic),
        flag(style.underline),
        flag(style.strike_out),
        style.scale_x.clone(),
        style.scale_y.clone(),
        style.spacing.clone(),
        style.angle.clone(),
        style.border_style.to_string().into_bytes(),
        style.outline_width.clone(),
        style.shadow.clone(),
        style.alignment.clone(),
        style.margin_left.clone(),
        style.margin_right.clone(),
        style.margin_vertical.clone(),
        style.encoding.clone(),
    ]
}

pub fn read_catalog(bytes: &[u8]) -> Vec<StyleValues> {
    bytes
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(bytes)
        .split(|&b| b == b'\n')
        .filter(|line| line.starts_with(b"Style: "))
        .map(|line| decode_style(line.strip_suffix(b"\r").unwrap_or(line), false))
        .collect()
}

pub fn write_catalog(styles: &[StyleValues]) -> Vec<u8> {
    let mut out = Vec::from(&b"\xEF\xBB\xBF"[..]);
    for style in styles {
        out.extend_from_slice(b"Style: ");
        out.extend_from_slice(&style_raw_fields(style).join(&b','));
        out.extend_from_slice(b"\r\n");
    }
    out
}
