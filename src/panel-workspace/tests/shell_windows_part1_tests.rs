use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{AppContext as _, WindowId as GpuiWindowId};
use hikari_dock::{PanelCatalog, window_catalog};
use hikari_document::DocumentId;
use hikari_i18n::I18n;
use hikari_panel_workspace::{
    LogSeverity, ProjectWindowHost, SHELL_PANEL_NAMES, ShellWindowChromeView, ShellWindowId,
    WindowFocusOwner,
};
use hikari_shell::{StatusBarField, install_shell_globals, parse_accel};
use hikari_theme::BuiltinTheme;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-win1-{prefix}-{pid}-{seq}"));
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

fn write_subtitles(
    path: &Path,
    text: &str,
    width: i32,
    style_name: &str,
    extra_line: &str,
) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let height = width * 9 / 16;
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
         Style: {style_name},Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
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
    i18n: I18n,
    host: ProjectWindowHost,
    first: ShellWindowId,
    second: ShellWindowId,
    first_tab: DocumentId,
    second_tab: DocumentId,
}

impl TwoWindowFixture {
    fn new(prefix: &str) -> Self {
        let dir = TempDirGuard::new(prefix);
        let i18n = I18n::bundled();
        let mut host = ProjectWindowHost::new(dir.file("layouts"), I18n::bundled());
        let first = ShellWindowId(0);
        let first_path = write_subtitles(
            &dir.file("first.ass"),
            "first",
            640,
            "firstStyle",
            "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template line,{\\fad(100,100)}\n",
        );
        let first_tab = host.open_file_in(first, &first_path).expect("open first");

        let second = host.open_shell_window();
        assert_eq!(second, ShellWindowId(1));
        assert!(host.activate_shell_window(second));
        assert_eq!(host.active_window(), second);

        let second_path =
            write_subtitles(&dir.file("second.ass"), "second", 1280, "secondStyle", "");
        let second_tab = host
            .open_file_in(second, &second_path)
            .expect("open second");
        assert_ne!(first_tab, second_tab);

        Self {
            dir,
            i18n,
            host,
            first,
            second,
            first_tab,
            second_tab,
        }
    }
}

// parity: ShellWindowsTest::theSecondWindowIsAFullShell
#[test]
fn the_second_window_is_a_full_shell() {
    let f = TwoWindowFixture::new("full-shell");
    let w0 = f.host.window(f.first).unwrap();
    let w1 = f.host.window(f.second).unwrap();

    for &panel in &SHELL_PANEL_NAMES {
        let p0 = w0.unique_panel_name(panel).expect(panel);
        let p1 = w1.unique_panel_name(panel).expect(panel);
        assert_eq!(p1, format!("{p0}~1"));
    }
    assert!(w1.has_title_bar);
    assert_eq!(w1.menu_count(), w0.menu_count());
    assert!(w1.tab_bar_shown);
    assert_ne!(w1.controller_ids.shell, w0.controller_ids.shell);
    assert_ne!(w1.controller_ids.editor, w0.controller_ids.editor);
    assert_ne!(
        w1.controller_ids.visual_tools,
        w0.controller_ids.visual_tools
    );
    assert_ne!(w1.controller_ids.video_view, w0.controller_ids.video_view);
    assert_ne!(w1.controller_ids.status_bar, w0.controller_ids.status_bar);
    assert_ne!(
        w1.controller_ids.template_editor,
        w0.controller_ids.template_editor
    );
    assert_ne!(
        w1.controller_ids.node_effects,
        w0.controller_ids.node_effects
    );
    assert_ne!(w1.controller_ids.kanji_timer, w0.controller_ids.kanji_timer);
    assert_ne!(
        w1.controller_ids.workspace_layout,
        w0.controller_ids.workspace_layout
    );
    assert_eq!(f.host.keymap_instance_id(), 1);
}

