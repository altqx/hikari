use hikari_ass::{
    KARA_FROM_KEY, KARA_SOURCE_KEY, SaveOptions, encode_ass, extradata_value, load_ass,
};
use hikari_automation::*;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_lua_protocol::{
    MacroDialogueLine, MacroInfoLine, MacroResult, MacroSnapshot, MacroStyleLine, MacroUndoStep,
};
use hikari_subtitle::{LineId, SharedLine};
use std::collections::{BTreeSet, HashSet};
use std::time::{Duration, Instant};

const SCRIPT: &str = "\
[Script Info]\n\
Title: macro\n\
ScriptType: v4.00+\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";

const STYLE_FORMAT: &str = "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n";

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn new_session() -> DocumentSession {
    DocumentSession::new(load_doc(SCRIPT), false)
}

fn save(session: &DocumentSession) -> String {
    save_doc(session.document())
}

fn save_doc(doc: &SubtitleDocument) -> String {
    let bytes = encode_ass(doc.parts(), SaveOptions::default());
    String::from_utf8(bytes).expect("utf-8 ASS")
}

fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn line_ids(doc: &SubtitleDocument) -> Vec<u64> {
    doc.lines().map(|l| l.id.0).collect()
}

fn unchanged(s: &MacroSnapshot) -> MacroResult {
    MacroResult {
        info: s.info.clone(),
        styles: s.styles.clone(),
        dialogues: s.dialogues.clone(),
        ..MacroResult::default()
    }
}

fn select(session: &mut DocumentSession, lines: &[LineId], active: Option<LineId>) {
    session.set_selection(Selection {
        active,
        selected: lines.iter().copied().collect(),
        anchor: None,
        extent: None,
    });
}

fn edit_line_text(
    session: &mut DocumentSession,
    id: LineId,
    text: &'static [u8],
) -> Result<(), CommandRefusal> {
    let rev = session.revision();
    let mut touches = BTreeSet::new();
    touches.insert(id);
    session.run(Command::new(b"Edit", rev, touches, true, move |doc| {
        let Some(existing) = doc.line(id).cloned() else {
            return false;
        };
        let mut updated = (*existing).clone();
        updated.text = text.to_vec();
        doc.replace_line(SharedLine::new(updated))
    }))
}

// parity: MacroTest.SnapshotListsInfoStylesAndDialogueWithLegacyIndices
#[test]
fn macro_snapshot_lists_info_styles_and_dialogue_with_legacy_indices() {
    let mut session = new_session();
    let (l2, l3) = (LineId(2), LineId(3));
    select(&mut session, &[l2, l3], Some(l3));
    let s = snapshot_for_macro(&mut session).unwrap();
    assert_eq!(s.revision, session.revision());
    assert_eq!(s.info.len(), 2);
    assert_eq!(
        s.info[0],
        MacroInfoLine {
            key: "Title".into(),
            value: "macro".into()
        }
    );
    assert_eq!(s.styles.len(), 1);
    assert_eq!(s.styles[0].fields[0], "Default");
    assert_eq!(s.dialogues.len(), 3);
    assert_eq!(s.dialogues[1].text, "two");
    assert_eq!(s.dialogues[1].start_ms, 3000);
    assert_eq!(
        s.dialogues[1].raw,
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two"
    );
    assert_eq!(s.selected, vec![5, 6]);
    assert_eq!(s.active, 6);
}

// parity: MacroTest.AllStagedEditsApplyAsOneUndoStep
#[test]
fn macro_all_staged_edits_apply_as_one_undo_step() {
    let mut session = new_session();
    let (l1, l3) = (LineId(1), LineId(3));
    let s = snapshot_for_macro(&mut session).unwrap();
    let steps = session.history_size();
    let mut r = unchanged(&s);
    r.dialogues[0].text = "{\\be1}one".into();
    r.dialogues.remove(1);
    let mut added = r.dialogues[0].clone();
    added.id = 0;
    added.text = "added".into();
    r.dialogues.push(added);
    r.dialogues.swap(0, 1);

    apply_macro_result(&mut session, &s, &r, "Blur", "").unwrap();
    assert_eq!(texts(&session), vec!["three", "{\\be1}one", "added"]);
    let ids = line_ids(session.document());
    assert_eq!(ids[0], l3.0);
    assert_eq!(ids[1], l1.0);
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["one", "two", "three"]);
    assert!(session.redo());
    assert_eq!(texts(&session), vec!["three", "{\\be1}one", "added"]);
}

