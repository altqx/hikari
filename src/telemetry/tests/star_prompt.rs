use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_settings::{FileStorage, MemoryStorage, SettingValue, Settings, SettingsStorage};
use hikari_telemetry::star_prompt::InputEventKind;
use hikari_telemetry::{
    Analytics, AnalyticsConfig, BatchRequest, BatchResponse, BatchTransport, REPOSITORY_URL,
    StarPrompt, StarPromptConfig, conforms,
};
use serde_json::{Map, json};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-star-prompt-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct SinkTransport;

impl BatchTransport for SinkTransport {
    fn post(&mut self, _request: BatchRequest) -> BatchResponse {
        BatchResponse::Status(200)
    }
}

// 2026-11-02T09:00:00Z in milliseconds.
const START_MS: i64 = 1_793_610_000_000;

struct Harness<S: SettingsStorage> {
    now_ms: Rc<Cell<i64>>,
    editing: Rc<Cell<bool>>,
    opened: Rc<RefCell<Vec<String>>>,
    settings: Rc<RefCell<Settings<S>>>,
    analytics: Analytics<S, SinkTransport>,
}

impl Harness<MemoryStorage> {
    fn memory() -> Self {
        Self::with_storage(MemoryStorage::default())
    }
}

impl<S: SettingsStorage> Harness<S> {
    fn with_storage(storage: S) -> Self {
        let settings = Rc::new(RefCell::new(Settings::new(storage)));
        let cfg = AnalyticsConfig {
            key: String::from("phc_test"),
            endpoint: String::from("https://fake.local/batch/"),
            first_flush_ms: 60 * 60 * 1000,
            flush_interval_ms: 60 * 60 * 1000,
            ..AnalyticsConfig::default()
        };
        let analytics = Analytics::new(Rc::clone(&settings), cfg, SinkTransport);
        Self {
            now_ms: Rc::new(Cell::new(START_MS)),
            editing: Rc::new(Cell::new(true)),
            opened: Rc::new(RefCell::new(Vec::new())),
            settings,
            analytics,
        }
    }

    fn prompt(&self) -> StarPrompt<S> {
        let now_ms = Rc::clone(&self.now_ms);
        let editing = Rc::clone(&self.editing);
        let opened = Rc::clone(&self.opened);
        let cfg = StarPromptConfig {
            now_ms: Box::new(move || now_ms.get()),
            editing: Box::new(move || editing.get()),
            open_url: Box::new(move |url| {
                opened.borrow_mut().push(url.to_owned());
                true
            }),
            tick_ms: 60 * 1000,
            ..StarPromptConfig::default()
        };
        StarPrompt::new(Rc::clone(&self.settings), cfg)
    }

    fn advance(&self, seconds: i64) {
        self.now_ms.set(self.now_ms.get() + seconds * 1000);
    }

    fn counter(&self, id: &str) -> i64 {
        self.settings.borrow().integer(id)
    }

    fn make_ready(&self) {
        let mut s = self.settings.borrow_mut();
        let _ = s.set("starPrompt.days", SettingValue::Int(5));
        let _ = s.set("starPrompt.editingSeconds", SettingValue::Int(3 * 60 * 60));
    }

    fn queued_events(&self) -> Vec<String> {
        self.analytics
            .queued()
            .into_iter()
            .filter_map(|v| v.get("event").and_then(|e| e.as_str()).map(str::to_owned))
            .collect()
    }
}

// parity: StarPromptTest::startsWithNothingCounted
#[test]
fn starts_with_nothing_counted() {
    let h = Harness::memory();
    for id in [
        "starPrompt.days",
        "starPrompt.editingSeconds",
        "starPrompt.shown",
        "starPrompt.snoozedUntil",
    ] {
        assert_eq!(h.counter(id), 0, "{id}");
    }
    assert!(!h.settings.borrow().boolean("starPrompt.starred"));
}

// parity: StarPromptTest::countsEachDayOnce
#[test]
fn counts_each_day_once() {
    let h = Harness::memory();
    {
        let mut prompt = h.prompt();
        assert_eq!(h.counter("starPrompt.days"), 1);
        h.advance(60);
        prompt.tick();
        assert_eq!(h.counter("starPrompt.days"), 1);
        h.advance(24 * 60 * 60);
        prompt.tick();
        assert_eq!(h.counter("starPrompt.days"), 2);
    }
    let _again = h.prompt();
    assert_eq!(h.counter("starPrompt.days"), 2);
    assert_eq!(h.settings.borrow().text("starPrompt.lastDay"), "2026-11-03");
}

// parity: StarPromptTest::countsForegroundEditingOnly
#[test]
fn counts_foreground_editing_only() {
    let h = Harness::memory();
    {
        let mut prompt = h.prompt();
        h.advance(60);
        prompt.tick();
        h.editing.set(false);
        h.advance(60);
        prompt.tick();
        h.editing.set(true);
        h.advance(2 * 60 * 60);
        prompt.tick();
    }
    assert_eq!(h.counter("starPrompt.editingSeconds"), 180);
}

