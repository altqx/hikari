use gpui::{Context, Window};
use hikari_i18n::FluentValue;
use hikari_shell::{
    CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogSpec, show_dialog,
};
use hikari_tools::style_manager::{ClashChoices, default_style};
use serde_json::json;

use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::{StyleManagerRequest, request_style_manager, text};

const EDIT_STYLE_COMMAND_ID: &str = "style.edit";

pub(crate) fn register(commands: &mut CommandRegistry) {
    commands.register_handler(EDIT_STYLE_COMMAND_ID, |args, window, cx| {
        let name = (args.get("style").and_then(|name| name.as_str()))
            .ok_or_else(|| CommandError::Execution("no style given".into()))?;
        let request = StyleManagerRequest::EditStyleNamed(name.to_owned());
        request_style_manager(request, window, cx).map(|()| json!("opened"))
    });
}

impl StyleManagerView {
    pub(crate) fn edit_named(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let styles = self.file_styles(cx);
        if let Some(row) = styles.iter().position(|style| text(&style.name) == name) {
            self.choose(false, row, window, cx);
            self.focus_name(window, cx);
            return;
        }
        if !self.editor.active {
            let first = self.shown_of(false, &[0], cx);
            self.choose_rows(false, first, window, cx);
        }
        if !name.is_empty() && self.active_session(cx).is_some() {
            // MUST KILL: a window that is still being built can't be the parent of a question.
            cx.defer_in(window, |this, window, cx| this.ask_create(name, window, cx));
        }
    }

    fn ask_create(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let button = |id: &'static str, label: &'static str, role| DialogButton {
            id: id.into(),
            label_ftl: label.into(),
            role,
        };
        let question = self.tf(
            "styles-this-file-has-no-style",
            &[("arg1", FluentValue::from(name.clone()))],
            cx,
        );
        let since = self.lists_key(cx);
        let (view, host) = (cx.entity().downgrade(), window.window_handle());
        let spec = DialogSpec::new("styleCreateNamed", "styles-edit-style-c247fa55")
            .message(question)
            .detail(self.t("styles-create-it-from-default-and", cx))
            .buttons(vec![
                button("create", "styles-create", DialogButtonRole::Primary),
                button("cancel", "styles-cancel", DialogButtonRole::Cancel),
            ])
            .default_button("create")
            .on_close(move |answer, cx| {
                if answer != Some("create") {
                    return;
                }
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            if this.lists_key(cx) == since {
                                this.create_named(&name, window, cx);
                            }
                        })
                    });
                });
            });
        show_dialog(window, cx, spec);
    }

    fn create_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let styles = self.file_styles(cx);
        let mut style = (styles.into_iter())
            .find(|style| style.name == b"Default")
            .unwrap_or_else(|| default_style(b"Default".to_vec()));
        style.name = name.as_bytes().to_vec();
        let added = self.add_styles_to_document(&vec![style], &ClashChoices::new(), cx);
        if let Some(&row) = added.first() {
            self.choose(false, row, window, cx);
            self.focus_name(window, cx);
        }
    }
}
