use hikari_plugin_protocol::WebViewPanelSpec;
use raw_window_handle::RawWindowHandle;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use crate::limits::{LimitsProof, LimitsToken};
use crate::text_menu::{PageTextCommand, PageTextMenu, TextMenuCallback};

pub const OFFSCREEN_PARK_COORD: f32 = -20_000.0;
pub const MAX_SNAPSHOT_DIM: u32 = 8192;
pub const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LogicalRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width: width.max(1.0),
            height: height.max(1.0),
        }
    }

    pub fn parked_offscreen(self) -> Self {
        Self {
            x: OFFSCREEN_PARK_COORD,
            y: OFFSCREEN_PARK_COORD,
            width: self.width.max(1.0),
            height: self.height.max(1.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebViewSnapshot {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl WebViewSnapshot {
    /// Validates snapshot dimensions and byte length against `MAX_SNAPSHOT_DIM` and `MAX_SNAPSHOT_BYTES`.
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_SNAPSHOT_DIM || height > MAX_SNAPSHOT_DIM {
            return None;
        }
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if expected > MAX_SNAPSHOT_BYTES || bgra.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            bgra,
        })
    }
}

#[derive(Debug, Clone)]
pub struct WebViewCreateConfig {
    pub spec: WebViewPanelSpec,
    pub init_script: String,
    pub initial_url: String,
    pub initial_bounds: LogicalRect,
    pub https_scheme: bool,
    /// Where the engine keeps what it stores for the pages.
    pub data_folder: PathBuf,
}

pub type IpcCallback = Arc<dyn Fn(String) + Send + Sync>;

pub struct WebViewCallbacks {
    pub on_ipc: IpcCallback,
    pub on_blocked_navigation: IpcCallback,
    pub on_blocked_popup: IpcCallback,
    /// The page waits until [`WebViewHandle::finish_text_menu`].
    pub on_text_menu: TextMenuCallback,
}

impl Default for WebViewCallbacks {
    fn default() -> Self {
        Self {
            on_ipc: Arc::new(|_| {}),
            on_blocked_navigation: Arc::new(|_| {}),
            on_blocked_popup: Arc::new(|_| {}),
            on_text_menu: Arc::new(|_| {}),
        }
    }
}

pub type SnapshotDone = Box<dyn FnOnce(Option<WebViewSnapshot>, u64) + Send>;

/// Live OS child web view instance owned by a panel view on the UI thread.
pub trait WebViewHandle {
    fn set_bounds(&mut self, rect: LogicalRect) -> Result<(), String>;
    fn set_visible(&mut self, visible: bool) -> Result<(), String>;
    fn park_offscreen(&mut self, rect: LogicalRect) -> Result<(), String>;
    /// Leaves these places of the page to the window behind it. They start at the page's corner.
    fn cut_out(&mut self, places: &[LogicalRect]) -> Result<(), String>;
    /// The app's display scale. Applies to the page's text now and to its place from then on.
    fn set_scale(&mut self, scale: f32) -> Result<(), String>;
    fn evaluate_script(&self, js: &str) -> Result<(), String>;
    fn load_url(&self, url: &str) -> Result<(), String>;
    fn focus(&self) -> Result<(), String>;
    fn focus_parent(&self) -> Result<(), String>;
    /// Ends the text menu the page asked for with what the user chose, or `None` when they closed it.
    fn finish_text_menu(&self, chosen: Option<PageTextCommand>) -> Result<(), String>;
    fn capture_snapshot(&self, scale_factor: f32, done: SnapshotDone);
    fn close(&mut self);
}

/// A web view engine on its way up. The engine closes again when this is dropped before a web view uses it.
pub trait WebViewStart {
    /// Whether the engine runs now, so that a web view opens without a long wait.
    fn poll(&mut self) -> Result<bool, String>;
}

/// L0 factory trait implemented by `hikari-webview-wry` (L1) and injected by `hikari-app` (L4).
pub trait WebViewBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn uses_https_scheme(&self) -> bool;
    /// Starts the engine in the background, if it is slow to start.
    fn begin_start(&self, _data_folder: &Path) -> Option<Box<dyn WebViewStart>> {
        None
    }
    fn create_child(
        &self,
        parent: RawWindowHandle,
        config: WebViewCreateConfig,
        callbacks: WebViewCallbacks,
    ) -> Result<Box<dyn WebViewHandle>, String>;
    /// Where this backend remembers that its web views apply their limits.
    fn limits_proof(&self) -> &LimitsProof;
    fn pump_events(&self) {}
}

