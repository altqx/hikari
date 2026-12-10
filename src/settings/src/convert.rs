use crate::value::{SettingType, SettingValue};

/// Decimal text as an integer: spaces and tabs around it and one leading `+` are allowed, nothing else.
pub fn parse_integer(text: &str) -> Option<i64> {
    let text = text.trim_matches([' ', '\t']);
    let text = text.strip_prefix('+').unwrap_or(text);
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Text read as a bool: anything but "", "0" and "false" (in any ASCII case) is true.
fn text_is_true(text: &str) -> bool {
    !(text.is_empty() || text == "0" || text.eq_ignore_ascii_case("false"))
}

/// `value` as `to`, the way the INI adapter reads it.
pub fn convert(value: &SettingValue, to: SettingType) -> SettingValue {
    match (value, to) {
        (SettingValue::Bool(b), SettingType::Bool) => SettingValue::Bool(*b),
        (SettingValue::Int(i), SettingType::Bool) => SettingValue::Bool(*i != 0),
        (SettingValue::Text(s), SettingType::Bool) => SettingValue::Bool(text_is_true(s)),
        (SettingValue::List(l), SettingType::Bool) => {
            SettingValue::Bool(matches!(l.as_slice(), [one] if text_is_true(one)))
        }

        (SettingValue::Bool(b), SettingType::Int) => SettingValue::Int(i64::from(*b)),
        (SettingValue::Int(i), SettingType::Int) => SettingValue::Int(*i),
        (SettingValue::Text(s), SettingType::Int) => {
            SettingValue::Int(parse_integer(s).unwrap_or(0))
        }
        (SettingValue::List(l), SettingType::Int) => SettingValue::Int(match l.as_slice() {
            [one] => parse_integer(one).unwrap_or(0),
            _ => 0,
        }),

        (SettingValue::Bool(b), SettingType::String) => SettingValue::Text(b.to_string()),
        (SettingValue::Int(i), SettingType::String) => SettingValue::Text(i.to_string()),
        (SettingValue::Text(s), SettingType::String) => SettingValue::Text(s.clone()),
        (SettingValue::List(l), SettingType::String) => SettingValue::Text(match l.as_slice() {
            [one] => one.clone(),
            _ => String::new(),
        }),

        (SettingValue::Bool(b), SettingType::StringList) => SettingValue::List(vec![b.to_string()]),
        (SettingValue::Int(i), SettingType::StringList) => SettingValue::List(vec![i.to_string()]),
        (SettingValue::Text(s), SettingType::StringList) => SettingValue::List(vec![s.clone()]),
        (SettingValue::List(l), SettingType::StringList) => SettingValue::List(l.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_plus_or_a_lone_sign_is_no_number() {
        assert_eq!(parse_integer("++5"), None);
        assert_eq!(parse_integer("+-5"), Some(-5));
        assert_eq!(parse_integer("-"), None);
        assert_eq!(parse_integer(" \t42\t "), Some(42));
        assert_eq!(parse_integer("9223372036854775808"), None);
    }
}
