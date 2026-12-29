use crate::backend::{
    LogicalRect, SnapshotDone, WebViewBackend, WebViewCreateConfig, WebViewHandle,
};
use crate::bridge::{
    ForwardedShortcut, InitPayload, IpcEnvelope, ThemeTokens, build_init_script,
    locale_push_script, open_page_script, panel_message_push_script, parse_ipc_envelope,
    reply_script, settings_push_script, theme_push_script,
};
use crate::ledger::LoadedPanelsLedger;
use crate::limits::{LIMITS_MISSING_ERROR, LimitsCheck, LimitsProof, LimitsToken};
use crate::platform::DisplaySupport;
use crate::protocol::{plugin_url, validate_panel_entry};
use crate::text_menu::PageTextCommand;
use crate::warnings::PanelWarningLimiter;
use hikari_plugin_protocol::{
    PluginApiBridge, PluginLifecycleEvent, PluginRpcError, RpcResponse, WebViewPanelSpec,
};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelLifecycleState {
    Idle,
    Ready,
    Held,
    Error(String),
    Stopped,
    Disabled,
    NeedsX11(String),
    DisabledAlmaLinux9,
}

/// A question of one page, which only that page hears the answer to.
#[derive(Debug, Clone, PartialEq)]
pub struct PageQuestion {
    view: Option<u64>,
    id: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    Shortcut(ForwardedShortcut),
    PanelMessage(Value),
    /// The page wants the plugin's API: `answer` the question.
    Call {
        question: PageQuestion,
        operation: String,
        params: Value,
    },
    /// The page wants to keep a setting of its plugin: `answer` the question.
    SetSetting {
        question: PageQuestion,
        setting: String,
        value: Value,
    },
    WarningLogged(String),
    WarningSuppressed,
    InvalidIpc(String),
    LimitsCheckStarted,
    /// Whether the panel may open: `open_checked_page`, or `refuse_without_limits`.
    LimitsChecked(bool),
    /// The plugin's page has loaded: `reveal` it.
    PageOpened,
    /// The web view has died: `close_failed_view`.
    ViewFailed,
}

/// A page that crashed or didn't load never answers.
const CHECK_PAGE_TIMEOUT: Duration = Duration::from_secs(30);
/// Longer than the check page's own waits.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

struct RunningCheck {
    view: Box<dyn WebViewHandle>,
    page: PageToOpen,
    https_scheme: bool,
    listeners: LimitsCheck,
    proof: LimitsProof,
    deadline: Instant,
}

#[derive(PartialEq)]
struct PageToOpen {
    spec: WebViewPanelSpec,
    url: String,
    init: InitPayload,
}

enum Purpose {
    Check(LimitsCheck, LimitsProof),
    Page(LimitsToken),
}

/// A web view to create while nothing borrows the app: WebView2 handles window messages meanwhile.
pub struct ViewRequest {
    pub config: WebViewCreateConfig,
    number: u64,
    page: PageToOpen,
    purpose: Purpose,
}

impl ViewRequest {
    pub fn number(&self) -> u64 {
        self.number
    }
}

/// Manages one full-trust plugin web view panel's lifecycle, trust/entry validation,
/// crash-hold state, warning rate limiting, and what passes between its page and the app.
pub struct WebViewPanelSession {
    spec: WebViewPanelSpec,
    support: DisplaySupport,
    state: PanelLifecycleState,
    handle: Option<Box<dyn WebViewHandle>>,
    last_request: u64,
    requested: Option<u64>,
    current_view: Option<u64>,
    check: Option<RunningCheck>,
    page_opened: bool,
    scripts_for_page: Vec<String>,
    limits: Option<LimitsToken>,
    last_bounds: Option<LogicalRect>,
    cut_out: Vec<LogicalRect>,
    scale: f32,
    parked: bool,
    warnings: PanelWarningLimiter,
    theme: ThemeTokens,
    locale: String,
    settings: Value,
    shown: bool,
}

