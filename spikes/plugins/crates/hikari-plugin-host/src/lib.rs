pub mod i18n;
pub mod ipc;
pub mod widget;

pub mod wit {
    #![allow(clippy::all)]
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "../../wit/hikari-plugin.wit",
    });
}

use crate::i18n::Catalog;
use crate::widget::validate_widget_tree;
use crate::wit::hikari::plugin::types::{ApiError, InitContext, LogLevel, Tier};
use crate::wit::hikari::plugin::ui::{DialogSpec, WidgetTree};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, ResourceLimiter, Store, Trap};
use wasmtime_wasi::{ResourceTable, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

pub const DEFAULT_MEMORY_CAP_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_TABLE_ELEMENTS_CAP: usize = 10_000;

#[derive(Debug)]
pub enum HostError {
    Compile(String),
    Instantiate(String),
    Plugin(String),
    Stopped,
    MemoryLimitExceeded(String),
    Trapped(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Compile(e) => write!(f, "compile error: {e}"),
            Self::Instantiate(e) => write!(f, "instantiate error: {e}"),
            Self::Plugin(e) => write!(f, "plugin error: {e}"),
            Self::Stopped => write!(f, "plugin stopped by host"),
            Self::MemoryLimitExceeded(e) => write!(f, "memory limit exceeded: {e}"),
            Self::Trapped(e) => write!(f, "plugin trapped: {e}"),
        }
    }
}

impl std::error::Error for HostError {}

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
}

#[derive(Default)]
pub struct NoopCallbacks;

impl HostCallbacks for NoopCallbacks {}

struct PluginLimiter {
    max_memory_bytes: usize,
    max_table_elements: usize,
    memory_denied: bool,
    peak_memory_bytes: usize,
}

impl PluginLimiter {
    fn new(max_memory_bytes: usize) -> Self {
        Self {
            max_memory_bytes,
            max_table_elements: DEFAULT_TABLE_ELEMENTS_CAP,
            memory_denied: false,
            peak_memory_bytes: 0,
        }
    }
}

impl ResourceLimiter for PluginLimiter {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let cap = maximum.map_or(self.max_memory_bytes, |m| m.min(self.max_memory_bytes));
        if desired > cap {
            self.memory_denied = true;
            return Ok(false);
        }
        self.peak_memory_bytes = self.peak_memory_bytes.max(desired);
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

pub struct PluginState {
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: PluginLimiter,
    catalog: Catalog,
    callbacks: Box<dyn HostCallbacks>,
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
        self.edit_locked = true;
        Ok(())
    }

    fn unlock(&mut self) {
        self.edit_locked = false;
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
    fn begin(&mut self, _title: String, _cancellable: bool) -> Result<u64, String> {
        self.next_job_id += 1;
        Ok(self.next_job_id)
    }

    fn progress(&mut self, _id: u64, _fraction: f64, _text: String) -> Result<(), String> {
        Ok(())
    }

    fn cancelled(&mut self, _id: u64) -> bool {
        false
    }
}

impl wit::hikari::plugin::timers::Host for PluginState {
    fn after(&mut self, _ms: u32) -> Result<u64, String> {
        self.next_timer_id += 1;
        Ok(self.next_timer_id)
    }

    fn every(&mut self, _ms: u32) -> Result<u64, String> {
        self.next_timer_id += 1;
        Ok(self.next_timer_id)
    }

    fn cancel(&mut self, _id: u64) {}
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
        Component::from_file(&self.engine, wasm_path)
            .map_err(|e| HostError::Compile(e.to_string()))
    }

    pub fn save_cwasm(&self, component: &Component, cwasm_path: &Path) -> Result<(), HostError> {
        let bytes = component
            .serialize()
            .map_err(|e| HostError::Compile(e.to_string()))?;
        std::fs::write(cwasm_path, bytes).map_err(|e| HostError::Compile(e.to_string()))
    }

    /// Loads a precompiled `.cwasm` artifact previously produced by `save_cwasm` for this exact
    /// wasmtime version and CPU target.
    pub fn load_cwasm(&self, cwasm_path: &Path) -> Result<Component, HostError> {
        // SAFETY: The spike only deserializes `.cwasm` files written by this exact host binary
        // into its own private cache directory (`out/tmp` or per-user cache).
        unsafe { Component::deserialize_file(&self.engine, cwasm_path) }
            .map_err(|e| HostError::Compile(e.to_string()))
    }

