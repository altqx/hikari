#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use hikari_crash_report::{
    ALWAYS_SEND_SETTING, CrashFrame, CrashRecord, CrashReports, CrashReportsConfig, CrashScrubber,
    DIAGNOSIS_BLOCKED, DIAGNOSIS_BUSY, DIAGNOSIS_STARVED, FREEZE_TYPE, FreezeSendLimit, LOG_CHARS,
    LOG_LINE_CHARS, LogSeverity, NEW_ISSUE_BASE, NOTE_CHARS, RUST_PANIC_TYPE, Report, ReportEvents,
    SLOW_START_TYPE, System, TelemetrySink, Window, conforms_exception, conforms_report,
    diagnose_freeze, freeze_fingerprint, read_crash_record, write_crash_record,
};
use hikari_settings::{MemoryStorage, SettingValue, Settings};
use serde_json::{Map, Value, json};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-crash-report-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    #[cfg(unix)]
    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct FakeTelemetry {
    has_key: bool,
    usage_data: bool,
    queued: Vec<(String, Map<String, Value>)>,
    sent_batches: Vec<ReportEvents>,
    in_flight: Option<ReportEvents>,
}

impl FakeTelemetry {
    fn new(has_key: bool, usage_data: bool) -> Self {
        Self {
            has_key,
            usage_data,
            queued: Vec::new(),
            sent_batches: Vec::new(),
            in_flight: None,
        }
    }

    fn set_usage_data(&mut self, enabled: bool) {
        self.usage_data = enabled;
        if !enabled {
            self.queued.clear();
        }
    }

    fn complete_send(&mut self, ok: bool) {
        if let Some(batch) = self.in_flight.take()
            && ok
        {
            self.sent_batches.push(batch);
        }
    }

    fn sent_events(&self) -> Vec<(String, Map<String, Value>)> {
        self.sent_batches.iter().flatten().cloned().collect()
    }
}

impl TelemetrySink for FakeTelemetry {
    fn active(&self) -> bool {
        self.has_key && self.usage_data
    }

    fn can_send_reports(&self) -> bool {
        self.has_key
    }

    fn capture(&mut self, event: &str, properties: Map<String, Value>) -> bool {
        if !self.active() {
            return false;
        }
        let ok = match event {
            "$exception" => conforms_exception(&properties),
            "crash_report" => conforms_report(&properties),
            _ => false,
        };
        if !ok {
            return false;
        }
        self.queued.push((event.to_owned(), properties));
        true
    }

    fn begin_send_report(&mut self, events: ReportEvents) -> bool {
        if !self.has_key || self.in_flight.is_some() || events.is_empty() {
            return false;
        }
        for (event, props) in &events {
            let ok = match event.as_str() {
                "$exception" => conforms_exception(props),
                "crash_report" => conforms_report(props),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        self.in_flight = Some(events);
        true
    }
}

fn named_frame() -> CrashFrame {
    CrashFrame::named(
        "hikarisub",
        0x1f3a2c,
        0x400000,
        "3a4bd4d0-ff5b-4b31-3a40-e1b9d72f2ec8",
    )
}

fn crash_record_text() -> &'static str {
    "hikari-crash 1\nversion 0.1.0-beta.1\ntype SIGSEGV\nmechanism signal\n\
     frame hikarisub 0x1f3a2c\nframe libQt6Core.so.6 0x2c41b8\nframe other 0x4d2a0\n"
}

fn freeze_record(seconds: u64) -> CrashRecord {
    CrashRecord {
        version: "0.1.0-beta.1".into(),
        record_type: FREEZE_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(seconds),
        frames: vec![CrashFrame::plain("hikarisub", 0x31c0a8)],
        ..CrashRecord::default()
    }
}

fn make_config(
    dir: &TempDir,
    opened: Rc<RefCell<Vec<String>>>,
    copied: Rc<RefCell<Vec<String>>>,
    open_returns: bool,
    now_ms: Rc<Cell<i64>>,
) -> CrashReportsConfig {
    CrashReportsConfig {
        crash_record: Some(dir.join("crash-record.txt")),
        freeze_record: Some(dir.join("hang-record.txt")),
        pending_file: Some(dir.join("crash-report.json")),
        log_tail: Some(dir.join("log-tail.txt")),
        windows: Some(dir.join("windows.json")),
        attachments: Some(dir.join("issue")),
        version: String::from("0.1.0-beta.1"),
        open_url: Box::new(move |url| {
            opened.borrow_mut().push(url.to_owned());
            open_returns
        }),
        copy: Box::new(move |text| {
            copied.borrow_mut().push(text.to_owned());
        }),
        now_ms: Box::new(move || now_ms.get()),
        now_secs: Box::new(|| 1_793_610_000),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((h << 4) | l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(url: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some((_, q)) = url.split_once('?') else {
        return map;
    };
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_owned(), percent_decode(v));
        }
    }
    map
}

fn props_of<'a>(
    events: &'a [(String, Map<String, Value>)],
    name: &str,
) -> Option<&'a Map<String, Value>> {
    events.iter().find(|(e, _)| e == name).map(|(_, p)| p)
}

fn test_uuid() -> String {
    String::from("11111111-2222-4333-8444-555555555555")
}

// parity: CrashReportTest::aCrashReportListsEachWindowsTabsAndTheActiveOne
#[test]
fn a_crash_report_lists_each_windows_tabs_and_the_active_one() {
    let dir = TempDir::new("windows");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = FakeTelemetry::new(false, true);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let copied = Rc::new(RefCell::new(Vec::new()));
    let now = Rc::new(Cell::new(0));
    let windows = vec![
        Window {
            tabs: 3,
            active: false,
        },
        Window {
            tabs: 1,
            active: true,
        },
    ];
    {
        let mut crashed = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::clone(&opened),
                Rc::clone(&copied),
                true,
                Rc::clone(&now),
            ),
        );
        crashed.set_windows(windows.clone());
    }
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(&dir, opened, copied, true, now),
    );
    assert_eq!(reports.pending(), "crash");
    reports.set_windows(vec![Window {
        tabs: 1,
        active: true,
    }]);
    let text = reports.text("start", "");
    assert!(
        text.contains("\n  2 windows · window 1: 3 tabs · window 2 (active): 1 tab\n"),
        "{text}"
    );

    let mut r = Report {
        id: test_uuid(),
        windows: windows.clone(),
        ..Report::default()
    };
    let props = r.report_properties("");
    assert_eq!(
        props["windows"],
        json!([{"tabs": 3, "active": false}, {"tabs": 1, "active": true}])
    );
    let mut win_only = Map::new();
    win_only.insert("windows".into(), props["windows"].clone());
    assert!(conforms_report(&win_only));
    assert_eq!(Report::from_json(&r.to_json()).unwrap().windows, windows);

    r.windows = vec![Window {
        tabs: 2,
        active: false,
    }];
    assert!(!r.report_properties("").contains_key("windows"));

    for bad in [
        json!([{"tabs": 1, "active": true, "title": "Episode 03.ass"}]),
        json!([{"tabs": 1, "active": true}, {"tabs": 2, "active": true}]),
        json!([{"tabs": "3", "active": true}]),
        json!([{"tabs": 1, "active": false}]),
    ] {
        let mut map = Map::new();
        map.insert("windows".into(), bad);
        assert!(!conforms_report(&map));
    }
}

// parity: CrashReportTest::theSystemIsNamedAsPeopleKnowIt
#[test]
fn the_system_is_named_as_people_know_it() {
    assert_eq!(
        System::os_name_of(
            "Omarchy",
            "4.0.0.r7433.g64833fa",
            "linux",
            "7.2.8-10-omarchy"
        ),
        "Omarchy 4.0.0.r7433.g64833fa (Linux 7.2)"
    );
    assert_eq!(
        System::os_name_of("Ubuntu 24.04.1 LTS", "24.04", "linux", "6.8.0-45-generic"),
        "Ubuntu 24.04.1 LTS (Linux 6.8)"
    );
    assert_eq!(
        System::os_name_of("Arch Linux", "unknown", "linux", "6.17.1-arch1-1"),
        "Arch Linux (Linux 6.17)"
    );
    assert_eq!(
        System::os_name_of("Windows 11 Version 24H2", "11", "winnt", "10.0.26100"),
        "Windows 11 Version 24H2"
    );
    assert_eq!(
        System::os_name_of("Odd\nName", "", "linux", ""),
        "Odd Name (Linux)"
    );
    let current = System::current("0.1.0", "", 1, 1.0, "");
    assert!(!current.os_name.is_empty());
    assert!(!current.os_name.starts_with(&format!("{} ", current.os)));
}

