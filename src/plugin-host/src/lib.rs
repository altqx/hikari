#![forbid(unsafe_code)]

//! Sandboxed WebAssembly plugin host (`hikari:plugin@1.0.0`, Wasmtime 48 LTS + WASI Preview 2).

pub mod callbacks;
pub mod harness;
pub mod i18n;
pub mod ipc;
pub mod session;
pub mod test_host;
pub mod widget;
pub mod widget_json;

pub use hikari_plugin_host_sys::{load_or_compile_at, load_or_compile_component, wit};

use crate::i18n::PluginCatalog;
use crate::widget::validate_widget_tree;
use crate::wit::hikari::plugin::types::{ApiError, InitContext, LogLevel, Tier};
use crate::wit::hikari::plugin::ui::{DialogSpec, WidgetTree};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, ResourceLimiter, Store, Trap, WasmBacktrace};
use wasmtime_wasi::{ResourceTable, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

pub const DEFAULT_TABLE_ELEMENTS_CAP: usize = 10_000;
pub const MIN_TIMER_INTERVAL_MS: u32 = 100;

#[derive(Debug)]
pub enum HostError {
    Compile(String),
    Instantiate(String),
    Plugin(String),
    Stopped,
    MemoryLimitExceeded(usize),
    Trapped(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Compile(e) => write!(f, "compile error: {e}"),
            Self::Instantiate(e) => write!(f, "instantiate error: {e}"),
            Self::Plugin(e) => write!(f, "plugin error: {e}"),
            Self::Stopped => write!(f, "plugin stopped by host"),
            Self::MemoryLimitExceeded(limit) => write!(
                f,
                "the plugin ran out of memory: it may hold {}",
                memory_size(*limit)
            ),
            Self::Trapped(e) => write!(f, "plugin trapped: {e}"),
        }
    }
}

impl std::error::Error for HostError {}

fn memory_size(bytes: usize) -> String {
    const MB: usize = 1024 * 1024;
    const GB: usize = 1024 * MB;
    if bytes >= GB && bytes.is_multiple_of(GB) {
        format!("{} GB", bytes / GB)
    } else {
        format!("{} MB", bytes / MB)
    }
}

pub trait HostCallbacks: Send {
    fn api_call(&mut self, _operation: &str, _params_json: &str) -> Result<String, ApiError> {
        Err(ApiError {
            code: "unsupported".into(),
            message: "api.call not wired".into(),
            data_json: None,
        })
    }

    fn notify(&mut self, _level: LogLevel, _toast: bool, _text: &str) {}

    fn setting_get(&mut self, _id: &str) -> Option<String> {
        None
    }

    fn setting_set(&mut self, _id: &str, _value_json: &str) -> Result<(), String> {
        Err("settings.set not wired".into())
    }

    fn subscribe(&mut self, _event: &str) -> Result<(), String> {
        Ok(())
    }

    fn panel_render(&mut self, _panel_id: &str, _tree: &WidgetTree) -> Result<(), String> {
        Ok(())
    }

    fn dialog_show(&mut self, _dialog_id: &str, _spec: &DialogSpec) -> Result<(), String> {
        Ok(())
    }

    fn dialog_ask(&mut self, _dialog_id: &str, _spec: &DialogSpec) -> Result<String, String> {
        Err("dialog.ask not answered".into())
    }

    fn quick_pick(&mut self, _spec_json: &str) -> Result<String, String> {
        Err("quick_pick not answered".into())
    }

    fn input_box(&mut self, _spec_json: &str) -> Result<String, String> {
        Err("input_box not answered".into())
    }

    fn files_call(&mut self, _operation: &str, _params_json: &str) -> Result<String, String> {
        Err("files capability denied".into())
    }

    fn net_call(&mut self, _operation: &str, _params_json: &str) -> Result<String, String> {
        Err("net capability denied".into())
    }

    fn job_begin(&mut self, _id: u64, _title: &str, _cancellable: bool) -> Result<(), String> {
        Ok(())
    }

    fn job_progress(&mut self, _id: u64, _fraction: f64, _text: &str) -> Result<(), String> {
        Ok(())
    }

    fn job_cancelled(&mut self, _id: u64) -> bool {
        false
    }

