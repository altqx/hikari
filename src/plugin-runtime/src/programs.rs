use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_plugin_protocol::manifest::{Confinement, Manifest, ProgramRun};
use hikari_seams::{ProcessHandle, ProcessStart, SandboxProfile, StartedProcess};
use serde_json::{Map, Value};

use crate::confinement::{
    ProgramConfinement, StartRefusal, base_environment, program_profile_name, start_confined,
};
use crate::package::this_platform;
use crate::secrets::SecretMask;

pub const MAX_STARTED_PER_PLUGIN: usize = 8;
pub const MAX_RUN_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_EVENT_CHUNK_BYTES: usize = 64 * 1024;
pub const MAX_STDERR_LINES_PER_MINUTE: usize = 20;
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
pub const MAX_TIMEOUT_MS: u64 = 120_000;
const EXIT_POLL: Duration = Duration::from_millis(10);

static PROCESS_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramCaller {
    pub id: String,
    pub programs: bool,
}

impl ProgramCaller {
    pub fn plugin_id(&self) -> Option<&str> {
        self.id.strip_prefix("plugin:")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgramEncoding {
    #[default]
    Utf8,
    Base64,
}

impl ProgramEncoding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Utf8 => "utf8",
            Self::Base64 => "base64",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandedFile {
    pub path: PathBuf,
    pub writable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramRunRequest {
    pub program: String,
    pub args: Vec<String>,
    pub files: Vec<HandedFile>,
    pub stdin: String,
    pub encoding: ProgramEncoding,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramRunOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub encoding: ProgramEncoding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramError {
    NotGranted(String),
    NotFound(String),
    InvalidParams(String),
    Unavailable { reason: String, message: String },
    Refused { reason: String, message: String },
}

impl ProgramError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotGranted(_) => "not_granted",
            Self::NotFound(_) => "not_found",
            Self::InvalidParams(_) => "invalid_params",
            Self::Unavailable { .. } => "unavailable",
            Self::Refused { .. } => "refused",
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unavailable { reason, .. } | Self::Refused { reason, .. } => {
                Some(reason.as_str())
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramEvent {
    Output {
        plugin_id: String,
        process: String,
        stream: &'static str,
        data: String,
        encoding: ProgramEncoding,
    },
    Exited {
        plugin_id: String,
        process: String,
        exit_code: i32,
        stopped: bool,
    },
}

/// Plugin context supplied by the host for resolving bundled/downloaded programs and settings.
#[derive(Clone, Debug)]
pub struct PluginProgramContext {
    pub manifest: Manifest,
    pub package_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub settings: Map<String, Value>,
}

type PluginLookupFn = Arc<dyn Fn(&str) -> Option<PluginProgramContext> + Send + Sync>;
type DownloadResolveFn = Arc<dyn Fn(&str, &ProgramRun) -> Option<PathBuf> + Send + Sync>;
type StderrLogFn = Arc<dyn Fn(&str, &str) + Send + Sync>;
type EventSinkFn = Arc<dyn Fn(ProgramEvent) + Send + Sync>;

struct StderrLimiter {
    per_plugin: BTreeMap<String, VecDeque<Instant>>,
}

impl StderrLimiter {
    fn new() -> Self {
        Self {
            per_plugin: BTreeMap::new(),
        }
    }

    fn allow(&mut self, plugin_id: &str, now: Instant) -> bool {
        let q = self.per_plugin.entry(plugin_id.to_owned()).or_default();
        let cutoff = now.checked_sub(Duration::from_secs(60));
        if let Some(cutoff) = cutoff {
            while q.front().is_some_and(|&t| t < cutoff) {
                q.pop_front();
            }
        }
        if q.len() >= MAX_STDERR_LINES_PER_MINUTE {
            return false;
        }
        q.push_back(now);
        true
    }
}

#[derive(Clone)]
struct PluginLog {
    limiter: Arc<Mutex<StderrLimiter>>,
    sink: StderrLogFn,
    mask: SecretMask,
}

impl PluginLog {
    fn line(&self, plugin_id: &str, line: &str) {
        let line = line.trim();
        let allowed = !line.is_empty()
            && self
                .limiter
                .lock()
                .is_ok_and(|mut limiter| limiter.allow(plugin_id, Instant::now()));
        if allowed {
            (self.sink)(plugin_id, line);
        }
    }
}

type SharedChild = Arc<Mutex<Box<dyn ProcessHandle>>>;

struct RunningProcess {
    plugin_id: String,
    child: SharedChild,
    stdin: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    encoding: ProgramEncoding,
    stopped: Arc<AtomicBool>,
}

#[derive(Default)]
struct StartedTable {
    processes: BTreeMap<String, RunningProcess>,
    reserved: BTreeMap<String, usize>,
}

struct SlotReservation<'a> {
    table: &'a Mutex<StartedTable>,
    plugin_id: String,
    committed: bool,
}

impl Drop for SlotReservation<'_> {
    fn drop(&mut self) {
        if !self.committed
            && let Ok(mut table) = self.table.lock()
        {
            release_reserved(&mut table.reserved, &self.plugin_id);
        }
    }
}

fn release_reserved(reserved: &mut BTreeMap<String, usize>, plugin_id: &str) {
    if let Some(count) = reserved.get_mut(plugin_id) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            reserved.remove(plugin_id);
        }
    }
}

/// Runs and supervises manifest-declared helper programs for plugins with bare env, bounds, and rate limits.
pub struct PluginPrograms {
    lookup: PluginLookupFn,
    download_resolver: DownloadResolveFn,
    confinement: ProgramConfinement,
    log: PluginLog,
    event_sink: EventSinkFn,
    started: Arc<Mutex<StartedTable>>,
}

impl PluginPrograms {
    pub fn new(
        lookup: impl Fn(&str) -> Option<PluginProgramContext> + Send + Sync + 'static,
        download_resolver: impl Fn(&str, &ProgramRun) -> Option<PathBuf> + Send + Sync + 'static,
        confinement: ProgramConfinement,
        stderr_log: impl Fn(&str, &str) + Send + Sync + 'static,
        event_sink: impl Fn(ProgramEvent) + Send + Sync + 'static,
    ) -> Self {
        Self {
            lookup: Arc::new(lookup),
            download_resolver: Arc::new(download_resolver),
            confinement,
            log: PluginLog {
                limiter: Arc::new(Mutex::new(StderrLimiter::new())),
                sink: Arc::new(stderr_log),
                mask: SecretMask::default(),
            },
            event_sink: Arc::new(event_sink),
            started: Arc::new(Mutex::new(StartedTable::default())),
        }
    }

