use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, SystemNotification,
    Task,
};
use hikari_settings::WindowId;
use hikari_vcs::hosts::overview::{HeadBranch, Overview, PullRequestRow};
use hikari_vcs::hosts::{CheckStatus, HostInstance, HostKind, RemoteRepoRef, parse_remote_url};
use hikari_vcs::{RemoteInfo, RepoSnapshot, VcsFailure, VcsProblem};

use crate::accounts::Accounts;
use crate::source_control::{Repository, SourceControl, tr};

const BETWEEN_READS: Duration = Duration::from_secs(5 * 60);
const LEAST_BETWEEN_READS: Duration = Duration::from_secs(60);
/// How long a site that was asked too much is left alone.
pub(super) const PAUSE: Duration = Duration::from_secs(15 * 60);

/// The repository at a site that pull requests go to, and the user's account there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hosted {
    pub instance: HostInstance,
    pub repo: RemoteRepoRef,
    /// The remote's name in Git.
    pub remote: String,
    pub user: String,
    /// The current branch, if it is pushed there.
    pub head: Option<HeadBranch>,
}

/// Where a repository's pull requests are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whereabouts {
    NoRemote,
    /// The remote is a folder or another address that is no site.
    NotAtSite,
    UnknownSite(String),
    /// The credential store wasn't read yet.
    Asking,
    SignedOut(HostInstance),
    At(Box<Hosted>),
}

pub(crate) fn main_remote(snapshot: &RepoSnapshot) -> Option<&RemoteInfo> {
    let named = |name: &str| snapshot.remotes.iter().find(|remote| remote.name == name);
    named("upstream")
        .or_else(|| named("origin"))
        .or_else(|| snapshot.remotes.first())
}

fn pushed_head(snapshot: &RepoSnapshot, host: &str) -> Option<HeadBranch> {
    let branch = snapshot.branches.iter().find(|branch| branch.current)?;
    let upstream = &branch.upstream.as_ref()?.name;
    let (remote, name) = snapshot.remotes.iter().find_map(|remote| {
        let name = upstream.strip_prefix(&remote.name)?.strip_prefix('/')?;
        Some((remote, name))
    })?;
    let at = parse_remote_url(&remote.push_url).filter(|at| at.host == host)?;
    let mut remote_branches = snapshot.remote_branches.iter();
    let pushed = remote_branches.find(|branch| branch.name == *upstream);
    Some(HeadBranch {
        repository: at.full_path,
        name: name.to_owned(),
        commit: pushed
            .map_or(&branch.commit, |pushed| &pushed.commit)
            .clone(),
    })
}

pub(crate) fn whereabouts(repo: &Repository, accounts: &Accounts) -> Whereabouts {
    let Some(snapshot) = &repo.snapshot else {
        return Whereabouts::Asking;
    };
    let Some(remote) = main_remote(snapshot) else {
        return Whereabouts::NoRemote;
    };
    let Some((at, _)) = accounts.hosts().find(&remote.fetch_url) else {
        return Whereabouts::NotAtSite;
    };
    let Some(site) = accounts.site(&at.host) else {
        return Whereabouts::UnknownSite(at.host);
    };
    let instance = site.instance.clone();
    match (&site.account, site.user()) {
        (None, _) => Whereabouts::Asking,
        (_, None) => Whereabouts::SignedOut(instance),
        (_, Some(user)) => Whereabouts::At(Box::new(Hosted {
            instance,
            head: pushed_head(snapshot, &at.host),
            repo: at,
            remote: remote.name.clone(),
            user: user.to_owned(),
        })),
    }
}

/// What is known about one repository's pull requests.
pub struct Lists {
    pub at: Hosted,
    /// `None` until the site answered once.
    pub overview: Option<Rc<Overview>>,
    /// Why the last read failed.
    pub problem: Option<VcsFailure>,
    /// The last one with its checks and reviews.
    complete: Option<Rc<Overview>>,
    paused_until: Option<Instant>,
    pages: usize,
    reading: Option<Task<()>>,
    read_at: Option<Instant>,
}

impl Lists {
    fn new(at: Hosted) -> Self {
        Self {
            at,
            overview: None,
            problem: None,
            complete: None,
            paused_until: None,
            pages: 1,
            reading: None,
            read_at: None,
        }
    }

