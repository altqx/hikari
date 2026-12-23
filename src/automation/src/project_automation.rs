use crate::folders::{BehindDrive, choose_autoload_scripts, folder_holding, join_all};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowProject {
    pub root: String,
    pub trusted: bool,
}

pub type FolderListing = (String, Vec<String>);

pub fn project_autoload_folder(root: &str, windows: bool) -> String {
    join_all(root, &[".hikari", "automation", "autoload"], windows)
}

pub fn project_include_folder(root: &str, windows: bool) -> String {
    join_all(root, &[".hikari", "automation", "include"], windows)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowScripts {
    pub window: i32,
    pub project: WindowProject,
    pub project_names: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoloadPlan {
    pub load: Vec<String>,
    pub shown: BTreeMap<i32, Vec<String>>,
    pub locked: BTreeMap<i32, Vec<String>>,
}

pub fn plan_autoload(
    base: &[FolderListing],
    windows: &[WindowScripts],
    windows_paths: bool,
) -> AutoloadPlan {
    let mut plan = AutoloadPlan::default();
    let add_to_load = |load: &mut Vec<String>, scripts: &[String]| {
        for script in scripts {
            if !load.contains(script) {
                load.push(script.clone());
            }
        }
    };
    let base_chosen = choose_autoload_scripts(base, windows_paths);
    add_to_load(&mut plan.load, &base_chosen);
    for window in windows {
        let has_project = !window.project.root.is_empty();
        let project: FolderListing = (
            project_autoload_folder(&window.project.root, windows_paths),
            window.project_names.clone(),
        );
        if has_project && !window.project.trusted {
            plan.shown.insert(window.window, base_chosen.clone());
            plan.locked.insert(
                window.window,
                choose_autoload_scripts(&[project], windows_paths),
            );
            continue;
        }
        let shown = if has_project {
            let mut tiers = base.to_vec();
            tiers.push(project);
            choose_autoload_scripts(&tiers, windows_paths)
        } else {
            base_chosen.clone()
        };
        add_to_load(&mut plan.load, &shown);
        plan.shown.insert(window.window, shown);
    }
    plan
}

pub fn include_folders_for(
    script: &str,
    base: &[String],
    trusted_roots: &[String],
    windows: bool,
    behind_drive: Option<BehindDrive>,
) -> Vec<String> {
    let mut folders = Vec::with_capacity(base.len() + 1);
    if let Some(at) = folder_holding(script, trusted_roots, windows, behind_drive) {
        folders.push(project_include_folder(&trusted_roots[at], windows));
    }
    folders.extend(base.iter().cloned());
    folders
}
