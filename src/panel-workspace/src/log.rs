use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_shell::{
    EmptyStateView, I18nEntity, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    LogNoticeRequest, LogPost, PanelDescriptor, PanelRegistration, ToastHandle, ToastLevel,
    active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::ThemeMetrics;

pub const PANEL_LOG: &str = "Log";
pub const MAX_LOG_ENTRIES: usize = 10_000;
pub const MAX_UNSHOWN_NOTICES: usize = 10;
const INFO_NOTICE_FADES_AFTER: Duration = Duration::from_secs(5);

pub use hikari_shell::LogSeverity;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: i32,
    pub time: String,
    pub severity: LogSeverity,
    pub title: String,
    pub text: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogNotice {
    pub id: i32,
    pub severity: LogSeverity,
    pub title: String,
    pub text: String,
    pub details: String,
    pub window: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogEvent {
    Added(LogEntry),
    Noticed(LogNotice),
    RevealRequested(i32),
}

pub type LogClock = Arc<dyn Fn() -> String + Send + Sync>;

enum QueuedLogOp {
    Log {
        text: String,
        severity: LogSeverity,
        title: String,
    },
    Notice {
        severity: LogSeverity,
        title: String,
        text: String,
        details: String,
        window: i32,
    },
}

/// Thread-safe handle for publishing log entries and notices from worker threads.
#[derive(Clone)]
pub struct LogSender {
    tx: mpsc::SyncSender<QueuedLogOp>,
}

impl LogSender {
    pub fn log(&self, text: impl Into<String>, severity: LogSeverity, title: impl Into<String>) {
        let _ = self.tx.try_send(QueuedLogOp::Log {
            text: text.into(),
            severity,
            title: title.into(),
        });
    }

    pub fn notice(
        &self,
        severity: LogSeverity,
        title: impl Into<String>,
        text: impl Into<String>,
        details: impl Into<String>,
        window: i32,
    ) {
        let _ = self.tx.try_send(QueuedLogOp::Notice {
            severity,
            title: title.into(),
            text: text.into(),
            details: details.into(),
            window,
        });
    }
}

/// Ring-buffered application log with severity/text filtering, reveal/mark, and notice replay.
pub struct LogController {
    entries: VecDeque<LogEntry>,
    first_id: i32,
    counts: [usize; 3],
    show_severity: [bool; 3],
    filter_text: String,
    marked: i32,
    unshown: VecDeque<(i32, i32)>,
    has_notice_listener: bool,
    clock: LogClock,
    tx: mpsc::SyncSender<QueuedLogOp>,
    rx: mpsc::Receiver<QueuedLogOp>,
    emitted_notices: VecDeque<LogNotice>,
    reveal_count: usize,
}

impl Default for LogController {
    fn default() -> Self {
        Self::new()
    }
}

impl LogController {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel(MAX_LOG_ENTRIES);
        Self {
            entries: VecDeque::new(),
            first_id: 1,
            counts: [0; 3],
            show_severity: [true, true, true],
            filter_text: String::new(),
            marked: 0,
            unshown: VecDeque::new(),
            has_notice_listener: false,
            clock: Arc::new(|| "00:00:00".to_owned()),
            tx,
            rx,
            emitted_notices: VecDeque::new(),
            reveal_count: 0,
        }
    }

    pub fn sender(&self) -> LogSender {
        LogSender {
            tx: self.tx.clone(),
        }
    }

    pub fn set_clock(&mut self, clock: LogClock) {
        self.clock = clock;
    }

    pub fn set_notice_listener_connected(&mut self, connected: bool) {
        self.has_notice_listener = connected;
    }

    pub fn notices(&self) -> &VecDeque<LogNotice> {
        &self.emitted_notices
    }

    pub fn reveal_count(&self) -> usize {
        self.reveal_count
    }

    pub fn marked(&self) -> i32 {
        self.marked
    }

    pub fn info_count(&self) -> usize {
        self.counts[LogSeverity::Info as usize]
    }

    pub fn warning_count(&self) -> usize {
        self.counts[LogSeverity::Warning as usize]
    }

    pub fn error_count(&self) -> usize {
        self.counts[LogSeverity::Error as usize]
    }

    pub fn show_info(&self) -> bool {
        self.show_severity[LogSeverity::Info as usize]
    }

    pub fn set_show_info(&mut self, show: bool) {
        self.show_severity[LogSeverity::Info as usize] = show;
    }

    pub fn set_show_severity(&mut self, severity: LogSeverity, show: bool) {
        self.show_severity[severity as usize] = show;
    }

    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    pub fn set_filter_text(&mut self, text: impl Into<String>) {
        self.filter_text = text.into();
    }

    pub fn last_message(&self) -> &str {
        self.entries.back().map_or("", |e| e.text.as_str())
    }

    pub fn line_of(entry: &LogEntry) -> String {
        let mut line = String::with_capacity(entry.time.len() + entry.text.len() + 8);
        line.push_str(&entry.time);
        line.push(' ');
        if !entry.title.is_empty() {
            line.push_str(&entry.title);
            line.push_str(": ");
        }
        line.push_str(&entry.text);
        line.push('\n');
        if !entry.details.is_empty() {
            for detail in entry.details.split('\n') {
                line.push_str("    ");
                line.push_str(detail);
                line.push('\n');
            }
        }
        line
    }

    pub fn history(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(&Self::line_of(entry));
        }
        out
    }

    fn entry_matches(&self, entry: &LogEntry, needle_lower: &str) -> bool {
        if !self.show_severity[entry.severity as usize] {
            return false;
        }
        if needle_lower.is_empty() {
            return true;
        }
        entry.title.to_lowercase().contains(needle_lower)
            || entry.text.to_lowercase().contains(needle_lower)
            || entry.details.to_lowercase().contains(needle_lower)
    }

    pub fn shown_entries(&self) -> Vec<&LogEntry> {
        let needle = self.filter_text.trim().to_lowercase();
        self.entries
            .iter()
            .filter(|e| self.entry_matches(e, &needle))
            .collect()
    }

    /// Returns up to the newest `limit` visible entries in chronological order without scanning the full ring.
    pub fn tail_shown_entries(&self, limit: usize) -> Vec<&LogEntry> {
        let needle = self.filter_text.trim().to_lowercase();
        let mut out: Vec<&LogEntry> = self
            .entries
            .iter()
            .rev()
            .filter(|e| self.entry_matches(e, &needle))
            .take(limit)
            .collect();
        out.reverse();
        out
    }

    pub fn shown_row_count(&self) -> usize {
        self.shown_entries().len()
    }

    pub fn row_of(&self, id: i32) -> Option<usize> {
        self.shown_entries().iter().position(|e| e.id == id)
    }

    pub fn shown_text(&self) -> String {
        let mut out = String::new();
        for entry in self.shown_entries() {
            out.push_str(&Self::line_of(entry));
        }
        out
    }

    pub fn find(&self, id: i32) -> Option<&LogEntry> {
        if id < self.first_id {
            return None;
        }
        let idx = (id - self.first_id) as usize;
        self.entries.get(idx)
    }

    fn add(&mut self, severity: LogSeverity, title: String, text: String, details: String) -> i32 {
        let id = self.first_id + self.entries.len() as i32;
        let time = (self.clock)();
        if self.entries.len() >= MAX_LOG_ENTRIES
            && let Some(dropped) = self.entries.pop_front()
        {
            self.counts[dropped.severity as usize] =
                self.counts[dropped.severity as usize].saturating_sub(1);
            self.first_id += 1;
        }
        self.counts[severity as usize] += 1;
        self.entries.push_back(LogEntry {
            id,
            time,
            severity,
            title,
            text,
            details,
        });
        id
    }

    pub fn log(
        &mut self,
        text: impl Into<String>,
        severity: LogSeverity,
        title: impl Into<String>,
    ) -> i32 {
        self.add(severity, title.into(), text.into(), String::new())
    }

    fn record_emitted_notice(&mut self, notice: LogNotice) {
        if self.emitted_notices.len() >= MAX_LOG_ENTRIES {
            self.emitted_notices.pop_front();
        }
        self.emitted_notices.push_back(notice);
    }

    pub fn notice(
        &mut self,
        severity: LogSeverity,
        title: impl Into<String>,
        text: impl Into<String>,
        details: impl Into<String>,
        window: i32,
    ) -> Option<LogNotice> {
        let id = self.add(severity, title.into(), text.into(), details.into());
        if !self.has_notice_listener {
            self.unshown.push_back((id, window));
            while self.unshown.len() > MAX_UNSHOWN_NOTICES {
                self.unshown.pop_front();
            }
            return None;
        }
        let entry = self.find(id)?.clone();
        let notice = LogNotice {
            id,
            severity: entry.severity,
            title: entry.title,
            text: entry.text,
            details: entry.details,
            window,
        };
        self.record_emitted_notice(notice.clone());
        Some(notice)
    }

    pub fn replay_notices(&mut self) -> Vec<LogNotice> {
        let pending: Vec<(i32, i32)> = self.unshown.drain(..).collect();
        let mut replayed = Vec::new();
        for (id, window) in pending {
            if let Some(entry) = self.find(id).cloned() {
                let notice = LogNotice {
                    id,
                    severity: entry.severity,
                    title: entry.title,
                    text: entry.text,
                    details: entry.details,
                    window,
                };
                self.record_emitted_notice(notice.clone());
                replayed.push(notice);
            }
        }
        replayed
    }

    pub fn reveal(&mut self, id: i32) {
        if let Some(severity) = self.find(id).map(|e| e.severity) {
            self.show_severity[severity as usize] = true;
            if self.row_of(id).is_none() {
                self.filter_text.clear();
            }
        }
        self.marked = id;
        self.reveal_count += 1;
    }

    /// Drains all entries and notices published from background threads via [`LogSender`].
    pub fn drain_queued(&mut self) -> usize {
        let mut drained = 0;
        while let Ok(op) = self.rx.try_recv() {
            match op {
                QueuedLogOp::Log {
                    text,
                    severity,
                    title,
                } => {
                    self.log(text, severity, title);
                }
                QueuedLogOp::Notice {
                    severity,
                    title,
                    text,
                    details,
                    window,
                } => {
                    self.notice(severity, title, text, details, window);
                }
            }
            drained += 1;
        }
        drained
    }
}

