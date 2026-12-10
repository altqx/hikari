/// C's `%f`, with glibc's spelling of infinities and NaNs.
pub fn fixed(value: f64) -> String {
    non_finite(value).unwrap_or_else(|| format!("{value:.6}"))
}

/// C's `%.6g`, with glibc's spelling of infinities and NaNs.
pub fn general(value: f64) -> String {
    const PRECISION: i32 = 6;
    if let Some(text) = non_finite(value) {
        return text;
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let scientific = format!("{:.*e}", (PRECISION - 1) as usize, value);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("LowerExp writes an exponent");
    let exponent: i32 = exponent
        .parse()
        .expect("LowerExp writes a decimal exponent");
    if (-4..PRECISION).contains(&exponent) {
        let decimals = (PRECISION - 1 - exponent) as usize;
        return without_trailing_zeros(&format!("{value:.decimals$}")).to_owned();
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!(
        "{}e{sign}{:02}",
        without_trailing_zeros(mantissa),
        exponent.unsigned_abs()
    )
}

fn non_finite(value: f64) -> Option<String> {
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if value.is_nan() {
        Some(format!("{sign}nan"))
    } else if value.is_infinite() {
        Some(format!("{sign}inf"))
    } else {
        None
    }
}

fn without_trailing_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::{fixed, general};

    #[test]
    fn fixed_rounds_the_exact_value_ties_to_even() {
        assert_eq!(fixed(0.0), "0.000000");
        assert_eq!(fixed(-0.0), "-0.000000");
        assert_eq!(fixed(1.5), "1.500000");
        assert_eq!(fixed(-1e-7), "-0.000000");
        assert_eq!(fixed(0.0078125), "0.007812");
        assert_eq!(fixed(0.0234375), "0.023438");
        assert_eq!(fixed(1234567.0), "1234567.000000");
    }

    #[test]
    fn general_drops_trailing_zeros_and_switches_to_an_exponent() {
        assert_eq!(general(0.0), "0");
        assert_eq!(general(-0.0), "-0");
        assert_eq!(general(23.976), "23.976");
        assert_eq!(general(29.97002997002997), "29.97");
        assert_eq!(general(25.0), "25");
        assert_eq!(general(100000.0), "100000");
        assert_eq!(general(999999.5), "1e+06");
        assert_eq!(general(1234567.0), "1.23457e+06");
        assert_eq!(general(0.0001), "0.0001");
        assert_eq!(general(0.00001), "1e-05");
        assert_eq!(general(-0.000123456789), "-0.000123457");
        assert_eq!(general(1e100), "1e+100");
    }

    #[test]
    fn non_finite_values_take_glibc_spelling() {
        assert_eq!(fixed(f64::INFINITY), "inf");
        assert_eq!(fixed(f64::NEG_INFINITY), "-inf");
        assert_eq!(fixed(f64::NAN), "nan");
        assert_eq!(fixed(-f64::NAN), "-nan");
        assert_eq!(general(f64::NEG_INFINITY), "-inf");
        assert_eq!(general(-f64::NAN), "-nan");
    }
}
