use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{
    ChangeState, Command, CommandRefusal, DEFAULT_ASS_SCRIPT, DocumentSession, DocumentTime,
    DraftChange, DraftProblem, InvalidCommitPolicy, LineId, PlaybackCursor, Selection,
    SessionEvent, SharedLine, group_contents, group_members,
};
use hikari_subtitle::GroupMarker;
use std::collections::BTreeSet;

fn sample_script() -> &'static [u8] {
    concat!(
        "[Script Info]\nScriptType: v4.00+\n\n",
        "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line 0\n",
        "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Line 1\n",
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Line 2\n",
    )
    .as_bytes()
}

fn line_ids(session: &DocumentSession) -> Vec<LineId> {
    session.document().lines().map(|line| line.id).collect()
}

#[test]
fn empty_ass_starts_saved_with_first_line_selected_and_round_trips() {
    let session = DocumentSession::new_empty_ass();
    assert!(session.is_new_document());
    assert!(!session.is_dirty());
    assert_eq!(session.saved_step(), Some(0));
    let ids = line_ids(&session);
    assert_eq!(ids.len(), 1);
    assert_eq!(session.selection().active, Some(ids[0]));
    assert!(session.selection().selected.contains(&ids[0]));
    assert_eq!(
        encode_ass(session.parts(), SaveOptions::default()),
        DEFAULT_ASS_SCRIPT
    );
}

#[test]
fn shared_state_generation_diffs_are_granular_and_ignore_noops() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);
    let g0 = session.generations();
    assert!(!session.diff_since(g0).any());

    assert!(session.set_selection(Selection::single(ids[0])));
    let g1 = session.generations();
    let d1 = session.diff_since(g0);
    assert!(d1.selection);
    assert!(!d1.document && !d1.draft && !d1.playback && !d1.save && !d1.history && !d1.load);

    assert!(!session.set_selection(Selection::single(ids[0])));
    assert_eq!(session.generations(), g1);

    let cursor = PlaybackCursor {
        position: DocumentTime::from_microseconds(1_500_000),
        frame: Some(36),
        playing: true,
    };
    assert!(session.set_playback(cursor));
    let d2 = session.diff_since(g1);
    assert!(d2.playback);
    assert!(!d2.selection && !d2.document && !d2.draft);
    assert!(!session.set_playback(cursor));
}

#[test]
fn drafts_block_or_clamp_according_to_policy() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);

    assert!(session.edit_draft(
        ids[0],
        &DraftChange {
            start: Some(DocumentTime::from_microseconds(5_000_000)),
            end: Some(DocumentTime::from_microseconds(2_000_000)),
            margin_left: Some(20_000),
            ..DraftChange::default()
        },
    ));
    assert_eq!(
        session.draft_problem(),
        Some(DraftProblem::MarginOutOfRange)
    );
    assert!(!session.commit_draft());
    assert!(!session.navigate_to(ids[1]));
    assert!(session.prepare_save().is_err());

    session.set_invalid_commit_policy(InvalidCommitPolicy::Legacy);
    assert!(session.navigate_to(ids[1]));
    let committed = session.document().line(ids[0]).expect("line 0");
    assert_eq!(committed.margin_left.value, 9999);
    assert_eq!(committed.end.value, committed.start.value);
    assert_eq!(session.selection().active, Some(ids[1]));
}

#[test]
fn commit_to_selected_respects_own_fields_carried_translation_and_amending() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);
    session.set_selection(Selection {
        active: Some(ids[0]),
        selected: [ids[0], ids[1]].into_iter().collect(),
        anchor: Some(ids[0]),
        extent: Some(ids[1]),
    });

    assert!(session.edit_draft(
        ids[0],
        &DraftChange {
            text: Some(b"Shared".to_vec()),
            actor: Some(b"Lead".to_vec()),
            translation: Some(b"Carried".to_vec()),
            translation_carried: true,
            ..DraftChange::default()
        },
    ));
    session.keep_draft_fields_to_its_line(&DraftChange {
        actor: Some(Vec::new()),
        ..DraftChange::default()
    });
    assert!(session.commit_draft_to_selected("Batch", false, None, None));
    assert_eq!(session.document().line(ids[0]).unwrap().text, b"Shared");
    assert_eq!(session.document().line(ids[1]).unwrap().text, b"Shared");
    assert_eq!(session.document().line(ids[0]).unwrap().actor, b"Lead");
    assert_eq!(session.document().line(ids[1]).unwrap().actor, b"");
    assert_eq!(
        session.document().line(ids[0]).unwrap().translation(),
        b"Carried"
    );
    assert_eq!(session.document().line(ids[1]).unwrap().translation(), b"");

    let first_content = session.content_id();
    session.mark_saved(first_content);
    assert!(!session.is_dirty());

    assert!(session.edit_draft_text(ids[0], b"Amended".to_vec()));
    assert!(session.commit_draft_to_selected("Ignored", false, None, Some(first_content)));
    assert_eq!(session.history_size(), 2);
    assert_eq!(session.step_name(1), Some(b"Batch".as_slice()));
    assert!(session.is_dirty());
}

