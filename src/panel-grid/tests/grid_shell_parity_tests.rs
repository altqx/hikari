#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{JoinKind, SplitUnit};
use hikari_i18n::I18n;
use hikari_panel_grid::{GridMenuActionState, GridShellController, GridShellFocus, SCROLLBAR_ROOM};
use hikari_settings::{DefaultValue, SettingValue, find_setting, ids};
use hikari_subtitle::{Line, LineId, SharedLine, SubtitleFormat};
use hikari_tools::select_lines::{SelectAction, SelectField, SelectLinesSettings, SelectMode};
use hikari_tools::shift_times::ShiftTimesSettings;

static DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-grid-shell-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const EPISODE: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second
";

const TRANSLATION_SAMPLE: &str = "\
[Script Info]
TLMode: Yes

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Gate
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Bridge
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\i1}Wall {\\b1}high
";

fn session_of(ass: &str) -> DocumentSession {
    DocumentSession::new(
        SubtitleDocument::new(load_ass(ass.as_bytes()).document),
        false,
    )
}

fn translation_session() -> DocumentSession {
    let mut doc = SubtitleDocument::new(load_ass(TRANSLATION_SAMPLE.as_bytes()).document);
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    for (idx, tr) in [
        (0, b"Brama".as_slice()),
        (1, b"Most".as_slice()),
        (2, b"{\\i1}Wall {\\b1}high".as_slice()),
    ] {
        if let Some(existing) = doc.line(ids[idx]) {
            let mut next = (**existing).clone();
            next.translation = tr.to_vec();
            next.edited = true;
            doc.replace_line(SharedLine::new(next));
        }
    }
    DocumentSession::new(doc, false)
}

fn texts(ctrl: &GridShellController) -> Vec<String> {
    ctrl.session()
        .expect("active session")
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn many_lines_session(count: usize) -> DocumentSession {
    let mut ass = String::from("[Events]\n");
    for i in 0..count {
        ass.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line {i}\n"
        ));
    }
    session_of(&ass)
}

fn col_index_by_title(ctrl: &GridShellController, title: &str) -> usize {
    (0..ctrl.column_count())
        .find(|&c| ctrl.column_title(c) == title)
        .unwrap_or_else(|| panic!("missing column {title}"))
}

// parity: ShellTest::tagsInTheGridShowReplaceOrHide
#[test]
fn tags_in_the_grid_show_replace_or_hide() {
    let ass = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Hi{\\i0} there\n";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));
    let text_col = col_index_by_title(&ctrl, "Text");

    assert_eq!(ctrl.cell_text(0, text_col), "{\\i1}Hi{\\i0} there");
    let menu = ctrl.tags_menu();
    assert_eq!(menu.title, "Tags in the Grid");
    assert_eq!(menu.icon_role, "hide-tags");
    assert_eq!(menu.checked_mode, 0);

    ctrl.set_tags_mode(1);
    assert_eq!(ctrl.cell_text(0, text_col), "☀Hi☀ there");
    assert_eq!(ctrl.settings().integer(ids::GRID_TAGS_MODE), 1);
    assert_eq!(ctrl.tags_menu().checked_mode, 1);

    ctrl.set_setting(
        ids::GRID_TAGS_SWAP_CHARACTER,
        SettingValue::Text("~".to_owned()),
    );
    assert_eq!(ctrl.cell_text(0, text_col), "~Hi~ there");

    ctrl.set_tags_mode(2);
    assert_eq!(ctrl.cell_text(0, text_col), "Hi there");
    assert_eq!(ctrl.tags_menu().checked_mode, 2);

    assert!(ctrl.run_global_hotkey("GLOBAL_HIDE_TAGS"));
    assert_eq!(ctrl.cell_text(0, text_col), "{\\i1}Hi{\\i0} there");
    assert_eq!(ctrl.settings().integer(ids::GRID_TAGS_MODE), 0);
    assert_eq!(ctrl.status_text(), "Tags in the Grid: Show");

    assert!(ctrl.run_global_hotkey("GLOBAL_HIDE_TAGS"));
    assert_eq!(ctrl.cell_text(0, text_col), "~Hi~ there");
    assert_eq!(ctrl.status_text(), "Tags in the Grid: Replace with symbol");

    assert!(ctrl.run_global_hotkey("GLOBAL_HIDE_TAGS"));
    assert_eq!(ctrl.cell_text(0, text_col), "Hi there");
    assert_eq!(ctrl.status_text(), "Tags in the Grid: Hide");

    assert_eq!(ctrl.tags_menu().editor_icon_role, "hide-tags");
    assert!(ctrl.tags_menu().editor_show_tags);

    assert!(ctrl.run_global_hotkey("GLOBAL_GRID_TAGS_SHOW"));
    assert_eq!(ctrl.cell_text(0, text_col), "{\\i1}Hi{\\i0} there");
    assert!(ctrl.tags_menu().editor_show_tags);

    ctrl.set_setting(
        ids::GRID_TAGS_SWAP_CHARACTER,
        SettingValue::Text("☀".to_owned()),
    );
}

