use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_settings::{MemoryStorage, SettingValue, Settings};
use hikari_telemetry::{
    Analytics, AnalyticsConfig, BUILTIN_KARAOKE_TEMPLATER, BatchRequest, BatchResponse,
    BatchTransport, DEFAULT_ENDPOINT, MAX_BATCH_SIZE, MAX_BYTES, MAX_EVENTS, MAX_LAYOUT_CHANGES,
    StartFacts, WHAT_IS_SENT_URL, bundled_script, conforms, do_not_track, frame_bucket,
    scale_bucket, screens_bucket, session_bucket, time_bucket,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-telemetry-{prefix}-{}-{id}",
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

struct FakeTransport {
    requests: Vec<BatchRequest>,
    next_response: BatchResponse,
}

impl FakeTransport {
    fn ok() -> Self {
        Self {
            requests: Vec::new(),
            next_response: BatchResponse::Status(200),
        }
    }

    fn offline() -> Self {
        Self {
            requests: Vec::new(),
            next_response: BatchResponse::TransportError,
        }
    }
}

impl BatchTransport for FakeTransport {
    fn post(&mut self, request: BatchRequest) -> BatchResponse {
        self.requests.push(request);
        self.next_response
    }
}

fn make_config(queue_file: Option<PathBuf>, key: &str) -> AnalyticsConfig {
    AnalyticsConfig {
        key: key.to_owned(),
        endpoint: String::from("https://fake.local/batch/"),
        queue_file,
        version: String::from("0.1.0-beta.1"),
        os_version: String::from("6.12"),
        ui_framework_version: String::from("0.3.0"),
        do_not_track: false,
        first_flush_ms: 60 * 60 * 1000,
        ..AnalyticsConfig::default()
    }
}

fn sample_facts() -> StartFacts {
    StartFacts {
        package: String::from("appimage"),
        screens: 2,
        scale: 1.5,
        startup_ms: 700,
        layout: String::from("Karaoke"),
    }
}

fn is_uuid_v4_lower(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, &b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

fn props(entries: &[(&str, Value)]) -> Map<String, Value> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

// parity: AnalyticsTest::sendsThroughTheProxy
#[test]
fn sends_through_the_proxy() {
    assert_eq!(DEFAULT_ENDPOINT, "https://i.hikarisub.org/batch/");
    assert_eq!(AnalyticsConfig::default().endpoint, DEFAULT_ENDPOINT);
}

// parity: AnalyticsTest::whatIsSentIsOnTheSite
#[test]
fn what_is_sent_is_on_the_site() {
    assert_eq!(
        WHAT_IS_SENT_URL,
        "https://hikarisub.org/en/docs/help/what-is-sent"
    );
}

// parity: AnalyticsTest::sendsAppStarted
#[test]
fn sends_app_started() {
    let dir = TempDir::new("started");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), "phc_test"),
        FakeTransport::ok(),
    );
    assert!(analytics.active());
    analytics.app_started(&sample_facts());
    assert_eq!(analytics.flush(), 1);
    assert_eq!(analytics.transport().requests.len(), 1);
    let request = &analytics.transport().requests[0];
    assert!(request.endpoint.ends_with("/batch/"));
    let body: Value = serde_json::from_slice(&request.body).expect("valid json");
    assert_eq!(body["api_key"], "phc_test");
    let batch = body["batch"].as_array().expect("batch array");
    assert_eq!(batch.len(), 1);
    let event = &batch[0];
    assert_eq!(event["event"], "app_started");
    let p = event["properties"].as_object().expect("properties object");
    let id = p["distinct_id"].as_str().expect("distinct_id");
    assert!(is_uuid_v4_lower(id));
    assert_eq!(event["distinct_id"], id);
    assert_eq!(settings.borrow().text("privacy.usageDataId"), id);
    assert_eq!(p["$process_person_profile"], false);
    assert_eq!(p["$geoip_disable"], true);
    assert_eq!(p["version"], "0.1.0-beta.1");
    assert_eq!(p["channel"], "prerelease");
    assert_eq!(p["package"], "appimage");
    assert_eq!(p["layout"], "karaoke");
    assert_eq!(p["screens"], "2");
    assert_eq!(p["scale"], "1.5x");
    assert_eq!(p["startup_time"], "0.5-1s");
    assert_eq!(p["language"], "en");
    assert_eq!(p["theme"], "dark");

    let mut own = p.clone();
    for key in [
        "distinct_id",
        "$process_person_profile",
        "$geoip_disable",
        "$session_id",
        "$lib",
        "$lib_version",
    ] {
        own.remove(key);
    }
    assert!(conforms("app_started", &own));
    assert!(analytics.queued().is_empty());
}

