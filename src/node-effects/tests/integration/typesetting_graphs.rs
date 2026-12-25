use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use hikari_ass::{SaveOptions, ass_line_text, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_node_effects::build::line_placement;
use hikari_node_effects::karaoke_layout::{Resolution, written_script_resolution_doc};
use hikari_node_effects::{
    GraphTarget, NODE_GRAPH_FORMAT, NodeEffectOptions, NodeEffectRun, NodeGraph, TypesettingGraph,
    apply_node_effect, document_graphs, graph_json, graph_name_of, graph_text, node_graph_presets,
    parse_graph, run_document_graph, typesetting_graphs, validate_graph,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineFields, LineId, SharedLine};

struct FakeMeasure;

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

static DEFAULT_MEASURE: FakeMeasure = FakeMeasure;

fn presets_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/backends/karaoke-presets")
}

fn ts_goldens_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/application/typesetting-graphs")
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

fn lines_of(run: &NodeEffectRun) -> Vec<String> {
    run.lines.iter().map(format_ass_line).collect()
}

fn graph_of(json_str: &str) -> NodeGraph {
    parse_graph(json_str).unwrap()
}

fn comment_line(effect: &str, body: &str) -> String {
    format!("Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,{effect},{body}\n")
}

fn graph_line_of(doc: &SubtitleDocument, name: &str) -> LineId {
    document_graphs(doc)
        .into_iter()
        .find(|g| g.name == name)
        .unwrap()
        .line
}

fn run_graph(
    doc: &SubtitleDocument,
    name: &str,
    mut options: NodeEffectOptions<'_>,
) -> NodeEffectRun {
    if options.measure.is_none() {
        options.measure = Some(&DEFAULT_MEASURE);
    }
    let run = run_document_graph(doc, graph_line_of(doc, name), options).unwrap();
    assert!(run.problems.is_empty(), "problems: {:?}", run.problems);
    run
}

const TYPEWRITER_MIN: &str = r#"{"format": 1, "seed": 0, "target": "lines", "nodes": [
    {"id": "ch", "type": "units.for_each", "fields": {"unit": "char"}},
    {"id": "info", "type": "units.info"},
    {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
    {"id": "emit", "type": "output.emit"}],
  "wires": [
    {"from": "ch.units", "to": "emit.units"}, {"from": "info.position", "to": "pos.point"},
    {"from": "pos.tags", "to": "emit.tags"}]}"#;

const WHOLE_MIN: &str = r#"{"format": 1, "seed": 0, "target": "lines", "nodes": [
    {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
    {"id": "info", "type": "units.info"},
    {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
    {"id": "emit", "type": "output.emit", "fields": {"unit_text": "raw"}}],
  "wires": [
    {"from": "line.units", "to": "emit.units"}, {"from": "info.position", "to": "pos.point"},
    {"from": "pos.tags", "to": "emit.tags"}]}"#;

fn typesetting_document(graph_json_str: &str) -> SubtitleDocument {
    let mut fixture = fs::read_to_string(presets_dir().join("fixture.ass")).unwrap();
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.truncate(pos);
    fixture.push_str(&comment_line(
        "graph ts",
        &graph_text(&graph_of(graph_json_str)),
    ));
    fixture.push_str(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,sign,{\\an7\\pos(100,200)\\fs20}ab\n",
    );
    fixture.push_str("Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra\n");
    load_doc(&fixture)
}

fn line_with_text(doc: &SubtitleDocument, needle: &str) -> LineId {
    for l in doc.lines() {
        if graph_name_of(l).is_none() && String::from_utf8_lossy(&l.text).contains(needle) {
            return l.id;
        }
    }
    panic!("no line containing `{needle}`");
}

fn only_line(id: LineId) -> NodeEffectOptions<'static> {
    let mut set = BTreeSet::new();
    set.insert(id);
    NodeEffectOptions {
        sources: Some(set),
        ..NodeEffectOptions::default()
    }
}

