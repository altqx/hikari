use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, Entity, EventEmitter, Focusable as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use hikari_shell::controls::{CheckBox, ComboBox, ControlColours, FieldError, TextArea, rgba};
use hikari_shell::{
    DialogButton, DialogButtonLook, DialogButtonRole, DialogSpec, LogNoticeRequest, LogSeverity,
    command_window, post_notice,
};
use hikari_vcs::hosts::{
    CreatePullRequest, CreatedPullRequest, GitHostClient as _, parse_remote_url,
};
use hikari_vcs::{VcsCommit, VcsFailure, VcsProblem};

use super::actions::Actions;
use super::flow::{Action, Flow, Stop, ask, reason_of, say};
use super::questions::{Accepted, GO, accept_on_enter, button, labelled};
use super::service::Repository;
use super::sync::{PUSH, push};
use super::text::{tr, tr_args};
use crate::pull_requests::{Hosted, by_kind, explain, open_pull_request, pull_requests};

const DIALOG: &str = "createPullRequest";
const WIDTH: f32 = 420.0;
const DESCRIPTION_LINES: (usize, usize) = (5, 12);
const MOST_COMMITS: usize = 100;

const CREATE: Action = Action {
    doing: "source-control-pr-creating",
    failed: "source-control-pr-not-created",
    reaches_server: false,
};

/// What the user fills in.
#[derive(Debug, Clone, Default)]
pub(super) struct Draft {
    title: String,
    body: String,
    base: String,
    is_draft: bool,
}

impl Draft {
    fn of(commits: &[VcsCommit], base: String) -> Self {
        let summaries = commits.iter().rev().map(|it| format!("- {}", it.summary));
        let body = summaries.collect::<Vec<_>>().join("\n");
        Self {
            title: commits.first().map_or("", |it| &it.summary).to_owned(),
            body: if commits.len() > 1 {
                body
            } else {
                String::new()
            },
            base,
            is_draft: false,
        }
    }
}

struct DraftFields {
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    bases: Vec<String>,
    base: usize,
    is_draft: bool,
    way: SharedString,
    problem: Option<SharedString>,
}

impl EventEmitter<Accepted> for DraftFields {}

impl DraftFields {
    fn new(
        draft: &Draft,
        (bases, way): (Vec<String>, SharedString),
        problem: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = draft.title.clone();
        let title = cx.new(|cx| InputState::new(window, cx).default_value(title));
        cx.subscribe(&title, |this, title, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.problem = None;
                cx.notify();
                cx.refresh_windows();
            }
            InputEvent::PressEnter { .. } if !title.read(cx).value().trim().is_empty() => {
                cx.emit(Accepted);
            }
            _ => {}
        })
        .detach();
        let text = draft.body.clone();
        let body = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_auto_grow(DESCRIPTION_LINES.0, DESCRIPTION_LINES.1, cx);
            state.set_value(text, window, cx);
            state
        });
        let base = bases.iter().position(|base| *base == draft.base);
        Self {
            title,
            body,
            base: base.unwrap_or(0),
            bases,
            is_draft: draft.is_draft,
            way,
            problem,
        }
    }

    fn draft(&self, cx: &App) -> Draft {
        Draft {
            title: self.title.read(cx).value().trim().to_owned(),
            body: self.body.read(cx).value().to_string(),
            base: self.bases.get(self.base).cloned().unwrap_or_default(),
            is_draft: self.is_draft,
        }
    }
}

impl Render for DraftFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let view = cx.entity();
        let bases = self.bases.iter().map(|base| base.clone().into()).collect();
        let base_label = tr(cx, "source-control-pr-base");
        let base = ComboBox::new("pull-request-base", bases, Some(self.base))
            .aria_label(base_label.clone())
            .on_select({
                let view = view.clone();
                move |index, _, cx| {
                    view.update(cx, |this, cx| {
                        this.base = index;
                        cx.notify();
                    });
                }
            });
        let draft = CheckBox::new("pull-request-draft", tr(cx, "source-control-pr-as-draft"))
            .checked(self.is_draft)
            .on_toggle(move |is_draft, _, cx| {
                view.update(cx, |this, cx| {
                    this.is_draft = is_draft;
                    cx.notify();
                });
            });
        let small = |label: SharedString| div().text_color(rgba(c.muted)).child(label);
        let group = || div().flex().flex_col().gap(px(4.0));
        let body_label = tr(cx, "source-control-pr-description");
        let title_label = tr(cx, "source-control-pr-title");
        let problem = self.problem.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(WIDTH))
            .child(labelled("pull-request-title", title_label, &self.title, cx))
            .child(
                group()
                    .child(small(body_label.clone()))
                    .child(TextArea::new("pull-request-body", &self.body).aria_label(body_label)),
            )
            .child(group().child(small(base_label)).child(base))
            .child(draft)
            .child(small(self.way.clone()))
            .children(problem.map(|text| FieldError::new("pull-request-problem", text)))
    }
}

