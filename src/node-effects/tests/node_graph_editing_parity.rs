use std::collections::BTreeMap;

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_node_effects::{
    DocumentGraph, FieldCondition, FieldKind, FieldSpec, GraphEnd, GraphFrame, GraphNode,
    GraphWire, NodeGraph, NodeSpec, PluginNode, PortType, WireRefusal, add_graph, card_fields,
    copied_nodes, delete_graph, document_graphs, edit_graph, folds_unwired_outputs,
    free_graph_name, free_node_id, graph_at, graph_text, grouped_nodes, input_label,
    laid_out_graph, node_field, node_graph_presets, nodes_in_frame, parse_graph, plugin_node_type,
    reads_input, rename_graph, set_graph_style, set_plugin_nodes, validate_graph, wire_refusal,
    with_field_on_nodes, with_frame, with_frame_moved, with_frame_renamed, with_frame_reshaped,
    with_graph_at, with_input_shown, with_node_disconnected, with_node_on_wire, with_node_renamed,
    with_nodes_bypassed, with_nodes_collapsed, with_nodes_moved, with_pasted, with_reroute,
    with_reroute_moved, with_snippet, with_wire, without_frame, without_node, without_reroute,
};
use serde_json::{Value, json};

const SAMPLE_FILE: &str = "[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Romaji,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ra
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx old,made
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx other,kept
";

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

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn effects(doc: &SubtitleDocument) -> Vec<String> {
    doc.lines()
        .map(|l| String::from_utf8_lossy(&l.effect).into_owned())
        .collect()
}

fn graph_named(doc: &SubtitleDocument, name: &str) -> Option<DocumentGraph> {
    document_graphs(doc).into_iter().find(|g| g.name == name)
}

fn at_pos(graph: &NodeGraph, id: &str) -> Option<(f64, f64)> {
    graph.nodes.iter().find(|n| n.id == id).and_then(|n| n.at)
}

fn two_nodes_and_a_wire() -> NodeGraph {
    graph_of(
        r#"{"format": 1, "nodes": [
            {"id": "n", "type": "values.number", "at": [100, 100]},
            {"id": "sum", "type": "math.calculate", "at": [400, 100]},
            {"id": "far", "type": "values.number", "at": [900, 600]}],
            "wires": [{"from": "n.value", "to": "sum.a", "via": [[250, 150]]}]}"#,
    )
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

// parity: NodeGraphEditing.ANodeGoesOnAWireOnlyWhereItFits
#[test]
fn a_node_goes_on_a_wire_only_where_it_fits() {
    let mut graph = palette();
    graph.nodes.push(GraphNode::new("fade2", "tags.fade"));
    assert!(
        with_node_on_wire(
            graph.clone(),
            "fade2",
            &GraphWire::new(
                GraphEnd::new("place", "result"),
                GraphEnd::new("palette", "index")
            )
        )
        .is_none()
    );
    assert!(
        with_node_on_wire(
            graph.clone(),
            "k",
            &GraphWire::new(
                GraphEnd::new("fade", "tags"),
                GraphEnd::new("fill", "before")
            )
        )
        .is_none()
    );
    assert!(
        with_node_on_wire(
            graph.clone(),
            "place",
            &GraphWire::new(
                GraphEnd::new("place", "result"),
                GraphEnd::new("palette", "index")
            )
        )
        .is_none()
    );
    assert!(
        with_node_on_wire(
            graph.clone(),
            "fade2",
            &GraphWire::new(GraphEnd::new("fade", "tags"), GraphEnd::new("emit", "tags"))
        )
        .is_none()
    );
    let put = with_node_on_wire(
        graph,
        "fade2",
        &GraphWire::new(
            GraphEnd::new("fade", "tags"),
            GraphEnd::new("fill", "before"),
        ),
    )
    .unwrap();
    assert!(validate_graph(&put).is_empty());
}

