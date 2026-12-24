use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, BorrowAppContext as _, Entity, Global, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_os_hooks::is_remote_drive;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_settings_ui::open_settings_page;
use hikari_shell::{
    BarCommand, CommandAvailability, CommandError, CommandRegistry, FileDialogOutcome,
    FileDialogRole, FileDialogService, ForwardedLaunchQueue, ForwardedRequest, I18nHandle,
    InlineBarAction, InlineBarSeverity, InlineBarSpec, LastDirMemory, LogNoticeRequest,
    LogSeverity, OpenFolderRequest, OpenProject, ProjectsHandle, PushButtonKind, SettingsChanged,
    SettingsHandle, TabId, ToastHandle, ToastLevel, WorkspaceEntity, WorkspaceHandle,
    active_project, command_window, document_settings_window, inline_bar_order, load_project_tier,
    path_to_file_url, post_notice, register_inline_bar_source, set_project_trusted,
    tell_unreadable_settings, window_project,
};
use hikari_workspace::project_credentials::ProjectCredentials;
use hikari_workspace::project_file::ProjectFile;
use hikari_workspace::project_keys::resolve_project_key;
use hikari_workspace::{
    FolderPlace, RecentFiles, RecentKind, WindowRequest, behind_drive, folder_trusted, native_path,
    nearest_project_root, place_folder, project_key, project_name, same_path,
};
use serde_json::{Value, json};

use crate::lifecycle::session::project_tabs;
use crate::lifecycle::{Wording, after_review, ask_to_trust, review_tabs_then};
use crate::tab_menu::window_arg;

pub(crate) const OPEN_FOLDER: &str = "GLOBAL_OPEN_FOLDER";
pub(crate) const CLOSE_PROJECT: &str = "GLOBAL_CLOSE_PROJECT";
const LAST_TABS: &str = "project.last_tabs";
const REOPEN_TABS: &str = "project.reopen_tabs";
const TRUST: &str = "project.trust";
const RELOAD: &str = "project.reload";
const TRUST_NOT_NOW: &str = "project.trust_not_now";
const KEY_VALUES_SETTINGS: &str = "project.key_values_settings";
const KEY_VALUES_CLOSE: &str = "project.key_values_close";
const OFFER_OPEN: &str = "project.offer_open";
const OFFER_CLOSE: &str = "project.offer_close";
const MAIN: WindowId = WindowId(0);

struct Projects {
    recent: RecentFiles,
    user_folder: Option<PathBuf>,
    seen: HashMap<DocumentId, (Option<PathBuf>, WindowId)>,
    bars: HashMap<WindowId, BarState>,
}

impl Global for Projects {}

/// qt-final `Main.qml`'s projectTrustBar, projectKeyValuesBar and projectOfferBar for one window.
#[derive(Default)]
struct BarState {
    trust: Option<String>,
    trust_dismissed: Option<PathBuf>,
    key_values: Vec<String>,
    key_values_dismissed: Option<PathBuf>,
    offer: Option<(PathBuf, String)>,
}

/// The project bars a window shows now, with their text ready.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct ProjectBars {
    pub trust: Option<String>,
    pub key_values: Option<String>,
    pub offer: Option<String>,
}

fn update_bars(window: WindowId, cx: &mut App, f: impl FnOnce(&mut BarState)) {
    cx.update_global::<Projects, _>(|p, _| f(p.bars.entry(window).or_default()));
    cx.refresh_windows();
}

pub(crate) fn project_bars(window: WindowId, cx: &App) -> ProjectBars {
    let Some(state) = cx
        .try_global::<Projects>()
        .and_then(|p| p.bars.get(&window))
    else {
        return ProjectBars::default();
    };
    let root = projects(cx).and_then(|p| p.read(cx).root(window).map(Path::to_path_buf));
    let shown = |dismissed: &Option<PathBuf>| root.is_some() && *dismissed != root;
    ProjectBars {
        trust: state
            .trust
            .clone()
            .filter(|_| shown(&state.trust_dismissed)),
        key_values: (!state.key_values.is_empty() && shown(&state.key_values_dismissed)).then(
            || {
                tr(
                    cx,
                    "project-project-toml-holds-an-ai-0513fb6b",
                    &[("arg1", state.key_values.join(", "))],
                )
            },
        ),
        offer: state
            .offer
            .as_ref()
            .filter(|_| root.is_none())
            .map(|(_, name)| tr(cx, "project-this-file-is-in-the", &[("arg1", name.clone())])),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn tr(cx: &App, id: &str, args: &[(&str, String)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (key, value) in args {
        fluent.set(*key, value.clone());
    }
    i18n.0.read(cx).format(id, &fluent)
}

fn toast(level: ToastLevel, text: String, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push(level, text, None, cx);
        });
    }
}

fn projects(cx: &App) -> Option<Entity<hikari_shell::ProjectsEntity>> {
    cx.try_global::<ProjectsHandle>().map(|h| h.0.clone())
}

fn workspace(cx: &App) -> Option<Entity<WorkspaceEntity>> {
    cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
}

pub(crate) fn display(path: &Path) -> String {
    path.display().to_string()
}

fn canonical_folder(path: &Path) -> Option<PathBuf> {
    if !path.is_dir() {
        return None;
    }
    Some(fs::canonicalize(path).map_or_else(|_| path.to_path_buf(), without_prefix))
}

/// `path` as [`canonical_folder`] gives it, also when it isn't there yet.
pub(crate) fn real_folder(path: &Path) -> PathBuf {
    canonical_folder(path).unwrap_or_else(|| {
        if cfg!(windows) {
            std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
        } else {
            hikari_matroska::mux::resolved(path)
        }
    })
}

