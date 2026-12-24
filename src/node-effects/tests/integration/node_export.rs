use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_node_effects::{
    FieldKind, FieldSpec, NodeEffectProblem, NodeGraph, NodeSpec, PluginNode, PortSpec, PortType,
    ProblemSeverity, TemplateFormat, TemplateLine, document_graphs, export_template_lines,
    export_template_lines_session, graph_text, node_graph_presets, parse_graph, plugin_node_type,
    set_plugin_nodes,
};
use hikari_subtitle::LineId;
use serde_json::json;

static PLUGIN_TEST_LOCK: Mutex<()> = Mutex::new(());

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

fn preset_graph(file: &str) -> &'static str {
    node_graph_presets()
        .iter()
        .find(|p| p.template_file == file)
        .unwrap_or_else(|| panic!("missing preset {file}"))
        .graph
}

fn example_graph(example: &str) -> &'static str {
    node_graph_presets()
        .iter()
        .find(|p| p.example == example)
        .unwrap_or_else(|| panic!("missing example {example}"))
        .graph
}

fn preset_document(name: &str, file: &str) -> SubtitleDocument {
    fixture_with(&comment_line(
        &format!("graph {name}"),
        &graph_text(&graph_of(preset_graph(file))),
    ))
}

fn blockers_of(json_str: &str) -> Vec<String> {
    let err = export_template_lines(&graph_of(json_str), "g", TemplateFormat::Stock, false)
        .expect_err("expected export refusal");
    err.into_iter().map(|p| p.node).collect()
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

fn raise_plugin_node(code: &str) -> PluginNode {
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

struct PluginGuard;

impl Drop for PluginGuard {
    fn drop(&mut self) {
        set_plugin_nodes(Vec::new(), BTreeMap::new());
    }
}

#[test]
fn a_plugin_node_blocks_the_export() {
    let _lock = PLUGIN_TEST_LOCK.lock().unwrap();
    set_plugin_nodes(vec![raise_plugin_node("out = i + by")], BTreeMap::new());
    let _guard = PluginGuard;
    let raised = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "raise", "type": "plugin:com.example.raise/by", "fields": {"code": "out = 0", "by": 2}},
        {"id": "layer", "type": "output.emit"}],
      "wires": [{"from": "info.i", "to": "raise.i"}, {"from": "syl.units", "to": "layer.units"},
                {"from": "raise.out", "to": "layer.layer"}]}"#;
    let err = export_template_lines(&graph_of(raised), "g", TemplateFormat::Stock, false)
        .expect_err("plugin node must block export");
    assert!(err.contains(&NodeEffectProblem {
        node: "raise".to_owned(),
        line: None,
        message: "runs in HikariSub's Lua helper, not in the templater".to_owned(),
        severity: ProblemSeverity::Error,
    }));
}

#[test]
fn text_to_drawing_and_combine_have_no_template_form() {
    let trace_into_combine = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "tex", "type": "textures.cells"},
        {"id": "tr", "type": "drawings.trace"},
        {"id": "box", "type": "drawings.shape"},
        {"id": "both", "type": "drawings.combine", "fields": {"op": "intersect"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "tr.units"}, {"from": "tex.texture", "to": "tr.texture"},
                {"from": "tr.drawing", "to": "both.a"}, {"from": "box.drawing", "to": "both.b"},
                {"from": "syl.units", "to": "emit.units"}, {"from": "both.drawing", "to": "emit.drawing"}]}"#;
    let expected = [
        (
            example_graph("text-outlines"),
            "glyphs: draws text with HikariSub's fonts, which the templater can't",
        ),
        (
            example_graph("striped-letters"),
            "striped: combines drawings, which the templater can't",
        ),
        (
            trace_into_combine,
            "both: combines drawings, which the templater can't",
        ),
    ];
    for (graph, reason) in expected {
        let err = export_template_lines(&graph_of(graph), "g", TemplateFormat::Stock, false)
            .expect_err(reason);
        let reasons: BTreeSet<String> = err
            .into_iter()
            .map(|p| format!("{}: {}", p.node, p.message))
            .collect();
        assert!(reasons.contains(reason), "{reasons:?}");
    }
}

