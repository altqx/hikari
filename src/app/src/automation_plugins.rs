mod content;
pub(crate) mod formats;
mod plugin_content;
mod plugin_programs;
mod project_plugin_settings;
mod web_pages;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, WindowHandle};
use hikari_audio_core::kanji_timer::has_karaoke_tags;
use hikari_automation_ui::{AutomationRuntimeConfig, register_automation_runtime};
use hikari_os_hooks::OsSandbox;
use hikari_plugin_protocol::ConditionFacts;
use hikari_plugins_ui::{
    CommandConditions, PluginContentChecks, PluginRuntimeGlobal, PluginWidgetPanelRegistration,
    PluginsUnsandboxed, ProjectPluginSettingsGlobal, register_plugins_wiring,
};
use hikari_seams::SandboxLauncher as _;
use hikari_shell::{
    DialogSpec, PanelAction, PanelRegistrationStore, WorkspaceHandle, request_panel,
    shell_window_of,
};
use hikari_webview_panel::register_webview_panel;

pub(crate) use web_pages::panel_log;

use crate::ShellWindow;
use crate::audio_wiring::has_audio;
use crate::video_wiring::LiveVideoHandle;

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
    register_plugin_panels(cx);
    cx.set_global(project_plugin_settings::ProjectPluginSettingsRevision::default());
    cx.set_global(ProjectPluginSettingsGlobal(Arc::new(
        project_plugin_settings::AppProjectPluginSettings,
    )));
    cx.set_global(CommandConditions(Arc::new(window_facts)));
    plugin_programs::install(user_folder.map(Path::to_path_buf), cx);
    content::install(cx);
    formats::install(cx);
    web_pages::install(cx);
}

fn window_facts(cx: &App) -> ConditionFacts {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session(cx));
    let line = session.and_then(|s| s.document().line(s.selection().active?));
    ConditionFacts {
        document: session.is_some(),
        selected_lines: session.map_or(0, |s| s.selection().selected.len()),
        video: cx
            .try_global::<LiveVideoHandle>()
            .is_some_and(|video| video.0.has_video()),
        audio: has_audio(cx),
        karaoke: line.is_some_and(|line| {
            let text = String::from_utf8_lossy(&line.text);
            has_karaoke_tags(&text.encode_utf16().collect::<Vec<_>>())
        }),
        translation: session.is_some_and(|s| s.document().script_info(b"TLMode") == Some(b"Yes")),
    }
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
