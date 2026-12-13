use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_dock::ScreenRect;
use hikari_document::{DocumentId, Selection};
use hikari_i18n::I18n;
use hikari_panel_workspace::{
    CloseKind, MultiWindowSessionFile, ProjectWindowHost, ShellWindowId, TabDropOutcome,
};
use hikari_shell::parse_accel;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-win2-{prefix}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_subtitles(path: &Path, text: &str, width: i32, extra_line: &str) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let height = width * 9 / 16;
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n\
         {extra_line}"
    );
    let mut f = File::create(path).expect("create ass");
    f.write_all(content.as_bytes()).expect("write ass");
    path.to_path_buf()
}

struct TwoWindowFixture {
    dir: TempDirGuard,
    host: ProjectWindowHost,
    first: ShellWindowId,
    second: ShellWindowId,
    first_tab: DocumentId,
    second_tab: DocumentId,
}

impl TwoWindowFixture {
    fn new(prefix: &str) -> Self {
        let dir = TempDirGuard::new(prefix);
        let mut host = ProjectWindowHost::new(dir.file("layouts"), I18n::bundled());
        let first = ShellWindowId(0);
        let first_path = write_subtitles(&dir.file("first.ass"), "first", 640, "");
        let first_tab = host.open_file_in(first, &first_path).expect("open first");

        let second = host.open_shell_window();
        assert!(host.activate_shell_window(second));
        let second_path = write_subtitles(&dir.file("second.ass"), "second", 1280, "");
        let second_tab = host
            .open_file_in(second, &second_path)
            .expect("open second");

        Self {
            dir,
            host,
            first,
            second,
            first_tab,
            second_tab,
        }
    }

    fn open_tab(&mut self, window: ShellWindowId, name: &str) -> DocumentId {
        assert!(self.host.activate_shell_window(window));
        let path = write_subtitles(&self.dir.file(&format!("{name}.ass")), name, 640, "");
        self.host.open_file_in(window, &path).expect("open tab")
    }

    fn edit(&mut self, doc: DocumentId) {
        assert!(
            self.host
                .edit_document_first_line(doc, Some(b"edited"), None)
        );
    }

    fn side_by_side(&mut self) {
        self.host
            .set_window_geometry(self.first, ScreenRect::new(0, 0, 790, 470));
        self.host
            .set_window_geometry(self.second, ScreenRect::new(10, 480, 790, 470));
    }

    fn relaunch(&self, restore_mode: i64) -> ProjectWindowHost {
        let primary = self.host.primary_screen();
        ProjectWindowHost::relaunch_from_last_session(
            self.dir.file("layouts"),
            restore_mode,
            vec![primary],
            primary,
            I18n::bundled(),
        )
    }
}

// parity: ShellWindowsTest::aSessionReopensEachWindowWithItsTabsAndPlace
#[test]
fn a_session_reopens_each_window_with_its_tabs_and_place() {
    let mut f = TwoWindowFixture::new("session-reopen");
    let first_place = ScreenRect::new(30, 60, 900, 650);
    let second_place = ScreenRect::new(100, 120, 900, 650);
    f.host.set_window_geometry(f.first, first_place);
    f.host.set_window_geometry(f.second, second_place);
    f.open_tab(f.first, "third");
    assert!(f.host.select_tab_in(f.first, 0));
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["first.ass*", "third.ass"]
    );
    assert!(f.host.activate_shell_window(f.second));

    let file = f.dir.file("two.hksession");
    let saved = f.host.save_session_to(&file, true).expect("save session");
    assert_eq!(saved.windows.len(), 2);

    f.host
        .set_window_geometry(f.first, ScreenRect::new(10, 10, 700, 500));
    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.load_session_from(&file));

    let reopened = f.host.newest_visible_window().expect("second window");
    assert_eq!(f.host.window(f.first).unwrap().geometry, first_place);
    assert_eq!(f.host.window(reopened).unwrap().geometry, second_place);
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["first.ass*", "third.ass"]
    );
    assert_eq!(f.host.window_tab_titles(reopened), vec!["second.ass*"]);
    assert_eq!(f.host.active_window(), reopened);
    assert_eq!(f.host.window(reopened).unwrap().editing_title, "second.ass");
}

// parity: ShellWindowsTest::quittingBringsEveryWindowBack
#[test]
fn quitting_brings_every_window_back() {
    let mut f = TwoWindowFixture::new("quit-relaunch");
    let second_place = ScreenRect::new(100, 120, 900, 650);
    f.host.set_window_geometry(f.second, second_place);
    f.host.set_session_restore_mode(2);
    assert!(f.host.request_quit_from(f.first));
    assert!(f.host.quit_approved());
    assert!(!f.host.window(f.first).unwrap().visible);
    assert!(!f.host.window(f.second).unwrap().visible);

    let relaunched = f.relaunch(2);
    let reopened = relaunched.newest_visible_window().expect("second window");
    assert_eq!(relaunched.window_tab_titles(reopened), vec!["second.ass*"]);
    assert_eq!(relaunched.window(reopened).unwrap().geometry, second_place);
    assert_eq!(
        relaunched.window_tab_titles(ShellWindowId(0)),
        vec!["first.ass*"]
    );
}

