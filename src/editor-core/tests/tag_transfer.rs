use hikari_editor_core::{
    MAX_TAG_TRANSFER_UNITS, OriginalTags, RunPlacement, StyleColour, StyleValues, TranslationDraft,
    compose_translation, draft_of_original, has_unplaced_runs, keep_held_placements,
    keeps_own_formatting, match_runs, next_unplaced_run, place_run, placement_holds,
    read_original_tags, read_translation, read_translation_in_order, relabel_runs, run_order,
    run_order_value, run_with_property, saved_run_order, shift_placements, suggest_placements,
    to_utf8, to_utf16,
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

// parity: TagTransfer.LeadingBlocksAreCarriedAsOneWithoutComments
#[test]
fn leading_blocks_are_carried_as_one_without_comments() {
    let tags = read_orig("{\\an8\\fad(200,200)}{TS: sign}{\\blur2}Hello");
    assert_eq!(to_utf8(&tags.leading), "{\\an8\\fad(200,200)\\blur2}");
    assert!(tags.runs.is_empty());
    assert_eq!(
        compose(&tags, &draft("Hola", &[])),
        "{\\an8\\fad(200,200)\\blur2}Hola"
    );
}

// parity: TagTransfer.AWholeLineWrapperIsLeadingAndTrailing
#[test]
fn a_whole_line_wrapper_is_leading_and_trailing() {
    let tags = read_orig("{\\i1}Hello there{\\i0}");
    assert_eq!(to_utf8(&tags.leading), "{\\i1}");
    assert_eq!(to_utf8(&tags.trailing), "{\\i0}");
    assert!(tags.runs.is_empty());
    assert_eq!(compose(&tags, &draft("Hola", &[])), "{\\i1}Hola{\\i0}");
}

// parity: TagTransfer.LineWideTagsAnywhereGoToTheFront
#[test]
fn line_wide_tags_anywhere_go_to_the_front() {
    let tags = read_orig("{\\fs40}Hello {\\pos(10,20)}there{\\clip(0,0,5,5)}");
    assert_eq!(
        to_utf8(&tags.leading),
        "{\\fs40\\pos(10,20)\\clip(0,0,5,5)}"
    );
    assert!(tags.trailing.is_empty());
    assert!(tags.runs.is_empty());
}

// parity: TagTransfer.AnAnimatedClipGoesToTheFrontToo
#[test]
fn an_animated_clip_goes_to_the_front_too() {
    let tags = read_orig("a {\\t(\\clip(0,0,100,100))}b{\\r}c");
    assert_eq!(to_utf8(&tags.leading), "{\\t(\\clip(0,0,100,100))}");
    assert!(tags.runs.is_empty());
    assert_eq!(
        compose(&tags, &draft("x y", &[])),
        "{\\t(\\clip(0,0,100,100))}x y"
    );
    assert_eq!(
        read_orig("a {\\t(\\iclip(0,0,1,1)\\fs20)}b{\\r} c")
            .runs
            .len(),
        1
    );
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

// parity: TagTransfer.EachOccurrenceIsItsOwnRun
#[test]
fn each_occurrence_is_its_own_run() {
    let tags = read_orig("a {\\i1}b{\\i0} c {\\i1}d{\\i0}");
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
    assert_eq!(to_utf8(&tags.runs[1].text), "d");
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

// parity: TagTransfer.WhitespaceIsNotARunAndRunTextIsTrimmed
#[test]
fn whitespace_is_not_a_run_and_run_text_is_trimmed() {
    let tags = read_orig("a{\\i1} {\\i0}b {\\u1}c d {\\u0}e");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "c d");
    assert_eq!(tags.runs[0].display_start, 4);
    assert_eq!(tags.runs[0].display_end, 7);
}

// parity: TagTransfer.KaraokeKeepsLeadingTagsOnly
#[test]
fn karaoke_keeps_leading_tags_only() {
    let tags = read_orig("{\\an8}{\\k20}ka{\\k30}{\\i1}ra{\\i0}");
    assert!(tags.karaoke);
    assert_eq!(to_utf8(&tags.leading), "{\\an8}");
    assert!(tags.runs.is_empty());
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

// parity: TagTransfer.ASavedTranslationReadsBackToItsDraft
#[test]
fn a_saved_translation_reads_back_to_its_draft() {
    let tags = read_orig("{\\an8}text0{\\i1}text1{\\i0\\b1}text2{\\b0}text3{\\fad(1,2)}");
    expect_round_trip(&tags, &draft("A B C D", &[(2, 3, 2), (6, 7, 1)]));
    expect_round_trip(&tags, &draft("XY", &[(0, 1, 1), (1, 2, 2)]));
    expect_round_trip(&tags, &draft("XY", &[(0, 1, 2), (1, 2, 1)]));
    expect_round_trip(&tags, &draft("Just text\\Nand a break", &[]));
    expect_round_trip(&tags, &draft("Own {\\u1}tags{\\u0} stay", &[(0, 3, 1)]));
    let read = read_translation(&tags, &[], &[]);
    assert!(read.body.is_empty());
    assert!(read.carried);
}

// parity: TagTransfer.TheOriginalAsADraftComposesBackToItself
#[test]
fn the_original_as_a_draft_composes_back_to_itself() {
    for original in [
        "{\\an8}text0{\\i1}text1{\\i0\\b1}text2{\\b0}text3",
        "{\\i1}Hello {\\b1}world{\\b0}{\\i0}",
        "First row\\N{\\i1}second row{\\i0}",
        "Plain",
        "Gate {\\i1}keeper",
        "{\\fs40}a {\\fs60}b",
    ] {
        let orig_u16 = to_utf16(original);
        let tags = read_original_tags(&orig_u16, None, &[]);
        assert_eq!(
            compose(&tags, &draft_of_original(&orig_u16, &tags)),
            original
        );
    }
    let original = to_utf16("{\\an8}{TS note}a {\\i1}b{\\i0}");
    let tags = read_original_tags(&original, None, &[]);
    let d = draft_of_original(&original, &tags);
    assert_eq!(to_utf8(&d.body), "a b");
    assert_eq!(d.placements, vec![rp(2, 3, 1)]);
}

// parity: TagTransfer.ATranslationWithItsOwnFormattingKeepsIt
#[test]
fn a_translation_with_its_own_formatting_keeps_it() {
    let tags = read_orig("{\\an8}a {\\i1}b{\\i0}");
    let read = read_translation(&tags, &to_utf16("{\\an8}x {\\u1}y{\\u0}"), &[]);
    assert!(read.carried);
    assert_eq!(to_utf8(&read.body), "x {\\u1}y{\\u0}");
    assert!(read.placements.is_empty());
    assert_eq!(compose(&tags, &read), "{\\an8}x {\\u1}y{\\u0}");
}

// parity: TagTransfer.ARunUnderTheTranslatorsOwnFormattingStaysPlaced
#[test]
fn a_run_under_the_translators_own_formatting_stays_placed() {
    let open = read_orig("Wall {\\i1}high");
    expect_round_trip(&open, &draft("Mur {\\b1}wysoki{\\b0}", &[(9, 15, 1)]));
    assert_eq!(
        compose(&open, &draft("Mur {\\b1}wysoki{\\b0}", &[(9, 15, 1)])),
        "Mur {\\b1}{\\i1}wysoki{\\i}{\\b0}"
    );
    expect_round_trip(&open, &draft("{\\b1}Mur wysoki{\\b0}", &[(9, 15, 1)]));
    let tags = read_orig("a {\\i1}b{\\i0} c {\\u1}d{\\u0}");
    let own = compose_translation(
        &tags,
        &draft("x y {\\i1\\b1}z{\\i0\\b0}", &[(2, 3, 2)]),
        None,
    );
    let read = read_translation(&tags, &own, &[]);
    assert_eq!(
        to_utf8(&read.body),
        "x y {\\i1\\b1}z{\\i0\\b0}",
        "{}",
        to_utf8(&own)
    );
    assert_eq!(read.placements, vec![rp(2, 3, 2)], "{}", to_utf8(&own));
}

// parity: TagTransfer.DifferentCarriedTagsAreLeftAlone
#[test]
fn different_carried_tags_are_left_alone() {
    let tags = read_orig("{\\an8}Hello");
    let read = read_translation(&tags, &to_utf16("{\\an2}Hola"), &[]);
    assert!(!read.carried);
    assert_eq!(to_utf8(&read.body), "{\\an2}Hola");
    assert_eq!(compose(&tags, &read), "{\\an2}Hola");
}

// parity: TagTransfer.EditsMovePlacements
#[test]
fn edits_move_placements() {
    let mut p = vec![rp(2, 5, 1)];
    shift_placements(&mut p, 2, 2, 3);
    assert_eq!(p, vec![rp(2, 8, 1)]);
    shift_placements(&mut p, 8, 8, 1);
    assert_eq!(p, vec![rp(2, 8, 1)]);
    shift_placements(&mut p, 0, 1, 0);
    assert_eq!(p, vec![rp(1, 7, 1)]);
    shift_placements(&mut p, 1, 7, 2);
    assert_eq!(p, vec![rp(1, 3, 1)]);
    shift_placements(&mut p, 0, 4, 0);
    assert!(p.is_empty());
}

// parity: TagTransfer.PlacingARunMovesOrRemovesIt
#[test]
fn placing_a_run_moves_or_removes_it() {
    let mut p = Vec::new();
    assert!(!place_run(&mut p, 3, 3, 1));
    assert!(place_run(&mut p, 0, 2, 1));
    assert!(place_run(&mut p, 4, 6, 1));
    assert_eq!(p, vec![rp(4, 6, 1)]);
    assert!(place_run(&mut p, 0, 5, 2));
    assert_eq!(p, vec![rp(0, 5, 2), rp(5, 6, 1)]);
    assert!(place_run(&mut p, 0, 5, 2));
    assert_eq!(p, vec![rp(5, 6, 1)]);
}

// parity: TagTransfer.TheNextRunAndTheStyleKeys
#[test]
fn the_next_run_and_the_style_keys() {
    let tags = read_orig("a{\\i1}b{\\i0} c {\\b1}d{\\b0} e {\\i1}f{\\i0}");
    assert_eq!(tags.runs.len(), 3);
    assert_eq!(next_unplaced_run(&tags, &[]), 1);
    let placed = vec![rp(0, 1, 1)];
    assert_eq!(next_unplaced_run(&tags, &placed), 2);
    assert_eq!(run_with_property(&tags, &placed, &to_utf16("i")), 3);
    assert_eq!(run_with_property(&tags, &[], &to_utf16("b")), 2);
    assert_eq!(run_with_property(&tags, &[], &to_utf16("u")), 0);
    let all = vec![rp(0, 1, 1), rp(1, 2, 2), rp(2, 3, 3)];
    assert_eq!(next_unplaced_run(&tags, &all), 0);
}

// parity: TagTransfer.RunsWhoseTextIsKeptAreSuggested
#[test]
fn runs_whose_text_is_kept_are_suggested() {
    let tags = read_orig("I love {\\i1}Tokyo{\\i0} and {\\b1}you{\\b0}");
    let s = suggest_placements(&tags, &draft("{\\u1}J'adore{\\u0} Tokyo", &[]));
    assert_eq!(s, vec![rp(18, 23, 1)]);
    assert_eq!(
        suggest_placements(&tags, &draft("yours, Tokyo", &[])).len(),
        1
    );
    assert!(suggest_placements(&tags, &draft("Tokyo, Tokyo", &[])).is_empty());
    assert!(suggest_placements(&tags, &draft("Tokyo", &[(0, 5, 1)])).is_empty());
}

// parity: TagTransfer.ATranslationLeavingARunUnplacedIsMarked
#[test]
fn a_translation_leaving_a_run_unplaced_is_marked() {
    let tags = read_orig("{\\i1}Wall {\\b1}high");
    assert!(has_unplaced_runs(&tags, &to_utf16("{\\i1}Mur wysoki")));
    assert!(!has_unplaced_runs(
        &tags,
        &to_utf16("{\\i1}Mur {\\b1}wysoki")
    ));
    assert!(!has_unplaced_runs(&tags, &[]));
    assert!(!has_unplaced_runs(&tags, &to_utf16("{\\an2}Mur")));
    assert!(!has_unplaced_runs(
        &read_orig("{\\i1}Wall"),
        &to_utf16("{\\i1}Mur")
    ));
    let mut long = to_utf16("{\\i1}");
    long.extend(std::iter::repeat_n(u16::from(b'w'), MAX_TAG_TRANSFER_UNITS));
    assert!(!has_unplaced_runs(&tags, &long));
}

// parity: TagTransfer.OverlappingFormattingIsOneRunPerState
#[test]
fn overlapping_formatting_is_one_run_per_state() {
    let tags = read_orig("a{\\i1}b{\\b1}c{\\i0}d{\\b0}e");
    assert_eq!(tags.runs.len(), 3);
    assert_eq!(to_utf8(&tags.runs[1].text), "c");
    assert_eq!(
        compose(&tags, &draft("xyz", &[(0, 1, 2)])),
        "{\\i1\\b1}x{\\i0\\b0}yz"
    );
    expect_round_trip(&tags, &draft("x y z", &[(0, 1, 3), (2, 3, 2), (4, 5, 1)]));
}

// parity: TagTransfer.AWrapperAroundARunKeepsBoth
#[test]
fn a_wrapper_around_a_run_keeps_both() {
    let tags = read_orig("{\\i1}Hello {\\b1}world{\\b0}{\\i0}");
    assert_eq!(to_utf8(&tags.leading), "{\\i1}");
    assert_eq!(to_utf8(&tags.trailing), "{\\i0}");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(
        compose(&tags, &draft("Hola mundo", &[(5, 10, 1)])),
        "{\\i1}Hola {\\b1}mundo{\\b0}{\\i0}"
    );
    expect_round_trip(&tags, &draft("Hola mundo", &[(5, 10, 1)]));
}

// parity: TagTransfer.ARunOnTheSecondRowOfALine
#[test]
fn a_run_on_the_second_row_of_a_line() {
    let tags = read_orig("First row\\N{\\i1}second row{\\i0}");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "second row");
    assert!(tags.trailing.is_empty());
    expect_round_trip(&tags, &draft("Uno\\Ndos", &[(5, 8, 1)]));
}

// parity: TagTransfer.ANamedResetTakesThatStylesValues
#[test]
fn a_named_reset_takes_that_styles_values() {
    let plain = StyleValues {
        name: "Default".into(),
        ..Default::default()
    };
    let alt = StyleValues {
        name: "Alt".into(),
        bold: true,
        ..Default::default()
    };
    let styles = vec![plain.clone(), alt];
    let tags = read_original_tags(&to_utf16("a{\\rAlt}b{\\b1}c{\\r}d"), Some(&plain), &styles);
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "bc");
    expect_round_trip(&tags, &draft("x y", &[(0, 1, 1)]));
    let unknown = read_original_tags(&to_utf16("a{\\rAlt}b{\\b1}c{\\r}d"), Some(&plain), &[]);
    assert_eq!(unknown.runs.len(), 1);
    assert_eq!(to_utf8(&unknown.runs[0].text), "c");
}

// parity: TagTransfer.ALeadingNamedResetEndsTheRunsInside
#[test]
fn a_leading_named_reset_ends_the_runs_inside() {
    let plain = StyleValues {
        name: "Default".into(),
        ..Default::default()
    };
    let alt = StyleValues {
        name: "Alt".into(),
        italic: true,
        ..Default::default()
    };
    let styles = vec![plain.clone(), alt];
    let tags = read_original_tags(&to_utf16("{\\rAlt}a{\\i0}b"), Some(&plain), &styles);
    assert_eq!(to_utf8(&tags.leading), "{\\rAlt}");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
    assert_eq!(
        compose(&tags, &draft("x y z", &[(2, 3, 1)])),
        "{\\rAlt}x {\\i0}y{\\rAlt} z"
    );
    let trailing = read_original_tags(&to_utf16("{\\rAlt}a{\\r}"), Some(&plain), &styles);
    assert_eq!(to_utf8(&trailing.trailing), "{\\r}");
}

// parity: TagTransfer.AFlagOutOfRangeIsTheActiveStyles
#[test]
fn a_flag_out_of_range_is_the_active_styles() {
    assert!(read_orig("a{\\i2}b{\\i0}c").runs.is_empty());
    assert!(read_orig("a{\\u-1}b{\\u0}c").runs.is_empty());
    assert!(read_orig("a{\\b50}b{\\b0}c").runs.is_empty());
    let plain = StyleValues {
        name: "Default".into(),
        italic: true,
        ..Default::default()
    };
    let alt = StyleValues {
        name: "Alt".into(),
        ..Default::default()
    };
    let styles = vec![plain.clone(), alt];
    let tags = read_original_tags(&to_utf16("{\\rAlt}a{\\i1}b{\\i2}c"), Some(&plain), &styles);
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
}

// parity: TagTransfer.SignedNumbersReadAsTheRendererReadsThem
#[test]
fn signed_numbers_read_as_the_renderer_reads_them() {
    assert!(read_orig("a{\\frz-0}b").runs.is_empty());
    assert!(read_orig("a{\\frz+0}b").runs.is_empty());
    let drawing = read_orig("{\\p-0}a {\\i1}b{\\i0}");
    assert!(!drawing.drawing);
    assert_eq!(drawing.runs.len(), 1);
    let plus = read_orig("a {\\i+1}b{\\i0} c");
    assert_eq!(plus.runs.len(), 1);
    assert_eq!(to_utf8(&plus.runs[0].text), "b");
}

// parity: TagTransfer.ARunOpensWithEveryTransformStillRunning
#[test]
fn a_run_opens_with_every_transform_still_running() {
    let tags = read_orig("a {\\t(\\fs20)}b {\\t(\\bord2)}c{\\r} d");
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(to_utf8(&tags.runs[1].text), "c");
    let d = draft("x y z", &[(2, 3, 2)]);
    assert_eq!(compose(&tags, &d), "x {\\t(\\fs20)\\t(\\bord2)}y{\\r} z");
    expect_round_trip(&tags, &d);
}

// parity: TagTransfer.ARelativeSizeOpensAsTheSizeItGives
#[test]
fn a_relative_size_opens_as_the_size_it_gives() {
    let style = StyleValues {
        name: "Default".into(),
        fontsize: "20".into(),
        ..Default::default()
    };
    let styles = vec![style.clone()];
    let tags = read_original_tags(
        &to_utf16("a {\\fs30}b {\\fs+5}c{\\fs20} d"),
        Some(&style),
        &styles,
    );
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(to_utf8(&tags.runs[1].text), "c");
    let d = draft("x y z", &[(2, 3, 2)]);
    assert_eq!(compose(&tags, &d), "x {\\fs45}y{\\fs20} z");
    expect_round_trip(&tags, &d);
}

// parity: TagTransfer.NoSuggestionAcrossTheTranslatorsOwnTags
#[test]
fn no_suggestion_across_the_translators_own_tags() {
    let tags = read_orig("I {\\i1}Tokyo{\\i0} x");
    assert!(suggest_placements(&tags, &draft("To{\\b1}ky{\\b0}o", &[])).is_empty());
    assert_eq!(
        suggest_placements(&tags, &draft("{\\b1}Tokyo{\\b0}", &[])).len(),
        1
    );
}

// parity: TagTransfer.NoSuggestionForTextTwoRunsShare
#[test]
fn no_suggestion_for_text_two_runs_share() {
    let tags = read_orig("I {\\i1}Tokyo{\\i0} and {\\b1}Tokyo{\\b0} x");
    assert_eq!(tags.runs.len(), 2);
    assert!(suggest_placements(&tags, &draft("Tokyo y", &[])).is_empty());
    assert_eq!(
        suggest_placements(&tags, &draft("Tokyo y", &[(6, 7, 2)])).len(),
        1
    );
}

// parity: TagTransfer.AResetClosesBeforeTheNextRunOpens
#[test]
fn a_reset_closes_before_the_next_run_opens() {
    let tags = read_orig("x {\\u1}U{\\r} x {\\b1}B{\\r} x");
    assert_eq!(tags.runs.len(), 2);
    let d = draft("y BU y", &[(2, 3, 2), (3, 4, 1)]);
    assert_eq!(compose(&tags, &d), "y {\\b1}B{\\r\\u1}U{\\r} y");
    expect_round_trip(&tags, &d);
    let shared = read_orig("x {\\i1\\u1}U{\\r} x {\\i1\\b1}B{\\r} x");
    assert_eq!(shared.runs.len(), 2);
    expect_round_trip(&shared, &draft("y BU y", &[(2, 3, 2), (3, 4, 1)]));
}

// parity: TagTransfer.ADrawingScaleBelowOneIsText
#[test]
fn a_drawing_scale_below_one_is_text() {
    assert!(!read_orig("{\\p-1}a {\\i1}b{\\i0} c").drawing);
    assert_eq!(read_orig("{\\p-1}a {\\i1}b{\\i0} c").runs.len(), 1);
    assert!(!read_orig("{\\p0.5}a").drawing);
    assert!(read_orig("{\\p1}m 0 0 l 1 1").drawing);
}

// parity: TagTransfer.SpacesAfterTheBackslashAreSkipped
#[test]
fn spaces_after_the_backslash_are_skipped() {
    let tags = read_orig("a {\\ i1}b{\\i0} c");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
    assert_eq!(
        to_utf8(&read_orig("a {\\\t pos(1,2)}b").leading),
        "{\\\t pos(1,2)}"
    );
}

// parity: TagTransfer.TheEncodingIsAWholeNumber
#[test]
fn the_encoding_is_a_whole_number() {
    let style = StyleValues {
        name: "Default".into(),
        encoding: "1".into(),
        ..Default::default()
    };
    let styles = vec![style.clone()];
    assert!(
        read_original_tags(&to_utf16("a {\\fe1.5}b{\\fe1} c"), Some(&style), &styles)
            .runs
            .is_empty()
    );
    assert_eq!(
        read_original_tags(&to_utf16("a {\\fe2}b{\\fe1} c"), Some(&style), &styles)
            .runs
            .len(),
        1
    );
}

// parity: TagTransfer.NoSuggestionInATextWhoseBracesDontClose
#[test]
fn no_suggestion_in_a_text_whose_braces_dont_close() {
    let tags = read_orig("I {\\i1}Tokyo{\\i0} x");
    assert!(suggest_placements(&tags, &draft("Tokyo {", &[])).is_empty());
    assert!(suggest_placements(&tags, &draft("Tokyo }", &[])).is_empty());
    assert_eq!(suggest_placements(&tags, &draft("Tokyo {}", &[])).len(), 1);
}

// parity: TagTransfer.SpacesAfterATrailingTagStayAfterIt
#[test]
fn spaces_after_a_trailing_tag_stay_after_it() {
    let original = to_utf16("{\\fs40}a{\\r}\\h");
    let tags = read_original_tags(&original, None, &[]);
    assert_eq!(to_utf8(&tags.trailing), "{\\r}\\h");
    let pasted = draft_of_original(&original, &tags);
    assert_eq!(to_utf8(&pasted.body), "a");
    assert_eq!(compose(&tags, &pasted), to_utf8(&original));
    expect_round_trip(&tags, &draft("b", &[]));
    let two = read_orig("{\\i1\\b1}a{\\i0}\\N{\\b0} ");
    assert_eq!(to_utf8(&two.trailing), "{\\i0}\\N{\\b0} ");
    assert_eq!(
        compose(&two, &draft("b", &[])),
        "{\\i1\\b1}b{\\i0}\\N{\\b0} "
    );
    assert_eq!(to_utf8(&read_orig("{\\i1}a\\h{\\i0}").trailing), "{\\i0}");
}

// parity: TagTransfer.ATransformWithNoTagIsNoRun
#[test]
fn a_transform_with_no_tag_is_no_run() {
    assert!(read_orig("a {\\t()}b{\\r} c").runs.is_empty());
    assert!(read_orig("a {\\t(0,10,1)}b{\\r} c").runs.is_empty());
    assert!(read_orig("a {\\t(\\foo1)}b{\\r} c").runs.is_empty());
    assert_eq!(read_orig("a {\\t(\\fs20)}b{\\r} c").runs.len(), 1);
}

// parity: TagTransfer.AColourTakesOnlyAnUppercaseH
#[test]
fn a_colour_takes_only_an_uppercase_h() {
    let style = StyleValues {
        name: "Default".into(),
        primary: StyleColour {
            r: 255,
            g: 255,
            b: 255,
            a: 0,
        },
        ..Default::default()
    };
    let styles = vec![style.clone()];
    let tags = read_original_tags(
        &to_utf16("a {\\c&hFFFFFF&}b{\\c&HFFFFFF&} c"),
        Some(&style),
        &styles,
    );
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].differs[&to_utf16("1c")]), "000000");
}

