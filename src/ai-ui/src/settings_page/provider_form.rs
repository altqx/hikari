use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::settings_controller::{
    AiSettingsController, DraftState, ProviderForm, gemini_keys_url, open_router_keys_url,
};
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, LinkButton, TextField, ToolButton, rgba,
};
use hikari_theme::{IconColours, UiFont};

use super::parts::{
    BOX_RADIUS, Tone, download_notice, failure_text, indented, megabytes, muted_text, row,
    status_dot, tr_arg, tr_count,
};
use super::providers::preset_name;
use crate::component_section::busy_icon;
use crate::tr_cx;

const NOTE_INDENT: f32 = 182.0;
const MONO_TEXT: f32 = 13.0;

pub(super) struct ProviderFormClosed;

/// The open form that adds a provider or edits a saved one.
pub(super) struct ProviderFormView {
    controller: AiSettingsController,
    preset: &'static str,
    saved: Option<SavedProvider>,
    name: Entity<InputState>,
    id: Entity<InputState>,
    base_url: Entity<InputState>,
    key: Entity<InputState>,
    responses: bool,
    key_shown: bool,
    _subscriptions: Vec<Subscription>,
}

struct SavedProvider {
    id: String,
    name: String,
    signed_in: bool,
}

impl EventEmitter<ProviderFormClosed> for ProviderFormView {}

