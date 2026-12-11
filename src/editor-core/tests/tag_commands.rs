use hikari_editor_core::{
    EditorText, apply_tag_button, find_brackets, insert_tag_button_text, insert_tag_button_text_at,
    to_utf8, to_utf16, toggle_non_ass_tag, toggle_tag,
};

fn run(text: &str, from: isize, to: isize, tag: char, style: bool) -> EditorText {
    toggle_tag(EditorText::from_str(text, from, to), tag as u16, style)
}

fn arial_style(tag: &[u16]) -> Option<Vec<u16>> {
    match to_utf8(tag).as_str() {
        "fn" => Some(to_utf16("Arial")),
        "b" => Some(to_utf16("0")),
        "bord" => Some(to_utf16("2")),
        _ => None,
    }
}

// parity: TagCommands.SelectionGetsTheTagAndItsRestoration
#[test]
fn selection_gets_the_tag_and_its_restoration() {
    let r = run("abc", 0, 3, 'b', false);
    assert_eq!(r.text_utf8(), "{\\b1}abc{\\b0}");
    assert_eq!(r.selection_start, 5);
    assert_eq!(r.selection_end, 8);
}

// parity: TagCommands.StyleValueDecidesTheDirection
#[test]
fn style_value_decides_the_direction() {
    assert_eq!(run("abc", 0, 3, 'b', true).text_utf8(), "{\\b0}abc{\\b1}");
}

// parity: TagCommands.TheTagInEffectAtTheCaretIsSwitched
#[test]
fn the_tag_in_effect_at_the_caret_is_switched() {
    let r = run("{\\b1}abc", 8, 8, 'b', false);
    assert_eq!(r.text_utf8(), "{\\b1}abc{\\b0}");
    assert_eq!(r.selection_start, 13);
}

// parity: TagCommands.InsideABlockTheTagGoesBeforeTheOtherTags
#[test]
fn inside_a_block_the_tag_goes_before_the_other_tags() {
    let r = run("{\\i1}abc", 4, 4, 'b', false);
    assert_eq!(r.text_utf8(), "{\\b1\\i1}abc");
}

// parity: TagCommands.AnExistingValueIsReplacedInPlace
#[test]
fn an_existing_value_is_replaced_in_place() {
    let r = run("{\\b1}abc", 2, 2, 'b', false);
    assert_eq!(r.text_utf8(), "{\\b0}abc");
}

// parity: TagCommands.OtherTagLettersAndEmptyText
#[test]
fn other_tag_letters_and_empty_text() {
    assert_eq!(run("x", 0, 1, 'i', false).text_utf8(), "{\\i1}x{\\i0}");
    assert_eq!(run("x", 0, 1, 's', false).text_utf8(), "{\\s1}x{\\s0}");
    assert_eq!(run("", 0, 0, 'u', false).text_utf8(), "{\\u1}");
}

// parity: TagCommands.FindBrackets
#[test]
fn find_brackets_cases() {
    assert_eq!(find_brackets(&to_utf16("{\\i1}abc"), 4), (0, 4));
    assert_eq!(find_brackets(&to_utf16("abc"), 1), (-1, -1));
    assert_eq!(find_brackets(&to_utf16("a{\\b1"), 3), (1, 4));
}

// parity: TagCommands.MatchTheLegacyCapture
#[test]
fn match_the_legacy_capture() {
    assert_eq!(run("abc", 0, 3, 'b', false).text_utf8(), "{\\b1}abc{\\b0}");
    assert_eq!(
        run("{\\b1}abc", 8, 8, 'b', false).text_utf8(),
        "{\\b1}abc{\\b0}"
    );
    assert_eq!(
        run("{\\i1}abc", 4, 4, 'b', false).text_utf8(),
        "{\\b1\\i1}abc"
    );
    assert_eq!(run("{\\b1}abc", 2, 2, 'b', false).text_utf8(), "{\\b0}abc");
}

// parity: TagCommands.SrtWrapsTheSelectionInHtmlLikeTags
#[test]
fn srt_wraps_the_selection_in_html_like_tags() {
    let r = toggle_non_ass_tag(EditorText::from_str("abc", 0, 3), u16::from(b'b'), true);
    assert_eq!(r.text_utf8(), "<b>abc</b>");
    assert_eq!(r.selection_start, 10);
}

