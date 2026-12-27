use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};

use hikari_file_port::is_temporary_file;

use crate::address::without_credentials;
use crate::askpass::{ASKPASS_ADDRESS, AskpassBridge};
use crate::committer::{says_unnamed, unnamed};
use crate::env::{
    MIN_GIT_VERSION, clean_untrusted_env, filters_off_env, find_git_executable,
    guarded_untrusted_args, parse_git_version, trusted_env,
};
use crate::error::{VcsFailure, VcsProblem};
use crate::guards::{RunningWrite, StopsAtQuit, locked};
use crate::porcelain::{decode_text_bytes, parse_porcelain_v2_z};
use crate::progress::{GitProgress, without_progress};
use crate::runner::{GitCommandOutput, RunOptions, run_git_command};
use crate::stash::StagedAgain;
use crate::types::{
    FileStatusKind, GitLimits, GitVersion, IndexStages, RefName, RemoteInfo, RepoLocation,
    RepoOperation, RepoStatus, StashEntry, TrustMode, VcsCommit, VcsFile, VcsPort, VcsRef, VcsRefs,
};

/// Where a Git program comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitPlace {
    /// HikariSub's own.
    Bundled,
    At(PathBuf),
}

const MOST_REFS: usize = 500;
/// `git config --get…` and `git check-ignore` exit with 1 when nothing matches.
pub(crate) const NO_CONFIG_MATCH: i32 = 1;
/// The first Git with `stash push --staged`.
const STASHES_STAGED: GitVersion = GitVersion {
    major: 2,
    minor: 35,
    patch: 0,
};

