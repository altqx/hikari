use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use hikari_dock::{DockEvent, DockWorkspace, DockWorkspaceEvent};
use hikari_plugins_ui::{PluginPanel, plugin_panels};
use hikari_shell::{
    LAYOUT_PRESETS, LayoutKind, LayoutStatus, PanelApi, PanelChanged, PanelEvents,
    PanelEventsHandle, PanelRegistrationStore, PanelStatus, active_shell_window,
};

use super::saved::{qt_panel_name, rust_panel_name, same_name};
use super::{
    apply_preset, apply_saved_layout, current_preset, current_saved_layout, dock, i18n, ids,
    in_shell_window, is_locked, is_plugin_panel, panels,
};

/// The panels the API names, in its order.
const API_PANELS: [&str; 26] = [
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
    "PullRequests",
    "Chapters",
    "MuxQueue",
];

fn api_place(rust_name: &str) -> Option<usize> {
    let name = qt_panel_name(rust_name);
    API_PANELS.iter().position(|panel| *panel == name)
}

pub(super) fn install(cx: &mut App) {
    cx.set_global(PanelApi {
        list: Rc::new(statuses),
        resolve: Rc::new(resolve),
        layouts: Rc::new(layouts),
        apply_layout: Rc::new(|kind, name, cx| {
            in_shell_window(
                active_shell_window(cx),
                cx,
                move |_, window, cx| match kind {
                    LayoutKind::Preset => apply_preset(&name, window, cx),
                    LayoutKind::Saved => {
                        apply_saved_layout(&name, window, cx);
                    }
                },
            );
        }),
    });
    let events = cx.new(|_| PanelEvents);
    cx.set_global(PanelEventsHandle(events));
}

/// Reports the panels of `workspace` that open, close, float or dock.
pub(super) fn follow(workspace: &Entity<DockWorkspace>, cx: &mut App) {
    let last = Rc::new(RefCell::new(panels_of(workspace, cx)));
    let changed = {
        let workspace = workspace.downgrade();
        move |cx: &mut App| {
            let Some(workspace) = workspace.upgrade() else {
                return;
            };
            let now = panels_of(&workspace, cx);
            let before = last.replace(now.clone());
            let events = cx.global::<PanelEventsHandle>().0.clone();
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
}

fn layouts(cx: &App) -> Vec<LayoutStatus> {
    let window = active_shell_window(cx);
    let Some((panels, i18n)) = panels(window, cx).zip(i18n(cx)) else {
        return Vec::new();
    };
    let i18n = i18n.read(cx);
    let locked = is_locked(window, cx).then_some("workspace-layout-is-locked");
    let saved = current_saved_layout(window, cx);
    let preset = saved
        .is_none()
        .then(|| current_preset(window, cx))
        .flatten();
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
    dock(active_shell_window(cx), cx)
        .map(|workspace| panels_of(&workspace, cx))
        .unwrap_or_default()
}

fn panels_of(workspace: &Entity<DockWorkspace>, cx: &mut App) -> Vec<PanelStatus> {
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
    let focused = focused_panel(workspace, &names, cx);
    let plugins: HashMap<String, PluginPanel> = plugin_panels(cx)
        .into_iter()
        .map(|panel| (panel.dock_id.clone(), panel))
        .collect();
    let ws = workspace.read(cx);
    let floating = ws.floating_host().read(cx);
    names
        .iter()
        .filter_map(|name| {
            let open = ws.is_panel_shown(name, cx);
            let plugin = plugins.get(name);
            if is_plugin_panel(name) && !open && plugin.is_none_or(|panel| !panel.is_shown) {
                return None;
            }
            let title = if let Some(entry) = ws.catalog().get(name) {
                entry.title()
            } else if let Some(panel) = plugin {
                panel.title.clone().into()
            } else if let Some(meta) = ws.panel_meta(name) {
                meta.title
            } else {
                let panel = registered.iter().find(|panel| panel.name == *name)?;
                let i18n = i18n(cx)?;
                i18n.read(cx).get(&panel.title_ftl).into_owned().into()
            };
            Some(PanelStatus {
                panel: qt_panel_name(name).to_owned(),
                in_api: api_place(name).is_some(),
                title,
                open,
                floating: !open || floating.is_floating(name),
                focused: focused.as_deref() == Some(name.as_str()),
                icon: plugin.map_or(ids::icon(name).into(), |panel| panel.icon.clone().into()),
                plugin: plugin.map(|panel| panel.plugin_name.clone().into()),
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
    let mut windows = vec![workspace.read(cx).main_window()];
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

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_shell::{GuideSurface, guide_links};

    #[test]
    fn api_panels_cover_every_documented_guide_panel() {
        let missing: Vec<&str> = guide_links()
            .iter()
            .filter(|link| link.kind == GuideSurface::Panel && !link.id.contains('.'))
            .map(|link| link.id)
            .filter(|id| !API_PANELS.contains(id) || resolve(id).is_none())
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
        for required in ["Chapters", "MuxQueue", "PullRequests"] {
            assert!(API_PANELS.contains(&required));
            assert_eq!(resolve(required).as_deref(), Some(required));
        }
    }
}
