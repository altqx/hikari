use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use hikari_ass::{ass_line_text, ass_time_text, load_ass};
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::{LuaNodePort, NodeCall, NodeFailure, NodeRows, NodeValue};
use hikari_node_effects::math_ops::{MathPoint, Operands, calculated};
use hikari_node_effects::random::{RandomPlace, RandomScope, scope_named, seed};
use hikari_node_effects::{
    AudioPeaksInput, GraphEnd, GraphNode, GraphProblem, GraphWire, NodeEffectCache,
    NodeEffectOptions, NodeEffectRun, NodeGraph, PortType, bypass_passes, bypassed_nodes,
    document_graphs, flatten_graph, graph_text, node_graph_presets, node_ports, parse_graph,
    run_document_graph, run_node_effect, validate_graph,
};
use hikari_seams::{
    AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, GlyphOutlinePort, GlyphStyle, TextExtents,
    TextMeasurePort, TextMeasureStyle, TextOutline,
};
use hikari_shape::{Point, read_drawing};
use hikari_subtitle::{Line, LineFields, LineId};
use serde_json::json;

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

const AUDIO_RATE: u32 = 25_600;

struct FakeAudio {
    samples: Vec<i16>,
    rate: u32,
}

impl FakeAudio {
    fn loud(from_ms: i64, to_ms: i64) -> Self {
        let total = AUDIO_RATE as usize * 15;
        let mut samples = vec![0_i16; total];
        let start = (from_ms.max(0) as usize) * AUDIO_RATE as usize / 1000;
        let end = ((to_ms.max(0) as usize) * AUDIO_RATE as usize / 1000).min(total);
        for s in &mut samples[start..end] {
            *s = 16_384;
        }
        Self {
            samples,
            rate: AUDIO_RATE,
        }
    }
}

impl AudioPeaksPort for FakeAudio {
    fn sample_rate(&self) -> Option<u32> {
        Some(self.rate)
    }

