use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Global};
use hikari_plugin_runtime::programs::ProgramEvent;
use hikari_shell::active_shell_window;
use serde_json::Value;

use crate::processes::{deliver_program_event, deliver_to_plugin};
use crate::runtime::PluginRuntimeGlobal;

/// The events running plugins subscribed to.
#[derive(Clone, Default)]
pub struct PluginEvents(Arc<Mutex<BTreeMap<String, BTreeSet<String>>>>);

impl Global for PluginEvents {}

impl PluginEvents {
    fn subscribed(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeSet<String>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn hears(&self, plugin: &str, event: &str) -> bool {
        self.subscribed()
            .get(plugin)
            .is_some_and(|events| events.contains(event))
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

/// Queues `program.output` or `program.exited` for the plugin that started the program.
pub fn emit_program_event(event: ProgramEvent, cx: &mut App) {
    let subscribed = cx
        .try_global::<PluginEvents>()
        .is_some_and(|events| events.hears(event.plugin_id(), event.name()));
    if subscribed {
        deliver_program_event(event, cx);
    }
}

/// Waiting events with the same key merge: only news about the same document or settings replaces older news.
fn merge_key(name: &str, data: &Value) -> String {
    let about = data.get("document").or_else(|| data.get("ids"));
    about.map_or_else(|| name.to_owned(), |about| format!("{name} {about}"))
}

/// Queues `name` for every plugin that is on in the window used last and subscribed to it. With `only`, queues it for
/// that plugin whatever the window.
pub fn emit_plugin_event(name: &str, data: &Value, only: Option<&str>, cx: &mut App) {
    let Some(events) = cx.try_global::<PluginEvents>().cloned() else {
        return;
    };
    let window = active_shell_window(cx);
    let is_on = |plugin: &str, cx: &App| {
        cx.try_global::<PluginRuntimeGlobal>().is_none_or(|rt| {
            rt.with_state(|st| {
                let known = st.plugins.get(plugin);
                known.is_some_and(|known| st.is_on_in(known, window))
            })
        })
    };
    for plugin in events.subscribers(name) {
        if only.map_or_else(|| is_on(&plugin, cx), |only| only == plugin) {
            deliver_to_plugin(&plugin, name, data.clone(), Some(merge_key(name, data)), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn news_about_another_document_or_setting_is_never_merged_away() {
        let key = |data| merge_key("x.changed", &data);
        let first = key(json!({ "document": 1, "revision": 4 }));
        assert_eq!(first, key(json!({ "document": 1, "revision": 5 })));
        assert_ne!(first, key(json!({ "document": 2, "revision": 5 })));
        assert_ne!(key(json!({ "ids": ["a"] })), key(json!({ "ids": ["b"] })));
    }
}
