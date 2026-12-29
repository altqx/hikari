mod live;

use hikari_document::SubtitleDocument;
use hikari_export::{ExportFormat, ExportOptions};
use hikari_hss::{
    CompileError, GeneratedAssLine, GeneratorContext, GeneratorFailure, GeneratorProvider,
    GraphBlock, HssBlock, HssDiagnosticKind, HssId, IncludeError, NoopGeneratorProvider,
};
use hikari_hss_compile::{
    CheckSeverity, CompileFailure, CompileJob, Compiled, ProblemKind, Reroll, SemanticWarningKind,
    Target, check_source, compile_document, compile_file, describe_problem_with_hint,
    export_source,
};
use hikari_hss_generate::{Generators, Inputs, Services};
use hikari_hss_session::open_hss_file;
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{AttachmentKind, Line, LineId, SharedLine};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct Boxes;

impl TextMeasurePort for Boxes {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: text.chars().count() as f64 * style.font_size * 0.5,
            height: style.font_size,
            descent: style.font_size * 0.2,
            ext_lead: 0.0,
        })
    }
}

/// Runs every graph, and each makes no Lines.
struct NoLines;

impl GeneratorProvider for NoLines {
    fn run_graph(
        &self,
        _: &GraphBlock,
        _: &HssBlock,
        _: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        Ok(Some(Vec::new()))
    }
}

