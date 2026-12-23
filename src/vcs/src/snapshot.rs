use std::fs;
use std::path::Path;
use std::thread;

use crate::drivers::{DriverSetupStatus, check_driver_setup};
use crate::engine::{GitEngine, check_output, list_refs_args, split_lines, svec};
use crate::error::VcsFailure;
use crate::types::{RemoteInfo, RepoOperation, RepoStatus, StashEntry, VcsRef};

const LONGEST_HEAD_NAME_FILE: u64 = 4096;

/// A local branch and how far it is from its upstream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalBranch {
    pub name: String,
    pub commit: String,
    pub current: bool,
    pub upstream: Option<Upstream>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub name: String,
    pub distance: UpstreamDistance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamDistance {
    /// The remote branch was deleted.
    Gone,
    Commits {
        ahead: u32,
        behind: u32,
    },
}

/// A merge or rebase that waits for its conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenOperation {
    pub kind: RepoOperation,
    /// The branch that is merged in, or the one that is rebased.
    pub branch: Option<String>,
}

/// Everything the Source control side bar shows for one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSnapshot {
    pub status: RepoStatus,
    pub branches: Vec<LocalBranch>,
    pub remote_branches: Vec<VcsRef>,
    pub tags: Vec<VcsRef>,
    pub stashes: Vec<StashEntry>,
    pub remotes: Vec<RemoteInfo>,
    pub operation: Option<OpenOperation>,
    pub drivers: DriverSetupStatus,
    /// Whether this Git can put only the staged changes away.
    pub can_stash_staged: bool,
}

impl GitEngine {
    /// Reads [`RepoSnapshot`] and changes nothing, so it also works in an untrusted folder.
    pub fn snapshot(&self, repo: &Path) -> Result<RepoSnapshot, VcsFailure> {
        thread::scope(|scope| {
            let status = scope.spawn(|| self.status(repo));
            let branches = scope.spawn(|| self.local_branches(repo));
            let remote_branches = scope.spawn(|| self.other_refs(repo, "refs/remotes"));
            let tags = scope.spawn(|| self.other_refs(repo, "refs/tags"));
            let stashes = scope.spawn(|| self.stashes(repo));
            let remotes = scope.spawn(|| self.remotes(repo));
            let drivers = scope.spawn(|| check_driver_setup(self, repo));
            let kind = self.open_operation(repo);

            let status = joined(status)?;
            let branches = joined(branches)?;
            let remote_branches = joined(remote_branches)?;
            let operation = match kind? {
                None => None,
                Some(kind) => Some(OpenOperation {
                    kind,
                    branch: match kind {
                        RepoOperation::Merge => {
                            self.merged_branch(repo, &branches, &remote_branches)?
                        }
                        RepoOperation::Rebase => self.rebased_branch(repo)?,
                    },
                }),
            };
            Ok(RepoSnapshot {
                status,
                branches,
                remote_branches,
                tags: joined(tags)?,
                stashes: joined(stashes)?,
                remotes: joined(remotes)?,
                operation,
                drivers: joined(drivers)?,
                can_stash_staged: self.can_stash_staged(),
            })
        })
    }

    /// Reads [`RepoSnapshot`] again after files changed, with everything else as it was in `last`.
    pub fn snapshot_with_new_status(
        &self,
        repo: &Path,
        last: &RepoSnapshot,
    ) -> Result<RepoSnapshot, VcsFailure> {
        Ok(RepoSnapshot {
            status: self.status(repo)?,
            ..last.clone()
        })
    }

    fn local_branches(&self, repo: &Path) -> Result<Vec<LocalBranch>, VcsFailure> {
        let args = list_refs_args(
            "refs/heads",
            "--format=%(refname:lstrip=2)%00%(objectname)%00%(HEAD)%00%(upstream:short)%00%(upstream:track,nobracket)",
        );
        let out = self.read_refs(repo, &args)?;
        Ok(split_lines(&out)
            .into_iter()
            .filter_map(|line| {
                let [name, commit, head, upstream, track] = fields(line)?;
                Some(LocalBranch {
                    name,
                    commit,
                    current: head == "*",
                    upstream: (!upstream.is_empty()).then(|| Upstream {
                        name: upstream,
                        distance: parse_track(&track),
                    }),
                })
            })
            .collect())
    }

