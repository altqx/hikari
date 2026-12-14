use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_plugin_protocol::manifest::{Manifest, ProgramRun};
use serde_json::{Map, Value};

use crate::package::this_platform;

pub const MAX_STARTED_PER_PLUGIN: usize = 8;
pub const MAX_RUN_OUTPUT_BYTES: usize = 1024 * 1024;
pub const MAX_EVENT_CHUNK_BYTES: usize = 64 * 1024;
pub const MAX_STDERR_LINES_PER_MINUTE: usize = 20;
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
pub const MAX_TIMEOUT_MS: u64 = 120_000;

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
pub struct ProgramLaunch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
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

/// Optional confinement hook invoked before spawning a plugin program with its allowed file paths.
pub trait ProgramSandbox: Send + Sync {
    fn configure(&self, cmd: &mut Command, allow_read: &[PathBuf], allow_write: &[PathBuf]);
}

pub struct NoopSandbox;

impl ProgramSandbox for NoopSandbox {
    fn configure(&self, _cmd: &mut Command, _allow_read: &[PathBuf], _allow_write: &[PathBuf]) {}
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

struct RunningProcess {
    plugin_id: String,
    child: Arc<Mutex<Child>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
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
    sandbox: Arc<dyn ProgramSandbox>,
    stderr_log: StderrLogFn,
    event_sink: EventSinkFn,
    limiter: Arc<Mutex<StderrLimiter>>,
    started: Arc<Mutex<StartedTable>>,
}

impl PluginPrograms {
    pub fn new(
        lookup: impl Fn(&str) -> Option<PluginProgramContext> + Send + Sync + 'static,
        download_resolver: impl Fn(&str, &ProgramRun) -> Option<PathBuf> + Send + Sync + 'static,
        sandbox: Arc<dyn ProgramSandbox>,
        stderr_log: impl Fn(&str, &str) + Send + Sync + 'static,
        event_sink: impl Fn(ProgramEvent) + Send + Sync + 'static,
    ) -> Self {
        Self {
            lookup: Arc::new(lookup),
            download_resolver: Arc::new(download_resolver),
            sandbox,
            stderr_log: Arc::new(stderr_log),
            event_sink: Arc::new(event_sink),
            limiter: Arc::new(Mutex::new(StderrLimiter::new())),
            started: Arc::new(Mutex::new(StartedTable::default())),
        }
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

    fn prepare_command(
        &self,
        plugin_id: &str,
        req: &ProgramRunRequest,
    ) -> Result<Command, ProgramError> {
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

        let exe = if run.download.is_some() {
            (self.download_resolver)(plugin_id, run).ok_or_else(|| ProgramError::Unavailable {
                reason: "not_downloaded".to_owned(),
                message: format!("{} is not downloaded", req.program),
            })?
        } else {
            resolve_bundled_exe(&ctx.package_dir, &run.path).ok_or_else(|| {
                ProgramError::Unavailable {
                    reason: "missing".to_owned(),
                    message: format!("bundled program {} is missing", req.program),
                }
            })?
        };

        let mut expanded_args = Vec::with_capacity(run.args.len() + req.args.len());
        for raw in run.args.iter().chain(req.args.iter()) {
            expanded_args.push(expand_tokens(raw, &ctx, &req.files)?);
        }

        let tmp_dir = ctx.cache_dir.join("tmp");
        let _ = fs::create_dir_all(&tmp_dir);

        let mut cmd = Command::new(&exe);
        cmd.args(&expanded_args);
        cmd.env_clear();
        cmd.env("TEMP", &tmp_dir);
        cmd.env("TMP", &tmp_dir);
        #[cfg(windows)]
        {
            if let Ok(sr) = std::env::var("SystemRoot") {
                cmd.env("SystemRoot", sr);
            }
        }
        for (k, v) in &run.env {
            let val = expand_tokens(v, &ctx, &req.files)?;
            cmd.env(k, val);
        }

        let mut allow_read = vec![
            ctx.package_dir.clone(),
            ctx.data_dir.clone(),
            tmp_dir.clone(),
        ];
        let mut allow_write = vec![ctx.data_dir.clone(), tmp_dir];
        for file in &req.files {
            allow_read.push(file.path.clone());
            if file.writable {
                allow_write.push(file.path.clone());
            }
        }
        self.sandbox.configure(&mut cmd, &allow_read, &allow_write);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(cmd)
    }

    fn log_stderr_line(&self, plugin_id: &str, line: &str) {
        let allowed = self
            .limiter
            .lock()
            .map(|mut lim| lim.allow(plugin_id, Instant::now()))
            .unwrap_or(false);
        if allowed {
            (self.stderr_log)(plugin_id, line);
        }
    }

    /// Resolves a declared program into the executable, arguments and environment of a long-lived server.
    pub fn launch(&self, plugin_id: &str, program: &str) -> Result<ProgramLaunch, ProgramError> {
        let request = ProgramRunRequest {
            program: program.to_owned(),
            ..ProgramRunRequest::default()
        };
        let cmd = self.prepare_command(plugin_id, &request)?;
        let ctx = (self.lookup)(plugin_id)
            .ok_or_else(|| ProgramError::NotFound(format!("unknown plugin {plugin_id}")))?;
        let _ = fs::create_dir_all(&ctx.data_dir);
        Ok(ProgramLaunch {
            program: PathBuf::from(cmd.get_program()),
            args: cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect(),
            env: cmd
                .get_envs()
                .filter_map(|(k, v)| {
                    Some((
                        k.to_string_lossy().into_owned(),
                        v?.to_string_lossy().into_owned(),
                    ))
                })
                .collect(),
            cwd: Some(ctx.data_dir),
        })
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

        let mut cmd = self.prepare_command(plugin_id, req)?;
        let mut child = spawn_retrying_busy(&mut cmd).map_err(|e| ProgramError::Unavailable {
            reason: "spawn_failed".to_owned(),
            message: format!("failed to spawn {}: {e}", req.program),
        })?;

        let stdin_pipe = child.stdin.take();
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let too_large = Arc::new(AtomicBool::new(false));

        let out_flag = Arc::clone(&too_large);
        let out_handle = thread::spawn(move || read_bounded_stream(stdout_pipe, &out_flag));
        let err_flag = Arc::clone(&too_large);
        let err_handle = thread::spawn(move || read_bounded_stream(stderr_pipe, &err_flag));
        let in_handle = thread::spawn(move || {
            if let Some(mut stdin) = stdin_pipe
                && !stdin_bytes.is_empty()
            {
                let _ = stdin.write_all(&stdin_bytes);
            }
        });

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut timed_out = false;
        let status = loop {
            if too_large.load(Ordering::SeqCst) {
                let _ = child.kill();
                break child.wait();
            }
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        timed_out = true;
                        let _ = child.kill();
                        break child.wait();
                    }
                    thread::sleep(Duration::from_millis(10));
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
            self.log_stderr_line(plugin_id, line);
        }

        let exit_code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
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

        let mut cmd = self.prepare_command(plugin_id, req)?;
        let mut child = spawn_retrying_busy(&mut cmd).map_err(|e| ProgramError::Unavailable {
            reason: "spawn_failed".to_owned(),
            message: format!("failed to spawn {}: {e}", req.program),
        })?;

        let stdin = Arc::new(Mutex::new(child.stdin.take()));
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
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
                    stopped: Arc::clone(&stopped),
                },
            );
        }

        let encoding = req.encoding;
        let sink_out = Arc::clone(&self.event_sink);
        let pid_out = plugin_id.to_owned();
        let proc_out = proc_id.clone();
        let out_thread = thread::spawn(move || {
            if let Some(pipe) = stdout_pipe {
                let mut reader = BufReader::new(pipe);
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
            }
        });

        let sink_err = Arc::clone(&self.event_sink);
        let limiter_err = Arc::clone(&self.limiter);
        let log_err = Arc::clone(&self.stderr_log);
        let pid_err = plugin_id.to_owned();
        let proc_err = proc_id.clone();
        let err_thread = thread::spawn(move || {
            if let Some(pipe) = stderr_pipe {
                let mut reader = BufReader::new(pipe);
                let mut buf = Vec::new();
                loop {
                    let n = read_bounded_line(&mut reader, &mut buf, MAX_EVENT_CHUNK_BYTES);
                    if n == 0 {
                        break;
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let trimmed = text.trim_end_matches(['\r', '\n']);
                    let allowed = limiter_err
                        .lock()
                        .map(|mut lim| lim.allow(&pid_err, Instant::now()))
                        .unwrap_or(false);
                    if allowed {
                        (log_err)(&pid_err, trimmed);
                    }
                    let data = match encoding {
                        ProgramEncoding::Utf8 => text.into_owned(),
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
            }
        });

        let weak_table: Weak<Mutex<StartedTable>> = Arc::downgrade(&self.started);
        let sink_exit = Arc::clone(&self.event_sink);
        let pid_exit = plugin_id.to_owned();
        let proc_exit = proc_id.clone();
        let child_wait = Arc::clone(&child_arc);
        let stopped_wait = Arc::clone(&stopped);
        thread::spawn(move || {
            let _ = out_thread.join();
            let _ = err_thread.join();
            let exit_code = wait_for_exit_polling(&child_wait);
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
        encoding: ProgramEncoding,
        close: bool,
    ) -> Result<(), ProgramError> {
        let plugin_id = self.authorize(caller)?;
        let bytes = match data {
            Some(text) => match encoding {
                ProgramEncoding::Utf8 => text.as_bytes().to_vec(),
                ProgramEncoding::Base64 => b64_decode(text.as_bytes())
                    .ok_or_else(|| ProgramError::InvalidParams("invalid base64 data".to_owned()))?,
            },
            None => Vec::new(),
        };
        let stdin_arc = {
            let table = self.started.lock().unwrap();
            let Some(entry) = table.processes.get(process) else {
                return Err(ProgramError::NotFound(format!("unknown process {process}")));
            };
            if entry.plugin_id != plugin_id {
                return Err(ProgramError::NotFound(format!("unknown process {process}")));
            }
            Arc::clone(&entry.stdin)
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
                let _ = child.kill();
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
            kill_and_reap(&p.child);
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
            kill_and_reap(&p.child);
            if let Ok(mut stdin) = p.stdin.try_lock() {
                *stdin = None;
            }
        }
    }
}

fn spawn_retrying_busy(cmd: &mut Command) -> std::io::Result<Child> {
    for attempt in 0..8 {
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 7 => {
                thread::sleep(Duration::from_millis(5 * (attempt + 1)));
            }
            Err(err) => return Err(err),
        }
    }
    cmd.spawn()
}

fn wait_for_exit_polling(child: &Mutex<Child>) -> i32 {
    loop {
        let step = {
            let Ok(mut guard) = child.lock() else {
                return -1;
            };
            guard.try_wait()
        };
        match step {
            Ok(Some(status)) => return status.code().unwrap_or(-1),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => return -1,
        }
    }
}

fn kill_and_reap(child: &Mutex<Child>) {
    if let Ok(mut guard) = child.lock() {
        let _ = guard.kill();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let done = {
            let Ok(mut guard) = child.lock() else {
                return;
            };
            !matches!(guard.try_wait(), Ok(None))
        };
        if done {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

impl Drop for PluginPrograms {
    fn drop(&mut self) {
        self.end_all();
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

fn read_bounded_stream<R: Read>(pipe: Option<R>, overflow: &AtomicBool) -> (Vec<u8>, bool) {
    let Some(mut pipe) = pipe else {
        return (Vec::new(), false);
    };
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