    fn edit_lock(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn edit_unlock(&mut self) {}

    fn timer_schedule(&mut self, _id: u64, _ms: u32, _repeating: bool) -> Result<(), String> {
        Ok(())
    }

    fn timer_cancel(&mut self, _id: u64) {}
}

#[derive(Default)]
pub struct NoopCallbacks;

impl HostCallbacks for NoopCallbacks {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvocationKind {
    Init,
    Command,
    PanelEvent,
    OtherEvent,
    Timer,
    Provider,
    Format,
}

impl InvocationKind {
    fn may_begin_job(self) -> bool {
        matches!(
            self,
            Self::Command | Self::PanelEvent | Self::Timer | Self::Format
        )
    }
}

struct PluginLimiter {
    max_memory_bytes: usize,
    max_table_elements: usize,
    memory_denied: bool,
    held_memory_bytes: usize,
}

impl PluginLimiter {
    fn new(max_memory_bytes: usize) -> Self {
        Self {
            max_memory_bytes,
            max_table_elements: DEFAULT_TABLE_ELEMENTS_CAP,
            memory_denied: false,
            held_memory_bytes: 0,
        }
    }
}

impl ResourceLimiter for PluginLimiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let held = self
            .held_memory_bytes
            .saturating_add(desired.saturating_sub(current));
        if held > self.max_memory_bytes || maximum.is_some_and(|maximum| desired > maximum) {
            self.memory_denied = true;
            return Ok(false);
        }
        self.held_memory_bytes = held;
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let cap = maximum.map_or(self.max_table_elements, |m| m.min(self.max_table_elements));
        Ok(desired <= cap)
    }

    fn instances(&self) -> usize {
        32
    }

    fn tables(&self) -> usize {
        16
    }

    fn memories(&self) -> usize {
        8
    }
}

#[derive(Clone, Debug, Default)]
pub struct PluginPermissions {
    pub background: bool,
    pub declared_commands: HashSet<String>,
    pub declared_formats: HashSet<String>,
}

pub struct PluginState {
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: PluginLimiter,
    catalog: PluginCatalog,
    callbacks: Box<dyn HostCallbacks>,
    permissions: PluginPermissions,
    invocation: InvocationKind,
    subscriptions: HashSet<String>,
    edit_locked: bool,
    next_job_id: u64,
    next_timer_id: u64,
    rendered_panels: usize,
}

impl WasiView for PluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl wit::hikari::plugin::types::Host for PluginState {}

impl wit::hikari::plugin::api::Host for PluginState {
    fn call(&mut self, operation: String, params_json: String) -> Result<String, ApiError> {
        self.callbacks.api_call(&operation, &params_json)
    }
}

impl wit::hikari::plugin::notify::Host for PluginState {
    fn notify(&mut self, level: LogLevel, toast: bool, text: String) {
        self.callbacks.notify(level, toast, &text);
    }
}

impl wit::hikari::plugin::settings::Host for PluginState {
    fn get(&mut self, id: String) -> Option<String> {
        self.callbacks.setting_get(&id)
    }

    fn set(&mut self, id: String, value_json: String) -> Result<(), String> {
        self.callbacks.setting_set(&id, &value_json)
    }
}

impl wit::hikari::plugin::events::Host for PluginState {
    fn subscribe(&mut self, name: String) -> Result<(), String> {
        self.callbacks.subscribe(&name)?;
        self.subscriptions.insert(name);
        Ok(())
    }
}

impl wit::hikari::plugin::edit_lock::Host for PluginState {
    fn lock(&mut self) -> Result<(), String> {
        if self.edit_locked {
            return Err("edit lock already held".into());
        }
        self.callbacks.edit_lock()?;
        self.edit_locked = true;
        Ok(())
    }

    fn unlock(&mut self) {
        if std::mem::take(&mut self.edit_locked) {
            self.callbacks.edit_unlock();
        }
    }
}

impl wit::hikari::plugin::i18n::Host for PluginState {
    fn t(&mut self, key: String, args: Vec<String>) -> String {
        self.catalog.format(&key, &args)
    }
}

impl wit::hikari::plugin::files::Host for PluginState {
    fn call(&mut self, operation: String, params_json: String) -> Result<String, String> {
        self.callbacks.files_call(&operation, &params_json)
    }
}

