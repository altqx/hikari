use hikari_ass::load_ass;
use hikari_hss::{
    AssExtraDataEntry, AttachmentKind, CompileError, CompileOptions, CompiledAssReadBack,
    EFFECT_FROM_KEY, EffectBlock, GeneratedAssLine, GeneratorContext, GeneratorProvider,
    GraphBlock, HssBlock, HssDiagnosticKind, HssId, ImportOptions, IncludeError, IncludeResolver,
    KaraokeBlock, KaraokeTag, MotionBlock, NoopGeneratorProvider, NoteKind, SOURCE_STAMP_KEY,
    TemplateBlock, TemplaterKind, ass_uu_decode, ass_uu_encode, compile_to_ass, derive_line_seed,
    encode_hss, has_changed_generated_lines, import_ass, lua_seed_53, parse_hss,
    verify_compiled_ass,
};
use hikari_subtitle::{DocumentTime, Extradata, Line, LineFields, Record, SectionKind};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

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

struct MemoryIncludes(HashMap<String, Vec<u8>>);

impl IncludeResolver for MemoryIncludes {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        self.0
            .get(rel_path)
            .cloned()
            .ok_or_else(|| IncludeError::NotFound(rel_path.to_owned()))
    }
}

struct RecordingGenerator {
    seen_seeds: Mutex<Vec<(String, u64, u64)>>,
}

impl RecordingGenerator {
    fn new() -> Self {
        Self {
            seen_seeds: Mutex::new(Vec::new()),
        }
    }
}

impl GeneratorProvider for RecordingGenerator {
    fn run_templates(
        &self,
        templates: &[&TemplateBlock],
        karaoke: &KaraokeBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let seed = derive_line_seed(
            &ctx.block_seed(templates[0].seed.as_ref()),
            &templates[0].id,
            Some(&karaoke.id),
        );
        self.seen_seeds.lock().unwrap().push((
            format!("template:{}:{}", templates[0].id, karaoke.id),
            seed,
            lua_seed_53(seed),
        ));
        Ok(Some(vec![GeneratedAssLine {
            comment: false,
            layer: 5,
            start: karaoke.start,
            end: karaoke.end,
            style: karaoke.style.clone(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: "fx".to_owned(),
            text: "Generated karaoke".to_owned(),
            extradata: Vec::new(),
            place: None,
        }]))
    }

    fn run_graph(
        &self,
        graph: &GraphBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let src_id = source.id().unwrap();
        self.seen_seeds.lock().unwrap().push((
            format!("graph:{}:{src_id}", graph.id),
            ctx.derived_seed,
            ctx.lua_seed_53,
        ));
        Ok(Some(vec![GeneratedAssLine {
            comment: false,
            layer: 2,
            start: DocumentTime::from_microseconds(1_000_000),
            end: DocumentTime::from_microseconds(2_000_000),
            style: graph.style.clone().unwrap_or_else(|| "Default".to_owned()),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: format!("fx {}", graph.name),
            text: "Generated graph".to_owned(),
            extradata: Vec::new(),
            place: None,
        }]))
    }

    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let src_id = source.id().unwrap();
        self.seen_seeds.lock().unwrap().push((
            format!("effect:{}:{src_id}", effect.id),
            ctx.derived_seed,
            ctx.lua_seed_53,
        ));
        let (start, end, style) = match source {
            HssBlock::Line(l) => (l.start, l.end, l.style.clone()),
            _ => (
                DocumentTime::from_microseconds(0),
                DocumentTime::from_microseconds(1_000_000),
                "Default".to_owned(),
            ),
        };
        Ok(Some(vec![GeneratedAssLine {
            comment: false,
            layer: 1,
            start,
            end,
            style,
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: "fx".to_owned(),
            text: format!("Effect {:?}", effect.kind),
            extradata: Vec::new(),
            place: None,
        }]))
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        let src_id = source.id().unwrap();
        self.seen_seeds.lock().unwrap().push((
            format!("motion:{}:{src_id}", motion.id),
            ctx.derived_seed,
            ctx.lua_seed_53,
        ));
        let (start, end, style) = match source {
            HssBlock::Line(l) => (l.start, l.end, l.style.clone()),
            _ => (
                DocumentTime::from_microseconds(0),
                DocumentTime::from_microseconds(1_000_000),
                "Default".to_owned(),
            ),
        };
        Ok(Some(vec![GeneratedAssLine {
            comment: false,
            layer: 0,
            start,
            end,
            style,
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: String::new(),
            text: "Tracked frame".to_owned(),
            extradata: Vec::new(),
            place: None,
        }]))
    }
}

