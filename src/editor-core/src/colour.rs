use hikari_subtitle::colour_spaces::Channels;
use hikari_subtitle::is_space;

pub const MAX_RECENT_COLOURS: usize = 32;
pub const COMPACT_RECENT_COLOURS: usize = 16;
pub const PALETTE_SIZE: usize = 16;

/// Legacy 16-colour quick palette shown in the colour popover (8x2 grid).
pub const PALETTE_COLOURS: [TagColour; PALETTE_SIZE] = [
    TagColour::rgb(255, 255, 255),
    TagColour::rgb(192, 192, 192),
    TagColour::rgb(128, 128, 128),
    TagColour::rgb(64, 64, 64),
    TagColour::rgb(0, 0, 0),
    TagColour::rgb(255, 0, 0),
    TagColour::rgb(0, 255, 0),
    TagColour::rgb(0, 0, 255),
    TagColour::rgb(255, 255, 0),
    TagColour::rgb(0, 255, 255),
    TagColour::rgb(255, 0, 255),
    TagColour::rgb(255, 128, 0),
    TagColour::rgb(128, 255, 0),
    TagColour::rgb(0, 255, 128),
    TagColour::rgb(0, 128, 255),
    TagColour::rgb(128, 0, 255),
];

/// Colour with 0..=255 channels where `a` is ASS alpha (`0` = opaque, `255` = transparent).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TagColour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl TagColour {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0 }
    }

    pub const fn rgba_ass(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// Formats `r`, `g`, `b` as uppercase `#RRGGBB`.
pub fn colour_to_html(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn hex_digit(b: u8) -> Option<i64> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as i64),
        b'a'..=b'f' => Some((b - b'a' + 10) as i64),
        b'A'..=b'F' => Some((b - b'A' + 10) as i64),
        _ => None,
    }
}

