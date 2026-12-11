use std::sync::{Arc, Mutex};

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_seams::{ProblemMarkersStore, ProblemSeverity as SeamSeverity};
use hikari_subtitle::{LineId, SharedLine};
use hikari_tools::problems::{
    MOST_PROBLEMS_PER_DOCUMENT, Problem, ProblemField, ProblemSeverity, Problems,
};
use hikari_tools::qc_notes::{QcNote, set_document_qc_notes};

const SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second
";

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn on(document: &SubtitleDocument, line: u64, message: &str) -> Problem {
    let against = document
        .line(LineId(line))
        .map(|l| l.text.clone())
        .unwrap_or_default();
    Problem {
        line: LineId(line),
        message: message.to_owned(),
        against,
        ..Problem::default()
    }
}

type ChangeLog = Arc<Mutex<Vec<(u64, Vec<String>)>>>;

struct Fixture {
    document: SubtitleDocument,
    problems: Problems,
    changes: ChangeLog,
}

impl Fixture {
    fn new() -> Self {
        let changes = Arc::new(Mutex::new(Vec::new()));
        let mut problems = Problems::new();
        let sink = Arc::clone(&changes);
        problems.set_observer(move |doc, sources| {
            sink.lock().expect("lock").push((doc, sources));
        });
        Self {
            document: load(SCRIPT),
            problems,
            changes,
        }
    }

    fn take_changes(&self) -> Vec<(u64, Vec<String>)> {
        std::mem::take(&mut *self.changes.lock().expect("lock"))
    }
}

fn set_line_text(document: &mut SubtitleDocument, id: LineId, text: &[u8]) {
    let existing = document.line(id).expect("line");
    let mut next = (**existing).clone();
    next.text = text.to_vec();
    next.edited = true;
    document.replace_line(SharedLine::new(next));
}

// parity: ProblemsTest.SetReplacesOneSetAndKeepsTheOthers
#[test]
fn set_replaces_one_set_and_keeps_the_others() {
    let mut f = Fixture::new();
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one"), on(&f.document, 2, "two")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "grammar",
        vec![on(&f.document, 1, "three")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 2, "four")],
    ));
    let held = f.problems.of(1);
    assert_eq!(held.len(), 2);
    assert_eq!(held[0].set, "default");
    assert_eq!(held[0].problem.message, "four");
    assert_eq!(held[1].set, "grammar");
    assert_eq!(f.problems.name("x"), "X");
    assert_eq!(
        f.take_changes(),
        vec![
            (1, vec!["x".to_owned()]),
            (1, vec!["x".to_owned()]),
            (1, vec!["x".to_owned()]),
        ]
    );
}

// parity: ProblemsTest.IdsStayWhileTheProblemLivesAndAreNeverReused
#[test]
fn ids_stay_while_the_problem_lives_and_are_never_reused() {
    let mut f = Fixture::new();
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one")],
    ));
    let first = f.problems.of(1)[0].id.clone();
    assert!(first.len() <= 64);
    assert!(f.problems.set(
        "plugin:y",
        "y",
        "Y",
        1,
        "default",
        vec![on(&f.document, 2, "two")],
    ));
    assert_eq!(f.problems.of(1)[0].id, first);
    assert!(f.problems.find(1, &first).is_some());
    assert!(f.problems.find(2, &first).is_none());
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one")],
    ));
    assert_ne!(f.problems.of(1)[0].id, first);
    assert!(f.problems.find(1, &first).is_none());
    assert!(f.problems.gave(&first));
    assert!(!f.problems.gave("p999"));
    assert!(!f.problems.gave("nope"));
}

// parity: ProblemsTest.ClearBySetDocumentOrAllAndCount
#[test]
fn clear_by_set_document_or_all_and_count() {
    let mut f = Fixture::new();
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one"), on(&f.document, 2, "two")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "grammar",
        vec![on(&f.document, 1, "three")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        2,
        "default",
        vec![on(&f.document, 1, "four")],
    ));
    f.take_changes();
    assert_eq!(f.problems.clear("x", Some(1), Some("grammar")), 1);
    assert_eq!(f.problems.clear("x", Some(1), Some("grammar")), 0);
    assert_eq!(f.problems.clear("x", None, None), 3);
    assert!(f.problems.of(1).is_empty());
    assert!(f.problems.of(2).is_empty());
    assert_eq!(f.problems.name("x"), "");
    assert_eq!(
        f.take_changes(),
        vec![
            (1, vec!["x".to_owned()]),
            (1, vec!["x".to_owned()]),
            (2, vec!["x".to_owned()]),
        ]
    );
}

