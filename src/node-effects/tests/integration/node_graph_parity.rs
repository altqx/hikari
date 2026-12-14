use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_node_effects::{
    GraphFrame, GraphLineRef, GraphNode, GraphProblem, NODE_GRAPH_FOLDER, NodeGraph,
    NodeGraphLibrary, PortType, field_spec, graph_json, graph_line, graph_name_of, graph_text,
    is_graph_name, line_ref, node_catalogue, node_fields_schema, node_graph_presets, parse_graph,
    plugin_graph_problem, project_node_graph_folder, resolve_line_refs, validate_graph,
};
use hikari_subtitle::{DocumentTime, Line, LineId};

fn graph_of(text: &str) -> NodeGraph {
    parse_graph(text).unwrap_or_else(|e| panic!("expected valid graph: {} {}", e.node, e.message))
}

fn preset_json(template_file: &str) -> &'static str {
    node_graph_presets()
        .iter()
        .find(|p| p.template_file == template_file)
        .unwrap_or_else(|| panic!("missing preset {template_file}"))
        .graph
}

fn problems_of(text: &str) -> Vec<GraphProblem> {
    match parse_graph(text) {
        Ok(graph) => validate_graph(&graph),
        Err(problem) => vec![problem],
    }
}

fn node_named_mut<'a>(graph: &'a mut NodeGraph, id: &str) -> &'a mut GraphNode {
    graph
        .nodes
        .iter_mut()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("missing node {id}"))
}

fn temp_dir(prefix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

// parity: NodeGraphValidation.NamesTheNodeThatIsWrong
#[test]
fn names_the_node_that_is_wrong() {
    assert!(problems_of(preset_json("07-sparkles.ass")).is_empty());
    assert_eq!(
        problems_of(r#"{"format": 1, "nodes": [{"id": "a", "type": "units.nothing"}]}"#),
        vec![GraphProblem::new(
            "a",
            "",
            "has the unknown type \"units.nothing\""
        )]
    );
    assert_eq!(
        problems_of(
            r#"{"format": 1, "nodes": [{"id": "a", "type": "values.number", "fields": {"value": "1"}},
                                       {"id": "b", "type": "values.number", "fields": {"size": 1}}]}"#
        ),
        vec![
            GraphProblem::new("a", "value", "is not a number"),
            GraphProblem::new("b", "size", "is not a field of values.number"),
        ]
    );
    assert_eq!(
        problems_of(
            r#"{"format": 1, "nodes": [{"id": "a", "type": "values.number"}, {"id": "a", "type": "values.text"}]}"#
        )[0],
        GraphProblem::new("a", "", "has an id another node has")
    );
    assert_eq!(
        problems_of(
            r#"{"format": 1, "nodes": [{"id": "e", "type": "output.emit"}, {"id": "t", "type": "values.text"}],
                "wires": [{"from": "t.value", "to": "e.layer"}, {"from": "t.nothing", "to": "e.text"}]}"#
        ),
        vec![
            GraphProblem::new("e", "layer", "takes Number, not Text"),
            GraphProblem::new("t", "nothing", "is not an output"),
            GraphProblem::new("e", "units", "needs units wired in"),
        ]
    );
    assert_eq!(
        problems_of(
            r#"{"format": 1, "nodes": [{"id": "a", "type": "math.calculate"}, {"id": "b", "type": "math.calculate"}],
                "wires": [{"from": "a.result", "to": "b.a"}, {"from": "b.result", "to": "a.a"}]}"#
        )[0]
        .message,
        "is wired into a loop"
    );
    assert_eq!(
        problems_of(
            r#"{"format": 1, "nodes": [
                {"id": "syl", "type": "units.for_each"}, {"id": "twice", "type": "units.repeat", "fields": {"count": 2}},
                {"id": "e", "type": "output.emit"}],
              "wires": [{"from": "syl.units", "to": "twice.units"}, {"from": "syl.units", "to": "e.units"},
                        {"from": "twice.j", "to": "e.layer"}]}"#
        ),
        vec![GraphProblem::new(
            "e",
            "layer",
            "reads twice.j outside its units"
        )]
    );
    assert_eq!(
        problems_of(r#"{"format": 1, "nodes": [{"id": "n", "type": "values.number"}]}"#),
        vec![GraphProblem::new(
            "",
            "",
            "the graph has no Emit node, so it writes no Line"
        )]
    );
    assert_eq!(
        problems_of(r#"{"format": 2, "nodes": []}"#)[0].message,
        "the graph needs a newer HikariSub (graph format 2)"
    );
    assert_eq!(
        problems_of(
            r#"{"format": 1, "nodes": [{"id": "g", "type": "groups.group", "fields": {"graph": {
                "nodes": [{"id": "x", "type": "math.calculate", "fields": {"op": "cube"}}]}}}]}"#
        ),
        vec![GraphProblem::new("g/x", "op", "is not one of its choices")]
    );
    assert_eq!(
        problems_of(
            r##"{"format": 1, "nodes": [{"id": "c", "type": "values.choose",
                "fields": {"type": "colour", "values": ["#FFFFFF", "white"]}}]}"##
        )[0],
        GraphProblem::new("c", "values", "holds a value that is not of its type")
    );
}