const NEEDS_SIGN_IN: [&str; 6] = [
    "Authentication failed for",
    "could not read Username",
    "could not read Password",
    "Permission denied (publickey",
    "Permission denied (password",
    "Too many authentication failures",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimeLimit {
    Read,
    Write,
    Network,
}

type ProgressHandler = Arc<dyn Fn(GitProgress) + Send + Sync>;

/// Git CLI engine: [`VcsPort`] and every read in an untrusted folder run locked down, and a
/// trusted folder's reads and writes run with the user's whole Git setup (ADR 0035).
#[derive(Clone)]
pub struct GitEngine {
    program: Option<PathBuf>,
    /// Known once a Git was chosen.
    version: Option<GitVersion>,
    bundled: Option<PathBuf>,
    limits: GitLimits,
    trust: TrustMode,
    environment: Vec<(String, String)>,
    /// `-c` settings of a trusted folder's Git, on top of the user's own.
    settings: Vec<String>,
    prompts_open: Option<Arc<AtomicUsize>>,
    cancel: Option<Arc<AtomicBool>>,
    on_progress: Option<ProgressHandler>,
    home_override: Option<PathBuf>,
    clones_into: Option<PathBuf>,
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
            version: None,
            bundled: None,
            limits: GitLimits::default(),
            trust: TrustMode::Untrusted,
            environment: Vec::new(),
            settings: Vec::new(),
            prompts_open: None,
            cancel: None,
            on_progress: None,
            home_override: None,
            clones_into: None,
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

    pub(crate) fn list_bytes(&self) -> usize {
        self.limits.list_bytes
    }

    pub(crate) fn file_bytes(&self) -> usize {
        self.limits.file_bytes
    }

    pub fn trust(&self) -> TrustMode {
        self.trust
    }

    pub fn set_trust(&mut self, trust: TrustMode) {
        self.trust = trust;
    }

    /// Sends Git's and SSH's prompts to `bridge` through the helper `program`.
    pub fn set_askpass(&mut self, program: &Path, bridge: &AskpassBridge) {
        let program = program.to_string_lossy().replace(MAIN_SEPARATOR, "/");
        self.environment = bridge.env_vars();
        self.environment.extend([
            ("GIT_ASKPASS".to_owned(), program.clone()),
            ("SSH_ASKPASS".to_owned(), program),
            ("SSH_ASKPASS_REQUIRE".to_owned(), "force".to_owned()),
        ]);
        self.prompts_open = Some(bridge.prompts_open());
    }

    /// An engine for one job: setting `cancel` ends Git and everything it started.
    pub fn for_job(
        &self,
        cancel: Arc<AtomicBool>,
        on_progress: impl Fn(GitProgress) + Send + Sync + 'static,
    ) -> Self {
        Self {
            cancel: Some(cancel),
            on_progress: Some(Arc::new(on_progress)),
            ..self.clone()
        }
    }

    /// Uses the configured Git, else a new enough one on `PATH`, else the bundled one.
    pub fn choose_git(&mut self) -> Result<GitVersion, VcsFailure> {
        let first = self.check_version();
        self.version = first.as_ref().ok().copied();
        if first.is_ok() || self.program.is_some() {
            return first;
        }
        let Some(bundled) = self.bundled.clone().filter(|p| p.is_file()) else {
            return first;
        };
        let mut with_bundled = self.clone();
        with_bundled.program = Some(bundled);
        let version = with_bundled.check_version()?;
        with_bundled.version = Some(version);
        *self = with_bundled;
        Ok(version)
    }

    /// Where the Git that runs is.
    pub fn git_place(&self) -> Option<GitPlace> {
        let program = self.resolve_program().ok()?;
        let is_bundled = self.bundled.as_ref() == Some(&program);
        Some(if is_bundled {
            GitPlace::Bundled
        } else {
            GitPlace::At(program)
        })
    }

    fn resolve_program(&self) -> Result<PathBuf, VcsFailure> {
        find_git_executable(self.program.as_deref(), self.bundled.as_deref()).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::NoGit,
                "Git isn't installed or isn't on PATH. Install git (on Windows, Git for Windows).",
            )
        })
    }

    fn use_home_override(&self, env: &mut Vec<(OsString, OsString)>) {
        let Some(home) = &self.home_override else {
            return;
        };
        for (name, value) in [
            ("HOME", home.clone()),
            ("USERPROFILE", home.clone()),
            ("XDG_CONFIG_HOME", home.join(".config")),
        ] {
            env.retain(|(k, _)| !k.to_string_lossy().eq_ignore_ascii_case(name));
            env.push((name.into(), value.into()));
        }
        for name in [
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_CONFIG_NOSYSTEM",
        ] {
            env.retain(|(k, _)| !k.to_string_lossy().eq_ignore_ascii_case(name));
        }
        env.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
    }

    fn with_environment(&self, name: &str, value: String) -> Self {
        let mut engine = self.clone();
        engine.environment.push((name.to_owned(), value));
        engine
    }

    pub(crate) fn has_own_sign_in(&self, folder: &Path, address: &str) -> bool {
        let Some((scheme, host)) = address.split_once("://") else {
            return false;
        };
        let asked = format!("protocol={scheme}\nhost={host}\n\n");
        let args = svec(&["credential", "fill"]);
        let mut git = self.without_prompts();
        if let Some(clone) = &self.clones_into {
            let not_yet_there = clone.join(".git").to_string_lossy().into_owned();
            git = git.with_environment("GIT_DIR", not_yet_there);
        }
        let found = git.run_trusted(folder, &args, asked.as_bytes(), TimeLimit::Read);
        found.is_ok_and(|found| found.exit_code == 0)
    }

    /// Disables user credential helpers for `address` during this engine's Git invocations.
    pub fn leave_out_credential_helpers(&mut self, address: &str) {
        self.settings.push(format!("credential.{address}.helper="));
    }

    pub(crate) fn without_prompts(&self) -> Self {
        let mut engine = self.without_helper_windows();
        engine = engine.with_environment(ASKPASS_ADDRESS, String::new());
        if !self.has_askpass() {
            engine = engine.with_environment("GIT_ASKPASS", String::new());
        }
        engine
    }

    pub(crate) fn without_helper_windows(&self) -> Self {
        self.with_environment("GCM_INTERACTIVE", "never".to_owned())
    }

    pub(crate) fn has_askpass(&self) -> bool {
        self.prompts_open.is_some()
    }

    pub(crate) fn before_clone_into(&self, folder: &Path) -> Self {
        let mut engine = self.clone();
        engine.clones_into = Some(folder.to_path_buf());
        engine
    }

    pub(crate) fn not_cancelled(&self) -> Self {
        Self {
            cancel: None,
            ..self.clone()
        }
    }

    pub(crate) fn run_untrusted(
        &self,
        cwd: &Path,
        args: &[String],
        stdout_cap: usize,
        stdin: &[u8],
    ) -> Result<GitCommandOutput, VcsFailure> {
        self.run_untrusted_with(cwd, args, stdout_cap, stdin, &[])
    }

    fn run_untrusted_with(
        &self,
        cwd: &Path,
        args: &[String],
        stdout_cap: usize,
        stdin: &[u8],
        extra_env: &[(OsString, OsString)],
    ) -> Result<GitCommandOutput, VcsFailure> {
        let program = self.resolve_program()?;
        let mut env = clean_untrusted_env();
        self.use_home_override(&mut env);
        env.extend_from_slice(extra_env);
        Ok(run_git_command(RunOptions {
            program: &program,
            cwd,
            args: &guarded_untrusted_args(args),
            env: &env,
            stdin,
            stdout_cap,
            stderr_cap: self.limits.error_bytes,
            timeout_ms: self.limits.timeout_ms,
            stall_timeout_ms: None,
            prompts_open: None,
            cancel: self.cancel.as_deref(),
            on_progress: None,
        }))
    }

    pub(crate) fn run_untrusted_on_files(
        &self,
        repo: &Path,
        args: &[String],
        stdout_cap: usize,
    ) -> Result<GitCommandOutput, VcsFailure> {
        let filters = self.run_untrusted(
            repo,
            &svec(&["config", "-z", "--name-only", "--get-regexp", "^filter\\."]),
            self.limits.list_bytes,
            b"",
        )?;
        if filters.exit_code != NO_CONFIG_MATCH {
            check_output(&filters, repo)?;
        }
        let filters_off = filters_off_env(&filters.stdout).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::Untrusted,
                "This repository's Git settings can't be read safely. Trust the folder to read them.",
            )
        })?;
        self.run_untrusted_with(repo, args, stdout_cap, b"", &filters_off)
    }

    pub(crate) fn require_trust(&self) -> Result<(), VcsFailure> {
        if self.trust == TrustMode::Trusted {
            return Ok(());
        }
        Err(VcsFailure::new(
            VcsProblem::Untrusted,
            "This folder isn't trusted. Trust the folder before running Git writes or network operations.",
        ))
    }

    pub(crate) fn run_trusted(
        &self,
        cwd: &Path,
        args: &[String],
        stdin: &[u8],
        time: TimeLimit,
    ) -> Result<GitCommandOutput, VcsFailure> {
        self.run_trusted_up_to(cwd, args, stdin, time, self.limits.list_bytes)
    }

    pub(crate) fn run_trusted_up_to(
        &self,
        cwd: &Path,
        args: &[String],
        stdin: &[u8],
        time: TimeLimit,
        stdout_cap: usize,
    ) -> Result<GitCommandOutput, VcsFailure> {
        self.require_trust()?;
        let _running = (time != TimeLimit::Read).then(|| RunningWrite::begin(cwd));
        let is_download = matches!(args.first().map(String::as_str), Some("clone" | "fetch"));
        let stops = self.cancel.clone().filter(|_| is_download);
        let _stops_at_quit = stops.map(StopsAtQuit::begin);
        let program = self.resolve_program()?;
        let mut extra: Vec<(&str, &str)> = self
            .environment
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        if time == TimeLimit::Read {
            extra.push(("GIT_OPTIONAL_LOCKS", "0"));
        }
        let mut env = trusted_env(&extra);
        self.use_home_override(&mut env);
        let mut full_args = Vec::with_capacity(args.len() + 1);
        full_args.push("--no-pager".to_owned());
        for setting in &self.settings {
            full_args.extend(["-c".to_owned(), setting.clone()]);
        }
        full_args.extend(args.iter().cloned());
        Ok(run_git_command(RunOptions {
            program: &program,
            cwd,
            args: &full_args,
            env: &env,
            stdin,
            stdout_cap,
            stderr_cap: self.limits.error_bytes,
            timeout_ms: match time {
                TimeLimit::Read => self.limits.timeout_ms,
                TimeLimit::Write | TimeLimit::Network => self.limits.write_timeout_ms,
            },
            stall_timeout_ms: (time == TimeLimit::Network).then_some(self.limits.network_stall_ms),
            prompts_open: self.prompts_open.as_deref(),
            cancel: self.cancel.as_deref(),
            on_progress: self
                .on_progress
                .as_deref()
                .map(|f| f as &(dyn Fn(GitProgress) + Send + Sync)),
        }))
    }

    pub(crate) fn write(&self, repo: &Path, args: &[String]) -> Result<(), VcsFailure> {
        let out = self.run_trusted(repo, args, b"", TimeLimit::Write)?;
        self.check_write(&out, repo)
    }

    fn run_on_paths(
        &self,
        repo: &Path,
        command: &[&str],
        paths: &[&str],
    ) -> Result<GitCommandOutput, VcsFailure> {
        let mut args = svec(&["--literal-pathspecs"]);
        args.extend(svec(command));
        args.extend(svec(&["--pathspec-from-file=-", "--pathspec-file-nul"]));
        let stdin = paths.join("\0");
        self.run_trusted(repo, &args, stdin.as_bytes(), TimeLimit::Write)
    }

    fn check_write(&self, out: &GitCommandOutput, repo: &Path) -> Result<(), VcsFailure> {
        match check_output(out, repo) {
            Err(e) if e.problem == VcsProblem::Failed => match self.index_lock(repo) {
                Ok(Some(_)) => Err(locked()),
                _ => Err(e),
            },
            result => result,
        }
    }

    pub(crate) fn has_no_commit(&self, repo: &Path) -> Result<bool, VcsFailure> {
        let args = svec(&["rev-parse", "-q", "--verify", "HEAD"]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        Ok(out.started && out.exit_code == 1)
    }

    pub(crate) fn write_that_merges(
        &self,
        repo: &Path,
        args: &[String],
        time: TimeLimit,
    ) -> Result<(), VcsFailure> {
        let out = self.run_trusted(repo, args, b"", time)?;
        let result = self.check_write(&out, repo);
        if out.exit_code > 0 && self.has_conflicts(repo)? {
            return Err(VcsFailure::new(
                VcsProblem::Conflict,
                "Some files have conflicts.",
            ));
        }
        result
    }

    /// Reads the resolved `git` executable's version, however old it is.
    pub fn installed_version(&self) -> Result<GitVersion, VcsFailure> {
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
            prompts_open: None,
            cancel: None,
            on_progress: None,
        });
        check_output(&out, &cwd)?;
        let text = String::from_utf8_lossy(&out.stdout);
        parse_git_version(&text).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!("Could not parse git version from: {}", text.trim()),
            )
        })
    }

    /// Checks that the resolved `git` executable starts and meets [`MIN_GIT_VERSION`] (`2.34.0`).
    pub fn check_version(&self) -> Result<GitVersion, VcsFailure> {
        let version = self.installed_version()?;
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
    ///
    /// A submodule shows only when it points at another commit; its files are its own repository's.
    /// A repository inside this one that isn't a submodule doesn't show, nor does the temporary
    /// file of a save.
    pub fn status(&self, repo: &Path) -> Result<RepoStatus, VcsFailure> {
        let args = svec(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ]);
        let mut git = self.clone();
        git.limits.timeout_ms = self.limits.all_files_timeout_ms;
        let out = if self.trust == TrustMode::Trusted {
            git.run_trusted(repo, &args, b"", TimeLimit::Read)?
        } else {
            git.run_untrusted_on_files(repo, &args, self.limits.list_bytes)?
        };
        check_output(&out, repo)?;
        let mut status = parse_porcelain_v2_z(&out.stdout);
        status.entries.retain(|entry| {
            entry.kind != FileStatusKind::Untracked
                || !(entry.path.ends_with('/') || is_temporary_file(&entry.path))
        });
        Ok(status)
    }

    /// Reads working-tree status including matching ignored entries for `folder`, returning
    /// the folder prefix relative to the repository root (empty or ending with `/`) and status.
    pub fn status_with_ignored(&self, folder: &Path) -> Result<(String, RepoStatus), VcsFailure> {
        let place_out = self.run_untrusted(
            folder,
            &svec(&["rev-parse", "--show-toplevel", "--show-prefix"]),
            self.limits.list_bytes,
            b"",
        )?;
        let (root, prefix) = parse_place(&place_out, folder)?;
        let repo = PathBuf::from(&root);
        let args = svec(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--ignore-submodules=dirty",
        ]);
        let mut git = self.clone();
        git.limits.timeout_ms = self.limits.all_files_timeout_ms;
        let out = if self.trust == TrustMode::Trusted {
            git.run_trusted(&repo, &args, b"", TimeLimit::Read)?
        } else {
            git.run_untrusted_on_files(&repo, &args, self.limits.list_bytes)?
        };
        check_output(&out, &repo)?;
        let mut status = parse_porcelain_v2_z(&out.stdout);
        status.entries.retain(|entry| {
            entry.kind != FileStatusKind::Untracked
                || !(entry.path.ends_with('/') || is_temporary_file(&entry.path))
        });
        Ok((prefix, status))
    }

    /// Lists up to `limit` recent commits reachable from `rev` (or `HEAD` when `None`).
    pub fn log(
        &self,
        repo: &Path,
        rev: Option<&str>,
        limit: usize,
    ) -> Result<Vec<VcsCommit>, VcsFailure> {
        self.log_with(repo, limit, &[rev.unwrap_or("HEAD")])
    }

    /// The newest commits that `tip` has and `base` hasn't.
    pub fn commits_since(
        &self,
        repo: &Path,
        base: &str,
        tip: &str,
        limit: usize,
    ) -> Result<Vec<VcsCommit>, VcsFailure> {
        validate_ref_syntax(base)?;
        self.log_with(repo, limit, &[tip, "--not", base])
    }

    fn log_with(
        &self,
        repo: &Path,
        limit: usize,
        revisions: &[&str],
    ) -> Result<Vec<VcsCommit>, VcsFailure> {
        validate_ref_syntax(revisions[0])?;
        let mut args = svec(&[
            "log",
            "--no-show-signature",
            "--no-notes",
            "--no-decorate",
            "--no-color",
            "--encoding=UTF-8",
            "-n",
            &limit.to_string(),
            "--format=%H%x00%an%x00%ct%x00%s",
        ]);
        args.extend(svec(revisions));
        args.push("--".to_owned());
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        Ok(parse_commits(&out.stdout))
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
        if out.exit_code == NO_CONFIG_MATCH {
            return Ok(None);
        }
        check_output(&out, repo)?;
        Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()))
    }

    /// Writes a local `.git/config` value (requires `TrustMode::Trusted`).
    pub fn config_set_local(&self, repo: &Path, key: &str, value: &str) -> Result<(), VcsFailure> {
        self.write(repo, &svec(&["config", "--local", key, value]))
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

    /// Lists configured remotes and their fetch/push URLs, without any credentials in them.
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
                entry.fetch_url = without_credentials(url);
            } else if kind == "(push)" {
                entry.push_url = without_credentials(url);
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
        self.write(dir, &svec(&["init", "-q", "-b", default_branch]))
    }

    /// Stages working-tree files via `git add -- <paths>`.
    pub fn stage_files(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        if paths.is_empty() {
            return Ok(());
        }
        let out = self.run_on_paths(repo, &["add"], paths)?;
        self.check_write(&out, repo)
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
            bytes,
            TimeLimit::Write,
        )?;
        check_output(&hashed, repo)?;
        let oid = String::from_utf8_lossy(&hashed.stdout).trim().to_owned();
        let cacheinfo = format!("{mode},{oid},{rel_path}");
        self.write(
            repo,
            &svec(&["update-index", "--add", "--cacheinfo", &cacheinfo]),
        )?;
        Ok(oid)
    }

    /// Unstages paths from the index without modifying the working tree, a renamed file with its
    /// old name.
    pub fn unstage_files(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        if paths.is_empty() {
            return Ok(());
        }
        let entries = self.status(repo)?.entries;
        let renamed = entries.iter().filter(|entry| {
            entry.kind == FileStatusKind::Renamed && paths.contains(&entry.path.as_str())
        });
        let mut paths = paths.to_vec();
        paths.extend(renamed.filter_map(|entry| entry.orig_path.as_deref()));
        let out = self.run_on_paths(repo, &["reset", "-q", "HEAD"], &paths)?;
        if out.exit_code != 0 && self.has_no_commit(repo)? {
            let out = self.run_on_paths(repo, &["rm", "--cached", "-f", "-q"], &paths)?;
            return self.check_write(&out, repo);
        }
        self.check_write(&out, repo)
    }

    /// Discards unstaged modifications for tracked `paths`.
    pub fn discard_files(&self, repo: &Path, paths: &[&str]) -> Result<(), VcsFailure> {
        if paths.is_empty() {
            return Ok(());
        }
        let out = self.run_on_paths(repo, &["checkout", "-q"], paths)?;
        self.check_write(&out, repo)
    }

    /// Creates a commit (or amends HEAD when `amend == true`) and returns the new commit OID.
    ///
    /// An empty `message` keeps the last commit's when it amends, and Git's own during a merge.
    pub fn commit(&self, repo: &Path, message: &str, amend: bool) -> Result<String, VcsFailure> {
        let mut args = svec(&["commit", "-q"]);
        if amend {
            args.push("--amend".to_owned());
        }
        args.extend(if message.trim().is_empty() {
            svec(&["--no-edit"])
        } else {
            svec(&["-F", "-"])
        });
        let out = self.run_trusted(repo, &args, message.as_bytes(), TimeLimit::Write)?;
        self.check_write(&out, repo)?;
        let rev = self.run_untrusted(
            repo,
            &svec(&["rev-parse", "HEAD"]),
            self.limits.list_bytes,
            b"",
        )?;
        check_output(&rev, repo)?;
        Ok(String::from_utf8_lossy(&rev.stdout).trim().to_owned())
    }

    pub(crate) fn commit_only(
        &self,
        repo: &Path,
        message: &str,
        path: &str,
    ) -> Result<(), VcsFailure> {
        self.stage_files(repo, &[path])?;
        self.commit_paths(repo, message, &[path])
    }

    /// Commits that `to` replaced the deleted file `from`, and nothing else that is staged.
    pub fn commit_replacement(
        &self,
        repo: &Path,
        from: &str,
        to: &str,
        message: &str,
    ) -> Result<(), VcsFailure> {
        self.stage_files(repo, &[to])?;
        let remove = ["rm", "--cached", "-f", "-q", "--ignore-unmatch"];
        let removed = self.run_on_paths(repo, &remove, &[from])?;
        self.check_write(&removed, repo)?;
        let committed = svec(&["ls-tree", "-z", "--full-tree", "HEAD", from]);
        let committed = self.run_untrusted(repo, &committed, self.limits.list_bytes, b"")?;
        if committed.exit_code == 0 && !committed.stdout.is_empty() {
            self.commit_paths(repo, message, &[from, to])
        } else {
            self.commit_paths(repo, message, &[to])
        }
    }

    fn commit_paths(&self, repo: &Path, message: &str, paths: &[&str]) -> Result<(), VcsFailure> {
        let mut args = svec(&["--literal-pathspecs", "commit", "-q", "--only"]);
        args.extend(svec(&["-F", "-", "--"]));
        args.extend(svec(paths));
        let out = self.run_trusted(repo, &args, message.as_bytes(), TimeLimit::Write)?;
        self.check_write(&out, repo)
    }

    /// Takes the last commit back, also the very first one, and leaves its changes staged.
    pub fn undo_last_commit(&self, repo: &Path) -> Result<(), VcsFailure> {
        let args = svec(&["rev-parse", "-q", "--verify", "HEAD~1"]);
        let before = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        if before.exit_code == 0 {
            self.write(repo, &svec(&["reset", "--soft", "HEAD~1"]))
        } else if self.is_on_branch(repo)? && self.is_first_commit(repo)? {
            self.write(repo, &svec(&["update-ref", "-d", "HEAD"]))
        } else {
            Err(VcsFailure::new(
                VcsProblem::Failed,
                "The commit before this one isn't here, so this one can't be undone.",
            ))
        }
    }

    fn is_on_branch(&self, repo: &Path) -> Result<bool, VcsFailure> {
        let args = svec(&["symbolic-ref", "-q", "HEAD"]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        Ok(out.started && out.exit_code == 0)
    }

    fn is_first_commit(&self, repo: &Path) -> Result<bool, VcsFailure> {
        let args = svec(&["cat-file", "commit", "HEAD"]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        let lines = out.stdout.split(|&b| b == b'\n');
        let mut headers = lines.take_while(|line| !line.is_empty());
        Ok(!headers.any(|line| line.starts_with(b"parent ")))
    }

    /// How many commits only a detached HEAD holds, so that leaving it loses sight of them.
    pub fn commits_on_no_branch(&self, repo: &Path) -> Result<usize, VcsFailure> {
        if self.is_on_branch(repo)? {
            return Ok(0);
        }
        let args = svec(&[
            "rev-list",
            "--count",
            "HEAD",
            "--not",
            "--branches",
            "--tags",
            "--remotes",
        ]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        check_output(&out, repo)?;
        let count = String::from_utf8_lossy(&out.stdout);
        Ok(count.trim().parse().unwrap_or(0))
    }

    /// Creates a local branch at `start_point` (or `HEAD`).
    pub fn create_branch(
        &self,
        repo: &Path,
        name: &str,
        start_point: Option<RefName<'_>>,
    ) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        let mut args = svec(&["branch", "--", name]);
        if let Some(sp) = start_point {
            args.push(self.name_for_git(repo, sp)?);
        }
        self.write(repo, &args)
    }

    /// Switches `HEAD` to an existing branch.
    pub fn switch_branch(&self, repo: &Path, name: &str) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        self.write(repo, &svec(&["switch", "-q", name]))
    }

    /// Switches to `target`: a remote branch gets a local one that follows it, unless one with its
    /// name exists, and a tag is checked out without a branch.
    pub fn switch_to(&self, repo: &Path, target: RefName<'_>) -> Result<(), VcsFailure> {
        let (short, full) = target.short_and_full();
        validate_ref_syntax(short)?;
        match target {
            RefName::Branch(name) => self.switch_branch(repo, name),
            RefName::Tag(_) => self.write(repo, &svec(&["switch", "-q", "--detach", &full])),
            RefName::RemoteBranch(_) => {
                let remotes = self.remotes(repo)?;
                let name = remotes
                    .iter()
                    .filter_map(|remote| short.strip_prefix(&*remote.name)?.strip_prefix('/'))
                    .min_by_key(|name| name.len())
                    .unwrap_or(short);
                if self.has_branch(repo, name)? {
                    return self.switch_branch(repo, name);
                }
                self.write(repo, &svec(&["switch", "-q", "--track", "-c", name, &full]))
            }
        }
    }

    pub(crate) fn has_branch(&self, repo: &Path, name: &str) -> Result<bool, VcsFailure> {
        let full = format!("refs/heads/{name}");
        let args = svec(&["show-ref", "--verify", "--quiet", &full]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        Ok(out.started && out.exit_code == 0)
    }

    /// Deletes a local branch.
    pub fn delete_branch(&self, repo: &Path, name: &str, force: bool) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        let flag = if force { "-D" } else { "-d" };
        self.write(repo, &svec(&["branch", flag, "--", name]))
    }

    pub(crate) fn can_stash_staged(&self) -> bool {
        self.version.is_none_or(|version| version >= STASHES_STAGED)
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
        } else {
            self.check_hard_reset(repo)?;
        }
        if let Some(msg) = message {
            args.push("-m".to_owned());
            args.push(msg.to_owned());
        }
        self.write(repo, &args)
    }

    /// Applies (or pops) `stash@{index}`, and stages again what was staged if that still fits.
    pub fn stash_apply(
        &self,
        repo: &Path,
        index: usize,
        pop: bool,
    ) -> Result<StagedAgain, VcsFailure> {
        let sub = if pop { "pop" } else { "apply" };
        let target = format!("stash@{{{index}}}");
        let run = |args: &[&str]| self.write_that_merges(repo, &svec(args), TimeLimit::Write);
        match run(&["stash", sub, "--index", &target]) {
            Ok(()) => Ok(StagedAgain::Yes),
            Err(failure) if failure.problem == VcsProblem::Failed => {
                run(&["stash", sub, &target]).map(|()| StagedAgain::No)
            }
            Err(failure) => Err(failure),
        }
    }

    /// Drops `stash@{index}`.
    pub fn stash_drop(&self, repo: &Path, index: usize) -> Result<(), VcsFailure> {
        let target = format!("stash@{{{index}}}");
        self.write(repo, &svec(&["stash", "drop", &target]))
    }

    /// Renames a local branch.
    pub fn rename_branch(&self, repo: &Path, from: &str, to: &str) -> Result<(), VcsFailure> {
        validate_ref_syntax(from)?;
        validate_ref_syntax(to)?;
        self.write(repo, &svec(&["branch", "-m", "--", from, to]))
    }

    /// Merges `branch` into the current one. [`VcsProblem::Conflict`] leaves the merge open.
    pub fn merge(&self, repo: &Path, branch: RefName<'_>) -> Result<(), VcsFailure> {
        let target = self.name_for_git(repo, branch)?;
        self.write_that_merges(
            repo,
            &svec(&["merge", "--no-edit", &target]),
            TimeLimit::Write,
        )
    }

    fn name_for_git(&self, repo: &Path, name: RefName<'_>) -> Result<String, VcsFailure> {
        let (short, full) = name.short_and_full();
        validate_ref_syntax(short)?;
        let args = svec(&["rev-parse", "--symbolic-full-name", short]);
        let out = self.run_untrusted(repo, &args, self.limits.list_bytes, b"")?;
        let is_what_git_reads = String::from_utf8_lossy(&out.stdout).trim() == full;
        Ok(if is_what_git_reads {
            short.to_owned()
        } else {
            full
        })
    }

    /// The merge or rebase that waits for its conflicts, if there is one.
    pub fn open_operation(&self, repo: &Path) -> Result<Option<RepoOperation>, VcsFailure> {
        let out = self.run_untrusted(
            repo,
            &svec(&[
                "rev-parse",
                "--git-path",
                "MERGE_HEAD",
                "--git-path",
                "rebase-merge",
                "--git-path",
                "rebase-apply",
            ]),
            self.limits.list_bytes,
            b"",
        )?;
        check_output(&out, repo)?;
        let kinds = [
            RepoOperation::Merge,
            RepoOperation::Rebase,
            RepoOperation::Rebase,
        ];
        Ok(split_lines(&out.stdout)
            .into_iter()
            .zip(kinds)
            .find(|(path, _)| repo.join(&*String::from_utf8_lossy(path)).exists())
            .map(|(_, kind)| kind))
    }

    /// Commits the resolved step of an open rebase and goes on with the next ones.
    pub fn continue_rebase(&self, repo: &Path) -> Result<(), VcsFailure> {
        let args = svec(&["rebase", "--continue"]);
        self.write_that_merges(repo, &args, TimeLimit::Write)
    }

    /// Ends the open merge or rebase and restores the files from before it.
    pub fn abort_operation(&self, repo: &Path) -> Result<(), VcsFailure> {
        let open = self.open_operation(repo)?;
        if open.is_some() {
            self.check_hard_reset(repo)?;
        }
        match open {
            Some(RepoOperation::Merge) => self.write(repo, &svec(&["merge", "--abort"])),
            Some(RepoOperation::Rebase) => self.write(repo, &svec(&["rebase", "--abort"])),
            None => Err(VcsFailure::new(
                VcsProblem::Failed,
                "No merge or rebase is open.",
            )),
        }
    }

    fn has_conflicts(&self, repo: &Path) -> Result<bool, VcsFailure> {
        let out = self.run_untrusted(
            repo,
            &svec(&["ls-files", "--unmerged", "-z"]),
            self.limits.list_bytes,
            b"",
        )?;
        Ok(out.too_large || !out.stdout.is_empty())
    }

    /// Adds a remote.
    pub fn add_remote(&self, repo: &Path, name: &str, url: &str) -> Result<(), VcsFailure> {
        validate_ref_syntax(name)?;
        self.write(repo, &svec(&["remote", "add", "--", name, url]))
    }

    pub(crate) fn pull_strategy_is_set(&self, repo: &Path) -> Result<bool, VcsFailure> {
        let args = svec(&["symbolic-ref", "-q", "--short", "HEAD"]);
        let branch = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        let branch = String::from_utf8_lossy(&branch.stdout);
        let own = format!("branch.{}.rebase", branch.trim_end_matches(['\r', '\n']));
        let args = svec(&[
            "config",
            "--name-only",
            "--get-regexp",
            r"^(pull\.(rebase|ff)|branch\..*\.rebase)$",
        ]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        if out.exit_code == NO_CONFIG_MATCH {
            return Ok(false);
        }
        check_output(&out, repo)?;
        let names = String::from_utf8_lossy(&out.stdout);
        Ok(names
            .lines()
            .any(|name| name.starts_with("pull.") || name == own))
    }

    /// Finds the repositories under `root`, nested ones and submodules too, up to `max_depth`
    /// folders deep. It skips the folders each repository ignores.
    pub fn find_repositories(&self, root: &Path, max_depth: usize) -> Vec<RepoLocation> {
        let mut found = Vec::new();
        let mut level: Vec<(PathBuf, Option<PathBuf>)> = vec![(root.to_path_buf(), None)];
        for depth in 0..=max_depth {
            let mut next: BTreeMap<Option<PathBuf>, Vec<PathBuf>> = BTreeMap::new();
            for (folder, mut repository) in level {
                if let Ok(meta) = fs::symlink_metadata(folder.join(".git")) {
                    found.push(RepoLocation {
                        root: folder.clone(),
                        is_submodule: meta.is_file(),
                    });
                    repository = Some(folder.clone());
                }
                if depth < max_depth {
                    next.entry(repository)
                        .or_default()
                        .extend(subfolders(&folder));
                }
            }
            level = next
                .into_iter()
                .flat_map(|(repository, folders)| {
                    let ignored = repository
                        .as_deref()
                        .map(|repo| self.ignored_folders(repo, &folders))
                        .unwrap_or_default();
                    folders
                        .into_iter()
                        .filter(move |folder| !ignored.contains(folder))
                        .map(move |folder| (folder, repository.clone()))
                })
                .collect();
        }
        found.sort_by(|a, b| a.root.cmp(&b.root));
        found
    }

    pub(crate) fn ignored_folders(&self, repo: &Path, folders: &[PathBuf]) -> HashSet<PathBuf> {
        let mut names = Vec::new();
        for folder in folders {
            if let Some(name) = folder.strip_prefix(repo).ok().and_then(Path::to_str) {
                names.extend_from_slice(name.replace('\\', "/").as_bytes());
                names.push(0);
            }
        }
        if names.is_empty() {
            return HashSet::new();
        }
        self.run_untrusted(
            repo,
            &svec(&["check-ignore", "-z", "--stdin"]),
            self.limits.list_bytes.max(names.len()),
            &names,
        )
        .map(|out| {
            out.stdout
                .split(|&b| b == 0)
                .filter(|name| !name.is_empty())
                .map(|name| in_repo(repo, &String::from_utf8_lossy(name)))
                .collect()
        })
        .unwrap_or_default()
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

/// `name` has slashes, which Windows doesn't split in a `\\?\` path.
pub fn in_repo(repo: &Path, name: &str) -> PathBuf {
    let mut path = repo.to_path_buf();
    path.extend(name.split('/'));
    path
}

pub(crate) fn subfolders(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() != ".git")
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

pub(crate) fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

pub(crate) fn list_refs_args(prefix: &str, format: &str) -> Vec<String> {
    vec![
        "for-each-ref".to_owned(),
        "--sort=-creatordate".to_owned(),
        format!("--count={MOST_REFS}"),
        format.to_owned(),
        prefix.to_owned(),
    ]
}

pub(crate) fn validate_ref_syntax(wanted: &str) -> Result<(), VcsFailure> {
    if wanted.is_empty()
        || wanted.starts_with('-')
        || wanted.contains(':')
        || wanted.contains(' ')
        || wanted.contains('\n')
    {
        return Err(VcsFailure::new(
            VcsProblem::NoRef,
            format!("\"{}\" isn't a ref.", without_credentials(wanted)),
        ));
    }
    Ok(())
}

pub(crate) fn check_output(o: &GitCommandOutput, folder: &Path) -> Result<(), VcsFailure> {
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
    let why = without_credentials(&without_progress(&String::from_utf8_lossy(&o.stderr)));
    let why = why.trim();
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
    if NEEDS_SIGN_IN.iter().any(|text| why.contains(text)) {
        return Err(VcsFailure::new(VcsProblem::SignInNeeded, why));
    }
    if says_unnamed(why) {
        return Err(unnamed());
    }
    if why.contains("Host key verification failed") {
        return Err(VcsFailure::new(VcsProblem::HostNotTrusted, why));
    }
    let truncated: String = why.chars().take(500).collect();
    Err(VcsFailure::new(
        VcsProblem::Failed,
        format!("Git failed: {truncated}"),
    ))
}

pub(crate) fn split_lines(out: &[u8]) -> Vec<&[u8]> {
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

fn native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}