    fn peaks(
        &self,
        start_ms: i64,
        end_ms: i64,
        buckets: usize,
    ) -> Result<AudioPeakBuckets, AudioPeaksError> {
        let buckets = buckets.max(1);
        let total = self.samples.len();
        let s0 = ((start_ms.max(0) as u128 * self.rate as u128) / 1000) as usize;
        let s1 = ((end_ms.max(0) as u128 * self.rate as u128) / 1000) as usize;
        let lo = s0.min(total);
        let hi = s1.min(total).max(lo);
        let span = hi - lo;
        let mut min_out = Vec::with_capacity(buckets);
        let mut max_out = Vec::with_capacity(buckets);
        for k in 0..buckets {
            let b0 = lo + (span * k) / buckets;
            let b1 = (lo + (span * (k + 1)) / buckets).max((b0 + 1).min(hi));
            if b0 >= b1 || b0 >= total {
                min_out.push(0);
                max_out.push(0);
            } else {
                let slice = &self.samples[b0..b1.min(total)];
                let mn = slice.iter().copied().min().unwrap_or(0);
                let mx = slice.iter().copied().max().unwrap_or(0);
                min_out.push(mn);
                max_out.push(mx);
            }
        }
        Ok(AudioPeakBuckets {
            min: min_out,
            max: max_out,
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

struct BlockGlyphs {
    styles: Mutex<Vec<GlyphStyle>>,
}

impl BlockGlyphs {
    fn new() -> Self {
        Self {
            styles: Mutex::new(Vec::new()),
        }
    }

    fn styles(&self) -> Vec<GlyphStyle> {
        self.styles.lock().unwrap().clone()
    }
}

impl GlyphOutlinePort for BlockGlyphs {
    fn outline(&self, style: &GlyphStyle, utf8: &str) -> Option<TextOutline> {
        if style.family == "Missing" {
            return None;
        }
        self.styles.lock().unwrap().push(style.clone());
        let mut drawing = String::new();
        let h = style.size as i32;
        for i in 0..utf8.len() {
            let x = 12 * i as i32;
            if !drawing.is_empty() {
                drawing.push(' ');
            }
            drawing.push_str(&format!("m {x} 0 l {} 0 {} {h} {x} {h}", x + 10, x + 10));
        }
        Some(TextOutline {
            drawing,
            width: 12.0 * utf8.len() as f64,
            height: style.size,
            ascent: style.size,
            descent: 0.0,
        })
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

fn texts_of(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let at = l.find(",fx g,").unwrap();
            l[at + 6..].to_owned()
        })
        .collect()
}

fn size_of(line: &str) -> f64 {
    let Some(at) = line.find("\\fs") else {
        return f64::NAN;
    };
    let rest = &line[at + 3..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse::<f64>().unwrap_or(f64::NAN)
}

fn preset_graph(file: &str) -> &'static str {
    node_graph_presets()
        .iter()
        .find(|p| p.template_file == file)
        .unwrap_or_else(|| panic!("missing preset {file}"))
        .graph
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

// parity: NodeEffectsAudioPeaks.GivesTheLevelOverEachUnitsSpan
#[test]
fn gives_the_level_over_each_units_span() {
    let audio = FakeAudio::loud(1000, 1400);
    let lines = run_on(
        &peak_graph("{}"),
        NodeEffectOptions {
            audio: Some(AudioPeaksInput {
                port: &audio,
                identity: "early".to_owned(),
            }),
            ..Default::default()
        },
    );
    assert_eq!(lines.len(), 17);
    assert_eq!(
        blurs_of_first_line(&lines),
        vec!["0.5", "0", "0", "0", "0", "0", "0"]
    );
    let fixed = run_on(
        &peak_graph(r#"{"start": 1100, "end": 1200}"#),
        NodeEffectOptions {
            audio: Some(AudioPeaksInput {
                port: &audio,
                identity: "early".to_owned(),
            }),
            ..Default::default()
        },
    );
    assert_eq!(blurs_of_first_line(&fixed), vec!["0.5"; 7]);
}

#[test]
fn audio_peaks_anchor_and_smoothing_engine_behaviour() {
    let early = FakeAudio::loud(1000, 1100);
    let run_with = |audio: &FakeAudio, fields: &str| {
        blurs_of_first_line(&run_on(
            &peak_graph(fields),
            NodeEffectOptions {
                audio: Some(AudioPeaksInput {
                    port: audio,
                    identity: "a".to_owned(),
                }),
                ..Default::default()
            },
        ))[0]
            .clone()
    };
    assert_eq!(run_with(&early, r#"{"anchor": "span"}"#), "0.5");
    assert_eq!(run_with(&early, r#"{"anchor": "start"}"#), "0.5");
    assert_eq!(run_with(&early, r#"{"anchor": "middle"}"#), "0");
    assert_eq!(run_with(&early, r#"{"anchor": "end"}"#), "0");

    let spike = FakeAudio::loud(1190, 1210);
    let sharp_mid: f64 = run_with(&spike, r#"{"anchor": "middle", "smoothing": 0}"#)
        .parse()
        .unwrap();
    let smooth_mid: f64 = run_with(&spike, r#"{"anchor": "middle", "smoothing": 100}"#)
        .parse()
        .unwrap();
    assert!((sharp_mid - 0.5).abs() < 1e-9);
    assert!(smooth_mid > 0.0 && smooth_mid < 0.25);

    let sharp_span: f64 = run_with(
        &spike,
        r#"{"start": 1190, "end": 1210, "anchor": "span", "smoothing": 0}"#,
    )
    .parse()
    .unwrap();
    let smooth_span: f64 = run_with(
        &spike,
        r#"{"start": 1190, "end": 1210, "anchor": "span", "smoothing": 200}"#,
    )
    .parse()
    .unwrap();
    assert!((sharp_span - 0.5).abs() < 1e-9);
    assert!(smooth_span > 0.0 && smooth_span < 0.25);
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

// parity: NodeEffectsAudioPeaks.TheCacheKeepsLinesOnlyForTheSameAudio
#[test]
fn the_cache_keeps_lines_only_for_the_same_audio() {
    let early = FakeAudio::loud(1000, 1400);
    let late = FakeAudio::loud(1400, 1750);
    let cache = NodeEffectCache::new();
    let first = blurs_of_first_line(&run_on(
        &peak_graph("{}"),
        NodeEffectOptions {
            cache: Some(&cache),
            audio: Some(AudioPeaksInput {
                port: &early,
                identity: "early".to_owned(),
            }),
            ..Default::default()
        },
    ));
    let second = blurs_of_first_line(&run_on(
        &peak_graph("{}"),
        NodeEffectOptions {
            cache: Some(&cache),
            audio: Some(AudioPeaksInput {
                port: &late,
                identity: "late".to_owned(),
            }),
            ..Default::default()
        },
    ));
    assert_eq!(second, vec!["0", "0.5", "0", "0", "0", "0", "0"]);
    let again = blurs_of_first_line(&run_on(
        &peak_graph("{}"),
        NodeEffectOptions {
            cache: Some(&cache),
            audio: Some(AudioPeaksInput {
                port: &early,
                identity: "early".to_owned(),
            }),
            ..Default::default()
        },
    ));
    assert_eq!(again, first);
}

// parity: NodeEffectExamples.EachShowsItsNodeAndRunsTheSameEveryTime
#[test]
fn each_shows_its_node_and_runs_the_same_every_time() {
    let node_of: BTreeMap<&str, &str> = BTreeMap::from([
        ("gradient-strips", "units.clip_gradient"),
        ("ring-of-copies", "units.array"),
        ("particle-burst", "units.particles"),
        ("audio-pulse", "audio.peaks"),
        ("highlight-flashes", "units.highlights"),
        ("paint-and-cloud", "units.inline_fx"),
        ("text-outlines", "drawings.text"),
        ("striped-letters", "drawings.combine"),
    ]);
    let audio = FakeAudio::loud(1000, 1400);
    let glyphs = BlockGlyphs::new();
    let mut seen = BTreeSet::new();
    for p in node_graph_presets() {
        if p.example.is_empty() {
            continue;
        }
        seen.insert(p.example);
        let graph = graph_of(p.graph);
        assert!(validate_graph(&graph).is_empty(), "{}", p.example);
        let expected_type = *node_of
            .get(p.example)
            .unwrap_or_else(|| panic!("unexpected example {}", p.example));
        assert!(
            graph.nodes.iter().any(|n| n.node_type == expected_type),
            "{}",
            p.example
        );
        let lines = run_on(
            p.graph,
            NodeEffectOptions {
                threads: 1,
                audio: Some(AudioPeaksInput {
                    port: &audio,
                    identity: "a".to_owned(),
                }),
                glyphs: Some(&glyphs),
                ..Default::default()
            },
        );
        assert!(!lines.is_empty(), "{}", p.example);
        let many = run_on(
            p.graph,
            NodeEffectOptions {
                threads: 8,
                audio: Some(AudioPeaksInput {
                    port: &audio,
                    identity: "a".to_owned(),
                }),
                glyphs: Some(&glyphs),
                ..Default::default()
            },
        );
        assert_eq!(lines, many, "{}", p.example);
        let repeat = run_on(
            p.graph,
            NodeEffectOptions {
                threads: 1,
                audio: Some(AudioPeaksInput {
                    port: &audio,
                    identity: "a".to_owned(),
                }),
                glyphs: Some(&glyphs),
                ..Default::default()
            },
        );
        assert_eq!(lines, repeat, "{}", p.example);
    }
    assert_eq!(seen.len(), node_of.len());
}

fn highlights_graph(unit: &str, skip_blank: bool) -> String {
    format!(
        r#"{{"format": 1, "nodes": [
        {{"id": "units", "type": "units.for_each", "fields": {{"unit": "{unit}"}}}},
        {{"id": "hl", "type": "units.highlights", "fields": {{"skip_blank": {skip_blank}}}}},
        {{"id": "info", "type": "units.info"}},
        {{"id": "time", "type": "time.retime", "fields": {{"mode": "syl"}}}},
        {{"id": "index", "type": "tags.tag", "fields": {{"tag": "fsp"}}}},
        {{"id": "count", "type": "tags.tag", "fields": {{"tag": "fs"}}}},
        {{"id": "k", "type": "tags.tag", "fields": {{"tag": "k"}}}},
        {{"id": "emit", "type": "output.emit"}}],
      "wires": [
        {{"from": "units.units", "to": "hl.units"}}, {{"from": "hl.index", "to": "index.value"}},
        {{"from": "index.tags", "to": "count.before"}}, {{"from": "hl.count", "to": "count.value"}},
        {{"from": "count.tags", "to": "k.before"}}, {{"from": "info.kdur", "to": "k.value"}},
        {{"from": "hl.units", "to": "emit.units"}}, {{"from": "k.tags", "to": "emit.tags"}},
        {{"from": "time.start", "to": "emit.start"}}, {{"from": "time.end", "to": "emit.end"}}]}}"#
    )
}

fn inline_fx_graph(unit: &str, fx: &str) -> String {
    format!(
        r#"{{"format": 1, "nodes": [
        {{"id": "units", "type": "units.for_each", "fields": {{"unit": "{unit}"}}}},
        {{"id": "fx", "type": "units.inline_fx", "fields": {{"fx": "{fx}"}}}},
        {{"id": "emit", "type": "output.emit"}}],
      "wires": [{{"from": "units.units", "to": "fx.units"}}, {{"from": "fx.units", "to": "emit.units"}}]}}"#
    )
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

// parity: NodeEffectsUntaggedLine.FallingLettersColourTheWholeLine
#[test]
fn falling_letters_colour_the_whole_line() {
    let lines = run_on_karaoke(
        preset_graph("09-falling-letters.ass"),
        "ab",
        "0:00:06.31,0:00:09.31",
    );
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert!(line.contains(r"\t(800,3800,\1c&H90E0A0&)"), "{line}");
    }
}

// parity: NodeEffectsHighlights.GiveEachSyllableOncePerHighlightWithItsTimes
#[test]
fn give_each_syllable_once_per_highlight_with_its_times() {
    let karaoke = r"{\k20}ha{\k30}#{\k0}#{\k10}na";
    assert_eq!(
        run_on_karaoke(
            &highlights_graph("syl", true),
            karaoke,
            "0:00:01.00,0:00:04.00"
        ),
        vec![
            r"Dialogue: 0,0:00:01.00,0:00:01.20,Romaji,,0,0,0,fx g,{\fsp1\fs3\k20}ha",
            r"Dialogue: 0,0:00:01.20,0:00:01.50,Romaji,,0,0,0,fx g,{\fsp2\fs3\k30}ha",
            r"Dialogue: 0,0:00:01.50,0:00:01.60,Romaji,,0,0,0,fx g,{\fsp1\fs1\k10}na",
        ]
    );
    let all = run_on_karaoke(
        &highlights_graph("syl", false),
        karaoke,
        "0:00:01.00,0:00:04.00",
    );
    assert_eq!(all.len(), 4);
    assert_eq!(
        all[2],
        r"Dialogue: 0,0:00:01.50,0:00:01.50,Romaji,,0,0,0,fx g,{\fsp3\fs3\k0}ha"
    );
}

// parity: NodeEffectsHighlights.GiveCharactersEachHighlightAndFuriganaAndLinesTheirOwn
#[test]
fn give_characters_each_highlight_and_furigana_and_lines_their_own() {
    assert_eq!(
        texts_of(&run_on_karaoke(
            &highlights_graph("char", true),
            r"{\k20}ab{\k30}#",
            "0:00:01.00,0:00:04.00"
        )),
        vec![
            r"{\fsp1\fs2\k20}a",
            r"{\fsp2\fs2\k30}a",
            r"{\fsp1\fs2\k20}b",
            r"{\fsp2\fs2\k30}b",
        ]
    );
    let furi = run_on_karaoke(
        &highlights_graph("furi", true),
        r"{\k20}空|そ{\k30}#|ら",
        "0:00:01.00,0:00:04.00",
    );
    assert_eq!(furi.len(), 2);
    assert!(
        furi[0].contains(r"0:00:01.00,0:00:01.20,Romaji-furigana,,0,0,0,fx g,{\fsp1\fs1\k20}そ"),
        "{}",
        furi[0]
    );
    assert!(
        furi[1].contains(r"0:00:01.20,0:00:01.50,Romaji-furigana,,0,0,0,fx g,{\fsp1\fs1\k30}ら"),
        "{}",
        furi[1]
    );
    let line = run_on_karaoke(
        &highlights_graph("line", true),
        r"{\k20}ha{\k30}#",
        "0:00:01.00,0:00:04.00",
    );
    assert_eq!(line.len(), 1);
    assert!(
        line[0].contains(r"0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,{\fsp1\fs1\k300}ha"),
        "{}",
        line[0]
    );
}

// parity: NodeEffectsInlineFx.KeepsTheUnitsWhoseInlineFxIsTheName
#[test]
fn keeps_the_units_whose_inline_fx_is_the_name() {
    let karaoke = r"{\k10}a{\k10\-paint}b{\k10}c{\k10\-cloud}d{\k10}e";
    assert_eq!(
        texts_of(&run_on_karaoke(
            &inline_fx_graph("syl", "paint"),
            karaoke,
            "0:00:01.00,0:00:04.00"
        )),
        vec!["b", "c"]
    );
    assert_eq!(
        texts_of(&run_on_karaoke(
            &inline_fx_graph("syl", "cloud"),
            karaoke,
            "0:00:01.00,0:00:04.00"
        )),
        vec!["d", "e"]
    );
    assert_eq!(
        texts_of(&run_on_karaoke(
            &inline_fx_graph("syl", ""),
            karaoke,
            "0:00:01.00,0:00:04.00"
        )),
        vec!["a"]
    );
    assert!(
        run_on_karaoke(
            &inline_fx_graph("syl", "pain"),
            karaoke,
            "0:00:01.00,0:00:04.00"
        )
        .is_empty()
    );
    assert_eq!(
        texts_of(&run_on_karaoke(
            &inline_fx_graph("char", "paint"),
            r"{\k10}ab{\k10\-paint}cd",
            "0:00:01.00,0:00:04.00"
        )),
        vec!["c", "d"]
    );
    assert_eq!(
        texts_of(&run_on_karaoke(
            &inline_fx_graph("furi", "paint"),
            r"{\k10}空|そ{\k10\-paint}見|み",
            "0:00:01.00,0:00:04.00"
        )),
        vec!["み"]
    );
    assert_eq!(
        run_on_karaoke(
            &inline_fx_graph("line", ""),
            karaoke,
            "0:00:01.00,0:00:04.00"
        )
        .len(),
        1
    );
    assert!(
        run_on_karaoke(
            &inline_fx_graph("line", "paint"),
            karaoke,
            "0:00:01.00,0:00:04.00"
        )
        .is_empty()
    );
}

const TEXT_DRAWING_GRAPH: &str = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "glyphs", "type": "drawings.text"},
    {"id": "wide", "type": "tags.tag", "fields": {"tag": "fsp"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.units", "to": "emit.units"}, {"from": "glyphs.width", "to": "wide.value"},
    {"from": "wide.tags", "to": "emit.tags"}, {"from": "glyphs.drawing", "to": "emit.drawing"}]}"#;

fn combine_graph(op: &str, b: &str, b_scale: i32) -> String {
    format!(
        r#"{{"format": 1, "nodes": [
        {{"id": "line", "type": "units.for_each", "fields": {{"unit": "line"}}}},
        {{"id": "a", "type": "drawings.shape", "fields": {{"shape": "m 0 0 l 10 0 10 10 0 10"}}}},
        {{"id": "b", "type": "drawings.shape", "fields": {{"shape": "{b}", "scale": {b_scale}}}}},
        {{"id": "both", "type": "drawings.combine", "fields": {{"op": "{op}"}}}},
        {{"id": "emit", "type": "output.emit"}}],
      "wires": [
        {{"from": "line.units", "to": "emit.units"}}, {{"from": "a.drawing", "to": "both.a"}},
        {{"from": "b.drawing", "to": "both.b"}}, {{"from": "both.drawing", "to": "emit.drawing"}}]}}"#
    )
}

fn area_of(contours: &[Vec<Point>]) -> f64 {
    let mut area = 0.0_f64;
    for c in contours {
        for i in 0..c.len() {
            let p = c[i];
            let q = c[(i + 1) % c.len()];
            area += p.x * q.y - q.x * p.y;
        }
    }
    area.abs() / 2.0
}

fn drawn_area(line: &str) -> f64 {
    let at = line
        .find("\\p1}")
        .unwrap_or_else(|| panic!("no \\p1}} in {line}"));
    area_of(&read_drawing(&line.as_bytes()[at + 4..], 0.25))
}

// parity: NodeEffectDrawings.TextToDrawingDrawsEachUnitInItsLinesStyleFont
#[test]
fn text_to_drawing_draws_each_unit_in_its_lines_style_font() {
    let glyphs = BlockGlyphs::new();
    let lines = run_on(
        TEXT_DRAWING_GRAPH,
        NodeEffectOptions {
            glyphs: Some(&glyphs),
            ..Default::default()
        },
    );
    assert!(!lines.is_empty());
    assert!(
        lines[0].contains("{\\fsp24\\p1}m 0 0 l 10 0 10 48 0 48 m 12 0 l 22 0 22 48 12 48"),
        "{}",
        lines[0]
    );
    let styles = glyphs.styles();
    assert!(!styles.is_empty());
    assert!(styles.iter().all(|g| g.family == "Arial"));
    assert!(styles.iter().all(|g| (g.size - 48.0).abs() < 1e-9));
    assert!(!styles[0].bold && !styles[0].italic && !styles[0].underline && !styles[0].strike_out);
}

// parity: NodeEffectDrawings.TextToDrawingWithoutAFontGivesAnEmptyDrawingAndSaysWhy
#[test]
fn text_to_drawing_without_a_font_gives_an_empty_drawing_and_says_why() {
    let doc = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(TEXT_DRAWING_GRAPH)),
    ));
    let none = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!none.problems.is_empty());
    assert_eq!(none.problems[0].node, "glyphs");
    assert_eq!(
        none.problems[0].message,
        "has no fonts to draw with, so it gives an empty drawing"
    );

    let mut fixture = read_preset_fixture("fixture.ass");
    fixture = fixture.replacen("Romaji,Arial", "Romaji,Missing", 1);
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.insert_str(
        pos,
        &comment_line("graph g", &graph_text(&graph_of(TEXT_DRAWING_GRAPH))),
    );
    let missing = load_doc(&fixture);
    let glyphs = BlockGlyphs::new();
    let unread = run_document_graph(
        &missing,
        graph_line_of(&missing, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            glyphs: Some(&glyphs),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!unread.problems.is_empty());
    assert_eq!(
        unread.problems[0].message,
        "can't read the Style's font \"Missing\", so it gives an empty drawing"
    );
}

// parity: NodeEffectDrawings.CombineUnitesSubtractsIntersectsAndExcludesWithEachScale
#[test]
fn combine_unites_subtracts_intersects_and_excludes_with_each_scale() {
    let b = "m 5 5 l 15 5 15 15 5 15";
    for (op, expected_area) in [
        ("unite", 175.0),
        ("subtract", 75.0),
        ("intersect", 25.0),
        ("exclude", 150.0),
    ] {
        let lines = run_on_default(&combine_graph(op, b, 1));
        assert_eq!(lines.len(), 3, "{op}");
        assert!((drawn_area(&lines[0]) - expected_area).abs() < 1e-6, "{op}");
    }
    let scaled = run_on_default(&combine_graph(
        "intersect",
        "m 10 10 l 30 10 30 30 10 30",
        2,
    ));
    assert!(!scaled.is_empty());
    assert!((drawn_area(&scaled[0]) - 25.0).abs() < 1e-6);
    assert!(
        run_on_default(&combine_graph("subtract", "m -5 -5 l 20 -5 20 20 -5 20", 1))[0]
            .ends_with("\\p1}")
    );
}

// parity: NodeEffectDocument.PlacesInAKaraOKDocumentRoundToTenthsAsKaraOKDoes
#[test]
fn places_in_a_karaok_document_round_to_tenths_as_karaok_does() {
    let example = node_graph_presets()
        .iter()
        .find(|p| p.example == "highlight-flashes")
        .unwrap();
    let stock = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(example.graph)),
    ));
    let mut karaok = stock.clone();
    assert!(karaok.set_script_info(b"Karaoke Templater", b"karaOK".to_vec()));
    let places = |doc: &SubtitleDocument| -> Vec<String> {
        let mut out = Vec::new();
        for line in lines_of(&run_graph(doc, "g", NodeEffectOptions::default())) {
            let mut idx = 0;
            while let Some(rel) = line[idx..].find("\\pos(") {
                let from = idx + rel + 5;
                if let Some(end_rel) = line[from..].find(')') {
                    out.push(line[from..from + end_rel].to_owned());
                    idx = from + end_rel;
                } else {
                    break;
                }
            }
        }
        out
    };
    let whole = places(&stock);
    let tenths = places(&karaok);
    assert!(!whole.is_empty());
    assert!(!tenths.is_empty());
    assert!(whole.iter().all(|p| !p.contains('.')));
    assert!(tenths.iter().any(|p| p.contains('.')));
    let at_most_a_tenth = |raw: &str| -> bool {
        let n = raw.strip_prefix('-').unwrap_or(raw);
        let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
        match n.split_once('.') {
            None => digits(n),
            Some((a, b)) => digits(a) && b.len() == 1 && digits(b),
        }
    };
    for p in &tenths {
        let (x, y) = p.split_once(',').unwrap_or_else(|| panic!("bad pos {p}"));
        assert!(at_most_a_tenth(x) && at_most_a_tenth(y), "{p}");
    }
}

fn node_named<'a>(graph: &'a mut NodeGraph, id: &str) -> &'a mut GraphNode {
    graph
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("missing node {id}"))
}

