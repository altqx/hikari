use hikari_ass::load_ass;
use hikari_document::{
    ACTIVE_LINE_KEY, ChangeState, Command, CommandRefusal, DocumentSession, DocumentStore,
    DocumentTime, DraftChange, DraftProblem, InvalidCommitPolicy, LineId, LoadCompletion,
    LoadError, SaveError, SaveRefusal, Selection, SharedLine, SubtitleDocument, WriteOutcome,
    load_ass_file_sync,
};
use hikari_subtitle::{Arranged, Line};
use hikari_task_pool::TaskPool;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const THREE_LINES: &[u8] = b"[Script Info]\nTitle: t\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";

fn session_three() -> (DocumentSession, LineId, LineId, LineId) {
    let mut session = DocumentSession::from_loaded(load_ass(THREE_LINES));
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    session.set_selection(Selection::single(ids[0]));
    (session, ids[0], ids[1], ids[2])
}

fn text_of(session: &DocumentSession, id: LineId) -> Vec<u8> {
    session.document().line(id).expect("line").text.clone()
}

fn set_text_cmd(
    session: &DocumentSession,
    id: LineId,
    text: &'static [u8],
) -> Command<impl FnOnce(&mut SubtitleDocument) -> bool + use<>> {
    Command::new(
        "Set text",
        session.revision(),
        BTreeSet::from([id]),
        false,
        move |doc| {
            let Some(existing) = doc.line(id) else {
                return false;
            };
            let mut line = (**existing).clone();
            line.text = text.to_vec();
            line.edited = true;
            doc.replace_line(SharedLine::new(line))
        },
    )
}

fn set_text_owned_cmd(
    session: &DocumentSession,
    id: LineId,
    text: Vec<u8>,
) -> Command<impl FnOnce(&mut SubtitleDocument) -> bool + use<>> {
    Command::new(
        "Set text",
        session.revision(),
        BTreeSet::from([id]),
        false,
        move |doc| {
            let Some(existing) = doc.line(id) else {
                return false;
            };
            let mut line = (**existing).clone();
            line.text = text;
            line.edited = true;
            doc.replace_line(SharedLine::new(line))
        },
    )
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-doc-parity-{tag}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// parity: SessionTest.StartsCleanWithNoHistory
#[test]
fn session_starts_clean_with_no_history() {
    let (session, _, _, _) = session_three();
    assert!(!session.is_dirty());
    assert!(!session.can_undo());
    assert_eq!(session.history_size(), 1);
}

// parity: SessionTest.DraftIsOneAndCommitsOnLeave
#[test]
fn session_draft_is_one_and_commits_on_leave() {
    let (mut session, l1, l2, l3) = session_three();
    assert!(session.edit_draft_text(l1, b"one!".to_vec()));
    assert!(session.is_dirty());
    assert_eq!(text_of(&session, l1), b"one");
    assert!(session.edit_draft_text(l2, b"two!".to_vec()));
    assert_eq!(text_of(&session, l1), b"one!");
    assert_eq!(session.draft_line(), Some(l2));
    assert!(session.navigate_to(l3));
    assert_eq!(text_of(&session, l2), b"two!");
    assert!(session.draft_line().is_none());
    assert_eq!(session.history_size(), 3);
}

// parity: SessionTest.DiscardLeavesContentAndHistory
#[test]
fn session_discard_leaves_content_and_history() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.edit_draft_text(l1, b"nope".to_vec()));
    session.discard_draft();
    assert_eq!(text_of(&session, l1), b"one");
    assert_eq!(session.history_size(), 1);
    assert!(!session.is_dirty());
}

// parity: SessionTest.UnchangedDraftAddsNoStep
#[test]
fn session_unchanged_draft_adds_no_step() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.edit_draft_text(l1, b"one".to_vec()));
    assert!(!session.commit_draft());
    assert_eq!(session.history_size(), 1);
}

// parity: SessionTest.VersionChangesWithEveryDraftDocumentOrHistoryChangeButNotTheSelection
#[test]
fn session_version_changes_with_every_draft_document_or_history_change_but_not_selection() {
    fn changed(
        session: &mut DocumentSession,
        version: &mut u64,
        f: impl FnOnce(&mut DocumentSession),
    ) -> bool {
        f(session);
        let next = session.version();
        let diff = next != *version;
        *version = next;
        diff
    }

    let (mut session, l1, l2, l3) = session_three();
    let mut version = session.version();
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.edit_draft_text(l1, b"one!".to_vec()));
    }));
    assert!(changed(&mut session, &mut version, |s| s.discard_draft()));
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.edit_draft_text(l1, b"one!".to_vec()));
    }));
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.commit_draft())
    }));
    assert!(!changed(&mut session, &mut version, |s| {
        s.set_selection(Selection::single(l2));
    }));
    let base = session.content_id();
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.run(set_text_cmd(s, l2, b"a")).is_ok());
    }));
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.run(set_text_cmd(s, l3, b"b")).is_ok());
    }));
    let revision = session.revision();
    let last = session.content_id();
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.fold_steps(base, last, b"Both"));
    }));
    assert!(changed(&mut session, &mut version, |s| {
        assert!(s.amend_script_info(b"Title", b"t2".to_vec()));
    }));
    assert_eq!(session.revision(), revision);
    assert!(changed(&mut session, &mut version, |s| assert!(s.undo())));
    assert!(changed(&mut session, &mut version, |s| assert!(s.redo())));
}

// parity: SessionTest.CommandOverDraftCommitsDraftFirstAsItsOwnStep
#[test]
fn session_command_over_draft_commits_draft_first_as_its_own_step() {
    let (mut session, _, l2, _) = session_three();
    assert!(session.edit_draft_text(l2, b"typed".to_vec()));
    let next_rev = session.revision() + 1;
    assert!(
        session
            .run(Command::new(
                "Upper",
                next_rev,
                BTreeSet::from([l2]),
                false,
                move |d| {
                    let mut line = (**d.line(l2).unwrap()).clone();
                    line.text = b"TYPED".to_vec();
                    line.edited = true;
                    d.replace_line(SharedLine::new(line))
                }
            ))
            .is_ok()
    );
    assert_eq!(text_of(&session, l2), b"TYPED");
    assert!(session.undo());
    assert_eq!(text_of(&session, l2), b"typed");
    assert!(session.undo());
    assert_eq!(text_of(&session, l2), b"two");
}