// parity: NodeGraphEditing.DisconnectingANodeKeepsItAndTheOtherWires
#[test]
fn disconnecting_a_node_keeps_it_and_the_other_wires() {
    let graph = palette();
    let loose = with_node_disconnected(graph.clone(), "fill");
    assert_eq!(loose.nodes.len(), graph.nodes.len());
    assert_eq!(loose.wires.len(), graph.wires.len() - 3);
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

// parity: NodeGraphEditing.BypassAndCollapseAreSetOnTheChosenNodesOnly
#[test]
fn bypass_and_collapse_are_set_on_the_chosen_nodes_only() {
    let mut graph = NodeGraph::default();
    graph.nodes.push(GraphNode::new("fade", "tags.fade"));
    graph.nodes.push(GraphNode::new("fade2", "tags.fade"));
    graph.nodes.push(GraphNode::new("fade3", "tags.fade"));
    let two = vec!["fade".to_owned(), "fade3".to_owned()];

    let bypassed = with_nodes_bypassed(graph.clone(), &two, true);
    assert!(bypassed.nodes[0].bypass);
    assert!(!bypassed.nodes[1].bypass);
    assert!(bypassed.nodes[2].bypass);
    assert!(!bypassed.nodes[0].collapsed);
    assert!(!with_nodes_bypassed(bypassed, &two, false).nodes[2].bypass);

    let one = vec!["fade2".to_owned()];
    let collapsed = with_nodes_collapsed(graph, &one, true);
    assert!(!collapsed.nodes[0].collapsed);
    assert!(collapsed.nodes[1].collapsed);
    assert!(!collapsed.nodes[1].bypass);
    assert!(!with_nodes_collapsed(collapsed, &one, false).nodes[1].collapsed);
}

// parity: NodeGraphEditing.ShowingAnInputAddsItOnceAndHidingItTakesItOff
#[test]
fn showing_an_input_adds_it_once_and_hiding_it_takes_it_off() {
    let mut graph = NodeGraph::default();
    graph.nodes.push(GraphNode::new("pop", "tags.fade"));
    graph.nodes.push(GraphNode::new("pop2", "tags.fade"));
    let shown = with_input_shown(
        with_input_shown(graph.clone(), "pop", "in", true),
        "pop",
        "out",
        true,
    );
    assert_eq!(shown.nodes[0].shown, vec!["in", "out"]);
    assert!(shown.nodes[1].shown.is_empty());
    assert_eq!(
        with_input_shown(shown.clone(), "pop", "in", true).nodes[0].shown,
        vec!["out", "in"]
    );
    assert_eq!(
        with_input_shown(shown, "pop", "in", false).nodes[0].shown,
        vec!["out"]
    );
    assert!(
        with_input_shown(graph, "pop", "in", false).nodes[0]
            .shown
            .is_empty()
    );
}

// parity: NodeGraphEditing.AFrameHoldsTheNodesWhosePositionFallsInIt
#[test]
fn a_frame_holds_the_nodes_whose_position_falls_in_it() {
    let graph = with_frame(
        two_nodes_and_a_wire(),
        GraphFrame {
            title: "Intro".to_owned(),
            at: (80.0, 60.0),
            size: (500.0, 200.0),
        },
    );
    assert_eq!(nodes_in_frame(&graph, 0), vec!["n", "sum"]);
    assert!(nodes_in_frame(&graph, 1).is_empty());

    let moved = with_frame_moved(graph.clone(), 0, 40.0, -20.0);
    assert_eq!(moved.frames[0].at, (120.0, 40.0));
    assert_eq!(at_pos(&moved, "n"), Some((140.0, 80.0)));
    assert_eq!(at_pos(&moved, "sum"), Some((440.0, 80.0)));
    assert_eq!(at_pos(&moved, "far"), Some((900.0, 600.0)));
    assert_eq!(moved.wires[0].via, vec![(290.0, 130.0)]);

    let reshaped = with_frame_reshaped(graph.clone(), 0, (80.0, 60.0), (200.0, 200.0));
    assert_eq!(nodes_in_frame(&reshaped, 0), vec!["n"]);
    assert_eq!(
        with_frame_renamed(graph.clone(), 0, "Outro").frames[0].title,
        "Outro"
    );

    let gone = without_frame(graph.clone(), 0);
    assert!(gone.frames.is_empty());
    assert_eq!(gone.nodes.len(), 3);
    assert_eq!(
        graph_text(&without_frame(graph.clone(), 3)),
        graph_text(&graph)
    );
}

// parity: NodeGraphEditing.ReroutePointsSitOnTheWireIntoAnInputInOrder
#[test]
fn reroute_points_sit_on_the_wire_into_an_input_in_order() {
    let into = GraphEnd::new("sum", "a");
    let first = with_reroute(two_nodes_and_a_wire(), &into, 0, (180.0, 120.0));
    assert_eq!(first.wires[0].via, vec![(180.0, 120.0), (250.0, 150.0)]);
    let last = with_reroute(first, &into, 9, (320.0, 140.0));
    assert_eq!(last.wires[0].via.last().copied(), Some((320.0, 140.0)));
    assert_eq!(
        with_reroute_moved(last.clone(), &into, 1, (260.0, 160.0)).wires[0].via[1],
        (260.0, 160.0)
    );
    assert_eq!(
        without_reroute(last.clone(), &into, 0).wires[0].via,
        vec![(250.0, 150.0), (320.0, 140.0)]
    );
    assert_eq!(
        graph_text(&with_reroute(
            last.clone(),
            &GraphEnd::new("sum", "b"),
            0,
            (0.0, 0.0)
        )),
        graph_text(&last)
    );
}

// parity: NodeGraphEditing.MovingBothEndsOfAWireMovesItsReroutePoints
#[test]
fn moving_both_ends_of_a_wire_moves_its_reroute_points() {
    let graph = two_nodes_and_a_wire();
    let both = vec!["n".to_owned(), "sum".to_owned()];
    let one = vec!["n".to_owned()];
    assert_eq!(
        with_nodes_moved(graph.clone(), &both, 10.0, 20.0).wires[0].via[0],
        (260.0, 170.0)
    );
    assert_eq!(
        with_nodes_moved(graph, &one, 10.0, 20.0).wires[0].via[0],
        (250.0, 150.0)
    );
}

// parity: NodeGraphEditing.CopyTakesTheFramesOfTheCopiedNodesAndPasteMovesThemWithTheReroutes
#[test]
fn copy_takes_the_frames_of_the_copied_nodes_and_paste_moves_them_with_the_reroutes() {
    let graph = with_frame(
        with_frame(
            two_nodes_and_a_wire(),
            GraphFrame {
                title: "Intro".to_owned(),
                at: (80.0, 60.0),
                size: (500.0, 200.0),
            },
        ),
        GraphFrame {
            title: "Far".to_owned(),
            at: (880.0, 580.0),
            size: (300.0, 200.0),
        },
    );
    let both = vec!["n".to_owned(), "sum".to_owned()];
    let clip = copied_nodes(&graph, &both);
    assert_eq!(clip.frames.len(), 1);
    assert_eq!(clip.frames[0].title, "Intro");

    let pasted = with_pasted(graph, &clip, (1100.0, 100.0));
    assert_eq!(pasted.graph.frames.len(), 3);
    assert_eq!(pasted.graph.frames[2].at, (1080.0, 60.0));
    assert_eq!(
        pasted.graph.wires.last().unwrap().via,
        vec![(1250.0, 150.0)]
    );
}

// parity: NodeGraphEditing.AFieldIsSetOnSeveralNodesOrTakenOffThem
#[test]
fn a_field_is_set_on_several_nodes_or_taken_off_them() {
    let mut graph = NodeGraph::default();
    graph.nodes.push(GraphNode::new("fade", "tags.fade"));
    graph.nodes.push(GraphNode::new("fade2", "tags.fade"));
    graph.nodes.push(GraphNode::new("fade3", "tags.fade"));
    let two = vec!["fade".to_owned(), "fade3".to_owned()];

    let set = with_field_on_nodes(graph, &two, "fade_in", Some(&json!(150)));
    assert_eq!(node_field(&set.nodes[0], "fade_in").as_f64(), Some(150.0));
    assert!(set.nodes[1].fields.get("fade_in").is_none());
    assert_eq!(node_field(&set.nodes[2], "fade_in").as_f64(), Some(150.0));

    let reset = with_field_on_nodes(set, &two, "fade_in", None);
    assert!(reset.nodes[0].fields.get("fade_in").is_none());
    assert!(reset.nodes[2].fields.get("fade_in").is_none());
}

// parity: NodeGraphEditing.NewNodesGetAFreeIdFromTheirType
#[test]
fn new_nodes_get_a_free_id_from_their_type() {
    let mut graph = NodeGraph::default();
    assert_eq!(free_node_id(&graph, "math.random"), "random");
    graph.nodes.push(GraphNode::new("random", "math.random"));
    graph.nodes.push(GraphNode::new("random2", "math.random"));
    assert_eq!(free_node_id(&graph, "math.random"), "random3");
}

// parity: NodeGraphEditing.EveryPresetIsValidAndLaysOutLeftToRight
#[test]
fn every_preset_is_valid_and_lays_out_left_to_right() {
    assert_eq!(node_graph_presets().len(), 18);
    for preset in node_graph_presets() {
        let graph = laid_out_graph(graph_of(preset.graph));
        assert!(
            validate_graph(&graph).is_empty(),
            "preset {} {} invalid: {:?}",
            preset.template_file,
            preset.example,
            validate_graph(&graph)
        );
        let mut at = BTreeMap::new();
        for n in &graph.nodes {
            let pos = n.at.expect("laid out position");
            at.insert(n.id.as_str(), pos);
        }
        for w in &graph.wires {
            assert!(
                at[w.from.node.as_str()].0 < at[w.to.node.as_str()].0,
                "wire {} -> {} not left-to-right in {} {}",
                w.from.node,
                w.to.node,
                preset.template_file,
                preset.example
            );
        }
    }
}

// parity: NodeGraphEditing.LayoutKeepsThePositionsTheUserGave
#[test]
fn layout_keeps_the_positions_the_user_gave() {
    let mut graph = palette();
    graph.nodes[0].at = Some((900.0, 700.0));
    assert_eq!(laid_out_graph(graph).nodes[0].at, Some((900.0, 700.0)));
}

// parity: NodeGraphEditing.LayoutLeavesNoRoomForFoldedOutputs
#[test]
fn layout_leaves_no_room_for_folded_outputs() {
    let mut graph = NodeGraph::default();
    graph.nodes.push(GraphNode::new("info", "units.info"));
    graph.nodes.push(GraphNode::new("place", "values.number"));
    assert!(folds_unwired_outputs(&graph.nodes[0]));
    assert!(folds_unwired_outputs(&GraphNode::new(
        "src",
        "units.source_tags"
    )));
    let laid = laid_out_graph(graph);
    assert!(laid.nodes[1].at.unwrap().1 - laid.nodes[0].at.unwrap().1 < 150.0);
}

// parity: NodeGraphEditing.GraphLinesChangeOneUndoStepAtATime
#[test]
fn graph_lines_change_one_undo_step_at_a_time() {
    let mut session = DocumentSession::new(load_doc(SAMPLE_FILE), false);
    assert_eq!(
        free_graph_name(session.document(), "Colour per line"),
        "Colour per line"
    );
    let added = add_graph(&mut session, "old", "Romaji", &palette(), None).unwrap();
    assert_eq!(session.history_steps().last().unwrap().name, b"New graph");
    assert_eq!(free_graph_name(session.document(), "old"), "old 2");
    assert!(add_graph(&mut session, "old", "Romaji", &palette(), None).is_err());
    assert!(add_graph(&mut session, "my karaoke", "Romaji", &palette(), None).is_err());
    assert_eq!(effects(session.document())[0], "graph old");

    let mut seeded = palette();
    seeded.seed = 7;
    edit_graph(&mut session, added, &seeded).unwrap();
    assert_eq!(session.history_steps().last().unwrap().name, b"Edit graph");
    assert_eq!(
        graph_named(session.document(), "old")
            .unwrap()
            .graph
            .unwrap()
            .seed,
        7
    );

    set_graph_style(&mut session, added, "Other").unwrap();
    assert_eq!(
        graph_named(session.document(), "old").unwrap().style,
        "Other"
    );

    rename_graph(&mut session, added, "new").unwrap();
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Rename graph"
    );
    assert_eq!(
        effects(session.document()),
        vec!["graph new", "", "fx new", "fx other"]
    );

    let steps = session.history_size();
    delete_graph(&mut session, added).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(effects(session.document()), vec!["", "fx other"]);
    assert!(session.undo());
    assert_eq!(effects(session.document()).len(), 4);
}

