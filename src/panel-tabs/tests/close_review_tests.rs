use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_tabs::{
    CloseDecision, CloseReason, CloseReviewController, CloseReviewView, KanjiPairStatus,
    ReviewDocumentRow, to_native_path,
};
use hikari_subtitle::SubtitleFormat;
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
            "hikari-close-review-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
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

fn write_ass(dir: &TempDirGuard, name: &str, text: &str) -> PathBuf {
    let path = dir.file(name);
    let content = format!(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
    );
    fs::write(&path, content).expect("write ass");
    path
}

fn read_all(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn choose(rows: &[ReviewDocumentRow], save: bool, path: Option<PathBuf>) -> Vec<CloseDecision> {
    rows.iter()
        .map(|r| CloseDecision {
            id: r.id,
            save,
            path: path.clone(),
        })
        .collect()
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    pred()
}

// parity: CloseReviewTests::closingAFileOrItsMediaGivesFreedMemoryBackOnceABurstSettlesOffTheGuiThread
#[test]
fn closing_a_file_or_its_media_gives_freed_memory_back_once_a_burst_settles_off_the_gui_thread() {
    let dir = TempDirGuard::new("freed-memory");
    let returned = Arc::new(AtomicUsize::new(0));
    let on_gui_thread = Arc::new(AtomicUsize::new(0));
    let gui_thread = thread::current().id();

    let ctrl =
        CloseReviewController::with_reclaim_delay(I18n::bundled(), Duration::from_millis(30));
    let returned_cb = Arc::clone(&returned);
    let on_gui_cb = Arc::clone(&on_gui_thread);
    ctrl.set_freed_memory_hook(Some(Arc::new(move || {
        if thread::current().id() == gui_thread {
            on_gui_cb.fetch_add(1, Ordering::Relaxed);
        }
        returned_cb.fetch_add(1, Ordering::Relaxed);
    })));
    let mut ctrl = ctrl;

    for name in ["freed-1.ass", "freed-2.ass", "freed-3.ass"] {
        assert!(ctrl.open_file(write_ass(&dir, name, "x")).is_some());
    }
    thread::sleep(Duration::from_millis(80));
    assert_eq!(returned.load(Ordering::Acquire), 0);

    ctrl.open_video_dummy();
    assert!(ctrl.has_video());
    assert!(ctrl.unload_video());
    assert!(wait_until(Duration::from_secs(2), || {
        returned.load(Ordering::Acquire) == 1
    }));

    ctrl.open_audio_dummy();
    assert!(ctrl.has_audio());
    ctrl.close_audio();
    assert!(wait_until(Duration::from_secs(2), || {
        returned.load(Ordering::Acquire) == 2
    }));
    ctrl.close_audio();
    thread::sleep(Duration::from_millis(80));
    assert_eq!(returned.load(Ordering::Acquire), 2);

    for _ in 0..3 {
        assert!(ctrl.close_editing_target());
    }
    assert!(wait_until(Duration::from_secs(2), || {
        returned.load(Ordering::Acquire) == 3
    }));
    thread::sleep(Duration::from_millis(80));
    assert_eq!(returned.load(Ordering::Acquire), 3);
    assert_eq!(on_gui_thread.load(Ordering::Acquire), 0);
    ctrl.wait_reclaimer();
}

// parity: CloseReviewTests::aCleanDocumentClosesWithoutReview
#[test]
fn a_clean_document_closes_without_review() {
    let dir = TempDirGuard::new("clean-close");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "clean.ass", "x")).is_some());
    assert!(ctrl.review_close(CloseReason::Close).is_empty());
    ctrl.finish_close();
    assert!(ctrl.closed_to_home());
}

// parity: CloseReviewTests::discardClosesWithoutWriting
#[test]
fn discard_closes_without_writing() {
    let dir = TempDirGuard::new("discard");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let path = write_ass(&dir, "discard.ass", "x");
    let before = read_all(&path);
    assert!(ctrl.open_file(&path).is_some());
    assert!(ctrl.edit_target_first_line("changed"));
    let rows = ctrl.review_close(CloseReason::Close);
    assert_eq!(rows.len(), 1);
    ctrl.resolve_close(&choose(&rows, false, None));
    assert_eq!(ctrl.close_finished_events(), &[true]);
    assert!(ctrl.closed_to_home());
    assert_eq!(read_all(&path), before);
}