#[test]
fn compile_basic_fixture_is_byte_stable_and_matches_golden_layout() {
    fn assert_send_sync<T: Send + Sync + ?Sized>() {}
    assert_send_sync::<dyn GeneratorProvider>();

    let bytes = read_fixture_lf("compile-basic.hss");
    let doc = parse_hss(&bytes).document;
    let opts = CompileOptions {
        app_version: "1.0.0-test",
        ..CompileOptions::default()
    };
    let compiled_a = compile_to_ass(&doc, None, &NoopGeneratorProvider, &opts).unwrap();
    let compiled_b = compile_to_ass(&doc, None, &NoopGeneratorProvider, &opts).unwrap();
    assert_eq!(compiled_a.ass_bytes, compiled_b.ass_bytes);

    let golden = read_fixture_lf("compile-basic.ass");
    assert_eq!(
        String::from_utf8(compiled_a.ass_bytes.clone()).unwrap(),
        String::from_utf8(golden).unwrap()
    );

    let ass_text = String::from_utf8(compiled_a.ass_bytes.clone()).unwrap();
    assert!(!ass_text.contains("; Script generated by"));
    assert!(ass_text.contains("ScriptType: v4.00+\n"));
    assert!(ass_text.contains("Title: Episode 4\n"));
    assert!(ass_text.contains("Custom Key: Custom Value\n"));
    assert!(ass_text.contains(&format!(
        "{SOURCE_STAMP_KEY}: {} {}\n",
        compiled_a.input_hash, compiled_a.output_hash
    )));
    assert!(ass_text.contains("[Aegisub Project Garbage]\n"));
    assert!(ass_text.contains("Video File: ep04.mkv\n"));
    assert!(ass_text.contains("Automation Scripts: ~scripts/clean.lua\n"));
    assert!(ass_text.contains(
        "Dialogue: 0,0:01:02.35,0:01:04.80,Default,Hana; Sato,0,0,0,,Where are you going?\n"
    ));
    assert!(ass_text.contains("Comment: 0,0:01:08.20,0:01:10.50,Default,,0,0,0,,Check timing\n"));
    assert!(ass_text.contains("[Custom Section]\nfoo=bar\n"));

    let forced_opts = CompileOptions {
        forced_only: true,
        ..opts.clone()
    };
    let forced = compile_to_ass(&doc, None, &NoopGeneratorProvider, &forced_opts).unwrap();
    let loaded_forced = load_ass(&forced.ass_bytes);
    assert_eq!(loaded_forced.document.lines().count(), 1);

    let no_sdh_opts = CompileOptions {
        no_sdh: true,
        ..opts
    };
    let no_sdh = compile_to_ass(&doc, None, &NoopGeneratorProvider, &no_sdh_opts).unwrap();
    let loaded_no_sdh = load_ass(&no_sdh.ass_bytes);
    assert_eq!(loaded_no_sdh.document.lines().count(), 2);
}

#[test]
fn compile_karaoke_and_bidi_fixture_emits_rtl_vertical_and_builtin_karaoke() {
    let bytes = read_fixture_lf("compile-karaoke-and-bidi.hss");
    let doc = parse_hss(&bytes).document;
    let opts = CompileOptions {
        app_version: "1.0.0-test",
        ..CompileOptions::default()
    };
    let compiled = compile_to_ass(&doc, None, &NoopGeneratorProvider, &opts).unwrap();
    let golden = read_fixture_lf("compile-karaoke-and-bidi.ass");
    assert_eq!(
        String::from_utf8(compiled.ass_bytes.clone()).unwrap(),
        String::from_utf8(golden).unwrap()
    );

    let text = String::from_utf8(compiled.ass_bytes).unwrap();
    assert!(text.contains("Style: VerticalSign,@Noto Serif JP,56,"));
    assert!(text.contains("\u{200F}Line one\\N\u{200F}Line two"));
    assert!(text.contains("{\\kf45}hi{\\kf45}ka{\\kf260}ri"));
    assert!(text.contains("OP Kanji,,0,0,0,,{\\kf350}光"));
    assert!(text.contains("OP TL,,0,0,0,,Light"));
}

