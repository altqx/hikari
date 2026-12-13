use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_document::Selection;
use hikari_i18n::I18n;
use hikari_panel_tabs::{ReferenceComparisonController, theme_comparison_colours};
use hikari_settings::find_setting;
use hikari_subtitle::LineVisibility;
use hikari_theme::{BuiltinTheme, Colour};
use hikari_tools::subtitle_comparison::compare_by;

static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(1);

const STYLES_HEADER: &str = "[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n";

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-comparison-{tag}-{}-{seq}",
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

fn write_ass(dir: &TempDirGuard, name: &str, styles: &[&str], events: &str) -> PathBuf {
    let path = dir.file(name);
    let mut style_lines = String::from(STYLES_HEADER);
    for style in styles {
        style_lines.push_str(&format!(
            "Style: {style},Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n"
        ));
    }
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\n\n{style_lines}\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    fs::write(&path, content).expect("write ass");
    path
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_default()
}

fn setup_pair(dir: &TempDirGuard) -> (ReferenceComparisonController, PathBuf, PathBuf) {
    let first = write_ass(
        dir,
        "first.ass",
        &["Default", "Sign"],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,two\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n",
    );
    let second = write_ass(
        dir,
        "second.ass",
        &["Sign", "Other", "Default"],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
         Dialogue: 0,0:00:03.50,0:00:04.00,Sign,,0,0,0,,too\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Sign,,0,0,0,,three\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,four\n",
    );
    let mut ctrl = ReferenceComparisonController::new(I18n::bundled());
    assert!(ctrl.open_file(&first).is_some());
    assert!(ctrl.open_file(&second).is_some());
    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.current_tab(), Some(0));
    (ctrl, first, second)
}

// parity: ComparisonTest::menuIsEnabledOnAnotherTab
#[test]
fn menu_is_enabled_on_another_tab() {
    let dir = TempDirGuard::new("menu-enabled");
    let (mut ctrl, _, _) = setup_pair(&dir);

    assert!(!ctrl.open_tab_comparison_menu(None).shown);
    ctrl.close_tab_menu();

    let m0 = ctrl.open_tab_comparison_menu(Some(0)).clone();
    assert!(!m0.enabled);
    assert!(!m0.compare_enabled);
    ctrl.close_tab_menu();

    let m1 = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(m1.tab_menu_opened);
    assert!(m1.enabled);
    assert!(m1.by_times_enabled);
    assert!(m1.by_visible_enabled);
    assert!(m1.by_styles_enabled);
    assert!(m1.compare_enabled);
    assert!(!m1.turn_off_enabled);
    assert!(m1.by_selections_enabled);
    ctrl.close_tab_menu();

    let tab1 = ctrl.tab(1).expect("tab 1");
    ctrl.session_mut(tab1)
        .expect("session 1")
        .set_selection(Selection::default());
    let m1_empty = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(!m1_empty.by_selections_enabled);
    assert!(m1_empty.by_times_enabled);

    assert!(ctrl.trigger_compare_from_menu());
    let m0_active = ctrl.open_tab_comparison_menu(Some(0)).clone();
    assert!(m0_active.enabled);
    assert!(!m0_active.compare_enabled);
    assert!(m0_active.turn_off_enabled);
    assert!(!m0_active.by_times_enabled);
    ctrl.close_tab_menu();

    assert!(!ctrl.open_tab_comparison_menu(None).shown);
}

// parity: ComparisonTest::menuShowsTheSavedCriteria
#[test]
fn menu_shows_the_saved_criteria() {
    let dir = TempDirGuard::new("saved-criteria");
    let (mut ctrl, _, _) = setup_pair(&dir);
    assert!(ctrl.set_comparison_type(i64::from(compare_by::TIMES | compare_by::VISIBLE)));
    assert!(ctrl.set_comparison_styles(vec!["Sign".to_owned()]));

    let m = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(m.by_times_checked);
    assert!(m.by_visible_checked);
    assert!(!m.by_selections_checked);
    assert!(!m.by_styles_checked);
    assert!(m.by_chosen_styles_checked);

    assert_eq!(m.style_items.len(), 2);
    assert_eq!(m.style_items[0].name, "Default");
    assert!(!m.style_items[0].checked);
    assert_eq!(m.style_items[1].name, "Sign");
    assert!(m.style_items[1].checked);
    assert!(!m.style_items.iter().any(|s| s.name == "Other"));
}