impl WebViewPanelSession {
    pub fn new(
        spec: WebViewPanelSpec,
        support: DisplaySupport,
        ledger: Option<&LoadedPanelsLedger>,
        theme: ThemeTokens,
        locale: impl Into<String>,
    ) -> Self {
        let initial_state = match &support {
            DisplaySupport::DisabledAlmaLinux9 => PanelLifecycleState::DisabledAlmaLinux9,
            DisplaySupport::NeedsX11 { reason } => PanelLifecycleState::NeedsX11(reason.clone()),
            DisplaySupport::Unsupported(msg) => PanelLifecycleState::Error(msg.clone()),
            DisplaySupport::ReadyX11 | DisplaySupport::ReadyWindows => {
                if ledger.is_some_and(|l| l.is_held(&spec.plugin_id)) {
                    PanelLifecycleState::Held
                } else {
                    PanelLifecycleState::Idle
                }
            }
        };
        Self {
            spec,
            support,
            state: initial_state,
            handle: None,
            last_request: 0,
            requested: None,
            current_view: None,
            check: None,
            page_opened: false,
            scripts_for_page: Vec::new(),
            limits: None,
            last_bounds: None,
            cut_out: Vec::new(),
            scale: 1.0,
            parked: false,
            warnings: PanelWarningLimiter::new(),
            theme,
            locale: locale.into(),
            settings: Value::Object(Default::default()),
            shown: false,
        }
    }

    pub fn spec(&self) -> &WebViewPanelSpec {
        &self.spec
    }

    pub fn support(&self) -> &DisplaySupport {
        &self.support
    }

    pub fn state(&self) -> &PanelLifecycleState {
        &self.state
    }

    pub fn has_handle(&self) -> bool {
        self.handle.is_some()
    }

    /// Whether the plugin's page has loaded.
    pub fn is_open(&self) -> bool {
        self.handle.is_some() && self.page_opened
    }

    /// Whether the panel is on its way: its web view is created or checked, or its page loads.
    pub fn is_opening(&self) -> bool {
        self.requested.is_some()
            || self.check.is_some()
            || (self.handle.is_some() && !self.page_opened)
    }

    /// Whether the panel still waits for the web view of `request`.
    pub fn wants(&self, request: &ViewRequest) -> bool {
        self.requested == Some(request.number)
    }

    pub fn is_requesting(&self) -> bool {
        self.requested.is_some()
    }

