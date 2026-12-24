use hikari_hss::{
    HssBlock, HssDiagnostic, HssDiagnosticKind, HssDocument, HssId, HssSeverity, IncludeError,
    IncludeLimits, IncludeResolver, LineOrigin, LineStatus, ParseLimits, ReadOnlyReason,
    TextDirection, derive_line_seed, encode_block, encode_hss, extract_episode_from_filename,
    format_hss_number, format_hss_time, lua_seed_53, parse_hss, parse_hss_time,
    parse_hss_with_limits, resolve_includes,
};
use hikari_subtitle::{DocumentTime, SubtitleFormat, TextEncoding};
use std::collections::HashMap;
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/hss")
        .join(name)
}

fn read_fixture_lf(name: &str) -> Vec<u8> {
    let raw = std::fs::read(fixture_path(name)).unwrap();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\r' && raw.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

#[test]
fn id_validation_and_csprng_generation() {
    assert!(HssId::parse("k3m5x2qa").is_ok());
    assert!(HssId::parse("a2b3c4d5e6f7g2h3").is_ok());
    assert!(HssId::parse("short77").is_err());
    assert!(HssId::parse("toolong1234567890").is_err());
    assert!(HssId::parse("UpperBad").is_err());
    assert!(HssId::parse("bad0189a").is_err());

    let a = HssId::generate().expect("csprng id");
    let b = HssId::generate().expect("csprng id");
    assert_eq!(a.as_str().len(), HssId::GENERATED_LEN);
    assert_ne!(a, b);
}

#[test]
fn line_seed_derivation_is_deterministic_and_distinct() {
    let master = HssId::parse("q4m7d2xa").unwrap();
    let block = HssId::parse("t5k2m7qa").unwrap();
    let line_a = HssId::parse("k3m5x2qa").unwrap();
    let line_b = HssId::parse("p7d4n2ce").unwrap();

    let sa1 = derive_line_seed(&master, &block, Some(&line_a));
    let sa2 = derive_line_seed(&master, &block, Some(&line_a));
    let sb = derive_line_seed(&master, &block, Some(&line_b));
    let once = derive_line_seed(&master, &block, None);

    assert_eq!(sa1, sa2);
    assert_ne!(sa1, sb);
    assert_ne!(sa1, once);
    assert!(lua_seed_53(sa1) < (1u64 << 53));
}

#[test]
fn time_and_number_parsing_and_canonical_formatting() {
    assert_eq!(
        parse_hss_time("0", false).unwrap(),
        DocumentTime::from_microseconds(0)
    );
    assert_eq!(
        parse_hss_time("5.2", false).unwrap(),
        DocumentTime::from_microseconds(5_200_000)
    );
    assert_eq!(
        parse_hss_time("1:02.35", false).unwrap(),
        DocumentTime::from_microseconds(62_350_000)
    );
    assert_eq!(
        parse_hss_time("0:01:02.350123", false).unwrap(),
        DocumentTime::from_microseconds(62_350_123)
    );
    assert_eq!(
        parse_hss_time("-1:30.2", true).unwrap(),
        DocumentTime::from_microseconds(-90_200_000)
    );
    assert!(parse_hss_time("-1.0", false).is_err());
    assert!(parse_hss_time("1:60.0", false).is_err());
    assert!(parse_hss_time("1.1234567", false).is_err());

    assert_eq!(format_hss_time(DocumentTime::from_microseconds(0)), "0");
    assert_eq!(
        format_hss_time(DocumentTime::from_microseconds(5_200_000)),
        "5.2"
    );
    assert_eq!(
        format_hss_time(DocumentTime::from_microseconds(62_350_000)),
        "1:02.35"
    );
    assert_eq!(
        format_hss_time(DocumentTime::from_microseconds(3_600_000_000)),
        "1:00:00"
    );
    assert_eq!(
        format_hss_time(DocumentTime::from_microseconds(62_350_600)),
        "1:02.351"
    );
    assert_eq!(
        format_hss_time(DocumentTime::from_microseconds(-50_000)),
        "-0.05"
    );

    assert_eq!(format_hss_number(-0.0), "0");
    assert_eq!(format_hss_number(72.0), "72");
    assert_eq!(format_hss_number(23.976), "23.976");

    assert_eq!(
        extract_episode_from_filename("Show S01E04 1080p.mkv").as_deref(),
        Some("04")
    );
    assert_eq!(
        extract_episode_from_filename("Show - 12 [720p].ass").as_deref(),
        Some("12")
    );
    assert_eq!(
        extract_episode_from_filename("ep04_480i.mkv").as_deref(),
        Some("04")
    );
}

#[test]
fn valid_all_blocks_fixture_parses_cleanly_and_roundtrips_byte_for_byte() {
    let bytes = read_fixture_lf("valid-all-blocks.hss");
    let parsed = parse_hss(&bytes);
    assert!(
        parsed.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        parsed.diagnostics
    );
    assert!(!parsed.document.is_read_only());
    assert!(parsed.document.can_compile());
    assert_eq!(parsed.document.encoding, TextEncoding::Utf8);
    assert_eq!(parsed.document.header.playres, Some((1920, 1080)));
    assert_eq!(parsed.document.header.includes.len(), 2);
    assert!(matches!(
        parsed.document.blocks.last(),
        Some(HssBlock::Comment(c)) if c.lines == vec!["# Trailing comment at EOF."]
    ));

    let encoded = encode_hss(&parsed.document);
    assert_eq!(encoded, bytes);

    let line = match parsed
        .document
        .block_by_id(&HssId::parse("p7d4n2ce").unwrap())
        .unwrap()
    {
        HssBlock::Line(l) => l,
        other => panic!("expected Line, got {other:?}"),
    };
    assert_eq!(line.status, Some(LineStatus::Translated));
    assert_eq!(line.origin, Some(LineOrigin::AiTranslated));
    assert_eq!(line.speaker.as_deref(), Some("Hana Sato"));
    assert!(line.forced && line.bookmark);
    assert_eq!(line.meta.x_items.len(), 1);

    let style = parsed
        .document
        .blocks
        .iter()
        .find_map(|b| match b {
            HssBlock::Style(s) => Some(s),
            _ => None,
        })
        .unwrap();
    assert_eq!(style.direction, TextDirection::Rtl);
    assert!(style.vertical);

    let (parts, id_map) = parsed.document.to_subtitle_parts();
    assert_eq!(parts.format, SubtitleFormat::Ass);
    assert_eq!(id_map.len(), 3);
    assert_eq!(parts.lines().count(), 3);
}

#[test]
fn handwritten_file_preserves_unchanged_blocks_and_canonicalizes_edited_ones() {
    let raw = read_fixture_lf("roundtrip-handwritten.hss");
    let canonical_expected = read_fixture_lf("roundtrip-handwritten.canonical.hss");

    let mut with_bom_crlf = vec![0xEF, 0xBB, 0xBF];
    for &b in &raw {
        if b == b'\n' {
            with_bom_crlf.push(b'\r');
        }
        with_bom_crlf.push(b);
    }

    let mut parsed = parse_hss(&with_bom_crlf);
    assert_eq!(parsed.document.encoding, TextEncoding::Utf8WithBom);
    assert!(parsed.diagnostics.is_empty());

    let unchanged_save = encode_hss(&parsed.document);
    assert_eq!(unchanged_save, raw);

    parsed.document.header.meta.edited = true;
    for i in 0..parsed.document.blocks.len() {
        parsed.document.mark_block_edited(i);
    }
    let canonical_save = encode_hss(&parsed.document);
    assert_eq!(canonical_save, canonical_expected);
}

#[test]
fn editing_one_block_leaves_other_blocks_byte_identical() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\n\n@k3m5x2qa 0:01:02.350 0:01:04.800\nlayer: 0\nstyle: Default\n> First\n\n@p7d4n2ce 0:02:00.000 0:02:03.000\nlayer: 0\nstyle: Default\n> Second\n";
    let mut parsed = parse_hss(src);
    assert!(parsed.diagnostics.is_empty());

    if let HssBlock::Line(line) = &mut parsed.document.blocks[1] {
        line.text = "Edited".to_owned();
        line.meta.edited = true;
    }
    let out = String::from_utf8(encode_hss(&parsed.document)).unwrap();
    assert!(out.contains("@k3m5x2qa 0:01:02.350 0:01:04.800\nlayer: 0\nstyle: Default\n> First\n"));
    assert!(out.contains("@p7d4n2ce 2:00 2:03\nstyle: Default\n> Edited\n"));
}

