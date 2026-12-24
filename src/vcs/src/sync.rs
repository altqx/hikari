use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, thread};

use crate::address::without_credentials;
use crate::engine::{GitEngine, TimeLimit, check_output, split_lines, svec, validate_ref_syntax};
use crate::error::{VcsFailure, VcsProblem};
use crate::guards::RunningWrite;
use crate::progress::without_progress;
use crate::runner::GitCommandOutput;
use crate::types::PushTarget;

const FIRST_REMOTE: &str = "origin";
/// What Git names as the remote of a branch that follows a local one.
const THIS_REPOSITORY: &str = ".";
/// File times can lag this far behind the system clock.
const FILE_CLOCK_STEP: Duration = Duration::from_millis(20);

impl GitEngine {
    /// Fetches from the current branch's remote, or the default one.
    pub fn fetch(&self, repo: &Path) -> Result<(), VcsFailure> {
        let args = svec(&["fetch", "--progress"]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Network)?;
        check_output(&out, repo)
    }

    /// Fetches without asking the user anything: a remote that needs a sign-in fails, unless the
    /// askpass helper's own bridge answers it.
    pub fn fetch_in_background(&self, repo: &Path) -> Result<(), VcsFailure> {
        if self.has_askpass() {
            self.without_helper_windows().fetch(repo)
        } else {
            self.without_prompts().fetch(repo)
        }
    }

    /// Pulls the current branch's upstream. Without `rebase` it follows the user's Git settings,
    /// and merges when they don't say how to join diverged branches.
    pub fn pull(&self, repo: &Path, rebase: bool) -> Result<(), VcsFailure> {
        self.pull_with(repo, rebase, &[])
    }

    /// Pulls what a push to `from` would replace, whatever the branch's upstream is.
    pub fn pull_from(&self, repo: &Path, from: &PushTarget) -> Result<(), VcsFailure> {
        for name in [&from.remote, &from.branch] {
            validate_ref_syntax(name)?;
        }
        let branch = format!("refs/heads/{}", from.branch);
        self.pull_with(repo, false, &["--", &from.remote, &branch])
    }

    fn pull_with(&self, repo: &Path, rebase: bool, from: &[&str]) -> Result<(), VcsFailure> {
        if !from.is_empty() || self.pull_may_commit(repo)? {
            self.check_committer(repo)?;
        }
        let mut args = svec(&["pull", "--progress", "--no-edit"]);
        if rebase {
            args.push("--rebase".to_owned());
        } else if !self.pull_strategy_is_set(repo)? {
            args.push("--no-rebase".to_owned());
        }
        args.extend(svec(from));
        self.write_that_merges(repo, &args, TimeLimit::Network)
    }

