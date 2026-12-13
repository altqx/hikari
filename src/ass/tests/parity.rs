use hikari_ass::{
    KARA_FROM_KEY, Loaded, SaveOptions, ass_time_text, encode_ass, encode_subtitle, extradata_line,
    extradata_prefix, extradata_prefix_text, extradata_value, load_ass, load_srt, load_subtitle,
    parse_extradata_line, with_extradata, with_generator_comment, without_extradata,
};
use hikari_subtitle::{
    Arranged, AttachedFontsKey, AttachmentKind, DiagnosticKind, Document, DocumentTime, Extradata,
    GroupMarker, Line, LineFields, LineId, LineVisibility, Record, SectionKind, SharedLine,
    SourceSpan, SubtitleFormat, TextEncoding, attached_fonts, attached_fonts_key, attachment_bytes,
    attachment_name, attachments, decode_ass_attachment, embedding_restricted,
    encode_ass_attachment,
};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn read_repo_file(rel: &str) -> Vec<u8> {
    std::fs::read(repo_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn approved_fixture(name: &str) -> Vec<u8> {
    read_repo_file(&format!("docs/fixtures/approved-departures/inputs/{name}"))
}

fn extradata_fixture(name: &str) -> Vec<u8> {
    read_repo_file(&format!("tests/fixtures/aegisub-extradata/{name}"))
}

fn hikari_fixture(name: &str) -> Vec<u8> {
    read_repo_file(&format!("tests/fixtures/hikari-section/{name}"))
}

fn attachment_fixture(name: &str) -> Vec<u8> {
    read_repo_file(&format!("tests/fixtures/attachments/{name}"))
}

fn span_of(record: &Record<SharedLine>) -> SourceSpan {
    match record {
        Record::Line(l) => l.span(),
        Record::Style(r) => r.span,
        Record::Property(r) => r.span,
        Record::Format(r) => r.span,
        Record::Opaque(r) => r.span,
    }
}

fn reassemble(loaded: &Loaded) -> Vec<u8> {
    let b = &loaded.document.source;
    let mut out = Vec::new();
    if loaded.document.encoding == TextEncoding::Utf8WithBom {
        out.extend_from_slice(&b[..3]);
    }
    let mut take = |s: SourceSpan| {
        out.extend_from_slice(&b[s.offset..s.full_end()]);
    };
    for section in loaded.document.sections.iter() {
        if let Some(h) = section.header_span {
            take(h);
        }
        for r in section.records.iter() {
            take(span_of(r));
        }
    }
    out
}

fn has_diagnostic(loaded: &Loaded, kind: DiagnosticKind) -> bool {
    loaded.diagnostics.iter().any(|d| d.kind == kind)
}

fn doc_from(bytes: &[u8]) -> Document<SharedLine> {
    Document::new(load_ass(bytes).document)
}

fn save_str(doc: &Document<SharedLine>) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).expect("utf-8 save")
}

fn save_opts_str(doc: &Document<SharedLine>, options: SaveOptions) -> String {
    String::from_utf8(encode_ass(doc.parts(), options)).expect("utf-8 save")
}

fn edit_line(doc: &mut Document<SharedLine>, id: LineId, f: impl FnOnce(&mut Line)) -> bool {
    let Some(existing) = doc.line(id) else {
        return false;
    };
    let mut line = (**existing).clone();
    f(&mut line);
    line.edited = true;
    doc.replace_line(SharedLine::new(line))
}

fn set_line_text(doc: &mut Document<SharedLine>, id: LineId, text: &[u8]) -> bool {
    edit_line(doc, id, |l| l.text = text.to_vec())
}

fn set_line_unconfirmed(doc: &mut Document<SharedLine>, id: LineId, unconfirmed: bool) -> bool {
    edit_line(doc, id, |l| l.unconfirmed = unconfirmed)
}

fn line_with(doc: &Document<SharedLine>, needle: &[u8]) -> LineId {
    doc.lines()
        .find(|l| l.text.windows(needle.len()).any(|w| w == needle))
        .expect("matching line")
        .id
}

fn data_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| l.starts_with("Data:"))
        .map(str::to_owned)
        .collect()
}

fn script_view(doc: &Document<SharedLine>) -> String {
    let mut out = String::new();
    for line in doc.lines() {
        out.push_str(std::str::from_utf8(&line.text).expect("utf-8"));
        let mut by_key: BTreeMap<&[u8], &[u8]> = BTreeMap::new();
        for e in &line.extra {
            by_key.insert(e.key.as_slice(), e.value.as_slice());
        }
        for (k, v) in by_key {
            out.push('\t');
            out.push_str(std::str::from_utf8(k).expect("utf-8"));
            out.push('=');
            out.push_str(std::str::from_utf8(v).expect("utf-8"));
        }
        out.push('\n');
    }
    out
}

fn pattern_bytes(size: usize, seed: usize) -> Vec<u8> {
    (0..size)
        .map(|i| ((seed + 37 * i + i * i) & 0xff) as u8)
        .collect()
}

fn attachment_block(first: &str, data: &[u8], nl: &str) -> String {
    let mut out = format!("{first}{nl}");
    for line in encode_ass_attachment(data) {
        out.push_str(std::str::from_utf8(&line).expect("ascii"));
        out.push_str(nl);
    }
    out
}

// parity: AssLoad.EveryFixtureByteIsCoveredExactlyOnce
#[test]
fn ass_load_every_fixture_byte_is_covered_exactly_once() {
    for name in [
        "unknown-sections.ass",
        "conversion-source.ass",
        "PROTOTYPE_A.ass",
        "PROTOTYPE_B.ass",
        "tlmode-pairs.ass",
    ] {
        let input = approved_fixture(name);
        let result = load_ass(&input);
        assert_eq!(result.document.source.as_ref(), input.as_slice(), "{name}");
        assert_eq!(reassemble(&result), input, "{name}");
    }
}

// parity: AssLoad.UnknownAndRepeatedSectionsStayInPlace
#[test]
fn ass_load_unknown_and_repeated_sections_stay_in_place() {
    let result = load_ass(&approved_fixture("unknown-sections.ass"));
    let sections = &result.document.sections;
    let kinds: Vec<SectionKind> = sections.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        vec![
            SectionKind::ScriptInfo,
            SectionKind::Styles,
            SectionKind::Events,
            SectionKind::Unknown,
            SectionKind::Fonts,
            SectionKind::Unknown,
            SectionKind::Events,
        ]
    );
    assert_eq!(sections[3].header, b"[Hikari Synthetic Opaque]");
    assert!(
        sections[3]
            .records
            .iter()
            .all(|r| matches!(r, Record::Opaque(_)))
    );
    assert!(
        sections[5]
            .records
            .iter()
            .all(|r| matches!(r, Record::Opaque(_)))
    );
    let props = sections[0]
        .records
        .iter()
        .filter(|r| matches!(r, Record::Property(_)))
        .count();
    assert_eq!(props, 5);
    assert!(has_diagnostic(&result, DiagnosticKind::UnknownSection));
    assert!(has_diagnostic(&result, DiagnosticKind::RepeatedSection));
    assert_eq!(result.document.encoding, TextEncoding::Utf8WithBom);
}

// parity: AssLoad.LinesFromRepeatedEventsSectionsKeepOrderAndIds
#[test]
fn ass_load_lines_from_repeated_events_sections_keep_order_and_ids() {
    let result = load_ass(&approved_fixture("unknown-sections.ass"));
    let lines: Vec<_> = result.document.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"Gate");
    assert_eq!(lines[1].text, "港 — ميناء".as_bytes());
    assert!(lines[0].id < lines[1].id);
    assert_eq!(
        lines[0].start.value,
        DocumentTime::from_microseconds(1_000_000)
    );
    assert_eq!(
        lines[1].end.value,
        DocumentTime::from_microseconds(4_000_000)
    );
    assert_eq!(lines[0].style, b"Default");
    assert!(!lines[0].comment);
}

// parity: AssLoad.EventFieldsArePositionalLikeTheLegacyLoader
#[test]
fn ass_load_event_fields_are_positional_like_the_legacy_loader() {
    let result = load_ass(
        b"[Events]\n\
          Comment: 3,0:00:05.50,0:00:06.00,Sign, Narrator ,10,20,30, fx ,  a, b,c  \n\
          Dialogue: Marked=0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,\n",
    );
    let lines: Vec<_> = result.document.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].comment);
    assert_eq!(lines[0].layer.value, 3);
    assert_eq!(
        lines[0].start.value,
        DocumentTime::from_microseconds(5_500_000)
    );
    assert_eq!(lines[0].style, b"Sign");
    assert_eq!(lines[0].actor, b"Narrator");
    assert_eq!(lines[0].margin_left.value, 10);
    assert_eq!(lines[0].margin_vertical.value, 30);
    assert_eq!(lines[0].effect, b"fx");
    assert_eq!(lines[0].text, b"a, b,c");
    assert_eq!(lines[1].layer.lexeme, b"0");
    assert_eq!(lines[2].text, b"");
    assert!(result.diagnostics.is_empty());
}

// parity: AssLoad.UnreadableEventsBecomePlainTextLines
#[test]
fn ass_load_unreadable_events_become_plain_text_lines() {
    let result = load_ass(
        b"[Events]\n\
          Dialog: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,t\n\
          Commentary: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,c\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0  \r\n",
    );
    let lines: Vec<_> = result.document.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].unparsed);
    assert!(!lines[0].comment);
    assert_eq!(
        lines[0].text,
        b"Dialog: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,t"
    );
    assert_eq!(lines[0].style, b"Default");
    assert_eq!(lines[0].start.value, DocumentTime::from_microseconds(0));
    assert!(!lines[1].unparsed);
    assert!(lines[1].comment);
    assert!(lines[2].unparsed);
    assert_eq!(
        lines[2].text,
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0"
    );
    assert!(has_diagnostic(&result, DiagnosticKind::MalformedEvent));
}

// parity: AssLoad.ActorMarkersFollowLegacyPrecedence
#[test]
fn ass_load_actor_markers_follow_legacy_precedence() {
    let result = load_ass(
        b"[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[bookmark]Ann,0,0,0,,a\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[hidden][bookmark]Bob,0,0,0,,b\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[bookmark]A[bookmark]B,0,0,0,,c\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_closed]G,0,0,0,,d\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[visible] Cat ,0,0,0,,e\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,X[hidden],0,0,0,,f\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D, [hidden],0,0,0,,g\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_description],0,0,0,,h\n",
    );
    let l: Vec<_> = result.document.lines().collect();
    assert_eq!(l.len(), 8);
    assert!(l[0].bookmark);
    assert_eq!(l[0].actor, b"Ann");
    assert!(l[1].bookmark);
    assert_eq!(l[1].visibility, LineVisibility::Visible);
    assert_eq!(l[1].actor, b"[hidden]Bob");
    assert_eq!(l[2].actor, b"AB");
    assert_eq!(l[3].group, GroupMarker::Closed);
    assert_eq!(l[3].visibility, LineVisibility::Hidden);
    assert_eq!(l[4].visibility, LineVisibility::VisibleBlock);
    assert_eq!(l[4].actor, b"Cat");
    assert_eq!(l[5].actor, b"X[hidden]");
    assert_eq!(l[6].actor, b"[hidden]");
    assert_eq!(l[7].group, GroupMarker::Description);
    assert_eq!(l[7].actor, b"");
}

