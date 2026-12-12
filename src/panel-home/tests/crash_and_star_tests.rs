use gpui::AppContext as _;
use hikari_crash_report::{
    CrashFrame, CrashRecord, CrashReports, CrashReportsConfig, FREEZE_TYPE, LogSeverity,
    ReportEvents, TelemetrySink,
};
use hikari_document::{Command, DocumentStore, DraftChange, ReloadTarget, load_ass_file_sync};
use hikari_i18n::I18n;
use hikari_panel_home::{
    CrashNoticeSeverity, CrashReportSessionController, FirstFrameWatchdog, FirstFrameWatchedView,
    StarPromptUiController,
};
use hikari_settings::{MemoryStorage, SettingValue, Settings, ids};
use hikari_telemetry::{
    Analytics, AnalyticsConfig, BatchRequest, BatchResponse, BatchTransport, REPOSITORY_URL,
    StarPrompt, StarPromptConfig,
};
use hikari_theme::BuiltinTheme;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const TEST_VERSION: &str = "0.1.0-beta.7";

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-crash-star-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        Self { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Default)]
struct MockTelemetry {
    active: bool,
    can_send: bool,
    sent_events: Vec<(String, Map<String, Value>)>,
}

impl TelemetrySink for MockTelemetry {
    fn active(&self) -> bool {
        self.active
    }

    fn can_send_reports(&self) -> bool {
        self.can_send
    }

    fn capture(&mut self, event: &str, properties: Map<String, Value>) -> bool {
        self.sent_events.push((event.to_owned(), properties));
        true
    }

    fn begin_send_report(&mut self, events: ReportEvents) -> bool {
        self.sent_events.extend(events);
        true
    }
}

impl MockTelemetry {
    fn event_names(&self) -> Vec<String> {
        self.sent_events.iter().map(|(n, _)| n.clone()).collect()
    }
}

#[derive(Default)]
struct NoopTransport;

impl BatchTransport for NoopTransport {
    fn post(&mut self, _request: BatchRequest) -> BatchResponse {
        BatchResponse::Status(200)
    }
}

fn crash_record_text() -> String {
    format!(
        "hikari-crash 1\nversion {TEST_VERSION}\ntype SIGSEGV\nmechanism signal\n\
         frame hikarisub 0x1f3a2c\nframe libQt6Core.so.6 0x2c41b8\nframe other 0x4d2a0\n"
    )
}

fn write_ass(path: &Path, text: &str) {
    let content = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
    );
    fs::write(path, content).expect("write ass");
}

type SharedStrings = Rc<RefCell<Vec<String>>>;

fn build_crash_harness(
    dir: &TempDirGuard,
    usage_data: bool,
    always_send: bool,
) -> (
    CrashReportSessionController<MemoryStorage>,
    MockTelemetry,
    SharedStrings,
    SharedStrings,
) {
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    {
        let mut s = settings.borrow_mut();
        let _ = s.set(ids::PRIVACY_USAGE_DATA, SettingValue::Bool(usage_data));
        let _ = s.set(
            ids::PRIVACY_ALWAYS_SEND_CRASH_REPORTS,
            SettingValue::Bool(always_send),
        );
    }
    let opened = Rc::new(RefCell::new(Vec::new()));
    let copied = Rc::new(RefCell::new(Vec::new()));
    let opened_cb = Rc::clone(&opened);
    let copied_cb = Rc::clone(&copied);

    let telemetry = MockTelemetry {
        active: usage_data,
        can_send: true,
        sent_events: Vec::new(),
    };
    let config = CrashReportsConfig {
        crash_record: Some(dir.path("crash-record.txt")),
        freeze_record: Some(dir.path("hang-record.txt")),
        pending_file: Some(dir.path("crash-report.json")),
        log_tail: Some(dir.path("log-tail.txt")),
        attachments: Some(dir.path("issue-report")),
        version: TEST_VERSION.to_owned(),
        open_url: Box::new(move |url| {
            opened_cb.borrow_mut().push(url.to_owned());
            true
        }),
        copy: Box::new(move |text| {
            copied_cb.borrow_mut().push(text.to_owned());
        }),
        ..CrashReportsConfig::default()
    };
    let reports = CrashReports::new(Rc::clone(&settings), &telemetry, config);
    let controller = CrashReportSessionController::new(reports, settings, I18n::bundled());
    (controller, telemetry, opened, copied)
}

fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// parity: CrashReportSessionTest::crashWindowSendsOnlyOnSendReport
#[test]
fn crash_window_sends_only_on_send_report() {
    let dir = TempDirGuard::new("send-on-click");
    fs::write(dir.path("crash-record.txt"), crash_record_text()).expect("write crash");
    let (mut ctrl, mut telemetry, _opened, _copied) = build_crash_harness(&dir, false, false);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");

    assert!(ctrl.crash_dialog().visible);
    assert_eq!(ctrl.crash_dialog().title, "HikariSub closed unexpectedly");
    assert!(
        ctrl.crash_dialog()
            .headline
            .starts_with("HikariSub crashed ")
    );
    assert!(ctrl.crash_dialog().send_visible);
    assert!(!ctrl.crash_dialog().expanded);

    ctrl.set_crash_note("I had just switched to the Perspective tool.");
    ctrl.set_crash_expanded(true);
    let shown = ctrl.crash_dialog().report_text.clone();
    assert!(shown.starts_with("Note\n  I had just switched"), "{shown}");
    assert!(
        shown.contains(&format!("SIGSEGV (signal) in {TEST_VERSION}")),
        "{shown}"
    );
    assert!(shown.contains("#0  hikarisub"), "{shown}");
    assert!(telemetry.sent_events.is_empty());

    assert!(ctrl.send_crash_report(&mut telemetry));
    assert_eq!(telemetry.event_names(), vec!["$exception", "crash_report"]);
    assert!(!ctrl.crash_dialog().visible);
    assert_eq!(
        telemetry.sent_events[1]
            .1
            .get("note")
            .and_then(Value::as_str),
        Some("I had just switched to the Perspective tool.")
    );
    assert_eq!(ctrl.notices()[0].title, "Crash report sent. Thank you.");
    assert!(ctrl.reports().pending().is_empty());
    assert!(!dir.path("crash-report.json").exists());
}

// parity: CrashReportSessionTest::dontSendSendsNothing
#[test]
fn dont_send_sends_nothing() {
    let dir = TempDirGuard::new("dont-send");
    fs::write(dir.path("crash-record.txt"), crash_record_text()).expect("write crash");
    let (mut ctrl, mut telemetry, opened, _copied) = build_crash_harness(&dir, false, false);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");

    assert!(ctrl.crash_dialog().visible);
    ctrl.dont_send_crash_report();
    assert!(!ctrl.crash_dialog().visible);
    assert!(ctrl.reports().pending().is_empty());
    assert!(!dir.path("crash-report.json").exists());
    assert!(!dir.path("crash-record.txt").exists());
    assert!(telemetry.sent_events.is_empty());
    assert!(opened.borrow().is_empty());
}

// parity: CrashReportSessionTest::openGitHubIssueOpensTheBugForm
#[test]
fn open_github_issue_opens_the_bug_form() {
    let dir = TempDirGuard::new("open-gh");
    fs::write(dir.path("crash-record.txt"), crash_record_text()).expect("write crash");
    let (mut ctrl, mut telemetry, opened, _copied) = build_crash_harness(&dir, false, false);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");

    assert!(ctrl.crash_dialog().visible);
    assert!(ctrl.open_crash_on_github());
    assert!(!ctrl.crash_dialog().visible);
    let urls = opened.borrow();
    assert_eq!(urls.len(), 1);
    assert_eq!(
        query_param(&urls[0], "template").as_deref(),
        Some("bug.yml")
    );
    assert!(
        query_param(&urls[0], "crash-report")
            .unwrap_or_default()
            .contains("SIGSEGV")
    );
    assert!(telemetry.sent_events.is_empty());
}

// parity: CrashReportSessionTest::alwaysSendOpensNoWindow
#[test]
fn always_send_opens_no_window() {
    let dir = TempDirGuard::new("always-send");
    fs::write(dir.path("crash-record.txt"), crash_record_text()).expect("write crash");
    let (mut ctrl, mut telemetry, _opened, _copied) = build_crash_harness(&dir, false, true);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");

    assert_eq!(telemetry.event_names(), vec!["$exception", "crash_report"]);
    assert!(!ctrl.crash_dialog().visible);
    assert_eq!(
        ctrl.notices()[0].title,
        "HikariSub closed unexpectedly. A crash report was sent."
    );
    assert!(ctrl.trigger_notice_action(0));
    assert!(ctrl.crash_dialog().visible);
    assert!(ctrl.crash_dialog().close_visible);
    assert!(!ctrl.crash_dialog().send_visible);
    assert!(ctrl.crash_dialog().report_text.contains("SIGSEGV"));
    ctrl.close_crash_dialog();
    assert!(!ctrl.crash_dialog().visible);
}

