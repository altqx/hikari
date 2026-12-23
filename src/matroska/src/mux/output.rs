use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{self, Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::mux::error::not_writable;
use crate::mux::{MkvToolNixTools, MuxError, MuxPlan, read_input_hashes};

pub(super) const CRC_TOKEN: &str = "{crc32}";
const CRC_DIGITS: usize = 8;
const UNLIKELY_PART: usize = 1000;
const IGNORES_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// A file that the user agreed to replace, as it was when they were asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgreedFile {
    pub file: PathBuf,
    stamp: Option<FileStamp>,
}

/// The files that a mux may replace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MayReplace {
    pub files: Vec<AgreedFile>,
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

    /// Makes `files` as they are now replaceable. Another file in the same place isn't.
    pub fn agree(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        let files = files.into_iter().map(|file| AgreedFile {
            stamp: FileStamp::of(&file),
            file,
        });
        self.files.extend(files);
    }

    /// The ones of `files` that the user wasn't asked about.
    pub fn not_agreed(&self, mut files: Vec<PathBuf>) -> Vec<PathBuf> {
        let agreed = self.files.iter();
        let agreed: Vec<_> = agreed
            .map(|agreed| (output_place(&agreed.file), agreed.stamp))
            .collect();
        files.retain(|file| !agreed.contains(&(output_place(file), FileStamp::of(file))));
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
        let has_parts = plan.has_numbered_parts();
        let output = path::absolute(&plan.output_path);
        let output = output.unwrap_or_else(|_| plan.output_path.clone());
        let place = match (output.parent(), output.file_name()) {
            (Some(folder), Some(name)) if has_parts => {
                let name = match IGNORES_CASE {
                    true => name.to_string_lossy().to_lowercase().into(),
                    false => name.to_owned(),
                };
                output_place(folder).join(name)
            }
            _ => output_place(&plan.output_path),
        };
        Self { place, has_parts }
    }

    pub fn meet(&self, other: &Self) -> bool {
        match (self.has_parts, other.has_parts) {
            (true, false) => self.include(&other.place),
            (false, true) => other.include(&self.place),
            _ => self.place == other.place,
        }
    }

    pub(super) fn include(&self, place: &Path) -> bool {
        match self.has_parts {
            true => is_likely_part(place, &self.place),
            false => self.place == place,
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

fn is_likely_part(file: &Path, output: &Path) -> bool {
    part_number(file, output).is_some_and(|number| number < UNLIKELY_PART)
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
    let stem = plain(output.file_stem()?);
    let rest = match stem.split_once(CRC_TOKEN) {
        Some((before, after)) => {
            let (crc32, rest) = name.strip_prefix(before)?.split_at_checked(CRC_DIGITS)?;
            let is_crc32 = crc32.bytes().all(|b| b.is_ascii_hexdigit());
            rest.strip_prefix(after).filter(|_| is_crc32)?
        }
        None => name.strip_prefix(&stem)?,
    };
    let rest = rest.strip_prefix('-')?;
    let digits = match output.extension() {
        Some(ending) => rest.strip_suffix(&plain(ending))?.strip_suffix('.')?,
        None => rest,
    };
    let is_padded = digits.len() == 3 || (digits.len() > 3 && !digits.starts_with('0'));
    let is_number = is_padded && digits.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| digits.parse().ok())?
}

fn files_beside(output: &Path) -> impl Iterator<Item = PathBuf> {
    let folder = output
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    let entries = fs::read_dir(folder.unwrap_or(Path::new("."))).into_iter();
    let entries = entries.flatten().flatten();
    entries.map(|entry| output.with_file_name(entry.file_name()))
}

pub(super) fn parts_in_folder(output: &Path) -> Vec<(usize, PathBuf)> {
    let mut parts: Vec<(usize, PathBuf)> = files_beside(output)
        .filter_map(|file| Some((part_number(&file, output)?, file)))
        .collect();
    parts.sort();
    parts
}

/// Without the numbers that are as likely a year or a height.
pub(super) fn likely_parts(output: &Path) -> Vec<(usize, PathBuf)> {
    let mut parts = parts_in_folder(output);
    parts.retain(|(number, _)| *number < UNLIKELY_PART);
    parts
}

/// What tells a file from another one that took its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub(super) size: u64,
    modified: Option<Duration>,
}

impl FileStamp {
    pub fn of(file: &Path) -> Option<Self> {
        let meta = fs::metadata(file).ok()?;
        let modified = meta.modified().ok();
        Some(Self {
            size: meta.len(),
            modified: modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()),
        })
    }
}

pub(super) struct Move {
    pub made: PathBuf,
    pub target: PathBuf,
    pub replaced: Option<FileStamp>,
}

fn exists(file: &Path) -> MuxError {
    MuxError::OutputExists {
        files: vec![file.to_path_buf()],
    }
}

fn move_to_free_place(from: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from).inspect_err(|_| {
            let _ = fs::remove_file(to);
        }),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
        // Drives without hard links: the empty file takes the name, and the rename takes its place.
        Err(_) => {
            File::create_new(to)?;
            fs::rename(from, to).inspect_err(|_| {
                let _ = fs::remove_file(to);
            })
        }
    }
}

fn put_new(made: &Path, target: &Path) -> Result<(), MuxError> {
    move_to_free_place(made, target).map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => exists(target),
        _ => not_writable(target)(error),
    })
}

