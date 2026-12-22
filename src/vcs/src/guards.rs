use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;
use std::{fs, str};

use crate::attributes::write_line_end_rules;
use crate::engine::{GitEngine, TimeLimit, check_output, svec};
use crate::error::{VcsFailure, VcsProblem};
use crate::types::{FileStatus, FileStatusKind};

/// Committing a file larger than this asks first (Q834).
pub const LARGE_FILE_BYTES: u64 = 50 << 20;

const VIDEO_AND_AUDIO: &[&str] = &[
    "aac", "ac3", "avi", "dts", "eac3", "flac", "flv", "m2ts", "m4a", "m4v", "mka", "mkv", "mov",
    "mp3", "mp4", "mpeg", "mpg", "ogg", "ogv", "opus", "ts", "vob", "wav", "webm", "wmv", "y4m",
];

const STARTER_GITIGNORE: &[&str] = &[
    "*.lwi",
    "*.ffindex",
    "/.hikari/project.local.toml",
    "/.hikari/credentials.toml",
];

/// Whether Stage all and Commit all leave this file out.
pub fn is_video_or_audio(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_AND_AUDIO.contains(&e.to_ascii_lowercase().as_str()))
}

/// The lines "Start a repository" offers to write.
pub fn starter_gitignore() -> String {
    VIDEO_AND_AUDIO
        .iter()
        .map(|extension| format!("*.{extension}\n"))
        .chain(STARTER_GITIGNORE.iter().map(|line| format!("{line}\n")))
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StagedAll {
    pub staged: Vec<String>,
    pub media_left_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LargeFile {
    pub path: String,
    pub bytes: u64,
}

/// An `index.lock` as it was when the user was asked about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexLock {
    pub path: PathBuf,
    pub written: Option<SystemTime>,
}

static WRITES: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

/// Counts a Git process of ours that may hold the repository's index lock.
pub(crate) struct RunningWrite {
    repo: PathBuf,
}

impl RunningWrite {
    pub(crate) fn begin(repo: &Path) -> Self {
        let repo = identity(repo);
        *writes().entry(repo.clone()).or_default() += 1;
        Self { repo }
    }
}

impl Drop for RunningWrite {
    fn drop(&mut self) {
        let mut writes = writes();
        if let Some(count) = writes.get_mut(&self.repo) {
            *count -= 1;
            if *count == 0 {
                writes.remove(&self.repo);
            }
        }
    }
}

fn writes() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, usize>> {
    WRITES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn identity(repo: &Path) -> PathBuf {
    repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf())
}

impl GitEngine {
    /// Stages every change except conflicts, video and audio (Q834).
    pub fn stage_all(&self, repo: &Path) -> Result<StagedAll, VcsFailure> {
        self.require_trust()?;
        let mut all = StagedAll::default();
        for entry in self.status(repo)?.entries {
            if !has_unstaged_change(&entry) {
                continue;
            }
            if is_video_or_audio(&entry.path) {
                all.media_left_out.push(entry.path);
            } else {
                all.staged.push(entry.path);
            }
        }
        let paths: Vec<&str> = all.staged.iter().map(String::as_str).collect();
        self.stage_files(repo, &paths)?;
        Ok(all)
    }

    /// Lists staged files whose stored content is over `limit`, without those an open merge brings
    /// in. A Git LFS file counts as its pointer.
    pub fn large_staged_files(
        &self,
        repo: &Path,
        limit: u64,
    ) -> Result<Vec<LargeFile>, VcsFailure> {
        let mut staged = self.staged_blobs(repo, None)?;
        if let Some(merged) = self.merge_head(repo)? {
            let own = self.staged_blobs(repo, Some(merged))?;
            staged.retain(|blob| own.contains(blob));
        }
        if staged.is_empty() {
            return Ok(Vec::new());
        }
        let ids: String = staged.iter().map(|(id, _)| format!("{id}\n")).collect();
        let args = svec(&["cat-file", "--batch-check=%(objectsize)"]);
        let sizes = self.run_trusted(repo, &args, ids.as_bytes(), TimeLimit::Read)?;
        check_output(&sizes, repo)?;
        let sizes = String::from_utf8_lossy(&sizes.stdout);
        Ok(staged
            .into_iter()
            .zip(sizes.lines())
            .filter_map(|((_, path), size)| {
                let bytes: u64 = size.trim().parse().ok()?;
                (bytes > limit).then_some(LargeFile { path, bytes })
            })
            .collect())
    }

    /// The files whose staged content differs from `commit`, or from HEAD if there is one.
    fn staged_blobs(
        &self,
        repo: &Path,
        commit: Option<String>,
    ) -> Result<Vec<(String, String)>, VcsFailure> {
        let mut args = svec(&[
            "diff",
            "--cached",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
        ]);
        args.extend(commit);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        check_output(&out, repo)?;
        Ok(parse_raw_diff(&out.stdout))
    }

    /// Puts tracked `paths` back as the index has them, and hands new files to `trash`.
    ///
    /// The files go to the trash first, so a trash that fails leaves everything as it was.
    pub fn discard(
        &self,
        repo: &Path,
        paths: &[&str],
        trash: &dyn Fn(&Path) -> io::Result<()>,
    ) -> Result<(), VcsFailure> {
        self.require_trust()?;
        let entries = self.status(repo)?.entries;
        let chosen = |entry: &&FileStatus| paths.contains(&entry.path.as_str());
        let (new, tracked): (Vec<&FileStatus>, Vec<&FileStatus>) = entries
            .iter()
            .filter(chosen)
            .filter(|entry| has_unstaged_change(entry))
            .partition(|entry| entry.kind == FileStatusKind::Untracked);
        for entry in new {
            trash(&repo.join(&entry.path)).map_err(|e| {
                VcsFailure::new(
                    VcsProblem::Failed,
                    format!("{} couldn't go to the trash: {e}", entry.path),
                )
            })?;
        }
        let tracked: Vec<&str> = tracked.iter().map(|entry| entry.path.as_str()).collect();
        self.discard_files(repo, &tracked)
    }

    /// Adds each path to the repository's `.gitignore` as itself, never as a pattern.
    pub fn add_to_gitignore(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        self.require_trust()?;
        let lines = paths
            .iter()
            .map(|path| ignore_line(path))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                VcsFailure::new(
                    VcsProblem::Failed,
                    "A file name with a line break can't go in .gitignore.",
                )
            })?;
        append_lines(&repo.join(".gitignore"), &lines).map_err(|e| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!(".gitignore couldn't be written: {e}"),
            )
        })
    }

    /// Whether Git LFS is there to offer for a large file.
    pub fn has_lfs(&self, repo: &Path) -> bool {
        self.run_trusted(repo, &svec(&["lfs", "version"]), b"", TimeLimit::Read)
            .is_ok_and(|out| out.started && out.exit_code == 0)
    }

    /// Hands a staged file to Git LFS and stages it again, with the `.gitattributes` line for it.
    pub fn track_with_lfs(&self, repo: &Path, path: &str) -> Result<(), VcsFailure> {
        let args = svec(&["config", "--get", "filter.lfs.clean"]);
        let configured = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        if configured.exit_code != 0 {
            self.write(repo, &svec(&["lfs", "install", "--local"]))?;
        }
        self.write(repo, &svec(&["lfs", "track", "--filename", "--", path]))?;
        self.unstage_files(repo, &[path])?;
        self.stage_files(repo, &[".gitattributes", path])
    }

    /// Creates a repository in `dir`, with the default branch the user's Git gives (Q856).
    pub fn start_repository(&self, dir: &Path, gitignore: Option<&str>) -> Result<(), VcsFailure> {
        self.write(dir, &svec(&["init", "-q"]))?;
        write_line_end_rules(dir)?;
        let Some(text) = gitignore else {
            return Ok(());
        };
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        append_lines(&dir.join(".gitignore"), &lines).map_err(|e| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!(".gitignore couldn't be written: {e}"),
            )
        })
    }

    /// Finds an index lock that no Git process of this app holds.
    pub fn leftover_index_lock(&self, repo: &Path) -> Result<Option<IndexLock>, VcsFailure> {
        if writes().contains_key(&identity(repo)) {
            return Ok(None);
        }
        self.index_lock(repo)
    }

    pub(crate) fn index_lock(&self, repo: &Path) -> Result<Option<IndexLock>, VcsFailure> {
        let args = svec(&["rev-parse", "--git-path", "index.lock"]);
        let out = self.run_untrusted(repo, &args, 64 << 10, b"")?;
        check_output(&out, repo)?;
        let found = String::from_utf8_lossy(&out.stdout);
        let path = repo.join(found.trim_end_matches(['\r', '\n']));
        Ok(fs::symlink_metadata(&path).ok().map(|meta| IndexLock {
            path,
            written: meta.modified().ok(),
        }))
    }

    /// Removes the lock the user was asked about. A lock that has changed since then stays.
    pub fn remove_index_lock(&self, repo: &Path, asked: &IndexLock) -> Result<(), VcsFailure> {
        self.require_trust()?;
        if self.leftover_index_lock(repo)?.as_ref() != Some(asked) {
            return Err(locked());
        }
        fs::remove_file(&asked.path).map_err(|e| {
            VcsFailure::new(
                VcsProblem::Locked,
                format!("The lock couldn't be removed: {e}"),
            )
        })
    }
}