// parity: AnalyticsTest::nothingWithoutKeySwitchOrConsent
#[test]
fn nothing_without_key_switch_or_consent() {
    let cases = [
        ("", true, false),
        ("phc_test", false, false),
        ("phc_test", true, true),
    ];
    for (idx, (key, enabled, dnt)) in cases.into_iter().enumerate() {
        let dir = TempDir::new(&format!("noconsent-{idx}"));
        let queue_file = dir.path().join("analytics-queue.json");
        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let _ = settings
            .borrow_mut()
            .set("privacy.usageData", SettingValue::Bool(enabled));
        let mut cfg = make_config(Some(queue_file.clone()), key);
        cfg.do_not_track = dnt;
        let mut analytics = Analytics::new(Rc::clone(&settings), cfg, FakeTransport::ok());
        assert!(!analytics.active());
        analytics.app_started(&sample_facts());
        analytics.command_used("GLOBAL_SAVE_SUBS", "key");
        analytics.panel_opened("Audio");
        assert_eq!(analytics.flush(), 0);
        analytics.quit(true);
        assert!(analytics.queued().is_empty());
        assert!(analytics.transport().requests.is_empty());
        assert!(!queue_file.exists());
        assert!(settings.borrow().text("privacy.usageDataId").is_empty());
    }
}

// parity: AnalyticsTest::doNotTrackValues
#[test]
fn do_not_track_values() {
    assert!(!do_not_track(b""));
    assert!(!do_not_track(b"0"));
    assert!(do_not_track(b"1"));
    assert!(do_not_track(b"yes"));
}

// parity: AnalyticsTest::switchOffDropsQueueAndId
#[test]
fn switch_off_drops_queue_and_id() {
    let dir = TempDir::new("switchoff");
    let queue_file = dir.path().join("analytics-queue.json");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(queue_file.clone()), "phc_test"),
        FakeTransport::ok(),
    );
    analytics.app_started(&sample_facts());
    analytics.quit(false);
    assert!(queue_file.exists());
    let first = analytics.distinct_id();
    assert!(!first.is_empty());

    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(false));
    assert!(analytics.setting_changed("privacy.usageData"));
    assert!(!analytics.active());
    assert!(analytics.queued().is_empty());
    assert!(!queue_file.exists());
    assert!(settings.borrow().text("privacy.usageDataId").is_empty());
    assert!(!analytics.capture("getting_started_skipped", Map::new()));

    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(true));
    assert!(analytics.setting_changed("privacy.usageData"));
    assert!(analytics.active());
    assert!(analytics.capture("getting_started_skipped", Map::new()));
    let second = analytics.distinct_id();
    assert!(!second.is_empty());
    assert_ne!(second, first);
}

// parity: AnalyticsTest::offlineQueueIsBounded
#[test]
fn offline_queue_is_bounded() {
    let dir = TempDir::new("bounded");
    let queue_file = dir.path().join("analytics-queue.json");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(queue_file.clone()), "phc_test"),
        FakeTransport::offline(),
    );
    for i in 0..(MAX_EVENTS + 500) {
        assert!(analytics.capture("layout_changed", props(&[("layout", json!("timing"))])));
        if i % 200 == 0 {
            assert_eq!(analytics.flush(), 0);
        }
    }
    assert_eq!(analytics.queued().len(), MAX_EVENTS);
    let encoded = serde_json::to_vec(&analytics.queued()).expect("encode queue");
    assert!(encoded.len() <= MAX_BYTES);
    assert_eq!(analytics.flush(), 0);
    assert_eq!(analytics.queued().len(), MAX_EVENTS);
    analytics.quit(true);

    let next = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(queue_file), "phc_test"),
        FakeTransport::offline(),
    );
    assert_eq!(next.queued().len(), MAX_EVENTS);
}

