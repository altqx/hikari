use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_vcs::{
    GitEngine, GitLimits, TrustMode, VcsPort, VcsProblem, clean_untrusted_env, find_git_executable,
    guarded_untrusted_args,
};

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

    /// Git for Windows runs any file that starts with `#!`.
    #[cfg(windows)]
    fn make_executable(_: &Path) {}

    fn program(&self) -> String {
        let script = self.root.join("program.sh");
        if !script.exists() {
            let body = format!(
                "#!/bin/sh\necho \"$0 $*\" >> '{}'\n",
                in_config(&self.marker())
            );
            self.write(&script, body.as_bytes());
            Self::make_executable(&script);
        }
        in_config(&script)
    }

    fn add_config(&self, text: &str) {
        let path = self.repo().join(".git/config");
        let mut config = fs::read_to_string(&path).unwrap();
        config.push_str(text);
        fs::write(path, config).unwrap();
    }

    fn add_attributes(&self, text: &str) {
        self.write(&self.repo().join(".gitattributes"), text.as_bytes());
    }

    /// Takes `v1`'s subtitle out of the object store, as a partial clone leaves it.
    fn lose_old_blob(&self) -> String {
        let oid = String::from_utf8(self.git_ok(&["rev-parse", "v1:season1/a.ass"])).unwrap();
        let oid = oid.trim().to_owned();
        let (folder, file) = oid.split_at(2);
        let object = self.repo().join(".git/objects").join(folder).join(file);
        fs::rename(object, self.root.join("lost-object")).unwrap();
        oid
    }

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

/// Git config and shell scripts read a backslash as an escape.
fn in_config(p: &Path) -> String {
    s(p).replace('\\', "/")
}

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

#[test]
fn utf16_is_read_as_utf8_without_its_byte_order_mark() {
    let (ws, reader) = TempWorkspace::setup_fixture("utf16");
    let shown = reader.show(&s(&ws.file("u16.ass")), "HEAD").unwrap();
    assert_eq!(shown.text, "Title: été");
    let err = reader.show(&s(&ws.file("blob.ass")), "HEAD").unwrap_err();
    assert_eq!(err.problem, VcsProblem::NotText);
}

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

/// Sets a repository up and returns the plain Git command that runs its program.
type Trap = fn(&TempWorkspace) -> &'static [&'static str];

const TRAPS: &[(&str, Trap)] = &[
    ("clean filter", |ws| {
        ws.add_config(&format!("[filter \"x\"]\n\tclean = {}\n", ws.program()));
        ws.add_attributes("* filter=x\n");
        &["status"]
    }),
    ("process filter", |ws| {
        ws.add_config(&format!("[filter \"x\"]\n\tprocess = {}\n", ws.program()));
        ws.add_attributes("* filter=x\n");
        &["status"]
    }),
    ("required filter with an = in its name", |ws| {
        ws.add_config(&format!(
            "[filter \"a.b=c\"]\n\tclean = {}\n\trequired = true\n",
            ws.program()
        ));
        ws.add_attributes("* filter=a.b=c\n");
        &["status"]
    }),
    ("included config and private attributes", |ws| {
        let git = ws.repo().join(".git");
        let filter = format!("[filter \"x\"]\n\tclean = {}\n", ws.program());
        ws.write(&git.join("more"), filter.as_bytes());
        ws.write(&git.join("info/attributes"), b"* filter=x\n");
        ws.add_config("[include]\n\tpath = more\n");
        &["status"]
    }),
    ("worktree config", |ws| {
        ws.git_ok(&["config", "extensions.worktreeConfig", "true"]);
        ws.git_ok(&["config", "--worktree", "filter.x.clean", &ws.program()]);
        ws.add_attributes("* filter=x\n");
        &["status"]
    }),
    ("a submodule's filter", |ws| {
        let source = ws.root.join("module");
        fs::create_dir_all(&source).unwrap();
        ws.git_raw(&source, &["init", "-q"]);
        ws.write(&source.join("m.ass"), OLD_ASS.as_bytes());
        ws.git_raw(&source, &["add", "."]);
        ws.git_raw(&source, &["commit", "-q", "-m", "Module"]);
        let source = in_config(&source);
        ws.git_ok(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            &source,
            "module",
        ]);
        ws.commit("Add the module");
        let module = ws.repo().join("module");
        ws.git_raw(&module, &["config", "filter.x.clean", &ws.program()]);
        ws.write(
            &ws.repo().join(".git/modules/module/info/attributes"),
            b"* filter=x\n",
        );
        ws.write(&module.join("m.ass"), NEW_ASS.as_bytes());
        &["status"]
    }),
    ("fsmonitor", |ws| {
        ws.add_config(&format!("[core]\n\tfsmonitor = {}\n", ws.program()));
        &["status"]
    }),
    ("hooks", |ws| {
        let hooks = ws.root.join("hooks");
        fs::create_dir_all(&hooks).unwrap();
        for hook in ["pre-commit", "post-index-change", "reference-transaction"] {
            fs::copy(ws.program(), hooks.join(hook)).unwrap();
        }
        ws.add_config(&format!("[core]\n\thooksPath = {}\n", in_config(&hooks)));
        &["commit", "-q", "--allow-empty", "-m", "Again"]
    }),
    ("textconv", |ws| {
        ws.add_config(&format!("[diff \"x\"]\n\ttextconv = {}\n", ws.program()));
        ws.add_attributes("* diff=x\n");
        &["diff"]
    }),
    ("external diff", |ws| {
        ws.add_config(&format!("[diff]\n\texternal = {}\n", ws.program()));
        &["diff"]
    }),
    ("signature check, pager and credential helper", |ws| {
        ws.give_head_pgp_signature();
        ws.add_config(&format!(
            "[log]\n\tshowSignature = true\n[gpg]\n\tprogram = {p}\n\
             [core]\n\tpager = {p}\n[credential]\n\thelper = {p}\n",
            p = ws.program()
        ));
        &["log", "-1"]
    }),
    ("ssh command for a missing object", |ws| {
        ws.add_config(&format!(
            "[core]\n\trepositoryformatversion = 1\n\tsshCommand = {}\n\
             [extensions]\n\tpartialClone = far\n\
             [remote \"far\"]\n\turl = ssh://localhost/x\n\tpromisor = true\n\
             [protocol \"ssh\"]\n\tallow = always\n",
            ws.program()
        ));
        ws.lose_old_blob();
        &["cat-file", "-p", "v1:season1/a.ass"]
    }),
    ("command transport for a missing object", |ws| {
        ws.add_config(&format!(
            "[core]\n\trepositoryformatversion = 1\n\
             [extensions]\n\tpartialClone = far\n\
             [remote \"far\"]\n\turl = ext::{}\n\tpromisor = true\n\
             [protocol \"ext\"]\n\tallow = always\n",
            ws.program()
        ));
        ws.lose_old_blob();
        &["cat-file", "-p", "v1:season1/a.ass"]
    }),
];

