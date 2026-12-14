use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use hikari_ass::{ass_line_text, load_ass};
use hikari_document::SubtitleDocument;
use hikari_node_effects::{
    NodeEffectOptions, NodeEffectRun, document_graphs, graph_text, parse_graph, run_document_graph,
    validate_graph,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::LineFields;

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let chars = text.chars().count() as f64;
        Some(TextExtents {
            width: chars * style.font_size * 0.55 * style.scale_x / 100.0,
            height: style.font_size * style.scale_y / 100.0,
            descent: style.font_size * 0.21,
            ext_lead: 0.0,
        })
    }
}

static MEASURE: FixedMeasure = FixedMeasure;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn document_with(graph_json: &str) -> SubtitleDocument {
    let graph = parse_graph(graph_json).unwrap_or_else(|e| panic!("{}: {}", e.node, e.message));
    let mut text =
        fs::read_to_string(repo().join("tests/backends/karaoke-presets/fixture.ass")).unwrap();
    let at = text.find("Dialogue: ").unwrap();
    text.insert_str(
        at,
        &format!(
            "Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,graph g,{}\n",
            graph_text(&graph)
        ),
    );
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn run(graph_json: &str, threads: usize) -> NodeEffectRun {
    let doc = document_with(graph_json);
    let line = document_graphs(&doc)
        .into_iter()
        .find(|g| g.name == "g")
        .unwrap()
        .line;
    run_document_graph(
        &doc,
        line,
        NodeEffectOptions {
            measure: Some(&MEASURE),
            threads,
            ..NodeEffectOptions::default()
        },
    )
    .unwrap()
}

fn lines_of(run: &NodeEffectRun) -> Vec<String> {
    run.lines
        .iter()
        .map(|line| {
            let mut out = Vec::new();
            ass_line_text(line, &line.view(), b"", &mut out);
            String::from_utf8(out).unwrap()
        })
        .collect()
}

fn texture_graph(source: &str, levels_fields: &str) -> String {
    texture_graph_wired(source, "", levels_fields)
}

fn texture_graph_wired(source: &str, source_wires: &str, levels_fields: &str) -> String {
    format!(
        r##"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each", "fields": {{"unit": "syl"}}}},
    {{"id": "tex", {source}}},
    {{"id": "lv", "type": "units.texture_levels", "fields": {levels_fields}}},
    {{"id": "an", "type": "tags.tag", "fields": {{"tag": "raw", "text": "\\an7\\pos(0,0)"}}}},
    {{"id": "c", "type": "tags.tag", "fields": {{"tag": "1c"}}}},
    {{"id": "clipped", "type": "tags.tag", "fields": {{"tag": "1c"}}}},
    {{"id": "fill", "type": "output.emit", "fields": {{"order": 1}}}},
    {{"id": "text", "type": "output.emit", "fields": {{"order": 2}}}}],
  "wires": [
    {{"from": "syl.units", "to": "lv.units"}}, {{"from": "tex.texture", "to": "lv.texture"}},
    {{"from": "an.tags", "to": "c.before"}}, {{"from": "lv.colour", "to": "c.colour"}},
    {{"from": "lv.units", "to": "fill.units"}}, {{"from": "c.tags", "to": "fill.tags"}},
    {{"from": "lv.drawing", "to": "fill.drawing"}},
    {{"from": "lv.clip", "to": "clipped.before"}}, {{"from": "lv.colour", "to": "clipped.colour"}},
    {{"from": "lv.units", "to": "text.units"}}, {{"from": "clipped.tags", "to": "text.tags"}}{source_wires}]}}"##
    )
}

fn trace_graph(source: &str, source_wires: &str, trace_fields: &str) -> String {
    format!(
        r##"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each", "fields": {{"unit": "syl"}}}},
    {{"id": "tex", {source}}},
    {{"id": "tr", "type": "drawings.trace", "fields": {trace_fields}}},
    {{"id": "an", "type": "tags.tag", "fields": {{"tag": "raw", "text": "\\an7\\pos(0,0)"}}}},
    {{"id": "clip", "type": "tags.tag", "fields": {{"tag": "clip"}}}},
    {{"id": "fill", "type": "output.emit", "fields": {{"order": 1}}}},
    {{"id": "text", "type": "output.emit", "fields": {{"order": 2}}}}],
  "wires": [
    {{"from": "syl.units", "to": "tr.units"}}, {{"from": "tex.texture", "to": "tr.texture"}},
    {{"from": "syl.units", "to": "fill.units"}}, {{"from": "an.tags", "to": "fill.tags"}},
    {{"from": "tr.drawing", "to": "fill.drawing"}}, {{"from": "tr.drawing", "to": "clip.drawing"}},
    {{"from": "syl.units", "to": "text.units"}}, {{"from": "clip.tags", "to": "text.tags"}}{source_wires}]}}"##
    )
}

