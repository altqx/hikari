use crate::state::{LoadError, SaveError, WriteOutcome};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const READ_CHUNK_BYTES: usize = 64 * 1024;
const MAX_PREALLOC_BYTES: usize = 256 * 1024 * 1024;
const MAX_TEMP_ATTEMPTS: u32 = 32;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_path_for(path: &Path) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut name = OsString::from(".");
    if let Some(file_name) = path.file_name() {
        name.push(file_name);
    } else {
        name.push("hikari");
    }
    name.push(format!(".hikari-tmp-{pid}-{seq}"));
    path.with_file_name(name)
}

fn create_temp_file(path: &Path) -> Result<(PathBuf, File), SaveError> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let candidate = temp_path_for(path);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(SaveError::Io(err.to_string())),
        }
    }
    Err(SaveError::Io(String::from(
        "could not allocate a unique temporary file",
    )))
}

/// Writes `bytes` to a sibling temp file, fsyncs it, preserves permissions, and atomically replaces `path`.
pub fn atomic_write(
    path: &Path,
    bytes: &[u8],
    permissions_of: Option<&Path>,
) -> Result<WriteOutcome, SaveError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| SaveError::Io(err.to_string()))?;
    }

    let existing_permissions = fs::metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .or_else(|| {
            permissions_of
                .and_then(|source| fs::metadata(source).ok())
                .filter(|meta| meta.is_file())
        })
        .map(|meta| meta.permissions());

    let (temp_path, mut file) = create_temp_file(path)?;

    let write_result = (|| -> Result<bool, std::io::Error> {
        if let Some(permissions) = existing_permissions {
            let _ = fs::set_permissions(&temp_path, permissions);
        }
        file.write_all(bytes)?;
        let synced = file.sync_all().is_ok();
        Ok(synced)
    })();

    drop(file);

    let synced = match write_result {
        Ok(synced) => synced,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(SaveError::Io(err.to_string()));
        }
    };

    if let Err(err) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(SaveError::Io(err.to_string()));
    }

    Ok(if synced {
        WriteOutcome::Written
    } else {
        WriteOutcome::DurabilityUncertain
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
    mut on_chunk: impl FnMut(u64, u64),
) -> Result<Vec<u8>, LoadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(LoadError::Cancelled);
    }
    let mut file = File::open(path).map_err(map_read_error)?;
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    total_bytes.store(len, Ordering::Relaxed);
    let reserve = usize::try_from(len)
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
