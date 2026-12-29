use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{AnyView, App, WindowId};
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::WebViewPanelSpec;
use hikari_plugin_protocol::rpc::{PluginApiBridge, PluginRpcError};
use hikari_plugin_protocol::wire::ServiceReply;
use hikari_plugins_ui::{
    PluginRuntimeGlobal, ShownMark, call_from_page, keep_plugin_setting, on_plugins_changed,
    panel_stand_in, plugin_name, send_page_message,
};
use hikari_shell::{I18nHandle, LogSeverity, active_shell_window, log_line, shell_window_of};
use hikari_webview_panel::{PageAnswer, PagePlugin, PagePluginHandle, follow_page_plugins};
use serde_json::Value;

use super::plugin_programs::page_settings;

/// Connects the pages of web view panels with their plugins.
pub(super) fn install(cx: &mut App) {
    cx.set_global(PagePluginHandle(Rc::new(AppPagePlugin)));
    if let Some(watch) = on_plugins_changed(cx, follow_page_plugins) {
        watch.detach();
    }
}

struct AppPagePlugin;

impl PagePlugin for AppPagePlugin {
    fn panel_shown(&self, panel: &WebViewPanelSpec, cx: &mut App) -> Box<dyn Any> {
        Box::new(ShownMark::new(&panel.dock_id, cx))
    }

    fn stand_in(
        &self,
        panel: &WebViewPanelSpec,
        window: WindowId,
        cx: &mut App,
    ) -> Option<AnyView> {
        let shell = shell_window_of(window, cx).unwrap_or_else(|| active_shell_window(cx));
        panel_stand_in(&panel.plugin_id, &panel.panel_id, &panel.title, shell, cx)
    }

    fn current(&self, dock_id: &str, cx: &App) -> Option<WebViewPanelSpec> {
        let runtime = cx.try_global::<PluginRuntimeGlobal>()?;
        runtime.with_state(|state| state.webview_panels.get(dock_id).cloned())
    }

    fn settings(&self, plugin: &str, cx: &App) -> Value {
        page_settings(plugin, cx)
    }

    fn call(&self, plugin: &str, operation: &str, params: Value, answer: PageAnswer, cx: &mut App) {
        let answer =
            Box::new(move |reply: &ServiceReply, cx: &mut App| answer(result_of(reply), cx));
        call_from_page(plugin, operation, params, answer, cx);
    }

    fn send(&self, panel: &WebViewPanelSpec, data: Value, cx: &mut App) {
        send_page_message(&panel.dock_id, data, cx);
    }

    fn set_setting(
        &self,
        plugin: &str,
        setting: &str,
        value: Value,
        cx: &mut App,
    ) -> Result<(), PluginRpcError> {
        keep_plugin_setting(plugin, setting, value, cx)
    }
}

fn result_of(reply: &ServiceReply) -> Result<Value, PluginRpcError> {
    match &reply.error {
        Some(error) => Err(error.clone()),
        None => reply
            .payload_json
            .as_deref()
            .map_or(Ok(Value::Null), serde_json::from_str)
            .map_err(|error| PluginRpcError::internal(error.to_string())),
    }
}

enum PanelTrouble {
    Failed { title: String, reason: String },
    Warned(String),
}

struct PanelLog(UnboundedSender<(String, PanelTrouble)>);

impl PanelLog {
    fn tell(&self, plugin: &str, trouble: PanelTrouble) {
        let _ = self.0.unbounded_send((plugin.to_owned(), trouble));
    }
}

impl PluginApiBridge for PanelLog {
    fn log_panel_failure(&self, plugin: &str, title: &str, reason: &str) {
        let (title, reason) = (title.to_owned(), reason.to_owned());
        self.tell(plugin, PanelTrouble::Failed { title, reason });
    }

    fn log_panel_warning(&self, plugin: &str, _: &str, message: &str) {
        self.tell(plugin, PanelTrouble::Warned(message.to_owned()));
    }
}

/// Writes what goes wrong in web view panels to the Log, under the plugin's name.
pub(crate) fn panel_log(cx: &mut App) -> Arc<dyn PluginApiBridge> {
    let (tell, mut heard) = unbounded::<(String, PanelTrouble)>();
    cx.spawn(async move |cx| {
        while let Some((plugin, trouble)) = heard.next().await {
            cx.update(|cx| log_trouble(&plugin, trouble, cx));
        }
    })
    .detach();
    Arc::new(PanelLog(tell))
}

fn log_trouble(plugin: &str, trouble: PanelTrouble, cx: &mut App) {
    let (severity, text) = match trouble {
        PanelTrouble::Warned(message) => (LogSeverity::Warning, message),
        PanelTrouble::Failed { title, reason } => {
            let mut args = FluentArgs::new();
            args.set("arg1", title);
            args.set("arg2", reason);
            let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
            let text = i18n.format("plugins-its-panel-couldn-t-load", &args);
            (LogSeverity::Error, text)
        }
    };
    let name = plugin_name(plugin, cx);
    log_line(cx, severity, name, text);
}