// parity: TagTransfer.TwoRunsAlikeSideBySideStayTwo
#[test]
fn two_runs_alike_side_by_side_stay_two() {
    let tags = read_orig("Say {\\i1}one{\\i0} and {\\i1}two{\\i0}");
    assert_eq!(tags.runs.len(), 2);
    let d = draft("xy z", &[(0, 1, 1), (1, 2, 2)]);
    assert_eq!(compose(&tags, &d), "{\\i1}x{\\i0\\i1}y{\\i0} z");
    expect_round_trip(&tags, &d);
    assert_eq!(read_orig("a {\\i1}b{\\i0\\i1}c{\\i0} d").runs.len(), 2);
    assert_eq!(read_orig("a {\\i1}b{\\i1}c{\\i0} d").runs.len(), 1);
}

// parity: TagTransfer.AScaleForTwoOpensTheOneARunChanges
#[test]
fn a_scale_for_two_opens_the_one_a_run_changes() {
    let style = StyleValues {
        name: "Default".into(),
        outline_width: "0".into(),
        ..Default::default()
    };
    let styles = vec![style.clone()];
    let tags = read_original_tags(
        &to_utf16("a {\\bord5}A{\\xbord0}B{\\bord0} c"),
        Some(&style),
        &styles,
    );
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(to_utf8(&tags.runs[1].text), "B");
    let d = draft("x y z", &[(2, 3, 2)]);
    assert_eq!(compose(&tags, &d), "x {\\ybord5}y{\\bord0} z");
    expect_round_trip(&tags, &d);
    expect_round_trip(&tags, &draft("x yw z", &[(2, 3, 1), (3, 4, 2)]));
    expect_round_trip(&tags, &draft("x yw z", &[(2, 3, 2), (3, 4, 1)]));
}