// parity: NodeGraphFormat.ItsJsonRoundTripsInAGraphLine
#[test]
fn its_json_round_trips_in_a_graph_line() {
    let mut graph = graph_of(preset_json("05-bounce.ass"));
    graph.nodes[0].at = Some((12.5, -3.0));
    graph.all_styles = true;
    let line = graph_line("bounce", "Romaji", &graph);
    assert_eq!(graph_name_of(&line).as_deref(), Some("bounce"));
    assert!(line.comment);
    let text = std::str::from_utf8(&line.text).unwrap();
    let back = parse_graph(text).unwrap();
    assert_eq!(graph_json(&back), graph_json(&graph));
    assert!(is_graph_name("Sparkle 2"));
    for bad in [
        "",
        " lead",
        "a,b",
        "my karaoke",
        "Karaoke fill",
        "a/b",
        "end.",
    ] {
        assert!(!is_graph_name(bad), "expected invalid graph name: {bad:?}");
    }
}

// parity: NodeGraphFormat.LineReferencesRoundTripAndFindTheirLinesByTimesStyleAndText
#[test]
fn line_references_round_trip_and_find_their_lines_by_times_style_and_text() {
    let line_at = |id: u64, start_ms: i64, style: &str, text: &str| -> Line {
        let mut l = Line {
            id: LineId(id),
            style: style.as_bytes().to_vec(),
            text: text.as_bytes().to_vec(),
            ..Line::default()
        };
        l.start.value = DocumentTime::from_microseconds(start_ms * 1000);
        l.end.value = DocumentTime::from_microseconds((start_ms + 2000) * 1000);
        l
    };

    let sign = line_at(1, 62340, "Sign", "Exit");
    let sign_ref = line_ref(&sign);
    assert_eq!(sign_ref.start.as_deref(), Some("0:01:02.34"));
    assert_eq!(sign_ref.end.as_deref(), Some("0:01:04.34"));
    assert_eq!(sign_ref.style.as_deref(), Some("Sign"));
    assert_eq!(sign_ref.text.as_ref().unwrap().len(), 16);
    assert_ne!(
        sign_ref.text,
        line_ref(&line_at(1, 62340, "Sign", "Exit.")).text
    );

    let mut graph = graph_of(preset_json("05-bounce.ass"));
    graph.sources = vec![
        sign_ref.clone(),
        GraphLineRef {
            start: Some("0:00:01.00".to_owned()),
            end: None,
            style: Some("Sign".to_owned()),
            text: None,
        },
    ];
    graph.skip = vec![GraphLineRef {
        start: Some("0:00:05.00".to_owned()),
        end: Some("0:00:07.00".to_owned()),
        style: Some("Romaji".to_owned()),
        text: Some("0123456789abcdef".to_owned()),
    }];
    let back = parse_graph(&graph_text(&graph)).unwrap();
    assert_eq!(back.sources, graph.sources);
    assert_eq!(back.skip, graph.skip);
    assert!(
        graph_json(&graph_of(preset_json("05-bounce.ass")))
            .get("sources")
            .is_none()
    );
    assert!(
        parse_graph(
            r#"{"format": 1, "nodes": [], "sources": [{"start": "0:00:01.00", "line": 3}]}"#
        )
        .is_err()
    );
    assert!(parse_graph(r#"{"format": 1, "nodes": [], "skip": [{"start": 100}]}"#).is_err());

    let edited = line_at(2, 1000, "Sign", "Now edited");
    let exact = line_at(3, 1000, "Sign", "Kept");
    let other = line_at(4, 1000, "Romaji", "Kept");
    let candidates = [&edited, &exact, &other, &sign];
    let kept = line_ref(&exact);
    let mut was_edited = line_ref(&edited);
    was_edited.text = line_ref(&line_at(2, 1000, "Sign", "Before the edit")).text;
    let gone = GraphLineRef {
        start: Some("0:09:00.00".to_owned()),
        end: Some("0:09:02.00".to_owned()),
        style: Some("Sign".to_owned()),
        text: Some("0123456789abcdef".to_owned()),
    };
    let found = resolve_line_refs(&candidates, &[was_edited, kept, gone]);
    assert_eq!(found.lines, vec![LineId(2), LineId(3)]);
    assert_eq!(found.missing, 1);
}

// parity: NodeGraphFormat.BypassCollapsedShownViaAndFramesRoundTripAndAreWrittenOnlyWhenUsed
#[test]
fn bypass_collapsed_shown_via_and_frames_round_trip_and_are_written_only_when_used() {
    let classic = preset_json("01-classic-fill.ass");
    let plain = graph_text(&graph_of(classic));
    for key in ["bypass", "collapsed", "shown", "via", "frames"] {
        assert!(!plain.contains(key), "unexpected key {key} in plain graph");
    }

    let mut graph = graph_of(classic);
    node_named_mut(&mut graph, "k").bypass = true;
    node_named_mut(&mut graph, "fade").collapsed = true;
    node_named_mut(&mut graph, "fade").shown = vec!["fade_in".to_owned(), "fade_out".to_owned()];
    graph.wires[0].via = vec![(10.0, 20.0), (30.5, -4.0)];
    graph.frames = vec![GraphFrame {
        title: "Intro".to_owned(),
        at: (0.0, 0.0),
        size: (400.0, 220.0),
    }];
    let text = graph_text(&graph);
    let back = parse_graph(&text).unwrap();
    assert_eq!(graph_text(&back), text);
    assert!(back.nodes.iter().find(|n| n.id == "k").unwrap().bypass);
    assert_eq!(back.wires[0].via, graph.wires[0].via);
    assert_eq!(back.frames.len(), 1);
    assert_eq!(back.frames[0].title, "Intro");
    assert_eq!(back.frames[0].size, (400.0, 220.0));

    assert!(
        parse_graph(
            r#"{"format": 1, "nodes": [{"id": "g", "type": "groups.group", "fields": {"graph": {
                "nodes": [], "frames": [{"title": "Inside", "at": [0, 0], "size": [100, 60]}]}}}]}"#
        )
        .is_ok()
    );

    let refused = |json: &str| match parse_graph(json) {
        Ok(_) => "read".to_owned(),
        Err(e) => e.message,
    };
    assert_eq!(
        refused(
            r#"{"format": 1, "nodes": [{"id": "a", "type": "values.number", "bypass": "yes"}]}"#
        ),
        "bypass is not true or false"
    );
    assert_eq!(
        refused(r#"{"format": 1, "nodes": [{"id": "a", "type": "values.number", "shown": [1]}]}"#),
        "shown is not a list of input names"
    );
    assert_eq!(
        refused(
            r#"{"format": 1, "nodes": [{"id": "a", "type": "values.number", "shown": ["value", "value"]}]}"#
        ),
        "shown names \"value\" twice"
    );
    assert_eq!(
        refused(
            r#"{"format": 1, "nodes": [], "wires": [{"from": "a.b", "to": "c.d", "via": [[1]]}]}"#
        ),
        "wires[0] has via that is not a list of [x, y]"
    );
    assert_eq!(
        refused(
            r#"{"format": 1, "nodes": [], "frames": [{"title": "a", "at": [0, 0], "size": [0, 5]}]}"#
        ),
        "frames[0] needs a title, \"at\" as [x, y] and \"size\" as [w, h] above 0"
    );
}

