use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::widget::validate_widget_tree;
use crate::wit::hikari::plugin::types::{ApiError, InitContext, LogLevel, Tier};
use crate::wit::hikari::plugin::ui::{DialogSpec, WidgetTree};
use crate::{HostCallbacks, HostError, InvocationKind, MIN_TIMER_INTERVAL_MS, PluginPermissions};

pub const MAX_PLUGIN_MEMORY_BYTES: usize = 2 * 1024 * 1024 * 1024;
const MAX_READ_REVISION_RETRIES: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedEvent {
    pub channel: String,
    pub coalesce_key: String,
    pub payload_json: String,
}

/// Coalescing event queue that holds events behind an active command and merges matching keys.
#[derive(Default)]
pub struct EventQueue {
    busy: bool,
    pending: VecDeque<QueuedEvent>,
}

impl EventQueue {
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn enqueue(&mut self, channel: String, coalesce_key: String, payload_json: String) {
        if !coalesce_key.is_empty()
            && let Some(existing) = self
                .pending
                .iter_mut()
                .find(|e| e.channel == channel && e.coalesce_key == coalesce_key)
        {
            existing.payload_json = payload_json;
            return;
        }
        self.pending.push_back(QueuedEvent {
            channel,
            coalesce_key,
            payload_json,
        });
    }

