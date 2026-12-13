use hikari_editor_core::{
    MAX_TAG_TRANSFER_UNITS, OriginalTags, RunPlacement, StyleValues, TranslationDraft,
    compose_translation, read_original_tags, read_translation, to_utf8, to_utf16,
};

fn draft(body: &str, placements: &[(usize, usize, i32)]) -> TranslationDraft {
    TranslationDraft {
        body: to_utf16(body),
        placements: placements
            .iter()
            .map(|&(start, end, run)| RunPlacement { start, end, run })
            .collect(),
        carried: true,
    }
}

fn rp(start: usize, end: usize, run: i32) -> RunPlacement {
    RunPlacement { start, end, run }
}

fn read_orig(original: &str) -> OriginalTags {
    read_original_tags(&to_utf16(original), None, &[])
}

fn compose(tags: &OriginalTags, d: &TranslationDraft) -> String {
    to_utf8(&compose_translation(tags, d, None))
}

fn expect_round_trip(tags: &OriginalTags, d: &TranslationDraft) {
    let saved = compose_translation(tags, d, None);
    let read = read_translation(tags, &saved, &[]);
    assert_eq!(to_utf8(&read.body), to_utf8(&d.body), "{}", to_utf8(&saved));
    assert_eq!(read.placements, d.placements, "{}", to_utf8(&saved));
    assert!(read.carried, "{}", to_utf8(&saved));
}

// parity: TagTransfer.PlainTextCarriesNothing
#[test]
fn plain_text_carries_nothing() {
    let tags = read_orig("Hello there");
    assert!(tags.leading.is_empty());
    assert!(tags.trailing.is_empty());
    assert!(tags.runs.is_empty());
    assert_eq!(compose(&tags, &draft("Hola", &[])), "Hola");
    assert_eq!(compose(&tags, &draft("", &[])), "");
}

// parity: TagTransfer.InnerRunsComeFromFormattingState
#[test]
fn inner_runs_come_from_formatting_state() {
    let tags = read_orig("text0{\\i1}text1{\\i0\\b1}text2{\\b0}text3");
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(tags.runs[0].number, 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "text1");
    assert_eq!(tags.runs[0].display_start, 5);
    assert_eq!(tags.runs[0].display_end, 10);
    assert_eq!(to_utf8(&tags.runs[1].text), "text2");
    assert!(tags.leading.is_empty());
    assert!(tags.trailing.is_empty());
}

// parity: TagTransfer.RunsAreComposedInAnyOrderWithTheOriginalsSpellings
#[test]
fn runs_are_composed_in_any_order_with_the_originals_spellings() {
    let tags = read_orig("text0{\\i1}text1{\\i0\\b1}text2{\\b0}text3");
    assert_eq!(
        compose(&tags, &draft("A B C D", &[(2, 3, 2), (6, 7, 1)])),
        "A {\\b1}B{\\b0} C {\\i1}D{\\i0}"
    );
    assert_eq!(
        compose(&tags, &draft("XY", &[(0, 1, 1), (1, 2, 2)])),
        "{\\i1}X{\\i0\\b1}Y{\\b0}"
    );
    assert_eq!(
        compose(&tags, &draft("XY", &[(0, 1, 2), (1, 2, 1)])),
        "{\\b1}X{\\b0\\i1}Y{\\i0}"
    );
}

// parity: TagTransfer.ComposingSaysWhereEachRunLanded
#[test]
fn composing_says_where_each_run_landed() {
    let tags = read_orig("{\\an8}text0{\\i1}text1{\\i0\\b1}text2{\\b0}text3");
    let mut placed = Vec::new();
    let saved = compose_translation(
        &tags,
        &draft("XY Z", &[(0, 1, 1), (1, 2, 2), (3, 4, 9)]),
        Some(&mut placed),
    );
    assert_eq!(to_utf8(&saved), "{\\an8}{\\i1}X{\\i0\\b1}Y{\\b0} Z");
    assert_eq!(placed, vec![rp(11, 12, 1), rp(20, 21, 2)]);
}

// parity: TagTransfer.ValuesAreComparedNotSpellings
#[test]
fn values_are_compared_not_spellings() {
    let tags = read_orig("a{\\c&HFF&}b{\\1c&H0000FF&}c{\\c}d");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "bc");
    assert_eq!(
        compose(&tags, &draft("xyz", &[(1, 2, 1)])),
        "x{\\c&HFF&}y{\\c}z"
    );
}

