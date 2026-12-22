use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use futures::channel::{mpsc, oneshot};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use hikari_vcs::{
    ChangeGroups, GitEngine, GitProgress, GitVersion, JobId, RepoEvent, RepoLocation, RepoSession,
    RepoSnapshot, SideBar, TrustMode, VcsFailure, VcsProblem,
};

use super::app::SourceControlApp;
use super::sign_in::{PromptSender, with_prompts};

const DEEPEST_REPOSITORY: usize = 6;
const SHOW_JOB_AFTER: Duration = Duration::from_millis(400);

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
}

pub struct Repository {
    pub root: PathBuf,
    pub is_submodule: bool,
    pub trust: TrustMode,
    pub snapshot: Option<RepoSnapshot>,
    pub groups: ChangeGroups,
    pub cannot_read: Option<VcsFailure>,
    /// The commit message being written.
    pub message: String,
    /// Something is under way that no other change may cross, such as a commit or a switch.
    pub is_busy: bool,
    jobs: Vec<RunningJob>,
    session: RepoSession,
    _events: Task<()>,
}

impl Repository {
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

    /// The branch, or the short commit of a detached HEAD.
    pub fn head(&self) -> Option<String> {
        let branch = &self.snapshot.as_ref()?.status.branch;
        match (&branch.head, &branch.oid) {
            (Some(head), _) if head != "(detached)" => Some(head.clone()),
            (_, Some(commit)) => Some(commit.chars().take(7).collect()),
            _ => None,
        }
    }

    /// The job at work, once it has run long enough to be worth showing.
    pub fn slow_job(&self) -> Option<&RunningJob> {
        self.jobs.iter().find(|job| {
            job.started
                .is_some_and(|started| started.elapsed() >= SHOW_JOB_AFTER)
        })
    }
}

/// The window's repositories and the Git jobs that run in them.
pub struct SourceControl {
    app: Rc<dyn SourceControlApp>,
    engine: GitEngine,
    git: GitState,
    folder: Option<PathBuf>,
    found: Vec<RepoLocation>,
    open_files: Vec<PathBuf>,
    current_file: Option<PathBuf>,
    picked: Option<PathBuf>,
    repositories: Vec<Repository>,
    _check: Task<()>,
    _search: Task<()>,
}

