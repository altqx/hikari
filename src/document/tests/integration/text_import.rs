use std::collections::BTreeSet;

use hikari_ass::{SaveOptions, TextImportLine, encode_ass, load_ass, load_subtitle};
use hikari_document::{
    CommandRefusal, DocumentSession, SubtitleDocument, add_text_lines, text_import_file,
};

fn sample_lines() -> Vec<TextImportLine> {
    vec![
        TextImportLine {
            actor: "Ana".to_owned(),
            text: "Hello".to_owned(),
            comment: false,
        },
        TextImportLine {
            actor: String::new(),
            text: "A note".to_owned(),
            comment: true,
        },
    ]
}

const OPEN_ASS: &[u8] = b"[Script Info]\nTitle: Mine\n\n[Events]\nDialogue: 0,0:00:30.00,0:00:31.00,Default,,0,0,0,,mine\n";

// parity: TextImportInsert.ANewFileStartsAsFileNewAndHoldsTheLinesUntimed
#[test]
fn a_new_file_starts_as_file_new_and_holds_the_lines_untimed() {
    let loaded = text_import_file(&sample_lines());
    let saved =
        String::from_utf8(encode_ass(&loaded.document, SaveOptions::default())).expect("utf-8 ass");
    assert!(saved.contains("Title: HikariSub Ass File"), "{saved}");
    assert!(saved.contains("Style: Default,"), "{saved}");
    assert!(
        saved.contains("Dialogue: 0,0:00:00.00,0:00:00.00,Default,Ana,0,0,0,,Hello"),
        "{saved}"
    );
    assert!(
        saved.contains("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,A note"),
        "{saved}"
    );
    assert_eq!(SubtitleDocument::new(loaded.document).lines().count(), 2);
}

// parity: TextImportInsert.LinesGoAfterTheLastLineInOneStepAndAreSelected
#[test]
fn lines_go_after_the_last_line_in_one_step_and_are_selected() {
    let doc = SubtitleDocument::new(load_ass(OPEN_ASS).document);
    let mut session = DocumentSession::new(doc, false);
    let steps = session.history_size();

    add_text_lines(&mut session, &sample_lines(), b"Signs").expect("add text lines");
    let lines: Vec<_> = session.document().lines().cloned().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1].style, b"Signs");
    assert_eq!(lines[1].actor, b"Ana");
    assert_eq!(lines[1].text, b"Hello");
    assert!(!lines[1].comment);
    assert!(lines[2].comment);
    assert_eq!(lines[2].start.value.microseconds(), 0);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().map(|s| s.name.clone()),
        Some(b"Import text".to_vec())
    );
    assert_eq!(session.selection().active, Some(lines[1].id));
    assert_eq!(
        session.selection().selected,
        BTreeSet::from([lines[1].id, lines[2].id])
    );

    assert!(session.undo());
    assert_eq!(session.document().lines().count(), 1);
}

// parity: TextImportInsert.OnlyAnAssDocumentTakesThem
#[test]
fn only_an_ass_document_takes_them() {
    let loaded =
        load_subtitle(b"1\n00:00:01,000 --> 00:00:02,000\nhello\n", "srt").expect("load srt");
    let mut session = DocumentSession::new(SubtitleDocument::new(loaded.document), false);
    let refused = add_text_lines(&mut session, &sample_lines(), b"Default");
    assert_eq!(refused, Err(CommandRefusal::Invalid));
}
