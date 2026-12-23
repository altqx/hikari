use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::input::{Enter, InputEvent, InputState};
use hikari_ai::features::AcpAgent;
use hikari_ai::settings_controller::CustomAgentRow;
use hikari_shell::controls::{BODY_TEXT, Button, ControlColours, TextField, ToolButton, rgba};
use hikari_theme::UiFont;

use super::AiSettingsPageView;
use super::external_agents::{boxed, refusal_text};
use super::parts::{form_row, row};
use crate::settings_bridge::flush_ai_settings_outbound;
use crate::tr_cx;

/// The open form that adds an agent, or edits the one with this id.
pub(super) struct AgentEditor {
    id: String,
    name: Entity<InputState>,
    command: Entity<InputState>,
    arguments: Entity<InputState>,
    _typed: [Subscription; 2],
}

impl AgentEditor {
    fn new(agent: &AcpAgent, window: &mut Window, cx: &mut Context<AiSettingsPageView>) -> Self {
        let mut field = |text: &str, hint: &'static str| {
            let text = text.to_owned();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(text)
                    .placeholder(hint)
            })
        };
        let name = field(&agent.name, "");
        let command = field(&agent.command, "my-agent");
        let arguments = field(&agent.arguments, "--acp");
        window.focus(&name.focus_handle(cx), cx);
        let typed = [&name, &command]
            .map(|field| cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify()));
        Self {
            id: agent.id.clone(),
            name,
            command,
            arguments,
            _typed: typed,
        }
    }

    fn agent(&self, cx: &App) -> AcpAgent {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        AcpAgent {
            id: self.id.clone(),
            name: text(&self.name),
            command: text(&self.command),
            arguments: text(&self.arguments),
            ..AcpAgent::default()
        }
    }
}

impl AiSettingsPageView {
    fn edit_agent(&mut self, agent: &AcpAgent, window: &mut Window, cx: &mut Context<Self>) {
        self.external.editor = Some(AgentEditor::new(agent, window, cx));
        cx.notify();
    }

    fn save_agent(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.external.editor.take() {
            self.controller.save_custom_agent(editor.agent(cx));
            flush_ai_settings_outbound(cx);
            cx.notify();
        }
    }

    fn remove_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        self.controller.remove_custom_agent(id);
        flush_ai_settings_outbound(cx);
        cx.notify();
    }

    pub(super) fn custom_agent_rows(&self, cx: &mut Context<Self>) -> Div {
        let editing = self.external.editor.as_ref();
        let mut list = div().flex().flex_col().w_full().gap(px(6.0));
        for (index, agent) in self.controller.custom_agents().into_iter().enumerate() {
            let form = editing.filter(|editor| editor.id == agent.agent.id);
            let shown = match form {
                Some(editor) => self.agent_form(editor, cx),
                None => self.custom_agent(index, &agent, cx),
            };
            list = list.child(boxed(cx).child(shown));
        }
        let new = editing.filter(|editor| editor.id.is_empty());
        let form = new.map(|editor| self.agent_form(editor, cx));
        let add = Button::new("aiAddCustomAgent", tr_cx(cx, "options-add-agent"))
            .icon("add")
            .disabled(editing.is_some())
            .on_click(cx.listener(|this, _, window, cx| {
                this.edit_agent(&AcpAgent::default(), window, cx);
            }));
        let muted = rgba(ControlColours::active(cx).muted);
        list.children(form).child(row(cx).child(add)).child(
            div()
                .text_color(muted)
                .child(tr_cx(cx, "options-any-agent-that-speaks-acp")),
        )
    }

    fn custom_agent(
        &self,
        index: usize,
        shown: &CustomAgentRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let agent = &shown.agent;
        let runs = format!("{} {}", agent.command, agent.arguments);
        let one_line = || {
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .text_color(rgba(c.muted))
        };
        let edited = agent.clone();
        let edit = ToolButton::new(
            ("aiCustomAgentEdit", index),
            "edit",
            tr_cx(cx, "options-edit-62ea6522"),
        )
        .on_click(cx.listener(move |this, _, window, cx| this.edit_agent(&edited, window, cx)));
        let id = agent.id.clone();
        let delete = ToolButton::new(
            ("aiCustomAgentDelete", index),
            "delete",
            tr_cx(cx, "options-delete"),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.remove_agent(&id, cx)));
        let refused = refusal_text(shown.refused, cx);
        let low_rights = (shown.low_rights && refused.is_none() && !shown.path.is_empty())
            .then(|| tr_cx(cx, "options-on-windows-this-agent-runs"));
        let place = if let Some(refused) = refused {
            div().text_color(rgba(c.warning)).child(refused)
        } else if shown.checked && shown.path.is_empty() {
            one_line().child(tr_cx(cx, "options-not-found-on-path"))
        } else {
            one_line().child(SharedString::from(shown.path.clone()))
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .child(
                row(cx)
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(agent.name.clone())),
                    )
                    .child(
                        one_line()
                            .flex_1()
                            .font_family(UiFont::mono_family(cx))
                            .child(SharedString::from(runs.trim().to_owned())),
                    )
                    .child(edit)
                    .child(delete),
            )
            .child(place)
            .children(low_rights.map(|text| div().text_color(rgba(c.muted)).child(text)))
            .into_any_element()
    }

    fn agent_form(&self, editor: &AgentEditor, cx: &mut Context<Self>) -> AnyElement {
        let mono = UiFont::mono_family(cx);
        let agent = editor.agent(cx);
        let fields = [
            ("aiCustomAgentName", "options-name", &editor.name, false),
            (
                "aiCustomAgentCommand",
                "main-window-command",
                &editor.command,
                true,
            ),
            (
                "aiCustomAgentArguments",
                "options-arguments",
                &editor.arguments,
                true,
            ),
        ];
        let rows = fields.map(|(id, label, state, code)| {
            let label = tr_cx(cx, label);
            let field = TextField::new(id, state).aria_label(label.clone());
            let field = if code {
                field.font(mono.clone(), BODY_TEXT)
            } else {
                field
            };
            form_row(format!("{id}Row"), label, field, cx).into_any_element()
        });
        let cancel = Button::new("aiCustomAgentCancel", tr_cx(cx, "options-cancel")).on_click(
            cx.listener(|this, _, _, cx| {
                this.external.editor = None;
                cx.notify();
            }),
        );
        let save = Button::new("aiCustomAgentSave", tr_cx(cx, "options-save"))
            .primary()
            .disabled(agent.name.is_empty() || agent.command.is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.save_agent(cx)));
        div()
            .id("aiCustomAgentForm")
            .on_action(|_: &Enter, _, _| {})
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .children(rows)
            .child(row(cx).child(div().flex_1()).child(cancel).child(save))
            .into_any_element()
    }
}