#[test]
fn unknown_fields_flags_x_keys_and_unknown_blocks_survive_roundtrip() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\nx-tool-ver: 7\nfuture-header: hello\n\n[future-kind f2a3b4c5] Extra\nfoo: bar\n\n@k3m5x2qa 1 2\nstyle: Default\nx-my-flag\nx-my-note: keep me\nfuture-flag\nfuture-key: value\n> Text\n";
    let mut parsed = parse_hss(src);
    assert!(!parsed.document.is_read_only());
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::UnknownBlockKind { .. }))
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::UnknownField { .. }))
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::UnknownFlag { .. }))
    );

    assert_eq!(encode_hss(&parsed.document), src);

    parsed.document.mark_block_edited(1);
    let reencoded = String::from_utf8(encode_hss(&parsed.document)).unwrap();
    assert!(reencoded.contains("x-my-flag\n"));
    assert!(reencoded.contains("x-my-note: keep me\n"));
    assert!(reencoded.contains("future-flag\n"));
    assert!(reencoded.contains("future-key: value\n"));
}

#[test]
fn read_only_reasons_for_version_engine_requires_text_format_and_conflicts() {
    let v2 = parse_hss(b"HikariSub Source 2\nseed: a2b3c4d5\n");
    assert!(
        v2.document
            .read_only
            .contains(&ReadOnlyReason::HigherVersion(2))
    );
    assert!(!v2.document.can_compile());

    let eng = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\nengine: 2\n");
    assert!(
        eng.document
            .read_only
            .contains(&ReadOnlyReason::HigherEngine(2))
    );

    let req = parse_hss(b"HikariSub Source 1\nrequires: ruby-layout\nseed: a2b3c4d5\n");
    assert!(
        req.document
            .read_only
            .contains(&ReadOnlyReason::UnknownRequiredFeature(
                "ruby-layout".to_owned()
            ))
    );

    let tf = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\n\n@k3m5x2qa 1 2\nstyle: Default\ntext-format: rich2\n> hi\n");
    assert!(
        tf.document
            .read_only
            .contains(&ReadOnlyReason::UnsupportedTextFormat("rich2".to_owned()))
    );

    let conflict = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\n\n<<<<<<< HEAD\n@k3m5x2qa 1 2\nstyle: Default\n> A\n=======\n@k3m5x2qa 1 2\nstyle: Default\n> B\n>>>>>>> branch\n");
    assert!(
        conflict
            .document
            .read_only
            .contains(&ReadOnlyReason::GitConflictMarkers)
    );
}

