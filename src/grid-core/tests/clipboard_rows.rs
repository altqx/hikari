use hikari_ass::{load_ass, load_srt};
use hikari_document::SubtitleDocument;
use hikari_grid_core::{
    PasteConversion, clipboard_columns, clipboard_rows, column, extradata_clipboard,
    parse_clipboard_rows, parse_extradata_clipboard,
};
use hikari_subtitle::{
    DocumentTime, Extradata, GroupMarker, LineId, LineVisibility, SubtitleFormat,
};

const ASS_SAMPLE: &[u8] = b"[Events]\n\
Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\i1}one{\\i0}\n\
Comment: 2,0:00:03.00,0:00:04.00,Sign,[bookmark]Bob,1,2,3,fx,two\n";

fn ids(d: &SubtitleDocument) -> Vec<LineId> {
    d.lines().map(|l| l.id).collect()
}

fn ms(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

// parity: Extradata.ClipboardRowsRoundTrip
#[test]
fn extradata_clipboard_rows_round_trip() {
    let rows = vec![
        vec![
            Extradata {
                key: b"a,b".to_vec(),
                value: b"c:d|e#f\n".to_vec(),
            },
            Extradata {
                key: b"g".to_vec(),
                value: Vec::new(),
            },
        ],
        Vec::new(),
        vec![Extradata {
            key: b"h".to_vec(),
            value: b"i".to_vec(),
        }],
    ];
    assert_eq!(parse_extradata_clipboard(&extradata_clipboard(&rows)), rows);
    assert!(parse_extradata_clipboard(b"no pair\n").is_empty());
}

// parity: ClipboardCopy.AssRowsUseTheLegacyRawForm
#[test]
fn clipboard_copy_ass_rows_use_the_legacy_raw_form() {
    let d = SubtitleDocument::new(load_ass(ASS_SAMPLE).document);
    assert_eq!(
        clipboard_rows(&d, &ids(&d), false, true),
        b"Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\i1}one{\\i0}\r\n\
          Comment: 2,0:00:03.00,0:00:04.00,Sign,[bookmark]Bob,1,2,3,fx,two\r\n"
    );
}

// parity: ClipboardCopy.TranslationModeCopiesTheTranslation
#[test]
fn clipboard_copy_translation_mode_copies_the_translation() {
    let d = SubtitleDocument::new(
        load_ass(
            b"[Script Info]\nTLMode: Yes\nTLMode Style: Orig\n\n[Events]\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Orig,,0,0,0,,original\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated\n",
        )
        .document,
    );
    assert_eq!(d.lines().count(), 1);
    assert_eq!(
        clipboard_rows(&d, &ids(&d), true, true),
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated\r\n"
    );
    assert_eq!(
        clipboard_rows(&d, &ids(&d), false, true),
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,original\r\n"
    );
}

// parity: ClipboardCopy.SrtCuesAreNumberedByDocumentRow
#[test]
fn clipboard_copy_srt_cues_are_numbered_by_document_row() {
    let d = SubtitleDocument::new(
        load_srt(
            b"1\n00:00:01,000 --> 00:00:02,000\nfirst\n\n\
              2\n00:00:03,250 --> 00:00:04,000\nsecond\nline\n",
        )
        .document,
    );
    let line_ids = ids(&d);
    assert_eq!(line_ids.len(), 2);
    assert_eq!(
        clipboard_rows(&d, &[line_ids[1]], false, true),
        b"2\r\n00:00:03,250 --> 00:00:04,000\r\nsecond\r\nline\r\n\r\n"
    );
}

// parity: ClipboardCopy.ColumnsWriteTheChosenFields
#[test]
fn clipboard_copy_columns_write_the_chosen_fields() {
    let d = SubtitleDocument::new(load_ass(ASS_SAMPLE).document);
    assert_eq!(
        clipboard_columns(&d, &ids(&d), column::START | column::TEXT, false),
        b"0:00:01.00,{\\i1}one{\\i0}\r\n0:00:03.00,two\r\n"
    );
    assert_eq!(
        clipboard_columns(
            &d,
            &ids(&d),
            column::ACTOR | column::TEXT_WITHOUT_TAGS,
            false
        ),
        b",one\r\nBob,two\r\n"
    );
    assert_eq!(
        clipboard_columns(
            &d,
            &ids(&d),
            column::LAYER | column::STYLE | column::MARGIN_VERTICAL | column::EFFECT,
            false
        ),
        b"0,Default,0,,\r\n2,Sign,3,fx,\r\n"
    );
}

// parity: ClipboardPaste.AssRowsKeepTheirFields
#[test]
fn clipboard_paste_ass_rows_keep_their_fields() {
    let lines = parse_clipboard_rows(
        b"  Dialogue: Marked=0,0:00:01.00,0:00:02.50,Sign,[hidden] Ann ,5,6,7, fx ,  hi there  \r\n\
          Comment: 3,0:00:03.00,0:00:04.00,Default,,0,0,0,,c\r\n",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 2);
    let a = &lines[0];
    assert!(!a.comment);
    assert_eq!(a.layer.value, 0);
    assert_eq!(ms(a.start.value), 1000);
    assert_eq!(ms(a.end.value), 2500);
    assert_eq!(a.style, b"Sign");
    assert_eq!(a.actor, b"Ann");
    assert_eq!(a.visibility, LineVisibility::Hidden);
    assert_eq!(a.margin_left.value, 5);
    assert_eq!(a.margin_vertical.value, 7);
    assert_eq!(a.effect, b"fx");
    assert_eq!(a.text, b"hi there");
    assert!(lines[1].comment);
    assert_eq!(lines[1].layer.value, 3);
}

// parity: ClipboardPaste.CopiedRowsPasteBackUnchanged
#[test]
fn clipboard_paste_copied_rows_paste_back_unchanged() {
    let d = SubtitleDocument::new(load_ass(ASS_SAMPLE).document);
    let copied = clipboard_rows(&d, &ids(&d), false, true);
    let lines = parse_clipboard_rows(
        &copied,
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 2);
    for (a, b) in d.lines().zip(lines.iter()) {
        assert_eq!(a.comment, b.comment);
        assert_eq!(a.layer.value, b.layer.value);
        assert_eq!(a.start.value, b.start.value);
        assert_eq!(a.end.value, b.end.value);
        assert_eq!(a.style, b.style);
        assert_eq!(a.actor, b.actor);
        assert_eq!(a.bookmark, b.bookmark);
        assert_eq!(a.margin_right.value, b.margin_right.value);
        assert_eq!(a.effect, b.effect);
        assert_eq!(a.text, b.text);
    }
}

// parity: ClipboardPaste.StackedTreeMarkersPasteAsNestedGroups
#[test]
fn clipboard_paste_stacked_tree_markers_paste_as_nested_groups() {
    let lines = parse_clipboard_rows(
        b"Comment: 0,0:00:00.00,0:00:00.00,Default,[tree_opened][tree_description],0,0,0,,C\r\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,[tree_opened][tree_closed]Ann,0,0,0,,c\r\n",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].group, GroupMarker::Description);
    assert_eq!(lines[0].outer_groups, vec![GroupMarker::Opened]);
    assert_eq!(lines[1].group, GroupMarker::Closed);
    assert_eq!(lines[1].outer_groups, vec![GroupMarker::Opened]);
    assert_eq!(lines[1].visibility, LineVisibility::Hidden);
    assert_eq!(lines[1].actor, b"Ann");
}

