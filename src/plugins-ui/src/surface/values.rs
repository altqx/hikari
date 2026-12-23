use hikari_editor_core::TagColour;
use serde_json::{Map, Value, json};

const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

pub(crate) fn text<'a>(node: &'a Value, key: &str) -> &'a str {
    node.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn flag(node: &Value, key: &str) -> bool {
    node.get(key).and_then(Value::as_bool).unwrap_or_default()
}

pub(crate) fn number(node: &Value, key: &str) -> Option<f64> {
    node.get(key).and_then(Value::as_f64)
}

pub(crate) fn items<'a>(node: &'a Value, key: &str) -> &'a [Value] {
    node.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(crate) fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < MAX_EXACT_INTEGER {
        json!(value as i64)
    } else {
        json!(value)
    }
}

pub(crate) fn number_text(value: f64, node: &Value) -> String {
    let decimals = number(node, "decimals").unwrap_or_default() as usize;
    format!("{value:.*}", decimals.min(20))
}

/// The number the user typed into a `number` widget, kept inside its limits.
pub(crate) fn typed_number(typed: &str, node: &Value) -> Option<f64> {
    let value: f64 = typed.trim().replace(',', ".").parse().ok()?;
    value.is_finite().then(|| clamped(value, node))
}

pub(crate) fn clamped(value: f64, node: &Value) -> f64 {
    let value = number(node, "minimum").map_or(value, |low| value.max(low));
    number(node, "maximum").map_or(value, |high| value.min(high))
}

pub(crate) fn time_text(ms: f64) -> String {
    let cs = (ms.max(0.0) / 10.0).round() as u64;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6_000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

/// The milliseconds of a typed `h:mm:ss.cc`; the centiseconds may be missing.
pub(crate) fn typed_time(typed: &str) -> Option<f64> {
    let digits = |s: &str, most: usize| {
        let fits = (1..=most).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        fits.then(|| s.parse::<u32>().ok()).flatten().map(f64::from)
    };
    let (clock, cs) = match typed.trim().split_once(['.', ',']) {
        Some((clock, cs)) => {
            let scale = if cs.len() == 1 { 100.0 } else { 10.0 };
            (clock, digits(cs, 2)? * scale)
        }
        None => (typed.trim(), 0.0),
    };
    let mut parts = clock.split(':');
    let hours = digits(parts.next()?, 6)?;
    let minutes = digits(parts.next()?, 2)?;
    let seconds = digits(parts.next()?, 2)?;
    parts
        .next()
        .is_none()
        .then_some(((hours * 60.0 + minutes) * 60.0 + seconds) * 1000.0 + cs)
}

/// An ASS colour, `&H[AA]BBGGRR[&]`; white when `text` is something else.
pub(crate) fn ass_colour(text: &str) -> TagColour {
    let hex = text.trim_start_matches("&H").trim_end_matches('&');
    let value = u32::from_str_radix(hex, 16).unwrap_or(0x00FF_FFFF);
    let [a, b, g, r] = value.to_be_bytes();
    TagColour { r, g, b, a }
}

pub(crate) fn ass_text(colour: TagColour, alpha: bool) -> String {
    let TagColour { r, g, b, a } = colour;
    if alpha {
        format!("&H{a:02X}{b:02X}{g:02X}{r:02X}")
    } else {
        format!("&H{b:02X}{g:02X}{r:02X}&")
    }
}

pub(crate) fn given_colour(node: &Value) -> String {
    match node.get("value").and_then(Value::as_str) {
        Some(value) => value.to_owned(),
        None => ass_text(TagColour::rgb(255, 255, 255), flag(node, "alpha")),
    }
}

/// Keeps what the user entered among the surface's `values`, and says which waiting event of
/// `surface` the new one replaces.
pub(crate) fn take_event(
    surface: &str,
    event: &Map<String, Value>,
    values: &mut Map<String, Value>,
) -> Option<String> {
    let part = |key: &str| event.get(key).and_then(Value::as_str).unwrap_or_default();
    let (kind, widget) = (part("kind"), part("widget"));
    if matches!(kind, "change" | "select")
        && !widget.is_empty()
        && let Some(value) = event.get("value")
    {
        values.insert(widget.to_owned(), value.clone());
    }
    match kind {
        "change" => Some(format!("{surface}#change:{widget}")),
        "show" => Some(format!("{surface}#show")),
        "pointer" if part("type") == "move" => Some(format!("{surface}#move:{widget}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values_read_back_as_qt_final_reads_them() {
        for (typed, ms) in [
            ("0:00:05.20", Some(5_200.0)),
            ("1:02:03", Some(3_723_000.0)),
            (" 0:0:1,5 ", Some(1_500.0)),
            ("5.20", None),
            ("0:00:05.123", None),
            ("0:00:00:05", None),
        ] {
            assert_eq!(typed_time(typed), ms, "{typed}");
        }
        assert_eq!(time_text(3_723_456.0), "1:02:03.46");

        let limits = json!({"minimum": 1, "maximum": 17.5, "decimals": 1});
        assert_eq!(typed_number("12,5", &limits), Some(12.5));
        assert_eq!(typed_number("99", &limits), Some(17.5));
        assert_eq!(typed_number("x", &limits), None);

        for (text, alpha) in [("&H80010203", true), ("&H010203&", false)] {
            assert_eq!(ass_text(ass_colour(text), alpha), text);
        }
        assert_eq!(ass_colour("&H010203&"), TagColour::rgb(3, 2, 1));
    }

    #[test]
    fn events_keep_the_form_and_replace_only_the_same_edit() {
        let mut values = Map::new();
        let mut take = |event: Value| {
            let key = take_event("panel", event.as_object().unwrap(), &mut values);
            (key, values.clone())
        };
        let (typed, _) = take(json!({"kind": "change", "widget": "a", "value": "x"}));
        let (other, _) = take(json!({"kind": "change", "widget": "b", "value": 2}));
        assert_ne!(typed, other);
        let (click, values) = take(json!({"kind": "click", "widget": "go"}));
        assert_eq!(click, None);
        assert_eq!(Value::Object(values), json!({"a": "x", "b": 2}));
    }
}