// parity: NodeGraphLibrary.KeepsTheUsersGraphsAsFiles
#[test]
fn keeps_the_users_graphs_as_files() {
    let folder = temp_dir("hikari-ne1");
    let library = NodeGraphLibrary::new(folder.join(NODE_GRAPH_FOLDER));
    assert!(library.names().is_empty());
    assert!(library.load("fill").is_err());
    assert!(library.save("fill", &graph_of(preset_json("01-classic-fill.ass"))));
    assert!(library.save("bounce", &graph_of(preset_json("05-bounce.ass"))));
    assert!(!library.save("a/b", &graph_of(preset_json("05-bounce.ass"))));
    assert_eq!(
        library.names(),
        vec!["bounce".to_owned(), "fill".to_owned()]
    );
    assert!(library.save("fill", &graph_of(preset_json("10-palette.ass"))));
    let fill = library.load("fill").unwrap();
    assert_eq!(
        graph_json(&fill),
        graph_json(&graph_of(preset_json("10-palette.ass")))
    );
    assert!(library.remove("bounce"));
    assert!(!library.remove("bounce"));
    assert_eq!(library.names(), vec!["fill".to_owned()]);
    let _ = fs::remove_dir_all(&folder);
}

// parity: NodeGraphLibrary.RenamesAndMovesGraphsBetweenTiers
#[test]
fn renames_and_moves_graphs_between_tiers() {
    let root = temp_dir("hikari-ne2");
    let yours = NodeGraphLibrary::new(root.join("user").join(NODE_GRAPH_FOLDER));
    let project_folder = project_node_graph_folder(&root.join("show"));
    assert_eq!(
        project_folder,
        root.join("show").join(".hikari").join("node-effects")
    );
    let project = NodeGraphLibrary::new(project_folder);

    assert!(yours.save("fill", &graph_of(preset_json("01-classic-fill.ass"))));
    assert!(yours.save("bounce", &graph_of(preset_json("05-bounce.ass"))));
    assert!(yours.contains("fill"));
    assert!(!yours.contains("wave"));

    assert!(!yours.rename("fill", "bounce"));
    assert!(!yours.rename("fill", "a/b"));
    assert!(!yours.rename("wave", "surf"));
    assert!(yours.rename("fill", "Romaji fill"));
    assert_eq!(
        yours.names(),
        vec!["Romaji fill".to_owned(), "bounce".to_owned()]
    );

    assert!(yours.move_to("bounce", &project));
    assert_eq!(yours.names(), vec!["Romaji fill".to_owned()]);
    assert_eq!(project.names(), vec!["bounce".to_owned()]);
    let moved = project.load("bounce").unwrap();
    assert_eq!(
        graph_json(&moved),
        graph_json(&graph_of(preset_json("05-bounce.ass")))
    );

    assert!(yours.save("bounce", &graph_of(preset_json("10-palette.ass"))));
    assert!(!yours.move_to("bounce", &project));
    assert!(yours.contains("bounce"));
    let _ = fs::remove_dir_all(&root);
}

