use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui::{Context, IntoElement, Render, Window, div};
use hikari_crash_report::{
    CrashRecord, CrashReports, FREEZE_TYPE, LogSeverity, SLOW_START_TYPE, TelemetrySink,
};
use hikari_document::{DocumentId, DocumentStore};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{Settings, SettingsStorage, ids};
use hikari_theme::BuiltinTheme;

/// Notice severity rendered by the shell toast/notice center for crash/freeze events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashNoticeSeverity {
    Info,
    Warning,
}

/// One crash or freeze notice posted to the shell notice stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashNoticeEntry {
    pub title: String,
    pub severity: CrashNoticeSeverity,
    pub action_source: Option<String>,
    pub sent_readonly: bool,
}

/// State of the Crash / Freeze Report modal window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrashReportDialogState {
    pub visible: bool,
    pub title: String,
    pub headline: String,
    pub source: String,
    pub note: String,
    pub expanded: bool,
    pub read_only_sent: bool,
    pub send_visible: bool,
    pub close_visible: bool,
    pub report_text: String,
}

/// Wizard step inside the Report Issue dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReportIssueStep {
    #[default]
    Compose,
    Finished,
}

/// State of the Report an Issue modal window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportIssueDialogState {
    pub visible: bool,
    pub kind: String,
    pub thumbnail_ready: bool,
    pub title: String,
    pub first: String,
    pub second: String,
    pub with_log: bool,
    pub with_log_visible: bool,
    pub open_enabled: bool,
    pub step: ReportIssueStep,
    pub done_visible: bool,
    pub opened_visible: bool,
}

/// Snapshot of the `updates.privacy` settings surface showing crash-report preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatesPrivacySettingsView {
    pub visible: bool,
    pub page: String,
    pub always_send_crash_reports_visible: bool,
    pub always_send_crash_reports_checked: bool,
    pub theme: BuiltinTheme,
}

/// L3 controller coordinating `hikari_crash_report::CrashReports` with the Crash Report dialog,
/// Report Issue dialog, shell notices, and live open-document scrubber tracking.
pub struct CrashReportSessionController<S: SettingsStorage> {
    reports: CrashReports<S>,
    settings: Rc<RefCell<Settings<S>>>,
    i18n: I18n,
    crash_dialog: CrashReportDialogState,
    issue_dialog: ReportIssueDialogState,
    notices: Vec<CrashNoticeEntry>,
}

impl<S: SettingsStorage> CrashReportSessionController<S> {
    pub fn new(reports: CrashReports<S>, settings: Rc<RefCell<Settings<S>>>, i18n: I18n) -> Self {
        Self {
            reports,
            settings,
            i18n,
            crash_dialog: CrashReportDialogState::default(),
            issue_dialog: ReportIssueDialogState::default(),
            notices: Vec::new(),
        }
    }

    pub fn reports(&self) -> &CrashReports<S> {
        &self.reports
    }

    pub fn reports_mut(&mut self) -> &mut CrashReports<S> {
        &mut self.reports
    }

    pub fn crash_dialog(&self) -> &CrashReportDialogState {
        &self.crash_dialog
    }

    pub fn issue_dialog(&self) -> &ReportIssueDialogState {
        &self.issue_dialog
    }

    pub fn notices(&self) -> &[CrashNoticeEntry] {
        &self.notices
    }

