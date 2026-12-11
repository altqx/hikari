#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    FilterSettings, GridSelection, HiddenBlockKind, filter_by, filter_lines, hidden_block_after,
    hide_selected_lines, is_filtered, toggle_hidden_block, turn_off_filtering,
};
use hikari_subtitle::{LineId, LineVisibility, SharedLine};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

const FOUR: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,b
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c
Dialogue: 0,0:00:07.00,0:00:08.00,Sign,,0,0,0,,d
";

fn hidden_str(session: &DocumentSession) -> String {
    session
        .document()
        .lines()
        .map(|l| match l.visibility {
            LineVisibility::Hidden => 'h',
            LineVisibility::Visible => 'v',
            LineVisibility::VisibleBlock => 'b',
        })
        .collect()
}

fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

// parity: FilterTest.StylesCommentsAndInversion
#[test]
fn styles_comments_and_inversion() {
    let mut session = DocumentSession::new(load(FOUR), false);
    let steps = session.history_size();
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::STYLES,
            styles: vec![b"Sign".to_vec()],
            invert: false,
            add_to_filter: false,
        },
        None,
        false,
    )
    .expect("filter styles");
    assert_eq!(hidden_str(&session), "vhvh");
    assert_eq!(session.history_steps().last().unwrap().name, b"Filtering");
    assert_eq!(session.history_size(), steps + 1);
    assert!(is_filtered(session.document()));
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::COMMENTS,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("filter comments");
    assert_eq!(hidden_str(&session), "vhvv");
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::COMMENTS,
            styles: Vec::new(),
            invert: true,
            add_to_filter: false,
        },
        None,
        false,
    )
    .expect("filter comments inverted");
    assert_eq!(hidden_str(&session), "hvhh");
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(hidden_str(&session), "vhvh");
}

// parity: FilterTest.StylesTheDocumentLacksChangeNothing
#[test]
fn styles_the_document_lacks_change_nothing() {
    let mut session = DocumentSession::new(load(FOUR), false);
    let steps = session.history_size();
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::STYLES,
            styles: vec![b"Nowhere".to_vec()],
            invert: false,
            add_to_filter: false,
        },
        None,
        false,
    )
    .expect("no-op filter");
    assert_eq!(session.history_size(), steps);
    assert_eq!(hidden_str(&session), "vvvv");
}

// parity: FilterTest.SelectionFilterAndHideSelectedKeepTheSelection
#[test]
fn selection_filter_and_hide_selected_keep_the_selection() {
    let mut session = DocumentSession::new(load(FOUR), false);
    let (a, b, c, d) = (LineId(1), LineId(2), LineId(3), LineId(4));
    select(&mut session, &[a, c], a);
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::SELECTIONS,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("filter selections");
    assert_eq!(hidden_str(&session), "hvhv");
    assert_eq!(session.selection().selected, BTreeSet::from([a, c]));
    assert_eq!(session.selection().active, Some(b));
    turn_off_filtering(&mut session).expect("turn off filtering");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Removing filtering"
    );
    assert_eq!(hidden_str(&session), "vvvv");
    assert!(!is_filtered(session.document()));
    filter_lines(
        &mut session,
        &FilterSettings {
            filter_by: filter_by::SELECTIONS | filter_by::COMMENTS,
            styles: Vec::new(),
            invert: false,
            add_to_filter: false,
        },
        None,
        true,
    )
    .expect("filter after load");
    assert_eq!(hidden_str(&session), "vhvv");
    select(&mut session, &[d], d);
    hide_selected_lines(&mut session, None).expect("hide d");
    assert_eq!(hidden_str(&session), "vhvh");
    assert_eq!(session.selection().active, Some(c));
    select(&mut session, &[b], b);
    assert!(hide_selected_lines(&mut session, None).is_err());
}

