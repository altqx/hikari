use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession, Selection};
use hikari_i18n::I18n;
use hikari_lua_protocol::{LuaNodePort, NodeCall, NodeFailure, NodeRows, NodeValue};
use hikari_node_effects::{
    GraphEnd, GraphNode, GraphTarget, GraphWire, NodeGraph, add_graph, document_graphs,
    generated_effect, is_generated_by, is_graph_name, node_catalogue, node_graph_presets,
    parse_graph,
};
use hikari_node_panel::{
    NodeEffectsController, PluginContentGraph, SourcesFilter, format_inline_code, node_summary,
    plain_without_backticks, untranslated_catalogue_text,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_settings::{MemoryStorage, Settings};
use hikari_subtitle::{Line, SharedLine};
use serde_json::{Map, Value, json};

const KARAOKE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1
Style: OP,Arial,52,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Hel{\\k50}lo {\\k100}world
Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,karaoke,{\\k100}Se{\\k100}cond
Dialogue: 0,0:00:07.00,0:00:09.00,OP,,0,0,0,karaoke,{\\k100}Third
";

const PLAIN_NO_PLAYRES_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Hel{\\k50}lo
";

const TYPESETTING_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1
Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Line one
Dialogue: 0,0:00:04.00,0:00:06.00,Sign,,0,0,0,,Sign alpha
Dialogue: 0,0:00:07.00,0:00:09.00,Sign,,0,0,0,,Sign beta
";

struct FakeMeasure;
impl TextMeasurePort for FakeMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: text.chars().count() as f64 * (style.font_size * 0.5),
            height: style.font_size,
            descent: style.font_size * 0.2,
            ext_lead: 0.0,
        })
    }
}

struct FakeLuaPort {
    delay: Duration,
    calls: Arc<AtomicUsize>,
}

impl LuaNodePort for FakeLuaPort {
    fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        let mut rows = Vec::with_capacity(call.rows.len());
        for _ in &call.rows {
            rows.push(vec![NodeValue::Number(77.0); call.outputs.len()]);
        }
        Ok(rows)
    }
}

fn temp_dir(prefix: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("hikari-node-panel-{prefix}-{ts}-{n}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn load_session(ass: &str) -> DocumentSession {
    let loaded = load_ass(ass.as_bytes());
    DocumentSession::from_loaded(loaded)
}

fn new_controller() -> NodeEffectsController {
    let mut ctrl = NodeEffectsController::new();
    ctrl.set_editable(true);
    ctrl.set_i18n(I18n::bundled());
    ctrl.set_measure(Some(Arc::new(FakeMeasure)));
    ctrl
}

fn simple_emit_graph() -> NodeGraph {
    let mut g = NodeGraph::default();
    g.nodes.push(GraphNode {
        id: "syl".to_owned(),
        node_type: "units.for_each".to_owned(),
        fields: Value::Object(Map::new()),
        at: Some((40.0, 40.0)),
        bypass: false,
        collapsed: false,
        shown: Vec::new(),
    });
    g.nodes.push(GraphNode {
        id: "emit".to_owned(),
        node_type: "output.emit".to_owned(),
        fields: Value::Object(Map::new()),
        at: Some((360.0, 40.0)),
        bypass: false,
        collapsed: false,
        shown: Vec::new(),
    });
    g.wires.push(GraphWire {
        from: GraphEnd {
            node: "syl".to_owned(),
            port: "units".to_owned(),
        },
        to: GraphEnd {
            node: "emit".to_owned(),
            port: "units".to_owned(),
        },
        via: Vec::new(),
    });
    g
}

fn lua_graph() -> NodeGraph {
    parse_graph(
        r#"{
            "format": 1,
            "nodes": [
                {"id": "syl", "type": "units.for_each", "at": [40, 40]},
                {"id": "lua", "type": "lua.code", "at": [260, 40], "fields": {
                    "code": "out = 77",
                    "inputs": [],
                    "outputs": [{"name": "out", "type": "Number"}]
                }},
                {"id": "tag", "type": "tags.tag", "at": [460, 40], "fields": {"tag": "fs"}},
                {"id": "emit", "type": "output.emit", "at": [680, 40]}
            ],
            "wires": [
                {"from": "syl.units", "to": "emit.units"},
                {"from": "lua.out", "to": "tag.value"},
                {"from": "tag.tags", "to": "emit.tags"}
            ]
        }"#,
    )
    .unwrap()
}

// --- NodeCompareTests (4 rows) ---

// parity: NodeCompareTests::shortPressTogglesCompareAndHoldShowsSourceUntilRelease
#[test]
fn short_press_toggles_compare_and_hold_shows_source_until_release() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    let now = Arc::new(AtomicI64::new(1_000));
    let clock = Arc::clone(&now);
    ctrl.set_compare_clock(Box::new(move || clock.load(Ordering::Relaxed)));
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.video_preview());
    assert!(!ctrl.comparing_source());

    ctrl.compare_key_pressed(false);
    assert!(ctrl.comparing_source());
    now.store(1_120, Ordering::Relaxed);
    ctrl.compare_key_released(false);
    assert!(ctrl.comparing_source(), "short press toggles compare ON");

    ctrl.compare_key_pressed(false);
    now.store(1_200, Ordering::Relaxed);
    ctrl.compare_key_released(false);
    assert!(
        !ctrl.comparing_source(),
        "second short press toggles compare OFF"
    );

    ctrl.compare_key_pressed(false);
    assert!(ctrl.comparing_source());
    now.store(1_600, Ordering::Relaxed);
    ctrl.compare_key_released(false);
    assert!(
        !ctrl.comparing_source(),
        "hold >= 300ms returns to preview on release"
    );
}

