use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{App, Global};
use hikari_plugin_runtime::supervisor::{HostError, PluginSupervisor};
use serde_json::Value;

use crate::runtime::PluginRuntimeGlobal;
use crate::wiring::answer_service;

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(30);

struct Timer {
    due: Instant,
    every: Option<Duration>,
}

#[derive(Default)]
struct Table {
    subscribed: BTreeMap<String, BTreeSet<String>>,
    timers: BTreeMap<(String, u64), Timer>,
}

/// The events running plugins subscribed to and the timers they set.
#[derive(Clone, Default)]
pub struct PluginEvents(Arc<Mutex<Table>>);

impl Global for PluginEvents {}

impl PluginEvents {
    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe(&self, plugin: &str, event: &str) {
        self.table()
            .subscribed
            .entry(plugin.to_owned())
            .or_default()
            .insert(event.to_owned());
    }

    pub(crate) fn schedule(&self, plugin: &str, id: u64, ms: u32, repeating: bool) {
        let interval = Duration::from_millis(u64::from(ms));
        self.table().timers.insert(
            (plugin.to_owned(), id),
            Timer {
                due: Instant::now() + interval,
                every: repeating.then_some(interval),
            },
        );
    }

    pub(crate) fn cancel(&self, plugin: &str, id: u64) {
        self.table().timers.remove(&(plugin.to_owned(), id));
    }

    pub(crate) fn forget(&self, plugin: &str) {
        let mut table = self.table();
        table.subscribed.remove(plugin);
        table.timers.retain(|(p, _), _| p != plugin);
    }

    fn subscribers(&self, event: &str) -> Vec<String> {
        self.table()
            .subscribed
            .iter()
            .filter(|(_, events)| events.contains(event))
            .map(|(plugin, _)| plugin.clone())
            .collect()
    }

    fn take_due(&self, now: Instant) -> Vec<(String, u64, bool)> {
        let mut table = self.table();
        let mut due = Vec::new();
        table.timers.retain(|(plugin, id), timer| {
            if timer.due > now {
                return true;
            }
            due.push((plugin.clone(), *id, timer.every.is_none()));
            match timer.every {
                Some(every) => {
                    timer.due = now + every;
                    true
                }
                None => false,
            }
        });
        due
    }
}

fn deliver(
    rt: &PluginRuntimeGlobal,
    events: &PluginEvents,
    plugin: &str,
    send: impl FnOnce(&mut PluginSupervisor) -> Result<(), HostError>,
) {
    let supervisor = rt.with_state(|st| st.supervisor.clone());
    if let Err(HostError::NotStarted | HostError::Crashed(_)) = supervisor.try_with(send) {
        events.forget(plugin);
    }
}

/// Hands `name` to every running plugin subscribed to it, or only to `only` when given.
pub fn emit_plugin_event(name: &str, data: &Value, only: Option<&str>, cx: &mut App) {
    let (Some(rt), Some(events)) = (
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
        cx.try_global::<PluginEvents>().cloned(),
    ) else {
        return;
    };
    for plugin in events.subscribers(name) {
        if only.is_some_and(|only| only != plugin) {
            continue;
        }
        deliver(&rt, &events, &plugin, |sup| {
            sup.send_event(
                &plugin,
                name,
                data,
                CALLBACK_TIMEOUT,
                &mut |plugin, call| answer_service(cx, plugin, call),
            )
        });
    }
}

/// Calls running plugins back for the timers that are due.
pub fn fire_plugin_timers(cx: &mut App) {
    let (Some(rt), Some(events)) = (
        cx.try_global::<PluginRuntimeGlobal>().cloned(),
        cx.try_global::<PluginEvents>().cloned(),
    ) else {
        return;
    };
    for (plugin, id, last) in events.take_due(Instant::now()) {
        deliver(&rt, &events, &plugin, |sup| {
            sup.fire_timer(&plugin, id, last, CALLBACK_TIMEOUT, &mut |plugin, call| {
                answer_service(cx, plugin, call)
            })
        });
    }
}
