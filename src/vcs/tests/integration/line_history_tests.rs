use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_ass::load_ass;
use hikari_subtitle::Document;
use hikari_vcs::{AskedLine, GitWork, HistoryEnd, LineChange, LineField, LineHistory, WorkAround};

struct TestRepo(PathBuf);

impl TestRepo {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("line-history-{}-{id}", std::process::id());
        let repo = Self(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name));
        fs::create_dir_all(&repo.0).unwrap();
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let settings = [
            "user.name=Ana",
            "user.email=ana@example.com",
            "commit.gpgSign=false",
            "core.autocrlf=false",
        ];
        let mut command = crate::git_command();
        for setting in settings {
            command.args(["-c", setting]);
        }
        let out = command.args(args).current_dir(&self.0).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    fn commit(&self, path: &str, contents: &str, summary: &str) {
        fs::write(self.0.join(path), contents).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", summary]);
    }

    fn history(&self, path: &str, shown: &str, line: usize) -> LineHistory {
        let engine = crate::engine();
        let history = engine.line_history(&self.0, path, shown.as_bytes(), line, 20);
        history.unwrap()
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn episode(texts: &[&str]) -> String {
    let mut file = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, \
        Effect, Text\n"
        .to_owned();
    for text in texts {
        let second = text.bytes().next().unwrap() % 10;
        file +=
            &format!("Dialogue: 0,0:00:0{second}.00,0:00:0{second}.50,Default,,0,0,0,,{text}\n");
    }
    file
}

fn summaries(history: &LineHistory) -> Vec<&str> {
    let entries = history.entries.iter();
    entries.map(|entry| &*entry.commit.summary).collect()
}

#[test]
fn a_line_is_followed_through_merged_branches_moves_and_renames() {
    let repo = TestRepo::new();
    repo.commit("draft.ass", &episode(&["d", "e", "f"]), "Create");
    repo.git(&["switch", "-q", "-c", "side"]);
    repo.commit("draft.ass", &episode(&["d2", "e", "f"]), "Edit d");
    repo.commit("notes.txt", "x", "Something else");
    repo.git(&["switch", "-q", "main"]);
    repo.commit("draft.ass", &episode(&["d", "e", "f2"]), "Edit f");
    repo.git(&["merge", "-q", "-m", "Merge side", "side"]);
    repo.git(&["mv", "draft.ass", "[v2] ep01.ass"]);
    let moved = episode(&["a", "d2", "e", "f2"]);
    repo.commit("[v2] ep01.ass", &moved, "Rename and add a");

    let shown = moved.replace("e\n", "e, not committed\n");
    let of = |line| repo.history("[v2] ep01.ass", &shown, line);
    let (a, d, e, f) = (of(0), of(1), of(2), of(3));
    assert_eq!(summaries(&a), ["Rename and add a"]);
    assert_eq!(a.end, HistoryEnd::NotFoundBefore);
    assert_eq!(summaries(&d), ["Edit d", "Create"]);
    assert_eq!(d.entries[0].change, LineChange::Ass(vec![LineField::Text]));
    assert_eq!((&*d.entries[0].path, d.entries[0].line), ("draft.ass", 0));
    assert_eq!(d.entries[0].before.as_ref().unwrap().text, "d");
    assert_eq!(
        (&d.entries[1].before, d.end),
        (&None, HistoryEnd::FileCreated)
    );
    assert_eq!((e.uncommitted, summaries(&e)), (true, vec!["Create"]));
    assert_eq!(
        (f.uncommitted, summaries(&f)),
        (false, vec!["Edit f", "Create"])
    );

    let open = Document::new(load_ass(shown.as_bytes()).document);
    let of_open = crate::engine()
        .line_history_of_document(&repo.0, "[v2] ep01.ass", &open, 1, 20)
        .unwrap();
    assert_eq!(of_open, d);

    let asked = AskedLine {
        path: "[v2] ep01.ass".to_owned(),
        document: open,
        line: 1,
    };
    let around = WorkAround {
        line: Some(asked),
        is_kept_back: &|path| path == "draft.ass",
        trash: &|_| Ok(()),
    };
    let told = GitWork::LineHistory { limit: None }
        .run(&crate::engine(), &repo.0, around)
        .unwrap();
    assert_eq!(told["end"], "kept_from_ai");
    assert!(!told.to_string().contains("draft"));
}

#[test]
fn the_history_a_thread_reads_ends_where_the_file_had_a_name_kept_from_ai() {
    let repo = TestRepo::new();
    repo.commit("open.ass", &episode(&["d", "e", "f"]), "Create");
    repo.git(&["mv", "open.ass", "kept.ass"]);
    repo.commit("kept.ass", &episode(&["d", "e", "f"]), "Move away");
    let before_move = episode(&["d", "e unseen", "f"]);
    repo.commit("kept.ass", &before_move, "Edit e");
    repo.git(&["mv", "kept.ass", "ep01.ass"]);
    let shown = episode(&["d", "e seen", "f"]);
    repo.commit("ep01.ass", &shown, "Move back and edit e");

    let told_of = |line| {
        let around = WorkAround {
            line: Some(AskedLine {
                path: "ep01.ass".to_owned(),
                document: Document::new(load_ass(shown.as_bytes()).document),
                line,
            }),
            is_kept_back: &|path| path == "kept.ass",
            trash: &|_| Ok(()),
        };
        let asked = GitWork::LineHistory { limit: None };
        asked.run(&crate::engine(), &repo.0, around).unwrap()
    };
    let told = told_of(1);
    let entries = told["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["summary"], "Move back and edit e");
    assert!(entries[0].get("before").is_none());
    assert_eq!(told["end"], "kept_from_ai");
    assert!(!told.to_string().contains("unseen"));
}

#[test]
fn a_line_added_to_an_empty_committed_file_is_not_committed_yet() {
    let repo = TestRepo::new();
    repo.commit("ep01.ass", "", "Create");
    let open = Document::new(load_ass(episode(&["a"]).as_bytes()).document);
    let history = crate::engine()
        .line_history_of_document(&repo.0, "ep01.ass", &open, 0, 20)
        .unwrap();
    assert!(history.uncommitted);
    assert_eq!(history.entries, []);
    assert_eq!(history.end, HistoryEnd::NotFoundBefore);
}

#[test]
fn a_line_is_followed_by_id_in_hss_and_through_its_conversion() {
    let repo = TestRepo::new();
    repo.commit("ep01.ass", &episode(&["d", "e"]), "Create");
    repo.commit("ep01.ass", &episode(&["d", "e2"]), "Edit e");
    let line = |id: &str, second: u32, text: &str| {
        format!("@{id} {second} {second}.5\nstyle: Default\n> {text}\n\n")
    };
    let header = "HikariSub Source 1\n\n";
    let converted = format!(
        "{header}{}{}",
        line("aaaaaaaa", 0, "d"),
        line("bbbbbbbb", 1, "e2")
    );
    fs::remove_file(repo.0.join("ep01.ass")).unwrap();
    repo.commit("ep01.hss", &converted, "Convert");
    let edited = format!(
        "{header}{}{}",
        line("bbbbbbbb", 7, "all new"),
        line("aaaaaaaa", 0, "d")
    );
    repo.commit("ep01.hss", &edited, "Rewrite and move e");

    let history = repo.history("ep01.hss", &edited, 0);
    assert!(!history.uncommitted);
    let summaries = summaries(&history);
    assert_eq!(
        summaries,
        ["Rewrite and move e", "Convert", "Edit e", "Create"]
    );
    let LineChange::Hss(fields) = &history.entries[0].change else {
        panic!("{:?}", history.entries[0]);
    };
    let mut texts = fields.iter().map(|field| (&field.old, &field.new));
    assert!(texts.any(|text| text == (&Some("e2".to_owned()), &Some("all new".to_owned()))));
    let converted_from = history.entries[1].converted_from();
    assert_eq!(converted_from, Some("ep01.ass"));
}

#[test]
fn a_shallow_clone_blames_no_commit_for_what_it_cant_know() {
    let repo = TestRepo::new();
    repo.commit("ep01.ass", &episode(&["d", "e"]), "Create");
    let edited = episode(&["d", "e2"]);
    repo.commit("ep01.ass", &edited, "Edit e");
    repo.commit("notes.txt", "x", "Something else");
    let clone = TestRepo::new();
    let source = format!("file://{}", repo.0.to_string_lossy().replace('\\', "/"));
    clone.git(&["fetch", "-q", "--depth=1", &source, "main"]);
    clone.git(&["reset", "-q", "--hard", "FETCH_HEAD"]);

    let history = clone.history("ep01.ass", &edited, 1);
    assert_eq!(history.entries, []);
    assert_eq!(history.end, HistoryEnd::ShallowClone);
}