    /// Whether the panel's web view is the one made for the request with this number.
    pub fn is_current_view(&self, number: u64) -> bool {
        self.current_view == Some(number)
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn is_parked(&self) -> bool {
        self.parked
    }

    pub fn load_error(&self) -> Option<&str> {
        match &self.state {
            PanelLifecycleState::Error(msg) => Some(msg.as_str()),
            _ => None,
        }
    }

    /// Asks for the web view on first show, unless the panel is held, disabled, or unsupported.
    pub fn request_view(
        &mut self,
        bounds: LogicalRect,
        backend: &dyn WebViewBackend,
        data_folder: &Path,
        bridge: &dyn PluginApiBridge,
    ) -> Option<ViewRequest> {
        self.shown = true;
        self.last_bounds = Some(bounds);
        let check_runs = self.check.is_some() && self.limits.is_none();
        if self.handle.is_some() || self.requested.is_some() || check_runs {
            return None;
        }
        match self.state {
            PanelLifecycleState::Held
            | PanelLifecycleState::Stopped
            | PanelLifecycleState::Disabled
            | PanelLifecycleState::NeedsX11(_)
            | PanelLifecycleState::DisabledAlmaLinux9 => return None,
            PanelLifecycleState::Idle
            | PanelLifecycleState::Error(_)
            | PanelLifecycleState::Ready => {}
        }
        match self.prepare_view(bounds, backend, data_folder) {
            Ok(request) => {
                self.requested = Some(request.number);
                self.state = PanelLifecycleState::Idle;
                Some(request)
            }
            Err(reason) => {
                self.fail_load(reason, bridge);
                None
            }
        }
    }

    fn prepare_view(
        &mut self,
        bounds: LogicalRect,
        backend: &dyn WebViewBackend,
        data_folder: &Path,
    ) -> Result<ViewRequest, String> {
        validate_panel_entry(&self.spec)?;
        let https_scheme = backend.uses_https_scheme();
        let page = self.page_to_open(https_scheme);
        let limits = self
            .limits
            .take()
            .or_else(|| backend.limits_proof().current());
        let (initial_url, purpose) = match limits {
            Some(limits) => (page.url.clone(), Purpose::Page(limits)),
            None => {
                let listeners = LimitsCheck::start().map_err(|e| e.to_string())?;
                let url = listeners.url(https_scheme).map_err(|e| e.to_string())?;
                let proof = backend.limits_proof().clone();
                (url, Purpose::Check(listeners, proof))
            }
        };
        self.last_request += 1;
        Ok(ViewRequest {
            config: WebViewCreateConfig {
                spec: page.spec.clone(),
                init_script: build_init_script(&page.init),
                initial_url,
                initial_bounds: bounds.parked_offscreen(),
                https_scheme,
                data_folder: data_folder.to_path_buf(),
            },
            number: self.last_request,
            page,
            purpose,
        })
    }

    /// Takes the web view made for `request`. A view that the panel no longer wants closes.
    pub fn take_view(
        &mut self,
        request: ViewRequest,
        created: Result<Box<dyn WebViewHandle>, String>,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        if !self.wants(&request) {
            return None;
        }
        self.requested = None;
        self.check = None;
        let view = match created {
            Ok(view) => view,
            Err(reason) => {
                self.fail_load(reason, bridge);
                return None;
            }
        };
        let https_scheme = request.config.https_scheme;
        match request.purpose {
            Purpose::Check(listeners, proof) => {
                self.current_view = Some(request.number);
                self.check = Some(RunningCheck {
                    view,
                    page: request.page,
                    https_scheme,
                    listeners,
                    proof,
                    deadline: Instant::now() + CHECK_PAGE_TIMEOUT,
                });
                None
            }
            Purpose::Page(limits) if request.page == self.page_to_open(https_scheme) => {
                self.current_view = Some(request.number);
                self.page_opens_in(view, limits, bridge, ledger)
            }
            Purpose::Page(limits) => {
                self.limits = Some(limits);
                None
            }
        }
    }

    /// Lets a held or failed panel load again with the next `request_view`.
    pub fn load_again(&mut self, bridge: &dyn PluginApiBridge) {
        if !self.support.is_ready() {
            return;
        }
        self.close_handle(bridge);
        self.warnings.reset();
        self.state = PanelLifecycleState::Idle;
    }

    fn page_to_open(&self, https_scheme: bool) -> PageToOpen {
        PageToOpen {
            url: plugin_url(&self.spec.plugin_id, &self.spec.entry, https_scheme),
            init: InitPayload {
                plugin_id: self.spec.plugin_id.clone(),
                panel_id: self.spec.panel_id.clone(),
                locale: self.locale.clone(),
                settings: self.settings.clone(),
                theme: self.theme.clone(),
            },
            spec: self.spec.clone(),
        }
    }

    fn page_opens_in(
        &mut self,
        mut handle: Box<dyn WebViewHandle>,
        limits: LimitsToken,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        let _ = handle.set_scale(self.scale);
        self.handle = Some(handle);
        self.limits = Some(limits);
        self.parked = false;
        self.state = PanelLifecycleState::Ready;
        bridge.notify_panel_ready(&self.spec.plugin_id, &self.spec.panel_id);
        let spec = &self.spec;
        ledger.and_then(|l| l.mark_loaded(&spec.plugin_id, &spec.panel_id).err())
    }

    fn note_unloaded(&self, ledger: Option<&mut LoadedPanelsLedger>) -> Option<String> {
        let spec = &self.spec;
        ledger.and_then(|l| l.mark_unloaded(&spec.plugin_id, &spec.panel_id).err())
    }

    /// Opens the plugin's page in the web view that just passed the limits check.
    /// Does nothing if the page changed since then: the next `request_view` opens it in its own web view.
    pub fn open_checked_page(
        &mut self,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        let https_scheme = self.check.as_ref()?.https_scheme;
        let page = self.page_to_open(https_scheme);
        let limits = self.limits.clone()?;
        let check = self.check.take_if(|check| check.page == page)?;
        if let Err(reason) = check.view.evaluate_script(&open_page_script(&page.url)) {
            self.limits = None;
            self.fail_load(reason, bridge);
            return None;
        }
        self.page_opens_in(check.view, limits, bridge, ledger)
    }

    /// Puts the loaded page in its place, or keeps it away while something covers the panel.
    pub fn reveal(&mut self, covered: bool) -> Result<(), String> {
        self.parked = covered;
        match (self.handle.as_mut(), self.last_bounds) {
            (Some(handle), Some(bounds)) if !covered => {
                handle.set_bounds(bounds)?;
                handle.cut_out(&self.cut_out)
            }
            _ => Ok(()),
        }
    }

    fn run_in_page(&mut self, script: String) {
        match self.handle.as_ref() {
            Some(handle) if self.page_opened => drop(handle.evaluate_script(&script)),
            Some(_) => self.scripts_for_page.push(script),
            None => {}
        }
    }

    fn page_has_opened(&mut self) -> Option<SessionEvent> {
        let handle = self.handle.as_ref()?;
        if self.page_opened {
            let current = [
                theme_push_script(&self.theme),
                locale_push_script(&self.locale),
                settings_push_script(&self.settings),
            ];
            for script in current {
                let _ = handle.evaluate_script(&script);
            }
            return None;
        }
        for script in self.scripts_for_page.drain(..) {
            let _ = handle.evaluate_script(&script);
        }
        self.page_opened = true;
        Some(SessionEvent::PageOpened)
    }

    fn start_check_clock(&mut self, now: Instant) -> SessionEvent {
        let Some(check) = self.check.as_mut().filter(|_| self.limits.is_none()) else {
            return SessionEvent::InvalidIpc("no limits check is running".to_owned());
        };
        check.deadline = now + CHECK_TIMEOUT;
        SessionEvent::LimitsCheckStarted
    }

    fn finish_check(&mut self, contained: bool) -> SessionEvent {
        let Some(check) = self.check.as_ref().filter(|_| self.limits.is_none()) else {
            return SessionEvent::InvalidIpc("no limits check is running".to_owned());
        };
        let passed = contained && check.listeners.nothing_arrived();
        self.limits = passed.then(|| check.proof.prove());
        SessionEvent::LimitsChecked(passed)
    }

    /// Whether the limits check should have answered by `now`: `refuse_without_limits` then.
    pub fn limits_check_overdue(&self, now: Instant) -> bool {
        let running = self.check.as_ref().filter(|_| self.limits.is_none());
        running.is_some_and(|check| now >= check.deadline)
    }

    /// Shows the error for a web view that can't apply its limits. The plugin's page never opened.
    pub fn refuse_without_limits(
        &mut self,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        self.close_with_error(LIMITS_MISSING_ERROR, bridge, ledger)
    }

    pub fn close_failed_view(
        &mut self,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        self.close_with_error("The web view stopped working.", bridge, ledger)
    }

    fn close_with_error(
        &mut self,
        reason: &str,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        self.close_handle(bridge);
        self.fail_load(reason.to_owned(), bridge);
        self.note_unloaded(ledger)
    }

    fn fail_load(&mut self, reason: String, bridge: &dyn PluginApiBridge) {
        bridge.log_panel_failure(&self.spec.plugin_id, &self.spec.title, &reason);
        self.state = PanelLifecycleState::Error(reason);
    }

    pub fn sync_bounds(&mut self, bounds: LogicalRect) -> Result<(), String> {
        if self.last_bounds == Some(bounds) {
            return Ok(());
        }
        self.last_bounds = Some(bounds);
        if !self.parked
            && self.page_opened
            && let Some(handle) = self.handle.as_mut()
        {
            handle.set_bounds(bounds)?;
        }
        Ok(())
    }

    pub fn park_for_overlay(&mut self) -> Result<(), String> {
        if self.parked {
            return Ok(());
        }
        self.parked = true;
        if let Some(handle) = self.handle.as_mut() {
            let _ = handle.focus_parent();
            let rect = self
                .last_bounds
                .unwrap_or(LogicalRect::new(0.0, 0.0, 320.0, 240.0));
            handle.park_offscreen(rect)?;
        }
        Ok(())
    }

    pub fn restore_from_overlay(&mut self) -> Result<(), String> {
        if !self.parked {
            return Ok(());
        }
        self.parked = false;
        if self.page_opened
            && let (Some(handle), Some(bounds)) = (self.handle.as_mut(), self.last_bounds)
        {
            handle.set_bounds(bounds)?;
            handle.cut_out(&self.cut_out)?;
        }
        Ok(())
    }

    pub fn set_scale(&mut self, scale: f32) -> Result<(), String> {
        if self.scale == scale {
            return Ok(());
        }
        self.scale = scale;
        let (Some(handle), Some(bounds)) = (self.handle.as_mut(), self.last_bounds) else {
            return Ok(());
        };
        handle.set_scale(scale)?;
        if self.page_opened && !self.parked {
            handle.set_bounds(bounds)?;
        }
        Ok(())
    }

    pub fn cut_out(&mut self, places: Vec<LogicalRect>) -> Result<(), String> {
        if self.cut_out == places {
            return Ok(());
        }
        self.cut_out = places;
        match self.handle.as_mut() {
            Some(handle) if self.page_opened => handle.cut_out(&self.cut_out),
            _ => Ok(()),
        }
    }

    pub fn capture_snapshot(&self, scale_factor: f32, done: SnapshotDone) -> bool {
        if let Some(handle) = self.handle.as_ref() {
            handle.capture_snapshot(scale_factor, done);
            true
        } else {
            false
        }
    }

    pub fn push_theme(&mut self, theme: ThemeTokens) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        self.run_in_page(theme_push_script(&self.theme));
    }