impl wit::hikari::plugin::net::Host for PluginState {
    fn call(&mut self, operation: String, params_json: String) -> Result<String, String> {
        self.callbacks.net_call(&operation, &params_json)
    }
}

impl wit::hikari::plugin::jobs::Host for PluginState {
    fn begin(&mut self, title: String, cancellable: bool) -> Result<u64, String> {
        if !self.invocation.may_begin_job() {
            return Err("jobs may only start from a command, a click in a panel or dialog, a format or a timer".into());
        }
        self.next_job_id += 1;
        let id = self.next_job_id;
        self.callbacks.job_begin(id, &title, cancellable)?;
        Ok(id)
    }

    fn progress(&mut self, id: u64, fraction: f64, text: String) -> Result<(), String> {
        self.callbacks.job_progress(id, fraction, &text)
    }

    fn cancelled(&mut self, id: u64) -> bool {
        self.callbacks.job_cancelled(id)
    }
}

impl wit::hikari::plugin::timers::Host for PluginState {
    fn after(&mut self, ms: u32) -> Result<u64, String> {
        if !self.permissions.background {
            return Err("timers require the background permission".into());
        }
        self.next_timer_id += 1;
        let id = self.next_timer_id;
        self.callbacks
            .timer_schedule(id, ms.max(MIN_TIMER_INTERVAL_MS), false)?;
        Ok(id)
    }

    fn every(&mut self, ms: u32) -> Result<u64, String> {
        if !self.permissions.background {
            return Err("timers require the background permission".into());
        }
        self.next_timer_id += 1;
        let id = self.next_timer_id;
        self.callbacks
            .timer_schedule(id, ms.max(MIN_TIMER_INTERVAL_MS), true)?;
        Ok(id)
    }

    fn cancel(&mut self, id: u64) {
        self.callbacks.timer_cancel(id);
    }
}

impl wit::hikari::plugin::ui::Host for PluginState {
    fn panel_render(&mut self, panel_id: String, tree: WidgetTree) -> Result<(), String> {
        validate_widget_tree(&tree).map_err(|e| e.to_string())?;
        self.rendered_panels += 1;
        self.callbacks.panel_render(&panel_id, &tree)
    }

    fn dialog_show(&mut self, dialog_id: String, spec: DialogSpec) -> Result<(), String> {
        validate_widget_tree(&spec.body).map_err(|e| e.to_string())?;
        self.callbacks.dialog_show(&dialog_id, &spec)
    }

    fn dialog_ask(&mut self, dialog_id: String, spec: DialogSpec) -> Result<String, String> {
        validate_widget_tree(&spec.body).map_err(|e| e.to_string())?;
        self.callbacks.dialog_ask(&dialog_id, &spec)
    }

    fn quick_pick(&mut self, spec_json: String) -> Result<String, String> {
        self.callbacks.quick_pick(&spec_json)
    }

    fn input_box(&mut self, spec_json: String) -> Result<String, String> {
        self.callbacks.input_box(&spec_json)
    }
}

#[derive(Clone)]
pub struct SharedEngine {
    engine: Engine,
    linker: Arc<Linker<PluginState>>,
}

impl SharedEngine {
    pub fn new() -> Result<Self, HostError> {
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.epoch_interruption(true);
        let engine = Engine::new(&config).map_err(|e| HostError::Compile(e.to_string()))?;
        let mut linker: Linker<PluginState> = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)
            .map_err(|e| HostError::Compile(e.to_string()))?;
        wit::Plugin::add_to_linker::<PluginState, HasSelf<PluginState>>(&mut linker, |s| s)
            .map_err(|e| HostError::Compile(e.to_string()))?;
        Ok(Self {
            engine,
            linker: Arc::new(linker),
        })
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn increment_epoch(&self) {
        self.engine.increment_epoch();
    }

    pub fn compile_file(&self, wasm_path: &Path) -> Result<Component, HostError> {
        Component::from_file(&self.engine, wasm_path).map_err(|e| HostError::Compile(e.to_string()))
    }

    pub fn load_or_compile(
        &self,
        wasm_path: &Path,
        cache_dir: Option<&Path>,
    ) -> Result<Component, HostError> {
        load_or_compile_component(&self.engine, wasm_path, cache_dir).map_err(HostError::Compile)
    }

