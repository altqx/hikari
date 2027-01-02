use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use hikari_vcs::{
    FileStatus, FilesGoBack, GitEngine, LARGE_FILE_BYTES, LargeFile, RefName, StagedAgain,
    StashedWork, TrustMode, VcsPort as _, VcsProblem, branch_name_problem, starter_gitignore,
};

use crate::git_engine_tests::configure_repo_identity;

pub(crate) struct Repo {
    pub(crate) root: PathBuf,
    pub(crate) engine: GitEngine,
}

impl Repo {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("hikari-vcs-guards-{}-{id}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(&root).unwrap();
        let mut engine = crate::engine();
        engine.set_trust(TrustMode::Trusted);
        engine.init(&root, "main").unwrap();
        configure_repo_identity(&root);
        Self { root, engine }
    }

    pub(crate) fn write(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }

    pub(crate) fn git(&self, args: &[&str]) {
        let done = crate::git_command()
            .args(args)
            .current_dir(&self.root)
            .status();
        assert!(done.unwrap().success(), "{args:?}");
    }

    pub(crate) fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap()
    }

    pub(crate) fn commit(&self, names: &[&str]) {
        self.engine.stage_files(&self.root, names).unwrap();
        self.engine.commit(&self.root, "Work", false).unwrap();
    }

    pub(crate) fn commit_file(
        &self,
        name: &str,
        contents: &(impl AsRef<[u8]> + ?Sized),
        message: &str,
    ) -> String {
        fs::write(self.root.join(name), contents).unwrap();
        self.engine.stage_files(&self.root, &[name]).unwrap();
        self.engine.commit(&self.root, message, false).unwrap()
    }

    pub(crate) fn entry(&self, name: &str) -> Option<FileStatus> {
        let entries = self.engine.status(&self.root).unwrap().entries;
        entries.into_iter().find(|entry| entry.path == name)
    }

    pub(crate) fn is_staged(&self, name: &str) -> bool {
        self.entry(name)
            .is_some_and(|entry| !matches!(entry.index_status, '.' | '?'))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn ignoring_a_name_that_looks_like_a_pattern_ignores_only_its_own_file() {
    let repo = Repo::new();
    repo.write("[v2] raw.ass", "");
    repo.write("v raw.ass", "");
    repo.engine
        .add_to_gitignore(&repo.root, &["[v2] raw.ass"])
        .unwrap();
    assert!(repo.entry("[v2] raw.ass").is_none());
    assert!(repo.entry("v raw.ass").is_some());
}

#[test]
fn discarding_sends_new_files_to_the_trash_and_a_failing_trash_changes_nothing() {
    let repo = Repo::new();
    repo.write("a.ass", "old");
    repo.commit(&["a.ass"]);
    repo.write("a.ass", "new");
    repo.write("new.ass", "mine");
    let both = &["a.ass", "new.ass"];

    let failing = |_: &Path| Err(io::Error::other("no trash here"));
    assert!(repo.engine.discard(&repo.root, both, &failing).is_err());
    assert_eq!(
        (repo.read("a.ass"), repo.read("new.ass")),
        ("new".into(), "mine".into())
    );

    let trashed = RefCell::new(Vec::new());
    let trash = |file: &Path| {
        trashed.borrow_mut().push(file.to_owned());
        Ok(())
    };
    repo.engine.discard(&repo.root, both, &trash).unwrap();
    assert_eq!(repo.read("a.ass"), "old");
    assert_eq!(*trashed.borrow(), [repo.root.join("new.ass")]);
    assert_eq!(repo.read("new.ass"), "mine");
}

#[test]
fn stage_all_leaves_media_out_and_large_files_are_found() {
    let repo = Repo::new();
    assert!(starter_gitignore().contains("*.mkv\n"));
    for name in ["ep01.ass", "ep01.MKV", "notes [1].txt", "op.flac"] {
        repo.write(name, "1234567890");
    }
    let all = repo.engine.stage_all(&repo.root).unwrap();
    assert_eq!(all.staged, ["ep01.ass", "notes [1].txt"]);
    assert_eq!(all.media_left_out, ["ep01.MKV", "op.flac"]);
    assert!(!repo.is_staged("ep01.MKV"));

    repo.write("notes [1].txt", "");
    let over = |limit| repo.engine.large_staged_files(&repo.root, limit).unwrap();
    assert!(over(LARGE_FILE_BYTES).is_empty() && over(10).is_empty());
    let large = |path: &str| LargeFile {
        path: path.to_owned(),
        bytes: 10,
    };
    assert_eq!(over(9), [large("ep01.ass"), large("notes [1].txt")]);

    if repo.engine.has_lfs(&repo.root) {
        repo.write("notes [1].txt", &"x".repeat(5000));
        repo.engine
            .stage_files(&repo.root, &["notes [1].txt"])
            .unwrap();
        assert_eq!(over(1000).len(), 1);
        repo.engine
            .track_with_lfs(&repo.root, "notes [1].txt")
            .unwrap();
        assert!(repo.is_staged("notes [1].txt") && repo.is_staged(".gitattributes"));
        assert!(over(1000).is_empty());
    }
}

#[test]
fn a_merge_asks_only_about_large_files_the_other_branch_does_not_have() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("ep01.ass", "base");
    repo.commit(&["ep01.ass"]);
    git.create_branch(root, "signs", None).unwrap();
    repo.write("ep01.ass", "ours");
    repo.commit(&["ep01.ass"]);
    git.switch_branch(root, "signs").unwrap();
    repo.write("ep01.ass", "theirs");
    repo.write("font.ttf", "1234567890");
    repo.commit(&["ep01.ass", "font.ttf"]);
    git.switch_branch(root, "main").unwrap();
    let stopped = git.merge(root, RefName::Branch("signs")).unwrap_err();
    assert_eq!(stopped.problem, VcsProblem::Conflict);

    repo.write("ep01.ass", "both");
    repo.write("logo.ttf", "1234567890");
    git.stage_files(root, &["ep01.ass", "logo.ttf"]).unwrap();
    let large = git.large_staged_files(root, 9).unwrap();
    let paths: Vec<&str> = large.iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["logo.ttf"]);
}