// parity: CrashReportTest::aRecoveredSlowStartIsCountedButNotOffered
#[test]
fn a_recovered_slow_start_is_counted_but_not_offered() {
    let dir = TempDir::new("slowstart");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set(ALWAYS_SEND_SETTING, SettingValue::Bool(true));
    let mut telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    let slow = CrashRecord {
        version: "0.1.0-beta.1".into(),
        record_type: SLOW_START_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(24),
        startup: true,
        frames: vec![CrashFrame::plain("hikarisub", 0x31c0a8)],
        ..CrashRecord::default()
    };
    assert!(
        reports
            .freeze_recovered(&mut telemetry, slow.clone())
            .is_none()
    );
    assert!(reports.noticed_freezes().is_empty());
    assert!(!reports.sending());
    let exc = props_of(&telemetry.queued, "$exception").expect("$exception");
    assert_eq!(exc["$exception_list"][0]["type"], SLOW_START_TYPE);
    assert_eq!(exc["freeze_seconds"], 24);
    assert_eq!(exc["freeze_phase"], "startup");

    let mut with_render = Report {
        id: test_uuid(),
        recovered: true,
        record: Some(CrashRecord {
            render_frames: vec![CrashFrame::plain("d3d11.dll", 0x20)],
            ..slow
        }),
        ..Report::default()
    };
    assert!(conforms_exception(&with_render.exception_properties()));
    assert!(
        with_render
            .record_text()
            .starts_with("Slow start\n  The window took 24 s to show")
    );
    with_render.record = None;
    assert_eq!(with_render.kind(), "issue");
}

// parity: CrashReportTest::sendWorksWithUsageDataOff
#[test]
fn send_works_with_usage_data_off() {
    let dir = TempDir::new("send-off");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(false));
    let mut telemetry = FakeTelemetry::new(true, false);
    assert!(!telemetry.active());
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "installer", 2, 1.25, "timing");
    assert!(telemetry.queued.is_empty());
    let note = "It closed when I pressed Play.";
    assert!(reports.send(&mut telemetry, "start", note));
    telemetry.complete_send(true);
    let completion = reports.finish_report_send(true).expect("completion");
    assert!(completion.ok);
    let events = telemetry.sent_events();
    assert_eq!(events.len(), 2);
    let exc = props_of(&events, "$exception").expect("$exception");
    let cr = props_of(&events, "crash_report").expect("crash_report");
    assert_eq!(cr["note"], note);
    assert_eq!(cr["kind"], "crash");
    assert_eq!(cr["report_id"], exc["report_id"]);
    assert_eq!(cr["package"], "installer");
    assert!(settings.borrow().text("privacy.usageDataId").is_empty());
    assert!(telemetry.queued.is_empty());
    assert_eq!(reports.pending(), "");
    assert!(!dir.join("crash-report.json").exists());
    assert!(conforms_exception(exc));
    assert!(conforms_report(cr));
}

// parity: CrashReportTest::sendAfterExceptionAddsOnlyTheReport
#[test]
fn send_after_exception_adds_only_the_report() {
    let dir = TempDir::new("send-after-exc");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    let id = props_of(&telemetry.queued, "$exception").unwrap()["report_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!id.is_empty());
    assert!(reports.send(&mut telemetry, "start", ""));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    let events = telemetry.sent_events();
    assert_eq!(events.len(), 1);
    let cr = props_of(&events, "crash_report").unwrap();
    assert_eq!(cr["report_id"], id);
    assert!(!cr.contains_key("note"));
}

// parity: CrashReportTest::dontSendSendsNothing
#[test]
fn dont_send_sends_nothing() {
    let dir = TempDir::new("dont-send");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let copied = Rc::new(RefCell::new(Vec::new()));
    let now = Rc::new(Cell::new(0));
    {
        let mut reports = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::clone(&opened),
                Rc::clone(&copied),
                true,
                Rc::clone(&now),
            ),
        );
        reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
        reports.dismiss("start");
        assert_eq!(reports.pending(), "");
    }
    assert!(telemetry.sent_batches.is_empty());
    assert!(!dir.join("crash-report.json").exists());
    let next = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(&dir, Rc::clone(&opened), copied, true, now),
    );
    assert_eq!(next.pending(), "");
    assert!(opened.borrow().is_empty());
}

// parity: CrashReportTest::failedSendKeepsTheReport
#[test]
fn failed_send_keeps_the_report() {
    let dir = TempDir::new("failed-send");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    assert!(reports.send(&mut telemetry, "start", ""));
    telemetry.complete_send(false);
    let done = reports.finish_report_send(false).unwrap();
    assert!(!done.ok);
    assert_eq!(reports.pending(), "crash");
    assert!(dir.join("crash-report.json").exists());
}

// parity: CrashReportTest::longNoteAndLogStillSend
#[test]
fn long_note_and_log_still_send() {
    let dir = TempDir::new("long-note");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let line = format!("14:00:00 Info    {}\n", "x".repeat(2000));
    fs::write(dir.join("log-tail.txt"), line.repeat(200)).expect("write log");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    let note = "n".repeat(5000);
    assert!(reports.send(&mut telemetry, "start", &note));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    let events = telemetry.sent_events();
    let cr = props_of(&events, "crash_report").unwrap();
    assert_eq!(cr["note"].as_str().unwrap().chars().count(), NOTE_CHARS);
    let log_field = cr["log"].as_str().unwrap();
    let log_chars = log_field.chars().count();
    assert!(log_chars <= LOG_CHARS);
    assert!(log_chars > LOG_CHARS - LOG_LINE_CHARS - 1);
    for l in log_field.split('\n') {
        assert!(l.chars().count() <= LOG_LINE_CHARS);
    }
    assert!(reports.sent_text().contains(&"n".repeat(NOTE_CHARS)));
    assert!(!reports.sent_text().contains(&"n".repeat(NOTE_CHARS + 1)));
}

// parity: CrashReportTest::newerFreezeOutlivesASend
#[test]
fn newer_freeze_outlives_a_send() {
    let dir = TempDir::new("newer-freeze");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    reports.freeze_recovered(&mut telemetry, freeze_record(12));
    assert!(reports.send(&mut telemetry, "freeze", ""));
    reports.freeze_recovered(&mut telemetry, freeze_record(30));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    assert!(reports.freeze_offered());
    assert_eq!(reports.seconds("freeze"), 30);
    let events = telemetry.sent_events();
    assert_eq!(events.len(), 2);
    assert_eq!(
        props_of(&events, "$exception").unwrap()["freeze_seconds"],
        12
    );
}

// parity: CrashReportTest::usageDataOffResendsTheRecord
#[test]
fn usage_data_off_resends_the_record() {
    let dir = TempDir::new("usage-off-resend");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    assert!(props_of(&telemetry.queued, "$exception").is_some());
    telemetry.set_usage_data(false);
    reports.telemetry_active_changed(false);
    assert!(telemetry.queued.is_empty());
    assert!(reports.send(&mut telemetry, "start", ""));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    assert_eq!(telemetry.sent_batches.len(), 1);
    let events = telemetry.sent_events();
    assert_eq!(events.len(), 2);
    assert!(props_of(&events, "$exception").is_some());
}

// parity: CrashReportTest::reportFilesAreTheUsersAlone
#[test]
fn report_files_are_the_users_alone() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = TempDir::new("private-files");
        let elsewhere = TempDir::new("elsewhere");
        fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
        symlink(elsewhere.path(), dir.join("linked")).expect("symlink");
        fs::write(dir.join("Episode 03.ass"), "[Script Info]\n").expect("write ass");
        let orig_mode = fs::metadata(dir.path()).unwrap().permissions().mode();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(orig_mode | 0o022)).unwrap();

        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let telemetry = FakeTelemetry::new(true, false);
        let mut cfg = make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        );
        cfg.pending_file = Some(dir.join("reports/crash-report.json"));
        cfg.log_tail = Some(dir.join("reports/log-tail.txt"));
        cfg.attachments = Some(dir.join("linked"));
        let mut reports = CrashReports::new(Rc::clone(&settings), &telemetry, cfg);
        let ass_path = dir.join("Episode 03.ass");
        reports.set_current_file(move || Some(ass_path.clone()));
        reports.entry_added("14:00:00", LogSeverity::Info, "", "a line of the Log", "");
        assert!(reports.write_tail());
        reports.begin_issue();
        assert!(reports.zip_subtitle_file().is_none());

        assert!(dir.join("reports/crash-report.json").exists());
        let reports_mode = fs::metadata(dir.join("reports"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(reports_mode, 0o700);
        let parent_mode = fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(parent_mode & 0o022, 0);
        assert!(fs::read_dir(elsewhere.path()).unwrap().next().is_none());
    }
}

