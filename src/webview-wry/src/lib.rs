//! GPUI-free L1 `wry 0.58` backend implementing `hikari_webview_core::WebViewBackend`.

#[cfg(target_os = "windows")]
mod engine;
mod failure;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod keyboard;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod page_window;
mod snapshot;
mod text_menu;

#[cfg(target_os = "linux")]
use hikari_webview_core::LIMITS_MISSING_ERROR;
use hikari_webview_core::{
    AllowedNavigation, LimitsProof, LogicalRect, PLUGIN_SCHEME, PageTextCommand, ProtocolResponse,
    SnapshotDone, WebViewBackend, WebViewCallbacks, WebViewCreateConfig, WebViewHandle,
    allow_new_window, serve_plugin_request,
};
use http::Response;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::borrow::Cow;
use std::sync::LazyLock;
use wry::{NewWindowResponse, PermissionResponse, Rect, WebContext, WebView, WebViewBuilder};

static LIMITS: LazyLock<LimitsProof> = LazyLock::new(LimitsProof::default);
const DISCARD_HOST: &str = "127.0.0.1";
const DISCARD_PORT: &str = "9";

#[cfg(target_os = "linux")]
struct XlibParentHandle(std::ffi::c_ulong);

#[cfg(target_os = "linux")]
impl HasWindowHandle for XlibParentHandle {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let handle = raw_window_handle::XlibWindowHandle::new(self.0);
        // SAFETY: `self.0` is the live X11 window XID borrowed from the host window.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle.into()) })
    }
}

#[cfg(target_os = "windows")]
struct Win32ParentHandle(std::num::NonZeroIsize);

#[cfg(target_os = "windows")]
impl HasWindowHandle for Win32ParentHandle {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let handle = raw_window_handle::Win32WindowHandle::new(self.0);
        // SAFETY: `self.0` is the live Win32 HWND borrowed from the host window.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle.into()) })
    }
}

/// Native `wry 0.58` backend (WebKitGTK on Linux X11, WebView2 on Windows).
#[derive(Debug, Default, Clone, Copy)]
pub struct WryWebViewBackend;