// parity: CloseReviewTests::saveClosesOnlyAfterTheWriteIsAcknowledged
#[test]
fn save_closes_only_after_the_write_is_acknowledged() {
    let dir = TempDirGuard::new("save-ack");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let gate = Arc::new(Mutex::new(()));
    ctrl.set_write_gate(Some(Arc::clone(&gate)));
    let path = write_ass(&dir, "save.ass", "x");
    assert!(ctrl.open_file(&path).is_some());
    assert!(ctrl.edit_target_first_line("saved"));

    let hold = gate.lock().expect("lock gate");
    let rows = ctrl.review_close(CloseReason::Close);
    ctrl.resolve_close(&choose(&rows, true, None));
    assert!(ctrl.editing_target().is_some());
    drop(hold);

    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[true]);
    assert!(ctrl.closed_to_home());
    assert!(read_all(&path).contains(",,saved"));
}

// parity: CloseReviewTests::theReviewedTabClosesThoughAnotherWasChosenMeanwhile
#[test]
fn the_reviewed_tab_closes_though_another_was_chosen_meanwhile() {
    let dir = TempDirGuard::new("other-tab");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let path = write_ass(&dir, "reviewed.ass", "x");
    let reviewed = ctrl.open_file(&path).expect("open reviewed");
    assert!(ctrl.edit_target_first_line("saved"));
    let rows = ctrl.review_close(CloseReason::Close);
    ctrl.resolve_close(&choose(&rows, true, None));
    let other = ctrl.add_page();
    assert_ne!(other, reviewed);
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[true]);
    assert!(ctrl.session(reviewed).is_none());
    assert!(ctrl.session(other).is_some());
    assert_eq!(ctrl.editing_target(), Some(other));
    assert!(read_all(&path).contains(",,saved"));
}

// parity: CloseReviewTests::kanjiTimerPairsNotAppliedAreReviewed
#[test]
fn kanji_timer_pairs_not_applied_are_reviewed() {
    let dir = TempDirGuard::new("kanji-review");
    let path = dir.file("kanji.ass");
    let script = "[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Song,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: Song kanji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Song,,0,0,0,,{\\k50}yu{\\k50}me\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Song kanji,,0,0,0,,夢\n";
    fs::write(&path, script).expect("write kanji script");
    let before = read_all(&path);

    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(&path).is_some());
    ctrl.kanji_open();
    assert_eq!(ctrl.kanji_accept_all(), 1);
    ctrl.kanji_close();
    assert!(!ctrl.target_session().expect("session").is_dirty());
    let rows = ctrl.review_close(CloseReason::Close);
    assert_eq!(rows.len(), 1);
    ctrl.resolve_close(&choose(&rows, false, None));
    assert_eq!(ctrl.close_finished_events(), &[true]);
    assert!(ctrl.closed_to_home());
    assert_eq!(read_all(&path), before);
    assert_eq!(ctrl.kanji_pending(), 0);

    assert!(ctrl.open_file(&path).is_some());
    ctrl.kanji_open();
    assert_eq!(ctrl.kanji_accept_all(), 1);
    ctrl.kanji_close();
    let rows = ctrl.review_close(CloseReason::Quit);
    assert_eq!(rows.len(), 1);
    ctrl.resolve_close(&choose(&rows, true, None));
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[true, true]);
    assert!(read_all(&path).contains(",,{\\k100}夢"));
}

