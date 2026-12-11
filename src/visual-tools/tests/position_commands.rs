use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::position_commands::{
    Axis, CycleTag, Edge, Geometry, Keep, RelativeTo, ShiftParts, Size, align, change_alignment,
    change_alignment_text, cycle, cycle_text, default_cycle_values, distribute,
    margins_to_position_line, phantom_text, position_to_margins_line, shifted_text,
};
use hikari_visual_tools::script_resolution::{
    Resolution, lacks_script_resolution, written_script_resolution,
};
use hikari_visual_tools::style::StyleValues;

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
}

fn default_style(_: &Line) -> StyleValues {
    StyleValues {
        alignment: b"2".to_vec(),
        angle: b"0".to_vec(),
        margin_left: b"10".to_vec(),
        margin_right: b"10".to_vec(),
        margin_vertical: b"10".to_vec(),
        ..StyleValues::default()
    }
}

fn fixed_size(_: &Line) -> Option<Size> {
    Some(Size {
        width: 100.0,
        height: 40.0,
    })
}

fn geometry() -> Geometry<'static> {
    Geometry {
        width: 1920,
        height: 1080,
        style: &default_style,
        size: &fixed_size,
    }
}

fn make_line(text: &str) -> Line {
    Line {
        text: text.as_bytes().to_vec(),
        ..Line::default()
    }
}