// parity: ShellTest::wheelOverTheGridScrollsIt
#[test]
fn wheel_over_the_grid_scrolls_it() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 300.0);
    ctrl.open_tab(many_lines_session(300));
    let initial_sel = ctrl.session().expect("session").selection().clone();
    let row = ctrl.row_height();
    let notch = 3.0 * row;

    ctrl.set_content_y(0.0);
    ctrl.wheel_scroll(0.0, -120);
    assert!((ctrl.content_y() - notch).abs() < 0.01);
    ctrl.wheel_scroll(0.0, -120);
    assert!((ctrl.content_y() - 2.0 * notch).abs() < 0.01);
    ctrl.wheel_scroll(-5.0, -40);
    assert!((ctrl.content_y() - (2.0 * notch + 5.0)).abs() < 0.01);
    ctrl.wheel_scroll(0.0, 120);
    assert!((ctrl.content_y() - (notch + 5.0)).abs() < 0.01);

    let after_sel = ctrl.session().expect("session").selection().clone();
    assert_eq!(after_sel.active, initial_sel.active);
    assert_eq!(after_sel.selected, initial_sel.selected);

    ctrl.wheel_scroll(0.0, -1200);
    let top_row = (ctrl.content_y() / row).floor() as usize;
    assert!(top_row > 0);

    ctrl.open_tab(session_of(EPISODE));
    assert!((ctrl.content_y() - 0.0).abs() < 0.01);

    assert!(ctrl.select_tab(0));
    assert!((ctrl.content_y() - top_row as f32 * row).abs() < 0.01);
}

// parity: ShellTest::gridScrollBarFollowsWheelDragAndTrack
#[test]
fn grid_scroll_bar_follows_wheel_drag_and_track() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 300.0);
    ctrl.open_tab(many_lines_session(300));
    ctrl.set_content_y(0.0);

    let m = ctrl.scrollbar_metrics();
    assert!(m.vertical_visible);
    assert!(
        (m.bar_x - (ctrl.layout().viewport_width() + (SCROLLBAR_ROOM - m.bar_width) / 2.0)).abs()
            < 0.01
    );
    let expected_size = (ctrl.layout().viewport_height() - ctrl.header_height()) / m.range;
    assert!((m.size - expected_size).abs() < 0.001);

    let agrees = |c: &GridShellController| {
        let bm = c.scrollbar_metrics();
        (bm.position * bm.range - c.content_y()).abs() < 0.5
    };

    ctrl.wheel_scroll(0.0, -120);
    assert!((ctrl.content_y() - 3.0 * ctrl.row_height()).abs() < 0.01);
    assert!(agrees(&ctrl));

    ctrl.set_content_y(0.0);
    ctrl.drag_scrollbar_to_fraction(0.5);
    assert!(ctrl.content_y() > m.range / 4.0);
    assert!(agrees(&ctrl));

    ctrl.set_content_y(0.0);
    ctrl.click_scrollbar_track(0.95);
    assert!(ctrl.content_y() > 0.0);
    assert!(agrees(&ctrl));

    ctrl.set_content_y(m.range);
    assert!(agrees(&ctrl));
    let expected_max =
        ctrl.layout().content_height(ctrl.filter().row_count()) - ctrl.layout().viewport_height();
    assert!((ctrl.content_y() - expected_max).abs() < 0.5);

    ctrl.open_tab(session_of(EPISODE));
    let short_m = ctrl.scrollbar_metrics();
    assert!(!short_m.vertical_visible);
    assert!(!short_m.horizontal_visible);
}

