use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_settings::{Settings, SettingsStorage, write_file_atomically};
use serde_json::{Map, Value};

use crate::record::{CrashRecord, read_crash_record};
use crate::report::{
    Issue, IssueKind, NOTE_CHARS, Report, System, Window, bound_log, settings_summary,
    windows_json, windows_of,
};
use crate::scrub::{CrashScrubber, NamesProvider, TextsKeyProvider, TextsProvider};
use crate::uuid_v4;

pub const ALWAYS_SEND_SETTING: &str = "privacy.alwaysSendCrashReports";
pub const FREEZE_SEND_GAP_MS: i64 = 30 * 60 * 1000;

const START_SOURCE: &str = "start";
const MAX_PRIVATE_READ: u64 = 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;

pub type ReportEvents = Vec<(String, Map<String, Value>)>;
pub type ReportCallback = Box<dyn FnMut(&str) -> bool>;

/// Injectable telemetry backend consumed by [`CrashReports`].
pub trait TelemetrySink {
    fn active(&self) -> bool;
    fn can_send_reports(&self) -> bool;
    fn ai_versions(&self) -> Map<String, Value> {
        Map::new()
    }
    fn capture(&mut self, event: &str, properties: Map<String, Value>) -> bool;
    /// Begins sending `events` in their own batch. Caller completes the send via
    /// [`CrashReports::finish_report_send`].
    fn begin_send_report(&mut self, events: ReportEvents) -> bool;
}

/// Severity of a log entry fed into [`CrashReports::entry_added`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogSeverity {
    Info,
    Warning,
    Error,
}

impl LogSeverity {
    fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }
}

/// Summary of freezes skipped since the previous `$exception` send.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkippedFreezes {
    pub count: i32,
    pub longest_seconds: i32,
}

/// Rate-limits freeze `$exception` events to at most one per gap, summarizing skipped freezes.
#[derive(Debug, Clone)]
pub struct FreezeSendLimit {
    gap_ms: i64,
    last_sent_ms: Option<i64>,
    skipped: SkippedFreezes,
}

impl Default for FreezeSendLimit {
    fn default() -> Self {
        Self::new(FREEZE_SEND_GAP_MS)
    }
}

impl FreezeSendLimit {
    pub fn new(gap_ms: i64) -> Self {
        Self {
            gap_ms,
            last_sent_ms: None,
            skipped: SkippedFreezes::default(),
        }
    }

    /// Returns `None` if this freeze should be held back; otherwise returns the skipped summary.
    pub fn offer(&mut self, now_ms: i64, seconds: i32) -> Option<SkippedFreezes> {
        if let Some(last) = self.last_sent_ms
            && now_ms - last < self.gap_ms
        {
            self.skipped.count += 1;
            self.skipped.longest_seconds = self.skipped.longest_seconds.max(seconds);
            return None;
        }
        self.last_sent_ms = Some(now_ms);
        Some(std::mem::take(&mut self.skipped))
    }
}

/// Result of opening a GitHub issue form from a crash report or Report Issue dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenIssueResult {
    pub complete: bool,
    pub opened: bool,
}

/// Outcome returned by [`CrashReports::finish_report_send`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendCompletion {
    pub kind: String,
    pub source: String,
    pub ok: bool,
    pub automatic: bool,
}

/// Configuration for [`CrashReports`].
pub struct CrashReportsConfig {
    pub crash_record: Option<PathBuf>,
    pub freeze_record: Option<PathBuf>,
    pub pending_file: Option<PathBuf>,
    pub log_tail: Option<PathBuf>,
    pub windows: Option<PathBuf>,
    pub attachments: Option<PathBuf>,
    pub version: String,
    pub os_version: String,
    pub open_url: Box<dyn FnMut(&str) -> bool>,
    pub copy: Box<dyn FnMut(&str)>,
    pub now_ms: Box<dyn Fn() -> i64>,
    pub now_secs: Box<dyn Fn() -> i64>,
}