#[test]
fn a_leftover_index_lock_is_named_and_goes_only_while_it_is_the_one_asked_about() {
    let repo = Repo::new();
    repo.write("a.ass", "old");
    let lock = repo.root.join(".git/index.lock");
    assert_eq!(repo.engine.leftover_index_lock(&repo.root).unwrap(), None);
    fs::write(&lock, "").unwrap();

    let blocked = repo.engine.stage_files(&repo.root, &["a.ass"]).unwrap_err();
    assert_eq!(blocked.problem, VcsProblem::Locked);
    let mut asked = repo
        .engine
        .leftover_index_lock(&repo.root)
        .unwrap()
        .unwrap();

    let written = asked.written.take();
    let changed = repo.engine.remove_index_lock(&repo.root, &asked);
    assert_eq!(changed.unwrap_err().problem, VcsProblem::Locked);
    assert!(lock.exists());

    asked.written = written;
    repo.engine.remove_index_lock(&repo.root, &asked).unwrap();
    repo.engine.stage_files(&repo.root, &["a.ass"]).unwrap();
}

#[cfg(unix)]
#[test]
fn a_lock_our_own_git_may_hold_is_not_offered_for_removal() {
    use std::time::{Duration, Instant};

    let repo = Repo::new();
    repo.write("a.ass", "old");
    repo.engine.stage_files(&repo.root, &["a.ass"]).unwrap();
    let hook = repo.root.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let wait = "#!/bin/sh\ntouch started\ni=0\nwhile [ ! -f go ] && [ $i -lt 1000 ]; do sleep 0.01; i=$((i+1)); done\n";
    crate::write_script(&hook, wait);

    std::thread::scope(|scope| {
        let commit = scope.spawn(|| repo.engine.commit(&repo.root, "Work", false));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !repo.root.join("started").exists() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        fs::write(repo.root.join(".git/index.lock"), "").unwrap();
        let offered = repo.engine.leftover_index_lock(&repo.root).unwrap();
        fs::remove_file(repo.root.join(".git/index.lock")).unwrap();
        repo.write("go", "");
        commit.join().unwrap().unwrap();
        assert_eq!(offered, None);
    });
}