fn with_bypassed(json: &str, id: &str) -> NodeGraph {
    let mut graph = graph_of(json);
    node_named(&mut graph, id).bypass = true;
    graph
}

fn without_node_manual(json: &str, id: &str, extra_wires: Vec<GraphWire>) -> NodeGraph {
    let mut graph = graph_of(json);
    graph.nodes.retain(|n| n.id != id);
    graph.wires.retain(|w| w.from.node != id && w.to.node != id);
    graph.wires.extend(extra_wires);
    graph
}

fn fill_lines(graph: &NodeGraph) -> Vec<String> {
    let doc = fixture_with(&format!(
        "{}{}",
        comment_line("graph fill", &graph_text(graph)),
        comment_line("", "")
    ));
    lines_of(&run_graph(&doc, "fill", NodeEffectOptions::default()))
}

fn has_wire(graph: &NodeGraph, from: &str, to: &str) -> bool {
    graph.wires.iter().any(|w| {
        format!("{}.{}", w.from.node, w.from.port) == from
            && format!("{}.{}", w.to.node, w.to.port) == to
    })
}

// parity: NodeEffectsBypass.ABypassedNodePassesOnItsFirstInputOfTheSameType
#[test]
fn a_bypassed_node_passes_on_its_first_input_of_the_same_type() {
    let classic = preset_graph("01-classic-fill.ass");
    let mut bypassed = with_bypassed(classic, "k");
    assert!(validate_graph(&bypassed).is_empty());
    let lines = fill_lines(&bypassed);
    assert!(!lines.is_empty());
    let expected = fill_lines(&without_node_manual(
        classic,
        "k",
        vec![GraphWire {
            from: GraphEnd {
                node: "fade".to_owned(),
                port: "tags".to_owned(),
            },
            to: GraphEnd {
                node: "emit".to_owned(),
                port: "tags".to_owned(),
            },
            via: Vec::new(),
        }],
    ));
    assert_eq!(lines, expected);
    assert!(lines[0].contains("\\fad(300,300)"), "{}", lines[0]);
    assert!(!lines[0].contains("\\k30"), "{}", lines[0]);
    assert_eq!(
        bypass_passes(node_named(&mut bypassed, "k"))[0]
            .input
            .as_deref(),
        Some("before")
    );
}