// parity: MacroTest.UndoStepsApplyAsTheirOwnNamedSteps
#[test]
fn macro_undo_steps_apply_as_their_own_named_steps() {
    let mut session = new_session();
    let s = snapshot_for_macro(&mut session).unwrap();
    let steps = session.history_size();
    let mut r = unchanged(&s);
    let mut first = MacroUndoStep {
        description: "First".into(),
        info: r.info.clone(),
        styles: r.styles.clone(),
        dialogues: r.dialogues.clone(),
    };
    first.dialogues[0].text = "first".into();
    let mut added = first.dialogues[0].clone();
    added.id = 0;
    added.text = "added".into();
    first.dialogues.push(added);

    let mut same = first.clone();
    same.description = "Same again".into();

    let mut third = first.clone();
    third.description = "Third".into();
    third.dialogues[2].text = "third".into();

    r.undo_steps = vec![first, same, third.clone()];
    r.dialogues = third.dialogues;
    r.dialogues[1].text = "second".into();
    r.undo_description = "Last".into();

    apply_macro_result(&mut session, &s, &r, "Macro", "Agent: ").unwrap();
    assert_eq!(texts(&session), vec!["first", "second", "third", "added"]);
    assert_eq!(session.history_size(), steps + 3);
    let history = session.history_steps();
    assert_eq!(history[steps].name, b"Automation: Agent: First");
    assert_eq!(history[steps + 1].name, b"Automation: Agent: Third");
    assert_eq!(history[steps + 2].name, b"Automation: Agent: Last");
    let added_id = line_ids(session.document())[3];
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["first", "two", "third", "added"]);
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["first", "two", "three", "added"]);
    assert_eq!(line_ids(session.document())[3], added_id);
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["one", "two", "three"]);
}

// parity: MacroTest.InsertedLinesTakeTheStagedFieldsAndPosition
#[test]
fn macro_inserted_lines_take_the_staged_fields_and_position() {
    let mut session = new_session();
    let l1 = LineId(1);
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues.insert(
        0,
        MacroDialogueLine {
            comment: true,
            layer: 3,
            start_ms: 500,
            end_ms: 900,
            style: "Default".into(),
            actor: "Narrator".into(),
            margin_l: 12,
            effect: "fx".into(),
            text: "first".into(),
            ..MacroDialogueLine::default()
        },
    );
    apply_macro_result(&mut session, &s, &r, "Insert", "").unwrap();
    let lines: Vec<_> = session.document().lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].text, b"first");
    assert!(lines[0].comment);
    assert_eq!(lines[0].layer.value, 3);
    assert_eq!(lines[0].start.value.microseconds(), 500_000);
    assert_eq!(lines[0].end.value.microseconds(), 900_000);
    assert_eq!(lines[0].actor, b"Narrator");
    assert_eq!(lines[0].margin_left.value, 12);
    assert_eq!(lines[0].effect, b"fx");
    assert_eq!(lines[1].id, l1);
}

// parity: MacroTest.LinesAfterAReplacementKeepTheirPlaceAndIdentity
#[test]
fn macro_lines_after_a_replacement_keep_their_place_and_identity() {
    let mut session = new_session();
    let (l1, l3) = (LineId(1), LineId(3));
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    let mut fresh = vec![r.dialogues[1].clone(), r.dialogues[1].clone()];
    for (i, line) in fresh.iter_mut().enumerate() {
        line.id = 0;
        line.text = format!("two {}", i + 1);
    }
    r.dialogues.remove(1);
    r.dialogues.splice(1..1, fresh);
    apply_macro_result(&mut session, &s, &r, "Regenerate", "").unwrap();
    assert_eq!(texts(&session), vec!["one", "two 1", "two 2", "three"]);
    let ids = line_ids(session.document());
    assert_eq!(ids.first().copied(), Some(l1.0));
    assert_eq!(ids.last().copied(), Some(l3.0));
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["one", "two", "three"]);
}

