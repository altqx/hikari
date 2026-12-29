use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime};
use std::{fs, str};

use crate::attributes::write_line_end_rules;
use crate::drivers::{ATTRIBUTES_FILE, attributes_text};
use crate::engine::{GitEngine, TimeLimit, check_output, in_repo, svec};
use crate::error::{VcsFailure, VcsProblem};
use crate::file_change::size_on_disk;
use crate::types::{FileStatus, FileStatusKind};

/// Committing a file larger than this asks first (Q834).
pub const LARGE_FILE_BYTES: u64 = 50 << 20;

const CONFLICT_BEGINS: &[u8] = b"<<<<<<< ";
const CONFLICT_ENDS: &[u8] = b">>>>>>> ";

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
static WRITE_ENDED: Condvar = Condvar::new();

/// The downloads that quitting ends, by what cancels them.
static DOWNLOADS: Mutex<Vec<Arc<AtomicBool>>> = Mutex::new(Vec::new());

pub(crate) struct StopsAtQuit(Arc<AtomicBool>);

impl StopsAtQuit {
    pub(crate) fn begin(cancel: Arc<AtomicBool>) -> Self {
        downloads().push(Arc::clone(&cancel));
        Self(cancel)
    }
}

impl Drop for StopsAtQuit {
    fn drop(&mut self) {
        downloads().retain(|cancel| !Arc::ptr_eq(cancel, &self.0));
    }
}

fn downloads() -> std::sync::MutexGuard<'static, Vec<Arc<AtomicBool>>> {
    DOWNLOADS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends clones and fetches, and waits until no other work of ours that changes a repository runs,
/// or for `most`. For quitting, so that changes put away for a switch come back.
pub fn wait_for_running_writes(most: Duration) {
    for cancel in downloads().iter() {
        cancel.store(true, Ordering::SeqCst);
    }
    let _ = WRITE_ENDED.wait_timeout_while(writes(), most, |writes| !writes.is_empty());
}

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
                WRITE_ENDED.notify_all();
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

