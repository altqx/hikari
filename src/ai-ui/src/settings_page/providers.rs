use gpui::{
    App, AppContext as _, Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, Styled as _, Window, canvas, div, px,
};
use hikari_ai::settings_controller::ProviderRow;
use hikari_shell::controls::{Button, ControlColours, ToolButton, rgba};
use hikari_shell::{
    ContextMenuSpec, LiteralMenuItem, MenuItem, MessageBoxSpec, MessageChoice, MessageChoiceRole,
    NoticeSeverity, show_context_menu,
};

use super::parts::{BOX_RADIUS, Tone, failure_text, row, section, status_dot, tr_arg, tr_count};
use super::provider_form::{ProviderFormClosed, ProviderFormView};
use super::{AiSettingsPageView, OpenProviderForm};
use crate::tr_cx;

const PRESETS: [&str; 5] = ["openai", "anthropic", "gemini", "openrouter", "custom"];

pub(super) fn preset_name(preset: &str, cx: &App) -> SharedString {
    match preset {
        "openai" => "OpenAI".into(),
        "anthropic" => "Anthropic".into(),
        "gemini" => "Google Gemini".into(),
        "openrouter" => "OpenRouter".into(),
        _ => tr_cx(cx, "options-custom-endpoint"),
    }
}

fn known_preset(preset: &str) -> Option<&'static str> {
    PRESETS.into_iter().find(|known| *known == preset)
}

fn wire_name(wire: &str, cx: &App) -> SharedString {
    match wire {
        "chat-completions" => tr_cx(cx, "options-chat-completions"),
        "responses" => tr_cx(cx, "options-responses"),
        "anthropic-messages" => tr_cx(cx, "options-messages"),
        "gemini" => tr_cx(cx, "options-gemini-api"),
        other => SharedString::from(other.to_owned()),
    }
}

fn endpoint_text(provider: &ProviderRow) -> &str {
    if provider.preset == "custom" {
        return &provider.base_url;
    }
    let after_scheme = provider
        .base_url
        .split_once("://")
        .map_or(provider.base_url.as_str(), |(_, rest)| rest);
    after_scheme.split('/').next().unwrap_or_default()
}

fn status_text(provider: &ProviderRow, cx: &App) -> SharedString {
    let status = &provider.status;
    match status.state.as_str() {
        "testing" => tr_cx(cx, "options-testing"),
        "ok" => tr_count(cx, "options-connected-model-s", provider.model_count),
        "failed" => failure_text(&status.error, status.http_status, "", cx),
        _ => tr_count(cx, "options-not-tested-model-s", provider.model_count),
    }
}

fn key_note(provider: &ProviderRow, cx: &App) -> SharedString {
    let status = &provider.status;
    let rejected = status.state == "failed" && status.error == "unauthorized";
    tr_cx(
        cx,
        match (rejected, provider.signed_in) {
            (true, true) => "options-sign-in-again-with-edit",
            (true, false) => "options-replace-the-key-with-edit",
            (false, true) => "options-signed-in-openrouter",
            (false, false) if provider.needs_key && status.error != "key" => {
                "options-key-in-keychain"
            }
            (false, false) => "options-no-key",
        },
    )
}

