mod karaoke_support;

use hikari_automation::{LuaNodeHelper, LuaNodeHelperOptions};
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::{NodeCall, NodeFailure, NodePortSpec, NodePortType, NodeRows, NodeValue};
use hikari_node_effects::build::check_move_path_expression;
use hikari_node_effects::{
    NodeEffectOptions, NodeEffectRun, NodeSpec, PluginNode, PortSpec, PortType, document_graphs,
    graph_text, parse_graph, plugin_node_type, run_document_graph, set_plugin_nodes,
};
use hikari_seams::{LuaNodeExecutor, TextExtents, TextMeasurePort, TextMeasureStyle};
use karaoke_support::{helper_path, load_ass_text, preset_fixtures_dir};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

const ONLY_THE_NODE_ENVIRONMENT: &str = "io == nil and os == nil and require == nil and load == nil and loadstring == nil and \
     dofile == nil and loadfile == nil and debug == nil and ffi == nil and jit == nil and aegisub == nil and \
     getfenv == nil and setfenv == nil and collectgarbage == nil and package == nil and coroutine == nil and \
     math.random == nil and math.randomseed == nil and string.dump == nil and getmetatable('') == false and \
     leftover == nil and string.upper ~= nil and _G.i == i and bit.band(6, 3) == 2 and table.concat({'a', 'b'}) == 'ab' and \
     ('x'):rep(2) == 'xx' and math.floor(2.5) == 2 and type(pairs) == 'function'";

struct FlatMeasure;

impl TextMeasurePort for FlatMeasure {
    fn measure(&self, _style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: 10.0 * text.len() as f64,
            height: 20.0,
            descent: 4.0,
            ext_lead: 0.0,
        })
    }
}

struct DoublingPort;

impl LuaNodeExecutor for DoublingPort {
    fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        Ok(call
            .rows
            .iter()
            .map(|row| match row[0] {
                NodeValue::Number(v) => vec![NodeValue::Number(v * 2.0)],
                _ => panic!("expected number"),
            })
            .collect())
    }
}

struct BatchCountingPort {
    helper: LuaNodeHelper,
    batches: Mutex<Vec<usize>>,
}

impl LuaNodeExecutor for BatchCountingPort {
    fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        let count = call.rows.len();
        self.batches.lock().unwrap().push(count);
        let rewritten = NodeCall {
            code: format!("out = {count}"),
            ..call.clone()
        };
        LuaNodeExecutor::run(&self.helper, &rewritten)
    }
}

struct PluginGuard;

impl Drop for PluginGuard {
    fn drop(&mut self) {
        set_plugin_nodes(Vec::new(), BTreeMap::new());
    }
}

fn document_with_graph(graph: &str) -> SubtitleDocument {
    let mut fixture = std::fs::read_to_string(preset_fixtures_dir().join("fixture.ass"))
        .expect("read fixture.ass");
    let parsed = parse_graph(graph).expect("parse graph");
    let at = fixture.find("Dialogue: ").expect("fixture has Dialogue:");
    fixture.insert_str(
        at,
        &format!(
            "Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,graph doubled,{}\n",
            graph_text(&parsed)
        ),
    );
    load_ass_text(&fixture)
}

fn lua_graph(code: &str) -> String {
    format!(
        r#"{{"format": 1, "nodes": [
    {{"id": "syl", "type": "units.for_each"}},
    {{"id": "info", "type": "units.info"}},
    {{"id": "double", "type": "lua.code", "fields": {{"code": "{code}",
        "inputs": [{{"name": "i", "type": "Number"}}], "outputs": [{{"name": "out", "type": "Number"}}]}}}},
    {{"id": "layer", "type": "output.emit"}}],
  "wires": [{{"from": "info.i", "to": "double.i"}}, {{"from": "syl.units", "to": "layer.units"}},
            {{"from": "double.out", "to": "layer.layer"}}]}}"#
    )
}