// parity: SessionTest.RejectedCommandChangesNothing
#[test]
fn session_rejected_command_changes_nothing() {
    let (mut session, l1, _, l3) = session_three();
    let sel = Selection {
        active: Some(l1),
        selected: BTreeSet::from([l1, l3]),
        anchor: Some(l1),
        extent: Some(l3),
    };
    session.set_selection(sel.clone());
    let before = session.document().lines().count();
    let content = session.content_id();
    let history = session.history_size();
    let dirty = session.is_dirty();
    let bad = Command::new(
        "Reject",
        session.revision(),
        BTreeSet::from([l1]),
        false,
        move |d| {
            let mut line = (**d.line(l1).unwrap()).clone();
            line.text = b"half-applied".to_vec();
            line.edited = true;
            d.replace_line(SharedLine::new(line));
            false
        },
    );
    assert_eq!(session.run(bad), Err(CommandRefusal::Invalid));
    assert_eq!(text_of(&session, l1), b"one");
    assert_eq!(session.document().lines().count(), before);
    assert_eq!(session.content_id(), content);
    assert_eq!(session.history_size(), history);
    assert_eq!(session.is_dirty(), dirty);
    assert_eq!(session.selection(), &sel);
}

// parity: SessionTest.StaleAndMissingTargetsAreRejected
#[test]
fn session_stale_and_missing_targets_are_rejected() {
    let (mut session, l1, _, _) = session_three();
    let stale = Command::new(
        "Stale",
        session.revision() + 1,
        BTreeSet::from([l1]),
        false,
        |_| true,
    );
    assert_eq!(session.run(stale), Err(CommandRefusal::StaleRevision));
    assert_eq!(
        session.run(set_text_cmd(&session, LineId(99), b"x")),
        Err(CommandRefusal::UnknownLine)
    );
    assert_eq!(session.history_size(), 1);
}

// parity: SessionTest.UndoRestoresContentAndSelection
#[test]
fn session_undo_restores_content_and_selection() {
    let (mut session, _, l2, l3) = session_three();
    session.set_selection(Selection::single(l2));
    assert!(session.run(set_text_cmd(&session, l2, b"changed")).is_ok());
    session.set_selection(Selection::single(l3));
    assert!(session.undo());
    assert_eq!(text_of(&session, l2), b"two");
    assert_eq!(session.selection(), &Selection::single(l2));
    assert!(session.redo());
    assert_eq!(text_of(&session, l2), b"changed");
}

// parity: SessionTest.UndoWithPendingDraftCommitsItSoRedoRestoresIt
#[test]
fn session_undo_with_pending_draft_commits_it_so_redo_restores_it() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.edit_draft_text(l1, b"draft".to_vec()));
    assert!(session.undo());
    assert_eq!(text_of(&session, l1), b"one");
    assert!(session.redo());
    assert_eq!(text_of(&session, l1), b"draft");
}

// parity: SessionTest.SaveCommitsTheDraftAndUndoToSavePointIsClean
#[test]
fn session_save_commits_the_draft_and_undo_to_save_point_is_clean() {
    let (mut session, l1, l2, _) = session_three();
    assert!(session.edit_draft_text(l1, b"saved text".to_vec()));
    let snapshot = session.prepare_save().expect("snapshot");
    assert!(session.draft_line().is_none());
    assert_eq!(
        snapshot.parts.lines().find(|l| l.id == l1).unwrap().text,
        b"saved text"
    );
    session.mark_saved(snapshot.content);
    assert!(!session.is_dirty());
    assert!(
        session
            .run(set_text_cmd(&session, l2, b"after save"))
            .is_ok()
    );
    assert!(session.is_dirty());
    assert!(session.undo());
    assert!(!session.is_dirty());
}

// parity: SessionTest.EditsDuringAnInFlightWriteStayDirty
#[test]
fn session_edits_during_an_in_flight_write_stay_dirty() {
    let (mut session, _, _, l3) = session_three();
    let snapshot = session.prepare_save().expect("snapshot");
    assert!(
        session
            .run(set_text_cmd(&session, l3, b"typed while writing"))
            .is_ok()
    );
    session.mark_saved(snapshot.content);
    assert!(session.is_dirty());
    assert!(session.undo());
    assert!(!session.is_dirty());
}

// parity: SessionTest.BranchingAwayFromTheSavePointStaysDirty
#[test]
fn session_branching_away_from_the_save_point_stays_dirty() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    let content = session.prepare_save().unwrap().content;
    session.mark_saved(content);
    assert!(session.undo());
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    assert!(session.is_dirty());
    assert!(!session.can_redo());
}

// parity: SessionTest.HistoryKeepsFiveHundredStepsAndTheSavedIdentity
#[test]
fn session_history_keeps_five_hundred_steps_and_saved_identity() {
    let (mut session, l1, _, _) = session_three();
    let content = session.prepare_save().unwrap().content;
    session.mark_saved(content);
    for i in 0..600usize {
        let label = format!(
            "v{}{}",
            (b'a' + (i % 26) as u8) as char,
            (b'a' + (i / 26) as u8) as char
        );
        assert!(
            session
                .run(set_text_owned_cmd(&session, l1, label.into_bytes()))
                .is_ok()
        );
    }
    assert_eq!(session.history_size(), 500);
    let mut undone = 0usize;
    while session.undo() {
        undone += 1;
    }
    assert_eq!(undone, 499);
    assert!(session.is_dirty());
}

// parity: EditSessionProtected.ReferenceRefusesEdits
#[test]
fn edit_session_protected_reference_refuses_edits() {
    let mut reference =
        DocumentSession::new(SubtitleDocument::new(load_ass(THREE_LINES).document), true);
    let l1 = reference.document().lines().next().unwrap().id;
    assert!(!reference.edit_draft_text(l1, b"x".to_vec()));
    assert_eq!(
        reference.run(Command::new("x", 0, BTreeSet::from([l1]), false, |_| true)),
        Err(CommandRefusal::Protected)
    );
}

// parity: EditSessionProtected.ProtectionFollowsTheReference
#[test]
fn edit_session_protected_protection_follows_the_reference() {
    let (mut tab, l1, _, _) = session_three();
    assert!(tab.run(set_text_cmd(&tab, l1, b"x")).is_ok());
    assert!(tab.undo());
    tab.set_protected(true);
    assert_eq!(
        tab.run(set_text_cmd(&tab, l1, b"x")),
        Err(CommandRefusal::Protected)
    );
    assert!(!tab.redo());
    assert!(!tab.go_to(1));
    assert!(!tab.edit_draft_text(l1, b"y".to_vec()));
    assert_eq!(tab.history_size(), 2);
    tab.set_protected(false);
    assert!(tab.redo());
    assert!(tab.undo());
}

// parity: SessionTest.FieldDraftsCommitTogetherAsOneStep
#[test]
fn session_field_drafts_commit_together_as_one_step() {
    let (mut session, l1, l2, _) = session_three();
    assert!(session.edit_draft_text(l1, b"one!".to_vec()));
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(2_500_000)),
            margin_left: Some(12),
            ..DraftChange::default()
        }
    ));
    assert_eq!(session.draft_record().unwrap().text, b"one!");
    assert!(session.navigate_to(l2));
    assert_eq!(session.history_size(), 2);
    let line = session.document().line(l1).unwrap();
    assert_eq!(line.end.value, DocumentTime::from_microseconds(2_500_000));
    assert_eq!(line.margin_left.value, 12);
    assert!(line.edited);
}