// parity: ShellWindowsTest::eachWindowsPanelsShowItsOwnTab
#[test]
fn each_windows_panels_show_its_own_tab() {
    let mut f = TwoWindowFixture::new("own-tab");
    for active in [f.first, f.second, f.first] {
        assert!(f.host.activate_shell_window(active));
        assert_eq!(f.host.active_window(), active);
        let w0 = f.host.window(f.first).unwrap();
        let w1 = f.host.window(f.second).unwrap();
        assert_eq!(w0.editor_text, "first");
        assert_eq!(w1.editor_text, "second");
        assert_eq!(w0.editing_title, "first.ass");
        assert_eq!(w1.editing_title, "second.ass");
        assert_eq!(
            w0.status_field(StatusBarField::SubtitlesResolution),
            "640 \u{00D7} 360"
        );
        assert_eq!(
            w1.status_field(StatusBarField::SubtitlesResolution),
            "1280 \u{00D7} 720"
        );
    }
}

// parity: ShellWindowsTest::eachWindowsStatusBarAndEditorFollowOnlyItsTabsTimecodes
#[test]
fn each_windows_status_bar_and_editor_follow_only_its_tabs_timecodes() {
    let mut f = TwoWindowFixture::new("timecodes");
    let tc_path = f.dir.file("second-timecodes.txt");
    fs::write(&tc_path, b"# timecode format v2\n0\n100\n200\n300\n").expect("write timecodes");

    f.host.set_show_frames(f.first, true);
    f.host.set_show_frames(f.second, true);
    assert!(f.host.open_timecodes_file(&tc_path));

    for active in [f.second, f.first, f.second] {
        assert!(f.host.activate_shell_window(active));
        assert_eq!(f.host.active_window(), active);
        let w0 = f.host.window(f.first).unwrap();
        let w1 = f.host.window(f.second).unwrap();
        assert!(w1.fps_tooltip().contains("second-timecodes.txt"));
        assert!(!w0.fps_tooltip().contains("second-timecodes.txt"));
        assert!(w1.frames_shown);
        assert!(!w0.frames_shown);
    }
}

// parity: ShellWindowsTest::eachWindowsOverlayDrawsOnItsOwnPicture
#[test]
fn each_windows_overlay_draws_on_its_own_picture() {
    let mut f = TwoWindowFixture::new("overlay");
    for (win, w, h) in [(f.first, 640, 360), (f.second, 1280, 720)] {
        assert!(f.host.activate_shell_window(win));
        assert!(
            f.host
                .open_video_in(win, format!("dummy-{w}x{h}"), w, h, 37)
        );
        assert_eq!(f.host.window(win).unwrap().video.shown_frame, 37);
        f.host.select_visual_tool_family(win, 1);
    }
    for active in [f.second, f.first, f.second] {
        assert!(f.host.activate_shell_window(active));
        let ov0 = &f.host.window(f.first).unwrap().overlay;
        let ov1 = &f.host.window(f.second).unwrap().overlay;
        assert!(!ov0.is_empty());
        assert!(!ov1.is_empty());
        assert_eq!((ov0[0].width, ov0[0].height), (640, 360));
        assert_eq!((ov1[0].width, ov1[0].height), (1280, 720));
    }
}

// parity: ShellWindowsTest::aResolutionQuestionWaitsForItsOwnWindowAndAsksOnce
#[test]
fn a_resolution_question_waits_for_its_own_window_and_asks_once() {
    let mut f = TwoWindowFixture::new("res-mismatch");
    assert_eq!(f.host.active_window(), f.second);
    assert!(
        f.host
            .open_video_in(f.first, "dummy-1280x720", 1280, 720, 37)
    );
    assert_eq!(f.host.window(f.first).unwrap().video.shown_frame, 37);
    assert_eq!(f.host.resolution_mismatch_events().len(), 0);

    assert!(f.host.activate_shell_window(f.first));
    assert_eq!(f.host.resolution_mismatch_events().len(), 1);
    assert_eq!(f.host.resolution_mismatch_events()[0].subs_width, 640);

    assert!(f.host.activate_shell_window(f.second));
    assert!(f.host.activate_shell_window(f.first));
    assert_eq!(f.host.resolution_mismatch_events().len(), 1);

    assert!(f.host.show_frame_in(f.first, 38));
    assert_eq!(f.host.window(f.first).unwrap().video.shown_frame, 38);
    assert_eq!(f.host.resolution_mismatch_events().len(), 1);
}