// parity: TagTransfer.TheStyleSaysWhatTheBaseIs
#[test]
fn the_style_says_what_the_base_is() {
    assert_eq!(read_orig("a{\\b1}b{\\b0}c").runs.len(), 1);
    let bold = StyleValues {
        bold: true,
        ..Default::default()
    };
    let tags = read_original_tags(&to_utf16("a{\\b0}b{\\b1}c"), Some(&bold), &[]);
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
}

// parity: TagTransfer.ARunClosesWithTheLeadingSpellingOrAnEmptyReset
#[test]
fn a_run_closes_with_the_leading_spelling_or_an_empty_reset() {
    let sized = read_orig("{\\fs40}a {\\fs60}b");
    assert_eq!(sized.runs.len(), 1);
    assert_eq!(
        compose(&sized, &draft("x y z", &[(2, 3, 1)])),
        "{\\fs40}x {\\fs60}y{\\fs40} z"
    );
    let coloured = read_orig("a {\\1c&H0000FF&}b");
    assert_eq!(coloured.runs.len(), 1);
    assert_eq!(
        compose(&coloured, &draft("x y z", &[(2, 3, 1)])),
        "x {\\1c&H0000FF&}y{\\1c} z"
    );
}

// parity: TagTransfer.AtTheEndOnlyTheOriginalsOwnClosingIsWritten
#[test]
fn at_the_end_only_the_originals_own_closing_is_written() {
    let open = read_orig("Gate {\\i1}keeper");
    assert_eq!(
        compose(&open, &draft("Brama straznik", &[(6, 14, 1)])),
        "Brama {\\i1}straznik"
    );
    assert_eq!(
        compose(&open, &draft("Brama straznik", &[(0, 5, 1)])),
        "{\\i1}Brama{\\i} straznik"
    );
    expect_round_trip(&open, &draft("Brama straznik", &[(6, 14, 1)]));
    let closed = read_orig("Gate {\\i1}keeper{\\i0}");
    assert_eq!(
        compose(&closed, &draft("Brama straznik", &[(6, 14, 1)])),
        "Brama {\\i1}straznik{\\i0}"
    );
}

// parity: TagTransfer.DrawingAndMalformedTextCarryNothing
#[test]
fn drawing_and_malformed_text_carry_nothing() {
    let drawing = read_orig("{\\an7\\p1}m 0 0 l 10 0{\\p0}");
    assert!(drawing.drawing);
    assert!(drawing.leading.is_empty());
    assert_eq!(compose(&drawing, &draft("x", &[])), "x");
    let malformed = read_orig("{\\an8}Hello {\\i1 there");
    assert!(malformed.malformed);
    assert!(malformed.leading.is_empty());
}

// parity: TagTransfer.ManyTransformsStayCheapAndTooManyTagsCarryNothing
#[test]
fn many_transforms_stay_cheap_and_too_many_tags_carry_nothing() {
    let mut many = String::from("{\\an8}a");
    for _ in 0..400 {
        many.push_str("{\\t(0,10,\\fs20)}b");
    }
    many.push_str("{\\r}c");
    let tags = read_orig(&many);
    assert!(!tags.malformed);
    assert_eq!(tags.runs.len(), 1024 / 14);
    for run in &tags.runs {
        for (component, value) in &run.differs {
            assert!(value.len() < 64, "{}", to_utf8(component));
        }
    }
    for _ in 0..700 {
        many.push_str("{\\i1}d");
    }
    assert!(read_orig(&many).malformed);
    let over = vec![u16::from(b'x'); MAX_TAG_TRANSFER_UNITS + 1];
    assert!(read_original_tags(&over, None, &[]).malformed);
}

// parity: TagTransfer.TheStylesEncodingAndRelativeSizesAreTheBase
#[test]
fn the_styles_encoding_and_relative_sizes_are_the_base() {
    let style = StyleValues {
        name: "Default".into(),
        fontsize: "20".into(),
        encoding: "128".into(),
        ..Default::default()
    };
    let encoding = read_original_tags(&to_utf16("a{\\fe0}b{\\fe128}c"), Some(&style), &[]);
    assert_eq!(encoding.runs.len(), 1);
    assert_eq!(to_utf8(&encoding.runs[0].text), "b");
    let sizes = read_original_tags(
        &to_utf16("a {\\fs+5}b {\\fs-5}c {\\fs15}d {\\fs20}e"),
        Some(&style),
        &[],
    );
    assert_eq!(sizes.runs.len(), 2);
    assert_eq!(to_utf8(&sizes.runs[0].text), "b");
    assert_eq!(to_utf8(&sizes.runs[1].text), "c d");
    assert!(
        read_original_tags(&to_utf16("a {\\fs0}b"), Some(&style), &[])
            .runs
            .is_empty()
    );
}