// parity: NodeGraphEditing.AGroupsGraphIsEditedInPlace
#[test]
fn a_groups_graph_is_edited_in_place() {
    let chosen = vec!["place".to_owned(), "palette".to_owned()];
    let grouped = grouped_nodes(&palette(), &chosen, "colour").unwrap();
    assert!(grouped_nodes(&palette(), &chosen, "emit").is_none());

    let path = vec!["colour".to_owned()];
    let mut inner = graph_at(&grouped, &path).unwrap();
    assert_eq!(inner.nodes.len(), 4);
    for n in &mut inner.nodes {
        if n.id == "place" {
            n.fields["b"] = Value::from(2);
        }
    }
    let edited = with_graph_at(grouped.clone(), &path, &inner).unwrap();
    assert!(validate_graph(&edited).is_empty());
    assert_eq!(
        node_field(&graph_at(&edited, &path).unwrap().nodes[0], "b").as_f64(),
        Some(2.0)
    );
    assert!(graph_at(&grouped, &["emit".to_owned()]).is_none());
}

// parity: NodeGraphEditing.ASnippetGoesInAsOneGroupAtThePointer
#[test]
fn a_snippet_goes_in_as_one_group_at_the_pointer() {
    let snippet = palette();
    let added = with_snippet(palette(), &snippet, "Romaji_fade", (300.0, 120.0)).unwrap();
    assert!(with_snippet(palette(), &snippet, "emit", (0.0, 0.0)).is_none());
    assert!(with_snippet(palette(), &NodeGraph::default(), "empty", (0.0, 0.0)).is_none());

    assert_eq!(added.nodes.len(), palette().nodes.len() + 1);
    let group = added.nodes.last().unwrap();
    assert_eq!(group.node_type, "groups.group");
    assert_eq!(group.at, Some((300.0, 120.0)));
    assert_eq!(added.wires.len(), palette().wires.len());

    let inner = graph_at(&added, &["Romaji_fade".to_owned()]).unwrap();
    assert_eq!(inner.nodes.len(), snippet.nodes.len() + 2);
    assert_eq!(inner.wires.len(), snippet.wires.len());
    assert!(validate_graph(&added).is_empty());
}

