use std::sync::Arc;

use gpui::{App, Entity, SharedString};

use crate::adapters::DocumentSessionEntity;
use crate::overlays::{ToastAction, ToastButton, ToastLevel};
use crate::seams_adapters::ToastHandle;

/// A notice button that undoes the Document's newest step, and does nothing once another step
/// followed it.
pub fn undo_button(session: &Entity<DocumentSessionEntity>, cx: &App) -> ToastButton {
    let step = session.read(cx).session().history_cursor();
    let session = session.downgrade();
    let undo: ToastAction = Arc::new(move |cx: &mut App| {
        let _ = session.update(cx, |session, cx| {
            if session.session().history_cursor() == step {
                session.undo(cx);
            }
        });
    });
    ToastButton::new("main-window-undo-from-notice", Some(undo))
}

/// Says what the Document's newest step did and offers to undo it, in place of a question before
/// the step.
pub fn post_undo_notice(
    session: &Entity<DocumentSessionEntity>,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &mut App,
) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let undo = undo_button(session, cx);
    let (title, text) = (title.into(), text.into());
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Success, title, text, vec![undo], cx);
    });
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    #[gpui::test]
    fn a_late_undo_press_leaves_newer_steps_alone(cx: &mut TestAppContext) {
        let session = cx.new(|_| DocumentSessionEntity::new_empty_ass());
        let retype = |text: &str, cx: &mut TestAppContext| {
            session.update(cx, |session, cx| {
                let line = session.document().lines().next().expect("a line").id;
                session.edit_draft_text(line, text.into(), cx);
                session.commit_draft(cx);
            });
        };
        let steps = |cx: &mut TestAppContext| {
            session.read_with(cx, |session, _| session.session().history_cursor())
        };
        let press = |button: ToastButton, cx: &mut TestAppContext| {
            cx.update(|cx| button.action.expect("an action")(cx));
        };
        let start = steps(cx);
        retype("first", cx);
        let undo_first = cx.update(|cx| undo_button(&session, cx));
        retype("second", cx);

        press(undo_first, cx);
        assert_eq!(steps(cx), start + 2);

        let undo_second = cx.update(|cx| undo_button(&session, cx));
        press(undo_second, cx);
        assert_eq!(steps(cx), start + 1);
    }
}
