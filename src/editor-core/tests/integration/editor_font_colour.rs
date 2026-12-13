use hikari_editor_core::{
    EditorText, FontValues, NonAssFormat, StepResult, TagColour, apply_steps, apply_steps_to_line,
    ass_colour_text, caret_after_dialog, change_colour, change_colour_in_line, colour_in_effect,
    colour_non_ass_step, default_font_values, font_in_effect, font_steps, parse_ass_colour,
    to_utf8, to_utf16,
};

fn arial() -> FontValues {
    FontValues {
        name: to_utf16("Arial"),
        size: to_utf16("20"),
        ..Default::default()
    }
}

fn apply_font(state: EditorText, from: &FontValues, to: &FontValues) -> StepResult {
    apply_steps(
        state,
        &font_steps(from, to, from, true),
        NonAssFormat::Srt,
        0,
    )
}

// parity: EditorFont.TheFontInEffectAtTheSelection
#[test]
fn the_font_in_effect_at_the_selection() {
    let (f, _) = font_in_effect(
        &EditorText::from_str("{\\b1\\fs30.5\\fnTimes New Roman}abc", 33, 33),
        arial(),
    );
    assert!(f.bold);
    assert!(!f.italic);
    assert_eq!(to_utf8(&f.size), "30.5");
    assert_eq!(to_utf8(&f.name), "Times New Roman");
    assert_eq!(
        font_in_effect(&EditorText::from_str("abc", 1, 1), arial()).0,
        arial()
    );
}

// parity: EditorFont.ASelectionGetsTheTagAndTheFontItOpenedWith
#[test]
fn a_selection_gets_the_tag_and_the_font_it_opened_with() {
    let mut bold = arial();
    bold.bold = true;
    assert_eq!(
        apply_font(EditorText::from_str("abc", 0, 3), &arial(), &bold)
            .state
            .text_utf8(),
        "{\\b1}abc{\\b0}"
    );
    let mut times = arial();
    times.name = to_utf16("Times");
    assert_eq!(
        apply_font(EditorText::from_str("abc", 0, 3), &arial(), &times)
            .state
            .text_utf8(),
        "{\\fnTimes}abc{\\fnArial}"
    );
}

// parity: EditorFont.LaterChangesReplaceTheTagsInPlace
#[test]
fn later_changes_replace_the_tags_in_place() {
    let mut a = arial();
    let mut b = arial();
    a.size = to_utf16("30");
    let first = apply_steps(
        EditorText::from_str("abc", 1, 1),
        &font_steps(&arial(), &a, &arial(), true),
        NonAssFormat::Srt,
        0,
    );
    assert_eq!(first.state.text_utf8(), "a{\\fs30}bc");
    b.size = to_utf16("40");
    let second = apply_steps(
        first.state,
        &font_steps(&a, &b, &arial(), true),
        NonAssFormat::Srt,
        first.position,
    );
    assert_eq!(second.state.text_utf8(), "a{\\fs40}bc");
    assert_eq!(caret_after_dialog(&second.state.text, second.position), 8);
}

// parity: EditorFont.LineFormatsWriteTheFontValues
#[test]
fn line_formats_write_the_font_values() {
    let mut times = default_font_values();
    times.name = to_utf16("Times");
    times.underline = true;
    let steps = font_steps(
        &default_font_values(),
        &times,
        &default_font_values(),
        false,
    );
    assert_eq!(steps.len(), 2);
    assert_eq!(
        apply_steps(
            EditorText::from_str("abc", 0, 0),
            &steps,
            NonAssFormat::MicroDvd,
            0
        )
        .state
        .text_utf8(),
        "{F:Times}abc"
    );
    assert_eq!(
        apply_steps(
            EditorText::from_str("abc", 0, 3),
            &steps,
            NonAssFormat::Srt,
            0
        )
        .state
        .text_utf8(),
        "<u>abc</u>"
    );
    assert_eq!(
        apply_steps(
            EditorText::from_str("{F:Arial}abc", 0, 0),
            &steps[..1],
            NonAssFormat::MicroDvd,
            0
        )
        .state
        .text_utf8(),
        "{F:Times}abc"
    );
    let mut big = default_font_values();
    big.size = to_utf16("30");
    let size = font_steps(&default_font_values(), &big, &default_font_values(), false);
    assert_eq!(
        apply_steps(
            EditorText::from_str("abc", 0, 0),
            &size,
            NonAssFormat::MicroDvd,
            0
        )
        .state
        .text_utf8(),
        "{S:30}abc"
    );
    assert_eq!(
        apply_steps(
            EditorText::from_str("abc", 1, 1),
            &size,
            NonAssFormat::Srt,
            0
        )
        .state
        .text_utf8(),
        "abc"
    );
    let mut text = to_utf16("{F:Arial}abc");
    let mut translation = Vec::new();
    apply_steps_to_line(
        &mut text,
        &mut translation,
        &steps[..1],
        NonAssFormat::MicroDvd,
    );
    assert_eq!(to_utf8(&text), "{F:Times}abc");
}

