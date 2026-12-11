use hikari_spelling::{
    CaseMapping, Misspell, SpellMark, SpellMarkKind, WordSegmenter, append_user_word, check_text,
    check_text_and_brackets, find_misspells, is_all_upper_case, legacy_is_number,
    remove_user_words, replace_misspell, right_case, user_dictionary_entries,
    user_dictionary_words,
};
use hikari_subtitle::SubtitleFormat;
use std::collections::BTreeSet;
use std::ops::Range;

fn dict(words: &[&str]) -> impl FnMut(&str) -> bool {
    let set: BTreeSet<String> = words.iter().map(|s| (*s).to_owned()).collect();
    move |w: &str| set.contains(w)
}

fn ranges(marks: &[SpellMark]) -> Vec<Range<usize>> {
    marks.iter().map(|m| m.range.clone()).collect()
}

fn misspells(marks: &[SpellMark]) -> Vec<Option<Misspell>> {
    marks
        .iter()
        .map(|m| match &m.kind {
            SpellMarkKind::Bracket => None,
            SpellMarkKind::Misspell(ms) => Some(ms.clone()),
        })
        .collect()
}

fn ms(word: &str, range: Range<usize>) -> Misspell {
    Misspell {
        word: word.to_owned(),
        range,
    }
}

// parity: Spelling.MarksMisspelledWordsWithInclusiveOffsets
#[test]
fn marks_misspelled_words_with_inclusive_offsets() {
    let seg = WordSegmenter::Ascii;
    let res = check_text_and_brackets(
        "Hello wrold, 42 times",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["Hello", "times"])),
        None,
    );
    assert_eq!(ranges(&res.marks), vec![6..11]);
    assert_eq!(misspells(&res.marks), vec![Some(ms("wrold", 6..11))]);
    let none = check_text_and_brackets::<fn(&str) -> bool>(
        "Hello wrold",
        SubtitleFormat::Ass,
        &seg,
        None,
        None,
    );
    assert!(none.is_empty());
}

// parity: Spelling.WordAcrossTagsIsMarkedAroundTheTags
#[test]
fn word_across_tags_is_marked_around_the_tags() {
    let seg = WordSegmenter::Ascii;
    let res = check_text_and_brackets(
        r"wo{\i1}rd ok",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["ok"])),
        None,
    );
    assert_eq!(ranges(&res.marks), vec![0..2, 7..9]);
    assert_eq!(
        misspells(&res.marks),
        vec![Some(ms("word", 0..9)), Some(ms("word", 0..9))]
    );
}

