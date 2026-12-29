use hikari_ass::{
    KARA_FROM_KEY, KARA_SOURCE_KEY, SaveOptions, encode_ass, extradata_value, load_ass,
};
use hikari_automation::*;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_lua_protocol::{
    MacroDialogueLine, MacroInfoLine, MacroResult, MacroSnapshot, MacroStyleLine, MacroUndoStep,
};
use hikari_subtitle::{LineId, SharedLine, decode_styles};
use std::collections::BTreeSet;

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

#[test]
fn macro_lines_before_the_start_begin_at_zero_and_keep_their_times_when_reopened() {
    let mut session = new_session();
    let s = snapshot_for_macro(&mut session).unwrap();
    let mut r = unchanged(&s);
    r.dialogues[0].start_ms = -300;
    r.dialogues[0].end_ms = 1300;
    apply_macro_result(&mut session, &s, &r, "Lead in", "").unwrap();

    let times = |doc: &SubtitleDocument| -> Vec<(i64, i64)> {
        doc.lines()
            .map(|l| (l.start.value.microseconds(), l.end.value.microseconds()))
            .collect()
    };
    assert_eq!(times(session.document())[0], (0, 1_300_000));
    assert_eq!(times(&load_doc(&save(&session))), times(session.document()));
}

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

#[test]
fn macro_values_stay_in_their_own_column_when_the_file_is_reopened() {
    let mut session = new_session();
    let s = snapshot_for_macro(&mut session).unwrap();
    let steps = session.history_size();
    let mut r = unchanged(&s);
    r.info[0].value = "One\nPlayResX: 1".into();
    r.styles[0].fields[1] = "Arial, Sans\nX".into();
    r.dialogues[0].text = "Hello\r\nWorld".into();
    r.dialogues[0].actor = "Smith, Ann\nB".into();
    let mut added = r.dialogues[1].clone();
    added.id = 0;
    added.effect = "Banner,20".into();
    added.text = "x\nDialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,forged".into();
    r.dialogues.push(added);
    r.undo_steps = vec![MacroUndoStep {
        description: "First".into(),
        info: r.info.clone(),
        styles: r.styles.clone(),
        dialogues: r.dialogues.clone(),
    }];

    apply_macro_result(&mut session, &s, &r, "Macro", "").unwrap();
    assert_eq!(session.history_size(), steps + 1);
    let reopened = load_doc(&save(&session));
    let lines: Vec<_> = reopened.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0].text, b"Hello\\NWorld");
    assert_eq!(lines[0].actor, b"Smith; Ann B");
    assert_eq!(lines[3].effect, b"Banner;20");
    assert_eq!(
        reopened.script_info(b"Title"),
        Some(b"One PlayResX: 1".as_slice())
    );
    let styles = decode_styles(&reopened);
    assert_eq!(styles.len(), 1);
    assert_eq!(styles[0].fontname, b"Arial; Sans X");
    assert_eq!(styles[0].fontsize, b"20");
}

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
    let token = extradata_value(lines[0].extra(), KARA_SOURCE_KEY).expect("source token");
    assert_eq!(
        extradata_value(lines[1].extra(), KARA_FROM_KEY),
        Some(token)
    );
    assert!(extradata_value(lines[1].extra(), KARA_SOURCE_KEY).is_none());
    let reopened = load_doc(&save(&session));
    let reopened_lines: Vec<_> = reopened.lines().collect();
    assert_eq!(reopened_lines[1].generated_from(), reopened_lines[0].id);
    assert!(session.undo());
    assert_eq!(save(&session), loaded);
}
