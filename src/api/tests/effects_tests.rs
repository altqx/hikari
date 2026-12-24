use std::collections::{BTreeMap, BTreeSet};

use hikari_api::{
    Api, ApiHost, ApiResult, Caller, DocumentHost, EffectsHost, WorkspaceDocument, errors, validate,
};
use hikari_ass::{ass_line_text, load_ass};
use hikari_document::{DocumentId, DocumentSession, DocumentTime, Selection};
use hikari_hss_session::open_hss;
use hikari_node_effects::{
    GraphNode, NodeEffectOptions, NodeGraph, ProblemSeverity, add_graph, graph_json, line_ref,
    node_graph_presets, parse_graph, run_node_effect, typesetting_graphs,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineFields, LineId};
use serde_json::{Value, json};

const KARAOKE_FIXTURE: &[u8] =
    include_bytes!("../../../tests/backends/karaoke-presets/fixture.ass");

fn ai_caller() -> Caller {
    Caller {
        id: "test.ai".to_owned(),
        label: "Test AI".to_owned(),
        all_documents: true,
        skills: true,
        ..Caller::default()
    }
}

fn format_ass_line(line: &Line) -> String {
    let mut out = Vec::new();
    ass_line_text(line, &line.view(), &[], &mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn classic_fill() -> NodeGraph {
    for preset in node_graph_presets() {
        if preset.template_file == "01-classic-fill.ass" {
            return parse_graph(preset.graph).expect("parse classic fill preset");
        }
    }
    panic!("no classic fill preset");
}

struct FakeDocs {
    session: DocumentSession,
}

impl FakeDocs {
    fn new() -> Self {
        Self {
            session: DocumentSession::from_loaded(load_ass(KARAOKE_FIXTURE)),
        }
    }
}

impl DocumentHost for FakeDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        vec![WorkspaceDocument {
            id: DocumentId(1),
            title: "a.ass".to_owned(),
            path: Some("/subs/a.ass".to_owned()),
            plugin_format: None,
        }]
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(DocumentId(1))
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        (document == DocumentId(1)).then_some(&self.session)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        (document == DocumentId(1)).then_some(&mut self.session)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        if document == DocumentId(1) {
            self.session.set_selection(selection);
            true
        } else {
            false
        }
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct FakeMeasure;

impl TextMeasurePort for FakeMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let size = style.font_size;
        Some(TextExtents {
            width: (text.len() as f64) * size * 0.5,
            height: size,
            descent: size * 0.2,
            ext_lead: 0.0,
        })
    }
}

struct FakeEffects {
    measure: FakeMeasure,
}

impl FakeEffects {
    fn new() -> Self {
        Self {
            measure: FakeMeasure,
        }
    }
}

impl EffectsHost for FakeEffects {
    fn options(&self) -> NodeEffectOptions<'_> {
        NodeEffectOptions {
            measure: Some(&self.measure),
            ..NodeEffectOptions::default()
        }
    }
}

struct Harness {
    api: Api,
    docs: FakeDocs,
    effects: FakeEffects,
    use_effects: bool,
    saved: BTreeMap<String, Value>,
}

impl Harness {
    fn new() -> Self {
        Self {
            api: Api::new(),
            docs: FakeDocs::new(),
            effects: FakeEffects::new(),
            use_effects: true,
            saved: BTreeMap::new(),
        }
    }

    fn call(&mut self, caller: &Caller, op: &str, params: Value) -> ApiResult {
        let mut host = ApiHost {
            documents: Some(&mut self.docs),
            effects: self
                .use_effects
                .then_some(&self.effects as &dyn EffectsHost),
            ..ApiHost::default()
        };
        let result = self.api.call(&mut host, caller, op, &params);
        if let Ok(ref value) = result {
            let reg = Api::registry();
            if let Some(spec) = reg.find(op)
                && let Some(failure) = validate(&spec.result, value, reg.defs())
            {
                panic!(
                    "result schema mismatch for {op}: {} ({}) in {value}",
                    failure.path, failure.message
                );
            }
        }
        result
    }

    fn substitute(&self, value: &Value) -> Value {
        match value {
            Value::String(s) if s.starts_with('$') => self
                .saved
                .get(&s[1..])
                .cloned()
                .unwrap_or_else(|| panic!("missing saved value {s}")),
            Value::Array(arr) => Value::Array(arr.iter().map(|v| self.substitute(v)).collect()),
            Value::Object(obj) => Value::Object(
                obj.iter()
                    .map(|(k, v)| (k.clone(), self.substitute(v)))
                    .collect(),
            ),
            _ => value.clone(),
        }
    }

