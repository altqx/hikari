use std::borrow::Cow;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Global, HighlightStyle, KeyDownEvent, ListAlignment,
    ListState, MouseButton, MouseDownEvent, Render, SharedString, Subscription, Window, accesskit,
    div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_shell::controls::{
    Button, LazyRows, ScrollBar, SelectableText, TextField, TextSelection, ToolButton,
    expect_row_height, reveal_row, tinted_icon,
};
use hikari_shell::{
    CommandRegistry, EmptyStateView, I18nEntity, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, LogNoticeRequest, LogPost, LoggedToast, PanelDescriptor,
    PanelRegistration, ToastButton, ToastHandle, ToastLevel, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Colour, Roles, TypeRole, UiFontStyled};

pub const PANEL_LOG: &str = "Log";
pub const MAX_LOG_ENTRIES: usize = 10_000;
pub const MAX_UNSHOWN_NOTICES: usize = 10;
const ENTRY_HEIGHT: f32 = 22.0;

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
pub type LogMask = Arc<dyn Fn(&str) -> String + Send + Sync>;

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
    mask: LogMask,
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
            mask: Arc::new(str::to_owned),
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

    /// Passes every text through `mask` before it is stored.
    pub fn set_mask(&mut self, mask: LogMask) {
        self.mask = mask;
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

    pub fn shows_severity(&self, severity: LogSeverity) -> bool {
        self.show_severity[severity as usize]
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
            title: (self.mask)(&title),
            text: (self.mask)(&text),
            details: (self.mask)(&details),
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

    pub fn last_entry(&self) -> Option<&LogEntry> {
        self.entries.back()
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

type LogWatcher = Rc<dyn Fn(&LogEntry, &mut App)>;

#[derive(Default)]
struct LogWatchers(Vec<LogWatcher>);

impl Global for LogWatchers {}

/// Calls `watcher` with every entry of the application Log as it is stored, the ones it has already first.
pub fn watch_app_log(cx: &mut App, watcher: impl Fn(&LogEntry, &mut App) + 'static) {
    let stored: Vec<LogEntry> = app_log(cx).lock().entries.iter().cloned().collect();
    for entry in &stored {
        watcher(entry, cx);
    }
    cx.default_global::<LogWatchers>().0.push(Rc::new(watcher));
}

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
                let window = request.window.map_or(0, |window| window.0 as i32);
                let entry = {
                    let mut log = sink.lock();
                    log.notice(
                        request.severity,
                        request.title.clone(),
                        request.text.clone(),
                        request.details.clone(),
                        window,
                    );
                    log.entries.back().map(|entry| entry.id)
                };
                pop_notice(&request, entry, cx);
            }
        }
        let added = sink.lock().last_entry().cloned();
        let watchers = cx.default_global::<LogWatchers>().0.clone();
        for watcher in watchers {
            added.iter().for_each(|entry| watcher(entry, cx));
        }
        cx.refresh_windows();
    });
    log
}