// parity: CrashReportSessionTest::freezeNoticeOpensReportAFreeze
#[test]
fn freeze_notice_opens_report_a_freeze() {
    let dir = TempDirGuard::new("freeze-notice");
    let (mut ctrl, mut telemetry, _opened, _copied) = build_crash_harness(&dir, true, false);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");

    let record = CrashRecord {
        version: TEST_VERSION.to_owned(),
        record_type: FREEZE_TYPE.to_owned(),
        mechanism: "watchdog".to_owned(),
        seconds: Some(12),
        frames: vec![
            CrashFrame::plain("libc.so.6", 0x10b2fd),
            CrashFrame::plain("hikarisub", 0x31c0a8),
        ],
        ..CrashRecord::default()
    };
    ctrl.freeze_recovered(&mut telemetry, record);
    assert_eq!(
        ctrl.notices()[0].title,
        "HikariSub stopped responding for 12 seconds"
    );
    assert_eq!(ctrl.notices()[0].severity, CrashNoticeSeverity::Warning);

    assert!(ctrl.trigger_notice_action(0));
    assert!(ctrl.crash_dialog().visible);
    assert_eq!(ctrl.crash_dialog().title, "Report a freeze");
    assert!(
        ctrl.crash_dialog()
            .headline
            .starts_with("HikariSub stopped responding for 12 seconds")
    );
    ctrl.set_crash_expanded(true);
    assert!(
        ctrl.crash_dialog()
            .report_text
            .contains("The window did not respond for 12 s"),
        "{}",
        ctrl.crash_dialog().report_text
    );
    ctrl.dont_send_crash_report();
    assert!(!ctrl.crash_dialog().visible);
    assert!(!ctrl.reports().freeze_offered());
}

