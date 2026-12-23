use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, FontFeatures, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::input::{Enter, InputEvent, InputState};
use hikari_ai::settings_controller::{AgentRow, AntigravityState, CodexState};
use hikari_shell::controls::{
    Button, ControlColours, ICON, LinkButton, TextField, icon_element, rgba,
};
use hikari_shell::{MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity};
use hikari_theme::{IconColours, UiFont};

use super::AiSettingsPageView;
use super::external_agents::copy_button;
use super::parts::{BOX_RADIUS, row, sign_in_text, tr_arg};
use crate::component_section::busy_icon;
use crate::tr_cx;

const CODE_TEXT: f32 = 22.0;
const OPENAI: &str = "auth.openai.com";

fn slashed_zero() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("zero".to_owned(), 1)]))
}

fn countdown(expires_at: i64, now: i64) -> String {
    let left = (expires_at - now).max(0) / 1000;
    format!("{}:{:02}", left / 60, left % 60)
}

fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

fn note(id: &str, cx: &App) -> AnyElement {
    div()
        .w_full()
        .text_color(rgba(ControlColours::active(cx).muted))
        .child(tr_cx(cx, id))
        .into_any_element()
}

fn busy(id: &'static str, cx: &App) -> AnyElement {
    let icons = IconColours::from_theme(&hikari_shell::active_theme(cx));
    busy_icon(
        id,
        hikari_shell::colour_to_rgba(icons.normal),
        hikari_shell::colour_to_rgba(icons.accent),
    )
}

fn with_icon(role: &str, text: SharedString, window: &mut Window, cx: &mut App) -> Div {
    let ink = ControlColours::active(cx).text;
    let icon = icon_element(role, ICON, ink, false, window, cx);
    row(cx)
        .items_start()
        .children(icon)
        .child(div().flex_1().min_w_0().child(text))
}

impl AiSettingsPageView {
    fn sign_in_codex(&mut self, browser: bool, window: &Window, cx: &mut Context<Self>) {
        self.external.codex_in_browser = browser;
        self.end_sign_in_with(window, cx);
        self.controller.sign_in_codex_in_background(browser);
    }