#[test]
fn generators_ordering_extradata_links_seeds_and_readback_verification() {
    let src = b"HikariSub Source 1
seed: q4m7d2xa
playres: 1920 1080

[style Default]
font: 72 Gandhi Sans

[style OP]
font: 60 Yu Gothic

@a2b3c4d5 1 3
style: Default
> Layer source

@b2b3c4d5 4 6
style: Default
> Gradient source

@c2b3c4d5 7 9
style: Default
> Motion source

[karaoke k2b3c4d5] 10 12
style: OP
~ 0 hi
~ 50 ka

[template t2b3c4d5]
class: syl
templater: karaok
style: OP
seed: s2b3c4d5
body:
  !retime(\"syl\")!

[graph g2b3c4d5] Sparkles
style: OP
seed: r2b3c4d5
body:
  {\"nodes\":[]}

[effect e2b3c4d5] layers
source: a2b3c4d5
seed: u2b3c4d5

[effect e3b3c4d5] gradient
source: b2b3c4d5
mode: rect

[motion m2b3c4d5]
source: c2b3c4d5
track:
  100 200 100 100 0
";
    let parsed = parse_hss(src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let doc = parsed.document;
    let provider = RecordingGenerator::new();
    let opts = CompileOptions {
        app_version: "1.0.0-test",
        ..CompileOptions::default()
    };
    let compiled = compile_to_ass(&doc, None, &provider, &opts).unwrap();
    let loaded = load_ass(&compiled.ass_bytes);
    let lines: Vec<_> = loaded.document.lines().collect();

    let texts: Vec<String> = lines
        .iter()
        .map(|l| String::from_utf8_lossy(l.view().text).into_owned())
        .collect();
    assert_eq!(
        texts,
        vec![
            "Effect Layers",
            "Effect Gradient",
            "Tracked frame",
            "Generated karaoke",
            "Generated graph",
        ]
    );

    assert!(
        lines[0]
            .extra()
            .iter()
            .any(|e| e.key == EFFECT_FROM_KEY && e.value == b"1;a2b3c4d5")
    );
    assert!(
        lines[1]
            .extra()
            .iter()
            .any(|e| e.key == EFFECT_FROM_KEY && e.value == b"1;b2b3c4d5")
    );
    assert!(
        lines[2]
            .extra()
            .iter()
            .any(|e| e.key == EFFECT_FROM_KEY && e.value == b"1;c2b3c4d5")
    );
    assert!(
        lines[3]
            .extra()
            .iter()
            .any(|e| e.key == hikari_ass::KARA_FROM_KEY && e.value == b"1;k2b3c4d5")
    );
    assert!(
        lines[4]
            .extra()
            .iter()
            .any(|e| e.key == hikari_ass::KARA_FROM_KEY && e.value == b"1;k2b3c4d5")
    );

    let ass_str = String::from_utf8(compiled.ass_bytes.clone()).unwrap();
    assert!(ass_str.contains("[Aegisub Extradata]\nData: 1,"));
    assert!(ass_str.contains("{=1}"));

    {
        let seeds = provider.seen_seeds.lock().unwrap();
        let expected_tpl_seed = derive_line_seed(
            &HssId::parse("s2b3c4d5").unwrap(),
            &HssId::parse("t2b3c4d5").unwrap(),
            Some(&HssId::parse("k2b3c4d5").unwrap()),
        );
        assert!(seeds.iter().any(|(label, s, s53)| {
            label == "template:t2b3c4d5:k2b3c4d5"
                && *s == expected_tpl_seed
                && *s53 == lua_seed_53(expected_tpl_seed)
        }));
    }

    let readback = verify_compiled_ass(&doc, None, &compiled.ass_bytes, &provider, &opts).unwrap();
    match readback {
        CompiledAssReadBack::Valid {
            input_hash,
            output_hash,
            generated,
        } => {
            assert_eq!(input_hash, compiled.input_hash);
            assert_eq!(output_hash, compiled.output_hash);
            assert_eq!(generated.lines.len(), 4);
            assert_eq!(generated.lines[&HssId::parse("k2b3c4d5").unwrap()].len(), 2);
        }
        other => panic!("expected Valid read-back, got {other:?}"),
    }

    let edited_ass = ass_str.replace("Generated karaoke", "Hand edited karaoke");
    let edited_rb =
        verify_compiled_ass(&doc, None, edited_ass.as_bytes(), &provider, &opts).unwrap();
    assert!(matches!(
        edited_rb,
        CompiledAssReadBack::OutputEdited { .. }
    ));

    let other_ver = CompileOptions {
        app_version: "2.0.0-test",
        ..opts.clone()
    };
    let mismatch_rb =
        verify_compiled_ass(&doc, None, &compiled.ass_bytes, &provider, &other_ver).unwrap();
    assert!(matches!(
        mismatch_rb,
        CompiledAssReadBack::InputMismatch { .. }
    ));

    let stripped = ass_str
        .lines()
        .filter(|l| !l.starts_with(SOURCE_STAMP_KEY))
        .collect::<Vec<_>>()
        .join("\n");
    let missing_rb =
        verify_compiled_ass(&doc, None, stripped.as_bytes(), &provider, &opts).unwrap();
    assert_eq!(missing_rb, CompiledAssReadBack::MissingStamp);

    let aegi_opts = CompileOptions {
        include_sources_for_aegisub: true,
        ..opts
    };
    let with_sources = compile_to_ass(&doc, None, &provider, &aegi_opts).unwrap();
    let with_sources_str = String::from_utf8(with_sources.ass_bytes).unwrap();
    assert!(with_sources_str.contains("Karaoke Templater: karaok\n"));
    assert!(
        with_sources_str.contains(
            "Comment: 0,0:00:00.00,0:00:00.00,OP,,0,0,0,template syl,!retime(\"syl\")!\n"
        )
    );
    assert!(
        with_sources_str
            .contains("Comment: 0,0:00:00.00,0:00:00.00,OP,,0,0,0,graph Sparkles,{\"nodes\":[]}\n")
    );
    assert!(
        with_sources_str
            .contains("Comment: 0,0:00:10.00,0:00:12.00,OP,,0,0,0,karaoke,{\\k50}hi{\\k150}ka\n")
    );
}

#[test]
fn compile_refuses_read_only_and_missing_resolver_and_resolves_includes() {
    let readonly =
        parse_hss(b"HikariSub Source 1\nrequires: future-feature\nseed: a2b3c4d5\n").document;
    assert!(matches!(
        compile_to_ass(
            &readonly,
            None,
            &NoopGeneratorProvider,
            &CompileOptions::default()
        ),
        Err(CompileError::CannotCompile(_))
    ));

    let with_inc = parse_hss(
        b"HikariSub Source 1\nseed: a2b3c4d5\ninclude: shared.hss 1:00\n\n@m2a3b4c5 1 2\nstyle: Shared\n> Root\n",
    )
    .document;
    assert!(matches!(
        compile_to_ass(
            &with_inc,
            None,
            &NoopGeneratorProvider,
            &CompileOptions::default()
        ),
        Err(CompileError::IncludeResolverRequired)
    ));

    let mut files = HashMap::new();
    files.insert(
        "shared.hss".to_owned(),
        b"HikariSub Source 1\nseed: b2b3c4d5\n\n[style Shared]\nfont: 50 Gandhi Sans\n\n@s2a3b4c5 5 6\nstyle: Shared\n> Included\n".to_vec(),
    );
    let compiled = compile_to_ass(
        &with_inc,
        Some(&MemoryIncludes(files)),
        &NoopGeneratorProvider,
        &CompileOptions::default(),
    )
    .unwrap();
    let text = String::from_utf8(compiled.ass_bytes).unwrap();
    assert!(text.contains("Style: Shared,Gandhi Sans,50,"));
    assert!(text.contains("Dialogue: 0,0:01:05.00,0:01:06.00,Shared,,0,0,0,,Included\n"));
    assert!(text.contains("Dialogue: 0,0:00:01.00,0:00:02.00,Shared,,0,0,0,,Root\n"));
}

#[test]
fn ass_uu_codec_and_embedded_fonts_graphics_roundtrip() {
    for len in [0usize, 1, 2, 3, 4, 5, 59, 60, 61, 257] {
        let payload: Vec<u8> = (0..len).map(|i| ((i * 73 + 19) & 0xff) as u8).collect();
        let encoded = ass_uu_encode(&payload);
        let slices: Vec<&[u8]> = encoded.iter().map(String::as_bytes).collect();
        assert_eq!(ass_uu_decode(&slices), payload);
    }

    let doc = parse_hss(b"HikariSub Source 1\nseed: a2b3c4d5\n\n[style Default]\nfont: 48 Sans\n\n@k3m5x2qa 1 2\nstyle: Default\n> Hi\n").document;
    let font_bytes = b"OTTO\x00\x01\x02fake-font-payload-1234567890".to_vec();
    let gfx_bytes = b"\x89PNG\r\n\x1a\nfake-png".to_vec();
    let fonts = vec![("GandhiSans.otf".to_owned(), font_bytes.clone())];
    let graphics = vec![("logo.png".to_owned(), gfx_bytes.clone())];
    let opts = CompileOptions {
        embed_fonts: true,
        embedded_fonts: &fonts,
        embedded_graphics: &graphics,
        ..CompileOptions::default()
    };
    let compiled = compile_to_ass(&doc, None, &NoopGeneratorProvider, &opts).unwrap();
    let ass_str = String::from_utf8(compiled.ass_bytes.clone()).unwrap();
    assert!(ass_str.contains("[Fonts]\nfontname: GandhiSans.otf\n"));
    assert!(ass_str.contains("[Graphics]\nfilename: logo.png\n"));

    let imported = import_ass(
        &compiled.ass_bytes,
        &ImportOptions {
            source_filename: Some("Show S01E07 1080p.ass"),
            ..ImportOptions::default()
        },
    )
    .unwrap();
    assert_eq!(imported.document.header.episode.as_deref(), Some("07"));
    assert_eq!(imported.attachments.len(), 2);
    assert_eq!(imported.attachments[0].kind, AttachmentKind::Font);
    assert_eq!(imported.attachments[0].rel_path, "fonts/GandhiSans.otf");
    assert_eq!(imported.attachments[0].bytes, font_bytes);
    assert_eq!(imported.attachments[1].kind, AttachmentKind::Graphic);
    assert_eq!(imported.attachments[1].rel_path, "graphics/logo.png");
    assert_eq!(imported.attachments[1].bytes, gfx_bytes);
    assert_eq!(imported.document.header.font_files.len(), 1);
    assert_eq!(imported.document.header.graphic_files.len(), 1);
    assert_eq!(
        imported.document.header.font_files[0].sha256,
        imported.attachments[0].sha256_hex
    );
}

#[test]
fn import_ass_sanitizes_hostile_attachment_filenames() {
    let payload = ass_uu_encode(b"payload").join("\n");
    let ass = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Fonts]\n\
         fontname: foo/..\n{payload}\n\
         fontname: .\n{payload}\n\
         fontname: trailing/\n{payload}\n\
         fontname: bad\0name.ttf\n{payload}\n\
         fontname: C:drive.ttf\n{payload}\n\
         fontname: con.ttf\n{payload}\n\
         fontname: COM1.old.ttf\n{payload}\n\
         fontname: dot.ttf.\n{payload}\n"
    );
    let imported = import_ass(ass.as_bytes(), &ImportOptions::default()).unwrap();
    assert_eq!(imported.attachments.len(), 8);
    for att in &imported.attachments {
        assert!(
            att.name.starts_with("attachment-"),
            "expected digest fallback, got {:?}",
            att.name
        );
        assert!(att.rel_path.starts_with("fonts/attachment-"));
        assert!(!att.rel_path.contains(".."));
        assert!(!att.rel_path.contains('\0'));
        assert!(!att.rel_path.contains(':'));
    }
}

#[test]
fn import_ass_covers_full_spec_table_and_roundtrips_back_to_ass() {
    let ass = b"[Script Info]
; Script generated by Aegisub 3.2.2
Title: Imported Ep
Original Script: Team
PlayResX: 1920
PlayResY: 1080
WrapStyle: 2
ScaledBorderAndShadow: yes
Collisions: Reverse
Kerning: yes
Timer: 100.0000
Hikari CPS Warning: 20
Hikari CPS Error: 25
Hikari Line Length: 42
Hikari Max Lines: 2
Honya Project: ../honya
Karaoke Templater: karaok
Hikari QC 1: 0:01:15.50,Signs,done,Fix kerning, please\\NTwice
Hikari srv3 1: Default,glow+soft,karaoke,#FFFFFF,,#000000
Extra Info Key: Preserve Me
TLMode: Yes
TLMode Style: JP
Last Style Storage: Default
Active Line: 3
Export Encoding: Unicode (UTF-8)

[Aegisub Project Garbage]
Video File: ../raws/ep01.mkv
Audio File: ../raws/ep01.flac
Keyframes File: ../raws/ep01.kf
Timecodes File: ../raws/ep01.tc
Video AR Mode: 4
Video AR Value: 1.777778
Automation Scripts: ~scripts/a.lua|scripts/b.lua|$kara.lua
Export Filters: Clean Tags|Fix Styles
Video Zoom Percent: 0.750000
Scroll Position: 120
Active Line: 5
Last Style Storage: Default

[Hikari]
ViewState: should-drop

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Gandhi Sans,72,&H00FFFFFF,&H000000FF,&H00201010,&H80000000,-1,0,0,0,100,100,0,0,1,2,2,2,120,120,60,1
Style: Default,Duplicate Ignored,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Vert,@Noto Serif JP,56,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: OP,Yu Gothic,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:00.00,0:00:00.00,OP,,0,0,0,template syl noblank loop 2 customtok,!retime(\"syl\")!
Comment: 0,0:00:00.00,0:00:00.00,OP,,0,0,0,graph Sparkles,{\"nodes\":[]}
Comment: 0,0:00:01.00,0:00:01.00,Default,[tree_description],0,0,0,,Cold open
Dialogue: 0,0:00:02.00,0:00:04.00,Default,[tree_opened]Hana,0,0,0,,{=1=2=3}Tracked line
Comment: 0,0:00:05.00,0:00:07.00,JP,,0,0,0,,Original Japanese
Dialogue: 0,0:00:05.00,0:00:07.00,Default,[bookmark]Hana,0,0,0,,Translated English
Comment: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,Ordinary comment
Comment: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,Earlier wording
Dialogue: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,Later wording
Dialogue: 0,0:00:10.00,0:00:13.00,OP,,0,0,0,karaoke,{\\kf40\\-lead}hi{\\kf60}ka{\\kf50}#|ri{\\kf150}no
Dialogue: 0,0:00:14.00,0:00:16.00,Default,,0,0,0,,{=4=5}Folded line

[Aegisub Extradata]
Data: 1,_hikari_tm_order,e1;0123456789abcdef;2,1
Data: 2,_aegi_perspective_ambient_plane,e0;0;1;0
Data: 3,a-mo,e{\"originalText\"#3A\"{\\\\i1}a\\\"b\"#2C\"uuid\"#3A\"u1\"}
Data: 4,_aegi_folddata,e0;1;Act 1
Data: 5,custom_key,ecustom#3Aval#2Cx

[Custom Extra]
alpha=beta
";

    let imported = import_ass(
        ass,
        &ImportOptions {
            source_filename: Some("Show - 04 [1080p].ass"),
            seed: Some(HssId::parse("a2b3c4d5").unwrap()),
            ..ImportOptions::default()
        },
    )
    .unwrap();

    assert!(imported.diagnostics.iter().any(
        |d| matches!(&d.kind, HssDiagnosticKind::DuplicateStyle { name } if name == "Default")
    ));
    assert!(imported.diagnostics.iter().any(
        |d| matches!(&d.kind, HssDiagnosticKind::ScriptFoundByImport { path } if path == "scripts/b.lua")
    ));

    let h = &imported.document.header;
    assert_eq!(h.title.as_deref(), Some("Imported Ep"));
    assert_eq!(h.episode.as_deref(), Some("04"));
    assert_eq!(h.playres, Some((1920, 1080)));
    assert_eq!(h.wrap, 2);
    assert_eq!(h.cps, Some((20, 25)));
    assert_eq!(h.video.as_deref(), Some("../raws/ep01.mkv"));
    assert_eq!(h.video_aspect, Some(1.777778));
    assert_eq!(
        h.automation,
        vec!["scripts/a.lua", "scripts/b.lua", "$kara.lua"]
    );
    assert_eq!(h.export_steps, vec!["Clean Tags", "Fix Styles"]);

    let hss_bytes = encode_hss(&imported.document);
    let reparsed = parse_hss(&hss_bytes);
    assert!(
        reparsed.diagnostics.is_empty(),
        "reparsed diagnostics: {:?}",
        reparsed.diagnostics
    );

    let styles: Vec<_> = reparsed
        .document
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Style(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(styles.len(), 3);
    assert_eq!(
        styles[0].srv3.as_deref(),
        Some("glow+soft karaoke #FFFFFF - #000000")
    );
    assert!(styles[1].vertical);
    assert_eq!(styles[1].font_name, "Noto Serif JP");

    let notes: Vec<_> = reparsed
        .document
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Note(n) => Some(n),
            _ => None,
        })
        .collect();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, NoteKind::Qc);
    assert_eq!(notes[0].section.as_deref(), Some("Signs"));
    assert!(notes[0].done);
    assert_eq!(notes[0].text_lines, ["Fix kerning, please", "Twice"]);
    assert_eq!(notes[0].time.unwrap().microseconds(), 75_500_000);

    let templates: Vec<_> = reparsed
        .document
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Template(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0].templater, TemplaterKind::Karaok);
    assert!(templates[0].noblank);
    assert_eq!(templates[0].loops.len(), 1);
    assert_eq!(templates[0].extra.as_deref(), Some("customtok"));

    let karaokes: Vec<_> = reparsed
        .document
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Karaoke(k) => Some(k),
            _ => None,
        })
        .collect();
    assert_eq!(karaokes.len(), 1);
    assert_eq!(karaokes[0].tag, KaraokeTag::Kf);
    assert_eq!(karaokes[0].syllables.len(), 3);
    assert_eq!(karaokes[0].syllables[0].fx.as_deref(), Some("lead"));
    assert_eq!(karaokes[0].syllables[1].highlights.len(), 1);
    assert_eq!(
        karaokes[0].syllables[1].highlights[0].reading.as_deref(),
        Some("ri")
    );

    let lines: Vec<_> = reparsed
        .document
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Line(l) => Some(l),
            _ => None,
        })
        .collect();
    assert!(lines.iter().any(|l| {
        l.text == "Tracked line"
            && l.group.is_some()
            && l.run_order.as_deref() == Some("0123456789abcdef;2,1")
            && l.plane.as_deref() == Some("0;0;1;0")
            && l.motion_set.as_deref() == Some("u1")
            && l.motion_original.as_deref() == Some("{\\i1}a\"b")
    }));
    assert!(lines.iter().any(|l| {
        l.text == "Translated English"
            && l.bookmark
            && l.source.as_deref() == Some("Original Japanese")
    }));
    assert!(
        lines
            .iter()
            .any(|l| l.text == "Ordinary comment" && l.comment)
    );
    assert!(
        lines
            .iter()
            .any(|l| l.text == "Earlier wording" && l.comment),
        "a comment above a Line with the same times is no original outside TLMode"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.text == "Folded line" && l.group.is_some())
    );

    let tm_order_values = |lines: Vec<(&[u8], &[u8])>| -> Vec<Vec<u8>> {
        lines
            .into_iter()
            .filter(|(k, _)| *k == b"_hikari_tm_order")
            .map(|(_, v)| v.to_vec())
            .collect()
    };
    let (parts, _) = reparsed.document.to_subtitle_parts();
    assert_eq!(
        tm_order_values(
            parts
                .lines()
                .flat_map(|l| l
                    .extra()
                    .iter()
                    .map(|e| (e.key.as_slice(), e.value.as_slice())))
                .collect(),
        ),
        vec![b"1;0123456789abcdef;2,1".to_vec()]
    );

    let recompiled = compile_to_ass(
        &reparsed.document,
        None,
        &NoopGeneratorProvider,
        &CompileOptions::default(),
    )
    .unwrap();
    let final_ass = load_ass(&recompiled.ass_bytes);
    assert_eq!(
        final_ass.document.script_info(b"Title"),
        Some(b"Imported Ep".as_slice())
    );
    assert_eq!(
        final_ass.document.script_info(b"Extra Info Key"),
        Some(b"Preserve Me".as_slice())
    );
    assert!(
        final_ass
            .document
            .sections
            .iter()
            .any(|s| s.kind == SectionKind::Unknown && s.header == b"[Custom Extra]")
    );
    let has_custom_extradata = final_ass.document.lines().any(|l| {
        l.extra()
            .iter()
            .any(|e| e.key == b"custom_key" && e.value == b"custom:val,x")
    });
    assert!(has_custom_extradata);
    assert_eq!(
        tm_order_values(
            final_ass
                .document
                .lines()
                .flat_map(|l| l
                    .extra()
                    .iter()
                    .map(|e| (e.key.as_slice(), e.value.as_slice())))
                .collect(),
        ),
        vec![b"1;0123456789abcdef;2,1".to_vec()]
    );
    for view_state in [
        b"Last Style Storage".as_slice(),
        b"Active Line",
        b"Export Encoding",
    ] {
        assert_eq!(final_ass.document.script_info(view_state), None);
    }
    assert!(
        final_ass
            .document
            .sections
            .iter()
            .flat_map(|s| s.records.iter())
            .any(|r| matches!(r, Record::Style(st) if st.name == b"Vert" && st.fields.get(1).map(Vec::as_slice) == Some(b"@Noto Serif JP".as_slice())))
    );
}