// parity: ShellWindowsTest::quittingFromTheSecondWindowBringsEachWindowBackToItsOwnPlace
#[test]
fn quitting_from_the_second_window_brings_each_window_back_to_its_own_place() {
    let mut f = TwoWindowFixture::new("quit-second");
    let first_place = ScreenRect::new(40, 60, 900, 650);
    let second_place = ScreenRect::new(300, 200, 900, 650);
    f.host.set_window_geometry(f.first, first_place);
    f.host.set_window_geometry(f.second, second_place);
    assert_eq!(f.host.active_window(), f.second);
    f.host.set_session_restore_mode(2);
    assert!(f.host.request_quit_from(f.second));
    assert!(f.host.quit_approved());

    let relaunched = f.relaunch(2);
    let reopened = relaunched.newest_visible_window().expect("second window");
    assert_eq!(relaunched.window(reopened).unwrap().geometry, second_place);
    assert_eq!(
        relaunched.window(ShellWindowId(0)).unwrap().geometry,
        first_place
    );
}

// parity: ShellWindowsTest::aCrashRestoreReopensEveryWindow
#[test]
fn a_crash_restore_reopens_every_window() {
    let mut f = TwoWindowFixture::new("crash-restore");
    let second_place = ScreenRect::new(100, 120, 900, 650);
    f.host.set_window_geometry(f.second, second_place);
    let last_path = f.host.last_session_path();
    assert!(f.host.save_session_to(&last_path, false).is_some());

    let mut relaunched = f.relaunch(0);
    assert_eq!(relaunched.startup_offer_kind(), "crash");
    assert!(relaunched.restore_startup_session());
    let reopened = relaunched.newest_visible_window().expect("second window");
    assert_eq!(relaunched.window(reopened).unwrap().geometry, second_place);
    assert_eq!(
        relaunched.window_tab_titles(ShellWindowId(0)),
        vec!["first.ass*"]
    );
    assert_eq!(relaunched.window_tab_titles(reopened), vec!["second.ass*"]);
    assert_eq!(relaunched.active_window(), reopened);
}

// parity: ShellWindowsTest::startingWithTheLastSessionOpensEachWindowOnce
#[test]
fn starting_with_the_last_session_opens_each_window_once() {
    let mut f = TwoWindowFixture::new("open-once");
    f.host.set_session_restore_mode(2);
    let last_path = f.host.last_session_path();
    assert!(f.host.save_session_to(&last_path, true).is_some());

    let relaunched = f.relaunch(2);
    let visible = relaunched.visible_window_ids();
    assert_eq!(visible.len(), 2);
    assert_eq!(
        relaunched.window_tab_titles(ShellWindowId(0)),
        vec!["first.ass*"]
    );
    assert_eq!(
        relaunched.window_tab_titles(visible[1]),
        vec!["second.ass*"]
    );
}

// parity: ShellWindowsTest::aWindowOffEveryScreenComesBackWholeOnThePrimary
#[test]
fn a_window_off_every_screen_comes_back_whole_on_the_primary() {
    let mut f = TwoWindowFixture::new("offscreen");
    let file = f.dir.file("gone.hksession");
    let mut session = f.host.save_session_to(&file, true).expect("save session");
    assert_eq!(session.windows.len(), 2);
    let primary = f.host.primary_screen();
    session.windows[1].x = primary.right_exclusive() + 2000;
    session.windows[1].y = primary.top() + 100;
    session.windows[0].maximized = true;
    fs::write(&file, serde_json::to_vec_pretty(&session).unwrap()).expect("write modified");

    assert!(f.host.load_session_from(&file));
    let reopened = f.host.newest_visible_window().expect("second window");
    let w1 = f.host.window(reopened).unwrap();
    let w0 = f.host.window(f.first).unwrap();
    assert!(primary.contains_rect(w1.geometry));
    assert!(!w1.maximized);
    assert!(w0.maximized);
}

// parity: ShellWindowsTest::quittingKeepsTheActiveWindowsArrangementForTheNextStart
#[test]
fn quitting_keeps_the_active_windows_arrangement_for_the_next_start() {
    let mut f = TwoWindowFixture::new("quit-arrangement");
    assert!(f.host.apply_preset_in(f.second, "Timing"));
    assert_eq!(f.host.window(f.first).unwrap().preset, "Editing");
    assert_eq!(f.host.active_window(), f.second);
    assert!(f.host.save_layout_for_quit());

    let bytes = fs::read(f.host.quit_layout_path()).expect("read layout.json");
    assert_eq!(
        ProjectWindowHost::read_quit_layout_preset(&bytes).as_deref(),
        Some("Timing")
    );
    assert_eq!(f.host.window(f.first).unwrap().preset, "Editing");
}