// parity: CloseReviewTests::kanjiTimerPairsKeptForAnotherDocumentAreReadAgain
#[test]
fn kanji_timer_pairs_kept_for_another_document_are_read_again() {
    let dir = TempDirGuard::new("kanji-kept");
    let path = dir.file("kept.ass");
    let script = "[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Song,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: Song kanji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Song,,0,0,0,,{\\k50}yu{\\k50}me\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Song kanji,,0,0,0,,夢\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Song,,0,0,0,,{\\k50}yu{\\k50}me\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Song kanji,,0,0,0,,夢\n";
    fs::write(&path, script).expect("write kept script");

    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let suggest = ctrl.kanji_suggest();
    ctrl.set_kanji_suggest(true);
    let doc_id = ctrl.open_file(&path).expect("open kept");
    let kanji_tab = ctrl.current_tab().expect("kanji tab");
    ctrl.kanji_open();
    assert_eq!(ctrl.kanji_accept_all(), 2);
    assert_eq!(ctrl.kanji_pending(), 2);

    assert!(
        ctrl.open_file(write_ass(&dir, "kept-other.ass", "x"))
            .is_some()
    );
    let last_tab = ctrl.workspace().tabs().len() - 1;
    assert!(ctrl.select_tab(last_tab));
    assert_ne!(ctrl.current_tab(), Some(kanji_tab));
    ctrl.kanji_open();
    ctrl.set_kanji_suggest(false);
    ctrl.kanji_close();

    assert!(ctrl.select_tab(kanji_tab));
    assert!(ctrl.edit_line_at(doc_id, 3, "edited"));
    let rows = ctrl.review_close(CloseReason::Close);
    assert_eq!(rows.len(), 1);
    ctrl.resolve_close(&choose(&rows, true, None));
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[true]);
    let saved = read_all(&path);
    assert!(saved.contains(",,{\\k100}夢"));
    assert!(saved.contains(",,edited"));
    assert_eq!(saved.matches("{\\k100}").count(), 1);

    assert!(ctrl.open_file(&path).is_some());
    let again = ctrl.workspace().tabs().len() - 1;
    assert!(ctrl.select_tab(again));
    ctrl.kanji_open();
    assert!(
        ctrl.open_file(write_ass(&dir, "kept-other2.ass", "x"))
            .is_some()
    );
    let other2 = ctrl.workspace().tabs().len() - 1;
    assert!(ctrl.select_tab(other2));
    ctrl.kanji_open();
    ctrl.set_kanji_suggest(true);
    assert!(ctrl.select_tab(again));
    ctrl.kanji_open();
    let pairs = ctrl.kanji_pairs();
    assert!(!pairs.is_empty());
    assert_eq!(pairs[0].status, KanjiPairStatus::Suggested);
    assert_eq!(pairs[0].status.as_str(), "suggested");
    ctrl.set_kanji_suggest(false);
    ctrl.kanji_close();
    ctrl.set_kanji_suggest(suggest);
}

// parity: CloseReviewTests::kanjiTimerPairsKeptAreSavedWithMultiHighlightAsItIsNow
#[test]
fn kanji_timer_pairs_kept_are_saved_with_multi_highlight_as_it_is_now() {
    let dir = TempDirGuard::new("kanji-multi");
    let path = dir.file("kept-multi.ass");
    let script = "[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Song,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: Song kanji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:01.60,Song,,0,0,0,,{\\k20}ge{\\k10}ki{\\k30}no\n\
Dialogue: 0,0:00:01.00,0:00:01.60,Song kanji,,0,0,0,,撃の\n";
    fs::write(&path, script).expect("write multi script");

    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let multi = ctrl.kanji_multi();
    ctrl.set_kanji_multi(false);
    assert!(ctrl.open_file(&path).is_some());
    ctrl.kanji_open();
    assert_eq!(ctrl.kanji_accept_all(), 1);
    ctrl.kanji_close();

    assert!(
        ctrl.open_file(write_ass(&dir, "kept-multi-other.ass", "x"))
            .is_some()
    );
    let last_tab = ctrl.workspace().tabs().len() - 1;
    assert!(ctrl.select_tab(last_tab));
    ctrl.kanji_open();
    ctrl.set_kanji_multi(true);
    ctrl.kanji_close();

    let rows = ctrl.review_close(CloseReason::Quit);
    assert_eq!(rows.len(), 1);
    ctrl.resolve_close(&choose(&rows, true, None));
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[true]);
    assert!(read_all(&path).contains(",,{\\k20}撃{\\k10}#{\\k30}の"));
    ctrl.set_kanji_multi(multi);
}

// parity: CloseReviewTests::newerEditsAfterTheChoiceKeepTheDocumentOpen
#[test]
fn newer_edits_after_the_choice_keep_the_document_open() {
    let dir = TempDirGuard::new("newer-edits");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let gate = Arc::new(Mutex::new(()));
    ctrl.set_write_gate(Some(Arc::clone(&gate)));
    assert!(ctrl.open_file(write_ass(&dir, "newer.ass", "x")).is_some());
    assert!(ctrl.edit_target_first_line("first"));

    let hold = gate.lock().expect("lock gate");
    let rows = ctrl.review_close(CloseReason::Close);
    ctrl.resolve_close(&choose(&rows, true, None));
    assert!(ctrl.edit_target_first_line("newer"));
    drop(hold);

    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[false]);
    assert!(ctrl.editing_target().is_some());
    assert!(ctrl.target_session().expect("session").is_dirty());
}

