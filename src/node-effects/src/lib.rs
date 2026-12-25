#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod build;
pub mod catalogue;
pub mod editing;
pub mod eval;
pub mod export;
pub mod graph;
mod graph_blocks;
pub mod image_source;
pub mod karaoke_layout;
pub mod library;
pub mod math_ops;
pub mod presets;
pub mod random;
pub mod source_tags;
pub mod tags;
mod textures;
pub mod validation;

pub use catalogue::{
    ChoiceOption, FieldCondition, FieldKind, FieldSpec, NodeSpec, PluginNode, PluginNodesHeld,
    PortSpec, PortType, field_spec, node_catalogue, node_fields_schema, node_spec, plugin_node,
    plugin_node_problem, plugin_node_type, plugin_nodes, plugin_of_node_type, port_type_name,
    port_type_named, port_types_connect, set_plugin_nodes, sync_plugin_nodes_from_provider,
};
pub use editing::{
    PastedNodes, RefusedWire, WireRefusal, add_graph, card_fields, copied_nodes, delete_graph,
    edit_graph, folds_unwired_outputs, free_graph_name, free_node_id, graph_at, grouped_nodes,
    input_label, laid_out_graph, nodes_in_frame, reads_input, rename_graph, set_graph_style,
    wire_refusal, with_field_on_nodes, with_frame, with_frame_moved, with_frame_renamed,
    with_frame_reshaped, with_graph_at, with_input_shown, with_node_disconnected,
    with_node_on_wire, with_node_renamed, with_nodes_bypassed, with_nodes_collapsed,
    with_nodes_moved, with_pasted, with_reroute, with_reroute_moved, with_snippet, with_wire,
    without_frame, without_node, without_reroute,
};
pub use eval::{
    AudioPeaksInput, GeneratedPlace, GraphChoice, NodeEffectCache, NodeEffectOptions,
    NodeEffectProblem, NodeEffectProgress, NodeEffectRun, NodeEmitSummary, NodeValueTrace,
    ProblemSeverity, TextureLook, apply_node_effect, apply_node_effect_session, chosen_sources,
    chosen_sources_with, graph_candidates, is_typesetting_source, run_document_graph,
    run_node_effect, stored_choice,
};
pub use export::{
    TemplateExportResult, TemplateFormat, TemplateLine, export_template_lines,
    export_template_lines_session,
};
pub use graph::{
    BypassPass, DocumentGraph, GraphEnd, GraphFrame, GraphLineRef, GraphNode, GraphProblem,
    GraphTarget, GraphWire, NODE_GRAPH_FORMAT, NodeGraph, NodePorts, ResolvedLineRefs,
    bypass_passes, bypassed_nodes, document_graphs, flatten_graph, generated_effect,
    graph_from_json, graph_json, graph_line, graph_name_of, graph_text, is_generated_by,
    is_graph_name, is_node_id, line_ref, node_field, node_ports, parse_graph, resolve_line_refs,
    resolve_line_refs_with,
};
pub use graph_blocks::{
    BlockSeeds, FileRun, GraphLines, file_run, graph_block_line, graph_source, is_same_source,
    line_ref_in, lines_with_a_maker, runs_its_own_graphs,
};
pub use image_source::{
    DecodedImage, FsImageSource, ImageLoadError, ImageSourcePort, MAX_IMAGE_DIMENSION,
    MAX_IMAGE_FILE_BYTES, MAX_IMAGE_PIXELS, decode_image_bytes, format_image_file_hss,
    graph_image_paths, hash_image_bytes, parse_image_file_field, populate_graph_image_hashes,
    strip_graph_image_hashes, strip_image_file_hash, validate_relative_image_path,
};
pub use library::{
    InsertOrigin, NODE_GRAPH_FOLDER, NodeGraphLibrary, plugin_graph_problem,
    project_node_graph_folder,
};
pub use presets::{NodeGraphPreset, TypesettingGraph, node_graph_presets, typesetting_graphs};
pub use tags::{
    MAX_TAG_PRECISION, TagPrecision, TagSpec, TagValueKind, format_tag_alpha, format_tag_colour,
    format_tag_int, format_tag_number, format_tag_value, node_tag_default_value, node_tag_names,
    node_tag_port_type, node_tag_spec, node_tag_specs, node_tag_value_problem,
    resolve_tag_decimals, tag_default_decimals,
};
pub use textures::{
    ImageTraceChannel, ImageTraceConfig, ImageTraceError, ImageTraceLayer, ImageTraceMode,
    ImageTraceOutput, trace_decoded_image,
};
pub use validation::{holds_lua, is_lua_node, parse_move_path, validate_graph, wire_makes_loop};
