use crate::drivers::DriverSetupStatus;
use crate::guards::is_video_or_audio;
use crate::snapshot::{LocalBranch, OpenOperation, RepoSnapshot};
use crate::types::{FileStatus, FileStatusKind, RepoOperation, RepoStatus, StashEntry, TrustMode};

/// What happened to a file, as its row in the Source control side bar shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileState {
    Modified,
    Added,
    New,
    Deleted,
    Renamed,
    Conflict,
}

impl FileState {
    pub fn letter(self) -> char {
        match self {
            Self::Modified => 'M',
            Self::Added => 'A',
            Self::New => 'U',
            Self::Deleted => 'D',
            Self::Renamed => 'R',
            Self::Conflict => 'C',
        }
    }

    fn from_status(status: char) -> Option<Self> {
        match status {
            'M' | 'T' => Some(Self::Modified),
            'A' | 'C' => Some(Self::Added),
            'D' => Some(Self::Deleted),
            'R' => Some(Self::Renamed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub change: FileState,
    /// Stage all and Commit all leave the file out.
    pub is_media: bool,
    pub is_submodule: bool,
}

/// The changed files in the side bar's groups. A file staged in part is in two of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeGroups {
    pub conflicts: Vec<ChangedFile>,
    pub staged: Vec<ChangedFile>,
    pub changes: Vec<ChangedFile>,
    pub changed_files: usize,
}

impl ChangeGroups {
    pub fn new(status: &RepoStatus) -> Self {
        let mut groups = Self::default();
        for entry in &status.entries {
            groups.add(entry);
        }
        groups
    }

    fn add(&mut self, entry: &FileStatus) {
        let file = |change| ChangedFile {
            path: entry.path.clone(),
            change,
            is_media: is_video_or_audio(&entry.path),
            is_submodule: entry.is_submodule,
        };
        match entry.kind {
            FileStatusKind::Ignored => return,
            FileStatusKind::Unmerged => self.conflicts.push(file(FileState::Conflict)),
            FileStatusKind::Untracked => self.changes.push(file(FileState::New)),
            _ => {
                let staged = FileState::from_status(entry.index_status);
                let unstaged = FileState::from_status(entry.worktree_status);
                self.staged.extend(staged.map(file));
                self.changes.extend(unstaged.map(file));
            }
        }
        self.changed_files += 1;
    }

    fn stage_all_has_files(&self) -> bool {
        self.changes.iter().any(|file| !file.is_media)
    }
}

/// The bar above the commit box. At most one shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideBarNotice {
    Untrusted,
    Operation {
        open: OpenOperation,
        conflicts: usize,
    },
    /// `.gitattributes` names HikariSub's drivers, and this clone doesn't define them.
    DriversMissing,
}

/// What `git status` calls the branch of a detached HEAD.
const DETACHED: &str = "(detached)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitAction {
    Commit,
    /// Stages what Stage all would, then commits.
    CommitAll,
    ContinueRebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitBlocked {
    Untrusted,
    Conflicts,
    NothingToCommit,
    /// Stage all leaves video and audio out, and nothing else changed.
    OnlyMedia,
    NoMessage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitButton {
    pub action: CommitAction,
    pub blocked: Option<CommitBlocked>,
}

/// What the Source control side bar shows for one repository.
#[derive(Debug, Clone, Copy)]
pub struct SideBar<'a> {
    pub snapshot: &'a RepoSnapshot,
    pub groups: &'a ChangeGroups,
    pub trust: TrustMode,
}

impl SideBar<'_> {
    pub fn notice(&self) -> Option<SideBarNotice> {
        if self.trust == TrustMode::Untrusted {
            return Some(SideBarNotice::Untrusted);
        }
        if let Some(open) = self.snapshot.operation.clone() {
            let conflicts = self.groups.conflicts.len();
            return Some(SideBarNotice::Operation { open, conflicts });
        }
        let drivers = &self.snapshot.drivers;
        let is_missing = matches!(drivers, DriverSetupStatus::NeedsLocalConfig { .. });
        is_missing.then_some(SideBarNotice::DriversMissing)
    }

    pub fn can_set_up_drivers(&self) -> bool {
        self.can_write()
            && self.snapshot.operation.is_none()
            && self.snapshot.drivers != DriverSetupStatus::Configured
    }