// parity: AnalyticsTest::sendsInBatches
#[test]
fn sends_in_batches() {
    let dir = TempDir::new("batches");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), "phc_test"),
        FakeTransport::ok(),
    );
    for _ in 0..(MAX_BATCH_SIZE + 5) {
        analytics.capture("layout_changed", props(&[("layout", json!("editing"))]));
    }
    assert_eq!(analytics.flush(), MAX_BATCH_SIZE);
    assert_eq!(analytics.queued().len(), 5);
    assert_eq!(analytics.flush(), 5);
    assert!(analytics.queued().is_empty());
    assert_eq!(analytics.transport().requests.len(), 2);
}

// parity: AnalyticsTest::onlyTheTableGoes
#[test]
fn only_the_table_goes() {
    assert!(conforms(
        "panel_opened",
        &props(&[("panel", json!("audio"))])
    ));
    assert!(!conforms(
        "panel_opened",
        &props(&[("panel", json!("My panel"))])
    ));
    assert!(!conforms(
        "panel_opened",
        &props(&[("panel", json!("audio")), ("file", json!("a.ass"))])
    ));
    assert!(!conforms("something_else", &Map::new()));
    assert!(!conforms(
        "automation_error",
        &props(&[
            ("kind", json!("failed")),
            ("script", json!("/home/me/My Macro.lua"))
        ])
    ));
    assert!(conforms(
        "automation_error",
        &props(&[("kind", json!("failed")), ("script", json!("user script"))])
    ));
    assert!(!conforms(
        "getting_started_finished",
        &props(&[("pages_changed", json!(["look", "Japanese"]))])
    ));
    let opened = |kind: &str| {
        props(&[
            ("open_time", json!("<250ms")),
            ("outcome", json!("ready")),
            ("kind", json!(kind)),
        ])
    };
    assert!(conforms("audio_opened", &opened("from_video")));
    assert!(!conforms("video_opened", &opened("from_video")));
    assert!(conforms("video_opened", &opened("file")));
    assert!(conforms("video_opened", &opened("dummy")));

    let dir = TempDir::new("table");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), "phc_test"),
        FakeTransport::ok(),
    );
    analytics.command_used("My macro: do things", "key");
    analytics.command_used("GLOBAL_SAVE_SUBS", "menu");
    analytics.dialog_opened("someScript.lua/Settings");
    analytics.panel_opened("NoSuchPanel");
    analytics.layout_changed("My layout");
    assert!(analytics.queued().is_empty());

    analytics.command_used("GLOBAL_SAVE_SUBS", "key");
    analytics.command_used("GLOBAL_SAVE_SUBS", "key");
    analytics.command_used("GLOBAL_SAVE_SUBS", "pointer");
    analytics.panel_opened("FixMinorErrors");
    analytics.panel_opened("Spellchecker");
    analytics.panel_opened("Spellchecker");
    analytics.dialog_opened("styleManager");
    analytics.dialog_opened("styleManager");
    assert_eq!(analytics.queued().len(), 4);
    assert_eq!(analytics.queued()[2]["properties"]["panel"], "spellchecker");
    for _ in 0..(MAX_LAYOUT_CHANGES + 5) {
        analytics.layout_changed("saved");
    }
    assert_eq!(analytics.queued().len(), 4 + MAX_LAYOUT_CHANGES);
    analytics.automation_error("failed", "skew gradient.lua");
    assert_eq!(
        analytics.queued().last().expect("queued")["properties"]["script"],
        "skew_gradient.lua"
    );
}

// parity: AnalyticsTest::buckets
#[test]
fn buckets() {
    assert_eq!(time_bucket(0), "<250ms");
    assert_eq!(time_bucket(250), "250-500ms");
    assert_eq!(time_bucket(1999), "1-2s");
    assert_eq!(time_bucket(3_600_000), "60s+");
    assert_eq!(session_bucket(59), "<1m");
    assert_eq!(session_bucket(3600), "1-3h");
    assert_eq!(session_bucket(100_000), "3h+");
    assert_eq!(scale_bucket(1.0), "1x");
    assert_eq!(scale_bucket(1.25), "1.25x");
    assert_eq!(scale_bucket(2.0), "2x");
    assert_eq!(scale_bucket(3.0), "3x+");
    assert_eq!(screens_bucket(5), "3+");
    assert_eq!(frame_bucket(4.0), 0);
    assert_eq!(frame_bucket(20.0), 2);
    assert_eq!(frame_bucket(500.0), 5);
}

