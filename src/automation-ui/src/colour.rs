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

fn hex_bytes(hex: &str) -> Option<[u8; 4]> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(u32::to_be_bytes)
}

/// Parses Aegisub legacy `#RRGGBB` or `#TTRRGGBB` (where `TT` is ASS transparency `255 - alpha`).
pub fn parse_legacy_colour(legacy: &str) -> ScriptColour {
    let hex = legacy.strip_prefix('#').unwrap_or(legacy);
    match (hex.len(), hex_bytes(hex)) {
        (8, Some([tt, r, g, b])) => ScriptColour::from_rgb_ass_transparency(r, g, b, tt),
        (6, Some([_, r, g, b])) => ScriptColour::rgb(r, g, b),
        _ => ScriptColour::default(),
    }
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
    if let Some(rest) = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
    {
        let hex = rest.strip_suffix('&').unwrap_or(rest);
        return match (hex.len(), hex_bytes(hex)?) {
            (6, [_, b, g, r]) => Some(ScriptColour::rgb(r, g, b)),
            (8, [tt, b, g, r]) if with_alpha => {
                Some(ScriptColour::from_rgb_ass_transparency(r, g, b, tt))
            }
            _ => None,
        };
    }

    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    match (hex.len(), hex_bytes(hex)?) {
        (6, [_, r, g, b]) => Some(ScriptColour::rgb(r, g, b)),
        (8, [r, g, b, tt]) if with_alpha => {
            Some(ScriptColour::from_rgb_ass_transparency(r, g, b, tt))
        }
        _ => None,
    }
}
