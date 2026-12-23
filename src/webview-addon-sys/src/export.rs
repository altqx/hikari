use crate::abi::{
    HIKARI_WEBVIEW_ABI_MAGIC, HIKARI_WEBVIEW_ABI_VERSION, HikariCallbacksV1, HikariCreateConfigV1,
    HikariErrSink, HikariRect, HikariSlice, HikariSnapshotSink, HikariTextMenu, HikariWebViewAbiV1,
};
use hikari_plugin_protocol::{PanelArea, TrustTier, WebViewPanelSpec};
use hikari_webview_core::{
    LogicalRect, PageTextCommand, PageTextMenu, WebViewBackend, WebViewCallbacks,
    WebViewCreateConfig, WebViewHandle, WebViewSnapshot,
};
use raw_window_handle::{RawWindowHandle, XlibWindowHandle};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

fn write_error(sink: HikariErrSink, message: &str) {
    if let Some(write) = sink.write {
        let bytes = message.as_bytes();
        write(sink.ctx, bytes.as_ptr(), bytes.len());
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("web view add-on panicked: {s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("web view add-on panicked: {s}")
    } else {
        "web view add-on panicked".to_owned()
    }
}

fn decode_utf8(slice: HikariSlice, field: &str) -> Result<String, String> {
    // SAFETY: Host borrows UTF-8 bytes for the duration of the synchronous FFI call.
    let bytes = unsafe { slice.as_bytes() }.ok_or_else(|| format!("null slice for {field}"))?;
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| format!("invalid UTF-8 for {field}"))
}

fn decode_path(slice: HikariSlice, field: &str) -> Result<PathBuf, String> {
    // SAFETY: Host borrows path bytes for the duration of the synchronous FFI call.
    let bytes = unsafe { slice.as_bytes() }.ok_or_else(|| format!("null slice for {field}"))?;
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes)
            .map(PathBuf::from)
            .map_err(|_| format!("invalid UTF-8 for {field}"))
    }
}

fn to_logical_rect(rect: HikariRect) -> LogicalRect {
    LogicalRect::new(rect.x, rect.y, rect.width, rect.height)
}

struct AddonCallbackGuard {
    raw: HikariCallbacksV1,
}

// SAFETY: Host callbacks are backed by `Arc<dyn Fn(String) + Send + Sync>` and `drop_ctx` frees the host box once.
unsafe impl Send for AddonCallbackGuard {}
// SAFETY: Host callbacks are thread-safe (`Send + Sync`) and `raw` is immutable until `Drop`.
unsafe impl Sync for AddonCallbackGuard {}

impl AddonCallbackGuard {
    fn emit_ipc(&self, msg: String) {
        if let Some(cb) = self.raw.on_ipc {
            let bytes = msg.as_bytes();
            cb(self.raw.ctx, bytes.as_ptr(), bytes.len());
        }
    }

    fn emit_blocked_nav(&self, url: String) {
        if let Some(cb) = self.raw.on_blocked_navigation {
            let bytes = url.as_bytes();
            cb(self.raw.ctx, bytes.as_ptr(), bytes.len());
        }
    }

    fn emit_blocked_popup(&self, url: String) {
        if let Some(cb) = self.raw.on_blocked_popup {
            let bytes = url.as_bytes();
            cb(self.raw.ctx, bytes.as_ptr(), bytes.len());
        }
    }

    fn emit_text_menu(&self, menu: PageTextMenu) {
        if let Some(cb) = self.raw.on_text_menu {
            let menu = HikariTextMenu {
                at_x: menu.at.0,
                at_y: menu.at.1,
                can_undo: u8::from(menu.can_undo),
                can_redo: u8::from(menu.can_redo),
                can_copy: u8::from(menu.can_copy),
                can_paste: u8::from(menu.can_paste),
            };
            cb(self.raw.ctx, menu);
        }
    }
}

impl Drop for AddonCallbackGuard {
    fn drop(&mut self) {
        if let Some(drop_ctx) = self.raw.drop_ctx {
            let _ = catch_unwind(AssertUnwindSafe(|| drop_ctx(self.raw.ctx)));
        }
    }
}

struct SnapshotSinkGuard {
    sink: HikariSnapshotSink,
    completed: bool,
}

// SAFETY: Host snapshot box holds `SnapshotDone: Send` and is consumed or dropped exactly once.
unsafe impl Send for SnapshotSinkGuard {}