// parity: CloseReviewTests::aFailedWriteKeepsTheDocumentOpen
#[test]
fn a_failed_write_keeps_the_document_open() {
    let dir = TempDirGuard::new("failed-write");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "fail.ass", "x")).is_some());
    assert!(ctrl.close_editing_target());
    assert!(ctrl.review_close(CloseReason::New).is_empty());
    ctrl.finish_close();
    assert!(ctrl.edit_target_first_line("unsaved"));
    let missing = dir.file("no-such-dir/out.ass");
    let rows = ctrl.review_close(CloseReason::Close);
    ctrl.resolve_close(&choose(&rows, true, Some(missing)));
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[false]);
    assert!(ctrl.editing_target().is_some());
}

// parity: CloseReviewTests::aRetryAfterAFailedSaveClosesTheReviewedTab
#[test]
fn a_retry_after_a_failed_save_closes_the_reviewed_tab() {
    let dir = TempDirGuard::new("retry-failed");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "retry.ass", "x")).is_some());
    assert!(ctrl.close_editing_target());
    assert!(ctrl.review_close(CloseReason::New).is_empty());
    ctrl.finish_close();
    assert!(ctrl.edit_target_first_line("unsaved"));
    let reviewed = ctrl.editing_target().expect("reviewed");

    let rows = ctrl.review_close(CloseReason::Close);
    ctrl.resolve_close(&choose(
        &rows,
        true,
        Some(dir.file("no-such-dir/retry.ass")),
    ));
    let other = ctrl.add_page();
    assert!(ctrl.edit_target_first_line("other work"));
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[false]);

    let good = dir.file("retried.ass");
    ctrl.resolve_close(&choose(&rows, true, Some(good.clone())));
    ctrl.wait_for_writes();
    assert_eq!(ctrl.close_finished_events(), &[false, true]);
    assert!(ctrl.session(reviewed).is_none());
    assert!(ctrl.session(other).is_some());
    assert!(ctrl.target_session().expect("other session").is_dirty());
    assert!(read_all(&good).contains(",,unsaved"));
}

// parity: CloseReviewTests::eachUntitledRowStartsWithoutTheFileBefore
#[test]
fn each_untitled_row_starts_without_the_file_before() {
    let dir = TempDirGuard::new("untitled-rows");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    ctrl.add_page();
    assert!(ctrl.edit_target_first_line("first work"));
    ctrl.add_page();
    assert!(ctrl.edit_target_first_line("second work"));

    ctrl.request_window_close();
    assert!(ctrl.multi_review().visible);
    ctrl.click_save_and_close();
    assert!(ctrl.save_as_picker().visible);
    let first = dir.file("first.ass");
    ctrl.accept_save_as_picker(&first);

    assert!(ctrl.save_as_picker().visible);
    assert_ne!(ctrl.save_as_picker().selected_file.as_ref(), Some(&first));
    let second = dir.file("second.ass");
    ctrl.accept_save_as_picker(&second);
    ctrl.wait_for_writes();

    assert!(ctrl.quit_approved());
    assert!(read_all(&first).contains("first work"));
    assert!(read_all(&second).contains("second work"));
}

// parity: CloseReviewTests::cancelKeepsEverything
#[test]
fn cancel_keeps_everything() {
    let dir = TempDirGuard::new("cancel-keeps");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "cancel.ass", "x")).is_some());
    assert!(ctrl.edit_target_first_line("kept"));
    assert!(!ctrl.review_close(CloseReason::Close).is_empty());
    ctrl.cancel_close();
    assert!(ctrl.editing_target().is_some());
    assert!(ctrl.target_session().expect("session").is_dirty());
}

// parity: CloseReviewTests::oneQuitReviewCoversEveryDocument
#[test]
fn one_quit_review_covers_every_document() {
    let dir = TempDirGuard::new("one-quit");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let one = write_ass(&dir, "quit1.ass", "x");
    let two = write_ass(&dir, "quit2.ass", "y");
    assert!(ctrl.open_file(&one).is_some());
    assert!(ctrl.edit_target_first_line("one!"));
    let second = ctrl.open_file(&two).expect("open two");
    assert!(ctrl.edit_line_at(second, 0, "two!"));

    let rows = ctrl.review_close(CloseReason::Quit);
    assert_eq!(rows.len(), 2);
    ctrl.resolve_close(&choose(&rows, true, None));
    ctrl.wait_for_writes();
    assert!(ctrl.quit_approved());
    assert!(read_all(&one).contains(",,one!"));
    assert!(read_all(&two).contains(",,two!"));
}

