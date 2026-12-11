use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use hikari_ass::{SaveOptions, ass_line_text, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_lua_protocol::{LuaNodePort, NodeCall, NodeFailure, NodeRows, NodeValue};
use hikari_node_effects::karaoke_layout::{
    Resolution, lacks_script_resolution, written_script_resolution_doc,
};
use hikari_node_effects::{
    FieldKind, FieldSpec, NodeEffectCache, NodeEffectOptions, NodeEffectProgress, NodeEffectRun,
    NodeGraph, NodeSpec, NodeValueTrace, PluginNode, PluginNodesHeld, PortSpec, PortType,
    apply_node_effect, apply_node_effect_session, document_graphs, graph_text, grouped_nodes,
    is_generated_by, node_graph_presets, node_ports, parse_graph, plugin_node, plugin_node_type,
    run_document_graph, set_plugin_nodes, validate_graph,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineFields, LineId, SharedLine};
use serde_json::json;

static PLUGIN_TEST_LOCK: Mutex<()> = Mutex::new(());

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

fn encode_doc(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap()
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

fn is_foldable_generated_line(line: &Line) -> bool {
    !line.comment && (line.effect == b"fx" || line.effect.starts_with(b"fx "))
}

// parity: NodeEffectPreset.GivesTheTemplatersLinesByteForByte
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

// parity: NodeEffects.ATraceRecordsWhatEachNodeGaveOnTheFirstLine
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

// parity: NodeEffects.GroupingNodesChangesNoLine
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

// parity: NodeEffects.TheSameGraphGivesTheSameLinesOnEveryRunAndThreadCount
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

// parity: NodeEffects.ARunCountsTheLinesItFinished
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

// parity: NodeEffects.AStoppedRunAppliesNothing
#[test]
fn a_stopped_run_applies_nothing() {
    let doc = preset_document(&PRESETS[2]);
    let progress = NodeEffectProgress::default();
    progress.stop.store(true, Ordering::Relaxed);
    let run = run_graph(
        &doc,
        "sparkles",
        NodeEffectOptions {
            progress: Some(&progress),
            ..NodeEffectOptions::default()
        },
    );
    assert!(!run.ran);
    assert!(run.lines.is_empty());
    assert_eq!(progress.done.load(Ordering::Relaxed), 0);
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

// parity: NodeEffects.CharUnitsAreWholeGraphemeClusters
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

// parity: NodeEffects.RandomNumbersComeOnlyFromTheSeed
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

// parity: NodeEffects.RegeneratingOneGraphLeavesAnothersLinesAlone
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

// parity: NodeEffects.ApplyCommentsOutTheSourcesAndAReRunChangesNothing
#[test]
fn apply_comments_out_the_sources_and_a_re_run_changes_nothing() {
    let mut doc = preset_document(&PRESETS[0]);
    let run = run_graph(&doc, "fill", NodeEffectOptions::default());
    assert!(apply_node_effect(&mut doc, &run, None));
    let karaoke = doc
        .lines()
        .filter(|l| l.comment && l.effect == b"karaoke")
        .count();
    assert_eq!(karaoke, 3);
    let once = encode_doc(&doc);
    let run2 = run_graph(&doc, "fill", NodeEffectOptions::default());
    assert!(apply_node_effect(&mut doc, &run2, None));
    assert_eq!(encode_doc(&doc), once);

    let mut reread = load_doc(&once);
    let mut first_kara = BTreeSet::new();
    for l in reread.lines() {
        if l.comment && l.effect == b"karaoke" && first_kara.is_empty() {
            first_kara.insert(l.id);
        }
    }
    let owners = run_graph(&reread, "fill", NodeEffectOptions::default());
    let some = run_graph(
        &reread,
        "fill",
        NodeEffectOptions {
            sources: Some(first_kara),
            ..NodeEffectOptions::default()
        },
    );
    assert_eq!(some.lines.len(), 1);
    assert!(apply_node_effect(&mut reread, &some, Some(&owners)));
    assert_eq!(encode_doc(&reread), once);
}

// parity: NodeEffects.ApplyIsOneUndoStep
#[test]
fn apply_is_one_undo_step() {
    let mut session = DocumentSession::new(preset_document(&PRESETS[1]), false);
    let before = encode_doc(session.document());
    let run = run_graph(session.document(), "bounce", NodeEffectOptions::default());
    apply_node_effect_session(&mut session, &run, None).unwrap();
    assert_ne!(encode_doc(session.document()), before);
    assert!(session.undo());
    assert_eq!(encode_doc(session.document()), before);
}

fn without_play_res(doc: &SubtitleDocument) -> SubtitleDocument {
    let mut ass = encode_doc(doc);
    for key in ["PlayResX: 1280", "PlayResY: 720"] {
        if let Some(at) = ass.find(key) {
            let end = ass[at..].find('\n').map_or(ass.len(), |n| at + n + 1);
            ass.replace_range(at..end, "");
        }
    }
    load_doc(&ass)
}

// parity: NodeEffects.ApplyIntoAFileWithoutPlayResWritesThePlayersSizeInTheSameStep
#[test]
fn apply_into_a_file_without_play_res_writes_the_players_size_in_the_same_step() {
    let mut session = DocumentSession::new(without_play_res(&preset_document(&PRESETS[1])), false);
    assert!(lacks_script_resolution(written_script_resolution_doc(
        session.document()
    )));
    let before = encode_doc(session.document());
    let run = run_graph(session.document(), "bounce", NodeEffectOptions::default());
    assert_eq!(
        run.resolution,
        Some(Resolution {
            width: 384,
            height: 288
        })
    );
    apply_node_effect_session(&mut session, &run, None).unwrap();
    assert_eq!(
        written_script_resolution_doc(session.document()),
        Resolution {
            width: 384,
            height: 288
        }
    );
    assert!(session.undo());
    assert_eq!(encode_doc(session.document()), before);
}

// parity: NodeEffects.AFileWithoutPlayResThatGetsNoLinesSavesAsItWas
#[test]
fn a_file_without_play_res_that_gets_no_lines_saves_as_it_was() {
    let mut doc = without_play_res(&preset_document(&PRESETS[1]));
    let before = encode_doc(&doc);
    let run = run_graph(
        &doc,
        "bounce",
        NodeEffectOptions {
            sources: Some(BTreeSet::new()),
            ..NodeEffectOptions::default()
        },
    );
    assert!(run.lines.is_empty());
    assert!(!apply_node_effect(&mut doc, &run, None));
    assert_eq!(encode_doc(&doc), before);
}

// parity: NodeEffects.GeneratedLinesFoldInTheGrid
#[test]
fn generated_lines_fold_in_the_grid() {
    let doc = preset_document(&PRESETS[0]);
    let run = run_graph(&doc, "fill", NodeEffectOptions::default());
    assert!(!run.lines.is_empty());
    for l in &run.lines {
        assert!(is_foldable_generated_line(l));
    }
}

// parity: NodeEffects.TheCacheGivesTheSameLinesWithoutMeasuringAgain
#[test]
fn the_cache_gives_the_same_lines_without_measuring_again() {
    let doc = preset_document(&PRESETS[2]);
    let cache = NodeEffectCache::new();
    let measure = FakeMeasure::new();
    let first = lines_of(&run_graph(
        &doc,
        "sparkles",
        NodeEffectOptions {
            cache: Some(&cache),
            measure: Some(&measure),
            ..NodeEffectOptions::default()
        },
    ));
    assert_eq!(cache.len(), 2 * 3);
    let second = lines_of(&run_graph(
        &doc,
        "sparkles",
        NodeEffectOptions {
            cache: Some(&cache),
            measure: Some(&measure),
            ..NodeEffectOptions::default()
        },
    ));
    assert_eq!(second, first);
    assert_eq!(cache.len(), 2 * 3);
    assert_eq!(first, golden_lines(PRESETS[2].golden, "sparkles"));
}

struct FakeLua {
    calls: Arc<Mutex<Vec<usize>>>,
}

impl LuaNodePort for FakeLua {
    fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        self.calls.lock().unwrap().push(call.rows.len());
        let mut out = Vec::with_capacity(call.rows.len());
        for row in &call.rows {
            let v = match row[0] {
                NodeValue::Number(d) => d * 2.0,
                _ => 0.0,
            };
            out.push(vec![NodeValue::Number(v)]);
        }
        Ok(out)
    }
}

const LUA_GRAPH: &str = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "info", "type": "units.info"},
    {"id": "double", "type": "lua.code", "fields": {"code": "out = i * 2",
        "inputs": [{"name": "i", "type": "Number"}], "outputs": [{"name": "out", "type": "Number"}]}},
    {"id": "layer", "type": "output.emit"}],
  "wires": [{"from": "info.i", "to": "double.i"}, {"from": "syl.units", "to": "layer.units"},
            {"from": "double.out", "to": "layer.layer"}]}"#;

