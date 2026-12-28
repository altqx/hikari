mod ai_tools;
mod content;
pub(crate) mod formats;
mod line_suggestions;
mod macro_media;
mod plugin_content;
mod plugin_programs;
mod project_plugin_settings;
mod web_pages;
mod window_projects;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_audio_core::kanji_timer::has_karaoke_tags;
use hikari_automation_ui::{
    AutomationRuntimeConfig, AutomationRuntimeHandle, COMMAND_SHORTCUTS_IN_SETTINGS,
    filter_settings_view, register_automation_runtime,
};
use hikari_hotkeys::HotkeyFilterMode;
use hikari_os_hooks::OsSandbox;
use hikari_plugin_protocol::ConditionFacts;
use hikari_plugin_protocol::manifest::WebViewPanelSpec;
use hikari_plugin_runtime::net::UreqTransport;
use hikari_plugins_ui::{
    CommandConditions, DeclarativePanelState, PluginContentChecks, PluginRuntimeGlobal,
    PluginWidgetPanelRegistration, PluginsUnsandboxed, ProjectPluginSettingsGlobal, QuestionAnswer,
    install_marketplace, on_plugins_changed, register_plugins_wiring,
};
use hikari_seams::SandboxLauncher as _;
use hikari_settings_ui::open_shortcut_settings;
use hikari_shell::{
    CommandRegistry, I18nHandle, MessageBoxSpec, PanelAction, PanelRegistrationStore,
    WorkspaceHandle, ask_question, request_panel,
};
use hikari_tools::export_steps::ExportFilterError;
use hikari_tools_ui::{LoadedExportScripts, ScriptSettingsRequest};
use hikari_webview_panel::register_webview_panel;
use serde_json::Value;

pub(crate) use web_pages::panel_log;
pub(crate) use window_projects::follow as follow_window_projects;

use crate::audio_wiring::has_audio;
use crate::video_wiring::live_video;

pub(crate) use plugin_programs::PluginMcpUser;

pub(crate) fn export_scripts(cx: &App) -> LoadedExportScripts {
    let Some(runtime) = cx.try_global::<AutomationRuntimeHandle>() else {
        return LoadedExportScripts::default();
    };
    let (scripts, runner) = runtime.0.read(cx).export_filters();
    LoadedExportScripts {
        scripts,
        runner: Some(Arc::new(runner)),
    }
}

pub(crate) fn ask_export_settings(request: ScriptSettingsRequest, cx: &mut App) {
    let ScriptSettingsRequest {
        script_file,
        filter_name,
        document,
        cancel,
        settings,
        on_change,
        on_ready,
    } = request;
    let (Some(runtime), Some(i18n)) = (
        cx.try_global::<AutomationRuntimeHandle>(),
        cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()),
    ) else {
        on_ready(Err(ExportFilterError::Busy), cx);
        return;
    };
    let (_, runner) = runtime.0.read(cx).export_filters();
    let asked = cx
        .background_executor()
        .spawn(async move { runner.filter_dialog(&script_file, &filter_name, &document, &cancel) });
    cx.spawn(async move |cx| {
        let dialog = asked.await;
        cx.update(|cx| {
            let Some(settings) = settings(cx) else {
                return;
            };
            let view = dialog
                .map(|dialog| filter_settings_view(dialog, &settings, i18n, on_change, cx).into());
            on_ready(view, cx);
        });
    })
    .detach();
}

fn show_panel(panel_name: &str, cx: &mut App) {
    request_panel(panel_name, PanelAction::Show, cx);
}

fn ask(spec: MessageBoxSpec, answer: QuestionAnswer, cx: &mut App) {
    cx.defer(move |cx| {
        ask_question(None, spec, cx, move |outcome, cx| {
            answer(&outcome.choice_id, cx);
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
    let runtime = register_automation_runtime(config, Arc::new(show_panel), cx);
    crate::lifecycle::telemetry::follow_scripts(&runtime, cx);
    macro_media::install(cx);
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
    cx.set_global(CommandConditions(Arc::new(window_facts)));
    plugin_programs::install(user_folder.map(Path::to_path_buf), transport, cx);
    ai_tools::install(cx);
    content::install(cx);
    formats::install(cx);
    line_suggestions::install(cx);
    web_pages::install(cx);
    window_projects::install(cx);
}

fn window_facts(cx: &App) -> ConditionFacts {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session(cx));
    let line = session.and_then(|s| s.document().line(s.selection().active?));
    ConditionFacts {
        document: session.is_some(),
        selected_lines: session.map_or(0, |s| s.selection().selected.len()),
        video: live_video(cx).is_some_and(|video| video.has_video()),
        audio: has_audio(cx),
        karaoke: line.is_some_and(|line| {
            let text = String::from_utf8_lossy(&line.text);
            has_karaoke_tags(&text.encode_utf16().collect::<Vec<_>>())
        }),
        translation: session.is_some_and(|s| s.document().script_info(b"TLMode") == Some(b"Yes")),
    }
}

#[derive(Default, PartialEq)]
struct RegisteredPluginPanels {
    webviews: Vec<WebViewPanelSpec>,
    widgets: Vec<DeclarativePanelState>,
}

impl Global for RegisteredPluginPanels {}

/// Keeps the panel store at the web view and widget panels of the plugins that are on.
pub(crate) fn sync_plugin_panels(cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    if !cx.has_global::<PanelRegistrationStore>() {
        return;
    }
    let wanted = rt.with_state(|st| {
        let runs = |plugin_id: &str| {
            st.plugins
                .get(plugin_id)
                .is_some_and(|plugin| st.runs(plugin))
        };
        RegisteredPluginPanels {
            webviews: st
                .webview_panels
                .values()
                .filter(|spec| runs(&spec.plugin_id))
                .cloned()
                .collect(),
            widgets: st
                .widget_panels
                .values()
                .filter(|panel| runs(&panel.plugin_id))
                .cloned()
                .map(|panel| DeclarativePanelState {
                    tree: None,
                    ..panel
                })
                .collect(),
        }
    });
    let known: BTreeSet<String> = wanted
        .webviews
        .iter()
        .map(|spec| spec.dock_id.clone())
        .chain(wanted.widgets.iter().map(|state| state.dock_id.clone()))
        .collect();
    let has_stale_store = cx
        .global::<PanelRegistrationStore>()
        .list()
        .iter()
        .any(|p| p.name.starts_with("plugin:") && !known.contains(p.name.as_ref()));
    if wanted == *cx.default_global::<RegisteredPluginPanels>() && !has_stale_store {
        return;
    }
    let mut removed = Vec::new();
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        for panel in store.list() {
            if panel.name.starts_with("plugin:") && !known.contains(panel.name.as_ref()) {
                store.unregister(&panel.name);
                removed.push(panel.name.into_owned());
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
    crate::panels::sync_plugin_panels_in_windows(&known, removed, cx);
}
