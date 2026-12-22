use std::collections::{HashMap, VecDeque};

use gpui::{AnyWindowHandle, App, AppContext as _, Entity, Global, Window};
use hikari_settings::{SettingValue, WindowId, ids};

use crate::popup_kit::{MessageBoxOutcome, MessageBoxSpec, MessageBoxView, MessageHost};
use crate::seams_adapters::{I18nHandle, SettingsHandle};

const PROFILE: WindowId = WindowId(0);

struct WindowQuestions {
    host: Entity<MessageHost>,
    asked: VecDeque<&'static str>,
}

#[derive(Default)]
struct Questions(HashMap<gpui::WindowId, WindowQuestions>);

impl Global for Questions {}

/// The message boxes [`ask_hidable`] opens over `window`; its root view must draw them.
pub fn question_layer(window: &Window, cx: &mut App) -> Option<Entity<MessageBoxView>> {
    let id = window.window_handle().window_id();
    if let Some(questions) = cx.try_global::<Questions>().and_then(|q| q.0.get(&id)) {
        return Some(questions.host.read(cx).box_view().clone());
    }
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let host = cx.new(|cx| MessageHost::new(i18n, cx));
    let layer = host.read(cx).box_view().clone();
    cx.default_global::<Questions>().0.insert(
        id,
        WindowQuestions {
            host,
            asked: VecDeque::new(),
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

/// Asks a question that can be turned off with "Don't ask again", over `window` or, if that window
/// has no [`question_layer`], over another one. A question that was turned off is answered with
/// its default choice at once. `false` when no window can show it.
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
    let layers = &mut cx.default_global::<Questions>().0;
    let Some(over) = window
        .map(|window| window.window_id())
        .filter(|window| layers.contains_key(window))
        .or_else(|| layers.keys().next().copied())
    else {
        return false;
    };
    let Some(questions) = layers.get_mut(&over) else {
        return false;
    };
    questions.asked.push_back(id);
    let host = questions.host.clone();
    host.update(cx, |host, cx| {
        let answered = move |outcome: MessageBoxOutcome, cx: &mut App| {
            if let Some(questions) = cx.default_global::<Questions>().0.get_mut(&over) {
                questions.asked.pop_front();
            }
            if outcome.dont_ask_again && default.as_ref() == Some(&outcome.choice_id) {
                hide_question(id, cx);
            }
            answer(&outcome.choice_id, cx);
        };
        host.ask(
            spec,
            Some(Box::new(move |outcome, _, cx| {
                cx.defer(move |cx| answered(outcome, cx));
            })),
            cx,
        );
    });
    true
}

/// Closes the question `id` where it is shown, as its reject button does.
pub fn withdraw_question(id: &str, cx: &mut App) {
    let Some(questions) = cx.try_global::<Questions>() else {
        return;
    };
    let shown: Vec<_> = questions
        .0
        .values()
        .filter(|questions| questions.asked.front().is_some_and(|asked| *asked == id))
        .map(|questions| questions.host.clone())
        .collect();
    for host in shown {
        let layer = host.read(cx).box_view().clone();
        layer.update(cx, MessageBoxView::press_escape);
    }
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
}
