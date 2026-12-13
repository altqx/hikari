#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use common::{select, session_of};
use hikari_document::{ChangeState, Command, DocumentSession, SubtitleDocument};
use hikari_grid_core::{
    LineFilterModel, LineTableModel, SortKey, can_move_lines, hide_selected_lines, line_state,
    move_lines, sort_lines, turn_off_filtering,
};
use hikari_subtitle::{DocumentTime, Line, LineId, LineVisibility, SharedLine};

const EPISODE: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second
";

fn line_texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn sync_model(model: &mut LineTableModel, session: &DocumentSession) {
    let saved_versions: Vec<(LineId, u32)> = session
        .document()
        .lines()
        .map(|l| {
            let bits = match session.change_state(l) {
                ChangeState::Unchanged => 0,
                ChangeState::Modified => line_state::CHANGED,
                ChangeState::Saved => line_state::SAVED,
            };
            (l.id, bits)
        })
        .collect();
    model.set_change_state(Box::new(move |line: &Line| {
        saved_versions
            .iter()
            .find_map(|&(id, bits)| (id == line.id).then_some(bits))
            .unwrap_or(0)
    }));
    model.set_document(session.document(), None);
    model.set_selection(session.selection().clone(), None);
}

fn step_shown_line(
    session: &mut DocumentSession,
    model: &mut LineTableModel,
    filter: &mut LineFilterModel,
    down: bool,
) -> bool {
    sync_model(model, session);
    filter.sync(model);
    let active = session.selection().active;
    let shown_ids: Vec<LineId> = (0..filter.row_count())
        .filter_map(|proxy| {
            let src = filter.source_row(proxy)?;
            model.line_at(src)
        })
        .collect();
    let Some(pos) = active.and_then(|id| shown_ids.iter().position(|&item| item == id)) else {
        return false;
    };
    if down {
        if let Some(&next) = shown_ids.get(pos + 1) {
            select(session, &[next], next);
            return true;
        }
        let Some(current) = active.and_then(|id| session.document().line(id)) else {
            return false;
        };
        let start = current.end.value;
        let end = DocumentTime::from_microseconds(start.microseconds().saturating_add(5_000_000));
        let mut added_line = (**current).clone();
        added_line.id = LineId(0);
        added_line.text.clear();
        added_line.start.value = start;
        added_line.end.value = end;
        added_line.edited = true;
        let mut inserted_id = None;
        let rev = session.revision();
        let at = current.id;
        let ok = session
            .run(Command::new(
                b"Add line",
                rev,
                BTreeSet::from([at]),
                true,
                |doc: &mut SubtitleDocument| {
                    inserted_id = doc.append_line(&SharedLine::new(added_line));
                    inserted_id.is_some()
                },
            ))
            .is_ok();
        if let Some(new_id) = inserted_id {
            select(session, &[new_id], new_id);
        }
        return ok;
    }
    if let Some(prev_pos) = pos.checked_sub(1) {
        let prev = shown_ids[prev_pos];
        select(session, &[prev], prev);
        return true;
    }
    false
}

// parity: ShellTest::changedLinesAreMarkedUntilSaved
#[test]
fn changed_lines_are_marked_until_saved() {
    let mut session = session_of(EPISODE);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let mut model = LineTableModel::new();
    sync_model(&mut model, &session);
    assert_eq!(model.line_state_at(0), 0);
    assert_eq!(model.line_state_at(1), 0);

    let first_id = ids[0];
    assert!(session.edit_draft_text(first_id, b"first!".to_vec()));
    assert!(session.commit_draft_as(b"Edit Line"));

    sync_model(&mut model, &session);
    assert_eq!(model.line_state_at(0), line_state::CHANGED);
    assert_eq!(model.line_state_at(1), 0);

    let snapshot = session.prepare_save().expect("prepare save");
    session.mark_saved(snapshot.content);
    sync_model(&mut model, &session);
    assert_eq!(model.line_state_at(0), line_state::SAVED);
    assert_eq!(model.line_state_at(1), 0);

    assert!(session.undo());
    sync_model(&mut model, &session);
    assert_eq!(model.line_state_at(0), 0);
}

