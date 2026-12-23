use hikari_document::{
    BackgroundLoadOptions, DocumentId, LoadCompletion, LoadError, LoadHandle, LoadProgress,
    ReloadTarget, WakeFn, start_background_load_with_options,
};
use hikari_task_pool::TaskPool;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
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

/// Identifier for a multi-file session restore batch (#1664).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionBatchId(pub u64);

/// Progress summary for an in-flight or completed multi-file session restore batch (#1664).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionBatchStatus {
    pub batch: SessionBatchId,
    pub total: usize,
    pub completed: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub pending: usize,
}

impl SessionBatchStatus {
    pub const fn is_finished(&self) -> bool {
        self.pending == 0
    }
}

/// UI-ready progress snapshot for the `#1664` loading toast once `PROGRESS_TOAST_DELAY` has elapsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenToastState {
    pub job: OpenJobId,
    pub path: PathBuf,
    pub entry_point: OpenEntryPoint,
    pub tab: Option<DocumentId>,
    pub progress: LoadProgress,
    pub visible: bool,
}

struct StartRequest {
    path: PathBuf,
    entry_point: OpenEntryPoint,
    replaces: Option<ReloadTarget>,
    batch: Option<SessionBatchId>,
    wake: Option<WakeFn>,
    now: Instant,
}

struct ActiveJob {
    path: PathBuf,
    replaces: Option<ReloadTarget>,
    entry_point: OpenEntryPoint,
    started_at: Instant,
    tab: Option<DocumentId>,
    batch: Option<SessionBatchId>,
    handle: LoadHandle,
    receiver: mpsc::Receiver<LoadCompletion>,
}

/// Coordinates off-thread subtitle loads, deduplication, placeholder tabs, session batches, and the 300 ms progress-toast gate (#1664).
pub struct BackgroundOpenCoordinator {
    next_id: u64,
    next_batch_id: u64,
    load_options: BackgroundLoadOptions,
    jobs: BTreeMap<OpenJobId, ActiveJob>,
    path_index: BTreeMap<(PathBuf, Option<ReloadTarget>), OpenJobId>,
    tab_index: BTreeMap<DocumentId, OpenJobId>,
    batches: BTreeMap<SessionBatchId, SessionBatchStatus>,
}