impl Default for CrashReportsConfig {
    fn default() -> Self {
        Self {
            crash_record: None,
            freeze_record: None,
            pending_file: None,
            log_tail: None,
            windows: None,
            attachments: None,
            version: String::new(),
            os_version: String::new(),
            open_url: Box::new(|_| false),
            copy: Box::new(|_| {}),
            now_ms: Box::new(system_now_ms),
            now_secs: Box::new(system_now_secs),
        }
    }
}

/// Manages crash/freeze detection, privacy scrubbing, pending report persistence, and issue export.
pub struct CrashReports<S: SettingsStorage> {
    settings: Rc<RefCell<Settings<S>>>,
    config: CrashReportsConfig,
    scrubber: CrashScrubber,
    system: System,
    pending: Option<Report>,
    freeze: Option<Report>,
    tail: Vec<String>,
    windows: Vec<Window>,
    sent_text: String,
    current_file: Option<Box<dyn Fn() -> Option<PathBuf>>>,
    issue_log: String,
    issue_file: Option<PathBuf>,
    issue_file_id: Option<(u64, u64)>,
    started: bool,
    sending: bool,
    sending_source: String,
    in_flight: Option<Report>,
    sending_auto: bool,
    freeze_sends: FreezeSendLimit,
    noticed_freezes: Vec<i32>,
}

impl<S: SettingsStorage> CrashReports<S> {
    pub fn new(
        settings: Rc<RefCell<Settings<S>>>,
        telemetry: &dyn TelemetrySink,
        config: CrashReportsConfig,
    ) -> Self {
        let system = System::on_os_version(&config.os_version, &config.version, "", 1, 1.0, "");
        let mut this = Self {
            settings,
            config,
            scrubber: CrashScrubber::new(),
            system,
            pending: None,
            freeze: None,
            tail: Vec::new(),
            windows: Vec::new(),
            sent_text: String::new(),
            current_file: None,
            issue_log: String::new(),
            issue_file: None,
            issue_file_id: None,
            started: false,
            sending: false,
            sending_source: String::new(),
            in_flight: None,
            sending_auto: false,
            freeze_sends: FreezeSendLimit::default(),
            noticed_freezes: Vec::new(),
        };
        this.collect(telemetry);
        this
    }

    pub fn set_known(
        &mut self,
        names: NamesProvider,
        texts: TextsProvider,
        texts_key: Option<TextsKeyProvider>,
    ) {
        self.scrubber.set_known_names(names);
        self.scrubber.set_known_texts(texts, texts_key);
    }

    pub fn cached_scrubber_text_count(&self) -> usize {
        self.scrubber.cached_text_count()
    }

    pub fn set_current_file(&mut self, file: impl Fn() -> Option<PathBuf> + 'static) {
        self.current_file = Some(Box::new(file));
    }

    pub fn set_windows(&mut self, windows: Vec<Window>) {
        if self.windows == windows {
            return;
        }
        self.windows = windows;
        if let Some(path) = &self.config.windows
            && in_private_folder(path)
            && let Ok(bytes) = serde_json::to_vec(&windows_json(&self.windows))
        {
            let _ = write_file_atomically(path, &bytes, None);
        }
    }

    /// Completes any pending crash/freeze report collected on startup and auto-sends when enabled.
    pub fn started(
        &mut self,
        telemetry: &mut dyn TelemetrySink,
        package: &str,
        screens: i32,
        scale: f64,
        layout: &str,
    ) -> bool {
        self.system = System::on_os_version(
            &self.config.os_version,
            &self.config.version,
            package,
            screens,
            scale,
            layout,
        );
        self.system.ai = filter_ai_versions(&telemetry.ai_versions());
        if self.started {
            return false;
        }
        self.started = true;
        if self.pending.is_none() {
            return false;
        }
        let settings_list = settings_summary(&self.settings.borrow());
        let system = self.system.clone();
        if let Some(pending) = &mut self.pending {
            pending.system = system;
            pending.settings = settings_list;
            if !pending.exception_sent
                && telemetry.active()
                && telemetry.capture("$exception", pending.exception_properties())
            {
                pending.exception_sent = true;
            }
        }
        self.save_pending();
        if self.settings.borrow().boolean(ALWAYS_SEND_SETTING) && telemetry.can_send_reports() {
            self.send_auto(telemetry, START_SOURCE)
        } else {
            false
        }
    }