// parity: AssLoad.StackedTreeMarkersReadAsNestedGroups
#[test]
fn ass_load_stacked_tree_markers_read_as_nested_groups() {
    let result = load_ass(
        b"[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened][tree_description]Car,0,0,0,,a\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened][tree_closed][bookmark]Ann,0,0,0,,b\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened]Bob[tree_closed],0,0,0,,c\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened][tree_opened] [hidden],0,0,0,,d\n",
    );
    let l: Vec<_> = result.document.lines().collect();
    assert_eq!(l.len(), 4);
    assert_eq!(l[0].group, GroupMarker::Description);
    assert_eq!(l[0].outer_groups, vec![GroupMarker::Opened]);
    assert_eq!(l[0].visibility, LineVisibility::Visible);
    assert_eq!(l[0].actor, b"Car");
    assert_eq!(l[1].group, GroupMarker::Closed);
    assert_eq!(l[1].outer_groups, vec![GroupMarker::Opened]);
    assert_eq!(l[1].visibility, LineVisibility::Hidden);
    assert!(l[1].bookmark);
    assert_eq!(l[1].actor, b"Ann");
    assert_eq!(l[2].group, GroupMarker::Closed);
    assert!(l[2].outer_groups.is_empty());
    assert_eq!(l[2].actor, b"[tree_opened]Bob");
    assert_eq!(l[3].group, GroupMarker::Opened);
    assert_eq!(l[3].outer_groups, vec![GroupMarker::Opened]);
    assert_eq!(l[3].visibility, LineVisibility::Visible);
    assert_eq!(l[3].actor, b"[hidden]");
}

// parity: AssLoad.InvalidUtf8LinesStayAsBytes
#[test]
fn ass_load_invalid_utf8_lines_stay_as_bytes() {
    let input = b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,ok\n\
                  Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,bad \xc3\x28 byte\n";
    let result = load_ass(input);
    assert_eq!(result.document.lines().count(), 1);
    assert!(has_diagnostic(&result, DiagnosticKind::InvalidUtf8));
    assert_eq!(reassemble(&result), input);
}

// parity: AssLoad.Utf16IsKeptWholeAsUnsupported
#[test]
fn ass_load_utf16_is_kept_whole_as_unsupported() {
    let input = b"\xff\xfe[\0S\0";
    let result = load_ass(input);
    assert!(has_diagnostic(&result, DiagnosticKind::UnsupportedEncoding));
    assert_eq!(reassemble(&result), input);
}

// parity: AssLoad.NewlineStylesAndMissingFinalNewline
#[test]
fn ass_load_newline_styles_and_missing_final_newline() {
    let input = b"[Script Info]\r\nTitle: a\nScriptType: v4.00+";
    let result = load_ass(input);
    let section = &result.document.sections[0];
    assert_eq!(section.records.len(), 2);
    assert_eq!(section.header_span.unwrap().terminator_length, 2);
    assert_eq!(
        span_of(section.records.get(0).unwrap()).terminator_length,
        1
    );
    assert_eq!(
        span_of(section.records.get(1).unwrap()).terminator_length,
        0
    );
    assert_eq!(reassemble(&result), input);
}

// parity: AssLoad.StylesKeepPositionalFieldsAndDuplicates
#[test]
fn ass_load_styles_keep_positional_fields_and_duplicates() {
    let result = load_ass(b"[V4+ Styles]\nStyle: Default,Arial,24\nStyle: Default,Times,30\n");
    let records = &result.document.sections[0].records;
    assert_eq!(records.len(), 2);
    let Record::Style(first) = records.get(0).unwrap() else {
        panic!("expected style");
    };
    let Record::Style(second) = records.get(1).unwrap() else {
        panic!("expected style");
    };
    assert_eq!(first.name, b"Default");
    assert_eq!(second.fields[1], b"Times");
}

// parity: ArrangeLines.RefusesALineListedTwiceOrLeftOutAndChangesNothing
#[test]
fn arrange_lines_refuses_duplicate_or_missing_and_changes_nothing() {
    let mut doc = doc_from(
        b"[Events]\n\
          Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n",
    );
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    let (a, b) = (ids[0], ids[1]);
    assert!(!doc.arrange_lines(vec![Arranged::Keep(b)]));
    assert!(!doc.arrange_lines(vec![
        Arranged::Keep(b),
        Arranged::Keep(a),
        Arranged::Keep(a)
    ]));
    assert!(!doc.arrange_lines(vec![
        Arranged::Keep(b),
        Arranged::Keep(LineId(99)),
        Arranged::Keep(a)
    ]));
    assert_eq!(doc.lines().map(|l| l.id).collect::<Vec<_>>(), vec![a, b]);
    assert!(doc.arrange_lines(vec![
        Arranged::Keep(b),
        Arranged::New(SharedLine::new(Line::default())),
        Arranged::Keep(a),
    ]));
    let after: Vec<_> = doc.lines().collect();
    assert_eq!(after.len(), 3);
    assert_eq!(after[0].id, b);
    assert!(after[1].inserted);
    assert_eq!(after[2].id, a);
}

// parity: EditLines.MarksOnlyTheLinesItChanged
#[test]
fn edit_lines_marks_only_the_lines_it_changed() {
    let mut doc = doc_from(
        b"[Events]\n\
          Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b\n",
    );
    let version_of_a = doc.lines().next().unwrap().change_version;
    let changed = doc.update_lines(|line| {
        if line.text != b"b" {
            return None;
        }
        let mut next = (**line).clone();
        next.text = b"B".to_vec();
        next.edited = true;
        Some(SharedLine::new(next))
    });
    assert_eq!(changed, 1);
    let lines: Vec<_> = doc.lines().collect();
    assert!(!lines[0].edited);
    assert_eq!(lines[0].change_version, version_of_a);
    assert!(lines[1].edited);
    assert_eq!(lines[1].text, b"B");
}

// parity: AssSave.UnchangedDocumentsEncodeToTheirExactInput
#[test]
fn ass_save_unchanged_documents_encode_to_their_exact_input() {
    for name in [
        "unknown-sections.ass",
        "conversion-source.ass",
        "PROTOTYPE_A.ass",
        "PROTOTYPE_B.ass",
        "tlmode-pairs.ass",
    ] {
        let input = approved_fixture(name);
        assert_eq!(
            encode_ass(&load_ass(&input).document, SaveOptions::default()),
            input,
            "{name}"
        );
    }
}

// parity: AssSave.C03EditingOneLineKeepsEverythingElse
#[test]
fn ass_save_c03_editing_one_line_keeps_everything_else() {
    let input = approved_fixture("unknown-sections.ass");
    let mut doc = doc_from(&input);
    let first = doc.lines().next().unwrap().id;
    assert!(set_line_text(&mut doc, first, b"Gate edited"));
    let out = save_str(&doc);
    let mut expected = String::from_utf8(input).expect("utf-8");
    let before = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Gate\r\n";
    let at = expected.find(before).expect("first line");
    expected.replace_range(
        at..at + before.len(),
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Gate edited\r\n",
    );
    assert_eq!(out, expected);
    assert!(out.contains("[Hikari Synthetic Opaque]\r\n; Preserve order and exact whitespace"));
    assert!(out.contains("[Hikari Synthetic Opaque]\r\nToken: repeated-section\r\n[Events]"));
    assert!(out.contains("Token:  first:second  \r\n"));
}

// parity: AssSave.C03LegacyObservationDroppedWhatWeKeep
#[test]
fn ass_save_c03_legacy_observation_dropped_what_we_keep() {
    let legacy = String::from_utf8(read_repo_file(
        "tests/fixtures/legacy-observations/run-36591631319/outputs/C03-preservation/saved-unknown-sections.ass",
    ))
    .expect("utf-8");
    assert!(!legacy.contains("[Hikari Synthetic Opaque]"));
    let ours = save_str(&doc_from(&approved_fixture("unknown-sections.ass")));
    assert!(ours.contains("[Hikari Synthetic Opaque]"));
    assert_ne!(legacy, ours);
}

// parity: AssSave.EditedLinesUseTheLegacySerialization
#[test]
fn ass_save_edited_lines_use_the_legacy_serialization() {
    let mut doc = doc_from(
        b"[Events]\n\
          Dialogue: Marked=0,0:00:01.009,0:00:02.00,Sign, Narrator ,0010,20,30,fx,old\n\
          Comment: 2,1:02:03.45,10:00:00.00,Default,,0,0,0,,keep\n",
    );
    let first = doc.lines().next().unwrap().id;
    assert!(set_line_text(&mut doc, first, b"new"));
    assert_eq!(
        save_str(&doc),
        "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Sign,Narrator,10,20,30,fx,new\n\
         Comment: 2,1:02:03.45,10:00:00.00,Default,,0,0,0,,keep\n"
    );
}

// parity: AssSave.EditedLinesKeepTimesPastTheFieldCap
#[test]
fn ass_save_edited_lines_keep_times_past_the_field_cap() {
    let mut doc =
        doc_from(b"[Events]\nDialogue: 0,123:00:00.00,124:30:00.50,Default,,0,0,0,,old\n");
    let first = doc.lines().next().unwrap().id;
    assert!(set_line_text(&mut doc, first, b"new"));
    assert_eq!(
        save_str(&doc),
        "[Events]\nDialogue: 0,123:00:00.00,124:30:00.50,Default,,0,0,0,,new\n"
    );
}

// parity: AssSave.LegacyTimeText
#[test]
fn ass_save_legacy_time_text() {
    assert_eq!(ass_time_text(0), "0:00:00.00");
    assert_eq!(ass_time_text(1009), "0:00:01.00");
    assert_eq!(ass_time_text(3_723_450), "1:02:03.45");
    assert_eq!(ass_time_text(36_000_000), "10:00:00.00");
}

// parity: AssSave.UnknownLineIdChangesNothing
#[test]
fn ass_save_unknown_line_id_changes_nothing() {
    let input = approved_fixture("unknown-sections.ass");
    let mut doc = doc_from(&input);
    assert!(!set_line_text(&mut doc, LineId(999), b"x"));
    assert_eq!(encode_ass(doc.parts(), SaveOptions::default()), input);
}

// parity: AssSave.EditedLinesRewriteMarkersInLegacyOrder
#[test]
fn ass_save_edited_lines_rewrite_markers_in_legacy_order() {
    let mut doc = doc_from(
        b"[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[hidden][bookmark]Bob,0,0,0,,a\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_closed]G,0,0,0,,b\n\
          Dial: x\n",
    );
    let pairs: Vec<(LineId, Vec<u8>)> = doc.lines().map(|l| (l.id, l.text.clone())).collect();
    for (id, text) in pairs {
        assert!(set_line_text(&mut doc, id, &text));
    }
    assert_eq!(
        save_str(&doc),
        "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,D,[bookmark][hidden]Bob,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_closed]G,0,0,0,,b\n\
         Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,Dial: x\n"
    );
}

// parity: AssSave.EditedNestedGroupLinesWriteStackedMarkers
#[test]
fn ass_save_edited_nested_group_lines_write_stacked_markers() {
    let input = "[Events]\n\
                 Comment: 0,0:00:00.00,0:00:00.00,D,[tree_description],0,0,0,,S\n\
                 Comment: 0,0:00:00.00,0:00:00.00,D,[tree_opened][tree_description],0,0,0,,C\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened][tree_closed][bookmark]Ann,0,0,0,,c\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,D,[tree_opened],0,0,0,,s\n";
    let mut doc = doc_from(input.as_bytes());
    assert_eq!(save_str(&doc), input);
    let pairs: Vec<(LineId, Vec<u8>)> = doc.lines().map(|l| (l.id, l.text.clone())).collect();
    for (id, text) in pairs {
        assert!(set_line_text(&mut doc, id, &text));
    }
    assert_eq!(save_str(&doc), input);
}

