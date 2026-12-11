use crate::backend::{
    LogicalRect, SnapshotDone, WebViewBackend, WebViewCallbacks, WebViewCreateConfig, WebViewHandle,
};
use crate::bridge::{
    ForwardedShortcut, InitPayload, IpcEnvelope, ThemeTokens, build_init_script,
    locale_push_script, panel_message_push_script, parse_ipc_envelope, reply_script,
    theme_push_script,
};
use crate::ledger::LoadedPanelsLedger;
use crate::platform::DisplaySupport;
use crate::protocol::{plugin_url, validate_panel_entry};
use crate::warnings::PanelWarningLimiter;
use hikari_plugin_protocol::{
    PluginApiBridge, PluginLifecycleEvent, RpcResponse, WebViewPanelSpec,
};
use raw_window_handle::RawWindowHandle;
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;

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
}

/// Manages one full-trust plugin web view panel's lifecycle, trust/entry validation,
/// crash-hold state, warning rate limiting, and RPC/theme/locale dispatch.
pub struct WebViewPanelSession {
    spec: WebViewPanelSpec,
    support: DisplaySupport,
    state: PanelLifecycleState,
    handle: Option<Box<dyn WebViewHandle>>,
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
                self.parked = false;
                self.state = PanelLifecycleState::Ready;
                bridge.notify_panel_ready(&self.spec.plugin_id, &self.spec.panel_id);
                ledger.and_then(|l| l.mark_loaded(&self.spec.plugin_id).err())
            }
            Err(err) => {
                self.fail_load(err, bridge);
                None
            }
        }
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
    use crate::warnings::MAX_WARNINGS_PER_MINUTE;
    use hikari_plugin_protocol::{PanelArea, PluginRpcError, TrustTier};
    use raw_window_handle::XcbWindowHandle;
    use serde_json::json;
    use std::num::NonZeroU32;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;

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

    // parity: PluginQmlPanelTests::aPanelsWarningsReachTheLogAtMostTwentyAMinute
    #[test]
    fn panel_warnings_reach_log_at_most_twenty_per_minute() {
        let base = temp_dir("warnings");
        std::fs::write(base.join("noisy.html"), b"<p>noisy</p>").unwrap();

        let backend = FakeWebViewBackend::new(false);
        let bridge = TestBridge::default();
        let spec = make_spec(base.clone(), TrustTier::Unrestricted, "noisy.html");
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
        assert_eq!(session.state(), &PanelLifecycleState::Ready);

        let t0 = Instant::now();
        let payload = r#"{"kind":"panel_warning","source":"ui/noisy.js","line":9,"message":"ReferenceError: missingName"}"#;
        for i in 0..35 {
            let ev = session.handle_ipc_raw(payload, t0 + Duration::from_millis(i), &bridge);
            if (i as usize) < MAX_WARNINGS_PER_MINUTE {
                assert!(matches!(ev, Some(SessionEvent::WarningLogged(_))));
            } else {
                assert_eq!(ev, Some(SessionEvent::WarningSuppressed));
            }
        }

        let logged = bridge.warnings.lock().unwrap();
        assert_eq!(logged.len(), MAX_WARNINGS_PER_MINUTE);
        for (plugin, title, line) in logged.iter() {
            assert_eq!(plugin, "com.example.board");
            assert_eq!(title, "Board");
            assert!(line.starts_with("ui/noisy.js:9: ReferenceError: missingName"));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn full_lifecycle_rpc_theme_overlay_park_hold_and_reload() {
        let base = temp_dir("lifecycle");
        std::fs::write(base.join("board.html"), b"<p>board</p>").unwrap();
        let ledger_path = base.join("plugin-panels.json");

        std::fs::write(&ledger_path, r#"{"loaded":["com.example.board"]}"#).unwrap();
        let (mut ledger, warn) = LoadedPanelsLedger::open(ledger_path.clone());
        assert!(warn.is_none());
        assert!(ledger.is_held("com.example.board"));

        let backend = FakeWebViewBackend::new(true);
        let bridge = TestBridge::default();
        let spec = make_spec(base.clone(), TrustTier::Unrestricted, "board.html");
        let mut session = WebViewPanelSession::new(
            spec,
            DisplaySupport::ReadyWindows,
            Some(&ledger),
            ThemeTokens::dark_default(),
            "en-US",
        );
        assert_eq!(session.state(), &PanelLifecycleState::Held);

        session.show(
            fake_parent(),
            LogicalRect::new(10.0, 20.0, 400.0, 300.0),
            &backend,
            WebViewCallbacks::default(),
            &bridge,
            Some(&mut ledger),
        );
        assert!(!session.has_handle());

        session.load_again(
            fake_parent(),
            LogicalRect::new(10.0, 20.0, 400.0, 300.0),
            &backend,
            WebViewCallbacks::default(),
            &bridge,
            Some(&mut ledger),
        );
        assert_eq!(session.state(), &PanelLifecycleState::Ready);
        assert!(session.has_handle());
        assert!(ledger.is_loaded("com.example.board"));
        assert!(!ledger.is_held("com.example.board"));

        session.handle_ipc_raw(
            r#"{"kind":"rpc","id":1,"method":"lines.count","params":{}}"#,
            Instant::now(),
            &bridge,
        );
        session.handle_ipc_raw(
            r#"{"kind":"rpc","id":2,"method":"files.read_secret","params":{}}"#,
            Instant::now(),
            &bridge,
        );
        session.push_theme(ThemeTokens::light_default());
        session.park_for_overlay().unwrap();
        assert!(session.is_parked());
        session.restore_from_overlay().unwrap();
        assert!(!session.is_parked());

        let rec = backend.records()[0].clone();
        {
            let r = rec.lock().unwrap();
            assert_eq!(
                r.initial_url,
                "https://hikari-plugin.com.example.board/board.html"
            );
            assert_eq!(r.focus_parent_calls, 1);
            assert!(r.scripts.iter().any(|s| s.contains("\"count\":2")));
            assert!(r.scripts.iter().any(|s| s.contains("permission_denied")));
            assert!(r.scripts.iter().any(|s| s.contains("#2563eb")));
        }

        session.on_plugin_event(
            &PluginLifecycleEvent::Stopped,
            None,
            &bridge,
            Some(&mut ledger),
        );
        assert_eq!(session.state(), &PanelLifecycleState::Stopped);
        assert!(!session.has_handle());
        assert!(!ledger_path.exists());
        assert!(rec.lock().unwrap().closed);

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
