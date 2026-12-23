use std::collections::HashMap;
use std::fs;
use std::path::Path;

use hikari_hss::{HssBlock, HssChangeKind, HssFieldChange, HssId, diff_hss, parse_hss};
use hikari_subtitle::{Document, SharedLine};

use crate::ass_diff::{
    AssLineSnapshot, LineDiffKind, LineField, diff_lines_q875, parse_ass_for_diff,
};
use crate::engine::{GitEngine, check_output, split_lines, svec, validate_ref_syntax};
use crate::error::{VcsFailure, VcsProblem};
use crate::row_marks::snapshots;
use crate::types::VcsCommit;

const MOST_COMMITS: usize = 2000;
const VERSIONS_AT_ONCE: usize = 8;

/// A commit that changed a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommit {
    pub commit: VcsCommit,
    /// The commits before it that changed the file: two or more for a merge that changed it too.
    pub parents: Vec<String>,
}

/// What a commit changed in a Line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineChange {
    Added,
    Ass(Vec<LineField>),
    Hss(Vec<HssFieldChange>),
}

/// A commit that changed the Line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHistoryEntry {
    pub commit: VcsCommit,
    pub path: String,
    /// The Line's number in this commit's file, from 0.
    pub line: usize,
    pub before: Option<AssLineSnapshot>,
    pub after: AssLineSnapshot,
    pub change: LineChange,
    /// The `.ass` file this commit made the `.hss` file from.
    pub converted_from: Option<String>,
}

/// Why a Line's history goes no further back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryEnd {
    FileCreated,
    /// No Line of the version before is this one.
    NotFoundBefore,
    /// As many changes as were asked for were found, or too many commits were read.
    MoreBefore,
    /// The clone holds no older commits.
    ShallowClone,
}

/// The commits that changed one Line, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHistory {
    /// Whether the Line differs from the last commit.
    pub uncommitted: bool,
    pub entries: Vec<LineHistoryEntry>,
    pub end: HistoryEnd,
}

/// One version of a subtitle file.
struct Version {
    bytes: Vec<u8>,
    lines: Vec<AssLineSnapshot>,
    ids: Option<Vec<HssId>>,
}

/// What a Line was in the version before.
enum Before {
    Same(usize),
    Changed(usize, LineChange),
    NotFound,
}

impl Version {
    fn read(path: &str, bytes: Vec<u8>) -> Self {
        if !is_hss(path) {
            let lines = parse_ass_for_diff(&bytes).lines;
            return Self {
                bytes,
                lines,
                ids: None,
            };
        }
        let blocks = parse_hss(&bytes).document.blocks;
        let rows = blocks.iter().filter_map(line_of_block);
        let (ids, lines) = rows.unzip();
        Self {
            bytes,
            lines,
            ids: Some(ids),
        }
    }

    fn before(&self, line: usize, older: &Self) -> Before {
        if self.bytes == older.bytes {
            return Before::Same(line);
        }
        if let (Some(ids), Some(older_ids)) = (&self.ids, &older.ids) {
            let id = &ids[line];
            let is_first_with_id = !ids[..line].contains(id);
            if is_first_with_id {
                return match older_ids.iter().position(|older| older == id) {
                    Some(at) => self.changed_block(line, older, at),
                    None => Before::NotFound,
                };
            }
        }
        let rows = diff_lines_q875(&older.lines, &self.lines);
        let row = rows.into_iter().find(|row| row.new_index == Some(line));
        match row.map(|row| (row.kind, row.old_index, row.changed_fields)) {
            Some((LineDiffKind::Unchanged, Some(at), _)) => Before::Same(at),
            Some((_, Some(at), fields)) => Before::Changed(at, LineChange::Ass(fields)),
            _ => Before::NotFound,
        }
    }

    /// Where `line` comes from: an older version that has it as it is, else the first that has it.
    fn closest(
        &self,
        line: usize,
        older: Vec<(String, Self)>,
    ) -> (Option<(String, Self, usize)>, Option<LineChange>) {
        let mut found = (None, Some(LineChange::Added));
        for (commit, older) in older {
            match self.before(line, &older) {
                Before::Same(at) => return (Some((commit, older, at)), None),
                Before::Changed(at, change) if found.0.is_none() => {
                    found = (Some((commit, older, at)), Some(change));
                }
                _ => {}
            }
        }
        found
    }