#[test]
fn an_untrusted_folder_refuses_every_guard_that_writes() {
    let mut repo = Repo::new();
    repo.write("a.ass", "mine");
    repo.engine.set_trust(TrustMode::Untrusted);
    let (engine, root) = (&repo.engine, repo.root.as_path());
    let trash = |_: &Path| -> io::Result<()> { panic!("the trash was used") };
    for refused in [
        engine.stage_all(root).map(drop),
        engine.discard(root, &["a.ass"], &trash),
        engine.add_to_gitignore(root, &["a.ass"]),
        engine.track_with_lfs(root, "a.ass"),
        engine.start_repository(root, Some("*.mkv\n")),
    ] {
        assert_eq!(refused.unwrap_err().problem, VcsProblem::Untrusted);
    }
    assert!(!root.join(".gitignore").exists());
    let staged = crate::git_command()
        .args(["ls-files"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(staged.stdout.is_empty());
}

/// A linked worktree keeps its index and refs outside its own folder.
#[test]
fn a_commit_made_elsewhere_reaches_the_watcher_of_a_linked_worktree() {
    let repo = Repo::new();
    repo.write("a.ass", "old");
    repo.commit(&["a.ass"]);
    let linked = repo.root.with_extension("linked");
    let git = |folder: &Path, args: &[&str]| {
        let done = crate::git_command()
            .args(args)
            .current_dir(folder)
            .status()
            .unwrap();
        assert!(done.success());
    };
    git(
        &repo.root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );

    let (changed, changes) = std::sync::mpsc::channel();
    let watcher = repo
        .engine
        .watch(&linked, move |_| changed.send(()).unwrap_or_default())
        .unwrap();
    git(
        &linked,
        &["commit", "-q", "--allow-empty", "-m", "Elsewhere"],
    );
    let told = changes.recv_timeout(std::time::Duration::from_secs(30));
    drop(watcher);
    fs::remove_dir_all(&linked).unwrap();
    assert_eq!(told, Ok(()));
}

#[test]
fn changes_put_away_for_a_switch_come_back_and_an_older_stash_stays() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("ep01.ass", "base");
    repo.write("ep02.ass", "base");
    repo.commit(&["ep01.ass", "ep02.ass"]);
    git.create_branch(root, "signs", None).unwrap();
    repo.write("ep02.ass", "older");
    git.stash_push(root, Some("Karaoke"), false).unwrap();

    let switch = |git: &GitEngine| git.switch_branch(root, "signs");
    let (done, stashed) = git.with_changes_stashed(root, "Before switching", switch);
    assert_eq!((done, stashed), (Ok(()), StashedWork::Nothing));

    repo.write("ep01.ass", "mine");
    let fail = |git: &GitEngine| git.switch_branch(root, "no-such-branch");
    let (done, stashed) = git.with_changes_stashed(root, "Before switching", fail);
    assert!(done.is_err());
    assert_eq!(stashed, StashedWork::PutBack(StagedAgain::Yes));
    assert_eq!(repo.read("ep01.ass"), "mine");
    let stashes = git.stashes(root).unwrap();
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].message.ends_with("Karaoke"));
}

#[test]
fn a_repository_inside_this_one_and_the_temporary_file_of_a_save_are_left_alone() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("ep01.ass", "base");
    repo.commit(&["ep01.ass"]);
    let inner = root.join("inner");
    fs::create_dir_all(&inner).unwrap();
    git.init(&inner, "main").unwrap();
    fs::write(inner.join("own.ass"), "own").unwrap();
    repo.write("ep01.ass", "edited");
    repo.write("new.txt", "new");
    repo.write(".ep01.ass.hikari-tmp-41-2", "half");

    let entries = git.status(root).unwrap().entries;
    let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["ep01.ass", "new.txt"]);
    assert_eq!(git.stage_all(root).unwrap().staged, paths);
    git.unstage_files(root, &paths).unwrap();
    let trashed = RefCell::new(Vec::new());
    let trash = |path: &Path| {
        trashed.borrow_mut().push(path.to_path_buf());
        Ok(())
    };
    let all = ["ep01.ass", "new.txt", "inner/"];
    git.discard(root, &all, &trash).unwrap();
    assert_eq!(*trashed.borrow(), [root.join("new.txt")]);
}

