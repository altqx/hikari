use crate::registry::{AutomationRegistry, RegisteredScript, is_builtin_script};
use crate::script_approval::{LoadPermission, content_sha256};
use crate::script_host::{
    DialogHandler, LuaScriptHost, ScriptHostEvent, ScriptHostState, ServiceHandler,
};
use hikari_lua_protocol::{MacroSnapshot, ScriptState, ScriptStatus};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

pub const MIN_TRACE_LEVEL: i32 = 0;
pub const MAX_TRACE_LEVEL: i32 = 5;

pub type IncludesFor = Arc<dyn Fn(&str) -> String + Send + Sync + 'static>;
/// Whether a script may load now; [`ScriptApprovals`](crate::ScriptApprovals) has the rule.
pub type PermissionFor = Arc<dyn Fn(&str) -> LoadPermission + Send + Sync + 'static>;
pub type ManagerObserver = Arc<dyn Fn() + Send + Sync + 'static>;

struct ScriptEntry {
    host: Arc<LuaScriptHost>,
    generation: u64,
    sha256: String,
    modified: Option<SystemTime>,
    /// The version that worked before the reload that is under way.
    before: Option<Box<ScriptEntry>>,
}

impl ScriptEntry {
    fn terminate(&self) {
        self.host.terminate();
        if let Some(before) = &self.before {
            before.terminate();
        }
    }
}

fn read_sha256(path: &str) -> String {
    if is_builtin_script(path) {
        return String::new();
    }
    std::fs::read(path)
        .map(|bytes| content_sha256(&bytes))
        .unwrap_or_default()
}

fn to_protocol_state(state: ScriptHostState) -> ScriptState {
    match state {
        ScriptHostState::Idle | ScriptHostState::Loading => ScriptState::Loading,
        ScriptHostState::Ready => ScriptState::Ready,
        ScriptHostState::Running => ScriptState::Running,
        ScriptHostState::LoadFailed => ScriptState::LoadFailed,
        ScriptHostState::Unavailable => ScriptState::Unavailable,
    }
}

