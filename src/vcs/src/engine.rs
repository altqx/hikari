use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::env::{
    MIN_GIT_VERSION, clean_untrusted_env, find_git_executable, guarded_untrusted_args,
    parse_git_version, trusted_env,
};
use crate::error::{VcsFailure, VcsProblem};
use crate::history::FileCommitRecord;
use crate::porcelain::{decode_text_bytes, parse_porcelain_v2_z};
use crate::runner::{GitCommandOutput, RunOptions, run_git_command};
use crate::types::{
    GitLimits, GitVersion, IndexStages, RemoteInfo, RepoLocation, RepoStatus, StashEntry,
    TrustMode, VcsCommit, VcsFile, VcsPort, VcsRef, VcsRefs,
};

const MOST_REFS: usize = 500;

/// Git CLI engine implementing read-only [`VcsPort`] (always untrusted) and full trusted local Git ops.
#[derive(Debug, Clone)]
pub struct GitEngine {
    program: Option<PathBuf>,
    bundled: Option<PathBuf>,
    limits: GitLimits,
    trust: TrustMode,
    askpass_program: Option<PathBuf>,
    askpass_env: Vec<(String, String)>,
    home_override: Option<PathBuf>,
}

impl Default for GitEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GitEngine {
    pub fn new() -> Self {
        Self {
            program: None,
            bundled: None,
            limits: GitLimits::default(),
            trust: TrustMode::Untrusted,
            askpass_program: None,
            askpass_env: Vec::new(),
            home_override: None,
        }
    }

    pub fn set_home_override(&mut self, home: Option<PathBuf>) {
        self.home_override = home;
    }

    pub fn set_git(&mut self, program: Option<PathBuf>) {
        self.program = program;
    }

    pub fn set_bundled_git(&mut self, bundled: Option<PathBuf>) {
        self.bundled = bundled;
    }

    pub fn set_limits(&mut self, limits: GitLimits) {
        self.limits = limits;
    }

    pub fn set_trust(&mut self, trust: TrustMode) {
        self.trust = trust;
    }

    pub fn set_askpass(&mut self, program: Option<PathBuf>, env: Vec<(String, String)>) {
        self.askpass_program = program;
        self.askpass_env = env;
    }

