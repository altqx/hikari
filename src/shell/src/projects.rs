use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use gpui::{App, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_settings::{
    SETTING_DEFINITIONS, SettingValue, SettingsStorage, WindowId, find_setting, project_may_set,
};
use hikari_workspace::project_file::{ProjectFile, ProjectFileKind};
use hikari_workspace::project_keys::KeyName;

use crate::{I18nHandle, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle};

/// A folder open as a Project in one shell window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenProject {
    pub root: PathBuf,
    pub name: String,
    pub trusted: bool,
}

/// Emitted when the Project of `window` opens, closes, changes or is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectChanged {
    pub window: WindowId,
}

/// Which Project each shell window has open.
///
/// Windows are keyed by the settings [`WindowId`] the window's project tier is read with, so
/// `settings.value(id, document_settings_window(doc, cx))` reads a document's effective setting.
/// Unknown documents belong to `WindowId(0)`, the first shell window.
#[derive(Debug, Default)]
pub struct ProjectsEntity {
    projects: HashMap<WindowId, OpenProject>,
    key_names: HashMap<WindowId, BTreeMap<String, KeyName>>,
}

impl EventEmitter<ProjectChanged> for ProjectsEntity {}

impl ProjectsEntity {
    pub fn new() -> Self {
        Self::default()
    }

    /// Each window that has a Project open, with its Project.
    pub fn projects(&self) -> impl Iterator<Item = (WindowId, &OpenProject)> {
        self.projects
            .iter()
            .map(|(&window, project)| (window, project))
    }

    pub fn project(&self, window: WindowId) -> Option<&OpenProject> {
        self.projects.get(&window)
    }

    pub fn roots(&self) -> impl Iterator<Item = &Path> {
        self.projects.values().map(|project| project.root.as_path())
    }

    pub fn root(&self, window: WindowId) -> Option<&Path> {
        self.project(window).map(|p| p.root.as_path())
    }

    pub fn open_projects(&self) -> impl Iterator<Item = (WindowId, &OpenProject)> {
        self.projects
            .iter()
            .map(|(&window, project)| (window, project))
    }

    /// Where the Project of `window` keeps each AI provider's key, by provider id.
    pub fn ai_key_names(&self, window: WindowId) -> Option<&BTreeMap<String, KeyName>> {
        self.key_names.get(&window)
    }

    fn set_ai_key_names(
        &mut self,
        window: WindowId,
        names: BTreeMap<String, KeyName>,
        cx: &mut Context<Self>,
    ) {
        let kept = self.key_names.entry(window).or_default();
        if *kept != names {
            *kept = names;
            cx.emit(ProjectChanged { window });
            cx.notify();
        }
    }

    /// The shell window that has `root` open.
    pub fn window_of(&self, root: &Path) -> Option<WindowId> {
        self.projects
            .iter()
            .find(|(_, p)| p.root == root)
            .map(|(&w, _)| w)
    }

    pub fn set_project(
        &mut self,
        window: WindowId,
        project: Option<OpenProject>,
        cx: &mut Context<Self>,
    ) {
        if self.root(window) != project.as_ref().map(|p| p.root.as_path()) {
            self.key_names.remove(&window);
        }
        let changed = match project {
            Some(project) => self.projects.insert(window, project.clone()) != Some(project),
            None => self.projects.remove(&window).is_some(),
        };
        if changed {
            cx.emit(ProjectChanged { window });
            cx.notify();
        }
    }
}

pub struct ProjectsHandle(pub Entity<ProjectsEntity>);

impl Global for ProjectsHandle {}

/// The Project open in `window`, if the projects global is installed.
pub fn window_project(window: WindowId, cx: &App) -> Option<OpenProject> {
    cx.try_global::<ProjectsHandle>()
        .and_then(|h| h.0.read(cx).project(window).cloned())
}

/// The shell window used last, whose settings and Project app-wide work goes by.
pub fn active_settings_window(cx: &App) -> WindowId {
    cx.try_global::<WorkspaceHandle>()
        .map_or(WindowId(0), |ws| ws.0.read(cx).active_window())
}

/// qt-final `activeProject()`: the Project of the active shell window.
pub fn active_project(cx: &App) -> Option<OpenProject> {
    window_project(active_settings_window(cx), cx)
}

/// The Project of the shell window `document` is in.
pub fn document_project(document: DocumentId, cx: &App) -> Option<OpenProject> {
    window_project(document_settings_window(document, cx), cx)
}