fn pop_notice(request: &LogNoticeRequest, entry: Option<i32>, cx: &mut App) {
    let Some(toasts) = cx
        .try_global::<ToastHandle>()
        .map(|handle| handle.0.clone())
    else {
        return;
    };
    let level = match request.severity {
        LogSeverity::Info => ToastLevel::Info,
        LogSeverity::Warning => ToastLevel::Warning,
        LogSeverity::Error => ToastLevel::Error,
    };
    let (title, text) = if request.title.is_empty() {
        (request.text.clone(), String::new())
    } else {
        (request.title.clone(), request.text.clone())
    };
    let details = entry.filter(|_| !request.details.is_empty());
    let actions = request
        .action
        .as_ref()
        .map(|action| {
            let command = action.command;
            let args = action.args.clone();
            ToastButton::new(
                action.label_ftl,
                Some(Arc::new(move |cx: &mut App| {
                    let _ = CommandRegistry::dispatch_global(command, &args, None, cx);
                })),
            )
        })
        .into_iter()
        .collect();
    toasts.update(cx, |host, cx| {
        host.push_logged(
            LoggedToast {
                level,
                title: title.into(),
                text: text.into(),
                details,
                window: request.window,
                actions,
            },
            cx,
        );
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogText {
    Message,
    Details,
}

impl LogText {
    fn of(self, entry: &LogEntry) -> String {
        match self {
            Self::Details => entry.details.clone(),
            Self::Message if entry.title.is_empty() => entry.text.clone(),
            Self::Message => format!("{} {}", entry.title, entry.text),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LogSelection {
    entry: i32,
    text: LogText,
    span: TextSelection,
}

/// GPUI Dock panel rendering the application [`LogController`].
pub struct LogPanelView {
    title: SharedString,
    empty_title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    log: AppLog,
    focus_handle: FocusHandle,
    filter: Entity<InputState>,
    filter_placeholder: SharedString,
    rows: ListState,
    list_focus: FocusHandle,
    shown_ids: Vec<i32>,
    current: Option<i32>,
    selection: Option<LogSelection>,
    revealed_count: usize,
    _i18n_sub: Option<Subscription>,
    _filter_sub: Subscription,
}

impl EventEmitter<PanelEvent> for LogPanelView {}

impl LogPanelView {
    pub fn new(
        i18n: Option<Entity<I18nEntity>>,
        log: AppLog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx));
        let filter_sub = cx.subscribe(&filter, |this, filter, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = filter.read(cx).value().to_string();
                this.log.lock().set_filter_text(text);
                cx.notify();
            }
        });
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
            filter,
            filter_placeholder: SharedString::default(),
            rows: ListState::new(0, ListAlignment::Top, px(200.0)),
            list_focus: cx.focus_handle().tab_stop(true),
            shown_ids: Vec::new(),
            current: None,
            selection: None,
            revealed_count: 0,
            _i18n_sub: i18n_sub,
            _filter_sub: filter_sub,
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

impl LogPanelView {
    fn tr(&self, id: &str, cx: &App) -> SharedString {
        match &self.i18n {
            Some(entity) => SharedString::from(entity.read(cx).get(id).into_owned()),
            None => SharedString::from(I18n::bundled().get(id).into_owned()),
        }
    }

    fn layout_direction(&self, cx: &App) -> LayoutDirection {
        self.i18n
            .as_ref()
            .map(|entity| entity.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr)
    }

    fn sync_rows(&mut self) {
        let ids: Vec<i32> = self
            .log
            .lock()
            .shown_entries()
            .iter()
            .map(|e| e.id)
            .collect();
        if ids == self.shown_ids {
            return;
        }
        let old = &self.shown_ids;
        let dropped = ids
            .first()
            .and_then(|first| old.iter().position(|id| id == first));
        match dropped {
            Some(dropped) if ids.starts_with(&old[dropped..]) => {
                let kept = old.len() - dropped;
                self.rows.splice(0..dropped, 0);
                self.rows.splice(kept..kept, ids.len() - kept);
            }
            _ => self.rows.reset(ids.len()),
        }
        expect_row_height(&self.rows, px(ENTRY_HEIGHT));
        self.shown_ids = ids;
    }

    fn reveal_marked_row(&mut self) {
        let (marked, count) = {
            let log = self.log.lock();
            (log.marked(), log.reveal_count())
        };
        if count == self.revealed_count {
            return;
        }
        self.revealed_count = count;
        if let Some(row) = self.shown_ids.iter().position(|id| *id == marked) {
            self.current = Some(marked);
            reveal_row(&self.rows, row);
        }
    }

    fn list_has_keyboard(&self, window: &Window) -> bool {
        self.list_focus.is_focused(window) || self.focus_handle.is_focused(window)
    }

    fn current_row(&self) -> Option<usize> {
        let current = self.current?;
        self.shown_ids.iter().position(|id| *id == current)
    }

    fn go_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(id) = self.shown_ids.get(row) else {
            return;
        };
        self.current = Some(*id);
        self.selection = None;
        reveal_row(&self.rows, row);
        cx.notify();
    }

    fn copied_text(&self) -> Option<String> {
        let log = self.log.lock();
        let chosen = self.selection.and_then(|selection| {
            let text = selection.text.of(log.find(selection.entry)?);
            selection.span.of(&text).map(str::to_owned)
        });
        chosen.or_else(|| {
            let row = self.current_row()?;
            log.find(self.shown_ids[row]).map(LogController::line_of)
        })
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if modifiers.secondary(cx) && key == "c" {
            let Some(text) = self.copied_text() else {
                return false;
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return true;
        }
        if modifiers.modified() {
            return false;
        }
        let row = self.current_row();
        let target = match key {
            "up" => row.map_or(0, |row| row.saturating_sub(1)),
            "down" => row.map_or(0, |row| row + 1),
            "home" => 0,
            "end" => self.shown_ids.len().saturating_sub(1),
            _ => return false,
        };
        self.go_to_row(target, cx);
        true
    }

    fn selectable(&self, entry: &LogEntry, text: LogText, cx: &Context<Self>) -> SelectableText {
        let id = entry.id;
        let span = self
            .selection
            .filter(|s| s.entry == id && s.text == text)
            .map(|s| s.span);
        let name = match text {
            LogText::Message => "logEntryText",
            LogText::Details => "logEntryDetails",
        };
        let view = cx.weak_entity();
        SelectableText::new(name, text.of(entry), span, move |span, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.selection = Some(LogSelection {
                    entry: id,
                    text,
                    span,
                });
                cx.notify();
            });
        })
    }

    fn render_entry(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let log = self.log.clone();
        let controller = log.lock();
        let Some(entry) = self.shown_ids.get(row).and_then(|id| controller.find(*id)) else {
            return div().into_any_element();
        };
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let dir = self.layout_direction(cx);
        let (ink, accent) = severity_ink(entry.severity, &roles);
        let is_marked = entry.id == controller.marked();
        let id = entry.id;
        let is_current = self.current == Some(id);
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        let message = self
            .selectable(entry, LogText::Message, cx)
            .highlight(0..entry.title.len(), bold);
        let details = (!entry.details.is_empty())
            .then(|| self.selectable(entry, LogText::Details, cx))
            .map(|details| div().ps_for(dir, px(14.0)).text_color(muted).child(details));
        let spoken = [&entry.title, &entry.text, &entry.details]
            .into_iter()
            .filter(|part| !part.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        div()
            .id(("log-entry", entry.id as usize))
            .w_full()
            .role(accesskit::Role::ListItem)
            .aria_label(spoken)
            .aria_position_in_set(row)
            .aria_selected(is_current)
            .when(is_current, |row| row.aria_active_descendant())
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if event.button == MouseButton::Left {
                    this.current = Some(id);
                    this.selection = None;
                    cx.notify();
                }
            }))
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(3.0))
            .when(
                is_marked || is_current && self.list_has_keyboard(window),
                |d| d.bg(colour_to_rgba(roles.select())),
            )
            .when(is_marked, |d| {
                d.child(
                    div()
                        .absolute()
                        .end_for(dir.flipped(), px(0.0))
                        .top_0()
                        .bottom_0()
                        .w(px(2.0))
                        .bg(colour_to_rgba(roles.accent())),
                )
            })
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(muted)
                    .child(SharedString::from(entry.time.clone())),
            )
            .child(div().mt(px(1.0)).child(tinted_icon(
                severity_icon(entry.severity),
                16.0,
                ink,
                accent,
                window,
                cx,
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(message)
                    .children(details),
            )
            .into_any_element()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.list_has_keyboard(window) {
            if self.on_list_key(event, cx) {
                cx.stop_propagation();
            }
            return;
        }
        let filter = self.filter.read(cx);
        if event.keystroke.key != "escape"
            || !filter.focus_handle(cx).is_focused(window)
            || filter.value().is_empty()
        {
            return;
        }
        self.log.lock().set_filter_text("");
        self.show_filter(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn show_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.log.lock().filter_text().to_owned();
        let placeholder = self.tr("main-window-filter", cx);
        let placeholder_changed = placeholder != self.filter_placeholder;
        self.filter.update(cx, |filter, cx| {
            if filter.value() != text {
                filter.set_value(text, window, cx);
            }
            if placeholder_changed {
                filter.set_placeholder(placeholder.clone(), window, cx);
            }
        });
        self.filter_placeholder = placeholder;
    }
}

fn severity_icon(severity: LogSeverity) -> &'static str {
    match severity {
        LogSeverity::Info => "notice-info",
        LogSeverity::Warning => "notice-warning",
        LogSeverity::Error => "notice-error",
    }
}

