mod plugin_content;
mod plugin_programs;
mod project_plugin_settings;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_automation_ui::{AutomationRuntimeConfig, register_automation_runtime};
use hikari_os_hooks::OsSandbox;
use hikari_plugin_protocol::manifest::WebViewPanelSpec;
use hikari_plugin_runtime::net::UreqTransport;
use hikari_plugins_ui::{
    DeclarativePanelState, PluginContentChecks, PluginRuntimeGlobal, PluginWidgetPanelRegistration,
    PluginsUnsandboxed, ProjectPluginSettingsGlobal, QuestionAnswer, install_marketplace,
    on_plugins_changed, register_plugins_wiring,
};
use hikari_seams::SandboxLauncher as _;
use hikari_shell::{
    MessageBoxOutcome, MessageBoxSpec, PanelAction, PanelRegistrationStore, WorkspaceHandle,
    request_panel,
};
use hikari_webview_panel::register_webview_panel;

use crate::shell_messages;

fn show_panel(panel_name: &str, cx: &mut App) {
    request_panel(panel_name, PanelAction::Show, cx);
}

fn ask(spec: MessageBoxSpec, answer: QuestionAnswer, cx: &mut App) {
    cx.defer(move |cx| {
        let Some(window) = cx
            .try_global::<WorkspaceHandle>()
            .map(|workspace| workspace.0.read(cx).active_window())
        else {
            return;
        };
        let answered = move |outcome: MessageBoxOutcome, cx: &mut App| {
            answer(&outcome.choice_id, cx);
        };
        shell_messages::ask(window, spec, answered, cx);
    });
}

pub(crate) fn install(
    helper_path: PathBuf,
    include_dir: &Path,
    user_folder: Option<&Path>,
    cx: &mut App,
) {
    let config = AutomationRuntimeConfig::from_include_dir(
        helper_path,
        include_dir,
        user_folder.map(Path::to_path_buf),
    );
    register_automation_runtime(config, Arc::new(show_panel), cx);
    let unsandboxed = !OsSandbox.system_coverage(false).complete();
    cx.set_global(PluginsUnsandboxed(unsandboxed));
    cx.set_global(PluginContentChecks(Rc::new(
        plugin_content::content_file_checks,
    )));
    register_plugins_wiring(Arc::new(show_panel), Arc::new(ask), cx);
    sync_plugin_panels(cx);
    if let Some(watch) = on_plugins_changed(cx, sync_plugin_panels) {
        watch.detach();
    }
    cx.set_global(project_plugin_settings::ProjectPluginSettingsRevision::default());
    cx.set_global(ProjectPluginSettingsGlobal(Arc::new(
        project_plugin_settings::AppProjectPluginSettings,
    )));
    let transport = Arc::new(UreqTransport::new());
    install_marketplace(transport.clone(), cx);
    plugin_programs::install(user_folder.map(Path::to_path_buf), transport, cx);
}

#[derive(Default, PartialEq)]
struct RegisteredPluginPanels {
    webviews: Vec<WebViewPanelSpec>,
    widgets: Vec<DeclarativePanelState>,
}

impl Global for RegisteredPluginPanels {}

/// Keeps the panel store at the web view and widget panels of the plugins that are on.
fn sync_plugin_panels(cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    if !cx.has_global::<PanelRegistrationStore>() {
        return;
    }
    let wanted = rt.with_state(|st| RegisteredPluginPanels {
        webviews: st.webview_panels.values().cloned().collect(),
        widgets: st
            .widget_panels
            .values()
            .cloned()
            .map(|panel| DeclarativePanelState {
                tree: None,
                ..panel
            })
            .collect(),
    });
    if wanted == *cx.default_global::<RegisteredPluginPanels>() {
        return;
    }
    let known: BTreeSet<String> = wanted
        .webviews
        .iter()
        .map(|spec| spec.dock_id.clone())
        .chain(wanted.widgets.iter().map(|state| state.dock_id.clone()))
        .collect();
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        for panel in store.list() {
            if panel.name.starts_with("plugin:") && !known.contains(panel.name.as_ref()) {
                store.unregister(&panel.name);
            }
        }
        for state in &wanted.widgets {
            store.register(PluginWidgetPanelRegistration::new(state.clone()));
        }
    });
    for spec in &wanted.webviews {
        register_webview_panel(spec.clone(), cx);
    }
    cx.set_global(wanted);
}
