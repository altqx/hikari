#![cfg(target_os = "linux")]

use hikari_plugin_protocol::{PanelArea, TrustTier, WebViewPanelSpec};
use hikari_webview_addon_sys::{AddonLoadError, DynamicWebViewBackend, HIKARI_WEBVIEW_ABI_VERSION};
use hikari_webview_core::{LogicalRect, WebViewBackend, WebViewCallbacks, WebViewCreateConfig};
use raw_window_handle::{RawWindowHandle, XcbWindowHandle};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;

fn compile_cdylib(dir: &Path, name: &str, source: &str) -> PathBuf {
    let rs = dir.join(format!("{name}.rs"));
    let so = dir.join(format!("lib{name}.so"));
    std::fs::write(&rs, source).expect("write mock addon source");
    let status = Command::new("rustc")
        .args([
            "--edition=2024",
            "--crate-type=cdylib",
            "-o",
            so.to_str().unwrap(),
            rs.to_str().unwrap(),
        ])
        .status()
        .expect("invoke rustc");
    assert!(status.success(), "rustc failed compiling {name}");
    so
}

#[test]
fn dlopen_rejects_missing_symbol_bad_magic_and_bad_version() {
    let dir = std::env::temp_dir().join(format!("hikari-wv-addon-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let empty_so = compile_cdylib(&dir, "empty_addon", "");
    assert!(matches!(
        DynamicWebViewBackend::load_from_path(&empty_so),
        Err(AddonLoadError::MissingEntrySymbol(_))
    ));

    let bad_magic_so = compile_cdylib(
        &dir,
        "bad_magic_addon",
        r#"
#[repr(C)]
pub struct Header { magic: u32, ver: u32, size: u32 }
static HEADER: Header = Header { magic: 0x11223344, ver: 1, size: 128 };
#[unsafe(no_mangle)]
pub extern "C" fn hikari_webview_abi_v1() -> *const Header { &HEADER }
"#,
    );
    assert_eq!(
        DynamicWebViewBackend::load_from_path(&bad_magic_so).err(),
        Some(AddonLoadError::BadMagic { found: 0x1122_3344 })
    );

    let bad_ver_so = compile_cdylib(
        &dir,
        "bad_ver_addon",
        r#"
#[repr(C)]
pub struct Header { magic: u32, ver: u32, size: u32 }
static HEADER: Header = Header { magic: 0x484B_5756, ver: 7, size: 128 };
#[unsafe(no_mangle)]
pub extern "C" fn hikari_webview_abi_v1() -> *const Header { &HEADER }
"#,
    );
    assert_eq!(
        DynamicWebViewBackend::load_from_path(&bad_ver_so).err(),
        Some(AddonLoadError::UnsupportedAbiVersion {
            expected: HIKARI_WEBVIEW_ABI_VERSION,
            found: 7,
        })
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dlopen_loads_valid_cdylib_and_round_trips_c_abi() {
    let dir = std::env::temp_dir().join(format!("hikari-wv-addon-ok-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let ok_so = compile_cdylib(
        &dir,
        "mock_webview_addon",
        r#"
use std::ffi::c_void;
use std::mem::size_of;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariSlice { ptr: *const u8, len: usize }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariRect { x: f32, y: f32, width: f32, height: f32 }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariCreateConfigV1 {
    parent_xid: u64,
    plugin_id: HikariSlice,
    plugin_root: HikariSlice,
    init_script: HikariSlice,
    initial_url: HikariSlice,
    initial_bounds: HikariRect,
    https_scheme: u8,
    _reserved: [u8; 7],
    data_folder: HikariSlice,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariErrSink {
    ctx: *mut c_void,
    write: Option<extern "C" fn(*mut c_void, *const u8, usize)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariCallbacksV1 {
    ctx: *mut c_void,
    on_ipc: Option<extern "C" fn(*mut c_void, *const u8, usize)>,
    on_blocked_navigation: Option<extern "C" fn(*mut c_void, *const u8, usize)>,
    on_blocked_popup: Option<extern "C" fn(*mut c_void, *const u8, usize)>,
    drop_ctx: Option<extern "C" fn(*mut c_void)>,
    on_text_menu: Option<extern "C" fn(*mut c_void, HikariTextMenu)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariTextMenu {
    at: [f32; 2],
    can: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariSnapshotSink {
    ctx: *mut c_void,
    on_done: Option<extern "C" fn(*mut c_void, u8, u32, u32, *const u8, usize, u64)>,
    drop_ctx: Option<extern "C" fn(*mut c_void)>,
}

#[repr(C)]
pub struct HikariWebViewAbiV1 {
    magic: u32,
    abi_version: u32,
    struct_size: u32,
    uses_https_scheme: u8,
    _reserved: [u8; 3],
    backend_name: HikariSlice,
    create_child: Option<unsafe extern "C" fn(*const HikariCreateConfigV1, *const HikariCallbacksV1, HikariErrSink) -> *mut c_void>,
    destroy_child: Option<unsafe extern "C" fn(*mut c_void)>,
    set_bounds: Option<unsafe extern "C" fn(*mut c_void, HikariRect, HikariErrSink) -> u8>,
    set_visible: Option<unsafe extern "C" fn(*mut c_void, u8, HikariErrSink) -> u8>,
    park_offscreen: Option<unsafe extern "C" fn(*mut c_void, HikariRect, HikariErrSink) -> u8>,
    evaluate_script: Option<unsafe extern "C" fn(*mut c_void, HikariSlice, HikariErrSink) -> u8>,
    load_url: Option<unsafe extern "C" fn(*mut c_void, HikariSlice, HikariErrSink) -> u8>,
    focus: Option<unsafe extern "C" fn(*mut c_void, HikariErrSink) -> u8>,
    focus_parent: Option<unsafe extern "C" fn(*mut c_void, HikariErrSink) -> u8>,
    capture_snapshot: Option<unsafe extern "C" fn(*mut c_void, f32, HikariSnapshotSink)>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
    pump_events: Option<unsafe extern "C" fn()>,
    cut_out: Option<unsafe extern "C" fn(*mut c_void, *const HikariRect, usize, HikariErrSink) -> u8>,
    set_scale: Option<unsafe extern "C" fn(*mut c_void, f32, HikariErrSink) -> u8>,
    finish_text_menu: Option<unsafe extern "C" fn(*mut c_void, u32, HikariErrSink) -> u8>,
}
unsafe impl Sync for HikariWebViewAbiV1 {}

struct Child { cbs: HikariCallbacksV1 }

unsafe extern "C" fn create_child(_cfg: *const HikariCreateConfigV1, cbs: *const HikariCallbacksV1, _err: HikariErrSink) -> *mut c_void {
    Box::into_raw(Box::new(Child { cbs: unsafe { *cbs } })).cast()
}
unsafe extern "C" fn destroy_child(h: *mut c_void) {
    let child = unsafe { Box::from_raw(h.cast::<Child>()) };
    if let Some(d) = child.cbs.drop_ctx { d(child.cbs.ctx); }
}
unsafe extern "C" fn set_bounds(_h: *mut c_void, _r: HikariRect, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn set_visible(_h: *mut c_void, _v: u8, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn park_offscreen(_h: *mut c_void, _r: HikariRect, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn eval_js(_h: *mut c_void, js: HikariSlice, err: HikariErrSink) -> u8 {
    let bytes = if js.len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(js.ptr, js.len) } };
    if bytes == b"ok()" {
        1
    } else {
        if let Some(w) = err.write {
            let msg = b"mock-reject";
            w(err.ctx, msg.as_ptr(), msg.len());
        }
        0
    }
}
unsafe extern "C" fn load_url(_h: *mut c_void, _u: HikariSlice, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn focus(_h: *mut c_void, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn focus_parent(_h: *mut c_void, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn capture_snapshot(_h: *mut c_void, _s: f32, sink: HikariSnapshotSink) {
    if let Some(done) = sink.on_done {
        let px = [10u8, 20, 30, 255];
        done(sink.ctx, 1, 1, 1, px.as_ptr(), px.len(), 7);
    }
    if let Some(d) = sink.drop_ctx { d(sink.ctx); }
}
unsafe extern "C" fn close(_h: *mut c_void) {}
unsafe extern "C" fn pump_events() {}
unsafe extern "C" fn cut_out(_h: *mut c_void, _r: *const HikariRect, _n: usize, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn set_scale(_h: *mut c_void, _s: f32, _e: HikariErrSink) -> u8 { 1 }
unsafe extern "C" fn finish_text_menu(_h: *mut c_void, _c: u32, _e: HikariErrSink) -> u8 { 1 }

static NAME: &[u8] = b"wry";
static ABI: HikariWebViewAbiV1 = HikariWebViewAbiV1 {
    magic: 0x484B_5756,
    abi_version: 3,
    struct_size: size_of::<HikariWebViewAbiV1>() as u32,
    uses_https_scheme: 0,
    _reserved: [0; 3],
    backend_name: HikariSlice { ptr: NAME.as_ptr(), len: NAME.len() },
    create_child: Some(create_child),
    destroy_child: Some(destroy_child),
    set_bounds: Some(set_bounds),
    set_visible: Some(set_visible),
    park_offscreen: Some(park_offscreen),
    evaluate_script: Some(eval_js),
    load_url: Some(load_url),
    focus: Some(focus),
    focus_parent: Some(focus_parent),
    capture_snapshot: Some(capture_snapshot),
    close: Some(close),
    pump_events: Some(pump_events),
    cut_out: Some(cut_out),
    set_scale: Some(set_scale),
    finish_text_menu: Some(finish_text_menu),
};

#[unsafe(no_mangle)]
pub extern "C" fn hikari_webview_abi_v1() -> *const HikariWebViewAbiV1 { &ABI }
"#,
    );

    let backend = DynamicWebViewBackend::load_from_path(&ok_so).expect("load valid mock cdylib");
    assert_eq!(backend.addon_name(), "wry");
    assert_eq!(backend.name(), "wry-addon");
    assert!(!backend.uses_https_scheme());

    let spec = WebViewPanelSpec {
        plugin_id: "demo".to_owned(),
        panel_id: "main".to_owned(),
        dock_id: "plugin.demo.main".to_owned(),
        title: "Demo".to_owned(),
        icon: None,
        area: PanelArea::Right,
        minimum_size: (200, 100),
        entry: "index.html".to_owned(),
        plugin_root: PathBuf::from("/tmp/demo"),
        version: "0.1.0".to_owned(),
        trust: TrustTier::Unrestricted,
    };
    let cfg = WebViewCreateConfig {
        spec,
        init_script: String::new(),
        initial_url: "hikari-plugin://demo/index.html".to_owned(),
        initial_bounds: LogicalRect::new(0.0, 0.0, 200.0, 100.0),
        https_scheme: false,
        data_folder: PathBuf::from("/tmp/demo-data"),
    };
    let parent = RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(1).unwrap()));
    let mut handle = backend
        .create_child(parent, cfg, WebViewCallbacks::default())
        .expect("create_child over dlopen");
    handle
        .set_bounds(LogicalRect::new(0.0, 0.0, 300.0, 200.0))
        .unwrap();
    handle.evaluate_script("ok()").unwrap();
    assert_eq!(handle.evaluate_script("nope").unwrap_err(), "mock-reject");

    let (tx, rx) = std::sync::mpsc::channel();
    handle.capture_snapshot(
        1.0,
        Box::new(move |snap, us| {
            let _ = tx.send((snap, us));
        }),
    );
    let (snap, us) = rx.recv().unwrap();
    assert_eq!(us, 7);
    assert_eq!(snap.unwrap().bgra, vec![10, 20, 30, 255]);

    backend.pump_events();
    handle.close();
    drop(handle);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dlopen_loads_real_wry_cdylib_when_provided() {
    let Ok(path) = std::env::var("HIKARI_TEST_REAL_WEBVIEW_SO") else {
        return;
    };
    let backend = DynamicWebViewBackend::load_from_path(Path::new(&path))
        .expect("real libhikari_webview.so should pass ABI validation");
    assert_eq!(backend.addon_name(), "wry");
    assert_eq!(backend.name(), "wry-addon");
    assert!(!backend.uses_https_scheme());
    backend.pump_events();
}
