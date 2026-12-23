mod plugin_content;
mod plugin_programs;
mod project_plugin_settings;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, WindowHandle};
use hikari_automation_ui::{
    AutomationRuntimeConfig, COMMAND_SHORTCUTS_IN_SETTINGS, register_automation_runtime,
};
use hikari_hotkeys::HotkeyFilterMode;
use hikari_os_hooks::OsSandbox;
use hikari_plugins_ui::{
    PluginContentChecks, PluginRuntimeGlobal, PluginWidgetPanelRegistration, PluginsUnsandboxed,
    ProjectPluginSettingsGlobal, register_plugins_wiring,
};
use hikari_seams::SandboxLauncher as _;
use hikari_settings_ui::open_shortcut_settings;
use hikari_shell::{
    CommandRegistry, DialogSpec, PanelAction, PanelRegistrationStore, WorkspaceHandle,
    request_panel, shell_window_of,
};
use hikari_webview_panel::register_webview_panel;
use serde_json::Value;

use crate::ShellWindow;

pub(crate) use plugin_programs::PluginMcpUser;

fn show_panel(panel_name: &str, cx: &mut App) {
    request_panel(panel_name, PanelAction::Show, cx);
}

fn active_shell(cx: &App) -> Option<WindowHandle<ShellWindow>> {
    let active = cx
        .try_global::<WorkspaceHandle>()
        .map(|workspace| workspace.0.read(cx).active_window());
    let shells: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<ShellWindow>())
        .collect();
    shells
        .iter()
        .find(|shell| shell_window_of(shell.window_id(), cx) == active)
        .or(shells.first())
        .copied()
}

fn ask(spec: DialogSpec, cx: &mut App) {
    cx.defer(move |cx| {
        let Some(shell) = active_shell(cx) else {
            return;
        };
        let _ = shell.update(cx, |shell, _window, cx| {
            shell.dialogs.update(cx, |host, cx| host.open(spec, cx));
        });
    });
}

pub(crate) fn install(
    helper_path: PathBuf,
    include_dir: &Path,
    user_folder: Option<&Path>,
    cx: &mut App,
) {
    let config = AutomationRuntimeConfig {
        behind_drive: Some(crate::projects::path_behind_drive),
        ..AutomationRuntimeConfig::from_include_dir(
            helper_path,
            include_dir,
            user_folder.map(Path::to_path_buf),
        )
    };
    register_automation_runtime(config, Arc::new(show_panel), cx);
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(COMMAND_SHORTCUTS_IN_SETTINGS, |_, _, cx| {
            open_shortcut_settings(HotkeyFilterMode::Automation, cx);
            Ok(Value::Null)
        });
    });
    let unsandboxed = !OsSandbox.system_coverage(false).complete();
    cx.set_global(PluginsUnsandboxed(unsandboxed));
    cx.set_global(PluginContentChecks(Rc::new(
        plugin_content::content_file_checks,
    )));
    register_plugins_wiring(Arc::new(show_panel), Arc::new(ask), cx);
    register_plugin_panels(cx);
    cx.set_global(project_plugin_settings::ProjectPluginSettingsRevision::default());
    cx.set_global(ProjectPluginSettingsGlobal(Arc::new(
        project_plugin_settings::AppProjectPluginSettings,
    )));
    plugin_programs::install(user_folder.map(Path::to_path_buf), cx);
}

/// Places each enabled plugin's web view and widget panels in the panel store.
fn register_plugin_panels(cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    let (webviews, widgets) = rt.with_state(|st| {
        (
            st.webview_panels.values().cloned().collect::<Vec<_>>(),
            st.widget_panels.values().cloned().collect::<Vec<_>>(),
        )
    });
    for spec in webviews {
        register_webview_panel(spec, cx);
    }
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            for state in widgets {
                store.register(PluginWidgetPanelRegistration::new(state));
            }
        });
    }
}