impl ProviderFormView {
    pub(super) fn new(
        controller: AiSettingsController,
        preset: &'static str,
        provider_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stored = provider_id.and_then(|id| controller.form(id));
        let saved = provider_id.and_then(|id| {
            let row = controller.providers().into_iter().find(|p| p.id == id)?;
            Some((
                row.needs_key,
                SavedProvider {
                    id: row.id,
                    name: row.name,
                    signed_in: row.signed_in,
                },
            ))
        });
        let has_key = saved.as_ref().is_some_and(|(needs_key, _)| *needs_key);
        let saved = saved.map(|(_, saved)| saved);
        let custom = preset == "custom";
        let name_text = match &stored {
            Some(stored) => stored.name.clone(),
            None if custom => String::new(),
            None => preset_name(preset, cx).to_string(),
        };
        let id_text = saved.as_ref().map_or_else(
            || controller.new_provider_id(preset),
            |saved| saved.id.clone(),
        );
        let url_text = stored
            .as_ref()
            .map_or_else(String::new, |stored| stored.base_url.clone());
        let key_hint: SharedString = if has_key {
            tr_cx(cx, "options-saved-in-the-keychain-type")
        } else if preset == "openrouter" {
            "sk-or-v1-…".into()
        } else {
            SharedString::default()
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name_text));
        let id = cx.new(|cx| InputState::new(window, cx).default_value(id_text));
        let base_url = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(url_text)
                .placeholder("http://localhost:11434/v1")
        });
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(key_hint)
        });
        let first = if custom && saved.is_none() {
            &base_url
        } else {
            &key
        };
        window.focus(&first.focus_handle(cx), cx);
        let subscriptions = vec![
            cx.subscribe(&name, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&key, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.test(cx);
                }
            }),
        ];
        Self {
            controller,
            preset,
            responses: stored.is_some_and(|stored| stored.wire == "responses"),
            saved,
            name,
            id,
            base_url,
            key,
            key_shown: false,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn edits(&self, provider_id: &str) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|saved| saved.id == provider_id)
    }

    pub(super) fn is_new(&self) -> bool {
        self.saved.is_none()
    }

    fn values(&self, cx: &Context<Self>) -> ProviderForm {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        ProviderForm {
            id: self
                .saved
                .as_ref()
                .map(|saved| saved.id.clone())
                .unwrap_or_default(),
            preset: self.preset.to_owned(),
            name: text(&self.name),
            base_url: text(&self.base_url),
            wire: if self.responses {
                "responses".to_owned()
            } else {
                "chat-completions".to_owned()
            },
            key: text(&self.key),
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.controller.draft().state.as_str(),
            "testing" | "saving" | "signingIn"
        )
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.controller.test_draft_in_background(&self.values(cx));
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.controller.save_draft_in_background(&self.values(cx));
        }
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.controller
                .sign_in_draft_in_background(&self.values(cx));
        }
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(saved) = &self.saved {
            self.controller.sign_out_provider_in_background(&saved.id);
        }
        cx.emit(ProviderFormClosed);
    }

    fn toggle_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key_shown = !self.key_shown;
        let masked = !self.key_shown;
        self.key
            .update(cx, |key, cx| key.set_masked(masked, window, cx));
        cx.notify();
    }

    fn title(&self, cx: &Context<Self>) -> SharedString {
        match &self.saved {
            Some(saved) => tr_arg(cx, "options-edit-aaf1511f", &saved.name),
            None if self.preset == "custom" => tr_cx(cx, "options-add-a-custom-endpoint"),
            None => tr_arg(cx, "options-add-9348a0c5", &preset_name(self.preset, cx)),
        }
    }

    fn key_label(&self, cx: &Context<Self>) -> SharedString {
        tr_cx(
            cx,
            match self.preset {
                "gemini" => "options-gemini-api-key",
                "openrouter" => "options-openrouter-key",
                "custom" => "options-api-key-optional",
                _ => "options-api-key",
            },
        )
    }

    fn key_row(
        &self,
        label: SharedString,
        signed_in: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let c = ControlColours::active(cx);
        let mut keys = row(cx);
        if signed_in {
            keys = keys.child(tr_cx(cx, "options-signed-in-openrouter")).child(
                Button::new("aiOpenRouterSignOut", tr_cx(cx, "options-sign-out"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
            );
        } else if self.preset == "openrouter" {
            keys = keys.child(
                Button::new(
                    "aiOpenRouterSignIn",
                    tr_cx(cx, "options-sign-in-with-openrouter"),
                )
                .disabled(busy || !self.has_name(cx))
                .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
            );
        }
        if self.preset == "openrouter" {
            keys = keys.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgba(c.muted))
                    .child(tr_cx(cx, "options-or-paste-a-key")),
            );
        }
        let (icon, tip) = if self.key_shown {
            ("hide", "options-hide-key")
        } else {
            ("show", "options-show-key")
        };
        keys.child(
            div()
                .flex_1()
                .min_w_0()
                .child(TextField::new("aiProviderKey", &self.key).aria_label(label)),
        )
        .child(
            ToolButton::new("aiProviderShowKey", icon, tr_cx(cx, tip))
                .checked(self.key_shown)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_key(window, cx))),
        )
    }

    fn has_name(&self, cx: &Context<Self>) -> bool {
        !self.name.read(cx).value().trim().is_empty()
    }

    fn waiting_box(&self, cx: &mut Context<Self>) -> gpui::Div {
        let c = ControlColours::active(cx);
        let icons = IconColours::from_theme(&hikari_shell::active_theme(cx));
        let open = self.controller.clone();
        let cancel = self.controller.clone();
        indented(NOTE_INDENT, cx).child(
            row(cx)
                .id("aiOpenRouterWaiting")
                .px(px(10.0))
                .py(px(8.0))
                .border_1()
                .border_color(rgba(c.line))
                .rounded(px(BOX_RADIUS))
                .child(busy_icon(
                    "aiOpenRouterBusy",
                    hikari_shell::colour_to_rgba(icons.normal),
                    hikari_shell::colour_to_rgba(icons.accent),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(tr_cx(cx, "options-waiting-for-openrouter-ai-in")),
                )
                .child(
                    Button::new(
                        "aiOpenRouterOpenAgain",
                        tr_cx(cx, "options-open-the-page-again"),
                    )
                    .on_click(move |_, _, _| {
                        open.open_sign_in_page();
                    }),
                )
                .child(
                    Button::new("aiOpenRouterCancel", tr_cx(cx, "options-cancel"))
                        .on_click(move |_, _, _| cancel.cancel_sign_in()),
                ),
        )
    }

    fn sign_out_note(&self, cx: &mut Context<Self>) -> gpui::Div {
        const LINK: &str = "\u{1}";
        let text = tr_arg(cx, "options-sign-out-deletes-the-key", LINK);
        let (before, after) = text.split_once(LINK).unwrap_or((&text, ""));
        let words = |text: &str| {
            text.split_inclusive(' ')
                .map(|word| {
                    div()
                        .whitespace_nowrap()
                        .child(SharedString::from(word.to_owned()))
                })
                .collect::<Vec<_>>()
        };
        let line = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .children(words(before))
            .child(
                div().my(px(-2.0)).child(
                    LinkButton::new(
                        "aiOpenRouterKeys",
                        tr_cx(cx, "options-your-openrouter-keys"),
                    )
                    .on_click(|_, _, cx| cx.open_url(open_router_keys_url())),
                ),
            )
            .children(words(after));
        muted_text(NOTE_INDENT, line, cx)
    }

    fn status_row(&self, draft: &DraftState, busy: bool, cx: &mut Context<Self>) -> gpui::Div {
        let text = match draft.state.as_str() {
            "testing" if self.controller.download().active => {
                Some(tr_cx(cx, "options-tests-when-the-download-finishes"))
            }
            "testing" => Some(tr_cx(cx, "options-testing")),
            "saving" => Some(tr_cx(cx, "options-saving-db7d613f")),
            "ok" => Some(tr_count(cx, "options-connected-model-s", draft.models)),
            "failed" => Some(failure_text(
                &draft.error,
                draft.http_status,
                &draft.detail,
                cx,
            )),
            _ => None,
        };
        let tone = Tone::of_state(&draft.state);
        let save = if self.is_new() {
            "options-add-40552307"
        } else {
            "options-save"
        };
        let mut status = row(cx).mt(px(4.0));
        if text.is_some() {
            status = status.child(status_dot(tone, cx));
        }
        status
            .child(
                div()
                    .id("aiDraftStatus")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(tone.colour(cx))
                    .children(text),
            )
            .child(
                Button::new("aiDraftTest", tr_cx(cx, "options-test-connection"))
                    .icon("test-connection")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.test(cx))),
            )
            .child(
                Button::new("aiDraftCancel", tr_cx(cx, "options-cancel"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ProviderFormClosed))),
            )
            .child(
                Button::new("aiDraftSave", tr_cx(cx, save))
                    .primary()
                    .disabled(busy || !self.has_name(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
    }
}

/// qt-final's `SettingsRow`: the label over its control, highlighted under the mouse.
fn form_row(
    id: &'static str,
    label: SharedString,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let raised = rgba(ControlColours::active(cx).raised);
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .mx(px(-8.0))
        .my(px(-4.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(BOX_RADIUS))
        .hover(move |row| row.bg(raised))
        .child(label)
        .child(control)
}

impl Render for ProviderFormView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let draft = self.controller.draft();
        let busy = self.busy();
        let custom = self.preset == "custom";
        let signed_in = self.saved.as_ref().is_some_and(|saved| saved.signed_in);
        let name_label = tr_cx(cx, "options-name");
        let id_label = tr_cx(cx, "options-id");
        let key_label = self.key_label(cx);
        let mono = UiFont::mono_family(cx);

        let mut form = div()
            .id("aiProviderForm")
            .on_action(|_: &gpui_component::input::Enter, _, _| {})
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.0))
            .p(px(11.0))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(c.accent))
            .rounded(px(BOX_RADIUS))
            .child(div().font_weight(FontWeight::BOLD).child(self.title(cx)))
            .child(form_row(
                "aiProviderNameRow",
                name_label.clone(),
                TextField::new("aiProviderName", &self.name).aria_label(name_label),
                cx,
            ))
            .child(form_row(
                "aiProviderIdRow",
                id_label.clone(),
                div().h(px(16.0)).flex().items_center().child(
                    gpui_component::input::Input::new(&self.id)
                        .readonly(true)
                        .appearance(false)
                        .px(px(0.0))
                        .py(px(0.0))
                        .font_family(mono)
                        .text_size(px(MONO_TEXT))
                        .text_color(rgba(c.muted))
                        .aria_label(id_label),
                ),
                cx,
            ));
        if custom {
            let url_label = tr_cx(cx, "options-base-url");
            let apis = vec![
                tr_cx(cx, "options-chat-completions"),
                tr_cx(cx, "options-responses"),
            ];
            let this = cx.entity().downgrade();
            form = form
                .child(form_row(
                    "aiProviderBaseUrlRow",
                    url_label.clone(),
                    TextField::new("aiProviderBaseUrl", &self.base_url).aria_label(url_label),
                    cx,
                ))
                .child(form_row(
                    "aiProviderWireRow",
                    tr_cx(cx, "options-api"),
                    row(cx).child(
                        ComboBox::new("aiProviderWire", apis, Some(usize::from(self.responses)))
                            .aria_label(tr_cx(cx, "options-api"))
                            .on_select(move |index, _, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.responses = index == 1;
                                    cx.notify();
                                });
                            }),
                    ),
                    cx,
                ));
        }
        let keys = self.key_row(key_label.clone(), signed_in, busy, cx);
        form = form.child(form_row("aiProviderKeyRow", key_label, keys, cx));
        if self.preset == "gemini" {
            form = form
                .child(
                    indented(NOTE_INDENT, cx).child(
                        row(cx).child(
                            LinkButton::new(
                                "aiGeminiKeys",
                                tr_cx(cx, "options-get-a-key-in-google"),
                            )
                            .icon("open-link")
                            .on_click(|_, _, cx| cx.open_url(gemini_keys_url())),
                        ),
                    ),
                )
                .child(muted_text(
                    NOTE_INDENT,
                    tr_cx(cx, "options-a-key-from-google-ai"),
                    cx,
                ));
        }
        if signed_in {
            form = form.child(self.sign_out_note(cx));
        } else if self.preset == "openrouter" {
            form = form.child(muted_text(
                NOTE_INDENT,
                tr_cx(cx, "options-sign-in-opens-openrouter-ai"),
                cx,
            ));
        }
        if draft.state == "signingIn" {
            form = form.child(self.waiting_box(cx));
        }
        if custom {
            form = form.child(muted_text(
                NOTE_INDENT,
                tr_cx(cx, "options-a-local-server-such-as"),
                cx,
            ));
        }
        let download = self.controller.download();
        if download.needed {
            let title = if download.size > 0 {
                tr_arg(
                    cx,
                    "options-your-first-provider-downloads-the-89b9c29a",
                    &megabytes(download.size).to_string(),
                )
            } else {
                tr_cx(cx, "options-your-first-provider-downloads-the-0f4a36f6")
            };
            let text = tr_cx(cx, "options-test-connection-and-add-download");
            form = form.child(download_notice(&download, title, text, window, cx));
        }
        form.child(self.status_row(&draft, busy, cx))
    }
}