fn hex_to_i64(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && is_space(bytes[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    let digits = i;
    let mut result: i64 = 0;
    while i < bytes.len()
        && let Some(d) = hex_digit(bytes[i])
    {
        result = result.wrapping_mul(16).wrapping_add(d);
        i += 1;
    }
    if i == digits || i != bytes.len() {
        return None;
    }
    Some(if negative { -result } else { result })
}

/// Parses `#RRGGBB`, `RRGGBB`, `#RGB`, or `RGB`; returns black for invalid text.
pub fn html_to_colour(html: &str) -> Channels {
    let mut trimmed = html;
    while let Some(rest) = trimmed.strip_suffix(|c: char| c.is_ascii() && is_space(c as u8)) {
        trimmed = rest;
    }
    while let Some(rest) = trimmed.strip_prefix(|c: char| c.is_ascii() && is_space(c as u8)) {
        trimmed = rest;
    }
    if let Some(rest) = trimmed.strip_prefix('#') {
        trimmed = rest;
    }
    if trimmed.is_ascii() && trimmed.len() == 6 {
        if let (Some(r), Some(g), Some(b)) = (
            hex_to_i64(&trimmed[0..2]),
            hex_to_i64(&trimmed[2..4]),
            hex_to_i64(&trimmed[4..6]),
        ) {
            return Channels::new(r as u8, g as u8, b as u8);
        }
        return Channels::default();
    }
    if trimmed.is_ascii() && trimmed.len() == 3 {
        if let (Some(r), Some(g), Some(b)) = (
            hex_to_i64(&trimmed[0..1]),
            hex_to_i64(&trimmed[1..2]),
            hex_to_i64(&trimmed[2..3]),
        ) {
            return Channels::new((r * 16 + r) as u8, (g * 16 + g) as u8, (b * 16 + b) as u8);
        }
        return Channels::default();
    }
    Channels::default()
}

fn is_decimal_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_radix_prefix(s: &str, radix: u32) -> i64 {
    let mut value: i64 = 0;
    for ch in s.chars() {
        let Some(d) = ch.to_digit(radix) else {
            break;
        };
        value = value.wrapping_mul(radix as i64).wrapping_add(d as i64);
    }
    value
}

fn char_slice_inclusive(chars: &[char], from: usize, to: usize) -> String {
    if from >= chars.len() || from > to {
        return String::new();
    }
    let end = (to + 1).min(chars.len());
    chars[from..end].iter().collect()
}

/// Parses `&HAABBGGRR&`, `&HBBGGRR`, `#RRGGBB`, or a decimal ASS colour value.
pub fn parse_ass_colour(text: &str) -> TagColour {
    if is_decimal_number(text) {
        let v = parse_radix_prefix(text, 10);
        return TagColour {
            r: (v & 0xFF) as u8,
            g: ((v >> 8) & 0xFF) as u8,
            b: ((v >> 16) & 0xFF) as u8,
            a: ((v >> 24) & 0xFF) as u8,
        };
    }
    let html = text.starts_with('#');
    // Legacy parser strips '&', uppercase 'H', and '#' only; lowercase 'h' stays intact.
    let mut chars: Vec<char> = text
        .chars()
        .filter(|&c| c != '&' && c != 'H' && c != '#')
        .collect();
    let mut a = 0u8;
    if chars.len() > 7 {
        let a_str = char_slice_inclusive(&chars, 0, 1);
        a = parse_radix_prefix(&a_str, 16) as u8;
        chars.drain(0..2);
    }
    let mut r_str = char_slice_inclusive(&chars, 4, 5);
    let g_str = char_slice_inclusive(&chars, 2, 3);
    let mut b_str = char_slice_inclusive(&chars, 0, 1);
    if html {
        std::mem::swap(&mut r_str, &mut b_str);
    }
    TagColour {
        r: parse_radix_prefix(&r_str, 16) as u8,
        g: parse_radix_prefix(&g_str, 16) as u8,
        b: parse_radix_prefix(&b_str, 16) as u8,
        a,
    }
}

/// Formats `colour` as `&H[AA]BBGGRR` with trailing `&` unless `style` is true.
pub fn ass_colour_text(colour: TagColour, alpha: bool, style: bool) -> String {
    let mut out = String::from("&H");
    if alpha {
        out.push_str(&format!("{:02X}", colour.a));
    }
    out.push_str(&format!("{:02X}{:02X}{:02X}", colour.b, colour.g, colour.r));
    if !style {
        out.push('&');
    }
    out
}

/// Parses a `#RGB`, `#RRGGBB`, `RGB`, `RRGGBB`, or `&H[AA]BBGGRR&` colour string, returning `None` if invalid.
pub fn parse_hex_or_ass_colour(text: &str) -> Option<TagColour> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let hex_body = t.strip_prefix('#').unwrap_or(t);
    if (hex_body.len() == 3 || hex_body.len() == 6)
        && hex_body.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let ch = html_to_colour(t);
        return Some(TagColour::rgb(ch.a, ch.b, ch.c));
    }
    let ass_no_lead = t.strip_prefix('&').unwrap_or(t);
    if let Some(after_h) = ass_no_lead
        .strip_prefix('h')
        .or_else(|| ass_no_lead.strip_prefix('H'))
    {
        let body = after_h.strip_suffix('&').unwrap_or(after_h);
        if (1..=8).contains(&body.len()) && body.bytes().all(|b| b.is_ascii_hexdigit()) {
            let normalized = format!("&H{}&", body.to_ascii_uppercase());
            let parsed = parse_ass_colour(&normalized);
            return Some(TagColour::rgb(parsed.r, parsed.g, parsed.b));
        }
    }
    None
}

/// Recent-colour list, newest first, read from and written to its setting's text.
#[derive(Debug, Clone)]
pub struct ColourPickerState {
    recent: Vec<TagColour>,
}

impl Default for ColourPickerState {
    fn default() -> Self {
        Self::new()
    }
}

impl ColourPickerState {
    pub fn new() -> Self {
        Self {
            recent: vec![TagColour::default(); MAX_RECENT_COLOURS],
        }
    }

    pub fn recent(&self) -> &[TagColour] {
        &self.recent
    }

    pub fn load_from_string(&mut self, text: &str) {
        self.recent.clear();
        for token in text.split(' ').filter(|s| !s.is_empty()) {
            if self.recent.len() < MAX_RECENT_COLOURS {
                self.recent.push(parse_ass_colour(token));
            }
        }
        while self.recent.len() < MAX_RECENT_COLOURS {
            self.recent.push(TagColour::default());
        }
    }

    pub fn store_to_string(&self) -> String {
        self.recent
            .iter()
            .map(|&c| ass_colour_text(c, true, false))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Prepends `colour` (deduplicated) to the in-memory recent list and returns the serialized setting value.
    pub fn record_recent(&mut self, colour: TagColour) -> String {
        if let Some(pos) = self.recent.iter().position(|&c| c == colour) {
            self.recent.remove(pos);
        }
        self.recent.insert(0, colour);
        self.recent.truncate(MAX_RECENT_COLOURS);
        self.store_to_string()
    }
}
