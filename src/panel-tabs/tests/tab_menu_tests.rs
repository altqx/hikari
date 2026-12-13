use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_tabs::{
    AssociationOfferBarController, TabBarFocusKey, TabBarView, TabWorkspaceController,
    VISUAL_TOOL_RAIL_WIDTH, filter_legacy_autosaves, to_native_path,
};
use hikari_settings::{MemoryStorage, Settings, ids};
use hikari_theme::BuiltinTheme;
use hikari_workspace::{SessionTab, write_legacy_session};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-panel-tabs-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_all(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, bytes).expect("write fixture");
}

fn write_ass(path: &Path, extra_header: &str, text: &str) -> PathBuf {
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\n{extra_header}\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
    );
    write_all(path, content.as_bytes());
    path.to_path_buf()
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

struct TabFixture {
    home: TempDir,
    dir: TempDir,
    ctrl: TabWorkspaceController,
}

impl TabFixture {
    fn new(tag: &str) -> Self {
        let home = TempDir::new(&format!("{tag}-home"));
        let dir = TempDir::new(&format!("{tag}-work"));
        let settings = Settings::new(MemoryStorage::default());
        let ctrl = TabWorkspaceController::new(home.path(), settings, I18n::bundled());
        Self { home, dir, ctrl }
    }

    fn restore_three_tabs(&mut self, video_on_tab: usize) {
        let a = write_ass(&self.dir.file("tabs/a.ass"), "", "a");
        let b = write_ass(&self.dir.file("tabs/b.ass"), "", "b");
        let c = write_ass(&self.dir.file("tabs/c.ass"), "", "c");
        let video = self.dir.file("media/a video.mkv");
        let audio = self.dir.file("sound/a.wav");
        let kf = self.dir.file("media/a.kf");
        write_all(&video, b"mkv");
        write_all(&audio, b"wav");
        write_all(&kf, b"# keyframe format v1\nfps 0\n0\n");

        let mut tabs = vec![
            SessionTab {
                subtitles: a.to_string_lossy().into_owned(),
                ..SessionTab::default()
            },
            SessionTab {
                subtitles: b.to_string_lossy().into_owned(),
                ..SessionTab::default()
            },
            SessionTab {
                subtitles: c.to_string_lossy().into_owned(),
                ..SessionTab::default()
            },
        ];
        tabs[video_on_tab].video = video.to_string_lossy().into_owned();
        if video_on_tab == 0 {
            tabs[0].audio = audio.to_string_lossy().into_owned();
            tabs[0].keyframes = kf.to_string_lossy().into_owned();
        }
        let kls_path = self.dir.file("three.kls");
        write_all(
            &kls_path,
            write_legacy_session("HikariSub 0.1.0-beta.7", true, &tabs).as_bytes(),
        );
        let rows = self
            .ctrl
            .review_session(Some(&kls_path))
            .expect("review session");
        assert!(rows.is_empty());
        self.ctrl.finish_close();
        assert_eq!(self.ctrl.titles(), vec!["a.ass", "b.ass", "c.ass"]);
        assert_eq!(self.ctrl.current_tab(), Some(2));
    }
}

// parity: TabMenuTests::menuListsTabsSaveAndFolders
#[test]
fn menu_lists_tabs_save_and_folders() {
    let mut f = TabFixture::new("menu-lists");
    f.restore_three_tabs(0);

    let menu = f.ctrl.open_tab_menu(Some(0));
    assert_eq!(
        menu.top_ids(),
        vec![
            "tabMenuSave",
            "tabMenuSaveAll",
            "|",
            "tabMenuFolders",
            "tabMenuCopyPaths",
            "subtitleComparisonMenu",
            "tabMenuSwitchTo",
            "|",
            "tabMenuMoveToNewWindow",
            "moveTabToWindowMenu",
            "|",
            "tabMenuClose",
            "tabMenuCloseOthers",
            "tabMenuCloseRight",
            "tabMenuCloseAll",
        ]
    );
    assert_eq!(menu.find("tabMenuTab0").unwrap().label, "a.ass");
    assert_eq!(menu.find("tabMenuTab2").unwrap().label, "c.ass");
    assert!(!menu.find("tabMenuTab0").unwrap().checked);
    assert!(menu.find("tabMenuTab2").unwrap().checked);
    assert!(!menu.find("tabMenuSave").unwrap().enabled);
    assert!(menu.find("tabMenuCloseRight").unwrap().enabled);

    let folder_ids: Vec<&str> = menu
        .find("tabMenuFolders")
        .unwrap()
        .children
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(
        folder_ids,
        vec![
            "tabMenuFolder_subtitles",
            "tabMenuFolder_video",
            "tabMenuFolder_audio",
            "tabMenuFolder_keyframes",
        ]
    );
    assert_eq!(
        menu.find("tabMenuFolder_subtitles").unwrap().label,
        "Subtitles"
    );
    assert_eq!(
        menu.find("tabMenuFolder_keyframes").unwrap().label,
        "Keyframes"
    );

    let copy_ids: Vec<&str> = menu
        .find("tabMenuCopyPaths")
        .unwrap()
        .children
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(
        copy_ids,
        vec![
            "tabMenuCopyPath_subtitles",
            "tabMenuCopyPath_video",
            "tabMenuCopyPath_audio",
            "tabMenuCopyPath_keyframes",
        ]
    );

    assert!(f.ctrl.trigger_tab_menu("tabMenuFolder_video"));
    assert!(f.ctrl.trigger_tab_menu("tabMenuFolder_subtitles"));
    assert_eq!(
        f.ctrl.revealed_paths(),
        &[
            to_native_path(&f.dir.file("media/a video.mkv")),
            to_native_path(&f.dir.file("tabs/a.ass")),
        ]
    );
    assert!(f.ctrl.trigger_tab_menu("tabMenuCopyPath_audio"));
    assert_eq!(
        f.ctrl.clipboard_text(),
        Some(to_native_path(&f.dir.file("sound/a.wav")).as_str())
    );
    f.ctrl.close_tab_menu();

    assert!(f.ctrl.edit_tab_first_line(1, "b2"));
    let menu1 = f.ctrl.open_tab_menu(Some(1));
    assert_eq!(
        menu1.top_ids(),
        vec![
            "tabMenuSave",
            "tabMenuSaveAll",
            "|",
            "tabMenuFolder_subtitles",
            "tabMenuCopyPath_subtitles",
            "subtitleComparisonMenu",
            "tabMenuSwitchTo",
            "|",
            "tabMenuMoveToNewWindow",
            "moveTabToWindowMenu",
            "|",
            "tabMenuClose",
            "tabMenuCloseOthers",
            "tabMenuCloseRight",
            "tabMenuCloseAll",
        ]
    );
    assert!(menu1.find("tabMenuSave").unwrap().enabled);
    assert!(menu1.find("tabMenuSaveAll").unwrap().enabled);
    assert_eq!(
        menu1.find("tabMenuFolder_subtitles").unwrap().label,
        "Show in folder"
    );
    assert_eq!(
        menu1.find("tabMenuCopyPath_subtitles").unwrap().label,
        "Copy path"
    );
    assert!(menu1.find("tabMenuFolder_video").is_none());
    assert!(f.ctrl.trigger_tab_menu("tabMenuCopyPath_subtitles"));
    assert_eq!(
        f.ctrl.clipboard_text(),
        Some(to_native_path(&f.dir.file("tabs/b.ass")).as_str())
    );
    f.ctrl.close_tab_menu();

    let menu2 = f.ctrl.open_tab_menu(Some(2));
    assert!(!menu2.find("tabMenuCloseRight").unwrap().enabled);
    f.ctrl.close_tab_menu();

    let empty_menu = f.ctrl.open_tab_menu(None);
    assert_eq!(
        empty_menu.top_ids(),
        vec![
            "tabMenuNewTab",
            "tabMenuSaveAll",
            "tabMenuSwitchTo",
            "|",
            "tabMenuCloseAll",
        ]
    );
    assert_eq!(empty_menu.find("tabMenuTab1").unwrap().label, "b.ass");
}

