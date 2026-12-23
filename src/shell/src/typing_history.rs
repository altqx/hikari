use std::rc::Rc;

use gpui::{App, Entity, Global, Window};

use crate::DocumentSessionEntity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypingStep {
    Undo,
    Redo,
}

type StepTyping =
    dyn Fn(&Entity<DocumentSessionEntity>, TypingStep, &mut Window, &mut App) -> Option<bool>;

#[derive(Default)]
struct TypingHistories(Vec<Rc<StepTyping>>);

impl Global for TypingHistories {}

/// Adds an editor whose unfinished line has its own history. `step` gives whether it had a step for
/// that document, or `None` once the editor is gone.
pub fn register_typing_history(
    step: impl Fn(&Entity<DocumentSessionEntity>, TypingStep, &mut Window, &mut App) -> Option<bool>
    + 'static,
    cx: &mut App,
) {
    cx.default_global::<TypingHistories>().0.push(Rc::new(step));
}

/// Takes one step in the unfinished line of `session`; `false` when it has none.
pub fn step_typing(
    session: &Entity<DocumentSessionEntity>,
    step: TypingStep,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let histories = cx.default_global::<TypingHistories>().0.clone();
    for history in histories {
        match history(session, step, window, cx) {
            Some(true) => return true,
            Some(false) => {}
            None => cx
                .default_global::<TypingHistories>()
                .0
                .retain(|h| !Rc::ptr_eq(h, &history)),
        }
    }
    false
}