/// Stub backend used when the `webview-panel` Cargo feature is disabled and no add-on takes its place.
#[derive(Debug, Default, Clone)]
pub struct DisabledWebViewBackend {
    /// Why the add-on isn't there, for the panels that ask for it.
    pub reason: Option<String>,
}

static DISABLED_LIMITS: LazyLock<LimitsProof> = LazyLock::new(LimitsProof::default);

impl WebViewBackend for DisabledWebViewBackend {
    fn name(&self) -> &'static str {
        "disabled"
    }

    fn uses_https_scheme(&self) -> bool {
        false
    }

    fn create_child(
        &self,
        _parent: RawWindowHandle,
        _config: WebViewCreateConfig,
        _callbacks: WebViewCallbacks,
    ) -> Result<Box<dyn WebViewHandle>, String> {
        let reason = self.reason.as_deref();
        Err(reason
            .unwrap_or("Web view panels are disabled in this build.")
            .to_owned())
    }

    fn limits_proof(&self) -> &LimitsProof {
        &DISABLED_LIMITS
    }
}

#[derive(Debug, Default)]
pub struct FakeWebViewRecord {
    pub initial_url: String,
    pub init_script: String,
    pub bounds_history: Vec<LogicalRect>,
    pub visible: bool,
    pub parked: bool,
    pub cut_out: Vec<LogicalRect>,
    pub scale: f32,
    pub scripts: Vec<String>,
    pub loaded_urls: Vec<String>,
    pub focus_calls: u32,
    pub focus_parent_calls: u32,
    pub finished_text_menus: Vec<Option<PageTextCommand>>,
    pub snapshot_calls: u32,
    pub closed: bool,
}

/// In-memory `WebViewBackend` test double for L0 unit tests and L3 headless GPUI tests.
pub struct FakeWebViewBackend {
    limits: LimitsProof,
    _proven: Option<LimitsToken>,
    https_scheme: bool,
    fail_create: Mutex<Option<String>>,
    next_snapshot: Mutex<Option<WebViewSnapshot>>,
    records: Mutex<Vec<Arc<Mutex<FakeWebViewRecord>>>>,
    ipc_emitters: Mutex<Vec<IpcCallback>>,
    menu_emitters: Mutex<Vec<TextMenuCallback>>,
}

impl Default for FakeWebViewBackend {
    fn default() -> Self {
        Self::new(false)
    }
}

impl FakeWebViewBackend {
    pub fn new(https_scheme: bool) -> Self {
        let mut backend = Self::with_unchecked_limits(https_scheme);
        backend._proven = Some(backend.limits.prove());
        backend
    }

    /// A backend whose first panel has to pass the limits check.
    pub fn with_unchecked_limits(https_scheme: bool) -> Self {
        Self {
            limits: LimitsProof::default(),
            _proven: None,
            https_scheme,
            fail_create: Mutex::default(),
            next_snapshot: Mutex::default(),
            records: Mutex::default(),
            ipc_emitters: Mutex::default(),
            menu_emitters: Mutex::default(),
        }
    }

    pub fn set_create_error(&self, err: Option<String>) {
        *self.fail_create.lock().expect("lock") = err;
    }

    pub fn set_next_snapshot(&self, snapshot: Option<WebViewSnapshot>) {
        *self.next_snapshot.lock().expect("lock") = snapshot;
    }

    pub fn records(&self) -> Vec<Arc<Mutex<FakeWebViewRecord>>> {
        self.records.lock().expect("lock").clone()
    }

