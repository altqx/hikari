use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::AppContext as _;
use hikari_document::{ACTIVE_LINE_KEY, Selection};
use hikari_i18n::I18n;
use hikari_panel_tabs::{
    AutosaveDateRange, AutosavesDialogView, RecoveryCoordinator, RecoveryOptions,
};
use hikari_settings::ids;
use hikari_test_support::{run_headless, viewport};
use hikari_theme::BuiltinTheme;

static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-recovery-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_ass(path: &Path, text: &str) -> PathBuf {
    let content = format!(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second\n"
    );
    fs::write(path, content).expect("write ass");
    path.to_path_buf()
}

fn read_all(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn line_text(coord: &RecoveryCoordinator, row: usize) -> String {
    let session = coord.target_session().expect("target session");
    let line = session.document().lines().nth(row).expect("line at row");
    String::from_utf8_lossy(&line.text).into_owned()
}

fn crash_leaves_work(recovery_dir: &Path, path: &Path) {
    let mut crashed = RecoveryCoordinator::new(RecoveryOptions::new(recovery_dir), I18n::bundled());
    assert!(crashed.open_file(path).is_some());
    assert!(crashed.edit_target_first_line("committed in the crash"));
    {
        let session = crashed.target_session_mut().expect("session");
        let second = session.document().lines().nth(1).expect("second line").id;
        session.set_selection(Selection::single(second));
        assert!(session.edit_draft_text(second, b"typed, never committed".to_vec()));
    }
    assert!(crashed.autosave_now());
    crashed.simulate_crash();
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn has_manifest_under(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && has_manifest_under(&p) {
            return true;
        }
        if p.file_name().and_then(|n| n.to_str()) == Some("manifest") {
            return true;
        }
    }
    false
}

fn any_file_contains(dir: &Path, needle: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && any_file_contains(&p, needle) {
            return true;
        }
        if p.is_file() && read_all(&p).contains(needle) {
            return true;
        }
    }
    false
}

// parity: RecoveryTests::workLeftByAKilledProcessOpensAsAnUnsavedCopy
#[test]
fn work_left_by_a_killed_process_opens_as_an_unsaved_copy() {
    let dir = TempDirGuard::new("killed-process");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("crash.ass"), "original");
    let before = read_all(&path);
    crash_leaves_work(&rec_dir, &path);

    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    let bundles = coord.recovery_bundles();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].title, "crash.ass");
    let generation_id = bundles[0].generations[0].generation;
    assert!(coord.recover_bundle(&bundles[0].key, generation_id));

    let target = coord.editing_target().expect("recovered target");
    assert_eq!(
        coord.workspace().title(target),
        Some("crash.ass (recovered)")
    );
    assert!(coord.target_untitled());
    let session = coord.target_session().expect("session");
    assert!(session.is_dirty());
    assert_eq!(line_text(&coord, 0), "committed in the crash");
    assert_eq!(line_text(&coord, 1), "second");
    assert!(session.draft_line().is_some());
    assert_eq!(
        session.draft_text(),
        Some(b"typed, never committed".as_slice())
    );
    assert_eq!(read_all(&path), before);

    coord.dismiss_bundle(&bundles[0].key);
    assert!(coord.recovery_bundles().is_empty());
}

// parity: RecoveryTests::aCleanCloseOrAWrittenSaveRemovesTheWork
#[test]
fn a_clean_close_or_a_written_save_removes_the_work() {
    let dir = TempDirGuard::new("clean-removes");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("clean.ass"), "x");
    {
        let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
        assert!(coord.open_file(&path).is_some());
        assert!(coord.edit_target_first_line("discarded"));
        assert!(coord.autosave_now());
        assert!(coord.discard_target_and_close());

        assert!(coord.open_file(&path).is_some());
        assert!(coord.edit_target_first_line("saved"));
        assert!(coord.autosave_now());
        assert!(coord.save_as(&path));
    }
    let next = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(next.recovery_bundles().is_empty());
}

// parity: RecoveryTests::removingTemporaryFilesTakesOnlyEndedSessionsWork
#[test]
fn removing_temporary_files_takes_only_ended_sessions_work() {
    let dir = TempDirGuard::new("temp-files");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("temp.ass"), "x");
    crash_leaves_work(&rec_dir, &path);
    crash_leaves_work(&rec_dir, &path);

    let mut running = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(running.open_file(&path).is_some());
    assert!(running.edit_target_first_line("live"));
    assert!(running.autosave_now());

    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert_eq!(coord.recovery_bundles().len(), 2);
    let day_ms: u64 = 86_400_000;
    let now = now_ms();
    assert_eq!(
        coord.remove_autosaves_older_than(Some(now.saturating_sub(day_ms))),
        0
    );
    assert_eq!(
        coord.remove_autosaves_older_than(Some(now.saturating_add(day_ms))),
        2
    );
    assert!(coord.recovery_bundles().is_empty());
    assert!(rec_dir.exists());
    assert_eq!(running.remove_autosaves_older_than(None), 0);
}

