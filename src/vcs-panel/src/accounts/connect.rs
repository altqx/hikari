use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, ComboBox, FieldError};
use hikari_shell::{
    DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, LocaleDirectionExt as _,
    show_dialog,
};
use hikari_vcs::VcsFailure;
use hikari_vcs::hosts::accounts::{HostProbeResult, probe_unknown_host};
use hikari_vcs::hosts::{HostInstance, HostKind};

use super::{Accounts, accounts, kind_name, sign_in_to};
use crate::source_control::{GO, button, direction, labelled, tr, tr_name};

const DIALOG: &str = "connectHost";
const WIDTH: f32 = 360.0;
const GAP: f32 = 8.0;
const KINDS: [HostKind; 3] = [HostKind::GitHub, HostKind::GitLab, HostKind::Forgejo];

enum Found {
    NotAsked,
    Asking,
    Site(HostInstance, Option<String>),
    /// Nothing answered as a known kind of site, so the user says what it is.
    Nothing,
    Failed(SharedString),
}

struct ConnectBody {
    accounts: Entity<Accounts>,
    address: Entity<InputState>,
    api_url: Entity<InputState>,
    kind: usize,
    found: Found,
    asking: Task<()>,
}

/// Finds out what kind of site `host` is, adds it to the user's settings, and signs in there.
pub fn connect_host(host: Option<&str>, window: &mut Window, cx: &mut App) {
    let Some(accounts) = accounts(cx) else {
        return;
    };
    let host = host.unwrap_or_default().to_owned();
    let is_known = !host.is_empty();
    let body = cx.new(|cx| ConnectBody::new(accounts.clone(), host, window, cx));
    let first = body.read(cx).address.read(cx).focus_handle(cx);
    if is_known {
        body.update(cx, |body, cx| body.look_up(cx));
    }
    let (state, shown) = (body.clone(), body.clone());
    let within = window.window_handle();
    let spec = DialogSpec::new(DIALOG, "source-control-connect-title")
        .body(body)
        .buttons(vec![
            button(GO, "source-control-connect", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).instance(cx).is_some(),
            })
        })
        .default_button(GO)
        .initial_focus(first)
        .on_close(move |pressed, cx| {
            let instance = shown.read(cx).instance(cx);
            let Some(instance) = instance.filter(|_| pressed == Some(GO)) else {
                return;
            };
            accounts.update(cx, |it, cx| it.save(&instance, cx));
            cx.defer(move |cx| {
                let _ = within.update(cx, |_, window, cx| {
                    sign_in_to(instance, window, cx, |_, _| {});
                });
            });
        });
    show_dialog(window, cx, spec);
}

impl ConnectBody {
    fn new(
        accounts: Entity<Accounts>,
        host: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).default_value(host));
        let api_url = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe(&address, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.asking = Task::ready(());
                this.show(Found::NotAsked, cx);
            }
            InputEvent::PressEnter { .. } => this.look_up(cx),
            _ => {}
        })
        .detach();
        cx.subscribe(&api_url, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
                cx.refresh_windows();
            }
        })
        .detach();
        Self {
            accounts,
            address,
            api_url,
            kind: 1,
            found: Found::NotAsked,
            asking: Task::ready(()),
        }
    }

    /// The dialog's own buttons look at `found` too.
    fn show(&mut self, found: Found, cx: &mut Context<Self>) {
        self.found = found;
        cx.notify();
        cx.refresh_windows();
    }

    fn look_up(&mut self, cx: &mut Context<Self>) {
        let address = self.address.read(cx).value().trim().to_owned();
        if address.is_empty() || matches!(self.found, Found::Asking) {
            return;
        }
        let address = if address.contains("://") {
            address
        } else {
            format!("https://{address}")
        };
        let hosts = self.accounts.read(cx).hosts().clone();
        let asked =
            cx.background_spawn(async move { probe_unknown_host(hosts.transport(), &address) });
        self.asking = cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| this.take(answer, cx));
        });
        self.show(Found::Asking, cx);
    }

    fn take(
        &mut self,
        answer: Result<Option<HostProbeResult>, VcsFailure>,
        cx: &mut Context<Self>,
    ) {
        let found = match answer {
            Err(failure) => Found::Failed(failure.message.into()),
            Ok(None) => Found::Nothing,
            Ok(Some(site)) if self.is_built_in(&site.host, cx) => {
                Found::Failed(tr_name(cx, "source-control-host-is-known", &site.host))
            }
            Ok(Some(site)) => {
                let instance = HostInstance {
                    host: site.host,
                    kind: site.kind,
                    api_url: site.api_url,
                    client_id: None,
                };
                Found::Site(instance, site.version)
            }
        };
        self.show(found, cx);
    }

    fn is_built_in(&self, host: &str, cx: &App) -> bool {
        let site = self.accounts.read(cx).site(host);
        site.is_some_and(|site| site.is_built_in())
    }

    /// The site to add, once it is known what it is.
    fn instance(&self, cx: &App) -> Option<HostInstance> {
        match &self.found {
            Found::Site(instance, _) => Some(instance.clone()),
            Found::Nothing => {
                let kind = match KINDS[self.kind] {
                    HostKind::GitHub => "github",
                    HostKind::GitLab => "gitlab",
                    HostKind::Forgejo => "forgejo",
                };
                let api_url = self.api_url.read(cx).value();
                let typed = HostInstance::read_saved(&format!("{kind} {}", api_url.trim()))?;
                (!self.is_built_in(&typed.host, cx)).then_some(typed)
            }
            _ => None,
        }
    }

    fn by_hand(&self, cx: &mut Context<Self>) -> gpui::Div {
        let names = KINDS
            .map(|kind| SharedString::from(kind_name(kind)))
            .to_vec();
        let view = cx.weak_entity();
        let kind = ComboBox::new("host-kind", names, Some(self.kind))
            .aria_label(tr(cx, "source-control-host-kind"))
            .on_select(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.kind = index;
                    cx.notify();
                    cx.refresh_windows();
                });
            });
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(tr(cx, "source-control-host-not-recognised"))
            .child(kind)
            .child(labelled(
                "host-api-url",
                tr(cx, "source-control-host-api-url"),
                &self.api_url,
                cx,
            ))
    }
}

impl Render for ConnectBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_asking = matches!(self.found, Found::Asking);
        let look_up = Button::new("look-up-host", tr(cx, "source-control-look-up"))
            .disabled(is_asking || self.address.read(cx).value().trim().is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.look_up(cx)));
        let address = labelled(
            "host-address",
            tr(cx, "source-control-host-address"),
            &self.address,
            cx,
        );
        let result = match &self.found {
            Found::NotAsked => div(),
            Found::Asking => div().child(tr(cx, "source-control-looking-up")),
            Found::Site(instance, version) => {
                let version = version.as_deref().unwrap_or_default();
                let kind = kind_name(instance.kind);
                let what = format!("{kind} {version}");
                div().child(format!("{} · {}", what.trim(), instance.host))
            }
            Found::Nothing => self.by_hand(cx),
            Found::Failed(why) => div().child(FieldError::new("host-problem", why.clone())),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .w(px(WIDTH))
            .child(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_end()
                    .gap(px(GAP))
                    .child(address.flex_1().min_w_0())
                    .child(look_up),
            )
            .child(result)
    }
}
