use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use hikari_ass::{SaveOptions, ass_line_text, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_node_effects::random::{RandomPlace, RandomScope, scope_named, seed};
use hikari_node_effects::{
    AudioPeaksInput, FieldKind, FieldSpec, NodeEffectOptions, NodeEffectProblem, NodeEffectRun,
    NodeGraph, NodeSpec, PluginNode, PortSpec, PortType, ProblemSeverity, TemplateFormat,
    TemplateLine, document_graphs, export_template_lines, export_template_lines_session,
    graph_text, node_graph_presets, node_ports, parse_graph, plugin_node_type, run_document_graph,
    set_plugin_nodes, validate_graph,
};
use hikari_seams::{
    AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, TextExtents, TextMeasurePort,
    TextMeasureStyle,
};
use hikari_subtitle::{Line, LineFields, LineId};
use serde_json::json;

static PLUGIN_TEST_LOCK: Mutex<()> = Mutex::new(());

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
                min_out.push(slice.iter().copied().min().unwrap_or(0));
                max_out.push(slice.iter().copied().max().unwrap_or(0));
            }
        }
        Ok(AudioPeakBuckets {
            min: min_out,
            max: max_out,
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

fn between(line: &str, from: &str, to: char) -> String {
    let Some(at) = line.find(from) else {
        return String::new();
    };
    let rest = &line[at + from.len()..];
    let stop = rest.find([to, '\\', '}']).unwrap_or(rest.len());
    rest[..stop].to_owned()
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

// parity: NodePlugins.APluginNodeBlocksTheExport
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

// parity: NodeEffectExport.TextToDrawingAndCombineHaveNoTemplateForm
#[test]
fn text_to_drawing_and_combine_have_no_template_form() {
    let expected = BTreeMap::from([
        (
            "text-outlines",
            "glyphs: draws text with HikariSub's fonts, which the templater can't",
        ),
        (
            "striped-letters",
            "striped: combines drawings, which the templater can't",
        ),
    ]);
    for (example, reason) in expected {
        let err = export_template_lines(
            &graph_of(example_graph(example)),
            "g",
            TemplateFormat::Stock,
            false,
        )
        .expect_err(example);
        let reasons: BTreeSet<String> = err
            .into_iter()
            .map(|p| format!("{}: {}", p.node, p.message))
            .collect();
        assert!(reasons.contains(reason), "{example}: {reasons:?}");
    }
}

// parity: NodeEffectExport.HighlightsBecomeMultiAndInlineFxBecomesFx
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

// parity: NodeEffectExport.HighlightsAndInlineFxATemplateCantFollowBlockTheExport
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

// parity: NodeEffectExport.ClassicFillBecomesOnePreLineAndLineTemplate
#[test]
fn classic_fill_becomes_one_pre_line_and_line_template() {
    let lines = export_template_lines(
        &graph_of(preset_graph("01-classic-fill.ass")),
        "Classic fill",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    assert_eq!(
        lines,
        vec![
            TemplateLine {
                layer: 0,
                effect: "template pre-line classic_fill_emit".to_owned(),
                text: r#"!retime("line", (-300), 300)!{\fad(300,300)\k30}"#.to_owned(),
            },
            TemplateLine {
                layer: 0,
                effect: "template line classic_fill_emit".to_owned(),
                text: r"{\kf$kdur}".to_owned(),
            },
        ]
    );
}

// parity: NodeEffectExport.ClassicFillInKaraOKBecomesOneLineAndLsylTemplate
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

// parity: NodeEffectExport.KaraOKExportSetsTheModeLineInTheSameStep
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

// parity: NodeEffectExport.SparklesLoopsAndDrawsWithoutText
#[test]
fn sparkles_loops_and_draws_without_text() {
    let lines = export_template_lines(
        &graph_of(preset_graph("07-sparkles.ass")),
        "s",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].layer, 1);
    assert_eq!(lines[1].effect, "template syl noblank notext loop 8");
    assert!(lines[1].text.ends_with(r"\p1}m 0 -5 l 5 0 0 5 -5 0"));
}

// parity: NodeEffectExport.NodesWithoutATemplateFormBlockTheExportByName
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

// parity: NodeEffectExport.AudioPeaksBlockTheExport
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

// parity: NodeEffectExport.StripsCopiesAndDynamicParticlesBlockTheExport
#[test]
fn strips_copies_and_dynamic_particles_block_the_export() {
    for node_type in ["units.clip_gradient", "units.array"] {
        let json = format!(
            r#"{{"format": 1, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "many", "type": "{node_type}"}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [{{"from": "syl.units", "to": "many.units"}}, {{"from": "many.units", "to": "emit.units"}}]}}"#
        );
        let err = export_template_lines(&graph_of(&json), "g", TemplateFormat::Stock, false)
            .expect_err(node_type);
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].node, "many");
        assert!(err[0].message.contains("which"));
    }
    let dyn_err = export_template_lines(
        &graph_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "many", "type": "units.particles"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "many.units"}, {"from": "info.i", "to": "many.count"},
                {"from": "many.units", "to": "emit.units"}]}"#,
        ),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .expect_err("dynamic particles must block export");
    assert_eq!(dyn_err.len(), 1);
    assert_eq!(dyn_err[0].node, "many");
    assert!(dyn_err[0].message.contains("constant whole number"));
}

// parity: NodeEffectExport.ExportAddsTheTemplateLinesAfterTheGraphInOneStep
#[test]
fn export_adds_the_template_lines_after_the_graph_in_one_step() {
    let mut session = DocumentSession::new(preset_document("bounce", "05-bounce.ass"), false);
    let before = encode_doc(session.document());
    let g_id = graph_line_of(session.document(), "bounce");
    export_template_lines_session(&mut session, g_id, TemplateFormat::Stock, false).unwrap();
    let mut added = Vec::new();
    let mut after = false;
    for l in session.document().lines() {
        if after && l.effect.starts_with(b"template ") {
            added.push(l);
        }
        after = after || l.id == g_id;
    }
    assert_eq!(added.len(), 4);
    for l in added {
        assert!(l.comment);
        assert_eq!(l.style, b"Romaji");
        assert_eq!(l.effect, b"template syl noblank");
    }
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(&b"Export as template lines"[..])
    );
    assert!(session.undo());
    assert_eq!(encode_doc(session.document()), before);
}

