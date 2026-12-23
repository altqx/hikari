use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The finished FFMS2 index of a video and one of its audio tracks. Clones share the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaIndex {
    audio_track: Option<i32>,
    file: Arc<IndexFile>,
}

#[derive(Debug, PartialEq, Eq)]
struct IndexFile {
    path: PathBuf,
    is_temporary: bool,
}

impl Drop for IndexFile {
    fn drop(&mut self) {
        if self.is_temporary {
            let _ = std::fs::remove_file(&self.path);
            if let Some(folder) = self.path.parent() {
                let _ = std::fs::remove_dir(folder);
            }
        }
    }
}

impl MediaIndex {
    pub fn saved(path: PathBuf, audio_track: Option<i32>) -> Self {
        Self::new(path, audio_track, false)
    }

    /// An index alone in its folder; both go away with the last clone.
    pub fn temporary(path: PathBuf, audio_track: Option<i32>) -> Self {
        Self::new(path, audio_track, true)
    }

    fn new(path: PathBuf, audio_track: Option<i32>, is_temporary: bool) -> Self {
        Self {
            audio_track,
            file: Arc::new(IndexFile { path, is_temporary }),
        }
    }

    /// The indexed audio track, `None` for a video without sound.
    pub fn audio_track(&self) -> Option<i32> {
        self.audio_track
    }

    pub fn file(&self) -> &Path {
        &self.file.path
    }

    pub fn is_temporary(&self) -> bool {
        self.file.is_temporary
    }
}