// parity: RecoveryTests::aRunningSessionsWorkIsNotOffered
#[test]
fn a_running_sessions_work_is_not_offered() {
    let dir = TempDirGuard::new("running-session");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("running.ass"), "x");
    let mut running = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(running.open_file(&path).is_some());
    assert!(running.edit_target_first_line("live"));
    assert!(running.autosave_now());

    let other = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(other.recovery_bundles().is_empty());
}

// parity: RecoveryTests::anAutosaveWritesTheActiveLine
#[test]
fn an_autosave_writes_the_active_line() {
    let dir = TempDirGuard::new("autosave-active-line");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("active.ass"), "x");
    let before = read_all(&path);

    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(coord.open_file(&path).is_some());
    assert!(coord.edit_target_first_line("changed"));
    let steps = {
        let session = coord.target_session_mut().expect("session");
        let second = session.document().lines().nth(1).expect("second line").id;
        session.set_selection(Selection::single(second));
        assert!(session.document().script_info(ACTIVE_LINE_KEY).is_none());
        session.history_size()
    };
    assert!(coord.autosave_now());
    let session = coord.target_session().expect("session");
    assert_eq!(
        session.document().script_info(ACTIVE_LINE_KEY),
        Some(b"1".as_slice())
    );
    assert_eq!(session.history_size(), steps);
    assert!(session.is_dirty());
    assert_eq!(read_all(&path), before);
    assert!(any_file_contains(&rec_dir, "Active Line: 1"));
}

// parity: RecoveryTests::aSaveWritesTheActiveLine
#[test]
fn a_save_writes_the_active_line() {
    let dir = TempDirGuard::new("save-active-line");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("saved.ass"), "x");

    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(coord.open_file(&path).is_some());
    {
        let session = coord.target_session_mut().expect("session");
        let second = session.document().lines().nth(1).expect("second line").id;
        session.set_selection(Selection::single(second));
    }
    assert!(coord.edit_target_first_line("changed"));
    let steps = coord.target_session().expect("session").history_size();
    assert!(coord.save_as(&path));

    let saved = read_all(&path).replace("\r\n", "\n");
    assert!(
        saved.contains("; https://hikarisub.org/\nActive Line: 1\n"),
        "{saved}"
    );
    assert!(
        saved.contains("\n[Aegisub Project Garbage]\nActive Line: 1\n"),
        "{saved}"
    );
    let session = coord.target_session().expect("session");
    assert_eq!(
        session.document().script_info(ACTIVE_LINE_KEY),
        Some(b"1".as_slice())
    );
    assert_eq!(
        session.document().project_garbage(ACTIVE_LINE_KEY),
        Some(b"1".to_vec())
    );
    assert_eq!(session.history_size(), steps);
    assert!(!session.is_dirty());
}

// parity: RecoveryTests::aCrashIsOfferedOnHomeAndOpensFromAutosaves
#[test]
fn a_crash_is_offered_on_home_and_opens_from_autosaves() {
    let dir = TempDirGuard::new("home-card");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("card.ass"), "original");
    crash_leaves_work(&rec_dir, &path);

    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    let card = coord.home_continue_card().clone();
    assert!(card.visible);
    assert_eq!(card.title, "HikariSub did not close properly");
    assert_eq!(card.line, "Unsaved work in 1 document was autosaved.");
    assert!(!card.restore_visible);
    assert!(card.autosaves_visible);
    assert_eq!(card.shows, "crash");
    assert!(!coord.autosaves_dialog().visible);

    coord.show_autosaves_dialog();
    assert!(coord.autosaves_dialog().visible);
    assert_eq!(coord.autosaves_dialog().rows.len(), 1);
    assert_eq!(coord.autosaves_dialog().rows[0].title, "card.ass");

    coord.set_autosaves_search("card zzz");
    assert_eq!(coord.autosaves_dialog().rows.len(), 0);
    assert!(coord.autosaves_dialog().empty_visible);

    coord.set_autosaves_search("CARD ass");
    assert_eq!(coord.autosaves_dialog().rows.len(), 1);

    coord.set_autosaves_range(AutosaveDateRange::Today, None);
    assert_eq!(coord.autosaves_dialog().rows.len(), 1);

    let before_cut = coord.autosaves_dialog().rows[0].written_ms;
    coord.set_autosaves_range(AutosaveDateRange::Before, Some(before_cut));
    assert_eq!(coord.autosaves_dialog().rows.len(), 0);

    coord.set_autosaves_range(AutosaveDateRange::Any, None);
    assert_eq!(coord.autosaves_dialog().rows.len(), 1);

    assert!(coord.open_autosave_row(0));
    assert!(!coord.autosaves_dialog().visible);
    let target = coord.editing_target().expect("recovered");
    assert_eq!(
        coord.workspace().title(target),
        Some("card.ass (recovered)")
    );
    assert!(!coord.home_continue_card().visible);
    assert!(!coord.startup_bar().visible);
}