// parity: FilterTest.HiddenBlocksOpenAndCloseFromTheLineBeforeThem
#[test]
fn hidden_blocks_open_and_close_from_the_line_before_them() {
    let mut session = DocumentSession::new(load(FOUR), false);
    let (b, c, d) = (LineId(2), LineId(3), LineId(4));
    select(&mut session, &[b, c], b);
    hide_selected_lines(&mut session, None).expect("hide b,c");
    assert_eq!(hidden_str(&session), "vhhv");
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Hidden
    );
    assert_eq!(
        hidden_block_after(session.document(), 3),
        HiddenBlockKind::None
    );
    toggle_hidden_block(&mut session, 0).expect("open block");
    assert_eq!(hidden_str(&session), "vbbv");
    assert_eq!(
        hidden_block_after(session.document(), 0),
        HiddenBlockKind::Revealed
    );
    assert!(is_filtered(session.document()));
    toggle_hidden_block(&mut session, 0).expect("close block");
    assert_eq!(hidden_str(&session), "vhhv");
    toggle_hidden_block(&mut session, 0).expect("reopen block");
    select(&mut session, &[d], d);
    hide_selected_lines(&mut session, None).expect("hide d");
    assert_eq!(hidden_str(&session), "vbbh");
    assert_eq!(
        hidden_block_after(session.document(), 2),
        HiddenBlockKind::Hidden
    );
}

// parity: Filter.HideSelectedFindsASelectionPastTheFirstWords
#[test]
fn hide_selected_finds_a_selection_past_the_first_words() {
    let header_end = FOUR.find("Dialogue:").unwrap();
    let mut text = FOUR[..header_end].to_string();
    for _ in 0..130 {
        text.push_str("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n");
    }
    let mut session = DocumentSession::new(load(&text), false);
    let last = common::line_at(session.document(), 129).id;
    select(&mut session, &[last], last);
    hide_selected_lines(&mut session, None).expect("hide last");
    let hidden_count = session
        .document()
        .lines()
        .filter(|l| l.visibility == LineVisibility::Hidden)
        .count();
    assert_eq!(hidden_count, 1);
    assert_eq!(
        common::line_at(session.document(), 129).visibility,
        LineVisibility::Hidden
    );
    assert!(hide_selected_lines(&mut session, None).is_err());
}

