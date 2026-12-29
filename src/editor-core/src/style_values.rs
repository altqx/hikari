use hikari_subtitle::{Document, LinePayload, Record, SectionKind, StyleRecord};

/// RGBA colour channels stored on a parsed ASS/SSA style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StyleColour {
    pub r: i64,
    pub g: i64,
    pub b: i64,
    pub a: i64,
}

/// Decoded ASS/SSA `[V4+ Styles]` / `[V4 Styles]` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleValues {
    pub name: String,
    pub fontname: String,
    pub fontsize: String,
    pub primary: StyleColour,
    pub secondary: StyleColour,
    pub outline: StyleColour,
    pub back: StyleColour,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike_out: bool,
    pub scale_x: String,
    pub scale_y: String,
    pub spacing: String,
    pub angle: String,
    pub border_style: i32,
    pub outline_width: String,
    pub shadow: String,
    pub alignment: String,
    pub margin_left: String,
    pub margin_right: String,
    pub margin_vertical: String,
    pub encoding: String,
    pub complete: bool,
    pub ssa_tertiary_colour: Option<String>,
    pub ssa_alpha_level: Option<String>,
}

impl Default for StyleValues {
    fn default() -> Self {
        Self {
            name: String::new(),
            fontname: String::new(),
            fontsize: String::new(),
            primary: StyleColour::default(),
            secondary: StyleColour::default(),
            outline: StyleColour::default(),
            back: StyleColour::default(),
            bold: false,
            italic: false,
            underline: false,
            strike_out: false,
            scale_x: String::new(),
            scale_y: String::new(),
            spacing: String::new(),
            angle: String::new(),
            border_style: 1,
            outline_width: String::new(),
            shadow: String::new(),
            alignment: String::new(),
            margin_left: String::new(),
            margin_right: String::new(),
            margin_vertical: String::new(),
            encoding: String::new(),
            complete: false,
            ssa_tertiary_colour: None,
            ssa_alpha_level: None,
        }
    }
}

fn parse_i64_radix(text: &str, radix: u32) -> Option<i64> {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    i64::from_str_radix(trimmed, radix).ok()
}

fn is_decimal_signed(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let start = usize::from(bytes[0] == b'+' || bytes[0] == b'-');
    bytes[start..].iter().all(u8::is_ascii_digit)
}

fn substr_inclusive(s: &[u8], from: usize, to: usize) -> &str {
    if from >= s.len() || from > to {
        return "";
    }
    let end = (to + 1).min(s.len());
    std::str::from_utf8(&s[from..end]).unwrap_or("")
}

