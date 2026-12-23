use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ListAlignment, ListState, ParentElement as _, Render, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, accesskit,
    div, px,
};
use gpui_component::input::TextareaState;
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ControlColours, FieldError, Tab, TabBar, rgba};
use hikari_shell::{
    CommandError, LocaleDirectionExt as _, TabView, ViewTabState, open_view_tab, panel_padding_px,
};
use hikari_vcs::hosts::client::RestHostClient;
use hikari_vcs::hosts::discussion::Discussion;
use hikari_vcs::hosts::overview::PullRequestRow;
use hikari_vcs::hosts::{CheckItem, GitHostClient as _, HostKind, HttpTransport, RemoteRepoRef};
use hikari_vcs::{VcsFailure, VcsProblem};
use serde_json::Value;

use super::super::explain;
use super::super::panel::PANEL_PULL_REQUESTS;
use super::super::service::{Hosted, PullRequests, pull_requests};
use super::files::Files;
use super::remark::prepare_words;
use super::review::{Draft, NO_SITE, leave_review};
use crate::accounts::accounts;
use crate::source_control::{
    NEXT_CHANGE, PREVIOUS_CHANGE, SourceControl, ask, column, direction, tr, tr_args, tr_name,
};

type Client = RestHostClient<Arc<dyn HttpTransport>>;

const GAP: f32 = 8.0;
const OVERDRAW: f32 = 600.0;
const MOST_LINES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Conversation,
    Files,
    Checks,
}

impl Section {
    const ALL: [Self; 3] = [Self::Conversation, Self::Files, Self::Checks];
}

/// A pull request's whole view (docs/ux/source-control.md).
pub(crate) struct PullRequestView {
    pub(super) pull_requests: Entity<PullRequests>,
    pub(super) source_control: Entity<SourceControl>,
    pub(super) root: PathBuf,
    pub(super) at: Hosted,
    /// As the lists have it, until the site answered.
    pub(super) request: PullRequestRow,
    /// What the lists said last. The lists and the pull request itself don't tell the same.
    listed: Option<PullRequestRow>,
    pub(super) about: Option<Rc<Discussion>>,
    /// The pull request with newer commits than the tab shows.
    newer: Option<(Discussion, Vec<CheckItem>)>,
    /// The user's review is out, and its comments show only with the newest commits.
    pub(super) wants_newest: bool,
    pub(super) checks: Vec<CheckItem>,
    pub(super) opened_in: WindowId,
    pub(super) section: Section,
    pub(super) files: Files,
    pub(super) events: ListState,
    pub(super) checks_scroll: ScrollHandle,
    pub(super) reply: Entity<TextareaState>,
    pub(super) summary: Entity<TextareaState>,
    /// The replies being written, by thread.
    pub(super) replies: HashMap<String, Entity<TextareaState>>,
    pub(super) drafts: Vec<Draft>,
    pub(super) next_draft: u64,
    /// The resolved threads that show whole.
    pub(super) unfolded: HashSet<String>,
    /// Why the last read failed.
    problem: Option<SharedString>,
    /// Why the last thing sent failed.
    unsent: Option<SharedString>,
    reading: Option<Task<()>>,
    pub(super) ai_review: Option<Task<()>>,
    sending: Option<Task<()>>,
    focus: FocusHandle,
    _watches: [Subscription; 3],
}

pub(crate) fn open_pull_request(
    root: &Path,
    number: u64,
    shell: WindowId,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(pull_requests) = pull_requests(cx) else {
        return;
    };
    let known = pull_requests.read(cx).lists(root).map(|lists| {
        let overview = lists.overview.as_ref();
        let request = overview.and_then(|it| it.row(number)).cloned();
        let request = request.unwrap_or_else(|| PullRequestRow::unread(number));
        (lists.at.clone(), request)
    });
    if let Some((at, request)) = known {
        let root = root.to_path_buf();
        let view = cx
            .new(|cx| PullRequestView::new(pull_requests, (root, at, request), shell, window, cx));
        open_view_tab(view, shell, cx);
    }
}

