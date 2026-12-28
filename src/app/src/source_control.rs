use std::collections::{BTreeMap, HashSet};
use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, AppContext as _, BorrowAppContext as _, Entity, Task, Window};
use hikari_accounts::github_clone::GitHubCloneClient;
use hikari_accounts_ui::AccountHandle;
use hikari_document::{BackgroundLoadOptions, DocumentId, LineId, Selection};
use hikari_i18n::FluentArgs;
use hikari_package_info::{PackageKind, detect_current_package_kind};
use hikari_panel_explorer::{
    EXPLORER_PANEL_NAME, refresh_explorers_for_repository, reveal_in_explorer,
};
use hikari_panel_grid::{RowNotes, grid_action_lines};
use hikari_seams::CredentialStore;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, I18nHandle,
    LocaleChanged, LogNoticeRequest, LogSeverity, OpenFileRequest, PanelAction,
    PanelRegistrationStore, ProjectChanged, ProjectsHandle, SettingRowExtra, SettingsChanged,
    SettingsHandle, WorkspaceHandle, apply_unapplied_work, command_window, commit_pending_edits,
    post_notice, register_setting_row_extra, request_panel_in, show_line_in_grid, status_bar_in,
};
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::hosts::sign_in::HostSignIns;
use hikari_vcs::hosts::transport::HttpsTransport;
use hikari_vcs::{GitEngine, GitPlace, GitVersion, MIN_GIT_VERSION};
use hikari_vcs_panel::accounts::{Accounts, AccountsHandle, AccountsPage, saved_instances};
use hikari_vcs_panel::source_control::{AiQuestion, FolderChosen, KeptFromAi, Trash};
use hikari_vcs_panel::{
    GitHubCloneSettingsSection, GitState, PANEL_PULL_REQUESTS, PANEL_SOURCE_CONTROL, PullRequests,
    PullRequestsChanged, PullRequestsHandle, PullRequestsPanelRegistration, RepositoryChanged,
    SourceControl, SourceControlApp, SourceControlHandle, SourceControlPanelRegistration, Tab,
    install_line_history, install_row_marks, install_source_control_commands, install_thread_marks,
    last_change_of_line, status_actions,
};
use hikari_workspace::explorer::{FileKind, classify};
use hikari_workspace::folder_trusted;
use serde_json::{Value, json};

use crate::api_host::tell_repository_changed;
use crate::document_commands::{SaveFailure, save_and_then};
use crate::lifecycle::ask_to_trust;
use crate::{ai_questions, background_open, file_bars, panels, projects};

const ANY_WINDOW: WindowId = WindowId(0);

pub(crate) struct AppAround;

impl SourceControlApp for AppAround {
    fn is_trusted(&self, folder: &Path, cx: &App) -> bool {
        let Some(settings) = cx.try_global::<SettingsHandle>() else {
            return false;
        };
        let folders = settings.0.read(cx).list(ids::TRUST_FOLDERS, ANY_WINDOW);
        let is_trusted = |folder: &str| folder_trusted(folder, &folders, cfg!(windows));
        is_trusted(&folder.to_string_lossy()) || is_trusted(&verbatim(folder))
    }

    fn ask_to_trust(&self, folder: &Path, cx: &mut App) {
        ask_to_trust(&projects::real_folder(folder), cx);
    }

    fn trust_folder(&self, folder: &Path, cx: &mut App) {
        projects::trust(&projects::real_folder(folder), cx);
    }

    fn is_unsaved(&self, id: DocumentId, cx: &App) -> bool {
        file_bars::has_unsaved_work(id, cx)
    }

    fn finish_edits(&self, cx: &mut App) {
        commit_pending_edits(cx);
    }

    fn save_document(&self, id: DocumentId, cx: &mut App) -> Task<bool> {
        if !apply_unapplied_work(id, cx) {
            return Task::ready(false);
        }
        let (answer, answered) = oneshot::channel();
        let saved = move |saved: Result<Value, SaveFailure>, cx: &mut App| {
            if let Err(SaveFailure::Refused(error)) = &saved {
                let i18n = cx.global::<I18nHandle>().0.read(cx);
                let title = i18n.get("source-control-save-failed").into_owned();
                let notice = LogNoticeRequest::new(LogSeverity::Error, title, error.to_string());
                post_notice(cx, notice);
            }
            let _ = answer.send(saved.is_ok());
        };
        save_and_then(id, None, Box::new(saved), cx);
        cx.spawn(async move |_| answered.await.unwrap_or(false))
    }