struct Project(PathBuf);

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let folder =
            std::env::temp_dir().join(format!("hss-compile-{name}-{}", std::process::id()));
        for (path, text) in files {
            let path = folder.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(folder)
    }

    fn compile(
        &self,
        file: &str,
        output: &str,
        target: Target,
    ) -> Result<Compiled, CompileFailure> {
        compile_file(&self.job(&self.0.join(file), &self.0.join(output), target))
    }

    fn job<'a>(&'a self, file: &'a Path, output: &'a Path, target: Target) -> CompileJob<'a> {
        CompileJob {
            file,
            project: Some(&self.0),
            output,
            target,
            forced_only: false,
            no_sdh: false,
            app_version: "test",
            export: ExportOptions::default(),
            generators: &NoLines,
        }
    }

    fn text(&self, file: &str, output: &str, target: Target) -> String {
        String::from_utf8(self.compile(file, output, target).unwrap().bytes).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ASS: Target = Target::Ass {
    include_sources: false,
    embed_fonts: true,
};

const SHARED: &str = "HikariSub Source 1

[style Sign]
font: 50 Noto Sans
direction: rtl
vertical

@bbbbbbbb 0:01.000 0:02.000
style: Sign
> Shared

[ass]
data: bbbbbbbb note eshared
";

const EPISODE: &str = "HikariSub Source 1
seed: q4m7d2xa
language: he
video: ../raws/ep.mkv
automation: a.lua
font-file: fonts/a.ttf ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
include: ../shared/signs.hss 0:10.000
audio: dummy-audio:silence?sr=44100
automation: $kara.lua
automation: old~1.lua
honya: .

[style Default]
font: 72 Gandhi Sans
srv3: glow+soft karaoke #FFE45C - #000000

@aaaaaaaa 0:01.000 0:02.000
style: Default
> Hello

@cccccccc 0:03.000 0:04.000
style: Default
comment
> Ask ---> about this

[graph gggggggg] Sparkles
body:
  {}

[ass]
data: aaaaaaaa note eepisode
";

fn files() -> [(&'static str, &'static str); 3] {
    [
        ("ep/ep.hss", EPISODE),
        ("shared/signs.hss", SHARED),
        ("ep/fonts/a.ttf", "abc"),
    ]
}

#[test]
fn an_ass_holds_the_includes_fonts_and_paths_from_its_own_folder() {
    let project = Project::new("ass", &files());
    let compiled = project.compile("ep/ep.hss", "out/ep.ass", ASS).unwrap();
    let unfit = HssDiagnosticKind::ScriptPathDoesNotFitAss {
        path: "old~1.lua".to_owned(),
    };
    assert!(
        compiled
            .warnings
            .iter()
            .any(|w| w.line == 10 && w.kind == ProblemKind::Source(unfit.clone())),
        "{:?}",
        compiled.warnings
    );
    let text = String::from_utf8(compiled.bytes).unwrap();
    for wanted in [
        "Hikari srv3 1: Default,glow+soft,karaoke,#FFE45C,,#000000\n",
        "Video File: ../raws/ep.mkv\n",
        "Audio File: dummy-audio:silence?sr=44100\n",
        "Automation Scripts: ~../ep/a.lua|$kara.lua\n",
        "Honya Project: ../ep\n",
        "Dialogue: 0,0:00:11.00,0:00:12.00,Sign,,0,0,0,,{=1}\u{200F}Shared\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=2}Hello\n",
        "Data: 1,note,eshared\nData: 2,note,eepisode\n",
        "[Fonts]\nfontname: a.ttf\n97*D\n",
    ] {
        assert!(text.contains(wanted), "{wanted:?} isn't in {text}");
    }
    let (file, output) = (project.0.join("ep/ep.hss"), project.0.join("out/ep.ass"));
    let nothing_ran = CompileJob {
        generators: &NoopGeneratorProvider,
        ..project.job(&file, &output, ASS)
    };
    let Err(CompileFailure::Refused { problems, .. }) = compile_file(&nothing_ran) else {
        panic!("a graph that nothing ran is left out");
    };
    let problems = problems.iter().map(|it| (it.line, &it.kind));
    let not_supported = ProblemKind::Generator(GeneratorFailure::NotSupported);
    assert_eq!(problems.collect::<Vec<_>>(), [(26, &not_supported)]);

    let dummy = "?dummy:23.976:40000:1920:1080:47:163:254:";
    let episode = EPISODE.replace("../raws/ep.mkv", dummy);
    fs::write(project.0.join("ep/ep.hss"), episode).unwrap();
    let text = project.text("ep/ep.hss", "out/ep.ass", ASS);
    assert!(text.contains(&format!("Video File: {dummy}\n")), "{text}");
}

#[test]
fn other_formats_carry_comments_direction_and_vertical_text() {
    let project = Project::new("formats", &files());
    let export = |format| project.text("ep/ep.hss", "ep/ep.out", Target::Export(format));
    assert_eq!(
        export(ExportFormat::Srt).replace("\r\n", "\n").trim_end(),
        "1\n00:00:01,000 --> 00:00:02,000\nHello\n\n2\n00:00:11,000 --> 00:00:12,000\n\u{200F}Shared"
    );
    let vtt = export(ExportFormat::WebVtt);
    assert!(
        vtt.contains("\nNOTE\nAsk --- > about this\n\n00:00:11.000 --> 00:00:12.000 vertical:rl\n")
    );
    let ttml = export(ExportFormat::Ttml);
    assert!(ttml.contains("xml:lang=\"he\""));
    assert!(ttml.contains("region=\"bottom_vertical\""));
    assert!(ttml.contains("tts:direction=\"rtl\""));
    assert!(ttml.contains("tts:writingMode=\"tbrl\""));
}

#[test]
fn failures_name_the_file_and_the_line() {
    let project = Project::new("failures", &files());
    let failure = |name: &str, episode: String| {
        fs::write(project.0.join("ep/ep.hss"), episode).unwrap();
        let Err(CompileFailure::Refused { problems, .. }) =
            project.compile("ep/ep.hss", "ep/ep.ass", ASS)
        else {
            panic!("{name} compiled");
        };
        let problem = problems.into_iter().next().unwrap();
        let file = problem
            .file
            .strip_prefix(project.0.join("ep"))
            .map(Path::to_path_buf);
        (file.unwrap(), problem.line, problem.kind)
    };
    let root = PathBuf::from("ep.hss");

    let (file, line, kind) = failure("a bad time", EPISODE.replace("0:01.000 0:02", "soon 0:02"));
    assert_eq!((file, line), (root.clone(), 17));
    assert!(matches!(kind, ProblemKind::Source(_)));

    let (file, line, kind) = failure("a missing include", EPISODE.replace("signs.hss", "no.hss"));
    assert_eq!((file, line), (root.clone(), 7));
    assert!(matches!(kind, ProblemKind::File(IncludeError::NotFound(_))));

    let (file, line, kind) = failure("a changed font", EPISODE.replace("20015ad", "20015ae"));
    assert_eq!((file, line), (root, 6));
    assert_eq!(kind, ProblemKind::FileChanged("fonts/a.ttf".to_owned()));

    fs::write(
        project.0.join("shared/signs.hss"),
        SHARED.replace("0:01.000", "x"),
    )
    .unwrap();
    let (file, line, _) = failure("a broken include", EPISODE.to_owned());
    assert_eq!((file, line), (PathBuf::from("../shared/signs.hss"), 8));
}

#[test]
fn an_open_file_compiles_with_its_unsaved_edits_and_fonts() {
    let project = Project::new("open", &files());
    let file = project.0.join("ep/ep.hss");
    let opened = open_hss_file(EPISODE.as_bytes(), &file, Some(&project.0));
    let mut document = SubtitleDocument::new(opened.document);
    let hello = document.lines().find(|line| line.text == b"Hello").unwrap();
    let mut edited = Line::clone(hello);
    edited.text = b"Goodbye".to_vec();
    assert!(document.replace_line(SharedLine::new(edited)));
    assert!(document.add_attachment(AttachmentKind::Font, b"new.ttf", b"unsaved"));

    let compiled = compile_document(
        &document,
        &CompileJob {
            file: &file,
            project: Some(&project.0),
            output: &project.0.join("ep/ep.ass"),
            target: ASS,
            forced_only: false,
            no_sdh: false,
            app_version: "test",
            export: ExportOptions::default(),
            generators: &NoLines,
        },
    );
    let text = String::from_utf8(compiled.unwrap().bytes).unwrap();
    for wanted in ["Goodbye", "Shared", "fontname: a.ttf", "fontname: new.ttf"] {
        assert!(text.contains(wanted), "{wanted}: {text}");
    }
    assert!(!text.contains("Hello"));
    assert_eq!(fs::read_to_string(&file).unwrap(), EPISODE);
}

#[test]
fn an_export_keeps_the_ids_of_the_lines_and_writes_the_chosen_ones() {
    const KARAOKE: &str = "HikariSub Source 1
include: ../shared/signs.hss 0:10.000

[style Default]
font: 72 Gandhi Sans

@aaaaaaaa 0:01.000 0:02.000
style: Default
> Hello

[karaoke r6m2q4za] 0:05.000 0:06.000
style: Default
~ 50 ka
~ 50 ra
kanji-style: Default
kanji:
  2 光
translation: Light

@cccccccc 0:03.000 0:04.000
style: Default
> Last
";
    let project = Project::new("chosen", &files());
    let file = project.0.join("ep/ep.hss");
    let opened = open_hss_file(KARAOKE.as_bytes(), &file, Some(&project.0));
    let mut document = SubtitleDocument::new(opened.document);
    let last = document.lines().last().unwrap().id;
    let mut added = Line::clone(document.lines().last().unwrap());
    added.text = b"Added".to_vec();
    document
        .insert_line_after(last, &SharedLine::new(added))
        .unwrap();

    let text_of = |document: &SubtitleDocument, id| {
        let line = document.lines().find(|line| line.id == id);
        line.map(|line| line.text.clone())
    };
    let shown: Vec<_> = document.lines().map(|line| line.id).collect();
    let made = |chosen: &[LineId]| {
        let export = ExportOptions {
            lines: Some(chosen.iter().copied().collect()),
            ..ExportOptions::default()
        };
        let job = CompileJob {
            file: &file,
            project: Some(&project.0),
            output: &project.0.join("ep/ep.srt"),
            target: Target::Export(ExportFormat::Srt),
            forced_only: false,
            no_sdh: false,
            app_version: "test",
            export,
            generators: &NoLines,
        };
        export_source(&document, &job).unwrap()
    };
    for id in &shown {
        let source = made(&[*id]);
        assert_eq!(source.options.lines, Some([*id].into()));
        let text = text_of(&source.document, *id).unwrap();
        let wanted = text_of(&document, *id).unwrap();
        assert!(text.ends_with(&wanted), "{text:?} isn't {wanted:?}");
    }
    let all = made(&shown).document;
    let exported: Vec<_> = all.lines().map(|line| line.id).collect();
    assert_eq!(
        exported, shown,
        "the order decides which Line stacks on which"
    );
}

#[test]
fn chosen_lines_bring_their_aegisub_sources_and_no_other_line() {
    const SOURCE: &str = "HikariSub Source 1

[style Default]
font: 72 Gandhi Sans

[style Sign]
font: 50 Gandhi Sans

[template tttttttt]
class: line
style: Sign
body:
  unused()

@aaaaaaaa 0:01.000 0:02.000
style: Default
> Hello

[karaoke r6m2q4za] 0:05.000 0:06.000
style: Default
~ 50 ka
~ 50 ra
kanji-style: Default
kanji:
  2 光
translation: Light
";
    let project = Project::new("aegisub", &files());
    let file = project.0.join("ep/ep.hss");
    let opened = open_hss_file(SOURCE.as_bytes(), &file, Some(&project.0));
    let document = SubtitleDocument::new(opened.document);
    let shown: Vec<_> = document.lines().map(|line| line.id).collect();
    let [hello, karaoke, kanji, translation] = shown[..] else {
        panic!("{} rows", shown.len());
    };
    let cases = [
        (hello, false),
        (karaoke, true),
        (kanji, true),
        (translation, true),
    ];
    for (chosen, has_karaoke_source) in cases {
        let job = CompileJob {
            file: &file,
            project: Some(&project.0),
            output: &project.0.join("ep/ep.ass"),
            target: Target::Ass {
                include_sources: true,
                embed_fonts: false,
            },
            forced_only: false,
            no_sdh: false,
            app_version: "test",
            export: ExportOptions {
                lines: Some([chosen].into()),
                ..ExportOptions::default()
            },
            generators: &NoLines,
        };
        let source = export_source(&document, &job).unwrap();
        let written = source.options.lines.unwrap();
        let written = (source.document.lines()).filter(|line| written.contains(&line.id));
        let (sources, lines): (Vec<_>, Vec<_>) = written.partition(|line| line.comment);

        let effects: Vec<_> = sources.iter().map(|line| &line.effect[..]).collect();
        let mut wanted = vec![&b"template line"[..]];
        wanted.extend(has_karaoke_source.then_some(&b"karaoke"[..]));
        assert_eq!(effects, wanted);
        let row = document.lines().find(|line| line.id == chosen).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].id, chosen);
        assert!(lines[0].text.ends_with(&row.text), "{:?}", lines[0].text);
    }
}

