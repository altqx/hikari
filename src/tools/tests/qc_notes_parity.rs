use std::fs;
use std::path::PathBuf;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_tools::qc_notes::{
    QcNote, document_qc_notes, format_qc_note_text, import_qc_notes, normalised_qc_note,
    parse_qc_note_text, qc_note_line, qc_note_time_text, set_document_qc_notes,
};

const SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize
Style: Default,Arial,20

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:03:15.20,0:03:17.80,Default,,0,0,0,,Did you see that?
Dialogue: 0,0:03:23.62,0:03:25.90,Default,,0,0,0,,This is yabai
Comment: 0,0:03:24.00,0:03:30.00,Default,,0,0,0,,a comment
Dialogue: 0,0:03:26.00,0:03:31.02,Default,,0,0,0,,Run!
Dialogue: 0,0:03:27.40,0:03:31.02,Sign,,0,0,0,,EXIT
";

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn saved(document: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(document.parts(), SaveOptions::default())).expect("utf8")
}

fn note(ms: i64, section: &str, text: &str) -> QcNote {
    QcNote {
        ms,
        section: section.as_bytes().to_vec(),
        done: false,
        text: text.as_bytes().to_vec(),
    }
}

fn note_done(ms: i64, section: &str, text: &str) -> QcNote {
    QcNote {
        done: true,
        ..note(ms, section, text)
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo")
        .to_path_buf()
}

// parity: QcNotes.ReadsNoteBrowsersDocumentedExample
#[test]
fn reads_note_browsers_documented_example() {
    let notes = parse_qc_note_text(
        concat!(
            "0:01 - General note 1\n",
            "   More explanation for that note\n",
            "\n",
            "   Even more explanation\n",
            "1:50 - General note 2\n",
            "\n",
            "[TLC]\n",
            "3:24 - yabai should be translated as \"terrible\" instead.\n",
            "\n",
            "[Timing]\n",
            "1:55 - Scene bleed\n",
            "2:10 - Flashing subs\n",
        )
        .as_bytes(),
    );
    let expected = vec![
        note(
            1_000,
            "General",
            "General note 1\\NMore explanation for that note\\N\\NEven more explanation",
        ),
        note(110_000, "General", "General note 2"),
        note(115_000, "Timing", "Scene bleed"),
        note(130_000, "Timing", "Flashing subs"),
        note(
            204_000,
            "TLC",
            "yabai should be translated as \"terrible\" instead.",
        ),
    ];
    assert_eq!(notes, expected);
}

// parity: QcNotes.KeepsFractionsAndHoursAndSkipsStrayText
#[test]
fn keeps_fractions_and_hours_and_skips_stray_text() {
    let input = concat!(
        "Notes for ep01\r\n",
        "1:02:03.4 - late one\r\n",
        "0:07:58.40 Honorific dropped here.\r\n",
        "0:00:01.345 \u{2013} dash\r\n",
        "[]\r\n",
        "0:05 - 2 frames early\r\n",
        "[A, B]\r\n",
        "0:06:\r\n",
    );
    let notes = parse_qc_note_text(input.as_bytes());
    assert_eq!(notes.len(), 5);
    assert_eq!(notes[0], note(1_345, "General", "dash"));
    assert_eq!(notes[1], note(5_000, "General", "2 frames early"));
    assert_eq!(notes[2], note(6_000, "A  B", ""));
    assert_eq!(
        notes[3],
        note(478_400, "General", "Honorific dropped here.")
    );
    assert_eq!(notes[4], note(3_723_400, "General", "late one"));
}

// parity: QcNotes.ReadsMpvQc
#[test]
fn reads_mpvqc() {
    let notes = parse_qc_note_text(
        b"[FILE]\n\
          date      : 2026-11-04 10:00:00\n\
          generator : mpvQC 0.9.0\n\
          path      : /video/ep01.mkv\n\
          \n\
          [DATA]\n\
          [00:03:24] [Translation] yabai should be \"terrible\"\n\
          [00:00:41] [Timing] Ends too early\n\
          # total lines: 2\n",
    );
    let expected = vec![
        note(41_000, "Timing", "Ends too early"),
        note(204_000, "Translation", "yabai should be \"terrible\""),
    ];
    assert_eq!(notes, expected);
}

// parity: QcNotes.ExportReadsBackTheSame
#[test]
fn export_reads_back_the_same() {
    let notes = vec![
        note(204_000, "TLC", "first\\Nsecond\\N\\Nthird"),
        note(41_000, "General", "OP"),
        note(204_400, "Timing", "flash"),
    ];
    let text = format_qc_note_text(&notes);
    assert_eq!(
        text,
        concat!(
            "[TLC]\n",
            "0:03:24 - first\n",
            "    second\n",
            "\n",
            "    third\n",
            "\n",
            "[General]\n",
            "0:00:41 - OP\n",
            "\n",
            "[Timing]\n",
            "0:03:24.40 - flash\n",
        )
        .as_bytes()
    );
    let expected = vec![notes[1].clone(), notes[0].clone(), notes[2].clone()];
    assert_eq!(parse_qc_note_text(&text), expected);
}

// parity: QcNotes.NormalisesAsTheFileKeepsIt
#[test]
fn normalises_as_the_file_keeps_it() {
    assert_eq!(
        normalised_qc_note(note(1_345, " A,B ", " one\r\ntwo\n\nthree ")),
        note(1_340, "A B", "one\\Ntwo\\N\\Nthree")
    );
    assert_eq!(normalised_qc_note(note(0, "", "x")).section, b"General");
}

// parity: QcNotes.StoresNotesAsScriptInfoKeysAndReadsThemBack
#[test]
fn stores_notes_as_script_info_keys_and_reads_them_back() {
    let mut document = load(SCRIPT);
    assert!(document_qc_notes(&document).is_empty());
    assert!(set_document_qc_notes(
        &mut document,
        vec![
            note(204_000, "TLC", "yabai, \"terrible\""),
            note(41_009, "A,B", "OP"),
            note_done(204_400, "Timing", "two\\Nlines"),
        ]
    ));
    let text = saved(&document);
    assert!(
        text.contains(
            "PlayResY: 1080\n\
             Hikari QC 1: 0:00:41.00,A B,open,OP\n\
             Hikari QC 2: 0:03:24.00,TLC,open,yabai, \"terrible\"\n\
             Hikari QC 3: 0:03:24.40,Timing,done,two\\Nlines\n\
             \n[V4+ Styles]"
        ),
        "{text}"
    );
    let reloaded = document_qc_notes(&load(&text));
    assert_eq!(
        reloaded,
        vec![
            note(41_000, "A B", "OP"),
            note(204_000, "TLC", "yabai, \"terrible\""),
            note_done(204_400, "Timing", "two\\Nlines"),
        ]
    );
}

// parity: QcNotes.RewritingKeepsOtherPropertiesAndUnchangedNotes
#[test]
fn rewriting_keeps_other_properties_and_unchanged_notes() {
    let mut document = load(
        "[Script Info]\n\
         ScriptType:   v4.00+\n\
         Hikari QC 1: 0:00:01.00,General,open,first\n\
         Hikari QC 7: not a note\n\
         Title:  spaced\n\
         \n[Events]\n",
    );
    assert!(set_document_qc_notes(
        &mut document,
        vec![
            note(1_000, "General", "first"),
            note(2_000, "General", "second"),
        ]
    ));
    assert_eq!(
        saved(&document),
        "[Script Info]\n\
         ScriptType:   v4.00+\n\
         Hikari QC 7: not a note\n\
         Title:  spaced\n\
         Hikari QC 1: 0:00:01.00,General,open,first\n\
         Hikari QC 2: 0:00:02.00,General,open,second\n\
         \n[Events]\n"
    );
    assert!(set_document_qc_notes(&mut document, Vec::new()));
    assert_eq!(
        saved(&document),
        "[Script Info]\n\
         ScriptType:   v4.00+\n\
         Hikari QC 7: not a note\n\
         Title:  spaced\n\
         \n[Events]\n"
    );
}

// parity: QcNotes.NumbersSkipKeysThatAreNotNotes
#[test]
fn numbers_skip_keys_that_are_not_notes() {
    let mut document = load("[Script Info]\nHikari QC 2: broken\n\n[Events]\n");
    assert!(set_document_qc_notes(
        &mut document,
        vec![note(1_000, "", "a"), note(2_000, "", "b")]
    ));
    assert_eq!(
        saved(&document),
        "[Script Info]\n\
         Hikari QC 2: broken\n\
         Hikari QC 1: 0:00:01.00,General,open,a\n\
         Hikari QC 3: 0:00:02.00,General,open,b\n\
         \n[Events]\n"
    );
}

// parity: QcNotes.ImportAddsSkippingNotesAlreadyThereOrReplaces
#[test]
fn import_adds_skipping_notes_already_there_or_replaces() {
    let current = vec![note_done(1_000, "TLC", "a"), note(5_000, "General", "b")];
    let incoming = vec![
        note(1_000, "TLC", "a"),
        note(3_000, "Timing", "c"),
        note(3_000, "Timing", "c"),
    ];
    let added = import_qc_notes(current.clone(), &incoming, false);
    assert_eq!(added.added, 2);
    assert_eq!(added.skipped, 1);
    assert_eq!(
        added.notes,
        vec![
            note_done(1_000, "TLC", "a"),
            note(3_000, "Timing", "c"),
            note(3_000, "Timing", "c"),
            note(5_000, "General", "b"),
        ]
    );
    let replaced = import_qc_notes(current, &incoming, true);
    assert_eq!(replaced.added, 3);
    assert_eq!(replaced.skipped, 0);
    assert_eq!(replaced.notes.len(), 3);
}

// parity: QcNotes.MarksTheLineOnScreenThenTheNearestStart
#[test]
fn marks_the_line_on_screen_then_the_nearest_start() {
    let document = load(SCRIPT);
    let all: Vec<_> = document.lines().map(|l| &**l).collect();
    let line_at = |i: usize| all[i].id;
    assert_eq!(qc_note_line(all.iter().copied(), 204_000), Some(line_at(1)));
    assert_eq!(qc_note_line(all.iter().copied(), 208_000), Some(line_at(4)));
    assert_eq!(qc_note_line(all.iter().copied(), 221_500), Some(line_at(4)));
    assert_eq!(qc_note_line(all.iter().copied(), 200_000), Some(line_at(1)));
    assert_eq!(qc_note_line(all.iter().copied(), 199_000), Some(line_at(0)));
    assert_eq!(qc_note_line(all.iter().copied(), 191_000), Some(line_at(0)));
    assert_eq!(qc_note_line(all.iter().copied(), 180_200), None);
    assert_eq!(qc_note_line(all.iter().copied(), 1_307_000), None);
}

// parity: QcNotes.TimeText
#[test]
fn time_text() {
    assert_eq!(qc_note_time_text(204_000), b"0:03:24");
    assert_eq!(qc_note_time_text(204_009), b"0:03:24");
    assert_eq!(qc_note_time_text(204_400), b"0:03:24.40");
    assert_eq!(qc_note_time_text(3_723_400), b"1:02:03.40");
}

// parity: QcNotes.SurviveAnAegisubSave
#[test]
fn survive_an_aegisub_save() {
    let dir = repo_root().join("tests/fixtures/aegisub-extradata");
    let written = fs::read_to_string(dir.join("qc-notes-hikari.ass")).expect("fixture");
    let mut document = load(&written);
    let notes = document_qc_notes(&document);
    assert_eq!(notes.len(), 5);
    assert_eq!(
        notes[1],
        note(
            2_400,
            "TLC",
            "\"Is anyone there?\" \u{2192} \"Hello? Anyone?\"\\Nreads more naturally."
        )
    );
    assert!(notes[2].done);
    assert_eq!(
        notes[4],
        note(
            3_723_040,
            "TS",
            "EXIT sign: wrong font; \u{65e5}\u{672c}\u{8a9e}"
        )
    );
    assert!(set_document_qc_notes(&mut document, Vec::new()));
    assert!(set_document_qc_notes(&mut document, notes.clone()));
    assert_eq!(saved(&document), written);

    let aegisub = fs::read_to_string(dir.join("qc-notes-hikari.aegisub.ass")).expect("fixture");
    assert!(aegisub.contains("first (edited)"));
    assert_eq!(document_qc_notes(&load(&aegisub)), notes);
}