// parity: AnalyticsTest::appClosedCountsFrames
#[test]
fn app_closed_counts_frames() {
    let dir = TempDir::new("frames");
    let queue_file = dir.path().join("analytics-queue.json");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(queue_file.clone()), "phc_test"),
        FakeTransport::ok(),
    );
    analytics.frame_rendered(3.0);
    analytics.frame_rendered(500.0);
    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(false));
    analytics.setting_changed("privacy.usageData");
    analytics.frame_rendered(500.0);
    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(true));
    analytics.setting_changed("privacy.usageData");
    analytics.frame_rendered(3.0);
    analytics.frame_rendered(3.0);
    analytics.frame_rendered(40.0);
    analytics.quit(true);

    assert_eq!(analytics.transport().requests.len(), 1);
    let body: Value =
        serde_json::from_slice(&analytics.transport().requests[0].body).expect("valid json");
    let batch = body["batch"].as_array().expect("batch");
    let last = batch.last().expect("last event");
    assert_eq!(last["event"], "app_closed");
    let p = &last["properties"];
    assert_eq!(p["session_length"], "<1m");
    assert_eq!(p["render_frames_lt8ms"], 2);
    assert_eq!(p["render_frames_33_66ms"], 1);
    assert_eq!(p["render_frames_200ms_plus"], 0);
    assert!(!queue_file.exists());
}

// parity: AnalyticsTest::bundledScriptsByTheManifest
#[test]
fn bundled_scripts_by_the_manifest() {
    let dir = TempDir::new("manifest");
    let shipped = b"-- bundled\n";
    let program = dir.path().join("program/Automation/automation/autoload");
    fs::create_dir_all(&program).expect("mkdir");
    let manifest = dir.path().join("program/bundled-files.txt");
    fs::write(
        &manifest,
        format!(
            "{} Automation/automation/autoload/skew gradient.lua\n",
            sha256_hex(shipped)
        ),
    )
    .expect("write manifest");
    let bundled = program.join("skew gradient.lua");
    fs::write(&bundled, shipped).expect("write bundled");
    assert_eq!(
        bundled_script(bundled.to_str().unwrap(), &manifest).as_deref(),
        Some("skew gradient.lua")
    );
    let added = program.join("PrivateCustomer.lua");
    fs::write(&added, b"-- mine\n").expect("write added");
    assert_eq!(bundled_script(added.to_str().unwrap(), &manifest), None);
    fs::write(&added, shipped).expect("write added same bytes");
    assert_eq!(bundled_script(added.to_str().unwrap(), &manifest), None);
    fs::write(&bundled, b"-- edited\n").expect("write edited");
    assert_eq!(bundled_script(bundled.to_str().unwrap(), &manifest), None);
    assert_eq!(
        bundled_script(
            bundled.to_str().unwrap(),
            &dir.path().join("no-manifest.txt")
        ),
        None
    );
}

// parity: AnalyticsTest::theBuiltinTemplaterIsSentAsKaraTemplaterLua
#[test]
fn the_builtin_templater_is_sent_as_kara_templater_lua() {
    let dir = TempDir::new("builtin");
    let manifest = dir.path().join("no-manifest.txt");
    assert_eq!(
        bundled_script(BUILTIN_KARAOKE_TEMPLATER, &manifest).as_deref(),
        Some("kara-templater.lua")
    );
    assert_eq!(
        bundled_script(
            dir.path()
                .join("missing/kara-templater.lua")
                .to_str()
                .unwrap(),
            &manifest
        ),
        None
    );
}

