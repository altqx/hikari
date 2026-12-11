#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    FrameTimes, InsertWhere, JoinKind, SortKey, can_move_lines, delete_lines, duplicate_lines,
    insert_line, insert_with_frame_times, join_lines, make_continuous, move_lines,
    set_fps_from_video, set_new_fps, sort_lines, swap_lines,
};
use hikari_subtitle::{
    DocumentTime, Extradata, FrameRate, Line, LineId, SharedLine, SubtitleFormat,
};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

const THREE: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 2,0:00:05.00,0:00:06.00,Sign,B,7,0,0,fx,b
Dialogue: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c
";

const UNSORTED: &str = "\
[Events]
Dialogue: 2,0:00:05.00,0:00:06.00,B,y,0,0,0,e2,p
Dialogue: 1,0:00:01.00,0:00:04.00,A,z,0,0,0,e1,q
Dialogue: 2,0:00:03.00,0:00:04.00,C,x,0,0,0,e1,r
Dialogue: 0,0:00:01.00,0:00:02.00,A,w,0,0,0,e3,s
";

const TEXTS: &str = "\
[Events]
Dialogue: 0,0:00:05.00,0:00:06.00,Default,a,0,0,0,,{\\b1}zeta
Comment: 0,0:00:01.00,0:00:02.00,Default,b,0,0,0,,alpha
Dialogue: 0,0:00:04.00,0:00:05.00,Default,c,0,0,0,,{\\i1}beta
Dialogue: 0,0:00:03.00,0:00:04.00,Default,d,0,0,0,,{a note}alpha
Dialogue: 0,0:00:02.00,0:00:03.00,Default,e,0,0,0,,gamma{\\b0}
Dialogue: 0,0:00:00.00,0:00:01.00,Default,f,0,0,0,,alpha
";

fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn ms(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

fn lettered(letters: &str) -> DocumentSession {
    let mut text = String::from("[Events]\n");
    for ch in letters.chars() {
        text.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{ch}\n"
        ));
    }
    DocumentSession::new(load(&text), false)
}

fn letters(session: &DocumentSession) -> String {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn select_rows(session: &mut DocumentSession, ids: &[u64], active: u64) {
    let list: Vec<LineId> = ids.iter().copied().map(LineId).collect();
    select(session, &list, LineId(active));
}

fn order(session: &DocumentSession) -> String {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn actors(session: &DocumentSession) -> String {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.actor).into_owned())
        .collect()
}

// parity: GridCommandsTest.InsertBeforeStartsFourSecondsEarlierAndCopiesTheFields
#[test]
fn insert_before_starts_four_seconds_earlier_and_copies_the_fields() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    let steps = session.history_size();
    insert_line(&mut session, InsertWhere::Before, None, None).expect("insert before");
    assert_eq!(texts(&session), vec!["a", "", "b", "c"]);
    let n = common::line_at(session.document(), 1);
    assert_eq!(ms(n.start.value), 1000);
    assert_eq!(ms(n.end.value), 5000);
    assert_eq!(n.style, b"Sign");
    assert_eq!(n.actor, b"B");
    assert_eq!(n.layer.value, 2);
    assert_eq!(n.effect, b"fx");
    assert_eq!(session.selection().active, Some(n.id));
    assert_eq!(session.selection().selected, BTreeSet::from([n.id]));
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Inserting line"
    );
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
}

// parity: GridCommandsTest.InsertBeforeAnOverlappedLineTakesThePreviousEnd
#[test]
fn insert_before_an_overlapped_line_takes_the_previous_end() {
    let mut overlap = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,x\n\
         Dialogue: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,y\n",
        ),
        false,
    );
    overlap.set_selection(Selection {
        active: Some(LineId(2)),
        selected: BTreeSet::from([LineId(2)]),
        anchor: None,
        extent: None,
    });
    insert_line(&mut overlap, InsertWhere::Before, None, None).expect("insert");
    let n = common::line_at(overlap.document(), 1);
    assert_eq!(ms(n.start.value), 7000);
    assert_eq!(ms(n.end.value), 6500);
}