// parity: NodeEffects.ALuaNodeRunsOnlyWithTheUsersTrustAndOncePerLine
#[test]
fn a_lua_node_runs_only_with_the_users_trust_and_once_per_line() {
    let doc = fixture_with(&comment_line(
        "graph doubled",
        &graph_text(&graph_of(LUA_GRAPH)),
    ));
    let measure = FakeMeasure::new();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(FakeLua {
        calls: Arc::clone(&calls),
    }));

    let untrusted = run_document_graph(
        &doc,
        graph_line_of(&doc, "doubled"),
        NodeEffectOptions {
            measure: Some(&measure),
            lua: Some(&lua),
            ..NodeEffectOptions::default()
        },
    )
    .unwrap();
    assert!(!untrusted.ran);
    assert!(untrusted.lines.is_empty());
    assert_eq!(untrusted.problems.len(), 1);
    assert_eq!(untrusted.problems[0].node, "double");
    assert!(calls.lock().unwrap().is_empty());
    let mut unchanged = doc.clone();
    assert!(!apply_node_effect(&mut unchanged, &untrusted, None));

    let run = run_graph(
        &doc,
        "doubled",
        NodeEffectOptions {
            measure: Some(&measure),
            lua: Some(&lua),
            trust_lua: true,
            ..NodeEffectOptions::default()
        },
    );
    assert_eq!(*calls.lock().unwrap(), vec![7, 5, 5]);
    assert_eq!(run.lines.len(), 17);
    assert_eq!(run.lines[0].layer.value, 2);
    assert_eq!(run.lines[1].layer.value, 4);
}

