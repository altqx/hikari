//! When a saved index is used, and where a new one is written.

use crate::backend::{Index, MediaBackend};
use std::fs;
use std::path::PathBuf;

/// A UTF-8 path from the host. On Unix any bytes pass, as FFMS2 takes them.
fn path_of(bytes: &[u8]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes).ok().map(PathBuf::from)
    }
}

/// The saved index, when it exists, isn't older than the source, and belongs to it. FFMS2 matches an index only by
/// the file's size and a hash of its ends, so the age check catches an edited file.
pub fn read<B: MediaBackend>(backend: &B, source: &[u8], index_file: &[u8]) -> Option<B::Index> {
    if index_file.is_empty() {
        return None;
    }
    let saved = path_of(index_file)?;
    if !saved.exists() {
        return None;
    }
    let modified =
        |path: Option<PathBuf>| path.and_then(|path| fs::metadata(path).ok()?.modified().ok());
    if let (Some(source_time), Some(index_time)) =
        (modified(path_of(source)), modified(Some(saved)))
        && source_time > index_time
    {
        return None;
    }
    let index = backend.read_index(index_file).ok()?;
    index.belongs_to(source).is_ok().then_some(index)
}

/// Saves the index, making its folder. False when there is no file or the write failed, which is only logged.
pub fn write(index: &impl Index, index_file: &[u8]) -> bool {
    if index_file.is_empty() {
        return false;
    }
    if let Some(folder) = path_of(index_file)
        .as_deref()
        .and_then(|path| path.parent())
    {
        let _ = fs::create_dir_all(folder);
    }
    match index.write(index_file) {
        Ok(()) => true,
        Err(error) => {
            eprintln!(
                "Cannot save index, error {} occurred",
                String::from_utf8_lossy(&error.0)
            );
            false
        }
    }
}

/// When the index file can't be written: a temporary file for the audio box's helper to read.
pub fn hand_off(index: &impl Index, handoff_file: &[u8]) -> bool {
    if handoff_file.is_empty() {
        return false;
    }
    match index.write(handoff_file) {
        Ok(()) => true,
        Err(error) => {
            eprintln!(
                "Cannot hand the index over, error {} occurred",
                String::from_utf8_lossy(&error.0)
            );
            false
        }
    }
}