    pub fn push_locale(&mut self, locale: impl Into<String>) {
        let next = locale.into();
        if self.locale == next {
            return;
        }
        self.locale = next;
        self.run_in_page(locale_push_script(&self.locale));
    }

    pub fn push_panel_message(&mut self, payload: &Value) {
        self.run_in_page(panel_message_push_script(payload));
    }

    pub fn push_settings(&mut self, settings: Value) {
        if self.settings == settings {
            return;
        }
        self.settings = settings;
        self.run_in_page(settings_push_script(&self.settings));
    }

    fn question(&self, id: Option<Value>) -> PageQuestion {
        PageQuestion {
            view: self.current_view,
            id,
        }
    }

    pub fn answer(&mut self, question: PageQuestion, answer: Result<Value, PluginRpcError>) {
        if question.view.is_none() || question.view != self.current_view {
            return;
        }
        let reply = match answer {
            Ok(value) => RpcResponse::ok(question.id, value),
            Err(error) => RpcResponse::err(question.id, error),
        };
        self.run_in_page(reply_script(&reply));
    }

    pub fn focus_webview(&self) -> Result<(), String> {
        self.handle.as_ref().map_or(Ok(()), |h| h.focus())
    }

    pub fn focus_parent(&self) -> Result<(), String> {
        self.handle.as_ref().map_or(Ok(()), |h| h.focus_parent())
    }

