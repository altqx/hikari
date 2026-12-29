use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_ass::{ass_line_text, load_ass};
use hikari_document::SubtitleDocument;
use hikari_node_effects::{
    NodeEffectCache, NodeEffectOptions, NodeEffectProgress, NodeEffectRun, NodeGraph,
    NodeValueTrace, apply_node_effect, document_graphs, graph_text, grouped_nodes, is_generated_by,
    node_graph_presets, parse_graph, run_document_graph, validate_graph,
};
use hikari_seams::{
    LuaNodeExecutor, NodeCall, NodeFailure, NodeRows, NodeValue, TextExtents, TextMeasurePort,
    TextMeasureStyle,
};
use hikari_subtitle::{Line, LineFields, LineId, SharedLine};
use serde_json::json;

struct FakeMeasure {
    calls: AtomicUsize,
}

impl FakeMeasure {
    const fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }
}

static DEFAULT_MEASURE: FakeMeasure = FakeMeasure::new();

impl TextMeasurePort for FakeMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        self.calls.fetch_add(1, Ordering::Relaxed);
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

fn golden_lines(file: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in read_preset_fixture(file).lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("Dialogue: ")
            && let Some(fx) = line.find(",fx,")
        {
            let mut replaced = String::with_capacity(line.len() + name.len() + 1);
            replaced.push_str(&line[..fx]);
            replaced.push_str(&format!(",fx {name},"));
            replaced.push_str(&line[fx + 4..]);
            out.push(replaced);
        }
    }
    out
}

fn lines_of(run: &NodeEffectRun) -> Vec<String> {
    run.lines.iter().map(format_ass_line).collect()
}

fn graph_line_of(doc: &SubtitleDocument, name: &str) -> LineId {
    for g in document_graphs(doc) {
        if g.name == name {
            return g.line;
        }
    }
    panic!("no graph named {name}");
}

fn run_graph(
    doc: &SubtitleDocument,
    name: &str,
    mut options: NodeEffectOptions<'_>,
) -> NodeEffectRun {
    if options.measure.is_none() {
        options.measure = Some(&DEFAULT_MEASURE);
    }
    let run = run_document_graph(doc, graph_line_of(doc, name), options)
        .unwrap_or_else(|e| panic!("run_document_graph failed: {}", e.message));
    assert!(
        run.problems.is_empty(),
        "unexpected problems for `{name}`: {:?}",
        run.problems
    );
    run
}

fn preset_graph(template_file: &str) -> &'static str {
    node_graph_presets()
        .iter()
        .find(|p| p.template_file == template_file)
        .unwrap_or_else(|| panic!("no preset for {template_file}"))
        .graph
}

struct PresetCase {
    golden: &'static str,
    name: &'static str,
    template: &'static str,
    template_and_code_lines: usize,
}

const PRESETS: &[PresetCase] = &[
    PresetCase {
        golden: "01-classic-fill.out.ass",
        name: "fill",
        template: "01-classic-fill.ass",
        template_and_code_lines: 2,
    },
    PresetCase {
        golden: "05-bounce.out.ass",
        name: "bounce",
        template: "05-bounce.ass",
        template_and_code_lines: 4,
    },
    PresetCase {
        golden: "07-sparkles.out.ass",
        name: "sparkles",
        template: "07-sparkles.ass",
        template_and_code_lines: 2,
    },
    PresetCase {
        golden: "09-falling-letters.out.ass",
        name: "letters",
        template: "09-falling-letters.ass",
        template_and_code_lines: 1,
    },
    PresetCase {
        golden: "10-palette.out.ass",
        name: "palette",
        template: "10-palette.ass",
        template_and_code_lines: 3,
    },
    PresetCase {
        golden: "02-staggered-fade.out.ass",
        name: "stagger",
        template: "02-staggered-fade.ass",
        template_and_code_lines: 1,
    },
    PresetCase {
        golden: "03-colour-sweep.out.ass",
        name: "sweep",
        template: "03-colour-sweep.ass",
        template_and_code_lines: 2,
    },
    PresetCase {
        golden: "04-scale-pop.out.ass",
        name: "pop",
        template: "04-scale-pop.ass",
        template_and_code_lines: 1,
    },
    PresetCase {
        golden: "06-glow.out.ass",
        name: "glow",
        template: "06-glow.ass",
        template_and_code_lines: 2,
    },
    PresetCase {
        golden: "08-echo.out.ass",
        name: "echo",
        template: "08-echo.ass",
        template_and_code_lines: 2,
    },
];

