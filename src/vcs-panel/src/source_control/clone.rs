use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, Div, Entity, EventEmitter, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_accounts::auth::DEFAULT_LOOPBACK_TIMEOUT;
use hikari_accounts::error::AccountError;
use hikari_accounts::github_clone::{
    GitHubCloneClient, GitHubRepository, filter_repositories, validate_clone_url,
};
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, FieldError, ProgressBar, ScrollBar, TextField, rgba,
};
use hikari_shell::{
    DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, LocaleDirectionExt as _,
    PickRequest, QuickPickItem, active_theme, colour_to_rgba, pick_from, show_dialog,
};
use hikari_theme::ThemeMetrics;
use hikari_vcs::hosts::HostInstance;
use hikari_vcs::hosts::repositories::SiteRepository;
use hikari_vcs::{GitProgress, VcsProblem, clone_folder_name, is_folder_name};

use super::app::SourceControlApp;
use super::flow::{Stop, ask, show_failure};
use super::panel::direction;
use super::questions::{Accepted, FIELD_WIDTH, GO, accept_on_enter, button, labelled};
use super::service::{CloneRequest, SourceControl};
use super::sign_in::{answer_prompts, close_dialog, press_in_dialog};
use super::text::{tr, tr_name};
use crate::accounts::{Accounts, accounts};

const CLONE_DIALOG: &str = "sourceControlClone";
const FROM_SITE: &str = "from-site";
const CLONING_DIALOG: &str = "sourceControlCloning";
const CLONE_DIALOG_WIDTH: f32 = 420.0;
const REPO_LIST_MAX_HEIGHT: f32 = 176.0;

struct CloneFields {
    app: Rc<dyn SourceControlApp>,
    address: Entity<InputState>,
    parent: Entity<InputState>,
    name: Entity<InputState>,
    github_filter: Entity<InputState>,
    github_scroll: ScrollHandle,
    github_clone: Option<Arc<GitHubCloneClient>>,
    github_login: Option<String>,
    github_repos: Vec<GitHubRepository>,
    github_includes_private: bool,
    github_loading: bool,
    github_error: Option<SharedString>,
    github_connecting_cancel: Option<Arc<AtomicBool>>,
    github_load_task: Option<Task<()>>,
    github_connect_task: Option<Task<()>>,
    suggested_name: String,
    trusts: bool,
    place: ClonePlace,
    known: Option<PlaceState>,
    _look: Task<()>,
    sites: Vec<HostInstance>,
    listing: Option<Task<()>>,
    found: Vec<SiteRepository>,
    cannot_list: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct ClonePlace {
    parent: PathBuf,
    name: String,
}

#[derive(Clone, Copy)]
struct PlaceState {
    has_parent: bool,
    is_taken: bool,
}

impl ClonePlace {
    fn dest(&self) -> PathBuf {
        self.parent.join(&self.name)
    }
}

impl EventEmitter<Accepted> for CloneFields {}

#[derive(Default)]
struct Start {
    address: String,
    parent: Option<String>,
    name: String,
    suggested_name: String,
    trusts: bool,
}

struct Wanted {
    address: String,
    dest: PathBuf,
    trusts: bool,
}

impl CloneFields {
    fn new(
        source_control: Entity<SourceControl>,
        app: Rc<dyn SourceControlApp>,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let usual = || app.projects_folder(cx).to_string_lossy().into_owned();
        let parent = start.parent.unwrap_or_else(usual);
        let address = cx.new(|cx| InputState::new(window, cx).default_value(start.address));
        let parent = cx.new(|cx| InputState::new(window, cx).default_value(parent));
        let name = cx.new(|cx| InputState::new(window, cx).default_value(start.name));
        let filter_placeholder = tr(cx, "source-control-clone-filter-repos").to_string();
        let github_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(filter_placeholder));
        let mut subscriptions = Vec::new();
        for field in [&address, &parent, &name] {
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                |this, field, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if *field == this.address {
                            this.suggest_name(window, cx);
                        }
                        this.look_at_place(cx);
                        cx.notify();
                        cx.refresh_windows();
                    }
                    InputEvent::PressEnter { .. } if this.wanted(cx).is_some() => cx.emit(Accepted),
                    _ => {}
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &github_filter,
            window,
            |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        if let Some(accounts) = accounts(cx) {
            subscriptions.push(cx.observe(&accounts, |this, accounts, cx| {
                this.sites = signed_in_sites(&accounts, cx);
                cx.notify();
            }));
            accounts.update(cx, |it, cx| it.refresh(cx));
        }
        let (github_clone, github_login) = {
            let sc = source_control.read(cx);
            (
                sc.github_clone(),
                sc.github_account_login().map(str::to_owned),
            )
        };
        subscriptions.push(cx.observe(&source_control, |this, sc, cx| {
            let next_login = sc.read(cx).github_account_login().map(str::to_owned);
            let next_client = sc.read(cx).github_clone();
            if this.github_login != next_login {
                this.github_login = next_login;
                this.github_clone = next_client;
                this.github_repos.clear();
                this.github_includes_private = false;
                this.github_error = None;
                this.cancel_github_connect(cx);
                this.load_github_repositories(cx);
                cx.notify();
            }
        }));
        let mut this = Self {
            app,
            address,
            parent,
            name,
            github_filter,
            github_scroll: ScrollHandle::new(),
            github_clone,
            github_login,
            github_repos: Vec::new(),
            github_includes_private: false,
            github_loading: false,
            github_error: None,
            github_connecting_cancel: None,
            github_load_task: None,
            github_connect_task: None,
            suggested_name: start.suggested_name,
            trusts: start.trusts,
            place: ClonePlace::default(),
            known: None,
            _look: Task::ready(()),
            sites: Vec::new(),
            listing: None,
            found: Vec::new(),
            cannot_list: None,
            _subscriptions: subscriptions,
        };
        this.suggest_name(window, cx);
        this.look_at_place(cx);
        this.load_github_repositories(cx);
        this
    }