// parity: SessionTest.InvalidDraftsAreBlockedByDefault
#[test]
fn session_invalid_drafts_are_blocked_by_default() {
    let (mut session, l1, l2, l3) = session_three();
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(500_000)),
            ..DraftChange::default()
        }
    ));
    assert_eq!(session.draft_problem(), Some(DraftProblem::EndBeforeStart));
    assert!(!session.commit_draft());
    assert!(!session.navigate_to(l2));
    assert!(!session.edit_draft_text(l2, b"x".to_vec()));
    assert_eq!(session.selection().active, Some(l1));
    assert_eq!(
        session.prepare_save().err(),
        Some(DraftProblem::EndBeforeStart)
    );
    assert_eq!(
        session.run(set_text_cmd(&session, l1, b"cmd")),
        Err(CommandRefusal::InvalidDraft)
    );
    assert!(!session.undo());
    assert_eq!(session.history_size(), 1);
    assert!(session.draft_line().is_some());
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(1_500_000)),
            ..DraftChange::default()
        }
    ));
    assert!(session.draft_problem().is_none());
    assert!(session.navigate_to(l2));

    assert!(session.edit_draft(
        l2,
        &DraftChange {
            margin_vertical: Some(10_000),
            ..DraftChange::default()
        }
    ));
    assert_eq!(
        session.draft_problem(),
        Some(DraftProblem::MarginOutOfRange)
    );
    assert!(!session.commit_draft());
    session.discard_draft();
    assert!(session.navigate_to(l3));
}

// parity: SessionTest.LegacyPreferenceCommitsAndCorrectsOnLeave
#[test]
fn session_legacy_preference_commits_and_corrects_on_leave() {
    let (mut session, l1, l2, l3) = session_three();
    session.set_invalid_commit_policy(InvalidCommitPolicy::Legacy);
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(500_000)),
            margin_right: Some(-5),
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft());
    assert_eq!(
        session.document().line(l1).unwrap().end.value,
        DocumentTime::from_microseconds(500_000)
    );
    assert_eq!(session.document().line(l1).unwrap().margin_right.value, 0);
    assert!(session.edit_draft(
        l2,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(1_000_000)),
            ..DraftChange::default()
        }
    ));
    assert!(session.navigate_to(l3));
    assert_eq!(
        session.document().line(l2).unwrap().end.value,
        DocumentTime::from_microseconds(3_000_000)
    );
}

// parity: SessionTest.HistoryListsStepsWithTheirActiveLine
#[test]
fn session_history_lists_steps_with_their_active_line() {
    let (mut session, _, l2, l3) = session_three();
    session.set_selection(Selection::single(l2));
    assert!(session.run(set_text_cmd(&session, l2, b"two!")).is_ok());
    session.set_selection(Selection::single(l3));
    assert!(session.run(set_text_cmd(&session, l3, b"three!")).is_ok());
    let h = session.history_steps();
    assert_eq!(h.len(), 3);
    assert_eq!(h[0].name, b"Open");
    assert_eq!(h[1].name, b"Set text");
    assert_eq!(h[1].active, Some(l2));
    assert_eq!(h[1].active_row, 2);
    assert_eq!(h[2].active_row, 3);
    assert_eq!(session.history_cursor(), 2);
}

// parity: SessionTest.GoToJumpsLikeARunOfUndoOrRedo
#[test]
fn session_goto_jumps_like_a_run_of_undo_or_redo() {
    let (mut session, l1, l2, _) = session_three();
    session.set_selection(Selection::single(l1));
    assert!(session.run(set_text_cmd(&session, l1, b"one!")).is_ok());
    session.set_selection(Selection::single(l2));
    assert!(session.run(set_text_cmd(&session, l2, b"two!")).is_ok());
    assert!(session.go_to(0));
    assert_eq!(text_of(&session, l1), b"one");
    assert_eq!(text_of(&session, l2), b"two");
    assert_eq!(session.selection().active, Some(l1));
    assert!(session.can_redo());
    assert!(session.go_to(2));
    assert_eq!(text_of(&session, l2), b"two!");
    assert_eq!(session.selection().active, Some(l2));
    assert!(!session.go_to(3));
    session.set_read_only(true);
    assert!(!session.go_to(0));
}

// parity: SessionTest.GoToCommitsAPendingDraftFirst
#[test]
fn session_goto_commits_a_pending_draft_first() {
    let (mut session, l1, l2, _) = session_three();
    assert!(session.run(set_text_cmd(&session, l1, b"one!")).is_ok());
    session.set_selection(Selection::single(l2));
    assert!(session.edit_draft_text(l2, b"typed".to_vec()));
    assert!(session.go_to(0));
    assert!(session.draft_line().is_none());
    assert_eq!(session.history_steps().len(), 3);
    assert_eq!(text_of(&session, l2), b"two");
    assert!(session.go_to(2));
    assert_eq!(text_of(&session, l2), b"typed");
}

// parity: SessionTest.TheSavedStepIsKnownWhileItIsInHistory
#[test]
fn session_the_saved_step_is_known_while_it_is_in_history() {
    let (mut session, l1, _, _) = session_three();
    assert_eq!(session.saved_step(), Some(0));
    assert!(session.run(set_text_cmd(&session, l1, b"one!")).is_ok());
    let save = session.prepare_save().unwrap();
    session.mark_saved(save.content);
    assert!(session.run(set_text_cmd(&session, l1, b"one!!")).is_ok());
    assert_eq!(session.saved_step(), Some(1));
    assert!(session.go_to(session.saved_step().unwrap()));
    assert_eq!(text_of(&session, l1), b"one!");
    assert!(!session.is_dirty());
    assert!(session.go_to(0));
    assert!(session.run(set_text_cmd(&session, l1, b"other")).is_ok());
    assert!(session.saved_step().is_none());
}

// parity: SessionTest.HistoryKeepsItsCapacityAndConsistentSteps
#[test]
fn session_history_keeps_its_capacity_and_consistent_steps() {
    let (mut session, l1, _, _) = session_three();
    for i in 0..520usize {
        let label = format!("v{}{i}", (b'a' + (i % 26) as u8) as char);
        assert!(
            session
                .run(set_text_owned_cmd(&session, l1, label.into_bytes()))
                .is_ok()
        );
    }
    let h = session.history_steps();
    assert_eq!(h.len(), 500);
    assert_eq!(session.history_cursor(), h.len() - 1);
    assert!(session.go_to(0));
    assert!(session.go_to(h.len() - 1));
    assert_eq!(
        text_of(&session, l1),
        format!("v{}519", (b'a' + (519 % 26) as u8) as char).into_bytes()
    );
}

