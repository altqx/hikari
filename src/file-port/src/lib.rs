#![forbid(unsafe_code)]

//! Durable cancellable atomic file writes, write coordination, and folder reveal.

pub mod coordinator;
pub mod reveal;

pub use coordinator::{FileWritePort, WriteCoordinator};
pub use reveal::{
    FileManagerBus, FolderRevealer, GdbusFileManagerBus, containing_folder, file_uri_for_path,
    path_from_file_uri, select_in_folder_with,
};

use hikari_task_pool::TaskPool;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
const ERROR_ACCESS_DENIED: i32 = 5;
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

/// Unique handle identifying one in-flight file write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PermitId(pub u64);

/// Logical document identifier tracked by [`WriteCoordinator`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentId(pub u64);

/// Canonical destination path for a coordinated write.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DestinationKey(pub PathBuf);

/// Terminal outcome of an atomic file write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WriteOutcome {
    Written,
    Cancelled,
    Failed,
}

/// Coordinated write completion published back to the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteResult {
    pub document: DocumentId,
    pub destination: DestinationKey,
    pub revision: u64,
    pub outcome: WriteOutcome,
}

/// Error returned by an injectable publish function during atomic replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishError {
    Retryable,
    Fatal,
}

pub type CompletionFn = Arc<dyn Fn(PermitId, WriteOutcome) + Send + Sync + 'static>;
pub type BeforePublishFn = Arc<dyn Fn(PermitId) + Send + Sync + 'static>;
pub type PublishFn = Arc<dyn Fn(&Path, &Path) -> Result<(), PublishError> + Send + Sync + 'static>;

/// Configuration for [`FilePort`] and [`write_atomic`].
#[derive(Clone)]
pub struct WriteOptions {
    pub chunk_size: usize,
    pub replace_patience: Duration,
    pub reject_readonly_destination: bool,
    pub before_publish: Option<BeforePublishFn>,
    pub publish: Option<PublishFn>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            chunk_size: 1 << 20,
            replace_patience: Duration::from_secs(3),
            reject_readonly_destination: cfg!(windows),
            before_publish: None,
            publish: None,
        }
    }
}

/// Normalizes separators to `\` and prepends `\\?\` for absolute Windows drive paths beyond `MAX_PATH`.
pub fn extended_windows_path(raw: &str) -> String {
    let normalized = raw.replace('/', "\\");
    if normalized.starts_with(r"\\?\") || normalized.starts_with(r"\\.\") {
        return normalized;
    }
    let bytes = normalized.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        format!(r"\\?\{normalized}")
    } else {
        normalized
    }
}

fn platform_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(extended_windows_path(&path.to_string_lossy()))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

fn temp_path_for(target: &Path, permit: PermitId) -> PathBuf {
    let pid = std::process::id();
    let mut name = OsString::from(".");
    if let Some(file_name) = target.file_name() {
        name.push(file_name);
    } else {
        name.push("hikari");
    }
    name.push(format!(".hikari-tmp-{pid}-{}", permit.0));
    target.with_file_name(name)
}

fn default_publish(temp: &Path, target: &Path) -> Result<(), PublishError> {
    match fs::rename(temp, target) {
        Ok(()) => Ok(()),
        Err(err) => {
            #[cfg(windows)]
            if matches!(
                err.raw_os_error(),
                Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED)
            ) && !target.is_dir()
            {
                return Err(PublishError::Retryable);
            }
            let _ = err;
            Err(PublishError::Fatal)
        }
    }
}