// parity: NodeEffectsBypass.AnOutputWithNothingToPassLeavesTheNodesItFeedsOnTheirFields
#[test]
fn an_output_with_nothing_to_pass_leaves_the_nodes_it_feeds_on_their_fields() {
    let classic = preset_graph("01-classic-fill.ass");
    let bypassed = with_bypassed(classic, "fade");
    assert!(validate_graph(&bypassed).is_empty());
    let lines = fill_lines(&bypassed);
    assert!(!lines.is_empty());
    assert_eq!(
        lines,
        fill_lines(&without_node_manual(classic, "fade", vec![]))
    );
    assert!(!lines[0].contains("\\fad"), "{}", lines[0]);
}

// parity: NodeEffectsBypass.InsideAGroupOrOnAGroupItPassesThroughTheGroupsWires
#[test]
fn inside_a_group_or_on_a_group_it_passes_through_the_groups_wires() {
    let grouped = r#"{"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "in", "type": "values.number", "fields": {"value": 300}},
    {"id": "intro", "type": "groups.group", "fields": {"graph": {"nodes": [
        {"id": "input", "type": "groups.input", "fields": {"ports": [{"name": "fade_in", "type": "Time"}]}},
        {"id": "fade", "type": "tags.fade"},
        {"id": "k", "type": "tags.tag", "fields": {"tag": "k", "value": 30}},
        {"id": "output", "type": "groups.output", "fields": {"ports": [{"name": "tags", "type": "Tags"}]}}],
      "wires": [{"from": "input.fade_in", "to": "fade.fade_in"}, {"from": "fade.tags", "to": "k.before"},
                {"from": "k.tags", "to": "output.tags"}]}}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [{"from": "in.value", "to": "intro.fade_in"}, {"from": "line.units", "to": "emit.units"},
            {"from": "intro.tags", "to": "emit.tags"}]}"#;
    let mut inner = graph_of(grouped);
    let intro = node_named(&mut inner, "intro");
    let mut inner_graph = intro.fields.get("graph").cloned().unwrap();
    if let Some(arr) = inner_graph.get_mut("nodes").and_then(|v| v.as_array_mut()) {
        for n in arr {
            if n.get("id").and_then(|v| v.as_str()) == Some("k") {
                n.as_object_mut()
                    .unwrap()
                    .insert("bypass".to_owned(), json!(true));
            }
        }
    }
    intro
        .fields
        .as_object_mut()
        .unwrap()
        .insert("graph".to_owned(), inner_graph);
    let flat_inner = flatten_graph(&inner).unwrap();
    assert!(has_wire(&flat_inner, "intro/fade.tags", "emit.tags"));
    assert!(!flat_inner.nodes.iter().any(|n| n.id == "intro/k"));
    let bp = bypassed_nodes(&inner);
    assert_eq!(bp.len(), 1);
    assert_eq!(bp[0].id, "intro/k");

    let group = with_bypassed(grouped, "intro");
    let flat_group = flatten_graph(&group).unwrap();
    assert!(!flat_group.nodes.iter().any(|n| n.id.starts_with("intro")));
    assert!(
        !flat_group
            .wires
            .iter()
            .any(|w| w.to.node == "emit" && w.to.port == "tags")
    );
    assert!(validate_graph(&group).is_empty());
}

// parity: NodeEffectsBypass.ABypassedNodeIsNotCheckedButWhatItCutsOffIs
#[test]
fn a_bypassed_node_is_not_checked_but_what_it_cuts_off_is() {
    let classic = preset_graph("01-classic-fill.ass");
    let mut broken = with_bypassed(classic, "k");
    node_named(&mut broken, "k")
        .fields
        .as_object_mut()
        .unwrap()
        .insert("value".to_owned(), json!("thirty"));
    assert!(validate_graph(&broken).is_empty());
    assert_eq!(
        validate_graph(&with_bypassed(classic, "line")),
        vec![GraphProblem {
            node: "emit".to_owned(),
            port: "units".to_owned(),
            message: "needs units wired in".to_owned(),
        }]
    );
    let loop_graph = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each"}, {"id": "a", "type": "tags.fade", "bypass": true},
        {"id": "b", "type": "tags.fade", "bypass": true}, {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "line.units", "to": "emit.units"}, {"from": "a.tags", "to": "b.before"},
                {"from": "b.tags", "to": "a.before"}, {"from": "b.tags", "to": "emit.tags"}]}"#,
    );
    let err = flatten_graph(&loop_graph).unwrap_err();
    assert_eq!(err.message, "is bypassed in a loop");
}

// parity: NodeEffects.SeveralTagsValidationCatchesBadRowsAndDuplicateInputPorts
#[test]
fn several_tags_validation_catches_bad_rows_and_duplicate_input_ports() {
    let dup = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "u", "type": "units.for_each"},
        {"id": "many", "type": "tags.tags", "fields": {"tags": [
            {"tag": "frz", "value": 10, "input": true},
            {"tag": "frz", "value": 20, "input": true}
        ]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "u.units", "to": "emit.units"}, {"from": "many.tags", "to": "emit.tags"}]}"#,
    );
    assert!(!validate_graph(&dup).is_empty());

    let bad_fade = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "u", "type": "units.for_each"},
        {"id": "t", "type": "tags.tag", "fields": {"tag": "fade", "fade": [300, 0, 255, 0, 100, 200, 300]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "u.units", "to": "emit.units"}, {"from": "t.tags", "to": "emit.tags"}]}"#,
    );
    assert!(!validate_graph(&bad_fade).is_empty());
}

fn calculate_graph(fields: &str, wires: &str) -> String {
    format!(
        r#"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each"}},
    {{"id": "info", "type": "units.info"}},
    {{"id": "calc", "type": "math.calculate", "fields": {fields}}},
    {{"id": "size", "type": "tags.tag", "fields": {{"tag": "fs"}}}},
    {{"id": "emit", "type": "output.emit"}}],
  "wires": [{{"from": "calc.result", "to": "size.value"}}, {{"from": "size.tags", "to": "emit.tags"}},
            {{"from": "syl.units", "to": "emit.units"}}{wires}]}}"#
    )
}