// parity: NodeEffectExport.ABypassedNodeExportsAsItsPassThrough
#[test]
fn a_bypassed_node_exports_as_its_pass_through() {
    let mut graph = graph_of(preset_graph("01-classic-fill.ass"));
    graph.nodes.iter_mut().find(|n| n.id == "k").unwrap().bypass = true;
    let lines =
        export_template_lines(&graph, "Classic fill", TemplateFormat::Stock, false).unwrap();
    assert_eq!(
        lines,
        vec![
            TemplateLine {
                layer: 0,
                effect: "template pre-line classic_fill_emit".to_owned(),
                text: r#"!retime("line", (-300), 300)!{\fad(300,300)}"#.to_owned(),
            },
            TemplateLine {
                layer: 0,
                effect: "template line classic_fill_emit".to_owned(),
                text: r"{\kf$kdur}".to_owned(),
            },
        ]
    );
}

// parity: NodeEffectExport.TheMathSetExportsAsLuaAndFoldsConstants
#[test]
fn the_math_set_exports_as_lua_and_folds_constants() {
    let mapped = export_template_lines(
        &graph_of(&calculate_graph(
            r#"{"op": "map_range", "b": 0, "c": 10, "d": 100, "e": 200}"#,
            r#", {"from": "info.i", "to": "calc.a"}"#,
        )),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    let text = &mapped.last().unwrap().text;
    assert!(
        text.contains(
            "(function(v, fl, fh, tl, th) return tl + (v - fl) * (th - tl) / (fh - fl) end)("
        ),
        "{text}"
    );
    let folded = export_template_lines(
        &graph_of(&calculate_graph(
            r#"{"op": "wave_triangle", "a": 0.75, "c": 10}"#,
            "",
        )),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    assert!(folded.last().unwrap().text.contains("\\fs5"));
}

// parity: NodeEffectExport.RandomAndParticlesEmitOneSingleLineCodeOnce
#[test]
fn random_and_particles_emit_one_single_line_code_once() {
    let g = r#"{"format": 1, "seed": 11, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "r", "type": "math.random", "fields": {"min": 1, "max": 9, "step": 1}},
        {"id": "t1", "type": "tags.tag", "fields": {"tag": "blur"}},
        {"id": "e1", "type": "output.emit", "fields": {"order": 0}},
        {"id": "p", "type": "units.particles", "fields": {"count": 4, "area": "ellipse", "width": 50, "height": 30}},
        {"id": "t2", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "e2", "type": "output.emit", "fields": {"order": 1}}],
      "wires": [
        {"from": "syl.units", "to": "e1.units"}, {"from": "r.value", "to": "t1.value"}, {"from": "t1.tags", "to": "e1.tags"},
        {"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "e2.units"},
        {"from": "p.position", "to": "t2.point"}, {"from": "t2.tags", "to": "e2.tags"}]}"#;
    let exported = export_template_lines(&graph_of(g), "g", TemplateFormat::Stock, false).unwrap();
    assert_eq!(exported.len(), 3);
    assert_eq!(exported[0].effect, "code once");
    assert!(!exported[0].text.is_empty());
    assert!(!exported[0].text.contains('\n'));
    assert!(!exported[0].text.contains('\r'));
    assert!(exported[1].text.contains("hk_rand("));
    assert_eq!(exported[2].effect, "template syl noblank loop 4");
    assert!(exported[2].text.contains("hk_particle("));
}

// parity: NodeEffectExport.ParticlesRefusesUnsupportedShapes
#[test]
fn particles_refuses_unsupported_shapes() {
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 0}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "emit.units"}]}"#
        ),
        vec!["p"]
    );
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 2.5}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "emit.units"}]}"#
        ),
        vec!["p"]
    );
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 3}},
        {"id": "hl", "type": "units.highlights"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "p.units", "to": "hl.units"},
                {"from": "hl.units", "to": "emit.units"}]}"#
        ),
        vec!["p"]
    );
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p1", "type": "units.particles", "fields": {"count": 2}},
        {"id": "p2", "type": "units.particles", "fields": {"count": 3}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p1.units"}, {"from": "p1.units", "to": "p2.units"},
                {"from": "p2.units", "to": "emit.units"}]}"#
        ),
        vec!["p1"]
    );
    assert_eq!(
        blockers_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "p", "type": "units.particles", "fields": {"count": 2}},
        {"id": "t", "type": "tags.tag", "fields": {"tag": "blur"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "p.units"}, {"from": "syl.units", "to": "emit.units"},
                {"from": "p.random", "to": "t.value"}, {"from": "t.tags", "to": "emit.tags"}]}"#
        ),
        vec!["t"]
    );
}