    fn is_paused(&self) -> bool {
        self.paused_until
            .is_some_and(|until| until > Instant::now())
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// The pull request of the current branch.
    pub fn of_branch(&self) -> Option<&PullRequestRow> {
        let overview = self.overview.as_ref()?;
        overview.row(overview.branch?)
    }
}

/// The pull requests of every open repository whose site the user is signed in to.
pub struct PullRequests {
    source_control: Entity<SourceControl>,
    accounts: Entity<Accounts>,
    lists: HashMap<PathBuf, Lists>,
    notifies: bool,
    /// The review thread that a pull request's tab should show next.
    wanted_thread: Option<(PathBuf, u64, String)>,
    _reading_again: Task<()>,
    _subscriptions: [Subscription; 2],
}

/// The app's [`PullRequests`].
#[derive(Clone)]
pub struct PullRequestsHandle(pub Entity<PullRequests>);

impl Global for PullRequestsHandle {}

/// The pull requests of the repository at this path aren't as they were read before.
pub struct PullRequestsChanged(pub PathBuf);

impl EventEmitter<PullRequestsChanged> for PullRequests {}

pub(crate) fn pull_requests(cx: &App) -> Option<Entity<PullRequests>> {
    cx.try_global::<PullRequestsHandle>().map(|it| it.0.clone())
}

impl PullRequests {
    pub fn new(
        source_control: Entity<SourceControl>,
        accounts: Entity<Accounts>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&source_control, |this, _, cx| this.follow(cx)),
            cx.observe(&accounts, |this, _, cx| this.follow(cx)),
        ];
        let reading_again = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BETWEEN_READS).await;
                if this.update(cx, |it, cx| it.read_all(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            source_control,
            accounts,
            lists: HashMap::new(),
            notifies: false,
            wanted_thread: None,
            _reading_again: reading_again,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn source_control(&self) -> &Entity<SourceControl> {
        &self.source_control
    }

    /// Whether new ones that wait for the user's review show a desktop notification.
    pub fn set_notifies(&mut self, notifies: bool) {
        self.notifies = notifies;
    }

    pub(crate) fn want_thread(
        &mut self,
        root: PathBuf,
        number: u64,
        thread: String,
        cx: &mut Context<Self>,
    ) {
        self.wanted_thread = Some((root, number, thread));
        cx.notify();
    }

    pub(crate) fn wanted_thread(&self, root: &Path, number: u64) -> Option<&str> {
        let (at, on, thread) = self.wanted_thread.as_ref()?;
        (at == root && *on == number).then_some(thread)
    }

    pub(crate) fn forget_wanted_thread(&mut self) {
        self.wanted_thread = None;
    }

    pub fn whereabouts(&self, root: &Path, cx: &App) -> Option<Whereabouts> {
        let repo = self.source_control.read(cx).repository(root)?;
        Some(whereabouts(repo, self.accounts.read(cx)))
    }

    pub fn lists(&self, root: &Path) -> Option<&Lists> {
        self.lists.get(root)
    }

    /// The lists of the current repository of `shell`.
    pub fn current(&self, shell: WindowId, cx: &App) -> Option<&Lists> {
        self.lists(&self.source_control.read(cx).current(shell)?.root)
    }

    /// What kind of site the current repository of `shell` is at.
    pub(crate) fn site_kind(&self, shell: WindowId, cx: &App) -> Option<HostKind> {
        Some(self.current(shell, cx)?.at.instance.kind)
    }

    /// How many wait for the user's review in the current repository of `shell`.
    pub fn waiting(&self, shell: WindowId, cx: &App) -> usize {
        let overview = self.current(shell, cx).and_then(|it| it.overview.as_ref());
        overview.map_or(0, |overview| overview.waiting.len())
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let mut is_unread = false;
        let mut open: HashMap<PathBuf, Hosted> = HashMap::new();
        let accounts = self.accounts.read(cx);
        for repo in self.source_control.read(cx).repositories() {
            match whereabouts(repo, accounts) {
                Whereabouts::At(at) => {
                    open.insert(repo.root.clone(), *at);
                }
                Whereabouts::Asking => is_unread |= repo.snapshot.is_some(),
                _ => {}
            }
        }
        if is_unread {
            let accounts = self.accounts.clone();
            cx.defer(move |cx| accounts.update(cx, |it, cx| it.read_new(cx)));
        }
        let before = self.lists.len();
        self.lists.retain(|root, _| open.contains_key(root));
        let mut has_changed = self.lists.len() != before;
        for (root, at) in open {
            match self.lists.get_mut(&root) {
                Some(lists) if lists.at == at => continue,
                Some(lists) => {
                    let is_same_account = lists.at.repo == at.repo && lists.at.user == at.user;
                    if is_same_account {
                        lists.at = at;
                    } else {
                        *lists = Lists::new(at);
                    }
                }
                None => {
                    self.lists.insert(root.clone(), Lists::new(at));
                }
            }
            self.read(&root, cx);
            has_changed = true;
        }
        if has_changed {
            cx.notify();
        }
    }

    fn read_all(&mut self, cx: &mut Context<Self>) {
        let due = self.lists.iter().filter(|(_, lists)| !lists.is_paused());
        for root in due.map(|(root, _)| root.clone()).collect::<Vec<_>>() {
            self.read(&root, cx);
        }
    }

    /// Asks the sites again when the user comes back to the app.
    pub fn app_got_focus(&mut self, cx: &mut Context<Self>) {
        let is_old = |lists: &Lists| {
            let read_at = lists.read_at;
            !lists.is_paused() && read_at.is_none_or(|at| at.elapsed() >= LEAST_BETWEEN_READS)
        };
        let old = self.lists.iter().filter(|(_, lists)| is_old(lists));
        let old: Vec<PathBuf> = old.map(|(root, _)| root.clone()).collect();
        for root in old {
            self.read(&root, cx);
        }
    }

    pub fn show_more(&mut self, root: &Path, cx: &mut Context<Self>) {
        if let Some(lists) = self.lists.get_mut(root) {
            lists.pages += 1;
            self.read(root, cx);
        }
    }

    /// Asks the site for the lists of the repository at `root`.
    pub fn read(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(lists) = self.lists.get_mut(root) else {
            return;
        };
        let (at, pages) = (lists.at.clone(), lists.pages);
        let before = lists.complete.clone();
        let hosts = self.accounts.read(cx).hosts().clone();
        let root = root.to_path_buf();
        lists.read_at = Some(Instant::now());
        lists.reading = Some(cx.spawn(async move |this, cx| {
            let needs_more = at.instance.needs_completing();
            let (client, asked) = (hosts.client(at.instance.clone()), at.clone());
            let read = cx.background_spawn(async move {
                client.overview(&asked.repo, asked.head.as_ref(), pages)
            });
            let read = read.await;
            let first = read.as_ref().ok().filter(|_| needs_more).cloned();
            let took = this.update(cx, |this, cx| {
                this.take(&root, read.map(Rc::new), needs_more, cx);
            });
            let (Some(mut overview), Ok(())) = (first, took) else {
                return;
            };
            let known = before.as_deref().cloned();
            let completed = cx.background_spawn(async move {
                let client = hosts.client(at.instance);
                client.complete(&at.repo, &mut overview, known.as_ref())?;
                Ok(overview)
            });
            let completed: Result<Overview, VcsFailure> = completed.await;
            let _ = this.update(cx, |this, cx| {
                this.take(&root, completed.map(Rc::new), false, cx);
            });
        }));
        cx.notify();
    }

    fn take(
        &mut self,
        root: &Path,
        read: Result<Rc<Overview>, VcsFailure>,
        is_going_on: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(lists) = self.lists.get_mut(root) else {
            return;
        };
        if !is_going_on {
            lists.reading = None;
        }
        match read {
            Ok(mut overview) => {
                if !is_going_on {
                    lists.complete = Some(overview.clone());
                } else if let Some(known) = &lists.complete {
                    Rc::make_mut(&mut overview).carry(known);
                }
                let before = lists.overview.replace(overview.clone());
                if before.as_ref() != Some(&overview) {
                    cx.emit(PullRequestsChanged(root.to_path_buf()));
                }
                lists.problem = None;
                if let Some(before) = before.filter(|_| self.notifies) {
                    for (title, row) in news(&before, &overview) {
                        notify(title, row, cx);
                    }
                }
            }
            Err(problem) => {
                if problem.problem == VcsProblem::TooManyRequests {
                    lists.paused_until = Some(Instant::now() + PAUSE);
                }
                lists.problem = Some(problem);
            }
        }
        cx.notify();
    }
}

fn news<'a>(before: &Overview, now: &'a Overview) -> Vec<(&'static str, &'a PullRequestRow)> {
    let is_new = |number: &&u64| !before.waiting.contains(number);
    let asked = now.waiting.iter().filter(is_new);
    let asked = asked.filter_map(|number| now.row(*number));
    let mut news: Vec<_> = asked
        .map(|row| ("source-control-pr-asks-for-review", row))
        .collect();
    let mine = now.branch.and_then(|number| now.row(number));
    if let Some(row) = mine
        && let Some(known) = before.row(row.number)
        && known.checks == Some(CheckStatus::Running)
    {
        match row.checks {
            Some(CheckStatus::Passed) => news.push(("source-control-checks-passed", row)),
            Some(CheckStatus::Failed) => news.push(("source-control-checks-failed", row)),
            _ => {}
        }
    }
    news
}

fn notify(title: &'static str, row: &PullRequestRow, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: row.url.clone().into(),
        title: tr(cx, title),
        body: format!("{} #{}", row.title, row.number).into(),
        actions: Vec::new(),
    });
}