// parity: GridCommandsTest.InsertBeforeTheFirstLineClampsAtZero
#[test]
fn insert_before_the_first_line_clamps_at_zero() {
    let mut session = DocumentSession::new(load(THREE), false);
    let a = LineId(1);
    select(&mut session, &[a], a);
    insert_line(&mut session, InsertWhere::Before, None, None).expect("insert");
    assert_eq!(ms(common::line_at(session.document(), 0).start.value), 0);
    assert_eq!(ms(common::line_at(session.document(), 0).end.value), 1000);
}

// parity: GridCommandsTest.InsertAfterFillsTheGapOrLastsFourSeconds
#[test]
fn insert_after_fills_the_gap_or_lasts_four_seconds() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, c) = (LineId(1), LineId(3));
    select(&mut session, &[a], a);
    insert_line(&mut session, InsertWhere::After, None, None).expect("insert after a");
    assert_eq!(ms(common::line_at(session.document(), 1).start.value), 2000);
    assert_eq!(ms(common::line_at(session.document(), 1).end.value), 5000);
    select(&mut session, &[c], c);
    insert_line(&mut session, InsertWhere::After, None, None).expect("insert after c");
    assert_eq!(ms(common::line_at(session.document(), 4).start.value), 8000);
    assert_eq!(ms(common::line_at(session.document(), 4).end.value), 12000);
    assert_eq!(
        session.selection().active,
        Some(common::line_at(session.document(), 4).id)
    );
}

// parity: GridCommandsTest.InsertWithVideoTimeStartsThereForFourSeconds
#[test]
fn insert_with_video_time_starts_there_for_four_seconds() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    insert_line(&mut session, InsertWhere::After, Some(3456), None).expect("insert video time");
    let l2 = common::line_at(session.document(), 2);
    assert_eq!(ms(l2.start.value), 3450);
    assert_eq!(ms(l2.end.value), 7450);
    assert!(l2.text.is_empty());
}

// parity: GridCommandsTest.InsertWithFrameTimesCopiesTheSelectedLines
#[test]
fn insert_with_frame_times_copies_the_selected_lines() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, c], c);
    insert_with_frame_times(
        &mut session,
        InsertWhere::After,
        FrameTimes {
            start_ms: 1001,
            end_ms: 1043,
        },
    )
    .expect("insert frame times after");
    assert_eq!(texts(&session), vec!["a", "b", "c", "a", "c"]);
    assert_eq!(ms(common::line_at(session.document(), 3).start.value), 1000);
    assert_eq!(ms(common::line_at(session.document(), 3).end.value), 1040);
    let id3 = common::line_at(session.document(), 3).id;
    let id4 = common::line_at(session.document(), 4).id;
    assert_eq!(session.selection().selected, BTreeSet::from([id3, id4]));
    assert_eq!(session.selection().active, Some(id3));
    assert!(session.undo());
    select(&mut session, &[b], b);
    insert_with_frame_times(
        &mut session,
        InsertWhere::Before,
        FrameTimes {
            start_ms: 2000,
            end_ms: 2040,
        },
    )
    .expect("insert frame times before");
    assert_eq!(texts(&session), vec!["a", "b", "b", "c"]);
    assert_eq!(
        Some(common::line_at(session.document(), 1).id),
        session.selection().active
    );
}

// parity: GridCommandsTest.DuplicateCopiesTheFirstContiguousRun
#[test]
fn duplicate_copies_the_first_contiguous_run() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, b], a);
    duplicate_lines(&mut session, None, false).expect("dup a,b");
    assert_eq!(texts(&session), vec!["a", "b", "a", "b", "c"]);
    let id2 = common::line_at(session.document(), 2).id;
    let id3 = common::line_at(session.document(), 3).id;
    assert_eq!(session.selection().selected, BTreeSet::from([id2, id3]));
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Duplicating lines"
    );
    assert!(session.undo());

    select(&mut session, &[a, c], a);
    duplicate_lines(&mut session, None, false).expect("dup non-contiguous");
    assert_eq!(texts(&session), vec!["a", "a", "b", "c"]);
    assert!(session.undo());

    select(&mut session, &[a, c], a);
    let vis = |id: LineId| id != b;
    duplicate_lines(&mut session, Some(&vis), false).expect("dup across hidden b");
    assert_eq!(texts(&session), vec!["a", "b", "c", "a", "c"]);
    assert!(session.undo());

    select(&mut session, &[b], b);
    duplicate_lines(&mut session, None, true).expect("dup keep selection");
    assert_eq!(session.selection().selected, BTreeSet::from([b]));
}