// parity: CrashReportTest::linkedReportFilesAreNotRead
#[test]
fn linked_report_files_are_not_read() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("linked-files");
        let elsewhere = TempDir::new("linked-elsewhere");
        let secret = elsewhere.join("secret.txt");
        fs::write(&secret, "14:00:00 Info    Secret Show\n").expect("write secret");
        symlink(&secret, dir.join("log-tail.txt")).expect("symlink log-tail");
        fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");

        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let telemetry = FakeTelemetry::new(true, false);
        {
            let reports = CrashReports::new(
                Rc::clone(&settings),
                &telemetry,
                make_config(
                    &dir,
                    Rc::new(RefCell::new(Vec::new())),
                    Rc::new(RefCell::new(Vec::new())),
                    true,
                    Rc::new(Cell::new(0)),
                ),
            );
            assert_eq!(reports.pending(), "crash");
            assert!(!reports.text("start", "").contains("Secret Show"));
        }
        let _ = fs::remove_file(dir.join("crash-report.json"));
        symlink(&secret, dir.join("crash-report.json")).expect("symlink pending");
        let next = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::new(RefCell::new(Vec::new())),
                Rc::new(RefCell::new(Vec::new())),
                true,
                Rc::new(Cell::new(0)),
            ),
        );
        assert_eq!(next.pending(), "");
    }
}

// parity: CrashReportTest::failedFreezeSendIsKept
#[test]
fn failed_freeze_send_is_kept() {
    let dir = TempDir::new("failed-freeze");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    reports.freeze_recovered(&mut telemetry, freeze_record(12));
    assert!(reports.send(&mut telemetry, "freeze", ""));
    telemetry.complete_send(false);
    let done = reports.finish_report_send(false).unwrap();
    assert_eq!(done.source, "freeze");
    assert!(!done.ok);
    assert!(reports.freeze_offered());
    assert_eq!(reports.seconds("freeze"), 12);
    assert_eq!(reports.pending(), "crash");
}

// parity: CrashReportTest::alwaysSendBusyOffersTheFreeze
#[test]
fn always_send_busy_offers_the_freeze() {
    let dir = TempDir::new("always-busy");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set(ALWAYS_SEND_SETTING, SettingValue::Bool(true));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    assert!(
        reports
            .freeze_recovered(&mut telemetry, freeze_record(12))
            .is_none()
    );
    assert!(reports.sending());
    assert!(reports.noticed_freezes().is_empty());
    assert_eq!(
        reports.freeze_recovered(&mut telemetry, freeze_record(30)),
        Some(30)
    );
    assert_eq!(reports.noticed_freezes(), &[30]);
    telemetry.complete_send(true);
    let done = reports.finish_report_send(true).unwrap();
    assert!(done.automatic && done.ok);
    assert!(reports.freeze_offered());
    assert_eq!(reports.seconds("freeze"), 30);
}

// parity: CrashReportTest::issueTakesWhatTheFormShowed
#[test]
fn issue_takes_what_the_form_showed() {
    let dir = TempDir::new("issue-snapshot");
    let first = dir.join("first.ass");
    let second = dir.join("second.ass");
    fs::write(&first, "[Script Info]\n").expect("write first");
    fs::write(&second, "[Script Info]\n").expect("write second");

    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    let current = Rc::new(RefCell::new(first.clone()));
    let current_reader = Rc::clone(&current);
    reports.set_current_file(move || Some(current_reader.borrow().clone()));
    reports.entry_added("14:00:00", LogSeverity::Info, "", "a line before", "");
    reports.begin_issue();
    *current.borrow_mut() = second;
    reports.entry_added("14:00:01", LogSeverity::Info, "", "a line after", "");

    assert_eq!(reports.subtitle_file_name(), "first.ass");
    assert!(reports.issue_log_text().contains("a line before"));
    assert!(!reports.issue_log_text().contains("a line after"));
    let mut fields = BTreeMap::new();
    fields.insert("what-happened".into(), "It froze".into());
    let md = reports.issue_markdown(&telemetry, "bug", "A bug", &fields, true);
    assert!(!md.contains("a line after"));
    let zip = reports.zip_subtitle_file().expect("zip created");
    assert_eq!(zip.file_name().unwrap().to_str().unwrap(), "first.zip");
    assert!(zip.exists());
    reports.discard_attachments();
    assert!(!zip.exists());
}

// parity: CrashReportTest::multilineEntriesAndBusyLogs
#[test]
fn multiline_entries_and_busy_logs() {
    let dir = TempDir::new("multiline");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.set_known(
        Box::new(Vec::new),
        Box::new(|| vec!["Kenta waits\\Nat the station".into()]),
        None,
    );
    reports.entry_added(
        "14:00:00",
        LogSeverity::Info,
        "",
        "Validation failed: \"private first line\nprivate second line\"",
        "",
    );
    reports.entry_added(
        "14:00:01",
        LogSeverity::Info,
        "",
        "macro printed: Kenta waits\\Nat the station",
        "details \u{201C}secret one\nsecret two\u{201D}",
    );
    let tail = reports.log_tail().join("\n");
    for secret in ["private", "secret", "Kenta"] {
        assert!(!tail.contains(secret), "secret {secret} leaked in:\n{tail}");
    }
    for i in 0..5 {
        reports.entry_added("14:00:02", LogSeverity::Info, "", &format!("line {i}"), "");
    }
    assert!(reports.write_tail());
    assert!(dir.join("log-tail.txt").exists());
}

// parity: CrashReportTest::theTextsAreAskedForAgainOnlyWhenTheirKeyChanges
#[test]
fn the_texts_are_asked_for_again_only_when_their_key_changes() {
    let dir = TempDir::new("texts-key");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    let line = "We'll meet again at the station";
    let asked = Arc::new(AtomicUsize::new(0));
    let rev = Arc::new(AtomicU64::new(1));
    let asked_cb = Arc::clone(&asked);
    let rev_cb = Arc::clone(&rev);
    reports.set_known(
        Box::new(Vec::new),
        Box::new(move || {
            asked_cb.fetch_add(1, Ordering::Relaxed);
            vec![line.to_owned()]
        }),
        Some(Box::new(move || vec![rev_cb.load(Ordering::Relaxed)])),
    );
    for _ in 0..3 {
        reports.entry_added(
            "14:00:00",
            LogSeverity::Info,
            line,
            &format!("said: {line}"),
            &format!("details: {line}"),
        );
    }
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    rev.fetch_add(1, Ordering::Relaxed);
    reports.entry_added("14:00:01", LogSeverity::Info, "", line, "");
    assert_eq!(asked.load(Ordering::Relaxed), 2);
    let tail = reports.log_tail().join("\n");
    assert!(!tail.contains("meet again"), "{tail}");
}

// parity: CrashReportTest::anUnkeyedScrubberHoldsNoTextOnceTheNoticeIsWritten
#[test]
fn an_unkeyed_scrubber_holds_no_text_once_the_notice_is_written() {
    let dir = TempDir::new("unkeyed");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.set_known(
        Box::new(Vec::new),
        Box::new(|| vec!["We'll meet again at the station".into()]),
        None,
    );
    reports.entry_added(
        "14:00:00",
        LogSeverity::Info,
        "We'll meet again at the station",
        "said: We'll meet again at the station",
        "",
    );
    assert_eq!(reports.cached_scrubber_text_count(), 0);
    let tail = reports.log_tail().join("\n");
    assert!(!tail.contains("meet again"), "{tail}");
}

