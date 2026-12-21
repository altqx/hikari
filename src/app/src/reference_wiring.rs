use gpui::{App, Entity};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, WorkspaceEntity, WorkspaceHandle,
};
use serde_json::{Value, json};

const GRID_SHOW_PREVIEW: &str = "GRID_SHOW_PREVIEW";

fn workspace_entity(cx: &App) -> Option<Entity<WorkspaceEntity>> {
    cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
}

fn can_show_preview(cx: &App) -> bool {
    let Some(ws) = workspace_entity(cx) else {
        return false;
    };
    let ws = ws.read(cx);
    ws.active_document().is_some() && ws.reference().is_none() && ws.open_documents().len() > 1
}

fn show_preview(cx: &mut App) -> Result<Value, CommandError> {
    if !can_show_preview(cx) {
        return Ok(json!({ "shown": false }));
    }
    let Some(ws) = workspace_entity(cx) else {
        return Ok(json!({ "shown": false }));
    };
    let (target, shown) = {
        let guard = ws.read(cx);
        let Some(target) = guard.active_document() else {
            return Ok(json!({ "shown": false }));
        };
        if guard
            .session(target, cx)
            .and_then(|s| s.selection().active)
            .is_none()
        {
            return Ok(json!({ "shown": false }));
        }
        let shown = guard
            .open_documents()
            .iter()
            .copied()
            .find(|&id| id != target);
        (target, shown)
    };
    let Some(reference) = shown else {
        return Ok(json!({ "shown": false }));
    };
    if !ws.update(cx, |w, cx| w.set_tab_reference(reference, cx)) {
        return Ok(json!({ "shown": false }));
    }
    Ok(json!({
        "shown": true,
        "target": target.0,
        "reference": reference.0,
    }))
}

pub(crate) fn install(cx: &mut App) {
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(GRID_SHOW_PREVIEW, |_args, _window, cx| show_preview(cx));
            reg.set_availability(GRID_SHOW_PREVIEW, |cx| {
                if can_show_preview(cx) {
                    CommandAvailability::Enabled
                } else {
                    CommandAvailability::Disabled(None)
                }
            });
        });
    }
}