    pub fn load_or_compile_at(
        &self,
        wasm_path: &Path,
        cwasm_path: &Path,
    ) -> Result<Component, HostError> {
        load_or_compile_at(&self.engine, wasm_path, cwasm_path).map_err(HostError::Compile)
    }

    pub fn instantiate(
        &self,
        component: &Component,
        memory_cap_bytes: usize,
        catalog: PluginCatalog,
        permissions: PluginPermissions,
        callbacks: Box<dyn HostCallbacks>,
    ) -> Result<PluginInstance, HostError> {
        let state = PluginState {
            // Empty WasiCtxBuilder grants zero ambient filesystem, environment, or network access.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limiter: PluginLimiter::new(memory_cap_bytes),
            catalog,
            callbacks,
            permissions,
            invocation: InvocationKind::Init,
            subscriptions: HashSet::new(),
            edit_locked: false,
            next_job_id: 0,
            next_timer_id: 0,
            rendered_panels: 0,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limiter);
        store.set_epoch_deadline(1);
        let bindings = wit::Plugin::instantiate(&mut store, component, &self.linker)
            .map_err(|e| classify_wasmtime_error(&store, e, true))?;
        Ok(PluginInstance { store, bindings })
    }
}

pub struct PluginInstance {
    store: Store<PluginState>,
    bindings: wit::Plugin,
}

impl PluginInstance {
    fn prepare(&mut self, kind: InvocationKind) {
        let data = self.store.data_mut();
        data.limiter.memory_denied = false;
        data.invocation = kind;
        self.store.set_epoch_deadline(1);
    }

    pub fn callbacks_mut(&mut self) -> &mut dyn HostCallbacks {
        &mut *self.store.data_mut().callbacks
    }

    pub fn subscriptions(&self) -> &HashSet<String> {
        &self.store.data().subscriptions
    }

    pub fn peak_memory_bytes(&self) -> usize {
        self.store.data().limiter.held_memory_bytes
    }

    pub fn rendered_panels(&self) -> usize {
        self.store.data().rendered_panels
    }

    fn finish_call<T>(
        &mut self,
        call: wasmtime::Result<Result<T, String>>,
    ) -> Result<T, HostError> {
        finish_store_call(&mut self.store, call)
    }

    pub fn init(
        &mut self,
        plugin_id: &str,
        version: &str,
        locale: &str,
        tier: Tier,
        settings_json: &str,
    ) -> Result<Vec<String>, HostError> {
        self.prepare(InvocationKind::Init);
        let ctx = InitContext {
            plugin_id: plugin_id.to_owned(),
            version: version.to_owned(),
            locale: locale.to_owned(),
            tier,
            settings_json: settings_json.to_owned(),
        };
        let call = self.bindings.call_init(&mut self.store, &ctx);
        self.finish_call(call)
    }

    pub fn run_command(
        &mut self,
        id: &str,
        args_json: &str,
        context_json: &str,
    ) -> Result<String, HostError> {
        self.prepare(InvocationKind::Command);
        let call = self
            .bindings
            .call_run_command(&mut self.store, id, args_json, context_json);
        self.finish_call(call)
    }

    pub fn on_event(&mut self, name: &str, payload_json: &str) -> Result<(), HostError> {
        let kind = if matches!(name, "panel.event" | "panel.click" | "dialog.event") {
            InvocationKind::PanelEvent
        } else {
            InvocationKind::OtherEvent
        };
        self.prepare(kind);
        let call = self
            .bindings
            .call_on_event(&mut self.store, name, payload_json);
        self.finish_call(call)
    }

    pub fn on_timer(&mut self, timer_id: u64, last: bool) -> Result<(), HostError> {
        self.prepare(InvocationKind::Timer);
        let call = self.bindings.call_on_timer(&mut self.store, timer_id, last);
        self.finish_call(call)
    }

    pub fn provide_completion(&mut self, request_json: &str) -> Result<Option<String>, HostError> {
        self.prepare(InvocationKind::Provider);
        let call = self
            .bindings
            .call_provide_completion(&mut self.store, request_json);
        self.finish_call(call)
    }

