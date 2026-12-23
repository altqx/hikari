use std::cell::OnceCell;
use std::collections::BTreeMap;

use hikari_automation::{AutomationRegistry, MacroIdentity};
use hikari_i18n::{FluentArgs, I18n};
use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogResult, DialogValue, DialogValueType, dialog_value_type,
    initial_dialog_result,
};
use hikari_settings::{Settings, SettingsStorage, ids};
use serde_json::{Map, Value};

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

/// A control whose value an answer carries, as the `macro.ran` event describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogControlInfo {
    pub name: String,
    pub kind: String,
    pub label: String,
    pub hint: String,
    pub items: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

pub fn controls_with_values(request: &DialogRequest) -> Vec<DialogControlInfo> {
    let with_value = |c: &&DialogControl| dialog_value_type(&c.kind) != DialogValueType::None;
    let described = |c: &DialogControl| {
        let mut info = DialogControlInfo {
            name: c.name.clone(),
            kind: c.kind.clone(),
            hint: c.hint.clone(),
            ..DialogControlInfo::default()
        };
        match c.kind.as_str() {
            "checkbox" => info.label.clone_from(&c.label),
            "dropdown" => info.items.clone_from(&c.items),
            "intedit" => {
                info.min = (c.int_min != i32::MIN).then_some(f64::from(c.int_min));
                info.max = (c.int_max != i32::MAX).then_some(f64::from(c.int_max));
            }
            "floatedit" => {
                info.min = (c.number_min > f64::MIN).then_some(c.number_min);
                info.max = (c.number_max < f64::MAX).then_some(c.number_max);
                info.step = Some(c.step);
            }
            _ => {}
        }
        info
    };
    let controls = request.controls.iter().filter(with_value);
    controls.map(described).collect()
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
    pub controls: Vec<DialogControlInfo>,
}

impl RecordedDialogAnswer {
    pub fn from_answer(script: &str, request: DialogRequest, result: DialogResult) -> Self {
        let key = dialog_memory_key(script, &request);
        let button_label = shown_button_label(&request, result.pressed);
        let values = named_dialog_values(&request, &result);
        let controls = controls_with_values(&request);
        Self {
            key,
            request,
            result,
            button_label,
            values,
            controls,
        }
    }

    /// The named values the user gave, as the API passes them on.
    pub fn json_values(&self) -> Map<String, Value> {
        let named = self.values.iter();
        named
            .map(|(name, value)| {
                let value = match value {
                    DialogValue::None => Value::Null,
                    DialogValue::Text(text) => text.as_str().into(),
                    DialogValue::Integer(number) => (*number).into(),
                    DialogValue::Number(number) => (*number).into(),
                    DialogValue::Boolean(on) => (*on).into(),
                };
                (name.clone(), value)
            })
            .collect()
    }
}

/// The answer to one dialog, prepared by an API caller.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GivenAnswer {
    /// The dialog it answers; without one, `controls` tell.
    pub key: String,
    pub values: NamedDialogValues,
    pub button: String,
    pub controls: Vec<DialogControlInfo>,
}

impl GivenAnswer {
    fn is_for(&self, key: &str, request: &DialogRequest) -> bool {
        if !self.key.is_empty() {
            return self.key == key;
        }
        let controls = controls_with_values(request);
        let same =
            |(a, b): (&DialogControlInfo, &DialogControlInfo)| a.kind == b.kind && a.name == b.name;
        self.controls.len() == controls.len() && self.controls.iter().zip(&controls).all(same)
    }
}

/// The answers for the dialogs of one run, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GivenAnswers {
    pub dialogs: Vec<GivenAnswer>,
    /// Shows the dialogs filled in, for the user to answer.
    pub show: bool,
}

impl GivenAnswers {
    /// What happens to the run's dialog number `step`. A question is always the user's to answer.
    pub fn answer(&self, step: usize, key: &str, request: &DialogRequest) -> DialogReplayDecision {
        let given = self.dialogs.get(step);
        let mut prefill = initial_dialog_result(request);
        if let Some(given) = given {
            prefill = filled_by_name(request, prefill, &given.values);
        }
        let Some(given) = given.filter(|given| given.is_for(key, request)) else {
            return DialogReplayDecision::ShowDialog {
                prefill,
                notice: tr("automation-this-dialog-has-changed-since-b36a51dc"),
                changed: true,
            };
        };
        match button_index(request, &given.button) {
            Some(pressed) if !self.show && !is_question(request) => {
                prefill.pressed = pressed;
                DialogReplayDecision::AutoReply(prefill)
            }
            _ => DialogReplayDecision::ShowDialog {
                prefill,
                notice: String::new(),
                changed: false,
            },
        }
    }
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

/// Manages "Repeat last run" and safe prefill of last answers.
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

fn button_index(request: &DialogRequest, label: &str) -> Option<i32> {
    let plain = |text: &str| text.replace('&', "");
    let label = plain(label);
    let default = ["OK".to_owned(), "Cancel".to_owned()];
    let buttons = if request.buttons.is_empty() {
        &default[..]
    } else {
        &request.buttons[..]
    };
    let at = buttons.iter().position(|button| plain(button) == label)?;
    (!label.is_empty()).then(|| i32::try_from(at).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unchanged_dialog_gets_its_recorded_or_given_answer() {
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
            DialogReplayDecision::AutoReply(answer.clone())
        );

        let key = dialog_memory_key("/work/a.lua", &req);
        let given = |key: &str, button: &str| GivenAnswer {
            key: key.to_owned(),
            values: named_dialog_values(&req, &answer),
            button: button.to_owned(),
            ..GivenAnswer::default()
        };
        let decide = |given: GivenAnswer, show: bool, request: &DialogRequest| {
            let dialogs = vec![given];
            GivenAnswers { dialogs, show }.answer(0, &key, request)
        };
        assert_eq!(
            decide(given(&key, "Apply"), false, &req),
            DialogReplayDecision::AutoReply(answer.clone())
        );
        let question = DialogRequest {
            buttons: req.buttons.clone(),
            ..DialogRequest::default()
        };
        let shown = [
            (given(&key, "Apply"), true, &req, false),
            (given(&key, "Gone"), false, &req, false),
            (given("another", "Apply"), false, &req, true),
            (given(&key, "Apply"), false, &question, false),
        ];
        for (given, show, request, expected) in shown {
            let decision = decide(given, show, request);
            assert!(
                matches!(decision, DialogReplayDecision::ShowDialog { changed, .. } if changed == expected)
            );
        }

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
