use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_explorer::{
    ExplorerFocusTarget, ExplorerKey, ExplorerOpenOutcome, ExplorerPanelController,
    ExplorerPanelView, explorer_panel_descriptor, to_native_path,
};
use hikari_settings::{MemoryStorage, Settings, ids};
use hikari_shell::hotkey_id_of;
use hikari_theme::BuiltinTheme;
use hikari_workspace::explorer_model::ExplorerOpError;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-panel-explorer-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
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
    fs::write(path, bytes).expect("write fixture file");
}

fn ass(text: &str) -> Vec<u8> {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
    )
    .into_bytes()
}

struct ExplorerFixture {
    dir: TempDir,
    project: PathBuf,
    trash_dir: PathBuf,
    ctrl: ExplorerPanelController,
}

impl ExplorerFixture {
    fn new(tag: &str) -> Self {
        let dir = TempDir::new(tag);
        let project = dir.file("project");
        let trash_dir = dir.file("trash");
        fs::create_dir_all(&trash_dir).expect("create trash dir");

        write_all(&project.join("ep01.ass"), &ass("one"));
        write_all(&project.join("ep02.ass"), &ass("two"));
        write_all(
            &project.join("ep01_keyframes.txt"),
            b"# keyframe format v1\nfps 0\n0\n12\n",
        );
        write_all(&project.join("ep01.mkv.lwi"), b"index");
        write_all(&project.join("readme.md"), b"notes");
        write_all(&project.join("fonts/Font.ttf"), b"font");
        write_all(&project.join(".hikari/project.toml"), b"version = 1\n");

        let settings = Settings::new(MemoryStorage::default());
        let mut ctrl = ExplorerPanelController::new(settings, I18n::bundled());
        let trash_root = trash_dir.clone();
        ctrl.set_trash_handler(Arc::new(move |src: &Path| {
            let name = src.file_name().ok_or(ExplorerOpError::TrashFailed)?;
            fs::rename(src, trash_root.join(name)).map_err(|_| ExplorerOpError::TrashFailed)
        }));

        Self {
            dir,
            project,
            trash_dir,
            ctrl,
        }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.project.join(rel)
    }

    fn open_project(&mut self) {
        assert!(self.ctrl.open_project(&self.project));
        assert!(self.ctrl.dock_open());
        assert_eq!(self.ctrl.model().folder(), self.project.as_path());
    }

    fn row_of(&self, name: &str) -> usize {
        self.ctrl
            .row_by_name(name)
            .unwrap_or_else(|| panic!("expected explorer row {name:?}"))
    }

    fn menu_action(&mut self, name: &str, item: &str) {
        let idx = self.row_of(name);
        let menu = self.ctrl.row_menu_for(idx);
        let entry = menu
            .iter()
            .find(|m| m.id == item)
            .unwrap_or_else(|| panic!("missing menu item {item}"));
        assert!(entry.enabled, "menu item {item} must be enabled");
        let _ = self.ctrl.trigger_row_menu_action(idx, item);
    }
}

// parity: ExplorerPanelTests::theExplorerOpensLeftOfTheGridWithTheProject
#[test]
fn the_explorer_opens_left_of_the_grid_with_the_project() {
    assert_eq!(hotkey_id_of("GLOBAL_SHOW_EXPLORER"), Some(5337));
    let mut f = ExplorerFixture::new("opens-left");
    assert!(!f.ctrl.dock_open());
    f.ctrl.show_explorer();
    assert!(f.ctrl.is_empty_state());
    f.ctrl.close_dock();
    assert!(!f.ctrl.dock_open());

    f.open_project();
    let (left, right) = f.ctrl.explorer_bounds().expect("explorer dock open");
    assert!(right <= f.ctrl.grid_left() + 1.0);
    assert!(right - left >= 180.0);
    assert!(f.ctrl.home_visible());
    assert!(f.ctrl.home_left() >= right - 1.0);

    assert!(f.ctrl.row_by_name("ep01.ass").is_some());
    assert!(f.ctrl.row_by_name("Project settings").is_some());
    assert!(f.ctrl.row_by_name("readme.md").is_none());
    assert!(f.ctrl.row_by_name("ep01.mkv.lwi").is_none());

    f.ctrl.close_project();
    assert!(!f.ctrl.dock_open());
    assert_eq!(f.ctrl.model().count(), 0);
}