// parity: CrashReportTest::aKeyedScrubberWritesWhatAnUnkeyedOneWrites
#[test]
fn a_keyed_scrubber_writes_what_an_unkeyed_one_writes() {
    let dir = TempDir::new("keyed-vs-unkeyed");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = FakeTelemetry::new(true, true);
    let mut keyed = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    let mut unkeyed_cfg = make_config(
        &dir,
        Rc::new(RefCell::new(Vec::new())),
        Rc::new(RefCell::new(Vec::new())),
        true,
        Rc::new(Cell::new(0)),
    );
    unkeyed_cfg.log_tail = Some(dir.join("unkeyed-log-tail.txt"));
    let mut unkeyed = CrashReports::new(Rc::clone(&settings), &telemetry, unkeyed_cfg);

    let texts = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let rev = Arc::new(AtomicU64::new(0));
    let names = || vec!["Episode 03.ass".into(), "Signs.ass".into()];
    let t1 = Arc::clone(&texts);
    let r1 = Arc::clone(&rev);
    keyed.set_known(
        Box::new(names),
        Box::new(move || t1.lock().unwrap().clone()),
        Some(Box::new(move || vec![r1.load(Ordering::Relaxed)])),
    );
    let t2 = Arc::clone(&texts);
    unkeyed.set_known(
        Box::new(names),
        Box::new(move || t2.lock().unwrap().clone()),
        None,
    );

    let pool = [
        "Kenta waits at the station",
        "{\\an8}Kenta waits",
        "the station",
        "We'll meet again",
        "meet again at dawn",
        "Signs.ass",
        "Opened Episode 03.ass",
        "dawn",
        "ok",
    ];
    let mut seed = 1689u64;
    let mut next_rand = || -> usize {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for _ in 0..600 {
        match next_rand() % 5 {
            0 => {
                let s = pool[next_rand() % pool.len()].to_owned();
                texts.lock().unwrap().push(s);
                rev.fetch_add(1, Ordering::Relaxed);
            }
            1 => {
                let mut g = texts.lock().unwrap();
                if !g.is_empty() {
                    let idx = next_rand() % g.len();
                    g.remove(idx);
                }
                rev.fetch_add(1, Ordering::Relaxed);
            }
            2 => {
                let mut g = texts.lock().unwrap();
                if !g.is_empty() {
                    let idx = next_rand() % g.len();
                    let a = pool[next_rand() % pool.len()];
                    let b = pool[next_rand() % pool.len()];
                    g[idx] = format!("{a} {b}");
                }
                rev.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                let sev = match next_rand() % 3 {
                    0 => LogSeverity::Info,
                    1 => LogSeverity::Warning,
                    _ => LogSeverity::Error,
                };
                let title = if next_rand() % 2 == 1 {
                    pool[next_rand() % pool.len()]
                } else {
                    ""
                };
                let body = format!(
                    "{} / {}",
                    pool[next_rand() % pool.len()],
                    pool[next_rand() % pool.len()]
                );
                let details = if next_rand() % 2 == 1 {
                    format!(
                        "{}\n{}",
                        pool[next_rand() % pool.len()],
                        pool[next_rand() % pool.len()]
                    )
                } else {
                    String::new()
                };
                keyed.entry_added("14:00:00", sev, title, &body, &details);
                unkeyed.entry_added("14:00:00", sev, title, &body, &details);
            }
        }
    }
    assert_eq!(keyed.log_tail(), unkeyed.log_tail());
}

// parity: CrashReportTest::zipTakesOnlyTheNamedFile
#[test]
fn zip_takes_only_the_named_file() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new("zip-named");
        let elsewhere = TempDir::new("zip-elsewhere");
        let named = dir.join("named.ass");
        fs::write(&named, "[Script Info]\n").expect("write named");
        let other = elsewhere.join("other.txt");
        fs::write(&other, "not the subtitle file").expect("write other");

        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let telemetry = FakeTelemetry::new(true, true);
        let mut reports = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::new(RefCell::new(Vec::new())),
                Rc::new(RefCell::new(Vec::new())),
                true,
                Rc::new(Cell::new(0)),
            ),
        );
        let named_cb = named.clone();
        reports.set_current_file(move || Some(named_cb.clone()));
        reports.begin_issue();
        fs::remove_file(&named).expect("remove");
        symlink(&other, &named).expect("symlink");
        assert!(reports.zip_subtitle_file().is_none());

        fs::remove_file(&named).expect("remove link");
        fs::write(&named, "[Script Info]\n").expect("rewrite named");
        reports.begin_issue();
        let zip = reports.zip_subtitle_file().expect("zipped");
        assert_eq!(zip.file_name().unwrap().to_str().unwrap(), "named.zip");
        reports.discard_attachments();
    }
}

// parity: CrashReportTest::freezeSendingAtQuitIsKept
#[test]
fn freeze_sending_at_quit_is_kept() {
    let dir = TempDir::new("freeze-quit");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    {
        let mut reports = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::new(RefCell::new(Vec::new())),
                Rc::new(RefCell::new(Vec::new())),
                true,
                Rc::new(Cell::new(0)),
            ),
        );
        reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
        reports.freeze_recovered(&mut telemetry, freeze_record(12));
        assert!(reports.send(&mut telemetry, "freeze", ""));
        assert!(dir.join("crash-report-sending.json").exists());
    }
    telemetry.complete_send(false);
    {
        let mut next = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::new(RefCell::new(Vec::new())),
                Rc::new(RefCell::new(Vec::new())),
                true,
                Rc::new(Cell::new(0)),
            ),
        );
        assert_eq!(next.pending(), "freeze");
        assert_eq!(next.seconds("start"), 12);
        assert!(!dir.join("crash-report-sending.json").exists());
        next.dismiss("start");
    }
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    reports.freeze_recovered(&mut telemetry, freeze_record(12));
    assert!(reports.send(&mut telemetry, "freeze", ""));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    assert!(!dir.join("crash-report-sending.json").exists());
    assert_eq!(reports.pending(), "");
}

// parity: CrashReportTest::noKeyNoSend
#[test]
fn no_key_no_send() {
    let dir = TempDir::new("no-key");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(false, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    assert!(!telemetry.can_send_reports());
    assert!(!reports.send(&mut telemetry, "start", ""));
    assert!(telemetry.sent_batches.is_empty());
}

// parity: CrashReportTest::alwaysSendSendsAtStart
#[test]
fn always_send_sends_at_start() {
    let dir = TempDir::new("always-start");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set(ALWAYS_SEND_SETTING, SettingValue::Bool(true));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    assert!(reports.started(&mut telemetry, "appimage", 1, 1.0, "editing"));
    telemetry.complete_send(true);
    let done = reports.finish_report_send(true).unwrap();
    assert!(done.automatic);
    assert_eq!(done.kind, "crash");
    assert!(done.ok);
    let events = telemetry.sent_events();
    assert_eq!(events.len(), 2);
    assert!(
        !props_of(&events, "crash_report")
            .unwrap()
            .contains_key("note")
    );
    assert_eq!(reports.pending(), "");
}

// parity: CrashReportTest::recoveredFreezeIsOffered
#[test]
fn recovered_freeze_is_offered() {
    let dir = TempDir::new("freeze-offered");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, true);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    assert_eq!(
        reports.freeze_recovered(&mut telemetry, freeze_record(12)),
        Some(12)
    );
    assert!(reports.freeze_offered());
    assert_eq!(reports.seconds("freeze"), 12);
    let exc = props_of(&telemetry.queued, "$exception").unwrap();
    assert_eq!(exc["$exception_level"], "error");
    assert_eq!(exc["freeze_seconds"], 12);
    assert_eq!(exc["freeze_phase"], "running");
    assert!(conforms_exception(exc));
    reports.dismiss("freeze");
    assert!(!reports.freeze_offered());
}

// parity: CrashReportTest::noSubtitleTextPathOrFileName
#[test]
fn no_subtitle_text_path_or_file_name() {
    let dir = TempDir::new("no-leaks");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, false);
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.set_known(
        Box::new(|| {
            vec![
                "Episode 03.ass".into(),
                "Signs.ass".into(),
                "/home/altq/Videos/Episode 03 [1080p].mkv".into(),
            ]
        }),
        Box::new(|| {
            vec![
                "{\\an8}We'll meet again at the station, Kenta".into(),
                "We'll meet again at the station, Kenta".into(),
            ]
        }),
        None,
    );
    reports.entry_added(
        "14:00:00",
        LogSeverity::Info,
        "",
        "Opened /home/altq/Secret Show/Episode 03.ass (412 lines)",
        "",
    );
    reports.entry_added(
        "14:00:01",
        LogSeverity::Info,
        "",
        "Opened C:\\Users\\altq\\Videos\\Episode 03 [1080p].mkv",
        "",
    );
    reports.entry_added(
        "14:00:02",
        LogSeverity::Warning,
        "Fonts",
        "Font \u{201C}Comic Hand\u{201D} is not installed; using Liberation Sans",
        "",
    );
    reports.entry_added(
        "14:00:03",
        LogSeverity::Info,
        "",
        "Autosaved Signs.ass into /home/altq/.cache/HikariSub/autosave",
        "",
    );
    reports.entry_added(
        "14:00:04",
        LogSeverity::Info,
        "Apply karaoke template",
        "macro printed: We'll meet again at the station, Kenta",
        "",
    );
    reports.entry_added(
        "14:00:05",
        LogSeverity::Info,
        "",
        "Search: no match for \"Kenta\"",
        "",
    );
    reports.entry_added(
        "14:00:06",
        LogSeverity::Info,
        "",
        "Video: 1920\u{00D7}1080, 23.976 fps, 1/2 of the frames are keyframes",
        "",
    );

    let tail = reports.log_tail().join("\n");
    assert!(tail.contains("Opened file1.ass (412 lines)"), "{tail}");
    assert!(tail.contains("Opened file2.mkv"), "{tail}");
    assert!(
        tail.contains("Font \u{201C}\u{2039}font\u{203A}\u{201D} is not installed"),
        "{tail}"
    );
    assert!(
        tail.contains("Autosaved file3.ass into \u{2039}folder\u{203A}"),
        "{tail}"
    );
    assert!(tail.contains("1/2 of the frames"), "{tail}");
    assert!(reports.write_tail());
    let on_disk = fs::read_to_string(dir.join("log-tail.txt")).expect("read tail");

    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let mut next = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    next.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    let text = next.text("start", "");
    assert!(text.contains("Opened file1.ass"), "{text}");
    reports.begin_issue();
    let mut fields = BTreeMap::new();
    fields.insert("what-happened".into(), "It froze".into());
    let issue = reports.issue_markdown(&telemetry, "bug", "A bug", &fields, true);
    assert!(issue.contains("Opened file1.ass"));
    assert!(next.send(&mut telemetry, "start", ""));
    telemetry.complete_send(true);
    assert!(next.finish_report_send(true).unwrap().ok);
    let payload = serde_json::to_string(&telemetry.sent_events()).unwrap();
    assert!(payload.contains("file1.ass"));

    let secrets = [
        "Secret Show",
        "Episode 03",
        "altq",
        "meet again at the station",
        "Kenta",
        "Signs",
        "Comic Hand",
        "/home/",
        "C:\\",
    ];
    for where_text in [&text, &payload, &issue, &on_disk, &tail] {
        let lower = where_text.to_lowercase();
        for secret in secrets {
            assert!(
                !lower.contains(&secret.to_lowercase()),
                "\"{secret}\" leaked in:\n{where_text}"
            );
        }
    }
}

