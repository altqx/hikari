use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures::channel::{mpsc, oneshot};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use hikari_accounts::github_clone::{
    GitHubCloneAskpass, GitHubCloneClient, is_github_https_clone_url,
};
use hikari_document::DocumentId;
use hikari_settings::WindowId;
use hikari_shell::{LogNoticeRequest, LogSeverity, post_notice};
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::{
    ChangeGroups, ChangedFile, Compared, GitEngine, GitPlace, GitProgress, GitVersion, JobId,
    RepoEvent, RepoLocation, RepoSession, RepoSnapshot, SideBar, TrustMode, VcsFailure, VcsProblem,
    watch_for_repository,
};

use super::app::{SourceControlApp, UnsavedDocument};
use super::changes::{ChangesView, ShownFile};
use super::create_pull_request::Draft;
use super::places::{Around, Found, KnownFolder, Place, Tab, real_path};
use super::sign_in::{Answers, PromptSender, with_prompts};
use super::sync::is_sync;
use super::text::tr;

const SHOW_JOB_AFTER: Duration = Duration::from_millis(400);
const BETWEEN_FETCHES: Duration = Duration::from_secs(5 * 60);
const LEAST_BETWEEN_FETCHES: Duration = Duration::from_secs(60);

pub(super) struct CloneRequest {
    pub address: String,
    pub dest: PathBuf,
    pub allow_github_clone_app: bool,
}

#[derive(Clone)]
pub struct SourceControlHandle(pub Entity<SourceControl>);

impl Global for SourceControlHandle {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitState {
    Checking,
    Ready(GitVersion),
    TooOld(GitVersion),
    Missing,
}

#[derive(Debug, Clone)]
pub struct RunningJob {
    id: JobId,
    pub doing: &'static str,
    pub progress: Option<GitProgress>,
    started: Option<Instant>,
    /// The open documents whose files the job removed.
    removed: Arc<Mutex<Vec<DocumentId>>>,
}

pub struct Repository {
    pub root: PathBuf,
    pub is_submodule: bool,
    pub trust: TrustMode,
    pub snapshot: Option<RepoSnapshot>,
    pub groups: ChangeGroups,
    pub cannot_read: Option<VcsFailure>,
    /// Changes made by other programs show only after a refresh.
    pub is_unwatched: bool,
    /// The commit message being written.
    pub message: String,
    /// The AI at work on the message.
    writing_message: Option<Task<()>>,
    /// Something is under way that no other change may cross, such as a commit or a switch.
    pub(super) busy: Arc<AtomicBool>,
    /// Where it was just published to, which the snapshot may not show yet.
    published_to: Option<String>,
    /// The branch and texts of a pull request whose push met a conflict.
    pub(super) unsent_request: Option<(String, Draft)>,
    jobs: Vec<RunningJob>,
    session: RepoSession,
    _events: Task<()>,
}

fn locked(removed: &Mutex<Vec<DocumentId>>) -> MutexGuard<'_, Vec<DocumentId>> {
    removed.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Repository {
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn is_writing_message(&self) -> bool {
        self.writing_message.is_some()
    }

    pub fn name(&self) -> String {
        let name = self.root.file_name().unwrap_or(self.root.as_os_str());
        name.to_string_lossy().into_owned()
    }

    pub fn side_bar(&self) -> Option<SideBar<'_>> {
        Some(SideBar {
            snapshot: self.snapshot.as_ref()?,
            groups: &self.groups,
            trust: self.trust,
        })
    }

    /// The current branch, unless HEAD is detached.
    pub fn branch(&self) -> Option<&str> {
        let head = self.snapshot.as_ref()?.status.branch.head.as_deref();
        head.filter(|head| *head != "(detached)")
    }

    /// The branch, or the short commit of a detached HEAD.
    pub fn head(&self) -> Option<String> {
        let branch = &self.snapshot.as_ref()?.status.branch;
        match (&branch.head, &branch.oid) {
            (Some(head), _) if head != "(detached)" => Some(head.clone()),
            (_, Some(commit)) => Some(commit.chars().take(7).collect()),
            _ => None,
        }
    }

    pub(super) fn addresses(&self) -> Vec<String> {
        let remotes = self.snapshot.iter().flat_map(|it| &it.remotes);
        remotes
            .flat_map(|remote| [remote.fetch_url.clone(), remote.push_url.clone()])
            .chain(self.published_to.clone())
            .collect()
    }