    fn resolve_program(&self) -> Result<PathBuf, VcsFailure> {
        find_git_executable(self.program.as_deref(), self.bundled.as_deref()).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::NoGit,
                "Git isn't installed or isn't on PATH. Install git (on Windows, Git for Windows).",
            )
        })
    }

    fn run_untrusted(
        &self,
        cwd: &Path,
        args: &[String],
        stdout_cap: usize,
        stdin: &[u8],
    ) -> Result<GitCommandOutput, VcsFailure> {
        let program = self.resolve_program()?;
        let guarded = guarded_untrusted_args(args);
        let mut env = clean_untrusted_env();
        if let Some(home) = &self.home_override {
            let xdg = home.join(".config");
            env.retain(|(k, _)| {
                let up = k.to_string_lossy().to_ascii_uppercase();
                up != "HOME" && up != "XDG_CONFIG_HOME" && up != "USERPROFILE"
            });
            env.push((
                std::ffi::OsString::from("HOME"),
                home.as_os_str().to_owned(),
            ));
            env.push((
                std::ffi::OsString::from("USERPROFILE"),
                home.as_os_str().to_owned(),
            ));
            env.push((
                std::ffi::OsString::from("XDG_CONFIG_HOME"),
                xdg.as_os_str().to_owned(),
            ));
        }
        Ok(run_git_command(RunOptions {
            program: &program,
            cwd,
            args: &guarded,
            env: &env,
            stdin,
            stdout_cap,
            stderr_cap: self.limits.error_bytes,
            timeout_ms: self.limits.timeout_ms,
            stall_timeout_ms: None,
            cancel: None,
        }))
    }

    fn run_trusted(
        &self,
        cwd: &Path,
        args: &[String],
        stdout_cap: usize,
        stdin: &[u8],
        stall_timeout_ms: Option<u64>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<GitCommandOutput, VcsFailure> {
        if self.trust != TrustMode::Trusted {
            return Err(VcsFailure::new(
                VcsProblem::Untrusted,
                "This folder isn't trusted. Trust the folder before running Git writes or network operations.",
            ));
        }
        let program = self.resolve_program()?;
        let mut extra_owned: Vec<(String, String)> = self.askpass_env.clone();
        if let Some(askpass) = &self.askpass_program {
            let path_str = askpass.to_string_lossy().into_owned();
            extra_owned.push(("GIT_ASKPASS".to_owned(), path_str.clone()));
            extra_owned.push(("SSH_ASKPASS".to_owned(), path_str));
            extra_owned.push(("SSH_ASKPASS_REQUIRE".to_owned(), "force".to_owned()));
        }
        let extra_refs: Vec<(&str, &str)> = extra_owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let env = trusted_env(&extra_refs);
        let mut full_args = Vec::with_capacity(args.len() + 1);
        full_args.push("--no-pager".to_owned());
        full_args.extend(args.iter().cloned());
        Ok(run_git_command(RunOptions {
            program: &program,
            cwd,
            args: &full_args,
            env: &env,
            stdin,
            stdout_cap,
            stderr_cap: self.limits.error_bytes,
            timeout_ms: self.limits.timeout_ms,
            stall_timeout_ms,
            cancel,
        }))
    }

    /// Checks that the resolved `git` executable starts and meets [`MIN_GIT_VERSION`] (`2.34.0`).
    pub fn check_version(&self) -> Result<GitVersion, VcsFailure> {
        let program = self.resolve_program()?;
        let cwd = std::env::temp_dir();
        let args = vec!["--version".to_owned()];
        let env = clean_untrusted_env();
        let out = run_git_command(RunOptions {
            program: &program,
            cwd: &cwd,
            args: &args,
            env: &env,
            stdin: b"",
            stdout_cap: 4096,
            stderr_cap: 4096,
            timeout_ms: self.limits.timeout_ms,
            stall_timeout_ms: None,
            cancel: None,
        });
        check_output(&out, &cwd)?;
        let text = String::from_utf8_lossy(&out.stdout);
        let version = parse_git_version(&text).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!("Could not parse git version from: {}", text.trim()),
            )
        })?;
        if version < MIN_GIT_VERSION {
            return Err(VcsFailure::new(
                VcsProblem::GitTooOld,
                format!(
                    "Git {version} is too old; HikariSub requires Git {MIN_GIT_VERSION} or newer."
                ),
            ));
        }
        Ok(version)
    }

    /// Reads repository working-tree and branch status via `status --porcelain=v2 --branch -z`.
    pub fn status(&self, repo: &Path) -> Result<RepoStatus, VcsFailure> {
        let args = svec(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
        ]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        Ok(parse_porcelain_v2_z(&out.stdout))
    }

    /// Lists up to `limit` recent commits reachable from `rev` (or `HEAD` when `None`).
    pub fn log(
        &self,
        repo: &Path,
        rev: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VcsCommit>, VcsFailure> {
        let target = rev.unwrap_or("HEAD");
        validate_ref_syntax(target)?;
        let args = svec(&[
            "log",
            "--no-show-signature",
            "--no-notes",
            "--no-decorate",
            "--no-color",
            "--encoding=UTF-8",
            "-n",
            &limit.to_string(),
            "--format=%H%x00%an%x00%ct%x00%s",
            target,
            "--",
        ]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        Ok(parse_commits(&out.stdout))
    }

    /// Lists commits touching `rel_path` (newest first), following renames.
    pub fn file_history_commits(
        &self,
        repo: &Path,
        rel_path: &str,
        limit: usize,
    ) -> Result<Vec<FileCommitRecord>, VcsFailure> {
        let args = svec(&[
            "log",
            "--follow",
            "--no-show-signature",
            "--no-notes",
            "--no-decorate",
            "--no-color",
            "--encoding=UTF-8",
            "--name-status",
            "-z",
            "-n",
            &limit.to_string(),
            "--format=COMMIT%x00%H%x00%an%x00%ct%x00%s",
            "--",
            rel_path,
        ]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        Ok(parse_follow_log_z(&out.stdout, rel_path))
    }

    /// Reads raw bytes of `rel_path` at `commit` under untrusted caps.
    pub fn read_blob_at_commit(
        &self,
        repo: &Path,
        commit: &str,
        rel_path: &str,
    ) -> Result<Vec<u8>, VcsFailure> {
        validate_ref_syntax(commit)?;
        let spec = format!("{commit}:{rel_path}");
        let out = self.run_untrusted(
            repo,
            &svec(&["cat-file", "blob", &spec]),
            self.limits.file_bytes,
            b"",
        )?;
        check_output(&out, repo)?;
        Ok(out.stdout)
    }

    /// Reads a local `.git/config` value, returning `Ok(None)` when unset.
    pub fn config_get_local(&self, repo: &Path, key: &str) -> Result<Option<String>, VcsFailure> {
        let out = self.run_untrusted(
            repo,
            &svec(&["config", "--local", "--get", key]),
            self.limits.list_bytes,
            b"",
        )?;
        if !out.started || out.timed_out || out.too_large {
            check_output(&out, repo)?;
        }
        if out.exit_code == 1 {
            return Ok(None);
        }
        check_output(&out, repo)?;
        Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()))
    }

    /// Writes a local `.git/config` value (requires `TrustMode::Trusted`).
    pub fn config_set_local(&self, repo: &Path, key: &str, value: &str) -> Result<(), VcsFailure> {
        let out = self.run_trusted(
            repo,
            &svec(&["config", "--local", key, value]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, repo)
    }

    /// Reads index stages 1 (base), 2 (ours), and 3 (theirs) for a conflicted path.
    pub fn index_stages(&self, repo: &Path, rel_path: &str) -> Result<IndexStages, VcsFailure> {
        let mut stages = IndexStages::default();
        for (stage, slot) in [
            (1u8, &mut stages.base),
            (2u8, &mut stages.ours),
            (3u8, &mut stages.theirs),
        ] {
            let spec = format!(":{stage}:{rel_path}");
            let out = self.run_untrusted(
                repo,
                &svec(&["cat-file", "blob", &spec]),
                self.limits.file_bytes,
                b"",
            )?;
            if out.started && !out.timed_out && !out.too_large && out.exit_code == 0 {
                *slot = Some(out.stdout);
            }
        }
        Ok(stages)
    }

    /// Lists configured remotes and their fetch/push URLs.
    pub fn remotes(&self, repo: &Path) -> Result<Vec<RemoteInfo>, VcsFailure> {
        let out =
            self.run_untrusted(repo, &svec(&["remote", "-v"]), self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        let mut list: Vec<RemoteInfo> = Vec::new();
        for line in split_lines(&out.stdout) {
            let Ok(text) = std::str::from_utf8(line) else {
                continue;
            };
            let mut parts = text.split_whitespace();
            let (Some(name), Some(url), Some(kind)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let entry = if let Some(existing) = list.iter_mut().find(|r| r.name == name) {
                existing
            } else {
                list.push(RemoteInfo {
                    name: name.to_owned(),
                    fetch_url: String::new(),
                    push_url: String::new(),
                });
                list.last_mut().unwrap()
            };
            if kind == "(fetch)" {
                entry.fetch_url = url.to_owned();
            } else if kind == "(push)" {
                entry.push_url = url.to_owned();
            }
        }
        Ok(list)
    }

    /// Lists stash entries in stack order (`stash@{0}` first).
    pub fn stashes(&self, repo: &Path) -> Result<Vec<StashEntry>, VcsFailure> {
        let args = svec(&["stash", "list", "--format=%H%x00%ct%x00%gs"]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        let mut entries = Vec::new();
        for (index, line) in split_lines(&out.stdout).into_iter().enumerate() {
            let fields: Vec<&[u8]> = line.split(|&b| b == 0).collect();
            if fields.len() < 3 {
                continue;
            }
            entries.push(StashEntry {
                index,
                commit: String::from_utf8_lossy(fields[0]).into_owned(),
                time: String::from_utf8_lossy(fields[1]).parse().unwrap_or(0),
                message: String::from_utf8_lossy(fields[2]).into_owned(),
            });
        }
        Ok(entries)
    }

    /// Initializes a new repository in `dir` with `default_branch` (requires `TrustMode::Trusted`).
    pub fn init(&self, dir: &Path, default_branch: &str) -> Result<(), VcsFailure> {
        validate_ref_syntax(default_branch)?;
        let out = self.run_trusted(
            dir,
            &svec(&["init", "-q", "-b", default_branch]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, dir)
    }

    /// Stages working-tree files via `git add -- <paths>`.
    pub fn stage_files(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = svec(&["add", "--"]);
        args.extend(paths.iter().map(|p| (*p).to_owned()));
        let out = self.run_trusted(repo, &args, self.limits.list_bytes, b"", None, None)?;
        check_output(&out, repo)
    }

    /// Stages arbitrary blob bytes into the index using `hash-object -w --stdin` + `update-index --cacheinfo`.
    pub fn stage_blob(
        &self,
        repo: &Path,
        rel_path: &str,
        mode: &str,
        bytes: &[u8],
    ) -> Result<String, VcsFailure> {
        let hashed = self.run_trusted(
            repo,
            &svec(&["hash-object", "-w", "--stdin"]),
            self.limits.list_bytes,
            bytes,
            None,
            None,
        )?;
        check_output(&hashed, repo)?;
        let oid = String::from_utf8_lossy(&hashed.stdout).trim().to_owned();
        let cacheinfo = format!("{mode},{oid},{rel_path}");
        let updated = self.run_trusted(
            repo,
            &svec(&["update-index", "--add", "--cacheinfo", &cacheinfo]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&updated, repo)?;
        Ok(oid)
    }

    /// Unstages paths from the index without modifying the working tree.
    pub fn unstage_files(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = svec(&["reset", "-q", "HEAD", "--"]);
        args.extend(paths.iter().map(|p| (*p).to_owned()));
        let out = self.run_trusted(repo, &args, self.limits.list_bytes, b"", None, None)?;
        if out.exit_code != 0
            && String::from_utf8_lossy(&out.stderr).contains("ambiguous argument 'HEAD'")
        {
            let mut rm_args = svec(&["rm", "--cached", "-q", "--"]);
            rm_args.extend(paths.iter().map(|p| (*p).to_owned()));
            let rm_out =
                self.run_trusted(repo, &rm_args, self.limits.list_bytes, b"", None, None)?;
            return check_output(&rm_out, repo);
        }
        check_output(&out, repo)
    }

    /// Discards unstaged modifications for tracked `paths`.
    pub fn discard_files(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = svec(&["checkout", "--"]);
        args.extend(paths.iter().map(|p| (*p).to_owned()));
        let out = self.run_trusted(repo, &args, self.limits.list_bytes, b"", None, None)?;
        check_output(&out, repo)
    }

    /// Creates a commit (or amends HEAD when `amend == true`) and returns the new commit OID.
    pub fn commit(&self, repo: &Path, message: &str, amend: bool) -> Result<String, VcsFailure> {
        let mut args = svec(&["commit", "-q"]);
        if amend {
            args.push("--amend".to_owned());
        }
        args.push("-F".to_owned());
        args.push("-".to_owned());
        let out = self.run_trusted(
            repo,
            &args,
            self.limits.list_bytes,
            message.as_bytes(),
            None,
            None,
        )?;
        check_output(&out, repo)?;
        let rev = self.run_untrusted(
            repo,
            &svec(&["rev-parse", "HEAD"]),
            self.limits.list_bytes,
            b"",
        )?;
        check_output(&rev, repo)?;
        Ok(String::from_utf8_lossy(&rev.stdout).trim().to_owned())
    }

    /// Soft-resets `HEAD` to `HEAD~1`, leaving the last commit's changes staged.
    pub fn undo_last_commit(&self, repo: &Path) -> Result<(), VcsFailure> {
        let out = self.run_trusted(
            repo,
            &svec(&["reset", "--soft", "HEAD~1"]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, repo)
    }

    /// Creates a local branch at `start_point` (or `HEAD`).
    pub fn create_branch(
        &self,
        repo: &Path,
        name: &str,
        start_point: Option<&str>,
    ) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        let mut args = svec(&["branch", "--", name]);
        if let Some(sp) = start_point {
            validate_ref_syntax(sp)?;
            args.push(sp.to_owned());
        }
        let out = self.run_trusted(repo, &args, self.limits.list_bytes, b"", None, None)?;
        check_output(&out, repo)
    }

    /// Switches `HEAD` to an existing branch.
    pub fn switch_branch(&self, repo: &Path, name: &str) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        let out = self.run_trusted(
            repo,
            &svec(&["switch", "-q", name]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, repo)
    }

    /// Deletes a local branch.
    pub fn delete_branch(&self, repo: &Path, name: &str, force: bool) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        let flag = if force { "-D" } else { "-d" };
        let out = self.run_trusted(
            repo,
            &svec(&["branch", flag, "--", name]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, repo)
    }

    /// Pushes working-tree (or staged-only) changes onto the stash stack.
    pub fn stash_push(
        &self,
        repo: &Path,
        message: Option<&str>,
        staged_only: bool,
    ) -> Result<(), VcsFailure> {
        let mut args = svec(&["stash", "push"]);
        if staged_only {
            args.push("--staged".to_owned());
        }
        if let Some(msg) = message {
            args.push("-m".to_owned());
            args.push(msg.to_owned());
        }
        let out = self.run_trusted(repo, &args, self.limits.list_bytes, b"", None, None)?;
        check_output(&out, repo)
    }

    /// Applies (or pops) `stash@{index}`.
    pub fn stash_apply(&self, repo: &Path, index: usize, pop: bool) -> Result<(), VcsFailure> {
        let sub = if pop { "pop" } else { "apply" };
        let target = format!("stash@{{{index}}}");
        let out = self.run_trusted(
            repo,
            &svec(&["stash", sub, &target]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, repo)
    }

    /// Drops `stash@{index}`.
    pub fn stash_drop(&self, repo: &Path, index: usize) -> Result<(), VcsFailure> {
        let target = format!("stash@{{{index}}}");
        let out = self.run_trusted(
            repo,
            &svec(&["stash", "drop", &target]),
            self.limits.list_bytes,
            b"",
            None,
            None,
        )?;
        check_output(&out, repo)
    }

    /// Fetches from `remote` (or default) under `network_stall_ms` timeout.
    pub fn fetch(
        &self,
        repo: &Path,
        remote: Option<&str>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<(), VcsFailure> {
        let mut args = svec(&["fetch", "--progress"]);
        if let Some(r) = remote {
            validate_ref_syntax(r)?;
            args.push(r.to_owned());
        }
        let out = self.run_trusted(
            repo,
            &args,
            self.limits.list_bytes,
            b"",
            Some(self.limits.network_stall_ms),
            cancel,
        )?;
        check_output(&out, repo)
    }

    /// Pulls from `remote` under `network_stall_ms` timeout.
    pub fn pull(
        &self,
        repo: &Path,
        remote: Option<&str>,
        rebase: bool,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<(), VcsFailure> {
        let mut args = svec(&["pull", "--progress"]);
        if rebase {
            args.push("--rebase".to_owned());
        }
        if let Some(r) = remote {
            validate_ref_syntax(r)?;
            args.push(r.to_owned());
        }
        let out = self.run_trusted(
            repo,
            &args,
            self.limits.list_bytes,
            b"",
            Some(self.limits.network_stall_ms),
            cancel,
        )?;
        check_output(&out, repo)
    }

    /// Pushes `branch` to `remote`; refuses force-with-lease onto `default_branch` per Q843.
    pub fn push(
        &self,
        repo: &Path,
        remote: &str,
        branch: &str,
        force_with_lease: bool,
        default_branch: Option<&str>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<(), VcsFailure> {
        validate_ref_syntax(remote)?;
        validate_ref_syntax(branch)?;
        if force_with_lease && default_branch == Some(branch) {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                format!("Force pushing to the default branch \"{branch}\" is refused."),
            ));
        }
        let mut args = svec(&["push", "--progress"]);
        if force_with_lease {
            args.push("--force-with-lease".to_owned());
        }
        args.push(remote.to_owned());
        args.push(branch.to_owned());
        let out = self.run_trusted(
            repo,
            &args,
            self.limits.list_bytes,
            b"",
            Some(self.limits.network_stall_ms),
            cancel,
        )?;
        check_output(&out, repo)
    }

    /// Clones `url` into `dest` under `network_stall_ms` timeout.
    pub fn clone_repo(
        &self,
        url: &str,
        dest: &Path,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<(), VcsFailure> {
        let parent = dest.parent().unwrap_or_else(|| Path::new("."));
        let dest_str = dest.to_string_lossy().into_owned();
        let args = svec(&["clone", "--progress", "--", url, &dest_str]);
        let out = self.run_trusted(
            parent,
            &args,
            self.limits.list_bytes,
            b"",
            Some(self.limits.network_stall_ms),
            cancel,
        )?;
        check_output(&out, parent)
    }
}

impl VcsPort for GitEngine {
    fn refs(&self, at: &str, commits: usize) -> Result<VcsRefs, VcsFailure> {
        let folder = Path::new(at);
        let place_out = self.run_untrusted(
            folder,
            &svec(&["rev-parse", "--show-toplevel", "--show-prefix"]),
            self.limits.list_bytes,
            b"",
        )?;
        let (root, prefix) = parse_place(&place_out, folder)?;
        let root_path = PathBuf::from(&root);

        let head_out = self.run_untrusted(
            &root_path,
            &svec(&["rev-parse", "--verify", "-q", "HEAD^{commit}"]),
            self.limits.list_bytes,
            b"",
        )?;
        if !head_out.started || head_out.timed_out || head_out.too_large {
            check_output(&head_out, folder)?;
        }
        let head_commit = if head_out.exit_code == 0 {
            split_lines(&head_out.stdout)
                .first()
                .map(|l| String::from_utf8_lossy(l).into_owned())
                .unwrap_or_default()
        } else {
            String::new()
        };

        let branches_out = self.run_untrusted(
            &root_path,
            &list_refs_args(
                "refs/heads",
                "--format=%(refname:short)%00%(objectname)%00%00%(HEAD)",
            ),
            self.limits.list_bytes,
            b"",
        )?;
        check_output(&branches_out, folder)?;
        let branches = parse_refs(&branches_out.stdout, false);
        let head = branches.iter().find(|b| b.current).map(|b| b.name.clone());

        let tags_out = self.run_untrusted(
            &root_path,
            &list_refs_args(
                "refs/tags",
                "--format=%(refname:short)%00%(objectname)%00%(*objectname)%00",
            ),
            self.limits.list_bytes,
            b"",
        )?;
        check_output(&tags_out, folder)?;
        let tags = parse_refs(&tags_out.stdout, true);

        let commit_list = if head_commit.is_empty() {
            Vec::new()
        } else {
            let log_out = self.run_untrusted(
                &root_path,
                &svec(&[
                    "log",
                    "--no-show-signature",
                    "--no-notes",
                    "--no-decorate",
                    "--no-color",
                    "--encoding=UTF-8",
                    "-n",
                    &commits.to_string(),
                    "--format=%H%x00%an%x00%ct%x00%s",
                    &head_commit,
                    "--",
                ]),
                self.limits.list_bytes,
                b"",
            )?;
            check_output(&log_out, folder)?;
            parse_commits(&log_out.stdout)
        };

        Ok(VcsRefs {
            root: native_separators(&root),
            prefix,
            head,
            head_commit,
            branches,
            tags,
            commits: commit_list,
        })
    }

    fn show(&self, file: &str, reference: &str) -> Result<VcsFile, VcsFailure> {
        validate_ref_syntax(reference)?;
        let file_path = Path::new(file);
        let folder = file_path.parent().unwrap_or_else(|| Path::new("."));
        let name = file_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let place_out = self.run_untrusted(
            folder,
            &svec(&["rev-parse", "--show-toplevel", "--show-prefix"]),
            self.limits.list_bytes,
            b"",
        )?;
        let (root, prefix) = parse_place(&place_out, folder)?;
        let root_path = PathBuf::from(&root);
        let rel_path = format!("{prefix}{name}");
        if rel_path.contains('\n') {
            return Err(VcsFailure::new(
                VcsProblem::NoFile,
                "Git can't name a file whose name has a line break.",
            ));
        }

        let target_commit = format!("{reference}^{{commit}}");
        let resolved = self.run_untrusted(
            &root_path,
            &svec(&[
                "rev-parse",
                "--verify",
                "-q",
                "--end-of-options",
                &target_commit,
            ]),
            self.limits.list_bytes,
            b"",
        )?;
        if !resolved.started || resolved.timed_out || resolved.too_large {
            check_output(&resolved, folder)?;
        }
        if resolved.exit_code != 0 {
            return Err(VcsFailure::new(
                VcsProblem::NoRef,
                format!("No commit is named \"{reference}\"."),
            ));
        }
        let commit = split_lines(&resolved.stdout)
            .first()
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .unwrap_or_default();

        let batch_input = format!("{commit}:{rel_path}\n");
        let checked = self.run_untrusted(
            &root_path,
            &svec(&[
                "cat-file",
                "--batch-check=%(objectname) %(objecttype) %(objectsize)",
            ]),
            self.limits.list_bytes,
            batch_input.as_bytes(),
        )?;
        check_output(&checked, folder)?;
        let first_line = split_lines(&checked.stdout)
            .first()
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .unwrap_or_default();
        let fields: Vec<&str> = first_line.split(' ').collect();
        if fields.len() != 3 || fields[1] != "blob" {
            return Err(VcsFailure::new(
                VcsProblem::NoFile,
                format!("{rel_path} isn't in {reference}."),
            ));
        }
        let size: usize = fields[2].parse().unwrap_or(usize::MAX);
        if size > self.limits.file_bytes {
            return Err(VcsFailure::new(
                VcsProblem::TooLarge,
                format!(
                    "{rel_path} in {reference} is larger than {} MiB.",
                    self.limits.file_bytes >> 20
                ),
            ));
        }

        let blob = self.run_untrusted(
            &root_path,
            &svec(&["cat-file", "blob", fields[0]]),
            self.limits.file_bytes,
            b"",
        )?;
        check_output(&blob, folder)?;
        let text = decode_text_bytes(&blob.stdout).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::NotText,
                format!("{rel_path} in {reference} isn't UTF-8 or UTF-16 text."),
            )
        })?;
        Ok(VcsFile {
            commit,
            path: rel_path,
            text,
        })
    }
}

/// Discovers Git repositories (including nested ones and submodules) up to `max_depth` folders deep.
pub fn discover_repositories(root: &Path, max_depth: usize) -> Vec<RepoLocation> {
    let mut found = Vec::new();
    walk_repos(root, 0, max_depth, &mut found);
    found.sort_by(|a, b| a.root.cmp(&b.root));
    found
}

fn walk_repos(dir: &Path, depth: usize, max_depth: usize, found: &mut Vec<RepoLocation>) {
    let dot_git = dir.join(".git");
    if let Ok(meta) = fs::symlink_metadata(&dot_git) {
        found.push(RepoLocation {
            root: dir.to_path_buf(),
            is_submodule: meta.is_file(),
        });
    }
    if depth >= max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            if name == ".git" {
                return None;
            }
            let ft = entry.file_type().ok()?;
            ft.is_dir().then(|| entry.path())
        })
        .collect();
    subdirs.sort();
    for sub in subdirs {
        walk_repos(&sub, depth + 1, max_depth, found);
    }
}

fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn list_refs_args(prefix: &str, format: &str) -> Vec<String> {
    vec![
        "for-each-ref".to_owned(),
        "--sort=-creatordate".to_owned(),
        format!("--count={MOST_REFS}"),
        format.to_owned(),
        prefix.to_owned(),
    ]
}

fn validate_ref_syntax(wanted: &str) -> Result<(), VcsFailure> {
    if wanted.is_empty()
        || wanted.starts_with('-')
        || wanted.contains(':')
        || wanted.contains(' ')
        || wanted.contains('\n')
    {
        return Err(VcsFailure::new(
            VcsProblem::NoRef,
            format!("\"{wanted}\" isn't a ref."),
        ));
    }
    Ok(())
}

fn check_output(o: &GitCommandOutput, folder: &Path) -> Result<(), VcsFailure> {
    if !o.started {
        return Err(VcsFailure::new(
            VcsProblem::NoGit,
            "Git isn't installed or isn't on PATH. Install git (on Windows, Git for Windows).",
        ));
    }
    if o.cancelled {
        return Err(VcsFailure::new(
            VcsProblem::Cancelled,
            "Git operation was cancelled.",
        ));
    }
    if o.timed_out {
        return Err(VcsFailure::new(
            VcsProblem::TimedOut,
            "Git didn't answer within the time limit.",
        ));
    }
    if o.too_large {
        return Err(VcsFailure::new(
            VcsProblem::TooLarge,
            "Git's answer is too large.",
        ));
    }
    if o.exit_code == 0 {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&o.stderr).trim().to_owned();
    let display = native_separators(&folder.to_string_lossy());
    if why.contains("dubious ownership") {
        return Err(VcsFailure::new(
            VcsProblem::UnsafeRepository,
            format!(
                "Git refuses the repository holding {display} because another user owns it. Add it to safe.directory in your git config to read it."
            ),
        ));
    }
    if why.contains("not a git repository") {
        return Err(VcsFailure::new(
            VcsProblem::NoRepository,
            format!("{display} isn't in a git repository."),
        ));
    }
    let truncated: String = why.chars().take(500).collect();
    Err(VcsFailure::new(
        VcsProblem::Failed,
        format!("Git failed: {truncated}"),
    ))
}

fn split_lines(out: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = out
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

fn parse_place(o: &GitCommandOutput, folder: &Path) -> Result<(String, String), VcsFailure> {
    check_output(o, folder)?;
    let found = split_lines(&o.stdout);
    if found.is_empty() {
        let display = native_separators(&folder.to_string_lossy());
        return Err(VcsFailure::new(
            VcsProblem::NoRepository,
            format!("{display} isn't in a git work tree."),
        ));
    }
    let root = String::from_utf8_lossy(found[0]).into_owned();
    let prefix = found
        .get(1)
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .unwrap_or_default();
    Ok((root, prefix))
}

fn parse_refs(out: &[u8], peel: bool) -> Vec<VcsRef> {
    let mut refs = Vec::new();
    for line in split_lines(out) {
        let fields: Vec<&[u8]> = line.split(|&b| b == 0).collect();
        if fields.len() < 4 {
            continue;
        }
        let peeled = fields[2];
        let commit = if peel && !peeled.is_empty() {
            peeled
        } else {
            fields[1]
        };
        refs.push(VcsRef {
            name: String::from_utf8_lossy(fields[0]).into_owned(),
            commit: String::from_utf8_lossy(commit).into_owned(),
            current: fields[3] == b"*",
        });
    }
    refs
}

fn parse_commits(out: &[u8]) -> Vec<VcsCommit> {
    let mut commits = Vec::new();
    for line in split_lines(out) {
        let fields: Vec<&[u8]> = line.split(|&b| b == 0).collect();
        if fields.len() < 4 {
            continue;
        }
        commits.push(VcsCommit {
            commit: String::from_utf8_lossy(fields[0]).into_owned(),
            author: String::from_utf8_lossy(fields[1]).into_owned(),
            time: String::from_utf8_lossy(fields[2]).parse().unwrap_or(0),
            summary: String::from_utf8_lossy(fields[3]).into_owned(),
        });
    }
    commits
}

fn parse_follow_log_z(out: &[u8], fallback_path: &str) -> Vec<FileCommitRecord> {
    let tokens: Vec<&[u8]> = out.split(|&b| b == 0).collect();
    let mut records = Vec::new();
    let mut i = 0;
    let mut current_path = fallback_path.to_owned();

    while i < tokens.len() {
        let tok = tokens[i];
        let trimmed = tok.strip_prefix(b"\n").unwrap_or(tok);
        if trimmed == b"COMMIT" && i + 4 < tokens.len() {
            let commit = String::from_utf8_lossy(tokens[i + 1]).into_owned();
            let author = String::from_utf8_lossy(tokens[i + 2]).into_owned();
            let time = String::from_utf8_lossy(tokens[i + 3]).parse().unwrap_or(0);
            let summary = String::from_utf8_lossy(tokens[i + 4]).into_owned();
            i += 5;

            let mut path_at_commit = current_path.clone();
            let mut previous_path = None;
            while i < tokens.len() {
                let next = tokens[i].strip_prefix(b"\n").unwrap_or(tokens[i]);
                if next == b"COMMIT" {
                    break;
                }
                if next.is_empty() {
                    i += 1;
                    continue;
                }
                let status = String::from_utf8_lossy(next);
                if (status.starts_with('R') || status.starts_with('C')) && i + 2 < tokens.len() {
                    let old_p = String::from_utf8_lossy(tokens[i + 1]).into_owned();
                    let new_p = String::from_utf8_lossy(tokens[i + 2]).into_owned();
                    path_at_commit = new_p;
                    previous_path = Some(old_p.clone());
                    current_path = old_p;
                    i += 3;
                } else if i + 1 < tokens.len() {
                    let p = String::from_utf8_lossy(tokens[i + 1]).into_owned();
                    path_at_commit = p.clone();
                    current_path = p;
                    i += 2;
                } else {
                    i += 1;
                }
            }

            records.push(FileCommitRecord {
                commit,
                author,
                time,
                summary,
                path: path_at_commit,
                previous_path,
            });
        } else {
            i += 1;
        }
    }
    records
}

fn native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}
