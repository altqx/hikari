mod plugin_programs;
mod project_plugin_settings;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::App;
use gpui::BorrowAppContext as _;
use hikari_automation_ui::{AutomationRuntimeConfig, register_automation_runtime};
use hikari_plugins_ui::{
    PluginRuntimeGlobal, PluginWidgetPanelRegistration, ProjectPluginSettingsGlobal,
    register_plugins_wiring,
};
use hikari_shell::{DialogSpec, I18nHandle, PanelRegistrationStore};
use hikari_webview_panel::register_webview_panel;

use crate::ShellWindow;

/// Shows `panel_name` in every main window's dock, building its view on first use.
pub(crate) fn show_panel(panel_name: &str, cx: &mut App) {
    let name = panel_name.to_owned();
    cx.defer(move |cx| show_panel_now(&name, cx));
}

fn show_panel_now(panel_name: &str, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    for handle in cx.windows() {
        let Some(shell) = handle.downcast::<ShellWindow>() else {
            continue;
        };
        let name = panel_name.to_owned();
        let i18n = i18n.clone();
        let _ = shell.update(cx, |shell, window, cx| {
            let dock = shell.dock.clone();
            let missing = dock.read(cx).catalog().get(&name).is_none();
            if missing {
                let factory = cx
                    .try_global::<PanelRegistrationStore>()
                    .and_then(|store| store.get(&name).cloned());
                let Some(factory) = factory else {
                    return;
                };
                let entry = factory.build_entry(&i18n, window, cx);
                dock.read(cx).catalog().insert(entry);
            }
            dock.update(cx, |dock, cx| {
                let _ = dock.show_panel(&name, window, cx);
            });
        });
    }
}

fn ask(spec: DialogSpec, cx: &mut App) {
    cx.defer(move |cx| ask_now(spec, cx));
}

fn ask_now(spec: DialogSpec, cx: &mut App) {
    let target = cx
        .active_window()
        .and_then(|w| w.downcast::<ShellWindow>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .find_map(|w| w.downcast::<ShellWindow>())
        });
    let Some(shell) = target else {
        return;
    };
    let _ = shell.update(cx, |shell, _window, cx| {
        shell.dialogs.update(cx, |host, cx| host.open(spec, cx));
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