fn preset_document(p: &PresetCase) -> SubtitleDocument {
    let mut lines = comment_line(
        &format!("graph {}", p.name),
        &graph_text(&graph_of(preset_graph(p.template))),
    );
    for _ in 1..p.template_and_code_lines {
        lines.push_str(&comment_line("", ""));
    }
    fixture_with(&lines)
}

#[test]
fn presets_give_the_templaters_lines_byte_for_byte() {
    for p in PRESETS {
        let doc = preset_document(p);
        let run = run_graph(&doc, p.name, NodeEffectOptions::default());
        assert_eq!(
            lines_of(&run),
            golden_lines(p.golden, p.name),
            "preset `{}` mismatch",
            p.name
        );
        assert_eq!(run.sources.len(), 3);
    }
}

#[test]
fn a_trace_records_what_each_node_gave_on_the_first_line() {
    let doc = preset_document(&PRESETS[4]);
    let mut trace = NodeValueTrace::default();
    let traced = run_graph(
        &doc,
        "palette",
        NodeEffectOptions {
            trace: Some(&mut trace),
            ..NodeEffectOptions::default()
        },
    );
    assert_eq!(
        lines_of(&traced),
        lines_of(&run_graph(&doc, "palette", NodeEffectOptions::default()))
    );
    assert!(trace.values.contains_key("palette"));
    assert!(matches!(
        trace.values["palette"].get("value"),
        Some(NodeValue::Colour(_))
    ));
    assert!(matches!(
        trace.values["k"].get("tags"),
        Some(NodeValue::Tags(_))
    ));
    assert!(!trace.values.contains_key("emit"));
}

#[test]
fn grouping_nodes_changes_no_line() {
    let chosen: Vec<String> = ["place", "palette", "fill", "fade"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let grouped = grouped_nodes(&graph_of(preset_graph("10-palette.ass")), &chosen, "colour")
        .expect("grouping must succeed");
    assert!(validate_graph(&grouped).is_empty());
    let flat = preset_document(&PRESETS[4]);
    let in_group = fixture_with(&format!(
        "{}{}{}",
        comment_line("graph palette", &graph_text(&grouped)),
        comment_line("", ""),
        comment_line("", ""),
    ));
    assert_eq!(
        lines_of(&run_graph(
            &in_group,
            "palette",
            NodeEffectOptions::default()
        )),
        lines_of(&run_graph(&flat, "palette", NodeEffectOptions::default()))
    );
}

#[test]
fn the_same_graph_gives_the_same_lines_on_every_run_and_thread_count() {
    let doc = preset_document(&PRESETS[2]);
    let a = lines_of(&run_graph(
        &doc,
        "sparkles",
        NodeEffectOptions {
            threads: 1,
            ..NodeEffectOptions::default()
        },
    ));
    assert_eq!(
        a,
        lines_of(&run_graph(
            &doc,
            "sparkles",
            NodeEffectOptions {
                threads: 8,
                ..NodeEffectOptions::default()
            }
        ))
    );
    assert_eq!(
        a,
        lines_of(&run_graph(
            &doc,
            "sparkles",
            NodeEffectOptions {
                threads: 1,
                ..NodeEffectOptions::default()
            }
        ))
    );
}

#[test]
fn a_run_counts_the_lines_it_finished() {
    let doc = preset_document(&PRESETS[2]);
    let progress = NodeEffectProgress::default();
    let run = run_graph(
        &doc,
        "sparkles",
        NodeEffectOptions {
            progress: Some(&progress),
            ..NodeEffectOptions::default()
        },
    );
    assert!(run.ran);
    assert_eq!(progress.total.load(Ordering::Relaxed), run.sources.len());
    assert_eq!(progress.done.load(Ordering::Relaxed), run.sources.len());
}

struct EchoNode {
    stops: Option<Arc<NodeEffectProgress>>,
}

impl LuaNodeExecutor for EchoNode {
    fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        if let Some(progress) = &self.stops {
            progress.stop.store(true, Ordering::Relaxed);
        }
        Ok(call.rows.clone())
    }
}

