use std::sync::Arc;

use gpui::{App, Context};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{ToastButton, ToastHandle, ToastLevel};

use super::before_export::text as t;
use super::panel::show_export_of;
use super::{ExportForm, file_names};

impl ExportForm {
    pub(super) fn is_seen(&self, cx: &App) -> bool {
        self.shown_in
            .is_some_and(|window| cx.windows().contains(&window))
    }

    fn open_button(&self, label: &'static str) -> ToastButton {
        let document = self.document_id;
        ToastButton::new(
            label,
            Some(Arc::new(move |cx: &mut App| show_export_of(document, cx))),
        )
    }

    /// Says what was written while another tab or panel hides the report.
    pub(super) fn tell_written(&self, cx: &mut Context<Self>) {
        if self.is_seen(cx) {
            return;
        }
        let file = self.shown_file.clone();
        let (level, title, text) = if self.report.lost.is_empty() {
            let title = t("export-export-as", cx).to_string();
            let text = self.report.nothing_lost_text.clone();
            (ToastLevel::Success, title, text)
        } else {
            let text = self.report.summary.clone();
            (ToastLevel::Warning, file_names(&[&file]), text)
        };
        let mut buttons = vec![ToastButton::new(
            "export-show-in-folder",
            Some(Arc::new(move |cx: &mut App| cx.reveal_path(&file))),
        )];
        if level == ToastLevel::Warning && self.target_session(cx).is_some() {
            buttons.push(self.open_button("export-show-the-report"));
        }
        post(level, title, text, buttons, cx);
    }

    /// Says what keeps an export from being written while another tab or panel hides it.
    pub(super) fn tell_unless_seen(&self, cx: &mut Context<Self>) {
        if self.is_seen(cx) {
            return;
        }
        let is_open = self.target_session(cx).is_some();
        let text = if let Some(question) = &self.question {
            match is_open {
                true => question.text.clone(),
                false => t("export-stopped-nothing-was-written", cx).to_string(),
            }
        } else if self.write_failed {
            self.write_failed_text.clone()
        } else if let Some(step) = self.failed_step() {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(step.name.as_str()));
            crate::with_app_i18n(cx, |i| i.format("export-not-saved-failed", &args))
        } else {
            self.problem.clone()
        };
        if text.is_empty() {
            return;
        }
        let name = (self.workspace.read(cx)).tab_name(self.document_id, cx);
        let title = name.unwrap_or_else(|| t("export-export-as", cx).to_string());
        let buttons = Vec::from_iter(is_open.then(|| self.open_button("export-open")));
        post(ToastLevel::Warning, title, text, buttons, cx);
    }
}

fn post(level: ToastLevel, title: String, text: String, buttons: Vec<ToastButton>, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    toasts.update(cx, |toasts, cx| {
        toasts.push_notice_with_actions(level, title, text, buttons, cx);
    });
}
