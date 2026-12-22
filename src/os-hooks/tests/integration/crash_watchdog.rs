#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hikari_crash_report::{CrashRecord, FREEZE_TYPE, RUST_PANIC_TYPE, parse_strict_crash_record};
use hikari_os_hooks::{
    CRASH_RECORD_FILE, HangWatchdog, HangWatchdogConfig, discover_pending_dumps,
};

const HELPER_BIN: &str = env!("CARGO_BIN_EXE_hikari-os-hooks-test-helper");

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hk-wd-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read_record(path: &Path) -> Option<CrashRecord> {
    let text = fs::read_to_string(path).ok()?;
    parse_strict_crash_record(&text)
}

fn wait_recovered(records: &Arc<Mutex<Vec<CrashRecord>>>, expected: usize) -> Vec<CrashRecord> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let cur = records.lock().unwrap();
        if cur.len() >= expected {
            return cur.clone();
        }
        drop(cur);
        thread::sleep(Duration::from_millis(15));
    }
    records.lock().unwrap().clone()
}

fn appears(path: &Path, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while !path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn an_app_with_a_crash_monitor_always_ends_and_its_monitor_with_it() {
    let fault = if cfg!(windows) {
        "EXCEPTION_ACCESS_VIOLATION"
    } else {
        "SIGSEGV"
    };
    for (how, ends_cleanly, dumps, monitor_was_running, recorded) in [
        ("fault", false, 1, true, Some(fault)),
        ("abort", false, 1, true, Some("SIGABRT")),
        ("panic", false, 0, true, Some(RUST_PANIC_TYPE)),
        ("fault-after-monitor-ended", false, 0, false, None),
        ("exit", true, 0, true, None),
    ] {
        let dir = TempDir::new(how);
        let status = Command::new(HELPER_BIN)
            .arg("monitored")
            .arg(how)
            .arg(&dir.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run the monitored helper");
        assert_eq!(status.success(), ends_cleanly, "{how}: {status}");
        if monitor_was_running {
            assert!(
                appears(&dir.join("monitor-ended.txt"), Duration::from_secs(15)),
                "{how}: the monitor outlived the app"
            );
        }
        assert!(
            !dir.join("child-ended.txt").exists(),
            "{how}: ended only once another child of the app did"
        );
        assert_eq!(
            discover_pending_dumps(&dir.join("dumps")).len(),
            dumps,
            "{how}"
        );
        let record = read_record(&dir.join("dumps").join(CRASH_RECORD_FILE));
        assert_eq!(record.as_ref().map(|r| r.record_type.as_str()), recorded);
        if let Some(record) = record {
            assert_eq!(record.version, "0.1.0-test.1");
            let own = record
                .frames
                .iter()
                .filter(|frame| frame.module.starts_with("hikari-os-hooks-test-helper"))
                .filter(|frame| frame.debug_id.is_some());
            assert!(own.count() >= 3, "{how}: {:?}", record.frames);
        }
    }
}

#[test]
fn quitting_or_a_failed_monitor_while_connecting_leaves_no_process() {
    for how in ["quit-while-connecting", "monitor-ends-early"] {
        let dir = TempDir::new(how);
        let ran = Command::new(HELPER_BIN)
            .arg("monitored")
            .arg(how)
            .arg(&dir.0)
            .stdin(Stdio::null())
            .output()
            .expect("run the monitored helper until it and its monitor have closed their output");
        assert!(ran.status.success(), "{how}: {ran:?}");
        assert!(
            !dir.join("monitor-outlived-app.txt").exists(),
            "{how}: the monitor outlived the app"
        );
    }
}

#[test]
fn quitting_or_a_failed_monitor_while_connecting_leaves_no_process() {
    for how in ["quit-while-connecting", "monitor-ends-early"] {
        let dir = TempDir::new(how);
        let ran = Command::new(HELPER_BIN)
            .arg("monitored")
            .arg(how)
            .arg(&dir.0)
            .stdin(Stdio::null())
            .output()
            .expect("run the monitored helper until it and its monitor have closed their output");
        assert!(ran.status.success(), "{how}: {ran:?}");
        assert!(
            !dir.join("monitor-outlived-app.txt").exists(),
            "{how}: the monitor outlived the app"
        );
    }
}

#[test]
fn overlapping_watchdogs_keep_stack_handler_installed() {
    let dir = TempDir::new("overlap");
    let rec_a = dir.join("a.txt");
    let rec_b = dir.join("b.txt");
    let recovered_a = Arc::new(Mutex::new(Vec::new()));
    let recovered_b = Arc::new(Mutex::new(Vec::new()));
    let cb_a = Arc::clone(&recovered_a);
    let cb_b = Arc::clone(&recovered_b);

    let wd_a = HangWatchdog::start(
        HangWatchdogConfig {
            record_path: rec_a.clone(),
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 200,
            tick_ms: 50,
            start_limit_ms: 120_000,
        },
        Arc::new(move |r| cb_a.lock().unwrap().push(r)),
    );
    let wd_b = HangWatchdog::start(
        HangWatchdogConfig {
            record_path: rec_b.clone(),
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 200,
            tick_ms: 50,
            start_limit_ms: 120_000,
        },
        Arc::new(move |r| cb_b.lock().unwrap().push(r)),
    );
    wd_a.first_frame_shown();
    wd_b.first_frame_shown();
    drop(wd_a);

    thread::sleep(Duration::from_millis(450));
    wd_b.beat();
    let list = wait_recovered(&recovered_b, 1);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].record_type, FREEZE_TYPE);
    assert!(!list[0].frames.is_empty());
}
