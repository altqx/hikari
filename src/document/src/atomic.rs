use crate::state::{LoadError, SaveError, WriteOutcome};
use hikari_file_port::{
    BeforePublishFn, Durability, PermitId, WriteError, WriteOptions, write_file,
};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const READ_CHUNK_BYTES: usize = 64 * 1024;
/// Default maximum byte size accepted by background subtitle loads (256 MiB).
pub const MAX_SUBTITLE_LOAD_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PREALLOC_BYTES: usize = 256 * 1024 * 1024;
const MAX_TEMP_ATTEMPTS: u32 = 32;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// A file as saves tell files apart: links followed, also when the file itself doesn't exist yet.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SaveTarget(PathBuf);

impl SaveTarget {
    /// As [`SaveTarget::of`], but without asking the drive, so links aren't followed.
    pub fn as_named(path: &Path) -> Self {
        if cfg!(windows) {
            Self(path.to_string_lossy().to_lowercase().into())
        } else {
            Self(path.to_path_buf())
        }
    }

    pub fn of(path: &Path) -> Self {
        let found = fs::canonicalize(path).ok().or_else(|| {
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
            let folder = fs::canonicalize(parent.unwrap_or(Path::new("."))).ok()?;
            Some(folder.join(path.file_name()?))
        });
        Self::as_named(found.as_deref().unwrap_or(path))
    }
}

/// Writes `bytes` to a sibling temp file, fsyncs it, preserves permissions, and atomically replaces `path`. Any error,
/// a failed fsync too, leaves `path` as it was.
pub fn atomic_write(
    path: &Path,
    bytes: &[u8],
    permissions_of: Option<&Path>,
) -> Result<WriteOutcome, SaveError> {
    let options = WriteOptions::default();
    replace_file(
        path,
        bytes,
        permissions_of,
        &AtomicBool::new(false),
        &options,
    )
}

/// As [`atomic_write`], but gives [`WriteOutcome::Cancelled`] and leaves `path` alone once `stop` is set.
/// `before_publish` may still set it: it runs when `bytes` are on the drive and `path` is about to be replaced.
pub fn atomic_write_unless(
    path: &Path,
    bytes: &[u8],
    stop: &AtomicBool,
    before_publish: BeforePublishFn,
) -> Result<WriteOutcome, SaveError> {
    let options = WriteOptions {
        before_publish: Some(before_publish),
        ..WriteOptions::default()
    };
    replace_file(path, bytes, None, stop, &options)
}

fn replace_file(
    path: &Path,
    bytes: &[u8],
    permissions_of: Option<&Path>,
    stop: &AtomicBool,
    options: &WriteOptions,
) -> Result<WriteOutcome, SaveError> {
    let failed = |err: std::io::Error| SaveError::Io(err.to_string());
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    let borrowed = permissions_of
        .filter(|_| !path.exists())
        .and_then(|source| fs::metadata(source).ok())
        .filter(fs::Metadata::is_file);

    let mut attempt = 1;
    let durability = loop {
        let permit = PermitId(TEMP_SEQ.fetch_add(1, Ordering::Relaxed));
        match write_file(permit, path, bytes, stop, options) {
            Ok(durability) => break durability,
            Err(WriteError::Io(err))
                if err.kind() == ErrorKind::AlreadyExists && attempt < MAX_TEMP_ATTEMPTS =>
            {
                attempt += 1;
            }
            Err(WriteError::Io(err)) => return Err(failed(err)),
            Err(WriteError::Cancelled) => return Ok(WriteOutcome::Cancelled),
        }
    };
    if let Some(meta) = borrowed {
        let _ = fs::set_permissions(path, meta.permissions());
    }
    Ok(match durability {
        Durability::Confirmed => WriteOutcome::Written,
        Durability::Uncertain => WriteOutcome::DurabilityUncertain,
    })
}

pub(crate) fn map_read_error(err: std::io::Error) -> LoadError {
    match err.kind() {
        ErrorKind::NotFound => LoadError::NotFound,
        ErrorKind::PermissionDenied => LoadError::AccessDenied,
        _ => LoadError::Io(err.to_string()),
    }
}

/// Reads `path` in 64 KiB chunks while checking `cancel` and publishing byte progress atomically.
pub fn read_file_cancellable(
    path: &Path,
    cancel: &AtomicBool,
    bytes_read: &AtomicU64,
    total_bytes: &AtomicU64,
    on_chunk: impl FnMut(u64, u64),
) -> Result<Vec<u8>, LoadError> {
    read_file_cancellable_bounded(
        path,
        MAX_SUBTITLE_LOAD_BYTES,
        false,
        cancel,
        bytes_read,
        total_bytes,
        on_chunk,
    )
}

/// Reads a regular file up to `max_bytes` in 64 KiB chunks while checking `cancel` and publishing byte progress.
pub fn read_file_cancellable_bounded(
    path: &Path,
    max_bytes: u64,
    reject_symlinks: bool,
    cancel: &AtomicBool,
    bytes_read: &AtomicU64,
    total_bytes: &AtomicU64,
    mut on_chunk: impl FnMut(u64, u64),
) -> Result<Vec<u8>, LoadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(LoadError::Cancelled);
    }
    if reject_symlinks {
        let sym = fs::symlink_metadata(path).map_err(map_read_error)?;
        if sym.file_type().is_symlink() || !sym.is_file() {
            return Err(LoadError::AccessDenied);
        }
    } else {
        let pre = fs::metadata(path).map_err(map_read_error)?;
        if !pre.is_file() {
            return Err(LoadError::AccessDenied);
        }
    }
    let mut file = File::open(path).map_err(map_read_error)?;
    let meta = file.metadata().map_err(map_read_error)?;
    if !meta.is_file() {
        return Err(LoadError::AccessDenied);
    }
    let len = meta.len();
    if len > max_bytes {
        return Err(LoadError::TooLarge { max_bytes });
    }
    total_bytes.store(len, Ordering::Relaxed);
    let reserve = usize::try_from(len.min(max_bytes))
        .unwrap_or(MAX_PREALLOC_BYTES)
        .min(MAX_PREALLOC_BYTES);
    let mut out = Vec::with_capacity(reserve);
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(LoadError::Cancelled);
        }
        let n = file.read(&mut chunk).map_err(map_read_error)?;
        if n == 0 {
            break;
        }
        let next_len = (out.len() as u64)
            .checked_add(n as u64)
            .ok_or(LoadError::TooLarge { max_bytes })?;
        if next_len > max_bytes {
            return Err(LoadError::TooLarge { max_bytes });
        }
        out.extend_from_slice(&chunk[..n]);
        let done = out.len() as u64;
        bytes_read.store(done, Ordering::Relaxed);
        on_chunk(done, len);
    }
    if len == 0 {
        total_bytes.store(out.len() as u64, Ordering::Relaxed);
    }
    Ok(out)
}