#[test]
fn highlights_become_multi_and_inline_fx_becomes_fx() {
    let flashes = export_template_lines(
        &graph_of(example_graph("highlight-flashes")),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    assert_eq!(
        flashes,
        vec![TemplateLine {
            layer: 0,
            effect: "template syl noblank multi".to_owned(),
            text: r"{\an5\pos($center,$middle)\1a&HFF&\t($start,$end,\bord5\3a&HFF&)}".to_owned(),
        }]
    );
    let paint = export_template_lines(
        &graph_of(example_graph("paint-and-cloud")),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    let effects: Vec<&str> = paint.iter().map(|l| l.effect.as_str()).collect();
    assert_eq!(
        effects,
        vec![
            "template syl noblank fx paint",
            "template syl noblank fx cloud",
            "code syl",
            "template syl noblank fxgroup g_rest",
        ]
    );
    assert_eq!(
        paint[2].text,
        r#"fxgroup["g_rest"] = (syl.inline_fx == "")"#
    );
}

#[test]
fn highlights_and_inline_fx_a_template_cant_follow_block_the_export() {
    let blockers = |unit: &str, skip_blank: bool, between_type: &str| -> Vec<String> {
        let json = format!(
            r#"{{"format": 1, "nodes": [
            {{"id": "units", "type": "units.for_each", "fields": {{"unit": "{unit}"}}}},
            {{"id": "hl", "type": "units.highlights", "fields": {{"skip_blank": {skip_blank}}}}},
            {{"id": "x", "type": "{between_type}"}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [{{"from": "units.units", "to": "x.units"}}, {{"from": "x.units", "to": "hl.units"}},
                    {{"from": "hl.units", "to": "emit.units"}}]}}"#
        );
        match export_template_lines(&graph_of(&json), "g", TemplateFormat::Stock, false) {
            Ok(_) => Vec::new(),
            Err(errs) => errs.into_iter().map(|p| p.node).collect(),
        }
    };
    assert_eq!(
        blockers("syl", true, "units.inline_fx"),
        Vec::<String>::new()
    );
    assert_eq!(blockers("line", true, "units.inline_fx"), vec!["hl"]);
    assert_eq!(blockers("syl", false, "units.inline_fx"), vec!["hl"]);
    assert_eq!(blockers("syl", true, "units.repeat"), vec!["x"]);
    assert_eq!(blockers("syl", true, "units.highlights"), vec!["x"]);
}

#[test]
fn classic_fill_in_karaok_becomes_one_line_and_lsyl_template() {
    let lines = export_template_lines(
        &graph_of(preset_graph("01-classic-fill.ass")),
        "Classic fill",
        TemplateFormat::KaraOK,
        false,
    )
    .unwrap();
    assert_eq!(
        lines,
        vec![
            TemplateLine {
                layer: 0,
                effect: "template line classic_fill_emit".to_owned(),
                text: r#"!retime("line", (-300), 300)!{\fad(300,300)\k30}"#.to_owned(),
            },
            TemplateLine {
                layer: 0,
                effect: "template lsyl classic_fill_emit".to_owned(),
                text: r"{\kf$kdur}".to_owned(),
            },
        ]
    );
}

#[test]
fn karaok_export_sets_the_mode_line_in_the_same_step() {
    let mut session = DocumentSession::new(preset_document("bounce", "05-bounce.ass"), false);
    let before = encode_doc(session.document());
    let g_id = graph_line_of(session.document(), "bounce");
    export_template_lines_session(&mut session, g_id, TemplateFormat::KaraOK, false).unwrap();
    assert_eq!(
        session.document().script_info(b"Karaoke Templater"),
        Some(&b"karaOK"[..])
    );
    assert!(session.undo());
    assert_eq!(encode_doc(session.document()), before);
}

#[test]
fn nodes_without_a_template_form_block_the_export_by_name() {
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "grad", "type": "colours.gradient"},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "grad.colour", "to": "c.colour"}, {"from": "c.tags", "to": "emit.tags"},
                {"from": "syl.units", "to": "emit.units"}]}"#
        ),
        vec!["grad"]
    );
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "long", "type": "math.compare", "fields": {"op": "greater", "b": 300}},
        {"id": "later", "type": "math.calculate", "fields": {"op": "add", "b": 100}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "info.duration", "to": "long.a"}, {"from": "long.result", "to": "emit.when"},
                {"from": "info.start", "to": "later.a"}, {"from": "later.result", "to": "emit.start"},
                {"from": "syl.units", "to": "emit.units"}]}"#
        ),
        vec!["long", "emit"]
    );
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line", "skip_blank": false}},
        {"id": "time", "type": "time.retime", "fields": {"mode": "syl"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "line.units", "to": "emit.units"}, {"from": "time.start", "to": "emit.start"},
                {"from": "time.end", "to": "emit.end"}]}"#
        ),
        vec!["time"]
    );
}

