use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_hss::EffectKind;
use hikari_hss_session::{
    EffectRefusal, HssBinding, check_effect, convert_to_hss, karaoke_to_blocks, open_hss,
    set_effect,
};
use hikari_node_effects::{
    GraphLines, GraphTarget, NodeEffectOptions, NodeGraph, add_graph, chosen_sources, delete_graph,
    document_graphs, edit_graph, graph_line, line_ref_in, parse_graph, rename_graph,
    run_node_effect,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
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

#[test]
fn a_line_has_a_graph_or_an_effect() {
    let mut document = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
    let lines: Vec<_> = document.lines().cloned().collect();
    let (first, second) = (lines[0].id, lines[1].id);
    set_effect(&mut document, &[first], &EffectKind::Frames, &[]).expect("it has no maker yet");
    let mut graph = graph();
    graph.target = GraphTarget::Lines;
    graph.sources = lines
        .iter()
        .map(|line| line_ref_in(&document, line))
        .collect();
    let chosen = Some(BTreeSet::from([second]));
    assert_eq!(chosen_sources(&document, "Glow", "Sign", &graph), chosen);

    let mut session = DocumentSession::new(document, false);
    add_graph(&mut session, "Glow", "Sign", &graph, None).expect("it adds");
    assert_eq!(
        check_effect(session.document(), &[second], &EffectKind::Layers),
        Err(EffectRefusal::OtherGenerator(second))
    );
}

#[test]
fn a_converted_graph_still_leaves_out_the_line_it_left_out() {
    let mut document = SubtitleDocument::new(
        load_ass(
            b"[Script Info]\nScriptType: v4.00+\n\n\
              [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Sign,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
              [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\\k30\\1c&HFF&}ka{\\k50}ze\n\
              Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,{\\k40}ha{\\k60}na\n",
        )
        .document,
    );
    let mut graph = graph();
    let left_out = document.lines().next().expect("two Lines").clone();
    graph.skip = vec![line_ref_in(&document, &left_out)];
    document.append_lines(&[SharedLine::new(graph_line("Glow", "Sign", &graph))]);

    let converted = convert_to_hss(&document, "ep.ass".as_ref()).expect("it converts");
    document.set_native(Some(converted.native));
    let graphs = GraphLines::of(&document);
    assert_eq!(karaoke_to_blocks(&mut document), 2);
    assert_eq!(graphs.into_blocks(&mut document), 1);

    let reopened = SubtitleDocument::new(open_hss(saved(&document).as_bytes(), None).document);
    assert_eq!(reopened.lines().count(), 2, "the graph is no Line any more");
    let found = document_graphs(&reopened).remove(0);
    let graph = found.graph.expect("it reads");
    let runs_on = chosen_sources(&reopened, &found.name, &found.style, &graph);
    let second = reopened.lines().nth(1).expect("two Lines").id;
    assert_eq!(runs_on, Some(BTreeSet::from([second])));
}

struct Boxes;

impl TextMeasurePort for Boxes {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: text.chars().count() as f64 * style.font_size,
            height: style.font_size,
            ..TextExtents::default()
        })
    }
}

#[test]
fn each_line_tells_its_unit_and_the_nodes_that_multiplied_it() {
    let karaoke = "[karaoke t5w7r2ba] 0:04 0:06\nstyle: Sign\n~ 0 ka\n~ 50 ze\n";
    let file = format!("{FILE}\n{karaoke}");
    let document = SubtitleDocument::new(open_hss(file.as_bytes(), None).document);
    let graph = parse_graph(
        r#"{"format":1,"nodes":[
{"id":"each","type":"units.for_each","fields":{"unit":"char"}},
{"id":"petals","type":"units.repeat","fields":{"count":2}},
{"id":"glow","type":"units.repeat","fields":{"count":3}},
{"id":"out","type":"output.emit"}],"wires":[
{"from":"each.units","to":"petals.units"},{"from":"petals.units","to":"glow.units"},
{"from":"glow.units","to":"out.units"}]}"#,
    )
    .expect("it reads");
    let source = document.lines().last().expect("the karaoke Line").id;
    let options = NodeEffectOptions {
        measure: Some(&Boxes),
        sources: Some(BTreeSet::from([source])),
        wants_places: true,
        ..NodeEffectOptions::default()
    };
    let run = run_node_effect(&document, "Glow", "Sign", &graph, options);
    assert_eq!(
        (run.lines.len(), run.places.len()),
        (24, 24),
        "{:?}",
        run.problems
    );
    let place = &run.places[23];
    assert_eq!(run.lines[23].text, b"e");
    assert_eq!(place.emit, "out");
    assert_eq!(place.units, [("syl", 2), ("char", 2)]);
    assert_eq!(place.unit_text.as_deref(), Some("ze"));
    let loops = [("petals".to_owned(), 2), ("glow".to_owned(), 3)];
    assert_eq!(place.loops, loops);
}