// parity: ShellWindowsTest::anEditReachesAnotherWindowOnlyWhenItChangesThatWindowsTab
#[test]
fn an_edit_reaches_another_window_only_when_it_changes_that_windows_tab() {
    let mut f = TwoWindowFixture::new("edit-isolation");
    assert_eq!(f.host.active_window(), f.second);
    let first_targets_before = f.host.window(f.first).unwrap().targets_changed_count;
    let first_status_before = f.host.window(f.first).unwrap().status_changed_count;

    assert!(f.host.commit_actor_in(f.second, b"Actor".to_vec()));
    assert!(f.host.store().session(f.second_tab).unwrap().is_dirty());
    assert_eq!(
        f.host.window(f.first).unwrap().targets_changed_count,
        first_targets_before
    );
    assert_eq!(
        f.host.window(f.first).unwrap().status_changed_count,
        first_status_before
    );
    assert_eq!(f.host.window(f.first).unwrap().editor_text, "first");

    assert!(
        f.host
            .edit_document_first_line(f.first_tab, Some(b"first, changed elsewhere"), None)
    );
    assert!(f.host.commit_actor_in(f.second, b"Other".to_vec()));
    assert_eq!(f.host.active_window(), f.second);
    assert_eq!(
        f.host.window(f.first).unwrap().editor_text,
        "first, changed elsewhere"
    );
    assert!(f.host.window(f.first).unwrap().targets_changed_count > first_targets_before);
}

// parity: ShellWindowsTest::eachWindowsToolPanelsShowItsOwnTab
#[test]
fn each_windows_tool_panels_show_its_own_tab() {
    let mut f = TwoWindowFixture::new("tool-panels");
    f.host.set_find_query("i");
    for active in [f.second, f.first, f.second] {
        assert!(f.host.activate_shell_window(active));
        let tp0 = &f.host.window(f.first).unwrap().tool_panels;
        let tp1 = &f.host.window(f.second).unwrap().tool_panels;
        assert_eq!(tp0.style_rows, vec!["Default:2", "firstStyle:0"]);
        assert_eq!(tp1.style_rows, vec!["Default:1", "secondStyle:0"]);
        assert_eq!(tp0.template_count, 1);
        assert_eq!(tp1.template_count, 0);
        assert_eq!(tp0.kanji_styles, vec!["Default", "firstStyle"]);
        assert_eq!(tp1.kanji_styles, vec!["Default", "secondStyle"]);
        assert_eq!(tp0.find_match_count, 1);
        assert_eq!(tp1.find_count_text(&f.i18n), "No matches");
        assert_eq!(tp0.shifted_text, "first");
        assert_eq!(tp1.shifted_text, "second");
        assert_eq!(tp0.misspelling, "first");
        assert_eq!(tp1.misspelling, "second");
    }
}

// parity: ShellWindowsTest::anEditReachesAnotherWindowsToolPanelsOnlyForItsDocument
#[test]
fn an_edit_reaches_another_windows_tool_panels_only_for_its_document() {
    let mut f = TwoWindowFixture::new("tool-panel-isolation");
    f.host.set_find_query("i");
    assert!(f.host.activate_shell_window(f.second));

    assert!(
        f.host
            .edit_document_first_line(f.second_tab, Some(b"in it is"), Some(b"secondStyle"),)
    );
    assert!(f.host.commit_actor_in(f.second, b"Actor".to_vec()));
    assert_eq!(
        f.host
            .window(f.second)
            .unwrap()
            .tool_panels
            .find_match_count,
        3
    );
    assert_eq!(
        f.host.window(f.second).unwrap().tool_panels.style_rows,
        vec!["Default:0", "secondStyle:1"]
    );
    assert_eq!(
        f.host.window(f.second).unwrap().tool_panels.shifted_text,
        "in it is"
    );

    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.shifted_text,
        "first"
    );
    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.find_match_count,
        1
    );
    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.style_rows,
        vec!["Default:2", "firstStyle:0"]
    );
    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.template_count,
        1
    );

    assert!(
        f.host
            .edit_document_first_line(f.first_tab, Some(b"it is"), Some(b"firstStyle"),)
    );
    assert!(f.host.commit_actor_in(f.second, b"Other".to_vec()));
    assert_eq!(f.host.active_window(), f.second);
    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.shifted_text,
        "it is"
    );
    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.style_rows,
        vec!["Default:1", "firstStyle:1"]
    );
    assert_eq!(
        f.host.window(f.second).unwrap().tool_panels.shifted_text,
        "in it is"
    );
    assert_eq!(
        f.host.window(f.first).unwrap().tool_panels.find_match_count,
        2
    );
    assert_eq!(
        f.host
            .window(f.second)
            .unwrap()
            .tool_panels
            .find_match_count,
        3
    );
}

