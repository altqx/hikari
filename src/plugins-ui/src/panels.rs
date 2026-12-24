use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, Global};
use hikari_plugin_protocol::DEFAULT_PANEL_ICON;
use hikari_plugin_runtime::process::ProcessState;
use hikari_settings::WindowId;
use hikari_shell::{MenuItem, active_shell_window};
use serde_json::{Map, Value, json};

use crate::files::grant_dropped;
use crate::processes::{deliver_to_plugin, plugin_process_state};
use crate::runtime::PluginRuntimeGlobal;
use crate::surface::values::{flag, items, take_event, text};
use crate::wiring::{COMMAND_PLUGINS, tr};

const PANEL_EVENT: &str = "panel.event";
/// The command behind the rows a plugin adds to its panel's ⋯ menu.
pub const COMMAND_PANEL_MENU: &str = "PLUGIN_PANEL_MENU";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PanelStatus {
    Missing,
    Off,
    /// The Project of the panel's window turns the plugin off.
    OffInProject,
    Running,
    Failed(String),
    Stopped(String),
}

pub(crate) fn dock_id(plugin: &str, panel: &str) -> String {
    format!("plugin:{plugin}/{panel}")
}

fn plugin_and_panel(dock: &str) -> Option<(&str, &str)> {
    dock.strip_prefix("plugin:")?.split_once('/')
}

/// A panel of a running plugin, for View › Panels and the command palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPanel {
    /// The panel's name in the dock, for `hikari_shell::request_panel`.
    pub dock_id: String,
    pub title: String,
    pub icon: String,
    pub plugin_name: String,
    /// Whether the plugin is on in the window used last.
    pub is_shown: bool,
}

/// The panels of the running plugins, by plugin name.
pub fn plugin_panels(cx: &App) -> Vec<PluginPanel> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() else {
        return Vec::new();
    };
    let window = active_shell_window(cx);
    let mut panels = rt.with_state(|st| {
        let widgets = st.widget_panels.values();
        let widgets = widgets.map(|p| (&p.plugin_id, &p.dock_id, &p.title, Some(&p.icon_role)));
        let webviews = st.webview_panels.values();
        let webviews = webviews.map(|p| (&p.plugin_id, &p.dock_id, &p.title, p.icon.as_ref()));
        widgets
            .chain(webviews)
            .filter_map(|(plugin, dock_id, title, icon)| {
                let plugin = st.plugins.get(plugin).filter(|p| st.runs(p))?;
                Some(PluginPanel {
                    dock_id: dock_id.clone(),
                    title: title.clone(),
                    icon: icon.map_or(DEFAULT_PANEL_ICON, String::as_str).to_owned(),
                    plugin_name: plugin.name.clone(),
                    is_shown: st.is_on_in(plugin, window),
                })
            })
            .collect::<Vec<_>>()
    });
    panels.sort_by_cached_key(|p| (p.plugin_name.to_lowercase(), p.title.to_lowercase()));
    panels
}

pub(crate) fn panel_status(plugin: &str, panel: &str, window: WindowId, cx: &App) -> PanelStatus {
    let known = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
        rt.with_state(|st| {
            let known = st.plugins.get(plugin)?;
            let declares = known.manifest.panels.iter().any(|p| p.id == panel);
            let off = if st.is_on_in(known, window) {
                None
            } else if st.turned_off_by_project(plugin, window) {
                Some(PanelStatus::OffInProject)
            } else {
                Some(PanelStatus::Off)
            };
            declares.then(|| (off, known.last_error.clone().unwrap_or_default()))
        })
    });
    match (known, plugin_process_state(plugin, cx)) {
        (None, _) => PanelStatus::Missing,
        (Some((Some(off), _)), _) => off,
        (Some((_, reason)), Some(ProcessState::LoadFailed)) => PanelStatus::Failed(reason),
        (Some((_, reason)), Some(ProcessState::Stopped)) => PanelStatus::Stopped(reason),
        _ => PanelStatus::Running,
    }
}

/// Sends the plugin an event of its panel, with the panel's current `values`.
pub(crate) fn send_panel_event(dock: &str, mut event: Map<String, Value>, cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    let known = rt.with_state_mut(|st, _| {
        if let Some(page) = st.webview_panels.get(dock) {
            event.insert("panel".to_owned(), json!(page.panel_id));
            return Some((page.plugin_id.clone(), None));
        }
        let panel = st.widget_panels.get_mut(dock)?;
        let replaces = take_event(dock, &event, &mut panel.values);
        event.insert("panel".to_owned(), json!(panel.panel_id));
        event.insert("values".to_owned(), Value::Object(panel.values.clone()));
        Some((panel.plugin_id.clone(), replaces))
    });
    if let Some((plugin, replaces)) = known {
        deliver_to_plugin(&plugin, PANEL_EVENT, Value::Object(event), replaces, cx);
    }
}