    pub fn finish_text_menu(&self, chosen: Option<PageTextCommand>) -> Result<(), String> {
        self.handle
            .as_ref()
            .map_or(Ok(()), |h| h.finish_text_menu(chosen))
    }

    pub fn handle_ipc_raw(
        &mut self,
        raw: &str,
        now: Instant,
        bridge: &dyn PluginApiBridge,
    ) -> Option<SessionEvent> {
        let env = match parse_ipc_envelope(raw) {
            Ok(env) => env,
            Err(err) => return Some(SessionEvent::InvalidIpc(err.to_string())),
        };
        let from_check = matches!(
            env,
            IpcEnvelope::LimitsCheckStarted
                | IpcEnvelope::LimitsChecked { .. }
                | IpcEnvelope::ViewFailed
        );
        if self.check.is_some() && !from_check {
            return None;
        }
        match env {
            IpcEnvelope::Rpc { id, method, params } => Some(SessionEvent::Call {
                question: self.question(id),
                operation: method,
                params,
            }),
            IpcEnvelope::SetSetting { id, setting, value } => Some(SessionEvent::SetSetting {
                question: self.question(id),
                setting,
                value,
            }),
            IpcEnvelope::Shortcut {
                key,
                ctrl,
                shift,
                alt,
            } => Some(SessionEvent::Shortcut(ForwardedShortcut {
                key,
                ctrl,
                shift,
                alt,
            })),
            IpcEnvelope::PanelWarning {
                source,
                line,
                message,
            } => {
                if !self.warnings.allow(now) {
                    return Some(SessionEvent::WarningSuppressed);
                }
                let formatted = if source.is_empty() {
                    message
                } else if line > 0 {
                    format!("{source}:{line}: {message}")
                } else {
                    format!("{source}: {message}")
                };
                bridge.log_panel_warning(&self.spec.plugin_id, &self.spec.title, &formatted);
                Some(SessionEvent::WarningLogged(formatted))
            }
            IpcEnvelope::PanelMessage { payload } => Some(SessionEvent::PanelMessage(payload)),
            IpcEnvelope::ViewFailed => Some(SessionEvent::ViewFailed),
            IpcEnvelope::PageOpened => self.page_has_opened(),
            IpcEnvelope::LimitsCheckStarted => Some(self.start_check_clock(now)),
            IpcEnvelope::LimitsChecked { contained } => Some(self.finish_check(contained)),
        }
    }