const SOURCES: &[(&str, &str, &str)] = &[
    (
        "noise",
        r#""type": "textures.noise", "fields": {"size": 60, "seed": 3}"#,
        "",
    ),
    (
        "value",
        r#""type": "textures.noise", "fields": {"kind": "value", "octaves": 1, "size": 40, "space": "unit", "scope": "unit"}"#,
        "",
    ),
    (
        "stripes",
        r#""type": "textures.pattern", "fields": {"shape": "stripes", "size": 24, "angle": 30}"#,
        "",
    ),
    (
        "checkers",
        r#""type": "textures.pattern", "fields": {"shape": "checkers", "size": 40, "space": "unit"}"#,
        "",
    ),
    (
        "rings",
        r#""type": "textures.pattern", "fields": {"shape": "rings", "size": 30, "from": [640, 80]}"#,
        "",
    ),
    (
        "radial",
        r#""type": "textures.pattern", "fields": {"shape": "radial", "from": [640, 60], "to": [900, 60]}"#,
        "",
    ),
    (
        "linear",
        r#""type": "textures.pattern", "fields": {"shape": "linear", "from": [300, 0], "to": [1000, 0]}"#,
        "",
    ),
    (
        "cells-distance",
        r#""type": "textures.cells", "fields": {"size": 50, "seed": 2}"#,
        "",
    ),
    (
        "cells-edge",
        r#""type": "textures.cells", "fields": {"output": "edge", "size": 40, "jitter": 0.7, "space": "unit", "scope": "unit"}"#,
        "",
    ),
    (
        "cells-cell",
        r#""type": "textures.cells", "fields": {"output": "cell", "size": 30, "offset": [7, 3]}"#,
        "",
    ),
    (
        "mix",
        r#""type": "textures.mix", "fields": {"op": "multiply"}}, {"id": "ta", "type": "textures.noise", "fields": {"size": 60, "seed": 3}}, {"id": "tb", "type": "textures.pattern", "fields": {"shape": "stripes", "size": 24, "angle": 30}"#,
        r#",
    {"from": "ta.texture", "to": "tex.a"}, {"from": "tb.texture", "to": "tex.b"}"#,
    ),
    (
        "adjust",
        r#""type": "textures.adjust", "fields": {"low": 0.3, "high": 0.7, "invert": true}}, {"id": "ta", "type": "textures.cells", "fields": {"output": "edge", "size": 45}"#,
        r#",
    {"from": "ta.texture", "to": "tex.texture"}"#,
    ),
];

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn golden_cases() -> Vec<(String, String)> {
    let mut cases = Vec::new();
    for (name, source, wires) in SOURCES {
        for region in ["line", "unit", "frame"] {
            for layers in ["stacked", "banded"] {
                for mode in ["smooth", "blocky"] {
                    let fields = format!(
                        r##"{{"levels": 3, "region": "{region}", "layers": "{layers}", "mode": "{mode}", "padding": 4, "cell": 6, "colours": ["#FF0000", "#00FF00", "#0000FF"]}}"##
                    );
                    cases.push((
                        format!("{name}-{region}-{layers}-{mode}"),
                        texture_graph_wired(source, wires, &fields),
                    ));
                }
            }
        }
    }
    for (name, source, wires) in [&SOURCES[2], &SOURCES[10]] {
        for region in ["line", "unit", "frame"] {
            for mode in ["smooth", "blocky"] {
                let fields = format!(
                    r#"{{"threshold": 0.4, "region": "{region}", "mode": "{mode}", "padding": 4, "cell": 6}}"#
                );
                cases.push((
                    format!("trace-{name}-{region}-{mode}"),
                    trace_graph(source, wires, &fields),
                ));
            }
        }
    }
    cases
}

#[test]
fn every_texture_region_layering_and_mode_matches_its_golden() {
    let mut actual = String::new();
    for (case, graph) in golden_cases() {
        let ran = run(&graph, 1);
        assert!(ran.problems.is_empty(), "{case}: {:?}", ran.problems);
        let lines = lines_of(&ran);
        assert!(!lines.is_empty(), "{case} wrote nothing");
        let all = lines.join("\n");
        writeln!(
            actual,
            "{case}\t{}\t{}\t{:016x}",
            lines.len(),
            all.len(),
            fnv64(all.as_bytes())
        )
        .unwrap();
    }
    let path = repo().join("tests/fixtures/node-textures/goldens.tsv");
    if std::env::var_os("HIKARI_BLESS").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap_or_default();
    for (want, got) in expected.lines().zip(actual.lines()) {
        assert_eq!(got, want);
    }
    assert_eq!(expected.lines().count(), actual.lines().count());
}