// parity: GridCommandsTest.DeleteRemovesTheSelectionAndActivatesTheNextLine
#[test]
fn delete_removes_the_selection_and_activates_the_next_line() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, b], b);
    delete_lines(&mut session).expect("delete a,b");
    assert_eq!(texts(&session), vec!["c"]);
    assert_eq!(session.selection().active, Some(c));
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Deleting lines"
    );
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
    assert_eq!(common::line_at(session.document(), 0).id, a);
}

// parity: GridCommandsTest.DeletingEveryLineLeavesTheDefaultLine
#[test]
fn deleting_every_line_leaves_the_default_line() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, b, c], a);
    delete_lines(&mut session).expect("delete all");
    assert_eq!(common::line_count(session.document()), 1);
    let l0 = common::line_at(session.document(), 0);
    assert!(l0.text.is_empty());
    assert_eq!(l0.style, b"Default");
    assert_eq!(ms(l0.end.value), 5000);
    assert_eq!(session.selection().active, Some(l0.id));
}

// parity: GridCommandsTest.CommandsAreRefusedOnAReadOnlyTarget
#[test]
fn commands_are_refused_on_a_read_only_target() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    session.set_read_only(true);
    assert_eq!(
        insert_line(&mut session, InsertWhere::Before, None, None).unwrap_err(),
        CommandRefusal::ReadOnly
    );
    assert_eq!(
        delete_lines(&mut session).unwrap_err(),
        CommandRefusal::ReadOnly
    );
    assert_eq!(texts(&session).len(), 3);
}

// parity: GridCommandsTest.JoinKeepsTheFirstLineAndOnlyDeletesSelectedOnes
#[test]
fn join_keeps_the_first_line_and_only_deletes_selected_ones() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, c], a);
    join_lines(&mut session, JoinKind::Join, None).expect("join a,c");
    assert_eq!(texts(&session), vec!["a\\Nc", "b"]);
    let l0 = common::line_at(session.document(), 0);
    assert_eq!(l0.id, a);
    assert_eq!(ms(l0.start.value), 1000);
    assert_eq!(ms(l0.end.value), 8000);
    assert_eq!(common::line_at(session.document(), 1).id, b);
    assert_eq!(session.selection().active, Some(a));
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Joining lines"
    );
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
}

// parity: GridCommandsTest.JoinSkipsEmptyTextsAfterTheFirst
#[test]
fn join_skips_empty_texts_after_the_first() {
    let mut s = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,x\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,y\n",
        ),
        false,
    );
    select(
        &mut s,
        &[LineId(1), LineId(2), LineId(3), LineId(4)],
        LineId(1),
    );
    join_lines(&mut s, JoinKind::Join, None).expect("join");
    assert_eq!(common::line_count(s.document()), 1);
    assert_eq!(common::line_at(s.document(), 0).text, b"x\\Ny");
}

// parity: GridCommandsTest.JoinKeepFirstAndKeepLast
#[test]
fn join_keep_first_and_keep_last() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b) = (LineId(1), LineId(2));
    select(&mut session, &[a, b], a);
    join_lines(&mut session, JoinKind::KeepFirst, None).expect("keep first");
    assert_eq!(texts(&session), vec!["a", "c"]);
    assert_eq!(ms(common::line_at(session.document(), 0).start.value), 1000);
    assert_eq!(ms(common::line_at(session.document(), 0).end.value), 6000);
    assert!(session.undo());
    select(&mut session, &[a, b], a);
    join_lines(&mut session, JoinKind::KeepLast, None).expect("keep last");
    assert_eq!(texts(&session), vec!["b", "c"]);
    assert_eq!(common::line_at(session.document(), 0).id, a);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Joining lines and keeping the last"
    );
}

// parity: GridCommandsTest.JoinAsKaraokeMakesASyllablePerLineAndPerGap
#[test]
fn join_as_karaoke_makes_a_syllable_per_line_and_per_gap() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, b, c], b);
    let steps = session.history_size();
    join_lines(&mut session, JoinKind::AsKaraoke, None).expect("join karaoke");
    assert_eq!(
        texts(&session),
        vec!["{\\k100}a{\\k300}{\\k100}b{\\k50}{\\k150}c"]
    );
    let l0 = common::line_at(session.document(), 0);
    assert_eq!(l0.id, a);
    assert_eq!(ms(l0.start.value), 1000);
    assert_eq!(ms(l0.end.value), 8000);
    assert_eq!(session.selection().active, Some(a));
    assert_eq!(session.selection().selected, BTreeSet::from([a]));
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Joining lines as karaoke"
    );
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
    select(&mut session, &[a], a);
    assert!(join_lines(&mut session, JoinKind::AsKaraoke, None).is_err());
}

