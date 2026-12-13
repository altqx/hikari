use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_tabs::{
    FocusedGrid, ReferenceComparisonController, ReferencePanelView, selection_over,
};
use hikari_test_support::{run_headless, viewport};
use hikari_theme::{ThemePicks, builtin_resolved};
use hikari_tools::subtitle_comparison::compare_by;

static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-reference-{tag}-{}-{seq}",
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

fn write_ass(dir: &TempDirGuard, name: &str, events: &str) -> PathBuf {
    let path = dir.file(name);
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    fs::write(&path, content).expect("write ass");
    path
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_default()
}

fn setup_three(dir: &TempDirGuard) -> (ReferenceComparisonController, PathBuf, PathBuf, PathBuf) {
    let edit = write_ass(
        dir,
        "edit.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e1\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,e2\n\
         Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,e3\n",
    );
    let reference = write_ass(
        dir,
        "ref.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,r0\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,r1\n\
         Dialogue: 0,0:00:01.50,0:00:02.50,Default,,0,0,0,,r2\n\
         Dialogue: 0,0:00:02.50,0:00:03.50,Default,,0,0,0,,r3\n\
         Dialogue: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,r4\n",
    );
    let third = write_ass(
        dir,
        "third.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,t0\n",
    );

    let mut ctrl = ReferenceComparisonController::new(I18n::bundled());
    assert!(ctrl.open_file(&edit).is_some());
    assert!(ctrl.open_file(&reference).is_some());
    assert!(ctrl.open_file(&third).is_some());
    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.current_tab(), Some(0));
    let t0 = ctrl.tab(0).expect("t0");
    assert_eq!(ctrl.active_row(t0), Some(0));
    (ctrl, edit, reference, third)
}

fn verify_all_tabs_leave_reference(
    ctrl: &mut ReferenceComparisonController,
    path: &Path,
    searched: bool,
) {
    let ref_id = ctrl.workspace().reference().expect("reference");
    let before = read_bytes(path);
    let lines_before = ctrl
        .session(ref_id)
        .expect("ref")
        .document()
        .lines()
        .count();
    let hist_before = ctrl.session(ref_id).expect("ref").history_size();
    let first_text_before = ctrl
        .session(ref_id)
        .expect("ref")
        .document()
        .lines()
        .next()
        .expect("line 0")
        .text
        .clone();

    let headers = ctrl.find_all_tabs("r0");
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    assert_eq!(headers.iter().any(|h| h == file_name), searched);

    ctrl.replace_all_tabs("r", "Y");
    assert_eq!(
        ctrl.session(ref_id)
            .expect("ref")
            .document()
            .lines()
            .count(),
        lines_before
    );
    assert_eq!(
        ctrl.session(ref_id).expect("ref").history_size(),
        hist_before
    );
    assert!(!ctrl.session(ref_id).expect("ref").is_dirty());
    assert_eq!(
        ctrl.session(ref_id)
            .expect("ref")
            .document()
            .lines()
            .next()
            .expect("line 0")
            .text,
        first_text_before
    );
    assert_eq!(read_bytes(path), before);

    ctrl.delete_matching_lines_all_tabs("r");
    assert_eq!(
        ctrl.session(ref_id)
            .expect("ref")
            .document()
            .lines()
            .count(),
        lines_before
    );
    assert_eq!(
        ctrl.session(ref_id).expect("ref").history_size(),
        hist_before
    );
    assert!(!ctrl.session(ref_id).expect("ref").is_dirty());
    assert_eq!(ctrl.workspace().reference(), Some(ref_id));
}

