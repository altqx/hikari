#![forbid(unsafe_code)]

use crate::recording_launcher::RecordingLauncher;
use hikari_ai::broker::*;
use hikari_ai::sandbox::{SandboxLauncher, SandboxProfile};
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

fn confining_broker(launcher: &Arc<RecordingLauncher>) -> AgentBroker {
    AgentBroker::with_launcher(Some(Arc::clone(launcher) as Arc<dyn SandboxLauncher>))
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
    assert!(env.keys().any(|name| name.eq_ignore_ascii_case("PATH")));
    assert!(!env.contains_key("CARGO_MANIFEST_DIR"));
    broker.kill_all();
}

#[test]
fn broker_refused_arguments_start_nothing() {
    let broker = confining_broker(&Arc::new(RecordingLauncher::new(true, true, "")));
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

#[test]
fn broker_stdio_only_acp_agent_reaches_channel_through_bridge_ending_with_it() {
    let dir = temp_dir("acp-stdio-bridge");
    let broker = confining_broker(&Arc::new(RecordingLauncher::new(true, true, "")));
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
        let broker = AgentBroker::with_launcher(
            launcher
                .clone()
                .map(|launcher| launcher as Arc<dyn SandboxLauncher>),
        );
        broker.register(
            "agent",
            AgentSpec {
                program: fake_bin(),
                sandbox: case.sandbox.clone(),
                confined: case.confined,
                ..AgentSpec::default()
            },
        );
        let started = broker.start("agent", &[], &BTreeMap::new(), "s1");
        let confined = launcher.map_or(0, |l| l.started.lock().unwrap().len());
        match (case.refused, started) {
            (Some(why), Err(error)) => {
                assert!(error.contains(why), "{}: {error}", case.label);
                assert_eq!(confined, 0, "{}", case.label);
            }
            (None, Ok(_)) => assert_eq!(confined, 1, "{}", case.label),
            (_, started) => panic!("{}: {started:?}", case.label),
        }
        broker.kill_all();
    }
    let _ = fs::remove_dir_all(&dir);
}