// parity: NodeEffectExport.TenPresetExportsStayByteIdentical
#[test]
fn ten_preset_exports_stay_byte_identical() {
    let mut dump = String::new();
    let mut count = 0;
    for p in node_graph_presets() {
        if p.template_file.is_empty() {
            continue;
        }
        count += 1;
        for format in [TemplateFormat::Stock, TemplateFormat::KaraOK] {
            let exported = export_template_lines(&graph_of(p.graph), "preset", format, false)
                .unwrap_or_else(|e| panic!("{}: {:?}", p.template_file, e));
            let tag = if format == TemplateFormat::KaraOK {
                "K"
            } else {
                "S"
            };
            for l in exported {
                assert_ne!(l.effect, "code once", "{}", p.template_file);
                dump.push_str(&format!(
                    "{}|{tag}|{}|{}|{}\n",
                    p.template_file, l.layer, l.effect, l.text
                ));
            }
        }
    }
    assert_eq!(count, 10);
    let expected = concat!(
        "01-classic-fill.ass|S|0|template pre-line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\k30}\n",
        "01-classic-fill.ass|S|0|template line preset_emit|{\\kf$kdur}\n",
        "01-classic-fill.ass|K|0|template line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\k30}\n",
        "01-classic-fill.ass|K|0|template lsyl preset_emit|{\\kf$kdur}\n",
        "02-staggered-fade.ass|S|0|template syl noblank|!retime(\"line\", (-600), 400)!{\\an5\\pos($center,$middle)\\alpha&HFF&\\t(!(($i) * 40)!,!((($i) * 40) + 300)!,\\alpha&H00&)\\t(!(($start) + 600)!,!(($end) + 600)!,\\1c&H3CC8FF&)\\t(!(($ldur) + 600)!,!(($ldur) + 1000)!,\\alpha&HFF&)}\n",
        "02-staggered-fade.ass|K|0|template syl noblank|!retime(\"line\", (-600), 400)!{\\an5\\pos($center,$middle)\\alpha&HFF&\\t(!(($i) * 40)!,!((($i) * 40) + 300)!,\\alpha&H00&)\\t(!(($start) + 600)!,!(($end) + 600)!,\\1c&H3CC8FF&)\\t(!(($ldur) + 600)!,!(($ldur) + 1000)!,\\alpha&HFF&)}\n",
        "03-colour-sweep.ass|S|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)}\n",
        "03-colour-sweep.ass|S|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\1c&H40A0FF&\\3c&H10306A&\\clip($left,!(($top) - 20)!,$left,!(($bottom) + 20)!)\\t(!(($start) + 300)!,!(($end) + 300)!,\\clip($left,!(($top) - 20)!,$right,!(($bottom) + 20)!))}\n",
        "03-colour-sweep.ass|K|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)}\n",
        "03-colour-sweep.ass|K|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\1c&H40A0FF&\\3c&H10306A&\\clip($left,!(($top) - 20)!,$left,!(($bottom) + 20)!)\\t(!(($start) + 300)!,!(($end) + 300)!,\\clip($left,!(($top) - 20)!,$right,!(($bottom) + 20)!))}\n",
        "04-scale-pop.ass|S|0|template syl noblank|!retime(\"line\", (-200), 200)!{\\an5\\pos($center,$middle)\\fad(200,200)\\t(!(($start) + 200)!,!((($start) + 200) + math.floor((($dur) * 0.35)))!,\\fscx!math.floor(((orgline.styleref.scale_x * 13) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 13) / 10))!\\1c&H80F0FF&)\\t(!((($start) + 200) + math.floor((($dur) * 0.35)))!,!(($end) + 200)!,\\fscx!orgline.styleref.scale_x!\\fscy!orgline.styleref.scale_y!)}\n",
        "04-scale-pop.ass|K|0|template syl noblank|!retime(\"line\", (-200), 200)!{\\an5\\pos($center,$middle)\\fad(200,200)\\t(!(($start) + 200)!,!((($start) + 200) + math.floor((($dur) * 0.35)))!,\\fscx!math.floor(((orgline.styleref.scale_x * 13) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 13) / 10))!\\1c&H80F0FF&)\\t(!((($start) + 200) + math.floor((($dur) * 0.35)))!,!(($end) + 200)!,\\fscx!orgline.styleref.scale_x!\\fscy!orgline.styleref.scale_y!)}\n",
        "05-bounce.ass|S|0|template syl noblank|!retime(\"start2syl\", (-300), 0)!{\\an5\\pos($center,$middle)\\fad(300,0)}\n",
        "05-bounce.ass|S|0|template syl noblank|!retime(\"sylpct\", 0, 50)!{\\an5\\move($center,$middle,$center,!(($middle) - 16)!)\\1c&H70E8FF&}\n",
        "05-bounce.ass|S|0|template syl noblank|!retime(\"sylpct\", 50, 100)!{\\an5\\move($center,!(($middle) - 16)!,$center,$middle)\\1c&H70E8FF&}\n",
        "05-bounce.ass|S|0|template syl noblank|!retime(\"syl2end\", 0, 300)!{\\an5\\pos($center,$middle)\\1c&H70E8FF&\\fad(0,300)}\n",
        "05-bounce.ass|K|0|template syl noblank|!retime(\"start2syl\", (-300), 0)!{\\an5\\pos($center,$middle)\\fad(300,0)}\n",
        "05-bounce.ass|K|0|template syl noblank|!retime(\"sylpct\", 0, 50)!{\\an5\\move($center,$middle,$center,!(($middle) - 16)!)\\1c&H70E8FF&}\n",
        "05-bounce.ass|K|0|template syl noblank|!retime(\"sylpct\", 50, 100)!{\\an5\\move($center,!(($middle) - 16)!,$center,$middle)\\1c&H70E8FF&}\n",
        "05-bounce.ass|K|0|template syl noblank|!retime(\"syl2end\", 0, 300)!{\\an5\\pos($center,$middle)\\1c&H70E8FF&\\fad(0,300)}\n",
        "06-glow.ass|S|0|template syl noblank|!retime(\"syl\", 0, 400)!{\\an5\\pos($center,$middle)\\1a&HFF&\\bord5\\blur8\\3c&HFFB050&\\shad0\\fad(80,400)}\n",
        "06-glow.ass|S|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n",
        "06-glow.ass|K|0|template syl noblank|!retime(\"syl\", 0, 400)!{\\an5\\pos($center,$middle)\\1a&HFF&\\bord5\\blur8\\3c&HFFB050&\\shad0\\fad(80,400)}\n",
        "06-glow.ass|K|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n",
        "07-sparkles.ass|S|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HC0F8FF&)}\n",
        "07-sparkles.ass|S|1|template syl noblank notext loop 8|!retime(\"syl\", 0, 600)!{\\an5\\move($center,$middle,!(($center) + math.floor(((({42, 30, 0, (-30), (-42), (-30), 0, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!,!(($middle) + math.floor(((({0, (-30), (-42), (-30), 0, 30, 42, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!)\\bord0\\shad0\\blur0.6\\1c&HC0F8FF&\\fad(0,450)\\p1}m 0 -5 l 5 0 0 5 -5 0\n",
        "07-sparkles.ass|K|0|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HC0F8FF&)}\n",
        "07-sparkles.ass|K|1|template syl noblank notext loop 8|!retime(\"syl\", 0, 600)!{\\an5\\move($center,$middle,!(($center) + math.floor(((({42, 30, 0, (-30), (-42), (-30), 0, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!,!(($middle) + math.floor(((({0, (-30), (-42), (-30), 0, 30, 42, 30})[(math.floor(j) - 1) % 8 + 1] * ((((($i) * 3) + (j * 2)) % 5) + 6)) / 10)))!)\\bord0\\shad0\\blur0.6\\1c&HC0F8FF&\\fad(0,450)\\p1}m 0 -5 l 5 0 0 5 -5 0\n",
        "08-echo.ass|S|0|template syl noblank|!retime(\"syl\", 0, 500)!{\\an5\\pos($center,$middle)\\1c&HFFFFFF&\\3c&HFFB050&\\t(0,!(($dur) + 500)!,\\fscx!math.floor(((orgline.styleref.scale_x * 18) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 18) / 10))!\\alpha&HFF&)}\n",
        "08-echo.ass|S|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n",
        "08-echo.ass|K|0|template syl noblank|!retime(\"syl\", 0, 500)!{\\an5\\pos($center,$middle)\\1c&HFFFFFF&\\3c&HFFB050&\\t(0,!(($dur) + 500)!,\\fscx!math.floor(((orgline.styleref.scale_x * 18) / 10))!\\fscy!math.floor(((orgline.styleref.scale_y * 18) / 10))!\\alpha&HFF&)}\n",
        "08-echo.ass|K|1|template syl noblank|!retime(\"line\", (-300), 300)!{\\an5\\pos($center,$middle)\\fad(300,300)\\t(!(($start) + 300)!,!(($end) + 300)!,\\1c&HFFE6B4&)}\n",
        "09-falling-letters.ass|S|0|template syl noblank char|!retime(\"line\", (-800), 300)!{\\an5\\move($center,!(($middle) - 40)!,$center,$middle,!(($left) - ($lleft))!,!((($left) - ($lleft)) + 250)!)\\alpha&HFF&\\t(!(($left) - ($lleft))!,!((($left) - ($lleft)) + 250)!,\\alpha&H00&)\\t(!(($start) + 800)!,!(($end) + 800)!,\\1c&H90E0A0&)\\fad(0,300)}\n",
        "09-falling-letters.ass|K|0|template char noblank|!retime(\"line\", (-800), 300)!{\\an5\\move($center,!(($middle) - 40)!,$center,$middle,!(function(v) if v ~= v or math.abs(v) == math.huge then return \"0\" end local r = v >= 0 and math.floor(v + 0.5) or -math.floor(-v + 0.5); return r == 0 and \"0\" or string.format(\"%.0f\", r) end)((($left) - ($lleft)))!,!(function(v) if v ~= v or math.abs(v) == math.huge then return \"0\" end local r = v >= 0 and math.floor(v + 0.5) or -math.floor(-v + 0.5); return r == 0 and \"0\" or string.format(\"%.0f\", r) end)(((($left) - ($lleft)) + 250))!)\\alpha&HFF&\\t(!(function(v) if v ~= v or math.abs(v) == math.huge then return \"0\" end local r = v >= 0 and math.floor(v + 0.5) or -math.floor(-v + 0.5); return r == 0 and \"0\" or string.format(\"%.0f\", r) end)((($left) - ($lleft)))!,!(function(v) if v ~= v or math.abs(v) == math.huge then return \"0\" end local r = v >= 0 and math.floor(v + 0.5) or -math.floor(-v + 0.5); return r == 0 and \"0\" or string.format(\"%.0f\", r) end)(((($left) - ($lleft)) + 250))!,\\alpha&H00&)\\t(!(($start) + 800)!,!(($end) + 800)!,\\1c&H90E0A0&)\\fad(0,300)}\n",
        "10-palette.ass|S|0|template pre-line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\1c!({\"&H3CB4FF&\", \"&HFF8C50&\", \"&H78DC64&\", \"&HC878FF&\"})[(math.floor((($li) + 1)) - 1) % 4 + 1]!\\k30}\n",
        "10-palette.ass|S|0|template line preset_emit|{\\kf$kdur}\n",
        "10-palette.ass|K|0|template line preset_emit|!retime(\"line\", (-300), 300)!{\\fad(300,300)\\1c!({\"&H3CB4FF&\", \"&HFF8C50&\", \"&H78DC64&\", \"&HC878FF&\"})[(math.floor((($li) + 1)) - 1) % 4 + 1]!\\k30}\n",
        "10-palette.ass|K|0|template lsyl preset_emit|{\\kf$kdur}\n",
    );
    assert_eq!(dump, expected);
}

