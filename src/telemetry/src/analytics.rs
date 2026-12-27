use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_settings::{SettingValue, Settings, SettingsStorage, write_file_atomically};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::uuid_v4;

pub const DEFAULT_ENDPOINT: &str = "https://i.hikarisub.org/batch/";
pub const WHAT_IS_SENT_URL: &str = "https://hikarisub.org/en/docs/help/what-is-sent";
pub const BUILTIN_KARAOKE_TEMPLATER: &str = "builtin:karaoke-templater";

pub const MAX_EVENTS: usize = 1000;
pub const MAX_BYTES: usize = 1024 * 1024;
pub const MAX_BATCH_SIZE: usize = 100;
pub const MAX_LAYOUT_CHANGES: usize = 20;

pub const AI_VERSION_PROPERTIES: [&str; 5] = [
    "ai_component_version",
    "ai_runtime_version",
    "ai_anthropic_version",
    "ai_openai_version",
    "ai_google_version",
];

pub const FRAME_BUCKETS: [&str; 6] = [
    "lt8ms",
    "8_16ms",
    "16_33ms",
    "33_66ms",
    "66_200ms",
    "200ms_plus",
];

const ENABLED_SETTING: &str = "privacy.usageData";
const ID_SETTING: &str = "privacy.usageDataId";
const MAX_CRASH_FRAMES: usize = 32;
const FREEZE_TYPE: &str = "APP_HANG";
const SLOW_START_TYPE: &str = "APP_SLOW_START";
const FREEZE_RENDER_THREAD_TYPE: &str = "APP_HANG_RENDER_THREAD";

const TIME_BUCKETS: [&str; 8] = [
    "<250ms",
    "250-500ms",
    "0.5-1s",
    "1-2s",
    "2-5s",
    "5-15s",
    "15-60s",
    "60s+",
];

const SESSION_BUCKETS: [&str; 6] = ["<1m", "1-5m", "5-15m", "15-60m", "1-3h", "3h+"];

const LAYOUTS: [&str; 6] = [
    "editing",
    "timing",
    "translation",
    "typesetting",
    "karaoke",
    "saved",
];

const PANELS: [(&str, &str); 13] = [
    ("video", "video"),
    ("audio", "audio"),
    ("Editor", "editor"),
    ("grid", "grid"),
    ("reference", "reference"),
    ("timing", "timing"),
    ("search", "search"),
    ("hikari.automation", "automation"),
    ("original", "original"),
    ("Log", "log"),
    ("styles", "styles"),
    ("hikari.templateEditor", "template"),
    ("spellchecker", "spellchecker"),
];

const DIALOGS: [&str; 46] = [
    "about",
    "alignToVideo",
    "allTagsEdition",
    "aspectRatio",
    "attachments",
    "autosaves",
    "columns",
    "crashReport",
    "credits",
    "dummyVideo",
    "fontCatalogClashes",
    "fontCatalogs",
    "fontCollector",
    "fontPicker",
    "fontsFromSubtitles",
    "gettingStarted",
    "history",
    "hotkeyCapture",
    "kanjiTimer",
    "karaokeCheck",
    "extendTracking",
    "findFade",
    "listChooser",
    "manageLayouts",
    "motionData",
    "movePanel",
    "perspectiveTracking",
    "reportIssue",
    "resample",
    "saveLayout",
    "scriptInfoOnSave",
    "scriptProperties",
    "selectLines",
    "setNewFps",
    "settings",
    "settingsImport",
    "shapesEdition",
    "spellAddedWords",
    "styleClashes",
    "styleManager",
    "trackColour",
    "translationShift",
    "unsavedChanges",
    "updateAvailable",
    "videoDetails",
    "whatsNew",
];

const LANGUAGES: [&str; 12] = [
    "en", "id", "ja_JP", "ko_KR", "pl", "pt", "ru", "ta", "th_TH", "vi", "zh_Hans", "zh_Hant",
];

const PAGES: [&str; 8] = [
    "language", "import", "look", "layout", "media", "editing", "ai", "updates",
];

/// HTTP POST request emitted by [`Analytics`] for a batch or crash report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRequest {
    pub endpoint: String,
    pub user_agent: String,
    pub body: Vec<u8>,
}

/// Result of posting one batch request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchResponse {
    Status(u16),
    TransportError,
}

impl BatchResponse {
    pub fn is_success(self) -> bool {
        matches!(self, Self::Status(code) if (200..300).contains(&code))
    }

    pub fn drops_batch(self) -> bool {
        match self {
            Self::Status(code) => {
                (200..300).contains(&code)
                    || ((400..500).contains(&code) && code != 408 && code != 429)
            }
            Self::TransportError => false,
        }
    }
}

/// A batch for the caller to post; hand its `ticket` and the response to [`Analytics::finish_flush`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingBatch {
    pub ticket: u64,
    pub request: BatchRequest,
}

/// Injectable transport used by [`Analytics`] to post JSON batches.
pub trait BatchTransport {
    fn post(&mut self, request: BatchRequest) -> BatchResponse;
}

pub type CommandValidator = Box<dyn Fn(&str) -> bool>;
pub type AiVersionsProvider = Box<dyn Fn() -> Map<String, Value>>;

/// Configuration for an [`Analytics`] instance.
pub struct AnalyticsConfig {
    pub key: String,
    pub endpoint: String,
    pub queue_file: Option<PathBuf>,
    pub version: String,
    pub os_version: String,
    pub ui_framework_version: String,
    pub do_not_track: bool,
    pub flush_interval_ms: u64,
    pub first_flush_ms: u64,
    pub now_secs: Box<dyn Fn() -> i64>,
    pub command_validator: Option<CommandValidator>,
    pub ai_versions: Option<AiVersionsProvider>,
}

impl Default for AnalyticsConfig {
    fn default() -> Self {
        Self {
            key: String::new(),
            endpoint: DEFAULT_ENDPOINT.to_owned(),
            queue_file: None,
            version: String::new(),
            os_version: String::from("other"),
            ui_framework_version: String::from("0.3.0"),
            do_not_track: false,
            flush_interval_ms: 5 * 60 * 1000,
            first_flush_ms: 60 * 1000,
            now_secs: Box::new(system_now_secs),
            command_validator: None,
            ai_versions: None,
        }
    }
}

/// Facts reported once at application startup in `app_started`.
#[derive(Debug, Clone, PartialEq)]
pub struct StartFacts {
    pub package: String,
    pub screens: i32,
    pub scale: f64,
    pub startup_ms: i64,
    pub layout: String,
}

impl Default for StartFacts {
    fn default() -> Self {
        Self {
            package: String::new(),
            screens: 1,
            scale: 1.0,
            startup_ms: 0,
            layout: String::new(),
        }
    }
}