pub(super) fn text_area(
    lines: usize,
    hint: &'static str,
    window: &mut Window,
    cx: &mut Context<PullRequestView>,
) -> Entity<TextareaState> {
    let hint = tr(cx, hint);
    let state = cx.new(|cx| {
        let mut state = TextareaState::new(window, cx);
        state.set_auto_grow(lines, MOST_LINES, cx);
        state.set_placeholder(hint, window, cx);
        state
    });
    cx.observe(&state, |_, _, cx| cx.notify()).detach();
    state
}

impl PullRequestView {
    fn new(
        pull_requests: Entity<PullRequests>,
        (root, at, request): (PathBuf, Hosted, PullRequestRow),
        opened_in: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source_control = pull_requests.read(cx).source_control().clone();
        let mut this = Self {
            _watches: [
                cx.observe(&pull_requests, |this, _, cx| this.follow(cx)),
                cx.observe(&source_control, |_, _, cx| cx.notify()),
                cx.observe_self(|this, cx| {
                    if let Some(view) = &this.files.view {
                        view.update(cx, |_, cx| cx.notify());
                    }
                }),
            ],
            pull_requests,
            source_control,
            root,
            at,
            listed: Some(request.clone()),
            request,
            about: None,
            newer: None,
            wants_newest: false,
            checks: Vec::new(),
            opened_in,
            section: Section::Conversation,
            files: Files::default(),
            events: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            checks_scroll: ScrollHandle::new(),
            reply: text_area(3, "source-control-pr-write-comment", window, cx),
            summary: text_area(1, "source-control-pr-review-summary", window, cx),
            replies: HashMap::new(),
            drafts: Vec::new(),
            next_draft: 0,
            unfolded: HashSet::new(),
            problem: None,
            unsent: None,
            reading: None,
            ai_review: None,
            sending: None,
            focus: cx.focus_handle().tab_stop(true),
        };
        this.read(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let listed = self.pull_requests.read(cx).lists(&self.root);
        let Some(lists) = listed else {
            return;
        };
        let is_here = lists.at.repo == self.at.repo && lists.at.instance == self.at.instance;
        if !is_here {
            cx.notify();
            return;
        }
        let overview = lists.overview.as_ref();
        let row = overview.and_then(|it| it.row(self.request.number)).cloned();
        self.at = lists.at.clone();
        if row.is_some() && row != self.listed {
            self.listed = row;
            self.read(cx);
        }
        self.go_to_wanted_thread(cx);
        cx.notify();
    }

    pub(super) fn is_sending(&self) -> bool {
        self.sending.is_some()
    }

    fn ask_site<T: Send + 'static>(
        &self,
        cx: &App,
        question: impl FnOnce(&Client, &RemoteRepoRef) -> Result<T, VcsFailure> + Send + 'static,
    ) -> Task<Result<T, VcsFailure>> {
        let Some(accounts) = accounts(cx) else {
            let nobody = VcsFailure::new(VcsProblem::SignInNeeded, NO_SITE);
            return Task::ready(Err(nobody));
        };
        let client = accounts.read(cx).hosts().client(self.at.instance.clone());
        let repo = self.at.repo.clone();
        cx.background_spawn(async move { question(&client, &repo) })
    }