#[test]
fn an_edited_template_line_changes_only_what_the_user_changed_in_its_block() {
    let text = "HikariSub Source 1\n\n\
        [template t5k2m7qa]\ntemplater: karaok\nclass: line\nname: glow\nstyle: Romaji\n\
        style: English\nactor: Ichika\nif: fgchar\nloop: 2\nseed: k7d4n2ce\nbody:\n  {\\an5}\n  $x\n";
    let block = |text: &str| match parse_hss(text.as_bytes()).document.blocks.remove(0) {
        HssBlock::Template(template) => template,
        other => panic!("{other:?}"),
    };
    let read = block(text);
    let edited = |index: usize, change: fn(&mut Line)| {
        let mut template = read.clone();
        let mut line = template.aegisub_lines().remove(index);
        change(&mut line);
        template.set_aegisub_line(index, &line);
        template
    };

    let same = edited(1, |_| ());
    assert_eq!(same, read);
    let effect = edited(1, |line| {
        line.effect = b"template line glow-1 loop 3 notext if fgchar blink".to_vec();
    });
    let expected = text
        .replace("loop: 2\n", "notext\nloop: 3\n")
        .replace("body:", "extra: blink\nbody:");
    assert_eq!(
        TemplateBlock {
            meta: read.meta.clone(),
            ..block(&expected)
        },
        effect
    );
    let style = edited(1, |line| line.style = b"Kanji".into());
    assert_eq!(style.styles, ["Romaji", "Kanji"]);
    let body = edited(0, |line| line.text = b"{\\an7}\n\n$x".to_vec());
    assert_eq!(body.body, ["{\\an7}", "", "$x"]);
    let unfinished = edited(0, |line| line.effect.extend_from_slice(b" fx"));
    assert_eq!(unfinished.extra.as_deref(), Some("fx"));
}

