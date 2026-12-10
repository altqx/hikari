/// An RGBA colour parsed from an ASS override tag (`&HBBGGRR&`, `&HAABBGGRR&`, `#RRGGBB`, or decimal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Parses a trimmed decimal floating-point number (optional leading `+`), returning `None` if trailing text remains.
pub fn parse_number(value: &str) -> Option<f64> {
    let trimmed = value.trim_matches(|c| matches!(c, ' ' | '\t'));
    let s = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if s.is_empty() {
        return None;
    }
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

/// Parses the leading hexadecimal integer of an ASS colour/alpha value (`&H...&`), ignoring leading whitespace, `&`, `H`, `h`.
pub fn parse_hex(value: &str) -> Option<u32> {
    let mut s = value.trim_matches(|c| matches!(c, ' ' | '\t'));
    s = s.trim_start_matches(['&', 'H', 'h']);
    let digits_len = s.bytes().take_while(u8::is_ascii_hexdigit).count();
    if digits_len == 0 {
        return None;
    }
    u32::from_str_radix(&s[..digits_len], 16).ok()
}

/// Parses an ASS colour tag value matching `core::legacy::colour`.
pub fn parse_colour(value: &str) -> Colour {
    let trimmed = value.trim();
    if is_signed_decimal(trimmed)
        && let Ok(v) = trimmed.parse::<i64>()
    {
        return Colour {
            r: (v & 0xFF) as u8,
            g: ((v >> 8) & 0xFF) as u8,
            b: ((v >> 16) & 0xFF) as u8,
            a: ((v >> 24) & 0xFF) as u8,
        };
    }
    let html = value.starts_with('#');
    let mut cleaned = [0u8; 16];
    let mut len = 0usize;
    for b in value.bytes() {
        let up = b.to_ascii_uppercase();
        if matches!(up, b'&' | b'H' | b'#') {
            continue;
        }
        if len < cleaned.len() {
            cleaned[len] = up;
            len += 1;
        }
    }
    let mut s = &cleaned[..len];
    let mut a = 0u8;
    if s.len() > 7 {
        a = hex_pair(&s[..2]);
        s = &s[2..];
    }
    let mut blue = hex_pair(slice_pair(s, 0, 2));
    let green = hex_pair(slice_pair(s, 2, 4));
    let mut red = hex_pair(slice_pair(s, 4, 6));
    if html {
        std::mem::swap(&mut red, &mut blue);
    }
    Colour {
        r: red,
        g: green,
        b: blue,
        a,
    }
}

/// Formats `v` with at most `decimals` fractional digits, stripping trailing zeros and `-0`.
pub fn format_fixed(v: f64, decimals: usize) -> String {
    let mut s = format!("{v:.decimals$}");
    if decimals > 0 {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        return String::from("0");
    }
    s
}

/// Formats an RGB colour in ASS BGR hex (`&HBBGGRR&`).
pub fn format_colour(r: u8, g: u8, b: u8) -> String {
    format!("&H{b:02X}{g:02X}{r:02X}&")
}

/// Formats an alpha byte in ASS hex (`&HAA&`).
pub fn format_alpha(a: u8) -> String {
    format!("&H{a:02X}&")
}

fn is_signed_decimal(s: &str) -> bool {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn slice_pair(s: &[u8], start: usize, end: usize) -> &[u8] {
    if start >= s.len() {
        &[]
    } else {
        &s[start..end.min(s.len())]
    }
}

fn hex_pair(bytes: &[u8]) -> u8 {
    let Ok(s) = std::str::from_utf8(bytes) else {
        return 0;
    };
    u8::from_str_radix(s, 16).unwrap_or(0)
}
