use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{App, AsyncApp, Entity};
use hikari_api::{
    AutomationHost, DialogAnswer, DialogControlInfo, LuaRun, LuaScript, LuaStart, MacroInfo,
    MacroRequest, MacroStart,
};
use hikari_automation::script_file_name;
use hikari_automation_ui::{
    ApprovedScript, ApprovedScriptEnd, AutomationRuntime, AutomationRuntimeEvent,
    AutomationRuntimeHandle, FinishedRun, GivenAnswer, GivenAnswers, MacroOutcome,
    MacroRequest as RequestedMacro, NotStarted, RecordedDialogAnswer, ScriptNotStarted,
};
use hikari_lua_protocol::{DialogValue, ScriptState};
use hikari_shell::active_settings_window;
use serde_json::Value;

use super::ports::AppCell;
use super::slow::{Done, SlowWork, Wanted};
use super::{AppApi, is_api_busy, with_api_host, with_i18n};
use crate::agent_scripts;

pub(super) struct AutomationPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) slow: &'a RefCell<SlowWork>,
}

impl AutomationPort<'_, '_> {
    fn ask_macro(&mut self, request: MacroRequest, wait: bool) -> Result<LuaRun, MacroStart> {
        let wanted = Wanted::Macro { request, wait };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::Macro(ended)) => ended,
            _ => Err(MacroStart::Busy),
        }
    }
}

impl AutomationHost for AutomationPort<'_, '_> {
    fn macros(&self) -> Vec<MacroInfo> {
        self.cx.read(listed_macros)
    }

    fn run_macro(&mut self, request: MacroRequest) -> Result<LuaRun, MacroStart> {
        self.ask_macro(request, true)
    }

    fn start_macro(&mut self, request: MacroRequest) -> Result<(), MacroStart> {
        self.ask_macro(request, false).map(|_| ())
    }

    fn has_run_macro(&self) -> bool {
        self.slow.borrow().has_run_macro()
    }

    fn run_script(&mut self, script: LuaScript) -> Result<LuaRun, LuaStart> {
        match self.slow.borrow_mut().ask(Wanted::Script(script)) {
            Some(Done::Script(ended)) => ended,
            _ => Err(LuaStart::Started),
        }
    }
}

fn listed_macros(cx: &App) -> Vec<MacroInfo> {
    let Some(runtime) = runtime(cx) else {
        return Vec::new();
    };
    let runtime = runtime.read(cx);
    let window = active_settings_window(cx);
    let hidden = with_i18n(cx, |i18n| {
        i18n.get("automation-this-window-s-project-doesn")
            .into_owned()
    });
    let mut out = Vec::new();
    for script in runtime.scripts() {
        if !matches!(script.state, ScriptState::Ready | ScriptState::Running) {
            continue;
        }
        let shown = runtime.shown_in(&script.path, window);
        let macros = script.info.macros.iter().enumerate();
        out.extend(macros.map(|(ordinal, entry)| MacroInfo {
            script: script.info.name.clone(),
            file: script_file_name(&script.path).to_owned(),
            macro_name: entry.name.clone(),
            ordinal,
            description: entry.description.clone(),
            enabled: shown,
            disabled_reason: if shown { String::new() } else { hidden.clone() },
            keys: Vec::new(),
        }));
    }
    out
}

fn runtime(cx: &App) -> Option<Entity<AutomationRuntime>> {
    cx.try_global::<AutomationRuntimeHandle>()
        .map(|runtime| runtime.0.clone())
}

/// Runs a macro and answers once it ended, or once it started when nobody `wait`s for it.
pub(super) async fn run_macro(
    request: MacroRequest,
    wait: bool,
    cx: &mut AsyncApp,
) -> Result<LuaRun, MacroStart> {
    let (ended, _watching) = cx.update(|cx| start_macro(request, cx))?;
    if !wait {
        return Ok(LuaRun::default());
    }
    Ok(match ended.await {
        Ok(finished) => lua_run(&finished),
        Err(_) => lost(),
    })
}

fn start_macro(
    request: MacroRequest,
    cx: &mut App,
) -> Result<(oneshot::Receiver<Rc<FinishedRun>>, gpui::Subscription), MacroStart> {
    let runtime = runtime(cx).ok_or(MacroStart::NotFound)?;
    let request = RequestedMacro {
        file: request.file,
        macro_name: request.macro_name,
        answers: GivenAnswers {
            dialogs: request.answers.into_iter().map(given_answer).collect(),
            show: request.show_answered,
        },
    };
    let run = runtime
        .update(cx, |runtime, cx| runtime.run_requested(request, cx))
        .map_err(|why| match why {
            NotStarted::Busy => MacroStart::Busy,
            NotStarted::NotFound => MacroStart::NotFound,
            NotStarted::Ambiguous => MacroStart::Ambiguous,
            NotStarted::NotApproved => MacroStart::NotApproved,
            NotStarted::NoDocument => MacroStart::NoDocument,
            NotStarted::Disabled => MacroStart::Disabled,
        })?;
    let (done, ended) = oneshot::channel();
    let mut done = Some(done);
    let watching = cx.subscribe(&runtime, move |_, event: &AutomationRuntimeEvent, _| {
        if let AutomationRuntimeEvent::RunFinished(finished) = event
            && finished.run == run
            && let Some(done) = done.take()
        {
            let _ = done.send(Rc::clone(finished));
        }
    });
    Ok((ended, watching))
}

