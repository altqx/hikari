#![forbid(unsafe_code)]

mod page_plugin;
mod view;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{App, BorrowAppContext as _, Global, Img, Pixels, RenderImage, Window};
use hikari_dock::DockPlacement;
use hikari_plugin_protocol::{PanelArea, PluginApiBridge, WebViewPanelSpec};
use hikari_shell::PanelRegistrationStore;
use hikari_theme::{Colour, IconBridge, ResolvedTheme, plugin_icon_role};
use hikari_webview_core::{
    DisplaySupport, LoadedPanelsLedger, ThemeTokens, WebViewBackend, WebViewSnapshot,
};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

pub use page_plugin::{
    PageAnswer, PagePlugin, PagePluginHandle, follow_page_plugins, post_to_page,
};
pub use view::{WebViewPanelRegistration, WebViewPanelView};

pub struct WebViewRuntime {
    pub backend: Arc<dyn WebViewBackend>,
    pub bridge: Arc<dyn PluginApiBridge>,
    pub ledger: Arc<Mutex<LoadedPanelsLedger>>,
    pub support_override: Option<DisplaySupport>,
    pub data_folder: PathBuf,
}

impl Global for WebViewRuntime {}

impl WebViewRuntime {
    pub fn new(
        backend: Arc<dyn WebViewBackend>,
        bridge: Arc<dyn PluginApiBridge>,
        ledger_path: PathBuf,
        data_folder: PathBuf,
    ) -> (Self, Option<String>) {
        let (ledger, warning) = LoadedPanelsLedger::open(ledger_path);
        (
            Self {
                backend,
                bridge,
                ledger: Arc::new(Mutex::new(ledger)),
                support_override: None,
                data_folder,
            },
            warning,
        )
    }

    pub fn with_support_override(mut self, support: DisplaySupport) -> Self {
        self.support_override = Some(support);
        self
    }

    pub fn clear_loaded_on_clean_close(&self) -> Result<(), String> {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear_on_clean_close()
    }
}

/// Installs [`WebViewRuntime`] as a GPUI global on `cx`, returning any ledger save warning.
pub fn install_webview_runtime(
    backend: Arc<dyn WebViewBackend>,
    bridge: Arc<dyn PluginApiBridge>,
    ledger_path: PathBuf,
    data_folder: PathBuf,
    cx: &mut App,
) -> Option<String> {
    let (runtime, warning) = WebViewRuntime::new(backend, bridge, ledger_path, data_folder);
    cx.set_global(runtime);
    warning
}

pub fn register_webview_panel(spec: WebViewPanelSpec, cx: &mut App) {
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(WebViewPanelRegistration::new(spec));
        });
    }
}

pub fn panel_placement(area: PanelArea) -> DockPlacement {
    match area {
        PanelArea::Left => DockPlacement::Left,
        PanelArea::Right => DockPlacement::Right,
        PanelArea::Bottom => DockPlacement::Bottom,
        PanelArea::Top | PanelArea::Center | PanelArea::Floating => DockPlacement::Right,
    }
}

pub fn colour_hex(colour: Colour) -> String {
    format!("#{:02x}{:02x}{:02x}", colour.r(), colour.g(), colour.b())
}

pub fn theme_tokens_from_resolved(resolved: &ResolvedTheme) -> ThemeTokens {
    let roles = resolved.roles;
    ThemeTokens {
        dark: resolved.theme_type.is_dark(),
        background: colour_hex(roles.background()),
        surface: colour_hex(roles.panel()),
        text: colour_hex(roles.text()),
        muted: colour_hex(roles.muted()),
        accent: colour_hex(roles.accent()),
        border: colour_hex(roles.line()),
        field: colour_hex(roles.field()),
        warning: colour_hex(roles.warning()),
        danger: colour_hex(roles.danger()),
    }
}

pub fn snapshot_to_render_image(snapshot: WebViewSnapshot) -> Option<Arc<RenderImage>> {
    let buffer = RgbaImage::from_raw(snapshot.width, snapshot.height, snapshot.bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])))
}

/// Resolves a panel's optional icon through [`IconBridge`]; unknown icon names return `None`
/// without drawing anything or emitting any warning.
pub fn resolve_panel_icon(
    plugin_id: &str,
    icon: Option<&str>,
    logical_size: Pixels,
    resolved: &ResolvedTheme,
    rtl: bool,
    window: &Window,
    cx: &App,
) -> Option<Img> {
    let raw = icon?.trim();
    if raw.is_empty() {
        return None;
    }
    let role = plugin_icon_role(plugin_id, raw);
    let bridge = IconBridge::try_global(cx)?;
    bridge.icon_element(
        &role,
        logical_size,
        resolved.roles.text(),
        resolved.roles.accent(),
        rtl,
        window,
    )
}
