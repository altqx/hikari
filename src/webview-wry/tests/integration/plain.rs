use hikari_webview_core::{
    LimitsProof, LogicalRect, PLUGIN_SCHEME, PageTextCommand, SnapshotDone, WebViewBackend,
    WebViewCallbacks, WebViewCreateConfig, WebViewHandle, serve_plugin_request,
};
use raw_window_handle::{RawWindowHandle, WindowHandle};
use std::borrow::Cow;
use wry::{WebContext, WebView, WebViewBuilder};

/// Opens a panel's page as wry does by default.
#[derive(Default)]
pub struct PlainBackend {
    limits: LimitsProof,
}

struct PlainView {
    _view: WebView,
    _context: WebContext,
}

impl WebViewBackend for PlainBackend {
    fn name(&self) -> &'static str {
        "plain"
    }

    fn uses_https_scheme(&self) -> bool {
        cfg!(target_os = "windows")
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
        #[cfg(target_os = "linux")]
        gtk::init().map_err(|e| e.to_string())?;
        // SAFETY: the test's window stays open until the process ends.
        let parent = unsafe { WindowHandle::borrow_raw(parent) };
        let data = std::env::temp_dir().join(format!("hikari-plain-view-{}", std::process::id()));
        let mut context = WebContext::new(Some(data));
        let spec = config.spec;
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_custom_protocol(PLUGIN_SCHEME.to_owned(), move |_id, request| {
                let uri = request.uri();
                let file = serve_plugin_request(
                    &spec.plugin_id,
                    &spec.plugin_root,
                    uri.host(),
                    uri.path(),
                );
                http::Response::builder()
                    .status(file.status)
                    .header(http::header::CONTENT_TYPE, file.content_type)
                    .header(
                        http::header::CONTENT_SECURITY_POLICY,
                        file.csp.unwrap_or_default(),
                    )
                    .body(Cow::Owned(file.body))
                    .unwrap()
            })
            .with_ipc_handler(move |request| (callbacks.on_ipc)(request.body().clone()))
            .with_url(&config.initial_url);
        #[cfg(target_os = "windows")]
        let builder = {
            use wry::WebViewBuilderExtWindows as _;
            builder.with_https_scheme(config.https_scheme)
        };
        let view = builder.build_as_child(&parent).map_err(|e| e.to_string())?;
        Ok(Box::new(PlainView {
            _view: view,
            _context: context,
        }))
    }

    fn pump_events(&self) {
        #[cfg(target_os = "linux")]
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
    }
}

impl WebViewHandle for PlainView {
    fn set_bounds(&mut self, _rect: LogicalRect) -> Result<(), String> {
        Ok(())
    }

    fn set_visible(&mut self, _visible: bool) -> Result<(), String> {
        Ok(())
    }

    fn park_offscreen(&mut self, _rect: LogicalRect) -> Result<(), String> {
        Ok(())
    }

    fn set_scale(&mut self, _scale: f32) -> Result<(), String> {
        Ok(())
    }

    fn cut_out(&mut self, _places: &[LogicalRect]) -> Result<(), String> {
        Ok(())
    }

    fn evaluate_script(&self, _js: &str) -> Result<(), String> {
        Ok(())
    }

    fn load_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }

    fn focus(&self) -> Result<(), String> {
        Ok(())
    }

    fn focus_parent(&self) -> Result<(), String> {
        Ok(())
    }

    fn finish_text_menu(&self, _chosen: Option<PageTextCommand>) -> Result<(), String> {
        Ok(())
    }

    fn capture_snapshot(&self, _scale_factor: f32, done: SnapshotDone) {
        done(None, 0);
    }

    fn close(&mut self) {}
}