// parity: StarPromptTest::savesTheEditingTimeEveryTenMinutesAndOnQuit
#[test]
fn saves_the_editing_time_every_ten_minutes_and_on_quit() {
    let h = Harness::memory();
    {
        let mut prompt = h.prompt();
        for _ in 1..10 {
            h.advance(60);
            prompt.tick();
        }
        assert_eq!(h.counter("starPrompt.editingSeconds"), 0);
        h.advance(60);
        prompt.tick();
        assert_eq!(h.counter("starPrompt.editingSeconds"), 600);
        h.advance(3 * 60);
        prompt.tick();
        assert_eq!(h.counter("starPrompt.editingSeconds"), 600);
    }
    assert_eq!(h.counter("starPrompt.editingSeconds"), 720);
}

// parity: StarPromptTest::countersLiveInTheStateFile
#[test]
fn counters_live_in_the_state_file() {
    let dir = TempDir::new("state-file");
    let storage = FileStorage::open(dir.path());
    let h = Harness::with_storage(storage);
    {
        let mut prompt = h.prompt();
        h.advance(60);
        prompt.tick();
    }
    assert!(h.settings.borrow_mut().storage_mut().flush());
    let toml_path = dir.path().join("settings.toml");
    if toml_path.exists() {
        let toml = fs::read_to_string(&toml_path).expect("read toml");
        assert!(!toml.contains("starPrompt"));
    }
    let state = fs::read_to_string(dir.path().join("state.json")).expect("read state.json");
    assert!(state.contains("\"starPrompt\""));
    assert!(state.contains("\"editingSeconds\": 60"));
}

// parity: StarPromptTest::countersMoveOutOfSettingsToml
#[test]
fn counters_move_out_of_settings_toml() {
    let dir = TempDir::new("migrate-toml");
    let toml_path = dir.path().join("settings.toml");
    fs::write(
        &toml_path,
        "version = 1\n[starPrompt]\ndays = 4\neditingSeconds = 7200\nlastDay = \"2026-11-01\"\n",
    )
    .expect("write toml");

    let h = Harness::with_storage(FileStorage::open(dir.path()));
    assert_eq!(h.counter("starPrompt.days"), 4);
    assert_eq!(h.counter("starPrompt.editingSeconds"), 7200);
    assert_eq!(h.settings.borrow().text("starPrompt.lastDay"), "2026-11-01");
    assert!(h.settings.borrow_mut().storage_mut().flush());
    let toml = fs::read_to_string(&toml_path).expect("read toml");
    assert!(!toml.contains("starPrompt"));
    drop(h);

    let reloaded = Harness::with_storage(FileStorage::open(dir.path()));
    assert_eq!(reloaded.counter("starPrompt.days"), 4);
    assert_eq!(reloaded.counter("starPrompt.editingSeconds"), 7200);
}

// parity: StarPromptTest::waitsForDaysHoursAndTenMinutes
#[test]
fn waits_for_days_hours_and_ten_minutes() {
    let mut h = Harness::memory();
    h.editing.set(false);
    let mut prompt = h.prompt();
    {
        let mut s = h.settings.borrow_mut();
        let _ = s.set("starPrompt.days", SettingValue::Int(4));
        let _ = s.set("starPrompt.editingSeconds", SettingValue::Int(3 * 60 * 60));
    }
    h.advance(11 * 60);
    assert!(!prompt.tick());
    {
        let mut s = h.settings.borrow_mut();
        let _ = s.set("starPrompt.days", SettingValue::Int(5));
        let _ = s.set(
            "starPrompt.editingSeconds",
            SettingValue::Int(3 * 60 * 60 - 120),
        );
    }
    assert!(!prompt.tick());
    drop(prompt);

    let mut fresh = h.prompt();
    h.make_ready();
    h.advance(9 * 60);
    assert!(!fresh.tick());
    assert!(!fresh.offer(&mut h.analytics, false, false, false));
    h.advance(60);
    assert!(fresh.tick());
}

// parity: StarPromptTest::blockedWhileBusy
#[test]
fn blocked_while_busy() {
    let mut h = Harness::memory();
    let mut prompt = h.prompt();
    h.make_ready();
    h.advance(10 * 60);
    assert!(!prompt.offer(&mut h.analytics, true, false, false));
    assert!(!prompt.offer(&mut h.analytics, false, true, false));
    assert!(!prompt.offer(&mut h.analytics, false, false, true));
    prompt.key_pressed();
    h.advance(5);
    assert!(!prompt.waiting(false, false, false));
    assert!(!prompt.offer(&mut h.analytics, false, false, false));
    h.advance(5);
    assert!(prompt.waiting(false, false, false));
    assert_eq!(h.counter("starPrompt.shown"), 0);
}

