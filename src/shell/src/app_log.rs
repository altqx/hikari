use std::rc::Rc;

use gpui::{App, Global};
use hikari_settings::WindowId as SettingsWindowId;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum LogSeverity {
    Info = 0,
    Warning = 1,
    Error = 2,
}

/// One button on a notice's toast that runs a global command when pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogNoticeAction {
    pub label_ftl: &'static str,
    pub command: &'static str,
    pub args: Value,
}

impl LogNoticeAction {
    pub fn new(label_ftl: &'static str, command: &'static str, args: Value) -> Self {
        Self {
            label_ftl,
            command,
            args,
        }
    }
}

/// One message for the application Log, as qt-final's `LogController::notice` takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogNoticeRequest {
    pub severity: LogSeverity,
    pub title: String,
    pub text: String,
    pub details: String,
    /// The shell window whose tab the notice is about; `None` for the active window.
    pub window: Option<SettingsWindowId>,
    pub action: Option<Box<LogNoticeAction>>,
}

impl LogNoticeRequest {
    pub fn new(severity: LogSeverity, title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            severity,
            title: title.into(),
            text: text.into(),
            details: String::new(),
            window: None,
            action: None,
        }
    }

    pub fn details(mut self, details: impl Into<String>) -> Self {
        self.details = details.into();
        self
    }

    pub fn window(mut self, window: SettingsWindowId) -> Self {
        self.window = Some(window);
        self
    }

    pub fn action(mut self, label_ftl: &'static str, command: &'static str, args: Value) -> Self {
        self.action = Some(Box::new(LogNoticeAction::new(label_ftl, command, args)));
        self
    }
}

/// What crates send to the application Log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogPost {
    /// An entry in the Log only, as qt-final's `LogController::log` adds it.
    Line {
        severity: LogSeverity,
        title: String,
        text: String,
    },
    /// An entry that also pops a toast, as qt-final's `LogController::notice` does.
    Notice(LogNoticeRequest),
}

type LogSink = Rc<dyn Fn(LogPost, &mut App)>;

#[derive(Default)]
struct AppLogSink {
    sink: Option<LogSink>,
    pending: Vec<LogPost>,
}

impl Global for AppLogSink {}

/// Makes `sink` the application Log that every post goes to, handing it what was posted before.
pub fn set_app_log_sink(cx: &mut App, sink: impl Fn(LogPost, &mut App) + 'static) {
    let sink: LogSink = Rc::new(sink);
    let pending = {
        let state = cx.default_global::<AppLogSink>();
        state.sink = Some(sink.clone());
        std::mem::take(&mut state.pending)
    };
    for post in pending {
        sink(post, cx);
    }
}

fn send(cx: &mut App, post: LogPost) {
    let sink = cx.default_global::<AppLogSink>().sink.clone();
    match sink {
        Some(sink) => sink(post, cx),
        None => cx.default_global::<AppLogSink>().pending.push(post),
    }
}

/// Posts `request` to the application Log, or holds it until a Log is installed.
pub fn post_notice(cx: &mut App, request: LogNoticeRequest) {
    send(cx, LogPost::Notice(request));
}

/// Adds an entry to the application Log without a toast, or holds it until a Log is installed.
pub fn log_line(
    cx: &mut App,
    severity: LogSeverity,
    title: impl Into<String>,
    text: impl Into<String>,
) {
    send(
        cx,
        LogPost::Line {
            severity,
            title: title.into(),
            text: text.into(),
        },
    );
}

/// Posts a notice about the active window to the application Log.
pub fn notice(
    cx: &mut App,
    severity: LogSeverity,
    title: impl Into<String>,
    text: impl Into<String>,
) {
    post_notice(cx, LogNoticeRequest::new(severity, title, text));
}
