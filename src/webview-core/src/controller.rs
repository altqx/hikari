use crate::backend::{
    LogicalRect, SnapshotDone, WebViewBackend, WebViewCallbacks, WebViewCreateConfig, WebViewHandle,
};
use crate::bridge::{
    ForwardedShortcut, InitPayload, IpcEnvelope, ThemeTokens, build_init_script,
    locale_push_script, panel_message_push_script, parse_ipc_envelope, reply_script,
    theme_push_script,
};
use crate::ledger::LoadedPanelsLedger;
use crate::limits::{LIMITS_MISSING_ERROR, LimitsCheck, LimitsProof, LimitsToken};
use crate::platform::DisplaySupport;
use crate::protocol::{plugin_url, validate_panel_entry};
use crate::warnings::PanelWarningLimiter;
use hikari_plugin_protocol::{
    PluginApiBridge, PluginLifecycleEvent, RpcResponse, WebViewPanelSpec,
};
use raw_window_handle::RawWindowHandle;
use serde_json::Value;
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

#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    Shortcut(ForwardedShortcut),
    PanelMessage(Value),
    WarningLogged(String),
    WarningSuppressed,
    InvalidIpc(String),
    LimitsCheckStarted,
    /// Whether the panel may open: `show` it again, or `refuse_without_limits`.
    LimitsChecked(bool),
}

/// A page that crashed or didn't load never answers.
const CHECK_PAGE_TIMEOUT: Duration = Duration::from_secs(30);
/// Longer than the check page's own waits.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

struct RunningCheck {
    _view: Box<dyn WebViewHandle>,
    listeners: LimitsCheck,
    proof: LimitsProof,
    deadline: Instant,
}

/// Manages one full-trust plugin web view panel's lifecycle, trust/entry validation,
/// crash-hold state, warning rate limiting, and RPC/theme/locale dispatch.
pub struct WebViewPanelSession {
    spec: WebViewPanelSpec,
    support: DisplaySupport,
    state: PanelLifecycleState,
    handle: Option<Box<dyn WebViewHandle>>,
    check: Option<RunningCheck>,
    limits: Option<LimitsToken>,
    last_bounds: Option<LogicalRect>,
    parked: bool,
    warnings: PanelWarningLimiter,
    theme: ThemeTokens,
    locale: String,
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
            check: None,
            limits: None,
            last_bounds: None,
            parked: false,
            warnings: PanelWarningLimiter::new(),
            theme,
            locale: locale.into(),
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

