use std::collections::BTreeMap;

use hikari_node_effects::{
    FieldCondition, FieldKind, FieldSpec, GraphEnd, GraphNode, GraphWire, NodeGraph, NodeSpec,
    PluginNode, PortType, WireRefusal, card_fields, copied_nodes, input_label, laid_out_graph,
    node_graph_presets, parse_graph, plugin_node_type, reads_input, set_plugin_nodes,
    validate_graph, wire_refusal, with_node_on_wire, with_node_renamed, with_nodes_moved,
    with_pasted, with_wire, without_node,
};
use serde_json::json;

fn graph_of(text: &str) -> NodeGraph {
    parse_graph(text).unwrap_or_else(|e| panic!("invalid graph: {} {}", e.node, e.message))
}

fn palette() -> NodeGraph {
    let preset = node_graph_presets()
        .iter()
        .find(|p| p.template_file == "10-palette.ass")
        .expect("palette preset");
    graph_of(preset.graph)
}

// parity: NodeGraphEditing.TheCanvasRefusesWiresTheValidatorWouldRefuse
#[test]
fn the_canvas_refuses_wires_the_validator_would_refuse() {
    let graph = palette();
    let types = wire_refusal(
        &graph,
        &GraphWire::new(
            GraphEnd::new("palette", "value"),
            GraphEnd::new("place", "b"),
        ),
    )
    .expect("type refusal");
    assert_eq!(types.reason, WireRefusal::Types);
    assert_eq!(types.from, PortType::Colour);
    assert_eq!(types.to, PortType::Number);

    assert_eq!(
        wire_refusal(
            &graph,
            &GraphWire::new(
                GraphEnd::new("fill", "tags"),
                GraphEnd::new("fade", "before")
            )
        )
        .unwrap()
        .reason,
        WireRefusal::Loop
    );
    assert_eq!(
        wire_refusal(
            &graph,
            &GraphWire::new(GraphEnd::new("k", "tags"), GraphEnd::new("k", "before"))
        )
        .unwrap()
        .reason,
        WireRefusal::SameNode
    );
    assert_eq!(
        wire_refusal(
            &graph,
            &GraphWire::new(GraphEnd::new("k", "nothing"), GraphEnd::new("emit", "tags"))
        )
        .unwrap()
        .reason,
        WireRefusal::NotAnOutput
    );
    assert_eq!(
        wire_refusal(
            &graph,
            &GraphWire::new(GraphEnd::new("k", "tags"), GraphEnd::new("emit", "nothing"))
        )
        .unwrap()
        .reason,
        WireRefusal::NotAnInput
    );
    assert_eq!(
        wire_refusal(
            &graph,
            &GraphWire::new(GraphEnd::new("gone", "tags"), GraphEnd::new("emit", "tags"))
        )
        .unwrap()
        .reason,
        WireRefusal::UnknownNode
    );
}

// parity: NodeGraphEditing.AWireIntoAWiredInputReplacesItsWire
#[test]
fn a_wire_into_a_wired_input_replaces_its_wire() {
    let graph = palette();
    let wire = GraphWire::new(GraphEnd::new("fade", "tags"), GraphEnd::new("emit", "tags"));
    assert!(wire_refusal(&graph, &wire).is_none());
    let wired = with_wire(graph.clone(), wire);
    assert_eq!(wired.wires.len(), graph.wires.len());
    assert!(
        wired
            .wires
            .iter()
            .any(|w| w.from.node == "fade" && w.to.node == "emit" && w.to.port == "tags")
    );
    assert!(
        !wired
            .wires
            .iter()
            .any(|w| w.from.node == "k" && w.to.node == "emit")
    );
}

// parity: NodeGraphEditing.RemovingOrRenamingANodeTakesItsWiresAlong
#[test]
fn removing_or_renaming_a_node_takes_its_wires_along() {
    let graph = palette();
    let without = without_node(graph.clone(), "k");
    assert_eq!(without.nodes.len(), graph.nodes.len() - 1);
    assert_eq!(without.wires.len(), graph.wires.len() - 2);
    let renamed = with_node_renamed(graph.clone(), "k", "karaoke_tag").unwrap();
    assert!(validate_graph(&renamed).is_empty());
    assert!(with_node_renamed(graph.clone(), "k", "emit").is_none());
    assert!(with_node_renamed(graph, "k", "has space").is_none());
}

