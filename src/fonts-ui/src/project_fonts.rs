use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{App, Subscription};
use hikari_settings::WindowId;
use hikari_shell::{
    LogNoticeRequest, LogSeverity, ProjectChanged, ProjectsHandle, post_notice, window_project,
};
use hikari_workspace::project_file::ProjectFile;

use crate::collector_view::{tr, tr_args};

/// Warns in the Log about each project font folder that can't be opened, once per list of folders.
pub(crate) fn warn_about_unreadable_folders(cx: &mut App) -> Option<Subscription> {
    let projects = cx.try_global::<ProjectsHandle>()?.0.clone();
    let mut known: HashMap<WindowId, Vec<PathBuf>> = HashMap::new();
    Some(
        cx.subscribe(&projects, move |_, event: &ProjectChanged, cx| {
            let window = event.window;
            let folders = window_project(window, cx)
                .map(|project| ProjectFile::open(project.root).font_folders())
                .unwrap_or_default();
            let before = known.insert(window, folders.clone());
            if before.unwrap_or_default() == folders {
                return;
            }
            for folder in folders.iter().filter(|f| std::fs::read_dir(f).is_err()) {
                let folder = folder.to_string_lossy().into_owned();
                let notice = LogNoticeRequest::new(
                    LogSeverity::Warning,
                    tr(cx, "project-project-settings-e7549066"),
                    tr_args(
                        cx,
                        "project-the-project-font-folder-can",
                        &[("arg1", folder)],
                    ),
                );
                post_notice(cx, notice.window(window));
            }
        }),
    )
}