// parity: ReferenceTest::theReferenceHighlightsCommentRows
#[test]
fn the_reference_highlights_comment_rows() {
    let dir = TempDirGuard::new("comment-rows");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    assert!(ctrl.select_tab(1));
    assert!(ctrl.set_target_comment(true));
    assert!(ctrl.select_tab(0));
    assert!(ctrl.show_preview());

    assert!(ctrl.reference_muted_number_and_times());
    let ref_id = ctrl.workspace().reference().expect("ref");
    let session = ctrl.session(ref_id).expect("ref session");
    assert_eq!(session.document().lines().count(), 5);
    assert!(session.document().lines().next().expect("row 0").comment);

    let resolved = builtin_resolved(ctrl.theme(), &ThemePicks::default());
    let sel_overlay = resolved
        .content
        .grid
        .comparison_selection
        .unwrap_or(resolved.roles.accent());
    let expected = selection_over(resolved.content.grid.comment, sel_overlay);
    assert_eq!(ctrl.reference_row_background(0), Some(expected));
    assert_ne!(
        ctrl.reference_row_background(1),
        Some(resolved.content.grid.comment)
    );
}

// parity: ReferenceTest::previewNeedsAnotherTabAndNoReference
#[test]
fn preview_needs_another_tab_and_no_reference() {
    let dir = TempDirGuard::new("preview-needs-tab");
    let (mut ctrl, edit, _, _) = setup_three(&dir);

    assert!(ctrl.can_show_preview());
    let menu = ctrl.open_grid_preview_menu().clone();
    assert!(menu.visible);
    assert!(menu.show_preview_enabled);
    assert_eq!(menu.show_preview_text, "Show subtitles preview");
    assert_eq!(menu.show_preview_keys, "Ctrl+Q");
    ctrl.close_grid_preview_menu();

    assert!(ctrl.show_preview());
    assert!(!ctrl.can_show_preview());
    assert!(!ctrl.show_preview());
    let menu2 = ctrl.open_grid_preview_menu().clone();
    assert!(!menu2.show_preview_enabled);
    ctrl.close_grid_preview_menu();

    let mut single = ReferenceComparisonController::new(I18n::bundled());
    assert!(single.open_file(&edit).is_some());
    assert!(!single.can_show_preview());
    assert!(!single.show_preview());
    assert!(single.workspace().reference().is_none());
}

// parity: ReferenceTest::ctrlQShowsTheNextTabAsTheLinkedReference
#[test]
fn ctrl_q_shows_the_next_tab_as_the_linked_reference() {
    let dir = TempDirGuard::new("ctrl-q-next");
    let (mut ctrl, _, reference, _) = setup_three(&dir);
    let before = read_bytes(&reference);
    let ref_id = ctrl.tab(1).expect("tab1");
    let tab0 = ctrl.tab(0).expect("tab0");
    let history = ctrl.session(ref_id).expect("s").history_size();

    assert!(ctrl.show_preview());
    assert_eq!(ctrl.workspace().reference(), Some(ref_id));
    assert!(ctrl.workspace().reference_is_tab());
    assert_eq!(ctrl.workspace().tabs().len(), 3);
    assert_eq!(ctrl.workspace().editing_target(), Some(tab0));
    assert!(ctrl.reference_dock_open());
    assert!(ctrl.reference_linked());
    assert_eq!(ctrl.reference_match_count(), 2);
    assert_eq!(ctrl.reference_match_index(), 0);
    assert_eq!(ctrl.reference_row(), Some(0));
    assert_eq!(ctrl.reference_match_status(), "Match 1 of 2");
    assert_eq!(ctrl.tab_a11y_description(1), "Protected reference");
    assert!(ctrl.workspace().check_content_command(ref_id).is_err());
    assert_eq!(ctrl.session(ref_id).expect("s").history_size(), history);
    assert!(!ctrl.session(ref_id).expect("s").is_dirty());
    assert_eq!(read_bytes(&reference), before);
}

