mod common;

use common::{select, session_of};
use hikari_document::{ChangeState, DocumentSession};
use hikari_grid_core::{
    FilterSettings, LineTableModel, delete_lines, filter_by, filter_lines, hide_selected_lines,
    line_state, make_groups, remove_group, rename_group, toggle_group, turn_off_filtering,
};
use hikari_subtitle::{LineId, LineVisibility};
use std::sync::Arc;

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

#[test]
fn deleting_every_line_leaves_an_unchanged_default_line() {
    let (mut session, a, b, c) = three_line_session();
    select(&mut session, &[a, b, c], a);
    delete_lines(&mut session).expect("delete all lines");
    assert_eq!(session.document().lines().count(), 1);
    assert_eq!(states(&session), vec![0]);
}

#[test]
fn every_save_turns_the_marks_of_changed_lines_into_saved_ones() {
    let (mut session, a, b, _c) = three_line_session();
    let mut model = LineTableModel::new();
    let mut shown = |session: &DocumentSession| {
        model.set_saved_versions(session.saved_versions());
        model.set_document(session.document(), None);
        [0, 1, 2].map(|row| model.line_state_at(row))
    };
    let edit = |session: &mut DocumentSession, line, text: &str| {
        assert!(session.edit_draft_text(line, text.into()));
        assert!(session.commit_draft());
    };
    let save = |session: &mut DocumentSession| {
        let content = session
            .prepare_save()
            .expect("nothing blocks the save")
            .content;
        session.mark_saved(content);
    };
    assert_eq!(shown(&session), [0, 0, 0]);
    for (line, text, changed, saved) in [
        (
            a,
            "a1",
            [line_state::CHANGED, 0, 0],
            [line_state::SAVED, 0, 0],
        ),
        (
            b,
            "b1",
            [line_state::SAVED, line_state::CHANGED, 0],
            [line_state::SAVED, line_state::SAVED, 0],
        ),
    ] {
        let before = session.saved_versions().clone();
        edit(&mut session, line, text);
        assert_eq!(shown(&session), changed);
        assert!(Arc::ptr_eq(&before, session.saved_versions()));
        save(&mut session);
        assert_eq!(shown(&session), saved);
    }

    let before = session.saved_versions().clone();
    edit(&mut session, a, "a2");
    assert_eq!(shown(&session), [line_state::CHANGED, line_state::SAVED, 0]);
    assert!(session.undo());
    assert_eq!(shown(&session), [line_state::SAVED, line_state::SAVED, 0]);
    save(&mut session);
    assert!(Arc::ptr_eq(&before, session.saved_versions()));
}