// parity: NodeGraphEditing.CalculateShowsOnlyTheInputsItsOperationReads
#[test]
fn calculate_shows_only_the_inputs_its_operation_reads() {
    let mut calc = GraphNode::new("calc", "math.calculate");
    let field_names =
        |n: &GraphNode| -> Vec<String> { card_fields(n).into_iter().map(|f| f.name).collect() };
    assert!(reads_input(&calc, "a") && reads_input(&calc, "b"));
    assert!(!reads_input(&calc, "c") && !reads_input(&calc, "p") && !reads_input(&calc, "ease"));
    assert_eq!(field_names(&calc), vec!["op"]);

    calc.fields["op"] = json!("map_range");
    assert!(reads_input(&calc, "e"));
    assert_eq!(input_label(&calc, "a"), "value");
    assert_eq!(input_label(&calc, "d"), "to low");

    calc.fields["op"] = json!("angle");
    assert!(reads_input(&calc, "p") && reads_input(&calc, "q"));
    assert!(!reads_input(&calc, "a"));

    calc.fields["op"] = json!("ease");
    assert_eq!(input_label(&calc, "a"), "t");
    assert_eq!(field_names(&calc), vec!["op", "ease"]);

    let fade = GraphNode::new("f", "tags.fade");
    assert!(reads_input(&fade, "in"));
    assert_eq!(input_label(&fade, "in"), "in");

    let mut tag = GraphNode::new("t", "tags.tag");
    assert!(reads_input(&tag, "value"));
    assert!(!reads_input(&tag, "point"));
    tag.fields["tag"] = json!("pos");
    assert!(reads_input(&tag, "point"));
    assert!(!reads_input(&tag, "value"));
    assert_eq!(input_label(&tag, "point"), "point");
    tag.fields["tag"] = json!("clip");
    assert!(
        reads_input(&tag, "point") && reads_input(&tag, "point2") && reads_input(&tag, "drawing")
    );
    tag.fields["tag"] = json!("fade");
    assert!(reads_input(&tag, "fade"));
    assert!(!reads_input(&tag, "value"));

    let plugin = PluginNode {
        plugin: "example.cond".to_owned(),
        plugin_name: "Example".to_owned(),
        title: "Conditional".to_owned(),
        code: String::new(),
        spec: NodeSpec {
            id: plugin_node_type("example.cond", "cond"),
            category: "example.cond".to_owned(),
            summary: String::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            fields: vec![
                FieldSpec {
                    name: "relative".to_owned(),
                    kind: FieldKind::Bool,
                    fallback: json!(false),
                    summary: "Relative.".to_owned(),
                    choices: Vec::new(),
                    choices_meta: Vec::new(),
                    minimum: None,
                    maximum: None,
                    unit: String::new(),
                    shown_when: None,
                },
                FieldSpec {
                    name: "rotation".to_owned(),
                    kind: FieldKind::Number,
                    fallback: json!(0),
                    summary: "Angle.".to_owned(),
                    choices: Vec::new(),
                    choices_meta: Vec::new(),
                    minimum: None,
                    maximum: None,
                    unit: String::new(),
                    shown_when: Some(FieldCondition {
                        field: "relative".to_owned(),
                        values: vec![json!(true)],
                    }),
                },
            ],
            since: 1,
            dynamic_ports: false,
        },
    };
    let plugin_id = plugin.spec.id.clone();
    set_plugin_nodes(vec![plugin], BTreeMap::new());
    let mut cond = GraphNode::new("c", plugin_id);
    assert!(!reads_input(&cond, "rotation"));
    assert_eq!(card_fields(&cond).len(), 1);
    cond.fields["relative"] = json!(true);
    assert!(reads_input(&cond, "rotation"));
    assert_eq!(card_fields(&cond).len(), 2);
    set_plugin_nodes(Vec::new(), BTreeMap::new());
}

