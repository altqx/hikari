use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Global};
use hikari_plugin_protocol::manifest::StatusItem;
use hikari_theme::plugin_icon_role;
use serde_json::Value;

use crate::runtime::PluginRuntimeGlobal;

const COMMAND_PREFIX: &str = "plugin.";

/// A plugin's status-bar item as the status bar shows it, in the order of qt-final's `statusItems()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginStatusBarItem {
    pub key: String,
    pub plugin: String,
    pub plugin_name: String,
    pub item: String,
    pub title: String,
    pub text: String,
    pub icon: String,
    pub tooltip: String,
    pub tone: String,
    pub command: Option<String>,
}

/// Receives every plugin status item after each change; the app hands it to the status bar.
pub type StatusItemsSink = Arc<dyn Fn(Vec<PluginStatusBarItem>, &mut App) + Send + Sync>;

#[derive(Clone)]
pub struct PluginStatusItemsSink(pub StatusItemsSink);

impl Global for PluginStatusItemsSink {}

#[derive(Clone, Debug)]
struct Status {
    item: StatusItem,
    tone: String,
    visible: bool,
}

#[derive(Default)]
struct Declared {
    name: String,
    items: Vec<StatusItem>,
}

#[derive(Default)]
struct Table {
    declared: BTreeMap<String, Declared>,
    status: BTreeMap<String, Vec<Status>>,
}

/// Outcome of `status_items.set`, as qt-final's `PluginRuntime::setStatusItem` answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusItemOutcome {
    Set,
    NotRunning,
    UnknownItem,
    Empty,
}

/// Status items of running plugins; shared with the plugin host's service thread.
#[derive(Clone, Default)]
pub struct StatusItemsTable(Arc<Mutex<Table>>);

impl StatusItemsTable {
    fn lock(&self) -> std::sync::MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the declared items of enabled plugins; drops the state of plugins that are gone.
    pub fn declare(&self, plugins: Vec<(String, String, Vec<StatusItem>)>) {
        let mut table = self.lock();
        table.declared = plugins
            .into_iter()
            .map(|(id, name, items)| (id, Declared { name, items }))
            .collect();
        let Table { declared, status } = &mut *table;
        status.retain(|id, _| declared.contains_key(id));
    }

    pub fn set(&self, plugin: &str, params: &Value) -> StatusItemOutcome {
        let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
        let item_id = params.get("item").and_then(Value::as_str).unwrap_or("");
        let mut table = self.lock();
        let Table { declared, status } = &mut *table;
        let Some(declared) = declared.get(plugin) else {
            return StatusItemOutcome::NotRunning;
        };
        let list = status.entry(plugin.to_owned()).or_insert_with(|| {
            declared
                .items
                .iter()
                .map(|item| Status {
                    item: item.clone(),
                    tone: "normal".to_owned(),
                    visible: true,
                })
                .collect()
        });
        let Some(found) = list.iter_mut().find(|s| s.item.id == item_id) else {
            return StatusItemOutcome::UnknownItem;
        };
        let mut next = found.clone();
        if let Some(v) = text("text") {
            next.item.text = v;
        }
        if let Some(v) = text("icon") {
            next.item.icon = v;
        }
        if let Some(v) = text("tooltip") {
            next.item.tooltip = v;
        }
        if let Some(v) = text("tone") {
            next.tone = v;
        }
        if let Some(v) = params.get("visible").and_then(Value::as_bool) {
            next.visible = v;
        }
        if next.item.text.is_empty() && next.item.icon.is_empty() {
            return StatusItemOutcome::Empty;
        }
        *found = next;
        StatusItemOutcome::Set
    }

    pub fn items(&self) -> Vec<PluginStatusBarItem> {
        let table = self.lock();
        let mut plugins: Vec<(&String, &Vec<Status>)> = table.status.iter().collect();
        plugins.sort_by_key(|(id, _)| {
            table
                .declared
                .get(*id)
                .map(|d| d.name.to_lowercase())
                .unwrap_or_default()
        });
        let mut out = Vec::new();
        for (plugin, list) in plugins {
            let name = table
                .declared
                .get(plugin)
                .map(|d| d.name.clone())
                .unwrap_or_default();
            for s in list.iter().filter(|s| s.visible) {
                out.push(PluginStatusBarItem {
                    key: format!("{plugin}/{}", s.item.id),
                    plugin: plugin.clone(),
                    plugin_name: name.clone(),
                    item: s.item.id.clone(),
                    title: s.item.title.clone(),
                    text: s.item.text.clone(),
                    icon: plugin_icon_role(plugin, &s.item.icon),
                    tooltip: s.item.tooltip.clone(),
                    tone: s.tone.clone(),
                    command: (!s.item.command.is_empty())
                        .then(|| format!("{COMMAND_PREFIX}{plugin}.{}", s.item.command)),
                });
            }
        }
        out
    }
}

impl Global for StatusItemsTable {}

/// Re-reads which plugins may show status items and sends the current items to the status bar.
pub fn refresh_status_items(cx: &mut App) {
    let Some(table) = cx.try_global::<StatusItemsTable>().cloned() else {
        return;
    };
    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
        table.declare(rt.with_state(|st| {
            st.plugins
                .values()
                .filter(|p| p.enabled && !p.manifest.status_items.is_empty())
                .map(|p| {
                    (
                        p.id.clone(),
                        p.name.clone(),
                        p.manifest.status_items.clone(),
                    )
                })
                .collect()
        }));
    }
    publish_status_items(cx);
}

pub fn publish_status_items(cx: &mut App) {
    let Some(table) = cx.try_global::<StatusItemsTable>().cloned() else {
        return;
    };
    if let Some(sink) = cx.try_global::<PluginStatusItemsSink>().cloned() {
        (sink.0)(table.items(), cx);
    }
}
