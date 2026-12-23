use std::io;
use std::path::{Path, PathBuf};

use hikari_subtitle::{Document, SharedLine};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ass_diff::AssLineSnapshot;
use crate::engine::GitEngine;
use crate::error::{VcsFailure, VcsProblem};
use crate::file_change::Compared;
use crate::guards::LARGE_FILE_BYTES;
use crate::history::{HistoryEnd, LineChange};
use crate::pull_request::RequestedFile;
use crate::side_bar::{ChangeGroups, ChangedFile, FileState};
use crate::snapshot::{RepoSnapshot, UpstreamDistance};
use crate::stash::StagedAgain;
use crate::summary::{ChangeSummary, SummaryLimits, whole_line};
use crate::types::{RefName, RepoOperation, TrustMode, VcsCommit};

const LIMITS: SummaryLimits = SummaryLimits {
    rows_in_file: 400,
    characters_in_value: 400,
    bytes: 100_000,
};
const COMMITS: usize = 30;
const LINE_CHANGES: usize = 20;

/// One API operation on a repository, with its parameters.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "operation", content = "params")]
pub enum GitWork {
    #[serde(rename = "vcs.status")]
    Status {},
    #[serde(rename = "vcs.diff")]
    Diff {
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        staged: bool,
        commit: Option<String>,
        since: Option<String>,
    },
    #[serde(rename = "vcs.log")]
    Log {
        path: Option<String>,
        branch: Option<String>,
        limit: Option<usize>,
    },
    #[serde(rename = "vcs.line_history")]
    LineHistory { limit: Option<usize> },
    #[serde(rename = "vcs.stage")]
    Stage { paths: Vec<String> },
    #[serde(rename = "vcs.unstage")]
    Unstage { paths: Vec<String> },
    #[serde(rename = "vcs.discard")]
    Discard { paths: Vec<String> },
    #[serde(rename = "vcs.commit")]
    Commit {
        message: String,
        #[serde(default)]
        amend: bool,
    },
    #[serde(rename = "vcs.branch_create")]
    CreateBranch { name: String, from: Option<String> },
    #[serde(rename = "vcs.switch")]
    Switch { branch: String },
    #[serde(rename = "vcs.stash_push")]
    PushStash { message: Option<String> },
    #[serde(rename = "vcs.stash_apply")]
    ApplyStash { stash: String },
    #[serde(rename = "vcs.fetch")]
    Fetch {},
    #[serde(rename = "vcs.pull")]
    Pull {
        #[serde(default)]
        rebase: bool,
    },
    #[serde(rename = "vcs.push")]
    Push {},
    #[serde(rename = "hosts.pull_requests")]
    PullRequests {},
    #[serde(rename = "hosts.pull_request")]
    PullRequest { number: u64 },
    #[serde(rename = "hosts.pull_request_create")]
    CreatePullRequest {
        title: String,
        #[serde(default)]
        body: String,
        target: Option<String>,
        #[serde(default)]
        draft: bool,
    },
}

/// The Line of an open document that a history is asked for.
#[derive(Clone)]
pub struct AskedLine {
    /// The document's path in the repository.
    pub path: String,
    pub document: Document<SharedLine>,
    pub line: usize,
}

/// An operation that an AI thread asked for, and what it is about.
#[derive(Clone)]
pub struct AskedGit {
    pub work: GitWork,
    /// The repository the thread named.
    pub repository: Option<PathBuf>,
    /// The thread's Project.
    pub project: Option<PathBuf>,
    /// The file of the open document it is about.
    pub file: Option<PathBuf>,
    pub line: Option<(Document<SharedLine>, usize)>,
}

/// What [`GitWork::run`] needs from the app.
pub struct WorkAround<'a> {
    pub line: Option<AskedLine>,
    /// Whether the user keeps a file from AI. Its content and name aren't told.
    pub is_kept_back: &'a dyn Fn(&str) -> bool,
    pub trash: &'a dyn Fn(&Path) -> io::Result<()>,
}

fn failed(message: impl Into<String>) -> VcsFailure {
    VcsFailure::new(VcsProblem::Failed, message)
}

fn borrowed(paths: &[String]) -> Vec<&str> {
    paths.iter().map(String::as_str).collect()
}

