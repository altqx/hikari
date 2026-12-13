//! Exports `hikari_webview_abi_v1` from `libhikari_webview.so` on Linux when built with `--features wry`.

#[cfg(all(target_os = "linux", feature = "wry"))]
#[unsafe(no_mangle)]
pub extern "C" fn hikari_webview_abi_v1() -> *const hikari_webview_addon_sys::HikariWebViewAbiV1 {
    hikari_webview_addon_sys::export_backend_v1::<hikari_webview_wry::WryWebViewBackend>()
}