#[test]
fn duplicate_ids_rekey_second_block_and_dangling_refs_and_q918_diagnose() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\n\n@k3m5x2qa 1 2\nstyle: Default\ngroup: zzzzzzzz\n> First\n\n@k3m5x2qa 2 3\nstyle: Default\n> Second\n\n[effect e2a3b4c5] gradient\nsource: k3m5x2qa\nmode: rect\n\n[effect e3a3b4c5] frames\nsource: k3m5x2qa\nanimations: bake\n";
    let parsed = parse_hss(src);
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::DuplicateId { .. }))
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::DanglingReference { .. }))
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::DuplicateGeneratorForLine { .. }))
    );

    let ids: Vec<_> = parsed
        .document
        .lines_with_ids()
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0].as_str(), "k3m5x2qa");
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn comments_attach_to_fields_and_blocks_and_standalone_comments_stay_in_place() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\n\n# Standalone\n\n# Above block\n@k3m5x2qa 1 2\nstyle: Default\n# Above actor\nactor: Hana\n> Hi\n";
    let mut parsed = parse_hss(src);
    assert!(parsed.diagnostics.is_empty());
    assert_eq!(parsed.document.blocks.len(), 2);
    assert!(matches!(parsed.document.blocks[0], HssBlock::Comment(_)));
    let block_bytes = encode_block(&parsed.document.blocks[1]);
    assert_eq!(
        String::from_utf8(block_bytes).unwrap(),
        "# Above block\n@k3m5x2qa 1 2\nstyle: Default\n# Above actor\nactor: Hana\n> Hi\n"
    );

    parsed.document.mark_block_edited(1);
    assert_eq!(encode_hss(&parsed.document), src);
}

#[test]
fn parse_limits_reject_oversized_input() {
    let limits = ParseLimits {
        max_input_bytes: 16,
        ..ParseLimits::default()
    };
    let parsed = parse_hss_with_limits(b"HikariSub Source 1\nseed: a2b3c4d5\n", limits);
    assert!(parsed.document.is_read_only());
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::InputTooLarge { .. }))
    );
}

struct MemoryIncludes(HashMap<String, Vec<u8>>);

impl IncludeResolver for MemoryIncludes {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        self.0
            .get(rel_path)
            .cloned()
            .ok_or_else(|| IncludeError::NotFound(rel_path.to_owned()))
    }
}

