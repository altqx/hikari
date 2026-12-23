use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, ParentElement as _, Pixels, SharedString,
    Styled as _, Task, Window, div, px,
};
use hikari_ai::features::AiMcpSetup;
use hikari_settings::{SettingValue, ids as setting_ids};
use hikari_shell::controls::{Button, CheckBox, ControlColours, rgba};
use hikari_shell::{ContextMenuSpec, LiteralMenuItem, MenuItem, show_context_menu};

use super::AiSettingsPageView;
use super::parts::{
    NOTE_INSET, check_note, download_notice, failure_text, indented, megabytes, muted_text, row,
    section, tr_arg, tracked,
};
use crate::tr_cx;

const INNER_NOTE_INSET: f32 = 48.0;
const BUTTONS_INSET: f32 = 22.0;
const COPIED_SHOWN: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Setup {
    ClaudeCode,
    Codex,
    Json,
}

impl Setup {
    const ALL: [(Self, &'static str, &'static str); 3] = [
        (
            Self::ClaudeCode,
            "claudeCode",
            "options-claude-code-command",
        ),
        (Self::Codex, "codex", "options-codex-config-toml"),
        (Self::Json, "json", "options-json-with-the-address-and"),
    ];

    fn text(self, setup: AiMcpSetup) -> String {
        match self {
            Self::ClaudeCode => setup.claude_code,
            Self::Codex => setup.codex,
            Self::Json => setup.json,
        }
    }

    fn copied(self) -> &'static str {
        match self {
            Self::ClaudeCode => "options-copied-run-it-in-a",
            Self::Codex | Self::Json => "options-copied-paste-it-into-the",
        }
    }
}

/// What the page shows about HikariSub's own MCP server besides its settings.
#[derive(Default)]
pub(super) struct OwnMcp {
    offering: bool,
    installing: Option<Task<()>>,
    stayed_off: Option<SharedString>,
    told: Option<(&'static str, Task<()>)>,
    copy_button: Rc<Cell<Bounds<Pixels>>>,
}

impl AiSettingsPageView {
    fn ask_own_mcp_on(&mut self, on: bool, cx: &mut Context<Self>) {
        self.own_mcp.stayed_off = None;
        if on && self.controller.component_needed() {
            self.own_mcp.offering = true;
            self.features.request_describe();
            cx.notify();
        } else {
            self.put(setting_ids::AI_MCP_SERVER, on, cx);
        }
    }

    /// Turns the server on once the component it waited for is there.
    pub(super) fn sync_own_mcp(&mut self, cx: &mut Context<Self>) {
        if !self.ai_on() {
            self.end_mcp_offer();
        } else if self.own_mcp.offering
            && self.own_mcp.installing.is_none()
            && !self.controller.component_needed()
        {
            self.own_mcp.offering = false;
            self.put(setting_ids::AI_MCP_SERVER, true, cx);
        }
    }

    pub(super) fn end_mcp_offer(&mut self) {
        self.own_mcp.offering = false;
        if self.own_mcp.installing.take().is_some() {
            self.features.cancel_component();
        }
    }

    fn install_for_mcp(&mut self, cx: &mut Context<Self>) {
        let controller = self.controller.clone();
        let install = cx
            .background_executor()
            .spawn(async move { controller.install_component() });
        self.own_mcp.installing = Some(cx.spawn(async move |this, cx| {
            let result = install.await;
            let _ = this.update(cx, |this, cx| {
                this.own_mcp.installing = None;
                this.own_mcp.offering = false;
                match result {
                    Ok(()) => this.put(setting_ids::AI_MCP_SERVER, true, cx),
                    Err(error) => {
                        this.own_mcp.stayed_off = Some(failure_text(&error, 0, "", cx));
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    fn decline_component_for_mcp(&mut self, cx: &mut Context<Self>) {
        self.end_mcp_offer();
        self.own_mcp.stayed_off = Some(tr_cx(cx, "options-it-needs-the-ai-component"));
        cx.notify();
    }

    fn tell_mcp(&mut self, text: &'static str, cx: &mut Context<Self>) {
        let hide = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                this.own_mcp.told = None;
                cx.notify();
            });
        });
        self.own_mcp.told = Some((text, hide));
        cx.notify();
    }

    fn copy_setup(&mut self, kind: &str, cx: &mut Context<Self>) {
        let wanted = Setup::ALL.iter().find(|(_, id, _)| *id == kind);
        let (Some((setup, ..)), Some(mcp)) = (wanted, &self.mcp) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(setup.text(mcp.setup())));
        self.tell_mcp(setup.copied(), cx);
    }

    fn open_copy_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_json = self
            .mcp
            .as_ref()
            .is_some_and(|m| !m.setup().json.is_empty());
        let items = Setup::ALL
            .into_iter()
            .map(|(setup, id, label)| {
                let item = LiteralMenuItem::new(id, tr_cx(cx, label)).icon("edit-copy");
                let item = if setup == Setup::Json {
                    item.enabled(has_json)
                        .help(tr_cx(cx, "options-holds-your-token-keep-it"))
                } else {
                    item.enabled(true)
                };
                MenuItem::Literal(Box::new(item))
            })
            .collect();
        let bounds = self.own_mcp.copy_button.get();
        let this = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(bounds.origin, items)
            .below(bounds)
            .on_activate(move |kind, _, _, cx| {
                this.update(cx, |this, cx| this.copy_setup(kind, cx))
                    .is_ok()
            });
        show_context_menu(window, cx, spec);
    }

    pub(super) fn mcp_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let on = self.stored(setting_ids::AI_MCP_SERVER, cx) == SettingValue::Bool(true);
        let this = cx.entity().downgrade();
        let mut rows = div()
            .child(
                CheckBox::new(
                    "setting_ai.mcp.server",
                    tr_cx(cx, "options-let-agents-outside-hikarisub-edit"),
                )
                .inset(1.0, 9.0)
                .wrap()
                .checked(on)
                .on_toggle(move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| this.ask_own_mcp_on(on, cx));
                }),
            )
            .child(check_note(
                tr_cx(cx, "options-claude-code-codex-and-other"),
                cx,
            ));
        if self.own_mcp.offering {
            rows = rows.child(self.mcp_download(window, cx));
        } else if !on && let Some(why) = &self.own_mcp.stayed_off {
            rows = rows.child(
                check_note(tr_arg(cx, "options-mcp-stays-off", why), cx)
                    .text_color(rgba(ControlColours::active(cx).danger)),
            );
        }
        if on {
            rows = self.own_mcp_rows(rows, cx);
        }
        rows = rows
            .child(self.mcp_servers_header(cx))
            .children(self.mcp_server_list(cx))
            .child(check_note(
                tr_cx(cx, "options-servers-run-as-you-outside"),
                cx,
            ));
        section(tr_cx(cx, "options-mcp"), true, None, rows, cx)
    }