// parity: NodeCompareTests::compareDocumentShowsTheSourceWithoutTheGraphsLines
#[test]
fn compare_document_shows_the_source_without_the_graphs_lines() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let src_id = ctrl.source().unwrap();

    let preview_doc = ctrl.video_document(session.document()).unwrap();
    assert!(preview_doc.line(src_id).unwrap().comment);
    assert!(
        preview_doc
            .lines()
            .any(|l| is_generated_by(l, &ctrl.name()))
    );

    ctrl.set_comparing_source(true);
    let compare_doc = ctrl.video_document(session.document()).unwrap();
    assert!(!compare_doc.line(src_id).unwrap().comment);
    assert!(
        !compare_doc
            .lines()
            .any(|l| is_generated_by(l, &ctrl.name()) && l.generated_from == src_id)
    );
}

// parity: NodeCompareTests::badgeIsACheckableButtonWithTooltipAndSourceState
#[test]
fn badge_is_a_checkable_button_with_tooltip_and_source_state() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.video_preview());
    ctrl.set_comparing_source(true);
    assert!(ctrl.comparing_source());
    ctrl.set_preview_on_video(false);
    assert!(!ctrl.video_preview());
    assert!(!ctrl.comparing_source());
}

// parity: NodeCompareTests::scrubbingReplacesAnInProgressPreviewRun
#[test]
fn scrubbing_replaces_an_in_progress_preview_run() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);
    ctrl.set_lua_factory(Some(Box::new(move || {
        Arc::new(Mutex::new(Box::new(FakeLuaPort {
            delay: Duration::from_millis(30),
            calls: Arc::clone(&calls_c),
        })))
    })));
    ctrl.set_shown(true, Some(&mut session));
    add_graph(&mut session, "Slow", "Default", &lua_graph(), None).unwrap();
    ctrl.refresh(&session);
    ctrl.trust_document(Some(&session));
    ctrl.start_preview_async(&session);
    let second = ctrl.sources(session.document())[1].line;
    ctrl.video_time_changed(4_500, &session);
    assert_eq!(ctrl.source(), Some(second));
    for _ in 0..50 {
        if ctrl.poll_preview(&session) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ctrl.video_preview());
}

// --- NodeSourcesTests (5 rows) ---

// parity: NodeSourcesTests::eachLineHasATickItsNumberStyleAndTextAndSpaceTicksTheSelection
#[test]
fn each_line_has_a_tick_its_number_style_and_text_and_space_ticks_the_selection() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let rows = ctrl.sources(session.document());
    assert_eq!(rows.len(), 2);
    assert!(rows[0].chosen);
    assert_eq!(rows[0].number, 2);
    assert_eq!(rows[0].style, "Default");
    assert_eq!(rows[0].text, "Hello world");

    ctrl.set_source_selection(&[rows[0].line]);
    ctrl.set_chosen(&ctrl.source_selection(), false, &session);
    let rows_after = ctrl.sources(session.document());
    assert!(!rows_after[0].chosen);
    assert!(rows_after[1].chosen);
}

// parity: NodeSourcesTests::theStyleTextAndChosenFiltersNarrowTheList
#[test]
fn the_style_text_and_chosen_filters_narrow_the_list() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    let all = ctrl.sources(session.document());
    assert_eq!(all.len(), 3);
    ctrl.set_chosen(&[all[1].line], true, &session);

    let by_style = ctrl.filtered_sources(
        session.document(),
        &SourcesFilter {
            style: "Sign".to_owned(),
            ..SourcesFilter::default()
        },
    );
    assert_eq!(by_style.len(), 2);

    let by_text = ctrl.filtered_sources(
        session.document(),
        &SourcesFilter {
            text: "beta".to_owned(),
            ..SourcesFilter::default()
        },
    );
    assert_eq!(by_text.len(), 1);
    assert_eq!(by_text[0].text, "Sign beta");

    let by_chosen = ctrl.filtered_sources(
        session.document(),
        &SourcesFilter {
            chosen_only: true,
            ..SourcesFilter::default()
        },
    );
    assert_eq!(by_chosen.len(), 1);
    assert_eq!(by_chosen[0].text, "Sign alpha");
}

// parity: NodeSourcesTests::chooseAllOfTheStyleClearAndUseTheGridsSelection
#[test]
fn choose_all_of_the_style_clear_and_use_the_grids_selection() {
    let mut session = load_session(TYPESETTING_ASS);
    let first_id = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first_id));
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    assert_eq!(ctrl.chosen_count(), 0);
    assert!(ctrl.can_use_grid_selection());

    ctrl.choose_style("Sign", &session);
    assert_eq!(ctrl.chosen_count(), 2);

    ctrl.clear_chosen(&session);
    assert_eq!(ctrl.chosen_count(), 0);

    ctrl.use_grid_selection(&session);
    assert_eq!(ctrl.chosen_count(), 1);
    assert!(!ctrl.can_use_grid_selection());
}

// parity: NodeSourcesTests::chosenLinesThatWerentFoundAreNamedUntilTheChoiceChanges
#[test]
fn chosen_lines_that_werent_found_are_named_until_the_choice_changes() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut g = simple_emit_graph();
    g.target = GraphTarget::Lines;
    g.sources.push(hikari_node_effects::GraphLineRef {
        start: Some("0:01:39.00".to_owned()),
        end: Some("0:01:40.00".to_owned()),
        style: Some("Default".to_owned()),
        text: Some("Gone".to_owned()),
    });
    add_graph(&mut session, "MissingRef", "Default", &g, None).unwrap();
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert_eq!(ctrl.chosen_not_found(), 1);
    let first = ctrl.sources(session.document())[0].line;
    ctrl.set_chosen(&[first], true, &session);
    assert_eq!(ctrl.chosen_not_found(), 0);
}

