use std::path::PathBuf;

use hikari_ass::{
    apply_frame_rate, encode_line_format, encode_srt, load_line_formats, load_srt,
    srt_time_milliseconds, srt_time_text,
};
use hikari_subtitle::{Document, DocumentTime, FrameRate, Provenance, SharedLine, SubtitleFormat};

const LF_SRT: &[u8] =
    b"1\n00:00:01,000 --> 00:00:02,500\nHello\nworld\n\n2\n00:00:03,000 --> 00:00:04,000\nSecond\n";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn read_repo_file(rel: &str) -> Vec<u8> {
    std::fs::read(repo_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn approved_fixture(name: &str) -> Vec<u8> {
    read_repo_file(&format!("docs/fixtures/approved-departures/inputs/{name}"))
}

#[test]
fn srt_load_cues_numbers_times_and_joined_text() {
    let loaded = load_srt(LF_SRT);
    let doc = Document::new(loaded.document);
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"Hello\\Nworld");
    assert_eq!(lines[0].cue_number(), Some(b"1".as_slice()));
    assert_eq!(
        lines[0].start.value,
        DocumentTime::from_microseconds(1_000_000)
    );
    assert_eq!(
        lines[0].end.value,
        DocumentTime::from_microseconds(2_500_000)
    );
    assert_eq!(lines[1].text, b"Second");
    assert_eq!(lines[1].end.lexeme, b"00:00:04,000");
}

#[test]
fn srt_load_blank_lines_add_no_break_c82() {
    let input = read_repo_file("tests/fixtures/legacy-cases/inputs/crlf-two-cues.srt");
    let loaded = load_srt(&input);
    let mut doc = Document::new(loaded.document);
    let lines: Vec<_> = doc.lines().cloned().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"Hello");
    assert_eq!(lines[1].text, b"Bye");

    let mut edited = (*lines[0]).clone();
    edited.edited = true;
    assert!(doc.replace_line(SharedLine::new(edited)));
    assert_eq!(encode_srt(doc.parts()), input);

    let legacy_bytes = read_repo_file(
        "tests/fixtures/legacy-observations/run-37011681370/outputs/srt-crlf-blank-lines/saved-crlf-two-cues.srt",
    );
    let mut legacy = String::from_utf8(legacy_bytes).expect("utf-8 observation");
    assert!(legacy.starts_with('\u{feff}') && legacy.ends_with("\r\n\r\n"));
    let trimmed = &legacy[3..legacy.len() - 2];
    legacy = trimmed.replacen("Hello\r\n\r\n\r\n", "Hello\r\n\r\n", 1);
    assert_eq!(input, legacy.as_bytes());
}

#[test]
fn srt_load_whitespace_only_lines_add_no_break_c82() {
    let loaded = load_srt(
        b"1\n00:00:01,000 --> 00:00:02,000\nA\n  \n\t\n2\n00:00:03,000 --> 00:00:04,000\nB\n \nC\n",
    );
    let doc = Document::new(loaded.document);
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"A");
    assert_eq!(lines[1].text, b"B\\NC");
    assert_eq!(lines[1].cue_number(), Some(b"2".as_slice()));
}

#[test]
fn srt_load_precision_fixture_and_millisecond_fields() {
    let loaded = load_srt(&approved_fixture("precision.srt"));
    let doc = Document::new(loaded.document);
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0].start.value,
        DocumentTime::from_microseconds(1_009_000)
    );
    assert_eq!(
        lines[0].end.value,
        DocumentTime::from_microseconds(2_009_000)
    );
    assert_eq!(srt_time_milliseconds(b"01:02:03,456"), 3_723_456);
    assert_eq!(srt_time_text(3_723_456), b"01:02:03,456");
    assert_eq!(srt_time_text(1_009), b"00:00:01,009");
}

#[test]
fn srt_load_cue_without_number_and_numeric_text_quirk() {
    let doc = Document::new(
        load_srt(b"00:00:01,000 --> 00:00:02,000\nA\n00:00:03,000 --> 00:00:04,000\nB\n").document,
    );
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"A");
    assert!(lines[1].cue_number().is_none());

    let doc = Document::new(
        load_srt(
            b"00:00:01,000 --> 00:00:02,000\nThe answer\n42\n00:00:03,000 --> 00:00:04,000\nB\n",
        )
        .document,
    );
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines[0].text, b"The answer");
    assert_eq!(lines[1].cue_number(), Some(b"42".as_slice()));
}

