use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::{fs, io};

use hikari_vcs::{GitEngine, GitWork, SettledWork, TrustMode, VcsFailure, VcsProblem, WorkAround};
use serde_json::{Value, json};

const HEAD: &str = "[Script Info]\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

fn work(git: &GitEngine, repo: &Path, operation: &str, params: Value) -> Result<Value, VcsFailure> {
    let around = WorkAround {
        line: None,
        is_kept_back: &|path| path == "secret.txt",
        trash: &|path| fs::remove_file(path),
    };
    let work = GitWork::read(operation, &params).expect(operation);
    work.run(git, repo, around)
}

struct Repo {
    git: GitEngine,
    folder: PathBuf,
}

impl Repo {
    fn new(name: &str) -> Self {
        let folder = format!("{name}-{}", std::process::id());
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(folder);
        fs::create_dir_all(&folder).unwrap();
        let mut git = crate::engine();
        git.set_trust(TrustMode::Trusted);
        git.init(&folder, "main").unwrap();
        for (key, value) in [
            ("user.name", "Ana"),
            ("user.email", "ana@example.com"),
            ("commit.gpgSign", "false"),
            ("core.autocrlf", "false"),
        ] {
            git.config_set_local(&folder, key, value).unwrap();
        }
        Self { git, folder }
    }

    fn commit(&self, name: &str, contents: &[u8], message: &str) -> String {
        fs::write(self.folder.join(name), contents).unwrap();
        self.git.stage_files(&self.folder, &[name]).unwrap();
        self.git.commit(&self.folder, message, false).unwrap()
    }

    fn settled(&self, operation: &str, mut params: Value) -> (Value, SettledWork) {
        let work = GitWork::read(operation, &params).unwrap();
        let settled = work.settle(&self.git, &self.folder).unwrap();
        let known = params.as_object_mut().unwrap();
        known.extend(settled.params.clone());
        (params, settled)
    }

    fn run(&self, operation: &str, params: Value) -> Result<Value, VcsFailure> {
        work(&self.git, &self.folder, operation, params)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn what_the_user_allowed_is_refused_once_the_branch_has_another_commit() {
    let repo = Repo::new("moved-head");
    repo.commit("notes.txt", b"one", "First");
    let amend = json!({ "message": "First, reworded", "amend": true });
    let asked = [
        ("vcs.commit", amend.clone()),
        ("vcs.branch_create", json!({ "name": "signs" })),
        ("vcs.stash_push", json!({})),
    ];
    let asked = asked.map(|(operation, params)| (operation, repo.settled(operation, params).0));
    let second = repo.commit("notes.txt", b"two", "Second");
    for (operation, params) in asked {
        let refused = repo.run(operation, params).unwrap_err();
        assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile, "{operation}");
    }
    let log = repo.git.log(&repo.folder, None, 5).unwrap();
    assert_eq!((&*log[0].commit, log.len()), (&*second, 2));
    let (asked, _) = repo.settled("vcs.commit", amend);
    repo.run("vcs.commit", asked).unwrap();
}

#[test]
fn a_file_in_conflict_is_only_staged_once_the_user_was_asked() {
    let repo = Repo::new("staged-conflict");
    let sign = |version: u8| [0, 159, 146, version];
    repo.commit("sign.png", &sign(0), "First");
    repo.git.create_branch(&repo.folder, "side", None).unwrap();
    repo.commit("sign.png", &sign(1), "Ours");
    repo.git.switch_branch(&repo.folder, "side").unwrap();
    repo.commit("sign.png", &sign(2), "Theirs");
    repo.git.switch_branch(&repo.folder, "main").unwrap();
    let merge = crate::git_command()
        .args(["merge", "-q", "side"])
        .current_dir(&repo.folder)
        .output()
        .unwrap();
    assert!(!merge.status.success());

    let sign = json!({ "paths": ["sign.png"] });
    let refused = repo.run("vcs.stage", sign.clone()).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::Conflict);
    let status = repo.run("vcs.status", json!({})).unwrap();
    assert_eq!(status["conflicts"][0]["path"], "sign.png");
    let (asked, settled) = repo.settled("vcs.stage", sign);
    assert!(settled.must_ask);
    let mut about = settled.about.iter();
    assert!(about.any(|it| it.what == "resolves_one_side" && it.text == "sign.png"));
    repo.run("vcs.stage", asked).unwrap();
}