#[test]
fn include_resolution_handles_offsets_style_overrides_chapters_mux_cycles_and_collisions() {
    let mut files = HashMap::new();
    files.insert(
        "shared/styles.hss".to_owned(),
        b"HikariSub Source 1\nseed: b2b3c4d5\nplayres: 1280 720\n\n[style Default]\nfont: 48 Old Font\n\n[style Shared]\nfont: 50 Shared Font\n\n[chapter c2a3b4c5] 10\nname: Dropped\n\n[mux]\nsource: base.mkv\noutput: base/{video}.mkv\n\n[mux-track source audio ja]\nname: Base JP\ndefault: yes\n".to_vec(),
    );
    files.insert(
        "songs/op.hss".to_owned(),
        b"HikariSub Source 1\nseed: c2b3c4d5\n\n@o2a3b4c5 5 10\nstyle: Shared\n> OP line\n"
            .to_vec(),
    );
    let main_src = b"HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\ninclude: shared/styles.hss\ninclude: songs/op.hss 1:30\n\n[style Default]\nfont: 72 Main Font\n\n@m2a3b4c5 1 2\nstyle: Default\n> Main line\n\n[mux]\noutput: ep/{video}.mkv\n\n[mux-track source audio ja]\nname: Override JP\n";

    let main_doc = parse_hss(main_src).document;
    let resolver = MemoryIncludes(files);
    let resolved =
        resolve_includes(&main_doc, "ep01.hss", &resolver, IncludeLimits::default()).unwrap();

    assert_eq!(resolved.styles.len(), 2);
    assert_eq!(resolved.styles[0].name, "Default");
    assert_eq!(resolved.styles[0].font_name, "Main Font");
    assert_eq!(resolved.styles[1].name, "Shared");

    let line_ids: Vec<&str> = resolved
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Line(l) => Some(l.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(line_ids, vec!["o2a3b4c5", "m2a3b4c5"]);

    let op_line = match &resolved.blocks[0] {
        HssBlock::Line(l) => l,
        _ => panic!("expected included OP line first"),
    };
    assert_eq!(op_line.start, DocumentTime::from_microseconds(95_000_000));
    assert_eq!(op_line.end, DocumentTime::from_microseconds(100_000_000));

    assert!(
        resolved
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::IncludePlayResMismatch { .. }))
    );
    assert!(
        resolved
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::IncludeChaptersDropped { .. }))
    );

    let mux = resolved.mux.unwrap();
    assert_eq!(mux.source.as_deref(), Some("shared/base.mkv"));
    assert_eq!(mux.output.as_deref(), Some("ep/{video}.mkv"));
    assert_eq!(resolved.mux_tracks[0].name.as_deref(), Some("Override JP"));
    assert_eq!(resolved.mux_tracks[0].default, Some(true));

    let mut cyclic = HashMap::new();
    cyclic.insert(
        "a.hss".to_owned(),
        b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: b.hss\n".to_vec(),
    );
    cyclic.insert(
        "b.hss".to_owned(),
        b"HikariSub Source 1\nseed: b2b3c4d5\ninclude: a.hss\n".to_vec(),
    );
    let cyc_doc = parse_hss(cyclic.get("a.hss").unwrap()).document;
    assert!(matches!(
        resolve_includes(
            &cyc_doc,
            "a.hss",
            &MemoryIncludes(cyclic),
            IncludeLimits::default()
        ),
        Err(IncludeError::Cycle(_))
    ));

    let mut dup = HashMap::new();
    dup.insert(
        "other.hss".to_owned(),
        b"HikariSub Source 1\nseed: b2b3c4d5\n\n@k3m5x2qa 1 2\nstyle: Default\n> Other\n".to_vec(),
    );
    let root_dup = parse_hss(
        b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: other.hss\n\n@k3m5x2qa 1 2\nstyle: Default\n> Root\n",
    )
    .document;
    assert!(matches!(
        resolve_includes(
            &root_dup,
            "root.hss",
            &MemoryIncludes(dup),
            IncludeLimits::default()
        ),
        Err(IncludeError::DuplicateId { .. })
    ));

    let abs_doc = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: /etc/passwd\n").document;
    assert!(matches!(
        resolve_includes(
            &abs_doc,
            "root.hss",
            &MemoryIncludes(HashMap::new()),
            IncludeLimits::default()
        ),
        Err(IncludeError::AbsolutePathNotAllowed(_))
    ));
}