// parity: NodeGraphEditing.BuildTwoStageWiringAllowsPieceTimesIntoTagsAndRefusesLoops
#[test]
fn build_two_stage_wiring_allows_piece_times_into_tags_and_refuses_loops() {
    let g = NodeGraph {
        nodes: vec![
            GraphNode::new("syl", "units.for_each"),
            GraphNode::new("frames", "units.frames"),
            GraphNode::new("tr", "tags.transform"),
            GraphNode::new("rep", "units.repeat"),
            GraphNode::new("tag", "tags.tag"),
            GraphNode::new("build", "output.build"),
        ],
        wires: vec![
            GraphWire::new(
                GraphEnd::new("syl", "units"),
                GraphEnd::new("frames", "units"),
            ),
            GraphWire::new(
                GraphEnd::new("frames", "units"),
                GraphEnd::new("build", "units"),
            ),
        ],
        ..NodeGraph::default()
    };

    let to_tr = GraphWire::new(
        GraphEnd::new("build", "piece_start"),
        GraphEnd::new("tr", "t1"),
    );
    let from_tr = GraphWire::new(GraphEnd::new("tr", "tags"), GraphEnd::new("build", "tags"));
    assert_eq!(wire_refusal(&g, &to_tr), None);
    let g1 = with_wire(g.clone(), to_tr.clone());
    assert_eq!(wire_refusal(&g1, &from_tr), None);
    let g2 = with_wire(g.clone(), from_tr);
    assert_eq!(wire_refusal(&g2, &to_tr), None);

    let back_into_units = wire_refusal(
        &g,
        &GraphWire::new(
            GraphEnd::new("build", "piece_start"),
            GraphEnd::new("frames", "start"),
        ),
    )
    .unwrap();
    assert_eq!(back_into_units.reason, WireRefusal::Loop);

    let g3 = with_wire(
        with_wire(
            g,
            GraphWire::new(
                GraphEnd::new("build", "units"),
                GraphEnd::new("rep", "units"),
            ),
        ),
        GraphWire::new(GraphEnd::new("rep", "j"), GraphEnd::new("tag", "value")),
    );
    let units_to_tags = wire_refusal(
        &g3,
        &GraphWire::new(GraphEnd::new("tag", "tags"), GraphEnd::new("build", "tags")),
    )
    .unwrap();
    assert_eq!(units_to_tags.reason, WireRefusal::Loop);
}
