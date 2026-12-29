use crate::abi::{
    ADDON_LIBRARY_FILENAME, AbiEntryFn, AddonLoadError, HIKARI_WEBVIEW_ABI_SYMBOL,
    HikariCallbacksV1, HikariCreateConfigV1, HikariErrSink, HikariRect, HikariSlice,
    HikariSnapshotSink, HikariTextMenu, HikariWebViewAbiV1, ValidatedVTable, validate_abi_v1,
};
use hikari_webview_core::{
    DisabledWebViewBackend, LimitsProof, LogicalRect, PageTextCommand, PageTextMenu, SnapshotDone,
    WebViewBackend, WebViewCallbacks, WebViewCreateConfig, WebViewHandle, WebViewSnapshot,
};
use libloading::Library;
use raw_window_handle::RawWindowHandle;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::{Arc, OnceLock};

struct LoadedAddon {
    _library: Option<Library>,
    vtable: ValidatedVTable,
}

// SAFETY: `LoadedAddon` holds an immutable validated vtable and an owned `Library` kept alive until all handles drop.
unsafe impl Send for LoadedAddon {}
// SAFETY: `LoadedAddon` fields are immutable after construction; `WebViewBackend` methods synchronize via OS APIs.
unsafe impl Sync for LoadedAddon {}

fn from_logical_rect(rect: LogicalRect) -> HikariRect {
    HikariRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

extern "C" fn capture_error(ctx: *mut c_void, ptr: *const u8, len: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() || (len > 0 && ptr.is_null()) {
            return;
        }
        // SAFETY: `ctx` points to a stack-local `String` for the duration of the synchronous FFI call.
        let out = unsafe { &mut *ctx.cast::<String>() };
        if len > 0 {
            // SAFETY: Add-on guarantees `ptr` is valid for `len` bytes during `capture_error`.
            let bytes = unsafe { slice::from_raw_parts(ptr, len) };
            out.push_str(&String::from_utf8_lossy(bytes));
        }
    }));
}

fn error_sink(buf: &mut String) -> HikariErrSink {
    HikariErrSink {
        ctx: (buf as *mut String).cast::<c_void>(),
        write: Some(capture_error),
    }
}

struct HostCallbackBox {
    callbacks: WebViewCallbacks,
    _addon: Arc<LoadedAddon>,
}

extern "C" fn on_ipc_trampoline(ctx: *mut c_void, ptr: *const u8, len: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() || (len > 0 && ptr.is_null()) {
            return;
        }
        // SAFETY: `ctx` is a live `HostCallbackBox` owned by the add-on until `drop_callbacks_trampoline`.
        let host = unsafe { &*ctx.cast::<HostCallbackBox>() };
        let text = if len == 0 {
            String::new()
        } else {
            // SAFETY: Add-on borrows `ptr` for `len` bytes during this callback.
            let bytes = unsafe { slice::from_raw_parts(ptr, len) };
            String::from_utf8_lossy(bytes).into_owned()
        };
        (host.callbacks.on_ipc)(text);
    }));
}

extern "C" fn on_blocked_nav_trampoline(ctx: *mut c_void, ptr: *const u8, len: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() || (len > 0 && ptr.is_null()) {
            return;
        }
        // SAFETY: `ctx` is a live `HostCallbackBox` owned by the add-on until `drop_callbacks_trampoline`.
        let host = unsafe { &*ctx.cast::<HostCallbackBox>() };
        let text = if len == 0 {
            String::new()
        } else {
            // SAFETY: Add-on borrows `ptr` for `len` bytes during this callback.
            let bytes = unsafe { slice::from_raw_parts(ptr, len) };
            String::from_utf8_lossy(bytes).into_owned()
        };
        (host.callbacks.on_blocked_navigation)(text);
    }));
}

