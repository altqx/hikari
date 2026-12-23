use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{self, Component, Path, PathBuf};

use crate::mux::MuxError;
use crate::mux::error::not_writable;

/// Where `file` is, or will be, without links and `..`. Two spellings of one place are the same.
pub fn output_place(file: &Path) -> PathBuf {
    let place = resolved(file);
    if cfg!(any(windows, target_os = "macos")) {
        return place.to_string_lossy().to_lowercase().into();
    }
    place
}

/// The real path of the part of `file` that exists, and the rest without `..`.
pub fn resolved(file: &Path) -> PathBuf {
    let file = path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    if let Ok(real) = file.canonicalize() {
        return real;
    }
    let mut real = PathBuf::new();
    for part in file.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
            }
            Component::Prefix(_) | Component::RootDir => real.push(part),
            Component::Normal(name) => {
                real.push(name);
                if let Ok(found) = real.canonicalize() {
                    real = found;
                }
            }
        }
    }
    real
}

/// Subtitles are what a mux is made from, so it never takes their place, whatever it may replace.
/// A link counts as the file it leads to.
pub fn refuse_subtitles_as_output(output: &Path) -> Result<(), MuxError> {
    const SUBTITLES: [&str; 3] = ["hss", "ass", "ssa"];
    for file in [output, &follow_links(output)?] {
        let ending = file.extension().unwrap_or_default();
        if SUBTITLES.iter().any(|own| ending.eq_ignore_ascii_case(own)) {
            return Err(MuxError::OutputIsSubtitles {
                file: file.to_path_buf(),
            });
        }
    }
    Ok(())
}

pub(super) fn follow_links(output: &Path) -> Result<PathBuf, MuxError> {
    const MOST_LINKS: usize = 40;
    let mut target = output.to_path_buf();
    for _ in 0..MOST_LINKS {
        let Ok(link) = fs::read_link(&target) else {
            return Ok(target);
        };
        target = target.parent().unwrap_or(Path::new("")).join(link);
    }
    Err(not_writable(output)(io::Error::from(
        ErrorKind::InvalidInput,
    )))
}

/// Keeps every other mux, also one of another HikariSub, from the same unfinished file.
#[derive(Debug)]
pub(super) struct OutputLock {
    /// `None` on a drive that has no locks.
    held: Option<(File, PathBuf)>,
}

impl OutputLock {
    pub(super) fn take(partial: &Path, output: &Path) -> Result<Self, MuxError> {
        let place = partial.with_added_extension("lock");
        loop {
            let file = File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&place)
                .map_err(not_writable(&place))?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    return Err(MuxError::OutputBusy {
                        file: output.to_path_buf(),
                    });
                }
                Err(TryLockError::Error(_)) => {
                    drop(file);
                    let _ = fs::remove_file(&place);
                    return Ok(Self { held: None });
                }
            }
            if is_still_at(&file, &place).unwrap_or(false) {
                return Ok(Self {
                    held: Some((file, place)),
                });
            }
        }
    }
}

/// The mux that held the lock before removes its file, which others may have opened by then.
fn is_still_at(file: &File, place: &Path) -> io::Result<bool> {
    let held = same_file::Handle::from_file(file.try_clone()?)?;
    Ok(held == same_file::Handle::from_path(place)?)
}

impl Drop for OutputLock {
    fn drop(&mut self) {
        if let Some((file, place)) = self.held.take() {
            let _ = fs::remove_file(place);
            drop(file);
        }
    }
}
