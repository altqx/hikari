#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    PasteConversion, TranslationMove, column, copy_columns, copy_rows, copy_rows_extradata,
    decode_styles, move_translation, paste_columns, paste_rows, paste_translation,
    turn_off_translation_mode,
};
use hikari_subtitle::{Extradata, GroupMarker, LineId, LineVisibility};

fn load(text: &str) -> SubtitleDocument {
    common::load(text)
}

const THREE: &str = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 2,0:00:05.00,0:00:06.00,Sign,B,7,0,0,fx,b
Dialogue: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c
";

const TL_SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,C
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,D
";

fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

fn select_all(session: &mut DocumentSession) {
    let all: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let first = all[0];
    select(session, &all, first);
}

fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn tl_texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| {
            format!(
                "{}/{}",
                String::from_utf8_lossy(&l.text),
                String::from_utf8_lossy(&l.translation)
            )
        })
        .collect()
}

fn saved(session: &DocumentSession) -> String {
    String::from_utf8(common::encode(session.document())).expect("valid utf8")
}

// parity: GridClipboardTest.CopyTakesEverySelectedLineInDocumentOrder
#[test]
fn copy_takes_every_selected_line_in_document_order() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, c) = (LineId(1), LineId(3));
    select(&mut session, &[c, a], c);
    assert_eq!(
        copy_rows(&session),
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\r\n\
          Dialogue: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c\r\n"
    );
    assert_eq!(copy_columns(&session, column::TEXT, &[]), b"a\r\nc\r\n");
}

// parity: GridClipboardTest.PasteGoesBeforeTheFirstSelectedLineAsOneStep
#[test]
fn paste_goes_before_the_first_selected_line_as_one_step() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (b, c) = (LineId(2), LineId(3));
    select(&mut session, &[c, b], c);
    let steps = session.history_size();
    paste_rows(
        &mut session,
        b"Dialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,x\r\n\
          Dialogue: 0,0:00:11.00,0:00:12.00,Default,,0,0,0,,y\r\n",
        None,
        &PasteConversion::default(),
        &[],
    )
    .expect("paste rows");
    assert_eq!(texts(&session), vec!["a", "x", "y", "b", "c"]);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Pasting lines"
    );
    let id1 = common::line_at(session.document(), 1).id;
    let id2 = common::line_at(session.document(), 2).id;
    assert_eq!(session.selection().active, Some(id1));
    assert_eq!(session.selection().selected, BTreeSet::from([id1, id2]));
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
}

// parity: GridClipboardTest.NothingToPasteChangesNothing
#[test]
fn nothing_to_paste_changes_nothing() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    let steps = session.history_size();
    assert!(
        paste_rows(
            &mut session,
            b"\r\n\r\n",
            None,
            &PasteConversion::default(),
            &[]
        )
        .is_ok()
    );
    assert_eq!(session.history_size(), steps);
    session.set_selection(Selection::default());
    assert!(
        paste_rows(
            &mut session,
            b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x",
            None,
            &PasteConversion::default(),
            &[]
        )
        .is_err()
    );
}

// parity: GridClipboardTest.HiddenSelectedLinesAreNotThePastePosition
#[test]
fn hidden_selected_lines_are_not_the_paste_position() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, c) = (LineId(1), LineId(3));
    select(&mut session, &[a, c], a);
    let vis = |id: LineId| id != a;
    paste_rows(
        &mut session,
        b"plain",
        Some(&vis),
        &PasteConversion::default(),
        &[],
    )
    .expect("paste");
    assert_eq!(texts(&session), vec!["a", "b", "plain", "c"]);
}