    fn other_refs(&self, repo: &Path, prefix: &str) -> Result<Vec<VcsRef>, VcsFailure> {
        let format = "--format=%(refname:lstrip=2)%00%(objectname)%00%(*objectname)%00%(symref)";
        let out = self.read_refs(repo, &list_refs_args(prefix, format))?;
        Ok(split_lines(&out)
            .into_iter()
            .filter_map(|line| {
                let [name, object, peeled, points_at] = fields(line)?;
                points_at.is_empty().then_some(VcsRef {
                    name,
                    commit: if peeled.is_empty() { object } else { peeled },
                    current: false,
                })
            })
            .collect())
    }

    fn read_refs(&self, repo: &Path, args: &[String]) -> Result<Vec<u8>, VcsFailure> {
        let out = self.run_untrusted(repo, args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        Ok(out.stdout)
    }

    /// The commit that an open merge brings in.
    pub(crate) fn merge_head(&self, repo: &Path) -> Result<Option<String>, VcsFailure> {
        let args = svec(&["rev-parse", "-q", "--verify", "MERGE_HEAD"]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        let commit = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok((!commit.is_empty()).then_some(commit))
    }

    fn merged_branch(
        &self,
        repo: &Path,
        branches: &[LocalBranch],
        remote_branches: &[VcsRef],
    ) -> Result<Option<String>, VcsFailure> {
        let Some(commit) = self.merge_head(repo)? else {
            return Ok(None);
        };
        let local = branches.iter().map(|b| (&b.name, &b.commit));
        let remote = remote_branches.iter().map(|b| (&b.name, &b.commit));
        let named = local.chain(remote).find(|(_, at)| **at == commit);
        Ok(Some(named.map_or_else(
            || commit.chars().take(7).collect(),
            |(name, _)| name.clone(),
        )))
    }

    fn rebased_branch(&self, repo: &Path) -> Result<Option<String>, VcsFailure> {
        let args = svec(&[
            "rev-parse",
            "--git-path",
            "rebase-merge/head-name",
            "--git-path",
            "rebase-apply/head-name",
        ]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        Ok(split_lines(&out.stdout).into_iter().find_map(|path| {
            let path = repo.join(&*String::from_utf8_lossy(path));
            let text = read_small_text(&path, LONGEST_HEAD_NAME_FILE)?;
            Some(text.trim().strip_prefix("refs/heads/")?.to_owned())
        }))
    }
}

fn joined<T>(read: thread::ScopedJoinHandle<'_, Result<T, VcsFailure>>) -> Result<T, VcsFailure> {
    read.join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The text of a file that a repository brought along. Links and devices aren't read, because
/// they can go on without an end.
pub(crate) fn read_small_text(path: &Path, longest: u64) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    let is_readable = meta.is_file() && meta.len() <= longest;
    is_readable.then(|| fs::read_to_string(path).ok())?
}

fn fields<const N: usize>(line: &[u8]) -> Option<[String; N]> {
    let texts: Vec<String> = line
        .split(|&b| b == 0)
        .map(|field| String::from_utf8_lossy(field).into_owned())
        .collect();
    texts.try_into().ok()
}

fn parse_track(track: &str) -> UpstreamDistance {
    if track == "gone" {
        return UpstreamDistance::Gone;
    }
    let count = |word| {
        track
            .split(", ")
            .find_map(|part| part.strip_prefix(word)?.trim().parse().ok())
            .unwrap_or(0)
    };
    UpstreamDistance::Commits {
        ahead: count("ahead"),
        behind: count("behind"),
    }
}