fn dialog(
    at: &Hosted,
    fields: &Entity<DraftFields>,
    window: &mut Window,
    cx: &mut App,
) -> DialogSpec {
    accept_on_enter(fields, DIALOG, window, cx);
    let title = by_kind(
        at.instance.kind,
        "source-control-pr-create-title",
        "source-control-mr-create-title",
    );
    let state = fields.clone();
    DialogSpec::new(DIALOG, title)
        .body(fields.clone())
        .buttons(vec![
            button(
                GO,
                "source-control-pr-create-now",
                DialogButtonRole::Primary,
            ),
            DialogButton::cancel(),
        ])
        .button_state(move |id, cx| {
            (id == GO).then(|| DialogButtonLook {
                label: None,
                enabled: !state.read(cx).title.read(cx).value().trim().is_empty(),
            })
        })
        .default_button(GO)
        .initial_focus(fields.read(cx).title.read(cx).focus_handle(cx))
}

/// What the site has at the base and where the current branch goes.
struct Plan {
    at: Hosted,
    branch: String,
    base: String,
    bases: Vec<String>,
}

impl Plan {
    fn new(repo: &Repository, at: Hosted, base: &str) -> Option<Self> {
        let snapshot = repo.snapshot.as_ref()?;
        let of_remote = format!("{}/", at.remote);
        let names = snapshot.remote_branches.iter();
        let names = names.filter_map(|branch| branch.name.strip_prefix(&of_remote));
        let mut bases: Vec<String> = names
            .filter(|name| *name != "HEAD")
            .map(str::to_owned)
            .collect();
        if !bases.iter().any(|name| name == base) {
            bases.insert(0, base.to_owned());
        }
        Some(Self {
            branch: repo.branch()?.to_owned(),
            base: base.to_owned(),
            at,
            bases,
        })
    }
}

impl Actions<'_> {
    fn plan(&self, cx: &App) -> Option<Plan> {
        let repo = self.current(cx)?;
        let pull_requests = pull_requests(cx)?;
        let lists = pull_requests.read(cx).lists(&repo.root)?;
        let overview = lists.overview.as_ref()?;
        let plan = Plan::new(repo, lists.at.clone(), &overview.default_branch)?;
        let is_base = plan.branch == plan.base;
        let has_one = lists.of_branch().is_some_and(|request| request.is_open());
        (!is_base && !has_one).then_some(plan)
    }

    pub fn can_create_pull_request(&self, cx: &App) -> bool {
        let Some(repo) = self.current(cx) else {
            return false;
        };
        let can_push = repo.side_bar().is_some_and(|bar| bar.can_fetch());
        can_push && !repo.is_busy() && self.plan(cx).is_some()
    }

    /// Asks for the texts of a pull request of the current branch, pushes the branch if the site
    /// hasn't got it, and creates the pull request.
    pub fn create_pull_request(&self, window: &Window, cx: &mut App) {
        if !self.can_create_pull_request(cx) {
            return;
        }
        let Some(plan) = self.plan(cx) else {
            return;
        };
        Flow::start(self.within(), CREATE, window, cx, async move |flow, cx| {
            create(flow, plan, cx).await
        });
    }
}