struct RecordingLua {
    codes: Arc<Mutex<Vec<String>>>,
}

impl LuaNodePort for RecordingLua {
    fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        self.codes.lock().unwrap().push(call.code.clone());
        let mut out = Vec::with_capacity(call.rows.len());
        for row in &call.rows {
            let a = match row[0] {
                NodeValue::Number(d) => d,
                _ => 0.0,
            };
            let b = match row[1] {
                NodeValue::Number(d) => d,
                _ => 0.0,
            };
            out.push(vec![NodeValue::Number(a + b)]);
        }
        Ok(out)
    }
}

fn raise_node(code: &str) -> PluginNode {
    PluginNode {
        plugin: "com.example.raise".to_owned(),
        plugin_name: "Raise".to_owned(),
        title: "Raise".to_owned(),
        code: code.to_owned(),
        spec: NodeSpec {
            id: plugin_node_type("com.example.raise", "by"),
            category: "com.example.raise".to_owned(),
            summary: "Raise".to_owned(),
            inputs: vec![
                PortSpec::new("i", PortType::Number),
                PortSpec::new("by", PortType::Number),
            ],
            outputs: vec![PortSpec::new("out", PortType::Number)],
            fields: vec![FieldSpec {
                name: "by".to_owned(),
                kind: FieldKind::Number,
                fallback: json!(10),
                summary: "Its value while no wire reaches it.".to_owned(),
                choices: Vec::new(),
                choices_meta: Vec::new(),
                minimum: None,
                maximum: None,
                unit: String::new(),
                shown_when: None,
            }],
            since: 1,
            dynamic_ports: false,
        },
    }
}

const RAISED_GRAPH: &str = r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "info", "type": "units.info"},
    {"id": "raise", "type": "plugin:com.example.raise/by", "fields": {"code": "out = 0", "by": 2}},
    {"id": "layer", "type": "output.emit"}],
  "wires": [{"from": "info.i", "to": "raise.i"}, {"from": "syl.units", "to": "layer.units"},
            {"from": "raise.out", "to": "layer.layer"}]}"#;

struct PluginGuard;

impl PluginGuard {
    fn set(nodes: Vec<PluginNode>, unavailable: BTreeMap<String, String>) -> Self {
        set_plugin_nodes(nodes, unavailable);
        Self
    }
}

impl Drop for PluginGuard {
    fn drop(&mut self) {
        set_plugin_nodes(Vec::new(), BTreeMap::new());
    }
}

fn problem_strings(graph: &NodeGraph) -> Vec<String> {
    validate_graph(graph)
        .into_iter()
        .map(|p| format!("{}: {}", p.node, p.message))
        .collect()
}

