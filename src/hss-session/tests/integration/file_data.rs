use crate::{MemoryIncludes, encode, line_of, open};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::{IncludeSpec, NoteKind, TextDirection, parse_hss};
use hikari_hss_session::{
    EpisodeInfo, FileNoteText, HssBinding, IncludeEntry, NoteFor, add_file_note, edit_file_note,
    include_from, remove_file_note, set_episode_info, set_style_direction, turn_into_note,
};
use hikari_subtitle::DocumentTime;
use std::collections::{BTreeSet, HashMap};

const EPISODE: &str = "HikariSub Source 1
seed: q4m7d2xa
# The opening
include: op.hss

[style Default]
# The main font
font: 48 Arial

@k3m5x2qa 0:01.000 0:02.000
style: Default
> Hello

# To translate
@x2b6t7mq 3 4
style: Default
comment
> Check the joke\\Nagain

@m2a3b4c5 5 6
style: Default
> There
";

const OP: &str = "HikariSub Source 1

[style Op]
font: 40 Arial
srv3: glow - - - -

@b2b3c4d5 0 1
style: Op
> La la
";

const ED: &str = "HikariSub Source 1

[style Ed]
font: 40 Arial

@d2b3c4d5 0 1
style: Ed
> Bye
";

fn files() -> MemoryIncludes {
    MemoryIncludes(HashMap::from([("op.hss", OP), ("ed.hss", ED)]))
}

fn run(session: &mut DocumentSession, edit: impl FnOnce(&mut SubtitleDocument) -> bool) {
    let revision = session.revision();
    let command = Command::new(b"Edit".to_vec(), revision, BTreeSet::new(), false, edit);
    session.run(command).expect("the edit runs");
}

fn saved(session: &DocumentSession) -> String {
    let save = encode(session.document()).expect("the file can be saved");
    String::from_utf8(save.bytes).unwrap()
}

fn texts(document: &SubtitleDocument) -> Vec<String> {
    let text = |line: &[u8]| String::from_utf8_lossy(line).into_owned();
    document.lines().map(|line| text(&line.text)).collect()
}

fn include(path: &str, seconds: i64, was: Option<usize>) -> IncludeEntry {
    IncludeEntry {
        spec: IncludeSpec {
            path: path.to_owned(),
            offset: DocumentTime::from_microseconds(seconds * 1_000_000),
        },
        was,
    }
}

#[test]
fn included_files_change_the_shown_lines_and_only_their_rows_of_the_file() {
    let mut session = DocumentSession::new(open(EPISODE, &files()), false);
    let own = ["Hello", "Check the joke\\Nagain", "There"];
    let first = session.document().lines().nth(1).unwrap().id;

    let wanted = [include("ed.hss", 90, None), include("op.hss", -1, Some(0))];
    run(&mut session, |document| {
        include_from(document, &wanted, "ep.hss", &files()).is_ok()
    });
    let document = session.document();
    assert_eq!(texts(document), [&["Bye", "La la"][..], &own].concat());
    assert_eq!(document.lines().nth(2).unwrap().id, first);
    let start = document.lines().next().unwrap().start.value;
    assert_eq!(start.microseconds(), 90_000_000);

    let written = saved(&session);
    assert_eq!(
        written,
        EPISODE.replace(
            "# The opening\ninclude: op.hss\n",
            "include: ed.hss 1:30\n# The opening\ninclude: op.hss -1\n"
        )
    );
    assert_eq!(texts(&open(&written, &files())), texts(session.document()));

    run(&mut session, |document| {
        include_from(document, &[], "ep.hss", &files()).is_ok()
    });
    assert_eq!(texts(session.document()), own);
    let read = parse_hss(saved(&session).as_bytes()).document;
    assert!(read.header.includes.is_empty());

    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(saved(&session), EPISODE);
}