/// Windows adds `\\?\` to a resolved path. It stays where the path means another folder without it.
fn without_prefix(resolved: PathBuf) -> PathBuf {
    if !cfg!(windows) {
        return resolved;
    }
    let plain = PathBuf::from(native_path(&display(&resolved), true));
    let same = fs::canonicalize(&plain).is_ok_and(|again| again == resolved);
    if same { plain } else { resolved }
}

/// Where the drives that can lead to `root` lead. The others aren't asked: a network drive that is away can take long.
fn drive_target(root: &str) -> impl Fn(char) -> Option<String> + use<> {
    let on_share = root.starts_with(r"\\");
    let asked = RefCell::new(HashMap::new());
    move |drive| {
        let target = || {
            let leads = is_remote_drive(drive) == on_share;
            let root = leads.then(|| fs::canonicalize(format!(r"{drive}:\")).ok())?;
            root.map(|root| display(&root))
        };
        let mut asked = asked.borrow_mut();
        asked.entry(drive).or_insert_with(target).clone()
    }
}

/// What `path` leads to behind its drive, if one of `folders` can be there.
pub(crate) fn path_behind_drive(path: &str, folders: &[String]) -> Option<String> {
    behind_drive(path, |drive| {
        let remote = is_remote_drive(drive);
        let near = folders.iter().find(|f| f.starts_with(r"\\") == remote)?;
        drive_target(near)(drive)
    })
}

/// `root` as saved by beta.6, which kept the letter of a mapped drive, or with the `\\?\` prefix.
fn names_root(saved: &str, root: &str, target: impl Fn(char) -> Option<String>) -> bool {
    same_path(saved, root, true)
        || behind_drive(saved, target).is_some_and(|saved| same_path(&saved, root, true))
}

pub(crate) fn trusted(root: &Path, cx: &App) -> bool {
    TrustedFolders::of(cx).hold(root)
}

/// The Trusted folders as they are now, for work on another thread.
#[derive(Clone, Default)]
pub(crate) struct TrustedFolders(Vec<String>);

impl TrustedFolders {
    pub(crate) fn of(cx: &App) -> Self {
        let settings = cx.try_global::<SettingsHandle>();
        let folders = settings.map(|s| s.0.read(cx).list(ids::TRUST_FOLDERS, MAIN));
        Self(folders.unwrap_or_default())
    }

    pub(crate) fn hold(&self, folder: &Path) -> bool {
        let Self(folders) = self;
        let root = display(folder);
        if !cfg!(windows) {
            return folder_trusted(&root, folders, false);
        }
        folder_trusted(&root, folders, true) || {
            let target = drive_target(&root);
            let resolved: Vec<String> = folders
                .iter()
                .filter_map(|folder| behind_drive(folder, &target))
                .collect();
            folder_trusted(&root, &resolved, true)
        }
    }
}

fn post_file_notices(file: &ProjectFile, cx: &mut App) {
    tell_unreadable_settings(file, cx);
    let mut notices = Vec::new();
    for id in file.refused() {
        notices.push(tr(
            cx,
            "project-a-project-can-t-set",
            &[("arg1", id.clone())],
        ));
    }
    for id in file.credentials() {
        notices.push(tr(
            cx,
            "project-in-project-toml-looks-like",
            &[("arg1", id.clone())],
        ));
    }
    for text in notices {
        toast(ToastLevel::Warning, text, cx);
    }
}

fn store_recent(cx: &mut App) {
    let (paths, opened) = {
        let p = cx.global::<Projects>();
        (p.recent.entries().to_vec(), p.recent.opened_records())
    };
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |s, cx| {
            let _ = s.set(
                RecentKind::Projects.paths_setting_id(),
                SettingValue::List(paths),
                cx,
            );
            let _ = s.set(
                RecentKind::Projects.opened_setting_id(),
                SettingValue::List(opened),
                cx,
            );
            s.flush();
        });
    }
}

/// Binds `root` to `window`: the shell's project registry, its settings' project tier and the recent list.
fn bind(window: WindowId, root: &Path, cx: &mut App) {
    if cfg!(windows) {
        adopt_saved_tabs(root, cx);
    }
    cx.update_global::<Projects, _>(|p, _| {
        let root = display(root);
        if cfg!(windows) {
            let target = drive_target(&root);
            p.recent.prune(|saved| names_root(saved, &root, &target));
        }
        p.recent.add(root, Some(now_ms()));
    });
    store_recent(cx);
    if let Some(projects) = projects(cx) {
        let project = OpenProject {
            root: root.to_path_buf(),
            name: project_name(root),
            trusted: trusted(root, cx),
        };
        projects.update(cx, |p, cx| p.set_project(window, Some(project), cx));
    }
    if let Some(file) = load_project_tier(window, cx) {
        post_file_notices(&file, cx);
        update_bars(window, cx, |bars| bars.offer = None);
        refresh_bars(window, root, &file, cx);
    }
}

fn refresh_bars(window: WindowId, root: &Path, file: &ProjectFile, cx: &mut App) {
    let trust = trust_text(root, file, cx);
    let key_values = file.ai_key_names().values_found;
    update_bars(window, cx, |bars| {
        bars.trust = trust;
        bars.key_values = key_values;
    });
}

/// Reads the project's files again after an edit.
fn reload(window: WindowId, cx: &mut App) {
    let Some(root) = projects(cx).and_then(|p| p.read(cx).root(window).map(Path::to_path_buf))
    else {
        return;
    };
    if let Some(file) = load_project_tier(window, cx) {
        refresh_bars(window, &root, &file, cx);
        crate::automation_plugins::follow_window_projects(cx);
    }
}

/// qt-final `projectTrustReasons`: why an untrusted project wants trust.
fn trust_reasons(root: &Path, file: &ProjectFile) -> (bool, bool) {
    let scripts = root.join(".hikari").join("automation").is_dir() || file.has_table("plugins");
    let (credentials, _) = ProjectCredentials::new(root).keys();
    let keys = file.ai_key_names().by_provider.values().any(|name| {
        resolve_project_key(
            name,
            |var| std::env::var(var).ok().filter(|v| !v.is_empty()),
            &credentials,
        )
        .is_some()
    });
    (scripts, keys)
}

fn trust_text(root: &Path, file: &ProjectFile, cx: &App) -> Option<String> {
    if trusted(root, cx) {
        return None;
    }
    let name = project_name(root);
    Some(match trust_reasons(root, file) {
        (true, true) => tr(
            cx,
            "project-this-project-has-its-own-5d10113c",
            &[("arg1", name)],
        ),
        (false, true) => tr(
            cx,
            "project-this-project-has-its-own-b13f822f",
            &[("arg1", name)],
        ),
        (true, false) => tr(
            cx,
            "project-this-project-has-its-own-7bac3c1b",
            &[("arg1", name)],
        ),
        (false, false) => return None,
    })
}

/// Adds `folder` to Settings › Trusted folders.
pub(crate) fn trust(folder: &Path, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    if trusted(folder, cx) {
        return;
    }
    settings.update(cx, |settings, cx| {
        let mut folders = settings.list(ids::TRUST_FOLDERS, MAIN);
        folders.push(display(folder));
        let _ = settings.set(ids::TRUST_FOLDERS, SettingValue::List(folders), cx);
        settings.flush();
    });
}

/// Applies a change of Settings › Trusted folders to the open projects.
fn follow_trust(cx: &mut App) {
    let Some(registry) = projects(cx) else {
        return;
    };
    let changed: Vec<(WindowId, bool)> = registry
        .read(cx)
        .open_projects()
        .map(|(window, project)| (window, project.trusted, trusted(&project.root, cx)))
        .filter(|(_, before, now)| before != now)
        .map(|(window, _, now)| (window, now))
        .collect();
    for (window, now) in changed {
        set_project_trusted(window, now, cx);
        reload(window, cx);
    }
}

fn unbind(window: WindowId, cx: &mut App) {
    update_bars(window, cx, |bars| {
        bars.trust = None;
        bars.key_values.clear();
    });
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |s, cx| s.set_project(window, None, cx));
    }
    if let Some(projects) = projects(cx) {
        projects.update(cx, |p, cx| p.set_project(window, None, cx));
    }
}