/// The application's one Log: every Log panel and the windows model read and write this store.
#[derive(Clone, Default)]
pub struct AppLog(Arc<Mutex<LogController>>);

impl AppLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lock(&self) -> MutexGuard<'_, LogController> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct AppLogHandle(AppLog);

impl Global for AppLogHandle {}

/// The installed application Log, installing it on first use.
pub fn app_log(cx: &mut App) -> AppLog {
    if let Some(handle) = cx.try_global::<AppLogHandle>() {
        return handle.0.clone();
    }
    let log = AppLog::new();
    log.lock().set_clock(Arc::new(|| {
        let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system());
        format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
    }));
    cx.set_global(AppLogHandle(log.clone()));
    let sink = log.clone();
    hikari_shell::set_app_log_sink(cx, move |post, cx| {
        match post {
            LogPost::Line {
                severity,
                title,
                text,
            } => {
                sink.lock().log(text, severity, title);
            }
            LogPost::Notice(request) => {
                pop_notice(&request, cx);
                let window = request.window.map_or(0, |window| window.0 as i32);
                sink.lock().notice(
                    request.severity,
                    request.title,
                    request.text,
                    request.details,
                    window,
                );
            }
        }
        cx.refresh_windows();
    });
    log
}

fn pop_notice(request: &LogNoticeRequest, cx: &mut App) {
    let Some(toasts) = cx
        .try_global::<ToastHandle>()
        .map(|handle| handle.0.clone())
    else {
        return;
    };
    let (level, fades_after) = match request.severity {
        LogSeverity::Info => (ToastLevel::Info, Some(INFO_NOTICE_FADES_AFTER)),
        LogSeverity::Warning => (ToastLevel::Warning, None),
        LogSeverity::Error => (ToastLevel::Error, None),
    };
    let message = if request.title.is_empty() {
        request.text.clone()
    } else {
        format!("{}: {}", request.title, request.text)
    };
    toasts.update(cx, |host, cx| {
        host.push(level, message, fades_after, cx);
    });
}