// parity: ShellWindowsTest::eachWindowShowsItsOwnTabs
#[test]
fn each_window_shows_its_own_tabs() {
    let mut f = TwoWindowFixture::new("own-tabs");
    let w0 = f.host.window(f.first).unwrap();
    let w1 = f.host.window(f.second).unwrap();
    assert_eq!(w0.tabs, vec![f.first_tab]);
    assert_eq!(w1.tabs, vec![f.second_tab]);
    assert_eq!(w0.current_tab, Some(0));
    assert!(!w0.home());

    assert!(f.host.activate_shell_window(f.first));
    assert_eq!(f.host.editing_target(), Some(f.first_tab));
    assert!(f.host.activate_shell_window(f.second));
    assert_eq!(f.host.editing_target(), Some(f.second_tab));
}

// parity: ShellWindowsTest::aToolInTheInactiveWindowsPanelActsOnThatWindowsTab
#[test]
fn a_tool_in_the_inactive_windows_panel_acts_on_that_windows_tab() {
    let mut f = TwoWindowFixture::new("inactive-tool");
    assert!(f.host.activate_shell_window(f.first));
    assert_eq!(f.host.editing_target(), Some(f.first_tab));

    assert!(f.host.click_editor_and_append_in(f.second, " edited"));
    assert_eq!(f.host.editing_target(), Some(f.second_tab));
    assert!(f.host.store().session(f.second_tab).unwrap().is_dirty());
    assert!(!f.host.store().session(f.first_tab).unwrap().is_dirty());
}

// parity: ShellWindowsTest::aMenuCommandActsOnItsWindowsTab
#[test]
fn a_menu_command_acts_on_its_windows_tab() {
    let mut f = TwoWindowFixture::new("menu-cmd");
    assert!(f.host.activate_shell_window(f.first));
    assert_eq!(f.host.editing_target(), Some(f.first_tab));

    assert!(
        f.host
            .trigger_menu_command_in(f.second, "GLOBAL_CLOSE_PAGE")
    );
    assert!(f.host.window(f.second).unwrap().tabs.is_empty());
    assert_eq!(f.host.window(f.first).unwrap().tabs.len(), 1);
}

// parity: ShellWindowsTest::aThemeChangeAppliesToBothWindows
#[test]
fn a_theme_change_applies_to_both_windows() {
    let mut f = TwoWindowFixture::new("theme-sync");
    let before = f.host.window(f.first).unwrap().theme_bg;
    assert_eq!(f.host.window(f.second).unwrap().theme_bg, before);

    f.host.apply_theme(BuiltinTheme::Light);
    let after = f.host.window(f.first).unwrap().theme_bg;
    assert_ne!(after, before);
    assert_eq!(f.host.window(f.second).unwrap().theme_bg, after);
}