#[test]
fn what_stands_in_the_place_of_a_tracked_file_is_not_deleted() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    let tracked = ["fonts", "signs/a.ass", "typeset"];
    fs::create_dir(root.join("signs")).unwrap();
    for path in tracked {
        repo.write(path, "base");
    }
    repo.commit(&tracked);
    fs::remove_dir_all(root.join("signs")).unwrap();
    repo.write("signs", "own");
    fs::remove_file(root.join("fonts")).unwrap();
    fs::create_dir(root.join("fonts")).unwrap();
    repo.write("fonts/own.ttf", "own");
    let other = Repo::new();
    other.write("own.ass", "own");
    other.commit(&["own.ass"]);
    let inner = root.join("typeset");
    fs::remove_file(&inner).unwrap();
    fs::rename(&other.root, &inner).unwrap();

    let stashed = git.stash_push(root, None, false).unwrap_err();
    assert!(stashed.message.contains("stands in the place"));
    let trash = Repo::new();
    let move_away = |path: &Path| fs::rename(path, trash.root.join(path.file_name().unwrap()));
    let entries = git.status(root).unwrap().entries;
    let all: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    let kept = git.discard(root, &all, &move_away).unwrap_err();
    assert!(kept.message.contains("typeset"));
    assert_eq!(trash.read("fonts/own.ttf"), "own");
    assert_eq!(trash.read("signs"), "own");
    assert_eq!(repo.read("signs/a.ass"), "base");
    assert_eq!(git.log(&inner, None, 5).unwrap().len(), 1);

    assert!(git.stage_all(root).unwrap().staged.is_empty());
    let stashed = git.stash_push(root, None, false).unwrap_err();
    assert!(stashed.message.contains("typeset"));
    assert!(inner.join(".git").exists());
}

#[test]
fn a_commit_without_its_parent_or_a_branch_is_not_undone() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("a.txt", "one");
    repo.commit(&["a.txt"]);
    repo.git(&["tag", "v1"]);
    repo.write("a.txt", "two");
    repo.commit(&["a.txt"]);
    let copies = Repo::new();
    let shallow = copies.root.join("shallow");
    let url = format!("file://{}", root.display());
    repo.git(&[
        "clone",
        "-q",
        "--depth",
        "1",
        &url,
        shallow.to_str().unwrap(),
    ]);
    git.switch_to(root, RefName::Tag("v1")).unwrap();
    for place in [root, &shallow] {
        git.undo_last_commit(place).unwrap_err();
        assert_eq!(git.log(place, None, 5).unwrap().len(), 1);
    }
}

#[test]
fn what_was_staged_is_staged_again_after_a_switch() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("ep01.ass", "base\n");
    repo.commit(&["ep01.ass"]);
    git.create_branch(root, "signs", None).unwrap();
    repo.write("ep01.ass", "staged\n");
    git.stage_files(root, &["ep01.ass"]).unwrap();
    repo.write("ep01.ass", "staged\nedited\n");
    let switch = |git: &GitEngine| git.switch_branch(root, "signs");
    let (done, stashed) = git.with_changes_stashed(root, "Before switching", switch);
    let back = StashedWork::PutBack(StagedAgain::Yes);
    assert_eq!((done, stashed), (Ok(()), back));
    let entry = repo.entry("ep01.ass").unwrap();
    assert_eq!((entry.index_status, entry.worktree_status), ('M', 'M'));
    assert_eq!(repo.read("ep01.ass"), "staged\nedited\n");
}

#[test]
fn a_stash_names_its_changed_and_its_new_files() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("a.ass", "one\n");
    repo.commit(&["a.ass"]);
    repo.write("a.ass", "two\n");
    repo.write("new.ass", "new\n");
    repo.git(&["stash", "push", "-q", "--include-untracked"]);
    let stash = &git.stashes(root).unwrap()[0];
    let files = git.files_in_stash(root, &stash.commit).unwrap();
    let texts = files.iter().map(|(commit, file)| {
        let path = root.join(&file.path);
        let shown = git.show(&path.to_string_lossy(), commit).unwrap();
        (&*file.path, shown.text)
    });
    let expected = [("a.ass", "two\n"), ("new.ass", "new\n")];
    let expected = expected.map(|(path, text)| (path, text.to_owned()));
    assert_eq!(texts.collect::<Vec<_>>(), expected);
}

#[test]
fn a_stash_that_was_made_before_a_failure_is_told() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("ep01.ass", "base");
    repo.commit(&["ep01.ass"]);
    repo.write("ep01.ass", "mine");
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/attributes"), "*.ass filter=broken\n").unwrap();
    for (key, value) in [("clean", "cat"), ("smudge", "false"), ("required", "true")] {
        let key = format!("filter.broken.{key}");
        git.config_set_local(root, &key, value).unwrap();
    }
    let never = |_: &GitEngine| -> Result<(), _> { panic!("the changes weren't put away") };
    let (done, stashed) = git.with_changes_stashed(root, "Before switching", never);
    assert!(done.is_err());
    let is_told = matches!(stashed, StashedWork::StillStashed(_));
    assert!(is_told, "{stashed:?}");
    assert_eq!(git.stashes(root).unwrap().len(), 1);
}