// parity: GridCommandsTest.JoinAsKaraokeChainsOverlapsAndKeepsKaraokeTags
#[test]
fn join_as_karaoke_chains_overlaps_and_keeps_karaoke_tags() {
    let mut s = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,{\\k50}x{\\kf150}y\n\
         Dialogue: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,z\n\
         Dialogue: 0,0:00:04.00,0:00:04.50,Default,,0,0,0,,w\n",
        ),
        false,
    );
    select(&mut s, &[LineId(1), LineId(2), LineId(3)], LineId(1));
    join_lines(&mut s, JoinKind::AsKaraoke, None).expect("join karaoke overlap");
    assert_eq!(common::line_count(s.document()), 1);
    let joined = common::line_at(s.document(), 0);
    assert_eq!(
        joined.text,
        b"{\\k100}{\\k200}{\\k50}x{\\kf150}y{\\k150}z{\\k50}w"
    );
    assert_eq!(ms(joined.start.value), 4000);
    assert_eq!(ms(joined.end.value), 8000);
    assert!(joined.translation.is_empty());
}

// parity: GridCommandsTest.MergeWithThePreviousOrNextShownLine
#[test]
fn merge_with_the_previous_or_next_shown_line() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[b], b);
    join_lines(&mut session, JoinKind::WithNext, None).expect("with next");
    assert_eq!(texts(&session), vec!["a", "b\\Nc"]);
    assert!(session.undo());
    select(&mut session, &[c], c);
    let vis = |id: LineId| id != b;
    join_lines(&mut session, JoinKind::WithPrevious, Some(&vis)).expect("with prev shown");
    assert_eq!(texts(&session), vec!["a\\Nc", "b"]);
    select(&mut session, &[a], a);
    assert!(join_lines(&mut session, JoinKind::WithPrevious, None).is_err());
}

// parity: GridCommandsTest.JoinNeedsTwoToTwentyLines
#[test]
fn join_needs_two_to_twenty_lines() {
    let mut session = DocumentSession::new(load(THREE), false);
    let a = LineId(1);
    select(&mut session, &[a], a);
    assert!(join_lines(&mut session, JoinKind::Join, None).is_err());
}

// parity: GridCommandsTest.SwapTradesPlacesAndKeepsTheActiveRow
#[test]
fn swap_trades_places_and_keeps_the_active_row() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a, c], a);
    swap_lines(&mut session).expect("swap");
    assert_eq!(texts(&session), vec!["c", "b", "a"]);
    assert_eq!(common::line_at(session.document(), 0).id, c);
    assert_eq!(common::line_at(session.document(), 2).id, a);
    assert_eq!(session.selection().active, Some(c));
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Swapping lines"
    );
    select(&mut session, &[b], b);
    assert!(swap_lines(&mut session).is_err());
}

// parity: GridCommandsTest.MoveUpAndDownTakeOneLineOneRowInOneStep
#[test]
fn move_up_and_down_take_one_line_one_row_in_one_step() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    let steps = session.history_size();
    assert!(can_move_lines(&session, true, None));
    move_lines(&mut session, true, None).expect("move up");
    assert_eq!(texts(&session), vec!["b", "a", "c"]);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Moving lines"
    );
    assert_eq!(session.selection().active, Some(b));
    assert_eq!(session.selection().selected, BTreeSet::from([b]));
    move_lines(&mut session, false, None).expect("move down 1");
    move_lines(&mut session, false, None).expect("move down 2");
    assert_eq!(texts(&session), vec!["a", "c", "b"]);
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
}

// parity: GridCommandsTest.MovingPastTheEdgeChangesNothing
#[test]
fn moving_past_the_edge_changes_nothing() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[a], a);
    let steps = session.history_size();
    assert!(!can_move_lines(&session, true, None));
    assert!(move_lines(&mut session, true, None).is_err());
    select(&mut session, &[c], c);
    assert!(!can_move_lines(&session, false, None));
    assert!(move_lines(&mut session, false, None).is_err());
    select(&mut session, &[a, b, c], b);
    assert!(move_lines(&mut session, true, None).is_err());
    assert!(move_lines(&mut session, false, None).is_err());
    session.set_selection(Selection::default());
    assert!(!can_move_lines(&session, true, None));
    assert_eq!(session.history_size(), steps);
}