#[test]
fn transactions_fold_nested_edits_and_rollback_cleanly() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);
    session.set_selection(Selection::single(ids[0]));

    assert!(session.begin_transaction("Outer"));
    assert!(session.in_transaction());
    assert_eq!(session.transaction_depth(), 1);
    assert!(session.edit_draft_text(ids[0], b"First".to_vec()));
    assert!(session.commit_draft());
    assert!(session.begin_transaction("Inner"));
    assert_eq!(session.transaction_depth(), 2);
    assert!(session.edit_draft_text(ids[1], b"Second".to_vec()));
    assert!(session.commit_draft());
    assert!(session.commit_transaction());
    assert_eq!(session.transaction_depth(), 1);
    assert!(session.commit_transaction());
    assert!(!session.in_transaction());

    assert_eq!(session.history_size(), 2);
    assert_eq!(session.step_name(1), Some(b"Outer".as_slice()));
    assert_eq!(session.step_info(1).unwrap().touched.lines, 2);

    assert!(session.begin_transaction("Will Rollback"));
    assert!(session.edit_draft_text(ids[2], b"Temporary".to_vec()));
    assert!(session.commit_draft());
    assert_eq!(session.document().line(ids[2]).unwrap().text, b"Temporary");
    assert!(session.rollback_transaction());
    assert!(!session.in_transaction());
    assert_eq!(session.document().line(ids[2]).unwrap().text, b"Line 2");
    assert_eq!(session.history_size(), 2);
    assert!(!session.can_redo());

    assert!(session.undo());
    assert_eq!(session.document().line(ids[0]).unwrap().text, b"Line 0");
    assert_eq!(session.document().line(ids[1]).unwrap().text, b"Line 1");
    assert!(!session.is_dirty());
    assert!(session.redo());
    assert_eq!(session.document().line(ids[0]).unwrap().text, b"First");
    assert_eq!(session.document().line(ids[1]).unwrap().text, b"Second");
}

#[test]
fn command_enforces_protection_revision_and_group_integrity() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);

    let rev = session.revision();
    session
        .run(Command::new(
            "Make Group",
            rev,
            BTreeSet::from([ids[0], ids[1]]),
            false,
            |doc| {
                let mut desc = (**doc.line(ids[0]).unwrap()).clone();
                desc.set_group_markers(Vec::new(), true);
                doc.replace_line(SharedLine::new(desc));
                let mut member = (**doc.line(ids[1]).unwrap()).clone();
                member.set_group_markers(vec![GroupMarker::Opened], false);
                doc.replace_line(SharedLine::new(member));
                true
            },
        ))
        .expect("creating a valid group succeeds");

    assert_eq!(group_members(session.document(), ids[0]), vec![ids[1]]);
    assert_eq!(group_contents(session.document(), ids[0]), vec![ids[1]]);

    let bad = session.run(Command::new(
        "Remove Description",
        session.revision(),
        BTreeSet::from([ids[0]]),
        true,
        |doc| doc.remove_line(ids[0]),
    ));
    assert_eq!(bad, Err(CommandRefusal::GroupBreak));
    assert_eq!(session.last_group_break(), &[ids[1]]);
    assert_eq!(session.group_break_count(), 1);
    assert_eq!(
        session.drain_events().last(),
        Some(&SessionEvent::GroupBreakRefused {
            description: Some(ids[0])
        })
    );

    let stale = session.run(Command::new("Stale", rev, BTreeSet::new(), true, |_| true));
    assert_eq!(stale, Err(CommandRefusal::StaleRevision));

    session.set_read_only(true);
    let ro = session.run(Command::new(
        "RO",
        session.revision(),
        BTreeSet::new(),
        true,
        |_| true,
    ));
    assert_eq!(ro, Err(CommandRefusal::ReadOnly));
    session.set_read_only(false);

    session.set_protected(true);
    let prot = session.run(Command::new(
        "Prot",
        session.revision(),
        BTreeSet::new(),
        true,
        |_| true,
    ));
    assert_eq!(prot, Err(CommandRefusal::Protected));
}