extern "C" fn on_blocked_popup_trampoline(ctx: *mut c_void, ptr: *const u8, len: usize) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() || (len > 0 && ptr.is_null()) {
            return;
        }
        // SAFETY: `ctx` is a live `HostCallbackBox` owned by the add-on until `drop_callbacks_trampoline`.
        let host = unsafe { &*ctx.cast::<HostCallbackBox>() };
        let text = if len == 0 {
            String::new()
        } else {
            // SAFETY: Add-on borrows `ptr` for `len` bytes during this callback.
            let bytes = unsafe { slice::from_raw_parts(ptr, len) };
            String::from_utf8_lossy(bytes).into_owned()
        };
        (host.callbacks.on_blocked_popup)(text);
    }));
}

extern "C" fn on_text_menu_trampoline(ctx: *mut c_void, menu: HikariTextMenu) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() {
            return;
        }
        // SAFETY: `ctx` is a live `HostCallbackBox` owned by the add-on until `drop_callbacks_trampoline`.
        let host = unsafe { &*ctx.cast::<HostCallbackBox>() };
        (host.callbacks.on_text_menu)(PageTextMenu {
            at: (menu.at_x, menu.at_y),
            can_undo: menu.can_undo != 0,
            can_redo: menu.can_redo != 0,
            can_copy: menu.can_copy != 0,
            can_paste: menu.can_paste != 0,
        });
    }));
}

extern "C" fn drop_callbacks_trampoline(ctx: *mut c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !ctx.is_null() {
            // SAFETY: `ctx` was created via `Box::into_raw` in `create_child` and is dropped exactly once.
            drop(unsafe { Box::from_raw(ctx.cast::<HostCallbackBox>()) });
        }
    }));
}

struct HostSnapshotBox {
    done: Option<SnapshotDone>,
    _addon: Arc<LoadedAddon>,
}

extern "C" fn on_snapshot_done_trampoline(
    ctx: *mut c_void,
    has_snapshot: u8,
    width: u32,
    height: u32,
    bgra_ptr: *const u8,
    bgra_len: usize,
    elapsed_us: u64,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() {
            return;
        }
        // SAFETY: `ctx` is a live `HostSnapshotBox` until `drop_snapshot_trampoline` runs.
        let host = unsafe { &mut *ctx.cast::<HostSnapshotBox>() };
        let Some(done) = host.done.take() else {
            return;
        };
        let snapshot = if has_snapshot != 0 && !bgra_ptr.is_null() && bgra_len > 0 {
            // SAFETY: Add-on guarantees `bgra_ptr` points to `bgra_len` readable bytes during this callback.
            let copied = unsafe { slice::from_raw_parts(bgra_ptr, bgra_len) }.to_vec();
            WebViewSnapshot::new(width, height, copied)
        } else {
            None
        };
        done(snapshot, elapsed_us);
    }));
}

extern "C" fn drop_snapshot_trampoline(ctx: *mut c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !ctx.is_null() {
            // SAFETY: `ctx` was created via `Box::into_raw` in `capture_snapshot` and is dropped exactly once.
            drop(unsafe { Box::from_raw(ctx.cast::<HostSnapshotBox>()) });
        }
    }));
}

fn open_library(path: &Path, nodelete: bool) -> Result<Library, AddonLoadError> {
    if !path.is_absolute() {
        return Err(AddonLoadError::RelativePath);
    }
    #[cfg(unix)]
    {
        let mut flags = libc::RTLD_NOW | libc::RTLD_LOCAL;
        if nodelete {
            flags |= libc::RTLD_NODELETE;
        }
        // SAFETY: Loading a native shared library from an absolute path; ABI is verified before any call.
        let unix_lib = unsafe { libloading::os::unix::Library::open(Some(path), flags) }
            .map_err(|e| AddonLoadError::LibraryOpenFailed(e.to_string()))?;
        Ok(unix_lib.into())
    }
    #[cfg(not(unix))]
    {
        let _ = nodelete;
        // SAFETY: Loading a native shared library from an absolute path; ABI is verified before any call.
        unsafe { Library::new(path) }.map_err(|e| AddonLoadError::LibraryOpenFailed(e.to_string()))
    }
}

