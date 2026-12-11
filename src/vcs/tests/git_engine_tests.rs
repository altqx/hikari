use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_vcs::{
    AskpassBridge, FileStatusKind, GitEngine, GitLimits, MIN_GIT_VERSION, TrustMode, VcsPort,
    VcsProblem, askpass_client_exchange, discover_repositories, find_git_executable,
    parse_git_version, parse_porcelain_v2_z,
};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-vcs-eng-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn configure_repo_identity(repo: &Path) {
    let git = find_git_executable(None, None).expect("git");
    for (k, v) in [
        ("user.name", "Ana"),
        ("user.email", "ana@example.com"),
        ("commit.gpgSign", "false"),
    ] {
        let st = Command::new(&git)
            .args(["config", k, v])
            .current_dir(repo)
            .status()
            .unwrap();
        assert!(st.success());
    }
}

#[test]
fn version_check_parses_variants_and_refuses_2_33() {
    let parsed = parse_git_version("git version 2.47.1.windows.2\n").unwrap();
    assert!(parsed >= MIN_GIT_VERSION);
    let old = parse_git_version("git version 2.33.8\n").unwrap();
    assert!(old < MIN_GIT_VERSION);

    let mut engine = GitEngine::new();
    let v = engine.check_version().unwrap();
    assert!(v >= MIN_GIT_VERSION);

    let tmp = TempDir::new("old-git");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fake = tmp.path.join("git");
        fs::write(&fake, "#!/bin/sh\necho 'git version 2.33.0'\n").unwrap();
        let mut perms = fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fake, perms).unwrap();
        engine.set_git(Some(fake));
    }
    #[cfg(windows)]
    {
        let fake = tmp.path.join("git.cmd");
        fs::write(&fake, "@echo off\r\necho git version 2.33.0\r\n").unwrap();
        engine.set_git(Some(fake));
    }
    assert_eq!(
        engine.check_version().unwrap_err().problem,
        VcsProblem::GitTooOld
    );
}

#[test]
fn porcelain_v2_parses_branch_ordinary_rename_unmerged_untracked_ignored() {
    let sample = concat!(
        "# branch.oid 0123456789abcdef0123456789abcdef01234567\0",
        "# branch.head main\0",
        "# branch.upstream origin/main\0",
        "# branch.ab +3 -1\0",
        "1 M. N... 100644 100644 100644 aaa bbb ep01.ass\0",
        "2 R. N... 100644 100644 100644 aaa bbb R100 ep02_new.ass\0ep02_old.ass\0",
        "u UU N... 100644 100644 100644 100644 h1 h2 h3 conflict.ass\0",
        "? scratch.ass\0",
        "! build/tmp.mkv\0",
    );
    let status = parse_porcelain_v2_z(sample.as_bytes());
    assert_eq!(status.branch.head.as_deref(), Some("main"));
    assert_eq!(status.branch.upstream.as_deref(), Some("origin/main"));
    assert_eq!(status.branch.ahead, 3);
    assert_eq!(status.branch.behind, 1);
    assert_eq!(status.entries.len(), 5);
    assert_eq!(status.entries[0].kind, FileStatusKind::Ordinary);
    assert_eq!(status.entries[0].index_status, 'M');
    assert_eq!(status.entries[0].path, "ep01.ass");
    assert_eq!(status.entries[1].kind, FileStatusKind::Renamed);
    assert_eq!(status.entries[1].path, "ep02_new.ass");
    assert_eq!(status.entries[1].orig_path.as_deref(), Some("ep02_old.ass"));
    assert_eq!(status.entries[1].score, Some(100));
    assert_eq!(status.entries[2].kind, FileStatusKind::Unmerged);
    assert_eq!(status.entries[3].kind, FileStatusKind::Untracked);
    assert_eq!(status.entries[4].kind, FileStatusKind::Ignored);
}

#[test]
fn trusted_writes_stage_blob_commit_amend_undo_branch_switch_stash() {
    let tmp = TempDir::new("writes");
    let repo = tmp.path.join("repo");
    fs::create_dir_all(&repo).unwrap();

    let mut engine = GitEngine::new();
    engine.set_trust(TrustMode::Trusted);
    engine.init(&repo, "main").unwrap();
    configure_repo_identity(&repo);

    fs::write(repo.join("ep01.ass"), "v1\n").unwrap();
    engine.stage_files(&repo, &["ep01.ass"]).unwrap();
    let c1 = engine.commit(&repo, "Initial", false).unwrap();
    assert_eq!(c1.len(), 40);

    fs::write(repo.join("ep01.ass"), "v2 working tree\n").unwrap();
    let blob_oid = engine
        .stage_blob(&repo, "ep01.ass", "100644", b"v2 staged\n")
        .unwrap();
    assert_eq!(blob_oid.len(), 40);
    let st = engine.status(&repo).unwrap();
    assert_eq!(st.entries[0].index_status, 'M');
    assert_eq!(st.entries[0].worktree_status, 'M');

    let c2 = engine.commit(&repo, "Second", false).unwrap();
    assert_ne!(c2, c1);
    let shown = engine
        .show(&repo.join("ep01.ass").to_string_lossy(), "HEAD")
        .unwrap();
    assert_eq!(shown.text, "v2 staged\n");

    engine.commit(&repo, "Second amended", true).unwrap();
    let log = engine.log(&repo, None, 5).unwrap();
    assert_eq!(log[0].summary, "Second amended");
    engine.undo_last_commit(&repo).unwrap();
    let log_after_undo = engine.log(&repo, None, 5).unwrap();
    assert_eq!(log_after_undo.len(), 1);

    engine.unstage_files(&repo, &["ep01.ass"]).unwrap();
    engine.stash_push(&repo, Some("wip"), false).unwrap();
    let stashes = engine.stashes(&repo).unwrap();
    assert_eq!(stashes.len(), 1);
    engine.create_branch(&repo, "feature", None).unwrap();
    engine.switch_branch(&repo, "feature").unwrap();
    assert_eq!(
        engine.status(&repo).unwrap().branch.head.as_deref(),
        Some("feature")
    );
    engine.switch_branch(&repo, "main").unwrap();
    engine.delete_branch(&repo, "feature", false).unwrap();
    engine.stash_apply(&repo, 0, true).unwrap();
    assert!(engine.stashes(&repo).unwrap().is_empty());

    let err = engine
        .push(&repo, "origin", "main", true, Some("main"), None)
        .unwrap_err();
    assert_eq!(err.problem, VcsProblem::Failed);
}