    /// Never cuts a long output line inside a secret `mask` hides.
    pub fn with_secret_mask(mut self, mask: SecretMask) -> Self {
        self.log.mask = mask;
        self
    }

    fn authorize<'a>(&self, caller: &'a ProgramCaller) -> Result<&'a str, ProgramError> {
        let Some(plugin_id) = caller.plugin_id() else {
            return Err(ProgramError::NotGranted(
                "only plugins can run programs".to_owned(),
            ));
        };
        if !caller.programs {
            return Err(ProgramError::NotGranted(
                "plugin lacks the programs permission".to_owned(),
            ));
        }
        Ok(plugin_id)
    }

    fn prepare(
        &self,
        plugin_id: &str,
        req: &ProgramRunRequest,
    ) -> Result<(SandboxProfile, ProcessStart), ProgramError> {
        let ctx = (self.lookup)(plugin_id)
            .ok_or_else(|| ProgramError::NotFound(format!("unknown plugin {plugin_id}")))?;
        let prog = ctx
            .manifest
            .programs
            .iter()
            .find(|p| p.id == req.program)
            .ok_or_else(|| ProgramError::NotFound(format!("unknown program {}", req.program)))?;
        let plat = this_platform();
        let run = prog
            .platforms
            .get(plat)
            .ok_or_else(|| ProgramError::Unavailable {
                reason: "platform".to_owned(),
                message: format!("{} is not available on {plat}", req.program),
            })?;

        let (exe, folders_above) = if let Some(download) = &run.download {
            let exe = (self.download_resolver)(plugin_id, run).ok_or_else(|| {
                ProgramError::Unavailable {
                    reason: "not_downloaded".to_owned(),
                    message: format!("{} is not downloaded", req.program),
                }
            })?;
            (exe, download.entry.matches('/').count())
        } else {
            let exe = resolve_bundled_exe(&ctx.package_dir, &run.path).ok_or_else(|| {
                ProgramError::Unavailable {
                    reason: "missing".to_owned(),
                    message: format!("bundled program {} is missing", req.program),
                }
            })?;
            (exe, 0)
        };
        let own_folder = exe
            .ancestors()
            .nth(folders_above + 1)
            .map(Path::to_path_buf);

        let network_allowed = (self.confinement.network_allowed)();
        let mut low_rights_helper = None;
        if cfg!(windows) && prog.confinement == Confinement::LowIntegrity {
            if !network_allowed {
                return Err(ProgramError::Unavailable {
                    reason: "network_off".to_owned(),
                    message: format!(
                        "{} needs “Let plugins connect to the internet” on.",
                        prog.title
                    ),
                });
            }
            low_rights_helper = Some(
                self.confinement
                    .low_rights_helper
                    .clone()
                    .unwrap_or_default(),
            );
        }

        let mut expanded_args = Vec::with_capacity(run.args.len() + req.args.len());
        for raw in run.args.iter().chain(req.args.iter()) {
            expanded_args.push(expand_tokens(raw, &ctx, &req.files)?);
        }

        let tmp_dir = ctx.cache_dir.join("tmp");
        let _ = fs::create_dir_all(&tmp_dir);
        let _ = fs::create_dir_all(&ctx.data_dir);

        let mut environment = base_environment(&tmp_dir);
        for (k, v) in &run.env {
            environment.insert(k.clone(), expand_tokens(v, &ctx, &req.files)?);
        }

        let mut profile = SandboxProfile {
            name: program_profile_name(plugin_id, &prog.id),
            read_execute: own_folder.into_iter().collect(),
            read_write: vec![ctx.data_dir.clone(), ctx.cache_dir.clone()],
            network: prog.network && network_allowed,
            low_rights_helper,
            ..SandboxProfile::default()
        };
        for file in &req.files {
            if file.writable {
                profile.read_write.push(file.path.clone());
            } else {
                profile.read.push(file.path.clone());
            }
        }
        let start = ProcessStart {
            program: exe,
            arguments: expanded_args,
            environment,
            working_directory: Some(ctx.data_dir),
        };
        Ok((profile, start))
    }

    fn start_process(
        &self,
        plugin_id: &str,
        req: &ProgramRunRequest,
    ) -> Result<StartedProcess, ProgramError> {
        let (profile, start) = self.prepare(plugin_id, req)?;
        start_confined(self.confinement.launcher.as_ref(), &profile, &start).map_err(|refusal| {
            match refusal {
                StartRefusal::Sandbox(why) => {
                    (self.confinement.refused)(plugin_id, &why);
                    ProgramError::Unavailable {
                        reason: "sandbox".to_owned(),
                        message: format!("The sandbox can’t apply here: {why}"),
                    }
                }
                StartRefusal::Spawn(e) => ProgramError::Unavailable {
                    reason: "spawn_failed".to_owned(),
                    message: format!("failed to spawn {}: {e}", req.program),
                },
            }
        })
    }

    /// Logs one line of a program or language server, at most `MAX_STDERR_LINES_PER_MINUTE` per plugin.
    pub fn log_line(&self, plugin_id: &str, line: &str) {
        self.log.line(plugin_id, line);
    }

    /// Starts a declared program as a long-lived server. Its error output goes to the Log, not to the caller.
    pub fn launch(&self, plugin_id: &str, program: &str) -> Result<StartedProcess, ProgramError> {
        let request = ProgramRunRequest {
            program: program.to_owned(),
            ..ProgramRunRequest::default()
        };
        let mut started = self.start_process(plugin_id, &request)?;
        let errors = std::mem::replace(&mut started.stderr, Box::new(io::empty()));
        let (plugin_id, log) = (plugin_id.to_owned(), self.log.clone());
        thread::spawn(move || {
            let mut reader = BufReader::new(errors);
            let mut buf = Vec::new();
            let mut lines = LogLines::new(log.mask.clone());
            while read_bounded_line(&mut reader, &mut buf, MAX_EVENT_CHUNK_BYTES) > 0 {
                lines.push(&buf, |line| log.line(&plugin_id, line));
            }
            lines.finish(|line| log.line(&plugin_id, line));
        });
        Ok(started)
    }

    /// Runs a manifest-declared program to completion with bounded output and timeout.
    pub fn run(
        &self,
        caller: &ProgramCaller,
        req: &ProgramRunRequest,
    ) -> Result<ProgramRunOutput, ProgramError> {
        let plugin_id = self.authorize(caller)?;
        let stdin_bytes = match req.encoding {
            ProgramEncoding::Utf8 => req.stdin.as_bytes().to_vec(),
            ProgramEncoding::Base64 => b64_decode(req.stdin.as_bytes())
                .ok_or_else(|| ProgramError::InvalidParams("invalid base64 stdin".to_owned()))?,
        };
        let timeout_ms = req
            .timeout_ms
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(1, MAX_TIMEOUT_MS);

        let StartedProcess {
            handle: mut child,
            stdin: mut stdin_pipe,
            stdout: stdout_pipe,
            stderr: stderr_pipe,
        } = self.start_process(plugin_id, req)?;
        let too_large = Arc::new(AtomicBool::new(false));

        let out_flag = Arc::clone(&too_large);
        let out_handle = thread::spawn(move || read_bounded_stream(stdout_pipe, &out_flag));
        let err_flag = Arc::clone(&too_large);
        let err_handle = thread::spawn(move || read_bounded_stream(stderr_pipe, &err_flag));
        let in_handle = thread::spawn(move || {
            if !stdin_bytes.is_empty() {
                let _ = stdin_pipe.write_all(&stdin_bytes);
            }
        });

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut timed_out = false;
        let status = loop {
            if too_large.load(Ordering::SeqCst) {
                child.kill_tree();
                break child.wait();
            }
            match child.wait_timeout(EXIT_POLL) {
                Ok(Some(code)) => {
                    child.kill_tree();
                    break Ok(code);
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        timed_out = true;
                        child.kill_tree();
                        break child.wait();
                    }
                }
                Err(e) => break Err(e),
            }
        };

        let _ = in_handle.join();
        let (stdout_bytes, out_overflow) = out_handle.join().unwrap_or((Vec::new(), false));
        let (stderr_bytes, err_overflow) = err_handle.join().unwrap_or((Vec::new(), false));

        if timed_out {
            return Err(ProgramError::Refused {
                reason: "timed_out".to_owned(),
                message: format!("{} timed out after {timeout_ms} ms", req.program),
            });
        }
        if out_overflow || err_overflow || too_large.load(Ordering::SeqCst) {
            return Err(ProgramError::Refused {
                reason: "too_large".to_owned(),
                message: format!(
                    "{} exceeded {MAX_RUN_OUTPUT_BYTES}-byte output cap",
                    req.program
                ),
            });
        }

        let stderr_lossy = String::from_utf8_lossy(&stderr_bytes);
        for line in stderr_lossy.lines() {
            self.log_line(plugin_id, line);
        }

        let exit_code = status.unwrap_or(-1);
        let (stdout, stderr) = match req.encoding {
            ProgramEncoding::Utf8 => (
                String::from_utf8_lossy(&stdout_bytes).into_owned(),
                stderr_lossy.into_owned(),
            ),
            ProgramEncoding::Base64 => (b64_encode(&stdout_bytes), b64_encode(&stderr_bytes)),
        };
        Ok(ProgramRunOutput {
            exit_code,
            stdout,
            stderr,
            encoding: req.encoding,
        })
    }

    /// Starts an interactive program, emitting `ProgramEvent::Output` and `ProgramEvent::Exited`.
    pub fn start(
        &self,
        caller: &ProgramCaller,
        req: &ProgramRunRequest,
    ) -> Result<String, ProgramError> {
        let plugin_id = self.authorize(caller)?;
        let mut slot = {
            let mut table = self.started.lock().unwrap();
            let active = table
                .processes
                .values()
                .filter(|p| p.plugin_id == plugin_id)
                .count();
            let pending = table.reserved.get(plugin_id).copied().unwrap_or(0);
            if active + pending >= MAX_STARTED_PER_PLUGIN {
                return Err(ProgramError::Refused {
                    reason: "too_many".to_owned(),
                    message: format!(
                        "plugin already has {MAX_STARTED_PER_PLUGIN} running programs"
                    ),
                });
            }
            *table.reserved.entry(plugin_id.to_owned()).or_insert(0) += 1;
            SlotReservation {
                table: &self.started,
                plugin_id: plugin_id.to_owned(),
                committed: false,
            }
        };

        let StartedProcess {
            handle: child,
            stdin,
            stdout: stdout_pipe,
            stderr: stderr_pipe,
        } = self.start_process(plugin_id, req)?;

        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let proc_id = format!("proc-{}", PROCESS_SEQ.fetch_add(1, Ordering::Relaxed));
        let child_arc = Arc::new(Mutex::new(child));
        let stopped = Arc::new(AtomicBool::new(false));

        {
            let mut table = self.started.lock().unwrap();
            release_reserved(&mut table.reserved, plugin_id);
            slot.committed = true;
            table.processes.insert(
                proc_id.clone(),
                RunningProcess {
                    plugin_id: plugin_id.to_owned(),
                    child: Arc::clone(&child_arc),
                    stdin,
                    encoding: req.encoding,
                    stopped: Arc::clone(&stopped),
                },
            );
        }

        let encoding = req.encoding;
        let sink_out = Arc::clone(&self.event_sink);
        let pid_out = plugin_id.to_owned();
        let proc_out = proc_id.clone();
        let out_thread = thread::spawn(move || {
            let mut reader = BufReader::new(stdout_pipe);
            let mut buf = Vec::new();
            loop {
                let n = read_bounded_line(&mut reader, &mut buf, MAX_EVENT_CHUNK_BYTES);
                if n == 0 {
                    break;
                }
                let data = match encoding {
                    ProgramEncoding::Utf8 => String::from_utf8_lossy(&buf).into_owned(),
                    ProgramEncoding::Base64 => b64_encode(&buf),
                };
                (sink_out)(ProgramEvent::Output {
                    plugin_id: pid_out.clone(),
                    process: proc_out.clone(),
                    stream: "stdout",
                    data,
                    encoding,
                });
            }
        });

        let sink_err = Arc::clone(&self.event_sink);
        let log = self.log.clone();
        let pid_err = plugin_id.to_owned();
        let proc_err = proc_id.clone();
        let err_thread = thread::spawn(move || {
            let mut reader = BufReader::new(stderr_pipe);
            let mut buf = Vec::new();
            let mut lines = LogLines::new(log.mask.clone());
            loop {
                let n = read_bounded_line(&mut reader, &mut buf, MAX_EVENT_CHUNK_BYTES);
                if n == 0 {
                    break;
                }
                lines.push(&buf, |line| log.line(&pid_err, line));
                let data = match encoding {
                    ProgramEncoding::Utf8 => String::from_utf8_lossy(&buf).into_owned(),
                    ProgramEncoding::Base64 => b64_encode(&buf),
                };
                (sink_err)(ProgramEvent::Output {
                    plugin_id: pid_err.clone(),
                    process: proc_err.clone(),
                    stream: "stderr",
                    data,
                    encoding,
                });
            }
            lines.finish(|line| log.line(&pid_err, line));
        });

        let weak_table: Weak<Mutex<StartedTable>> = Arc::downgrade(&self.started);
        let sink_exit = Arc::clone(&self.event_sink);
        let pid_exit = plugin_id.to_owned();
        let proc_exit = proc_id.clone();
        let child_wait = Arc::clone(&child_arc);
        let stopped_wait = Arc::clone(&stopped);
        thread::spawn(move || {
            let exit_code = wait_then_sweep(&child_wait);
            let _ = out_thread.join();
            let _ = err_thread.join();
            if let Some(table_arc) = weak_table.upgrade()
                && let Ok(mut table) = table_arc.lock()
            {
                table.processes.remove(&proc_exit);
            }
            (sink_exit)(ProgramEvent::Exited {
                plugin_id: pid_exit,
                process: proc_exit,
                exit_code,
                stopped: stopped_wait.load(Ordering::SeqCst),
            });
        });

        Ok(proc_id)
    }

    /// Writes `data` to a started process's stdin and optionally closes stdin.
    pub fn send(
        &self,
        caller: &ProgramCaller,
        process: &str,
        data: Option<&str>,
        close: bool,
    ) -> Result<(), ProgramError> {
        let plugin_id = self.authorize(caller)?;
        let (stdin_arc, encoding) = {
            let table = self.started.lock().unwrap();
            let entry = table
                .processes
                .get(process)
                .filter(|entry| entry.plugin_id == plugin_id)
                .ok_or_else(|| ProgramError::NotFound(format!("unknown process {process}")))?;
            (Arc::clone(&entry.stdin), entry.encoding)
        };
        let bytes = match (data, encoding) {
            (None, _) => Vec::new(),
            (Some(text), ProgramEncoding::Utf8) => text.as_bytes().to_vec(),
            (Some(text), ProgramEncoding::Base64) => b64_decode(text.as_bytes())
                .ok_or_else(|| ProgramError::InvalidParams("data isn't base64.".to_owned()))?,
        };
        let mut stdin_guard = stdin_arc.lock().unwrap();
        if !bytes.is_empty() {
            let Some(stdin) = stdin_guard.as_mut() else {
                return Err(ProgramError::Refused {
                    reason: "closed".to_owned(),
                    message: "process stdin is already closed".to_owned(),
                });
            };
            stdin.write_all(&bytes).map_err(|e| ProgramError::Refused {
                reason: "write_failed".to_owned(),
                message: format!("stdin write failed: {e}"),
            })?;
            let _ = stdin.flush();
        }
        if close {
            *stdin_guard = None;
        }
        Ok(())
    }

    /// Stops a single started process owned by `caller`.
    pub fn stop(&self, caller: &ProgramCaller, process: &str) -> Result<(), ProgramError> {
        let plugin_id = self.authorize(caller)?;
        let target = {
            let mut table = self.started.lock().unwrap();
            let owned = table
                .processes
                .get(process)
                .is_some_and(|p| p.plugin_id == plugin_id);
            if !owned {
                return Err(ProgramError::NotFound(format!("unknown process {process}")));
            }
            table.processes.remove(process)
        };
        if let Some(entry) = target {
            entry.stopped.store(true, Ordering::SeqCst);
            if let Ok(mut child) = entry.child.lock() {
                child.kill_tree();
            }
            if let Ok(mut stdin) = entry.stdin.try_lock() {
                *stdin = None;
            }
        }
        Ok(())
    }

    /// Returns the number of currently tracked started processes for `plugin_id`.
    pub fn started(&self, plugin_id: &str) -> usize {
        self.started
            .lock()
            .map(|t| {
                t.processes
                    .values()
                    .filter(|p| p.plugin_id == plugin_id)
                    .count()
            })
            .unwrap_or(0)
    }

    /// Kills all started processes belonging to `plugin_id`.
    pub fn end(&self, plugin_id: &str) {
        let mut to_kill = Vec::new();
        if let Ok(mut table) = self.started.lock() {
            let keys: Vec<String> = table
                .processes
                .iter()
                .filter(|(_, p)| p.plugin_id == plugin_id)
                .map(|(k, _)| k.clone())
                .collect();
            for k in keys {
                if let Some(p) = table.processes.remove(&k) {
                    to_kill.push(p);
                }
            }
        }
        for p in to_kill {
            p.stopped.store(true, Ordering::SeqCst);
            if let Ok(mut child) = p.child.lock() {
                child.kill_tree();
            }
            if let Ok(mut stdin) = p.stdin.try_lock() {
                *stdin = None;
            }
        }
    }

    /// Kills all started processes across every plugin.
    pub fn end_all(&self) {
        let mut to_kill = Vec::new();
        if let Ok(mut table) = self.started.lock() {
            for (_, p) in std::mem::take(&mut table.processes) {
                to_kill.push(p);
            }
        }
        for p in to_kill {
            p.stopped.store(true, Ordering::SeqCst);
            if let Ok(mut child) = p.child.lock() {
                child.kill_tree();
            }
            if let Ok(mut stdin) = p.stdin.try_lock() {
                *stdin = None;
            }
        }
    }
}