    pub(super) fn staged_from(&self, path: &str) -> Option<&str> {
        let mut entries = self.snapshot.as_ref()?.status.entries.iter();
        let entry = entries.find(|entry| entry.path == path)?;
        entry.orig_path.as_deref()
    }

    /// A fetch, pull or push is at work.
    pub fn is_syncing(&self) -> bool {
        self.jobs.iter().any(|job| is_sync(job.doing))
    }

    /// The job at work, once it has run long enough to be worth showing.
    pub fn slow_job(&self) -> Option<&RunningJob> {
        self.jobs.iter().find(|job| {
            job.started
                .is_some_and(|started| started.elapsed() >= SHOW_JOB_AFTER)
        })
    }
}

/// Every window's repositories and the Git jobs that run in them. Windows on one repository share
/// it, with its commit message.
pub struct SourceControl {
    app: Rc<dyn SourceControlApp>,
    engine: GitEngine,
    git: GitState,
    git_place: Option<GitPlace>,
    repositories: Vec<Repository>,
    places: BTreeMap<WindowId, Place>,
    /// `None` while a folder is being looked up.
    folders: HashMap<PathBuf, Option<KnownFolder>>,
    /// Wide repositories the user chose to open.
    chosen: HashSet<PathBuf>,
    /// The commit messages of repositories that aren't open.
    drafts: HashMap<PathBuf, String>,
    is_used: bool,
    finders: Vec<oneshot::Sender<()>>,
    /// Watches folders without a repository, which `git init` could make one.
    waiting: BTreeMap<PathBuf, Task<()>>,
    _check: Task<()>,
    hosts: Option<Hosts>,
    github_clone: Option<Arc<GitHubCloneClient>>,
    github_account_login: Option<String>,
    /// The sites where the user answers Git instead of signing in, until HikariSub closes.
    password_sites: HashSet<String>,
    /// `None` while the user fetches by hand.
    fetching: Option<Task<()>>,
    last_fetch: Option<Instant>,
}

/// The repository at this path was read again, so its files may have changed.
pub(super) struct RepositoryChecked(pub PathBuf);

impl EventEmitter<RepositoryChecked> for SourceControl {}

/// The status, the branches or the last commit of the repository at this path changed.
pub struct RepositoryChanged(pub PathBuf);

impl EventEmitter<RepositoryChanged> for SourceControl {}