// parity: MacroTest.AnUnchangedResultAddsNoStep
#[test]
fn macro_an_unchanged_result_adds_no_step() {
    let mut session = new_session();
    let s = snapshot_for_macro(&mut session).unwrap();
    let steps = session.history_size();
    apply_macro_result(&mut session, &s, &unchanged(&s), "Nothing", "").unwrap();
    assert_eq!(session.history_size(), steps);
}

// parity: MacroTest.AStaleResultChangesNothing
#[test]
fn macro_a_stale_result_changes_nothing() {
    let mut session = new_session();
    let l1 = LineId(1);
    let s = snapshot_for_macro(&mut session).unwrap();
    edit_line_text(&mut session, l1, b"meanwhile").unwrap();
    let mut r = unchanged(&s);
    r.dialogues[1].text = "late".into();
    let applied = apply_macro_result(&mut session, &s, &r, "Late", "");
    let err = applied.unwrap_err();
    assert_eq!(err.error, MacroApplyError::Refused);
    assert_eq!(err.refusal, Some(CommandRefusal::StaleRevision));
    assert_eq!(texts(&session), vec!["meanwhile", "two", "three"]);
    assert_eq!(
        apply_macro_result(&mut session, &s, &unchanged(&s), "Late", "")
            .unwrap_err()
            .refusal,
        Some(CommandRefusal::StaleRevision)
    );
}

// parity: MacroTest.AProtectedReferenceRefusesTheResult
#[test]
fn macro_a_protected_reference_refuses_the_result() {
    let mut reference = DocumentSession::new(load_doc(SCRIPT), true);
    let s = snapshot_for_macro(&mut reference).unwrap();
    let mut r = unchanged(&s);
    r.dialogues[0].text = "changed".into();
    let err = apply_macro_result(&mut reference, &s, &r, "Edit", "").unwrap_err();
    assert_eq!(err.refusal, Some(CommandRefusal::Protected));
    assert_eq!(texts(&reference), vec!["one", "two", "three"]);
}

// parity: MacroTest.APendingDraftIsCommittedBeforeTheSnapshot
#[test]
fn macro_a_pending_draft_is_committed_before_the_snapshot() {
    let mut session = new_session();
    let l2 = LineId(2);
    select(&mut session, &[l2], Some(l2));
    assert!(session.edit_draft_text(l2, b"typed".to_vec()));
    let steps = session.history_size();
    let s = snapshot_for_macro(&mut session).unwrap();
    assert!(session.draft_line().is_none());
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(s.dialogues[1].text, "typed");
    let mut r = unchanged(&s);
    r.dialogues[1].text.push('!');
    apply_macro_result(&mut session, &s, &r, "Bang", "").unwrap();
    assert!(session.undo());
    assert_eq!(texts(&session)[1], "typed");
    assert!(session.undo());
    assert_eq!(texts(&session)[1], "two");
}

// parity: MacroTest.TheTargetIsReadOnlyWhileTheMacroRuns
#[test]
fn macro_the_target_is_read_only_while_the_macro_runs() {
    let mut session = new_session();
    let (l1, l3) = (LineId(1), LineId(3));
    let s = snapshot_for_macro(&mut session).unwrap();
    session.set_read_only(true);
    assert!(!session.edit_draft_text(l1, b"typed".to_vec()));
    assert_eq!(
        edit_line_text(&mut session, l1, b"x").unwrap_err(),
        CommandRefusal::ReadOnly
    );
    select(&mut session, &[l3], Some(l3));
    assert_eq!(session.selection().active, Some(l3));
    session.set_read_only(false);
    let mut r = unchanged(&s);
    r.dialogues[0].text = "done".into();
    apply_macro_result(&mut session, &s, &r, "Edit", "").unwrap();
}