// parity: ProblemsTest.AnEmptySetClearsAndTellsOnlyWhenSomethingWent
#[test]
fn an_empty_set_clears_and_tells_only_when_something_went() {
    let mut f = Fixture::new();
    assert!(f.problems.set("plugin:x", "x", "X", 1, "default", vec![]));
    assert!(f.take_changes().is_empty());
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one")],
    ));
    assert!(f.problems.set("plugin:x", "x", "X", 1, "default", vec![]));
    assert!(f.problems.of(1).is_empty());
    assert_eq!(f.take_changes().len(), 2);
}

// parity: ProblemsTest.ClearOwnerDropsEverySourceItHolds
#[test]
fn clear_owner_drops_every_source_it_holds() {
    let mut f = Fixture::new();
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "plugin:x/ltex",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "two")],
    ));
    assert!(f.problems.set(
        "plugin:y",
        "y",
        "Y",
        1,
        "default",
        vec![on(&f.document, 2, "three")],
    ));
    f.take_changes();
    f.problems.clear_owner("plugin:x");
    assert_eq!(f.problems.of(1).len(), 1);
    assert_eq!(f.problems.of(1)[0].source, "y");
    assert_eq!(
        f.take_changes(),
        vec![(1, vec!["plugin:x/ltex".to_owned(), "x".to_owned()])]
    );
}

// parity: ProblemsTest.RefreshDropsChangedFieldsAndDeletedLines
#[test]
fn refresh_drops_changed_fields_and_deleted_lines() {
    let mut f = Fixture::new();
    let mut translation = on(&f.document, 2, "tl");
    translation.field = ProblemField::Translation;
    translation.against.clear();
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![
            on(&f.document, 1, "one"),
            on(&f.document, 2, "two"),
            translation,
        ],
    ));
    assert!(f.problems.set(
        "plugin:y",
        "y",
        "Y",
        1,
        "default",
        vec![on(&f.document, 1, "three")],
    ));
    f.problems.refresh(1, &f.document);
    f.take_changes();
    f.problems.refresh(1, &f.document);
    assert!(f.take_changes().is_empty());

    set_line_text(&mut f.document, LineId(2), b"changed");
    f.problems.refresh(1, &f.document);
    assert_eq!(f.problems.of(1).len(), 3);
    assert_eq!(f.take_changes(), vec![(1, vec!["x".to_owned()])]);

    assert!(f.document.remove_line(LineId(1)));
    f.problems.refresh(1, &f.document);
    assert_eq!(f.problems.of(1).len(), 1);
    assert_eq!(f.problems.of(1)[0].problem.message, "tl");
    assert_eq!(
        f.take_changes(),
        vec![(1, vec!["x".to_owned(), "y".to_owned()])]
    );
}

// parity: ProblemsTest.RefreshTellsWhenTheOpenQcNotesChange
#[test]
fn refresh_tells_when_the_open_qc_notes_change() {
    let mut f = Fixture::new();
    f.problems.refresh(1, &f.document);
    assert!(f.take_changes().is_empty());
    assert!(set_document_qc_notes(
        &mut f.document,
        vec![QcNote {
            ms: 1_500,
            section: b"TLC".to_vec(),
            done: false,
            text: b"odd".to_vec(),
        }]
    ));
    f.problems.refresh(1, &f.document);
    assert_eq!(f.take_changes(), vec![(1, vec!["qc".to_owned()])]);

    assert!(set_document_qc_notes(
        &mut f.document,
        vec![QcNote {
            ms: 1_500,
            section: b"TLC".to_vec(),
            done: true,
            text: b"odd".to_vec(),
        }]
    ));
    f.problems.refresh(1, &f.document);
    assert_eq!(f.take_changes(), vec![(1, vec!["qc".to_owned()])]);
}

// parity: ProblemsTest.AnOwnerHoldsAtMostTwentyThousandPerDocument
#[test]
fn an_owner_holds_at_most_twenty_thousand_per_document() {
    let mut f = Fixture::new();
    let many = vec![on(&f.document, 1, "m"); MOST_PROBLEMS_PER_DOCUMENT - 1];
    assert!(f.problems.set("plugin:x", "x", "X", 1, "default", many));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "other",
        vec![on(&f.document, 1, "m")],
    ));
    assert!(!f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "third",
        vec![on(&f.document, 1, "m")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "other",
        vec![on(&f.document, 1, "m")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        2,
        "third",
        vec![on(&f.document, 1, "m")],
    ));
    assert!(f.problems.set(
        "plugin:y",
        "y",
        "Y",
        1,
        "default",
        vec![on(&f.document, 1, "m")],
    ));
    assert_eq!(f.problems.of(1).len(), MOST_PROBLEMS_PER_DOCUMENT + 1);
}