// parity: AnalyticsSessionTest::sessionSendsOnlyTheTable
#[test]
fn session_sends_only_the_table() {
    let dir = TempDir::new("SecretUserFolder");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), "phc_test"),
        FakeTransport::ok(),
    );
    assert!(analytics.active());
    analytics.app_started(&StartFacts {
        package: String::from("build_tree"),
        screens: 1,
        scale: 1.0,
        startup_ms: 1200,
        layout: String::from("Editing"),
    });
    analytics.getting_started_skipped();
    analytics.getting_started_finished(&["look"]);
    analytics.media_opened(true, 120, true, "file");
    analytics.media_opened(false, 80, true, "from_video");
    analytics.media_opened(false, 40, true, "dummy");
    analytics.command_used("GLOBAL_OPEN_STYLE_MANAGER", "key");
    analytics.command_used("GLOBAL_ABOUT", "pointer");
    analytics.dialog_opened("styleManager");
    analytics.dialog_opened("about");
    analytics.panel_opened("Log");
    analytics.layout_changed("Karaoke");
    analytics.layout_changed("saved");
    analytics.layout_changed("MySecretLayout");
    analytics.automation_error("load_failed", "");
    analytics.quit(true);
    assert!(analytics.queued().is_empty());

    let mut all_events = Vec::new();
    let mut raw_sent = Vec::new();
    for req in &analytics.transport().requests {
        raw_sent.extend_from_slice(&req.body);
        let body: Value = serde_json::from_slice(&req.body).expect("json");
        if let Some(batch) = body["batch"].as_array() {
            all_events.extend(batch.iter().cloned());
        }
    }
    let names: Vec<&str> = all_events
        .iter()
        .filter_map(|e| e["event"].as_str())
        .collect();
    for expected in [
        "app_started",
        "getting_started_skipped",
        "getting_started_finished",
        "video_opened",
        "audio_opened",
        "command_used",
        "dialog_opened",
        "panel_opened",
        "layout_changed",
        "automation_error",
        "app_closed",
    ] {
        assert!(names.contains(&expected), "{expected} not in {names:?}");
    }
    for e in &all_events {
        let name = e["event"].as_str().unwrap();
        let mut own = e["properties"].as_object().unwrap().clone();
        for common_key in [
            "distinct_id",
            "$process_person_profile",
            "$geoip_disable",
            "$session_id",
            "$lib",
            "$lib_version",
        ] {
            own.remove(common_key);
        }
        assert!(conforms(name, &own), "event {name} failed conforms");
    }
    let sent_text = String::from_utf8_lossy(&raw_sent);
    for planted in [
        "SecretUserFolder",
        "MyPrivateEpisode",
        "SecretStyleName",
        "SecretFontFace",
        "Confidential",
        "MySecretMacro",
        "MySecretLayout",
        "SecretVideoClip",
    ] {
        assert!(!sent_text.contains(planted), "planted {planted} leaked");
    }
    let finished = all_events
        .iter()
        .find(|e| e["event"] == "getting_started_finished")
        .unwrap();
    assert_eq!(finished["properties"]["pages_changed"], json!(["look"]));
    let auto_err = all_events
        .iter()
        .find(|e| e["event"] == "automation_error")
        .unwrap();
    assert_eq!(auto_err["properties"]["kind"], "load_failed");
    assert_eq!(auto_err["properties"]["script"], "user script");
    for e in all_events.iter().filter(|e| e["event"] == "audio_opened") {
        assert_eq!(e["properties"]["outcome"], "ready");
    }
    let vias: Vec<&str> = all_events
        .iter()
        .filter(|e| e["event"] == "command_used")
        .filter_map(|e| e["properties"]["via"].as_str())
        .collect();
    assert!(vias.contains(&"key") && vias.contains(&"pointer"));
}

// parity: AnalyticsSessionTest::switchesShowAndShareTheSetting
#[test]
fn switches_show_and_share_the_setting() {
    let dir = TempDir::new("switches");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let mut analytics = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), "phc_test"),
        FakeTransport::ok(),
    );
    assert!(analytics.active());
    assert!(analytics.capture("getting_started_skipped", Map::new()));
    let first_id = analytics.distinct_id();
    assert!(!first_id.is_empty());

    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(false));
    assert!(analytics.setting_changed("privacy.usageData"));
    assert!(!analytics.active());
    assert!(analytics.queued().is_empty());
    assert!(analytics.distinct_id().is_empty());

    let _ = settings
        .borrow_mut()
        .set("privacy.usageData", SettingValue::Bool(true));
    assert!(analytics.setting_changed("privacy.usageData"));
    assert!(analytics.active());
    assert!(analytics.capture("getting_started_skipped", Map::new()));
    let second_id = analytics.distinct_id();
    assert!(!second_id.is_empty());
    assert_ne!(second_id, first_id);
}

// parity: AnalyticsSessionTest::alwaysSendCrashReportsNeedsTheKey
#[test]
fn always_send_crash_reports_needs_the_key() {
    let dir = TempDir::new("keyless");
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let keyless = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), ""),
        FakeTransport::ok(),
    );
    assert!(!keyless.can_send_reports());
    assert!(!keyless.active());

    let keyed = Analytics::new(
        Rc::clone(&settings),
        make_config(Some(dir.path().join("analytics-queue.json")), "phc_test"),
        FakeTransport::ok(),
    );
    assert!(keyed.can_send_reports());
}