pub(crate) fn locked() -> VcsFailure {
    VcsFailure::new(
        VcsProblem::Locked,
        "Another Git process is working in this repository, or one stopped halfway.",
    )
}

fn has_unstaged_change(entry: &FileStatus) -> bool {
    match entry.kind {
        FileStatusKind::Unmerged | FileStatusKind::Ignored => false,
        FileStatusKind::Untracked => true,
        FileStatusKind::Ordinary | FileStatusKind::Renamed | FileStatusKind::Copied => {
            entry.worktree_status != '.'
        }
    }
}

/// Reads `:mode mode id id status\0path\0` records and keeps the new blob of each regular file.
fn parse_raw_diff(raw: &[u8]) -> Vec<(String, String)> {
    const REGULAR_FILE: &str = "100";
    let mut fields = raw.split(|&b| b == 0);
    let mut blobs = Vec::new();
    while let (Some(info), Some(path)) = (fields.next(), fields.next()) {
        let info = String::from_utf8_lossy(info);
        let mut parts = info.split(' ').skip(1);
        let (mode, id) = (parts.next(), parts.nth(1));
        if let (Some(mode), Some(id), Ok(path)) = (mode, id, str::from_utf8(path))
            && mode.starts_with(REGULAR_FILE)
        {
            blobs.push((id.to_owned(), path.to_owned()));
        }
    }
    blobs
}

fn ignore_line(path: &str) -> Option<String> {
    if path.contains(['\n', '\r']) {
        return None;
    }
    let mut line = String::from("/");
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[') {
            line.push('\\');
        }
        line.push(c);
    }
    if line.ends_with(' ') {
        line.insert(line.len() - 1, '\\');
    }
    Some(line)
}

pub(crate) fn append_lines(file: &Path, lines: &[String]) -> io::Result<()> {
    let old = match fs::read(file) {
        Ok(old) => old,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let newline = if old.windows(2).any(|pair| pair == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let already: Vec<&[u8]> = old
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .collect();
    let mut added = String::new();
    for line in lines {
        if !already.contains(&line.as_bytes()) {
            added.push_str(line);
            added.push_str(newline);
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    if !old.is_empty() && !old.ends_with(b"\n") {
        added.insert_str(0, newline);
    }
    let mut text = old;
    text.extend_from_slice(added.as_bytes());
    fs::write(file, text)
}
