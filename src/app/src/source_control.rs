use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::{env, fs};

use gpui::{App, AppContext as _, BorrowAppContext as _, Entity, Window};
use hikari_document::DocumentId;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, I18nHandle,
    LogNoticeRequest, LogSeverity, OpenFileRequest, PanelRegistrationStore, ProjectChanged,
    ProjectsHandle, SettingsChanged, SettingsHandle, WorkspaceHandle, apply_unapplied_work,
    command_window, commit_pending_edits, has_unapplied_work, post_notice, window_project,
};
use hikari_vcs::GitEngine;
use hikari_vcs_panel::source_control::{FolderChosen, Trash};
use hikari_vcs_panel::{
    SourceControl, SourceControlApp, SourceControlHandle, SourceControlPanelRegistration, Tab,
    install_source_control_commands,
};
use hikari_workspace::explorer::{FileKind, classify};
use hikari_workspace::folder_trusted;
use serde_json::{Value, json};

use crate::document_commands::{SaveFailure, try_save_document};
use crate::{file_bars, projects};

const ANY_WINDOW: WindowId = WindowId(0);

struct AppAround;

impl SourceControlApp for AppAround {
    fn is_trusted(&self, folder: &Path, cx: &App) -> bool {
        let Some(settings) = cx.try_global::<SettingsHandle>() else {
            return false;
        };
        let folders = settings.0.read(cx).list(ids::TRUST_FOLDERS, ANY_WINDOW);
        let is_trusted = |folder: &str| folder_trusted(folder, &folders, cfg!(windows));
        is_trusted(&folder.to_string_lossy()) || is_trusted(&verbatim(folder))
    }

    fn trust_folder(&self, folder: &Path, window: &mut Window, cx: &mut App) {
        let shell = command_window(Some(&*window), cx);
        let project = shell.and_then(|shell| window_project(shell, cx));
        if project.is_some_and(|project| trust_entry(&project.root) == trust_entry(folder)) {
            let trust = projects::TRUST;
            let _ = CommandRegistry::dispatch_global(trust, &Value::Null, Some(window), cx);
            return;
        }
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) else {
            return;
        };
        let mut folders = settings.read(cx).list(ids::TRUST_FOLDERS, ANY_WINDOW);
        folders.push(trust_entry(folder));
        settings.update(cx, |settings, cx| {
            let _ = settings.set(ids::TRUST_FOLDERS, SettingValue::List(folders), cx);
            settings.flush();
        });
    }

    fn is_unsaved(&self, id: DocumentId, cx: &App) -> bool {
        let is_dirty = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|workspace| workspace.0.read(cx).session(id, cx))
            .is_some_and(|session| session.is_dirty());
        is_dirty || has_unapplied_work(id, cx)
    }

    fn finish_edits(&self, cx: &mut App) {
        commit_pending_edits(cx);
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

    fn reload_changed(&self, documents: Vec<DocumentId>, cx: &mut App) {
        file_bars::reload_changed(documents, cx);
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

    fn choose_folder(&self, chosen: FolderChosen, cx: &mut App) {
        projects::choose_folder("source-control-clone-parent", cx, chosen);
    }

    fn askpass_helper(&self) -> Option<PathBuf> {
        let program = env::current_exe().ok()?;
        let start = env::var_os("APPDIR").map(|folder| PathBuf::from(folder).join("AppRun"));
        let is_app_image = |start: &PathBuf| {
            let folder = start.parent();
            folder.is_some_and(|folder| program.starts_with(folder)) && start.exists()
        };
        // Git runs the helper with the system's libraries, and only AppRun puts HikariSub's back.
        Some(start.filter(is_app_image).unwrap_or(program))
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

/// `folder`, which is a real path, the way `fs::canonicalize` writes it on Windows.
fn verbatim(folder: &Path) -> String {
    let folder = folder.to_string_lossy();
    match folder.strip_prefix(r"\\") {
        Some(share) => format!(r"\\?\UNC\{share}"),
        None => format!(r"\\?\{folder}"),
    }
}

fn git_path(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let path = settings.text(ids::SCM_GIT_PATH, ANY_WINDOW);
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn follow_tabs(source_control: &Entity<SourceControl>, cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let mut windows: BTreeMap<WindowId, (Vec<Tab>, Option<DocumentId>)> = source_control
        .read(cx)
        .windows()
        .map(|window| (window, (Vec::new(), workspace.last_document_in(window))))
        .collect();
    for &document in workspace.open_documents() {
        let window = workspace.window_of(document);
        if let (Some(window), Some(path)) = (window, workspace.destination(document)) {
            let of_window = || (Vec::new(), workspace.last_document_in(window));
            let (tabs, _) = windows.entry(window).or_insert_with(of_window);
            let path = path.to_path_buf();
            tabs.push(Tab { document, path });
        }
    }
    source_control.update(cx, |it, cx| {
        for (window, (tabs, current)) in windows {
            it.set_tabs(window, tabs, current, cx);
        }
    });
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
        cx.subscribe(
            &projects,
            move |projects, &ProjectChanged { window }, cx| {
                let project = projects.read(cx).root(window).map(Path::to_path_buf);
                it.update(cx, |it, cx| it.set_project(window, project, cx));
            },
        )
        .detach();
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) {
        let it = source_control.clone();
        cx.observe(&workspace, move |_, cx| follow_tabs(&it, cx))
            .detach();
    }
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) {
        cx.subscribe(&settings, move |_, event: &SettingsChanged, cx| {
            let changed = |id| event.full_reload || event.changed_ids.contains(&id);
            if changed(ids::SCM_GIT_PATH) {
                let path = git_path(cx);
                source_control.update(cx, |it, cx| it.set_git_path(path, cx));
            }
            if changed(ids::TRUST_FOLDERS) {
                source_control.update(cx, |it, cx| it.update_engines(cx));
            }
        })
        .detach();
    }
}