impl SnapshotSinkGuard {
    fn new(sink: HikariSnapshotSink) -> Self {
        Self {
            sink,
            completed: false,
        }
    }

    fn finish(mut self, snapshot: Option<WebViewSnapshot>, elapsed_us: u64) {
        self.completed = true;
        if let Some(on_done) = self.sink.on_done {
            let _ = catch_unwind(AssertUnwindSafe(|| match snapshot {
                Some(snap) => on_done(
                    self.sink.ctx,
                    1,
                    snap.width,
                    snap.height,
                    snap.bgra.as_ptr(),
                    snap.bgra.len(),
                    elapsed_us,
                ),
                None => on_done(self.sink.ctx, 0, 0, 0, std::ptr::null(), 0, elapsed_us),
            }));
        }
    }
}

impl Drop for SnapshotSinkGuard {
    fn drop(&mut self) {
        if !self.completed
            && let Some(on_done) = self.sink.on_done
        {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                on_done(self.sink.ctx, 0, 0, 0, std::ptr::null(), 0, 0);
            }));
        }
        if let Some(drop_ctx) = self.sink.drop_ctx {
            let _ = catch_unwind(AssertUnwindSafe(|| drop_ctx(self.sink.ctx)));
        }
    }
}

struct ExportedChild {
    handle: Option<Box<dyn WebViewHandle>>,
    _callbacks: Arc<AddonCallbackGuard>,
}

impl ExportedChild {
    fn handle_mut(&mut self) -> Result<&mut (dyn WebViewHandle + 'static), String> {
        self.handle
            .as_deref_mut()
            .ok_or_else(|| "web view already closed".to_owned())
    }

    fn handle_ref(&self) -> Result<&(dyn WebViewHandle + 'static), String> {
        self.handle
            .as_deref()
            .ok_or_else(|| "web view already closed".to_owned())
    }
}

unsafe extern "C" fn create_child_trampoline<B: WebViewBackend + Default + 'static>(
    config: *const HikariCreateConfigV1,
    callbacks: *const HikariCallbacksV1,
    err: HikariErrSink,
) -> *mut c_void {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<*mut c_void, String> {
        if callbacks.is_null() {
            return Err("null callbacks table".to_owned());
        }
        // SAFETY: Host passes a valid `HikariCallbacksV1` for the duration of `create_child`.
        let raw_callbacks = unsafe { *callbacks };
        let cb_guard = Arc::new(AddonCallbackGuard { raw: raw_callbacks });
        if config.is_null() {
            return Err("null create config".to_owned());
        }
        // SAFETY: Host passes a valid `HikariCreateConfigV1` for the duration of `create_child`.
        let cfg = unsafe { *config };
        let plugin_id = decode_utf8(cfg.plugin_id, "plugin_id")?;
        let plugin_root = decode_path(cfg.plugin_root, "plugin_root")?;
        let data_folder = decode_path(cfg.data_folder, "data_folder")?;
        let init_script = decode_utf8(cfg.init_script, "init_script")?;
        let initial_url = decode_utf8(cfg.initial_url, "initial_url")?;

        #[cfg(windows)]
        let parent_xid = cfg.parent_xid as std::ffi::c_ulong;
        #[cfg(not(windows))]
        let parent_xid = cfg.parent_xid;
        let parent = RawWindowHandle::Xlib(XlibWindowHandle::new(parent_xid));
        let spec = WebViewPanelSpec {
            plugin_id,
            panel_id: String::new(),
            dock_id: String::new(),
            title: String::new(),
            icon: None,
            area: PanelArea::Right,
            minimum_size: (0, 0),
            entry: String::new(),
            plugin_root,
            version: String::new(),
            trust: TrustTier::Unrestricted,
        };

        let create_cfg = WebViewCreateConfig {
            spec,
            init_script,
            initial_url,
            initial_bounds: to_logical_rect(cfg.initial_bounds),
            https_scheme: cfg.https_scheme != 0,
            data_folder,
        };
        let ipc_guard = Arc::clone(&cb_guard);
        let nav_guard = Arc::clone(&cb_guard);
        let pop_guard = Arc::clone(&cb_guard);
        let menu_guard = Arc::clone(&cb_guard);
        let rust_callbacks = WebViewCallbacks {
            on_ipc: Arc::new(move |m| ipc_guard.emit_ipc(m)),
            on_blocked_navigation: Arc::new(move |u| nav_guard.emit_blocked_nav(u)),
            on_blocked_popup: Arc::new(move |u| pop_guard.emit_blocked_popup(u)),
            on_text_menu: Arc::new(move |menu| menu_guard.emit_text_menu(menu)),
        };

        let backend = B::default();
        let handle = backend.create_child(parent, create_cfg, rust_callbacks)?;
        let boxed = Box::new(ExportedChild {
            handle: Some(handle),
            _callbacks: cb_guard,
        });
        Ok(Box::into_raw(boxed).cast::<c_void>())
    }));

    match result {
        Ok(Ok(ptr)) => ptr,
        Ok(Err(msg)) => {
            write_error(err, &msg);
            std::ptr::null_mut()
        }
        Err(payload) => {
            write_error(err, &panic_message(payload));
            std::ptr::null_mut()
        }
    }
}