// parity: ShellWindowsTest::closingAWindowReviewsOnlyItsTabs
#[test]
fn closing_a_window_reviews_only_its_tabs() {
    let mut f = TwoWindowFixture::new("close-review-own");
    f.edit(f.first_tab);
    f.edit(f.second_tab);

    assert!(f.host.request_close_window(f.second));
    assert_eq!(
        f.host.window(f.second).unwrap().pending_review,
        vec![f.second_tab]
    );
    assert_eq!(f.host.close_kind(), CloseKind::Window);
    assert!(f.host.window(f.first).unwrap().pending_review.is_empty());

    f.host.cancel_close_review(f.second);
    assert!(f.host.window(f.second).unwrap().visible);
    assert!(f.host.window(f.second).unwrap().is_panel_open("Grid"));
    assert!(f.host.store().session(f.second_tab).unwrap().is_dirty());

    assert!(f.host.request_close_window(f.second));
    assert_eq!(
        f.host.window(f.second).unwrap().pending_review,
        vec![f.second_tab]
    );
    assert!(f.host.discard_close_review(f.second));
    assert!(f.host.window(f.second).is_none());
    assert!(f.host.window(f.first).unwrap().visible);
    assert!(!f.host.quit_approved());
    assert_eq!(f.host.all_tabs(), vec![f.first_tab]);
    assert_eq!(f.host.active_window(), f.first);
    assert!(f.host.store().session(f.first_tab).unwrap().is_dirty());
}

// parity: ShellWindowsTest::aClosedWindowLeavesTheCrashSession
#[test]
fn a_closed_window_leaves_the_crash_session() {
    let mut f = TwoWindowFixture::new("crash-session-leave");
    assert!(f.host.request_close_window(f.second));
    assert!(f.host.window(f.second).is_none());

    let bytes = fs::read(f.host.last_session_path()).expect("read last session");
    let saved: MultiWindowSessionFile = serde_json::from_slice(&bytes).expect("parse session");
    assert!(!saved.closed);
    assert!(saved.windows.len() <= 1);
    assert_eq!(saved.tabs.len(), 1);
    assert!(saved.tabs[0].subtitles.ends_with("first.ass"));
}

// parity: ShellWindowsTest::aWindowClosedRightAfterQueuingWorkLeavesNothingBehind
#[test]
fn a_window_closed_right_after_queuing_work_leaves_nothing_behind() {
    let mut f = TwoWindowFixture::new("close-queued-work");
    f.host.queue_window_work(f.second);
    f.host.set_panel_floating(f.second, "Grid", false);
    assert!(f.host.request_close_window(f.second));
    assert!(f.host.window(f.second).is_none());
    assert!(f.host.window(f.first).unwrap().visible);
    assert!(f.host.window(f.first).unwrap().is_panel_open("Grid"));
}

// parity: ShellWindowsTest::closingTheLastWindowQuits
#[test]
fn closing_the_last_window_quits() {
    let mut f = TwoWindowFixture::new("close-last");
    assert!(f.host.request_close_window(f.second));
    assert!(f.host.window(f.second).is_none());

    f.edit(f.first_tab);
    assert!(f.host.request_close_window(f.first));
    assert_eq!(
        f.host.window(f.first).unwrap().pending_review,
        vec![f.first_tab]
    );
    assert_eq!(f.host.close_kind(), CloseKind::Quit);
    assert!(f.host.discard_close_review(f.first));
    assert!(f.host.quit_approved());
    assert!(!f.host.window(f.first).unwrap().visible);
}

// parity: ShellWindowsTest::altF4ClosesOnlyTheWindowItIsPressedIn
#[test]
fn alt_f4_closes_only_the_window_it_is_pressed_in() {
    let mut f = TwoWindowFixture::new("alt-f4-one");
    f.edit(f.first_tab);
    f.edit(f.second_tab);

    let alt_f4 = parse_accel("Alt-F4").expect("parse Alt-F4");
    assert!(f.host.handle_keystroke(f.second, &alt_f4));
    assert_eq!(
        f.host.window(f.second).unwrap().pending_review,
        vec![f.second_tab]
    );
    assert_eq!(f.host.close_kind(), CloseKind::Window);
    assert!(f.host.window(f.first).unwrap().pending_review.is_empty());

    assert!(f.host.discard_close_review(f.second));
    assert!(f.host.window(f.second).is_none());
    assert!(f.host.window(f.first).unwrap().visible);
    assert!(!f.host.quit_approved());
    assert!(f.host.store().session(f.first_tab).unwrap().is_dirty());

    let bytes = fs::read(f.host.last_session_path()).expect("read last session");
    let saved: MultiWindowSessionFile = serde_json::from_slice(&bytes).expect("parse session");
    assert!(!saved.closed);
    assert!(saved.windows.len() <= 1);
    assert_eq!(saved.tabs.len(), 1);
    assert_eq!(saved.tabs[0].window.unwrap_or(0), 0);
    assert!(saved.tabs[0].subtitles.ends_with("first.ass"));
}