// parity: ShellWindowsTest::focusingAWindowRetargetsItsHotkeys
#[test]
fn focusing_a_window_retargets_its_hotkeys() {
    let mut f = TwoWindowFixture::new("focus-hotkey");
    assert!(f.host.activate_shell_window(f.first));
    assert_eq!(f.host.focused_window(), f.first);
    assert_eq!(f.host.editing_target(), Some(f.first_tab));

    assert!(f.host.activate_shell_window(f.second));
    assert_eq!(f.host.focused_window(), f.second);
    assert_eq!(f.host.editing_target(), Some(f.second_tab));

    let ctrl_w = parse_accel("Ctrl-W").expect("parse Ctrl-W");
    assert!(f.host.handle_keystroke(f.second, &ctrl_w));
    assert!(f.host.window(f.second).unwrap().tabs.is_empty());
    assert_eq!(f.host.window(f.first).unwrap().tabs.len(), 1);
    assert!(f.host.window(f.second).unwrap().home());
    assert!(!f.host.window(f.first).unwrap().home());
}

// parity: ShellWindowsTest::savedLayoutsUseTheFirstWindowsNames
#[test]
fn saved_layouts_use_the_first_windows_names() {
    let mut f = TwoWindowFixture::new("saved-layouts");
    assert!(f.host.save_layout_as(f.second, "From the second"));
    let text = fs::read_to_string(f.host.saved_layouts_file()).expect("read layouts file");
    assert!(text.contains("From the second"));
    assert!(!text.contains("~1"));
    assert!(!text.contains("\"w1\""));
    assert!(f.host.saved_layout_named("From the second").is_some());
    assert!(f.host.apply_saved_layout(f.first, "From the second"));
}

// parity: ShellWindowsTest::aHotkeyChangeAppliesToBothWindows
#[test]
fn a_hotkey_change_applies_to_both_windows() {
    let mut f = TwoWindowFixture::new("hotkey-sync");
    let before = f
        .host
        .menu_shortcut_for(f.first, "GLOBAL_CLOSE_PAGE")
        .expect("default close shortcut");
    assert_eq!(
        f.host
            .menu_shortcut_for(f.second, "GLOBAL_CLOSE_PAGE")
            .as_deref(),
        Some(before.as_str())
    );
    let default_accel = f
        .host
        .keymap()
        .shortcut_for("GLOBAL_CLOSE_PAGE", None)
        .expect("default accel")
        .to_owned();

    f.host.rebind_hotkey("GLOBAL_CLOSE_PAGE", "Ctrl-Alt-K");
    let updated0 = f
        .host
        .menu_shortcut_for(f.first, "GLOBAL_CLOSE_PAGE")
        .unwrap();
    let updated1 = f
        .host
        .menu_shortcut_for(f.second, "GLOBAL_CLOSE_PAGE")
        .unwrap();
    assert_ne!(updated0, before);
    assert_eq!(updated1, updated0);

    f.host.rebind_hotkey("GLOBAL_CLOSE_PAGE", &default_accel);
    assert_eq!(
        f.host
            .menu_shortcut_for(f.first, "GLOBAL_CLOSE_PAGE")
            .as_deref(),
        Some(before.as_str())
    );
    assert_eq!(
        f.host
            .menu_shortcut_for(f.second, "GLOBAL_CLOSE_PAGE")
            .as_deref(),
        Some(before.as_str())
    );
}

// parity: ShellWindowsTest::aTaskToastOpensInTheWindowOfItsTabWhileAnotherIsActive
#[test]
fn a_task_toast_opens_in_the_window_of_its_tab_while_another_is_active() {
    let mut f = TwoWindowFixture::new("task-toast");
    assert!(f.host.activate_shell_window(f.first));
    let untitled = f.host.add_page().expect("add untitled page");
    assert_eq!(f.host.window_of_tab(untitled), Some(f.first));

    assert!(f.host.activate_shell_window(f.second));
    assert_eq!(f.host.editing_target(), Some(f.second_tab));
    let before = f.host.window(f.first).unwrap().toasts.len();

    assert!(!f.host.save_document(untitled));
    let notices = f.host.log_notices();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].window, 0);
    assert_eq!(f.host.window(f.first).unwrap().toasts.len(), before + 1);
    assert_eq!(f.host.active_window(), f.second);
    assert!(f.host.window(f.second).unwrap().toasts.is_empty());
}