async fn create(flow: &Flow, plan: Plan, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let name = plan.branch.clone();
    let target = flow
        .job(cx, move |git, root| git.push_target(root, &name))
        .await?;
    let Some(target) = target else {
        say(cx, LogSeverity::Warning, "source-control-no-push-remote");
        return Ok(());
    };
    let base = format!("refs/remotes/{}/{}", plan.at.remote, plan.base);
    let here = format!("refs/heads/{}", plan.branch);
    let there = format!("refs/remotes/{}/{}", target.remote, target.branch);
    let is_new = target.sets_upstream;
    let (commits, mut is_pushed) = flow
        .job(cx, move |git, root| {
            let is_pushed = !is_new && git.commits_since(root, &there, &here, 1)?.is_empty();
            let tip = if is_pushed { there } else { here };
            let since = git.commits_since(root, &base, &tip, MOST_COMMITS);
            let commits = since.or_else(|_| git.log(root, Some(&tip), 1))?;
            Ok((commits, is_pushed))
        })
        .await?;
    let head_repository = flow.source_control.read_with(cx, |it, _| {
        let snapshot = it.repository(&flow.root)?.snapshot.as_ref()?;
        let mut remotes = snapshot.remotes.iter();
        let remote = remotes.find(|remote| remote.name == target.remote)?;
        Some(parse_remote_url(&remote.push_url)?.full_path)
    });

    let kept = flow.source_control.update(cx, |it, _| {
        let kept = it.repository_mut(&flow.root)?.unsent_request.take();
        kept.filter(|(branch, _)| *branch == plan.branch)
    });
    let mut draft = match kept {
        Some((_, draft)) => draft,
        None => Draft::of(&commits, plan.base.clone()),
    };
    let mut problem = None;
    let made = loop {
        let mut shown = None;
        ask(cx, |window, cx| {
            let to = &plan.at.repo.full_path;
            let names = [
                ("branch", plan.branch.as_str().into()),
                (
                    "from",
                    head_repository.as_ref().unwrap_or(to).as_str().into(),
                ),
                ("to", to.as_str().into()),
            ];
            let way = if is_pushed {
                "source-control-pr-asks"
            } else {
                "source-control-pr-pushes-and-asks"
            };
            let chosen = (plan.bases.clone(), tr_args(cx, way, names));
            let fields = cx.new(|cx| DraftFields::new(&draft, chosen, problem.take(), window, cx));
            let spec = dialog(&plan.at, &fields, window, cx);
            shown = Some(fields);
            spec
        })
        .await?;
        let shown = shown.ok_or(Stop::ByUser)?;
        draft = shown.read_with(cx, |fields, cx| fields.draft(cx));
        if !is_pushed {
            flow.turn_to(PUSH);
            match push(flow, cx, &plan.branch).await {
                Ok(()) => is_pushed = true,
                Err(Stop::Failed(failure)) if failure.problem == VcsProblem::Conflict => {
                    flow.source_control.update(cx, |it, _| {
                        if let Some(repo) = it.repository_mut(&flow.root) {
                            repo.unsent_request = Some((plan.branch.clone(), draft));
                        }
                    });
                    return Err(failure.into());
                }
                Err(Stop::Failed(failure)) if failure.problem != VcsProblem::Cancelled => {
                    problem = cx.update(|_, cx| reason_of(&failure, cx)).ok();
                }
                Err(_) => {}
            }
            flow.turn_to(CREATE);
            if !is_pushed {
                continue;
            }
        }
        let request = CreatePullRequest {
            title: draft.title.clone(),
            body: draft.body.clone(),
            head_branch: target.branch.clone(),
            head_repository: head_repository.clone(),
            base_branch: draft.base.clone(),
            draft: draft.is_draft,
        };
        match send(&plan.at, request, cx).await {
            Ok(made) => break made,
            Err(failure) => {
                let host = &plan.at.instance.host;
                problem = cx.update(|_, cx| explain(&failure, host, cx)).ok();
            }
        }
    };
    let _ = cx.update(|window, cx| {
        if let Some(pull_requests) = pull_requests(cx) {
            pull_requests.update(cx, |it, cx| it.read(&flow.root, cx));
        }
        let id = by_kind(
            plan.at.instance.kind,
            "source-control-pr-created",
            "source-control-mr-created",
        );
        let text = tr_args(cx, id, [("number", made.number.to_string().into())]);
        let title = tr(cx, "source-control-pull-requests-title");
        post_notice(cx, LogNoticeRequest::new(LogSeverity::Info, title, text));
        if let Some(shell) = command_window(Some(&*window), cx) {
            open_pull_request(&flow.root, made.number, shell, window, cx);
        }
    });
    Ok(())
}

async fn send(
    at: &Hosted,
    request: CreatePullRequest,
    cx: &mut AsyncWindowContext,
) -> Result<CreatedPullRequest, VcsFailure> {
    let accounts = cx
        .update(|_, cx| crate::accounts::accounts(cx))
        .ok()
        .flatten();
    let hosts = accounts.map(|it| it.read_with(cx, |it, _| it.hosts().clone()));
    let Some(hosts) = hosts else {
        let nobody = "Nobody is signed in to this site.";
        return Err(VcsFailure::new(VcsProblem::SignInNeeded, nobody));
    };
    let (client, repo) = (hosts.client(at.instance.clone()), at.repo.clone());
    let sent = cx.background_spawn(async move { client.create_pull_request(&repo, &request) });
    sent.await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_starts_from_the_commits_in_their_order() {
        let commit = |summary: &str| VcsCommit {
            commit: String::new(),
            summary: summary.to_owned(),
            author: String::new(),
            time: 0,
        };
        let (newest, first) = (commit("Typeset the signs"), commit("Time episode 2"));
        let one = Draft::of(std::slice::from_ref(&newest), "main".to_owned());
        assert_eq!((&*one.title, &*one.body), ("Typeset the signs", ""));
        let two = Draft::of(&[newest, first], "main".to_owned());
        assert_eq!(two.title, "Typeset the signs");
        assert_eq!(two.body, "- Time episode 2\n- Typeset the signs");
    }
}