/// Dynamic `WebViewBackend` backed by a verified `libhikari_webview.so` C ABI v1 add-on.
#[derive(Clone)]
pub struct DynamicWebViewBackend {
    addon: Arc<LoadedAddon>,
    limits: LimitsProof,
}

impl DynamicWebViewBackend {
    /// Loads and validates an add-on shared library from an absolute path using `RTLD_NOW | RTLD_LOCAL | RTLD_NODELETE`.
    pub fn load_from_path(path: &Path) -> Result<Self, AddonLoadError> {
        Self::load_with_options(path, true)
    }

    pub(crate) fn load_with_options(path: &Path, nodelete: bool) -> Result<Self, AddonLoadError> {
        let library = open_library(path, nodelete)?;
        // SAFETY: Looking up the versioned C entry symbol in the opened add-on library.
        let entry: libloading::Symbol<'_, AbiEntryFn> = unsafe {
            library
                .get(HIKARI_WEBVIEW_ABI_SYMBOL)
                .map_err(|e| AddonLoadError::MissingEntrySymbol(e.to_string()))?
        };
        // SAFETY: Symbol signature matches `AbiEntryFn`; returned table is validated before any vtable call.
        let raw_table = unsafe { entry() };
        // SAFETY: `raw_table` points into the mapped library whose lifetime outlives `validate_abi_v1`.
        let vtable = unsafe { validate_abi_v1(raw_table) }?;
        Ok(Self {
            addon: Arc::new(LoadedAddon {
                _library: Some(library),
                vtable,
            }),
            limits: LimitsProof::default(),
        })
    }

    /// Constructs a backend directly from an in-process static ABI table (for GPUI-free tests).
    ///
    /// # Safety
    /// `raw_table` must satisfy [`validate_abi_v1`] preconditions and remain valid for `'static`.
    pub unsafe fn from_static_abi(
        raw_table: *const HikariWebViewAbiV1,
    ) -> Result<Self, AddonLoadError> {
        // SAFETY: Caller guarantees `raw_table` is valid for `'static`.
        let vtable = unsafe { validate_abi_v1(raw_table) }?;
        Ok(Self {
            addon: Arc::new(LoadedAddon {
                _library: None,
                vtable,
            }),
            limits: LimitsProof::default(),
        })
    }

    /// Returns the exact backend name reported by the loaded add-on's ABI table.
    pub fn addon_name(&self) -> &str {
        &self.addon.vtable.addon_name
    }

    /// Resolves `<current_exe_dir>/libhikari_webview.so` strictly relative to the running executable.
    pub fn adjacent_addon_path() -> Result<PathBuf, AddonLoadError> {
        let exe = std::env::current_exe()
            .map_err(|e| AddonLoadError::ExecutablePathUnavailable(e.to_string()))?;
        let dir = exe.parent().ok_or_else(|| {
            AddonLoadError::ExecutablePathUnavailable("executable has no parent directory".into())
        })?;
        Ok(dir.join(ADDON_LIBRARY_FILENAME))
    }

    /// Loads `libhikari_webview.so` adjacent to the current executable once per process and pins it.
    pub fn load_adjacent() -> Result<Self, AddonLoadError> {
        static CACHED: OnceLock<Result<DynamicWebViewBackend, AddonLoadError>> = OnceLock::new();
        CACHED
            .get_or_init(|| {
                let path = Self::adjacent_addon_path()?;
                Self::load_from_path(&path)
            })
            .clone()
    }

    /// Loads the adjacent add-on if available, falling back to a [`DisabledWebViewBackend`] that says why not.
    pub fn load_adjacent_or_disabled() -> Arc<dyn WebViewBackend> {
        match Self::load_adjacent() {
            Ok(backend) => Arc::new(backend),
            Err(err) => Arc::new(DisabledWebViewBackend {
                reason: Some(err.to_string()),
            }),
        }
    }
}