    pub fn commit_button(&self, message: &str) -> CommitButton {
        let operation = self.snapshot.operation.as_ref().map(|open| open.kind);
        let action = match operation {
            Some(RepoOperation::Rebase) => CommitAction::ContinueRebase,
            None if self.groups.staged.is_empty() && !self.groups.changes.is_empty() => {
                CommitAction::CommitAll
            }
            _ => CommitAction::Commit,
        };
        let blocked = if self.trust == TrustMode::Untrusted {
            Some(CommitBlocked::Untrusted)
        } else if !self.groups.conflicts.is_empty() {
            Some(CommitBlocked::Conflicts)
        } else if operation.is_some() {
            None
        } else if self.groups.staged.is_empty() && self.groups.changes.is_empty() {
            Some(CommitBlocked::NothingToCommit)
        } else if action == CommitAction::CommitAll && !self.groups.stage_all_has_files() {
            Some(CommitBlocked::OnlyMedia)
        } else if message.trim().is_empty() {
            Some(CommitBlocked::NoMessage)
        } else {
            None
        };
        CommitButton { action, blocked }
    }

    /// Whether Stash changes has something to put away. Git leaves new files out of a stash.
    pub fn can_stash(&self) -> bool {
        self.can_write()
            && self.groups.conflicts.is_empty()
            && (!self.groups.staged.is_empty()
                || self
                    .groups
                    .changes
                    .iter()
                    .any(|file| file.change != FileState::New))
    }

    pub fn can_stash_staged(&self) -> bool {
        self.snapshot.can_stash_staged
            && self.can_write()
            && self.groups.conflicts.is_empty()
            && !self.groups.staged.is_empty()
    }

    /// Whether single files can be committed without what else is staged.
    pub fn can_commit_files(&self) -> bool {
        self.can_write() && self.snapshot.operation.is_none() && self.groups.conflicts.is_empty()
    }

    pub fn latest_stash(&self) -> Option<&StashEntry> {
        self.snapshot.stashes.first().filter(|_| self.can_write())
    }

    /// An empty `message` keeps the last commit's, so then something has to be staged.
    pub fn can_amend(&self, message: &str) -> bool {
        self.can_change_last_commit()
            && (!self.groups.staged.is_empty() || !message.trim().is_empty())
    }

    pub fn can_change_last_commit(&self) -> bool {
        self.can_write()
            && self.snapshot.operation.is_none()
            && self.snapshot.status.branch.oid.is_some()
    }

    /// The upstream that has the last commit already, so that changing it needs a force push.
    pub fn last_commit_is_on(&self) -> Option<&str> {
        let branch = &self.snapshot.status.branch;
        branch.upstream.as_deref().filter(|_| branch.ahead == 0)
    }

    /// The checked-out branch, unless HEAD is detached or has no commit to push.
    pub fn pushed_branch(&self) -> Option<&str> {
        let branch = &self.snapshot.status.branch;
        let name = branch.head.as_deref().filter(|name| *name != DETACHED)?;
        let can_push = self.can_write()
            && branch.oid.is_some()
            && self.snapshot.operation.is_none()
            && !self.snapshot.remotes.is_empty();
        can_push.then_some(name)
    }

    /// Whether a push makes the branch on the remote.
    pub fn publishes_branch(&self) -> bool {
        self.pushed_branch().is_some() && self.snapshot.status.branch.upstream.is_none()
    }

    pub fn can_pull(&self) -> bool {
        self.can_write()
            && self.snapshot.operation.is_none()
            && self.snapshot.status.branch.upstream.is_some()
    }

    pub fn can_fetch(&self) -> bool {
        self.can_write() && !self.snapshot.remotes.is_empty()
    }

