use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, Div, Entity, EventEmitter, Focusable as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, CheckBox, ComboBox, ControlColours, FieldError, rgba};
use hikari_shell::{DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, LogSeverity};
use hikari_vcs::hosts::repositories::{NewRepository, Owner};
use hikari_vcs::hosts::{HostInstance, parse_remote_url};
use hikari_vcs::{VcsFailure, without_credentials};

use super::actions::Actions;
use super::clone::signed_in_sites;
use super::flow::{Action, Flow, Stop, ask, say};
use super::panel::buttons;
use super::questions::{Accepted, FIELD_WIDTH, GO, accept_on_enter, button, labelled};
use super::sync::{PUSH, push};
use super::text::{tr, tr_name};
use crate::accounts::{Accounts, accounts, sign_in_to};
use crate::pull_requests::explain;

const DIALOG: &str = "publishRepository";
const ADDRESS_DIALOG: &str = "publishAddress";
const REMOTE: &str = "origin";

const PUBLISH: Action = Action {
    doing: "source-control-publishing",
    failed: "source-control-publish-failed",
    reaches_server: false,
};

/// The repository the user wants.
#[derive(Debug, Clone)]
struct Wanted {
    instance: HostInstance,
    owner: Owner,
    name: String,
    description: String,
    is_private: bool,
}

struct PublishFields {
    accounts: Entity<Accounts>,
    sites: Vec<HostInstance>,
    site: usize,
    /// Who can own it at that site; empty until the site answered.
    owners: Vec<Owner>,
    owner: usize,
    asking: Task<()>,
    name: Entity<InputState>,
    description: Entity<InputState>,
    is_private: bool,
    problem: Option<SharedString>,
}

impl EventEmitter<Accepted> for PublishFields {}

impl PublishFields {
    fn new(
        accounts: Entity<Accounts>,
        name: String,
        last: Option<&Wanted>,
        problem: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = last.map_or(name, |last| last.name.clone());
        let about = last.map_or(String::new(), |last| last.description.clone());
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let description = cx.new(|cx| InputState::new(window, cx).default_value(about));
        for field in [&name, &description] {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.problem = None;
                    cx.notify();
                    cx.refresh_windows();
                }
                InputEvent::PressEnter { .. } if this.wanted(cx).is_some() => cx.emit(Accepted),
                _ => {}
            })
            .detach();
        }
        cx.observe(&accounts, |this, _, cx| this.take_sites(cx))
            .detach();
        accounts.update(cx, |it, cx| it.refresh(cx));
        let mut this = Self {
            accounts,
            sites: Vec::new(),
            site: 0,
            owners: Vec::new(),
            owner: 0,
            asking: Task::ready(()),
            name,
            description,
            is_private: last.is_none_or(|last| last.is_private),
            problem: None,
        };
        this.take_sites(cx);
        if let Some(last) = last {
            let site = this.sites.iter().position(|site| *site == last.instance);
            this.pick_site(site.unwrap_or(0), Some(last.owner.name.clone()), cx);
        }
        this.problem = problem;
        this
    }

    fn take_sites(&mut self, cx: &mut Context<Self>) {
        let sites = signed_in_sites(&self.accounts, cx);
        if sites == self.sites {
            return;
        }
        let picked = self.sites.get(self.site);
        let site = sites.iter().position(|site| Some(site) == picked);
        self.sites = sites;
        self.pick_site(site.unwrap_or(0), None, cx);
    }

    fn pick_site(&mut self, index: usize, owner: Option<String>, cx: &mut Context<Self>) {
        self.site = index;
        self.owners.clear();
        self.owner = 0;
        self.problem = None;
        cx.notify();
        let Some(instance) = self.sites.get(index).cloned() else {
            return;
        };
        let accounts = self.accounts.read(cx);
        let Some(user) = accounts.site(&instance.host).and_then(|site| site.user()) else {
            return;
        };
        let (user, host) = (user.to_owned(), instance.host.clone());
        let client = accounts.hosts().client(instance);
        let asking = cx.background_spawn(async move { client.list_owners(&user) });
        self.asking = cx.spawn(async move |this, cx| {
            let owners = asking.await;
            let _ = this.update(cx, |this, cx| {
                match owners {
                    Ok(owners) => {
                        let is_last = |it: &Owner| Some(&it.name) == owner.as_ref();
                        this.owner = owners.iter().position(is_last).unwrap_or(0);
                        this.owners = owners;
                    }
                    Err(failure) => this.problem = Some(explain(&failure, &host, cx)),
                }
                cx.notify();
                cx.refresh_windows();
            });
        });
    }

    fn wanted(&self, cx: &App) -> Option<Wanted> {
        let name = self.name.read(cx).value().trim().to_owned();
        let is_name = !name.is_empty() && !name.contains(['/', '\\', ' ']);
        is_name.then_some(Wanted {
            instance: self.sites.get(self.site)?.clone(),
            owner: self.owners.get(self.owner)?.clone(),
            name,
            description: self.description.read(cx).value().trim().to_owned(),
            is_private: self.is_private,
        })
    }

    fn sign_in_first(&self, cx: &mut Context<Self>) -> Div {
        let sites = self.accounts.read(cx).sites().iter().enumerate();
        let sign_ins = sites.map(|(index, site)| {
            let instance = site.instance.clone();
            let label = tr_name(cx, "source-control-sign-in-at", &instance.host);
            Button::new(("publish-sign-in", index), label).on_click(move |_, window, cx| {
                sign_in_to(instance.clone(), window, cx, |_, _| {});
            })
        });
        let sign_ins: Vec<Button> = sign_ins.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(tr(cx, "source-control-publish-sign-in-first"))
            .child(buttons(cx).children(sign_ins))
    }
}

