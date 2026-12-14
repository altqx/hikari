use hikari_hss::{IncludeError, IncludeResolver, MAX_TOTAL_INCLUDED_BYTES};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Reads `include:` targets from the folder of the file that names them.
#[derive(Debug, Clone)]
pub struct FsIncludeResolver {
    folder: PathBuf,
}

impl FsIncludeResolver {
    pub fn beside(file: &Path) -> Self {
        Self {
            folder: file.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }
}

fn map_error(rel_path: &str, error: &std::io::Error) -> IncludeError {
    match error.kind() {
        ErrorKind::NotFound => IncludeError::NotFound(rel_path.to_owned()),
        kind => IncludeError::Io(kind.to_string()),
    }
}

impl IncludeResolver for FsIncludeResolver {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        let path = self.folder.join(rel_path);
        let len = fs::metadata(&path)
            .map_err(|e| map_error(rel_path, &e))?
            .len();
        if len > MAX_TOTAL_INCLUDED_BYTES as u64 {
            return Err(IncludeError::ByteLimitExceeded {
                limit: MAX_TOTAL_INCLUDED_BYTES,
            });
        }
        fs::read(&path).map_err(|e| map_error(rel_path, &e))
    }
}