// parity: AssLoad.TLModePairsReadAsOneLine
#[test]
fn ass_load_tlmode_pairs_read_as_one_line() {
    let input = approved_fixture("tlmode-pairs.ass");
    let doc = doc_from(&input);
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"Gate");
    assert_eq!(lines[0].translation, b"");
    assert_eq!(lines[0].style, b"Default");
    assert!(!lines[0].comment);
    assert!(lines[0].original_span.is_some());
    assert_eq!(lines[1].text, b"Harbor");
    assert_eq!(lines[1].translation, "港".as_bytes());
    assert_eq!(encode_ass(doc.parts(), SaveOptions::default()), input);
}

// parity: AssSave.EditedTLModePairsMatchTheLegacySave
#[test]
fn ass_save_edited_tlmode_pairs_match_the_legacy_save() {
    let mut doc = doc_from(&approved_fixture("tlmode-pairs.ass"));
    let pairs: Vec<(LineId, Vec<u8>)> = doc.lines().map(|l| (l.id, l.text.clone())).collect();
    for (id, text) in pairs {
        assert!(set_line_text(&mut doc, id, &text));
    }
    let ours = save_str(&doc);
    let legacy = String::from_utf8(read_repo_file(
        "tests/fixtures/legacy-observations/run-36591631319/outputs/supplement-TLMode/saved-tlmode-pairs.ass",
    ))
    .expect("utf-8")
    .replace('\r', "");
    fn events(s: &str) -> &str {
        &s[s.find("\nDialogue: ").expect("events") + 1..]
    }
    assert_eq!(events(&ours), events(&legacy));
}

// parity: AssSave.EditedUnconfirmedPairWritesTheOriginalWithFormFeedD
#[test]
fn ass_save_edited_unconfirmed_pair_writes_original_with_form_feed_d() {
    let mut doc = doc_from(
        b"[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
          Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,orig\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,fx,\n",
    );
    let id = doc.lines().next().unwrap().id;
    assert!(!doc.line(id).unwrap().unconfirmed);
    assert!(set_line_unconfirmed(&mut doc, id, true));
    assert_eq!(
        save_str(&doc),
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,orig\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,fx,\n"
    );
    let hidden = save_opts_str(
        &doc,
        SaveOptions {
            hide_original_on_video: true,
            renderer: false,
        },
    );
    assert!(hidden.contains("Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,orig\n"));
}

// parity: AssSave.HideOriginalOnVideoCommentsUnchangedOriginals
#[test]
fn ass_save_hide_original_on_video_comments_unchanged_originals() {
    let input = "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,one\r\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,T,,1,2,3,fx,uno\r\n\
                 Comment: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,two\n\
                 Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,,dos\n\
                 Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,\x0cD,three\n\
                 Dialogue: 0,0:00:05.00,0:00:06.00,T,,0,0,0,,\n\
                 Dialogue: 0,0:00:07.00,0:00:08.00,O,,0,0,0,,four\n\
                 Dialogue: 0,0:00:07.00,0:00:08.00,T,,0,0,0,,\n";
    let doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 4);
    assert_eq!(save_str(&doc), input);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                hide_original_on_video: true,
                renderer: false,
            }
        ),
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Comment: 0,0:00:01.00,0:00:02.00,O,,1,2,3,fx,one\r\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,T,,1,2,3,fx,uno\r\n\
         Comment: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,two\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,,dos\n\
         Comment: 0,0:00:05.00,0:00:06.00,O,,0,0,0,\\fD,three\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,T,,0,0,0,,\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,O,,0,0,0,,four\n\
         Dialogue: 0,0:00:07.00,0:00:08.00,T,,0,0,0,,\n"
    );
    let translated = doc_from(
        b"[Script Info]\nTLMode: Translated\n[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,uno\n",
    );
    assert_eq!(
        save_opts_str(
            &translated,
            SaveOptions {
                hide_original_on_video: true,
                renderer: false,
            }
        ),
        "[Script Info]\nTLMode: Translated\n[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,uno\n"
    );
}

// parity: AssSave.RendererScriptFollowsGetVisible
#[test]
fn ass_save_renderer_script_follows_get_visible() {
    let input = "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,one\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,fx,uno\n\
                 Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,\x0cD,two\n\
                 Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,fx,\n\
                 Dialogue: 0,0:00:05.00,0:00:06.00,T,,0,0,0,,plain\n";
    let mut doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 3);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,fx,one\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,fx,uno\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,fx,two\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,T,,0,0,0,,plain\n"
    );
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: true,
            }
        ),
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,fx,uno\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,fx,two\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,T,,0,0,0,,plain\n"
    );
    let first = doc.lines().next().unwrap().id;
    assert!(set_line_unconfirmed(&mut doc, first, true));
    assert!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        )
        .contains(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,one\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,fx,uno\n"
        )
    );
    let plain = "[Script Info]\n[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,x\n";
    assert_eq!(
        save_opts_str(
            &doc_from(plain.as_bytes()),
            SaveOptions {
                renderer: true,
                hide_original_on_video: true,
            }
        ),
        plain
    );
}

// parity: AssSave.RendererScriptPutsEveryLineUnderEvents
#[test]
fn ass_save_renderer_script_puts_every_line_under_events() {
    let input = "[Script Info]\r\nTitle: t\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,info\r\n\
                 \r\n[Events]\r\n\
                 Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
                 Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,events\r\n\
                 \r\n[Aegisub Project Garbage]\r\nComment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,after";
    let doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 3);
    assert_eq!(save_str(&doc), input);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        "[Script Info]\r\nTitle: t\r\n\
         \r\n[Events]\r\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,info\r\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,events\r\n\
         \r\n[Aegisub Project Garbage]\r\n\
         \r\n[Events]\r\nComment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,after\r\n"
    );
}

// parity: AssSave.RendererScriptPutsHeldLinesAfterTheEventsFormat
#[test]
fn ass_save_renderer_script_puts_held_lines_after_the_events_format() {
    let input = "[Script Info]\r\nTitle: t\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,info\r\n\
                 \r\n[Events]\r\n; made by hand\r\n\r\n\
                 Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
                 Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,events\r\n";
    let doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 2);
    assert_eq!(save_str(&doc), input);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        "[Script Info]\r\nTitle: t\r\n\
         \r\n[Events]\r\n; made by hand\r\n\r\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,info\r\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,events\r\n"
    );
    let unformatted = "[Script Info]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,info\n\
                       [Events]\n; made by hand\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,events\n";
    let doc2 = doc_from(unformatted.as_bytes());
    assert_eq!(
        save_opts_str(
            &doc2,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        "[Script Info]\n[Events]\n; made by hand\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,info\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,events\n"
    );
}

// parity: AssSave.RendererScriptKeepsTheOrderOfLinesBeforeTheEventsFormat
#[test]
fn ass_save_renderer_script_keeps_the_order_of_lines_before_the_events_format() {
    let input = "[Script Info]\nTitle: t\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n\
                 \n[Events]\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B\n\
                 Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                 Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,C\n";
    let doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 3);
    assert_eq!(save_str(&doc), input);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        "[Script Info]\nTitle: t\n\
         \n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,C\n"
    );
    let own = "[Script Info]\nTitle: t\n\n[Events]\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,B\n\
               Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    assert_eq!(
        save_opts_str(
            &doc_from(own.as_bytes()),
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        own
    );
}

// parity: AssLoad.TLModePairingEdges
#[test]
fn ass_load_tlmode_pairing_edges() {
    let loaded = load_ass(
        b"[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,one\n\
          \n\
          Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,uno\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,,unpaired\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,,last\n",
    );
    let lines: Vec<_> = loaded.document.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].translation, b"uno");
    assert_eq!(
        lines[0].span.length,
        "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,one\n\nDialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,uno"
            .len()
    );
    assert!(lines[1].original_span.is_none());
    assert_eq!(lines[2].text, b"last");
    assert_eq!(lines[2].style, b"Default");
    assert_eq!(lines[2].start.value, DocumentTime::from_microseconds(0));
    assert!(has_diagnostic(&loaded, DiagnosticKind::MalformedPair));
    assert_eq!(
        encode_ass(&loaded.document, SaveOptions::default()).len(),
        loaded.document.source.len()
    );
}

// parity: AssLoad.UnconfirmedRoundTripsC87
#[test]
fn ass_load_unconfirmed_round_trips_c87() {
    let mut doc = doc_from(
        b"[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,A\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,D,b\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,,B\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0, \x0cD ,c\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,T,,0,0,0,,C\n",
    );
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    assert_eq!(ids.len(), 3);
    assert!(!doc.line(ids[1]).unwrap().unconfirmed);
    assert!(!doc.line(ids[2]).unwrap().unconfirmed);
    assert!(set_line_unconfirmed(&mut doc, ids[0], true));
    let saved = encode_ass(doc.parts(), SaveOptions::default());
    let reloaded = load_ass(&saved).document;
    let lines: Vec<_> = reloaded.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].unconfirmed);
    assert_eq!(lines[0].translation, b"A");
}

#[test]
fn ass_unconfirmed_reads_backslash_f_d_and_legacy_form_feed_and_writes_backslash_f_d() {
    let real_file = "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,orig\n\
                     Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,trans\n\
                     Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0, \\fD ,padded\n\
                     Dialogue: 0,0:00:03.00,0:00:04.00,T,,0,0,0,,P\n";
    let mut doc = doc_from(real_file.as_bytes());
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].unconfirmed);
    assert!(!lines[1].unconfirmed);
    assert_eq!(save_str(&doc), real_file);

    let first = lines[0].id;
    assert!(edit_line(&mut doc, first, |l| l.translation = b"edited".to_vec()));
    let saved = save_str(&doc);
    assert!(saved.contains("Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,orig\n"));
    assert!(!saved.contains('\x0c'));
    let reloaded = load_ass(saved.as_bytes()).document;
    assert!(reloaded.lines().next().unwrap().unconfirmed);

    let legacy_file = "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
                       Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\x0cD,orig\n\
                       Dialogue: 0,0:00:01.00,0:00:02.00,T,,0,0,0,,trans\n";
    let mut legacy = doc_from(legacy_file.as_bytes());
    assert!(legacy.lines().next().unwrap().unconfirmed);
    let legacy_first = legacy.lines().next().unwrap().id;
    assert!(edit_line(&mut legacy, legacy_first, |l| l.translation =
        b"migrated".to_vec()));
    let migrated = save_str(&legacy);
    assert!(migrated.contains("Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,orig\n"));
    assert!(!migrated.contains('\x0c'));
    let migrated_reloaded = load_ass(migrated.as_bytes()).document;
    assert!(migrated_reloaded.lines().next().unwrap().unconfirmed);
}

// parity: AssLoad.CommentAfterAnOriginalIsNotItsTranslationC87
#[test]
fn ass_load_comment_after_an_original_is_not_its_translation_c87() {
    for nl in ["\n", "\r\n"] {
        let input = format!(
            "[Script Info]{nl}TLMode: Yes{nl}TLMode Style: O{nl}[Events]{nl}\
             Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,first{nl}; note{nl}\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,second{nl}{{block}}{nl}"
        );
        let mut doc = doc_from(input.as_bytes());
        let pairs: Vec<(LineId, Vec<u8>)> = doc.lines().map(|l| (l.id, l.text.clone())).collect();
        assert_eq!(pairs.len(), 2);
        let first = doc.line(pairs[0].0).unwrap();
        assert!(first.original_span.is_none());
        assert_eq!(first.style, b"O");
        assert_eq!(
            first.start.value,
            DocumentTime::from_microseconds(1_000_000)
        );
        assert_eq!(doc.line(pairs[1].0).unwrap().text, b"second");
        for (id, text) in pairs {
            assert!(set_line_text(&mut doc, id, &text));
        }
        let saved = save_str(&doc);
        assert_eq!(saved, input);
        assert_eq!(load_ass(saved.as_bytes()).document.lines().count(), 2);
    }
}

