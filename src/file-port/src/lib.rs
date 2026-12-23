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
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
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
    /// Written, but the disk could not confirm that it is stored.
    DurabilityUncertain,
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
    name.push(format!("{TEMP_MARK}{pid}-{}", permit.0));
    target.with_file_name(name)
}

const TEMP_MARK: &str = ".hikari-tmp-";

/// Whether `path` is the temporary file of a save.
pub fn is_temporary_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    name.starts_with('.')
        && name
            .rsplit_once(TEMP_MARK)
            .and_then(|(_, numbers)| numbers.split_once('-'))
            .is_some_and(|(process, permit)| is_number(process) && is_number(permit))
}

/// The temporary file takes what of an existing `target` a replacement would lose.
fn create_temp(temp: &Path, target: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    if let Ok(meta) = fs::metadata(target) {
        use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
        const KEPT: u32 = 0x2 | 0x20 | 0x2000; // hidden, archive, not content indexed
        options.attributes(meta.file_attributes() & KEPT);
    }
    let file = options.open(temp)?;
    #[cfg(unix)]
    if let Ok(meta) = fs::metadata(target)
        && meta.is_file()
    {
        let _ = file.set_permissions(meta.permissions());
    }
    Ok(file)
}

fn replace(
    temp: &Path,
    target: &Path,
    options: &WriteOptions,
) -> Result<(), (PublishError, io::Error)> {
    if let Some(publish) = &options.publish {
        return publish(temp, target).map_err(|kind| (kind, io::Error::other("publish refused")));
    }
    fs::rename(temp, target).map_err(|error| {
        #[cfg(windows)]
        if matches!(
            error.raw_os_error(),
            Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED)
        ) && !target.is_dir()
        {
            return (PublishError::Retryable, error);
        }
        (PublishError::Fatal, error)
    })
}

/// Whether the disk confirmed that a replaced file is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Durability {
    Confirmed,
    Uncertain,
}

/// Why [`write_file`] left the destination as it was.
#[derive(Debug)]
pub enum WriteError {
    Cancelled,
    Io(io::Error),
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// As [`write_file`], with only the outcome.
pub fn write_atomic(
    permit: PermitId,
    path: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
    options: &WriteOptions,
) -> WriteOutcome {
    match write_file(permit, path, bytes, cancel, options) {
        Ok(Durability::Confirmed) => WriteOutcome::Written,
        Ok(Durability::Uncertain) => WriteOutcome::DurabilityUncertain,
        Err(WriteError::Cancelled) => WriteOutcome::Cancelled,
        Err(WriteError::Io(_)) => WriteOutcome::Failed,
    }
}

/// Writes `bytes` to a sibling temp file, fsyncs, preserves permissions, and atomically replaces `path`. A destination
/// another program holds is waited for as long as [`WriteOptions::replace_patience`].
pub fn write_file(
    permit: PermitId,
    path: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
    options: &WriteOptions,
) -> Result<Durability, WriteError> {
    let target = platform_path(path);
    let temp = temp_path_for(&target, permit);
    let file = create_temp(&temp, &target)?;
    let written = fill_and_replace(permit, file, &temp, &target, bytes, cancel, options);
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

fn fill_and_replace(
    permit: PermitId,
    mut file: File,
    temp: &Path,
    target: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
    options: &WriteOptions,
) -> Result<Durability, WriteError> {
    let go_on = || {
        if cancel.load(Ordering::Acquire) {
            return Err(WriteError::Cancelled);
        }
        Ok(())
    };
    for chunk in bytes.chunks(options.chunk_size.max(1)) {
        go_on()?;
        file.write_all(chunk)?;
    }
    file.sync_all()?;
    if let Some(hook) = &options.before_publish {
        hook(permit);
    }
    go_on()?;
    drop(file);

    if options.reject_readonly_destination
        && let Ok(meta) = fs::metadata(target)
        && meta.permissions().readonly()
    {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
    }

    let deadline = Instant::now() + options.replace_patience;
    while let Err((kind, error)) = replace(temp, target, options) {
        go_on()?;
        if kind == PublishError::Fatal || Instant::now() >= deadline {
            return Err(error.into());
        }
        thread::sleep(Duration::from_millis(25));
    }

    Ok(sync_folder_of(target))
}

#[cfg(unix)]
fn sync_folder_of(target: &Path) -> Durability {
    let folder = target.parent().filter(|p| !p.as_os_str().is_empty());
    match File::open(folder.unwrap_or(Path::new("."))).and_then(|dir| dir.sync_all()) {
        Ok(()) => Durability::Confirmed,
        Err(_) => Durability::Uncertain,
    }
}

#[cfg(not(unix))]
fn sync_folder_of(_: &Path) -> Durability {
    Durability::Confirmed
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn only_the_temporary_file_of_a_save_counts_as_one() {
        let made = temp_path_for(Path::new("ep01.hss"), PermitId(7));
        assert!(is_temporary_file(&format!("ep/{}", made.display())));
        for own in [
            "ep01.hss",
            "ep.hikari-tmp-1-2",
            ".ep.hikari-tmp-1-2/ep01.hss",
            ".ep.hikari-tmp-notes",
            ".ep.hikari-tmp-1-2.hss",
        ] {
            assert!(!is_temporary_file(own), "{own}");
        }
    }

    #[test]
    fn a_held_destination_is_waited_for_and_a_failed_replacement_leaves_it_alone() {
        let dir = std::env::temp_dir().join(format!("hikari-file-port-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ep.ass");
        fs::write(&path, b"old").unwrap();
        let write = |permit, tries_held: usize, patience| {
            let tries = AtomicUsize::new(0);
            let options = WriteOptions {
                replace_patience: patience,
                publish: Some(Arc::new(move |temp, target| {
                    if tries.fetch_add(1, Ordering::Relaxed) < tries_held {
                        return Err(PublishError::Retryable);
                    }
                    fs::rename(temp, target).map_err(|_| PublishError::Fatal)
                })),
                ..WriteOptions::default()
            };
            write_file(
                PermitId(permit),
                &path,
                b"new",
                &AtomicBool::new(false),
                &options,
            )
        };
        assert!(matches!(
            write(1, usize::MAX, Duration::ZERO),
            Err(WriteError::Io(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        let written = write(2, 2, Duration::from_secs(60)).unwrap();
        assert_eq!(written, Durability::Confirmed);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
