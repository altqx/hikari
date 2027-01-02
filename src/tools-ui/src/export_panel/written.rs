use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A file an export wrote, and how it was left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WrittenFile {
    pub file: PathBuf,
    size: u64,
    changed: SystemTime,
}

impl WrittenFile {
    pub fn now(file: &Path) -> Option<Self> {
        let found = fs::metadata(file).ok()?;
        Some(Self {
            file: file.to_path_buf(),
            size: found.len(),
            changed: found.modified().ok()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct WrittenFiles(Vec<WrittenFile>);

impl WrittenFiles {
    pub fn add(&mut self, written: impl IntoIterator<Item = WrittenFile>) {
        for new in written {
            self.0.retain(|known| known.file != new.file);
            self.0.push(new);
        }
    }

    /// Whether `file` is still what an export of this document left there.
    pub fn is_as_written(&self, file: &Path) -> bool {
        let known = self.0.iter().find(|known| known.file == file);
        known.is_some_and(|known| WrittenFile::now(file).as_ref() == Some(known))
    }
}
