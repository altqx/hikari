use hikari_document::{
    LoadCompletion, LoadHandle, LoadProgress, ReloadTarget, WakeFn, start_background_load,
};
use hikari_task_pool::TaskPool;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Delay before surfacing the loading progress toast so small files open without flashing chrome (#1664).
pub const PROGRESS_TOAST_DELAY: Duration = Duration::from_millis(300);

/// Every entry point that opens a subtitle file asynchronously (#1664).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenEntryPoint {
    FileOpen,
    Recent,
    Explorer,
    DragDrop,
    CommandLine,
    OsAssociation,
    OpenReference,
    PluginApi,
    ChangedOnDiskReload,
    SessionFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpenJobId(pub u64);

/// UI-ready progress snapshot for the `#1664` loading toast once `PROGRESS_TOAST_DELAY` has elapsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenToastState {
    pub job: OpenJobId,
    pub path: PathBuf,
    pub entry_point: OpenEntryPoint,
    pub progress: LoadProgress,
    pub visible: bool,
}

struct ActiveJob {
    path: PathBuf,
    entry_point: OpenEntryPoint,
    started_at: Instant,
    handle: LoadHandle,
    receiver: mpsc::Receiver<LoadCompletion>,
}

/// Coordinates off-thread subtitle loads, cancellation, and the 300 ms progress-toast gate (#1664).
#[derive(Default)]
pub struct BackgroundOpenCoordinator {
    next_id: u64,
    jobs: BTreeMap<OpenJobId, ActiveJob>,
}

impl BackgroundOpenCoordinator {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            jobs: BTreeMap::new(),
        }
    }

    /// Starts a cancellable background load on `pool`, waking the UI via `wake`.
    pub fn start(
        &mut self,
        pool: &TaskPool,
        path: PathBuf,
        entry_point: OpenEntryPoint,
        replaces: Option<ReloadTarget>,
        wake: Option<WakeFn>,
        now: Instant,
    ) -> OpenJobId {
        if self.next_id == 0 {
            self.next_id = 1;
        }
        let id = OpenJobId(self.next_id);
        self.next_id += 1;
        let (handle, receiver) = start_background_load(pool, path.clone(), replaces, wake);
        self.jobs.insert(
            id,
            ActiveJob {
                path,
                entry_point,
                started_at: now,
                handle,
                receiver,
            },
        );
        id
    }

    pub fn active_count(&self) -> usize {
        self.jobs.len()
    }

    /// Requests cancellation of an in-flight load; returns false if the job is already gone.
    pub fn cancel(&self, id: OpenJobId) -> bool {
        let Some(job) = self.jobs.get(&id) else {
            return false;
        };
        job.handle.cancel();
        true
    }

    /// Cancels every in-flight load (e.g. on window close or app quit).
    pub fn cancel_all(&self) {
        for job in self.jobs.values() {
            job.handle.cancel();
        }
    }

    /// Polls completed jobs without blocking and returns `(OpenJobId, OpenEntryPoint, LoadCompletion)`.
    pub fn poll_completions(&mut self) -> Vec<(OpenJobId, OpenEntryPoint, LoadCompletion)> {
        let mut finished = Vec::new();
        let ids: Vec<OpenJobId> = self.jobs.keys().copied().collect();
        for id in ids {
            if let Some(job) = self.jobs.get(&id)
                && let Ok(completion) = job.receiver.try_recv()
            {
                let removed = self.jobs.remove(&id).unwrap();
                finished.push((id, removed.entry_point, completion));
            }
        }
        finished
    }

    /// Returns toast states for active jobs; `visible` flips true once `now - started_at >= PROGRESS_TOAST_DELAY`.
    pub fn toast_states(&self, now: Instant) -> Vec<OpenToastState> {
        self.jobs
            .iter()
            .map(|(&job, active)| OpenToastState {
                job,
                path: active.path.clone(),
                entry_point: active.entry_point,
                progress: active.handle.progress(),
                visible: now.saturating_duration_since(active.started_at) >= PROGRESS_TOAST_DELAY,
            })
            .collect()
    }
}