    /// Ensures the web view is built lazily on first show unless held, disabled, or unsupported.
    pub fn show(
        &mut self,
        parent: RawWindowHandle,
        bounds: LogicalRect,
        backend: &dyn WebViewBackend,
        callbacks: WebViewCallbacks,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        self.shown = true;
        self.last_bounds = Some(bounds);
        if self.handle.is_some() {
            let _ = self.sync_bounds(bounds);
            return None;
        }
        if self.check.is_some() && self.limits.is_none() {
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
        self.create_now(parent, bounds, backend, callbacks, bridge, ledger)
    }

    /// Explicitly retries loading a held or failed panel.
    pub fn load_again(
        &mut self,
        parent: RawWindowHandle,
        bounds: LogicalRect,
        backend: &dyn WebViewBackend,
        callbacks: WebViewCallbacks,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        self.shown = true;
        self.last_bounds = Some(bounds);
        if !self.support.is_ready() {
            return None;
        }
        self.close_handle(bridge);
        self.warnings.reset();
        self.create_now(parent, bounds, backend, callbacks, bridge, ledger)
    }

    fn create_now(
        &mut self,
        parent: RawWindowHandle,
        bounds: LogicalRect,
        backend: &dyn WebViewBackend,
        callbacks: WebViewCallbacks,
        bridge: &dyn PluginApiBridge,
        ledger: Option<&mut LoadedPanelsLedger>,
    ) -> Option<String> {
        if let Err(reason) = validate_panel_entry(&self.spec) {
            self.fail_load(reason, bridge);
            return None;
        }
        let https_scheme = backend.uses_https_scheme();
        let limits = self
            .limits
            .take()
            .or_else(|| backend.limits_proof().current());
        let Some(limits) = limits else {
            if let Err(reason) = self.start_check(parent, bounds, backend, callbacks) {
                self.fail_load(reason, bridge);
            }
            return None;
        };
        let initial_url = plugin_url(&self.spec.plugin_id, &self.spec.entry, https_scheme);
        let init_script = build_init_script(&InitPayload {
            plugin_id: self.spec.plugin_id.clone(),
            panel_id: self.spec.panel_id.clone(),
            locale: self.locale.clone(),
            theme: self.theme.clone(),
        });
        let config = WebViewCreateConfig {
            spec: self.spec.clone(),
            init_script,
            initial_url,
            initial_bounds: bounds,
            https_scheme,
        };
        match backend.create_child(parent, config, callbacks) {
            Ok(handle) => {
                self.handle = Some(handle);
                self.limits = Some(limits);
                self.check = None;
                self.parked = false;
                self.state = PanelLifecycleState::Ready;
                bridge.notify_panel_ready(&self.spec.plugin_id, &self.spec.panel_id);
                ledger.and_then(|l| l.mark_loaded(&self.spec.plugin_id).err())
            }
            Err(err) => {
                self.check = None;
                self.fail_load(err, bridge);
                None
            }
        }
    }

    fn start_check(
        &mut self,
        parent: RawWindowHandle,
        bounds: LogicalRect,
        backend: &dyn WebViewBackend,
        callbacks: WebViewCallbacks,
    ) -> Result<(), String> {
        let https_scheme = backend.uses_https_scheme();
        let listeners = LimitsCheck::start().map_err(|e| e.to_string())?;
        let initial_url = listeners
            .url(&self.spec.plugin_id, https_scheme)
            .map_err(|e| e.to_string())?;
        let config = WebViewCreateConfig {
            spec: self.spec.clone(),
            init_script: String::new(),
            initial_url,
            initial_bounds: bounds.parked_offscreen(),
            https_scheme,
        };
        self.check = Some(RunningCheck {
            _view: backend.create_child(parent, config, callbacks)?,
            listeners,
            proof: backend.limits_proof().clone(),
            deadline: Instant::now() + CHECK_PAGE_TIMEOUT,
        });
        self.state = PanelLifecycleState::Idle;
        Ok(())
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
        self.close_handle(bridge);
        self.fail_load(LIMITS_MISSING_ERROR.to_owned(), bridge);
        ledger.and_then(|l| l.mark_unloaded(&self.spec.plugin_id).err())
    }

    fn fail_load(&mut self, reason: String, bridge: &dyn PluginApiBridge) {
        let logged = format!("Its panel “{}” couldn't load: {reason}", self.spec.title);
        bridge.log_panel_warning(&self.spec.plugin_id, &self.spec.title, &logged);
        self.state = PanelLifecycleState::Error(reason);
    }

    pub fn sync_bounds(&mut self, bounds: LogicalRect) -> Result<(), String> {
        if self.last_bounds == Some(bounds) {
            return Ok(());
        }
        self.last_bounds = Some(bounds);
        if !self.parked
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
        if let (Some(handle), Some(bounds)) = (self.handle.as_mut(), self.last_bounds) {
            handle.set_bounds(bounds)?;
        }
        Ok(())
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
        if let Some(handle) = self.handle.as_ref() {
            let _ = handle.evaluate_script(&theme_push_script(&self.theme));
        }
    }

    pub fn push_locale(&mut self, locale: impl Into<String>) {
        let next = locale.into();
        if self.locale == next {
            return;
        }
        self.locale = next;
        if let Some(handle) = self.handle.as_ref() {
            let _ = handle.evaluate_script(&locale_push_script(&self.locale));
        }
    }

    pub fn push_panel_message(&self, payload: &Value) {
        if let Some(handle) = self.handle.as_ref() {
            let _ = handle.evaluate_script(&panel_message_push_script(payload));
        }
    }

    pub fn focus_webview(&self) -> Result<(), String> {
        self.handle.as_ref().map_or(Ok(()), |h| h.focus())
    }

    pub fn focus_parent(&self) -> Result<(), String> {
        self.handle.as_ref().map_or(Ok(()), |h| h.focus_parent())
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
        match env {
            IpcEnvelope::Rpc { id, method, params } => {
                let response = match bridge.dispatch_rpc(&self.spec.plugin_id, &method, params) {
                    Ok(value) => RpcResponse::ok(id, value),
                    Err(err) => RpcResponse::err(id, err),
                };
                if let Some(handle) = self.handle.as_ref() {
                    let _ = handle.evaluate_script(&reply_script(&response));
                }
                None
            }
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
                ledger.and_then(|l| l.mark_unloaded(&self.spec.plugin_id).err())
            }
            PluginLifecycleEvent::Disabled => {
                self.close_handle(bridge);
                self.state = PanelLifecycleState::Disabled;
                ledger.and_then(|l| l.mark_unloaded(&self.spec.plugin_id).err())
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
                if self.handle.is_some() {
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
        ledger.and_then(|l| l.mark_unloaded(&self.spec.plugin_id).err())
    }

    fn close_handle(&mut self, bridge: &dyn PluginApiBridge) {
        self.check = None;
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
    use crate::backend::FakeWebViewBackend;

    use hikari_plugin_protocol::{PanelArea, PluginRpcError, TrustTier};
    use raw_window_handle::XcbWindowHandle;
    use serde_json::json;
    use std::num::NonZeroU32;
    use std::path::PathBuf;
    use std::sync::Mutex;

    #[derive(Default)]
    struct TestBridge {
        warnings: Mutex<Vec<(String, String, String)>>,
        ready_count: Mutex<u32>,
        closed_count: Mutex<u32>,
    }

    impl PluginApiBridge for TestBridge {
        fn dispatch_rpc(
            &self,
            _plugin_id: &str,
            method: &str,
            _params: Value,
        ) -> Result<Value, PluginRpcError> {
            match method {
                "lines.count" => Ok(json!({ "count": 2 })),
                "files.read_secret" => Err(PluginRpcError::permission_denied("denied")),
                other => Err(PluginRpcError::unknown_operation(other)),
            }
        }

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

    fn show_checked(session: &mut WebViewPanelSession, backend: &FakeWebViewBackend) {
        session.show(
            fake_parent(),
            LogicalRect::new(0.0, 0.0, 400.0, 300.0),
            backend,
            WebViewCallbacks::default(),
            &TestBridge::default(),
            None,
        );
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
        show_checked(&mut first, &backend);
        assert_eq!(opened(3), page);

        let mut second = checked_session(&base);
        show_checked(&mut second, &backend);
        assert_eq!(opened(4), page);

        first.close(&bridge, None);
        second.close(&bridge, None);
        show_checked(&mut second, &backend);
        assert_ne!(opened(5), page);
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
        session.show(
            fake_parent(),
            LogicalRect::new(0.0, 0.0, 400.0, 300.0),
            &backend,
            WebViewCallbacks::default(),
            &bridge,
            None,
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