// parity: GridCommandsTest.EachRunOfSelectedLinesMovesPastItsNeighbour
#[test]
fn each_run_of_selected_lines_moves_past_its_neighbour() {
    let mut s = lettered("abcdefg");
    select_rows(&mut s, &[2, 3, 5, 7], 5);
    let steps = s.history_size();
    move_lines(&mut s, true, None).expect("move up");
    assert_eq!(letters(&s), "bcaedgf");
    assert_eq!(s.history_size(), steps + 1);
    assert_eq!(s.selection().active, Some(LineId(5)));
    assert_eq!(s.selection().selected.len(), 4);
    move_lines(&mut s, false, None).expect("move down");
    assert_eq!(letters(&s), "abcdefg");
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(letters(&s), "abcdefg");
}

// parity: GridCommandsTest.ARunAtTheEdgeStaysWhileTheOthersMove
#[test]
fn a_run_at_the_edge_stays_while_the_others_move() {
    let mut s = lettered("abcde");
    select_rows(&mut s, &[1, 3], 1);
    move_lines(&mut s, true, None).expect("move up");
    assert_eq!(letters(&s), "acbde");
    select_rows(&mut s, &[2, 5], 5);
    move_lines(&mut s, false, None).expect("move down");
    assert_eq!(letters(&s), "acdbe");
}

// parity: GridCommandsTest.MovesGoOverTheShownRows
#[test]
fn moves_go_over_the_shown_rows() {
    let mut s = lettered("abcd");
    select_rows(&mut s, &[4], 4);
    let shown = |id: LineId| id != LineId(3);
    move_lines(&mut s, true, Some(&shown)).expect("move over hidden");
    assert_eq!(letters(&s), "adcb");
    select_rows(&mut s, &[3], 3);
    assert!(!can_move_lines(&s, true, Some(&shown)));
}

// parity: GridCommandsTest.ContinuousTimesFollowTheNeighbours
#[test]
fn continuous_times_follow_the_neighbours() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[b, c], b);
    make_continuous(&mut session, true, None).expect("continuous start");
    assert_eq!(ms(common::line_at(session.document(), 1).start.value), 2000);
    assert_eq!(ms(common::line_at(session.document(), 2).start.value), 6000);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Setting line times as continuous"
    );
    assert!(session.undo());
    select(&mut session, &[a, c], a);
    make_continuous(&mut session, false, None).expect("continuous end");
    assert_eq!(ms(common::line_at(session.document(), 0).end.value), 5000);
    assert_eq!(ms(common::line_at(session.document(), 2).end.value), 8000);
}

// parity: SortLines.EveryKeyFollowsTheLegacyComparators
#[test]
fn every_key_follows_the_legacy_comparators() {
    let cases = [
        (SortKey::Start, "sqrp"),
        (SortKey::End, "sqrp"),
        (SortKey::Style, "qspr"),
        (SortKey::Actor, "srpq"),
        (SortKey::Layer, "sqrp"),
        (SortKey::Effect, "qrps"),
    ];
    for (key, expected) in cases {
        let mut session = DocumentSession::new(load(UNSORTED), false);
        sort_lines(&mut session, key, false, None).expect("sort");
        assert_eq!(order(&session), expected, "key={key:?}");
    }
}

// parity: SortLines.OneStepThatKeepsIdentitiesAndUndoes
#[test]
fn one_step_that_keeps_identities_and_undoes() {
    let mut session = DocumentSession::new(load(UNSORTED), false);
    let p = common::line_at(session.document(), 0).id;
    let steps = session.history_size();
    sort_lines(&mut session, SortKey::Start, false, None).expect("sort");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Sorting subtitles"
    );
    assert_eq!(common::line_at(session.document(), 3).id, p);
    assert!(session.undo());
    assert_eq!(order(&session), "pqrs");
    assert!(session.redo());
    let again = session.history_size();
    sort_lines(&mut session, SortKey::Start, false, None).expect("sort already sorted");
    assert_eq!(session.history_size(), again);
}