fn as_str(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

// parity: PositionCommands.ChangeAlignmentKeepsTheLineInPlace
#[test]
fn change_alignment_keeps_the_line_in_place() {
    let g = geometry();
    assert_eq!(
        as_str(&change_alignment_text(
            &make_line("{\\pos(500,500)}a"),
            7,
            &g
        )),
        "{\\pos(450,460)\\an7}a"
    );
    assert_eq!(
        as_str(&change_alignment_text(
            &make_line("{\\an7\\pos(450,460)}a"),
            2,
            &g
        )),
        "{\\an2\\pos(500,500)}a"
    );
    assert_eq!(
        as_str(&change_alignment_text(
            &make_line("{\\move(100,100,200,200,0,500)}a"),
            5,
            &g
        )),
        "{\\move(100,80,200,180,0,500)\\an5}a"
    );
    assert_eq!(
        as_str(&change_alignment_text(
            &make_line("{\\pos(500,500)}a"),
            2,
            &g
        )),
        "{\\pos(500,500)}a"
    );
}

// parity: PositionCommands.ChangeAlignmentPinsTheOriginOfARotatedLine
#[test]
fn change_alignment_pins_the_origin_of_a_rotated_line() {
    let g = geometry();
    assert_eq!(
        as_str(&change_alignment_text(
            &make_line("{\\pos(500,500)\\frz30}a"),
            8,
            &g
        )),
        "{\\pos(500,460)\\frz30\\org(500,500)\\an8}a"
    );
    assert_eq!(
        as_str(&change_alignment_text(
            &make_line("{\\pos(500,500)\\frz30\\org(1,2)}a"),
            8,
            &g
        )),
        "{\\pos(500,460)\\frz30\\org(1,2)\\an8}a"
    );
}

// parity: PositionCommands.ChangeAlignmentPutsInAPositionWhenThereIsNone
#[test]
fn change_alignment_puts_in_a_position_when_there_is_none() {
    let g = geometry();
    let text = as_str(&change_alignment_text(&make_line("a"), 8, &g));
    assert!(text.starts_with("{\\pos("), "{text}");
    assert!(text.ends_with("\\an8}a"), "{text}");
}

// parity: PositionCommands.ShiftMovesPositionOriginAndClips
#[test]
fn shift_moves_position_origin_and_clips() {
    let g = geometry();
    let parts = ShiftParts::default();
    assert_eq!(
        as_str(&shifted_text(
            &make_line("{\\pos(10,20)\\org(1,1)\\clip(0,0,100,100)}a"),
            5.0,
            -5.0,
            &g,
            parts
        )),
        "{\\pos(15,15)\\org(6,-4)\\clip(5,-5,105,95)}a"
    );
    assert_eq!(
        as_str(&shifted_text(
            &make_line("{\\pos(0,0)\\iclip(m 0 0 l 10 0 10 10)}a"),
            5.0,
            5.0,
            &g,
            parts
        )),
        "{\\pos(5,5)\\iclip(m 5 5 l 15 5 15 15)}a"
    );
    assert_eq!(
        as_str(&shifted_text(
            &make_line("{\\pos(0,0)\\clip(2,m 0 0 l 4 4)}a"),
            1.5,
            1.0,
            &g,
            parts
        )),
        "{\\pos(1.5,1)\\clip(2,m 3 2 l 7 6)}a"
    );
    assert_eq!(
        as_str(&shifted_text(
            &make_line("{\\move(0,0,10,10)}a"),
            1.0,
            2.0,
            &g,
            parts
        )),
        "{\\move(1,2,11,12)}a"
    );
}

// parity: PositionCommands.PositionToMarginsMatchesPetzku
#[test]
fn position_to_margins_matches_petzku() {
    let g = geometry();
    let mut centre = make_line("{\\pos(960,1070)}a");
    assert!(position_to_margins_line(&mut centre, &g));
    assert_eq!(as_str(&centre.text), "a");
    assert_eq!(centre.margin_left.value, 0);
    assert_eq!(centre.margin_right.value, 0);
    assert_eq!(centre.margin_vertical.value, 10);

    let mut left = make_line("{\\an1\\pos(100,1000)}a");
    assert!(position_to_margins_line(&mut left, &g));
    assert_eq!(as_str(&left.text), "{\\an1}a");
    assert_eq!(left.margin_left.value, 100);
    assert_eq!(left.margin_right.value, -80);
    assert_eq!(left.margin_vertical.value, 80);

    let mut top = make_line("{\\an9\\pos(1900,30.4)}a");
    assert!(position_to_margins_line(&mut top, &g));
    assert_eq!(top.margin_left.value, -1);
    assert_eq!(top.margin_right.value, 19);
    assert_eq!(top.margin_vertical.value, 30);

    let mut moving = make_line("{\\move(1,2,3,4)}a");
    assert!(!position_to_margins_line(&mut moving, &g));
    let mut none = make_line("a");
    assert!(!position_to_margins_line(&mut none, &g));
}

// parity: PositionCommands.MarginsToPositionMatchesPetzku
#[test]
fn margins_to_position_matches_petzku() {
    let g = geometry();
    let mut plain = make_line("a");
    assert!(margins_to_position_line(&mut plain, &g));
    assert_eq!(as_str(&plain.text), "{\\pos(960,1070)}a");

    let mut tagged = make_line("{\\an7\\i1}a");
    tagged.margin_left.value = 30;
    assert!(margins_to_position_line(&mut tagged, &g));
    assert_eq!(as_str(&tagged.text), "{\\pos(30,10)\\an7\\i1}a");

    let mut placed = make_line("{\\pos(1,1)}a");
    assert!(!margins_to_position_line(&mut placed, &g));
}

// parity: PositionCommands.PhantomUsesTheMarkersOnEachRow
#[test]
fn phantom_uses_the_markers_on_each_row() {
    assert_eq!(
        phantom_text("a{}b{}c", Keep::Start, None),
        "{\\alpha&HFF&}b{\\alpha}ab{\\alpha&HFF&}c"
    );
    assert_eq!(
        phantom_text("a{}b{}c", Keep::End, None),
        "{\\alpha&HFF&}a{\\alpha}bc{\\alpha&HFF&}b"
    );
    assert_eq!(
        phantom_text("{\\an5}a{}b{}c\\Nd{}e{}f", Keep::Start, None),
        "{\\an5}{\\alpha&HFF&}b{\\alpha}ab{\\alpha&HFF&}c\\N{\\alpha&HFF&}e{\\alpha}de{\\alpha&HFF&}f"
    );
}

// parity: PositionCommands.PhantomUsesTheSelection
#[test]
fn phantom_uses_the_selection() {
    assert_eq!(
        phantom_text("abc", Keep::Start, Some((1, 2))),
        "{\\alpha&HFF&}b{\\alpha}ab{\\alpha&HFF&}c"
    );
    assert_eq!(
        phantom_text("abc\\Nxyz", Keep::End, Some((6, 7))),
        "abc\\N{\\alpha&HFF&}x{\\alpha}yz{\\alpha&HFF&}y"
    );
}

// parity: PositionCommands.CycleStepsThroughTheList
#[test]
fn cycle_steps_through_the_list() {
    let blur = default_cycle_values(CycleTag::Blur);
    assert_eq!(
        as_str(&cycle_text(b"{\\blur1}a", CycleTag::Blur, &blur, false)),
        "{\\blur1.2}a"
    );
    assert_eq!(
        as_str(&cycle_text(b"{\\blur1}a", CycleTag::Blur, &blur, true)),
        "{\\blur0.8}a"
    );
    assert_eq!(
        as_str(&cycle_text(b"{\\blur0.5}a", CycleTag::Blur, &blur, false)),
        "{\\blur0.6}a"
    );
    assert_eq!(
        as_str(&cycle_text(b"{\\blur0.6}a", CycleTag::Blur, &blur, true)),
        "{\\blur0.5}a"
    );
    assert_eq!(
        as_str(&cycle_text(b"{\\blur1.1}a", CycleTag::Blur, &blur, false)),
        "{\\blur1.2}a"
    );
    assert_eq!(
        as_str(&cycle_text(b"{\\blur1.1}a", CycleTag::Blur, &blur, true)),
        "{\\blur1}a"
    );
    assert_eq!(
        as_str(&cycle_text(b"a", CycleTag::Blur, &blur, false)),
        "{\\blur0.6}a"
    );
    assert_eq!(
        as_str(&cycle_text(
            b"{\\t(\\blur5)}a",
            CycleTag::Blur,
            &blur,
            false
        )),
        "{\\t(\\blur5)\\blur0.6}a"
    );
    assert_eq!(
        as_str(&cycle_text(
            b"{\\be1\\bord2}a",
            CycleTag::Bord,
            &default_cycle_values(CycleTag::Bord),
            false
        )),
        "{\\be1\\bord2.5}a"
    );
}

// parity: PositionCommands.CycleWritesAlphaAsHex
#[test]
fn cycle_writes_alpha_as_hex() {
    let alpha = default_cycle_values(CycleTag::Alpha);
    assert_eq!(
        as_str(&cycle_text(
            b"{\\alpha&HFF&}a",
            CycleTag::Alpha,
            &alpha,
            false
        )),
        "{\\alpha&H00&}a"
    );
    assert_eq!(
        as_str(&cycle_text(
            b"{\\alpha&HFF&}a",
            CycleTag::Alpha,
            &alpha,
            true
        )),
        "{\\alpha&HE0&}a"
    );
    assert_eq!(
        as_str(&cycle_text(
            b"{\\alpha&H20&}a",
            CycleTag::Alpha,
            &alpha,
            false
        )),
        "{\\alpha&H30&}a"
    );
}

const PLACED: &str = concat!(
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,100)}a\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(300,200)}b\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(240,300)}c\n",
);