// parity: TabMenuTests::closeFromATabsMenu
#[test]
fn close_from_a_tabs_menu() {
    let mut f = TabFixture::new("close-from-menu");
    f.restore_three_tabs(0);
    f.ctrl.open_tab_menu(Some(0));
    assert!(f.ctrl.trigger_tab_menu("tabMenuClose"));
    assert_eq!(f.ctrl.titles(), vec!["b.ass", "c.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(1));
    f.ctrl.close_tab_menu();

    f.ctrl.open_tab_menu(None);
    assert!(f.ctrl.trigger_tab_menu("tabMenuNewTab"));
    assert_eq!(f.ctrl.titles().len(), 3);
}

// parity: TabMenuTests::closeOtherTabsAndTabsToTheRight
#[test]
fn close_other_tabs_and_tabs_to_the_right() {
    let mut f = TabFixture::new("close-others-right");
    f.restore_three_tabs(0);
    assert!(f.ctrl.edit_tab_first_line(0, "a changed"));

    f.ctrl.open_tab_menu(Some(1));
    assert!(f.ctrl.trigger_tab_menu("tabMenuCloseRight"));
    assert_eq!(f.ctrl.titles(), vec!["a.ass", "b.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(1));
    f.ctrl.close_tab_menu();

    let menu = f.ctrl.open_tab_menu(Some(1));
    assert!(!menu.find("tabMenuCloseRight").unwrap().enabled);
    assert!(f.ctrl.trigger_tab_menu("tabMenuCloseOthers"));
    assert!(f.ctrl.close_review().opened);
    assert_eq!(f.ctrl.close_review().rows.len(), 1);
    assert_eq!(f.ctrl.close_review().rows[0].title, "a.ass");
    let row_id = f.ctrl.close_review().rows[0].id;
    let before_finished = f.ctrl.close_finished_count();
    f.ctrl.resolve_close(&[(row_id, false)]);
    assert_eq!(f.ctrl.close_finished_count(), before_finished + 1);
    assert_eq!(f.ctrl.titles(), vec!["b.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(0));
}

// parity: TabMenuTests::theMenuKeyOpensTheFocusedTabsMenu
#[test]
fn the_menu_key_opens_the_focused_tabs_menu() {
    let mut f = TabFixture::new("menu-key");
    f.restore_three_tabs(0);
    assert!(f.ctrl.tab_active_focus_on_tab(2));
    assert!(!f.ctrl.tab_active_focus_on_tab(1));

    f.ctrl.handle_tab_bar_key(TabBarFocusKey::Left);
    assert_eq!(f.ctrl.focused_tab(), Some(1));
    f.ctrl.handle_tab_bar_key(TabBarFocusKey::Menu);
    assert_eq!(f.ctrl.open_menu().and_then(|m| m.tab_index), Some(1));
    f.ctrl.close_tab_menu();
    assert!(f.ctrl.open_menu().is_none());

    f.ctrl.handle_tab_bar_key(TabBarFocusKey::ShiftF10);
    assert_eq!(f.ctrl.open_menu().and_then(|m| m.tab_index), Some(1));
    assert_eq!(f.ctrl.current_tab(), Some(2));
}

// parity: TabMenuTests::choosingATabMovesItToTheFirstVisiblePlace
#[test]
fn choosing_a_tab_moves_it_to_the_first_visible_place() {
    let mut f = TabFixture::new("choose-tab-first");
    f.restore_three_tabs(0);
    let before = fs::read(f.ctrl.last_session_path()).unwrap();
    assert_eq!(f.ctrl.window_title(), "c.ass - HikariSub");
    assert_eq!(f.ctrl.active_first_line_text().as_deref(), Some("c"));

    f.ctrl.open_tab_menu(None);
    assert!(f.ctrl.trigger_tab_menu("tabMenuTab0"));
    assert_eq!(f.ctrl.titles(), vec!["a.ass", "b.ass", "c.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(0));
    assert_eq!(f.ctrl.window_title(), "a.ass - HikariSub");
    assert_eq!(f.ctrl.active_first_line_text().as_deref(), Some("a"));
    f.ctrl.close_tab_menu();

    f.ctrl.open_tab_menu(None);
    assert!(f.ctrl.trigger_tab_menu("tabMenuTab2"));
    assert_eq!(f.ctrl.titles(), vec!["c.ass", "b.ass", "a.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(0));
    let target = f.ctrl.workspace().editing_target().unwrap();
    assert_eq!(f.ctrl.workspace().title(target), Some("c.ass"));
    assert_eq!(f.ctrl.window_title(), "c.ass - HikariSub");
    assert_eq!(f.ctrl.active_first_line_text().as_deref(), Some("c"));

    assert!(f.ctrl.choose_tab(0, 1));
    assert_eq!(f.ctrl.titles(), vec!["b.ass", "c.ass", "a.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(1));
    assert_eq!(fs::read(f.ctrl.last_session_path()).unwrap(), before);
}

// parity: TabMenuTests::draggingATabReordersAndKeepsTheOrderInTheSession
#[test]
fn dragging_a_tab_reorders_and_keeps_the_order_in_the_session() {
    let mut f = TabFixture::new("drag-reorder");
    f.restore_three_tabs(2);
    assert!(f.ctrl.select_tab(0));
    assert!(f.ctrl.begin_tab_drag(0));
    assert!(f.ctrl.move_tab_drag(1));
    assert_eq!(f.ctrl.titles(), vec!["b.ass", "a.ass", "c.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(1));
    assert_eq!(
        f.ctrl.last_session_subtitles(),
        vec!["a.ass", "b.ass", "c.ass"]
    );

    assert!(f.ctrl.move_tab_drag(2));
    assert_eq!(f.ctrl.titles(), vec!["b.ass", "c.ass", "a.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(2));
    f.ctrl.finish_tab_drag();
    assert_eq!(
        f.ctrl.last_session_subtitles(),
        vec!["b.ass", "c.ass", "a.ass"]
    );
    let session = f.ctrl.last_session();
    assert_eq!(
        Path::new(&session.tabs[1].video)
            .file_name()
            .and_then(|n| n.to_str()),
        Some("a video.mkv")
    );
    assert!(session.tabs[2].video.is_empty());

    let settings = Settings::new(MemoryStorage::default());
    let mut relaunched = TabWorkspaceController::new(f.home.path(), settings, I18n::bundled());
    let rows = relaunched
        .review_session(None)
        .expect("review last session");
    assert!(rows.is_empty());
    relaunched.finish_close();
    assert_eq!(relaunched.titles(), vec!["b.ass", "c.ass", "a.ass"]);
}

// parity: TabMenuTests::saveAndSaveAllFromTheTabMenu
#[test]
fn save_and_save_all_from_the_tab_menu() {
    let mut f = TabFixture::new("save-all");
    f.restore_three_tabs(0);
    assert!(f.ctrl.edit_tab_first_line(1, "b saved"));
    f.ctrl.add_page();
    assert!(f.ctrl.edit_tab_first_line(3, "untitled one"));
    f.ctrl.add_page();
    assert!(f.ctrl.edit_tab_first_line(4, "untitled two"));
    f.ctrl.add_page();
    assert!(f.ctrl.select_tab(0));

    f.ctrl.open_tab_menu(Some(1));
    assert!(f.ctrl.trigger_tab_menu("tabMenuSave"));
    assert!(!f.ctrl.is_tab_dirty(1));
    assert!(read_text(&f.dir.file("tabs/b.ass")).contains("b saved"));
    assert_eq!(f.ctrl.current_tab(), Some(0));
    f.ctrl.close_tab_menu();

    let untitled = f.ctrl.tab_document(3).unwrap();
    let untitled2 = f.ctrl.tab_document(4).unwrap();
    assert_eq!(f.ctrl.save_route_for(untitled), "dialog");
    f.ctrl.open_tab_menu(Some(3));
    assert!(f.ctrl.trigger_tab_menu("tabMenuSave"));
    assert!(f.ctrl.save_as_dialog().visible);
    assert_eq!(f.ctrl.save_as_dialog().document, Some(untitled));
    f.ctrl.reject_save_as_dialog();
    assert!(!f.ctrl.save_as_dialog().visible);
    f.ctrl.close_tab_menu();

    assert!(f.ctrl.edit_tab_first_line(0, "a saved"));
    let queue = f.ctrl.save_all();
    assert_eq!(queue, vec![untitled, untitled2]);
    assert!(!f.ctrl.is_tab_dirty(0));
    assert!(read_text(&f.dir.file("tabs/a.ass")).contains("a saved"));

    f.ctrl.open_tab_menu(Some(0));
    assert!(f.ctrl.trigger_tab_menu("tabMenuSaveAll"));
    assert!(f.ctrl.save_as_dialog().visible);
    assert_eq!(f.ctrl.save_as_dialog().document, Some(untitled));
    f.ctrl.reject_save_as_dialog();
    assert!(f.ctrl.save_as_dialog().visible);
    assert_eq!(f.ctrl.save_as_dialog().document, Some(untitled2));
    f.ctrl.reject_save_as_dialog();
    assert!(!f.ctrl.save_as_dialog().visible);

    let chosen = f.dir.file("saved/untitled");
    assert!(f.ctrl.save_chosen_for(untitled, &chosen).is_ok());
    assert!(!f.ctrl.is_tab_dirty(3));
    assert!(read_text(&f.dir.file("saved/untitled.ass")).contains("untitled one"));
    assert_eq!(f.ctrl.titles()[3], "untitled.ass");
    assert_eq!(f.ctrl.current_tab(), Some(0));
}

// parity: TabMenuTests::closeAllTabsAsksThenReviews
#[test]
fn close_all_tabs_asks_then_reviews() {
    let mut f = TabFixture::new("close-all-asks");
    f.restore_three_tabs(0);
    assert!(f.ctrl.edit_tab_first_line(2, "c changed"));
    let before = fs::read(f.ctrl.last_session_path()).unwrap();

    f.ctrl.open_tab_menu(Some(1));
    assert!(f.ctrl.trigger_tab_menu("tabMenuCloseAll"));
    assert!(f.ctrl.close_all_prompt().visible);
    assert_eq!(f.ctrl.close_all_prompt().title, "Close all tabs");
    f.ctrl.answer_close_all_prompt("cancel");
    assert!(!f.ctrl.close_all_prompt().visible);
    assert_eq!(f.ctrl.titles().len(), 3);

    f.ctrl.open_tab_menu(Some(1));
    assert!(f.ctrl.trigger_tab_menu("tabMenuCloseAll"));
    assert!(f.ctrl.close_all_prompt().visible);
    f.ctrl.answer_close_all_prompt("close");
    assert!(f.ctrl.close_review().opened);
    assert_eq!(f.ctrl.close_review().rows.len(), 1);
    assert_eq!(f.ctrl.close_review().rows[0].title, "c.ass");
    let id = f.ctrl.close_review().rows[0].id;
    let before_finished = f.ctrl.close_finished_count();
    f.ctrl.resolve_close(&[(id, false)]);
    assert_eq!(f.ctrl.close_finished_count(), before_finished + 1);
    assert!(f.ctrl.titles().is_empty());
    assert_eq!(fs::read(f.ctrl.last_session_path()).unwrap(), before);
    assert!(!read_text(&f.dir.file("tabs/c.ass")).contains("c changed"));
}

// parity: TabMenuTests::closeAllTabsReviewsOnceAndCancelClosesNothing
#[test]
fn close_all_tabs_reviews_once_and_cancel_closes_nothing() {
    let mut f = TabFixture::new("close-all-cancel");
    f.restore_three_tabs(0);
    assert!(f.ctrl.edit_tab_first_line(0, "a changed"));
    assert!(f.ctrl.edit_tab_first_line(2, "c changed"));

    f.ctrl.open_tab_menu(Some(1));
    assert!(f.ctrl.trigger_tab_menu("tabMenuCloseAll"));
    f.ctrl.answer_close_all_prompt("close");
    assert!(f.ctrl.close_review().opened);
    assert_eq!(f.ctrl.close_review().rows.len(), 2);
    assert_eq!(f.ctrl.close_review().rows[0].title, "a.ass");
    assert_eq!(f.ctrl.close_review().rows[1].title, "c.ass");

    f.ctrl.cancel_close();
    assert!(!f.ctrl.close_review().opened);
    assert_eq!(f.ctrl.titles(), vec!["a.ass", "b.ass", "c.ass"]);
    assert!(f.ctrl.is_tab_dirty(0));
    assert!(f.ctrl.is_tab_dirty(2));
    assert_eq!(f.ctrl.current_tab(), Some(2));

    f.ctrl.open_tab_menu(Some(1));
    assert!(f.ctrl.trigger_tab_menu("tabMenuCloseAll"));
    f.ctrl.answer_close_all_prompt("close");
    assert_eq!(f.ctrl.close_review().rows.len(), 2);
    let before_finished = f.ctrl.close_finished_count();
    f.ctrl.close_without_saving();
    assert_eq!(f.ctrl.close_finished_count(), before_finished + 1);
    assert!(f.ctrl.titles().is_empty());
    assert!(f.ctrl.home_visible());
    assert!(!read_text(&f.dir.file("tabs/a.ass")).contains("a changed"));
    assert!(!read_text(&f.dir.file("tabs/c.ass")).contains("c changed"));
}

// parity: TabMenuTests::controlClickOnARecentFileShowsItInItsFolder
#[test]
fn control_click_on_a_recent_file_shows_it_in_its_folder() {
    let mut f = TabFixture::new("recent-ctrl-click");
    let file = write_ass(&f.dir.file("recent/r.ass"), "", "r");
    assert!(f.ctrl.open_file(&file));
    f.ctrl.add_page();
    let tabs = f.ctrl.titles().len();

    assert!(f.ctrl.click_recent_file(0, true, false));
    assert_eq!(f.ctrl.revealed_paths(), &[to_native_path(&file)]);
    assert_eq!(f.ctrl.titles().len(), tabs);
    assert_eq!(f.ctrl.titles().last().map(String::as_str), Some("Untitled"));

    assert!(!f.ctrl.click_recent_file(0, true, true));
    assert!(f.ctrl.click_recent_file(0, false, false));
    assert_eq!(f.ctrl.titles().last().map(String::as_str), Some("r.ass"));
    assert_eq!(f.ctrl.revealed_paths().len(), 1);
}

// parity: TabMenuTests::openSubtitlesInANewTab
#[test]
fn open_subtitles_in_a_new_tab() {
    let mut f = TabFixture::new("open-new-tab");
    let one = write_ass(&f.dir.file("new/one.ass"), "", "one");
    let two = write_ass(&f.dir.file("new/two.ass"), "", "two");
    let three = write_ass(&f.dir.file("new/three.ass"), "", "three");

    let _ = f
        .ctrl
        .settings_mut()
        .set(ids::SUBTITLES_OPEN_IN_NEW_TAB, true);
    assert!(f.ctrl.open_file(&one));
    assert_eq!(f.ctrl.titles(), vec!["one.ass"]);
    assert!(f.ctrl.edit_tab_first_line(0, "one changed"));
    assert!(f.ctrl.open_file(&two));
    assert_eq!(f.ctrl.titles(), vec!["one.ass", "two.ass"]);
    assert_eq!(f.ctrl.current_tab(), Some(1));
    assert!(f.ctrl.is_tab_dirty(0));
    assert!(!f.ctrl.close_review().opened);
    assert_eq!(f.ctrl.last_session().tabs.len(), 2);

    let _ = f
        .ctrl
        .settings_mut()
        .set(ids::SUBTITLES_OPEN_IN_NEW_TAB, false);
    assert!(f.ctrl.select_tab(0));
    let rows = f.ctrl.review_open(&three);
    assert_eq!(rows.len(), 1);
    f.ctrl.cancel_close();
    assert_eq!(f.ctrl.titles(), vec!["one.ass", "two.ass"]);
}

// parity: TabMenuTests::severalDroppedFilesOpenAsTabs
#[test]
fn several_dropped_files_open_as_tabs() {
    let mut f = TabFixture::new("drop-several");
    let b = write_ass(&f.dir.file("drop/b.ass"), "", "b");
    let a = write_ass(&f.dir.file("drop/a.ass"), "", "a");
    let c = write_ass(&f.dir.file("drop/c.srt"), "", "c");
    let video = f.dir.file("drop/v.mkv");
    write_all(&video, b"mkv");

    let res = f
        .ctrl
        .open_dropped(&[b.clone(), video.clone(), a.clone(), c.clone()]);
    assert_eq!(res.kind, "files");
    assert!(res.rows.is_empty());
    assert_eq!(f.ctrl.titles(), vec!["a.ass", "b.ass", "c.srt"]);
    assert_eq!(f.ctrl.current_tab(), Some(2));
    let folders0 = f.ctrl.tab_folders(0);
    assert_eq!(folders0.len(), 2);
    assert_eq!(folders0[1].path, to_native_path(&video));
    assert_eq!(f.ctrl.tab_folders(1).len(), 1);
    assert_eq!(
        f.ctrl.last_session_subtitles(),
        vec!["a.ass", "b.ass", "c.srt"]
    );

    f.ctrl.add_page();
    assert!(f.ctrl.edit_tab_first_line(3, "mine"));
    let res2 = f.ctrl.open_dropped(&[a.clone(), b.clone()]);
    assert_eq!(res2.rows.len(), 1);
    assert_eq!(f.ctrl.titles().len(), 4);
    f.ctrl.cancel_close();
    assert_eq!(
        f.ctrl.titles(),
        vec!["a.ass", "b.ass", "c.srt", "Untitled", "b.ass"]
    );
    assert!(f.ctrl.is_tab_dirty(3));

    assert!(f.ctrl.select_tab(3));
    let res3 = f.ctrl.open_dropped(&[a, c]);
    assert_eq!(res3.rows.len(), 1);
    let id = res3.rows[0].id;
    f.ctrl.resolve_close(&[(id, false)]);
    assert_eq!(
        f.ctrl.titles(),
        vec!["a.ass", "b.ass", "c.srt", "a.ass", "b.ass", "c.srt"]
    );
    assert_eq!(f.ctrl.current_tab(), Some(5));
}

// parity: TabMenuTests::droppedSubtitlesWithAVideoReviewADirtyUntitledTab
#[test]
fn dropped_subtitles_with_a_video_review_a_dirty_untitled_tab() {
    let mut f = TabFixture::new("drop-pair");
    let a = write_ass(&f.dir.file("pair/a.ass"), "", "a");
    let b = write_ass(&f.dir.file("pair/b.ass"), "", "b");
    let video = f.dir.file("pair/v.mkv");
    write_all(&video, b"mkv");

    f.ctrl.add_page();
    let before = f.ctrl.titles();
    let mine = before.len() - 1;
    assert!(f.ctrl.edit_tab_first_line(mine, "mine"));
    assert!(f.ctrl.target_untitled());

    let drop = vec![b.clone(), video.clone(), a.clone()];
    let res = f.ctrl.open_dropped(&drop);
    assert_eq!(res.rows.len(), 1);
    assert_eq!(f.ctrl.titles(), before);
    assert!(f.ctrl.is_tab_dirty(mine));

    f.ctrl.cancel_close();
    let mut after_cancel = before.clone();
    after_cancel.push("b.ass".to_owned());
    assert_eq!(f.ctrl.titles(), after_cancel);
    assert!(f.ctrl.is_tab_dirty(mine));
    assert!(f.ctrl.tab_folders(mine).is_empty());

    assert!(f.ctrl.select_tab(mine));
    let res2 = f.ctrl.open_dropped(&drop);
    assert_eq!(res2.rows.len(), 1);
    let id = res2.rows[0].id;
    f.ctrl.resolve_close(&[(id, false)]);

    let mut expected = before;
    expected[mine] = "a.ass".to_owned();
    expected.push("b.ass".to_owned());
    expected.push("b.ass".to_owned());
    assert_eq!(f.ctrl.titles(), expected);
    let folders = f.ctrl.tab_folders(mine);
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[1].path, to_native_path(&video));
}

// parity: TabMenuTests::associatedFilesAreOfferedAndLoaded
#[test]
fn associated_files_are_offered_and_loaded() {
    let mut f = TabFixture::new("assoc-offered");
    let folder = f.dir.file("assoc");
    write_all(&folder.join("ep.mkv"), b"mkv");
    write_all(&folder.join("audio/ep.mka"), b"mka");
    write_all(
        &folder.join("ep_keyframes.txt"),
        b"# keyframe format v1\nfps 0\n0\n24\n",
    );
    let subs = write_ass(
        &folder.join("ep.ass"),
        "Video File: ep.mkv\nAudio File: audio/ep.mka\nKeyframes File: ep_keyframes.txt\n",
        "ep",
    );

    let n = to_native_path(&folder);
    let sep = std::path::MAIN_SEPARATOR;
    assert!(f.ctrl.open_file(&subs));
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        format!(
            "Associated files:\nVideo: {n}{sep}ep.mkv\nAudio: {n}{sep}audio{sep}ep.mka\n\
             Keyframes: {n}{sep}ep_keyframes.txt\n\nVideo from directory: ep.mkv"
        )
    );
    assert_eq!(
        f.ctrl.association_bar().offer_associated_label(),
        "Load associated"
    );
    assert_eq!(
        f.ctrl.association_bar().offer_directory_label(),
        "Load from directory"
    );

    f.ctrl.load_associated_offer();
    assert!(!f.ctrl.association_bar().offering());
    assert!(f.ctrl.has_video());
    assert_eq!(
        to_native_path(Path::new(&f.ctrl.video_path())),
        format!("{n}{sep}ep.mkv")
    );
    assert_eq!(
        to_native_path(Path::new(&f.ctrl.audio_path())),
        format!("{n}{sep}audio{sep}ep.mka")
    );
    let folders = f.ctrl.tab_folders(0);
    let kinds: Vec<&str> = folders.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, vec!["subtitles", "video", "audio", "keyframes"]);
    assert_eq!(
        Path::new(&f.ctrl.last_session().tabs[0].audio)
            .file_name()
            .and_then(|s| s.to_str()),
        Some("ep.mka")
    );

    f.ctrl.add_page();
    assert!(f.ctrl.select_tab(0));
    assert!(!f.ctrl.association_bar().offering());
}

// parity: TabMenuTests::aTimecodesFileIsOfferedAndKeptInTheProjectGarbage
#[test]
fn a_timecodes_file_is_offered_and_kept_in_the_project_garbage() {
    let mut f = TabFixture::new("timecodes-garbage");
    let folder = f.dir.file("tcassoc");
    write_all(&folder.join("ep.mkv"), b"mkv");
    write_all(
        &folder.join("tc/ep.txt"),
        b"# timestamp format v2\n0\n100\n200\n300\n400\n",
    );
    let subs = write_ass(
        &folder.join("ep.ass"),
        "Video File: ep.mkv\n\n[Aegisub Project Garbage]\nAudio File: ep.mkv\nTimecodes File: tc/ep.txt\n",
        "ep",
    );
    let n = to_native_path(&folder);
    let sep = std::path::MAIN_SEPARATOR;

    assert!(f.ctrl.open_file(&subs));
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        format!(
            "Associated files:\nVideo: {n}{sep}ep.mkv\nAudio: {n}{sep}ep.mkv\n\
             Timecodes: {n}{sep}tc{sep}ep.txt\n\nVideo from directory: ep.mkv"
        )
    );
    f.ctrl.load_associated_offer();
    let expected_tc = format!("{n}{sep}tc{sep}ep.txt");
    assert_eq!(f.ctrl.timecodes_file(), expected_tc);
    assert!(f.ctrl.has_video());
    assert_eq!(
        f.ctrl.last_log_message(),
        Some(
            format!(
                "The timecodes file ends before the video does (frame 5 of {}). \
                 Later frames continue at its average frame rate.",
                f.ctrl.video_frame_count()
            )
            .as_str()
        )
    );

    f.ctrl.open_video_details();
    assert_eq!(
        f.ctrl.video_details().frame_rate_name,
        "Video stream frame rate"
    );
    assert!(f.ctrl.video_details().frame_times_visible);
    assert_eq!(f.ctrl.video_details().frame_times_text, expected_tc);

    let moved = folder.join("out/ep.ass");
    f.ctrl.save_as(&moved).expect("save moved");
    let saved_moved = read_text(&moved);
    assert!(saved_moved.contains("Timecodes File: ../tc/ep.txt"));
    assert!(saved_moved.contains("Video File: ../ep.mkv"));
    assert!(saved_moved.contains("[Script Info]\n; Script generated by HikariSub v"));

    f.ctrl.close_timecodes();
    assert_eq!(f.ctrl.video_details().frame_rate_name, "Frame rate");
    assert!(!f.ctrl.video_details().frame_times_visible);
    f.ctrl.close_video_details();

    f.ctrl.save_as(&moved).expect("resave moved");
    let saved_no_tc = read_text(&moved);
    assert!(!saved_no_tc.contains("Timecodes File"));
    assert!(saved_no_tc.contains("[Aegisub Project Garbage]"));

    let untouched = write_ass(
        &folder.join("untouched.ass"),
        "\n[Aegisub Project Garbage]\nTimecodes File: gone.txt\n",
        "u",
    );
    assert!(f.ctrl.open_file(&untouched));
    assert_eq!(
        f.ctrl.titles().last().map(String::as_str),
        Some("untouched.ass")
    );
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        "Linked files not found:\nTimecodes: gone.txt"
    );
    f.ctrl.dismiss_association_offer();
    assert!(f.ctrl.timecodes_file().is_empty());
    f.ctrl.save_as(&untouched).expect("save untouched");
    assert!(read_text(&untouched).contains("Timecodes File: gone.txt"));
}

// parity: TabMenuTests::missingLinkedFilesAreReported
#[test]
fn missing_linked_files_are_reported() {
    let mut f = TabFixture::new("missing-linked");
    let folder = f.dir.file("missing");
    write_all(
        &folder.join("gone_keyframes.txt"),
        b"# keyframe format v1\nfps 0\n0\n24\n",
    );
    let subs = write_ass(
        &folder.join("gone.ass"),
        "Video File: gone.mkv\nAudio File: audio/gone.flac\nKeyframes File: gone_keyframes.txt\n",
        "gone",
    );
    assert!(f.ctrl.open_file(&subs));
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        format!(
            "Associated files:\nKeyframes: {}{}gone_keyframes.txt\n\n\
             Linked files not found:\nVideo: gone.mkv\nAudio: audio/gone.flac",
            to_native_path(&folder),
            std::path::MAIN_SEPARATOR
        )
    );
    assert_eq!(f.ctrl.association_bar().offer_associated_label(), "Yes");
    assert_eq!(f.ctrl.association_bar().dismiss_label(), "No");
    f.ctrl.dismiss_association_offer();
    assert!(!f.ctrl.association_bar().offering());

    fs::remove_file(folder.join("gone_keyframes.txt")).expect("remove kf");
    let only = write_ass(&folder.join("only.ass"), "Video File: gone.mkv\n", "only");
    assert!(f.ctrl.open_file(&only));
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        "Linked files not found:\nVideo: gone.mkv"
    );
    assert_eq!(f.ctrl.association_bar().dismiss_label(), "OK");
    assert!(!f.ctrl.association_bar().load_associated_visible());
    assert!(!f.ctrl.association_bar().load_from_directory_visible());
    assert!(!f.ctrl.association_bar().apply_to_all_visible());
    f.ctrl.dismiss_association_offer();
    assert!(!f.ctrl.association_bar().offering());
    assert!(!f.ctrl.has_video());
}

// parity: TabMenuTests::theFoldersVideoAndApplyToAll
#[test]
fn the_folders_video_and_apply_to_all() {
    let mut f = TabFixture::new("dir-video-apply-all");
    let folder = f.dir.file("dirvideo");
    write_all(&folder.join("one.mkv"), b"mkv");
    write_all(&folder.join("two.mkv"), b"mkv");
    let one = write_ass(&folder.join("one.ass"), "", "one");
    let two = write_ass(&folder.join("two.ass"), "", "two");

    let _ = f.ctrl.open_dropped(&[one.clone(), two]);
    assert_eq!(f.ctrl.titles(), vec!["one.ass", "two.ass"]);
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        "Video from directory: two.mkv"
    );
    assert_eq!(f.ctrl.association_bar().offer_associated_label(), "");
    assert_eq!(f.ctrl.association_bar().offer_directory_label(), "Yes");

    f.ctrl.association_bar_mut().set_apply_to_all(true);
    f.ctrl.dismiss_association_offer();
    assert!(!f.ctrl.association_bar().offering());

    assert!(f.ctrl.select_tab(0));
    assert!(!f.ctrl.association_bar().offering());
    assert!(!f.ctrl.has_video());

    f.ctrl.association_bar_mut().clear_batch_answer();
    assert!(f.ctrl.select_tab(1));
    let rows = f.ctrl.review_open(&one);
    assert!(rows.is_empty());
    f.ctrl.finish_close();
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        "Video from directory: one.mkv"
    );
    f.ctrl.load_directory_offer();
    assert!(f.ctrl.has_video());
    assert_eq!(
        Path::new(&f.ctrl.video_path())
            .file_name()
            .and_then(|n| n.to_str()),
        Some("one.mkv")
    );
}

// parity: TabMenuTests::lyricsAreOfferedTheFoldersVideo
#[test]
fn lyrics_are_offered_the_folders_video() {
    let mut f = TabFixture::new("lyrics-video");
    let folder = f.dir.file("lyricsvideo");
    write_all(&folder.join("song.mkv"), b"mkv");
    let lrc = folder.join("song.lrc");
    write_all(&lrc, b"[00:01.00]<00:01.00>la <00:02.00>la\n");

    assert!(f.ctrl.open_file(&lrc));
    assert_eq!(f.ctrl.titles().last().map(String::as_str), Some("song.ass"));
    assert!(f.ctrl.association_bar().offering());
    assert_eq!(
        f.ctrl.association_bar().offer_text(),
        "Video from directory: song.mkv"
    );
    f.ctrl.dismiss_association_offer();
    assert!(!f.ctrl.association_bar().offering());
}

// parity: TabMenuTests::escapeInTheQuestionAnswersNo
#[test]
fn escape_in_the_question_answers_no() {
    let mut f = TabFixture::new("escape-no");
    let folder = f.dir.file("escape");
    write_all(&folder.join("esc.mkv"), b"mkv");
    let subs = write_ass(&folder.join("esc.ass"), "", "esc");

    assert!(f.ctrl.open_file(&subs));
    assert!(f.ctrl.association_bar().offering());
    assert!(f.ctrl.association_bar().apply_to_all_visible());
    assert!(f.ctrl.association_bar_mut().handle_escape());
    assert!(!f.ctrl.association_bar().offering());
    assert!(!f.ctrl.has_video());
}

// parity: TabMenuTests::theQuestionIsOpaqueBesideTheToolRail
#[test]
fn the_question_is_opaque_beside_the_tool_rail() {
    let mut f = TabFixture::new("opaque-rail");
    let folder = f.dir.file("opaque");
    write_all(&folder.join("op.mkv"), b"mkv");
    let subs = write_ass(&folder.join("op.ass"), "Video File: op.mkv\n", "op");

    assert!(f.ctrl.open_file(&subs));
    assert!(f.ctrl.association_bar().offering());
    let layout = f
        .ctrl
        .association_bar()
        .layout(900.0, 520.0, VISUAL_TOOL_RAIL_WIDTH);
    assert!(!layout.offer_rect.intersects(&layout.rail_rect));
    assert_eq!(layout.offer_rect.left(), layout.rail_rect.right());
    let rgba = AssociationOfferBarController::background_rgba(BuiltinTheme::Dark);
    assert_eq!(rgba[3], 255);
    f.ctrl.dismiss_association_offer();
    assert!(!f.ctrl.association_bar().offering());
}

// parity: TabMenuTests::aVideoOffersItsSubtitles
#[test]
fn a_video_offers_its_subtitles() {
    let mut f = TabFixture::new("video-offers-subs");
    let folder = f.dir.file("withsubs");
    let video = folder.join("show.mkv");
    write_all(&video, b"mkv");
    write_ass(&folder.join("show.ass"), "Video File: show.mkv\n", "show");

    let offered = f.ctrl.open_video_file(&video);
    assert!(offered.is_some());
    assert!(f.ctrl.subtitles_prompt().visible);
    assert_eq!(
        f.ctrl.subtitles_prompt().text,
        "Open “show.ass” with the video?"
    );
    f.ctrl.answer_subtitles_from_video_prompt("both");
    assert_eq!(f.ctrl.titles(), vec!["show.ass"]);
    assert!(!f.ctrl.association_bar().offering());
    assert!(f.ctrl.has_video());
    assert_eq!(
        Path::new(&f.ctrl.video_path())
            .file_name()
            .and_then(|n| n.to_str()),
        Some("show.mkv")
    );
    assert!(f.ctrl.open_video_file(&video).is_none());
}

// parity: TabMenuTests::legacyAutosavesOpenAsCopies
#[test]
fn legacy_autosaves_open_as_copies() {
    let mut f = TabFixture::new("legacy-autosaves");
    let subs = f.home.file("Subs");
    let older = write_ass(&subs.join("episode_0_1.ass"), "", "older");
    let _ = fs::File::options()
        .write(true)
        .open(&older)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        });
    let newer = write_ass(&subs.join("episode_0_2.ass"), "", "newer");
    write_ass(&subs.join("other_1_1.ass"), "", "other");
    let older_bytes = fs::read(&older).unwrap();
    let newer_bytes = fs::read(&newer).unwrap();

    let files = f.ctrl.legacy_autosaves();
    assert_eq!(files.len(), 2);
    let ep = files.iter().find(|e| e.name == "episode.ass").unwrap();
    assert_eq!(ep.versions.len(), 2);
    assert_eq!(filter_legacy_autosaves(&files, "EPI ass", true).len(), 1);
    assert_eq!(filter_legacy_autosaves(&files, "epi zzz", true).len(), 0);
    assert_eq!(filter_legacy_autosaves(&files, "epi zzz", false).len(), 1);
    assert_eq!(filter_legacy_autosaves(&files, "", true).len(), 2);

    f.ctrl.show_autosaves_dialog();
    assert!(f.ctrl.autosaves_dialog().visible);
    f.ctrl.autosaves_dialog_mut().set_search("episode");
    assert_eq!(f.ctrl.autosaves_dialog().filtered.len(), 1);
    f.ctrl.autosaves_dialog_mut().set_search("subs");
    assert_eq!(f.ctrl.autosaves_dialog().filtered.len(), 2);
    f.ctrl.autosaves_dialog_mut().set_search("subs episode");
    assert_eq!(f.ctrl.autosaves_dialog().filtered.len(), 1);
    assert!(!f.ctrl.autosaves_dialog().can_delete(0));

    let older_idx = f.ctrl.autosaves_dialog().filtered[0]
        .versions
        .iter()
        .position(|v| v.file.file_name().and_then(|n| n.to_str()) == Some("episode_0_1.ass"))
        .expect("older version");
    assert!(f.ctrl.open_legacy_autosave_copy(0, older_idx));
    assert!(!f.ctrl.autosaves_dialog().visible);
    assert_eq!(
        f.ctrl.titles().last().map(String::as_str),
        Some("episode_0_1.ass (recovered)")
    );
    assert!(f.ctrl.target_untitled());
    let cur = f.ctrl.current_tab().unwrap();
    assert!(f.ctrl.is_tab_dirty(cur));
    assert_eq!(f.ctrl.active_first_line_text().as_deref(), Some("older"));
    assert_eq!(fs::read(&older).unwrap(), older_bytes);
    assert_eq!(fs::read(&newer).unwrap(), newer_bytes);
}

// parity: TabMenuTests::legacyAutosavesComeFromTheLegacyRoot
#[test]
fn legacy_autosaves_come_from_the_legacy_root() {
    let mut f = TabFixture::new("legacy-root");
    let legacy_subs = f.dir.file("HikariSub/Legacy/Subs");
    write_ass(&legacy_subs.join("legacy_0_1.ass"), "", "legacy");
    write_ass(&f.home.file("Subs/own_0_1.ass"), "", "own");
    f.ctrl
        .set_legacy_subs_dirs(vec![legacy_subs.clone(), f.home.file("Subs")]);

    let files = f.ctrl.legacy_autosaves();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "legacy.ass");
    assert_eq!(
        files[0].versions[0].file.parent(),
        Some(legacy_subs.as_path())
    );
}

// parity: TabMenuTests::legacyAutosavesComeFromTheImportedRoot
#[test]
fn legacy_autosaves_come_from_the_imported_root() {
    let mut f = TabFixture::new("imported-root");
    let imported_subs = f.dir.file("Imported/Subs");
    write_ass(&imported_subs.join("picked_0_1.ass"), "", "picked");
    f.ctrl
        .set_legacy_subs_dirs(vec![imported_subs, f.home.file("Subs")]);

    let files = f.ctrl.legacy_autosaves();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "picked.ass");
}

// parity: TabMenuTests::noLegacySubsFolderLogsNothing
#[test]
fn no_legacy_subs_folder_logs_nothing() {
    let mut f = TabFixture::new("no-subs-folder");
    let subs = f.home.file("Subs");
    assert!(!subs.exists());
    let before = f.ctrl.log_history();
    assert!(f.ctrl.legacy_autosaves().is_empty());
    f.ctrl.show_autosaves_dialog();
    assert!(f.ctrl.autosaves_dialog().visible);
    assert_eq!(f.ctrl.log_history(), before);
    assert!(!f.ctrl.log_history().contains("auto save folder"));

    fs::create_dir_all(&subs).expect("create empty Subs dir");
    assert!(f.ctrl.legacy_autosaves().is_empty());
    #[cfg(windows)]
    assert_eq!(
        f.ctrl.last_log_message(),
        Some("The autosave folder is empty.")
    );
    #[cfg(not(windows))]
    assert_eq!(
        f.ctrl.last_log_message(),
        Some("The autosave folder cannot be opened.")
    );
}

// parity: ShellTest::tabShortcutsFollowTheRegistry
#[test]
fn tab_shortcuts_follow_the_registry() {
    let mut f = TabFixture::new("tab-shortcuts");
    let ep = write_ass(&f.dir.file("episode.ass"), "", "ep");
    assert!(f.ctrl.open_file(&ep));
    assert_eq!(
        f.ctrl.dispatch_shortcut("Ctrl-T").as_deref(),
        Some("GLOBAL_ADD_PAGE")
    );
    assert_eq!(f.ctrl.titles().len(), 2);
    assert_eq!(f.ctrl.current_tab(), Some(1));

    assert_eq!(
        f.ctrl.dispatch_shortcut("Ctrl-PgDn").as_deref(),
        Some("GLOBAL_NEXT_TAB")
    );
    assert_eq!(f.ctrl.current_tab(), Some(0));

    f.ctrl.rebind_global_hotkey("GLOBAL_NEXT_TAB", "Alt-PgDn");
    assert!(
        f.ctrl
            .settings()
            .list(ids::SHORTCUTS_HOTKEYS)
            .contains(&"GLOBAL_NEXT_TAB G=Alt-PgDn".to_owned())
    );

    assert_eq!(f.ctrl.dispatch_shortcut("Ctrl-PgDn"), None);
    assert_eq!(f.ctrl.current_tab(), Some(0));

    assert_eq!(
        f.ctrl.dispatch_shortcut("Alt-PgDn").as_deref(),
        Some("GLOBAL_NEXT_TAB")
    );
    assert_eq!(f.ctrl.current_tab(), Some(1));

    assert_eq!(
        f.ctrl.dispatch_shortcut("Ctrl-PgUp").as_deref(),
        Some("GLOBAL_PREVIOUS_TAB")
    );
    assert_eq!(f.ctrl.current_tab(), Some(0));
}

#[test]
fn headless_tab_bar_view_renders_cleanly() {
    let mut f = TabFixture::new("headless-tab-bar");
    f.restore_three_tabs(0);
    let ctrl = f.ctrl;
    hikari_test_support::run_headless(|session| async move {
        let win = session
            .open_window(hikari_test_support::viewport(800, 120), move |_w, cx| {
                cx.new(|cx| TabBarView::new(ctrl, BuiltinTheme::Dark, cx))
            })
            .await
            .expect("open tab bar window");
        let frame = session.capture_frame(win).expect("capture tab bar frame");
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless tab bar render");
}
