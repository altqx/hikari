use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hikari_seams::{RowMarkKind, RowMarksStore};
use hikari_subtitle::LineId;
use hikari_vcs::{
    ChangeKind, ConflictResolution, DriverSetupStatus, GitEngine, HeaderResolution, LineDiffKind,
    LineField, TextDiffKind, TrustMode, VCS_ROW_MARKS_SOURCE, VcsPort, build_patched_ass,
    check_driver_setup, diff_ass, diff_ass_text, find_git_executable, format_ass_diff_for_terminal,
    install_gitattributes_and_drivers, merge_ass_three_way, publish_vcs_row_marks,
    run_git_diff_driver, run_git_merge_driver, trace_line_history,
};

const BASE_ASS: &str = "\
[Script Info]
Title: Episode 01
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1
Style: Sign,Arial,36,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello world!
Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,{\\i1}Good{\\i0} morning.
Dialogue: 0,0:00:07.00,0:00:09.00,Sign,,0,0,0,,Keep this line.
";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-vcs-diff-{tag}-{}-{id}", std::process::id()));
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

fn configure_identity(repo: &Path) {
    let git = find_git_executable(None, None).expect("git");
    for (k, v) in [
        ("user.name", "Ana"),
        ("user.email", "ana@example.com"),
        ("commit.gpgSign", "false"),
    ] {
        assert!(
            Command::new(&git)
                .args(["config", k, v])
                .current_dir(repo)
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
fn q875_diff_pairs_changed_lines_at_two_of_four_fields_and_diffs_headers_and_styles() {
    let edited = "\
[Script Info]
Title: Episode 01 Rev 2
PlayResX: 1920
PlayResY: 1080
WrapStyle: 2

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,52,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1
Style: Sign,Arial,36,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello brave world!
Dialogue: 0,0:00:10.00,0:00:12.00,Sign,,0,0,0,,Totally different line.
Dialogue: 0,0:00:07.00,0:00:09.00,Sign,,0,0,0,,Keep this line.
";
    let diff = diff_ass(BASE_ASS.as_bytes(), edited.as_bytes());
    assert!(diff.has_changes());

    assert!(diff.properties.iter().any(|p| {
        p.key == "Title"
            && p.kind == ChangeKind::Changed
            && p.old_value.as_deref() == Some("Episode 01")
            && p.new_value.as_deref() == Some("Episode 01 Rev 2")
    }));
    assert!(
        diff.properties
            .iter()
            .any(|p| p.key == "WrapStyle" && p.kind == ChangeKind::Added)
    );

    assert_eq!(diff.styles.len(), 1);
    assert_eq!(diff.styles[0].name, "Default");
    assert_eq!(diff.styles[0].kind, ChangeKind::Changed);
    assert_eq!(diff.styles[0].changed_fields.len(), 1);
    assert_eq!(diff.styles[0].changed_fields[0].field, "Fontsize");
    assert_eq!(diff.styles[0].changed_fields[0].old_value, "48");
    assert_eq!(diff.styles[0].changed_fields[0].new_value, "52");

    assert_eq!(diff.lines[0].kind, LineDiffKind::Changed);
    assert_eq!(diff.lines[0].changed_fields, vec![LineField::Text]);
    assert!(
        diff.lines[0]
            .text_spans
            .iter()
            .any(|s| s.kind == TextDiffKind::Added && s.text.contains("brave"))
    );

    assert_eq!(diff.lines[1].kind, LineDiffKind::Removed);
    assert_eq!(diff.lines[2].kind, LineDiffKind::Added);
    assert_eq!(diff.lines[3].kind, LineDiffKind::Unchanged);
}

#[test]
fn inline_text_diff_treats_override_blocks_as_atomic_units() {
    let spans = diff_ass_text(
        "{\\pos(100,200)\\fs40}Hello old world",
        "{\\pos(120,200)\\fs40}Hello new world",
    );
    assert!(
        spans
            .iter()
            .any(|s| { s.kind == TextDiffKind::Removed && s.text == "{\\pos(100,200)\\fs40}" })
    );
    assert!(
        spans
            .iter()
            .any(|s| { s.kind == TextDiffKind::Added && s.text == "{\\pos(120,200)\\fs40}" })
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind == TextDiffKind::Removed && s.text == "old")
    );
    assert!(
        spans
            .iter()
            .any(|s| s.kind == TextDiffKind::Added && s.text == "new")
    );
}

#[test]
fn partial_line_staging_builds_blob_and_stages_one_line_via_git_engine() {
    let tmp = TempDir::new("partial");
    let repo = tmp.path.join("repo");
    fs::create_dir_all(&repo).unwrap();

    let mut engine = GitEngine::new();
    engine.set_trust(TrustMode::Trusted);
    engine.init(&repo, "main").unwrap();
    configure_identity(&repo);

    let file = repo.join("ep01.ass");
    fs::write(&file, BASE_ASS).unwrap();
    engine.stage_files(&repo, &["ep01.ass"]).unwrap();
    engine.commit(&repo, "Initial", false).unwrap();

    let working = BASE_ASS
        .replace("Hello world!", "Hello staged!")
        .replace("Keep this line.", "Keep unstaged!");
    fs::write(&file, &working).unwrap();

    let diff = diff_ass(BASE_ASS.as_bytes(), working.as_bytes());
    let changed_rows = diff.changed_line_indices();
    assert_eq!(changed_rows.len(), 2);

    let patched = build_patched_ass(BASE_ASS.as_bytes(), working.as_bytes(), &[changed_rows[0]]);
    let patched_text = String::from_utf8(patched.clone()).unwrap();
    assert!(patched_text.contains("Hello staged!"));
    assert!(patched_text.contains("Keep this line."));
    assert!(!patched_text.contains("Keep unstaged!"));

    engine
        .stage_blob(&repo, "ep01.ass", "100644", &patched)
        .unwrap();
    engine
        .commit(&repo, "Stage first line only", false)
        .unwrap();

    let head = engine.show(&file.to_string_lossy(), "HEAD").unwrap();
    assert!(head.text.contains("Hello staged!"));
    assert!(head.text.contains("Keep this line."));
    let status = engine.status(&repo).unwrap();
    assert_eq!(status.entries.len(), 1);
    assert_eq!(status.entries[0].index_status, '.');
    assert_eq!(status.entries[0].worktree_status, 'M');
}

#[test]
fn vcs_row_marks_project_onto_live_line_ids_and_publish_to_store() {
    let edited = "\
[Script Info]
Title: Episode 01

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello edited!
Dialogue: 0,0:00:07.00,0:00:09.00,Sign,,0,0,0,,Keep this line.
Dialogue: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,Brand new line.
";
    let diff = diff_ass(BASE_ASS.as_bytes(), edited.as_bytes());
    let live_ids = [LineId(10), LineId(20), LineId(30)];
    let mut store = RowMarksStore::new();
    let proj = publish_vcs_row_marks(&mut store, &diff, &live_ids);

    assert_eq!(proj.removed_anchors.len(), 1);
    assert_eq!(proj.removed_anchors[0].anchor_line, Some(LineId(20)));
    assert_eq!(proj.removed_anchors[0].removed_count, 1);

    let snap = store.snapshot();
    assert_eq!(snap.for_line(LineId(10))[0].kind, RowMarkKind::Changed);
    assert_eq!(snap.for_line(LineId(20))[0].kind, RowMarkKind::Removed);
    assert_eq!(snap.for_line(LineId(30))[0].kind, RowMarkKind::Added);

    store.clear_source(VCS_ROW_MARKS_SOURCE);
    assert!(store.snapshot().is_empty());
}

#[test]
fn three_way_merge_auto_merges_disjoint_and_reports_and_resolves_conflicts() {
    let ours_clean = BASE_ASS
        .replace("Title: Episode 01", "Title: Episode 01 (Ours)")
        .replace("Hello world!", "Hello from ours!");
    let theirs_clean = BASE_ASS.replace("Keep this line.", "Keep this line (theirs).");

    let clean = merge_ass_three_way(
        BASE_ASS.as_bytes(),
        ours_clean.as_bytes(),
        theirs_clean.as_bytes(),
    );
    assert!(clean.is_clean());
    assert_eq!(clean.auto_merged_headers, 1);
    assert_eq!(clean.auto_merged_lines, 2);
    let rendered = String::from_utf8(clean.render_resolved(&[], &[]).unwrap()).unwrap();
    assert!(rendered.contains("Title: Episode 01 (Ours)"));
    assert!(rendered.contains("Hello from ours!"));
    assert!(rendered.contains("Keep this line (theirs)."));

    let ours_conf = BASE_ASS
        .replace("Title: Episode 01", "Title: Ours Title")
        .replace("Hello world!", "Hello A!");
    let theirs_conf = BASE_ASS
        .replace("Title: Episode 01", "Title: Theirs Title")
        .replace("Hello world!", "Hello B!");

    let conflicted = merge_ass_three_way(
        BASE_ASS.as_bytes(),
        ours_conf.as_bytes(),
        theirs_conf.as_bytes(),
    );
    assert!(!conflicted.is_clean());
    assert_eq!(conflicted.header_conflicts.len(), 1);
    assert_eq!(conflicted.line_conflicts.len(), 1);

    let marked =
        String::from_utf8(conflicted.render_with_conflict_markers("ours", "theirs", 7)).unwrap();
    assert!(marked.contains("<<<<<<< ours"));
    assert!(marked.contains("Title: Ours Title"));
    assert!(marked.contains("Title: Theirs Title"));
    assert!(marked.contains("Hello A!"));
    assert!(marked.contains("Hello B!"));
    assert!(marked.contains(">>>>>>> theirs"));

    let resolved = String::from_utf8(
        conflicted
            .render_resolved(
                &[ConflictResolution::TakeBoth],
                &[HeaderResolution::TakeTheirs],
            )
            .unwrap(),
    )
    .unwrap();
    assert!(resolved.contains("Title: Theirs Title"));
    assert!(resolved.contains("Hello A!"));
    assert!(resolved.contains("Hello B!"));
}

#[test]
fn git_merge_and_diff_drivers_and_repository_setup_work_end_to_end() {
    let tmp = TempDir::new("drivers");
    let base_p = tmp.path.join("base.ass");
    let ours_p = tmp.path.join("ours.ass");
    let theirs_p = tmp.path.join("theirs.ass");
    fs::write(&base_p, BASE_ASS).unwrap();
    fs::write(&ours_p, BASE_ASS.replace("Hello world!", "Hello ours!")).unwrap();
    fs::write(
        &theirs_p,
        BASE_ASS.replace("Keep this line.", "Keep theirs!"),
    )
    .unwrap();

    let clean = run_git_merge_driver(&base_p, &ours_p, &theirs_p, 7, "ours", "theirs").unwrap();
    assert!(clean);
    let merged = fs::read_to_string(&ours_p).unwrap();
    assert!(merged.contains("Hello ours!"));
    assert!(merged.contains("Keep theirs!"));

    let diff_text = run_git_diff_driver(&base_p, &ours_p).unwrap();
    assert!(diff_text.contains("Hello ours!"));
    assert!(diff_text.contains("Keep theirs!"));
    assert!(!format_ass_diff_for_terminal(BASE_ASS.as_bytes(), BASE_ASS.as_bytes()).contains('~'));

    let repo = tmp.path.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let mut engine = GitEngine::new();
    engine.set_trust(TrustMode::Trusted);
    engine.init(&repo, "main").unwrap();
    configure_identity(&repo);

    assert_eq!(
        check_driver_setup(&engine, &repo).unwrap(),
        DriverSetupStatus::NotConfigured
    );

    let fake_exe = tmp.path.join("hikarisub-fake");
    fs::write(&fake_exe, b"bin").unwrap();
    install_gitattributes_and_drivers(&engine, &repo, &fake_exe, &|_| false).unwrap();
    assert_eq!(
        check_driver_setup(&engine, &repo).unwrap(),
        DriverSetupStatus::Configured
    );

    let log = engine.log(&repo, None, 5).unwrap();
    assert_eq!(log[0].summary, "Merge subtitle files with HikariSub");

    fs::remove_file(&fake_exe).unwrap();
    assert!(matches!(
        check_driver_setup(&engine, &repo).unwrap(),
        DriverSetupStatus::NeedsLocalConfig { .. }
    ));
}

#[test]
fn line_history_traces_edits_across_commits_and_renames() {
    let tmp = TempDir::new("history");
    let repo = tmp.path.join("repo");
    fs::create_dir_all(&repo).unwrap();

    let mut engine = GitEngine::new();
    engine.set_trust(TrustMode::Trusted);
    engine.init(&repo, "main").unwrap();
    configure_identity(&repo);

    let p1 = repo.join("draft.ass");
    fs::write(&p1, BASE_ASS).unwrap();
    engine.stage_files(&repo, &["draft.ass"]).unwrap();
    engine.commit(&repo, "Add draft", false).unwrap();

    let v2 = BASE_ASS.replace("Hello world!", "Hello v2!");
    fs::write(&p1, &v2).unwrap();
    engine.stage_files(&repo, &["draft.ass"]).unwrap();
    engine.commit(&repo, "Edit line 1", false).unwrap();

    let p2 = repo.join("ep01.ass");
    fs::rename(&p1, &p2).unwrap();
    let v3 = v2.replace("Hello v2!", "Hello v3!");
    fs::write(&p2, &v3).unwrap();
    engine
        .stage_files(&repo, &["draft.ass", "ep01.ass"])
        .unwrap();
    engine
        .commit(&repo, "Rename and polish line 1", false)
        .unwrap();

    let hist = trace_line_history(&engine, &repo, "ep01.ass", v3.as_bytes(), 0, 20).unwrap();
    assert!(!hist.uncommitted);
    assert_eq!(hist.entries.len(), 3);
    assert_eq!(hist.entries[0].summary, "Rename and polish line 1");
    assert_eq!(hist.entries[0].changed_fields, vec![LineField::Text]);
    assert_eq!(hist.entries[1].summary, "Edit line 1");
    assert_eq!(hist.entries[2].summary, "Add draft");
    assert!(hist.entries[2].before.is_none());

    let uncommitted_work = v3.replace("Hello v3!", "Hello uncommitted!");
    let hist_dirty = trace_line_history(
        &engine,
        &repo,
        "ep01.ass",
        uncommitted_work.as_bytes(),
        0,
        20,
    )
    .unwrap();
    assert!(hist_dirty.uncommitted);
    assert_eq!(hist_dirty.entries.len(), 3);
}

#[test]
fn fifty_thousand_line_diff_finishes_in_near_linear_time() {
    let mut old = String::from(
        "[Script Info]\nTitle: Perf\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    let mut new = old.clone();
    for i in 0..50_000usize {
        let sec = i % 60;
        let min = (i / 60) % 60;
        let hr = i / 3600;
        let line = format!(
            "Dialogue: 0,{hr}:{min:02}:{sec:02}.00,{hr}:{min:02}:{sec:02}.50,Default,,0,0,0,,Line number {i}\n"
        );
        old.push_str(&line);
        if i % 5000 == 123 {
            new.push_str(&format!(
                "Dialogue: 0,{hr}:{min:02}:{sec:02}.00,{hr}:{min:02}:{sec:02}.50,Default,,0,0,0,,Edited line {i}\n"
            ));
        } else {
            new.push_str(&line);
        }
    }

    let start = Instant::now();
    let diff = diff_ass(old.as_bytes(), new.as_bytes());
    let elapsed = start.elapsed();

    let changed = diff
        .lines
        .iter()
        .filter(|r| r.kind == LineDiffKind::Changed)
        .count();
    assert_eq!(changed, 10);
    assert!(
        elapsed.as_secs() < 5,
        "50k-line ASS diff took too long: {elapsed:?}"
    );
}