// parity: GridClipboardTest.PastedLinesJoinTheGroupTheyLandIn
#[test]
fn pasted_lines_join_the_group_they_land_in() {
    let mut grouped = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_description],0,0,0,,group\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened],0,0,0,,member\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[hidden],0,0,0,,hidden\n",
        ),
        false,
    );
    let member = common::line_at(grouped.document(), 1).id;
    select(&mut grouped, &[member], member);
    paste_rows(&mut grouped, b"x", None, &PasteConversion::default(), &[]).expect("paste x");
    assert_eq!(
        common::line_at(grouped.document(), 1).group,
        GroupMarker::Opened
    );
    let hidden_line = common::line_at(grouped.document(), 3).id;
    select(&mut grouped, &[hidden_line], hidden_line);
    paste_rows(&mut grouped, b"y", None, &PasteConversion::default(), &[]).expect("paste y");
    assert_eq!(
        common::line_at(grouped.document(), 3).visibility,
        LineVisibility::Hidden
    );
    assert_eq!(
        common::line_at(grouped.document(), 3).group,
        GroupMarker::None
    );
}

// parity: GridClipboardTest.PastedGroupsAreRebasedToTheDepthTheyLandAt
#[test]
fn pasted_groups_are_rebased_to_the_depth_they_land_at() {
    let mut grouped = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_description],0,0,0,,S\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened],0,0,0,,member\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,after\n",
        ),
        false,
    );
    let inner_group =
        b"Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_opened][tree_description],0,0,0,,C\r\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened][tree_closed],0,0,0,,c\r\n";
    let markers = |s: &DocumentSession, row: usize| {
        let l = common::line_at(s.document(), row);
        let mut out = l.outer_groups.clone();
        out.push(l.group);
        out
    };
    let after = common::line_at(grouped.document(), 2).id;
    select(&mut grouped, &[after], after);
    paste_rows(
        &mut grouped,
        inner_group,
        None,
        &PasteConversion::default(),
        &[],
    )
    .expect("paste top");
    assert_eq!(markers(&grouped, 2), vec![GroupMarker::Description]);
    assert_eq!(markers(&grouped, 3), vec![GroupMarker::Closed]);
    assert!(grouped.undo());
    let member = common::line_at(grouped.document(), 1).id;
    select(&mut grouped, &[member], member);
    paste_rows(
        &mut grouped,
        inner_group,
        None,
        &PasteConversion::default(),
        &[],
    )
    .expect("paste nested");
    assert_eq!(
        markers(&grouped, 1),
        vec![GroupMarker::Opened, GroupMarker::Description]
    );
    assert_eq!(
        markers(&grouped, 2),
        vec![GroupMarker::Opened, GroupMarker::Closed]
    );
    assert_eq!(
        common::line_at(grouped.document(), 2).visibility,
        LineVisibility::Hidden
    );
    assert!(grouped.last_group_break().is_empty());
}

// parity: GridClipboardTest.PasteColumnsFillsTheSelectedLinesInOrder
#[test]
fn paste_columns_fills_the_selected_lines_in_order() {
    let mut session = DocumentSession::new(load(THREE), false);
    let (a, c) = (LineId(1), LineId(3));
    select(&mut session, &[a, c], c);
    let steps = session.history_size();
    paste_columns(
        &mut session,
        b"Dialogue: 4,0:00:20.00,0:00:21.00,Other,Z,1,1,1,e,first\r\n\
          Dialogue: 5,0:00:30.00,0:00:31.00,Other,Z,1,1,1,e,second\r\n\
          Dialogue: 6,0:00:40.00,0:00:41.00,Other,Z,1,1,1,e,ignored\r\n",
        column::TEXT | column::START,
        None,
        &PasteConversion::default(),
        &[],
    )
    .expect("paste columns");
    assert_eq!(texts(&session), vec!["first", "b", "second"]);
    let l0 = common::line_at(session.document(), 0);
    assert_eq!(l0.start.value.microseconds(), 20_000_000);
    assert_eq!(l0.end.value.microseconds(), 2_000_000);
    assert_eq!(l0.layer.value, 0);
    assert_eq!(l0.style, b"Default");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Pasting columns"
    );
    assert_eq!(session.selection().selected, BTreeSet::from([a, c]));
    assert_eq!(session.selection().active, Some(a));
    assert!(session.undo());
    assert_eq!(texts(&session), vec!["a", "b", "c"]);
}