// parity: AssSave.InsertedLinesTakeTheNewlineStyleAroundThem
#[test]
fn ass_save_inserted_lines_take_the_newline_style_around_them() {
    for nl in ["\n", "\r\n"] {
        let input = format!("[Events]{nl}Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,a{nl}");
        let mut doc = doc_from(input.as_bytes());
        let first = doc.lines().next().unwrap();
        let first_id = first.id;
        let mut added = (**first).clone();
        added.text = b"b".to_vec();
        assert!(
            doc.insert_line_after(first_id, &SharedLine::new(added))
                .is_some()
        );
        assert_eq!(
            save_str(&doc),
            format!("{input}Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,b{nl}")
        );
        let lines: Vec<_> = doc.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].inserted);
    }
    let mut doc = doc_from(b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,a");
    let first = doc.lines().next().unwrap();
    let first_id = first.id;
    let mut added = (**first).clone();
    added.text = b"b".to_vec();
    assert!(
        doc.insert_line_after(first_id, &SharedLine::new(added))
            .is_some()
    );
    assert_eq!(
        save_str(&doc),
        "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,b"
    );
}

// parity: AssSave.ScriptInfoAndStyleEdits
#[test]
fn ass_save_script_info_and_style_edits() {
    let input = "[Script Info]\r\nTitle: t\r\nPlayResX: 640\r\n\r\n[V4+ Styles]\r\n\
                 Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n\
                 \r\n[Events]\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x";
    let mut doc = doc_from(input.as_bytes());
    assert!(doc.set_script_info(b"Title", b"new".to_vec()));
    assert!(doc.set_script_info(b"TLMode", b"Yes".to_vec()));
    assert!(doc.remove_script_info(b"PlayResX"));
    assert!(!doc.remove_script_info(b"Missing"));
    assert!(doc.append_style(vec![b"TL".to_vec(), b"Arial".to_vec(), b"20".to_vec()]));
    assert_eq!(doc.script_info(b"Title"), Some(b"new".as_slice()));
    assert_eq!(
        save_str(&doc),
        "[Script Info]\r\nTitle: new\r\nTLMode: Yes\r\n\r\n[V4+ Styles]\r\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n\
         Style: TL,Arial,20\r\n\
         \r\n[Events]\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x"
    );
    assert!(doc.remove_style(b"Default"));
    assert!(!save_str(&doc).contains("Style: Default"));
}

// parity: AssSave.ScriptInfoAddedToADocumentWithoutTheSection
#[test]
fn ass_save_script_info_added_to_a_document_without_the_section() {
    for nl in ["\n", "\r\n"] {
        let input = format!(
            "[V4+ Styles]{nl}Style: Default,Arial,20{nl}{nl}[Events]{nl}\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x{nl}"
        );
        let mut doc = doc_from(input.as_bytes());
        assert!(doc.script_info(b"TLMode").is_none());
        assert!(doc.set_script_info(b"TLMode", b"Yes".to_vec()));
        assert!(doc.set_script_info(b"TLMode Style", b"TLmode".to_vec()));
        assert!(doc.set_script_info(b"TLMode", b"Yes".to_vec()));
        assert_eq!(doc.script_info(b"TLMode Style"), Some(b"TLmode".as_slice()));
        assert_eq!(doc.parts().sections[0].kind, SectionKind::ScriptInfo);
        assert_eq!(
            save_str(&doc),
            format!("[Script Info]{nl}TLMode: Yes{nl}TLMode Style: TLmode{nl}{nl}{input}")
        );
        assert!(doc.remove_script_info(b"TLMode"));
        assert!(doc.remove_script_info(b"TLMode Style"));
        assert_eq!(save_str(&doc), format!("[Script Info]{nl}{nl}{input}"));
    }
    let bom = "\u{feff}[Events]\r\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x";
    let mut doc = doc_from(bom.as_bytes());
    assert!(doc.set_script_info(b"TLMode", b"Yes".to_vec()));
    assert_eq!(
        save_str(&doc),
        format!("\u{feff}[Script Info]\r\nTLMode: Yes\r\n\r\n{}", &bom[3..])
    );
}

fn generated_comment(input: &str) -> String {
    String::from_utf8(with_generator_comment(
        input.as_bytes().to_vec(),
        b"Script generated by HikariSub v0.1.0-beta.6",
        b"https://hikarisub.org/",
    ))
    .expect("utf-8")
}

// parity: GeneratorComment.ANewFileGainsThePairUnderTheHeader
#[test]
fn generator_comment_new_file_gains_the_pair_under_the_header() {
    let rest = "Title: t\r\nScriptType: v4.00+\r\n\r\n[Events]\r\n; Script generated by an event comment\r\n";
    assert_eq!(
        generated_comment(&format!("[Script Info]\r\n{rest}")),
        format!(
            "[Script Info]\r\n; Script generated by HikariSub v0.1.0-beta.6\r\n; https://hikarisub.org/\r\n{rest}"
        )
    );
}

// parity: GeneratorComment.AegisubsPairIsReplacedAndTheBomKept
#[test]
fn generator_comment_aegisubs_pair_is_replaced_and_the_bom_kept() {
    assert_eq!(
        generated_comment(
            "\u{feff}[Script Info]\n; Script generated by Aegisub 3.2.2\n; http://www.aegisub.org/\nTitle: t\n"
        ),
        "\u{feff}[Script Info]\n; Script generated by HikariSub v0.1.0-beta.6\n; https://hikarisub.org/\nTitle: t\n"
    );
}

// parity: GeneratorComment.AnOlderHikariSubPairIsReplacedOnce
#[test]
fn generator_comment_older_hikarisub_pair_is_replaced_once() {
    let once = generated_comment(
        "[Script Info]\n; Script generated by HikariSub v0.1.0-beta.4\n; https://hikarisub.org/\nTitle: t\n",
    );
    assert_eq!(
        once,
        "[Script Info]\n; Script generated by HikariSub v0.1.0-beta.6\n; https://hikarisub.org/\nTitle: t\n"
    );
    assert_eq!(generated_comment(&once), once);
}

// parity: GeneratorComment.LegacysLoneLineGoesAndOtherCommentsStay
#[test]
fn generator_comment_legacys_lone_line_goes_and_other_comments_stay() {
    assert_eq!(
        generated_comment(
            "[Script Info]\r\n;Script generated by HikariSub 0.0.2\r\n; Timed by me\r\n; http://example.org/\r\nTitle: t\r\n"
        ),
        "[Script Info]\r\n; Script generated by HikariSub v0.1.0-beta.6\r\n; https://hikarisub.org/\r\n; Timed by me\r\n; http://example.org/\r\nTitle: t\r\n"
    );
}

// parity: GeneratorComment.AFirstCommentThatIsNotAGeneratorStays
#[test]
fn generator_comment_first_comment_that_is_not_a_generator_stays() {
    assert_eq!(
        generated_comment(
            "[Script Info]\n; Translated for the festival\nTitle: t\n; Script generated by Aegisub 3.2.2\n; http://www.aegisub.org/\n"
        ),
        "[Script Info]\n; Script generated by HikariSub v0.1.0-beta.6\n; https://hikarisub.org/\n; Translated for the festival\nTitle: t\n"
    );
}

// parity: GeneratorComment.BytesWithoutScriptInfoAreUnchanged
#[test]
fn generator_comment_bytes_without_script_info_are_unchanged() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\n; Script generated by nobody\n";
    assert_eq!(generated_comment(srt), srt);
}

// parity: AssAttachments.TheRendererScriptLeavesTheFontsOutAndKeepsTheGraphics
#[test]
fn ass_attachments_renderer_script_leaves_fonts_out_and_keeps_graphics() {
    let bytes = attachment_fixture("attached.ass");
    let doc = doc_from(&bytes);
    let saved = save_str(&doc);
    let renderer = save_opts_str(
        &doc,
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    );
    assert_eq!(saved.as_bytes(), bytes.as_slice());
    assert!(!renderer.contains("[Fonts]"));
    assert!(!renderer.contains("fontname:"));
    let from = saved.find("[Fonts]").expect("[Fonts]");
    let to = saved.find("[Graphics]").expect("[Graphics]");
    assert_eq!(renderer, format!("{}{}", &saved[..from], &saved[to..]));
    assert!(renderer.contains("[Graphics]\r\nfilename: red.png\r\n"));
    assert!(renderer.contains("\\1img(red.png)"));
}

// parity: AssAttachments.AnAddedAttachmentFollowsTheLastOfItsKindAndRemovingItRestoresTheFile
#[test]
fn ass_attachments_added_follows_last_of_kind_and_removing_restores_file() {
    let bytes = attachment_fixture("attached.ass");
    let original = String::from_utf8(bytes.clone()).expect("utf-8");
    let mut doc = doc_from(&bytes);
    let font = pattern_bytes(130, 3);
    let graphic = pattern_bytes(70, 9);
    assert!(doc.add_attachment(AttachmentKind::Font, b"Added_0.ttf", &font));
    assert!(doc.add_attachment(AttachmentKind::Graphic, b"logo.png", &graphic));

    let fonts_end = original.find("\r\n[Graphics]").expect("fonts end");
    let graphics_end = original.find("\r\n[Events]").expect("graphics end");
    let expected = format!(
        "{}{}{}{}{}",
        &original[..fonts_end],
        attachment_block("fontname: Added_0.ttf", &font, "\r\n"),
        &original[fonts_end..graphics_end],
        attachment_block("filename: logo.png", &graphic, "\r\n"),
        &original[graphics_end..]
    );
    let saved = save_str(&doc);
    assert_eq!(saved, expected);
    assert_eq!(doc_from(saved.as_bytes()).attachment_count(), 4);

    assert!(doc.remove_attachment(3));
    assert!(doc.remove_attachment(1));
    assert!(!doc.remove_attachment(2));
    assert_eq!(save_str(&doc), original);
}

// parity: AssAttachments.AScriptWithoutAttachmentsGetsSectionsOfItsOwnThatGoWithTheirLast
#[test]
fn ass_attachments_script_without_attachments_gets_sections_of_its_own() {
    let script = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
                  Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                  Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,x";
    let mut doc = doc_from(script.as_bytes());
    let font = pattern_bytes(5, 1);
    let graphic = pattern_bytes(4, 2);
    assert!(doc.add_attachment(AttachmentKind::Font, b"a_0.ttf", &font));
    assert!(doc.add_attachment(AttachmentKind::Graphic, b"b.png", &graphic));
    assert_eq!(
        save_str(&doc),
        format!(
            "{script}\n\n{}\n{}",
            attachment_block("[Fonts]\nfontname: a_0.ttf", &font, "\n"),
            attachment_block("[Graphics]\nfilename: b.png", &graphic, "\n"),
        )
    );
    let renderer = save_opts_str(
        &doc,
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    );
    assert!(!renderer.contains("[Fonts]"));
    assert!(doc.remove_attachment(0));
    assert!(doc.remove_attachment(0));
    assert_eq!(doc.attachment_count(), 0);
    assert_eq!(save_str(&doc), script);
}