    /// Connects `CrashReports::set_known` to a shared `DocumentStore` and open-tab list so scrubbed
    /// file paths and line texts stay in sync with open, reload, draft commit, undo/redo, command, and close.
    pub fn bind_document_store(
        &mut self,
        store: Arc<Mutex<DocumentStore>>,
        open_ids: Arc<Mutex<Vec<DocumentId>>>,
    ) {
        let store_names = Arc::clone(&store);
        let ids_names = Arc::clone(&open_ids);
        let store_texts = Arc::clone(&store);
        let ids_texts = Arc::clone(&open_ids);
        let store_key = store;
        let ids_key = open_ids;
        self.reports.set_known(
            Box::new(move || {
                let Ok(s) = store_names.lock() else {
                    return Vec::new();
                };
                let Ok(ids) = ids_names.lock() else {
                    return Vec::new();
                };
                ids.iter()
                    .filter_map(|&id| s.destination(id).map(|p| p.to_string_lossy().into_owned()))
                    .collect()
            }),
            Box::new(move || {
                let Ok(s) = store_texts.lock() else {
                    return Vec::new();
                };
                let Ok(ids) = ids_texts.lock() else {
                    return Vec::new();
                };
                let mut texts = Vec::new();
                for &id in ids.iter() {
                    if let Some(session) = s.session(id) {
                        for line in session.document().lines() {
                            let text = String::from_utf8_lossy(&line.text).into_owned();
                            if !text.is_empty() {
                                texts.push(text);
                            }
                        }
                    }
                }
                texts
            }),
            Some(Box::new(move || {
                let Ok(s) = store_key.lock() else {
                    return Vec::new();
                };
                let Ok(ids) = ids_key.lock() else {
                    return Vec::new();
                };
                let mut key = Vec::with_capacity(ids.len() * 4);
                for &id in ids.iter() {
                    if let Some(session) = s.session(id) {
                        key.push(id.0);
                        key.push(s.generation(id));
                        key.push(session.revision());
                        key.push(session.content_id().0);
                    }
                }
                key
            })),
        );
    }

    pub fn started(
        &mut self,
        telemetry: &mut dyn TelemetrySink,
        package: &str,
        screens: i32,
        scale: f64,
        layout: &str,
    ) {
        let auto_sent = self
            .reports
            .started(telemetry, package, screens, scale, layout);
        if auto_sent {
            if let Some(done) = self.reports.finish_report_send(true)
                && done.ok
            {
                self.notices.insert(
                    0,
                    CrashNoticeEntry {
                        title: self
                            .i18n
                            .get("reports-hikarisub-closed-unexpectedly-a-crash")
                            .into_owned(),
                        severity: CrashNoticeSeverity::Info,
                        action_source: Some("sent".to_owned()),
                        sent_readonly: true,
                    },
                );
            }
            return;
        }
        if !self.reports.pending().is_empty() {
            self.open_crash_dialog("start", false);
        }
    }

    pub fn freeze_recovered(&mut self, telemetry: &mut dyn TelemetrySink, record: CrashRecord) {
        let seconds = record.seconds.unwrap_or(0);
        self.reports.freeze_recovered(telemetry, record);
        if self.reports.freeze_offered() {
            let mut args = FluentArgs::new();
            args.set("count", seconds as i64);
            let title = self.i18n.format(
                "reports-hikarisub-stopped-responding-for-seconds-eecaeaa2",
                &args,
            );
            self.notices.insert(
                0,
                CrashNoticeEntry {
                    title,
                    severity: CrashNoticeSeverity::Warning,
                    action_source: Some("freeze".to_owned()),
                    sent_readonly: false,
                },
            );
        }
    }

    pub fn trigger_notice_action(&mut self, index: usize) -> bool {
        let Some(notice) = self.notices.get(index).cloned() else {
            return false;
        };
        let Some(source) = notice.action_source else {
            return false;
        };
        self.open_crash_dialog(&source, notice.sent_readonly);
        true
    }

    pub fn set_crash_note(&mut self, note: impl Into<String>) {
        self.crash_dialog.note = note.into();
        self.refresh_crash_report_text();
    }

    pub fn set_crash_expanded(&mut self, expanded: bool) {
        self.crash_dialog.expanded = expanded;
        self.refresh_crash_report_text();
    }

