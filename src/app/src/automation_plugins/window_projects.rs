use gpui::App;
use hikari_plugins_ui::{WindowProject, set_window_projects};
use hikari_shell::{
    ActiveShellWindow, ProjectChanged, ProjectsHandle, open_shell_windows, window_project,
};

use super::project_plugin_settings::load_project_plugins;

/// Turns plugins on and off as the Projects of the open windows say.
pub(super) fn install(cx: &mut App) {
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&projects, |_, _: &ProjectChanged, cx| follow(cx))
            .detach();
    }
    cx.observe_global::<ActiveShellWindow>(follow).detach();
    cx.on_window_closed(|cx, _| cx.defer(follow)).detach();
    follow(cx);
}

pub(crate) fn follow(cx: &mut App) {
    let windows = open_shell_windows(cx).into_iter().map(|window| {
        let project = window_project(window, cx).map(|project| WindowProject {
            is_trusted: project.trusted,
            plugins: load_project_plugins(&project.root),
        });
        (window, project)
    });
    let windows = windows.collect();
    set_window_projects(windows, cx);
}