    pub fn instantiate(
        &self,
        component: &Component,
        memory_cap_bytes: usize,
        catalog: Catalog,
        callbacks: Box<dyn HostCallbacks>,
    ) -> Result<PluginInstance, HostError> {
        let state = PluginState {
            // Empty WasiCtxBuilder grants zero ambient filesystem, environment, or network access.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limiter: PluginLimiter::new(memory_cap_bytes),
            catalog,
            callbacks,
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
    fn arm_epoch(&mut self) {
        self.store.data_mut().limiter.memory_denied = false;
        self.store.set_epoch_deadline(1);
    }

    pub fn callbacks_mut(&mut self) -> &mut dyn HostCallbacks {
        &mut *self.store.data_mut().callbacks
    }

    pub fn subscriptions(&self) -> &HashSet<String> {
        &self.store.data().subscriptions
    }

    pub fn peak_memory_bytes(&self) -> usize {
        self.store.data().limiter.peak_memory_bytes
    }

    pub fn rendered_panels(&self) -> usize {
        self.store.data().rendered_panels
    }

    pub fn init(
        &mut self,
        plugin_id: &str,
        version: &str,
        locale: &str,
        tier: Tier,
        settings_json: &str,
    ) -> Result<Vec<String>, HostError> {
        self.arm_epoch();
        let ctx = InitContext {
            plugin_id: plugin_id.to_owned(),
            version: version.to_owned(),
            locale: locale.to_owned(),
            tier,
            settings_json: settings_json.to_owned(),
        };
        self.bindings
            .call_init(&mut self.store, &ctx)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn run_command(
        &mut self,
        id: &str,
        args_json: &str,
        context_json: &str,
    ) -> Result<String, HostError> {
        self.arm_epoch();
        self.bindings
            .call_run_command(&mut self.store, id, args_json, context_json)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn on_event(&mut self, name: &str, data_json: &str) -> Result<(), HostError> {
        self.arm_epoch();
        self.bindings
            .call_on_event(&mut self.store, name, data_json)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn on_timer(&mut self, id: u64, last: bool) -> Result<(), HostError> {
        self.arm_epoch();
        self.bindings
            .call_on_timer(&mut self.store, id, last)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn provide_completion(&mut self, request_json: &str) -> Result<Option<String>, HostError> {
        self.arm_epoch();
        self.bindings
            .call_provide_completion(&mut self.store, request_json)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn provide_hover(&mut self, request_json: &str) -> Result<Option<String>, HostError> {
        self.arm_epoch();
        self.bindings
            .call_provide_hover(&mut self.store, request_json)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn export_format(
        &mut self,
        id: &str,
        snapshot_json: &str,
        options_json: &str,
    ) -> Result<Vec<u8>, HostError> {
        self.arm_epoch();
        self.bindings
            .call_export_format(&mut self.store, id, snapshot_json, options_json)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }

    pub fn import_format(
        &mut self,
        id: &str,
        bytes: &[u8],
        filename: &str,
    ) -> Result<String, HostError> {
        self.arm_epoch();
        self.bindings
            .call_import_format(&mut self.store, id, bytes, filename)
            .map_err(|e| classify_wasmtime_error(&self.store, e, false))?
            .map_err(HostError::Plugin)
    }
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
    if store.data().limiter.memory_denied {
        return HostError::MemoryLimitExceeded(err.to_string());
    }
    if instantiating {
        HostError::Instantiate(err.to_string())
    } else {
        HostError::Trapped(err.to_string())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcMemoryKb {
    pub pss_kb: u64,
    pub rss_kb: u64,
    pub private_dirty_kb: u64,
    pub vm_hwm_kb: u64,
}

#[cfg(not(windows))]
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

#[cfg(windows)]
pub fn read_proc_memory_kb() -> ProcMemoryKb {
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            ppsmem_counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }
    let mut pmc = ProcessMemoryCountersEx {
        cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
        ..Default::default()
    };
    // SAFETY: `GetCurrentProcess` returns a valid pseudo-handle and `pmc` matches
    // `PROCESS_MEMORY_COUNTERS_EX` with `cb` initialized to its exact byte size.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
    if ok == 0 {
        return ProcMemoryKb::default();
    }
    ProcMemoryKb {
        pss_kb: 0,
        rss_kb: (pmc.working_set_size / 1024) as u64,
        private_dirty_kb: (pmc.private_usage / 1024) as u64,
        vm_hwm_kb: (pmc.peak_working_set_size / 1024) as u64,
    }
}

#[cfg(not(windows))]
fn parse_kb_line(line: &str, prefix: &str) -> Option<u64> {
    let rest = line.strip_prefix(prefix)?;
    rest.split_whitespace().next()?.parse::<u64>().ok()
}