    /// Records a recovered freeze (or slow start), emitting `$exception` per the rate limit
    /// and auto-sending or noticing the user when appropriate.
    pub fn freeze_recovered(
        &mut self,
        telemetry: &mut dyn TelemetrySink,
        record: CrashRecord,
    ) -> Option<i32> {
        let seconds = record.seconds.unwrap_or(0) as i32;
        let is_slow_start = record.is_slow_start();
        let mut r = self.fresh(telemetry);
        r.when_secs = Some((self.config.now_secs)() - i64::from(seconds));
        r.log = self.tail.clone();
        r.recovered = true;
        r.record = Some(record);

        if !is_slow_start {
            let now = (self.config.now_ms)();
            if let Some(skipped) = self.freeze_sends.offer(now, seconds) {
                r.freezes_skipped = skipped.count;
                r.longest_skipped_seconds = skipped.longest_seconds;
            } else {
                r.exception_held = true;
            }
        }
        if !r.exception_held
            && telemetry.active()
            && telemetry.capture("$exception", r.exception_properties())
        {
            r.exception_sent = true;
        }
        self.freeze = Some(r);
        if is_slow_start {
            return None;
        }
        let auto_started = self.settings.borrow().boolean(ALWAYS_SEND_SETTING)
            && telemetry.can_send_reports()
            && self.send_auto(telemetry, "freeze");
        if !auto_started {
            self.noticed_freezes.push(seconds);
            Some(seconds)
        } else {
            None
        }
    }

    /// Resets `exception_sent` flags when usage data is switched off (because Analytics drops its queue).
    pub fn telemetry_active_changed(&mut self, active: bool) {
        if active {
            return;
        }
        if let Some(p) = &mut self.pending {
            p.exception_sent = false;
        }
        if let Some(f) = &mut self.freeze {
            f.exception_sent = false;
        }
        self.save_pending();
    }

    pub fn ai_component_failed(
        &self,
        telemetry: &mut dyn TelemetrySink,
        failed_version: &str,
        failure: &str,
    ) -> bool {
        if !self.settings.borrow().boolean(ALWAYS_SEND_SETTING) || !telemetry.can_send_reports() {
            return false;
        }
        let mut props = self.fresh(telemetry).report_properties("");
        props.remove("log");
        props.insert("kind".into(), Value::String(String::from("ai_component")));
        props.insert(
            "ai_failed_version".into(),
            Value::String(failed_version.to_owned()),
        );
        props.insert("ai_failure".into(), Value::String(failure.to_owned()));
        telemetry.begin_send_report(vec![(String::from("crash_report"), props)])
    }

    pub fn pending(&self) -> &str {
        self.pending.as_ref().map_or("", Report::kind)
    }

    pub fn freeze_offered(&self) -> bool {
        self.freeze.is_some()
    }

    pub fn sending(&self) -> bool {
        self.sending
    }

    pub fn note_limit() -> usize {
        NOTE_CHARS
    }

    pub fn noticed_freezes(&self) -> &[i32] {
        &self.noticed_freezes
    }

    pub fn when(&self, source: &str) -> Option<i64> {
        self.slot(source).as_ref().and_then(|r| r.when_secs)
    }

    pub fn seconds(&self, source: &str) -> i32 {
        self.slot(source)
            .as_ref()
            .and_then(|r| r.record.as_ref())
            .and_then(|rec| rec.seconds)
            .unwrap_or(0) as i32
    }

    pub fn text(&self, source: &str, note: &str) -> String {
        self.slot(source)
            .as_ref()
            .map(|r| r.text(note))
            .unwrap_or_default()
    }

    pub fn sent_text(&self) -> &str {
        &self.sent_text
    }

    pub fn log_tail(&self) -> &[String] {
        &self.tail
    }