struct DynamicWebViewHandle {
    addon: Arc<LoadedAddon>,
    raw: *mut c_void,
}

impl DynamicWebViewHandle {
    fn check_op(&self, ok: u8, err: String) -> Result<(), String> {
        if ok != 0 {
            Ok(())
        } else if err.is_empty() {
            Err("web view add-on operation failed".to_owned())
        } else {
            Err(err)
        }
    }
}

impl WebViewHandle for DynamicWebViewHandle {
    fn set_bounds(&mut self, rect: LogicalRect) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok = unsafe {
            (self.addon.vtable.set_bounds)(self.raw, from_logical_rect(rect), error_sink(&mut err))
        };
        self.check_op(ok, err)
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok = unsafe {
            (self.addon.vtable.set_visible)(self.raw, u8::from(visible), error_sink(&mut err))
        };
        self.check_op(ok, err)
    }

    fn park_offscreen(&mut self, rect: LogicalRect) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok = unsafe {
            (self.addon.vtable.park_offscreen)(
                self.raw,
                from_logical_rect(rect),
                error_sink(&mut err),
            )
        };
        self.check_op(ok, err)
    }

    fn set_scale(&mut self, scale: f32) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok = unsafe { (self.addon.vtable.set_scale)(self.raw, scale, error_sink(&mut err)) };
        self.check_op(ok, err)
    }

    fn cut_out(&mut self, places: &[LogicalRect]) -> Result<(), String> {
        let places: Vec<HikariRect> = places.iter().copied().map(from_logical_rect).collect();
        let mut err = String::new();
        // SAFETY: `self.raw` is live and `places` stays valid for the synchronous FFI call.
        let ok = unsafe {
            (self.addon.vtable.cut_out)(
                self.raw,
                places.as_ptr(),
                places.len(),
                error_sink(&mut err),
            )
        };
        self.check_op(ok, err)
    }

    fn evaluate_script(&self, js: &str) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is live and `js` stays valid for the synchronous FFI call.
        let ok = unsafe {
            (self.addon.vtable.evaluate_script)(
                self.raw,
                HikariSlice::from_str(js),
                error_sink(&mut err),
            )
        };
        self.check_op(ok, err)
    }

    fn load_url(&self, url: &str) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is live and `url` stays valid for the synchronous FFI call.
        let ok = unsafe {
            (self.addon.vtable.load_url)(self.raw, HikariSlice::from_str(url), error_sink(&mut err))
        };
        self.check_op(ok, err)
    }

    fn focus(&self) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok = unsafe { (self.addon.vtable.focus)(self.raw, error_sink(&mut err)) };
        self.check_op(ok, err)
    }

    fn focus_parent(&self) -> Result<(), String> {
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok = unsafe { (self.addon.vtable.focus_parent)(self.raw, error_sink(&mut err)) };
        self.check_op(ok, err)
    }

    fn finish_text_menu(&self, chosen: Option<PageTextCommand>) -> Result<(), String> {
        let chosen = PageTextCommand::ALL
            .iter()
            .position(|command| Some(*command) == chosen)
            .map_or(0, |place| place as u32 + 1);
        let mut err = String::new();
        // SAFETY: `self.raw` is a live handle and `self.addon` keeps the vtable mapped.
        let ok =
            unsafe { (self.addon.vtable.finish_text_menu)(self.raw, chosen, error_sink(&mut err)) };
        self.check_op(ok, err)
    }

    fn capture_snapshot(&self, scale_factor: f32, done: SnapshotDone) {
        let ctx = Box::into_raw(Box::new(HostSnapshotBox {
            done: Some(done),
            _addon: Arc::clone(&self.addon),
        }))
        .cast::<c_void>();
        let sink = HikariSnapshotSink {
            ctx,
            on_done: Some(on_snapshot_done_trampoline),
            drop_ctx: Some(drop_snapshot_trampoline),
        };
        // SAFETY: `self.raw` is live and `sink` owns `ctx` until `drop_snapshot_trampoline` runs.
        unsafe { (self.addon.vtable.capture_snapshot)(self.raw, scale_factor, sink) };
    }

    fn close(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is a live handle and `close` is idempotent.
            unsafe { (self.addon.vtable.close)(self.raw) };
        }
    }
}