impl SourceControl {
    pub fn new(app: Rc<dyn SourceControlApp>, engine: GitEngine, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            app,
            engine,
            git: GitState::Checking,
            folder: None,
            found: Vec::new(),
            open_files: Vec::new(),
            current_file: None,
            picked: None,
            repositories: Vec::new(),
            _check: Task::ready(()),
            _search: Task::ready(()),
        };
        this.check_git(cx);
        this
    }

    pub fn app(&self) -> Rc<dyn SourceControlApp> {
        Rc::clone(&self.app)
    }

    pub fn git(&self) -> &GitState {
        &self.git
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn repositories(&self) -> &[Repository] {
        &self.repositories
    }

    pub fn repository(&self, root: &Path) -> Option<&Repository> {
        self.repositories.iter().find(|repo| repo.root == root)
    }

    fn repository_mut(&mut self, root: &Path) -> Option<&mut Repository> {
        self.repositories.iter_mut().find(|repo| repo.root == root)
    }

    /// The one picked in the side bar, else the one of the current tab's document.
    pub fn current(&self) -> Option<&Repository> {
        let picked = self
            .picked
            .as_deref()
            .and_then(|root| self.repository(root));
        picked
            .or_else(|| self.repository_holding(self.current_file.as_deref()?))
            .or_else(|| self.repositories.first())
    }

    fn repository_holding(&self, file: &Path) -> Option<&Repository> {
        self.repositories
            .iter()
            .filter(|repo| file.starts_with(&repo.root))
            .max_by_key(|repo| repo.root.as_os_str().len())
    }

    pub fn pick(&mut self, root: &Path, cx: &mut Context<Self>) {
        self.picked = Some(root.to_path_buf());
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
            (engine, git)
        });
        self._check = cx.spawn(async move |this, cx| {
            let (engine, git) = checked.await;
            let _ = this.update(cx, |this, cx| {
                this.engine = engine;
                this.git = git;
                this.update_engines(cx);
                this.search(cx);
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

    fn engine_for(&self, root: &Path, cx: &App) -> GitEngine {
        let mut engine = self.engine.clone();
        engine.set_trust(if self.app.is_trusted(root, cx) {
            TrustMode::Trusted
        } else {
            TrustMode::Untrusted
        });
        engine
    }

    /// Shows the repositories in the project folder, or none when it is `None`.
    pub fn set_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.folder != folder {
            self.folder = folder;
            self.picked = None;
            self.search(cx);
        }
    }

    /// The files open in tabs, which can lie outside the project folder, and the current one.
    pub fn set_open_files(
        &mut self,
        files: Vec<PathBuf>,
        current: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.current_file != current {
            self.current_file = current;
            self.picked = None;
            cx.notify();
        }
        if self.open_files != files {
            self.open_files = files;
            self.open_and_close_repositories(cx);
        }
    }

    /// Looks for repositories again, which may have come or gone since the last search.
    pub fn search(&mut self, cx: &mut Context<Self>) {
        let is_ready = matches!(self.git, GitState::Ready(_));
        let Some(folder) = self.folder.clone().filter(|_| is_ready) else {
            self._search = Task::ready(());
            self.found.clear();
            self.open_and_close_repositories(cx);
            return;
        };
        let engine = self.engine.clone();
        let searched = cx.background_spawn(async move {
            let mut found = engine.find_repositories(&folder, DEEPEST_REPOSITORY);
            let around = folder.parent().and_then(repository_around);
            if found.first().is_none_or(|first| first.root != folder) {
                found.extend(around);
            }
            found
        });
        self._search = cx.spawn(async move |this, cx| {
            let found = searched.await;
            let _ = this.update(cx, |this, cx| {
                this.found = found;
                this.open_and_close_repositories(cx);
            });
        });
    }

    fn open_and_close_repositories(&mut self, cx: &mut Context<Self>) {
        let mut wanted = self.found.clone();
        if matches!(self.git, GitState::Ready(_)) {
            for file in &self.open_files {
                let holder = file.parent().and_then(repository_around);
                if let Some(holder) = holder.filter(|holder| !wanted.contains(holder)) {
                    wanted.push(holder);
                }
            }
        }
        let is_wanted = |root: &Path| wanted.iter().any(|location| location.root == root);
        self.repositories.retain(|repo| is_wanted(&repo.root));
        for location in wanted {
            if self.repository(&location.root).is_none() {
                let repository = self.open_repository(location, cx);
                self.repositories.push(repository);
            }
        }
        cx.notify();
    }

    fn open_repository(&self, location: RepoLocation, cx: &mut Context<Self>) -> Repository {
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
            message: String::new(),
            is_busy: false,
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
                repo.groups = ChangeGroups::new(&snapshot.status);
                repo.snapshot = Some(*snapshot);
                repo.cannot_read = None;
            }
            RepoEvent::CannotRead(failure) => repo.cannot_read = Some(failure),
            RepoEvent::CannotWatch(_) => {}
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
            RepoEvent::JobFinished(id, _) => repo.jobs.retain(|job| job.id != id),
        }
        cx.notify();
    }

    /// Runs `job` after the repository's earlier ones.
    pub(super) fn run<T, J>(
        &mut self,
        root: &Path,
        doing: &'static str,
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
        if let Some(repo) = self.repository_mut(root) {
            let id = repo.session.run(move |git, root| {
                let result = with_prompts(git, helper, prompts, |git| job(git, root));
                let outcome = result.as_ref().map(|_| ()).map_err(Clone::clone);
                let _ = answer.send(result);
                outcome
            });
            repo.jobs.push(RunningJob {
                id,
                doing,
                progress: None,
                started: None,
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

    pub(super) fn set_busy(&mut self, root: &Path, is_busy: bool, cx: &mut Context<Self>) {
        if let Some(repo) = self.repository_mut(root) {
            repo.is_busy = is_busy;
            cx.notify();
        }
    }

    /// Clones into the new folder `dest`. Setting `cancel` stops it and removes the folder.
    pub(super) fn clone_repository(
        &self,
        address: String,
        dest: PathBuf,
        prompts: PromptSender,
        cancel: Arc<AtomicBool>,
        on_progress: impl Fn(GitProgress) + Send + Sync + 'static,
        cx: &App,
    ) -> Task<Result<(), VcsFailure>> {
        let mut engine = self.engine.for_job(cancel, on_progress);
        engine.set_trust(TrustMode::Trusted);
        let helper = self.app.askpass_helper();
        cx.background_spawn(async move {
            with_prompts(&engine, helper, prompts, |git| {
                git.clone_repo(&address, &dest)
            })
        })
    }

    pub fn trust_folder(&mut self, root: &Path, cx: &mut Context<Self>) {
        let app = self.app();
        app.trust_folder(root, cx);
        self.update_engines(cx);
    }

    pub fn can_start_repository(&self, cx: &App) -> bool {
        let folder = self.folder.as_deref();
        folder.is_some_and(|folder| self.app.is_trusted(folder, cx))
    }

    /// Makes the project folder a repository.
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
            let _ = this.update(cx, |this, cx| this.search(cx));
            Ok(())
        })
    }
}

fn repository_around(folder: &Path) -> Option<RepoLocation> {
    folder.ancestors().find_map(|folder| {
        let meta = fs::symlink_metadata(folder.join(".git")).ok()?;
        Some(RepoLocation {
            root: folder.to_path_buf(),
            is_submodule: meta.is_file(),
        })
    })
}
