use crate::{MemoryIncludes, line_of, open};
use hikari_document::SubtitleDocument;
use hikari_hss::HssSeverity;
use hikari_hss_session::{FileProblems, NearestLine};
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