// parity: ComparisonTest::criteriaAreSavedAsTheyChange
#[test]
fn criteria_are_saved_as_they_change() {
    let dir = TempDirGuard::new("criteria-saved");
    let (mut ctrl, _, _) = setup_pair(&dir);

    ctrl.open_tab_comparison_menu(Some(1));
    assert_eq!(ctrl.comparison_type(), 0);
    ctrl.toggle_compare_bit(compare_by::TIMES);
    assert_eq!(ctrl.comparison_type(), 1);
    assert!(ctrl.comparison_menu().by_times_checked);

    ctrl.toggle_compare_bit(compare_by::STYLES);
    assert_eq!(ctrl.comparison_type(), 1 | 2);

    ctrl.toggle_compare_bit(compare_by::VISIBLE);
    ctrl.toggle_compare_bit(compare_by::TIMES);
    assert_eq!(ctrl.comparison_type(), 2 | 8);
    assert!(!ctrl.comparison_menu().by_chosen_styles_checked);

    ctrl.toggle_compare_style("Sign");
    assert_eq!(ctrl.comparison_styles(), vec!["Sign".to_owned()]);
    assert_eq!(ctrl.comparison_type(), 2 | 4 | 8);
    assert!(ctrl.comparison_menu().by_chosen_styles_checked);

    ctrl.toggle_compare_style("Sign");
    assert!(ctrl.comparison_styles().is_empty());
    assert_eq!(ctrl.comparison_type(), 2 | 8);
    assert!(!ctrl.comparison_menu().by_chosen_styles_checked);
}

// parity: ComparisonTest::compareColoursBothDocumentsAndWritesNeither
#[test]
fn compare_colours_both_documents_and_writes_neither() {
    let dir = TempDirGuard::new("colours-neither");
    let (mut ctrl, first, second) = setup_pair(&dir);
    let before1 = read_bytes(&first);
    let before2 = read_bytes(&second);
    let tab0 = ctrl.tab(0).expect("tab0");
    let tab1 = ctrl.tab(1).expect("tab1");
    let hist0 = ctrl.session(tab0).expect("s0").history_size();
    let hist1 = ctrl.session(tab1).expect("s1").history_size();

    ctrl.open_tab_comparison_menu(Some(1));
    assert!(ctrl.trigger_compare_from_menu());
    assert!(ctrl.comparison().active());
    assert_eq!(ctrl.comparison().first(), Some(tab0.0));
    assert_eq!(ctrl.comparison().second(), Some(tab1.0));
    assert_eq!(ctrl.editing_comparison_states(), "=x=");
    assert_eq!(ctrl.comparison_marks_for(tab0, 1), vec![1, 1]);

    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "=x=.");
    assert!(ctrl.select_tab(0));

    assert_eq!(ctrl.session(tab0).expect("s0").history_size(), hist0);
    assert_eq!(ctrl.session(tab1).expect("s1").history_size(), hist1);
    assert!(!ctrl.session(tab0).expect("s0").is_dirty());
    assert!(!ctrl.session(tab1).expect("s1").is_dirty());
    assert_eq!(read_bytes(&first), before1);
    assert_eq!(read_bytes(&second), before2);

    ctrl.turn_off_comparison();
    assert!(!ctrl.comparison().active());
    assert_eq!(ctrl.editing_comparison_states(), "...");
    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "....");
}