// parity: AssAttachments.AddingAfterALineThatBeganWithABracketKeepsItWithTheFont
#[test]
fn ass_attachments_adding_after_bracket_line_keeps_it_with_the_font() {
    let big: Vec<u8> = (0..240usize)
        .map(|i| {
            if i % 3 != 0 {
                ((0x5a + i) & 0xff) as u8
            } else {
                0xe8
            }
        })
        .collect();
    let encoded: String = encode_ass_attachment(&big)
        .into_iter()
        .map(|l| String::from_utf8(l).expect("ascii"))
        .collect();
    let mut big_lines = String::new();
    for chunk in encoded.as_bytes().chunks(4) {
        big_lines.push_str(std::str::from_utf8(chunk).expect("ascii"));
        big_lines.push_str("\r\n");
    }
    let head = format!(
        "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Fonts]\r\nfontname: big.ttf\r\n{big_lines}"
    );
    let events = "\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n";
    let mut doc = doc_from(format!("{head}{events}").as_bytes());
    let font = pattern_bytes(9, 4);
    assert!(doc.add_attachment(AttachmentKind::Font, b"next_0.ttf", &font));
    assert_eq!(
        save_str(&doc),
        format!(
            "{head}{}{events}",
            attachment_block("fontname: next_0.ttf", &font, "\r\n")
        )
    );
    assert_eq!(doc.attachment_count(), 2);
    assert!(doc.remove_attachment(0));
    assert_eq!(doc.attachment_count(), 1);
    assert_eq!(
        save_str(&doc),
        format!(
            "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Fonts]\r\n{}{events}",
            attachment_block("fontname: next_0.ttf", &font, "\r\n")
        )
    );
}

const EXTRADATA_HEAD: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";

fn with_extra(input: &str, extra: Vec<Extradata>) -> String {
    let mut doc = doc_from(input.as_bytes());
    let id = line_with(&doc, b"one");
    assert!(edit_line(&mut doc, id, |l| l.extra = extra));
    save_str(&doc)
}

// parity: Extradata.ReadsEscapedAndUuencodedValues
#[test]
fn extradata_reads_escaped_and_uuencoded_values() {
    let escaped =
        parse_extradata_line(b"Data: 3,_aegi_perspective_ambient_plane,e1;2#7C3;4").unwrap();
    assert_eq!(escaped.id, 3);
    assert_eq!(
        escaped.data,
        Extradata {
            key: b"_aegi_perspective_ambient_plane".to_vec(),
            value: b"1;2|3;4".to_vec(),
        }
    );
    let encoded = parse_extradata_line(b"Data:8,k#2Cey,u93RC,'-[:(RF)W9M:SRI,'E[;HRL)Q").unwrap();
    assert_eq!(
        encoded.data,
        Extradata {
            key: b"k,ey".to_vec(),
            value: b"a,b,c:d|e#f,g,h,i:j|k#".to_vec(),
        }
    );
    assert_eq!(
        parse_extradata_line(b"Data: 1,key,xvalue")
            .unwrap()
            .data
            .value,
        b""
    );
    assert!(parse_extradata_line(b"Data: 1,key").is_none());
    assert!(parse_extradata_line(b"Data: x,key,evalue").is_none());
    assert!(parse_extradata_line(b"Data: 99999999999,key,evalue").is_none());
}

// parity: Extradata.WritesEveryDataLineAegisubWrote
#[test]
fn extradata_writes_every_data_line_aegisub_wrote() {
    for name in [
        "folds.aegisub.ass",
        "perspective.aegisub.ass",
        "folds-edited.aegisub.ass",
    ] {
        let text = String::from_utf8(extradata_fixture(name)).expect("utf-8");
        for line in data_lines(&text) {
            let entry = parse_extradata_line(line.as_bytes()).expect("data line");
            assert_eq!(extradata_line(&entry), line.as_bytes(), "{line}");
        }
    }
}

// parity: Extradata.ReadsOnlyALeadingIdBlock
#[test]
fn extradata_reads_only_a_leading_id_block() {
    assert_eq!(extradata_prefix(b"{=7=8}{=9}text"), Some((vec![7, 8], 6)));
    for other in [
        &b"{=}x"[..],
        b"{=1x}",
        b"{\\i1}{=1}",
        b" {=1}",
        b"{=1",
        b"{=1=}",
    ] {
        assert!(extradata_prefix(other).is_none(), "{other:?}");
    }
    assert_eq!(extradata_prefix_text(&[0, 12]), b"{=0=12}");
}

// parity: Extradata.ScriptsSeeWhatAegisubShowsThem
#[test]
fn extradata_scripts_see_what_aegisub_shows_them() {
    let folds_expected = String::from_utf8(extradata_fixture("folds.lua-extra.txt")).unwrap();
    let persp_expected = String::from_utf8(extradata_fixture("perspective.lua-extra.txt")).unwrap();
    assert_eq!(
        script_view(&doc_from(&extradata_fixture("folds.ass"))),
        folds_expected
    );
    assert_eq!(
        script_view(&doc_from(&extradata_fixture("folds.aegisub.ass"))),
        folds_expected
    );
    assert_eq!(
        script_view(&doc_from(&extradata_fixture("perspective.ass"))),
        persp_expected
    );
    assert_eq!(
        script_view(&doc_from(&extradata_fixture("perspective.aegisub.ass"))),
        persp_expected
    );
}

// parity: Extradata.KeepsTheSectionAndEveryIdAsLoaded
#[test]
fn extradata_keeps_the_section_and_every_id_as_loaded() {
    let doc = doc_from(&extradata_fixture("folds.ass"));
    assert_eq!(doc.parts().extradata.len(), 10);
    assert_eq!(
        doc.parts().sections.last().unwrap().kind,
        SectionKind::AegisubExtradata
    );
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines[8].extradata_ids, vec![7, 8]);
    assert_eq!(lines[10].extradata_ids, vec![42]);
    assert!(lines[10].extra.is_empty());
}

// parity: Extradata.UnchangedFilesSaveByteForByte
#[test]
fn extradata_unchanged_files_save_byte_for_byte() {
    for name in [
        "folds.ass",
        "perspective.ass",
        "folds.aegisub.ass",
        "perspective.aegisub.ass",
        "folds-edited.aegisub.ass",
    ] {
        let input = extradata_fixture(name);
        let loaded = load_ass(&input);
        assert!(
            !loaded.diagnostics.iter().any(|d| {
                d.kind == DiagnosticKind::UnknownSection
                    && d.excerpt.windows(9).any(|w| w == b"Extradata")
            }),
            "{name}"
        );
        assert_eq!(
            encode_ass(&loaded.document, SaveOptions::default()),
            input,
            "{name}"
        );
    }
}

// parity: Extradata.EditingTheTextKeepsTheIds
#[test]
fn extradata_editing_the_text_keeps_the_ids() {
    let folds = extradata_fixture("folds.ass");
    let mut doc = doc_from(&folds);
    let shares_id = line_with(&doc, b"Shares the");
    let no_entry_id = line_with(&doc, b"no entry");
    assert!(set_line_text(
        &mut doc,
        shares_id,
        b"Shares the script value (edited)"
    ));
    assert!(set_line_text(&mut doc, no_entry_id, b"Still names it"));
    let saved = save_str(&doc);
    assert!(saved.contains(",,{=8}Shares the script value (edited)\r\n"));
    assert!(saved.contains(",,{=42}Still names it\r\n"));
    assert_eq!(
        data_lines(&saved),
        data_lines(std::str::from_utf8(&folds).unwrap())
    );
}

// parity: Extradata.TheEditsAegisubMadeSaveTheSameValues
#[test]
fn extradata_the_edits_aegisub_made_save_the_same_values() {
    let folds = extradata_fixture("folds.ass");
    let mut doc = doc_from(&folds);
    let inside = line_with(&doc, b"Inside both");
    edit_line(&mut doc, inside, |l| {
        l.extra.push(Extradata {
            key: b"hikari.added".to_vec(),
            value: b"x,y:z|w#".to_vec(),
        });
    });
    let shares = line_with(&doc, b"Shares the");
    set_line_text(&mut doc, shares, b"Shares the script value (edited)");
    let second = line_with(&doc, b"Second adjacent fold ends");
    edit_line(&mut doc, second, |l| {
        l.extra.push(Extradata {
            key: b"hikari.big".to_vec(),
            value: b"1,2,3,4,5:6|7#8,9".to_vec(),
        });
    });
    let first_end = line_with(&doc, b"First adjacent fold ends");
    edit_line(&mut doc, first_end, |l| l.extra.clear());
    let mut copy = (**doc.lines().next().unwrap()).clone();
    copy.text = b"Copied fold line".to_vec();
    doc.append_line(&SharedLine::new(copy));
    let saved = save_str(&doc);

    let aegisub = String::from_utf8(extradata_fixture("folds-edited.aegisub.ass")).unwrap();
    assert_eq!(
        script_view(&doc_from(saved.as_bytes())),
        script_view(&doc_from(aegisub.as_bytes()))
    );
    let mut expected = data_lines(std::str::from_utf8(&folds).unwrap());
    for line in data_lines(&aegisub) {
        if let Some(rest) = line.strip_prefix("Data: 10,") {
            expected.push(format!("Data: 43,{rest}"));
        } else if let Some(rest) = line.strip_prefix("Data: 11,") {
            expected.push(format!("Data: 44,{rest}"));
        }
    }
    assert_eq!(data_lines(&saved), expected);
    assert!(saved.contains(",,{=43}{\\i1}Inside both{\\i0}\r\n"));
    assert!(saved.contains(",,{=7=8=44}Second adjacent fold ends"));
    assert!(saved.contains(",,First adjacent fold ends\r\n"));
    assert!(saved.contains(",,{=0}Copied fold line\r\n"));
    assert!(saved.contains(",,{=42}Names an id with no entry\r\n"));
    let data = saved.rfind("Data: 44,").expect("Data 44");
    assert_eq!(data + saved[data..].find("\r\n").unwrap() + 2, saved.len());
}

// parity: Extradata.AValueAlreadyInTheTableReusesItsEntry
#[test]
fn extradata_a_value_already_in_the_table_reuses_its_entry() {
    let folds = extradata_fixture("folds.ass");
    let mut doc = doc_from(&folds);
    let unused = doc.parts().extradata[9].data.clone();
    let no_entry = line_with(&doc, b"no entry");
    let inside = line_with(&doc, b"Inside both");
    edit_line(&mut doc, no_entry, |l| l.extra = vec![unused.clone()]);
    edit_line(&mut doc, inside, |l| l.extra = vec![unused]);
    let saved = save_str(&doc);
    assert!(saved.contains(",,{=9}Names an id with no entry\r\n"));
    assert!(saved.contains(",,{=9}{\\i1}Inside both"));
    assert_eq!(
        data_lines(&saved),
        data_lines(std::str::from_utf8(&folds).unwrap())
    );
}

// parity: Extradata.LinesSharingANewValueShareOneEntry
#[test]
fn extradata_lines_sharing_a_new_value_share_one_entry() {
    let mut doc = doc_from(
        format!("{EXTRADATA_HEAD}Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,two\n")
            .as_bytes(),
    );
    for part in [&b"one"[..], b"two"] {
        let id = line_with(&doc, part);
        edit_line(&mut doc, id, |l| {
            l.extra = vec![Extradata {
                key: b"k".to_vec(),
                value: b"v".to_vec(),
            }];
        });
    }
    assert_eq!(
        save_str(&doc),
        format!(
            "{}{{=0}}one\nDialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{{=0}}two\n\
             \n[Aegisub Extradata]\nData: 0,k,ev\n",
            &EXTRADATA_HEAD[..EXTRADATA_HEAD.len() - 4]
        )
    );
}

