use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use hikari_i18n::I18n;
use hikari_plugin_protocol::manifest::{MANIFEST_NAME, Manifest, parse_manifest};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::MAX_PLUGIN_MEMORY_BYTES;
use hikari_plugin_runtime::permission_text::permission_lines;
use hikari_plugin_runtime::programs::PluginPrograms;
use serde_json::{Map, Value, json};
use wasmtime::component::Component;

use crate::callbacks::ServiceCallbacks;
use crate::i18n::PluginCatalog;
use crate::ipc::to_wit_tier;
use crate::test_host::{News, TestHost};
use crate::{HostError, PluginInstance, PluginPermissions, SharedEngine};

const API_VERSION: i64 = 1;
/// More than this after one step is a plugin that keeps waking itself.
const MOST_NEWS_A_STEP: usize = 1_000;
const STEP_KINDS: &str = "run, event, call, answer, complete, hover, export, import, setting, \
                          select, grant and expectDocument";

#[derive(Clone, Debug)]
pub struct HarnessArgs {
    pub folder: PathBuf,
    pub script: PathBuf,
    pub document: Option<PathBuf>,
    pub wasm_override: Option<PathBuf>,
    pub step_timeout_ms: u64,
    pub json: bool,
    pub problem: Option<String>,
}

impl Default for HarnessArgs {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            script: PathBuf::new(),
            document: None,
            wasm_override: None,
            step_timeout_ms: 10_000,
            json: false,
            problem: None,
        }
    }
}

impl HarnessArgs {
    /// Reads what follows `--test-plugin`: `<folder> <tests.jsonl>` and options. The script may
    /// come as `--script` too.
    pub fn parse(args: &[String]) -> Self {
        let mut out = Self::default();
        let mut paths = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = || {
                let value = args.next();
                value.ok_or_else(|| format!("{arg} needs a value"))
            };
            let read = match arg.as_str() {
                "--json" => {
                    out.json = true;
                    Ok(())
                }
                "--document" => value().map(|v| out.document = Some(v.into())),
                "--wasm" => value().map(|v| out.wasm_override = Some(v.into())),
                "--script" => value().map(|v| out.script = v.into()),
                "--timeout" | "--timeout-ms" => value().and_then(|v| {
                    let ms = v.parse().ok().filter(|ms| *ms > 0);
                    out.step_timeout_ms =
                        ms.ok_or_else(|| format!("{arg} needs a number of milliseconds above 0"))?;
                    Ok(())
                }),
                option if option.starts_with("--") => Err(format!("unknown option {option}")),
                path => {
                    paths.push(PathBuf::from(path));
                    Ok(())
                }
            };
            if let Err(problem) = read {
                out.problem.get_or_insert(problem);
            }
        }
        let mut paths = paths.into_iter();
        out.folder = paths.next().unwrap_or_default();
        if let Some(script) = paths.next() {
            out.script = script;
        }
        let missing = out.folder.as_os_str().is_empty() || out.script.as_os_str().is_empty();
        if missing || paths.next().is_some() {
            out.problem.get_or_insert_with(|| {
                "--test-plugin needs a plugin folder and a tests.jsonl file".to_owned()
            });
        }
        out
    }
}

/// One thing a plugin is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Command {
        id: String,
        args: Value,
    },
    News(News),
    Complete(Value),
    Hover(Value),
    Export {
        id: String,
        snapshot: Value,
        options: Value,
    },
    Import {
        id: String,
        bytes: Vec<u8>,
        file: String,
    },
}

/// The plugin a script runs against. It answers with JSON, or with an exported file's bytes.
pub trait PluginUnderTest {
    fn handle(&mut self, job: &Job) -> Result<Vec<u8>, HostError>;
}

struct WasmPlugin {
    engine: SharedEngine,
    component: Component,
    manifest: Manifest,
    catalog: PluginCatalog,
    host: Arc<Mutex<TestHost>>,
    programs: Arc<PluginPrograms>,
    timeout_ms: u64,
    instance: Option<PluginInstance>,
}