    fn run_script(&mut self, text: &str) -> usize {
        let mut steps = 0usize;
        for (idx, raw_line) in text.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            let line_no = idx + 1;
            let step: Value = serde_json::from_str(trimmed)
                .unwrap_or_else(|e| panic!("line {line_no}: bad json: {e}"));
            let op = step["call"].as_str().expect("call");
            let params = self.substitute(&step.get("params").cloned().unwrap_or_else(|| json!({})));
            let res = self.call(&ai_caller(), op, params);
            if let Some(expected_err) = step.get("error").and_then(Value::as_str) {
                let err =
                    res.expect_err(&format!("line {line_no} ({op}): expected {expected_err}"));
                assert_eq!(err.code, expected_err, "line {line_no} ({op}) error code");
                if let Some(ed) = step.get("errorData") {
                    let sub = self.substitute(ed);
                    assert_subset(&sub, &err.data, &format!("line {line_no} ({op}) errorData"));
                }
            } else {
                let val = res.unwrap_or_else(|e| {
                    panic!(
                        "line {line_no} ({op}): unexpected error {}: {} ({})",
                        e.code, e.message, e.data
                    )
                });
                if let Some(subset) = step.get("result") {
                    let sub = self.substitute(subset);
                    assert_subset(&sub, &val, &format!("line {line_no} ({op}) result"));
                }
                if let Some(save_map) = step.get("save").and_then(Value::as_object) {
                    for (name, ptr) in save_map {
                        let got = val
                            .pointer(ptr.as_str().expect("pointer"))
                            .unwrap_or_else(|| panic!("line {line_no}: missing pointer {ptr}"))
                            .clone();
                        self.saved.insert(name.clone(), got);
                    }
                }
            }
            steps += 1;
        }
        steps
    }
}

fn assert_subset(expected: &Value, actual: &Value, ctx: &str) {
    match (expected, actual) {
        (Value::Object(exp), Value::Object(act)) => {
            for (k, ev) in exp {
                let Some(av) = act.get(k) else {
                    panic!("{ctx}: missing key {k:?} in {actual}");
                };
                assert_subset(ev, av, &format!("{ctx}.{k}"));
            }
        }
        (Value::Array(exp), Value::Array(act)) => {
            assert_eq!(exp.len(), act.len(), "{ctx}: array length");
            for (i, (ev, av)) in exp.iter().zip(act.iter()).enumerate() {
                assert_subset(ev, av, &format!("{ctx}[{i}]"));
            }
        }
        _ => assert_eq!(expected, actual, "{ctx}"),
    }
}

fn line_starting_at(h: &Harness, ms: i64) -> Line {
    for line in h.docs.session.document().lines() {
        if line.start.value == DocumentTime::from_microseconds(ms * 1000) {
            return (**line).clone();
        }
    }
    panic!("no Line at {ms}");
}

#[test]
fn a_scripted_agent_builds_the_classic_fill_preset_that_validates_previews_and_applies() {
    let mut h = Harness::new();
    let steps = h.run_script(include_str!("scripts/effects.jsonl"));
    assert!(steps > 0);

    let preset = classic_fill();
    assert_eq!(h.saved["fill"], graph_json(&preset));

    let fixture_session = DocumentSession::from_loaded(load_ass(KARAOKE_FIXTURE));
    let expected = run_node_effect(
        fixture_session.document(),
        "classic",
        "Romaji",
        &preset,
        h.effects.options(),
    );
    assert!(
        expected.ran
            && expected
                .problems
                .iter()
                .all(|p| p.severity != ProblemSeverity::Error)
    );
    assert!(!expected.lines.is_empty());
    assert_eq!(h.saved["previewed"], json!(expected.lines.len() as u64));

    let written: Vec<String> = h
        .docs
        .session
        .document()
        .lines()
        .filter(|l| l.effect.as_slice() == b"fx classic")
        .map(|l| format_ass_line(l))
        .collect();
    let wanted: Vec<String> = expected.lines.iter().map(format_ass_line).collect();
    assert_eq!(written, wanted);
}