    pub fn send(&mut self, telemetry: &mut dyn TelemetrySink, source: &str, note: &str) -> bool {
        let Some(report) = self.slot(source).clone() else {
            return false;
        };
        if self.sending || !telemetry.can_send_reports() {
            return false;
        }
        let mut events = Vec::new();
        if !report.exception_sent && !report.exception_held {
            events.push((String::from("$exception"), report.exception_properties()));
        }
        events.push((String::from("crash_report"), report.report_properties(note)));
        if !telemetry.begin_send_report(events) {
            return false;
        }
        self.sent_text = report.text(note);
        self.in_flight = Some(report);
        if source != START_SOURCE
            && let Some(sending_path) = self.sending_file()
        {
            write_report(&sending_path, self.in_flight.as_ref());
        }
        self.sending = true;
        self.sending_source = source.to_owned();
        self.sending_auto = false;
        true
    }

    /// Completes the active report send started by [`Self::send`] or auto-send.
    pub fn finish_report_send(&mut self, ok: bool) -> Option<SendCompletion> {
        if !self.sending {
            return None;
        }
        let sent_report = self.in_flight.take()?;
        let source = std::mem::take(&mut self.sending_source);
        let kind = sent_report.kind().to_owned();
        let automatic = self.sending_auto;
        self.sending = false;
        self.sending_auto = false;
        if let Some(sending_path) = self.sending_file() {
            write_report(&sending_path, None);
        }
        let current = self
            .slot(&source)
            .as_ref()
            .is_some_and(|r| r.id == sent_report.id);
        let mut kept = source.clone();
        if ok {
            if current {
                self.done(&source);
            }
        } else if source != START_SOURCE {
            if self.pending.is_none() {
                self.pending = Some(sent_report);
                self.save_pending();
                if current {
                    self.freeze = None;
                }
                kept = START_SOURCE.to_owned();
            } else if !current {
                kept.clear();
            }
        }
        Some(SendCompletion {
            kind,
            source: kept,
            ok,
            automatic,
        })
    }

    pub fn open_on_github(&mut self, source: &str, note: &str) -> Option<OpenIssueResult> {
        let report = self.slot(source).clone()?;
        let issue = Issue::from_report(&report, note);
        let result = self.open_issue_obj(&issue);
        if result.opened {
            self.done(source);
        }
        Some(result)
    }

    pub fn dismiss(&mut self, source: &str) {
        self.done(source);
    }

    /// Scrubs and appends a log entry to the bounded in-memory log tail.
    pub fn entry_added(
        &mut self,
        time: &str,
        severity: LogSeverity,
        title: &str,
        text: &str,
        details: &str,
    ) {
        let sev = format!("{:<8}", severity.label());
        let head = format!("{time} {sev}");
        let [scrubbed_text, scrubbed_title_raw, scrubbed_details] =
            self.scrubber.scrub_batch([text, title, details]);
        let scrubbed_title = if title.is_empty() {
            String::new()
        } else {
            format!("{scrubbed_title_raw}: ")
        };
        for (i, line) in scrubbed_text.split('\n').enumerate() {
            if i == 0 {
                self.tail.push(format!("{head}{scrubbed_title}{line}"));
            } else {
                self.tail.push(format!("    {line}"));
            }
        }
        if !details.is_empty() {
            for line in scrubbed_details.split('\n').filter(|l| !l.is_empty()) {
                self.tail.push(format!("    {line}"));
            }
        }
        let taken = std::mem::take(&mut self.tail);
        self.tail = bound_log(taken);
    }

    /// Writes the current scrubbed log tail to disk inside its private folder.
    pub fn write_tail(&self) -> bool {
        self.tail_write().is_some_and(|write| write())
    }

    /// [`Self::write_tail`] as work for another thread. `None` when the tail isn't kept.
    pub fn tail_write(&self) -> Option<impl FnOnce() -> bool + Send + use<S>> {
        let path = self.config.log_tail.clone()?;
        let body = self.tail.join("\n");
        Some(move || {
            in_private_folder(&path) && write_file_atomically(&path, body.as_bytes(), None).is_ok()
        })
    }

    pub fn issue_system_text(&self, telemetry: &dyn TelemetrySink) -> String {
        let r = self.fresh(telemetry);
        format!("{}\n\n{}", r.system_text(), r.settings_text())
    }

    pub fn begin_issue(&mut self) {
        self.issue_log = self.tail.join("\n");
        self.issue_file = self.current_file.as_ref().and_then(|f| f());
        self.issue_file_id = self.issue_file.as_deref().and_then(regular_file_identity);
    }

