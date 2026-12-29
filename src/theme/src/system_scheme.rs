use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_CACHE_BYTES: usize = 64;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Operating system light/dark colour-scheme preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SystemColorScheme {
    #[default]
    Unknown,
    Dark,
    Light,
}

/// Reads the cached colour scheme (`light` or `dark`) from `path`, refusing symlinks and oversized files.
pub fn read_cached_scheme(path: &Path) -> SystemColorScheme {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return SystemColorScheme::Unknown;
    };
    if !meta.file_type().is_file() {
        return SystemColorScheme::Unknown;
    }
    let Ok(file) = File::open(path) else {
        return SystemColorScheme::Unknown;
    };
    let mut buf = Vec::new();
    if file
        .take((MAX_CACHE_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() > MAX_CACHE_BYTES
    {
        return SystemColorScheme::Unknown;
    }
    match std::str::from_utf8(&buf).ok().map(str::trim) {
        Some("light") => SystemColorScheme::Light,
        Some("dark") => SystemColorScheme::Dark,
        _ => SystemColorScheme::Unknown,
    }
}

fn replace_file(tmp: &Path, target: &Path) -> io::Result<()> {
    match fs::rename(tmp, target) {
        Ok(()) => Ok(()),
        Err(err) => {
            #[cfg(windows)]
            {
                if let Ok(meta) = fs::symlink_metadata(target)
                    && meta.file_type().is_symlink()
                {
                    return Err(err);
                }
                let _ = fs::remove_file(target);
                fs::rename(tmp, target)
            }
            #[cfg(not(windows))]
            {
                Err(err)
            }
        }
    }
}

/// Atomically writes `light\n` or `dark\n` to `path`, or removes it for `Unknown`, refusing symlink
/// targets.
pub fn write_cached_scheme(path: &Path, scheme: SystemColorScheme) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return false;
    }
    let payload: &[u8] = match scheme {
        SystemColorScheme::Light => b"light\n",
        SystemColorScheme::Dark => b"dark\n",
        SystemColorScheme::Unknown => {
            return match fs::remove_file(path) {
                Ok(()) => true,
                Err(err) => err.kind() == io::ErrorKind::NotFound,
            };
        }
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let pid = std::process::id();
    let mut tmp = None;
    let mut file = None;
    for _ in 0..16 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut candidate: OsString = path.as_os_str().to_os_string();
        candidate.push(format!(".tmp.{pid}.{seq}"));
        let candidate_path = std::path::PathBuf::from(candidate);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate_path)
        {
            Ok(f) => {
                tmp = Some(candidate_path);
                file = Some(f);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return false,
        }
    }
    let (Some(tmp_path), Some(mut handle)) = (tmp, file) else {
        return false;
    };
    let result = (|| -> io::Result<()> {
        handle.write_all(payload)?;
        handle.sync_all()?;
        drop(handle);
        replace_file(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    true
}