impl Render for PublishFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div().flex().flex_col().gap(px(8.0)).w(px(FIELD_WIDTH));
        if self.sites.is_empty() {
            return body.child(self.sign_in_first(cx));
        }
        let c = ControlColours::active(cx);
        let view = cx.entity();
        let group = |label: SharedString, control: ComboBox| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().text_color(rgba(c.muted)).child(label.clone()))
                .child(control.aria_label(label))
        };
        let sites = self.sites.iter().map(|site| site.host.clone().into());
        let sites = ComboBox::new("publish-site", sites.collect(), Some(self.site)).on_select({
            let view = view.clone();
            move |index, _, cx| view.update(cx, |this, cx| this.pick_site(index, None, cx))
        });
        let owners = self.owners.iter().map(|owner| owner.name.clone().into());
        let owners = ComboBox::new("publish-owner", owners.collect(), Some(self.owner))
            .disabled(self.owners.is_empty())
            .on_select({
                let view = view.clone();
                move |index, _, cx| {
                    view.update(cx, |this, cx| {
                        this.owner = index;
                        cx.notify();
                    });
                }
            });
        let private = CheckBox::new("publish-private", tr(cx, "source-control-publish-private"))
            .checked(self.is_private)
            .on_toggle(move |is_private, _, cx| {
                view.update(cx, |this, cx| {
                    this.is_private = is_private;
                    cx.notify();
                });
            });
        let owner = self.owners.get(self.owner);
        let help = if self.is_private && owner.is_some_and(Owner::is_shared) {
            "source-control-publish-private-shared-help"
        } else if self.is_private {
            "source-control-publish-private-help"
        } else {
            "source-control-publish-public-help"
        };
        let help = div().text_color(rgba(c.muted)).child(tr(cx, help));
        let name = tr(cx, "source-control-publish-name");
        let about = tr(cx, "source-control-publish-about");
        let problem = self.problem.clone();
        body.child(group(tr(cx, "source-control-publish-site"), sites))
            .child(group(tr(cx, "source-control-publish-owner"), owners))
            .child(labelled("publish-name", name, &self.name, cx))
            .child(labelled("publish-about", about, &self.description, cx))
            .child(private)
            .child(help)
            .children(problem.map(|text| FieldError::new("publish-problem", text)))
    }
}

fn dialog(fields: &Entity<PublishFields>, window: &mut Window, cx: &mut App) -> DialogSpec {
    accept_on_enter(fields, DIALOG, window, cx);
    let state = fields.clone();
    DialogSpec::new(DIALOG, "source-control-publish-title")
        .body(fields.clone())
        .buttons(vec![
            button(GO, "source-control-publish-now", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).wanted(cx).is_some(),
            })
        })
        .default_button(GO)
        .initial_focus(fields.read(cx).name.read(cx).focus_handle(cx))
}

/// Asks for the address of a repository that the user made at the site.
struct AddressField {
    host: String,
    address: Entity<InputState>,
}

impl EventEmitter<Accepted> for AddressField {}

impl AddressField {
    fn new(host: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe(&address, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                cx.notify();
                cx.refresh_windows();
            }
            InputEvent::PressEnter { .. } if this.typed(cx).is_some() => cx.emit(Accepted),
            _ => {}
        })
        .detach();
        Self { host, address }
    }

    fn typed(&self, cx: &App) -> Option<String> {
        let address = without_credentials(self.address.read(cx).value().trim());
        parse_remote_url(&address).map(|_| address)
    }
}

impl Render for AddressField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = tr_name(cx, "source-control-publish-by-hand", &self.host);
        let label = tr(cx, "source-control-publish-address");
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(FIELD_WIDTH))
            .child(about)
            .child(labelled("publish-address", label, &self.address, cx))
    }
}