// parity: StarPromptTest::typingIsAnyKeyPress
#[test]
fn typing_is_any_key_press() {
    let h = Harness::memory();
    let mut prompt = h.prompt();
    h.make_ready();
    h.advance(10 * 60);
    assert!(prompt.waiting(false, false, false));
    prompt.handle_input(InputEventKind::Other);
    assert!(prompt.waiting(false, false, false));
    prompt.handle_input(InputEventKind::KeyPress);
    assert!(!prompt.waiting(false, false, false));
}

// parity: StarPromptTest::quietOnAFirstRunOrAfterAnUpdate
#[test]
fn quiet_on_a_first_run_or_after_an_update() {
    let mut h = Harness::memory();
    let mut prompt = h.prompt();
    h.make_ready();
    prompt.quiet_run();
    h.advance(60 * 60);
    assert!(!prompt.tick());
    assert!(!prompt.offer(&mut h.analytics, false, false, false));
}

// parity: StarPromptTest::snoozesThirtyDaysAndShowsAtMostTwice
#[test]
fn snoozes_thirty_days_and_shows_at_most_twice() {
    let mut h = Harness::memory();
    let mut prompt = h.prompt();
    h.make_ready();
    h.advance(10 * 60);
    assert!(prompt.offer(&mut h.analytics, false, false, false));
    assert_eq!(h.counter("starPrompt.shown"), 1);
    assert!(!prompt.offer(&mut h.analytics, false, false, false));
    h.advance(29 * 24 * 60 * 60);
    assert!(!prompt.offer(&mut h.analytics, false, false, false));
    h.advance(24 * 60 * 60);
    assert!(prompt.offer(&mut h.analytics, false, false, false));
    assert_eq!(h.counter("starPrompt.shown"), 2);
    assert!(prompt.finished());
    h.advance(365 * 24 * 60 * 60);
    assert!(!prompt.tick());
    assert!(!prompt.offer(&mut h.analytics, false, false, false));
    drop(prompt);

    let mut next_run = h.prompt();
    h.advance(10 * 60);
    assert!(!next_run.offer(&mut h.analytics, false, false, false));
}

// parity: StarPromptTest::starOpensTheRepositoryAndEndsIt
#[test]
fn star_opens_the_repository_and_ends_it() {
    let mut h = Harness::memory();
    let mut prompt = h.prompt();
    h.make_ready();
    h.advance(10 * 60);
    assert!(prompt.offer(&mut h.analytics, false, false, false));
    prompt.star(&mut h.analytics);
    assert_eq!(*h.opened.borrow(), vec![REPOSITORY_URL.to_owned()]);
    assert!(h.settings.borrow().boolean("starPrompt.starred"));
    assert!(prompt.finished());
    h.advance(60 * 24 * 60 * 60);
    assert!(!prompt.offer(&mut h.analytics, false, false, false));
}

// parity: StarPromptTest::anOldTurnedOffSettingIsIgnored
#[test]
fn an_old_turned_off_setting_is_ignored() {
    let dir = TempDir::new("old-setting");
    fs::write(
        dir.path().join("settings.toml"),
        "version = 1\n[privacy]\nstarPrompt = false\n",
    )
    .expect("write toml");
    let mut h = Harness::with_storage(FileStorage::open(dir.path()));
    let mut prompt = h.prompt();
    h.make_ready();
    h.advance(60 * 60);
    assert!(prompt.tick());
    assert!(prompt.offer(&mut h.analytics, false, false, false));
}

// parity: StarPromptTest::recordsTwoBareUsageEvents
#[test]
fn records_two_bare_usage_events() {
    assert!(conforms("star_prompt_shown", &Map::new()));
    assert!(conforms("star_prompt_clicked", &Map::new()));
    let mut extra = Map::new();
    extra.insert("count".into(), json!(1));
    assert!(!conforms("star_prompt_shown", &extra));

    let mut h = Harness::memory();
    let mut prompt = h.prompt();
    h.make_ready();
    h.advance(10 * 60);
    assert!(prompt.offer(&mut h.analytics, false, false, false));
    prompt.star(&mut h.analytics);
    assert_eq!(
        h.queued_events(),
        vec![
            String::from("star_prompt_shown"),
            String::from("star_prompt_clicked")
        ]
    );

    {
        let mut s = h.settings.borrow_mut();
        let _ = s.set("privacy.usageData", SettingValue::Bool(false));
        let _ = s.set("starPrompt.starred", SettingValue::Bool(false));
        let _ = s.set("starPrompt.shown", SettingValue::Int(0));
        let _ = s.set("starPrompt.snoozedUntil", SettingValue::Int(0));
    }
    h.analytics.setting_changed("privacy.usageData");
    assert!(prompt.offer(&mut h.analytics, false, false, false));
    assert!(h.analytics.queued().is_empty());
}