// parity: ShellWindowsTest::altF4InTheLastWindowQuits
#[test]
fn alt_f4_in_the_last_window_quits() {
    let mut f = TwoWindowFixture::new("alt-f4-last");
    assert!(f.host.request_close_window(f.second));
    assert!(f.host.window(f.second).is_none());

    let alt_f4 = parse_accel("Alt-F4").expect("parse Alt-F4");
    assert!(f.host.handle_keystroke(f.first, &alt_f4));
    assert!(f.host.quit_approved());
    assert!(!f.host.window(f.first).unwrap().visible);
}

// parity: ShellWindowsTest::exitTakesAKeyInTheHotkeysSettingsAndItQuitsEveryWindow
#[test]
fn exit_takes_a_key_in_the_hotkeys_settings_and_it_quits_every_window() {
    let mut f = TwoWindowFixture::new("exit-hotkey");
    assert!(f.host.keymap().shortcut_for("GLOBAL_QUIT", None).is_none());
    f.host.rebind_hotkey("GLOBAL_QUIT", "Ctrl-Alt-Q");
    assert_eq!(
        f.host.keymap().shortcut_for("GLOBAL_QUIT", None),
        Some("Ctrl-Alt-Q")
    );
    assert_eq!(
        f.host.menu_shortcut_for(f.second, "GLOBAL_QUIT").as_deref(),
        Some("Ctrl+Alt+Q")
    );

    f.edit(f.first_tab);
    f.edit(f.second_tab);
    let quit_ks = parse_accel("Ctrl-Alt-Q").expect("parse Ctrl-Alt-Q");
    assert!(f.host.handle_keystroke(f.second, &quit_ks));
    assert_eq!(f.host.window(f.second).unwrap().pending_review.len(), 2);
    assert_eq!(f.host.close_kind(), CloseKind::Quit);
    assert!(f.host.discard_close_review(f.second));
    assert!(f.host.quit_approved());
    assert!(!f.host.window(f.first).unwrap().visible);
    assert!(!f.host.window(f.second).unwrap().visible);
}

// parity: ShellWindowsTest::quitFromAnyWindowReviewsEveryWindowOnce
#[test]
fn quit_from_any_window_reviews_every_window_once() {
    let mut f = TwoWindowFixture::new("quit-once");
    f.host.set_session_restore_mode(2);
    f.edit(f.first_tab);
    f.edit(f.second_tab);
    let reviews_before = f.host.quit_review_count();

    assert!(f.host.trigger_menu_command_in(f.second, "GLOBAL_QUIT"));
    assert_eq!(f.host.window(f.second).unwrap().pending_review.len(), 2);
    assert_eq!(f.host.close_kind(), CloseKind::Quit);
    assert_eq!(f.host.quit_review_count(), reviews_before + 1);
    assert!(f.host.window(f.first).unwrap().pending_review.is_empty());
    assert!(f.host.window(f.first).unwrap().visible);

    assert!(f.host.discard_close_review(f.second));
    assert!(f.host.quit_approved());
    assert!(!f.host.window(f.first).unwrap().visible);
    assert!(!f.host.window(f.second).unwrap().visible);

    let relaunched = f.relaunch(2);
    let reopened = relaunched.newest_visible_window().expect("second window");
    assert_eq!(relaunched.window_tab_titles(reopened), vec!["second.ass*"]);
    assert_eq!(
        relaunched.window_tab_titles(ShellWindowId(0)),
        vec!["first.ass*"]
    );
}

// parity: ShellWindowsTest::closingTheFirstWindowHidesItAsTheHost
#[test]
fn closing_the_first_window_hides_it_as_the_host() {
    let mut f = TwoWindowFixture::new("hide-first-host");
    assert!(f.host.activate_shell_window(f.first));
    f.edit(f.first_tab);

    assert!(f.host.request_close_window(f.first));
    assert_eq!(
        f.host.window(f.first).unwrap().pending_review,
        vec![f.first_tab]
    );
    assert_eq!(f.host.close_kind(), CloseKind::Window);
    assert!(f.host.discard_close_review(f.first));

    assert!(!f.host.window(f.first).unwrap().visible);
    assert_ne!(f.host.focused_window(), f.first);
    assert!(f.host.window(f.second).unwrap().visible);
    assert!(!f.host.quit_approved());
    assert_eq!(f.host.active_window(), f.second);
    assert_eq!(f.host.all_tabs(), vec![f.second_tab]);

    assert!(!f.host.activate_shell_window(f.first));
    assert_eq!(f.host.active_window(), f.second);
    f.host.add_page().expect("add page to visible window");
    assert_eq!(f.host.window(f.second).unwrap().tabs.len(), 2);
    assert!(f.host.window(f.first).unwrap().tabs.is_empty());
    assert!(!f.host.window(f.first).unwrap().visible);
}