fn run_graph(doc: &SubtitleDocument, port: &dyn LuaNodeExecutor, trusted: bool) -> NodeEffectRun {
    let measure = FlatMeasure;
    run_document_graph(
        doc,
        document_graphs(doc)[0].line,
        NodeEffectOptions {
            measure: Some(&measure),
            lua: Some(port),
            trust_lua: trusted,
            ..NodeEffectOptions::default()
        },
    )
    .expect("run document graph")
}

fn layers(run: &NodeEffectRun) -> Vec<i32> {
    run.lines.iter().map(|l| l.layer.value as i32).collect()
}

fn num_in() -> Vec<NodePortSpec> {
    vec![NodePortSpec {
        name: "i".to_owned(),
        port_type: NodePortType::Number,
    }]
}

fn num_out() -> Vec<NodePortSpec> {
    vec![NodePortSpec {
        name: "out".to_owned(),
        port_type: NodePortType::Number,
    }]
}

// parity: LuaNodeHelperTest.ABatchThatAnsweredWhileItsThreadWasStalledIsNotPastTheTimeLimit
#[test]
fn a_batch_that_answered_while_its_thread_was_stalled_is_not_past_the_time_limit() {
    #[cfg(not(unix))]
    {
        let lua = LuaNodeHelper::new(LuaNodeHelperOptions::new(helper_path()));
        let res = lua
            .run(&NodeCall {
                node: "node".to_owned(),
                code: "out = i".to_owned(),
                inputs: num_in(),
                outputs: num_out(),
                rows: vec![vec![NodeValue::Number(7.0)]],
            })
            .expect("node run");
        assert_eq!(res, vec![vec![NodeValue::Number(7.0)]]);
        assert_eq!(lua.starts(), 1);
    }
    #[cfg(unix)]
    {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        use std::time::Instant;

        let lua = LuaNodeHelper::new(LuaNodeHelperOptions {
            helper: helper_path(),
            time_limit: Duration::from_millis(400),
        });
        let probe_code =
            "local s = 'a'\nfor k = 1, i do s = string.reverse(s .. 'b'):sub(1, 32) end\nout = i";
        let run_iters = |n: usize| {
            lua.run(&NodeCall {
                node: "node".to_owned(),
                code: probe_code.to_owned(),
                inputs: num_in(),
                outputs: num_out(),
                rows: vec![vec![NodeValue::Number(n as f64)]],
            })
        };

        let warm = run_iters(5_000).expect("warm up");
        assert_eq!(warm, vec![vec![NodeValue::Number(5_000.0)]]);

        let mut work_iters = 5_000usize;
        for _ in 0..10 {
            let t0 = Instant::now();
            run_iters(work_iters).expect("calibrate");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if (120.0..=260.0).contains(&ms) {
                break;
            }
            let target = if ms < 0.1 {
                work_iters.saturating_mul(8)
            } else {
                ((work_iters as f64) * (160.0 / ms)).round() as usize
            };
            let next = target.clamp(500, 2_000_000);
            if next == work_iters {
                break;
            }
            work_iters = next;
        }

        let pid = std::process::id().to_string();
        let mut staller = Command::new("sh")
            .args([
                "-c",
                "echo ready; read _; sleep 0.02; kill -STOP \"$1\"; sleep 0.65; kill -CONT \"$1\"",
                "_",
                &pid,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn staller");
        let mut ready = String::new();
        BufReader::new(staller.stdout.take().expect("staller stdout"))
            .read_line(&mut ready)
            .expect("read staller ready");
        assert_eq!(ready.trim(), "ready");

        let mut trigger = staller.stdin.take().expect("staller stdin");
        writeln!(trigger, "go").expect("trigger staller");
        drop(trigger);

        let started = Instant::now();
        let slow = run_iters(work_iters);
        let elapsed = started.elapsed();
        let status = staller.wait().expect("wait staller");
        assert!(status.success());

        assert!(
            elapsed >= Duration::from_millis(400),
            "expected stall past 400ms time limit, got {elapsed:?}"
        );
        let rows = slow.expect("answered while stalled must not time out");
        assert_eq!(rows, vec![vec![NodeValue::Number(work_iters as f64)]]);
        assert_eq!(lua.starts(), 1);
    }
}

// parity: LuaNodeHelperTest.AGraphSendsOneBatchPerLineWithAllItsRows
#[test]
fn a_graph_sends_one_batch_per_line_with_all_its_rows() {
    let doc = document_with_graph(&lua_graph("out = i"));
    let port = BatchCountingPort {
        helper: LuaNodeHelper::new(LuaNodeHelperOptions::new(helper_path())),
        batches: Mutex::new(Vec::new()),
    };
    let run = run_graph(&doc, &port, true);
    assert!(run.problems.is_empty(), "{:?}", run.problems);
    assert_eq!(*port.batches.lock().unwrap(), vec![7, 5, 5]);
    let mut expected = vec![7; 7];
    expected.extend(std::iter::repeat_n(5, 10));
    assert_eq!(layers(&run), expected);
    assert_eq!(port.helper.starts(), 1);
}

// parity: LuaNodeHelperTest.AStuckLineStopsTheWholeGraphRun
#[test]
fn a_stuck_line_stops_the_whole_graph_run() {
    let doc = document_with_graph(&lua_graph("while true do end"));
    let helper = LuaNodeHelper::new(LuaNodeHelperOptions {
        helper: helper_path(),
        time_limit: Duration::from_millis(300),
    });
    let run = run_graph(&doc, &helper, true);
    assert!(!run.ran);
    assert!(run.lines.is_empty());
    assert_eq!(run.problems.len(), 1);
    assert_eq!(
        run.problems[0].message,
        "took longer than 0.3 seconds and was stopped"
    );
    assert_eq!(helper.starts(), 1);
}

// parity: LuaNodeHelperTest.APluginNodeRunsItsOwnCodeInTheSameSandboxWithoutTheDocumentsTrust
#[test]
fn a_plugin_node_runs_its_own_code_in_the_same_sandbox_without_the_documents_trust() {
    let _guard = PluginGuard;
    let node = PluginNode {
        plugin: "com.example.check".to_owned(),
        plugin_name: "Check".to_owned(),
        title: "Check".to_owned(),
        code: format!(
            "out = ({ONLY_THE_NODE_ENVIRONMENT}) and 1 or 0\nleftover = true\nstring.upper = nil"
        ),
        spec: NodeSpec {
            id: plugin_node_type("com.example.check", "env"),
            category: "com.example.check".to_owned(),
            summary: String::new(),
            inputs: vec![PortSpec::new("i", PortType::Number)],
            outputs: vec![PortSpec::new("out", PortType::Number)],
            fields: Vec::new(),
            since: 1,
            dynamic_ports: false,
        },
    };
    set_plugin_nodes(vec![node], BTreeMap::new());
    let doc = document_with_graph(
        r#"{"format": 1, "nodes": [
    {"id": "syl", "type": "units.for_each"},
    {"id": "info", "type": "units.info"},
    {"id": "check", "type": "plugin:com.example.check/env", "fields": {"code": "out = 7"}},
    {"id": "layer", "type": "output.emit"}],
  "wires": [{"from": "info.i", "to": "check.i"}, {"from": "syl.units", "to": "layer.units"},
            {"from": "check.out", "to": "layer.layer"}]}"#,
    );
    let helper = LuaNodeHelper::new(LuaNodeHelperOptions::new(helper_path()));
    let run = run_graph(&doc, &helper, false);
    assert!(run.ran);
    assert!(run.problems.is_empty(), "{:?}", run.problems);
    assert_eq!(run.lines.len(), 17);
    assert_eq!(layers(&run), vec![1; 17]);
    assert_eq!(helper.starts(), 1);
}