// parity: ShellTest::gridColumnWidthsAreSavedAndReset
#[test]
fn grid_column_widths_are_saved_and_reset() {
    let dir = TempDir::new("col-widths");
    let store = dir.0.join("widths.json");

    let mut ctrl =
        GridShellController::with_settings_file(I18n::bundled(), 1000.0, 400.0, store.clone());
    assert!(ctrl.column_widths_setting().is_empty());
    ctrl.open_tab(session_of(EPISODE));
    let style_col = col_index_by_title(&ctrl, "Style");
    let before = ctrl.cell_width(style_col);

    assert!(ctrl.drag_column_divider(style_col, 40.0));
    let expected = (before + 40.0).round();
    assert!((ctrl.cell_width(style_col) - expected).abs() < 0.01);
    assert_eq!(
        ctrl.column_widths_setting(),
        vec![format!("style {}", expected as i32)]
    );

    let mut restarted =
        GridShellController::with_settings_file(I18n::bundled(), 1000.0, 400.0, store);
    restarted.open_tab(session_of(EPISODE));
    let restarted_style = col_index_by_title(&restarted, "Style");
    assert!((restarted.cell_width(restarted_style) - expected).abs() < 0.01);

    assert!(restarted.reset_column_widths_enabled());
    restarted.trigger_reset_column_widths();
    assert!(restarted.column_widths_setting().is_empty());
    assert!((restarted.cell_width(restarted_style) - before).abs() < 0.01);
    assert!(!restarted.reset_column_widths_enabled());

    restarted.set_setting(
        ids::GRID_COLUMN_WIDTHS,
        SettingValue::List(vec!["style 150".to_owned()]),
    );
    assert!((restarted.cell_width(restarted_style) - 150.0).abs() < 0.01);
    assert_eq!(
        restarted.reference_column_widths(),
        restarted.layout().saved_widths()
    );

    restarted.set_setting(ids::GRID_COLUMN_WIDTHS, SettingValue::List(Vec::new()));
    assert!((restarted.cell_width(restarted_style) - before).abs() < 0.01);
    assert!(restarted.reference_column_widths().is_empty());
}

// parity: ShellTest::gridGesturesSelectRanges
#[test]
fn grid_gestures_select_ranges() {
    let five = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,c
Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,d
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,e
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(five));
    let ids: Vec<LineId> = ctrl
        .session()
        .expect("session")
        .document()
        .lines()
        .map(|l| l.id)
        .collect();
    assert_eq!(ids.len(), 5);
    let selected_eq = |c: &GridShellController, rows: &[usize]| {
        let want: BTreeSet<LineId> = rows.iter().map(|&r| ids[r]).collect();
        c.session().expect("session").selection().selected == want
    };

    ctrl.select_home(false);
    assert_eq!(ctrl.session().expect("s").selection().active, Some(ids[0]));
    ctrl.move_selection(1, true);
    ctrl.move_selection(1, true);
    assert!(selected_eq(&ctrl, &[0, 1, 2]));
    assert_eq!(ctrl.session().expect("s").selection().active, Some(ids[2]));
    assert_eq!(ctrl.table_source().selected_rows(), vec![0, 1, 2]);

    ctrl.move_selection(-1, true);
    assert!(selected_eq(&ctrl, &[0, 1]));
    ctrl.select_all();
    assert!(selected_eq(&ctrl, &[0, 1, 2, 3, 4]));
    ctrl.move_selection(1, false);
    assert!(selected_eq(&ctrl, &[2]));

    ctrl.select_row(4, false, false);
    assert!(selected_eq(&ctrl, &[4]));
    ctrl.select_row(1, true, false);
    assert!(selected_eq(&ctrl, &[1, 4]));
    assert_eq!(ctrl.session().expect("s").selection().active, Some(ids[1]));
    ctrl.select_row(3, false, true);
    assert!(selected_eq(&ctrl, &[1, 2, 3]));
    ctrl.select_row(0, false, false);
    ctrl.select_row(1, true, true);
    assert!(selected_eq(&ctrl, &[0, 1]));
    ctrl.drag_select_rows(2, 4);
    assert!(selected_eq(&ctrl, &[2, 3, 4]));

    ctrl.select_home(false);
    {
        let s = ctrl.session_mut().expect("session");
        assert!(s.edit_draft_text(ids[0], b"aZ".to_vec()));
        assert!(s.draft_line().is_some());
    }
    ctrl.move_selection(1, true);
    assert!(ctrl.session().expect("s").draft_line().is_none());
    assert_eq!(texts(&ctrl)[0], "aZ");
    assert!(selected_eq(&ctrl, &[0, 1]));
}

// parity: ShellTest::gridMenuInsertsDuplicatesAndDeletes
#[test]
fn grid_menu_inserts_duplicates_and_deletes() {
    let g3 = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,b
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(g3));
    ctrl.select_home(false);
    ctrl.open_grid_menu();
    assert!(ctrl.grid_menu_open());

    assert!(ctrl.insert_after());
    assert_eq!(texts(&ctrl), vec!["a", "", "b"]);
    {
        let middle = ctrl
            .session()
            .expect("s")
            .document()
            .lines()
            .nth(1)
            .expect("mid");
        assert_eq!(middle.start.value.microseconds(), 2_000_000);
        assert_eq!(middle.end.value.microseconds(), 5_000_000);
    }

    ctrl.select_end(false);
    assert!(ctrl.duplicate_selected());
    assert_eq!(texts(&ctrl), vec!["a", "", "b", "b"]);

    assert!(ctrl.delete_selected());
    assert_eq!(texts(&ctrl), vec!["a", "", "b"]);

    assert!(ctrl.undo());
    assert_eq!(texts(&ctrl), vec!["a", "", "b", "b"]);

    ctrl.select_end(false);
    assert!(ctrl.join_selected(JoinKind::WithPrevious));
    assert_eq!(texts(&ctrl), vec!["a", "", "b\\Nb"]);

    ctrl.select_home(false);
    ctrl.select_end(true);
    assert!(ctrl.join_selected(JoinKind::KeepFirst));
    assert_eq!(texts(&ctrl), vec!["a"]);
}