fn locked(host: &Mutex<TestHost>) -> MutexGuard<'_, TestHost> {
    host.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WasmPlugin {
    fn started(&mut self) -> Result<PluginInstance, HostError> {
        let permissions = PluginPermissions {
            background: self.manifest.permissions.background.is_some(),
            ..PluginPermissions::default()
        };
        let mut instance = self.engine.instantiate(
            &self.component,
            MAX_PLUGIN_MEMORY_BYTES,
            self.catalog.clone(),
            permissions,
            Box::new(ServiceCallbacks(Arc::clone(&self.host))),
        )?;
        let settings = locked(&self.host).settings_json();
        let (id, version) = (&self.manifest.id, &self.manifest.version);
        let tier = to_wit_tier(self.manifest.tier);
        instance.init(id, version, "en", tier, &settings)?;
        Ok(instance)
    }

    fn within_time<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let done = Arc::new(AtomicBool::new(false));
        let (engine, programs) = (self.engine.clone(), Arc::clone(&self.programs));
        let limit = Duration::from_millis(self.timeout_ms);
        let watched = Arc::clone(&done);
        let watchdog = thread::spawn(move || {
            thread::park_timeout(limit);
            if !watched.load(Ordering::SeqCst) {
                engine.increment_epoch();
                programs.end_all();
            }
        });
        let result = work(self);
        done.store(true, Ordering::SeqCst);
        watchdog.thread().unpark();
        let _ = watchdog.join();
        result
    }

    fn start(&mut self) -> Result<(), String> {
        let started = self.within_time(Self::started);
        self.instance = Some(started.map_err(|err| match err {
            HostError::Stopped => format!("the plugin didn't load in {} ms", self.timeout_ms),
            err => format!("the plugin didn't load: {}", why(err)),
        })?);
        Ok(())
    }
}

fn why(err: HostError) -> String {
    match err {
        HostError::Plugin(message) => message,
        other => other.to_string(),
    }
}

fn json_or_null(answer: Option<String>) -> Vec<u8> {
    answer.unwrap_or_else(|| "null".to_owned()).into_bytes()
}

fn handle_job(plugin: &mut PluginInstance, job: &Job) -> Result<Vec<u8>, HostError> {
    match job {
        Job::Command { id, args } => {
            let context = json!({ "via": "palette" }).to_string();
            let answer = plugin.run_command(id, &args.to_string(), &context);
            answer.map(String::into_bytes)
        }
        Job::News(News::Event { name, data }) => plugin
            .on_event(name, &data.to_string())
            .map(|()| Vec::new()),
        Job::News(News::Timer { id, last }) => plugin.on_timer(*id, *last).map(|()| Vec::new()),
        Job::Complete(request) => plugin
            .provide_completion(&request.to_string())
            .map(json_or_null),
        Job::Hover(request) => plugin.provide_hover(&request.to_string()).map(json_or_null),
        Job::Export {
            id,
            snapshot,
            options,
        } => plugin.export_format(id, &snapshot.to_string(), &options.to_string()),
        Job::Import { id, bytes, file } => plugin
            .import_format(id, bytes, file)
            .map(String::into_bytes),
    }
}