    pub fn emit_ipc(&self, index: usize, raw: impl Into<String>) {
        let emitter = self.ipc_emitters.lock().expect("lock").get(index).cloned();
        if let Some(cb) = emitter {
            cb(raw.into());
        }
    }

    pub fn emit_text_menu(&self, index: usize, menu: PageTextMenu) {
        let emitter = self.menu_emitters.lock().expect("lock").get(index).cloned();
        if let Some(emitter) = emitter {
            emitter(menu);
        }
    }
}

struct FakeWebViewHandle {
    record: Arc<Mutex<FakeWebViewRecord>>,
    snapshot: Option<WebViewSnapshot>,
}

impl WebViewHandle for FakeWebViewHandle {
    fn set_bounds(&mut self, rect: LogicalRect) -> Result<(), String> {
        let mut r = self.record.lock().expect("lock");
        r.parked = false;
        r.bounds_history.push(rect);
        Ok(())
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), String> {
        self.record.lock().expect("lock").visible = visible;
        Ok(())
    }

    fn park_offscreen(&mut self, rect: LogicalRect) -> Result<(), String> {
        let mut r = self.record.lock().expect("lock");
        r.parked = true;
        r.bounds_history.push(rect.parked_offscreen());
        Ok(())
    }

    fn set_scale(&mut self, scale: f32) -> Result<(), String> {
        self.record.lock().expect("lock").scale = scale;
        Ok(())
    }

    fn cut_out(&mut self, places: &[LogicalRect]) -> Result<(), String> {
        self.record.lock().expect("lock").cut_out = places.to_vec();
        Ok(())
    }

    fn evaluate_script(&self, js: &str) -> Result<(), String> {
        self.record
            .lock()
            .expect("lock")
            .scripts
            .push(js.to_string());
        Ok(())
    }

    fn load_url(&self, url: &str) -> Result<(), String> {
        self.record
            .lock()
            .expect("lock")
            .loaded_urls
            .push(url.to_string());
        Ok(())
    }

    fn focus(&self) -> Result<(), String> {
        self.record.lock().expect("lock").focus_calls += 1;
        Ok(())
    }

    fn focus_parent(&self) -> Result<(), String> {
        self.record.lock().expect("lock").focus_parent_calls += 1;
        Ok(())
    }

    fn finish_text_menu(&self, chosen: Option<PageTextCommand>) -> Result<(), String> {
        let mut record = self.record.lock().expect("lock");
        record.finished_text_menus.push(chosen);
        Ok(())
    }

    fn capture_snapshot(&self, _scale_factor: f32, done: SnapshotDone) {
        self.record.lock().expect("lock").snapshot_calls += 1;
        done(self.snapshot.clone(), 50);
    }

    fn close(&mut self) {
        self.record.lock().expect("lock").closed = true;
    }
}

impl Drop for FakeWebViewHandle {
    fn drop(&mut self) {
        self.close();
    }
}

impl WebViewBackend for FakeWebViewBackend {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn uses_https_scheme(&self) -> bool {
        self.https_scheme
    }

    fn create_child(
        &self,
        _parent: RawWindowHandle,
        config: WebViewCreateConfig,
        callbacks: WebViewCallbacks,
    ) -> Result<Box<dyn WebViewHandle>, String> {
        if let Some(err) = self.fail_create.lock().expect("lock").clone() {
            return Err(err);
        }
        let record = Arc::new(Mutex::new(FakeWebViewRecord {
            initial_url: config.initial_url,
            init_script: config.init_script,
            bounds_history: vec![config.initial_bounds],
            visible: true,
            ..Default::default()
        }));
        self.records.lock().expect("lock").push(Arc::clone(&record));
        self.ipc_emitters
            .lock()
            .expect("lock")
            .push(callbacks.on_ipc);
        let mut menu_emitters = self.menu_emitters.lock().expect("lock");
        menu_emitters.push(callbacks.on_text_menu);
        let snapshot = self.next_snapshot.lock().expect("lock").clone();
        Ok(Box::new(FakeWebViewHandle { record, snapshot }))
    }

    fn limits_proof(&self) -> &LimitsProof {
        &self.limits
    }
}