const RANDOM_SPACING: &str = r#"{"format": 1, "seed": 7, "nodes": [
  {"id": "syl", "type": "units.for_each"},
  {"id": "rise", "type": "math.random", "fields": {"min": 0, "max": 1000, "scope": "graph"}},
  {"id": "fsp", "type": "tags.tag", "fields": {"tag": "fsp"}},
  {"id": "emit", "type": "output.emit"}],
  "wires": [
  {"from": "rise.value", "to": "fsp.value"},
  {"from": "syl.units", "to": "emit.units"}, {"from": "fsp.tags", "to": "emit.tags"}]}"#;

#[test]
fn a_try_shows_what_taking_its_seed_makes_and_leaves_the_file_alone() {
    let body: String = RANDOM_SPACING
        .lines()
        .map(|line| format!("  {line}\n"))
        .collect();
    let source = format!(
        "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n[style Romaji]\nfont: 60 Arial\n\n\
         [graph h3m6k2qa] Sparkles\nstyle: Romaji\nbody:\n{body}\n\
         [karaoke p7d4n2ce] 1:00 1:02\nstyle: Romaji\n~ 0 sa\n~ 50 ku\n\n\
         [karaoke p7d4n2cf] 1:03 1:05\nstyle: Romaji\n~ 0 ra\n"
    );
    let project = Project::new("tries", &[("song.hss", &source)]);
    let file = project.0.join("song.hss");
    let mut document =
        SubtitleDocument::new(open_hss_file(source.as_bytes(), &file, Some(&project.0)).document);
    let generators = Generators {
        inputs: Inputs {
            services: Services {
                text: Some(Arc::new(Boxes)),
                ..Services::default()
            },
            ..Inputs::default()
        },
    };
    let job = CompileJob {
        file: &file,
        project: Some(&project.0),
        output: &file,
        target: Target::Export(ExportFormat::Ass),
        forced_only: false,
        no_sdh: false,
        app_version: "test",
        export: ExportOptions::default(),
        generators: &generators,
    };
    let first = document.lines().next().unwrap().id;
    let reroll = Reroll::of(&document, first).expect("the graph has a seed");
    assert_eq!(reroll.shared_with, 1);

    let seed = |text| HssId::parse(text).unwrap();
    let tried = |document: &SubtitleDocument, with| {
        reroll
            .try_seed(document, &seed(with), &job)
            .expect("it compiles")
    };
    let before = compile_document(&document, &job).unwrap().bytes;
    let (one, other) = (tried(&document, "b7d2m4qa"), tried(&document, "c7d2m4qa"));
    assert_ne!(one.script, other.script);
    assert_eq!((one.start_ms, one.end_ms), (60_000, 62_000));
    let script = String::from_utf8(one.script.clone()).unwrap();
    let lines = |script: &str| -> Vec<String> {
        let lines = script.lines().filter(|line| line.starts_with("Dialogue:"));
        lines.map(|line| line.replace("{=1}", "")).collect()
    };
    let shown = lines(&script);
    assert_eq!(shown.len(), 2);
    assert!(shown.iter().all(|line| line.contains("\\fsp")));
    assert_eq!(compile_document(&document, &job).unwrap().bytes, before);

    reroll.take(&mut document, &seed("b7d2m4qa")).unwrap();
    let taken = compile_document(&document, &job).unwrap().bytes;
    let taken = String::from_utf8(taken).unwrap();
    let taken = lines(&taken);
    assert_eq!(shown[..], taken[..2]);
}