impl WebViewBackend for WryWebViewBackend {
    fn name(&self) -> &'static str {
        "wry"
    }

    fn uses_https_scheme(&self) -> bool {
        cfg!(target_os = "windows")
    }

    #[cfg(target_os = "windows")]
    fn begin_start(
        &self,
        data_folder: &std::path::Path,
    ) -> Option<Box<dyn hikari_webview_core::WebViewStart>> {
        Some(Box::new(engine::Start::begin(data_folder)))
    }

    fn create_child(
        &self,
        parent: RawWindowHandle,
        config: WebViewCreateConfig,
        callbacks: WebViewCallbacks,
    ) -> Result<Box<dyn WebViewHandle>, String> {
        let plugin_id = config.spec.plugin_id.clone();
        let plugin_root = config.spec.plugin_root.clone();
        let navigation = AllowedNavigation::new(&plugin_id, &config.initial_url);
        let on_ipc = callbacks.on_ipc;
        let on_failure = std::sync::Arc::clone(&on_ipc);
        let on_blocked_nav = callbacks.on_blocked_navigation;
        let on_blocked_popup = callbacks.on_blocked_popup;
        let on_text_menu = callbacks.on_text_menu;

        #[cfg(target_os = "linux")]
        gtk::init().map_err(|e| format!("gtk::init failed: {e}"))?;
        let mut context = std::fs::create_dir_all(&config.data_folder)
            .and_then(|()| std::path::absolute(&config.data_folder))
            .map(|folder| WebContext::new(Some(folder)))
            .map_err(|e| format!("the web view's data folder: {e}"))?;
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(to_wry_rect(config.initial_bounds, 1.0))
            .with_visible(true)
            .with_focused(false)
            .with_custom_protocol(PLUGIN_SCHEME.to_string(), move |_id, req| {
                let resp = serve_plugin_request(
                    &plugin_id,
                    &plugin_root,
                    req.uri().host(),
                    req.uri().path(),
                );
                to_http_response(resp)
            })
            .with_initialization_script(config.init_script)
            .with_navigation_handler(move |target| {
                let allowed = navigation.allows(&target);
                if !allowed {
                    on_blocked_nav(target);
                }
                allowed
            })
            .with_new_window_req_handler(move |target, _features| {
                let allowed = allow_new_window(&target);
                if !allowed {
                    on_blocked_popup(target);
                    NewWindowResponse::Deny
                } else {
                    NewWindowResponse::Allow
                }
            })
            .with_devtools(cfg!(debug_assertions))
            .with_permission_handler(|_kind| PermissionResponse::Deny)
            .with_download_started_handler(|_url, _path| false)
            .with_ipc_handler(move |req| {
                on_ipc(req.body().clone());
            })
            .with_url(&config.initial_url);

        #[cfg(target_os = "windows")]
        let engine = engine::running();
        #[cfg(target_os = "windows")]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            let builder = builder
                .with_https_scheme(config.https_scheme)
                .with_additional_browser_args(windows_browser_args())
                .with_browser_accelerator_keys(false);
            match engine.as_ref().and_then(|engine| engine.environment()) {
                Some(environment) => builder.with_environment(environment),
                None => builder,
            }
        };

        #[cfg(target_os = "linux")]
        let (webview, page_window) = {
            let xid = match parent {
                RawWindowHandle::Xcb(h) => h.window.get() as std::ffi::c_ulong,
                RawWindowHandle::Xlib(h) => h.window,
                other => return Err(format!("expected X11 handle, got {other:?}")),
            };
            let parent_handle = XlibParentHandle(xid);
            let webview = builder
                .with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
                    host: DISCARD_HOST.to_owned(),
                    port: DISCARD_PORT.to_owned(),
                }))
                .build_as_child(&parent_handle)
                .map_err(|e| format!("wry build_as_child failed: {e}"))?;
            apply_webkit_limits(&webview)?;
            failure::report(&webview, on_failure);
            let page_window = {
                use wry::WebViewExtUnix as _;
                text_menu::install(&webview.webview(), on_text_menu);
                let app = u32::try_from(xid).map_err(|e| e.to_string())?;
                page_window::PageWindow::of(&webview.webview(), app).map_err(|e| e.to_string())?
            };
            (webview, page_window)
        };

        #[cfg(target_os = "windows")]
        let (webview, page_window, asked_menu) = {
            let hwnd = match parent {
                RawWindowHandle::Win32(h) => h.hwnd,
                other => return Err(format!("expected Win32 handle, got {other:?}")),
            };
            let parent_handle = Win32ParentHandle(hwnd);
            let webview = builder.build_as_child(&parent_handle).map_err(|e| {
                engine::forget();
                engine::pass_on_quit(&e);
                format!("wry build_as_child failed: {e}")
            })?;
            if let Some(engine) = &engine {
                engine.close_spare_view();
            }
            let asked_menu = text_menu::install(&webview, on_text_menu)?;
            failure::report(&webview, on_failure)?;
            let app = windows::Win32::Foundation::HWND(hwnd.get() as _);
            let page_window =
                page_window::PageWindow::of(&webview, app).map_err(|e| e.to_string())?;
            (webview, page_window, asked_menu)
        };

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let webview = {
            let _ = (parent, builder, on_failure, on_text_menu);
            return Err("wry child web views are only supported on Linux X11 and Windows".into());
        };

        Ok(Box::new(WryWebViewHandle {
            webview: Some(webview),
            last_bounds: config.initial_bounds,
            zoom: 1.0,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            page_window,
            #[cfg(target_os = "windows")]
            asked_menu,
            #[cfg(target_os = "windows")]
            _engine: engine,
        }))
    }

    fn limits_proof(&self) -> &LimitsProof {
        &LIMITS
    }

    fn pump_events(&self) {
        #[cfg(target_os = "linux")]
        {
            if gtk::is_initialized() {
                while gtk::events_pending() {
                    gtk::main_iteration_do(false);
                }
                page_window::follow_focus();
            }
        }
        #[cfg(target_os = "windows")]
        page_window::follow_focus();
    }
}