#[test]
fn empty_new_document_encodes_and_reparses() {
    let seed = HssId::generate().unwrap();
    let doc = HssDocument::new(seed.clone());
    let bytes = encode_hss(&doc);
    let reparsed = parse_hss(&bytes);
    assert!(reparsed.diagnostics.is_empty());
    assert_eq!(reparsed.document.header.seed.as_ref(), Some(&seed));
}

#[test]
fn invalid_syntax_fixture_reports_exact_positions_and_marks_read_only() {
    let bytes = std::fs::read(fixture_path("invalid-syntax.hss")).unwrap();
    let parsed = parse_hss(&bytes);
    assert!(parsed.document.is_read_only());
    assert!(
        parsed
            .document
            .read_only
            .contains(&ReadOnlyReason::ParseErrors)
    );

    let has = |pred: &dyn Fn(&HssDiagnostic) -> bool| parsed.diagnostics.iter().any(pred);
    assert!(has(&|d| {
        matches!(&d.kind, HssDiagnosticKind::HeaderFlagNotAllowed { key } if key == "flag-not-allowed")
            && d.pos.line == 3
            && d.pos.column == 1
    }));
    assert!(has(&|d| {
        matches!(&d.kind, HssDiagnosticKind::HeaderBodyNotAllowed { key } if key == "body-not-allowed")
            && d.pos.line == 4
            && d.pos.column == 1
    }));
    assert!(has(&|d| {
        matches!(&d.kind, HssDiagnosticKind::InvalidId { raw } if raw == "bad0189x")
            && d.pos.line == 7
            && d.pos.column == 2
    }));
    assert!(has(&|d| {
        matches!(&d.kind, HssDiagnosticKind::NegativeTimeNotAllowed { raw } if raw == "-1:00")
            && d.pos.line == 7
    }));
    assert!(has(&|d| {
        matches!(d.kind, HssDiagnosticKind::LineMultipleText) && d.pos.line == 10
    }));
    assert!(has(&|d| {
        matches!(&d.kind, HssDiagnosticKind::InvalidTime { raw } if raw == "1:65")
            && d.pos.line == 12
    }));
    assert!(has(&|d| {
        matches!(d.kind, HssDiagnosticKind::LineMissingText) && d.pos.line == 12
    }));

    let bad_utf8 = parse_hss(&[0xff, 0xfe]);
    assert!(
        bad_utf8
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::InvalidUtf8))
    );
    assert!(bad_utf8.document.is_read_only());

    let missing_hdr = parse_hss(b"@a2b3c4d5 1 2\n> hi\n");
    assert!(
        missing_hdr
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::MissingHeader))
    );
}

#[test]
fn bodies_preserve_internal_empty_lines_and_end_before_trailing_empty_line() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\n\n[template t2a3b4c5]\nclass: line\nbody:\n  local x = 1\n\n  return x\n\n@k3m5x2qa 1 2\nstyle: Default\n> After template\n";
    let mut parsed = parse_hss(src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.document.blocks.len(), 2);
    match &parsed.document.blocks[0] {
        HssBlock::Template(t) => {
            assert_eq!(t.body, vec!["local x = 1", "", "return x"]);
        }
        other => panic!("expected template, got {other:?}"),
    }
    parsed.document.mark_block_edited(0);
    assert_eq!(encode_hss(&parsed.document), src);
}

#[test]
fn only_chapters_whose_parents_never_end_are_reported() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\n\n[chapter a2a2a2a2] 1\nname: Loop\nparent: b2b2b2b2\n\n[chapter b2b2b2b2] 2\nname: Loop\nparent: a2a2a2a2\n\n[chapter c2c2c2c2] 3\nname: Under the loop\nparent: a2a2a2a2\n\n[chapter d2d2d2d2] 4\nname: Itself\nparent: d2d2d2d2\n\n[chapter e2e2e2e2] 5\nname: Top\n\n[chapter f2f2f2f2] 6\nname: Nested\nparent: e2e2e2e2\n\n[chapter g2g2g2g2] 7\nname: Nested twice\nparent: f2f2f2f2\n";
    let parsed = parse_hss(src);
    let mut reported: Vec<_> = parsed
        .diagnostics
        .iter()
        .filter_map(|d| match &d.kind {
            HssDiagnosticKind::ChapterParentCycle { chapter_id } => Some(chapter_id.as_str()),
            _ => None,
        })
        .collect();
    reported.sort_unstable();
    assert_eq!(reported, ["a2a2a2a2", "b2b2b2b2", "c2c2c2c2", "d2d2d2d2"]);
}

