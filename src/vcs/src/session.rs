use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::engine::GitEngine;
use crate::error::{VcsFailure, VcsProblem};
use crate::progress::GitProgress;
use crate::snapshot::RepoSnapshot;
use crate::watch::Stale;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoEvent {
    /// The repository looks different from the last snapshot.
    Changed(Box<RepoSnapshot>),
    CannotRead(VcsFailure),
    /// The repository was read again. A changed file can look the same in a [`RepoSnapshot`].
    Checked,
    /// Changes on disk won't show until [`RepoSession::refresh`].
    CannotWatch(VcsFailure),
    JobStarted(JobId),
    JobProgress(JobId, GitProgress),
    JobFinished(JobId, Result<(), VcsFailure>),
}

type Job = Box<dyn FnOnce(&GitEngine, &Path) -> Result<(), VcsFailure> + Send>;
type OnEvent = Arc<dyn Fn(RepoEvent) + Send + Sync>;

struct Shared {
    repo: PathBuf,
    engine: Mutex<GitEngine>,
    cancels: Mutex<BTreeMap<JobId, Arc<AtomicBool>>>,
    closed: AtomicBool,
    all_is_stale: AtomicBool,
    refresh: SyncSender<()>,
    on_event: OnEvent,
}

/// One open repository: it reports each change on disk, and runs Git jobs one after another.
///
/// Reading goes on while a job runs. Dropping the session lets a running job finish and skips the
/// ones that wait.
pub struct RepoSession {
    shared: Arc<Shared>,
    jobs: Sender<(JobId, Job)>,
    next_job: AtomicU64,
}

impl RepoSession {
    /// Calls `on_event` from the session's own threads, first with the repository as it is now.
    pub fn open(
        engine: GitEngine,
        repo: &Path,
        on_event: impl Fn(RepoEvent) + Send + Sync + 'static,
    ) -> Self {
        let (refresh, refreshes) = sync_channel::<()>(1);
        let shared = Arc::new(Shared {
            repo: repo.to_path_buf(),
            engine: Mutex::new(engine),
            cancels: Mutex::default(),
            closed: AtomicBool::new(false),
            all_is_stale: AtomicBool::new(true),
            refresh,
            on_event: Arc::new(on_event),
        });
        let (jobs, waiting) = channel::<(JobId, Job)>();

        let reader = Arc::clone(&shared);
        thread::spawn(move || reader.report_changes(&refreshes));
        let runner = Arc::clone(&shared);
        thread::spawn(move || {
            for (id, job) in waiting {
                runner.run(id, job);
                runner.refresh(Stale::Everything);
            }
        });

        Self {
            shared,
            jobs,
            next_job: AtomicU64::new(0),
        }
    }

    pub fn refresh(&self) {
        self.shared.refresh(Stale::Everything);
    }

    /// Uses `engine` for the next reads and jobs, after the folder's trust or the Git path changed.
    pub fn set_engine(&self, engine: GitEngine) {
        *self.shared.engine() = engine;
        self.refresh();
    }

    pub fn run(
        &self,
        job: impl FnOnce(&GitEngine, &Path) -> Result<(), VcsFailure> + Send + 'static,
    ) -> JobId {
        let id = JobId(self.next_job.fetch_add(1, Ordering::Relaxed));
        self.shared.cancels().insert(id, Arc::default());
        let _ = self.jobs.send((id, Box::new(job)));
        id
    }

    /// Ends a running job, or keeps a waiting one from starting.
    pub fn cancel(&self, id: JobId) {
        if let Some(cancel) = self.shared.cancels().get(&id) {
            cancel.store(true, Ordering::Release);
        }
    }
}

impl Drop for RepoSession {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        self.refresh();
    }
}

impl Shared {
    fn engine(&self) -> MutexGuard<'_, GitEngine> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cancels(&self) -> MutexGuard<'_, BTreeMap<JobId, Arc<AtomicBool>>> {
        self.cancels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn refresh(&self, stale: Stale) {
        if stale == Stale::Everything {
            self.all_is_stale.store(true, Ordering::Release);
        }
        let _ = self.refresh.try_send(());
    }

    fn report_changes(self: &Arc<Self>, refreshes: &Receiver<()>) {
        let engine = self.engine().clone();
        let watching = Arc::downgrade(self);
        let watcher = engine.watch(&self.repo, move |stale| {
            if let Some(shared) = watching.upgrade() {
                shared.refresh(stale);
            }
        });
        if let Err(failure) = &watcher {
            (self.on_event)(RepoEvent::CannotWatch(failure.clone()));
        }
        let mut last: Option<Result<RepoSnapshot, VcsFailure>> = None;
        while !self.is_closed() {
            let engine = self.engine().clone();
            let all_is_stale = self.all_is_stale.swap(false, Ordering::AcqRel);
            let seen = match &last {
                Some(Ok(last)) if !all_is_stale => {
                    engine.snapshot_with_new_status(&self.repo, last)
                }
                _ => engine.snapshot(&self.repo),
            };
            if last.as_ref() != Some(&seen) {
                (self.on_event)(match &seen {
                    Ok(snapshot) => RepoEvent::Changed(Box::new(snapshot.clone())),
                    Err(failure) => RepoEvent::CannotRead(failure.clone()),
                });
                last = Some(seen);
            }
            (self.on_event)(RepoEvent::Checked);
            if refreshes.recv().is_err() {
                break;
            }
        }
    }

    fn run(&self, id: JobId, job: Job) {
        let cancel = self.cancels().get(&id).cloned().unwrap_or_default();
        let result = if cancel.load(Ordering::Acquire) || self.is_closed() {
            Err(VcsFailure::new(
                VcsProblem::Cancelled,
                "Git operation was cancelled.",
            ))
        } else {
            (self.on_event)(RepoEvent::JobStarted(id));
            let on_event = Arc::clone(&self.on_event);
            let engine = self.engine().for_job(cancel, move |progress| {
                on_event(RepoEvent::JobProgress(id, progress));
            });
            job(&engine, &self.repo)
        };
        self.cancels().remove(&id);
        (self.on_event)(RepoEvent::JobFinished(id, result));
    }
}
