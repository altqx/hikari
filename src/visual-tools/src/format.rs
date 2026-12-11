use std::fmt::Write;

/// Formats `value` matching legacy `snprintf("%5.3f", value)` with trailing zeros and `.` trimmed.
pub fn float_text(value: f32) -> String {
    let mut out = String::new();
    append_float_text(&mut out, value);
    out
}

/// Appends [`float_text`] to `out` without an intermediate allocation.
pub fn append_float_text(out: &mut String, value: f32) {
    let start = out.len();
    let _ = write!(out, "{:.3}", f64::from(value));
    let bytes = out.as_bytes();
    let mut end = bytes.len();
    while end > start + 1 {
        let last = bytes[end - 1];
        if last == b'0' {
            end -= 1;
        } else if last == b'.' {
            end -= 1;
            break;
        } else {
            break;
        }
    }
    out.truncate(end);
}

/// Formats a millisecond timestamp exactly when integral, else via [`float_text`].
pub fn time_text(value: f64) -> String {
    if value.is_finite() && value.round_ties_even() == value && value.abs() < 1e15 {
        (value as i64).to_string()
    } else {
        float_text(value as f32)
    }
}

/// Formats `value` to at most 2 decimals, collapsing values within `0.005` of zero to `"0"`.
pub fn formatted_2dp(mut value: f64) -> String {
    if value.abs() < 0.005 {
        value = 0.0;
    }
    let mut s = format!("{value:.2}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

/// Parses an entire ASCII decimal/float string (leading ASCII whitespace and `+` allowed).
pub fn parse_c_double(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'+' && (i + 1 >= bytes.len() || bytes[i + 1] != b'-') {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let tail = &text[i..];
    if !tail.is_ascii() {
        return None;
    }
    let b = tail.as_bytes();
    if b.first().copied() == Some(b' ')
        || b.last().copied().is_some_and(|c| c.is_ascii_whitespace())
    {
        return None;
    }
    let v: f64 = tail.parse().ok()?;
    v.is_finite().then_some(v)
}

/// Prefix-parses a C `atoi`-style integer, returning `0` on failure.
pub fn atoi_bytes(bytes: &[u8]) -> i32 {
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let mut val: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        val = val
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[i] - b'0'));
        i += 1;
    }
    if neg {
        val = val.saturating_neg();
    }
    val.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub fn atoi_str(text: &str) -> i32 {
    atoi_bytes(text.as_bytes())
}

/// Prefix-parses a float matching `std::from_chars` / `atof`, returning `0.0` on failure.
pub fn atof_str(text: &str) -> f64 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'+' {
        i += 1;
    }
    let start = i;
    if i < bytes.len() && bytes[i] == b'-' {
        i += 1;
    }
    let mut saw_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        saw_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            saw_digit = true;
            i += 1;
        }
    }
    if !saw_digit {
        return 0.0;
    }
    let mut end = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            end = j;
        }
    }
    text[start..end].parse::<f64>().unwrap_or(0.0)
}