// parity: ComparisonTest::criteriaChooseThePairs
#[test]
fn criteria_choose_the_pairs() {
    let dir = TempDirGuard::new("criteria-pairs");
    let (mut ctrl, _, _) = setup_pair(&dir);

    ctrl.open_tab_comparison_menu(Some(1));
    ctrl.toggle_compare_bit(compare_by::TIMES);
    assert!(ctrl.trigger_compare_from_menu());
    assert_eq!(ctrl.editing_comparison_states(), "=.=");

    ctrl.open_tab_comparison_menu(Some(1));
    ctrl.toggle_compare_bit(compare_by::STYLES);
    assert!(ctrl.trigger_compare_from_menu());
    assert_eq!(ctrl.editing_comparison_states(), "=..");

    ctrl.open_tab_comparison_menu(Some(1));
    ctrl.toggle_compare_bit(compare_by::TIMES);
    ctrl.toggle_compare_bit(compare_by::STYLES);
    ctrl.toggle_compare_style("Sign");
    assert!(ctrl.trigger_compare_from_menu());
    assert_eq!(ctrl.editing_comparison_states(), ".x.");
}

// parity: ComparisonTest::editsAndUndoCompareAgain
#[test]
fn edits_and_undo_compare_again() {
    let dir = TempDirGuard::new("edits-undo");
    let (mut ctrl, _, _) = setup_pair(&dir);
    assert!(ctrl.set_comparison_type(i64::from(compare_by::SELECTIONS)));
    let tab0 = ctrl.tab(0).expect("tab0");
    let tab1 = ctrl.tab(1).expect("tab1");
    assert!(ctrl.select_line(tab0, 1));
    assert!(ctrl.select_line(tab1, 1));
    assert!(ctrl.compare_with_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), ".x.");

    assert!(ctrl.select_line(tab0, 0));
    assert_eq!(ctrl.editing_comparison_states(), ".x.");

    assert!(ctrl.editor_commit_text("too"));
    assert_eq!(ctrl.editing_comparison_states(), "=..");
    assert!(ctrl.editor_undo());
    assert_eq!(ctrl.editing_comparison_states(), "x..");

    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), ".x..");
    assert!(ctrl.editor_commit_text("one"));
    assert_eq!(ctrl.editing_comparison_states(), ".=..");
    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.editing_comparison_states(), "=..");
}

// parity: ComparisonTest::openingAHiddenBlockComparesAgainOnlyByVisibleLines
#[test]
fn opening_a_hidden_block_compares_again_only_by_visible_lines() {
    for visible in [false, true] {
        let dir = TempDirGuard::new(if visible { "hidden-vis" } else { "hidden-all" });
        let (mut ctrl, _, _) = setup_pair(&dir);
        let flags = compare_by::SELECTIONS | if visible { compare_by::VISIBLE } else { 0 };
        assert!(ctrl.set_comparison_type(i64::from(flags)));
        let tab0 = ctrl.tab(0).expect("tab0");
        let tab1 = ctrl.tab(1).expect("tab1");
        assert!(ctrl.select_line(tab0, 1));
        assert!(ctrl.select_all_lines(tab1));
        assert!(ctrl.compare_with_tab(1));
        assert_eq!(ctrl.editing_comparison_states(), ".x.");

        assert!(ctrl.hide_selected_lines());
        assert!(ctrl.select_line(tab0, 0));
        assert!(ctrl.toggle_hidden_block(0));
        assert_ne!(
            ctrl.session(tab0)
                .expect("s0")
                .document()
                .lines()
                .nth(1)
                .expect("line 1")
                .visibility,
            LineVisibility::Hidden
        );
        assert_eq!(
            ctrl.editing_comparison_states(),
            if visible { "=.." } else { ".x." }
        );
    }
}

// parity: ComparisonTest::closingATabTurnsComparisonOff
#[test]
fn closing_a_tab_turns_comparison_off() {
    let dir = TempDirGuard::new("close-tab-off");
    let (mut ctrl, _, _) = setup_pair(&dir);
    let third = write_ass(
        &dir,
        "third.ass",
        &["Default"],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n",
    );
    assert!(ctrl.open_file(&third).is_some());
    assert!(ctrl.select_tab(0));
    assert!(ctrl.compare_with_tab(1));
    assert!(ctrl.comparison().active());

    assert!(ctrl.review_close_tab(2).is_empty());
    ctrl.finish_close();
    assert!(!ctrl.comparison().active());
    assert_eq!(ctrl.editing_comparison_states(), "...");
}

