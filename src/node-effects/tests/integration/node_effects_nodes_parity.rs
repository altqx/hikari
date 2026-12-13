use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use hikari_ass::{ass_line_text, load_ass};
use hikari_document::SubtitleDocument;
use hikari_node_effects::random::{RandomPlace, RandomScope, scope_named, seed};
use hikari_node_effects::{
    AudioPeaksInput, GraphNode, GraphProblem, NodeEffectOptions, NodeEffectRun, NodeGraph,
    PortType, document_graphs, graph_text, node_ports, parse_graph, run_document_graph,
    validate_graph,
};
use hikari_seams::{
    AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, TextExtents, TextMeasurePort,
    TextMeasureStyle,
};
use hikari_subtitle::{Line, LineFields, LineId};

struct FakeMeasure;

static DEFAULT_MEASURE: FakeMeasure = FakeMeasure;

impl TextMeasurePort for FakeMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let size = style.font_size;
        let scale_x = style.scale_x / 100.0;
        let scale_y = style.scale_y / 100.0;
        let spacing = style.spacing;
        let mut ems = 0.0_f64;
        let mut chars = 0usize;
        for ch in text.chars() {
            ems += if u32::from(ch) >= 0x2E80 { 1.0 } else { 0.55 };
            chars += 1;
        }
        Some(TextExtents {
            width: ems * size * scale_x + spacing * chars as f64,
            height: size * scale_y,
            descent: size * 0.21,
            ext_lead: 0.0,
        })
    }
}

struct LoadingAudio;

impl AudioPeaksPort for LoadingAudio {
    fn sample_rate(&self) -> Option<u32> {
        None
    }

    fn peaks(
        &self,
        _start_ms: i64,
        _end_ms: i64,
        _buckets: usize,
    ) -> Result<AudioPeakBuckets, AudioPeaksError> {
        Err(AudioPeaksError::Loading)
    }
}

fn presets_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/backends/karaoke-presets")
}