// parity: SortLines.SelectedLinesSortAmongTheirOwnRowsAndTheSelectionKeepsItsRows
#[test]
fn selected_lines_sort_among_their_own_rows_and_the_selection_keeps_its_rows() {
    let mut session = DocumentSession::new(load(UNSORTED), false);
    let l0 = common::line_at(session.document(), 0).id;
    let l3 = common::line_at(session.document(), 3).id;
    select(&mut session, &[l0, l3], l0);
    sort_lines(&mut session, SortKey::Start, true, None).expect("sort selected");
    assert_eq!(order(&session), "sqrp");
    let a0 = common::line_at(session.document(), 0).id;
    let a3 = common::line_at(session.document(), 3).id;
    assert_eq!(session.selection().active, Some(a0));
    assert_eq!(session.selection().selected, BTreeSet::from([a0, a3]));
    session.set_selection(Selection::default());
    assert!(sort_lines(&mut session, SortKey::Start, true, None).is_err());
}

// parity: SortLines.TextKeysUseTheGivenCollation
#[test]
fn text_keys_use_the_given_collation() {
    let mut session = DocumentSession::new(load(UNSORTED), false);
    let rev = |a: &[u8], b: &[u8]| b.cmp(a);
    sort_lines(&mut session, SortKey::Style, false, Some(&rev)).expect("sort collation");
    assert_eq!(order(&session), "rpqs");
}

// parity: SortLines.TextSortsTheWholeTextTagsIncludedAndKeepsEqualTextsInOrder
#[test]
fn text_sorts_the_whole_text_tags_included_and_keeps_equal_texts_in_order() {
    let mut session = DocumentSession::new(load(TEXTS), false);
    let steps = session.history_size();
    sort_lines(&mut session, SortKey::Text, false, None).expect("sort text");
    assert_eq!(actors(&session), "bfeacd");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Sorting subtitles"
    );
    assert!(common::line_at(session.document(), 0).comment);
    assert!(session.undo());
    assert_eq!(actors(&session), "abcdef");
}

// parity: SortLines.TextWithoutTagsIgnoresEveryBlockAndKeepsEqualTextsInOrder
#[test]
fn text_without_tags_ignores_every_block_and_keeps_equal_texts_in_order() {
    let mut session = DocumentSession::new(load(TEXTS), false);
    let steps = session.history_size();
    sort_lines(&mut session, SortKey::TextWithoutTags, false, None).expect("sort text no tags");
    assert_eq!(actors(&session), "bdfcea");
    assert_eq!(
        order(&session),
        "alpha{a note}alphaalpha{\\i1}betagamma{\\b0}{\\b1}zeta"
    );
    assert_eq!(session.history_size(), steps + 1);
    assert!(common::line_at(session.document(), 0).comment);
    assert!(session.undo());
    assert_eq!(actors(&session), "abcdef");
}

// parity: SortLines.TextKeysSortTheSelectedLinesAmongTheirOwnRows
#[test]
fn text_keys_sort_the_selected_lines_among_their_own_rows() {
    let mut session = DocumentSession::new(load(TEXTS), false);
    let l0 = common::line_at(session.document(), 0).id;
    let l2 = common::line_at(session.document(), 2).id;
    let l3 = common::line_at(session.document(), 3).id;
    select(&mut session, &[l0, l2, l3], l0);
    sort_lines(&mut session, SortKey::TextWithoutTags, true, None).expect("sort sel no tags");
    assert_eq!(actors(&session), "dbcaef");
    sort_lines(&mut session, SortKey::Text, true, None).expect("sort sel text");
    assert_eq!(actors(&session), "abcdef");
}

// parity: SortLines.AnUnclosedBraceIsText
#[test]
fn an_unclosed_brace_is_text() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,a,0,0,0,,{open b\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,b,0,0,0,,{x}c\n",
        ),
        false,
    );
    sort_lines(&mut session, SortKey::TextWithoutTags, false, None).expect("sort unclosed");
    assert_eq!(actors(&session), "ba");
}

