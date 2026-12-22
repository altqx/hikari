use hikari_hss::{IncludeError, IncludeResolver, MAX_TOTAL_INCLUDED_BYTES};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// Reads `include:` targets for one file, and only from inside its project.
#[derive(Debug, Clone)]
pub struct FsIncludeResolver {
    folder: PathBuf,
    project: Option<PathBuf>,
}

impl FsIncludeResolver {
    /// Without a project, or when `file` isn't in it, includes stay in the file's own folder.
    pub fn new(file: &Path, project: Option<&Path>) -> Self {
        Self {
            folder: file.parent().map(Path::to_path_buf).unwrap_or_default(),
            project: project.map(Path::to_path_buf),
        }
    }

    fn root(&self) -> std::io::Result<PathBuf> {
        let current = Path::new(".");
        let folder = if self.folder.as_os_str().is_empty() {
            current
        } else {
            &self.folder
        };
        let folder = fs::canonicalize(folder)?;
        let project = self
            .project
            .as_ref()
            .and_then(|project| fs::canonicalize(project).ok())
            .filter(|project| folder.starts_with(project));
        Ok(project.unwrap_or(folder))
    }
}

impl IncludeResolver for FsIncludeResolver {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        let failed = |error: std::io::Error| match error.kind() {
            ErrorKind::NotFound => IncludeError::NotFound(rel_path.to_owned()),
            kind => IncludeError::Io(kind.to_string()),
        };
        let path = fs::canonicalize(self.folder.join(rel_path)).map_err(failed)?;
        if !path.starts_with(self.root().map_err(failed)?) {
            return Err(IncludeError::OutsideProject(rel_path.to_owned()));
        }
        if !fs::metadata(&path).map_err(failed)?.is_file() {
            return Err(IncludeError::InvalidPath(rel_path.to_owned()));
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .map_err(failed)?
            .take(MAX_TOTAL_INCLUDED_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        if bytes.len() > MAX_TOTAL_INCLUDED_BYTES {
            return Err(IncludeError::ByteLimitExceeded {
                limit: MAX_TOTAL_INCLUDED_BYTES,
            });
        }
        Ok(bytes)
    }
}
