#![forbid(unsafe_code)]

use hikari_ai::broker::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn fake_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar"))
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

// parity: AgentBrokerTest.QtPicksTheProgramAndOnlyListedVariablesComeFromTheSidecar
#[test]
fn broker_picks_program_and_filters_sidecar_env() {
    let broker = AgentBroker::new();
    let mut fixed = BTreeMap::new();
    fixed.insert("HOST_FIXED".to_owned(), "yes".to_owned());
    broker.register(
        "claude",
        AgentSpec {
            program: fake_bin(),
            environment: fixed,
            allowed_env: BTreeSet::from(["CLAUDE_CODE_ENTRYPOINT".to_owned()]),
            ..AgentSpec::default()
        },
    );

    let (tx, rx) = std::sync::mpsc::channel();
    broker.set_notify(Arc::new(move |method, params| {
        if method == AGENT_OUTPUT {
            let _ = tx.send(params["data"].as_str().unwrap_or("").to_owned());
        }
    }));

    let mut sidecar_env = BTreeMap::new();
    sidecar_env.insert("CLAUDE_CODE_ENTRYPOINT".to_owned(), "sdk".to_owned());
    sidecar_env.insert("EVIL_INJECT".to_owned(), "nope".to_owned());

    let id = broker.start("claude", &[], &sidecar_env, "s1").unwrap();
    broker
        .write(id, r#"{"jsonrpc":"2.0","id":1,"method":"environment"}"#)
        .unwrap();
    let line = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let parsed: Value = serde_json::from_str(line.trim()).unwrap();
    let env = parsed["result"]["environment"].as_object().unwrap();
    assert_eq!(env.get("HOST_FIXED"), Some(&json!("yes")));
    assert_eq!(env.get("CLAUDE_CODE_ENTRYPOINT"), Some(&json!("sdk")));
    assert!(!env.contains_key("EVIL_INJECT"));
    broker.kill_all();
}

// parity: AgentBrokerTest.RefusedArgumentsStartNothing
#[test]
fn broker_refused_arguments_start_nothing() {
    let broker = AgentBroker::new();
    let dir = temp_dir("refused");
    broker.register("claude", claude_agent(fake_bin(), &dir));
    let res = broker.start(
        "claude",
        &["--dangerously-skip-permissions".to_owned()],
        &BTreeMap::new(),
        "s1",
    );
    assert!(res.is_err());
    assert_eq!(broker.running_count(), 0);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AgentBrokerTest.KillingEndsTheAgentAndReportsItsExit
#[test]
fn broker_killing_ends_agent_and_reports_exit() {
    let broker = AgentBroker::new();
    broker.register(
        "a",
        AgentSpec {
            program: fake_bin(),
            ..AgentSpec::default()
        },
    );
    let (tx, rx) = std::sync::mpsc::channel();
    broker.set_notify(Arc::new(move |method, params| {
        if method == AGENT_EXIT {
            let _ = tx.send(params["id"].as_u64().unwrap_or(0));
        }
    }));
    let id = broker.start("a", &[], &BTreeMap::new(), "s1").unwrap();
    assert_eq!(broker.running_count(), 1);
    broker.kill(id);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), id);
    assert_eq!(broker.running_count(), 0);
}

// parity: AgentBrokerTest.KillingAnAgentEndsOnlyItsOwnProcessesAndRunsTheirAfterHooks
#[test]
fn broker_kill_agent_ends_only_own_processes_and_runs_after_hooks() {
    let broker = AgentBroker::new();
    let after_a = Arc::new(AtomicUsize::new(0));
    let after_b = Arc::new(AtomicUsize::new(0));
    let a_c = Arc::clone(&after_a);
    let b_c = Arc::clone(&after_b);
    broker.register(
        "a",
        AgentSpec {
            program: fake_bin(),
            after: Some(Arc::new(move || {
                a_c.fetch_add(1, Ordering::SeqCst);
            })),
            ..AgentSpec::default()
        },
    );
    broker.register(
        "b",
        AgentSpec {
            program: fake_bin(),
            after: Some(Arc::new(move || {
                b_c.fetch_add(1, Ordering::SeqCst);
            })),
            ..AgentSpec::default()
        },
    );
    let _a1 = broker.start("a", &[], &BTreeMap::new(), "s1").unwrap();
    let _a2 = broker.start("a", &[], &BTreeMap::new(), "s2").unwrap();
    let _b1 = broker.start("b", &[], &BTreeMap::new(), "s3").unwrap();
    broker.kill_agent("a");
    assert_eq!(broker.running_for("a"), 0);
    assert_eq!(broker.running_for("b"), 1);
    assert_eq!(after_a.load(Ordering::SeqCst), 2);
    assert_eq!(after_b.load(Ordering::SeqCst), 0);
    broker.kill_all();
    assert_eq!(after_b.load(Ordering::SeqCst), 1);
}