fn library_document(g: &TypesettingGraph) -> SubtitleDocument {
    let mut fixture = fs::read_to_string(presets_dir().join("fixture.ass")).unwrap();
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.truncate(pos);
    fixture.push_str(&comment_line("graph lib", &graph_text(&graph_of(g.graph))));
    fixture.push_str(
        "Dialogue: 2,0:00:01.00,0:00:01.25,Other,,0,0,0,sign,{\\an8\\pos(640,100)\\bord3}Hi กิน\n",
    );
    fixture.push_str("Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra\n");
    load_doc(&fixture)
}

#[test]
fn run_on_the_chosen_lines_of_any_style_at_their_position() {
    let doc = typesetting_document(TYPEWRITER_MIN);
    let run = run_graph(&doc, "ts", only_line(line_with_text(&doc, "ab")));
    assert!(run.typesetting);
    let lines = lines_of(&run);
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,fx ts,{\\pos(100,200)}a"
    );
    assert!(lines[1].ends_with("}b"));
    assert!(!lines[1].contains("{\\pos(100,"));
    assert!(lines[1].contains(",200)}b"));
}

#[test]
fn keep_the_lines_tags_without_its_position() {
    let doc = typesetting_document(WHOLE_MIN);
    let lines = lines_of(&run_graph(
        &doc,
        "ts",
        only_line(line_with_text(&doc, "ab")),
    ));
    assert_eq!(
        lines,
        vec![
            "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,fx ts,{\\pos(100,200)}{\\an7\\fs20}ab"
        ]
    );
}

#[test]
fn run_on_the_translation_and_leave_both_texts_of_their_source() {
    let mut doc = typesetting_document(WHOLE_MIN);
    let sign = line_with_text(&doc, "ab");
    let mut translated = (**doc.line(sign).unwrap()).clone();
    translated.set_translation(b"{\\an7\\pos(300,400)\\fs20}cd".to_vec());
    assert!(doc.replace_line(SharedLine::new(translated.clone())));

    let run = run_graph(&doc, "ts", only_line(sign));
    assert_eq!(
        lines_of(&run),
        vec![
            "Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,fx ts,{\\pos(300,400)}{\\an7\\fs20}cd"
        ]
    );
    assert!(run.lines[0].translation().is_empty());

    assert!(apply_node_effect(&mut doc, &run, None));
    let source = doc.line(sign).unwrap();
    assert_eq!(source.text, translated.text);
    assert_eq!(source.translation(), translated.translation());
}

#[test]
fn need_chosen_lines() {
    let doc = typesetting_document(WHOLE_MIN);
    let run = run_document_graph(
        &doc,
        graph_line_of(&doc, "ts"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..NodeEffectOptions::default()
        },
    )
    .unwrap();
    assert!(!run.ran);
    assert_eq!(run.problems.len(), 1);
    assert_eq!(
        run.problems[0].message,
        "targets the Lines you choose, and none were chosen"
    );
}

#[test]
fn apply_puts_the_lines_after_their_source_and_a_run_again_changes_nothing() {
    let mut doc = typesetting_document(TYPEWRITER_MIN);
    let sign = line_with_text(&doc, "ab");
    let untouched = "Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\k40}ki{\\k35}ra";
    let run = run_graph(&doc, "ts", only_line(sign));
    assert!(apply_node_effect(&mut doc, &run, None));
    let order: Vec<String> = doc
        .lines()
        .filter(|l| graph_name_of(l).is_none())
        .map(|l| format_ass_line(l))
        .collect();
    assert_eq!(order.len(), 4);
    assert_eq!(
        order[0],
        "Comment: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,sign,{\\an7\\pos(100,200)\\fs20}ab"
    );
    assert!(order[1].ends_with("}a"));
    assert!(order[2].ends_with("}b"));
    assert_eq!(order[3], untouched);

    let once = encode_doc(&doc);
    let run2 = run_graph(&doc, "ts", only_line(sign));
    assert!(apply_node_effect(&mut doc, &run2, None));
    assert_eq!(encode_doc(&doc), once);

    let mut reread = load_doc(&once);
    let sign_reread = line_with_text(&reread, "ab");
    let run3 = run_graph(&reread, "ts", only_line(sign_reread));
    assert!(apply_node_effect(&mut reread, &run3, None));
    assert_eq!(encode_doc(&reread), once);
}