// parity: NodeEffectsSourceTags.KeepTagsAndSourceTagsBlockTemplateExport
#[test]
fn keep_tags_and_source_tags_block_template_export() {
    let expected = "Keeping the source Line's tags has no template form: the templater doesn't read them back.";
    let keep_err = export_template_lines(
        &graph_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"keep_tags": true}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}]}"#,
        ),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .expect_err("keep_tags must block export");
    assert_eq!(keep_err[0].node, "syl");
    assert_eq!(keep_err[0].message, expected);

    let src_err = export_template_lines(
        &graph_of(
            r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "pos", "type": "tags.tag", "fields": {"tag": "pos"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"},
        {"from": "src.position", "to": "pos.point"},
        {"from": "pos.tags", "to": "emit.tags"}]}"#,
        ),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .expect_err("source_tags must block export");
    assert_eq!(src_err[0].node, "src");
    assert_eq!(src_err[0].message, expected);
}

// parity: NodeEffectExport.BuildExportsAndReportsHasBuild
#[test]
fn build_exports_and_reports_has_build() {
    let build_graph = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    for format in [TemplateFormat::Stock, TemplateFormat::KaraOK] {
        let lines = export_template_lines(&build_graph, "g", format, false).unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].effect, "code once");
        assert!(!lines[0].text.contains('\n'));
        assert!(!lines[0].text.contains('\r'));
        assert_eq!(
            lines[1].effect,
            if format == TemplateFormat::KaraOK {
                "code line"
            } else {
                "code syl"
            }
        );
        assert!(
            lines[2]
                .effect
                .starts_with(if format == TemplateFormat::KaraOK {
                    "template line notext fxgroup "
                } else {
                    "template syl notext fxgroup "
                })
        );
    }

    let mut build_session = DocumentSession::new(
        fixture_with(&comment_line("graph g", &graph_text(&build_graph))),
        false,
    );
    let build_id = graph_line_of(build_session.document(), "g");
    let build_res =
        export_template_lines_session(&mut build_session, build_id, TemplateFormat::Stock, false)
            .unwrap();
    assert_eq!(build_res.lines, 3);
    assert!(build_res.has_build);

    let mut plain_session = DocumentSession::new(preset_document("bounce", "05-bounce.ass"), false);
    let plain_id = graph_line_of(plain_session.document(), "bounce");
    let plain_res =
        export_template_lines_session(&mut plain_session, plain_id, TemplateFormat::Stock, false)
            .unwrap();
    assert_eq!(plain_res.lines, 4);
    assert!(!plain_res.has_build);
}

