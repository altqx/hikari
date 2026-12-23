#![forbid(unsafe_code)]

use hikari_automation::read_karaoke_report;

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
}