    pub fn issue_log_text(&self) -> &str {
        &self.issue_log
    }

    pub fn issue_markdown(
        &self,
        telemetry: &dyn TelemetrySink,
        kind: &str,
        title: &str,
        fields: &BTreeMap<String, String>,
        with_log: bool,
    ) -> String {
        self.build_issue(telemetry, kind, title, fields, with_log)
            .markdown()
    }

    pub fn open_issue(
        &mut self,
        telemetry: &dyn TelemetrySink,
        kind: &str,
        title: &str,
        fields: &BTreeMap<String, String>,
        with_log: bool,
    ) -> OpenIssueResult {
        let issue = self.build_issue(telemetry, kind, title, fields, with_log);
        self.open_issue_obj(&issue)
    }

    pub fn copy_issue(
        &mut self,
        telemetry: &dyn TelemetrySink,
        kind: &str,
        title: &str,
        fields: &BTreeMap<String, String>,
        with_log: bool,
    ) {
        let md = self.issue_markdown(telemetry, kind, title, fields, with_log);
        (self.config.copy)(&md);
    }

    pub fn system_summary(&self) -> String {
        format!(
            "HikariSub {} · {} · {}",
            self.system.version, self.system.package, self.system.os_name
        )
    }

    pub fn subtitle_file_name(&self) -> String {
        self.issue_file
            .as_deref()
            .filter(|p| p.is_file())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned()
    }