// parity: ShellTest::disabledGridRowsSayWhy
#[test]
fn disabled_grid_rows_say_why() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(EPISODE));
    ctrl.select_home(false);
    assert_eq!(ctrl.selected_line_count(true), 1);

    let interp: GridMenuActionState = ctrl.menu_action("interpolateLines");
    assert!(!interp.enabled);
    assert!(interp.reason.contains("three"));

    assert_eq!(ctrl.menu_action("gridTypesettingGraph").reason, "");
    ctrl.set_layout_locked(true);
    let graph = ctrl.menu_action("gridTypesettingGraph");
    assert!(!graph.enabled);
    assert_eq!(graph.reason, "The layout is locked");
    ctrl.set_layout_locked(false);
    assert_eq!(ctrl.menu_action("gridTypesettingGraph").reason, "");
    assert_eq!(
        ctrl.menu_action("pasteTranslation").reason,
        ctrl.translation_hint()
    );

    let mut plain_doc = SubtitleDocument::new(load_ass("[Events]\n".as_bytes()).document);
    plain_doc.set_format(SubtitleFormat::PlainText);
    plain_doc.append_line(&SharedLine::new(Line {
        text: b"one".to_vec(),
        ..Line::default()
    }));
    ctrl.open_tab(DocumentSession::new(plain_doc, false));
    assert!(!ctrl.translation_hint().is_empty());
    assert_eq!(
        ctrl.menu_action("pasteTranslation").reason,
        ctrl.translation_hint()
    );
}

// parity: ShellTest::interpolateAcrossLinesThroughTheGridMenu
#[test]
fn interpolate_across_lines_through_the_grid_menu() {
    let ass = "\
[Script Info]
PlayResX: 640
PlayResY: 360

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:01.04,Default,,0,0,0,,{\\fscx100\\bord1}Sign
Dialogue: 0,0:00:01.04,0:00:01.08,Default,,0,0,0,,{\\bord1}Sign
Dialogue: 0,0:00:01.08,0:00:01.12,Default,,0,0,0,,{\\bord1}Sign
Dialogue: 0,0:00:01.12,0:00:01.16,Default,,0,0,0,,{\\fscx200\\bord1}Sign
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));

    ctrl.select_row(0, false, false);
    ctrl.select_row(1, false, true);
    assert!(!ctrl.menu_action("interpolateLines").enabled);
    assert!(
        ctrl.menu_action("interpolateLines")
            .reason
            .contains("three")
    );

    ctrl.select_row(3, false, true);
    assert!(ctrl.menu_action("interpolateLines").enabled);

    assert!(ctrl.open_interpolate_dialog());
    {
        let dlg = ctrl.interpolate_dialog();
        assert!(dlg.visible);
        let plan = dlg.plan.as_ref().expect("interpolate plan");
        assert_eq!(plan.changes.len(), 1);
        assert_eq!(format!("\\{}", plan.changes[0].name), "\\fscx");
        assert_eq!(plan.texts.len(), 4);
        assert!(dlg.apply_enabled());
    }
    let tag_id = ctrl
        .interpolate_dialog()
        .plan
        .as_ref()
        .expect("plan")
        .changes[0]
        .id
        .clone();
    ctrl.toggle_interpolate_tag(&tag_id);
    assert!(!ctrl.interpolate_dialog().apply_enabled());
    ctrl.cancel_interpolate_dialog();
    assert!(!ctrl.interpolate_dialog().visible);
    assert_eq!(texts(&ctrl)[1], "{\\bord1}Sign");

    assert!(ctrl.open_interpolate_dialog());
    ctrl.set_interpolate_accel(2.0);
    assert!(ctrl.interpolate_dialog().apply_enabled());
    let before_steps = ctrl.session().expect("s").history_size();
    assert!(ctrl.apply_interpolate_dialog());
    assert!(!ctrl.interpolate_dialog().visible);
    assert_eq!(ctrl.session().expect("s").history_size(), before_steps + 1);
    assert_eq!(
        ctrl.session()
            .expect("s")
            .step_name(ctrl.session().expect("s").history_cursor()),
        Some(b"Interpolate across Lines".as_slice())
    );
    assert_eq!(texts(&ctrl)[1], "{\\bord1\\fscx111.11}Sign");
    assert_eq!(texts(&ctrl)[2], "{\\bord1\\fscx144.44}Sign");
    assert_eq!(texts(&ctrl)[3], "{\\fscx200\\bord1}Sign");
}