// parity: GridClipboardTest.CommandsAreRefusedOnAReadOnlyTarget
#[test]
fn clipboard_commands_are_refused_on_a_read_only_target() {
    let mut session = DocumentSession::new(load(THREE), false);
    let b = LineId(2);
    select(&mut session, &[b], b);
    session.set_read_only(true);
    assert_eq!(
        paste_rows(&mut session, b"x", None, &PasteConversion::default(), &[]).unwrap_err(),
        CommandRefusal::ReadOnly
    );
    assert_eq!(
        paste_columns(
            &mut session,
            b"x",
            column::TEXT,
            None,
            &PasteConversion::default(),
            &[]
        )
        .unwrap_err(),
        CommandRefusal::ReadOnly
    );
    assert!(!copy_rows(&session).is_empty());
}

// parity: GridClipboardExtradata.PastedRowsTakeTheCopiedValuesIntoAnotherDocument
#[test]
fn pasted_rows_take_the_copied_values_into_another_document() {
    let mut from = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=1}a\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n\
         \n[Aegisub Extradata]\nData: 1,k,ea#2Cb\n",
        ),
        false,
    );
    let l0 = common::line_at(from.document(), 0).id;
    let l1 = common::line_at(from.document(), 1).id;
    select(&mut from, &[l0, l1], l0);
    let rows = copy_rows(&from);
    let extradata = copy_rows_extradata(&from);
    select(&mut from, &[l1], l1);
    assert!(copy_rows_extradata(&from).is_empty());

    let mut to = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{=1}c\n\
         \n[Aegisub Extradata]\nData: 1,other,ex\n",
        ),
        false,
    );
    let c = common::line_at(to.document(), 0).id;
    select(&mut to, &[c], c);
    paste_rows(
        &mut to,
        &rows,
        None,
        &PasteConversion::default(),
        &extradata,
    )
    .expect("paste with extradata");
    assert_eq!(common::line_count(to.document()), 3);
    assert_eq!(common::line_at(to.document(), 0).text, b"a");
    assert_eq!(
        common::line_at(to.document(), 0).extra,
        vec![Extradata {
            key: b"k".to_vec(),
            value: b"a,b".to_vec(),
        }]
    );
    assert!(common::line_at(to.document(), 1).extra.is_empty());
    assert_eq!(
        common::line_at(to.document(), 2).extra,
        vec![Extradata {
            key: b"other".to_vec(),
            value: b"x".to_vec(),
        }]
    );

    assert!(to.undo());
    select(&mut to, &[c], c);
    paste_rows(&mut to, &rows, None, &PasteConversion::default(), b"k:v\n")
        .expect("paste with mismatched extradata count");
    assert_eq!(common::line_count(to.document()), 3);
    assert!(common::line_at(to.document(), 0).extra.is_empty());
}

// parity: GridClipboardTags.CopyTakesTheStartBlockOrItsNamedTagsAsTheText
#[test]
fn copy_takes_the_start_block_or_its_named_tags_as_the_text() {
    let mut session = DocumentSession::new(
        load(
            "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\blur1\\clip(0,0,5,5)\\bord2\\i1}a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\t(\\blur9)\\3c&H00FF00&}c\n",
        ),
        false,
    );
    select_all(&mut session);
    assert_eq!(
        copy_columns(&session, column::START_BLOCK, &[]),
        b"{\\blur1\\clip(0,0,5,5)\\bord2\\i1}\r\n{}\r\n{\\t(\\blur9)\\3c&H00FF00&}\r\n"
    );
    let names = vec![b"blur".to_vec(), b"3c".to_vec()];
    assert_eq!(
        copy_columns(&session, column::CLIP | column::NAMED_TAGS, &names),
        b"{\\clip(0,0,5,5)\\blur1}\r\n{}\r\n{\\3c&H00FF00&}\r\n"
    );
    assert_eq!(
        copy_columns(&session, column::TEXT | column::START_BLOCK, &[]),
        b"{\\blur1\\clip(0,0,5,5)\\bord2\\i1}a\r\nb\r\n{\\t(\\blur9)\\3c&H00FF00&}c\r\n"
    );
}