// parity: CrashReportTest::scrubberRules
#[test]
fn scrubber_rules() {
    let long_dash = "-".repeat(64 * 1024);
    let cases = [
        (
            "Saved /home/me/My Subs/ep 1.ass".to_owned(),
            "Saved file1.ass".to_owned(),
        ),
        (
            "Read D:\\Anime\\Show\\op.mkv now".to_owned(),
            "Read file1.mkv now".to_owned(),
        ),
        (
            "Read \\\\nas\\share\\a.wav".to_owned(),
            "Read file1.wav".to_owned(),
        ),
        (
            "Open file:///home/me/x.ass".to_owned(),
            "Open file1.ass".to_owned(),
        ),
        (
            "Folder /home/me/stuff is empty".to_owned(),
            "Folder \u{2039}folder\u{203A} is empty".to_owned(),
        ),
        (
            "Moved to /home/Alice Smith/.local/share/HikariSub now".to_owned(),
            "Moved to \u{2039}folder\u{203A} now".to_owned(),
        ),
        (
            "Moved to C:\\Users\\Alice Smith\\AppData\\Local\\HikariSub".to_owned(),
            "Moved to \u{2039}folder\u{203A}".to_owned(),
        ),
        (
            "In ~/Subs".to_owned(),
            "In \u{2039}folder\u{203A}".to_owned(),
        ),
        (
            "Loaded karaoke.lua".to_owned(),
            "Loaded file1.lua".to_owned(),
        ),
        (
            format!("{long_dash}.q then karaoke.lua"),
            format!("{long_dash}.q then file1.lua"),
        ),
        (
            "a.ass then A.ASS".to_owned(),
            "file1.ass then file1.ass".to_owned(),
        ),
        (
            "No match for \u{201C}hello there\u{201D}".to_owned(),
            "No match for \u{201C}\u{2039}text\u{203A}\u{201D}".to_owned(),
        ),
        (
            "Font 'Arial Black' missing".to_owned(),
            "Font '\u{2039}font\u{203A}' missing".to_owned(),
        ),
        ("Can't open it".to_owned(), "Can't open it".to_owned()),
        ("1/2 done".to_owned(), "1/2 done".to_owned()),
        ("Qt 6.11.2 ready".to_owned(), "Qt 6.11.2 ready".to_owned()),
        (
            "See https://example.org/x".to_owned(),
            "See https://example.org/x".to_owned(),
        ),
    ];
    for (input, expected) in cases {
        let mut scrubber = CrashScrubber::new();
        assert_eq!(scrubber.scrub(&input), expected, "input={input}");
    }
}

// parity: CrashReportTest::githubIssueFromReport
#[test]
fn github_issue_from_report() {
    let dir = TempDir::new("gh-report");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    fs::write(
        dir.join("log-tail.txt"),
        "14:00:00 Info    a line of the Log\n".repeat(200),
    )
    .expect("write log");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, true);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let copied = Rc::new(RefCell::new(Vec::new()));
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::clone(&opened),
            Rc::clone(&copied),
            true,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    let res = reports.open_on_github("start", "It closed.").unwrap();
    assert!(!res.complete);
    assert!(res.opened);
    assert_eq!(opened.borrow().len(), 1);
    let q = parse_query(&opened.borrow()[0]);
    assert_eq!(q.get("template").map(String::as_str), Some("bug.yml"));
    assert_eq!(
        q.get("title").map(String::as_str),
        Some("Crash: SIGSEGV in 0.1.0-beta.1")
    );
    assert!(!q.contains_key("log"));
    assert_eq!(copied.borrow().len(), 1);
    assert!(copied.borrow()[0].contains("### What happened\nIt closed."));
    assert!(copied.borrow()[0].contains("### Crash or freeze report\n```\nCrash\n  SIGSEGV"));
    assert!(copied.borrow()[0].contains("a line of the Log"));
    assert_eq!(reports.pending(), "");
    assert!(telemetry.sent_batches.is_empty());
}

// parity: CrashReportTest::githubWithoutBrowserKeepsTheReport
#[test]
fn github_without_browser_keeps_the_report() {
    let dir = TempDir::new("gh-nobrowser");
    fs::write(dir.join("crash-record.txt"), crash_record_text()).expect("write");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, true);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let copied = Rc::new(RefCell::new(Vec::new()));
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::clone(&opened),
            Rc::clone(&copied),
            false,
            Rc::new(Cell::new(0)),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    let res = reports.open_on_github("start", "It closed.").unwrap();
    assert!(!res.opened);
    assert!(res.complete);
    assert_eq!(opened.borrow().len(), 1);
    assert_eq!(copied.borrow().len(), 1);
    assert!(copied.borrow()[0].contains("### What happened\nIt closed."));
    assert_eq!(reports.pending(), "crash");
    assert!(dir.join("crash-report.json").exists());
}

// parity: CrashReportTest::issueLinksMatchIssueForms
#[test]
fn issue_links_match_issue_forms() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let cases: [(&str, &str, &[&str]); 3] = [
        (
            "bug",
            "bug.yml",
            &["what-happened", "steps", "expected", "system", "log"],
        ),
        ("feature", "feature.yml", &["wanted", "why", "system"]),
        ("question", "question.yml", &["question", "system"]),
    ];
    for (kind, form, ids) in cases {
        let yml = fs::read_to_string(repo_root.join(".github/ISSUE_TEMPLATE").join(form))
            .expect("read issue template");
        let form_ids: Vec<&str> = yml
            .lines()
            .filter_map(|line| {
                let trimmed = line.trim_end_matches('\r');
                if trimmed.starts_with(char::is_whitespace) {
                    trimmed.trim_start().strip_prefix("id: ")
                } else {
                    None
                }
            })
            .collect();

        let dir = TempDir::new(&format!("issue-form-{kind}"));
        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let telemetry = FakeTelemetry::new(true, true);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let copied = Rc::new(RefCell::new(Vec::new()));
        let mut reports = CrashReports::new(
            Rc::clone(&settings),
            &telemetry,
            make_config(
                &dir,
                Rc::clone(&opened),
                Rc::clone(&copied),
                true,
                Rc::new(Cell::new(0)),
            ),
        );
        reports.entry_added("14:00:00", LogSeverity::Info, "", "Opened file1.ass", "");
        reports.begin_issue();
        let mut fields = BTreeMap::new();
        for &id in ids {
            fields.insert(id.to_owned(), format!("text for {id}"));
        }
        let res = reports.open_issue(&telemetry, kind, "A title", &fields, true);
        assert!(res.complete);
        assert_eq!(opened.borrow().len(), 1);
        let url = &opened.borrow()[0];
        let (base, _) = url.split_once('?').unwrap();
        assert_eq!(base, NEW_ISSUE_BASE);
        let q = parse_query(url);
        assert_eq!(q.get("template").map(String::as_str), Some(form));
        assert_eq!(q.get("title").map(String::as_str), Some("A title"));
        for key in q.keys() {
            if key == "template" || key == "title" {
                continue;
            }
            assert!(form_ids.contains(&key.as_str()), "{key} not in {form}");
            assert!(ids.contains(&key.as_str()), "unexpected {key}");
        }
        for &id in ids {
            assert!(q.contains_key(id), "missing {id}");
        }
        assert!(q["system"].starts_with("System\n  HikariSub "));
        assert!(copied.borrow().is_empty());
        reports.copy_issue(&telemetry, kind, "A title", &fields, true);
        assert_eq!(copied.borrow().len(), 1);
        assert!(copied.borrow()[0].starts_with("## A title\n\n### "));
    }
}