#[test]
fn the_same_graph_gives_the_same_bytes_on_every_run_and_thread_count() {
    let graph = texture_graph(
        SOURCES[0].1,
        r#"{"levels": 4, "region": "frame", "cell": 8}"#,
    );
    let one = lines_of(&run(&graph, 1));
    assert!(one.len() > 8);
    assert_eq!(one, lines_of(&run(&graph, 1)));
    assert_eq!(one, lines_of(&run(&graph, 4)));
}

#[test]
fn a_traced_level_fills_with_a_drawing_and_clips_text_with_the_same_outline() {
    let lines = lines_of(&run(
        &texture_graph(
            SOURCES[2].1,
            r##"{"levels": 2, "layers": "banded", "colours": ["#000000", "#FFFFFF"]}"##,
        ),
        1,
    ));
    let fill = lines.iter().find(|l| l.contains("\\p1}m ")).unwrap();
    assert!(fill.contains("\\an7\\pos(0,0)"));
    let drawing = &fill[fill.find("}m ").unwrap() + 1..];
    assert!(
        drawing
            .split_whitespace()
            .all(|t| t == "m" || t == "l" || t.parse::<i64>().is_ok())
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains(&format!("\\clip({drawing})")))
    );
}

#[test]
fn texture_levels_reports_each_levels_place_and_colour() {
    let graph = texture_graph(
        r#""type": "textures.pattern", "fields": {"shape": "linear", "from": [0, 0], "to": [1280, 0]}"#,
        r##"{"levels": 3, "region": "frame", "colours": ["#FF0000", "#0000FF"]}"##,
    );
    let lines = lines_of(&run(&graph, 1));
    let colours: Vec<&str> = lines
        .iter()
        .filter(|l| l.contains("\\p1"))
        .take(3)
        .map(|l| {
            let at = l.find("\\1c").unwrap() + 3;
            &l[at..at + 10]
        })
        .collect();
    assert_eq!(colours, ["&H0000FF&\\", "&H800080&\\", "&HFF0000&\\"]);
}

#[test]
fn a_generated_line_over_256_kb_is_a_problem_at_the_texture_node_and_nothing_is_written() {
    let graph = texture_graph(
        r#""type": "textures.noise", "fields": {"size": 6, "octaves": 4}"#,
        r#"{"levels": 4, "region": "frame", "cell": 1, "tolerance": 0}"#,
    );
    let ran = run(&graph, 1);
    assert!(
        ran.problems
            .iter()
            .any(|p| p.node == "lv" && p.message.contains("256 KB")),
        "{:?}",
        ran.problems
    );
    assert!(ran.lines.iter().all(|l| l.text.len() <= 256 * 1024));
}

#[test]
fn sample_reads_the_texture_at_a_point() {
    let graph = r##"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl"}},
    {"id": "info", "type": "units.info"},
    {"id": "tex", "type": "textures.pattern", "fields": {"shape": "linear", "from": [0, 0], "to": [1280, 0]}},
    {"id": "at", "type": "values.point"},
    {"id": "s", "type": "textures.sample"},
    {"id": "a", "type": "tags.tag", "fields": {"tag": "fscx"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "info.left", "to": "at.x"}, {"from": "info.top", "to": "at.y"},
    {"from": "tex.texture", "to": "s.texture"}, {"from": "at.point", "to": "s.point"},
    {"from": "s.value", "to": "a.value"}, {"from": "syl.units", "to": "emit.units"},
    {"from": "a.tags", "to": "emit.tags"}]}"##;
    let lines = lines_of(&run(graph, 1));
    let values: Vec<f64> = lines
        .iter()
        .map(|l| {
            let at = l.find("\\fscx").unwrap() + 5;
            let rest = &l[at..];
            rest[..rest.find(['\\', '}']).unwrap()].parse().unwrap()
        })
        .collect();
    assert!(values.iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(values.windows(2).any(|w| w[0] < w[1]));
}

#[test]
fn texture_ports_take_only_textures_and_must_be_wired() {
    let unwired = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "lv", "type": "units.texture_levels"},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "syl.units", "to": "lv.units"}, {"from": "lv.units", "to": "emit.units"}]}"#;
    let problems = validate_graph(&parse_graph(unwired).unwrap());
    assert!(
        problems.iter().any(|p| p.node == "lv"
            && p.port == "texture"
            && p.message == "needs a texture wired in"),
        "{problems:?}"
    );
    let mismatched = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "tex", "type": "textures.noise"},
    {"id": "a", "type": "tags.tag", "fields": {"tag": "fscx"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "tex.texture", "to": "a.value"}, {"from": "syl.units", "to": "emit.units"},
    {"from": "a.tags", "to": "emit.tags"}]}"#;
    let problems = validate_graph(&parse_graph(mismatched).unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.node == "a" && p.message == "takes Number, not Texture"),
        "{problems:?}"
    );
}
