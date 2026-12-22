use std::collections::HashMap;

use gpui::{App, BorrowAppContext as _, Window};
use hikari_ai::agent_controller::AgentController;
use hikari_ai_ui::{CMD_NEW_AI_THREAD, PANEL_AGENT};
use hikari_panel_explorer::{
    EXPLORER_PANEL_NAME, ExplorerPanelRegistration, register_explorer_menu,
};
use hikari_panel_workspace::HistoryPanelRegistration;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, PanelAction, PanelRegistrationStore, ProjectChanged,
    ProjectsHandle, command_window, request_panel_in, window_project,
};
use serde_json::{Value, json};

use crate::panels::{self, PRESET_EDITING, close_panel, in_shell_window, show_panel_without_focus};

pub(crate) fn install(cx: &mut App) {
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(HistoryPanelRegistration);
        panels.register(ExplorerPanelRegistration);
    });
    register_explorer_menu(cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("panel.show", |args, window, cx| {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::InvalidArgs("panel.show requires `name`".into()))?;
            show(name, window.as_deref(), cx)
        });
    });
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let mut roots = HashMap::new();
        cx.subscribe(&projects, move |_, event: &ProjectChanged, cx| {
            let root = window_project(event.window, cx).map(|project| project.root);
            if roots.insert(event.window, root.clone()) != Some(root) {
                explorer_follows_project(event.window, cx);
            }
        })
        .detach();
    }
}

pub(crate) fn register_agent_commands(controller: AgentController, cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(CMD_NEW_AI_THREAD, move |_, window, cx| {
            controller.new_thread();
            show(PANEL_AGENT, window.as_deref(), cx)
        });
    });
}

fn show(panel: &str, window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let shown = command_window(window, cx)
        .is_some_and(|shell| request_panel_in(shell, panel, PanelAction::Show, cx));
    if shown {
        Ok(json!({ "panel": panel }))
    } else {
        Err(CommandError::Execution(format!("no panel {panel}")))
    }
}

/// Opens the Explorer when `shell` gets a project and closes it with the project, as qt-final's
/// `followProject`.
pub(crate) fn explorer_follows_project(shell: WindowId, cx: &mut App) {
    let has_project = window_project(shell, cx).is_some();
    in_shell_window(shell, cx, move |dock, window, cx| {
        let shown = dock.read(cx).is_panel_shown(EXPLORER_PANEL_NAME, cx);
        let may_open = panels::current_preset(shell, cx).as_deref() == Some(PRESET_EDITING)
            && !panels::is_locked(shell, cx);
        if !has_project && shown {
            close_panel(dock, EXPLORER_PANEL_NAME, window, cx);
        } else if has_project && !shown && may_open {
            show_panel_without_focus(dock, EXPLORER_PANEL_NAME, window, cx);
        }
    });
}