// parity: GridCommandsTest.FpsFromVideoScalesFromTheFirstSelectedLine
#[test]
fn fps_from_video_scales_from_the_first_selected_line() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b) = (LineId(1), LineId(2));
    select(&mut session, &[a, b], a);
    let steps = session.history_size();
    set_fps_from_video(&mut session, 9000, None).expect("fps from video");
    assert_eq!(ms(common::line_at(session.document(), 0).start.value), 1000);
    assert_eq!(ms(common::line_at(session.document(), 0).end.value), 3000);
    assert_eq!(ms(common::line_at(session.document(), 1).start.value), 9000);
    assert_eq!(ms(common::line_at(session.document(), 1).end.value), 11000);
    assert_eq!(
        ms(common::line_at(session.document(), 2).start.value),
        12000
    );
    assert_eq!(ms(common::line_at(session.document(), 2).end.value), 15000);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Setting FPS from video"
    );
    assert!(session.undo());
    assert_eq!(ms(common::line_at(session.document(), 1).start.value), 5000);
    select(&mut session, &[a], a);
    assert!(set_fps_from_video(&mut session, 9000, None).is_err());
    select(&mut session, &[a, b], a);
    let vis = |id: LineId| id != b;
    assert!(set_fps_from_video(&mut session, 9000, Some(&vis)).is_err());

    let mut same = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n\
         Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,y\n",
        ),
        false,
    );
    select(&mut same, &[LineId(1), LineId(2)], LineId(1));
    assert!(set_fps_from_video(&mut same, 9000, None).is_err());
}

// parity: GridCommandsTest.NewFpsScalesEveryTime
#[test]
fn new_fps_scales_every_time() {
    let mut session = DocumentSession::new(load(THREE), false);
    set_new_fps(&mut session, 25.0, 23.976).expect("new fps");
    assert_eq!(ms(common::line_at(session.document(), 0).start.value), 1042);
    assert_eq!(ms(common::line_at(session.document(), 2).end.value), 8341);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Setting custom FPS"
    );
    assert!(set_new_fps(&mut session, 0.0, 25.0).is_err());
}

// parity: NewFps.MicroDvdFramesFollowTheDocumentsOwnRate
#[test]
fn micro_dvd_frames_follow_the_documents_own_rate() {
    let mut document = load("[Events]\n");
    document.set_format(SubtitleFormat::MicroDvd);
    let mut line = Line {
        text: b"first".to_vec(),
        start_frame: Some(24),
        end_frame: Some(48),
        ..Line::default()
    };
    line.start.value = DocumentTime::from_microseconds(960_000);
    line.end.value = DocumentTime::from_microseconds(1_920_000);
    document.append_line(&SharedLine::new(line));
    assert_eq!(document.parts().format, SubtitleFormat::MicroDvd);

    let mut unknown = DocumentSession::new(document.clone(), false);
    assert_eq!(
        set_new_fps(&mut unknown, 25.0, 50.0).unwrap_err(),
        CommandRefusal::Invalid
    );
    document.set_frame_rate(Some(FrameRate {
        numerator: 25,
        denominator: 1,
        provenance: hikari_subtitle::Provenance::default(),
    }));
    let mut session = DocumentSession::new(document, false);
    set_new_fps(&mut session, 25.0, 50.0).expect("microdvd new fps");
    let l = common::line_at(session.document(), 0);
    assert_eq!(l.start.value.microseconds(), 480_000);
    assert_eq!(l.start_frame, Some(12));
    assert_eq!(l.end_frame, Some(24));
}

// parity: GridCommandsExtradata.DuplicatesKeepItAndInsertedLinesStartWithout
#[test]
fn duplicates_keep_it_and_inserted_lines_start_without() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0}a\n\
         \n[Aegisub Extradata]\nData: 0,k,ev\n",
        ),
        false,
    );
    let a = common::line_at(session.document(), 0).id;
    let extra = vec![Extradata {
        key: b"k".to_vec(),
        value: b"v".to_vec(),
    }];
    select(&mut session, &[a], a);
    duplicate_lines(&mut session, None, false).expect("dup");
    assert_eq!(common::line_count(session.document()), 2);
    assert_eq!(common::line_at(session.document(), 1).extra, extra);
    select(&mut session, &[a], a);
    insert_line(&mut session, InsertWhere::After, None, None).expect("insert after");
    assert_eq!(common::line_count(session.document()), 3);
    assert_eq!(common::line_at(session.document(), 0).extra, extra);
    assert!(common::line_at(session.document(), 1).extra.is_empty());
    assert!(
        common::line_at(session.document(), 1)
            .extradata_ids
            .is_empty()
    );
}