// parity: ReferenceTest::theLinkedReferenceFollowsTheEditingLine
#[test]
fn the_linked_reference_follows_the_editing_line() {
    let dir = TempDirGuard::new("linked-follows");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let tab0 = ctrl.tab(0).expect("tab0");

    assert!(ctrl.show_preview());
    assert_eq!(ctrl.reference_row(), Some(0));

    assert!(ctrl.press_grid_nav(FocusedGrid::Editing, 1, false));
    assert_eq!(ctrl.active_row(tab0), Some(1));
    assert_eq!(ctrl.reference_row(), Some(2));
    assert_eq!(ctrl.reference_match_count(), 1);
    assert_eq!(ctrl.reference_match_status(), "Match 1 of 1");

    assert!(ctrl.select_editing_row(2));
    assert_eq!(ctrl.active_row(tab0), Some(2));
    assert!(ctrl.reference_no_match());
    assert_eq!(ctrl.reference_row(), Some(2));
    assert_eq!(ctrl.reference_match_status(), "No matching line");
    assert!(ctrl.reference_has_nearest());
    assert!(ctrl.jump_to_nearest_reference_line());
    assert_eq!(ctrl.reference_row(), Some(4));
    assert!(ctrl.reference_no_match());

    assert!(ctrl.select_editing_row(0));
    assert_eq!(ctrl.reference_row(), Some(0));
    assert!(!ctrl.reference_has_nearest());

    assert!(ctrl.select_reference_row(3));
    assert_eq!(ctrl.reference_row(), Some(3));
    assert!(ctrl.editor_commit_text("e1 edited"));
    assert_eq!(
        ctrl.session(tab0)
            .expect("s0")
            .document()
            .lines()
            .next()
            .expect("line 0")
            .text,
        b"e1 edited"
    );
    assert_eq!(ctrl.reference_row(), Some(3));

    assert!(ctrl.editor_commit_and_advance("e1 again"));
    assert_eq!(ctrl.active_row(tab0), Some(1));
    assert_eq!(ctrl.reference_row(), Some(2));
}

// parity: ReferenceTest::candidatesAreCountedAndStepped
#[test]
fn candidates_are_counted_and_stepped() {
    let dir = TempDirGuard::new("candidates-stepped");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    assert!(ctrl.show_preview());

    assert_eq!(ctrl.reference_match_index(), 0);
    assert_eq!(ctrl.reference_match_count(), 2);
    assert!(!ctrl.step_reference_match(-1));

    assert!(ctrl.step_reference_match(1));
    assert_eq!(ctrl.reference_match_index(), 1);
    assert_eq!(ctrl.reference_row(), Some(2));
    assert_eq!(ctrl.reference_match_status(), "Match 2 of 2");
    assert!(!ctrl.step_reference_match(1));

    assert!(ctrl.step_reference_match(-1));
    assert_eq!(ctrl.reference_row(), Some(0));
    assert_eq!(ctrl.reference_match_status(), "Match 1 of 2");

    let a11y = ctrl.reference_a11y_names();
    assert_eq!(a11y.navigation, "Reference navigation");
    assert_eq!(a11y.linked, "Linked");
    assert_eq!(a11y.previous_match, "Previous match");
    assert_eq!(a11y.next_match, "Next match");
    assert_eq!(a11y.match_status, "Match 1 of 2");
    assert_eq!(a11y.grid, "Reference lines (protected, read-only)");
}

// parity: ReferenceTest::navigationIsIndependentUntilLinked
#[test]
fn navigation_is_independent_until_linked() {
    let dir = TempDirGuard::new("independent-until-linked");
    let (mut ctrl, _, reference, _) = setup_three(&dir);
    assert!(ctrl.open_reference(&reference));
    assert!(ctrl.reference_dock_open());
    assert!(!ctrl.reference_linked());
    assert_eq!(ctrl.reference_match_status(), "");
    assert_eq!(ctrl.reference_row(), Some(0));

    let target = ctrl.workspace().editing_target().expect("target");
    let ref_id = ctrl.workspace().reference().expect("ref");

    assert!(ctrl.select_editing_row(1));
    assert_eq!(ctrl.active_row(target), Some(1));
    assert_eq!(ctrl.reference_row(), Some(0));

    assert!(ctrl.select_reference_row(1));
    assert_eq!(ctrl.reference_row(), Some(1));
    assert_eq!(ctrl.active_row(target), Some(1));

    assert!(ctrl.press_grid_nav(FocusedGrid::Reference, 1, false));
    assert_eq!(ctrl.reference_row(), Some(2));
    assert!(ctrl.press_grid_nav(FocusedGrid::Reference, -1, true));
    assert_eq!(
        ctrl.session(ref_id).expect("r").selection().selected.len(),
        2
    );
    assert_eq!(ctrl.active_row(target), Some(1));

    assert!(ctrl.select_all_lines(ref_id));
    assert_eq!(
        ctrl.session(ref_id).expect("r").selection().selected.len(),
        5
    );
    assert_eq!(
        ctrl.session(target).expect("t").selection().selected.len(),
        1
    );
    assert_eq!(ctrl.active_row(target), Some(1));
    assert_eq!(ctrl.workspace().editing_target(), Some(target));

    ctrl.set_reference_linked(true);
    assert!(ctrl.reference_linked());
    assert_eq!(ctrl.reference_row(), Some(2));
    assert_eq!(ctrl.reference_match_count(), 1);

    assert!(ctrl.select_editing_row(0));
    assert_eq!(ctrl.reference_row(), Some(0));

    ctrl.set_reference_linked(false);
    assert!(!ctrl.reference_linked());
    assert!(ctrl.select_editing_row(1));
    assert_eq!(ctrl.reference_row(), Some(0));
}

