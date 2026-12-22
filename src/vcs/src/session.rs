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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoEvent {
    /// The repository looks different from the last snapshot.
    Changed(Box<RepoSnapshot>),
    CannotRead(VcsFailure),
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
    on_event: OnEvent,
}

/// One open repository: it reports each change on disk, and runs Git jobs one after another.
///
/// Reading goes on while a job runs. Dropping the session lets a running job finish and skips the
/// ones that wait.
pub struct RepoSession {
    shared: Arc<Shared>,
    jobs: Sender<(JobId, Job)>,
    refresh: SyncSender<()>,
    next_job: AtomicU64,
}

impl RepoSession {
    /// Calls `on_event` from the session's own threads, first with the repository as it is now.
    pub fn open(
        engine: GitEngine,
        repo: &Path,
        on_event: impl Fn(RepoEvent) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            repo: repo.to_path_buf(),
            engine: Mutex::new(engine),
            cancels: Mutex::default(),
            closed: AtomicBool::new(false),
            on_event: Arc::new(on_event),
        });
        let (refresh, refreshes) = sync_channel::<()>(1);
        let (jobs, waiting) = channel::<(JobId, Job)>();

        let reader = Arc::clone(&shared);
        let on_change = refresh.clone();
        thread::spawn(move || reader.report_changes(&refreshes, on_change));
        let runner = Arc::clone(&shared);
        let after_job = refresh.clone();
        thread::spawn(move || {
            for (id, job) in waiting {
                runner.run(id, job);
                let _ = after_job.try_send(());
            }
        });

        Self {
            shared,
            jobs,
            refresh,
            next_job: AtomicU64::new(0),
        }
    }

    pub fn refresh(&self) {
        let _ = self.refresh.try_send(());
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

    fn report_changes(&self, refreshes: &Receiver<()>, on_change: SyncSender<()>) {
        let engine = self.engine().clone();
        let watcher = engine.watch(&self.repo, move || {
            let _ = on_change.try_send(());
        });
        if let Err(failure) = &watcher {
            (self.on_event)(RepoEvent::CannotWatch(failure.clone()));
        }
        let mut last = None;
        while !self.is_closed() {
            let engine = self.engine().clone();
            let seen = engine.snapshot(&self.repo);
            if last.as_ref() != Some(&seen) {
                (self.on_event)(match &seen {
                    Ok(snapshot) => RepoEvent::Changed(Box::new(snapshot.clone())),
                    Err(failure) => RepoEvent::CannotRead(failure.clone()),
                });
                last = Some(seen);
            }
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
