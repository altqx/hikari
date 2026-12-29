use hikari_ai::cited_answer::{CitationSpan, CitedSegment, cited_segments, site_of};

fn text_segment(text: &str) -> CitedSegment {
    CitedSegment::Text(text.to_owned())
}

#[test]
fn a_chip_follows_each_cited_span_in_order() {
    let segments = cited_segments(
        "Aimer sings. Kalafina too.",
        &[
            CitationSpan {
                start: 13,
                end: 26,
                index: 2,
            },
            CitationSpan {
                start: 0,
                end: 12,
                index: 1,
            },
        ],
    );
    assert_eq!(
        segments,
        [
            text_segment("Aimer sings."),
            CitedSegment::Chip { index: 1 },
            text_segment(" Kalafina too."),
            CitedSegment::Chip { index: 2 },
        ]
    );
}

#[test]
fn spans_off_the_text_or_inside_a_pair_get_no_chip() {
    let text = "Hi \u{1F600}!";
    let invalid = cited_segments(
        text,
        &[
            CitationSpan {
                start: 0,
                end: 4,
                index: 1,
            },
            CitationSpan {
                start: 0,
                end: 99,
                index: 2,
            },
            CitationSpan {
                start: 2,
                end: 2,
                index: 3,
            },
            CitationSpan {
                start: 0,
                end: 3,
                index: 0,
            },
        ],
    );
    assert_eq!(invalid, [text_segment(text)]);

    let after_emoji = text.len() - 1;
    let valid = cited_segments(
        text,
        &[CitationSpan {
            start: 0,
            end: after_emoji,
            index: 1,
        }],
    );
    assert_eq!(
        valid,
        [
            text_segment("Hi \u{1F600}"),
            CitedSegment::Chip { index: 1 },
            text_segment("!"),
        ]
    );
}

#[test]
fn the_site_is_the_host_without_www() {
    assert_eq!(site_of("https://www.example.org/a?b"), "example.org");
    assert_eq!(
        site_of("https://ja.wikipedia.org/wiki/x"),
        "ja.wikipedia.org"
    );
    assert_eq!(site_of("not a url"), "not a url");
}