// parity: NodeEffectExport.MovePiecesLuaPathRespectsTrustAndOutsideBuildRefuses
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

// parity: NodeEffectExport.BuildRefusesSourceTagsAndKeepTags
#[test]
fn build_refuses_source_tags_and_keep_tags() {
    let expected = "Keeping the source Line's tags has no template form: the templater doesn't read them back.";
    let keep_build = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each", "fields": {"keep_tags": true}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    let keep_err =
        export_template_lines(&keep_build, "g", TemplateFormat::Stock, false).unwrap_err();
    assert_eq!(keep_err[0].node, "syl");
    assert_eq!(keep_err[0].message, expected);

    let src_build = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "src", "type": "units.source_tags"},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "1c"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "src.primary", "to": "c.colour"},
        {"from": "c.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    let src_err = export_template_lines(&src_build, "g", TemplateFormat::Stock, false).unwrap_err();
    assert_eq!(src_err[0].node, "src");
    assert_eq!(src_err[0].message, expected);
}

// parity: NodeEffectsAudioPeaks.AnchorReadsStartMiddleEndAndSmoothingAveragesTheWindow
#[test]
fn anchor_reads_start_middle_end_and_smoothing_averages_the_window() {
    let early = FakeAudio::loud(1000, 1100);
    let first_blur = |audio: &FakeAudio, fields: &str| {
        let lines = run_on(
            &peak_graph(fields),
            NodeEffectOptions {
                audio: Some(AudioPeaksInput {
                    port: audio,
                    identity: "a".to_owned(),
                }),
                ..Default::default()
            },
        );
        between(&lines[0], "\\blur", '\\')
    };
    assert_eq!(first_blur(&early, r#"{"anchor": "span"}"#), "0.5");
    assert_eq!(first_blur(&early, r#"{"anchor": "start"}"#), "0.5");
    assert_eq!(first_blur(&early, r#"{"anchor": "middle"}"#), "0");
    assert_eq!(first_blur(&early, r#"{"anchor": "end"}"#), "0");

    let spike = FakeAudio::loud(1190, 1210);
    let sharp_mid: f64 = first_blur(&spike, r#"{"anchor": "middle", "smoothing": 0}"#)
        .parse()
        .unwrap();
    let smooth_mid: f64 = first_blur(&spike, r#"{"anchor": "middle", "smoothing": 100}"#)
        .parse()
        .unwrap();
    assert!((sharp_mid - 0.5).abs() < 1e-9);
    assert!(smooth_mid > 0.0 && smooth_mid < 0.25);

    let sharp_span: f64 = first_blur(
        &spike,
        r#"{"start": 1190, "end": 1210, "anchor": "span", "smoothing": 0}"#,
    )
    .parse()
    .unwrap();
    let smooth_span: f64 = first_blur(
        &spike,
        r#"{"start": 1190, "end": 1210, "anchor": "span", "smoothing": 200}"#,
    )
    .parse()
    .unwrap();
    assert!((sharp_span - 0.5).abs() < 1e-9);
    assert!(smooth_span > 0.0 && smooth_span < 0.25);
    assert!(
        export_template_lines(
            &graph_of(&peak_graph(r#"{"anchor": "middle", "smoothing": 80}"#)),
            "g",
            TemplateFormat::Stock,
            false,
        )
        .is_err()
    );
}

// parity: NodeEffects.EveryNewTagEvaluatesAndExports
#[test]
fn every_new_tag_evaluates_and_exports() {
    let json = r##"{"format": 1, "nodes": [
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
    let g = graph_of(json);
    assert!(validate_graph(&g).is_empty());
    let doc = fixture_with(&comment_line("graph tags", &graph_text(&g)));
    let run = run_graph(&doc, "tags", NodeEffectOptions::default());
    let want = r"{\kt25\fe128\pbo-12\a6\fr45\c&H332211&\fade(255,0,200,0,100,400,500)\clip(m 0 0 l 10 0 10 10)}";
    assert!(String::from_utf8_lossy(&run.lines[0].text).starts_with(want));
    let exported = export_template_lines(&g, "tags", TemplateFormat::Stock, false).unwrap();
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].text, want);
}

// parity: NodeEffects.SeveralTagsEvaluatesConstantsWiredInputsAndExports
#[test]
fn several_tags_evaluates_constants_wired_inputs_and_exports() {
    let json = r##"{"format": 1, "nodes": [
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
    let g = graph_of(json);
    assert!(validate_graph(&g).is_empty());
    let many_node = g.nodes.iter().find(|n| n.id == "many").unwrap();
    let ports = node_ports(many_node).unwrap();
    assert_eq!(ports.inputs.len(), 4);
    assert_eq!(ports.inputs[1].name, "pos");
    assert_eq!(ports.inputs[1].port_type, PortType::Point);
    assert_eq!(ports.inputs[2].name, "frz");
    assert_eq!(ports.inputs[2].port_type, PortType::Number);
    assert_eq!(ports.inputs[3].name, "c");
    assert_eq!(ports.inputs[3].port_type, PortType::Colour);

    let doc = fixture_with(&comment_line("graph many", &graph_text(&g)));
    let run = run_graph(&doc, "many", NodeEffectOptions::default());
    let text = String::from_utf8_lossy(&run.lines[0].text);
    assert!(text.contains("\\an5\\pos("));
    assert!(text.contains(
        "\\frz30\\c&HFFA040&\\blur2\\fnArial\\rDefault\\clip(1,2,3,4)\\fade(255,0,255,0,200,800,1000)}"
    ));

    let exported = export_template_lines(&g, "many", TemplateFormat::Stock, false).unwrap();
    assert_eq!(exported.len(), 1);
    assert_eq!(
        exported[0].text,
        r"{\an5\pos($x,$y)\frz30\c&HFFA040&\blur2\fnArial\rDefault\clip(1,2,3,4)\fade(255,0,255,0,200,800,1000)}"
    );
}

// parity: NodeEffects.RandomGraphScopeMatchesAcrossLinesAndChangesWithSeed
#[test]
fn random_graph_scope_matches_across_lines_and_changes_with_seed() {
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
        seed(RandomScope::Graph, &a, 7, 2, "r"),
        seed(RandomScope::Graph, &a, 7, 3, "r")
    );
    assert_ne!(
        seed(RandomScope::Graph, &a, 7, 2, "r"),
        seed(RandomScope::Graph, &a, 7, 2, "r2")
    );
    assert_ne!(
        seed(RandomScope::Line, &a, 7, 2, "r"),
        seed(RandomScope::Line, &b, 7, 2, "r")
    );
    let a2 = RandomPlace { syl: 1, ..a };
    assert_eq!(
        seed(RandomScope::Line, &a, 7, 2, "r"),
        seed(RandomScope::Line, &a2, 7, 2, "r")
    );
    assert_ne!(
        seed(RandomScope::Unit, &a, 7, 2, "r"),
        seed(RandomScope::Unit, &a2, 7, 2, "r")
    );
    let a_loop2 = RandomPlace {
        loops: &loop_b,
        ..a
    };
    assert_eq!(
        seed(RandomScope::Unit, &a, 7, 2, "r"),
        seed(RandomScope::Unit, &a_loop2, 7, 2, "r")
    );
    assert_ne!(
        seed(RandomScope::Element, &a, 7, 2, "r"),
        seed(RandomScope::Element, &a_loop2, 7, 2, "r")
    );

    let graph_with = |graph_seed: i64, scope: &str| {
        format!(
            r#"{{"format": 1, "seed": {graph_seed}, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "r", "type": "math.random", "fields": {{"min": 10, "max": 90, "scope": "{scope}"}}}},
            {{"id": "fs", "type": "tags.tag", "fields": {{"tag": "fs"}}}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "emit.units"}}, {{"from": "r.value", "to": "fs.value"}},
            {{"from": "fs.tags", "to": "emit.tags"}}]}}"#
        )
    };
    let graph_lines = run_on_default(&graph_with(7, "graph"));
    assert!(graph_lines.len() > 10);
    let sizes: BTreeSet<String> = graph_lines
        .iter()
        .map(|l| between(l, "\\fs", '\\'))
        .collect();
    assert_eq!(sizes.len(), 1);
    let different_seed = run_on_default(&graph_with(8, "graph"));
    assert_ne!(size_of(&different_seed[0]), size_of(&graph_lines[0]));
    let exported = export_template_lines(
        &graph_of(&graph_with(7, "graph")),
        "g",
        TemplateFormat::Stock,
        false,
    )
    .unwrap();
    assert_eq!(exported.len(), 2);
    assert_eq!(exported[0].effect, "code once");
}

// parity: NodeEffectsParticles.ScopeControlsWhetherLinesUnitsAndRepeatsShareParticles
#[test]
fn scope_controls_whether_lines_units_and_repeats_share_particles() {
    let graph_with = |scope: &str| {
        format!(
            r#"{{"format": 1, "seed": 5, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "rep", "type": "units.repeat", "fields": {{"count": 2}}}},
            {{"id": "spark", "type": "units.particles", "fields": {{"count": 3, "width": 40, "height": 20, "scope": "{scope}"}}}},
            {{"id": "pos", "type": "tags.tag", "fields": {{"tag": "pos"}}}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "rep.units"}}, {{"from": "rep.units", "to": "spark.units"}},
            {{"from": "spark.offset", "to": "pos.point"}}, {{"from": "spark.units", "to": "emit.units"}},
            {{"from": "pos.tags", "to": "emit.tags"}}]}}"#
        )
    };
    let offsets_of = |lines: &[String]| -> BTreeSet<String> {
        lines.iter().map(|l| between(l, "\\pos(", ')')).collect()
    };
    let graph_run = run_on_default(&graph_with("graph"));
    let line_run = run_on_default(&graph_with("line"));
    let unit_run = run_on_default(&graph_with("unit"));
    let elem_run = run_on_default(&graph_with("element"));
    assert_eq!(graph_run.len(), 17 * 2 * 3);
    assert_eq!(offsets_of(&graph_run).len(), 3);
    assert_eq!(offsets_of(&line_run).len(), 3 * 3);
    assert_eq!(offsets_of(&unit_run).len(), 17 * 3);
    assert_eq!(offsets_of(&elem_run).len(), 17 * 2 * 3);
    assert!(
        export_template_lines(
            &graph_of(&graph_with("element")),
            "g",
            TemplateFormat::Stock,
            false
        )
        .is_err()
    );
}

// parity: NodeEffects.RectangleClipDrawingsWriteAsRectanglesInEngineAndExport
#[test]
fn rectangle_clip_drawings_write_as_rectangles_in_engine_and_export() {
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
        (
            "clip",
            "m 0 0 b 5 0 10 5 10 10 l 0 10",
            1,
            "\\clip(m 0 0 b 5 0 10 5 10 10 l 0 10)",
        ),
        (
            "clip",
            "m 0 0 l 10 0 10 10 0 10 m 20 0 l 30 0 30 10 20 10",
            1,
            "\\clip(m 0 0 l 10 0 10 10 0 10 m 20 0 l 30 0 30 10 20 10)",
        ),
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
        let exported =
            export_template_lines(&graph_of(&g), "g", TemplateFormat::Stock, false).unwrap();
        assert!(exported.last().unwrap().text.contains(expected));
    }
}

