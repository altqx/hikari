use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use hikari_lua_protocol::{DialogRequest, DialogValue, initial_dialog_result};
use hikari_shell::I18nEntity;
use hikari_tools::export_steps::{ExportStepSettings, ExportStepValue};

use crate::script_dialog::{DialogShownOptions, ScriptDialogController, ScriptDialogView};

type SettingsHandler = Rc<dyn Fn(ExportStepSettings, &mut App)>;

fn dialog_value(value: &ExportStepValue) -> DialogValue {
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

fn step_value(value: DialogValue) -> Option<ExportStepValue> {
    match value {
        DialogValue::None => None,
        DialogValue::Boolean(on) => Some(ExportStepValue::Bool(on)),
        DialogValue::Integer(number) => Some(ExportStepValue::Int(i64::from(number))),
        DialogValue::Number(number) => Some(ExportStepValue::Float(number)),
        DialogValue::Text(text) => Some(ExportStepValue::Text(text)),
    }
}

fn settings_in(controller: &ScriptDialogController) -> ExportStepSettings {
    let values = controller.current_result(-1).values;
    (controller.controls().iter().zip(values))
        .filter(|(control, _)| !control.spec.name.is_empty())
        .filter_map(|(control, value)| Some((control.spec.name.clone(), step_value(value)?)))
        .collect()
}

/// The controls of an export filter's settings dialog, filled with `saved`. `on_change` gets the
/// settings they hold now and after every change.
pub fn filter_settings_view(
    dialog: DialogRequest,
    saved: &ExportStepSettings,
    i18n: Entity<I18nEntity>,
    on_change: SettingsHandler,
    cx: &mut App,
) -> Entity<ScriptDialogView> {
    let mut shown = initial_dialog_result(&dialog);
    for (control, value) in dialog.controls.iter().zip(&mut shown.values) {
        if let Some(saved) = saved.get(&control.name) {
            *value = dialog_value(saved);
        }
    }
    let mut controller = ScriptDialogController::new();
    let shown = DialogShownOptions {
        values: Some(shown),
        ..DialogShownOptions::default()
    };
    controller.present("", dialog, Box::new(|_| {}), "", shown);
    let mut known = settings_in(&controller);
    let view = cx.new(|cx| ScriptDialogView::embedded(controller, i18n, cx));
    on_change(known.clone(), cx);
    cx.observe(&view, move |view, cx| {
        let now = settings_in(view.read(cx).controller());
        if now != known {
            known = now.clone();
            on_change(now, cx);
        }
    })
    .detach();
    view
}