#[test]
fn a_line_with_an_effect_does_not_reroll_the_graph_of_its_style() {
    let body: String = RANDOM_SPACING
        .lines()
        .map(|line| format!("  {line}\n"))
        .collect();
    let source = format!(
        "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n[style Sign]\nfont: 60 Arial\n\n\
         [graph h3m6k2qa] Sparkles\nstyle: Sign\nbody:\n{body}\n\
         @p7d4n2ce 1:00 1:02\nstyle: Sign\n> gradient\n\n\
         @p7d4n2cf 1:03 1:05\nstyle: Sign\n> graph\n\n\
         @p7d4n2cg 1:06 1:08\nstyle: Sign\n> graph\n\n\
         [effect e2b3c4d5] gradient\nsource: p7d4n2ce\n"
    );
    let file = Path::new("song.hss");
    let document = SubtitleDocument::new(open_hss_file(source.as_bytes(), file, None).document);
    let lines: Vec<LineId> = document.lines().map(|line| line.id).collect();
    assert_eq!(Reroll::of(&document, lines[0]), None);
    let of_graph = Reroll::of(&document, lines[1]).expect("the graph draws random numbers");
    assert_eq!(of_graph.shared_with, 1);

    let grouped = "  {\"format\": 1, \"nodes\": [{\"id\": \"g\", \"type\": \"groups.group\", \"fields\": \
        {\"graph\": {\"nodes\": [{\"id\": \"rise\", \"type\": \"math.random\"}]}}}]}\n";
    let source = source.replace(&body, grouped);
    let document = SubtitleDocument::new(open_hss_file(source.as_bytes(), file, None).document);
    let line = document.lines().nth(1).unwrap().id;
    let of_group = Reroll::of(&document, line).expect("the group draws random numbers");
    assert_eq!(of_group.shared_with, 1);
}