#[test]
fn target_is_karaoke_or_lines() {
    let graph = graph_of(WHOLE_MIN);
    assert_eq!(graph.target, GraphTarget::Lines);
    assert_eq!(
        graph_json(&graph),
        graph_json(&graph_of(&graph_text(&graph)))
    );
    assert_eq!(
        graph_json(&graph).get("format").and_then(|v| v.as_i64()),
        Some(i64::from(NODE_GRAPH_FORMAT))
    );
    assert_eq!(
        graph_json(&graph).get("target").and_then(|v| v.as_str()),
        Some("lines")
    );
    let bounce = node_graph_presets()
        .iter()
        .find(|p| p.template_file == "05-bounce.ass")
        .unwrap()
        .graph;
    assert!(graph_json(&graph_of(bounce)).get("target").is_none());
    assert!(parse_graph(r#"{"format": 1, "target": "words", "nodes": []}"#).is_err());
}

#[test]
fn line_placement_reads_the_first_an_and_position() {
    let p = line_placement(r"{\fs20\move(10.5,20,30,40)\an9}a{\pos(1,2)\an1\b1}b", 2);
    assert_eq!(p.align, 9);
    assert_eq!(p.pos, Some((10.5, 20.0)));
    assert_eq!(p.raw_without_position, r"{\fs20\an9}a{\an1\b1}b");
    let none = line_placement(r"{\pos(1)}x{}", 8);
    assert_eq!(none.align, 8);
    assert!(none.pos.is_none());
    assert_eq!(none.raw_without_position, "x{}");
}

#[test]
fn library_graphs_give_their_goldens() {
    assert!(!typesetting_graphs().is_empty());
    for g in typesetting_graphs() {
        assert!(
            validate_graph(&graph_of(g.graph)).is_empty(),
            "library graph `{}` invalid",
            g.id
        );
        let doc = library_document(g);
        let sign = line_with_text(&doc, "Hi");
        let lines = lines_of(&run_graph(&doc, "lib", only_line(sign)));
        assert!(
            !lines.is_empty(),
            "library graph `{}` produced no lines",
            g.id
        );
        let mut one_thread = only_line(sign);
        one_thread.threads = 1;
        assert_eq!(lines, lines_of(&run_graph(&doc, "lib", one_thread)));
        let mut got = String::new();
        for line in &lines {
            got.push_str(line);
            got.push('\n');
        }
        let golden_path = ts_goldens_dir().join(format!("{}.txt", g.id));
        if std::env::var_os("HIKARI_WRITE_GOLDENS").is_some() {
            fs::write(&golden_path, &got).unwrap();
        }
        let golden = fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", golden_path.display()));
        assert_eq!(got, golden, "typesetting graph `{}` mismatch", g.id);
    }
}

#[test]
fn karaoke_to_alpha_keeps_the_syllable_timing() {
    let g = typesetting_graphs()
        .iter()
        .find(|g| g.id == "karaoke-to-alpha")
        .unwrap();
    let doc = library_document(g);
    let times: Vec<String> = lines_of(&run_graph(
        &doc,
        "lib",
        only_line(line_with_text(&doc, "ki")),
    ))
    .into_iter()
    .map(|line| format!("{}{}", &line[12..33], &line[line.rfind('}').unwrap() + 1..]))
    .collect();
    assert_eq!(
        times,
        vec!["0:00:03.00,0:00:04.00ki", "0:00:03.40,0:00:04.00ra"]
    );
}

#[test]
fn a_file_with_play_res_keeps_it() {
    let mut doc = typesetting_document(TYPEWRITER_MIN);
    let run = run_graph(&doc, "ts", only_line(line_with_text(&doc, "ab")));
    assert!(run.resolution.is_none());
    assert!(apply_node_effect(&mut doc, &run, None));
    assert_eq!(
        written_script_resolution_doc(&doc),
        Resolution {
            width: 1280,
            height: 720
        }
    );
}