// parity: ShellWindowsTest::aTaskQuestionOpensInTheWindowOfItsTabWhileAnotherIsActive
#[test]
fn a_task_question_opens_in_the_window_of_its_tab_while_another_is_active() {
    let mut f = TwoWindowFixture::new("task-question");
    assert!(f.host.activate_shell_window(f.second));
    f.host.emit_find_question(
        f.first,
        "styles",
        "Find",
        "a.ass has no style named “X”.",
        LogSeverity::Warning,
    );
    assert!(
        f.host
            .window(f.first)
            .unwrap()
            .find_question
            .as_ref()
            .is_some_and(|q| q.opened)
    );
    assert!(f.host.window(f.second).unwrap().find_question.is_none());
    assert_eq!(f.host.active_window(), f.second);
}

// parity: ShellWindowsTest::aQuestionAboutTheEditingTabOpensOnlyInItsWindow
#[test]
fn a_question_about_the_editing_tab_opens_only_in_its_window() {
    let mut f = TwoWindowFixture::new("editing-question");
    assert!(f.host.activate_shell_window(f.second));
    f.host.emit_group_break_refused(f.second, "Intro");
    assert!(
        f.host
            .window(f.second)
            .unwrap()
            .group_break_question
            .is_some()
    );
    assert!(
        f.host
            .window(f.first)
            .unwrap()
            .group_break_question
            .is_none()
    );
    f.host.close_group_break_question(f.second);
    assert!(
        f.host
            .window(f.second)
            .unwrap()
            .group_break_question
            .is_none()
    );
}

// parity: ShellWindowsTest::aNoticeOfNoTabOpensOnceInTheActiveWindow
#[test]
fn a_notice_of_no_tab_opens_once_in_the_active_window() {
    let mut f = TwoWindowFixture::new("global-notice");
    for active in [f.second, f.first] {
        let other = if active == f.first { f.second } else { f.first };
        assert!(f.host.activate_shell_window(active));
        let logged_before = f.host.log().shown_row_count();
        let shown_before = f.host.window(active).unwrap().toasts.len();
        let other_before = f.host.window(other).unwrap().toasts.len();

        f.host.post_global_notice(
            LogSeverity::Info,
            "Updates".to_owned(),
            "Up to date".to_owned(),
        );
        f.host.post_global_notice(
            LogSeverity::Warning,
            "Crash report".to_owned(),
            "Freeze noticed".to_owned(),
        );

        assert_eq!(
            f.host.window(active).unwrap().toasts.len(),
            shown_before + 2
        );
        assert_eq!(f.host.window(other).unwrap().toasts.len(), other_before);
        assert_eq!(f.host.log().shown_row_count(), logged_before + 2);
    }
}

// parity: ShellWindowsTest::eachWindowShowsItsOwnVideoAndKeepsItWhileAnotherIsActive
#[test]
fn each_window_shows_its_own_video_and_keeps_it_while_another_is_active() {
    let mut f = TwoWindowFixture::new("own-video");
    assert!(f.host.open_video_in(f.first, "long.mkv", 640, 360, 30));
    assert!(
        f.host
            .open_video_in(f.second, "longaudio.mkv", 1280, 720, 12)
    );

    for active in [f.first, f.second, f.first, f.second] {
        assert!(f.host.activate_shell_window(active));
        assert_eq!(
            f.host.active_video(),
            Some(&f.host.window(active).unwrap().video)
        );
        assert_eq!(
            f.host.active_audio(),
            Some(&f.host.window(active).unwrap().audio)
        );
        let v0 = &f.host.window(f.first).unwrap().video;
        let v1 = &f.host.window(f.second).unwrap().video;
        assert!(v0.ready && v1.ready);
        assert_eq!(v0.video_name, "long.mkv");
        assert_eq!(v0.shown_frame, 30);
        assert_eq!(v1.video_name, "longaudio.mkv");
        assert_eq!(v1.shown_frame, 12);
    }
}