#[test]
fn an_unmarked_edit_is_saved_and_undoing_it_saves_the_loaded_bytes() {
    let input = String::from_utf8(sample_script().to_vec())
        .unwrap()
        .replace(
            "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Line 1",
            "Dialogue:  0, 0:00:02.0 ,0:00:03.00,Default,,0000,0000,0000,, Line 1 ",
        );
    let mut session = DocumentSession::from_loaded(load_ass(input.as_bytes()));
    let id = line_ids(&session)[1];
    let ran = session.run(Command::new(
        "Edit",
        session.revision(),
        BTreeSet::from([id]),
        false,
        |doc| {
            let mut line = (**doc.line(id).unwrap()).clone();
            line.text = b"changed".to_vec();
            doc.replace_line(SharedLine::new(line))
        },
    ));
    assert!(ran.is_ok());
    let save = |session: &DocumentSession| encode_ass(session.parts(), SaveOptions::default());
    let edited = save(&session);
    assert!(
        String::from_utf8_lossy(&edited)
            .contains("Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,changed\n")
    );
    assert!(session.undo());
    assert_eq!(save(&session), input.as_bytes());
    assert!(session.redo());
    assert_eq!(save(&session), edited);
}

#[test]
fn change_state_tracks_unsaved_and_saved_versions_across_undo() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);
    assert_eq!(
        session.change_state(session.document().line(ids[0]).unwrap()),
        ChangeState::Unchanged
    );

    assert!(session.edit_draft_text(ids[0], b"First edit".to_vec()));
    assert!(session.commit_draft());
    assert_eq!(
        session.change_state(session.document().line(ids[0]).unwrap()),
        ChangeState::Modified
    );

    let snap = session.prepare_save().expect("valid save snapshot");
    session.mark_saved(snap.content);
    assert!(!session.is_dirty());
    assert_eq!(
        session.change_state(session.document().line(ids[0]).unwrap()),
        ChangeState::Saved
    );

    assert!(session.edit_draft_text(ids[0], b"Second edit".to_vec()));
    assert!(session.commit_draft());
    assert!(session.is_dirty());
    assert_eq!(
        session.change_state(session.document().line(ids[0]).unwrap()),
        ChangeState::Modified
    );

    assert!(session.undo());
    assert!(!session.is_dirty());
    assert_eq!(
        session.change_state(session.document().line(ids[0]).unwrap()),
        ChangeState::Saved
    );
}

#[test]
fn event_buffer_stays_bounded_and_drains_cleanly() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);
    for i in 0..400u32 {
        assert!(session.edit_draft_text(ids[0], format!("Edit {i}").into_bytes()));
        assert!(session.commit_draft());
    }
    let drained = session.drain_events();
    assert_eq!(drained.len(), 256);
    assert!(matches!(
        drained.last(),
        Some(SessionEvent::DocumentChanged { .. })
    ));
    assert!(session.drain_events().is_empty());
}

#[test]
fn every_edit_marks_its_lines_changed_unless_the_command_keeps_their_marks() {
    let mut session = DocumentSession::from_loaded(load_ass(sample_script()));
    let ids = line_ids(&session);
    let edit = |id: LineId, text: &'static [u8], revision: u64| {
        Command::new("Edit", revision, BTreeSet::from([id]), false, move |doc| {
            let Some(mut line) = doc.line(id).cloned() else {
                return false;
            };
            line.make_mut().text = text.to_vec();
            line.refresh_meta();
            doc.replace_line(line)
        })
    };
    let states = |session: &DocumentSession| -> Vec<ChangeState> {
        let lines = session.document().lines();
        lines.map(|line| session.change_state(line)).collect()
    };
    use ChangeState::{Modified, Saved, Unchanged};

    let revision = session.revision();
    session.run(edit(ids[0], b"new", revision)).expect("edit");
    let revision = session.revision();
    session
        .run_keeping_marks(edit(ids[1], b"moved", revision))
        .expect("edit that keeps marks");
    assert_eq!(states(&session), [Modified, Unchanged, Unchanged]);

    let snapshot = session.prepare_save().expect("save");
    session.mark_saved(snapshot.content);
    let copied = session.document().line(ids[0]).cloned().expect("line");
    let revision = session.revision();
    session
        .run(Command::new(
            "Duplicate",
            revision,
            BTreeSet::new(),
            false,
            |doc| doc.append_line(&copied).is_some() && doc.replace_line(copied),
        ))
        .expect("duplicate");
    assert_eq!(states(&session), [Saved, Unchanged, Unchanged, Modified]);
    session.undo();
    session.undo();
    session.undo();
    assert_eq!(states(&session), [Unchanged; 3]);
}
