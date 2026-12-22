use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, BorrowAppContext as _, Window};
use hikari_document::DocumentId;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, I18nHandle,
    LogNoticeRequest, LogSeverity, OpenFileRequest, PanelRegistrationStore, ProjectsHandle,
    SettingsChanged, SettingsHandle, WorkspaceHandle, apply_unapplied_work, commit_pending_edits,
    has_unapplied_work, post_notice,
};
use hikari_vcs::GitEngine;
use hikari_vcs_panel::source_control::Trash;
use hikari_vcs_panel::{
    SourceControl, SourceControlApp, SourceControlHandle, SourceControlPanelRegistration,
    UnsavedDocument, install_source_control_commands,
};
use hikari_workspace::explorer::{FileKind, classify};
use hikari_workspace::folder_trusted;
use serde_json::{Value, json};

use crate::document_commands::{SaveFailure, try_save_document};
use crate::projects;

const MAIN: WindowId = WindowId(0);

struct AppAround;

impl SourceControlApp for AppAround {
    fn is_trusted(&self, folder: &Path, cx: &App) -> bool {
        let Some(settings) = cx.try_global::<SettingsHandle>() else {
            return false;
        };
        let folders = settings.0.read(cx).list(ids::TRUST_FOLDERS, MAIN);
        let is_trusted = |folder: &str| folder_trusted(folder, &folders, cfg!(windows));
        is_trusted(&folder.to_string_lossy()) || is_trusted(&trust_entry(folder))
    }

    fn trust_folder(&self, folder: &Path, cx: &mut App) {
        if project_folder(cx).as_deref() == Some(folder) {
            let _ = CommandRegistry::dispatch_global(projects::TRUST, &Value::Null, None, cx);
            return;
        }
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) else {
            return;
        };
        let mut folders = settings.read(cx).list(ids::TRUST_FOLDERS, MAIN);
        folders.push(trust_entry(folder));
        settings.update(cx, |settings, cx| {
            let _ = settings.set(ids::TRUST_FOLDERS, SettingValue::List(folders), cx);
            settings.flush();
        });
    }

    fn unsaved_documents(&self, folder: &Path, cx: &mut App) -> Vec<UnsavedDocument> {
        commit_pending_edits(cx);
        open_files(cx)
            .into_iter()
            .filter(|(id, path)| path.starts_with(folder) && is_unsaved(*id, cx))
            .map(|(id, path)| UnsavedDocument {
                id,
                title: relative_name(&path, folder),
            })
            .collect()
    }

    fn save_document(&self, id: DocumentId, cx: &mut App) -> bool {
        if !apply_unapplied_work(id, cx) {
            return false;
        }
        match try_save_document(id, None, cx) {
            Ok(_) => true,
            Err(SaveFailure::NotWritten(_)) => false,
            Err(SaveFailure::Refused(error)) => {
                let i18n = cx.global::<I18nHandle>().0.read(cx);
                let title = i18n.get("source-control-save-failed").into_owned();
                let notice = LogNoticeRequest::new(LogSeverity::Error, title, error.to_string());
                post_notice(cx, notice);
                false
            }
        }
    }

    fn trash(&self) -> Trash {
        Arc::new(|path| trash::delete(path).map_err(io::Error::other))
    }

    fn open_file(&self, path: &Path, window: &mut Window, cx: &mut App) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let command = match classify(&name) {
            FileKind::Subtitles => "GLOBAL_OPEN_SUBS",
            FileKind::Video => "GLOBAL_OPEN_VIDEO",
            FileKind::Audio => "GLOBAL_OPEN_AUDIO",
            FileKind::Keyframes => "GLOBAL_OPEN_KEYFRAMES",
            FileKind::Timecodes => "GLOBAL_OPEN_TIMECODES",
            // MUST KILL: a repository can bring any file, so an unknown one is shown and never run.
            FileKind::Fonts | FileKind::Chapters | FileKind::Other => {
                cx.reveal_path(path);
                return;
            }
        };
        let args = json!({ "file": path });
        let _ = CommandRegistry::dispatch_global(command, &args, Some(window), cx);
    }

    fn show_in_folder(&self, path: &Path, cx: &mut App) {
        cx.reveal_path(path);
    }

    fn open_folder(&self, window: &mut Window, cx: &mut App) {
        let open = projects::OPEN_FOLDER;
        let _ = CommandRegistry::dispatch_global(open, &Value::Null, Some(window), cx);
    }

    fn open_project(&self, folder: &Path, window: &mut Window, cx: &mut App) {
        let args = json!({ "folder": folder });
        let _ = CommandRegistry::dispatch_global(projects::OPEN_FOLDER, &args, Some(window), cx);
    }

    fn projects_folder(&self, cx: &App) -> PathBuf {
        projects::picker_folder(cx)
    }

    fn choose_folder(&self, chosen: Box<dyn FnOnce(PathBuf, &mut App)>, cx: &mut App) {
        projects::choose_folder("source-control-clone-parent", cx, chosen);
    }

    fn askpass_helper(&self) -> Option<PathBuf> {
        std::env::current_exe().ok()
    }

    fn choose_git(&self, _: &mut Window, cx: &mut App) {
        let Some(dialogs) = cx.try_global::<FileDialogService>() else {
            return;
        };
        let backend = Arc::clone(dialogs.backend());
        let prompt = "source-control-choose-git";
        let text = cx
            .global::<I18nHandle>()
            .0
            .read(cx)
            .get(prompt)
            .into_owned();
        let request = OpenFileRequest {
            role: FileDialogRole::Custom("git"),
            prompt_ftl: prompt.into(),
            filters: Vec::new(),
            multiple: false,
            initial_dir: None,
        };
        backend.open_files(
            request,
            PathBuf::new(),
            text.into(),
            cx,
            Box::new(|outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let settings = cx.try_global::<SettingsHandle>().map(|it| it.0.clone());
                if let (Some(git), Some(settings)) = (paths.first(), settings) {
                    let git = SettingValue::Text(git.to_string_lossy().into_owned());
                    settings.update(cx, |settings, cx| {
                        let _ = settings.set(ids::SCM_GIT_PATH, git, cx);
                    });
                }
            }),
        );
    }
}