// parity: TagTransfer.SpacesBeforeALeadingTagStayBeforeIt
#[test]
fn spaces_before_a_leading_tag_stay_before_it() {
    let original = to_utf16("\\h{\\fs40}a{\\r}");
    let tags = read_original_tags(&original, None, &[]);
    assert_eq!(to_utf8(&tags.leading), "\\h{\\fs40}");
    let pasted = draft_of_original(&original, &tags);
    assert_eq!(to_utf8(&pasted.body), "a");
    assert_eq!(compose(&tags, &pasted), to_utf8(&original));
    expect_round_trip(&tags, &draft("b", &[]));
    let after = read_orig("{\\fs40}\\h{}a");
    assert_eq!(to_utf8(&after.leading), "{\\fs40}");
    assert_eq!(
        to_utf8(&draft_of_original(&to_utf16("{\\fs40}\\h{}a"), &after).body),
        "\\ha"
    );
}

// parity: TagTransfer.AColourMayBeSigned
#[test]
fn a_colour_may_be_signed() {
    let style = StyleValues {
        name: "Default".into(),
        ..Default::default()
    };
    let styles = vec![style.clone()];
    let tags = read_original_tags(&to_utf16("a {\\c-1}b{\\c} c"), Some(&style), &styles);
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].differs[&to_utf16("1c")]), "FFFFFF");
    let alpha = read_original_tags(&to_utf16("a {\\1a+FF}b{\\1a} c"), Some(&style), &styles);
    assert_eq!(to_utf8(&alpha.runs[0].differs[&to_utf16("1a")]), "FF");
}