impl GitWork {
    pub fn read(operation: &str, params: &Value) -> Option<Self> {
        serde_json::from_value(json!({ "operation": operation, "params": params })).ok()
    }

    pub fn reaches_server(&self) -> bool {
        matches!(self, Self::Fetch {} | Self::Pull { .. } | Self::Push {})
    }

    pub fn only_reads(&self) -> bool {
        matches!(
            self,
            Self::Status {}
                | Self::Diff { .. }
                | Self::Log { .. }
                | Self::LineHistory { .. }
                | Self::PullRequests {}
                | Self::PullRequest { .. }
        )
    }

    /// Whether it may write files that are open in a tab.
    pub fn changes_open_files(&self) -> bool {
        matches!(
            self,
            Self::Discard { .. }
                | Self::Switch { .. }
                | Self::PushStash { .. }
                | Self::ApplyStash { .. }
                | Self::Pull { .. }
        )
    }

    /// Does it in `repo`, and gives the operation's result. The pull requests aren't Git's.
    pub fn run(
        &self,
        git: &GitEngine,
        repo: &Path,
        around: WorkAround<'_>,
    ) -> Result<Value, VcsFailure> {
        let done = || Ok(json!({}));
        match self {
            Self::Status {} => Ok(status(git, &git.snapshot(repo)?, around.is_kept_back)),
            Self::Diff {
                paths,
                staged,
                commit,
                since,
            } => {
                let compared = match (commit, since, staged) {
                    (Some(commit), None, false) => Compared::Commit(commit.clone()),
                    (None, Some(since), false) => Compared::Between {
                        base: since.clone(),
                        head: "HEAD".to_owned(),
                    },
                    (None, None, true) => Compared::Staged,
                    (None, None, false) => Compared::WorkingTree,
                    _ => return Err(failed("Give only one of staged, commit and since.")),
                };
                diff(git, repo, paths, &compared, around.is_kept_back)
            }
            Self::Log {
                path,
                branch,
                limit,
            } => {
                let (rev, limit) = (branch.as_deref(), limit.unwrap_or(COMMITS));
                let commits = match path {
                    Some(path) => {
                        let commits = git.file_commits(repo, rev.unwrap_or("HEAD"), path, limit)?;
                        commits.into_iter().map(|it| it.commit).collect()
                    }
                    None => git.log(repo, rev, limit)?,
                };
                Ok(json!({ "commits": commits }))
            }
            Self::LineHistory { limit } => {
                let line = around
                    .line
                    .ok_or_else(|| VcsFailure::new(VcsProblem::NoFile, "No Line was given."))?;
                line_history(git, repo, &line, limit.unwrap_or(LINE_CHANGES))
            }
            Self::Stage { paths } => {
                let groups = ChangeGroups::new(&git.status(repo)?);
                require_listed(paths, &[&groups.changes, &groups.conflicts])?;
                if let Some(path) = paths.iter().find(|path| git.has_conflict_marks(repo, path)) {
                    let message = format!("“{path}” still has conflict marks in it.");
                    return Err(VcsFailure::new(VcsProblem::Conflict, message));
                }
                git.stage_files(repo, &borrowed(paths))?;
                done()
            }
            Self::Unstage { paths } => {
                let groups = ChangeGroups::new(&git.status(repo)?);
                require_listed(paths, &[&groups.staged])?;
                git.unstage_files(repo, &borrowed(paths))?;
                done()
            }
            Self::Discard { paths } => {
                let groups = ChangeGroups::new(&git.status(repo)?);
                require_listed(paths, &[&groups.changes])?;
                git.discard(repo, &borrowed(paths), around.trash)?;
                done()
            }
            Self::Commit { message, amend } => commit(git, repo, message, *amend),
            Self::CreateBranch { name, from } => {
                git.create_branch(repo, name, from.as_deref().map(RefName::Branch))?;
                done()
            }
            Self::Switch { branch } => {
                if git.commits_on_no_branch(repo)? > 0 {
                    let message = "Commits here are on no branch. Create a branch for them first.";
                    return Err(failed(message));
                }
                git.switch_branch(repo, branch)?;
                done()
            }
            Self::PushStash { message } => {
                git.stash_push(repo, message.as_deref(), false)?;
                done()
            }
            Self::ApplyStash { stash } => {
                let stashes = git.stashes(repo)?;
                let found = stashes.iter().find(|entry| entry.commit == *stash);
                let found = found.ok_or_else(|| {
                    VcsFailure::new(VcsProblem::NoRef, "The repository has no such stash.")
                })?;
                let staged = git.stash_apply(repo, found.index, true)?;
                Ok(json!({ "staged": staged == StagedAgain::Yes }))
            }
            Self::Fetch {} => git.fetch(repo).and_then(|()| done()),
            Self::Pull { rebase } => git.pull(repo, *rebase).and_then(|()| done()),
            Self::Push {} => push(git, repo),
            Self::PullRequests {} | Self::PullRequest { .. } | Self::CreatePullRequest { .. } => {
                Err(failed("Pull requests are at the site, not in Git."))
            }
        }
    }
}

