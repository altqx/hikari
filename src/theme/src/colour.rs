/// Packed `0xAARRGGBB` colour token.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Colour(pub u32);

impl Colour {
    pub const BLACK: Self = Self(0xFF00_0000);
    pub const WHITE: Self = Self(0xFFFF_FFFF);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self(0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    pub const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    pub const fn a(self) -> u8 {
        (self.0 >> 24) as u8
    }

    pub const fn r(self) -> u8 {
        ((self.0 >> 16) & 0xFF) as u8
    }

    pub const fn g(self) -> u8 {
        ((self.0 >> 8) & 0xFF) as u8
    }

    pub const fn b(self) -> u8 {
        (self.0 & 0xFF) as u8
    }

    pub const fn opaque(self) -> Self {
        Self(self.0 | 0xFF00_0000)
    }

    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self((self.0 & 0x00FF_FFFF) | ((alpha as u32) << 24))
    }

    /// Packed `0xRRGGBBAA` form suitable for GPUI `rgba(...)`.
    pub const fn to_rgba_u32(self) -> u32 {
        ((self.0 & 0x00FF_FFFF) << 8) | (self.a() as u32)
    }

    pub fn to_gpui_rgba(self) -> gpui::Rgba {
        gpui::rgba(self.to_rgba_u32())
    }

    pub fn to_hsla(self) -> gpui::Hsla {
        gpui::Hsla::from(self.to_gpui_rgba())
    }

    pub const fn to_icon_rgb(self) -> hikari_icon_cache::Rgb {
        hikari_icon_cache::Rgb {
            r: self.r(),
            g: self.g(),
            b: self.b(),
        }
    }

    pub fn to_rgba_f32(self) -> [f32; 4] {
        [
            self.r() as f32 / 255.0,
            self.g() as f32 / 255.0,
            self.b() as f32 / 255.0,
            self.a() as f32 / 255.0,
        ]
    }

    /// Parses `#RRGGBB` or `#RRGGBBAA` (when `allow_alpha` is true).
    pub fn from_hex(text: &str, allow_alpha: bool) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        let valid_len = hex.len() == 6 || (allow_alpha && hex.len() == 8);
        if !valid_len || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut val = 0u32;
        for b in hex.bytes() {
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                _ => return None,
            };
            val = (val << 4) | digit;
        }
        if hex.len() == 6 {
            Some(Self(0xFF00_0000 | val))
        } else {
            Some(Self(((val & 0xFF) << 24) | (val >> 8)))
        }
    }

    pub fn to_hex(self) -> String {
        if self.a() == 0xFF {
            format!("#{:06X}", self.0 & 0x00FF_FFFF)
        } else {
            format!("#{:06X}{:02X}", self.0 & 0x00FF_FFFF, self.a())
        }
    }

    pub fn to_rgb_hex(self) -> String {
        format!("#{:06X}", self.0 & 0x00FF_FFFF)
    }

    /// Alpha-composites `self` over opaque `under`.
    pub fn composite(self, under: Self) -> Self {
        let a = self.a() as f64 / 255.0;
        let mix = |o: u8, u: u8| -> u8 { (o as f64 * a + u as f64 * (1.0 - a)).round() as u8 };
        Self::from_rgb(
            mix(self.r(), under.r()),
            mix(self.g(), under.g()),
            mix(self.b(), under.b()),
        )
    }

    /// WCAG 2.1 contrast ratio between two opaque colours.
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let lum = |c: Self| -> f64 {
            let ch = |v: u8| -> f64 {
                let s = v as f64 / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        };
        let x = lum(self);
        let y = lum(other);
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Black or white, whichever contrasts more with `background`.
    pub fn readable_on(background: Self) -> Self {
        if Self::BLACK.contrast_ratio(background) >= Self::WHITE.contrast_ratio(background) {
            Self::BLACK
        } else {
            Self::WHITE
        }
    }
}

impl From<Colour> for gpui::Rgba {
    fn from(value: Colour) -> Self {
        value.to_gpui_rgba()
    }
}

impl From<Colour> for gpui::Hsla {
    fn from(value: Colour) -> Self {
        value.to_hsla()
    }
}