#[test]
fn a_conflict_is_merged_by_line_and_only_what_the_user_was_asked_about_is_deleted() {
    let repo = Repo::new("merged-by-line");
    let episode = |texts: [&str; 2]| {
        let lines =
            texts.map(|text| format!("Dialogue: 0,0:00:01.00,0:00:02.00,A,,0,0,0,,{text}\n"));
        format!("{HEAD}{}", lines.concat())
    };
    let commit = |texts, message| repo.commit("ep01.ass", episode(texts).as_bytes(), message);
    commit(["one", "two"], "First");
    repo.git.create_branch(&repo.folder, "side", None).unwrap();
    commit(["one, ours", "two"], "Ours");
    repo.git.switch_branch(&repo.folder, "side").unwrap();
    commit(["one, theirs", "two, theirs"], "Theirs");
    repo.git.switch_branch(&repo.folder, "main").unwrap();

    let side = json!({ "branch": "side" });
    let kept = repo.run("vcs.branch_delete", side.clone()).unwrap_err();
    assert_eq!(kept.problem, VcsProblem::Failed);

    let merge = crate::git_command()
        .args(["merge", "-q", "side"])
        .current_dir(&repo.folder)
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let own = json!({ "path": "ep01.ass", "text": "<<<<<<< a\n=======\n>>>>>>> b\n" });
    let refused = repo.run("vcs.merge_resolve", own).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::Conflict);
    let yours = json!({ "path": "ep01.ass", "take": "yours" });
    let (before_the_edit, _) = repo.settled("vcs.merge_resolve", yours.clone());
    let by_hand = episode(["one, by hand", "two"]);
    fs::write(repo.folder.join("ep01.ass"), &by_hand).unwrap();
    let refused = repo.run("vcs.merge_resolve", before_the_edit).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile);
    let (asked, _) = repo.settled("vcs.merge_resolve", yours);
    let resolve = GitWork::read("vcs.merge_resolve", &asked).unwrap();
    let without_trash = |lock: Option<&Path>| {
        let around = WorkAround {
            line: None,
            is_kept_back: &|_| false,
            trash: &|_| Err(io::ErrorKind::Unsupported.into()),
        };
        if let Some(lock) = lock {
            fs::write(lock, "").unwrap();
        }
        let refused = resolve.run(&repo.git, &repo.folder, around).unwrap_err();
        if let Some(lock) = lock {
            fs::remove_file(lock).unwrap();
        }
        let left = fs::read_to_string(repo.folder.join("ep01.ass")).unwrap();
        let status = repo.run("vcs.status", json!({})).unwrap();
        (
            refused.problem,
            left,
            status["conflicts"][0]["path"].clone(),
        )
    };
    let untouched = |problem| (problem, by_hand.clone(), json!("ep01.ass"));
    let lock = repo.folder.join(".git/index.lock");
    assert_eq!(without_trash(Some(&lock)), untouched(VcsProblem::Locked));
    assert_eq!(without_trash(None), untouched(VcsProblem::Failed));

    let kept = RefCell::new(Vec::new());
    let around = WorkAround {
        line: None,
        is_kept_back: &|_| false,
        trash: &|path| {
            kept.borrow_mut().push(fs::read_to_string(path)?);
            fs::remove_file(path)
        },
    };
    resolve.run(&repo.git, &repo.folder, around).unwrap();
    assert_eq!(kept.take(), std::slice::from_ref(&by_hand));
    let merged = fs::read_to_string(repo.folder.join("ep01.ass")).unwrap();
    assert_eq!(merged, episode(["one, ours", "two, theirs"]));
    let status = repo.run("vcs.status", json!({})).unwrap();
    assert_eq!(status["conflicts"], json!([]));
    repo.git.commit(&repo.folder, "Merged", false).unwrap();

    let (asked, _) = repo.settled("vcs.branch_delete", side);
    repo.git.switch_branch(&repo.folder, "side").unwrap();
    repo.commit("notes.txt", b"new", "After the question");
    repo.git.switch_branch(&repo.folder, "main").unwrap();
    let mut forced = asked;
    forced["force"] = json!(true);
    let refused = repo.run("vcs.branch_delete", forced).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile);

    for text in [&b"older"[..], b"newer"] {
        fs::write(repo.folder.join("ep01.ass"), text).unwrap();
        repo.git.stash_push(&repo.folder, None, false).unwrap();
    }
    let stashes = repo.run("vcs.stashes", json!({})).unwrap()["stashes"].clone();
    repo.run("vcs.stash_drop", json!({ "stash": stashes[1]["stash"] }))
        .unwrap();
    let left = repo.run("vcs.stashes", json!({})).unwrap();
    assert_eq!(left["stashes"], json!([stashes[0]]));
}