/// Writes `bytes` to a sibling temp file, fsyncs, preserves permissions, and atomically replaces `path`.
pub fn write_atomic(
    permit: PermitId,
    path: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
    options: &WriteOptions,
) -> WriteOutcome {
    let target = platform_path(path);
    let temp = temp_path_for(&target, permit);

    let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
        Ok(file) => file,
        Err(_) => return WriteOutcome::Failed,
    };

    let cleanup = |temp: &Path, outcome: WriteOutcome| {
        let _ = fs::remove_file(temp);
        outcome
    };

    let chunk_size = options.chunk_size.max(1);
    for chunk in bytes.chunks(chunk_size) {
        if cancel.load(Ordering::Acquire) {
            drop(file);
            return cleanup(&temp, WriteOutcome::Cancelled);
        }
        if file.write_all(chunk).is_err() {
            drop(file);
            return cleanup(&temp, WriteOutcome::Failed);
        }
    }

    if file.sync_all().is_err() {
        drop(file);
        return cleanup(&temp, WriteOutcome::Failed);
    }

    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(&target)
        && meta.is_file()
    {
        let _ = fs::set_permissions(&temp, meta.permissions());
    }

    if let Some(hook) = &options.before_publish {
        hook(permit);
    }

    if cancel.load(Ordering::Acquire) {
        drop(file);
        return cleanup(&temp, WriteOutcome::Cancelled);
    }

    drop(file);

    if options.reject_readonly_destination
        && let Ok(meta) = fs::metadata(&target)
        && meta.permissions().readonly()
    {
        return cleanup(&temp, WriteOutcome::Failed);
    }

    let deadline = Instant::now() + options.replace_patience;
    loop {
        let result = match &options.publish {
            Some(publish) => publish(&temp, &target),
            None => default_publish(&temp, &target),
        };
        match result {
            Ok(()) => break,
            Err(PublishError::Fatal) => return cleanup(&temp, WriteOutcome::Failed),
            Err(PublishError::Retryable) => {
                if cancel.load(Ordering::Acquire) {
                    return cleanup(&temp, WriteOutcome::Cancelled);
                }
                if Instant::now() >= deadline {
                    return cleanup(&temp, WriteOutcome::Failed);
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }

    #[cfg(unix)]
    if let Some(parent) = target.parent()
        && let Ok(dir) = fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }

    WriteOutcome::Written
}

#[derive(Default)]
struct PortState {
    cancels: HashMap<PermitId, Arc<AtomicBool>>,
    in_flight: usize,
}

/// Asynchronous durable file writer backed by a bounded [`TaskPool`].
pub struct FilePort {
    pool: Arc<TaskPool>,
    completion: CompletionFn,
    options: WriteOptions,
    state: Arc<(Mutex<PortState>, Condvar)>,
}

impl FilePort {
    pub fn new(completion: impl Fn(PermitId, WriteOutcome) + Send + Sync + 'static) -> Self {
        Self::with_options(completion, WriteOptions::default())
    }

    pub fn with_options(
        completion: impl Fn(PermitId, WriteOutcome) + Send + Sync + 'static,
        options: WriteOptions,
    ) -> Self {
        Self::with_pool(Arc::new(TaskPool::new(2)), completion, options)
    }

    pub fn with_pool(
        pool: Arc<TaskPool>,
        completion: impl Fn(PermitId, WriteOutcome) + Send + Sync + 'static,
        options: WriteOptions,
    ) -> Self {
        Self {
            pool,
            completion: Arc::new(completion),
            options,
            state: Arc::new((Mutex::new(PortState::default()), Condvar::new())),
        }
    }

    pub fn start_write(&self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut guard = self.state.0.lock().unwrap_or_else(PoisonError::into_inner);
            guard.cancels.insert(permit, Arc::clone(&cancel));
            guard.in_flight += 1;
        }
        let path = destination.0.clone();
        let completion = Arc::clone(&self.completion);
        let options = self.options.clone();
        let state = Arc::clone(&self.state);
        self.pool.submit(move || {
            let outcome = write_atomic(permit, &path, &bytes, &cancel, &options);
            completion(permit, outcome);
            let mut guard = state.0.lock().unwrap_or_else(PoisonError::into_inner);
            guard.cancels.remove(&permit);
            guard.in_flight -= 1;
            if guard.in_flight == 0 {
                state.1.notify_all();
            }
        });
    }

    pub fn request_cancel(&self, permit: PermitId) {
        let guard = self.state.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(flag) = guard.cancels.get(&permit) {
            flag.store(true, Ordering::Release);
        }
    }

    pub fn wait_idle(&self) {
        let mut guard = self.state.0.lock().unwrap_or_else(PoisonError::into_inner);
        while guard.in_flight > 0 {
            guard = self
                .state
                .1
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl FileWritePort for FilePort {
    fn start_write(&self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
        FilePort::start_write(self, permit, destination, bytes);
    }

    fn request_cancel(&self, permit: PermitId) {
        FilePort::request_cancel(self, permit);
    }
}

impl Drop for FilePort {
    fn drop(&mut self) {
        self.wait_idle();
    }
}
