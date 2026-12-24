use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, Div, Entity, EventEmitter, Focusable as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, CheckBox, ControlColours, FieldError, ProgressBar, rgba};
use hikari_shell::{
    DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, LocaleDirectionExt as _,
    PickRequest, QuickPickItem, pick_from, show_dialog,
};
use hikari_vcs::hosts::HostInstance;
use hikari_vcs::hosts::repositories::SiteRepository;
use hikari_vcs::{GitProgress, VcsProblem, clone_folder_name, is_folder_name, without_credentials};

use super::app::SourceControlApp;
use super::flow::{Stop, ask, show_failure};
use super::panel::direction;
use super::questions::{Accepted, FIELD_WIDTH, GO, accept_on_enter, button, labelled};
use super::service::SourceControl;
use super::sign_in::{answer_prompts, close_dialog, press_in_dialog};
use super::text::{tr, tr_name};
use crate::accounts::{Accounts, accounts};

const CLONE_DIALOG: &str = "sourceControlClone";
const FROM_SITE: &str = "from-site";
const CLONING_DIALOG: &str = "sourceControlCloning";

struct CloneFields {
    app: Rc<dyn SourceControlApp>,
    address: Entity<InputState>,
    parent: Entity<InputState>,
    name: Entity<InputState>,
    suggested_name: String,
    trusts: bool,
    place: ClonePlace,
    known: Option<PlaceState>,
    _look: Task<()>,
    /// The sites where the user is signed in.
    sites: Vec<HostInstance>,
    listing: Option<Task<()>>,
    found: Vec<SiteRepository>,
    cannot_list: Option<SharedString>,
}

/// Where a clone would go.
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

/// What a clone dialog starts with.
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
        for field in [&address, &parent, &name] {
            cx.subscribe_in(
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
            )
            .detach();
        }
        if let Some(accounts) = accounts(cx) {
            cx.observe(&accounts, |this, accounts, cx| {
                this.sites = signed_in_sites(&accounts, cx);
                cx.notify();
            })
            .detach();
            accounts.update(cx, |it, cx| it.refresh(cx));
        }
        let mut this = Self {
            app,
            address,
            parent,
            name,
            suggested_name: start.suggested_name,
            trusts: start.trusts,
            place: ClonePlace::default(),
            known: None,
            _look: Task::ready(()),
            sites: Vec::new(),
            listing: None,
            found: Vec::new(),
            cannot_list: None,
        };
        this.suggest_name(window, cx);
        this.look_at_place(cx);
        this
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
        let address = without_credentials(self.address.read(cx).value().trim());
        let is_free = |known: PlaceState| known.has_parent && !known.is_taken;
        let is_complete = !address.is_empty() && self.known.is_some_and(is_free);
        is_complete.then(|| Wanted {
            address,
            dest: self.place.dest(),
            trusts: self.trusts,
        })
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
        let sites = div()
            .flex()
            .flex_wrap()
            .flex_row_for(direction(cx))
            .gap(px(8.0))
            .children(self.site_buttons(cx));
        let cannot_list = self.cannot_list.clone();
        let cannot_list = cannot_list.map(|why| FieldError::new("clone-list-problem", why));
        let problem = self
            .problem()
            .map(|problem| FieldError::new("clone-problem", tr(cx, problem)));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(FIELD_WIDTH))
            .child(labelled(
                "clone-address",
                tr(cx, "source-control-clone-address"),
                &self.address,
                cx,
            ))
            .child(sites)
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
    app: Rc<dyn SourceControlApp>,
    start: Start,
    window: &mut Window,
    cx: &mut App,
) -> (DialogSpec, Entity<CloneFields>) {
    let body = cx.new(|cx| CloneFields::new(app, start, window, cx));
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
            let (spec, body) = clone_dialog(Rc::clone(&app), start, window, cx);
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
                wanted.address,
                wanted.dest,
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