#[cfg(target_os = "linux")]
fn apply_webkit_limits(webview: &WebView) -> Result<(), String> {
    use webkit2gtk::{SettingsExt as _, WebViewExt as _};
    use wry::WebViewExtUnix as _;

    let view = webview.webview();
    // wry skips the proxy without an error when the view has no data manager.
    if view.website_data_manager().is_none() {
        return Err(LIMITS_MISSING_ERROR.to_owned());
    }
    let settings = view
        .settings()
        .ok_or_else(|| LIMITS_MISSING_ERROR.to_owned())?;
    settings.set_enable_webrtc(false);
    settings.set_enable_media_stream(false);
    settings.set_enable_dns_prefetching(false);
    Ok(())
}

/// Replaces wry's own arguments, so its `--disable-features` list is repeated here.
/// Without a network, WebRTC gathers nothing and never ends unless loopback counts as one.
#[cfg(target_os = "windows")]
fn windows_browser_args() -> String {
    [
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        &format!("--proxy-server=http://{DISCARD_HOST}:{DISCARD_PORT}"),
        "--proxy-bypass-list=<-loopback>",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--allow-loopback-in-peer-connection",
    ]
    .join(" ")
}

struct WryWebViewHandle {
    webview: Option<WebView>,
    last_bounds: LogicalRect,
    /// How much larger the app draws than the web view would.
    zoom: f64,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    page_window: std::rc::Rc<page_window::PageWindow>,
    #[cfg(target_os = "windows")]
    asked_menu: std::rc::Rc<std::cell::RefCell<Option<text_menu::AskedMenu>>>,
    #[cfg(target_os = "windows")]
    _engine: Option<std::rc::Rc<engine::Engine>>,
}

impl WryWebViewHandle {
    fn inner(&self) -> Result<&WebView, String> {
        self.webview
            .as_ref()
            .ok_or_else(|| "web view already closed".to_string())
    }
}

impl WebViewHandle for WryWebViewHandle {
    fn set_bounds(&mut self, rect: LogicalRect) -> Result<(), String> {
        self.last_bounds = rect;
        self.inner()?
            .set_bounds(to_wry_rect(rect, self.zoom))
            .map_err(|e| e.to_string())
    }

    fn set_visible(&mut self, visible: bool) -> Result<(), String> {
        self.inner()?
            .set_visible(visible)
            .map_err(|e| e.to_string())
    }

    fn park_offscreen(&mut self, rect: LogicalRect) -> Result<(), String> {
        self.inner()?
            .set_bounds(to_wry_rect(rect.parked_offscreen(), self.zoom))
            .map_err(|e| e.to_string())
    }

    fn set_scale(&mut self, scale: f32) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::WidgetExt as _;
            use wry::WebViewExtUnix as _;