// parity: ShellTest::splitAtTagBlocksAndEveryNFromTheGridMenu
#[test]
fn split_at_tag_blocks_and_every_n_from_the_grid_menu() {
    let ass = "\
[Script Info]
PlayResX: 640
PlayResY: 360

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\b1}ab{\\i1}cd
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\b1}ef{\\i1}gh
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));

    assert_eq!(
        ctrl.menu_action("splitAtTagBlocks").icon_role,
        "split-tag-blocks"
    );
    assert_eq!(ctrl.menu_action("splitEveryN").icon_role, "split-every-n");

    ctrl.select_row(1, false, false);
    let before = ctrl.session().expect("s").history_size();
    assert!(ctrl.split_at_tag_blocks());
    assert_eq!(ctrl.session().expect("s").document().lines().count(), 3);
    assert_eq!(ctrl.session().expect("s").history_size(), before + 1);
    assert!(texts(&ctrl)[2].contains("\\i1}gh"));

    ctrl.select_row(0, false, false);
    let before_every = ctrl.session().expect("s").history_size();
    assert!(ctrl.split_every_n(2, SplitUnit::Seconds));
    assert!(ctrl.session().expect("s").document().lines().count() > 3);
    assert_eq!(ctrl.session().expect("s").history_size(), before_every + 1);
}

// parity: ShellTest::hideColumnsMenuTogglesGridColumns
#[test]
fn hide_columns_menu_toggles_grid_columns() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 1000.0, 400.0);
    ctrl.set_auto_hide_columns(false);
    ctrl.open_tab(session_of(EPISODE));

    assert_eq!(ctrl.table_source().column_count(), 13);
    ctrl.toggle_column_bit(512);
    assert_eq!(ctrl.hidden_columns(), 512);
    assert_eq!(ctrl.table_source().column_count(), 12);
    assert!(!ctrl.column_menu_checked(512));

    ctrl.set_hidden_columns(0);
    assert_eq!(ctrl.table_source().column_count(), 13);
}

// parity: ShellTest::emptyColumnsHideThemselves
#[test]
fn empty_columns_hide_themselves() {
    let def = find_setting(ids::GRID_AUTO_HIDE_COLUMNS).expect("autoHideColumns setting");
    assert_eq!(def.default, DefaultValue::Bool(true));

    let mut ctrl = GridShellController::new(I18n::bundled(), 1000.0, 400.0);
    assert!(ctrl.auto_hide_columns());
    ctrl.open_tab(session_of(EPISODE));

    let empty = vec!["#", "Start", "End", "Style", "CPS", "Wraps", "Text"];
    assert_eq!(ctrl.column_titles(), empty);

    {
        let s = ctrl.session_mut().expect("session");
        let id = s.document().lines().next().expect("first").id;
        let rev = s.revision();
        s.run(Command::new(
            b"Set actor",
            rev,
            BTreeSet::from([id]),
            false,
            move |doc| {
                let Some(existing) = doc.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.actor = b"Ann".to_vec();
                next.edited = true;
                doc.replace_line(SharedLine::new(next))
            },
        ))
        .expect("set actor");
    }
    ctrl.sync_active_tab();
    assert!(ctrl.column_titles().iter().any(|t| t == "Actor"));
    assert_eq!(ctrl.column_titles().len(), empty.len() + 1);

    assert!(ctrl.undo());
    assert_eq!(ctrl.column_titles(), empty);

    ctrl.set_auto_hide_columns(false);
    assert!(!ctrl.settings().boolean(ids::GRID_AUTO_HIDE_COLUMNS));
    assert_eq!(ctrl.column_count(), 13);

    ctrl.set_auto_hide_columns(true);
    assert_eq!(ctrl.column_titles(), empty);

    ctrl.toggle_column_bit(512);
    assert_eq!(ctrl.column_count(), empty.len() - 1);
    ctrl.set_hidden_columns(0);
    assert_eq!(ctrl.settings().integer(ids::GRID_HIDE_COLUMNS), 0);
}

// parity: ShellTest::gridHeadingsNameTheirColumnOnHover
#[test]
fn grid_headings_name_their_column_on_hover() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 1000.0, 400.0);
    ctrl.set_auto_hide_columns(false);
    ctrl.open_tab(session_of(EPISODE));

    let layer_col = col_index_by_title(&ctrl, "L.");
    let vert_col = col_index_by_title(&ctrl, "Vert.");
    let start_col = col_index_by_title(&ctrl, "Start");

    ctrl.hover_header_column(Some(layer_col));
    assert!(ctrl.hover_tooltip_visible());
    assert_eq!(ctrl.hover_tooltip(), "Layer");

    ctrl.hover_header_column(Some(vert_col));
    assert_eq!(ctrl.hover_tooltip(), "Vertical margin");

    ctrl.hover_header_column(Some(start_col));
    assert!(!ctrl.hover_tooltip_visible());
    assert_eq!(ctrl.hover_tooltip(), "");

    ctrl.set_translation_override("grid-layer", Some("Warstwa".to_owned()));
    ctrl.hover_header_column(Some(layer_col));
    assert!(ctrl.hover_tooltip_visible());
    assert_eq!(ctrl.hover_tooltip(), "Warstwa");

    ctrl.hover_header_column(None);
    assert!(!ctrl.hover_tooltip_visible());
}

