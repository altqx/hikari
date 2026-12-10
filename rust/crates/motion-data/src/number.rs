/// A whole field read as `std::from_chars` reads a `double` (general format): no `+`, no hex,
/// `inf`, `infinity`, `nan` and `nan(...)` in any case, and out of range is no number.
pub fn number(field: &[u8]) -> Option<f64> {
    let (negative, rest) = match field.split_first() {
        Some((b'-', rest)) => (true, rest),
        _ => (false, field),
    };
    let signed = |value: f64| if negative { -value } else { value };
    if rest.eq_ignore_ascii_case(b"inf") || rest.eq_ignore_ascii_case(b"infinity") {
        return Some(signed(f64::INFINITY));
    }
    if is_nan(rest) {
        return Some(signed(f64::NAN));
    }
    let digits = decimal_digits(rest)?;
    let value: f64 = std::str::from_utf8(field).ok()?.parse().ok()?;
    let underflow = value == 0.0 && digits.iter().any(|&d| d != b'0');
    (value.is_finite() && !underflow).then_some(value)
}

fn is_nan(text: &[u8]) -> bool {
    let Some(tail) = text
        .get(..3)
        .filter(|head| head.eq_ignore_ascii_case(b"nan"))
        .map(|_| &text[3..])
    else {
        return false;
    };
    match tail {
        [] => true,
        [b'(', inner @ .., b')'] => inner
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_'),
        _ => false,
    }
}

/// The mantissa's digits when `text` is `digits[.digits][e[+-]digits]` with at least one mantissa digit.
fn decimal_digits(text: &[u8]) -> Option<Vec<u8>> {
    let mantissa_end = text
        .iter()
        .position(|&c| c == b'e' || c == b'E')
        .unwrap_or(text.len());
    let (mantissa, exponent) = text.split_at(mantissa_end);
    let mut points = 0;
    let mut digits = Vec::with_capacity(mantissa.len());
    for &c in mantissa {
        match c {
            b'0'..=b'9' => digits.push(c),
            b'.' => points += 1,
            _ => return None,
        }
    }
    if digits.is_empty() || points > 1 {
        return None;
    }
    if let Some((_, power)) = exponent.split_first() {
        let power = power
            .strip_prefix(b"+")
            .or_else(|| power.strip_prefix(b"-"))
            .unwrap_or(power);
        if power.is_empty() || !power.iter().all(u8::is_ascii_digit) {
            return None;
        }
    }
    Some(digits)
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn decimals_read_whole_and_unsigned_or_minus() {
        assert_eq!(number(b"1.5"), Some(1.5));
        assert_eq!(number(b"-2.25"), Some(-2.25));
        assert_eq!(number(b"1."), Some(1.0));
        assert_eq!(number(b".5"), Some(0.5));
        assert_eq!(number(b"007"), Some(7.0));
        assert_eq!(number(b"1e5"), Some(1e5));
        assert_eq!(number(b"1E+2"), Some(100.0));
        assert_eq!(number(b"25e-1"), Some(2.5));
    }

    #[test]
    fn minus_zero_keeps_its_sign() {
        assert!(number(b"-0").is_some_and(|v| v == 0.0 && v.is_sign_negative()));
    }

    #[test]
    fn what_from_chars_refuses_is_no_number() {
        for field in [
            &b""[..],
            b"-",
            b".",
            b"-.",
            b"+1",
            b" 1",
            b"1 ",
            b"1e",
            b"1e+",
            b"1e-",
            b"e5",
            b"1.2.3",
            b"0x10",
            b"1,5",
            b"--1",
            b"\xff",
            b"1\xff",
            b"infin",
            b"in",
            b"+inf",
            b"nan(",
            b"nan(a b)",
            b"nanx",
        ] {
            assert_eq!(number(field), None, "{:?}", String::from_utf8_lossy(field));
        }
    }

    #[test]
    fn infinities_and_nans_read_in_any_case() {
        assert_eq!(number(b"inf"), Some(f64::INFINITY));
        assert_eq!(number(b"-Infinity"), Some(f64::NEG_INFINITY));
        assert_eq!(number(b"INF"), Some(f64::INFINITY));
        assert!(number(b"nan").is_some_and(|v| v.is_nan() && v.is_sign_positive()));
        assert!(number(b"-NaN").is_some_and(|v| v.is_nan() && v.is_sign_negative()));
        assert!(number(b"nan()").is_some_and(f64::is_nan));
        assert!(number(b"nan(ind_0)").is_some_and(f64::is_nan));
    }

    #[test]
    fn out_of_range_is_no_number() {
        assert_eq!(number(b"1e400"), None);
        assert_eq!(number(b"-1e400"), None);
        assert_eq!(number(b"1e-400"), None);
        assert_eq!(number(b"2e-324"), None);
        assert_eq!(number(b"0e-400"), Some(0.0));
        assert_eq!(number(b"0.000e999999"), Some(0.0));
        assert_eq!(number(b"5e-324"), Some(5e-324));
        assert_eq!(number(b"1.7976931348623157e308"), Some(f64::MAX));
    }
}
