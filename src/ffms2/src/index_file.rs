use std::fs;
use std::path::Path;

use crate::media::{Index, Indexer, MediaError};
use crate::sys;

pub fn first_audio_track(indexer: &Indexer) -> Option<i32> {
    (0..indexer.track_count()).find(|&track| indexer.track_type(track) == sys::TRACK_AUDIO)
}

/// Uses `index_file` when it belongs to `source` and isn't older, else indexes `source` and
/// writes `index_file`. A file that can't be written only costs the next open its speed.
pub fn read_or_index(
    source: &Path,
    mut indexer: Indexer,
    audio_track: Option<i32>,
    index_file: Option<&Path>,
    ignore_errors: bool,
    progress: &mut dyn FnMut(i64, i64) -> bool,
) -> Result<Index, MediaError> {
    if let Some(index) = index_file.and_then(|file| read_current(source, file)) {
        return Ok(index);
    }
    if audio_track.is_some() {
        indexer.index_audio(audio_track);
    }
    let index = indexer.index(ignore_errors, progress)?;
    if let Some(file) = index_file {
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = index.write(file.as_os_str().as_encoded_bytes());
    }
    Ok(index)
}

/// The index in `index_file` if it belongs to `source` and isn't older.
pub fn read_current(source: &Path, index_file: &Path) -> Option<Index> {
    let modified = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    let written = modified(index_file)?;
    if modified(source).is_some_and(|changed| changed > written) {
        return None;
    }
    let index = Index::read(index_file.as_os_str().as_encoded_bytes()).ok()?;
    index
        .belongs_to(source.as_os_str().as_encoded_bytes())
        .ok()?;
    Some(index)
}