// parity: NodeMath.TheNewOperationsGiveTheirValues
#[test]
fn the_new_operations_give_their_values() {
    let val = |op: &str, inp: Operands<'_>| calculated(op, &inp).value;
    assert_eq!(
        val(
            "clamp",
            Operands {
                a: 15.0,
                b: 0.0,
                c: 10.0,
                ..Default::default()
            }
        ),
        10.0
    );
    assert_eq!(
        val(
            "lerp",
            Operands {
                a: 10.0,
                b: 20.0,
                c: 0.25,
                ..Default::default()
            }
        ),
        12.5
    );
    assert_eq!(
        val(
            "map_range",
            Operands {
                a: 5.0,
                b: 0.0,
                c: 10.0,
                d: 100.0,
                e: 200.0,
                ..Default::default()
            }
        ),
        150.0
    );
    assert_eq!(
        val(
            "snap",
            Operands {
                a: 7.3,
                b: 0.5,
                ..Default::default()
            }
        ),
        7.5
    );
    assert_eq!(
        val(
            "snap",
            Operands {
                a: 7.3,
                b: 0.0,
                ..Default::default()
            }
        ),
        7.3
    );
    assert_eq!(
        val(
            "sign",
            Operands {
                a: -3.0,
                ..Default::default()
            }
        ),
        -1.0
    );
    assert_eq!(
        val(
            "fraction",
            Operands {
                a: -1.25,
                ..Default::default()
            }
        ),
        0.75
    );
    assert_eq!(
        val(
            "exp",
            Operands {
                a: 1.0,
                ..Default::default()
            }
        ),
        2_718_282.0 / 1e6
    );
    assert_eq!(
        val(
            "log",
            Operands {
                a: 10.0,
                ..Default::default()
            }
        ),
        2_302_585.0 / 1e6
    );
    assert_eq!(
        val(
            "tangent",
            Operands {
                a: 45.0,
                ..Default::default()
            }
        ),
        1.0
    );
    assert_eq!(
        val(
            "atan2",
            Operands {
                a: 1.0,
                b: -1.0,
                ..Default::default()
            }
        ),
        135.0
    );
    assert_eq!(
        val(
            "distance",
            Operands {
                p: MathPoint { x: 1.0, y: 1.0 },
                q: MathPoint { x: 4.0, y: 5.0 },
                ..Default::default()
            }
        ),
        5.0
    );
    assert_eq!(
        val(
            "angle",
            Operands {
                p: MathPoint { x: 0.0, y: 0.0 },
                q: MathPoint { x: 10.0, y: -10.0 },
                ..Default::default()
            }
        ),
        45.0
    );
    assert_eq!(
        val(
            "wave_sine",
            Operands {
                a: 0.5,
                b: 0.0,
                c: 10.0,
                ..Default::default()
            }
        ),
        10.0
    );
    assert_eq!(
        val(
            "wave_sine",
            Operands {
                a: 1.25,
                b: 0.0,
                c: 10.0,
                ..Default::default()
            }
        ),
        5.0
    );
    assert_eq!(
        val(
            "wave_triangle",
            Operands {
                a: 0.75,
                b: 0.0,
                c: 10.0,
                ..Default::default()
            }
        ),
        5.0
    );
    assert_eq!(
        val(
            "wave_square",
            Operands {
                a: 1.6,
                b: 0.0,
                c: 10.0,
                ..Default::default()
            }
        ),
        10.0
    );
    assert_eq!(
        val(
            "wave_saw",
            Operands {
                a: -0.25,
                b: 0.0,
                c: 8.0,
                ..Default::default()
            }
        ),
        6.0
    );
    assert_eq!(
        val(
            "ease",
            Operands {
                a: 0.5,
                ease: "in",
                ..Default::default()
            }
        ),
        0.25
    );
    assert_eq!(
        calculated(
            "square_root",
            &Operands {
                a: -4.0,
                ..Default::default()
            }
        )
        .problem
        .as_deref(),
        Some("takes the square root of a negative number, so it gives 0")
    );
    assert_eq!(
        calculated(
            "log",
            &Operands {
                a: 0.0,
                ..Default::default()
            }
        )
        .problem
        .as_deref(),
        Some("takes the log of 0 or less, so it gives 0")
    );
    assert!(
        calculated(
            "square_root",
            &Operands {
                a: 9.0,
                ..Default::default()
            }
        )
        .problem
        .is_none()
    );
}

// parity: NodeEffects.CalculateReadsOnlyTheInputsItsOperationUses
#[test]
fn calculate_reads_only_the_inputs_its_operation_uses() {
    let lines = run_on_default(&calculate_graph(
        r#"{"op": "map_range", "b": 0, "c": 10, "d": 100, "e": 200}"#,
        r#", {"from": "info.i", "to": "calc.a"}"#,
    ));
    assert!(!lines.is_empty());
    for line in &lines {
        let index = (size_of(line) - 100.0) / 10.0;
        assert!(index >= 1.0 && index == index.floor(), "{line}");
    }
    assert!(lines.iter().any(|l| (size_of(l) - 110.0).abs() < 1e-9));
    assert!(lines.iter().any(|l| (size_of(l) - 120.0).abs() < 1e-9));
    let added = run_on_default(&calculate_graph(
        r#"{"op": "add", "a": 2, "b": 3}"#,
        r#", {"from": "info.i", "to": "calc.c"}"#,
    ));
    assert!(!added.is_empty());
    assert!(added.iter().all(|l| (size_of(l) - 5.0).abs() < 1e-9));
}

// parity: NodeEffects.ASquareRootOfANegativeNumberGivesZeroAndAProblemAtTheNode
#[test]
fn a_square_root_of_a_negative_number_gives_zero_and_a_problem_at_the_node() {
    let doc = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(&calculate_graph(
            r#"{"op": "square_root", "a": -4}"#,
            "",
        ))),
    ));
    let run = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!run.lines.is_empty());
    assert_eq!(size_of(&lines_of(&run)[0]), 0.0);
    assert!(!run.problems.is_empty());
    assert_eq!(run.problems[0].node, "calc");
    assert_eq!(
        run.problems[0].message,
        "takes the square root of a negative number, so it gives 0"
    );
}

// parity: NodeEffects.PiecesOfOneUnitShareTheirFrames
#[test]
fn pieces_of_one_unit_share_their_frames() {
    let graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "frames", "type": "units.frames", "fields": {"step": 33.333}},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "t", "type": "time.retime", "fields": {"mode": "sylpct", "start_offset": 0, "end_offset": 50}},
        {"id": "e1", "type": "output.emit", "fields": {"layer": 0}},
        {"id": "e2", "type": "output.emit", "fields": {"layer": 1}}],
      "wires": [
        {"from": "syl.units", "to": "frames.units"}, {"from": "frames.units", "to": "rep.units"},
        {"from": "rep.units", "to": "e1.units"}, {"from": "frames.start", "to": "e1.start"},
        {"from": "frames.end", "to": "e1.end"},
        {"from": "syl.units", "to": "e2.units"}, {"from": "t.start", "to": "e2.start"},
        {"from": "t.end", "to": "e2.end"}]}"#;
    let doc = fixture_with(&comment_line("graph g", &graph_text(&graph_of(graph))));
    let run = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!run.lines.is_empty());
    let mut frame_lines = Vec::new();
    for l in &run.lines {
        assert_eq!(l.start.value.microseconds() % 10_000, 0);
        assert_eq!(l.end.value.microseconds() % 10_000, 0);
        assert_eq!(
            l.start.lexeme,
            ass_time_text(l.start.value.microseconds() / 1000).as_bytes()
        );
        assert_eq!(
            l.end.lexeme,
            ass_time_text(l.end.value.microseconds() / 1000).as_bytes()
        );
        if l.layer.value == 0 {
            frame_lines.push(l);
        }
    }
    assert!(frame_lines.len() >= 4);
    for pair in frame_lines.as_chunks::<2>().0 {
        assert_eq!(pair[0].start.value, pair[1].start.value);
        assert_eq!(pair[0].end.value, pair[1].end.value);
    }
    assert_eq!(frame_lines[0].end.value, frame_lines[2].start.value);
}

// parity: NodeEffects.GraphsWithoutBuildKeepTheirOutput
#[test]
fn graphs_without_build_keep_their_output() {
    let lines = run_on_default(preset_graph("01-classic-fill.ass"));
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0],
        r"Dialogue: 0,0:00:00.70,0:00:04.30,Romaji,,0,0,0,fx g,{\fad(300,300)\k30}{\kf40}ki{\kf35}ra{\kf0} {\kf45}ki{\kf30}ra {\kf60}hi{\kf50}ka{\kf40}ru"
    );
}