    fn codex_sign_in_button(
        &self,
        id: &'static str,
        text: &str,
        browser: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id, tr_cx(cx, text)).on_click(cx.listener(move |this, _, window, cx| {
            this.sign_in_codex(browser, window, cx);
        }))
    }

    fn ask_import_codex(&mut self, cx: &mut Context<Self>) {
        let text = |id: &str| tr_cx(cx, id).to_string();
        let import = MessageChoice::new(
            "yes",
            text("options-import"),
            MessageChoiceRole::Accept,
            false,
        );
        let cancel = text("options-cancel");
        let spec = MessageBoxSpec {
            title: text("options-import-the-chatgpt-sign-in-81e1f8db"),
            text: text("options-import-the-chatgpt-sign-in-e4d11ab1"),
            severity: NoticeSeverity::Warning,
            choices: vec![
                import,
                MessageChoice::new("cancel", cancel, MessageChoiceRole::Reject, true),
            ],
            ..MessageBoxSpec::default()
        };
        let controller = self.controller.clone();
        self.ask(spec, move || controller.import_codex_in_background(), cx);
    }

    pub(super) fn codex_rows(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let codex = self.controller.codex();
        let expired = codex.error == "expired";
        if !codex.state.is_empty() || !(codex.error.is_empty() || expired) {
            return vec![self.codex_panel(&codex, window, cx)];
        }
        if expired {
            let warning = rgba(ControlColours::active(cx).warning);
            let text = div()
                .text_color(warning)
                .child(tr_cx(cx, "options-sign-in-expired"));
            let ink = ControlColours::active(cx).text;
            let icon = icon_element("notice-warning", ICON, ink, false, window, cx);
            let again =
                self.codex_sign_in_button("aiCodexSignInAgain", "options-sign-in-again", false, cx);
            return vec![
                row(cx)
                    .children(icon)
                    .child(text)
                    .child(again)
                    .into_any_element(),
                note("options-chatgpt-ended-hikarisub-s-session", cx),
            ];
        }
        if codex.signed_in == Some(true) {
            let sign_out = Button::new("aiCodexSignOut", tr_cx(cx, "options-sign-out")).on_click(
                cx.listener(|this, _, _, _| this.controller.sign_out_codex_in_background()),
            );
            let email = tr_arg(cx, "options-signed-in-as", &codex.email);
            return vec![
                row(cx).child(email).child(sign_out).into_any_element(),
                note("options-codex-runs-with-this-sign", cx),
            ];
        }
        let sign_in = self.codex_sign_in_button(
            "aiCodexSignIn",
            "options-sign-in-with-chatgpt-80a731a1",
            false,
            cx,
        );
        let import = codex.can_import.then(|| {
            let text = tr_cx(cx, "options-import-from-codex-read-only");
            Button::new("aiCodexImport", text)
                .on_click(cx.listener(|this, _, _, cx| this.ask_import_codex(cx)))
        });
        vec![
            div()
                .child(tr_cx(cx, "options-not-signed-in"))
                .into_any_element(),
            row(cx).child(sign_in).children(import).into_any_element(),
            note("options-hikarisub-keeps-its-own-chatgpt", cx),
        ]
    }

    fn codex_panel(
        &self,
        codex: &CodexState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let title = div()
            .font_weight(FontWeight::BOLD)
            .child(tr_cx(cx, "options-sign-in-with-chatgpt-c704271d"));
        let steps = match codex.state.as_str() {
            "" => self.codex_failure(codex, window, cx),
            "code" => self.codex_code(codex, cx),
            state => self.codex_waiting(state, cx),
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.0))
            .p(px(11.0))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(c.accent))
            .rounded(px(BOX_RADIUS))
            .child(title)
            .children(steps)
            .into_any_element()
    }

    fn cancel_codex(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id, tr_cx(cx, "options-cancel"))
            .on_click(cx.listener(|this, _, _, _| this.controller.cancel_sign_in()))
    }

    fn codex_code(&self, codex: &CodexState, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = rgba(ControlColours::active(cx).muted);
        let code = div()
            .font_family(UiFont::mono_family(cx))
            .font_features(slashed_zero())
            .font_weight(FontWeight::BOLD)
            .text_size(px(CODE_TEXT))
            .child(SharedString::from(codex.user_code.clone()));
        let open = LinkButton::new("aiCodexOpen", tr_cx(cx, "options-open-auth-openai-com"))
            .icon("open-link")
            .on_click(cx.listener(|this, _, _, _| {
                this.controller.open_sign_in_page();
            }));
        let left = countdown(codex.expires_at, now_ms());
        let waiting = tr_arg(cx, "options-waiting-for-the-code-it", &left);
        let last = if codex.browser_available {
            let text = tr_cx(cx, "options-can-t-use-a-code");
            LinkButton::new("aiCodexUseBrowser", text)
                .icon("open-link")
                .on_click(cx.listener(|this, _, window, cx| this.sign_in_codex(true, window, cx)))
                .into_any_element()
        } else {
            let busy_port = sign_in_text("portBusy", "", cx);
            div().text_color(muted).child(busy_port).into_any_element()
        };
        vec![
            div()
                .child(tr_cx(cx, "options-open-auth-openai-com-sign"))
                .into_any_element(),
            row(cx)
                .gap(px(10.0))
                .child(code)
                .child(copy_button("aiCodexCopy", codex.user_code.clone(), cx))
                .child(open)
                .into_any_element(),
            row(cx)
                .child(busy("aiCodexBusy", cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(muted)
                        .child(waiting),
                )
                .child(self.cancel_codex("aiCodexCancel", cx))
                .into_any_element(),
            row(cx).child(last).into_any_element(),
        ]
    }

    fn codex_waiting(&self, state: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let in_browser = state == "browser";
        let muted = rgba(ControlColours::active(cx).muted);
        let mut waiting = row(cx).child(busy("aiCodexBusy", cx)).child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(muted)
                .children(in_browser.then(|| tr_cx(cx, "options-waiting-for-the-browser"))),
        );
        let mut steps = Vec::new();
        if in_browser {
            let text = tr_cx(cx, "options-auth-openai-com-is-open");
            steps.push(div().child(text).into_any_element());
            let again = tr_cx(cx, "options-open-the-page-again");
            waiting = waiting.child(Button::new("aiCodexOpenAgain", again).on_click(cx.listener(
                |this, _, _, _| {
                    this.controller.open_sign_in_page();
                },
            )));
        }
        let waiting = waiting.child(self.cancel_codex("aiCodexCancel", cx));
        steps.push(waiting.into_any_element());
        steps
    }

    fn codex_failure(
        &self,
        codex: &CodexState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let error = codex.error.as_str();
        let host = if codex.host.is_empty() {
            OPENAI
        } else {
            &codex.host
        };
        let icon = if error == "codesOff" {
            "notice-warning"
        } else {
            "notice-error"
        };
        let text = sign_in_text(error, host, cx);
        let retry = match error {
            "portBusy" => None,
            "codesOff" => Some(("options-sign-in-through-the-browser", true)),
            "codeExpired" => Some(("options-get-a-new-code", false)),
            _ => Some(("options-try-again", self.external.codex_in_browser)),
        };
        let retry = retry.map(|(text, browser)| {
            self.codex_sign_in_button("aiCodexRetry", text, browser, cx)
                .primary()
        });
        let dismiss = self.cancel_codex("aiCodexDismiss", cx);
        vec![
            with_icon(icon, text, window, cx).into_any_element(),
            row(cx).children(retry).child(dismiss).into_any_element(),
        ]
    }

    pub(super) fn google_rows(
        &mut self,
        agent: &AgentRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let google = self.controller.antigravity();
        let mut rows = Vec::new();
        if !google.state.is_empty() {
            rows.push(self.google_panel(&google, window, cx));
        } else if google.signed_in {
            let sign_out = Button::new("aiAntigravitySignOut", tr_cx(cx, "options-sign-out"))
                .on_click(cx.listener(|this, _, _, _| {
                    this.controller.sign_out_antigravity_in_background();
                }));
            let text = tr_cx(cx, "options-signed-in-with-google");
            rows.push(row(cx).child(text).child(sign_out).into_any_element());
        } else if agent.found && agent.refused.is_empty() {
            let sign_in = tr_cx(cx, "options-sign-in-with-google");
            let sign_in = Button::new("aiAntigravitySignIn", sign_in).on_click(cx.listener(
                |this, _, window, cx| {
                    this.end_sign_in_with(window, cx);
                    this.controller.sign_in_antigravity_in_background();
                },
            ));
            let text = tr_cx(cx, "options-not-signed-in");
            rows.push(row(cx).child(text).child(sign_in).into_any_element());
        }
        if google.state != "code" {
            self.external.google_code = None;
        }
        let error = if google.not_on_path {
            tr_cx(cx, "options-antigravity-isn-t-on-path")
        } else {
            SharedString::from(google.error)
        };
        if !error.is_empty() {
            rows.push(with_icon("notice-error", error, window, cx).into_any_element());
        }
        if agent.found {
            rows.push(note("options-hikarisub-keeps-its-own-google", cx));
        }
        rows
    }

    fn enter_google_code(&mut self, cx: &mut Context<Self>) {
        let Some((code, _)) = &self.external.google_code else {
            return;
        };
        let code = code.read(cx).value().trim().to_owned();
        if !code.is_empty() {
            self.external.google_code = None;
            self.controller.enter_antigravity_code(&code);
        }
    }

    fn google_code_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hint = tr_cx(cx, "options-code-from-google-s-page");
        let (field, _) = self.external.google_code.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(hint.clone()));
            let typed = cx.subscribe(&field, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.enter_google_code(cx),
                _ => cx.notify(),
            });
            (field, typed)
        });
        let empty = field.read(cx).value().trim().is_empty();
        let text = TextField::new("aiAntigravityCode", field).aria_label(hint);
        let go_on = Button::new("aiAntigravityContinue", tr_cx(cx, "options-continue"))
            .primary()
            .disabled(empty)
            .on_click(cx.listener(|this, _, _, cx| this.enter_google_code(cx)));
        row(cx)
            .id("aiAntigravityCodeRow")
            .on_action(|_: &Enter, _, _| {})
            .child(div().flex_1().min_w_0().child(text))
            .child(go_on)
            .into_any_element()
    }

    fn google_panel(
        &mut self,
        google: &AntigravityState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = match google.state.as_str() {
            "code" => "options-google-s-sign-in-page",
            "checking" => "options-checking-the-code",
            _ => "options-starting-antigravity-s-sign-in",
        };
        let asks = google.state == "code";
        let code = asks.then(|| self.google_code_row(window, cx));
        let again = asks.then(|| {
            Button::new(
                "aiAntigravityOpenAgain",
                tr_cx(cx, "options-open-the-page-again"),
            )
            .on_click(cx.listener(|this, _, _, _| this.controller.open_google_page()))
        });
        let cancel = Button::new("aiAntigravityCancel", tr_cx(cx, "options-cancel"))
            .on_click(cx.listener(|this, _, _, _| this.controller.cancel_antigravity_sign_in()));
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .child(div().child(tr_cx(cx, text)))
            .children(code)
            .child(
                row(cx)
                    .child(busy("aiAntigravityBusy", cx))
                    .child(div().flex_1())
                    .children(again)
                    .child(cancel),
            )
            .into_any_element()
    }
}
