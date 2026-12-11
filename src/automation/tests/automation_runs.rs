#![forbid(unsafe_code)]

use hikari_automation::{AutomationRunLines, AutomationRuns, RunLineLevel, RunTimestamp};
use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

static RUN_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = RUN_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-auto-runs-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// parity: AutomationRunsTests::outputContinuesTheOpenLine
#[test]
fn output_continues_the_open_line() {
    let now = Rc::new(Cell::new(0i64));
    let now_c = now.clone();
    let mut runs = AutomationRuns::new();
    runs.set_clock(move || now_c.get());

    let id = runs.begin("Macro", "a.lua", "e.ass");
    let mut lines = AutomationRunLines::new();
    lines.set_run(&runs, id);

    if let Some(delta) = runs.append(id, "one", RunLineLevel::Debug(2)) {
        lines.on_lines_added(&runs, delta);
    }
    now.set(1208);
    if let Some(delta) = runs.append(id, " two\nthree\n", RunLineLevel::Unlevelled) {
        lines.on_lines_added(&runs, delta);
    }
    if let Some(delta) = runs.append(id, "\n", RunLineLevel::Unlevelled) {
        lines.on_lines_added(&runs, delta);
    }

    assert_eq!(lines.texts(&runs), vec!["one two", "three", ""]);
    let first = lines.line_at(&runs, 0).unwrap();
    let second = lines.line_at(&runs, 1).unwrap();
    assert_eq!(first.level, RunLineLevel::Debug(2));
    assert_eq!(AutomationRuns::elapsed_text(first.elapsed_ms), "0:00.000");
    assert_eq!(AutomationRuns::elapsed_text(second.elapsed_ms), "0:01.208");
    assert_eq!(AutomationRuns::level_name(first.level), "warning");
    assert_eq!(runs.run(id).unwrap().lines.len(), 3);
}

// parity: AutomationRunsTests::aContinuedLineFollowsTheFilter
#[test]
fn a_continued_line_follows_the_filter() {
    let mut runs = AutomationRuns::new();
    let id = runs.begin("Macro", "a.lua", "");
    let mut lines = AutomationRunLines::new();
    lines.set_run(&runs, id);
    lines.set_filter_text(&runs, "needle");

    if let Some(delta) = runs.append(id, "hay ", RunLineLevel::Unlevelled) {
        lines.on_lines_added(&runs, delta);
    }
    assert_eq!(lines.count(), 0);

    if let Some(delta) = runs.append(id, "needle\n", RunLineLevel::Unlevelled) {
        lines.on_lines_added(&runs, delta);
    }
    assert_eq!(lines.texts(&runs), vec!["hay needle"]);

    lines.set_filter_text(&runs, "hay");
    if let Some(delta) = runs.append(id, "more", RunLineLevel::Unlevelled) {
        lines.on_lines_added(&runs, delta);
    }
    assert_eq!(lines.texts(&runs), vec!["hay needle"]);
}

// parity: AutomationRunsTests::theThresholdKeepsUnlevelledAndOwnLines
#[test]
fn the_threshold_keeps_unlevelled_and_own_lines() {
    let mut runs = AutomationRuns::new();
    runs.set_clock(|| 0);
    let id = runs.begin("Macro", "a.lua", "");
    for level in 0..=5 {
        runs.append(id, &format!("l{level}\n"), RunLineLevel::Debug(level));
    }
    runs.append(id, "plain\n", RunLineLevel::Unlevelled);
    runs.note(
        id,
        "a.lua:3: boom\nstack traceback:\n",
        RunLineLevel::HostError,
    );

    let mut lines = AutomationRunLines::new();
    lines.set_run(&runs, id);
    assert_eq!(lines.count(), 9);

    lines.set_level_limit(&runs, 2);
    assert_eq!(
        lines.texts(&runs),
        vec![
            "l0",
            "l1",
            "l2",
            "plain",
            "a.lua:3: boom",
            "stack traceback:",
        ]
    );
    assert_eq!(lines.count_at(&runs, RunLineLevel::Debug(4)), 1);
    assert_eq!(lines.count_at(&runs, RunLineLevel::HostError), 1);
    assert_eq!(
        lines.shown_text(&runs),
        "[fatal] l0\n[error] l1\n[warning] l2\nplain\na.lua:3: boom\nstack traceback:\n"
    );

    lines.set_filter_text(&runs, "L1");
    lines.set_times(true);
    assert_eq!(lines.shown_text(&runs), "0:00.000 [error] l1\n");
}