// parity: ExplorerPanelTests::theCommandShowsTheExplorer
#[test]
fn the_command_shows_the_explorer() {
    let mut f = ExplorerFixture::new("command-shows");
    f.open_project();
    f.ctrl.close_dock();
    assert!(!f.ctrl.dock_open());

    let desc = explorer_panel_descriptor();
    assert_eq!(desc.toggle_command.as_deref(), Some("GLOBAL_SHOW_EXPLORER"));
    assert_eq!(hotkey_id_of("GLOBAL_SHOW_EXPLORER"), Some(5337));
    f.ctrl.show_explorer();
    assert!(f.ctrl.dock_open());
}

// parity: ExplorerPanelTests::doubleClickOpensSubtitlesInATabOnce
#[test]
fn double_click_opens_subtitles_in_a_tab_once() {
    let mut f = ExplorerFixture::new("double-click-once");
    f.open_project();

    let ep01 = f.row_of("ep01.ass");
    assert!(matches!(
        f.ctrl.activate_row(ep01),
        ExplorerOpenOutcome::OpenedSubtitle(_)
    ));
    assert!(f.ctrl.tab_titles().contains(&"ep01.ass".to_owned()));

    let ep02 = f.row_of("ep02.ass");
    assert!(matches!(
        f.ctrl.activate_row(ep02),
        ExplorerOpenOutcome::OpenedSubtitle(_)
    ));
    assert_eq!(f.ctrl.current_tab_title(), Some("ep02.ass"));
    let tabs = f.ctrl.tab_titles().len();

    let ep01_again = f.row_of("ep01.ass");
    let _ = f.ctrl.activate_row(ep01_again);
    assert_eq!(f.ctrl.current_tab_title(), Some("ep01.ass"));
    assert_eq!(f.ctrl.tab_titles().len(), tabs);
}

// parity: ExplorerPanelTests::openInThisTabReplacesTheTab
#[test]
fn open_in_this_tab_replaces_the_tab() {
    let mut f = ExplorerFixture::new("open-in-this-tab");
    f.open_project();

    f.menu_action("ep01.ass", "explorerMenuOpenNewTab");
    assert_eq!(f.ctrl.current_tab_title(), Some("ep01.ass"));
    let tabs = f.ctrl.tab_titles().len();

    f.menu_action("ep02.ass", "explorerMenuOpenHere");
    assert_eq!(f.ctrl.current_tab_title(), Some("ep02.ass"));
    assert_eq!(f.ctrl.tab_titles().len(), tabs);
    assert!(!f.ctrl.tab_titles().contains(&"ep01.ass".to_owned()));
}

// parity: ExplorerPanelTests::openInTabOpensANewCurrentTabOrReplacesAnUntouchedUntitled
#[test]
fn open_in_tab_opens_a_new_current_tab_or_replaces_an_untouched_untitled() {
    let mut f = ExplorerFixture::new("replaces-untitled");
    f.open_project();
    f.ctrl.add_untitled_page();
    assert_eq!(f.ctrl.tab_titles().len(), 1);
    assert!(f.ctrl.target_untitled());

    let _ = f.ctrl.open_in_tab(&f.at("ep01.ass"));
    assert_eq!(f.ctrl.tab_titles(), vec!["ep01.ass"]);

    let _ = f.ctrl.open_in_tab(&f.at("ep02.ass"));
    assert_eq!(f.ctrl.current_tab_title(), Some("ep02.ass"));
    assert_eq!(f.ctrl.tab_titles(), vec!["ep01.ass", "ep02.ass"]);
}

// parity: ExplorerPanelTests::rightStepsAFrameUnlessTheExplorerHasFocus
#[test]
fn right_steps_a_frame_unless_the_explorer_has_focus() {
    let mut f = ExplorerFixture::new("right-steps-focus");
    write_all(&f.at("raw.mkv"), b"mkv-fixture");
    f.open_project();

    let raw = f.row_of("raw.mkv");
    assert!(matches!(
        f.ctrl.activate_row(raw),
        ExplorerOpenOutcome::OpenedVideo(_)
    ));
    assert!(f.ctrl.video().has_video);

    f.ctrl.set_focus(ExplorerFocusTarget::Video);
    let frame = f.ctrl.video().frame;
    let _ = f.ctrl.handle_key(ExplorerKey::Right);
    assert_eq!(f.ctrl.video().frame, frame + 1);

    let ep01 = f.row_of("ep01.ass");
    f.ctrl.click_row(ep01);
    assert_eq!(f.ctrl.focus(), ExplorerFocusTarget::ExplorerList);
    let _ = f.ctrl.handle_key(ExplorerKey::Right);
    assert_eq!(f.ctrl.video().frame, frame + 1);
}