    fn note_removed(&self, documents: Vec<DocumentId>, cx: &mut App) {
        file_bars::note_removed_by_git(documents, cx);
    }

    fn reload_changed(&self, documents: Vec<DocumentId>, cx: &mut App) {
        file_bars::reload_changed(documents, cx);
    }

    fn trash(&self) -> Trash {
        Arc::new(|path| trash::delete(path).map_err(io::Error::other))
    }

    fn shown_lines(&self, cx: &App) -> Option<HashSet<LineId>> {
        grid_action_lines(cx)
    }

    fn load_options(&self) -> BackgroundLoadOptions {
        background_open::load_options()
    }

    fn open_file(&self, path: &Path, window: &mut Window, cx: &mut App) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let command = match classify(&name) {
            FileKind::Subtitles if show_open_tab(path, None, window, cx) => return,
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

    fn open_at_line(&self, path: &Path, index: usize, window: &mut Window, cx: &mut App) {
        if show_open_tab(path, Some(index), window, cx) {
            return;
        }
        let args = json!({ "file": path, "row": index });
        let _ = CommandRegistry::dispatch_global("GLOBAL_OPEN_SUBS", &args, Some(window), cx);
    }

    fn show_in_folder(&self, path: &Path, cx: &mut App) {
        cx.reveal_path(path);
    }

    fn show_in_explorer(&self, path: &Path, window: &mut Window, cx: &mut App) {
        let Some(shell) = command_window(Some(&*window), cx) else {
            return;
        };
        if request_panel_in(shell, EXPLORER_PANEL_NAME, PanelAction::Show, cx) {
            let path = path.to_path_buf();
            cx.defer(move |cx| reveal_in_explorer(shell, &path, cx));
        }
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

    fn driver_program(&self) -> Option<PathBuf> {
        match detect_current_package_kind().kind {
            PackageKind::AppImage => env::var_os("APPIMAGE").map(PathBuf::from),
            PackageKind::Flatpak => None,
            _ => env::current_exe().ok(),
        }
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

    fn can_ask_ai(&self, cx: &App) -> bool {
        ai_questions::can_ask(cx)
    }

    fn kept_from_ai(&self, repository: &Path, project: Option<&Path>, cx: &App) -> KeptFromAi {
        ai_questions::kept_from_ai(repository, project, cx)
    }

    fn ask_ai(&self, question: AiQuestion, cx: &mut App) -> Task<Result<String, String>> {
        ai_questions::ask(question, cx)
    }
}

/// `folder`, which is a real path, the way `fs::canonicalize` writes it on Windows.
fn verbatim(folder: &Path) -> String {
    let folder = folder.to_string_lossy();
    match folder.strip_prefix(r"\\") {
        Some(share) => format!(r"\\?\UNC\{share}"),
        None => format!(r"\\?\{folder}"),
    }
}

fn show_open_tab(path: &Path, row: Option<usize>, window: &Window, cx: &mut App) -> bool {
    let shell = command_window(Some(window), cx);
    let source_control = cx.try_global::<SourceControlHandle>();
    let workspace = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone());
    let document = source_control
        .zip(shell)
        .and_then(|(it, shell)| it.0.read(cx).document_at(shell, path));
    let (Some(document), Some(workspace)) = (document, workspace) else {
        return false;
    };
    let session = workspace.read(cx).session_entity(document);
    let line = session.zip(row).and_then(|(session, row)| {
        let line = session.read(cx).document().lines().nth(row)?.id;
        Some((session, line))
    });
    if let Some((session, line)) = &line {
        session.update(cx, |session, cx| {
            session.set_selection(Selection::single(*line), cx);
        });
    }
    workspace.update(cx, |workspace, cx| workspace.set_active(document, cx));
    let shown_in = workspace.read(cx).window_of(document);
    if let Some(other) = shown_in.filter(|_| shown_in != shell) {
        projects::activate(other, cx);
    }
    if let Some((_, line)) = line {
        show_line_in_grid(document, line, cx);
    }
    true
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

/// Shows each window its own repository in its status bar and side bars.
fn show_status(source_control: &Entity<SourceControl>, cx: &mut App) {
    let windows: Vec<WindowId> = source_control.read(cx).windows().collect();
    for window in windows {
        let actions = status_actions(source_control, window, cx);
        if let Some(bar) = status_bar_in(window, cx) {
            bar.update(cx, |bar, cx| bar.set_actions(actions, cx));
        }
        let current = source_control.read(cx).current(window);
        let changed = current.map_or(0, |repo| repo.groups.changed_files);
        let pull_requests = cx.try_global::<PullRequestsHandle>();
        let waiting = pull_requests.map_or(0, |it| it.0.read(cx).waiting(window, cx));
        if let Some(dock) = panels::dock(window, cx) {
            dock.update(cx, |dock, cx| {
                dock.set_badge(PANEL_SOURCE_CONTROL, changed, cx);
                dock.set_badge(PANEL_PULL_REQUESTS, waiting, cx);
            });
        }
    }
}

pub(crate) fn follow_files(cx: &mut App) {
    if let Some(source_control) = cx.try_global::<SourceControlHandle>().cloned() {
        source_control.0.update(cx, |it, cx| it.begin_use(cx));
    }
}

/// Looks for new commits and pull requests.
pub(crate) fn window_got_focus(cx: &mut App) {
    let Some(source_control) = cx
        .try_global::<SourceControlHandle>()
        .map(|it| it.0.clone())
    else {
        return;
    };
    source_control.update(cx, |it, _| it.app_got_focus());
    if let Some(pull_requests) = cx.try_global::<PullRequestsHandle>().cloned() {
        pull_requests.0.update(cx, |it, cx| it.app_got_focus(cx));
    }
    show_status(&source_control, cx);
}

fn follow_auto_fetch(source_control: &Entity<SourceControl>, cx: &mut App) {
    let settings = cx.try_global::<SettingsHandle>();
    let is_on = settings.is_some_and(|it| {
        it.0.read(cx)
            .boolean(ids::SCM_FETCH_AUTOMATICALLY, ANY_WINDOW)
    });
    source_control.update(cx, |it, cx| it.set_fetches_by_itself(is_on, cx));
}

fn follow_notifications(pull_requests: &Entity<PullRequests>, cx: &mut App) {
    let settings = cx.try_global::<SettingsHandle>();
    let is_on =
        settings.is_some_and(|it| it.0.read(cx).boolean(ids::SCM_NOTIFICATIONS, ANY_WINDOW));
    pull_requests.update(cx, |it, _| it.set_notifies(is_on));
}

fn install_pull_requests(
    source_control: &Entity<SourceControl>,
    accounts: &Entity<Accounts>,
    cx: &mut App,
) -> Entity<PullRequests> {
    let (it, accounts) = (source_control.clone(), accounts.clone());
    let pull_requests = cx.new(|cx| PullRequests::new(it, accounts, cx));
    cx.set_global(PullRequestsHandle(pull_requests.clone()));
    let it = source_control.clone();
    cx.observe(&pull_requests, move |_, cx| show_status(&it, cx))
        .detach();
    install_thread_marks(&pull_requests, cx);
    follow_notifications(&pull_requests, cx);
    pull_requests
}

fn git_row(source_control: &Entity<SourceControl>, cx: &App) -> SettingRowExtra {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let with_version = |id, version: &GitVersion| {
        let mut args = FluentArgs::new();
        args.set("version", version.to_string());
        args.set("needed", MIN_GIT_VERSION.to_string());
        i18n.runtime().format(id, &args)
    };
    let source_control = source_control.read(cx);
    let note = match source_control.git() {
        GitState::Checking => String::new(),
        GitState::Ready(version) => match source_control.git_place() {
            Some(GitPlace::At(program)) => {
                let mut args = FluentArgs::new();
                args.set("version", version.to_string());
                args.set("path", program.to_string_lossy().into_owned());
                i18n.runtime()
                    .format("source-control-options-git-at", &args)
            }
            _ => with_version("source-control-options-git-bundled", version),
        },
        GitState::TooOld(version) => with_version("source-control-git-too-old", version),
        GitState::Missing => i18n.get("source-control-git-missing").into_owned(),
    };
    SettingRowExtra {
        note: note.into(),
        button: i18n.get("source-control-choose-git").into_owned().into(),
        on_click: Rc::new(|window, cx| AppAround.choose_git(window, cx)),
    }
}

fn install_accounts(hosts: Hosts, cx: &mut App) -> Entity<Accounts> {
    let accounts = cx.new(|_| Accounts::new(hosts));
    cx.set_global(AccountsHandle(accounts.clone()));
    let saved = saved_instances(cx);
    accounts.update(cx, |it, cx| it.read_saved(&saved, cx));
    if let Some(account) = cx.try_global::<AccountHandle>().map(|a| a.0.clone()) {
        account.update(cx, |ctrl, cx| {
            ctrl.set_git_sites_section_builder(
                Rc::new(|_, cx| cx.new(AccountsPage::new).into()),
                cx,
            );
        });
    }
    accounts
}

/// The Git that the Windows package has beside the program.
fn bundled_git() -> Option<PathBuf> {
    let program = env::current_exe().ok().filter(|_| cfg!(windows))?;
    Some(program.parent()?.join("git/cmd/git.exe"))
}

/// Installs the Source control panel and keeps it on the open project, documents and settings.
pub(crate) fn install(
    credentials: Arc<dyn CredentialStore>,
    user_folder: Option<&Path>,
    cx: &mut App,
) {
    let mut git = GitEngine::new();
    git.set_git(git_path(cx));
    git.set_bundled_git(bundled_git());
    let source_control = cx.new(|cx| SourceControl::new(Rc::new(AppAround), git, cx));
    let locks = user_folder.map_or_else(env::temp_dir, Path::to_path_buf);
    let sign_ins = HostSignIns::new(credentials, locks.join("sign-ins"));
    let hosts = Hosts::new(Arc::new(HttpsTransport::new()), Arc::new(sign_ins));
    source_control.update(cx, |it, _| it.set_hosts(hosts.clone()));
    if let Some(account) = cx.try_global::<AccountHandle>().map(|a| a.0.clone()) {
        let gh_clone = Arc::new(GitHubCloneClient::new(account.read(cx).client()));
        let initial_login = account
            .read(cx)
            .profile()
            .map(|profile| profile.github_login.clone());
        source_control.update(cx, |it, cx| {
            it.set_github_clone(Arc::clone(&gh_clone));
            it.set_github_account(initial_login, cx);
        });
        let sc_for_account = source_control.clone();
        cx.observe(&account, move |account, cx| {
            let login = account
                .read(cx)
                .profile()
                .map(|profile| profile.github_login.clone());
            sc_for_account.update(cx, |it, cx| it.set_github_account(login, cx));
        })
        .detach();
        let sc_for_settings = source_control.clone();
        account.update(cx, |ctrl, cx| {
            ctrl.set_github_clone_section_builder(
                Rc::new(move |_, cx| {
                    let sc = sc_for_settings.clone();
                    let client = Arc::clone(&gh_clone);
                    cx.new(|cx| GitHubCloneSettingsSection::new(sc, client, cx))
                        .into()
                }),
                cx,
            );
        });
    }
    let accounts = install_accounts(hosts, cx);
    cx.set_global(SourceControlHandle(source_control.clone()));
    let pull_requests = install_pull_requests(&source_control, &accounts, cx);
    install_source_control_commands(cx);
    install_row_marks(&source_control, cx);
    install_line_history(cx);
    cx.set_global(RowNotes(last_change_of_line));
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
            panels.register(SourceControlPanelRegistration);
            panels.register(PullRequestsPanelRegistration);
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
        cx.observe(&workspace, move |_, cx| {
            follow_tabs(&it, cx);
            show_status(&it, cx);
        })
        .detach();
    }
    if let Some(i18n) = cx.try_global::<I18nHandle>().map(|it| it.0.clone()) {
        let it = source_control.clone();
        cx.subscribe(&i18n, move |_, _: &LocaleChanged, cx| show_status(&it, cx))
            .detach();
    }
    cx.subscribe(&source_control, |_, RepositoryChanged(root), cx| {
        tell_repository_changed("vcs.changed", root, cx);
        refresh_explorers_for_repository(root, cx);
    })
    .detach();
    cx.subscribe(&pull_requests, |_, PullRequestsChanged(root), cx| {
        tell_repository_changed("hosts.pull_requests_changed", root, cx);
    })
    .detach();
    let mut last_git = source_control.read(cx).git().clone();
    cx.observe(&source_control, move |it, cx| {
        show_status(&it, cx);
        let git = it.read(cx).git();
        if *git != last_git {
            last_git = git.clone();
            cx.refresh_windows();
        }
    })
    .detach();
    let it = source_control.clone();
    register_setting_row_extra(ids::SCM_GIT_PATH, move |cx| git_row(&it, cx), cx);
    follow_auto_fetch(&source_control, cx);
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) {
        cx.subscribe(&settings, move |_, event: &SettingsChanged, cx| {
            let changed = |id| event.full_reload || event.changed_ids.contains(&id);
            if changed(ids::SCM_GIT_PATH) {
                let path = git_path(cx);
                source_control.update(cx, |it, cx| it.set_git_path(path, cx));
            }
            if changed(ids::SCM_FETCH_AUTOMATICALLY) {
                follow_auto_fetch(&source_control, cx);
            }
            if changed(ids::SCM_NOTIFICATIONS) {
                follow_notifications(&pull_requests, cx);
            }
            if changed(ids::HOSTS_INSTANCES) {
                let saved = saved_instances(cx);
                accounts.update(cx, |it, cx| it.read_saved(&saved, cx));
            }
            if changed(ids::TRUST_FOLDERS) {
                source_control.update(cx, |it, cx| it.update_engines(cx));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px, size};
    use hikari_accounts_ui::{
        ACCOUNT_GIT_SITES_SECTION_ID, ACCOUNT_PRIVACY_SECTION_ID, ACCOUNT_PROFILE_SECTION_ID,
        ACCOUNT_SETTINGS_PAGE_ID, AccountHandle,
    };
    use hikari_seams::{CredentialStore, ServiceError};
    use hikari_settings::Defaults;
    use hikari_settings_ui::{SettingsPanelView, SidebarEntryKind};
    use hikari_shell::{
        I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, SettingsPageId,
        SettingsPageRegistry, ensure_theme_initialized, install_shell_globals,
    };
    use hikari_vcs_panel::accounts::ACCOUNTS_PAGE;

    use super::*;

    struct EmptyCredentialStore;

    impl CredentialStore for EmptyCredentialStore {
        fn read(&self, _: &str, _: &str) -> Result<Option<String>, ServiceError> {
            Ok(None)
        }

        fn write(&self, _: &str, _: &str, _: &str) -> Result<(), ServiceError> {
            Ok(())
        }

        fn remove(&self, _: &str, _: &str) -> Result<bool, ServiceError> {
            Ok(false)
        }
    }

    #[gpui::test]
    fn accounts_and_source_control_merge_into_single_account_settings_page(
        cx: &mut TestAppContext,
    ) {
        let (settings, i18n) = cx.update(|cx| {
            install_shell_globals(cx);
            ensure_theme_initialized(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings.clone()));
            cx.set_global(I18nHandle(i18n.clone()));
            crate::accounts::install(None, "0.1.0-test", cx);
            install(Arc::new(EmptyCredentialStore), None, cx);
            (settings, i18n)
        });

        cx.update(|cx| {
            let registry = cx.global::<SettingsPageRegistry>();
            assert!(registry.contains(&SettingsPageId::new(ACCOUNT_SETTINGS_PAGE_ID)));
            assert!(!registry.contains(&SettingsPageId::new(ACCOUNTS_PAGE)));
            let meta = registry
                .meta(&SettingsPageId::new(ACCOUNT_SETTINGS_PAGE_ID))
                .expect("account page");
            let section_ids: Vec<&str> = meta.sections.iter().map(|s| s.id.as_ref()).collect();
            assert_eq!(
                section_ids,
                [
                    ACCOUNT_PROFILE_SECTION_ID,
                    ACCOUNT_GIT_SITES_SECTION_ID,
                    ACCOUNT_PRIVACY_SECTION_ID,
                ]
            );
            assert!(
                cx.global::<AccountHandle>()
                    .0
                    .read(cx)
                    .extensions()
                    .git_sites_section_builder
                    .is_some()
            );
        });

        let (panel, vcx) =
            cx.add_window_view(move |_, cx| SettingsPanelView::new(settings, i18n, cx));
        vcx.simulate_resize(size(px(960.0), px(640.0)));
        panel.update(vcx, |panel, cx| panel.select_page(ACCOUNTS_PAGE, cx));
        for _ in 0..10 {
            vcx.run_until_parked();
            if vcx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
                break;
            }
        }

        panel.read_with(vcx, |panel, cx| {
            assert_eq!(panel.active_page(), ACCOUNT_SETTINGS_PAGE_ID);
            assert_eq!(panel.active_section(), Some(ACCOUNT_GIT_SITES_SECTION_ID));
            let pages: Vec<String> = panel
                .sidebar_entries(cx)
                .into_iter()
                .filter_map(|entry| match entry.kind {
                    SidebarEntryKind::Page { page_id, .. }
                        if page_id == ACCOUNT_SETTINGS_PAGE_ID || page_id == ACCOUNTS_PAGE =>
                    {
                        Some(page_id)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(pages, [ACCOUNT_SETTINGS_PAGE_ID]);
            let tops = panel.page_state().read(cx).section_tops.borrow();
            assert!(tops.contains_key(ACCOUNT_PROFILE_SECTION_ID));
            assert!(tops.contains_key(ACCOUNT_GIT_SITES_SECTION_ID));
            assert!(tops.contains_key(ACCOUNT_PRIVACY_SECTION_ID));
        });
    }
}
