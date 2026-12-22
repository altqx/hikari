use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{App, Entity};
use hikari_ai::features::AiFeatures;
use hikari_shell::{ProjectChanged, ProjectsEntity, ProjectsHandle};

fn open_folders(projects: &Entity<ProjectsEntity>, cx: &App) -> Vec<PathBuf> {
    projects.read(cx).roots().map(Path::to_path_buf).collect()
}

/// Keeps agent programs inside an open Project folder from being offered or run. Call it before
/// anything can start an agent.
pub(crate) fn keep_out_of_projects(features: &AiFeatures, cx: &mut App) {
    let projects = cx.global::<ProjectsHandle>().0.clone();
    let folders = Arc::new(Mutex::new(open_folders(&projects, cx)));
    let refused = Arc::clone(&folders);
    features.set_project_roots(Arc::new(move || {
        refused.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }));
    let features = features.clone();
    cx.subscribe(&projects, move |projects, _: &ProjectChanged, cx| {
        *folders.lock().unwrap_or_else(|e| e.into_inner()) = open_folders(&projects, cx);
        features.projects_changed();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::features::{AiFeaturePorts, AiSettingsStore};
    use hikari_settings::{MemoryStorage, WindowId, ids};
    use hikari_shell::OpenProject;

    use super::*;

    #[gpui::test]
    fn an_agent_inside_an_open_project_is_never_offered(cx: &mut TestAppContext) {
        let root = env::temp_dir().join(format!("hikari-agent-project-{}", process::id()));
        let project = root.join("episode");
        fs::create_dir_all(&project).unwrap();
        for program in [root.join("agy"), project.join("opencode")] {
            fs::write(program, "").unwrap();
        }
        let mut settings = AiSettingsStore::new(MemoryStorage::default());
        settings.set(ids::AI_OFF, false).unwrap();
        let (outside, inside) = (root.clone(), project.clone());
        let ports = AiFeaturePorts {
            acp_cli: Some(Arc::new(move |command| {
                [&outside, &inside]
                    .map(|folder| folder.join(command))
                    .into_iter()
                    .find(|program| program.is_file())
            })),
            ..AiFeaturePorts::default()
        };
        let features = AiFeatures::new(Arc::new(Mutex::new(settings)), ports);
        let projects = cx.new(|_| ProjectsEntity::new());
        let open = |root: Option<&Path>, cx: &mut TestAppContext| {
            projects.update(cx, |projects, cx| {
                let project = root.map(|root| OpenProject {
                    root: root.to_path_buf(),
                    name: String::new(),
                    trusted: true,
                });
                projects.set_project(WindowId(1), project, cx);
            });
        };
        open(Some(&project), cx);
        cx.update(|cx| {
            cx.set_global(ProjectsHandle(projects.clone()));
            keep_out_of_projects(&features, cx);
        });
        let offered = || features.offered_agents();

        assert_eq!(offered(), ["acp:antigravity"], "open before the AI started");
        open(None, cx);
        assert_eq!(offered(), ["acp:opencode", "acp:antigravity"]);
        open(Some(&root), cx);
        assert!(offered().is_empty(), "opened while the AI runs");
        let _ = fs::remove_dir_all(&root);
    }
}