    fn load_github_repositories(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(login)) = (self.github_clone.clone(), self.github_login.clone())
        else {
            self.github_loading = false;
            self.github_load_task = None;
            return;
        };
        self.github_loading = true;
        self.github_error = None;
        let fetch = cx.background_spawn(async move { client.list_repositories(&login) });
        self.github_load_task = Some(cx.spawn(async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| {
                this.github_loading = false;
                match result {
                    Ok(list) => {
                        this.github_repos = list.repositories;
                        this.github_includes_private = list.includes_private;
                        this.github_error = list.public_error.map(|err| err.to_string().into());
                    }
                    Err(err) => {
                        this.github_error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn connect_github_private_repos(&mut self, cx: &mut Context<Self>) {
        if self.github_connecting_cancel.is_some() {
            return;
        }
        let Some(client) = self.github_clone.clone() else {
            return;
        };
        let session = match client.begin_install() {
            Ok(session) => session,
            Err(err) => {
                self.github_error = Some(err.to_string().into());
                cx.notify();
                return;
            }
        };
        let authorize_url = session.authorize_url().to_owned();
        let cancel = session.cancel_handle();
        let cancel_check = Arc::clone(&cancel);
        self.github_connecting_cancel = Some(cancel);
        self.github_error = None;
        cx.open_url(&authorize_url);
        cx.notify();

        let flow = cx.background_spawn(async move {
            let callback = session.wait_for_callback(DEFAULT_LOOPBACK_TIMEOUT)?;
            if cancel_check.load(Ordering::Relaxed) {
                return Err(AccountError::Cancelled);
            }
            client.exchange_install_code(&callback)
        });
        self.github_connect_task = Some(cx.spawn(async move |this, cx| {
            let outcome = flow.await;
            let _ = this.update(cx, |this, cx| {
                this.github_connecting_cancel = None;
                this.github_connect_task = None;
                match outcome {
                    Ok(_) => {
                        this.github_includes_private = true;
                        this.github_error = None;
                        this.load_github_repositories(cx);
                    }
                    Err(AccountError::Cancelled) => {}
                    Err(err) => {
                        this.github_error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn cancel_github_connect(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.github_connecting_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.github_connect_task = None;
        cx.notify();
    }

    fn select_github_repo(
        &mut self,
        clone_url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.address.update(cx, |input, cx| {
            input.set_value(clone_url, window, cx);
        });
        self.suggest_name(window, cx);
        self.look_at_place(cx);
        cx.notify();
        cx.refresh_windows();
    }

    fn list(&mut self, instance: HostInstance, window: &Window, cx: &mut Context<Self>) {
        let Some(accounts) = accounts(cx) else {
            return;
        };
        let client = accounts.read(cx).hosts().client(instance);
        let listing = cx.background_spawn(async move { client.list_repositories() });
        self.cannot_list = None;
        self.listing = Some(cx.spawn_in(window, async move |this, cx| {
            let found = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing = None;
                match found {
                    Ok(found) => {
                        this.found = found;
                        cx.defer_in(window, |_, window, cx| {
                            press_in_dialog(CLONE_DIALOG, Some(FROM_SITE), window, cx);
                        });
                    }
                    Err(failure) => {
                        let reason = failure.message.lines().next().unwrap_or_default();
                        this.cannot_list = Some(reason.to_owned().into());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn start_again(&self, address: String, cx: &App) -> Start {
        Start {
            address,
            parent: Some(self.parent.read(cx).value().to_string()),
            name: self.name.read(cx).value().to_string(),
            suggested_name: self.suggested_name.clone(),
            trusts: self.trusts,
        }
    }

    fn site_buttons(&self, cx: &mut Context<Self>) -> Vec<Button> {
        let is_listing = self.listing.is_some();
        let button = |(index, site): (usize, &HostInstance)| {
            let label = tr_name(cx, "source-control-clone-from", &site.host);
            let site = site.clone();
            Button::new(("clone-from", index), label)
                .disabled(is_listing)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.list(site.clone(), window, cx);
                }))
        };
        self.sites.iter().enumerate().map(button).collect()
    }

    fn look_at_place(&mut self, cx: &mut Context<Self>) {
        let place = ClonePlace {
            parent: PathBuf::from(self.parent.read(cx).value().trim()),
            name: self.name.read(cx).value().trim().to_owned(),
        };
        if place == self.place {
            return;
        }
        self.place = place.clone();
        self.known = None;
        if !is_folder_name(&place.name) {
            self._look = Task::ready(());
            return;
        }
        let looked = cx.background_spawn(async move {
            PlaceState {
                has_parent: place.parent.is_dir(),
                is_taken: place.dest().symlink_metadata().is_ok(),
            }
        });
        self._look = cx.spawn(async move |this, cx| {
            let known = looked.await;
            let _ = this.update(cx, |this, cx| {
                this.known = Some(known);
                cx.notify();
                cx.refresh_windows();
            });
        });
    }

    fn suggest_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = clone_folder_name(&self.address.read(cx).value());
        if *self.name.read(cx).value() == *self.suggested_name {
            self.name.update(cx, |name, cx| {
                name.set_value(suggested.clone(), window, cx);
            });
        }
        self.suggested_name = suggested;
    }

    fn address_problem(&self, cx: &App) -> Option<&'static str> {
        let raw = self.address.read(cx).value();
        if raw.trim().is_empty() {
            return None;
        }
        validate_clone_url(&raw)
            .err()
            .map(|_| "source-control-clone-url-invalid")
    }

    fn problem(&self) -> Option<&'static str> {
        if self.place.name.is_empty() {
            None
        } else if !is_folder_name(&self.place.name) {
            Some("source-control-clone-name-not-allowed")
        } else if self.known.is_some_and(|known| known.is_taken) {
            Some("source-control-clone-name-taken")
        } else {
            None
        }
    }

    fn wanted(&self, cx: &App) -> Option<Wanted> {
        let validated = validate_clone_url(&self.address.read(cx).value()).ok()?;
        let is_free = |known: PlaceState| known.has_parent && !known.is_taken;
        let is_complete = self.known.is_some_and(is_free);
        is_complete.then(|| Wanted {
            address: validated.as_str().to_owned(),
            dest: self.place.dest(),
            trusts: self.trusts,
        })
    }

    fn render_github_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.github_login.is_none() || self.github_clone.is_none() {
            return None;
        }
        let dir = direction(cx);
        let c = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let is_connecting = self.github_connecting_cancel.is_some();
        let query = self.github_filter.read(cx).value().to_string();
        let selected_address = self.address.read(cx).value().trim().to_owned();
        let filtered = filter_repositories(&self.github_repos, &query);

        let mut header_actions = div().flex().flex_row_for(dir).items_center().gap(px(6.0));
        if is_connecting {
            header_actions = header_actions
                .child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "source-control-clone-connecting-github")),
                )
                .child(
                    Button::new(
                        "clone-github-cancel-connect",
                        tr(cx, "source-control-clone-cancel-connect"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_github_connect(cx))),
                );
        } else if !self.github_includes_private {
            header_actions = header_actions.child(
                Button::new(
                    "clone-github-include-private",
                    tr(cx, "source-control-clone-include-private"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.connect_github_private_repos(cx))),
            );
        } else {
            header_actions = header_actions.child(
                Button::new(
                    "clone-github-refresh",
                    tr(cx, "source-control-clone-refresh-repos"),
                )
                .disabled(self.github_loading)
                .on_click(cx.listener(|this, _, _, cx| this.load_github_repositories(cx))),
            );
        }

        let header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "source-control-clone-your-github-repos")),
            )
            .child(header_actions);

        let list_body = if self.github_loading && self.github_repos.is_empty() {
            div()
                .p(px(8.0))
                .text_color(rgba(c.muted))
                .child(tr(cx, "source-control-clone-loading-repos"))
                .into_any_element()
        } else if filtered.is_empty() {
            let empty_key = if query.trim().is_empty() {
                "source-control-clone-no-repos"
            } else {
                "source-control-clone-no-matching-repos"
            };
            div()
                .p(px(8.0))
                .text_color(rgba(c.muted))
                .child(tr(cx, empty_key))
                .into_any_element()
        } else {
            let private_label = tr(cx, "source-control-clone-private-badge");
            let hover_bg = colour_to_rgba(roles.hover());
            let selected_bg = colour_to_rgba(roles.pressed());
            let rows = filtered.into_iter().enumerate().map(|(index, repo)| {
                let is_selected = selected_address == repo.clone_url;
                let clone_url = repo.clone_url.clone();
                let full_name: SharedString = repo.full_name.clone().into();
                let description: SharedString = repo.description.clone().into();
                let is_private = repo.private;
                let badge_text = private_label.clone();
                div()
                    .id(("clone-github-repo", index))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .when(is_selected, |d| d.bg(selected_bg))
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_github_repo(clone_url.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(full_name),
                            )
                            .when(is_private, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(3.0))
                                        .border_1()
                                        .border_color(rgba(c.line))
                                        .text_color(rgba(c.muted))
                                        .child(badge_text),
                                )
                            }),
                    )
                    .when(!description.is_empty(), |d| {
                        d.child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(rgba(c.muted))
                                .child(description),
                        )
                    })
            });
            div()
                .relative()
                .max_h(px(REPO_LIST_MAX_HEIGHT))
                .child(
                    div()
                        .id("clone-github-repo-list")
                        .max_h(px(REPO_LIST_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .track_scroll(&self.github_scroll)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .p(px(4.0))
                        .children(rows),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .bottom(px(2.0))
                        .end_for(dir, px(0.0))
                        .child(ScrollBar::vertical(
                            "clone-github-repo-scroll",
                            &self.github_scroll,
                        )),
                )
                .into_any_element()
        };

        let error_row = self.github_error.clone().map(|err| {
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(FieldError::new("clone-github-error", err))
                .child(
                    Button::new("clone-github-retry", tr(cx, "source-control-clone-retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.load_github_repositories(cx))),
                )
        });

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(header)
                .child(TextField::new("clone-github-filter", &self.github_filter))
                .children(error_row)
                .child(
                    div()
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(rgba(c.line))
                        .bg(rgba(c.raised))
                        .overflow_hidden()
                        .child(list_body),
                ),
        )
    }
}

impl Drop for CloneFields {
    fn drop(&mut self) {
        if let Some(cancel) = self.github_connecting_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for CloneFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let choose = Button::new("clone-choose", tr(cx, "source-control-clone-choose")).on_click({
            let view = view.clone();
            move |_, window, cx| {
                let app = Rc::clone(&view.read(cx).app);
                let (view, window) = (view.clone(), window.window_handle());
                let chosen = move |folder: PathBuf, cx: &mut App| {
                    let folder = folder.to_string_lossy().into_owned();
                    let parent = view.read(cx).parent.clone();
                    let _ = window.update(cx, |_, window, cx| {
                        parent.update(cx, |parent, cx| parent.set_value(folder, window, cx));
                    });
                };
                app.choose_folder(Box::new(chosen), cx);
            }
        });
        let parent_label = tr(cx, "source-control-clone-parent");
        let parent = labelled("clone-parent", parent_label, &self.parent, cx);
        let trust = CheckBox::new("clone-trust", tr(cx, "source-control-clone-trust"))
            .checked(self.trusts)
            .on_toggle(move |trusts, _, cx| {
                view.update(cx, |this, cx| {
                    this.trusts = trusts;
                    cx.notify();
                });
            });
        let sites = (!self.sites.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .flex_row_for(direction(cx))
                .gap(px(8.0))
                .children(self.site_buttons(cx))
        });
        let address_problem = self
            .address_problem(cx)
            .map(|problem| FieldError::new("clone-address-problem", tr(cx, problem)));
        let cannot_list = self.cannot_list.clone();
        let cannot_list = cannot_list.map(|why| FieldError::new("clone-list-problem", why));
        let problem = self
            .problem()
            .map(|problem| FieldError::new("clone-problem", tr(cx, problem)));
        let width = if self.github_login.is_some() && self.github_clone.is_some() {
            CLONE_DIALOG_WIDTH
        } else {
            FIELD_WIDTH
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(width))
            .child(labelled(
                "clone-address",
                tr(cx, "source-control-clone-address"),
                &self.address,
                cx,
            ))
            .children(address_problem)
            .children(self.render_github_section(cx))
            .children(sites)
            .children(cannot_list)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(parent.flex_1().min_w_0())
                    .child(choose),
            )
            .child(labelled(
                "clone-name",
                tr(cx, "source-control-clone-name"),
                &self.name,
                cx,
            ))
            .children(problem)
            .child(trust)
            .children(self.trusts.then(|| what_trust_allows(cx)))
    }
}

fn what_trust_allows(cx: &App) -> Div {
    let lines = ["project-trust-runs", "project-trust-uses"];
    let muted = rgba(ControlColours::active(cx).muted);
    let lines = lines.map(|line| div().child(tr(cx, line)));
    div().text_color(muted).children(lines)
}

pub(super) fn signed_in_sites(accounts: &Entity<Accounts>, cx: &App) -> Vec<HostInstance> {
    let sites = accounts.read(cx).sites().iter();
    let signed_in = sites.filter(|site| site.user().is_some());
    signed_in.map(|site| site.instance.clone()).collect()
}

async fn pick_repository(
    found: Vec<SiteRepository>,
    cx: &mut AsyncWindowContext,
) -> Option<String> {
    let (answer, answered) = oneshot::channel();
    let _ = cx.update(|_, cx| {
        let items = found.iter().map(|repository| QuickPickItem {
            icon: "source-control".to_owned(),
            description: repository.description.clone(),
            ..QuickPickItem::new(repository.address.clone(), repository.name.clone())
        });
        let request = PickRequest {
            asker: "clone-from",
            title: tr(cx, "source-control-clone-pick").to_string(),
            items: items.collect(),
            ..PickRequest::default()
        };
        pick_from(
            request,
            move |picked, _| {
                let _ = answer.send(picked);
            },
            cx,
        );
    });
    answered.await.ok().flatten()
}

fn clone_dialog(
    source_control: Entity<SourceControl>,
    app: Rc<dyn SourceControlApp>,
    start: Start,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<CloneFields>) {
    let body = cx.new(|cx| CloneFields::new(source_control, app, start, window, cx));
    accept_on_enter(&body, CLONE_DIALOG, window, cx);
    let first = body.read(cx).address.read(cx).focus_handle(cx);
    let state = body.clone();
    let spec = DialogSpec::new(CLONE_DIALOG, "source-control-clone-title")
        .body(body.clone())
        .buttons(vec![
            button(GO, "source-control-clone-now", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: state.read(cx).wanted(cx).is_some(),
            })
        })
        .default_button(GO)
        .initial_focus(first);
    (spec, body)
}

struct Cloning {
    progress: Option<GitProgress>,
}

impl Render for Cloning {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.progress.as_ref().map(|progress| &*progress.phase);
        let doing = match phase {
            Some("Receiving objects") => "source-control-clone-downloading",
            Some("Resolving deltas") => "source-control-clone-unpacking",
            Some("Updating files") => "source-control-clone-writing",
            _ => "source-control-clone-connecting",
        };
        let doing = tr(cx, doing);
        let percent = self
            .progress
            .as_ref()
            .map(|it| f32::from(it.percent) / 100.0);
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(FIELD_WIDTH))
            .child(doing)
            .child(ProgressBar::new("clone-progress", percent))
    }
}

