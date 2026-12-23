use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hikari_vcs::{
    ChangeKind, DriverSetupStatus, GitEngine, LineDiffKind, LineField, TextDiffKind, TrustMode,
    check_driver_setup, diff_ass, diff_ass_text, find_git_executable, format_ass_diff_for_terminal,
    install_gitattributes_and_drivers, run_git_diff_driver, run_git_merge_driver,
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

    let diff = |old: &Path, new: &Path| run_git_diff_driver("ep01.ass", old, new).unwrap();
    let diff_text = diff(&base_p, &ours_p);
    assert!(diff_text.starts_with("--- a/ep01.ass\n+++ b/ep01.ass\n"));
    assert!(diff_text.contains("Hello ours!"));
    assert!(diff_text.contains("Keep theirs!"));
    assert!(!format_ass_diff_for_terminal(BASE_ASS.as_bytes(), BASE_ASS.as_bytes()).contains('~'));

    let commented = tmp.path.join("commented.ass");
    fs::write(&commented, format!("; checked\n{BASE_ASS}")).unwrap();
    assert!(diff(&base_p, &commented).contains("+ ; checked\n"));
    let hss = |file: &str, text: &str| {
        let path = tmp.path.join(file);
        let line = format!("@k3m5x2qa 0:01.00 0:02.00\nstyle: Default\n> {text}\n");
        fs::write(&path, format!("HikariSub Source 1\n\n{line}")).unwrap();
        path
    };
    let diff_text = diff(&hss("old.hss", "Hello"), &hss("new.hss", "Goodbye"));
    assert!(diff_text.contains("Goodbye"), "{diff_text}");
    assert!(diff(Path::new("/dev/null"), &ours_p).contains("+ #1"));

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

    let fake_exe = tmp.path.join("100% $fake");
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

    let git = |args: &[&str]| {
        let mut git = Command::new(find_git_executable(None, None).unwrap());
        let out = git.args(args).current_dir(&repo).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let write = |text: &str| fs::write(repo.join("ep01.ass"), text).unwrap();
    let commit = |text: &str| {
        write(text);
        git(&["add", "ep01.ass"]);
        git(&["commit", "-q", "-m", "Edit"]);
    };
    commit("one\n2\n3\n4\n5\nsix\n");
    git(&["switch", "-q", "-c", "side"]);
    commit("theirs\n2\n3\n4\n5\nSIX\n");
    git(&["switch", "-q", "main"]);
    commit("ours\n2\n3\n4\n5\nsix\n");
    git(&["merge", "side"]);
    let merged = fs::read_to_string(repo.join("ep01.ass")).unwrap();
    assert!(merged.starts_with("<<<<<<< ours\n") && merged.ends_with("SIX\n"));
    git(&["merge", "--abort"]);
    write("new\n2\n3\n4\n5\nsix\n");
    assert!(git(&["diff"]).contains("+new"));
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
