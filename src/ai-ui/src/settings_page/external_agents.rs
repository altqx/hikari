use std::time::Duration;

use gpui::{
    AnyElement, App, AsyncApp, ClipboardItem, Context, Div, Entity, FontWeight, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::InputState;
use hikari_ai::cli::agent_shim_manager;
use hikari_ai::settings_controller::AgentRow;
use hikari_shell::controls::{Button, ControlColours, rgba};
use hikari_theme::UiFont;

use super::AiSettingsPageView;
use super::custom_agents::AgentEditor;
use super::parts::{BOX_RADIUS, Tone, row, section, tr_arg, tr_args};
use crate::tr_cx;

const CLOCK: Duration = Duration::from_secs(1);
const BADGE_TEXT: f32 = 11.0;
const PROGRAMS: [(&str, &str); 4] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("opencode", "OpenCode"),
    ("agy", "Antigravity"),
];

/// What the External agents section keeps besides the agents themselves.
#[derive(Default)]
pub(super) struct ExternalAgents {
    pub(super) codex_in_browser: bool,
    pub(super) google_code: Option<(Entity<InputState>, Subscription)>,
    pub(super) editor: Option<AgentEditor>,
    watch: Option<Task<()>>,
    window_closed: Option<Subscription>,
}

pub(super) fn boxed(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(6.0))
        .p(px(9.0))
        .border_1()
        .border_color(rgba(ControlColours::active(cx).line))
        .rounded(px(BOX_RADIUS))
}

pub(super) fn copy_button(id: &'static str, text: String, cx: &App) -> Button {
    Button::new(id, tr_cx(cx, "options-copy"))
        .icon("edit-copy")
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
}

pub(super) fn refusal_text(refused: &str, cx: &App) -> Option<SharedString> {
    let id = match refused {
        "sandbox" => "options-not-offered-this-system-can",
        "project" => "options-not-offered-its-command-is",
        "channel" => "options-not-offered-hikarisub-can-t",
        _ => return None,
    };
    Some(tr_cx(cx, id))
}

fn method_name(agent: &AgentRow, cx: &App) -> SharedString {
    match agent.method.as_str() {
        "native" if agent.id == "claude" => tr_cx(cx, "options-claude-s-installer"),
        "native" => tr_cx(cx, "options-codex-s-installer"),
        "npm" => "npm".into(),
        "pnpm" => "pnpm".into(),
        "bun" => "Bun".into(),
        "yarn" => "Yarn".into(),
        "volta" => "Volta".into(),
        "homebrew" => "Homebrew".into(),
        "winget" => "WinGet".into(),
        "chocolatey" => "Chocolatey".into(),
        "mise" => "mise".into(),
        _ => SharedString::default(),
    }
}

fn missing_text(shim: &str, cx: &App) -> SharedString {
    if shim.is_empty() {
        tr_cx(cx, "options-not-found-on-path")
    } else if agent_shim_manager(shim) == "asdf" {
        tr_arg(cx, "options-found-an-asdf-shim-that", shim)
    } else {
        tr_arg(cx, "options-found-a-mise-shim-that", shim)
    }
}

fn how_installed(agent: &AgentRow, method: &str, cx: &App) -> SharedString {
    if agent.can_update {
        tr_arg(cx, "options-installed-with-80e776eb", method)
    } else if !agent.command.is_empty() {
        tr_arg(cx, "options-installed-with-so-hikarisub-won", method)
    } else if !method.is_empty() {
        tr_arg(cx, "options-installed-with-update-it-as", method)
    } else {
        tr_cx(cx, "options-installed-in-an-unknown-way-f2378454")
    }
}

fn acp_line(agent: &AgentRow, cx: &App) -> SharedString {
    if agent.badge == "unsupported" {
        let versions = [agent.version.as_str(), &agent.minimum];
        tr_args(cx, "options-is-older-than-the-oldest-031309b8", &versions)
    } else if agent.version.is_empty() {
        tr_cx(cx, "options-found-on-path")
    } else {
        agent.version.clone().into()
    }
}

fn agent_line(agent: &AgentRow, name: &str, cx: &App) -> SharedString {
    let version = agent.version.as_str();
    if !agent.found {
        return missing_text(&agent.missing, cx);
    }
    if agent.acp {
        return acp_line(agent, cx);
    }
    if agent.updating {
        return tr_arg(cx, "options-running-new-sessions-use-the", &agent.command);
    }
    if agent.outcome == "unchanged" {
        let args = [version, &agent.command];
        return tr_args(cx, "options-still-after-run-it-in", &args);
    }
    if agent.update_failed() {
        return tr_arg(cx, "options-didn-t-finish-run-it", &agent.command);
    }
    if version.is_empty() {
        return tr_cx(cx, "options-found-on-path");
    }
    if agent.session && agent.can_update && agent.needs_update() {
        return tr_arg(cx, "options-a-session-is-running-in", name);
    }
    let method = method_name(agent, cx);
    let and_how = |fault: SharedString| {
        SharedString::from(format!("{fault} {}", how_installed(agent, &method, cx)))
    };
    let latest = agent.latest.as_str();
    match agent.badge.as_str() {
        "broken" => and_how(tr_arg(cx, "options-has-a-fault-that-breaks", version)),
        "unsupported" => {
            let versions = [version, &agent.minimum];
            and_how(tr_args(
                cx,
                "options-is-older-than-the-oldest-69488482",
                &versions,
            ))
        }
        "update" if agent.can_update => tr_args(
            cx,
            "options-is-out-installed-with",
            &[version, latest, &method],
        ),
        "update" => and_how(tr_args(cx, "options-is-out", &[version, latest])),
        _ if method.is_empty() => {
            tr_arg(cx, "options-installed-in-an-unknown-way-b2cf8136", version)
        }
        _ => tr_args(cx, "options-installed-with-1fe19b77", &[version, &method]),
    }
}