// parity: CloseReviewTests::newGivesAnUntitledDocumentThatSavesAs
#[test]
fn new_gives_an_untitled_document_that_saves_as() {
    let dir = TempDirGuard::new("new-untitled");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(
        ctrl.open_file(write_ass(&dir, "before-new.ass", "x"))
            .is_some()
    );
    assert!(ctrl.review_close(CloseReason::New).is_empty());
    ctrl.finish_close();
    assert!(ctrl.target_untitled());
    let target = ctrl.editing_target().expect("untitled target");
    assert_eq!(ctrl.workspace().title(target), Some("Untitled"));
    assert!(!ctrl.target_session().expect("session").is_dirty());
    assert_eq!(
        ctrl.target_session()
            .expect("session")
            .document()
            .lines()
            .count(),
        1
    );

    assert!(ctrl.edit_target_first_line("hello"));
    let path = dir.file("untitled.ass");
    assert!(ctrl.save_as(&path));
    assert!(!ctrl.target_untitled());
    assert_eq!(ctrl.workspace().title(target), Some("untitled.ass"));
    let bytes = read_all(&path);
    assert!(bytes.contains("Title: HikariSub Ass File"));
    assert!(bytes.contains("Style: Default,Garamond,40,"));
    assert!(bytes.contains(",,hello"));
}

// parity: CloseReviewTests::closingTheWindowShowsTheReview
#[test]
fn closing_the_window_shows_the_review() {
    let dir = TempDirGuard::new("window-review");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "window.ass", "x")).is_some());
    assert!(ctrl.edit_target_first_line("unsaved"));
    ctrl.request_window_close();
    assert!(ctrl.window_visible());
    assert!(ctrl.single_question().visible);
    ctrl.answer_single_question("discard");
    assert!(ctrl.quit_approved());
    assert!(!ctrl.window_visible());
}

// parity: CloseReviewTests::cancellingTheReviewKeepsThePanels
#[test]
fn cancelling_the_review_keeps_the_panels() {
    let dir = TempDirGuard::new("cancel-panels");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "panels.ass", "x")).is_some());
    assert!(ctrl.edit_target_first_line("unsaved"));
    assert!(ctrl.panels().all_open());
    ctrl.request_window_close();
    assert!(ctrl.single_question().visible);
    assert!(ctrl.window_visible());
    assert!(ctrl.panels().all_open());

    ctrl.answer_single_question("cancel");
    assert!(!ctrl.single_question().visible);
    assert!(!ctrl.quit_approved());
    assert!(ctrl.window_visible());
    assert!(ctrl.panels().all_open());
}

// parity: CloseReviewTests::severalDocumentsAreReviewedInTheWindow
#[test]
fn several_documents_are_reviewed_in_the_window() {
    let dir = TempDirGuard::new("several-docs");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "first.ass", "x")).is_some());
    assert!(ctrl.edit_target_first_line("one"));
    assert!(ctrl.open_file(write_ass(&dir, "second.ass", "x")).is_some());
    assert!(ctrl.select_tab(1));
    assert!(ctrl.edit_target_first_line("two"));

    ctrl.request_window_close();
    assert!(ctrl.multi_review().visible);
    assert_eq!(ctrl.multi_review().title, "Quit");
    assert_eq!(
        ctrl.multi_review().text,
        "Save the changes to 2 documents before quitting?"
    );
    assert_eq!(
        ctrl.multi_review().rows[0].folder_label,
        to_native_path(dir.path())
    );
    assert_eq!(ctrl.multi_review().count_text, "Saves 2 · Discards 0");
    assert_eq!(ctrl.multi_review().save_and_close_label, "Save and quit");
    assert_eq!(
        ctrl.multi_review().without_saving_label,
        "Quit without saving"
    );

    assert!(ctrl.set_review_row_save(1, false));
    assert_eq!(ctrl.multi_review().count_text, "Saves 1 · Discards 1");
    ctrl.click_save_and_close();
    ctrl.wait_for_writes();
    assert!(ctrl.quit_approved());
    assert!(read_all(&dir.file("first.ass")).contains("one"));
    assert!(!read_all(&dir.file("second.ass")).contains("two"));
}