#[test]
fn commits_that_no_branch_has_are_counted_before_leaving_them() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("a.txt", "one");
    repo.commit(&["a.txt"]);
    repo.git(&["tag", "v1"]);
    assert_eq!(git.commits_on_no_branch(root), Ok(0));
    git.switch_to(root, RefName::Tag("v1")).unwrap();
    assert_eq!(git.commits_on_no_branch(root), Ok(0));
    repo.write("a.txt", "two");
    repo.commit(&["a.txt"]);
    assert_eq!(git.commits_on_no_branch(root), Ok(1));
    git.create_branch(root, "kept", None).unwrap();
    assert_eq!(git.commits_on_no_branch(root), Ok(0));
}

#[test]
fn an_undone_commit_and_a_merge_go_back_exactly_or_not_at_all() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("a.txt", "one");
    repo.commit(&["a.txt"]);
    let first = git.head_place(root).unwrap();
    git.undo_last_commit(root).unwrap();
    let unborn = git.head_place(root).unwrap();
    assert_eq!(unborn.commit, None);
    let commit = first.commit.clone().unwrap();
    git.go_back(root, &unborn, &commit, FilesGoBack::No)
        .unwrap();
    assert_eq!(git.head_place(root).unwrap(), first);
    assert!(git.status(root).unwrap().entries.is_empty());

    repo.git(&["switch", "-q", "-c", "signs"]);
    repo.write("a.txt", "two");
    repo.commit(&["a.txt"]);
    repo.git(&["switch", "-q", "-"]);
    git.merge(root, RefName::Branch("signs")).unwrap();
    let merged = git.head_place(root).unwrap();

    repo.write("a.txt", "three");
    git.go_back(root, &merged, &commit, FilesGoBack::Yes)
        .unwrap_err();
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "three");
    repo.write("a.txt", "two");
    repo.write("b.txt", "staged");
    repo.git(&["add", "b.txt"]);
    let staged = git.go_back(root, &merged, &commit, FilesGoBack::Yes);
    assert_eq!(staged.unwrap_err().problem, VcsProblem::ChangedMeanwhile);
    repo.git(&["rm", "-q", "-f", "b.txt"]);
    let elsewhere = git.go_back(root, &first, &commit, FilesGoBack::Yes);
    assert_eq!(elsewhere.unwrap_err().problem, VcsProblem::ChangedMeanwhile);
    let resaved = fs::File::options().write(true).open(root.join("a.txt"));
    let later = SystemTime::now() + Duration::from_secs(60);
    resaved.unwrap().set_modified(later).unwrap();
    git.go_back(root, &merged, &commit, FilesGoBack::Yes)
        .unwrap();
    assert_eq!(git.head_place(root).unwrap(), first);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "one");
}

#[test]
fn undoing_and_unstaging_reach_the_first_commit_and_a_renamed_file() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("a.ass", "The same text in both names\n");
    repo.commit(&["a.ass"]);
    git.undo_last_commit(root).unwrap();
    assert_eq!(repo.entry("a.ass").unwrap().index_status, 'A');

    git.commit(root, "Again", false).unwrap();
    repo.git(&["mv", "a.ass", "b.ass"]);
    assert_eq!(repo.entry("b.ass").unwrap().index_status, 'R');
    git.unstage_files(root, &["b.ass"]).unwrap();
    assert_eq!(repo.entry("a.ass").unwrap().index_status, '.');
    assert_eq!(repo.entry("b.ass").unwrap().index_status, '?');
}

#[cfg(unix)]
#[test]
fn an_endless_gitattributes_is_not_read() {
    let repo = Repo::new();
    std::os::unix::fs::symlink("/dev/zero", repo.root.join(".gitattributes")).unwrap();
    let drivers = hikari_vcs::check_driver_setup(&repo.engine, &repo.root).unwrap();
    assert_eq!(drivers, hikari_vcs::DriverSetupStatus::NotConfigured);
}

#[test]
fn branch_names_are_refused_as_git_refuses_them() {
    for name in [
        "signs",
        "ep01/signs",
        "a.b",
        "a b",
        "a..b",
        ".a",
        "a/.b",
        "a.lock",
        "a.lock/b",
        "a.",
        "/a",
        "a/",
        "a//b",
        "-a",
        "a@{b",
        "a~",
        "a^",
        "a:b",
        "a?",
        "a*",
        "a[",
        "a\\b",
        "é",
        "HEAD",
    ] {
        let done = crate::git_command()
            .args(["check-ref-format", "--branch", name])
            .output()
            .unwrap();
        let refused = branch_name_problem(name, &[]).is_some();
        assert_eq!(refused, !done.status.success(), "{name}");
    }
}