/// The settings window id to read `document`'s effective (project-tier) settings with.
pub fn document_settings_window(document: DocumentId, cx: &App) -> WindowId {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).window_of(document))
        .unwrap_or(WindowId(0))
}

/// Which project file a project-tier value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectValueSource {
    /// `.hikari/project.toml`, which Settings writes.
    Project,
    /// `.hikari/project.local.toml`, which Settings only reads.
    Local,
}

/// The values a window's Project sets, as Settings' Project tab shows them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectValues {
    pub values: BTreeMap<&'static str, SettingValue>,
    pub sources: BTreeMap<&'static str, ProjectValueSource>,
    /// Settings the project sets that apply only once its folder is trusted.
    pub waiting: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectWriteError {
    NoProject,
    NotProjectable(String),
    WriteFailed,
}

fn open_file(window: WindowId, cx: &App) -> Option<(OpenProject, ProjectFile)> {
    let project = window_project(window, cx)?;
    let file = ProjectFile::open(&project.root);
    Some((project, file))
}

/// Reads `window`'s project files again and makes them its settings' project tier.
pub fn load_project_tier(window: WindowId, cx: &mut App) -> Option<ProjectFile> {
    let (project, file) = open_file(window, cx)?;
    let tier = file.settings_tier();
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let names = file.ai_key_names().by_provider;
        projects.update(cx, |p, cx| p.set_ai_key_names(window, names, cx));
    }
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |s, cx| {
            s.open_window(window, Some(tier.clone()), project.trusted, cx);
            s.set_project(window, Some(tier), cx);
        });
    }
    Some(file)
}

/// Tells which of the Project's files can't be read: their settings don't apply and can't be changed.
pub fn tell_unreadable_settings(file: &ProjectFile, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    for problem in file.problems() {
        let mut args = FluentArgs::new();
        args.set("arg1", problem.file.display().to_string());
        let text = i18n
            .read(cx)
            .format("project-could-not-be-read-so-335d3d13", &args);
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Warning, text, None, cx);
        });
    }
}

/// qt-final `openProjectSettings`: what the project sets, and from which file.
pub fn project_values(window: WindowId, cx: &App) -> Option<ProjectValues> {
    let (project, file) = open_file(window, cx)?;
    let mut out = ProjectValues::default();
    for setting in SETTING_DEFINITIONS {
        let Some(source) = file.source(setting) else {
            continue;
        };
        if let Some(value) = file.read(setting) {
            out.values.insert(setting.id, value);
        }
        out.sources.insert(
            setting.id,
            match source {
                ProjectFileKind::Shared => ProjectValueSource::Project,
                ProjectFileKind::Local => ProjectValueSource::Local,
            },
        );
        if !project_may_set(setting, project.trusted) {
            out.waiting.push(setting.id);
        }
    }
    Some(out)
}

/// qt-final `projectOverrides`: settings whose Yours value this window's project replaces.
pub fn project_overrides(window: WindowId, cx: &App) -> Vec<&'static str> {
    project_values(window, cx).map_or_else(Vec::new, |values| {
        values
            .sources
            .keys()
            .copied()
            .filter(|id| !values.waiting.contains(id))
            .collect()
    })
}

/// qt-final `applyProjectSettings`: writes `id` into `project.toml` (or removes it for `None`)
/// and reloads the window's project tier.
pub fn put_project_setting(
    window: WindowId,
    id: &str,
    value: Option<SettingValue>,
    cx: &mut App,
) -> Result<(), ProjectWriteError> {
    let (_, mut file) = open_file(window, cx).ok_or(ProjectWriteError::NoProject)?;
    let setting = find_setting(id)
        .filter(|s| s.projectable())
        .ok_or_else(|| ProjectWriteError::NotProjectable(id.to_owned()))?;
    match value {
        Some(value) => file.write(setting, value),
        None => file.remove(setting),
    }
    let failed = file.last_write_failed();
    load_project_tier(window, cx);
    if failed {
        tell_unreadable_settings(&file, cx);
        Err(ProjectWriteError::WriteFailed)
    } else {
        Ok(())
    }
}

/// Marks `window`'s project trusted or not and reapplies its tier.
pub fn set_project_trusted(window: WindowId, trusted: bool, cx: &mut App) {
    let Some(handle) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(mut project) = handle.read(cx).project(window).cloned() else {
        return;
    };
    project.trusted = trusted;
    handle.update(cx, |p, cx| p.set_project(window, Some(project), cx));
    load_project_tier(window, cx);
}