// parity: GridClipboardTags.PasteReplacesTheStartBlockOrTheSameTags
#[test]
fn paste_replaces_the_start_block_or_the_same_tags() {
    let targets = "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\blur3\\fs20}x\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}y\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}z\n";
    let copied = b"{\\clip(0,0,5,5)\\blur1}\r\n{}\r\n{\\3c&H00FF00&}\r\n";

    {
        let mut session = DocumentSession::new(load(targets), false);
        select_all(&mut session);
        let names = vec![b"blur".to_vec(), b"3c".to_vec()];
        let steps = session.history_size();
        paste_columns(
            &mut session,
            copied,
            column::CLIP | column::NAMED_TAGS,
            None,
            &PasteConversion::default(),
            &names,
        )
        .expect("paste named tags");
        assert_eq!(
            texts(&session),
            vec![
                "{\\blur1\\fs20\\clip(0,0,5,5)}x",
                "{\\i1}y",
                "{\\an8\\3c&H00FF00&}z",
            ]
        );
        assert_eq!(session.history_size(), steps + 1);
    }
    {
        let mut session = DocumentSession::new(load(targets), false);
        select_all(&mut session);
        paste_columns(
            &mut session,
            copied,
            column::START_BLOCK,
            None,
            &PasteConversion::default(),
            &[],
        )
        .expect("paste start block");
        assert_eq!(
            texts(&session),
            vec!["{\\clip(0,0,5,5)\\blur1}x", "y", "{\\3c&H00FF00&}z",]
        );
    }
}

// parity: PasteTranslation.FillsShownLinesThenAppendsAndTurnsOnTranslationMode
#[test]
fn fills_shown_lines_then_appends_and_turns_on_translation_mode() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    let steps = session.history_size();
    paste_translation(
        &mut session,
        b"one\ntwo\n\nthree\nfour\nfive\n",
        b"txt",
        None,
        &PasteConversion::default(),
    )
    .expect("paste translation");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Pasting translation"
    );
    assert_eq!(
        tl_texts(&session),
        vec!["A/one", "B/two", "C/three", "D/four", "/five"]
    );
    let appended = common::line_at(session.document(), 4);
    assert_eq!(appended.start.value.microseconds(), 0);
    assert_eq!(appended.end.value.microseconds(), 0);
    assert_eq!(appended.style, b"Default");
    let d = session.document();
    assert_eq!(d.script_info(b"TLMode"), Some(b"Yes".as_slice()));
    assert_eq!(d.script_info(b"TLMode Style"), Some(b"TLmode".as_slice()));
    assert_eq!(d.script_info(b"TLMode Showtl"), Some(b"Yes".as_slice()));
    let styles = decode_styles(d);
    assert_eq!(styles.len(), 2);
    assert_eq!(styles[1].name, b"TLmode");
    assert_eq!(styles[1].alignment, b"8");
    let file = saved(&session);
    assert!(
        file.contains(
            "ScriptType: v4.00+\nTLMode Style: TLmode\nTLMode: Yes\nTLMode Showtl: Yes\n\n"
        ),
        "{file}"
    );
    assert!(
        file.contains(
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
             Style: TLmode,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n"
        ),
        "{file}"
    );
    assert!(
        file.contains(
            "Dialogue: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,A\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
        ),
        "{file}"
    );
    assert!(
        file.contains(
            "Dialogue: 0,0:00:00.00,0:00:00.00,TLmode,,0,0,0,,\n\
             Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,five"
        ),
        "{file}"
    );
    assert!(session.undo());
    assert!(session.document().script_info(b"TLMode").is_none());
    assert_eq!(decode_styles(session.document()).len(), 1);
    assert_eq!(tl_texts(&session)[0], "A/");
}