    /// Zips the snapshotted subtitle file into the private attachments folder, verifying file
    /// identity (device + inode on Unix) and hard size cap (`64 MiB`).
    pub fn zip_subtitle_file(&self) -> Option<PathBuf> {
        let file_path = self.issue_file.as_deref()?;
        let attachments = self.config.attachments.as_deref()?;

        let mut file = File::open(file_path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.file_type().is_file() || meta.len() > MAX_ZIP_BYTES {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let expected = self.issue_file_id?;
            if (meta.dev(), meta.ino()) != expected {
                return None;
            }
        }
        #[cfg(not(unix))]
        {
            let expected = self.issue_file_id?;
            if (0, meta.len()) != expected {
                return None;
            }
        }

        if !private_folder(attachments) {
            return None;
        }
        let mut data = Vec::with_capacity(meta.len() as usize);
        file.by_ref()
            .take(MAX_ZIP_BYTES + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() as u64 > MAX_ZIP_BYTES {
            return None;
        }

        let name = file_path.file_name()?.to_str()?;
        let stem = file_path.file_stem()?.to_str()?;
        let zip_path = attachments.join(format!("{stem}.zip"));
        let _ = fs::remove_file(&zip_path);
        let zip_bytes = build_single_entry_zip(name, &data)?;
        write_file_atomically(&zip_path, &zip_bytes, None).ok()?;
        Some(zip_path)
    }

    pub fn discard_attachments(&self) {
        if let Some(dir) = &self.config.attachments {
            let _ = fs::remove_dir_all(dir);
        }
    }

    fn send_auto(&mut self, telemetry: &mut dyn TelemetrySink, source: &str) -> bool {
        if !self.send(telemetry, source, "") {
            return false;
        }
        self.sending_auto = true;
        true
    }

    fn slot(&self, source: &str) -> &Option<Report> {
        if source == START_SOURCE {
            &self.pending
        } else {
            &self.freeze
        }
    }

    fn fresh(&self, telemetry: &dyn TelemetrySink) -> Report {
        let mut system = self.system.clone();
        system.ai = filter_ai_versions(&telemetry.ai_versions());
        Report {
            id: uuid_v4(),
            system,
            settings: settings_summary(&self.settings.borrow()),
            windows: self.windows.clone(),
            ..Report::default()
        }
    }

    fn collect(&mut self, telemetry: &dyn TelemetrySink) {
        let last_log = self
            .config
            .log_tail
            .as_deref()
            .and_then(read_private)
            .map(|bytes| {
                let text = String::from_utf8_lossy(&bytes);
                let lines: Vec<String> = text
                    .split('\n')
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect();
                bound_log(lines)
            })
            .unwrap_or_default();
        if let Some(path) = &self.config.log_tail {
            let _ = fs::remove_file(path);
        }

        let last_windows = self
            .config
            .windows
            .as_deref()
            .and_then(read_private)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| v.as_array().map(|arr| windows_of(arr)))
            .unwrap_or_default();

        let mut picked_record: Option<CrashRecord> = None;
        let mut picked_when: Option<i64> = None;
        for maybe_path in [&self.config.crash_record, &self.config.freeze_record] {
            let Some(path) = maybe_path else {
                continue;
            };
            if fs::symlink_metadata(path).is_err() {
                continue;
            }
            let modified = fs::symlink_metadata(path)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or_else(|| (self.config.now_secs)());
            if let Some(rec) = read_crash_record(path)
                && (picked_record.is_none() || picked_when.is_some_and(|w| modified > w))
            {
                picked_record = Some(rec);
                picked_when = Some(modified);
            }
            let _ = fs::remove_file(path);
        }

        if let Some(record) = picked_record {
            let mut r = self.fresh(telemetry);
            r.record = Some(record);
            r.when_secs = picked_when;
            r.log = last_log;
            r.windows = last_windows;
            self.pending = Some(r);
            self.save_pending();
            if let Some(sending_path) = self.sending_file() {
                let _ = fs::remove_file(sending_path);
            }
            return;
        }

        if let Some(pending_path) = self.config.pending_file.as_deref()
            && let Some(bytes) = read_private(pending_path)
            && !bytes.is_empty()
        {
            self.pending = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v.as_object().and_then(Report::from_json))
                .filter(|r| r.record.is_some());
            if self.pending.is_none() {
                let _ = fs::remove_file(pending_path);
            }
        }

        if let Some(sending_path) = self.sending_file() {
            if self.pending.is_none()
                && let Some(bytes) = read_private(&sending_path)
                && !bytes.is_empty()
            {
                self.pending = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.as_object().and_then(Report::from_json))
                    .filter(|r| r.record.is_some());
                if self.pending.is_some() {
                    self.save_pending();
                }
            }
            let _ = fs::remove_file(sending_path);
        }
    }

    fn sending_file(&self) -> Option<PathBuf> {
        let pending = self.config.pending_file.as_deref()?;
        let parent = pending.parent()?;
        Some(parent.join("crash-report-sending.json"))
    }

    fn save_pending(&self) {
        if let Some(path) = &self.config.pending_file {
            write_report(path, self.pending.as_ref());
        }
    }

    fn done(&mut self, source: &str) {
        if source == START_SOURCE {
            self.pending = None;
            self.save_pending();
        } else {
            self.freeze = None;
        }
    }

    fn build_issue(
        &self,
        telemetry: &dyn TelemetrySink,
        kind: &str,
        title: &str,
        fields: &BTreeMap<String, String>,
        with_log: bool,
    ) -> Issue {
        let issue_kind = IssueKind::from_str_kind(kind);
        let ids: &[&str] = match issue_kind {
            IssueKind::Feature => &["wanted", "why"],
            IssueKind::Question => &["question"],
            IssueKind::Bug => &["what-happened", "steps", "expected"],
        };
        let mut out_fields = Vec::new();
        for &id in ids {
            out_fields.push((id.to_owned(), fields.get(id).cloned().unwrap_or_default()));
        }
        out_fields.push(("system".into(), self.issue_system_text(telemetry)));
        if with_log && issue_kind == IssueKind::Bug {
            out_fields.push(("log".into(), self.issue_log.clone()));
        }
        Issue {
            kind: issue_kind,
            title: title.trim().to_owned(),
            fields: out_fields,
        }
    }

    fn open_issue_obj(&mut self, issue: &Issue) -> OpenIssueResult {
        let link = issue.link(crate::report::MAX_LINK_LENGTH);
        if !link.complete {
            (self.config.copy)(&issue.markdown());
        }
        let opened = (self.config.open_url)(&link.url);
        if !opened && link.complete {
            (self.config.copy)(&issue.markdown());
        }
        OpenIssueResult {
            complete: link.complete,
            opened,
        }
    }
}

