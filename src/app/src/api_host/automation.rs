use gpui::App;
use hikari_api::{DialogAnswer, DialogControlInfo};
use hikari_automation::script_file_name;
use hikari_automation_ui::{
    AutomationRuntimeEvent, AutomationRuntimeHandle, FinishedRun, RecordedDialogAnswer,
};

use super::{AppApi, is_api_busy, with_api_host};

fn dialog_answer(answered: &RecordedDialogAnswer) -> DialogAnswer {
    let controls = answered.controls.iter().map(|control| DialogControlInfo {
        name: control.name.clone(),
        kind: control.kind.clone(),
        label: control.label.clone(),
        hint: control.hint.clone(),
        items: control.items.clone(),
        min: control.min,
        max: control.max,
        step: control.step,
    });
    DialogAnswer {
        key: answered.key.clone(),
        values: answered.json_values(),
        button: answered.button_label.clone(),
        controls: controls.collect(),
    }
}

fn announce(run: &FinishedRun, cx: &mut App) {
    let Some(document) = run.document.filter(|_| !is_api_busy(cx)) else {
        return;
    };
    let dialogs: Vec<_> = run.dialogs.iter().map(dialog_answer).collect();
    with_api_host(cx, |api, host| {
        api.macro_ran(
            host,
            document,
            script_file_name(&run.script),
            &run.macro_name,
            run.outcome.as_str(),
            &dialogs,
        );
    });
}

/// Announces the macros that ran, once there is something to run them.
pub(super) fn watch_macros(cx: &mut App) {
    follow_macros(cx);
    cx.observe_global::<AutomationRuntimeHandle>(follow_macros)
        .detach();
}

fn follow_macros(cx: &mut App) {
    let Some(runtime) = cx
        .try_global::<AutomationRuntimeHandle>()
        .map(|handle| handle.0.clone())
    else {
        return;
    };
    let sub = cx.subscribe(&runtime, |_, event: &AutomationRuntimeEvent, cx| {
        if let AutomationRuntimeEvent::RunFinished(run) = event {
            announce(run, cx);
        }
    });
    cx.global_mut::<AppApi>().macros_sub = Some(sub);
}
