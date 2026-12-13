use hikari_settings::{Settings, SettingsStorage, ids};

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

/// Three 0..=255 channels used by the legacy RGB/HSL/HSV conversions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Channels {
    pub a: u8,
    pub b: u8,
    pub c: u8,
}

impl Channels {
    pub const fn new(a: u8, b: u8, c: u8) -> Self {
        Self { a, b, c }
    }
}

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

pub const fn clip_colour_value(value: i32) -> u8 {
    if value < 0 {
        0
    } else if value > 255 {
        255
    } else {
        value as u8
    }
}

fn byte(value: i32) -> u8 {
    value as u8
}

/// Converts legacy 0..=255 HSL to RGB.
pub fn hsl_to_rgb(h_in: i32, s_in: i32, l_in: i32) -> Channels {
    if s_in == 0 {
        let l = byte(l_in);
        return Channels::new(l, l, l);
    }

    if l_in == 128 && s_in == 255 {
        match h_in {
            0 | 255 => return Channels::new(255, 0, 0),
            43 => return Channels::new(255, 255, 0),
            85 => return Channels::new(0, 255, 0),
            128 => return Channels::new(0, 255, 255),
            171 => return Channels::new(0, 0, 255),
            213 => return Channels::new(255, 0, 255),
            _ => {}
        }
    }

    let h = h_in as f32 / 255.0_f32;
    let s = s_in as f32 / 255.0_f32;
    let l = l_in as f32 / 255.0_f32;

    let temp2 = if (l as f64) < 0.5 {
        (l as f64 * (1.0 + s as f64)) as f32
    } else {
        l + s - l * s
    };
    let temp1 = 2.0_f32 * l - temp2;

    let mut temp3 = [h + 1.0_f32 / 3.0_f32, h, h - 1.0_f32 / 3.0_f32];
    if temp3[0] > 1.0_f32 {
        temp3[0] -= 1.0_f32;
    }
    if temp3[2] < 0.0_f32 {
        temp3[2] += 1.0_f32;
    }

    let channel = |t: f32| {
        if 6.0_f32 * t < 1.0_f32 {
            temp1 + (temp2 - temp1) * 6.0_f32 * t
        } else if 2.0_f32 * t < 1.0_f32 {
            temp2
        } else if 3.0_f32 * t < 2.0_f32 {
            temp1 + (temp2 - temp1) * ((2.0_f32 / 3.0_f32) - t) * 6.0_f32
        } else {
            temp1
        }
    };

    let r = channel(temp3[0]);
    let g = channel(temp3[1]);
    let b = channel(temp3[2]);
    Channels::new(
        clip_colour_value((r * 255.0_f32) as i32),
        clip_colour_value((g * 255.0_f32) as i32),
        clip_colour_value((b * 255.0_f32) as i32),
    )
}

/// Converts legacy 0..=255 HSV to RGB.
pub fn hsv_to_rgb(h_in: i32, s_in: i32, v_in: i32) -> Channels {
    if s_in == 255 {
        let v = byte(v_in);
        match h_in {
            0 | 255 => return Channels::new(v, 0, 0),
            43 => return Channels::new(v, v, 0),
            85 => return Channels::new(0, v, 0),
            128 => return Channels::new(0, v, v),
            171 => return Channels::new(0, 0, v),
            213 => return Channels::new(v, 0, v),
            _ => {}
        }
    }

    if s_in == 0 {
        let v = byte(v_in);
        return Channels::new(v, v, v);
    }

    let h = (h_in as u32).wrapping_mul(360);
    let s = clip_colour_value(s_in) as u32 * 256;
    let v = clip_colour_value(v_in) as u32 * 256;

    let hi = h / 60 / 256;
    let f = h / 60 - hi * 256;
    let p = v * (65535 - s) / 65536;
    let q = v * (65535 - (f * s) / 256) / 65536;
    let t = v * (65535 - ((255_u32.wrapping_sub(f)).wrapping_mul(s)) / 256) / 65536;

    let (r, g, b) = match hi {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };

    Channels::new(
        clip_colour_value((r / 256) as i32),
        clip_colour_value((g / 256) as i32),
        clip_colour_value((b / 256) as i32),
    )
}

