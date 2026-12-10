use crate::bridge::{InitPayload, IpcEnvelope, ThemeTokens, build_init_script, theme_push_script};
use crate::protocol::{
    PLUGIN_SCHEME, allow_navigation, allow_new_window, plugin_url, serve_plugin_request,
};
use gpui::{Bounds, Pixels, RenderImage, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use wry::{Rect, WebView, WebViewBuilder};

#[cfg(target_os = "linux")]
struct XlibParentHandle(std::ffi::c_ulong);

#[cfg(target_os = "linux")]
impl HasWindowHandle for XlibParentHandle {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let handle = raw_window_handle::XlibWindowHandle::new(self.0);
        // SAFETY: `self.0` is the live X11 window XID borrowed from GPUI's X11 window.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle.into()) })
    }
}

pub struct WebViewHost {
    webview: WebView,
    last_bounds: Option<Bounds<Pixels>>,
    visible: bool,
    park_offscreen: bool,
    pub blocked_navigations: Arc<AtomicUsize>,
    pub blocked_popups: Arc<AtomicUsize>,
    #[cfg(target_os = "linux")]
    pub parent_x_window: u32,
    #[cfg(target_os = "windows")]
    pub parent_hwnd: isize,
}

impl WebViewHost {
    pub fn create(
        window: &Window,
        plugin_id: String,
        plugin_root: PathBuf,
        initial_path: &str,
        init_payload: &InitPayload,
        ipc_tx: Sender<IpcEnvelope>,
        initial_bounds: Bounds<Pixels>,
    ) -> Result<Self, String> {
        let blocked_navigations = Arc::new(AtomicUsize::new(0));
        let blocked_popups = Arc::new(AtomicUsize::new(0));

        let nav_plugin = plugin_id.clone();
        let nav_counter = Arc::clone(&blocked_navigations);
        let popup_counter = Arc::clone(&blocked_popups);
        let proto_plugin = plugin_id.clone();
        let proto_root = plugin_root.clone();

        let rect = to_wry_rect(initial_bounds);
        let url = plugin_url(&plugin_id, initial_path);
        let init_js = build_init_script(init_payload);

        let builder = WebViewBuilder::new()
            .with_bounds(rect)
            .with_visible(true)
            .with_custom_protocol(PLUGIN_SCHEME.to_string(), move |_id, req| {
                serve_plugin_request(&proto_plugin, &proto_root, &req)
            })
            .with_initialization_script(init_js)
            .with_navigation_handler(move |target| {
                let allowed = allow_navigation(&nav_plugin, &target);
                if !allowed {
                    nav_counter.fetch_add(1, Ordering::Relaxed);
                }
                allowed
            })
            .with_new_window_req_handler(move |target, _features| {
                popup_counter.fetch_add(1, Ordering::Relaxed);
                allow_new_window(&target)
            })
            .with_ipc_handler(move |req| {
                if let Ok(env) = serde_json::from_str::<IpcEnvelope>(req.body()) {
                    let _ = ipc_tx.send(env);
                }
            })
            .with_url(&url);

        #[cfg(target_os = "windows")]
        let builder = {
            use wry::WebViewBuilderExtWindows;
            builder.with_https_scheme(true)
        };

        #[cfg(target_os = "linux")]
        let (webview, parent_x_window) = {
            gtk::init().map_err(|e| format!("gtk::init failed: {e}"))?;
            let raw = HasWindowHandle::window_handle(window)
                .map_err(|e| format!("window_handle failed: {e}"))?
                .as_raw();
            let xid = match raw {
                RawWindowHandle::Xcb(h) => h.window.get() as std::ffi::c_ulong,
                RawWindowHandle::Xlib(h) => h.window,
                other => return Err(format!("expected X11 handle, got {other:?}")),
            };
            let parent = XlibParentHandle(xid);
            let wv = builder
                .build_as_child(&parent)
                .map_err(|e| format!("wry build_as_child failed: {e}"))?;
            (wv, xid as u32)
        };

        #[cfg(target_os = "windows")]
        let (webview, parent_hwnd) = {
            let raw = HasWindowHandle::window_handle(window)
                .map_err(|e| format!("window_handle failed: {e}"))?
                .as_raw();
            let hwnd = match raw {
                RawWindowHandle::Win32(h) => h.hwnd.get(),
                other => return Err(format!("expected Win32 handle, got {other:?}")),
            };
            let wv = builder
                .build_as_child(window)
                .map_err(|e| format!("wry build_as_child failed: {e}"))?;
            (wv, hwnd)
        };

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let webview = builder
            .build_as_child(window)
            .map_err(|e| format!("wry build_as_child failed: {e}"))?;

        Ok(Self {
            webview,
            last_bounds: Some(initial_bounds),
            visible: true,
            park_offscreen: false,
            blocked_navigations,
            blocked_popups,
            #[cfg(target_os = "linux")]
            parent_x_window,
            #[cfg(target_os = "windows")]
            parent_hwnd,
        })
    }