    pub fn drain_ready(&mut self) -> Vec<QueuedEvent> {
        if self.busy {
            return Vec::new();
        }
        self.pending.drain(..).collect()
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

#[derive(Clone, Debug)]
struct ScheduledTimer {
    id: u64,
    interval: Duration,
    repeating: bool,
    next_due: Instant,
    running: bool,
}

/// Timer scheduler holding due timers until load completes and skipping re-entrant `every` ticks.
#[derive(Default)]
pub struct TimerScheduler {
    loading: bool,
    next_id: u64,
    timers: BTreeMap<u64, ScheduledTimer>,
}

impl TimerScheduler {
    pub fn new(loading: bool) -> Self {
        Self {
            loading,
            next_id: 0,
            timers: BTreeMap::new(),
        }
    }

    pub fn finish_load(&mut self) {
        self.loading = false;
    }

    pub fn schedule(
        &mut self,
        background_allowed: bool,
        ms: u32,
        repeating: bool,
        now: Instant,
    ) -> Result<u64, String> {
        if !background_allowed {
            return Err("timers require background permission".to_owned());
        }
        let clamped_ms = if repeating {
            ms.max(MIN_TIMER_INTERVAL_MS)
        } else {
            ms
        };
        let interval = Duration::from_millis(u64::from(clamped_ms));
        self.next_id += 1;
        let id = self.next_id;
        self.timers.insert(
            id,
            ScheduledTimer {
                id,
                interval,
                repeating,
                next_due: now + interval,
                running: false,
            },
        );
        Ok(id)
    }

    pub fn cancel(&mut self, id: u64) {
        self.timers.remove(&id);
    }

    pub fn stop_all(&mut self) {
        self.timers.clear();
    }

    pub fn active_count(&self) -> usize {
        self.timers.len()
    }

    pub fn poll_due(&mut self, now: Instant) -> Vec<(u64, bool)> {
        if self.loading {
            return Vec::new();
        }
        let mut fired = Vec::new();
        let mut remove = Vec::new();
        for timer in self.timers.values_mut() {
            if now < timer.next_due {
                continue;
            }
            if timer.repeating {
                if timer.running {
                    while timer.next_due <= now {
                        timer.next_due += timer.interval;
                    }
                    continue;
                }
                timer.running = true;
                while timer.next_due <= now {
                    timer.next_due += timer.interval;
                }
                fired.push((timer.id, false));
            } else {
                remove.push(timer.id);
                fired.push((timer.id, true));
            }
        }
        for id in remove {
            self.timers.remove(&id);
        }
        fired
    }

    pub fn finish_callback(&mut self, id: u64) {
        if let Some(timer) = self.timers.get_mut(&id) {
            timer.running = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderOutcome {
    Answered(Option<String>),
    Superseded,
    TimedOut,
    ProcessEnded(String),
}

#[derive(Clone, Debug)]
struct ProviderSlot {
    in_flight: Option<u64>,
    queued: Option<(u64, String)>,
}

/// Latest-wins provider request queue supporting late-answer drops and process-end draining.
#[derive(Default)]
pub struct ProviderQueue {
    declared: HashSet<String>,
    next_token: u64,
    slots: HashMap<String, ProviderSlot>,
    outcomes: BTreeMap<u64, ProviderOutcome>,
    dropped_late_answers: usize,
}

impl ProviderQueue {
    pub fn declare(&mut self, kind: impl Into<String>) {
        self.declared.insert(kind.into());
    }

    pub fn is_declared(&self, kind: &str) -> bool {
        self.declared.contains(kind)
    }

    pub fn submit(&mut self, kind: &str, request_json: String) -> Result<(u64, bool), String> {
        if !self.declared.contains(kind) {
            return Err(format!("provider {kind} is not declared"));
        }
        self.next_token += 1;
        let token = self.next_token;
        let slot = self.slots.entry(kind.to_owned()).or_insert(ProviderSlot {
            in_flight: None,
            queued: None,
        });
        if slot.in_flight.is_none() {
            slot.in_flight = Some(token);
            Ok((token, true))
        } else {
            if let Some((old_token, _)) = slot.queued.replace((token, request_json)) {
                self.outcomes.insert(old_token, ProviderOutcome::Superseded);
            }
            Ok((token, false))
        }
    }

    pub fn expire_in_flight(&mut self, kind: &str) -> Option<(u64, String)> {
        let slot = self.slots.get_mut(kind)?;
        if let Some(token) = slot.in_flight.take() {
            self.outcomes.insert(token, ProviderOutcome::TimedOut);
        }
        if let Some((next_token, payload)) = slot.queued.take() {
            slot.in_flight = Some(next_token);
            return Some((next_token, payload));
        }
        None
    }

    pub fn complete(
        &mut self,
        kind: &str,
        token: u64,
        answer: Option<String>,
    ) -> Option<(u64, String)> {
        let Some(slot) = self.slots.get_mut(kind) else {
            self.dropped_late_answers += 1;
            return None;
        };
        if slot.in_flight != Some(token) {
            self.dropped_late_answers += 1;
            return None;
        }
        slot.in_flight = None;
        self.outcomes
            .insert(token, ProviderOutcome::Answered(answer));
        if let Some((next_token, payload)) = slot.queued.take() {
            slot.in_flight = Some(next_token);
            return Some((next_token, payload));
        }
        None
    }

    pub fn end_process(&mut self, reason: &str) {
        for slot in self.slots.values_mut() {
            if let Some(tok) = slot.in_flight.take() {
                self.outcomes
                    .insert(tok, ProviderOutcome::ProcessEnded(reason.to_owned()));
            }
            if let Some((tok, _)) = slot.queued.take() {
                self.outcomes
                    .insert(tok, ProviderOutcome::ProcessEnded(reason.to_owned()));
            }
        }
    }

    pub fn outcome(&self, token: u64) -> Option<&ProviderOutcome> {
        self.outcomes.get(&token)
    }

    pub fn dropped_late_answers(&self) -> usize {
        self.dropped_late_answers
    }
}

/// Execution budget pausing the clock while HikariSub answers host calls.
pub struct ExecutionBudget {
    limit: Duration,
    spent: Duration,
    segment_start: Option<Instant>,
    force_stopped: bool,
}

impl ExecutionBudget {
    pub fn start(limit: Duration, now: Instant) -> Self {
        Self {
            limit,
            spent: Duration::ZERO,
            segment_start: Some(now),
            force_stopped: false,
        }
    }

    pub fn pause_for_host_call(&mut self, now: Instant) {
        if let Some(start) = self.segment_start.take() {
            self.spent += now.saturating_duration_since(start);
        }
    }

    pub fn resume_after_host_call(&mut self, now: Instant) {
        if self.segment_start.is_none() {
            self.segment_start = Some(now);
        }
    }

    pub fn request_force_stop(&mut self) {
        self.force_stopped = true;
    }

    pub fn elapsed_plugin_time(&self, now: Instant) -> Duration {
        match self.segment_start {
            Some(start) => self.spent + now.saturating_duration_since(start),
            None => self.spent,
        }
    }

    pub fn is_exhausted(&self, now: Instant) -> bool {
        self.force_stopped || self.elapsed_plugin_time(now) >= self.limit
    }

    pub fn is_force_stopped(&self) -> bool {
        self.force_stopped
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    pub message: String,
    pub place: String,
    pub traceback: Vec<String>,
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.place, self.message)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandInvocation {
    pub args: Value,
    pub via: String,
}

pub type CommandHandler = Box<
    dyn FnMut(&mut SessionContext<'_>, &CommandInvocation) -> Result<Value, ScriptError> + Send,
>;
pub type EventHandler = Box<dyn FnMut(&mut SessionContext<'_>, &Value) + Send>;

pub struct SessionContext<'a> {
    pub init: &'a InitContext,
    pub callbacks: &'a mut dyn HostCallbacks,
    pub settings: &'a mut BTreeMap<String, Value>,
    pub subscriptions: &'a mut HashSet<String>,
    pub invocation: InvocationKind,
    pub edit_locked: &'a mut bool,
    pub logs: &'a mut Vec<(LogLevel, bool, String)>,
}

impl SessionContext<'_> {
    pub fn api_call(&mut self, operation: &str, params: Value) -> Result<Value, ApiError> {
        let raw = self.callbacks.api_call(operation, &params.to_string())?;
        serde_json::from_str(&raw).map_err(|e| ApiError {
            code: "invalid_json".to_owned(),
            message: e.to_string(),
            data_json: None,
        })
    }

    pub fn print_log(&mut self, text: &str) {
        self.logs.push((LogLevel::Info, false, text.to_owned()));
        self.callbacks.notify(LogLevel::Info, false, text);
    }

    pub fn get_setting(&mut self, id: &str) -> Option<Value> {
        if let Some(raw) = self.callbacks.setting_get(id)
            && let Ok(v) = serde_json::from_str(&raw)
        {
            self.settings.insert(id.to_owned(), v);
        }
        self.settings.get(id).cloned()
    }

    pub fn set_setting(&mut self, id: &str, value: Value) -> Result<(), String> {
        self.callbacks.setting_set(id, &value.to_string())?;
        self.settings.insert(id.to_owned(), value);
        Ok(())
    }

    pub fn panel_render(
        &mut self,
        panel_id: &str,
        tree: &WidgetTree,
        caller_place: &str,
    ) -> Result<(), ScriptError> {
        validate_widget_tree(tree).map_err(|e| ScriptError {
            message: e.to_string(),
            place: caller_place.to_owned(),
            traceback: vec![caller_place.to_owned()],
        })?;
        self.callbacks
            .panel_render(panel_id, tree)
            .map_err(|msg| ScriptError {
                message: msg,
                place: caller_place.to_owned(),
                traceback: vec![caller_place.to_owned()],
            })
    }

    pub fn dialog_ask(&mut self, dialog_id: &str, spec: &DialogSpec) -> Result<Value, ScriptError> {
        let raw = self
            .callbacks
            .dialog_ask(dialog_id, spec)
            .map_err(|msg| ScriptError {
                message: msg,
                place: "dialog.ask".to_owned(),
                traceback: vec!["dialog.ask".to_owned()],
            })?;
        serde_json::from_str(&raw).map_err(|e| ScriptError {
            message: e.to_string(),
            place: "dialog.ask".to_owned(),
            traceback: vec!["dialog.ask".to_owned()],
        })
    }

    pub fn files_call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        let raw = self.callbacks.files_call(op, &params.to_string())?;
        serde_json::from_str(&raw).map_err(|e| e.to_string())
    }

    pub fn net_call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        let raw = self.callbacks.net_call(op, &params.to_string())?;
        serde_json::from_str(&raw).map_err(|e| e.to_string())
    }

    /// Reads all document lines across pages at one consistent revision, retrying on revision drift.
    pub fn read_document_paged(&mut self, page_size: usize) -> Result<(u64, Vec<Value>), ApiError> {
        let page_size = page_size.max(1);
        for _attempt in 0..MAX_READ_REVISION_RETRIES {
            let mut offset = 0usize;
            let mut revision: Option<u64> = None;
            let mut all_lines = Vec::new();
            loop {
                let page = self.api_call(
                    "lines.list",
                    json!({ "offset": offset, "limit": page_size }),
                )?;
                let rev = page.get("revision").and_then(Value::as_u64).unwrap_or(0);
                if let Some(expected) = revision {
                    if rev != expected {
                        break;
                    }
                } else {
                    revision = Some(rev);
                }
                let batch = page
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let count = batch.len();
                all_lines.extend(batch);
                let has_more = page
                    .get("has_more")
                    .and_then(Value::as_bool)
                    .unwrap_or(count == page_size);
                if !has_more || count == 0 {
                    return Ok((revision.unwrap_or(0), all_lines));
                }
                offset += count;
            }
        }
        Err(ApiError {
            code: "busy".to_owned(),
            message: "document kept changing while reading".to_owned(),
            data_json: None,
        })
    }

    /// Stages document edits under the edit lock and flushes them in a single `lines.apply` call.
    pub fn run_edit<F>(&mut self, base_revision: u64, f: F) -> Result<Option<Value>, ApiError>
    where
        F: FnOnce(&mut Vec<Value>) -> Result<(), ApiError>,
    {
        if *self.edit_locked {
            return Err(ApiError {
                code: "busy".to_owned(),
                message: "nested edit is not allowed".to_owned(),
                data_json: None,
            });
        }
        *self.edit_locked = true;
        let mut ops = Vec::new();
        let stage_res = f(&mut ops);
        let outcome = match stage_res {
            Err(err) => Err(err),
            Ok(()) if ops.is_empty() => Ok(None),
            Ok(()) => self
                .api_call(
                    "lines.apply",
                    json!({ "revision": base_revision, "operations": ops }),
                )
                .map(Some),
        };
        *self.edit_locked = false;
        outcome
    }
}

/// Host-side plugin execution session coordinating handlers, events, timers, providers, and limits.
pub struct PluginSession {
    pub init: InitContext,
    pub permissions: PluginPermissions,
    pub memory_cap_bytes: usize,
    pub peak_memory_bytes: usize,
    pub load_error: Option<String>,
    pub settings: BTreeMap<String, Value>,
    pub subscriptions: HashSet<String>,
    pub event_queue: EventQueue,
    pub timers: TimerScheduler,
    pub providers: ProviderQueue,
    pub logs: Vec<(LogLevel, bool, String)>,
    edit_locked: bool,
    commands: HashMap<String, CommandHandler>,
    formats: HashSet<String>,
    event_handlers: HashMap<String, Vec<EventHandler>>,
    panel_handlers: HashMap<String, Vec<EventHandler>>,
    dialog_handlers: HashMap<String, Vec<EventHandler>>,
}

impl PluginSession {
    pub fn new(init: InitContext, permissions: PluginPermissions, memory_cap_bytes: usize) -> Self {
        Self {
            init,
            permissions,
            memory_cap_bytes: memory_cap_bytes.min(MAX_PLUGIN_MEMORY_BYTES),
            peak_memory_bytes: 0,
            load_error: None,
            settings: BTreeMap::new(),
            subscriptions: HashSet::new(),
            event_queue: EventQueue::default(),
            timers: TimerScheduler::new(true),
            providers: ProviderQueue::default(),
            logs: Vec::new(),
            edit_locked: false,
            commands: HashMap::new(),
            formats: HashSet::new(),
            event_handlers: HashMap::new(),
            panel_handlers: HashMap::new(),
            dialog_handlers: HashMap::new(),
        }
    }

    pub fn tier(&self) -> Tier {
        self.init.tier
    }

    pub fn try_alloc_memory(&mut self, bytes: usize) -> Result<(), HostError> {
        if bytes > self.memory_cap_bytes {
            return Err(HostError::MemoryLimitExceeded(format!(
                "requested {bytes} bytes exceeds cap {}",
                self.memory_cap_bytes
            )));
        }
        self.peak_memory_bytes = self.peak_memory_bytes.max(bytes);
        Ok(())
    }

    pub fn fail_load(&mut self, error: impl Into<String>) {
        self.load_error = Some(error.into());
    }

    pub fn retry_start(&mut self) {
        self.load_error = None;
        self.timers.finish_load();
    }

    pub fn register_command(&mut self, id: &str, handler: CommandHandler) -> Result<(), String> {
        if !self.permissions.declared_commands.contains(id) {
            return Err(format!("command {id} is not declared"));
        }
        if self.commands.contains_key(id) {
            return Err(format!("command {id} already has a handler"));
        }
        self.commands.insert(id.to_owned(), handler);
        Ok(())
    }

    pub fn register_format(&mut self, id: &str) -> Result<(), String> {
        if !self.permissions.declared_formats.contains(id) {
            return Err(format!("format {id} is not declared"));
        }
        if !self.formats.insert(id.to_owned()) {
            return Err(format!("format {id} already has a handler"));
        }
        Ok(())
    }

    pub fn on_event(
        &mut self,
        event: &str,
        callbacks: &mut dyn HostCallbacks,
        handler: EventHandler,
    ) -> Result<(), String> {
        if self.subscriptions.insert(event.to_owned()) {
            callbacks.subscribe(event)?;
        }
        self.event_handlers
            .entry(event.to_owned())
            .or_default()
            .push(handler);
        Ok(())
    }

    pub fn on_panel(&mut self, panel_id: &str, handler: EventHandler) {
        self.panel_handlers
            .entry(panel_id.to_owned())
            .or_default()
            .push(handler);
    }

    pub fn on_dialog(&mut self, dialog_id: &str, handler: EventHandler) {
        self.dialog_handlers
            .entry(dialog_id.to_owned())
            .or_default()
            .push(handler);
    }

    pub fn update_setting_from_manager(&mut self, id: &str, value: Value) {
        self.settings.insert(id.to_owned(), value);
    }

    pub fn run_command(
        &mut self,
        id: &str,
        invocation: &CommandInvocation,
        callbacks: &mut dyn HostCallbacks,
    ) -> Result<Value, ScriptError> {
        if let Some(ref err) = self.load_error {
            return Err(ScriptError {
                message: format!("plugin failed to load: {err}"),
                place: "load".to_owned(),
                traceback: vec![],
            });
        }
        let mut handler = self.commands.remove(id).ok_or_else(|| ScriptError {
            message: format!("unknown command {id}"),
            place: "command".to_owned(),
            traceback: vec![],
        })?;
        self.event_queue.set_busy(true);
        let result = {
            let mut ctx = SessionContext {
                init: &self.init,
                callbacks,
                settings: &mut self.settings,
                subscriptions: &mut self.subscriptions,
                invocation: InvocationKind::Command,
                edit_locked: &mut self.edit_locked,
                logs: &mut self.logs,
            };
            handler(&mut ctx, invocation)
        };
        self.commands.insert(id.to_owned(), handler);
        self.event_queue.set_busy(false);
        result
    }

    pub fn dispatch_event(
        &mut self,
        event: &str,
        payload: &Value,
        callbacks: &mut dyn HostCallbacks,
    ) {
        let Some(mut handlers) = self.event_handlers.remove(event) else {
            return;
        };
        for h in &mut handlers {
            let mut ctx = SessionContext {
                init: &self.init,
                callbacks,
                settings: &mut self.settings,
                subscriptions: &mut self.subscriptions,
                invocation: InvocationKind::OtherEvent,
                edit_locked: &mut self.edit_locked,
                logs: &mut self.logs,
            };
            h(&mut ctx, payload);
        }
        self.event_handlers.insert(event.to_owned(), handlers);
    }

    pub fn dispatch_panel(
        &mut self,
        panel_id: &str,
        payload: &Value,
        callbacks: &mut dyn HostCallbacks,
    ) {
        let Some(mut handlers) = self.panel_handlers.remove(panel_id) else {
            return;
        };
        for h in &mut handlers {
            let mut ctx = SessionContext {
                init: &self.init,
                callbacks,
                settings: &mut self.settings,
                subscriptions: &mut self.subscriptions,
                invocation: InvocationKind::PanelEvent,
                edit_locked: &mut self.edit_locked,
                logs: &mut self.logs,
            };
            h(&mut ctx, payload);
        }
        self.panel_handlers.insert(panel_id.to_owned(), handlers);
    }

    pub fn dispatch_dialog(
        &mut self,
        dialog_id: &str,
        payload: &Value,
        callbacks: &mut dyn HostCallbacks,
    ) {
        let Some(mut handlers) = self.dialog_handlers.remove(dialog_id) else {
            return;
        };
        for h in &mut handlers {
            let mut ctx = SessionContext {
                init: &self.init,
                callbacks,
                settings: &mut self.settings,
                subscriptions: &mut self.subscriptions,
                invocation: InvocationKind::PanelEvent,
                edit_locked: &mut self.edit_locked,
                logs: &mut self.logs,
            };
            h(&mut ctx, payload);
        }
        self.dialog_handlers.insert(dialog_id.to_owned(), handlers);
    }
}

/// Validates that a plugin command return string is well-formed JSON (rejecting NaN/Infinity/invalid).
pub fn validate_json_result(raw: &str) -> Result<Value, ScriptError> {
    serde_json::from_str(raw).map_err(|e| ScriptError {
        message: format!("command result is not valid JSON: {e}"),
        place: "result".to_owned(),
        traceback: vec![],
    })
}