impl Default for BackgroundOpenCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundOpenCoordinator {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            next_batch_id: 1,
            load_options: BackgroundLoadOptions::default(),
            jobs: BTreeMap::new(),
            path_index: BTreeMap::new(),
            tab_index: BTreeMap::new(),
            batches: BTreeMap::new(),
        }
    }

    /// Configures load limits and format hooks used for subsequent background opens.
    pub fn set_load_options(&mut self, options: BackgroundLoadOptions) {
        self.load_options = options;
    }

    /// Returns the load options applied to subsequent background opens.
    pub fn load_options(&self) -> &BackgroundLoadOptions {
        &self.load_options
    }

    /// Returns the active job id already loading `(path, replaces)`, if any.
    pub fn job_for_path(&self, path: &Path, replaces: Option<ReloadTarget>) -> Option<OpenJobId> {
        let key = (path.to_path_buf(), replaces);
        self.path_index
            .get(&key)
            .copied()
            .filter(|id| self.jobs.contains_key(id))
    }

    /// Starts a cancellable background load on `pool`, coalescing duplicate in-flight requests for `(path, replaces)`.
    pub fn start(
        &mut self,
        pool: &TaskPool,
        path: PathBuf,
        entry_point: OpenEntryPoint,
        replaces: Option<ReloadTarget>,
        wake: Option<WakeFn>,
        now: Instant,
    ) -> OpenJobId {
        self.start_request(
            pool,
            StartRequest {
                path,
                entry_point,
                replaces,
                batch: None,
                wake,
                now,
            },
        )
    }

    /// Starts a coordinated batch of background loads for session restore, returning the batch id and per-path job ids.
    pub fn start_session_batch(
        &mut self,
        pool: &TaskPool,
        paths: Vec<PathBuf>,
        wake: Option<WakeFn>,
        now: Instant,
    ) -> (SessionBatchId, Vec<OpenJobId>) {
        if self.next_batch_id == 0 {
            self.next_batch_id = 1;
        }
        let batch = SessionBatchId(self.next_batch_id);
        self.next_batch_id += 1;

        let mut job_ids = Vec::with_capacity(paths.len());
        let mut tracked = 0usize;
        for path in paths {
            let id = self.start_request(
                pool,
                StartRequest {
                    path,
                    entry_point: OpenEntryPoint::SessionFile,
                    replaces: None,
                    batch: Some(batch),
                    wake: wake.clone(),
                    now,
                },
            );
            if let Some(job) = self.jobs.get_mut(&id)
                && job.batch.is_none()
            {
                job.batch = Some(batch);
                tracked += 1;
            } else if let Some(job) = self.jobs.get(&id)
                && job.batch == Some(batch)
                && !job_ids.contains(&id)
            {
                tracked += 1;
            }
            job_ids.push(id);
        }

        self.batches.insert(
            batch,
            SessionBatchStatus {
                batch,
                total: tracked,
                completed: 0,
                failed: 0,
                cancelled: 0,
                pending: tracked,
            },
        );
        (batch, job_ids)
    }

    /// Returns the status summary for a session restore batch.
    pub fn batch_status(&self, batch: SessionBatchId) -> Option<SessionBatchStatus> {
        self.batches.get(&batch).copied()
    }

    fn start_request(&mut self, pool: &TaskPool, req: StartRequest) -> OpenJobId {
        let key = (req.path.clone(), req.replaces);
        if let Some(&existing) = self.path_index.get(&key)
            && self.jobs.contains_key(&existing)
        {
            return existing;
        }

        if self.next_id == 0 {
            self.next_id = 1;
        }
        let id = OpenJobId(self.next_id);
        self.next_id += 1;
        let (handle, receiver) = start_background_load_with_options(
            pool,
            req.path.clone(),
            req.replaces,
            self.load_options.clone(),
            req.wake,
        );
        self.jobs.insert(
            id,
            ActiveJob {
                path: req.path,
                replaces: req.replaces,
                entry_point: req.entry_point,
                started_at: req.now,
                tab: None,
                batch: req.batch,
                handle,
                receiver,
            },
        );
        self.path_index.insert(key, id);
        id
    }

    /// Associates an active background load with a placeholder loading tab.
    pub fn bind_tab(&mut self, job: OpenJobId, tab: DocumentId) -> bool {
        if !self.jobs.contains_key(&job) {
            return false;
        }
        if let Some(prev_job) = self.tab_index.insert(tab, job)
            && prev_job != job
            && let Some(prev) = self.jobs.get_mut(&prev_job)
            && prev.tab == Some(tab)
        {
            prev.tab = None;
        }
        if let Some(active) = self.jobs.get_mut(&job) {
            if let Some(old_tab) = active.tab.replace(tab)
                && old_tab != tab
                && self.tab_index.get(&old_tab) == Some(&job)
            {
                self.tab_index.remove(&old_tab);
            }
            return true;
        }
        false
    }

    /// Returns the placeholder tab bound to `job`, if any.
    pub fn tab_for_job(&self, job: OpenJobId) -> Option<DocumentId> {
        self.jobs.get(&job).and_then(|active| active.tab)
    }

    /// Returns the active job bound to placeholder tab `tab`, if any.
    pub fn job_for_tab(&self, tab: DocumentId) -> Option<OpenJobId> {
        self.tab_index
            .get(&tab)
            .copied()
            .filter(|id| self.jobs.contains_key(id))
    }

    /// Cancels and detaches the job bound to `tab`, suppressing late completions and freeing its path for immediate reopen.
    pub fn close_tab(&mut self, tab: DocumentId) -> Option<OpenJobId> {
        let id = self.tab_index.remove(&tab)?;
        let removed = self.jobs.remove(&id)?;
        removed.handle.cancel();
        let key = (removed.path, removed.replaces);
        if self.path_index.get(&key) == Some(&id) {
            self.path_index.remove(&key);
        }
        if let Some(batch_id) = removed.batch
            && let Some(status) = self.batches.get_mut(&batch_id)
        {
            status.pending = status.pending.saturating_sub(1);
            status.cancelled += 1;
        }
        Some(id)
    }

    pub fn active_count(&self) -> usize {
        self.jobs.len()
    }

    /// Requests cancellation of an in-flight load and evicts its path from deduplication immediately; returns false if the job is already gone.
    pub fn cancel(&mut self, id: OpenJobId) -> bool {
        let Some(job) = self.jobs.get(&id) else {
            return false;
        };
        job.handle.cancel();
        let key = (job.path.clone(), job.replaces);
        if self.path_index.get(&key) == Some(&id) {
            self.path_index.remove(&key);
        }
        true
    }

    /// Cancels every in-flight load (e.g. on window close or app quit) and clears path deduplication.
    pub fn cancel_all(&mut self) {
        for job in self.jobs.values() {
            job.handle.cancel();
        }
        self.path_index.clear();
    }

    /// Polls completed jobs without blocking and returns `(OpenJobId, OpenEntryPoint, LoadCompletion)`.
    pub fn poll_completions(&mut self) -> Vec<(OpenJobId, OpenEntryPoint, LoadCompletion)> {
        let mut finished = Vec::new();
        let ids: Vec<OpenJobId> = self.jobs.keys().copied().collect();
        for id in ids {
            let completion = match self.jobs.get(&id).map(|job| job.receiver.try_recv()) {
                Some(Ok(completion)) => completion,
                Some(Err(lost @ mpsc::TryRecvError::Disconnected)) => LoadCompletion::Failed {
                    path: self
                        .jobs
                        .get(&id)
                        .map(|job| job.path.clone())
                        .unwrap_or_default(),
                    error: LoadError::Io(lost.to_string()),
                },
                _ => continue,
            };
            let Some(removed) = self.jobs.remove(&id) else {
                continue;
            };
            let key = (removed.path.clone(), removed.replaces);
            if self.path_index.get(&key) == Some(&id) {
                self.path_index.remove(&key);
            }
            if let Some(tab) = removed.tab
                && self.tab_index.get(&tab) == Some(&id)
            {
                self.tab_index.remove(&tab);
            }
            let completion = match completion {
                LoadCompletion::Loaded(staged) if removed.handle.is_cancelled() => {
                    LoadCompletion::Cancelled { path: staged.path }
                }
                other => other,
            };
            if let Some(batch_id) = removed.batch
                && let Some(status) = self.batches.get_mut(&batch_id)
            {
                status.pending = status.pending.saturating_sub(1);
                match &completion {
                    LoadCompletion::Loaded(_) => status.completed += 1,
                    LoadCompletion::Failed { .. } => status.failed += 1,
                    LoadCompletion::Cancelled { .. } => status.cancelled += 1,
                }
            }
            finished.push((id, removed.entry_point, completion));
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
                tab: active.tab,
                progress: active.handle.progress(),
                visible: now.saturating_duration_since(active.started_at) >= PROGRESS_TOAST_DELAY,
            })
            .collect()
    }
}
