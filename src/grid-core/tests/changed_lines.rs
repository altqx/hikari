mod common;

use common::{select, session_of};
use hikari_document::{ChangeState, DocumentSession};
use hikari_grid_core::{
    FilterSettings, add_lines_to_group, delete_lines, filter_by, filter_lines, hide_selected_lines,
    make_groups, remove_group, rename_group, toggle_group, turn_off_filtering,
};
use hikari_subtitle::{LineId, LineVisibility};

const SAMPLE: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,b
Comment: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c
";

fn three_line_session() -> (DocumentSession, LineId, LineId, LineId) {
    let session = session_of(SAMPLE);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    (session, ids[0], ids[1], ids[2])
}

fn states(session: &DocumentSession) -> Vec<u8> {
    session
        .document()
        .lines()
        .map(|l| match session.change_state(l) {
            ChangeState::Unchanged => 0,
            ChangeState::Modified => 1,
            ChangeState::Saved => 2,
        })
        .collect()
}

// parity: ChangedLinesTest.FilteringKeepsTheMarkAndHidingSelectedLinesChangesThem
#[test]
fn filtering_keeps_the_mark_and_hiding_selected_lines_changes_them() {
    let (mut session, a, _b, c) = three_line_session();
    let comments = FilterSettings {
        filter_by: filter_by::COMMENTS,
        ..FilterSettings::default()
    };
    filter_lines(&mut session, &comments, None, false).expect("filter comments");
    assert_eq!(
        session.document().line(c).expect("line c").visibility,
        LineVisibility::Hidden
    );
    assert_eq!(states(&session), vec![0, 0, 0]);

    turn_off_filtering(&mut session).expect("turn off filtering");
    assert_eq!(states(&session), vec![0, 0, 0]);

    select(&mut session, &[a], a);
    hide_selected_lines(&mut session, None).expect("hide selected");
    assert_eq!(states(&session), vec![1, 0, 0]);
}

// parity: ChangedLinesTest.GroupsKeepTheMarkWhenMadeOrOpenedAndChangeItWhenEdited
#[test]
fn groups_keep_the_mark_when_made_or_opened_and_change_it_when_edited() {
    let (mut session, a, b, _c) = three_line_session();
    select(&mut session, &[a, b], a);
    make_groups(&mut session, None).expect("make groups");
    let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    assert_eq!(lines.len(), 4);
    let description = lines[0];
    assert_eq!(states(&session), vec![0, 0, 0, 0]);

    toggle_group(&mut session, description).expect("toggle group");
    assert_eq!(states(&session), vec![0, 0, 0, 0]);

    rename_group(&mut session, description, b"name".to_vec()).expect("rename group");
    assert_eq!(states(&session), vec![1, 0, 0, 0]);

    remove_group(&mut session, description).expect("remove group");
    assert_eq!(states(&session), vec![1, 1, 0]);
}

// parity: ChangedLinesTest.DeletingEveryLineLeavesAnUnchangedDefaultLine
#[test]
fn deleting_every_line_leaves_an_unchanged_default_line() {
    let (mut session, a, b, c) = three_line_session();
    select(&mut session, &[a, b, c], a);
    delete_lines(&mut session).expect("delete all lines");
    assert_eq!(session.document().lines().count(), 1);
    assert_eq!(states(&session), vec![0]);
}

// parity: ChangedLinesTest.AddingLinesToAGroupMarksOnlyTheLinesItCopies
#[test]
fn adding_lines_to_a_group_marks_only_the_lines_it_copies() {
    let (mut session, a, b, c) = three_line_session();
    select(&mut session, &[b, c], b);
    make_groups(&mut session, None).expect("make groups");
    let description = session
        .document()
        .lines()
        .nth(1)
        .expect("description line")
        .id;
    assert_eq!(states(&session), vec![0, 0, 0, 0]);

    select(&mut session, &[a], a);
    add_lines_to_group(&mut session, description).expect("add line to group");
    assert_eq!(session.document().lines().nth(1).expect("moved a").id, a);
    assert_eq!(states(&session), vec![0, 1, 0, 0]);
}
