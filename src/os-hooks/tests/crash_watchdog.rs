#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hikari_crash_report::{CrashRecord, FREEZE_TYPE, SLOW_START_TYPE, parse_strict_crash_record};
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

// parity: CrashReportTest::freezeIsRecordedAndRecovered
#[test]
fn freeze_is_recorded_and_recovered() {
    let dir = TempDir::new("freeze-recover");
    let record_path = dir.join("hang-record.txt");
    let recovered = Arc::new(Mutex::new(Vec::new()));
    let recovered_cb = Arc::clone(&recovered);
    let watchdog = HangWatchdog::start(
        HangWatchdogConfig {
            record_path: record_path.clone(),
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 250,
            tick_ms: 50,
            start_limit_ms: 120_000,
        },
        Arc::new(move |rec| recovered_cb.lock().unwrap().push(rec)),
    );
    watchdog.first_frame_shown();
    thread::sleep(Duration::from_millis(600));
    let during = read_record(&record_path).expect("freeze record written while stuck");
    assert_eq!(during.record_type, FREEZE_TYPE);
    assert_eq!(during.mechanism, "watchdog");
    assert!(!during.startup);

    watchdog.beat();
    let list = wait_recovered(&recovered, 1);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].record_type, FREEZE_TYPE);
    assert_eq!(list[0].mechanism, "watchdog");
    assert!(!list[0].frames.is_empty());
    assert!(list[0].diagnosis.is_some());
    assert!(!record_path.exists());
}

// parity: CrashReportTest::aFreezeThatSpinsUsesItsThread
#[test]
fn a_freeze_that_spins_uses_its_thread() {
    let dir = TempDir::new("freeze-spin");
    let record_path = dir.join("hang-record.txt");
    let recovered = Arc::new(Mutex::new(Vec::new()));
    let recovered_cb = Arc::clone(&recovered);
    let watchdog = HangWatchdog::start(
        HangWatchdogConfig {
            record_path,
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 250,
            tick_ms: 50,
            start_limit_ms: 120_000,
        },
        Arc::new(move |rec| recovered_cb.lock().unwrap().push(rec)),
    );
    watchdog.first_frame_shown();
    watchdog.beat();

    let spin_until = Instant::now() + Duration::from_millis(600);
    let mut acc: u64 = 1;
    while Instant::now() < spin_until {
        acc = acc.wrapping_mul(6364136223846793005).wrapping_add(1);
        std::hint::black_box(acc);
    }
    watchdog.beat();

    let list = wait_recovered(&recovered, 1);
    assert_eq!(list.len(), 1);
    assert!(list[0].cpu_ms.is_some_and(|cpu| cpu >= 200));
    assert_eq!(list[0].diagnosis.as_deref(), Some("busy"));
}

// parity: CrashReportTest::freezeRecordsTheRenderThreadToo
#[test]
fn freeze_records_the_render_thread_too() {
    let dir = TempDir::new("freeze-render");
    let record_path = dir.join("hang-record.txt");
    let recovered = Arc::new(Mutex::new(Vec::new()));
    let recovered_cb = Arc::clone(&recovered);
    let watchdog = Arc::new(HangWatchdog::start(
        HangWatchdogConfig {
            record_path,
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 250,
            tick_ms: 50,
            start_limit_ms: 120_000,
        },
        Arc::new(move |rec| recovered_cb.lock().unwrap().push(rec)),
    ));
    watchdog.first_frame_shown();

    let render_ready = Arc::new(AtomicBool::new(false));
    let render_stop = Arc::new(AtomicBool::new(false));
    let wd_render = Arc::clone(&watchdog);
    let ready_c = Arc::clone(&render_ready);
    let stop_c = Arc::clone(&render_stop);
    let render_thread = thread::spawn(move || {
        wd_render.record_render_thread();
        ready_c.store(true, Ordering::Release);
        while !stop_c.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
        }
        wd_render.forget_render_thread();
    });

    while !render_ready.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(600));
    watchdog.beat();

    let list = wait_recovered(&recovered, 1);
    render_stop.store(true, Ordering::Release);
    render_thread.join().expect("join render thread");

    assert_eq!(list.len(), 1);
    assert!(!list[0].frames.is_empty());
    assert!(!list[0].render_frames.is_empty());
}