// parity: NodePlugins.APluginNodeRunsThePluginsCodeWithoutTheDocumentsTrust
#[test]
fn a_plugin_node_runs_the_plugins_code_without_the_documents_trust() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    let _guard = PluginGuard::set(vec![raise_node("out = i + by")], BTreeMap::new());
    let doc = fixture_with(&comment_line(
        "graph raised",
        &graph_text(&graph_of(RAISED_GRAPH)),
    ));
    let measure = FakeMeasure::new();
    let codes = Arc::new(Mutex::new(Vec::new()));
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(RecordingLua {
        codes: Arc::clone(&codes),
    }));
    let run = run_graph(
        &doc,
        "raised",
        NodeEffectOptions {
            measure: Some(&measure),
            lua: Some(&lua),
            ..NodeEffectOptions::default()
        },
    );
    assert!(run.ran);
    assert_eq!(codes.lock().unwrap()[0], "out = i + by");
    assert_eq!(run.lines.len(), 17);
    assert_eq!(run.lines[0].layer.value, 3);
}

// parity: NodePlugins.ATurnedOffMissingOrUntrustedPluginKeepsTheNodeAndWritesNothing
#[test]
fn a_turned_off_missing_or_untrusted_plugin_keeps_the_node_and_writes_nothing() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    let graph = graph_of(RAISED_GRAPH);
    {
        let mut unavail = BTreeMap::new();
        unavail.insert("com.example.raise".to_owned(), "Raise".to_owned());
        let _guard = PluginGuard::set(Vec::new(), unavail);
        assert_eq!(
            problem_strings(&graph),
            vec!["raise: comes from the plugin \"Raise\", which is turned off or not trusted"]
        );
        let doc = fixture_with(&comment_line("graph raised", &graph_text(&graph)));
        let measure = FakeMeasure::new();
        let codes = Arc::new(Mutex::new(Vec::new()));
        let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(RecordingLua {
            codes: Arc::clone(&codes),
        }));
        let run = run_document_graph(
            &doc,
            graph_line_of(&doc, "raised"),
            NodeEffectOptions {
                measure: Some(&measure),
                lua: Some(&lua),
                ..NodeEffectOptions::default()
            },
        )
        .unwrap();
        assert!(!run.ran);
        assert!(run.lines.is_empty());
        assert!(codes.lock().unwrap().is_empty());
        assert_eq!(
            document_graphs(&doc)[0].graph.as_ref().unwrap().nodes[2].node_type,
            "plugin:com.example.raise/by"
        );
    }
    assert_eq!(
        problem_strings(&graph),
        vec!["raise: comes from the plugin \"com.example.raise\", which is not installed"]
    );
    let _guard = PluginGuard::set(vec![raise_node("out = i")], BTreeMap::new());
    let renamed = RAISED_GRAPH.replace("/by\"", "/up\"");
    assert_eq!(
        problem_strings(&graph_of(&renamed)),
        vec!["raise: is not a node of the plugin \"Raise\""]
    );
}

// parity: NodePlugins.ARunKeepsThePluginNodesItStartedWith
#[test]
fn a_run_keeps_the_plugin_nodes_it_started_with() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    let _guard = PluginGuard::set(vec![raise_node("out = i + by")], BTreeMap::new());
    let doc = fixture_with(&comment_line(
        "graph raised",
        &graph_text(&graph_of(RAISED_GRAPH)),
    ));
    struct ClearingLua {
        inner: RecordingLua,
    }
    impl LuaNodePort for ClearingLua {
        fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
            set_plugin_nodes(Vec::new(), BTreeMap::new());
            self.inner.run(call)
        }
    }
    let codes = Arc::new(Mutex::new(Vec::new()));
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(ClearingLua {
        inner: RecordingLua {
            codes: Arc::clone(&codes),
        },
    }));
    let cleared = run_graph(
        &doc,
        "raised",
        NodeEffectOptions {
            lua: Some(&lua),
            ..NodeEffectOptions::default()
        },
    );
    assert!(cleared.ran);
    assert_eq!(cleared.lines.len(), 17);
    assert!(plugin_node("plugin:com.example.raise/by").is_none());

    set_plugin_nodes(vec![raise_node("out = i + by")], BTreeMap::new());
    {
        let _held = PluginNodesHeld::new();
        set_plugin_nodes(Vec::new(), BTreeMap::new());
        assert!(plugin_node("plugin:com.example.raise/by").is_some());
        let plain: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(RecordingLua {
            codes: Arc::new(Mutex::new(Vec::new())),
        }));
        let run = run_graph(
            &doc,
            "raised",
            NodeEffectOptions {
                lua: Some(&plain),
                ..NodeEffectOptions::default()
            },
        );
        assert!(run.ran);
        assert_eq!(run.lines.len(), 17);
    }
    assert!(plugin_node("plugin:com.example.raise/by").is_none());
}

