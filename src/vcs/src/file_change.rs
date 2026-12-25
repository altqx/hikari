use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_file_port::{PermitId, WriteOptions, WriteOutcome, write_atomic};
use hikari_hss::{HssDiffRow, diff_hss, stage_row};

use crate::ass_diff::{apply_rows, revert_rows};
use crate::engine::{GitEngine, TimeLimit, check_output, svec, validate_ref_syntax};
use crate::error::{VcsFailure, VcsProblem};
use crate::text_diff::{TextHunk, apply_hunks, revert_hunks};
use crate::types::TrustMode;

/// Git looks this far into a file for a NUL byte to tell binary files from text.
pub(crate) const BINARY_CHECK: usize = 8000;
const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/";
const REGULAR_FILES: [&str; 2] = ["100644", "100755"];

/// Which two sides of a file to compare, the older one first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compared {
    /// What is staged, and the file on disk.
    WorkingTree,
    /// The last commit, and what is staged.
    Staged,
    /// A file in conflict before the merge, and on disk with its conflict markers.
    Unmerged,
    /// A commit's first parent, and the commit.
    Commit(String),
    Between {
        base: String,
        head: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FileVersion {
    /// The file isn't on this side.
    Missing,
    Text(Vec<u8>),
    Binary {
        size: u64,
    },
    TooLarge {
        size: u64,
    },
}

/// One file as it is on the two sides of a comparison.
///
/// For the working tree, both sides have the line endings and filters of files on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// Its name on the older side, when that is another one.
    pub old_path: Option<String>,
    pub compared: Compared,
    pub old: FileVersion,
    pub new: FileVersion,
}