// parity: SessionTest.MetadataFieldsRoundTripThroughTheDraft
#[test]
fn session_metadata_fields_round_trip_through_the_draft() {
    let (mut session, _, l2, _) = session_three();
    assert!(session.edit_draft(
        l2,
        &DraftChange {
            comment: Some(true),
            layer: Some(3),
            style: Some(b"Sign".to_vec()),
            actor: Some(b"Ann".to_vec()),
            effect: Some(b"Banner;0".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(!session.document().line(l2).unwrap().comment);
    assert!(session.commit_draft());
    let two = session.document().line(l2).unwrap();
    assert!(two.comment);
    assert_eq!(two.layer.value, 3);
    assert_eq!(two.style, b"Sign");
    assert_eq!(two.actor, b"Ann");
    assert_eq!(two.effect, b"Banner;0");
    assert_eq!(session.history_size(), 2);
    assert!(session.undo());
    let two = session.document().line(l2).unwrap();
    assert!(!two.comment);
    assert_eq!(two.layer.value, 0);
    assert_eq!(two.style, b"Default");
    assert!(two.actor.is_empty());
    assert!(two.effect.is_empty());
    assert!(session.edit_draft(
        l2,
        &DraftChange {
            style: Some(b"Default".to_vec()),
            actor: Some(Vec::new()),
            ..DraftChange::default()
        }
    ));
    assert!(!session.commit_draft());
}

// parity: SessionTest.MetadataDraftsWaitBehindAnInvalidTime
#[test]
fn session_metadata_drafts_wait_behind_an_invalid_time() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            end: Some(DocumentTime::from_microseconds(500_000)),
            actor: Some(b"Ann".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(!session.commit_draft());
    assert!(session.draft_line().is_some());
    assert!(session.document().line(l1).unwrap().actor.is_empty());
    session.set_invalid_commit_policy(InvalidCommitPolicy::Legacy);
    assert!(session.commit_draft());
    assert_eq!(session.document().line(l1).unwrap().actor, b"Ann");
}

// parity: SessionTest.CommitToSelectedCopiesTheModifiedCellsToEverySelectedLine
#[test]
fn session_commit_to_selected_copies_modified_cells_to_every_selected_line() {
    let (mut session, l1, l2, l3) = session_three();
    let sel = Selection {
        active: Some(l1),
        selected: BTreeSet::from([l1, l3]),
        anchor: Some(l1),
        extent: Some(l3),
    };
    session.set_selection(sel.clone());
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            style: Some(b"Sign".to_vec()),
            actor: Some(b"Ann".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    assert_eq!(session.document().line(l1).unwrap().style, b"Sign");
    assert_eq!(session.document().line(l3).unwrap().style, b"Sign");
    assert_eq!(session.document().line(l3).unwrap().actor, b"Ann");
    assert_eq!(session.document().line(l2).unwrap().style, b"Default");
    assert_eq!(session.document().line(l3).unwrap().text, b"three");
    assert_eq!(session.history_size(), 2);
    assert!(session.undo());
    assert_eq!(session.document().line(l3).unwrap().style, b"Default");

    assert!(session.edit_draft(
        l1,
        &DraftChange {
            layer: Some(0),
            ..DraftChange::default()
        }
    ));
    session.set_selection(sel.clone());
    assert!(!session.commit_draft_to_selected("Edit Line", false, None, None));
    assert!(session.edit_draft(
        l3,
        &DraftChange {
            layer: Some(4),
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft());
    session.set_selection(sel.clone());
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            layer: Some(0),
            ..DraftChange::default()
        }
    ));
    session.set_selection(sel);
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    assert_eq!(session.document().line(l3).unwrap().layer.value, 0);
}

// parity: SessionTest.CommitToSelectedKeepsTheOthersTranslationsWhenCarried
#[test]
fn session_commit_to_selected_keeps_others_translations_when_carried() {
    let (mut session, l1, _, l3) = session_three();
    let sel = Selection {
        active: Some(l1),
        selected: BTreeSet::from([l1, l3]),
        anchor: Some(l1),
        extent: Some(l3),
    };
    session.set_selection(sel.clone());
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            text: Some(b"new".to_vec()),
            translation: Some(b"nowy".to_vec()),
            translation_carried: true,
            ..DraftChange::default()
        }
    ));
    let mut companions = Vec::new();
    let mut companion_fn = |before: &Line, after: &mut Line| {
        companions.push(before.id);
        let mut tr = before.translation.clone();
        tr.push(b'!');
        after.translation = tr;
    };
    assert!(session.commit_draft_to_selected("Edit Line", false, Some(&mut companion_fn), None));
    assert_eq!(session.document().line(l1).unwrap().translation, b"nowy");
    assert_eq!(session.document().line(l3).unwrap().text, b"new");
    assert_eq!(session.document().line(l3).unwrap().translation, b"!");
    assert_eq!(companions, vec![l3]);

    session.set_selection(sel);
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            translation: Some(b"typed".to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(session.edit_draft(
        l1,
        &DraftChange {
            text: Some(b"newer".to_vec()),
            translation: Some(b"typed2".to_vec()),
            translation_carried: true,
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    assert_eq!(session.document().line(l3).unwrap().translation, b"typed2");
}

// parity: SessionTest.CommitToSelectedWithOneLineIsAnOrdinaryCommit
#[test]
fn session_commit_to_selected_with_one_line_is_an_ordinary_commit() {
    let (mut session, l1, l2, _) = session_three();
    assert!(session.edit_draft(
        l2,
        &DraftChange {
            comment: Some(true),
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    assert!(session.document().line(l2).unwrap().comment);
    assert!(!session.document().line(l1).unwrap().comment);
}

// parity: SessionTest.AmendingTheNewestStepReplacesItInPlace
#[test]
fn session_amending_the_newest_step_replaces_it_in_place() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.edit_draft_text(l1, b"o".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    let first = session.content_id();
    assert!(session.edit_draft_text(l1, b"on".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, Some(first)));
    assert_ne!(session.content_id(), first);
    let second = session.content_id();
    assert!(session.edit_draft_text(l1, b"one!".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, Some(second)));
    assert_eq!(text_of(&session, l1), b"one!");
    assert_eq!(session.history_size(), 2);
    assert!(session.undo());
    assert_eq!(text_of(&session, l1), b"one");
    assert!(!session.can_undo());
    assert!(session.redo());
    assert_eq!(text_of(&session, l1), b"one!");
}

// parity: SessionTest.AmendingAStepThatIsNoLongerNewestAddsOne
#[test]
fn session_amending_a_step_that_is_no_longer_newest_adds_one() {
    let (mut session, l1, l2, _) = session_three();
    assert!(session.edit_draft_text(l1, b"one!".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    let typed = session.content_id();
    assert!(session.run(set_text_cmd(&session, l2, b"two!")).is_ok());
    assert!(session.edit_draft_text(l1, b"one!!".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, Some(typed)));
    assert_eq!(session.history_size(), 4);

    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(session.content_id(), typed);
    assert!(session.edit_draft_text(l1, b"one?".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, Some(typed)));
    assert_eq!(session.history_size(), 3);
    assert!(session.undo());
    assert_eq!(text_of(&session, l1), b"one!");
}

// parity: SessionTest.AmendingTheSavedStepMakesTheDocumentDirty
#[test]
fn session_amending_the_saved_step_makes_the_document_dirty() {
    let (mut session, l1, _, _) = session_three();
    assert!(session.edit_draft_text(l1, b"one!".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    let snapshot = session.prepare_save().unwrap();
    session.mark_saved(snapshot.content);
    assert!(!session.is_dirty());
    assert!(session.edit_draft_text(l1, b"one!!".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, Some(snapshot.content)));
    assert_eq!(session.history_size(), 2);
    assert!(session.is_dirty());
    assert!(session.saved_step().is_none());
}

// parity: SessionTest.FoldedStepsUndoAsOneNamedStep
#[test]
fn session_folded_steps_undo_as_one_named_step() {
    let (mut session, l1, l2, l3) = session_three();
    assert!(session.run(set_text_cmd(&session, l1, b"user")).is_ok());
    let base = session.content_id();
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    assert!(session.run(set_text_cmd(&session, l2, b"b")).is_ok());
    assert!(session.run(set_text_cmd(&session, l3, b"c")).is_ok());
    let last = session.content_id();
    assert!(session.fold_steps(base, last, b"Chains: Clean up"));
    assert_eq!(session.history_size(), 3);
    assert_eq!(session.step_name(2), Some(b"Chains: Clean up".as_slice()));
    assert_eq!(session.content_id(), last);
    assert!(session.undo());
    assert_eq!(session.content_id(), base);
    assert_eq!(text_of(&session, l1), b"user");
    assert_eq!(text_of(&session, l2), b"two");
    assert!(session.redo());
    assert_eq!(text_of(&session, l3), b"c");
}

// parity: SessionTest.FoldingOneStepOnlyNamesIt
#[test]
fn session_folding_one_step_only_names_it() {
    let (mut session, l1, _, _) = session_three();
    let base = session.content_id();
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    let last = session.content_id();
    assert!(session.fold_steps(base, last, b"Chains: One"));
    assert_eq!(session.history_size(), 2);
    assert_eq!(session.step_name(1), Some(b"Chains: One".as_slice()));
}

// parity: SessionTest.FoldingLeavesLaterStepsInPlace
#[test]
fn session_folding_leaves_later_steps_in_place() {
    let (mut session, l1, l2, l3) = session_three();
    let base = session.content_id();
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    assert!(session.run(set_text_cmd(&session, l2, b"b")).is_ok());
    let last = session.content_id();
    assert!(session.run(set_text_cmd(&session, l3, b"user")).is_ok());
    assert!(session.fold_steps(base, last, b"Chains: Two"));
    assert_eq!(session.history_size(), 3);
    assert_eq!(session.history_cursor(), 2);
    assert_eq!(text_of(&session, l3), b"user");
    assert!(session.undo());
    assert_eq!(session.content_id(), last);
    assert!(session.undo());
    assert_eq!(session.content_id(), base);
}

// parity: SessionTest.StepsAreNotFoldedWhenTheCursorSitsInsideOrTheyLeftHistory
#[test]
fn session_steps_are_not_folded_when_cursor_sits_inside_or_they_left_history() {
    let (mut session, l1, l2, l3) = session_three();
    let base = session.content_id();
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    assert!(session.run(set_text_cmd(&session, l2, b"b")).is_ok());
    let last = session.content_id();
    assert!(session.undo());
    assert!(!session.fold_steps(base, last, b"Chains: Inside"));
    assert_eq!(session.history_size(), 3);
    assert!(!session.fold_steps(last, base, b"Chains: Backwards"));
    assert!(!session.fold_steps(base, base, b"Chains: None"));
    assert!(session.run(set_text_cmd(&session, l3, b"branch")).is_ok());
    assert!(!session.fold_steps(base, last, b"Chains: Gone"));
}

// parity: SessionTest.AStepRecordsTheLinesItTouched
#[test]
fn session_a_step_records_the_lines_it_touched() {
    let (mut session, l1, l2, l3) = session_three();
    let last_touched = |s: &DocumentSession| {
        let step = s.step_info(s.history_size() - 1).unwrap();
        (step.touched.lines, step.touched.row)
    };
    assert_eq!(session.step_info(0).unwrap().touched.lines, 0);
    assert!(session.run(set_text_cmd(&session, l2, b"two!")).is_ok());
    assert_eq!(last_touched(&session), (1, 2));
    assert!(
        session
            .run(Command::new(
                "Move",
                session.revision(),
                BTreeSet::from([l3]),
                false,
                move |d| d.move_line(l3, Some(l1))
            ))
            .is_ok()
    );
    assert_eq!(last_touched(&session), (1, 1));
    assert!(
        session
            .run(Command::new(
                "Remove",
                session.revision(),
                BTreeSet::from([l1]),
                false,
                move |d| d.remove_line(l1)
            ))
            .is_ok()
    );
    assert_eq!(last_touched(&session), (1, 2));
    assert!(
        session
            .run(Command::new(
                "Add",
                session.revision(),
                BTreeSet::from([l2]),
                false,
                |d| d.append_line(&SharedLine::new(Line::default())).is_some()
            ))
            .is_ok()
    );
    assert_eq!(last_touched(&session), (1, 3));
    assert!(
        session
            .run(Command::new(
                "Shift",
                session.revision(),
                BTreeSet::from([l2, l3]),
                false,
                |d| {
                    d.update_lines(|line| {
                        let mut next = (**line).clone();
                        next.start.value =
                            DocumentTime::from_microseconds(next.start.value.microseconds() + 1000);
                        next.edited = true;
                        Some(SharedLine::new(next))
                    }) > 0
                }
            ))
            .is_ok()
    );
    assert_eq!(last_touched(&session), (3, 0));
}

// parity: SessionTest.UndoAndRedoKeepWhatEachStepTouched
#[test]
fn session_undo_and_redo_keep_what_each_step_touched() {
    let (mut session, _, _, l3) = session_three();
    assert!(session.run(set_text_cmd(&session, l3, b"three!")).is_ok());
    assert!(session.undo());
    assert_eq!(session.step_info(1).unwrap().touched.row, 3);
    assert!(session.redo());
    assert_eq!(session.step_info(1).unwrap().touched.row, 3);
}

// parity: SessionTest.AnAmendedStepCountsTheCombinedStep
#[test]
fn session_an_amended_step_counts_the_combined_step() {
    let (mut session, l1, _, l3) = session_three();
    session.set_selection(Selection {
        active: Some(l1),
        selected: BTreeSet::from([l1, l3]),
        anchor: Some(l1),
        extent: Some(l3),
    });
    assert!(session.edit_draft_text(l1, b"o".to_vec()));
    assert!(session.commit_draft_to_selected("Edit Line", false, None, None));
    session.set_selection(Selection::single(l1));
    assert!(session.edit_draft_text(l1, b"on".to_vec()));
    let prev = session.content_id();
    assert!(session.commit_draft_to_selected("Edit Line", false, None, Some(prev)));
    assert_eq!(session.history_size(), 2);
    assert_eq!(session.step_info(1).unwrap().touched.lines, 2);
}

// parity: SessionTest.AFoldedStepCountsTheCombinedStep
#[test]
fn session_a_folded_step_counts_the_combined_step() {
    let (mut session, l1, l2, l3) = session_three();
    let base = session.content_id();
    assert!(session.run(set_text_cmd(&session, l1, b"a")).is_ok());
    assert!(session.run(set_text_cmd(&session, l2, b"b")).is_ok());
    assert!(session.run(set_text_cmd(&session, l3, b"c")).is_ok());
    let last = session.content_id();
    assert!(session.fold_steps(base, last, b"Chains: Clean up"));
    let step = session.step_info(session.history_size() - 1).unwrap();
    assert_eq!(step.touched.lines, 3);
    assert_eq!(step.touched.row, 0);
}

// parity: EditSessionTouched.SortingCountsTheFewestLinesThatMoved
#[test]
fn edit_session_touched_sorting_counts_the_fewest_lines_that_moved() {
    let mut events = String::from("[Events]\n");
    for i in 0..12usize {
        let second = if i < 6 { 20 + i } else { i - 6 };
        events.push_str(&format!(
            "Dialogue: 0,0:00:{second:02}.00,0:00:{second:02}.50,Default,,0,0,0,,{i}\n"
        ));
    }
    let mut session = DocumentSession::from_loaded(load_ass(events.as_bytes()));
    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let targets: BTreeSet<LineId> = ids.iter().copied().collect();
    let rotated = ids.clone();
    assert!(
        session
            .run(Command::new(
                "Sort",
                session.revision(),
                targets,
                false,
                move |d| {
                    let order = (0..12)
                        .map(|i| Arranged::Keep(rotated[(i + 6) % 12]))
                        .collect();
                    d.arrange_lines(order)
                }
            ))
            .is_ok()
    );
    assert_eq!(session.document().lines().next().unwrap().id, ids[6]);
    let step = session.step_info(session.history_size() - 1).unwrap();
    assert_eq!(step.touched.lines, 6);
    assert_eq!(step.touched.row, 0);
}

// parity: EditSessionHistory.StepNameMatchesHistoryWithoutCopying
#[test]
fn edit_session_history_step_name_matches_history_without_copying() {
    let mut session = DocumentSession::from_loaded(load_ass(
        b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n",
    ));
    let l1 = session.document().lines().next().unwrap().id;
    assert!(session.edit_draft_text(l1, b"two".to_vec()));
    assert!(session.commit_draft_as("First change"));
    assert!(session.edit_draft_text(l1, b"three".to_vec()));
    assert!(session.commit_draft_as("Second change"));
    let steps = session.history_steps();
    assert_eq!(steps.len(), 3);
    for (i, step) in steps.iter().enumerate() {
        assert_eq!(session.step_name(i), Some(step.name.as_slice()));
    }
    assert!(session.step_name(steps.len()).is_none());
}

fn change_states(session: &DocumentSession, ids: &[LineId]) -> Vec<ChangeState> {
    ids.iter()
        .map(|&id| session.change_state(session.document().line(id).unwrap()))
        .collect()
}

fn edit_line_via_draft(session: &mut DocumentSession, id: LineId, text: &[u8]) {
    assert!(session.edit_draft_text(id, text.to_vec()));
    assert!(session.commit_draft());
}

// parity: ChangedLinesTest.LoadedLinesAreUnchangedAndAnEditMarksOnlyItsLine
#[test]
fn changed_lines_loaded_unchanged_and_edit_marks_only_its_line() {
    let (mut session, a, b, c) = session_three();
    let ids = [a, b, c];
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Unchanged,
            ChangeState::Unchanged,
            ChangeState::Unchanged
        ]
    );
    edit_line_via_draft(&mut session, b, b"B");
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Unchanged,
            ChangeState::Modified,
            ChangeState::Unchanged
        ]
    );
    assert!(session.edit_draft_text(a, b"A".to_vec()));
    assert_eq!(
        session.change_state(session.document().line(a).unwrap()),
        ChangeState::Unchanged
    );
    assert!(session.commit_draft());
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Modified,
            ChangeState::Modified,
            ChangeState::Unchanged
        ]
    );
}

// parity: ChangedLinesTest.SavingTurnsChangedLinesSavedAndANewEditChangesThemAgain
#[test]
fn changed_lines_saving_turns_changed_saved_and_new_edit_changes_again() {
    let (mut session, a, b, c) = session_three();
    let ids = [a, b, c];
    edit_line_via_draft(&mut session, b, b"B");
    let snap = session.prepare_save().unwrap();
    session.mark_saved(snap.content);
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Unchanged,
            ChangeState::Saved,
            ChangeState::Unchanged
        ]
    );
    edit_line_via_draft(&mut session, b, b"BB");
    assert_eq!(
        session.change_state(session.document().line(b).unwrap()),
        ChangeState::Modified
    );
    edit_line_via_draft(&mut session, c, b"C");
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Unchanged,
            ChangeState::Modified,
            ChangeState::Modified
        ]
    );
}

// parity: ChangedLinesTest.UndoShowsEachStepsOwnCopiesAndSavedCopiesStaySavedAcrossHistory
#[test]
fn changed_lines_undo_shows_each_steps_own_copies_and_saved_stay_saved() {
    let (mut session, a, b, c) = session_three();
    let ids = [a, b, c];
    edit_line_via_draft(&mut session, b, b"B1");
    edit_line_via_draft(&mut session, a, b"A");
    edit_line_via_draft(&mut session, b, b"B2");
    let snap = session.prepare_save().unwrap();
    session.mark_saved(snap.content);
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Saved,
            ChangeState::Saved,
            ChangeState::Unchanged
        ]
    );
    assert!(session.undo());
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Saved,
            ChangeState::Modified,
            ChangeState::Unchanged
        ]
    );
    assert!(session.undo());
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Unchanged,
            ChangeState::Modified,
            ChangeState::Unchanged
        ]
    );
    assert!(session.undo());
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Unchanged,
            ChangeState::Unchanged,
            ChangeState::Unchanged
        ]
    );
    assert!(session.redo());
    assert!(session.redo());
    assert!(session.redo());
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Saved,
            ChangeState::Saved,
            ChangeState::Unchanged
        ]
    );
    assert!(session.undo());
    let snap2 = session.prepare_save().unwrap();
    session.mark_saved(snap2.content);
    assert_eq!(
        change_states(&session, &ids),
        vec![
            ChangeState::Saved,
            ChangeState::Saved,
            ChangeState::Unchanged
        ]
    );
}