impl PluginUnderTest for WasmPlugin {
    fn handle(&mut self, job: &Job) -> Result<Vec<u8>, HostError> {
        self.within_time(|plugin| {
            let mut instance = match plugin.instance.take() {
                Some(instance) => instance,
                None => plugin.started()?,
            };
            let result = handle_job(&mut instance, job);
            if matches!(result, Ok(_) | Err(HostError::Plugin(_))) {
                plugin.instance = Some(instance);
            }
            result
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Failure {
    line: usize,
    step: &'static str,
    message: String,
}

const VALID_STEP_KEYS: &[&str] = &[
    "run",
    "event",
    "call",
    "answer",
    "complete",
    "hover",
    "export",
    "import",
    "setting",
    "select",
    "expectDocument",
    "grant",
];

fn first_json_mismatch(expected: &Value, actual: &Value, pointer: &str) -> Option<String> {
    match (expected, actual) {
        (Value::Object(exp_map), Value::Object(act_map)) => {
            for (k, exp_v) in exp_map {
                let next = format!("{pointer}/{k}");
                match act_map.get(k) {
                    Some(act_v) => {
                        if let Some(diff) = first_json_mismatch(exp_v, act_v, &next) {
                            return Some(diff);
                        }
                    }
                    None => return Some(format!("{next}: missing, expected {exp_v}")),
                }
            }
            None
        }
        (Value::Array(exp_arr), Value::Array(act_arr)) => {
            if exp_arr.len() != act_arr.len() {
                return Some(format!(
                    "{pointer}: {} items, expected {}",
                    act_arr.len(),
                    exp_arr.len()
                ));
            }
            for (i, (e, a)) in exp_arr.iter().zip(act_arr.iter()).enumerate() {
                let next = format!("{pointer}/{i}");
                if let Some(diff) = first_json_mismatch(e, a, &next) {
                    return Some(diff);
                }
            }
            None
        }
        _ if expected == actual => None,
        _ => Some(format!("{pointer}: {actual}, expected {expected}")),
    }
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn first_line_diff(actual: &str, expected: &str) -> Option<(usize, String, String)> {
    let act_norm = normalize_newlines(actual);
    let exp_norm = normalize_newlines(expected);
    if act_norm == exp_norm {
        return None;
    }
    let act_lines: Vec<&str> = act_norm.split('\n').collect();
    let exp_lines: Vec<&str> = exp_norm.split('\n').collect();
    let max_len = act_lines.len().max(exp_lines.len());
    for i in 0..max_len {
        let a = act_lines.get(i).copied().unwrap_or("(nothing)");
        let e = exp_lines.get(i).copied().unwrap_or("(nothing)");
        if a != e {
            return Some((i + 1, a.to_owned(), e.to_owned()));
        }
    }
    None
}

struct ParsedStep {
    line: usize,
    kind: &'static str,
    obj: Map<String, Value>,
}

impl ParsedStep {
    fn value(&self) -> &Value {
        &self.obj[self.kind]
    }

    fn name(&self) -> Result<&str, String> {
        let name = self.value().as_str();
        name.ok_or_else(|| format!("{} needs a text", self.kind))
    }

    fn object(&self, key: &str) -> Value {
        let given = self.obj.get(key).filter(|value| value.is_object());
        given.cloned().unwrap_or_else(|| json!({}))
    }
}

fn parse_script_steps(script_name: &str, script_raw: &str) -> Result<Vec<ParsedStep>, String> {
    let mut steps = Vec::new();
    for (idx, raw) in script_raw.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line = idx + 1;
        let Ok(Value::Object(obj)) = serde_json::from_str(trimmed) else {
            return Err(format!(
                "{script_name}:{line}: a step must be one JSON object"
            ));
        };
        let mut kinds = VALID_STEP_KEYS.iter().filter(|key| obj.contains_key(**key));
        let (Some(&kind), None) = (kinds.next(), kinds.next()) else {
            return Err(format!(
                "{script_name}:{line}: a step needs one of {STEP_KINDS}"
            ));
        };
        steps.push(ParsedStep { line, kind, obj });
    }
    Ok(steps)
}

/// Why a step failed: with an error the script may expect, or for good.
enum Trouble {
    Refused { code: String, message: String },
    Failed(String),
}

impl From<String> for Trouble {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<PluginRpcError> for Trouble {
    fn from(error: PluginRpcError) -> Self {
        Self::Refused {
            message: format!("{}: {}", error.kind, error.message),
            code: error.kind,
        }
    }
}

struct Run<'a> {
    folder: &'a Path,
    timeout_ms: u64,
    host: Arc<Mutex<TestHost>>,
    plugin: &'a mut dyn PluginUnderTest,
    failures: Vec<Failure>,
}

impl Run<'_> {
    fn host(&self) -> MutexGuard<'_, TestHost> {
        locked(&self.host)
    }

    fn handle(&mut self, job: &Job) -> Result<Vec<u8>, Trouble> {
        self.host().begin(match job {
            Job::News(news) => Some(news),
            _ => None,
        });
        let result = self.plugin.handle(job);
        let mut host = self.host();
        match result {
            Ok(answer) => {
                host.end();
                Ok(answer)
            }
            Err(HostError::Plugin(message)) => {
                host.end();
                let code = String::new();
                Err(Trouble::Refused { code, message })
            }
            Err(stopped) => {
                host.plugin_stopped();
                Err(Trouble::Failed(match stopped {
                    HostError::Stopped => format!("timed out after {} ms", self.timeout_ms),
                    other => why(other),
                }))
            }
        }
    }

    fn handle_json(&mut self, job: &Job) -> Result<Value, Trouble> {
        let answer = self.handle(job)?;
        Ok(serde_json::from_slice(&answer)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&answer).into_owned())))
    }

    /// Lets the plugin handle everything it heard about, and everything that brings about.
    fn settle(&mut self) -> Result<(), String> {
        for _ in 0..MOST_NEWS_A_STEP {
            let news = self.host().next_news();
            let Some(news) = news else {
                return Ok(());
            };
            if let Err(Trouble::Refused { message, .. } | Trouble::Failed(message)) =
                self.handle(&Job::News(news))
            {
                return Err(format!("the handler failed: {message}"));
            }
        }
        Err(format!(
            "the plugin still handles events after {MOST_NEWS_A_STEP} of them"
        ))
    }

    fn step(&mut self, step: &ParsedStep) {
        let mut fail = Vec::new();
        fail.extend(self.settle().err());
        let done = self.take(step);
        fail.extend(self.host().take_complaints());
        fail.extend(judge(step, done).err());
        fail.extend(self.settle().err());
        fail.extend(self.host().take_complaints());
        self.failures
            .extend(fail.into_iter().map(|message| Failure {
                line: step.line,
                step: step.kind,
                message,
            }));
    }

    fn take(&mut self, step: &ParsedStep) -> Result<Value, Trouble> {
        match step.kind {
            "answer" => self.host().answer_next(step.value().clone()),
            "setting" => {
                let value = step.obj.get("value").cloned().unwrap_or_default();
                self.host().set_setting(step.name()?, value)?;
            }
            "grant" => {
                let folder = step.obj.get("folder").and_then(Value::as_str);
                let folder = folder.ok_or_else(|| "grant needs a folder".to_owned())?;
                let folder = self.folder.join(folder);
                let writable = step.obj.get("writable") == Some(&Value::Bool(true));
                self.host().grant(step.name()?, &folder, writable)?;
            }
            "select" => {
                let selected = self.host().select(step.value());
                selected.map_err(|err| Trouble::from(err.to_rpc_error()))?;
            }
            "run" => {
                return self.handle_json(&Job::Command {
                    id: step.name()?.to_owned(),
                    args: step.object("args"),
                });
            }
            "event" => {
                self.handle(&Job::News(News::Event {
                    name: step.name()?.to_owned(),
                    data: step.object("data"),
                }))?;
            }
            "call" => {
                let answer = self.host().serve(step.name()?, &step.object("params"));
                return Ok(answer?);
            }
            "complete" | "hover" => {
                let request = self.provider_request(step)?;
                return self.handle_json(&if step.kind == "complete" {
                    Job::Complete(request)
                } else {
                    Job::Hover(request)
                });
            }
            "export" => self.export(step)?,
            "import" => {
                let file = step.obj.get("file").and_then(Value::as_str);
                let file = file.ok_or_else(|| "import needs a file".to_owned())?;
                let bytes = self.read("file", file)?;
                return self.handle_json(&Job::Import {
                    id: step.name()?.to_owned(),
                    bytes,
                    file: file.to_owned(),
                });
            }
            _ => {
                let fixture = step.name()?;
                let want = self.read("fixture", fixture)?;
                let got = self.host().encoded_document();
                let got = got.ok_or_else(|| "no Document is open".to_owned())?;
                same_text("Document", fixture, &got, &want)?;
            }
        }
        Ok(Value::Null)
    }

    fn read(&self, what: &str, file: &str) -> Result<Vec<u8>, String> {
        fs::read(self.folder.join(file)).map_err(|_| format!("there is no {what} at {file}"))
    }

    fn provider_request(&self, step: &ParsedStep) -> Result<Value, String> {
        let Value::Object(given) = step.value() else {
            return Err(format!("{} needs a request object", step.kind));
        };
        let host = self.host();
        let (provider, declared) = match step.kind {
            "complete" => ("completion", host.manifest().completion.is_some()),
            kind => (kind, host.manifest().hover.is_some()),
        };
        if !declared {
            return Err(format!("the plugin has no {provider} provider"));
        }
        let mut request = host.provider_request();
        for (key, value) in given {
            request[key] = value.clone();
        }
        Ok(request)
    }

    fn export(&mut self, step: &ParsedStep) -> Result<(), Trouble> {
        let id = step.name()?;
        let mut host = self.host();
        let formats = &host.manifest().formats;
        if !formats
            .iter()
            .any(|format| format.id == id && format.exports)
        {
            return Err(format!("the plugin exports no format “{id}”").into());
        }
        let snapshot = host.snapshot();
        drop(host);
        let snapshot = snapshot.map_err(|err| Trouble::from(err.to_rpc_error()))?;
        let file = self.handle(&Job::Export {
            id: id.to_owned(),
            snapshot,
            options: step.object("options"),
        })?;
        if let Some(expected) = step.obj.get("expectFile").and_then(Value::as_str) {
            let want = self.read("expected file", expected)?;
            same_text("file", expected, &file, &want)?;
        }
        Ok(())
    }
}