// parity: ReferenceTest::aHiddenToolbarsButtonsAreInThePanelMenu
#[test]
fn a_hidden_toolbars_buttons_are_in_the_panel_menu() {
    let dir = TempDirGuard::new("hidden-toolbar");
    let (mut ctrl, _, reference, _) = setup_three(&dir);
    assert!(ctrl.open_reference(&reference));
    assert!(ctrl.reference_dock_open());
    assert!(ctrl.reference_bar_visible());

    ctrl.update_reference_toolbar_fit(300.0, 1200.0);
    assert!(!ctrl.reference_bar_visible());
    assert!(!ctrl.reference_has_nearest());

    let menu = ctrl.open_panel_options_menu();
    let first_six: Vec<&str> = menu.iter().take(6).map(|e| e.id.as_str()).collect();
    assert_eq!(
        first_six,
        vec![
            "panelOptions_toolbar_referenceIndependent",
            "panelOptions_toolbar_referenceLinked",
            "panelOptions_toolbar_referencePreviousMatch",
            "panelOptions_toolbar_referenceNextMatch",
            "panelOptions_compareWithReference",
            "|",
        ]
    );
    assert!(menu[0].checked);
    assert!(!menu[1].checked);
    assert!(!menu[2].enabled);
    assert_eq!(menu[1].text, "Linked");

    ctrl.set_reference_linked(true);
    ctrl.close_panel_options_menu();
    let menu2 = ctrl.open_panel_options_menu();
    assert!(menu2[1].checked);
    assert!(!menu2[0].checked);
    ctrl.close_panel_options_menu();
}

// parity: ReferenceTest::focusNeverMakesTheReferenceWritable
#[test]
fn focus_never_makes_the_reference_writable() {
    let dir = TempDirGuard::new("focus-readonly");
    let (mut ctrl, _, reference, _) = setup_three(&dir);
    assert!(ctrl.show_preview());
    let ref_id = ctrl.tab(1).expect("tab1");
    let target = ctrl.tab(0).expect("tab0");
    let before = read_bytes(&reference);
    let lines = ctrl.session(ref_id).expect("r").document().lines().count();
    let history = ctrl.session(ref_id).expect("r").history_size();

    ctrl.focus_grid(FocusedGrid::Reference);
    assert_eq!(ctrl.focused_grid(), FocusedGrid::Reference);

    ctrl.set_clipboard("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,pasted");
    assert!(!ctrl.paste_into_focused_grid());
    assert_eq!(
        ctrl.status_text(),
        "The reference is protected (read-only)."
    );
    assert_eq!(
        ctrl.session(ref_id).expect("r").document().lines().count(),
        lines
    );
    assert_eq!(
        ctrl.session(target).expect("t").document().lines().count(),
        3
    );

    assert!(ctrl.copy_active_grid_lines());
    assert!(ctrl.clipboard().contains(",r0"));

    assert!(ctrl.duplicate_lines());
    assert_eq!(ctrl.focused_grid(), FocusedGrid::Reference);
    assert_eq!(
        ctrl.session(target).expect("t").document().lines().count(),
        4
    );
    assert_eq!(
        ctrl.session(ref_id).expect("r").document().lines().count(),
        lines
    );

    ctrl.set_clipboard("");
    assert!(ctrl.cut_target_lines());
    assert_eq!(ctrl.focused_grid(), FocusedGrid::Reference);
    assert_eq!(
        ctrl.session(target).expect("t").document().lines().count(),
        3
    );
    assert!(ctrl.clipboard().contains(",e1"));
    assert!(!ctrl.clipboard().contains(",r"));
    assert_eq!(
        ctrl.session(ref_id).expect("r").document().lines().count(),
        lines
    );

    assert!(ctrl.delete_target_selected_lines());
    assert_eq!(ctrl.focused_grid(), FocusedGrid::Reference);
    assert_eq!(
        ctrl.session(target).expect("t").document().lines().count(),
        2
    );
    assert_eq!(
        ctrl.session(ref_id).expect("r").document().lines().count(),
        lines
    );

    assert_eq!(ctrl.workspace().editing_target(), Some(target));
    assert!(ctrl.workspace().check_content_command(ref_id).is_err());
    assert_eq!(ctrl.session(ref_id).expect("r").history_size(), history);
    assert!(!ctrl.session(ref_id).expect("r").is_dirty());
    assert_eq!(read_bytes(&reference), before);
}