fn read_preset_fixture(file: &str) -> String {
    let path = presets_dir().join(file);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn format_ass_line(line: &Line) -> String {
    let mut out = Vec::new();
    ass_line_text(line, &line.view(), b"", &mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn graph_of(json_str: &str) -> NodeGraph {
    parse_graph(json_str).unwrap_or_else(|e| panic!("parse_graph failed: {} {}", e.node, e.message))
}

fn comment_line(effect: &str, body: &str) -> String {
    format!("Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,{effect},{body}\n")
}

fn fixture_with(lines: &str) -> SubtitleDocument {
    let mut fixture = read_preset_fixture("fixture.ass");
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.insert_str(pos, lines);
    load_doc(&fixture)
}

fn graph_line_of(doc: &SubtitleDocument, name: &str) -> LineId {
    document_graphs(doc)
        .into_iter()
        .find(|g| g.name == name)
        .unwrap_or_else(|| panic!("no graph named {name}"))
        .line
}

fn lines_of(run: &NodeEffectRun) -> Vec<String> {
    run.lines.iter().map(format_ass_line).collect()
}

fn run_graph(
    doc: &SubtitleDocument,
    name: &str,
    mut options: NodeEffectOptions<'_>,
) -> NodeEffectRun {
    if options.measure.is_none() {
        options.measure = Some(&DEFAULT_MEASURE);
    }
    let id = graph_line_of(doc, name);
    let run = run_document_graph(doc, id, options).expect("graph line must exist");
    assert!(run.ran, "run failed: {:?}", run.problems);
    assert!(
        run.problems.is_empty(),
        "unexpected problems: {:?}",
        run.problems
    );
    run
}

fn run_on(graph_json: &str, options: NodeEffectOptions<'_>) -> Vec<String> {
    let doc = fixture_with(&comment_line("graph g", &graph_text(&graph_of(graph_json))));
    lines_of(&run_graph(&doc, "g", options))
}

fn run_on_default(graph_json: &str) -> Vec<String> {
    run_on(graph_json, NodeEffectOptions::default())
}

fn run_on_karaoke(graph_json: &str, karaoke: &str, times: &str) -> Vec<String> {
    let mut fixture = read_preset_fixture("fixture.ass");
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.truncate(pos);
    fixture.push_str(&comment_line("graph g", &graph_text(&graph_of(graph_json))));
    fixture.push_str(&format!("Dialogue: 0,{times},Romaji,,0,0,0,,{karaoke}\n"));
    let doc = load_doc(&fixture);
    lines_of(&run_graph(&doc, "g", NodeEffectOptions::default()))
}

fn numbers_after(line: &str, tag: &str) -> Vec<f64> {
    let needle = format!("{tag}(");
    let Some(at) = line.find(&needle) else {
        return Vec::new();
    };
    let rest = &line[at + needle.len()..];
    let end = rest.find(')').unwrap_or(rest.len());
    rest[..end]
        .split(',')
        .filter_map(|part| part.trim().parse::<f64>().ok())
        .collect()
}

fn between(line: &str, from: &str, to: char) -> String {
    let Some(at) = line.find(from) else {
        return String::new();
    };
    let rest = &line[at + from.len()..];
    let stop = rest.find([to, '\\', '}']).unwrap_or(rest.len());
    rest[..stop].to_owned()
}

const STRIPS_GRAPH: &str = r##"{"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "strip", "type": "units.clip_gradient", "fields": {"strips": 4, "colours": ["#FF0000", "#0000FF"], "padding": 2}},
    {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "line.units", "to": "strip.units"}, {"from": "strip.clip", "to": "c.before"},
    {"from": "strip.colour", "to": "c.colour"}, {"from": "strip.units", "to": "emit.units"},
    {"from": "c.tags", "to": "emit.tags"}]}"##;

// parity: NodeEffectsClipGradient.SplitsEachUnitIntoStripsThatShareTheirEdges
#[test]
fn splits_each_unit_into_strips_that_share_their_edges() {
    let lines = run_on_default(STRIPS_GRAPH);
    assert_eq!(lines.len(), 3 * 4);
    for first in (0..lines.len()).step_by(4) {
        let mut clips: Vec<Vec<f64>> = Vec::new();
        for k in 0..4 {
            let c = numbers_after(&lines[first + k], "\\clip");
            assert_eq!(c.len(), 4, "{}", lines[first + k]);
            for &v in &c {
                assert_eq!(v, v.floor(), "{}", lines[first + k]);
            }
            assert!(c[0] < c[2]);
            if k > 0 {
                assert_eq!(c[1], clips[0][1]);
                assert_eq!(c[3], clips[0][3]);
                assert_eq!(clips[k - 1][2], c[0]);
            }
            clips.push(c);
        }
        assert_eq!(between(&lines[first], "\\1c", '\\'), "&H0000FF&");
        assert_eq!(between(&lines[first + 1], "\\1c", '\\'), "&H5500AA&");
        assert_eq!(between(&lines[first + 3], "\\1c", '\\'), "&HFF0000&");
    }
}

// parity: NodeEffectsClipGradient.StacksStripsDownAndPadsTheBox
#[test]
fn stacks_strips_down_and_pads_the_box() {
    let down = STRIPS_GRAPH.replace("\"strips\": 4", "\"strips\": 2, \"direction\": \"down\"");
    let unpadded = STRIPS_GRAPH.replace(", \"padding\": 2", "");
    let stacked = run_on_default(&down);
    let plain = run_on_default(&unpadded);
    let padded = run_on_default(STRIPS_GRAPH);
    assert_eq!(stacked.len(), 3 * 2);
    let a = numbers_after(&stacked[0], "\\clip");
    let b = numbers_after(&stacked[1], "\\clip");
    assert_eq!(a[3], b[1]);
    assert_eq!(a[0], b[0]);
    assert_eq!(a[2], b[2]);
    let p = numbers_after(&padded[0], "\\clip");
    let q = numbers_after(&plain[0], "\\clip");
    assert!(p[0] <= q[0] - 2.0);
    assert!(p[1] <= q[1] - 2.0);
}

fn array_graph(fields: &str, with_path: bool) -> String {
    let path_wire = if with_path {
        r#"{"from": "path.drawing", "to": "copy.path"}, "#
    } else {
        ""
    };
    format!(
        r#"{{"format": 1, "nodes": [
    {{"id": "line", "type": "units.for_each", "fields": {{"unit": "line"}}}},
    {{"id": "copy", "type": "units.array", "fields": {fields}}},
    {{"id": "path", "type": "drawings.shape", "fields": {{"shape": "m 0 0 l 100 0 100 50"}}}},
    {{"id": "pos", "type": "tags.tag", "fields": {{"tag": "pos"}}}},
    {{"id": "frz", "type": "tags.tag", "fields": {{"tag": "frz"}}}},
    {{"id": "emit", "type": "output.emit"}}],
  "wires": [
    {{"from": "line.units", "to": "copy.units"}}, {path_wire}{{"from": "copy.offset", "to": "pos.point"}}, {{"from": "pos.tags", "to": "frz.before"}},
    {{"from": "copy.angle", "to": "frz.value"}}, {{"from": "copy.units", "to": "emit.units"}},
    {{"from": "frz.tags", "to": "emit.tags"}}]}}"#
    )
}