fn wait_then_sweep(child: &Mutex<Box<dyn ProcessHandle>>) -> i32 {
    loop {
        {
            let Ok(mut child) = child.lock() else {
                return -1;
            };
            match child.wait_timeout(Duration::ZERO) {
                Ok(None) => {}
                ended => {
                    child.kill_tree();
                    return ended.ok().flatten().unwrap_or(-1);
                }
            }
        }
        thread::sleep(EXIT_POLL);
    }
}

impl Drop for PluginPrograms {
    fn drop(&mut self) {
        self.end_all();
    }
}

struct LogLines {
    line: Vec<u8>,
    mask: SecretMask,
}

impl LogLines {
    fn new(mask: SecretMask) -> Self {
        let line = Vec::new();
        Self { line, mask }
    }

    fn push(&mut self, piece: &[u8], mut log: impl FnMut(&str)) {
        for part in piece.split_inclusive(|&byte| byte == b'\n') {
            self.line.extend_from_slice(part);
            let kept = if part.ends_with(b"\n") {
                0
            } else if self.line.len() >= MAX_EVENT_CHUNK_BYTES {
                self.mask.begun_at_end(&self.line)
            } else {
                continue;
            };
            let told: Vec<u8> = self.line.drain(..self.line.len() - kept).collect();
            log(&String::from_utf8_lossy(&told));
        }
    }