const LUA_GRAPH: &str = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "echo", "type": "lua.code", "fields": {"code": "out = i",
        "inputs": [{"name": "i", "type": "Number"}], "outputs": [{"name": "out", "type": "Number"}]}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.index", "to": "echo.i"}, {"from": "syl.units", "to": "emit.units"},
    {"from": "echo.out", "to": "emit.layer"}]}"#;

#[test]
fn a_stopped_run_leaves_nothing_for_the_next_one_to_reuse() {
    let graph = graph_text(&graph_of(LUA_GRAPH));
    let doc = fixture_with(&comment_line("graph lua", &graph));
    let cache = NodeEffectCache::new();
    let progress = Arc::new(NodeEffectProgress::default());
    let stopping = EchoNode {
        stops: Some(Arc::clone(&progress)),
    };
    let stopped = run_graph(
        &doc,
        "lua",
        NodeEffectOptions {
            lua: Some(&stopping),
            cache: Some(&cache),
            progress: Some(&progress),
            trust_lua: true,
            ..NodeEffectOptions::default()
        },
    );
    assert!(!stopped.ran);

    let echo = EchoNode { stops: None };
    let mut trace = NodeValueTrace::default();
    let full = run_graph(
        &doc,
        "lua",
        NodeEffectOptions {
            lua: Some(&echo),
            trust_lua: true,
            trace: Some(&mut trace),
            ..NodeEffectOptions::default()
        },
    );
    let next = run_graph(
        &doc,
        "lua",
        NodeEffectOptions {
            lua: Some(&echo),
            trust_lua: true,
            cache: Some(&cache),
            ..NodeEffectOptions::default()
        },
    );
    assert!(!full.lines.is_empty());
    assert_eq!(lines_of(&next), lines_of(&full));
    assert!(matches!(
        trace.values["echo"].get("out"),
        Some(NodeValue::Number(_))
    ));
}

fn wired_graph(nodes: &[&str], wires: &[(&str, &str)]) -> String {
    let wires: Vec<_> = wires
        .iter()
        .map(|(from, to)| json!({"from": from, "to": to}))
        .collect();
    format!(
        r#"{{"format": 1, "nodes": [{{"id": "syl", "type": "units.for_each"}}, {}], "wires": {}}}"#,
        nodes.join(", "),
        json!(wires)
    )
}