// parity: NodeGraphEditing.ANodePutOnAWireTakesItsPlace
#[test]
fn a_node_put_on_a_wire_takes_its_place() {
    let mut graph = palette();
    graph.nodes.push(GraphNode::new("calc", "math.calculate"));
    let wire = GraphWire::new(
        GraphEnd::new("place", "result"),
        GraphEnd::new("palette", "index"),
    );
    let put = with_node_on_wire(graph.clone(), "calc", &wire).unwrap();
    assert_eq!(put.wires.len(), graph.wires.len() + 1);
    let has = |from: &str, fp: &str, to: &str, tp: &str| {
        put.wires
            .iter()
            .any(|w| w.from.node == from && w.from.port == fp && w.to.node == to && w.to.port == tp)
    };
    assert!(has("place", "result", "calc", "a"));
    assert!(has("calc", "result", "palette", "index"));
    assert!(!has("place", "result", "palette", "index"));
    assert!(validate_graph(&put).is_empty());
}

// parity: NodeGraphEditing.CopyKeepsTheChosenNodesAndTheWiresBetweenThem
#[test]
fn copy_keeps_the_chosen_nodes_and_the_wires_between_them() {
    let graph = palette();
    assert!(!graph.wires.is_empty());
    let first = &graph.wires[0];
    let two = vec![first.from.node.clone(), first.to.node.clone()];
    let between = graph
        .wires
        .iter()
        .filter(|w| two.contains(&w.from.node) && two.contains(&w.to.node))
        .count();
    let clip = copied_nodes(&graph, &two);
    assert_eq!(clip.nodes.len(), 2);
    assert_eq!(clip.wires.len(), between);
    assert!(clip.nodes.iter().all(|n| n.at.is_some()));
    assert_eq!(clip.target, graph.target);
}

// parity: NodeGraphEditing.PasteLandsAtThePointAndRenamesTakenIds
#[test]
fn paste_lands_at_the_point_and_renames_taken_ids() {
    let graph = palette();
    let first = &graph.wires[0];
    let two = vec![first.from.node.clone(), first.to.node.clone()];
    let clip = copied_nodes(&graph, &two);

    let once = with_pasted(graph.clone(), &clip, (1000.0, 2000.0));
    assert_eq!(once.graph.nodes.len(), graph.nodes.len() + 2);
    assert_eq!(once.graph.wires.len(), graph.wires.len() + clip.wires.len());
    assert_eq!(
        once.ids,
        vec![
            format!("{}_2", clip.nodes[0].id),
            format!("{}_2", clip.nodes[1].id),
        ]
    );
    let (mut left, mut top) = (1e9_f64, 1e9_f64);
    for n in &once.graph.nodes {
        if once.ids.contains(&n.id) {
            let (x, y) = n.at.unwrap();
            left = left.min(x);
            top = top.min(y);
        }
    }
    assert_eq!(left, 1000.0);
    assert_eq!(top, 2000.0);
    assert!(validate_graph(&once.graph).is_empty());

    let clip2 = copied_nodes(&once.graph, &once.ids);
    let twice = with_pasted(once.graph, &clip2, (0.0, 0.0));
    assert_eq!(
        twice.ids,
        vec![
            format!("{}_3", clip.nodes[0].id),
            format!("{}_3", clip.nodes[1].id),
        ]
    );

    let fresh = with_pasted(NodeGraph::default(), &clip, (0.0, 0.0));
    assert_eq!(
        fresh.ids,
        vec![clip.nodes[0].id.clone(), clip.nodes[1].id.clone()]
    );
    assert_eq!(fresh.graph.wires.len(), clip.wires.len());
}

// parity: NodeGraphEditing.MovingSeveralNodesLeavesTheOthers
#[test]
fn moving_several_nodes_leaves_the_others() {
    let graph = laid_out_graph(palette());
    assert!(graph.nodes.len() >= 3);
    let two = vec![graph.nodes[0].id.clone(), graph.nodes[1].id.clone()];
    let moved = with_nodes_moved(graph.clone(), &two, 20.0, -40.0);
    assert_eq!(
        moved.nodes[0].at,
        Some((
            graph.nodes[0].at.unwrap().0 + 20.0,
            graph.nodes[0].at.unwrap().1 - 40.0
        ))
    );
    assert_eq!(
        moved.nodes[1].at,
        Some((
            graph.nodes[1].at.unwrap().0 + 20.0,
            graph.nodes[1].at.unwrap().1 - 40.0
        ))
    );
    assert_eq!(moved.nodes[2].at, graph.nodes[2].at);
}
