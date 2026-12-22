use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use hikari_dock::{DockEvent, DockWorkspace, DockWorkspaceEvent};
use hikari_shell::{
    LAYOUT_PRESETS, LayoutKind, LayoutStatus, PanelApi, PanelChanged, PanelEvents,
    PanelEventsHandle, PanelHost, PanelRegistrationStore, PanelStatus,
};

use super::saved::{qt_panel_name, rust_panel_name, same_name};
use super::{
    Panels, apply_preset, apply_saved_layout, current_preset, current_saved_layout, dock,
    in_main_window, is_locked,
};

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
        layouts: Rc::new(layouts),
        apply_layout: Rc::new(|kind, name, cx| {
            in_main_window(cx, move |_, window, cx| match kind {
                LayoutKind::Preset => apply_preset(&name, window, cx),
                LayoutKind::Saved => {
                    apply_saved_layout(&name, window, cx);
                }
            });
        }),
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

fn layouts(cx: &App) -> Vec<LayoutStatus> {
    let Some(panels) = cx.try_global::<Panels>() else {
        return Vec::new();
    };
    let i18n = panels.i18n.read(cx);
    let locked = is_locked(cx).then_some("workspace-layout-is-locked");
    let saved = current_saved_layout(cx);
    let preset = saved.is_none().then(|| current_preset(cx)).flatten();
    let presets = LAYOUT_PRESETS
        .iter()
        .map(|(name, _, label_ftl)| LayoutStatus {
            kind: LayoutKind::Preset,
            name: (*name).to_owned(),
            title: i18n.get(label_ftl).into_owned().into(),
            current: preset.as_deref() == Some(*name),
            disabled_ftl: locked,
        });
    let rows = panels.saved.rows().into_iter().map(|row| LayoutStatus {
        kind: LayoutKind::Saved,
        title: row.name.clone().into(),
        current: !row.hidden && saved.as_deref().is_some_and(|s| same_name(s, &row.name)),
        disabled_ftl: locked.or(row
            .hidden
            .then_some("workspace-hidden-by-the-project-s-7919a9ee")),
        name: row.name,
    });
    presets.chain(rows).collect()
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
    let registered = cx
        .try_global::<PanelRegistrationStore>()
        .map(|store| store.list())
        .unwrap_or_default();
    for panel in &registered {
        if !names.iter().any(|name| *name == panel.name) {
            names.push(panel.name.clone().into_owned());
        }
    }
    names.sort_by_key(|name| (api_place(name).unwrap_or(usize::MAX), name.clone()));
    let focused = focused_panel(&workspace, &names, cx);
    let ws = workspace.read(cx);
    let floating = ws.floating_host().read(cx);
    names
        .iter()
        .filter_map(|name| {
            let title = match ws.catalog().get(name) {
                Some(entry) => entry.title(),
                None => match ws.panel_meta(name) {
                    Some(meta) => meta.title,
                    None => {
                        let panel = registered.iter().find(|panel| panel.name == *name)?;
                        let i18n = cx.global::<Panels>().i18n.read(cx);
                        i18n.get(&panel.title_ftl).into_owned().into()
                    }
                },
            };
            let open = ws.is_panel_shown(name, cx);
            Some(PanelStatus {
                panel: qt_panel_name(name).to_owned(),
                in_api: api_place(name).is_some(),
                title,
                open,
                floating: !open || floating.is_floating(name),
                focused: focused.as_deref() == Some(name.as_str()),
                plugin: cx
                    .try_global::<PanelRegistrationStore>()
                    .and_then(|store| store.get(name)?.plugin()),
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