// parity: TagTransfer.LongStyleValuesAndTheirComparisonsAreBounded
#[test]
fn long_style_values_and_their_comparisons_are_bounded() {
    let mut style = StyleValues {
        name: "Default".into(),
        fontname: "f".repeat(MAX_TAG_TRANSFER_UNITS + 1),
        ..Default::default()
    };
    let mut styles = vec![style.clone()];
    assert!(read_original_tags(&to_utf16("a {\\i1}b{\\i0} c"), Some(&style), &styles).malformed);
    style.fontname = "f".repeat(8000);
    styles = vec![style.clone()];
    let mut many = String::from("a {");
    for _ in 0..200 {
        many.push_str("\\i0");
    }
    many.push_str("}b {\\i1}c{\\i0} d");
    assert!(read_original_tags(&to_utf16(&many), Some(&style), &styles).malformed);
}

// parity: TagTransfer.RunSettersCopiedAreBounded
#[test]
fn run_setters_copied_are_bounded() {
    let plain = StyleValues {
        name: "Default".into(),
        ..Default::default()
    };
    let make_style = |name: &str, font: &str, size: &str| StyleValues {
        name: name.into(),
        fontname: font.into(),
        fontsize: size.into(),
        primary: StyleColour {
            r: 1,
            g: 2,
            b: 3,
            a: 0,
        },
        secondary: StyleColour {
            r: 1,
            g: 2,
            b: 3,
            a: 0,
        },
        outline: StyleColour {
            r: 1,
            g: 2,
            b: 3,
            a: 0,
        },
        back: StyleColour {
            r: 1,
            g: 2,
            b: 3,
            a: 0,
        },
        bold: true,
        italic: true,
        underline: true,
        strike_out: true,
        scale_x: "120".into(),
        scale_y: "120".into(),
        spacing: "3".into(),
        angle: "3".into(),
        outline_width: "3".into(),
        shadow: "3".into(),
        ..Default::default()
    };
    let a = make_style("A", "FA", "30");
    let b = make_style("B", "FB", "31");
    let styles = vec![plain.clone(), a, b];
    let mut original = String::from("x");
    for i in 0..700 {
        original.push_str(if i % 2 != 0 { "{\\rB}b" } else { "{\\rA}a" });
    }
    original.push_str("{\\");
    original.push_str(&" ".repeat(8000));
    original.push_str("r}y");
    let orig_u16 = to_utf16(&original);
    assert!(orig_u16.len() <= MAX_TAG_TRANSFER_UNITS);
    let tags = read_original_tags(&orig_u16, Some(&plain), &styles);
    assert!(tags.malformed);
    let mut short = String::from("x{\\rA}a{\\rB}b{\\");
    short.push_str(&" ".repeat(8000));
    short.push_str("r}y");
    assert_eq!(
        read_original_tags(&to_utf16(&short), Some(&plain), &styles)
            .runs
            .len(),
        2
    );
}

