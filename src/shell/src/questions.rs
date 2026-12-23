use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

use gpui::{AnyWindowHandle, App, AppContext as _, Entity, Global, Window};
use hikari_settings::{SettingValue, WindowId, ids};

use crate::popup_kit::{
    MessageBoxEvent, MessageBoxOutcome, MessageBoxSpec, MessageBoxView, MessageChoiceRole,
};
use crate::seams_adapters::{I18nHandle, SettingsHandle};
use crate::shell_windows::{command_window, shell_window_handle, shell_window_of};

const PROFILE: WindowId = WindowId(0);

type Answered = Box<dyn FnOnce(MessageBoxOutcome, &mut App)>;

struct Question {
    id: Option<Cow<'static, str>>,
    spec: MessageBoxSpec,
    answered: Answered,
}

struct Shown {
    id: Option<Cow<'static, str>>,
    answered: Answered,
}

struct WindowQuestions {
    layer: Entity<MessageBoxView>,
    shown: Option<Shown>,
    waiting: VecDeque<Question>,
}

#[derive(Default)]
struct Questions(HashMap<gpui::WindowId, WindowQuestions>);

impl Global for Questions {}

/// The message boxes [`ask_question`] opens over `window`; its root view must draw them.
pub fn question_layer(window: &Window, cx: &mut App) -> Option<Entity<MessageBoxView>> {
    let id = window.window_handle().window_id();
    if let Some(questions) = cx.try_global::<Questions>().and_then(|q| q.0.get(&id)) {
        return Some(questions.layer.clone());
    }
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let layer = cx.new(|cx| MessageBoxView::new(i18n, cx));
    cx.subscribe(&layer, move |_, event: &MessageBoxEvent, cx| {
        let MessageBoxEvent::Finished(outcome) = event;
        finish_shown(id, outcome.clone(), cx);
    })
    .detach();
    cx.default_global::<Questions>().0.insert(
        id,
        WindowQuestions {
            layer: layer.clone(),
            shown: None,
            waiting: VecDeque::new(),
        },
    );
    cx.on_window_closed(move |cx, closed| {
        if closed == id {
            cx.default_global::<Questions>().0.remove(&id);
        }
    })
    .detach();
    Some(layer)
}

/// Asks over `window` or, if that window has no [`question_layer`], over its shell window; `None`
/// asks over the active shell window. One question shows at a time, in the order they were asked.
/// `false` when no window can show it.
pub fn ask_question(
    window: Option<AnyWindowHandle>,
    spec: MessageBoxSpec,
    cx: &mut App,
    answered: impl FnOnce(MessageBoxOutcome, &mut App) + 'static,
) -> bool {
    ask(None, window, spec, Box::new(answered), cx)
}

/// Asks as [`ask_question`] does, until [`withdraw_question`] with `id`.
pub fn ask_until_withdrawn(
    id: String,
    spec: MessageBoxSpec,
    cx: &mut App,
    answered: impl FnOnce(MessageBoxOutcome, &mut App) + 'static,
) -> bool {
    ask(Some(id.into()), None, spec, Box::new(answered), cx)
}

/// Asks a question that "Don't ask again" turns off for good, as [`ask_question`] does. A question
/// that was turned off is answered with its default choice at once.
pub fn ask_hidable(
    id: &'static str,
    window: Option<AnyWindowHandle>,
    mut spec: MessageBoxSpec,
    cx: &mut App,
    answer: impl FnOnce(&str, &mut App) + 'static,
) -> bool {
    let default = spec
        .choices
        .iter()
        .find(|choice| choice.is_default && !choice.is_danger_button())
        .map(|choice| choice.id.clone());
    if let Some(choice) = default.as_deref()
        && hidden_questions(cx).iter().any(|hidden| hidden == id)
    {
        answer(choice, cx);
        return true;
    }
    spec.dont_ask = default.is_some();
    let answered = move |outcome: MessageBoxOutcome, cx: &mut App| {
        if outcome.dont_ask_again && default.as_ref() == Some(&outcome.choice_id) {
            hide_question(id, cx);
        }
        answer(&outcome.choice_id, cx);
    };
    ask(Some(id.into()), window, spec, Box::new(answered), cx)
}

/// Answers the question `id` with its reject choice, whether it is shown or still waiting.
pub fn withdraw_question(id: &str, cx: &mut App) {
    if !cx.has_global::<Questions>() {
        return;
    }
    let mut shown = Vec::new();
    let mut waiting = Vec::new();
    for questions in cx.global_mut::<Questions>().0.values_mut() {
        if { questions.shown.as_ref() }.is_some_and(|q| q.id.as_deref() == Some(id)) {
            shown.push(questions.layer.clone());
        }
        let (withdrawn, kept): (VecDeque<_>, _) = std::mem::take(&mut questions.waiting)
            .into_iter()
            .partition(|question| question.id.as_deref() == Some(id));
        questions.waiting = kept;
        waiting.extend(withdrawn);
    }
    for question in waiting {
        let reject = question
            .spec
            .choices
            .iter()
            .find(|choice| choice.role == MessageChoiceRole::Reject);
        let outcome = MessageBoxOutcome {
            choice_id: reject.map(|choice| choice.id.clone()).unwrap_or_default(),
            dont_ask_again: false,
        };
        (question.answered)(outcome, cx);
    }
    for layer in shown {
        layer.update(cx, MessageBoxView::press_escape);
    }
}

fn ask(
    id: Option<Cow<'static, str>>,
    window: Option<AnyWindowHandle>,
    spec: MessageBoxSpec,
    answered: Answered,
    cx: &mut App,
) -> bool {
    let Some(over) = window_to_ask_over(window, cx) else {
        return false;
    };
    if let Some(questions) = cx.default_global::<Questions>().0.get_mut(&over) {
        questions.waiting.push_back(Question { id, spec, answered });
    }
    show_next(over, cx);
    true
}

