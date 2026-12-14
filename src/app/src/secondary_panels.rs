use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{AnyWindowHandle, App, BorrowAppContext as _, Entity, Global, WeakEntity, Window};
use hikari_ai::agent_controller::AgentController;
use hikari_ai_ui::{CMD_NEW_AI_THREAD, CMD_SHOW_AI_AGENT, PANEL_AGENT};
use hikari_dock::DockWorkspace;
use hikari_panel_explorer::{EXPLORER_PANEL_NAME, ExplorerPanelHandle, ExplorerPanelRegistration};
use hikari_panel_workspace::{HistoryPanelRegistration, PANEL_HISTORY, PANEL_LOG};
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    I18nHandle, LastDirMemory, OpenFolderRequest, PanelRegistrationStore,
};
use hikari_tools_ui::PROBLEMS_PANEL_NAME;
use serde_json::{Value, json};

struct SecondaryDock(Option<WeakEntity<DockWorkspace>>);

impl Global for SecondaryDock {}

const PANEL_COMMANDS: &[(&str, &str)] = &[
    ("GLOBAL_HISTORY", PANEL_HISTORY),
    ("GLOBAL_SHOW_LOG", PANEL_LOG),
    ("GLOBAL_SHOW_EXPLORER", EXPLORER_PANEL_NAME),
    ("GLOBAL_SHOW_QC_NOTES", PROBLEMS_PANEL_NAME),
    (CMD_SHOW_AI_AGENT, PANEL_AGENT),
];

/// Registers the secondary panels (History, Log, Agent, …) and their show commands.
pub(crate) fn install(cx: &mut App) {
    cx.set_global(SecondaryDock(None));
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(HistoryPanelRegistration);
        panels.register(ExplorerPanelRegistration);
    });
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for &(command, panel) in PANEL_COMMANDS {
            reg.register_handler(command, move |_args, window, cx| show(panel, window, cx));
        }
        reg.register_handler("GLOBAL_OPEN_FOLDER", open_folder);
        reg.register_handler("panel.show", |args, window, cx| {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::InvalidArgs("panel.show requires `name`".into()))?
                .to_owned();
            show(&name, window, cx)
        });
    });
}

/// Lets the show commands reach the main window's dock.
pub(crate) fn bind_dock(dock: &Entity<DockWorkspace>, cx: &mut App) {
    cx.set_global(SecondaryDock(Some(dock.downgrade())));
}

/// Wires the agent commands that need the live [`AgentController`].
pub(crate) fn register_agent_commands(controller: AgentController, cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(CMD_NEW_AI_THREAD, move |_args, window, cx| {
            controller.new_thread();
            show(PANEL_AGENT, window, cx)
        });
    });
}

/// Builds `panel` on first use and shows and focuses it in the dock or its side bar.
pub(crate) fn show(
    panel: &str,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
    let dock = cx
        .try_global::<SecondaryDock>()
        .and_then(|d| d.0.as_ref())
        .and_then(WeakEntity::upgrade)
        .ok_or_else(|| CommandError::Execution("dock is not bound".into()))?;
    let i18n = cx.global::<I18nHandle>().0.clone();
    let catalog = dock.read(cx).catalog().clone();
    let registration = cx.global::<PanelRegistrationStore>().get(panel).cloned();
    if catalog.get(panel).is_none() {
        let registration = registration
            .ok_or_else(|| CommandError::Execution(format!("panel {panel} is not registered")))?;
        catalog.insert(registration.build_entry(&i18n, window, cx));
    }
    dock.update(cx, |dock, cx| dock.show_panel(panel, window, cx))
        .map_err(|err| CommandError::Execution(err.to_string()))?;
    Ok(json!({ "panel": panel }))
}

fn open_folder(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
    if let Some(folder) = args
        .get("folder")
        .and_then(Value::as_str)
        .filter(|f| !f.is_empty())
    {
        return show_project(Path::new(folder), window, cx);
    }
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|service| service.backend().clone())
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let initial_dir = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(FileDialogRole::Project))
        .map(PathBuf::from)
        .unwrap_or_default();
    let prompt = cx
        .global::<I18nHandle>()
        .0
        .read(cx)
        .get("explorer-open-folder")
        .into_owned();
    let request = OpenFolderRequest {
        role: FileDialogRole::Project,
        prompt_ftl: Cow::Borrowed("explorer-open-folder"),
        multiple: false,
        initial_dir: None,
    };
    let handle: AnyWindowHandle = window.window_handle();
    backend.open_folders(
        request,
        initial_dir,
        prompt.into(),
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            if cx.has_global::<LastDirMemory>() {
                cx.update_global::<LastDirMemory, _>(|mem, _| {
                    mem.remember_chosen(FileDialogRole::Project, &folder, true);
                });
            }
            let _ = handle.update(cx, |_, window, cx| show_project(&folder, window, cx));
        }),
    );
    Ok(json!({ "dialog": "folder" }))
}

/// Switches the side bar to Explorer and roots it at `folder`; call it on a project change.
pub(crate) fn show_project(
    folder: &Path,
    window: &mut Window,
    cx: &mut App,
) -> Result<Value, CommandError> {
    show(EXPLORER_PANEL_NAME, Some(window), cx)?;
    let explorer = cx
        .try_global::<ExplorerPanelHandle>()
        .map(|handle| handle.0.clone())
        .ok_or_else(|| CommandError::Execution("Explorer is not built".into()))?;
    let opened = explorer.update(cx, |view, cx| view.open_project(folder, cx));
    if !opened {
        return Err(CommandError::Execution(format!(
            "{} is not a folder",
            folder.display()
        )));
    }
    Ok(json!({ "project": folder.to_string_lossy() }))
}
