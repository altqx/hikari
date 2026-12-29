use std::path::Path;

use crate::engine::{GitEngine, TimeLimit, check_output, svec, validate_ref_syntax};
use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::HostKind;

/// A pull request as the repository's own Git reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestedBranch {
    /// The remote that is the pull request's site.
    pub remote: String,
    pub site: HostKind,
    pub number: u64,
    pub head_branch: String,
    /// The remote has the branch: it isn't in a fork, and nobody deleted it.
    pub is_on_remote: bool,
    pub head_commit: String,
    pub base_branch: String,
    pub base_commit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestedFileKind {
    Added,
    Changed,
    Renamed,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestedFile {
    pub path: String,
    /// Its name in the base branch, when that is another one.
    pub old_path: Option<String>,
    pub kind: RequestedFileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestedChanges {
    /// Where the branch left the base branch.
    pub since: String,
    pub files: Vec<RequestedFile>,
}

impl RequestedBranch {
    fn head_ref(&self) -> String {
        match self.site {
            HostKind::GitHub | HostKind::Forgejo => format!("refs/pull/{}/head", self.number),
            HostKind::GitLab => format!("refs/merge-requests/{}/head", self.number),
        }
    }

    fn check(&self) -> Result<(), VcsFailure> {
        let names = [&self.remote, &self.head_branch, &self.base_branch];
        let commits = [&self.head_commit, &self.base_commit];
        for name in names.into_iter().chain(commits) {
            validate_ref_syntax(name)?;
        }
        Ok(())
    }
}

impl GitEngine {
    /// Whether the repository has both ends of the pull request already.
    pub fn has_pull_request(
        &self,
        repo: &Path,
        request: &RequestedBranch,
    ) -> Result<bool, VcsFailure> {
        request.check()?;
        Ok(self.has_commit(repo, &request.head_commit)?
            && self.has_commit(repo, &request.base_commit)?)
    }

    /// Fetches what [`GitEngine::has_pull_request`] misses. It makes no branch and no other ref.
    pub fn fetch_pull_request(
        &self,
        repo: &Path,
        request: &RequestedBranch,
    ) -> Result<(), VcsFailure> {
        request.check()?;
        let mut refs = Vec::new();
        if !self.has_commit(repo, &request.head_commit)? {
            refs.push(request.head_ref());
        }
        if !self.has_commit(repo, &request.base_commit)? {
            refs.push(format!("refs/heads/{}", request.base_branch));
        }
        self.fetch_refs(repo, &request.remote, &refs)
    }

    fn fetch_refs(&self, repo: &Path, remote: &str, refs: &[String]) -> Result<(), VcsFailure> {
        if refs.is_empty() {
            return Ok(());
        }
        let mut args = svec(&[
            "fetch",
            "--progress",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            remote,
        ]);
        args.extend_from_slice(refs);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Network)?;
        check_output(&out, repo)
    }

    fn has_commit(&self, repo: &Path, commit: &str) -> Result<bool, VcsFailure> {
        let args = svec(&["cat-file", "-e", &format!("{commit}^{{commit}}")]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        Ok(out.started && out.exit_code == 0)
    }

    /// The files the pull request changes since its branch left the base branch.
    pub fn requested_changes(
        &self,
        repo: &Path,
        request: &RequestedBranch,
    ) -> Result<RequestedChanges, VcsFailure> {
        request.check()?;
        let args = svec(&["merge-base", &request.base_commit, &request.head_commit]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        let since = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if since.is_empty() {
            check_output(&out, repo)?;
            return Err(VcsFailure::new(
                VcsProblem::NoFile,
                "The two branches have no commit in common here.",
            ));
        }
        let files = self.files_between(repo, &since, &request.head_commit)?;
        Ok(RequestedChanges { since, files })
    }

    pub(crate) fn files_between(
        &self,
        repo: &Path,
        base: &str,
        head: &str,
    ) -> Result<Vec<RequestedFile>, VcsFailure> {
        for commit in [base, head] {
            validate_ref_syntax(commit)?;
        }
        self.files_of_diff(repo, &[base, head])
    }

    pub(crate) fn files_in_commit(
        &self,
        repo: &Path,
        commit: &str,
    ) -> Result<Vec<RequestedFile>, VcsFailure> {
        validate_ref_syntax(commit)?;
        match self.commit_named(repo, &format!("{commit}^1"))? {
            Some(parent) => self.files_of_diff(repo, &[&parent, commit]),
            None => self.files_of_diff(repo, &["--root", "--no-commit-id", commit]),
        }
    }

    pub(crate) fn commit_named(
        &self,
        repo: &Path,
        name: &str,
    ) -> Result<Option<String>, VcsFailure> {
        let args = svec(&["rev-parse", "--verify", "--quiet", name]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        let commit = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok((!commit.is_empty()).then_some(commit))
    }

    /// The files of a stash, each with the commit that holds it: Git keeps new files in one of
    /// their own.
    pub fn files_in_stash(
        &self,
        repo: &Path,
        stash: &str,
    ) -> Result<Vec<(String, RequestedFile)>, VcsFailure> {
        let of = |commit: &str, files: Vec<RequestedFile>| {
            let commit = commit.to_owned();
            files.into_iter().map(move |file| (commit.clone(), file))
        };
        let mut files: Vec<_> = of(stash, self.files_in_commit(repo, stash)?).collect();
        if let Some(new_files) = self.commit_named(repo, &format!("{stash}^3"))? {
            files.extend(of(&new_files, self.files_in_commit(repo, &new_files)?));
        }
        Ok(files)
    }

    fn files_of_diff(
        &self,
        repo: &Path,
        compared: &[&str],
    ) -> Result<Vec<RequestedFile>, VcsFailure> {
        let mut args = svec(&["diff-tree", "-r", "-z", "-M", "--name-status"]);
        args.extend(svec(compared));
        args.push("--".to_owned());
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        Ok(requested_files(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Switches to the pull request's branch. One that isn't on the remote gets a local
    /// branch that pulls from the pull request. An existing branch is only ever moved forward.
    pub fn check_out_pull_request(
        &self,
        repo: &Path,
        request: &RequestedBranch,
    ) -> Result<(), VcsFailure> {
        request.check()?;
        let remote = &request.remote;
        let merge = if request.is_on_remote {
            format!("refs/heads/{}", request.head_branch)
        } else {
            request.head_ref()
        };
        self.fetch_refs(repo, remote, std::slice::from_ref(&merge))?;
        let follows = |name: &str| {
            let key = |end: &str| format!("branch.{name}.{end}");
            Ok::<_, VcsFailure>(
                self.config_get_local(repo, &key("remote"))?.as_ref() == Some(remote)
                    && self.config_get_local(repo, &key("merge"))?.as_ref() == Some(&merge),
            )
        };
        let own_name = format!("pull-request-{}", request.number);
        for name in [&request.head_branch, &own_name] {
            if !self.has_branch(repo, name)? {
                let args = svec(&[
                    "switch",
                    "-q",
                    "--no-track",
                    "-c",
                    name,
                    &request.head_commit,
                ]);
                self.write(repo, &args)?;
                self.config_set_local(repo, &format!("branch.{name}.remote"), remote)?;
                return self.config_set_local(repo, &format!("branch.{name}.merge"), &merge);
            }
            if follows(name)? {
                self.switch_branch(repo, name)?;
                let args = svec(&["merge", "-q", "--ff-only", &request.head_commit]);
                return self.write(repo, &args);
            }
        }
        Err(VcsFailure::new(
            VcsProblem::Failed,
            format!(
                "The branches \"{}\" and \"{own_name}\" exist already.",
                request.head_branch
            ),
        ))
    }
}

fn requested_files(listed: &str) -> Vec<RequestedFile> {
    let mut fields = listed.split('\0');
    let mut files = Vec::new();
    while let (Some(status), Some(first)) = (fields.next(), fields.next()) {
        let kind = match status.as_bytes().first() {
            Some(b'A') => RequestedFileKind::Added,
            Some(b'D') => RequestedFileKind::Deleted,
            Some(b'R') => RequestedFileKind::Renamed,
            _ => RequestedFileKind::Changed,
        };
        let second = (kind == RequestedFileKind::Renamed)
            .then(|| fields.next())
            .flatten();
        files.push(RequestedFile {
            path: second.unwrap_or(first).to_owned(),
            old_path: second.map(|_| first.to_owned()),
            kind,
        });
    }
    files
}
