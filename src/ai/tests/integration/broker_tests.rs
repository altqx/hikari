#![forbid(unsafe_code)]

use crate::recording_launcher::RecordingLauncher;
use hikari_ai::broker::*;
use hikari_ai::mcp_bridge::relay_http;
use hikari_ai::sandbox::{ProcessStart, SandboxLauncher, SandboxProfile};
use hikari_ai::sidecar_host::rpc;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PATIENCE: Duration = Duration::from_secs(20);

type Answer = Result<Value, (i32, String)>;

fn fake_agent() -> AgentSpec {
    AgentSpec {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
        arguments: vec!["agent".to_owned()],
        ..AgentSpec::default()
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "hikari-broker-it-{}-{}-{}",
        tag,
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = fs::create_dir_all(&p);
    p
}

/// A broker, and what it told the sidecar.
struct Agents {
    broker: AgentBroker,
    told: Receiver<(String, Value)>,
    unread: Mutex<Vec<(u64, Value)>>,
}

impl Agents {
    fn new(launcher: Option<Arc<dyn SandboxLauncher>>) -> Self {
        let broker = AgentBroker::new(launcher);
        let (tell, told) = channel();
        broker.set_notify(Arc::new(move |method, params| {
            let _ = tell.send((method.to_owned(), params));
        }));
        Self {
            broker,
            told,
            unread: Mutex::default(),
        }
    }

    fn ask(&self, method: &str, params: &Value) -> Receiver<Answer> {
        let (answer, answers) = channel();
        self.broker.call(
            method,
            params,
            Box::new(move |result| {
                let _ = answer.send(result);
            }),
        );
        answers
    }

    fn call(&self, method: &str, params: Value) -> Answer {
        self.ask(method, &params).recv_timeout(PATIENCE).unwrap()
    }

    fn start(&self, process: u64, agent: &str, more: Value) -> Answer {
        self.call(AGENT_START, start_request(process, agent, more))
    }

    fn send(&self, process: u64, message: &Value) {
        let data = hikari_base64::encode(format!("{message}\n").as_bytes());
        let sent = self.call(AGENT_WRITE, json!({ "process": process, "data": data }));
        assert_eq!(sent, Ok(json!({})));
    }

    fn agent_says(&self, process: u64, message: Value) {
        let echo = json!({ "id": 0, "method": "turn/interrupt", "params": { "emit": message } });
        self.send(process, &echo);
    }

    /// The next line `process` printed for the sidecar.
    fn line(&self, process: u64) -> Value {
        loop {
            let mut unread = self.unread.lock().unwrap();
            if let Some(at) = unread.iter().position(|(from, _)| *from == process) {
                return unread.remove(at).1;
            }
            let (method, params) = self.told.recv_timeout(PATIENCE).unwrap();
            assert_eq!(method, AGENT_OUTPUT, "{params}");
            assert_eq!(params["stream"], "stdout");
            let data = hikari_base64::decode(params["data"].as_str().unwrap().as_bytes()).unwrap();
            let from = params["process"].as_u64().unwrap();
            for line in data.split_inclusive(|&byte| byte == b'\n') {
                unread.push((from, serde_json::from_slice(line).unwrap()));
            }
        }
    }

    fn exit(&self) -> (u64, i64) {
        loop {
            let (method, params) = self.told.recv_timeout(PATIENCE).unwrap();
            if method == AGENT_EXIT {
                let code = params["code"].as_i64().unwrap();
                return (params["process"].as_u64().unwrap(), code);
            }
        }
    }
}

fn start_request(process: u64, agent: &str, more: Value) -> Value {
    let mut request = json!({ "process": process, "agent": agent });
    let request_fields = request.as_object_mut().unwrap();
    request_fields.extend(more.as_object().unwrap().clone());
    request
}

#[test]
fn the_app_picks_the_program_and_only_listed_variables_come_from_the_sidecar() {
    let agents = Agents::new(None);
    agents.broker.register(
        "claude",
        AgentSpec {
            allowed_env: BTreeSet::from(["CLAUDE_CODE_ENTRYPOINT".to_owned()]),
            ..fake_agent()
        },
    );
    for refused in [
        json!({ "process": 50, "agent": "bash" }),
        json!({ "agent": "claude" }),
        json!({ "process": 0, "agent": "claude" }),
        json!({ "process": 50, "agent": "claude", "args": [1] }),
    ] {
        let (code, _) = agents.call(AGENT_START, refused).unwrap_err();
        assert_eq!(code, rpc::INVALID_PARAMS);
    }
    let request = json!({
        "args": ["--x"],
        "env": { "CLAUDE_CODE_ENTRYPOINT": "sdk-ts", "HIKARI_TEST_SECRET": "s" },
    });
    assert_eq!(agents.start(7, "claude", request), Ok(json!({})));
    assert!(agents.start(7, "claude", json!({})).is_err());
    assert_eq!(agents.broker.running_for("claude"), 1);
    assert_eq!(
        agents.line(7)["started"],
        json!({ "args": ["--x"], "entry": "sdk-ts", "secret": "", "mcpToken": "", "folder": std::env::current_dir().unwrap(),
            "inherited": "" })
    );
    agents.send(7, &json!({ "hello": 1 }));
    assert_eq!(agents.line(7), json!({ "hello": 1 }));

    assert_eq!(
        agents.call(AGENT_CLOSE_INPUT, json!({ "process": 7 })),
        Ok(json!({}))
    );
    assert_eq!(agents.exit(), (7, 0));
    assert_eq!(agents.broker.running_count(), 0);
}

#[test]
fn claude_doesnt_start_with_its_own_tools_or_outside_servers() {
    let agents = Agents::new(None);
    agents.broker.register(
        "claude",
        AgentSpec {
            validate_arguments: Some(Arc::new(validate_claude_arguments)),
            ..fake_agent()
        },
    );
    for (args, why) in [
        (
            json!(["--strict-mcp-config"]),
            "Claude's built-in tools must be off (--tools=)",
        ),
        (json!(["--tools="]), "--strict-mcp-config is required"),
        (
            json!([
                "--tools=",
                "--strict-mcp-config",
                "--permission-mode",
                "bypassPermissions"
            ]),
            "--permission-mode bypassPermissions isn't allowed",
        ),
        (
            json!(["--tools=", "--strict-mcp-config", "--add-dir=/"]),
            "--add-dir isn't allowed",
        ),
    ] {
        assert_eq!(
            agents.start(1, "claude", json!({ "args": args })),
            Err((rpc::INVALID_PARAMS, why.to_owned()))
        );
        assert_eq!(agents.broker.running_count(), 0);
    }
    let fine = json!({ "args": ["--tools=", "--strict-mcp-config"] });
    assert_eq!(agents.start(1, "claude", fine), Ok(json!({})));
}

#[test]
fn killing_an_agent_ends_only_its_own_processes_and_runs_their_after_hooks() {
    let agents = Agents::new(None);
    let afters = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&afters);
    agents.broker.register(
        "signed-in",
        AgentSpec {
            after: Some(Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            })),
            ..fake_agent()
        },
    );
    agents.broker.register("other", fake_agent());
    for (process, agent) in [(1, "signed-in"), (2, "signed-in"), (3, "other")] {
        agents.start(process, agent, json!({})).unwrap();
        agents.line(process);
    }

    agents.broker.kill_agent("signed-in");
    assert_eq!(afters.load(Ordering::SeqCst), 2);
    assert_eq!(agents.broker.running_for("signed-in"), 0);
    assert_eq!(agents.broker.running_for("other"), 1);
    let ended = BTreeSet::from([agents.exit(), agents.exit()]);
    assert_eq!(ended, BTreeSet::from([(1, -1), (2, -1)]));

    agents.call(AGENT_KILL, json!({ "process": 3 })).unwrap();
    assert_eq!(agents.exit(), (3, -1));
    let write = json!({ "process": 3, "data": "" });
    assert!(agents.call(AGENT_WRITE, write).is_err());
}

