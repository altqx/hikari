use crate::{MemoryIncludes, line_of, open};
use hikari_document::SubtitleDocument;
use hikari_hss::{HssDiagnosticKind, HssSeverity};
use hikari_hss_session::{FileProblemCause, FileProblems, NearestLine, include_from};
use std::collections::HashMap;

const BROKEN: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

nonsense

@x2b6t7mq 3 4
style: Default
layer: many
> There

[chapter c5k2m7qa] 1:99.2
name: End
";

type Found = (usize, usize, NearestLine);

fn nearest(problems: &FileProblems, document: &SubtitleDocument) -> Vec<Found> {
    let list = problems.list().iter();
    list.filter(|problem| problem.severity == HssSeverity::Error)
        .map(|problem| {
            let line = problems.nearest_line(problem, document).unwrap();
            let place = problem.place.as_ref().unwrap();
            (place.row, place.column, line)
        })
        .collect()
}

#[test]
fn an_error_leads_to_the_nearest_line_that_is_still_there() {
    let mut document = open(BROKEN, &MemoryIncludes(HashMap::new()));
    let problems = FileProblems::of(&document).unwrap();
    let first = line_of(&document, "k3m5x2qa", 0).id;
    let second = line_of(&document, "x2b6t7mq", 0).id;
    assert_eq!(
        nearest(&problems, &document),
        [
            (11, 1, NearestLine::Before(second)),
            (15, 8, NearestLine::At(second)),
            (18, 20, NearestLine::After(second)),
        ]
    );
    assert_eq!(
        problems.rows_around(11, 1),
        [
            (10, String::new()),
            (11, "nonsense".to_owned()),
            (12, String::new()),
        ]
    );

    assert!(document.remove_line(second));
    assert_eq!(
        nearest(&problems, &document),
        [(11, 1), (15, 8), (18, 20)].map(|(row, column)| (row, column, NearestLine::After(first)))
    );
}

#[test]
fn a_problem_leads_to_the_line_and_the_row_it_names() {
    const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

@x2b6t7mq 3 4
style: Default
group: g7x3m5ka
> There

@h4n6p3wc 5 6
style: Default
> Bye

[effect e3m6k2qa] gradient
source: k3m5x2qa

[effect e3m6k2qb] layers
source: k3m5x2qa
";
    let mut document = open(FILE, &MemoryIncludes(HashMap::new()));
    let problems = FileProblems::of(&document).unwrap();
    let find = |wanted: fn(&HssDiagnosticKind) -> bool| {
        let mut list = problems.list().iter();
        let of_text = |cause: &FileProblemCause| match cause {
            FileProblemCause::Source(kind) => wanted(kind),
            _ => false,
        };
        list.find(|problem| of_text(&problem.cause)).unwrap()
    };
    let no_group = find(|kind| matches!(kind, HssDiagnosticKind::DanglingReference { .. }));
    let place = no_group.place.as_ref().unwrap();
    assert_eq!((place.row, place.column), (13, 8));

    let two = find(|kind| matches!(kind, HssDiagnosticKind::DuplicateGeneratorForLine { .. }));
    let first = line_of(&document, "k3m5x2qa", 0).id;
    let last = line_of(&document, "h4n6p3wc", 0).id;
    let nearest = |document: &SubtitleDocument| problems.nearest_line(two, document);
    assert_eq!(nearest(&document), Some(NearestLine::At(first)));
    assert!(document.remove_line(first));
    assert_eq!(nearest(&document), Some(NearestLine::After(last)));
}

#[test]
fn a_byte_order_mark_is_not_in_the_first_row() {
    let document = open(
        &format!("\u{feff}{BROKEN}"),
        &MemoryIncludes(HashMap::new()),
    );
    let problems = FileProblems::of(&document).unwrap();
    assert_eq!(
        problems.rows_around(1, 0),
        [(1, "HikariSub Source 1".to_owned())]
    );
}

#[test]
fn what_is_said_of_an_included_file_goes_with_it() {
    const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa
playres: 1920 1080
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello
";
    const OP: &str = "HikariSub Source 1
playres: 640 480

[style Op]
font: 40 Arial

@b2b3c4d5 0 1
style: Op
> La la
";
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let mut document = open(FILE, &includes);
    let before = FileProblems::of(&document).unwrap();
    assert!(before.list().iter().any(|problem| matches!(
        problem.cause,
        FileProblemCause::Source(HssDiagnosticKind::IncludePlayResMismatch { .. })
    )));

    include_from(&mut document, &[], "ep.hss", &includes).unwrap();
    assert!(!before.is_of(&document));
    assert!(FileProblems::of(&document).unwrap().list().is_empty());
}
