use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use hikari_dock::{DockEvent, DockWorkspace, DockWorkspaceEvent};
use hikari_shell::{
    PanelApi, PanelChanged, PanelEvents, PanelEventsHandle, PanelHost, PanelStatus,
};

use super::dock;
use super::saved::{qt_panel_name, rust_panel_name};

/// The panels the API names, in its order.
const API_PANELS: [&str; 23] = [
    "Video",
    "Audio",
    "Original",
    "Editor",
    "Grid",
    "Reference",
    "Timing",
    "Postprocessor",
    "History",
    "Search",
    "Automation",
    "Spellchecker",
    "Log",
    "Styles",
    "Template",
    "QcNotes",
    "Review",
    "Agent",
    "NodeGraph",
    "NodeInspector",
    "NodeSources",
    "Explorer",
    "SourceControl",
];

fn api_place(rust_name: &str) -> Option<usize> {
    let name = qt_panel_name(rust_name);
    API_PANELS.iter().position(|panel| *panel == name)
}

pub(super) fn install(workspace: &Entity<DockWorkspace>, cx: &mut App) {
    cx.set_global(PanelApi {
        list: Rc::new(statuses),
        resolve: Rc::new(resolve),
    });
    let events = cx.new(|_| PanelEvents);
    cx.set_global(PanelEventsHandle(events.clone()));

    let last: Rc<RefCell<Vec<PanelStatus>>> = Rc::default();
    let changed = {
        let last = last.clone();
        move |cx: &mut App| {
            let now = statuses(cx);
            let before = last.replace(now.clone());
            for status in &now {
                let moved = before
                    .iter()
                    .find(|old| old.panel == status.panel)
                    .is_none_or(|old| old.open != status.open || old.floating != status.floating);
                if moved && !before.is_empty() {
                    let panel = status.panel.clone();
                    events.update(cx, |_, cx| cx.emit(PanelChanged { panel }));
                }
            }
        }
    };
    let on_workspace = changed.clone();
    cx.subscribe(workspace, move |_, event: &DockWorkspaceEvent, cx| {
        if matches!(event, DockWorkspaceEvent::SideBarsChanged) {
            on_workspace(cx);
        }
    })
    .detach();
    let area = workspace.read(cx).dock_area().clone();
    let on_area = changed.clone();
    cx.subscribe(&area, move |_, event: &DockEvent, cx| {
        if matches!(event, DockEvent::LayoutChanged) {
            on_area(cx);
        }
    })
    .detach();
    let host = workspace.read(cx).floating_host().clone();
    cx.observe(&host, move |_, cx| changed(cx)).detach();
    last.replace(statuses(cx));
}

fn resolve(name: &str) -> Option<String> {
    let panel = rust_panel_name(name);
    (qt_panel_name(panel) == name && api_place(panel).is_some()).then(|| panel.to_owned())
}

fn statuses(cx: &mut App) -> Vec<PanelStatus> {
    let Some(workspace) = dock(cx) else {
        return Vec::new();
    };
    let mut names = workspace.read(cx).known_panel_names();
    names.retain(|name| api_place(name).is_some());
    names.sort_by_key(|name| api_place(name));
    let focused = focused_panel(&workspace, &names, cx);
    let ws = workspace.read(cx);
    let floating = ws.floating_host().read(cx);
    names
        .iter()
        .filter_map(|name| {
            let title = match ws.catalog().get(name) {
                Some(entry) => entry.title(),
                None => ws.panel_meta(name)?.title,
            };
            let open = ws.is_panel_shown(name, cx);
            Some(PanelStatus {
                panel: qt_panel_name(name).to_owned(),
                title,
                open,
                floating: !open || floating.is_floating(name),
                focused: focused.as_deref() == Some(name.as_str()),
            })
        })
        .collect()
}

fn focused_panel(
    workspace: &Entity<DockWorkspace>,
    names: &[String],
    cx: &mut App,
) -> Option<String> {
    let handles: Vec<_> = {
        let ws = workspace.read(cx);
        names
            .iter()
            .filter_map(|name| Some((name.clone(), ws.catalog().get(name)?.focus_handle(cx))))
            .collect()
    };
    let mut windows = vec![cx.try_global::<PanelHost>()?.window()];
    let host = workspace.read(cx).floating_host().clone();
    windows.extend(
        names
            .iter()
            .filter_map(|name| host.read(cx).floating_window(name)),
    );
    windows.into_iter().find_map(|window| {
        window
            .update(cx, |_, window, cx| {
                handles
                    .iter()
                    .find(|(_, handle)| handle.contains_focused(window, cx))
                    .map(|(name, _)| name.clone())
            })
            .ok()
            .flatten()
    })
}