// parity: ShellWindowsTest::aHiddenFirstWindowLeavesTheSessionAndTheLastVisibleWindowQuits
#[test]
fn a_hidden_first_window_leaves_the_session_and_the_last_visible_window_quits() {
    let mut f = TwoWindowFixture::new("hidden-first-quit");
    assert!(f.host.request_close_window(f.first));
    assert!(!f.host.window(f.first).unwrap().visible);

    f.host.set_session_restore_mode(2);
    let saved = f
        .host
        .save_session_to(&f.dir.file("hidden.hksession"), true)
        .expect("save hidden session");
    assert!(saved.windows.len() <= 1);
    assert_eq!(saved.tabs.len(), 1);
    assert!(saved.tabs[0].window.is_none());

    assert!(f.host.request_close_window(f.second));
    assert!(f.host.quit_approved());
    assert!(f.host.visible_window_ids().is_empty());

    let relaunched = f.relaunch(2);
    assert!(relaunched.newest_visible_window().is_none());
    assert_eq!(
        relaunched.window_tab_titles(ShellWindowId(0)),
        vec!["second.ass*"]
    );
}

// parity: ShellWindowsTest::aSessionOpenedLaterShowsTheFirstWindowWithItsFloatingPanels
#[test]
fn a_session_opened_later_shows_the_first_window_with_its_floating_panels() {
    let mut f = TwoWindowFixture::new("reopen-floating");
    assert!(f.host.set_panel_floating(f.first, "Audio", true));
    assert!(
        f.host
            .window(f.first)
            .unwrap()
            .has_visible_floating_panels()
    );
    let two_windows = f.dir.file("two.hksession");
    assert!(f.host.save_session_to(&two_windows, true).is_some());

    assert!(f.host.request_close_window(f.first));
    assert!(!f.host.window(f.first).unwrap().visible);
    assert!(
        !f.host
            .window(f.first)
            .unwrap()
            .has_visible_floating_panels()
    );

    assert!(f.host.load_session_from(&two_windows));
    assert!(f.host.window(f.first).unwrap().visible);
    assert!(
        f.host
            .window(f.first)
            .unwrap()
            .has_visible_floating_panels()
    );
    assert_eq!(f.host.window_tab_titles(f.first), vec!["first.ass*"]);
    let reopened = f.host.newest_visible_window().expect("second window");
    assert_eq!(f.host.window_tab_titles(reopened), vec!["second.ass*"]);
}

// parity: ShellWindowsTest::aFirstWindowHiddenWithAFloatingPanelStartsWholeAgain
#[test]
fn a_first_window_hidden_with_a_floating_panel_starts_whole_again() {
    let mut f = TwoWindowFixture::new("hidden-floating-restart");
    assert!(f.host.set_panel_floating(f.first, "Audio", true));
    assert!(
        f.host
            .window(f.first)
            .unwrap()
            .has_visible_floating_panels()
    );
    assert!(f.host.request_close_window(f.first));
    assert!(f.host.save_host_layout());

    let relaunched = f.relaunch(0);
    let w0 = relaunched.window(ShellWindowId(0)).unwrap();
    assert!(w0.visible);
    assert!(w0.is_panel_floating("Audio"));
    assert!(w0.has_visible_floating_panels());
    for panel in ["Grid", "Editor", "Video"] {
        assert!(w0.is_panel_open(panel), "{panel} should be open");
    }
}

// parity: ShellWindowsTest::theApiActsOnTheWindowLastUsed
#[test]
fn the_api_acts_on_the_window_last_used() {
    let mut f = TwoWindowFixture::new("api-last-used");
    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.api_set_panel_open("Log", true));
    assert!(f.host.window(f.first).unwrap().is_panel_open("Log"));
    assert!(f.host.api_set_panel_open("Log", false));
    assert!(!f.host.window(f.first).unwrap().is_panel_open("Log"));

    assert!(f.host.request_close_window(f.first));
    assert!(f.host.api_set_panel_open("Log", true));
    assert!(f.host.window(f.second).unwrap().is_panel_open("Log"));
    assert!(f.host.api_focus_panel("Log"));
    assert!(f.host.api_run_command("GLOBAL_SEARCH"));
    assert!(f.host.window(f.second).unwrap().is_panel_open("Search"));
    let panels = f.host.api_panels();
    assert!(panels.iter().any(|p| p.id == "Log" && p.open));
    assert!(!f.host.window(f.first).unwrap().is_panel_open("Log"));
    assert!(!f.host.window(f.first).unwrap().is_panel_open("Search"));
    assert!(!f.host.window(f.first).unwrap().visible);
    assert!(
        !f.host
            .window(f.first)
            .unwrap()
            .has_visible_floating_panels()
    );
}

