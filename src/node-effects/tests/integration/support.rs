use std::fs;
use std::path::PathBuf;

use hikari_ass::{SaveOptions, ass_line_text, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_node_effects::{
    GraphNode, NodeEffectRun, NodeGraph, document_graphs, node_graph_presets, parse_graph,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineFields, LineId};

pub struct FakeMeasure;

pub static DEFAULT_MEASURE: FakeMeasure = FakeMeasure;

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

pub fn read_preset_fixture(file: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/backends/karaoke-presets")
        .join(file);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

pub fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

pub fn encode_doc(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap()
}

pub fn format_ass_line(line: &Line) -> String {
    let mut out = Vec::new();
    ass_line_text(line, &line.view(), b"", &mut out);
    String::from_utf8_lossy(&out).into_owned()
}

pub fn lines_of(run: &NodeEffectRun) -> Vec<String> {
    run.lines.iter().map(format_ass_line).collect()
}

pub fn graph_of(json_str: &str) -> NodeGraph {
    parse_graph(json_str).unwrap_or_else(|e| panic!("parse_graph failed: {} {}", e.node, e.message))
}

pub fn comment_line(effect: &str, body: &str) -> String {
    format!("Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,{effect},{body}\n")
}

pub fn fixture_with(lines: &str) -> SubtitleDocument {
    let mut fixture = read_preset_fixture("fixture.ass");
    let pos = fixture.find("Dialogue: ").unwrap();
    fixture.insert_str(pos, lines);
    load_doc(&fixture)
}

pub fn graph_line_of(doc: &SubtitleDocument, name: &str) -> LineId {
    document_graphs(doc)
        .into_iter()
        .find(|g| g.name == name)
        .unwrap_or_else(|| panic!("no graph named {name}"))
        .line
}

pub fn preset_graph(template_file: &str) -> &'static str {
    node_graph_presets()
        .iter()
        .find(|p| p.template_file == template_file)
        .unwrap_or_else(|| panic!("no preset for {template_file}"))
        .graph
}

pub fn peak_graph(fields: &str) -> String {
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

pub fn node_named<'a>(graph: &'a mut NodeGraph, id: &str) -> &'a mut GraphNode {
    graph
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("missing node {id}"))
}
