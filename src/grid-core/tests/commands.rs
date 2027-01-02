#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use common::{load, select, texts};
use hikari_document::{CommandRefusal, DocumentSession, Selection};
use hikari_grid_core::{
    InsertWhere, JoinKind, can_move_lines, delete_lines, duplicate_lines, insert_line, join_lines,
    move_lines, set_style,
};
use hikari_subtitle::{DocumentTime, LineId};

const THREE: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 2,0:00:05.00,0:00:06.00,Sign,B,7,0,0,fx,b
Dialogue: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c
";

fn ms(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

#[test]
fn insert_before_starts_four_seconds_earlier_and_copies_the_fields() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    let steps = session.history_size();
    insert_line(&mut session, InsertWhere::Before, None).expect("insert before");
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
    insert_line(&mut overlap, InsertWhere::Before, None).expect("insert");
    let n = common::line_at(overlap.document(), 1);
    assert_eq!(ms(n.start.value), 7000);
    assert_eq!(ms(n.end.value), 6500);
}

#[test]
fn insert_with_video_time_starts_there_for_four_seconds() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    insert_line(&mut session, InsertWhere::After, Some(3456)).expect("insert video time");
    let l2 = common::line_at(session.document(), 2);
    assert_eq!(ms(l2.start.value), 3450);
    assert_eq!(ms(l2.end.value), 7450);
    assert!(l2.text.is_empty());
}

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

#[test]
fn commands_are_refused_on_a_read_only_target() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    session.set_read_only(true);
    assert_eq!(
        insert_line(&mut session, InsertWhere::Before, None).unwrap_err(),
        CommandRefusal::ReadOnly
    );
    assert_eq!(
        delete_lines(&mut session).unwrap_err(),
        CommandRefusal::ReadOnly
    );
    assert_eq!(texts(&session).len(), 3);
}

#[test]
fn a_style_goes_to_the_shown_selected_lines_in_one_step() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, b, c) = (LineId(1), LineId(2), LineId(3));
    let styles = |session: &DocumentSession| -> Vec<String> {
        let lines = session.document().lines();
        lines
            .map(|line| String::from_utf8_lossy(&line.style).into_owned())
            .collect()
    };
    select(&mut session, &[a, b, c], a);
    let before = session.history_size();
    set_style(&mut session, b"Sign", Some(&|id| id != c)).unwrap();
    assert_eq!(styles(&session), ["Sign", "Sign", "Default"]);
    assert_eq!(session.history_size(), before + 1);
    session.undo();
    assert_eq!(styles(&session), ["Default", "Sign", "Default"]);
}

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