// parity: ReferenceTest::allTabsReplaceNeverWritesATabReference
#[test]
fn all_tabs_replace_never_writes_a_tab_reference() {
    let dir = TempDirGuard::new("replace-tab-ref");
    let (mut ctrl, _, reference, _) = setup_three(&dir);
    assert!(ctrl.show_preview());
    assert_eq!(ctrl.workspace().reference(), ctrl.tab(1));
    verify_all_tabs_leave_reference(&mut ctrl, &reference, true);
}

// parity: ReferenceTest::allTabsReplaceNeverWritesAnOpenedReference
#[test]
fn all_tabs_replace_never_writes_an_opened_reference() {
    let dir = TempDirGuard::new("replace-opened-ref");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let opened = write_ass(
        &dir,
        "opened.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,r0\n",
    );
    assert!(ctrl.open_reference(&opened));
    let ref_id = ctrl.workspace().reference().expect("opened ref");
    assert!(!ctrl.workspace().tabs().contains(&ref_id));
    verify_all_tabs_leave_reference(&mut ctrl, &opened, false);
}

// parity: ReferenceTest::closingTheReferenceKeepsItsTab
#[test]
fn closing_the_reference_keeps_its_tab() {
    let dir = TempDirGuard::new("close-keeps-tab");
    let (mut ctrl, _, _, third) = setup_three(&dir);
    assert!(ctrl.show_preview());
    assert!(ctrl.reference_dock_open());

    let menu = ctrl.open_panel_options_menu();
    let close = menu
        .iter()
        .find(|e| e.id == "panelOptionsClose")
        .expect("close item");
    assert_eq!(close.text, "Close");

    ctrl.close_reference();
    assert!(ctrl.workspace().reference().is_none());
    assert!(!ctrl.reference_linked());
    assert_eq!(ctrl.workspace().tabs().len(), 3);
    assert!(!ctrl.reference_dock_open());
    assert!(ctrl.can_show_preview());

    assert!(ctrl.open_reference(&third));
    assert!(!ctrl.reference_linked());
}

// parity: ReferenceTest::choosingThePreviewedTabEndsTheReference
#[test]
fn choosing_the_previewed_tab_ends_the_reference() {
    let dir = TempDirGuard::new("choose-tab-ends-ref");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let tab1 = ctrl.tab(1).expect("tab1");

    assert!(ctrl.show_preview());
    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.workspace().editing_target(), Some(tab1));
    assert!(ctrl.workspace().reference().is_none());
    assert!(!ctrl.reference_linked());
    assert!(ctrl.workspace().check_content_command(tab1).is_ok());
    assert!(!ctrl.reference_dock_open());
}