#[test]
fn a_cached_run_after_a_graph_edit_matches_a_fresh_one() {
    let emit = r#"{"id": "a", "type": "output.emit"}"#;
    let info = r#"{"id": "info", "type": "units.info"}"#;
    let moved_wire = |to| {
        wired_graph(
            &[info, emit],
            &[("syl.units", "a.units"), ("info.start", to)],
        )
    };

    let twice = r#"{"id": "twice", "type": "units.repeat", "fields": {"count": 2}}"#;
    let first = r#"{"id": "a", "type": "output.emit", "fields": {"order": 0, "layer": 1}}"#;
    let ordered = |order: i32| {
        let second = format!(
            r#"{{"id": "b", "type": "output.emit", "fields": {{"order": {order}, "layer": 2}}}}"#
        );
        wired_graph(
            &[twice, first, &second],
            &[
                ("syl.units", "twice.units"),
                ("twice.units", "a.units"),
                ("twice.units", "b.units"),
            ],
        )
    };

    let other = r#"{"id": "b", "type": "output.emit"}"#;
    let root =
        r#"{"id": "root", "type": "math.calculate", "fields": {"op": "square_root", "a": -1}}"#;
    let shape_a = r#"{"id": "shape_a", "type": "drawings.text"}"#;
    let shape_b = r#"{"id": "shape_b", "type": "drawings.text"}"#;
    let (units_a, units_b) = (("syl.units", "a.units"), ("syl.units", "b.units"));

    let edits: [(String, String, &[&str]); 4] = [
        (moved_wire("a.start"), moved_wire("a.end"), &[]),
        (ordered(1), ordered(-1), &[]),
        (
            wired_graph(
                &[root, emit, other],
                &[
                    units_a,
                    units_b,
                    ("root.result", "a.layer"),
                    ("root.result", "b.layer"),
                ],
            ),
            wired_graph(&[root, other], &[units_b, ("root.result", "b.layer")]),
            &["root"],
        ),
        (
            wired_graph(
                &[shape_a, shape_b, emit, other],
                &[
                    units_a,
                    units_b,
                    ("shape_a.drawing", "a.drawing"),
                    ("shape_b.drawing", "b.drawing"),
                ],
            ),
            wired_graph(
                &[shape_b, other],
                &[units_b, ("shape_b.drawing", "b.drawing")],
            ),
            &["shape_b"],
        ),
    ];
    for (before, after, failing_nodes) in edits {
        let cache = NodeEffectCache::new();
        let run = |graph: &str, cache| {
            let doc = fixture_with(&comment_line("graph x", &graph_text(&graph_of(graph))));
            let options = NodeEffectOptions {
                measure: Some(&DEFAULT_MEASURE),
                wants_places: true,
                cache,
                ..NodeEffectOptions::default()
            };
            run_document_graph(&doc, graph_line_of(&doc, "x"), options).unwrap()
        };
        run(&before, Some(&cache));
        let cached = run(&after, Some(&cache));
        let fresh = run(&after, None);

        assert!(!fresh.lines.is_empty(), "{after}");
        assert_eq!(lines_of(&cached), lines_of(&fresh), "{after}");
        assert_eq!(cached.places, fresh.places, "{after}");
        assert_eq!(cached.problems, fresh.problems, "{after}");
        let failing: BTreeSet<&str> = fresh.problems.iter().map(|p| p.node.as_str()).collect();
        assert!(failing.iter().eq(failing_nodes), "{after}: {failing:?}");
    }
}

const RANDOM_GRAPH: &str = r#"{"format": 1, "seed": 7, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "three", "type": "units.repeat", "fields": {"count": 3}},
    {"id": "rise", "type": "math.random", "fields": {"min": -20, "max": 20, "step": 1}},
    {"id": "blur", "type": "math.random", "fields": {"min": 0, "max": 2, "scope": "unit", "seed": 1}},
    {"id": "fsp", "type": "tags.tag", "fields": {"tag": "fsp"}},
    {"id": "be", "type": "tags.tag", "fields": {"tag": "blur"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "syl.units", "to": "three.units"}, {"from": "rise.value", "to": "fsp.value"},
    {"from": "fsp.tags", "to": "be.before"}, {"from": "blur.value", "to": "be.value"},
    {"from": "three.units", "to": "emit.units"}, {"from": "be.tags", "to": "emit.tags"}]}"#;

fn random_run(seed: i64, threads: usize) -> Vec<String> {
    let mut graph = graph_of(RANDOM_GRAPH);
    graph.seed = seed;
    let doc = fixture_with(&comment_line("graph sparkle", &graph_text(&graph)));
    lines_of(&run_graph(
        &doc,
        "sparkle",
        NodeEffectOptions {
            threads,
            ..NodeEffectOptions::default()
        },
    ))
}

