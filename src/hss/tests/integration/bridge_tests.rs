use hikari_ass::load_ass;
use hikari_hss::{
    CompileOptions, HssBlock, HssDocumentSubtitleExt, HssId, KaraokeSources,
    KaraokeSourcesSubtitleExt, LineStatus, NoopGeneratorProvider, TemplateBlock,
    TemplateBlockSubtitleExt, TemplaterKind, ass_event_to_line, compile_to_ass,
    generated_ass_line_from_line, line_to_ass_event, parse_hss,
};
use hikari_subtitle::{
    DocumentTime, Extradata, GroupMarker, IntField, Line, LineDetails, LineFields, LineId,
    LineVisibility, Record, SourceSpan, SubtitleFormat, TimeField,
};
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/hss")
        .join(name)
}

#[test]
fn subtitle_parts_and_ass_compile_bridge_preserve_hss_data() {
    let bytes = std::fs::read(fixture_path("valid-all-blocks.hss")).unwrap();
    let doc = parse_hss(&bytes).document;
    let (parts, id_map) = doc.to_subtitle_parts();
    assert_eq!(parts.format, SubtitleFormat::Ass);
    assert_eq!(parts.script_info(b"Title"), Some(b"Episode 4".as_slice()));
    let styles: Vec<_> = parts
        .sections
        .iter()
        .flat_map(|s| s.records.iter())
        .filter_map(|r| match r {
            Record::Style(st) => Some(st.name.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(styles, vec![b"Default".as_slice()]);
    let lines: Vec<_> = parts.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(id_map.len(), 3);
    assert_eq!(lines[1].actor.as_slice(), b"Hana");
    assert!(!lines[0].comment);
    assert!(lines[2].comment);
    assert_eq!(id_map[0].1.as_str(), "k3m5x2qa");

    let generated = generated_ass_line_from_line(lines[1]);
    assert_eq!(generated.actor, "Hana");
    assert_eq!(generated.style, "Default");

    let basic = std::fs::read(fixture_path("compile-basic.hss")).unwrap();
    let parsed = parse_hss(&basic);
    let compiled = compile_to_ass(
        &parsed.document,
        None,
        &NoopGeneratorProvider,
        &CompileOptions::default(),
    )
    .unwrap();
    let loaded = load_ass(&compiled.ass_bytes);
    assert_eq!(loaded.document.lines().count(), compiled.sources.len());
}

#[test]
fn template_and_karaoke_subtitle_extensions_roundtrip() {
    let text = "HikariSub Source 1\n\n\
        [template t5k2m7qa]\ntemplater: karaok\nclass: line\nname: glow\nstyle: Romaji\n\
        style: English\nactor: Ichika\nif: fgchar\nloop: 2\nseed: k7d4n2ce\nbody:\n  {\\an5}\n  $x\n";
    let HssBlock::Template(mut template) = parse_hss(text.as_bytes()).document.blocks.remove(0)
    else {
        panic!("expected template block");
    };
    let mut lines: Vec<Line> = template.aegisub_subtitle_lines();
    assert_eq!(lines.len(), 2);
    assert!(TemplateBlock::is_aegisub_subtitle_line(&lines[0].view()));

    lines[1].style = b"Kanji".into();
    template.set_aegisub_subtitle_line(1, &lines[1]);
    assert_eq!(template.styles, ["Romaji", "Kanji"]);

    let rebuilt = TemplateBlock::from_aegisub_subtitle_line(
        HssId::parse("t5k2m7qa").unwrap(),
        &lines[0].view(),
        TemplaterKind::Karaok,
    );
    assert_eq!(rebuilt.styles, ["Romaji"]);

    let sources = KaraokeSources::of_subtitle_lines(lines.iter().map(LineFields::view));
    assert!(sources.selects_line(&lines[0].view()));
}

#[test]
fn line_and_ass_event_bridge_roundtrips_all_shared_fields() {
    let mut original = Line {
        id: LineId(42),
        comment: true,
        layer: IntField::canonical(7),
        start: TimeField::empty(DocumentTime::from_microseconds(1_250_000)),
        end: TimeField::empty(DocumentTime::from_microseconds(4_750_000)),
        style: b"Sign".into(),
        actor: b"Hana".to_vec(),
        bookmark: true,
        visibility: LineVisibility::Hidden,
        group: GroupMarker::Closed,
        margin_left: IntField::canonical(12),
        margin_right: IntField::canonical(34),
        margin_vertical: IntField::canonical(56),
        effect: b"fx".to_vec(),
        text: b"Original text".to_vec(),
        unconfirmed: true,
        unparsed: true,
        span: SourceSpan {
            offset: 100,
            length: 48,
            terminator_length: 2,
        },
        edited: true,
        inserted: true,
        details: LineDetails {
            speaker: Some("Hana".to_owned()),
            status: Some(LineStatus::Checked),
            forced: true,
            sound: true,
        }
        .into(),
        ..Line::default()
    };
    original.set_outer_groups(vec![GroupMarker::Opened, GroupMarker::Closed]);
    original.set_extradata_ids(vec![3, 9]);
    original.set_generated_from(LineId(11));
    original.set_original_span(Some(SourceSpan {
        offset: 50,
        length: 40,
        terminator_length: 1,
    }));
    original.set_translation(b"Translated text".to_vec());
    original.set_extra(vec![Extradata {
        key: b"custom".to_vec(),
        value: b"val".to_vec(),
    }]);

    let event = line_to_ass_event(&original);
    assert_eq!(event.id, 42);
    assert_eq!(
        event.outer_groups,
        [GroupMarker::Opened, GroupMarker::Closed]
    );
    assert_eq!(event.extradata_ids, [3, 9]);
    assert!(event.unconfirmed);
    assert_eq!(event.generated_from, 11);
    assert_eq!(event.original_span, original.original_span());
    assert!(event.unparsed);

    let roundtripped = ass_event_to_line(&event, original.id);
    assert_eq!(roundtripped, original);
}
