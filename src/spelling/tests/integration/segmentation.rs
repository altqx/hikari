use hikari_spelling::{
    SpellMarkKind, check_text_and_brackets, is_all_upper_case, legacy_case_mapping,
    legacy_spelling_text, right_case,
};
use hikari_subtitle::SubtitleFormat;

fn words(text: &str) -> Vec<(&str, bool, bool)> {
    legacy_spelling_text(false)
        .segment
        .segment(text)
        .into_iter()
        .map(|s| (&text[s.start..s.end], s.letters, s.number))
        .collect()
}

// parity: LegacyWordSegmentation.FollowsIcuWordRules
#[test]
fn follows_icu_word_rules() {
    assert_eq!(
        words("don't 3.14 abc123, 42!"),
        vec![
            ("don't", true, false),
            (" ", false, false),
            ("3.14", false, true),
            (" ", false, false),
            ("abc123", false, true),
            (",", false, false),
            (" ", false, false),
            ("42", false, true),
            ("!", false, false),
        ]
    );
    assert_eq!(words("4ever"), vec![("4ever", true, false)]);

    let pl = words("Zażółć 世界");
    assert_eq!(pl.len(), 3);
    assert_eq!(pl[0], ("Zażółć", true, false));
    assert_eq!(pl[2], ("世界", true, false));
    assert_eq!(
        words("ภาษา สวัสดี"),
        vec![
            ("ภาษา", true, false),
            (" ", false, false),
            ("สวัสดี", true, false),
        ]
    );

    let gothic = "a \u{10330}\u{10331} b";
    let segments = legacy_spelling_text(false).segment.segment(gothic);
    assert_eq!(segments.len(), 5);
    assert_eq!(
        &gothic[segments[2].start..segments[2].end],
        "\u{10330}\u{10331}"
    );
    assert!(segments[2].letters);
    assert_eq!(&gothic[segments[4].start..segments[4].end], "b");
    assert!(words("").is_empty());
}

// parity: LegacyWordSegmentation.TagAwareMarks
#[test]
fn tag_aware_marks() {
    let spelling = legacy_spelling_text(false);
    let dictionary = ["gęślą", "don't"];
    let text = r"{\i1}Zażółć{\i0} gęślą don't\Ndont {\p1}m 0 0{\p0}";
    let marks = check_text_and_brackets(
        text,
        SubtitleFormat::Ass,
        &spelling.segment,
        Some(|w: &str| dictionary.contains(&w)),
        None,
    );
    assert_eq!(marks.marks.len(), 2);
    assert_eq!(&text[marks.marks[0].range.clone()], "Zażółć");
    assert_eq!(&text[marks.marks[1].range.clone()], "dont");
    match &marks.marks[0].kind {
        SpellMarkKind::Misspell(m) => assert_eq!(m.word, "Zażółć"),
        SpellMarkKind::Bracket => panic!("expected misspell"),
    }

    assert_eq!(right_case("żółw", "Zólw", spelling.cases), "żółw");
    assert!(!is_all_upper_case("ŻÓŁW", spelling.cases));
    let every_letter = legacy_spelling_text(true);
    assert_eq!(right_case("żółw", "Zólw", every_letter.cases), "Żółw");
    assert!(is_all_upper_case("ŻÓŁW", every_letter.cases));
}

// parity: LegacyCaseMapping.FollowsTheInterfaceLanguage
#[test]
fn follows_the_interface_language() {
    let c = legacy_case_mapping(false);
    assert_eq!(c.to_lower('A'), 'a');
    assert_eq!(c.to_upper('z'), 'Z');
    assert_eq!(c.to_lower('Ł'), 'Ł');
    assert_eq!(c.to_upper('ł'), 'ł');
    assert_eq!(c.to_lower('À'), 'À');
    assert!(!c.is_upper('Ł'));
    assert!(c.is_upper('Q'));

    let e = legacy_case_mapping(true);
    assert_eq!(e.to_lower('Ł'), 'ł');
    assert_eq!(e.to_upper('ł'), 'Ł');
    assert_eq!(e.to_lower('Σ'), 'σ');
    assert!(e.is_upper('Ł'));
}