fn places_of_first_line(lines: &[String], count: usize) -> Vec<String> {
    lines
        .iter()
        .take(count)
        .map(|l| {
            format!(
                "{} {}",
                between(l, "\\pos(", ')'),
                between(l, "\\frz", '\\')
            )
        })
        .collect()
}

// parity: NodeEffectsArray.CopiesOnAGridACircleAndAlongAPath
#[test]
fn copies_on_a_grid_a_circle_and_along_a_path() {
    let grid = run_on_default(&array_graph(
        r#"{"shape": "grid", "columns": 3, "rows": 2, "spacing": [10, 20]}"#,
        false,
    ));
    assert_eq!(grid.len(), 3 * 6);
    assert_eq!(
        places_of_first_line(&grid, 6),
        vec![
            "-10,-10 0",
            "0,-10 0",
            "10,-10 0",
            "-10,10 0",
            "0,10 0",
            "10,10 0"
        ]
    );
    let circle = run_on_default(&array_graph(
        r#"{"shape": "circle", "count": 4, "radius": 10, "start_angle": 0}"#,
        false,
    ));
    assert_eq!(circle.len(), 3 * 4);
    assert_eq!(
        places_of_first_line(&circle, 4),
        vec!["10,0 0", "0,-10 90", "-10,0 180", "0,10 270"]
    );
    let path = run_on_default(&array_graph(r#"{"shape": "path", "count": 4}"#, true));
    assert_eq!(path.len(), 3 * 4);
    assert_eq!(
        places_of_first_line(&path, 4),
        vec!["0,0 0", "50,0 0", "100,0 0", "100,50 -90"]
    );
}

// parity: NodeEffectsArray.APathNeedsADrawingOfLineAndCurveCommands
#[test]
fn a_path_needs_a_drawing_of_line_and_curve_commands() {
    let problems = validate_graph(&graph_of(&array_graph(r#"{"shape": "path"}"#, false)));
    assert_eq!(
        problems,
        vec![GraphProblem {
            node: "copy".to_owned(),
            port: "path".to_owned(),
            message: "needs a drawing wired in for a path".to_owned(),
        }]
    );
    let spline = array_graph(r#"{"shape": "path"}"#, true)
        .replace("m 0 0 l 100 0 100 50", "m 0 0 s 10 0 10 10 0 10");
    let doc = fixture_with(&comment_line("graph g", &graph_text(&graph_of(&spline))));
    let opts = NodeEffectOptions {
        measure: Some(&DEFAULT_MEASURE),
        ..Default::default()
    };
    let run = run_document_graph(&doc, graph_line_of(&doc, "g"), opts).unwrap();
    assert!(run.lines.is_empty());
    assert!(!run.problems.is_empty());
    assert_eq!(
        run.problems[0].message,
        "uses a path command other than m, n, l and b"
    );
}

fn particle_graph(graph_seed: i64, area: &str) -> String {
    format!(
        r#"{{"format": 1, "seed": {graph_seed}, "nodes": [
    {{"id": "syl", "type": "units.for_each"}},
    {{"id": "spark", "type": "units.particles", "fields": {{"count": 5, "width": 40, "height": 20, "area": "{area}"}}}},
    {{"id": "pos", "type": "tags.tag", "fields": {{"tag": "pos"}}}},
    {{"id": "fade", "type": "tags.tag", "fields": {{"tag": "alpha"}}}},
    {{"id": "scale", "type": "math.calculate", "fields": {{"op": "multiply", "b": 255}}}},
    {{"id": "emit", "type": "output.emit"}}],
  "wires": [
    {{"from": "syl.units", "to": "spark.units"}}, {{"from": "spark.offset", "to": "pos.point"}},
    {{"from": "pos.tags", "to": "fade.before"}}, {{"from": "spark.random", "to": "scale.a"}},
    {{"from": "scale.result", "to": "fade.alpha"}}, {{"from": "spark.units", "to": "emit.units"}},
    {{"from": "fade.tags", "to": "emit.tags"}}]}}"#
    )
}

// parity: NodeEffectsParticles.SpreadWithinTheirAreaFromTheSeedAlone
#[test]
fn spread_within_their_area_from_the_seed_alone() {
    let a = run_on(
        &particle_graph(3, "rectangle"),
        NodeEffectOptions {
            threads: 1,
            ..Default::default()
        },
    );
    assert_eq!(a.len(), 17 * 5);
    assert_eq!(
        a,
        run_on(
            &particle_graph(3, "rectangle"),
            NodeEffectOptions {
                threads: 4,
                ..Default::default()
            }
        )
    );
    assert_ne!(
        a,
        run_on(
            &particle_graph(4, "rectangle"),
            NodeEffectOptions {
                threads: 1,
                ..Default::default()
            }
        )
    );
    let mut places = BTreeSet::new();
    for line in &a {
        let p = numbers_after(line, "\\pos");
        assert_eq!(p.len(), 2, "{line}");
        assert!(p[0].abs() <= 20.0, "{line}");
        assert!(p[1].abs() <= 10.0, "{line}");
        places.insert(between(line, "\\pos(", ')'));
    }
    assert!(places.len() > a.len() / 2);
    for line in run_on(
        &particle_graph(3, "ellipse"),
        NodeEffectOptions {
            threads: 1,
            ..Default::default()
        },
    ) {
        let p = numbers_after(&line, "\\pos");
        assert_eq!(p.len(), 2, "{line}");
        assert!(
            (p[0] / 20.0).powi(2) + (p[1] / 10.0).powi(2) <= 1.0 + 1e-3,
            "{line}"
        );
    }
}

// parity: NodeEffectsParticles.TheirValuesAreReadOnlyInsideTheirUnits
#[test]
fn their_values_are_read_only_inside_their_units() {
    let outside = particle_graph(0, "rectangle").replace(
        r#"{"from": "spark.units", "to": "emit.units"}"#,
        r#"{"from": "syl.units", "to": "emit.units"}"#,
    );
    assert_eq!(
        validate_graph(&graph_of(&outside)),
        vec![
            GraphProblem {
                node: "pos".to_owned(),
                port: "point".to_owned(),
                message: "reads spark.offset outside its units".to_owned(),
            },
            GraphProblem {
                node: "scale".to_owned(),
                port: "a".to_owned(),
                message: "reads spark.random outside its units".to_owned(),
            },
        ]
    );
}

fn peak_graph(fields: &str) -> String {
    format!(
        r#"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each"}},
    {{"id": "peak", "type": "audio.peaks", "fields": {fields}}},
    {{"id": "blur", "type": "tags.tag", "fields": {{"tag": "blur"}}}},
    {{"id": "emit", "type": "output.emit"}}],
  "wires": [
    {{"from": "syl.units", "to": "emit.units"}}, {{"from": "peak.level", "to": "blur.value"}},
    {{"from": "blur.tags", "to": "emit.tags"}}]}}"#
    )
}