    fn finish(self, log: impl FnOnce(&str)) {
        log(&String::from_utf8_lossy(&self.line));
    }
}

fn read_bounded_line<R: BufRead>(reader: &mut R, out: &mut Vec<u8>, max_bytes: usize) -> usize {
    out.clear();
    while out.len() < max_bytes {
        let Ok(avail) = reader.fill_buf() else {
            break;
        };
        if avail.is_empty() {
            break;
        }
        let room = max_bytes - out.len();
        let scan = &avail[..avail.len().min(room)];
        if let Some(nl) = scan.iter().position(|&b| b == b'\n') {
            out.extend_from_slice(&scan[..=nl]);
            reader.consume(nl + 1);
            break;
        }
        let take = scan.len();
        out.extend_from_slice(scan);
        reader.consume(take);
    }
    out.len()
}

fn read_bounded_stream(mut pipe: impl Read, overflow: &AtomicBool) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => return (out, false),
            Ok(n) => {
                if out.len().saturating_add(n) > MAX_RUN_OUTPUT_BYTES {
                    overflow.store(true, Ordering::SeqCst);
                    return (out, true);
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return (out, false),
        }
    }
}

fn resolve_bundled_exe(package_dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains('\0') || rel.contains('\\') || rel.starts_with('/') {
        return None;
    }
    let parts: Vec<&std::ffi::OsStr> = Path::new(rel)
        .components()
        .map(|c| match c {
            Component::Normal(p) => Some(p),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        return None;
    }
    let mut path = package_dir.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        path.push(part);
        let meta = fs::symlink_metadata(&path).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        let is_last = i + 1 == parts.len();
        if is_last {
            if !meta.is_file() {
                return None;
            }
        } else if !meta.is_dir() {
            return None;
        }
    }
    Some(path)
}