#[test]
fn duplicate_keys_keep_first_value_and_warn() {
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\ntitle: First Title\ntitle: Second Title\n\n@k3m5x2qa 1 2\nstyle: Default\nactor: Hana\nactor: Ren\n> Hi\n";
    let parsed = parse_hss(src);
    assert_eq!(parsed.document.header.title.as_deref(), Some("First Title"));
    match &parsed.document.blocks[0] {
        HssBlock::Line(l) => assert_eq!(l.actor, "Hana"),
        other => panic!("expected line, got {other:?}"),
    }
    let dup_keys: Vec<_> = parsed
        .diagnostics
        .iter()
        .filter_map(|d| match &d.kind {
            HssDiagnosticKind::RepeatedKey { key } => Some((key.as_str(), d.pos.line)),
            _ => None,
        })
        .collect();
    assert_eq!(dup_keys, vec![("title", 4), ("actor", 9)]);
}

#[test]
fn each_chapter_of_an_ordered_edition_needs_an_end() {
    let src =
        b"HikariSub Source 1\n\n[edition e2a3b4c5]\n\n[edition e3a3b4c5]\ndefault\nordered\n\n\
        [chapter c2a3b4c5] 0\nend: 1:00\n\n\
        [chapter c3a3b4c5] 1:00\n\n\
        [chapter c4a3b4c5] 0:10\nparent: c2a3b4c5\n\n\
        [chapter c5a3b4c5] 0:10\nparent: e2a3b4c5\n";
    let parsed = parse_hss(src);
    let kinds = parsed.diagnostics.iter().map(|found| &found.kind);
    let without_end: Vec<&str> = kinds
        .filter_map(|kind| match kind {
            HssDiagnosticKind::ChapterWithoutEndInOrderedEdition { chapter_id } => {
                Some(chapter_id.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(without_end, ["c3a3b4c5", "c4a3b4c5"]);
    assert!(!parsed.document.is_read_only());
}

#[test]
fn validation_checks_chapter_cycles_invalid_parents_duplicate_styles_plugins_editions_and_karaoke()
{
    let src = b"HikariSub Source 1\nseed: a2b3c4d5\n\n[style Default]\nfont: 48 Sans\n\n[style Default]\nfont: 50 Other\n\n[edition e2a3b4c5]\ndefault\n\n[edition e3a3b4c5]\ndefault\n\n[chapter c2a3b4c5] 0\nparent: c3a3b4c5\nname: A\n\n[chapter c3a3b4c5] 10\nparent: c2a3b4c5\nname: B\n\n[chapter c4a3b4c5] 20\nparent: zzzzzzzz\nname: Orphan\n\n[plugin org.example.a]\nver: 1\n\n[plugin org.example.a]\nver: 2\n\n[karaoke k2a3b4c5] 10 12\nstyle: Default\n# before syl 1\n~ 50 a\n# before break\n/\n~ 30 b\n~ 250 c\n";
    let mut parsed = parse_hss(src);
    assert!(parsed.diagnostics.iter().any(
        |d| matches!(&d.kind, HssDiagnosticKind::DuplicateStyle { name } if name == "Default")
            && d.pos.line == 7
    ));
    assert!(
        parsed.diagnostics.iter().any(|d| matches!(
            d.kind,
            HssDiagnosticKind::DuplicateDefaultEdition
        ) && d.pos.line == 13)
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::ChapterParentCycle { .. }))
    );
    assert!(parsed.diagnostics.iter().any(|d| matches!(
        d.kind,
        HssDiagnosticKind::InvalidChapterParent { .. }
    ) && d.pos.line == 24));
    assert!(parsed.diagnostics.iter().any(|d| matches!(&d.kind, HssDiagnosticKind::DuplicatePlugin { plugin_id } if plugin_id == "org.example.a") && d.pos.line == 31));
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::SyllableOrderDecreasing))
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind, HssDiagnosticKind::SyllablePastBlockEnd))
    );

    let kara_idx = parsed.document.blocks.len() - 1;
    parsed.document.mark_block_edited(kara_idx);
    let reencoded = String::from_utf8(encode_hss(&parsed.document)).unwrap();
    assert!(reencoded.contains("# before syl 1\n~ 50 a\n# before break\n/\n"));
}

