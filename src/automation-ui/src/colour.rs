/// Script dialog colour in RGB + opacity (`a = 255` opaque, `a = 0` fully transparent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptColour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for ScriptColour {
    fn default() -> Self {
        Self::rgb(0, 0, 0)
    }
}

impl ScriptColour {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn ass_transparency(self) -> u8 {
        255 - self.a
    }

    pub const fn from_rgb_ass_transparency(r: u8, g: u8, b: u8, transparency: u8) -> Self {
        Self {
            r,
            g,
            b,
            a: 255 - transparency,
        }
    }

    pub fn to_gpui_rgba(self) -> gpui::Rgba {
        gpui::rgba(
            (u32::from(self.r) << 24)
                | (u32::from(self.g) << 16)
                | (u32::from(self.b) << 8)
                | u32::from(self.a),
        )
    }
}

/// Parses Aegisub legacy `#RRGGBB` or `#TTRRGGBB` (where `TT` is ASS transparency `255 - alpha`).
pub fn parse_legacy_colour(legacy: &str) -> ScriptColour {
    let hex = legacy.strip_prefix('#').unwrap_or(legacy);
    if hex.len() == 8
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let tt = ((v >> 24) & 0xff) as u8;
        let r = ((v >> 16) & 0xff) as u8;
        let g = ((v >> 8) & 0xff) as u8;
        let b = (v & 0xff) as u8;
        return ScriptColour::from_rgb_ass_transparency(r, g, b, tt);
    }
    if hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let r = ((v >> 16) & 0xff) as u8;
        let g = ((v >> 8) & 0xff) as u8;
        let b = (v & 0xff) as u8;
        return ScriptColour::rgb(r, g, b);
    }
    ScriptColour::default()
}

/// Formats as Aegisub legacy `#RRGGBB`, or `#TTRRGGBB` when `with_alpha` and transparent.
pub fn format_legacy_colour(c: ScriptColour, with_alpha: bool) -> String {
    let tt = c.ass_transparency();
    if with_alpha && tt != 0 {
        format!("#{tt:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

/// Formats for the script dialog text field (`#RRGGBB` for `color`, `#RRGGBBTT` for `coloralpha`).
pub fn format_colour_field(c: ScriptColour, with_alpha: bool) -> String {
    if with_alpha {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            c.r,
            c.g,
            c.b,
            c.ass_transparency()
        )
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

/// Parses HTML (`#RRGGBB`, `RRGGBB`, `#RRGGBBTT`, `RRGGBBTT`) or ASS (`&HBBGGRR&`, `&HTTBGGRR&`) input.
/// A colour without a transparency byte is opaque.
pub fn parse_colour_input(input: &str, with_alpha: bool) -> Option<ScriptColour> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
    {
        let hex = rest.strip_suffix('&').unwrap_or(rest);
        if hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(v) = u32::from_str_radix(hex, 16)
        {
            let b = ((v >> 16) & 0xff) as u8;
            let g = ((v >> 8) & 0xff) as u8;
            let r = (v & 0xff) as u8;
            return Some(ScriptColour::rgb(r, g, b));
        }
        if with_alpha
            && hex.len() == 8
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(v) = u32::from_str_radix(hex, 16)
        {
            let tt = ((v >> 24) & 0xff) as u8;
            let b = ((v >> 16) & 0xff) as u8;
            let g = ((v >> 8) & 0xff) as u8;
            let r = (v & 0xff) as u8;
            return Some(ScriptColour::from_rgb_ass_transparency(r, g, b, tt));
        }
        return None;
    }

    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let r = ((v >> 16) & 0xff) as u8;
        let g = ((v >> 8) & 0xff) as u8;
        let b = (v & 0xff) as u8;
        return Some(ScriptColour::rgb(r, g, b));
    }
    if with_alpha
        && hex.len() == 8
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        let r = ((v >> 24) & 0xff) as u8;
        let g = ((v >> 16) & 0xff) as u8;
        let b = ((v >> 8) & 0xff) as u8;
        let tt = (v & 0xff) as u8;
        return Some(ScriptColour::from_rgb_ass_transparency(r, g, b, tt));
    }
    None
}