fn require_listed(paths: &[String], lists: &[&[ChangedFile]]) -> Result<(), VcsFailure> {
    let is_listed = |path: &String| {
        lists
            .iter()
            .any(|list| list.iter().any(|it| it.path == *path))
    };
    match paths.iter().find(|path| !is_listed(path)) {
        Some(path) => {
            let message = format!("“{path}” has no such change. Read the status first.");
            Err(VcsFailure::new(VcsProblem::NoFile, message))
        }
        None => Ok(()),
    }
}

fn named(change: FileState) -> &'static str {
    match change {
        FileState::Modified => "modified",
        FileState::Added => "added",
        FileState::New => "new",
        FileState::Deleted => "deleted",
        FileState::Renamed => "renamed",
        FileState::Conflict => "conflict",
    }
}

fn status(git: &GitEngine, at: &RepoSnapshot, is_kept_back: &dyn Fn(&str) -> bool) -> Value {
    let groups = ChangeGroups::new(&at.status);
    let all = [&groups.conflicts, &groups.staged, &groups.changes];
    let kept = all
        .into_iter()
        .flatten()
        .filter(|it| is_kept_back(&it.path));
    let left_out = kept.count();
    let told = |files: &[ChangedFile]| {
        let told = files.iter().filter(|file| !is_kept_back(&file.path));
        let told = told.map(|file| json!({ "path": file.path, "change": named(file.change) }));
        told.collect::<Vec<_>>()
    };
    let branches = at.branches.iter().map(|branch| {
        let mut told = json!({ "name": branch.name, "current": branch.current });
        if let Some(upstream) = &branch.upstream {
            told["upstream"] = json!(upstream.name);
            if let UpstreamDistance::Commits { ahead, behind } = upstream.distance {
                told["ahead"] = json!(ahead);
                told["behind"] = json!(behind);
            }
        }
        told
    });
    let stashes = at.stashes.iter().map(
        |stash| json!({ "stash": stash.commit, "message": stash.message, "time": stash.time }),
    );
    let mut told = json!({
        "trusted": git.trust() == TrustMode::Trusted,
        "branch": at.status.branch.head,
        "commit": at.status.branch.oid,
        "conflicts": told(&groups.conflicts),
        "staged": told(&groups.staged),
        "changes": told(&groups.changes),
        "leftOut": left_out,
        "branches": branches.collect::<Vec<_>>(),
        "remotes": at.remotes.iter().map(|remote| &remote.name).collect::<Vec<_>>(),
        "tags": at.tags.iter().map(|tag| &tag.name).collect::<Vec<_>>(),
        "stashes": stashes.collect::<Vec<_>>(),
    });
    if let Some(operation) = &at.operation {
        told["operation"] = json!(match operation.kind {
            RepoOperation::Merge => "merge",
            RepoOperation::Rebase => "rebase",
        });
    }
    told
}