// parity: ComparisonTest::rightClickOnATabComparesIt
#[test]
fn right_click_on_a_tab_compares_it() {
    let dir = TempDirGuard::new("right-click-tab");
    let (mut ctrl, _, _) = setup_pair(&dir);

    let m = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(m.tab_menu_opened);
    assert!(m.submenu_opened);
    assert_eq!(m.tab_index, Some(1));
    assert!(!m.by_chosen_styles_checked);

    ctrl.open_comparison_styles_submenu();
    assert!(ctrl.comparison_menu().styles_menu_opened);
    assert!(!ctrl.comparison_menu().by_chosen_styles_checked);

    ctrl.toggle_compare_style("Sign");
    assert_eq!(ctrl.comparison_styles(), vec!["Sign".to_owned()]);
    assert!(ctrl.comparison_menu().tab_menu_opened);
    assert!(ctrl.comparison_menu().submenu_opened);
    assert!(ctrl.comparison_menu().styles_menu_opened);
    assert!(
        ctrl.comparison_menu()
            .style_items
            .iter()
            .find(|s| s.name == "Sign")
            .expect("Sign item")
            .checked
    );
    assert!(ctrl.comparison_menu().by_chosen_styles_checked);

    assert!(ctrl.trigger_compare_from_menu());
    assert!(ctrl.comparison().active());
    assert_eq!(ctrl.editing_comparison_states(), ".x.");
    assert!(!ctrl.comparison_menu().tab_menu_opened);
    assert!(!ctrl.comparison_menu().styles_menu_opened);

    let reopened = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(reopened.by_chosen_styles_checked);
    ctrl.close_tab_menu();
}

// parity: ComparisonTest::loadingOtherSubtitlesIntoAComparedTabKeepsThePair
#[test]
fn loading_other_subtitles_into_a_compared_tab_keeps_the_pair() {
    let dir = TempDirGuard::new("load-other-keeps");
    let (mut ctrl, _, _) = setup_pair(&dir);
    assert!(ctrl.compare_with_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "=x=");
    let first_id = ctrl.tab(0).expect("tab0");

    assert!(ctrl.select_tab(1));
    let third = write_ass(
        &dir,
        "third.ass",
        &["Default"],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,uno\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n",
    );
    let (ok, rows) = ctrl.review_open_replacing_target(&third);
    assert!(ok);
    assert!(rows.is_empty());
    ctrl.finish_close();

    assert_eq!(ctrl.workspace().tabs().len(), 2);
    let loaded = ctrl.tab(1).expect("loaded");
    assert_eq!(
        ctrl.session(loaded).expect("s").document().lines().count(),
        2
    );
    assert!(ctrl.comparison().active());
    assert_eq!(ctrl.comparison().first(), Some(first_id.0));
    assert_eq!(ctrl.comparison().second(), Some(loaded.0));
    assert!(ctrl.comparison().table(loaded.0).is_none());
    assert_eq!(ctrl.editing_comparison_states(), "..");

    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.editing_comparison_states(), "=x=");
    assert!(ctrl.editor_commit_text("uno"));
    assert_eq!(ctrl.editing_comparison_states(), "==.");
    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "==");
}