/// A part of a [`FileChange`] to stage, unstage or discard.
#[derive(Debug, Clone, Copy)]
pub enum ChangedPart<'a> {
    /// Rows of [`crate::diff_ass`] of the two sides.
    Lines(&'a [usize]),
    /// A row of [`hikari_hss::diff_hss`] of the two sides.
    Block(&'a HssDiffRow),
    /// Hunks of [`crate::diff_text`] of the two sides.
    Hunks(&'a [TextHunk]),
}

struct StoredFile {
    id: String,
    size: u64,
}

impl GitEngine {
    pub fn file_change(
        &self,
        repo: &Path,
        path: &str,
        old_path: Option<&str>,
        compared: Compared,
    ) -> Result<FileChange, VcsFailure> {
        let was_at = old_path.unwrap_or(path);
        require_repository_path(path)?;
        require_repository_path(was_at)?;
        let (old, new) = match &compared {
            Compared::WorkingTree => {
                let [stored] = self.find_stored(repo, [format!(":0:{was_at}")])?;
                let old = self.stored_as_on_disk(repo, was_at, stored)?;
                (old, self.on_disk(repo, path)?)
            }
            Compared::Unmerged => {
                let names = [format!(":2:{was_at}"), format!(":0:{was_at}")];
                let [before, staged] = self.find_stored(repo, names)?;
                let old = self.stored_as_on_disk(repo, was_at, before.or(staged))?;
                (old, self.on_disk(repo, path)?)
            }
            Compared::Staged => self.stored_sides(
                repo,
                was_at,
                format!("HEAD:{was_at}"),
                path,
                format!(":0:{path}"),
            )?,
            Compared::Commit(commit) => {
                validate_ref_syntax(commit)?;
                let (old, new) = (format!("{commit}^1:{was_at}"), format!("{commit}:{path}"));
                self.stored_sides(repo, was_at, old, path, new)?
            }
            Compared::Between { base, head } => {
                validate_ref_syntax(base)?;
                validate_ref_syntax(head)?;
                self.stored_sides(
                    repo,
                    was_at,
                    format!("{base}:{was_at}"),
                    path,
                    format!("{head}:{path}"),
                )?
            }
        };
        Ok(FileChange {
            path: path.to_owned(),
            old_path: old_path.map(str::to_owned),
            compared,
            old,
            new,
        })
    }

    /// Stages a part of a [`Compared::WorkingTree`] change. Like [`GitEngine::unstage_part`] and
    /// [`GitEngine::discard_part`], it refuses with [`VcsProblem::ChangedMeanwhile`] when the
    /// file isn't as `change` shows it any more.
    pub fn stage_part(
        &self,
        repo: &Path,
        change: &FileChange,
        part: ChangedPart<'_>,
    ) -> Result<(), VcsFailure> {
        let (old, new) = self.sides_for(repo, change, &Compared::WorkingTree)?;
        let contents = match part {
            ChangedPart::Lines(rows) => apply_rows(old, new, rows),
            ChangedPart::Block(row) => stage_row(old, new, row).ok().map(String::into_bytes),
            ChangedPart::Hunks(hunks) => apply_hunks(old, new, hunks),
        };
        let mode = self.staged_mode(repo, &change.path)?;
        let filtered = format!("--path={}", change.path);
        // `git add` keeps line ends that the index already has, and `hash-object` doesn't.
        let how = if self.is_staged_with_crlf(repo, &change.path, old)? {
            "--no-filters"
        } else {
            &filtered
        };
        let id = self.store(repo, &[how], &contents.ok_or_else(not_in_parts)?)?;
        self.set_staged(repo, &change.path, &mode, &id)
    }

    fn is_staged_with_crlf(
        &self,
        repo: &Path,
        path: &str,
        text: &[u8],
    ) -> Result<bool, VcsFailure> {
        if !text.windows(2).any(|pair| pair == b"\r\n") {
            return Ok(false);
        }
        let args = svec(&["cat-file", "blob", &format!(":0:{path}")]);
        let out = self.run_untrusted(repo, &args, self.file_bytes(), b"")?;
        check_output(&out, repo)?;
        Ok(out.stdout == text)
    }

    /// Takes a part of a [`Compared::Staged`] change out of what is staged.
    pub fn unstage_part(
        &self,
        repo: &Path,
        change: &FileChange,
        part: ChangedPart<'_>,
    ) -> Result<(), VcsFailure> {
        let (old, new) = self.sides_for(repo, change, &Compared::Staged)?;
        let contents = part.reverted(old, new).ok_or_else(not_in_parts)?;
        let mode = self.staged_mode(repo, &change.path)?;
        let id = self.store(repo, &["--no-filters"], &contents)?;
        self.set_staged(repo, &change.path, &mode, &id)
    }

    /// Puts a part of a [`Compared::WorkingTree`] change on disk back to what is staged.
    pub fn discard_part(
        &self,
        repo: &Path,
        change: &FileChange,
        part: ChangedPart<'_>,
    ) -> Result<(), VcsFailure> {
        static NEXT_PERMIT: AtomicU64 = AtomicU64::new(1 << 62);
        let (old, new) = self.sides_for(repo, change, &Compared::WorkingTree)?;
        let contents = part.reverted(old, new).ok_or_else(not_in_parts)?;
        let written = write_atomic(
            PermitId(NEXT_PERMIT.fetch_add(1, Ordering::Relaxed)),
            &repo.join(&change.path),
            &contents,
            &AtomicBool::new(false),
            &WriteOptions::default(),
        );
        let is_there = matches!(
            written,
            WriteOutcome::Written | WriteOutcome::DurabilityUncertain
        );
        if !is_there {
            let message = format!("{} couldn't be written.", change.path);
            return Err(VcsFailure::new(VcsProblem::Failed, message));
        }
        Ok(())
    }

    fn sides_for<'a>(
        &self,
        repo: &Path,
        change: &'a FileChange,
        compared: &Compared,
    ) -> Result<(&'a [u8], &'a [u8]), VcsFailure> {
        self.require_trust()?;
        let (FileVersion::Text(old), FileVersion::Text(new)) = (&change.old, &change.new) else {
            return Err(not_in_parts());
        };
        if change.compared != *compared {
            return Err(not_in_parts());
        }
        let old_path = change.old_path.as_deref();
        let now = self.file_change(repo, &change.path, old_path, compared.clone())?;
        if now != *change {
            return Err(VcsFailure::new(
                VcsProblem::ChangedMeanwhile,
                format!("{} changed in the meantime.", change.path),
            ));
        }
        Ok((old, new))
    }

    /// The file as `revision` has it.
    pub fn file_at(
        &self,
        repo: &Path,
        revision: &str,
        path: &str,
    ) -> Result<FileVersion, VcsFailure> {
        validate_ref_syntax(revision)?;
        require_repository_path(path)?;
        let [stored] = self.find_stored(repo, [format!("{revision}:{path}")])?;
        self.stored(repo, path, stored)
    }

    fn stored_sides(
        &self,
        repo: &Path,
        old_path: &str,
        old: String,
        new_path: &str,
        new: String,
    ) -> Result<(FileVersion, FileVersion), VcsFailure> {
        let [old, new] = self.find_stored(repo, [old, new])?;
        Ok((
            self.stored(repo, old_path, old)?,
            self.stored(repo, new_path, new)?,
        ))
    }

    fn find_stored<const N: usize>(
        &self,
        repo: &Path,
        names: [String; N],
    ) -> Result<[Option<StoredFile>; N], VcsFailure> {
        if names.iter().any(|name| name.contains('\n')) {
            let message = "A file name with a line break can't be compared.";
            return Err(VcsFailure::new(VcsProblem::Failed, message));
        }
        let args = svec(&[
            "cat-file",
            "--batch-check=%(objecttype) %(objectname) %(objectsize)",
        ]);
        let stdin = names.join("\n") + "\n";
        let out = self.run_untrusted(repo, &args, self.list_bytes(), stdin.as_bytes())?;
        check_output(&out, repo)?;
        let answers = String::from_utf8_lossy(&out.stdout);
        let mut found = answers.lines().map(|answer| {
            let mut fields = answer.strip_prefix("blob ")?.split(' ');
            Some(StoredFile {
                id: fields.next()?.to_owned(),
                size: fields.next()?.parse().ok()?,
            })
        });
        Ok(std::array::from_fn(|_| found.next().flatten()))
    }

    fn stored(
        &self,
        repo: &Path,
        path: &str,
        file: Option<StoredFile>,
    ) -> Result<FileVersion, VcsFailure> {
        let Some(StoredFile { id, size }) = file else {
            return Ok(FileVersion::Missing);
        };
        if size > self.file_bytes() as u64 {
            return Ok(FileVersion::TooLarge { size });
        }
        let args = svec(&["cat-file", "blob", &id]);
        let out = self.run_untrusted(repo, &args, self.file_bytes(), b"")?;
        check_output(&out, repo)?;
        Ok(match lfs_size(&out.stdout) {
            Some(size) => FileVersion::Binary { size },
            None => version_of(path, out.stdout),
        })
    }

    fn stored_as_on_disk(
        &self,
        repo: &Path,
        path: &str,
        file: Option<StoredFile>,
    ) -> Result<FileVersion, VcsFailure> {
        let id = file.as_ref().map(|file| file.id.clone());
        let stored = self.stored(repo, path, file)?;
        let (Some(id), FileVersion::Text(_)) = (id, &stored) else {
            return Ok(stored);
        };
        let args = svec(&["cat-file", "--filters", &format!("--path={path}"), &id]);
        let most = self.file_bytes();
        let out = if self.trust() == TrustMode::Trusted {
            self.run_trusted_up_to(repo, &args, b"", TimeLimit::Read, most)?
        } else {
            self.run_untrusted_on_files(repo, &args, most)?
        };
        check_output(&out, repo)?;
        Ok(version_of(path, out.stdout))
    }

    pub(crate) fn on_disk(&self, repo: &Path, path: &str) -> Result<FileVersion, VcsFailure> {
        let Some(size) = size_on_disk(repo, path)? else {
            return Ok(FileVersion::Missing);
        };
        if size > self.file_bytes() as u64 {
            return Ok(FileVersion::TooLarge { size });
        }
        let full = repo.join(path);
        Ok(version_of(
            path,
            fs::read(&full).map_err(|e| unreadable(&full, &e))?,
        ))
    }

    pub(crate) fn staged_mode(&self, repo: &Path, path: &str) -> Result<String, VcsFailure> {
        let args = svec(&["--literal-pathspecs", "ls-files", "-s", "-z", "--", path]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        let listed = String::from_utf8_lossy(&out.stdout);
        let mode = listed.split(' ').next().unwrap_or("");
        if REGULAR_FILES.contains(&mode) {
            Ok(mode.to_owned())
        } else {
            Err(not_in_parts())
        }
    }

    pub(crate) fn store(
        &self,
        repo: &Path,
        how: &[&str],
        contents: &[u8],
    ) -> Result<String, VcsFailure> {
        let mut args = svec(&["hash-object", "-w", "--stdin"]);
        args.extend(svec(how));
        let out = self.run_trusted(repo, &args, contents, TimeLimit::Write)?;
        check_output(&out, repo)?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    pub(crate) fn set_staged(
        &self,
        repo: &Path,
        path: &str,
        mode: &str,
        id: &str,
    ) -> Result<(), VcsFailure> {
        let entry = format!("{mode},{id},{path}");
        self.write(repo, &svec(&["update-index", "--cacheinfo", &entry]))
    }
}

impl ChangedPart<'_> {
    fn reverted(self, old: &[u8], new: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::Lines(rows) => revert_rows(old, new, rows),
            Self::Block(row) => {
                let back = diff_hss(new, old).ok()?.rows;
                let row = back.into_iter().find(|it| it.key == row.key)?;
                stage_row(new, old, &row).ok().map(String::into_bytes)
            }
            Self::Hunks(hunks) => revert_hunks(old, new, hunks),
        }
    }
}

fn require_repository_path(path: &str) -> Result<(), VcsFailure> {
    let mut parts = Path::new(path).components().peekable();
    let is_inside = parts.peek().is_some()
        && parts.all(|part| match part {
            Component::Normal(name) => !is_git_folder(&name.to_string_lossy()),
            _ => false,
        });
    if is_inside {
        Ok(())
    } else {
        Err(outside_repository(path))
    }
}

fn is_git_folder(name: &str) -> bool {
    let name = name.trim_end_matches(['.', ' ']);
    name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("git~1")
}

fn unreadable(path: &Path, e: &io::Error) -> VcsFailure {
    let message = format!("{} couldn't be read: {e}", path.display());
    VcsFailure::new(VcsProblem::NoFile, message)
}

pub(crate) fn size_on_disk(repo: &Path, path: &str) -> Result<Option<u64>, VcsFailure> {
    if is_outside(repo, path) {
        return Err(outside_repository(path));
    }
    let path = &repo.join(path);
    let about = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        about => about.map_err(|e| unreadable(path, &e))?,
    };
    if !about.is_file() {
        let message = format!("{} isn't a file.", path.display());
        return Err(VcsFailure::new(VcsProblem::NotText, message));
    }
    Ok(Some(about.len()))
}