// parity: Extradata.ANewSectionGoesAtTheEndOrBeforeEmbeddedData
#[test]
fn extradata_a_new_section_goes_at_the_end_or_before_embedded_data() {
    let one = &EXTRADATA_HEAD[..EXTRADATA_HEAD.len() - 4];
    let item = vec![Extradata {
        key: b"k".to_vec(),
        value: b"v".to_vec(),
    }];
    assert_eq!(
        with_extra(EXTRADATA_HEAD, item.clone()),
        format!("{one}{{=0}}one\n\n[Aegisub Extradata]\nData: 0,k,ev\n")
    );
    let fonts = "[Fonts]\nfontname: a_0.ttf\n!!!!\n";
    assert_eq!(
        with_extra(&format!("{EXTRADATA_HEAD}\n{fonts}"), item),
        format!("{one}{{=0}}one\n\n[Aegisub Extradata]\nData: 0,k,ev\n\n{fonts}")
    );
}

// parity: Extradata.AddedEntriesFollowTheSectionsLastEntry
#[test]
fn extradata_added_entries_follow_the_sections_last_entry() {
    let input = format!(
        "{EXTRADATA_HEAD}\n[Aegisub Extradata]\r\nData: 4,k,ev\r\n\r\n[Hikari]\nLayout=x\n"
    );
    assert_eq!(
        with_extra(
            &input,
            vec![
                Extradata {
                    key: b"k".to_vec(),
                    value: b"v".to_vec(),
                },
                Extradata {
                    key: b"n".to_vec(),
                    value: b"w".to_vec(),
                },
            ]
        ),
        format!(
            "{}{{=4=5}}one\n\n[Aegisub Extradata]\r\nData: 4,k,ev\r\nData: 5,n,ew\r\n\r\n[Hikari]\nLayout=x\n",
            &EXTRADATA_HEAD[..EXTRADATA_HEAD.len() - 4]
        )
    );
}

// parity: Extradata.TheRendererCopyGainsNoIds
#[test]
fn extradata_the_renderer_copy_gains_no_ids() {
    let mut doc = doc_from(EXTRADATA_HEAD.as_bytes());
    let id = line_with(&doc, b"one");
    edit_line(&mut doc, id, |l| {
        l.extra = vec![Extradata {
            key: b"k".to_vec(),
            value: b"v".to_vec(),
        }];
    });
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        EXTRADATA_HEAD
    );
}

// parity: Extradata.ATranslationPairKeepsItsIdsOnTheTranslation
#[test]
fn extradata_a_translation_pair_keeps_its_ids_on_the_translation() {
    let input = "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n[Events]\n\
                 Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                 Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{=0}source\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated\n\
                 \n[Aegisub Extradata]\nData: 0,k,ev\n";
    let mut doc = doc_from(input.as_bytes());
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, b"source");
    assert_eq!(
        lines[0].extra,
        vec![Extradata {
            key: b"k".to_vec(),
            value: b"v".to_vec(),
        }]
    );
    let id = lines[0].id;
    edit_line(&mut doc, id, |l| l.translation = b"changed".to_vec());
    assert!(save_str(&doc).contains(",,{=0}changed\n"));
}

// parity: KaraokeMarks.OnlyWellFormedTokensLink
#[test]
fn karaoke_marks_only_well_formed_tokens_link() {
    let base = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
                [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\fad(100,100)}\n\
                Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k50}ka{\\k50}ra\n\
                Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,fx,{\\fad(100,100)}ka\n\
                Dialogue: 0,0:00:01.50,0:00:02.00,Default,,0,0,0,fx,{\\fad(100,100)}ra\n\
                Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,karaoke,{\\k100}oke\n";
    for bad in [
        "2;abcdefgh",
        "1;ABCDEFGH",
        "1;abcdefg",
        "1;abcdefgh1",
        "abcdefgh",
        "1;abcdefg1",
    ] {
        let script = base
            .replacen(",karaoke,{\\k50}", ",karaoke,{=0}{\\k50}", 1)
            .replacen(",fx,{\\fad(100,100)}ka", ",fx,{=1}{\\fad(100,100)}ka", 1)
            + &format!(
                "\n[Aegisub Extradata]\nData: 0,_hikari_kara_source,e{bad}\nData: 1,_hikari_kara_from,e{bad}\n"
            );
        let doc = doc_from(script.as_bytes());
        let lines: Vec<_> = doc.lines().collect();
        assert_eq!(
            extradata_value(&lines[2].extra, KARA_FROM_KEY),
            Some(bad.as_bytes())
        );
        assert_eq!(lines[2].generated_from, LineId(0), "{bad}");
    }
}

// parity: KaraokeMarks.AegisubKeepsHikarisMarks
#[test]
fn karaoke_marks_aegisub_keeps_hikaris_marks() {
    assert_eq!(
        String::from_utf8(extradata_fixture("kara-marks-hikari.lua-extra.txt")).unwrap(),
        "{\\fad(100,100)}\n{\\k50}ka{\\k50}ra\t_hikari_kara_source=1;abcdefgh\n\
         {\\fad(100,100)}ka\t_hikari_kara_from=1;abcdefgh\n\
         {\\fad(100,100)}ra\t_hikari_kara_from=1;abcdefgh\n\
         {\\k100}oke\n"
    );
    let doc = doc_from(&extradata_fixture("kara-marks-hikari.aegisub.ass"));
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[2].generated_from, lines[1].id);
    assert_eq!(lines[3].generated_from, lines[1].id);
}

const HIKARI_HEAD: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";

fn set_layout(input: &str, value: &[u8]) -> String {
    let mut doc = doc_from(input.as_bytes());
    assert!(doc.set_hikari_property(b"Layout", value.to_vec()));
    save_str(&doc)
}

// parity: HikariSection.ReadsKeyValueLinesAndKeepsEveryByte
#[test]
fn hikari_section_reads_key_value_lines_and_keeps_every_byte() {
    let input = format!(
        "{HIKARI_HEAD}\n[Hikari]\r\nLayout=QUJD\r\nFuture = later; value\r\n\
         Spaced: colon line\r\n; a comment=not a key\r\n\r\nLayout=TEFTVA==\r\n"
    );
    let loaded = load_ass(input.as_bytes());
    assert!(
        !loaded
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::UnknownSection)
    );
    let doc = Document::new(loaded.document);
    assert_eq!(doc.hikari_property(b"Layout"), Some(b"TEFTVA==".as_slice()));
    assert_eq!(
        doc.hikari_property(b"Future"),
        Some(b"later; value".as_slice())
    );
    assert!(doc.hikari_property(b"Spaced").is_none());
    assert!(doc.hikari_property(b"; a comment").is_none());
    assert!(doc.script_info(b"Layout").is_none());
    assert_eq!(
        doc.parts().sections.last().unwrap().kind,
        SectionKind::Hikari
    );
    assert_eq!(save_str(&doc), input);
}

// parity: HikariSection.AnUnchangedValueChangesNoByte
#[test]
fn hikari_section_an_unchanged_value_changes_no_byte() {
    let input = format!("{HIKARI_HEAD}\n[Hikari]\nLayout=QUJD\n");
    assert_eq!(set_layout(&input, b"QUJD"), input);
}

// parity: HikariSection.ReplacesTheValueInPlaceKeepingUnknownKeysAndLineEnds
#[test]
fn hikari_section_replaces_value_in_place_keeping_unknown_keys_and_line_ends() {
    let input = format!("{HIKARI_HEAD}\n[Hikari]\r\nBefore=1\r\nLayout=old\r\n;note\r\nAfter=2");
    assert_eq!(
        set_layout(&input, b"QUJD"),
        format!("{HIKARI_HEAD}\n[Hikari]\r\nBefore=1\r\nLayout=QUJD\r\n;note\r\nAfter=2")
    );
}

// parity: HikariSection.RepeatedSectionsReplaceTheLastValue
#[test]
fn hikari_section_repeated_sections_replace_the_last_value() {
    let input =
        format!("{HIKARI_HEAD}\n[Hikari]\nLayout=first\n\n[Hikari]\nLayout=second\nOther=x\n");
    assert_eq!(
        set_layout(&input, b"QUJD"),
        format!("{HIKARI_HEAD}\n[Hikari]\nLayout=first\n\n[Hikari]\nLayout=QUJD\nOther=x\n")
    );
}

// parity: HikariSection.AddsTheKeyAfterTheLastPropertyOfTheSection
#[test]
fn hikari_section_adds_the_key_after_the_last_property_of_the_section() {
    let input = format!("{HIKARI_HEAD}\n[Hikari]\nOther=x\n\n");
    assert_eq!(
        set_layout(&input, b"QUJD"),
        format!("{HIKARI_HEAD}\n[Hikari]\nOther=x\nLayout=QUJD\n\n")
    );
}

// parity: HikariSection.ANewSectionGoesAtTheEndAfterABlankLine
#[test]
fn hikari_section_new_section_goes_at_the_end_after_a_blank_line() {
    assert_eq!(
        set_layout(HIKARI_HEAD, b"QUJD"),
        format!("{HIKARI_HEAD}\n[Hikari]\nLayout=QUJD\n")
    );
    let crlf = HIKARI_HEAD.replace('\n', "\r\n");
    assert_eq!(
        set_layout(&crlf, b"QUJD"),
        format!("{crlf}\r\n[Hikari]\r\nLayout=QUJD\r\n")
    );
    let open = &HIKARI_HEAD[..HIKARI_HEAD.len() - 1];
    assert_eq!(
        set_layout(open, b"QUJD"),
        format!("{open}\n\n[Hikari]\nLayout=QUJD\n")
    );
    assert_eq!(
        set_layout(&format!("{HIKARI_HEAD}\n"), b"QUJD"),
        format!("{HIKARI_HEAD}\n[Hikari]\nLayout=QUJD\n")
    );
    let garbage = format!("{HIKARI_HEAD}\n[Aegisub Extradata]\nData: 1,x,y\n");
    assert_eq!(
        set_layout(&garbage, b"QUJD"),
        format!("{garbage}\n[Hikari]\nLayout=QUJD\n")
    );
}

// parity: HikariSection.ANewSectionGoesBeforeEmbeddedDataEndingTheFile
#[test]
fn hikari_section_new_section_goes_before_embedded_data_ending_the_file() {
    let fonts = "[Fonts]\nfontname: a_0.ttf\n!!!!\n[!!!\n\n[Graphics]\nfilename: b.png\n!!!!\n";
    let input = format!("{HIKARI_HEAD}\n{fonts}");
    let out = set_layout(&input, b"QUJD");
    assert_eq!(
        out,
        format!("{HIKARI_HEAD}\n[Hikari]\nLayout=QUJD\n\n{fonts}")
    );
    assert_eq!(
        doc_from(out.as_bytes()).hikari_property(b"Layout"),
        Some(b"QUJD".as_slice())
    );
}