// parity: ReferenceTest::theTrayStaysAcrossTabSwitches
#[test]
fn the_tray_stays_across_tab_switches() {
    let dir = TempDirGuard::new("tray-stays");
    let (mut ctrl, _, reference, _) = setup_three(&dir);
    let before = read_bytes(&reference);
    let ref_id = ctrl.tab(1).expect("tab1");
    let tab2 = ctrl.tab(2).expect("tab2");

    assert!(ctrl.show_preview());
    assert!(ctrl.reference_dock_open());
    assert!(ctrl.press_grid_nav(FocusedGrid::Editing, 1, false));
    assert_eq!(ctrl.reference_row(), Some(2));
    assert_eq!(ctrl.reference_match_count(), 1);

    assert!(ctrl.select_tab(2));
    assert_eq!(ctrl.workspace().editing_target(), Some(tab2));
    assert_eq!(ctrl.workspace().reference(), Some(ref_id));
    assert!(ctrl.workspace().reference_is_tab());
    assert!(ctrl.reference_linked());
    assert!(ctrl.reference_dock_open());
    assert_eq!(ctrl.reference_match_count(), 2);
    assert_eq!(ctrl.reference_row(), Some(0));
    assert_eq!(ctrl.reference_match_status(), "Match 1 of 2");
    assert!(ctrl.workspace().check_content_command(ref_id).is_err());

    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.workspace().reference(), Some(ref_id));
    assert!(ctrl.reference_dock_open());
    assert_eq!(ctrl.reference_row(), Some(2));
    assert_eq!(ctrl.reference_match_status(), "Match 1 of 1");
    assert!(!ctrl.session(ref_id).expect("r").is_dirty());
    assert_eq!(read_bytes(&reference), before);
}

// parity: ReferenceTest::theMenuListsTheClickedRowsOccurrencesInEveryOtherTab
#[test]
fn the_menu_lists_the_clicked_rows_occurrences_in_every_other_tab() {
    let dir = TempDirGuard::new("occurrences-menu");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let tab0 = ctrl.tab(0).expect("tab0");
    let tab2 = ctrl.tab(2).expect("tab2");
    assert!(ctrl.show_preview());
    assert_eq!(ctrl.reference_row(), Some(0));

    let format_rows = |rows: &[hikari_panel_tabs::ReferenceOccurrenceRow]| -> Vec<String> {
        rows.iter()
            .map(|r| format!("{}{}", r.text, if r.checked { "*" } else { "" }))
            .collect()
    };
    assert_eq!(
        format_rows(&ctrl.reference_occurrences()),
        vec!["edit.ass, line 1*", "third.ass, line 1"]
    );

    let m4 = ctrl.open_reference_occurrence_menu(4).clone();
    assert!(m4.opened);
    assert_eq!(ctrl.reference_row(), Some(4));
    assert!(m4.no_occurrences_visible);
    assert!(!m4.no_occurrences_enabled);
    assert!(!m4.occurrences_heading_visible);
    assert!(ctrl.copy_reference_selected_lines());
    assert!(ctrl.clipboard().contains("r4"));
    ctrl.close_reference_occurrence_menu();

    let m0 = ctrl.open_reference_occurrence_menu(0).clone();
    assert!(m0.opened);
    assert!(m0.occurrences_heading_visible);
    assert!(!m0.no_occurrences_visible);
    assert_eq!(m0.rows[0].text, "edit.ass, line 1");
    assert!(m0.rows[0].checked);
    assert_eq!(m0.rows[1].text, "third.ass, line 1");

    assert!(ctrl.choose_reference_occurrence(1));
    assert_eq!(ctrl.workspace().reference(), Some(tab2));
    assert!(ctrl.workspace().reference_is_tab());
    assert_eq!(ctrl.reference_row(), Some(0));
    assert_eq!(ctrl.workspace().tabs().len(), 3);

    assert!(ctrl.select_editing_row(2));
    assert_eq!(ctrl.active_row(tab0), Some(2));
    assert_eq!(
        format_rows(&ctrl.reference_occurrences()),
        vec!["edit.ass, line 1", "ref.ass, line 1", "ref.ass, line 3"]
    );
    assert!(ctrl.choose_reference_occurrence(0));
    assert_eq!(ctrl.active_row(tab0), Some(0));
    assert_eq!(ctrl.workspace().reference(), Some(tab2));
}

