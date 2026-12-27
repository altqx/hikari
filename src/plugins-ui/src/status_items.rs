use std::collections::{BTreeMap, BTreeSet};

use gpui::{App, BorrowAppContext as _, Global};
use hikari_plugin_protocol::manifest::StatusItem;
use hikari_settings::WindowId;
use hikari_shell::{PluginStatusItem, PluginStatusTone, set_plugin_status_items};
use hikari_theme::plugin_icon_role;
use serde_json::Value;

use crate::commands::command_id;
use crate::runtime::PluginRuntimeGlobal;

#[derive(Clone, Debug)]
struct Status {
    item: StatusItem,
    tone: PluginStatusTone,
    visible: bool,
}

struct Plugin {
    name: String,
    items: Vec<Status>,
}

/// Outcome of `status_items.set`, as qt-final's `PluginRuntime::setStatusItem` answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusItemOutcome {
    Set,
    NotRunning,
    UnknownItem,
    Empty,
}

/// Status items of the plugins that have loaded.
#[derive(Default)]
struct StatusItems(BTreeMap<String, Plugin>);

impl Global for StatusItems {}

fn tone(name: &str) -> PluginStatusTone {
    match name {
        "warning" => PluginStatusTone::Warning,
        "danger" => PluginStatusTone::Danger,
        _ => PluginStatusTone::Normal,
    }
}

impl StatusItems {
    fn show(&mut self, plugin: &str, name: String, items: Vec<StatusItem>) {
        let items = items
            .into_iter()
            .map(|item| Status {
                item,
                tone: PluginStatusTone::Normal,
                visible: true,
            })
            .collect();
        self.0.insert(plugin.to_owned(), Plugin { name, items });
    }

    fn set(&mut self, plugin: &str, change: &Value) -> StatusItemOutcome {
        let text = |key: &str| change[key].as_str().map(str::to_owned);
        let Some(plugin) = self.0.get_mut(plugin) else {
            return StatusItemOutcome::NotRunning;
        };
        let id = change["item"].as_str().unwrap_or_default();
        let Some(status) = plugin.items.iter_mut().find(|s| s.item.id == id) else {
            return StatusItemOutcome::UnknownItem;
        };
        let mut next = status.clone();
        if let Some(text) = text("text") {
            next.item.text = text;
        }
        if let Some(icon) = text("icon") {
            next.item.icon = icon;
        }
        if let Some(tooltip) = text("tooltip") {
            next.item.tooltip = tooltip;
        }
        if let Some(name) = change["tone"].as_str() {
            next.tone = tone(name);
        }
        if let Some(visible) = change["visible"].as_bool() {
            next.visible = visible;
        }
        if next.item.text.is_empty() && next.item.icon.is_empty() {
            return StatusItemOutcome::Empty;
        }
        *status = next;
        StatusItemOutcome::Set
    }

    fn rows(&self, absent_in: impl Fn(&str) -> BTreeSet<WindowId>) -> Vec<PluginStatusItem> {
        let mut plugins: Vec<_> = self.0.iter().collect();
        plugins.sort_by_cached_key(|(_, plugin)| plugin.name.to_lowercase());
        let mut rows = Vec::new();
        for (id, plugin) in plugins {
            let absent_in = absent_in(id);
            rows.extend(plugin.items.iter().map(
                |Status {
                     item,
                     tone,
                     visible,
                 }| {
                    let icon = plugin_icon_role(id, &item.icon);
                    PluginStatusItem {
                        key: format!("{id}/{}", item.id),
                        title: item.title.clone().into(),
                        plugin_name: plugin.name.clone().into(),
                        text: item.text.clone().into(),
                        icon: (!icon.is_empty()).then(|| icon.into()),
                        tooltip: item.tooltip.clone().into(),
                        tone: *tone,
                        visible: *visible,
                        command: (!item.command.is_empty()).then(|| command_id(id, &item.command)),
                        absent_in: absent_in.clone(),
                    }
                },
            ));
        }
        rows
    }
}

fn update<R>(cx: &mut App, change: impl FnOnce(&mut StatusItems) -> R) -> R {
    cx.default_global::<StatusItems>();
    let (out, rows) = cx.update_global::<StatusItems, _>(|items, cx| {
        let out = change(items);
        let absent_in = |plugin: &str| {
            cx.try_global::<PluginRuntimeGlobal>()
                .map(|rt| rt.with_state(|st| st.absent_in(plugin)))
                .unwrap_or_default()
        };
        (out, items.rows(absent_in))
    });
    set_plugin_status_items(rows, cx);
    out
}

/// Shows the items the plugin's manifest declares, once the plugin has loaded.
pub(crate) fn show_status_items(plugin: &str, cx: &mut App) {
    let declared = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
        rt.with_state(|st| {
            let plugin = st.plugins.get(plugin)?;
            Some((plugin.name.clone(), plugin.manifest.status_items.clone()))
        })
    });
    if let Some((name, items)) = declared {
        update(cx, |shown| shown.show(plugin, name, items));
    }
}

/// Shows the items again in line with the windows each plugin is on in.
pub(crate) fn follow_windows(cx: &mut App) {
    update(cx, |_| ());
}

pub(crate) fn retain_running(cx: &mut App) {
    let running: BTreeSet<String> = cx
        .try_global::<PluginRuntimeGlobal>()
        .map(|rt| {
            rt.with_state(|st| {
                st.plugins
                    .values()
                    .filter(|plugin| st.runs(plugin))
                    .map(|plugin| plugin.id.clone())
                    .collect()
            })
        })
        .unwrap_or_default();
    update(cx, |shown| {
        shown.0.retain(|plugin, _| running.contains(plugin))
    });
}

pub(crate) fn hide_status_items(plugin: &str, cx: &mut App) {
    update(cx, |shown| shown.0.remove(plugin));
}

/// Changes one of the running plugin's status items by the fields of `status_items.set`.
pub fn set_status_item(plugin: &str, change: &Value, cx: &mut App) -> StatusItemOutcome {
    update(cx, |shown| shown.set(plugin, change))
}