#[test]
fn an_agent_starts_only_after_its_before_hook_and_gives_back_what_it_took() {
    let agents = Agents::new(None);
    let (go, gate) = channel::<Result<(), String>>();
    let gate = Mutex::new(gate);
    let (gave_back, given_back) = channel();
    agents.broker.register(
        "agent",
        AgentSpec {
            before: Some(Arc::new(move || gate.lock().unwrap().recv().unwrap())),
            after: Some(Arc::new(move || gave_back.send(()).unwrap())),
            ..fake_agent()
        },
    );

    go.send(Err("Sign in first".to_owned())).unwrap();
    assert_eq!(
        agents.start(1, "agent", json!({})),
        Err((rpc::INVALID_PARAMS, "Sign in first".to_owned()))
    );
    assert_eq!(agents.broker.running_count(), 0);

    let stopped = agents.ask(AGENT_START, &start_request(2, "agent", json!({})));
    agents.call(AGENT_KILL, json!({ "process": 2 })).unwrap();
    assert!(given_back.try_recv().is_err(), "nothing was taken yet");
    go.send(Ok(())).unwrap();
    let (code, _) = stopped.recv_timeout(PATIENCE).unwrap().unwrap_err();
    assert_eq!(code, rpc::REQUEST_CANCELLED);
    given_back.recv_timeout(PATIENCE).unwrap();
    assert_eq!(agents.exit(), (2, -1));

    let started = agents.ask(AGENT_START, &start_request(3, "agent", json!({})));
    agents.send(3, &json!({ "early": true }));
    go.send(Ok(())).unwrap();
    assert_eq!(started.recv_timeout(PATIENCE).unwrap(), Ok(json!({})));
    agents.line(3);
    assert_eq!(agents.line(3), json!({ "early": true }));
    assert!(given_back.try_recv().is_err(), "it still runs");
    agents
        .call(AGENT_CLOSE_INPUT, json!({ "process": 3 }))
        .unwrap();
    assert_eq!(agents.exit(), (3, 0));
    given_back.recv_timeout(PATIENCE).unwrap();
}

