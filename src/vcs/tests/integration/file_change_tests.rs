use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_vcs::{
    ChangedPart, Compared, FileChange, FileVersion, GitEngine, HssChanges, MergeAnswer, TrustMode,
    VcsProblem, diff_ass, diff_text,
};

const EPISODE: &str = "\u{FEFF}[Script Info]\r\n; a comment\r\nTitle: One\r\n\r\n\
[Aegisub Project Garbage]\r\nScroll Position: 3\r\n\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,First\r\n\
; between the Lines\r\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Second\r\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Third";

struct TestRepo {
    folder: PathBuf,
    engine: GitEngine,
}

impl TestRepo {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("file-change-{}-{id}", std::process::id());
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir_all(&folder).unwrap();
        let mut engine = crate::engine();
        engine.set_trust(TrustMode::Trusted);
        engine.init(&folder, "main").unwrap();
        let repo = Self { folder, engine };
        for (key, value) in [
            ("user.name", "Ana"),
            ("user.email", "ana@example.com"),
            ("commit.gpgSign", "false"),
            ("core.autocrlf", "false"),
        ] {
            repo.git(&["config", key, value]);
        }
        repo
    }

    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut command = crate::git_command();
        let out = command.args(args).current_dir(&self.folder).output();
        let out = out.unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        out.stdout
    }

    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        fs::write(self.folder.join(path), contents).unwrap();
    }

    fn commit(&self, path: &str, contents: impl AsRef<[u8]>) {
        self.write(path, contents);
        self.engine.stage_files(&self.folder, &[path]).unwrap();
        self.engine.commit(&self.folder, "Change", false).unwrap();
    }

    fn change(&self, path: &str, compared: Compared) -> FileChange {
        let change = self.engine.file_change(&self.folder, path, None, compared);
        change.unwrap()
    }

    fn staged(&self, path: &str) -> String {
        String::from_utf8(self.git(&["show", &format!(":0:{path}")])).unwrap()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn texts(change: &FileChange) -> (&[u8], &[u8]) {
    match (&change.old, &change.new) {
        (FileVersion::Text(old), FileVersion::Text(new)) => (old, new),
        other => panic!("{other:?}"),
    }
}

/// The row of the Lines table that shows `text` on either side.
fn row_with(change: &FileChange, text: &str) -> usize {
    let (old, new) = texts(change);
    let rows = diff_ass(old, new).lines;
    let shows = |line: &Option<_>| {
        let line: &Option<hikari_vcs::AssLineSnapshot> = line;
        line.as_ref().is_some_and(|line| line.text == text)
    };
    let row = rows
        .iter()
        .position(|row| shows(&row.old_line) || shows(&row.new_line));
    row.unwrap()
}

#[test]
fn staging_unstaging_and_discarding_a_line_leave_every_other_byte_alone() {
    let repo = TestRepo::new();
    let (folder, engine) = (&repo.folder, &repo.engine);
    repo.commit("[v2],1.ass", EPISODE);
    repo.git(&["update-index", "--chmod=+x", "[v2],1.ass"]);
    let added = "Dialogue: 0,0:00:04.00,0:00:04.50,Sign,,0,0,0,,Added\r\n";
    let third = "Dialogue: 0,0:00:05.00";
    let edited = EPISODE
        .replace("Title: One", "Title: Two")
        .replace("First", "First, changed")
        .replace(third, &format!("{added}{third}"));
    let second = "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Second\r\n";
    let edited = edited.replace(second, "");
    repo.write("[v2],1.ass", &edited);

    let change = repo.change("[v2],1.ass", Compared::WorkingTree);
    let rows = ["First", "Added"].map(|text| row_with(&change, text));
    engine
        .stage_part(folder, &change, ChangedPart::Lines(&rows))
        .unwrap();
    let staged = EPISODE
        .replace("First", "First, changed")
        .replace(third, &format!("{added}{third}"));
    assert_eq!(repo.staged("[v2],1.ass"), staged);
    assert!(repo.git(&["ls-files", "-s"]).starts_with(b"100755 "));

    let change = repo.change("[v2],1.ass", Compared::Staged);
    let row = [row_with(&change, "Added")];
    engine
        .unstage_part(folder, &change, ChangedPart::Lines(&row))
        .unwrap();
    let staged = EPISODE.replace("First", "First, changed");
    assert_eq!(repo.staged("[v2],1.ass"), staged);

    let change = repo.change("[v2],1.ass", Compared::WorkingTree);
    let row = [row_with(&change, "Second")];
    engine
        .discard_part(folder, &change, ChangedPart::Lines(&row))
        .unwrap();
    let on_disk = fs::read_to_string(folder.join("[v2],1.ass")).unwrap();
    let with_second = edited.replace(added, &format!("{second}{added}"));
    assert_eq!(on_disk, with_second);
}

#[test]
fn an_hss_block_is_staged_unstaged_and_discarded_on_its_own() {
    let block = |id: &str, second: usize, text: &str| {
        format!("@{id} {second} {}\nstyle: Default\n> {text}\n", second + 1)
    };
    let (a, b) = (block("aaaaaaaa", 1, "One"), block("bbbbbbbb", 3, "Two"));
    let file = |a: &str, b: &str| format!("HikariSub Source 1\n\n{a}\n{b}");
    let changed = [&a, &b].map(|block| block.replace("> ", "> New "));
    let repo = TestRepo::new();
    let (folder, engine) = (&repo.folder, &repo.engine);
    repo.commit("ep01.hss", file(&a, &b));
    repo.write("ep01.hss", file(&changed[0], &changed[1]));

    let change = repo.change("ep01.hss", Compared::WorkingTree);
    let (old, new) = texts(&change);
    let changes = HssChanges::new(old, new).unwrap();
    let first = ChangedPart::Block(changes.of_line(0).unwrap());
    engine.stage_part(folder, &change, first).unwrap();
    assert_eq!(repo.staged("ep01.hss"), file(&changed[0], &b));

    let change = repo.change("ep01.hss", Compared::Staged);
    engine.unstage_part(folder, &change, first).unwrap();
    assert_eq!(repo.staged("ep01.hss"), file(&a, &b));

    let change = repo.change("ep01.hss", Compared::WorkingTree);
    engine.discard_part(folder, &change, first).unwrap();
    let on_disk = fs::read_to_string(folder.join("ep01.hss")).unwrap();
    assert_eq!(on_disk, file(&a, &changed[1]));
}

#[test]
fn a_part_is_refused_when_the_file_changed_the_folder_is_untrusted_or_the_fields_differ() {
    let mut repo = TestRepo::new();
    repo.commit("a.ass", EPISODE);
    repo.write("a.ass", EPISODE.replace("First", "Mine"));
    let shown = repo.change("a.ass", Compared::WorkingTree);
    let row = [row_with(&shown, "Mine")];
    let later = EPISODE.replace("First", "Later");
    repo.write("a.ass", &later);
    let part = ChangedPart::Lines(&row);
    for refused in [
        repo.engine.stage_part(&repo.folder, &shown, part),
        repo.engine.discard_part(&repo.folder, &shown, part),
    ] {
        assert_eq!(refused.unwrap_err().problem, VcsProblem::ChangedMeanwhile);
    }

    let shown = repo.change("a.ass", Compared::WorkingTree);
    repo.engine.set_trust(TrustMode::Untrusted);
    for refused in [
        repo.engine.stage_part(&repo.folder, &shown, part),
        repo.engine.discard_part(&repo.folder, &shown, part),
    ] {
        assert_eq!(refused.unwrap_err().problem, VcsProblem::Untrusted);
    }
    let on_disk = fs::read_to_string(repo.folder.join("a.ass")).unwrap();
    assert_eq!(on_disk, later);
    assert_eq!(repo.staged("a.ass"), EPISODE);

    repo.engine.set_trust(TrustMode::Trusted);
    repo.write("a.ass", later.replace("Layer, Start", "Marked, Start"));
    let shown = repo.change("a.ass", Compared::WorkingTree);
    let refused = repo.engine.stage_part(&repo.folder, &shown, part);
    assert_eq!(refused.unwrap_err().problem, VcsProblem::NotInParts);
}

#[test]
fn files_outside_the_repository_are_refused() {
    let repo = TestRepo::new();
    let absolute = repo.folder.join("a.ass").to_string_lossy().into_owned();
    let outside = ["../a.ass", "sub/../../a.ass", &absolute, ".git/config", ""];
    for (path, old_path) in outside
        .iter()
        .flat_map(|path| [(*path, None), ("a.ass", Some(*path))])
    {
        let compared = Compared::WorkingTree;
        let refused = repo
            .engine
            .file_change(&repo.folder, path, old_path, compared);
        assert_eq!(refused.unwrap_err().problem, VcsProblem::NoFile, "{path:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_folder_that_became_a_link_is_not_followed() {
    let (repo, elsewhere) = (TestRepo::new(), TestRepo::new());
    fs::create_dir(repo.folder.join("sub")).unwrap();
    repo.commit("sub/a.ass", EPISODE);
    let edited = EPISODE.replace("First", "Mine");
    repo.write("sub/a.ass", &edited);
    let shown = repo.change("sub/a.ass", Compared::WorkingTree);

    fs::remove_dir_all(repo.folder.join("sub")).unwrap();
    elsewhere.write("a.ass", &edited);
    std::os::unix::fs::symlink(&elsewhere.folder, repo.folder.join("sub")).unwrap();
    let row = [row_with(&shown, "Mine")];
    let part = ChangedPart::Lines(&row);
    let compared = Compared::WorkingTree;
    let read = repo
        .engine
        .file_change(&repo.folder, "sub/a.ass", None, compared);
    assert_eq!(read.unwrap_err().problem, VcsProblem::NoFile);
    let discarded = repo.engine.discard_part(&repo.folder, &shown, part);
    assert_eq!(discarded.unwrap_err().problem, VcsProblem::NoFile);
    let untouched = fs::read_to_string(elsewhere.folder.join("a.ass")).unwrap();
    assert_eq!(untouched, edited);
}

#[test]
fn line_endings_that_git_converts_are_no_change_and_hunks_are_stored_converted() {
    let repo = TestRepo::new();
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.commit("notes.txt", "one\r\ntwo\r\nthree\r\n");
    assert_eq!(repo.staged("notes.txt"), "one\ntwo\nthree\n");
    repo.write("notes.txt", "ONE\r\ntwo\r\nTHREE\r\n");
    let change = repo.change("notes.txt", Compared::WorkingTree);
    let (old, new) = texts(&change);
    let hunks = diff_text(old, new);
    assert_eq!(hunks.len(), 2);
    let part = ChangedPart::Hunks(&hunks[1..]);
    repo.engine.stage_part(&repo.folder, &change, part).unwrap();
    assert_eq!(repo.staged("notes.txt"), "one\ntwo\nTHREE\n");

    let change = repo.change("notes.txt", Compared::WorkingTree);
    let (old, new) = texts(&change);
    let hunks = diff_text(old, new);
    let part = ChangedPart::Hunks(&hunks);
    repo.engine
        .discard_part(&repo.folder, &change, part)
        .unwrap();
    let on_disk = fs::read(repo.folder.join("notes.txt")).unwrap();
    assert_eq!(on_disk, b"one\r\ntwo\r\nTHREE\r\n");

    repo.git(&["config", "core.autocrlf", "false"]);
    repo.commit("old.txt", "one\r\ntwo\r\nthree\r\n");
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("old.txt", "ONE\r\ntwo\r\nTHREE\r\n");
    let change = repo.change("old.txt", Compared::WorkingTree);
    let (old, new) = texts(&change);
    let hunks = diff_text(old, new);
    let part = ChangedPart::Hunks(&hunks[1..]);
    repo.engine.stage_part(&repo.folder, &change, part).unwrap();
    assert_eq!(repo.staged("old.txt"), "one\r\ntwo\r\nTHREE\r\n");
}

#[test]
fn a_finished_merge_is_staged_and_on_disk_unless_the_file_changed() {
    let repo = TestRepo::new();
    let (folder, engine) = (&repo.folder, &repo.engine);
    repo.commit("[v2] ep01.ass", EPISODE);
    repo.git(&["switch", "-q", "-c", "side"]);
    let theirs = EPISODE
        .replace("First", "Theirs")
        .replace("Third", "Third, too");
    repo.commit("[v2] ep01.ass", &theirs);
    repo.git(&["switch", "-q", "main"]);
    repo.commit("[v2] ep01.ass", EPISODE.replace("First", "Yours"));
    let merged = engine.merge(folder, hikari_vcs::RefName::Branch("side"));
    assert_eq!(merged.unwrap_err().problem, VcsProblem::Conflict);

    let merge = engine.open_merge(folder, "[v2] ep01.ass").unwrap().unwrap();
    assert_eq!((merge.conflicts.len(), merge.merged_alone), (1, 1));
    let result = merge.result(&[MergeAnswer::Theirs]).unwrap();
    let with_markers = fs::read(folder.join("[v2] ep01.ass")).unwrap();
    let shown = repo.change("[v2] ep01.ass", Compared::Unmerged);
    let yours = EPISODE.replace("First", "Yours");
    assert_eq!(texts(&shown), (yours.as_bytes(), &*with_markers));
    let hunks = diff_text(yours.as_bytes(), &with_markers);
    let part = ChangedPart::Hunks(&hunks);
    engine.stage_part(folder, &shown, part).unwrap_err();
    assert!(engine.looks_unmerged(folder, "[v2] ep01.ass"));
    repo.write("[v2] ep01.ass", "written by hand");
    let refused = engine.finish_merge(folder, &merge, &result).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile);

    repo.write("[v2] ep01.ass", with_markers);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let allow = |mode| fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o555);
        if fs::write(folder.join("root.txt"), "").is_err() {
            engine.finish_merge(folder, &merge, &result).unwrap_err();
        }
        allow(0o755);
        let again = engine.open_merge(folder, "[v2] ep01.ass").unwrap().unwrap();
        assert!(
            again.is_same_conflict_as(&merge) && engine.looks_unmerged(folder, "[v2] ep01.ass")
        );
    }
    engine.finish_merge(folder, &merge, &result).unwrap();
    assert_eq!(repo.staged("[v2] ep01.ass"), theirs);
    let on_disk = fs::read_to_string(folder.join("[v2] ep01.ass")).unwrap();
    assert_eq!(on_disk, theirs);
    assert!(
        engine
            .open_merge(folder, "[v2] ep01.ass")
            .unwrap()
            .is_none()
    );
}

