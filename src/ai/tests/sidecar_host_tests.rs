#![forbid(unsafe_code)]

use hikari_ai::sidecar_host::*;
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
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

// parity: AiSidecarHostTest.StartsOnTheFirstRequestAndAnswers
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

// parity: AiSidecarHostTest.NoAnswerToInitializeInTimeIsACrash
#[test]
fn sidecar_no_answer_to_initialize_in_time_is_a_crash() {
    let dir = temp_dir("hang-init");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--mode".to_owned(), "hang-init".to_owned()];
    opts.handshake_ms = 120;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));

    let err = host
        .request_sync("echo", json!(1), Duration::from_secs(5))
        .expect_err("must fail handshake timeout");
    assert_eq!(err.error, SidecarError::SidecarLost);
    assert_eq!(host.state(), SidecarState::Idle);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.AStartThatCameWhileTheOwnerWasBusyStillGetsItsHandshake
#[test]
fn sidecar_start_while_owner_busy_still_gets_handshake() {
    let dir = temp_dir("busy-start");
    let mut opts = base_options(&dir);
    opts.handshake_ms = 200;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let (tx, rx) = std::sync::mpsc::channel();
    host.request(
        "echo",
        json!("busy-start"),
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    thread::sleep(Duration::from_millis(260));
    let res = rx.recv_timeout(Duration::from_secs(5)).expect("reply");
    assert_eq!(res.expect("ok"), json!("busy-start"));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.AnInitializeAnswerThatCameWhileTheOwnerWasBusyStillCounts
#[test]
fn sidecar_initialize_answer_while_owner_busy_still_counts() {
    let dir = temp_dir("busy-init");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--mode".to_owned(), "slow-init".to_owned()];
    opts.handshake_ms = 300;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let (tx, rx) = std::sync::mpsc::channel();
    host.request(
        "echo",
        json!("after-slow-init"),
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    thread::sleep(Duration::from_millis(350));
    let res = rx.recv_timeout(Duration::from_secs(5)).expect("reply");
    assert_eq!(res.expect("ok"), json!("after-slow-init"));
    assert_eq!(host.state(), SidecarState::Ready);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.RunsASidecarFromAnotherBuildAndKeepsWhatItReports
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

// parity: AiSidecarHostTest.RefusesASidecarThatNeedsANewerApiUntilReset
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

// parity: AiSidecarHostTest.InitializeCarriesTheAppsApiReference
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

// parity: AiSidecarHostTest.RefusesAnotherProtocolVersion
#[test]
fn sidecar_refuses_another_protocol_version() {
    let dir = temp_dir("proto-v2");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--protocol".to_owned(), "2".to_owned()];
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let err = host
        .request_sync("echo", json!(1), Duration::from_secs(5))
        .expect_err("must refuse protocol 2");
    assert_eq!(err.error, SidecarError::Refused);
    assert_eq!(host.state(), SidecarState::Refused);
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ANonJsonStdoutLineRestartsTheSidecar
#[test]
fn sidecar_non_json_stdout_restarts() {
    let dir = temp_dir("garbage");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    let err = host
        .request_sync("garbage", Value::Null, Duration::from_secs(5))
        .expect_err("garbage loses sidecar");
    assert_eq!(err.error, SidecarError::SidecarLost);
    let ok = host
        .request_sync("echo", json!("restarted"), Duration::from_secs(5))
        .expect("restarts cleanly");
    assert_eq!(ok, json!("restarted"));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ACrashMidCallFailsEveryRequestInFlightWithSidecarLost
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

// parity: AiSidecarHostTest.RestartsWaitLongerAfterEachCrash
#[test]
fn sidecar_restarts_wait_longer_after_each_crash() {
    let dir = temp_dir("backoff");
    let mut opts = base_options(&dir);
    opts.first_backoff_ms = 80;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));

    assert!(
        host.request_sync("crash", Value::Null, Duration::from_secs(5))
            .is_err()
    );
    let t1 = Instant::now();
    assert!(
        host.request_sync("echo", json!(1), Duration::from_secs(5))
            .is_ok()
    );
    let d1 = t1.elapsed();

    assert!(
        host.request_sync("crash", Value::Null, Duration::from_secs(5))
            .is_err()
    );
    let t2 = Instant::now();
    assert!(
        host.request_sync("echo", json!(2), Duration::from_secs(5))
            .is_ok()
    );
    let d2 = t2.elapsed();

    assert!(d1 >= Duration::from_millis(60), "d1={d1:?}");
    assert!(d2 >= Duration::from_millis(140), "d2={d2:?}");
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ThreeCrashesInAMinuteStopTheRestartsAndKeepTheLog
#[test]
fn sidecar_three_crashes_stop_restarts_and_keep_log() {
    let dir = temp_dir("three-crashes");
    let mut opts = base_options(&dir);
    opts.first_backoff_ms = 10;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));

    for i in 1..=3 {
        let marker = format!("boom-{i}");
        let err = host
            .request_sync("crash", json!(&marker), Duration::from_secs(5))
            .expect_err("crash");
        assert_eq!(err.error, SidecarError::SidecarLost);
        let diag = String::from_utf8_lossy(&host.diagnostics()).into_owned();
        assert!(
            diag.contains(&marker),
            "missing {marker} in diagnostics: {diag}"
        );
    }
    assert_eq!(host.state(), SidecarState::Stopped);
    let stopped = host
        .request_sync("echo", json!(1), Duration::from_secs(5))
        .expect_err("must be stopped");
    assert_eq!(stopped.error, SidecarError::Stopped);
    let diag = String::from_utf8_lossy(&host.diagnostics()).into_owned();
    assert!(
        diag.contains("boom-3"),
        "missing boom-3 in diagnostics: {diag}"
    );

    host.reset();
    assert_eq!(host.state(), SidecarState::Idle);
    assert!(
        host.request_sync("echo", json!("back"), Duration::from_secs(5))
            .is_ok()
    );
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ShutdownClosesStdinAndASidecarThatExitsIsNotKilled
#[test]
fn sidecar_shutdown_closes_stdin_and_clean_exit_not_killed() {
    let dir = temp_dir("clean-shutdown");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    assert!(
        host.request_sync("echo", json!(1), Duration::from_secs(5))
            .is_ok()
    );
    let pid = host.process_id().expect("pid");
    host.shutdown();
    assert!(!host.last_shutdown_killed());
    assert_eq!(host.state(), SidecarState::Idle);
    assert!(wait_pid_gone(pid, Duration::from_secs(2)));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ShutdownKillsASidecarThatIgnoresStdinAndItsChildren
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

// parity: AiSidecarHostTest.DestroyingTheHostTakesTheProcessTreeWithIt
#[test]
fn sidecar_drop_takes_process_tree_with_it() {
    let dir = temp_dir("drop-tree");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--mode".to_owned(), "ignore-eof".to_owned()];
    opts.shutdown_ms = 100;
    let (sidecar_pid, child_pid) = {
        let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
        let spawned = host
            .request_sync("spawn", Value::Null, Duration::from_secs(5))
            .expect("spawn");
        (
            host.process_id().expect("sidecar pid"),
            spawned["pid"].as_u64().expect("child pid") as u32,
        )
    };
    assert!(wait_pid_gone(sidecar_pid, Duration::from_secs(3)));
    assert!(wait_pid_gone(child_pid, Duration::from_secs(3)));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.TheSidecarGetsACleanedEnvironmentAndAPrivateWorkingDirectory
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

// parity: AiSidecarHostTest.ASandboxedSidecarAnswersKeepsItsTemporaryFilesInItsWorkFolderAndDiesWithTheHost
#[test]
fn sidecar_sandboxed_keeps_tmp_in_work_folder_and_dies_with_host() {
    let dir = temp_dir("sandbox");
    let mut opts = base_options(&dir);
    opts.sandbox = true;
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
    assert!(wait_pid_gone(pid, Duration::from_secs(3)));
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ASentinelKeyInQtsEnvironmentNeverReachesTheSidecarOrTheLogs
#[test]
fn sidecar_sentinel_key_never_reaches_sidecar_or_logs() {
    let dir = temp_dir("sentinel");
    let sentinel = "HIKARI_SENTINEL_SECRET_KEY_99999";
    let mut env_map = std::env::vars().collect::<std::collections::BTreeMap<String, String>>();
    env_map.insert("HIKARI_TEST_SENTINEL".to_owned(), sentinel.to_owned());
    let mut opts = base_options(&dir);
    opts.environment = Some(env_map);
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    let info = host
        .request_sync("environment", Value::Null, Duration::from_secs(5))
        .expect("environment");
    let dump = serde_json::to_string(&info).expect("dump");
    assert!(!dump.contains(sentinel));
    assert!(!String::from_utf8_lossy(&host.diagnostics()).contains(sentinel));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ApiCallRoundTripsAnHa1ReadAndAWriteUnderTheSidecarsCaller
#[test]
fn sidecar_api_call_round_trips_read_and_write_under_caller() {
    let dir = temp_dir("api-call");
    let api = Arc::new(TestApiHost::new());
    let host = AiSidecarHost::new(
        base_options(&dir),
        Some(api.clone()),
        ApiCaller::new("ai", "Hikari AI", true),
    );

    let read_res = host
        .request_sync(
            "api",
            json!({ "operation": "lines.list", "params": { "limit": 5 } }),
            Duration::from_secs(5),
        )
        .expect("read");
    assert_eq!(read_res["caller"], json!("ai"));
    assert_eq!(read_res["reviewed"], json!(true));
    assert_eq!(read_res["method"], json!("lines.list"));

    let write_res = host
        .request_sync(
            "api",
            json!({ "operation": "document.apply", "params": { "edits": [] } }),
            Duration::from_secs(5),
        )
        .expect("write");
    assert_eq!(write_res["caller"], json!("ai"));
    assert_eq!(write_res["method"], json!("document.apply"));
    assert_eq!(api.calls.lock().unwrap().len(), 2);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ApiCallWithoutTheApiAnswersUnavailable
#[test]
fn sidecar_api_call_without_api_answers_unavailable() {
    let dir = temp_dir("no-api");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    let err = host
        .request_sync(
            "api",
            json!({ "operation": "lines.list", "params": {} }),
            Duration::from_secs(5),
        )
        .expect_err("must fail unavailable");
    assert_eq!(err.error, SidecarError::Remote);
    assert_eq!(err.code, rpc::HIKARI_API_ERROR);
    assert_eq!(err.data["code"], json!(api_errors::UNAVAILABLE));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ACancelledRequestGetsExactlyOneReply
#[test]
fn sidecar_cancelled_request_gets_exactly_one_reply() {
    let dir = temp_dir("cancel-sent");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    assert!(
        host.request_sync("echo", json!("warm"), Duration::from_secs(5))
            .is_ok()
    );

    let count = Arc::new(AtomicUsize::new(0));
    let count_cb = Arc::clone(&count);
    let (tx, rx) = std::sync::mpsc::channel();
    let req_id = host.request(
        "hang",
        Value::Null,
        Box::new(move |res| {
            count_cb.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(res);
        }),
    );
    host.cancel(req_id);
    let res = rx.recv_timeout(Duration::from_secs(5)).expect("reply");
    assert_eq!(res.expect_err("cancelled").error, SidecarError::Cancelled);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(count.load(Ordering::SeqCst), 1);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.ARequestCancelledBeforeTheSidecarIsReadyIsNeverSent
#[test]
fn sidecar_request_cancelled_before_ready_is_never_sent() {
    let dir = temp_dir("cancel-before-ready");
    let mut opts = base_options(&dir);
    opts.arguments = vec!["--mode".to_owned(), "slow-init".to_owned()];
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));

    let (tx, rx) = std::sync::mpsc::channel();
    let req_id = host.request(
        "crash",
        Value::Null,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    host.cancel(req_id);

    let err = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("cancel reply")
        .expect_err("cancelled");
    assert_eq!(err.error, SidecarError::Cancelled);

    let ok = host
        .request_sync("echo", json!("alive"), Duration::from_secs(5))
        .expect("still alive");
    assert_eq!(ok, json!("alive"));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.RequestsOverTheOutstandingLimitAreBusy
#[test]
fn sidecar_requests_over_outstanding_limit_are_busy() {
    let dir = temp_dir("busy-limit");
    let mut opts = base_options(&dir);
    opts.max_outstanding = 2;
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", false));
    assert!(
        host.request_sync("echo", json!("warm"), Duration::from_secs(5))
            .is_ok()
    );

    let r1 = host.request("hang", Value::Null, Box::new(|_| {}));
    let r2 = host.request("hang", Value::Null, Box::new(|_| {}));
    let err = host
        .request_sync("echo", json!(3), Duration::from_secs(5))
        .expect_err("third must be busy");
    assert_eq!(err.error, SidecarError::Busy);
    host.cancel(r1);
    host.cancel(r2);
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

// parity: AiSidecarHostTest.NotificationsReachTheHandler
#[test]
fn sidecar_notifications_reach_the_handler() {
    let dir = temp_dir("notify");
    let host = AiSidecarHost::new(base_options(&dir), None, ApiCaller::new("ai", "AI", false));
    let (tx, rx) = std::sync::mpsc::channel();
    host.on_notification(Arc::new(move |method, params| {
        let _ = tx.send((method.to_owned(), params.clone()));
    }));

    assert!(
        host.request_sync(
            "notify",
            json!({ "method": "session/update", "payload": { "stream": 7, "update": { "kind": "text", "text": "yo" } } }),
            Duration::from_secs(5)
        )
        .is_ok()
    );
    let (method, params) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("notification");
    assert_eq!(method, "session/update");
    assert_eq!(params["stream"], json!(7));
    assert_eq!(params["update"]["text"], json!("yo"));
    host.shutdown();
    let _ = fs::remove_dir_all(&dir);
}