#[test]
fn srt_save_unchanged_files_round_trip_exactly() {
    let inputs = [
        LF_SRT.to_vec(),
        approved_fixture("precision.srt"),
        b"\xEF\xBB\xBF1\r\n00:00:01,000 --> 00:00:02,000\r\nA\r\n\r\n\r\n".to_vec(),
        b"junk before\n\n1\n00:00:01,000 --> 00:00:02,000\nA".to_vec(),
    ];
    for input in inputs {
        let loaded = load_srt(&input);
        assert_eq!(encode_srt(&loaded.document), input);
    }
}

#[test]
fn srt_save_edited_cue_keeps_its_number_newlines_and_separator() {
    let mut doc = Document::new(load_srt(LF_SRT).document);
    let first = doc.lines().next().expect("first cue").clone();
    let mut edited = (*first).clone();
    edited.text = b"Changed\\Ntwo lines".to_vec();
    edited.edited = true;
    assert!(doc.replace_line(SharedLine::new(edited)));
    assert_eq!(
        encode_srt(doc.parts()),
        b"1\n00:00:01,000 --> 00:00:02,500\nChanged\ntwo lines\n\n2\n00:00:03,000 --> 00:00:04,000\nSecond\n"
    );
}

#[test]
fn an_edited_cue_keeps_the_lines_that_could_not_be_read() {
    type Bytes = &'static [u8];
    const TIMES: Bytes = b"1\r\n00:00:01,000 --> 00:00:02,000\r\n";
    const NEXT: Bytes = b"\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nplain\r\n";
    let cases: [(Bytes, Option<Bytes>, Bytes); 5] = [
        (b"\x82\xb1\x82\xf1", None, b"\x82\xb1\x82\xf1"),
        (b"\x82\xb1\r\n\x82\xf1", None, b"\x82\xb1\r\n\x82\xf1"),
        (b"one\r\n\x82\xb1\r\ntwo", None, b"one\r\n\x82\xb1\r\ntwo"),
        (b"\x82\xb1", Some(b"abc"), b"abc\r\n\x82\xb1"),
        (b"one\r\n\x82\xb1", Some(b"new"), b"new\r\n\x82\xb1"),
    ];
    for (body, text, saved) in cases {
        let mut doc = Document::new(load_srt(&[TIMES, body, NEXT].concat()).document);
        let mut line = (**doc.lines().next().expect("first cue")).clone();
        if let Some(text) = text {
            line.text = text.to_vec();
        }
        line.edited = true;
        assert!(doc.replace_line(SharedLine::new(line)));
        assert_eq!(encode_srt(doc.parts()), [TIMES, saved, NEXT].concat());
    }
}

#[test]
fn srt_save_inserted_cue_gets_the_next_number() {
    let mut doc = Document::new(load_srt(LF_SRT).document);
    let second = doc.lines().nth(1).expect("second cue").clone();
    let mut added = (*second).clone();
    added.text = b"Third".to_vec();
    added.start.value = DocumentTime::from_microseconds(4_000_000);
    added.end.value = DocumentTime::from_microseconds(9_000_000);
    assert!(
        doc.insert_line_after(second.id, &SharedLine::new(added))
            .is_some()
    );
    let mut expected = LF_SRT.to_vec();
    expected.extend_from_slice(b"\n3\n00:00:04,000 --> 00:00:09,000\nThird\n");
    assert_eq!(encode_srt(doc.parts()), expected);
}