    pub fn provide_hover(&mut self, request_json: &str) -> Result<Option<String>, HostError> {
        self.prepare(InvocationKind::Provider);
        let call = self
            .bindings
            .call_provide_hover(&mut self.store, request_json);
        self.finish_call(call)
    }

    pub fn export_format(
        &mut self,
        id: &str,
        snapshot_json: &str,
        options_json: &str,
    ) -> Result<Vec<u8>, HostError> {
        self.prepare(InvocationKind::Format);
        let call =
            self.bindings
                .call_export_format(&mut self.store, id, snapshot_json, options_json);
        self.finish_call(call)
    }

    pub fn import_format(
        &mut self,
        id: &str,
        bytes: &[u8],
        filename: &str,
    ) -> Result<String, HostError> {
        self.prepare(InvocationKind::Format);
        let call = self
            .bindings
            .call_import_format(&mut self.store, id, bytes, filename);
        self.finish_call(call)
    }
}

fn finish_store_call<T>(
    store: &mut Store<PluginState>,
    call: wasmtime::Result<Result<T, String>>,
) -> Result<T, HostError> {
    let res = match call {
        Ok(Ok(val)) => Ok(val),
        Ok(Err(err)) => Err(HostError::Plugin(err)),
        Err(err) => Err(classify_wasmtime_error(store, err, false)),
    };
    wit::hikari::plugin::edit_lock::Host::unlock(store.data_mut());
    res
}