// parity: ComparisonTest::loadingASessionTurnsComparisonOff
#[test]
fn loading_a_session_turns_comparison_off() {
    let dir = TempDirGuard::new("session-turns-off");
    let (mut ctrl, first, second) = setup_pair(&dir);
    let later = dir.file("later.ass");
    let _ = fs::remove_file(&later);

    let mut text = String::from("[HikariSub v0.0.1]\n");
    for (tab, path) in [first.as_path(), later.as_path()].iter().enumerate() {
        let slash = path.to_string_lossy().replace('\\', "/");
        text.push_str(&format!(
            "Tab: {tab}\nVideo: \nPosition: 0\nFFMS2: 1\nSubtitles: {slash}\nActive: 0\nScroll: 0\nEditor: 1\n"
        ));
    }
    let kls = dir.file("comparison.kls");
    fs::write(&kls, text).expect("write kls");

    assert!(ctrl.compare_with_tab(1));
    let (ok, rows) = ctrl.review_session(&kls);
    assert!(ok);
    assert!(rows.is_empty());
    ctrl.finish_close();

    assert_eq!(ctrl.workspace().tabs().len(), 2);
    assert_eq!(ctrl.unresolved_restores().len(), 1);
    assert!(!ctrl.comparison().active());
    assert!(ctrl.comparison().first().is_none());
    assert!(ctrl.comparison().second().is_none());
    assert!(ctrl.comparison().tabled().is_empty());

    let m = ctrl.open_tab_comparison_menu(None).clone();
    assert!(!m.enabled);
    assert!(!m.turn_off_enabled);
    ctrl.close_tab_menu();

    assert_eq!(ctrl.current_tab(), Some(1));
    assert!(ctrl.select_tab(0));
    assert_eq!(ctrl.editing_comparison_states(), "...");
    assert!(ctrl.editor_commit_text("uno"));
    assert_eq!(ctrl.editing_comparison_states(), "...");

    assert!(ctrl.compare_with_tab(1));
    let tab0 = ctrl.tab(0).expect("tab0");
    let tab1 = ctrl.tab(1).expect("tab1");
    assert_eq!(ctrl.comparison().first(), Some(tab0.0));
    assert!(ctrl.comparison().table(tab1.0).is_some());

    fs::copy(&second, &later).expect("copy later");
    assert!(ctrl.retry_restore(0));
    let loaded = ctrl.tab(1).expect("loaded");
    assert!(ctrl.comparison().active());
    assert_eq!(ctrl.comparison().second(), Some(loaded.0));
    assert!(ctrl.comparison().table(loaded.0).is_none());

    assert!(ctrl.editor_commit_text("too"));
    assert_eq!(ctrl.editing_comparison_states(), "xx=");
    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "xx=.");
}

// parity: ComparisonTest::anEarlierPairKeepsNoTable
#[test]
fn an_earlier_pair_keeps_no_table() {
    let dir = TempDirGuard::new("earlier-pair");
    let (mut ctrl, _, _) = setup_pair(&dir);
    let third = write_ass(
        &dir,
        "third.ass",
        &["Default"],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n",
    );
    assert!(ctrl.open_file(&third).is_some());
    assert!(ctrl.select_tab(0));
    assert!(ctrl.compare_with_tab(1));
    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "=x=.");

    assert!(ctrl.select_tab(0));
    assert!(ctrl.compare_with_tab(2));
    let tab1 = ctrl.tab(1).expect("tab1");
    assert!(ctrl.comparison().table(tab1.0).is_none());
    assert!(ctrl.select_tab(1));
    assert_eq!(ctrl.editing_comparison_states(), "....");

    assert!(ctrl.select_tab(0));
    ctrl.turn_off_comparison();
    assert!(ctrl.comparison().tabled().is_empty());

    assert!(ctrl.select_tab(1));
    assert!(ctrl.select_line(tab1, 3));
    assert!(ctrl.duplicate_lines());
    assert_eq!(
        ctrl.session(tab1).expect("s1").document().lines().count(),
        5
    );
    assert_eq!(ctrl.editing_comparison_states(), ".....");
    assert!(ctrl.comparison().tabled().is_empty());
}