/// GPUI Dock panel rendering the application [`LogController`].
pub struct LogPanelView {
    title: SharedString,
    empty_title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    log: AppLog,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for LogPanelView {}

impl LogPanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, log: AppLog, cx: &mut Context<Self>) -> Self {
        let (title, empty_title, cached_i18n_gen, i18n_sub) = match &i18n {
            Some(entity) => {
                let r = entity.read(cx);
                let title = SharedString::from(r.get("main-window-log").into_owned());
                let empty =
                    SharedString::from(r.get("main-window-nothing-logged-yet").into_owned());
                let i18n_gen = r.generation();
                let sub = cx.subscribe(entity, |this, _, _: &LocaleChanged, cx| {
                    this.refresh_i18n_if_needed(cx);
                    cx.notify();
                });
                (title, empty, i18n_gen, Some(sub))
            }
            None => {
                let fallback = I18n::bundled();
                (
                    SharedString::from(fallback.get("main-window-log").into_owned()),
                    SharedString::from(fallback.get("main-window-nothing-logged-yet").into_owned()),
                    0,
                    None,
                )
            }
        };
        Self {
            title,
            empty_title,
            cached_i18n_gen,
            i18n,
            log,
            focus_handle: cx.focus_handle(),
            _i18n_sub: i18n_sub,
        }
    }

    pub fn title_text(&self) -> &SharedString {
        &self.title
    }

    pub fn empty_title_text(&self) -> &SharedString {
        &self.empty_title
    }

    fn refresh_i18n_if_needed(&mut self, cx: &App) {
        let Some(entity) = &self.i18n else {
            return;
        };
        let r = entity.read(cx);
        if r.generation() != self.cached_i18n_gen {
            self.title = SharedString::from(r.get("main-window-log").into_owned());
            self.empty_title =
                SharedString::from(r.get("main-window-nothing-logged-yet").into_owned());
            self.cached_i18n_gen = r.generation();
        }
    }

    pub fn controller(&self) -> MutexGuard<'_, LogController> {
        self.log.lock()
    }

    pub fn drain_queued(&mut self, cx: &mut Context<Self>) -> usize {
        let n = self.log.lock().drain_queued();
        if n > 0 {
            cx.notify();
        }
        n
    }
}

