use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

pub const MAX_OWNED_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const FOLDER_LOCK_NAME: &str = ".settings.lock";

/// 1-based line and column of a parse error; 0 when the failure has no position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseFailure {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// A corrupt or unreadable owned file kept aside on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProblem {
    pub file: PathBuf,
    /// `<name>.broken` (or `.broken-2`, ...); `None` if the file could not be moved.
    pub kept_as: Option<PathBuf>,
    pub failure: ParseFailure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Missing,
    Read,
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLoad {
    pub state: FileState,
    pub problem: Option<FileProblem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion {
    NotNeeded,
    Converted,
    Failed,
}

/// 1-based line and column at byte `offset`; the column counts UTF-8 characters.
pub fn line_column_at(text: &str, offset: usize) -> (usize, usize) {
    let clamped = offset.min(text.len());
    let mut line = 1usize;
    let mut start = 0usize;
    for (idx, b) in text.as_bytes()[..clamped].iter().enumerate() {
        if *b == b'\n' {
            line += 1;
            start = idx + 1;
        }
    }
    let column = 1 + text.as_bytes()[start..clamped]
        .iter()
        .filter(|&&b| (b & 0xC0) != 0x80)
        .count();
    (line, column)
}

/// `None` when `1 <= version <= supported`, else the failure describing why the version is rejected.
pub fn check_file_version(version: Option<i64>, supported: i64) -> Option<ParseFailure> {
    let Some(version) = version else {
        return Some(ParseFailure {
            line: 0,
            column: 0,
            message: String::from("It has no version number."),
        });
    };
    if version < 1 {
        return Some(ParseFailure {
            line: 0,
            column: 0,
            message: format!("Its version {version} is not a version number."),
        });
    }
    if version > supported {
        return Some(ParseFailure {
            line: 0,
            column: 0,
            message: format!(
                "It is version {version}, newer than this HikariSub reads ({supported})."
            ),
        });
    }
    None
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn broken_name(path: &Path) -> PathBuf {
    let mut candidate = with_suffix(path, ".broken");
    let mut n = 2u32;
    while candidate.exists() {
        candidate = with_suffix(path, &format!(".broken-{n}"));
        n += 1;
    }
    candidate
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn read_bounded_utf8(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_OWNED_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_OWNED_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds maximum size",
        ));
    }
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Cooperative process- and handle-level folder lock backed by `<folder>/.settings.lock`.
pub struct FolderLock {
    _file: File,
}

impl FolderLock {
    /// Attempts a non-blocking exclusive lock on `<folder>/.settings.lock`, refusing symlinks.
    pub fn try_lock(folder: &Path) -> io::Result<Option<Self>> {
        if !folder.as_os_str().is_empty() {
            fs::create_dir_all(folder)?;
        }
        let path = folder.join(FOLDER_LOCK_NAME);
        if is_symlink(&path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "lock path is a symlink",
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        if is_symlink(&path) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "lock path is a symlink",
            ));
        }
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err),
        }
    }
}

/// Reads a regular UTF-8 file (bounded to 16 MiB, refusing symlinks), returning `None` on failure.
pub fn read_owned_file(path: &Path) -> Option<String> {
    read_bounded_utf8(path).ok()
}

pub fn replace_file(temporary: &Path, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Defender and the search indexer briefly hold new files without FILE_SHARE_DELETE.
        let mut tries = 0u32;
        loop {
            match fs::rename(temporary, target) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let held = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(32 | 33));
                    let readonly = fs::metadata(target)
                        .map(|m| m.permissions().readonly())
                        .unwrap_or(false);
                    if !held || tries >= 10 || readonly {
                        return Err(err);
                    }
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(temporary, target)
    }
}