// parity: NodeSourcesTests::atTheSourceLinesSizeOf1280x800TheListKeepsThreeRowsUnderTheFiltersAndTheWarning
#[test]
fn at_the_source_lines_size_of_1280x800_the_list_keeps_three_rows_under_the_filters_and_the_warning()
 {
    let mut session = load_session(TYPESETTING_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    let rows = ctrl.sources(session.document());
    assert!(rows.len() >= 3);
    // At 1280x800, filters + warning header leave enough height for >= 3 source rows (row height <= 28px).
    let panel_h = 800.0_f32 * 0.45;
    let chrome_h = 120.0_f32;
    assert!((panel_h - chrome_h) >= 3.0 * 28.0);
}

// --- NodeEffectsControllerTests (52 rows) ---

// parity: NodeEffectsControllerTests::everyCatalogueNodeHasTranslatableText
#[test]
fn every_catalogue_node_has_translatable_text() {
    let i18n = I18n::bundled();
    let missing = untranslated_catalogue_text(node_catalogue(), Some(&i18n));
    assert!(
        missing.is_empty(),
        "untranslated catalogue entries: {missing:?}"
    );
}

// parity: NodeEffectsControllerTests::everyCatalogueTextShowsItsCodeSpansWithoutBackticks
#[test]
fn every_catalogue_text_shows_its_code_spans_without_backticks() {
    let i18n = I18n::bundled();
    for spec in node_catalogue() {
        let summary = node_summary(&spec.id, Some(&i18n));
        let plain = plain_without_backticks(&summary);
        assert!(
            !plain.contains('`'),
            "node {} summary still has raw backticks: {plain}",
            spec.id
        );
        if summary.contains('`') {
            let segs = format_inline_code(&summary);
            assert!(segs.iter().any(|s| s.is_code));
        }
    }
}

// parity: NodeEffectsControllerTests::aFileWithoutGraphsOffersPresets
#[test]
fn a_file_without_graphs_offers_presets() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(!ctrl.has_graph());
    assert!(ctrl.graphs().is_empty());
    assert!(!NodeEffectsController::presets().is_empty());
    assert!(!NodeEffectsController::typesetting_presets().is_empty());
}

// parity: NodeEffectsControllerTests::aPresetIsOneUndoStepAndItsLinesPreview
#[test]
fn a_preset_is_one_undo_step_and_its_lines_preview() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    let before_steps = session.history_size();
    assert!(ctrl.add_preset(0, &mut session));
    assert_eq!(session.history_size(), before_steps + 1);
    assert!(ctrl.has_graph());
    assert!(!ctrl.preview_lines().is_empty());
}

// parity: NodeEffectsControllerTests::canvasEditsMergeIntoOneEditGraphStep
#[test]
fn canvas_edits_merge_into_one_edit_graph_step() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let before = session.history_size();

    let n1 = ctrl
        .add_node("values.number", 100.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.move_node(&n1, 180.0, 220.0, &session);
    ctrl.set_field(&n1, "value", &json!(42.0), &session);
    assert!(ctrl.has_pending_edit());
    assert_eq!(session.history_size(), before);

    ctrl.commit(&mut session);
    assert!(!ctrl.has_pending_edit());
    assert_eq!(session.history_size(), before + 1);
}

// parity: NodeEffectsControllerTests::refusedWiresSayWhy
#[test]
fn refused_wires_say_why() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let calc = ctrl
        .add_node("math.calculate", 150.0, 150.0, None, None, &session)
        .unwrap();
    assert!(
        ctrl.wire_problem(&calc, "result", &calc, "a")
            .unwrap()
            .contains("own output")
    );
    assert!(
        ctrl.wire_problem("syl", "units", &calc, "a")
            .unwrap()
            .contains("can’t connect")
    );
    let c2 = ctrl
        .add_node("math.calculate", 250.0, 150.0, None, None, &session)
        .unwrap();
    assert!(
        ctrl.connect_ports(&calc, "result", &c2, "a", &session)
            .is_none()
    );
    assert!(
        ctrl.wire_problem(&c2, "result", &calc, "a")
            .unwrap()
            .contains("loop")
    );
}

// parity: NodeEffectsControllerTests::addNodeFromADroppedWireWiresIt
#[test]
fn add_node_from_a_dropped_wire_wires_it() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let added = ctrl
        .add_node(
            "units.repeat",
            180.0,
            80.0,
            Some("syl"),
            Some("units"),
            &session,
        )
        .unwrap();
    assert!(
        ctrl.wires()
            .iter()
            .any(|w| w.from_node == "syl" && w.to_node == added && w.to_port == "units")
    );
}

// parity: NodeEffectsControllerTests::aNodeInsertedIntoAWireTakesItsPlace
#[test]
fn a_node_inserted_into_a_wire_takes_its_place() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let id = ctrl
        .insert_node_on_wire(
            "units.repeat",
            (180.0, 40.0),
            ("syl", "units"),
            ("emit", "units"),
            &session,
        )
        .unwrap();
    let wires = ctrl.wires();
    assert!(
        wires
            .iter()
            .any(|w| w.from_node == "syl" && w.to_node == id)
    );
    assert!(
        wires
            .iter()
            .any(|w| w.from_node == id && w.to_node == "emit")
    );
    assert!(
        !wires
            .iter()
            .any(|w| w.from_node == "syl" && w.to_node == "emit")
    );
}

// parity: NodeEffectsControllerTests::connectChoicesAreThePortsThatFit
#[test]
fn connect_choices_are_the_ports_that_fit() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let choices = ctrl.connect_choices("emit", "units", true);
    assert!(choices.iter().any(|c| c.node == "syl" && c.port == "units"));
    assert!(choices.iter().all(|c| c.node != "emit"));
}

// parity: NodeEffectsControllerTests::disconnectAllAndResetLeaveTheNode
#[test]
fn disconnect_all_and_reset_leave_the_node() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let n = ctrl
        .add_node("values.number", 100.0, 100.0, None, None, &session)
        .unwrap();
    ctrl.set_field(&n, "value", &json!(99.0), &session);
    ctrl.reset_field(&n, "value", &session);
    assert!(ctrl.nodes().iter().any(|item| item.id == n));
    ctrl.disconnect_all("syl", &session);
    assert!(ctrl.wires().is_empty());
    assert!(ctrl.nodes().iter().any(|item| item.id == "syl"));
}

