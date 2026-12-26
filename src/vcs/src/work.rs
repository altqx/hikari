use std::io;
use std::path::{Component, Path, PathBuf};

use hikari_subtitle::{Document, SharedLine};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::address::without_credentials;
use crate::ass_diff::AssLineSnapshot;
use crate::engine::GitEngine;
use crate::error::{VcsFailure, VcsProblem};
use crate::file_change::Compared;
use crate::file_merge::{FileMerge, MergeAnswer};
use crate::guards::{LARGE_FILE_BYTES, has_conflict_marks};
use crate::history::{HistoryEnd, LineChange, LineHistoryEntry};
use crate::hosts::{MergeMethod, ReviewEvent};
use crate::pull_request::RequestedFile;
use crate::side_bar::{ChangeGroups, ChangedFile, FileState};
use crate::snapshot::{RepoSnapshot, UpstreamDistance};
use crate::stash::StagedAgain;
use crate::summary::{ChangeSummary, SummaryLimits, whole_line};
use crate::types::{PushTarget, RefName, RepoOperation, StashEntry, TrustMode, VcsCommit};

const LIMITS: SummaryLimits = SummaryLimits {
    rows_in_file: 400,
    characters_in_value: 400,
    bytes: 100_000,
};
const COMMITS: usize = 30;
const LINE_CHANGES: usize = 20;
const KEPT_FROM_AI: &str = "kept_from_ai";
const MAX_COMMIT_MESSAGE_BYTES: usize = 65_536;

fn yes() -> bool {
    true
}

/// Whose version of a conflict wins. Yours is the current branch's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeWinner {
    Yours,
    Theirs,
}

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
    Stage {
        paths: Vec<String>,
        #[serde(default)]
        loses: Vec<String>,
        #[serde(default)]
        resolves: Vec<String>,
    },
    #[serde(rename = "vcs.unstage")]
    Unstage {
        paths: Vec<String>,
        #[serde(default)]
        loses: Vec<String>,
    },
    #[serde(rename = "vcs.discard")]
    Discard { paths: Vec<String> },
    #[serde(rename = "vcs.commit")]
    Commit {
        message: String,
        #[serde(default)]
        amend: bool,
        current: Option<String>,
        head: Option<String>,
        staged: Option<Vec<String>>,
    },
    #[serde(rename = "vcs.branch_create")]
    CreateBranch {
        name: String,
        from: Option<String>,
        current: Option<String>,
        head: Option<String>,
    },
    #[serde(rename = "vcs.switch")]
    Switch { branch: String },
    #[serde(rename = "vcs.stash_push")]
    PushStash {
        message: Option<String>,
        current: Option<String>,
        head: Option<String>,
    },
    #[serde(rename = "vcs.stash_apply")]
    ApplyStash {
        stash: String,
        current: Option<String>,
        head: Option<String>,
    },
    #[serde(rename = "vcs.fetch")]
    Fetch {},
    #[serde(rename = "vcs.pull")]
    Pull {
        #[serde(default)]
        rebase: bool,
        current: Option<String>,
        head: Option<String>,
    },
    #[serde(rename = "vcs.push")]
    Push {
        current: Option<String>,
        head: Option<String>,
        to: Option<String>,
        address: Option<String>,
    },
    #[serde(rename = "vcs.repositories")]
    Repositories {},
    #[serde(rename = "vcs.stashes")]
    Stashes {},
    #[serde(rename = "vcs.remotes")]
    Remotes {},
    #[serde(rename = "vcs.branch_delete")]
    DeleteBranch {
        branch: String,
        #[serde(default)]
        force: bool,
        tip: Option<String>,
    },
    #[serde(rename = "vcs.stash_drop")]
    DropStash { stash: String },
    #[serde(rename = "vcs.init")]
    Init {
        #[serde(default)]
        gitignore: bool,
    },
    #[serde(rename = "vcs.clone")]
    Clone { address: String, folder: PathBuf },
    #[serde(rename = "vcs.merge_resolve")]
    ResolveMerge {
        path: String,
        take: Option<MergeWinner>,
        text: Option<String>,
        seen: Option<String>,
    },
    #[serde(rename = "hosts.instances")]
    Instances {},
    #[serde(rename = "hosts.comment", rename_all = "camelCase")]
    Comment {
        number: u64,
        text: String,
        thread: Option<String>,
        path: Option<String>,
        line: Option<u32>,
        old_line: Option<u32>,
        old_path: Option<String>,
        to: Option<String>,
        head: Option<String>,
    },
    #[serde(rename = "hosts.review_submit")]
    SubmitReview {
        number: u64,
        verdict: ReviewEvent,
        #[serde(default)]
        text: String,
        to: Option<String>,
        head: Option<String>,
    },
    #[serde(rename = "hosts.thread_resolve")]
    ResolveThread {
        number: u64,
        thread: String,
        #[serde(default = "yes")]
        resolved: bool,
        to: Option<String>,
    },
    #[serde(rename = "hosts.merge")]
    MergePullRequest {
        number: u64,
        method: Option<MergeMethod>,
        to: Option<String>,
        head: Option<String>,
        target: Option<String>,
    },
    #[serde(rename = "hosts.checks")]
    Checks { commit: Option<String> },
    #[serde(rename = "hosts.checks_rerun")]
    RerunChecks {
        commit: Option<String>,
        to: Option<String>,
    },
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
        current: Option<String>,
        to: Option<String>,
    },
}