fn window_to_ask_over(window: Option<AnyWindowHandle>, cx: &mut App) -> Option<gpui::WindowId> {
    let has_layer = |window: &gpui::WindowId, cx: &App| {
        cx.try_global::<Questions>()
            .is_some_and(|questions| questions.0.contains_key(window))
    };
    let asked_over = window.map(|window| window.window_id());
    if let Some(window) = asked_over.filter(|window| has_layer(window, cx)) {
        return Some(window);
    }
    let shell = match asked_over.and_then(|window| shell_window_of(window, cx)) {
        Some(shell) => shell,
        None => command_window(None, cx)?,
    };
    let main = shell_window_handle(shell, cx)?.window_id();
    has_layer(&main, cx).then_some(main)
}

fn show_next(over: gpui::WindowId, cx: &mut App) {
    let Some(questions) = cx.default_global::<Questions>().0.get_mut(&over) else {
        return;
    };
    if questions.shown.is_some() {
        return;
    }
    let Some(Question { id, spec, answered }) = questions.waiting.pop_front() else {
        return;
    };
    questions.shown = Some(Shown { id, answered });
    let layer = questions.layer.clone();
    layer.update(cx, |layer, cx| layer.ask(spec, None, cx));
}

fn finish_shown(over: gpui::WindowId, outcome: MessageBoxOutcome, cx: &mut App) {
    let questions = cx.default_global::<Questions>().0.get_mut(&over);
    let Some(shown) = questions.and_then(|questions| questions.shown.take()) else {
        return;
    };
    (shown.answered)(outcome, cx);
    show_next(over, cx);
}

fn hidden_questions(cx: &App) -> Vec<String> {
    cx.try_global::<SettingsHandle>()
        .map(|settings| {
            settings
                .0
                .read(cx)
                .list(ids::NOTICES_HIDDEN_QUESTIONS, PROFILE)
        })
        .unwrap_or_default()
}

fn hide_question(id: &str, cx: &mut App) {
    let mut hidden = hidden_questions(cx);
    if hidden.iter().any(|hidden| hidden == id) {
        return;
    }
    hidden.push(id.to_owned());
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |settings, cx| {
            let value = SettingValue::List(hidden);
            let _ = settings.set(ids::NOTICES_HIDDEN_QUESTIONS, value, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use hikari_settings::Defaults;

    use super::*;
    use crate::adapters::{I18nEntity, SettingsEntity};
    use crate::popup_kit::{MessageChoice, MessageChoiceRole};

    #[gpui::test]
    fn dont_ask_again_counts_only_with_the_default_choice(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
        });
        let cx = cx.add_empty_window();
        let layer = cx
            .update(|window, cx| question_layer(window, cx))
            .expect("layer");
        let answers: Rc<RefCell<Vec<String>>> = Rc::default();
        let ask = |cx: &mut gpui::VisualTestContext| {
            let answers = Rc::clone(&answers);
            cx.update(|window, cx| {
                let spec = MessageBoxSpec {
                    choices: vec![
                        MessageChoice::new("open", "Open", MessageChoiceRole::Accept, true),
                        MessageChoice::new("cancel", "Cancel", MessageChoiceRole::Reject, false),
                    ],
                    ..Default::default()
                };
                let over = Some(window.window_handle());
                ask_hidable("question", over, spec, cx, move |choice, _| {
                    answers.borrow_mut().push(choice.to_owned());
                })
            })
        };
        let choose = |choice: &str, cx: &mut gpui::VisualTestContext| {
            layer.update(cx, |layer, cx| {
                layer.toggle_dont_ask(cx);
                assert!(layer.choose(choice, cx));
            });
            cx.run_until_parked();
        };

        assert!(ask(cx));
        choose("cancel", cx);
        assert!(ask(cx));
        assert!(layer.read_with(cx, |layer, _| layer.is_visible()));
        choose("open", cx);

        assert!(ask(cx));
        assert!(!layer.read_with(cx, |layer, _| layer.is_visible()));
        assert_eq!(*answers.borrow(), ["cancel", "open", "open"]);
    }

    #[gpui::test]
    fn a_withdrawn_question_is_not_shown_after_the_one_before_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
        });
        let cx = cx.add_empty_window();
        let layer = cx
            .update(|window, cx| question_layer(window, cx))
            .expect("layer");
        let answers: Rc<RefCell<Vec<String>>> = Rc::default();
        let spec = || MessageBoxSpec {
            choices: vec![
                MessageChoice::new("yes", "Yes", MessageChoiceRole::Accept, true),
                MessageChoice::new("no", "No", MessageChoiceRole::Reject, false),
            ],
            ..Default::default()
        };
        cx.update(|window, cx| {
            let over = Some(window.window_handle());
            let first = Rc::clone(&answers);
            ask_question(over, spec(), cx, move |outcome, _| {
                first
                    .borrow_mut()
                    .push(format!("first {}", outcome.choice_id));
            });
            let second = Rc::clone(&answers);
            ask_hidable("second", over, spec(), cx, move |choice, _| {
                second.borrow_mut().push(format!("second {choice}"));
            });
            withdraw_question("second", cx);
        });
        assert!(layer.read_with(cx, |layer, _| layer.is_visible()));
        layer.update(cx, |layer, cx| layer.choose("yes", cx));
        cx.run_until_parked();
        assert!(!layer.read_with(cx, |layer, _| layer.is_visible()));
        assert_eq!(*answers.borrow(), ["second no", "first yes"]);
    }
}