#[test]
fn a_kept_generated_line_is_an_ordinary_one_and_the_compiled_ass_is_not_called_edited() {
    let ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
        Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
        Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Song,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
        [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Song,,0,0,0,fx,{=1=2}Kept\n\n\
        [Aegisub Extradata]\nData: 1,_hikari_kara_from,e1;s2d4n2ce\nData: 2,mine,ekept\n";
    let imported = import_ass(ass.as_bytes(), &ImportOptions::default()).unwrap();
    let imported = imported.document;
    let link = Extradata {
        key: b"_hikari_from".to_vec(),
        value: b"1;s2d4n2ce".to_vec(),
    };
    let mut from_an_open_ass = imported.clone();
    let own = from_an_open_ass
        .blocks
        .iter_mut()
        .find_map(|block| match block {
            HssBlock::Ass(ass) => Some(&mut ass.data),
            _ => None,
        });
    let own = own.unwrap();
    own.push(AssExtraDataEntry::encode(own[0].line_id.clone(), &link));
    for document in [imported, from_an_open_ass] {
        let options = CompileOptions::default();
        let made = compile_to_ass(&document, None, &NoopGeneratorProvider, &options).unwrap();
        let text = String::from_utf8_lossy(&made.ass_bytes);
        assert!(text.contains("Kept") && text.contains(",mine,"), "{text}");
        assert!(!text.contains("_from,"), "{text}");
        assert!(!has_changed_generated_lines(&made.ass_bytes));
    }
}