fn expand_tokens(
    input: &str,
    ctx: &PluginProgramContext,
    files: &[HandedFile],
) -> Result<String, ProgramError> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let token = &after[..end];
        if token == "package" {
            out.push_str(&ctx.package_dir.to_string_lossy());
        } else if token == "data" {
            out.push_str(&ctx.data_dir.to_string_lossy());
        } else if token == "cache" {
            out.push_str(&ctx.cache_dir.to_string_lossy());
        } else if let Some(key) = token.strip_prefix("setting:") {
            if let Some(val) = ctx.settings.get(key) {
                match val {
                    Value::String(s) => out.push_str(s),
                    Value::Number(n) => out.push_str(&n.to_string()),
                    Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                    _ => {}
                }
            }
        } else if let Some(idx_str) = token.strip_prefix("file:") {
            let idx = idx_str.parse::<usize>().map_err(|_| {
                ProgramError::InvalidParams(format!("invalid file placeholder ${{{token}}}"))
            })?;
            let handed = files.get(idx).ok_or_else(|| {
                ProgramError::InvalidParams(format!("file index {idx} out of range"))
            })?;
            out.push_str(&handed.path.to_string_lossy());
        } else {
            out.push_str("${");
            out.push_str(token);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_log_line_is_never_cut_inside_a_secret() {
        let mask = SecretMask::default();
        mask.hide("key-abcdef");
        let start = [&vec![b'x'; MAX_EVENT_CHUNK_BYTES - 5][..], b"key-a"].concat();
        let mut lines = LogLines::new(mask.clone());
        let mut logged = Vec::new();
        for piece in [&start[..], b"bcdef end\nnext\nlast"] {
            lines.push(piece, |line| logged.push(mask.masked(line.trim_end())));
        }
        lines.finish(|line| logged.push(mask.masked(line)));
        assert_eq!(logged[0].len(), MAX_EVENT_CHUNK_BYTES - 5);
        assert_eq!(logged[1..], ["••• end", "next", "last"]);
    }
}
