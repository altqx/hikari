use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_vcs::{GitEngine, GitLimits, VcsPort, VcsProblem, find_git_executable};

const OLD_ASS: &str = "[Script Info]\nTitle: old\n";
const NEW_ASS: &str = "[Script Info]\nTitle: new\n";

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("hikari-vcs-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.repo().join("season1").join(name)
    }

    #[cfg(unix)]
    fn marker(&self) -> PathBuf {
        self.root.join("ran")
    }

    fn write(&self, path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, bytes).expect("write file");
    }

    fn git_raw(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        let git = find_git_executable(None, None).expect("git on PATH");
        let mut cmd = Command::new(git);
        cmd.args(args)
            .current_dir(cwd)
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            .env("XDG_CONFIG_HOME", self.home().join(".config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Ana")
            .env("GIT_COMMITTER_NAME", "Ana")
            .env("GIT_AUTHOR_EMAIL", "ana@example.com")
            .env("GIT_COMMITTER_EMAIL", "ana@example.com");
        cmd.output().expect("spawn git")
    }

    fn git_ok(&self, args: &[&str]) -> Vec<u8> {
        let out = self.git_raw(&self.repo(), args);
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn commit(&self, msg: &str) {
        self.git_ok(&["-c", "commit.gpgSign=false", "commit", "-q", "-m", msg]);
    }

    fn setup_fixture(tag: &str) -> (Self, GitEngine) {
        let ws = Self::new(tag);
        fs::create_dir_all(ws.home()).unwrap();
        fs::create_dir_all(ws.repo().join("season1")).unwrap();
        ws.git_ok(&["init", "-q", "-b", "main"]);
        ws.write(&ws.file("a.ass"), OLD_ASS.as_bytes());
        ws.git_ok(&["add", "."]);
        ws.commit("First pass");
        ws.git_ok(&["tag", "-a", "v1", "-m", "One"]);
        ws.git_ok(&["branch", "draft"]);
        ws.write(&ws.file("a.ass"), NEW_ASS.as_bytes());

        let text = "Title: été";
        let mut utf16 = vec![0xFFu8, 0xFEu8];
        for unit in text.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        ws.write(&ws.file("u16.ass"), &utf16);
        ws.write(&ws.file("blob.ass"), &[0x00, 0x01, 0x02]);
        ws.git_ok(&["add", "."]);
        ws.commit("Time the OP");

        let mut reader = GitEngine::new();
        reader.set_home_override(Some(ws.home()));
        (ws, reader)
    }

    #[cfg(unix)]
    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).unwrap();
    }

    #[cfg(unix)]
    fn hostile_config(&self) -> String {
        let script = self.root.join("hostile.sh");
        let body = format!(
            "#!/bin/sh\necho \"$0 $*\" >> '{}'\ncat > /dev/null 2>&1\nexit 0\n",
            self.marker().display()
        );
        self.write(&script, body.as_bytes());
        Self::make_executable(&script);

        let hooks = self.root.join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        for hook in [
            "post-checkout",
            "pre-commit",
            "reference-transaction",
            "post-index-change",
            "pre-auto-gc",
        ] {
            fs::copy(&script, hooks.join(hook)).unwrap();
        }
        format!(
            "[core]\n\tpager = '{s}'\n\tfsmonitor = {s}\n\thooksPath = {h}\n\
             [diff \"x\"]\n\ttextconv = '{s}'\n\
             [filter \"x\"]\n\tsmudge = '{s}'\n\tclean = '{s}'\n\
             [gpg]\n\tprogram = {s}\n\
             [log]\n\tshowSignature = true\n",
            s = script.display(),
            h = hooks.display()
        )
    }

    #[cfg(unix)]
    fn give_head_pgp_signature(&self) {
        let mut body = self.git_ok(&["cat-file", "commit", "HEAD"]);
        if !body.ends_with(b"\n") {
            body.push(b'\n');
        }
        let committer_pos = body
            .windows(10)
            .position(|w| w == b"committer ")
            .expect("committer line");
        let nl = body[committer_pos..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap()
            + committer_pos;
        let sig = b"gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQEzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n";
        body.splice(nl + 1..nl + 1, sig.iter().copied());
        let signed_path = self.root.join("signed");
        self.write(&signed_path, &body);
        let oid = String::from_utf8(self.git_ok(&[
            "hash-object",
            "-t",
            "commit",
            "-w",
            &signed_path.to_string_lossy(),
        ]))
        .unwrap();
        self.git_ok(&["update-ref", "refs/heads/main", oid.trim()]);
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// parity: GitReaderTest.RefsListBranchesTagsAndTheNewestCommits
#[test]
fn refs_list_branches_tags_and_the_newest_commits() {
    let (ws, reader) = TempWorkspace::setup_fixture("refs");
    let listed = reader.refs(&s(&ws.repo().join("season1")), 1).unwrap();
    assert_eq!(listed.prefix, "season1/");
    assert_eq!(listed.head.as_deref(), Some("main"));
    assert_eq!(listed.head_commit.len(), 40);
    assert!(
        listed
            .branches
            .iter()
            .any(|b| b.name == "main" && b.current)
    );
    assert!(
        listed
            .branches
            .iter()
            .any(|b| b.name == "draft" && !b.current)
    );
    assert_eq!(listed.tags.len(), 1);
    assert_eq!(listed.tags[0].name, "v1");
    assert_eq!(listed.commits.len(), 1);
    assert_eq!(listed.commits[0].summary, "Time the OP");
    assert_eq!(listed.commits[0].author, "Ana");

    ws.git_ok(&["checkout", "-q", "--detach", "v1"]);
    let detached = reader.refs(&s(&ws.repo()), 50).unwrap();
    assert_eq!(detached.head, None);
    assert_eq!(detached.prefix, "");
    assert_eq!(detached.commits.len(), 1);
}

// parity: GitReaderTest.AnEmptyRepositoryHasNoHead
#[test]
fn an_empty_repository_has_no_head() {
    let (ws, reader) = TempWorkspace::setup_fixture("empty");
    let empty = ws.root.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let out = ws.git_raw(&empty, &["init", "-q"]);
    assert!(out.status.success());
    let listed = reader.refs(&s(&empty), 50).unwrap();
    assert!(listed.head_commit.is_empty());
    assert!(listed.commits.is_empty());
}

// parity: GitReaderTest.ShowReadsTheFileAtEachRef
#[test]
fn show_reads_the_file_at_each_ref() {
    let (ws, reader) = TempWorkspace::setup_fixture("show");
    for (reference, expected) in [
        ("HEAD", NEW_ASS),
        ("v1", OLD_ASS),
        ("draft", OLD_ASS),
        ("HEAD~1", OLD_ASS),
        ("main", NEW_ASS),
    ] {
        let shown = reader.show(&s(&ws.file("a.ass")), reference).unwrap();
        assert_eq!(shown.text, expected, "{reference}");
        assert_eq!(shown.path, "season1/a.ass");
        assert_eq!(shown.commit.len(), 40);
    }
}

// parity: GitReaderTest.Utf16IsReadAsUtf8WithoutItsByteOrderMark
#[test]
fn utf16_is_read_as_utf8_without_its_byte_order_mark() {
    let (ws, reader) = TempWorkspace::setup_fixture("utf16");
    let shown = reader.show(&s(&ws.file("u16.ass")), "HEAD").unwrap();
    assert_eq!(shown.text, "Title: été");
    let err = reader.show(&s(&ws.file("blob.ass")), "HEAD").unwrap_err();
    assert_eq!(err.problem, VcsProblem::NotText);
}

// parity: GitReaderTest.AMissingRefFileOrRepositorySaysWhich
#[test]
fn a_missing_ref_file_or_repository_says_which() {
    let (ws, reader) = TempWorkspace::setup_fixture("missing");
    assert_eq!(
        reader
            .show(&s(&ws.file("a.ass")), "nope")
            .unwrap_err()
            .problem,
        VcsProblem::NoRef
    );
    assert_eq!(
        reader
            .show(&s(&ws.file("u16.ass")), "v1")
            .unwrap_err()
            .problem,
        VcsProblem::NoFile
    );
    assert_eq!(
        reader
            .show(&s(&ws.file("never.ass")), "HEAD")
            .unwrap_err()
            .problem,
        VcsProblem::NoFile
    );
    let outside = TempWorkspace::new("outside");
    assert_eq!(
        reader
            .show(&s(&outside.root.join("a.ass")), "HEAD")
            .unwrap_err()
            .problem,
        VcsProblem::NoRepository
    );
    assert_eq!(
        reader
            .show(&s(&ws.root.join("gone").join("a.ass")), "HEAD")
            .unwrap_err()
            .problem,
        VcsProblem::NoRepository
    );
    assert_eq!(
        reader.refs(&s(&outside.root), 50).unwrap_err().problem,
        VcsProblem::NoRepository
    );
}

// parity: GitReaderTest.ARefThatLooksLikeAnOptionIsNeverPassedOn
#[test]
fn a_ref_that_looks_like_an_option_is_never_passed_on() {
    let (ws, reader) = TempWorkspace::setup_fixture("optref");
    let written = ws.root.join("written");
    let opt = format!("--output={}", written.display());
    for bad in [opt.as_str(), "-p", "HEAD:season1/a.ass", "a b"] {
        assert_eq!(
            reader.show(&s(&ws.file("a.ass")), bad).unwrap_err().problem,
            VcsProblem::NoRef,
            "{bad}"
        );
    }
    assert!(!written.exists());
}

// parity: GitReaderTest.AFileOverTheCapAndASlowGitAreCutOff
#[test]
fn a_file_over_the_cap_and_a_slow_git_are_cut_off() {
    let (ws, mut reader) = TempWorkspace::setup_fixture("caps");
    reader.set_limits(GitLimits {
        timeout_ms: 10_000,
        file_bytes: 8,
        ..GitLimits::default()
    });
    assert_eq!(
        reader
            .show(&s(&ws.file("a.ass")), "HEAD")
            .unwrap_err()
            .problem,
        VcsProblem::TooLarge
    );
    reader.set_limits(GitLimits {
        timeout_ms: 0,
        file_bytes: 16 << 20,
        ..GitLimits::default()
    });
    assert_eq!(
        reader
            .show(&s(&ws.file("a.ass")), "HEAD")
            .unwrap_err()
            .problem,
        VcsProblem::TimedOut
    );
}

// parity: GitReaderTest.WithoutGitItSaysToInstallIt
#[test]
fn without_git_it_says_to_install_it() {
    let (ws, mut reader) = TempWorkspace::setup_fixture("nogit");
    reader.set_git(Some(PathBuf::new()));
    let err = reader.show(&s(&ws.file("a.ass")), "HEAD").unwrap_err();
    assert_eq!(err.problem, VcsProblem::NoGit);
    assert!(err.message.contains("Git for Windows"));

    reader.set_git(Some(ws.root.join("no-such-git")));
    assert_eq!(
        reader
            .show(&s(&ws.file("a.ass")), "HEAD")
            .unwrap_err()
            .problem,
        VcsProblem::NoGit
    );
}

// parity: GitReaderTest.ARepositoryGitDistrustsAsksForSafeDirectory
#[test]
fn a_repository_git_distrusts_asks_for_safe_directory() {
    let (ws, mut reader) = TempWorkspace::setup_fixture("unsafe");
    #[cfg(unix)]
    {
        let fake = ws.root.join("fake-git");
        ws.write(
            &fake,
            b"#!/bin/sh\necho \"fatal: detected dubious ownership in repository at '$PWD'\" >&2\nexit 128\n",
        );
        TempWorkspace::make_executable(&fake);
        reader.set_git(Some(fake));
    }
    #[cfg(windows)]
    {
        let fake = ws.root.join("fake-git.cmd");
        ws.write(
            &fake,
            b"@echo off\r\necho fatal: detected dubious ownership in repository at '%CD%' 1>&2\r\nexit /b 128\r\n",
        );
        reader.set_git(Some(fake));
    }
    let err = reader.show(&s(&ws.file("a.ass")), "HEAD").unwrap_err();
    assert_eq!(err.problem, VcsProblem::UnsafeRepository);
    assert!(err.message.contains("safe.directory"));
}

// parity: GitReaderTest.AHostileRepositoryConfigRunsNothing
#[test]
fn a_hostile_repository_config_runs_nothing() {
    let (ws, reader) = TempWorkspace::setup_fixture("hostile-repo");
    #[cfg(unix)]
    {
        ws.give_head_pgp_signature();
        let cfg_path = ws.repo().join(".git/config");
        let mut cfg = fs::read_to_string(&cfg_path).unwrap();
        cfg.push_str(&ws.hostile_config());
        fs::write(&cfg_path, cfg).unwrap();
        ws.write(&ws.repo().join(".gitattributes"), b"* diff=x filter=x\n");
        let _ = fs::remove_file(ws.marker());
        let _ = reader.refs(&s(&ws.repo().join("season1")), 50).unwrap();
        let _ = reader.show(&s(&ws.file("a.ass")), "HEAD").unwrap();
        assert!(!ws.marker().exists());
    }
    #[cfg(not(unix))]
    {
        let _ = reader.refs(&s(&ws.repo().join("season1")), 50).unwrap();
        let _ = reader.show(&s(&ws.file("a.ass")), "HEAD").unwrap();
    }
}

// parity: GitReaderTest.AHostileGlobalConfigRunsNothing
#[test]
fn a_hostile_global_config_runs_nothing() {
    let (ws, reader) = TempWorkspace::setup_fixture("hostile-global");
    #[cfg(unix)]
    {
        ws.give_head_pgp_signature();
        let hostile = ws.hostile_config();
        ws.write(&ws.home().join(".gitconfig"), hostile.as_bytes());
        ws.write(&ws.home().join(".config/git/config"), hostile.as_bytes());
        ws.write(&ws.repo().join(".gitattributes"), b"* diff=x filter=x\n");
        let _ = fs::remove_file(ws.marker());
        let _ = reader.refs(&s(&ws.repo().join("season1")), 50).unwrap();
        let _ = reader.show(&s(&ws.file("a.ass")), "HEAD").unwrap();
        assert!(!ws.marker().exists());
    }
    #[cfg(not(unix))]
    {
        let _ = reader.refs(&s(&ws.repo().join("season1")), 50).unwrap();
        let _ = reader.show(&s(&ws.file("a.ass")), "HEAD").unwrap();
    }
}