// parity: NodeGraphLibrary.APluginsGraphFileReadsAsTheLibraryReadsOne
#[test]
fn a_plugins_graph_file_reads_as_the_library_reads_one() {
    let valid = graph_json(&graph_of(preset_json("01-classic-fill.ass"))).to_string();
    assert_eq!(plugin_graph_problem(valid.as_bytes()), None);
    assert_eq!(
        plugin_graph_problem(b"[]").as_deref(),
        Some("isn\u{2019}t a node-effect graph: the graph is not a JSON object")
    );
}

// parity: NodeCatalogue.EveryNodeHasAValidFieldSchemaAndUniqueId
#[test]
fn every_node_has_a_valid_field_schema_and_unique_id() {
    let from_the_unit: BTreeSet<&str> = [
        "output.emit.start",
        "output.emit.end",
        "output.emit.text",
        "output.build.text",
        "text.join.text",
        "drawings.text.text",
    ]
    .into_iter()
    .collect();
    let mut ids = BTreeSet::new();
    for spec in node_catalogue() {
        assert!(
            ids.insert(spec.id.as_str()),
            "duplicate node id {}",
            spec.id
        );
        let prefix = spec.id.split('.').next().unwrap_or("");
        assert_eq!(prefix, spec.category, "category mismatch on {}", spec.id);
        let schema = node_fields_schema(spec);
        let props = schema
            .get("properties")
            .and_then(|v| v.as_object())
            .unwrap();
        for f in &spec.fields {
            assert!(
                props.contains_key(&f.name),
                "missing schema property {}.{}",
                spec.id,
                f.name
            );
        }
        for input in &spec.inputs {
            let key = format!("{}.{}", spec.id, input.name);
            if !matches!(
                input.port_type,
                PortType::Units | PortType::Tags | PortType::Drawing | PortType::Texture
            ) && !from_the_unit.contains(key.as_str())
            {
                assert!(
                    field_spec(spec, &input.name).is_some(),
                    "{} has no constant field for {}",
                    spec.id,
                    input.name
                );
            }
        }
    }
    assert!(ids.len() >= 20);
}