// parity: ExplorerPanelTests::mediaFilesBecomeTheTabsMedia
#[test]
fn media_files_become_the_tabs_media() {
    let mut f = ExplorerFixture::new("media-files");
    write_all(&f.at("raw.mkv"), b"mkv-fixture");
    write_all(&f.at("music.mka"), b"mka-fixture");
    f.open_project();

    let raw = f.row_of("raw.mkv");
    assert!(matches!(
        f.ctrl.activate_row(raw),
        ExplorerOpenOutcome::OpenedVideo(_)
    ));
    assert!(f.ctrl.video().has_video);

    let kf = f.row_of("ep01_keyframes.txt");
    assert!(matches!(
        f.ctrl.activate_row(kf),
        ExplorerOpenOutcome::LoadedKeyframes(_)
    ));
    assert_eq!(f.ctrl.video().keyframes, vec![0, 12]);

    f.menu_action("music.mka", "explorerMenuOpenHere");
    assert!(f.ctrl.video().audio_ready);
    assert!(
        f.ctrl
            .video()
            .audio_path
            .as_deref()
            .is_some_and(|p| p.ends_with("music.mka"))
    );
}

// parity: ExplorerPanelTests::theProjectSettingsRowOpensTheProjectTab
#[test]
fn the_project_settings_row_opens_the_project_tab() {
    let mut f = ExplorerFixture::new("project-settings-row");
    f.open_project();

    let ps = f.row_of("Project settings");
    assert_eq!(
        f.ctrl.activate_row(ps),
        ExplorerOpenOutcome::OpenedProjectSettings
    );
    assert!(f.ctrl.settings_dialog_open());
    assert!(f.ctrl.settings_project_tab());
    f.ctrl.close_settings_dialog();
    assert!(!f.ctrl.settings_dialog_open());
}

// parity: ExplorerPanelTests::renameWithF2
#[test]
fn rename_with_f2() {
    let mut f = ExplorerFixture::new("rename-f2");
    f.open_project();

    let ep02 = f.row_of("ep02.ass");
    f.ctrl.click_row(ep02);
    let _ = f.ctrl.handle_key(ExplorerKey::F2);
    assert_eq!(f.ctrl.focus(), ExplorerFocusTarget::ExplorerInlineField);
    assert_eq!(
        f.ctrl.inline_edit().expect("rename edit").selected_text(),
        "ep02"
    );

    f.ctrl.type_text("ep01");
    assert!(
        f.ctrl
            .inline_edit()
            .and_then(|e| e.problem.as_deref())
            .is_some_and(|p| !p.is_empty())
    );
    let _ = f.ctrl.handle_key(ExplorerKey::Enter);
    assert!(f.at("ep02.ass").exists());

    let _ = f.ctrl.handle_key(ExplorerKey::Backspace);
    f.ctrl.type_text("3");
    let _ = f.ctrl.handle_key(ExplorerKey::Enter);
    assert!(f.at("ep03.ass").exists());
    assert!(!f.at("ep02.ass").exists());
    assert!(f.ctrl.row_by_name("ep03.ass").is_some());
    assert_eq!(
        f.ctrl.model().current_path(),
        Some(f.at("ep03.ass").as_path())
    );
}