#[test]
fn a_path_reaches_no_file_that_git_doesnt_list_or_the_user_keeps_from_ai() {
    let repo = Repo::new("paths");
    fs::create_dir(repo.folder.join("sub")).unwrap();
    repo.commit("sub/secret.txt", b"one", "First");
    let is_kept_back = |path: &str| path == "sub/secret.txt";
    for path in ["sub/secret.txt", "sub/./secret.txt", "sub//secret.txt"] {
        let around = WorkAround {
            line: None,
            is_kept_back: &is_kept_back,
            trash: &|_| Ok(()),
        };
        let log = GitWork::read("vcs.log", &json!({ "path": path })).unwrap();
        let refused = log.run(&repo.git, &repo.folder, around).unwrap_err();
        assert_eq!(refused.problem, VcsProblem::NoFile, "{path}");
    }

    let outside = repo.folder.with_extension("outside");
    fs::write(&outside, "<<<<<<< a\n=======\n>>>>>>> b\n").unwrap();
    let path = format!("../{}", outside.file_name().unwrap().to_str().unwrap());
    for operation in ["vcs.stage", "vcs.unstage", "vcs.discard"] {
        let work = GitWork::read(operation, &json!({ "paths": [path] })).unwrap();
        let refused = work.settle(&repo.git, &repo.folder).unwrap_err();
        assert_eq!(refused.problem, VcsProblem::NoFile, "{operation}");
    }
    assert!(!repo.git.has_conflict_marks(&repo.folder, &path));
    fs::remove_file(outside).unwrap();
}

#[test]
fn conflict_marks_are_found_in_a_file_of_any_size_but_not_in_a_video() {
    let repo = Repo::new("marks-in-a-large-file");
    let line = "Dialogue: 0,0:00:01.00,0:00:02.00,A,,0,0,0,,signs\n";
    let filler = line.repeat((17 << 20) / line.len());
    let marks = "<<<<<<< ours\none\n=======\ntwo\n>>>>>>> theirs\n";
    let has_marks = |start: &str, end: &str| {
        fs::write(
            repo.folder.join("ep01.ass"),
            format!("{start}{filler}{end}"),
        )
        .unwrap();
        let looks_unmerged = repo.git.looks_unmerged(&repo.folder, "ep01.ass");
        let has_marks = repo.git.has_conflict_marks(&repo.folder, "ep01.ass");
        assert_eq!(looks_unmerged, has_marks);
        has_marks
    };
    assert!(has_marks("", marks));
    assert!(!has_marks("", "<<<<<<< ours\n a >>>>>>> b\n"));
    assert!(!has_marks("\0", marks));
}

#[test]
fn a_push_tells_and_keeps_its_address_and_never_a_token() {
    let repo = Repo::new("push-address");
    let last = repo.commit("notes.txt", b"one", "First");
    let git = |args: &[&str]| {
        let mut command = crate::git_command();
        let done = command.args(args).current_dir(&repo.folder).output();
        assert!(done.unwrap().status.success(), "{args:?}");
    };
    let address = |name: &str| format!("https://ana:secret@git.example/{name}.git");
    git(&["remote", "add", "origin", &address("show")]);
    let (asked, settled) = repo.settled("vcs.push", json!({}));
    let shown = settled.about.iter().find(|it| it.what == "address");
    assert_eq!(shown.unwrap().text, "https://git.example/show.git");
    git(&["remote", "set-url", "origin", &address("other")]);
    let refused = repo.run("vcs.push", asked).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile);
    for name in ["show", "mirror"] {
        git(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            &address(name),
        ]);
    }
    let (_, settled) = repo.settled("vcs.push", json!({}));
    let shown = settled.about.iter().find(|it| it.what == "address");
    let both = "https://git.example/show.git\nhttps://git.example/mirror.git";
    assert_eq!(shown.unwrap().text, both);

    git(&["config", "branch.main.remote", &address("show")]);
    let (asked, settled) = repo.settled("vcs.push", json!({}));
    let refused = repo.run("vcs.push", asked.clone()).unwrap_err();
    let told = format!("{asked} {settled:?} {refused:?}");
    assert!(told.contains("git.example/show.git") && !told.contains("secret"));

    git(&["update-ref", "refs/remotes/origin/main", &last]);
    git(&["config", "branch.main.remote", "origin"]);
    git(&["config", "branch.main.merge", "refs/heads/main"]);
    let amend = json!({ "message": "Again", "amend": true });
    let (_, settled) = repo.settled("vcs.commit", amend);
    let shown = settled.about.iter().find(|it| it.what == "already_on");
    assert_eq!(shown.unwrap().text, "origin/main");
}