/// A folder as Settings › Trusted folders holds it.
fn trust_entry(folder: &Path) -> String {
    let real = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    real.to_string_lossy().into_owned()
}

fn relative_name(path: &Path, folder: &Path) -> String {
    let path = path.strip_prefix(folder).unwrap_or(path);
    path.to_string_lossy().into_owned()
}

fn is_unsaved(id: DocumentId, cx: &App) -> bool {
    let is_dirty = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).session(id, cx))
        .is_some_and(|session| session.is_dirty());
    is_dirty || has_unapplied_work(id, cx)
}

/// `fs::canonicalize` gives `\\?\` paths on Windows, which Git doesn't take as a working folder.
fn real_path(path: &Path) -> PathBuf {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !cfg!(windows) {
        return real;
    }
    let text = real.to_string_lossy();
    match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => PathBuf::from(format!(r"\\{share}")),
        (None, Some(local)) => PathBuf::from(local),
        (None, None) => real,
    }
}

fn project_folder(cx: &App) -> Option<PathBuf> {
    let projects = cx.try_global::<ProjectsHandle>()?.0.read(cx);
    Some(real_path(projects.root(MAIN)?))
}

fn open_files(cx: &App) -> Vec<(DocumentId, PathBuf)> {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return Vec::new();
    };
    let workspace = workspace.0.read(cx);
    workspace
        .open_documents()
        .iter()
        .filter_map(|id| Some((*id, real_path(workspace.destination(*id)?))))
        .collect()
}

fn git_path(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let path = settings.text(ids::SCM_GIT_PATH, MAIN);
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn follow_open_files(source_control: &gpui::Entity<SourceControl>, cx: &mut App) {
    let active = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_document());
    let files = open_files(cx);
    let current = files.iter().find(|(id, _)| Some(*id) == active);
    let current = current.map(|(_, path)| path.clone());
    let files = files.into_iter().map(|(_, path)| path).collect();
    source_control.update(cx, |it, cx| it.set_open_files(files, current, cx));
}

/// Installs the Source control panel and keeps it on the open project, documents and settings.
pub(crate) fn install(cx: &mut App) {
    let mut git = GitEngine::new();
    git.set_git(git_path(cx));
    let source_control = cx.new(|cx| SourceControl::new(Rc::new(AppAround), git, cx));
    cx.set_global(SourceControlHandle(source_control.clone()));
    install_source_control_commands(cx);
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
            panels.register(SourceControlPanelRegistration);
        });
    }
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|it| it.0.clone()) {
        let it = source_control.clone();
        cx.observe(&projects, move |_, cx| {
            let folder = project_folder(cx);
            it.update(cx, |it, cx| it.set_folder(folder, cx));
        })
        .detach();
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) {
        let it = source_control.clone();
        cx.observe(&workspace, move |_, cx| follow_open_files(&it, cx))
            .detach();
    }
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) {
        cx.subscribe(&settings, move |_, event: &SettingsChanged, cx| {
            let changed = |id| event.full_reload || event.changed_ids.contains(&id);
            if changed(ids::SCM_GIT_PATH) {
                let path = git_path(cx);
                source_control.update(cx, |it, cx| it.set_git_path(path, cx));
            } else if changed(ids::TRUST_FOLDERS) {
                source_control.update(cx, |it, cx| it.update_engines(cx));
            }
        })
        .detach();
    }
}