fn diff(
    git: &GitEngine,
    repo: &Path,
    paths: &[String],
    compared: &Compared,
    is_kept_back: &dyn Fn(&str) -> bool,
) -> Result<Value, VcsFailure> {
    let files: Vec<(String, Option<String>)> = match compared {
        Compared::WorkingTree => {
            let groups = ChangeGroups::new(&git.status(repo)?);
            groups
                .changes
                .into_iter()
                .map(|it| (it.path, None))
                .collect()
        }
        Compared::Staged => {
            let status = git.status(repo)?;
            let staged = ChangeGroups::new(&status).staged.into_iter();
            let was_at = |path: &str| {
                let entry = status.entries.iter().find(|entry| entry.path == path);
                entry.and_then(|entry| entry.orig_path.clone())
            };
            staged
                .map(|it| (it.path.clone(), was_at(&it.path)))
                .collect()
        }
        Compared::Commit(commit) => with_old_paths(git.files_in_commit(repo, commit)?),
        Compared::Between { base, head } => with_old_paths(git.files_between(repo, base, head)?),
    };
    let is_asked = |path: &str| {
        let is_in = |folder: &String| {
            let rest = path.strip_prefix(folder.trim_end_matches('/'));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        paths.is_empty() || paths.iter().any(is_in)
    };
    let mut told = ChangeSummary::default();
    for (path, was_at) in files.into_iter().filter(|(path, _)| is_asked(path)) {
        if is_kept_back(&path) || was_at.as_deref().is_some_and(is_kept_back) {
            told.kept_back.push(path);
            continue;
        }
        let change = git.file_change(repo, &path, was_at.as_deref(), compared.clone())?;
        told.add(&change, LIMITS);
    }
    Ok(json!({
        "text": told.text,
        "leftOut": told.kept_back.len(),
        "shortened": told.is_shortened,
    }))
}

fn with_old_paths(files: Vec<RequestedFile>) -> Vec<(String, Option<String>)> {
    let files = files.into_iter();
    files.map(|file| (file.path, file.old_path)).collect()
}

fn line_history(
    git: &GitEngine,
    repo: &Path,
    asked: &AskedLine,
    limit: usize,
) -> Result<Value, VcsFailure> {
    let AskedLine {
        path,
        document,
        line,
    } = asked;
    let history = git.line_history_of_document(repo, path, document, *line, limit)?;
    let told = |line: &AssLineSnapshot| whole_line(line, LIMITS.characters_in_value);
    let entries = history.entries.iter().map(|entry| {
        let VcsCommit {
            commit,
            summary,
            author,
            time,
        } = &entry.commit;
        let mut step = json!({
            "commit": commit,
            "summary": summary,
            "author": author,
            "time": time,
            "path": entry.path,
            "number": entry.line + 1,
            "added": entry.change == LineChange::Added,
            "after": told(&entry.after),
        });
        if let Some(before) = &entry.before {
            step["before"] = json!(told(before));
        }
        step
    });
    Ok(json!({
        "uncommitted": history.uncommitted,
        "entries": entries.collect::<Vec<_>>(),
        "end": match history.end {
            HistoryEnd::FileCreated => "file_created",
            HistoryEnd::NotFoundBefore => "not_found_before",
            HistoryEnd::MoreBefore => "more_before",
            HistoryEnd::ShallowClone => "shallow_clone",
        },
    }))
}

fn commit(git: &GitEngine, repo: &Path, message: &str, amend: bool) -> Result<Value, VcsFailure> {
    let groups = ChangeGroups::new(&git.status(repo)?);
    if !groups.conflicts.is_empty() {
        let message = "Some files are in conflict. Resolve and stage them first.";
        return Err(VcsFailure::new(VcsProblem::Conflict, message));
    }
    if groups.staged.is_empty() && !amend && git.open_operation(repo)?.is_none() {
        return Err(failed("Nothing is staged."));
    }
    if message.trim().is_empty() {
        return Err(failed("The message is empty."));
    }
    let large = git.large_staged_files(repo, LARGE_FILE_BYTES)?;
    if !large.is_empty() {
        let names: Vec<&str> = large.iter().map(|file| file.path.as_str()).collect();
        let message = format!(
            "Too large to commit without asking the user: {}. Unstage them, or let the user commit.",
            names.join(", ")
        );
        return Err(VcsFailure::new(VcsProblem::TooLarge, message));
    }
    let commit = git.commit(repo, message, amend)?;
    Ok(json!({ "commit": commit }))
}

fn push(git: &GitEngine, repo: &Path) -> Result<Value, VcsFailure> {
    let head = git.status(repo)?.branch.head;
    let branch = head.ok_or_else(|| failed("No branch is checked out."))?;
    let target = git.push_target(repo, &branch)?;
    let target = target.ok_or_else(|| {
        failed("Git doesn't know which remote to push to. The user has to choose one first.")
    })?;
    git.push(repo, &branch, &target)?;
    Ok(json!({ "remote": target.remote, "branch": target.branch }))
}