    fn mcp_download(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let download = self.controller.download();
        let title = if download.size > 0 {
            tr_arg(
                cx,
                "options-mcp-needs-the-ai-component-0339b2b6",
                &megabytes(download.size).to_string(),
            )
        } else {
            tr_cx(cx, "options-mcp-needs-the-ai-component-a63e74df")
        };
        let start = Button::new("aiMcpDownloadStart", tr_cx(cx, "options-download"))
            .primary()
            .disabled(download.active || self.own_mcp.installing.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.install_for_mcp(cx)));
        let cancel = Button::new("aiMcpDownloadCancel", tr_cx(cx, "options-cancel"))
            .on_click(cx.listener(|this, _, _, cx| this.decline_component_for_mcp(cx)));
        let text = tr_cx(cx, "options-it-runs-only-while-an");
        download_notice(&download, title, text, vec![start, cancel], window, cx)
    }

    fn own_mcp_rows(&self, rows: Div, cx: &mut Context<Self>) -> Div {
        let setup = self.mcp.as_ref().map(|mcp| mcp.setup());
        let port = setup.as_ref().map_or(0, |setup| setup.port);
        let has_json = setup.is_some_and(|setup| !setup.json.is_empty());
        let http_label = match port {
            0 => tr_cx(cx, "options-also-listen-on-http-127-a88a4a78"),
            port => tr_arg(
                cx,
                "options-also-listen-on-http-127-33704542",
                &port.to_string(),
            ),
        };
        let http = self.named_setting_check(setting_ids::AI_MCP_HTTP, http_label, cx);
        let skills = self.setting_check(
            setting_ids::AI_MCP_SKILLS,
            "options-let-them-read-your-skills",
            cx,
        );
        let inner_note =
            |id: &str, cx: &App| muted_text(INNER_NOTE_INSET, tr_cx(cx, id), cx).mt(px(-5.0));
        let rows = rows
            .child(indented(NOTE_INSET, cx).child(http))
            .child(inner_note("options-for-agents-that-connect-over", cx))
            .child(indented(NOTE_INSET, cx).child(skills))
            .child(inner_note("options-yours-this-project-s-and", cx))
            .child(indented(BUTTONS_INSET, cx).child(self.setup_buttons(cx)))
            .child(check_note(tr_cx(cx, "options-reset-token-makes-a-new"), cx));
        if has_json {
            return rows;
        }
        let http_on = self.stored(setting_ids::AI_MCP_HTTP, cx) == SettingValue::Bool(true);
        let why = if http_on {
            "options-the-json-setup-needs-the-f8e5ba8f"
        } else {
            "options-the-json-setup-is-for"
        };
        rows.child(check_note(tr_cx(cx, why), cx))
    }

    fn setup_buttons(&self, cx: &mut Context<Self>) -> Div {
        let copy = Button::new("aiMcpCopySetup", tr_cx(cx, "options-copy-setup"))
            .icon("edit-copy")
            .on_click(cx.listener(|this, _, window, cx| this.open_copy_menu(window, cx)));
        let reset = Button::new("aiMcpResetToken", tr_cx(cx, "options-reset-token"))
            .icon("refresh")
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(mcp) = &this.mcp {
                    mcp.reset_token();
                    this.tell_mcp("options-new-token-saved", cx);
                }
            }));
        let told = self.own_mcp.told.as_ref().map(|(text, _)| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgba(ControlColours::active(cx).muted))
                .child(tr_cx(cx, text))
        });
        row(cx)
            .child(tracked(&self.own_mcp.copy_button, copy))
            .child(reset)
            .children(told)
    }
}