fn agent_badge(agent: &AgentRow, cx: &App) -> Option<AnyElement> {
    let (tone, text) = if agent.updating {
        (Tone::Muted, "options-updating")
    } else if agent.update_failed() {
        (Tone::Bad, "options-update-didn-t-take")
    } else {
        match agent.badge.as_str() {
            "update" => (Tone::Warn, "options-update-available"),
            "current" => (Tone::Ok, "options-up-to-date"),
            "unsupported" => (Tone::Warn, "options-unsupported-version"),
            "broken" => (Tone::Bad, "options-known-broken-version"),
            _ => return None,
        }
    };
    let colour = tone.colour(cx);
    let badge = div()
        .flex_shrink_0()
        .px(px(7.0))
        .border_1()
        .border_color(colour)
        .rounded_full()
        .text_color(colour)
        .text_size(px(BADGE_TEXT))
        .child(tr_cx(cx, text));
    Some(badge.into_any_element())
}

impl AiSettingsPageView {
    /// Looks for the agents once AI is on, and keeps the section's clock running while it is.
    pub(super) fn sync_external_agents(&mut self, cx: &mut Context<Self>) {
        if !self.ai_on() {
            self.external = ExternalAgents::default();
            return;
        }
        if self.external.watch.is_some() {
            return;
        }
        self.controller.check_agents_in_background();
        self.external.watch = Some(cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                loop {
                    cx.background_executor().timer(CLOCK).await;
                    let ticked = this.update(cx, |this, cx| {
                        this.controller.refresh_agent_sessions();
                        if this.controller.codex().state == "code" {
                            cx.notify();
                        }
                    });
                    if ticked.is_err() {
                        break;
                    }
                }
            },
        ));
    }

    /// Ends a running sign-in when Settings closes.
    pub(super) fn end_agent_sign_ins(&mut self) {
        if !self.controller.codex().state.is_empty() {
            self.controller.cancel_sign_in();
        }
        if !self.controller.antigravity().state.is_empty() {
            self.controller.cancel_antigravity_sign_in();
        }
    }

    pub(super) fn end_sign_in_with(&mut self, window: &Window, cx: &mut Context<Self>) {
        let own_window = window.window_handle().window_id();
        let this = cx.entity().downgrade();
        self.external.window_closed = Some(cx.on_window_closed(move |cx, closed| {
            if closed == own_window {
                let _ = this.update(cx, |this, _| this.end_agent_sign_ins());
            }
        }));
    }

    pub(super) fn external_agents_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let agents = self.agents();
        let mut rows = div();
        for (id, name) in PROGRAMS {
            let agent = agents.iter().find(|agent| agent.id == id).cloned();
            let agent = agent.unwrap_or_default();
            let program = boxed(cx).child(self.agent_program(id, name, &agent, cx));
            rows = rows.child(match id {
                "codex" => program.children(self.codex_rows(window, cx)),
                "agy" => program.children(self.google_rows(&agent, window, cx)),
                _ => program,
            });
        }
        let own = self.custom_agent_rows(cx);
        section(
            tr_cx(cx, "options-external-agents"),
            true,
            None,
            rows.child(own),
            cx,
        )
    }

    fn agent_program(
        &self,
        id: &'static str,
        name: &'static str,
        agent: &AgentRow,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = ControlColours::active(cx);
        let mono = UiFont::mono_family(cx);
        let failed = agent.update_failed();
        let line = |text: SharedString| div().w_full().text_color(rgba(c.muted)).child(text);
        let title = row(cx)
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::BOLD)
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .font_family(mono.clone())
                    .text_color(rgba(c.muted))
                    .child(SharedString::from(agent.path.clone())),
            )
            .children(agent_badge(agent, cx));
        let refused = refusal_text(agent.refused, cx);
        let low_rights = (agent.low_rights && refused.is_none())
            .then(|| line(tr_cx(cx, "options-on-windows-this-agent-runs")));
        let last_line = (failed && !agent.last_line.is_empty()).then(|| {
            line(agent.last_line.clone().into())
                .truncate()
                .font_family(mono.clone())
        });
        let runs_command = !agent.updating
            && !agent.command.is_empty()
            && (failed || (!agent.can_update && agent.needs_update()));
        let command = runs_command.then(|| {
            row(cx)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono)
                        .child(SharedString::from(agent.command.clone())),
                )
                .child(copy_button("aiAgentCopyCommand", agent.command.clone(), cx))
        });
        let update = if agent.updating {
            let cancel = Button::new(format!("aiAgentCancel_{id}"), tr_cx(cx, "options-cancel"))
                .on_click(cx.listener(move |this, _, _, _| {
                    this.controller.cancel_agent_update(id);
                }));
            Some(cancel)
        } else if agent.can_update && !failed && agent.needs_update() {
            let update = Button::new(
                format!("aiAgentUpdate_{id}"),
                tr_cx(cx, "options-update-now"),
            )
            .disabled(agent.session)
            .on_click(cx.listener(move |this, _, _, _| {
                this.controller.update_agent_in_background(id);
            }));
            Some(update)
        } else {
            None
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .child(title)
            .children(refused.map(|text| div().text_color(rgba(c.warning)).child(text)))
            .children(low_rights)
            .child(line(agent_line(agent, name, cx)))
            .children(last_line)
            .children(command)
            .when_some(update, |rows, update| {
                rows.child(row(cx).child(div().flex_1()).child(update))
            })
    }
}