// parity: CrashReportTest::recordReadsOnlyItsForm
#[test]
fn record_reads_only_its_form() {
    let dir = TempDir::new("record-form");
    let check = |text: &str| {
        let p = dir.join("crash-record.txt");
        fs::write(&p, text).expect("write");
        read_crash_record(&p).is_some()
    };
    assert!(check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\nframe HikariSub 0x1a2b\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\nframe /home/me/lib.so 0x1a2b\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\nnote hello\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype my words\nmechanism signal\n"
    ));
    assert!(check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_HANG\nmechanism watchdog\nseconds 12\nframe hikarisub 0x1\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\nseconds 12\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism watchdog\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_HANG\nmechanism watchdog\nseconds twelve\n"
    ));
    assert!(check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_HANG\nmechanism watchdog\nseconds 12\nphase startup\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_HANG\nmechanism watchdog\nseconds 12\nphase later\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\nphase startup\n"
    ));
    assert!(check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_SLOW_START\nmechanism watchdog\nseconds 24\nphase startup\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_SLOW_START\nmechanism watchdog\nseconds 24\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype APP_SLOW_START\nmechanism signal\n"
    ));
    assert!(check(
        "hikari-crash 1\nversion 0.1.0\ntype RUST_PANIC\nmechanism panic\nframe hikarisub 0x1\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype RUST_PANIC\nmechanism signal\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism panic\n"
    ));
    assert!(!check(
        "hikari-crash 1\nversion 0.1.0\ntype RUST_PANIC\nmechanism panic\nseconds 3\n"
    ));

    let freeze = CrashRecord {
        version: "0.1.0".into(),
        record_type: FREEZE_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(40),
        frames: vec![
            CrashFrame::plain("hikarisub", 0x31c0a8),
            CrashFrame::plain("other", 0),
        ],
        ..CrashRecord::default()
    };
    let hang_path = dir.join("hang-record.txt");
    assert!(write_crash_record(&hang_path, &freeze));
    let back = read_crash_record(&hang_path).unwrap();
    assert_eq!(back.seconds, Some(40));
    assert!(!back.startup);
    assert_eq!(back.frames.len(), 2);
    assert_eq!(back.frames[0].offset, 0x31c0a8);

    let mut at_start = freeze;
    at_start.startup = true;
    assert!(write_crash_record(&hang_path, &at_start));
    assert!(read_crash_record(&hang_path).unwrap().startup);

    let panicked = CrashRecord {
        version: "0.1.0".into(),
        record_type: RUST_PANIC_TYPE.into(),
        mechanism: "panic".into(),
        frames: vec![CrashFrame::plain("hikarisub", 0x2a10)],
        ..CrashRecord::default()
    };
    let crash_path = dir.join("crash-record.txt");
    assert!(write_crash_record(&crash_path, &panicked));
    let panic_back = read_crash_record(&crash_path).unwrap();
    assert_eq!(panic_back.record_type, RUST_PANIC_TYPE);
    assert_eq!(panic_back.mechanism, "panic");
    assert_eq!(panic_back.frames.len(), 1);
    assert!(!panic_back.is_freeze());

    let head = "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\n";
    assert!(check(&format!(
        "{head}frame hikarisub 0x1a2b 0x400000 3a4bd4d0-ff5b-4b31-3a40-e1b9d72f2ec8\n"
    )));
    assert!(check(&format!(
        "{head}frame HikariSub.exe 0x1a2b 0x7ff6a0000000 0c1033f7-8a6a-4e2c-9b0b-6f2b1f6f8b3e-1\n"
    )));
    assert!(!check(&format!(
        "{head}frame other 0x1a2b 0x400000 3a4bd4d0-ff5b-4b31-3a40-e1b9d72f2ec8\n"
    )));
    assert!(!check(&format!(
        "{head}frame hikarisub 0x1a2b 0x400000 3A4BD4D0-FF5B-4B31-3A40-E1B9D72F2EC8\n"
    )));
    assert!(!check(&format!("{head}frame hikarisub 0x1a2b 0x400000\n")));
    assert!(!check(&format!(
        "{head}frame hikarisub 0x1a2b 0x400000 /tmp/.mount_HikariX/usr/bin/hikarisub\n"
    )));

    let crashed = CrashRecord {
        version: "0.1.0".into(),
        record_type: "SIGSEGV".into(),
        mechanism: "signal".into(),
        frames: vec![named_frame(), CrashFrame::plain("other", 0x4d2a0)],
        ..CrashRecord::default()
    };
    assert!(write_crash_record(&crash_path, &crashed));
    let read = read_crash_record(&crash_path).unwrap();
    assert_eq!(read.frames[0].base, named_frame().base);
    assert_eq!(read.frames[0].debug_id, named_frame().debug_id);
    assert!(read.frames[1].debug_id.is_none());
}

// parity: CrashReportTest::freezeRecordKeepsTheRenderThread
#[test]
fn freeze_record_keeps_the_render_thread() {
    let dir = TempDir::new("render-thread");
    let freeze = CrashRecord {
        version: "0.1.0".into(),
        record_type: FREEZE_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(11),
        frames: vec![CrashFrame::plain("Qt6Core.dll", 0x8263e)],
        render_frames: vec![named_frame(), CrashFrame::plain("d3d11.dll", 0x20)],
        ..CrashRecord::default()
    };
    let hang_path = dir.join("hang-record.txt");
    assert!(write_crash_record(&hang_path, &freeze));
    let back = read_crash_record(&hang_path).unwrap();
    assert_eq!(back.frames.len(), 1);
    assert_eq!(back.render_frames.len(), 2);
    assert_eq!(back.render_frames[0].debug_id, named_frame().debug_id);
    assert_eq!(back.render_frames[1].module, "d3d11.dll");

    let bad_crash = dir.join("crash-record.txt");
    fs::write(
        &bad_crash,
        "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\n\
         frame hikarisub 0x1\nrender-frame hikarisub 0x2\n",
    )
    .expect("write");
    assert!(read_crash_record(&bad_crash).is_none());

    let r = Report {
        id: test_uuid(),
        recovered: true,
        record: Some(back),
        ..Report::default()
    };
    let props = r.exception_properties();
    assert!(conforms_exception(&props));
    let list = props["$exception_list"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["type"], FREEZE_TYPE);
    assert_eq!(list[1]["type"], "APP_HANG_RENDER_THREAD");
    assert_eq!(list[1]["stacktrace"]["frames"].as_array().unwrap().len(), 2);
    assert_eq!(props["$debug_images"].as_array().unwrap().len(), 1);
    assert!(r.record_text().contains("Render thread:\n  #0  hikarisub"));
    let stored = Report::from_json(&r.to_json()).unwrap();
    assert_eq!(stored.exception_properties(), props);

    let mut swapped = props.clone();
    swapped.insert(
        "$exception_list".into(),
        Value::Array(vec![list[1].clone(), list[0].clone()]),
    );
    assert!(!conforms_exception(&swapped));
    let mut three = props.clone();
    three.insert(
        "$exception_list".into(),
        Value::Array(vec![list[0].clone(), list[1].clone(), list[1].clone()]),
    );
    assert!(!conforms_exception(&three));
}