// parity: LuaNodeHelperTest.AGraphWithALuaNodeRunsEndToEndInTheSandboxedHelper
#[test]
fn a_graph_with_a_lua_node_runs_end_to_end_in_the_sandboxed_helper() {
    let doc = document_with_graph(&lua_graph("out = i * 2"));
    let helper = LuaNodeHelper::new(LuaNodeHelperOptions::new(helper_path()));

    let refused = run_graph(&doc, &helper, false);
    assert!(!refused.ran);
    assert_eq!(refused.problems.len(), 1);
    assert_eq!(refused.problems[0].node, "double");
    assert_eq!(
        refused.problems[0].message,
        "runs only once you trust this Document's Lua"
    );
    assert_eq!(helper.starts(), 0);

    let run = run_graph(&doc, &helper, true);
    assert!(run.ran);
    assert!(run.problems.is_empty(), "{:?}", run.problems);
    let in_process = run_graph(&doc, &DoublingPort, true);
    assert_eq!(run.lines.len(), 17);
    assert_eq!(layers(&run), layers(&in_process));
    assert_eq!(helper.starts(), 1);
}

// parity: LuaNodeHelperTest.MovePathExpressionRunsEndToEndInTheSandboxedHelper
#[test]
fn move_path_expression_runs_end_to_end_in_the_sandboxed_helper() {
    let move_graph = |expr: &str| {
        format!(
            r#"{{"format": 1, "seed": 0, "nodes": [
            {{"id": "syl", "type": "units.for_each"}},
            {{"id": "mv", "type": "tags.move", "fields": {{"mode": "pieces", "path_expression": "{expr}"}}}},
            {{"id": "build", "type": "output.build"}},
            {{"id": "emit", "type": "output.emit"}}],
          "wires": [
            {{"from": "syl.units", "to": "build.units"}},
            {{"from": "mv.tags", "to": "build.tags"}},
            {{"from": "build.units", "to": "emit.units"}}]}}"#
        )
    };

    let helper = LuaNodeHelper::new(LuaNodeHelperOptions::new(helper_path()));

    let good_doc = document_with_graph(&move_graph(
        "u.x + t * 100 + (index - 1) * 5, u.y + math.sin(t * math.pi) * 20",
    ));
    let refused = run_graph(&good_doc, &helper, false);
    assert!(!refused.ran);
    assert_eq!(refused.problems.len(), 1);
    assert_eq!(refused.problems[0].node, "mv");
    assert_eq!(
        refused.problems[0].message,
        "runs only once you trust this Document's Lua"
    );
    assert_eq!(helper.starts(), 0);

    assert!(check_move_path_expression(Some(&helper), "u.x + t * 10, u.y").is_none());
    let bad_syntax = check_move_path_expression(Some(&helper), "u.x +").expect("bad syntax error");
    assert!(!bad_syntax.is_empty());

    let ok = run_graph(&good_doc, &helper, true);
    assert!(ok.ran);
    assert!(ok.problems.is_empty(), "{:?}", ok.problems);
    assert_eq!(ok.lines.len(), 3);
    let line0 = String::from_utf8_lossy(&ok.lines[0].text);
    assert!(line0.contains(r"\1a&HFF&\3a&HFF&\bord0\4c"), "{line0}");
    assert!(line0.contains(r"\t("), "{line0}");

    let one_value_doc = document_with_graph(&move_graph("42"));
    let one_value = run_graph(&one_value_doc, &helper, true);
    assert!(!one_value.problems.is_empty());
    assert!(
        one_value.problems[0].message.contains("two numbers"),
        "{}",
        one_value.problems[0].message
    );

    let sandbox_doc = document_with_graph(&move_graph("os.clock(), 0"));
    let sandboxed = run_graph(&sandbox_doc, &helper, true);
    assert!(!sandboxed.problems.is_empty());
    assert_eq!(helper.starts(), 1);
}