fn classify_wasmtime_error(
    store: &Store<PluginState>,
    err: wasmtime::Error,
    instantiating: bool,
) -> HostError {
    if let Some(trap) = err.downcast_ref::<Trap>()
        && *trap == Trap::Interrupt
    {
        return HostError::Stopped;
    }
    let limiter = &store.data().limiter;
    if limiter.memory_denied {
        return HostError::MemoryLimitExceeded(limiter.max_memory_bytes);
    }
    let reason = if err.downcast_ref::<WasmBacktrace>().is_some() {
        eprintln!("{err:?}");
        err.root_cause().to_string()
    } else {
        err.to_string()
    };
    if instantiating {
        HostError::Instantiate(reason)
    } else {
        HostError::Trapped(reason)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcMemoryKb {
    pub pss_kb: u64,
    pub rss_kb: u64,
    pub private_dirty_kb: u64,
    pub vm_hwm_kb: u64,
}

#[cfg(target_os = "linux")]
pub fn read_proc_memory_kb() -> ProcMemoryKb {
    let mut mem = ProcMemoryKb::default();
    if let Ok(rollup) = std::fs::read_to_string("/proc/self/smaps_rollup") {
        for line in rollup.lines() {
            if let Some(v) = parse_kb_line(line, "Pss:") {
                mem.pss_kb = v;
            } else if let Some(v) = parse_kb_line(line, "Rss:") {
                mem.rss_kb = v;
            } else if let Some(v) = parse_kb_line(line, "Private_Dirty:") {
                mem.private_dirty_kb = v;
            }
        }
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(v) = parse_kb_line(line, "VmHWM:") {
                mem.vm_hwm_kb = v;
            }
        }
    }
    mem
}

#[cfg(not(target_os = "linux"))]
pub fn read_proc_memory_kb() -> ProcMemoryKb {
    ProcMemoryKb::default()
}

#[cfg(target_os = "linux")]
fn parse_kb_line(line: &str, prefix: &str) -> Option<u64> {
    let rest = line.strip_prefix(prefix)?;
    rest.split_whitespace().next()?.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wit::hikari::plugin::{edit_lock, jobs, timers};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct RecordingCallbacks {
        scheduled: Arc<Mutex<Vec<(u64, u32, bool)>>>,
        jobs_begun: Arc<Mutex<Vec<(u64, String, bool)>>>,
    }

    impl HostCallbacks for RecordingCallbacks {
        fn job_begin(&mut self, id: u64, title: &str, cancellable: bool) -> Result<(), String> {
            self.jobs_begun
                .lock()
                .unwrap()
                .push((id, title.to_owned(), cancellable));
            Ok(())
        }

        fn timer_schedule(&mut self, id: u64, ms: u32, repeating: bool) -> Result<(), String> {
            self.scheduled.lock().unwrap().push((id, ms, repeating));
            Ok(())
        }
    }

    fn make_state(permissions: PluginPermissions, invocation: InvocationKind) -> PluginState {
        PluginState {
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limiter: PluginLimiter::new(8 * 1024 * 1024),
            catalog: PluginCatalog::default(),
            callbacks: Box::new(RecordingCallbacks::default()),
            permissions,
            invocation,
            subscriptions: HashSet::new(),
            edit_locked: false,
            next_job_id: 0,
            next_timer_id: 0,
            rendered_panels: 0,
        }
    }

    #[test]
    fn memory_limiter_caps_all_memories_together() {
        const MB: usize = 1024 * 1024;
        let mut limiter = PluginLimiter::new(16 * MB);
        assert!(limiter.memory_growing(0, 8 * MB, None).unwrap());
        assert!(!limiter.memory_denied);
        assert!(!limiter.memory_growing(8 * MB, 20 * MB, None).unwrap());
        assert!(limiter.memory_denied);

        assert!(!limiter.memory_growing(0, 9 * MB, None).unwrap());
        assert!(limiter.memory_growing(0, 6 * MB, None).unwrap());
        assert!(limiter.memory_growing(6 * MB, 8 * MB, None).unwrap());
        assert!(!limiter.memory_growing(8 * MB, 9 * MB, None).unwrap());
        assert_eq!(limiter.held_memory_bytes, 16 * MB);
    }

    #[test]
    fn jobs_only_start_from_work_the_user_can_see() {
        let mut cmd = make_state(PluginPermissions::default(), InvocationKind::Command);
        assert!(jobs::Host::begin(&mut cmd, "Work".into(), true).is_ok());

        let mut panel = make_state(PluginPermissions::default(), InvocationKind::PanelEvent);
        assert!(jobs::Host::begin(&mut panel, "Click".into(), true).is_ok());

        for kind in [
            InvocationKind::Init,
            InvocationKind::OtherEvent,
            InvocationKind::Provider,
        ] {
            let mut st = make_state(PluginPermissions::default(), kind);
            assert!(jobs::Host::begin(&mut st, "Nope".into(), false).is_err());
        }
    }

    #[test]
    fn timers_require_background_permission_and_clamp_to_100ms() {
        let mut denied = make_state(PluginPermissions::default(), InvocationKind::Command);
        assert!(timers::Host::after(&mut denied, 100).is_err());
        assert!(timers::Host::every(&mut denied, 100).is_err());

        let scheduled = Arc::new(Mutex::new(Vec::new()));
        let mut allowed = make_state(
            PluginPermissions {
                background: true,
                ..Default::default()
            },
            InvocationKind::Command,
        );
        allowed.callbacks = Box::new(RecordingCallbacks {
            scheduled: Arc::clone(&scheduled),
            ..Default::default()
        });
        let t1 = timers::Host::after(&mut allowed, 10).unwrap();
        let t2 = timers::Host::every(&mut allowed, 25).unwrap();
        assert_eq!(t1, 1);
        assert_eq!(t2, 2);
        assert_eq!(
            *scheduled.lock().unwrap(),
            vec![(1, 100, false), (2, 100, true)]
        );
    }

    #[test]
    fn edit_lock_refuses_nesting_and_unlocks() {
        let mut st = make_state(PluginPermissions::default(), InvocationKind::Command);
        assert!(edit_lock::Host::lock(&mut st).is_ok());
        assert!(edit_lock::Host::lock(&mut st).is_err());
        edit_lock::Host::unlock(&mut st);
        assert!(edit_lock::Host::lock(&mut st).is_ok());
    }

    #[test]
    fn edit_lock_releases_after_wasm_trap() {
        let engine = SharedEngine::new().unwrap();
        let st = make_state(PluginPermissions::default(), InvocationKind::Command);
        let mut store = Store::new(engine.engine(), st);

        assert!(edit_lock::Host::lock(store.data_mut()).is_ok());
        assert!(store.data().edit_locked);

        let trapped: wasmtime::Result<Result<(), String>> =
            Err(wasmtime::Error::from(Trap::UnreachableCodeReached));
        let err = finish_store_call(&mut store, trapped).unwrap_err();
        assert!(matches!(err, HostError::Trapped(_)));
        assert!(!store.data().edit_locked);
        assert!(edit_lock::Host::lock(store.data_mut()).is_ok());
    }
}