// parity: NodeEffects.ConstantRectangleClipDrawingsWriteAsRectangles
#[test]
fn constant_rectangle_clip_drawings_write_as_rectangles() {
    let tag_graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "c", "type": "tags.tag", "fields": {"tag": "clip", "drawing": "m 4 8 l 40 8 40 28 4 28"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "c.tags", "to": "emit.tags"}]}"#;
    assert!(run_on_default(tag_graph)[0].contains("\\clip(4,8,40,28)"));
    let tag_exp =
        export_template_lines(&graph_of(tag_graph), "g", TemplateFormat::Stock, false).unwrap();
    assert!(tag_exp.last().unwrap().text.contains("\\clip(4,8,40,28)"));

    let many_graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "m", "type": "tags.tags", "fields": {"tags": [
            {"tag": "iclip", "value": "m 2 6 l 32 6 32 26 2 26", "input": false}]}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]}"#;
    assert!(run_on_default(many_graph)[0].contains("\\iclip(2,6,32,26)"));
    let many_exp =
        export_template_lines(&graph_of(many_graph), "g", TemplateFormat::Stock, false).unwrap();
    assert!(many_exp.last().unwrap().text.contains("\\iclip(2,6,32,26)"));
}

// parity: NodeEffects.BuildValidationAndTemplateExportRefusal
#[test]
fn build_validation_and_template_export_refusal() {
    let has_msg = |problems: &[hikari_node_effects::GraphProblem], sub: &str| {
        problems.iter().any(|p| p.message.contains(sub))
    };

    let unwired = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [{"from": "build.units", "to": "emit.units"}]}"#,
    );
    assert!(has_msg(&validate_graph(&unwired), "needs units wired in"));

    let outside_piece_time = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"},
        {"from": "build.piece_start", "to": "emit.start"}]}"#,
    );
    assert!(has_msg(
        &validate_graph(&outside_piece_time),
        "outside its units"
    ));

    let collapsed_loop = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "rep.units"},
        {"from": "rep.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"},
        {"from": "rep.j", "to": "emit.layer"}]}"#,
    );
    assert!(has_msg(
        &validate_graph(&collapsed_loop),
        "outside its units"
    ));

    let unit_loop = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "frames", "type": "units.frames", "fields": {"step": 40}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "frames.units"},
        {"from": "frames.units", "to": "build.units"},
        {"from": "build.piece_start", "to": "frames.start"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    assert!(has_msg(&validate_graph(&unit_loop), "loop"));

    let build_output_loop = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "rep", "type": "units.repeat", "fields": {"count": 2}},
        {"id": "t", "type": "tags.tag", "fields": {"tag": "b"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "rep.units"},
        {"from": "rep.j", "to": "t.value"},
        {"from": "t.tags", "to": "build.tags"},
        {"from": "rep.units", "to": "emit.units"}]}"#,
    );
    assert!(has_msg(&validate_graph(&build_output_loop), "loop"));

    let valid = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "build.units"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    assert!(validate_graph(&valid).is_empty());
    assert!(export_template_lines(&valid, "g", TemplateFormat::Stock, false).is_ok());
}