// parity: ShellWindowsTest::switchingTabsSwapsOnlyThatWindowsVideo
#[test]
fn switching_tabs_swaps_only_that_windows_video() {
    let mut f = TwoWindowFixture::new("switch-video");
    assert!(f.host.open_video_in(f.first, "long.mkv", 640, 360, 30));
    assert!(
        f.host
            .open_video_in(f.second, "longaudio.mkv", 1280, 720, 12)
    );

    assert!(f.host.activate_shell_window(f.second));
    f.host.add_page().expect("add blank tab");
    assert!(!f.host.window(f.second).unwrap().video.has_video);
    assert!(f.host.window(f.first).unwrap().video.ready);
    assert_eq!(f.host.window(f.first).unwrap().video.shown_frame, 30);

    assert!(f.host.select_tab(0));
    assert_eq!(f.host.editing_target(), Some(f.second_tab));
    assert!(f.host.window(f.second).unwrap().video.ready);
    assert_eq!(
        f.host.window(f.second).unwrap().video.video_name,
        "longaudio.mkv"
    );
    assert_eq!(f.host.window(f.second).unwrap().video.shown_frame, 12);
    assert_eq!(f.host.window(f.first).unwrap().video.shown_frame, 30);
}

// parity: ShellWindowsTest::playingInOneWindowPausesTheOtherWhichKeepsItsFrame
#[test]
fn playing_in_one_window_pauses_the_other_which_keeps_its_frame() {
    let mut f = TwoWindowFixture::new("video-mutex");
    assert!(f.host.open_video_in(f.first, "long.mkv", 640, 360, 30));
    assert!(
        f.host
            .open_video_in(f.second, "longaudio.mkv", 1280, 720, 12)
    );

    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.play_video_in(f.first));
    assert!(f.host.window(f.first).unwrap().video.playing);

    assert!(f.host.activate_shell_window(f.second));
    assert!(f.host.window(f.first).unwrap().video.playing);

    assert!(f.host.play_video_in(f.second));
    assert!(f.host.window(f.second).unwrap().video.playing);
    assert!(!f.host.window(f.first).unwrap().video.playing);
    assert!(f.host.window(f.first).unwrap().video.ready);
    assert!(f.host.window(f.first).unwrap().video.last_frame.is_some());
    assert!(f.host.window(f.first).unwrap().video.shown_frame >= 30);
    assert!(f.host.pause_video_in(f.second));
}

// parity: ShellWindowsTest::playingAudioInOneWindowPausesTheOthersVideoAndTheOtherWay
#[test]
fn playing_audio_in_one_window_pauses_the_others_video_and_the_other_way() {
    let mut f = TwoWindowFixture::new("av-mutex");
    assert!(f.host.open_video_in(f.first, "long.mkv", 640, 360, 30));
    assert!(
        f.host
            .open_video_in(f.second, "longaudio.mkv", 1280, 720, 12)
    );
    assert!(f.host.open_audio_in(f.second, "longaudio.mkv"));
    assert!(f.host.window(f.second).unwrap().audio.ready);

    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.play_video_in(f.first));

    assert!(f.host.activate_shell_window(f.second));
    assert!(f.host.play_audio_in(f.second));
    assert!(!f.host.window(f.first).unwrap().video.playing);
    assert!(f.host.window(f.second).unwrap().audio.playing);

    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.play_video_in(f.first));
    assert!(!f.host.window(f.second).unwrap().audio.playing);
    assert!(f.host.pause_video_in(f.first));
}

// parity: ShellWindowsTest::aTabMovedToAnotherWindowKeepsItsVideoPosition
#[test]
fn a_tab_moved_to_another_window_keeps_its_video_position() {
    let mut f = TwoWindowFixture::new("move-tab-video");
    assert!(
        f.host
            .open_video_in(f.second, "longaudio.mkv", 1280, 720, 12)
    );

    assert!(f.host.move_tab(f.second_tab, f.first, None));
    assert!(f.host.window(f.second).is_none());
    assert_eq!(f.host.window_of_tab(f.second_tab), Some(f.first));
    let v0 = &f.host.window(f.first).unwrap().video;
    assert!(v0.ready);
    assert_eq!(v0.video_name, "longaudio.mkv");
    assert_eq!(v0.shown_frame, 12);
}