#[test]
fn a_preview_gives_the_generated_lines_and_changes_nothing() {
    let mut h = Harness::new();
    let revision = h.docs.session.revision();
    let result = h
        .call(
            &ai_caller(),
            "effects.preview",
            json!({
                "graph": graph_json(&classic_fill()),
                "style": "Romaji",
                "name": "classic",
                "limit": 1,
            }),
        )
        .unwrap();
    let lines = result["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1);
    let first = lines[0].as_str().unwrap();
    assert!(first.starts_with("Dialogue: "));
    assert!(first.contains(",fx classic,"));
    assert_eq!(h.docs.session.revision(), revision);
}

#[test]
fn a_lua_node_never_runs_through_the_api() {
    let mut h = Harness::new();
    let mut graph = classic_fill();
    graph.nodes.push(GraphNode {
        id: "code".to_owned(),
        node_type: "lua.code".to_owned(),
        fields: json!({ "code": "return 1" }),
        at: None,
        collapsed: false,
        bypass: false,
        shown: Vec::new(),
    });
    let result = h
        .call(
            &ai_caller(),
            "effects.preview",
            json!({
                "graph": graph_json(&graph),
                "style": "Romaji",
                "name": "classic",
            }),
        )
        .unwrap();
    assert_eq!(result["ran"], json!(false));
    assert_eq!(result["generated"], json!(0));
}

#[test]
fn apply_without_sources_leaves_out_the_lines_a_karaoke_graph_skips() {
    let mut h = Harness::new();
    let mut graph = classic_fill();
    graph.skip = vec![line_ref(&line_starting_at(&h, 5000))];
    let line: LineId = add_graph(&mut h.docs.session, "classic", "Romaji", &graph, None).unwrap();
    let result = h
        .call(&ai_caller(), "effects.apply", json!({ "line": line.0 }))
        .unwrap();
    assert_eq!(result["sources"], json!(2));
}

#[test]
fn apply_without_sources_runs_a_typesetting_graph_on_its_chosen_lines() {
    let mut h = Harness::new();
    let mut graph = parse_graph(typesetting_graphs()[0].graph).unwrap();
    graph.sources = vec![line_ref(&line_starting_at(&h, 8000))];
    let line: LineId = add_graph(&mut h.docs.session, "sign", "Other", &graph, None).unwrap();
    let result = h
        .call(&ai_caller(), "effects.apply", json!({ "line": line.0 }))
        .unwrap();
    assert_eq!(result["sources"], json!(1));
}

#[test]
fn an_edit_names_the_ass_templates_that_do_nothing_in_a_hss() {
    let hss = b"HikariSub Source 1\nplayres: 1920 1080\n\n[style Default]\nfont: 60 Arial\n\n\
        @k3m5x2qa 1 2\nstyle: Default\n> Hello\n";
    let ass = b"[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n";
    for (loaded, is_hss) in [(open_hss(hss, None), true), (load_ass(ass), false)] {
        let mut h = Harness::new();
        h.docs.session = DocumentSession::from_loaded(loaded);
        let line = h.docs.session.document().lines().next().unwrap().id.0;
        let edits = json!({
            "revision": h.docs.session.revision(),
            "name": "Add a template",
            "edits": [
                {"op": "set_line", "line": line, "fields": {"comment": true, "effect": "code once"}},
                {"op": "insert_line", "fields": {"comment": true, "effect": "template syl"}},
                {"op": "insert_line", "fields": {"comment": true, "text": "A note"}},
            ],
        });
        let answer = h.call(&ai_caller(), "document.apply", edits).unwrap();
        let idle = is_hss.then(|| json!([line, answer["inserted"][0]]));
        assert_eq!(answer.get("idleTemplates"), idle.as_ref());
    }
}

#[test]
fn a_hss_file_takes_a_graph_and_never_its_lines() {
    let file = b"HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n\
        [style Romaji]\nfont: 60 Arial\n\n\
        [karaoke p7d4n2ce] 0:01 0:02\nstyle: Romaji\n~ 0 ki\n~ 50 ra\n";
    let mut h = Harness::new();
    h.docs.session = DocumentSession::from_loaded(open_hss(file, None));
    let lines = h.docs.session.document().lines().count();
    let graph = json!({"name": "Fill", "style": "Romaji", "graph": graph_json(&classic_fill())});
    let line = h.call(&ai_caller(), "effects.save", graph).expect("saves")["line"].clone();
    let shown = h.call(&ai_caller(), "effects.preview", json!({"line": line}));
    assert!(shown.expect("previews")["generated"].as_u64() > Some(0));
    let refused = h.call(&ai_caller(), "effects.apply", json!({"line": line}));
    let refused = refused.expect_err("the file makes them itself");
    assert_eq!(refused.data["reason"], "applies_itself");
    assert_eq!(h.docs.session.document().lines().count(), lines);
}

#[test]
fn without_the_effects_port_preview_and_apply_are_unavailable() {
    let mut h = Harness::new();
    h.use_effects = false;
    let err = h
        .call(
            &ai_caller(),
            "effects.preview",
            json!({
                "graph": graph_json(&classic_fill()),
                "style": "Romaji",
            }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::UNAVAILABLE);
    let _ = BTreeSet::<LineId>::new();
}