// parity: ExplorerPanelTests::deleteMovesToTheTrashAfterAsking
#[test]
fn delete_moves_to_the_trash_after_asking() {
    let mut f = ExplorerFixture::new("delete-trash");
    f.open_project();

    let ep02 = f.row_of("ep02.ass");
    f.ctrl.click_row(ep02);
    let _ = f.ctrl.handle_key(ExplorerKey::Delete);
    assert!(f.ctrl.trash_prompt().is_some());
    assert_eq!(f.ctrl.answer_trash_prompt(false), Ok(false));
    assert!(f.at("ep02.ass").exists());

    f.menu_action("ep02.ass", "explorerMenuTrash");
    assert!(f.ctrl.trash_prompt().is_some());
    assert_eq!(f.ctrl.answer_trash_prompt(true), Ok(true));
    assert!(!f.at("ep02.ass").exists());
    assert!(f.trash_dir.join("ep02.ass").exists());
    assert!(f.ctrl.row_by_name("ep02.ass").is_none());
}

// parity: ExplorerPanelTests::theRowMenuEndsWithTheTrashAndThePanelMenuHoldsTheTools
#[test]
fn the_row_menu_ends_with_the_trash_and_the_panel_menu_holds_the_tools() {
    let mut f = ExplorerFixture::new("menus");
    write_all(
        &f.at(".hikari/project.toml"),
        b"version = 1\n[explorer]\nexclude = [\"*.md\"]\n",
    );
    f.open_project();

    let ep01 = f.row_of("ep01.ass");
    let row_menu = f.ctrl.row_menu_for(ep01);
    let row_ids: Vec<&str> = row_menu.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        row_ids,
        vec![
            "explorerMenuOpenNewTab",
            "explorerMenuOpenHere",
            "|",
            "explorerMenuShowInFolder",
            "explorerMenuCopyPath",
            "|",
            "explorerMenuNewFile",
            "explorerMenuRename",
            "|",
            "explorerMenuTrash",
        ]
    );
    assert_eq!(
        row_menu.last().expect("trash item").label,
        "Move to the trash…"
    );

    let panel_menu = f.ctrl.panel_options_menu();
    let panel_ids: Vec<&str> = panel_menu.iter().take(5).map(|m| m.id.as_str()).collect();
    assert_eq!(
        panel_ids,
        vec![
            "panelOptions_explorerNewFile",
            "panelOptions_explorerRefresh",
            "panelOptions_explorerGroupByName",
            "panelOptions_explorerAllFiles",
            "|",
        ]
    );

    assert!(!f.ctrl.model().all_files());
    f.ctrl
        .trigger_panel_menu_action("panelOptions_explorerAllFiles");
    assert!(f.ctrl.model().all_files());
    assert!(f.ctrl.row_by_name("ep01.mkv.lwi").is_some());

    assert!(!f.ctrl.model().group_by_name());
    f.ctrl
        .trigger_panel_menu_action("panelOptions_explorerGroupByName");
    assert!(f.ctrl.model().group_by_name());

    let refreshed_panel_menu = f.ctrl.panel_options_menu();
    assert!(
        refreshed_panel_menu
            .iter()
            .find(|m| m.id == "panelOptions_explorerGroupByName")
            .expect("group by name item")
            .checked
    );

    f.ctrl
        .trigger_panel_menu_action("panelOptions_explorerNewFile");
    assert!(f.ctrl.inline_edit().is_some());
    assert_eq!(f.ctrl.focus(), ExplorerFocusTarget::ExplorerInlineField);
}

// parity: ExplorerPanelTests::newSubtitleFileHereCreatesAndOpensIt
#[test]
fn new_subtitle_file_here_creates_and_opens_it() {
    let mut f = ExplorerFixture::new("new-sub-file");
    f.open_project();

    f.menu_action("fonts", "explorerMenuNewFile");
    assert_eq!(f.ctrl.focus(), ExplorerFocusTarget::ExplorerInlineField);
    assert_eq!(
        f.ctrl.inline_edit().expect("new file edit").selected_text(),
        "untitled"
    );
    f.ctrl.type_text("ep05");
    let _ = f.ctrl.handle_key(ExplorerKey::Enter);
    assert!(f.at("fonts/ep05.ass").exists());
    assert_eq!(f.ctrl.current_tab_title(), Some("ep05.ass"));
    assert!(f.ctrl.row_by_name("ep05.ass").is_some());
}

// parity: ExplorerPanelTests::showInFolderAndCopyPathUseTheNativePath
#[test]
fn show_in_folder_and_copy_path_use_the_native_path() {
    let mut f = ExplorerFixture::new("native-path");
    f.open_project();

    f.menu_action("ep01.ass", "explorerMenuShowInFolder");
    let expected = to_native_path(&f.at("ep01.ass"));
    assert_eq!(f.ctrl.revealed_paths(), std::slice::from_ref(&expected));

    f.menu_action("ep01.ass", "explorerMenuCopyPath");
    assert_eq!(f.ctrl.clipboard_text(), Some(expected.as_str()));
}