// parity: CrashReportSessionTest::theScrubbedTextsFollowEveryChangeToTheOpenFiles
#[test]
fn the_scrubbed_texts_follow_every_change_to_the_open_files() {
    let dir = TempDirGuard::new("scrub-live");
    write_ass(&dir.path("known.ass"), "first secret line");
    write_ass(&dir.path("second.ass"), "second file secret");

    let (mut ctrl, mut telemetry, _opened, _copied) = build_crash_harness(&dir, true, false);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");
    let store = Arc::new(Mutex::new(DocumentStore::new()));
    let open_ids = Arc::new(Mutex::new(Vec::new()));
    ctrl.bind_document_store(Arc::clone(&store), Arc::clone(&open_ids));

    let is_scrubbed = |ctrl: &mut CrashReportSessionController<MemoryStorage>, text: &str| {
        ctrl.log_entry(LogSeverity::Info, &format!("quoted: {text}"));
        ctrl.reports()
            .log_tail()
            .last()
            .is_some_and(|line| line.ends_with("quoted: ‹text›"))
    };

    let staged = load_ass_file_sync(&dir.path("known.ass"), None).expect("load known");
    let known = store.lock().unwrap().activate(staged).expect("activate");
    open_ids.lock().unwrap().push(known);
    assert!(is_scrubbed(&mut ctrl, "first secret line"));

    write_ass(&dir.path("known.ass"), "reloaded secret two");
    let (generation, revision) = {
        let s = store.lock().unwrap();
        (s.generation(known), s.session(known).unwrap().revision())
    };
    let staged_reload = load_ass_file_sync(
        &dir.path("known.ass"),
        Some(ReloadTarget {
            document: known,
            expected_generation: generation,
            expected_revision: revision,
        }),
    )
    .expect("reload");
    store
        .lock()
        .unwrap()
        .activate(staged_reload)
        .expect("activate reload");
    assert!(is_scrubbed(&mut ctrl, "reloaded secret two"));

    let line_id = store
        .lock()
        .unwrap()
        .session(known)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    {
        let mut s = store.lock().unwrap();
        let sess = s.session_mut(known).unwrap();
        assert!(sess.edit_draft(
            line_id,
            &DraftChange {
                text: Some(b"edited secret three".to_vec()),
                ..DraftChange::default()
            }
        ));
        assert!(sess.commit_draft());
    }
    assert!(is_scrubbed(&mut ctrl, "edited secret three"));

    {
        let mut s = store.lock().unwrap();
        let sess = s.session_mut(known).unwrap();
        assert!(sess.edit_draft(
            line_id,
            &DraftChange {
                text: Some(b"edited secret four".to_vec()),
                ..DraftChange::default()
            }
        ));
        assert!(sess.commit_draft());
    }
    assert!(is_scrubbed(&mut ctrl, "edited secret four"));

    assert!(store.lock().unwrap().session_mut(known).unwrap().undo());
    assert!(is_scrubbed(&mut ctrl, "edited secret three"));
    assert!(store.lock().unwrap().session_mut(known).unwrap().redo());
    assert!(is_scrubbed(&mut ctrl, "edited secret four"));

    {
        let mut s = store.lock().unwrap();
        let sess = s.session_mut(known).unwrap();
        let rev = sess.revision();
        let mut touches = BTreeSet::new();
        touches.insert(line_id);
        let cmd = Command::new(
            b"Replace all".to_vec(),
            rev,
            touches,
            false,
            Box::new(move |doc: &mut hikari_document::SubtitleDocument| {
                let Some(existing) = doc.line(line_id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.text = b"replaced secret five".to_vec();
                doc.replace_line(next.into())
            }),
        );
        assert!(sess.run(cmd).is_ok());
    }
    assert!(is_scrubbed(&mut ctrl, "replaced secret five"));

    let staged_second = load_ass_file_sync(&dir.path("second.ass"), None).expect("load second");
    let second = store
        .lock()
        .unwrap()
        .activate(staged_second)
        .expect("activate 2");
    open_ids.lock().unwrap().push(second);
    assert_ne!(second, known);
    assert!(is_scrubbed(&mut ctrl, "second file secret"));

    assert!(store.lock().unwrap().close(second));
    open_ids.lock().unwrap().retain(|&id| id != second);
    assert!(store.lock().unwrap().session(second).is_none());
    assert!(store.lock().unwrap().session(known).is_some());
    assert!(!is_scrubbed(&mut ctrl, "second file secret"));
}

// parity: CrashReportSessionTest::reportIssueOpensTheFilledForm
#[test]
fn report_issue_opens_the_filled_form() {
    let dir = TempDirGuard::new("report-issue");
    let (mut ctrl, mut telemetry, opened, _copied) = build_crash_harness(&dir, true, false);
    ctrl.started(&mut telemetry, "appimage", 1, 1.0, "typesetting");

    ctrl.open_report_issue();
    assert!(ctrl.issue_dialog().visible);
    assert!(ctrl.issue_dialog().thumbnail_ready);
    assert!(!ctrl.issue_dialog().open_enabled);
    assert!(ctrl.issue_dialog().with_log);

    ctrl.set_issue_title("The handles jump when zoomed");
    ctrl.set_issue_first("Dragging a corner moves it twice as far.");
    ctrl.set_issue_second("1. Zoom to 200 %\n2. Drag a corner handle");
    assert!(ctrl.issue_dialog().open_enabled);
    assert!(ctrl.click_issue_open(&telemetry));

    {
        let urls = opened.borrow();
        assert_eq!(urls.len(), 1);
        assert_eq!(
            query_param(&urls[0], "template").as_deref(),
            Some("bug.yml")
        );
        assert_eq!(
            query_param(&urls[0], "title").as_deref(),
            Some("The handles jump when zoomed")
        );
        assert_eq!(
            query_param(&urls[0], "steps").as_deref(),
            Some("1. Zoom to 200 %\n2. Drag a corner handle")
        );
        assert!(
            query_param(&urls[0], "system")
                .unwrap_or_default()
                .contains(&format!("HikariSub {TEST_VERSION}"))
        );
    }
    assert!(ctrl.issue_dialog().done_visible);
    assert!(ctrl.issue_dialog().opened_visible);
    ctrl.click_issue_done();
    assert!(!ctrl.issue_dialog().visible);
    assert!(!dir.path("issue-report").exists());

    ctrl.open_report_issue();
    ctrl.set_issue_kind("feature");
    assert_eq!(ctrl.issue_dialog().kind, "feature");
    assert!(!ctrl.issue_dialog().with_log_visible);
    ctrl.set_issue_title("Snap handles to the grid");
    ctrl.set_issue_first("A snap toggle.");
    assert!(ctrl.click_issue_open(&telemetry));
    {
        let urls = opened.borrow();
        assert_eq!(urls.len(), 2);
        assert_eq!(
            query_param(&urls[1], "template").as_deref(),
            Some("feature.yml")
        );
        assert_eq!(
            query_param(&urls[1], "wanted").as_deref(),
            Some("A snap toggle.")
        );
        assert!(query_param(&urls[1], "log").is_none());
    }
    ctrl.click_issue_done();
    assert!(!telemetry.event_names().contains(&"crash_report".to_owned()));
}

#[test]
fn settings_updates_screenshots() {
    let dir = TempDirGuard::new("settings-updates");
    let (ctrl, _telemetry, _opened, _copied) = build_crash_harness(&dir, true, false);
    for theme in [BuiltinTheme::Light, BuiltinTheme::Dark] {
        let view = ctrl.open_updates_privacy_settings(theme);
        assert!(view.visible);
        assert_eq!(view.page, "updates.privacy");
        assert!(view.always_send_crash_reports_visible);
        assert!(!view.always_send_crash_reports_checked);
        assert_eq!(view.theme, theme);
    }
}

// parity: CrashReportTest::theWatchedWindowsFirstFrameEndsTheStart
#[test]
fn the_watched_windows_first_frame_ends_the_start() {
    hikari_test_support::run_headless(|session| async move {
        let watchdog = FirstFrameWatchdog::new("0.1.0-test.1");
        assert!(!watchdog.has_painted_first_frame());
        assert!(watchdog.record_hang(2).startup);

        let watched = watchdog.clone();
        let win = session
            .open_window(hikari_test_support::viewport(64, 64), move |_, cx| {
                cx.new(|_| FirstFrameWatchedView::new(&watched))
            })
            .await?;
        let _frame = session.capture_frame(win)?;

        assert!(watchdog.has_painted_first_frame());
        let record = watchdog.record_hang(1);
        assert!(!record.startup);
        assert_eq!(record.record_type, FREEZE_TYPE);
        Ok(())
    })
    .unwrap();
}

// parity: StarPromptUiTest::showsOnceThenStarringEndsIt
#[test]
fn shows_once_then_starring_ends_it() {
    let now_ms = Rc::new(Cell::new(1_793_610_000_000_i64));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let now_for_prompt = Rc::clone(&now_ms);
    let opened_cb = Rc::clone(&opened);
    let prompt = StarPrompt::new(
        Rc::clone(&settings),
        StarPromptConfig {
            now_ms: Box::new(move || now_for_prompt.get()),
            editing: Box::new(|| true),
            open_url: Box::new(move |url| {
                opened_cb.borrow_mut().push(url.to_owned());
                true
            }),
            tick_ms: 24 * 60 * 60 * 1000,
            ..StarPromptConfig::default()
        },
    );
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        AnalyticsConfig {
            version: TEST_VERSION.to_owned(),
            ..AnalyticsConfig::default()
        },
        NoopTransport,
    );
    let mut ui = StarPromptUiController::new(prompt, I18n::bundled());

    {
        let mut s = settings.borrow_mut();
        let _ = s.set(ids::STAR_PROMPT_DAYS, SettingValue::Int(5));
        let _ = s.set(
            ids::STAR_PROMPT_EDITING_SECONDS,
            SettingValue::Int(3 * 60 * 60),
        );
    }

    now_ms.set(now_ms.get() + 9 * 60 * 1000);
    assert!(!ui.tick(&mut analytics, false, false, false));
    assert!(!ui.toast().visible);

    now_ms.set(now_ms.get() + 60 * 1000);
    assert!(ui.tick(&mut analytics, false, false, false));
    let toast = ui.toast();
    assert!(toast.visible);
    assert_eq!(toast.title, "Enjoying HikariSub?");
    assert_eq!(toast.text, "A star on GitHub helps others find it.");
    assert_eq!(toast.not_now_label, "Not now");
    assert_eq!(toast.star_label, "Star on GitHub");

    ui.click_star(&mut analytics);
    assert!(!ui.toast().visible);
    assert_eq!(&*opened.borrow(), &[REPOSITORY_URL.to_owned()]);
    assert_eq!(settings.borrow().integer(ids::STAR_PROMPT_SHOWN), 1);

    now_ms.set(now_ms.get() + 60 * 24 * 60 * 60 * 1000);
    assert!(!ui.tick(&mut analytics, false, false, false));
    assert!(!ui.toast().visible);
}