pub(super) fn clone_repository(
    source_control: &Entity<SourceControl>,
    window: &Window,
    cx: &mut App,
) {
    let source_control = source_control.clone();
    window
        .spawn(cx, async move |cx| {
            if let Err(Stop::Failed(failure)) = ask_and_clone(&source_control, cx).await {
                let _ =
                    cx.update(|_, cx| show_failure("source-control-clone-failed", &failure, cx));
            }
        })
        .detach();
}

async fn ask_and_clone(
    source_control: &Entity<SourceControl>,
    cx: &mut AsyncWindowContext,
) -> Result<(), Stop> {
    let app = source_control.read_with(cx, |it, _| it.app());
    let mut start = Start::default();
    let wanted = loop {
        let mut fields = None;
        let pressed = ask(cx, |window, cx| {
            let (spec, body) =
                clone_dialog(source_control.clone(), Rc::clone(&app), start, window, cx);
            fields = Some(body);
            spec
        })
        .await?;
        let fields = fields.ok_or(Stop::ByUser)?;
        if pressed == FROM_SITE {
            let found = fields.update(cx, |it, _| std::mem::take(&mut it.found));
            let picked = pick_repository(found, cx).await;
            start = fields.read_with(cx, |it, cx| {
                let typed = || it.address.read(cx).value().to_string();
                it.start_again(picked.unwrap_or_else(typed), cx)
            });
            continue;
        }
        let wanted = fields.read_with(cx, |it, cx| it.wanted(cx));
        break wanted.ok_or(Stop::ByUser)?;
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let (report, mut reports) = mpsc::unbounded();
    let (asked, prompts) = mpsc::unbounded();
    let running = cx
        .update(|window, cx| {
            let body = cx.new(|_| Cloning { progress: None });
            let shown = body.downgrade();
            cx.spawn(async move |cx| {
                while let Some(progress) = reports.next().await {
                    let shown = shown.update(cx, |it, cx| {
                        it.progress = Some(progress);
                        cx.notify();
                    });
                    if shown.is_err() {
                        break;
                    }
                }
            })
            .detach();
            let stop = Arc::clone(&cancel);
            let spec = DialogSpec::new(CLONING_DIALOG, "source-control-clone-title")
                .body(body)
                .buttons(vec![DialogButton::cancel()])
                .on_close(move |_, _| stop.store(true, Ordering::SeqCst));
            show_dialog(window, cx, spec);
            source_control.read(cx).clone_repository(
                CloneRequest {
                    address: wanted.address,
                    dest: wanted.dest,
                    allow_github_clone_app: true,
                },
                asked,
                cancel,
                move |progress| {
                    let _ = report.unbounded_send(progress);
                },
                cx,
            )
        })
        .map_err(|_| Stop::ByUser)?;
    let result = answer_prompts(running, prompts, &RefCell::default(), cx).await;
    let _ = cx.update(|window, cx| close_dialog(CLONING_DIALOG, window, cx));
    let folder = match result {
        Err(Stop::Failed(failure)) if failure.problem == VcsProblem::Cancelled => {
            return Err(Stop::ByUser);
        }
        result => result?,
    };
    let _ = cx.update(|window, cx| {
        if wanted.trusts {
            app.trust_folder(&folder, cx);
        }
        app.open_project(&folder, window, cx);
    });
    Ok(())
}

/// Settings › Account section managing the read-only GitHub Clone App connection.
pub struct GitHubCloneSettingsSection {
    source_control: Entity<SourceControl>,
    client: Arc<GitHubCloneClient>,
    last_login: Option<String>,
    connected: bool,
    authorize_url: Option<String>,
    cancel_handle: Option<Arc<AtomicBool>>,
    error: Option<SharedString>,
    _status_task: Option<Task<()>>,
    _action_task: Option<Task<()>>,
    _sub: Subscription,
}

impl GitHubCloneSettingsSection {
    pub fn new(
        source_control: Entity<SourceControl>,
        client: Arc<GitHubCloneClient>,
        cx: &mut Context<Self>,
    ) -> Self {
        let last_login = source_control
            .read(cx)
            .github_account_login()
            .map(str::to_owned);
        let sub = cx.observe(&source_control, |this, sc, cx| {
            let next_login = sc.read(cx).github_account_login().map(str::to_owned);
            if next_login == this.last_login {
                return;
            }
            this.last_login = next_login;
            if this.last_login.is_none() {
                this.cancel(cx);
                this._status_task = None;
                this.connected = false;
                this.error = None;
                cx.notify();
            } else {
                this.refresh_status(cx);
            }
        });
        let mut this = Self {
            source_control,
            client,
            last_login,
            connected: false,
            authorize_url: None,
            cancel_handle: None,
            error: None,
            _status_task: None,
            _action_task: None,
            _sub: sub,
        };
        if this.last_login.is_some() {
            this.refresh_status(cx);
        }
        this
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if self.authorize_url.is_some() || self._action_task.is_some() {
            return;
        }
        let client = Arc::clone(&self.client);
        let check = cx.background_spawn(async move { client.is_connected() });
        self._status_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(connected) = check.await {
                let _ = this.update(cx, |this, cx| {
                    this._status_task = None;
                    if this.authorize_url.is_none() && this._action_task.is_none() {
                        this.connected = connected;
                        cx.notify();
                    }
                });
            }
        }));
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = &self.authorize_url {
            cx.open_url(url);
            return;
        }
        let session = match self.client.begin_install() {
            Ok(session) => session,
            Err(err) => {
                self.error = Some(err.to_string().into());
                cx.notify();
                return;
            }
        };
        let url = session.authorize_url().to_owned();
        let cancel = session.cancel_handle();
        let cancel_check = Arc::clone(&cancel);
        self._status_task = None;
        self.authorize_url = Some(url.clone());
        self.cancel_handle = Some(cancel);
        self.error = None;
        cx.open_url(&url);
        cx.notify();

        let client = Arc::clone(&self.client);
        let flow = cx.background_spawn(async move {
            let callback = session.wait_for_callback(DEFAULT_LOOPBACK_TIMEOUT)?;
            if cancel_check.load(Ordering::Relaxed) {
                return Err(AccountError::Cancelled);
            }
            client.exchange_install_code(&callback)
        });
        self._action_task = Some(cx.spawn(async move |this, cx| {
            let result = flow.await;
            let _ = this.update(cx, |this, cx| {
                this.authorize_url = None;
                this.cancel_handle = None;
                this._action_task = None;
                match result {
                    Ok(_) => {
                        this.connected = true;
                        this.error = None;
                    }
                    Err(AccountError::Cancelled) => {}
                    Err(err) => {
                        this.error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.cancel_handle.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.authorize_url = None;
        self._action_task = None;
        cx.notify();
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        self._status_task = None;
        let client = Arc::clone(&self.client);
        let task = cx.background_spawn(async move { client.disconnect() });
        self._action_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this._action_task = None;
                match result {
                    Ok(_) => {
                        this.connected = false;
                        this.error = None;
                    }
                    Err(err) => {
                        this.error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
    }
}

impl Drop for GitHubCloneSettingsSection {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel_handle.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for GitHubCloneSettingsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self
            .source_control
            .read(cx)
            .github_account_login()
            .is_none()
        {
            return div();
        }
        let c = ControlColours::active(cx);
        let dir = direction(cx);
        let status_key = if self.connected {
            "source-control-github-clone-connected"
        } else {
            "source-control-github-clone-not-connected"
        };

        let actions = if let Some(url) = self.authorize_url.clone() {
            div()
                .flex()
                .flex_row_for(dir)
                .gap(px(8.0))
                .child(
                    Button::new(
                        "github-clone-open-browser",
                        tr(cx, "source-control-github-clone-open-browser"),
                    )
                    .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(
                    Button::new(
                        "github-clone-cancel",
                        tr(cx, "source-control-clone-cancel-connect"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                )
        } else if self.connected {
            div().flex().flex_row_for(dir).child(
                Button::new(
                    "github-clone-disconnect",
                    tr(cx, "source-control-github-clone-disconnect"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.disconnect(cx))),
            )
        } else {
            div().flex().flex_row_for(dir).child(
                Button::new(
                    "github-clone-connect",
                    tr(cx, "source-control-github-clone-connect"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
            )
        };

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "source-control-github-clone-section")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(rgba(c.line))
                    .bg(rgba(c.raised))
                    .child(
                        div()
                            .text_color(rgba(c.muted))
                            .child(tr(cx, "source-control-github-clone-description")),
                    )
                    .child(div().child(tr(cx, status_key)))
                    .children(
                        self.error
                            .clone()
                            .map(|err| FieldError::new("github-clone-settings-error", err)),
                    )
                    .child(actions),
            )
    }
}