// parity: PasteTranslation.SrtBlocksAndTheLegacyLastBlock
#[test]
fn srt_blocks_and_the_legacy_last_block() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    paste_translation(
        &mut session,
        b"1\n00:00:01,000 --> 00:00:02,000\nHello\nthere\n\n2\n00:00:03,000 --> 00:00:04,000\nWorld\n",
        b"srt",
        None,
        &PasteConversion::default(),
    )
    .expect("srt lf");
    assert_eq!(tl_texts(&session)[0], "A/Hello\\Nthere");
    assert_eq!(tl_texts(&session)[1], "B/");

    let mut crlf = DocumentSession::new(load(TL_SCRIPT), false);
    paste_translation(
        &mut crlf,
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\nHello\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nWorld\r\n\r\n",
        b"srt",
        None,
        &PasteConversion::default(),
    )
    .expect("srt crlf");
    assert_eq!(tl_texts(&crlf)[0], "A/Hello");
    assert_eq!(tl_texts(&crlf)[1], "B/World");
}

// parity: PasteTranslation.LinuxCrlfTextKeepsItsBlankLinesAsEntries
#[test]
fn linux_crlf_text_keeps_its_blank_lines_as_entries() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    paste_translation(
        &mut session,
        b"one\r\ntwo\r\n\r\nthree\r\n",
        b"txt",
        None,
        &PasteConversion::default(),
    )
    .expect("crlf txt");
    assert_eq!(tl_texts(&session), vec!["A/one", "B/two", "C/", "D/three"]);
}

// parity: PasteTranslation.AssFilesGiveTheirDialogueLinesAndShownLinesOnly
#[test]
fn ass_files_give_their_dialogue_lines_and_shown_lines_only() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    let b = common::line_at(session.document(), 1).id;
    let vis = |id: LineId| id != b;
    paste_translation(
        &mut session,
        b"[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,uno\n\
          Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,skipped\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,dos\n",
        b"ass",
        Some(&vis),
        &PasteConversion::default(),
    )
    .expect("ass tl");
    assert_eq!(tl_texts(&session), vec!["A/uno", "B/", "C/dos", "D/"]);
}

// parity: PasteTranslation.AnEmptyFileStillTurnsTranslationModeOn
#[test]
fn an_empty_file_still_turns_translation_mode_on() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    paste_translation(&mut session, b"", b"txt", None, &PasteConversion::default())
        .expect("empty tl");
    assert_eq!(
        session.document().script_info(b"TLMode"),
        Some(b"Yes".as_slice())
    );
}

fn translated_session() -> DocumentSession {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    paste_translation(
        &mut session,
        b"a\nb\nc\nd\n",
        b"txt",
        None,
        &PasteConversion::default(),
    )
    .expect("setup tl");
    session
}

fn select_row(session: &mut DocumentSession, row: usize) {
    let id = common::line_at(session.document(), row).id;
    select(session, &[id], id);
}

// parity: Translated.DeleteTranslationLineMovesTheTranslationUp
#[test]
fn delete_translation_line_moves_the_translation_up() {
    let mut session = translated_session();
    select_row(&mut session, 1);
    let steps = session.history_size();
    move_translation(&mut session, TranslationMove::DeleteTranslationLine, None).expect("del tl");
    assert_eq!(tl_texts(&session), vec!["A/a", "B/c", "C/d", "D/d"]);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Moving translation text"
    );
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(tl_texts(&session), vec!["A/a", "B/b", "C/c", "D/d"]);
}

// parity: Translated.JoinTranslationJoinsWithTheNext
#[test]
fn join_translation_joins_with_the_next() {
    let mut session = translated_session();
    select_row(&mut session, 1);
    move_translation(&mut session, TranslationMove::JoinTranslation, None).expect("join tl");
    assert_eq!(tl_texts(&session), vec!["A/a", "B/b\\Nc", "C/d", "D/d"]);
}

// parity: Translated.AddTranslationLineMovesTheTranslationDown
#[test]
fn add_translation_line_moves_the_translation_down() {
    let mut session = translated_session();
    select_row(&mut session, 1);
    move_translation(&mut session, TranslationMove::AddTranslationLine, None).expect("add tl");
    assert_eq!(tl_texts(&session), vec!["A/a", "B/", "C/b", "D/c", "/d"]);
    assert_eq!(common::line_at(session.document(), 4).style, b"TLmode");
}

