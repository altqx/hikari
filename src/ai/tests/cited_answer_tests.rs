#![forbid(unsafe_code)]

use hikari_ai::cited_answer::{CitationSpan, cited_answer_html, site_of};

fn shown_plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let bytes = html.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            in_tag = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'>' {
            in_tag = false;
            i += 1;
            continue;
        }
        if !in_tag {
            if html[i..].starts_with("&nbsp;") {
                out.push(' ');
                i += 6;
                continue;
            }
            if html[i..].starts_with("&amp;") {
                out.push('&');
                i += 5;
                continue;
            }
            if html[i..].starts_with("&lt;") {
                out.push('<');
                i += 4;
                continue;
            }
            if html[i..].starts_with("&gt;") {
                out.push('>');
                i += 4;
                continue;
            }
            if html[i..].starts_with("&quot;") {
                out.push('"');
                i += 6;
                continue;
            }
            if html[i..].starts_with("&#39;") {
                out.push('\'');
                i += 5;
                continue;
            }
            if let Some(ch) = html[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
        }
        i += 1;
    }
    out
}

// parity: CitedAnswerTests::aChipFollowsEachCitedSpanInOrder
#[test]
fn a_chip_follows_each_cited_span_in_order() {
    let text = "Aimer sings. Kalafina too.";
    let html = cited_answer_html(
        text,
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
        "#808080",
        "#000000",
    );
    assert_eq!(shown_plain_text(&html), "Aimer sings. 1  Kalafina too. 2 ");
    let first = html.find("href=\"cite:1\"").expect("cite:1 link");
    let second = html.find("href=\"cite:2\"").expect("cite:2 link");
    assert!(first < second);
}

// parity: CitedAnswerTests::theAnswersTextIsEscapedAndKeepsItsLines
#[test]
fn the_answers_text_is_escaped_and_keeps_its_lines() {
    let html = cited_answer_html(
        "<b>a</b>\nb & c",
        &[CitationSpan {
            start: 0,
            end: 3,
            index: 1,
        }],
        "#808080",
        "#000000",
    );
    assert!(!html.contains("<b>"));
    assert!(html.contains("white-space:pre-wrap"));
    assert_eq!(shown_plain_text(&html), "<b> 1 a</b>\nb & c");
}

// parity: CitedAnswerTests::spansOffTheTextOrInsideAPairGetNoChip
#[test]
fn spans_off_the_text_or_inside_a_pair_get_no_chip() {
    let text = "Hi \u{1F600}!";
    let invalid = cited_answer_html(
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
        "#808080",
        "#000000",
    );
    assert_eq!(shown_plain_text(&invalid), text);

    let after_emoji = text.len() - 1;
    let valid = cited_answer_html(
        text,
        &[CitationSpan {
            start: 0,
            end: after_emoji,
            index: 1,
        }],
        "#808080",
        "#000000",
    );
    assert_eq!(shown_plain_text(&valid), "Hi \u{1F600} 1 !");
}

// parity: CitedAnswerTests::theSiteIsTheHostWithoutWww
#[test]
fn the_site_is_the_host_without_www() {
    assert_eq!(site_of("https://www.example.org/a?b"), "example.org");
    assert_eq!(
        site_of("https://ja.wikipedia.org/wiki/x"),
        "ja.wikipedia.org"
    );
    assert_eq!(site_of("not a url"), "not a url");
}
