use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

#[derive(Clone, Debug)]
pub struct ApiEvent {
    pub name: String,
    pub document_id: Option<u64>,
    data: OnceLock<Value>,
    dumped: OnceLock<String>,
}

impl ApiEvent {
    pub fn new(name: impl Into<String>, document_id: Option<u64>, data: Value) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(data);
        Self {
            name: name.into(),
            document_id,
            data: cell,
            dumped: OnceLock::new(),
        }
    }

    pub fn from_dumped(name: impl Into<String>, document_id: Option<u64>, dumped: String) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(dumped);
        Self {
            name: name.into(),
            document_id,
            data: OnceLock::new(),
            dumped: cell,
        }
    }

    pub fn data(&self) -> &Value {
        self.data.get_or_init(|| {
            self.dumped
                .get()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null)
        })
    }

    pub fn dumped(&self) -> &str {
        self.dumped.get_or_init(|| {
            self.data
                .get()
                .and_then(|v| serde_json::to_string(v).ok())
                .unwrap_or_else(|| "{}".to_owned())
        })
    }
}

pub type EventCallback = Box<dyn FnMut(&ApiEvent) + Send>;

struct Subscription {
    id: u64,
    caller_id: String,
    all_documents: bool,
    attached: Vec<u64>,
    events: HashSet<String>,
    callback: EventCallback,
}

#[derive(Default)]
pub struct EventBus {
    next_id: u64,
    subs: Vec<Subscription>,
    by_event: HashMap<String, Vec<usize>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(
        &mut self,
        caller_id: String,
        all_documents: bool,
        attached: Vec<u64>,
        events: impl IntoIterator<Item = String>,
        callback: EventCallback,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        let event_set: HashSet<String> = events.into_iter().collect();
        let idx = self.subs.len();
        for ev in &event_set {
            self.by_event.entry(ev.clone()).or_default().push(idx);
        }
        self.subs.push(Subscription {
            id,
            caller_id,
            all_documents,
            attached,
            events: event_set,
            callback,
        });
        id
    }

    pub fn unsubscribe(&mut self, id: u64) {
        if let Some(pos) = self.subs.iter().position(|s| s.id == id) {
            self.subs.remove(pos);
            self.rebuild_index();
        }
    }

    pub fn unsubscribe_caller(&mut self, caller_id: &str) {
        let before = self.subs.len();
        self.subs.retain(|s| s.caller_id != caller_id);
        if self.subs.len() != before {
            self.rebuild_index();
        }
    }

    fn rebuild_index(&mut self) {
        self.by_event.clear();
        for (idx, sub) in self.subs.iter().enumerate() {
            for ev in &sub.events {
                self.by_event.entry(ev.clone()).or_default().push(idx);
            }
        }
    }

    pub fn has_listener(&self, event_name: &str) -> bool {
        self.by_event
            .get(event_name)
            .is_some_and(|list| !list.is_empty())
    }

    pub fn emit(&mut self, event: &ApiEvent, editing_target: Option<u64>) {
        let Some(indices) = self.by_event.get(&event.name) else {
            return;
        };
        for &idx in indices {
            let sub = &mut self.subs[idx];
            if let Some(doc_id) = event.document_id
                && !sub.all_documents
                && editing_target != Some(doc_id)
                && !sub.attached.contains(&doc_id)
            {
                continue;
            }
            (sub.callback)(event);
        }
    }

    pub fn emit_for_caller(&mut self, caller_id: &str, event: &ApiEvent) {
        let Some(indices) = self.by_event.get(&event.name) else {
            return;
        };
        for &idx in indices {
            let sub = &mut self.subs[idx];
            if sub.caller_id == caller_id {
                (sub.callback)(event);
            }
        }
    }
}
