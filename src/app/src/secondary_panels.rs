use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _};
use hikari_ai::agent_controller::AgentController;
use hikari_ai_ui::{CMD_NEW_AI_THREAD, PANEL_AGENT};
use hikari_panel_explorer::{
    EXPLORER_PANEL_NAME, ExplorerPanelRegistration, register_explorer_menu,
};
use hikari_panel_workspace::HistoryPanelRegistration;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, PanelAction, PanelRegistrationStore, ProjectChanged,
    ProjectsHandle, request_panel, window_project,
};
use serde_json::{Value, json};

use crate::panels::{self, PRESET_EDITING};

const MAIN: WindowId = WindowId(0);

/// Registers the History and Explorer panels and `panel.show`.
pub(crate) fn install(cx: &mut App) {
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(HistoryPanelRegistration);
        panels.register(ExplorerPanelRegistration);
    });
    register_explorer_menu(cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("panel.show", |args, _, cx| {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::InvalidArgs("panel.show requires `name`".into()))?;
            show(name, cx)
        });
    });
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let mut root = project_root(cx);
        cx.subscribe(&projects, move |_, event: &ProjectChanged, cx| {
            let now = project_root(cx);
            if event.window == MAIN && now != root {
                root = now;
                show_explorer_with_project(root.as_deref(), cx);
            }
        })
        .detach();
    }
}

/// Wires the agent commands that need the live [`AgentController`].
pub(crate) fn register_agent_commands(controller: AgentController, cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(CMD_NEW_AI_THREAD, move |_, _, cx| {
            controller.new_thread();
            show(PANEL_AGENT, cx)
        });
    });
}

fn show(panel: &str, cx: &mut App) -> Result<Value, CommandError> {
    if request_panel(panel, PanelAction::Show, cx) {
        Ok(json!({ "panel": panel }))
    } else {
        Err(CommandError::Execution(format!("no panel {panel}")))
    }
}

fn project_root(cx: &App) -> Option<PathBuf> {
    window_project(MAIN, cx).map(|project| project.root)
}

fn show_explorer_with_project(root: Option<&Path>, cx: &mut App) {
    let shown =
        panels::dock(cx).is_some_and(|dock| dock.read(cx).is_panel_shown(EXPLORER_PANEL_NAME, cx));
    let may_open =
        panels::current_preset(cx).as_deref() == Some(PRESET_EDITING) && !panels::is_locked(cx);
    match root {
        None if shown => request_panel(EXPLORER_PANEL_NAME, PanelAction::Close, cx),
        Some(_) if !shown && may_open => request_panel(EXPLORER_PANEL_NAME, PanelAction::Show, cx),
        _ => false,
    };
}