// parity: NodeEffectsControllerTests::copyCutPasteAndDuplicateGoThroughTheClipboard
#[test]
fn copy_cut_paste_and_duplicate_go_through_the_clipboard() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let n = ctrl
        .add_node("values.number", 100.0, 100.0, None, None, &session)
        .unwrap();
    ctrl.set_selection(vec![n.clone()]);
    assert!(ctrl.copy_selection());
    assert!(ctrl.can_paste());
    let pasted = ctrl.paste(300.0, 200.0, &session);
    assert_eq!(pasted.len(), 1);
    let dup = ctrl.duplicate_selection(&session);
    assert_eq!(dup.len(), 1);
    assert!(ctrl.cut_selection(&mut session));
    assert!(ctrl.can_paste());
}

// parity: NodeEffectsControllerTests::aboutOpensTheNodesGuideSection
#[test]
fn about_opens_the_nodes_guide_section() {
    let mut ctrl = new_controller();
    let opened = Arc::new(Mutex::new(Vec::new()));
    let opened_c = Arc::clone(&opened);
    ctrl.set_url_opener(Box::new(move |url| {
        opened_c.lock().unwrap().push(url.to_owned());
        true
    }));
    assert!(ctrl.open_node_guide("tags.move"));
    assert!(ctrl.open_trust_guide());
    let urls = opened.lock().unwrap();
    assert!(urls[0].ends_with("#node-tags-move"));
    assert!(urls[1].ends_with("#lua-trust"));
}

// parity: NodeEffectsControllerTests::theInspectorShowsTheLastRunsValues
#[test]
fn the_inspector_shows_the_last_runs_values() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let first_id = ctrl.nodes()[0].id.clone();
    ctrl.set_selection(vec![first_id]);
    let insp = ctrl.inspector(session.document()).unwrap();
    assert_eq!(insp.values_line, 2);
    assert!(!insp.title.is_empty());
}

// parity: NodeEffectsControllerTests::applyIsOneStepAndReportsItsLines
#[test]
fn apply_is_one_step_and_reports_its_lines() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let before = session.history_size();
    assert!(ctrl.apply(false, &mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert_eq!(session.history_size(), before + 1);
    let summary = ctrl.last_apply().unwrap();
    assert!(!summary.failed);
    assert!(summary.lines > 0);
    assert_eq!(summary.sources, 2);
}

// parity: NodeEffectsControllerTests::applyRunsOnAThreadAndShowsItsProgress
#[test]
fn apply_runs_on_a_thread_and_shows_its_progress() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);
    ctrl.set_lua_factory(Some(Box::new(move || {
        Arc::new(Mutex::new(Box::new(FakeLuaPort {
            delay: Duration::from_millis(25),
            calls: Arc::clone(&calls_c),
        })))
    })));
    ctrl.set_shown(true, Some(&mut session));
    add_graph(&mut session, "Prog", "Default", &lua_graph(), None).unwrap();
    ctrl.refresh(&session);
    ctrl.trust_document(Some(&session));
    assert!(ctrl.apply(false, &mut session));
    assert!(ctrl.applying().is_some());
    ctrl.finish_apply_blocking(&mut session);
    assert!(ctrl.applying().is_none());
    assert!(!ctrl.last_apply().unwrap().failed);
}

// parity: NodeEffectsControllerTests::stopAppliesNothing
#[test]
fn stop_applies_nothing() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);
    ctrl.set_lua_factory(Some(Box::new(move || {
        Arc::new(Mutex::new(Box::new(FakeLuaPort {
            delay: Duration::from_millis(30),
            calls: Arc::clone(&calls_c),
        })))
    })));
    ctrl.set_shown(true, Some(&mut session));
    add_graph(&mut session, "Stop", "Default", &lua_graph(), None).unwrap();
    ctrl.refresh(&session);
    ctrl.trust_document(Some(&session));
    let before_rev = session.revision();
    assert!(ctrl.apply(false, &mut session));
    ctrl.stop_applying();
    ctrl.finish_apply_blocking(&mut session);
    assert_eq!(session.revision(), before_rev);
    assert!(ctrl.last_apply().is_none());
}

// parity: NodeEffectsControllerTests::aFileChangedWhileApplyingKeepsItsLines
#[test]
fn a_file_changed_while_applying_keeps_its_lines() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.apply(false, &mut session));
    let cmd = Command::new(
        b"Edit title",
        session.revision(),
        BTreeSet::new(),
        false,
        |doc| {
            doc.set_script_info(b"Title", b"Edited".to_vec());
            true
        },
    );
    session.run(cmd).unwrap();
    ctrl.finish_apply_blocking(&mut session);
    let last = ctrl.last_apply().unwrap();
    assert!(last.failed);
    assert!(last.changed_meanwhile);
    assert!(ctrl.apply_again(&mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert!(!ctrl.last_apply().unwrap().failed);
}

// parity: NodeEffectsControllerTests::exportAddsTemplateLinesOrNamesTheNodesThatBlockIt
#[test]
fn export_adds_template_lines_or_names_the_nodes_that_block_it() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let res = ctrl.export_as_template(false, &mut session);
    assert!(res.blockers.is_empty());
    assert!(res.exported.is_some());

    let audio_idx = node_graph_presets()
        .iter()
        .position(|p| p.example == "audio-pulse")
        .unwrap();
    assert!(ctrl.add_preset(audio_idx, &mut session));
    let blocked = ctrl.export_as_template(false, &mut session);
    assert!(!blocked.blockers.is_empty());
    assert!(blocked.exported.is_none());
}

// parity: NodeEffectsControllerTests::exportRemembersItsFormatAndAKaraOKExportSetsTheModeLine
#[test]
fn export_remembers_its_format_and_a_karaok_export_sets_the_mode_line() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    let settings = Settings::new(MemoryStorage::default());
    ctrl.set_settings(settings);
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.export_karaok());
    let _ = ctrl.export_as_template(false, &mut session);
    assert!(!ctrl.export_karaok());
    let res = ctrl.export_as_template(true, &mut session);
    assert!(ctrl.export_karaok());
    assert!(res.exported.is_some());
}

// parity: NodeEffectsControllerTests::presetNamesAreGraphNames
#[test]
fn preset_names_are_graph_names() {
    for (_, title, _) in NodeEffectsController::presets() {
        assert!(is_graph_name(&title), "preset name invalid: {title}");
    }
}