// parity: CrashReportTest::exceptionCarriesDebugImages
#[test]
fn exception_carries_debug_images() {
    let named = named_frame();
    let qt = CrashFrame::named(
        "libQt6Core.so.6",
        0x2c41b8,
        0x7f3a_1000_0000,
        "9b0c4f2e-1d3a-5e6f-7a8b-9c0d1e2f3a4b",
    );
    let r = Report {
        id: test_uuid(),
        record: Some(CrashRecord {
            version: "0.1.0".into(),
            record_type: "SIGSEGV".into(),
            mechanism: "signal".into(),
            frames: vec![
                named.clone(),
                qt.clone(),
                CrashFrame::plain("other", 0x4d2a0),
                CrashFrame::named(
                    named.module.clone(),
                    0x10,
                    named.base.unwrap(),
                    named.debug_id.clone().unwrap(),
                ),
            ],
            ..CrashRecord::default()
        }),
        ..Report::default()
    };
    let props = r.exception_properties();
    assert!(conforms_exception(&props));
    let frames = props["$exception_list"][0]["stacktrace"]["frames"]
        .as_array()
        .unwrap();
    assert_eq!(frames.len(), 4);
    assert_eq!(frames[0]["instruction_addr"], "0x5f3a2c");
    assert_eq!(frames[0]["image_addr"], "0x400000");
    assert_eq!(frames[1]["instruction_addr"], "0x7f3a102c41b8");
    assert!(
        !frames[2]
            .as_object()
            .unwrap()
            .contains_key("instruction_addr")
    );
    let images = props["$debug_images"].as_array().unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(
        images[0],
        json!({
            "code_file": "hikarisub",
            "debug_id": named.debug_id.as_deref().unwrap(),
            "image_addr": "0x400000",
        })
    );
    assert_eq!(images[1]["code_file"], qt.module);

    let with_image = |key: &str, value: Value| {
        let mut p = props.clone();
        let mut list = p["$debug_images"].as_array().unwrap().clone();
        list[0].as_object_mut().unwrap().insert(key.into(), value);
        p.insert("$debug_images".into(), Value::Array(list));
        conforms_exception(&p)
    };
    assert!(with_image("code_file", json!("hikarisub")));
    assert!(!with_image(
        "code_file",
        json!("/tmp/.mount_HikariX/usr/bin/hikarisub")
    ));
    assert!(!with_image(
        "code_file",
        json!("C:\\Users\\me\\HikariSub.exe")
    ));
    assert!(!with_image("code_file", json!("other")));
    assert!(!with_image(
        "debug_id",
        json!("9B0C4F2E-1D3A-5E6F-7A8B-9C0D1E2F3A4B")
    ));
    assert!(!with_image("debug_id", json!("my words")));
    assert!(!with_image("image_addr", json!("4194304")));
    assert!(!with_image("arch", json!("x86_64")));
    let mut no_images = props.clone();
    no_images.insert("$debug_images".into(), json!([]));
    assert!(!conforms_exception(&no_images));

    let with_frame = |index: usize, key: &str, value: Value| {
        let mut p = props.clone();
        p["$exception_list"][0]["stacktrace"]["frames"][index]
            .as_object_mut()
            .unwrap()
            .insert(key.into(), value);
        conforms_exception(&p)
    };
    assert!(with_frame(0, "image_addr", json!("0x400000")));
    assert!(!with_frame(2, "image_addr", json!("0x400000")));
    assert!(!with_frame(2, "instruction_addr", json!("0x44d2a0")));
    assert!(!with_frame(
        0,
        "filename",
        json!("/home/me/hikari/src/main.cpp")
    ));
    assert!(!with_frame(0, "instruction_addr", json!("/tmp/x")));

    let back = Report::from_json(&r.to_json()).unwrap();
    assert_eq!(back.exception_properties(), props);
    let mut stored = r.to_json();
    stored["record"]["frames"][2] = json!([
        "other",
        "0x4d2a0",
        "0x400000",
        named.debug_id.as_deref().unwrap()
    ]);
    assert!(Report::from_json(&stored).is_none());
}

// parity: CrashReportTest::diagnosisReadsTheMachine
#[test]
fn diagnosis_reads_the_machine() {
    let cases = [
        (
            Some(5000),
            Some(4.0),
            Some(9000),
            Some(99),
            Some(DIAGNOSIS_BUSY),
        ),
        (Some(4999), None, None, None, Some(DIAGNOSIS_BLOCKED)),
        (
            Some(2000),
            Some(4.0),
            Some(9000),
            Some(99),
            Some(DIAGNOSIS_BLOCKED),
        ),
        (Some(1999), None, Some(2000), None, Some(DIAGNOSIS_STARVED)),
        (Some(1999), None, Some(1999), None, Some(DIAGNOSIS_BLOCKED)),
        (Some(0), Some(1.5), None, None, Some(DIAGNOSIS_STARVED)),
        (Some(0), Some(1.49), None, None, Some(DIAGNOSIS_BLOCKED)),
        (Some(100), None, None, Some(90), Some(DIAGNOSIS_STARVED)),
        (Some(100), None, None, Some(89), Some(DIAGNOSIS_BLOCKED)),
        (Some(0), None, None, None, Some(DIAGNOSIS_BLOCKED)),
        (None, Some(4.0), Some(9000), Some(99), None),
    ];
    for (cpu, load, stall, mem, expected) in cases {
        assert_eq!(diagnose_freeze(10_000, cpu, load, stall, mem), expected);
        assert_eq!(diagnose_freeze(0, cpu, load, stall, mem), None);
    }
}

// parity: CrashReportTest::freezeRecordCarriesTheDiagnosis
#[test]
fn freeze_record_carries_the_diagnosis() {
    let dir = TempDir::new("diagnosis");
    let freeze = CrashRecord {
        version: "0.1.0".into(),
        record_type: FREEZE_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(12),
        cpu_ms: Some(140),
        load: Some(2.5),
        memory_stall_ms: Some(3100),
        memory_load: Some(91),
        diagnosis: Some(DIAGNOSIS_STARVED.into()),
        frames: vec![CrashFrame::plain("libc.so.6", 0x9a3c4), named_frame()],
        ..CrashRecord::default()
    };
    let hang_path = dir.join("hang-record.txt");
    assert!(write_crash_record(&hang_path, &freeze));
    let back = read_crash_record(&hang_path).unwrap();
    assert_eq!(back.cpu_ms, freeze.cpu_ms);
    assert_eq!(back.load, freeze.load);
    assert_eq!(back.memory_stall_ms, freeze.memory_stall_ms);
    assert_eq!(back.memory_load, freeze.memory_load);
    assert_eq!(back.diagnosis, freeze.diagnosis);

    let check = |text: &str| {
        fs::write(&hang_path, text).expect("write");
        read_crash_record(&hang_path).is_some()
    };
    let hang = "hikari-crash 1\nversion 0.1.0\ntype APP_HANG\nmechanism watchdog\nseconds 12\n";
    let segv = "hikari-crash 1\nversion 0.1.0\ntype SIGSEGV\nmechanism signal\n";
    assert!(check(&format!(
        "{hang}cpu-ms 140\nload 2.50\nmemory-stall-ms 3100\nmemory-load 91\ndiagnosis starved\n"
    )));
    assert!(!check(&format!("{hang}diagnosis lazy\n")));
    assert!(!check(&format!("{hang}load 2.505\n")));
    assert!(!check(&format!("{hang}load -1\n")));
    assert!(!check(&format!("{hang}memory-load 101\n")));
    assert!(!check(&format!("{hang}cpu-ms 1.5\n")));
    for line in [
        "cpu-ms 140\n",
        "load 2.50\n",
        "memory-stall-ms 3\n",
        "memory-load 91\n",
        "diagnosis busy\n",
    ] {
        assert!(!check(&format!("{segv}{line}")), "{line}");
    }

    let r = Report {
        id: test_uuid(),
        recovered: true,
        record: Some(back),
        ..Report::default()
    };
    let props = r.exception_properties();
    assert!(conforms_exception(&props));
    assert_eq!(props["freeze_cpu_ms"], 140);
    assert_eq!(props["freeze_load"], 2.5);
    assert_eq!(props["freeze_memory_stall_ms"], 3100);
    assert_eq!(props["freeze_memory_load"], 91);
    assert_eq!(props["freeze_diagnosis"], "starved");
    assert_eq!(props["$exception_fingerprint"], "APP_HANG running starved");
    assert!(r.record_text().contains(
        "  starved: its thread ran 0.1 s, load 2.50 per CPU, memory stalls 3.1 s, memory 91% in use\n  Main thread:"
    ));
    let stored = Report::from_json(&r.to_json()).unwrap();
    assert_eq!(stored.exception_properties(), props);

    let mut held = r;
    held.exception_held = true;
    held.freezes_skipped = 4;
    held.longest_skipped_seconds = 61;
    let held_back = Report::from_json(&held.to_json()).unwrap();
    assert!(held_back.exception_held);
    let held_props = held_back.exception_properties();
    assert_eq!(held_props["freezes_skipped"], 4);
    assert_eq!(held_props["longest_skipped_seconds"], 61);

    let with = |key: &str, value: Value| {
        let mut p = props.clone();
        p.insert(key.into(), value);
        conforms_exception(&p)
    };
    assert!(!with("freeze_diagnosis", json!("lazy")));
    assert!(!with("freeze_load", json!(-1.0)));
    assert!(!with("freeze_load", json!("2.5")));
    assert!(!with(
        "$exception_fingerprint",
        json!("APP_HANG running starved /home/me")
    ));
    assert!(with("freezes_skipped", json!(3)));
    assert!(!with("freezes_skipped", json!(-1)));
}