    pub fn can_write(&self) -> bool {
        self.trust == TrustMode::Trusted
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchNameProblem {
    Empty,
    /// Git doesn't take the name.
    NotAllowed,
    Taken,
}

/// Why `name` can't name a new local branch, by the rules of `git check-ref-format --branch`.
pub fn branch_name_problem(name: &str, branches: &[LocalBranch]) -> Option<BranchNameProblem> {
    if name.is_empty() {
        return Some(BranchNameProblem::Empty);
    }
    let has_bad_character =
        name.contains(|c: char| c.is_ascii_control() || " ~^:?*[\\".contains(c));
    let has_bad_part = name
        .split('/')
        .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"));
    let is_special = matches!(name, "@" | "HEAD") || name.starts_with('-') || name.ends_with('.');
    if has_bad_character || has_bad_part || is_special || name.contains("..") || name.contains("@{")
    {
        return Some(BranchNameProblem::NotAllowed);
    }
    let is_taken = branches.iter().any(|branch| branch.name == name);
    is_taken.then_some(BranchNameProblem::Taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::porcelain::parse_porcelain_v2_z;

    fn snapshot(entries: &[&str]) -> RepoSnapshot {
        let hash = "1".repeat(40);
        let mut text = format!("# branch.oid {hash}\0# branch.head main\0");
        for entry in entries {
            let (state, path) = entry.split_at(2);
            let path = path.trim();
            text += &match state {
                "??" => format!("? {path}\0"),
                "UU" => {
                    format!("u UU N... 100644 100644 100644 100644 {hash} {hash} {hash} {path}\0")
                }
                _ => format!("1 {state} N... 100644 100644 100644 {hash} {hash} {path}\0"),
            };
        }
        RepoSnapshot {
            status: parse_porcelain_v2_z(text.as_bytes()),
            branches: Vec::new(),
            remote_branches: Vec::new(),
            tags: Vec::new(),
            stashes: Vec::new(),
            remotes: Vec::new(),
            operation: None,
            drivers: DriverSetupStatus::NotConfigured,
            can_stash_staged: true,
        }
    }

    fn commit(
        entries: &[&str],
        operation: Option<RepoOperation>,
        message: &str,
    ) -> (CommitAction, Option<CommitBlocked>) {
        let mut snapshot = snapshot(entries);
        snapshot.operation = operation.map(|kind| OpenOperation { kind, branch: None });
        let groups = ChangeGroups::new(&snapshot.status);
        let bar = SideBar {
            snapshot: &snapshot,
            groups: &groups,
            trust: TrustMode::Trusted,
        };
        let button = bar.commit_button(message);
        (button.action, button.blocked)
    }

    #[test]
    fn the_commit_button_does_what_the_changes_allow() {
        use CommitAction::{Commit, CommitAll, ContinueRebase};
        use CommitBlocked::{Conflicts, NoMessage, NothingToCommit, OnlyMedia};
        let merge = Some(RepoOperation::Merge);
        let rebase = Some(RepoOperation::Rebase);

        assert_eq!(commit(&[], None, "x"), (Commit, Some(NothingToCommit)));
        assert_eq!(commit(&["M. a.ass"], None, " "), (Commit, Some(NoMessage)));
        assert_eq!(commit(&["M. a.ass", "?? b.ass"], None, "x"), (Commit, None));
        assert_eq!(commit(&[".M a.ass"], None, "x"), (CommitAll, None));
        assert_eq!(
            commit(&["?? ep.mkv"], None, "x"),
            (CommitAll, Some(OnlyMedia))
        );
        assert_eq!(commit(&["UU a.ass"], merge, "x"), (Commit, Some(Conflicts)));
        assert_eq!(commit(&["M. a.ass"], merge, ""), (Commit, None));
        assert_eq!(commit(&[], merge, ""), (Commit, None));
        assert_eq!(commit(&["M. a.ass"], rebase, ""), (ContinueRebase, None));
    }

    #[test]
    fn a_file_staged_in_part_is_in_both_groups_and_counts_once() {
        let seen = snapshot(&["MM a.ass", "AD b.ass", "?? c.mkv", "UU d.ass"]);
        let groups = ChangeGroups::new(&seen.status);
        let rows = |files: &[ChangedFile]| -> Vec<String> {
            files
                .iter()
                .map(|file| format!("{} {}", file.change.letter(), file.path))
                .collect()
        };
        assert_eq!(rows(&groups.staged), ["M a.ass", "A b.ass"]);
        assert_eq!(rows(&groups.changes), ["M a.ass", "D b.ass", "U c.mkv"]);
        assert_eq!(rows(&groups.conflicts), ["C d.ass"]);
        assert_eq!(groups.changed_files, 4);
    }
}