unsafe extern "C" fn destroy_child_trampoline(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `handle` was allocated via `Box::into_raw` in `create_child_trampoline` and is destroyed once.
        let mut child = unsafe { Box::from_raw(handle.cast::<ExportedChild>()) };
        if let Some(mut inner) = child.handle.take() {
            inner.close();
            drop(inner);
        }
        drop(child);
    }));
}

fn finish_handle_op(result: std::thread::Result<Result<(), String>>, err: HikariErrSink) -> u8 {
    match result {
        Ok(Ok(())) => 1,
        Ok(Err(msg)) => {
            write_error(err, &msg);
            0
        }
        Err(payload) => {
            write_error(err, &panic_message(payload));
            0
        }
    }
}

fn run_handle_op_mut(
    handle: *mut c_void,
    err: HikariErrSink,
    op: impl FnOnce(&mut ExportedChild) -> Result<(), String>,
) -> u8 {
    finish_handle_op(
        catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
            if handle.is_null() {
                return Err("null web view handle".to_owned());
            }
            // SAFETY: Host holds `&mut self` on a live `ExportedChild` created by `create_child_trampoline`.
            let child = unsafe { &mut *handle.cast::<ExportedChild>() };
            op(child)
        })),
        err,
    )
}

fn run_handle_op_ref(
    handle: *mut c_void,
    err: HikariErrSink,
    op: impl FnOnce(&ExportedChild) -> Result<(), String>,
) -> u8 {
    finish_handle_op(
        catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
            if handle.is_null() {
                return Err("null web view handle".to_owned());
            }
            // SAFETY: Host borrows `&self` on a live `ExportedChild` created by `create_child_trampoline`.
            let child = unsafe { &*handle.cast::<ExportedChild>() };
            op(child)
        })),
        err,
    )
}

unsafe extern "C" fn set_bounds_trampoline(
    handle: *mut c_void,
    rect: HikariRect,
    err: HikariErrSink,
) -> u8 {
    run_handle_op_mut(handle, err, |c| {
        c.handle_mut()?.set_bounds(to_logical_rect(rect))
    })
}

unsafe extern "C" fn set_visible_trampoline(
    handle: *mut c_void,
    visible: u8,
    err: HikariErrSink,
) -> u8 {
    run_handle_op_mut(handle, err, |c| c.handle_mut()?.set_visible(visible != 0))
}

unsafe extern "C" fn park_offscreen_trampoline(
    handle: *mut c_void,
    rect: HikariRect,
    err: HikariErrSink,
) -> u8 {
    run_handle_op_mut(handle, err, |c| {
        c.handle_mut()?.park_offscreen(to_logical_rect(rect))
    })
}

unsafe extern "C" fn cut_out_trampoline(
    handle: *mut c_void,
    places: *const HikariRect,
    len: usize,
    err: HikariErrSink,
) -> u8 {
    let places: Vec<LogicalRect> = if places.is_null() {
        Vec::new()
    } else {
        // SAFETY: the host passes `len` rectangles that stay valid for this call.
        let places = unsafe { std::slice::from_raw_parts(places, len) };
        places.iter().copied().map(to_logical_rect).collect()
    };
    run_handle_op_mut(handle, err, |c| c.handle_mut()?.cut_out(&places))
}

unsafe extern "C" fn set_scale_trampoline(
    handle: *mut c_void,
    scale: f32,
    err: HikariErrSink,
) -> u8 {
    run_handle_op_mut(handle, err, |c| c.handle_mut()?.set_scale(scale))
}

unsafe extern "C" fn evaluate_script_trampoline(
    handle: *mut c_void,
    js: HikariSlice,
    err: HikariErrSink,
) -> u8 {
    run_handle_op_ref(handle, err, |c| {
        let script = decode_utf8(js, "js")?;
        c.handle_ref()?.evaluate_script(&script)
    })
}