// parity: HikariSection.AValueInsideEmbeddedDataMovesBeforeIt
#[test]
fn hikari_section_value_inside_embedded_data_moves_before_it() {
    let fonts = "[Fonts]\nfontname: a_0.ttf\n!!!!\n[!!!\n\n[Graphics]\nfilename: b.png\n!!!!\n";
    let layout = "\n[Hikari]\nLayout=QUJD\n\n";
    assert_eq!(
        set_layout(
            &format!("{HIKARI_HEAD}\n{fonts}\n[Hikari]\nLayout=old\n"),
            b"QUJD"
        ),
        format!("{HIKARI_HEAD}{layout}{fonts}\n")
    );
    assert_eq!(
        set_layout(
            &format!("{HIKARI_HEAD}\n{fonts}\n[Hikari]\nLayout=old\nOther=1\n"),
            b"QUJD"
        ),
        format!("{HIKARI_HEAD}{layout}{fonts}\n[Hikari]\nOther=1\n")
    );
    let events = "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    assert_eq!(
        set_layout(
            &format!("{HIKARI_HEAD}\n{fonts}\n[Hikari]\nLayout=old\n{events}"),
            b"QUJD"
        ),
        format!("{HIKARI_HEAD}\n{fonts}{events}\n[Hikari]\nLayout=QUJD\n")
    );
    assert_eq!(
        set_layout(
            &format!("{HIKARI_HEAD}\n[Hikari]\nLayout=a\n\n{fonts}\n[Hikari]\nLayout=b\nOther=1\n"),
            b"QUJD"
        ),
        format!("{HIKARI_HEAD}{layout}{fonts}\n[Hikari]\nOther=1\n")
    );
    let garbage = "\n[Aegisub Project Garbage]\nLast Style Storage: Default\n";
    assert_eq!(
        set_layout(&format!("{HIKARI_HEAD}\n{fonts}{garbage}"), b"QUJD"),
        format!("{HIKARI_HEAD}{layout}{fonts}{garbage}")
    );
    for input in [
        format!("{HIKARI_HEAD}\n{fonts}\n[Hikari]\nLayout=old\nOther=1\n"),
        format!("{HIKARI_HEAD}\n{fonts}{garbage}"),
    ] {
        let saved = set_layout(&input, b"QUJD");
        assert_eq!(
            doc_from(saved.as_bytes()).hikari_property(b"Layout"),
            Some(b"QUJD".as_slice())
        );
    }
}

// parity: HikariSection.MalformedContentRoundTrips
#[test]
fn hikari_section_malformed_content_round_trips() {
    let mut input = Vec::new();
    input.extend_from_slice(HIKARI_HEAD.as_bytes());
    input.extend_from_slice(
        b"\n[Hikari] extra\nLayout\n=nothing\nBad=\xff\xfe\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\nLayout=%%%\n",
    );
    let mut doc = doc_from(&input);
    assert_eq!(doc.lines().count(), 2);
    assert_eq!(encode_ass(doc.parts(), SaveOptions::default()), input);
    assert!(doc.set_hikari_property(b"Layout", b"QUJD".to_vec()));
    let out = encode_ass(doc.parts(), SaveOptions::default());
    let at = input
        .windows(10)
        .position(|w| w == b"Layout=%%%")
        .expect("Layout=%%%");
    let mut expected = input;
    expected.splice(at..at + 10, b"Layout=QUJD".iter().copied());
    assert_eq!(out, expected);
}

// parity: HikariSection.WhatItWritesLegacyReadersPassOver
#[test]
fn hikari_section_what_it_writes_legacy_readers_pass_over() {
    let out = set_layout(HIKARI_HEAD, b"eyJzY2hlbWEiOjF9+/=");
    let section = &out[out.find("[Hikari]").expect("[Hikari]")..];
    for line in section.lines() {
        assert!(!line.contains(':'), "{line}");
        for prefix in ["Dial", "Comm", "Style", "Format", ";"] {
            assert!(!line.starts_with(prefix), "{line}");
        }
    }
}

// parity: HikariSection.SsaFilesKeepItToo
#[test]
fn hikari_section_ssa_files_keep_it_too() {
    let ssa = "[Script Info]\nScriptType: v4.00\n\n[V4 Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n\
               [Events]\nFormat: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
               Dialogue: Marked=0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";
    assert_eq!(
        set_layout(ssa, b"QUJD"),
        format!("{ssa}\n[Hikari]\nLayout=QUJD\n")
    );
}

// parity: HikariSection.TheRendererScriptLeavesItOut
#[test]
fn hikari_section_the_renderer_script_leaves_it_out() {
    let input = format!("{HIKARI_HEAD}\n[Hikari]\nLayout=QUJD\n");
    let script = save_opts_str(
        &doc_from(input.as_bytes()),
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    );
    assert!(!script.contains("[Hikari]"));
    assert_eq!(script, format!("{HIKARI_HEAD}\n"));
}

// parity: HikariSection.TheRendererScriptKeepsItsLines
#[test]
fn hikari_section_the_renderer_script_keeps_its_lines() {
    let lines = "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
                 Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,note\n";
    let input = format!("{HIKARI_HEAD}\n[Hikari]\nLayout=QUJD\n{lines}; a remark\nother\n");
    let doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 3);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        format!("{HIKARI_HEAD}\n{lines}")
    );
    assert_eq!(save_str(&doc), input);
}

// parity: HikariSection.TheRendererScriptPutsItsLinesUnderEvents
#[test]
fn hikari_section_the_renderer_script_puts_its_lines_under_events() {
    let info = "[Script Info]\nScriptType: v4.00+\n";
    let events = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                  Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";
    let line = "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n";
    let input = format!("{info}\n[Hikari]\nLayout=QUJD\n{line}\n{events}");
    let doc = doc_from(input.as_bytes());
    assert_eq!(doc.lines().count(), 2);
    assert_eq!(
        save_opts_str(
            &doc,
            SaveOptions {
                renderer: true,
                hide_original_on_video: false,
            }
        ),
        format!(
            "{info}\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             {line}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n"
        )
    );
    assert_eq!(save_str(&doc), input);
}

// parity: HikariSection.TheCompatibilityFixturesAreWhatItWrites
#[test]
fn hikari_section_the_compatibility_fixtures_are_what_it_writes() {
    let layout = String::from_utf8(hikari_fixture("layout.txt")).unwrap();
    let value = layout.trim_end_matches(['\n', '\r']).as_bytes();
    assert!(!value.is_empty());
    let plain = String::from_utf8(hikari_fixture("plain.ass")).unwrap();
    let plain_hikari = String::from_utf8(hikari_fixture("plain-hikari.ass")).unwrap();
    let fonts = String::from_utf8(hikari_fixture("fonts.ass")).unwrap();
    let fonts_hikari = String::from_utf8(hikari_fixture("fonts-hikari.ass")).unwrap();
    assert_eq!(set_layout(&plain, value), plain_hikari);
    assert_eq!(set_layout(&fonts, value), fonts_hikari);
    let loaded = doc_from(fonts_hikari.as_bytes());
    assert_eq!(loaded.hikari_property(b"Layout"), Some(value));
    assert_eq!(save_str(&loaded), fonts_hikari);
}

const PG_INFO: &str = "[Script Info]\nScriptType: v4.00+\n\n";
const PG_REST: &str = "[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n";
const PG_GARBAGE: &str =
    "[Aegisub Project Garbage]\nAudio File: ep.mkv\nTimecodes File: old.txt\n\n";

fn edited_pg(input: &str, f: impl FnOnce(&mut Document<SharedLine>)) -> String {
    let mut doc = doc_from(input.as_bytes());
    f(&mut doc);
    save_str(&doc)
}

// parity: ProjectGarbage.ReadsAegisubsKeyValueLines
#[test]
fn project_garbage_reads_aegisubs_key_value_lines() {
    let input = format!("{PG_INFO}{PG_GARBAGE}{PG_REST}");
    let doc = doc_from(input.as_bytes());
    assert_eq!(
        doc.project_garbage(b"Timecodes File"),
        Some(b"old.txt".to_vec())
    );
    assert_eq!(doc.project_garbage(b"Audio File"), Some(b"ep.mkv".to_vec()));
    assert!(doc.project_garbage(b"Video File").is_none());
    assert_eq!(save_str(&doc), input);
}

// parity: ProjectGarbage.ReplacesAValueInPlace
#[test]
fn project_garbage_replaces_a_value_in_place() {
    let input = format!("{PG_INFO}{PG_GARBAGE}{PG_REST}");
    assert_eq!(
        edited_pg(&input, |d| {
            assert!(d.set_project_garbage(b"Timecodes File", b"new.txt".to_vec()));
        }),
        format!(
            "{PG_INFO}[Aegisub Project Garbage]\nAudio File: ep.mkv\nTimecodes File: new.txt\n\n{PG_REST}"
        )
    );
    assert_eq!(
        edited_pg(&input, |d| {
            assert!(d.set_project_garbage(b"Timecodes File", b"old.txt".to_vec()));
        }),
        input
    );
}

// parity: ProjectGarbage.AddsTheSectionAfterScriptInfoAsAegisubWritesIt
#[test]
fn project_garbage_adds_the_section_after_script_info_as_aegisub_writes_it() {
    let input = format!("{PG_INFO}{PG_REST}");
    let added = edited_pg(&input, |d| {
        assert!(d.set_project_garbage(b"Timecodes File", b"tc/ep.txt".to_vec()));
    });
    assert_eq!(
        added,
        format!("{PG_INFO}[Aegisub Project Garbage]\nTimecodes File: tc/ep.txt\n\n{PG_REST}")
    );
    assert_eq!(
        doc_from(added.as_bytes()).project_garbage(b"Timecodes File"),
        Some(b"tc/ep.txt".to_vec())
    );
    assert_eq!(
        edited_pg(&input, |d| {
            d.set_project_garbage(b"Timecodes File", b"x.txt".to_vec());
            assert!(d.remove_project_garbage(b"Timecodes File"));
        }),
        input
    );
}

// parity: ProjectGarbage.RemovesOnlyItsKey
#[test]
fn project_garbage_removes_only_its_key() {
    assert_eq!(
        edited_pg(&format!("{PG_INFO}{PG_GARBAGE}{PG_REST}"), |d| {
            assert!(d.remove_project_garbage(b"Timecodes File"));
        }),
        format!("{PG_INFO}[Aegisub Project Garbage]\nAudio File: ep.mkv\n\n{PG_REST}")
    );
    let plain = format!("{PG_INFO}{PG_REST}");
    assert_eq!(
        edited_pg(&plain, |d| {
            assert!(!d.remove_project_garbage(b"Timecodes File"));
        }),
        plain
    );
}

// parity: ProjectGarbage.ASectionInsideEmbeddedDataIsData
#[test]
fn project_garbage_a_section_inside_embedded_data_is_data() {
    let fonts = "[Fonts]\nfontname: a.ttf\n!!!!\n\n";
    let input = format!("{PG_INFO}{PG_REST}\n{fonts}{PG_GARBAGE}");
    assert!(
        doc_from(input.as_bytes())
            .project_garbage(b"Timecodes File")
            .is_none()
    );
    assert_eq!(
        edited_pg(&input, |d| {
            d.set_project_garbage(b"Timecodes File", b"new.txt".to_vec());
        }),
        format!(
            "{PG_INFO}[Aegisub Project Garbage]\nTimecodes File: new.txt\n\n{PG_REST}\n{fonts}{PG_GARBAGE}"
        )
    );
}

// parity: ProjectGarbage.RemovesTheLastLineOfTheFile
#[test]
fn project_garbage_removes_the_last_line_of_the_file() {
    assert_eq!(
        edited_pg(&format!("{PG_INFO}{PG_REST}\n{PG_GARBAGE}"), |d| {
            assert!(d.remove_project_garbage(b"Timecodes File"));
        }),
        format!("{PG_INFO}{PG_REST}\n[Aegisub Project Garbage]\nAudio File: ep.mkv\n\n")
    );
    assert_eq!(
        edited_pg(
            "[Script Info]\nTitle: t\n\n[Aegisub Project Garbage]\nAudio File: a.wav\nTimecodes File: old.txt\n",
            |d| {
                assert!(d.remove_project_garbage(b"Timecodes File"));
            }
        ),
        "[Script Info]\nTitle: t\n\n[Aegisub Project Garbage]\nAudio File: a.wav\n"
    );
}