// parity: ShellTest::hiddenLinesLeaveTheGridAndMarksReopenThem
#[test]
fn hidden_lines_leave_the_grid_and_marks_reopen_them() {
    let g8 = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(g8));
    assert_eq!(ctrl.table_source().row_count(), 3);

    ctrl.select_home(false);
    ctrl.move_selection(1, false);
    assert!(ctrl.hide_selected_lines());
    assert_eq!(ctrl.table_source().row_count(), 2);
    assert!(ctrl.filtered());
    assert!(ctrl.selection_status().contains("hidden"));
    assert!((ctrl.mark_width() - 11.0).abs() < 0.01);

    assert!(ctrl.click_hidden_mark_at_row(1));
    assert_eq!(ctrl.table_source().row_count(), 3);

    assert!(ctrl.turn_off_filtering());
    assert!(!ctrl.filtered());
    assert!((ctrl.mark_width() - 0.0).abs() < 0.01);
}

// parity: ShellTest::gridHeaderFilterNarrowsTheGridOverTheStyleFilterWithoutAnUndoStep
#[test]
fn grid_header_filter_narrows_the_grid_over_the_style_filter_without_an_undo_step() {
    let ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize
Style: Default,Arial,20
Style: Sign,Arial,20
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,two
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));
    assert_eq!(ctrl.filter().row_count(), 3);
    let steps = ctrl.session().expect("s").history_size();

    ctrl.set_focus(GridShellFocus::HeaderFilter);
    ctrl.type_grid_filter("O");
    assert_eq!(ctrl.grid_filter_text(), "O");
    assert_eq!(ctrl.filter().row_count(), 2);
    assert_eq!(ctrl.session().expect("s").history_size(), steps);

    ctrl.set_style_filter("Sign", true);
    assert!(ctrl.apply_filter_lines());
    assert_eq!(ctrl.filter().row_count(), 1);
    assert_eq!(ctrl.focus(), GridShellFocus::HeaderFilter);

    ctrl.press_grid_filter_escape();
    assert_eq!(ctrl.grid_filter_text(), "");
    assert_eq!(ctrl.filter().row_count(), 2);
    assert_eq!(ctrl.focus(), GridShellFocus::HeaderFilter);

    ctrl.press_grid_filter_escape();
    assert_ne!(ctrl.focus(), GridShellFocus::HeaderFilter);

    assert!(ctrl.turn_off_filtering());
    assert_eq!(ctrl.filter().row_count(), 3);
}

// parity: ShellTest::gridHeaderFilterShowsAnEmptyStateAndEnterGoesToTheFirstShownLine
#[test]
fn grid_header_filter_shows_an_empty_state_and_enter_goes_to_the_first_shown_line() {
    let ass = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));
    let third_id = ctrl
        .session()
        .expect("s")
        .document()
        .lines()
        .nth(2)
        .expect("third")
        .id;

    assert!(!ctrl.empty_state_visible());
    ctrl.set_focus(GridShellFocus::HeaderFilter);
    ctrl.type_grid_filter("zz");
    assert!(ctrl.empty_state_visible());
    assert_eq!(ctrl.empty_state_text(), "No lines match the filter");

    ctrl.set_grid_filter_text("hre");
    assert!(!ctrl.empty_state_visible());
    assert!(ctrl.press_grid_filter_enter());
    assert_eq!(
        ctrl.session().expect("s").selection().active,
        Some(third_id)
    );
    assert_eq!(ctrl.focus(), GridShellFocus::Grid);
    ctrl.set_grid_filter_text("");
}

// parity: ShellTest::gridHeaderFilterKeepsAnEditedLineAndUndoRechecksIt
#[test]
fn grid_header_filter_keeps_an_edited_line_and_undo_rechecks_it() {
    let ass = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));
    let ids: Vec<LineId> = ctrl
        .session()
        .expect("s")
        .document()
        .lines()
        .map(|l| l.id)
        .collect();

    ctrl.select_row(1, false, false);
    ctrl.set_grid_filter_text("two");
    assert_eq!(ctrl.filter().row_count(), 1);

    {
        let s = ctrl.session_mut().expect("s");
        assert!(s.edit_draft_text(ids[1], b"deux".to_vec()));
    }
    ctrl.sync_active_tab();
    assert_eq!(ctrl.filter().row_count(), 1);

    assert!(ctrl.commit_pending_draft());
    assert_eq!(texts(&ctrl)[1], "deux");
    assert_eq!(ctrl.filter().row_count(), 1);

    assert!(ctrl.undo());
    assert_eq!(texts(&ctrl)[1], "two");
    assert_eq!(ctrl.filter().row_count(), 1);

    ctrl.set_grid_filter_text("");
    ctrl.select_row(0, false, false);
    ctrl.set_grid_filter_text("o");
    assert_eq!(ctrl.filter().row_count(), 2);
}