#[test]
fn srt_save_inserted_cue_is_separated_and_moves_later_numbers() {
    let doc_with_insert = |input: &[u8], at: usize| {
        let mut doc = Document::new(load_srt(input).document);
        let target = doc.lines().nth(at).expect("cue").clone();
        let mut added = (*target).clone();
        added.text = b"New".to_vec();
        assert!(
            doc.insert_line_before(target.id, &SharedLine::new(added))
                .is_some()
        );
        String::from_utf8(encode_srt(doc.parts())).expect("utf-8")
    };
    let a = "00:00:01,000 --> 00:00:02,000\nA\n";
    let b = "00:00:03,000 --> 00:00:04,000\nB\n";
    let new_a = "00:00:01,000 --> 00:00:02,000\nNew\n";
    let new_b = "00:00:03,000 --> 00:00:04,000\nNew\n";
    let input = format!("1\n{a}\n2\n{b}\n9\n{b}");
    assert_eq!(
        doc_with_insert(input.as_bytes(), 1),
        format!("1\n{a}\n2\n{new_b}\n3\n{b}\n9\n{b}")
    );
    assert_eq!(
        doc_with_insert(input.as_bytes(), 0),
        format!("1\n{new_a}\n2\n{a}\n3\n{b}\n9\n{b}")
    );
    let unnumbered = format!("{a}\n{b}");
    assert_eq!(
        doc_with_insert(unnumbered.as_bytes(), 1),
        format!("{a}\n{new_b}\n{b}")
    );
}

#[test]
fn srt_save_separates_a_moved_unterminated_cue_from_the_next() {
    let cue = |n: u8, text: &str| format!("{n}\n00:00:0{n},000 --> 00:00:09,000\n{text}");
    let (a, b, c, d) = (cue(1, "A"), cue(2, "B"), cue(3, "C"), cue(4, "D"));
    let input = format!("{a}\n\n{b}\n\n{c}\n\n{d}");
    let mut doc = Document::new(load_srt(input.as_bytes()).document);
    let ids: Vec<_> = doc.lines().map(|line| line.id).collect();
    assert!(doc.move_line(ids[3], Some(ids[1])));
    assert_eq!(
        String::from_utf8(encode_srt(doc.parts())).expect("utf-8"),
        format!("{a}\n\n{d}\n\n{b}\n\n{c}\n\n")
    );
    assert!(doc.remove_line(ids[1]));
    assert_eq!(
        String::from_utf8(encode_srt(doc.parts())).expect("utf-8"),
        format!("{a}\n\n{d}\n\n{c}\n\n")
    );
}

#[test]
fn srt_save_edits_an_unterminated_cue_with_the_files_newline() {
    for nl in ["\n", "\r\n"] {
        let times = format!("1{nl}00:00:01,000 --> 00:00:02,000{nl}");
        let mut doc = Document::new(load_srt(format!("{times}A").as_bytes()).document);
        let mut line = (**doc.lines().next().expect("cue")).clone();
        line.text = b"B\\NC".to_vec();
        line.edited = true;
        assert!(doc.replace_line(SharedLine::new(line)));
        assert_eq!(
            encode_srt(doc.parts()),
            format!("{times}B{nl}C").into_bytes()
        );
    }
}

#[test]
fn line_format_save_keeps_lines_apart_after_an_unterminated_last_line() {
    let mut doc = Document::new(load_line_formats(b"[10][20]a\n[30][40]b").document);
    let first = doc.lines().next().expect("line").clone();
    let mut last = doc.lines().nth(1).expect("line").id;
    for text in [b"c", b"d"] {
        let mut added = (*first).clone();
        added.text = text.to_vec();
        last = doc
            .insert_line_after(last, &SharedLine::new(added))
            .expect("inserted");
    }
    assert_eq!(
        encode_line_format(doc.parts()),
        b"[10][20]a\n[30][40]b\n[10][20]c\n[10][20]d"
    );
}

#[test]
fn microdvd_keeps_raw_frames_until_the_document_has_a_rate() {
    let doc = Document::new(load_line_formats(b"{24}{48}Hello|world\n{-5}{}x\n").document);
    assert_eq!(doc.parts().format, SubtitleFormat::MicroDvd);
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].start_frame(), Some(24));
    assert_eq!(lines[0].end_frame(), Some(48));
    assert_eq!(lines[0].text, b"Hello|world");
    assert_eq!(lines[1].start_frame(), Some(0));
    assert_eq!(lines[0].start.value, DocumentTime::from_microseconds(0));
    assert!(doc.parts().frame_rate.is_none());
}