/// Converts RGB to legacy 0..=255 HSL.
pub fn rgb_to_hsl(r_in: i32, g_in: i32, b_in: i32) -> Channels {
    let r = r_in as f32 / 255.0_f32;
    let g = g_in as f32 / 255.0_f32;
    let b = b_in as f32 / 255.0_f32;

    let maxrgb = r.max(g.max(b));
    let minrgb = r.min(g.min(b));
    let l = (minrgb + maxrgb) / 2.0_f32;

    let (mut h, s) = if minrgb == maxrgb {
        (0.0_f32, 0.0_f32)
    } else {
        let s = if (l as f64) < 0.5 {
            (maxrgb - minrgb) / (maxrgb + minrgb)
        } else {
            (maxrgb - minrgb) / (2.0_f32 - maxrgb - minrgb)
        };
        let h = if r == maxrgb {
            (g - b) / (maxrgb - minrgb)
        } else if g == maxrgb {
            (b - r) / (maxrgb - minrgb) + 2.0_f32
        } else {
            (r - g) / (maxrgb - minrgb) + 4.0_f32
        };
        (h, s)
    };

    if h < 0.0_f32 {
        h += 6.0_f32;
    }
    if h >= 6.0_f32 {
        h -= 6.0_f32;
    }

    Channels::new(
        clip_colour_value((h * 256.0_f32 / 6.0_f32) as i32),
        clip_colour_value((s * 255.0_f32) as i32),
        clip_colour_value((l * 255.0_f32) as i32),
    )
}

/// Converts RGB to legacy 0..=255 HSV.
pub fn rgb_to_hsv(r_in: i32, g_in: i32, b_in: i32) -> Channels {
    let r = r_in as f32 / 255.0_f32;
    let g = g_in as f32 / 255.0_f32;
    let b = b_in as f32 / 255.0_f32;

    let maxrgb = r.max(g.max(b));
    let minrgb = r.min(g.min(b));
    let v = maxrgb;
    let s = if maxrgb < 0.001_f32 {
        1.0_f32
    } else {
        (maxrgb - minrgb) / maxrgb
    };

    let mut h = if minrgb == maxrgb {
        0.0_f32
    } else if maxrgb == r {
        (g - b) / (maxrgb - minrgb)
    } else if maxrgb == g {
        (b - r) / (maxrgb - minrgb) + 2.0_f32
    } else {
        (r - g) / (maxrgb - minrgb) + 4.0_f32
    };

    if h < 0.0_f32 {
        h += 6.0_f32;
    }
    if h >= 6.0_f32 {
        h -= 6.0_f32;
    }

    Channels::new(
        clip_colour_value((h * 256.0_f32 / 6.0_f32) as i32),
        clip_colour_value((s * 255.0_f32) as i32),
        clip_colour_value((v * 255.0_f32) as i32),
    )
}

/// Converts legacy 0..=255 HSV to HSL.
pub fn hsv_to_hsl(h_in: i32, s_in: i32, v_in: i32) -> Channels {
    let p = v_in * (255 - s_in);
    let o_h = byte(h_in);
    let o_l = clip_colour_value((p + v_in * 255) / 255 / 2);
    let o_l_i = o_l as i32;
    let o_s = if o_l_i == 0 {
        byte(s_in)
    } else if o_l_i <= 128 {
        clip_colour_value((v_in * 255 - p) / (2 * o_l_i))
    } else {
        clip_colour_value((v_in * 255 - p) / (511 - 2 * o_l_i))
    };
    Channels::new(o_h, o_s, o_l)
}

/// Converts legacy 0..=255 HSL to HSV.
pub fn hsl_to_hsv(h_in: i32, s_in: i32, l_in: i32) -> Channels {
    let o_h = byte(h_in);
    if s_in == 0 {
        return Channels::new(o_h, 0, byte(l_in));
    }
    if l_in < 128 {
        Channels::new(
            o_h,
            byte(2 * 255 * s_in / (255 + s_in)),
            byte(l_in * (255 + s_in) / 255),
        )
    } else {
        let denom = l_in * 255 + s_in * 255 - l_in * s_in;
        Channels::new(
            o_h,
            byte(2 * 255 * s_in * (255 - l_in) / denom),
            byte(denom / 255),
        )
    }
}