// parity: ShellTest::gridHeaderFilterHidesLinesFromActionsUnlessFilteringIsIgnored
#[test]
fn grid_header_filter_hides_lines_from_actions_unless_filtering_is_ignored() {
    let ass = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));
    let start_of = |c: &GridShellController, row: usize| {
        c.session()
            .expect("s")
            .document()
            .lines()
            .nth(row)
            .expect("row")
            .start
            .value
            .microseconds()
    };

    ctrl.select_all();
    assert_eq!(ctrl.selected_line_count(false), 3);
    ctrl.set_grid_filter_text("o");
    assert_eq!(ctrl.filter().row_count(), 2);
    assert_eq!(ctrl.selected_line_count(false), 3);
    assert!(ctrl.selection_status().contains("(1 hidden)"));

    assert!(ctrl.copy_lines());
    assert!(ctrl.clipboard_text().contains(",three"));

    let shift = ShiftTimesSettings {
        time_ms: 1000,
        forward: true,
        which_lines: 0,
        which_times: 0,
        ..ShiftTimesSettings::default()
    };
    assert!(ctrl.apply_shift(&shift));
    assert_eq!(start_of(&ctrl, 0), 2_000_000);
    assert_eq!(start_of(&ctrl, 1), 4_000_000);
    assert_eq!(start_of(&ctrl, 2), 5_000_000);

    ctrl.set_ignore_filtering_in_actions(true);
    assert!(ctrl.apply_shift(&shift));
    assert_eq!(start_of(&ctrl, 2), 6_000_000);

    let find_e = SelectLinesSettings {
        find: b"e".to_vec(),
        field: SelectField::Text,
        mode: SelectMode::Select,
        action: SelectAction::None,
        ..SelectLinesSettings::default()
    };
    assert_eq!(ctrl.run_select_lines(&find_e).expect("select").count, 2);
    ctrl.set_ignore_filtering_in_actions(false);
    assert_eq!(ctrl.run_select_lines(&find_e).expect("select").count, 1);
}

// parity: ShellTest::columnsWindowCountsItsLinesAndKeepsToItsTab
#[test]
fn columns_window_counts_its_lines_and_keeps_to_its_tab() {
    let c9 = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_description],0,0,0,,Signs
Dialogue: 0,0:00:03.00,0:00:04.00,Default,[tree_opened],0,0,0,,m1
Dialogue: 0,0:00:05.00,0:00:06.00,Default,[tree_opened],0,0,0,,m2
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    let columns_tab = ctrl.open_tab(session_of(c9));
    let all_ids: Vec<LineId> = ctrl
        .session()
        .expect("s")
        .document()
        .lines()
        .map(|l| l.id)
        .collect();
    let select_all_raw = |c: &mut GridShellController| {
        let all: BTreeSet<LineId> = all_ids.iter().copied().collect();
        c.session_mut().expect("s").set_selection(Selection {
            active: Some(all_ids[0]),
            selected: all,
            anchor: Some(all_ids[0]),
            extent: None,
        });
        c.sync_active_tab();
    };

    select_all_raw(&mut ctrl);
    assert_eq!(ctrl.selected_line_count(false), 4);
    assert_eq!(ctrl.selected_line_count(true), 4);

    assert!(ctrl.toggle_group_at_proxy_row(1));
    assert_eq!(ctrl.table_source().row_count(), 2);

    select_all_raw(&mut ctrl);
    assert_eq!(ctrl.selected_line_count(false), 4);
    assert_eq!(ctrl.selected_line_count(true), 2);

    ctrl.open_columns_window(true);
    assert!(ctrl.columns_window().visible);
    assert_eq!(ctrl.columns_window().line_count, 2);

    ctrl.close_columns_window();
    assert!(!ctrl.columns_window().visible);

    ctrl.open_columns_window(false);
    assert!(ctrl.columns_window().visible);
    assert_eq!(ctrl.columns_window().line_count, 4);

    ctrl.open_tab(session_of(
        "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n",
    ));
    assert_ne!(ctrl.current_tab(), columns_tab);
    assert!(!ctrl.columns_window().visible);

    assert!(ctrl.select_tab(columns_tab));
    assert!(ctrl.toggle_group_at_proxy_row(1));
    assert_eq!(ctrl.table_source().row_count(), 4);
}