    pub fn set_park_offscreen(&mut self, park: bool) {
        self.park_offscreen = park;
    }

    pub fn sync_bounds(&mut self, bounds: Bounds<Pixels>) {
        if self.last_bounds == Some(bounds) {
            return;
        }
        self.last_bounds = Some(bounds);
        if self.visible || !self.park_offscreen {
            let _ = self.webview.set_bounds(to_wry_rect(bounds));
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if self.park_offscreen {
            if visible {
                if let Some(bounds) = self.last_bounds {
                    let _ = self.webview.set_bounds(to_wry_rect(bounds));
                }
            } else {
                let size = self
                    .last_bounds
                    .map(|b| b.size)
                    .unwrap_or_else(|| gpui::size(gpui::px(360.0), gpui::px(480.0)));
                let _ = self.webview.set_bounds(to_wry_rect(Bounds {
                    origin: gpui::point(gpui::px(-20000.0), gpui::px(-20000.0)),
                    size,
                }));
            }
        } else {
            let _ = self.webview.set_visible(visible);
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn focus(&self) -> Result<(), String> {
        self.webview.focus().map_err(|e| e.to_string())
    }

    pub fn focus_parent(&self) -> Result<(), String> {
        self.webview.focus_parent().map_err(|e| e.to_string())
    }

    pub fn evaluate_script(&self, js: &str) {
        let _ = self.webview.evaluate_script(js);
    }

    pub fn push_theme(&self, theme: &ThemeTokens) {
        self.evaluate_script(&theme_push_script(theme));
    }

    pub fn load_plugin_path(&self, plugin_id: &str, path: &str) {
        let url = plugin_url(plugin_id, path);
        let _ = self.webview.load_url(&url);
    }

    pub fn capture_snapshot(
        &self,
        scale_factor: f32,
        done: impl FnOnce(Option<Arc<RenderImage>>, u64) + 'static,
    ) {
        let _ = scale_factor;
        #[cfg(target_os = "linux")]
        {
            let (w, h) = self
                .last_bounds
                .map(|b| {
                    (
                        (f32::from(b.size.width) * scale_factor).round() as i32,
                        (f32::from(b.size.height) * scale_factor).round() as i32,
                    )
                })
                .unwrap_or((360, 480));
            crate::snapshot::capture_webkitgtk_snapshot(&self.webview, w, h, done);
        }
        #[cfg(target_os = "windows")]
        {
            crate::snapshot::capture_webview2_snapshot(&self.webview, done);
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            done(None, 0);
        }
    }
}

fn to_wry_rect(bounds: Bounds<Pixels>) -> Rect {
    let x: f32 = bounds.origin.x.into();
    let y: f32 = bounds.origin.y.into();
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    Rect {
        position: dpi::LogicalPosition::new(f64::from(x), f64::from(y)).into(),
        size: dpi::LogicalSize::new(f64::from(w.max(1.0)), f64::from(h.max(1.0))).into(),
    }
}