fn encode_uu_flat(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        let v = [
            b0 >> 2,
            ((b0 & 3) << 4) | (b1 >> 4),
            ((b1 & 15) << 2) | (b2 >> 6),
            b2 & 63,
        ];
        for &d in &v[..=chunk.len()] {
            out.push((d + 33) as char);
        }
    }
    out
}

fn sfnt_with_fs_type(fs_type: u16, collection: bool) -> Vec<u8> {
    let mut font = Vec::new();
    let put = |font: &mut Vec<u8>, value: u64, width: usize| {
        for shift in (0..width).rev().map(|k| k * 8) {
            font.push(((value >> shift) & 0xFF) as u8);
        }
    };
    let base: u64 = if collection { 16 } else { 0 };
    if collection {
        put(&mut font, 0x7474_6366, 4);
        put(&mut font, 0x0001_0000, 4);
        put(&mut font, 1, 4);
        put(&mut font, base, 4);
    }
    put(&mut font, 0x0001_0000, 4);
    put(&mut font, 1, 2);
    put(&mut font, 0, 6);
    put(&mut font, 0x4F53_2F32, 4);
    put(&mut font, 0, 4);
    put(&mut font, base + 28, 4);
    put(&mut font, 10, 4);
    put(&mut font, 0x0004, 2);
    put(&mut font, 500, 2);
    put(&mut font, 400, 2);
    put(&mut font, 5, 2);
    put(&mut font, u64::from(fs_type), 2);
    font
}

// parity: AssAttachments.DecodesTheScriptsFonts
#[test]
fn ass_attachments_decodes_the_scripts_fonts() {
    let bytes = attachment_fixture("attached.ass");
    assert!(!bytes.is_empty());
    let doc = doc_from(&bytes);
    let fonts = attached_fonts(doc.parts());
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].name, b"HikariAttachedTest_0.ttf");
    assert_eq!(fonts[0].bytes, attachment_fixture("HikariAttachedTest.ttf"));
}

// parity: AssAttachments.DecodesEveryLengthOfTheLastGroup
#[test]
fn ass_attachments_decodes_every_length_of_the_last_group() {
    for size in 0..12usize {
        let data: Vec<u8> = (0..size)
            .map(|i| 0xF7u8.wrapping_sub(37u8.wrapping_mul(i as u8)))
            .collect();
        assert_eq!(
            decode_ass_attachment(encode_uu_flat(&data).as_bytes()),
            data,
            "size {size}"
        );
    }
    assert!(decode_ass_attachment(b"!!!!!").is_empty());
}

// parity: AssAttachments.KeepsEveryFontOfEverySection
#[test]
fn ass_attachments_keeps_every_font_of_every_section() {
    let a = b"abcd".to_vec();
    let b = vec![1u8, 2, 3, 4, 5];
    let ea = encode_uu_flat(&a);
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Fonts]\nfontname: a.ttf\n{}\n{}\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\n\
         [Fonts]\nfontname: b.otf\r\n{}\r\n",
        &ea[..2],
        &ea[2..],
        encode_uu_flat(&b),
    );
    let doc = doc_from(script.as_bytes());
    let fonts = attached_fonts(doc.parts());
    assert_eq!(fonts.len(), 2);
    assert_eq!(fonts[0].name, b"a.ttf");
    assert_eq!(fonts[0].bytes, a);
    assert_eq!(fonts[1].name, b"b.otf");
    assert_eq!(fonts[1].bytes, b);
    assert_ne!(attached_fonts_key(doc.parts()), AttachedFontsKey::default());
    assert_eq!(
        attached_fonts_key(doc_from(b"[Script Info]\n").parts()),
        AttachedFontsKey::default()
    );
}

// parity: AssAttachments.ALineThatBeginsWithABracketGoesOnWithTheFont
#[test]
fn ass_attachments_a_line_that_begins_with_a_bracket_goes_on_with_the_font() {
    let font: Vec<u8> = (0..240usize)
        .map(|i| if i % 3 != 0 { (0x5A + i) as u8 } else { 0xE8 })
        .collect();
    let encoded = encode_uu_flat(&font);
    let mut font_lines = String::new();
    let mut bracket_lines = 0usize;
    for chunk in encoded.as_bytes().chunks(4) {
        let s = std::str::from_utf8(chunk).expect("ascii");
        font_lines.push_str(s);
        font_lines.push_str("\r\n");
        if chunk[0] == b'[' {
            bracket_lines += 1;
        }
    }
    assert!(bracket_lines > 10);
    let events = "[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
                  Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,x\r\n";
    let graphics = format!("[Graphics]\r\nfilename: g.png\r\n{font_lines}");
    let full = format!(
        "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Fonts]\r\nfontname: big.ttf\r\n{font_lines}{graphics}{events}"
    );
    let doc = doc_from(full.as_bytes());
    let fonts = attached_fonts(doc.parts());
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].name, b"big.ttf");
    assert_eq!(fonts[0].bytes, font);
    let renderer = save_opts_str(
        &doc,
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    );
    assert_eq!(
        renderer,
        format!("[Script Info]\r\nScriptType: v4.00+\r\n\r\n{graphics}{events}")
    );
    let two_script = format!(
        "[Fonts]\r\nfontname: a.ttf\r\n{}\r\n[Aegisub Extradata]\r\n{font_lines}",
        &encoded[..8]
    );
    let two = attached_fonts(doc_from(two_script.as_bytes()).parts());
    assert_eq!(two.len(), 1);
    assert_eq!(two[0].bytes.len(), 6);
}

// parity: AssAttachments.EncodesInLinesOfEightyThatDecodeBack
#[test]
fn ass_attachments_encodes_in_lines_of_eighty_that_decode_back() {
    for size in [0usize, 1, 2, 3, 59, 60, 61, 62, 121, 1000] {
        let data = pattern_bytes(size, 11);
        let lines = encode_ass_attachment(&data);
        let mut joined = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            assert!(line.len() <= 80, "size {size}");
            if i + 1 < lines.len() {
                assert_eq!(line.len(), 80, "size {size}");
            }
            joined.extend_from_slice(line);
        }
        assert_eq!(joined, encode_uu_flat(&data).as_bytes(), "size {size}");
        assert_eq!(decode_ass_attachment(&joined), data, "size {size}");
    }
}

// parity: AssAttachments.ListsFontsAndGraphicsWithTheirDecodedSizes
#[test]
fn ass_attachments_lists_fonts_and_graphics_with_their_decoded_sizes() {
    let bytes = attachment_fixture("attached.ass");
    let doc = doc_from(&bytes);
    let list = attachments(doc.parts());
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].kind, AttachmentKind::Font);
    assert_eq!(list[0].name, b"HikariAttachedTest_0.ttf");
    let font_fixture = attachment_fixture("HikariAttachedTest.ttf");
    assert_eq!(list[0].decoded_size, font_fixture.len());
    assert_eq!(attachment_bytes(doc.parts(), 0), font_fixture);
    assert_eq!(list[1].kind, AttachmentKind::Graphic);
    assert_eq!(list[1].name, b"red.png");
    let red_png = attachment_fixture("red.png");
    assert_eq!(list[1].decoded_size, red_png.len());
    assert_eq!(attachment_bytes(doc.parts(), 1), red_png);
    assert!(attachment_bytes(doc.parts(), 2).is_empty());
}

// parity: AssAttachments.FontsNameWithAZeroBeforeTheExtension
#[test]
fn ass_attachments_fonts_name_with_a_zero_before_the_extension() {
    assert_eq!(
        attachment_name(AttachmentKind::Font, b"Noto Sans.ttf"),
        b"Noto Sans_0.ttf"
    );
    assert_eq!(
        attachment_name(AttachmentKind::Font, b"a.b.otf"),
        b"a.b_0.otf"
    );
    assert_eq!(attachment_name(AttachmentKind::Font, b"plain"), b"plain_0");
    assert_eq!(
        attachment_name(AttachmentKind::Graphic, b"logo.png"),
        b"logo.png"
    );
}

// parity: AssAttachments.ReadsWhetherTheLicenceRestrictsEmbedding
#[test]
fn ass_attachments_reads_whether_the_licence_restricts_embedding() {
    assert!(embedding_restricted(&sfnt_with_fs_type(0x0002, false)));
    assert!(embedding_restricted(&sfnt_with_fs_type(0x0002, true)));
    assert!(embedding_restricted(&sfnt_with_fs_type(0x0302, false)));
    assert!(!embedding_restricted(&sfnt_with_fs_type(0x0000, false)));
    assert!(!embedding_restricted(&sfnt_with_fs_type(0x0004, false)));
    assert!(!embedding_restricted(&sfnt_with_fs_type(0x0006, false)));
    assert!(!embedding_restricted(&sfnt_with_fs_type(0x0008, true)));
    assert!(!embedding_restricted(&attachment_fixture("red.png")));
    assert!(!embedding_restricted(&[]));
    let mut cut = sfnt_with_fs_type(0x0002, false);
    cut.truncate(30);
    assert!(!embedding_restricted(&cut));
}

// parity: AssAttachments.OnlyAnAssScriptTakesAttachments
#[test]
fn ass_attachments_only_an_ass_script_takes_attachments() {
    let srt = b"1\n00:00:00,000 --> 00:00:01,000\nx\n";
    let mut doc = Document::new(load_srt(srt).document);
    assert_eq!(doc.parts().format, SubtitleFormat::Srt);
    assert!(!doc.add_attachment(AttachmentKind::Font, b"a_0.ttf", &pattern_bytes(3, 0)));
    assert!(attachments(doc.parts()).is_empty());
}

// parity: Extradata.SettingAKeyReplacesOnlyItsOwnEntries
#[test]
fn extradata_setting_a_key_replaces_only_its_own_entries() {
    let extra = vec![
        Extradata {
            key: b"_hikari_kanji_skip".to_vec(),
            value: b"0".to_vec(),
        },
        Extradata {
            key: b"_aegi_folddata".to_vec(),
            value: b"0;0;1".to_vec(),
        },
        Extradata {
            key: b"_hikari_kanji_skip".to_vec(),
            value: b"old".to_vec(),
        },
    ];
    assert_eq!(
        extradata_value(&extra, b"_hikari_kanji_skip"),
        Some(b"old".as_slice())
    );
    assert_eq!(extradata_value(&extra, b"_hikari_kara_from"), None);
    let set = vec![
        Extradata {
            key: b"_aegi_folddata".to_vec(),
            value: b"0;0;1".to_vec(),
        },
        Extradata {
            key: b"_hikari_kanji_skip".to_vec(),
            value: b"1".to_vec(),
        },
    ];
    assert_eq!(with_extradata(&extra, b"_hikari_kanji_skip", b"1"), set);
    assert_eq!(with_extradata(&set, b"_hikari_kanji_skip", b"1"), set);
    assert_eq!(
        without_extradata(&extra, b"_hikari_kanji_skip"),
        vec![Extradata {
            key: b"_aegi_folddata".to_vec(),
            value: b"0;0;1".to_vec(),
        }]
    );
}

// parity: HikariSection.OtherFormatsHaveNone
#[test]
fn hikari_section_other_formats_have_none() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\none\n";
    let loaded = load_subtitle(srt.as_bytes(), "srt").expect("loaded srt");
    let mut doc = Document::new(loaded.document);
    assert!(!doc.set_hikari_property(b"Layout", b"QUJD".to_vec()));
    assert_eq!(
        String::from_utf8(encode_subtitle(doc.parts(), SaveOptions::default())).expect("utf8"),
        srt
    );
}
