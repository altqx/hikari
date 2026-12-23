use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use hikari_ai::features::{McpServerForm, McpServerRow, McpToolRow};
use hikari_shell::controls::{Button, CheckBox, ControlColours, ToolButton, rgba};
use hikari_theme::UiFont;

use super::AiSettingsPageView;
use super::mcp_server_form::{McpServerFormEvent, McpServerFormView};
use super::parts::{Tone, form_row, indented, row, status_dot, tr_arg, tr_count};
use crate::settings_bridge::flush_ai_settings_outbound;
use crate::tr_cx;

const STATUS_WIDTH: f32 = 260.0;
const TRUST_INSET: f32 = 12.0;
const TOOL_INSET: f32 = 36.0;

pub(super) struct OpenMcpServerForm {
    view: Entity<McpServerFormView>,
    saving: Option<Task<()>>,
    _events: Subscription,
}

fn status_text(server: &McpServerRow, cx: &gpui::App) -> SharedString {
    let status = server.status.as_ref();
    match status.map(|status| status.state.as_str()) {
        Some("connecting") => tr_cx(cx, "options-starting"),
        Some("ready") => {
            let tools = status.map_or(0, |status| status.tools.max(0));
            tr_count(cx, "options-connected-tool-s", tools as usize)
        }
        Some("failed") => match status.map(|status| status.error.as_str()) {
            Some("") | None => tr_cx(cx, "options-failed-c85abb4c"),
            Some(error) => tr_arg(cx, "options-failed-98f799be", error),
        },
        _ => tr_cx(cx, "options-starts-when-the-agent-needs"),
    }
}

fn tone(server: &McpServerRow) -> Tone {
    match server.status.as_ref().map(|status| status.state.as_str()) {
        Some("ready") => Tone::Ok,
        Some("failed") => Tone::Bad,
        _ => Tone::Muted,
    }
}