fn read_mtime(path: &str) -> Option<SystemTime> {
    if is_builtin_script(path) {
        return None;
    }
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Manages all loaded automation script helpers, enforcing application-wide single-macro execution
/// and per-script crash isolation.
pub struct AutomationManager {
    helper_path: PathBuf,
    shared_include: String,
    compile_cache: String,
    includes_for: Option<IncludesFor>,
    permission_for: Option<PermissionFor>,
    order: Vec<String>,
    entries: BTreeMap<String, ScriptEntry>,
    registry: AutomationRegistry,
    observer: Option<ManagerObserver>,
    dialog_handler: Option<DialogHandler>,
    service_handler: Option<ServiceHandler>,
    grace_ms: u64,
    trace_level: i32,
    shutting_down: bool,
    events: Arc<Mutex<Vec<(String, ScriptHostEvent)>>>,
}

impl AutomationManager {
    pub fn new(helper_path: impl Into<PathBuf>, shared_include: impl Into<String>) -> Self {
        Self {
            helper_path: helper_path.into(),
            shared_include: shared_include.into(),
            compile_cache: String::new(),
            includes_for: None,
            permission_for: None,
            order: Vec::new(),
            entries: BTreeMap::new(),
            registry: AutomationRegistry::default(),
            observer: None,
            dialog_handler: None,
            service_handler: None,
            grace_ms: 3000,
            trace_level: 3,
            shutting_down: false,
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn set_includes_for(&mut self, f: IncludesFor) {
        self.includes_for = Some(f);
    }

    pub fn set_permission_for(&mut self, f: PermissionFor) {
        self.permission_for = Some(f);
    }

    pub fn set_observer(&mut self, observer: ManagerObserver) {
        self.observer = Some(observer);
    }

    pub fn set_dialog_handler(&mut self, handler: Option<DialogHandler>) {
        self.dialog_handler = handler.clone();
        for entry in self.entries.values() {
            entry.host.set_dialog_handler(handler.clone());
        }
    }

    pub fn set_service_handler(&mut self, handler: Option<ServiceHandler>) {
        self.service_handler = handler.clone();
        for entry in self.entries.values() {
            entry.host.set_service_handler(handler.clone());
        }
    }

    pub fn set_grace_period(&mut self, ms: u64) {
        self.grace_ms = ms;
        for entry in self.entries.values() {
            entry.host.set_grace_period(ms);
        }
    }

    pub fn set_compile_cache(&mut self, dir: impl Into<String>) {
        self.compile_cache = dir.into();
        for entry in self.entries.values() {
            entry.host.set_compile_cache(self.compile_cache.clone());
        }
    }

    pub fn trace_level(&self) -> i32 {
        self.trace_level
    }

    pub fn set_trace_level(&mut self, level: i32) {
        let clamped = level.clamp(MIN_TRACE_LEVEL, MAX_TRACE_LEVEL);
        if self.trace_level == clamped {
            return;
        }
        self.trace_level = clamped;
        let mut to_reload = Vec::new();
        for path in &self.order {
            let Some(entry) = self.entries.get(path) else {
                continue;
            };
            if entry.host.state() == ScriptHostState::Running {
                entry.host.set_trace_level(clamped);
            } else {
                to_reload.push(path.clone());
            }
        }
        for path in to_reload {
            self.reload(&path);
        }
    }

    pub fn drain_events(&self) -> Vec<(String, ScriptHostEvent)> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// `None` when `path` may not load.
    fn build_host(&self, path: &str) -> Option<Arc<LuaScriptHost>> {
        let guard = match self.permission_for.as_ref().map(|f| f(path)) {
            None | Some(LoadPermission::Free) => None,
            Some(LoadPermission::Guarded(guard)) => Some(guard),
            Some(LoadPermission::Refused) => return None,
        };
        let includes = self
            .includes_for
            .as_ref()
            .map(|f| f(path))
            .unwrap_or_else(|| self.shared_include.clone());
        let host = Arc::new(LuaScriptHost::new(
            &self.helper_path,
            path,
            includes,
            self.trace_level,
        ));
        host.set_guard(guard);
        host.set_grace_period(self.grace_ms);
        host.set_compile_cache(self.compile_cache.clone());
        host.set_dialog_handler(self.dialog_handler.clone());
        host.set_service_handler(self.service_handler.clone());

        let path_owned = path.to_owned();
        let events = Arc::clone(&self.events);
        let observer = self.observer.clone();
        host.set_listener(Arc::new(move |ev| {
            events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((path_owned.clone(), ev));
            if let Some(cb) = &observer {
                cb();
            }
        }));
        Some(host)
    }

    /// Loads `path` unless it is loaded already or may not load.
    pub fn load(&mut self, path: &str) {
        if self.entries.contains_key(path) {
            return;
        }
        let Some(host) = self.build_host(path) else {
            return;
        };
        let entry = ScriptEntry {
            host: Arc::clone(&host),
            generation: 1,
            sha256: read_sha256(path),
            modified: read_mtime(path),
            before: None,
        };
        self.order.push(path.to_owned());
        self.entries.insert(path.to_owned(), entry);
        host.load();
        self.rebuild_registry();
    }

    /// Loads `path` again; one that may not load now stays as it was loaded.
    /// [`Self::reload_ended`] has to follow the end of the load.
    pub fn reload(&mut self, path: &str) -> bool {
        let running = |entry: &ScriptEntry| entry.host.state() == ScriptHostState::Running;
        if self.entries.get(path).is_none_or(running) {
            return false;
        }
        let Some(host) = self.build_host(path) else {
            return false;
        };
        let Some(mut existing) = self.entries.remove(path) else {
            return false;
        };
        let generation = existing.generation + 1;
        let before = if existing.host.state() == ScriptHostState::Ready {
            Some(Box::new(existing))
        } else {
            existing.host.terminate();
            existing.before.take()
        };
        let entry = ScriptEntry {
            host: Arc::clone(&host),
            generation,
            sha256: read_sha256(path),
            modified: read_mtime(path),
            before,
        };
        self.entries.insert(path.to_owned(), entry);
        host.load();
        self.rebuild_registry();
        true
    }

    /// Ends the version from before a reload, or goes back to it when the new one was `refused` a file.
    pub fn reload_ended(&mut self, path: &str, refused: bool) {
        let Some(entry) = self.entries.get_mut(path) else {
            return;
        };
        let state = entry.host.state();
        if state == ScriptHostState::Loading {
            return;
        }
        let Some(before) = entry.before.take() else {
            return;
        };
        if refused && state == ScriptHostState::LoadFailed {
            let refused = std::mem::replace(entry, *before);
            entry.generation = refused.generation + 1;
            entry.modified = refused.modified;
            refused.terminate();
        } else {
            before.terminate();
        }
        self.rebuild_registry();
    }

    pub fn unload(&mut self, path: &str) {
        if let Some(entry) = self.entries.remove(path) {
            entry.terminate();
        }
        self.order.retain(|p| p != path);
        self.rebuild_registry();
    }

    pub fn modified_since_load(&self, path: &str) -> bool {
        let Some(entry) = self.entries.get(path) else {
            return false;
        };
        match (entry.modified, read_mtime(path)) {
            (Some(old), Some(now)) => old != now,
            _ => false,
        }
    }

    /// Whether `path` is loaded and its file still has the content that was loaded.
    pub fn unchanged_since_load(&self, path: &str) -> bool {
        self.entries.get(path).is_some_and(|entry| {
            is_builtin_script(path)
                || (!entry.sha256.is_empty() && entry.sha256 == read_sha256(path))
        })
    }

    pub fn busy(&self) -> bool {
        self.entries
            .values()
            .any(|e| e.host.state() == ScriptHostState::Running)
    }

    pub fn run(
        &self,
        path: &str,
        ordinal: i32,
        snapshot: &MacroSnapshot,
        validate_first: bool,
    ) -> bool {
        if self.shutting_down || self.busy() {
            return false;
        }
        let Some(entry) = self.entries.get(path) else {
            return false;
        };
        entry.host.run(ordinal, snapshot, validate_first)
    }

    pub fn validate(&self, path: &str, ordinal: i32, snapshot: &MacroSnapshot) -> bool {
        if self.shutting_down || self.busy() {
            return false;
        }
        let Some(entry) = self.entries.get(path) else {
            return false;
        };
        entry.host.validate(ordinal, snapshot)
    }

    pub fn check(&self, path: &str, snapshot: &MacroSnapshot, budget: Duration) -> bool {
        if self.shutting_down {
            return false;
        }
        let Some(entry) = self.entries.get(path) else {
            return false;
        };
        entry.host.check(snapshot, budget)
    }

    pub fn cancel(&self) {
        for entry in self.entries.values() {
            if entry.host.state() == ScriptHostState::Running {
                entry.host.cancel();
            }
        }
    }

    pub fn force_stop(&self, path: &str) -> bool {
        let Some(entry) = self.entries.get(path) else {
            return false;
        };
        entry.host.force_stop()
    }

    pub fn shutdown(&mut self, deadline_ms: u64) -> Vec<String> {
        self.shutting_down = true;
        self.cancel();
        let deadline = Instant::now() + Duration::from_millis(deadline_ms);
        let mut terminated = Vec::new();
        for path in &self.order {
            let Some(entry) = self.entries.get(path) else {
                continue;
            };
            if entry.host.state() == ScriptHostState::Running {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let _ = entry.host.wait_finished(remaining);
            }
            if entry.host.state() == ScriptHostState::Running {
                entry.host.terminate();
                terminated.push(path.clone());
            }
        }
        terminated
    }

    pub fn host(&self, path: &str) -> Option<&Arc<LuaScriptHost>> {
        self.entries.get(path).map(|e| &e.host)
    }

    pub fn scripts(&self) -> Vec<ScriptStatus> {
        self.order
            .iter()
            .filter_map(|path| {
                let entry = self.entries.get(path)?;
                Some(ScriptStatus {
                    path: path.clone(),
                    state: to_protocol_state(entry.host.state()),
                    info: entry.host.info(),
                    error: entry.host.last_error(),
                    generation: entry.generation,
                    force_stop_offered: entry.host.force_stop_available(),
                })
            })
            .collect()
    }

    pub fn rebuild_registry(&mut self) {
        let registered: Vec<RegisteredScript> = self
            .order
            .iter()
            .filter_map(|path| {
                let entry = self.entries.get(path)?;
                if !matches!(
                    entry.host.state(),
                    ScriptHostState::Ready | ScriptHostState::Running
                ) {
                    return None;
                }
                let info = entry.host.info();
                Some(RegisteredScript {
                    path: path.clone(),
                    sha256: entry.sha256.clone(),
                    macros: info.macros.into_iter().map(|m| m.name).collect(),
                })
            })
            .collect();
        self.registry.replace(registered);
    }

    pub fn registry(&mut self) -> &AutomationRegistry {
        self.rebuild_registry();
        &self.registry
    }
}

impl Drop for AutomationManager {
    fn drop(&mut self) {
        for entry in self.entries.values() {
            entry.host.terminate();
        }
    }
}