// parity: ShellWindowsTest::aForwardedLaunchOpensInTheWindowLastUsed
#[test]
fn a_forwarded_launch_opens_in_the_window_last_used() {
    let mut f = TwoWindowFixture::new("forwarded-last-used");
    assert!(f.host.request_close_window(f.first));
    let third = write_subtitles(&f.dir.file("third.ass"), "third", 640, "");

    let opened = f.host.open_forwarded_paths(&[third]);
    assert_eq!(opened.len(), 1);
    assert_eq!(
        f.host.window_tab_titles(f.second),
        vec!["second.ass", "third.ass*"]
    );
    assert!(f.host.window(f.first).unwrap().tabs.is_empty());
    assert!(!f.host.window(f.first).unwrap().visible);
}

// parity: ShellWindowsTest::aTabDraggedOutOfEveryWindowOpensANewWindowHoldingIt
#[test]
fn a_tab_dragged_out_of_every_window_opens_a_new_window_holding_it() {
    let mut f = TwoWindowFixture::new("drag-out-new");
    f.side_by_side();
    let third = f.open_tab(f.first, "third");
    assert!(f.host.select_tab_in(f.first, 1));
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["first.ass", "third.ass*"]
    );
    f.edit(third);
    let line_id = f
        .host
        .store()
        .session(third)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    let mut selected = BTreeSet::new();
    selected.insert(line_id);
    let selection = Selection {
        active: Some(line_id),
        anchor: Some(line_id),
        selected,
        ..Selection::default()
    };
    f.host
        .store_mut()
        .session_mut(third)
        .unwrap()
        .set_selection(selection.clone());
    f.host.set_target_scroll(3);
    assert!(f.host.apply_preset_in(f.first, "Timing"));
    assert_eq!(f.host.window(f.first).unwrap().preset, "Timing");
    assert!(!f.host.window(f.first).unwrap().is_panel_open("Video"));
    assert!(f.host.select_tab_in(f.first, 0));
    let first_preset = f.host.window(f.first).unwrap().preset.clone();
    assert!(f.host.select_tab_in(f.first, 1));
    assert_eq!(f.host.window(f.first).unwrap().preset, "Timing");

    let cursor = f.host.store().session(third).unwrap().history_cursor();
    let revision = f.host.store().session(third).unwrap().revision();
    let reviews = f.host.quit_review_count();
    let dragged_geom = f.host.window(f.first).unwrap().geometry;

    let outcome = f.host.drop_tab_at(f.first, 1, (1200, 120));
    let TabDropOutcome::OpenedNewWindow(opened) = outcome else {
        panic!("expected new window, got {outcome:?}");
    };
    assert_ne!(opened, f.second);
    assert_eq!(f.host.window_tab_titles(opened), vec!["third.ass*"]);
    assert_eq!(f.host.window_tab_titles(f.first), vec!["first.ass*"]);
    assert_eq!(f.host.window_tab_titles(f.second), vec!["second.ass*"]);
    assert_eq!(f.host.active_window(), opened);
    let opened_geom = f.host.window(opened).unwrap().geometry;
    assert_eq!(opened_geom.width, dragged_geom.width);
    assert!(opened_geom.height >= dragged_geom.height);
    let session = f.host.store().session(third).unwrap();
    assert_eq!(session.history_cursor(), cursor);
    assert_eq!(session.revision(), revision);
    assert_eq!(session.selection(), &selection);
    assert!(session.is_dirty());
    assert_eq!(f.host.tab_shown_events().last().copied(), Some(3));
    assert_eq!(f.host.window(opened).unwrap().editor_text, "edited");
    assert_eq!(f.host.window(opened).unwrap().preset, "Timing");
    assert_eq!(f.host.window(f.first).unwrap().preset, first_preset);
    assert_eq!(f.host.document_written_count(), 0);
    assert_eq!(f.host.quit_review_count(), reviews);
    assert!(f.host.window(f.first).unwrap().pending_review.is_empty());
}

// parity: ShellWindowsTest::aTabDroppedOnAnotherWindowsBarLandsAtTheDropIndex
#[test]
fn a_tab_dropped_on_another_windows_bar_lands_at_the_drop_index() {
    let mut f = TwoWindowFixture::new("drop-other-bar");
    f.side_by_side();
    let third = f.open_tab(f.first, "third");
    f.open_tab(f.second, "fourth");
    assert!(f.host.activate_shell_window(f.first));

    let (cx, cy) = f.host.window(f.second).unwrap().tab_center(1);
    let outcome = f.host.drop_tab_at(f.first, 1, (cx - 20, cy));
    assert_eq!(outcome, TabDropOutcome::MovedToWindow(f.second, 1));
    assert_eq!(
        f.host.window_tab_titles(f.second),
        vec!["second.ass", "third.ass*", "fourth.ass"]
    );
    assert_eq!(f.host.window_tab_titles(f.first), vec!["first.ass*"]);
    assert_eq!(f.host.window_of_tab(third), Some(f.second));
    assert_eq!(f.host.newest_visible_window(), Some(f.second));
}