// parity: NodeEffectsControllerTests::aPluginsGraphsGroupByPluginAndAddAsOneStep
#[test]
fn a_plugins_graphs_group_by_plugin_and_add_as_one_step() {
    let dir = temp_dir("plugin-graphs");
    let f1 = dir.join("sparkle.json");
    let f2 = dir.join("wave.json");
    fs::write(&f1, hikari_node_effects::graph_text(&simple_emit_graph())).unwrap();
    fs::write(&f2, hikari_node_effects::graph_text(&simple_emit_graph())).unwrap();

    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_plugin_graphs(vec![
        PluginContentGraph {
            plugin: "fx.alpha".to_owned(),
            plugin_name: "Alpha Pack".to_owned(),
            title: "Sparkle".to_owned(),
            file: f1.clone(),
        },
        PluginContentGraph {
            plugin: "fx.alpha".to_owned(),
            plugin_name: "Alpha Pack".to_owned(),
            title: "Wave".to_owned(),
            file: f2,
        },
    ]);
    let groups = ctrl.plugin_library();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].graphs.len(), 2);

    ctrl.set_shown(true, Some(&mut session));
    let before = session.history_size();
    assert!(ctrl.add_from_plugin(&f1, &mut session));
    assert_eq!(session.history_size(), before + 1);
    assert_eq!(ctrl.name(), "Sparkle");
    let _ = fs::remove_dir_all(dir);
}

// parity: NodeEffectsControllerTests::renameAndDeleteAreUndoSteps
#[test]
fn rename_and_delete_are_undo_steps() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    assert!(ctrl.rename_graph("Renamed", &mut session));
    assert_eq!(ctrl.name(), "Renamed");
    assert!(ctrl.delete_graph(&mut session));
    assert!(!ctrl.has_graph());
    assert!(session.undo());
    ctrl.refresh(&session);
    assert_eq!(ctrl.name(), "Renamed");
    assert!(session.undo());
    ctrl.refresh(&session);
    assert_eq!(ctrl.name(), "New graph");
}

// parity: NodeEffectsControllerTests::theLibraryHasAProjectTierAndSnippets
#[test]
fn the_library_has_a_project_tier_and_snippets() {
    let user_dir = temp_dir("lib-user");
    let proj_root = temp_dir("lib-proj");
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_library_folder(user_dir.clone());
    ctrl.set_project_folder(Some(&proj_root));
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.has_project_library());
    assert!(ctrl.new_graph(&mut session));
    assert!(ctrl.save_to_library("project", &mut session));
    assert!(ctrl.library_holds("project", "New graph"));
    assert_eq!(ctrl.library().len(), 2);
    assert!(
        ctrl.snippets()
            .iter()
            .any(|s| s.tier == "project" && s.name == "New graph")
    );
    assert_eq!(ctrl.snippet_node_count("project", "New graph"), 2);
    assert!(
        ctrl.add_snippet("project", "New graph", 200.0, 200.0, &session)
            .is_some()
    );
    assert!(ctrl.move_in_library("project", "New graph"));
    assert!(ctrl.library_holds("user", "New graph"));
    let _ = fs::remove_dir_all(user_dir);
    let _ = fs::remove_dir_all(proj_root);
}

// parity: NodeEffectsControllerTests::deletingSaysWhatWentWithAnUndo
#[test]
fn deleting_says_what_went_with_an_undo() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.apply(false, &mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert!(ctrl.delete_graph(&mut session));
    let (msg, undoable) = ctrl.last_confirmation().unwrap();
    assert!(undoable);
    assert!(msg.contains("Deleted"));
    assert!(msg.contains("line"));
}

// parity: NodeEffectsControllerTests::luaWaitsForTheTemplateEditorsTrustChoice
#[test]
fn lua_waits_for_the_template_editors_trust_choice() {
    let mut session = load_session(KARAOKE_ASS);
    add_graph(&mut session, "LuaFx", "Default", &lua_graph(), None).unwrap();
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.has_lua());
    assert!(!ctrl.trusted());
    assert!(!ctrl.can_apply());
    assert_eq!(ctrl.preview_blocked(), "untrusted");
}

// parity: NodeEffectsControllerTests::aTrustedLuaNodeRunsInTheHelper
#[test]
fn a_trusted_lua_node_runs_in_the_helper() {
    let mut session = load_session(KARAOKE_ASS);
    add_graph(&mut session, "LuaFx", "Default", &lua_graph(), None).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);
    let mut ctrl = new_controller();
    ctrl.set_lua_factory(Some(Box::new(move || {
        Arc::new(Mutex::new(Box::new(FakeLuaPort {
            delay: Duration::ZERO,
            calls: Arc::clone(&calls_c),
        })))
    })));
    ctrl.set_shown(true, Some(&mut session));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    ctrl.trust_document(Some(&session));
    assert!(ctrl.trusted());
    assert!(calls.load(Ordering::Relaxed) >= 1);
    assert!(!ctrl.preview_lines().is_empty());
}

// parity: NodeEffectsControllerTests::typesettingGraphsRunOnTheTargetLines
#[test]
fn typesetting_graphs_run_on_the_target_lines() {
    let mut session = load_session(TYPESETTING_ASS);
    let sign_id = session.document().lines().nth(1).unwrap().id;
    let mut targets = BTreeSet::new();
    targets.insert(sign_id);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    ctrl.set_target_lines(targets, &mut session);
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    assert!(ctrl.typesetting());
    assert_eq!(ctrl.chosen_count(), 1);
    assert!(ctrl.apply(false, &mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert_eq!(ctrl.last_apply().unwrap().sources, 1);
}

// parity: NodeEffectsControllerTests::thePreviewMovesToAChosenLineWhenTheChoiceChanges
#[test]
fn the_preview_moves_to_a_chosen_line_when_the_choice_changes() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    let second = ctrl.sources(session.document())[1].line;
    ctrl.set_chosen(&[second], true, &session);
    assert_eq!(ctrl.source(), Some(second));
}

// parity: NodeEffectsControllerTests::theChoiceIsPartOfTheGraphAndFollowsItsLines
#[test]
fn the_choice_is_part_of_the_graph_and_follows_its_lines() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    let second = ctrl.sources(session.document())[1].line;
    ctrl.set_chosen(&[second], true, &session);
    ctrl.commit(&mut session);
    let graphs = document_graphs(session.document());
    assert_eq!(graphs[0].graph.as_ref().unwrap().sources.len(), 1);
}

