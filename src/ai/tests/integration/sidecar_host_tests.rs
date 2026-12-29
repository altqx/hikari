#![forbid(unsafe_code)]

use crate::recording_launcher::RecordingLauncher;
use hikari_ai::sandbox::{Sandbox, SandboxLauncher, SandboxProfile};
use hikari_ai::sidecar_host::*;
use hikari_ai::{AiApiHost, ApiCaller, ApiError, ApiReply, StillWaiting};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn fake_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar"))
}

fn temp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "hikari-ai-sidecar-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = fs::create_dir_all(&p);
    p
}

fn base_options(dir: &Path) -> SidecarOptions {
    SidecarOptions {
        program: fake_bin(),
        working_directory: Some(dir.join("work")),
        handshake_ms: 5_000,
        shutdown_ms: 1_500,
        first_backoff_ms: 60,
        ..SidecarOptions::default()
    }
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let stat_path = PathBuf::from(format!("/proc/{pid}/stat"));
        let Ok(stat) = fs::read_to_string(stat_path) else {
            return false;
        };
        let Some(rparen) = stat.rfind(')') else {
            return false;
        };
        let state = stat[rparen + 1..].trim().chars().next().unwrap_or('Z');
        state != 'Z' && state != 'X'
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .creation_flags(0x0800_0000)
            .output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        false
    }
}