impl SourceControl {
    pub fn new(app: Rc<dyn SourceControlApp>, engine: GitEngine, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            app,
            engine,
            git: GitState::Checking,
            git_place: None,
            repositories: Vec::new(),
            places: BTreeMap::new(),
            folders: HashMap::new(),
            chosen: HashSet::new(),
            drafts: HashMap::new(),
            is_used: false,
            finders: Vec::new(),
            waiting: BTreeMap::new(),
            _check: Task::ready(()),
            hosts: None,
            github_clone: None,
            github_account_login: None,
            password_sites: HashSet::new(),
            fetching: None,
            last_fetch: None,
        };
        this.check_git(cx);
        this
    }

    /// Git gets the user's accounts at these sites when it asks for a sign-in.
    pub fn set_hosts(&mut self, hosts: Hosts) {
        self.hosts = Some(hosts);
    }

    /// Sets the read-only HikariSub GitHub Clone App client used for interactive GitHub clones.
    pub fn set_github_clone(&mut self, client: Arc<GitHubCloneClient>) {
        self.github_clone = Some(client);
    }

    /// Updates the signed-in HikariSub account's GitHub login (or `None` when signed out).
    pub fn set_github_account(&mut self, login: Option<String>, cx: &mut Context<Self>) {
        if self.github_account_login != login {
            self.github_account_login = login;
            cx.notify();
        }
    }

    pub fn github_clone(&self) -> Option<Arc<GitHubCloneClient>> {
        self.github_clone.clone()
    }

    pub fn github_account_login(&self) -> Option<&str> {
        self.github_account_login.as_deref()
    }

    pub(super) fn hosts(&self) -> Option<Hosts> {
        self.hosts.clone()
    }

    pub(super) fn uses_password_at(&self, host: &str) -> bool {
        self.password_sites.contains(host)
    }

    pub(super) fn use_password_at(&mut self, host: String) {
        self.password_sites.insert(host);
    }

    pub fn app(&self) -> Rc<dyn SourceControlApp> {
        Rc::clone(&self.app)
    }

    pub fn git(&self) -> &GitState {
        &self.git
    }

    /// Where the Git is that [`Self::git`] tells about.
    pub fn git_place(&self) -> Option<&GitPlace> {
        self.git_place.as_ref()
    }

    pub fn windows(&self) -> impl Iterator<Item = WindowId> {
        self.places.keys().copied()
    }

    pub fn has_project(&self, window: WindowId) -> bool {
        let place = self.places.get(&window);
        place.is_some_and(|place| place.project.is_some())
    }

    pub(super) fn is_searching(&self, window: WindowId) -> bool {
        self.has_project(window) && self.folder(window).is_none()
    }

    pub(super) fn folder(&self, window: WindowId) -> Option<&Path> {
        let found = self.places.get(&window)?.found.as_ref()?;
        Some(&found.folder)
    }

    /// `path`, a real path, as the Project of `window` names it.
    pub(super) fn in_project(&self, window: WindowId, path: &Path) -> Option<PathBuf> {
        let place = self.places.get(&window)?;
        let inside = path.strip_prefix(&place.found.as_ref()?.folder).ok()?;
        Some(place.project.as_ref()?.join(inside))
    }

    pub fn repositories_in(&self, window: WindowId) -> impl Iterator<Item = &Repository> {
        let roots = self.places.get(&window).map(|place| &place.roots);
        let roots = roots.into_iter().flatten();
        roots.filter_map(|root| self.repository(root))
    }

    pub fn repositories(&self) -> &[Repository] {
        &self.repositories
    }

    pub fn repository(&self, root: &Path) -> Option<&Repository> {
        self.repositories.iter().find(|repo| repo.root == root)
    }

    pub(super) fn repository_mut(&mut self, root: &Path) -> Option<&mut Repository> {
        self.repositories.iter_mut().find(|repo| repo.root == root)
    }

    /// The one picked in `window`'s side bar, else the one of its current tab's document.
    pub fn current(&self, window: WindowId) -> Option<&Repository> {
        let place = self.places.get(&window)?;
        let of_tab = || {
            let around = self.around(place.current_tab()?)?;
            Some(&around.location.root)
        };
        let open = |root: &&PathBuf| place.roots.contains(root);
        let root = place.picked.as_ref().filter(open);
        let root = root
            .or_else(|| of_tab().filter(open))
            .or_else(|| place.roots.first())?;
        self.repository(root)
    }

    pub(crate) fn file_of(&self, document: DocumentId) -> Option<(&Repository, String)> {
        let mut tabs = self.places.values().flat_map(|place| &place.tabs);
        self.file_of_tab(tabs.find(|tab| tab.document == document)?)
    }

    pub(super) fn file_at(&self, path: &Path) -> Option<(&Repository, String)> {
        let mut tabs = self.places.values().flat_map(|place| &place.tabs);
        self.file_of_tab(tabs.find(|tab| tab.path == path)?)
    }

    fn file_of_tab(&self, tab: &Tab) -> Option<(&Repository, String)> {
        let folder = self.known_folder(tab)?;
        let repo = self.repository(&folder.around.as_ref()?.location.root)?;
        let file = folder.real.join(tab.path.file_name()?);
        let parts = file.strip_prefix(&repo.root).ok()?.components();
        let parts: Vec<_> = parts
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        Some((repo, parts.join("/")))
    }

    pub(super) fn changes_of_document(&self, window: WindowId) -> Option<ShownFile> {
        let tab = self.places.get(&window)?.current_tab()?;
        let (repo, path) = self.file_of_tab(tab)?;
        let is_in = |files: &[ChangedFile]| files.iter().any(|file| file.path == path);
        let compared = if is_in(&repo.groups.changes) {
            Compared::WorkingTree
        } else if is_in(&repo.groups.staged) {
            Compared::Staged
        } else {
            return None;
        };
        Some(ShownFile::of_change(repo, &path, compared))
    }

    pub(super) fn changes_tab(&self, window: WindowId) -> Option<Entity<ChangesView>> {
        self.places.get(&window)?.changes.as_ref()?.upgrade()
    }

    pub(super) fn set_changes_tab(&mut self, window: WindowId, view: &Entity<ChangesView>) {
        self.places.entry(window).or_default().changes = Some(view.downgrade());
    }

    fn known_folder(&self, tab: &Tab) -> Option<&KnownFolder> {
        self.folders.get(tab.path.parent()?)?.as_ref()
    }

    fn around(&self, tab: &Tab) -> Option<&Around> {
        self.known_folder(tab)?.around.as_ref()
    }

    /// The document of an open tab of the file at `path`, one in `window` first.
    pub fn document_at(&self, window: WindowId, path: &Path) -> Option<DocumentId> {
        let is_there = |tab: &&Tab| {
            let real = || Some(self.known_folder(tab)?.real.join(tab.path.file_name()?));
            tab.path == path || real().is_some_and(|real| real == path)
        };
        let here = self.places.get(&window).into_iter();
        let mut tabs = here
            .chain(self.places.values())
            .flat_map(|place| &place.tabs);
        tabs.find(is_there).map(|tab| tab.document)
    }

    pub fn pick(&mut self, window: WindowId, root: &Path, cx: &mut Context<Self>) {
        self.places.entry(window).or_default().picked = Some(root.to_path_buf());
        cx.notify();
    }

    pub fn set_message(&mut self, root: &Path, message: String, cx: &mut Context<Self>) {
        if let Some(repo) = self.repository_mut(root)
            && repo.message != message
        {
            repo.message = message;
            cx.notify();
        }
    }

    pub(super) fn set_writing_message(
        &mut self,
        root: &Path,
        writing: Task<()>,
        cx: &mut Context<Self>,
    ) {
        if let Some(repo) = self.repository_mut(root) {
            repo.writing_message = Some(writing);
            cx.notify();
        }
    }

    pub(super) fn stop_writing_message(&mut self, root: &Path, cx: &mut Context<Self>) -> bool {
        let writing = self
            .repository_mut(root)
            .and_then(|repo| repo.writing_message.take());
        cx.notify();
        writing.is_some()
    }

    /// Uses the Git at `path`, or finds one when it is `None`.
    pub fn set_git_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.engine.set_git(path);
        self.check_git(cx);
    }

    pub fn check_git(&mut self, cx: &mut Context<Self>) {
        let mut engine = self.engine.clone();
        let checked = cx.background_spawn(async move {
            let git = match engine.choose_git() {
                Ok(version) => GitState::Ready(version),
                Err(failure) if failure.problem == VcsProblem::GitTooOld => {
                    match engine.installed_version() {
                        Ok(version) => GitState::TooOld(version),
                        Err(_) => GitState::Missing,
                    }
                }
                Err(_) => GitState::Missing,
            };
            let place = engine.git_place();
            (engine, git, place)
        });
        self._check = cx.spawn(async move |this, cx| {
            let (engine, git, place) = checked.await;
            let _ = this.update(cx, |this, cx| {
                this.engine = engine;
                this.git = git;
                this.git_place = place;
                this.update_engines(cx);
                this.search_all(cx);
                this.answer_finders();
                cx.notify();
            });
        });
    }

    /// Runs Git with each folder's trust as it is now.
    pub fn update_engines(&mut self, cx: &mut Context<Self>) {
        for index in 0..self.repositories.len() {
            let root = self.repositories[index].root.clone();
            let engine = self.engine_for(&root, cx);
            let repo = &mut self.repositories[index];
            repo.trust = engine.trust();
            repo.session.set_engine(engine);
        }
        cx.notify();
    }

    /// Fetches every few minutes from now on, or no longer.
    pub fn set_fetches_by_itself(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.fetching = is_on.then(|| {
            cx.spawn(async move |this, cx| {
                while this.update(cx, |it, _| it.fetch_quietly()).is_ok() {
                    cx.background_executor().timer(BETWEEN_FETCHES).await;
                }
            })
        });
    }

    /// Fetches when the user comes back to the app, if it fetches by itself.
    pub fn app_got_focus(&mut self) {
        let is_recent = |at: Instant| at.elapsed() < LEAST_BETWEEN_FETCHES;
        if self.fetching.is_some() && !self.last_fetch.is_some_and(is_recent) {
            self.fetch_quietly();
        }
    }

    fn fetch_quietly(&mut self) {
        self.last_fetch = Some(Instant::now());
        for repo in &self.repositories {
            let can_fetch = repo.side_bar().is_some_and(|bar| bar.can_fetch());
            if can_fetch && !repo.is_busy() && repo.jobs.is_empty() {
                let answers = Answers {
                    helper: self.app.askpass_helper(),
                    accounts: self.hosts.clone().map(|hosts| (hosts, repo.addresses())),
                    github_clone: None,
                    user: None,
                };
                repo.session.run(move |git, root| {
                    with_prompts(git, root, answers, |git| git.fetch_in_background(root))
                });
            }
        }
    }

    pub fn refresh(&self, window: WindowId) {
        if let Some(repo) = self.current(window) {
            repo.session.refresh();
        }
    }

    pub fn untrusted_git(&self) -> GitEngine {
        let mut engine = self.engine.clone();
        engine.set_trust(TrustMode::Untrusted);
        engine
    }

    pub(crate) fn engine_for(&self, root: &Path, cx: &App) -> GitEngine {
        let mut engine = self.engine.clone();
        engine.set_trust(if self.app.is_trusted(root, cx) {
            TrustMode::Trusted
        } else {
            TrustMode::Untrusted
        });
        engine
    }

    /// Shows the repositories in `window`'s Project folder.
    pub fn set_project(
        &mut self,
        window: WindowId,
        project: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let place = self.places.entry(window).or_default();
        if place.project != project {
            place.project = project;
            place.found = None;
            place.picked = None;
            self.search(window, cx);
        }
    }

    /// `window`'s tabs, whose files can lie outside the Project folder, and the current one.
    pub fn set_tabs(
        &mut self,
        window: WindowId,
        tabs: Vec<Tab>,
        current: Option<DocumentId>,
        cx: &mut Context<Self>,
    ) {
        let place = self.places.entry(window).or_default();
        if place.current != current {
            place.current = current;
            place.picked = None;
            cx.notify();
        }
        if place.tabs != tabs {
            place.tabs = tabs;
            let mut new = self.tab_folders();
            new.retain(|folder| !self.folders.contains_key(folder));
            self.look_up(new, cx);
            self.open_and_close_repositories(cx);
        } else {
            self.wait_for_repositories(cx);
        }
    }

    fn tab_folders(&self) -> BTreeSet<PathBuf> {
        let tabs = self.places.values().flat_map(|place| &place.tabs);
        let folders = tabs.filter_map(|tab| tab.path.parent());
        folders.map(Path::to_path_buf).collect()
    }

    fn look_up(&mut self, folders: BTreeSet<PathBuf>, cx: &mut Context<Self>) {
        if folders.is_empty() {
            return;
        }
        for folder in &folders {
            self.folders.entry(folder.clone()).or_default();
        }
        let read = cx.background_spawn(async move {
            let known = |folder: PathBuf| (KnownFolder::read(&folder), folder);
            folders.into_iter().map(known).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                for (known, folder) in read {
                    this.folders.insert(folder, Some(known));
                }
                this.open_and_close_repositories(cx);
            });
        })
        .detach();
    }

    /// Looks for repositories again, which may have come or gone since the last search.
    pub fn search_all(&mut self, cx: &mut Context<Self>) {
        let in_use = self.tab_folders();
        self.folders.retain(|folder, _| in_use.contains(folder));
        self.look_up(in_use, cx);
        let windows: Vec<WindowId> = self.places.keys().copied().collect();
        for window in windows {
            self.search(window, cx);
        }
    }

    fn search(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let is_ready = matches!(self.git, GitState::Ready(_));
        let engine = self.engine.clone();
        let Some(place) = self.places.get_mut(&window) else {
            return;
        };
        let Some(project) = place.project.clone().filter(|_| is_ready) else {
            place.search = Task::ready(());
            place.found = None;
            self.open_and_close_repositories(cx);
            return;
        };
        let searched = cx.background_spawn(async move { Found::read(&engine, &project) });
        place.search = cx.spawn(async move |this, cx| {
            let found = searched.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(place) = this.places.get_mut(&window) {
                    place.found = Some(found);
                }
                this.open_and_close_repositories(cx);
            });
        });
    }

    pub(super) fn is_used(&self) -> bool {
        self.is_used
    }

    /// Finds the repositories of files outside a Project too, from now on.
    pub fn begin_use(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.is_used, true) {
            self.open_and_close_repositories(cx);
        }
    }

    /// Resolves once the repositories of all open files and folders are open.
    pub(super) fn find_repositories(&mut self, cx: &mut Context<Self>) -> oneshot::Receiver<()> {
        self.begin_use(cx);
        let (found, finder) = oneshot::channel();
        self.finders.push(found);
        self.answer_finders();
        finder
    }

    fn answer_finders(&mut self) {
        let is_finding = match self.git {
            GitState::Checking => true,
            GitState::Ready(_) => {
                let is_unread =
                    |folder: &PathBuf| self.folders.get(folder).is_none_or(Option::is_none);
                self.tab_folders().iter().any(is_unread)
                    || self.places.keys().any(|window| self.is_searching(*window))
            }
            GitState::TooOld(_) | GitState::Missing => false,
        };
        if !is_finding {
            for finder in self.finders.drain(..) {
                let _ = finder.send(());
            }
        }
    }

    pub(super) fn offered(&self, window: WindowId) -> Option<&Path> {
        let place = self.places.get(&window)?;
        let around_project = place.found.as_ref().and_then(|found| found.around.as_ref());
        let around_tab = place.current_tab().and_then(|tab| self.around(tab));
        let offered = around_project.or(around_tab)?;
        offered.is_too_wide.then_some(&*offered.location.root)
    }

    pub(super) fn open_offered(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.chosen.insert(root);
        self.open_and_close_repositories(cx);
    }

    fn wanted_in(&self, place: &Place) -> Vec<RepoLocation> {
        let found = place.found.as_ref();
        let mut wanted = found.map_or_else(Vec::new, |found| found.inside.clone());
        let around_project = found.and_then(|found| found.around.as_ref());
        let tabs = place.tabs.iter().filter(|_| self.is_used);
        let around_tabs = tabs.filter_map(|tab| self.around(tab));
        for around in around_project.into_iter().chain(around_tabs) {
            let may_open = !around.is_too_wide || self.chosen.contains(&around.location.root);
            if may_open && !wanted.contains(&around.location) {
                wanted.push(around.location.clone());
            }
        }
        wanted
    }

    fn open_and_close_repositories(&mut self, cx: &mut Context<Self>) {
        let is_ready = matches!(self.git, GitState::Ready(_));
        self.places.retain(|_, place| !place.is_empty());
        let mut wanted: Vec<RepoLocation> = Vec::new();
        for window in self.places.keys().copied().collect::<Vec<_>>() {
            let here = self
                .places
                .get(&window)
                .filter(|_| is_ready)
                .map_or_else(Vec::new, |place| self.wanted_in(place));
            if let Some(place) = self.places.get_mut(&window) {
                place.roots = here.iter().map(|it| it.root.clone()).collect();
            }
            wanted.extend(here);
        }
        let (open, closed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.repositories)
            .into_iter()
            .partition(|repo| wanted.iter().any(|it| it.root == repo.root));
        self.repositories = open;
        let written = closed.into_iter().filter(|repo| !repo.message.is_empty());
        self.drafts
            .extend(written.map(|repo| (repo.root, repo.message)));
        for location in wanted {
            if self.repository(&location.root).is_none() {
                let message = self.drafts.remove(&location.root).unwrap_or_default();
                let repository = self.open_repository(location, message, cx);
                self.repositories.push(repository);
            }
        }
        self.wait_for_repositories(cx);
        self.answer_finders();
        cx.notify();
    }

    fn wait_for_repositories(&mut self, cx: &mut Context<Self>) {
        let is_ready = matches!(self.git, GitState::Ready(_));
        let places = self.places.values().filter(|place| place.roots.is_empty());
        let folders: BTreeSet<PathBuf> = places
            .filter(|_| is_ready && self.is_used)
            .filter_map(|place| match (&place.project, &place.found) {
                (Some(_), found) => Some(found.as_ref()?.folder.clone()),
                (None, _) => Some(self.known_folder(place.current_tab()?)?.real.clone()),
            })
            .collect();
        self.waiting.retain(|folder, _| folders.contains(folder));
        for folder in folders {
            let wait = || wait_for_repository(folder.clone(), cx);
            self.waiting.entry(folder.clone()).or_insert_with(wait);
        }
    }

    fn open_repository(
        &self,
        location: RepoLocation,
        message: String,
        cx: &mut Context<Self>,
    ) -> Repository {
        let RepoLocation { root, is_submodule } = location;
        let engine = self.engine_for(&root, cx);
        let trust = engine.trust();
        let (report, mut events) = mpsc::unbounded();
        let session = RepoSession::open(engine, &root, move |event| {
            let _ = report.unbounded_send(event);
        });
        let from = root.clone();
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let handled = this.update(cx, |this, cx| this.on_event(&from, event, cx));
                if handled.is_err() {
                    break;
                }
            }
        });
        Repository {
            root,
            is_submodule,
            trust,
            snapshot: None,
            groups: ChangeGroups::default(),
            cannot_read: None,
            is_unwatched: false,
            message,
            writing_message: None,
            busy: Arc::default(),
            published_to: None,
            unsent_request: None,
            jobs: Vec::new(),
            session,
            _events: events,
        }
    }

    fn on_event(&mut self, root: &Path, event: RepoEvent, cx: &mut Context<Self>) {
        let Some(repo) = self.repository_mut(root) else {
            return;
        };
        match event {
            RepoEvent::Changed(snapshot) => {
                let is_first = repo.snapshot.is_none();
                repo.cannot_read = None;
                repo.groups = ChangeGroups::new(&snapshot.status);
                let newest = snapshot.stashes.first().map(|stash| stash.message.clone());
                repo.snapshot = Some(*snapshot);
                cx.emit(RepositoryChanged(root.to_path_buf()));
                let put_aside = tr(cx, "source-control-stash-message");
                if is_first && newest.is_some_and(|newest| newest.ends_with(&*put_aside)) {
                    let title = tr(cx, "source-control-panel-title");
                    let text = tr(cx, "source-control-stash-left-behind");
                    post_notice(cx, LogNoticeRequest::new(LogSeverity::Warning, title, text));
                }
            }
            RepoEvent::CannotRead(failure) => repo.cannot_read = Some(failure),
            RepoEvent::CannotWatch(_) => repo.is_unwatched = true,
            RepoEvent::Checked => {
                cx.emit(RepositoryChecked(root.to_path_buf()));
                return;
            }
            RepoEvent::JobStarted(id) => {
                if let Some(job) = repo.jobs.iter_mut().find(|job| job.id == id) {
                    job.started = Some(Instant::now());
                }
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SHOW_JOB_AFTER).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            RepoEvent::JobProgress(id, progress) => {
                if let Some(job) = repo.jobs.iter_mut().find(|job| job.id == id) {
                    job.progress = Some(progress);
                }
            }
            RepoEvent::JobFinished(id, _) => {
                let ended = repo.jobs.iter().find(|job| job.id == id);
                let removed = ended.map(|job| std::mem::take(&mut *locked(&job.removed)));
                repo.jobs.retain(|job| job.id != id);
                let documents = self.tabs_in(root).map(|(tab, _)| tab.document).collect();
                let app = self.app();
                app.note_removed(removed.unwrap_or_default(), cx);
                app.reload_changed(documents, cx);
            }
        }
        cx.notify();
    }

    fn tabs_in(&self, root: &Path) -> impl Iterator<Item = (&Tab, &Path)> {
        let tabs = self.places.values().flat_map(|place| &place.tabs);
        tabs.filter_map(move |tab| {
            let folder = self.known_folder(tab)?;
            let around = folder.around.as_ref()?;
            (around.location.root == root).then_some((tab, &*folder.real))
        })
    }

    pub(super) fn unsaved_documents(&self, root: &Path, cx: &App) -> Vec<UnsavedDocument> {
        let tabs = self.tabs_in(root);
        let unsaved = tabs.filter(|(tab, _)| self.app.is_unsaved(tab.document, cx));
        unsaved
            .filter_map(|(tab, folder)| {
                let path = folder.join(tab.path.file_name()?);
                Some(UnsavedDocument {
                    id: tab.document,
                    title: path.strip_prefix(root).ok()?.to_string_lossy().into_owned(),
                })
            })
            .collect()
    }

    pub(super) fn run<T, J>(
        &mut self,
        root: &Path,
        doing: &'static str,
        reaches_server: bool,
        prompts: PromptSender,
        job: J,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Result<T, VcsFailure>> + use<T, J>
    where
        T: Send + 'static,
        J: FnOnce(&GitEngine, &Path) -> Result<T, VcsFailure> + Send + 'static,
    {
        let (answer, answered) = oneshot::channel();
        let helper = self.app.askpass_helper();
        let hosts = self.hosts.clone().filter(|_| reaches_server);
        let tabs = self
            .tabs_in(root)
            .map(|(tab, _)| (tab.document, tab.path.clone()));
        let tabs: Vec<(DocumentId, PathBuf)> = tabs.collect();
        let removed: Arc<Mutex<Vec<DocumentId>>> = Arc::default();
        let noted = Arc::clone(&removed);
        if let Some(repo) = self.repository_mut(root) {
            let answers = Answers {
                helper,
                accounts: hosts.map(|hosts| (hosts, repo.addresses())),
                github_clone: None,
                user: Some(prompts),
            };
            let id = repo.session.run(move |git, root| {
                let there: Vec<_> = tabs.into_iter().filter(|(_, path)| path.exists()).collect();
                let result = with_prompts(git, root, answers, |git| job(git, root));
                let gone = there.into_iter().filter(|(_, path)| !path.exists());
                *locked(&noted) = gone.map(|(document, _)| document).collect();
                let outcome = result.as_ref().map(|_| ()).map_err(Clone::clone);
                let _ = answer.send(result);
                outcome
            });
            repo.jobs.push(RunningJob {
                id,
                doing,
                progress: None,
                started: None,
                removed,
            });
            cx.notify();
        }
        answered.map(|answer| {
            answer.unwrap_or_else(|_| {
                Err(VcsFailure::new(
                    VcsProblem::Cancelled,
                    "Git operation was cancelled.",
                ))
            })
        })
    }

    pub fn cancel_slow_job(&mut self, root: &Path) {
        if let Some(repo) = self.repository(root)
            && let Some(job) = repo.slow_job()
        {
            repo.session.cancel(job.id);
        }
    }

    pub(super) fn set_published(&mut self, root: &Path, address: String) {
        if let Some(repo) = self.repository_mut(root) {
            repo.published_to = Some(address);
        }
    }

    pub(super) fn set_busy(&mut self, root: &Path, is_busy: bool, cx: &mut Context<Self>) {
        if let Some(repo) = self.repository_mut(root) {
            repo.busy.store(is_busy, Ordering::SeqCst);
            cx.notify();
        }
    }

    pub(super) fn clone_repository(
        &self,
        request: CloneRequest,
        prompts: PromptSender,
        cancel: Arc<AtomicBool>,
        on_progress: impl Fn(GitProgress) + Send + Sync + 'static,
        cx: &App,
    ) -> Task<Result<PathBuf, VcsFailure>> {
        let CloneRequest {
            address,
            dest,
            allow_github_clone_app,
        } = request;
        let mut engine = self.engine.for_job(cancel, on_progress);
        engine.set_trust(TrustMode::Trusted);
        let github_clone = if allow_github_clone_app
            && self.github_account_login.is_some()
            && is_github_https_clone_url(&address)
        {
            self.github_clone.clone().map(GitHubCloneAskpass::new)
        } else {
            None
        };
        let answers = Answers {
            helper: self.app.askpass_helper(),
            accounts: self.hosts.clone().map(|it| (it, vec![address.clone()])),
            github_clone,
            user: Some(prompts),
        };
        cx.background_spawn(async move {
            let engine = engine.begin_clone(&dest)?;
            with_prompts(&engine, &dest, answers, |git| {
                git.clone_into(&address, &dest)?;
                Ok(real_path(&dest))
            })
        })
    }

    pub fn ask_to_trust(&self, root: &Path, cx: &mut App) {
        self.app.ask_to_trust(root, cx);
    }

    pub fn can_start_repository(&self, window: WindowId, cx: &App) -> bool {
        let folder = self.folder(window);
        folder.is_some_and(|folder| self.app.is_trusted(folder, cx))
    }

    pub(super) fn start_repository(
        &self,
        folder: PathBuf,
        gitignore: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), VcsFailure>> {
        let engine = self.engine_for(&folder, cx);
        let started =
            cx.background_spawn(
                async move { engine.start_repository(&folder, gitignore.as_deref()) },
            );
        cx.spawn(async move |this, cx| {
            started.await?;
            let _ = this.update(cx, |this, cx| this.search_all(cx));
            Ok(())
        })
    }
}

fn wait_for_repository(folder: PathBuf, cx: &mut Context<SourceControl>) -> Task<()> {
    let (found, mut finds) = mpsc::unbounded();
    let watching = cx.background_spawn(async move {
        watch_for_repository(&folder, move || {
            let _ = found.unbounded_send(());
        })
    });
    cx.spawn(async move |this, cx| {
        let Ok(_watcher) = watching.await else {
            return;
        };
        while finds.next().await.is_some() {
            if this.update(cx, |this, cx| this.search_all(cx)).is_err() {
                break;
            }
        }
    })
}