// parity: AutomationRunsTests::saveWritesTheLinesShownHeadedByTheRun
#[test]
fn save_writes_the_lines_shown_headed_by_the_run() {
    let mut runs = AutomationRuns::new();
    runs.set_wall_clock(|| RunTimestamp::new(2026, 10, 22, 16, 42, 5));
    let id = runs.begin("Fix: overlaps?", "timing.lua", "e.ass");
    runs.append(id, "kept\n", RunLineLevel::Debug(1));
    runs.append(id, "hidden\n", RunLineLevel::Debug(5));
    runs.finish(id, "failed", "boom");

    let mut lines = AutomationRunLines::new();
    lines.set_run(&runs, id);
    lines.set_level_limit(&runs, 3);
    assert_eq!(
        lines.suggested_name(&runs),
        "Fix_ overlaps_ 2026-10-22 16-42.log"
    );

    let dir = TempDir::new("save");
    let path = dir.path.join(lines.suggested_name(&runs));
    assert!(lines.save_shown(&runs, &path).is_ok());
    let written = fs::read_to_string(&path).expect("read saved log");
    assert_eq!(
        written,
        "Fix: overlaps? (timing.lua)\ne.ass\n2026-10-22T16:42:05, failed\nboom\n\n[error] kept\n"
    );
    assert!(
        lines
            .save_shown(&runs, &dir.path.join("missing/x.log"))
            .is_err()
    );
}

// parity: AutomationRunsTests::aFloodIsBounded
#[test]
fn a_flood_is_bounded() {
    let mut runs = AutomationRuns::new();
    let id = runs.begin("Flood", "a.lua", "");
    runs.append(
        id,
        &"x\n".repeat(AutomationRuns::MAX_LINES + 5000),
        RunLineLevel::Debug(0),
    );
    {
        let run = runs.run(id).unwrap();
        assert_eq!(run.lines.len(), AutomationRuns::MAX_LINES + 1);
        assert_eq!(run.lines.last().unwrap().level, RunLineLevel::HostInfo);
    }
    runs.append(id, "more\n", RunLineLevel::Unlevelled);
    assert_eq!(
        runs.run(id).unwrap().lines.len(),
        AutomationRuns::MAX_LINES + 1
    );

    let wide = runs.begin("Wide", "a.lua", "");
    runs.append(
        wide,
        &"y".repeat(AutomationRuns::MAX_CHARS + 10),
        RunLineLevel::Unlevelled,
    );
    assert_eq!(runs.run(wide).unwrap().lines.len(), 2);
    runs.append(wide, "z\n", RunLineLevel::Unlevelled);
    {
        let line = runs.run(wide).unwrap();
        assert_eq!(line.lines.len(), 2);
        assert_eq!(
            line.lines.first().unwrap().text.len(),
            AutomationRuns::MAX_CHARS
        );
        assert_eq!(line.lines.last().unwrap().level, RunLineLevel::HostInfo);
    }

    let failed = runs.begin("Fail", "a.lua", "");
    runs.note(failed, &"boom\n".repeat(100_000), RunLineLevel::HostError);
    {
        let cut = runs.run(failed).unwrap();
        assert_eq!(cut.lines.len(), AutomationRuns::MAX_NOTE_LINES + 1);
        assert_eq!(cut.lines.first().unwrap().level, RunLineLevel::HostError);
        assert_eq!(cut.lines.last().unwrap().level, RunLineLevel::HostInfo);
        assert_eq!(
            cut.lines.last().unwrap().text,
            "The rest of this message is not kept."
        );
    }

    let whole = runs.begin("Whole", "a.lua", "");
    runs.note(
        whole,
        &"line\n".repeat(AutomationRuns::MAX_NOTE_LINES),
        RunLineLevel::HostInfo,
    );
    {
        let run = runs.run(whole).unwrap();
        assert_eq!(run.lines.len(), AutomationRuns::MAX_NOTE_LINES);
        assert_eq!(run.lines.last().unwrap().text, "line");
    }

    let wide_note = runs.begin("Wide note", "a.lua", "");
    runs.note(
        wide_note,
        &"n".repeat(AutomationRuns::MAX_CHARS + 1),
        RunLineLevel::HostError,
    );
    {
        let run = runs.run(wide_note).unwrap();
        assert_eq!(run.lines.len(), 2);
        assert_eq!(
            run.lines.last().unwrap().text,
            "The rest of this message is not kept."
        );
    }
}

// parity: AutomationRunsTests::theSessionKeepsTwentyRunsAndNeverTheRunningOne
#[test]
fn the_session_keeps_twenty_runs_and_never_the_running_one() {
    let mut runs = AutomationRuns::new();
    let first = runs.begin("Long", "a.lua", "");
    for _ in 0..(AutomationRuns::KEPT + 3) {
        let id = runs.begin("Short", "a.lua", "");
        runs.finish(id, "applied", "");
    }
    assert_eq!(runs.count(), AutomationRuns::KEPT);
    assert!(runs.run(first).is_some());
    assert_eq!(runs.take_removed_ids().len(), 4);
    assert_eq!(runs.run_at(0).unwrap().macro_name, "Short");

    let mut lines = AutomationRunLines::new();
    lines.set_run(&runs, runs.id_at(0));
    let cleared = runs.clear();
    for id in cleared {
        lines.on_run_removed(&runs, id);
    }
    assert_eq!(runs.count(), 1);
    assert_eq!(runs.id_at(0), first);
    assert_eq!(lines.count(), 0);
    assert_eq!(lines.total(&runs), 0);
}