// parity: ShellWindowsTest::closingAPlayingWindowLeavesTheOtherWindowsVideo
#[test]
fn closing_a_playing_window_leaves_the_other_windows_video() {
    let mut f = TwoWindowFixture::new("close-playing");
    assert!(f.host.open_video_in(f.first, "long.mkv", 640, 360, 30));
    assert!(
        f.host
            .open_video_in(f.second, "longaudio.mkv", 1280, 720, 12)
    );
    assert!(f.host.play_video_in(f.second));

    assert!(f.host.close_shell_window(f.second));
    assert!(f.host.window(f.second).is_none());
    assert_eq!(f.host.active_window(), f.first);
    assert_eq!(
        f.host.active_video(),
        Some(&f.host.window(f.first).unwrap().video)
    );
    assert!(f.host.window(f.first).unwrap().video.ready);
    assert_eq!(f.host.window(f.first).unwrap().video.shown_frame, 30);
    assert!(f.host.play_video_in(f.first));
    assert!(f.host.pause_video_in(f.first));
}

// parity: ShellWindowsTest::audioOpeningInAnInactiveWindowShowsItsPanelWithoutTakingTheFocus
#[test]
fn audio_opening_in_an_inactive_window_shows_its_panel_without_taking_the_focus() {
    let mut f = TwoWindowFixture::new("inactive-audio");
    assert!(f.host.activate_shell_window(f.second));
    assert!(f.host.open_audio_in(f.first, "longaudio.mkv"));
    assert!(f.host.window(f.first).unwrap().audio.ready);
    assert!(f.host.window(f.first).unwrap().audio.dock_open);
    assert_eq!(f.host.focused_window(), f.second);
    assert_eq!(f.host.active_window(), f.second);
}

// parity: ShellWindowsTest::audioOpeningBehindItsWindowsQuestionLeavesTheQuestionFocused
#[test]
fn audio_opening_behind_its_windows_question_leaves_the_question_focused() {
    let mut f = TwoWindowFixture::new("audio-behind-q");
    assert!(f.host.activate_shell_window(f.first));
    assert!(f.host.open_video_in(f.first, "long.mkv", 1280, 720, 30));
    assert!(
        f.host
            .window(f.first)
            .unwrap()
            .resolution_question
            .is_some()
    );
    assert_eq!(
        f.host.window(f.first).unwrap().focus_owner,
        WindowFocusOwner::Question("resolutionMismatch".to_owned())
    );

    assert!(f.host.open_audio_in(f.first, "longaudio.mkv"));
    assert!(f.host.window(f.first).unwrap().audio.ready);
    assert_eq!(
        f.host.window(f.first).unwrap().focus_owner,
        WindowFocusOwner::Question("resolutionMismatch".to_owned())
    );
}

#[test]
fn shell_window_chrome_view_registers_and_cleans_up_on_release() {
    let dir = TempDirGuard::new("gpui-chrome");
    let layouts = dir.file("layouts");

    hikari_test_support::run_headless(move |session| async move {
        session.update(|cx| {
            install_shell_globals(cx);
            let mut host = ProjectWindowHost::new(layouts, I18n::bundled());
            let second = host.open_shell_window();
            cx.set_global(host);

            let gpui_win = GpuiWindowId::from(42u64);
            let view =
                cx.new(|cx| ShellWindowChromeView::new(second, gpui_win, PanelCatalog::new(), cx));
            assert_eq!(view.read(cx).shell_id(), second);
            assert!(window_catalog(gpui_win, cx).is_some());
            assert!(cx.global::<ProjectWindowHost>().window(second).is_some());

            drop(view);
        });
        session.update(|cx| {
            let gpui_win = GpuiWindowId::from(42u64);
            assert!(window_catalog(gpui_win, cx).is_none());
            assert!(
                cx.global::<ProjectWindowHost>()
                    .window(ShellWindowId(1))
                    .is_none()
            );
        });
        Ok(())
    })
    .expect("headless gpui");
}