    fn changed_block(&self, line: usize, older: &Self, at: usize) -> Before {
        let Ok(diff) = diff_hss(&older.bytes, &self.bytes) else {
            let fields = older.lines[at].changed_fields(&self.lines[line]);
            return if fields.is_empty() {
                Before::Same(at)
            } else {
                Before::Changed(at, LineChange::Ass(fields))
            };
        };
        let row = diff.rows.into_iter().find(|row| row.new_row == Some(line));
        match row {
            Some(row) if row.kind == HssChangeKind::Changed && !row.fields.is_empty() => {
                Before::Changed(at, LineChange::Hss(row.fields))
            }
            _ => Before::Same(at),
        }
    }
}

fn is_hss(path: &str) -> bool {
    let extension = Path::new(path).extension();
    extension.is_some_and(|extension| extension.eq_ignore_ascii_case("hss"))
}

/// The Lines of a subtitle file.
pub(crate) fn lines_of(path: &str, file: &[u8]) -> Vec<AssLineSnapshot> {
    Version::read(path, file.to_vec()).lines
}

pub(crate) fn hss_lines(text: &str) -> Vec<AssLineSnapshot> {
    let blocks = parse_hss(text.as_bytes()).document.blocks;
    let lines = blocks.iter().filter_map(line_of_block);
    lines.map(|(_, line)| line).collect()
}

pub(crate) fn line_of_block(block: &HssBlock) -> Option<(HssId, AssLineSnapshot)> {
    macro_rules! line_with_text {
        ($block:ident, $text:expr) => {
            AssLineSnapshot {
                comment: $block.comment,
                layer: $block.layer,
                start_us: $block.start.microseconds(),
                end_us: $block.end.microseconds(),
                style: $block.style.clone(),
                actor: $block.actor.clone(),
                margin_l: $block.margin_left,
                margin_r: $block.margin_right,
                margin_v: $block.margin_vertical,
                effect: $block.effect.clone(),
                text: $text,
                raw: String::new(),
            }
        };
    }
    match block {
        HssBlock::Line(line) => Some((line.id.clone(), line_with_text!(line, line.text.clone()))),
        HssBlock::Karaoke(song) => {
            Some((song.id.clone(), line_with_text!(song, song.source_text())))
        }
        _ => None,
    }
}

/// Follows one Line back from `HEAD`.
struct Trail<'a> {
    engine: &'a GitEngine,
    repo: &'a Path,
    path: String,
    commits: Vec<FileCommit>,
    versions: HashMap<String, Vec<u8>>,
}

struct Earlier {
    path: String,
    is_converted: bool,
}

