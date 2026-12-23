use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::VcsFailure;

/// Semantic version parsed from `git --version`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Execution trust policy per ADR 0030 and ADR 0035.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustMode {
    Trusted,
    Untrusted,
}

/// Time and output size caps enforced on Git CLI subprocesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitLimits {
    pub timeout_ms: u64,
    /// For the status, which looks at every file. A large folder on a busy disk takes long.
    pub all_files_timeout_ms: u64,
    /// Longer than `timeout_ms`, because a commit or a switch runs the user's own hooks.
    pub write_timeout_ms: u64,
    pub network_stall_ms: u64,
    pub file_bytes: usize,
    pub list_bytes: usize,
    pub error_bytes: usize,
}

impl Default for GitLimits {
    fn default() -> Self {
        Self {
            timeout_ms: 10_000,
            all_files_timeout_ms: 120_000,
            write_timeout_ms: 600_000,
            network_stall_ms: 60_000,
            file_bytes: 16 << 20,
            list_bytes: 32 << 20,
            error_bytes: 64 << 10,
        }
    }
}

/// One branch or tag reported by `VcsPort::refs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcsRef {
    pub name: String,
    pub commit: String,
    pub current: bool,
}

/// A branch or tag to start from or merge. Each kind can hold the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefName<'a> {
    Branch(&'a str),
    RemoteBranch(&'a str),
    Tag(&'a str),
}

impl<'a> RefName<'a> {
    pub(crate) fn short_and_full(self) -> (&'a str, String) {
        let (short, folder) = match self {
            Self::Branch(name) => (name, "heads"),
            Self::RemoteBranch(name) => (name, "remotes"),
            Self::Tag(name) => (name, "tags"),
        };
        (short, format!("refs/{folder}/{short}"))
    }
}

/// One commit summary reported by `VcsPort::refs` and `GitEngine::log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcsCommit {
    pub commit: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
}

/// Repository branches, tags, and recent commits for a working folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcsRefs {
    pub root: String,
    pub prefix: String,
    pub head: Option<String>,
    pub head_commit: String,
    pub branches: Vec<VcsRef>,
    pub tags: Vec<VcsRef>,
    pub commits: Vec<VcsCommit>,
}

/// File text read from a Git commit by `VcsPort::show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcsFile {
    pub commit: String,
    pub path: String,
    pub text: String,
}

/// Read-only VCS interface consumed by plugins (`vcs.refs`, `vcs.show`) and row marks.
pub trait VcsPort: Send + Sync {
    fn refs(&self, at: &str, commits: usize) -> Result<VcsRefs, VcsFailure>;
    fn show(&self, file: &str, reference: &str) -> Result<VcsFile, VcsFailure>;
}

/// Branch header parsed from `git status --porcelain=v2 --branch -z`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchStatus {
    pub oid: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

/// Classification of a working-tree or index entry in porcelain v2 output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileStatusKind {
    Ordinary,
    Renamed,
    Copied,
    Unmerged,
    Untracked,
    Ignored,
}

/// One file entry from `git status --porcelain=v2 --branch -z`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatus {
    pub kind: FileStatusKind,
    pub index_status: char,
    pub worktree_status: char,
    pub path: String,
    pub orig_path: Option<String>,
    pub score: Option<u32>,
    /// Whether the index has another repository here, by its commit.
    pub is_submodule: bool,
}

/// Full working-tree status of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoStatus {
    pub branch: BranchStatus,
    pub entries: Vec<FileStatus>,
}

/// One stash entry from `git stash list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    pub index: usize,
    pub commit: String,
    pub message: String,
    pub time: i64,
}

/// One configured remote from `git remote -v`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInfo {
    pub name: String,
    pub fetch_url: String,
    pub push_url: String,
}

/// How [`crate::GitEngine::push`] treats the remote branch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PushOptions<'a> {
    pub set_upstream: bool,
    /// Pushes `--force-with-lease`. It names the remote's default branch, which is never forced.
    pub force_unless_default: Option<&'a str>,
}

/// A merge or rebase that stopped on conflicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoOperation {
    Merge,
    Rebase,
}

/// Three-way index stages for a conflicted file (`:1:` base, `:2:` ours, `:3:` theirs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexStages {
    pub base: Option<Vec<u8>>,
    pub ours: Option<Vec<u8>>,
    pub theirs: Option<Vec<u8>>,
}

/// Discovered Git repository root (including nested repositories and submodules).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoLocation {
    pub root: PathBuf,
    pub is_submodule: bool,
}