// parity: ComparisonTest::translationModeComparesTheTranslation
#[test]
fn translation_mode_compares_the_translation() {
    let dir = TempDirGuard::new("tl-mode");
    let (mut ctrl, _, _) = setup_pair(&dir);
    let tl = dir.file("translation.ass");
    let tl_script = format!(
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: TLmode\n\n{STYLES_HEADER}\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,one\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,uno\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,TLmode,,0,0,0,,two\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,dos\n"
    );
    fs::write(&tl, tl_script).expect("write tl");
    let plain = write_ass(
        &dir,
        "plain.ass",
        &["Default"],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,uno\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n",
    );

    let tl_id = ctrl.open_file(&tl).expect("open tl");
    assert!(ctrl.open_file(&plain).is_some());
    assert!(ctrl.is_translation_mode(tl_id));
    assert_eq!(
        ctrl.session(tl_id).expect("tl").document().lines().count(),
        2
    );

    assert!(ctrl.select_tab(2));
    assert!(ctrl.compare_with_tab(3));
    assert_eq!(ctrl.editing_comparison_states(), "=x");
    assert!(ctrl.select_tab(3));
    assert_eq!(ctrl.editing_comparison_states(), "=x");
    assert!(ctrl.compare_with_tab(2));
    assert_eq!(ctrl.editing_comparison_states(), "=x");
    assert!(ctrl.select_tab(2));
    assert_eq!(ctrl.editing_comparison_states(), "=x");
}

// parity: ComparisonTest::aStyleShownTwiceIsUncheckedAtOnce
#[test]
fn a_style_shown_twice_is_unchecked_at_once() {
    let dir = TempDirGuard::new("style-twice");
    let (mut ctrl, _, _) = setup_pair(&dir);
    assert!(ctrl.set_comparison_styles(vec!["Sign".to_owned()]));

    ctrl.open_tab_comparison_menu(Some(1));
    ctrl.close_tab_menu();
    let m = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(
        m.style_items
            .iter()
            .find(|s| s.name == "Sign")
            .expect("Sign")
            .checked
    );

    ctrl.toggle_compare_style("Sign");
    assert!(ctrl.comparison_styles().is_empty());
    assert_eq!(ctrl.comparison_type(), 0);

    let m2 = ctrl.open_tab_comparison_menu(Some(1)).clone();
    assert!(
        !m2.style_items
            .iter()
            .find(|s| s.name == "Sign")
            .expect("Sign")
            .checked
    );
    assert!(!m2.by_chosen_styles_checked);
}

// parity: ComparisonTest::coloursAreFixedPerTheme
#[test]
fn colours_are_fixed_per_theme() {
    for id in [
        "grid.comparisonOutline",
        "grid.comparisonMismatch",
        "grid.comparisonMatch",
        "grid.comparisonCommentMismatch",
        "grid.comparisonCommentMatch",
    ] {
        assert!(find_setting(id).is_none(), "{id}");
    }

    let dir = TempDirGuard::new("theme-colours");
    let (mut ctrl, _, _) = setup_pair(&dir);

    ctrl.set_theme(BuiltinTheme::Dark);
    let dark_expected = [
        Colour::from_rgb(0x27, 0x00, 0xFF),
        Colour::from_rgb(0x27, 0x2B, 0x32),
        Colour::from_rgb(0x3A, 0x3E, 0x45),
        Colour::from_rgb(0x00, 0x31, 0x76),
        Colour::from_rgb(0x36, 0x62, 0xA1),
    ];
    assert_eq!(theme_comparison_colours(BuiltinTheme::Dark), dark_expected);
    assert_eq!(ctrl.comparison_colours(false), dark_expected);
    assert_eq!(ctrl.comparison_colours(true), dark_expected);

    ctrl.set_theme(BuiltinTheme::Light);
    let light_expected = [
        Colour::from_rgb(0xFF, 0xFF, 0xFF),
        Colour::from_rgb(0xFF, 0x00, 0x0C),
        Colour::from_rgb(0xB7, 0xAC, 0x00),
        Colour::from_rgb(0x9C, 0x00, 0x00),
        Colour::from_rgb(0x81, 0x79, 0x00),
    ];
    assert_eq!(
        theme_comparison_colours(BuiltinTheme::Light),
        light_expected
    );
    assert_eq!(ctrl.comparison_colours(false), light_expected);
    assert_eq!(ctrl.comparison_colours(true), light_expected);
}