// parity: MacroTest.StyleAndInfoEditsApplyWithTheLinesAsOneStep
#[test]
fn macro_style_and_info_edits_apply_with_the_lines_as_one_step() {
    let mut session = new_session();
    let s = snapshot_for_macro(&mut session).unwrap();
    let steps = session.history_size();
    let mut r = unchanged(&s);
    r.styles[0].fields[1] = "Times".into();
    r.styles.push(MacroStyleLine {
        fields: [
            "Sign",
            "Arial",
            "30",
            "&H00FFFFFF",
            "&H000000FF",
            "&H00000000",
            "&H00000000",
            "0",
            "0",
            "0",
            "0",
            "100",
            "100",
            "0",
            "0",
            "1",
            "2",
            "2",
            "8",
            "10",
            "10",
            "10",
            "1",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect(),
    });
    r.info[0].value = "renamed".into();
    r.info.push(MacroInfoLine {
        key: "PlayResX".into(),
        value: "640".into(),
    });
    r.dialogues[0].text = "changed".into();

    apply_macro_result(&mut session, &s, &r, "Header", "").unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(texts(&session)[0], "changed");
    let expected = format!(
        "[Script Info]\n\
         Title: renamed\n\
         ScriptType: v4.00+\n\
         PlayResX: 640\n\
         \n\
         [V4+ Styles]\n\
         {STYLE_FORMAT}\
         Style: Default,Times,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
         Style: Sign,Arial,30,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n\
         \n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,changed\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n"
    );
    assert_eq!(save(&session), expected);
    assert!(session.undo());
    assert_eq!(save(&session), SCRIPT);
    assert!(session.redo());
    assert_eq!(
        session.document().script_info(b"PlayResX"),
        Some(b"640".as_slice())
    );
}

// parity: MacroTest.InfoAndStyleDeletionsKeepTheRest
#[test]
fn macro_info_and_style_deletions_keep_the_rest() {
    let two_styles = "\
[Script Info]\n\
; a comment\n\
Title: macro\n\
ScriptType: v4.00+\n\
WrapStyle:0\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize\n\
Style: A,Arial,20\n\
Style: B,Arial,  30\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,A,,0,0,0,,one\n";
    let mut other = DocumentSession::new(load_doc(two_styles), false);
    let s = snapshot_for_macro(&mut other).unwrap();
    assert_eq!(s.info.len(), 3);
    let mut r = unchanged(&s);
    r.info.remove(1);
    r.styles.swap(0, 1);
    apply_macro_result(&mut other, &s, &r, "Delete", "").unwrap();
    assert_eq!(
        save(&other),
        "[Script Info]\n\
         ; a comment\n\
         Title: macro\n\
         WrapStyle:0\n\
         \n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize\n\
         Style: B,Arial,  30\n\
         Style: A,Arial,20\n\
         \n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,A,,0,0,0,,one\n"
    );
}

// parity: MacroTest.StaleHeaderChangesAreRefused
#[test]
fn macro_stale_header_changes_are_refused() {
    let mut session = new_session();
    let l1 = LineId(1);
    let s = snapshot_for_macro(&mut session).unwrap();
    edit_line_text(&mut session, l1, b"x").unwrap();
    let mut r = unchanged(&s);
    r.info[0].value = "renamed".into();
    let err = apply_macro_result(&mut session, &s, &r, "Info", "").unwrap_err();
    assert_eq!(err.refusal, Some(CommandRefusal::StaleRevision));
    assert_eq!(
        session.document().script_info(b"Title"),
        Some(b"macro".as_slice())
    );
}

// parity: MacroTest.ReturnedRowsCountTheHeaderTheMacroLeft
#[test]
fn macro_returned_rows_count_the_header_the_macro_left() {
    let mut session = new_session();
    let (l1, l2) = (LineId(1), LineId(2));
    select(&mut session, &[l1], Some(l1));
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.info.push(MacroInfoLine {
        key: "PlayResY".into(),
        value: "360".into(),
    });
    r.selected = Some(vec![6]);
    apply_macro_result(&mut session, &s, &r, "Rows", "").unwrap();
    assert_eq!(session.selection().selected, BTreeSet::from([l2]));
    assert_eq!(session.selection().active, Some(l2));
}

// parity: MacroTest.ReturnedSelectionFollowsTheLegacyRules
#[test]
fn macro_returned_selection_follows_the_legacy_rules() {
    let mut session = new_session();
    let (l1, l2, l3) = (LineId(1), LineId(2), LineId(3));
    select(&mut session, &[l1], Some(l1));

    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.selected = Some(vec![5, 6]);
    apply_macro_result(&mut session, &s, &r, "Select", "").unwrap();
    assert_eq!(session.selection().selected, BTreeSet::from([l2, l3]));
    assert_eq!(session.selection().active, Some(l2));

    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.selected = Some(vec![4, 5]);
    r.active = Some(6);
    apply_macro_result(&mut session, &s, &r, "Select", "").unwrap();
    assert_eq!(session.selection().selected, BTreeSet::from([l1, l2]));
    assert_eq!(session.selection().active, Some(l3));

    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.selected = Some(vec![6, 2, 4]);
    r.active = Some(99);
    apply_macro_result(&mut session, &s, &r, "Select", "").unwrap();
    assert_eq!(session.selection().selected, BTreeSet::from([l3]));
    assert_eq!(session.selection().active, Some(l3));

    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues.remove(0);
    r.selected = Some(vec![4]);
    apply_macro_result(&mut session, &s, &r, "Select", "").unwrap();
    assert_eq!(session.selection().selected, BTreeSet::from([l2]));
    assert_eq!(session.selection().active, Some(l2));
}

// parity: MacroTest.AResultThatFailedValidationChangesNothing
#[test]
fn macro_a_result_that_failed_validation_changes_nothing() {
    let mut session = new_session();
    let steps = session.history_size();
    let dirty = session.is_dirty();
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues[0].text = "should not apply".into();
    r.valid = false;
    let err = apply_macro_result(&mut session, &s, &r, "Invalid", "").unwrap_err();
    assert_eq!(err.refusal, Some(CommandRefusal::Invalid));
    assert_eq!(save(&session), SCRIPT);
    assert_eq!(session.history_size(), steps);
    assert_eq!(session.is_dirty(), dirty);
}

// parity: MacroTest.GeneratedLinesAreMarkedInTheRunsUndoStep
#[test]
fn macro_generated_lines_are_marked_in_the_runs_undo_step() {
    let mut session = new_session();
    let l1 = LineId(1);
    let loaded = save(&session);
    let steps = session.history_size();
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    let mut made = s.dialogues[0].clone();
    made.id = 0;
    made.generated_from = l1.0;
    made.effect = "fx".into();
    made.text = "made".into();
    made.extra = vec![("_hikari_kara_source".into(), "1;copiedxx".into())];
    r.dialogues.insert(1, made);

    apply_macro_result(&mut session, &s, &r, "Apply karaoke template", "").unwrap();
    assert_eq!(session.history_size(), steps + 1);
    let lines: Vec<_> = session.document().lines().collect();
    assert_eq!(lines.len(), 4);
    let token = extradata_value(&lines[0].extra, KARA_SOURCE_KEY).expect("source token");
    assert_eq!(extradata_value(&lines[1].extra, KARA_FROM_KEY), Some(token));
    assert!(extradata_value(&lines[1].extra, KARA_SOURCE_KEY).is_none());
    let reopened = load_doc(&save(&session));
    let reopened_lines: Vec<_> = reopened.lines().collect();
    assert_eq!(reopened_lines[1].generated_from, reopened_lines[0].id);
    assert!(session.undo());
    assert_eq!(save(&session), loaded);
}

// parity: MacroExtradata.ScriptsReadAndWriteLineExtraAsOneUndoStep
#[test]
fn macro_extradata_scripts_read_and_write_line_extra_as_one_undo_step() {
    let mut session = DocumentSession::new(
        load_doc(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0=1}one\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
             \n[Aegisub Extradata]\nData: 0,k,efirst\nData: 1,k,esecond\n",
        ),
        false,
    );
    let loaded = save(&session);
    let s = snapshot_for_macro(&mut session).unwrap();
    assert_eq!(s.dialogues[0].extra, vec![("k".into(), "second".into())]);
    assert_eq!(s.dialogues[0].text, "one");
    assert!(s.dialogues[1].extra.is_empty());
    apply_macro_result(&mut session, &s, &unchanged(&s), "Nothing", "").unwrap();
    assert_eq!(save(&session), loaded);

    let steps = session.history_size();
    let mut r = unchanged(&s);
    r.dialogues[1].extra = vec![("_aegi_folddata".into(), "0;0;1".into())];
    apply_macro_result(&mut session, &s, &r, "Fold", "").unwrap();
    assert_eq!(session.history_size(), steps + 1);
    let folded = save(&session);
    assert!(folded.contains(",,{=0=1}one\n"), "{folded}");
    assert!(folded.contains(",,{=2}two\n"), "{folded}");
    assert!(
        folded.contains("Data: 1,k,esecond\nData: 2,_aegi_folddata,e0;0;1\n"),
        "{folded}"
    );
    let s2 = snapshot_for_macro(&mut session).unwrap();
    assert_eq!(
        s2.dialogues[1].extra,
        vec![("_aegi_folddata".into(), "0;0;1".into())]
    );
    assert!(session.undo());
    assert_eq!(save(&session), loaded);
    assert!(session.redo());
    assert_eq!(save(&session), folded);
}