impl GitEngine {
    /// The commits that changed `path` in `rev`, newest first, without the ones before a rename.
    pub fn file_commits(
        &self,
        repo: &Path,
        rev: &str,
        path: &str,
        most: usize,
    ) -> Result<Vec<FileCommit>, VcsFailure> {
        validate_ref_syntax(rev)?;
        let args = svec(&[
            "--literal-pathspecs",
            "log",
            "--parents",
            "--topo-order",
            "--no-show-signature",
            "--no-notes",
            "--no-decorate",
            "--no-color",
            "--encoding=UTF-8",
            "-n",
            &most.to_string(),
            "--format=%H%x00%P%x00%an%x00%ct%x00%s",
            rev,
            "--",
            path,
        ]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        let commits = split_lines(&out.stdout).into_iter();
        Ok(commits.filter_map(file_commit).collect())
    }

    /// Follows a Line of `path` back through the commits that changed it, through renames and the
    /// conversion from `.ass`. `shown` is the file as the user sees it, and `most_changes` is how
    /// many changes to look for.
    pub fn line_history(
        &self,
        repo: &Path,
        path: &str,
        shown: &[u8],
        line: usize,
        most_changes: usize,
    ) -> Result<LineHistory, VcsFailure> {
        let shown = Version::read(path, shown.to_vec());
        self.follow_line(repo, path, &shown, line, most_changes)
    }

    /// As [`Self::line_history`], for a Line of the open document instead of a file.
    pub fn line_history_of_document(
        &self,
        repo: &Path,
        path: &str,
        document: &Document<SharedLine>,
        line: usize,
        most_changes: usize,
    ) -> Result<LineHistory, VcsFailure> {
        let shown = Version {
            bytes: Vec::new(),
            lines: snapshots(document, !is_hss(path)),
            ids: None,
        };
        self.follow_line(repo, path, &shown, line, most_changes)
    }

    fn follow_line(
        &self,
        repo: &Path,
        path: &str,
        shown: &Version,
        line: usize,
        most_changes: usize,
    ) -> Result<LineHistory, VcsFailure> {
        if line >= shown.lines.len() {
            let message = format!("The file has no Line {}.", line + 1);
            return Err(VcsFailure::new(VcsProblem::NoFile, message));
        }
        let not_committed = LineHistory {
            uncommitted: true,
            entries: Vec::new(),
            end: HistoryEnd::NotFoundBefore,
        };
        if self.has_no_commit(repo)? {
            return Ok(not_committed);
        }
        let mut trail = Trail {
            engine: self,
            repo,
            path: path.to_owned(),
            commits: self.file_commits(repo, "HEAD", path, MOST_COMMITS)?,
            versions: HashMap::new(),
        };
        let Some(newest) = trail.commits.first().cloned() else {
            return Ok(not_committed);
        };
        let Some(committed) = trail.version(&newest.commit.commit)? else {
            return Ok(not_committed);
        };
        let (uncommitted, line) = match shown.before(line, &committed) {
            Before::Same(line) => (false, line),
            Before::Changed(line, _) => (true, line),
            Before::NotFound => return Ok(not_committed),
        };
        let mut entries = Vec::new();
        let end = trail.follow(newest, committed, line, |entry| {
            entries.push(entry);
            entries.len() < most_changes
        })?;
        Ok(LineHistory {
            uncommitted,
            entries,
            end,
        })
    }
}

impl Trail<'_> {
    fn follow(
        &mut self,
        mut commit: FileCommit,
        mut version: Version,
        mut line: usize,
        mut add: impl FnMut(LineHistoryEntry) -> bool,
    ) -> Result<HistoryEnd, VcsFailure> {
        loop {
            let path = self.path.clone();
            let mut converted_from = None;
            let mut older = self.versions_in(&commit.parents)?;
            if older.is_empty() {
                let id = &commit.commit.commit;
                if commit.parents.is_empty() && self.is_cut_off(id)? {
                    return Ok(HistoryEnd::ShallowClone);
                }
                if let Some(earlier) = self.earlier_file(id)? {
                    let parent = self.go_on_with(&earlier, id)?;
                    older = self.versions_in(parent.as_slice())?;
                    converted_from = earlier.is_converted.then_some(earlier.path);
                }
            }
            let is_new_file = older.is_empty();
            let (from, change) = version.closest(line, older);
            let is_worth_showing = change.is_some() || converted_from.is_some();
            let goes_on = !is_worth_showing
                || add(LineHistoryEntry {
                    commit: commit.commit,
                    path,
                    line,
                    before: from.as_ref().map(|(_, older, at)| older.lines[*at].clone()),
                    after: version.lines[line].clone(),
                    change: change.unwrap_or(LineChange::Ass(Vec::new())),
                    converted_from,
                });
            let Some((parent, older, at)) = from else {
                return Ok(if is_new_file {
                    HistoryEnd::FileCreated
                } else {
                    HistoryEnd::NotFoundBefore
                });
            };
            let mut commits = self.commits.iter();
            let next = commits.find(|commit| commit.commit.commit == parent);
            let (true, Some(next)) = (goes_on, next) else {
                return Ok(HistoryEnd::MoreBefore);
            };
            (commit, version, line) = (next.clone(), older, at);
        }
    }

    /// Follows the file under its earlier name, and returns the newest commit with it.
    fn go_on_with(
        &mut self,
        earlier: &Earlier,
        commit: &str,
    ) -> Result<Option<String>, VcsFailure> {
        self.path.clone_from(&earlier.path);
        self.versions.clear();
        let parent = format!("{commit}^");
        self.commits = self
            .engine
            .file_commits(self.repo, &parent, &earlier.path, MOST_COMMITS)?;
        Ok(self.commits.first().map(id_of))
    }

    /// The file in each of `commits` that has it.
    fn versions_in(&mut self, commits: &[String]) -> Result<Vec<(String, Version)>, VcsFailure> {
        let mut versions = Vec::new();
        for commit in commits {
            if let Some(version) = self.version(commit)? {
                versions.push((commit.clone(), version));
            }
        }
        Ok(versions)
    }

