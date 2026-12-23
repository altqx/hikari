use std::collections::BTreeMap;
use std::path::{MAIN_SEPARATOR, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use gpui::{App, Entity};
use hikari_ai::features::AiFeatures;
use hikari_ai::requests::ProjectKeys;
use hikari_settings_ui::{ProjectKeyProvider, ProjectKeyProviders};
use hikari_shell::{ProjectChanged, ProjectsEntity, ProjectsHandle};
use hikari_workspace::project_credentials::ProjectCredentials;
use hikari_workspace::project_keys::{KeyName, resolve_project_key};

/// Lets Settings › Project › AI › Keys list the live AI providers, in Settings › AI order, and
/// gives AI requests the keys of the trusted Projects that are open.
pub(crate) fn install(features: &AiFeatures, cx: &mut App) {
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        features.set_project_keys(trusted_project_keys(&projects, cx));
    }
    let features = features.clone();
    cx.set_global(ProjectKeyProviders(Arc::new(move || {
        features
            .providers()
            .map(|providers| {
                let providers = providers.lock().expect("providers");
                providers
                    .config()
                    .providers
                    .iter()
                    .map(|p| ProjectKeyProvider {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        needs_key: p.needs_key,
                    })
                    .collect()
            })
            .unwrap_or_default()
    })));
}

struct TrustedProject {
    root: PathBuf,
    key_names: BTreeMap<String, KeyName>,
}

fn trusted_projects(projects: &ProjectsEntity) -> BTreeMap<String, TrustedProject> {
    projects
        .open_projects()
        .filter(|(_, project)| project.trusted)
        .map(|(window, project)| {
            let trusted = TrustedProject {
                root: project.root.clone(),
                key_names: projects.ai_key_names(window).cloned().unwrap_or_default(),
            };
            (folder_id(&project.root.to_string_lossy()), trusted)
        })
        .collect()
}

/// A Project folder as Agent threads keep it, with forward slashes.
pub(crate) fn folder_id(folder: &str) -> String {
    folder.replace(MAIN_SEPARATOR, "/")
}

fn trusted_project_keys(projects: &Entity<ProjectsEntity>, cx: &mut App) -> ProjectKeys {
    let trusted = Arc::new(RwLock::new(trusted_projects(projects.read(cx))));
    cx.subscribe(projects, {
        let trusted = Arc::clone(&trusted);
        move |projects, _: &ProjectChanged, cx| {
            *trusted.write().unwrap_or_else(PoisonError::into_inner) =
                trusted_projects(projects.read(cx));
        }
    })
    .detach();
    Arc::new(move |project, provider| {
        let (root, name) = {
            let trusted = trusted.read().unwrap_or_else(PoisonError::into_inner);
            let project = trusted.get(&folder_id(project))?;
            (
                project.root.clone(),
                project.key_names.get(provider)?.clone(),
            )
        };
        let (credentials, _) = ProjectCredentials::new(root).keys();
        resolve_project_key(&name, |variable| std::env::var(variable).ok(), &credentials)
            .map(|found| found.key)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::TestAppContext;
    use hikari_settings::WindowId;
    use hikari_shell::{
        OpenProject, install_shell_globals, load_project_tier, set_project_trusted,
    };

    use super::*;

    #[gpui::test]
    fn only_an_open_trusted_project_gives_its_keys(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("hikari-project-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let hidden = root.join(".hikari");
        fs::create_dir_all(&hidden).unwrap();
        fs::write(
            hidden.join("project.toml"),
            "version = 1\n[ai.keys]\nopenai = { entry = \"work\" }\n",
        )
        .unwrap();
        assert!(ProjectCredentials::new(&root).put("work", "sk-project"));
        let window = WindowId(0);
        let folder = root.to_string_lossy().into_owned();

        let keys = cx.update(|cx| {
            install_shell_globals(cx);
            let projects = cx.global::<ProjectsHandle>().0.clone();
            let keys = trusted_project_keys(&projects, cx);
            let project = OpenProject {
                root: root.clone(),
                name: "keys".to_owned(),
                trusted: false,
            };
            projects.update(cx, |p, cx| p.set_project(window, Some(project), cx));
            load_project_tier(window, cx);
            keys
        });
        assert_eq!(keys(&folder, "openai"), None);

        cx.update(|cx| set_project_trusted(window, true, cx));
        assert_eq!(keys(&folder, "openai").as_deref(), Some("sk-project"));
        assert_eq!(keys(&folder, "anthropic"), None);
        assert_eq!(keys("/elsewhere", "openai"), None);

        cx.update(|cx| set_project_trusted(window, false, cx));
        assert_eq!(keys(&folder, "openai"), None);
        let _ = fs::remove_dir_all(&root);
    }
}
