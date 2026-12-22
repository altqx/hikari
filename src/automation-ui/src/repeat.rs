use std::cell::OnceCell;
use std::collections::BTreeMap;

use hikari_automation::{AutomationRegistry, MacroIdentity};
use hikari_i18n::{FluentArgs, I18n};
use hikari_lua_protocol::{
    DialogRequest, DialogResult, DialogValue, DialogValueType, dialog_value_type,
    initial_dialog_result,
};
use hikari_settings::{Settings, SettingsStorage, ids};

use crate::dialog_memory::{
    LastDialogAnswer, NamedDialogValues, dialog_memory_key, filled_by_name, is_question,
    named_dialog_values, replayed_answer, safe_prefill,
};
use crate::script_dialog::parse_mnemonic_label;

thread_local! {
    static REPEAT_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

fn tr(id: &str) -> String {
    REPEAT_I18N.with(|cell| cell.get_or_init(I18n::bundled).get(id).into_owned())
}

fn tr_1(id: &str, arg1: &str) -> String {
    REPEAT_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        i18n.format(id, &args)
    })
}

fn tr_2(id: &str, arg1: &str, arg2: &str) -> String {
    REPEAT_I18N.with(|cell| {
        let i18n = cell.get_or_init(I18n::bundled);
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        i18n.format(id, &args)
    })
}