#[test]
fn converted_karaoke_can_reroll_templates_without_reopening() {
    let ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize\nStyle: OP,Arial,50\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Comment: 0,0:00:00.00,0:00:00.00,Other,,0,0,0,code once,pick = math.random\n\
        Comment: 0,0:00:00.00,0:00:00.00,OP,,0,0,0,template syl,{\\fscx!pick(100)!}\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,OP,,0,0,0,,{\\k50}la{\\k50}la\n\
        Dialogue: 0,0:00:03.00,0:00:04.00,OP,,0,0,0,,{\\k50}lo{\\k50}lo\n";
    let mut document = SubtitleDocument::new(hikari_ass::load_ass(ass.as_bytes()).document);
    let conversion = hikari_hss_session::convert_to_hss(&document, Path::new("song.ass")).unwrap();
    document.set_native(Some(conversion.native));
    assert_eq!(hikari_hss_session::karaoke_to_blocks(&mut document), 2);
    assert_eq!(
        hikari_hss_session::templates_to_blocks(&mut document, hikari_hss::TemplaterKind::Aegisub),
        2
    );
    let lines: Vec<LineId> = document.lines().map(|line| line.id).collect();
    let of_second = Reroll::of(&document, lines[1]).expect("code once uses math.random");
    assert_eq!(of_second.shared_with, 1);

    hikari_hss_session::reroll(&mut document, &[lines[1]]).unwrap();
    let binding = hikari_hss_session::HssBinding::of(&document).unwrap();
    let seeds: Vec<_> = binding
        .hss()
        .blocks
        .iter()
        .filter_map(|block| match block {
            HssBlock::Template(template) => Some(template.seed.is_some()),
            _ => None,
        })
        .collect();
    assert_eq!(seeds, [true, true]);
}