#[test]
fn unicode_is_not_normalized_per_q987() {
    let nfc = "Caf\u{00E9}";
    let nfd = "Cafe\u{0301}";
    assert_ne!(nfc, nfd);
    let src = format!(
        "HikariSub Source 1\nseed: a2b3c4d5\n\n[style {nfc}]\nfont: 48 Sans\n\n[style {nfd}]\nfont: 52 Sans\n"
    );
    let mut parsed = parse_hss(src.as_bytes());
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    parsed.document.mark_block_edited(0);
    parsed.document.mark_block_edited(1);
    let out = String::from_utf8(encode_hss(&parsed.document)).unwrap();
    assert!(out.contains(&format!("[style {nfc}]\n")));
    assert!(out.contains(&format!("[style {nfd}]\n")));
}

#[test]
fn include_limits_and_windows_absolute_paths_are_enforced() {
    fn assert_send_sync<T: Send + Sync + ?Sized>() {}
    assert_send_sync::<dyn IncludeResolver>();

    let win_drive =
        parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: C:\\secret.hss\n").document;
    assert!(matches!(
        resolve_includes(
            &win_drive,
            "root.hss",
            &MemoryIncludes(HashMap::new()),
            IncludeLimits::default()
        ),
        Err(IncludeError::AbsolutePathNotAllowed(_))
    ));

    let win_unc =
        parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: \\\\host\\share\\a.hss\n")
            .document;
    assert!(matches!(
        resolve_includes(
            &win_unc,
            "root.hss",
            &MemoryIncludes(HashMap::new()),
            IncludeLimits::default()
        ),
        Err(IncludeError::AbsolutePathNotAllowed(_))
    ));

    let nul_path =
        parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: sub/bad\0.hss\n").document;
    assert!(matches!(
        resolve_includes(
            &nul_path,
            "root.hss",
            &MemoryIncludes(HashMap::new()),
            IncludeLimits::default()
        ),
        Err(IncludeError::InvalidPath(_))
    ));

    let mut win_rel = HashMap::new();
    win_rel.insert(
        "shared/styles.hss".to_owned(),
        b"HikariSub Source 1\nseed: b2b3c4d5\n\n[style Shared]\nfont: 48 Sans\n".to_vec(),
    );
    let win_rel_doc =
        parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: ..\\shared\\styles.hss\n")
            .document;
    let resolved_win = resolve_includes(
        &win_rel_doc,
        "eps\\ep01.hss",
        &MemoryIncludes(win_rel),
        IncludeLimits::default(),
    )
    .unwrap();
    assert_eq!(resolved_win.styles.len(), 1);
    assert_eq!(resolved_win.styles[0].name, "Shared");

    let mut deep = HashMap::new();
    deep.insert(
        "b.hss".to_owned(),
        b"HikariSub Source 1\nseed: b2b3c4d5\ninclude: c.hss\n".to_vec(),
    );
    deep.insert(
        "c.hss".to_owned(),
        b"HikariSub Source 1\nseed: c2b3c4d5\n".to_vec(),
    );
    let root = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: b.hss\n").document;

    let depth_lim = IncludeLimits {
        max_depth: 1,
        ..IncludeLimits::default()
    };
    assert!(matches!(
        resolve_includes(&root, "a.hss", &MemoryIncludes(deep.clone()), depth_lim),
        Err(IncludeError::DepthLimitExceeded { limit: 1, .. })
    ));

    let file_lim = IncludeLimits {
        max_files: 1,
        ..IncludeLimits::default()
    };
    assert!(matches!(
        resolve_includes(&root, "a.hss", &MemoryIncludes(deep.clone()), file_lim),
        Err(IncludeError::FileLimitExceeded { limit: 1 })
    ));

    let byte_lim = IncludeLimits {
        max_total_bytes: 10,
        ..IncludeLimits::default()
    };
    assert!(matches!(
        resolve_includes(&root, "a.hss", &MemoryIncludes(deep), byte_lim),
        Err(IncludeError::ByteLimitExceeded { limit: 10 })
    ));
}