impl Focusable for LogPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for LogPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_LOG
    }
}

impl Panel for LogPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.title.clone()
    }
}

impl Render for LogPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        let dir = self
            .i18n
            .as_ref()
            .map(|entity| entity.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let warn = colour_to_rgba(roles.warning());
        let err = colour_to_rgba(roles.danger());
        let sel = colour_to_rgba(roles.select());
        let pad = panel_padding_px();

        let controller = self.log.lock();
        let shown = controller.tail_shown_entries(200);
        if shown.is_empty() {
            return div()
                .id("log-panel-empty")
                .size_full()
                .bg(bg)
                .p(pad)
                .track_focus(&self.focus_handle)
                .child(EmptyStateView::new(self.empty_title.clone()))
                .into_any_element();
        }

        let marked = controller.marked();
        let mut list = div()
            .id("log-panel-list")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[0]))
            .p(pad)
            .bg(bg)
            .track_focus(&self.focus_handle);

        for entry in shown {
            let ink = match entry.severity {
                LogSeverity::Info => text,
                LogSeverity::Warning => warn,
                LogSeverity::Error => err,
            };
            let mut row = div()
                .flex()
                .flex_row_for(dir)
                .gap(px(ThemeMetrics::SPACING[1]))
                .px(px(ThemeMetrics::SPACING[1]))
                .text_align_for(dir)
                .child(div().text_color(muted).child(entry.time.clone()))
                .child(div().text_color(ink).child(entry.text.clone()));
            if entry.id == marked {
                row = row.bg(sel);
            }
            list = list.child(row);
        }

        list.into_any_element()
    }
}

/// [`PanelRegistration`] factory for the Log panel registered by `hikari-app`.
pub struct LogPanelRegistration;

impl PanelRegistration for LogPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::core_panel(PANEL_LOG, "main-window-log");
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_LOG"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let i18n = i18n.clone();
        let log = app_log(cx);
        let entity = cx.new(|cx| LogPanelView::new(Some(i18n), log, cx));
        DockPanelEntry::new(meta, entity)
    }
}