// parity: CrashReportTest::freezesWithTheSameDiagnosisAndTopFrameGroup
#[test]
fn freezes_with_the_same_diagnosis_and_top_frame_group() {
    let ours = CrashFrame::plain("hikarisub", 0x31c0a8);
    let one = CrashRecord {
        version: "0.1.0".into(),
        record_type: FREEZE_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(12),
        cpu_ms: Some(9000),
        diagnosis: Some(DIAGNOSIS_BUSY.into()),
        frames: vec![
            CrashFrame::plain("libc.so.6", 0x9a3c4),
            ours.clone(),
            CrashFrame::plain("libQt6Core.so.6", 0x2c41b8),
        ],
        ..CrashRecord::default()
    };
    let mut two = one.clone();
    two.frames = vec![
        CrashFrame::plain("libpthread.so.0", 0x11a0),
        CrashFrame::plain("other", 0x4d2a0),
        ours,
        CrashFrame::plain("hikarisub", 0x10),
    ];
    two.seconds = Some(40);
    assert_eq!(
        freeze_fingerprint(&one),
        "APP_HANG running busy hikarisub+0x31c0a8"
    );
    assert_eq!(freeze_fingerprint(&two), freeze_fingerprint(&one));

    let props_of_rec = |rec: CrashRecord| {
        Report {
            id: test_uuid(),
            recovered: true,
            record: Some(rec),
            ..Report::default()
        }
        .exception_properties()
    };
    let p1 = props_of_rec(one.clone());
    let p2 = props_of_rec(two.clone());
    assert!(conforms_exception(&p2));
    assert_eq!(p2["$exception_fingerprint"], p1["$exception_fingerprint"]);

    let mut blocked = one.clone();
    blocked.diagnosis = Some(DIAGNOSIS_BLOCKED.into());
    assert_ne!(freeze_fingerprint(&blocked), freeze_fingerprint(&one));

    let mut elsewhere = one.clone();
    elsewhere.frames[1].offset = 0x31c0b0;
    assert_ne!(freeze_fingerprint(&elsewhere), freeze_fingerprint(&one));

    let mut at_start = one.clone();
    at_start.startup = true;
    assert_eq!(
        freeze_fingerprint(&at_start),
        "APP_HANG startup busy hikarisub+0x31c0a8"
    );

    let mut starved_one = one.clone();
    let mut starved_two = two;
    starved_one.diagnosis = Some(DIAGNOSIS_STARVED.into());
    starved_two.diagnosis = Some(DIAGNOSIS_STARVED.into());
    starved_two.frames[2].offset = 0x77;
    assert_eq!(freeze_fingerprint(&starved_one), "APP_HANG running starved");
    assert_eq!(
        freeze_fingerprint(&starved_two),
        freeze_fingerprint(&starved_one)
    );

    let mut none_of_ours = one.clone();
    none_of_ours.frames = vec![CrashFrame::plain("libc.so.6", 0x9a3c4)];
    assert_eq!(freeze_fingerprint(&none_of_ours), "APP_HANG running busy");

    let mut undiagnosed = one;
    undiagnosed.diagnosis = None;
    assert!(freeze_fingerprint(&undiagnosed).is_empty());
    assert!(!props_of_rec(undiagnosed).contains_key("$exception_fingerprint"));
}

// parity: CrashReportTest::freezeSendsAreLimitedPerGap
#[test]
fn freeze_sends_are_limited_per_gap() {
    let min = |m: i64| m * 60 * 1000;
    let mut limit = FreezeSendLimit::default();
    let sent = limit.offer(min(0), 12).unwrap();
    assert_eq!(sent.count, 0);
    assert!(limit.offer(min(1), 8).is_none());
    assert!(limit.offer(min(10), 40).is_none());
    assert!(limit.offer(min(30) - 1, 5).is_none());
    let sent = limit.offer(min(30), 7).unwrap();
    assert_eq!(sent.count, 3);
    assert_eq!(sent.longest_seconds, 40);
    assert!(limit.offer(min(31), 4).is_none());
    let sent = limit.offer(min(90), 6).unwrap();
    assert_eq!(sent.count, 1);
    assert_eq!(sent.longest_seconds, 4);
    let sent = limit.offer(min(200), 6).unwrap();
    assert_eq!(sent.count, 0);
}

// parity: CrashReportTest::aFloodOfFreezesSendsOneAndCountsTheRest
#[test]
fn a_flood_of_freezes_sends_one_and_counts_the_rest() {
    let dir = TempDir::new("flood");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut telemetry = FakeTelemetry::new(true, true);
    let now = Rc::new(Cell::new(0i64));
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::clone(&now),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");
    reports.freeze_recovered(&mut telemetry, freeze_record(12));
    now.set(5 * 60 * 1000);
    reports.freeze_recovered(&mut telemetry, freeze_record(30));
    reports.freeze_recovered(&mut telemetry, freeze_record(9));
    let slow = CrashRecord {
        version: "0.1.0-beta.1".into(),
        record_type: SLOW_START_TYPE.into(),
        mechanism: "watchdog".into(),
        seconds: Some(24),
        startup: true,
        frames: vec![CrashFrame::plain("hikarisub", 0x31c0a8)],
        ..CrashRecord::default()
    };
    reports.freeze_recovered(&mut telemetry, slow);
    assert_eq!(reports.noticed_freezes().len(), 3);
    let exceptions: Vec<&Map<String, Value>> = telemetry
        .queued
        .iter()
        .filter(|(e, _)| e == "$exception")
        .map(|(_, p)| p)
        .collect();
    assert_eq!(exceptions.len(), 2);
    assert!(!exceptions[0].contains_key("freezes_skipped"));
    assert_eq!(exceptions[1]["freeze_phase"], "startup");

    now.set(30 * 60 * 1000);
    reports.freeze_recovered(&mut telemetry, freeze_record(15));
    assert_eq!(reports.noticed_freezes().len(), 4);
    let exceptions: Vec<&Map<String, Value>> = telemetry
        .queued
        .iter()
        .filter(|(e, _)| e == "$exception")
        .map(|(_, p)| p)
        .collect();
    assert_eq!(exceptions.len(), 3);
    assert_eq!(exceptions[2]["freeze_seconds"], 15);
    assert_eq!(exceptions[2]["freezes_skipped"], 2);
    assert_eq!(exceptions[2]["longest_skipped_seconds"], 30);
    assert!(conforms_exception(exceptions[2]));
}

// parity: CrashReportTest::aHeldFreezeSendsOnlyItsReport
#[test]
fn a_held_freeze_sends_only_its_report() {
    let dir = TempDir::new("held-freeze");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let _ = settings
        .borrow_mut()
        .set(ALWAYS_SEND_SETTING, SettingValue::Bool(true));
    let mut telemetry = FakeTelemetry::new(true, false);
    let now = Rc::new(Cell::new(0i64));
    let mut reports = CrashReports::new(
        Rc::clone(&settings),
        &telemetry,
        make_config(
            &dir,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
            true,
            Rc::clone(&now),
        ),
    );
    reports.started(&mut telemetry, "appimage", 1, 1.0, "editing");

    let count =
        |t: &FakeTelemetry, event: &str| t.sent_events().iter().filter(|(e, _)| e == event).count();

    reports.freeze_recovered(&mut telemetry, freeze_record(12));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().automatic);

    now.set(5 * 60 * 1000);
    reports.freeze_recovered(&mut telemetry, freeze_record(30));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().automatic);
    assert_eq!(count(&telemetry, "$exception"), 1);
    assert_eq!(count(&telemetry, "crash_report"), 2);

    let _ = settings
        .borrow_mut()
        .set(ALWAYS_SEND_SETTING, SettingValue::Bool(false));
    reports.freeze_recovered(&mut telemetry, freeze_record(9));
    assert!(reports.freeze_offered());
    assert!(reports.send(&mut telemetry, "freeze", ""));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    assert_eq!(count(&telemetry, "$exception"), 1);
    assert_eq!(count(&telemetry, "crash_report"), 3);

    now.set(30 * 60 * 1000);
    reports.freeze_recovered(&mut telemetry, freeze_record(15));
    assert!(reports.send(&mut telemetry, "freeze", ""));
    telemetry.complete_send(true);
    assert!(reports.finish_report_send(true).unwrap().ok);
    assert_eq!(count(&telemetry, "$exception"), 2);
    assert_eq!(count(&telemetry, "crash_report"), 4);

    let sent = telemetry.sent_events();
    let last_exc = sent
        .iter()
        .rev()
        .find(|(e, _)| e == "$exception")
        .map(|(_, p)| p)
        .unwrap();
    assert_eq!(last_exc["freeze_seconds"], 15);
    assert_eq!(last_exc["freezes_skipped"], 2);
    assert_eq!(last_exc["longest_skipped_seconds"], 30);
    assert!(conforms_exception(last_exc));
}