// parity: NodeEffects.BuildGathersPiecesPerLineAndPerUnit
#[test]
fn build_gathers_pieces_per_line_and_per_unit() {
    let build_graph = |per: &str, unit_text: &str, repeat_count: i32| {
        format!(
            r#"{{"format": 1, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "rep", "type": "units.repeat", "fields": {{"count": {repeat_count}}}}},
            {{"id": "k", "type": "tags.tag", "fields": {{"tag": "b", "value": 1}}}},
            {{"id": "fade", "type": "tags.fade", "fields": {{"fade_in": 100, "fade_out": 200}}}},
            {{"id": "build", "type": "output.build", "fields": {{"per": "{per}"}}}},
            {{"id": "emit", "type": "output.emit", "fields": {{"unit_text": "{unit_text}"}}}}],
          "wires": [
            {{"from": "syl.units", "to": "rep.units"}},
            {{"from": "rep.units", "to": "build.units"}},
            {{"from": "k.tags", "to": "build.tags"}},
            {{"from": "build.units", "to": "emit.units"}},
            {{"from": "fade.tags", "to": "emit.tags"}}]}}"#
        )
    };

    let doc = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(&build_graph("line", "stripped", 1))),
    ));
    let run = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(run.lines.len(), 3);
    assert_eq!(
        String::from_utf8_lossy(&run.lines[0].text),
        r"{\fad(100,200)}{\b1}ki{\b1}ra{\b1}ki{\b1}ra {\b1}hi{\b1}ka{\b1}ru"
    );
    assert_eq!(run.lines[0].start.value.microseconds(), 1_000_000);
    assert_eq!(run.lines[0].end.value.microseconds(), 4_000_000);

    let none_lines = run_on_default(&build_graph("line", "none", 1));
    assert_eq!(none_lines.len(), 3);
    assert_eq!(
        none_lines[0],
        r"Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,{\fad(100,200)}{\b1}{\b1}{\b1}{\b1}{\b1}{\b1}{\b1}"
    );

    let per_unit_doc = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(&build_graph("unit", "stripped", 2))),
    ));
    let per_unit_run = run_document_graph(
        &per_unit_doc,
        graph_line_of(&per_unit_doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(per_unit_run.lines.len(), 17);
    assert_eq!(
        String::from_utf8_lossy(&per_unit_run.lines[0].text),
        r"{\fad(100,200)}{\b1}ki{\b1}ki"
    );
    assert_eq!(per_unit_run.lines[0].start.value.microseconds(), 1_000_000);
    assert_eq!(per_unit_run.lines[0].end.value.microseconds(), 1_400_000);
    assert_eq!(
        String::from_utf8_lossy(&per_unit_run.lines[1].text),
        r"{\fad(100,200)}{\b1}ra{\b1}ra"
    );
    assert_eq!(per_unit_run.lines[1].start.value.microseconds(), 1_400_000);
    assert_eq!(per_unit_run.lines[1].end.value.microseconds(), 1_750_000);

    assert!(run_on_default(&build_graph("line", "stripped", 0)).is_empty());
}

// parity: NodeEffects.BuildDrawingPiecesWrapInPAndCloseWithP0
#[test]
fn build_drawing_pieces_wrap_in_p_and_close_with_p0() {
    let graph = r##"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "shape", "type": "drawings.shape", "fields": {"shape": "m 0 0 l 4 0 4 4 0 4", "scale": 2}},
        {"id": "col", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#FF0000"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "col.tags", "to": "build.tags"},
        {"from": "shape.drawing", "to": "build.drawing"},
        {"from": "build.units", "to": "emit.units"}]}"##;
    let lines = run_on_default(graph);
    assert_eq!(lines.len(), 3);
    let piece = r"{\1c&H0000FF&\p2}m 0 0 l 4 0 4 4 0 4{\p0}";
    let expected = format!(
        "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,{}",
        piece.repeat(7)
    );
    assert_eq!(lines[0], expected);
}

// parity: NodeEffects.BuildPieceStartAndEndFeedTransformMeasuredFromRoundedStart
#[test]
fn build_piece_start_and_end_feed_transform_measured_from_rounded_start() {
    let graph = r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "frames", "type": "units.frames", "fields": {"start": 1015, "end": 1095, "step": 40}},
        {"id": "a", "type": "tags.tag", "fields": {"tag": "alpha", "alpha": 255}},
        {"id": "tr", "type": "tags.transform", "fields": {"timed": true}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "frames.units"},
        {"from": "frames.units", "to": "build.units"},
        {"from": "a.tags", "to": "tr.tags"},
        {"from": "build.piece_start", "to": "tr.t1"},
        {"from": "build.piece_end", "to": "tr.t2"},
        {"from": "tr.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#;
    let doc = fixture_with(&comment_line("graph g", &graph_text(&graph_of(graph))));
    let run = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(run.lines.len(), 3);
    assert_eq!(run.lines[0].start.value.microseconds(), 1_010_000);
    assert_eq!(run.lines[0].end.value.microseconds(), 1_090_000);
    assert_eq!(
        String::from_utf8_lossy(&run.lines[0].text),
        r"{\t(5,45,\alpha&HFF&)}kira kira hikaru{\t(45,85,\alpha&HFF&)}kira kira hikaru"
    );
}

// parity: NodeEffects.BuildScopeAndSeedControlRandomAndParticles
#[test]
fn build_scope_and_seed_control_random_and_particles() {
    let graph_with = |per: &str, build_scope: &str, rand_scope: &str, build_seed: i32| {
        format!(
            r#"{{"format": 1, "seed": 7, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "rep", "type": "units.repeat", "fields": {{"count": 2}}}},
            {{"id": "r", "type": "math.random", "fields": {{"min": 0, "max": 1000, "scope": "{rand_scope}"}}}},
            {{"id": "tag", "type": "tags.tag", "fields": {{"tag": "fscx"}}}},
            {{"id": "build", "type": "output.build", "fields": {{"per": "{per}", "scope": "{build_scope}", "seed": {build_seed}}}}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "rep.units"}},
            {{"from": "rep.units", "to": "build.units"}},
            {{"from": "r.value", "to": "tag.value"}},
            {{"from": "tag.tags", "to": "build.tags"}},
            {{"from": "build.units", "to": "emit.units"}}]}}"#
        )
    };
    let unique_numbers = |lines: &[String]| -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        for l in lines {
            let mut idx = 0;
            while let Some(rel) = l[idx..].find("\\fscx") {
                let start = idx + rel + 5;
                if let Some(end_rel) = l[start..].find('}') {
                    seen.insert(l[start..start + end_rel].to_owned());
                    idx = start + end_rel;
                } else {
                    break;
                }
            }
        }
        seen
    };

    assert_eq!(
        unique_numbers(&run_on_default(&graph_with("line", "graph", "element", 0))).len(),
        1
    );
    assert_eq!(
        unique_numbers(&run_on_default(&graph_with("line", "line", "element", 0))).len(),
        3
    );
    assert_eq!(
        unique_numbers(&run_on_default(&graph_with("line", "unit", "element", 0))).len(),
        17
    );
    assert_eq!(
        unique_numbers(&run_on_default(&graph_with(
            "line", "element", "element", 0
        )))
        .len(),
        34
    );
    assert_eq!(
        unique_numbers(&run_on_default(&graph_with("unit", "line", "element", 0))).len(),
        17
    );
    assert_eq!(
        run_on_default(&graph_with("unit", "line", "element", 0)),
        run_on_default(&graph_with("unit", "unit", "element", 0))
    );
    assert_eq!(
        unique_numbers(&run_on_default(&graph_with("line", "graph", "unit", 0))).len(),
        17
    );
    assert_eq!(
        unique_numbers(&run_on_default(&graph_with("line", "element", "line", 0))).len(),
        3
    );

    let two_builds = r#"{"format": 1, "seed": 7, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "r", "type": "math.random", "fields": {"min": 0, "max": 1000, "scope": "line"}},
        {"id": "tag", "type": "tags.tag", "fields": {"tag": "fscx"}},
        {"id": "b1", "type": "output.build", "fields": {"seed": 1}},
        {"id": "b2", "type": "output.build", "fields": {"seed": 2}},
        {"id": "e1", "type": "output.emit", "fields": {"order": 0}},
        {"id": "e2", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "b1.units"}, {"from": "tag.tags", "to": "b1.tags"},
        {"from": "syl.units", "to": "b2.units"}, {"from": "tag.tags", "to": "b2.tags"},
        {"from": "r.value", "to": "tag.value"},
        {"from": "b1.units", "to": "e1.units"}, {"from": "b2.units", "to": "e2.units"}]}"#;
    let dual = run_on_default(two_builds);
    assert_eq!(dual.len(), 6);
    assert_ne!(dual[0], dual[1]);
    assert_ne!(
        run_on_default(&graph_with("line", "line", "graph", 1)),
        run_on_default(&graph_with("line", "line", "graph", 2))
    );

    let particle_build = |scope_name: &str, s: i32| {
        format!(
            r#"{{"format": 1, "seed": 5, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "spark", "type": "units.particles", "fields": {{"count": 2, "width": 40, "height": 20, "scope": "element"}}}},
            {{"id": "pos", "type": "tags.tag", "fields": {{"tag": "pos"}}}},
            {{"id": "build", "type": "output.build", "fields": {{"per": "line", "scope": "{scope_name}", "seed": {s}}}}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "spark.units"}}, {{"from": "spark.offset", "to": "pos.point"}},
            {{"from": "spark.units", "to": "build.units"}}, {{"from": "pos.tags", "to": "build.tags"}},
            {{"from": "build.units", "to": "emit.units"}}]}}"#
        )
    };
    let p0 = run_on_default(&particle_build("graph", 0));
    let p1 = run_on_default(&particle_build("graph", 1));
    assert_eq!(p0.len(), 3);
    assert_ne!(p0, p1);
    assert_eq!(
        between(&p0[0], "\\pos(", ')'),
        between(&p0[1], "\\pos(", ')')
    );
}

