#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hikari_crash_report::{CrashRecord, FREEZE_TYPE, parse_strict_crash_record};
use hikari_os_hooks::{HangWatchdog, HangWatchdogConfig};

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

// parity: CrashReportTest::crashLeadsToReportAtNextStart
#[test]
fn crash_leads_to_report_at_next_start() {
    for how in ["segfault", "abort", "rust-panic"] {
        let dir = TempDir::new(how);
        let record_path = dir.join("crash-record.txt");
        let status = Command::new(HELPER_BIN)
            .args([
                "crash-probe",
                &record_path.to_string_lossy(),
                "0.1.0-test.1",
                how,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("spawn crash probe");
        assert!(!status.success(), "{how} must exit abnormally");
        let record = read_record(&record_path)
            .unwrap_or_else(|| panic!("expected valid crash record for {how}"));
        assert_eq!(record.version, "0.1.0-test.1");
        assert!(!record.record_type.is_empty());
        assert!(!record.frames.is_empty());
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