fn row_id(session: &DocumentSession, i: usize) -> LineId {
    session.document().lines().nth(i).unwrap().id
}

fn row_text(session: &DocumentSession, i: usize) -> String {
    as_str(&session.document().lines().nth(i).unwrap().text)
}

fn select_rows(session: &mut DocumentSession, rows: &[usize], active: usize) {
    let ids: BTreeSet<LineId> = rows.iter().map(|&r| row_id(session, r)).collect();
    let act = row_id(session, active);
    session.set_selection(Selection {
        active: Some(act),
        selected: ids,
        anchor: Some(act),
        extent: None,
    });
}

// parity: Session.AlignToTheActiveLineIsOneUndoStep
#[test]
fn align_to_the_active_line_is_one_undo_step() {
    let mut session = load_session(PLACED);
    select_rows(&mut session, &[0, 1, 2], 0);
    align(
        &mut session,
        Edge::Left,
        RelativeTo::ActiveLine,
        &geometry(),
        None,
    )
    .unwrap();
    assert_eq!(row_text(&session, 0), "{\\pos(100,100)}a");
    assert_eq!(row_text(&session, 1), "{\\pos(100,200)}b");
    assert_eq!(row_text(&session, 2), "{\\pos(100,300)}c");
    assert!(session.undo());
    assert_eq!(row_text(&session, 1), "{\\pos(300,200)}b");
    assert_eq!(row_text(&session, 2), "{\\pos(240,300)}c");
    assert!(!session.can_undo());
}

// parity: Session.AlignToTheVideoFrame
#[test]
fn align_to_the_video_frame() {
    let mut session = load_session(PLACED);
    select_rows(&mut session, &[1], 1);
    align(
        &mut session,
        Edge::Top,
        RelativeTo::VideoFrame,
        &geometry(),
        None,
    )
    .unwrap();
    assert_eq!(row_text(&session, 1), "{\\pos(300,40)}b");
}

// parity: Session.DistributeSpacesTheMiddleLines
#[test]
fn distribute_spaces_the_middle_lines() {
    let mut session = load_session(PLACED);
    select_rows(&mut session, &[0, 1, 2], 0);
    distribute(&mut session, Axis::Horizontal, &geometry(), None).unwrap();
    assert_eq!(row_text(&session, 0), "{\\pos(100,100)}a");
    assert_eq!(row_text(&session, 1), "{\\pos(300,200)}b");
    assert_eq!(row_text(&session, 2), "{\\pos(200,300)}c");
    select_rows(&mut session, &[0, 1], 0);
    assert_eq!(
        distribute(&mut session, Axis::Vertical, &geometry(), None).unwrap_err(),
        CommandRefusal::Invalid
    );
}

// parity: Session.CycleSkipsHiddenLines
#[test]
fn cycle_skips_hidden_lines() {
    let mut session = load_session(PLACED);
    select_rows(&mut session, &[0, 1], 0);
    let hidden = row_id(&session, 1);
    let filter = |id: LineId| id != hidden;
    cycle(
        &mut session,
        CycleTag::Bord,
        &default_cycle_values(CycleTag::Bord),
        false,
        Some(&filter),
    )
    .unwrap();
    assert_eq!(row_text(&session, 0), "{\\pos(100,100)\\bord0}a");
    assert_eq!(row_text(&session, 1), "{\\pos(300,200)}b");
}

// parity: PositionCommands.APositionWrittenIntoAFileWithoutPlayResWritesThePlayersSizeInTheSameStep
#[test]
fn a_position_written_into_a_file_without_play_res_writes_the_players_size_in_the_same_step() {
    let mut session = load_session(concat!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,100)}a\n"
    ));
    let id = row_id(&session, 0);
    session.set_selection(Selection {
        active: Some(id),
        selected: BTreeSet::from([id]),
        anchor: Some(id),
        extent: None,
    });
    let steps = session.history_size();
    change_alignment(&mut session, 7, &geometry(), None).unwrap();
    assert_eq!(
        written_script_resolution(session.document()),
        Resolution::new(384, 288)
    );
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert!(lacks_script_resolution(written_script_resolution(
        session.document()
    )));
}