fn blurs_of_first_line(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .take(7)
        .map(|l| between(l, "\\blur", '\\'))
        .collect()
}

fn peak_run(graph: &str, mut options: NodeEffectOptions<'_>) -> NodeEffectRun {
    options.measure = Some(&DEFAULT_MEASURE);
    let doc = fixture_with(&comment_line("graph g", &graph_text(&graph_of(graph))));
    run_document_graph(&doc, graph_line_of(&doc, "g"), options).unwrap()
}

// parity: NodeEffectsAudioPeaks.WithoutAudioTheGraphShowsAProblemAndItGivesZero
#[test]
fn without_audio_the_graph_shows_a_problem_and_it_gives_zero() {
    let none = peak_run(&peak_graph("{}"), NodeEffectOptions::default());
    assert!(!none.problems.is_empty());
    assert_eq!(none.problems[0].node, "peak");
    assert_eq!(
        none.problems[0].message,
        "No audio to read, so the levels are 0."
    );
    assert_eq!(none.lines.len(), 17);
    assert_eq!(blurs_of_first_line(&lines_of(&none)), vec!["0"; 7]);

    let loading = LoadingAudio;
    let waiting = peak_run(
        &peak_graph("{}"),
        NodeEffectOptions {
            audio: Some(AudioPeaksInput {
                port: &loading,
                identity: "loading".to_owned(),
            }),
            ..Default::default()
        },
    );
    assert!(!waiting.problems.is_empty());
    assert_eq!(
        waiting.problems[0].message,
        "waits for the audio to open, so it gives 0"
    );
}