// parity: ShellTest::gridShowsTheTranslationColumnWithTheOriginal
#[test]
fn grid_shows_the_translation_column_with_the_original() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 1000.0, 400.0);
    ctrl.set_setting(ids::TRANSLATION_SHOW_ORIGINAL, SettingValue::Bool(true));
    ctrl.open_tab(translation_session());

    let cols = ctrl.column_count();
    assert_eq!(ctrl.column_title(cols - 1), "Translation");
    assert_eq!(ctrl.column_title(cols - 2), "Original text");
    assert_eq!(ctrl.cell_text(0, cols - 2), "Gate");
    assert_eq!(ctrl.cell_text(0, cols - 1), "Brama");
    assert!((ctrl.cell_width(cols - 1) - ctrl.cell_width(cols - 2)).abs() < 1.0);

    assert!(ctrl.turn_off_translation_mode());
    assert_eq!(ctrl.column_count(), cols - 1);
    assert_eq!(ctrl.column_title(ctrl.column_count() - 1), "Text");
    assert_eq!(ctrl.cell_text(0, ctrl.column_count() - 1), "Brama");
}

// parity: ShellTest::gridTextShowsTheTranslationWithoutTheOriginal
#[test]
fn grid_text_shows_the_translation_without_the_original() {
    let mut ctrl = GridShellController::new(I18n::bundled(), 1000.0, 400.0);
    ctrl.set_setting(ids::TRANSLATION_SHOW_ORIGINAL, SettingValue::Bool(false));
    ctrl.open_tab(translation_session());

    let last = ctrl.column_count() - 1;
    assert_eq!(ctrl.column_title(last), "Text");
    assert_eq!(ctrl.cell_text(0, last), "Brama");
    assert_eq!(ctrl.cell_text(2, last), "{\\i1}Wall {\\b1}high");
}

// parity: ShellTest::gridMarksTheLinesOnTheCurrentFrame
#[test]
fn grid_marks_the_lines_on_the_current_frame() {
    let ass = "\
[Events]
Dialogue: 0,0:00:00.00,0:00:00.50,Default,,0,0,0,,a
Dialogue: 0,0:00:00.40,0:00:01.20,Default,,0,0,0,,b
Comment: 0,0:00:00.40,0:00:01.20,Default,,0,0,0,,note
Dialogue: 0,0:00:01.50,0:00:01.90,Default,,0,0,0,,c
";
    let mut ctrl = GridShellController::new(I18n::bundled(), 900.0, 400.0);
    ctrl.open_tab(session_of(ass));
    let ids: Vec<LineId> = ctrl
        .session()
        .expect("s")
        .document()
        .lines()
        .map(|l| l.id)
        .collect();

    assert!(ctrl.mark_current_frame());
    assert!(ctrl.marked_on_frame_ids().is_empty());

    ctrl.open_video_cfr(24.0);
    assert_eq!(ctrl.shown_frame(), Some(0));
    assert_eq!(ctrl.marked_on_frame_ids(), BTreeSet::from([ids[0]]));

    assert!(ctrl.show_frame_at(11));
    let at_11 = BTreeSet::from([ids[0], ids[1]]);
    assert_eq!(ctrl.marked_on_frame_ids(), at_11);
    assert_eq!(ctrl.on_frame_ticks().len(), 2);

    assert!(ctrl.select_lines_visible_on_video());
    assert_eq!(ctrl.session().expect("s").selection().selected, at_11);

    assert!(ctrl.show_frame_at(47));
    assert!(ctrl.marked_on_frame_ids().is_empty());
    assert_eq!(ctrl.on_frame_ticks().len(), 0);

    assert!(ctrl.show_frame_at(40));
    assert_eq!(ctrl.marked_on_frame_ids(), BTreeSet::from([ids[3]]));

    let item = ctrl.menu_action("markCurrentFrameMenuItem");
    assert_eq!(item.command, "GLOBAL_GRID_MARK_CURRENT_FRAME");
    assert!(item.checked);

    assert!(ctrl.run_global_hotkey("GLOBAL_GRID_MARK_CURRENT_FRAME"));
    assert!(!ctrl.settings().boolean(ids::GRID_MARK_CURRENT_FRAME));
    assert!(ctrl.marked_on_frame_ids().is_empty());
    assert!(!ctrl.menu_action("markCurrentFrameMenuItem").checked);

    assert!(ctrl.show_frame_at(11));
    assert_eq!(ctrl.shown_frame(), Some(11));
    assert!(ctrl.marked_on_frame_ids().is_empty());

    assert!(ctrl.run_global_hotkey("GLOBAL_GRID_MARK_CURRENT_FRAME"));
    assert!(ctrl.settings().boolean(ids::GRID_MARK_CURRENT_FRAME));
    assert_eq!(ctrl.marked_on_frame_ids(), at_11);
    assert!(ctrl.menu_action("markCurrentFrameMenuItem").checked);
}