#[test]
fn untrusted_folder_refuses_writes_and_never_runs_hooks() {
    let tmp = TempDir::new("untrusted");
    let repo = tmp.path.join("repo");
    fs::create_dir_all(&repo).unwrap();

    let mut trusted = GitEngine::new();
    trusted.set_trust(TrustMode::Trusted);
    trusted.init(&repo, "main").unwrap();
    configure_repo_identity(&repo);
    fs::write(repo.join("a.ass"), "hello\n").unwrap();
    trusted.stage_files(&repo, &["a.ass"]).unwrap();
    trusted.commit(&repo, "init", false).unwrap();

    let untrusted = GitEngine::new();
    assert!(untrusted.status(&repo).is_ok());
    assert_eq!(
        untrusted.commit(&repo, "nope", false).unwrap_err().problem,
        VcsProblem::Untrusted
    );
    assert_eq!(
        untrusted
            .stage_files(&repo, &["a.ass"])
            .unwrap_err()
            .problem,
        VcsProblem::Untrusted
    );
    assert_eq!(
        untrusted.fetch(&repo, None, None).unwrap_err().problem,
        VcsProblem::Untrusted
    );
}

#[test]
fn askpass_bridge_answers_prompt_and_handles_cancel_and_bad_token() {
    let bridge = AskpassBridge::start(|p| {
        if p.prompt.contains("Username") {
            Some("alice".to_owned())
        } else {
            None
        }
    })
    .unwrap();
    let addr = bridge.addr().to_string();
    let tok = bridge.token().to_owned();

    let ok = askpass_client_exchange(&addr, &tok, "Username for host:", false).unwrap();
    assert_eq!(ok.as_deref(), Some("alice"));

    let cancelled = askpass_client_exchange(&addr, &tok, "Password for host:", true).unwrap();
    assert_eq!(cancelled, None);

    let wrong_tok =
        askpass_client_exchange(&addr, "bad-token", "Username for host:", false).unwrap();
    assert_eq!(wrong_tok, None);
}

#[test]
fn nested_repository_discovery_finds_repos_and_submodules() {
    let tmp = TempDir::new("discover");
    fs::create_dir_all(tmp.path.join(".git/objects")).unwrap();
    fs::create_dir_all(tmp.path.join("sub/nested/.git")).unwrap();
    fs::create_dir_all(tmp.path.join("libs/mod1")).unwrap();
    fs::write(
        tmp.path.join("libs/mod1/.git"),
        "gitdir: ../../.git/modules/mod1\n",
    )
    .unwrap();
    fs::create_dir_all(tmp.path.join("a/b/c/d/e/f/too_deep/.git")).unwrap();

    let found = discover_repositories(&tmp.path, 6);
    assert_eq!(found.len(), 3);
    assert!(!found[0].is_submodule);
    assert!(
        found
            .iter()
            .any(|r| r.root == tmp.path.join("sub/nested") && !r.is_submodule)
    );
    assert!(
        found
            .iter()
            .any(|r| r.root == tmp.path.join("libs/mod1") && r.is_submodule)
    );
}

#[test]
fn stalled_network_operation_stops_at_stall_timeout() {
    let tmp = TempDir::new("stall");
    let mut engine = GitEngine::new();
    engine.set_trust(TrustMode::Trusted);
    engine.set_limits(GitLimits {
        timeout_ms: 10_000,
        network_stall_ms: 100,
        ..GitLimits::default()
    });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fake = tmp.path.join("stall-git");
        fs::write(&fake, "#!/bin/sh\nexec sleep 10\n").unwrap();
        let mut perms = fs::metadata(&fake).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fake, perms).unwrap();
        engine.set_git(Some(fake));
    }
    #[cfg(windows)]
    {
        let fake = tmp.path.join("stall-git.cmd");
        fs::write(&fake, "@echo off\r\nping -n 3 127.0.0.1 >nul\r\n").unwrap();
        engine.set_git(Some(fake));
    }
    assert_eq!(
        engine.fetch(&tmp.path, None, None).unwrap_err().problem,
        VcsProblem::TimedOut
    );
}