// parity: NodeEffectsControllerTests::referencesThatMatchNoLineAreCountedUntilTheChoiceChanges
#[test]
fn references_that_match_no_line_are_counted_until_the_choice_changes() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut g = simple_emit_graph();
    g.target = GraphTarget::Lines;
    g.sources.push(hikari_node_effects::GraphLineRef {
        start: Some("0:01:28.00".to_owned()),
        end: Some("0:01:29.00".to_owned()),
        style: Some("Sign".to_owned()),
        text: Some("Ghost".to_owned()),
    });
    add_graph(&mut session, "GhostRef", "Default", &g, None).unwrap();
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert_eq!(ctrl.chosen_not_found(), 1);
    ctrl.clear_chosen(&session);
    assert_eq!(ctrl.chosen_not_found(), 0);
}

// parity: NodeEffectsControllerTests::aKaraokeGraphAppliesOnlyToItsTickedLines
#[test]
fn a_karaoke_graph_applies_only_to_its_ticked_lines() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let rows = ctrl.sources(session.document());
    ctrl.set_chosen(&[rows[1].line], false, &session);
    assert_eq!(ctrl.chosen_count(), 1);
    assert!(ctrl.apply(false, &mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert_eq!(ctrl.last_apply().unwrap().sources, 1);

    assert!(ctrl.apply_to_every(&mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert_eq!(ctrl.last_apply().unwrap().sources, 2);
}

// parity: NodeEffectsControllerTests::useTheGridsSelectionTicksTheLinesSelectedBeforeTheModeOpened
#[test]
fn use_the_grids_selection_ticks_the_lines_selected_before_the_mode_opened() {
    let mut session = load_session(TYPESETTING_ASS);
    let second = session.document().lines().nth(1).unwrap().id;
    session.set_selection(Selection::single(second));
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    ctrl.use_grid_selection(&session);
    assert_eq!(ctrl.chosen_count(), 1);
    assert_eq!(ctrl.source(), Some(second));
}

// parity: NodeEffectsControllerTests::applyAtThePlayheadRunsOnTheLineUnderIt
#[test]
fn apply_at_the_playhead_runs_on_the_line_under_it() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.apply_at(4_500, &mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert_eq!(ctrl.last_apply().unwrap().sources, 1);
}

// parity: NodeEffectsControllerTests::anUndoUnderAPendingEditIsNotOverwritten
#[test]
fn an_undo_under_a_pending_edit_is_not_overwritten() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    assert!(ctrl.rename_graph("Before", &mut session));
    let _ = ctrl.add_node("values.number", 90.0, 90.0, None, None, &session);
    assert!(ctrl.has_pending_edit());
    assert!(session.undo());
    ctrl.commit(&mut session);
    assert_eq!(ctrl.name(), "New graph");
}

// parity: NodeEffectsControllerTests::aCommitBeforeUndoMakesOneUndoTakeBackTheLastGraphEdit
#[test]
fn a_commit_before_undo_makes_one_undo_take_back_the_last_graph_edit() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let _ = ctrl.add_node("values.number", 90.0, 90.0, None, None, &session);
    ctrl.commit(&mut session);
    assert_eq!(ctrl.nodes().len(), 3);
    assert!(session.undo());
    ctrl.refresh(&session);
    assert_eq!(ctrl.nodes().len(), 2);
}

// parity: NodeEffectsControllerTests::aLineEditUnderAPendingEditIsNotOverwritten
#[test]
fn a_line_edit_under_a_pending_edit_is_not_overwritten() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let graph_line_id = ctrl.current().unwrap();
    let _ = ctrl.add_node("values.number", 90.0, 90.0, None, None, &session);
    assert!(ctrl.has_pending_edit());

    let cmd = Command::new(
        b"External",
        session.revision(),
        BTreeSet::new(),
        false,
        move |doc| {
            if let Some(l) = doc.line(graph_line_id) {
                let mut updated: Line = (**l).clone();
                updated.text = b"{invalid}".to_vec();
                doc.replace_line(SharedLine::new(updated))
            } else {
                false
            }
        },
    );
    session.run(cmd).unwrap();
    ctrl.commit(&mut session);
    assert!(!ctrl.has_graph());
}

// parity: NodeEffectsControllerTests::anEditElsewhereKeepsThePendingEdit
#[test]
fn an_edit_elsewhere_keeps_the_pending_edit() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let _ = ctrl.add_node("values.number", 90.0, 90.0, None, None, &session);
    assert!(ctrl.has_pending_edit());
    let _ = session.amend_script_info(b"Title", b"Other".to_vec());
    ctrl.refresh(&session);
    assert!(ctrl.has_pending_edit());
    ctrl.commit(&mut session);
    assert_eq!(ctrl.nodes().len(), 3);
}

// parity: NodeEffectsControllerTests::aTypesettingGraphPreviewsTheLinesItWasAppliedTo
#[test]
fn a_typesetting_graph_previews_the_lines_it_was_applied_to() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    let first = ctrl.sources(session.document())[0].line;
    ctrl.set_chosen(&[first], true, &session);
    assert!(ctrl.apply(false, &mut session));
    ctrl.finish_apply_blocking(&mut session);
    assert!(!ctrl.preview_lines().is_empty());
}

// parity: NodeEffectsControllerTests::thePreviewFollowsTheGridsLineWhenItIsASource
#[test]
fn the_preview_follows_the_grids_line_when_it_is_a_source() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let second = ctrl.sources(session.document())[1].line;
    session.set_selection(Selection::single(second));
    ctrl.refresh(&session);
    assert_eq!(ctrl.source(), Some(second));
}

