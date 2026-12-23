mod common;

use hikari_automation::{LuaNodeHelper, LuaNodeHelperOptions};
use hikari_lua_protocol::{
    NodeCall, NodeColour, NodePoint, NodePortSpec, NodePortType, NodeRows, NodeTags, NodeValue,
};
use hikari_os_hooks::lua_node_sandbox;
use hikari_seams::LuaNodeExecutor;
use std::path::PathBuf;

fn helper_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-lua-helper"))
}

fn options() -> LuaNodeHelperOptions {
    let helper = helper_path();
    let sandbox = lua_node_sandbox(&helper);
    LuaNodeHelperOptions::new(helper, sandbox)
}

fn call_of(
    code: &str,
    inputs: Vec<NodePortSpec>,
    outputs: Vec<NodePortSpec>,
    rows: NodeRows,
) -> NodeCall {
    NodeCall {
        node: "node".to_owned(),
        code: code.to_owned(),
        inputs,
        outputs,
        rows,
    }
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

fn numbers(vals: &[f64]) -> NodeRows {
    vals.iter().map(|&v| vec![NodeValue::Number(v)]).collect()
}

const ONLY_THE_NODE_ENVIRONMENT: &str = "io == nil and os == nil and require == nil and load == nil and loadstring == nil and \
     dofile == nil and loadfile == nil and debug == nil and ffi == nil and jit == nil and aegisub == nil and \
     getfenv == nil and setfenv == nil and collectgarbage == nil and package == nil and coroutine == nil and \
     math.random == nil and math.randomseed == nil and string.dump == nil and getmetatable('') == false and \
     leftover == nil and string.upper ~= nil and _G.i == i and bit.band(6, 3) == 2 and table.concat({'a', 'b'}) == 'ab' and \
     ('x'):rep(2) == 'xx' and math.floor(2.5) == 2 and type(pairs) == 'function'";

#[test]
fn each_row_runs_in_fresh_globals_with_only_the_node_environment() {
    let lua = LuaNodeHelper::new(options());
    let code = format!("out = {ONLY_THE_NODE_ENVIRONMENT}\nleftover = true\nstring.upper = nil");
    let result = lua
        .run(&call_of(
            &code,
            num_in(),
            vec![NodePortSpec {
                name: "out".to_owned(),
                port_type: NodePortType::Bool,
            }],
            numbers(&[1.0, 2.0, 3.0]),
        ))
        .expect("node run");
    assert_eq!(
        result,
        vec![
            vec![NodeValue::Bool(true)],
            vec![NodeValue::Bool(true)],
            vec![NodeValue::Bool(true)],
        ]
    );
    assert_eq!(lua.starts(), 1);
}

#[test]
fn every_lua_type_reaches_the_code_and_comes_back() {
    let lua = LuaNodeHelper::new(options());
    let inputs = vec![
        NodePortSpec {
            name: "n".to_owned(),
            port_type: NodePortType::Number,
        },
        NodePortSpec {
            name: "s".to_owned(),
            port_type: NodePortType::Text,
        },
        NodePortSpec {
            name: "c".to_owned(),
            port_type: NodePortType::Colour,
        },
        NodePortSpec {
            name: "a".to_owned(),
            port_type: NodePortType::Alpha,
        },
        NodePortSpec {
            name: "t".to_owned(),
            port_type: NodePortType::Time,
        },
        NodePortSpec {
            name: "p".to_owned(),
            port_type: NodePortType::Point,
        },
        NodePortSpec {
            name: "b".to_owned(),
            port_type: NodePortType::Bool,
        },
        NodePortSpec {
            name: "g".to_owned(),
            port_type: NodePortType::Tags,
        },
    ];
    let outputs: Vec<NodePortSpec> = inputs
        .iter()
        .map(|p| NodePortSpec {
            name: format!("o{}", p.name),
            port_type: p.port_type,
        })
        .collect();
    let code = "on = n + 1; oc = c:lower(); oa = a; ot = t * 2; op = {x = p.x + 1, y = p.y}; \
                ob = not b; og = g .. '\\\\bord2'; os = s .. '!'";
    let row = vec![
        NodeValue::Number(1.5),
        NodeValue::Text("syl".to_owned()),
        NodeValue::Colour(NodeColour {
            r: 10,
            g: 11,
            b: 255,
        }),
        NodeValue::Number(128.0),
        NodeValue::Number(250.0),
        NodeValue::Point(NodePoint { x: 4.0, y: 5.0 }),
        NodeValue::Bool(true),
        NodeValue::Tags(NodeTags {
            text: "\\an5".to_owned(),
        }),
    ];
    let result = lua
        .run(&call_of(code, inputs, outputs, vec![row]))
        .expect("all types");
    let expected = vec![
        NodeValue::Number(2.5),
        NodeValue::Text("syl!".to_owned()),
        NodeValue::Colour(NodeColour {
            r: 10,
            g: 11,
            b: 255,
        }),
        NodeValue::Number(128.0),
        NodeValue::Number(500.0),
        NodeValue::Point(NodePoint { x: 5.0, y: 5.0 }),
        NodeValue::Bool(false),
        NodeValue::Tags(NodeTags {
            text: "\\an5\\bord2".to_owned(),
        }),
    ];
    assert_eq!(result, vec![expected]);
}

#[cfg(target_os = "linux")]
#[test]
fn nodes_run_in_the_sandbox() {
    let options = options();
    let coverage = options.sandbox.launcher.system_coverage(false);
    if !coverage.complete() {
        eprintln!("SKIPPED: no complete sandbox here: {}", coverage.missing);
        return;
    }
    let lua = LuaNodeHelper::new(options);
    lua.run(&call_of("out = i", num_in(), num_out(), numbers(&[1.0])))
        .expect("node run");
    let status = std::fs::read_to_string(format!("/proc/{}/status", lua.process_id())).unwrap();
    assert!(status.contains("NoNewPrivs:\t1\n"), "{status}");
    assert!(status.contains("Seccomp:\t2\n"), "{status}");
}

#[test]
fn code_that_fails_says_why_and_keeps_the_helper() {
    let lua = LuaNodeHelper::new(options());

    let raised = lua
        .run(&call_of(
            "error('boom')",
            num_in(),
            num_out(),
            numbers(&[1.0]),
        ))
        .unwrap_err();
    assert_eq!(raised.message, "code:1: boom");
    assert!(!raised.stops_run);

    let wrong = lua
        .run(&call_of("out = 'x'", num_in(), num_out(), numbers(&[1.0])))
        .unwrap_err();
    assert_eq!(wrong.message, "output \"out\" is a string, not a Number");

    let unset = lua
        .run(&call_of(
            "local out = 1",
            num_in(),
            num_out(),
            numbers(&[1.0]),
        ))
        .unwrap_err();
    assert_eq!(unset.message, "did not set its output \"out\"");

    let bytecode = lua
        .run(&call_of("\x1bLJ\x02", num_in(), num_out(), numbers(&[1.0])))
        .unwrap_err();
    assert!(!bytecode.stops_run);

    let fine = lua
        .run(&call_of(
            "out = i * 2",
            num_in(),
            num_out(),
            numbers(&[1.0, 2.0]),
        ))
        .expect("helper stays alive");
    assert_eq!(fine, numbers(&[2.0, 4.0]));
    assert_eq!(lua.starts(), 1);
}