/// Formats `r`, `g`, `b` as uppercase `#RRGGBB`.
pub fn colour_to_html(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn is_ascii_space(b: u8) -> bool {
    b == b' ' || (b'\t'..=b'\r').contains(&b)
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
    while i < bytes.len() && is_ascii_space(bytes[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    if i + 2 < bytes.len()
        && bytes[i] == b'0'
        && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
        && hex_digit(bytes[i + 2]).is_some()
    {
        i += 2;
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
    while let Some(rest) = trimmed.strip_suffix(|c: char| c.is_ascii() && is_ascii_space(c as u8)) {
        trimmed = rest;
    }
    while let Some(rest) = trimmed.strip_prefix(|c: char| c.is_ascii() && is_ascii_space(c as u8)) {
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

/// Persisted recent-colour list and picker-click mode backed by [`hikari_settings::Settings`].
#[derive(Debug, Clone)]
pub struct ColourPickerState {
    recent: Vec<TagColour>,
    owner: Option<String>,
    generation: u64,
    switch_clicks_generation: u64,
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
            owner: None,
            generation: 0,
            switch_clicks_generation: 0,
        }
    }

    pub fn load_from<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        let mut state = Self::new();
        state.load_from_string(&settings.text(ids::COLOUR_PICKER_RECENT_COLOURS));
        state
    }

    pub fn recent(&self) -> &[TagColour] {
        &self.recent
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn switch_clicks_generation(&self) -> u64 {
        self.switch_clicks_generation
    }

    pub fn switch_clicks<S: SettingsStorage>(&self, settings: &Settings<S>) -> bool {
        settings.boolean(ids::COLOUR_PICKER_SWITCH_CLICKS)
    }

    pub fn set_switch_clicks<S: SettingsStorage>(&mut self, settings: &mut Settings<S>, on: bool) {
        let before = self.switch_clicks(settings);
        let _ = settings.set(ids::COLOUR_PICKER_SWITCH_CLICKS, on);
        if before != self.switch_clicks(settings) {
            self.switch_clicks_generation += 1;
        }
    }

    pub fn on_setting_changed(&mut self, setting_id: &str) {
        if setting_id == ids::COLOUR_PICKER_SWITCH_CLICKS {
            self.switch_clicks_generation += 1;
        }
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
        self.generation += 1;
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
        self.generation += 1;
        self.store_to_string()
    }

    pub fn add_recent<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
        colour: TagColour,
    ) {
        if let Some(pos) = self.recent.iter().position(|&c| c == colour) {
            self.recent.remove(pos);
        }
        self.recent.insert(0, colour);
        self.recent.truncate(MAX_RECENT_COLOURS);
        let _ = settings.set(ids::COLOUR_PICKER_RECENT_COLOURS, self.store_to_string());
        self.generation += 1;
    }

    /// Updates recent colours from the simple popover: edits the option text directly until a modal picker opens.
    pub fn add_recent_from_simple_picker<S: SettingsStorage>(
        &mut self,
        settings: &mut Settings<S>,
        colour: TagColour,
    ) {
        if self.owner.is_some() {
            self.add_recent(settings, colour);
            return;
        }
        let colour_token = ass_colour_text(colour, true, false);
        let mut tokens = vec![colour_token.clone()];
        for token in settings
            .text(ids::COLOUR_PICKER_RECENT_COLOURS)
            .split(' ')
            .filter(|s| !s.is_empty())
        {
            if !token.eq_ignore_ascii_case(&colour_token) && tokens.len() < MAX_RECENT_COLOURS {
                tokens.push(token.to_owned());
            }
        }
        let joined = tokens.join(" ");
        let _ = settings.set(ids::COLOUR_PICKER_RECENT_COLOURS, joined.clone());
        self.load_from_string(&joined);
    }

    pub fn opened<S: SettingsStorage>(&mut self, settings: &Settings<S>, owner: impl Into<String>) {
        let owner = owner.into();
        if self.owner.as_deref() != Some(owner.as_str()) {
            self.load_from_string(&settings.text(ids::COLOUR_PICKER_RECENT_COLOURS));
        }
        self.owner = Some(owner);
    }

    pub fn settings_reset<S: SettingsStorage>(&mut self, settings: &Settings<S>) {
        if self.owner.is_none() {
            self.load_from_string(&settings.text(ids::COLOUR_PICKER_RECENT_COLOURS));
        }
    }

    pub fn parse_text(text: &str) -> TagColour {
        parse_ass_colour(text.trim())
    }
}