// parity: ReferenceTest::aComparedGridPreviewsItsPartner
#[test]
fn a_compared_grid_previews_its_partner() {
    let dir = TempDirGuard::new("compared-partner");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let tab2 = ctrl.tab(2).expect("tab2");

    assert!(ctrl.compare_with_tab(2));
    assert!(ctrl.select_editing_row(1));
    assert!(!ctrl.show_preview());
    assert!(ctrl.workspace().reference().is_none());

    assert!(ctrl.select_editing_row(0));
    assert!(ctrl.show_preview());
    assert_eq!(ctrl.workspace().reference(), Some(tab2));
    assert_eq!(ctrl.reference_row(), Some(0));
    assert_eq!(ctrl.reference_match_count(), 1);

    assert!(ctrl.select_editing_row(1));
    assert!(ctrl.reference_no_match());
    assert!(!ctrl.reference_has_nearest());
    assert_eq!(ctrl.reference_row(), Some(0));
    assert_eq!(ctrl.compared_reference_row(0), Some(0));
    assert_eq!(ctrl.compared_reference_row(1), None);

    ctrl.set_reference_linked(false);
    assert_eq!(ctrl.compared_reference_row(0), None);
}

// parity: ReferenceTest::compareWithAReferenceThatIsNoTab
#[test]
fn compare_with_a_reference_that_is_no_tab() {
    let dir = TempDirGuard::new("compare-notab-ref");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let other = write_ass(
        &dir,
        "other.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e1\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,o2\n\
         Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,e3\n",
    );
    let before = read_bytes(&other);
    assert!(ctrl.open_reference(&other));
    let ref_id = ctrl.workspace().reference().expect("ref");
    let tab0 = ctrl.tab(0).expect("tab0");
    assert_eq!(ctrl.workspace().tabs().len(), 3);
    let history = ctrl.session(ref_id).expect("r").history_size();

    let menu = ctrl.open_panel_options_menu();
    let cmp = menu
        .iter()
        .find(|e| e.id == "panelOptions_compareWithReference")
        .expect("compare with ref");
    assert_eq!(cmp.text, "Compare with reference");
    assert!(cmp.enabled);

    assert!(ctrl.compare_with_reference());
    assert!(ctrl.comparison().active());
    assert_eq!(ctrl.comparison().first(), Some(tab0.0));
    assert_eq!(ctrl.comparison().second(), Some(ref_id.0));
    assert!(!ctrl.panel_options_open());
    assert_eq!(ctrl.editing_comparison_states(), "=x=");
    assert_eq!(ctrl.reference_comparison_states(), "=x=");
    assert_eq!(ctrl.workspace().reference(), Some(ref_id));
    assert_eq!(ctrl.session(ref_id).expect("r").history_size(), history);
    assert!(!ctrl.session(ref_id).expect("r").is_dirty());
    assert_eq!(read_bytes(&other), before);

    ctrl.turn_off_comparison();
    assert_eq!(ctrl.reference_comparison_states(), "...");
}

// parity: ReferenceTest::closingANoTabReferenceKeepsItsComparisonAsATab
#[test]
fn closing_a_no_tab_reference_keeps_its_comparison_as_a_tab() {
    let dir = TempDirGuard::new("promote-compared-ref");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let other = write_ass(
        &dir,
        "other.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e1\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,o2\n\
         Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,e3\n",
    );
    assert!(ctrl.open_reference(&other));
    let ref_id = ctrl.workspace().reference().expect("ref");
    let tab0 = ctrl.tab(0).expect("tab0");
    assert!(ctrl.compare_with_reference());
    assert_eq!(ctrl.editing_comparison_states(), "=x=");

    ctrl.close_reference();
    assert!(ctrl.workspace().reference().is_none());
    assert_eq!(ctrl.workspace().tabs().len(), 4);
    assert_eq!(ctrl.tab(3), Some(ref_id));
    assert!(ctrl.comparison().active());
    assert_eq!(ctrl.comparison().first(), Some(tab0.0));
    assert_eq!(ctrl.comparison().second(), Some(ref_id.0));
    assert_eq!(ctrl.editing_comparison_states(), "=x=");

    let next = write_ass(
        &dir,
        "next.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e1\n",
    );
    assert!(ctrl.open_reference(&next));
    assert!(ctrl.reference_dock_open());
    assert_eq!(ctrl.reference_comparison_states(), ".");
    assert_eq!(ctrl.comparison().first(), Some(tab0.0));
    assert_eq!(ctrl.comparison().second(), Some(ref_id.0));

    assert!(ctrl.select_tab(3));
    assert_eq!(ctrl.workspace().editing_target(), Some(ref_id));
    assert_eq!(ctrl.editing_comparison_states(), "=x=");

    assert!(ctrl.close_editing_target());
    assert!(!ctrl.comparison().active());
    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.editing_comparison_states(), "...");
}