// parity: ChangedLinesTest.ASaveMarksTheWrittenSnapshotEvenAfterLaterEdits
#[test]
fn changed_lines_a_save_marks_the_written_snapshot_even_after_later_edits() {
    let (mut session, _, b, _) = session_three();
    edit_line_via_draft(&mut session, b, b"B");
    let snap = session.prepare_save().unwrap();
    edit_line_via_draft(&mut session, b, b"BB");
    session.mark_saved(snap.content);
    assert_eq!(
        session.change_state(session.document().line(b).unwrap()),
        ChangeState::Modified
    );
    assert!(session.undo());
    assert_eq!(
        session.change_state(session.document().line(b).unwrap()),
        ChangeState::Saved
    );
}

// parity: Files.OpenEditSaveReopen
#[test]
fn files_open_edit_save_reopen() {
    let dir = TempDir::new("open-save");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(!store.session(doc).unwrap().is_dirty());
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"edited".to_vec())
    );
    let outcome = store.save_sync(doc, None, None, false).unwrap();
    assert_eq!(outcome, WriteOutcome::Written);
    assert!(!store.session(doc).unwrap().is_dirty());
    assert_eq!(
        store.last_save(doc).unwrap().outcome,
        Some(WriteOutcome::Written)
    );
    assert!(store.close(doc));
    let again = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    assert_eq!(
        store
            .session(again)
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .text,
        b"edited"
    );
}

