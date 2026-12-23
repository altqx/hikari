use gpui::{AnyElement, App, Context, IntoElement as _, ParentElement as _, Styled as _, div};
use hikari_shell::{MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity};

use crate::panel::SettingsPanelView;

const CONFIRMED: &str = "confirmed";

/// A question before something that can't be undone; Cancel is the default answer.
pub(crate) struct Question {
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) detail: Option<String>,
    pub(crate) action: String,
}

impl Question {
    fn into_message(self, cancel: String) -> MessageBoxSpec {
        MessageBoxSpec {
            title: self.title,
            text: self.text,
            detail: self.detail,
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    CONFIRMED,
                    self.action,
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new("cancel", cancel, MessageChoiceRole::Reject, true),
            ],
            ..Default::default()
        }
    }
}

impl SettingsPanelView {
    pub(crate) fn ask_first(
        &mut self,
        question: Question,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let message = question.into_message(self.text("options-cancel", cx));
        let this = cx.entity().downgrade();
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                message,
                Some(Box::new(move |outcome, _, cx| {
                    if outcome.choice_id == CONFIRMED {
                        cx.defer(move |cx| {
                            let _ = this.update(cx, then);
                        });
                    }
                })),
                cx,
            );
        });
        cx.notify();
    }

    pub(crate) fn ask_reset_all(&mut self, cx: &mut Context<Self>) {
        let question = Question {
            title: self.text("options-reset-all-settings-7aabd440", cx),
            text: self.text("options-reset-all-settings-to-their", cx),
            detail: Some(self.text("options-shortcuts-and-the-appearance-stay", cx)),
            action: self.text("options-reset-all-b4e682e5", cx),
        };
        self.ask_first(
            question,
            |this, cx| {
                this.show_stored_values();
                this.reset_all(cx);
            },
            cx,
        );
    }

    pub(crate) fn text(&self, id: &str, cx: &App) -> String {
        self.i18n.read(cx).get(id).into_owned()
    }

    pub(crate) fn question_box(&self, cx: &App) -> AnyElement {
        div()
            .absolute()
            .child(self.messages.read(cx).box_view().clone())
            .into_any_element()
    }
}