/// qt-final `applySession`: the project a session saved for `window`, or none if its folder is gone.
pub(crate) fn restore_project(window: WindowId, folder: &str, cx: &mut App) {
    if !cx.has_global::<Projects>() {
        return;
    }
    let root = (!folder.is_empty())
        .then(|| canonical_folder(Path::new(folder)))
        .flatten();
    match root {
        Some(root) => bind(window, &root, cx),
        None => unbind(window, cx),
    }
}

fn window_documents(window: WindowId, cx: &App) -> Vec<DocumentId> {
    workspace(cx).map_or_else(Vec::new, |ws| ws.read(cx).documents_in(window).collect())
}

/// qt-final `windowEmpty`: no project, and no tab or one untouched new tab.
fn window_empty(window: WindowId, cx: &App) -> bool {
    if projects(cx).is_some_and(|p| p.read(cx).root(window).is_some()) {
        return false;
    }
    let docs = window_documents(window, cx);
    let Some(ws) = workspace(cx) else {
        return true;
    };
    if ws.read(cx).tabs_in(window).count() > docs.len() {
        return false;
    }
    match docs.as_slice() {
        [] => true,
        [only] => {
            let ws = ws.read(cx);
            ws.destination(*only).is_none()
                && !ws.is_loading(*only)
                && ws.session(*only, cx).is_none_or(|s| !s.is_dirty())
        }
        _ => false,
    }
}