fn same_text(what: &str, fixture: &str, got: &[u8], want: &[u8]) -> Result<(), String> {
    let plain = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()
    };
    match first_line_diff(&plain(got), &plain(want)) {
        Some((line, got, want)) => Err(format!(
            "the {what} differs from {fixture}: line {line}: \"{got}\", expected \"{want}\""
        )),
        None => Ok(()),
    }
}

/// Whether the step came to what its `expect` or `error` says.
fn judge(step: &ParsedStep, done: Result<Value, Trouble>) -> Result<(), String> {
    let error = step.obj.get("error");
    match done {
        Err(Trouble::Failed(message)) => Err(message),
        Err(Trouble::Refused { code, message }) => match error {
            None => Err(format!("failed: {message}")),
            Some(Value::String(part)) if *part != code && !message.contains(part.as_str()) => Err(
                format!("failed with \"{message}\", expected the error \"{part}\""),
            ),
            Some(_) => Ok(()),
        },
        Ok(actual) => match (error, step.obj.get("expect")) {
            (Some(error), _) => Err(format!(
                "succeeded with {actual}, expected the error {error}"
            )),
            (None, Some(expected)) => {
                first_json_mismatch(expected, &actual, "").map_or(Ok(()), Err)
            }
            (None, None) => Ok(()),
        },
    }
}

