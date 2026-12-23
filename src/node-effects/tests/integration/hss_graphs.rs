use std::collections::BTreeSet;

use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_hss_session::{HssBinding, open_hss};
use hikari_node_effects::{
    GraphTarget, NodeGraph, add_graph, chosen_sources, delete_graph, document_graphs, edit_graph,
    line_ref_in, parse_graph, rename_graph,
};
use hikari_subtitle::{Line, SharedLine};

const FILE: &str = "HikariSub Source 1
seed: a2b3c4d5
playres: 1920 1080

[style Sign]
font: 60 Arial

@k3m5x2qa 0:01 0:03
style: Sign
> Bakery

@p7d4n2ce 0:01 0:03
style: Sign
> Bakery
";

fn saved(document: &SubtitleDocument) -> String {
    let binding = HssBinding::of(document).expect("a .hss");
    String::from_utf8(binding.encode(document).expect("it saves").bytes).expect("text")
}

fn graph() -> NodeGraph {
    parse_graph(
        r#"{"format":1,"nodes":[{"id":"line","type":"units.for_each","fields":{"unit":"line"}},{"id":"emit","type":"output.emit"}],"wires":[{"from":"line.units","to":"emit.units"}]}"#,
    )
    .expect("it reads")
}

#[test]
fn a_graph_is_a_block_of_the_file_and_each_edit_one_undo_step() {
    let document = open_hss(FILE.as_bytes(), None).document;
    let mut session = DocumentSession::new(SubtitleDocument::new(document), false);
    let before = saved(session.document());

    let line = add_graph(&mut session, "Glow", "Sign", &graph(), None).expect("it adds");
    let added = saved(session.document());
    let mut seeded = graph();
    seeded.seed = 42;
    edit_graph(&mut session, line, &seeded).expect("it edits");
    rename_graph(&mut session, line, "Shine").expect("it renames");
    let renamed = saved(session.document());

    let reopened = SubtitleDocument::new(open_hss(renamed.as_bytes(), None).document);
    let found = document_graphs(&reopened).remove(0);
    assert_eq!(
        (found.name.as_str(), found.style.as_str()),
        ("Shine", "Sign")
    );
    assert_eq!(found.graph.expect("it reads"), seeded);
    assert_eq!(found.line, line, "the block keeps its id");
    assert_eq!(reopened.lines().count(), 2, "a graph is no Line");

    assert!(session.undo() && session.undo());
    assert_eq!(saved(session.document()), added);
    delete_graph(&mut session, line).expect("it deletes");
    assert_eq!(saved(session.document()), before);
}

#[test]
fn a_chosen_line_stays_chosen_when_its_text_changes_and_its_twin_is_not() {
    let mut document = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
    let second = document.lines().nth(1).expect("two Lines").clone();
    let mut graph = graph();
    graph.target = GraphTarget::Lines;
    graph.sources = vec![line_ref_in(&document, &second)];
    let chosen = Some(BTreeSet::from([second.id]));
    assert_eq!(chosen_sources(&document, "Glow", "Sign", &graph), chosen);

    document.replace_line(SharedLine::new(Line {
        text: b"Florist".to_vec(),
        ..(*second).clone()
    }));
    assert_eq!(chosen_sources(&document, "Glow", "Sign", &graph), chosen);
}