// parity: NodeEffects.BypassedBuildPassesUnitsThrough
#[test]
fn bypassed_build_passes_units_through() {
    let graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build", "bypass": true},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]}"#;
    assert_eq!(run_on_default(graph).len(), 17);
}

// parity: NodeEffects.BuildRunsLuaNodeUpstreamPerPiece
#[test]
fn build_runs_lua_node_upstream_per_piece() {
    struct EchoLua;
    impl LuaNodePort for EchoLua {
        fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
            let mut out = Vec::with_capacity(call.rows.len());
            for row in &call.rows {
                let v = match row[0] {
                    NodeValue::Number(n) => n as i32,
                    _ => 0,
                };
                out.push(vec![NodeValue::Text(format!("{v}:"))]);
            }
            Ok(out)
        }
    }
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(EchoLua));
    let graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "code", "type": "lua.code", "fields": {
            "code": "out = tostring(t)",
            "inputs": [{"name": "t", "type": "Time"}],
            "outputs": [{"name": "out", "type": "Text"}]}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.piece_start", "to": "code.t"},
        {"from": "code.out", "to": "build.text"},
        {"from": "build.units", "to": "emit.units"}]}"#;
    let lines = run_on(
        graph,
        NodeEffectOptions {
            trust_lua: true,
            lua: Some(&lua),
            ..Default::default()
        },
    );
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0],
        "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,fx g,0:400:750:1200:1500:2100:2600:"
    );
}

// parity: NodeEffects.MovePiecesPointPathTimingColourAndLayoutOffset
#[test]
fn move_pieces_point_path_timing_colour_and_layout_offset() {
    let graph_with = |timing: &str, timed: bool| {
        format!(
            r##"{{"format": 1, "nodes": [
            {{"id": "line", "type": "units.for_each", "fields": {{"unit": "line"}}}},
            {{"id": "rep", "type": "units.repeat", "fields": {{"count": 2}}}},
            {{"id": "an", "type": "tags.tag", "fields": {{"tag": "an", "value": 7}}}},
            {{"id": "pos", "type": "tags.tag", "fields": {{"tag": "pos", "point": [100, 200]}}}},
            {{"id": "col", "type": "tags.tag", "fields": {{"tag": "1c", "colour": "#00FF00"}}}},
            {{"id": "alpha", "type": "tags.tag", "fields": {{"tag": "1a", "alpha": 64}}}},
            {{"id": "mv", "type": "tags.move", "fields": {{
                "mode": "pieces",
                "path": "100, 200, 110, 200, 200, 200",
                "timing": "{timing}",
                "timed": {timed},
                "t1": 200, "t2": 1200}}}},
            {{"id": "txt", "type": "values.text", "fields": {{"value": "AB"}}}},
            {{"id": "build", "type": "output.build"}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "line.units", "to": "rep.units"}},
            {{"from": "rep.units", "to": "build.units"}},
            {{"from": "col.tags", "to": "alpha.before"}},
            {{"from": "alpha.tags", "to": "mv.before"}},
            {{"from": "mv.tags", "to": "build.tags"}},
            {{"from": "txt.value", "to": "build.text"}},
            {{"from": "an.tags", "to": "pos.before"}},
            {{"from": "pos.tags", "to": "emit.tags"}},
            {{"from": "build.units", "to": "emit.units"}}]}}"##
        )
    };

    let by_length = run_on_default(&graph_with("by_length", true));
    assert_eq!(by_length.len(), 3);
    assert!(
        by_length[0].contains("\\1a&HFF&\\3a&HFF&\\bord0\\4c&H00FF00&\\4a&H40&"),
        "{}",
        by_length[0]
    );
    assert!(
        by_length[0].contains("\\t(200,300,\\xshad"),
        "{}",
        by_length[0]
    );
    assert!(
        by_length[0].contains("\\t(300,1200,\\xshad"),
        "{}",
        by_length[0]
    );

    let even = run_on_default(&graph_with("even", true));
    assert_eq!(even.len(), 3);
    assert!(even[0].contains("\\t(200,700,\\xshad"), "{}", even[0]);
    assert!(even[0].contains("\\t(700,1200,\\xshad"), "{}", even[0]);

    let first_x = by_length[0].find("\\xshad").unwrap();
    let second_piece = by_length[0][first_x..].find("}AB{").unwrap() + first_x;
    let second_x = by_length[0][second_piece..].find("\\xshad").unwrap() + second_piece;
    let parse_leading_f64 = |s: &str| -> f64 {
        let end = s
            .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
            .unwrap_or(s.len());
        s[..end].parse::<f64>().unwrap()
    };
    let x0 = parse_leading_f64(&by_length[0][first_x + 6..]);
    let x1 = parse_leading_f64(&by_length[0][second_x + 6..]);
    assert_eq!(x0, 0.0);
    assert!(x1 < x0);

    let drawing_graph = r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an", "value": 7}},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos", "point": [100, 200]}},
        {"id": "shape", "type": "drawings.shape", "fields": {"shape": "m 10 20 l 30 20 30 40 10 40", "scale": 1}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "110, 220, 210, 220"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "shape.drawing", "to": "build.drawing"},
        {"from": "an.tags", "to": "pos.before"},
        {"from": "pos.tags", "to": "emit.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#;
    let drawing_lines = run_on_default(drawing_graph);
    assert_eq!(drawing_lines.len(), 3);
    assert!(
        drawing_lines[0].contains("\\xshad0\\yshad0\\t(0,3000,\\xshad100\\yshad0)\\p1}m 10 20"),
        "{}",
        drawing_lines[0]
    );
}

// parity: NodeEffects.MovePiecesLuaPathRespectsTrustAndBatchesPerBuild
#[test]
fn move_pieces_lua_path_respects_trust_and_batches_per_build() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};

    struct MoveLua {
        calls: Arc<AtomicI32>,
    }
    impl LuaNodePort for MoveLua {
        fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
            if call.rows.is_empty() {
                return Ok(Vec::new());
            }
            self.calls.fetch_add(1, Ordering::Relaxed);
            let mut out = Vec::with_capacity(call.rows.len());
            for row in &call.rows {
                let t = match row[0] {
                    NodeValue::Number(n) => n,
                    _ => 0.0,
                };
                let idx = match row[1] {
                    NodeValue::Number(n) => n,
                    _ => 0.0,
                };
                out.push(vec![
                    NodeValue::Number(100.0 + t * 50.0 + idx * 10.0),
                    NodeValue::Number(200.0),
                ]);
            }
            Ok(out)
        }
    }
    let graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path_expression": "u.x + t * 50, u.y"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#;
    let doc = fixture_with(&comment_line("graph g", &graph_text(&graph_of(graph))));

    let calls = Arc::new(AtomicI32::new(0));
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(MoveLua {
        calls: Arc::clone(&calls),
    }));
    let blocked = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            trust_lua: false,
            lua: Some(&lua),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!blocked.ran);
    assert_eq!(blocked.problems.len(), 1);
    assert_eq!(blocked.problems[0].node, "mv");
    assert_eq!(
        blocked.problems[0].message,
        "runs only once you trust this Document's Lua"
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    let ok = run_graph(
        &doc,
        "g",
        NodeEffectOptions {
            trust_lua: true,
            lua: Some(&lua),
            ..Default::default()
        },
    );
    assert!(ok.ran);
    assert!(ok.problems.is_empty());
    assert_eq!(ok.lines.len(), 3);
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    let text0 = String::from_utf8_lossy(&ok.lines[0].text);
    assert!(text0.contains("\\1a&HFF&\\3a&HFF&\\bord0\\4c"));
    assert!(text0.contains("\\t("));
}

