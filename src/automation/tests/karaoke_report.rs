#![forbid(unsafe_code)]

use hikari_automation::{karaoke_report_details, karaoke_report_summary, read_karaoke_report};

// parity: KaraokeReportTests::readsOnlyItsOwnReport
#[test]
fn reads_only_its_own_report() {
    assert!(read_karaoke_report("").is_none());
    assert!(read_karaoke_report("not json").is_none());
    assert!(read_karaoke_report(r#"{"report":"something else","version":1}"#).is_none());
    assert!(read_karaoke_report(r#"{"report":"karaoke-templater","version":2}"#).is_none());

    let r = read_karaoke_report(concat!(
        r#"{"report":"karaoke-templater","version":1,"mode":"selected","seconds":1.5,"prepare_seconds":0.25,"#,
        r#""karaoke_lines":2,"generated":30,"problems":1,"templates":["#,
        r#"{"line":1,"effect":"code once","style":"Default","seconds":0.0004,"generated":0},"#,
        r#"{"line":2,"effect":"template syl","style":"Romaji","seconds":0.75,"generated":24},"#,
        r#"{"line":3,"effect":"template line","style":"Romaji","seconds":1.25,"generated":6}]}"#
    ))
    .expect("valid karaoke report");

    assert!(r.selected);
    assert_eq!(r.karaoke_lines, 2);
    assert_eq!(r.generated, 30);
    assert_eq!(r.problems, 1);
    assert_eq!(r.templates.len(), 3);
    assert_eq!(r.templates[1].effect, "template syl");
    assert_eq!(r.templates[1].generated, 24);

    let summary = karaoke_report_summary(&r);
    assert_eq!(
        summary,
        "Karaoke template: 30 line(s) generated from 2 karaoke line(s) in 1.50 s. 1 template problem(s): see the log."
    );
    let details_text = karaoke_report_details(&r);
    let details: Vec<&str> = details_text.lines().collect();
    assert_eq!(
        details,
        vec![
            summary.as_str(),
            "Measuring the karaoke lines: 250 ms",
            "Template line 3 (template line, Romaji): 1.25 s, 6 line(s) generated",
            "Template line 2 (template syl, Romaji): 750 ms, 24 line(s) generated",
            "Code line 1 (code once, Default): 0.4 ms",
        ]
    );
}