// parity: ClipboardPaste.SrtBlocksConvertToAss
#[test]
fn clipboard_paste_srt_blocks_convert_to_ass() {
    let conversion = PasteConversion {
        style: b"Converted".to_vec(),
        ..PasteConversion::default()
    };
    let lines = parse_clipboard_rows(
        b"1\r\n00:00:01,234 --> 00:00:02,000\r\n<i>Hi</i>\r\nthere\r\n\r\n\
          2\r\n00:00:03,000 --> 00:00:04,000\r\nB<br>C\r\n",
        SubtitleFormat::Ass,
        &conversion,
        false,
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(ms(lines[0].start.value), 1230);
    assert_eq!(ms(lines[0].end.value), 2000);
    assert_eq!(lines[0].style, b"Converted");
    assert_eq!(lines[0].text, b"{\\i1}Hi{\\i0}\\Nthere");
    assert_eq!(lines[1].text, b"B\\NC");
}

// parity: ClipboardPaste.ALastCueNumberWithNothingAfterItIsDropped
#[test]
fn clipboard_paste_a_last_cue_number_with_nothing_after_it_is_dropped() {
    let lines = parse_clipboard_rows(
        b"1\n00:00:01,000 --> 00:00:02,000\nA\n2",
        SubtitleFormat::Srt,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, b"A");
}

// parity: ClipboardPaste.MicroDvdConvertsFramesAndItalics
#[test]
fn clipboard_paste_micro_dvd_converts_frames_and_italics() {
    let lines = parse_clipboard_rows(
        b"{24}{48}/Hello|world",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(ms(lines[0].start.value), 1000);
    assert_eq!(ms(lines[0].end.value), 2000);
    assert_eq!(lines[0].text, b"{\\i1}Hello{\\r}\\Nworld");
    let tags = parse_clipboard_rows(
        b"{1}{2}{y:b}{f:Arial}{s:30}{c:$0000FF}x",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(tags[0].text, b"{\\b1\\fnArial\\fs30\\1c&H0000FF&}x");
}

// parity: ClipboardPaste.TmPlayerKeepsTheDefaultEnd
#[test]
fn clipboard_paste_tm_player_keeps_the_default_end() {
    let lines = parse_clipboard_rows(
        b"0:00:07:Text",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(ms(lines[0].start.value), 7000);
    assert_eq!(ms(lines[0].end.value), 5000);
    assert_eq!(lines[0].text, b"Text");
}

// parity: ClipboardPaste.PlainTextLinesAreUntimed
#[test]
fn clipboard_paste_plain_text_lines_are_untimed() {
    for format in [SubtitleFormat::Ass, SubtitleFormat::Srt] {
        let lines = parse_clipboard_rows(
            b"just words  \nsecond\r\nthird",
            format,
            &PasteConversion::default(),
            false,
        );
        assert_eq!(lines.len(), 3);
        for line in &lines {
            assert_eq!(ms(line.start.value), 0);
            assert_eq!(ms(line.end.value), 0);
        }
        assert_eq!(lines[0].text, b"just words");
    }
    assert_eq!(
        parse_clipboard_rows(
            b"words",
            SubtitleFormat::Ass,
            &PasteConversion::default(),
            false
        )[0]
        .style,
        b"Default"
    );
}

// parity: ClipboardPaste.AssRowsKeepTheirTimes
#[test]
fn clipboard_paste_ass_rows_keep_their_times() {
    let lines = parse_clipboard_rows(
        b"Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,one\n\
          Comment: 0,0:01:00.00,0:01:03.20,Default,,0,0,0,,two",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(ms(lines[0].start.value), 1000);
    assert_eq!(ms(lines[0].end.value), 2500);
    assert_eq!(ms(lines[1].start.value), 60_000);
    assert_eq!(ms(lines[1].end.value), 63_200);
}

// parity: ClipboardPaste.NonDialogueLinesBecomeHiddenDialogue
#[test]
fn clipboard_paste_non_dialogue_lines_become_hidden_dialogue() {
    let lines = parse_clipboard_rows(
        b"; a note",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 1);
    assert!(!lines[0].comment);
    assert_eq!(lines[0].visibility, LineVisibility::Hidden);
    assert_eq!(lines[0].text, b"; a note");
}

// parity: ClipboardPaste.AssRowsConvertToSrt
#[test]
fn clipboard_paste_ass_rows_convert_to_srt() {
    let lines = parse_clipboard_rows(
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}{\\i1}Hi{\\i0}\\Nthere\\hnow",
        SubtitleFormat::Srt,
        &PasteConversion::default(),
        false,
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, b"<i>Hi</i>\\Nthere now");
    assert_eq!(ms(lines[0].start.value), 1000);
    assert_eq!(
        parse_clipboard_rows(
            b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\p1}m 0 0 l 1 1",
            SubtitleFormat::Srt,
            &PasteConversion::default(),
            false,
        )[0]
        .text,
        b""
    );
}

// parity: ClipboardPaste.TextIntoTranslationCopiesBeforeConversion
#[test]
fn clipboard_paste_text_into_translation_copies_before_conversion() {
    let lines = parse_clipboard_rows(
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,tl",
        SubtitleFormat::Ass,
        &PasteConversion::default(),
        true,
    );
    assert_eq!(lines[0].translation, b"tl");
}