const BIG_LINES: usize = 20_000;

fn big_script(count: usize) -> String {
    let header_end = SCRIPT.find("Dialogue:").unwrap();
    let mut text = String::with_capacity(header_end + count * 64);
    text.push_str(&SCRIPT[..header_end]);
    for i in 0..count {
        text.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line {i}\n"
        ));
    }
    text
}

fn fresh(text: String) -> MacroDialogueLine {
    MacroDialogueLine {
        style: "Default".into(),
        text,
        ..MacroDialogueLine::default()
    }
}

fn time_middle_edit(lines: usize, fastest_snapshot: &mut Duration, fastest_edit: &mut Duration) {
    let mut session = DocumentSession::new(load_doc(&big_script(lines)), false);
    let started = Instant::now();
    let s = snapshot_for_macro(&mut session).unwrap();
    let snapshotted = Instant::now();
    let mut r = unchanged(&s);
    r.dialogues[lines / 2].text = "edited".into();
    let editing = Instant::now();
    apply_macro_result(&mut session, &s, &r, "Edit", "").unwrap();
    let edited = Instant::now();
    *fastest_snapshot = (*fastest_snapshot).min(snapshotted - started);
    *fastest_edit = (*fastest_edit).min(edited - editing);
}

// parity: BigMacroTest.OneEditAppliesInLinearTime
#[test]
fn big_macro_one_edit_applies_in_linear_time() {
    let (mut small_snap, mut small_edit) = (Duration::MAX, Duration::MAX);
    let (mut large_snap, mut large_edit) = (Duration::MAX, Duration::MAX);
    for _ in 0..5 {
        time_middle_edit(BIG_LINES / 4, &mut small_snap, &mut small_edit);
        time_middle_edit(BIG_LINES * 2, &mut large_snap, &mut large_edit);
    }
    let edit_ratio = large_edit.as_nanos() as f64 / small_edit.as_nanos().max(1) as f64;
    let snap_ratio = large_snap.as_nanos() as f64 / small_snap.as_nanos().max(1) as f64;
    assert!(
        edit_ratio < 4.0 * snap_ratio,
        "8x lines took {edit_ratio:.2}x to edit and {snap_ratio:.2}x to snapshot"
    );

    let mut session = DocumentSession::new(load_doc(&big_script(BIG_LINES)), false);
    let original = save(&session);
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues[BIG_LINES / 2].text = "edited".into();
    apply_macro_result(&mut session, &s, &r, "Edit", "").unwrap();
    let after = texts(&session);
    assert_eq!(after[BIG_LINES / 2], "edited");
    assert_eq!(
        after[BIG_LINES / 2 + 1],
        format!("line {}", BIG_LINES / 2 + 1)
    );
    assert!(session.undo());
    assert_eq!(save(&session), original);
}