#[test]
fn a_thread_reads_and_commits_but_never_sees_kept_files_or_loses_commits() {
    let repo = Repo::new("work");
    let Repo { git, folder } = &repo;
    let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
    let line = |text: &str| {
        let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,";
        format!("{HEAD}{line}{text}\n")
    };
    let run = |operation: &str, params| work(git, folder, operation, params);
    let refused = |operation: &str, params| run(operation, params).unwrap_err().problem;

    write("ep01.ass", &line("One"));
    write("secret.txt", "password");
    let kept = json!({ "path": "secret.txt" });
    assert_eq!(refused("vcs.log", kept), VcsProblem::NoFile);
    let around = json!({ "path": "x/../secret.txt" });
    assert_eq!(refused("vcs.log", around), VcsProblem::NoFile);
    let status = run("vcs.status", json!({})).unwrap();
    assert_eq!(
        status["changes"],
        json!([{ "path": "ep01.ass", "change": "new" }])
    );
    assert_eq!(status["leftOut"], 1);
    assert!(!status.to_string().contains("secret"));
    let outside = json!({ "paths": ["../ep01.ass"] });
    assert_eq!(refused("vcs.stage", outside), VcsProblem::NoFile);
    let message = json!({ "message": "First" });
    assert_eq!(refused("vcs.commit", message.clone()), VcsProblem::Failed);
    let episode = json!({ "paths": ["ep01.ass"] });
    run("vcs.stage", episode.clone()).unwrap();
    let settle = |operation: &str, params: &Value| {
        let work = GitWork::read(operation, params).unwrap();
        let mut params = params.clone();
        let settled = work.settle(git, folder).unwrap();
        params.as_object_mut().unwrap().extend(settled.params);
        params
    };
    let asked = settle("vcs.commit", &message);
    write("ep02.ass", &line("Added while the question is open"));
    run("vcs.stage", json!({ "paths": ["ep02.ass"] })).unwrap();
    assert_eq!(refused("vcs.commit", asked), VcsProblem::ChangedMeanwhile);
    run("vcs.unstage", json!({ "paths": ["ep02.ass"] })).unwrap();
    fs::remove_file(folder.join("ep02.ass")).unwrap();
    let asked = settle("vcs.commit", &message);
    let first = run("vcs.commit", asked).unwrap()["commit"].clone();

    write("ep01.ass", &line("Staged"));
    run("vcs.stage", episode.clone()).unwrap();
    write("ep01.ass", &line("Two"));
    for operation in ["vcs.stage", "vcs.unstage"] {
        assert_eq!(refused(operation, episode.clone()), VcsProblem::Failed);
        let work = GitWork::read(operation, &episode).unwrap();
        assert!(work.settle(git, folder).unwrap().must_ask);
    }
    run("vcs.unstage", settle("vcs.unstage", &episode)).unwrap();
    let diff = run("vcs.diff", json!({})).unwrap();
    assert_eq!(diff["text"], "ep01.ass: changed\n  #1 text “One” → “Two”\n");
    assert_eq!(diff["leftOut"], 1);
    let of_first = run("vcs.diff", json!({ "commit": first })).unwrap();
    assert!(of_first["text"].as_str().unwrap().contains("+ #1"));
    let two = json!({ "commit": first, "staged": true });
    assert_eq!(refused("vcs.diff", two), VcsProblem::Failed);
    write("ep01.ass", "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n");
    assert_eq!(refused("vcs.stage", episode.clone()), VcsProblem::Conflict);
    run("vcs.discard", episode).unwrap();
    assert_eq!(
        fs::read_to_string(folder.join("ep01.ass")).unwrap(),
        line("One")
    );

    fs::write(
        folder.join(".git/HEAD"),
        format!("{}\n", first.as_str().unwrap()),
    )
    .unwrap();
    let to_main = json!({ "branch": "main" });
    let amended = json!({ "message": "On no branch", "amend": true });
    run("vcs.commit", amended).unwrap();
    assert_eq!(refused("vcs.switch", to_main.clone()), VcsProblem::Failed);
    run("vcs.branch_create", json!({ "name": "kept" })).unwrap();
    run("vcs.switch", to_main).unwrap();

    let mut untrusted = git.clone();
    untrusted.set_trust(TrustMode::Untrusted);
    let push = work(&untrusted, folder, "vcs.push", json!({})).unwrap_err();
    assert_eq!(push.problem, VcsProblem::Untrusted);
}
