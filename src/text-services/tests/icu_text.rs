use hikari_text_services::{
    CaseKind, Direction, TextServices, balanced_break, change_case, move_break, remove_breaks,
};
use std::collections::BTreeSet;

fn grapheme_set(text: &str, services: &TextServices) -> BTreeSet<usize> {
    services.grapheme_boundaries(text).into_iter().collect()
}

fn shown_length(prefix: &str) -> f64 {
    prefix.chars().count() as f64
}

// parity: IcuText.CaseMappingIsFullAndLocaleFree
#[test]
fn case_mapping_is_full_and_locale_free() {
    let s = TextServices::new();
    assert_eq!(s.upper("straße i"), "STRASSE I");
    assert_eq!(s.lower("ÉLAN ΟΔΟΣ"), "élan οδος");
    assert_eq!(
        change_case("élan vital of the ẞ", CaseKind::Title, &s),
        "Élan Vital of the ẞ"
    );
}

// parity: IcuText.ThaiAndCjkBreaksFallBetweenGraphemes
#[test]
fn thai_and_cjk_breaks_fall_between_graphemes() {
    let s = TextServices::new();
    for text in ["ภาษาไทยง่ายนิดเดียวครับ", "日本語のテキストです"]
    {
        let breaks = s.line_breaks(text);
        assert!(!breaks.is_empty(), "expected break points for {text}");
        let graphemes = grapheme_set(text, &s);
        for b in breaks {
            assert!(b > 0);
            assert!(b < text.len());
            assert!(graphemes.contains(&b), "break {b} not on grapheme boundary");
        }
    }
}

// parity: IcuText.BalancedBreakInThaiKeepsTheText
#[test]
fn balanced_break_in_thai_keeps_the_text() {
    let s = TextServices::new();
    let thai = "ภาษาไทยง่ายนิดเดียวครับ";
    let broken = balanced_break(thai, &s, shown_length);
    let at = broken.find("\\N").expect("balanced break inserts \\N");
    assert!(broken[at + 2..].find("\\N").is_none());
    let mut joined = String::with_capacity(broken.len() - 2);
    joined.push_str(&broken[..at]);
    joined.push_str(&broken[at + 2..]);
    assert_eq!(joined, thai);
    assert!(grapheme_set(thai, &s).contains(&at));
    assert_eq!(remove_breaks(&broken, &s), thai);
}

// parity: IcuText.RemovingABreakAddsASpaceOnlyWhereTheScriptNeedsOne
#[test]
fn removing_a_break_adds_a_space_only_where_the_script_needs_one() {
    let s = TextServices::new();
    assert_eq!(remove_breaks("日本\\N語", &s), "日本語");
    assert_eq!(remove_breaks("one\\Ntwo", &s), "one two");
    assert!(move_break("日本語です", Direction::Right, &s).contains("\\N"));
}
