use std::any::Any;
use std::rc::Rc;

use gpui::{AnyView, App, Global, WeakEntity, WindowId};
use hikari_plugin_protocol::{PluginRpcError, WebViewPanelSpec};
use serde_json::Value;

use crate::WebViewPanelView;

pub type PageAnswer = Box<dyn FnOnce(Result<Value, PluginRpcError>, &mut App)>;

/// What a web view panel needs of its plugin. `hikari-app` connects it to the plugins' runtime.
pub trait PagePlugin {
    /// Counts the panel as shown for as long as the returned value lives.
    fn panel_shown(&self, panel: &WebViewPanelSpec, cx: &mut App) -> Box<dyn Any>;

    /// What the panel shows instead of its page while its plugin doesn't run.
    fn stand_in(&self, panel: &WebViewPanelSpec, window: WindowId, cx: &mut App)
    -> Option<AnyView>;

    /// The panel as its plugin brings it now; `None` once the plugin no longer does.
    fn current(&self, dock_id: &str, cx: &App) -> Option<WebViewPanelSpec>;

    fn settings(&self, plugin: &str, cx: &App) -> Value;

    /// Runs an operation of the Hikari API as the plugin.
    fn call(&self, plugin: &str, operation: &str, params: Value, answer: PageAnswer, cx: &mut App);

    /// Gives the plugin's code what the page sent it.
    fn send(&self, panel: &WebViewPanelSpec, data: Value, cx: &mut App);

    fn set_setting(
        &self,
        plugin: &str,
        setting: &str,
        value: Value,
        cx: &mut App,
    ) -> Result<(), PluginRpcError>;
}

pub struct PagePluginHandle(pub Rc<dyn PagePlugin>);

impl Global for PagePluginHandle {}

pub(crate) fn page_plugin(cx: &App) -> Option<Rc<dyn PagePlugin>> {
    cx.try_global::<PagePluginHandle>()
        .map(|handle| Rc::clone(&handle.0))
}

#[derive(Default)]
struct OpenPanels(Vec<WeakEntity<WebViewPanelView>>);

impl Global for OpenPanels {}

pub(crate) fn note_panel(panel: WeakEntity<WebViewPanelView>, cx: &mut App) {
    let open = &mut cx.default_global::<OpenPanels>().0;
    open.retain(|known| known.upgrade().is_some());
    open.push(panel);
}

fn open_panels(cx: &mut App) -> Vec<WeakEntity<WebViewPanelView>> {
    cx.default_global::<OpenPanels>().0.clone()
}

/// Gives the page of the panel `dock_id` a message; false when no page of it is loaded.
pub fn post_to_page(dock_id: &str, data: &Value, cx: &mut App) -> bool {
    let mut loaded = false;
    for panel in open_panels(cx) {
        let took = panel.update(cx, |panel, _| panel.take_post(dock_id, data));
        loaded |= took.unwrap_or(false);
    }
    loaded
}

/// Has every open panel take over what changed about its plugin: whether it runs, its version and its settings.
pub fn follow_page_plugins(cx: &mut App) {
    for panel in open_panels(cx) {
        let _ = panel.update(cx, |panel, cx| panel.follow_plugin(cx));
    }
}