/// Parses a decimal (SSA), `&HAABBGGRR&`, or `#RRGGBB` style colour.
pub fn parse_style_colour(text: &str) -> StyleColour {
    let mut c = StyleColour::default();
    if is_decimal_signed(text) {
        let v = parse_i64_radix(text, 10).unwrap_or(0);
        c.r = v & 0xFF;
        c.g = (v >> 8) & 0xFF;
        c.b = (v >> 16) & 0xFF;
        c.a = (v >> 24) & 0xFF;
        return c;
    }
    let html = text.starts_with('#');
    let units: Vec<u8> = text
        .bytes()
        .map(|b| if b.is_ascii_lowercase() { b - 32 } else { b })
        .filter(|&b| b != b'&' && b != b'H' && b != b'#')
        .collect();
    let mut s = units.as_slice();
    if s.len() > 7 {
        if let Some(a) = parse_i64_radix(substr_inclusive(s, 0, 1), 16) {
            c.a = a;
        }
        s = &s[2..];
    }
    let mut red = substr_inclusive(s, 4, 5);
    let green = substr_inclusive(s, 2, 3);
    let mut blue = substr_inclusive(s, 0, 1);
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

/// Decodes a [`StyleRecord`]'s comma-separated fields into [`StyleValues`].
pub fn decode_style_record(record: &StyleRecord, ssa: bool) -> StyleValues {
    let mut v = StyleValues::default();
    let fields: Vec<String> = record
        .fields
        .iter()
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect();
    let mut i = 0;
    let mut next = || -> Option<String> {
        let out = fields.get(i)?.clone();
        i += 1;
        Some(out)
    };
    let Some(first) = next() else {
        return v;
    };
    v.name = first.trim_start_matches([' ', '\t']).to_owned();
    let Some(fontname) = next() else { return v };
    v.fontname = fontname;
    let Some(fontsize) = next() else { return v };
    v.fontsize = fontsize;
    let Some(primary) = next() else { return v };
    v.primary = parse_style_colour(&primary);
    let Some(secondary) = next() else { return v };
    v.secondary = parse_style_colour(&secondary);
    if !ssa {
        let Some(outline) = next() else { return v };
        v.outline = parse_style_colour(&outline);
        let Some(back) = next() else { return v };
        v.back = parse_style_colour(&back);
    } else {
        let Some(tertiary) = next() else { return v };
        v.ssa_tertiary_colour = Some(tertiary);
        let Some(outline) = next() else { return v };
        v.outline = parse_style_colour(&outline);
        v.back = v.outline;
    }
    let Some(bold) = next() else { return v };
    v.bold = bold != "0";
    let Some(italic) = next() else { return v };
    v.italic = italic != "0";
    if !ssa {
        let Some(underline) = next() else { return v };
        v.underline = underline != "0";
        let Some(strike_out) = next() else { return v };
        v.strike_out = strike_out != "0";
        let Some(scale_x) = next() else { return v };
        v.scale_x = scale_x;
        let Some(scale_y) = next() else { return v };
        v.scale_y = scale_y;
        let Some(spacing) = next() else { return v };
        v.spacing = spacing;
        let Some(angle) = next() else { return v };
        v.angle = angle;
    } else {
        v.scale_x = "100".into();
        v.scale_y = "100".into();
        v.spacing = "0".into();
        v.angle = "0".into();
    }
    let Some(border_tok) = next() else { return v };
    if let Ok(border) = border_tok.trim().parse::<i32>()
        && (border == 3 || border == 4)
    {
        v.border_style = border;
    }
    let Some(outline_width) = next() else {
        return v;
    };
    v.outline_width = outline_width;
    let Some(shadow) = next() else { return v };
    v.shadow = shadow;
    let Some(alignment) = next() else { return v };
    v.alignment = if ssa {
        match alignment.as_str() {
            "9" => "4".into(),
            "10" => "5".into(),
            "11" => "6".into(),
            "5" => "7".into(),
            "6" => "8".into(),
            "7" => "9".into(),
            _ => alignment,
        }
    } else {
        alignment
    };
    let Some(ml) = next() else { return v };
    v.margin_left = ml;
    let Some(mr) = next() else { return v };
    v.margin_right = mr;
    let Some(mv) = next() else { return v };
    v.margin_vertical = mv;
    if ssa {
        let Some(alpha) = next() else { return v };
        v.ssa_alpha_level = Some(alpha);
    }
    let Some(enc) = next() else { return v };
    v.encoding = enc.trim_end().to_owned();
    v.complete = true;
    v
}

/// Decodes every style record in `document` in document order.
pub fn decode_styles<L: LinePayload>(document: &Document<L>) -> Vec<StyleValues> {
    let mut out = Vec::new();
    let mut ssa = false;
    for section in document.parts().sections.iter() {
        if section.kind == SectionKind::SsaStyles {
            ssa = true;
        }
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                out.push(decode_style_record(style.as_ref(), ssa));
            }
        }
    }
    out
}

/// Returns the style's ASS override-tag value for `tag` (`fs`, `bord`, `1c`, `fn`, `b`, etc.).
pub fn style_tag_value(style: &StyleValues, tag: &str) -> Option<String> {
    let hex2 = |v: i64| format!("{:02X}", v as u32);
    let ass = |c: StyleColour| format!("&H{}{}{}&", hex2(c.b), hex2(c.g), hex2(c.r));
    let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
    match tag {
        "fs" => Some(style.fontsize.clone()),
        "bord" => Some(style.outline_width.clone()),
        "shad" => Some(style.shadow.clone()),
        "fsp" => Some(style.spacing.clone()),
        "fscx" => Some(style.scale_x.clone()),
        "fscy" => Some(style.scale_y.clone()),
        "c" | "1c" => Some(ass(style.primary)),
        "2c" => Some(ass(style.secondary)),
        "3c" => Some(ass(style.outline)),
        "4c" => Some(ass(style.back)),
        "1a" => Some(hex2(style.primary.a)),
        "2a" => Some(hex2(style.secondary.a)),
        "3a" => Some(hex2(style.outline.a)),
        "4a" => Some(hex2(style.back.a)),
        "fn" => Some(style.fontname.clone()),
        "b" => Some(flag(style.bold)),
        "i" => Some(flag(style.italic)),
        "u" => Some(flag(style.underline)),
        "s" => Some(flag(style.strike_out)),
        "fr" | "frz" => Some(style.angle.clone()),
        _ => None,
    }
}
