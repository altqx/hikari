use hikari_subtitle::DocumentTime;

/// Error returned when parsing a `.hss` timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeParseError {
    Empty,
    NegativeNotAllowed,
    InvalidSyntax,
    UnitOutOfRange,
    FractionTooLong,
    Overflow,
}

/// Parses a `.hss` timestamp into microseconds (`DocumentTime`).
///
/// Grammar: `[ "-" ] , [ [ hours , ":" ] , minutes , ":" ] , seconds , [ "." , fraction ]`
/// with 1..=6 fractional digits (microsecond precision). Minutes and seconds must be `< 60`
/// whenever a larger unit is present.
pub fn parse_hss_time(input: &str, allow_negative: bool) -> Result<DocumentTime, TimeParseError> {
    if input.is_empty() {
        return Err(TimeParseError::Empty);
    }
    let (negative, rest) = match input.strip_prefix('-') {
        Some(tail) => {
            if !allow_negative {
                return Err(TimeParseError::NegativeNotAllowed);
            }
            (true, tail)
        }
        None => (false, input),
    };
    if rest.is_empty() {
        return Err(TimeParseError::InvalidSyntax);
    }

    let (whole, frac_us) = match rest.split_once('.') {
        Some((w, f)) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return Err(TimeParseError::InvalidSyntax);
            }
            if f.len() > 6 {
                return Err(TimeParseError::FractionTooLong);
            }
            let mut value: i64 = 0;
            for b in f.bytes() {
                value = value * 10 + i64::from(b - b'0');
            }
            for _ in f.len()..6 {
                value *= 10;
            }
            (w, value)
        }
        None => (rest, 0),
    };

    let parts: Vec<&str> = whole.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(TimeParseError::InvalidSyntax);
    }

    let total_secs: i64 = match parts.as_slice() {
        [sec] => parse_digits(sec, 1, 2)?,
        [min, sec] => {
            let m = parse_digits(min, 1, 2)?;
            let s = parse_digits(sec, 1, 2)?;
            if s >= 60 {
                return Err(TimeParseError::UnitOutOfRange);
            }
            m.checked_mul(60)
                .and_then(|v| v.checked_add(s))
                .ok_or(TimeParseError::Overflow)?
        }
        [hour, min, sec] => {
            let h = parse_digits(hour, 1, usize::MAX)?;
            let m = parse_digits(min, 1, 2)?;
            let s = parse_digits(sec, 1, 2)?;
            if m >= 60 || s >= 60 {
                return Err(TimeParseError::UnitOutOfRange);
            }
            h.checked_mul(3600)
                .and_then(|v| v.checked_add(m * 60))
                .and_then(|v| v.checked_add(s))
                .ok_or(TimeParseError::Overflow)?
        }
        _ => return Err(TimeParseError::InvalidSyntax),
    };

    let abs_us = total_secs
        .checked_mul(1_000_000)
        .and_then(|v| v.checked_add(frac_us))
        .ok_or(TimeParseError::Overflow)?;
    let signed_us = if negative {
        abs_us.checked_neg().ok_or(TimeParseError::Overflow)?
    } else {
        abs_us
    };
    Ok(DocumentTime::from_microseconds(signed_us))
}

fn parse_digits(s: &str, min_len: usize, max_len: usize) -> Result<i64, TimeParseError> {
    if s.len() < min_len || s.len() > max_len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(TimeParseError::InvalidSyntax);
    }
    let mut acc: i64 = 0;
    for b in s.bytes() {
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add(i64::from(b - b'0')))
            .ok_or(TimeParseError::Overflow)?;
    }
    Ok(acc)
}

/// Formats a timestamp in shortest `.hss` form rounded to the nearest millisecond.
pub fn format_hss_time(time: DocumentTime) -> String {
    let us = time.microseconds();
    let negative = us < 0;
    let abs_us = us.unsigned_abs();
    let total_ms = (abs_us + 500) / 1000;
    if total_ms == 0 {
        return "0".to_owned();
    }
    let ms = (total_ms % 1000) as u32;
    let total_secs = total_ms / 1000;
    let secs = (total_secs % 60) as u32;
    let total_mins = total_secs / 60;
    let mins = (total_mins % 60) as u32;
    let hours = total_mins / 60;

    let mut out = String::with_capacity(16);
    if negative {
        out.push('-');
    }
    if hours > 0 {
        out.push_str(&format!("{hours}:{mins:02}:{secs:02}"));
    } else if mins > 0 {
        out.push_str(&format!("{mins}:{secs:02}"));
    } else {
        out.push_str(&format!("{secs}"));
    }
    if ms > 0 {
        let mut frac = format!("{ms:03}");
        while frac.ends_with('0') {
            frac.pop();
        }
        out.push('.');
        out.push_str(&frac);
    }
    out
}

/// Formats a finite `f64` in canonical `.hss` decimal form: shortest representation with no `+`,
/// no exponent, no trailing `.0`, and `-0` normalized to `0`.
pub fn format_hss_number(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".to_owned();
    }
    let mut s = value.to_string();
    if let Some(stripped) = s.strip_suffix(".0") {
        s = stripped.to_owned();
    }
    if s == "-0" {
        return "0".to_owned();
    }
    s
}

/// Parses a decimal number as used in `.hss` fields (rejects NaN, Inf, and leading `+`).
pub fn parse_hss_number(input: &str) -> Option<f64> {
    if input.is_empty() || input.starts_with('+') {
        return None;
    }
    let v: f64 = input.parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

/// Returns true if `input` is a valid `&HAABBGGRR` ASS colour (8 hex digits).
pub fn is_valid_ass_colour(input: &str) -> bool {
    let Some(hex) = input
        .strip_prefix("&H")
        .or_else(|| input.strip_prefix("&h"))
    else {
        return false;
    };
    hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Normalizes a valid ASS colour to `&H` plus 8 uppercase hex digits.
pub fn canonical_ass_colour(input: &str) -> Option<String> {
    let hex = input
        .strip_prefix("&H")
        .or_else(|| input.strip_prefix("&h"))?;
    if hex.len() != 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = String::with_capacity(10);
    out.push_str("&H");
    for b in hex.bytes() {
        out.push((b as char).to_ascii_uppercase());
    }
    Some(out)
}

/// Extracts an episode string from a file name: `S01E04` yields `"04"`,
/// otherwise the last run of ASCII digits not immediately followed by `p` or `i`.
pub fn extract_episode_from_filename(filename: &str) -> Option<String> {
    let stem = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = stem.rsplit_once('.').map_or(stem, |(base, _)| base);

    let bytes = stem.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'S' | b's') {
            let mut j = i + 1;
            let s_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > s_start && j < bytes.len() && matches!(bytes[j], b'E' | b'e') {
                let e_start = j + 1;
                let mut k = e_start;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > e_start {
                    return Some(stem[e_start..k].to_owned());
                }
            }
        }
        i += 1;
    }

    let mut last: Option<&str> = None;
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx].is_ascii_digit() {
            let start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            let followed_by_resolution =
                idx < bytes.len() && matches!(bytes[idx], b'p' | b'P' | b'i' | b'I');
            if !followed_by_resolution {
                last = Some(&stem[start..idx]);
            }
        } else {
            idx += 1;
        }
    }
    last.map(ToOwned::to_owned)
}