pub(super) async fn run_script(script: LuaScript, cx: &mut AsyncApp) -> Result<LuaRun, LuaStart> {
    let file = format!("{}.lua", script.name);
    let macro_name = script.macro_name.clone();
    let ended = cx.update(|cx| start_script(script, file.clone(), cx))?;
    let run = match ended.await {
        Ok(ApprovedScriptEnd::Ran(finished)) => lua_run(&finished),
        Ok(ApprovedScriptEnd::NotValid(finished)) => LuaRun {
            outcome: "invalid".to_owned(),
            ..lua_run(&finished)
        },
        Ok(ApprovedScriptEnd::LoadFailed(message) | ApprovedScriptEnd::NotStarted(message)) => {
            LuaRun {
                outcome: MacroOutcome::Failed.as_str().to_owned(),
                message,
                ..LuaRun::default()
            }
        }
        Ok(ApprovedScriptEnd::Cancelled(message)) => LuaRun {
            outcome: MacroOutcome::Cancelled.as_str().to_owned(),
            message,
            ..LuaRun::default()
        },
        Ok(ApprovedScriptEnd::OtherDocument) => LuaRun {
            outcome: MacroOutcome::Failed.as_str().to_owned(),
            message: "Another document became active while the script loaded, so it didn't run."
                .to_owned(),
            ..LuaRun::default()
        },
        Ok(ApprovedScriptEnd::NoSuchMacro) => LuaRun {
            outcome: "invalid".to_owned(),
            message: if macro_name.is_empty() {
                "The script registers no macro.".to_owned()
            } else {
                format!("The script registers no macro named \"{macro_name}\".")
            },
            ..LuaRun::default()
        },
        Err(_) => lost(),
    };
    Ok(LuaRun { file, ..run })
}

fn start_script(
    script: LuaScript,
    file: String,
    cx: &mut App,
) -> Result<oneshot::Receiver<ApprovedScriptEnd>, LuaStart> {
    let folder = scripts_folder(cx).ok_or(LuaStart::NotSaved)?;
    let runtime = runtime(cx).ok_or(LuaStart::NotSaved)?;
    let script = ApprovedScript {
        folder,
        file,
        text: script.text,
        macro_name: script.macro_name,
    };
    runtime
        .update(cx, |runtime, cx| runtime.run_approved_script(script, cx))
        .map_err(|why| match why {
            ScriptNotStarted::Busy => LuaStart::Busy,
            ScriptNotStarted::NoDocument => LuaStart::NoDocument,
            ScriptNotStarted::NotSaved => LuaStart::NotSaved,
        })
}

fn scripts_folder(cx: &App) -> Option<PathBuf> {
    let user_folder = cx.try_global::<AppApi>()?.user_folder.as_deref()?;
    Some(agent_scripts::scripts_folder(user_folder))
}

fn lost() -> LuaRun {
    LuaRun {
        outcome: MacroOutcome::Lost.as_str().to_owned(),
        ..LuaRun::default()
    }
}

fn lua_run(finished: &FinishedRun) -> LuaRun {
    LuaRun {
        outcome: finished.outcome.as_str().to_owned(),
        message: finished.message.clone(),
        log: finished.log.clone(),
        file: script_file_name(&finished.script).to_owned(),
        document: finished.document,
        dialogs: finished.dialogs.iter().map(dialog_answer).collect(),
    }
}

fn given_answer(answer: DialogAnswer) -> GivenAnswer {
    let values = answer.values.into_iter();
    GivenAnswer {
        key: answer.key,
        values: values
            .map(|(name, value)| (name, dialog_value(&value)))
            .collect(),
        button: answer.button,
        controls: answer
            .controls
            .into_iter()
            .map(|control| hikari_automation_ui::DialogControlInfo {
                name: control.name,
                kind: control.kind,
                label: control.label,
                hint: control.hint,
                items: control.items,
                min: control.min,
                max: control.max,
                step: control.step,
            })
            .collect(),
    }
}

fn dialog_value(value: &Value) -> DialogValue {
    let whole = value.as_i64().and_then(|whole| i32::try_from(whole).ok());
    match value {
        Value::String(text) => DialogValue::Text(text.clone()),
        Value::Bool(on) => DialogValue::Boolean(*on),
        _ => whole
            .map(DialogValue::Integer)
            .or_else(|| value.as_f64().map(DialogValue::Number))
            .unwrap_or(DialogValue::None),
    }
}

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
