use hikari_grammar::{
    CheckedText, byte_to_utf16, checked_text, group_ids, group_of_rule, linter_switches,
    mapped_replace, project, raw_range, replace, rules,
};
use hikari_subtitle::SubtitleFormat;

fn raw_under<'a>(raw: &'a str, text: &CheckedText, word: &str) -> &'a str {
    let byte_at = text.text.find(word).expect("word in checked text");
    let start = byte_to_utf16(&text.text, byte_at);
    let end = byte_to_utf16(&text.text, byte_at + word.len());
    let range = raw_range(text, start, end).expect("raw range");
    &raw[range]
}

fn switch_of(switches: &[(&str, bool)], rule: &str) -> bool {
    switches
        .iter()
        .find(|(name, _)| *name == rule)
        .unwrap_or_else(|| panic!("missing rule {rule}"))
        .1
}

// parity: Grammar.OverridesAreLeftOutAndFindingsMapBackUnderTheRawText
#[test]
fn overrides_are_left_out_and_findings_map_back_under_the_raw_text() {
    let raw = r"{\i1}Their{\i0} going to the store, I has a apple.";
    let text = checked_text(raw, SubtitleFormat::Ass);
    assert_eq!(text.text, "Their going to the store, I has a apple.");
    assert_eq!(text.raw.len(), text.text.encode_utf16().count());
    assert_eq!(raw_range(&text, 0, 5), Some(5..10));
    assert_eq!(raw_under(raw, &text, "has"), "has");
    assert_eq!(raw_under(raw, &text, "Their going"), r"Their{\i0} going");
}

// parity: Grammar.DrawingsAndMalformedSpansAreNeverChecked
#[test]
fn drawings_and_malformed_spans_are_never_checked() {
    let drawing = checked_text(
        r"{\p1}m 0 0 l 100 0 100 100 0 100{\p0}",
        SubtitleFormat::Ass,
    );
    assert_eq!(drawing.text, " ");
    let mixed = r"Hello {\p1}m 0 0 l 1 1{\p0}world";
    let text = checked_text(mixed, SubtitleFormat::Ass);
    assert_eq!(text.text, "Hello  world");
    assert_eq!(raw_under(mixed, &text, "world"), "world");
    let malformed = checked_text("a {broken", SubtitleFormat::Ass);
    assert!(!malformed.text.contains("broken"));
}

// parity: Grammar.OffsetsAreTheHiddenTagProjections
#[test]
fn offsets_are_the_hidden_tag_projections() {
    let raw = r"{\i1}I has{\i0}\Na {\p1}m 0 0{\p0}apple";
    let text = checked_text(raw, SubtitleFormat::Ass);
    let projection = project(raw);
    assert_eq!(text.utf16_len(), projection.display_utf16_len());
    let byte_at = text.text.find("has").unwrap();
    let at = byte_to_utf16(&text.text, byte_at);
    assert_eq!(&projection.text[byte_at..byte_at + 3], "has");
    let replaced = mapped_replace(raw, at, at + 3, "have").unwrap();
    assert_eq!(replaced, r"{\i1}I have{\i0}\Na {\p1}m 0 0{\p0}apple");
}

// parity: Grammar.AssSuggestionsKeepTheTagsAndReturnTheRawCaret
#[test]
fn ass_suggestions_keep_the_tags_and_return_the_raw_caret() {
    let raw = r"I {\i1}has{\i0} a apple";
    let replaced = replace(raw, SubtitleFormat::Ass, 2, 5, "have").unwrap();
    assert_eq!(replaced.raw, r"I {\i1}have{\i0} a apple");
    assert_eq!(replaced.caret, 11);
    assert!(replace(raw, SubtitleFormat::Ass, 2, 2, "x").is_none());
    assert!(replace(raw, SubtitleFormat::Ass, 2, 5, "{x}").is_none());
}

