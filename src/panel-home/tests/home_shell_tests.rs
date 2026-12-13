#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::I18n;
use hikari_panel_home::{
    HomeAccessibleRole, HomeClock, HomeFocusTarget, HomeShellKey, HomeShellSurface,
};

static DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-home-shell-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, content).expect("write file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn en_i18n() -> I18n {
    I18n::bundled()
}

// parity: ShellTest::homePageShowsWhileNoDocumentIsOpen
#[test]
fn home_page_shows_while_no_document_is_open() {
    let dir = TempDir::new("shows");
    let episode = dir.write(
        "episode.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n",
    );
    let mut shell = HomeShellSurface::new(en_i18n(), (1280.0, 720.0));

    assert!(shell.home_visible());
    assert!(!shell.tab_bar_shown());
    assert!(!shell.docking_area_enabled());
    assert_eq!(shell.home_size(), shell.docking_area_size());
    let area = shell.docking_area_size();
    assert_eq!(shell.active_focus(), HomeFocusTarget::HomeNew);

    assert!(shell.open_file(&episode));
    assert!(!shell.home_visible());
    assert!(shell.tab_bar_shown());
    assert!(shell.docking_area_enabled());
    assert_eq!(shell.docking_area_size(), area);

    assert!(shell.review_close_tab(0).is_empty());
    shell.finish_close();
    assert!(shell.home_visible());
    assert!(!shell.tab_bar_shown());
    assert_eq!(shell.window_title(), "HikariSub");
    assert_eq!(shell.active_focus(), HomeFocusTarget::HomeRecentList);

    shell.click_home_new();
    assert!(!shell.home_visible());
    assert_eq!(shell.tabs().len(), 1);
    assert!(shell.target_untitled());

    shell.add_page();
    assert!(shell.review_close_all().is_empty());
    shell.finish_close();
    assert!(shell.home_visible());
    assert!(shell.tabs().is_empty());

    shell.set_focus(HomeFocusTarget::HomeNew);
    shell.handle_key(HomeShellKey::F6);
    assert_eq!(shell.active_focus(), HomeFocusTarget::HomeRecentList);
}

// parity: ShellTest::homePageListsTheRecentFiles
#[test]
fn home_page_lists_the_recent_files() {
    let dir = TempDir::new("recents");
    let kept = dir.write(
        "home/kept.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,k\n",
    );
    let gone = dir.write(
        "home/gone.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,g\n",
    );
    let mut shell = HomeShellSurface::new(en_i18n(), (1280.0, 720.0));
    shell.set_now(HomeClock::new(15, 10, 30, 0));

    assert!(shell.open_file(&gone));
    assert!(shell.open_file(&kept));
    fs::remove_file(&gone).expect("remove gone.ass");
    assert!(shell.review_close_all().is_empty());
    shell.finish_close();

    assert!(shell.home_visible());
    assert_eq!(shell.recent_count(), 2);
    assert!(shell.row_opened_label(0).starts_with("Today "));

    shell.set_now(HomeClock::new(14, 23, 59, 59));
    assert!(!shell.row_opened_label(0).starts_with("Today "));
    shell.advance_seconds(2);
    assert!(shell.row_opened_label(0).starts_with("Today "));

    assert!(!shell.row_missing(0));
    assert!(shell.row_missing(1));
    assert!(shell.row_remove_visible(1));
    assert!(!shell.row_remove_visible(0));

    shell.set_current_recent_index(1);
    shell.set_focus(HomeFocusTarget::HomeRecentList);
    shell.handle_key(HomeShellKey::Return);
    assert!(shell.tabs().is_empty());

    assert_eq!(shell.recent_list_accessible_name(), "Recent files");
    assert_eq!(
        shell.recent_row_accessible_role(1),
        Some(HomeAccessibleRole::ListItem)
    );
    let row_name = shell.recent_row_accessible_name(1);
    assert!(
        row_name.starts_with(&format!("gone.ass, {}", gone.display())),
        "unexpected row accessible name: {row_name}"
    );
    assert!(
        row_name.ends_with(", missing"),
        "expected missing suffix: {row_name}"
    );

    shell.set_filter_text("kept");
    assert_eq!(shell.recent_count(), 1);
    shell.set_filter_text("nothing like it");
    assert!(shell.no_match_visible());
    assert_eq!(shell.no_match_text(), "Nothing matches “nothing like it”.");
    shell.set_filter_text("");
    assert_eq!(shell.recent_count(), 2);

    assert!(shell.click_remove_row(1));
    assert_eq!(shell.recent_count(), 1);

    shell.set_focus(HomeFocusTarget::HomeRecentList);
    shell.handle_key(HomeShellKey::Delete);
    assert!(shell.no_recent_visible());
    assert!(!shell.no_match_visible());
    assert!(!shell.filter_visible());
}

