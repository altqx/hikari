use crate::atomic::{map_read_error, read_file_cancellable};
use crate::state::{DocumentId, LoadError, LoadPhase, LoadProgress};
use hikari_ass::{Loaded, load_ass, load_ass_cancellable};
use hikari_task_pool::TaskPool;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Wake notifier called from worker threads when progress or completion is ready for the UI thread.
pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

const WAKE_INTERVAL: Duration = Duration::from_millis(16);
const WAKE_STRIDE_BYTES: u64 = 256 * 1024;

/// Target metadata for a reload so activation rejects stale replacements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReloadTarget {
    pub document: DocumentId,
    pub expected_generation: u64,
    pub expected_revision: u64,
}

/// A fully parsed document staged off the UI thread and ready for single-owner activation.
#[derive(Debug, Clone)]
pub struct StagedOpen {
    pub path: PathBuf,
    pub loaded: Loaded,
    pub file_bytes: Vec<u8>,
    pub replaces: Option<ReloadTarget>,
}

/// Terminal result delivered over a channel by a background load task.
#[derive(Debug)]
pub enum LoadCompletion {
    Loaded(StagedOpen),
    Cancelled { path: PathBuf },
    Failed { path: PathBuf, error: LoadError },
}

fn phase_to_u8(phase: LoadPhase) -> u8 {
    match phase {
        LoadPhase::Idle => 0,
        LoadPhase::Reading => 1,
        LoadPhase::Parsing => 2,
        LoadPhase::Done => 3,
        LoadPhase::Cancelled => 4,
        LoadPhase::Failed => 5,
    }
}

fn phase_from_u8(value: u8) -> LoadPhase {
    match value {
        1 => LoadPhase::Reading,
        2 => LoadPhase::Parsing,
        3 => LoadPhase::Done,
        4 => LoadPhase::Cancelled,
        5 => LoadPhase::Failed,
        _ => LoadPhase::Idle,
    }
}

struct LoadShared {
    cancel: AtomicBool,
    phase: AtomicU8,
    bytes_processed: AtomicU64,
    total_bytes: AtomicU64,
}

/// Lock-free handle for observing progress and cancelling an in-flight background document load.
#[derive(Clone)]
pub struct LoadHandle {
    shared: Arc<LoadShared>,
}

impl LoadHandle {
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> LoadProgress {
        LoadProgress {
            phase: phase_from_u8(self.shared.phase.load(Ordering::Acquire)),
            bytes_processed: self.shared.bytes_processed.load(Ordering::Relaxed),
            total_bytes: self.shared.total_bytes.load(Ordering::Relaxed),
        }
    }
}

fn notify(wake: &Option<WakeFn>) {
    if let Some(wake) = wake {
        wake();
    }
}

/// Synchronously reads and parses an ASS file into a `StagedOpen`.
pub fn load_ass_file_sync(
    path: &Path,
    replaces: Option<ReloadTarget>,
) -> Result<StagedOpen, LoadError> {
    let bytes = fs::read(path).map_err(map_read_error)?;
    let loaded = load_ass(&bytes);
    Ok(StagedOpen {
        path: path.to_path_buf(),
        loaded,
        file_bytes: bytes,
        replaces,
    })
}

/// Runs a cancellable ASS file read and parse on `pool`, publishing progress atomically and waking via `wake`.
pub fn start_background_load(
    pool: &TaskPool,
    path: PathBuf,
    replaces: Option<ReloadTarget>,
    wake: Option<WakeFn>,
) -> (LoadHandle, mpsc::Receiver<LoadCompletion>) {
    let shared = Arc::new(LoadShared {
        cancel: AtomicBool::new(false),
        phase: AtomicU8::new(phase_to_u8(LoadPhase::Reading)),
        bytes_processed: AtomicU64::new(0),
        total_bytes: AtomicU64::new(0),
    });
    let handle = LoadHandle {
        shared: Arc::clone(&shared),
    };
    let (tx, rx) = mpsc::channel();

    pool.submit(move || {
        let mut last_wake = Instant::now();
        let mut last_bytes = 0u64;
        let bytes = match read_file_cancellable(
            &path,
            &shared.cancel,
            &shared.bytes_processed,
            &shared.total_bytes,
            |done, _| {
                if done.saturating_sub(last_bytes) >= WAKE_STRIDE_BYTES
                    && last_wake.elapsed() >= WAKE_INTERVAL
                {
                    last_bytes = done;
                    last_wake = Instant::now();
                    notify(&wake);
                }
            },
        ) {
            Ok(bytes) => bytes,
            Err(LoadError::Cancelled) => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Cancelled), Ordering::Release);
                let _ = tx.send(LoadCompletion::Cancelled { path });
                notify(&wake);
                return;
            }
            Err(error) => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Failed), Ordering::Release);
                let _ = tx.send(LoadCompletion::Failed { path, error });
                notify(&wake);
                return;
            }
        };

        shared
            .total_bytes
            .store(bytes.len() as u64, Ordering::Relaxed);
        shared.bytes_processed.store(0, Ordering::Relaxed);
        shared
            .phase
            .store(phase_to_u8(LoadPhase::Parsing), Ordering::Release);
        notify(&wake);

        match load_ass_cancellable(&bytes, &shared.cancel, &shared.bytes_processed) {
            Some(loaded) => {
                shared
                    .bytes_processed
                    .store(bytes.len() as u64, Ordering::Relaxed);
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Done), Ordering::Release);
                let _ = tx.send(LoadCompletion::Loaded(StagedOpen {
                    path,
                    loaded,
                    file_bytes: bytes,
                    replaces,
                }));
            }
            None => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Cancelled), Ordering::Release);
                let _ = tx.send(LoadCompletion::Cancelled { path });
            }
        }
        notify(&wake);
    });

    (handle, rx)
}