// parity: Grammar.SrtLeavesItsAngleTagsOutAndChecksBraces
#[test]
fn srt_leaves_its_angle_tags_out_and_checks_braces() {
    let raw = r#"<font face="tomorow">I has a apple.</font>\N{see you tomorow}"#;
    let text = checked_text(raw, SubtitleFormat::Srt);
    assert_eq!(text.text, "I has a apple. {see you tomorow}");
    assert_eq!(text.raw.len(), text.text.encode_utf16().count());
    assert_eq!(raw_under(raw, &text, "apple. {"), r"apple.</font>\N{");

    let at = byte_to_utf16(&text.text, text.text.find("a apple").unwrap());
    let replaced = replace(raw, SubtitleFormat::Srt, at, at + 1, "an").unwrap();
    assert_eq!(
        replaced.raw,
        r#"<font face="tomorow">I has an apple.</font>\N{see you tomorow}"#
    );
    assert_eq!(replaced.caret, raw.find("a apple").unwrap() + 2);

    let italic = "<i>Their</i> going";
    let both = checked_text(italic, SubtitleFormat::Srt);
    assert_eq!(both.text, "Their going");
    let joined = replace(italic, SubtitleFormat::Srt, 0, 11, "They're going").unwrap();
    assert_eq!(joined.raw, "<i>They're going</i>");

    assert!(replace(raw, SubtitleFormat::Srt, at, at + 1, "<b>an").is_none());
    let unclosed = checked_text("a <b", SubtitleFormat::Srt);
    assert_eq!(unclosed.text, "a  ");
    assert!(replace("a <b", SubtitleFormat::Srt, 1, 3, "x").is_none());
}

// parity: Grammar.LineFormatsLeaveBracesOutAndReadTheBarAsASpace
#[test]
fn line_formats_leave_braces_out_and_read_the_bar_as_a_space() {
    let raw = "{y:i}I has|a apple";
    for format in [
        SubtitleFormat::MicroDvd,
        SubtitleFormat::TmPlayer,
        SubtitleFormat::Mpl2,
    ] {
        let text = checked_text(raw, format);
        assert_eq!(text.text, "I has a apple");
        assert_eq!(raw_under(raw, &text, "has a"), "has|a");
        let replaced = replace(raw, format, 2, 5, "have").unwrap();
        assert_eq!(replaced.raw, "{y:i}I have|a apple");
        assert!(replace(raw, format, 2, 5, "ha|ve").is_none());
    }
}

// parity: Grammar.EveryRuleIsInOneOfHarpersFifteenGroups
#[test]
fn every_rule_is_in_one_of_harpers_fifteen_groups() {
    assert_eq!(group_ids().len(), 15);
    assert_eq!(group_ids().first(), Some(&"properNouns"));
    assert_eq!(group_ids().last(), Some(&"miscellaneous"));
    assert_eq!(rules().len(), 961);
    for rule in rules() {
        assert!(usize::from(rule.group) < group_ids().len(), "{}", rule.name);
    }
    assert_eq!(group_ids()[group_of_rule("AnA").unwrap()], "miscellaneous");
    assert_eq!(
        group_ids()[group_of_rule("SpellCheck").unwrap()],
        "spellingAndOrthography"
    );
    assert_eq!(
        group_ids()[group_of_rule("PronounVerbAgreement").unwrap()],
        "pronounsAndPossession"
    );
    assert_eq!(
        group_ids()[group_of_rule("SentenceCapitalization").unwrap()],
        "capitalizationAndCase"
    );
    assert!(group_of_rule("NoSuchRule").is_none());
}

// parity: Grammar.SwitchesFollowTheGroupsAndHarpersDefaults
#[test]
fn switches_follow_the_groups_and_harpers_defaults() {
    let mut on = [true; 15];
    let switches = linter_switches(&on, false);
    assert_eq!(switches.len(), rules().len());
    assert!(switch_of(&switches, "AnA"));
    assert!(switch_of(&switches, "SpellCheck"));
    assert!(!switch_of(&switches, "NoOxfordComma"));
    assert!(switch_of(&switches, "OxfordComma"));
    assert!(!switch_of(&switches, "SentenceCapitalization"));
    assert!(switch_of(&switches, "Spaces"));

    on[group_of_rule("AnA").unwrap()] = false;
    let switches = linter_switches(&on, false);
    assert!(!switch_of(&switches, "AnA"));
    assert!(switch_of(&switches, "PronounVerbAgreement"));

    let switches = linter_switches(&[true; 15], true);
    assert!(!switch_of(&switches, "SpellCheck"));
    assert!(switch_of(&switches, "RepeatedWords"));

    let switches = linter_switches(&[false; 15], false);
    assert!(switches.iter().all(|(_, enabled)| !enabled));
}