impl Drop for DynamicWebViewHandle {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            let raw = std::mem::replace(&mut self.raw, std::ptr::null_mut());
            // SAFETY: `raw` was returned by `create_child` and is destroyed once before `self.addon` drops.
            unsafe { (self.addon.vtable.destroy_child)(raw) };
        }
    }
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Result<&[u8], String> {
    use std::os::unix::ffi::OsStrExt;
    Ok(path.as_os_str().as_bytes())
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Result<&[u8], String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))?;
    Ok(text.as_bytes())
}

impl WebViewBackend for DynamicWebViewBackend {
    fn name(&self) -> &'static str {
        match self.addon.vtable.addon_name.as_str() {
            "wry" => "wry-addon",
            "fake" => "fake-addon",
            _ => "webview-addon",
        }
    }

    fn uses_https_scheme(&self) -> bool {
        self.addon.vtable.uses_https_scheme
    }

    fn limits_proof(&self) -> &LimitsProof {
        &self.limits
    }

    fn create_child(
        &self,
        parent: RawWindowHandle,
        config: WebViewCreateConfig,
        callbacks: WebViewCallbacks,
    ) -> Result<Box<dyn WebViewHandle>, String> {
        let parent_xid = match parent {
            RawWindowHandle::Xcb(h) => u64::from(h.window.get()),
            #[cfg(windows)]
            RawWindowHandle::Xlib(h) => u64::from(h.window),
            #[cfg(not(windows))]
            RawWindowHandle::Xlib(h) => h.window,
            other => return Err(format!("expected X11 handle, got {other:?}")),
        };

        let plugin_root = path_bytes(&config.spec.plugin_root)?;
        let data_folder = path_bytes(&config.data_folder)?;

        let c_config = HikariCreateConfigV1 {
            parent_xid,
            plugin_id: HikariSlice::from_str(&config.spec.plugin_id),
            plugin_root: HikariSlice::from_bytes(plugin_root),
            init_script: HikariSlice::from_str(&config.init_script),
            initial_url: HikariSlice::from_str(&config.initial_url),
            initial_bounds: from_logical_rect(config.initial_bounds),
            https_scheme: u8::from(config.https_scheme),
            _reserved: [0; 7],
            data_folder: HikariSlice::from_bytes(data_folder),
        };

        let cb_ctx = Box::into_raw(Box::new(HostCallbackBox {
            callbacks,
            _addon: Arc::clone(&self.addon),
        }))
        .cast::<c_void>();
        let c_callbacks = HikariCallbacksV1 {
            ctx: cb_ctx,
            on_ipc: Some(on_ipc_trampoline),
            on_blocked_navigation: Some(on_blocked_nav_trampoline),
            on_blocked_popup: Some(on_blocked_popup_trampoline),
            drop_ctx: Some(drop_callbacks_trampoline),
            on_text_menu: Some(on_text_menu_trampoline),
        };

        let mut err = String::new();
        // SAFETY: `c_config` and `c_callbacks` stay valid during `create_child`; on error the add-on drops `cb_ctx` via `drop_ctx`.
        let raw = unsafe {
            (self.addon.vtable.create_child)(&c_config, &c_callbacks, error_sink(&mut err))
        };
        if raw.is_null() {
            return Err(if err.is_empty() {
                "web view add-on failed to create child".to_owned()
            } else {
                err
            });
        }
        Ok(Box::new(DynamicWebViewHandle {
            addon: Arc::clone(&self.addon),
            raw,
        }))
    }

    fn pump_events(&self) {
        // SAFETY: `self.addon` keeps the validated vtable mapped.
        unsafe { (self.addon.vtable.pump_events)() };
    }
}