#[test]
fn semantic_warnings_and_duplicate_id_severity_are_consistent() {
    const INC: &str = "HikariSub Source 1

[style Shared]
font: 48 Arial

[chapter cccccccc] 0:01.000
name: Dropped
";
    const MAIN: &str = "HikariSub Source 1
include: inc.hss

[style Default]
font: 48 Arial
fakestylekey: 123
x-custom: kept

@aaaaaaaa 0:05.000 0:02.000
style: Default
> Reversed

@bbbbbbbb 0:03.000 0:04.000
style: DoesNotExist
> Missing style

@dddddddd 0:04.000 0:05.000
style: Shared
> Uses included style
";
    let project = Project::new("semantics", &[("main.hss", MAIN), ("inc.hss", INC)]);
    let compiled = project
        .compile("main.hss", "out.ass", Target::Export(ExportFormat::Ass))
        .unwrap();

    assert!(compiled.warnings.iter().any(|w| matches!(
        &w.kind,
        ProblemKind::Source(HssDiagnosticKind::UnknownField { key }) if key == "fakestylekey"
    )));
    assert!(!compiled.warnings.iter().any(|w| matches!(
        &w.kind,
        ProblemKind::Source(HssDiagnosticKind::UnknownField { key }) if key == "x-custom"
    )));
    assert!(compiled.warnings.iter().any(|w| matches!(
        &w.kind,
        ProblemKind::Source(HssDiagnosticKind::IncludeChaptersDropped { .. })
    )));
    assert!(compiled.semantic_warnings.iter().any(|w| {
        w.line == 9
            && matches!(
                &w.kind,
                SemanticWarningKind::ReversedTimestamp { start, end }
                    if start == "5" && end == "2"
            )
    }));
    assert!(compiled.semantic_warnings.iter().any(|w| {
        w.line == 14
            && matches!(
                &w.kind,
                SemanticWarningKind::UndefinedStyle { style } if style == "DoesNotExist"
            )
    }));
    assert!(!compiled.semantic_warnings.iter().any(|w| matches!(
        &w.kind,
        SemanticWarningKind::UndefinedStyle { style } if style == "Shared"
    )));

    let report = check_source(
        MAIN.as_bytes(),
        &project.0.join("main.hss"),
        Some(&project.0),
    );
    assert!(report.valid);
    for code in [
        "unknown_field",
        "include_chapters_dropped",
        "reversed_timestamp",
        "undefined_style",
    ] {
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == code && d.severity == CheckSeverity::Warning),
            "missing warning {code} in {:?}",
            report.diagnostics
        );
    }

    const DUP_SINGLE: &str = "HikariSub Source 1