/// One thing the user is told before they allow a [`GitWork`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutWork {
    /// A name for the interface to translate, such as `branch`.
    pub what: &'static str,
    pub text: String,
}

/// What a [`GitWork`] would do now. With `params` it refuses once that isn't so any more.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettledWork {
    pub params: serde_json::Map<String, Value>,
    /// The user has to be asked whatever they allowed before.
    pub must_ask: bool,
    pub about: Vec<AboutWork>,
}

impl SettledWork {
    pub fn tell(&mut self, what: &'static str, text: impl Into<String>) {
        let text = text.into();
        if !text.is_empty() {
            self.about.push(AboutWork { what, text });
        }
    }

    pub fn pin(&mut self, param: &str, value: impl Into<Value>) {
        self.params.insert(param.to_owned(), value.into());
    }
}

/// The Line of an open document that a history is asked for.
#[derive(Clone)]
pub struct AskedLine {
    /// The document's path in the repository.
    pub path: String,
    pub document: Document<SharedLine>,
    pub line: usize,
}

/// An operation that an AI thread or a plugin asked for, and what it is about.
#[derive(Clone)]
pub struct AskedGit {
    pub work: GitWork,
    /// The repository that was named.
    pub repository: Option<PathBuf>,
    /// The Project of the thread or of the plugin's call.
    pub project: Option<PathBuf>,
    /// The file of the open document it is about.
    pub file: Option<PathBuf>,
    pub line: Option<(Document<SharedLine>, usize)>,
    pub by_plugin: bool,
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
        matches!(self, Self::Fetch {} | Self::Pull { .. } | Self::Push { .. })
    }

    pub fn only_reads(&self) -> bool {
        matches!(
            self,
            Self::Status {}
                | Self::Diff { .. }
                | Self::Log { .. }
                | Self::LineHistory { .. }
                | Self::Repositories {}
                | Self::Stashes {}
                | Self::Remotes {}
                | Self::PullRequests {}
                | Self::PullRequest { .. }
                | Self::Instances {}
                | Self::Checks { .. }
        )
    }

    /// Whether AI threads don't get it.
    pub fn is_for_plugins(&self) -> bool {
        matches!(
            self,
            Self::Repositories {}
                | Self::Stashes {}
                | Self::Remotes {}
                | Self::DeleteBranch { .. }
                | Self::DropStash { .. }
                | Self::Init { .. }
                | Self::Clone { .. }
                | Self::ResolveMerge { .. }
                | Self::Instances {}
                | Self::Comment { .. }
                | Self::SubmitReview { .. }
                | Self::ResolveThread { .. }
                | Self::MergePullRequest { .. }
                | Self::Checks { .. }
                | Self::RerunChecks { .. }
        )
    }

    pub fn is_at_site(&self) -> bool {
        matches!(
            self,
            Self::PullRequests {}
                | Self::PullRequest { .. }
                | Self::CreatePullRequest { .. }
                | Self::Instances {}
                | Self::Comment { .. }
                | Self::SubmitReview { .. }
                | Self::ResolveThread { .. }
                | Self::MergePullRequest { .. }
                | Self::Checks { .. }
                | Self::RerunChecks { .. }
        )
    }

    /// Whether it sends something out or loses something, whatever the repository's state is.
    pub fn sends_or_loses(&self) -> bool {
        let changes_site = self.is_at_site() && !self.only_reads();
        changes_site
            || matches!(
                self,
                Self::Push { .. }
                    | Self::Discard { .. }
                    | Self::Commit { amend: true, .. }
                    | Self::DeleteBranch { force: true, .. }
                    | Self::DropStash { .. }
                    | Self::Clone { .. }
                    | Self::ResolveMerge { .. }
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
                | Self::ResolveMerge { .. }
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
        let is_kept_back = around.is_kept_back;
        self.require_same_place(git, repo)?;
        match self {
            Self::Status {} => Ok(status(git, &git.snapshot(repo)?, around.is_kept_back)),
            Self::Diff {
                paths,
                staged,
                commit,
                since,
            } => {
                for path in paths {
                    validate_vcs_path(repo, path, true)?;
                    if is_kept_back(path) || is_kept_back(&format!("{path}/")) {
                        return Err(kept_from_ai());
                    }
                }
                if let Some(c) = commit
                    && !is_safe_vcs_ref(c)
                {
                    return Err(VcsFailure::new(
                        VcsProblem::NoRef,
                        format!("Invalid commit reference “{c}”."),
                    ));
                }
                if let Some(s) = since
                    && !is_safe_vcs_ref(s)
                {
                    return Err(VcsFailure::new(
                        VcsProblem::NoRef,
                        format!("Invalid base reference “{s}”."),
                    ));
                }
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
                let path = path.as_deref().map(in_plain_parts).transpose()?;
                let is_kept = |path: &str| is_kept_back(path) || is_kept_back(&format!("{path}/"));
                if path.as_deref().is_some_and(is_kept) {
                    return Err(kept_from_ai());
                }
                let commits = match path {
                    Some(path) => {
                        let commits =
                            git.file_commits(repo, rev.unwrap_or("HEAD"), &path, limit)?;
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
                line_history(
                    git,
                    repo,
                    &line,
                    limit.unwrap_or(LINE_CHANGES),
                    is_kept_back,
                )
            }
            Self::Stage {
                paths,
                loses,
                resolves,
            } => {
                for path in paths {
                    validate_vcs_path(repo, path, true)?;
                }
                let groups = ChangeGroups::new(&git.status(repo)?);
                require_listed(paths, &[&groups.changes, &groups.conflicts])?;
                require_no_conflict_marks(git, repo, paths)?;
                require_known_losses(paths, loses, &groups)?;
                let mut settles = in_conflict(paths, &groups).into_iter();
                if let Some(path) = settles.find(|path| !resolves.contains(path)) {
                    let message = format!(
                        "“{path}” is in conflict, and the user wasn't asked whether it is resolved."
                    );
                    return Err(VcsFailure::new(VcsProblem::Conflict, message));
                }
                git.stage_files(repo, &borrowed(paths))?;
                done()
            }
            Self::Unstage { paths, loses } => {
                let groups = ChangeGroups::new(&git.status(repo)?);
                require_listed(paths, &[&groups.staged])?;
                require_known_losses(paths, loses, &groups)?;
                git.unstage_files(repo, &borrowed(paths))?;
                done()
            }
            Self::Discard { paths } => {
                let groups = ChangeGroups::new(&git.status(repo)?);
                require_listed(paths, &[&groups.changes])?;
                git.discard(repo, &borrowed(paths), around.trash)?;
                done()
            }
            Self::Commit {
                message,
                amend,
                staged,
                ..
            } => {
                let asked = staged.as_deref();
                commit(git, repo, (message, *amend, asked), is_kept_back)
            }
            Self::CreateBranch { name, from, .. } => {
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
            Self::PushStash { message, .. } => {
                git.stash_push(repo, message.as_deref(), false)?;
                done()
            }
            Self::ApplyStash { stash, .. } => {
                let index = find_stash(git, repo, stash)?.index;
                let staged = git.stash_apply(repo, index, true)?;
                Ok(json!({ "staged": staged == StagedAgain::Yes }))
            }
            Self::Fetch {} => git.fetch(repo).and_then(|()| done()),
            Self::Pull { rebase, .. } => git.pull(repo, *rebase).and_then(|()| done()),
            Self::Push { to, address, .. } => push(git, repo, (to.as_deref(), address.as_deref())),
            Self::Stashes {} => Ok(json!({ "stashes": stashes_told(&git.stashes(repo)?) })),
            Self::Remotes {} => {
                let remotes = git.remotes(repo)?.into_iter().map(
                    |it| json!({ "name": it.name, "fetch": it.fetch_url, "push": it.push_url }),
                );
                Ok(json!({ "remotes": remotes.collect::<Vec<_>>() }))
            }
            Self::DeleteBranch { branch, force, tip } => {
                let now = last_commit(git, repo, branch)?.commit;
                if tip.as_ref().is_some_and(|asked| *asked != now) {
                    return Err(changed_meanwhile());
                }
                git.delete_branch(repo, branch, *force)?;
                done()
            }
            Self::DropStash { stash } => {
                git.stash_drop(repo, find_stash(git, repo, stash)?.index)?;
                done()
            }
            Self::ResolveMerge {
                path,
                take,
                text,
                seen,
            } => {
                let (merge, result) = merged(git, repo, path, (*take, text.as_deref()))?;
                if seen
                    .as_ref()
                    .is_some_and(|asked| *asked != merge.fingerprint())
                {
                    return Err(changed_meanwhile());
                }
                git.finish_merge_keeping(repo, &merge, &result, Some(around.trash))?;
                done()
            }
            _ => Err(failed("This isn't done in a repository.")),
        }
    }
}

impl GitWork {
    fn require_same_place(&self, git: &GitEngine, repo: &Path) -> Result<(), VcsFailure> {
        let (Self::Commit { current, head, .. }
        | Self::CreateBranch { current, head, .. }
        | Self::PushStash { current, head, .. }
        | Self::ApplyStash { current, head, .. }
        | Self::Pull { current, head, .. }
        | Self::Push { current, head, .. }) = self
        else {
            return Ok(());
        };
        if current.is_none() && head.is_none() {
            return Ok(());
        }
        let now = git.status(repo)?.branch;
        let is_other = |asked: &Option<String>, now: Option<String>| {
            let asked = asked.as_ref();
            asked.is_some_and(|asked| *asked != now.unwrap_or_default())
        };
        if is_other(current, now.head) || is_other(head, now.oid) {
            return Err(changed_meanwhile());
        }
        Ok(())
    }

    /// Reads what it would do in `repo` now, for the question to the user.
    pub fn settle(&self, git: &GitEngine, repo: &Path) -> Result<SettledWork, VcsFailure> {
        let mut settled = SettledWork::default();
        let folder = repo.to_string_lossy();
        settled.pin("repository", &*folder);
        settled.tell("repository", folder);
        let status = git.status(repo)?;
        let head = status.branch.head.clone().unwrap_or_default();
        let commit = status.branch.oid.clone().unwrap_or_default();
        let on_branch = |settled: &mut SettledWork| {
            settled.pin("current", &*head);
            settled.pin("head", &*commit);
            settled.tell("branch", &*head);
        };
        match self {
            Self::Commit { message, amend, .. } => {
                on_branch(&mut settled);
                settled.tell("message", message);
                if *amend {
                    settled.tell("replaces", git.log(repo, None, 1)?.remove(0).summary);
                    let upstream = status.branch.upstream.as_deref();
                    let pushed_to = upstream.filter(|_| status.branch.ahead == 0);
                    settled.tell("already_on", pushed_to.unwrap_or_default());
                }
                let staged = staged_paths(&ChangeGroups::new(&status));
                settled.tell("files", staged.join("\n"));
                settled.pin("staged", staged);
            }
            Self::Stage { paths, .. } | Self::Unstage { paths, .. } => {
                let is_stage = matches!(self, Self::Stage { .. });
                for path in paths {
                    validate_vcs_path(repo, path, is_stage)?;
                }
                let groups = ChangeGroups::new(&status);
                if is_stage {
                    require_listed(paths, &[&groups.changes, &groups.conflicts])?;
                } else {
                    require_listed(paths, &[&groups.staged])?;
                }
                settled.tell("files", paths.join("\n"));
                let loses = in_two_versions(paths, &groups);
                settled.tell("loses", loses.join("\n"));
                settled.must_ask = !loses.is_empty();
                settled.pin("loses", loses);
                if matches!(self, Self::Stage { .. }) {
                    require_no_conflict_marks(git, repo, paths)?;
                    settle_conflicts(&mut settled, git, repo, in_conflict(paths, &groups));
                }
            }
            Self::Discard { paths } => {
                require_listed(paths, &[&ChangeGroups::new(&status).changes])?;
                settled.tell("files", paths.join("\n"));
            }
            Self::CreateBranch { name, from, .. } => {
                settled.tell("new_branch", name);
                if from.is_none() {
                    settled.pin("current", &*head);
                    settled.pin("head", &*commit);
                }
                settled.tell("from", from.clone().unwrap_or(head));
            }
            Self::Switch { branch } => {
                settled.tell("from", head);
                settled.tell("to", branch);
            }
            Self::PushStash { message, .. } => {
                on_branch(&mut settled);
                settled.tell("message", message.clone().unwrap_or_default());
            }
            Self::ApplyStash { stash, .. } => {
                settled.tell("stash", find_stash(git, repo, stash)?.message);
                on_branch(&mut settled);
            }
            Self::DropStash { stash } => {
                settled.tell("stash", find_stash(git, repo, stash)?.message);
            }
            Self::DeleteBranch { branch, .. } => {
                let last = last_commit(git, repo, branch)?;
                settled.tell("branch", branch);
                settled.tell("last_commit", last.summary);
                settled.pin("tip", last.commit);
            }
            Self::ResolveMerge {
                path, take, text, ..
            } => {
                let (merge, _) = merged(git, repo, path, (*take, text.as_deref()))?;
                settled.pin("seen", merge.fingerprint());
                let what = match take {
                    Some(MergeWinner::Yours) => "takes_yours",
                    Some(MergeWinner::Theirs) => "takes_theirs",
                    None => "takes_own_text",
                };
                settled.tell(what, path);
                if merge.is_only_on_disk() {
                    settled.tell("to_trash", path);
                }
            }
            Self::Pull { rebase, .. } => {
                on_branch(&mut settled);
                let what = if *rebase { "rebases_onto" } else { "from" };
                settled.tell(what, status.branch.upstream.unwrap_or_default());
            }
            Self::Push { .. } => {
                let (branch, target) = push_target(git, repo)?;
                let (to, address) = goes_to(git, repo, &target)?;
                settled.pin("current", &*branch);
                settled.pin("head", &*commit);
                settled.tell("branch", branch);
                settled.pin("to", &*to);
                settled.tell("to", to);
                settled.pin("address", &*address);
                settled.tell("address", address);
            }
            Self::CreatePullRequest {
                title,
                body,
                target,
                draft,
                ..
            } => {
                settled.pin("current", &*head);
                settled.tell("branch", &*head);
                let what = target_of_request(*draft);
                settled.tell(what, target.clone().unwrap_or_default());
                settled.tell("title", title);
                settled.tell("text", body);
            }
            _ => {}
        }
        Ok(settled)
    }
}

fn is_safe_vcs_ref(r: &str) -> bool {
    !r.is_empty()
        && !r.starts_with('-')
        && !r.contains("..")
        && !r.contains('\0')
        && !r.contains('\\')
        && !r.starts_with('/')
        && !r.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn validate_vcs_path(repo: &Path, path: &str, check_symlinks: bool) -> Result<(), VcsFailure> {
    if path.is_empty()
        || path.starts_with('-')
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path.chars().any(char::is_control)
        || (path.len() >= 2
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.as_bytes()[1] == b':')
    {
        return Err(VcsFailure::new(
            VcsProblem::NoFile,
            format!("Refused unsafe repository path “{path}”."),
        ));
    }
    let segments: Vec<&str> = path.split('/').collect();
    for seg in &segments {
        if seg.is_empty()
            || *seg == "."
            || *seg == ".."
            || seg.eq_ignore_ascii_case(".git")
            || seg.eq_ignore_ascii_case(".hikari")
        {
            return Err(VcsFailure::new(
                VcsProblem::NoFile,
                format!("Refused unsafe repository path “{path}”."),
            ));
        }
    }
    if check_symlinks {
        let root = std::fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
        let mut cursor = root;
        for seg in segments {
            cursor.push(seg);
            match std::fs::symlink_metadata(&cursor) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(VcsFailure::new(
                        VcsProblem::NoFile,
                        format!("Refused symlink path “{path}”."),
                    ));
                }
                Ok(_) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                Err(_) => {
                    return Err(VcsFailure::new(
                        VcsProblem::NoFile,
                        format!("Could not verify path “{path}”."),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn in_plain_parts(path: &str) -> Result<String, VcsFailure> {
    let parts = Path::new(path).components().map(|part| match part {
        Component::Normal(part) => part.to_str(),
        _ => None,
    });
    let parts: Option<Vec<_>> = parts.collect();
    let parts = parts.filter(|parts| !parts.is_empty());
    parts.map(|parts| parts.join("/")).ok_or_else(|| {
        let message = "Give the path from the repository's folder, without “..”.";
        VcsFailure::new(VcsProblem::NoFile, message)
    })
}

fn staged_paths(groups: &ChangeGroups) -> Vec<String> {
    groups.staged.iter().map(|it| it.path.clone()).collect()
}

fn find_stash(git: &GitEngine, repo: &Path, stash: &str) -> Result<StashEntry, VcsFailure> {
    let mut stashes = git.stashes(repo)?.into_iter();
    let no_such_stash = || VcsFailure::new(VcsProblem::NoRef, "The repository has no such stash.");
    stashes
        .find(|entry| entry.commit == stash)
        .ok_or_else(no_such_stash)
}

fn stashes_told(stashes: &[StashEntry]) -> Vec<Value> {
    let told =
        |it: &StashEntry| json!({ "stash": it.commit, "message": it.message, "time": it.time });
    stashes.iter().map(told).collect()
}

fn last_commit(git: &GitEngine, repo: &Path, branch: &str) -> Result<VcsCommit, VcsFailure> {
    if !git.has_branch(repo, branch)? {
        let message = format!("The repository has no branch “{branch}”.");
        return Err(VcsFailure::new(VcsProblem::NoRef, message));
    }
    let last = git.log(repo, Some(&format!("refs/heads/{branch}")), 1)?;
    last.into_iter().next().ok_or_else(changed_meanwhile)
}

/// What the user is told about the branch that a pull request goes into.
pub fn target_of_request(is_draft: bool) -> &'static str {
    if is_draft { "draft_target" } else { "target" }
}

fn merged(
    git: &GitEngine,
    repo: &Path,
    path: &str,
    by: (Option<MergeWinner>, Option<&str>),
) -> Result<(FileMerge, Vec<u8>), VcsFailure> {
    let conflict = |message: &str| VcsFailure::new(VcsProblem::Conflict, message);
    let groups = ChangeGroups::new(&git.status(repo)?);
    require_listed(&[path.to_owned()], &[&groups.conflicts])?;
    let merge = git.open_merge(repo, path)?.ok_or_else(|| {
        conflict("Only a subtitle file that both branches still have can be merged here.")
    })?;
    let result = match by {
        (Some(winner), None) => {
            let answer = match winner {
                MergeWinner::Yours => MergeAnswer::Yours,
                MergeWinner::Theirs => MergeAnswer::Theirs,
            };
            let answers = vec![answer; merge.conflicts.len()];
            merge
                .result(&answers)
                .map_err(|_| conflict("The versions can't be merged this way."))?
        }
        (None, Some(text)) if has_conflict_marks(text.as_bytes()) => {
            return Err(conflict("The text still has conflict marks."));
        }
        (None, Some(_)) if !merge.is_utf8() => {
            return Err(conflict(
                "The file isn't in UTF-8. Give take instead of text.",
            ));
        }
        (None, Some(text)) => text.as_bytes().to_vec(),
        _ => return Err(failed("Give either take or text.")),
    };
    Ok((merge, result))
}

fn changed_meanwhile() -> VcsFailure {
    let message = "The repository changed since the user was asked. Read the status and ask again.";
    VcsFailure::new(VcsProblem::ChangedMeanwhile, message)
}

fn kept_from_ai() -> VcsFailure {
    VcsFailure::new(VcsProblem::NoFile, "The user keeps this file from AI.")
}

/// Names the files that the AI may know, and counts the others.
pub fn names_for_ai<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    is_kept_back: &dyn Fn(&str) -> bool,
) -> String {
    let (kept, told): (Vec<&str>, Vec<&str>) = paths.into_iter().partition(|it| is_kept_back(it));
    let mut names = told.join(", ");
    if !kept.is_empty() {
        let and = if names.is_empty() { "" } else { " and " };
        names.push_str(&format!("{and}{} files kept from AI", kept.len()));
    }
    names
}

/// The files with staged changes and others after them. Staging or unstaging one loses its staged
/// version, which nothing else has.
fn in_two_versions(paths: &[String], groups: &ChangeGroups) -> Vec<String> {
    let is_in = |list: &[ChangedFile], path: &str| list.iter().any(|it| it.path == path);
    let both = |path: &&String| is_in(&groups.staged, path) && is_in(&groups.changes, path);
    paths.iter().filter(both).cloned().collect()
}

fn require_no_conflict_marks(
    git: &GitEngine,
    repo: &Path,
    paths: &[String],
) -> Result<(), VcsFailure> {
    match paths.iter().find(|path| git.has_conflict_marks(repo, path)) {
        Some(path) => {
            let message = format!("“{path}” still has conflict marks in it.");
            Err(VcsFailure::new(VcsProblem::Conflict, message))
        }
        None => Ok(()),
    }
}

fn in_conflict(paths: &[String], groups: &ChangeGroups) -> Vec<String> {
    let is_open = |path: &&String| groups.conflicts.iter().any(|it| it.path == **path);
    paths.iter().filter(is_open).cloned().collect()
}

fn settle_conflicts(
    settled: &mut SettledWork,
    git: &GitEngine,
    repo: &Path,
    resolves: Vec<String>,
) {
    let (one_side, others): (Vec<_>, Vec<_>) =
        { resolves.iter().cloned() }.partition(|path| git.looks_unmerged(repo, path));
    settled.tell("resolves", others.join("\n"));
    settled.tell("resolves_one_side", one_side.join("\n"));
    settled.must_ask |= !resolves.is_empty();
    settled.pin("resolves", resolves);
}

fn require_known_losses(
    paths: &[String],
    known: &[String],
    groups: &ChangeGroups,
) -> Result<(), VcsFailure> {
    let lost = in_two_versions(paths, groups);
    match lost.iter().find(|path| !known.contains(path)) {
        Some(path) => Err(failed(format!(
            "“{path}” has staged changes and others after them, and the user wasn't asked about that."
        ))),
        None => Ok(()),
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
        "stashes": stashes_told(&at.stashes),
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
        Compared::Unmerged => {
            let conflicts = ChangeGroups::new(&git.status(repo)?).conflicts.into_iter();
            conflicts.map(|it| (it.path, None)).collect()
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
    is_kept_back: &dyn Fn(&str) -> bool,
) -> Result<Value, VcsFailure> {
    let AskedLine {
        path,
        document,
        line,
    } = asked;
    if is_kept_back(path) {
        return Err(kept_from_ai());
    }
    let mut history = git.line_history_of_document(repo, path, document, *line, limit)?;
    let was_kept = |entry: &LineHistoryEntry| is_kept_back(&entry.path);
    let mut end = match history.end {
        HistoryEnd::FileCreated => "file_created",
        HistoryEnd::NotFoundBefore => "not_found_before",
        HistoryEnd::MoreBefore => "more_before",
        HistoryEnd::ShallowClone => "shallow_clone",
    };
    if let Some(kept) = history.entries.iter().position(was_kept) {
        history.entries.truncate(kept);
        end = KEPT_FROM_AI;
    }
    let came_from_kept =
        |entry: &LineHistoryEntry| entry.path_before.as_deref().is_some_and(is_kept_back);
    if let Some(moved) = history.entries.iter().position(came_from_kept) {
        history.entries.truncate(moved + 1);
        history.entries[moved].before = None;
        end = KEPT_FROM_AI;
    }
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
        "end": end,
    }))
}

fn commit(
    git: &GitEngine,
    repo: &Path,
    (message, amend, staged): (&str, bool, Option<&[String]>),
    is_kept_back: &dyn Fn(&str) -> bool,
) -> Result<Value, VcsFailure> {
    let groups = ChangeGroups::new(&git.status(repo)?);
    if staged.is_some_and(|asked| staged_paths(&groups) != asked) {
        return Err(changed_meanwhile());
    }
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
    if message.len() > MAX_COMMIT_MESSAGE_BYTES
        || message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(failed(
            "The message exceeds the maximum length or contains disallowed control characters.",
        ));
    }
    let large = git.large_staged_files(repo, LARGE_FILE_BYTES)?;
    if !large.is_empty() {
        let names = names_for_ai(large.iter().map(|file| &*file.path), is_kept_back);
        let message = format!(
            "Too large to commit without asking the user: {names}. Unstage them, or let the user commit."
        );
        return Err(VcsFailure::new(VcsProblem::TooLarge, message));
    }
    let commit = git.commit(repo, message, amend)?;
    Ok(json!({ "commit": commit }))
}

fn push_target(git: &GitEngine, repo: &Path) -> Result<(String, PushTarget), VcsFailure> {
    let head = git.status(repo)?.branch.head;
    let branch = head.ok_or_else(|| failed("No branch is checked out."))?;
    let target = git.push_target(repo, &branch)?;
    let target = target.ok_or_else(|| {
        failed("Git doesn't know which remote to push to. The user has to choose one first.")
    })?;
    Ok((branch, target))
}

fn goes_to(
    git: &GitEngine,
    repo: &Path,
    target: &PushTarget,
) -> Result<(String, String), VcsFailure> {
    let remote = without_credentials(&target.remote);
    let addresses = git.push_addresses(repo, &target.remote);
    let to = format!("{remote}/{}", target.branch);
    Ok((to, addresses.unwrap_or(remote)))
}

fn push(
    git: &GitEngine,
    repo: &Path,
    (to, address): (Option<&str>, Option<&str>),
) -> Result<Value, VcsFailure> {
    let (branch, target) = push_target(git, repo)?;
    let now = goes_to(git, repo, &target)?;
    if to.is_some_and(|asked| asked != now.0) || address.is_some_and(|asked| asked != now.1) {
        return Err(changed_meanwhile());
    }
    git.push(repo, &branch, &target)?;
    let remote = without_credentials(&target.remote);
    Ok(json!({ "remote": remote, "branch": target.branch }))
}