// parity: BigMacroTest.InsertsKeepTheLinesAroundThem
#[test]
fn big_macro_inserts_keep_the_lines_around_them() {
    let mut session = DocumentSession::new(load_doc(&big_script(BIG_LINES)), false);
    let original = save(&session);
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut staged = Vec::with_capacity(s.dialogues.len() + BIG_LINES / 2);
    for d in &s.dialogues {
        staged.push(d.clone());
        if d.id % 2 == 0 {
            staged.push(fresh(format!("after {}", d.text)));
        }
    }
    let mut r = unchanged(&s);
    r.dialogues = staged.clone();
    apply_macro_result(&mut session, &s, &r, "Insert", "").unwrap();
    let lines: Vec<_> = session.document().lines().collect();
    assert_eq!(lines.len(), staged.len());
    let mut added = HashSet::new();
    for (i, line) in lines.iter().enumerate() {
        assert_eq!(String::from_utf8_lossy(&line.text), staged[i].text);
        if staged[i].id != 0 {
            assert_eq!(line.id.0, staged[i].id);
        } else {
            assert!(line.id.0 > BIG_LINES as u64 && added.insert(line.id.0));
        }
    }
    assert_eq!(added.len(), BIG_LINES / 2);
    assert!(session.undo());
    assert_eq!(save(&session), original);
}