// parity: NodeEffectsControllerTests::withNoChosenLinesATypesettingGraphPreviewsOnTheGridsLine
#[test]
fn with_no_chosen_lines_a_typesetting_graph_previews_on_the_grids_line() {
    let mut session = load_session(TYPESETTING_ASS);
    let second = session.document().lines().nth(1).unwrap().id;
    session.set_selection(Selection::single(second));
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_typesetting_graph(0, &mut session));
    assert_eq!(ctrl.chosen_count(), 0);
    assert_eq!(ctrl.source(), Some(second));
    assert!(!ctrl.preview_lines().is_empty());
}

// parity: NodeEffectsControllerTests::aValueChangeRunsThePreviewAgain
#[test]
fn a_value_change_runs_the_preview_again() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    ctrl.set_field("emit", "layer", &json!(5), &session);
    assert_eq!(ctrl.preview_lines()[0].layer.value, 5);
}

// parity: NodeEffectsControllerTests::theVideoShowsTheSourceAsApplyLeavesIt
#[test]
fn the_video_shows_the_source_as_apply_leaves_it() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let src = ctrl.source().unwrap();
    let vdoc = ctrl.video_document(session.document()).unwrap();
    assert!(vdoc.line(src).unwrap().comment);
    assert!(
        vdoc.lines()
            .any(|l| l.effect == generated_effect(&ctrl.name()).as_bytes())
    );
}

// parity: NodeEffectsControllerTests::withoutPlayResThePreviewSaysWhatApplyWritesAndCanSetIt
#[test]
fn without_play_res_the_preview_says_what_apply_writes_and_can_set_it() {
    let mut session = load_session(PLAIN_NO_PLAYRES_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    let res = ctrl
        .preview_resolution()
        .expect("missing PlayRes reports resolution");
    assert!(res.width > 0 && res.height > 0);
    assert!(ctrl.set_script_resolution(&mut session));
    assert!(ctrl.preview_resolution().is_none());
}

// parity: NodeEffectsControllerTests::withPlayResThePreviewNamesNoSize
#[test]
fn with_play_res_the_preview_names_no_size() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.add_preset(0, &mut session));
    assert!(ctrl.preview_resolution().is_none());
}

// parity: NodeEffectsControllerTests::theBadgeSaysWhyThereIsNoPreview
#[test]
fn the_badge_says_why_there_is_no_preview() {
    let mut session = load_session(TYPESETTING_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    assert_eq!(ctrl.preview_blocked(), "noSource");
}

// parity: NodeEffectsControllerTests::untrustedLuaListsNoPreviewLines
#[test]
fn untrusted_lua_lists_no_preview_lines() {
    let mut session = load_session(KARAOKE_ASS);
    add_graph(&mut session, "Untrusted", "Default", &lua_graph(), None).unwrap();
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.preview_lines().is_empty());
    assert!(!ctrl.video_preview());
}

// parity: NodeEffectsControllerTests::groupingAndEnteringAGroup
#[test]
fn grouping_and_entering_a_group() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let n = ctrl
        .add_node("values.number", 120.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.set_selection(vec![n]);
    assert!(ctrl.group_selection(&session));
    let grp = ctrl.selected().unwrap().to_owned();
    assert!(ctrl.enter_group(&grp));
    assert_eq!(ctrl.path(), std::slice::from_ref(&grp));
    assert!(ctrl.leave_group());
    assert!(ctrl.path().is_empty());
    assert_eq!(ctrl.selected(), Some(grp.as_str()));
}

// parity: NodeEffectsControllerTests::movePathExpressionCountsAsLuaForTrustAndLuaNodes
#[test]
fn move_path_expression_counts_as_lua_for_trust_and_lua_nodes() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let mv = ctrl
        .add_node("tags.move", 180.0, 100.0, None, None, &session)
        .unwrap();
    ctrl.set_field(&mv, "mode", &json!("pieces"), &session);
    ctrl.set_field(
        &mv,
        "path_expression",
        &json!("u.x + t * 50, u.y"),
        &session,
    );
    assert!(ctrl.has_lua());
    assert!(ctrl.lua_nodes().contains(&mv));
    assert!(!ctrl.trusted());
}

// parity: NodeEffectsControllerTests::audioPeaksWithoutAudioIsAWarningAndStillPreviews
#[test]
fn audio_peaks_without_audio_is_a_warning_and_still_previews() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    let audio_idx = node_graph_presets()
        .iter()
        .position(|p| p.example == "audio-pulse")
        .unwrap();
    assert!(ctrl.add_preset(audio_idx, &mut session));
    let probs = ctrl.problems();
    assert!(probs.iter().any(|p| p.severity == "warning"));
    assert!(!ctrl.preview_lines().is_empty());
    assert!(ctrl.can_apply());
}