            let webview = self.inner()?;
            let zoom = f64::from(scale) / f64::from(webview.webview().scale_factor());
            webview.zoom(zoom).map_err(|e| e.to_string())?;
            self.zoom = zoom;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = scale;
        Ok(())
    }

    fn cut_out(&mut self, places: &[LogicalRect]) -> Result<(), String> {
        let webview = self.inner()?;
        let page_width = self.last_bounds.width;
        #[cfg(target_os = "linux")]
        {
            let _ = webview;
            self.page_window
                .cut_out(places, page_width)
                .map_err(|e| e.to_string())
        }
        #[cfg(target_os = "windows")]
        {
            page_window::cut_out(webview, places, page_width).map_err(|e| e.to_string())
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (webview, places, page_width);
            Ok(())
        }
    }

    fn evaluate_script(&self, js: &str) -> Result<(), String> {
        self.inner()?.evaluate_script(js).map_err(|e| e.to_string())
    }

    fn load_url(&self, url: &str) -> Result<(), String> {
        self.inner()?.load_url(url).map_err(|e| e.to_string())
    }

    fn focus(&self) -> Result<(), String> {
        self.inner()?.focus().map_err(|e| e.to_string())?;
        #[cfg(target_os = "linux")]
        self.page_window
            .give_keyboard_to_page()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn focus_parent(&self) -> Result<(), String> {
        self.inner()?;
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        self.page_window
            .give_keyboard_to_app()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn finish_text_menu(&self, chosen: Option<PageTextCommand>) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Some(command) = chosen {
            use wry::WebViewExtUnix as _;
            text_menu::run(&self.inner()?.webview(), command);
        }
        #[cfg(target_os = "windows")]
        text_menu::finish(&self.asked_menu, chosen).map_err(|e| e.to_string())?;
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let _ = chosen;
        Ok(())
    }

    fn capture_snapshot(&self, scale_factor: f32, done: SnapshotDone) {
        let Ok(wv) = self.inner() else {
            done(None, 0);
            return;
        };
        #[cfg(target_os = "linux")]
        {
            let w = (self.last_bounds.width * scale_factor).round() as i32;
            let h = (self.last_bounds.height * scale_factor).round() as i32;
            snapshot::capture_webkitgtk_snapshot(wv, w, h, done);
        }
        #[cfg(target_os = "windows")]
        {
            let _ = scale_factor;
            snapshot::capture_webview2_snapshot(wv, done);
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (wv, scale_factor);
            done(None, 0);
        }
    }

    fn close(&mut self) {
        self.webview = None;
        // GTK ends the app if it touches its window after the app's window took that with it.
        #[cfg(target_os = "linux")]
        if let Some(display) = gtk::gdk::Display::default() {
            display.sync();
        }
    }
}

impl Drop for WryWebViewHandle {
    fn drop(&mut self) {
        self.close();
    }
}

fn to_wry_rect(bounds: LogicalRect, zoom: f64) -> Rect {
    let [x, y] = [bounds.x, bounds.y].map(|start| f64::from(start) * zoom);
    let [width, height] =
        [bounds.width, bounds.height].map(|length| f64::from(length.max(1.0)) * zoom);
    Rect {
        position: dpi::LogicalPosition::new(x, y).into(),
        size: dpi::LogicalSize::new(width, height).into(),
    }
}

fn to_http_response(resp: ProtocolResponse) -> Response<Cow<'static, [u8]>> {
    let mut builder = Response::builder()
        .status(resp.status)
        .header(http::header::CONTENT_TYPE, resp.content_type)
        .header(http::header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if let Some(csp) = resp.csp {
        builder = builder.header(http::header::CONTENT_SECURITY_POLICY, csp);
    }
    builder
        .body(Cow::Owned(resp.body))
        .expect("protocol response builds")
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_webview_core::serve_plugin_request;

    #[test]
    fn maps_protocol_response_with_csp_and_nosniff() {
        let base = std::env::temp_dir().join(format!("hikari-wry-resp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("panel.html"), b"<p>ok</p>").unwrap();

        let proto = serve_plugin_request("demo", &base, Some("demo"), "/panel.html");
        let http_resp = to_http_response(proto);
        assert_eq!(http_resp.status(), 200);
        assert_eq!(
            http_resp
                .headers()
                .get(http::header::X_CONTENT_TYPE_OPTIONS)
                .unwrap(),
            "nosniff"
        );
        assert!(
            http_resp
                .headers()
                .get(http::header::CONTENT_SECURITY_POLICY)
                .is_some()
        );
        assert_eq!(http_resp.body().as_ref(), b"<p>ok</p>");

        let _ = std::fs::remove_dir_all(&base);
    }
}