// parity: RecoveryTests::deleteOlderThanDeletesInOneStep
#[test]
fn delete_older_than_deletes_in_one_step() {
    let dir = TempDirGuard::new("delete-older");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("older.ass"), "original");
    crash_leaves_work(&rec_dir, &path);

    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    coord.set_started_with_paths(true);
    let other = write_ass(&dir.file("other.ass"), "other");
    assert!(coord.open_file(&other).is_some());

    let bar = coord.startup_bar().clone();
    assert!(bar.visible);
    assert_eq!(bar.severity, "warning");
    assert_eq!(
        bar.text,
        "HikariSub did not close properly. Unsaved work in 1 document was autosaved."
    );
    assert!(!bar.restore_visible);
    assert!(bar.autosaves_visible);

    coord.show_autosaves_deleting();
    assert!(coord.autosaves_dialog().visible);
    assert!(coord.autosaves_dialog().delete_older_popover_visible);
    assert!(!coord.autosaves_dialog().delete_older_now_enabled);

    coord.set_delete_older_cutoff(now_ms().saturating_add(86_400_000));
    assert_eq!(
        coord.autosaves_dialog().delete_older_now_text,
        "Delete 1 autosave"
    );
    assert!(coord.autosaves_dialog().delete_older_now_enabled);

    assert_eq!(coord.click_delete_older_now(), 1);
    assert!(coord.recovery_bundles().is_empty());
    assert!(coord.autosaves_dialog().rows.is_empty());
    assert!(!coord.startup_bar().visible);
}

// parity: RecoveryTests::anAutosaveShowsInTheStatusBarForFiveSeconds
#[test]
fn an_autosave_shows_in_the_status_bar_for_five_seconds() {
    let dir = TempDirGuard::new("status-five-secs");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("status.ass"), "x");
    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
    assert!(coord.open_file(&path).is_some());
    assert!(coord.edit_target_first_line("changed"));
    assert!(coord.autosave_now());
    assert_eq!(coord.status_text(), "Autosave");

    coord.set_status_text("set_status_text");
    coord.tick(4_900);
    assert_eq!(coord.status_text(), "set_status_text");
    coord.tick(100);
    assert_eq!(coord.status_text(), "");
}

// parity: RecoveryTests::theAutosaveIntervalSettingSetsTheTimer
#[test]
fn the_autosave_interval_setting_sets_the_timer() {
    let dir = TempDirGuard::new("interval-setting");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("interval.ass"), "x");
    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());

    assert_eq!(coord.autosave_interval_ms(), 20_000);
    assert!(coord.set_setting_int(ids::AUTOSAVE_INTERVAL_SECONDS, 1));
    assert_eq!(coord.autosave_interval_ms(), 5_000);
    assert!(coord.set_setting_int(ids::AUTOSAVE_INTERVAL_SECONDS, 100_000));
    assert_eq!(coord.autosave_interval_ms(), 3_600_000);
    assert!(coord.set_setting_int(ids::AUTOSAVE_INTERVAL_SECONDS, 5));

    let doc = coord.open_file(&path).expect("open");
    assert!(coord.editor_text_edited_and_commit("y"));
    coord.tick(4_000);
    assert!(coord.autosave_pending(doc));
    coord.tick(1_000);
    assert!(!coord.autosave_pending(doc));
    coord.wait_for_autosaves();
}