fn is_outside(repo: &Path, path: &str) -> bool {
    let path = Path::new(path);
    if !{ path.components() }.all(|part| matches!(part, Component::Normal(_))) {
        return true;
    }
    let folders = path.ancestors().skip(1);
    folders
        .filter(|folder| !folder.as_os_str().is_empty())
        .any(|folder| fs::symlink_metadata(repo.join(folder)).is_ok_and(|about| about.is_symlink()))
}

fn outside_repository(path: &str) -> VcsFailure {
    let message = format!("{path} isn't a file of this repository.");
    VcsFailure::new(VcsProblem::NoFile, message)
}

fn not_in_parts() -> VcsFailure {
    let message = "This change can't be split into parts.";
    VcsFailure::new(VcsProblem::NotInParts, message)
}

const RASTER_IMAGE_EXTENSIONS: &[&str] = &[
    "avif", "bmp", "gif", "ico", "jpeg", "jpg", "png", "qoi", "tif", "tiff", "webp",
];

fn is_raster_image(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| RASTER_IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn version_of(path: &str, bytes: Vec<u8>) -> FileVersion {
    if is_raster_image(path) {
        return FileVersion::Binary {
            size: bytes.len() as u64,
        };
    }
    let is_utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !is_utf16 && bytes[..bytes.len().min(BINARY_CHECK)].contains(&0) {
        return FileVersion::Binary {
            size: bytes.len() as u64,
        };
    }
    FileVersion::Text(bytes)
}

fn lfs_size(pointer: &[u8]) -> Option<u64> {
    let fields = std::str::from_utf8(pointer.strip_prefix(LFS_POINTER)?).ok()?;
    let size = fields.lines().find_map(|line| line.strip_prefix("size "))?;
    size.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guards::{LARGE_FILE_BYTES, is_video_or_audio};

    #[test]
    fn image_files_are_binary_and_subject_to_large_file_limit() {
        for ext in ["png", "jpg", "jpeg", "webp", "gif", "bmp"] {
            let path = format!("art/logo.{ext}");
            assert!(
                !is_video_or_audio(&path),
                "{path} should still be stageable"
            );
            assert_eq!(
                version_of(&path, b"non-nul-bytes".to_vec()),
                FileVersion::Binary { size: 13 }
            );
        }
        assert_eq!(LARGE_FILE_BYTES, 50 << 20);
        assert!(matches!(
            version_of("ep01.hss", b"HikariSub Source 1\n".to_vec()),
            FileVersion::Text(_)
        ));
    }
}