// parity: ShellWindowsTest::aTabDroppedOverAWindowButOffItsBarStays
#[test]
fn a_tab_dropped_over_a_window_but_off_its_bar_stays() {
    let mut f = TwoWindowFixture::new("drop-off-bar");
    f.side_by_side();
    f.open_tab(f.first, "third");

    let g = f.host.window(f.second).unwrap().geometry;
    let outcome = f.host.drop_tab_at(f.first, 1, (g.x + 150, g.y + 90));
    assert_eq!(outcome, TabDropOutcome::Stayed);
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["first.ass", "third.ass*"]
    );
    assert_eq!(f.host.window_tab_titles(f.second), vec!["second.ass*"]);
    assert_eq!(f.host.newest_visible_window(), Some(f.second));
}

// parity: ShellWindowsTest::aTabDraggedOutAndBackOntoItsOwnBarReorders
#[test]
fn a_tab_dragged_out_and_back_onto_its_own_bar_reorders() {
    let mut f = TwoWindowFixture::new("drag-reorder");
    f.side_by_side();
    f.open_tab(f.first, "third");

    let (cx, cy) = f.host.window(f.first).unwrap().tab_center(0);
    let outcome = f.host.drop_tab_at(f.first, 1, (cx - 20, cy));
    assert_eq!(outcome, TabDropOutcome::Reordered(f.first, 0));
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["third.ass*", "first.ass"]
    );
    assert_eq!(f.host.newest_visible_window(), Some(f.second));
}

// parity: ShellWindowsTest::aTabDraggedSidewaysOntoTheBarOfAWindowBesideItMovesThere
#[test]
fn a_tab_dragged_sideways_onto_the_bar_of_a_window_beside_it_moves_there() {
    let mut f = TwoWindowFixture::new("drag-sideways");
    f.host
        .set_window_geometry(f.first, ScreenRect::new(-770, 60, 790, 470));
    f.host
        .set_window_geometry(f.second, ScreenRect::new(50, 60, 790, 470));
    let third = f.open_tab(f.first, "third");
    assert!(f.host.activate_shell_window(f.first));

    let c0 = f.host.window(f.first).unwrap().tab_center(1);
    let c1 = f.host.window(f.second).unwrap().tab_center(0);
    assert_eq!(c0.1, c1.1);
    let outcome = f.host.drop_tab_at(f.first, 1, (c1.0 + 20, c1.1));
    assert!(matches!(outcome, TabDropOutcome::MovedToWindow(w, _) if w == f.second));
    assert_eq!(f.host.window_of_tab(third), Some(f.second));
    assert_eq!(f.host.window_tab_titles(f.first), vec!["first.ass*"]);
    assert_eq!(f.host.newest_visible_window(), Some(f.second));
}

// parity: ShellWindowsTest::aTabDraggedOutNearAScreenCornerOpensWholeOnThatScreen
#[test]
fn a_tab_dragged_out_near_a_screen_corner_opens_whole_on_that_screen() {
    let mut f = TwoWindowFixture::new("drag-corner");
    let screen = ScreenRect::new(0, 0, 1920, 1080);
    f.host.set_screens(vec![screen], screen);
    f.host
        .set_window_geometry(f.first, ScreenRect::new(0, 0, 800, 480));
    f.host.set_window_geometry(
        f.second,
        ScreenRect::new(screen.right_exclusive() + 400, 0, 800, 480),
    );
    f.open_tab(f.first, "third");

    let drop = (
        screen.right_exclusive() - 40,
        screen.bottom_exclusive() - 40,
    );
    let TabDropOutcome::OpenedNewWindow(opened) = f.host.drop_tab_at(f.first, 1, drop) else {
        panic!("expected new window");
    };
    let geom = f.host.window(opened).unwrap().geometry;
    assert_eq!(geom.intersected(screen), geom);
    assert!(geom.contains_point(drop.0, drop.1));
}