pub(crate) fn activate(window: WindowId, cx: &mut App) {
    if let Some(handle) = crate::windows::handle_of(window, cx) {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

fn open_window_for(root: &Path, files: Vec<String>, cx: &mut App) {
    let request = ForwardedRequest {
        files: std::iter::once(display(root)).chain(files).collect(),
        window: hikari_shell::WindowRequest::Current,
        ..ForwardedRequest::default()
    };
    crate::windows::open_for(request, cx);
}

/// qt-final `Application::openFolder`. A new window also takes `files`, and the answer then says
/// `opening` instead of naming a window.
pub(crate) fn open_folder(
    path: &Path,
    window: WindowId,
    request: WindowRequest,
    files: Vec<String>,
    cx: &mut App,
) -> Value {
    let Some(root) = canonical_folder(path) else {
        let text = tr(cx, "project-is-not-a-folder", &[("arg1", display(path))]);
        toast(ToastLevel::Error, text, cx);
        return json!({ "ok": false });
    };
    let open = projects(cx).and_then(|p| p.read(cx).window_of(&root));
    let target = match place_folder(open.is_some(), window_empty(window, cx), request) {
        FolderPlace::Focus => open.unwrap_or(window),
        FolderPlace::Current => {
            bind(window, &root, cx);
            window
        }
        FolderPlace::NewWindow => {
            open_window_for(&root, files, cx);
            return json!({ "ok": true, "opening": true, "root": display(&root) });
        }
    };
    activate(target, cx);
    json!({ "ok": true, "window": target.0, "root": display(&root) })
}

fn pick_folder(window: WindowId, cx: &mut App) {
    choose_folder("project-open-folder", cx, move |folder, cx| {
        open_folder(&folder, window, WindowRequest::Default, Vec::new(), cx);
    });
}

/// Where the last project folder was picked.
pub(crate) fn picker_folder(cx: &App) -> PathBuf {
    let remembered = cx.try_global::<SettingsHandle>().and_then(|s| {
        s.0.read(cx).file_store().map(|store| {
            cx.global::<LastDirMemory>().resolve(
                FileDialogRole::Project,
                None,
                None,
                Some(store),
                MAIN,
            )
        })
    });
    remembered.unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

pub(crate) fn choose_folder(
    prompt: &'static str,
    cx: &mut App,
    chosen: impl FnOnce(PathBuf, &mut App) + 'static,
) {
    let initial = picker_folder(cx);
    let text = tr(cx, prompt, &[]);
    let backend = Arc::clone(cx.global::<FileDialogService>().backend());
    backend.open_folders(
        OpenFolderRequest {
            role: FileDialogRole::Project,
            prompt_ftl: prompt.into(),
            multiple: false,
            initial_dir: Some(initial.clone()),
        },
        initial,
        text.into(),
        cx,
        Box::new(move |outcome: FileDialogOutcome, cx: &mut App| {
            if let FileDialogOutcome::Selected(mut paths) = outcome
                && !paths.is_empty()
            {
                let folder = paths.swap_remove(0);
                remember_picker_folder(&folder, cx);
                chosen(folder, cx);
            }
        }),
    );
}

fn remember_picker_folder(folder: &Path, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let prefix = format!("{}\t", FileDialogRole::Project.key());
    let mut rows: Vec<String> = settings
        .read(cx)
        .list(ids::WORKSPACE_PICKER_FOLDERS, MAIN)
        .into_iter()
        .filter(|row| !row.starts_with(&prefix))
        .collect();
    rows.push(format!("{prefix}{}", path_to_file_url(folder)));
    settings.update(cx, |s, cx| {
        let _ = s.set(ids::WORKSPACE_PICKER_FOLDERS, SettingValue::List(rows), cx);
    });
}

fn tabs_file(root: &Path, cx: &App) -> Option<PathBuf> {
    let folder = cx.global::<Projects>().user_folder.clone()?;
    Some(
        folder
            .join("projects")
            .join(format!("{}.json", project_key(&display(root)))),
    )
}

/// Tabs saved under another spelling of `root` have another file name; the newest are copied to today's name.
fn adopt_saved_tabs(root: &Path, cx: &App) {
    let Some(file) = tabs_file(root, cx).filter(|file| !file.exists()) else {
        return;
    };
    let Some(saved) = file.parent().and_then(|folder| fs::read_dir(folder).ok()) else {
        return;
    };
    let root = display(root);
    let target = drive_target(&root);
    let newest = saved
        .flatten()
        .filter_map(|entry| {
            let session: Value = serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
            let project = session.pointer("/windows/0/project")?.as_str()?;
            let time = entry.metadata().and_then(|m| m.modified()).ok()?;
            names_root(project, &root, &target).then_some((time, session))
        })
        .max_by_key(|(time, _)| *time);
    let Some((_, mut session)) = newest else {
        return;
    };
    session["windows"][0]["project"] = root.into();
    if let Ok(bytes) = serde_json::to_vec_pretty(&session) {
        let _ = hikari_settings::write_file_atomically(&file, &bytes, None);
    }
}

fn keep_tabs(window: WindowId, root: &Path, cx: &mut App) {
    if let Some(file) = tabs_file(root, cx) {
        project_tabs::keep(window, &display(root), &file, cx);
    }
}

/// Keeps the tabs of every open project when the app closes, for Home's "Reopen last tabs".
pub(crate) fn keep_open_tabs(cx: &mut App) {
    let Some(projects) = projects(cx) else {
        return;
    };
    let open: Vec<(WindowId, PathBuf)> = projects
        .read(cx)
        .projects()
        .map(|(window, project)| (window, project.root.clone()))
        .collect();
    for (window, root) in open {
        if let Some(file) = tabs_file(&root, cx) {
            project_tabs::keep_before_exit(window, &display(&root), file, cx);
        }
    }
}

/// qt-final `projectLastTabs`: the root and file of the kept tabs, only while the window has no tabs.
fn last_tabs(window: WindowId, cx: &App) -> Option<(PathBuf, PathBuf)> {
    let root = projects(cx)?.read(cx).root(window)?.to_path_buf();
    if !window_documents(window, cx).is_empty() {
        return None;
    }
    let file = tabs_file(&root, cx)?;
    Some((root, file))
}

fn reopen_tabs(window: WindowId, cx: &mut App) -> Value {
    let opened = last_tabs(window, cx).map_or(0, |(root, file)| {
        activate(window, cx);
        project_tabs::reopen(window, &display(&root), &file, cx)
    });
    json!({ "opened": opened })
}

fn finish_close_project(window: WindowId, cx: &mut App) {
    let Some(root) = projects(cx).and_then(|p| p.read(cx).root(window).map(Path::to_path_buf))
    else {
        return;
    };
    keep_tabs(window, &root, cx);
    if let Some(ws) = workspace(cx) {
        ws.update(cx, |ws, cx| {
            let tabs: Vec<TabId> = ws.tabs_in(window).collect();
            for tab in tabs {
                ws.close_tab(tab, cx);
            }
        });
    }
    unbind(window, cx);
}

/// qt-final `forgetShellWindow`: keeps a closing window's project tabs; its folder can then open elsewhere.
/// Call while the window still has its documents.
pub(crate) fn forget_window(window: WindowId, cx: &mut App) {
    if !cx.has_global::<Projects>() {
        return;
    }
    if let Some(project) = window_project(window, cx) {
        keep_tabs(window, &project.root, cx);
    }
    unbind(window, cx);
    cx.global_mut::<Projects>().bars.remove(&window);
}

/// qt-final `reviewCloseProject`: the unsaved-changes review over the window's tabs, then `closeProject`.
fn close_project(window: WindowId, cx: &mut App) -> Result<Value, CommandError> {
    if projects(cx).is_none_or(|p| p.read(cx).root(window).is_none()) {
        return Ok(json!({ "closed": false }));
    }
    activate(window, cx);
    after_review(
        move |cx| {
            let tabs = move |cx: &App| {
                workspace(cx)
                    .map(|ws| ws.read(cx).tabs_in(window).collect())
                    .unwrap_or_default()
            };
            let finish = move |cx: &mut App| finish_close_project(window, cx);
            review_tabs_then(tabs, Wording::Open, finish, cx);
        },
        cx,
    );
    Ok(Value::Null)
}

fn window_request(args: &Value) -> WindowRequest {
    match args.get("window").and_then(Value::as_str) {
        Some("new") => WindowRequest::New,
        Some("reuse" | "current") => WindowRequest::Reuse,
        _ => WindowRequest::Default,
    }
}

fn string_list(value: &Value) -> Vec<String> {
    let items = value.as_array().into_iter().flatten();
    items.filter_map(Value::as_str).map(str::to_owned).collect()
}

fn target_window(window: Option<&Window>, cx: &mut App) -> Result<WindowId, CommandError> {
    command_window(window, cx)
        .ok_or_else(|| CommandError::Execution("the command came from no shell window".into()))
}

fn register_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(OPEN_FOLDER, |args, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            match args.get("folder").and_then(Value::as_str) {
                Some(folder) if !folder.is_empty() => Ok(open_folder(
                    Path::new(folder),
                    target,
                    window_request(args),
                    args.get("files").map(string_list).unwrap_or_default(),
                    cx,
                )),
                _ => {
                    pick_folder(target, cx);
                    Ok(json!({ "picker": true }))
                }
            }
        });
        reg.register_handler(CLOSE_PROJECT, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            close_project(target, cx)
        });
        reg.register_handler(LAST_TABS, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            let Some((root, file)) = last_tabs(target, cx) else {
                return Ok(json!({ "count": 0, "names": [] }));
            };
            let names = project_tabs::names(&display(&root), &file, cx);
            Ok(json!({
                "project": project_name(&root),
                "count": names.len(),
                "names": names,
            }))
        });
        reg.register_handler(REOPEN_TABS, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            Ok(reopen_tabs(target, cx))
        });
        reg.register_handler(TRUST, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            let root = projects(cx).and_then(|p| p.read(cx).root(target).map(Path::to_path_buf));
            if let Some(root) = root {
                ask_to_trust(&root, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(RELOAD, |args, window, cx| {
            let target = window_arg(args).or_else(|_| target_window(window.as_deref(), cx))?;
            reload(target, cx);
            Ok(Value::Null)
        });
        reg.register_handler(TRUST_NOT_NOW, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            let root = projects(cx).and_then(|p| p.read(cx).root(target).map(Path::to_path_buf));
            update_bars(target, cx, |bars| bars.trust_dismissed = root);
            Ok(Value::Null)
        });
        reg.register_handler(KEY_VALUES_SETTINGS, |_, _, cx| {
            open_settings_page("ai", true, cx);
            Ok(Value::Null)
        });
        reg.register_handler(KEY_VALUES_CLOSE, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            let root = projects(cx).and_then(|p| p.read(cx).root(target).map(Path::to_path_buf));
            update_bars(target, cx, |bars| bars.key_values_dismissed = root);
            Ok(Value::Null)
        });
        reg.register_handler(OFFER_OPEN, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            Ok(open_offered(target, cx))
        });
        reg.register_handler(OFFER_CLOSE, |_, window, cx| {
            let target = target_window(window.as_deref(), cx)?;
            update_bars(target, cx, |bars| bars.offer = None);
            Ok(Value::Null)
        });
        reg.set_availability(CLOSE_PROJECT, |cx| {
            if active_project(cx).is_some() {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
    });
}