    /// Applies a plugin lifecycle transition (`Stopped`, `Disabled`, `Ready`, `Reloaded`).
    pub fn on_plugin_event(
        &mut self,
        event: &PluginLifecycleEvent,
        updated_spec: Option<WebViewPanelSpec>,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        if let Some(spec) = updated_spec {
            self.spec = spec;
        }
        match event {
            PluginLifecycleEvent::Stopped => {
                self.close_handle(bridge);
                self.state = PanelLifecycleState::Stopped;
                self.note_unloaded(ledger)
            }
            PluginLifecycleEvent::Disabled => {
                self.close_handle(bridge);
                self.state = PanelLifecycleState::Disabled;
                self.note_unloaded(ledger)
            }
            PluginLifecycleEvent::Ready => {
                if matches!(
                    self.state,
                    PanelLifecycleState::Stopped | PanelLifecycleState::Disabled
                ) && self.support.is_ready()
                {
                    self.state = PanelLifecycleState::Idle;
                }
                None
            }
            PluginLifecycleEvent::Reloaded { version } => {
                self.spec.version = version.clone();
                self.warnings.reset();
                if self.handle.is_some() || self.is_opening() {
                    self.close_handle(bridge);
                    if self.support.is_ready() {
                        self.state = PanelLifecycleState::Idle;
                    }
                }
                None
            }
        }
    }

    /// Explicitly closes the OS child web view before parent HWND destruction.
    pub fn close(
        &mut self,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        self.close_handle(bridge);
        self.note_unloaded(ledger)
    }

    fn close_handle(&mut self, bridge: &dyn PluginApiBridge) {
        self.requested = None;
        self.current_view = None;
        self.check = None;
        self.page_opened = false;
        self.scripts_for_page.clear();
        self.limits = None;
        if let Some(mut handle) = self.handle.take() {
            handle.close();
            bridge.notify_panel_closed(&self.spec.plugin_id, &self.spec.panel_id);
        }
        self.parked = false;
    }
}