#[test]
fn each_side_says_what_it_holds() {
    let repo = TestRepo::new();
    repo.commit("a.txt", "one\n");
    let first = String::from_utf8(repo.git(&["rev-parse", "HEAD"])).unwrap();
    let first = first.trim().to_owned();
    let of_first = repo.change("a.txt", Compared::Commit(first.clone()));
    assert_eq!(of_first.old, FileVersion::Missing);
    assert_eq!(texts_of_new(&of_first), b"one\n");

    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 987654321\n";
    repo.commit("ep01.mkv", pointer);
    repo.write("ep01.mkv", b"\x1aE\xdf\xa3\0\0");
    let video = repo.change("ep01.mkv", Compared::WorkingTree);
    assert_eq!(video.old, FileVersion::Binary { size: 987_654_321 });
    assert_eq!(video.new, FileVersion::Binary { size: 6 });

    repo.git(&["mv", "a.txt", "b.txt"]);
    let staged = Compared::Staged;
    let renamed = repo
        .engine
        .file_change(&repo.folder, "b.txt", Some("a.txt"), staged);
    let renamed = renamed.unwrap();
    assert_eq!(texts(&renamed), (&b"one\n"[..], &b"one\n"[..]));

    let (base, head) = (first, "HEAD".to_owned());
    let between = repo.change("ep01.mkv", Compared::Between { base, head });
    assert_eq!(between.old, FileVersion::Missing);
}

fn texts_of_new(change: &FileChange) -> &[u8] {
    match &change.new {
        FileVersion::Text(new) => new,
        other => panic!("{other:?}"),
    }
}
