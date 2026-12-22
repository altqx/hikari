use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};

#[derive(Clone, Debug)]
enum LazyPayload {
    Value(Value),
    DocumentChanged {
        document: u64,
        revision: u64,
        step: String,
    },
    Dumped,
}

#[derive(Clone, Debug)]
pub struct ApiEvent {
    pub name: String,
    pub document_id: Option<u64>,
    payload: LazyPayload,
    data: OnceLock<Value>,
    dumped: OnceLock<String>,
}

impl ApiEvent {
    pub fn new(name: impl Into<String>, document_id: Option<u64>, data: Value) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(data.clone());
        Self {
            name: name.into(),
            document_id,
            payload: LazyPayload::Value(data),
            data: cell,
            dumped: OnceLock::new(),
        }
    }

    pub fn document_changed(document: u64, revision: u64, step: String) -> Self {
        Self {
            name: "document.changed".to_owned(),
            document_id: Some(document),
            payload: LazyPayload::DocumentChanged {
                document,
                revision,
                step,
            },
            data: OnceLock::new(),
            dumped: OnceLock::new(),
        }
    }

    pub fn from_dumped(name: impl Into<String>, document_id: Option<u64>, dumped: String) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(dumped);
        Self {
            name: name.into(),
            document_id,
            payload: LazyPayload::Dumped,
            data: OnceLock::new(),
            dumped: cell,
        }
    }

    pub fn has_dump(&self) -> bool {
        self.dumped.get().is_some()
    }

    pub fn data(&self) -> &Value {
        self.data.get_or_init(|| match &self.payload {
            LazyPayload::Value(v) => v.clone(),
            LazyPayload::DocumentChanged {
                document,
                revision,
                step,
            } => json!({
                "document": document,
                "revision": revision,
                "step": step,
            }),
            LazyPayload::Dumped => self
                .dumped
                .get()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null),
        })
    }

    pub fn dumped(&self) -> &str {
        self.dumped.get_or_init(|| match &self.payload {
            LazyPayload::DocumentChanged {
                document,
                revision,
                step,
            } => {
                let mut out = String::with_capacity(48 + step.len());
                let _ = write!(
                    &mut out,
                    "{{\"document\":{document},\"revision\":{revision},\"step\":\"",
                );
                push_json_escaped(&mut out, step);
                out.push_str("\"}");
                out
            }
            LazyPayload::Value(v) => serde_json::to_string(v).unwrap_or_else(|_| "{}".to_owned()),
            LazyPayload::Dumped => "{}".to_owned(),
        })
    }
}

fn push_json_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

pub type EventCallback = Box<dyn FnMut(&ApiEvent) + Send>;

type SharedCallback = Arc<Mutex<EventCallback>>;

struct Subscription {
    id: u64,
    caller_id: String,
    all_documents: bool,
    attached: Vec<u64>,
    events: HashSet<String>,
    callback: SharedCallback,
}

#[derive(Default)]
struct EventBusInner {
    next_id: u64,
    subs: Vec<Subscription>,
    by_event: HashMap<String, Vec<usize>>,
}

impl EventBusInner {
    fn rebuild_index(&mut self) {
        self.by_event.clear();
        for (idx, sub) in self.subs.iter().enumerate() {
            for ev in &sub.events {
                self.by_event.entry(ev.clone()).or_default().push(idx);
            }
        }
    }

    fn is_live(&self, id: u64) -> bool {
        self.subs.iter().any(|s| s.id == id)
    }
}

#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<Mutex<EventBusInner>>,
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
        let mut inner = self.inner.lock().unwrap();
        inner.next_id += 1;
        let id = inner.next_id;
        let event_set: HashSet<String> = events.into_iter().collect();
        let idx = inner.subs.len();
        for ev in &event_set {
            inner.by_event.entry(ev.clone()).or_default().push(idx);
        }
        inner.subs.push(Subscription {
            id,
            caller_id,
            all_documents,
            attached,
            events: event_set,
            callback: Arc::new(Mutex::new(callback)),
        });
        id
    }

    pub fn unsubscribe(&mut self, id: u64) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(pos) = inner.subs.iter().position(|s| s.id == id) {
            inner.subs.remove(pos);
            inner.rebuild_index();
        }
    }

    pub fn unsubscribe_caller(&mut self, caller_id: &str) {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.subs.len();
        inner.subs.retain(|s| s.caller_id != caller_id);
        if inner.subs.len() != before {
            inner.rebuild_index();
        }
    }

    pub fn has_listener(&self, event_name: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .by_event
            .get(event_name)
            .is_some_and(|list| !list.is_empty())
    }

    pub fn command_ran(&mut self, command: &str, ok: bool) {
        if !self.has_listener("command.ran") {
            return;
        }
        let event = ApiEvent::new("command.ran", None, json!({ "command": command, "ok": ok }));
        self.emit(&event, None);
    }

    pub fn emit(&mut self, event: &ApiEvent, editing_target: Option<u64>) {
        let targets: Vec<(u64, SharedCallback)> = {
            let inner = self.inner.lock().unwrap();
            let Some(indices) = inner.by_event.get(&event.name) else {
                return;
            };
            let mut out = Vec::with_capacity(indices.len());
            for &idx in indices {
                let sub = &inner.subs[idx];
                if let Some(doc_id) = event.document_id
                    && !sub.all_documents
                    && editing_target != Some(doc_id)
                    && !sub.attached.contains(&doc_id)
                {
                    continue;
                }
                out.push((sub.id, Arc::clone(&sub.callback)));
            }
            out
        };
        for (id, cb) in targets {
            if !self.inner.lock().unwrap().is_live(id) {
                continue;
            }
            (cb.lock().unwrap())(event);
        }
    }

    pub fn emit_narrowed(&mut self, event: &ApiEvent, narrow: impl Fn(&[u64]) -> ApiEvent) {
        let targets: Vec<(u64, bool, Vec<u64>, SharedCallback)> = {
            let inner = self.inner.lock().unwrap();
            let Some(indices) = inner.by_event.get(&event.name) else {
                return;
            };
            indices
                .iter()
                .map(|&idx| {
                    let sub = &inner.subs[idx];
                    (
                        sub.id,
                        sub.all_documents,
                        sub.attached.clone(),
                        Arc::clone(&sub.callback),
                    )
                })
                .collect()
        };
        for (id, all_documents, attached, cb) in targets {
            if !self.inner.lock().unwrap().is_live(id) {
                continue;
            }
            if all_documents {
                (cb.lock().unwrap())(event);
            } else {
                let narrowed = narrow(&attached);
                (cb.lock().unwrap())(&narrowed);
            }
        }
    }

    pub fn emit_for_caller(&mut self, caller_id: &str, event: &ApiEvent) {
        let targets: Vec<(u64, SharedCallback)> = {
            let inner = self.inner.lock().unwrap();
            let Some(indices) = inner.by_event.get(&event.name) else {
                return;
            };
            indices
                .iter()
                .filter_map(|&idx| {
                    let sub = &inner.subs[idx];
                    (sub.caller_id == caller_id).then(|| (sub.id, Arc::clone(&sub.callback)))
                })
                .collect()
        };
        for (id, cb) in targets {
            if !self.inner.lock().unwrap().is_live(id) {
                continue;
            }
            (cb.lock().unwrap())(event);
        }
    }
}