#[test]
fn subtitle_parts_projection_and_vcs_id_index() {
    let bytes = std::fs::read(fixture_path("valid-all-blocks.hss")).unwrap();
    let doc = parse_hss(&bytes).document;
    let (parts, id_map) = doc.to_subtitle_parts();
    assert_eq!(parts.script_info(b"Title"), Some(b"Episode 4".as_slice()));
    let styles: Vec<_> = parts
        .sections
        .iter()
        .flat_map(|s| s.records.iter())
        .filter_map(|r| match r {
            hikari_subtitle::Record::Style(st) => Some(st.name.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(styles, vec![b"Default".as_slice()]);
    let lines: Vec<_> = parts.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(id_map.len(), 3);
    assert_eq!(lines[0].actor.as_slice(), b"");
    assert_eq!(lines[1].actor.as_slice(), b"Hana");
    assert!(!lines[0].comment);
    assert!(lines[2].comment);
    assert_eq!(id_map[0].1.as_str(), "k3m5x2qa");

    let index = doc.id_index();
    let line_id = HssId::parse("k3m5x2qa").unwrap();
    assert!(index.contains_key(&line_id));
    assert!(matches!(doc.block_by_id(&line_id), Some(HssBlock::Line(_))));
}

#[test]
fn roundtrip_idempotence_for_comment_and_header_edge_cases() {
    let cases: &[&[u8]] = &[
        b"HikariSub Source 1\nseed: a2b3c4d5\n# header trailing comment",
        b"HikariSub Source 1\nseed: a2b3c4d5\n\n# eof comment\n",
        b"HikariSub Source 1\nseed: a2b3c4d5\n\n# eof comment\n\n",
        b"HikariSub Source 1\nseed: a2b3c4d5\n\nplayres: 1920 1080\n\n[style Default]\nfont: 48 Sans\n",
        b"HikariSub Source 1\r\nseed: a2b3c4d5\r\n\r\n@k3m5x2qa 1 2\r\nstyle: Default\r\n> CRLF no trailing nl",
        b"HikariSub Source 1\nseed: a2b3c4d5\n\n# rc-\r\r\r",
        b"HikariSub Source 1\r\nseed: a2b3c4d5\r\ntitle: rc-\r\r\r\n\r\n# rc-\r\r\r\n",
        b"HikariSub Source 1\nseed: a2b3c4d5\n\n@k3m5x2qa 1 2\nstyle: Default\n# mid\r\r\n> bare\rcr line\r\r\r",
    ];
    for case in cases {
        let parsed = parse_hss(case);
        assert!(
            !parsed.document.is_read_only(),
            "unexpected read-only on {:?}",
            std::str::from_utf8(case)
        );
        let encoded = encode_hss(&parsed.document);
        assert!(
            !encoded.windows(2).any(|w| w == b"\r\n"),
            "encoded output synthesized CRLF on {:?}",
            std::str::from_utf8(case)
        );
        let reparsed = parse_hss(&encoded);
        assert_eq!(parsed.document.blocks.len(), reparsed.document.blocks.len());
        assert_eq!(encoded, encode_hss(&reparsed.document));
    }

    let mut edited = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\n\n# rc-\r\r\r").document;
    if let Some(HssBlock::Comment(comment)) = edited.blocks.first_mut() {
        comment.edited = true;
    }
    let canonical = encode_hss(&edited);
    assert!(!canonical.windows(2).any(|w| w == b"\r\n"));
    let reparsed = parse_hss(&canonical);
    assert_eq!(canonical, encode_hss(&reparsed.document));
}

#[test]
fn change_blocks_are_read_and_written_with_every_field() {
    let bytes = read_fixture_lf("change-blocks.hss");
    let parsed = parse_hss(&bytes);
    assert_eq!(parsed.diagnostics, []);
    let file = String::from_utf8(bytes).unwrap();
    let from_first_change = file.find("[change ").unwrap();
    let changes = parsed.document.blocks.iter();
    let changes = changes.filter(|block| matches!(block, HssBlock::Change(_)));
    let written: Vec<String> = changes
        .map(|block| String::from_utf8(encode_block(block)).unwrap())
        .collect();
    assert_eq!(written.join("\n"), file[from_first_change..]);
}

#[test]
fn an_incomplete_change_block_is_an_error_at_its_place() {
    let parsed = parse_hss(&std::fs::read(fixture_path("invalid-change.hss")).unwrap());
    let found: Vec<(usize, HssDiagnosticKind)> = parsed
        .diagnostics
        .into_iter()
        .filter(|found| found.severity == HssSeverity::Error)
        .map(|found| (found.pos.line, found.kind))
        .collect();
    let missing = |key: &str| HssDiagnosticKind::MissingRequiredField {
        key: key.to_owned(),
    };
    let invalid = |key: &str, raw: &str| HssDiagnosticKind::InvalidFieldValue {
        key: key.to_owned(),
        raw: raw.to_owned(),
    };
    let expected = [
        (14, missing("by")),
        (16, invalid("at", "3 frame")),
        (14, missing("was-layer")),
        (18, invalid("comment", "maybe")),
        (23, invalid("source-times", "1:20")),
        (20, missing(">")),
        (31, HssDiagnosticKind::LineTextNotLast),
    ];
    assert_eq!(found, expected);
}