#[test]
fn an_untrusted_read_runs_no_program_the_repository_names() {
    for (name, trap) in TRAPS {
        let (ws, reader) = TempWorkspace::setup_fixture("hostile");
        let repo = ws.repo();
        let runs_it = trap(&ws);
        ws.write(&ws.file("a.ass"), b"[Script Info]\nTitle: now\n");

        ws.git_raw(&repo, runs_it);
        assert!(ws.marker().exists(), "{name}: plain Git should run it");
        fs::remove_file(ws.marker()).unwrap();

        let _ = reader.refs(&s(&repo.join("season1")), 50);
        let _ = reader.show(&s(&ws.file("a.ass")), "HEAD");
        let _ = reader.show(&s(&ws.file("a.ass")), "v1");
        let status = reader.status(&repo).unwrap();
        let _ = reader.log(&repo, None, 5);
        let events = b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line\n";
        let _ = reader.line_history(&repo, "season1/a.ass", events, 0, 5);
        let _ = reader.index_stages(&repo, "season1/a.ass");
        let _ = reader.remotes(&repo);
        let _ = reader.stashes(&repo);
        let _ = reader.config_get_local(&repo, "user.name");
        let _ = reader.open_operation(&repo);
        let _ = reader.find_repositories(&repo, 6);

        assert!(!ws.marker().exists(), "{name}: an untrusted read ran it");
        assert!(
            status.entries.iter().any(|e| e.path == "season1/a.ass"),
            "{name}: the change still shows"
        );
    }
}

/// `GIT_NO_LAZY_FETCH` hides this on a new Git; supported older ones don't know it.
#[test]
fn a_git_without_no_lazy_fetch_still_uses_no_transport() {
    let (ws, _) = TempWorkspace::setup_fixture("old-lazy");
    let (_, trap) = TRAPS.last().unwrap();
    trap(&ws);
    let args = ["cat-file", "-p", "v1:season1/a.ass"].map(str::to_owned);
    let env = clean_untrusted_env();
    Command::new(find_git_executable(None, None).unwrap())
        .args(guarded_untrusted_args(&args))
        .current_dir(ws.repo())
        .env_clear()
        .envs(env.into_iter().filter(|(k, _)| k != "GIT_NO_LAZY_FETCH"))
        .output()
        .unwrap();
    assert!(!ws.marker().exists());
}

#[test]
fn a_trusted_folder_uses_its_filters() {
    let (ws, mut engine) = TempWorkspace::setup_fixture("trusted-filter");
    TRAPS[0].1(&ws);
    ws.write(&ws.file("a.ass"), b"[Script Info]\nTitle: now\n");
    engine.set_trust(TrustMode::Trusted);
    engine.status(&ws.repo()).unwrap();
    assert!(ws.marker().exists());
}