// parity: NodePlugins.SyncingUnchangedNodesKeepsOneCopyOfEach
#[test]
fn syncing_unchanged_nodes_keeps_one_copy_of_each() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    let ty = "plugin:com.example.raise/by";
    let _guard = PluginGuard::set(vec![raise_node("out = i + by")], BTreeMap::new());
    let first = plugin_node(ty).unwrap();
    for _ in 0..100 {
        set_plugin_nodes(vec![raise_node("out = i + by")], BTreeMap::new());
    }
    assert!(Arc::ptr_eq(&plugin_node(ty).unwrap(), &first));

    let mut unavail = BTreeMap::new();
    unavail.insert("com.example.raise".to_owned(), "Raise".to_owned());
    set_plugin_nodes(Vec::new(), unavail);
    set_plugin_nodes(vec![raise_node("out = i + by")], BTreeMap::new());
    assert!(Arc::ptr_eq(&plugin_node(ty).unwrap(), &first));

    set_plugin_nodes(vec![raise_node("out = i")], BTreeMap::new());
    let updated = plugin_node(ty).unwrap();
    assert!(!Arc::ptr_eq(&updated, &first));
    assert_eq!(updated.code, "out = i");
    assert_eq!(first.code, "out = i + by");
}

// parity: NodePlugins.PluginNodesChangingUnderRunsNeverEndTheProgram
#[test]
fn plugin_nodes_changing_under_runs_never_end_the_program() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    let _guard = PluginGuard::set(Vec::new(), BTreeMap::new());
    let done = AtomicBool::new(false);
    let unaccounted = AtomicI32::new(0);
    thread::scope(|s| {
        s.spawn(|| {
            let doc = fixture_with(&comment_line(
                "graph raised",
                &graph_text(&graph_of(RAISED_GRAPH)),
            ));
            for _ in 0..40 {
                let measure = FakeMeasure::new();
                let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(RecordingLua {
                    codes: Arc::new(Mutex::new(Vec::new())),
                }));
                let run = run_document_graph(
                    &doc,
                    graph_line_of(&doc, "raised"),
                    NodeEffectOptions {
                        measure: Some(&measure),
                        lua: Some(&lua),
                        ..NodeEffectOptions::default()
                    },
                );
                if run.is_err() || matches!(run, Ok(r) if !r.ran && r.problems.is_empty()) {
                    unaccounted.fetch_add(1, Ordering::Relaxed);
                }
            }
            done.store(true, Ordering::Relaxed);
        });
        for _ in 0..4000 {
            if done.load(Ordering::Relaxed) {
                break;
            }
            set_plugin_nodes(vec![raise_node("out = i + by")], BTreeMap::new());
            set_plugin_nodes(Vec::new(), BTreeMap::new());
        }
    });
    assert_eq!(unaccounted.load(Ordering::Relaxed), 0);
}

// parity: NodePlugins.NewPluginCodeRunsAgainPastTheCache
#[test]
fn new_plugin_code_runs_again_past_the_cache() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    let doc = fixture_with(&comment_line(
        "graph raised",
        &graph_text(&graph_of(RAISED_GRAPH)),
    ));
    let measure = FakeMeasure::new();
    let codes = Arc::new(Mutex::new(Vec::new()));
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(RecordingLua {
        codes: Arc::clone(&codes),
    }));
    let cache = NodeEffectCache::new();
    {
        let _guard = PluginGuard::set(vec![raise_node("out = i + by")], BTreeMap::new());
        run_graph(
            &doc,
            "raised",
            NodeEffectOptions {
                measure: Some(&measure),
                lua: Some(&lua),
                cache: Some(&cache),
                ..NodeEffectOptions::default()
            },
        );
        run_graph(
            &doc,
            "raised",
            NodeEffectOptions {
                measure: Some(&measure),
                lua: Some(&lua),
                cache: Some(&cache),
                ..NodeEffectOptions::default()
            },
        );
    }
    let once = codes.lock().unwrap().len();
    let _guard = PluginGuard::set(vec![raise_node("out = i + by + 1")], BTreeMap::new());
    run_graph(
        &doc,
        "raised",
        NodeEffectOptions {
            measure: Some(&measure),
            lua: Some(&lua),
            cache: Some(&cache),
            ..NodeEffectOptions::default()
        },
    );
    let all = codes.lock().unwrap();
    assert!(all.len() > once);
    assert_eq!(all.last().map(String::as_str), Some("out = i + by + 1"));
}