#[test]
fn codex_gets_no_approval_and_no_unknown_request_reaches_the_sidecar() {
    let agents = Agents::new(None);
    agents.broker.register(
        "codex",
        AgentSpec {
            guard: Some(Arc::new(|| Box::new(CodexGuard::default()))),
            ..fake_agent()
        },
    );
    agents.start(1, "codex", json!({})).unwrap();
    agents.line(1);
    let denied = json!({ "decision": { "denied": { "rejection": "Hikari's AI can't run commands or change files." } } });
    for (method, result) in [
        (
            "item/commandExecution/requestApproval",
            json!({ "decision": "decline" }),
        ),
        (
            "item/fileChange/requestApproval",
            json!({ "decision": "decline" }),
        ),
        ("execCommandApproval", denied.clone()),
        ("applyPatchApproval", denied),
        (
            "item/permissions/requestApproval",
            json!({ "permissions": {}, "scope": "turn" }),
        ),
    ] {
        agents.agent_says(1, json!({ "id": method, "method": method, "params": {} }));
        assert_eq!(agents.line(1), json!({ "id": method, "result": result }));
    }
    agents.agent_says(
        1,
        json!({ "id": "x", "method": "item/tool/call", "params": {} }),
    );
    assert_eq!(agents.line(1)["error"]["code"], rpc::METHOD_NOT_FOUND);

    let question = json!({ "id": "q", "method": "mcpServer/elicitation/request", "params": {} });
    agents.agent_says(1, question.clone());
    assert_eq!(agents.line(1), question);
    let answer = json!({ "id": "q", "result": { "action": "decline" } });
    agents.send(
        1,
        &json!({ "id": "unasked", "result": { "decision": "accept" } }),
    );
    agents.send(1, &answer);
    agents.send(1, &answer);
    agents.send(
        1,
        &json!({ "id": 9, "method": "turn/interrupt", "params": {} }),
    );
    assert_eq!(agents.line(1), answer);
    assert_eq!(agents.line(1)["id"], 9);
}

