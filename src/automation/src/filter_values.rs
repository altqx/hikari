use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogValue, DialogValueType, dialog_value_type,
    initial_dialog_result,
};
use hikari_tools::export_steps::{ExportStepSettings, ExportStepValue};

/// `value` as `control` can hold it.
pub fn dialog_value_of(control: &DialogControl, value: &DialogValue) -> Option<DialogValue> {
    match dialog_value_type(&control.kind) {
        DialogValueType::None => Some(DialogValue::None),
        DialogValueType::Text => match value {
            DialogValue::Text(s) => Some(DialogValue::Text(s.clone())),
            _ => None,
        },
        DialogValueType::Integer => {
            let raw = match value {
                DialogValue::Integer(i) => *i,
                DialogValue::Number(d)
                    if d.is_finite()
                        && d.trunc() == *d
                        && *d >= f64::from(i32::MIN)
                        && *d <= f64::from(i32::MAX) =>
                {
                    *d as i32
                }
                _ => return None,
            };
            Some(DialogValue::Integer(
                raw.max(control.int_min).min(control.int_max),
            ))
        }
        DialogValueType::Number => {
            let raw = match value {
                DialogValue::Number(d) if d.is_finite() => *d,
                DialogValue::Integer(i) => f64::from(*i),
                _ => return None,
            };
            Some(DialogValue::Number(
                raw.max(control.number_min).min(control.number_max),
            ))
        }
        DialogValueType::Boolean => match value {
            DialogValue::Boolean(b) => Some(DialogValue::Boolean(*b)),
            _ => None,
        },
    }
}

pub fn dialog_value(value: &ExportStepValue) -> DialogValue {
    match value {
        ExportStepValue::Bool(on) => DialogValue::Boolean(*on),
        ExportStepValue::Int(number) => i32::try_from(*number).map_or_else(
            |_| DialogValue::Number(*number as f64),
            DialogValue::Integer,
        ),
        ExportStepValue::Float(number) => DialogValue::Number(*number),
        ExportStepValue::Text(text) => DialogValue::Text(text.clone()),
    }
}

pub fn step_value(value: DialogValue) -> Option<ExportStepValue> {
    match value {
        DialogValue::None => None,
        DialogValue::Boolean(on) => Some(ExportStepValue::Bool(on)),
        DialogValue::Integer(number) => Some(ExportStepValue::Int(i64::from(number))),
        DialogValue::Number(number) => Some(ExportStepValue::Float(number)),
        DialogValue::Text(text) => Some(ExportStepValue::Text(text)),
    }
}

/// What the filter whose settings are `dialog` gets: the saved values its controls can hold, and
/// the dialog's own for the rest.
pub fn filter_settings(dialog: &DialogRequest, saved: &ExportStepSettings) -> ExportStepSettings {
    let initial = initial_dialog_result(dialog).values;
    (dialog.controls.iter().zip(initial))
        .filter(|(control, _)| !control.name.is_empty())
        .filter_map(|(control, initial)| {
            let saved = (saved.get(&control.name))
                .and_then(|saved| dialog_value_of(control, &dialog_value(saved)));
            let value = step_value(saved.unwrap_or(initial))?;
            Some((control.name.clone(), value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_gets_its_own_defaults_for_what_is_not_saved_or_does_not_fit() {
        let control = |name: &str, kind: &str| DialogControl {
            name: name.to_owned(),
            kind: kind.to_owned(),
            text: "> ".to_owned(),
            int_value: 3,
            int_min: 0,
            int_max: 10,
            ..DialogControl::default()
        };
        let dialog = DialogRequest {
            controls: vec![
                control("", "label"),
                control("prefix", "edit"),
                control("size", "intedit"),
                control("rows", "intedit"),
            ],
            ..DialogRequest::default()
        };
        let text = |text: &str| ExportStepValue::Text(text.to_owned());
        let saved = ExportStepSettings::from([
            ("size".to_owned(), text("large")),
            ("rows".to_owned(), ExportStepValue::Int(99)),
            ("other".to_owned(), text("x")),
        ]);
        let expected = ExportStepSettings::from([
            ("prefix".to_owned(), text("> ")),
            ("size".to_owned(), ExportStepValue::Int(3)),
            ("rows".to_owned(), ExportStepValue::Int(10)),
        ]);
        assert_eq!(filter_settings(&dialog, &saved), expected);
    }
}