// parity: CloseReviewTests::anUntitledRowAsksForItsFileInTurn
#[test]
fn an_untitled_row_asks_for_its_file_in_turn() {
    let dir = TempDirGuard::new("untitled-in-turn");
    let mut ctrl = CloseReviewController::new(I18n::bundled());
    assert!(ctrl.open_file(write_ass(&dir, "named.ass", "x")).is_some());
    assert!(ctrl.edit_target_first_line("named work"));
    ctrl.add_page();
    assert!(ctrl.edit_target_first_line("new work"));

    ctrl.request_window_close();
    assert!(ctrl.multi_review().visible);
    assert_eq!(ctrl.multi_review().rows[1].folder_label, "Not saved yet");
    assert!(ctrl.multi_review().rows[1].choose_file_visible);
    assert!(!ctrl.multi_review().rows[0].choose_file_visible);

    ctrl.click_save_and_close();
    assert!(ctrl.save_as_picker().visible);
    assert_eq!(ctrl.save_as_picker().title, "Save “Untitled” as");
    assert!(!ctrl.quit_approved());

    ctrl.accept_save_as_picker(dir.file("chosen"));
    ctrl.wait_for_writes();
    assert!(ctrl.quit_approved());
    let chosen = dir.file("chosen.ass");
    assert!(read_all(&chosen).contains("new work"));
    assert!(!dir.file("chosen").exists());
    assert!(read_all(&dir.file("named.ass")).contains("named work"));
}

// parity: CloseReviewTests::savingAsAssOnCloseAsksFirst
#[test]
fn saving_as_ass_on_close_asks_first() {
    let dir = TempDirGuard::new("convert-srt");
    let srt = dir.file("close-convert.srt");
    fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\none\n\n").expect("write srt");

    let mut ctrl = CloseReviewController::new(I18n::bundled());
    let srt_id = ctrl.open_file(&srt).expect("open srt");
    assert_eq!(
        ctrl.session(srt_id).expect("srt session").parts().format,
        SubtitleFormat::Srt
    );
    assert!(ctrl.edit_target_first_line("converted work"));
    ctrl.add_page();
    assert!(ctrl.edit_target_first_line("untitled work"));

    ctrl.request_window_close();
    assert!(ctrl.multi_review().visible);
    let row = ctrl
        .multi_review()
        .rows
        .iter()
        .position(|r| r.title == "close-convert.srt")
        .expect("srt row");
    assert!(ctrl.set_review_row_save(1 - row, false));

    let chosen = dir.file("close-convert.ass");
    assert!(ctrl.open_row_file_picker(row));
    assert!(ctrl.save_as_picker().visible);
    ctrl.accept_save_as_picker(&chosen);
    assert!(ctrl.convert_prompt().visible);
    assert_eq!(ctrl.convert_prompt().title, "Save as ASS");
    assert_eq!(
        ctrl.convert_prompt().text,
        "Convert “close-convert.srt” to ASS before saving it?"
    );

    ctrl.answer_convert_prompt("cancel");
    assert!(!ctrl.convert_prompt().visible);
    assert!(ctrl.multi_review().rows[row].chosen_path.is_none());
    assert_eq!(
        ctrl.session(srt_id).expect("srt session").parts().format,
        SubtitleFormat::Srt
    );
    assert!(!ctrl.quit_approved());

    assert!(ctrl.open_row_file_picker(row));
    ctrl.accept_save_as_picker(&chosen);
    assert!(ctrl.convert_prompt().visible);
    ctrl.answer_convert_prompt("convert");
    assert_eq!(
        ctrl.multi_review().rows[row].chosen_path.as_ref(),
        Some(&chosen)
    );

    ctrl.click_save_and_close();
    ctrl.wait_for_writes();
    assert!(ctrl.quit_approved());
    let written = read_all(&chosen);
    assert!(written.contains("[V4+ Styles]"));
    assert!(written.contains("converted work"));
    assert!(!read_all(&srt).contains("converted work"));
}

#[test]
fn close_review_view_renders_headless_gpui() {
    let dir = TempDirGuard::new("gpui-render");
    let f1 = write_ass(&dir, "one.ass", "a");
    let f2 = write_ass(&dir, "two.ass", "b");
    run_headless(move |session| async move {
        let win = session
            .open_window(viewport(520, 360), move |_window, cx| {
                cx.new(|cx| {
                    let mut ctrl = CloseReviewController::new(I18n::bundled());
                    ctrl.open_file(&f1);
                    ctrl.edit_target_first_line("edited one");
                    ctrl.open_file(&f2);
                    ctrl.edit_target_first_line("edited two");
                    ctrl.request_window_close();
                    CloseReviewView::new(ctrl, BuiltinTheme::Dark, cx)
                })
            })
            .await?;
        let frame = session.capture_frame(win)?;
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless close review render");
}