fn set_aside(made: &Path, target: &Path, stamp: FileStamp) -> Result<PathBuf, MuxError> {
    let names = std::iter::once("old".to_owned()).chain((2..).map(|n| format!("{n}.old")));
    let mut names = names.map(|name| made.with_added_extension(name));
    let aside = names.find(|aside| aside.symlink_metadata().is_err());
    let aside = aside.unwrap_or_default();
    move_to_free_place(target, &aside).map_err(not_writable(target))?;
    if FileStamp::of(&aside) == Some(stamp) {
        return Ok(aside);
    }
    match move_to_free_place(&aside, target) {
        Ok(()) => Err(exists(target)),
        Err(error) => Err(MuxError::NotPutBack {
            files: vec![aside],
            reason: error.to_string(),
        }),
    }
}

/// Moves every file to its place, or none. Only a file that is still as its stamp says gives way.
pub(super) fn move_all(moves: &[Move]) -> Result<(), MuxError> {
    if let [only] = moves {
        return match only.replaced {
            None => put_new(&only.made, &only.target),
            stamp if stamp != FileStamp::of(&only.target) => Err(exists(&only.target)),
            Some(_) => fs::rename(&only.made, &only.target).map_err(not_writable(&only.target)),
        };
    }
    let mut asides: Vec<(PathBuf, &Path)> = Vec::new();
    let mut placed: Vec<&Move> = Vec::new();
    let result = moves.iter().try_for_each(|one| {
        if let Some(stamp) = one.replaced {
            let aside = set_aside(&one.made, &one.target, stamp)?;
            asides.push((aside, &one.target));
        }
        put_new(&one.made, &one.target)?;
        placed.push(one);
        Ok(())
    });
    let Err(why) = result else {
        for (aside, _) in asides {
            let _ = fs::remove_file(aside);
        }
        return Ok(());
    };
    for one in placed {
        let _ = move_to_free_place(&one.target, &one.made);
    }
    let (mut stuck, mut reason) = match &why {
        MuxError::NotPutBack { files, reason } => (files.clone(), reason.clone()),
        _ => (Vec::new(), String::new()),
    };
    for (aside, target) in asides {
        if let Err(error) = move_to_free_place(&aside, target) {
            stuck.push(aside);
            reason = error.to_string();
        }
    }
    if stuck.is_empty() {
        return Err(why);
    }
    Err(MuxError::NotPutBack {
        files: stuck,
        reason,
    })
}

/// What a mux that was cut off left of the old parts.
#[derive(Default)]
pub(super) struct OldParts {
    pub put_back: bool,
    pub left: Vec<PathBuf>,
}

pub(super) fn recover_old_parts(partial: &Path, output: &Path) -> OldParts {
    let part_of = |aside: &Path| {
        let part = aside.with_extension("");
        let without_number = part.with_extension("");
        [part, without_number]
            .iter()
            .find_map(|part| part_number(part, partial))
    };
    let mut asides: Vec<(usize, PathBuf)> = files_beside(partial)
        .filter(|file| file.extension() == Some(OsStr::new("old")))
        .filter_map(|file| Some((part_of(&file)?, file)))
        .collect();
    asides.sort_by_key(|(number, aside)| (*number, aside.as_os_str().len()));
    let is_known = !output.to_string_lossy().contains(CRC_TOKEN);
    let mut old = OldParts::default();
    for (number, aside) in asides {
        if is_known && move_to_free_place(&aside, &numbered(output, number)).is_ok() {
            old.put_back = true;
        } else {
            old.left.push(aside);
        }
    }
    old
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_give_way_together_and_never_to_a_file_that_was_not_expected() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-moves-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = |name: &str| folder.join(name);
        let write = |name: &str, text: &str| fs::write(file(name), text).unwrap();
        let holds = |expected: &[(&str, &str)]| {
            let entries = fs::read_dir(&folder).unwrap().flatten();
            let mut found: Vec<_> = entries
                .map(|entry| {
                    let text = fs::read_to_string(entry.path()).unwrap();
                    (entry.file_name().into_string().unwrap(), text)
                })
                .collect();
            found.sort();
            let expected = expected.iter().map(|(n, t)| (n.to_string(), t.to_string()));
            assert_eq!(found, expected.collect::<Vec<_>>());
        };
        let moves = |second: Option<FileStamp>| {
            let to = |made: &str, target: &str, replaced| Move {
                made: file(made),
                target: file(target),
                replaced,
            };
            let first = FileStamp::of(&file("1"));
            [to("made 1", "1", first), to("made 2", "2", second)]
        };
        for (name, text) in [
            ("1", "old"),
            ("2", "appeared"),
            ("made 1", "a"),
            ("made 2", "b"),
        ] {
            write(name, text);
        }
        let before = [
            ("1", "old"),
            ("2", "appeared"),
            ("made 1", "a"),
            ("made 2", "b"),
        ];
        let second = FileStamp::of(&file("2"));
        let other = FileStamp::of(&file("made 1"));
        for unexpected in [None, other] {
            let files = vec![file("2")];
            let refused = move_all(&moves(unexpected)).unwrap_err();
            assert_eq!(refused, MuxError::OutputExists { files });
            holds(&before);
        }
        let lone = &moves(None)[1..];
        assert!(matches!(move_all(lone), Err(MuxError::OutputExists { .. })));

        fs::remove_file(file("made 2")).unwrap();
        assert!(matches!(
            move_all(&moves(second)),
            Err(MuxError::NotWritable { .. })
        ));
        holds(&before[..3]);

        write("made 2", "b");
        move_all(&moves(second)).unwrap();
        holds(&[("1", "a"), ("2", "b")]);
        fs::remove_dir_all(folder).unwrap();
    }
}
