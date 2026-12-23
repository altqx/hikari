use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, ComboBox, ControlColours, FieldError, rgba};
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
const LOOPBACK: &str = "http://127.0.0.1/callback";
const KINDS: [HostKind; 3] = [HostKind::GitHub, HostKind::GitLab, HostKind::Forgejo];

enum Found {
    NotAsked,
    Asking,
    Site(HostProbeResult),
    /// Nothing answered as a known kind of site, so the user says what it is.
    Nothing,
    /// The user changes what is saved.
    Edited,
    Failed(SharedString),
}

struct ConnectBody {
    accounts: Entity<Accounts>,
    address: Entity<InputState>,
    api_url: Entity<InputState>,
    client_id: Entity<InputState>,
    kind: usize,
    found: Found,
    asking: Task<()>,
}

/// Changes the kind, the API address or the app of a saved site.
pub(super) fn edit_host(instance: &HostInstance, window: &mut Window, cx: &mut App) {
    let Some(accounts) = accounts(cx) else {
        return;
    };
    let body = cx.new(|cx| {
        let mut body = ConnectBody::new(accounts.clone(), instance.host.clone(), window, cx);
        body.edit(instance, window, cx);
        body
    });
    let first = body.read(cx).api_url.read(cx).focus_handle(cx);
    let (state, shown, host) = (body.clone(), body.clone(), instance.host.clone());
    let spec = DialogSpec::new(DIALOG, "source-control-edit-host-title")
        .body(body)
        .buttons(vec![
            button(
                GO,
                "source-control-edit-host-save",
                DialogButtonRole::Primary,
            ),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| only_with_a_site(&state, id, cx))
        .default_button(GO)
        .initial_focus(first)
        .on_close(move |pressed, cx| {
            let instance = shown.read(cx).instance(cx);
            if let Some(instance) = instance.filter(|_| pressed == Some(GO)) {
                accounts.update(cx, |it, cx| it.save(&instance, Some(&host), cx));
            }
        });
    show_dialog(window, cx, spec);
}

fn only_with_a_site(body: &Entity<ConnectBody>, id: &str, cx: &App) -> Option<DialogButtonLook> {
    (id == GO).then(|| DialogButtonLook {
        label: None,
        enabled: body.read(cx).instance(cx).is_some(),
    })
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
        .button_state(move |id, cx| only_with_a_site(&state, id, cx))
        .default_button(GO)
        .initial_focus(first)
        .on_close(move |pressed, cx| {
            let instance = shown.read(cx).instance(cx);
            let Some(instance) = instance.filter(|_| pressed == Some(GO)) else {
                return;
            };
            accounts.update(cx, |it, cx| it.save(&instance, None, cx));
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
        let client_id = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe(&address, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.asking = Task::ready(());
                this.show(Found::NotAsked, cx);
            }
            InputEvent::PressEnter { .. } => this.look_up(cx),
            _ => {}
        })
        .detach();
        for field in [&api_url, &client_id] {
            cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                    cx.refresh_windows();
                }
            })
            .detach();
        }
        Self {
            accounts,
            address,
            api_url,
            client_id,
            kind: 1,
            found: Found::NotAsked,
            asking: Task::ready(()),
        }
    }

    fn edit(&mut self, instance: &HostInstance, window: &mut Window, cx: &mut Context<Self>) {
        let kind = KINDS.iter().position(|kind| *kind == instance.kind);
        self.kind = kind.unwrap_or(self.kind);
        let client_id = instance.client_id.clone().unwrap_or_default();
        for (field, text) in [
            (&self.api_url, instance.api_url.clone()),
            (&self.client_id, client_id),
        ] {
            field.update(cx, |field, cx| field.set_value(text, window, cx));
        }
        self.found = Found::Edited;
    }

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
            Ok(Some(site)) => Found::Site(site),
        };
        self.show(found, cx);
    }

    fn is_built_in(&self, host: &str, cx: &App) -> bool {
        let site = self.accounts.read(cx).site(host);
        site.is_some_and(|site| site.is_built_in())
    }

    fn instance(&self, cx: &App) -> Option<HostInstance> {
        let client_id = self.client_id.read(cx).value();
        let at = |api_url: &str| HostInstance::at(self.found_kind()?, api_url, Some(&client_id));
        let instance = match &self.found {
            Found::Site(site) => at(&site.api_url),
            _ => at(&self.api_url.read(cx).value()),
        };
        instance.filter(|it| !self.is_built_in(&it.host, cx))
    }

    fn found_kind(&self) -> Option<HostKind> {
        match &self.found {
            Found::Site(site) => Some(site.kind),
            Found::Nothing | Found::Edited => Some(KINDS[self.kind]),
            Found::NotAsked | Found::Asking | Found::Failed(_) => None,
        }
    }

    fn app_fields(&self, cx: &App) -> Option<gpui::Div> {
        let help = match self.found_kind()? {
            HostKind::GitHub => "source-control-client-id-help-github",
            HostKind::GitLab => "source-control-client-id-help-gitlab",
            HostKind::Forgejo => "source-control-client-id-help-forgejo",
        };
        let muted = ControlColours::active(cx).muted;
        let field = labelled(
            "host-client-id",
            tr(cx, "source-control-host-client-id"),
            &self.client_id,
            cx,
        );
        let help = div()
            .text_color(rgba(muted))
            .child(tr_name(cx, help, LOOPBACK));
        Some(field.child(help))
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
            .children(
                matches!(self.found, Found::Nothing)
                    .then(|| tr(cx, "source-control-host-not-recognised")),
            )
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
            Found::Site(site) => {
                let version = site.version.as_deref().unwrap_or_default();
                let what = format!("{} {version}", kind_name(site.kind));
                div().child(format!("{} · {}", what.trim(), site.host))
            }
            Found::Nothing | Found::Edited => self.by_hand(cx),
            Found::Failed(why) => div().child(FieldError::new("host-problem", why.clone())),
        };
        let is_edited = matches!(self.found, Found::Edited);
        let asked = div()
            .flex()
            .flex_row_for(direction(cx))
            .items_end()
            .gap(px(GAP))
            .child(address.flex_1().min_w_0())
            .child(look_up);
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .w(px(WIDTH))
            .children((!is_edited).then_some(asked))
            .child(result)
            .children(self.app_fields(cx))
    }
}
