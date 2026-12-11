use hikari_editor_core::{
    MapRefusal, PROTECTED_MARKER, SpanKind, display_offset, grapheme_boundaries_utf16,
    mapped_replace, project, raw_offset, to_utf8, to_utf16,
};

fn edit(raw: &str, start: usize, end: usize, inserted: &str) -> Result<String, MapRefusal> {
    let projected = project(raw);
    let bounds = grapheme_boundaries_utf16(&projected.text);
    mapped_replace(raw, start, end, inserted, &bounds)
}

fn expect_edit(raw: &str, start: usize, end: usize, inserted: &str, expected: &str) {
    assert_eq!(edit(raw, start, end, inserted), Ok(expected.to_owned()));
}

fn expect_refused(raw: &str, start: usize, end: usize, inserted: &str, why: MapRefusal) {
    assert_eq!(edit(raw, start, end, inserted), Err(why));
}

// parity: Projection.ShowsTextAndEscapesAndHidesOverrides
#[test]
fn shows_text_and_escapes_and_hides_overrides() {
    let p = project("{\\i1}A\\NB\\nC\\hD{\\i0}");
    assert_eq!(p.text, "A\nB C\u{00A0}D");
    assert_eq!(p.spans.first().unwrap().kind, SpanKind::HiddenOverride);
    assert_eq!(
        project("{\\p1}m 0 0 l 1 1{\\p0}x").text,
        format!("{PROTECTED_MARKER}x")
    );
    assert_eq!(project("{\\pos(1,2)}x").text, "x");
    assert_eq!(project("{\\t(\\p1)}x").text, "x");
}

// parity: Projection.BoundaryAndCrossingDefaults
#[test]
fn boundary_and_crossing_defaults() {
    expect_edit("A{\\i1}B{\\i0}C", 1, 1, "X", "A{\\i1}XB{\\i0}C");
    expect_edit("A{\\i1}B{\\i0}C", 0, 3, "X", "X{\\i1}{\\i0}");
    expect_edit("A{\\b1}B{\\b0}C", 0, 2, "", "{\\b1}{\\b0}C");
    expect_edit("{\\an8\\bord2}AB", 0, 0, "X", "{\\an8\\bord2}XAB");
    expect_edit("{\\i1}{\\i0}", 0, 0, "X", "{\\i1}{\\i0}X");
}

// parity: Projection.EscapesAndPastedText
#[test]
fn escapes_and_pasted_text() {
    expect_edit("A\\NB\\nC\\hD", 1, 2, "-", "A-B\\nC\\hD");
    expect_edit("A\\NB\\nC\\hD", 0, 1, "X", "X\\NB\\nC\\hD");
    expect_edit("{\\i1}AB{\\i0}", 1, 1, "X\nY", "{\\i1}AX\\NYB{\\i0}");
    expect_edit("{\\i1}AB{\\i0}", 1, 1, "X\r\nY", "{\\i1}AX\\NYB{\\i0}");
    expect_edit("AB", 1, 1, "\u{00A0}", "A\\hB");
    expect_refused("{\\i1}AB{\\i0}", 0, 2, "{\\b1}X", MapRefusal::AssSyntax);
    expect_refused("AB", 0, 1, "a\\b", MapRefusal::AssSyntax);
}

// parity: Projection.CharactersAreNeverSplit
#[test]
fn characters_are_never_split() {
    expect_edit(
        "{\\b1}A\u{1F600}B{\\b0}",
        1,
        3,
        "\u{1F3AC}",
        "{\\b1}A\u{1F3AC}B{\\b0}",
    );
    expect_refused("A\u{1F600}B", 2, 3, "X", MapRefusal::SplitsCharacter);
    expect_refused("Ae\u{0301}B", 1, 2, "X", MapRefusal::SplitsCharacter);
    expect_edit("Ae\u{0301}B", 1, 3, "\u{00E9}", "A\u{00E9}B");
    let zwj = "A\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}B";
    expect_edit(zwj, 1, 8, "X", "AXB");
    expect_refused(zwj, 3, 3, "X", MapRefusal::SplitsCharacter);
}

// parity: Projection.KaraokeAndRtlSourceStays
#[test]
fn karaoke_and_rtl_source_stays() {
    expect_edit(
        "{\\k20}Ka{\\kf30}ra{\\ko15}oke",
        0,
        4,
        "New",
        "{\\k20}New{\\kf30}{\\ko15}oke",
    );
    expect_edit(
        "{\\an7}مرحبا {\\i1}שלום{\\i0}",
        0,
        5,
        "أهلا",
        "{\\an7}أهلا {\\i1}שלום{\\i0}",
    );
}

// parity: Projection.DrawingAndMalformedSpansAreProtected
#[test]
fn drawing_and_malformed_spans_are_protected() {
    let drawing = "{\\p1}m 0 0 l 20 30{\\p0}Text";
    expect_edit(drawing, 1, 5, "字幕", "{\\p1}m 0 0 l 20 30{\\p0}字幕");
    expect_refused(drawing, 0, 1, "X", MapRefusal::Protected);
    expect_refused(drawing, 0, 0, "X", MapRefusal::Reinterpreted);
    expect_edit("Text {\\i1", 0, 4, "Word", "Word {\\i1");
    expect_refused("Text {\\i1", 5, 6, "X", MapRefusal::Protected);
    expect_edit("A{\\i1{bad}B", 0, 1, "X", "X{\\i1{bad}B");
    expect_refused("A}B", 1, 2, "X", MapRefusal::Protected);
}

// parity: Projection.Utf8RoundTrip
#[test]
fn utf8_round_trip() {
    let s = "A\u{00E9}字\u{1F600}";
    let u16s = to_utf16(s);
    assert_eq!(to_utf8(&u16s), s);
    assert_eq!(u16s.len(), 5);
}

// parity: Projection.OffsetMapping
#[test]
fn offset_mapping() {
    let p = project("A{\\i1}BC{\\i0}D");
    assert_eq!(raw_offset(&p, 1, true), 6);
    assert_eq!(raw_offset(&p, 1, false), 1);
    assert_eq!(raw_offset(&p, 2, true), 7);
    assert_eq!(raw_offset(&p, 3, false), 8);
    assert_eq!(raw_offset(&p, 4, true), 14);
    assert_eq!(display_offset(&p, 7), 2);
    assert_eq!(display_offset(&p, 3), 1);
    assert_eq!(display_offset(&p, 14), 4);
}