fn action(label: String, icon: Option<&str>, id: &str) -> InlineBarAction {
    InlineBarAction {
        icon_role: icon.map(str::to_owned),
        label,
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(id),
    }
}

fn register_bar_sources(cx: &mut App) {
    register_inline_bar_source(
        inline_bar_order::PROJECT_TRUST,
        |window, cx| {
            project_bars(window, cx)
                .trust
                .map(|text| InlineBarSpec {
                    key: "projectTrustBar".into(),
                    severity: InlineBarSeverity::Info,
                    icon_role: Some("trust".into()),
                    text,
                    progress: None,
                    actions: vec![
                        action(
                            tr(cx, "project-trust-folder-ask", &[]),
                            Some("trust"),
                            TRUST,
                        ),
                        action(tr(cx, "main-window-not-now", &[]), None, TRUST_NOT_NOW),
                    ],
                    close: None,
                })
                .into_iter()
                .collect()
        },
        cx,
    );
    register_inline_bar_source(
        inline_bar_order::PROJECT_KEY_VALUES,
        |window, cx| {
            project_bars(window, cx)
                .key_values
                .map(|text| InlineBarSpec {
                    key: "projectKeyValuesBar".into(),
                    severity: InlineBarSeverity::Warning,
                    icon_role: None,
                    text,
                    progress: None,
                    actions: vec![action(
                        tr(cx, "project-project-settings-5b75c9c0", &[]),
                        None,
                        KEY_VALUES_SETTINGS,
                    )],
                    close: Some(BarCommand::new(KEY_VALUES_CLOSE)),
                })
                .into_iter()
                .collect()
        },
        cx,
    );
    register_inline_bar_source(
        inline_bar_order::PROJECT_OFFER,
        |window, cx| {
            project_bars(window, cx)
                .offer
                .map(|text| InlineBarSpec {
                    key: "projectOfferBar".into(),
                    severity: InlineBarSeverity::Info,
                    icon_role: None,
                    text,
                    progress: None,
                    actions: vec![action(
                        tr(cx, "project-open-project", &[]),
                        Some("open-project"),
                        OFFER_OPEN,
                    )],
                    close: Some(BarCommand::new(OFFER_CLOSE)),
                })
                .into_iter()
                .collect()
        },
        cx,
    );
}