fn wait_pid_gone(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !pid_alive(pid) {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    !pid_alive(pid)
}

struct TestApiHost {
    calls: Mutex<Vec<(ApiCaller, String, Value)>>,
}

impl TestApiHost {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl AiApiHost for TestApiHost {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        self.calls
            .lock()
            .expect("calls")
            .push((caller.clone(), method.to_owned(), params.clone()));
        Ok(json!({
            "caller": caller.id,
            "label": caller.label,
            "reviewed": caller.reviewed,
            "method": method,
            "params": params,
        }))
    }

    fn api_reference(&self) -> Value {
        json!({
            "version": 1,
            "operations": [{ "name": "lines.list", "access": "read" }],
            "nodes": ["should-be-stripped"]
        })
    }
}

#[test]
fn sidecar_starts_on_first_request_and_answers() {
    let dir = temp_dir("starts");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    assert_eq!(host.state(), SidecarState::Idle);
    assert!(host.process_id().is_none());

    let reply = host
        .request_sync("echo", json!({ "hello": "world" }), Duration::from_secs(5))
        .expect("echo reply");
    assert_eq!(reply, json!({ "hello": "world" }));
    assert_eq!(host.state(), SidecarState::Ready);
    assert!(host.process_id().is_some());
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_runs_another_build_and_keeps_reported_info() {
    let dir = temp_dir("other-build");
    let mut opts = base_options(&dir);
    opts.build_id = "app-build-1".to_owned();
    opts.arguments = vec!["--build-id".to_owned(), "sidecar-build-99".to_owned()];
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    assert!(
        host.request_sync("echo", json!(true), Duration::from_secs(5))
            .is_ok()
    );
    let info = host.info();
    assert_eq!(info.version, "1.2.3-fake");
    assert_eq!(
        info.versions.get("buildId").map(String::as_str),
        Some("sidecar-build-99")
    );
    assert_eq!(
        info.versions.get("runtime").map(String::as_str),
        Some("fake-rust")
    );
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_refuses_newer_api_until_reset() {
    let dir = temp_dir("newer-api");
    let mut opts = base_options(&dir);
    opts.hikari_api_version = 1;
    opts.arguments = vec!["--required-api".to_owned(), "2".to_owned()];
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let err = host
        .request_sync("echo", json!(1), Duration::from_secs(5))
        .expect_err("must refuse newer api");
    assert_eq!(err.error, SidecarError::Refused);
    assert_eq!(host.state(), SidecarState::Refused);

    let err2 = host
        .request_sync("echo", json!(2), Duration::from_secs(5))
        .expect_err("stays refused");
    assert_eq!(err2.error, SidecarError::Refused);

    host.reset();
    assert_eq!(host.state(), SidecarState::Idle);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_initialize_carries_apps_api_reference() {
    let dir = temp_dir("api-ref");
    let api = Arc::new(TestApiHost::new());
    let host = AiSidecarHost::new(
        base_options(&dir),
        Some(api),
        ApiCaller::new("ai", "AI", false),
    );
    let init = host
        .request_sync("init_params", Value::Null, Duration::from_secs(5))
        .expect("init_params");
    assert_eq!(init["protocolVersion"], json!(1));
    assert_eq!(init["hikariApi"]["version"], json!(1));
    assert!(init["hikariApi"].get("nodes").is_none());
    assert_eq!(
        init["hikariApi"]["operations"][0]["name"],
        json!("lines.list")
    );
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_crash_mid_call_fails_every_request_in_flight() {
    let dir = temp_dir("crash-mid");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    assert!(
        host.request_sync("echo", json!("warm"), Duration::from_secs(5))
            .is_ok()
    );

    let (tx1, rx1) = std::sync::mpsc::channel();
    let (tx2, rx2) = std::sync::mpsc::channel();
    host.request(
        "hang",
        Value::Null,
        Box::new(move |r| {
            let _ = tx1.send(r);
        }),
    );
    host.request(
        "crash",
        Value::Null,
        Box::new(move |r| {
            let _ = tx2.send(r);
        }),
    );

    assert_eq!(
        rx1.recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap_err()
            .error,
        SidecarError::SidecarLost
    );
    assert_eq!(
        rx2.recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap_err()
            .error,
        SidecarError::SidecarLost
    );
    assert_eq!(host.outstanding(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_request_made_while_a_lost_sidecar_is_torn_down_is_answered_by_the_next_one() {
    let dir = temp_dir("teardown-request");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    let weak = host.weak();
    let (tx, rx) = std::sync::mpsc::channel();
    let first_loss = Mutex::new(Some(tx));
    host.on_process_ended(Arc::new(move || {
        if let Some(tx) = first_loss.lock().expect("first loss").take() {
            weak.request(
                "echo",
                json!("late"),
                Box::new(move |res| {
                    let _ = tx.send(res);
                }),
            );
        }
    }));
    host.request("crash", Value::Null, Box::new(|_| {}));

    let reply = rx.recv_timeout(Duration::from_secs(10)).expect("a reply");
    assert_eq!(reply.expect("echo"), json!("late"));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_sidecar_that_never_reads_its_input_is_lost_at_the_handshake_deadline() {
    let dir = temp_dir("never-reads");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--mode".to_owned(), "sleep".to_owned()];
    opts.hikari_api = Some(json!({ "operations": "x".repeat(4 << 20) }));
    opts.handshake_ms = 200;
    opts.crash_limit = 1;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));

    let failure = host
        .request_sync("echo", Value::Null, Duration::from_secs(10))
        .expect_err("no handshake");
    assert_eq!(
        failure.message,
        "the sidecar didn't answer initialize in time"
    );
    assert_eq!(host.state(), SidecarState::Stopped);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_shutdown_kills_stubborn_sidecar_and_children() {
    let dir = temp_dir("ignore-eof");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--mode".to_owned(), "ignore-eof".to_owned()];
    opts.shutdown_ms = 120;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let spawned = host
        .request_sync("spawn", Value::Null, Duration::from_secs(5))
        .expect("spawn");
    let child_pid = spawned["pid"].as_u64().expect("child pid") as u32;
    let sidecar_pid = host.process_id().expect("sidecar pid");
    assert!(child_pid > 0);

    host.shutdown();
    assert!(host.last_shutdown_killed());
    assert!(wait_pid_gone(sidecar_pid, Duration::from_secs(3)));
    assert!(wait_pid_gone(child_pid, Duration::from_secs(3)));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_gets_cleaned_env_and_private_working_directory() {
    let dir = temp_dir("clean-env");
    let mut env_map = std::env::vars().collect::<std::collections::BTreeMap<String, String>>();
    env_map.insert("OPENAI_API_KEY".to_owned(), "sk-secret".to_owned());
    env_map.insert("ANTHROPIC_API_KEY".to_owned(), "ant-secret".to_owned());
    let mut opts = base_options(&dir);
    opts.environment = Some(env_map);
    let work_dir = opts.working_directory.clone().expect("work dir");
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));

    let info = host
        .request_sync("environment", Value::Null, Duration::from_secs(5))
        .expect("environment");
    let env_obj = info["environment"].as_object().expect("env object");
    assert!(!env_obj.contains_key("OPENAI_API_KEY"));
    assert!(!env_obj.contains_key("ANTHROPIC_API_KEY"));
    assert!(work_dir.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&work_dir).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_sandboxed_keeps_tmp_in_work_folder_and_dies_with_host() {
    let dir = temp_dir("sandbox");
    let mut opts = base_options(&dir);
    let launcher = Arc::new(RecordingLauncher::new(true, true, ""));
    let profile = SandboxProfile {
        name: "test".to_owned(),
        read_write: vec![dir.join("work")],
        ..SandboxProfile::default()
    };
    opts.sandbox = Some(Sandbox {
        profile: profile.clone(),
        launcher: Arc::clone(&launcher) as Arc<dyn SandboxLauncher>,
    });
    let work_dir = opts.working_directory.clone().expect("work dir");
    let pid = {
        let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
        let info = host
            .request_sync("environment", Value::Null, Duration::from_secs(5))
            .expect("environment");
        let tmp_file = info["tmpFile"].as_str().expect("tmpFile");
        let expected_prefix = work_dir.join("tmp").to_string_lossy().replace('\\', "/");
        assert!(
            tmp_file.starts_with(&expected_prefix),
            "tmpFile={tmp_file} expected prefix {expected_prefix}"
        );
        host.process_id().expect("pid")
    };
    assert_eq!(*launcher.started.lock().unwrap(), vec![profile]);
    assert!(wait_pid_gone(pid, Duration::from_secs(3)));
    let _ = fs::remove_dir_all(&dir);
}

#[derive(Default)]
struct SlowApiHost {
    asked: Mutex<Vec<(StillWaiting, ApiReply)>>,
}

impl AiApiHost for SlowApiHost {
    fn call(&self, _: &ApiCaller, _: &str, _: Value) -> Result<Value, ApiError> {
        panic!("the sidecar's reader must not wait for a call");
    }

    fn submit_while(
        &self,
        _: &ApiCaller,
        _: &str,
        _: Value,
        waiting: StillWaiting,
        done: ApiReply,
    ) {
        self.asked.lock().expect("asked").push((waiting, done));
    }

    fn api_reference(&self) -> Value {
        json!({ "version": 1, "operations": [], "nodes": [] })
    }
}

#[test]
fn a_slow_call_holds_up_no_other_message_and_can_be_cancelled() {
    let dir = temp_dir("slow-call");
    let api = Arc::new(SlowApiHost::default());
    let hikari: Arc<dyn AiApiHost> = api.clone();
    let caller = ApiCaller::new("ai", "AI", false);
    let host = AiSidecarHost::new(base_options(&dir), Some(hikari), caller);
    let (tx, answered) = std::sync::mpsc::channel();
    host.request(
        "api",
        json!({ "operation": "video.frames", "params": {} }),
        Box::new(move |answer| tx.send(answer).expect("the test waits")),
    );
    let ask = |method: &str, params| host.request_sync(method, params, Duration::from_secs(5));
    assert!(ask("echo", json!(1)).is_ok());
    let (waiting, done) = api.asked.lock().expect("asked").pop().expect("the call");
    assert!(waiting());

    let cancel = json!({ "method": "$/cancel_request", "payload": { "requestId": 10_000 } });
    assert!(ask("notify", cancel).is_ok());
    let answer = answered.recv_timeout(Duration::from_secs(5));
    assert!(!waiting());
    done(Ok(json!("too late")));
    assert!(answer.expect("the cancelled call").is_err());
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}