// parity: Spelling.SkipsDrawingsAndReadsBreaks
#[test]
fn skips_drawings_and_reads_breaks() {
    let seg = WordSegmenter::Ascii;
    let drawing = check_text_and_brackets(
        r"{\p1}m 0 0 l 10 10{\p0}gud",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert_eq!(ranges(&drawing.marks), vec![23..26]);

    let breaks = check_text_and_brackets(
        r"good\Nbda\hgood\nxx",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert_eq!(
        misspells(&breaks.marks),
        vec![Some(ms("bda", 6..9)), Some(ms("xx", 17..19))]
    );

    let escape = check_text_and_brackets(
        r"go\iod",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert_eq!(
        misspells(&escape.marks),
        vec![Some(ms("go", 0..2)), Some(ms("iod", 3..6))]
    );

    let trailing = check_text_and_brackets(
        r"good\",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert!(trailing.is_empty());
}

// parity: Spelling.FormatsChooseBracketsAndWrapMarks
#[test]
fn formats_choose_brackets_and_wrap_marks() {
    let seg = WordSegmenter::Ascii;
    let srt = check_text_and_brackets(
        "<i>gud</i> {x}",
        SubtitleFormat::Srt,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert_eq!(
        misspells(&srt.marks),
        vec![Some(ms("gud", 3..6)), Some(ms("x", 12..13))]
    );

    let tmp = check_text_and_brackets(
        "good|gud",
        SubtitleFormat::TmPlayer,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert_eq!(misspells(&tmp.marks), vec![Some(ms("gud", 5..8))]);

    let mdvd = check_text_and_brackets(
        "{y:i}gud",
        SubtitleFormat::MicroDvd,
        &seg,
        Some(dict(&["good"])),
        None,
    );
    assert_eq!(misspells(&mdvd.marks), vec![Some(ms("gud", 5..8))]);
}

// parity: Spelling.BracketErrors
#[test]
fn bracket_errors() {
    let seg = WordSegmenter::Ascii;
    let marks = |text: &str| {
        ranges(
            &check_text_and_brackets::<fn(&str) -> bool>(
                text,
                SubtitleFormat::Ass,
                &seg,
                None,
                None,
            )
            .marks,
        )
    };
    assert_eq!(marks(r"{\b1 text"), vec![0..1]);
    assert_eq!(marks("text}"), vec![4..5]);
    assert_eq!(marks("{a{b}"), vec![0..1]);
    assert_eq!(marks(r"{\\b1}"), vec![2..3]);
    assert_eq!(marks(r"{\pos(1,2}"), vec![5..6]);
    assert_eq!(marks(r"{\pos(1,2))}"), vec![10..11]);
    assert_eq!(marks(r"{\pos((1,2)}"), vec![5..6]);
    assert!(marks(r"{\t(\b1)}").is_empty());
    assert_eq!(marks(r"{\t(\b1}"), vec![3..4]);

    let both = check_text_and_brackets("gud}", SubtitleFormat::Ass, &seg, Some(dict(&[])), None);
    assert_eq!(ranges(&both.marks), vec![3..4, 0..3]);
    assert_eq!(misspells(&both.marks), vec![None, Some(ms("gud", 0..3))]);
}

// parity: Spelling.SwappedTagOffsets
#[test]
fn swapped_tag_offsets() {
    let seg = WordSegmenter::Ascii;
    let marks = check_text_and_brackets(
        r"{\b1}gud{\b0} gud",
        SubtitleFormat::Ass,
        &seg,
        Some(dict(&["good"])),
        Some(1),
    );
    assert_eq!(ranges(&marks.marks), vec![1..4, 6..9]);
    assert!(
        check_text_and_brackets(
            "good}",
            SubtitleFormat::Ass,
            &seg,
            Some(dict(&["good"])),
            Some(1),
        )
        .is_empty()
    );
    assert_eq!(
        ranges(
            &check_text_and_brackets(
                r"good{\b1",
                SubtitleFormat::Ass,
                &seg,
                Some(dict(&["good"])),
                Some(1),
            )
            .marks
        ),
        vec![4..5]
    );
}

// parity: Spelling.CheckTextForTheWindow
#[test]
fn check_text_for_the_window() {
    let seg = WordSegmenter::Ascii;
    assert_eq!(
        check_text(
            r"wo{\i1}rd} good\Ngud {",
            SubtitleFormat::Ass,
            &seg,
            Some(dict(&["good"])),
        ),
        vec![ms("word", 0..9), ms("gud", 17..20)]
    );
    assert!(check_text::<fn(&str) -> bool>("gud", SubtitleFormat::Ass, &seg, None).is_empty());
}

// parity: Spelling.FindMisspellsIgnoresCase
#[test]
fn find_misspells_ignores_case() {
    let seg = WordSegmenter::Ascii;
    assert_eq!(
        find_misspells(
            r"Gud gud GUDS {gud} G{\i1}UD",
            "gud",
            SubtitleFormat::Ass,
            &seg,
            CaseMapping::Ascii,
        ),
        vec![ms("Gud", 0..3), ms("gud", 4..7), ms("GUD", 19..27)]
    );
}

// parity: Spelling.ReplaceMisspellKeepsBlocks
#[test]
fn replace_misspell_keeps_blocks() {
    let mut text = String::from(r"wo{\i1}rd!");
    assert_eq!(replace_misspell("word", "world", 0..9, &mut text), 10);
    assert_eq!(text, r"wo{\i1}rld!");

    text = String::from(r"wo{\i1}rd");
    assert_eq!(replace_misspell("word", "wd", 0..9, &mut text), 7);
    assert_eq!(text, r"wd{\i1}");

    text = String::from("a gud day");
    assert_eq!(replace_misspell("gud", "good", 2..5, &mut text), 6);
    assert_eq!(text, "a good day");

    text = String::from("wo{}rd");
    assert_eq!(replace_misspell("word", "world", 0..6, &mut text), 5);
    assert_eq!(text, "world");

    text = String::from("x y");
    assert_eq!(replace_misspell("x", "yz", 0..1, &mut text), 2);
    assert_eq!(text, "yz y");
}

// parity: Spelling.RightCase
#[test]
fn right_case_and_all_upper() {
    let ascii = CaseMapping::Ascii;
    assert_eq!(right_case("world", "WROLD", ascii), "WORLD");
    assert_eq!(right_case("world", "Wrold", ascii), "World");
    assert_eq!(right_case("WoRlD", "wROLD", ascii), "World");
    assert_eq!(right_case("WORLD", "wrold", ascii), "world");
    assert!(is_all_upper_case("ABC", ascii));
    assert!(!is_all_upper_case("ABC1", ascii));
    assert!(is_all_upper_case("", ascii));
}

// parity: Spelling.UserDictionaryFile
#[test]
fn user_dictionary_file() {
    let content = "alpha\r\n\n  beta \r\n123\n-\n+7\n12a\n   \ngamma";
    assert_eq!(
        user_dictionary_words(content),
        vec!["alpha", "  beta", "12a", "gamma"]
    );
    assert_eq!(
        user_dictionary_entries(content),
        vec!["alpha", "  beta", "123", "-", "+7", "12a", "", "gamma"]
    );
    assert!(legacy_is_number(""));
    assert!(!legacy_is_number("1.5"));
    assert_eq!(append_user_word(None, "alpha"), "alpha");
    assert_eq!(append_user_word(Some(""), "alpha"), "alpha");
    assert_eq!(append_user_word(Some("\n"), "alpha"), "\n\nalpha");
    assert_eq!(
        append_user_word(Some("alpha\r\n"), "beta"),
        "alpha\r\n\nbeta"
    );

    let removed = remove_user_words("alpha\nBeta\n\nbeta \ngamma", &["beta", "gamma"]);
    assert_eq!(removed.content, "alpha\r\nBeta\r\n");
    assert_eq!(removed.removed, vec!["beta", "gamma"]);
    assert!(remove_user_words("alpha", &["beta"]).removed.is_empty());
}