// parity: TagCommands.SrtReplacesATagAtTheCaretWithAnOpeningOne
#[test]
fn srt_replaces_a_tag_at_the_caret_with_an_opening_one() {
    assert_eq!(
        toggle_non_ass_tag(
            EditorText::from_str("<b>abc</b>", 10, 10),
            u16::from(b'b'),
            true
        )
        .text_utf8(),
        "<b>abc<b>"
    );
    assert_eq!(
        toggle_non_ass_tag(EditorText::from_str("abc", 3, 3), u16::from(b'i'), true).text_utf8(),
        "abc<i>"
    );
}

// parity: TagCommands.MicroDvdPutsTheTagAfterTheLastPipeBeforeTheCaret
#[test]
fn micro_dvd_puts_the_tag_after_the_last_pipe_before_the_caret() {
    assert_eq!(
        toggle_non_ass_tag(
            EditorText::from_str("abc|def", 5, 5),
            u16::from(b'b'),
            false
        )
        .text_utf8(),
        "abc{Y:b}|def"
    );
    assert_eq!(
        toggle_non_ass_tag(
            EditorText::from_str("{y:b}abc", 2, 2),
            u16::from(b'b'),
            false
        )
        .text_utf8(),
        "{Y:b}abc"
    );
    assert_eq!(
        toggle_non_ass_tag(EditorText::from_str("abc", 1, 1), u16::from(b'i'), false).text_utf8(),
        "{Y:i}abc"
    );
    assert_eq!(
        toggle_non_ass_tag(EditorText::from_str("abc", 1, 1), u16::from(b'u'), false).text_utf8(),
        "abc"
    );
}

// parity: TagButton.ABoldButtonActsLikeBoldWithoutTags
#[test]
fn a_bold_button_acts_like_bold_without_tags() {
    for (from, to) in [(0, 0), (1, 1), (0, 3), (1, 2)] {
        let state = EditorText::from_str("abc", from, to);
        let button = apply_tag_button(state.clone(), &to_utf16("b1"), false, arial_style);
        let bold = toggle_tag(state, u16::from(b'b'), false);
        assert_eq!(button.text, bold.text, "{from}-{to}");
        assert_eq!(button.selection_start, bold.selection_start);
        assert_eq!(button.selection_end, bold.selection_end);
    }
}

// parity: TagButton.ResetsToTheStyleOrZero
#[test]
fn resets_to_the_style_or_zero() {
    assert_eq!(
        apply_tag_button(
            EditorText::from_str("abc", 0, 3),
            &to_utf16("\\fnTimes"),
            false,
            arial_style
        )
        .text_utf8(),
        "{\\fnTimes}abc{\\fnArial}"
    );
    assert_eq!(
        apply_tag_button(
            EditorText::from_str("abc", 0, 3),
            &to_utf16("\\bord4"),
            false,
            arial_style
        )
        .text_utf8(),
        "{\\bord4}abc{\\bord2}"
    );
    assert_eq!(
        apply_tag_button(
            EditorText::from_str("abc", 0, 3),
            &to_utf16("\\blur3"),
            false,
            arial_style
        )
        .text_utf8(),
        "{\\blur3}abc{\\blur0}"
    );
}

// parity: TagButton.ResetFollowsTheValueInEffect
#[test]
fn reset_follows_the_value_in_effect() {
    assert_eq!(
        apply_tag_button(
            EditorText::from_str("{\\bord6}abc", 8, 11),
            &to_utf16("\\bord4"),
            false,
            arial_style
        )
        .text_utf8(),
        "{\\bord4}abc{\\bord6}"
    );
}

// parity: TagButton.PlainTextReplacesTheSelection
#[test]
fn plain_text_replaces_the_selection() {
    let r = insert_tag_button_text(EditorText::from_str("abc", 1, 1), &to_utf16("XY"));
    assert_eq!(r.text_utf8(), "aXYbc");
    assert_eq!(r.selection_start, 3);
    let r = insert_tag_button_text(EditorText::from_str("abc", 0, 2), &to_utf16("X"));
    assert_eq!(r.text_utf8(), "Xc");
    assert_eq!(
        to_utf8(&insert_tag_button_text_at(
            to_utf16("ab"),
            9,
            &to_utf16("X")
        )),
        "abX"
    );
}
