use std::rc::Rc;

use gpui::{App, Global};
use hikari_settings::WindowId as SettingsWindowId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum LogSeverity {
    Info = 0,
    Warning = 1,
    Error = 2,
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
}

impl LogNoticeRequest {
    pub fn new(severity: LogSeverity, title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            severity,
            title: title.into(),
            text: text.into(),
            details: String::new(),
            window: None,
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
}

type LogSink = Rc<dyn Fn(LogNoticeRequest, &mut App)>;

#[derive(Default)]
struct AppLogSink {
    sink: Option<LogSink>,
    pending: Vec<LogNoticeRequest>,
}

impl Global for AppLogSink {}

/// Makes `sink` the application Log that [`notice`] posts to, handing it what was posted before.
pub fn set_app_log_sink(cx: &mut App, sink: impl Fn(LogNoticeRequest, &mut App) + 'static) {
    let sink: LogSink = Rc::new(sink);
    let pending = {
        let state = cx.default_global::<AppLogSink>();
        state.sink = Some(sink.clone());
        std::mem::take(&mut state.pending)
    };
    for request in pending {
        sink(request, cx);
    }
}

/// Posts `request` to the application Log, or holds it until a Log is installed.
pub fn post_notice(cx: &mut App, request: LogNoticeRequest) {
    let sink = cx.default_global::<AppLogSink>().sink.clone();
    match sink {
        Some(sink) => sink(request, cx),
        None => cx.default_global::<AppLogSink>().pending.push(request),
    }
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