// parity: ReferenceTest::aLinkedPartnerScrollsWithTheComparedGrid
#[test]
fn a_linked_partner_scrolls_with_the_compared_grid() {
    let dir = TempDirGuard::new("linked-scroll");
    let (mut ctrl, _, _, _) = setup_three(&dir);
    let fmt_time = |s: usize| format!("{}:{:02}:{:02}.00", s / 3600, (s / 60) % 60, s % 60);

    let mut long_lines = String::new();
    let mut partner_lines = String::new();
    for i in 0..5 {
        let t = fmt_time(3000 + i);
        partner_lines.push_str(&format!("Dialogue: 0,{t},{t},Default,,0,0,0,,lead\n"));
    }
    for i in 0..200 {
        let line = format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,l{i}\n",
            fmt_time(10 + i),
            fmt_time(11 + i)
        );
        long_lines.push_str(&line);
        partner_lines.push_str(&line);
    }

    let long_file = write_ass(&dir, "long.ass", &long_lines);
    let partner_file = write_ass(&dir, "partner.ass", &partner_lines);
    assert!(ctrl.open_file(&long_file).is_some());
    assert!(ctrl.open_file(&partner_file).is_some());
    assert!(ctrl.select_tab(3));
    assert!(ctrl.set_comparison_type(i64::from(compare_by::TIMES)));
    assert!(ctrl.compare_with_tab(4));
    assert!(ctrl.show_preview());

    assert_eq!(ctrl.workspace().reference(), ctrl.tab(4));
    assert!(ctrl.reference_linked());
    assert!(ctrl.reference_dock_open());

    let rh = ctrl.row_height();
    assert!(rh > 0.0);
    let active = ctrl.reference_row();

    ctrl.set_editing_scroll_y(30.0 * rh);
    assert_eq!(ctrl.editing_scroll_y(), 30.0 * rh);
    assert_eq!(ctrl.reference_scroll_y(), 35.0 * rh);
    assert_eq!(ctrl.reference_row(), active);

    ctrl.set_editing_scroll_y(31.5 * rh);
    assert_eq!(ctrl.reference_scroll_y(), 36.0 * rh);

    ctrl.set_reference_linked(false);
    ctrl.set_editing_scroll_y(60.0 * rh);
    assert_eq!(ctrl.reference_scroll_y(), 36.0 * rh);
}

#[test]
fn reference_panel_view_renders_headless_gpui() {
    let dir = TempDirGuard::new("gpui-reference");
    let edit = write_ass(
        &dir,
        "edit.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e1\n",
    );
    let reference = write_ass(
        &dir,
        "ref.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,r0\n",
    );

    run_headless(move |session| async move {
        let win = session
            .open_window(viewport(640, 360), move |_window, cx| {
                cx.new(|cx| {
                    let mut ctrl = ReferenceComparisonController::new(I18n::bundled());
                    ctrl.open_file(&edit);
                    ctrl.open_file(&reference);
                    ctrl.select_tab(0);
                    ctrl.show_preview();
                    ReferencePanelView::new(ctrl, cx)
                })
            })
            .await?;
        let frame = session.capture_frame(win)?;
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless reference panel render");
}