#[test]
fn char_units_are_whole_grapheme_clusters() {
    let mut fixture = read_preset_fixture("fixture.ass");
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.truncate(pos);
    fixture.push_str(&comment_line(
        "graph letters",
        &graph_text(&graph_of(preset_graph("09-falling-letters.ass"))),
    ));
    fixture.push_str(
        "Dialogue: 0,0:00:01.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}กิน{\\k60}น้ำ{\\k30}e\u{0301}\u{1F600}ab\n",
    );
    let chars: Vec<String> = lines_of(&run_graph(
        &load_doc(&fixture),
        "letters",
        NodeEffectOptions::default(),
    ))
    .into_iter()
    .map(|line| line[line.rfind('}').unwrap() + 1..].to_owned())
    .collect();
    assert_eq!(
        chars,
        vec!["กิ", "น", "น้ำ", "e\u{0301}", "\u{1F600}", "a", "b"]
    );
}

#[test]
fn random_numbers_come_only_from_the_seed() {
    let a = random_run(7, 1);
    assert_eq!(a.len(), 3 * 17);
    assert_eq!(a, random_run(7, 4));
    assert_ne!(a, random_run(8, 1));
    fn blur_of(line: &str) -> &str {
        &line[line.find("\\blur").unwrap()..]
    }
    assert_eq!(blur_of(&a[0]), blur_of(&a[1]));
    assert_eq!(blur_of(&a[1]), blur_of(&a[2]));
    let mut differs = false;
    for k in (0..a.len()).step_by(3) {
        if k + 1 < a.len() {
            let lhs = &a[k][..a[k].find("\\blur").unwrap()];
            let rhs = &a[k + 1][..a[k + 1].find("\\blur").unwrap()];
            if lhs != rhs {
                differs = true;
            }
        }
    }
    assert!(differs);
}

#[test]
fn regenerating_one_graph_leaves_anothers_lines_alone() {
    let mut doc = fixture_with(&format!(
        "{}{}",
        comment_line(
            "graph fill",
            &graph_text(&graph_of(preset_graph("01-classic-fill.ass")))
        ),
        comment_line(
            "graph bounce",
            &graph_text(&graph_of(preset_graph("05-bounce.ass")))
        ),
    ));
    let fill_run = run_graph(&doc, "fill", NodeEffectOptions::default());
    assert!(apply_node_effect(&mut doc, &fill_run, None));
    let bounce_run = run_graph(&doc, "bounce", NodeEffectOptions::default());
    assert!(apply_node_effect(&mut doc, &bounce_run, None));

    let of_graph = |d: &SubtitleDocument, name: &str| -> Vec<String> {
        d.lines()
            .filter(|l| is_generated_by(l, name))
            .map(|l| format_ass_line(l))
            .collect()
    };
    let bounce = of_graph(&doc, "bounce");
    let fill = of_graph(&doc, "fill");
    assert_eq!(bounce.len(), 4 * 17);
    assert_eq!(fill.len(), 3);

    let mut changed = graph_of(preset_graph("01-classic-fill.ass"));
    changed.nodes[6].fields["fade_in"] = json!(500);
    let fill_id = graph_line_of(&doc, "fill");
    let mut next_line = (**doc.line(fill_id).unwrap()).clone();
    next_line.text = graph_text(&changed).into_bytes();
    next_line.edited = true;
    assert!(doc.replace_line(SharedLine::new(next_line)));

    let refill_run = run_graph(&doc, "fill", NodeEffectOptions::default());
    assert!(apply_node_effect(&mut doc, &refill_run, None));
    assert_eq!(of_graph(&doc, "bounce"), bounce);
    let refilled = of_graph(&doc, "fill");
    assert_eq!(refilled.len(), 3);
    assert_ne!(refilled, fill);
    assert!(refilled[0].contains("\\fad(500,300)"));
}