// parity: NodeEffectsSourceTags.KeepTagsCarriesFirstBlockAndInlineTagsAndGraphWins
#[test]
fn keep_tags_carries_first_block_and_inline_tags_and_graph_wins() {
    let ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,40,&H100000FF,&H2000FF00,&H30FF0000,&H40112233,0,0,0,0,110,90,0,15,1,2,1,2,10,10,10,1\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\pos(100,200)\\1c&H0000FF&\\fad(100,100)\\clip(0,0,50,50)\\clip(m 0 0 l 20 0 20 20 0 20)\\t(0,300,\\fs60\\1c&HFF0000&)\\t(0,200,\\1c&H00FF00&)\\k40}ki{\\k35\\b1}r{\\i1}a\n";
    let doc = load_doc(ass);

    let eval_texts = |json: &str| -> Vec<String> {
        let r = run_node_effect(
            &doc,
            "g",
            "Default",
            &graph_of(json),
            NodeEffectOptions {
                measure: Some(&DEFAULT_MEASURE),
                ..Default::default()
            },
        );
        assert!(r.ran);
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        r.lines
            .iter()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect()
    };

    let off = eval_texts(
        r##"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "keep_tags": false}},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#EFCDAB"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"}, {"from": "c.tags", "to": "emit.tags"}]}"##,
    );
    assert_eq!(off, vec![r"{\1c&HABCDEF&}ki", r"{\1c&HABCDEF&}ra"]);

    let on = eval_texts(
        r##"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "keep_tags": true}},
        {"id": "m", "type": "tags.move", "fields": {"from": [10, 20], "to": [30, 40]}},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c", "colour": "#EFCDAB"}},
        {"id": "f", "type": "tags.tag", "fields": {"tag": "fade", "fade": [0, 255, 0, 0, 100, 200, 300]}},
        {"id": "cl", "type": "tags.tag", "fields": {"tag": "iclip", "drawing": "m 1 2 l 3 2 3 4 1 4"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "m.tags", "to": "c.before"}, {"from": "c.tags", "to": "f.before"},
        {"from": "f.tags", "to": "cl.before"}, {"from": "cl.tags", "to": "emit.tags"}]}"##,
    );
    assert_eq!(
        on,
        vec![
            r"{\clip(m 0 0 l 20 0 20 20 0 20)\t(0,300,\fs60)\move(10,20,30,40)\1c&HABCDEF&\fade(0,255,0,0,100,200,300)\iclip(1,2,3,4)}ki",
            r"{\clip(m 0 0 l 20 0 20 20 0 20)\t(0,300,\fs60)\b1\i1\move(10,20,30,40)\1c&HABCDEF&\fade(0,255,0,0,100,200,300)\iclip(1,2,3,4)}ra",
        ]
    );

    let chars = eval_texts(
        r#"{"format": 1, "nodes": [
        {"id": "ch", "type": "units.for_each", "fields": {"unit": "char", "keep_tags": true}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "ch.units", "to": "emit.units"}]}"#,
    );
    assert_eq!(chars.len(), 4);
    assert!(
        chars[2].contains("\\b1") && !chars[2].contains("\\i1"),
        "{}",
        chars[2]
    );
    assert!(chars[3].contains("\\b1\\i1"), "{}", chars[3]);
}

// parity: NodeEffectsSourceTags.SourceTagsNodeReadsOverridesAndFallsBackToStyle
#[test]
fn source_tags_node_reads_overrides_and_falls_back_to_style() {
    let ass = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,40,&H100000FF,&H2000FF00,&H30FF0000,&H40112233,0,0,0,0,110,90,0,15,1,2,1,2,10,10,10,1\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\pos(120,240)\\org(150,250)\\1c&H010203&\\2c&H040506&\\3c&H070809&\\4c&H0A0B0C&\\alpha&H50&\\1a&H20&\\fs55\\fscx120\\fscy80\\frz30\\an7\\k40}ki{\\k35\\1c&HAA00BB&}ra\n\
        Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,{\\move(50,60,70,80)\\k50}go\n\
        Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,{\\k50}plain\n";
    let doc = load_doc(ass);

    let graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "p", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "o", "type": "tags.tag", "fields": {"tag": "org"}},
        {"id": "c1", "type": "tags.tag", "fields": {"tag": "1c"}},
        {"id": "c2", "type": "tags.tag", "fields": {"tag": "2c"}},
        {"id": "c3", "type": "tags.tag", "fields": {"tag": "3c"}},
        {"id": "c4", "type": "tags.tag", "fields": {"tag": "4c"}},
        {"id": "a1", "type": "tags.tag", "fields": {"tag": "1a"}},
        {"id": "a2", "type": "tags.tag", "fields": {"tag": "2a"}},
        {"id": "a3", "type": "tags.tag", "fields": {"tag": "3a"}},
        {"id": "a4", "type": "tags.tag", "fields": {"tag": "4a"}},
        {"id": "fs", "type": "tags.tag", "fields": {"tag": "fs"}},
        {"id": "sx", "type": "tags.tag", "fields": {"tag": "fscx"}},
        {"id": "sy", "type": "tags.tag", "fields": {"tag": "fscy"}},
        {"id": "rz", "type": "tags.tag", "fields": {"tag": "frz"}},
        {"id": "an", "type": "tags.tag", "fields": {"tag": "an"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "src.position", "to": "p.point"}, {"from": "p.tags", "to": "o.before"},
        {"from": "src.origin", "to": "o.point"}, {"from": "o.tags", "to": "c1.before"},
        {"from": "src.primary", "to": "c1.colour"}, {"from": "c1.tags", "to": "c2.before"},
        {"from": "src.secondary", "to": "c2.colour"}, {"from": "c2.tags", "to": "c3.before"},
        {"from": "src.outline", "to": "c3.colour"}, {"from": "c3.tags", "to": "c4.before"},
        {"from": "src.back", "to": "c4.colour"}, {"from": "c4.tags", "to": "a1.before"},
        {"from": "src.primary_alpha", "to": "a1.alpha"}, {"from": "a1.tags", "to": "a2.before"},
        {"from": "src.secondary_alpha", "to": "a2.alpha"}, {"from": "a2.tags", "to": "a3.before"},
        {"from": "src.outline_alpha", "to": "a3.alpha"}, {"from": "a3.tags", "to": "a4.before"},
        {"from": "src.back_alpha", "to": "a4.alpha"}, {"from": "a4.tags", "to": "fs.before"},
        {"from": "src.size", "to": "fs.value"}, {"from": "fs.tags", "to": "sx.before"},
        {"from": "src.scale_x", "to": "sx.value"}, {"from": "sx.tags", "to": "sy.before"},
        {"from": "src.scale_y", "to": "sy.value"}, {"from": "sy.tags", "to": "rz.before"},
        {"from": "src.rotation", "to": "rz.value"}, {"from": "rz.tags", "to": "an.before"},
        {"from": "src.alignment", "to": "an.value"}, {"from": "an.tags", "to": "emit.tags"}]}"#;
    let r = run_node_effect(
        &doc,
        "g",
        "Default",
        &graph_of(graph),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    );
    assert!(r.ran);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.lines.len(), 4);
    let l0 = String::from_utf8_lossy(&r.lines[0].text);
    let l1 = String::from_utf8_lossy(&r.lines[1].text);
    let l2 = String::from_utf8_lossy(&r.lines[2].text);
    let l3 = String::from_utf8_lossy(&r.lines[3].text);
    assert_eq!(
        l0,
        r"{\pos(120,240)\org(150,250)\1c&H010203&\2c&H040506&\3c&H070809&\4c&H0A0B0C&\1a&H20&\2a&H50&\3a&H50&\4a&H50&\fs55\fscx120\fscy80\frz30\an7}ki"
    );
    assert!(
        l1.contains("\\1c&HAA00BB&") && l1.contains("\\pos(120,240)"),
        "{l1}"
    );
    assert!(l2.contains("\\pos(50,60)\\org(50,60)"), "{l2}");
    assert!(
        l3.contains("\\1c&H0000FF&\\2c&H00FF00&\\3c&HFF0000&\\4c&H112233&\\1a&H10&\\2a&H20&\\3a&H30&\\4a&H40&\\fs40\\fscx110\\fscy90\\frz15\\an2"),
        "{l3}"
    );

    let has_pos_graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "src.has_position", "to": "emit.when"}]}"#;
    let hp = run_node_effect(
        &doc,
        "g",
        "Default",
        &graph_of(has_pos_graph),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    );
    assert!(hp.ran);
    assert_eq!(hp.lines.len(), 3);
    assert_eq!(String::from_utf8_lossy(&hp.lines[0].text), "ki");
    assert_eq!(String::from_utf8_lossy(&hp.lines[1].text), "ra");
    assert_eq!(String::from_utf8_lossy(&hp.lines[2].text), "go");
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