// parity: Files.FailedOpensKeepExistingWork
#[test]
fn files_failed_opens_keep_existing_work() {
    let dir = TempDir::new("failed-open");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"work".to_vec())
    );
    assert_eq!(
        load_ass_file_sync(&dir.path().join("missing.ass"), None).err(),
        Some(LoadError::NotFound)
    );
    assert_eq!(
        store.session(doc).unwrap().draft_text(),
        Some(b"work".as_slice())
    );
}

// parity: Files.ReloadIsStagedAndRejectedWhenStale
#[test]
fn files_reload_is_staged_and_rejected_when_stale() {
    let dir = TempDir::new("reload");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let changed = String::from_utf8(THREE_LINES.to_vec())
        .unwrap()
        .replacen(",two", ",TWO", 1);
    fs::write(&path, changed).unwrap();

    let pool = TaskPool::new(1);
    let (_h, rx) = store.start_reload(&pool, doc, None).unwrap();
    let staged = match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(s) => s,
        other => panic!("expected Loaded, got {other:?}"),
    };
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"newer".to_vec())
    );
    assert!(store.session_mut(doc).unwrap().commit_draft());
    assert_eq!(store.activate(staged), Err(LoadError::StaleTarget));
    assert_eq!(
        store
            .session(doc)
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .text,
        b"newer"
    );

    let (_h2, rx2) = store.start_reload(&pool, doc, None).unwrap();
    let fresh = match rx2.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(s) => s,
        other => panic!("expected Loaded, got {other:?}"),
    };
    let generation = store.generation(doc);
    assert_eq!(store.activate(fresh), Ok(doc));
    assert_eq!(store.generation(doc), generation + 1);
    let lines: Vec<_> = store.session(doc).unwrap().document().lines().collect();
    assert_eq!(lines[1].text, b"TWO");
    assert!(!store.session(doc).unwrap().is_dirty());
}