unsafe extern "C" fn load_url_trampoline(
    handle: *mut c_void,
    url: HikariSlice,
    err: HikariErrSink,
) -> u8 {
    run_handle_op_ref(handle, err, |c| {
        let target = decode_utf8(url, "url")?;
        c.handle_ref()?.load_url(&target)
    })
}

unsafe extern "C" fn focus_trampoline(handle: *mut c_void, err: HikariErrSink) -> u8 {
    run_handle_op_ref(handle, err, |c| c.handle_ref()?.focus())
}

unsafe extern "C" fn focus_parent_trampoline(handle: *mut c_void, err: HikariErrSink) -> u8 {
    run_handle_op_ref(handle, err, |c| c.handle_ref()?.focus_parent())
}

unsafe extern "C" fn finish_text_menu_trampoline(
    handle: *mut c_void,
    chosen: u32,
    err: HikariErrSink,
) -> u8 {
    let chosen = (chosen as usize)
        .checked_sub(1)
        .and_then(|place| PageTextCommand::ALL.get(place).copied());
    run_handle_op_ref(handle, err, |c| c.handle_ref()?.finish_text_menu(chosen))
}

unsafe extern "C" fn capture_snapshot_trampoline(
    handle: *mut c_void,
    scale_factor: f32,
    sink: HikariSnapshotSink,
) {
    let guard = SnapshotSinkGuard::new(sink);
    let _ = catch_unwind(AssertUnwindSafe(move || {
        if handle.is_null() {
            guard.finish(None, 0);
            return;
        }
        // SAFETY: Host passes a live `ExportedChild` pointer created by `create_child_trampoline`.
        let child = unsafe { &*handle.cast::<ExportedChild>() };
        match child.handle_ref() {
            Ok(inner) => inner.capture_snapshot(
                scale_factor,
                Box::new(move |snap, elapsed_us| guard.finish(snap, elapsed_us)),
            ),
            Err(_) => guard.finish(None, 0),
        }
    }));
}

unsafe extern "C" fn close_trampoline(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Host passes a live `ExportedChild` pointer created by `create_child_trampoline`.
        let child = unsafe { &mut *handle.cast::<ExportedChild>() };
        if let Some(mut inner) = child.handle.take() {
            inner.close();
            drop(inner);
        }
    }));
}

unsafe extern "C" fn pump_events_trampoline<B: WebViewBackend + Default + 'static>() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        B::default().pump_events();
    }));
}

/// Builds and pins a static [`HikariWebViewAbiV1`] entry table for any `WebViewBackend + Default`.
pub fn export_backend_v1<B: WebViewBackend + Default + 'static>() -> *const HikariWebViewAbiV1 {
    static TABLES: OnceLock<Mutex<HashMap<TypeId, usize>>> = OnceLock::new();
    let map = TABLES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let key = TypeId::of::<B>();
    if let Some(&addr) = guard.get(&key) {
        return addr as *const HikariWebViewAbiV1;
    }
    let backend = B::default();
    let name = backend.name();
    let table = Box::new(HikariWebViewAbiV1 {
        magic: HIKARI_WEBVIEW_ABI_MAGIC,
        abi_version: HIKARI_WEBVIEW_ABI_VERSION,
        struct_size: size_of::<HikariWebViewAbiV1>() as u32,
        uses_https_scheme: u8::from(backend.uses_https_scheme()),
        _reserved: [0; 3],
        backend_name: HikariSlice::from_str(name),
        create_child: Some(create_child_trampoline::<B>),
        destroy_child: Some(destroy_child_trampoline),
        set_bounds: Some(set_bounds_trampoline),
        set_visible: Some(set_visible_trampoline),
        park_offscreen: Some(park_offscreen_trampoline),
        evaluate_script: Some(evaluate_script_trampoline),
        load_url: Some(load_url_trampoline),
        focus: Some(focus_trampoline),
        focus_parent: Some(focus_parent_trampoline),
        capture_snapshot: Some(capture_snapshot_trampoline),
        close: Some(close_trampoline),
        pump_events: Some(pump_events_trampoline::<B>),
        cut_out: Some(cut_out_trampoline),
        set_scale: Some(set_scale_trampoline),
        finish_text_menu: Some(finish_text_menu_trampoline),
    });
    let ptr = Box::into_raw(table) as *const HikariWebViewAbiV1;
    guard.insert(key, ptr as usize);
    ptr
}