pub fn same_dialog_shape(a: &DialogRequest, b: &DialogRequest) -> bool {
    a.controls.len() == b.controls.len()
        && a.buttons == b.buttons
        && a.button_ids == b.button_ids
        && a.controls.iter().zip(&b.controls).all(|(x, y)| {
            x.kind == y.kind
                && x.name == y.name
                && x.x == y.x
                && x.y == y.y
                && x.width == y.width
                && x.height == y.height
                && x.items == y.items
                && x.label == y.label
                && x.hint == y.hint
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueBearingControlSummary {
    pub kind: String,
    pub name: String,
    pub label: String,
    pub items: Vec<String>,
}

/// Lists only value-bearing named controls from `request` (omitting labels) for plugin `macro.ran` events.
pub fn value_bearing_controls(request: &DialogRequest) -> Vec<ValueBearingControlSummary> {
    request
        .controls
        .iter()
        .filter(|c| dialog_value_type(&c.kind) != DialogValueType::None && !c.name.is_empty())
        .map(|c| ValueBearingControlSummary {
            kind: c.kind.clone(),
            name: c.name.clone(),
            label: c.label.clone(),
            items: c.items.clone(),
        })
        .collect()
}

pub fn shown_button_label(request: &DialogRequest, pressed: i32) -> String {
    if pressed < 0 {
        return String::new();
    }
    if request.buttons.is_empty() {
        return if pressed == 0 {
            tr("automation-ok")
        } else {
            tr("automation-cancel")
        };
    }
    request
        .buttons
        .get(pressed as usize)
        .map(|raw| parse_mnemonic_label(raw).plain)
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordedDialogAnswer {
    pub key: String,
    pub request: DialogRequest,
    pub result: DialogResult,
    pub button_label: String,
    pub values: NamedDialogValues,
    pub controls: Vec<ValueBearingControlSummary>,
}

impl RecordedDialogAnswer {
    pub fn from_answer(script: &str, request: DialogRequest, result: DialogResult) -> Self {
        let key = dialog_memory_key(script, &request);
        let button_label = shown_button_label(&request, result.pressed);
        let values = named_dialog_values(&request, &result);
        let controls = value_bearing_controls(&request);
        Self {
            key,
            request,
            result,
            button_label,
            values,
            controls,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluginDialogAnswerSpec {
    pub key: Option<String>,
    pub button: String,
    pub values: NamedDialogValues,
    pub controls: Vec<String>,
    pub show: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LastMacroRun {
    pub script_path: String,
    pub ordinal: usize,
    pub macro_name: String,
    pub alias: String,
    pub dialogs: Vec<RecordedDialogAnswer>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DialogReplayDecision {
    AutoReply(DialogResult),
    ShowDialog {
        prefill: DialogResult,
        notice: String,
        /// The dialog differs from the recorded run, so later ones are shown too.
        changed: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginRunRefusal {
    AiCallerNotAllowed,
    MacroAlreadyRunning,
}

/// Manages "Repeat last run", plugin dialog replay, and safe prefill of last answers.
#[derive(Debug, Default)]
pub struct AutomationRepeatController {
    last_run: Option<LastMacroRun>,
}

impl AutomationRepeatController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_repeat(&self) -> bool {
        self.last_run.is_some()
    }

    pub fn last_run(&self) -> Option<&LastMacroRun> {
        self.last_run.as_ref()
    }

    pub fn record_completed_run(
        &mut self,
        script_path: impl Into<String>,
        ordinal: usize,
        macro_name: impl Into<String>,
        alias: impl Into<String>,
        dialogs: Vec<RecordedDialogAnswer>,
        cancelled: bool,
    ) {
        if cancelled {
            return;
        }
        self.last_run = Some(LastMacroRun {
            script_path: script_path.into(),
            ordinal,
            macro_name: macro_name.into(),
            alias: alias.into(),
            dialogs,
        });
    }

    pub fn clear_answers(&mut self) {
        self.last_run = None;
    }

    pub fn repeat_text(&self) -> String {
        let Some(run) = &self.last_run else {
            return tr("automation-repeat-last-run-329cb4df");
        };
        if let Some(last_dialog) = run.dialogs.last()
            && !last_dialog.button_label.is_empty()
        {
            return tr_2(
                "automation-repeat-last-run-as-with",
                &run.macro_name,
                &last_dialog.button_label,
            );
        }
        tr_1("automation-repeat-last-run-46d98250", &run.macro_name)
    }

    pub fn repeated_notice_line() -> String {
        tr("automation-repeated-with-the-last-answers")
    }

    /// Re-resolves the recorded last macro after script reload using its legacy alias.
    pub fn resolve_after_reload(&self, registry: &AutomationRegistry) -> Option<MacroIdentity> {
        let run = self.last_run.as_ref()?;
        registry.resolve(&run.alias, None).identity
    }

    pub fn check_plugin_run_macro(
        caller_is_ai: bool,
        macro_running: bool,
    ) -> Result<(), PluginRunRefusal> {
        if caller_is_ai {
            return Err(PluginRunRefusal::AiCallerNotAllowed);
        }
        if macro_running {
            return Err(PluginRunRefusal::MacroAlreadyRunning);
        }
        Ok(())
    }

    /// Evaluates dialog step `step` during Repeat Last Run. `own` is the dialog's remembered answer,
    /// which a changed dialog is filled from before the recorded one.
    pub fn replay_step(
        &self,
        step: usize,
        earlier_changed: bool,
        own: Option<&LastDialogAnswer>,
        request: &DialogRequest,
    ) -> DialogReplayDecision {
        let recorded = self.last_run.as_ref().and_then(|run| run.dialogs.get(step));
        if !earlier_changed
            && let Some(recorded) = recorded
            && same_dialog_shape(&recorded.request, request)
        {
            if is_question(request) {
                return DialogReplayDecision::ShowDialog {
                    prefill: initial_dialog_result(request),
                    notice: tr("automation-repeat-last-run-asks-questions"),
                    changed: false,
                };
            }
            return DialogReplayDecision::AutoReply(replayed_answer(request, &recorded.result));
        }
        let notice = if earlier_changed {
            "automation-an-earlier-dialog-of-this"
        } else if recorded.is_some() {
            "automation-this-dialog-has-changed-since-1433fe59"
        } else {
            "automation-the-last-run-did-not"
        };
        let initial = initial_dialog_result(request);
        let values = own
            .map(|own| &own.answered)
            .or(recorded.map(|recorded| &recorded.values));
        DialogReplayDecision::ShowDialog {
            prefill: match values {
                Some(values) => filled_by_name(request, initial, values),
                None => initial,
            },
            notice: tr(notice),
            changed: true,
        }
    }

    /// Evaluates a plugin-supplied dialog answer against `request`.
    /// When `spec.key` is provided it takes precedence over control-name matching.
    pub fn replay_plugin_answer(
        script: &str,
        spec: &PluginDialogAnswerSpec,
        request: &DialogRequest,
    ) -> DialogReplayDecision {
        let actual_key = dialog_memory_key(script, request);
        let prefill = filled_by_name(request, initial_dialog_result(request), &spec.values);
        let pressed = resolve_button_index(request, &spec.button);

        let key_matches = if let Some(expected_key) = &spec.key {
            expected_key == &actual_key
        } else {
            let actual_controls: Vec<String> = value_bearing_controls(request)
                .into_iter()
                .map(|c| c.name)
                .collect();
            !spec.controls.is_empty() && spec.controls == actual_controls
        };

        if spec.show || !key_matches || pressed.is_none() {
            return DialogReplayDecision::ShowDialog {
                prefill,
                notice: tr("automation-this-dialog-has-changed-since-b36a51dc"),
                changed: true,
            };
        }

        let mut replay = prefill;
        replay.pressed = pressed.unwrap();
        DialogReplayDecision::AutoReply(replay)
    }

    /// Applies `automation.fillLastAnswers` prefill without clobbering script-computed dynamic defaults.
    pub fn fill_last_answers_prefill(
        request: &DialogRequest,
        last: &LastDialogAnswer,
    ) -> DialogResult {
        safe_prefill(request, last)
    }

    /// Resets general settings while preserving dialog answer history and user dialog presets.
    pub fn reset_settings_keeping_dialog_memory<S: SettingsStorage>(
        settings: &mut Settings<S>,
        reset_ids: &[&str],
    ) {
        let kept_answers = settings.list(ids::AUTOMATION_DIALOG_ANSWERS);
        let kept_presets = settings.list(ids::AUTOMATION_DIALOG_PRESETS);
        for id in reset_ids {
            if *id != ids::AUTOMATION_DIALOG_ANSWERS && *id != ids::AUTOMATION_DIALOG_PRESETS {
                settings.reset(id);
            }
        }
        let _ = settings.set(ids::AUTOMATION_DIALOG_ANSWERS, kept_answers);
        let _ = settings.set(ids::AUTOMATION_DIALOG_PRESETS, kept_presets);
    }
}

fn resolve_button_index(request: &DialogRequest, label: &str) -> Option<i32> {
    if request.buttons.is_empty() {
        let ok = tr("automation-ok");
        if label.is_empty() || label == ok {
            return Some(0);
        }
        return None;
    }
    request
        .buttons
        .iter()
        .position(|b| b == label || parse_mnemonic_label(b).plain == label)
        .map(|i| i as i32)
}

pub fn dialog_values_as_map(
    result: &DialogResult,
    request: &DialogRequest,
) -> BTreeMap<String, DialogValue> {
    named_dialog_values(request, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_lua_protocol::DialogControl;

    #[test]
    fn repeat_replays_unchanged_dialog_and_refuses_ai_or_busy_runs() {
        assert_eq!(
            AutomationRepeatController::check_plugin_run_macro(true, false),
            Err(PluginRunRefusal::AiCallerNotAllowed)
        );
        assert_eq!(
            AutomationRepeatController::check_plugin_run_macro(false, true),
            Err(PluginRunRefusal::MacroAlreadyRunning)
        );

        let req = DialogRequest {
            controls: vec![DialogControl {
                kind: "edit".into(),
                name: "prefix".into(),
                text: "old".into(),
                ..Default::default()
            }],
            buttons: vec!["&Apply".into(), "&Cancel".into()],
            ..Default::default()
        };
        let mut answer = initial_dialog_result(&req);
        answer.pressed = 0;
        answer.values[0] = DialogValue::Text("new-".into());

        let mut repeat = AutomationRepeatController::new();
        repeat.record_completed_run(
            "/work/a.lua",
            0,
            "Prefix",
            "Script a.lua-0",
            vec![RecordedDialogAnswer::from_answer(
                "/work/a.lua",
                req.clone(),
                answer.clone(),
            )],
            false,
        );
        assert_eq!(
            repeat.replay_step(0, false, None, &req),
            DialogReplayDecision::AutoReply(answer)
        );

        let mut changed = req;
        changed.controls.push(DialogControl {
            kind: "checkbox".into(),
            name: "extra".into(),
            ..Default::default()
        });
        assert!(matches!(
            repeat.replay_step(0, false, None, &changed),
            DialogReplayDecision::ShowDialog { .. }
        ));
    }
}