// parity: NodeEffectsUntaggedLine.RetimeSylKeepsTheLinesStart
#[test]
fn retime_syl_keeps_the_lines_start() {
    let graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "time", "type": "time.retime", "fields": {"mode": "syl"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "time.start", "to": "emit.start"},
                {"from": "time.end", "to": "emit.end"}]}"#;
    assert_eq!(
        run_on_karaoke(graph, "no tags", "0:00:06.31,0:00:09.31"),
        vec!["Dialogue: 0,0:00:06.31,0:00:09.31,Romaji,,0,0,0,fx g,no tags"]
    );
}

fn node_named<'a>(graph: &'a mut NodeGraph, id: &str) -> &'a mut GraphNode {
    graph
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("missing node {id}"))
}

#[test]
fn engine_halves_of_hybrid_export_tests_match() {
    let tags_json = r##"{"format": 1, "nodes": [
        {"id": "fe_u", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "t_kt", "type": "tags.tag", "fields": {"tag": "kt", "value": 25}},
        {"id": "t_fe", "type": "tags.tag", "fields": {"tag": "fe", "value": 128}},
        {"id": "t_pbo", "type": "tags.tag", "fields": {"tag": "pbo", "value": -12}},
        {"id": "t_a", "type": "tags.tag", "fields": {"tag": "a", "value": 6}},
        {"id": "t_fr", "type": "tags.tag", "fields": {"tag": "fr", "value": 45}},
        {"id": "t_c", "type": "tags.tag", "fields": {"tag": "c", "colour": "#112233"}},
        {"id": "t_fade", "type": "tags.tag", "fields": {"tag": "fade", "fade": [255, 0, 200, 0, 100, 400, 500]}},
        {"id": "t_clip", "type": "tags.tag", "fields": {"tag": "clip", "drawing": "m 0 0 l 10 0 10 10"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "fe_u.units", "to": "emit.units"},
        {"from": "t_kt.tags", "to": "t_fe.before"},
        {"from": "t_fe.tags", "to": "t_pbo.before"},
        {"from": "t_pbo.tags", "to": "t_a.before"},
        {"from": "t_a.tags", "to": "t_fr.before"},
        {"from": "t_fr.tags", "to": "t_c.before"},
        {"from": "t_c.tags", "to": "t_fade.before"},
        {"from": "t_fade.tags", "to": "t_clip.before"},
        {"from": "t_clip.tags", "to": "emit.tags"}]}"##;
    let g_tags = graph_of(tags_json);
    assert!(validate_graph(&g_tags).is_empty());
    let doc = fixture_with(&comment_line("graph tags", &graph_text(&g_tags)));
    let run = run_graph(&doc, "tags", NodeEffectOptions::default());
    assert!(
        String::from_utf8_lossy(&run.lines[0].text).starts_with(
            r"{\kt25\fe128\pbo-12\a6\fr45\c&H332211&\fade(255,0,200,0,100,400,500)\clip(m 0 0 l 10 0 10 10)}"
        )
    );

    let many_json = r##"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": true}},
        {"id": "info", "type": "units.info"},
        {"id": "num", "type": "values.number", "fields": {"value": 30}},
        {"id": "col", "type": "values.colour", "fields": {"value": "#40A0FF"}},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "an", "value": 5},
            {"tag": "pos", "value": [0, 0], "input": true},
            {"tag": "frz", "value": 0, "input": true},
            {"tag": "c", "value": "#FFFFFF", "input": true},
            {"tag": "blur", "value": 2},
            {"tag": "fn", "value": "Arial"},
            {"tag": "r", "value": "Default"},
            {"tag": "clip", "value": [1, 2, 3, 4]},
            {"tag": "fade", "value": [255, 0, 255, 0, 200, 800, 1000]}
        ]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "info.position", "to": "many.pos"},
        {"from": "num.value", "to": "many.frz"},
        {"from": "col.value", "to": "many.c"},
        {"from": "many.tags", "to": "emit.tags"}]}"##;
    let mut g_many = graph_of(many_json);
    assert!(validate_graph(&g_many).is_empty());
    let ports = node_ports(node_named(&mut g_many, "many")).unwrap();
    assert_eq!(ports.inputs.len(), 4);
    assert_eq!(ports.inputs[1].name, "pos");
    assert_eq!(ports.inputs[1].port_type, PortType::Point);
    assert_eq!(ports.inputs[2].name, "frz");
    assert_eq!(ports.inputs[2].port_type, PortType::Number);
    assert_eq!(ports.inputs[3].name, "c");
    assert_eq!(ports.inputs[3].port_type, PortType::Colour);
    let many_lines = run_on_default(many_json);
    assert!(many_lines[0].contains("\\an5\\pos("));
    assert!(many_lines[0].contains(
        "\\frz30\\c&HFFA040&\\blur2\\fnArial\\rDefault\\clip(1,2,3,4)\\fade(255,0,255,0,200,800,1000)}"
    ));

    assert_eq!(scope_named("graph"), Some(RandomScope::Graph));
    assert_eq!(scope_named("line"), Some(RandomScope::Line));
    assert_eq!(scope_named("unit"), Some(RandomScope::Unit));
    assert_eq!(scope_named("element"), Some(RandomScope::Element));
    assert_eq!(scope_named("other"), None);
    let loop_a = [(1, 1)];
    let loop_b = [(1, 2)];
    let a = RandomPlace {
        line_start_ms: 1000,
        line_text: "line one",
        kind: 1,
        syl: 0,
        ch: -1,
        furi: -1,
        loops: &loop_a,
    };
    let b = RandomPlace {
        line_start_ms: 5000,
        line_text: "line two",
        kind: 1,
        syl: 3,
        ch: -1,
        furi: -1,
        loops: &loop_b,
    };
    assert_eq!(
        seed(RandomScope::Graph, &a, 7, 2, "r"),
        seed(RandomScope::Graph, &b, 7, 2, "r")
    );
    assert_ne!(
        seed(RandomScope::Graph, &a, 7, 2, "r"),
        seed(RandomScope::Graph, &a, 8, 2, "r")
    );
    assert_ne!(
        seed(RandomScope::Line, &a, 7, 2, "r"),
        seed(RandomScope::Line, &b, 7, 2, "r")
    );

    for (tag, shape, scale, expected) in [
        ("clip", "m 0 0 l 10 0 10 20 0 20", 1, "\\clip(0,0,10,20)"),
        (
            "iclip",
            "m 10 20 l 5 20 0 20 0 0 10 0 10 20",
            1,
            "\\iclip(0,0,10,20)",
        ),
        ("clip", "m 0 0 l 20 0 20 40 0 40", 2, "\\clip(0,0,10,20)"),
        (
            "clip",
            "m 0 0 l 21 0 21 40 0 40",
            2,
            "\\clip(2,m 0 0 l 21 0 21 40 0 40)",
        ),
        ("clip", "m 0 0 l 10 0 5 10", 1, "\\clip(m 0 0 l 10 0 5 10)"),
    ] {
        let g = format!(
            r#"{{"format": 1, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "s", "type": "drawings.shape", "fields": {{"shape": "{shape}", "scale": {scale}}}}},
            {{"id": "c", "type": "tags.tag", "fields": {{"tag": "{tag}"}}}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "emit.units"}}, {{"from": "s.drawing", "to": "c.drawing"}},
            {{"from": "c.tags", "to": "emit.tags"}}]}}"#
        );
        let lines = run_on_default(&g);
        assert!(lines[0].contains(expected), "{}", lines[0]);
    }

    let rel_move = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "m", "type": "tags.move", "fields": {"from": [0, 0], "to": [10, 0], "relative": true, "rotation": 90, "scale": 200}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]}"#;
    let lines = run_on_default(rel_move);
    let p0 = numbers_after(&lines[0], "\\move");
    let p1 = numbers_after(&lines[1], "\\move");
    assert_eq!(p0[2], p0[0]);
    assert_eq!(p0[3], p0[1] - 20.0);
    assert_ne!(p0[0], p1[0]);
    assert_eq!(p1[2], p1[0]);
    assert_eq!(p1[3], p1[1] - 20.0);
}