/// Writes `bytes` to `path` via a synced `<path>.writing` and rename, keeping existing permissions
/// (or copying those of `permissions_of` when creating a new file).
pub fn write_file_atomically(
    path: &Path,
    bytes: &[u8],
    permissions_of: Option<&Path>,
) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let temporary = with_suffix(path, ".writing");
    if is_symlink(path) || is_symlink(&temporary) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to write through symlink",
        ));
    }
    let preserved_permissions = fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .or_else(|| {
            permissions_of
                .and_then(|p| fs::symlink_metadata(p).ok())
                .filter(|m| m.is_file())
        })
        .map(|m| m.permissions());

    let write_res = (|| -> io::Result<()> {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Some(perms) = preserved_permissions {
            let _ = fs::set_permissions(&temporary, perms);
        }
        replace_file(&temporary, path)
    })();

    if write_res.is_err() {
        #[cfg(windows)]
        if let Ok(meta) = fs::symlink_metadata(&temporary) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(&temporary, perms);
            }
        }
        let _ = fs::remove_file(&temporary);
    }
    write_res
}

/// Where `path` of the project at `root` really is. Refuses a `path` that leaves the project, by its
/// own parts or through a linked folder on the way.
pub fn resolve_in_project(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let outside = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to leave the project",
        )
    };
    let inside = path.strip_prefix(root).map_err(|_| outside())?;
    let name = inside.file_name().ok_or_else(outside)?;
    let real_root = fs::canonicalize(root)?;
    let mut folder = real_root.clone();
    for part in inside.parent().into_iter().flat_map(Path::components) {
        let Component::Normal(part) = part else {
            return Err(outside());
        };
        folder.push(part);
        if fs::symlink_metadata(&folder).is_ok() {
            folder = fs::canonicalize(&folder)?;
            if !folder.starts_with(&real_root) {
                return Err(outside());
            }
        }
    }
    Ok(folder.join(name))
}

/// [`write_file_atomically`] for a file of the project at `root`, placed by [`resolve_in_project`]
/// before anything is created there.
pub fn write_in_project(root: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_file_atomically(&resolve_in_project(root, path)?, bytes, None)
}

/// Loads `path` through `parse`; if parsing or reading fails, moves the file aside to `<path>.broken`.
pub fn load_owned_file(
    path: &Path,
    parse: impl FnOnce(&str) -> Result<(), ParseFailure>,
) -> FileLoad {
    let mut load = load_owned_file_in_place(path, parse);
    if let Some(problem) = &mut load.problem
        && fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
    {
        let kept = broken_name(path);
        problem.kept_as = fs::rename(path, &kept).ok().map(|()| kept);
    }
    load
}

/// Loads `path` through `parse`, and leaves a file that can't be read where it is.
pub fn load_owned_file_in_place(
    path: &Path,
    parse: impl FnOnce(&str) -> Result<(), ParseFailure>,
) -> FileLoad {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return FileLoad {
            state: FileState::Missing,
            problem: None,
        };
    };
    let failure = if !meta.is_file() {
        Some(ParseFailure {
            line: 0,
            column: 0,
            message: String::from("It is not a regular file."),
        })
    } else {
        match read_bounded_utf8(path) {
            Ok(text) => parse(&text).err(),
            Err(_) => Some(ParseFailure {
                line: 0,
                column: 0,
                message: String::from("It could not be read."),
            }),
        }
    };
    let Some(failure) = failure else {
        return FileLoad {
            state: FileState::Read,
            problem: None,
        };
    };
    FileLoad {
        state: FileState::Broken,
        problem: Some(FileProblem {
            file: path.to_path_buf(),
            kept_as: None,
            failure,
        }),
    }
}

/// Runs `convert` once when `target` does not exist and `legacy` does; renames `legacy` to
/// `<legacy>.old` on success.
pub fn convert_once(target: &Path, legacy: &Path, convert: impl FnOnce() -> bool) -> Conversion {
    if target.exists() || !legacy.exists() {
        return Conversion::NotNeeded;
    }
    if !convert() {
        return Conversion::Failed;
    }
    let old = with_suffix(legacy, ".old");
    if old.exists() {
        let _ = fs::remove_file(&old);
    }
    let _ = fs::rename(legacy, &old);
    Conversion::Converted
}