// parity: Translated.AddOriginalLineMovesTheOriginalDown
#[test]
fn add_original_line_moves_the_original_down() {
    let mut session = translated_session();
    select_row(&mut session, 1);
    move_translation(&mut session, TranslationMove::AddOriginalLine, None).expect("add orig");
    assert_eq!(tl_texts(&session), vec!["A/a", "/b", "B/c", "C/d", "D/d"]);
    assert_eq!(
        session.selection().active,
        Some(common::line_at(session.document(), 1).id)
    );
}

// parity: Translated.JoinAndDeleteOriginalMoveTheOriginalUp
#[test]
fn join_and_delete_original_move_the_original_up() {
    let mut session = translated_session();
    select_row(&mut session, 1);
    let b_start = common::line_at(session.document(), 1).start.value;
    move_translation(&mut session, TranslationMove::JoinOriginal, None).expect("join orig");
    assert_eq!(tl_texts(&session), vec!["A/a", "B\\NC/b", "D/c", "/d"]);
    assert_eq!(common::line_at(session.document(), 1).start.value, b_start);
    assert!(session.undo());
    select_row(&mut session, 1);
    move_translation(&mut session, TranslationMove::DeleteOriginalLine, None).expect("del orig");
    assert_eq!(tl_texts(&session), vec!["A/a", "C/b", "D/c", "/d"]);
}

// parity: Translated.TheCountIsTheDistanceBetweenTheFirstTwoSelected
#[test]
fn the_count_is_the_distance_between_the_first_two_selected() {
    let mut session = translated_session();
    let l0 = common::line_at(session.document(), 0).id;
    let l2 = common::line_at(session.document(), 2).id;
    select(&mut session, &[l0, l2], l0);
    move_translation(&mut session, TranslationMove::DeleteTranslationLine, None).expect("del 2");
    assert_eq!(tl_texts(&session), vec!["A/c", "B/d", "C/c", "D/d"]);
}

// parity: MoveTranslation.OnlyInTranslationModeWithTheOriginalShown
#[test]
fn only_in_translation_mode_with_the_original_shown() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    let id = common::line_at(session.document(), 0).id;
    select(&mut session, &[id], id);
    assert!(move_translation(&mut session, TranslationMove::DeleteTranslationLine, None).is_err());
}

// parity: TurnOffTranslationMode.TranslationsBecomeTheTextAndTheTlStyleGoes
#[test]
fn translations_become_the_text_and_the_tl_style_goes() {
    let mut session = DocumentSession::new(load(TL_SCRIPT), false);
    assert_eq!(
        turn_off_translation_mode(&mut session).unwrap_err(),
        CommandRefusal::Invalid
    );
    paste_translation(
        &mut session,
        b"one\ntwo\n",
        b"txt",
        None,
        &PasteConversion::default(),
    )
    .expect("tl on");
    let third = common::line_at(session.document(), 2).id;
    session
        .run(Command::new(
            b"x",
            session.revision(),
            BTreeSet::from([third]),
            false,
            |d| common::set_unconfirmed(d, third, true),
        ))
        .expect("mark unconfirmed");
    let steps = session.history_size();
    turn_off_translation_mode(&mut session).expect("tl off");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Turning off translator mode"
    );
    assert_eq!(tl_texts(&session), vec!["one/", "two/", "C/", "D/"]);
    assert!(!common::line_at(session.document(), 2).unconfirmed);
    let d = session.document();
    assert!(d.script_info(b"TLMode").is_none());
    assert!(d.script_info(b"TLMode Style").is_none());
    assert_eq!(d.script_info(b"TLMode Showtl"), Some(b"Yes".as_slice()));
    assert_eq!(decode_styles(d).len(), 1);
    let file = saved(&session);
    assert!(!file.contains("TLmode"), "{file}");
    assert!(file.contains(",one\n"), "{file}");
    assert!(!file.contains(",A\n"), "{file}");
}