#[test]
fn audio_peaks_block_the_export() {
    let err = export_template_lines(
        &graph_of(&peak_graph("{}")),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .expect_err("audio peaks must block export");
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].node, "peak");
    assert_eq!(err[0].message, "reads the audio, which the templater can't");
}

#[test]
fn move_pieces_lua_path_respects_trust_and_outside_build_refuses() {
    let lua_path = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path_expression": "u.x + t * 50, u.y"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    let untrusted =
        export_template_lines(&lua_path, "g", TemplateFormat::Stock, false).unwrap_err();
    assert_eq!(untrusted.len(), 1);
    assert_eq!(untrusted[0].node, "mv");
    assert_eq!(
        untrusted[0].message,
        "runs only once you trust this Document's Lua"
    );

    let trusted = export_template_lines(&lua_path, "g", TemplateFormat::Stock, true).unwrap();
    assert_eq!(trusted.len(), 3);
    assert!(trusted[0].text.contains("hk_compile_path"));

    let outside = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"},
        {"from": "mv.tags", "to": "emit.tags"}]}"#,
    );
    let outside_res =
        export_template_lines(&outside, "g", TemplateFormat::Stock, true).unwrap_err();
    assert_eq!(outside_res.len(), 1);
    assert_eq!(outside_res[0].node, "mv");
    assert_eq!(outside_res[0].message, "moves pieces only inside a Build");
}

#[test]
fn export_uses_shared_tag_precision_formatter() {
    let auto_g = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "rot", "type": "tags.tag", "fields": {"tag": "frz", "value": -12.345}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "rot.tags", "to": "emit.tags"}]}"#,
    );
    let auto_lines = export_template_lines(&auto_g, "g", TemplateFormat::Stock, false).unwrap();
    assert_eq!(auto_lines[0].text, r"{\frz-12.35}");

    let fixed_g = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "rot", "type": "tags.tag", "fields": {"tag": "frz", "value": -12.34567, "precision": "4"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "rot.tags", "to": "emit.tags"}]}"#,
    );
    let fixed_lines = export_template_lines(&fixed_g, "g", TemplateFormat::Stock, false).unwrap();
    assert_eq!(fixed_lines[0].text, r"{\frz-12.3457}");
}

#[test]
fn texture_presets_export_as_template_lines() {
    for (example, loop_count) in [("noise-fill", "loop 4"), ("striped-text", "loop 2")] {
        let graph = graph_of(example_graph(example));
        for format in [TemplateFormat::Stock, TemplateFormat::KaraOK] {
            let lines = export_template_lines(&graph, "g", format, false)
                .unwrap_or_else(|e| panic!("{example} ({format:?}): {e:?}"));
            assert!(
                lines.iter().any(|l| l.effect.contains(loop_count)),
                "{example} ({format:?}): {lines:?}"
            );
            assert!(
                lines.iter().any(|l| l.text.contains("hk_tx_go(")),
                "{example} ({format:?}): {lines:?}"
            );
        }
    }
    assert_eq!(blockers_of(example_graph("gradient-strips")), vec!["strip"]);
}