// parity: ShellTest::homePageKeyboard
#[test]
fn home_page_keyboard() {
    let dir = TempDir::new("keyboard");
    let a = dir.write(
        "keys/a.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
    );
    let b = dir.write(
        "keys/b.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n",
    );
    let mut shell = HomeShellSurface::new(en_i18n(), (1280.0, 720.0));
    assert!(shell.open_file(&a));
    assert!(shell.open_file(&b));
    assert!(shell.review_close_all().is_empty());
    shell.finish_close();

    assert_eq!(shell.active_focus(), HomeFocusTarget::HomeRecentList);
    assert_eq!(shell.current_recent_index(), 0);
    assert!(!shell.row_focus_visible());

    shell.handle_key(HomeShellKey::Down);
    assert_eq!(shell.current_recent_index(), 1);
    assert!(shell.row_focus_visible());

    shell.handle_key(HomeShellKey::Home);
    assert_eq!(shell.current_recent_index(), 0);
    shell.handle_key(HomeShellKey::End);
    assert_eq!(shell.current_recent_index(), 1);

    shell.handle_key(HomeShellKey::Menu);
    assert!(shell.row_menu_open());
    assert!(shell.row_menu_open_enabled());
    assert!(!shell.row_menu_remove_missing_enabled());

    shell.handle_key(HomeShellKey::Escape);
    assert!(!shell.row_menu_open());

    shell.set_focus(HomeFocusTarget::HomeRecentList);
    let expected_reverse = [
        HomeFocusTarget::HomeFilter,
        HomeFocusTarget::HomeMore,
        HomeFocusTarget::HomeOpenVideo,
        HomeFocusTarget::HomeOpenFolder,
        HomeFocusTarget::HomeOpen,
        HomeFocusTarget::HomeNew,
        HomeFocusTarget::HomeQuickOpen,
    ];
    for expected in expected_reverse {
        shell.handle_key(HomeShellKey::ShiftTab);
        assert_eq!(shell.active_focus(), expected);
    }

    shell.set_focus(HomeFocusTarget::HomeRecentList);
    shell.handle_key(HomeShellKey::Return);
    assert!(!shell.home_visible());
    assert_eq!(shell.window_title(), "a.ass - HikariSub");
}

// parity: ShellTest::homePageRestoresTheLastSession
#[test]
fn home_page_restores_the_last_session() {
    let dir = TempDir::new("session");
    let episode = dir.write(
        "episode.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n",
    );
    let store = dir.0.join("home-session/session.json");

    {
        let mut first =
            HomeShellSurface::open_with_session_store(en_i18n(), (1280.0, 720.0), store.clone());
        assert!(first.open_file(&episode));
    }

    let mut second = HomeShellSurface::open_with_session_store(en_i18n(), (1280.0, 720.0), store);
    assert!(second.home_visible());
    let offer = second.continue_state();
    assert_eq!(offer.shows, "session");
    assert_eq!(offer.line, "1 document · episode.ass");

    assert!(second.click_continue_restore());
    assert!(!second.home_visible());
    assert_eq!(second.window_title(), "episode.ass - HikariSub");

    assert!(second.review_close_tab(0).is_empty());
    second.finish_close();
    assert!(second.home_visible());
    assert!(!second.continue_state().visible);
}

// parity: ShellTest::homePageRestoresTheLastSessionAfterTheSideBarsChange
#[test]
fn home_page_restores_the_last_session_after_the_side_bars_change() {
    let dir = TempDir::new("sidebars");
    let episode = dir.write(
        "episode.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n",
    );
    let store = dir.0.join("home-side-bars/session.json");

    {
        let mut first =
            HomeShellSurface::open_with_session_store(en_i18n(), (1280.0, 720.0), store.clone());
        assert!(first.open_file(&episode));
    }

    let mut second = HomeShellSurface::open_with_session_store(en_i18n(), (1280.0, 720.0), store);
    assert!(second.continue_state().visible);
    assert!(second.side_bars().loaded);

    second.toggle_side_bar(true);
    second.toggle_side_bar(true);
    second.resize_side_bar(false, 300.0, true);
    assert_eq!(second.side_bars().right_width, 300.0);
    assert!(second.side_bars().right_visible);

    assert!(second.click_continue_restore());
    assert!(!second.home_visible());
    assert_eq!(second.window_title(), "episode.ass - HikariSub");

    assert!(second.review_close_tab(0).is_empty());
    second.finish_close();
    assert!(second.home_visible());
}