/// qt-final `offerProjectFor`: a file inside a trusted project opens that project; otherwise the window offers it.
fn offer_project_for(doc: DocumentId, path: &Path, cx: &mut App) {
    let Some(registry) = projects(cx) else {
        return;
    };
    let window = document_settings_window(doc, cx);
    if registry.read(cx).root(window).is_some() {
        return;
    }
    let Some(root) = nearest_project_root(path).and_then(|r| canonical_folder(&r)) else {
        return;
    };
    if registry.read(cx).window_of(&root).is_some() {
        return;
    }
    if trusted(&root, cx) {
        bind(window, &root, cx);
        return;
    }
    let name = project_name(&root);
    update_bars(window, cx, |bars| bars.offer = Some((root, name)));
}

fn open_offered(window: WindowId, cx: &mut App) -> Value {
    let offered = cx
        .try_global::<Projects>()
        .and_then(|p| p.bars.get(&window))
        .and_then(|bars| bars.offer.as_ref().map(|(root, _)| root.clone()));
    update_bars(window, cx, |bars| bars.offer = None);
    match offered {
        Some(root) => open_folder(&root, window, WindowRequest::Reuse, Vec::new(), cx),
        None => json!({ "ok": false }),
    }
}

fn note_documents(ws: &Entity<WorkspaceEntity>, cx: &mut App) {
    let current: Vec<(DocumentId, Option<PathBuf>, WindowId)> = {
        let ws = ws.read(cx);
        ws.open_documents()
            .iter()
            .filter_map(|&id| {
                let path = ws.destination(id).map(Path::to_path_buf);
                Some((id, path, ws.window_of(id)?))
            })
            .collect()
    };
    let mut moved = Vec::new();
    let mut new_paths = Vec::new();
    cx.update_global::<Projects, _>(|p, _| {
        p.seen
            .retain(|id, _| current.iter().any(|(open, ..)| open == id));
        for (id, path, window) in current {
            let before = p.seen.insert(id, (path.clone(), window));
            if let Some(path) = path
                && before.as_ref().and_then(|(old, _)| old.as_ref()) != Some(&path)
            {
                new_paths.push((id, path));
            }
            if let Some((_, from)) = before
                && from != window
            {
                moved.push((from, window));
            }
        }
    });
    for (from, to) in moved {
        say_joined_project(from, to, cx);
    }
    for (doc, path) in new_paths {
        offer_project_for(doc, &path, cx);
    }
}

/// qt-final `tabJoinedProject`: a tab moved into the window of another Project.
fn say_joined_project(from: WindowId, to: WindowId, cx: &mut App) {
    let Some(joined) = window_project(to, cx) else {
        return;
    };
    if window_project(from, cx).is_some_and(|left| left.root == joined.root) {
        return;
    }
    let text = tr(
        cx,
        "project-this-tab-now-uses-the",
        &[("arg1", joined.name)],
    );
    post_notice(
        cx,
        LogNoticeRequest::new(LogSeverity::Info, text, "").window(to),
    );
}

pub(crate) fn window_title(window: WindowId, cx: &App) -> String {
    let project = projects(cx)
        .and_then(|p| p.read(cx).project(window).map(|p| p.name.clone()))
        .unwrap_or_default();
    let editing = workspace(cx).and_then(|ws| {
        let ws = ws.read(cx);
        let doc = match ws.current_tab(window)? {
            TabId::Document(id) => id,
            TabId::View(id) => return Some(ws.view_state(id)?.title.to_string()),
        };
        Some(
            ws.name(doc)
                .unwrap_or_else(|| tr(cx, "documents-untitled", &[])),
        )
    });
    match (editing, project.is_empty()) {
        (None, true) => "HikariSub".to_owned(),
        (None, false) => tr(cx, "main-window-hikarisub-d02b6ff8", &[("arg1", project)]),
        (Some(doc), true) => tr(cx, "main-window-hikarisub-d02b6ff8", &[("arg1", doc)]),
        (Some(doc), false) => tr(
            cx,
            "main-window-hikarisub-b4616b51",
            &[("arg1", doc), ("arg2", project)],
        ),
    }
}

fn refresh_titles(cx: &mut App) {
    for (window, handle) in crate::windows::handles(cx) {
        let title = window_title(window, cx);
        let _ = handle.update(cx, |_, window, _| window.set_window_title(&title));
    }
}