#[test]
fn a_file_that_cannot_be_included_leaves_the_document_as_it_was() {
    let mut document = open(EPISODE, &files());
    let missing = [include("op.hss", 0, Some(0)), include("no.hss", 0, None)];
    assert!(include_from(&mut document, &missing, "ep.hss", &files()).is_err());
    assert_eq!(texts(&document).len(), 4);
    assert_eq!(encode(&document).unwrap().bytes, EPISODE.as_bytes());
}

#[test]
fn episode_direction_and_notes_are_written_beside_untouched_blocks() {
    let mut session = DocumentSession::new(open(EPISODE, &files()), false);
    let comment = line_of(session.document(), "x2b6t7mq", 0).id;
    let info = EpisodeInfo {
        episode: "04".to_owned(),
        language: "en".to_owned(),
        source_language: String::new(),
    };
    run(&mut session, |document| {
        set_episode_info(document, &info).is_ok()
            && set_style_direction(document, b"Default", TextDirection::Rtl).is_ok()
            && turn_into_note(document, comment).is_ok()
    });

    let written = saved(&session);
    let read = parse_hss(written.as_bytes());
    assert!(read.document.read_only.is_empty());
    let header = &read.document.header;
    assert_eq!(header.episode.as_deref(), Some("04"));
    assert_eq!(header.language.as_deref(), Some("en"));
    assert_eq!(header.source_language, None);
    assert!(written.contains("@k3m5x2qa 0:01.000 0:02.000\n"));
    assert!(written.contains("# The main font"));
    assert!(written.contains("direction: rtl"));
    assert!(written.contains("line: m2a3b4c5\n> Check the joke\n> again\n"));
    assert!(!written.contains("x2b6t7mq"));

    let binding = HssBinding::of(session.document()).unwrap();
    let note = binding.file_notes(session.document()).remove(0);
    let last = line_of(session.document(), "m2a3b4c5", 0).id;
    assert_eq!(note.text.about, NoteFor::Line(last));
    let done = FileNoteText {
        done: true,
        about: NoteFor::WholeFile,
        ..note.text.clone()
    };
    run(&mut session, |document| {
        edit_file_note(document, &note.id, &done).is_ok()
    });
    let again = open(&saved(&session), &files());
    let read = HssBinding::of(&again).unwrap().file_notes(&again);
    assert_eq!(read[0].text, done);

    run(&mut session, |document| {
        remove_file_note(document, &note.id).is_ok()
    });
    assert!(!saved(&session).contains("[note"));
    for _ in 0..3 {
        assert!(session.undo());
    }
    assert_eq!(saved(&session), EPISODE);
}

#[test]
fn a_note_on_a_new_line_and_a_timed_qc_note_keep_their_places() {
    let mut session = DocumentSession::new(open(EPISODE, &files()), false);
    let last = line_of(session.document(), "m2a3b4c5", 0);
    let mut line = None;
    run(&mut session, |document| {
        line = document.insert_line_after(last.id, &hikari_subtitle::SharedLine::new(last.clone()));
        line.is_some()
    });
    let line = line.unwrap();
    let qc = FileNoteText {
        kind: NoteKind::Qc,
        about: NoteFor::Line(line),
        section: Some("Timing".to_owned()),
        done: false,
        text_lines: vec!["Late".to_owned()],
    };
    run(&mut session, |document| {
        add_file_note(document, &qc).is_ok()
    });
    let timed = FileNoteText {
        about: NoteFor::Time(DocumentTime::from_microseconds(1_000_000)),
        ..qc.clone()
    };
    let mut copy = session.document().clone();
    assert!(add_file_note(&mut copy, &timed).is_err());

    let again = open(&saved(&session), &files());
    let read = HssBinding::of(&again).unwrap().file_notes(&again);
    let NoteFor::Line(found) = read[0].text.about else {
        panic!("the note lost its Line");
    };
    assert_eq!(again.row(found), session.document().row(line));
    assert_eq!(read[0].text.section, qc.section);
}