// parity: NodeEffects.ALuaHelperThatStopsEndsTheRunAndItWritesNothing
#[test]
fn a_lua_helper_that_stops_ends_the_run_and_it_writes_nothing() {
    struct StoppingLua {
        calls: Arc<AtomicUsize>,
    }
    impl LuaNodePort for StoppingLua {
        fn run(&mut self, _call: &NodeCall) -> Result<NodeRows, NodeFailure> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Err(NodeFailure {
                message: "took longer than 10 seconds and was stopped".to_owned(),
                stops_run: true,
            })
        }
    }
    let doc = fixture_with(&comment_line(
        "graph doubled",
        &graph_text(&graph_of(LUA_GRAPH)),
    ));
    let measure = FakeMeasure::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let lua: Mutex<Box<dyn LuaNodePort + Send>> = Mutex::new(Box::new(StoppingLua {
        calls: Arc::clone(&calls),
    }));
    let run = run_document_graph(
        &doc,
        graph_line_of(&doc, "doubled"),
        NodeEffectOptions {
            measure: Some(&measure),
            lua: Some(&lua),
            trust_lua: true,
            ..NodeEffectOptions::default()
        },
    )
    .unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(!run.ran);
    assert!(run.lines.is_empty());
    assert_eq!(run.problems.len(), 1);
    assert_eq!(run.problems[0].node, "double");
    assert_eq!(
        run.problems[0].message,
        "took longer than 10 seconds and was stopped"
    );
    let mut unchanged = doc.clone();
    assert!(!apply_node_effect(&mut unchanged, &run, None));
}

// parity: NodeEffects.AGroupRunsAsItsNodesWould
#[test]
fn a_group_runs_as_its_nodes_would() {
    let flat = graph_of(preset_graph("01-classic-fill.ass"));
    let grouped = graph_of(
        r#"{"format": 1, "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
    {"id": "syl", "type": "units.for_each", "fields": {"unit": "syl", "skip_blank": false}},
    {"id": "info", "type": "units.info"},
    {"id": "kf", "type": "tags.tag", "fields": {"tag": "kf"}},
    {"id": "join", "type": "text.join"},
    {"id": "time", "type": "time.retime", "fields": {"mode": "line", "start_offset": -300, "end_offset": 300}},
    {"id": "in", "type": "values.number", "fields": {"value": 300}},
    {"id": "intro", "type": "groups.group", "fields": {"graph": {"nodes": [
        {"id": "input", "type": "groups.input", "fields": {"ports": [{"name": "fade_in", "type": "Time"}]}},
        {"id": "fade", "type": "tags.fade", "fields": {"fade_out": 300}},
        {"id": "k", "type": "tags.tag", "fields": {"tag": "k", "value": 30}},
        {"id": "output", "type": "groups.output", "fields": {"ports": [{"name": "tags", "type": "Tags"}]}}],
      "wires": [{"from": "input.fade_in", "to": "fade.fade_in"}, {"from": "fade.tags", "to": "k.before"},
                {"from": "k.tags", "to": "output.tags"}]}}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "info.kdur", "to": "kf.value"}, {"from": "syl.units", "to": "join.units"},
    {"from": "kf.tags", "to": "join.tags"}, {"from": "in.value", "to": "intro.fade_in"},
    {"from": "line.units", "to": "emit.units"}, {"from": "time.start", "to": "emit.start"},
    {"from": "time.end", "to": "emit.end"}, {"from": "intro.tags", "to": "emit.tags"},
    {"from": "join.text", "to": "emit.text"}]}"#,
    );
    assert!(validate_graph(&grouped).is_empty());
    let ports = node_ports(&grouped.nodes[7]).unwrap();
    assert_eq!(ports.inputs.len(), 1);
    assert_eq!(ports.inputs[0].port_type, PortType::Time);
    assert_eq!(ports.outputs[0].name, "tags");
    let a = fixture_with(&format!(
        "{}{}",
        comment_line("graph fill", &graph_text(&flat)),
        comment_line("", "")
    ));
    let b = fixture_with(&format!(
        "{}{}",
        comment_line("graph fill", &graph_text(&grouped)),
        comment_line("", "")
    ));
    assert_eq!(
        lines_of(&run_graph(&a, "fill", NodeEffectOptions::default())),
        lines_of(&run_graph(&b, "fill", NodeEffectOptions::default()))
    );
}