/// Installs File › Open folder… and Close project, the recent projects list and project-tier binding.
pub(crate) fn install(user_folder: Option<&Path>, cx: &mut App) {
    let mut recent = RecentFiles::new();
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        recent.load_from_hub(settings.0.read(cx).hub(), MAIN, RecentKind::Projects);
    }
    cx.set_global(Projects {
        recent,
        user_folder: user_folder.map(Path::to_path_buf),
        seen: HashMap::new(),
        bars: HashMap::new(),
    });
    register_commands(cx);
    register_bar_sources(cx);
    if let Some(ws) = workspace(cx) {
        cx.observe(&ws, |ws, cx| {
            note_documents(&ws, cx);
            refresh_titles(cx);
        })
        .detach();
    }
    if let Some(registry) = projects(cx) {
        cx.observe(&registry, |_, cx| refresh_titles(cx)).detach();
    }
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
            if event.full_reload || event.changed_ids.contains(&ids::TRUST_FOLDERS) {
                follow_trust(cx);
            }
        })
        .detach();
    }
    if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
        cx.observe(&i18n, |_, cx| refresh_titles(cx)).detach();
    }
}

fn take_launch_folders(cx: &mut App) -> (Vec<PathBuf>, bool, WindowRequest) {
    if !cx.has_global::<ForwardedLaunchQueue>() {
        return (Vec::new(), false, WindowRequest::Default);
    }
    let drained = cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.drain());
    let (folders, files): (Vec<String>, Vec<String>) = drained
        .files
        .into_iter()
        .partition(|f| Path::new(f).is_dir());
    let request = match drained.window_request {
        hikari_shell::WindowRequest::New => WindowRequest::New,
        hikari_shell::WindowRequest::Current => WindowRequest::Reuse,
        hikari_shell::WindowRequest::Default => WindowRequest::Default,
    };
    let mut rest = ForwardedRequest {
        files,
        window: drained.window_request,
        activation_token: drained.activation_token.unwrap_or_default(),
        pick_folder: false,
    };
    if let Some(link) = drained.link {
        rest.files.push(link);
    }
    if !rest.files.is_empty() {
        cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.take_request(rest));
    }
    (
        folders.into_iter().map(PathBuf::from).collect(),
        drained.pick_folder,
        request,
    )
}

