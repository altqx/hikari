use crate::{Inputs, Made, WholeFile, generated_line, graph_code};
use hikari_hss::{
    CompileError, GeneratedAssLine, GeneratorContext, GeneratorFailure, GraphBlock, HssBlock,
    HssId, MadePlace,
};
use hikari_hss_session::shown_style_name;
use hikari_node_effects::karaoke_layout::Resolution;
use hikari_node_effects::{
    AudioPeaksInput, BlockSeeds, GeneratedPlace, NodeEffectOptions, NodeEffectProblem,
    NodeEffectProgress, NodeEffectRun, NodeGraph, ProblemSeverity, chosen_sources_with,
    parse_graph, run_node_effect,
};
use hikari_subtitle::{LineId, StyleRecord};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

type BySource = HashMap<HssId, Result<Vec<GeneratedAssLine>, GeneratorFailure>>;
type OneGraph = Arc<OnceLock<Result<BySource, GeneratorFailure>>>;

/// Each graph runs once for the whole file, as Apply does on an `.ass`.
#[derive(Default)]
struct Runs(Mutex<HashMap<HssId, OneGraph>>);

pub(crate) fn lines(
    graph: &GraphBlock,
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Made {
    let runs = ctx.run.shared::<Runs>();
    let run = {
        let mut runs = runs.0.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(runs.entry(graph.id.clone()).or_default())
    };
    let by_source = run
        .get_or_init(|| run_graph(graph, ctx, inputs))
        .as_ref()
        .map_err(Clone::clone)?;
    let made = source.id().and_then(|id| by_source.get(id)).cloned();
    made.unwrap_or_else(|| Ok(Vec::new())).map(Some)
}

fn run_graph(
    block: &GraphBlock,
    ctx: &GeneratorContext<'_>,
    inputs: &Inputs,
) -> Result<BySource, GeneratorFailure> {
    let mut graph = parse_graph(&block.body.join("\n"))
        .map_err(|problem| GeneratorFailure::Script(words(&problem.node, &problem.message)))?;
    if graph_code(block).is_some_and(|code| !inputs.lua.allows(&code)) {
        return Err(GeneratorFailure::LuaNotAllowed);
    }
    let file = WholeFile::of(ctx).map_err(|error| match error {
        CompileError::Generator { failure, .. } => failure,
        other => GeneratorFailure::Script(other.to_string()),
    })?;
    let fallback = HssId::parse("aaaaaaaa").map_err(|_| GeneratorFailure::Field("seed".into()))?;
    let seeds = BlockSeeds::new(block, ctx.doc.header.seed.as_ref().unwrap_or(&fallback));
    graph.seed = seeds.of_graph(graph.seed);
    graph.all_styles |= block.style.is_none();

    let block_of: HashMap<LineId, &HssId> = file.lines().iter().map(|(l, id)| (*l, id)).collect();
    let line_seeds: BTreeMap<LineId, u64> = file
        .lines()
        .iter()
        .map(|(line, source)| (*line, seeds.of_source(source)))
        .collect();
    let run = run(block, &graph, &file, &block_of, line_seeds, inputs);
    if inputs.stop.is_stopped() {
        return Err(GeneratorFailure::Stopped);
    }
    let is_error = |problem: &&NodeEffectProblem| problem.severity == ProblemSeverity::Error;
    let errors = run.problems.iter().filter(is_error);
    if let Some(problem) = errors.clone().find(|problem| problem.line.is_none()) {
        return Err(failure(problem));
    }
    for fields in run.styles {
        ctx.run.add_style(StyleRecord {
            name: fields.first().cloned().unwrap_or_default(),
            fields,
            inserted: true,
            edited: true,
            ..StyleRecord::default()
        });
    }
    let parts = karaoke_parts(ctx.blocks, &file);
    let mut by_source = BySource::new();
    for (line, place) in run.lines.iter().zip(&run.places) {
        if let Some(source) = block_of.get(&line.generated_from())
            && let Ok(lines) = by_source
                .entry((*source).clone())
                .or_insert_with(|| Ok(Vec::new()))
        {
            lines.push(GeneratedAssLine {
                place: Some(made_place(
                    &block.id,
                    parts.get(&line.generated_from()).copied(),
                    place,
                )),
                ..generated_line(line)
            });
        }
    }
    for problem in errors {
        if let Some(source) = problem.line.and_then(|line| block_of.get(&line)) {
            by_source
                .entry((*source).clone())
                .and_modify(|made| {
                    if made.is_ok() {
                        *made = Err(failure(problem));
                    }
                })
                .or_insert_with(|| Err(failure(problem)));
        }
    }
    Ok(by_source)
}

fn run(
    block: &GraphBlock,
    graph: &NodeGraph,
    file: &WholeFile,
    block_of: &HashMap<LineId, &HssId>,
    line_seeds: BTreeMap<LineId, u64>,
    inputs: &Inputs,
) -> NodeEffectRun {
    let style = &shown_style_name(block.style.as_deref().unwrap_or_default());
    let document = file.document();
    let services = &inputs.services;
    let progress = NodeEffectProgress {
        stop: inputs.stop.flag(),
        ..NodeEffectProgress::default()
    };
    let options = NodeEffectOptions {
        measure: services.text.as_deref(),
        lua: services.lua_nodes.as_deref(),
        audio: services.audio.as_ref().map(|audio| AudioPeaksInput {
            port: audio.port.as_ref(),
            identity: audio.identity.clone(),
        }),
        glyphs: services.glyphs.as_deref(),
        images: services.images.as_deref(),
        video: inputs.video_size.and_then(|(width, height)| {
            Some(Resolution {
                width: width.try_into().ok()?,
                height: height.try_into().ok()?,
            })
        }),
        sources: chosen_sources_with(&document, &block.name, style, graph, &|line| {
            block_of.get(&line).map(|id| id.to_string())
        }),
        line_seeds,
        trust_lua: true,
        threads: 0,
        cache: services.graph_cache.as_deref(),
        progress: Some(&progress),
        wants_places: true,
        ..NodeEffectOptions::default()
    };
    run_node_effect(&document, &block.name, style, graph, options)
}

/// Which of a karaoke block's Lines is its kanji or its translation.
fn karaoke_parts(blocks: &[HssBlock], file: &WholeFile) -> HashMap<LineId, &'static str> {
    let mut left: HashMap<&HssId, Vec<&'static str>> = HashMap::new();
    for block in blocks {
        if let HssBlock::Karaoke(karaoke) = block {
            let mut words = vec![""];
            words.extend((!karaoke.kanji.is_empty()).then_some("kanji"));
            words.extend(karaoke.translation.is_some().then_some("translation"));
            words.reverse();
            left.insert(&karaoke.id, words);
        }
    }
    let part = |(line, source): &(LineId, HssId)| Some((*line, left.get_mut(source)?.pop()?));
    let parts = file.lines().iter().filter_map(part);
    parts.filter(|(_, word)| !word.is_empty()).collect()
}