// parity: RecoveryTests::savesKeepEarlierCopiesThatOpenFromAutosaves
#[test]
fn saves_keep_earlier_copies_that_open_from_autosaves() {
    let dir = TempDirGuard::new("earlier-copies");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("backup.ass"), "v0");
    let mut coord = RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());

    assert_eq!(coord.saved_copies_limit(), 3);
    assert!(coord.set_setting_int(ids::AUTOSAVE_SAVED_COPIES, 2));
    assert!(coord.open_file(&path).is_some());
    for version in ["v1", "v2", "v3"] {
        assert!(coord.edit_target_first_line(version));
        assert!(coord.save_document(0));
    }
    assert!(coord.save_document(0));

    let saves = coord.earlier_saves();
    assert_eq!(saves.len(), 1);
    let key = saves[0].key.clone();
    assert_eq!(saves[0].title, "backup.ass");
    assert_eq!(
        fs::canonicalize(&saves[0].original_path).expect("canon saved"),
        fs::canonicalize(&path).expect("canon path")
    );
    let generations = saves[0].generations.clone();
    assert_eq!(generations.len(), 2);
    assert!(coord.recovery_bundles().is_empty());

    assert!(coord.set_setting_int(ids::AUTOSAVE_SAVED_COPIES, 0));
    assert!(coord.edit_target_first_line("v4"));
    assert!(coord.save_document(0));
    assert_eq!(coord.earlier_saves()[0].generations, generations);

    coord.show_autosaves_dialog();
    assert!(coord.autosaves_dialog().visible);
    assert_eq!(coord.autosaves_dialog().rows.len(), 1);
    assert!(coord.autosaves_dialog().rows[0].tag_visible);
    assert_eq!(coord.autosaves_dialog().rows[0].tag_text, "Earlier save");
    assert!(coord.autosaves_dialog().rows[0].delete_enabled);

    assert!(coord.open_autosave_row(0));
    assert!(!coord.autosaves_dialog().visible);
    let target = coord.editing_target().expect("opened earlier save");
    assert_eq!(
        coord.workspace().title(target),
        Some("backup.ass (earlier save)")
    );
    assert!(coord.target_untitled());
    assert_eq!(line_text(&coord, 0), "v2");
    assert!(read_all(&path).contains("v4"));

    assert!(coord.open_earlier_save(&key, generations.last().expect("oldest").generation));
    assert_eq!(line_text(&coord, 0), "v1");
    coord.delete_earlier_saves(&key);
    assert!(coord.earlier_saves().is_empty());
}

// parity: RecoveryTests::aSlowDiskLeavesTheWindowResponsiveWhileAutosaving
#[test]
fn a_slow_disk_leaves_the_window_responsive_while_autosaving() {
    let dir = TempDirGuard::new("slow-disk");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("slow.ass"), "x");
    let mut opts = RecoveryOptions::new(&rec_dir);
    opts.autosave_interval_override_ms = Some(50);
    let mut coord = RecoveryCoordinator::new(opts, I18n::bundled());
    assert!(coord.open_file(&path).is_some());

    let started = Arc::new(AtomicUsize::new(0));
    let started_cb = Arc::clone(&started);
    coord.set_before_each_write(Some(Arc::new(move || {
        started_cb.fetch_add(1, Ordering::AcqRel);
        thread::sleep(Duration::from_millis(300));
    })));

    assert!(coord.editor_text_edited_and_commit("changed on a busy disk"));
    let mut longest = Duration::ZERO;
    let mut last_tick = Instant::now();
    coord.tick(50);
    let tick_gap = last_tick.elapsed();
    longest = longest.max(tick_gap);
    last_tick = Instant::now();

    let wait_start = Instant::now();
    while started.load(Ordering::Acquire) == 0 && wait_start.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(5));
        longest = longest.max(last_tick.elapsed());
        last_tick = Instant::now();
    }
    assert!(started.load(Ordering::Acquire) > 0);
    assert!(!has_manifest_under(&rec_dir));

    while !has_manifest_under(&rec_dir) && wait_start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(10));
        longest = longest.max(last_tick.elapsed());
        last_tick = Instant::now();
    }
    assert!(has_manifest_under(&rec_dir));
    assert!(
        longest < Duration::from_millis(200),
        "longest gap {longest:?}"
    );
    coord.set_before_each_write(None);
    coord.wait_for_autosaves();
}

#[test]
fn autosaves_dialog_view_renders_headless_gpui() {
    let dir = TempDirGuard::new("gpui-autosaves");
    let rec_dir = dir.file("recovery");
    let path = write_ass(&dir.file("render.ass"), "original");
    crash_leaves_work(&rec_dir, &path);

    run_headless(move |session| async move {
        let win = session
            .open_window(viewport(560, 400), move |_window, cx| {
                cx.new(|cx| {
                    let mut coord =
                        RecoveryCoordinator::new(RecoveryOptions::new(&rec_dir), I18n::bundled());
                    coord.show_autosaves_dialog();
                    AutosavesDialogView::new(coord, BuiltinTheme::Dark, cx)
                })
            })
            .await?;
        let frame = session.capture_frame(win)?;
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless autosaves dialog render");
}