// parity: TagTransfer.ResetStyleLookupsAreBounded
#[test]
fn reset_style_lookups_are_bounded() {
    let styles: Vec<StyleValues> = (0..4096)
        .map(|i| StyleValues {
            name: format!("S{i}"),
            ..Default::default()
        })
        .collect();
    let mut same = String::from("a {\\i1}b{\\i0} c");
    for i in 0..1000 {
        same.push_str(if i % 2 != 0 { "{\\r}x" } else { "{\\rGone}x" });
    }
    assert!(!read_original_tags(&to_utf16(&same), Some(&styles[0]), &styles).malformed);
    let mut names = String::from("{");
    for i in 0..1000 {
        names.push_str(&format!("\\rGone{i}"));
    }
    names.push_str("}a {\\i1}b{\\i0} c");
    assert!(read_original_tags(&to_utf16(&names), Some(&styles[0]), &styles).malformed);
}

// parity: TagTransfer.GroupsSetAgainstRunsAreBounded
#[test]
fn groups_set_against_runs_are_bounded() {
    let lines = |count: usize| -> (Vec<u16>, Vec<u16>) {
        let mut original = String::from("w");
        let mut translation = String::new();
        for i in 0..count {
            original.push_str(&format!("{{\\fnF{i}}}a{{\\fn}}w"));
            if i + 1 < count {
                translation.push_str(&format!("{{\\fnG{i}}}y{{\\fn}} "));
            } else {
                translation.push_str(&format!("{{\\fnF{i}}}z{{\\fn}}"));
            }
        }
        (to_utf16(&original), to_utf16(&translation))
    };
    let (few, few_translated) = lines(20);
    let few_tags = read_original_tags(&few, None, &[]);
    assert_eq!(few_tags.runs.len(), 20);
    assert_eq!(
        read_translation(&few_tags, &few_translated, &[])
            .placements
            .len(),
        1
    );
    let (many, many_translated) = lines(500);
    let many_tags = read_original_tags(&many, None, &[]);
    assert_eq!(many_tags.runs.len(), 500);
    let read = read_translation(&many_tags, &many_translated, &[]);
    assert!(read.placements.is_empty());
    assert_eq!(read.body, many_translated);
}

// parity: TagTransfer.RunsSideBySideAcrossTheTranslatorsTagsReadBack
#[test]
fn runs_side_by_side_across_the_translators_tags_read_back() {
    let tags = read_orig("x {\\i1}a{\\i0} y {\\b1}b{\\b0} z");
    assert_eq!(tags.runs.len(), 2);
    let d = draft("A{\\u1}BC{\\u0}DE", &[(0, 1, 1), (6, 7, 2)]);
    let saved = compose_translation(&tags, &d, None);
    assert_eq!(to_utf8(&saved), "{\\i1}A{\\i0\\b1}{\\u1}B{\\b0}C{\\u0}DE");
    let read = read_translation(&tags, &saved, &[]);
    assert_eq!(to_utf8(&read.body), to_utf8(&d.body));
    assert_eq!(read.placements, vec![rp(0, 1, 1), rp(1, 7, 2)]);
    assert_eq!(compose(&tags, &read), to_utf8(&saved));
}

// parity: TagTransfer.AResetEndingARunKeepsTheBaseItUndid
#[test]
fn a_reset_ending_a_run_keeps_the_base_it_undid() {
    let tags = read_orig("{\\b1}x{\\u1}A{\\r}y{\\b1}z");
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(to_utf8(&tags.runs[0].text), "A");
    let d = draft("AB", &[(0, 1, 1)]);
    assert_eq!(compose(&tags, &d), "{\\b1}{\\u1}A{\\r\\b1}B");
    expect_round_trip(&tags, &d);
}

// parity: TagTransfer.AResetOpeningARunComesAfterTheClosings
#[test]
fn a_reset_opening_a_run_comes_after_the_closings() {
    let tags = read_orig("{\\fs30}x{\\r}A{\\fs30}x{\\r}B{\\fs30}x");
    assert_eq!(tags.runs.len(), 2);
    let d = draft("AB", &[(0, 1, 1), (1, 2, 2)]);
    assert_eq!(compose(&tags, &d), "{\\fs30}{\\r}A{\\fs30\\r}B{\\fs30}");
    expect_round_trip(&tags, &d);
}

// parity: TagTransfer.EscapedBracesCarryNothing
#[test]
fn escaped_braces_carry_nothing() {
    let original = to_utf16("Say \\{name\\} {\\i1}x{\\i0} y");
    let tags = read_original_tags(&original, None, &[]);
    assert!(tags.malformed);
    assert_eq!(draft_of_original(&original, &tags).body, original);
}

// parity: TagTransfer.ANamedResetTakesTheLastStyleOfTheName
#[test]
fn a_named_reset_takes_the_last_style_of_the_name() {
    let plain = StyleValues {
        name: "Default".into(),
        ..Default::default()
    };
    let first = StyleValues {
        name: "A".into(),
        ..Default::default()
    };
    let last = StyleValues {
        name: "A".into(),
        bold: true,
        ..Default::default()
    };
    let styles = vec![plain.clone(), first, last];
    let tags = read_original_tags(&to_utf16("a {\\rA}b{\\b0}c{\\r} d"), Some(&plain), &styles);
    assert_eq!(tags.runs.len(), 2);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
}