// parity: EditorFont.SeveralLinesGetTheTagInTheirFirstBlock
#[test]
fn several_lines_get_the_tag_in_their_first_block() {
    let mut bold = arial();
    bold.bold = true;
    let steps = font_steps(&arial(), &bold, &arial(), true);
    let mut text = to_utf16("{\\b0\\i1}abc");
    let mut translation = Vec::new();
    apply_steps_to_line(&mut text, &mut translation, &steps, NonAssFormat::Srt);
    assert_eq!(to_utf8(&text), "{\\b1\\i1}abc");
    text = to_utf16("abc");
    translation = to_utf16("xyz");
    apply_steps_to_line(&mut text, &mut translation, &steps, NonAssFormat::Srt);
    assert_eq!(to_utf8(&text), "abc");
    assert_eq!(to_utf8(&translation), "{\\b1}xyz");
}

// parity: EditorColour.LegacyAssColourText
#[test]
fn legacy_ass_colour_text() {
    assert_eq!(
        parse_ass_colour("&H000000FF&"),
        TagColour::rgba_ass(255, 0, 0, 0)
    );
    assert_eq!(
        parse_ass_colour("&H80FF0000"),
        TagColour::rgba_ass(0, 0, 255, 0x80)
    );
    assert_eq!(
        parse_ass_colour("#FF8000"),
        TagColour::rgba_ass(255, 128, 0, 0)
    );
    assert_eq!(parse_ass_colour("255"), TagColour::rgba_ass(255, 0, 0, 0));
    assert_eq!(
        ass_colour_text(TagColour::rgba_ass(255, 128, 0, 0x40), false, true),
        "&H0080FF"
    );
    assert_eq!(
        ass_colour_text(TagColour::rgba_ass(255, 128, 0, 0x40), true, false),
        "&H400080FF&"
    );
}

// parity: EditorColour.TheColourInEffect
#[test]
fn the_colour_in_effect() {
    let white = TagColour::rgba_ass(255, 255, 255, 0);
    assert_eq!(
        colour_in_effect(
            &EditorText::from_str("{\\c&H0000FF&\\1a&H80&}x", 22, 22),
            1,
            white
        )
        .0,
        TagColour::rgba_ass(255, 0, 0, 0x80)
    );
    assert_eq!(
        colour_in_effect(
            &EditorText::from_str("{\\3c&H00FF00&\\alpha&H40&}x", 25, 25),
            3,
            white
        )
        .0,
        TagColour::rgba_ass(0, 255, 0, 0x40)
    );
    assert_eq!(
        colour_in_effect(&EditorText::from_str("x", 0, 0), 2, white).0,
        white
    );
}

// parity: EditorColour.ColourAndAlphaTags
#[test]
fn colour_and_alpha_tags() {
    let white = TagColour::rgba_ass(255, 255, 255, 0);
    assert_eq!(
        change_colour(
            EditorText::from_str("abc", 0, 3),
            1,
            white,
            TagColour::rgba_ass(255, 0, 0, 0)
        )
        .state
        .text_utf8(),
        "{\\1c&H0000FF&}abc{\\1c&HFFFFFF&}"
    );
    assert_eq!(
        change_colour(
            EditorText::from_str("abc", 1, 1),
            3,
            white,
            TagColour::rgba_ass(255, 255, 255, 0x80)
        )
        .state
        .text_utf8(),
        "a{\\3a&H80&}bc"
    );
    assert_eq!(
        change_colour(
            EditorText::from_str("{\\1c&H00FF00&}abc", 16, 16),
            1,
            TagColour::rgba_ass(0, 255, 0, 0),
            TagColour::rgba_ass(0, 0, 255, 0)
        )
        .state
        .text_utf8(),
        "{\\1c&H00FF00&}ab{\\1c&HFF0000&}c"
    );
    assert_eq!(
        change_colour(
            EditorText::from_str("{\\1c&H00FF00&}abc", 5, 5),
            1,
            TagColour::rgba_ass(0, 255, 0, 0),
            TagColour::rgba_ass(0, 0, 255, 0)
        )
        .state
        .text_utf8(),
        "{\\1c&HFF0000&}abc"
    );
    assert_eq!(
        to_utf8(&change_colour_in_line(
            to_utf16("{\\1c&H00FF00&}abc"),
            1,
            white,
            TagColour::rgba_ass(0, 0, 255, 0)
        )),
        "{\\1c&HFF0000&}abc"
    );
    assert_eq!(
        to_utf8(&change_colour_in_line(
            to_utf16("abc"),
            4,
            white,
            TagColour::rgba_ass(255, 255, 255, 0x10)
        )),
        "{\\4a&H10&}abc"
    );
}

// parity: EditorColour.LineFormats
#[test]
fn line_formats() {
    let step = colour_non_ass_step(TagColour::rgba_ass(255, 0, 0, 0));
    assert_eq!(to_utf8(&step.pattern), "C:0000FF");
    assert_eq!(
        apply_steps(
            EditorText::from_str("abc", 1, 1),
            std::slice::from_ref(&step),
            NonAssFormat::MicroDvd,
            0
        )
        .state
        .text_utf8(),
        "{C:0000FF}abc"
    );
    assert_eq!(
        apply_steps(
            EditorText::from_str("abc", 1, 1),
            std::slice::from_ref(&step),
            NonAssFormat::Srt,
            0
        )
        .state
        .text_utf8(),
        "abc"
    );
    let mut text = to_utf16("{c:00FF00}abc");
    let mut translation = Vec::new();
    apply_steps_to_line(&mut text, &mut translation, &[step], NonAssFormat::MicroDvd);
    assert_eq!(to_utf8(&text), "{C:0000FF}abc");
}