/// Thread-safe handle for recording frame durations from any render thread.
#[derive(Clone)]
pub struct FrameCounter {
    counting: Arc<AtomicBool>,
    buckets: Arc<[AtomicI64; 6]>,
}

impl FrameCounter {
    pub fn frame_rendered(&self, milliseconds: f64) {
        if !self.counting.load(Ordering::Relaxed) {
            return;
        }
        self.buckets[frame_bucket(milliseconds)].fetch_add(1, Ordering::Relaxed);
    }
}

/// True for any `DO_NOT_TRACK` value except empty or `"0"`.
pub fn do_not_track(value: &[u8]) -> bool {
    !value.is_empty() && value != b"0"
}

pub fn os_id() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

pub fn arch_id() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "other"
    }
}

pub fn panel_id(dock: &str) -> Option<&'static str> {
    PANELS
        .iter()
        .find_map(|&(name, id)| (name == dock).then_some(id))
}

pub fn time_bucket(ms: i64) -> &'static str {
    const LIMITS: [i64; 7] = [250, 500, 1000, 2000, 5000, 15000, 60000];
    for (index, &limit) in LIMITS.iter().enumerate() {
        if ms < limit {
            return TIME_BUCKETS[index];
        }
    }
    TIME_BUCKETS[TIME_BUCKETS.len() - 1]
}

pub fn session_bucket(seconds: i64) -> &'static str {
    const LIMITS: [i64; 5] = [60, 300, 900, 3600, 3 * 3600];
    for (index, &limit) in LIMITS.iter().enumerate() {
        if seconds < limit {
            return SESSION_BUCKETS[index];
        }
    }
    SESSION_BUCKETS[SESSION_BUCKETS.len() - 1]
}

pub fn scale_bucket(scale: f64) -> &'static str {
    if scale < 1.125 {
        "1x"
    } else if scale < 1.375 {
        "1.25x"
    } else if scale < 1.75 {
        "1.5x"
    } else if scale < 2.5 {
        "2x"
    } else {
        "3x+"
    }
}

pub fn screens_bucket(screens: i32) -> &'static str {
    if screens <= 1 {
        "1"
    } else if screens == 2 {
        "2"
    } else {
        "3+"
    }
}

pub fn frame_bucket(ms: f64) -> usize {
    const LIMITS: [f64; 5] = [8.0, 16.0, 33.0, 66.0, 200.0];
    for (index, &limit) in LIMITS.iter().enumerate() {
        if ms < limit {
            return index;
        }
    }
    5
}