// parity: TagTransfer.AnOrderAsPlacedDecidesARunUnderOwnFormatting
#[test]
fn an_order_as_placed_decides_a_run_under_own_formatting() {
    let tags = read_orig("a {\\i1}b{\\i0} c {\\b1}d{\\b0} e");
    assert_eq!(tags.runs.len(), 2);
    let d = draft("{\\i1}x{\\i0} y", &[(5, 6, 2)]);
    let saved = compose_translation(&tags, &d, None);
    let read = read_translation(&tags, &saved, &[2]);
    assert_eq!(read.placements.len(), 1, "{}", to_utf8(&saved));
    assert_eq!(read.placements[0].run, 2);
    assert_eq!(compose_translation(&tags, &read, None), saved);
}

// parity: TagTransfer.AnOrderTheTranslationNeedsIsKeptForThatTranslation
#[test]
fn an_order_the_translation_needs_is_kept_for_that_translation() {
    let tags = read_orig("a {\\i1}b{\\i0} c {\\b1}d{\\b0} e");
    let saved = compose(&tags, &draft("{\\i1}x{\\i0} y", &[(5, 6, 2)]));
    let value = run_order_value(&tags, &saved, &[2]).unwrap();
    assert_eq!(value.len(), 2 + 16 + 2, "{value}");
    assert!(value.starts_with("1;"));
    assert!(value.ends_with(";2"));
    let order = saved_run_order(&value, &saved).unwrap();
    assert_eq!(order, vec![2]);
    let read = read_translation_in_order(&tags, &to_utf16(&saved), &order);
    assert_eq!(read.placements.len(), 1);
    assert_eq!(read.placements[0].run, 2);
    assert!(saved_run_order(&value, &format!("{saved} ")).is_none());
}

// parity: TagTransfer.AnOrderTheTranslationReadsBackWithoutIsNotKept
#[test]
fn an_order_the_translation_reads_back_without_is_not_kept() {
    let tags = read_orig("a {\\i1}b{\\i0} c {\\b1}d{\\b0} e");
    let saved = compose(&tags, &draft("x y", &[(0, 1, 2), (2, 3, 1)]));
    assert!(run_order_value(&tags, &saved, &[2, 1]).is_none());
    assert!(run_order_value(&tags, &saved, &[]).is_none());
}

// parity: TagTransfer.AMalformedKeptOrderIsIgnored
#[test]
fn a_malformed_kept_order_is_ignored() {
    let tags = read_orig("a {\\i1}b{\\i0} c {\\b1}d{\\b0} e");
    let saved = compose(&tags, &draft("{\\i1}x{\\i0} y", &[(5, 6, 2)]));
    let value = run_order_value(&tags, &saved, &[2]).unwrap();
    let prefix = &value[..value.len() - 1];
    for list in ["", "0", "-1", "x", "2,", ",2", "2,,1", "99999999999"] {
        assert!(
            saved_run_order(&format!("{prefix}{list}"), &saved).is_none(),
            "{list}"
        );
    }
    assert_eq!(
        saved_run_order(&format!("{prefix}2,1"), &saved),
        Some(vec![2, 1])
    );
    assert!(saved_run_order(&format!("2{}", &value[1..]), &saved).is_none());
}

// parity: TagTransfer.TextModeAgainIsNoDrawing
#[test]
fn text_mode_again_is_no_drawing() {
    let tags = read_orig("{\\p1\\p0\\an8}Hello");
    assert!(!tags.drawing);
    assert_eq!(to_utf8(&tags.leading), "{\\p1\\p0\\an8}");
}

// parity: TagTransfer.ALeadingResetEndsWhatItUndid
#[test]
fn a_leading_reset_ends_what_it_undid() {
    assert!(
        read_orig("{\\t(\\fs20)\\r}a {\\t(\\bord2)}b")
            .runs
            .is_empty()
    );
}

// parity: TagTransfer.ARunOfSpacesAloneIsNoRun
#[test]
fn a_run_of_spaces_alone_is_no_run() {
    assert!(read_orig("a{\\i1}\u{00A0}{\\i0}b").runs.is_empty());
    assert!(
        read_orig("a {\\i1}\u{00A0} \u{00A0}{\\i0} b")
            .runs
            .is_empty()
    );
}