// parity: ProblemsTest.KeepOnlyForgetsClosedDocumentsQuietly
#[test]
fn keep_only_forgets_closed_documents_quietly() {
    let mut f = Fixture::new();
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&f.document, 1, "one")],
    ));
    assert!(f.problems.set(
        "plugin:x",
        "x",
        "X",
        2,
        "default",
        vec![on(&f.document, 1, "two")],
    ));
    f.take_changes();
    f.problems.keep_only(&[2]);
    assert!(f.problems.of(1).is_empty());
    assert_eq!(f.problems.of(2).len(), 1);
    assert!(f.take_changes().is_empty());
}

// parity: ProblemsTest.ForEachVisitsHeldProblemsInPlaceWithoutCopying
#[test]
fn for_each_visits_held_problems_in_place_without_copying() {
    let mut f = Fixture::new();
    assert!(f.problems.set(
        "plugin:a",
        "a",
        "Source A",
        1,
        "s1",
        vec![on(&f.document, 1, "one"), on(&f.document, 2, "two")],
    ));
    assert!(f.problems.set(
        "plugin:b",
        "b",
        "Source B",
        1,
        "s2",
        vec![on(&f.document, 1, "three")],
    ));
    let copied = f.problems.of(1);
    let mut ids = Vec::new();
    let mut names = Vec::new();
    f.problems.for_each(1, |held, source_name| {
        assert!(std::ptr::eq(
            held,
            f.problems.find(1, &held.id).expect("find")
        ));
        ids.push(held.id.clone());
        names.push(source_name.to_owned());
    });
    assert_eq!(ids.len(), copied.len());
    for (got, want) in ids.iter().zip(copied.iter()) {
        assert_eq!(got, &want.id);
    }
    assert_eq!(names, vec!["Source A", "Source A", "Source B"]);
}

// parity: ProblemsTest.RefreshDoesNotScanAllLinesWhenProblemsAreHeld
#[test]
fn refresh_does_not_scan_all_lines_when_problems_are_held() {
    let mut script = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    for i in 0..5_000 {
        script.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line {i}\n"
        ));
    }
    let mut document = load(&script);
    let mut problems = Problems::new();
    let changes = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&changes);
    problems.set_observer(move |doc, sources| {
        sink.lock().expect("lock").push((doc, sources));
    });
    assert!(problems.set(
        "plugin:x",
        "x",
        "X",
        1,
        "default",
        vec![on(&document, 1, "one")],
    ));
    problems.refresh(1, &document);
    changes.lock().expect("lock").clear();

    set_line_text(&mut document, LineId(2), b"untouched by problem");
    problems.refresh(1, &document);
    assert!(changes.lock().expect("lock").is_empty());
    assert_eq!(problems.of(1).len(), 1);
}

#[test]
fn projects_problems_including_hints_and_qc_into_seams_store() {
    let mut f = Fixture::new();
    let mut hint = on(&f.document, 1, "style hint");
    hint.severity = ProblemSeverity::Hint;
    hint.from = Some(0);
    hint.to = Some(5);
    assert!(
        f.problems
            .set("plugin:x", "x", "X", 1, "default", vec![hint])
    );
    assert!(set_document_qc_notes(
        &mut f.document,
        vec![QcNote {
            ms: 3_500,
            section: b"TLC".to_vec(),
            done: false,
            text: b"check".to_vec(),
        }]
    ));
    f.problems.refresh(1, &f.document);

    let mut store = ProblemMarkersStore::new();
    f.problems.project_into(1, &f.document, 7, &mut store);
    let snap = store.snapshot();
    assert_eq!(snap.document_revision(), 7);
    assert_eq!(snap.worst_severity(LineId(1)), Some(SeamSeverity::Hint));
    assert_eq!(snap.worst_severity(LineId(2)), Some(SeamSeverity::Warning));
    assert_eq!(snap.counts_by_severity().hint, 1);
    assert_eq!(snap.counts_by_severity().warning, 1);
    assert_eq!(snap.for_line(LineId(1))[0].byte_range, Some(0..5));
}