// parity: FilterTest.TranslationFiltersShowOnlyTheLinesLeftToDo
#[test]
fn translation_filters_show_only_the_lines_left_to_do() {
    let mut document = load(FOUR);
    let (a, c) = (LineId(1), LineId(3));
    common::set_unconfirmed(&mut document, c, true);
    let mut la = (**document.line(a).unwrap()).clone();
    la.translation = b"done".to_vec();
    assert!(document.replace_line(SharedLine::new(la)));
    let mut lc = (**document.line(c).unwrap()).clone();
    lc.translation = b"draft".to_vec();
    assert!(document.replace_line(SharedLine::new(lc)));

    let mut tl = DocumentSession::new(document, false);
    filter_lines(
        &mut tl,
        &FilterSettings {
            filter_by: filter_by::UNCONFIRMED,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("unconfirmed");
    let out: String = tl
        .document()
        .lines()
        .map(|l| {
            if l.visibility == LineVisibility::Hidden {
                'h'
            } else {
                'v'
            }
        })
        .collect();
    assert_eq!(out, "hhvh");
    filter_lines(
        &mut tl,
        &FilterSettings {
            filter_by: filter_by::UNCONFIRMED | filter_by::UNTRANSLATED,
            ..Default::default()
        },
        None,
        false,
    )
    .expect("unconfirmed + untranslated");
    let out: String = tl
        .document()
        .lines()
        .map(|l| {
            if l.visibility == LineVisibility::Hidden {
                'h'
            } else {
                'v'
            }
        })
        .collect();
    assert_eq!(out, "hvvv");
}

fn ids(v: &[u64]) -> BTreeSet<LineId> {
    v.iter().copied().map(LineId).collect()
}

fn make_rules() -> GridSelection {
    GridSelection::new(
        vec![
            LineId(1),
            LineId(2),
            LineId(3),
            LineId(4),
            LineId(5),
            LineId(6),
        ],
        vec![LineId(1), LineId(2), LineId(5), LineId(6)],
    )
}

fn at(rules: &GridSelection, active: u64) -> Selection {
    rules.plain(&Selection::default(), LineId(active))
}

// parity: GridSelectionTest.PlainMovesAndResetsTheRange
#[test]
fn plain_moves_and_resets_the_range() {
    let rules = make_rules();
    let s = at(&rules, 2);
    assert_eq!(s.active, Some(LineId(2)));
    assert_eq!(s.selected, ids(&[2]));
    assert_eq!(s.anchor, Some(LineId(2)));
    assert_eq!(s.extent, None);
}

// parity: GridSelectionTest.ShiftKeyMovesTheActiveLineAndIncludesHiddenLines
#[test]
fn shift_key_moves_the_active_line_and_includes_hidden_lines() {
    let rules = make_rules();
    let mut s = rules.shift_key(&at(&rules, 2), 1);
    assert_eq!(s.active, Some(LineId(5)));
    assert_eq!(s.anchor, Some(LineId(2)));
    assert_eq!(s.selected, ids(&[2, 3, 4, 5]));
    s = rules.shift_key(&s, 1);
    assert_eq!(s.selected, ids(&[2, 3, 4, 5, 6]));
    s = rules.shift_key(&s, -3);
    assert_eq!(s.active, Some(LineId(1)));
    assert_eq!(s.selected, ids(&[1, 2]));
}

// parity: GridSelectionTest.WithoutChangeActiveShiftMovesTheExtent
#[test]
fn without_change_active_shift_moves_the_extent() {
    let mut rules = make_rules();
    rules.set_change_active_on_selection(false);
    let mut s = rules.shift_key(&at(&rules, 2), 1);
    assert_eq!(s.active, Some(LineId(2)));
    assert_eq!(s.extent, Some(LineId(5)));
    assert_eq!(s.selected, ids(&[2, 3, 4, 5]));
    s = rules.shift_key(&s, 1);
    assert_eq!(s.extent, Some(LineId(6)));
    assert_eq!(s.selected, ids(&[2, 3, 4, 5, 6]));
}

// parity: GridSelectionTest.CtrlClickTogglesButNeverLeavesNothing
#[test]
fn ctrl_click_toggles_but_never_leaves_nothing() {
    let mut rules = make_rules();
    let mut s = rules.ctrl_click(&at(&rules, 1), LineId(5));
    assert_eq!(s.selected, ids(&[1, 5]));
    assert_eq!(s.active, Some(LineId(5)));
    s = rules.ctrl_click(&s, LineId(1));
    assert_eq!(s.selected, ids(&[5]));
    assert_eq!(s.active, Some(LineId(1)));
    assert_eq!(rules.ctrl_click(&s, LineId(5)).selected, ids(&[1]));
    assert_eq!(rules.ctrl_click(&at(&rules, 5), LineId(5)), at(&rules, 5));
    rules.set_change_active_on_selection(false);
    assert_eq!(
        rules.ctrl_click(&at(&rules, 1), LineId(5)).active,
        Some(LineId(1))
    );
}

// parity: GridSelectionTest.ShiftClickReplacesAndCtrlShiftAdds
#[test]
fn shift_click_replaces_and_ctrl_shift_adds() {
    let rules = make_rules();
    let mut s = rules.plain(&Selection::default(), LineId(6));
    s = rules.ctrl_click(&s, LineId(1));
    let replaced = rules.shift_click(&s, LineId(2), false);
    assert_eq!(replaced.selected, ids(&[1, 2]));
    assert_eq!(replaced.active, Some(LineId(2)));
    assert_eq!(replaced.anchor, Some(LineId(1)));
    let added = rules.shift_click(&s, LineId(2), true);
    assert_eq!(added.selected, ids(&[1, 2, 6]));
    assert_eq!(
        rules.shift_key(&replaced, 1).selected,
        ids(&[1, 2, 3, 4, 5])
    );
}

// parity: GridSelectionTest.SelectAllIncludesHiddenLines
#[test]
fn select_all_includes_hidden_lines() {
    let rules = make_rules();
    let s = rules.select_all(&at(&rules, 2));
    assert_eq!(s.selected, ids(&[1, 2, 3, 4, 5, 6]));
    assert_eq!(s.active, Some(LineId(2)));
}

// parity: GridSelectionTest.AHiddenOriginStepsToTheNearestShownLine
#[test]
fn a_hidden_origin_steps_to_the_nearest_shown_line() {
    let rules = make_rules();
    assert_eq!(rules.displayed_from(Some(LineId(3)), 1), Some(LineId(5)));
    assert_eq!(rules.displayed_from(Some(LineId(3)), -1), Some(LineId(2)));
    assert_eq!(rules.displayed_from(None, 1), Some(LineId(1)));
}