impl AiSettingsPageView {
    fn open_mcp_server_form(
        &mut self,
        server: Option<McpServerRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| McpServerFormView::new(server, window, cx));
        let events = cx.subscribe(
            &view,
            |this, _, event: &McpServerFormEvent, cx| match event {
                McpServerFormEvent::Save(form) => this.save_mcp_server(form.clone(), cx),
                McpServerFormEvent::Closed => {
                    this.mcp_server_form = None;
                    cx.notify();
                }
            },
        );
        self.mcp_server_form = Some(OpenMcpServerForm {
            view,
            saving: None,
            _events: events,
        });
        cx.notify();
    }

    fn save_mcp_server(&mut self, form: McpServerForm, cx: &mut Context<Self>) {
        let servers = Arc::clone(&self.mcp_servers);
        let save = cx
            .background_executor()
            .spawn(async move { servers.save(form) });
        let saving = cx.spawn(async move |this, cx| {
            let result = save.await;
            let _ = this.update(cx, |this, cx| {
                match (result, &this.mcp_server_form) {
                    (Err(field), Some(form)) => {
                        form.view.update(cx, |view, cx| view.save_failed(field, cx));
                    }
                    _ => this.mcp_server_form = None,
                }
                flush_ai_settings_outbound(cx);
                cx.notify();
            });
        });
        if let Some(form) = &mut self.mcp_server_form {
            form.saving = Some(saving);
        }
    }

    fn change_mcp_servers(&mut self, cx: &mut Context<Self>) {
        flush_ai_settings_outbound(cx);
        cx.notify();
    }

    fn ask_delete_mcp_server(&mut self, server: &McpServerRow, cx: &mut Context<Self>) {
        let servers = Arc::clone(&self.mcp_servers);
        let id = server.id.clone();
        self.ask_first(
            tr_cx(cx, "options-delete-mcp-server"),
            tr_arg(cx, "options-delete-the-mcp-server", &server.name),
            tr_cx(cx, "options-its-secrets-are-removed-from"),
            tr_cx(cx, "options-delete"),
            move || {
                std::thread::spawn(move || servers.remove(&id));
            },
            cx,
        );
    }

    pub(super) fn mcp_servers_header(&self, cx: &mut Context<Self>) -> Div {
        let none = self.mcp_server_form.is_none() && self.mcp_servers().is_empty();
        let muted = rgba(ControlColours::active(cx).muted);
        let space = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(muted)
            .when(none, |space| {
                space.child(tr_cx(cx, "options-no-mcp-servers-yet-add"))
            });
        let add = Button::new("aiAddMcpServer", tr_cx(cx, "options-add-server"))
            .icon("add")
            .disabled(self.mcp_server_form.is_some())
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_mcp_server_form(None, window, cx);
            }));
        div().pt(px(8.0)).child(form_row(
            "aiMcpServers",
            tr_cx(cx, "options-mcp-servers"),
            row(cx).child(space).child(add),
            cx,
        ))
    }

    pub(super) fn mcp_server_list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let form = self.mcp_server_form.as_ref().map(|form| form.view.clone());
        let mut list: Vec<AnyElement> = Vec::new();
        for (index, server) in self.mcp_servers().into_iter().enumerate() {
            let editing = form
                .as_ref()
                .filter(|form| form.read(cx).edits(&server.id))
                .cloned();
            list.push(match editing {
                Some(form) => form.into_any_element(),
                None => self.mcp_server_row(index, &server, cx),
            });
        }
        list.extend(
            form.filter(|form| form.read(cx).is_new())
                .map(|form| form.into_any_element()),
        );
        list
    }

    fn mcp_server_row(
        &self,
        index: usize,
        server: &McpServerRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(2.0))
            .child(self.mcp_server_line(index, server, cx));
        if server.on {
            let trust = {
                let this = cx.entity().downgrade();
                let id = server.id.clone();
                CheckBox::new(
                    ("aiMcpServerTrust", index),
                    tr_cx(cx, "options-trust-what-it-says-about"),
                )
                .checked(server.trusted)
                .on_toggle(move |trusted, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.mcp_servers.set_trusted(&id, trusted);
                        this.change_mcp_servers(cx);
                    });
                })
            };
            column = column.child(indented(TRUST_INSET, cx).child(trust));
            for tool in &server.tools {
                column = column.child(self.mcp_tool(server, tool, cx));
            }
        }
        column.into_any_element()
    }

    fn mcp_server_line(&self, index: usize, server: &McpServerRow, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let from_plugin = !server.plugin.is_empty();
        let place = if from_plugin {
            tr_cx(cx, "options-from-a-plugin-in-its")
        } else if server.transport == "http" {
            SharedString::from(server.url.clone())
        } else {
            SharedString::from(server.command.clone())
        };
        let mono = (!from_plugin).then(|| UiFont::mono_family(cx));
        let about = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(server.name.clone())),
            )
            .child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .text_color(rgba(c.muted))
                    .when_some(mono, |place, mono| place.font_family(mono))
                    .child(place),
            );
        let tone = tone(server);
        let line = row(cx).child(about).when(server.on, |line| {
            line.child(status_dot(tone, cx)).child(
                div()
                    .max_w(px(STATUS_WIDTH))
                    .truncate()
                    .text_color(rgba(if tone == Tone::Bad { c.danger } else { c.muted }))
                    .child(status_text(server, cx)),
            )
        });
        if from_plugin {
            return line.child(self.plugin_server_switch(index, server, cx));
        }
        let edited = server.clone();
        let edit = ToolButton::new(
            ("aiMcpServerEdit", index),
            "edit",
            tr_cx(cx, "options-edit-62ea6522"),
        )
        .disabled(self.mcp_server_form.is_some())
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_mcp_server_form(Some(edited.clone()), window, cx);
        }));
        let deleted = server.clone();
        let delete = ToolButton::new(
            ("aiMcpServerDelete", index),
            "delete",
            tr_cx(cx, "options-delete"),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.ask_delete_mcp_server(&deleted, cx)));
        line.child(edit).child(delete)
    }

    fn plugin_server_switch(
        &self,
        index: usize,
        server: &McpServerRow,
        cx: &mut Context<Self>,
    ) -> CheckBox {
        let this = cx.entity().downgrade();
        let id = server.id.clone();
        let text = tr_cx(
            cx,
            if server.on {
                "options-on"
            } else {
                "options-off"
            },
        );
        CheckBox::switch(("aiMcpServerOn", index), text)
            .aria_label(server.name.clone())
            .checked(server.on)
            .on_toggle(move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.mcp_servers.set_on(&id, on);
                    this.change_mcp_servers(cx);
                });
            })
    }

    fn mcp_tool(&self, server: &McpServerRow, tool: &McpToolRow, cx: &mut Context<Self>) -> Div {
        let place = indented(TOOL_INSET, cx);
        if tool.read_only || tool.always_asks {
            let text = if tool.read_only {
                "options-only-reads-never-asks"
            } else {
                "options-asks-every-time"
            };
            return place
                .text_color(rgba(ControlColours::active(cx).muted))
                .child(tr_arg(cx, text, &tool.name));
        }
        let this = cx.entity().downgrade();
        let (id, name) = (server.id.clone(), tool.name.clone());
        place.child(
            CheckBox::new(
                format!("aiMcpTool_{}_{}", server.id, tool.name),
                tr_arg(cx, "options-run-without-asking", &tool.name),
            )
            .checked(server.approved.contains(&tool.name))
            .on_toggle(move |approved, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.mcp_servers.set_approved(&id, &name, approved);
                    this.change_mcp_servers(cx);
                });
            }),
        )
    }
}