// parity: ShellWindowsTest::theMoveCommandsWorkFromTheTabMenuAndTheirHotkeys
#[test]
fn the_move_commands_work_from_the_tab_menu_and_their_hotkeys() {
    let mut f = TwoWindowFixture::new("move-commands");
    let third = f.open_tab(f.first, "third");
    let targets = f.host.move_tab_target_windows(f.first);
    assert_eq!(targets, vec![(f.second, "second.ass".to_owned())]);
    assert!(f.host.move_tab(third, targets[0].0, None));
    assert_eq!(
        f.host.window_tab_titles(f.second),
        vec!["second.ass", "third.ass*"]
    );

    assert!(f.host.activate_shell_window(f.second));
    assert!(
        f.host
            .trigger_menu_command_in(f.second, "GLOBAL_MOVE_TAB_TO_NEW_WINDOW")
    );
    let opened = f.host.newest_visible_window().expect("new window");
    assert_ne!(opened, f.second);
    assert_eq!(f.host.window_tab_titles(opened), vec!["third.ass*"]);
    assert_eq!(f.host.window_tab_titles(f.second), vec!["second.ass*"]);

    assert!(f.host.activate_shell_window(opened));
    assert!(
        f.host
            .trigger_menu_command_in(opened, "GLOBAL_MOVE_TAB_TO_WINDOW")
    );
    let popup = f
        .host
        .window(opened)
        .unwrap()
        .move_tab_popup_targets
        .as_ref()
        .expect("move popup open");
    let labels: Vec<&str> = popup.iter().map(|(_, title)| title.as_str()).collect();
    assert_eq!(labels, vec!["first.ass", "second.ass"]);

    assert!(f.host.trigger_move_tab_popup(opened, 0));
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["first.ass", "third.ass*"]
    );
    assert!(f.host.window(opened).is_none());
    assert_eq!(f.host.window_of_tab(third), Some(f.first));
}

// parity: ShellWindowsTest::movingAWindowsLastTabAwayClosesIt
#[test]
fn moving_a_windows_last_tab_away_closes_it() {
    let mut f = TwoWindowFixture::new("move-last-tab");
    assert!(f.host.move_tab(f.second_tab, f.first, Some(0)));
    assert!(f.host.window(f.second).is_none());
    assert_eq!(
        f.host.window_tab_titles(f.first),
        vec!["second.ass*", "first.ass"]
    );
    assert!(f.host.window(f.first).unwrap().visible);

    let opened = f
        .host
        .move_tab_to_new_window(f.first_tab, None)
        .expect("new window");
    assert!(f.host.move_tab(f.second_tab, opened, None));
    assert!(!f.host.window(f.first).unwrap().visible);
    assert_eq!(
        f.host.window_tab_titles(opened),
        vec!["first.ass", "second.ass*"]
    );
    assert!(!f.host.quit_approved());
}

// parity: ShellWindowsTest::collectFontsChecksTheActiveWindowsTabAndGoesToItsLineInItsWindow
#[test]
fn collect_fonts_checks_the_active_windows_tab_and_goes_to_its_line_in_its_window() {
    let mut f = TwoWindowFixture::new("collect-fonts");
    let one_path = write_subtitles(
        &f.dir.file("collect-one.ass"),
        "collect-one",
        640,
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fnFirstOnly}b\n",
    );
    f.host.open_file_in(f.first, &one_path).expect("open one");

    let two_path = write_subtitles(
        &f.dir.file("collect-two.ass"),
        "collect-two",
        640,
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fnSecondOnly}b\n",
    );
    let two = f.host.open_file_in(f.second, &two_path).expect("open two");
    assert!(f.host.activate_shell_window(f.second));
    assert_eq!(f.host.editing_target(), Some(two));

    let report = f
        .host
        .collect_fonts_in_active_window()
        .expect("font check report");
    let families: Vec<&str> = report.rows.iter().map(|r| r.family.as_str()).collect();
    assert_eq!(families.len(), 2, "families: {families:?}");
    assert!(families.contains(&"Arial"));
    let second_only_idx = families
        .iter()
        .position(|&fam| fam == "SecondOnly")
        .expect("SecondOnly font present");

    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.choose_collected_font(&report, second_only_idx));
    assert_eq!(f.host.active_window(), f.second);
    assert_eq!(f.host.editing_target(), Some(two));
    assert_eq!(f.host.focused_window(), f.second);
    let session = f.host.store().session(two).unwrap();
    let second_line_id = session.document().lines().nth(1).unwrap().id;
    assert_eq!(session.selection().active, Some(second_line_id));
}

#[test]
fn closing_a_window_while_first_host_is_hidden_focuses_remaining_visible_window() {
    let mut f = TwoWindowFixture::new("hidden-host-3win");
    let third = f.host.open_shell_window();
    let one_path = write_subtitles(&f.dir.file("w1.ass"), "w1", 640, "");
    let two_path = write_subtitles(&f.dir.file("w2.ass"), "w2", 640, "");
    let three_path = write_subtitles(&f.dir.file("w3.ass"), "w3", 640, "");
    f.host.open_file_in(f.first, &one_path).expect("open w1");
    f.host.open_file_in(f.second, &two_path).expect("open w2");
    f.host.open_file_in(third, &three_path).expect("open w3");

    assert!(f.host.request_close_window(f.first));
    assert!(!f.host.window(f.first).unwrap().visible);
    assert!(f.host.activate_shell_window(f.second));

    assert!(f.host.close_shell_window(f.second));
    assert_eq!(f.host.active_window(), third);
    assert_eq!(f.host.focused_window(), third);
    assert_eq!(f.host.last_used_window(), third);
}
