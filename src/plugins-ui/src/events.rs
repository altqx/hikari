use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Global};
use serde_json::Value;

use crate::processes::deliver_to_plugin;

/// The events running plugins subscribed to.
#[derive(Clone, Default)]
pub struct PluginEvents(Arc<Mutex<BTreeMap<String, BTreeSet<String>>>>);

impl Global for PluginEvents {}

impl PluginEvents {
    fn subscribed(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeSet<String>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe(&self, plugin: &str, event: &str) {
        self.subscribed()
            .entry(plugin.to_owned())
            .or_default()
            .insert(event.to_owned());
    }

    pub(crate) fn forget(&self, plugin: &str) {
        self.subscribed().remove(plugin);
    }

    fn subscribers(&self, event: &str) -> Vec<String> {
        self.subscribed()
            .iter()
            .filter(|(_, events)| events.contains(event))
            .map(|(plugin, _)| plugin.clone())
            .collect()
    }
}

/// Queues `name` for every running plugin subscribed to it, or only for `only` when given.
pub fn emit_plugin_event(name: &str, data: &Value, only: Option<&str>, cx: &mut App) {
    let Some(events) = cx.try_global::<PluginEvents>().cloned() else {
        return;
    };
    for plugin in events.subscribers(name) {
        if only.is_none_or(|only| only == plugin) {
            deliver_to_plugin(&plugin, name, data.clone(), Some(name.to_owned()), cx);
        }
    }
}
