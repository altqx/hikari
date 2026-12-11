use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, DraftChange, Selection};
use hikari_grammar::{
    CheckedText, byte_to_utf16, checked_text, context_after, context_before, group_ids,
    group_of_rule, linter_switches, mapped_replace, plain_message, project, raw_range, replace,
    replace_grammar, rules,
};
use hikari_subtitle::{DocumentTime, SubtitleFormat};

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

// parity: Grammar.LineBreaksAndHardSpacesAreSpaces
#[test]
fn line_breaks_and_hard_spaces_are_spaces() {
    let raw = r"I has\Na apple\hnow\nthen";
    let text = checked_text(raw, SubtitleFormat::Ass);
    assert_eq!(text.text, "I has a apple now then");
    assert_eq!(raw_under(raw, &text, "has a"), r"has\Na");
    assert_eq!(raw_under(raw, &text, "apple now"), r"apple\hnow");
}

// parity: Grammar.KaraokeTagsAreSkippedLikeAnyOverride
#[test]
fn karaoke_tags_are_skipped_like_any_override() {
    let raw = r"{\k20}I {\k30}has {\k25}a {\k40}apple";
    let text = checked_text(raw, SubtitleFormat::Ass);
    assert_eq!(text.text, "I has a apple");
    assert_eq!(raw_range(&text, 2, 5), Some(14..17));
    assert_eq!(raw_under(raw, &text, "a apple"), r"a {\k40}apple");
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

// parity: Grammar.PositionsAreUtf16Units
#[test]
fn positions_are_utf16_units() {
    let raw = "{\\b1}\u{1F600} dont";
    let text = checked_text(raw, SubtitleFormat::Ass);
    assert_eq!(text.text, "\u{1F600} dont");
    assert_eq!(raw_under(raw, &text, "dont"), "dont");
    let byte_range = raw_range(&text, 3, 7).expect("dont range");
    assert_eq!(&raw[byte_range.clone()], "dont");
    assert_eq!(
        (
            byte_to_utf16(raw, byte_range.start),
            byte_to_utf16(raw, byte_range.end)
        ),
        (8, 12)
    );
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

// parity: Grammar.RangesOutsideTheTextMapToNothing
#[test]
fn ranges_outside_the_text_map_to_nothing() {
    let text = checked_text("abc", SubtitleFormat::Ass);
    assert!(raw_range(&text, 2, 2).is_none());
    assert!(raw_range(&text, 1, 4).is_none());
    assert!(raw_range(&checked_text("", SubtitleFormat::Ass), 0, 1).is_none());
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

// parity: Grammar.MessagesAreShownWithoutMarkdown
#[test]
fn messages_are_shown_without_markdown() {
    assert_eq!(
        plain_message("Use `an` instead of `a`."),
        "Use \u{201C}an\u{201D} instead of \u{201C}a\u{201D}."
    );
    assert_eq!(
        plain_message("Did you mean `tomorrow`?"),
        "Did you mean \u{201C}tomorrow\u{201D}?"
    );
    assert_eq!(plain_message("No code here."), "No code here.");
    assert_eq!(plain_message("A lone ` mark"), "A lone  mark");
}

// parity: Grammar.ContextIsCutAtAWord
#[test]
fn context_is_cut_at_a_word() {
    assert_eq!(context_before("I have ", 40), "I have ");
    assert_eq!(context_after(" apple.", 40), " apple.");
    assert_eq!(
        context_before("We went to the store and then I have ", 20),
        "\u{2026}and then I have "
    );
    assert_eq!(
        context_after(" apple and a pear for the trip home.", 20),
        " apple and a pear\u{2026}"
    );
    assert_eq!(context_before("one two three ", 10), "\u{2026}two three ");
    assert_eq!(context_after(" one two three", 8), " one two\u{2026}");
    assert_eq!(
        context_before("Supercalifragilistic ", 8),
        "\u{2026}ilistic "
    );
    assert_eq!(
        context_after(" Supercalifragilistic", 8),
        " Superca\u{2026}"
    );
}

// parity: Spelling.GrammarReplacementKeepsTagsAndRefusesStaleText
#[test]
fn grammar_replacement_keeps_tags_and_refuses_stale_text() {
    let script = "[Events]\n\
                  Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                  Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,I has a apple\n";
    let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
    let line = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(line));

    let checked = r"I {\i1}has{\i0} a apple";
    assert!(session.edit_draft(
        line,
        &DraftChange {
            text: Some(checked.as_bytes().to_vec()),
            start: Some(DocumentTime::from_microseconds(1_500_000)),
            ..DraftChange::default()
        }
    ));
    assert_eq!(
        replace_grammar(&mut session, line, false, "I has a apple", 2, 5, "have"),
        Err(CommandRefusal::StaleRevision)
    );
    assert_eq!(
        replace_grammar(&mut session, line, true, checked, 2, 5, "have"),
        Err(CommandRefusal::StaleRevision)
    );
    let caret = replace_grammar(&mut session, line, false, checked, 2, 5, "have").unwrap();
    assert_eq!(caret, 11);
    assert_eq!(session.history_size(), 2);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Correcting grammar errors in the text field"
    );
    assert_eq!(
        String::from_utf8(session.document().lines().next().unwrap().text.clone()).unwrap(),
        r"I {\i1}have{\i0} a apple"
    );
    assert_eq!(
        session
            .document()
            .lines()
            .next()
            .unwrap()
            .start
            .value
            .microseconds(),
        1_500_000
    );
    assert!(session.draft_line().is_none());

    let drawing = r"a {\p1}m 0 0{\p0}b";
    assert!(session.edit_draft(
        line,
        &DraftChange {
            text: Some(drawing.as_bytes().to_vec()),
            ..DraftChange::default()
        }
    ));
    assert!(session.commit_draft_as(b"Typing"));
    assert_eq!(
        replace_grammar(&mut session, line, false, drawing, 1, 3, "x"),
        Err(CommandRefusal::Invalid)
    );
    assert_eq!(
        String::from_utf8(session.document().lines().next().unwrap().text.clone()).unwrap(),
        r"a {\p1}m 0 0{\p0}b"
    );
}