#[test]
fn an_acp_agent_may_ask_the_app_only_for_permission() {
    let dir = temp_dir("acp");
    let agents = Agents::new(None);
    let program = fake_agent().program;
    let mut spec = custom_acp_agent(program, vec!["agent".to_owned()], &dir, "/app/hikarisub");
    spec.sandbox = None;
    agents.broker.register("acp:mine", spec);
    let session = json!({ "session": "t1" });
    let with_arguments = json!({ "session": "t1", "args": ["--yolo"] });
    assert!(agents.start(1, "acp:mine", with_arguments).is_err());
    if cfg!(windows) {
        let (code, _) = agents.start(1, "acp:mine", session).unwrap_err();
        return assert_eq!(code, rpc::BUSY, "no private pipe yet");
    }
    agents.start(1, "acp:mine", session).unwrap();
    assert_eq!(agents.line(1)["started"]["mcpToken"], "");

    let agent_asks = |request: Value| {
        let prompt = json!({ "method": "session/prompt", "params": { "emit": request } });
        agents.send(1, &prompt);
        agents.line(1)
    };
    for method in [
        "fs/read_text_file",
        "fs/write_text_file",
        "terminal/create",
        "made/up",
    ] {
        let answer = agent_asks(json!({ "id": 1, "method": method, "params": {} }));
        assert_eq!(
            answer["error"]["message"],
            format!("HikariSub doesn't offer {method}")
        );
    }
    let permission = |title: &str| {
        agent_asks(json!({
            "id": 2, "method": "session/request_permission", "params": {
                "toolCall": { "title": title },
                "options": [{ "optionId": "yes", "kind": "allow_once" },
                            { "optionId": "no", "kind": "reject_once" }] },
        }))["result"]["outcome"]["optionId"]
            .clone()
    };
    assert_eq!(permission("hikari_lines_find"), "yes");
    assert_eq!(permission("Shell: rm -rf ~"), "no");
    drop(agents);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_agents_tools_channel_is_its_own_and_its_token_stays_out_of_arguments_and_logs() {
    let agents = Agents::new(None);
    agents.broker.register(
        "codex",
        AgentSpec {
            channel_arguments: Some(Arc::new(|address| match address {
                ChannelAddress::Url(url) | ChannelAddress::Pipe(url) => vec![url.clone()],
            })),
            ..fake_agent()
        },
    );
    let (code, _) = agents.start(1, "codex", json!({})).unwrap_err();
    assert_eq!(code, rpc::INVALID_PARAMS, "no session named");
    if cfg!(windows) {
        return;
    }

    let asks_channel = |url: &str, token: &str| {
        let mut answer = Vec::new();
        let ping: &[u8] = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        relay_http(url, token, ping, &mut answer).map(|()| String::from_utf8(answer).unwrap())
    };
    let session = json!({ "session": "t1", "args": ["--x"] });
    agents.start(2, "codex", session).unwrap();
    let started = agents.line(2)["started"].clone();
    let url = started["args"][0].as_str().unwrap().to_owned();
    let token = started["mcpToken"].as_str().unwrap().to_owned();
    assert_eq!(started["args"], json!([url, "--x"]));
    assert_eq!(token.len(), 64);
    assert!(!url.contains(&token));
    assert!(
        asks_channel(&url, &token)
            .unwrap()
            .contains("AI sidecar isn't installed")
    );
    assert!(asks_channel(&url, "guess").is_err());

    let logged = ProcessStart {
        environment: [("HIKARI_MCP_TOKEN".to_owned(), token.clone())].into(),
        ..ProcessStart::default()
    };
    let logged = format!("{logged:?}");
    assert!(logged.contains("HIKARI_MCP_TOKEN") && !logged.contains(&token));

    agents.call(AGENT_KILL, json!({ "process": 2 })).unwrap();
    assert!(asks_channel(&url, &token).is_err());
}

#[test]
fn broker_never_starts_a_sandboxed_agent_unconfined() {
    let dir = temp_dir("confine");
    let profile = SandboxProfile {
        name: "test".to_owned(),
        read_write: vec![dir.clone()],
        ..SandboxProfile::default()
    };
    let low_rights = SandboxProfile {
        low_rights_helper: Some(dir.join("hikarisub-confine.exe")),
        ..profile.clone()
    };
    struct Case {
        label: &'static str,
        launcher: Option<RecordingLauncher>,
        sandbox: Option<SandboxProfile>,
        confined: bool,
        refused: Option<&'static str>,
    }
    let whole = || Some(RecordingLauncher::new(true, true, ""));
    let partial = || Some(RecordingLauncher::new(true, false, "no seccomp"));
    let cases = [
        Case {
            label: "no launcher",
            launcher: None,
            sandbox: Some(profile.clone()),
            confined: false,
            refused: Some("this app has none"),
        },
        Case {
            label: "whole sandbox",
            launcher: whole(),
            sandbox: Some(profile.clone()),
            confined: true,
            refused: None,
        },
        Case {
            label: "partial sandbox is only a warning",
            launcher: partial(),
            sandbox: Some(profile.clone()),
            confined: false,
            refused: None,
        },
        Case {
            label: "partial sandbox for a confined agent",
            launcher: partial(),
            sandbox: Some(profile),
            confined: true,
            refused: Some("no seccomp"),
        },
        Case {
            label: "low rights that couldn't be set up",
            launcher: partial(),
            sandbox: Some(low_rights),
            confined: false,
            refused: Some("no seccomp"),
        },
        Case {
            label: "confined without a profile",
            launcher: whole(),
            sandbox: None,
            confined: true,
            refused: Some("no profile"),
        },
    ];
    for case in cases {
        let launcher = case.launcher.map(Arc::new);
        let agents = Agents::new(
            launcher
                .clone()
                .map(|launcher| launcher as Arc<dyn SandboxLauncher>),
        );
        agents.broker.register(
            "agent",
            AgentSpec {
                sandbox: case.sandbox.clone(),
                confined: case.confined,
                ..fake_agent()
            },
        );
        let started = agents.start(1, "agent", json!({}));
        let running = agents.broker.running_count();
        if started.is_ok() {
            agents.line(1);
        }
        let confined = launcher.map_or(0, |l| l.started.lock().unwrap().len());
        match (case.refused, started) {
            (Some(why), Err((_, error))) => {
                assert!(error.contains(why), "{}: {error}", case.label);
                assert_eq!((confined, running), (0, 0), "{}", case.label);
            }
            (None, Ok(_)) => assert_eq!(confined, 1, "{}", case.label),
            (_, started) => panic!("{}: {started:?}", case.label),
        }
    }
    let _ = fs::remove_dir_all(&dir);
}