    /// The file in `commit`, or `None` when that commit removed it.
    fn version(&mut self, commit: &str) -> Result<Option<Version>, VcsFailure> {
        if !self.versions.contains_key(commit) {
            self.versions.clear();
            let older = self.commits.iter().map(id_of);
            let wanted = older.skip_while(|id| id != commit).take(VERSIONS_AT_ONCE);
            let mut wanted: Vec<_> = wanted.collect();
            if wanted.is_empty() {
                wanted.push(commit.to_owned());
            }
            self.versions = match self.files_in(&wanted) {
                Err(e) if e.problem == VcsProblem::TooLarge && wanted.len() > 1 => {
                    self.files_in(&wanted[..1])?
                }
                files => files?,
            };
        }
        let bytes = self.versions.remove(commit);
        Ok(bytes.map(|bytes| Version::read(&self.path, bytes)))
    }

    fn files_in(&self, commits: &[String]) -> Result<HashMap<String, Vec<u8>>, VcsFailure> {
        if self.path.contains('\n') {
            let message = "A file name with a line break can't be compared.";
            return Err(VcsFailure::new(VcsProblem::Failed, message));
        }
        let names = commits.iter().map(|id| format!("{id}:{}\n", self.path));
        let names = names.collect::<String>();
        let args = svec(&["cat-file", "--batch=%(objectsize)"]);
        let most = self.engine.file_bytes();
        let engine = self.engine;
        let out = engine.run_untrusted(self.repo, &args, most, names.as_bytes())?;
        check_output(&out, self.repo)?;
        let mut rest = &out.stdout[..];
        let mut files = HashMap::new();
        for id in commits {
            let Some(end) = rest.iter().position(|&b| b == b'\n') else {
                break;
            };
            let size = String::from_utf8_lossy(&rest[..end]).parse::<usize>();
            rest = &rest[end + 1..];
            let Ok(size) = size else {
                continue;
            };
            if size >= rest.len() {
                break;
            }
            files.insert(id.clone(), rest[..size].to_vec());
            rest = &rest[size + 1..];
        }
        Ok(files)
    }

    /// The file that `commit` renamed to this one, or made this one from.
    fn earlier_file(&self, commit: &str) -> Result<Option<Earlier>, VcsFailure> {
        let args = svec(&[
            "diff-tree",
            "-r",
            "-z",
            "-M",
            "--no-commit-id",
            "--name-status",
            commit,
        ]);
        let engine = self.engine;
        let out = engine.run_untrusted(self.repo, &args, engine.list_bytes(), b"")?;
        check_output(&out, self.repo)?;
        let listed = String::from_utf8_lossy(&out.stdout);
        let mut fields = listed.split('\0');
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            if status.starts_with('R') && fields.next() == Some(&self.path) {
                let is_converted = is_hss(&self.path) && !is_hss(path);
                let path = path.to_owned();
                return Ok(Some(Earlier { path, is_converted }));
            }
        }
        if !is_hss(&self.path) {
            return Ok(None);
        }
        let path = format!("{}ass", &self.path[..self.path.len() - "hss".len()]);
        let args = svec(&["ls-tree", "-z", "--full-tree", &format!("{commit}^"), &path]);
        let out = engine.run_untrusted(self.repo, &args, engine.list_bytes(), b"")?;
        let is_there = out.exit_code == 0 && !out.stdout.is_empty();
        let is_converted = true;
        Ok(is_there.then_some(Earlier { path, is_converted }))
    }

    /// Whether a shallow clone ends at `commit`, so that its changes are unknown.
    fn is_cut_off(&self, commit: &str) -> Result<bool, VcsFailure> {
        let args = svec(&["rev-parse", "--git-path", "shallow"]);
        let engine = self.engine;
        let out = engine.run_untrusted(self.repo, &args, engine.list_bytes(), b"")?;
        check_output(&out, self.repo)?;
        let path = String::from_utf8_lossy(&out.stdout).trim_end().to_owned();
        let cut_off = fs::read_to_string(self.repo.join(path)).unwrap_or_default();
        Ok(cut_off.lines().any(|id| id == commit))
    }
}

fn id_of(commit: &FileCommit) -> String {
    commit.commit.commit.clone()
}

fn file_commit(line: &[u8]) -> Option<FileCommit> {
    let line = String::from_utf8_lossy(line);
    let mut fields = line.splitn(5, '\0');
    let commit = fields.next()?.to_owned();
    let parents = fields.next()?.split_whitespace().map(str::to_owned);
    let parents = parents.collect();
    let author = fields.next()?.to_owned();
    let time = fields.next()?.parse().unwrap_or(0);
    let commit = VcsCommit {
        commit,
        author,
        time,
        summary: fields.next()?.to_owned(),
    };
    Some(FileCommit { commit, parents })
}
