use std::sync::{Arc, PoisonError, RwLock};

use gpui::App;
use hikari_shell::{ProjectChanged, ProjectsHandle, WorkspaceHandle, active_project};

pub(crate) type ProjectFolder = Arc<dyn Fn() -> String + Send + Sync>;

/// The folder of the active window's Project, for outside agents that ask from another thread.
pub(crate) fn active_project_folder(cx: &mut App) -> ProjectFolder {
    let folder = Arc::new(RwLock::new(read(cx)));
    let update = {
        let folder = Arc::clone(&folder);
        move |cx: &mut App| {
            *folder.write().unwrap_or_else(PoisonError::into_inner) = read(cx);
        }
    };
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let update = update.clone();
        cx.subscribe(&projects, move |_, _: &ProjectChanged, cx| update(cx))
            .detach();
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.observe(&workspace, move |_, cx| update(cx)).detach();
    }
    Arc::new(move || {
        folder
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    })
}

fn read(cx: &App) -> String {
    active_project(cx)
        .map(|project| project.root.to_string_lossy().into_owned())
        .unwrap_or_default()
}