// parity: CrashReportTest::freezeBeforeTheFirstFrameIsTheStarts
#[test]
fn freeze_before_the_first_frame_is_the_starts() {
    let dir = TempDir::new("freeze-startup");
    let record_path = dir.join("hang-record.txt");
    let recovered = Arc::new(Mutex::new(Vec::new()));
    let recovered_cb = Arc::clone(&recovered);
    let watchdog = HangWatchdog::start(
        HangWatchdogConfig {
            record_path,
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 250,
            tick_ms: 50,
            start_limit_ms: 120_000,
        },
        Arc::new(move |rec| recovered_cb.lock().unwrap().push(rec)),
    );

    thread::sleep(Duration::from_millis(550));
    watchdog.beat();
    let first = wait_recovered(&recovered, 1);
    assert_eq!(first.len(), 1);
    assert!(first[0].startup);
    assert_eq!(first[0].record_type, SLOW_START_TYPE);
    assert!(first[0].cpu_ms.is_some());
    assert!(first[0].diagnosis.is_some());
    #[cfg(windows)]
    {
        assert!(first[0].memory_load.is_some_and(|m| (1..=100).contains(&m)));
        assert!(first[0].load.is_none());
        assert!(first[0].memory_stall_ms.is_none());
    }
    #[cfg(target_os = "linux")]
    {
        assert!(first[0].load.is_some());
        assert!(first[0].memory_load.is_none());
    }

    watchdog.first_frame_shown();
    thread::sleep(Duration::from_millis(550));
    watchdog.beat();
    let both = wait_recovered(&recovered, 2);
    assert_eq!(both.len(), 2);
    assert!(!both[1].startup);
    assert_eq!(both[1].record_type, FREEZE_TYPE);
}

// parity: CrashReportTest::aStartStuckPastItsLimitIsAFreeze
#[test]
fn a_start_stuck_past_its_limit_is_a_freeze() {
    let dir = TempDir::new("start-limit");
    let record_path = dir.join("hang-record.txt");
    let recovered = Arc::new(Mutex::new(Vec::new()));
    let recovered_cb = Arc::clone(&recovered);
    let watchdog = HangWatchdog::start(
        HangWatchdogConfig {
            record_path: record_path.clone(),
            version: "0.1.0-test.1".to_owned(),
            threshold_ms: 250,
            tick_ms: 50,
            start_limit_ms: 1_000,
        },
        Arc::new(move |rec| recovered_cb.lock().unwrap().push(rec)),
    );

    let deadline = Instant::now() + Duration::from_millis(850);
    let mut slow_so_far = None;
    while Instant::now() < deadline {
        if let Some(rec) = read_record(&record_path) {
            slow_so_far = Some(rec);
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let slow = slow_so_far.expect("expected slow-start record before limit");
    assert_eq!(slow.record_type, SLOW_START_TYPE);
    assert!(slow.startup);

    thread::sleep(Duration::from_millis(900));
    watchdog.beat();
    let list = wait_recovered(&recovered, 1);
    assert_eq!(list.len(), 1);
    assert!(list[0].startup);
    assert_eq!(list[0].record_type, FREEZE_TYPE);
    assert!(list[0].seconds.unwrap_or(0) >= 1);
}

// parity: CrashReportTest::freezeKilledLeadsToReportAtNextStart
#[test]
fn freeze_killed_leads_to_report_at_next_start() {
    let dir = TempDir::new("hang-kill");
    let record_path = dir.join("hang-record.txt");
    let mut child = Command::new(HELPER_BIN)
        .args(["hang-kill", &record_path.to_string_lossy(), "0.1.0-test.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn hang-kill probe");

    let deadline = Instant::now() + Duration::from_secs(10);
    while !record_path.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(record_path.exists(), "hang record never appeared");
    thread::sleep(Duration::from_millis(100));
    child.kill().expect("kill hung probe");
    let _ = child.wait();

    let record = read_record(&record_path).expect("hang record persisted after kill");
    assert_eq!(record.record_type, FREEZE_TYPE);
    assert_eq!(record.mechanism, "watchdog");
    assert!(!record.frames.is_empty());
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