fn made_place(by: &HssId, part: Option<&str>, place: &GeneratedPlace) -> MadePlace {
    let mut made = MadePlace::new(by.clone()).node(&place.emit);
    if let Some(part) = part {
        made = made.word(part);
    }
    for (word, number) in &place.units {
        made = made.number(word, *number);
    }
    for (node, number) in &place.loops {
        made = made.named("loop", node, *number);
    }
    match &place.unit_text {
        Some(text) => made.unit(text),
        None => made,
    }
}

fn failure(problem: &NodeEffectProblem) -> GeneratorFailure {
    GeneratorFailure::Script(words(&problem.node, &problem.message))
}

fn words(node: &str, message: &str) -> String {
    if node.is_empty() {
        message.to_owned()
    } else {
        format!("{node}: {message}")
    }
}

#[cfg(test)]
mod tests {
    use crate::{Generators, Inputs, LuaPermission, Services};
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_hss::{
        CompileError, CompileOptions, CompiledAss, GeneratorFailure, HssDiagnosticKind, HssId,
        compile_to_ass, derive_line_seed, parse_hss,
    };
    use hikari_hss_session::open_hss;
    use hikari_node_effects::{
        NodeEffectOptions, document_graphs, file_run, parse_graph, run_node_effect,
    };
    use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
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