fn address_dialog(fields: &Entity<AddressField>, window: &mut Window, cx: &mut App) -> DialogSpec {
    accept_on_enter(fields, ADDRESS_DIALOG, window, cx);
    let state = fields.clone();
    DialogSpec::new(ADDRESS_DIALOG, "source-control-publish-title")
        .body(fields.clone())
        .buttons(vec![
            button(GO, "source-control-publish-now", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).typed(cx).is_some(),
            })
        })
        .default_button(GO)
        .initial_focus(fields.read(cx).address.read(cx).focus_handle(cx))
}

impl Actions<'_> {
    pub fn can_publish(&self, cx: &App) -> bool {
        self.publish_blocked(cx).is_none()
    }

    /// Why the repository can't be published now, as a Fluent id.
    pub(super) fn publish_blocked(&self, cx: &App) -> Option<&'static str> {
        let Some(repo) = self.current(cx) else {
            return Some("source-control-needs-repository");
        };
        let Some(bar) = repo.side_bar().filter(|_| !repo.is_busy()) else {
            return Some("source-control-publish-git-is-busy");
        };
        if !bar.can_write() {
            Some("source-control-trust-first")
        } else if !bar.snapshot.remotes.is_empty() {
            Some("source-control-publish-has-remote")
        } else if bar.snapshot.status.branch.oid.is_none() {
            Some("source-control-publish-needs-commit")
        } else if repo.branch().is_none() {
            Some("source-control-publish-needs-branch")
        } else {
            None
        }
    }

    /// Makes a repository at a site and pushes the current branch there.
    pub fn publish(&self, window: &Window, cx: &mut App) {
        if !self.can_publish(cx) {
            return;
        }
        let Some(repo) = self.current(cx) else {
            return;
        };
        let (name, branch) = (repo.name(), repo.branch().map(str::to_owned));
        let (Some(accounts), Some(branch)) = (accounts(cx), branch) else {
            return;
        };
        Flow::start(self.within(), PUBLISH, window, cx, async move |flow, cx| {
            let address = new_repository(&accounts, name, cx).await?;
            let url = address.clone();
            flow.job(cx, move |git, root| git.add_remote(root, REMOTE, &url))
                .await?;
            flow.source_control
                .update(cx, |it, _| it.set_published(&flow.root, address));
            flow.turn_to(PUSH);
            push(flow, cx, &branch).await?;
            say(cx, LogSeverity::Info, "source-control-published");
            Ok(())
        });
    }
}

async fn new_repository(
    accounts: &Entity<Accounts>,
    name: String,
    cx: &mut AsyncWindowContext,
) -> Result<String, Stop> {
    let mut last: Option<Wanted> = None;
    let mut problem = None;
    loop {
        let mut shown = None;
        ask(cx, |window, cx| {
            let (accounts, name) = (accounts.clone(), name.clone());
            let problem = problem.take();
            let fields =
                cx.new(|cx| PublishFields::new(accounts, name, last.as_ref(), problem, window, cx));
            let spec = dialog(&fields, window, cx);
            shown = Some(fields);
            spec
        })
        .await?;
        let shown = shown.ok_or(Stop::ByUser)?;
        let wanted = shown.read_with(cx, |fields, cx| fields.wanted(cx));
        let wanted = wanted.ok_or(Stop::ByUser)?;
        match create(accounts, wanted.clone(), cx).await {
            Ok(Some(address)) => return Ok(address),
            Ok(None) => return ask_for_address(&wanted.instance, cx).await,
            Err(failure) => {
                let host = &wanted.instance.host;
                problem = cx.update(|_, cx| explain(&failure, host, cx)).ok();
                last = Some(wanted);
            }
        }
    }
}

async fn create(
    accounts: &Entity<Accounts>,
    wanted: Wanted,
    cx: &mut AsyncWindowContext,
) -> Result<Option<String>, VcsFailure> {
    let hosts = accounts.read_with(cx, |it, _| it.hosts().clone());
    let created = cx.background_spawn(async move {
        let client = hosts.client(wanted.instance);
        if !client.may_create_repositories()? {
            return Ok(None);
        }
        let repository = client.create_repository(&NewRepository {
            owner: wanted.owner,
            name: wanted.name,
            description: wanted.description,
            is_private: wanted.is_private,
        })?;
        Ok(Some(repository.address))
    });
    created.await
}

async fn ask_for_address(
    instance: &HostInstance,
    cx: &mut AsyncWindowContext,
) -> Result<String, Stop> {
    let mut shown = None;
    ask(cx, |window, cx| {
        cx.open_url(&instance.new_repository_page());
        let host = instance.host.clone();
        let fields = cx.new(|cx| AddressField::new(host, window, cx));
        let spec = address_dialog(&fields, window, cx);
        shown = Some(fields);
        spec
    })
    .await?;
    let shown = shown.ok_or(Stop::ByUser)?;
    let address = shown.read_with(cx, |fields, cx| fields.typed(cx));
    address.ok_or(Stop::ByUser)
}