    pub(super) fn read(&mut self, cx: &mut Context<Self>) {
        let number = self.request.number;
        let numbers = self.numbers_url();
        let asked = self.ask_site(cx, move |client, repo| {
            let about = client.discussion(repo, number)?;
            prepare_words(&about, &numbers);
            let checks = client.checks(repo, &about.request.head_commit, Some(number));
            Ok((about, checks))
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match answer {
                    Ok((about, checks)) => this.take(about, checks, cx),
                    Err(failure) => this.show_problem(&failure, cx),
                }
            });
        }));
        cx.notify();
    }

    fn take(
        &mut self,
        about: Discussion,
        checks: Result<Vec<CheckItem>, VcsFailure>,
        cx: &mut Context<Self>,
    ) {
        self.problem = None;
        let checks = checks.unwrap_or_else(|failure| {
            self.show_problem(&failure, cx);
            Vec::new()
        });
        let waits = !self.wants_newest || self.is_reviewing();
        let shown = self.about.clone().filter(|_| waits);
        match shown.filter(|shown| about.has_to_wait(shown, self.is_reviewing())) {
            Some(shown) => {
                let on_shown = about.on_commits_of(&shown);
                self.show_request(on_shown, self.checks.clone(), cx);
                self.newer = Some((about, checks));
            }
            None => {
                self.wants_newest = false;
                self.show_request(about, checks, cx);
            }
        }
    }

    pub(super) fn is_reviewing(&self) -> bool {
        !self.drafts.is_empty() || self.ai_review.is_some()
    }

    fn show_newer(&mut self, cx: &mut Context<Self>) {
        if self.is_reviewing() {
            return;
        }
        if let Some((about, checks)) = self.newer.take() {
            self.show_request(about, checks, cx);
        }
    }

    fn show_request(&mut self, about: Discussion, checks: Vec<CheckItem>, cx: &mut Context<Self>) {
        self.newer = None;
        self.checks = checks;
        let commits = |about: &Discussion| {
            let request = &about.request;
            (request.head_commit.clone(), about.base_commit.clone())
        };
        let before = self.about.as_deref().map(commits);
        if before != Some(commits(&about)) {
            self.files.forget();
        }
        self.request = about.request.clone();
        self.about = Some(Rc::new(about));
        let top = self.events.logical_scroll_top();
        self.events.reset(self.conversation_len());
        self.events.scroll_to(top);
        self.find_outdated(cx);
        self.show_remarks(cx);
        self.go_to_wanted_thread(cx);
        cx.notify();
    }

    pub(super) fn show_problem(&mut self, failure: &VcsFailure, cx: &mut Context<Self>) {
        self.problem = Some(explain(failure, &self.at.instance.host, cx));
        cx.notify();
    }

    pub(super) fn send<T: Send + 'static>(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        what: impl FnOnce(&Client, &RemoteRepoRef) -> Result<T, VcsFailure> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.is_sending() {
            return;
        }
        let asked = self.ask_site(cx, what);
        self.unsent = None;
        self.sending = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = None;
                match answer {
                    Ok(answer) => {
                        then(this, answer, window, cx);
                        this.read(cx);
                        let (lists, root) = (this.pull_requests.clone(), this.root.clone());
                        lists.update(cx, |it, cx| it.read(&root, cx));
                    }
                    Err(failure) => {
                        this.show_unsent(&failure, cx);
                        if failure.problem == VcsProblem::TimedOut {
                            this.read(cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn show_unsent(&mut self, failure: &VcsFailure, cx: &App) {
        let host = &self.at.instance.host;
        self.unsent = Some(match failure.problem {
            VcsProblem::TimedOut => tr_name(cx, "source-control-pr-maybe-sent", host),
            _ => explain(failure, host, cx),
        });
    }

    fn newer_bar(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.newer.as_ref()?;
        let c = ControlColours::active(cx);
        let text = if self.is_reviewing() {
            tr(cx, "source-control-pr-new-commits-wait")
        } else {
            tr(cx, "source-control-pr-new-commits")
        };
        let show = (!self.is_reviewing()).then(|| {
            Button::new("show-newer", tr(cx, "source-control-pr-show-new-commits"))
                .on_click(cx.listener(|this, _, _, cx| this.show_newer(cx)))
        });
        Some(
            div()
                .id("newer-commits")
                .role(accesskit::Role::Status)
                .flex()
                .flex_row_for(direction(cx))
                .flex_shrink_0()
                .items_center()
                .gap(px(GAP))
                .p(panel_padding_px())
                .border_b_1()
                .border_color(rgba(c.line))
                .bg(rgba(c.raised))
                .child(div().flex_1().min_w_0().child(text))
                .children(show),
        )
    }

    fn name(&self) -> SharedString {
        let sign = match self.at.instance.kind {
            HostKind::GitHub | HostKind::Forgejo => '#',
            HostKind::GitLab => '!',
        };
        format!("{sign}{} {}", self.request.number, self.request.title).into()
    }

    fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        cx.notify();
    }
}

impl Focusable for PullRequestView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TabView for PullRequestView {
    fn tab_key(&self) -> SharedString {
        let (root, repo) = (self.root.display(), &self.at.repo);
        let number = self.request.number;
        format!(
            "pull-request:{root}:{}/{}:{number}",
            repo.host, repo.full_path
        )
        .into()
    }

    fn tab_state(&self, cx: &App) -> ViewTabState {
        let is_on_files = self.section == Section::Files;
        let changes = self.files.view.as_ref().filter(|_| is_on_files);
        let of_changes = changes.map(|view| view.read(cx).tab_state(cx).commands);
        ViewTabState {
            title: self.name(),
            icon: "pull-request",
            tooltip: Some(self.request.url.clone().into()),
            changed: self.has_unsent_text(cx),
            commands: of_changes.unwrap_or_default(),
            guide_panel: Some(PANEL_PULL_REQUESTS),
        }
    }

    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        cx.spawn_in(window, async move |_, cx| {
            ask(cx, |_, cx| leave_review(cx)).await.is_ok()
        })
    }

    fn run_command(
        &mut self,
        id: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, CommandError> {
        match (id, &self.files.view) {
            (NEXT_CHANGE | PREVIOUS_CHANGE, Some(view)) => {
                view.update(cx, |view, cx| view.run_command(id, args, window, cx))
            }
            _ => Err(CommandError::NoHandler(id.to_owned())),
        }
    }
}

impl Render for PullRequestView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.notice_trust(cx);
        if self.files.is_unread() && self.about.is_some() {
            cx.defer_in(window, |this, window, cx| this.read_files(window, cx));
        }
        let c = ControlColours::active(cx);
        let body = match self.section {
            Section::Conversation => self.conversation(window, cx),
            Section::Files => self.files(window, cx),
            Section::Checks => self.checks(window, cx),
        };
        let problems = [
            ("pull-request-unsent", &self.unsent),
            ("pull-request-problem", &self.problem),
        ];
        let problems = problems.into_iter().filter_map(|(id, problem)| {
            let shown = column().px(panel_padding_px()).pb(panel_padding_px());
            Some(shown.child(FieldError::new(id, problem.clone()?)))
        });
        let problems: Vec<Div> = problems.collect();
        let newer = self.newer_bar(cx);
        column()
            .id("pull-request")
            .role(accesskit::Role::Group)
            .aria_label(self.name())
            .track_focus(&self.focus)
            .size_full()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .text_align_for(direction(cx))
            .child(self.header(window, cx))
            .children(newer)
            .children(problems)
            .child(self.strip(cx))
            .child(body)
            .children(self.ai_review_bar(cx))
            .children(self.review_bar(cx))
    }
}

impl PullRequestView {
    fn strip(&self, cx: &mut Context<Self>) -> TabBar {
        let count = |id, count: Option<usize>| match count {
            Some(count) => tr_args(cx, id, [("count", count.into())]),
            None => tr_args(cx, id, [("count", "…".into())]),
        };
        let tabs = vec![
            Tab::new(tr(cx, "source-control-pr-conversation")),
            Tab::new(count("source-control-pr-files", self.files.count())),
            Tab::new(count(
                "source-control-pr-checks",
                self.about.as_ref().map(|_| self.checks.len()),
            )),
        ];
        let current = Section::ALL.iter().position(|it| *it == self.section);
        let view = cx.weak_entity();
        TabBar::new("pull-request-sections", tabs, current.unwrap_or(0))
            .aria_label(self.name())
            .on_select(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| this.show(Section::ALL[index], cx));
            })
    }
}
