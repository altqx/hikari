#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    LineTableModel, PasteConversion, column, copy_columns, copy_rows, copy_rows_extradata,
    decode_styles, paste_rows, paste_translation,
};
use hikari_subtitle::{Extradata, GroupMarker, LineId, LineVisibility, SharedLine};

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
                String::from_utf8_lossy(l.translation())
            )
        })
        .collect()
}

fn saved(session: &DocumentSession) -> String {
    String::from_utf8(common::encode(session.document())).expect("valid utf8")
}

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
        common::line_at(to.document(), 0).extra(),
        &[Extradata {
            key: b"k".to_vec(),
            value: b"a,b".to_vec(),
        }]
    );
    assert!(common::line_at(to.document(), 1).extra().is_empty());
    assert_eq!(
        common::line_at(to.document(), 2).extra(),
        &[Extradata {
            key: b"other".to_vec(),
            value: b"x".to_vec(),
        }]
    );

    assert!(to.undo());
    select(&mut to, &[c], c);
    paste_rows(&mut to, &rows, None, &PasteConversion::default(), b"k:v\n")
        .expect("paste with mismatched extradata count");
    assert_eq!(common::line_count(to.document()), 3);
    assert!(common::line_at(to.document(), 0).extra().is_empty());
}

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

#[test]
fn translation_counts_skip_comments_and_track_updates() {
    let mut doc = load(
        "[Script Info]\n\
         TLMode: Yes\n\
         TLMode Style: O\n\
         [Events]\n\
         Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,O,,0,0,0,,orig1\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,tr1\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,orig2\n",
    );
    let mut model = LineTableModel::new();
    model.set_document(&doc, None);
    assert!(model.translation_mode());
    assert_eq!(model.translation_counts(), (1, 2));
    assert!(!model.is_untranslated(0));
    assert!(!model.is_untranslated(1));
    assert!(model.is_untranslated(2));

    let untranslated_id = common::line_at(&doc, 2).id;
    let mut edited = (**doc.line(untranslated_id).unwrap()).clone();
    edited.set_translation(b"tr2".to_vec());
    assert!(doc.replace_line(SharedLine::new(edited)));
    model.set_document(&doc, None);
    assert_eq!(model.translation_counts(), (2, 2));
    assert!(!model.is_untranslated(2));

    let comment_id = common::line_at(&doc, 0).id;
    let mut edited_comment = (**doc.line(comment_id).unwrap()).clone();
    edited_comment.set_translation(b"comment-tr".to_vec());
    assert!(doc.replace_line(SharedLine::new(edited_comment)));
    model.set_document(&doc, None);
    assert_eq!(model.translation_counts(), (2, 2));
}