    pub fn send_crash_report(&mut self, telemetry: &mut dyn TelemetrySink) -> bool {
        let source = self.crash_dialog.source.clone();
        let note = self.crash_dialog.note.clone();
        if !self.reports.send(telemetry, &source, &note) {
            return false;
        }
        let completion = self.reports.finish_report_send(true);
        self.crash_dialog.visible = false;
        if completion.is_some_and(|c| c.ok) {
            self.notices.insert(
                0,
                CrashNoticeEntry {
                    title: self
                        .i18n
                        .get("reports-crash-report-sent-thank-you")
                        .into_owned(),
                    severity: CrashNoticeSeverity::Info,
                    action_source: None,
                    sent_readonly: false,
                },
            );
        }
        true
    }

    pub fn dont_send_crash_report(&mut self) {
        let source = self.crash_dialog.source.clone();
        self.reports.dismiss(&source);
        self.crash_dialog.visible = false;
    }

    pub fn open_crash_on_github(&mut self) -> bool {
        let source = self.crash_dialog.source.clone();
        let note = self.crash_dialog.note.clone();
        let res = self.reports.open_on_github(&source, &note);
        self.crash_dialog.visible = false;
        res.is_some_and(|r| r.opened)
    }

    pub fn close_crash_dialog(&mut self) {
        self.crash_dialog.visible = false;
    }

    pub fn log_entry(&mut self, severity: LogSeverity, text: &str) {
        self.reports.entry_added("00:00:00", severity, "", text, "");
    }

    pub fn open_report_issue(&mut self) {
        self.reports.begin_issue();
        self.issue_dialog = ReportIssueDialogState {
            visible: true,
            kind: "bug".to_owned(),
            thumbnail_ready: true,
            title: String::new(),
            first: String::new(),
            second: String::new(),
            with_log: true,
            with_log_visible: true,
            open_enabled: false,
            step: ReportIssueStep::Compose,
            done_visible: false,
            opened_visible: false,
        };
    }

    pub fn set_issue_kind(&mut self, kind: &str) {
        self.issue_dialog.kind = kind.to_owned();
        let is_bug = kind == "bug";
        self.issue_dialog.with_log_visible = is_bug;
        if !is_bug {
            self.issue_dialog.with_log = false;
        }
        self.refresh_issue_open_enabled();
    }

    pub fn set_issue_title(&mut self, title: impl Into<String>) {
        self.issue_dialog.title = title.into();
        self.refresh_issue_open_enabled();
    }

    pub fn set_issue_first(&mut self, first: impl Into<String>) {
        self.issue_dialog.first = first.into();
        self.refresh_issue_open_enabled();
    }

    pub fn set_issue_second(&mut self, second: impl Into<String>) {
        self.issue_dialog.second = second.into();
    }

    pub fn click_issue_open(&mut self, telemetry: &dyn TelemetrySink) -> bool {
        if !self.issue_dialog.open_enabled {
            return false;
        }
        let mut fields = BTreeMap::new();
        match self.issue_dialog.kind.as_str() {
            "feature" => {
                fields.insert("wanted".to_owned(), self.issue_dialog.first.clone());
                if !self.issue_dialog.second.is_empty() {
                    fields.insert("why".to_owned(), self.issue_dialog.second.clone());
                }
            }
            "question" => {
                fields.insert("question".to_owned(), self.issue_dialog.first.clone());
            }
            _ => {
                fields.insert("what".to_owned(), self.issue_dialog.first.clone());
                if !self.issue_dialog.second.is_empty() {
                    fields.insert("steps".to_owned(), self.issue_dialog.second.clone());
                }
            }
        }
        let with_log = self.issue_dialog.with_log_visible && self.issue_dialog.with_log;
        let result = self.reports.open_issue(
            telemetry,
            &self.issue_dialog.kind,
            &self.issue_dialog.title,
            &fields,
            with_log,
        );
        self.issue_dialog.step = ReportIssueStep::Finished;
        self.issue_dialog.done_visible = true;
        self.issue_dialog.opened_visible = result.opened;
        result.opened
    }

    pub fn click_issue_done(&mut self) {
        self.reports.discard_attachments();
        self.issue_dialog.visible = false;
    }