// parity: ShellTest::ctrlUpAndDownMoveBetweenShownLines
#[test]
fn ctrl_up_and_down_move_between_shown_lines() {
    let three = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three
";
    let mut session = session_of(three);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let mut model = LineTableModel::new();
    let mut filter = LineFilterModel::new();
    filter.set_predicate(
        &model,
        Some(Box::new(|line: &Line| {
            line.visibility != LineVisibility::Hidden
        })),
    );

    select(&mut session, &[ids[1]], ids[1]);
    hide_selected_lines(&mut session, None).expect("hide middle line");
    select(&mut session, &[ids[0]], ids[0]);

    assert!(!step_shown_line(
        &mut session,
        &mut model,
        &mut filter,
        false
    ));
    assert_eq!(session.selection().active, Some(ids[0]));

    assert!(step_shown_line(&mut session, &mut model, &mut filter, true));
    assert_eq!(session.selection().active, Some(ids[2]));
    assert_eq!(session.selection().selected, BTreeSet::from([ids[2]]));

    assert!(step_shown_line(
        &mut session,
        &mut model,
        &mut filter,
        false
    ));
    assert_eq!(session.selection().active, Some(ids[0]));

    turn_off_filtering(&mut session).expect("turn off filtering");
    select(&mut session, &[ids[2]], ids[2]);
    let steps_before = session.history_size();

    assert!(step_shown_line(&mut session, &mut model, &mut filter, true));
    assert_eq!(session.document().lines().count(), 4);
    assert_eq!(session.history_size(), steps_before + 1);
    let added = session.document().lines().nth(3).expect("added line");
    assert_eq!(session.selection().active, Some(added.id));
    assert!(added.text.is_empty());
    assert_eq!(added.start.value.microseconds(), 6_000_000);
    assert_eq!(added.end.value.microseconds(), 11_000_000);

    assert!(step_shown_line(
        &mut session,
        &mut model,
        &mut filter,
        false
    ));
    assert_eq!(session.selection().active, Some(ids[2]));
}

// parity: ShellTest::altArrowsMoveTheSelectedLinesInOneStep
#[test]
fn alt_arrows_move_the_selected_lines_in_one_step() {
    let mut session = session_of(EPISODE);
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    select(&mut session, &[ids[0]], ids[0]);

    assert!(!can_move_lines(&session, true, None));
    assert!(can_move_lines(&session, false, None));

    let steps = session.history_size();
    move_lines(&mut session, false, None).expect("move line down");
    assert_eq!(line_texts(&session), vec!["second", "first"]);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.step_name(session.history_cursor()),
        Some(b"Moving lines".as_slice())
    );
    assert_eq!(session.selection().active, Some(ids[0]));

    assert!(move_lines(&mut session, false, None).is_err());
    assert_eq!(session.history_size(), steps + 1);

    move_lines(&mut session, true, None).expect("move line up");
    assert_eq!(line_texts(&session), vec!["first", "second"]);

    assert!(session.undo());
    assert_eq!(line_texts(&session), vec!["second", "first"]);

    move_lines(&mut session, true, None).expect("trigger move lines up");
    assert_eq!(line_texts(&session), vec!["first", "second"]);
    assert_eq!(session.history_size(), steps + 2);
}

// parity: ShellTest::editMenuSortsAllOrSelectedLines
#[test]
fn edit_menu_sorts_all_or_selected_lines() {
    let sample = "\
[Events]
Dialogue: 0,0:00:05.00,0:00:06.00,Default,b,0,0,0,,late
Dialogue: 0,0:00:01.00,0:00:02.00,Default,c,0,0,0,,early
Dialogue: 0,0:00:03.00,0:00:04.00,Default,a,0,0,0,,middle
";
    let mut session = session_of(sample);
    sort_lines(&mut session, SortKey::Start, false, None).expect("sort all by start");
    assert_eq!(line_texts(&session), vec!["early", "middle", "late"]);

    let sorted_ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    select(&mut session, &[sorted_ids[0], sorted_ids[1]], sorted_ids[1]);
    sort_lines(&mut session, SortKey::Actor, true, None).expect("sort selected by actor");
    assert_eq!(line_texts(&session), vec!["middle", "early", "late"]);
}