// parity: NodeEffects.MovePiecesConflictsOutsideBuildValidationAndExport
#[test]
fn move_pieces_conflicts_outside_build_validation_and_export() {
    let has_problem = |problems: &[NodeEffectProblem], sub: &str| {
        problems.iter().any(|p| p.message.contains(sub))
    };
    let doc = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(
            r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "bord", "type": "tags.tag", "fields": {"tag": "bord", "value": 2}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "build.units"},
        {"from": "bord.tags", "to": "mv.before"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#,
        )),
    ));
    let conflict_run = run_document_graph(
        &doc,
        graph_line_of(&doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(has_problem(
        &conflict_run.problems,
        "moves pieces through their shadow, so a piece can't have its own border or shadow"
    ));

    let outside_doc = fixture_with(&comment_line(
        "graph g",
        &graph_text(&graph_of(
            r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"},
        {"from": "mv.tags", "to": "emit.tags"}]}"#,
        )),
    ));
    let outside_run = run_document_graph(
        &outside_doc,
        graph_line_of(&outside_doc, "g"),
        NodeEffectOptions {
            measure: Some(&DEFAULT_MEASURE),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(has_problem(
        &outside_run.problems,
        "moves pieces only inside a Build"
    ));

    let bad_path = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20"}},
        {"id": "build", "type": "output.build"},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "build.units"},
        {"from": "mv.tags", "to": "build.tags"},
        {"from": "build.units", "to": "emit.units"}]}"#,
    );
    assert!(!validate_graph(&bad_path).is_empty());

    let good_path = graph_of(
        r#"{"format": 1, "nodes": [
        {"id": "line", "type": "units.for_each", "fields": {"unit": "line"}},
        {"id": "mv", "type": "tags.move", "fields": {"mode": "pieces", "path": "10, 20, 30, 40"}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "line.units", "to": "emit.units"},
        {"from": "mv.tags", "to": "emit.tags"}]}"#,
    );
    assert!(validate_graph(&good_path).is_empty());
    assert!(export_template_lines(&good_path, "g", TemplateFormat::Stock, false).is_err());
}