/// Gives a plugin what the page of its web view panel sent it.
pub fn send_page_message(dock: &str, data: Value, cx: &mut App) {
    let event = Map::from_iter([
        ("kind".to_owned(), json!("message")),
        ("data".to_owned(), data),
    ]);
    send_panel_event(dock, event, cx);
}

#[derive(Clone, Default)]
struct ShownPanels(Rc<RefCell<BTreeMap<String, usize>>>);

impl Global for ShownPanels {}

/// Counts a panel as shown for as long as it lives.
pub struct ShownMark {
    dock: String,
    shown: ShownPanels,
}

impl ShownMark {
    pub fn new(dock: &str, cx: &mut App) -> Self {
        let shown = cx.default_global::<ShownPanels>().clone();
        *shown.0.borrow_mut().entry(dock.to_owned()).or_default() += 1;
        let opened = dock.to_owned();
        cx.defer(move |cx| send_show(&opened, cx));
        Self {
            dock: dock.to_owned(),
            shown,
        }
    }
}

impl Drop for ShownMark {
    fn drop(&mut self) {
        let mut shown = self.shown.0.borrow_mut();
        if let Some(count) = shown.get_mut(&self.dock) {
            *count -= 1;
            if *count == 0 {
                shown.remove(&self.dock);
            }
        }
    }
}

fn send_show(dock: &str, cx: &mut App) {
    let event = Map::from_iter([("kind".to_owned(), json!("show"))]);
    send_panel_event(dock, event, cx);
}

/// Tells a plugin that just started which of its panels are open.
pub(crate) fn announce_shown_panels(plugin: &str, cx: &mut App) {
    let own = dock_id(plugin, "");
    let shown = cx.default_global::<ShownPanels>().clone();
    let docks: Vec<String> = shown
        .0
        .borrow()
        .keys()
        .filter(|dock| dock.starts_with(&own))
        .cloned()
        .collect();
    for dock in docks {
        send_show(&dock, cx);
    }
}

/// The rows a plugin puts first in its panel's ⋯ menu.
pub fn plugin_panel_menu(dock: &str, cx: &App) -> Vec<MenuItem> {
    let tree = cx
        .try_global::<PluginRuntimeGlobal>()
        .and_then(|rt| rt.with_state(|st| st.widget_panels.get(dock).and_then(|p| p.tree.clone())));
    let Some(tree) = tree else {
        return Vec::new();
    };
    items(&tree, "menu")
        .iter()
        .map(|row| {
            let args = json!({ "dock": dock, "row": text(row, "id") });
            let item = MenuItem::literal(COMMAND_PANEL_MENU, text(row, "text").to_owned())
                .args(args)
                .enabled(!flag(row, "disabled"));
            match row["checked"].as_bool() {
                Some(checked) => item.checked(checked).into(),
                None => item.into(),
            }
        })
        .collect()
}

/// The "About" row of a plugin panel's ⋯ menu; none when the panel's plugin is gone.
pub fn plugin_panel_about(dock: &str, cx: &App) -> Option<MenuItem> {
    let (plugin, panel) = plugin_and_panel(dock)?;
    if panel_status(plugin, panel, active_shell_window(cx), cx) == PanelStatus::Missing {
        return None;
    }
    let rt = cx.try_global::<PluginRuntimeGlobal>()?;
    let name = rt.with_state(|st| st.plugins.get(plugin).map(|p| p.name.clone()))?;
    let label = tr(cx, "plugins-about", &[("arg1", name.replace('&', "&&"))]);
    let row = MenuItem::literal(COMMAND_PLUGINS, label)
        .icon("about")
        .args(json!({ "plugin": plugin }));
    Some(row.into())
}

/// Whether `dock` is a plugin's panel whose plugin no longer brings it.
pub fn plugin_panel_missing(dock: &str, cx: &App) -> bool {
    plugin_and_panel(dock).is_some_and(|(plugin, panel)| {
        panel_status(plugin, panel, active_shell_window(cx), cx) == PanelStatus::Missing
    })
}

pub(crate) fn choose_panel_menu(args: &Value, cx: &mut App) {
    let event = json!({ "kind": "menu", "widget": text(args, "row") });
    if let Value::Object(event) = event {
        send_panel_event(text(args, "dock"), event, cx);
    }
}

pub(crate) fn drop_files(dock: &str, plugin: &str, paths: &[PathBuf], cx: &mut App) {
    let files: Vec<Value> = paths
        .iter()
        .filter_map(|path| grant_dropped(plugin, path, cx))
        .collect();
    if files.is_empty() {
        return;
    }
    if let Value::Object(event) = json!({ "kind": "drop", "files": files }) {
        send_panel_event(dock, event, cx);
    }
}