// parity: TagTransfer.ValuesTheRendererClampsOrResetsAreNoRun
#[test]
fn values_the_renderer_clamps_or_resets_are_no_run() {
    let style = StyleValues {
        name: "Default".into(),
        fontname: "Arial".into(),
        outline_width: "0".into(),
        shadow: "0".into(),
        ..Default::default()
    };
    let styles = vec![style.clone()];
    let runs = |text: &str| {
        read_original_tags(&to_utf16(text), Some(&style), &styles)
            .runs
            .len()
    };
    assert_eq!(runs("a {\\fn0}b{\\fnArial} c"), 0);
    assert_eq!(runs("a {\\bord-1}b{\\bord0} c"), 0);
    assert_eq!(runs("a {\\shad-3}b{\\shad0} c"), 0);
    assert_eq!(runs("a {\\blur-2}b{\\blur0} c"), 0);
    assert_eq!(runs("a {\\be0.4}b{\\be0} c"), 0);
    assert_eq!(runs("a {\\xshad-3}b{\\xshad0} c"), 1);
    let fsc = read_original_tags(&to_utf16("a {\\fscx200}b {\\fsc}c"), Some(&style), &styles);
    assert_eq!(fsc.runs.len(), 1);
    assert_eq!(to_utf8(&fsc.runs[0].text), "b");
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

// parity: TagTransfer.SuggestionsKeepToWholeWordsInEveryScript
#[test]
fn suggestions_keep_to_whole_words_in_every_script() {
    let tags = read_orig("I {\\i1}a{\\i0} b");
    assert!(suggest_placements(&tags, &draft("éa b", &[])).is_empty());
    assert!(suggest_placements(&tags, &draft("жa b", &[])).is_empty());
    assert_eq!(suggest_placements(&tags, &draft("«a» b", &[])).len(), 1);
    assert_eq!(suggest_placements(&tags, &draft("x、a", &[])).len(), 1);
}

// parity: TagTransfer.EqualRunsKeepTheNumberTheTranslatorChose
#[test]
fn equal_runs_keep_the_number_the_translator_chose() {
    let tags = read_orig("Say {\\i1}one{\\i0} and {\\i1}two{\\i0}");
    assert_eq!(tags.runs.len(), 2);
    let saved = compose_translation(&tags, &draft("Di uno y dos", &[(9, 12, 2)]), None);
    let mut read = read_translation(&tags, &saved, &[]);
    assert_eq!(read.placements.len(), 1);
    assert_eq!(read.placements[0].run, 1);
    relabel_runs(&tags, &mut read, &run_order(&[rp(9, 12, 2)]));
    assert_eq!(read.placements[0].run, 2);
    let mut other = read_translation(&tags, &saved, &[]);
    relabel_runs(&tags, &mut other, &[2, 1]);
    assert_eq!(other.placements[0].run, 1);
}

// parity: TagTransfer.ARunNothingEndsIsNotOffered
#[test]
fn a_run_nothing_ends_is_not_offered() {
    assert!(read_orig("a {\\t(\\fs40)}b").runs.is_empty());
    let reset = read_orig("a {\\t(\\fs40)}b{\\r} c");
    assert_eq!(reset.runs.len(), 1);
    assert_eq!(to_utf8(&reset.runs[0].text), "b");
    expect_round_trip(&reset, &draft("x y", &[(0, 1, 1)]));
}

// parity: TagTransfer.LongStylesResetOftenCarryNothing
#[test]
fn long_styles_reset_often_carry_nothing() {
    let a = StyleValues {
        name: "A".into(),
        fontname: "a".repeat(8000),
        ..Default::default()
    };
    let b = StyleValues {
        name: "B".into(),
        fontname: "b".repeat(8000),
        ..Default::default()
    };
    let styles = vec![a.clone(), b];
    let mut text = String::new();
    for i in 0..500 {
        text.push_str(if i % 2 != 0 { "{\\rA}x" } else { "{\\rB}x" });
    }
    assert!(read_original_tags(&to_utf16(&text), Some(&a), &styles).malformed);
    assert!(!read_original_tags(&to_utf16("{\\rB}x{\\rA}y"), Some(&a), &styles).malformed);
}

// parity: TagTransfer.AnEditedOriginalsRunsAreMatchedByFormattingAndText
#[test]
fn an_edited_originals_runs_are_matched_by_formatting_and_text() {
    let before = read_orig("Say {\\i1}one{\\i0} now");
    assert_eq!(before.runs.len(), 1);
    assert_eq!(
        match_runs(
            &before,
            &read_orig("Say {\\b1}so{\\b0} {\\i1}one{\\i0} now")
        ),
        vec![2]
    );
    assert_eq!(
        match_runs(&before, &read_orig("Say {\\b1}one{\\b0} now")),
        vec![1]
    );
    assert_eq!(
        match_runs(&before, &read_orig("Say {\\i1}uno{\\i0} now")),
        vec![1]
    );
    assert_eq!(
        match_runs(&before, &read_orig("Say {\\b1}uno{\\b0} now")),
        vec![0]
    );
    assert_eq!(match_runs(&before, &read_orig("Say one now")), vec![0]);
    let two = read_orig("a{\\i1}one{\\i0}x{\\i1}two{\\i0}z");
    assert_eq!(
        match_runs(&two, &read_orig("a{\\i1}two{\\i0}x{\\i1}two{\\i0}z")),
        vec![1, 2]
    );
}

// parity: TagTransfer.APlacedRunKeepsTheTranslatorsOwnFormattingAroundIt
#[test]
fn a_placed_run_keeps_the_translators_own_formatting_around_it() {
    let reset = read_orig("a{\\fs20}b{\\r}c");
    assert_eq!(reset.runs.len(), 1);
    assert!(keeps_own_formatting(&reset, &draft("{\\fs20}XYZ", &[])));
    assert_eq!(
        compose(&reset, &draft("{\\fs20}XYZ", &[(8, 9, 1)])),
        "{\\fs20}X{\\fs20}Y{\\r}Z"
    );
    assert!(!keeps_own_formatting(
        &reset,
        &draft("{\\fs20}XYZ", &[(8, 9, 1)])
    ));
    assert!(keeps_own_formatting(
        &reset,
        &draft("X{\\u1}Y{\\u0}Z", &[(12, 13, 1)])
    ));
    let italic = read_orig("a {\\i1}b{\\i0} c");
    assert!(keeps_own_formatting(
        &italic,
        &draft("{\\b1}XYZ", &[(6, 7, 1)])
    ));
    assert!(keeps_own_formatting(&italic, &draft("XYZ", &[(1, 2, 1)])));
    let two = read_orig("a{\\fs20}c{\\i1}d{\\r}z");
    assert_eq!(two.runs.len(), 2);
    assert!(!keeps_own_formatting(
        &two,
        &draft("C{\\r}D", &[(0, 1, 1), (5, 6, 2)])
    ));
}

// parity: TagTransfer.AResetClosesTheWholeLineWrapper
#[test]
fn a_reset_closes_the_whole_line_wrapper() {
    let tags = read_orig("{\\i1}Hello{\\r}");
    assert_eq!(to_utf8(&tags.leading), "{\\i1}");
    assert_eq!(to_utf8(&tags.trailing), "{\\r}");
    assert_eq!(compose(&tags, &draft("Hola", &[])), "{\\i1}Hola{\\r}");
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

// parity: TagTransfer.NoSuggestionsPastTheLengthBound
#[test]
fn no_suggestions_past_the_length_bound() {
    let tags = read_orig("I {\\i1}a{\\i0} b");
    let mut body = "x".repeat(MAX_TAG_TRANSFER_UNITS);
    body.push_str(" a");
    assert!(suggest_placements(&tags, &draft(&body, &[])).is_empty());
    assert_eq!(suggest_placements(&tags, &draft("x a", &[])).len(), 1);
}

// parity: TagTransfer.ANumberWithNoDigitsIsZero
#[test]
fn a_number_with_no_digits_is_zero() {
    assert!(read_orig("a{\\fspabc}b{\\fsp0}c").runs.is_empty());
    assert!(read_orig("a{\\fspinf}b{\\fsp0}c").runs.is_empty());
    assert!(read_orig("a{\\iabc}b{\\i0}c").runs.is_empty());
    let tags = read_orig("a {\\fe x}b{\\fe0} c{\\fe} d");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "b c");
}

// parity: TagTransfer.AnArgumentIsSplitAsLibassSplitsIt
#[test]
fn an_argument_is_split_as_libass_splits_it() {
    let parenthesised = read_orig("a {\\bord(3)}b{\\bord3} c{\\r} d");
    assert_eq!(parenthesised.runs.len(), 1);
    assert_eq!(to_utf8(&parenthesised.runs[0].text), "b c");
    let style = StyleValues {
        name: "Default".into(),
        fontsize: "20".into(),
        ..Default::default()
    };
    let styles = vec![style.clone()];
    let spaced = read_original_tags(
        &to_utf16("a {\\fs30}b {\\fs +5}c{\\fs20} d"),
        Some(&style),
        &styles,
    );
    assert_eq!(spaced.runs.len(), 2);
    assert_eq!(to_utf8(&spaced.runs[1].differs[&to_utf16("fs")]), "5");
}

// parity: TagTransfer.ADrawingScaleIsItsWholeNumberPrefix
#[test]
fn a_drawing_scale_is_its_whole_number_prefix() {
    assert!(read_orig("{\\p1e-3\\an8}m 0 0").drawing);
    assert!(read_orig("{\\p 2}m 0 0").drawing);
}

// parity: TagTransfer.AResetToAStyleTheDocumentLacksIsTheLines
#[test]
fn a_reset_to_a_style_the_document_lacks_is_the_lines() {
    let plain = StyleValues {
        name: "Default".into(),
        ..Default::default()
    };
    let alt = StyleValues {
        name: "Alt".into(),
        italic: true,
        ..Default::default()
    };
    let styles = vec![plain.clone(), alt];
    assert!(
        read_original_tags(&to_utf16("a{\\rGone}b{\\r}c"), Some(&plain), &styles)
            .runs
            .is_empty()
    );
    assert!(
        read_original_tags(&to_utf16("a{\\r Alt}b{\\r}c"), Some(&plain), &styles)
            .runs
            .is_empty()
    );
    assert_eq!(
        read_original_tags(&to_utf16("a{\\rAlt}b{\\r}c"), Some(&plain), &styles)
            .runs
            .len(),
        1
    );
}

// parity: TagTransfer.ASpacedTransformOpensItsRun
#[test]
fn a_spaced_transform_opens_its_run() {
    let tags = read_orig("a{\\ t(\\fs20)\\ t(\\bord2)}B{\\r}c");
    assert_eq!(tags.runs.len(), 1);
    let d = draft("xYz", &[(1, 2, 1)]);
    assert_eq!(compose(&tags, &d), "x{\\ t(\\fs20)\\ t(\\bord2)}Y{\\r}z");
    expect_round_trip(&tags, &d);
    let shared = read_orig("x {\\i1\\u1}U{\\ r} x {\\i1\\b1}B{\\ r} x");
    assert_eq!(shared.runs.len(), 2);
    let both = draft("y BU y", &[(2, 3, 2), (3, 4, 1)]);
    assert_eq!(
        compose(&shared, &both),
        "y {\\i1\\b1}B{\\ r\\i1\\u1}U{\\ r} y"
    );
    expect_round_trip(&shared, &both);
}

// parity: TagTransfer.AClipAnimatedAmongOtherTagsGoesToTheFront
#[test]
fn a_clip_animated_among_other_tags_goes_to_the_front() {
    let tags = read_orig("a{\\t(0,500,\\clip(0,0,100,100)\\fs20)}b{\\r}c");
    assert_eq!(to_utf8(&tags.leading), "{\\t(0,500,\\clip(0,0,100,100))}");
    assert_eq!(tags.runs.len(), 1);
    assert_eq!(to_utf8(&tags.runs[0].text), "b");
    assert_eq!(
        compose(&tags, &draft("xyz", &[])),
        "{\\t(0,500,\\clip(0,0,100,100))}xyz"
    );
    let d = draft("xyz", &[(1, 2, 1)]);
    assert_eq!(
        compose(&tags, &d),
        "{\\t(0,500,\\clip(0,0,100,100))}x{\\t(0,500,\\fs20)}y{\\r}z"
    );
    expect_round_trip(&tags, &d);
}

// parity: TagTransfer.AdjacentRunsWriteOnlyTheTransformsTheyAdd
#[test]
fn adjacent_runs_write_only_the_transforms_they_add() {
    let tags = read_orig("a{\\t(\\fs30)}A{\\t(\\bord2)}B{\\r}c");
    assert_eq!(tags.runs.len(), 2);
    let d = draft("XY", &[(0, 1, 1), (1, 2, 2)]);
    assert_eq!(compose(&tags, &d), "{\\t(\\fs30)}X{\\t(\\bord2)}Y{\\r}");
    expect_round_trip(&tags, &d);
    let reset = read_orig("a{\\t(\\fs30)}A{\\r\\t(\\bord2)}B{\\r}c");
    assert_eq!(reset.runs.len(), 2);
    assert_eq!(compose(&reset, &d), "{\\t(\\fs30)}X{\\r\\t(\\bord2)}Y{\\r}");
    expect_round_trip(&reset, &d);
    let other = read_orig("a{\\t(\\fs30)}B{\\t(\\bord2)}C{\\r}d{\\i1\\t(\\fs30)}A{\\r}z");
    assert_eq!(other.runs.len(), 3);
    let swapped = draft("XY", &[(0, 1, 3), (1, 2, 2)]);
    assert_eq!(
        compose(&other, &swapped),
        "{\\i1\\t(\\fs30)}X{\\r\\t(\\fs30)\\t(\\bord2)}Y{\\r}"
    );
    expect_round_trip(&other, &swapped);
}

// parity: TagTransfer.ARunAnEditKeepsFromReadingBackIsNoLongerPlaced
#[test]
fn a_run_an_edit_keeps_from_reading_back_is_no_longer_placed() {
    let tags = read_orig("a{\\fs30}b{\\b1}c{\\fs20}d{\\r}z");
    assert_eq!(tags.runs.len(), 3);
    let mut d = draft("A{\\r}B", &[(0, 1, 1), (4, 5, 2)]);
    assert!(!placement_holds(&tags, &d, &[2]));
    keep_held_placements(&tags, &mut d);
    assert_eq!(d.placements, vec![rp(0, 1, 1)]);
    expect_round_trip(&tags, &d);
}

fn extradata_fixture(name: &str) -> Vec<u8> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .to_path_buf();
    std::fs::read(root.join("tests/fixtures/aegisub-extradata").join(name))
        .unwrap_or_else(|e| panic!("read fixture {name}: {e}"))
}