// parity: BigMacroTest.DeletesKeepTheRestInOrder
#[test]
fn big_macro_deletes_keep_the_rest_in_order() {
    let mut session = DocumentSession::new(load_doc(&big_script(BIG_LINES)), false);
    let original = save(&session);
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues.retain(|d| d.id % 3 != 0);
    apply_macro_result(&mut session, &s, &r, "Delete", "").unwrap();
    let expected: Vec<u64> = r.dialogues.iter().map(|d| d.id).collect();
    assert_eq!(line_ids(session.document()), expected);
    assert!(session.undo());
    assert_eq!(save(&session), original);
}

// parity: BigMacroTest.AReversalKeepsEveryIdentity
#[test]
fn big_macro_a_reversal_keeps_every_identity() {
    let mut session = DocumentSession::new(load_doc(&big_script(BIG_LINES)), false);
    let original = save(&session);
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues.reverse();
    let start = Instant::now();
    apply_macro_result(&mut session, &s, &r, "Reverse", "").unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    let expected: Vec<u64> = r.dialogues.iter().map(|d| d.id).collect();
    assert_eq!(line_ids(session.document()), expected);
    assert_eq!(texts(&session)[0], format!("line {}", BIG_LINES - 1));
    assert!(session.undo());
    assert_eq!(save(&session), original);
}

const SPLIT_EVENTS: &str = "\
[Script Info]\n\
ScriptType: v4.00+\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
; a note\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n\
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,c\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,d\n\
; another\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,e\n";

fn place_line_by_line(doc: &mut SubtitleDocument, snapshot: &MacroSnapshot, result: &MacroResult) {
    let kept: HashSet<u64> = result.dialogues.iter().map(|d| d.id).collect();
    for d in &snapshot.dialogues {
        if !kept.contains(&d.id) {
            assert!(doc.remove_line(LineId(d.id)));
        }
    }
    let mut previous: Option<LineId> = None;
    for d in &result.dialogues {
        let mut id = LineId(d.id);
        if d.id != 0 {
            let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
            let at = ids.iter().position(|&x| x == id).unwrap();
            let target = match previous {
                Some(prev) => ids.iter().position(|&x| x == prev).unwrap() + 1,
                None => 0,
            };
            if at != target {
                let before = ids.get(target).copied();
                assert!(doc.move_line(id, before));
            }
        } else {
            let line = SharedLine::new(line_of_macro(d));
            let first = doc.lines().next().map(|l| l.id);
            let added = match previous {
                Some(prev) => doc.insert_line_after(prev, &line),
                None => match first {
                    Some(f) => doc.insert_line_before(f, &line),
                    None => doc.append_line(&line),
                },
            };
            id = added.expect("inserted");
        }
        previous = Some(id);
    }
}

fn placements(doc: &SubtitleDocument) -> Vec<(u64, usize)> {
    doc.lines().map(|l| (l.id.0, l.span.offset)).collect()
}

// parity: MacroPlacement.MatchesTheOneByOnePlacementAcrossSectionsAndNotes
#[test]
fn macro_placement_matches_the_one_by_one_placement_across_sections_and_notes() {
    for case in [
        "edcba", "1ca2be", "12", "e1abcd", "ab12cde3", "bacde", "a", "", "dea1bc",
    ] {
        let mut session = DocumentSession::new(load_doc(SPLIT_EVENTS), false);
        let s = snapshot_for_macro(&mut session).unwrap();
        let mut reference = session.document().clone();
        let mut r = unchanged(&s);
        r.dialogues.clear();
        for ch in case.chars() {
            if ch >= 'a' {
                let idx = (ch as usize) - ('a' as usize);
                r.dialogues.push(s.dialogues[idx].clone());
            } else {
                r.dialogues.push(fresh(ch.to_string()));
            }
        }
        place_line_by_line(&mut reference, &s, &r);
        apply_macro_result(&mut session, &s, &r, "Place", "").unwrap();
        assert_eq!(save(&session), save_doc(&reference), "case {case}");
        assert_eq!(
            placements(session.document()),
            placements(&reference),
            "case {case}"
        );
    }
}