impl AiSettingsPageView {
    pub(super) fn controller_changed(&mut self, cx: &mut Context<Self>) {
        if self.provider_form.is_some()
            && (!self.ai_on() || self.controller.draft().state == "saved")
        {
            self.close_provider_form(cx);
        }
        if let Some(form) = &self.provider_form {
            form.view.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn open_provider_form(
        &mut self,
        preset: &str,
        provider_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(preset) = known_preset(preset) else {
            return;
        };
        self.close_provider_form(cx);
        self.controller.open_draft();
        let controller = self.controller.clone();
        let view = cx.new(|cx| ProviderFormView::new(controller, preset, provider_id, window, cx));
        let form_closed = cx.subscribe(&view, |this, _, _: &ProviderFormClosed, cx| {
            this.close_provider_form(cx);
        });
        let own_window = window.window_handle().window_id();
        let this = cx.entity().downgrade();
        let window_closed = cx.on_window_closed(move |cx, closed| {
            if closed == own_window {
                let _ = this.update(cx, |this, cx| this.close_provider_form(cx));
            }
        });
        self.provider_form = Some(OpenProviderForm {
            view,
            _closed: [form_closed, window_closed],
        });
        cx.notify();
    }

    fn close_provider_form(&mut self, cx: &mut Context<Self>) {
        self.drop_provider_form();
        cx.notify();
    }

    pub(super) fn drop_provider_form(&mut self) {
        if self.provider_form.take().is_some() {
            self.controller.close_draft();
        }
    }

    fn ask_delete(&mut self, provider: &ProviderRow, cx: &mut Context<Self>) {
        let detail = if provider.needs_key {
            "options-its-key-is-removed-from"
        } else {
            "options-roles-that-use-its-models"
        };
        let spec = MessageBoxSpec {
            title: tr_cx(cx, "options-delete-provider").to_string(),
            text: tr_arg(cx, "options-delete-the-provider", &provider.name).to_string(),
            detail: Some(tr_cx(cx, detail).to_string()),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "delete",
                    tr_cx(cx, "options-delete").to_string(),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    tr_cx(cx, "options-cancel").to_string(),
                    MessageChoiceRole::Reject,
                    true,
                ),
            ],
            ..MessageBoxSpec::default()
        };
        let controller = self.controller.clone();
        let id = provider.id.clone();
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                spec,
                Some(Box::new(move |outcome, _, _| {
                    if outcome.choice_id == "delete" {
                        controller.remove_provider_in_background(&id);
                    }
                })),
                cx,
            );
        });
        cx.notify();
    }

    fn open_add_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = PRESETS
            .into_iter()
            .map(|preset| {
                let icon = if preset == "custom" {
                    "link"
                } else {
                    "ai-assistant"
                };
                MenuItem::Literal(Box::new(
                    LiteralMenuItem::new(preset, preset_name(preset, cx))
                        .icon(icon)
                        .enabled(true),
                ))
            })
            .collect();
        let bounds = self.add_button.get();
        let this = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(bounds.origin, items)
            .below(bounds)
            .on_activate(move |preset, _, window, cx| {
                this.update(cx, |this, cx| {
                    this.open_provider_form(preset, None, window, cx);
                })
                .is_ok()
            });
        show_context_menu(window, cx, spec);
    }

    pub(super) fn providers_section(&mut self, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let providers = self.controller.providers();
        let adding = self
            .provider_form
            .as_ref()
            .filter(|form| form.view.read(cx).is_new())
            .map(|form| form.view.clone());
        let mut rows = div();
        if !providers.is_empty() || adding.is_none() {
            let mut list = div()
                .id("aiProviders")
                .flex()
                .flex_col()
                .w_full()
                .border_1()
                .border_color(rgba(c.line))
                .rounded(px(BOX_RADIUS));
            if providers.is_empty() {
                list = list.child(
                    div()
                        .id("aiNoProviders")
                        .pl(px(12.0))
                        .py(px(12.0))
                        .text_color(rgba(c.muted))
                        .child(tr_cx(cx, "options-no-providers-yet-ai-sends")),
                );
            }
            for (index, provider) in providers.into_iter().enumerate() {
                if index > 0 {
                    list = list.child(div().h(px(1.0)).bg(rgba(c.line)));
                }
                list = list.child(self.provider_row(index, provider, cx));
            }
            rows = rows.child(list);
        }
        rows = rows.children(adding).child(self.add_row(cx));
        section(tr_cx(cx, "options-providers"), true, None, rows, cx)
    }

    fn provider_row(&self, index: usize, provider: ProviderRow, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        if let Some(form) = &self.provider_form
            && form.view.read(cx).edits(&provider.id)
        {
            return div().p(px(6.0)).child(form.view.clone());
        }
        let tone = Tone::of_state(&provider.status.state);
        let endpoint = SharedString::from(format!(
            "{} · {}",
            wire_name(&provider.wire, cx),
            endpoint_text(&provider)
        ));
        let one_line = || div().overflow_hidden().whitespace_nowrap().text_ellipsis();
        let about = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(
                one_line()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(provider.name.clone())),
            )
            .child(one_line().text_color(rgba(c.muted)).child(endpoint));
        let status = div()
            .flex()
            .flex_col()
            .items_end()
            .flex_shrink_0()
            .gap(px(1.0))
            .child(
                row(cx)
                    .w_auto()
                    .gap(px(5.0))
                    .child(status_dot(tone, cx))
                    .child(
                        div()
                            .text_color(tone.colour(cx))
                            .child(status_text(&provider, cx)),
                    ),
            )
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .child(key_note(&provider, cx)),
            );
        let test = Button::new(
            ("aiProviderTest", index),
            tr_cx(cx, "options-test-connection"),
        )
        .icon("test-connection")
        .disabled(provider.status.state == "testing");
        let edit = ToolButton::new(
            ("aiProviderEdit", index),
            "edit",
            tr_cx(cx, "options-edit-62ea6522"),
        );
        let delete = ToolButton::new(
            ("aiProviderDelete", index),
            "delete",
            tr_cx(cx, "options-delete"),
        );
        let tested = provider.id.clone();
        let edited = provider.clone();
        row(cx)
            .py(px(6.0))
            .pl(px(10.0))
            .pr(px(6.0))
            .child(about)
            .child(status)
            .child(test.on_click(cx.listener(move |this, _, _, _| {
                this.controller.test_provider_in_background(&tested);
            })))
            .child(edit.on_click(cx.listener(move |this, _, window, cx| {
                this.open_provider_form(&edited.preset, Some(&edited.id), window, cx);
            })))
            .child(delete.on_click(cx.listener(move |this, _, _, cx| {
                this.ask_delete(&provider, cx);
            })))
    }

    fn add_row(&self, cx: &mut Context<Self>) -> Div {
        let bounds = self.add_button.clone();
        let button = Button::new("aiAddProvider", tr_cx(cx, "options-add-provider"))
            .icon("add")
            .disabled(self.provider_form.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.open_add_menu(window, cx)));
        row(cx)
            .justify_between()
            .child(
                div()
                    .relative()
                    .child(
                        canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(button),
            )
            .child(
                div()
                    .text_color(rgba(ControlColours::active(cx).muted))
                    .child(tr_cx(cx, "options-changes-to-providers-and-keys")),
            )
    }
}