// parity: ExplorerPanelTests::theHeaderTogglesAreTheUsersAndTheExcludesTheProjects
#[test]
fn the_header_toggles_are_the_users_and_the_excludes_the_projects() {
    let mut f = ExplorerFixture::new("header-toggles");
    write_all(
        &f.at(".hikari/project.toml"),
        b"version = 1\n[explorer]\nexclude = [\"*.md\"]\n",
    );
    f.open_project();
    assert_eq!(f.ctrl.model().excludes(), &["*.md"]);

    f.ctrl.toggle_all_files();
    assert!(f.ctrl.row_by_name("ep01.mkv.lwi").is_some());
    assert!(f.ctrl.row_by_name("readme.md").is_none());
    assert!(f.ctrl.settings().boolean(ids::EXPLORER_ALL_FILES));

    f.ctrl.toggle_group_by_name();
    assert!(f.ctrl.model().group_by_name());
    assert!(f.ctrl.settings().boolean(ids::EXPLORER_GROUP_BY_NAME));
    assert!(f.ctrl.row_by_name("ep01_keyframes.txt").is_none());
    let ep01 = f.row_of("ep01.ass");
    assert!(f.ctrl.row_at(ep01).expect("ep01 row").expandable);
}

// parity: ExplorerPanelTests::theTreeFollowsTheDisk
#[test]
fn the_tree_follows_the_disk() {
    let mut f = ExplorerFixture::new("follows-disk");
    f.open_project();
    assert!(f.ctrl.row_by_name("ep01.ass").is_some());

    write_all(&f.at("ep06.ass"), &ass("six"));
    f.ctrl.sync_with_disk();
    assert!(f.ctrl.row_by_name("ep06.ass").is_some());

    fs::remove_file(f.at("ep01.ass")).expect("remove ep01");
    f.ctrl.sync_with_disk();
    assert!(f.ctrl.row_by_name("ep01.ass").is_none());
}

// parity: ExplorerPanelTests::keysWalkTheTree
#[test]
fn keys_walk_the_tree() {
    let mut f = ExplorerFixture::new("keys-walk");
    f.open_project();

    let fonts = f.row_of("fonts");
    f.ctrl.click_row(fonts);
    assert_eq!(f.ctrl.model().current_path(), Some(f.at("fonts").as_path()));

    let _ = f.ctrl.handle_key(ExplorerKey::Right);
    assert!(f.ctrl.row_by_name("Font.ttf").is_some());

    let _ = f.ctrl.handle_key(ExplorerKey::Right);
    assert_eq!(
        f.ctrl.model().current_path(),
        Some(f.at("fonts/Font.ttf").as_path())
    );

    let _ = f.ctrl.handle_key(ExplorerKey::Left);
    assert_eq!(f.ctrl.model().current_path(), Some(f.at("fonts").as_path()));

    let _ = f.ctrl.handle_key(ExplorerKey::Left);
    assert!(f.ctrl.row_by_name("Font.ttf").is_none());

    let _ = f.ctrl.handle_key(ExplorerKey::Down);
    assert_eq!(
        f.ctrl.model().current_path(),
        Some(f.at("ep01.ass").as_path())
    );

    let _ = f.ctrl.handle_key(ExplorerKey::Enter);
    assert_eq!(f.ctrl.current_tab_title(), Some("ep01.ass"));
    let _ = &f.dir;
}

#[test]
fn headless_explorer_panel_view_renders_cleanly() {
    let mut f = ExplorerFixture::new("headless-view");
    f.open_project();
    let ctrl = f.ctrl;

    hikari_test_support::run_headless(|session| async move {
        let win = session
            .open_window(hikari_test_support::viewport(320, 480), move |_w, cx| {
                cx.new(|cx| ExplorerPanelView::new(ctrl, BuiltinTheme::Dark, cx))
            })
            .await
            .expect("open explorer window");
        let frame = session.capture_frame(win).expect("capture explorer frame");
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless explorer render");
}