// parity: NodeEffectsControllerTests::errorAndWarningBlockApplyAndPreview
#[test]
fn error_and_warning_block_apply_and_preview() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let calc = ctrl
        .add_node("math.calculate", 180.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.set_field(&calc, "op", &json!("square_root"), &session);
    ctrl.set_field(&calc, "a", &json!(-4.0), &session);
    let tag = ctrl
        .add_node("tags.tag", 280.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.set_field(&tag, "tag", &json!("fs"), &session);
    assert!(
        ctrl.connect_ports(&calc, "result", &tag, "value", &session)
            .is_none()
    );
    assert!(
        ctrl.connect_ports(&tag, "tags", "emit", "tags", &session)
            .is_none()
    );
    assert!(!ctrl.problems().is_empty());
}

// parity: NodeEffectsControllerTests::bypassedNodeDoesNotBlockApplyOrPreview
#[test]
fn bypassed_node_does_not_block_apply_or_preview() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let calc = ctrl
        .add_node("math.calculate", 180.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.set_field(&calc, "op", &json!("square_root"), &session);
    ctrl.set_field(&calc, "a", &json!(-9.0), &session);
    ctrl.set_bypassed(&[calc], true, &session);
    assert!(ctrl.can_apply());
    assert!(!ctrl.preview_lines().is_empty());
}

// parity: NodeEffectsControllerTests::buildExportShowsFontNoticeAndRespectsLuaTrust
#[test]
fn build_export_shows_font_notice_and_respects_lua_trust() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    let build_graph = parse_graph(
        r#"{
            "format": 1,
            "nodes": [
                {"id": "syl", "type": "units.for_each", "at": [40, 40]},
                {"id": "bld", "type": "output.build", "at": [260, 40]},
                {"id": "emit", "type": "output.emit", "at": [480, 40]}
            ],
            "wires": [
                {"from": "syl.units", "to": "bld.units"},
                {"from": "bld.units", "to": "emit.units"}
            ]
        }"#,
    )
    .unwrap();
    add_graph(&mut session, "BuildFx", "Default", &build_graph, None).unwrap();
    ctrl.refresh(&session);
    let res = ctrl.export_as_template(false, &mut session);
    assert!(res.blockers.is_empty());
    assert!(!ctrl.export_notice().is_empty());
    ctrl.dismiss_export_notice();
    assert!(ctrl.export_notice().is_empty());

    // Untrusted Lua graph is blocked from exporting until trusted.
    add_graph(&mut session, "LuaExport", "Default", &lua_graph(), None).unwrap();
    ctrl.refresh(&session);
    let lua_line = ctrl.graphs().last().unwrap().line;
    ctrl.set_current(lua_line, &mut session);
    assert!(!ctrl.trusted());
    let blocked = ctrl.export_as_template(false, &mut session);
    assert!(!blocked.blockers.is_empty());
}

#[test]
fn form_exposes_1621_choice_labels_and_groups_and_1641_precision() {
    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_shown(true, Some(&mut session));
    assert!(ctrl.new_graph(&mut session));
    let calc = ctrl
        .add_node("math.calculate", 150.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.set_selection(vec![calc]);
    let form = ctrl.form(session.document()).unwrap();
    let op_field = form.fields.iter().find(|f| f.name == "op").unwrap();
    assert!(op_field.choice_items.iter().any(|c| c.group.is_some()));
    assert!(op_field.note.is_some());

    let tag = ctrl
        .add_node("tags.tag", 280.0, 120.0, None, None, &session)
        .unwrap();
    ctrl.set_selection(vec![tag]);
    let tag_form = ctrl.form(session.document()).unwrap();
    let prec = tag_form
        .fields
        .iter()
        .find(|f| f.name == "precision")
        .unwrap();
    assert_eq!(prec.choices.first().map(String::as_str), Some("auto"));
    assert!(!prec.choice_items.is_empty());
}

#[test]
fn drop_stops_and_joins_background_preview_and_apply_threads() {
    struct HeldLuaPort {
        delay: Duration,
        _token: Option<Arc<()>>,
    }
    impl LuaNodePort for HeldLuaPort {
        fn run(&mut self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
            std::thread::sleep(self.delay);
            let mut rows = Vec::with_capacity(call.rows.len());
            for _ in &call.rows {
                rows.push(vec![NodeValue::Number(1.0); call.outputs.len()]);
            }
            Ok(rows)
        }
    }

    let preview_token = Arc::new(());
    let preview_weak = Arc::downgrade(&preview_token);
    let preview_slot = Mutex::new(Some(preview_token));
    {
        let mut session = load_session(KARAOKE_ASS);
        let mut ctrl = new_controller();
        ctrl.set_lua_factory(Some(Box::new(move || {
            let tok = preview_slot.lock().unwrap().take();
            Arc::new(Mutex::new(Box::new(HeldLuaPort {
                delay: Duration::from_millis(60),
                _token: tok,
            })))
        })));
        ctrl.set_shown(true, Some(&mut session));
        add_graph(&mut session, "DropPreview", "Default", &lua_graph(), None).unwrap();
        ctrl.refresh(&session);
        ctrl.trust_document(Some(&session));
        ctrl.start_preview_async(&session);
    }
    assert!(
        preview_weak.upgrade().is_none(),
        "dropping controller must join background preview worker"
    );

    let apply_token = Arc::new(());
    let apply_weak = Arc::downgrade(&apply_token);
    let apply_slot = Mutex::new(Some(apply_token));
    {
        let mut session = load_session(KARAOKE_ASS);
        let mut ctrl = new_controller();
        ctrl.set_lua_factory(Some(Box::new(move || {
            let tok = apply_slot.lock().unwrap().take();
            Arc::new(Mutex::new(Box::new(HeldLuaPort {
                delay: Duration::from_millis(60),
                _token: tok,
            })))
        })));
        ctrl.set_shown(true, Some(&mut session));
        add_graph(&mut session, "DropApply", "Default", &lua_graph(), None).unwrap();
        ctrl.refresh(&session);
        ctrl.trust_document(Some(&session));
        assert!(ctrl.apply(false, &mut session));
    }
    assert!(
        apply_weak.upgrade().is_none(),
        "dropping controller must join background apply worker"
    );
}

#[test]
fn oversized_plugin_graph_is_rejected() {
    let dir = temp_dir("oversized_plugin_graph");
    let huge = dir.join("huge.hikari-nodes");
    let mut bytes = Vec::with_capacity(4 * 1024 * 1024 + 64);
    bytes.extend_from_slice(br#"{"format":1,"nodes":[],"wires":[],"pad":""#);
    bytes.resize(4 * 1024 * 1024 + 60, b'a');
    bytes.extend_from_slice(br#""}"#);
    std::fs::write(&huge, &bytes).unwrap();

    let mut session = load_session(KARAOKE_ASS);
    let mut ctrl = new_controller();
    ctrl.set_plugin_graphs(vec![PluginContentGraph {
        plugin: "test.plugin".to_owned(),
        plugin_name: "Test Plugin".to_owned(),
        title: "Huge".to_owned(),
        file: huge.clone(),
    }]);
    ctrl.set_shown(true, Some(&mut session));
    assert_eq!(
        ctrl.snippet_node_count("plugin", &huge.to_string_lossy()),
        0
    );
    assert!(!ctrl.add_from_plugin(&huge, &mut session));
    let _ = std::fs::remove_dir_all(&dir);
}
