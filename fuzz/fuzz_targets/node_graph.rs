#![no_main]

use hikari_node_effects::{
    TemplateFormat, export_template_lines, flatten_graph, graph_text, parse_graph,
    parse_move_path, validate_graph,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Ok(text) = std::str::from_utf8(input) else {
        return;
    };
    let _ = parse_move_path(text);
    let Ok(graph) = parse_graph(text) else {
        return;
    };
    let _ = graph_text(&graph);
    let _ = validate_graph(&graph);
    let _ = flatten_graph(&graph);
    let _ = export_template_lines(&graph, "fuzz", TemplateFormat::Stock, false);
    let _ = export_template_lines(&graph, "fuzz", TemplateFormat::KaraOK, false);
});