/// Opens the folders given at launch as `window`'s project.
/// Call before the window's views drain the launch queue.
pub(crate) fn open_launch_folders(window: WindowId, cx: &mut App) {
    if !cx.has_global::<Projects>() {
        return;
    }
    let (folders, pick, request) = take_launch_folders(cx);
    for folder in folders {
        open_folder(&folder, window, request, Vec::new(), cx);
    }
    if pick {
        pick_folder(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AnyWindowHandle, AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, SettingsEntity, inline_bars, install_shell_globals, shell_window_of,
    };

    use super::*;
    use crate::background_open::tests::{load_in_background, wait_for_files};
    use crate::tab_media::{tab_media, update_tab_media};
    use crate::windows::tests::shell_window;

    fn run(id: &str, args: Value, window: AnyWindowHandle, cx: &mut TestAppContext) -> Value {
        window
            .update(cx, |_, window, cx| {
                CommandRegistry::dispatch_global(id, &args, Some(window), cx)
            })
            .expect("window")
            .expect("runs")
    }

    fn app_with_projects(test: &str, cx: &mut TestAppContext) -> (PathBuf, [PathBuf; 2]) {
        let tmp =
            std::env::temp_dir().join(format!("hikari-projects-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("folder");
        let tmp = fs::canonicalize(&tmp).expect("real path");
        let folders = ["show", "film"].map(|name| {
            let folder = tmp.join(name);
            fs::create_dir_all(folder.join(".hikari").join("automation")).expect("folder");
            let text = format!("version = 1\nprivacy.discordShow = \"{name}\"\n");
            fs::write(folder.join(".hikari/project.toml"), text).expect("project");
            folder
        });
        start_app(&tmp, cx);
        (tmp, folders)
    }

    fn start_app(user_folder: &Path, cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace));
            install(Some(user_folder), cx);
            load_in_background(1, cx);
        });
    }

    #[gpui::test]
    fn quitting_keeps_the_whole_tabs_of_every_project(
        cx: &mut TestAppContext,
        next: &mut TestAppContext,
    ) {
        let (tmp, [show, film]) = app_with_projects("quit", cx);
        let install_session =
            |cx: &mut App| crate::lifecycle::session::install(Some(&tmp), "test", false, cx);
        let ass = "[Script Info]\nTitle: Tab\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n";
        let video = show.join("video.mkv");
        for file in [show.join("a.ass"), show.join("b.ass"), film.join("c.ass")] {
            fs::write(file, ass).expect("subtitles");
        }
        fs::write(&video, "video").expect("video");
        let open_folder = |folder: &Path| json!({ "folder": display(folder) });

        cx.update(install_session);
        let windows = [shell_window(cx), shell_window(cx)];
        run(OPEN_FOLDER, open_folder(&show), windows[0], cx);
        run(OPEN_FOLDER, open_folder(&film), windows[1], cx);
        cx.update(|cx| {
            let [first, second] =
                windows.map(|w| shell_window_of(w.window_id(), cx).expect("a shell window"));
            let ws = workspace(cx).expect("workspace");
            let mut open = |window, path: PathBuf| {
                let staged = hikari_document::load_ass_file_sync(&path, None).expect("loads");
                ws.update(cx, |ws, cx| ws.activate_staged_in(window, staged, cx))
                    .expect("opens")
            };
            let a = open(first, show.join("a.ass"));
            open(first, show.join("b.ass"));
            open(second, film.join("c.ass"));
            update_tab_media(a, cx, |media| {
                media.video = display(&video);
                media.position_ms = 1500;
            });
            ws.update(cx, |ws, cx| ws.set_active(a, cx));
        });
        cx.quit();
        crate::background_writes::finish();

        start_app(&tmp, next);
        next.update(install_session);
        let windows = [shell_window(next), shell_window(next)];
        run(OPEN_FOLDER, open_folder(&film), windows[0], next);
        run(OPEN_FOLDER, open_folder(&show), windows[1], next);
        let names = |window, cx: &mut TestAppContext| {
            run(LAST_TABS, Value::Null, window, cx)["names"].clone()
        };
        assert_eq!(names(windows[0], next), json!(["c.ass"]));
        assert_eq!(names(windows[1], next), json!(["a.ass", "b.ass"]));

        let answer = run(REOPEN_TABS, Value::Null, windows[1], next);
        assert_eq!(answer["opened"], 2);
        wait_for_files(next);
        next.update(|cx| {
            let window = shell_window_of(windows[1].window_id(), cx).expect("a shell window");
            let ws = workspace(cx).expect("workspace").read(cx);
            let documents: Vec<_> = ws.documents_in(window).collect();
            let paths: Vec<_> = documents.iter().map(|&d| ws.destination(d)).collect();
            let [a, b] = ["a.ass", "b.ass"].map(|name| show.join(name));
            assert_eq!(paths, [Some(a.as_path()), Some(b.as_path())]);
            assert_eq!(ws.active_in(window), Some(documents[0]));
            let media = tab_media(documents[0], cx).expect("media");
            assert_eq!((&media.video, media.position_ms), (&display(&video), 1500));
        });
        crate::background_writes::finish();
        fs::remove_dir_all(&tmp).expect("clean up");
    }

    #[gpui::test]
    fn each_window_opens_closes_and_leaves_its_own_project(cx: &mut TestAppContext) {
        let (tmp, [show, film]) = app_with_projects("windows", cx);
        let windows = [shell_window(cx), shell_window(cx)];
        let ids = cx.update(|cx| {
            windows.map(|w| shell_window_of(w.window_id(), cx).expect("a shell window"))
        });
        let names = |cx: &mut TestAppContext| {
            cx.update(|cx| ids.map(|id| window_project(id, cx).map(|p| p.name)))
        };
        let trust_bars = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                ids.map(|id| {
                    let bars = inline_bars(id, cx);
                    bars.iter().any(|bar| bar.key == "projectTrustBar")
                })
            })
        };
        let open = |folder: &Path| json!({ "folder": display(folder) });

        run(OPEN_FOLDER, open(&show), windows[1], cx);
        assert_eq!(names(cx), [None, Some("show".to_owned())]);
        assert_eq!(trust_bars(cx), [false, true]);

        let answer = run(OPEN_FOLDER, open(&show), windows[0], cx);
        assert_eq!(answer["window"], ids[1].0, "the window that has it open");
        assert_eq!(names(cx)[0], None);

        run(OPEN_FOLDER, open(&film), windows[0], cx);
        run(TRUST_NOT_NOW, Value::Null, windows[1], cx);
        assert_eq!(trust_bars(cx), [true, false]);
        run(CLOSE_PROJECT, Value::Null, windows[0], cx);
        assert_eq!(names(cx), [None, Some("show".to_owned())]);

        cx.update(|cx| forget_window(ids[1], cx));
        run(OPEN_FOLDER, open(&show), windows[0], cx);
        assert_eq!(names(cx), [Some("show".to_owned()), None]);
        fs::remove_dir_all(&tmp).expect("clean up");
    }

    #[gpui::test]
    fn trusted_folders_changes_apply_to_open_projects(cx: &mut TestAppContext) {
        let (tmp, folders) = app_with_projects("trust", cx);
        let windows = [shell_window(cx), shell_window(cx)];
        let open = cx.update(|cx| {
            windows.map(|w| shell_window_of(w.window_id(), cx).expect("a shell window"))
        });
        for (window, folder) in windows.iter().zip(&folders) {
            let args = json!({ "folder": display(folder) });
            run(OPEN_FOLDER, args, *window, cx);
        }
        let set_trusted = |folders: &[&Path], cx: &mut TestAppContext| {
            let list = folders.iter().map(|f| display(f)).collect();
            cx.update(|cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |s, cx| {
                    s.set(ids::TRUST_FOLDERS, SettingValue::List(list), cx)
                        .expect("a list");
                });
            });
        };
        let state = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                open.map(|id| {
                    let project = window_project(id, cx).expect("open");
                    let settings = cx.global::<SettingsHandle>().0.read(cx);
                    let show = settings.text(ids::PRIVACY_DISCORD_SHOW, id);
                    let bar = project_bars(id, cx).trust.is_some();
                    (project.trusted, show, bar)
                })
            })
        };
        let [show, film] = ["show", "film"].map(|name| (true, name.to_owned(), false));
        let waits = (false, String::new(), true);
        assert_eq!(state(cx), [waits.clone(), waits.clone()]);

        set_trusted(&[&tmp], cx);
        assert_eq!(state(cx), [show.clone(), film]);
        set_trusted(&[&folders[0]], cx);
        assert_eq!(state(cx), [show.clone(), waits.clone()]);
        set_trusted(&[], cx);
        assert_eq!(state(cx), [waits.clone(), waits.clone()]);
        run(TRUST, Value::Null, windows[0], cx);
        assert_eq!(state(cx), [waits.clone(), waits.clone()], "it only asks");
        cx.update(|cx| trust(&folders[0], cx));
        assert_eq!(state(cx), [show, waits]);
        fs::remove_dir_all(&tmp).expect("clean up");
    }
}