// parity: TranslationOrder.HikarisSaveOfAnOrderIsTheGoldenFile
#[test]
fn translation_order_hikaris_save_of_an_order_is_the_golden_file() {
    let mut doc = hikari_subtitle::Document::new(
        hikari_ass::load_ass(
            b"[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n[Events]\n\
              Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\i1}b{\\i0} c {\\b1}d{\\b0} e\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        )
        .document,
    );
    let tags = read_orig("a {\\i1}b{\\i0} c {\\b1}d{\\b0} e");
    let translation = compose(&tags, &draft("{\\i1}x{\\i0} y", &[(5, 6, 2)]));
    let value = run_order_value(&tags, &translation, &[2]).expect("run order value");
    let first_id = doc.lines().next().expect("line").id;
    let mut updated = (**doc.line(first_id).expect("line")).clone();
    updated.translation = translation.into_bytes();
    updated.extra = hikari_ass::with_extradata(
        &updated.extra,
        hikari_editor_core::RUN_ORDER_KEY.as_bytes(),
        value.as_bytes(),
    );
    updated.edited = true;
    assert!(doc.replace_line(hikari_subtitle::SharedLine::new(updated)));
    let saved = hikari_ass::encode_ass(doc.parts(), hikari_ass::SaveOptions::default());
    assert_eq!(saved, extradata_fixture("tm-order-hikari.ass"));

    let reopened = hikari_subtitle::Document::new(hikari_ass::load_ass(&saved).document);
    let line = reopened.lines().next().expect("reopened line");
    let stored =
        hikari_ass::extradata_value(&line.extra, hikari_editor_core::RUN_ORDER_KEY.as_bytes())
            .map(|b| std::str::from_utf8(b).expect("utf-8"))
            .unwrap_or("");
    let tl = std::str::from_utf8(&line.translation).expect("utf-8");
    assert_eq!(saved_run_order(stored, tl), Some(vec![2]));
}

// parity: TranslationOrder.AegisubKeepsHikarisOrder
#[test]
fn translation_order_aegisub_keeps_hikaris_order() {
    let dumped =
        String::from_utf8(extradata_fixture("tm-order-hikari.lua-extra.txt")).expect("utf-8");
    assert!(dumped.contains("\t_hikari_tm_order=1;"), "{dumped}");
    let doc = hikari_subtitle::Document::new(
        hikari_ass::load_ass(&extradata_fixture("tm-order-hikari.aegisub.ass")).document,
    );
    assert_eq!(doc.lines().count(), 1);
    let line = doc.lines().next().expect("line");
    let stored =
        hikari_ass::extradata_value(&line.extra, hikari_editor_core::RUN_ORDER_KEY.as_bytes())
            .map(|b| std::str::from_utf8(b).expect("utf-8"))
            .unwrap_or("");
    let tl = std::str::from_utf8(&line.translation).expect("utf-8");
    assert_eq!(saved_run_order(stored, tl), Some(vec![2]));
}