    pub fn open_updates_privacy_settings(&self, theme: BuiltinTheme) -> UpdatesPrivacySettingsView {
        let checked = self
            .settings
            .borrow()
            .boolean(ids::PRIVACY_ALWAYS_SEND_CRASH_REPORTS);
        UpdatesPrivacySettingsView {
            visible: true,
            page: "updates.privacy".to_owned(),
            always_send_crash_reports_visible: true,
            always_send_crash_reports_checked: checked,
            theme,
        }
    }

    fn open_crash_dialog(&mut self, source: &str, read_only_sent: bool) {
        let is_freeze = source == "freeze";
        let title = if is_freeze {
            self.i18n.get("reports-report-a-freeze").into_owned()
        } else {
            self.i18n
                .get("reports-hikarisub-closed-unexpectedly")
                .into_owned()
        };
        let headline = if is_freeze {
            let secs = self.reports.seconds(source);
            let mut args = FluentArgs::new();
            args.set("count", secs as i64);
            self.i18n.format(
                "reports-hikarisub-stopped-responding-for-seconds-eecaeaa2",
                &args,
            )
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", self.i18n.get("reports-just-now").into_owned());
            self.i18n.format("reports-hikarisub-crashed", &args)
        };
        let report_text = if read_only_sent {
            self.reports.sent_text().to_owned()
        } else {
            self.reports.text(source, "")
        };
        self.crash_dialog = CrashReportDialogState {
            visible: true,
            title,
            headline,
            source: source.to_owned(),
            note: String::new(),
            expanded: read_only_sent,
            read_only_sent,
            send_visible: !read_only_sent,
            close_visible: read_only_sent,
            report_text,
        };
    }

    fn refresh_crash_report_text(&mut self) {
        if self.crash_dialog.read_only_sent {
            self.crash_dialog.report_text = self.reports.sent_text().to_owned();
        } else if !self.crash_dialog.source.is_empty() {
            self.crash_dialog.report_text = self
                .reports
                .text(&self.crash_dialog.source, &self.crash_dialog.note);
        }
    }

    fn refresh_issue_open_enabled(&mut self) {
        self.issue_dialog.open_enabled = !self.issue_dialog.title.trim().is_empty()
            && !self.issue_dialog.first.trim().is_empty();
    }
}

/// Tracks whether a watched GPUI window has completed its first frame so startup freezes
/// (`APP_SLOW_START`, `startup = true`) transition to steady-state hangs (`APP_HANG`, `startup = false`).
#[derive(Debug, Clone)]
pub struct FirstFrameWatchdog {
    version: String,
    first_frame_painted: Arc<AtomicBool>,
}

impl FirstFrameWatchdog {
    pub fn new(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            first_frame_painted: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn first_frame_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.first_frame_painted)
    }

    pub fn has_painted_first_frame(&self) -> bool {
        self.first_frame_painted.load(Ordering::Acquire)
    }

    pub fn mark_first_frame(&self) {
        self.first_frame_painted.store(true, Ordering::Release);
    }

    pub fn record_hang(&self, seconds: u64) -> CrashRecord {
        let startup = !self.has_painted_first_frame();
        CrashRecord {
            version: self.version.clone(),
            record_type: if startup {
                SLOW_START_TYPE.to_owned()
            } else {
                FREEZE_TYPE.to_owned()
            },
            mechanism: "watchdog".to_owned(),
            seconds: Some(seconds),
            startup,
            ..CrashRecord::default()
        }
    }
}

/// Minimal GPUI view that notifies [`FirstFrameWatchdog`] on its first rendered frame.
pub struct FirstFrameWatchedView {
    first_frame: Arc<AtomicBool>,
}

impl FirstFrameWatchedView {
    pub fn new(watchdog: &FirstFrameWatchdog) -> Self {
        Self {
            first_frame: watchdog.first_frame_flag(),
        }
    }
}

impl Render for FirstFrameWatchedView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.first_frame.store(true, Ordering::Release);
        div()
    }
}