[style Default]
font: 48 Arial

@aaaaaaaa 0:01.000 0:02.000
style: Default
> First

@aaaaaaaa 0:02.000 0:03.000
style: Default
> Second
";
    let dup_single = Project::new("dup-single", &[("single.hss", DUP_SINGLE)]);
    let single_compiled = dup_single
        .compile("single.hss", "out.ass", Target::Export(ExportFormat::Ass))
        .unwrap();
    assert!(single_compiled.warnings.iter().any(|w| matches!(
        &w.kind,
        ProblemKind::Source(HssDiagnosticKind::DuplicateId { .. })
    )));

    const DUP_INC: &str = "HikariSub Source 1

@aaaaaaaa 0:01.000 0:02.000
style: Default
> Included
";
    const DUP_ROOT: &str = "HikariSub Source 1
include: inc.hss

[style Default]
font: 48 Arial

@aaaaaaaa 0:02.000 0:03.000
style: Default
> Root
";
    let dup_cross = Project::new("dup-cross", &[("root.hss", DUP_ROOT), ("inc.hss", DUP_INC)]);
    let Err(CompileFailure::Refused { problems, .. }) =
        dup_cross.compile("root.hss", "out.ass", Target::Export(ExportFormat::Ass))
    else {
        panic!("cross-file duplicate id must fail compilation");
    };
    let (code, message, _) = describe_problem_with_hint(&problems[0], Some(DUP_ROOT.as_bytes()));
    assert_eq!(code, "include_duplicate_id");
    assert!(message.contains("aaaaaaaa"), "{message}");
    let cross_report = check_source(
        DUP_ROOT.as_bytes(),
        &dup_cross.0.join("root.hss"),
        Some(&dup_cross.0),
    );
    assert!(!cross_report.valid);
    assert!(
        cross_report
            .diagnostics
            .iter()
            .any(|d| d.code == "include_duplicate_id" && d.severity == CheckSeverity::Error),
        "{:?}",
        cross_report.diagnostics
    );

    const ONCE_AND_ALL_TEMPLATES: &str = "HikariSub Source 1

[style Custom]
font: 48 Arial

[template t2k2m7qa]
kind: code
class: once
style: Default
body:
  x = 1

[template t3k2m7qa]
class: syl
style: Default
all
body:
  {\\an5}

[template t4k2m7qa]
class: syl
style: MissingStyle
body:
  {\\an5}

@aaaaaaaa 0:01.000 0:02.000
style: Custom
> Hello
";
    let tpl_project = Project::new("once-all-templates", &[("tpl.hss", ONCE_AND_ALL_TEMPLATES)]);
    let tpl_report = check_source(
        ONCE_AND_ALL_TEMPLATES.as_bytes(),
        &tpl_project.0.join("tpl.hss"),
        Some(&tpl_project.0),
    );
    assert!(tpl_report.valid);
    let undef_styles: Vec<&str> = tpl_report
        .diagnostics
        .iter()
        .filter(|d| d.code == "undefined_style")
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(undef_styles, ["Undefined style `MissingStyle`."]);
}