    /// Where a push of `branch` goes, as the user's Git settings say. It never picks a remote
    /// branch of another name on its own. `None` when the remote has to be chosen first.
    pub fn push_target(&self, repo: &Path, branch: &str) -> Result<Option<PushTarget>, VcsFailure> {
        validate_ref_syntax(branch)?;
        let format = "--format=%(push:remotename)%00%(push)%00%(upstream:remotename)";
        let args = svec(&["for-each-ref", format, &format!("refs/heads/{branch}")]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        check_output(&out, repo)?;
        let line = String::from_utf8_lossy(&out.stdout);
        let mut fields = line.trim_end().split('\0');
        let mut next = || fields.next().unwrap_or("").to_owned();
        let (mut configured, tracking, mut upstream_remote) = (next(), next(), next());
        let follows_local_branch = upstream_remote == THIS_REPOSITORY;
        for remote in [&mut configured, &mut upstream_remote] {
            if remote == THIS_REPOSITORY {
                remote.clear();
            }
        }
        let keeps_upstream = follows_local_branch && !configured.is_empty();
        let remote = if configured.is_empty() {
            self.only_or_first_remote(repo)?
        } else {
            Some(configured)
        };
        Ok(remote.map(|remote| {
            let set_in_git = tracking
                .strip_prefix(&format!("refs/remotes/{remote}/"))
                .filter(|_| !upstream_remote.is_empty());
            PushTarget {
                branch: set_in_git.unwrap_or(branch).to_owned(),
                sets_upstream: (upstream_remote.is_empty() && !keeps_upstream)
                    || (upstream_remote == remote && set_in_git.is_none()),
                remote,
            }
        }))
    }

    pub(crate) fn push_addresses(&self, repo: &Path, remote: &str) -> Option<String> {
        let args = svec(&["remote", "get-url", "--push", "--all", "--", remote]);
        let out = self.run_untrusted(repo, &args, 64 << 10, b"").ok()?;
        check_output(&out, repo).ok()?;
        let found = String::from_utf8_lossy(&out.stdout);
        Some(without_credentials(found.trim_end()))
    }

    fn only_or_first_remote(&self, repo: &Path) -> Result<Option<String>, VcsFailure> {
        let mut names = self.remotes(repo)?.into_iter().map(|remote| remote.name);
        Ok(match (names.next(), names.next()) {
            (Some(only), None) => Some(only),
            (Some(first), Some(second)) => [first, second]
                .into_iter()
                .chain(names)
                .find(|name| name == FIRST_REMOTE),
            _ => None,
        })
    }

    /// Pushes the local `branch`. [`VcsProblem::PushRejected`] says the remote has other commits.
    pub fn push(&self, repo: &Path, branch: &str, to: &PushTarget) -> Result<(), VcsFailure> {
        self.push_with(repo, branch, to, &[])
    }

    /// Replaces the remote branch, unless it has commits this branch never held. The remote's
    /// default branch is never replaced, and neither is any branch when it names no default.
    pub fn force_push(&self, repo: &Path, branch: &str, to: &PushTarget) -> Result<(), VcsFailure> {
        if self
            .default_branch(repo, &to.remote)?
            .is_none_or(|default| default == to.branch)
        {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                format!(
                    "Force pushing to \"{}\" on {} is refused.",
                    to.branch, to.remote
                ),
            ));
        }
        self.push_with(
            repo,
            branch,
            to,
            &["--force-with-lease", "--force-if-includes"],
        )
    }

    fn push_with(
        &self,
        repo: &Path,
        branch: &str,
        to: &PushTarget,
        options: &[&str],
    ) -> Result<(), VcsFailure> {
        for name in [branch, &to.remote, &to.branch] {
            validate_ref_syntax(name)?;
        }
        let mut args = svec(&["push", "--progress", "--porcelain"]);
        args.extend(svec(options));
        if to.sets_upstream {
            args.push("--set-upstream".to_owned());
        }
        args.push(to.remote.clone());
        args.push(format!("refs/heads/{branch}:refs/heads/{}", to.branch));
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Network)?;
        refusal(&out).map_or_else(|| check_output(&out, repo), Err)
    }

    /// The branch `remote` itself calls its default, asked over the network.
    pub fn default_branch(&self, repo: &Path, remote: &str) -> Result<Option<String>, VcsFailure> {
        validate_ref_syntax(remote)?;
        let args = svec(&["ls-remote", "--symref", remote, "HEAD"]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Network)?;
        check_output(&out, repo)?;
        Ok(split_lines(&out.stdout).into_iter().find_map(|line| {
            let line = std::str::from_utf8(line).ok()?;
            let (target, name) = line.strip_prefix("ref: ")?.split_once('\t')?;
            let branch = target.strip_prefix("refs/heads/")?;
            (name == "HEAD").then(|| branch.to_owned())
        }))
    }

    /// Clones `address` into the new folder `dest`, which goes away again when that fails.
    /// A user name or password in `address` is left out, so Git asks for them.
    pub fn clone_repo(&self, address: &str, dest: &Path) -> Result<(), VcsFailure> {
        self.begin_clone(dest)?.clone_into(address, dest)
    }

    /// Makes the folder for [`Self::clone_into`]. The engine for it reads no settings of a
    /// repository around `dest`, which nobody may have trusted.
    pub fn begin_clone(&self, dest: &Path) -> Result<Self, VcsFailure> {
        fs::create_dir(dest).map_err(|e| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!("{} can't be created: {e}", dest.display()),
            )
        })?;
        Ok(self.before_clone_into(dest))
    }

    /// Clones into the empty folder that [`Self::begin_clone`] made.
    pub fn clone_into(&self, address: &str, dest: &Path) -> Result<(), VcsFailure> {
        let _until_removed = RunningWrite::begin(dest);
        let address = without_credentials(address);
        let args = svec(&["clone", "--progress", "--", &address, "."]);
        let result = self
            .run_trusted(dest, &args, b"", TimeLimit::Network)
            .and_then(|out| check_output(&out, dest));
        if result.is_err() {
            let _ = fs::remove_dir_all(dest);
        } else {
            self.settle_index(dest);
        }
        result
    }

    /// Git reads a file from the index's own second again to see whether it changed. Only a trusted
    /// folder runs the filters for that, so an LFS file would show as changed in any other.
    fn settle_index(&self, clone: &Path) {
        let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH);
        let in_second = since_1970.map_or(0, |time| time.subsec_nanos());
        let next_second = Duration::from_secs(1) - Duration::from_nanos(in_second.into());
        thread::sleep(next_second + FILE_CLOCK_STEP);
        let args = svec(&["update-index", "-q", "--refresh"]);
        let _ = self.run_trusted(clone, &args, b"", TimeLimit::Write);
    }
}

fn refusal(out: &GitCommandOutput) -> Option<VcsFailure> {
    let answer = String::from_utf8_lossy(&out.stdout);
    let reason = answer
        .lines()
        .find(|line| line.starts_with('!'))?
        .rsplit('\t')
        .next()?;
    if reason.starts_with("[rejected]") {
        return Some(VcsFailure::new(
            VcsProblem::PushRejected,
            format!("The remote branch has other commits: {reason}"),
        ));
    }
    let from_remote: Vec<String> = without_progress(&String::from_utf8_lossy(&out.stderr))
        .lines()
        .filter_map(|line| Some(line.strip_prefix("remote:")?.trim().to_owned()))
        .filter(|line| !line.is_empty())
        .collect();
    let message = if from_remote.is_empty() {
        reason.to_owned()
    } else {
        from_remote.join("\n")
    };
    Some(VcsFailure::new(
        VcsProblem::Failed,
        without_credentials(&message),
    ))
}