fn read_steps(script: &Path) -> Result<Vec<ParsedStep>, String> {
    let raw = fs::read_to_string(script)
        .map_err(|_| format!("there is no tests file at {}", script.display()))?;
    parse_script_steps(&file_name(script), &raw)
}

fn file_name(script: &Path) -> String {
    let name = script.file_name().unwrap_or(script.as_os_str());
    name.to_string_lossy().into_owned()
}

fn run_steps(
    script: &Path,
    steps: &[ParsedStep],
    timeout_ms: u64,
    host: Arc<Mutex<TestHost>>,
    plugin: &mut dyn PluginUnderTest,
) -> Vec<Failure> {
    let mut run = Run {
        folder: script.parent().unwrap_or_else(|| Path::new("")),
        timeout_ms,
        host,
        plugin,
        failures: Vec::new(),
    };
    for step in steps {
        run.step(step);
    }
    run.failures
}

fn json_report(plugin: &str, granted: &[String], steps: usize, failures: &[Failure]) -> Value {
    let failed: Vec<Value> = failures
        .iter()
        .map(|f| json!({ "line": f.line, "step": f.step, "message": f.message }))
        .collect();
    json!({
        "ok": failures.is_empty(),
        "plugin": plugin,
        "granted": granted,
        "steps": steps,
        "failed": failed,
    })
}

fn text_report(script: &str, steps: usize, failures: &[Failure]) -> String {
    if failures.is_empty() {
        return format!("All {steps} steps passed.");
    }
    let mut lines: Vec<String> = failures
        .iter()
        .map(|f| format!("{script}:{}: {}: {}", f.line, f.step, f.message))
        .collect();
    let mut failed: Vec<usize> = failures.iter().map(|f| f.line).collect();
    failed.dedup();
    lines.push(format!("{} of {steps} steps failed.", failed.len()));
    lines.join("\n")
}

struct TempFolder(PathBuf);