// parity: NodeEffectsArray.RelativeRotatesAndScalesOffsetsAndAddsRotationToAngle
#[test]
fn relative_rotates_and_scales_offsets_and_adds_rotation_to_angle() {
    let array_graph = |extra: &str| {
        format!(
            r#"{{"format": 1, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "arr", "type": "units.array", "fields": {{"shape": "grid", "columns": 3, "rows": 1, "spacing": [40, 0]{extra}}}}},
            {{"id": "pos", "type": "tags.tag", "fields": {{"tag": "pos"}}}},
            {{"id": "rot", "type": "tags.tag", "fields": {{"tag": "frz"}}}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "arr.units"}}, {{"from": "arr.offset", "to": "pos.point"}},
            {{"from": "pos.tags", "to": "rot.before"}}, {{"from": "arr.angle", "to": "rot.value"}},
            {{"from": "arr.units", "to": "emit.units"}}, {{"from": "rot.tags", "to": "emit.tags"}}]}}"#
        )
    };
    let plain = run_on_default(&array_graph(""));
    assert!(plain[0].contains("\\pos(-40,0)\\frz0"));
    assert!(plain[1].contains("\\pos(0,0)\\frz0"));
    assert!(plain[2].contains("\\pos(40,0)\\frz0"));

    let rel = run_on_default(&array_graph(
        r#", "relative": true, "rotation": 90, "scale": 50"#,
    ));
    assert!(rel[0].contains("\\pos(0,20)\\frz90"));
    assert!(rel[1].contains("\\pos(0,0)\\frz90"));
    assert!(rel[2].contains("\\pos(0,-20)\\frz90"));
    assert!(!rel[0].contains("\\org"));
    assert!(
        export_template_lines(
            &graph_of(&array_graph(r#", "relative": true"#)),
            "g",
            TemplateFormat::Stock,
            false
        )
        .is_err()
    );
}

// parity: NodeEffects.RelativeMoveRotatesAndScalesOffsetsInEngineAndExport
#[test]
fn relative_move_rotates_and_scales_offsets_in_engine_and_export() {
    let constant_graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "m", "type": "tags.move", "fields": {"from": [0, 0], "to": [10, 0], "relative": true, "rotation": 90, "scale": 200}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]}"#;
    let lines = run_on_default(constant_graph);
    let p0 = numbers_after(&lines[0], "\\move");
    let p1 = numbers_after(&lines[1], "\\move");
    assert_eq!(p0[2], p0[0]);
    assert_eq!(p0[3], p0[1] - 20.0);
    assert_ne!(p0[0], p1[0]);
    assert_eq!(p1[2], p1[0]);
    assert_eq!(p1[3], p1[1] - 20.0);

    let exported =
        export_template_lines(&graph_of(constant_graph), "g", TemplateFormat::Stock, false)
            .unwrap();
    assert!(
        exported
            .last()
            .unwrap()
            .text
            .contains("\\move($x,$y,$x,!$y - 20!)")
    );

    let dynamic_graph = r#"{"format": 1, "nodes": [
        {"id": "syl", "type": "units.for_each"},
        {"id": "info", "type": "units.info"},
        {"id": "deg", "type": "math.calculate", "fields": {"op": "multiply", "b": 90}},
        {"id": "m", "type": "tags.move", "fields": {"from": [0, 0], "to": [10, 0], "relative": true, "scale": 100}},
        {"id": "emit", "type": "output.emit"}],
      "wires": [
        {"from": "info.i", "to": "deg.a"}, {"from": "deg.result", "to": "m.rotation"},
        {"from": "syl.units", "to": "emit.units"}, {"from": "m.tags", "to": "emit.tags"}]}"#;
    let dyn_lines = run_on_default(dynamic_graph);
    let d0 = numbers_after(&dyn_lines[0], "\\move");
    let d1 = numbers_after(&dyn_lines[1], "\\move");
    assert_eq!(d0[2], d0[0]);
    assert_eq!(d0[3], d0[1] - 10.0);
    assert_eq!(d1[2], d1[0] - 10.0);
    assert_eq!(d1[3], d1[1]);

    let dyn_export =
        export_template_lines(&graph_of(dynamic_graph), "g", TemplateFormat::Stock, false).unwrap();
    let dyn_text = &dyn_export.last().unwrap().text;
    assert!(
        dyn_text.contains("$x")
            && dyn_text.contains("$y")
            && dyn_text.contains("math.cos")
            && dyn_text.contains("math.sin"),
        "{dyn_text}"
    );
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