// parity: Files.StalePlansAreRejected
#[test]
fn files_stale_plans_are_rejected() {
    let dir = TempDir::new("stale-plan");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"x".to_vec())
    );
    let plan = store.prepare_save(doc, None, None).unwrap();
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"y".to_vec())
    );
    assert!(store.session_mut(doc).unwrap().commit_draft());
    let pool = TaskPool::new(1);
    assert_eq!(
        store.start_save(&pool, plan, false, None).err(),
        Some(SaveRefusal::StalePlan)
    );
}

// parity: Files.FailedAndCancelledWritesLeaveWorkUnsaved
#[test]
fn files_failed_and_cancelled_writes_leave_work_unsaved() {
    let dir = TempDir::new("failed-write");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    let pool = TaskPool::new(1);

    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"unsaved".to_vec())
    );
    let plan = store.prepare_save(doc, None, None).unwrap();
    let (_permit, rx) = store.start_save(&pool, plan, false, None).unwrap();
    let mut completion = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    completion.outcome = WriteOutcome::Failed;
    store.apply_save_completion(completion);
    assert!(store.session(doc).unwrap().is_dirty());
    assert_eq!(
        store.last_save(doc).unwrap().outcome,
        Some(WriteOutcome::Failed)
    );

    let plan2 = store.prepare_save(doc, None, None).unwrap();
    let (_permit2, rx2) = store.start_save(&pool, plan2, false, None).unwrap();
    let mut completion2 = rx2.recv_timeout(Duration::from_secs(5)).unwrap();
    completion2.outcome = WriteOutcome::Cancelled;
    store.apply_save_completion(completion2);
    assert!(store.session(doc).unwrap().is_dirty());
    assert_eq!(
        store.last_save(doc).unwrap().outcome,
        Some(WriteOutcome::Cancelled)
    );
    assert_eq!(
        store
            .session(doc)
            .unwrap()
            .document()
            .line(l0)
            .unwrap()
            .text,
        b"unsaved"
    );
}

// parity: Files.ExternalChangesNeedAnExplicitOverwrite
#[test]
fn files_external_changes_need_an_explicit_overwrite() {
    let dir = TempDir::new("ext-change");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let ids: Vec<LineId> = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .map(|l| l.id)
        .collect();
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(ids[0], b"mine".to_vec())
    );
    let mut theirs = THREE_LINES.to_vec();
    theirs.extend_from_slice(b"Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,theirs\n");
    fs::write(&path, &theirs).unwrap();
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Err(SaveError::Refused(SaveRefusal::ExternalChange))
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Err(SaveError::Refused(SaveRefusal::ExternalChange))
    );
    assert_eq!(
        store.save_sync(doc, None, None, true),
        Ok(WriteOutcome::Written)
    );
    assert!(!store.session(doc).unwrap().is_dirty());
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(ids[1], b"next".to_vec())
    );
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Ok(WriteOutcome::Written)
    );
}

// parity: Files.AnAcceptedExternalChangeIsWrittenOver
#[test]
fn files_an_accepted_external_change_is_written_over() {
    let dir = TempDir::new("accept-ext");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"mine".to_vec())
    );
    let mut theirs = THREE_LINES.to_vec();
    theirs.extend_from_slice(b"Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,theirs\n");
    fs::write(&path, &theirs).unwrap();
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Err(SaveError::Refused(SaveRefusal::ExternalChange))
    );
    assert!(store.accept_external_change(doc).is_ok());
    theirs.extend_from_slice(b"Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,again\n");
    fs::write(&path, &theirs).unwrap();
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Err(SaveError::Refused(SaveRefusal::ExternalChange))
    );
    assert!(store.accept_external_change(doc).is_ok());
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Ok(WriteOutcome::Written)
    );
    assert!(!store.session(doc).unwrap().is_dirty());
    let untitled = store.create_new();
    assert!(store.accept_external_change(untitled).is_err());
    fs::remove_file(&path).unwrap();
    assert!(store.accept_external_change(doc).is_err());
}

