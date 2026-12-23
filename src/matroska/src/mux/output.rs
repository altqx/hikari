use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{self, Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::mux::error::not_writable;
use crate::mux::{MkvToolNixTools, MuxError, MuxPlan, read_input_hashes};

const IGNORES_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// The files that a mux may replace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MayReplace {
    /// The ones that the user was asked about.
    pub files: Vec<PathBuf>,
    /// Every one that HikariSub muxed.
    pub muxed: bool,
    pub anything: bool,
}

impl MayReplace {
    pub fn anything() -> Self {
        Self {
            anything: true,
            ..Self::default()
        }
    }

    pub fn only_muxed() -> Self {
        Self {
            muxed: true,
            ..Self::default()
        }
    }

    /// The ones of `files` that the user wasn't asked about.
    pub fn not_agreed(&self, mut files: Vec<PathBuf>) -> Vec<PathBuf> {
        let agreed: Vec<PathBuf> = self.files.iter().map(|file| output_place(file)).collect();
        files.retain(|file| !agreed.contains(&output_place(file)));
        files
    }

    /// Fails with the ones of `files` that may not be replaced.
    pub fn refuse_others(
        &self,
        tools: &MkvToolNixTools,
        files: Vec<PathBuf>,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), MuxError> {
        if self.anything {
            return Ok(());
        }
        let mut others = Vec::new();
        for file in self.not_agreed(files) {
            let is_muxed = match self.muxed.then(|| read_input_hashes(tools, &file, cancel)) {
                Some(Err(MuxError::Cancelled)) => return Err(MuxError::Cancelled),
                Some(Ok(hashes)) => !hashes.is_empty(),
                _ => false,
            };
            if !is_muxed {
                others.push(file);
            }
        }
        if others.is_empty() {
            return Ok(());
        }
        Err(MuxError::OutputExists { files: others })
    }
}

/// The places that a mux writes: one file, or every part of a split one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputPlaces {
    place: PathBuf,
    has_parts: bool,
}

impl OutputPlaces {
    pub fn of(plan: &MuxPlan) -> Self {
        Self {
            place: output_place(&plan.output_path),
            has_parts: plan.has_numbered_parts(),
        }
    }

    pub fn meet(&self, other: &Self) -> bool {
        match (self.has_parts, other.has_parts) {
            (true, false) => part_number(&other.place, &self.place).is_some(),
            (false, true) => part_number(&self.place, &other.place).is_some(),
            _ => self.place == other.place,
        }
    }

    pub(super) fn is_unknown(&self) -> bool {
        self.place.as_os_str().is_empty()
    }
}

/// The name that mkvmerge gives part `number` of a split `output`.
pub(super) fn numbered(output: &Path, number: usize) -> PathBuf {
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    let part = output.with_file_name(format!("{stem}-{number:03}"));
    match output.extension() {
        Some(ending) => part.with_added_extension(ending),
        None => part,
    }
}

fn part_number(file: &Path, output: &Path) -> Option<usize> {
    let plain = |name: &OsStr| {
        let name = name.to_string_lossy();
        match IGNORES_CASE {
            true => name.to_lowercase(),
            false => name.into_owned(),
        }
    };
    if file.parent() != output.parent() {
        return None;
    }
    let name = plain(file.file_name()?);
    let rest = name.strip_prefix(&plain(output.file_stem()?))?;
    let rest = rest.strip_prefix('-')?;
    let digits = match output.extension() {
        Some(ending) => rest.strip_suffix(&plain(ending))?.strip_suffix('.')?,
        None => rest,
    };
    let is_number = digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| digits.parse().ok())?
}

/// Everything in the folder of `output` that has the name of one of its parts, by number.
pub(super) fn parts_in_folder(output: &Path) -> Vec<(usize, PathBuf)> {
    let folder = output
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let entries = fs::read_dir(folder.unwrap_or(Path::new("."))).into_iter();
    let mut parts: Vec<(usize, PathBuf)> = entries
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = output.with_file_name(entry.file_name());
            Some((part_number(&file, output)?, file))
        })
        .collect();
    parts.sort();
    parts
}

/// Moves every file to its place, or none. What was there is only gone once all are moved.
pub(super) fn move_all(moves: &[(PathBuf, PathBuf)]) -> Result<(), MuxError> {
    if let [(made, target)] = moves {
        return fs::rename(made, target).map_err(not_writable(target));
    }
    let mut done: Vec<(&Path, &Path, Option<PathBuf>)> = Vec::new();
    for (made, target) in moves {
        let old = target.exists().then(|| made.with_added_extension("old"));
        let set_aside = old.as_ref().map_or(Ok(()), |old| fs::rename(target, old));
        let moved = set_aside.and_then(|()| {
            fs::rename(made, target).inspect_err(|_| {
                if let Some(old) = &old {
                    let _ = fs::rename(old, target);
                }
            })
        });
        if let Err(error) = moved {
            for (made, target, old) in done.into_iter().rev() {
                let _ = fs::rename(target, made);
                if let Some(old) = old {
                    let _ = fs::rename(old, target);
                }
            }
            return Err(not_writable(target)(error));
        }
        done.push((made, target, old));
    }
    for (_, _, old) in done {
        let _ = old.map(fs::remove_file);
    }
    Ok(())
}

/// Where `file` is, or will be, without links and `..`. Two spellings of one place are the same.
pub fn output_place(file: &Path) -> PathBuf {
    let place = resolved(file);
    if IGNORES_CASE {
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