    const SPARKLES: &str = r#"{"format": 1, "seed": 7, "nodes": [
  {"id": "syl", "type": "units.for_each"},
  {"id": "info", "type": "units.info"},
  {"id": "rise", "type": "math.random", "fields": {"min": 0, "max": 1000, "scope": "SCOPE"}},
  {"id": "fsp", "type": "tags.tag", "fields": {"tag": "fsp"}},
  {"id": "nr", "type": "tags.tag", "fields": {"tag": "blur"}},
  {"id": "emit", "type": "output.emit"}],
  "wires": [
  {"from": "rise.value", "to": "fsp.value"},
  {"from": "info.line_index", "to": "nr.value"}, {"from": "fsp.tags", "to": "nr.before"},
  {"from": "syl.units", "to": "emit.units"}, {"from": "nr.tags", "to": "emit.tags"}]}"#;

    fn file(graph: &str, lines: &str) -> String {
        let body: String = graph.lines().map(|line| format!("  {line}\n")).collect();
        format!(
            "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n[style Romaji]\nfont: 60 Arial\n\n[style Plain]\nfont: 60 Arial\n\n[graph h3m6k2qa] Sparkles\nstyle: Romaji\nbody:\n{body}\n{lines}"
        )
    }

    fn karaoke(id: &str, start: &str) -> String {
        format!("[karaoke {id}] {start}:00 {start}:02\nstyle: Romaji\n~ 0 sa\n~ 50 ku\n\n")
    }

    fn compiled(source: &str, lua: LuaPermission) -> Result<CompiledAss, CompileError> {
        let generators = Generators {
            inputs: Inputs {
                lua,
                services: Services {
                    text: Some(Arc::new(Boxes)),
                    ..Services::default()
                },
                ..Inputs::default()
            },
        };
        let doc = parse_hss(source.as_bytes()).document;
        compile_to_ass(&doc, None, &generators, &CompileOptions::default())
    }

    fn texts(compiled: &CompiledAss) -> Vec<String> {
        let text =
            |line: &hikari_hss::ass::AssEvent| String::from_utf8_lossy(&line.text).into_owned();
        compiled.document.lines().map(text).collect()
    }

    #[test]
    fn a_graph_makes_the_lines_it_makes_in_an_ass() {
        let graph = SPARKLES.replace("SCOPE", "graph");
        let source = file(
            &graph,
            &(karaoke("p7d4n2ce", "1") + &karaoke("p7d4n2cf", "2")),
        );
        let made = compiled(&source, LuaPermission::Denied).expect("it compiles");

        let options = CompileOptions {
            include_sources_for_aegisub: true,
            ..CompileOptions::default()
        };
        let doc = parse_hss(source.as_bytes()).document;
        let ass = compile_to_ass(&doc, None, &hikari_hss::NoopGeneratorProvider, &options);
        let mut ass =
            SubtitleDocument::new(load_ass(&ass.expect("it compiles").ass_bytes).document);
        ass.remove_lines_if(|line| !line.comment);
        let mut graph = parse_graph(&graph).expect("it reads");
        let id = |text| HssId::parse(text).expect("an id");
        graph.seed = derive_line_seed(&id("a2b3c4d5"), &id("h3m6k2qa"), None) as i64 + 7;
        let options = NodeEffectOptions {
            measure: Some(&Boxes),
            ..NodeEffectOptions::default()
        };
        let applied = run_node_effect(&ass, "Sparkles", "Romaji", &graph, options);
        let applied: Vec<String> = applied
            .lines
            .iter()
            .map(|line| String::from_utf8_lossy(&line.text).into_owned())
            .collect();
        assert_eq!(applied.len(), 4);
        assert_eq!(
            texts(&made),
            applied,
            "and no karaoke Line is left to show twice"
        );
    }

    #[test]
    fn a_graph_finds_a_style_that_has_a_comma_in_its_name() {
        let graph = SPARKLES.replace("SCOPE", "graph");
        let plain = file(&graph, &karaoke("p7d4n2ce", "1"));
        let comma = plain.replace("Romaji", "Romaji, top");
        let made =
            |source: &str| texts(&compiled(source, LuaPermission::Denied).expect("compiles"));
        assert_eq!(made(&comma), made(&plain));
    }

    #[test]
    fn a_line_with_an_effect_gets_no_lines_from_a_graph_and_the_file_says_so() {
        let graph = SPARKLES.replace("SCOPE", "graph").replacen(
            '{',
            r#"{"target": "lines", "sources": [{"id": "k3m5x2qa"}], "#,
            1,
        );
        let line = "@k3m5x2qa 0:01 0:02\nstyle: Plain\n> Bakery\n\n";
        let effect = "[effect e2a3b4c5] gradient\nsource: k3m5x2qa\nmode: by-char\ntag: 1c &H000000FF &H00FF0000\n";
        let made =
            |source: &str| texts(&compiled(source, LuaPermission::Denied).expect("compiles"));
        let both = file(&graph, &format!("{line}{effect}"));
        let effect_only = both.replace("k3m5x2qa\"", "k3m5x2qb\"");
        assert_eq!(made(&both), made(&effect_only));
        assert_ne!(made(&both), made(&file(&graph, line)));

        let told = |source: &str| {
            let found = parse_hss(source.as_bytes()).diagnostics.into_iter();
            let is_second =
                |kind: &_| matches!(kind, HssDiagnosticKind::DuplicateGeneratorForLine { .. });
            found
                .filter(|d| is_second(&d.kind))
                .map(|d| d.pos.line)
                .collect::<Vec<_>>()
        };
        let block = both.lines().position(|line| line.starts_with("[graph"));
        assert_eq!(told(&both), [block.expect("a graph") + 1]);
        assert!(told(&effect_only).is_empty());
        let by_style = file(
            &SPARKLES.replace("SCOPE", "graph"),
            &format!("{line}{effect}"),
        );
        let by_style = by_style.replace("style: Plain", "style: Romaji");
        assert!(told(&by_style).is_empty(), "its style may have other Lines");
        assert_eq!(made(&by_style), made(&both));
        let sung = by_style.replace("Bakery", "{\\k50}Ba{\\k50}kery");
        assert_eq!(told(&sung).len(), 1);
    }

    #[test]
    fn a_source_keeps_its_random_numbers_when_other_lines_change() {
        let graph = SPARKLES
            .replace("SCOPE", "line")
            .replace("info.line_index", "info.i");
        let first = karaoke("p7d4n2ce", "1");
        let twin = karaoke("p7d4n2cf", "1");
        let alone =
            texts(&compiled(&file(&graph, &first), LuaPermission::Denied).expect("compiles"));
        let source = file(&graph, &format!("{twin}{first}"));
        let both = texts(&compiled(&source, LuaPermission::Denied).expect("compiles"));
        assert_eq!(both[2..], alone[..]);
        assert_ne!(both[..2], alone[..], "a twin with another id draws its own");
    }

    #[test]
    fn a_preview_in_the_document_draws_what_the_file_makes() {
        let graph = SPARKLES.replace("SCOPE", "line");
        let template =
            "[template t5w7r2ba]\nclass: line\nstyle: Plain\ntemplater: karaok\nbody:\n  x\n\n";
        let lines = karaoke("p7d4n2ce", "1") + &karaoke("p7d4n2cf", "2");
        let source = file(&graph, &(template.to_owned() + &lines));
        let made = compiled(&source, LuaPermission::Denied).expect("it compiles");

        let document = SubtitleDocument::new(open_hss(source.as_bytes(), None).document);
        let stored = document_graphs(&document).remove(0);
        let mut graph = stored.graph.expect("it reads");
        let sources = document.lines().map(|line| line.id);
        let run = file_run(&document, stored.line, graph.seed, sources).expect("a .hss");
        graph.seed = run.seed;
        let options = NodeEffectOptions {
            measure: Some(&Boxes),
            line_seeds: run.line_seeds,
            before_lines: run.before_lines.as_ref(),
            ..NodeEffectOptions::default()
        };
        let shown = run_node_effect(&document, &stored.name, &stored.style, &graph, options);
        let shown = shown.lines.iter().map(|line| line.text.clone());
        let made = made.document.lines().map(|line| line.text.clone());
        assert_eq!(made.collect::<Vec<_>>(), shown.collect::<Vec<_>>());
    }

    #[test]
    fn lua_nodes_wait_for_the_users_yes() {
        let graph = r#"{"format": 1, "seed": 0, "nodes": [
  {"id": "code", "type": "lua.code", "fields": {"code": "return {}"}}], "wires": []}"#;
        let source = file(graph, &karaoke("p7d4n2ce", "1"));
        let refused = compiled(&source, LuaPermission::Denied).expect_err("it has Lua");
        let CompileError::Generator { block, failure, .. } = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(
            (block.as_str(), failure),
            ("h3m6k2qa", GeneratorFailure::LuaNotAllowed)
        );
    }
}