// parity: Files.EditsDuringAWriteStayUnsaved
#[test]
fn files_edits_during_a_write_stay_unsaved() {
    let dir = TempDir::new("edit-during-write");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let ids: Vec<LineId> = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .map(|l| l.id)
        .collect();
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(ids[0], b"saved".to_vec())
    );
    let pool = TaskPool::new(1);
    let plan = store.prepare_save(doc, None, None).unwrap();
    let (_permit, rx) = store.start_save(&pool, plan, false, None).unwrap();
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(ids[1], b"later".to_vec())
    );
    assert!(store.session_mut(doc).unwrap().commit_draft());
    let completion = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    store.apply_save_completion(completion);
    assert!(store.session(doc).unwrap().is_dirty());
    assert_eq!(
        store
            .session(doc)
            .unwrap()
            .document()
            .line(ids[1])
            .unwrap()
            .text,
        b"later"
    );
    assert!(store.session_mut(doc).unwrap().undo());
    assert!(!store.session(doc).unwrap().is_dirty());
}

// parity: Files.SaveAsMovesTheAssociationOnlyAfterSuccess
#[test]
fn files_save_as_moves_the_association_only_after_success() {
    let dir = TempDir::new("save-as");
    let path_a = dir.path().join("a.ass");
    let path_b = dir.path().join("b.ass");
    fs::write(&path_a, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path_a, None).unwrap())
        .unwrap();
    let pool = TaskPool::new(1);

    let failed_plan = store.prepare_save(doc, Some(path_b.clone()), None).unwrap();
    let (_p1, rx1) = store.start_save(&pool, failed_plan, false, None).unwrap();
    let mut comp1 = rx1.recv_timeout(Duration::from_secs(5)).unwrap();
    comp1.outcome = WriteOutcome::Failed;
    store.apply_save_completion(comp1);
    assert_eq!(store.destination(doc), Some(path_a.as_path()));

    let ok_plan = store.prepare_save(doc, Some(path_b.clone()), None).unwrap();
    let (_p2, rx2) = store.start_save(&pool, ok_plan, false, None).unwrap();
    assert_eq!(store.destination(doc), Some(path_a.as_path()));
    let comp2 = rx2.recv_timeout(Duration::from_secs(5)).unwrap();
    store.apply_save_completion(comp2);
    assert_eq!(store.destination(doc), Some(path_b.as_path()));
}

// parity: Files.SaveAsOntoAnotherOpenDocumentIsBlocked
#[test]
fn files_save_as_onto_another_open_document_is_blocked() {
    let dir = TempDir::new("save-as-blocked");
    let path_a = dir.path().join("a.ass");
    let path_b = dir.path().join("b.ass");
    fs::write(&path_a, THREE_LINES).unwrap();
    fs::write(&path_b, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc_a = store
        .activate(load_ass_file_sync(&path_a, None).unwrap())
        .unwrap();
    let _doc_b = store
        .activate(load_ass_file_sync(&path_b, None).unwrap())
        .unwrap();
    assert_eq!(
        store.save_sync(doc_a, Some(path_b), None, false),
        Err(SaveError::Refused(
            SaveRefusal::DestinationOwnedByOtherDocument
        ))
    );
}

// parity: Files.LateResultsDoNotPublish
#[test]
fn files_late_results_do_not_publish() {
    let dir = TempDir::new("late-result");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let l0 = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"old".to_vec())
    );
    let pool = TaskPool::new(1);
    let plan = store.prepare_save(doc, None, None).unwrap();
    let (_p, rx) = store.start_save(&pool, plan, false, None).unwrap();
    let stale_completion = rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let (_rh, rrx) = store.start_reload(&pool, doc, None).unwrap();
    let reloaded = match rrx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(s) => s,
        other => panic!("expected Loaded, got {other:?}"),
    };
    assert_eq!(store.activate(reloaded), Ok(doc));
    let l0_after = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        store
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0_after, b"fresh".to_vec())
    );
    assert!(store.session_mut(doc).unwrap().commit_draft());
    store.apply_save_completion(stale_completion);
    assert!(store.session(doc).unwrap().is_dirty());
    assert!(store.last_save(doc).is_none());
}

// parity: Files.SaveWritesTheActiveLineIntoTheFileAndTheDocument
#[test]
fn files_save_writes_the_active_line_into_the_file_and_the_document() {
    let dir = TempDir::new("active-line");
    let path = dir.path().join("a.ass");
    fs::write(&path, THREE_LINES).unwrap();
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&path, None).unwrap())
        .unwrap();
    let ids: Vec<LineId> = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .map(|l| l.id)
        .collect();
    store
        .session_mut(doc)
        .unwrap()
        .set_selection(Selection::single(ids[1]));
    let steps = store.session(doc).unwrap().history_size();
    let rev = store.session(doc).unwrap().revision();
    let content = store.session(doc).unwrap().content_id();

    let pool = TaskPool::new(1);
    let failed_plan = store.prepare_save(doc, None, None).unwrap();
    let (_p, rx) = store.start_save(&pool, failed_plan, false, None).unwrap();
    assert!(
        store
            .session(doc)
            .unwrap()
            .document()
            .script_info(ACTIVE_LINE_KEY)
            .is_none()
    );
    let mut failed_comp = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    failed_comp.outcome = WriteOutcome::Failed;
    store.apply_save_completion(failed_comp);
    fs::write(&path, THREE_LINES).unwrap();
    assert!(
        store
            .session(doc)
            .unwrap()
            .document()
            .script_info(ACTIVE_LINE_KEY)
            .is_none()
    );

    assert_eq!(
        store.save_sync(doc, None, None, false),
        Ok(WriteOutcome::Written)
    );
    let on_disk = fs::read_to_string(&path).unwrap();
    assert!(on_disk.contains("Active Line: 1\n"));
    assert_eq!(
        store
            .session(doc)
            .unwrap()
            .document()
            .script_info(ACTIVE_LINE_KEY),
        Some(b"1".as_slice())
    );
    assert_eq!(
        store
            .session(doc)
            .unwrap()
            .document()
            .project_garbage(ACTIVE_LINE_KEY),
        Some(b"1".to_vec())
    );
    assert_eq!(store.session(doc).unwrap().history_size(), steps);
    assert_eq!(store.session(doc).unwrap().revision(), rev);
    assert_eq!(store.session(doc).unwrap().content_id(), content);
    assert!(!store.session(doc).unwrap().is_dirty());

    store
        .session_mut(doc)
        .unwrap()
        .set_selection(Selection::single(ids[0]));
    assert_eq!(
        store.save_sync(doc, None, None, false),
        Ok(WriteOutcome::Written)
    );
    assert_eq!(
        store
            .session(doc)
            .unwrap()
            .document()
            .script_info(ACTIVE_LINE_KEY),
        Some(b"0".as_slice())
    );
    assert!(!store.session(doc).unwrap().is_dirty());
}