pub type SharedApiBridge = Arc<dyn PluginApiBridge>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{FakeWebViewBackend, WebViewCallbacks};

    use hikari_plugin_protocol::{PanelArea, TrustTier};
    use raw_window_handle::{RawWindowHandle, XcbWindowHandle};
    use serde_json::json;
    use std::num::NonZeroU32;
    use std::path::PathBuf;
    use std::sync::Mutex;

    const DATA_FOLDER: &str = "web-view";

    #[derive(Default)]
    struct TestBridge {
        warnings: Mutex<Vec<(String, String, String)>>,
        ready_count: Mutex<u32>,
        closed_count: Mutex<u32>,
    }

    impl PluginApiBridge for TestBridge {
        fn notify_panel_ready(&self, _plugin_id: &str, _panel_id: &str) {
            *self.ready_count.lock().unwrap() += 1;
        }

        fn notify_panel_closed(&self, _plugin_id: &str, _panel_id: &str) {
            *self.closed_count.lock().unwrap() += 1;
        }

        fn log_panel_warning(&self, plugin_id: &str, panel_title: &str, message: &str) {
            self.warnings.lock().unwrap().push((
                plugin_id.to_string(),
                panel_title.to_string(),
                message.to_string(),
            ));
        }
    }

    fn fake_parent() -> RawWindowHandle {
        RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(7).unwrap()))
    }

    fn make_spec(root: PathBuf, trust: TrustTier, entry: &str) -> WebViewPanelSpec {
        WebViewPanelSpec {
            plugin_id: "com.example.board".into(),
            panel_id: "board".into(),
            dock_id: "plugin:com.example.board/board".into(),
            title: "Board".into(),
            icon: Some("plugins".into()),
            area: PanelArea::Right,
            minimum_size: (220, 100),
            entry: entry.into(),
            plugin_root: root,
            version: "1.0.0".into(),
            trust,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hikari-webview-ctrl-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn checked_session(root: &std::path::Path) -> WebViewPanelSession {
        WebViewPanelSession::new(
            make_spec(root.to_path_buf(), TrustTier::Unrestricted, "board.html"),
            DisplaySupport::ReadyX11,
            None,
            ThemeTokens::dark_default(),
            "en-US",
        )
    }

    fn create(
        backend: &FakeWebViewBackend,
        request: &ViewRequest,
    ) -> Result<Box<dyn WebViewHandle>, String> {
        backend.create_child(
            fake_parent(),
            request.config.clone(),
            WebViewCallbacks::default(),
        )
    }

    fn show_checked(session: &mut WebViewPanelSession, backend: &FakeWebViewBackend) {
        let bridge = TestBridge::default();
        let bounds = LogicalRect::new(0.0, 0.0, 400.0, 300.0);
        if let Some(request) =
            session.request_view(bounds, backend, Path::new(DATA_FOLDER), &bridge)
        {
            let created = create(backend, &request);
            session.take_view(request, created, &bridge, None);
        }
    }

    #[test]
    fn a_plugin_page_opens_only_after_the_limits_check() {
        let base = temp_dir("limits");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let backend = FakeWebViewBackend::with_unchecked_limits(false);
        let bridge = TestBridge::default();
        let page = "hikari-plugin://com.example.board/board.html";
        let opened = |index: usize| backend.records()[index].lock().unwrap().initial_url.clone();
        let contained = r#"{"kind":"limits_checked","contained":true}"#;

        let mut refused = checked_session(&base);
        show_checked(&mut refused, &backend);
        show_checked(&mut refused, &backend);
        assert_eq!(backend.records().len(), 1);
        let ports = opened(0).split_once('#').unwrap().1.to_owned();
        let port: u16 = ports.split_once('-').unwrap().0.parse().unwrap();
        let _arrived = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let event = refused.handle_ipc_raw(contained, Instant::now(), &bridge);
        assert_eq!(event, Some(SessionEvent::LimitsChecked(false)));
        refused.refuse_without_limits(&bridge, None);
        assert_eq!(refused.load_error(), Some(LIMITS_MISSING_ERROR));

        let mut silent = checked_session(&base);
        show_checked(&mut silent, &backend);
        let shown = Instant::now();
        assert!(!silent.limits_check_overdue(shown + CHECK_TIMEOUT));
        assert!(silent.limits_check_overdue(shown + CHECK_PAGE_TIMEOUT));
        let loaded = shown + CHECK_PAGE_TIMEOUT / 2;
        silent.handle_ipc_raw(r#"{"kind":"limits_check_started"}"#, loaded, &bridge);
        assert!(!silent.limits_check_overdue(loaded));
        assert!(silent.limits_check_overdue(loaded + CHECK_TIMEOUT));
        silent.refuse_without_limits(&bridge, None);
        assert_eq!(silent.load_error(), Some(LIMITS_MISSING_ERROR));
        assert!(!silent.limits_check_overdue(shown + CHECK_PAGE_TIMEOUT));

        let mut first = checked_session(&base);
        show_checked(&mut first, &backend);
        assert_ne!(opened(2), page);
        let event = first.handle_ipc_raw(contained, Instant::now(), &bridge);
        assert_eq!(event, Some(SessionEvent::LimitsChecked(true)));
        let scripts = |index: usize| backend.records()[index].lock().unwrap().scripts.clone();
        assert!(scripts(2).is_empty());
        first.open_checked_page(&bridge, None);
        assert_eq!(scripts(2), [format!("location.replace(\"{page}\");")]);

        let mut second = checked_session(&base);
        show_checked(&mut second, &backend);
        assert_eq!(opened(3), page);

        first.close(&bridge, None);
        second.close(&bridge, None);
        show_checked(&mut second, &backend);
        assert_ne!(opened(4), page);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_web_view_that_comes_too_late_never_opens() {
        let base = temp_dir("late");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let backend = FakeWebViewBackend::new(false);
        let bridge = TestBridge::default();
        let bounds = LogicalRect::new(0.0, 0.0, 400.0, 300.0);
        let mut session = checked_session(&base);

        let closed = session
            .request_view(bounds, &backend, Path::new(DATA_FOLDER), &bridge)
            .unwrap();
        assert!(
            session
                .request_view(bounds, &backend, Path::new(DATA_FOLDER), &bridge)
                .is_none()
        );
        session.close(&bridge, None);
        let created = create(&backend, &closed);
        let late_view = closed.number();
        session.take_view(closed, created, &bridge, None);
        assert!(!session.has_handle());

        show_checked(&mut session, &backend);
        assert!(session.has_handle());
        assert!(!session.is_current_view(late_view));
        assert_eq!(*bridge.ready_count.lock().unwrap(), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_page_that_changed_during_the_check_gets_its_own_web_view() {
        let base = temp_dir("changed");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let backend = FakeWebViewBackend::with_unchecked_limits(false);
        let bridge = TestBridge::default();
        let mut session = checked_session(&base);
        show_checked(&mut session, &backend);
        session.push_theme(ThemeTokens::light_default());
        let contained = r#"{"kind":"limits_checked","contained":true}"#;
        session.handle_ipc_raw(contained, Instant::now(), &bridge);
        session.open_checked_page(&bridge, None);
        assert!(!session.has_handle());
        show_checked(&mut session, &backend);

        let records = backend.records();
        assert!(records[0].lock().unwrap().scripts.is_empty());
        assert!(records[1].lock().unwrap().init_script.contains("#2563eb"));
        assert!(session.has_handle());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_page_gets_messages_and_its_place_once_it_has_loaded() {
        let base = temp_dir("opened");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let backend = FakeWebViewBackend::with_unchecked_limits(false);
        let bridge = TestBridge::default();
        let page_opened = r#"{"kind":"page_opened"}"#;
        let mut session = checked_session(&base);
        show_checked(&mut session, &backend);
        let from_check_page = session.handle_ipc_raw(page_opened, Instant::now(), &bridge);
        assert_eq!(from_check_page, None);
        let contained = r#"{"kind":"limits_checked","contained":true}"#;
        session.handle_ipc_raw(contained, Instant::now(), &bridge);
        session.open_checked_page(&bridge, None);
        session.push_panel_message(&json!("early"));
        let record = Arc::clone(&backend.records()[0]);
        assert_eq!(record.lock().unwrap().scripts.len(), 1);
        let place = LogicalRect::new(0.0, 0.0, 400.0, 300.0);
        let places = || record.lock().unwrap().bounds_history.clone();
        assert_eq!(places(), [place.parked_offscreen()]);
        session.park_for_overlay().unwrap();
        session.restore_from_overlay().unwrap();
        assert!(!places().contains(&place));

        let event = session.handle_ipc_raw(page_opened, Instant::now(), &bridge);
        assert_eq!(event, Some(SessionEvent::PageOpened));
        assert_eq!(
            record.lock().unwrap().scripts[1],
            panel_message_push_script(&json!("early"))
        );
        session.reveal(true).unwrap();
        assert!(!places().contains(&place));
        session.restore_from_overlay().unwrap();
        assert_eq!(places().last(), Some(&place));

        session.push_theme(ThemeTokens::light_default());
        session.push_locale("ja-JP");
        session.push_settings(json!({ "size": 3 }));
        let told = record.lock().unwrap().scripts.split_off(2);
        assert_eq!(told.len(), 3);
        let reloaded = session.handle_ipc_raw(page_opened, Instant::now(), &bridge);
        assert_eq!(reloaded, None);
        assert_eq!(record.lock().unwrap().scripts[2..], told);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_the_page_that_asked_hears_the_answer() {
        let base = temp_dir("answers");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let backend = FakeWebViewBackend::new(false);
        let bridge = TestBridge::default();
        let mut session = checked_session(&base);
        let open = |session: &mut WebViewPanelSession| {
            show_checked(session, &backend);
            session.handle_ipc_raw(r#"{"kind":"page_opened"}"#, Instant::now(), &bridge);
        };
        open(&mut session);
        let call = r#"{"kind":"rpc","id":7,"method":"lines.count","params":{}}"#;
        let event = session.handle_ipc_raw(call, Instant::now(), &bridge);
        let Some(SessionEvent::Call { question, .. }) = event else {
            panic!("{event:?}");
        };
        let scripts = |view: usize| backend.records()[view].lock().unwrap().scripts.clone();
        assert!(scripts(0).is_empty());
        session.answer(question.clone(), Ok(json!(2)));
        let told = reply_script(&RpcResponse::ok(Some(json!(7)), json!(2)));
        assert_eq!(scripts(0), [told]);

        session.close(&bridge, None);
        open(&mut session);
        session.answer(question, Ok(json!(3)));
        assert!(scripts(1).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn non_full_trust_plugin_is_refused_without_creating_handle() {
        let base = temp_dir("restricted");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let backend = FakeWebViewBackend::new(false);
        let bridge = TestBridge::default();
        let spec = make_spec(base.clone(), TrustTier::Restricted, "board.html");
        let mut session = WebViewPanelSession::new(
            spec,
            DisplaySupport::ReadyX11,
            None,
            ThemeTokens::dark_default(),
            "en-US",
        );
        let bounds = LogicalRect::new(0.0, 0.0, 400.0, 300.0);
        assert!(
            session
                .request_view(bounds, &backend, Path::new(DATA_FOLDER), &bridge)
                .is_none()
        );
        assert!(!session.has_handle());
        assert!(backend.records().is_empty());
        assert_eq!(
            session.load_error(),
            Some("Only Full trust plugins can ship web view panels.")
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