impl TempFolder {
    fn create() -> io::Result<Self> {
        let mut random = [0; 8];
        getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
        let name = format!("hikari-test-plugin-{:016x}", u64::from_ne_bytes(random));
        let path = std::env::temp_dir().join(name);
        let folder = fs::DirBuilder::new();
        #[cfg(unix)]
        let folder = {
            let mut private = folder;
            std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
            private
        };
        folder.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read_manifest(folder: &Path) -> Result<Manifest, String> {
    let cannot = |why: String| format!("the plugin can't be loaded: {why}");
    if !folder.is_dir() {
        return Err(format!("there is no plugin folder at {}", folder.display()));
    }
    let raw = fs::read_to_string(folder.join(MANIFEST_NAME))
        .map_err(|e| cannot(format!("{MANIFEST_NAME}: {e}")))?;
    parse_manifest(&raw, API_VERSION)
        .map_err(|e| cannot(format!("{MANIFEST_NAME} at {}: {}", e.at, e.detail)))
}

/// Runs the script; `Ok` holds whether every step passed, `Err` why it couldn't run.
fn test_plugin(args: &HarnessArgs, out: &mut dyn Write) -> Result<bool, String> {
    if let Some(problem) = &args.problem {
        return Err(problem.clone());
    }
    let steps = read_steps(&args.script)?;
    let manifest = read_manifest(&args.folder)?;
    let wasm = match &args.wasm_override {
        Some(wasm) => wasm.clone(),
        None if !manifest.wasm.is_empty() => args.folder.join(&manifest.wasm),
        None => return Err("the plugin can't be loaded: its manifest names no wasm".to_owned()),
    };
    let root =
        TempFolder::create().map_err(|e| format!("couldn't make a temporary folder: {e}"))?;
    let host = TestHost::new(
        &manifest,
        &args.folder,
        root.0.clone(),
        args.document.as_deref(),
    )?;
    let programs = host.programs();
    let host = Arc::new(Mutex::new(host));
    let engine = SharedEngine::new().map_err(|e| e.to_string())?;
    let component = engine
        .compile_file(&wasm)
        .map_err(|e| format!("the plugin didn't load: {e}"))?;
    let mut plugin = WasmPlugin {
        engine,
        component,
        catalog: PluginCatalog::load_for_locale(&args.folder, "en").unwrap_or_default(),
        manifest,
        host: Arc::clone(&host),
        programs: Arc::clone(&programs),
        timeout_ms: args.step_timeout_ms,
        instance: None,
    };
    plugin.start()?;

    let (id, name) = (plugin.manifest.id.clone(), plugin.manifest.name.clone());
    let lines = permission_lines(&plugin.manifest, None, &I18n::bundled());
    let granted: Vec<String> = lines.into_iter().map(|line| line.text).collect();
    if !args.json {
        let _ = writeln!(out, "Testing {name} {} ({id})", plugin.manifest.version);
        if !granted.is_empty() {
            let _ = writeln!(out, "Granted without asking:\n  {}", granted.join("\n  "));
        }
    }
    let timeout_ms = args.step_timeout_ms;
    let failures = run_steps(&args.script, &steps, timeout_ms, host, &mut plugin);
    programs.end_all();
    let _ = if args.json {
        let report = json_report(&id, &granted, steps.len(), &failures);
        writeln!(out, "{report}")
    } else {
        let report = text_report(&file_name(&args.script), steps.len(), &failures);
        writeln!(out, "{report}")
    };
    Ok(failures.is_empty())
}

/// Runs a plugin's tests and returns the exit code: 0 when all passed, 1 when a step failed, 2
/// when the tests couldn't run.
pub fn run_plugin_tests(args: &HarnessArgs, out: &mut dyn Write) -> u8 {
    match test_plugin(args, out) {
        Ok(passed) => u8::from(!passed),
        Err(problem) => {
            let _ = if args.json {
                writeln!(out, "{}", json!({ "ok": false, "error": problem }))
            } else {
                writeln!(out, "hikarisub --test-plugin: {problem}")
            };
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for a built plugin, but asks the real host for everything.
    struct FakePlugin(Arc<Mutex<TestHost>>);

    impl FakePlugin {
        fn serve(&self, operation: &str, params: &Value) -> Result<Value, HostError> {
            let served = locked(&self.0).serve(operation, params);
            served.map_err(|e| HostError::Plugin(e.message))
        }

        fn shout(&self) -> Result<Value, HostError> {
            let listed = self.serve("lines.list", &json!({}))?;
            let lines = listed["lines"].as_array().unwrap();
            let edits: Vec<Value> = lines
                .iter()
                .map(|line| {
                    let text = line["text"].as_str().unwrap().to_uppercase();
                    json!({ "op": "set_line", "line": line["id"], "fields": { "text": text } })
                })
                .collect();
            let edit = json!({ "revision": listed["revision"], "name": "Shout", "edits": edits });
            self.serve("document.apply", &edit)
        }

        fn command(&self, id: &str, args: &Value) -> Result<Value, HostError> {
            let many =
                json!({ "items": [{ "id": "a", "label": "A" }, { "id": "b", "label": "B" }] });
            match id {
                "greet" => Ok(json!({ "hello": args["who"].as_str().unwrap_or("you") })),
                "ask" => self.serve("input_box.ask", &json!({ "prompt": "Name?" })),
                "choose" => self.serve("quick_pick.ask", &many),
                "confirm" => {
                    let spec = json!({
                        "title": "Sure?",
                        "body": { "kind": "text", "id": "why", "label": "Why", "value": "" },
                        "buttons": [{ "id": "go", "text": "Go" }, { "id": "no", "text": "No", "cancel": true }],
                    });
                    self.serve("dialogs.ask", &json!({ "dialog": "sure", "spec": spec }))
                }
                "shout" => self.shout(),
                "spin" => Err(HostError::Stopped),
                other => Err(HostError::Plugin(format!("unknown command: {other}"))),
            }
        }
    }

    impl PluginUnderTest for FakePlugin {
        fn handle(&mut self, job: &Job) -> Result<Vec<u8>, HostError> {
            let answer = match job {
                Job::Command { id, args } => self.command(id, args)?,
                Job::Complete(request) => json!({ "items": [{ "label": request["line"] }] }),
                Job::Hover(request) => json!({ "text": request["text"] }),
                Job::Export { snapshot, .. } => {
                    let lines = snapshot["lines"].as_array().unwrap();
                    let cue =
                        |l: &Value| format!("{}|{}\n", l["start"], l["text"].as_str().unwrap());
                    return Ok(lines.iter().map(cue).collect::<String>().into_bytes());
                }
                Job::Import { bytes, .. } => json!({ "bytes": bytes.len() }),
                Job::News(_) => Value::Null,
            };
            Ok(answer.to_string().into_bytes())
        }
    }

    const EPISODE: &str = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,second
";

    struct Bench {
        folder: TempFolder,
        steps: usize,
        failures: Vec<String>,
    }

    fn run_script(name: &str, files: &[(&str, &str)], script: &str) -> Bench {
        let name = format!("hikari-harness-{name}-{}", std::process::id());
        let folder = TempFolder(std::env::temp_dir().join(name));
        let _ = fs::remove_dir_all(&folder.0);
        let package = folder.0.join("plugin");
        fs::create_dir_all(&package).unwrap();
        for (file, text) in files
            .iter()
            .chain(&[("episode.ass", EPISODE), ("t.jsonl", script)])
        {
            fs::write(folder.0.join(file), text).unwrap();
        }
        let declared = r#"{"id": "com.example.harness", "name": "Harness", "version": "1.0.0", "api": 1,
            "wasm": "plugin.wasm", "authors": ["Ana"], "contributes": {
                "formats": [{"id": "cues", "title": "Cues", "extensions": ["cue"], "export": true}],
                "providers": {"completion": {"triggers": ["x"]}, "hover": {}}}}"#;
        let manifest = parse_manifest(declared, API_VERSION).unwrap();
        let fixture = folder.0.join("episode.ass");
        let host =
            TestHost::new(&manifest, &package, folder.0.join("run"), Some(&fixture)).unwrap();
        let host = Arc::new(Mutex::new(host));
        let script = folder.0.join("t.jsonl");
        let steps = read_steps(&script).unwrap();
        let mut plugin = FakePlugin(Arc::clone(&host));
        let failures = run_steps(&script, &steps, 1_500, host, &mut plugin);
        Bench {
            folder,
            steps: steps.len(),
            failures: text_report("t.jsonl", steps.len(), &failures)
                .lines()
                .map(str::to_owned)
                .collect(),
        }
    }

    #[test]
    fn every_step_runs_against_the_real_document_and_its_prompts() {
        let shouted = EPISODE
            .replace("first", "FIRST")
            .replace("second", "SECOND");
        let shouted = format!("\u{feff}{}", shouted.replace('\n', "\r\n"));
        let files = [
            ("shouted.ass", shouted.as_str()),
            ("cues.cue", "0|FIRST\r\n1000|SECOND\r\n"),
        ];
        let script = r#"
{"run": "greet", "args": {"who": "Ana"}, "expect": {"hello": "Ana"}}
{"answer": {"text": "Bo"}}
{"run": "ask", "expect": {"value": "Bo", "cancelled": false}}
{"answer": {"pick": ["b"]}}
{"run": "choose", "expect": {"items": ["b"]}}
{"answer": {"values": {"why": "because"}, "button": "go"}}
{"run": "confirm", "expect": {"button": "go", "values": {"why": "because"}}}
{"answer": {"dismiss": true}}
{"run": "confirm", "expect": {"button": "no"}}
{"call": "documents.get", "expect": {"lineCount": 2, "title": "episode.ass"}}
{"call": "marks.set", "params": {"marks": [{"line": 1, "kind": "added"}]}, "error": "invalid_params"}
{"call": "vcs.refs", "error": "not_granted"}
{"complete": {"text": "\\fa"}, "expect": {"items": [{"label": 1}]}}
{"hover": {"text": "\\fad"}, "expect": {"text": "\\fad"}}
{"event": "document.changed"}
{"select": [2]}
{"call": "selection.get", "expect": {"active": 2, "selected": [2]}}
{"run": "shout", "expect": {"changed": true}}
{"expectDocument": "shouted.ass"}
{"export": "cues", "expectFile": "cues.cue"}
{"import": "cues", "file": "cues.cue", "expect": {"bytes": 22}}
{"run": "nothing", "error": "unknown command"}
"#;
        let bench = run_script("pass", &files, script);
        assert_eq!(
            bench.failures,
            [format!("All {} steps passed.", bench.steps)]
        );
        let original = fs::read_to_string(bench.folder.0.join("episode.ass")).unwrap();
        assert_eq!(original, EPISODE);
    }

    #[test]
    fn each_failed_step_says_where_and_why() {
        let shouted = EPISODE.replace("first", "FIRST");
        let script = r#"{"run": "greet", "args": {"who": "Ana"}, "expect": {"hello": "Bo"}}
{"call": "lines.list", "expect": {"total": 3}}
{"run": "ask"}
{"expectDocument": "shouted.ass"}
{"run": "greet", "error": "refused"}
{"run": "spin", "error": "timed out"}
{"run": "greet", "expect": {"hello": "you"}}
"#;
        let bench = run_script("fail", &[("shouted.ass", &shouted)], script);
        let line = "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,";
        assert_eq!(
            bench.failures,
            [
                r#"t.jsonl:1: run: /hello: "Ana", expected "Bo""#.to_owned(),
                "t.jsonl:2: call: /total: 2, expected 3".to_owned(),
                "t.jsonl:3: run: an input box opened with no answer step before it".to_owned(),
                format!(
                    "t.jsonl:4: expectDocument: the Document differs from shouted.ass: line 6: \"{line}first\", expected \"{line}FIRST\""
                ),
                r#"t.jsonl:5: run: succeeded with {"hello":"you"}, expected the error "refused""#
                    .to_owned(),
                "t.jsonl:6: run: timed out after 1500 ms".to_owned(),
                "6 of 7 steps failed.".to_owned(),
            ]
        );
    }

    #[test]
    fn what_stops_the_tests_from_running_exits_with_two() {
        let parse = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
            HarnessArgs::parse(&args)
        };
        let good = parse("plugin t.jsonl --document a.ass --timeout 50 --json");
        assert_eq!(
            (good.step_timeout_ms, good.json, good.problem),
            (50, true, None)
        );
        assert_eq!(good.document, Some(PathBuf::from("a.ass")));
        assert_eq!(
            parse("plugin --script t.jsonl").script,
            PathBuf::from("t.jsonl")
        );
        for (line, problem) in [
            (
                "plugin",
                "--test-plugin needs a plugin folder and a tests.jsonl file",
            ),
            (
                "plugin t.jsonl --timeout 0",
                "--timeout needs a number of milliseconds above 0",
            ),
            ("plugin t.jsonl --document", "--document needs a value"),
            ("plugin t.jsonl --loud", "unknown option --loud"),
        ] {
            assert_eq!(parse(line).problem.as_deref(), Some(problem));
        }

        let mut out = Vec::new();
        assert_eq!(run_plugin_tests(&parse("plugin --json"), &mut out), 2);
        let report: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(report["ok"], false);

        for bad in [r#"{"wait": 5}"#, r#"{"run": "a", "event": "b"}"#, "[]"] {
            let script = format!("\n{bad}\n");
            let problem = parse_script_steps("bad.jsonl", &script).err().unwrap();
            assert!(problem.starts_with("bad.jsonl:2: a step "), "{problem}");
        }
    }
}