fn severity_ink(severity: LogSeverity, roles: &Roles) -> (Colour, Colour) {
    match severity {
        LogSeverity::Info => (roles.text(), roles.accent()),
        LogSeverity::Warning => (roles.warning(), roles.warning()),
        LogSeverity::Error => (roles.danger(), roles.danger()),
    }
}

impl Render for LogPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.show_filter(window, cx);
        let dir = self.layout_direction(cx);
        let roles = active_theme(cx).roles;

        let (infos, warnings, errors) = {
            let log = self.log.lock();
            (log.info_count(), log.warning_count(), log.error_count())
        };
        let toggles = [
            (
                "logShowInfo",
                LogSeverity::Info,
                infos,
                "main-window-information",
            ),
            (
                "logShowWarnings",
                LogSeverity::Warning,
                warnings,
                "main-window-warnings",
            ),
            (
                "logShowErrors",
                LogSeverity::Error,
                errors,
                "main-window-errors",
            ),
        ];
        let mut strip = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .m(panel_padding_px());
        for (id, severity, count, name) in toggles {
            let name = self.tr(name, cx);
            let checked = self.log.lock().shows_severity(severity);
            let (ink, accent) = severity_ink(severity, &roles);
            strip = strip.child(
                Button::new(id, SharedString::from(count.to_string()))
                    .aria_label(name.clone())
                    .tooltip(name)
                    .icon(severity_icon(severity))
                    .icon_colours(ink, accent)
                    .checked(checked)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.log.lock().set_show_severity(severity, !checked);
                        cx.notify();
                    })),
            );
        }
        strip = strip
            .child(
                div()
                    .mx(px(2.0))
                    .w(px(1.0))
                    .h(px(16.0))
                    .bg(colour_to_rgba(roles.line())),
            )
            .child(
                div().flex_1().min_w(px(120.0)).max_w(px(220.0)).child(
                    TextField::new("logFilter", &self.filter)
                        .aria_label(self.tr("main-window-filter-the-log", cx)),
                ),
            )
            .child(div().flex_1());
        self.sync_rows();
        self.reveal_marked_row();
        let can_copy = !self.shown_ids.is_empty();
        strip = strip.child(
            ToolButton::new("logCopy", "edit-copy", self.tr("main-window-copy", cx))
                .tip(self.tr("main-window-copy-the-entries-shown", cx))
                .disabled(!can_copy)
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(this.log.lock().shown_text()));
                })),
        );

        let list = if self.shown_ids.is_empty() {
            let empty = if infos + warnings + errors == 0 {
                self.empty_title.clone()
            } else {
                self.tr("main-window-no-entries-match", cx)
            };
            div()
                .id("logEntries")
                .size_full()
                .child(EmptyStateView::new(empty).with_icon("log"))
                .into_any_element()
        } else {
            LazyRows::new(
                &self.rows,
                px(ENTRY_HEIGHT),
                cx.processor(|this, row: usize, window, cx| this.render_entry(row, window, cx)),
            )
            .into_any_element()
        };

        div()
            .id("log-panel")
            .key_context("LogPanel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(strip)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .p(px(1.0))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .id("log-list")
                    .track_focus(&self.list_focus)
                    .role(accesskit::Role::List)
                    .aria_label(self.title.clone())
                    .aria_size_of_set(self.shown_ids.len())
                    .child(list)
                    .child(
                        ScrollBar::vertical("logScrollBar", &self.rows)
                            .always_on()
                            .at_edge(),
                    ),
            )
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
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let i18n = i18n.clone();
        let log = app_log(cx);
        let entity = cx.new(|cx| LogPanelView::new(Some(i18n), log, window, cx));
        DockPanelEntry::new(meta, entity)
    }
}