/// Returns `path`'s file name when its bytes match a bundled script of that name in
/// `manifest_path` (`sha256 Automation/...` per line), or `"kara-templater.lua"` for the
/// built-in templater sentinel; `None` otherwise.
fn bundled_script(path: &str, manifest_path: &Path) -> Option<String> {
    if path == BUILTIN_KARAOKE_TEMPLATER {
        return Some(String::from("kara-templater.lua"));
    }
    let script_path = Path::new(path);
    let name = script_path.file_name()?.to_str()?;
    let mut manifest_file = File::open(manifest_path).ok()?;
    let mut manifest_bytes = Vec::new();
    manifest_file
        .by_ref()
        .take(256 * 1024 + 1)
        .read_to_end(&mut manifest_bytes)
        .ok()?;
    if manifest_bytes.len() > 256 * 1024 {
        return None;
    }
    let manifest = String::from_utf8(manifest_bytes).ok()?;
    let mut file = File::open(script_path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = file.read(&mut buf).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hex_lower(&hasher.finalize());
    let suffix = format!("/{name}");
    for raw in manifest.lines() {
        let line = raw.trim();
        let Some((hash, rel)) = line.split_once(' ') else {
            continue;
        };
        if hash.eq_ignore_ascii_case(&digest)
            && rel.starts_with("Automation/")
            && rel.ends_with(&suffix)
        {
            return Some(name.to_owned());
        }
    }
    None
}

/// Returns whether `(event, properties)` satisfies the closed telemetry schema.
pub fn conforms(event: &str, properties: &Map<String, Value>) -> bool {
    if !is_known_event(event) {
        return false;
    }
    properties
        .iter()
        .all(|(key, value)| property_conforms(event, key, value))
}

/// Returns the subset of `properties` allowed for `event`.
pub fn conforming(event: &str, properties: &Map<String, Value>) -> Map<String, Value> {
    let mut kept = Map::new();
    if !is_known_event(event) {
        return kept;
    }
    for (key, value) in properties {
        if property_conforms(event, key, value) {
            kept.insert(key.clone(), value.clone());
        }
    }
    kept
}

/// Privacy-respecting usage telemetry queue and sender.
pub struct Analytics<S: SettingsStorage, T: BatchTransport> {
    settings: Rc<RefCell<Settings<S>>>,
    config: AnalyticsConfig,
    transport: T,
    enabled: bool,
    session_id: String,
    session_started_secs: i64,
    queue: VecDeque<(Value, usize)>,
    queue_payload_bytes: usize,
    once: BTreeSet<String>,
    layout_changes: usize,
    started: bool,
    closed: bool,
    counting: Arc<AtomicBool>,
    frames: Arc<[AtomicI64; 6]>,
    in_flight: usize,
    flight_ticket: u64,
    report_in_flight: bool,
    queue_changed: bool,
}

impl<S: SettingsStorage, T: BatchTransport> Analytics<S, T> {
    pub fn new(settings: Rc<RefCell<Settings<S>>>, config: AnalyticsConfig, transport: T) -> Self {
        let enabled = settings.borrow().boolean(ENABLED_SETTING);
        let session_started_secs = (config.now_secs)();
        let counting = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(std::array::from_fn(|_| AtomicI64::new(0)));
        let mut this = Self {
            settings,
            config,
            transport,
            enabled,
            session_id: uuid_v4(),
            session_started_secs,
            queue: VecDeque::new(),
            queue_payload_bytes: 0,
            once: BTreeSet::new(),
            layout_changes: 0,
            started: false,
            closed: false,
            counting,
            frames,
            in_flight: 0,
            flight_ticket: 0,
            report_in_flight: false,
            queue_changed: false,
        };
        let is_active = this.active();
        this.counting.store(is_active, Ordering::Relaxed);
        if is_active {
            this.load();
        } else {
            this.clear();
        }
        this
    }

    pub fn active(&self) -> bool {
        !self.config.key.is_empty() && self.enabled && !self.config.do_not_track
    }

    pub fn can_send_reports(&self) -> bool {
        !self.config.key.is_empty()
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn frame_counter(&self) -> FrameCounter {
        FrameCounter {
            counting: Arc::clone(&self.counting),
            buckets: Arc::clone(&self.frames),
        }
    }

    pub fn distinct_id(&self) -> String {
        self.settings.borrow().text(ID_SETTING)
    }

    pub fn queued(&self) -> Vec<Value> {
        self.queue.iter().map(|(v, _)| v.clone()).collect()
    }

    pub fn ai_versions(&self) -> Map<String, Value> {
        self.config
            .ai_versions
            .as_ref()
            .map(|f| f())
            .unwrap_or_default()
    }

    /// Re-reads `privacy.usageData` from settings. Returns `true` if `active()` changed.
    pub fn setting_changed(&mut self, id: &str) -> bool {
        if id != ENABLED_SETTING {
            return false;
        }
        let was = self.active();
        self.enabled = self.settings.borrow().boolean(ENABLED_SETTING);
        if !self.enabled {
            self.clear();
            let _ = self
                .settings
                .borrow_mut()
                .set(ID_SETTING, SettingValue::Text(String::new()));
        }
        let now_active = self.active();
        if was == now_active {
            return false;
        }
        self.counting.store(now_active, Ordering::Relaxed);
        if now_active {
            self.session_started_secs = (self.config.now_secs)();
        }
        true
    }

    /// Queues an event when sending is active and `(event, properties)` conforms to the closed table.
    pub fn capture(&mut self, event: &str, properties: Map<String, Value>) -> bool {
        if !self.active() || !conforms(event, &properties) {
            return false;
        }
        let mut all = self.common();
        let distinct = all
            .get("distinct_id")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        for (key, value) in properties {
            all.insert(key, value);
        }
        let entry = json!({
            "event": event,
            "distinct_id": distinct,
            "properties": Value::Object(all),
            "timestamp": format_iso8601_utc((self.config.now_secs)()),
        });
        self.enqueue(entry);
        true
    }

    /// Sends `events` immediately in their own batch, even with usage data off (under a one-off ID).
    pub fn send_report(&mut self, events: &[(String, Map<String, Value>)]) -> Option<bool> {
        let request = self.begin_report(events)?;
        let response = self.transport.post(request);
        Some(self.finish_report(response))
    }

    /// The request [`Self::send_report`] posts; `None` without a key, with a report in flight or
    /// when an event does not conform. Complete it with [`Self::finish_report`].
    pub fn begin_report(
        &mut self,
        events: &[(String, Map<String, Value>)],
    ) -> Option<BatchRequest> {
        if self.config.key.is_empty() || self.report_in_flight || events.is_empty() {
            return None;
        }
        for (event, props) in events {
            if !conforms(event, props) {
                return None;
            }
        }
        let base = if self.active() {
            self.common()
        } else {
            let mut obj = Map::new();
            obj.insert("distinct_id".into(), Value::String(uuid_v4()));
            obj.insert("$process_person_profile".into(), Value::Bool(false));
            obj.insert("$geoip_disable".into(), Value::Bool(true));
            obj.insert("$lib".into(), Value::String(String::from("hikarisub")));
            obj.insert(
                "$lib_version".into(),
                Value::String(self.config.version.clone()),
            );
            obj
        };
        let timestamp = format_iso8601_utc((self.config.now_secs)());
        let mut batch = Vec::with_capacity(events.len());
        for (event, props) in events {
            let mut all = base.clone();
            let distinct = all
                .get("distinct_id")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            for (k, v) in props {
                all.insert(k.clone(), v.clone());
            }
            batch.push(json!({
                "event": event,
                "distinct_id": distinct,
                "properties": Value::Object(all),
                "timestamp": timestamp,
            }));
        }
        let body = serde_json::to_vec(&json!({
            "api_key": self.config.key,
            "batch": batch,
        }))
        .ok()?;
        self.report_in_flight = true;
        Some(self.request(body))
    }

    /// Whether the report from [`Self::begin_report`] arrived.
    pub fn finish_report(&mut self, response: BatchResponse) -> bool {
        self.report_in_flight = false;
        response.is_success()
    }

    pub fn command_used(&mut self, symbol: &str, via: &str) {
        let valid_symbol = match &self.config.command_validator {
            Some(validator) => validator(symbol),
            None => matches_command_symbol(symbol),
        };
        if !valid_symbol || (via != "key" && via != "pointer") {
            return;
        }
        let once = format!("command:{symbol}:{via}");
        if !self.active() || self.once.contains(&once) {
            return;
        }
        self.once.insert(once);
        let mut props = Map::new();
        props.insert("command".into(), Value::String(symbol.to_owned()));
        props.insert("via".into(), Value::String(via.to_owned()));
        self.capture("command_used", props);
    }

    pub fn panel_opened(&mut self, dock: &str) {
        let Some(id) = panel_id(dock) else {
            return;
        };
        let once = format!("panel:{id}");
        if !self.active() || self.once.contains(&once) {
            return;
        }
        self.once.insert(once);
        let mut props = Map::new();
        props.insert("panel".into(), Value::String(id.to_owned()));
        self.capture("panel_opened", props);
    }

    pub fn dialog_opened(&mut self, id: &str) {
        let dialog_id = if id.starts_with("automation.") {
            "automation_script"
        } else {
            id
        };
        if !is_known_dialog(dialog_id) {
            return;
        }
        let once = format!("dialog:{dialog_id}");
        if !self.active() || self.once.contains(&once) {
            return;
        }
        self.once.insert(once);
        let mut props = Map::new();
        props.insert("dialog".into(), Value::String(dialog_id.to_owned()));
        self.capture("dialog_opened", props);
    }

    pub fn layout_changed(&mut self, layout: &str) {
        let id = if layout == "saved" {
            String::from("saved")
        } else {
            layout.to_ascii_lowercase()
        };
        if !LAYOUTS.contains(&id.as_str())
            || !self.active()
            || self.layout_changes >= MAX_LAYOUT_CHANGES
        {
            return;
        }
        let mut props = Map::new();
        props.insert("layout".into(), Value::String(id));
        if self.capture("layout_changed", props) {
            self.layout_changes += 1;
        }
    }

    pub fn getting_started_finished(&mut self, pages_changed: &[&str]) {
        let pages: Vec<Value> = PAGES
            .iter()
            .filter(|page| pages_changed.contains(page))
            .map(|page| Value::String((*page).to_owned()))
            .collect();
        let mut props = Map::new();
        props.insert("pages_changed".into(), Value::Array(pages));
        self.capture("getting_started_finished", props);
    }

    pub fn getting_started_skipped(&mut self) {
        self.capture("getting_started_skipped", Map::new());
    }

    /// `script_path` is only named when its bytes match a bundled script in `hash_list`.
    pub fn automation_error(&mut self, kind: &str, script_path: &str, hash_list: &Path) {
        if !self.active() {
            return;
        }
        let script = bundled_script(script_path, hash_list).map_or_else(
            || String::from("user script"),
            |name| name.replace(' ', "_"),
        );
        let mut props = Map::new();
        props.insert("kind".into(), Value::String(kind.to_owned()));
        props.insert("script".into(), Value::String(script));
        self.capture("automation_error", props);
    }

    pub fn media_opened(&mut self, video: bool, milliseconds: i64, ready: bool, kind: &str) {
        let mut props = Map::new();
        props.insert(
            "open_time".into(),
            Value::String(time_bucket(milliseconds).to_owned()),
        );
        props.insert(
            "outcome".into(),
            Value::String(if ready { "ready" } else { "failed" }.to_owned()),
        );
        props.insert("kind".into(), Value::String(kind.to_owned()));
        self.capture(
            if video {
                "video_opened"
            } else {
                "audio_opened"
            },
            props,
        );
    }

    pub fn frame_rendered(&self, milliseconds: f64) {
        if !self.counting.load(Ordering::Relaxed) {
            return;
        }
        self.frames[frame_bucket(milliseconds)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn ai_component_rolled_back(
        &mut self,
        failed_version: &str,
        failure: &str,
        versions: &Map<String, Value>,
    ) {
        let mut props = conforming("ai_component_rolled_back", versions);
        props.insert(
            "ai_failed_version".into(),
            Value::String(failed_version.to_owned()),
        );
        props.insert("ai_failure".into(), Value::String(failure.to_owned()));
        self.capture("ai_component_rolled_back", props);
    }

    pub fn app_started(&mut self, facts: &StartFacts) {
        if self.started {
            return;
        }
        self.started = true;
        let version = self.config.version.clone();
        let channel = if version.contains('-') {
            "prerelease"
        } else {
            "stable"
        };
        let raw_language = self.settings.borrow().text("program.language");
        let language = resolve_language(&raw_language);
        let os_version = if matches_os_version(&self.config.os_version) {
            self.config.os_version.clone()
        } else {
            String::from("other")
        };
        let lower_layout = facts.layout.to_ascii_lowercase();
        let layout = if LAYOUTS.contains(&lower_layout.as_str()) {
            lower_layout
        } else {
            String::from("custom")
        };
        let theme_code = self.settings.borrow().text("appearance.theme");
        let follow_system = self.settings.borrow().boolean("appearance.followSystem");
        let mut props = conforming("app_started", &self.ai_versions());
        props.insert("version".into(), Value::String(version));
        props.insert("channel".into(), Value::String(channel.to_owned()));
        props.insert("$os".into(), Value::String(os_id().to_owned()));
        props.insert("$os_version".into(), Value::String(os_version));
        props.insert("arch".into(), Value::String(arch_id().to_owned()));
        props.insert("package".into(), Value::String(facts.package.clone()));
        props.insert(
            "qt_version".into(),
            Value::String(self.config.ui_framework_version.clone()),
        );
        props.insert("language".into(), Value::String(language.to_owned()));
        props.insert(
            "theme".into(),
            Value::String(theme_id(&theme_code).to_owned()),
        );
        props.insert("theme_follows_system".into(), Value::Bool(follow_system));
        props.insert("layout".into(), Value::String(layout));
        props.insert(
            "screens".into(),
            Value::String(screens_bucket(facts.screens).to_owned()),
        );
        props.insert(
            "scale".into(),
            Value::String(scale_bucket(facts.scale).to_owned()),
        );
        props.insert(
            "startup_time".into(),
            Value::String(time_bucket(facts.startup_ms).to_owned()),
        );
        self.capture("app_started", props);
    }

    /// Sends up to [`MAX_BATCH_SIZE`] queued events. Returns how many left the queue.
    pub fn flush(&mut self) -> usize {
        let Some(batch) = self.begin_flush() else {
            return 0;
        };
        let response = self.transport.post(batch.request);
        let count = self.finish_flush(batch.ticket, response);
        if count > 0 {
            self.save_queue_now();
        }
        count
    }

    /// The next batch to post, or `None` when sending is off, the queue is empty or a batch is in flight.
    pub fn begin_flush(&mut self) -> Option<PendingBatch> {
        if !self.active() || self.in_flight > 0 || self.queue.is_empty() {
            return None;
        }
        let count = self.queue.len().min(MAX_BATCH_SIZE);
        let batch: Vec<&Value> = self.queue.iter().take(count).map(|(v, _)| v).collect();
        let body = serde_json::to_vec(&json!({
            "api_key": self.config.key,
            "batch": batch,
        }))
        .ok()?;
        self.in_flight = count;
        self.flight_ticket += 1;
        Some(PendingBatch {
            ticket: self.flight_ticket,
            request: self.request(body),
        })
    }

    /// Settles the batch from [`Self::begin_flush`]; returns how many events left the queue.
    /// A ticket from before the queue was cleared changes nothing.
    pub fn finish_flush(&mut self, ticket: u64, response: BatchResponse) -> usize {
        if ticket != self.flight_ticket || self.in_flight == 0 {
            return 0;
        }
        let count = if response.drops_batch() {
            self.in_flight
        } else {
            0
        };
        self.in_flight = 0;
        for _ in 0..count {
            if let Some((_, len)) = self.queue.pop_front() {
                self.queue_payload_bytes = self.queue_payload_bytes.saturating_sub(len);
            }
        }
        if count > 0 {
            self.queue_changed = true;
        }
        count
    }

    /// Whether a batch from [`Self::begin_flush`] awaits its [`Self::finish_flush`].
    pub fn flushing(&self) -> bool {
        self.in_flight > 0
    }

    /// Whether the queue changed since the last call, so it is due to be saved.
    pub fn take_queue_changed(&mut self) -> bool {
        std::mem::take(&mut self.queue_changed)
    }

    fn request(&self, body: Vec<u8>) -> BatchRequest {
        BatchRequest {
            endpoint: self.config.endpoint.clone(),
            user_agent: format!("HikariSub/{}", self.config.version),
            body,
        }
    }

    /// Emits `app_closed`, flushes once when `attempt_flush` is true, and persists any remaining queue.
    pub fn quit(&mut self, attempt_flush: bool) {
        if !self.active() {
            return;
        }
        if !self.closed {
            self.closed = true;
            let elapsed = ((self.config.now_secs)() - self.session_started_secs).max(0);
            let mut closed = Map::new();
            closed.insert(
                "session_length".into(),
                Value::String(session_bucket(elapsed).to_owned()),
            );
            for (index, bucket) in FRAME_BUCKETS.iter().enumerate() {
                closed.insert(
                    format!("render_frames_{bucket}"),
                    Value::from(self.frames[index].load(Ordering::Relaxed)),
                );
            }
            self.capture("app_closed", closed);
        }
        if attempt_flush {
            self.flush();
        }
        self.save_queue_now();
    }

    pub fn save_queue_now(&self) {
        let Some(path) = &self.config.queue_file else {
            return;
        };
        if !self.active() {
            return;
        }
        if self.queue.is_empty() {
            let _ = fs::remove_file(path);
            return;
        }
        let slice: Vec<&Value> = self.queue.iter().map(|(v, _)| v).collect();
        if let Ok(bytes) = serde_json::to_vec(&slice) {
            let _ = write_file_atomically(path, &bytes, None);
        }
    }

    fn clear(&mut self) {
        self.queue.clear();
        self.queue_payload_bytes = 0;
        self.in_flight = 0;
        self.flight_ticket += 1;
        self.queue_changed = false;
        if let Some(path) = &self.config.queue_file {
            let _ = fs::remove_file(path);
        }
        for count in self.frames.iter() {
            count.store(0, Ordering::Relaxed);
        }
    }

    fn common(&self) -> Map<String, Value> {
        let mut id = self.settings.borrow().text(ID_SETTING);
        if id.is_empty() {
            id = uuid_v4();
            let _ = self
                .settings
                .borrow_mut()
                .set(ID_SETTING, SettingValue::Text(id.clone()));
        }
        let mut obj = Map::new();
        obj.insert("distinct_id".into(), Value::String(id));
        obj.insert("$process_person_profile".into(), Value::Bool(false));
        obj.insert("$geoip_disable".into(), Value::Bool(true));
        obj.insert("$session_id".into(), Value::String(self.session_id.clone()));
        obj.insert("$lib".into(), Value::String(String::from("hikarisub")));
        obj.insert(
            "$lib_version".into(),
            Value::String(self.config.version.clone()),
        );
        obj
    }

    fn enqueue(&mut self, event: Value) {
        let len = serde_json::to_vec(&event).map(|v| v.len()).unwrap_or(0);
        self.queue_payload_bytes += len;
        self.queue.push_back((event, len));
        self.trim();
        self.queue_changed = true;
    }

    fn encoded_queue_bytes(&self) -> usize {
        if self.queue.is_empty() {
            2
        } else {
            2 + self.queue_payload_bytes + (self.queue.len() - 1)
        }
    }

    fn trim(&mut self) {
        while self.queue.len() > MAX_EVENTS
            || (self.queue.len() > 1 && self.encoded_queue_bytes() > MAX_BYTES)
        {
            let oldest_unsent = if self.in_flight < self.queue.len() {
                self.queue.remove(self.in_flight)
            } else {
                self.in_flight -= 1;
                self.queue.pop_front()
            };
            if let Some((_, len)) = oldest_unsent {
                self.queue_payload_bytes = self.queue_payload_bytes.saturating_sub(len);
            }
        }
    }

    fn load(&mut self) {
        let Some(path) = &self.config.queue_file else {
            return;
        };
        let Ok(meta) = fs::metadata(path) else {
            return;
        };
        if meta.len() > (MAX_BYTES as u64) * 2 {
            return;
        }
        let Ok(bytes) = fs::read(path) else {
            return;
        };
        let Ok(Value::Array(saved)) = serde_json::from_slice::<Value>(&bytes) else {
            return;
        };
        const COMMON_KEYS: [&str; 6] = [
            "distinct_id",
            "$process_person_profile",
            "$geoip_disable",
            "$session_id",
            "$lib",
            "$lib_version",
        ];
        let mut kept = VecDeque::new();
        let mut kept_bytes = 0usize;
        for entry in saved {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(name) = obj.get("event").and_then(Value::as_str) else {
                continue;
            };
            let mut own = obj
                .get("properties")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for key in COMMON_KEYS {
                own.remove(key);
            }
            if conforms(name, &own) {
                let len = serde_json::to_vec(&entry).map(|v| v.len()).unwrap_or(0);
                kept_bytes += len;
                kept.push_back((entry, len));
            }
        }
        kept_bytes += self.queue_payload_bytes;
        kept.append(&mut self.queue);
        self.queue = kept;
        self.queue_payload_bytes = kept_bytes;
        self.trim();
    }
}

fn system_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn theme_id(code: &str) -> &'static str {
    match code {
        "highContrastWhite" => "high_contrast_white",
        "highContrastBlack" => "high_contrast_black",
        "light" => "light",
        _ => "dark",
    }
}

fn resolve_language(code: &str) -> &'static str {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return "en";
    }
    let normalized = trimmed.replace('-', "_");
    for &lang in &LANGUAGES {
        if normalized.eq_ignore_ascii_case(lang) {
            return lang;
        }
    }
    let primary = normalized.split('_').next().unwrap_or("");
    if primary.eq_ignore_ascii_case("zh") {
        let mut traditional_region = false;
        for subtag in normalized.split('_').skip(1) {
            if subtag.eq_ignore_ascii_case("hant") {
                return "zh_Hant";
            }
            if subtag.eq_ignore_ascii_case("hans") {
                return "zh_Hans";
            }
            if subtag.eq_ignore_ascii_case("tw")
                || subtag.eq_ignore_ascii_case("hk")
                || subtag.eq_ignore_ascii_case("mo")
            {
                traditional_region = true;
            }
        }
        return if traditional_region {
            "zh_Hant"
        } else {
            "zh_Hans"
        };
    }
    for &lang in &LANGUAGES {
        let lang_primary = lang.split('_').next().unwrap_or("");
        if primary.eq_ignore_ascii_case(lang_primary) {
            return lang;
        }
    }
    "en"
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn format_iso8601_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub(crate) fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn is_known_event(event: &str) -> bool {
    matches!(
        event,
        "app_started"
            | "app_closed"
            | "command_used"
            | "panel_opened"
            | "dialog_opened"
            | "layout_changed"
            | "getting_started_finished"
            | "getting_started_skipped"
            | "star_prompt_shown"
            | "star_prompt_clicked"
            | "automation_error"
            | "video_opened"
            | "audio_opened"
            | "$exception"
            | "crash_report"
            | "ai_component_rolled_back"
    )
}

fn is_known_dialog(dialog: &str) -> bool {
    dialog == "automation_script" || DIALOGS.contains(&dialog)
}

fn is_valid_count(value: &Value) -> bool {
    let Some(n) = value.as_f64() else {
        return false;
    };
    n.is_finite() && (0.0..=1e9).contains(&n) && n.fract() == 0.0
}

fn is_valid_decimal(value: &Value) -> bool {
    let Some(n) = value.as_f64() else {
        return false;
    };
    n.is_finite() && (0.0..1e4).contains(&n)
}

fn is_hex_lower(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

fn matches_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !is_hex_lower(b) {
            return false;
        }
    }
    true
}

fn matches_debug_id(s: &str) -> bool {
    if !s.is_ascii() || s.len() < 36 {
        return false;
    }
    if !matches_uuid(&s[..36]) {
        return false;
    }
    let rest = &s[36..];
    if rest.is_empty() {
        return true;
    }
    let Some(tail) = rest.strip_prefix('-') else {
        return false;
    };
    (1..=8).contains(&tail.len()) && tail.bytes().all(is_hex_lower)
}

fn matches_version(s: &str) -> bool {
    let (core, suffix) = match s.find(['-', '+']) {
        Some(pos) => (&s[..pos], Some(&s[pos + 1..])),
        None => (s, None),
    };
    let mut parts = core.split('.');
    for _ in 0..3 {
        let Some(p) = parts.next() else {
            return false;
        };
        if !(1..=4).contains(&p.len()) || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    if parts.next().is_some() {
        return false;
    }
    if let Some(suf) = suffix
        && (!(1..=24).contains(&suf.len())
            || !suf.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'))
    {
        return false;
    }
    true
}

fn matches_qt_version(s: &str) -> bool {
    let mut parts = s.split('.');
    let (Some(a), Some(b), Some(c), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    (1..=2).contains(&a.len())
        && (1..=3).contains(&b.len())
        && (1..=3).contains(&c.len())
        && a.bytes().all(|x| x.is_ascii_digit())
        && b.bytes().all(|x| x.is_ascii_digit())
        && c.bytes().all(|x| x.is_ascii_digit())
}

fn matches_os_version(s: &str) -> bool {
    (1..=24).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn matches_command_symbol(s: &str) -> bool {
    let bytes = s.as_bytes();
    (3..=61).contains(&bytes.len())
        && bytes[0].is_ascii_uppercase()
        && bytes[1..]
            .iter()
            .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn matches_automation_script(s: &str) -> bool {
    if s == "user script" {
        return true;
    }
    let stem = s.strip_suffix(".lua").or_else(|| s.strip_suffix(".moon"));
    let Some(stem) = stem else {
        return false;
    };
    (1..=64).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn matches_module(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

fn matches_address(s: &str) -> bool {
    let Some(hex) = s.strip_prefix("0x") else {
        return false;
    };
    (1..=16).contains(&hex.len()) && hex.bytes().all(is_hex_lower)
}

fn matches_exception_type(s: &str) -> bool {
    if let Some(rest) = s.strip_prefix("SIG") {
        return (2..=6).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_uppercase());
    }
    if let Some(hex) = s.strip_prefix("0x") {
        return (1..=8).contains(&hex.len()) && hex.bytes().all(is_hex_lower);
    }
    (4..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
}

fn matches_exception_fingerprint(s: &str) -> bool {
    let mut parts = s.split(' ');
    let (Some(kind), Some(phase), Some(diag)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if !matches!(kind, "APP_HANG" | "APP_SLOW_START")
        || !matches!(phase, "startup" | "running")
        || !matches!(diag, "busy" | "starved" | "blocked")
    {
        return false;
    }
    match (parts.next(), parts.next()) {
        (None, _) => true,
        (Some(frame), None) => {
            let Some((module, offset)) = frame.split_once('+') else {
                return false;
            };
            matches_module(module) && matches_address(offset)
        }
        _ => false,
    }
}

fn exact_keys(map: &Map<String, Value>, expected: &[&str]) -> bool {
    map.len() == expected.len() && expected.iter().all(|k| map.contains_key(*k))
}

fn exception_conforms(obj: &Map<String, Value>) -> bool {
    if !exact_keys(obj, &["mechanism", "stacktrace", "type", "value"]) {
        return false;
    }
    let Some(ty) = obj.get("type").and_then(Value::as_str) else {
        return false;
    };
    if !matches_exception_type(ty) || obj.get("value") != obj.get("type") {
        return false;
    }
    let Some(mech) = obj.get("mechanism").and_then(Value::as_object) else {
        return false;
    };
    if !exact_keys(mech, &["handled", "type"])
        || mech.get("handled") != Some(&Value::Bool(false))
        || !matches!(
            mech.get("type").and_then(Value::as_str),
            Some("signal" | "seh" | "watchdog" | "panic")
        )
    {
        return false;
    }
    let Some(stack) = obj.get("stacktrace").and_then(Value::as_object) else {
        return false;
    };
    if !exact_keys(stack, &["frames", "type"])
        || stack.get("type").and_then(Value::as_str) != Some("raw")
    {
        return false;
    }
    let Some(frames) = stack.get("frames").and_then(Value::as_array) else {
        return false;
    };
    if frames.len() > MAX_CRASH_FRAMES {
        return false;
    }
    for frame in frames {
        let Some(f) = frame.as_object() else {
            return false;
        };
        let addressed = exact_keys(
            f,
            &[
                "image_addr",
                "instruction_addr",
                "module",
                "offset",
                "platform",
            ],
        );
        let plain = exact_keys(f, &["module", "offset", "platform"]);
        if !(addressed || plain) {
            return false;
        }
        let Some(name) = f.get("module").and_then(Value::as_str) else {
            return false;
        };
        let Some(offset) = f.get("offset").and_then(Value::as_str) else {
            return false;
        };
        if f.get("platform").and_then(Value::as_str) != Some("native")
            || !matches_module(name)
            || !matches_address(offset)
        {
            return false;
        }
        if addressed {
            let Some(inst) = f.get("instruction_addr").and_then(Value::as_str) else {
                return false;
            };
            let Some(img) = f.get("image_addr").and_then(Value::as_str) else {
                return false;
            };
            if name == "other" || !matches_address(inst) || !matches_address(img) {
                return false;
            }
        }
    }
    true
}

fn exceptions_conform(value: &Value) -> bool {
    let Some(list) = value.as_array() else {
        return false;
    };
    if list.is_empty() || list.len() > 2 {
        return false;
    }
    for item in list {
        let Some(obj) = item.as_object() else {
            return false;
        };
        if !exception_conforms(obj) {
            return false;
        }
    }
    if list.len() == 1 {
        return true;
    }
    let first = list[0].get("type").and_then(Value::as_str);
    let second = list[1].get("type").and_then(Value::as_str);
    matches!(first, Some(FREEZE_TYPE) | Some(SLOW_START_TYPE))
        && second == Some(FREEZE_RENDER_THREAD_TYPE)
}

fn debug_images_conform(value: &Value) -> bool {
    let Some(images) = value.as_array() else {
        return false;
    };
    if images.is_empty() || images.len() > 2 * MAX_CRASH_FRAMES {
        return false;
    }
    for item in images {
        let Some(obj) = item.as_object() else {
            return false;
        };
        if !exact_keys(obj, &["code_file", "debug_id", "image_addr"]) {
            return false;
        }
        let (Some(file), Some(debug_id), Some(addr)) = (
            obj.get("code_file").and_then(Value::as_str),
            obj.get("debug_id").and_then(Value::as_str),
            obj.get("image_addr").and_then(Value::as_str),
        ) else {
            return false;
        };
        if file == "other"
            || !matches_module(file)
            || !matches_debug_id(debug_id)
            || !matches_address(addr)
        {
            return false;
        }
    }
    true
}

fn settings_summary_conforms(value: &Value, max: usize) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if obj.len() > max {
        return false;
    }
    for (key, val) in obj {
        if !(1..=32).contains(&key.len())
            || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b' ')
        {
            return false;
        }
        let Some(text) = val.as_str() else {
            return false;
        };
        if !(1..=64).contains(&text.len())
            || !text.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b',' | b' ' | b'-')
            })
        {
            return false;
        }
    }
    true
}

fn windows_summary_conforms(value: &Value, max: usize) -> bool {
    let Some(list) = value.as_array() else {
        return false;
    };
    if list.is_empty() || list.len() > max {
        return false;
    }
    let mut active = 0usize;
    for item in list {
        let Some(obj) = item.as_object() else {
            return false;
        };
        if !exact_keys(obj, &["active", "tabs"]) {
            return false;
        }
        let Some(is_active) = obj.get("active").and_then(Value::as_bool) else {
            return false;
        };
        if !obj.get("tabs").is_some_and(is_valid_count) {
            return false;
        }
        if is_active {
            active += 1;
        }
    }
    active == 1
}

fn shared_env_property_conforms(key: &str, value: &Value) -> Option<bool> {
    let s = value.as_str();
    match key {
        "version" => Some(s.is_some_and(matches_version)),
        "channel" => Some(matches!(s, Some("stable" | "prerelease"))),
        "$os" => Some(matches!(s, Some("windows" | "linux" | "other"))),
        "$os_version" => Some(s.is_some_and(matches_os_version)),
        "arch" => Some(matches!(s, Some("x86_64" | "arm64" | "other"))),
        "package" => Some(matches!(
            s,
            Some("installer" | "portable" | "appimage" | "deb" | "rpm" | "aur" | "build_tree")
        )),
        "qt_version" => Some(s.is_some_and(matches_qt_version)),
        _ => None,
    }
}

fn ai_version_property_conforms(key: &str, value: &Value) -> Option<bool> {
    if AI_VERSION_PROPERTIES.contains(&key) {
        Some(value.as_str().is_some_and(matches_version))
    } else {
        None
    }
}

fn property_conforms(event: &str, key: &str, value: &Value) -> bool {
    let s = value.as_str();
    match event {
        "app_started" => {
            if let Some(ok) = shared_env_property_conforms(key, value) {
                return ok;
            }
            if let Some(ok) = ai_version_property_conforms(key, value) {
                return ok;
            }
            match key {
                "language" => s.is_some_and(|v| LANGUAGES.contains(&v)),
                "theme" => matches!(
                    s,
                    Some("light" | "dark" | "high_contrast_white" | "high_contrast_black")
                ),
                "theme_follows_system" => value.is_boolean(),
                "layout" => s.is_some_and(|v| v == "custom" || LAYOUTS.contains(&v)),
                "screens" => matches!(s, Some("1" | "2" | "3+")),
                "scale" => matches!(s, Some("1x" | "1.25x" | "1.5x" | "2x" | "3x+")),
                "startup_time" => s.is_some_and(|v| TIME_BUCKETS.contains(&v)),
                _ => false,
            }
        }
        "app_closed" => match key {
            "session_length" => s.is_some_and(|v| SESSION_BUCKETS.contains(&v)),
            other => {
                if let Some(bucket) = other.strip_prefix("render_frames_") {
                    FRAME_BUCKETS.contains(&bucket) && is_valid_count(value)
                } else {
                    false
                }
            }
        },
        "command_used" => match key {
            "command" => s.is_some_and(matches_command_symbol),
            "via" => matches!(s, Some("key" | "pointer")),
            _ => false,
        },
        "panel_opened" => {
            key == "panel" && s.is_some_and(|v| PANELS.iter().any(|&(_, id)| id == v))
        }
        "dialog_opened" => key == "dialog" && s.is_some_and(is_known_dialog),
        "layout_changed" => key == "layout" && s.is_some_and(|v| LAYOUTS.contains(&v)),
        "getting_started_finished" => {
            key == "pages_changed"
                && value.as_array().is_some_and(|arr| {
                    arr.len() <= PAGES.len()
                        && arr
                            .iter()
                            .all(|v| v.as_str().is_some_and(|p| PAGES.contains(&p)))
                })
        }
        "getting_started_skipped" | "star_prompt_shown" | "star_prompt_clicked" => false,
        "automation_error" => match key {
            "kind" => matches!(s, Some("load_failed" | "failed" | "lost" | "stopped")),
            "script" => s.is_some_and(matches_automation_script),
            _ => false,
        },
        "video_opened" => match key {
            "open_time" => s.is_some_and(|v| TIME_BUCKETS.contains(&v)),
            "outcome" => matches!(s, Some("ready" | "failed")),
            "kind" => matches!(s, Some("file" | "dummy")),
            _ => false,
        },
        "audio_opened" => match key {
            "open_time" => s.is_some_and(|v| TIME_BUCKETS.contains(&v)),
            "outcome" => matches!(s, Some("ready" | "failed")),
            "kind" => matches!(s, Some("file" | "from_video" | "dummy")),
            _ => false,
        },
        "$exception" => match key {
            "$exception_list" => exceptions_conform(value),
            "$exception_level" => matches!(s, Some("fatal" | "error")),
            "crashed_version" => s.is_some_and(matches_version),
            "report_id" => s.is_some_and(matches_uuid),
            "freeze_seconds"
            | "freeze_cpu_ms"
            | "freeze_memory_stall_ms"
            | "freeze_memory_load"
            | "freezes_skipped"
            | "longest_skipped_seconds" => is_valid_count(value),
            "freeze_phase" => matches!(s, Some("startup" | "running")),
            "freeze_load" => is_valid_decimal(value),
            "freeze_diagnosis" => matches!(s, Some("busy" | "starved" | "blocked")),
            "$exception_fingerprint" => s.is_some_and(matches_exception_fingerprint),
            "$debug_images" => debug_images_conform(value),
            _ => false,
        },
        "crash_report" => {
            if let Some(ok) = shared_env_property_conforms(key, value) {
                return ok;
            }
            if let Some(ok) = ai_version_property_conforms(key, value) {
                return ok;
            }
            match key {
                "report_id" => s.is_some_and(matches_uuid),
                "kind" => matches!(s, Some("crash" | "freeze" | "ai_component")),
                "note" => s.is_some_and(|v| v.chars().count() <= 4000),
                "log" => s.is_some_and(|v| v.chars().count() <= 64 * 1024),
                "settings" => settings_summary_conforms(value, 64),
                "windows" => windows_summary_conforms(value, 64),
                "ai_failed_version" => s.is_some_and(matches_version),
                "ai_failure" => matches!(s, Some("initialize" | "crashed")),
                _ => false,
            }
        }
        "ai_component_rolled_back" => {
            if let Some(ok) = ai_version_property_conforms(key, value) {
                return ok;
            }
            match key {
                "ai_failed_version" => s.is_some_and(matches_version),
                "ai_failure" => matches!(s, Some("initialize" | "crashed")),
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_settings::MemoryStorage;

    struct NoTransport;

    impl BatchTransport for NoTransport {
        fn post(&mut self, _request: BatchRequest) -> BatchResponse {
            BatchResponse::TransportError
        }
    }

    fn analytics() -> Analytics<MemoryStorage, NoTransport> {
        let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
        let _ = settings
            .borrow_mut()
            .set(ENABLED_SETTING, SettingValue::Bool(true));
        let config = AnalyticsConfig {
            key: "key".to_owned(),
            version: "0.1.0".to_owned(),
            ..AnalyticsConfig::default()
        };
        Analytics::new(settings, config, NoTransport)
    }

    fn batch_len(batch: &PendingBatch) -> usize {
        let body: Value = serde_json::from_slice(&batch.request.body).unwrap();
        body["batch"].as_array().unwrap().len()
    }

    #[test]
    fn a_batch_in_flight_leaves_only_its_own_events_and_a_stale_one_none() {
        let mut a = analytics();
        for _ in 0..3 {
            assert!(a.capture("getting_started_skipped", Map::new()));
        }
        let first = a.begin_flush().unwrap();
        assert_eq!(batch_len(&first), 3);
        assert!(a.begin_flush().is_none());
        a.capture("getting_started_skipped", Map::new());
        assert_eq!(
            a.finish_flush(first.ticket, BatchResponse::TransportError),
            0
        );
        assert_eq!(a.queued().len(), 4);

        let second = a.begin_flush().unwrap();
        a.capture("getting_started_skipped", Map::new());
        assert_eq!(a.finish_flush(second.ticket, BatchResponse::Status(200)), 4);
        assert_eq!(a.queued().len(), 1);

        let third = a.begin_flush().unwrap();
        let _ = a
            .settings
            .borrow_mut()
            .set(ENABLED_SETTING, SettingValue::Bool(false));
        a.setting_changed(ENABLED_SETTING);
        let _ = a
            .settings
            .borrow_mut()
            .set(ENABLED_SETTING, SettingValue::Bool(true));
        a.setting_changed(ENABLED_SETTING);
        a.capture("getting_started_skipped", Map::new());
        assert_eq!(a.finish_flush(third.ticket, BatchResponse::Status(200)), 0);
        assert_eq!(a.queued().len(), 1);
    }

    #[test]
    fn trimming_keeps_the_batch_in_flight() {
        let mut a = analytics();
        a.capture("getting_started_skipped", Map::new());
        let batch = a.begin_flush().unwrap();
        let first = a.queued()[0].clone();
        for _ in 0..MAX_EVENTS {
            a.capture("getting_started_skipped", Map::new());
        }
        assert_eq!(a.queued().len(), MAX_EVENTS);
        assert_eq!(a.queued()[0], first);
        assert_eq!(a.finish_flush(batch.ticket, BatchResponse::Status(204)), 1);
        assert_eq!(a.queued().len(), MAX_EVENTS - 1);
    }

    #[test]
    fn a_script_is_named_only_while_its_bytes_match_the_hash_list() {
        let folder =
            std::env::temp_dir().join(format!("hikari-script-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let script = folder.join("my secret.lua");
        let path = script.to_string_lossy().into_owned();
        let list = folder.join("bundled-files.sha256");
        std::fs::write(&script, "bundled").unwrap();
        let mut a = analytics();
        let mut sent = |list: &Path| {
            a.automation_error("failed", &path, list);
            a.queued().last().unwrap()["properties"]["script"].clone()
        };

        assert_eq!(sent(&list), "user script");
        std::fs::write(&list, [0xff, 0xfe, b'\n']).unwrap();
        assert_eq!(sent(&list), "user script");
        let digest = hex_lower(&Sha256::digest(b"bundled"));
        std::fs::write(
            &list,
            format!("{digest} Automation/automation/Autoload/my secret.lua\n"),
        )
        .unwrap();
        assert_eq!(sent(&list), "my_secret.lua");
        std::fs::write(&script, "changed by the user").unwrap();
        assert_eq!(sent(&list), "user script");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn language_resolution_and_schema_cover_shipped_locales_and_chinese_scripts() {
        for (input, expected) in [
            ("", "en"),
            ("en", "en"),
            ("de", "en"),
            ("id", "id"),
            ("id-ID", "id"),
            ("ja", "ja_JP"),
            ("ja-JP", "ja_JP"),
            ("ja_JP", "ja_JP"),
            ("ko-KR", "ko_KR"),
            ("pl_PL", "pl"),
            ("pt", "pt"),
            ("pt-BR", "pt"),
            ("pt_PT", "pt"),
            ("ru", "ru"),
            ("ru_RU", "ru"),
            ("ta_IN", "ta"),
            ("th-TH", "th_TH"),
            ("vi", "vi"),
            ("vi-VN", "vi"),
            ("zh", "zh_Hans"),
            ("zh-CN", "zh_Hans"),
            ("zh_CN", "zh_Hans"),
            ("zh-SG", "zh_Hans"),
            ("zh-Hans", "zh_Hans"),
            ("zh_Hans", "zh_Hans"),
            ("zh-Hans-CN", "zh_Hans"),
            ("zh-TW", "zh_Hant"),
            ("zh_TW", "zh_Hant"),
            ("zh-HK", "zh_Hant"),
            ("zh_HK", "zh_Hant"),
            ("zh-MO", "zh_Hant"),
            ("zh-Hant", "zh_Hant"),
            ("zh_Hant", "zh_Hant"),
            ("zh-Hant-TW", "zh_Hant"),
        ] {
            let resolved = resolve_language(input);
            assert_eq!(resolved, expected, "{input}");
            let mut props = Map::new();
            props.insert("language".into(), Value::String(resolved.to_owned()));
            assert!(conforms("app_started", &props), "{resolved}");
        }

        let mut unknown = Map::new();
        unknown.insert("language".into(), Value::String("fr".to_owned()));
        assert!(!conforms("app_started", &unknown));
    }
}