fn filter_ai_versions(raw: &Map<String, Value>) -> Map<String, Value> {
    const ALLOWED: [&str; 5] = [
        "ai_component_version",
        "ai_runtime_version",
        "ai_anthropic_version",
        "ai_openai_version",
        "ai_google_version",
    ];
    let mut kept = Map::new();
    for (k, v) in raw {
        if ALLOWED.contains(&k.as_str()) && v.as_str().is_some_and(crate::record::matches_version) {
            kept.insert(k.clone(), v.clone());
        }
    }
    kept
}

fn write_report(path: &Path, report: Option<&Report>) {
    let Some(report) = report else {
        let _ = fs::remove_file(path);
        return;
    };
    if !in_private_folder(path) {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(&Value::Object(report.to_json())) {
        let _ = write_file_atomically(path, &bytes, None);
    }
}

fn read_private(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_PRIVATE_READ {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(uid) = current_uid()
            && meta.uid() != uid
        {
            return None;
        }
    }
    let mut file = File::open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let fmeta = file.metadata().ok()?;
        if !fmeta.file_type().is_file()
            || fmeta.len() > MAX_PRIVATE_READ
            || (fmeta.dev(), fmeta.ino()) != (meta.dev(), meta.ino())
        {
            return None;
        }
    }
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_PRIVATE_READ + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_PRIVATE_READ {
        return None;
    }
    Some(buf)
}

fn private_folder(folder: &Path) -> bool {
    if folder.as_os_str().is_empty() {
        return false;
    }
    if let Ok(meta) = fs::symlink_metadata(folder)
        && meta.file_type().is_symlink()
    {
        return false;
    }
    if fs::create_dir_all(folder).is_err() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(folder) else {
        return false;
    };
    let valid_dir = !meta.file_type().is_symlink() && meta.file_type().is_dir();
    #[cfg(not(unix))]
    {
        valid_dir
    }
    #[cfg(unix)]
    {
        if !valid_dir {
            return false;
        }
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if let Some(uid) = current_uid()
            && meta.uid() != uid
        {
            return false;
        }
        if let Some(parent) = folder.parent()
            && !parent.as_os_str().is_empty()
        {
            let Ok(pmeta) = fs::metadata(parent) else {
                return false;
            };
            let mode = pmeta.mode();
            if mode & 0o022 != 0 {
                if current_uid().is_some_and(|uid| pmeta.uid() == uid) {
                    if fs::set_permissions(parent, fs::Permissions::from_mode(mode & 0o7755))
                        .is_err()
                    {
                        return false;
                    }
                } else if mode & 0o1000 == 0 {
                    return false;
                }
            }
        }
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).is_ok()
    }
}

fn in_private_folder(path: &Path) -> bool {
    path.parent().is_some_and(private_folder)
}

#[cfg(unix)]
fn current_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self").ok().map(|m| m.uid())
}

fn regular_file_identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(path).ok()?;
        meta.file_type()
            .is_file()
            .then_some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let meta = fs::metadata(path).ok()?;
        meta.file_type().is_file().then_some((0, meta.len()))
    }
}

/// Builds a valid single-entry stored PKZIP archive containing `name` -> `data`.
fn build_single_entry_zip(name: &str, data: &[u8]) -> Option<Vec<u8>> {
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).ok()?;
    let data_len = u32::try_from(data.len()).ok()?;
    let crc = crc32_ieee(data);

    let mut out =
        Vec::with_capacity(30 + name_bytes.len() + data.len() + 46 + name_bytes.len() + 22);
    // Local file header
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
    out.extend_from_slice(&0u16.to_le_bytes()); // compression: store
    out.extend_from_slice(&0u16.to_le_bytes()); // mod time
    out.extend_from_slice(&0u16.to_le_bytes()); // mod date
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra len
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(data);

    let cd_offset = u32::try_from(out.len()).ok()?;
    // Central directory header
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // version made by
    out.extend_from_slice(&20u16.to_le_bytes()); // version needed
    out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
    out.extend_from_slice(&0u16.to_le_bytes()); // store
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra len
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    out.extend_from_slice(name_bytes);

    let cd_size = u32::try_from(out.len()).ok()? - cd_offset;
    // End of central directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Some(out)
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn system_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