fn attribute_lines(repo: &Path) -> Vec<String> {
    let text = attributes_text(repo).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

impl GitEngine {
    /// Stages every change except conflicts, video and audio (Q834).
    pub fn stage_all(&self, repo: &Path) -> Result<StagedAll, VcsFailure> {
        self.require_trust()?;
        let mut all = StagedAll::default();
        for entry in self.status(repo)?.entries {
            if !has_unstaged_change(&entry) || is_replaced_by_repository(repo, &entry) {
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
        if let Some(merged) = self.commit_named(repo, "MERGE_HEAD")? {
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
    /// The files go to the trash first, so a trash that fails leaves everything as it was. So does
    /// what stands in the place of a tracked file, but a whole repository there stays.
    pub fn discard(
        &self,
        repo: &Path,
        paths: &[&str],
        trash: ToTrash<'_>,
    ) -> Result<(), VcsFailure> {
        self.require_trust()?;
        let entries = self.status(repo)?.entries;
        let chosen = |entry: &&FileStatus| paths.contains(&entry.path.as_str());
        let mut for_trash = BTreeSet::new();
        let mut tracked = Vec::new();
        let mut kept = None;
        for entry in entries.iter().filter(chosen) {
            if !has_unstaged_change(entry) || entry.is_submodule {
                continue;
            }
            if entry.kind == FileStatusKind::Untracked {
                for_trash.insert(repo.join(&entry.path));
                continue;
            }
            match in_the_place_of(repo, entry) {
                Some(found) if is_repository(&found) => kept = Some(found),
                found => {
                    for_trash.extend(found);
                    tracked.push(entry.path.as_str());
                }
            }
        }
        let goes_with_its_folder =
            |path: &&PathBuf| path.ancestors().skip(1).any(|up| for_trash.contains(up));
        for path in for_trash.iter().filter(|path| !goes_with_its_folder(path)) {
            move_to_trash(path, trash)?;
        }
        self.discard_files(repo, &tracked)?;
        kept.map_or(Ok(()), |kept| Err(stands_in_the_way(&kept)))
    }

    pub(crate) fn check_hard_reset(&self, repo: &Path) -> Result<(), VcsFailure> {
        for entry in self.status(repo)?.entries {
            let is_tracked = entry.kind != FileStatusKind::Untracked && !entry.is_submodule;
            if let Some(found) = in_the_place_of(repo, &entry).filter(|_| is_tracked)
                && (has_unstaged_change(&entry) || is_repository(&found))
            {
                return Err(stands_in_the_way(&found));
            }
        }
        Ok(())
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
        let had_changes = self.has_unstaged_change(repo, ATTRIBUTES_FILE)?;
        let before = attribute_lines(repo);
        self.write(repo, &svec(&["lfs", "track", "--filename", "--", path]))?;
        self.unstage_files(repo, &[path])?;
        if had_changes {
            let mut now = attribute_lines(repo);
            now.retain(|line| !before.contains(line));
            self.stage_new_lines(repo, ATTRIBUTES_FILE, &now)?;
            self.stage_files(repo, &[path])
        } else {
            self.stage_files(repo, &[ATTRIBUTES_FILE, path])
        }
    }

    fn has_unstaged_change(&self, repo: &Path, path: &str) -> Result<bool, VcsFailure> {
        let entries = self.status(repo)?.entries;
        let mut same = entries.iter().filter(|entry| entry.path == path);
        Ok(same.any(has_unstaged_change))
    }

    fn stage_new_lines(&self, repo: &Path, path: &str, lines: &[String]) -> Result<(), VcsFailure> {
        let args = svec(&["cat-file", "blob", &format!(":0:{path}")]);
        let staged = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        let mut text = if staged.exit_code == 0 {
            staged.stdout
        } else {
            Vec::new()
        };
        if text.last().is_some_and(|&last| last != b'\n') {
            text.push(b'\n');
        }
        for line in lines {
            text.extend_from_slice(line.as_bytes());
            text.push(b'\n');
        }
        self.stage_blob(repo, path, "100644", &text).map(|_| ())
    }

    /// Whether a file on disk still has the marks Git puts around a conflict.
    pub fn has_conflict_marks(&self, repo: &Path, path: &str) -> bool {
        let is_there = matches!(size_on_disk(repo, path), Ok(Some(_)));
        let file = File::open(repo.join(path)).ok().filter(|_| is_there);
        file.is_some_and(|file| has_conflict_marks(BufReader::new(file)))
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

pub(crate) type ToTrash<'a> = &'a dyn Fn(&Path) -> io::Result<()>;

pub(crate) fn move_to_trash(path: &Path, trash: ToTrash<'_>) -> Result<(), VcsFailure> {
    trash(path).map_err(|e| {
        let message = format!("{} couldn't go to the trash: {e}", path.display());
        VcsFailure::new(VcsProblem::Failed, message)
    })
}

pub(crate) fn has_conflict_marks(text: impl BufRead) -> bool {
    holds_conflict_marks(text).unwrap_or(false)
}

fn holds_conflict_marks(mut text: impl BufRead) -> io::Result<bool> {
    const GIT_LOOKS_FOR_NUL_IN: usize = 8000;
    if { text.fill_buf()?.iter().take(GIT_LOOKS_FOR_NUL_IN) }.any(|&byte| byte == 0) {
        return Ok(false);
    }
    let (mut begins, mut ends) = (false, false);
    let mut start = Vec::new();
    while !(begins && ends) {
        start.clear();
        let mark = CONFLICT_BEGINS.len() as u64;
        if text.by_ref().take(mark).read_until(b'\n', &mut start)? == 0 {
            return Ok(false);
        }
        begins |= start == CONFLICT_BEGINS;
        ends |= start == CONFLICT_ENDS;
        if start.last() != Some(&b'\n') {
            text.skip_until(b'\n')?;
        }
    }
    Ok(true)
}

pub(crate) fn locked() -> VcsFailure {
    VcsFailure::new(
        VcsProblem::Locked,
        "Another Git process is working in this repository, or one stopped halfway.",
    )
}

fn in_the_place_of(repo: &Path, entry: &FileStatus) -> Option<PathBuf> {
    let full = in_repo(repo, &entry.path);
    let is_folder = |path: &Path| fs::symlink_metadata(path).ok().map(|meta| meta.is_dir());
    let blocks_folder = |path: &&Path| is_folder(path) == Some(false);
    full.ancestors()
        .skip(1)
        .take_while(|path| *path != repo)
        .find(blocks_folder)
        .or_else(|| (is_folder(&full) == Some(true)).then_some(&*full))
        .map(Path::to_path_buf)
}

fn is_repository(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join(".git")).is_ok()
}

fn is_replaced_by_repository(repo: &Path, entry: &FileStatus) -> bool {
    let is_tracked = entry.kind != FileStatusKind::Untracked && !entry.is_submodule;
    is_tracked && in_the_place_of(repo, entry).is_some_and(|found| is_repository(&found))
}

fn stands_in_the_way(path: &Path) -> VcsFailure {
    let path = path.display();
    VcsFailure::new(
        VcsProblem::Failed,
        format!("{path} stands in the place of a file that Git tracks. Move it away first."),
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