#[test]
fn microdvd_c01_fps_isolation_rates_are_per_document() {
    let mut a = Document::new(load_line_formats(&approved_fixture("rate-A.sub")).document);
    let mut b = Document::new(load_line_formats(&approved_fixture("rate-B.sub")).document);
    assert_eq!(a.lines().count(), 1);
    apply_frame_rate(
        &mut a,
        FrameRate::make(24, 1, Provenance::Exact).expect("24 fps"),
    );
    apply_frame_rate(
        &mut b,
        FrameRate::make(24_000, 1_001, Provenance::Exact).expect("23.976 fps"),
    );
    assert_eq!(
        a.lines().next().unwrap().start.value,
        DocumentTime::from_microseconds(1_000_000)
    );
    assert_eq!(
        a.lines().next().unwrap().end.value,
        DocumentTime::from_microseconds(2_000_000)
    );
    assert_eq!(
        b.lines().next().unwrap().start.value,
        DocumentTime::from_microseconds(1_001_000)
    );
    assert_eq!(
        b.lines().next().unwrap().end.value,
        DocumentTime::from_microseconds(2_002_000)
    );

    apply_frame_rate(
        &mut b,
        FrameRate::make(25, 1, Provenance::Exact).expect("25 fps"),
    );
    assert_eq!(
        b.lines().next().unwrap().start.value,
        DocumentTime::from_microseconds(960_000)
    );
    assert_eq!(
        encode_line_format(b.parts()),
        approved_fixture("rate-B.sub"),
        "resolving times from frames is not an edit"
    );
    assert_eq!(
        a.lines().next().unwrap().start.value,
        DocumentTime::from_microseconds(1_000_000)
    );
    assert_eq!(b.lines().next().unwrap().start_frame(), Some(24));
}

#[test]
fn detection_ass_and_srt_content_reload_with_their_loaders() {
    let srt = Document::new(load_line_formats(b"1\n00:00:01,000 --> 00:00:02,000\nHi\n").document);
    assert_eq!(srt.parts().format, SubtitleFormat::Srt);
    assert_eq!(srt.lines().next().unwrap().text, b"Hi");

    let ass = Document::new(
        load_line_formats(b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hey\n").document,
    );
    assert_eq!(ass.parts().format, SubtitleFormat::Ass);

    let mixed = Document::new(load_line_formats(b"plain\n00:00:01:tmp\n{1}{2}mdvd\n").document);
    assert_eq!(mixed.parts().format, SubtitleFormat::TmPlayer);
}

#[test]
fn line_format_save_round_trips_and_regenerates_edited_lines() {
    let inputs = [
        b"{24}{48}Hello\r\n{50}{60}x".to_vec(),
        b"[10][25] a\n".to_vec(),
        b"00:01:02:Hello\n".to_vec(),
        b"one\r\n\r\ntwo\n".to_vec(),
        approved_fixture("rate-A.sub"),
    ];
    for input in inputs {
        let loaded = load_line_formats(&input);
        assert_eq!(encode_line_format(&loaded.document), input);
    }

    let mut mdvd = Document::new(load_line_formats(b"{24}{48}Hello\r\n{50}{60}x\r\n").document);
    let mut line = (**mdvd.lines().next().unwrap()).clone();
    line.text = b"Changed".to_vec();
    line.edited = true;
    assert!(mdvd.replace_line(SharedLine::new(line)));
    assert_eq!(
        encode_line_format(mdvd.parts()),
        b"{24}{48}Changed\r\n{50}{60}x\r\n"
    );

    let mut mpl2 = Document::new(load_line_formats(b"[10][25] a\n").document);
    let mut line = (**mpl2.lines().next().unwrap()).clone();
    line.text = b"b".to_vec();
    line.edited = true;
    assert!(mpl2.replace_line(SharedLine::new(line)));
    assert_eq!(encode_line_format(mpl2.parts()), b"[10][25]b\n");

    let mut tmp = Document::new(load_line_formats(b"0:1:2:Hello\n").document);
    let mut line = (**tmp.lines().next().unwrap()).clone();
    line.text = b"Bye".to_vec();
    line.edited = true;
    assert!(tmp.replace_line(SharedLine::new(line)));
    assert_eq!(encode_line_format(tmp.parts()), b"00:01:00:Bye\n");
}
