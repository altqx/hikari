use gpui::{
    AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::input::{Enter, InputState, TextareaState};
use hikari_ai::features::{McpServerForm, McpServerRow};
use hikari_shell::controls::{
    BODY_TEXT, Button, CheckBox, ComboBox, ControlColours, TextArea, TextField, rgba,
};
use hikari_theme::UiFont;

use super::parts::{BOX_RADIUS, check_note, form_row, row, tr_arg};
use crate::tr_cx;

pub(super) enum McpServerFormEvent {
    Save(McpServerForm),
    Closed,
}

/// The open form that adds an MCP server or edits a saved one.
pub(super) struct McpServerFormView {
    saved: Option<McpServerRow>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    environment: Entity<TextareaState>,
    url: Entity<InputState>,
    bearer: Entity<InputState>,
    http: bool,
    trusted: bool,
    saving: bool,
    error: Option<&'static str>,
}

impl EventEmitter<McpServerFormEvent> for McpServerFormView {}

fn error_text(field: &str) -> &'static str {
    match field {
        "name" => "options-give-the-server-a-name",
        "command" => "options-type-the-command-that-starts",
        "url" => "options-type-the-server-s-http",
        "environment" => "options-write-each-variable-as-name",
        _ => "options-the-keychain-didn-t-take",
    }
}

impl McpServerFormView {
    pub(super) fn new(
        saved: Option<McpServerRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (environment_hint, bearer_hint) = if saved.is_some() {
            (
                tr_cx(cx, "options-leave-empty-to-keep-the-fbf08fa3"),
                tr_cx(cx, "options-leave-empty-to-keep-the-9552452b"),
            )
        } else {
            ("API_KEY=…".into(), tr_cx(cx, "options-optional"))
        };
        let server = saved.as_ref();
        let mut field = |text: Option<&String>, hint: SharedString| {
            let text = text.cloned().unwrap_or_default();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(text)
                    .placeholder(hint)
            })
        };
        let name = field(server.map(|s| &s.name), SharedString::default());
        let command = field(
            server.map(|s| &s.command),
            "npx -y @modelcontextprotocol/server-everything".into(),
        );
        let url = field(server.map(|s| &s.url), "https://example.com/mcp".into());
        let bearer = field(None, bearer_hint);
        bearer.update(cx, |bearer, cx| bearer.set_masked(true, window, cx));
        let environment = cx.new(|cx| TextareaState::new(window, cx).placeholder(environment_hint));
        window.focus(&name.focus_handle(cx), cx);
        Self {
            http: server.is_some_and(|s| s.transport == "http"),
            trusted: server.is_some_and(|s| s.trusted),
            saved,
            name,
            command,
            environment,
            url,
            bearer,
            saving: false,
            error: None,
        }
    }

    pub(super) fn edits(&self, id: &str) -> bool {
        self.saved.as_ref().is_some_and(|saved| saved.id == id)
    }

    pub(super) fn is_new(&self) -> bool {
        self.saved.is_none()
    }

    pub(super) fn save_failed(&mut self, field: &'static str, cx: &mut Context<Self>) {
        self.saving = false;
        self.error = Some(field);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let form = McpServerForm {
            id: self
                .saved
                .as_ref()
                .map(|saved| saved.id.clone())
                .unwrap_or_default(),
            name: text(&self.name),
            transport: if self.http { "http" } else { "stdio" }.to_owned(),
            command: text(&self.command),
            url: text(&self.url),
            environment: if self.http {
                String::new()
            } else {
                self.environment.read(cx).value().to_string()
            },
            bearer: if self.http {
                text(&self.bearer)
            } else {
                String::new()
            },
            trusted: self.trusted,
        };
        cx.emit(McpServerFormEvent::Save(form));
        cx.notify();
    }

    fn command_rows(&self, form: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        let mono = UiFont::mono_family(cx);
        let command = tr_cx(cx, "main-window-command");
        let environment = tr_cx(cx, "options-environment");
        form.child(form_row(
            "aiMcpServerCommandRow",
            command.clone(),
            TextField::new("aiMcpServerCommand", &self.command)
                .font(mono.clone(), BODY_TEXT)
                .aria_label(command),
            cx,
        ))
        .child(form_row(
            "aiMcpServerEnvironmentRow",
            environment.clone(),
            TextArea::new("aiMcpServerEnvironment", &self.environment)
                .font(mono, BODY_TEXT)
                .aria_label(environment),
            cx,
        ))
        .child(check_note(tr_cx(cx, "options-one-name-value-per-line"), cx))
    }

    fn url_rows(&self, form: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        let url = tr_cx(cx, "options-url");
        let bearer = tr_cx(cx, "options-bearer-token");
        form.child(form_row(
            "aiMcpServerUrlRow",
            url.clone(),
            TextField::new("aiMcpServerUrl", &self.url).aria_label(url),
            cx,
        ))
        .child(form_row(
            "aiMcpServerBearerRow",
            bearer.clone(),
            TextField::new("aiMcpServerBearer", &self.bearer).aria_label(bearer),
            cx,
        ))
        .child(check_note(tr_cx(cx, "options-the-token-goes-to-the"), cx))
    }
}

impl Render for McpServerFormView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let title = match &self.saved {
            Some(saved) => tr_arg(cx, "options-edit-aaf1511f", &saved.name),
            None => tr_cx(cx, "options-add-an-mcp-server"),
        };
        let name = tr_cx(cx, "options-name");
        let runs_as = tr_cx(cx, "options-runs-as");
        let kinds = vec![
            tr_cx(cx, "options-a-command-on-this-computer"),
            tr_cx(cx, "options-a-url-streamable-http"),
        ];
        let this = cx.entity().downgrade();
        let kind = ComboBox::new("aiMcpServerKind", kinds, Some(usize::from(self.http)))
            .aria_label(runs_as.clone())
            .on_select(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.http = index == 1;
                    cx.notify();
                });
            });
        let mut form = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.0))
            .p(px(11.0))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(c.accent))
            .rounded(px(BOX_RADIUS))
            .child(div().font_weight(FontWeight::BOLD).child(title))
            .child(form_row(
                "aiMcpServerNameRow",
                name.clone(),
                TextField::new("aiMcpServerName", &self.name).aria_label(name),
                cx,
            ))
            .child(form_row("aiMcpServerKindRow", runs_as, kind, cx));
        form = if self.http {
            self.url_rows(form, cx)
        } else {
            self.command_rows(form, cx)
        };
        let this = cx.entity().downgrade();
        let trusted = CheckBox::new(
            "aiMcpServerTrusted",
            tr_cx(cx, "options-trust-what-this-server-says"),
        )
        .wrap()
        .checked(self.trusted)
        .on_toggle(move |trusted, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.trusted = trusted;
                cx.notify();
            });
        });
        let error = self
            .error
            .map(|field| check_note(tr_cx(cx, error_text(field)), cx).text_color(rgba(c.danger)));
        let cancel = Button::new("aiMcpServerCancel", tr_cx(cx, "options-cancel"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(McpServerFormEvent::Closed)));
        let save_text = if self.saved.is_some() {
            "options-save"
        } else {
            "options-add-40552307"
        };
        let save = Button::new("aiMcpServerSave", tr_cx(cx, save_text))
            .primary()
            .disabled(self.saving)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        form.child(trusted)
            .child(check_note(tr_cx(cx, "options-a-trusted-server-s-read"), cx))
            .children(error)
            .child(row(cx).justify_end().child(cancel).child(save))
            .id("aiMcpServerForm")
            .on_action(|_: &Enter, _, _| {})
    }
}