// parity: AgentBrokerTest.AChannelAgentGetsItsOwnToolsChannelForTheSessionUntilItExits
#[test]
fn broker_channel_agent_gets_tools_channel_until_exit() {
    let broker = AgentBroker::new();
    let closed = Arc::new(AtomicBool::new(false));
    let closed_c = Arc::clone(&closed);
    broker.register(
        "acp",
        AgentSpec {
            program: fake_bin(),
            channel: Some(Arc::new(move |sess| {
                let c = Arc::clone(&closed_c);
                Ok(ChannelHandle {
                    url: format!("http://127.0.0.1:42000/mcp/{sess}"),
                    token: "sess-tok".to_owned(),
                    on_close: Some(Box::new(move || c.store(true, Ordering::SeqCst))),
                })
            })),
            ..AgentSpec::default()
        },
    );
    let (tx, rx) = std::sync::mpsc::channel();
    broker.set_notify(Arc::new(move |method, params| {
        if method == AGENT_OUTPUT {
            let _ = tx.send(params["data"].as_str().unwrap_or("").to_owned());
        }
    }));
    let id = broker
        .start("acp", &[], &BTreeMap::new(), "sess-42")
        .unwrap();
    broker
        .write(id, r#"{"jsonrpc":"2.0","id":1,"method":"environment"}"#)
        .unwrap();
    let line = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let parsed: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(
        parsed["result"]["environment"]["HIKARI_MCP_URL"],
        json!("http://127.0.0.1:42000/mcp/sess-42")
    );
    assert!(!closed.load(Ordering::SeqCst));
    broker.kill(id);
    assert!(closed.load(Ordering::SeqCst));
}

// parity: AgentBrokerTest.AnAgentStartsOnlyAfterItsBeforeHookAndItsAfterHookRunsOnceItEnds
#[test]
fn broker_runs_before_hook_and_after_hook_on_end() {
    let broker = AgentBroker::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let fail_before = Arc::new(AtomicBool::new(true));

    let ev_b = Arc::clone(&events);
    let fb = Arc::clone(&fail_before);
    let ev_a = Arc::clone(&events);
    broker.register(
        "hooked",
        AgentSpec {
            program: fake_bin(),
            before: Some(Arc::new(move || {
                ev_b.lock().unwrap().push("before");
                if fb.load(Ordering::SeqCst) {
                    Err("blocked by before".to_owned())
                } else {
                    Ok(())
                }
            })),
            after: Some(Arc::new(move || {
                ev_a.lock().unwrap().push("after");
            })),
            ..AgentSpec::default()
        },
    );

    assert!(broker.start("hooked", &[], &BTreeMap::new(), "s1").is_err());
    assert_eq!(*events.lock().unwrap(), vec!["before"]);

    fail_before.store(false, Ordering::SeqCst);
    let id = broker.start("hooked", &[], &BTreeMap::new(), "s1").unwrap();
    broker.kill(id);
    assert_eq!(*events.lock().unwrap(), vec!["before", "before", "after"]);
}

// parity: AgentBrokerTest.AStdioOnlyAcpAgentReachesTheSessionsChannelThroughTheBridgeThatEndsWithIt
#[test]
fn broker_stdio_only_acp_agent_reaches_channel_through_bridge_ending_with_it() {
    let dir = temp_dir("acp-stdio-bridge");
    let broker = AgentBroker::new();
    let bridge_closed = Arc::new(AtomicBool::new(false));
    let bc = Arc::clone(&bridge_closed);
    let mut spec = acp_agent(fake_bin(), &dir, &dir, "/bin/hikari-bridge", true);
    spec.arguments = Vec::new();
    spec.channel = Some(Arc::new(move |_| {
        let c = Arc::clone(&bc);
        Ok(ChannelHandle {
            url: "http://127.0.0.1:43000/mcp".to_owned(),
            token: "t".to_owned(),
            on_close: Some(Box::new(move || c.store(true, Ordering::SeqCst))),
        })
    }));
    broker.register("stdio-acp", spec);

    let (tx, rx) = std::sync::mpsc::channel();
    broker.set_notify(Arc::new(move |method, params| {
        if method == AGENT_OUTPUT {
            let _ = tx.send(params["data"].as_str().unwrap_or("").to_owned());
        }
    }));
    let id = broker
        .start("stdio-acp", &[], &BTreeMap::new(), "s1")
        .unwrap();
    broker
        .write(
            id,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        )
        .unwrap();
    let _ = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!bridge_closed.load(Ordering::SeqCst));
    broker.kill(id);
    assert!(bridge_closed.load(Ordering::SeqCst));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AgentBrokerTest.AnAgentWhoseLowRightsHelperIsMissingIsRefusedWithWhy
#[test]
fn broker_missing_low_rights_helper_refused_with_why() {
    let broker = AgentBroker::new();
    broker.register(
        "sb",
        AgentSpec {
            program: fake_bin(),
            sandbox: Some(SandboxProfile {
                read: Vec::new(),
                read_write: Vec::new(),
                helper: Some(PathBuf::from("/nonexistent/hikari-low-rights-helper")),
            }),
            ..AgentSpec::default()
        },
    );
    let err = broker.start("sb", &[], &BTreeMap::new(), "s1").unwrap_err();
    assert!(err.contains("missing"));
}

// parity: AgentBrokerTest.AnAgentWhoseLowRightsHelperFailsEndsSayingWhy
#[test]
fn broker_failing_low_rights_helper_ends_saying_why() {
    let dir = temp_dir("fail-helper");
    let broker = AgentBroker::new();
    #[cfg(unix)]
    let helper = {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("helper.sh");
        fs::write(&p, "#!/bin/sh\necho 'userns disabled' >&2\nexit 1\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    #[cfg(windows)]
    let helper = {
        let p = dir.join("helper.cmd");
        fs::write(&p, "@echo userns disabled 1>&2\r\n@exit /b 1\r\n").unwrap();
        p
    };
    broker.register(
        "sb",
        AgentSpec {
            program: fake_bin(),
            sandbox: Some(SandboxProfile {
                read: Vec::new(),
                read_write: Vec::new(),
                helper: Some(helper),
            }),
            ..AgentSpec::default()
        },
    );
    let err = broker.start("sb", &[], &BTreeMap::new(), "s1").unwrap_err();
    assert!(err.contains("userns disabled"));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AgentBrokerTest.AnAgentRunsInItsOwnSandbox
#[test]
fn broker_agent_runs_in_its_own_sandbox() {
    let dir = temp_dir("sandbox-run");
    let broker = AgentBroker::new();
    broker.register(
        "sb",
        AgentSpec {
            program: fake_bin(),
            working_directory: Some(dir.clone()),
            sandbox: Some(SandboxProfile {
                read: vec![fake_bin()],
                read_write: vec![dir.clone()],
                helper: None,
            }),
            ..AgentSpec::default()
        },
    );
    let (tx, rx) = std::sync::mpsc::channel();
    broker.set_notify(Arc::new(move |method, params| {
        if method == AGENT_OUTPUT {
            let _ = tx.send(params["data"].as_str().unwrap_or("").to_owned());
        }
    }));
    let id = broker.start("sb", &[], &BTreeMap::new(), "s1").unwrap();
    broker
        .write(id, r#"{"jsonrpc":"2.0","id":1,"method":"environment"}"#)
        .unwrap();
    let line = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let parsed: Value = serde_json::from_str(line.trim()).unwrap();
    let tmp_file = parsed["result"]["tmpFile"].as_str().unwrap_or("");
    let expected = dir.join("tmp").to_string_lossy().replace('\\', "/");
    assert!(
        tmp_file.starts_with(&expected),
        "tmp_file={tmp_file} expected={expected}"
    );
    broker.kill_all();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn broker_kill_waits_for_inflight_finalization() {
    let broker = AgentBroker::new();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let closed = Arc::new(AtomicBool::new(false));
    let after_ran = Arc::new(AtomicBool::new(false));
    let closed_c = Arc::clone(&closed);
    let after_c = Arc::clone(&after_ran);
    broker.register(
        "acp",
        AgentSpec {
            program: fake_bin(),
            channel: Some(Arc::new(move |sess| {
                let c = Arc::clone(&closed_c);
                let tx = entered_tx.clone();
                Ok(ChannelHandle {
                    url: format!("http://127.0.0.1:42000/mcp/{sess}"),
                    token: "sess-tok".to_owned(),
                    on_close: Some(Box::new(move || {
                        let _ = tx.send(());
                        std::thread::sleep(Duration::from_millis(60));
                        c.store(true, Ordering::SeqCst);
                    })),
                })
            })),
            after: Some(Arc::new(move || {
                after_c.store(true, Ordering::SeqCst);
            })),
            ..AgentSpec::default()
        },
    );
    let id = broker
        .start("acp", &[], &BTreeMap::new(), "sess-race")
        .unwrap();
    broker
        .write(id, r#"{"jsonrpc":"2.0","id":1,"method":"crash"}"#)
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    broker.kill(id);
    assert!(closed.load(Ordering::SeqCst));
    assert!(after_ran.load(Ordering::SeqCst));
}
