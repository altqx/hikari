use gpui::{App, Entity, Window};
use hikari_dock::{DockArea, DockPlacement, DockWorkspace, InsertTarget, find_panel_placement};

use super::{ids, show_panel};

/// qt-final's `timingLayout`: the Timing postprocessor shown, with History beside it.
pub(super) fn show_timing_tools(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    let focused = window.focused(cx);
    if !is_floating(dock, ids::POSTPROCESSOR, cx) {
        show_panel(dock, ids::POSTPROCESSOR, window, cx);
    }
    add_history(dock, window, cx);
    if let Some(focused) = focused {
        window.focus(&focused, cx);
    }
}

/// qt-final's `showHistory`, which the History command runs.
pub(super) fn show_history(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    add_history(dock, window, cx);
    show_panel(dock, ids::HISTORY, window, cx);
}

pub(super) fn has_place(dock: &Entity<DockWorkspace>, name: &str, cx: &App) -> bool {
    let dock = dock.read(cx);
    let docked = || {
        let entry = dock.catalog().get(name)?;
        find_panel_placement(dock.dock_area().read(cx), entry.panel_id(cx))
    };
    dock.sidebars().contains_panel(name).is_some()
        || dock.floating_host().read(cx).is_floating(name)
        || docked().is_some()
}

fn is_floating(dock: &Entity<DockWorkspace>, name: &str, cx: &App) -> bool {
    dock.read(cx).floating_host().read(cx).is_floating(name)
}

/// qt-final's `addHistory`: History beside the Timing postprocessor, unless it has a place already.
fn add_history(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    let workspace = dock.read(cx);
    if workspace.is_locked(cx)
        || workspace.remembers_place(ids::HISTORY)
        || has_place(dock, ids::HISTORY, cx)
    {
        return;
    }
    let Ok(history) = dock.update(cx, |dock, cx| dock.ensure_entry(ids::HISTORY, window, cx))
    else {
        return;
    };
    let mut side_bars = dock.read(cx).sidebars().clone();
    if let Some(edge) = side_bars.contains_panel(ids::POSTPROCESSOR) {
        let panels = &mut side_bars.slot_mut(edge).panels;
        let after = panels.iter().position(|name| name == ids::POSTPROCESSOR);
        panels.insert(after.map_or(0, |index| index + 1), ids::HISTORY.to_owned());
        dock.update(cx, |dock, cx| dock.set_sidebars(side_bars, cx));
        return;
    }
    if is_floating(dock, ids::POSTPROCESSOR, cx) {
        let host = dock.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            let _ = host.pair_floating_panels(ids::POSTPROCESSOR, ids::HISTORY, window, cx);
            host.select_panel(ids::POSTPROCESSOR, cx);
        });
        return;
    }
    let Some(postprocessor) = dock.read(cx).catalog().get(ids::POSTPROCESSOR) else {
        return;
    };
    let (history_id, postprocessor_id) = (history.panel_id(cx), postprocessor.panel_id(cx));
    let area = dock.read(cx).dock_area().clone();
    area.update(cx, |area, cx| {
        let group = |area: &DockArea| {
            area.layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(postprocessor_id))
        };
        if group(area).is_none() {
            return;
        }
        area.add_panel_view(
            history.panel_view(),
            DockPlacement::Center,
            None,
            window,
            cx,
        );
        if let Some(node) = group(area) {
            let beside = InsertTarget::Tabs {
                node,
                ix: None,
                activate: false,
            };
            area.move_panel(history_id, beside, window, cx);
        }
    });
}
